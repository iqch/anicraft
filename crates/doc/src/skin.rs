//! Shape armatures (ADR 0071): bones drawn inside one shape, whose outline bends with them.
//!
//! A shape with bones has a [`Skin`] on its [`Armature`] (one per shape: an armature may hold
//! several, next to bones that move instances, ADR 0098). The bones inside a shape
//! ([`crate::armature::Bone::shape`]) join *joint nodes* instead of elements: the first bones
//! start on the shape itself (its element id) and every other bone starts on the node of the
//! bone it hangs from. A node is a frame that the bone into it
//! turns; at rest every node's frame is the shape's own local space, so a bone's head and tail
//! are points of the shape as it was drawn, and a node's transform under a pose is the bone's
//! **skinning matrix**. Forward and inverse kinematics are ADR 0043's ([`crate::armature::place`],
//! [`crate::armature::solve`]): nothing about posing is new.
//!
//! The skin keeps the outline as it was drawn (`rest`) and one [`Binding`] per anchor of it
//! (every `MoveTo`, `LineTo`, `QuadTo` and `CubicTo` end, in path order): the bones the anchor
//! follows and how much. Automatic binding ([`auto_binding`]) weighs each bone by the inverse
//! fourth power of the anchor's distance to the bone's segment, keeps the strongest
//! [`MAX_INFLUENCES`] and normalises them to sum to 1; the Bind tool (`bone.bind`) overrides
//! anchors by hand. The posed outline ([`deform`]) is linear blend skinning: each anchor moves
//! by the weighted sum of its bones' matrices, and each handle by the blend of the anchor it
//! belongs to, so curves stay smooth through a bend. Stroke width is drawn after the outline
//! (the shape's own transform is untouched), so strokes keep their width.
//!
//! Linear blend skinning is the standard method (N. Magnenat-Thalmann, R. Laperrière and
//! D. Thalmann, *Joint-dependent local deformations for hand animation and object grasping*,
//! Graphics Interface 1988; J. P. Lewis, M. Cordner and N. Fong, *Pose space deformation*,
//! SIGGRAPH 2000, §2, which names it skeleton subspace deformation).

use crate::armature::{Armature, BoneId, Pose};
use crate::{Element, ElementId, ElementKind};
use anicraft_geom::{Affine, Path, PathCmd, Vec2, segment_distance};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use std::cell::RefCell;
use std::collections::VecDeque;
use rayon::prelude::*;

#[path = "skin_surface.rs"]
mod surface;
#[path = "skin_cache.rs"]
mod cache;
#[path = "skin_mush.rs"]
mod mush;
pub(crate) use mush::delta_mush_contour;
pub use surface::geodesic_surface_bindings;

pub fn surface_harmonic_with_capture(points: &[Vec2], contours: &[anicraft_geom::Polyline], rule: anicraft_geom::FillRule, segments: &[(BoneId, Vec2, Vec2)], captures: &[Capture], iterations: u16) -> Option<Vec<Binding>> {
    surface::harmonic_surface_bindings_with_capture(points, contours, rule, segments, captures, iterations)
}

/// Create a temporary planar envelope for an open centreline; used only to
/// compute weights. No additional authored NURBS or shape geometry is made.
pub fn open_curve_binding_domain(points: &[Vec2], width: f32) -> Option<anicraft_geom::Polyline> {
    surface::open_ribbon(points, width)
}

/// Region-based harmonic binding over filled shape interiors and the thick
/// ribbon around stroke-only open curves. This first iteration solves the
/// 2D Laplace equation on a bounded grid, with bone capture zones as fixed
/// boundary values. Pushups remain a separate post-skinning correction.
pub fn harmonic_path_bindings_with_capture(path: &Path, world: &Affine, rule: anicraft_geom::FillRule, filled: bool, stroke_width: Option<f32>, segments: &[(BoneId, Vec2, Vec2)], captures: &[Capture], iterations: u16, open_width: f32) -> Vec<Binding> {
    let anchor_points: Vec<Vec2> = anchors(path).into_iter().map(|p| world.apply(p)).collect();
    let contours = path.flatten(world, 0.75);
    let contours: Vec<_> = if filled {
        contours.into_iter().filter(|p| p.points.len() >= 3).map(|mut p| { p.closed = true; p }).collect()
    } else {
        let width = stroke_width.filter(|value| value.is_finite() && *value > 0.0).unwrap_or(open_width);
        contours.into_iter().filter_map(|p| {
            if p.closed && p.points.len() >= 3 { Some(p) }
            else { open_curve_binding_domain(&p.points, width) }
        }).collect()
    };
    let effective_rule = if filled { rule } else { anicraft_geom::FillRule::NonZero };
    surface_harmonic_with_capture(&anchor_points, &contours, effective_rule, segments, captures, iterations)
        .unwrap_or_else(|| geodesic_path_bindings_with_capture(path, world, segments, captures))
}


pub fn surface_geodesic_with_attraction(points: &[Vec2], contours: &[anicraft_geom::Polyline], rule: anicraft_geom::FillRule, segments: &[(BoneId, Vec2, Vec2)], radii: &[(BoneId, f32, f32)]) -> Option<Vec<Binding>> {
    surface::geodesic_surface_bindings_with_attraction(points, contours, rule, segments, radii)
}

pub fn surface_geodesic_with_capture(points: &[Vec2], contours: &[anicraft_geom::Polyline], rule: anicraft_geom::FillRule, segments: &[(BoneId, Vec2, Vec2)], captures: &[Capture]) -> Option<Vec<Binding>> {
    surface::geodesic_surface_bindings_with_capture(points, contours, rule, segments, captures)
}

/// Most bones one anchor follows.
pub const MAX_INFLUENCES: usize = 4;
/// Most anchors a shape with bones may have (a hand-drawn shape has tens to a few thousand).
pub const MAX_SKIN_POINTS: usize = 20_000;
/// Distances below this count as this (px), so an anchor on a bone has a finite weight.
const NEAR: f32 = 0.5;
/// A bone whose share is below this after normalising is dropped from the anchor.
const FAINT: f32 = 0.01;

/// One bone's share of an anchor: `[bone, weight]` in files.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Influence(pub BoneId, pub f32);

/// The bones one anchor follows. Weights are positive and sum to 1; an anchor with none stays
/// where it was drawn.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Binding {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bones: Vec<Influence>,
    /// Set with the Bind tool: automatic binding (after adding or removing a bone) leaves it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub manual: bool,
}

impl Binding {
    /// The share bone `b` has of this anchor (0 when it doesn't follow it).
    pub fn weight(&self, b: BoneId) -> f32 {
        self.bones.iter().find(|i| i.0 == b).map_or(0.0, |i| i.1)
    }

    /// Keeps positive, finite weights of bones in `keep` (one each, the strongest
    /// [`MAX_INFLUENCES`]) and scales them to sum to 1. Returns whether anything changed.
    pub fn normalize(&mut self, keep: impl Fn(BoneId) -> bool) -> bool {
        let before = self.bones.clone();
        let mut seen = Vec::with_capacity(self.bones.len());
        self.bones.retain(|i| i.1.is_finite() && i.1 > 0.0 && keep(i.0) && !seen.contains(&i.0) && {
            seen.push(i.0);
            true
        });
        self.bones.sort_by(|a, b| b.1.total_cmp(&a.1));
        self.bones.truncate(MAX_INFLUENCES);
        let sum: f32 = self.bones.iter().map(|i| i.1).sum();
        if sum > 0.0 && sum.is_finite() {
            // Weights that already sum to 1 (to rounding) are left as they are: normalising a
            // loaded binding again must not move its numbers, or a file would change on re-save.
            if (sum - 1.0).abs() > 1e-6 {
                for i in &mut self.bones {
                    i.1 /= sum;
                }
            }
        } else {
            self.bones.clear();
        }
        self.bones != before
    }
}

/// Prepared region fields for the current key only. Normalize jointly after all corrections.
pub struct BindRegionFields(Vec<(BoneId, crate::armature::BindRegionMode, f32, craft_nurbs::geom::BezPath, craft_nurbs::region::Field)>);

impl BindRegionFields {
    pub fn new(arm: &Armature) -> Self {
        use craft_nurbs::{CurveFile, geom::BezPath};
        let outline = |value: &serde_json::Value| -> Option<BezPath> {
            let file: CurveFile = serde_json::from_value(value.clone()).ok()?;
            let curve = file.curve(file.root)?;
            let mut path = curve.path.to_bezpath(0.025).ok()?;
            path.apply_affine(curve.xf);
            Some(path)
        };
        let mut fields = Vec::new();
        for bone in arm.bones.iter().filter(|b| b.layer_joint) {
            for region in bone.bind_regions.iter().filter(|r| r.active && r.value.is_finite()) {
                let (Some(inner), Some(outer)) = (outline(&region.contours[0]), outline(&region.contours[1])) else { continue };
                let profile = craft_nurbs::colored::Profile { points: vec![[0.0, 1.0], [1.0, 0.0]] };
                if let Ok(field) = craft_nurbs::region::Field::new(&outer, &inner, profile, 0.025) {
                    fields.push((bone.id, region.mode, region.value, outer, field));
                }
            }
        }
        Self(fields)
    }

    pub fn apply(&self, sites: impl IntoIterator<Item = Vec2>, bindings: &mut [Binding]) -> bool {
        use crate::armature::BindRegionMode;
        use craft_nurbs::geom::{Point, Shape};
        let mut corrected = false;
        for (site, binding) in sites.into_iter().zip(bindings) {
            let point = Point::new(f64::from(site.x), f64::from(site.y));
            for (bone, mode, value, outer, field) in &self.0 {
                if outer.winding(point) == 0 { continue; }
                let alpha = field.alpha(point) as f32;
                let old = binding.weight(*bone);
                let weight = match mode {
                    BindRegionMode::Add => old + *value * alpha,
                    BindRegionMode::Mult => old * (1.0 + (*value - 1.0) * alpha),
                    BindRegionMode::Replace => *value,
                };
                if !weight.is_finite() { continue; }
                corrected = true;
                if let Some(i) = binding.bones.iter_mut().find(|i| i.0 == *bone) { i.1 = weight; }
                else if weight != 0.0 { binding.bones.push(Influence(*bone, weight)); }
            }
            binding.bones.retain(|i| i.1.is_finite() && i.1 > 0.0);
            let sum: f64 = binding.bones.iter().map(|i| f64::from(i.1)).sum();
            if sum > 0.0 {
                for i in &mut binding.bones {
                    i.1 = (f64::from(i.1) / sum) as f32;
                }
                binding.bones.retain(|i| i.1 > 0.0);
            }
        }
        corrected
    }
}

/// How a shape is bound to its armature's bones.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Skin {
    /// The shape the bones are inside (an element of the armature layer's keyframes).
    pub shape: ElementId,
    /// The outline as it was drawn, in the shape's local space: the pose of every bone at 0.
    pub rest: Arc<Path>,
    /// One per anchor of `rest`, in path order.
    #[serde(default)]
    pub points: Vec<Binding>,
}

impl Skin {
    /// A skin for `shape` drawn as `rest`, its anchors not yet bound.
    pub fn new(shape: ElementId, rest: Arc<Path>) -> Skin {
        let points = vec![Binding::default(); anchors(&rest).len()];
        Skin { shape, rest, points }
    }
}

/// The anchors of `path` in order: every command's end point.
pub fn anchors(path: &Path) -> Vec<Vec2> {
    path.cmds
        .iter()
        .filter_map(|c| match *c {
            PathCmd::MoveTo(p) | PathCmd::LineTo(p) | PathCmd::QuadTo(_, p) | PathCmd::CubicTo(_, _, p) => Some(p),
            PathCmd::Close => None,
        })
        .collect()
}

/// Where every bone inside `shape` lies as drawn, in the shape's space: its joint and end.
pub fn rest_segments(arm: &Armature, shape: ElementId) -> Vec<(BoneId, Vec2, Vec2)> {
    // Every node's rest frame is the shape's space (`rest` is the identity for shape bones), so
    // composing the rests places each bone; a hand-edited file with other rests still works.
    let mut node: HashMap<ElementId, Affine> = HashMap::new();
    arm.bones_in(shape)
        .filter_map(|b| {
            let wp = if b.parent == shape { Affine::IDENTITY } else { *node.get(&b.parent)? };
            let wc = wp.mul(&b.rest);
            node.insert(b.child, wc);
            Some((b.id, wp.apply(b.head), wc.apply(b.tail)))
        })
        .collect()
}

/// Automatic binding of an anchor at `p` (the shape's space, as drawn): each bone weighs
/// `1 / max(d, 0.5)⁴` where `d` is the distance from `p` to the bone's segment; the strongest
/// [`MAX_INFLUENCES`] are kept, faint ones (under 1 %) dropped, and the rest sum to 1. An anchor
/// near one bone follows it alone; one near a joint shares it between the bones that meet
/// there, so the outline bends smoothly. Empty only without bones.
pub fn auto_binding(segments: &[(BoneId, Vec2, Vec2)], p: Vec2) -> Binding {
    let mut bones: Vec<Influence> = segments
        .iter()
        .map(|&(id, a, b)| {
            let d = segment_distance(p, a, b).max(NEAR);
            Influence(id, 1.0 / (d * d * d * d))
        })
        .filter(|i| i.1.is_finite() && i.1 > 0.0)
        .collect();
    // Weighed relative to the nearest bone, so a far-away shape keeps finite numbers.
    let top = bones.iter().map(|i| i.1).fold(0.0f32, f32::max);
    if top > 0.0 {
        for i in &mut bones {
            i.1 /= top;
        }
    }
    let mut out = Binding { bones, manual: false };
    out.normalize(|_| true);
    let before = out.bones.len();
    out.bones.retain(|i| i.1 >= FAINT);
    if out.bones.len() != before {
        out.normalize(|_| true);
    }
    out
}

/// A dual-radius capture zone at each end of a bone. An inner radius has
/// full influence; between inner and outer the score fades smoothly to zero.
/// All distances are authored in the layer's rest-space units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Capture {
    pub bone: BoneId,
    pub head_inner: f32,
    pub head_outer: f32,
    pub tail_inner: f32,
    pub tail_outer: f32,
}

impl Capture {
    pub fn from_legacy(bone: BoneId, head: f32, tail: f32) -> Self {
        Self { bone, head_inner: head * 0.6, head_outer: head, tail_inner: tail * 0.6, tail_outer: tail }
    }

    fn is_valid(self) -> bool {
        [self.head_inner, self.head_outer, self.tail_inner, self.tail_outer].iter().all(|r| r.is_finite() && *r > 0.0)
            && self.head_inner <= self.head_outer && self.tail_inner <= self.tail_outer
    }

    pub(crate) fn outer(self) -> f32 { self.head_outer.max(self.tail_outer) }
}

/// Only the bone-local capture region is eligible. The raw score fades smoothly
/// between the two radii; normalized weights remain relative to other bones.
/// A lone bone therefore keeps weight 1 until the outer boundary, then becomes
/// unbound. No implicit rest-pose influence is added.
pub(crate) fn attraction_score_soft(point: Vec2, distance: f32, head: Vec2, tail: Vec2, area: Capture) -> f32 {
    if !distance.is_finite() || !area.is_valid() { return 0.0; }
    // A geodesic cannot be shorter than a direct segment distance. This
    // necessary-condition gate eliminates every definitely unaffected CV.
    if segment_distance(point, head, tail) >= area.outer() { return 0.0; }
    let direction = tail - head;
    let length_sq = direction.dot(direction);
    let along = if length_sq > 1e-10 { ((point - head).dot(direction) / length_sq).clamp(0.0, 1.0) } else { 0.0 };
    // The same interpolated profile is drawn in the T-pose overlay. The
    // geodesic distance still follows the filled region, not an exterior gap.
    let inner = anicraft_geom::lerp(area.head_inner, area.tail_inner, along);
    let outer = anicraft_geom::lerp(area.head_outer, area.tail_outer, along);
    let cost = distance.max(NEAR);
    if cost >= outer { return 0.0; }
    if cost <= inner { return 1.0; }
    let u = ((outer - cost) / (outer - inner).max(NEAR)).clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

/// Geodesic skin mapping on a connected control contour. The path graph is the
/// editable polygonal control network, not a straight-line Euclidean radius:
/// an influence travels along adjacent vertices, not across disconnected
/// islands. Every control site seeds its direct distance to the bone,
/// then shortest-path propagation follows the contour edges in both directions.
/// Closed contours use the shorter of their two possible routes. This also
/// handles open native NURBS control polygons without inventing a closed edge.
/// A full interior geodesic for a filled polygon requires a triangulated
/// interior mesh; this method intentionally operates on its authoring graph.
pub fn geodesic_polyline_bindings(points: &[Vec2], segments: &[(BoneId, Vec2, Vec2)], closed: bool) -> Vec<Binding> {
    geodesic_polyline_bindings_with_attraction(points, segments, closed, &[])
}

thread_local! {
    static POLY_CACHE: RefCell<VecDeque<cache::CachedScores>> = const { RefCell::new(VecDeque::new()) };
}

pub fn geodesic_polyline_bindings_with_attraction(points: &[Vec2], segments: &[(BoneId, Vec2, Vec2)], closed: bool, radii: &[(BoneId, f32, f32)]) -> Vec<Binding> {
    let captures: Vec<Capture> = radii.iter().map(|&(id, head, tail)| Capture::from_legacy(id, head, tail)).collect();
    geodesic_polyline_bindings_with_capture(points, segments, closed, &captures)
}

/// An incremental control-contour binder: unchanged bones reuse their scores,
/// and only the union of vertices whose raw scores changed gets renormalized.
/// The already-connected CV graph has a direct nearest-segment seed at EVERY
/// vertex; triangle inequality means propagation cannot lower any seed, so we
/// do not run redundant full-contour shortest-path passes for these sites.
pub fn geodesic_polyline_bindings_with_capture(points: &[Vec2], segments: &[(BoneId, Vec2, Vec2)], closed: bool, captures: &[Capture]) -> Vec<Binding> {
    if points.is_empty() { return Vec::new(); }
    let mut key = Vec::with_capacity(points.len() * 2 + 2);
    key.extend([points.len() as u32, u32::from(closed)]);
    for p in points { key.extend([p.x.to_bits(), p.y.to_bits()]); }
    let mut saved = POLY_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache.iter().position(|item| item.key == key).and_then(|at| cache.remove(at))
    }).unwrap_or_else(|| cache::CachedScores::new(key, points.len()));
    let specs: Vec<(BoneId, Vec<u32>)> = segments.iter().map(|&(id, head, tail)| {
        let area = captures.iter().find(|area| area.bone == id);
        let mut stamp = vec![head.x.to_bits(), head.y.to_bits(), tail.x.to_bits(), tail.y.to_bits()];
        if let Some(a) = area { stamp.extend([a.head_inner.to_bits(), a.head_outer.to_bits(), a.tail_inner.to_bits(), a.tail_outer.to_bits()]); }
        (id, stamp)
    }).collect();
    if !saved.is_current(&specs) {
        let dirty = saved.dirty(&specs);
        let compute = |&j: &usize| {
            let (id, head, tail) = segments[j];
            let area = captures.iter().find(|a| a.bone == id).copied();
            let mut scores = vec![0.0; points.len()];
            for (i, &p) in points.iter().enumerate() {
                if let Some(a) = area {
                    if segment_distance(p, head, tail) >= a.outer() { continue; }
                }
                let d = segment_distance(p, head, tail).max(NEAR);
                let score = if let Some(a) = area { attraction_score_soft(p, d, head, tail, a) } else { 1.0 / d.powi(4) };
                if score.is_finite() { scores[i] = score; }
            }
            (id, scores)
        };
        let changed: Vec<_> = if dirty.len() >= 3 && points.len() >= 64 { dirty.par_iter().map(compute).collect() } else { dirty.iter().map(compute).collect() };
        saved.apply(&specs, changed);
    }
    let result = saved.bindings();
    POLY_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache.push_front(saved);
        while cache.len() > 12 { cache.pop_back(); }
    });
    result
}

/// Map weights independently along each connected path contour; disconnected
/// subpaths never jump their skin weights through empty space.
pub fn geodesic_path_bindings(path: &Path, world: &Affine, segments: &[(BoneId, Vec2, Vec2)]) -> Vec<Binding> {
    geodesic_path_bindings_with_attraction(path, world, segments, &[])
}

pub fn geodesic_path_bindings_with_attraction(path: &Path, world: &Affine, segments: &[(BoneId, Vec2, Vec2)], radii: &[(BoneId, f32, f32)]) -> Vec<Binding> {
    let captures: Vec<Capture> = radii.iter().map(|&(id, head, tail)| Capture::from_legacy(id, head, tail)).collect();
    geodesic_path_bindings_with_capture(path, world, segments, &captures)
}

pub fn geodesic_path_bindings_with_capture(path: &Path, world: &Affine, segments: &[(BoneId, Vec2, Vec2)], captures: &[Capture]) -> Vec<Binding> {
    let mut positions = Vec::new();
    let mut spans: Vec<(usize, bool)> = Vec::new();
    let mut closed = false;
    for cmd in &path.cmds {
        match *cmd {
            PathCmd::MoveTo(p) => {
                if !positions.is_empty() { spans.push((positions.len(), closed)); }
                positions.push(world.apply(p));
                closed = false;
            },
            PathCmd::LineTo(p) | PathCmd::QuadTo(_,p) | PathCmd::CubicTo(_,_,p) => positions.push(world.apply(p)),
            PathCmd::Close => closed = true,
        }
    }
    if !positions.is_empty() { spans.push((positions.len(), closed)); }
    let mut out = Vec::with_capacity(positions.len());
    let mut start = 0;
    for (end, is_closed) in spans {
        out.extend(geodesic_polyline_bindings_with_capture(&positions[start..end], segments, is_closed, captures));
        start = end;
    }
    out
}

/// Geodesic skinning over the *filled* artwork region. This uses a bounded
/// occupancy graph of the flattened Bezier outline (including its holes).
/// Open/stroke-only paths still follow their one-dimensional control network.
pub fn geodesic_filled_path_bindings(path: &Path, world: &Affine, rule: anicraft_geom::FillRule, segments: &[(BoneId, Vec2, Vec2)]) -> Vec<Binding> {
    geodesic_filled_path_bindings_with_attraction(path, world, rule, segments, &[])
}

pub fn geodesic_filled_path_bindings_with_attraction(path: &Path, world: &Affine, rule: anicraft_geom::FillRule, segments: &[(BoneId, Vec2, Vec2)], radii: &[(BoneId, f32, f32)]) -> Vec<Binding> {
    let captures: Vec<Capture> = radii.iter().map(|&(id, head, tail)| Capture::from_legacy(id, head, tail)).collect();
    geodesic_filled_path_bindings_with_capture(path, world, rule, segments, &captures)
}

pub fn geodesic_filled_path_bindings_with_capture(path: &Path, world: &Affine, rule: anicraft_geom::FillRule, segments: &[(BoneId, Vec2, Vec2)], captures: &[Capture]) -> Vec<Binding> {
    let anchors: Vec<_> = anchors(path).into_iter().map(|p| world.apply(p)).collect();
    let flattened = path.flatten(world, 0.75);
    surface::geodesic_surface_bindings_with_capture(&anchors, &flattened, rule, segments, captures)
        .unwrap_or_else(|| geodesic_path_bindings_with_capture(path, world, segments, captures))
}

/// Binds every anchor not bound by hand afresh (after the bones changed), and repairs the hand
/// bound ones: bones that went away leave them, and one left with none goes back to automatic
/// (an anchor unbound by hand on purpose stays unbound). Keeps one binding per anchor. Every
/// skin of the armature, each against the bones inside its own shape.
pub fn rebind(arm: &mut Armature) {
    for i in 0..arm.skins.len() {
        let Some(shape) = arm.skins.get(i).map(|k| k.shape) else { continue };
        let segments = rest_segments(arm, shape);
        let Some(skin) = arm.skins.get_mut(i) else { continue };
        let pts = anchors(&skin.rest);
        skin.points.resize(pts.len(), Binding::default());
        for (b, &p) in skin.points.iter_mut().zip(&pts) {
            if b.manual {
                let had = !b.bones.is_empty();
                b.normalize(|id| segments.iter().any(|s| s.0 == id));
                if !had || !b.bones.is_empty() {
                    continue;
                }
            }
            *b = auto_binding(&segments, p);
        }
    }
}

/// The skinning matrix under `pose` of every bone inside `skin`'s shape: how the pose moves the
/// shape's space near it (the identity at rest, exactly).
pub fn matrices(arm: &Armature, skin: &Skin, pose: &Pose) -> HashMap<BoneId, Affine> {
    let mut node: HashMap<ElementId, Affine> = HashMap::new();
    node.insert(skin.shape, Affine::IDENTITY);
    let mut out = HashMap::new();
    for b in arm.bones_in(skin.shape) {
        let Some(wp) = node.get(&b.parent).copied() else { continue };
        let (a, s) = (b.allow(pose.angle(b.id)), b.allow_slide(pose.slide(b.id)));
        let wc = if a == 0.0 && s == anicraft_geom::Vec2::ZERO { wp.mul(&b.rest) } else { crate::armature::joint(b, &wp, a, s).1 };
        if wc.is_finite() {
            node.insert(b.child, wc);
            out.insert(b.id, wc);
        }
    }
    out
}

/// The blend of `binding`'s bone matrices; `None` when it doesn't move (no bones, or every one
/// of them at rest), so a point at rest is kept bit for bit.
fn blend(binding: &Binding, m: &HashMap<BoneId, Affine>, raw: bool) -> Option<Affine> {
    let mut moved = false;
    let mut acc = [0.0f32; 6];
    let mut total = 0.0f32;
    for &Influence(b, w) in &binding.bones {
        let x = m.get(&b).copied().unwrap_or(Affine::IDENTITY);
        moved |= x != Affine::IDENTITY;
        for (a, v) in acc.iter_mut().zip(x.m) {
            *a += w * v;
        }
        total += w;
    }
    if raw {
        if !moved { return None; }
        let identity = Affine::IDENTITY.m;
        return Some(Affine { m: std::array::from_fn(|i| acc[i] + (1.0 - total) * identity[i]) });
    }
    if !moved || total <= 0.0 {
        return None;
    }
    // Weights sum to 1; dividing keeps a hand-edited file's rounding from scaling the shape.
    Some(Affine { m: acc.map(|v| v / total) })
}

fn mix(a: Option<Affine>, b: Option<Affine>) -> Option<Affine> {
    match (a, b) {
        (None, None) => None,
        (a, b) => {
            let (a, b) = (a.unwrap_or(Affine::IDENTITY), b.unwrap_or(Affine::IDENTITY));
            let mut m = [0.0f32; 6];
            for (i, v) in m.iter_mut().enumerate() {
                *v = 0.5 * (a.m.get(i).copied().unwrap_or(0.0) + b.m.get(i).copied().unwrap_or(0.0));
            }
            Some(Affine { m })
        }
    }
}

/// The outline `pose` bends `skin`'s shape into (the shape's space): linear blend skinning of
/// every anchor, each cubic handle moving with the anchor it leaves or enters and a quadratic's
/// control with the mean of its two ends. At rest (or where no bound bone turned) points are
/// exactly as drawn.
pub fn deform(arm: &Armature, skin: &Skin, pose: &Pose) -> Arc<Path> {
    let m = matrices(arm, skin, pose);
    deform_with_matrices(skin, &m)
}

/// Apply a precomputed rest-to-pose transform for each bone. Shared by traditional
/// per-shape skins and automatic layer-wide skinning (no extra Shape proxies).
pub fn deform_with_matrices(skin: &Skin, m: &HashMap<BoneId, Affine>) -> Arc<Path> {
    deform_with_region_matrices(skin, m, false)
}

/// Preserve corrected region weights without renormalizing when raw is enabled.
pub fn deform_with_region_matrices(skin: &Skin, m: &HashMap<BoneId, Affine>, raw: bool) -> Arc<Path> {
    if m.values().all(|x| *x == Affine::IDENTITY) {
        return skin.rest.clone();
    }
    let none = Binding::default();
    let mut idx = 0usize;
    let at = |i: usize| blend(skin.points.get(i).unwrap_or(&none), m, raw);
    let on = |x: Option<Affine>, p: Vec2| x.map_or(p, |x| x.apply(p));
    let mut prev: Option<Affine> = None;
    let mut cmds = Vec::with_capacity(skin.rest.cmds.len());
    for c in &skin.rest.cmds {
        let next = match *c {
            PathCmd::Close => {
                cmds.push(PathCmd::Close);
                continue;
            }
            _ => at(idx),
        };
        idx += 1;
        cmds.push(match *c {
            PathCmd::MoveTo(p) => PathCmd::MoveTo(on(next, p)),
            PathCmd::LineTo(p) => PathCmd::LineTo(on(next, p)),
            PathCmd::QuadTo(q, p) => PathCmd::QuadTo(on(mix(prev, next), q), on(next, p)),
            PathCmd::CubicTo(c1, c2, p) => PathCmd::CubicTo(on(prev, c1), on(next, c2), on(next, p)),
            PathCmd::Close => PathCmd::Close,
        });
        prev = next;
    }
    Arc::new(Path { cmds })
}

/// Puts every shape with bones in `elements` in the outline `pose` bends it into
/// (copy-on-write). Returns whether any changed.
pub fn apply(arm: &Armature, elements: &mut [Arc<Element>], pose: &Pose) -> bool {
    let mut changed = false;
    for skin in &arm.skins {
        let Some(e) = elements.iter_mut().find(|e| e.id == skin.shape) else { continue };
        let ElementKind::Shape(s) = &e.kind else { continue };
        let path = deform(arm, skin, pose);
        if Arc::ptr_eq(&s.path, &path) || *s.path == *path {
            continue;
        }
        if let ElementKind::Shape(s) = &mut Arc::make_mut(e).kind {
            s.path = path;
            changed = true;
        }
    }
    changed
}

/// The points of `skin`'s shape in `elements` (evaluated: posed), in point order, in the
/// layer's space: the anchors of its outline as it shows.
pub fn points_shown(skin: &Skin, elements: &[Arc<Element>]) -> Vec<Vec2> {
    elements
        .iter()
        .find(|e| e.id == skin.shape)
        .and_then(|e| match &e.kind {
            ElementKind::Shape(sh) => Some(anchors(&sh.path).into_iter().map(|p| e.transform.apply(p)).collect()),
            _ => None,
        })
        .unwrap_or_default()
}

/// Repairs the loaded skins against their armature's bones: one binding per anchor, weights of
/// bones inside the skin's own shape, positive and summing to 1; unbound automatic anchors are
/// bound. ([`Armature::sanitize`] has already dropped skins that are too big or have no bones.)
pub(crate) fn sanitize(arm: &mut Armature) {
    for i in 0..arm.skins.len() {
        let Some(shape) = arm.skins.get(i).map(|k| k.shape) else { continue };
        let segments = rest_segments(arm, shape);
        let ids: Vec<BoneId> = arm.bones_in(shape).map(|b| b.id).collect();
        let Some(skin) = arm.skins.get_mut(i) else { continue };
        let pts = anchors(&skin.rest);
        skin.points.resize(pts.len(), Binding::default());
        for (b, &p) in skin.points.iter_mut().zip(&pts) {
            b.normalize(|id| ids.contains(&id));
            if b.bones.is_empty() && !b.manual {
                *b = auto_binding(&segments, p);
            }
        }
    }
}

#[cfg(test)]
#[path = "skin_tests.rs"]
mod tests;
