//! Armatures (ADR 0043): bones that join symbol instances on an armature layer, poses that
//! turn them, and inverse kinematics that finds a pose from a dragged bone end.
//!
//! An armature is a tree of [`Bone`]s on a [`LayerKind::Armature`](crate::LayerKind) layer.
//! Each bone starts at a **joint** on its *parent* instance (its head) and ends on its *child*
//! instance (its tail); the child turns about the joint, carrying everything below it. An
//! instance is the child of at most one bone, and the instance no bone ends in is the root: it
//! keeps its own transform, so moving it moves the whole armature.
//!
//! A **pose** is a joint angle per bone ([`Pose`]), stored on each keyframe of the armature
//! layer and tweened between keyframes with the keyframe's easing. Angles are relative: 0 is the
//! bone as it was drawn, measured against its parent, so turning a parent carries its children.
//! Forward kinematics ([`place`]) turns a pose into the instances' transforms; it is pure, and
//! [`crate::evaluate_layer_elements`] applies it, so every renderer, export and the player see
//! the posed instances.
//!
//! Inverse kinematics ([`solve`]) uses bounded, continuity-aware CCD. The current pose is a
//! reference: the solver first searches for a nearby configuration (at most 90 degrees of local
//! change per bone), probes alternative bends only when necessary, and compares candidates by
//! their end-point error *and* the continuity of the joints and world-space bone directions.
//! A large target motion can still leave the preferred range if the nearby branches cannot
//! reach it. This preserves real authored motions while avoiding a sudden flip at a singularity.
//!
//! A joint may also **slide** (ADR 0084, Animate's joint translation): along its parent's x and
//! y axes, within limits, measured in layer pixels. A pose then holds the slide next to the
//! angle, forward kinematics moves the joint (and what hangs from it) by it, and the solver
//! slides joints only where turning them can't reach. **Springs** (per-bone strength and
//! damping) add secondary motion on top of the keyed pose; see [`crate::spring`].
//!
//! An armature may be **mixed** (ADR 0098): its bones move symbol instances and whole shapes
//! rigidly (their transforms), and bones *inside* a shape ([`Bone::shape`]) bend its outline
//! through that shape's [`Skin`]. The two kinds join freely: a bone inside a shape may carry an
//! instance on its end, and an instance's bone may end in a shape that has bones of its own.
//! One pose, one solver and one tween serve all of it.

use crate::skin::{self, Skin};
use crate::{Element, ElementId, Keyframe, Layer, Rgba};
use anicraft_geom::{Affine, Vec2};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Most bones in one armature.
pub const MAX_BONES: usize = 256;
/// Longest bone name kept (bytes).
pub const MAX_NAME: usize = 256;
/// User limits may span any finite angle (radians).
pub const MAX_LIMIT: f32 = f32::MAX;
/// Numeric bound only. Only explicit joint limits constrain rotation.
pub const MAX_ANGLE: f32 = f32::MAX;
/// IK stops once the effector is this close to its target (layer units, pixels).
pub const IK_TOLERANCE: f32 = 0.01;
/// Most CCD sweeps one solve takes.
pub const IK_SWEEPS: usize = 2048;
/// First try to preserve the direction of every bone within a quarter turn of the input pose.
const IK_PREFERRED_TURN: f32 = std::f32::consts::FRAC_PI_2;
/// Small per-sweep angular steps avoid a CCD jump between mirrored elbow branches.
const IK_MAX_STEP: f32 = 0.35;
/// How often a stalled solve gently unlocks a collinear chain, in radians.
const IK_KICKS: usize = 4;
const IK_KICK: f32 = 0.16;
/// The historical CCD perturbation is intentionally unchanged.
const IK_LEGACY_KICK: f32 = 0.3;
/// Configurations within half a stage pixel are equivalent for candidate ranking.
const IK_SELECTION_TOLERANCE: f32 = 0.5;
/// Farthest a joint may slide either way along an axis (layer units, pixels).
pub const MAX_SLIDE: f32 = 10_000.0;
/// Non-zero Pushup circles can be keyed without changing the original bind.
pub const MAX_PUSHUP_RADIUS: f32 = 10_000.0;
pub const MIN_PUSHUP_SCALE: f32 = 0.05;
pub const MAX_PUSHUP_SCALE: f32 = 8.0;

/// Unique id of a bone within a document (from the document's id counter).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct BoneId(pub u64);

/// Angle-preserving coupling of two bones meeting at one LayerRig joint.
/// The endpoints are peers: the spring constrains their relative angle,
/// distributing the correction between both movable bones. `first` and
/// `second` only fix the sign of `rest_angle` for serialization; they do not
/// assign authority. Older documents use the driver/follower field names.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AngleLink {
    /// Stable per-document identifier, independent of the two bone IDs.
    pub id: u64,
    #[serde(default)]
    pub name: String,
    #[serde(default = "angle_link_enabled")]
    pub enabled: bool,
    pub joint: ElementId,
    #[serde(alias = "driver")]
    pub first: BoneId,
    #[serde(alias = "follower")]
    pub second: BoneId,
    /// Signed angle between outward-facing rest rays, captured in T-pose.
    pub rest_angle: f32,
    /// Elastic correction per evaluation, 0=no coupling, 1=rigid angle lock.
    pub stiffness: f32,
}

fn angle_link_enabled() -> bool { true }

/// How far a joint may turn either way from where the bone was drawn (radians, `min ≤ 0 ≤ max`
/// is usual but not required).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Limits {
    pub min: f32,
    pub max: f32,
}

impl Limits {
    /// `a` kept inside the limits.
    pub fn clamp(&self, a: f32) -> f32 {
        a.clamp(self.min, self.max)
    }

    /// Finite, ordered and within [`MAX_LIMIT`]; `None` when nothing sane is left.
    pub fn sanitized(self) -> Option<Limits> {
        self.sanitized_within(MAX_LIMIT)
    }

    /// Finite, ordered and within `±bound`; `None` when nothing sane is left.
    pub fn sanitized_within(self, bound: f32) -> Option<Limits> {
        if !(self.min.is_finite() && self.max.is_finite()) {
            return None;
        }
        let (a, b) = (self.min.clamp(-bound, bound), self.max.clamp(-bound, bound));
        Some(Limits { min: a.min(b), max: a.max(b) })
    }
}

/// A bone's spring (ADR 0084): secondary motion that makes it lag behind and swing past the
/// pose it is keyed to when the bones it hangs from (or its own pose) move, then settle.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Spring {
    /// How stiff the spring is, 0…1 (shown as 0–100): 0 is no spring at all; a stiffer spring
    /// swings faster and lags less (from half a swing to ten swings a second).
    pub strength: f32,
    /// How quickly the swing dies down, 0…1 (shown as 0–100): 0 swings on, 1 absorbs all of it
    /// (the same as no spring).
    pub damping: f32,
}

impl Spring {
    /// Whether it moves anything: some strength, and damping that lets it swing.
    pub fn is_live(&self) -> bool {
        self.strength > 0.0 && self.damping < 1.0
    }

    /// Both values finite and within 0…1; `None` when they aren't numbers.
    pub fn sanitized(self) -> Option<Spring> {
        (self.strength.is_finite() && self.damping.is_finite()).then(|| Spring { strength: self.strength.clamp(0.0, 1.0), damping: self.damping.clamp(0.0, 1.0) })
    }
}

/// An auxiliary planar volume corrector centred on a joint. The tangent is the
/// posed bone direction; the normal is computed automatically, with no user
/// rotation channel. Its neutral pose (0, 0, 100%) does not deform artwork.
/// Limits are optional; physical hard limits always prevent non-finite values.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pushup {
    pub enabled: bool,
    pub radius: f32,
    /// Radius of the radial falloff around this joint. `None` inherits `radius`,
    /// preserving the original Pushup behaviour of documents written before
    /// the independent falloff handle existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub falloff_radius: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub along: Option<Limits>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub normal: Option<Limits>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scale: Option<Limits>,
}

impl Default for Pushup {
    fn default() -> Self {
        Self { enabled: true, radius: 24.0, falloff_radius: None, along: None, normal: None, scale: None }
    }
}

impl Pushup {
    pub fn is_default(&self) -> bool { *self == Self::default() }

    /// Falloff is centred on the joint, not on the displaced Pushup circle.
    /// Inherited radius keeps legacy data and neutral rigs exactly unchanged.
    pub fn falloff(&self) -> f32 { self.falloff_radius.unwrap_or(self.radius) }

    pub fn sanitized(mut self) -> Self {
        if !self.radius.is_finite() { self.radius = Self::default().radius; }
        self.radius = self.radius.clamp(1.0, MAX_PUSHUP_RADIUS);
        self.falloff_radius = self.falloff_radius.map(|r| if r.is_finite() { r.clamp(1.0, MAX_PUSHUP_RADIUS) } else { self.radius });
        self.along = self.along.and_then(|l| l.sanitized_within(MAX_SLIDE));
        self.normal = self.normal.and_then(|l| l.sanitized_within(MAX_SLIDE));
        self.scale = self.scale.and_then(|l| {
            if !l.min.is_finite() || !l.max.is_finite() { return None; }
            let a = l.min.clamp(MIN_PUSHUP_SCALE, MAX_PUSHUP_SCALE);
            let b = l.max.clamp(MIN_PUSHUP_SCALE, MAX_PUSHUP_SCALE);
            Some(Limits { min: a.min(b), max: a.max(b) })
        });
        self
    }

    /// Clamp the animated offset in the local tangent/normal frame and the
    /// absolute radius multiplier (1.0 is the neutral pose).
    pub fn allowed(&self, along: f32, normal: f32, scale: f32) -> (f32, f32, f32) {
        let finite = |value: f32, neutral: f32| if value.is_finite() { value } else { neutral };
        let a = finite(along, 0.0).clamp(-MAX_SLIDE, MAX_SLIDE);
        let n = finite(normal, 0.0).clamp(-MAX_SLIDE, MAX_SLIDE);
        let s = finite(scale, 1.0).clamp(MIN_PUSHUP_SCALE, MAX_PUSHUP_SCALE);
        (self.along.map_or(a, |l| l.clamp(a)), self.normal.map_or(n, |l| l.clamp(n)), self.scale.map_or(s, |l| l.clamp(s)))
    }
}

/// Independent, pre-skinning contour snapshots in timeline coordinates.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BindRegion {
    pub contours: [serde_json::Value; 2],
    pub active: bool,
    pub value: f32,
    pub mode: BindRegionMode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BindRegionMode { Add, Mult, Replace }

impl BindRegionMode {
    pub fn label(self) -> &'static str {
        match self { Self::Add => "Add", Self::Mult => "Mult", Self::Replace => "Replace" }
    }
}

/// A bone: from a joint on its parent instance to its child instance, which it turns.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bone {
    pub id: BoneId,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// The instance the bone starts on (the joint is a point on it).
    pub parent: ElementId,
    /// The instance the bone moves.
    pub child: ElementId,
    /// The joint, in the parent instance's local space: the child turns about it.
    pub head: Vec2,
    /// The bone's end, in the child instance's local space (where a drag pulls it).
    pub tail: Vec2,
    /// The child's transform in the parent's local space at joint angle 0 (as it was drawn).
    pub rest: Affine,
    /// How far the joint may turn; `None`: freely.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<Limits>,
    /// Pinned: inverse kinematics never turns it (nor the bones it hangs from), so its end stays
    /// where it is while the rest of the armature follows a drag.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
    /// How far the joint may slide along its parent's x axis (pixels, ADR 0084); `None`: it
    /// doesn't slide that way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slide_x: Option<Limits>,
    /// How far the joint may slide along its parent's y axis (pixels); `None`: it doesn't.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slide_y: Option<Limits>,
    /// The bone's spring (ADR 0084); `None`: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spring: Option<Spring>,
    /// The shape this bone is inside (ADR 0071, ADR 0098): the bone bends that shape's outline
    /// through its [`Skin`], its `child` is a **joint node** (an id that is no element), and its
    /// `parent` is the shape itself or the node of another bone inside it. `None`: the bone
    /// moves an element (a symbol instance, or a whole shape) rigidly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<ElementId>,
    /// Native NURBS owner of this virtual joint. The joint has real Bone/pose IDs,
    /// but no hidden Shape, Symbol or document Element is created.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native: Option<u64>,
    /// Joint of a layer-wide rig. It has no Element or Shape proxy: every shape on
    /// the layer is skinned, and every symbol follows the bone nearest its origin.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub layer_joint: bool,
    /// Display colour for this bone; falls back to the skeleton layer colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Rgba>,
    /// Rest-space attraction radii at the two ends of a modern LayerRig bone.
    /// Kept on the bone, unlike Pushup and display colour which belong to joints.
    #[serde(default = "default_attraction", skip_serializing_if = "attraction_is_default")]
    pub attraction_head: f32,
    #[serde(default = "default_attraction", skip_serializing_if = "attraction_is_default")]
    pub attraction_tail: f32,
    /// Explicit inner/full-influence radii. None preserves old files by using
    /// 60% of that endpoint's authored outer attraction radius.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attraction_head_inner: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attraction_tail_inner: Option<f32>,
    /// Legacy per-bone Pushup, read for compatibility with older documents.
    #[serde(default, skip_serializing_if = "Pushup::is_default")]
    pub pushup: Pushup,
    /// Accumulated rest edit in T-pose; actual bone coordinates are authoritative.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rest_rotation: f32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bind_regions: Vec<BindRegion>,
}

fn default_attraction() -> f32 { 80.0 }
fn attraction_is_default(value: &f32) -> bool { *value == default_attraction() }

impl Bone {
    pub fn head_inner(&self) -> f32 { self.attraction_head_inner.unwrap_or(self.attraction_head * 0.6).min(self.attraction_head) }
    pub fn tail_inner(&self) -> f32 { self.attraction_tail_inner.unwrap_or(self.attraction_tail * 0.6).min(self.attraction_tail) }

    /// A bone as drawn: turning freely, not sliding, no spring, not pinned.
    pub fn new(id: BoneId, parent: ElementId, child: ElementId, head: Vec2, tail: Vec2, rest: Affine) -> Bone {
        Bone { id, name: String::new(), parent, child, head, tail, rest, limits: None, pinned: false, slide_x: None, slide_y: None, spring: None, shape: None, native: None, layer_joint: false, color: None, attraction_head: default_attraction(), attraction_tail: default_attraction(), attraction_head_inner: None, attraction_tail_inner: None, pushup: Pushup::default(), rest_rotation: 0.0, bind_regions: Vec::new() }
    }

    /// A bone inside `shape` as drawn (ADR 0071): from `parent` (the shape, or the joint node of
    /// another bone inside it) to a new joint node `child`, `head` and `tail` in the shape's
    /// space.
    pub fn in_shape(id: BoneId, shape: ElementId, parent: ElementId, child: ElementId, head: Vec2, tail: Vec2) -> Bone {
        Bone { shape: Some(shape), ..Bone::new(id, parent, child, head, tail, Affine::IDENTITY) }
    }

    /// Whether the joint may slide at all.
    pub fn slides(&self) -> bool {
        self.slide_x.is_some() || self.slide_y.is_some()
    }

    /// LayerRig joints can translate in animation without having to enable
    /// legacy joint-slide switches. Explicit limits still constrain each axis;
    /// historical Shape/Symbol armatures keep their original disabled default.
    pub fn allow_slide(&self, v: Vec2) -> Vec2 {
        let axis = |l: Option<Limits>, x: f32| match l {
            Some(l) if x.is_finite() => l.clamp(x.clamp(-MAX_SLIDE, MAX_SLIDE)),
            Some(l) => l.clamp(0.0),
            None if self.layer_joint && x.is_finite() => x.clamp(-MAX_SLIDE, MAX_SLIDE),
            None => 0.0,
        };
        Vec2::new(axis(self.slide_x, v.x), axis(self.slide_y, v.y))
    }

    /// Its spring, when it has one that moves anything.
    pub fn live_spring(&self) -> Option<Spring> {
        self.spring.filter(Spring::is_live)
    }

    /// `a` as this joint allows it (finite, within its limits).
    pub fn allow(&self, a: f32) -> f32 {
        let a = if a.is_finite() { a } else { 0.0 };
        self.limits.map_or(a, |l| l.clamp(a))
    }

    fn is_sane(&self) -> bool {
        self.parent != self.child && self.head.x.is_finite() && self.head.y.is_finite() && self.tail.x.is_finite() && self.tail.y.is_finite() && self.rest.is_finite() && self.rest.inverse().is_some() && self.native.is_none_or(|id| id > 0 && self.shape.is_none()) && (!self.layer_joint || (self.native.is_none() && self.shape.is_none()))
    }
}

/// Joint-owned appearance and volume correction for the modern LayerRig.
/// Historic per-bone fields remain only for reading old documents.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct JointStyle {
    pub joint: ElementId,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Rgba>,
    #[serde(default, skip_serializing_if = "Pushup::is_default")]
    pub pushup: Pushup,
    /// Accumulated rest edit in T-pose; actual bone coordinates are authoritative.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rest_rotation: f32,
    #[serde(default)]
    pub show_in_clip: bool,
}

impl JointStyle {
    pub fn new(joint: ElementId) -> Self { Self { joint, name: String::new(), color: None, pushup: Pushup::default(), rest_rotation: 0.0, show_in_clip: false } }
}

/// Soft joint target: 1.0 would become a hard pin, so the permitted range is
/// deliberately below 1.0. Its target is the authored T-pose joint position.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct StickyJoint {
    pub joint: ElementId,
    pub strength: f32,
}

/// A scene clip whose local origin attracts a joint during pose evaluation.
/// The clip is referenced by stable ElementId, not by its layer index or name.
/// A hard Pinned joint always overrides this soft target.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct JointEffector {
    pub joint: ElementId,
    pub clip: ElementId,
    /// Target attraction from 0 to 1; 1 tries to reach the clip origin.
    pub strength: f32,
    /// Clip rotation minus the joint rotation when the driver was attached.
    /// None keeps older positional-only driver documents unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation_offset: Option<f32>,
    /// Automatically generated / relocated service locators stay editor-only
    /// even when their containing layer holds ordinary artwork.
    #[serde(default, skip_serializing_if = "is_false")]
    pub editor_only: bool,
}

fn is_false(value: &bool) -> bool { !*value }

/// Region binding solver for the existing layer skeleton. No new bones or
/// keyed geometry are created when the method changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkinningMethod { #[default] Geodesic, Harmonic }

pub const HARMONIC_DEFAULT_ITERATIONS: u16 = 72;
pub const HARMONIC_DEFAULT_OPEN_WIDTH: f32 = 12.0;
fn harmonic_default_iterations() -> u16 { HARMONIC_DEFAULT_ITERATIONS }
fn harmonic_default_open_width() -> f32 { HARMONIC_DEFAULT_OPEN_WIDTH }
fn skinning_geodesic(value: &SkinningMethod) -> bool { *value == SkinningMethod::Geodesic }
fn harmonic_iterations_default(value: &u16) -> bool { *value == HARMONIC_DEFAULT_ITERATIONS }
fn harmonic_open_width_default(value: &f32) -> bool { *value == HARMONIC_DEFAULT_OPEN_WIDTH }
fn bone_display_opacity_default() -> f32 { 1.0 }
fn bone_display_opacity_full(value: &f32) -> bool { *value == 1.0 }
fn bone_display_width_default() -> f32 { 1.0 }
fn bone_display_width_full(value: &f32) -> bool { *value == 1.0 }

/// The bones of an armature layer, each listed after the bone it hangs from.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(from = "ArmatureIn")]
pub struct Armature {
    pub bones: Vec<Bone>,
    /// The shapes with bones inside them (ADR 0071), one [`Skin`] each: the bones marked with
    /// that shape ([`Bone::shape`]) bend its outline. Empty for an armature of instances only.
    pub skins: Vec<Skin>,
    /// The armature's springs are turned off (Properties › Bone › Springs, ADR 0084): it plays
    /// its keyed poses exactly, for posing without the swing.
    pub springs_off: bool,
    /// Display-only skeleton overlay opacity; does not affect the artwork, skinning or keys.
    pub display_opacity: f32,
    /// Screen-space bone overlay width multiplier; does not affect joints, skinning or keys.
    pub display_width: f32,
    /// Edit/reference mode. Timeline poses and spring simulation are ignored while active.
    /// Saved per rig layer, not per animation key.
    pub t_pose: bool,
    /// Pin belongs to a unique joint node, shared by every bone touching that joint.
    pub pinned_joints: Vec<ElementId>,
    /// Soft position targets, separate from the immovable pinned joints.
    pub sticky_joints: Vec<StickyJoint>,
    /// Scene-clip origin targets for independent joints.
    pub joint_effectors: Vec<JointEffector>,
    /// First-class joint attributes for LayerRig, including the root joint.
    pub joint_styles: Vec<JointStyle>,
    /// Angle springs are authored on the armature, not keyed as bone motion.
    pub angle_links: Vec<AngleLink>,
    /// Saved on the skeleton layer; legacy documents remain geodesic.
    pub skinning_method: SkinningMethod,
    /// Iterations of the bounded interior Laplace relaxation.
    pub harmonic_iterations: u16,
    /// Temporary width (stage px) of the filled ribbon for open Native NURBS.
    pub harmonic_open_width: f32,
}

impl Default for Armature {
    fn default() -> Self {
        Self { bones: Vec::new(), skins: Vec::new(), springs_off: false, display_opacity: 1.0, display_width: 1.0, t_pose: false,
            pinned_joints: Vec::new(), sticky_joints: Vec::new(), joint_effectors: Vec::new(), joint_styles: Vec::new(),
            angle_links: Vec::new(), skinning_method: SkinningMethod::Geodesic,
            harmonic_iterations: HARMONIC_DEFAULT_ITERATIONS, harmonic_open_width: HARMONIC_DEFAULT_OPEN_WIDTH }
    }
}

/// An armature as files hold it. Two forms (ADR 0098):
///
/// * the **first form** (format versions up to 3): `bones`, and for a shape armature its one
///   `skin`; every bone of an armature with a `skin` is inside that shape;
/// * the **mixed form** (format version 4): `bones` that say which shape they are inside
///   (`shape`), and `skins`, one per shape with bones.
///
/// An armature the first form can say is always written in it, so documents without mixed
/// armatures are byte for byte what earlier builds wrote, and earlier builds open them.
#[derive(Deserialize)]
struct ArmatureIn {
    #[serde(default)]
    bones: Vec<Bone>,
    #[serde(default)]
    skin: Option<Skin>,
    #[serde(default)]
    skins: Vec<Skin>,
    #[serde(default)]
    springs_off: bool,
    #[serde(default = "bone_display_opacity_default")]
    display_opacity: f32,
    #[serde(default = "bone_display_width_default")]
    display_width: f32,
    #[serde(default)]
    t_pose: bool,
    #[serde(default)]
    pinned_joints: Vec<ElementId>,
    #[serde(default)]
    sticky_joints: Vec<StickyJoint>,
    #[serde(default)]
    joint_effectors: Vec<JointEffector>,
    #[serde(default)]
    joint_styles: Vec<JointStyle>,
    #[serde(default)]
    angle_links: Vec<AngleLink>,
    #[serde(default)]
    skinning_method: SkinningMethod,
    #[serde(default = "harmonic_default_iterations")]
    harmonic_iterations: u16,
    #[serde(default = "harmonic_default_open_width")]
    harmonic_open_width: f32,
}

impl From<ArmatureIn> for Armature {
    fn from(a: ArmatureIn) -> Armature {
        let (mut bones, mut skins) = (a.bones, a.skins);
        if let Some(k) = a.skin {
            // The first form: every bone is inside the one shape.
            for b in &mut bones {
                b.shape.get_or_insert(k.shape);
            }
            skins.insert(0, k);
        }
        let mut pinned_joints = a.pinned_joints;
        // Migrate the legacy bone-owned pin to the end joint, without changing the pose.
        for bone in &mut bones {
            if bone.pinned && !pinned_joints.contains(&bone.child) { pinned_joints.push(bone.child); }
            bone.pinned = false;
        }
        let mut joint_styles = a.joint_styles;
        // Upgrade R109-R122 bones: their colour was stored per bone and their
        // Pushup was attached to its initial node. Preserve both on load.
        for b in &mut bones {
            if !b.layer_joint { continue; }
            if !joint_styles.iter().any(|j| j.joint == b.parent) {
                joint_styles.push(JointStyle { joint: b.parent, name: String::new(), color: b.color, pushup: b.pushup, rest_rotation: 0.0, show_in_clip: false });
            }
            if !joint_styles.iter().any(|j| j.joint == b.child) {
                joint_styles.push(JointStyle { joint: b.child, name: String::new(), color: b.color, pushup: Pushup::default(), rest_rotation: 0.0, show_in_clip: false });
            }
            b.color = None;
            b.pushup = Pushup::default();
        }
        Armature { bones, skins, springs_off: a.springs_off, display_opacity: if a.display_opacity.is_finite() { a.display_opacity.clamp(0.0, 1.0) } else { 1.0 }, display_width: if a.display_width.is_finite() { a.display_width.clamp(0.5, 3.0) } else { 1.0 }, t_pose: a.t_pose, pinned_joints, sticky_joints: a.sticky_joints, joint_effectors: a.joint_effectors, joint_styles, angle_links: a.angle_links,
            skinning_method: a.skinning_method, harmonic_iterations: a.harmonic_iterations.clamp(8, 256),
            harmonic_open_width: if a.harmonic_open_width.is_finite() { a.harmonic_open_width.clamp(1.0, 512.0) } else { HARMONIC_DEFAULT_OPEN_WIDTH } }
    }
}

#[derive(Serialize)]
struct ArmatureOut<'a> {
    bones: Cow<'a, [Bone]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    skin: Option<&'a Skin>,
    #[serde(skip_serializing_if = "<[Skin]>::is_empty")]
    skins: &'a [Skin],
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    springs_off: bool,
    #[serde(skip_serializing_if = "bone_display_opacity_full")]
    display_opacity: f32,
    #[serde(skip_serializing_if = "bone_display_width_full")]
    display_width: f32,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    t_pose: bool,
    #[serde(skip_serializing_if = "<[ElementId]>::is_empty")]
    pinned_joints: &'a [ElementId],
    #[serde(skip_serializing_if = "<[StickyJoint]>::is_empty")]
    sticky_joints: &'a [StickyJoint],
    #[serde(skip_serializing_if = "<[JointEffector]>::is_empty")]
    joint_effectors: &'a [JointEffector],
    #[serde(skip_serializing_if = "<[JointStyle]>::is_empty")]
    joint_styles: &'a [JointStyle],
    #[serde(skip_serializing_if = "<[AngleLink]>::is_empty")]
    angle_links: &'a [AngleLink],
    #[serde(skip_serializing_if = "skinning_geodesic")]
    skinning_method: SkinningMethod,
    #[serde(skip_serializing_if = "harmonic_iterations_default")]
    harmonic_iterations: u16,
    #[serde(skip_serializing_if = "harmonic_open_width_default")]
    harmonic_open_width: f32,
}

impl Serialize for Armature {
    fn serialize<S: serde::Serializer>(&self, ser: S) -> Result<S::Ok, S::Error> {
        let out = if self.is_mixed() {
            ArmatureOut { bones: Cow::Borrowed(&self.bones), skin: None, skins: &self.skins, springs_off: self.springs_off, display_opacity: self.display_opacity, display_width: self.display_width, t_pose: self.t_pose, pinned_joints: &self.pinned_joints, sticky_joints: &self.sticky_joints, joint_effectors: &self.joint_effectors, joint_styles: &self.joint_styles, angle_links: &self.angle_links, skinning_method: self.skinning_method, harmonic_iterations: self.harmonic_iterations, harmonic_open_width: self.harmonic_open_width }
        } else {
            // The first form doesn't mark its bones: with a skin, all of them are inside it.
            let bones = if self.skins.is_empty() { Cow::Borrowed(self.bones.as_slice()) } else { Cow::Owned(self.bones.iter().map(|b| Bone { shape: None, ..b.clone() }).collect()) };
            ArmatureOut { bones, skin: self.skins.first(), skins: &[], springs_off: self.springs_off, display_opacity: self.display_opacity, display_width: self.display_width, t_pose: self.t_pose, pinned_joints: &self.pinned_joints, sticky_joints: &self.sticky_joints, joint_effectors: &self.joint_effectors, joint_styles: &self.joint_styles, angle_links: &self.angle_links, skinning_method: self.skinning_method, harmonic_iterations: self.harmonic_iterations, harmonic_open_width: self.harmonic_open_width }
        };
        out.serialize(ser)
    }
}

impl Armature {
    /// Whether these virtual joints influence every drawable on the hosting layer.
    pub fn is_layer_rig(&self) -> bool { self.bones.iter().any(|b| b.layer_joint) }

    /// Two bones meet at a real joint. Siblings share their start; a chain
    /// connects the incoming bone's end to the outgoing bone's start.
    /// The rays point *away* from the joint, including for the incoming bone.
    pub fn angle_link_geometry(&self, first: BoneId, second: BoneId) -> Option<(ElementId, BoneId, BoneId, f32)> {
        if first == second { return None; }
        let (a, b) = (self.bone(first)?, self.bone(second)?);
        if !a.layer_joint || !b.layer_joint { return None; }
        let joint = if a.parent == b.parent { a.parent }
            else if a.child == b.parent { a.child }
            else if b.child == a.parent { b.child }
            else { return None };
        let dir = |bone: &Bone| {
            if bone.parent == joint { bone.tail - layer_rig_rest_anchor(self, bone) }
            else { layer_rig_rest_anchor(self, bone) - bone.tail }
        };
        let (u, v) = (dir(a), dir(b));
        if u.length() < 1e-4 || v.length() < 1e-4 { return None; }
        Some((joint, first, second, u.cross(v).atan2(u.dot(v))))
    }

    /// Refresh the measured rest angle of each existing spring after any
    /// rest-geometry edit in T-pose. The spring never owns a separate editable
    /// reference angle: both bone positions are the authoritative source.
    pub fn refresh_angle_link_rest(&mut self) {
        let measurements: Vec<_> = self.angle_links.iter().map(|link| {
            self.angle_link_geometry(link.first, link.second).map(|(joint, _, _, angle)| (link.id, joint, angle))
        }).collect();
        for measurement in measurements.into_iter().flatten() {
            if let Some(link) = self.angle_links.iter_mut().find(|link| link.id == measurement.0 && link.joint == measurement.1) {
                link.rest_angle = measurement.2;
            }
        }
    }

    pub fn angle_link_between(&self, first: BoneId, second: BoneId) -> Option<&AngleLink> {
        self.angle_links.iter().find(|link| (link.first == first && link.second == second) || (link.first == second && link.second == first))
    }

    /// Physical angle springs are undirected links. The only designated
    /// endpoints are the mathematical `first` and `second` in the signed
    /// angular difference; no bone is a permanent driver or follower.
    /// Multiple links may meet on one bone or one joint. Solve them together
    /// by bounded Gauss-Seidel sweeps rather than a one-way dependency tree.
    pub fn constrained_pose<'a>(&self, pose: &'a Pose) -> Cow<'a, Pose> {
        if self.t_pose || pose.0.first().is_some_and(|j| j.stable_resolved) { return Cow::Borrowed(pose); }
        let has_springs = self.angle_links.iter().any(|link| link.enabled && link.stiffness > 0.0);
        let has_constraints = self.is_layer_rig() && (!self.pinned_joints.is_empty() || !self.sticky_joints.is_empty());
        if !has_springs && !has_constraints { return Cow::Borrowed(pose); }
        let mut result = pose.allowed(self);
        // Hard pins trump springs: any incoming bone on a pinned joint's
        // ancestry must retain its T-pose angle. This set is also respected
        // during each spring sweep, not only during final projection.
        let mut frozen = HashSet::<BoneId>::new();
        let mut pinned_roots = HashSet::<ElementId>::new();
        if has_constraints {
            for joint in &self.pinned_joints {
                if !self.contains(*joint) { continue; }
                let mut current = *joint;
                while let Some(incoming) = self.bone_into(current).filter(|bone| bone.layer_joint) {
                    frozen.insert(incoming.id);
                    current = incoming.parent;
                }
                pinned_roots.insert(current);
            }
        }
        // Apply Sticky to the free branches before they respond to IK.
        // Only actual pins reset angles. An IK boundary holds its solved bend.
        let driven: HashSet<_> = pose.0.iter().filter(|j| j.effector_driven).map(|j| j.bone).collect();
        let driven_roots: HashSet<_> = pose.0.iter().filter(|j| j.effector_slide).filter_map(|j| self.bone(j.bone).map(|b| b.parent)).collect();
        let project = |result: &mut Pose| {
            if !has_constraints { return; }
            let mut soft = HashMap::<BoneId, f32>::new();
            let mut sticky_roots = HashMap::<ElementId, f32>::new();
            for item in &self.sticky_joints {
                if self.joint_pinned(item.joint) || !self.contains(item.joint) { continue; }
                let strength = if item.strength.is_finite() { item.strength.clamp(0.0, 0.99) } else { 0.0 };
                if strength == 0.0 { continue; }
                let mut current = item.joint;
                while let Some(incoming) = self.bone_into(current).filter(|bone| bone.layer_joint) {
                    soft.entry(incoming.id).and_modify(|value| *value = (*value).max(strength)).or_insert(strength);
                    current = incoming.parent;
                }
                sticky_roots.entry(current).and_modify(|value| *value = (*value).max(strength)).or_insert(strength);
            }
            for b in self.bones.iter().filter(|b| b.layer_joint) {
                if frozen.contains(&b.id) { result.set(b.id, 0.0); }
                else if let Some(strength) = soft.get(&b.id).filter(|_| !driven.contains(&b.id)) {
                    let softened = b.allow(result.angle(b.id) * (1.0 - strength));
                    result.set(b.id, softened);
                }
                if self.bone_into(b.parent).is_none() {
                    let strength = if pinned_roots.contains(&b.parent) { 1.0 } else if driven_roots.contains(&b.parent) { 0.0 } else { sticky_roots.get(&b.parent).copied().unwrap_or(0.0) };
                    if strength > 0.0 {
                        let slide = result.slide(b.id) * (1.0 - strength);
                        result.set_slide(b.id, slide);
                    }
                }
            }
        };
        if !driven.is_empty() { project(&mut result); }
        if has_springs {
            let sweeps = 24u32;
            for _ in 0..sweeps {
                let mut largest_step = 0.0f32;
                for link in &self.angle_links {
                    if !link.enabled || link.stiffness <= 0.0 { continue; }
                    let Some((joint, first, second, rest)) = self.angle_link_geometry(link.first, link.second) else { continue };
                    if joint != link.joint { continue; }
                    let (Some(a), Some(b)) = (self.bone(first), self.bone(second)) else { continue };
                    let sibling = a.parent == joint && b.parent == joint;
                    let first_incoming = a.child == joint && b.parent == joint;
                    let second_incoming = b.child == joint && a.parent == joint;
                    if !sibling && !first_incoming && !second_incoming { continue; }
                    // Outward-facing world angles: for siblings, both local
                    // angles contribute. At a parent/child joint only the
                    // outgoing local bend changes the *relative* angle.
                    let relative = if sibling { result.angle(second) - result.angle(first) }
                        else if first_incoming { result.angle(second) }
                        else { -result.angle(first) };
                    // Subdivide stiffness across sweeps: independent links
                    // converge together without turning a soft spring into a
                    // rigid one merely because it is iterated 24 times.
                    let strength = 1.0 - (1.0 - link.stiffness.clamp(0.0, 1.0)).powf(1.0 / sweeps as f32);
                    let correction = wrapped_angle(link.rest_angle - rest - relative) * strength;
                    if !correction.is_finite() || correction.abs() <= 1e-6 { continue; }
                    let first_free = !frozen.contains(&first) && !driven.contains(&first);
                    let second_free = !frozen.contains(&second) && !driven.contains(&second);
                    let (da, db) = if sibling {
                        match (first_free, second_free) {
                            (true, true) => (-correction * 0.5, correction * 0.5),
                            (true, false) => (-correction, 0.0),
                            (false, true) => (0.0, correction),
                            (false, false) => (0.0, 0.0),
                        }
                    } else if first_incoming {
                        // Turning the incoming bone turns BOTH rays equally;
                        // compensate with the outgoing local angle so both
                        // world-space rays share the correction.
                        if second_free { (if first_free { -correction * 0.5 } else { 0.0 }, correction) }
                        else { (0.0, 0.0) }
                    } else if first_free {
                        (-correction, if second_free { correction * 0.5 } else { 0.0 })
                    } else { (0.0, 0.0) };
                    if da != 0.0 {
                        let before = result.angle(first);
                        let next = a.allow(before + da);
                        result.set(first, next);
                        largest_step = largest_step.max((next - before).abs());
                    }
                    if db != 0.0 {
                        let before = result.angle(second);
                        let next = b.allow(before + db);
                        result.set(second, next);
                        largest_step = largest_step.max((next - before).abs());
                    }
                }
                if largest_step < 1e-5 { break; }
            }
        }
        if driven.is_empty() { project(&mut result); }
        Cow::Owned(result)
    }

    pub fn joint_style(&self, joint: ElementId) -> Option<&JointStyle> {
        self.joint_styles.iter().find(|style| style.joint == joint)
    }

    pub fn joint_style_mut(&mut self, joint: ElementId) -> &mut JointStyle {
        if let Some(index) = self.joint_styles.iter().position(|style| style.joint == joint) {
            return &mut self.joint_styles[index];
        }
        let index = self.joint_styles.len();
        self.joint_styles.push(JointStyle::new(joint));
        &mut self.joint_styles[index]
    }

    /// Rotate the rest skeleton below a joint as one connected subtree.
    /// Incoming geometry stays fixed, descendants' rest heads/tails rotate
    /// together, and the normal procedural bind is evaluated from the new rest.
    pub fn rotate_rest_joint(&mut self, joint: ElementId, by: f32) -> bool {
        if !self.t_pose || !self.is_layer_rig() || !by.is_finite() || !self.contains(joint) { return false; }
        if by.abs() < 1e-7 { return true; }
        let Some(center) = self.bone_into(joint).map(|b| b.tail).or_else(|| self.bones.iter().find(|b| b.parent == joint).map(|b| b.head)) else { return false; };
        let mut reached = HashSet::new();
        reached.insert(joint);
        loop {
            let mut added = false;
            let children: Vec<_> = self.bones.iter().filter(|b| b.layer_joint && reached.contains(&b.parent)).map(|b| b.child).collect();
            for child in children { added |= reached.insert(child); }
            if !added { break; }
        }
        let rotation = turn_about(center, by);
        for bone in self.bones.iter_mut().filter(|b| b.layer_joint && reached.contains(&b.parent)) {
            bone.head = rotation.apply(bone.head);
            bone.tail = rotation.apply(bone.tail);
        }
        let style = self.joint_style_mut(joint);
        style.rest_rotation += by;
        self.refresh_angle_link_rest();
        true
    }

    pub fn joint_color(&self, joint: ElementId) -> Option<Rgba> {
        self.joint_style(joint).and_then(|style| style.color)
    }

    pub fn joint_pushup(&self, joint: ElementId) -> Pushup {
        self.joint_style(joint).map_or_else(Pushup::default, |style| style.pushup)
    }

    pub fn joint_pinned(&self, joint: ElementId) -> bool {
        self.pinned_joints.contains(&joint) || self.bones.iter().any(|b| b.child == joint && b.pinned)
    }

    pub fn set_joint_pin(&mut self, joint: ElementId, pinned: bool) {
        self.pinned_joints.retain(|j| *j != joint);
        if pinned {
            self.pinned_joints.push(joint);
            self.sticky_joints.retain(|item| item.joint != joint);
        }
        // Keep legacy storage inert on a newly edited rig.
        for b in &mut self.bones { if b.child == joint { b.pinned = false; } }
    }

    pub fn joint_effector(&self, joint: ElementId) -> Option<JointEffector> {
        self.joint_effectors.iter().copied().find(|item| item.joint == joint)
    }

    pub fn joint_stickiness(&self, joint: ElementId) -> Option<f32> {
        self.sticky_joints.iter().find(|item| item.joint == joint).map(|item| item.strength)
    }

    pub fn set_joint_sticky(&mut self, joint: ElementId, strength: Option<f32>) {
        self.sticky_joints.retain(|item| item.joint != joint);
        if let Some(strength) = strength.filter(|v| v.is_finite() && *v > 0.0) {
            self.set_joint_pin(joint, false);
            self.sticky_joints.push(StickyJoint { joint, strength: strength.clamp(0.01, 0.99) });
        }
    }

    pub fn is_empty(&self) -> bool {
        self.bones.is_empty()
    }

    /// Whether the armature needs the mixed file form (ADR 0098): more than one shape with
    /// bones, or bones inside a shape next to bones that move elements. Otherwise it is an
    /// armature of instances (ADR 0043) or of one shape (ADR 0071), written as it always was.
    pub fn is_mixed(&self) -> bool {
        let only = self.skins.first().map(|k| k.shape);
        self.skins.len() > 1 || self.bones.iter().any(|b| b.shape != only)
    }

    /// The skin of `shape`, when the armature has bones inside it.
    pub fn skin(&self, shape: ElementId) -> Option<&Skin> {
        self.skins.iter().find(|k| k.shape == shape)
    }

    pub fn skin_mut(&mut self, shape: ElementId) -> Option<&mut Skin> {
        self.skins.iter_mut().find(|k| k.shape == shape)
    }

    /// The skin bone `id` bends: its shape's, when the bone is inside a shape.
    pub fn skin_of(&self, id: BoneId) -> Option<&Skin> {
        self.skin(self.bone(id)?.shape?)
    }

    /// The bones inside `shape`, in armature order.
    pub fn bones_in(&self, shape: ElementId) -> impl Iterator<Item = &Bone> {
        self.bones.iter().filter(move |b| b.shape == Some(shape))
    }

    /// How many points of its shape bone `id` moves (0 for a bone that moves an element).
    pub fn bound_count(&self, id: BoneId) -> usize {
        self.skin_of(id).map_or(0, |k| k.points.iter().filter(|b| b.weight(id) > 0.0).count())
    }

    pub fn bone(&self, id: BoneId) -> Option<&Bone> {
        self.bones.iter().find(|b| b.id == id)
    }

    pub fn bone_mut(&mut self, id: BoneId) -> Option<&mut Bone> {
        self.bones.iter_mut().find(|b| b.id == id)
    }

    /// The bone that moves instance `el` (ends in it), if any.
    /// Whether any spring moves the armature (springs on, a bone with a live spring).
    pub fn has_springs(&self) -> bool {
        !self.springs_off && self.bones.iter().any(|b| b.live_spring().is_some())
    }

    pub fn bone_into(&self, el: ElementId) -> Option<&Bone> {
        self.bones.iter().find(|b| b.child == el)
    }

    /// The bone `b` hangs from: the one that moves its parent instance.
    pub fn parent_bone(&self, b: &Bone) -> Option<&Bone> {
        self.bone_into(b.parent)
    }

    /// Whether `el` (an element, or a joint node) is part of the armature.
    pub fn contains(&self, el: ElementId) -> bool {
        self.bones.iter().any(|b| b.parent == el || b.child == el)
    }

    /// Every element in the armature (instances and shapes, never joint nodes), roots first.
    pub fn members(&self) -> Vec<ElementId> {
        let mut out: Vec<ElementId> = self.roots();
        for b in self.bones.iter().filter(|b| b.shape.is_none()) {
            if !out.contains(&b.child) {
                out.push(b.child);
            }
        }
        out
    }

    /// The elements no bone moves (one for an armature made with the Bone tool: an instance,
    /// or a shape with bones inside it).
    pub fn roots(&self) -> Vec<ElementId> {
        let mut out = Vec::new();
        for b in &self.bones {
            if self.bone_into(b.parent).is_none() && !out.contains(&b.parent) {
                out.push(b.parent);
            }
        }
        out
    }

    /// Bone `id` and every bone below it, in armature order.
    pub fn subtree(&self, id: BoneId) -> Vec<BoneId> {
        let mut inside: HashSet<ElementId> = HashSet::new();
        let mut out = Vec::new();
        for b in &self.bones {
            if b.id == id || inside.contains(&b.parent) {
                inside.insert(b.child);
                out.push(b.id);
            }
        }
        out
    }

    /// The chain from bone `id` up to its root, `id` first (bounded by the bone count).
    pub fn chain(&self, id: BoneId) -> Vec<&Bone> {
        let mut out = Vec::new();
        let mut cur = self.bone(id);
        while let Some(b) = cur {
            if out.len() >= self.bones.len() || out.iter().any(|o: &&Bone| o.id == b.id) {
                break;
            }
            out.push(b);
            cur = self.parent_bone(b);
        }
        out
    }

    /// Repairs a loaded armature: drops bones with non-finite numbers, repeated ids, a second
    /// bone into one element and bones in cycles; keeps every bone after its parent; keeps at
    /// most [`MAX_BONES`]. A bone inside a shape must hang from that shape or from another bone
    /// inside it, and the shape needs a skin; a skin needs bones, an outline within the point
    /// limit and one sane binding per point. Returns whether anything changed.
    pub fn sanitize(&mut self) -> bool {
        let before = self.clone();
        // One skin per shape, each within the point limit.
        let mut shapes = HashSet::new();
        self.skins.retain(|k| skin::anchors(&k.rest).len() <= skin::MAX_SKIN_POINTS && shapes.insert(k.shape));
        let mut seen_id = HashSet::new();
        let mut seen_child = HashSet::new();
        let mut kept: Vec<Bone> = Vec::new();
        for mut b in std::mem::take(&mut self.bones) {
            // A joint node is no element: a bone inside a shape can't end on a shape with bones.
            let node_ok = b.shape.is_none_or(|s| shapes.contains(&s) && !shapes.contains(&b.child));
            if !b.is_sane() || !node_ok || !seen_id.insert(b.id) || !seen_child.insert(b.child) {
                continue;
            }
            b.limits = b.limits.and_then(Limits::sanitized);
            b.slide_x = b.slide_x.and_then(|l| l.sanitized_within(MAX_SLIDE));
            b.slide_y = b.slide_y.and_then(|l| l.sanitized_within(MAX_SLIDE));
            b.spring = b.spring.and_then(Spring::sanitized);
            b.pushup = b.pushup.sanitized();
            b.attraction_head = if b.attraction_head.is_finite() { b.attraction_head.clamp(1.0, MAX_PUSHUP_RADIUS) } else { default_attraction() };
            b.attraction_tail = if b.attraction_tail.is_finite() { b.attraction_tail.clamp(1.0, MAX_PUSHUP_RADIUS) } else { default_attraction() };
            b.attraction_head_inner = b.attraction_head_inner.filter(|r| r.is_finite()).map(|r| r.clamp(0.01, b.attraction_head));
            b.attraction_tail_inner = b.attraction_tail_inner.filter(|r| r.is_finite()).map(|r| r.clamp(0.01, b.attraction_tail));
            if b.name.len() > MAX_NAME {
                let cut = (0..=MAX_NAME).rev().find(|&i| b.name.is_char_boundary(i)).unwrap_or(0);
                b.name.truncate(cut);
            }
            kept.push(b);
        }
        // Order: a bone after the bone moving its parent. What never gets placed is a cycle, or
        // a bone inside a shape that hangs from something outside it.
        let children: HashSet<ElementId> = kept.iter().map(|b| b.child).collect();
        let mut placed: HashSet<ElementId> = kept.iter().map(|b| b.parent).filter(|p| !children.contains(p)).collect();
        let mut node_in: HashMap<ElementId, ElementId> = HashMap::new();
        let mut ordered = Vec::with_capacity(kept.len());
        let mut rest = kept;
        loop {
            let (ready, wait): (Vec<Bone>, Vec<Bone>) = rest.into_iter().partition(|b| placed.contains(&b.parent) && b.shape.is_none_or(|s| b.parent == s || node_in.get(&b.parent) == Some(&s)));
            if ready.is_empty() {
                break;
            }
            for b in ready {
                placed.insert(b.child);
                if let Some(s) = b.shape {
                    node_in.insert(b.child, s);
                }
                ordered.push(b);
            }
            rest = wait;
        }
        ordered.truncate(MAX_BONES);
        // Rest-space endpoints are joint data, not independent per-bone
        // coordinates. Repair legacy files with separated coincident nodes.
        let mut shared_tails: HashMap<ElementId, Vec2> = HashMap::new();
        let mut root_heads: HashMap<ElementId, Vec2> = HashMap::new();
        for bone in &mut ordered {
            if bone.layer_joint {
                bone.head = shared_tails.get(&bone.parent).copied().unwrap_or_else(|| *root_heads.entry(bone.parent).or_insert(bone.head));
                bone.rest = Affine::IDENTITY;
                shared_tails.insert(bone.child, bone.tail);
            }
        }
        self.bones = ordered;
        // Retain every unique undirected pair of incident bones. A joint can
        // host multiple springs; no follower slots, graph direction or cycles.
        let links = std::mem::take(&mut self.angle_links);
        let mut ids_seen = HashSet::new();
        let mut pairs_seen = HashSet::new();
        for mut link in links.into_iter().take(MAX_BONES) {
            let Some((joint, _, _, _)) = self.angle_link_geometry(link.first, link.second) else { continue; };
            if link.id == 0 || joint != link.joint || !link.rest_angle.is_finite() || !link.stiffness.is_finite() { continue; }
            if !ids_seen.insert(link.id) || !pairs_seen.insert((link.first.min(link.second), link.first.max(link.second))) { continue; }
            if link.name.len() > MAX_NAME {
                let cut = (0..=MAX_NAME).rev().find(|&i| link.name.is_char_boundary(i)).unwrap_or(0);
                link.name.truncate(cut);
            }
            link.rest_angle = wrapped_angle(link.rest_angle);
            link.stiffness = link.stiffness.clamp(0.0, 1.0);
            self.angle_links.push(link);
        }
        let joints: HashSet<ElementId> = self.bones.iter().flat_map(|b| [b.parent, b.child]).collect();
        let mut pins = HashSet::new();
        self.pinned_joints.retain(|j| joints.contains(j) && pins.insert(*j));
        let mut sticky = HashSet::new();
        self.sticky_joints.retain(|item| joints.contains(&item.joint) && !pins.contains(&item.joint) && sticky.insert(item.joint) && item.strength.is_finite() && item.strength > 0.0);
        for item in &mut self.sticky_joints { item.strength = item.strength.clamp(0.01, 0.99); }
        let mut effector_joints = HashSet::new();
        self.joint_effectors.retain(|item| joints.contains(&item.joint) && item.clip.0 != 0 && effector_joints.insert(item.joint) && item.strength.is_finite() && item.strength > 0.0);
        for item in &mut self.joint_effectors { item.strength = item.strength.clamp(0.01, 1.0); }
        let mut styled = HashSet::new();
        self.joint_styles.retain(|style| joints.contains(&style.joint) && styled.insert(style.joint));
        for style in &mut self.joint_styles {
            if style.name.len() > MAX_NAME {
                let cut = (0..=MAX_NAME).rev().find(|&i| style.name.is_char_boundary(i)).unwrap_or(0);
                style.name.truncate(cut);
            }
            style.pushup = style.pushup.sanitized();
            style.rest_rotation = if style.rest_rotation.is_finite() { style.rest_rotation } else { 0.0 };
        }
        let boned: HashSet<ElementId> = self.bones.iter().filter_map(|b| b.shape).collect();
        self.skins.retain(|k| boned.contains(&k.shape));
        skin::sanitize(self);
        *self != before
    }
}

/// One joint in a pose: its angle (radians, 0 as drawn) and how far it slides along its
/// parent's axes (pixels, ADR 0084; 0 for a joint that doesn't slide).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct JointAngle {
    /// Evaluation only. IK already resolved this channel in displayed space.
    #[serde(skip)]
    pub stable_resolved: bool,
    #[serde(skip)]
    pub effector_driven: bool,
    #[serde(skip)]
    pub effector_slide: bool,
    pub bone: BoneId,
    pub angle: f32,
    /// Additional turn owned by the joint at this bone's end.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub turn: f32,
    /// Separate root turn on the first outgoing bone (cannot alias its tail turn).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub root_turn: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub x: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub y: f32,
    /// Pushup offset in the bone's own tangent/normal frame (layer pixels).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub push_along: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub push_normal: f32,
    /// Radius change relative to the authored circle; 0 is 100%.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub push_scale: f32,
}

fn is_zero(v: &f32) -> bool {
    *v == 0.0
}

impl JointAngle {
    pub fn new(bone: BoneId, angle: f32) -> JointAngle {
        JointAngle { stable_resolved: false, effector_driven: false, effector_slide: false, bone, angle, turn: 0.0, root_turn: 0.0, x: 0.0, y: 0.0, push_along: 0.0, push_normal: 0.0, push_scale: 0.0 }
    }

    pub fn slide(&self) -> Vec2 {
        Vec2::new(self.x, self.y)
    }
}

/// A pose: joint angles by bone. A bone it doesn't list is as drawn (angle 0).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Pose(pub Vec<JointAngle>);

impl Pose {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The angle of bone `b` (0 when the pose doesn't list it).
    pub fn angle(&self, b: BoneId) -> f32 {
        self.0.iter().find(|j| j.bone == b).map_or(0.0, |j| j.angle)
    }

    pub fn set(&mut self, b: BoneId, angle: f32) {
        match self.0.iter_mut().find(|j| j.bone == b) {
            Some(j) => j.angle = angle,
            None => self.0.push(JointAngle::new(b, angle)),
        }
    }

    /// How far bone `b`'s joint slides (0 when the pose doesn't list it).
    pub fn slide(&self, b: BoneId) -> Vec2 {
        self.0.iter().find(|j| j.bone == b).map_or(Vec2::ZERO, JointAngle::slide)
    }

    /// Rotation channel of a topological LayerRig joint, independent of each bone's angle.
    /// The incoming bone carries the channel, except at roots, where the first
    /// outgoing bone is its stable carrier. The same channel rotates all branches.
    pub fn joint_rotation(&self, arm: &Armature, joint: ElementId) -> f32 {
        let incoming = arm.bone_into(joint).filter(|b| b.layer_joint);
        let driver = incoming.or_else(|| arm.bones.iter().find(|b| b.layer_joint && b.parent == joint));
        driver.map_or(0.0, |b| self.0.iter().find(|v| v.bone == b.id)
            .map_or(0.0, |v| if incoming.is_some() { v.turn } else { v.root_turn }))
    }

    pub fn set_joint_rotation(&mut self, arm: &Armature, joint: ElementId, angle: f32) -> bool {
        let incoming = arm.bone_into(joint).filter(|b| b.layer_joint);
        let driver = incoming.or_else(|| arm.bones.iter().find(|b| b.layer_joint && b.parent == joint));
        let Some(driver) = driver else { return false; };
        let value = if angle.is_finite() { angle } else { 0.0 };
        match self.0.iter_mut().find(|v| v.bone == driver.id) {
            Some(v) => { if incoming.is_some() { v.turn = value; } else { v.root_turn = value; } },
            None => {
                let mut v = JointAngle::new(driver.id, 0.0);
                if incoming.is_some() { v.turn = value; } else { v.root_turn = value; }
                self.0.push(v);
            }
        }
        true
    }

    pub fn set_slide(&mut self, b: BoneId, v: Vec2) {
        match self.0.iter_mut().find(|j| j.bone == b) {
            Some(j) => (j.x, j.y) = (v.x, v.y),
            None => { let mut j = JointAngle::new(b, 0.0); j.x = v.x; j.y = v.y; self.0.push(j); },
        }
    }

    /// The per-frame Pushup offset and absolute radius multiplier.
    pub fn pushup(&self, b: BoneId) -> (f32, f32, f32) {
        self.0.iter().find(|j| j.bone == b).map_or((0.0, 0.0, 1.0), |j| (j.push_along, j.push_normal, j.push_scale + 1.0))
    }

    pub fn set_pushup(&mut self, b: BoneId, along: f32, normal: f32, scale: f32) {
        if let Some(j) = self.0.iter_mut().find(|j| j.bone == b) {
            (j.push_along, j.push_normal, j.push_scale) = (along, normal, scale - 1.0);
        } else {
            let mut j = JointAngle::new(b, 0.0);
            (j.push_along, j.push_normal, j.push_scale) = (along, normal, scale - 1.0);
            self.0.push(j);
        }
    }

    /// Keeps only the bones in `keep`.
    pub fn retain(&mut self, keep: impl Fn(BoneId) -> bool) {
        self.0.retain(|j| keep(j.bone));
    }

    /// Every bone of `arm` at the angle its joint allows: the pose as it shows.
    pub fn allowed(&self, arm: &Armature) -> Pose {
        Pose(
            arm.bones
                .iter()
                .map(|b| {
                    let s = if b.layer_joint {
                        if arm.bone_into(b.parent).is_some() { Vec2::ZERO } else {
                            let first = arm.bones.iter().find(|other| other.layer_joint && other.parent == b.parent).unwrap_or(b);
                            first.allow_slide(self.slide(first.id))
                        }
                    } else { b.allow_slide(self.slide(b.id)) };
                    let pushup = if b.layer_joint { arm.joint_pushup(b.parent) } else { b.pushup };
                    let (a, n, scale) = pushup.allowed(self.pushup(b.id).0, self.pushup(b.id).1, self.pushup(b.id).2);
                    JointAngle { stable_resolved: false, effector_driven: false, effector_slide: false, bone: b.id, angle: b.allow(self.angle(b.id)), turn: self.0.iter().find(|j| j.bone == b.id).map_or(0.0, |j| j.turn), root_turn: self.0.iter().find(|j| j.bone == b.id).map_or(0.0, |j| j.root_turn), x: s.x, y: s.y, push_along: a, push_normal: n, push_scale: scale - 1.0 }
                })
                .collect(),
        )
    }

    /// The pose `t` of the way to `o`, joint by joint (angles and slides blend linearly, so a
    /// joint that turned a whole way round between keys turns that way in the tween).
    pub fn lerp(&self, o: &Pose, t: f32, arm: &Armature) -> Pose {
        Pose(
            arm.bones
                .iter()
                .map(|b| {
                    let s = if b.layer_joint {
                        if arm.bone_into(b.parent).is_some() { Vec2::ZERO } else {
                            let first = arm.bones.iter().find(|other| other.layer_joint && other.parent == b.parent).unwrap_or(b);
                            first.allow_slide(self.slide(first.id).lerp(o.slide(first.id), t))
                        }
                    } else { b.allow_slide(self.slide(b.id).lerp(o.slide(b.id), t)) };
                    let p = self.pushup(b.id);
                    let q = o.pushup(b.id);
                    let pushup = if b.layer_joint { arm.joint_pushup(b.parent) } else { b.pushup };
                    let (a, n, scale) = pushup.allowed(anicraft_geom::lerp(p.0, q.0, t), anicraft_geom::lerp(p.1, q.1, t), anicraft_geom::lerp(p.2, q.2, t));
                    JointAngle { stable_resolved: false, effector_driven: false, effector_slide: false, bone: b.id, angle: b.allow(anicraft_geom::lerp(self.angle(b.id), o.angle(b.id), t)), turn: anicraft_geom::lerp(self.0.iter().find(|j| j.bone == b.id).map_or(0.0, |j| j.turn), o.0.iter().find(|j| j.bone == b.id).map_or(0.0, |j| j.turn), t), root_turn: anicraft_geom::lerp(self.0.iter().find(|j| j.bone == b.id).map_or(0.0, |j| j.root_turn), o.0.iter().find(|j| j.bone == b.id).map_or(0.0, |j| j.root_turn), t), x: s.x, y: s.y, push_along: a, push_normal: n, push_scale: scale - 1.0 }
                })
                .collect(),
        )
    }

    /// Repairs a loaded pose: finite angles in range, one per bone, at most [`MAX_BONES`].
    /// Returns whether anything changed.
    pub fn sanitize(&mut self) -> bool {
        let before = self.0.len();
        let mut changed = false;
        let mut seen = HashSet::new();
        self.0.retain(|j| seen.insert(j.bone));
        self.0.truncate(MAX_BONES);
        for j in &mut self.0 {
            let a = if j.angle.is_finite() { j.angle } else { 0.0 };
            if a.to_bits() != j.angle.to_bits() {
                j.angle = a;
                changed = true;
            }
            let turn = if j.turn.is_finite() { j.turn } else { 0.0 };
            if turn.to_bits() != j.turn.to_bits() { j.turn = turn; changed = true; }
            let root_turn = if j.root_turn.is_finite() { j.root_turn } else { 0.0 };
            if root_turn.to_bits() != j.root_turn.to_bits() { j.root_turn = root_turn; changed = true; }
            for v in [&mut j.push_along, &mut j.push_normal] {
                let s = if v.is_finite() { v.clamp(-MAX_SLIDE, MAX_SLIDE) } else { 0.0 };
                if s.to_bits() != v.to_bits() { *v = s; changed = true; }
            }
            let scale = if j.push_scale.is_finite() { (j.push_scale + 1.0).clamp(MIN_PUSHUP_SCALE, MAX_PUSHUP_SCALE) - 1.0 } else { 0.0 };
            if scale.to_bits() != j.push_scale.to_bits() { j.push_scale = scale; changed = true; }
            for v in [&mut j.x, &mut j.y] {
                let s = if v.is_finite() { v.clamp(-MAX_SLIDE, MAX_SLIDE) } else { 0.0 };
                if s.to_bits() != v.to_bits() {
                    *v = s;
                    changed = true;
                }
            }
        }
        changed || self.0.len() != before
    }
}

/// `R(angle)` about point `j`.
pub(crate) fn turn_about(j: Vec2, angle: f32) -> Affine {
    Affine::translate(j.x, j.y).mul(&Affine::rotate(angle)).mul(&Affine::translate(-j.x, -j.y))
}

fn wrapped_angle(value: f32) -> f32 {
    (value + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI
}

/// A LayerRig joint is a topological node, not an independently sliding
/// endpoint of every incident bone. Only a root may translate; all its outgoing
/// bones use the SAME slide. For children, the parent bone's tail is the unique
/// authoritative location of the shared joint, even for old mismatched files.
fn layer_rig_rest_anchor(arm: &Armature, b: &Bone) -> Vec2 {
    arm.bone_into(b.parent).filter(|parent| parent.layer_joint).map_or_else(
        || arm.bones.iter().find(|root| root.layer_joint && root.parent == b.parent).map_or(b.head, |root| root.head),
        |parent| parent.tail,
    )
}

// Topology stays fixed during a solve. Keep the first outgoing bone as
// the shared root driver even when solving a different branch.
#[derive(Clone, Copy)]
struct RigStep<'a> {
    bone: &'a Bone,
    driver: &'a Bone,
    root: bool,
}

impl<'a> RigStep<'a> {
    fn new(arm: &'a Armature, bone: &'a Bone) -> Self {
        let incoming = arm.bone_into(bone.parent).filter(|b| b.layer_joint);
        let driver = incoming.or_else(|| arm.bones.iter().find(|b| b.layer_joint && b.parent == bone.parent)).unwrap_or(bone);
        Self { bone, driver, root: incoming.is_none() }
    }

    fn anchor(self) -> Vec2 {
        if self.root { self.driver.head } else { self.driver.tail }
    }

    fn slide(self, pose: &Pose) -> Vec2 {
        if self.root { self.driver.allow_slide(pose.slide(self.driver.id)) } else { Vec2::ZERO }
    }
}

fn layer_rig_joint(arm: &Armature, b: &Bone, wp: &Affine, pose: &Pose) -> (Vec2, Affine, Vec2) {
    place_step(RigStep::new(arm, b), wp, pose)
}

fn place_step(step: RigStep<'_>, wp: &Affine, pose: &Pose) -> (Vec2, Affine, Vec2) {
    let b = step.bone;
    let anchor = step.anchor();
    let slide = step.slide(pose);
    let turn = pose.0.iter().find(|v| v.bone == step.driver.id)
        .map_or(0.0, |v| if step.root { v.root_turn } else { v.turn });
    let offset = slide_step(wp, slide);
    let center = wp.apply(anchor) + offset;
    // LayerRig's rest coordinates are in a single stage space; the bone's
    // rest transform cannot provide an alternative disconnected topology.
    let child = turn_about(center, b.allow(pose.angle(b.id)) + turn).mul(&Affine::translate(offset.x, offset.y).mul(wp));
    (center, child, slide)
}

/// Forward kinematics: the transform (in the layer's space) of every instance in `elements`
/// once `pose` turns the armature's joints. A root keeps its own transform; a child is placed
/// from its parent: `R_joint(angle) · parent · rest`. An instance whose parent isn't on the
/// keyframe keeps its own transform. A shape armature's joint nodes (ADR 0071) are placed
/// the same way from the shape's transform.
pub fn place(arm: &Armature, elements: &[Arc<Element>], pose: &Pose) -> HashMap<ElementId, Affine> {
    let resolved = arm.constrained_pose(pose);
    let pose = resolved.as_ref();
    let mut world: HashMap<ElementId, Affine> = elements.iter().map(|e| (e.id, e.transform)).collect();
    for b in &arm.bones {
        // Native rigs have one identity root joint in the armature coordinate system.
        // No proxy element is inserted in any keyframe or saved document.
        if (b.native.is_some() || b.layer_joint) && arm.bone_into(b.parent).is_none() { world.entry(b.parent).or_insert(Affine::IDENTITY); }
        let Some(wp) = world.get(&b.parent).copied() else { continue };
        // Shape and native joints are virtual; normal rigid children must exist.
        if b.shape.is_none() && b.native.is_none() && !b.layer_joint && !world.contains_key(&b.child) {
            continue;
        }
        let (_, wc, _) = if b.layer_joint { layer_rig_joint(arm, b, &wp, pose) } else {
            let (head, child) = joint(b, &wp, b.allow(pose.angle(b.id)), b.allow_slide(pose.slide(b.id)));
            (head, child, b.allow_slide(pose.slide(b.id)))
        };
        if wc.is_finite() {
            world.insert(b.child, wc);
        }
    }
    world
}

/// The layer-space step a joint slides by `s` (pixels along its parent `wp`'s x and y axes).
/// Exactly zero for no slide.
pub fn slide_step(wp: &Affine, s: Vec2) -> Vec2 {
    if s == Vec2::ZERO {
        return Vec2::ZERO;
    }
    let (ex, ey) = slide_axes(wp);
    ex * s.x + ey * s.y
}

/// The unit directions a joint on parent `wp` slides along: its x and y axes in layer space.
pub fn slide_axes(wp: &Affine) -> (Vec2, Vec2) {
    let ex = wp.apply_vector(Vec2::new(1.0, 0.0)).normalized();
    let ey = wp.apply_vector(Vec2::new(0.0, 1.0)).normalized();
    (if ex == Vec2::ZERO { Vec2::new(1.0, 0.0) } else { ex }, if ey == Vec2::ZERO { Vec2::new(0.0, 1.0) } else { ey })
}

/// One joint of forward kinematics: where bone `b`'s joint is and the transform of what it
/// moves, from its parent's transform `wp`, joint angle `a` and slide `s` (both as the joint
/// allows them). Without a slide this is exactly ADR 0043's `R_joint(a) · wp · rest`.
pub fn joint(b: &Bone, wp: &Affine, a: f32, s: Vec2) -> (Vec2, Affine) {
    let d = slide_step(wp, s);
    let base = wp.mul(&b.rest);
    if d == Vec2::ZERO {
        let j = wp.apply(b.head);
        return (j, turn_about(j, a).mul(&base));
    }
    let j = wp.apply(b.head) + d;
    (j, turn_about(j, a).mul(&Affine::translate(d.x, d.y).mul(&base)))
}

/// Puts the elements a bone moves (instances, whole shapes) where `pose` has them, and bends
/// every shape with bones inside it (copy-on-write: only what changes is cloned). Returns
/// whether anything changed.
pub fn apply(arm: &Armature, elements: &mut [Arc<Element>], pose: &Pose) -> bool {
    if arm.is_empty() {
        return false;
    }
    let mut moved = false;
    // An armature of one shape (ADR 0071) moves no element: only its outline bends.
    if arm.bones.iter().any(|b| b.shape.is_none()) {
        let world = place(arm, elements, pose);
        for e in elements.iter_mut() {
            if arm.bone_into(e.id).is_none() {
                continue;
            }
            if let Some(m) = world.get(&e.id)
                && *m != e.transform
            {
                Arc::make_mut(e).transform = *m;
                moved = true;
            }
        }
    }
    let skinned = skin::apply(arm, elements, pose);
    // Layer rigs never rewrite authored geometry or source transforms. Evaluation
    // obtains the rest elements afresh, then bends ALL shapes and parents ALL other
    // drawable elements to their closest bone, without selecting any members.
    let layer_moved = apply_layer_rig(arm, elements, pose);
    skinned || moved || layer_moved
}

/// The rest skeleton is authored in stage space. Every virtual child has an
/// identity rest frame; its posed FK matrix therefore maps rest points into pose.
pub fn layer_segments(arm: &Armature) -> Vec<(BoneId, Vec2, Vec2)> {
    arm.bones.iter().filter(|b| b.layer_joint).map(|b| (b.id, layer_rig_rest_anchor(arm, b), b.tail)).collect()
}

/// Editable endpoint capture areas for the modern geodesic binder.
pub fn layer_attractions(arm: &Armature) -> Vec<(BoneId, f32, f32)> {
    arm.bones.iter().filter(|b| b.layer_joint).map(|b| (b.id, b.attraction_head, b.attraction_tail)).collect()
}

pub fn layer_captures(arm: &Armature) -> Vec<skin::Capture> {
    arm.bones.iter().filter(|b| b.layer_joint).map(|b| skin::Capture {
        bone: b.id,
        head_inner: b.head_inner(), head_outer: b.attraction_head,
        tail_inner: b.tail_inner(), tail_outer: b.attraction_tail,
    }).collect()
}

pub(crate) fn active_layer_pushups(arm: &Armature, pose: &Pose) -> Vec<BoneAt> {
    let mut circles = pushup_circles(arm, &[], pose);
    circles.retain(|b| b.pushup_enabled && b.pushup_base > 0.0 && b.pushup_falloff_radius > 0.0 &&
        (b.pushup_center != b.head || (b.pushup_radius / b.pushup_base - 1.0).abs() >= 1e-6));
    circles
}

/// Rest-space weights shared by deformation and the binding inspector.
pub fn warp_pin_bindings(warp: &crate::warp::Warp, xf: Affine, rule: anicraft_geom::FillRule, segments: &[(BoneId, Vec2, Vec2)], captures: &[skin::Capture], method: SkinningMethod, iterations: u16, regions: &skin::BindRegionFields) -> (Vec<Vec2>, Vec<skin::Binding>) {
        let sites: Vec<_> = warp.pins.iter().map(|p| xf.apply(p.rest)).collect();
        let contours = warp.rest.flatten(&xf, 0.75);
        let mut bindings = match method {
            SkinningMethod::Geodesic => skin::surface_geodesic_with_capture(&sites, &contours, rule, segments, captures),
            SkinningMethod::Harmonic => skin::surface_harmonic_with_capture(&sites, &contours, rule, segments, captures, iterations),
        }.unwrap_or_else(|| skin::geodesic_polyline_bindings_with_capture(&sites, segments, false, captures));
        // A surface solve can succeed while leaving sites outside its sampled domain unbound.
        // Fall back per site, before explicit Bind Regions (which may intentionally zero weights).
        if bindings.len() != sites.len() || bindings.iter().any(|b| b.bones.is_empty()) {
            let fallback = skin::geodesic_polyline_bindings_with_capture(&sites, segments, false, captures);
            if bindings.len() != sites.len() { bindings = fallback; }
            else { for (b, f) in bindings.iter_mut().zip(fallback) { if b.bones.is_empty() { *b = f; } } }
        }
        regions.apply(sites.iter().copied(), &mut bindings);
    (sites, bindings)
}

/// Immutable layer-local skinning data, also used by the Asset Warp overlay
/// and commands so the editor and the renderer agree on pin positions.
pub struct LayerPinRig {
    segments: Vec<(BoneId, Vec2, Vec2)>,
    captures: Vec<skin::Capture>,
    transforms: HashMap<BoneId, Affine>,
    circles: Vec<BoneAt>,
    regions: skin::BindRegionFields,
    method: SkinningMethod,
    iterations: u16,
}

impl LayerPinRig {
    pub fn at(doc: &crate::Document, tl: &crate::Timeline, layer: crate::LayerId, frame: u32) -> Option<Self> {
        let bones = tl.bone_sublayer(layer)?;
        let (arm, pose) = crate::eval::scoped_skeleton(doc, tl, bones, layer, frame, None)?;
        Self::new(&arm, &pose)
    }

    fn new(arm: &Armature, pose: &Pose) -> Option<Self> {
        if arm.t_pose { return None; }
        let segments = layer_segments(arm);
        if segments.is_empty() { return None; }
        let placed = place(arm, &[], pose);
        let transforms: HashMap<_, _> = arm.bones.iter().filter(|b| b.layer_joint)
            .filter_map(|b| placed.get(&b.child).copied().map(|m| (b.id, m))).collect();
        let circles = active_layer_pushups(arm, pose);
        if circles.is_empty() && transforms.values().all(|m| *m == Affine::IDENTITY) { return None; }
        Some(Self { segments, captures: layer_captures(arm), transforms, circles,
            regions: skin::BindRegionFields::new(arm), method: arm.skinning_method, iterations: arm.harmonic_iterations })
    }

    // Weights belong to the rest sites. Transform the animated pin, including
    // its hand-authored offset. Push-up translates the pin's local frame.
    pub fn pin_maps(&self, warp: &crate::warp::Warp, xf: Affine, rule: anicraft_geom::FillRule) -> Vec<Affine> {
        let Some(inv) = xf.inverse() else { return vec![Affine::IDENTITY; warp.pins.len()] };
        if !warp.bind_pins { return vec![Affine::IDENTITY; warp.pins.len()]; }
        if warp.pins.is_empty() { return Vec::new(); }
        let (sites, bindings) = warp_pin_bindings(warp, xf, rule, &self.segments, &self.captures, self.method, self.iterations, &self.regions);
        sites.into_iter().zip(bindings).map(|(site, binding)| {
            let mut blend = Affine::IDENTITY;
            for skin::Influence(id, weight) in binding.bones {
                if let Some(m) = self.transforms.get(&id) {
                    for i in 0..6 { blend.m[i] += weight * (m.m[i] - Affine::IDENTITY.m[i]); }
                }
            }
            let shift = pushup_displacement(&self.circles, blend.apply(site));
            blend.m[4] += shift.x;
            blend.m[5] += shift.y;
            if blend == Affine::IDENTITY { return blend; }
            let local = inv.mul(&blend).mul(&xf);
            if local.is_finite() { local } else { Affine::IDENTITY }
        }).collect()
    }

    pub fn posed(&self, warp: &crate::warp::Warp, xf: Affine, rule: anicraft_geom::FillRule) -> crate::warp::Warp {
        let mut result = warp.clone();
        for (pin, map) in result.pins.iter_mut().zip(self.pin_maps(warp, xf, rule)) {
            let at = map.apply(pin.at);
            if at.is_finite() { pin.at = at; }
        }
        if warp.bind_contour {
            let mut probe = warp.clone();
            probe.bind_pins = true;
            probe.pins = warp.contour_constraints();
            let maps = self.pin_maps(&probe, xf, rule);
            for (mut pin, map) in probe.pins.into_iter().zip(maps) {
                let at = map.apply(pin.at);
                if at.is_finite() { pin.at = at; result.pins.push(pin); }
            }
        }
        result
    }
}

pub(crate) fn apply_layer_rig(arm: &Armature, elements: &mut [Arc<Element>], pose: &Pose) -> bool {
    let Some(rig) = LayerPinRig::new(arm, pose) else { return false };
    let LayerPinRig { segments, captures, transforms, circles, regions, .. } = &rig;
    let active_pushups = !circles.is_empty();
    let deform = |element: &mut Arc<Element>| {
        let mut changed = false;
        // A referenced clip is an independent controller even when authored
        // on the host artwork layer. Avoid following its own driven rig.
        if arm.joint_effectors.iter().any(|target| target.clip == element.id) { return false; }
        let original = element.transform;
        match &element.kind {
            crate::ElementKind::Shape(shape) => {
                let Some(inv) = original.inverse() else { return false };
                // A live pinned mesh owns the outline AND the bitmap UVs.
                // Never pass its bent outline through ordinary vertex skinning.
                if let Some(warp) = shape.live_warp() {
                    let posed = rig.posed(warp, original, shape.fill_rule);
                    if posed.pins == warp.pins { return false; }
                    if let crate::ElementKind::Shape(sh) = &mut Arc::make_mut(element).kind {
                        sh.set_warp(posed);
                        return true;
                    }
                    return false;
                }
                let mut skin = skin::Skin::new(element.id, shape.path.clone());
                skin.points = if arm.skinning_method == SkinningMethod::Harmonic {
                    skin::harmonic_path_bindings_with_capture(&skin.rest, &original, shape.fill_rule, shape.fill.is_some(), shape.stroke.as_ref().map(|s| s.width), segments, captures, arm.harmonic_iterations, arm.harmonic_open_width)
                } else if shape.fill.is_some() {
                    skin::geodesic_filled_path_bindings_with_capture(&skin.rest, &original, shape.fill_rule, segments, captures)
                } else { skin::geodesic_path_bindings_with_capture(&skin.rest, &original, segments, captures) };
                let local_matrices: HashMap<BoneId, Affine> = transforms.iter().map(|(id, m)| (*id, inv.mul(m).mul(&original))).collect();
                regions.apply(skin::anchors(&skin.rest).into_iter().map(|p| original.apply(p)), &mut skin.points);
                let bent = skin::deform_with_matrices(&skin, &local_matrices);
                let bent = if active_pushups {
                    let remap = |p: Vec2| { let q = original.apply(p); inv.apply(q + pushup_displacement(circles, q)) };
                    Arc::new(anicraft_geom::Path { cmds: bent.cmds.iter().map(|c| match *c {
                        anicraft_geom::PathCmd::MoveTo(p) => anicraft_geom::PathCmd::MoveTo(remap(p)),
                        anicraft_geom::PathCmd::LineTo(p) => anicraft_geom::PathCmd::LineTo(remap(p)),
                        anicraft_geom::PathCmd::QuadTo(h, p) => anicraft_geom::PathCmd::QuadTo(remap(h), remap(p)),
                        anicraft_geom::PathCmd::CubicTo(h, j, p) => anicraft_geom::PathCmd::CubicTo(remap(h), remap(j), remap(p)),
                        anicraft_geom::PathCmd::Close => anicraft_geom::PathCmd::Close,
                    }).collect() })
                } else { bent };
                if *bent != *shape.path {
                    if let crate::ElementKind::Shape(sh) = &mut Arc::make_mut(element).kind { sh.path = bent; changed = true; }
                }
            },
            crate::ElementKind::Camera => {},
            // Symbols are rigidly parented to the bone closest to their origin.
            // Text, groups and placed art follow the same whole-object rule.
            _ => {
                let origin = original.translation();
                let nearest = segments.iter().min_by(|a, b| {
                    let da = anicraft_geom::segment_distance(origin, a.1, a.2);
                    let db = anicraft_geom::segment_distance(origin, b.1, b.2);
                    da.total_cmp(&db)
                });
                if let Some((id, _, _)) = nearest && let Some(m) = transforms.get(id) {
                    let next = m.mul(&original);
                    if next.is_finite() && next != original { Arc::make_mut(element).transform = next; changed = true; }
                }
            }
        }
        changed
    };
    // Avoid dispatching a layer containing only inexpensive rigid transforms.
    if rayon::current_num_threads() > 1 && elements.iter().filter(|el| matches!(el.kind, crate::ElementKind::Shape(_))).take(2).count() == 2 {
        use rayon::prelude::*;
        elements.par_iter_mut().map(deform).reduce(|| false, |a, b| a | b)
    } else {
        elements.iter_mut().map(deform).fold(false, |a, b| a | b)
    }
}

/// The pose layer `layer` has at `frame`: its covering keyframe's, or, inside a tween, the pose
/// between that keyframe's and the next one's at the tween's eased time. Exact at keyframes.
/// `None` without an armature or on an empty frame.
pub fn pose_at(layer: &Layer, frame: u32) -> Option<Pose> {
    let arm = layer.bone_data_at(frame).filter(|_| layer.kind == crate::LayerKind::Armature)?;
    if arm.t_pose { return Some(Pose::default()); }
    let idx = layer.keyframe_index_at(frame)?;
    let kf: &Keyframe = layer.keyframes.get(idx)?;
    let here = kf.pose.allowed(arm);
    let (Some(tween), None) = (&kf.tween, &kf.motion) else { return Some(here) };
    let Some(next) = layer.keyframes.get(idx + 1) else { return Some(here) };
    if layer.discrete_phase || next.start != kf.end() || frame == kf.start {
        return Some(here);
    }
    // A pose may interpolate only when both keys describe the same skeleton.
    // Different bone sets or hierarchies are independent authored states.
    let Some(next_arm) = layer.bone_data_at(next.start) else { return Some(here) };
    let compatible = arm.bones.len() == next_arm.bones.len() && arm.bones.iter().zip(&next_arm.bones).all(|(a, b)| a.id == b.id && a.parent == b.parent && a.child == b.child && a.shape == b.shape && a.native == b.native && a.layer_joint == b.layer_joint);
    if !compatible { return Some(here); }
    let t = tween.easing.apply((frame - kf.start) as f32 / kf.duration.max(1) as f32);
    Some(kf.pose.lerp(&next.pose, t, arm))
}

/// Where a bone is drawn: its joint (head) and end (tail), in the layer's space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoneAt {
    pub id: BoneId,
    pub head: Vec2,
    pub tail: Vec2,
    /// The joint angle (radians, as the joint allows it).
    pub angle: f32,
    /// How far the joint slides (pixels along its parent's axes, as the joint allows it).
    pub slide: Vec2,
    /// Evaluated Pushup circle, oriented automatically by the posed bone.
    pub pushup_center: Vec2,
    pub pushup_radius: f32,
    pub pushup_base: f32,
    /// Independent influence radius measured from the joint (not its offset circle).
    pub pushup_falloff_radius: f32,
    pub pushup_enabled: bool,
}

/// Every bone's joint and end with the instances in `elements` placed as they show (posed:
/// what [`crate::evaluate_layer_elements`] gives on an armature layer).
pub fn bones_at(arm: &Armature, elements: &[Arc<Element>], pose: &Pose) -> Vec<BoneAt> {
    let resolved = arm.constrained_pose(pose);
    let pose = resolved.as_ref();
    // The elements are where they show. Joint nodes inside shapes are no elements: forward
    // kinematics places them from what they hang from.
    let mut world: HashMap<ElementId, Affine> = elements.iter().map(|e| (e.id, e.transform)).collect();
    for b in arm.bones.iter().filter(|b| b.shape.is_some() || b.native.is_some() || b.layer_joint) {
        if (b.native.is_some() || b.layer_joint) && arm.bone_into(b.parent).is_none() { world.entry(b.parent).or_insert(Affine::IDENTITY); }
        let Some(wp) = world.get(&b.parent).copied() else { continue };
        let (_, wc, _) = if b.layer_joint { layer_rig_joint(arm, b, &wp, pose) } else {
            let (head, child) = joint(b, &wp, b.allow(pose.angle(b.id)), b.allow_slide(pose.slide(b.id)));
            (head, child, b.allow_slide(pose.slide(b.id)))
        };
        if wc.is_finite() {
            world.insert(b.child, wc);
        }
    }
    arm.bones
        .iter()
        .filter_map(|b| {
            let (wp, wc) = (world.get(&b.parent)?, world.get(&b.child)?);
            let (head, slide) = if b.layer_joint {
                let (head, _, slide) = layer_rig_joint(arm, b, wp, pose);
                (head, slide)
            } else {
                let slide = b.allow_slide(pose.slide(b.id));
                (wp.apply(b.head) + slide_step(wp, slide), slide)
            };
            let tail = wc.apply(b.tail);
            let tangent = (tail - head).normalized();
            let tangent = if tangent == Vec2::ZERO { Vec2::new(1.0, 0.0) } else { tangent };
            let pushup = if b.layer_joint { arm.joint_pushup(b.parent) } else { b.pushup };
            let (along, normal, scale) = pushup.allowed(pose.pushup(b.id).0, pose.pushup(b.id).1, pose.pushup(b.id).2);
            Some(BoneAt { id: b.id, head, tail, angle: b.allow(pose.angle(b.id)), slide,
                pushup_center: head + tangent * along + tangent.perp() * normal,
                pushup_radius: pushup.radius * scale,
                pushup_base: pushup.radius,
                pushup_falloff_radius: pushup.falloff(),
                pushup_enabled: pushup.enabled,
            })
        })
        .collect()
}

/// One Pushup circle per *joint*, not one per incident bone. This prevents
/// doubled correction at branches and covers terminal joints as well as roots.
/// Legacy shape/instance armatures continue to use their original per-bone data.
pub fn pushup_circles(arm: &Armature, elements: &[Arc<Element>], pose: &Pose) -> Vec<BoneAt> {
    let placed = bones_at(arm, elements, pose);
    if !arm.is_layer_rig() { return placed; }
    let mut visited = HashSet::new();
    let mut circles = Vec::new();
    for at in &placed {
        let Some(bone) = arm.bone(at.id) else { continue };
        for (joint, center) in [(bone.parent, at.head), (bone.child, at.tail)] {
            if !visited.insert(joint) { continue; }
            let style = arm.joint_pushup(joint);
            let driver = arm.bones.iter().find(|next| next.parent == joint).map(|next| next.id).unwrap_or(at.id);
            let driven = placed.iter().find(|next| next.id == driver).unwrap_or(at);
            let tangent = (driven.tail - driven.head).normalized();
            let tangent = if tangent == Vec2::ZERO { Vec2::new(1.0, 0.0) } else { tangent };
            let (along, normal, scale) = style.allowed(pose.pushup(driver).0, pose.pushup(driver).1, pose.pushup(driver).2);
            circles.push(BoneAt {
                head: center, tail: center + tangent, id: driver,
                pushup_center: center + tangent * along + tangent.perp() * normal,
                pushup_radius: style.radius * scale,
                pushup_base: style.radius,
                pushup_falloff_radius: style.falloff(),
                pushup_enabled: style.enabled,
                ..*at
            });
        }
    }
    circles
}

/// Positional correction from all active Pushup circles. This is a separate,
/// additive local volume modifier *after* normal bone skinning. Neutral radius
/// and zero offset are exactly identity, so changing joint positions at bind
/// time never changes the authored reference geometry. All calculations occur
/// in layer coordinates; the circle frame rotates with the joint tangent.
pub fn pushup_displacement(bones: &[BoneAt], point: Vec2) -> Vec2 {
    let mut delta = Vec2::ZERO;
    for b in bones.iter().filter(|b| b.pushup_enabled && b.pushup_base > 0.0 && b.pushup_falloff_radius > 0.0) {
        let shift = b.pushup_center - b.head;
        let scale = b.pushup_radius / b.pushup_base;
        if shift == Vec2::ZERO && (scale - 1.0).abs() < 1e-6 { continue; }
        let distance = (point - b.head).length();
        let t = (1.0 - distance / b.pushup_falloff_radius).clamp(0.0, 1.0);
        if t == 0.0 { continue; }
        let weight = t * t * (3.0 - 2.0 * t);
        delta = delta + (shift + (point - b.head) * (scale - 1.0)) * weight;
    }
    if delta.is_finite() { delta } else { Vec2::ZERO }
}

/// Layer point `p` in the space of the instance (or joint node) bone `id` moves, with the
/// armature posed by `pose`: the `local` for [`solve`] that makes the grabbed point follow a drag
/// from where it is, so grabbing a bone along its length never snaps its end to the pointer.
pub fn grab_point(arm: &Armature, elements: &[Arc<Element>], pose: &Pose, id: BoneId, p: Vec2) -> Option<Vec2> {
    let child = arm.bone(id)?.child;
    let q = place(arm, elements, pose).get(&child)?.inverse()?.apply(p);
    (q.x.is_finite() && q.y.is_finite()).then_some(q)
}

/// What a solve came to.
#[derive(Clone, Debug, PartialEq)]
pub struct Solved {
    /// The new pose (every bone of the armature).
    pub pose: Pose,
    /// How far the effector ended from the target.
    pub error: f32,
    /// How many bones the drag could turn (0: the bone is pinned, or hangs from a pinned one).
    pub chain: usize,
}

/// The bones a drag of bone `id` may turn: `id` and the bones it hangs from, up to the first
/// that must stay put: a pinned bone, or one a pinned bone hangs from (turning it would move
/// the pinned bone).
pub fn movable_chain(arm: &Armature, id: BoneId) -> Vec<&Bone> {
    let frozen: HashSet<BoneId> = arm.bones.iter().filter(|b| arm.joint_pinned(b.child)).flat_map(|p| arm.chain(p.id)).map(|b| b.id).collect();
    arm.chain(id).into_iter().take_while(|b| !frozen.contains(&b.id)).collect()
}

/// Inverse kinematics: bring a point in a bone's child space to a layer-space target. The
/// supplied `pose` is the continuity reference; it is not replaced by the T-pose when solving
/// a new keyframe. Hard pins, angle limits and the historical instance/shape skeletons work as
/// before. Preferred solutions preserve both local angles and world-space bone directions.
pub fn solve(arm: &Armature, elements: &[Arc<Element>], pose: &Pose, id: BoneId, local: Vec2, target: Vec2) -> Option<Solved> {
    solve_limited(arm, elements, pose, id, local, target, IK_SWEEPS)
}

// Include fixed ancestors above the movable chain. Constraints still
// see the entire rig, but only ancestors contribute to this endpoint.
fn ik_endpoint<'a>(arm: &'a Armature, elements: &'a [Arc<Element>], bone: &'a Bone, local: Vec2)
    -> impl Fn(&Pose) -> Option<(HashMap<ElementId, Affine>, Vec2)> + 'a
{
    let path = if bone.layer_joint && elements.is_empty() {
        let chain = arm.chain(bone.id);
        if chain.iter().all(|b| b.layer_joint) && chain.last().is_some_and(|b| arm.bone_into(b.parent).is_none()) {
            chain.into_iter().rev().map(|b| RigStep::new(arm, b)).collect::<Vec<_>>()
        } else { Vec::new() }
    } else { Vec::new() };
    move |pose| {
        if path.is_empty() {
            let world = place(arm, elements, pose);
            let endpoint = world.get(&bone.child)?.apply(local);
            return Some((world, endpoint));
        }
        let resolved = arm.constrained_pose(pose);
        let mut world = HashMap::with_capacity(path.len());
        let mut wp = Affine::IDENTITY;
        for &step in &path {
            world.insert(step.bone.parent, wp);
            wp = place_step(step, &wp, &resolved).1;
            if !wp.is_finite() { return None; }
        }
        Some((world, wp.apply(local)))
    }
}

/// Bounded IK for procedural effectors. The same continuity-aware solver is used for interactive
/// drags and for clip-driven targets, but procedural evaluations have a smaller iteration budget.
pub fn solve_limited(arm: &Armature, elements: &[Arc<Element>], pose: &Pose, id: BoneId, local: Vec2, target: Vec2, max_sweeps: usize) -> Option<Solved> {
    solve_limited_with_links(arm, elements, pose, id, local, target, max_sweeps, &arm.angle_links)
}

pub(crate) fn solve_limited_with_links(arm: &Armature, elements: &[Arc<Element>], pose: &Pose, id: BoneId, local: Vec2, target: Vec2, max_sweeps: usize, links: &[AngleLink]) -> Option<Solved> {
    let bone = arm.bone(id)?;
    if !(local.x.is_finite() && local.y.is_finite() && target.x.is_finite() && target.y.is_finite()) {
        return None;
    }
    let chain = movable_chain(arm, id);
    let effector = ik_endpoint(arm, elements, bone, local);
    let reference = pose.allowed(arm);
    let start = effector(&reference)?.1;
    if chain.is_empty() {
        let error = start.distance(target);
        return Some(Solved { pose: reference, error, chain: 0 });
    }
    if !arm.is_layer_rig() {
        let (mut output, mut error) = ccd_legacy(arm, &chain, &effector, reference, target, false, max_sweeps);
        if error > IK_TOLERANCE && chain.iter().any(|b| b.slides() && (!b.layer_joint || arm.bone_into(b.parent).is_none())) {
            let (next, miss) = ccd_legacy(arm, &chain, &effector, output.clone(), target, true, max_sweeps);
            if miss < error { (output, error) = (next, miss); }
        }
        return Some(Solved { pose: output, error, chain: chain.len() });
    }

    // The first candidate is warm-started from the pose being edited. A ninety-degree trust
    // region keeps CCD's singularity kicks from jumping to a mirrored configuration.
    let mut candidates = Vec::<(Pose, f32)>::new();
    candidates.push(ccd(arm, &chain, &effector, reference.clone(), &reference, target, false, max_sweeps, Some(IK_PREFERRED_TURN)));
    let primary_error = candidates[0].1;
    let primary_turn = chain.iter().map(|b| wrapped_angle(candidates[0].0.angle(b.id) - reference.angle(b.id)).abs()).fold(0.0f32, f32::max);

    // If the first branch stalls or bends close to the trust boundary, try both elbow signs.
    // These are *bounded* restarts, not random kicks or a reset to the T-pose. Never visit an
    // unrelated branch while ordinary small moves already reach their targets smoothly.
    if max_sweeps > 0 && (primary_error > IK_SELECTION_TOLERANCE || primary_turn > IK_PREFERRED_TURN * 0.75) {
        let mut seeds = Vec::with_capacity(4);
        let indices = [0usize, chain.len() / 2];
        for (which, index) in indices.into_iter().enumerate() {
            if which == 1 && index == indices[0] { continue; }
            let b = chain[index];
            for sign in [-1.0f32, 1.0] {
                let mut seed = reference.clone();
                let next = b.allow(reference.angle(b.id) + sign * 0.28);
                if next == reference.angle(b.id) { continue; }
                seed.set(b.id, next);
                seeds.push(seed);
            }
        }
        let retry = |seed| ccd(arm, &chain, &effector, seed, &reference, target, false, max_sweeps.min(256), Some(IK_PREFERRED_TURN));
        // Indexed collection preserves the original tie-breaking order.
        if seeds.len() > 1 && chain.len() >= 3 && max_sweeps >= 64 && rayon::current_num_threads() > 1 {
            use rayon::prelude::*;
            candidates.extend(seeds.into_par_iter().map(retry).collect::<Vec<_>>());
        } else {
            candidates.extend(seeds.into_iter().map(retry));
        }
    }

    // A genuinely large target displacement can require >90 degrees of articulation. Unlike a
    // hard angle limit, continuity is a preference; allow that move only when all nearby poses
    // still miss the target. Candidate scoring penalizes abrupt local *and world* flips.
    if candidates.iter().all(|(_, error)| *error > IK_SELECTION_TOLERANCE) && max_sweeps > 0 {
        candidates.push(ccd(arm, &chain, &effector, reference.clone(), &reference, target, false, max_sweeps, None));
    }

    let active: Vec<_> = links.iter().filter(|link| link.enabled && link.stiffness > 0.0
        && chain.iter().any(|b| b.parent == link.joint && (b.id == link.first || b.id == link.second))).collect();
    if !active.is_empty() && chain.len() >= 2 && max_sweeps > 0 {
        let primary = candidates[0].0.clone();
        spring_branches(arm, &chain, &effector, &primary, target, &mut candidates);
        if chain.len() > 2 {
            // Starting from the authored pose leaves the other hinges relaxed.
            spring_branches(arm, &chain, &effector, &reference, target, &mut candidates);
        }
        // Never exchange a reachable controller for lower spring energy.
        let closest = candidates.iter().map(|c| c.1).fold(f32::INFINITY, f32::min);
        if closest.is_finite() {
            candidates.retain(|c| c.1 <= IK_SELECTION_TOLERANCE.max(closest + 1e-4));
        }
    }
    if candidates.len() == 1 && candidates[0].1 <= IK_TOLERANCE {
        let (pose, error) = candidates.swap_remove(0);
        return Some(Solved { pose, error, chain: chain.len() });
    }
    let reference_bones = bones_at(arm, elements, &reference);
    let mut chosen = 0;
    let mut best_score = f32::INFINITY;
    for (i, (candidate, error)) in candidates.iter().enumerate() {
        let score = ik_candidate_cost(arm, elements, &chain, &reference, &reference_bones, &active, candidate, *error);
        if score < best_score {
            best_score = score;
            chosen = i;
        }
    }
    let (mut result, mut error) = candidates.swap_remove(chosen);

    // Preserve the existing rule: only use joint sliding if rotating cannot reach the target.
    // A LayerRig permits only shared root slide; the CCD slide branch enforces that invariant.
    if error > IK_SELECTION_TOLERANCE && chain.iter().any(|b| b.slides() && (!b.layer_joint || arm.bone_into(b.parent).is_none())) {
        let (alternative, miss) = ccd(arm, &chain, &effector, result.clone(), &reference, target, true, max_sweeps.min(256), Some(IK_PREFERRED_TURN));
        let selected_score = ik_candidate_cost(arm, elements, &chain, &reference, &reference_bones, &active, &result, error);
        let alternate_score = ik_candidate_cost(arm, elements, &chain, &reference, &reference_bones, &active, &alternative, miss);
        if alternate_score < selected_score {
            (result, error) = (alternative, miss);
        }
    }
    Some(Solved { pose: result, error, chain: chain.len() })
}

/// A clip-driven target is different from an interactive IK drag: at full
/// strength the controller is expected to stay attached throughout animation.
/// Keep the continuity-aware solve as the first choice, then prefer a closer
/// positional solution if it misses. A single free controller may also move its
/// unpinned root when no rotation of the chain can reach the target. Multiple
/// controllers cannot each translate the same root independently.
pub fn solve_effector_target(arm: &Armature, elements: &[Arc<Element>], pose: &Pose, id: BoneId, local: Vec2, target: Vec2, max_sweeps: usize, allow_root_slide: bool) -> Option<Solved> {
    solve_effector_target_with_links(arm, elements, pose, id, local, target, max_sweeps, allow_root_slide, &arm.angle_links)
}

pub(crate) fn solve_effector_target_with_links(arm: &Armature, elements: &[Arc<Element>], pose: &Pose, id: BoneId, local: Vec2, target: Vec2, max_sweeps: usize, allow_root_slide: bool, links: &[AngleLink]) -> Option<Solved> {
    let mut result = solve_limited_with_links(arm, elements, pose, id, local, target, max_sweeps, links)?;
    if !arm.is_layer_rig() || result.error <= IK_SELECTION_TOLERANCE { return Some(result); }
    let bone = arm.bone(id)?;
    let chain = movable_chain(arm, id);
    if chain.is_empty() { return Some(result); }
    let reference = pose.allowed(arm);
    let effector = ik_endpoint(arm, elements, bone, local);
    // An intentionally moving controller values an exact reachable target
    // more strongly than the ordinary pointer-drag solver's pose preference.
    // Warm-starting from that solver keeps the previous bend when possible.
    let (refined, miss) = ccd(arm, &chain, &effector, result.pose.clone(), &reference, target, false, max_sweeps.max(96), None);
    if miss.is_finite() && miss + 0.1 < result.error && (result.error > 4.0 || chain.iter().all(|b| wrapped_angle(refined.angle(b.id) - reference.angle(b.id)).abs() <= IK_PREFERRED_TURN)) {
        result.pose = refined;
        result.error = miss;
    }
    if result.error <= IK_SELECTION_TOLERANCE || !allow_root_slide { return Some(result); }
    let root = chain.last().copied()?;
    if !root.layer_joint || arm.bone_into(root.parent).is_some() || arm.joint_pinned(root.parent) { return Some(result); }
    // Root motion must never move a pinned descendant or fight another clip
    // controlling this rig. Non-root motion remains the first IK solution.
    if arm.bones.iter().any(|b| arm.joint_pinned(b.child) && arm.chain(b.id).last().is_some_and(|r| r.parent == root.parent)) { return Some(result); }
    let (_, current) = effector(&result.pose)?;
    let residual = target - current;
    let first_root = arm.bones.iter().find(|b| b.layer_joint && b.parent == root.parent)?;
    let slide = first_root.allow_slide(result.pose.slide(first_root.id) + residual);
    if slide != result.pose.slide(first_root.id) {
        for sibling in arm.bones.iter().filter(|b| b.layer_joint && b.parent == root.parent) {
            result.pose.set_slide(sibling.id, slide);
        }
        result.error = effector(&result.pose)?.1.distance(target);
    }
    Some(result)
}

// Rotate two pivots while keeping all intervening local angles fixed. The
// two circles give both bend signs, even if CCD already hit the target.
// Re-evaluate FK after limits and any interactive pose constraints.
fn spring_branches(arm: &Armature, chain: &[&Bone], effector: &Effector<'_>, seed: &Pose,
    target: Vec2, candidates: &mut Vec<(Pose, f32)>) {
    let Some((world, end)) = effector(seed) else { return };
    let pivot = |bone: &Bone| {
        let step = RigStep::new(arm, bone);
        world.get(&bone.parent).map(|wp| wp.apply(step.anchor()) + slide_step(wp, step.slide(seed)))
    };
    let root = chain.len() - 1;
    // Bound extra FK work on long chains while sampling both ends.
    let count = root.min(16);
    for sample in 0..count {
        let i = sample * (root - 1) / (count - 1).max(1);
        let distal = chain[i];
        let Some(elbow) = pivot(distal) else { continue };
        for j in [i + 1, root] {
            let proximal = chain[j];
            let Some(base) = pivot(proximal) else { continue };
            let (u, v, goal) = (elbow - base, end - elbow, target - base);
            let (a, b, d) = (u.length(), v.length(), goal.length());
            if a.min(b).min(d) > 1e-5 {
                let opening = ((d*d - a*a - b*b) / (2.0*a*b)).clamp(-1.0, 1.0).acos();
                let bend = u.cross(v).atan2(u.dot(v));
                let aim = u.cross(goal).atan2(u.dot(goal));
                for sign in [-1.0f32, 1.0] {
                    let theta = sign * opening;
                    let shoulder = aim - (b * theta.sin()).atan2(a + b * theta.cos());
                    let mut trial = seed.clone();
                    for (bone, by) in [(proximal, shoulder), (distal, theta - bend)] {
                        trial.set(bone.id, bone.allow(seed.angle(bone.id) + wrapped_angle(by)));
                    }
                    if let Some((_, at)) = effector(&trial) {
                        candidates.push((trial, at.distance(target)));
                    }
                    if opening.sin().abs() < 1e-6 { break; }
                }
            }
            if i + 1 == root { break; }
        }
    }
}

// Evaluate signed angles on the displayed rays. Incoming rays point back
// to their heads. This includes joint rotation channels and sibling links.
fn spring_cost(arm: &Armature, links: &[&AngleLink], shown: &[BoneAt]) -> f32 {
    let mut energy = 0.0;
    for link in links {
        let ray = |id: BoneId| {
            let bone = arm.bone(id)?;
            let at = shown.iter().find(|at| at.id == id)?;
            if bone.parent == link.joint { Some(at.tail - at.head) }
            else if bone.child == link.joint { Some(at.head - at.tail) }
            else { None }
        };
        let (Some(u), Some(v)) = (ray(link.first), ray(link.second)) else { continue };
        if u.length().min(v.length()) < 1e-5 { continue; }
        let strain = wrapped_angle(u.cross(v).atan2(u.dot(v)) - link.rest_angle);
        energy += link.stiffness.clamp(0.0, 1.0) * strain * strain;
    }
    energy
}

/// Stage-space pose comparison: local joint angles alone miss flips caused by an ancestor.
/// Evaluate the actual bone rays too, so a nearly unchanged endpoint never wins at the price
/// of a limb suddenly reversing its world-space direction. Angles beyond 90° have a much
/// steeper penalty, but are still available for genuinely large motions.
fn ik_candidate_cost(arm: &Armature, elements: &[Arc<Element>], chain: &[&Bone], reference: &Pose, reference_bones: &[BoneAt], links: &[&AngleLink], pose: &Pose, error: f32) -> f32 {
    if !error.is_finite() { return f32::INFINITY; }
    let shown = bones_at(arm, elements, pose);
    let mut deviation = 0.0f32;
    for b in chain {
        let local = (pose.angle(b.id) - reference.angle(b.id)).abs();
        deviation += local * local + 150.0 * (local - IK_PREFERRED_TURN).max(0.0).powi(2);
        let previous = reference_bones.iter().find(|at| at.id == b.id);
        let current = shown.iter().find(|at| at.id == b.id);
        if let (Some(a), Some(c)) = (previous, current) {
            let (u, v) = (a.tail - a.head, c.tail - c.head);
            if u.length() > 1e-6 && v.length() > 1e-6 {
                let direction = u.cross(v).atan2(u.dot(v)).abs();
                deviation += 0.5 * direction * direction + 150.0 * (direction - IK_PREFERRED_TURN).max(0.0).powi(2);
            }
        }
    }
    // Once the effector is within a sub-pixel distance, select the least distorted solution
    // instead of chasing an irrelevant extra 0.01 px at the expense of a flipped elbow.
    let miss = (error - IK_SELECTION_TOLERANCE).max(0.0);
    // Keep the historical continuity penalty for unsprung chains. With
    // springs, bound the flip penalty so a 90-degree crossing cannot
    // overwhelm a stiff link. Weak springs still favour continuity.
    let cost = if links.is_empty() { miss * miss + deviation } else {
        let stiffness = links.iter().map(|l| l.stiffness).fold(0.0f32, f32::max).clamp(0.0, 1.0);
        let continuity = deviation / (1.0 + stiffness * deviation);
        miss * miss + continuity + 16.0 * spring_cost(arm, links, &shown)
    };
    if cost.is_finite() { cost } else { f32::INFINITY }
}

/// The effector (with every instance's placement) for a pose; see [`solve`].
type Effector<'a> = dyn Fn(&Pose) -> Option<(HashMap<ElementId, Affine>, Vec2)> + 'a;

/// Unmodified R172 solver for historical instance/shape armatures. Keep their old accuracy,
/// joint slide rules and deterministic recovery behaviour; LayerRig uses the new solver below.
fn ccd_legacy(arm: &Armature, chain: &[&Bone], effector: &Effector<'_>, mut pose: Pose, target: Vec2, slide: bool, max_sweeps: usize) -> (Pose, f32) {
    let chain: Vec<(BoneId, ElementId, Vec2)> = chain.iter().map(|b| (b.id, b.parent, b.head)).collect();
    let Some((_, start)) = effector(&pose) else { return (pose, f32::INFINITY) };
    let mut error = start.distance(target);
    let mut best = (pose.clone(), error);
    let mut kicks = 0;
    for _ in 0..max_sweeps.min(IK_SWEEPS) {
        if error < best.1 {
            best = (pose.clone(), error);
        }
        if error <= IK_TOLERANCE || chain.is_empty() {
            break;
        }
        let Some((world, mut e)) = effector(&pose) else { break };
        let mut turned = 0.0f32;
        // From the dragged bone up: turning a joint moves only what is below it, so the joints
        // above keep the places this sweep began with.
        for &(b, parent, head) in &chain {
            let Some(wp) = world.get(&parent) else { continue };
            let Some(joint) = arm.bone(b) else { continue };
            let j = if joint.layer_joint { layer_rig_joint(arm, joint, wp, &pose).0 }
                else { wp.apply(head) + slide_step(wp, pose.slide(b)) };
            let (u, v) = (e - j, target - j);
            if u.length() >= 1e-6 && v.length() >= 1e-6 {
                let want = u.cross(v).atan2(u.dot(v));
                let cur = pose.angle(b);
                let next = joint.allow(cur + want);
                let by = next - cur;
                if by != 0.0 {
                    pose.set(b, next);
                    e = turn_about(j, by).apply(e);
                    turned = turned.max(by.abs());
                }
            }
            // Then slide the joint (and all below it) toward the target, along the axes it
            // slides on: the effector moves by the same step.
            if slide && joint.slides() && (!joint.layer_joint || arm.bone_into(joint.parent).is_none()) {
                let (ex, ey) = slide_axes(wp);
                let r = target - e;
                let cur = pose.slide(b);
                let want = match (joint.slide_x.is_some(), joint.slide_y.is_some()) {
                    (true, false) => Vec2::new(r.dot(ex), 0.0),
                    (false, true) => Vec2::new(0.0, r.dot(ey)),
                    _ => {
                        // r = ex·sx + ey·sy (the axes may be skewed).
                        let det = ex.cross(ey);
                        if det.abs() < 1e-6 { Vec2::new(r.dot(ex), r.dot(ey)) } else { Vec2::new(r.cross(ey) / det, ex.cross(r) / det) }
                    }
                };
                let next = joint.allow_slide(cur + want);
                let by = next - cur;
                if by != Vec2::ZERO {
                    if joint.layer_joint {
                        for sibling in arm.bones.iter().filter(|other| other.layer_joint && other.parent == joint.parent) {
                            pose.set_slide(sibling.id, next);
                        }
                    } else { pose.set_slide(b, next); }
                    e = e + ex * by.x + ey * by.y;
                    turned = turned.max(by.length() * 1e-2);
                }
            }
        }
        let Some((_, e)) = effector(&pose) else { break };
        let was = error;
        error = e.distance(target);
        // Stuck: limits, a chain stretched straight at an unreachable target, or CCD's blind
        // spot, a straight chain whose target lies on its own line (every joint sees angle 0).
        // A few kicks bend the joints a little and descent goes on; the best pose seen wins.
        if turned < 1e-7 || ((was - error).abs() < 1e-6 * was.max(1.0) && turned < 1e-4) {
            if error < best.1 {
                best = (pose.clone(), error);
            }
            if kicks >= IK_KICKS {
                break;
            }
            kicks += 1;
            for (i, &(b, _, _)) in chain.iter().enumerate() {
                let Some(joint) = arm.bone(b) else { continue };
                let cur = pose.angle(b);
                let kick = IK_LEGACY_KICK * if (i + kicks) % 2 == 0 { 1.0 } else { -1.0 };
                let next = joint.allow(cur + kick);
                pose.set(b, if next != cur { next } else { joint.allow(cur - kick) });
            }
            error = effector(&pose).map_or(error, |(_, e)| e.distance(target));
            continue;
        }
    }
    if error < best.1 {
        best = (pose, error);
    }
    best
}


/// Small-step, reference-bounded CCD. A separate unlimited run is permitted for large target
/// motions, but a continuous branch is always tried first. A stalled collinear chain receives
/// short deterministic bends rather than a large random perturbation.
fn ccd(arm: &Armature, chain: &[&Bone], effector: &Effector<'_>, mut pose: Pose, reference: &Pose, target: Vec2, slide: bool, max_sweeps: usize, trust: Option<f32>) -> (Pose, f32) {
    let chain: Vec<_> = chain.iter().map(|&b| (b, b.layer_joint.then(|| RigStep::new(arm, b)))).collect();
    let Some(mut state) = effector(&pose) else { return (pose, f32::INFINITY) };
    let mut error = state.1.distance(target);
    let mut best = (pose.clone(), error);
    let mut kicks = 0;
    for _ in 0..max_sweeps.min(IK_SWEEPS) {
        if error < best.1 { best = (pose.clone(), error); }
        if error <= IK_TOLERANCE || chain.is_empty() { break; }
        let (world, mut e) = state;
        let mut turned = 0.0f32;
        for &(joint, step) in &chain {
            let b = joint.id;
            let Some(wp) = world.get(&joint.parent) else { continue };
            let j = if let Some(step) = step { wp.apply(step.anchor()) + slide_step(wp, step.slide(&pose)) }
                else { wp.apply(joint.head) + slide_step(wp, pose.slide(b)) };
            let (u, v) = (e - j, target - j);
            if u.length() >= 1e-6 && v.length() >= 1e-6 {
                let want = u.cross(v).atan2(u.dot(v));
                let cur = pose.angle(b);
                let proposed = cur + want.clamp(-IK_MAX_STEP, IK_MAX_STEP);
                let proposed = trust.map_or(proposed, |limit| proposed.clamp(reference.angle(b) - limit, reference.angle(b) + limit));
                let next = joint.allow(proposed);
                let by = next - cur;
                if by != 0.0 {
                    pose.set(b, next);
                    e = turn_about(j, by).apply(e);
                    turned = turned.max(by.abs());
                }
            }
            if slide && joint.slides() && (!joint.layer_joint || arm.bone_into(joint.parent).is_none()) {
                let (ex, ey) = slide_axes(wp);
                let r = target - e;
                let cur = pose.slide(b);
                let want = match (joint.slide_x.is_some(), joint.slide_y.is_some()) {
                    (true, false) => Vec2::new(r.dot(ex), 0.0),
                    (false, true) => Vec2::new(0.0, r.dot(ey)),
                    _ => {
                        let det = ex.cross(ey);
                        if det.abs() < 1e-6 { Vec2::new(r.dot(ex), r.dot(ey)) } else { Vec2::new(r.cross(ey) / det, ex.cross(r) / det) }
                    }
                };
                let next = joint.allow_slide(cur + want);
                let by = next - cur;
                if by != Vec2::ZERO {
                    if joint.layer_joint {
                        for sibling in arm.bones.iter().filter(|other| other.layer_joint && other.parent == joint.parent) {
                            pose.set_slide(sibling.id, next);
                        }
                    } else { pose.set_slide(b, next); }
                    e = e + ex * by.x + ey * by.y;
                    turned = turned.max(by.length() * 1e-2);
                }
            }
        }
        drop(world);
        let Some(next_state) = effector(&pose) else { break };
        state = next_state;
        let was = error;
        error = state.1.distance(target);
        if turned < 1e-7 || ((was - error).abs() < 1e-6 * was.max(1.0) && turned < 1e-4) {
            if error < best.1 { best = (pose.clone(), error); }
            if kicks >= IK_KICKS { break; }
            kicks += 1;
            for (i, &(joint, _)) in chain.iter().enumerate() {
                let b = joint.id;
                let cur = pose.angle(b);
                let kick = IK_KICK * if (i + kicks) % 2 == 0 { 1.0 } else { -1.0 };
                let trial = |amount: f32| {
                    let angle = cur + amount;
                    let angle = trust.map_or(angle, |limit| angle.clamp(reference.angle(b) - limit, reference.angle(b) + limit));
                    joint.allow(angle)
                };
                let next = trial(kick);
                pose.set(b, if next != cur { next } else { trial(-kick) });
            }
            let Some(kicked) = effector(&pose) else { break };
            state = kicked;
            error = state.1.distance(target);
            continue;
        }
    }
    if error < best.1 { best = (pose, error); }
    best
}

#[cfg(test)]
#[path = "armature_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "mixed_tests.rs"]
mod mixed_tests;
