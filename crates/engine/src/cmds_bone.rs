//! Bone commands (ADR 0043): join symbol instances into an armature, take bones away, limit and
//! pin joints, pose the armature at a frame by joint angle or by inverse kinematics, and read
//! it back.
//!
//! The armature lives on an armature layer: `bone.add` moves the instances there (making the
//! layer for the first bone). Poses go through [`Session::editable_keyframe_in`], so inside a
//! pose tween they key the frame with the pose it shows, as editing any tweened object does;
//! a drag sends many `bone.solve` calls inside one gesture: one undo step. After every pose
//! edit the keyframe's instances are placed by the pose, so the file holds what shows.

use crate::cmds_timeline::insert_keyframe_at;
use crate::params::*;
use crate::{CommandSpec, EngineError, KeyEdit, MAX_FRAME, Result, Session};
use anicraft_doc::armature::{self, Armature, Bone, BoneId, Limits, MAX_BONES, MAX_NAME, MAX_SLIDE, MAX_PUSHUP_RADIUS, MIN_PUSHUP_SCALE, MAX_PUSHUP_SCALE, Spring, AngleLink, SkinningMethod};
use anicraft_doc::skin::{self, Binding, Influence, MAX_SKIN_POINTS, Skin};
use anicraft_doc::weights::{self, Brush, Dab, MAX_DABS, MAX_RADIUS};
use anicraft_doc::{ColorEffect, Element, ElementId, ElementKind, Keyframe, Layer, LayerId, LayerKind, LoopMode, NativeAnchor, NativeOwner, OutsideFrameMode, Rgba, Shape, Stroke, Symbol, SymbolId, SymbolKind, Timeline, Tween, evaluate_layer_elements};
use anicraft_geom::{Affine, Path, Vec2};
use serde_json::{Value, json};
use std::sync::Arc;

pub fn specs() -> Vec<CommandSpec> {
    let c = |id, label, params, mutates, run| CommandSpec { id, label, menu: "", shortcut: None, params, mutates, run };
    vec![
        c("bone.rotate_rest_branch", "Rotate Rest Bone", "{bone, rotate_by:degrees} rotates the rest branch without changing pose angles", true, rotate_rest_branch),
        c("bone.split", "Split", "{bone} splits a LayerRig bone in T-pose", true, split_bone),
        c("bone.mirror", "Mirror", "{bone, point:[x,y]} mirrors a LayerRig branch in T-pose", true, mirror_bone),
        c("bone.layer_chain", "Draw Bone Chain on Layer", "{layer?, joints:[[x,y],...], parent?:bone id, start_joint?:node id} creates or extends a virtual joint chain, including from a root joint; automatically rigs every drawable on the hosting layer, never moves objects to another layer", true, layer_chain),
        c("bone.add_native", "Add Bone to Native NURBS", "{native, curve, head:[x,y], tail:[x,y], parent?:bone id, radius?:local units} creates a real Bone on an Armature layer and binds a stable main control anchor; no proxy Shape or Element", true, add_native),
        c(
            "bone.add",
            "Add Bone",
            "{from? (instance or shape id: the bone starts on it) | parent? (bone id: the bone starts on its end; for a bone inside a shape, on its joint), to (instance or shape id: the bone moves it as a whole), head?: [x, y] (the joint on a root, stage px, default its registration point; from something that hangs from a bone the joint is always that bone's end, so chains stay joined), tail?: [x, y] (default `to`'s registration point), name?} → {bone, layer}. Both go to an armature layer (made for the first bone). Instances and shapes mix in one armature: a bone inside a shape can carry an instance (parent), and a bone can end on a shape that then gets bones of its own (bone.add_in_shape with parent)",
            true,
            add as crate::RunFn,
        ),
        c(
            "bone.add_in_shape",
            "Add Bone in Shape",
            "{shape? (shape id: the first bone, or another bone from the shape), parent? (bone id: continue the chain from its end; a bone that ends on a shape starts that shape's first bone inside it), head?: [x, y] (the joint, stage px; default the parent bone's end), tail: [x, y] (stage px), name?} → {bone, layer, created, points, shape}. The first bone moves the shape to an armature layer of its own, as an object (merge drawing leaves it alone), unless a bone already moves it; the shape's points are bound to the nearest bones inside it. An armature may hold several shapes with bones",
            true,
            add_in_shape,
        ),
        c("bone.bind", "Bind Points", "{bone, points?: [point index…] (default every point; see bone.info with points), mode?: \"only\" (the points follow just this bone; default) | \"add\" (they share it with the bones they follow) | \"remove\" | \"auto\" (back to automatic binding)} → {bone, changed, bound (how many points the bone moves)}. A shape armature's binding: which points of the shape follow which bone", true, bind),
        c("bone.paint_weights", "Paint Weights", "{bone, at: [[x, y]…] (dab centres, stage px, at most 4096), radius? (px, 1–2000, default 20), strength? (0–100 at the centre, default 25), mode?: \"add\" (default) | \"subtract\" | \"smooth\", frame?} → {bone, changed, bound}. The Bind tool's brush: raises, lowers or evens out how much the bone moves the shape's points within the radius of each dab (a smooth falloff to the rim); each point's weights stay normalised (its other bones share what is left) and the points become hand-bound. A drag sends many in one gesture: one undo step", true, paint_weights),
        c("bone.set_weight", "Set Point Weight", "{bone, points: [point index…] (see bone.info with points), weight (0–100: the bone's share of each point)} sets exactly how much the bone moves the points; their other bones share the rest in proportion (a point that followed only this bone gives the rest to its nearest other bones). Hand-bound", true, set_weight),
        c("bone.remove", "Remove Bone", "{bone} removes it and the bones below it → {removed, freed, unbound, layer, armature_removed}; the instances and shapes they moved go to a layer of their own as they look at the playhead (with the last bone, the whole armature does); a shape left with no bones inside stays as it looks there; asks first when the armature has more than one pose", true, remove),
        c("bone.set_limits", "Joint Limits", "{bone, constrain?: bool (false: turns freely), min?, max? (°, from where it was drawn)} limits how far the joint turns, in every pose", true, set_limits),
        c("bone.set_translation", "Joint Translation", "{bone, axis: \"x\" | \"y\" (along the axes of what the bone starts on, as it is turned), enabled?: bool (false: the joint doesn't slide that way), constrain?: bool (false: slides freely), min?, max? (px, ±10,000, from where it was drawn)} lets the joint slide, in every pose; posing (bone.solve, the Selection tool) slides it only where turning can't reach", true, set_translation),
        c("bone.set_pushup", "Joint Pushup Circle", "{joint, layer?, radius?:px, falloff_radius?:px, enabled?:bool, axis?:along|normal|scale, constrain?:bool, min?, max?} edits a joint's rest Pushup on a LayerRig; legacy {bone} remains supported", true, set_pushup),
        c("bone.set_color", "Joint Colour", "{joint, layer?, color?:#rrggbb|null} sets a LayerRig joint's colour; legacy {bone} remains supported", true, set_color),
        c("bone.bind_region_add", "Create Bind Region", "{bone, natives:[first,second]} captures two closed NURBS snapshots in the current key", true, bind_region_add),
        c("bone.bind_region_set", "Edit Bind Region", "{bone, index, active?, value?, mode?:add|mult|replace}", true, bind_region_set),
        c("bone.bind_region_remove", "Remove Bind Region", "{bone, index}", true, bind_region_remove),
        c("bone.set_attraction", "Bone Attraction Ends", "{bone, head?:px, tail?:px} changes the two rest-pose attraction radii on a LayerRig bone; T-pose is required", true, set_attraction),
        c("bone.set_display_opacity", "Skeleton Display Opacity", "{layer?, opacity:0-100} sets only the on-stage skeleton guides opacity; never fades rendered artwork or changes keys", true, set_display_opacity),
        c("bone.set_display_width", "Skeleton Bone Width", "{layer?, width:50-300} changes the on-stage bone wedge width in percent of the normal screen-space width; does not alter geometry, binding or keys", true, set_display_width),
        c("bone.skinning", "Layer Skinning Method", "{layer?, method:geodesic|harmonic, iterations?:8-256, open_width?:1-512} sets the solver and harmonic parameters on the skeleton layer, without changing authored geometry or keyed poses", true, skinning),
        c("bone.ik_solver", "IK Solver", "{layer?, solver?:classic|stable, crossing_deg?:0..30} configures the entire Bones layer", true, ik_solver),
        c("bone.t_pose", "Skeleton T-pose", "{layer?, enabled:bool} shows the authored rest skeleton and disables animated pose while editing; the artwork follows its unmodified bind", true, t_pose),
        c("bone.set_joint_rest", "Edit Rest Joint", "{bone, end?:bool (default true), point:[x,y], subtree?:bool (default false)} moves this shared joint in T-pose; subtree also translates every descendant joint. Rebinds the layer geometry without changing stored animation keys", true, set_joint_rest),
        c("bone.set_spring", "Bone Spring", "{bone, strength? (0–100: 0 is no spring; stiffer swings faster and lags less), damping? (0–100: how quickly the swing dies down; 100 absorbs it all)} secondary motion: the bone lags behind and swings past its pose as the bones it hangs from move, then settles. Evaluated, never stored: the keyed poses don't change", true, set_spring),
        c("bone.angle_link_add", "Create Angle Spring", "{first, second (IDs of two LayerRig bones meeting at a joint), stiffness?:0–100 (default 95), name?:string} requires T-pose; stores an independently selectable, editable, enableable spring with the current rest angle", true, angle_link_add),
        c("bone.angle_link_set", "Edit Angle Spring", "{id, enabled?:bool, stiffness?:0–100, name?:string} updates spring settings; rest_angle is read-only and recomputed when editing rest joints in T-pose", true, angle_link_set),
        c("bone.angle_link_remove", "Remove Angle Spring", "{id} removes only the angle spring, not its bones or animation keys", true, angle_link_remove),
        c("bone.enable_springs", "Enable Springs", "{enabled: bool, layer? (the armature layer) | bone?} turns the armature's springs on or off (off: it plays its keyed poses exactly, as while posing)", true, enable_springs),
        c("bone.pin", "Pin Joint", "{joint, layer?, pinned: bool} or {bone, pinned: bool} hard-locks the joint to its authored T-pose position in LayerRig evaluation, including keyed motion and angle springs", true, pin),
        c("bone.sticky", "Sticky Joint", "{joint, layer?, enabled:bool, strength?:1-99} or {bone, enabled:bool, strength?:1-99} softly attracts the joint toward its T-pose position without changing animation keys; exclusive with Pin", true, sticky),
        c("bone.effector", "Joint Clip Effector", "{joint, layer?, clip?:element id|null, strength?:1–100} binds a LayerRig joint to a MovieClip position AND rotation; captures the angular offset on binding so the joint does not jump; source clip stays independent", true, effector),
        c("bone.create_joint_effector", "Create Joint Effector", "{joint, layer?} creates a Locator MovieClip on the rig's editor-only Effectors child layer and attaches position+rotation to that joint", true, create_joint_effector),
        c("bone.show_in_clip", "Show Rig in Clip", "{joint, layer?, enabled} toggles editor-only root hierarchy overlay", true, show_in_clip),
        c("bone.rename_joint", "Rename Joint", "{joint, layer?, name} renames a stable topological joint without changing effector IDs", true, rename_joint),
        c("bone.rename_bone", "Rename Bone", "{bone, name} renames a bone independently of its joints", true, rename_bone),
        c("bone.rotate_joint", "Rotate LayerRig Joint", "{joint, layer?, angle?:degrees, rotate_by?:degrees, frame?} rotates every outgoing bone together; in T-pose edits the connected rest subtree, otherwise keys an independent joint rotation channel with ordinary Timeline interpolation", true, rotate_joint),
        c("bone.move_joint", "Move LayerRig Joint", "{joint, layer?, x, y (stage px), frame?} moves the selected LayerRig joint in an animation pose; roots translate their entire branch, other joints use IK; pin and joint limits are respected without editing rest/bind", true, move_joint),
        c("bone.pose", "Pose Bone", "{bone?, angle? (°, the joint angle: 0 as drawn), rotate_by? (°), slide_x?, slide_y? (px: how far the joint slides, within its translation limits), push_along?, push_normal? (px), push_scale? (radius %, neutral 100), dx?, dy? (moves the whole armature), layer? (the armature layer, when no bone is given), frame?} keys the pose at the frame", true, pose),
        c("bone.reset_pose", "Reset to T-pose", "{layer, bones?:[bone id,...], joint?:joint id, clip?:effector id, subtree?:bool (default false)} resets selected authored channels at the current exact keyframe; subtree also resets descendants and their effectors; choose one target kind", true, reset_pose),
        c("bone.solve", "Drag Bone", "{bone, x, y (stage px: where the bone's end goes), local?: [x, y] (the point dragged, in the bone's instance's space; default its end), frame?} → {reached, error (px), chain}; inverse kinematics turns the bone and the bones above it (limits respected, pinned bones kept)", true, solve),
        c("bone.info", "Armatures", "{frame?, layer?, points?: bool} → every armature on the scene at the frame: its bones with joint and end (stage px, as keyed), joint angle and limits (°), slide and translation limits (px), spring (0–100) and its swing at the frame (°, what the spring adds to the angle), pinned; whether springs are on; the armature's members and whether it is mixed; each shape with bones (shapes: its bones, how many points, and with points every point on the stage with the bones it follows), the shape each bone is inside and how many points it moves; `shape` and `points` are the first shape's", false, info),
    ]
}

/// Where an instance is at the playhead.
struct Found {
    layer: LayerId,
    index: usize,
    kind: LayerKind,
    el: Arc<Element>,
}

/// Instance `id` on the scene at the playhead (as it shows: tweened, posed).
fn find_instance(s: &Session, id: ElementId) -> Option<Found> {
    let tl = s.timeline();
    tl.layers.iter().enumerate().find_map(|(index, l)| {
        let (_, els) = evaluate_layer_elements(l, s.frame)?;
        let el = els.iter().find(|e| e.id == id)?.clone();
        Some(Found { layer: l.id, index, kind: l.kind, el })
    })
}

/// The armature layer holding bone `id`, and its armature.
fn find_bone(s: &Session, id: BoneId) -> Result<(LayerId, Arc<Armature>)> {
    s
        .timeline()
        .layers
        .iter()
        .filter(|l| l.kind == LayerKind::Armature)
        .find_map(|l| l.bone_data_at(s.frame).filter(|a| a.bone(id).is_some()).map(|a| (l.id, Arc::new(a.clone()))))
        .ok_or_else(|| EngineError::State(format!("no bone with id {} in this scene", id.0)))
}

/// Resolve a first-class modern joint, or the historical bone API.
/// The returned bone identifies the legacy bone, if one was supplied.
fn find_joint_target(s: &Session, p: &Value) -> Result<(LayerId, Arc<Armature>, ElementId, Option<BoneId>)> {
    let joint = opt_u64(p, "joint")?.map(ElementId);
    let bone = opt_u64(p, "bone")?.map(BoneId);
    if joint.is_some() && bone.is_some() { return Err(EngineError::Param("specify joint or bone, not both".into())); }
    if let Some(joint) = joint {
        let selected = opt_u64(p, "layer")?.map(LayerId);
        for layer in &s.timeline().layers {
            if selected.is_some_and(|id| id != layer.id) { continue; }
            if let Some(arm) = layer.bone_data_at(s.frame).filter(|a| a.is_layer_rig() && a.contains(joint)) {
                return Ok((layer.id, Arc::new(arm.clone()), joint, None));
            }
        }
        return Err(EngineError::State("joint does not exist on the selected LayerRig".into()));
    }
    let id = bone.ok_or_else(|| EngineError::Param("joint or bone is required".into()))?;
    let (lid, arm) = find_bone(s, id)?;
    let parent = arm.bone(id).ok_or_else(|| EngineError::State("bone no longer exists".into()))?.parent;
    Ok((lid, arm, parent, Some(id)))
}

fn bone_param(p: &Value) -> Result<BoneId> {
    opt_u64(p, "bone")?.map(BoneId).ok_or_else(|| EngineError::Param("param 'bone' (a bone id; see bone.info) is required".into()))
}

/// Largest stage coordinate a bone point may have.
const MAX_COORD: f32 = 1_000_000.0;

fn opt_point(p: &Value, key: &str) -> Result<Option<Vec2>> {
    let bad = || EngineError::Param(format!("param '{key}' must be [x, y] (finite numbers within ±1,000,000)"));
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(a)) if a.len() == 2 => {
            let n = |i: usize| a.get(i).and_then(Value::as_f64).filter(|v| v.is_finite() && v.abs() <= f64::from(MAX_COORD)).map(|v| v as f32).ok_or_else(bad);
            Ok(Some(Vec2::new(n(0)?, n(1)?)))
        }
        Some(_) => Err(bad()),
    }
}

fn unlocked(s: &Session, id: LayerId) -> Result<()> {
    let tl = s.timeline();
    let l = tl.layer(id).ok_or_else(|| EngineError::State(format!("no layer with id {}", id.0)))?;
    if l.locked || tl.locked_by_folder(id) {
        return Err(EngineError::State(format!("layer '{}' is locked", l.name)));
    }
    Ok(())
}

/// Takes instance `id` off the keyframe covering the playhead on layer `layer`.
fn take_off(s: &mut Session, layer: LayerId, id: ElementId) -> Result<()> {
    let frame = s.frame;
    let l = s.layer_mut(Some(layer))?;
    if let Some(k) = l.keyframe_index_at(frame).and_then(|i| l.keyframe_mut(i)) {
        k.elements.retain(|e| e.id != id);
    }
    Ok(())
}

/// A layer name `base_N` no layer of the scene has yet.
fn fresh_name(s: &Session, base: &str) -> String {
    let tl = s.timeline();
    (1..).map(|n| format!("{base}{n}")).find(|n| tl.layers.iter().all(|l| &l.name != n)).unwrap_or_else(|| base.to_string())
}

/// Places only the selected keyframe's instances after its armature changed.
fn rebake(layer: &mut Layer, frame: u32) {
    let Some(arm) = layer.bone_data_at(frame).cloned() else { return };
    if arm.is_layer_rig() { return; } // Never bake pose into bind/rest artwork.
    let Some(index) = layer.keyframe_index_at(frame) else { return };
    let Some(key) = layer.keyframes.get_mut(index) else { return };
    let key = Arc::make_mut(key);
    let pose = key.pose.allowed(&arm);
    armature::apply(&arm, &mut key.elements, &pose);
}

fn store_bone_data(s: &mut Session, layer: LayerId, data: Armature) -> Result<()> {
    let frame = s.frame;
    let target = s.layer_mut(Some(layer))?;
    if !target.set_bone_data_at(frame, data) {
        return Err(EngineError::State(format!("the armature has no keyframe at frame {}", frame + 1)));
    }
    rebake(target, frame);
    Ok(())
}

/// A new armature layer at `index` holding `arm` and `elements` on one pose that spans from the
/// keyframe of `from` at the playhead to the end of the timeline (a classic tween on it, so
/// poses keyed later tween).
fn armature_layer(s: &mut Session, from: LayerId, index: usize, elements: Vec<Arc<Element>>, arm: Armature) -> Result<LayerId> {
    let (start, end) = s.timeline().layer(from).and_then(|l| l.keyframe_at(s.frame)).map_or((s.frame, s.frame + 1), |k| (k.start, k.end()));
    let end = end.max(s.frame_count());
    if s.timeline().layers.len() >= 1000 {
        return Err(EngineError::State("too many layers (limit 1000)".into()));
    }
    let lid = LayerId(s.doc.alloc_id());
    let mut layer = Layer::new(lid, fresh_name(s, "Armature_"));
    layer.kind = LayerKind::Armature;
    // Bones show in the layer colour: a green that reads on light and dark artwork.
    layer.color = Rgba::hex(0x2fb67c);
    let mut k = Keyframe::new(start, end.saturating_sub(start).max(1));
    k.armature = Some(Arc::new(arm));
    k.elements = elements;
    k.tween = Some(Tween::default());
    layer.keyframes = vec![Arc::new(k)];
    let tl = crate::editing::edited_mut(&mut s.doc, s.scene, &s.editing)?;
    layer.parent = tl.container_at(index, LayerKind::Armature);
    tl.layers.insert(index.min(tl.layers.len()), Arc::new(layer));
    tl.repair_masks();
    Ok(lid)
}

/// What a new bone starts on: an element (an instance or a shape), or the joint node at the end
/// of a bone inside a shape (ADR 0098).
struct Start {
    layer: LayerId,
    index: usize,
    /// The element or joint node the bone hangs from.
    node: ElementId,
    /// Its transform at the playhead (as posed).
    world: Affine,
    /// The armature it is part of already.
    arm: Option<Arc<Armature>>,
    /// The element itself, when the bone starts on one.
    el: Option<Arc<Element>>,
    /// The end of the bone it hangs from (stage px): every bone from it starts there.
    joint: Option<Vec2>,
}

/// Whether a bone can move `el` as a whole: a symbol instance, or a shape (which bones inside
/// it may then bend).
fn rigid(el: &Element) -> bool {
    matches!(el.kind, ElementKind::Symbol { .. } | ElementKind::Shape(_))
}

/// `el` as it goes onto an armature layer: a shape there is an object (merge drawing, ADR 0031,
/// leaves it alone).
fn as_member(el: &Arc<Element>) -> Arc<Element> {
    match &el.kind {
        ElementKind::Shape(x) if x.merge => {
            let mut e = (**el).clone();
            if let ElementKind::Shape(x) = &mut e.kind {
                x.merge = false;
            }
            Arc::new(e)
        }
        _ => el.clone(),
    }
}

/// The start of a bone on element `x` (found at the playhead).
fn start_on(s: &Session, x: Found) -> Result<Start> {
    let arm = (x.kind == LayerKind::Armature).then(|| s.timeline().layer(x.layer).and_then(|l| l.bone_data_at(s.frame)).cloned().map(Arc::new).unwrap_or_default());
    // An element that already hangs from a bone has one joint, that bone's end: every bone from
    // it starts there, wherever on it the drag began, so the chain stays joined end to start and
    // turns about the joints it shows, as in Animate (#239).
    let joint = arm.as_ref().and_then(|a| a.bone_into(x.el.id)).map(|b| x.el.transform.apply(b.tail));
    Ok(Start { layer: x.layer, index: x.index, node: x.el.id, world: x.el.transform, arm, el: Some(x.el), joint })
}

/// The start of a bone on the end of bone `b`: the element it moves, or for a bone inside a
/// shape its joint node.
fn start_on_bone(s: &Session, b: BoneId) -> Result<Start> {
    let (lid, arm) = find_bone(s, b)?;
    let bone = arm.bone(b).ok_or_else(|| EngineError::State("no such bone".into()))?;
    let off = || EngineError::State(format!("the bone isn't on the stage at frame {}", s.frame + 1));
    if bone.shape.is_none() {
        return start_on(s, find_instance(s, bone.child).ok_or_else(off)?);
    }
    let tl = s.timeline();
    let index = tl.layers.iter().position(|l| l.id == lid).ok_or_else(off)?;
    let l = tl.layer(lid).ok_or_else(off)?;
    let (_, els) = evaluate_layer_elements(l, s.frame).ok_or_else(off)?;
    let pose = armature::pose_at(l, s.frame).unwrap_or_default();
    let world = armature::place(&arm, &els, &pose).get(&bone.child).copied().ok_or_else(off)?;
    Ok(Start { layer: lid, index, node: bone.child, world, joint: Some(world.apply(bone.tail)), arm: Some(arm), el: None })
}

/// Commit a complete joint chain in one undo step. Draft joints are only UI
/// state, so moving them before completion never rebinds the source artwork.
/// Bones and keyed poses live in the dedicated Armature sublayer of the host.
fn layer_chain(s: &mut Session, p: &Value) -> Result<Value> {
    let selected = opt_u64(p, "layer")?.map(LayerId).unwrap_or(s.layer);
    let tl = s.timeline();
    let selected_layer = tl.layer(selected).ok_or_else(|| EngineError::State("layer does not exist".into()))?;
    let host = if selected_layer.kind == LayerKind::Armature && selected_layer.is_layer_rig_at(s.frame) {
        selected_layer.parent.ok_or_else(|| EngineError::State("bone sublayer has no artwork parent".into()))?
    } else { selected };
    let source = tl.layer(host).ok_or_else(|| EngineError::State("host layer does not exist".into()))?;
    if source.kind != LayerKind::Normal {
        return Err(EngineError::State("bone chains need a normal artwork layer; select its child skeleton or the artwork layer".into()));
    }
    if tl.layers.iter().position(|l| l.id == host).is_none_or(|i| tl.depth(i) + 1 >= anicraft_doc::MAX_LAYER_DEPTH) {
        return Err(EngineError::State("the layer nesting limit prevents adding a bone sublayer".into()));
    }
    // Locking artwork protects its authored geometry, not the independent
    // Bones child layer. Creating or extending a LayerRig never edits the
    // host's keyframes, Shapes or Native NURBS.
    // A locked containing folder still locks the whole branch, and a locked
    // Bones sublayer must be respected in its own right.
    if tl.locked_by_folder(host) {
        return Err(EngineError::State("the artwork layer belongs to a locked folder".into()));
    }
    let child = tl.bone_sublayer(host).map(|l| l.id);
    if let Some(id) = child { unlocked(s, id)?; }
    if child.is_none() && tl.layers.len() > 998 { return Err(EngineError::State("two rows are required for a new Bones and Effectors hierarchy (limit 1000)".into())); }
    if child.is_none() && tl.layers.iter().position(|l| l.id == host).is_some_and(|i| tl.depth(i) + 2 >= anicraft_doc::MAX_LAYER_DEPTH) {
        return Err(EngineError::State("the nested Bones/Effectors hierarchy exceeds the layer depth limit".into()));
    }
    let mut arm = child.and_then(|id| tl.layer(id)).and_then(|l| l.bone_data_at(s.frame)).cloned().unwrap_or_default();
    if !arm.bones.iter().all(|b| b.layer_joint) { return Err(EngineError::State("the child contains a legacy armature".into())); }
    let values = p.get("joints").and_then(Value::as_array).ok_or_else(|| EngineError::Param("joints must be an array of [x,y] points".into()))?;
    if values.len() < 2 || arm.bones.len() + values.len() - 1 > MAX_BONES {
        return Err(EngineError::Param(format!("a chain needs at least two joints; at most {MAX_BONES} bones per layer")));
    }
    let mut joints = Vec::with_capacity(values.len());
    for value in values {
        joints.push(opt_point(&json!({"point":value}), "point")?.ok_or_else(|| EngineError::Param("all joints must be finite [x,y] points".into()))?);
    }
    for pair in joints.windows(2) {
        if pair[0].distance(pair[1]) < 0.001 { return Err(EngineError::Param("consecutive joints must not overlap".into())); }
    }
    let previous = opt_u64(p, "parent")?.map(BoneId);
    let start_joint = opt_u64(p, "start_joint")?.map(ElementId);
    if previous.is_some() && start_joint.is_some() {
        return Err(EngineError::Param("give either parent bone or start_joint, not both".into()));
    }
    let mut node = if let Some(joint) = start_joint {
        let point = arm.bones.iter().find(|b| b.child == joint).map(|b| b.tail)
            .or_else(|| arm.bones.iter().find(|b| b.parent == joint).map(|b| b.head))
            .ok_or_else(|| EngineError::State("start_joint does not belong to this armature".into()))?;
        if joints[0].distance(point) > 0.5 {
            return Err(EngineError::Param("the chain must start at the selected joint's rest position".into()));
        }
        joint
    } else if let Some(id) = previous {
        let bone = arm.bone(id).filter(|b| b.layer_joint).ok_or_else(|| EngineError::State("the parent joint must be in this bone sublayer".into()))?;
        if joints[0].distance(bone.tail) > 0.5 {
            return Err(EngineError::Param("the chain must start at the selected joint's rest position".into()));
        }
        bone.child
    } else { ElementId(s.doc.alloc_id()) };
    // Exact topological attachment: the supplied first point is only a
    // validation hint. Never store an approximated, detached starting point.
    if previous.is_some() || start_joint.is_some() {
        let canonical = arm.bones.iter().find(|b| b.child == node).map(|b| b.tail)
            .or_else(|| arm.bones.iter().find(|b| b.parent == node).map(|b| b.head))
            .ok_or_else(|| EngineError::State("starting joint no longer exists".into()))?;
        joints[0] = canonical;
    }
    let mut made = Vec::with_capacity(joints.len() - 1);
    for pair in joints.windows(2) {
        let id = BoneId(s.doc.alloc_id());
        let child_node = ElementId(s.doc.alloc_id());
        let mut bone = Bone::new(id, node, child_node, pair[0], pair[1], Affine::IDENTITY);
        bone.layer_joint = true;
        bone.name = format!("Bone_{}", id.0);
        if arm.joint_style(node).is_none_or(|style| style.name.is_empty()) { arm.joint_style_mut(node).name = format!("Joint_{}", node.0); }
        arm.joint_style_mut(child_node).name = format!("Joint_{}", child_node.0);
        if previous.is_none() && start_joint.is_none() && made.is_empty() {
            bone.slide_x = Some(Limits { min: -MAX_SLIDE, max: MAX_SLIDE });
            bone.slide_y = Some(Limits { min: -MAX_SLIDE, max: MAX_SLIDE });
        }
        arm.bones.push(bone);
        made.push(id.0);
        node = child_node;
    }
    let made_new = child.is_none();
    let skeleton = match child {
        Some(id) => {
            let at = s.frame;
            let layer = s.layer_mut(Some(id))?;
            // Commit the rest additions at an actual timeline key immediately,
            // including when the playhead was inside a held interval.
            insert_keyframe_at(layer, at, true)?;
            let index = layer.keyframe_index_at(at).ok_or_else(|| EngineError::State("bone keyframe was not created".into()))?;
            let key = Arc::make_mut(layer.keyframes.get_mut(index).ok_or_else(|| EngineError::State("bone keyframe was not created".into()))?);
            for bone in &made {
                key.pose.set(BoneId(*bone), 0.0);
            }
            key.layer_rig = Some(Arc::new(anicraft_doc::LayerRig(arm)));
            key.armature = None;
            id
        }
        None => {
            let id = LayerId(s.doc.alloc_id());
            let host_name = s.timeline().layer(host).map_or("Layer", |l| l.name.as_str());
            let name = format!("{host_name} · Bones");
            let span = s.frame_count().max(s.frame.saturating_add(1)).max(1);
            let mut layer = Layer::new(id, name);
            layer.kind = LayerKind::Armature;
            layer.parent = Some(host);
            layer.color = Rgba::hex(0x2fb67c);
            // The skeleton remains available when the artwork timeline is extended.
            layer.post_visibility = anicraft_doc::OutsideFrameMode::Continue;
            let mut key = Keyframe::new(0, span);
            key.tween = Some(Tween::default());
            for bone in &made { key.pose.set(BoneId(*bone), 0.0); }
            key.layer_rig = Some(Arc::new(anicraft_doc::LayerRig(arm)));
            layer.keyframes = vec![Arc::new(key)];
            if s.frame > 0 { insert_keyframe_at(&mut layer, s.frame, true)?; }
            if s.frame > 0 && let Some(first) = layer.keyframe_mut(0) {
                first.layer_rig = Some(Arc::new(anicraft_doc::LayerRig(Armature::default())));
                first.pose = Default::default();
            }
            let tl = crate::editing::edited_mut(&mut s.doc, s.scene, &s.editing)?;
            let index = tl.layers.iter().position(|l| l.id == host).ok_or_else(|| EngineError::State("host layer disappeared".into()))?;
            tl.layers.insert(index + 1, Arc::new(layer));
            tl.repair_masks();
            id
        }
    };
    // A new LayerRig always owns one ordinary geometry sublayer, but its content
    // is an editor-only rig controller and can never become movie artwork.
    let controllers = ensure_effector_layer(s, skeleton)?;
    s.layer = skeleton;
    s.selection.clear();
    Ok(json!({"layer":skeleton.0,"host":host.0,"effectors":controllers.0,"bones":made,"bone":made.last().copied(),"created":made_new}))
}

fn add(s: &mut Session, p: &Value) -> Result<Value> {
    let from = opt_u64(p, "from")?.map(ElementId);
    let parent = opt_u64(p, "parent")?.map(BoneId);
    let to = opt_u64(p, "to")?.map(ElementId).ok_or_else(|| EngineError::Param("param 'to' (the id of the instance or shape the bone moves) is required".into()))?;
    let (head, tail) = (opt_point(p, "head")?, opt_point(p, "tail")?);
    let name = opt_str(p, "name")?.unwrap_or("").trim().to_string();
    if name.len() > MAX_NAME {
        return Err(EngineError::Param(format!("param 'name' must be at most {MAX_NAME} bytes")));
    }
    let missing = |id: ElementId| EngineError::State(format!("no instance or shape with id {} on the stage at frame {}", id.0, s.frame + 1));
    let f = match (parent, from) {
        (Some(_), Some(_)) => return Err(EngineError::Param("give 'from' (an instance or shape) or 'parent' (a bone to continue from its end), not both".into())),
        (Some(b), None) => start_on_bone(s, b)?,
        (None, Some(id)) => start_on(s, find_instance(s, id).ok_or_else(|| missing(id))?)?,
        (None, None) => return Err(EngineError::Param("param 'from' (the id of the instance or shape the bone starts on) or 'parent' (a bone to continue from its end) is required".into())),
    };
    if f.node == to {
        return Err(EngineError::Param("a bone joins two different things".into()));
    }
    let t = find_instance(s, to).ok_or_else(|| missing(to))?;
    for (el, kind, layer) in [(f.el.as_ref(), s.timeline().layer(f.layer).map_or(LayerKind::Normal, |l| l.kind), f.layer), (Some(&t.el), t.kind, t.layer)] {
        if el.is_some_and(|e| !rigid(e)) {
            return Err(EngineError::State("bones join symbol instances and shapes: convert other artwork to a symbol first (Modify › Convert to Symbol, F8)".into()));
        }
        if !matches!(kind, LayerKind::Normal | LayerKind::Armature) {
            return Err(EngineError::State("bones join artwork on normal layers (not on guide or mask layers)".into()));
        }
        unlocked(s, layer)?;
    }
    let ta = (t.kind == LayerKind::Armature).then(|| s.timeline().layer(t.layer).and_then(|l| l.bone_data_at(s.frame)).cloned().map(Arc::new).unwrap_or_default());
    match (&f.arm, &ta) {
        (_, Some(a)) if f.layer == t.layer && a.bone_into(to).is_some() => return Err(EngineError::State("that already hangs from a bone; each instance or shape has one bone into it".into())),
        (_, Some(_)) if f.layer == t.layer => return Err(EngineError::State("that is the armature's root: drag from the root to the others instead".into())),
        (None, Some(_)) => return Err(EngineError::State("start the bone on the armature: drag from one of its bones, instances or shapes to the new one".into())),
        (Some(_), Some(_)) => return Err(EngineError::State("those are in different armatures".into())),
        _ => {}
    }
    if f.arm.as_ref().is_some_and(|a| a.bones.len() >= MAX_BONES) {
        return Err(EngineError::State(format!("an armature has at most {MAX_BONES} bones")));
    }
    let (wf, wt) = (f.world, t.el.transform);
    let singular = || EngineError::State("artwork scaled to nothing can't hold a bone".into());
    let (inv_f, inv_t) = (wf.inverse().ok_or_else(singular)?, wt.inverse().ok_or_else(singular)?);
    // The joint: the end of the bone the start hangs from, when it hangs from one; a root's
    // bones start where given (a torso's shoulders and hips), else at its registration point.
    let head = f.joint.or(head).unwrap_or(wf.translation());
    let tail = tail.unwrap_or(wt.translation());
    let rest = inv_f.mul(&wt);
    if !rest.is_finite() || rest.inverse().is_none() {
        return Err(singular());
    }
    let id = BoneId(s.doc.alloc_id());
    let bone = Bone { name, ..Bone::new(id, f.node, to, inv_f.apply(head), inv_t.apply(tail), rest) };
    let moved = as_member(&t.el);
    take_off(s, t.layer, to)?;
    let lid = match (&f.arm, &f.el) {
        (None, Some(root)) => {
            // The first bone: both go to a new armature layer above them.
            take_off(s, f.layer, f.node)?;
            let arm = Armature { bones: vec![bone], ..Default::default() };
            armature_layer(s, f.layer, f.index.min(t.index), vec![as_member(root), moved], arm)?
        }
        _ => {
            // Another bone on this armature: what it moves joins every pose, at angle 0.
            let frame = s.frame;
            let l = s.layer_mut(Some(f.layer))?;
            let mut arm = l.bone_data_at(frame).cloned().unwrap_or_default();
            arm.bones.push(bone);
            if !l.set_bone_data_at(frame, arm) { return Err(EngineError::State("the armature has no keyframe at the playhead".into())); }
            if let Some(index) = l.keyframe_index_at(frame) && let Some(key) = l.keyframes.get_mut(index) { Arc::make_mut(key).elements.push(moved.clone()); }
            rebake(l, frame);
            f.layer
        }
    };
    s.layer = lid;
    s.selection.clear();
    Ok(json!({"bone": id.0, "layer": lid.0, "created": lid != f.layer}))
}

/// How many keyframes of an armature layer hold a pose of their own (more than one: the
/// armature is animated).
pub(crate) fn poses(l: &Layer) -> usize {
    l.keyframes.iter().filter(|k| !k.elements.is_empty() || !k.pose.is_empty()).count()
}

fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    let id = bone_param(p)?;
    let (lid, arm) = find_bone(s, id)?;
    unlocked(s, lid)?;
    let gone = arm.subtree(id);
    if arm.bone(id).is_some_and(|bone| bone.layer_joint) {
        let mut left = (*arm).clone();
        left.bones.retain(|b| !gone.contains(&b.id));
        left.angle_links.retain(|link| !gone.contains(&link.first) && !gone.contains(&link.second));
        left.sanitize();
        let deleted = false;
        let frame = s.frame;
        let layer = s.layer_mut(Some(lid))?;
        if !layer.set_bone_data_at(frame,left) { return Err(EngineError::State("the armature has no keyframe at the playhead".into())); }
        if let Some(index)=layer.keyframe_index_at(frame) && let Some(key)=layer.keyframes.get_mut(index) { Arc::make_mut(key).pose.retain(|bone| !gone.contains(&bone)); }
        s.selection.clear();
        return Ok(json!({"removed":gone.iter().map(|b| b.0).collect::<Vec<_>>(),"layer":lid.0,"freed":[],"unbound":[],"armature_removed":deleted}));
    }
    if arm.bone(id).is_some_and(|bone| bone.native.is_some()) {
        return remove_native_bone(s, lid, &arm, &gone);
    }
    // Ordinary bones may also have NURBS anchors bound by the Inspector.
    let shared: Vec<_> = s.timeline().layer(lid).into_iter().flat_map(|l|&l.keyframes).filter(|k| !k.covers(s.frame)).filter_map(|k|k.skeleton()).flat_map(|a|a.bones.iter().map(|b|b.id)).collect();
    for obj in Arc::make_mut(&mut s.doc.native_objects) { obj.anchors.retain(|a| shared.contains(&a.bone) || !gone.contains(&a.bone)); }
    let mut left = (*arm).clone();
    left.bones.retain(|b| !gone.contains(&b.id));
    left.angle_links.retain(|link| !gone.contains(&link.first) && !gone.contains(&link.second));
    let dissolve = left.is_empty() && s.timeline().layer(lid).is_some_and(|l|l.keyframes.len()==1);
    // A shape left with no bones inside it has no skin: it stays as it looks at the playhead.
    let unbound: Vec<ElementId> = left.skins.iter().map(|k| k.shape).filter(|sh| left.bones_in(*sh).next().is_none()).collect();
    left.skins.retain(|k| !unbound.contains(&k.shape));
    skin::rebind(&mut left);
    // What no bone holds any more leaves the armature: the instances and shapes the removed
    // bones moved (a bone inside a shape moves no element), and with the last bone everything.
    let stay = left.members();
    let freed: Vec<ElementId> = arm.members().into_iter().filter(|m| !stay.contains(m)).collect();
    let tl = s.timeline();
    let index = tl.layers.iter().position(|l| l.id == lid).ok_or_else(|| EngineError::State("the armature layer went away".into()))?;
    let layer = tl.layer(lid).ok_or_else(|| EngineError::State("the armature layer went away".into()))?;
    let current = layer.keyframe_at(s.frame).ok_or_else(||EngineError::State("No authored armature key".into()))?;
    let (start,end) = (current.start,current.end());
    // The freed elements as they look at the playhead (or at the armature's first frame).
    let at = s.frame.clamp(start, end.saturating_sub(1).max(start));
    let now: Vec<Arc<Element>> = evaluate_layer_elements(layer, at).map(|(_, e)| e.to_vec()).unwrap_or_default();
    let shown: Vec<Arc<Element>> = now.iter().filter(|e| freed.contains(&e.id)).cloned().collect();
    let held: Vec<(ElementId, Arc<anicraft_geom::Path>)> = now
        .iter()
        .filter(|e| unbound.contains(&e.id) && stay.contains(&e.id))
        .filter_map(|e| match &e.kind {
            ElementKind::Shape(x) => Some((e.id, x.path.clone())),
            _ => None,
        })
        .collect();
    let folder = layer.parent.filter(|p| tl.layer(*p).is_some_and(|x| x.kind == LayerKind::Folder));
    let new_id = LayerId(s.doc.alloc_id());
    let mut freed_layer = Layer::new(new_id, fresh_name(s, "Layer "));
    freed_layer.parent = folder;
    let mut k = Keyframe::new(start, end.saturating_sub(start).max(1));
    k.elements = shown;
    freed_layer.keyframes = vec![Arc::new(k)];
    let tl = crate::editing::edited_mut(&mut s.doc, s.scene, &s.editing)?;
    let own_layer = dissolve || !freed.is_empty();
    if dissolve {
        tl.layers.retain(|l| l.id != lid);
        tl.layers.insert(index.min(tl.layers.len()), Arc::new(freed_layer));
    } else {
        let l = tl.layer_mut(lid).ok_or_else(|| EngineError::State("the armature layer went away".into()))?;
        for k in l.keyframes.iter_mut().filter(|k|k.covers(at)) {
            let k = Arc::make_mut(k);
            k.elements.retain(|e| !freed.contains(&e.id));
            k.pose.retain(|b| !gone.contains(&b));
            for e in &mut k.elements {
                if let Some((_, path)) = held.iter().find(|h| h.0 == e.id)
                    && let ElementKind::Shape(x) = &mut Arc::make_mut(e).kind
                {
                    x.path = path.clone();
                }
            }
        }
        if !l.set_bone_data_at(at,left) { return Err(EngineError::State("the armature has no keyframe at the playhead".into())); }
        rebake(l,at);
        if own_layer {
            tl.layers.insert((index + 1).min(tl.layers.len()), Arc::new(freed_layer));
        }
    }
    tl.repair_masks();
    s.layer = if dissolve { new_id } else { lid };
    s.selection.clear();
    let layer = if own_layer { new_id } else { lid };
    Ok(json!({"removed": gone.iter().map(|b| b.0).collect::<Vec<_>>(), "freed": freed.iter().map(|e| e.0).collect::<Vec<_>>(), "unbound": unbound.iter().filter(|u| stay.contains(u)).map(|e| e.0).collect::<Vec<_>>(), "layer": layer.0, "armature_removed": dissolve}))
}

fn set_limits(s: &mut Session, p: &Value) -> Result<Value> {
    let id = bone_param(p)?;
    let constrain = opt_bool(p, "constrain")?;
    let (min, max) = (opt_f32(p, "min")?, opt_f32(p, "max")?);
    if [min, max].into_iter().flatten().any(|v| !v.is_finite()) {
        return Err(EngineError::Param("joint limits must be finite".into()));
    }
    let (lid, arm) = find_bone(s, id)?;
    unlocked(s, lid)?;
    let cur = arm.bone(id).and_then(|b| b.limits);
    let limits = if constrain == Some(false) {
        None
    } else {
        // Turning limits on without numbers: a quarter turn either way.
        let base = cur.unwrap_or(Limits { min: -std::f32::consts::FRAC_PI_2, max: std::f32::consts::FRAC_PI_2 });
        let l = Limits { min: min.map_or(base.min, f32::to_radians), max: max.map_or(base.max, f32::to_radians) };
        if l.min > l.max {
            return Err(EngineError::Param("the joint's min must be at most its max".into()));
        }
        Some(l)
    };
    let frame=s.frame;
    let l = s.layer_mut(Some(lid))?;
    let mut arm = (*arm).clone();
    if let Some(b) = arm.bone_mut(id) {
        b.limits = limits;
    }
    if let Some(index)=l.keyframe_index_at(frame) && let Some(k)=l.keyframes.get_mut(index) && let Some(b)=arm.bone(id) {
        let a=k.pose.angle(id);
        if b.allow(a)!=a {Arc::make_mut(k).pose.set(id,b.allow(a));}
    }
    if !l.set_bone_data_at(frame,arm) {return Err(EngineError::State("the armature has no keyframe at the playhead".into()));}
    rebake(l,frame);
    Ok(json!({"bone": id.0, "constrain": limits.is_some(), "min": limits.map(|l| l.min.to_degrees()), "max": limits.map(|l| l.max.to_degrees())}))
}

/// The translation limits of an axis that slides freely.
const FREE: Limits = Limits { min: -MAX_SLIDE, max: MAX_SLIDE };

fn set_translation(s: &mut Session, p: &Value) -> Result<Value> {
    let id = bone_param(p)?;
    let axis = str_req(p, "axis")?;
    let along_x = match axis {
        "x" => true,
        "y" => false,
        _ => return Err(EngineError::Param("param 'axis' must be \"x\" or \"y\"".into())),
    };
    let (enabled, constrain) = (opt_bool(p, "enabled")?, opt_bool(p, "constrain")?);
    let (min, max) = (opt_f32(p, "min")?, opt_f32(p, "max")?);
    for v in [min, max].into_iter().flatten() {
        if !(-MAX_SLIDE..=MAX_SLIDE).contains(&v) {
            return Err(EngineError::Param("joint translation limits must be within ±10,000 px".into()));
        }
    }
    let (lid, arm) = find_bone(s, id)?;
    unlocked(s, lid)?;
    let b = arm.bone(id).ok_or_else(|| EngineError::State("no such bone".into()))?;
    let cur = if along_x { b.slide_x } else { b.slide_y };
    let limits = if enabled == Some(false) {
        None
    } else if enabled.is_none() && constrain.is_none() && min.is_none() && max.is_none() {
        return Err(EngineError::Param("give 'enabled', 'constrain' or limits ('min', 'max')".into()));
    } else if constrain == Some(false) {
        Some(FREE)
    } else if constrain.is_none() && min.is_none() && max.is_none() {
        // Enabling: freely, or as it was.
        Some(cur.unwrap_or(FREE))
    } else {
        // Constraining without numbers: 50 px either way.
        let base = cur.filter(|l| *l != FREE).unwrap_or(Limits { min: -50.0, max: 50.0 });
        let l = Limits { min: min.unwrap_or(base.min), max: max.unwrap_or(base.max) };
        if l.min > l.max {
            return Err(EngineError::Param("the joint's min must be at most its max".into()));
        }
        Some(l)
    };
    if b.layer_joint && arm.bone_into(b.parent).is_some() {
        return Err(EngineError::State("a connected LayerRig joint cannot slide away from its parent; move the joint with bone.move_joint instead".into()));
    }
    let mut arm = (*arm).clone();
    if let Some(b) = arm.bone_mut(id) {
        if along_x {
            b.slide_x = limits;
        } else {
            b.slide_y = limits;
        }
    }
    let frame=s.frame;
    let l = s.layer_mut(Some(lid))?;
    if let Some(index)=l.keyframe_index_at(frame) && let Some(k)=l.keyframes.get_mut(index) && let Some(b)=arm.bone(id) {
        let v=k.pose.slide(id);
        if b.allow_slide(v)!=v {Arc::make_mut(k).pose.set_slide(id,b.allow_slide(v));}
    }
    if !l.set_bone_data_at(frame,arm) {return Err(EngineError::State("the armature has no keyframe at the playhead".into()));}
    rebake(l,frame);
    Ok(json!({"bone": id.0, "axis": axis, "enabled": limits.is_some(), "constrain": limits.is_some_and(|l| l != FREE), "min": limits.map(|l| l.min), "max": limits.map(|l| l.max)}))
}

/// Pushup stays inside each real Bone and does not create another selectable
/// Shape, layer, proxy, or a bind operation. Its per-frame values belong to Pose.
fn set_pushup(s: &mut Session, p: &Value) -> Result<Value> {
    let (lid, found, joint, supplied_bone) = find_joint_target(s, p)?;
    let radius = opt_f32(p, "radius")?;
    let falloff_radius = opt_f32(p, "falloff_radius")?;
    let enabled = opt_bool(p, "enabled")?;
    let axis = opt_str(p, "axis")?;
    let constrain = opt_bool(p, "constrain")?;
    let min = opt_f32(p, "min")?;
    let max = opt_f32(p, "max")?;
    if let Some(r) = radius && !(1.0..=MAX_PUSHUP_RADIUS).contains(&r) {
        return Err(EngineError::Param("Pushup radius must be 1–10,000 px".into()));
    }
    if let Some(r) = falloff_radius && !(1.0..=MAX_PUSHUP_RADIUS).contains(&r) {
        return Err(EngineError::Param("Pushup falloff radius must be 1–10,000 px".into()));
    }
    if axis.is_none() && (min.is_some() || max.is_some() || constrain.is_some()) {
        return Err(EngineError::Param("Pushup limits require axis: along, normal, or scale".into()));
    }
    if radius.is_none() && falloff_radius.is_none() && enabled.is_none() && axis.is_none() {
        return Err(EngineError::Param("give radius, falloff_radius, enabled, or axis with Pushup limits".into()));
    }
    unlocked(s, lid)?;
    let mut arm = (*found).clone();
    let is_modern = arm.is_layer_rig();
    if is_modern && !arm.t_pose { return Err(EngineError::State("Edit joint Pushup rest values in the LayerRig T-pose".into())); }
    let mut pushup = if is_modern { arm.joint_pushup(joint) } else {
        let id = supplied_bone.ok_or_else(|| EngineError::Param("legacy Pushup requires a bone ID".into()))?;
        arm.bone(id).ok_or_else(|| EngineError::State("bone no longer exists".into()))?.pushup
    };
    if let Some(v) = enabled { pushup.enabled = v; }
    if let Some(v) = radius { pushup.radius = v; }
    if let Some(v) = falloff_radius { pushup.falloff_radius = Some(v); }
    if let Some(axis) = axis {
        let (cur, bound, default) = match axis {
            "along" => (pushup.along, MAX_SLIDE, Limits { min: -30.0, max: 30.0 }),
            "normal" => (pushup.normal, MAX_SLIDE, Limits { min: -30.0, max: 30.0 }),
            "scale" => (pushup.scale, MAX_PUSHUP_SCALE, Limits { min: 0.5, max: 1.5 }),
            _ => return Err(EngineError::Param("Pushup axis must be along, normal, or scale".into())),
        };
        let limits = if constrain == Some(false) {
            None
        } else if constrain == Some(true) || min.is_some() || max.is_some() {
            let base = cur.unwrap_or(default);
            let l = Limits { min: min.unwrap_or(base.min), max: max.unwrap_or(base.max) };
            let low = if axis == "scale" { MIN_PUSHUP_SCALE } else { -bound };
            if !(low..=bound).contains(&l.min) || !(low..=bound).contains(&l.max) || l.min > l.max {
                return Err(EngineError::Param("invalid Pushup limits or reversed min/max".into()));
            }
            Some(l)
        } else { cur };
        match axis {
            "along" => pushup.along = limits,
            "normal" => pushup.normal = limits,
            _ => pushup.scale = limits,
        }
    }
    if is_modern { arm.joint_style_mut(joint).pushup = pushup; }
    else if let Some(id) = supplied_bone {
        if let Some(bone) = arm.bone_mut(id) { bone.pushup = pushup; }
    }
    let follow = if is_modern { arm.bones.iter().find(|b| b.parent == joint).map(|b| b.id) }
        else { supplied_bone };
    let frame=s.frame;
    let layer = s.layer_mut(Some(lid))?;
    if let Some(id) = follow {
        if let Some(index)=layer.keyframe_index_at(frame) && let Some(key)=layer.keyframes.get_mut(index) {
            let before = key.pose.pushup(id);
            let (along, normal, scale) = pushup.allowed(before.0, before.1, before.2);
            if before != (along, normal, scale) { Arc::make_mut(key).pose.set_pushup(id, along, normal, scale); }
        }
    }
    if !layer.set_bone_data_at(frame,arm) {return Err(EngineError::State("the armature has no keyframe at the playhead".into()));}
    Ok(json!({"joint":joint.0,"bone":supplied_bone.map(|b| b.0),"pushup":pushup}))
}


/// The rest angle is sampled from the two outward rays of a common joint.
/// Links are separate armature objects, not spring fields on bones or keys.
fn angle_link_add(s: &mut Session, p: &Value) -> Result<Value> {
    let first = BoneId(opt_u64(p, "first")?.ok_or_else(|| EngineError::Param("first bone ID is required".into()))?);
    let second = BoneId(opt_u64(p, "second")?.ok_or_else(|| EngineError::Param("second bone ID is required".into()))?);
    let stiffness = opt_f32(p, "stiffness")?.unwrap_or(95.0);
    if !stiffness.is_finite() || !(0.0..=100.0).contains(&stiffness) { return Err(EngineError::Param("stiffness must be 0–100".into())); }
    let name = opt_str(p, "name")?.unwrap_or("");
    if name.len() > MAX_NAME { return Err(EngineError::Param("name is too long".into())); }
    let (lid, source) = find_bone(s, first)?;
    unlocked(s, lid)?;
    if !source.t_pose { return Err(EngineError::State("enable T-pose to capture the angle between bones".into())); }
    if source.angle_link_between(first, second).is_some() { return Err(EngineError::State("an angle spring already connects those bones".into())); }
    let (joint, first, second, rest_angle) = source.angle_link_geometry(first, second).ok_or_else(|| EngineError::Param("select two LayerRig bones attached to the same joint".into()))?;
    let mut arm = (*source).clone();
    let id = s.doc.alloc_id();
    arm.angle_links.push(AngleLink { id, name: name.to_string(), enabled: true, joint, first, second, rest_angle, stiffness: stiffness / 100.0 });
    arm.sanitize();
    if !arm.angle_links.iter().any(|link| link.id == id) { return Err(EngineError::State("the new angle spring conflicts with an existing constraint".into())); }
    store_bone_data(s,lid,arm)?;
    Ok(json!({"id":id,"layer":lid.0,"joint":joint.0,"first":first.0,"second":second.0,"rest_angle":rest_angle.to_degrees(),"stiffness":stiffness,"enabled":true}))
}

fn angle_link_target(s: &Session, p: &Value) -> Result<(LayerId, Armature, u64)> {
    let id = opt_u64(p, "id")?.filter(|id| *id > 0).ok_or_else(|| EngineError::Param("angle spring id is required".into()))?;
    let layer = s.timeline().layers.iter().find(|l| l.kind == LayerKind::Armature && l.bone_data_at(s.frame).is_some_and(|arm| arm.angle_links.iter().any(|link| link.id == id))).ok_or_else(|| EngineError::State("angle spring not found".into()))?;
    Ok((layer.id, layer.bone_data_at(s.frame).unwrap().clone(), id))
}

fn angle_link_set(s: &mut Session, p: &Value) -> Result<Value> {
    let (lid, mut arm, id) = angle_link_target(s, p)?;
    unlocked(s, lid)?;
    let enabled = opt_bool(p, "enabled")?;
    let stiffness = opt_f32(p, "stiffness")?;
    if p.get("rest_angle").is_some() { return Err(EngineError::Param("rest_angle is computed from T-pose; move the rest joints to change it".into())); }
    let name = opt_str(p, "name")?;
    if enabled.is_none() && stiffness.is_none() && name.is_none() { return Err(EngineError::Param("provide a property to change".into())); }
    if stiffness.is_some_and(|v| !v.is_finite() || !(0.0..=100.0).contains(&v)) { return Err(EngineError::Param("stiffness must be 0–100".into())); }
    if name.is_some_and(|v| v.len() > MAX_NAME) { return Err(EngineError::Param("name is too long".into())); }
    let link = arm.angle_links.iter_mut().find(|link| link.id == id).ok_or_else(|| EngineError::State("angle spring no longer exists".into()))?;
    if let Some(v) = enabled { link.enabled = v; }
    if let Some(v) = stiffness { link.stiffness = v / 100.0; }
    if let Some(v) = name { link.name = v.to_string(); }
    let snapshot = (link.enabled, link.stiffness, link.rest_angle);
    let name = link.name.clone();
    store_bone_data(s,lid,arm)?;
    Ok(json!({"id":id,"layer":lid.0,"enabled":snapshot.0,"stiffness":snapshot.1 * 100.0,"rest_angle":snapshot.2.to_degrees(),"name":name}))
}

fn angle_link_remove(s: &mut Session, p: &Value) -> Result<Value> {
    let (lid, mut arm, id) = angle_link_target(s, p)?;
    unlocked(s, lid)?;
    arm.angle_links.retain(|link| link.id != id);
    store_bone_data(s,lid,arm)?;
    Ok(json!({"id":id,"layer":lid.0,"removed":true}))
}

fn set_spring(s: &mut Session, p: &Value) -> Result<Value> {
    let id = bone_param(p)?;
    let (strength, damping) = (opt_f32(p, "strength")?, opt_f32(p, "damping")?);
    if strength.is_none() && damping.is_none() {
        return Err(EngineError::Param("give 'strength' or 'damping' (0–100)".into()));
    }
    for (k, v) in [("strength", strength), ("damping", damping)] {
        if v.is_some_and(|v| !(0.0..=100.0).contains(&v)) {
            return Err(EngineError::Param(format!("param '{k}' must be between 0 and 100")));
        }
    }
    let (lid, arm) = find_bone(s, id)?;
    unlocked(s, lid)?;
    let mut arm = (*arm).clone();
    let springs = !arm.springs_off;
    let b = arm.bone_mut(id).ok_or_else(|| EngineError::State("no such bone".into()))?;
    let cur = b.spring.unwrap_or(Spring { strength: 0.0, damping: 0.0 });
    let next = Spring { strength: strength.map_or(cur.strength, |v| v / 100.0), damping: damping.map_or(cur.damping, |v| v / 100.0) };
    // Nothing set is no spring: the file says nothing.
    b.spring = (next.strength > 0.0 || next.damping > 0.0).then_some(next);
    store_bone_data(s,lid,arm)?;
    Ok(json!({"bone": id.0, "strength": next.strength * 100.0, "damping": next.damping * 100.0, "springs": springs}))
}

fn set_display_opacity(s: &mut Session, p: &Value) -> Result<Value> {
    let opacity = opt_f32(p, "opacity")?.ok_or_else(|| EngineError::Param("opacity (0-100) is required".into()))?;
    if !opacity.is_finite() || !(0.0..=100.0).contains(&opacity) { return Err(EngineError::Param("opacity must be between 0 and 100".into())); }
    let id = opt_u64(p, "layer")?.map(LayerId).unwrap_or(s.layer);
    unlocked(s, id)?;
    let frame=s.frame;
    let layer = s.layer_mut(Some(id))?;
    if layer.kind != LayerKind::Armature { return Err(EngineError::State("display opacity requires a Bones layer".into())); }
    let mut arm = layer.bone_data_at(frame).cloned().ok_or_else(|| EngineError::State("no skeleton on layer".into()))?;
    arm.display_opacity = opacity / 100.0;
    if !layer.set_bone_data_at(frame,arm) {return Err(EngineError::State("the armature has no keyframe at the playhead".into()));}
    Ok(json!({"layer":id.0,"opacity":opacity}))
}

fn set_display_width(s: &mut Session, p: &Value) -> Result<Value> {
    let width = opt_f32(p, "width")?.ok_or_else(|| EngineError::Param("width (50-300) is required".into()))?;
    if !width.is_finite() || !(50.0..=300.0).contains(&width) { return Err(EngineError::Param("width must be between 50 and 300".into())); }
    let id = opt_u64(p, "layer")?.map(LayerId).unwrap_or(s.layer);
    unlocked(s, id)?;
    let frame=s.frame;
    let layer = s.layer_mut(Some(id))?;
    if layer.kind != LayerKind::Armature { return Err(EngineError::State("display width requires a Bones layer".into())); }
    let mut arm = layer.bone_data_at(frame).cloned().ok_or_else(|| EngineError::State("no skeleton on layer".into()))?;
    arm.display_width = width / 100.0;
    if !layer.set_bone_data_at(frame,arm) {return Err(EngineError::State("the armature has no keyframe at the playhead".into()));}
    Ok(json!({"layer":id.0,"width":width}))
}

fn enable_springs(s: &mut Session, p: &Value) -> Result<Value> {
    let enabled = opt_bool(p, "enabled")?.ok_or_else(|| EngineError::Param("param 'enabled' (true or false) is required".into()))?;
    let lid = match (opt_u64(p, "bone")?.map(BoneId), opt_u64(p, "layer")?) {
        (Some(b), _) => find_bone(s, b)?.0,
        (None, Some(l)) => LayerId(l),
        (None, None) => s.layer,
    };
    unlocked(s, lid)?;
    let frame=s.frame;
    let l = s.layer_mut(Some(lid))?;
    let mut arm = l.bone_data_at(frame).cloned().filter(|_| l.kind == LayerKind::Armature).ok_or_else(|| EngineError::State("that is not an armature layer".into()))?;
    arm.springs_off = !enabled;
    if !l.set_bone_data_at(frame,arm) {return Err(EngineError::State("the armature has no keyframe at the playhead".into()));}
    Ok(json!({"layer": lid.0, "springs": enabled}))
}

fn pin(s: &mut Session, p: &Value) -> Result<Value> {
    let pinned = opt_bool(p, "pinned")?.ok_or_else(|| EngineError::Param("param 'pinned' (true or false) is required".into()))?;
    let explicit_joint = opt_u64(p, "joint")?.map(ElementId);
    let explicit_bone = opt_u64(p, "bone")?.map(BoneId);
    if explicit_joint.is_some() && explicit_bone.is_some() {
        return Err(EngineError::Param("specify joint or bone, not both".into()));
    }
    let (lid, arm, joint) = if let Some(joint) = explicit_joint {
        let requested_layer = opt_u64(p, "layer")?.map(LayerId);
        let layer = s.timeline().layers.iter().find(|l| {
            requested_layer.is_none_or(|id| id == l.id) && l.bone_data_at(s.frame).is_some_and(|a| a.contains(joint))
        }).ok_or_else(|| EngineError::State("joint does not exist on the requested armature layer".into()))?;
        (layer.id, layer.bone_data_at(s.frame).cloned().ok_or_else(|| EngineError::State("missing armature".into()))?, joint)
    } else {
        let id = explicit_bone.ok_or_else(|| EngineError::Param("joint or bone is required".into()))?;
        let (lid, arm) = find_bone(s, id)?;
        let joint = arm.bone(id).ok_or_else(|| EngineError::State("no such bone".into()))?.child;
        (lid, (*arm).clone(), joint)
    };
    unlocked(s, lid)?;
    let mut arm = arm;
    arm.set_joint_pin(joint, pinned);
    store_bone_data(s,lid,arm)?;
    Ok(json!({"bone": explicit_bone.map(|id| id.0), "joint": joint.0, "layer": lid.0, "pinned": pinned}))
}

/// Soft joint target. Unlike Pin, this allows some movement under keyed poses.
fn sticky(s: &mut Session, p: &Value) -> Result<Value> {
    let enabled = opt_bool(p, "enabled")?.ok_or_else(|| EngineError::Param("enabled (true or false) is required".into()))?;
    let strength = opt_f32(p, "strength")?.unwrap_or(90.0);
    if !strength.is_finite() || !(1.0..=99.0).contains(&strength) {
        return Err(EngineError::Param("sticky strength must be between 1 and 99 percent".into()));
    }
    let (lid, found, joint, _) = find_joint_target(s, p)?;
    unlocked(s, lid)?;
    if !found.is_layer_rig() { return Err(EngineError::State("Sticky requires a LayerRig joint".into())); }
    let mut arm = (*found).clone();
    arm.set_joint_sticky(joint, if enabled { Some(strength / 100.0) } else { None });
    store_bone_data(s,lid,arm)?;
    Ok(json!({"joint":joint.0,"layer":lid.0,"sticky":enabled,"strength":if enabled { strength } else { 0.0 }}))
}

/// Layer-wide method/parameters: available to scripts and the Layer Properties window.
fn skinning(s: &mut Session, p: &Value) -> Result<Value> {
    let id = opt_u64(p, "layer")?.map(LayerId).unwrap_or(s.layer);
    unlocked(s, id)?;
    let mut arm = s.timeline().layer(id).and_then(|l| l.bone_data_at(s.frame).cloned())
        .ok_or_else(|| EngineError::State("skinning settings require an armature layer".into()))?;
    if !arm.is_layer_rig() { return Err(EngineError::State("skinning settings require a layer-wide skeleton".into())); }
    if let Some(method) = p.get("method") {
        arm.skinning_method = match method.as_str() {
            Some("geodesic") => SkinningMethod::Geodesic,
            Some("harmonic") => SkinningMethod::Harmonic,
            _ => return Err(EngineError::Param("method must be geodesic or harmonic".into())),
        };
    }
    if let Some(iterations) = opt_u32(p, "iterations")? {
        if !(8..=256).contains(&iterations) { return Err(EngineError::Param("iterations must be 8–256".into())); }
        arm.harmonic_iterations = iterations as u16;
    }
    if let Some(width) = opt_f32(p, "open_width")? {
        if !width.is_finite() || !(1.0..=512.0).contains(&width) { return Err(EngineError::Param("open_width must be 1–512 px".into())); }
        arm.harmonic_open_width = width;
    }
    let result = json!({"layer": id.0, "method": if arm.skinning_method == SkinningMethod::Harmonic { "harmonic" } else { "geodesic" }, "iterations":arm.harmonic_iterations,"open_width":arm.harmonic_open_width});
    store_bone_data(s,id,arm)?;
    Ok(result)
}

fn ik_solver(s: &mut Session, p: &Value) -> Result<Value> {
    let id = opt_u64(p, "layer")?.map(LayerId).unwrap_or(s.layer);
    unlocked(s, id)?;
    let mode = match p.get("solver") {
        None => None,
        Some(v) if v.as_str() == Some("classic") => Some(false),
        Some(v) if v.as_str() == Some("stable") => Some(true),
        _ => return Err(EngineError::Param("solver must be classic or stable".into())),
    };
    let angle = opt_f32(p, "crossing_deg")?;
    if angle.is_some_and(|v| !(0.0..=30.0).contains(&v)) {
        return Err(EngineError::Param("crossing_deg must be between 0 and 30".into()));
    }
    let l = s.layer_mut(Some(id))?;
    if l.kind != LayerKind::Armature || !l.is_layer_rig() {
        return Err(EngineError::State("IK solver requires a LayerRig Bones layer".into()));
    }
    if let Some(v) = mode { l.stable_ik = v; }
    if let Some(v) = angle { l.ik_crossing_deg = v; }
    Ok(json!({"layer":id.0,"solver":if l.stable_ik {"stable"} else {"classic"},"crossing_deg":l.ik_crossing_deg}))
}

/// Switch the actual armature sublayer between rest and animated playback.
fn t_pose(s: &mut Session, p: &Value) -> Result<Value> {
    let enabled = opt_bool(p, "enabled")?.ok_or_else(|| EngineError::Param("enabled is required".into()))?;
    let id = opt_u64(p, "layer")?.map(LayerId).unwrap_or(s.layer);
    // Rest/animated display is independent of layer editing locks.
    let frame=s.frame;
    let layer = s.layer_mut(Some(id))?;
    if layer.kind != LayerKind::Armature { return Err(EngineError::State("T-pose is available only on an armature layer".into())); }
    let mut arm = layer.bone_data_at(frame).cloned().ok_or_else(|| EngineError::State("there is no armature".into()))?;
    if !arm.is_layer_rig() { return Err(EngineError::State("T-pose requires a child layer skeleton".into())); }
    arm.t_pose = enabled;
    if enabled { arm.refresh_angle_link_rest(); }
    if !layer.set_bone_data_at(frame,arm) {return Err(EngineError::State("the armature has no keyframe at the playhead".into()));}
    Ok(json!({"layer":id.0,"t_pose":enabled}))
}

/// Rotate all outgoing rays of one topological joint without clobbering their
/// individual bone bends. The animation channel lives on the carrier bone in
/// the existing Pose/keyframe model (no duplicate joint node or proxy shape).
fn rotate_joint(s: &mut Session, p: &Value) -> Result<Value> {
    let (lid, source, joint, _) = find_joint_target(s, p)?;
    unlocked(s, lid)?;
    if !source.is_layer_rig() { return Err(EngineError::State("joint rotation requires LayerRig".into())); }
    let absolute = opt_f32(p, "angle")?;
    let relative = opt_f32(p, "rotate_by")?;
    if absolute.is_none() && relative.is_none() { return Err(EngineError::Param("provide angle or rotate_by".into())); }
    if [absolute, relative].into_iter().flatten().any(|v| !v.is_finite()) {
        return Err(EngineError::Param("joint rotation must be finite".into()));
    }
    if source.t_pose {
        let mut rig = (*source).clone();
        let current = rig.joint_style(joint).map_or(0.0, |style| style.rest_rotation);
        let next = absolute.map_or(current, f32::to_radians) + relative.unwrap_or(0.0).to_radians();
        if !rig.rotate_rest_joint(joint, next - current) { return Err(EngineError::State("the rest joint could not be rotated".into())); }
        store_bone_data(s,lid,rig)?;
        return Ok(json!({"layer":lid.0,"joint":joint.0,"angle":next.to_degrees(),"rest":true,"rebound":true}));
    }
    let frame = opt_u32(p, "frame")?.unwrap_or(s.frame);
    edit_pose(s, lid, frame, |arm, key| {
        let current = key.pose.joint_rotation(arm, joint);
        let next = absolute.map_or(current, f32::to_radians) + relative.unwrap_or(0.0).to_radians();
        if !key.pose.set_joint_rotation(arm, joint, next) { return Err(EngineError::State("joint rotation has no carrier bone".into())); }
        Ok(json!({"layer":lid.0,"joint":joint.0,"frame":frame,"angle":next.to_degrees(),"rest":false}))
    })
}

/// Move an existing shared virtual joint. Its node ID connects all incoming and
/// outgoing bones, so all siblings are edited together, never pulled apart.
/// The bind is procedural against the authored rest geometry and is evaluated
/// afresh after every rest edit; pose keyframes remain unchanged.
fn topology_target(s: &Session, p: &Value) -> Result<(LayerId, Armature, Bone)> {
    let id = bone_param(p)?;
    let (lid, arm) = find_bone(s, id)?;
    unlocked(s, lid)?;
    if !arm.is_layer_rig() || !arm.t_pose || !s.timeline().layer(lid).is_some_and(|l| l.keyframe_starting_at(s.frame).is_some()) {
        return Err(EngineError::State("Select an exact LayerRig key in T-pose".into()));
    }
    let bone = arm.bone(id).ok_or_else(|| EngineError::State("bone not found".into()))?.clone();
    Ok((lid, (*arm).clone(), bone))
}

fn rotate_rest_branch(s: &mut Session, p: &Value) -> Result<Value> {
    let (lid, mut arm, root) = topology_target(s, p)?;
    let by = opt_f32(p, "rotate_by")?.ok_or_else(|| EngineError::Param("rotate_by is required".into()))?.to_radians();
    if !by.is_finite() { return Err(EngineError::Param("rotation must be finite".into())); }
    let rotation = Affine::translate(root.head.x, root.head.y).mul(&Affine::rotate(by)).mul(&Affine::translate(-root.head.x, -root.head.y));
    let branch: std::collections::HashSet<_> = arm.subtree(root.id).into_iter().collect();
    let joints: std::collections::HashSet<_> = arm.bones.iter().filter(|b| branch.contains(&b.id)).map(|b| b.child).collect();
    for b in arm.bones.iter_mut().filter(|b| branch.contains(&b.id)) {
        if b.id != root.id { b.head = rotation.apply(b.head); }
        b.tail = rotation.apply(b.tail);
        if [b.head, b.tail].iter().any(|v| !v.is_finite() || v.x.abs() > MAX_COORD || v.y.abs() > MAX_COORD) { return Err(EngineError::Param("rotated joint exceeds coordinate range".into())); }
    }
    let frame = s.frame;
    let host = s.timeline().layer(lid).and_then(|l| l.parent).unwrap_or(lid);
    let host_space = s.timeline().rig_space(host, frame, s.doc.stage.fps);
    let inverse = host_space.inverse().ok_or_else(|| EngineError::State("singular rig transform".into()))?;
    let world_rotation = host_space.mul(&rotation).mul(&inverse);
    let mut effectors = Vec::new();
    for binding in arm.joint_effectors.iter().filter(|e| joints.contains(&e.joint)) {
        let found = find_instance(s, binding.clip).ok_or_else(|| EngineError::State("branch effector missing at current frame".into()))?;
        unlocked(s, found.layer)?;
        if s.timeline().layer(found.layer).and_then(|l| l.keyframe_starting_at(frame)).is_none() { return Err(EngineError::State("Select an existing effector keyframe before rotating the branch".into())); }
        if effectors.iter().any(|(_, clip, _)| *clip == binding.clip) { continue; }
        let mut target = s.layer_space(found.layer).mul(&found.el.transform);
        let point = world_rotation.apply(target.translation());
        target.m[4] = point.x; target.m[5] = point.y;
        if !target.is_finite() { return Err(EngineError::State("invalid effector transform".into())); }
        effectors.push((found.layer, binding.clip, target));
    }
    arm.refresh_angle_link_rest();
    store_bone_data(s, lid, arm)?;
    let active = s.layer;
    let result = (|| {
        for (layer, clip, target) in effectors {
            s.layer = layer;
            let key = s.editable_keyframe()?;
            let el = key.elements.iter_mut().find(|e| e.id == clip).ok_or_else(|| EngineError::State("effector missing from key".into()))?;
            Arc::make_mut(el).transform = target;
            s.settle_rig();
            if let Some(edit) = s.motion_edit.take() { crate::cmds_motion::finish_edit(s, edit); }
        }
        Ok(json!({"bone":root.id.0,"rest":true,"rebound":true}))
    })();
    s.layer = active;
    result
}

fn split_bone(s: &mut Session, p: &Value) -> Result<Value> {
    let (lid, mut arm, original) = topology_target(s, p)?;
    if arm.bones.len() >= MAX_BONES || original.head.distance(original.tail) < 0.002 {
        return Err(EngineError::State("Cannot split this bone".into()));
    }
    let joint = ElementId(s.doc.alloc_id());
    let id = BoneId(s.doc.alloc_id());
    let mid = (original.head + original.tail) * 0.5;
    let fallback = s.timeline().layer(lid).unwrap().color;
    let a = arm.joint_color(original.parent).unwrap_or(fallback);
    let b = arm.joint_color(original.child).unwrap_or(fallback);
    let style = arm.joint_style_mut(joint);
    style.name = format!("Joint_{}", joint.0);
    style.color = Some(Rgba::new((a.r+b.r)*0.5,(a.g+b.g)*0.5,(a.b+b.b)*0.5,(a.a+b.a)*0.5));
    let radius = (original.attraction_head + original.attraction_tail)*0.5;
    let inner = (original.head_inner()+original.tail_inner())*0.5;
    let index = arm.bones.iter().position(|b| b.id == original.id).unwrap();
    let first = &mut arm.bones[index];
    first.child = joint; first.tail = mid; first.attraction_tail = radius; first.attraction_tail_inner = Some(inner);
    let mut second = Bone::new(id, joint, original.child, mid, original.tail, Affine::IDENTITY);
    second.layer_joint = true;
    second.name = format!("{}_{}", original.name, id.0);
    second.attraction_head = radius; second.attraction_head_inner = Some(inner);
    second.attraction_tail = original.attraction_tail; second.attraction_tail_inner = original.attraction_tail_inner;
    second.color = original.color;
    second.bind_regions = original.bind_regions;
    arm.bones.insert(index+1, second);
    for link in &mut arm.angle_links {
        if link.joint == original.child {
            if link.first == original.id { link.first = id; }
            if link.second == original.id { link.second = id; }
        }
    }
    arm.refresh_angle_link_rest();
    store_bone_data(s,lid,arm)?;
    Ok(json!({"bone":id.0,"joint":joint.0}))
}

fn mirror_name(name: &str, id: u64) -> String {
    for (a,b) in [('R','L'),('r','l'),('L','R'),('l','r')] {
        if let Some(rest) = name.strip_prefix(a) { return format!("{b}{rest}"); }
    }
    format!("{name}_{id}")
}

fn mirror_bone(s: &mut Session, p: &Value) -> Result<Value> {
    let (lid, mut arm, root) = topology_target(s,p)?;
    let point = opt_point(p,"point")?.ok_or_else(|| EngineError::Param("axis point required".into()))?;
    let d = point-root.head;
    let norm = d.dot(d);
    if norm < 0.000001 || !norm.is_finite() { return Err(EngineError::Param("Choose a distinct axis point".into())); }
    let reflect = |v: Vec2| { let q = v-root.head; root.head + d*(2.0*q.dot(d)/norm)-q };
    let mut nodes = std::collections::HashMap::from([(root.parent,root.parent)]);
    let mut ids = std::collections::HashMap::new();
    let mut branch = Vec::new();
    let mut reached = std::collections::HashSet::new();
    for b in &arm.bones {
        if b.id == root.id || reached.contains(&b.parent) { reached.insert(b.child); branch.push(b.clone()); }
    }
    if arm.bones.len()+branch.len()>MAX_BONES { return Err(EngineError::State("Bone limit exceeded".into())); }
    let flip = |l: Limits| Limits { min:-l.max,max:-l.min };
    let m00 = 2.0*d.x*d.x/norm-1.0; let m01 = 2.0*d.x*d.y/norm; let m11 = 2.0*d.y*d.y/norm-1.0;
    let offset = reflect(Vec2::new(0.0,0.0));
    let matrix = craft_nurbs::geom::Affine::new([m00 as f64,m01 as f64,m01 as f64,m11 as f64,offset.x as f64,offset.y as f64]);
    for mut b in branch {
        let old = b.id; let child = b.child;
        b.id = BoneId(s.doc.alloc_id()); b.child = ElementId(s.doc.alloc_id());
        b.parent = nodes[&b.parent]; nodes.insert(child,b.child); ids.insert(old,b.id);
        b.name = mirror_name(&b.name,b.id.0);
        b.head = reflect(b.head); b.tail = reflect(b.tail);
        if !b.head.is_finite() || !b.tail.is_finite() || [b.head.x,b.head.y,b.tail.x,b.tail.y].iter().any(|v| v.abs()>MAX_COORD) { return Err(EngineError::Param("Mirrored joint exceeds coordinate range".into())); }
        b.limits = b.limits.map(flip); b.rest_rotation = -b.rest_rotation;
        for region in &mut b.bind_regions { for contour in &mut region.contours {
            let mut file: craft_nurbs::CurveFile = serde_json::from_value(contour.clone()).map_err(|e| EngineError::Param(e.to_string()))?;
            for curve in &mut file.curves { curve.curve.xf = matrix * curve.curve.xf; }
            *contour = serde_json::to_value(file).map_err(|e| EngineError::Param(e.to_string()))?;
        }}
        if let Some(mut style) = arm.joint_style(child).cloned() {
            style.joint = b.child; style.name = mirror_name(&style.name,b.child.0); style.rest_rotation = -style.rest_rotation; style.pushup.normal = style.pushup.normal.map(flip);
            arm.joint_styles.push(style);
        }
        if arm.pinned_joints.contains(&child) { arm.pinned_joints.push(b.child); }
        if let Some(mut sticky) = arm.sticky_joints.iter().find(|j| j.joint == child).copied() { sticky.joint=b.child; arm.sticky_joints.push(sticky); }
        arm.bones.push(b);
    }
    for mut link in arm.angle_links.clone() {
        if let (Some(&first),Some(&second),Some(&joint)) = (ids.get(&link.first),ids.get(&link.second),nodes.get(&link.joint)) {
            link.id=s.doc.alloc_id(); link.name=mirror_name(&link.name,link.id); link.first=first; link.second=second; link.joint=joint; arm.angle_links.push(link);
        }
    }
    arm.refresh_angle_link_rest();
    store_bone_data(s,lid,arm)?;
    Ok(json!({"bone":ids[&root.id].0}))
}

fn set_joint_rest(s: &mut Session, p: &Value) -> Result<Value> {
    let bone_id = bone_param(p)?;
    let end = opt_bool(p, "end")?.unwrap_or(true);
    let target = opt_point(p, "point")?.ok_or_else(|| EngineError::Param("point [x,y] is required".into()))?;
    let (lid, arm) = find_bone(s, bone_id)?;
    unlocked(s, lid)?;
    if !arm.is_layer_rig() || !arm.t_pose { return Err(EngineError::State("Rest joints can be edited only in T-pose on a skeleton sublayer".into())); }
    let subtree = opt_bool(p, "subtree")?.unwrap_or(false);
    let bone = arm.bone(bone_id).ok_or_else(|| EngineError::State("bone not found".into()))?;
    let (node, origin) = if end { (bone.child, bone.tail) } else { (bone.parent, bone.head) };
    let delta = target - origin;
    let mut reached = std::collections::HashSet::from([node]);
    if subtree {
        // Use the shared node IDs, not bone indices or proximity. This also
        // includes every outgoing branch of a root or a fork.
        loop {
            let mut added = false;
            for bone in &arm.bones {
                if bone.layer_joint && reached.contains(&bone.parent) {
                    added |= reached.insert(bone.child);
                }
            }
            if !added { break; }
        }
    }
    let mut arm = (*arm).clone();
    let moved = |id, point: Vec2| -> Result<Vec2> {
        let point = if id == node { target } else if reached.contains(&id) { point + delta } else { return Ok(point); };
        if !point.is_finite() || point.x.abs() > MAX_COORD || point.y.abs() > MAX_COORD {
            return Err(EngineError::Param("translated rest joint exceeds the supported coordinate range".into()));
        }
        Ok(point)
    };
    for bone in &mut arm.bones {
        bone.head = moved(bone.parent, bone.head)?;
        bone.tail = moved(bone.child, bone.tail)?;
    }
    arm.refresh_angle_link_rest();
    store_bone_data(s,lid,arm)?;
    Ok(json!({"bone":bone_id.0,"joint":node.0,"point":[target.x,target.y],"subtree":subtree,"rebound":true}))
}

fn set_color(s: &mut Session, p: &Value) -> Result<Value> {
    let color = if p.get("color") == Some(&Value::Null) { None } else {
        Some(opt_color(p, "color")?.ok_or_else(|| EngineError::Param("color must be #rrggbb or null".into()))?.sanitized())
    };
    let (lid, found, joint, bone) = find_joint_target(s, p)?;
    unlocked(s, lid)?;
    let mut arm = (*found).clone();
    if arm.is_layer_rig() {
        arm.joint_style_mut(joint).color = color;
    } else {
        let id = bone.ok_or_else(|| EngineError::Param("legacy colour requires a bone ID".into()))?;
        arm.bone_mut(id).ok_or_else(|| EngineError::State("bone not found".into()))?.color = color;
    }
    store_bone_data(s,lid,arm)?;
    Ok(json!({"joint":joint.0,"bone":bone.map(|b| b.0),"color":color.map(Rgba::to_hex)}))
}

fn bind_region_snapshot(s: &Session, native: u64) -> Result<Value> {
    let obj = s.doc.native_object(native).ok_or_else(|| EngineError::Param("missing NURBS source".into()))?;
    match obj.owner {
        NativeOwner::Layer(id) => {
            let layer = s.timeline().layer(id).ok_or_else(|| EngineError::State("source is outside the current timeline".into()))?;
            if !layer.visible || (obj.keyed && !layer.keyframe_at(s.frame).is_some_and(|k| k.native_ids.contains(&native))) {
                return Err(EngineError::State("source is not visible in the current key".into()));
            }
        }
        NativeOwner::Symbol(id) if s.editing_symbol() == Some(id) => {},
        _ => return Err(EngineError::State("source is outside the current timeline".into())),
    }
    let (shown, mut file) = obj.sampled(s.frame as f32 + 1.0, None).map_err(EngineError::Param)?;
    if !shown.visible || shown.representation != anicraft_doc::NativeRepresentation::ColoredNurbs || !shown.components.is_empty() || file.curves.len() != 1 || !file.debris.is_empty() || !file.curves[0].curve.path.is_periodic() || !file.curves[0].curve.path.pastes().is_empty() {
        return Err(EngineError::Param("select two ordinary single closed NURBS without attachments".into()));
    }
    let curve = &mut file.curves[0].curve;
    curve.xf = craft_nurbs::geom::Affine::new(shown.transform.m.map(f64::from)) * curve.xf;
    file.validate().map_err(|e| EngineError::Param(e.to_string()))?;
    serde_json::to_value(&file).map_err(|e| EngineError::Param(e.to_string()))
}

// Metadata only: do not rebake artwork or change the current pose.
fn store_bind_region_data(s: &mut Session, layer: LayerId, data: Armature) -> Result<()> {
    let frame = s.frame;
    if !s.layer_mut(Some(layer))?.set_bone_data_at(frame, data) {
        return Err(EngineError::State("missing armature keyframe".into()));
    }
    Ok(())
}

fn bind_region_add(s: &mut Session, p: &Value) -> Result<Value> {
    let id = bone_param(p)?;
    let ids = opt_u64_list(p, "natives")?.unwrap_or_default();
    let [first, second] = ids.as_slice() else { return Err(EngineError::Param("select exactly two NURBS".into())); };
    if first == second { return Err(EngineError::Param("select two distinct NURBS".into())); }
    let (lid, found) = find_bone(s, id)?;
    unlocked(s, lid)?;
    let contours = [bind_region_snapshot(s, *first)?, bind_region_snapshot(s, *second)?];
    let mut arm = (*found).clone();
    let bone = arm.bone_mut(id).ok_or_else(|| EngineError::State("bone not found".into()))?;
    let index = bone.bind_regions.len();
    bone.bind_regions.push(armature::BindRegion { contours, active: true, value: 1.0, mode: armature::BindRegionMode::Add });
    store_bind_region_data(s, lid, arm)?;
    Ok(json!({"bone":id.0,"index":index}))
}

fn bind_region_edit(s: &mut Session, p: &Value, remove: bool) -> Result<Value> {
    use armature::BindRegionMode;
    let id = bone_param(p)?;
    let index = opt_u32(p, "index")?.ok_or_else(|| EngineError::Param("region index required".into()))? as usize;
    let (lid, found) = find_bone(s, id)?;
    unlocked(s, lid)?;
    let mut arm = (*found).clone();
    let bone = arm.bone_mut(id).ok_or_else(|| EngineError::State("bone not found".into()))?;
    let region = bone.bind_regions.get_mut(index).ok_or_else(|| EngineError::Param("region index out of range".into()))?;
    if remove { bone.bind_regions.remove(index); } else {
        if let Some(active) = opt_bool(p, "active")? { region.active = active; }
        if let Some(value) = opt_f32(p, "value")? { region.value = value; }
        if let Some(mode) = opt_str(p, "mode")? {
            region.mode = match mode { "add" => BindRegionMode::Add, "mult" => BindRegionMode::Mult, "replace" => BindRegionMode::Replace, _ => return Err(EngineError::Param("mode must be add, mult or replace".into())) };
        }
    }
    store_bind_region_data(s, lid, arm)?;
    Ok(json!({"bone":id.0,"index":index}))
}
fn bind_region_set(s: &mut Session, p: &Value) -> Result<Value> { bind_region_edit(s, p, false) }
fn bind_region_remove(s: &mut Session, p: &Value) -> Result<Value> { bind_region_edit(s, p, true) }

fn set_attraction(s: &mut Session, p: &Value) -> Result<Value> {
    let id = bone_param(p)?;
    let head = opt_f32(p, "head")?;
    let tail = opt_f32(p, "tail")?;
    let head_inner = opt_f32(p, "head_inner")?;
    let tail_inner = opt_f32(p, "tail_inner")?;
    if [head, tail, head_inner, tail_inner].iter().all(Option::is_none) { return Err(EngineError::Param("attraction radius is required".into())); }
    for radius in [head, tail, head_inner, tail_inner].into_iter().flatten() {
        if !(1.0..=MAX_PUSHUP_RADIUS).contains(&radius) { return Err(EngineError::Param("attraction radius must be 1–10,000 px".into())); }
    }
    let (lid, found) = find_bone(s, id)?;
    unlocked(s, lid)?;
    if !found.is_layer_rig() || !found.t_pose { return Err(EngineError::State("Attraction areas are editable only in LayerRig T-pose".into())); }
    let mut arm = (*found).clone();
    let b = arm.bone_mut(id).ok_or_else(|| EngineError::State("bone not found".into()))?;
    if let Some(value) = head { b.attraction_head = value; }
    if let Some(value) = tail { b.attraction_tail = value; }
    if let Some(value) = head_inner { b.attraction_head_inner = Some(value); }
    if let Some(value) = tail_inner { b.attraction_tail_inner = Some(value); }
    b.attraction_head_inner = b.attraction_head_inner.map(|value| value.min(b.attraction_head));
    b.attraction_tail_inner = b.attraction_tail_inner.map(|value| value.min(b.attraction_tail));
    let result = json!({"bone":id.0,"head":b.attraction_head,"tail":b.attraction_tail,"head_inner":b.head_inner(),"tail_inner":b.tail_inner(),"rebound":true});
    store_bone_data(s,lid,arm)?;
    Ok(result)
}

/// Runs `edit` on the keyframe of armature layer `lid` that a pose at `frame` changes (keying
/// the frame inside a pose tween, extending the layer past its end), then places the
/// keyframe's instances by its pose.
fn edit_pose<T>(s: &mut Session, lid: LayerId, frame: u32, edit: impl FnOnce(&Armature, &mut Keyframe) -> Result<T>) -> Result<T> {
    if frame > MAX_FRAME {
        return Err(EngineError::Param(format!("param 'frame' must be at most {MAX_FRAME}")));
    }
    let arm = s.timeline().layer(lid).and_then(|l| l.bone_data_at(frame.min(l.end_frame().saturating_sub(1))).cloned()).ok_or_else(|| EngineError::State("that is not an armature layer".into()))?;
    if arm.t_pose { return Err(EngineError::State("Switch off T-pose to edit animation keys; rest joints can be edited in T-pose".into())); }
    // Past the end a pose carries on from the last one (not a blank keyframe).
    {
        let l = s.layer_mut(Some(lid))?;
        if l.keyframe_at(frame).is_none() && frame >= l.end_frame() && !l.locked {
            insert_keyframe_at(l, frame, true)?;
        }
    }
    let (layer, at) = (s.layer, s.frame);
    s.layer = lid;
    s.frame = frame;
    let out = (|| {
        let kf = s.editable_keyframe_in(KeyEdit::Pose)?;
        let v = edit(&arm, kf)?;
        kf.pose = kf.pose.allowed(&arm);
        if !arm.is_layer_rig() { armature::apply(&arm, &mut kf.elements, &kf.pose); }
        Ok(v)
    })();
    s.layer = layer;
    s.frame = at;
    out
}

/// Reset an existing authored key, not a sampled/interpolated pose. For modern
/// rigs joint rotation, root translation and Pushup belong to the joint rather
/// than its incident bone's bend. Keep all other channels and keys intact.
fn reset_pose(s: &mut Session, p: &Value) -> Result<Value> {
    let lid = LayerId(opt_u64(p, "layer")?.ok_or_else(|| EngineError::Param("layer is required".into()))?);
    let frame = s.frame;
    unlocked(s, lid)?;
    let layer = s.timeline().layer(lid).ok_or_else(|| EngineError::State("layer not found".into()))?;
    if layer.keyframe_starting_at(frame).is_none() {
        return Err(EngineError::State("Select an existing keyframe before resetting to T-pose".into()));
    }
    let stable = layer.stable_ik;
    let joint = opt_u64(p, "joint")?.map(ElementId);
    let clip = opt_u64(p, "clip")?.map(ElementId);
    let ids = opt_u64_list(p, "bones")?;
    if joint.is_some() as usize + clip.is_some() as usize + ids.is_some() as usize != 1 {
        return Err(EngineError::Param("provide exactly one of bones, joint or clip".into()));
    }
    if let Some(clip) = clip { return reset_effector(s, lid, clip); }
    let arm = layer.bone_data_at(s.frame).cloned().ok_or_else(|| EngineError::State("select a skeleton layer".into()))?;
    if arm.t_pose { return Err(EngineError::State("Switch off T-pose before resetting an animation key".into())); }
    if opt_bool(p, "subtree")?.unwrap_or(false) {
        let mut bones = std::collections::HashSet::new();
        let mut joints = std::collections::HashSet::new();
        if let Some(joint) = joint {
            if !arm.is_layer_rig() || !arm.contains(joint) {
                return Err(EngineError::State("joint not found in LayerRig".into()));
            }
            joints.insert(joint);
            for b in arm.bones.iter().filter(|b| b.parent == joint) {
                bones.extend(arm.subtree(b.id));
            }
        } else {
            let selected = ids.as_ref().cloned().unwrap_or_default();
            if selected.is_empty() || selected.iter().any(|id| arm.bone(BoneId(*id)).is_none()) {
                return Err(EngineError::State("select bones of the same skeleton".into()));
            }
            for id in selected { bones.extend(arm.subtree(BoneId(id))); }
        }
        for b in arm.bones.iter().filter(|b| bones.contains(&b.id)) {
            joints.insert(b.child);
        }
        // Resolve all bound clips before editing. A missing/locked/non-keyed
        // effector must not silently leave a partially reset branch.
        let mut effectors = Vec::new();
        for binding in arm.joint_effectors.iter().filter(|e| joints.contains(&e.joint)) {
            let found = find_instance(s, binding.clip).ok_or_else(|| EngineError::State("branch effector missing at current frame".into()))?;
            unlocked(s, found.layer)?;
            if s.timeline().layer(found.layer).and_then(|l| l.keyframe_starting_at(frame)).is_none() {
                return Err(EngineError::State("Select an existing effector keyframe before resetting the branch".into()));
            }
            if !effectors.contains(&(found.layer, binding.clip)) {
                effectors.push((found.layer, binding.clip));
            }
        }
        edit_pose(s, lid, frame, |arm, key| {
            if stable { key.stable_reset = true; }
            for b in arm.bones.iter().filter(|b| bones.contains(&b.id)) {
                key.pose.set(b.id, 0.0);
                key.pose.set_slide(b.id, Vec2::ZERO);
                key.pose.set_pushup(b.id, 0.0, 0.0, 1.0);
            }
            if arm.is_layer_rig() {
                for &node in &joints {
                    key.pose.set_joint_rotation(arm, node, 0.0);
                    if let Some(incoming) = arm.bone_into(node) { key.pose.set(incoming.id, 0.0); }
                    for b in arm.bones.iter().filter(|b| b.parent == node) {
                        if arm.bone_into(node).is_none() { key.pose.set_slide(b.id, Vec2::ZERO); }
                        key.pose.set_pushup(b.id, 0.0, 0.0, 1.0);
                    }
                }
            }
            Ok(())
        })?;
        for (layer, clip) in effectors { reset_effector(s, layer, clip)?; }
        return Ok(json!({"layer":lid.0,"frame":frame,"reset":true,"subtree":true}));
    }
    if let Some(joint) = joint {
        if !arm.is_layer_rig() || !arm.contains(joint) { return Err(EngineError::State("joint not found in LayerRig".into())); }
        edit_pose(s, lid, frame, |arm, key| {
            if stable { key.stable_reset = true; }
            key.pose.set_joint_rotation(arm, joint, 0.0);
            // A non-root joint's position is controlled by the incoming bend;
            // upstream bones are not reset implicitly.
            if let Some(incoming) = arm.bone_into(joint) { key.pose.set(incoming.id, 0.0); }
            let root = arm.bone_into(joint).is_none();
            for b in arm.bones.iter().filter(|b| b.parent == joint) {
                if root { key.pose.set_slide(b.id, Vec2::ZERO); }
                key.pose.set_pushup(b.id, 0.0, 0.0, 1.0);
            }
            Ok(())
        })?;
    } else {
        let bones = ids.unwrap_or_default().into_iter().map(BoneId).collect::<Vec<_>>();
        if bones.is_empty() || bones.iter().any(|id| arm.bone(*id).is_none()) {
            return Err(EngineError::State("select bones of the same skeleton".into()));
        }
        edit_pose(s, lid, frame, |arm, key| {
            if stable { key.stable_reset = true; }
            for id in bones {
                key.pose.set(id, 0.0);
                if !arm.is_layer_rig() {
                    key.pose.set_slide(id, Vec2::ZERO);
                    key.pose.set_pushup(id, 0.0, 0.0, 1.0);
                }
            }
            Ok(())
        })?;
    }
    Ok(json!({"layer":lid.0,"frame":frame,"reset":true}))
}

/// Position a bound clip at its joint's rest location, and neutralize the
/// rotation channel using the very same calibration as the IK evaluator.
/// Preserve scale/skew and other instance properties (they are not IK inputs).
fn reset_effector(s: &mut Session, lid: LayerId, clip: ElementId) -> Result<Value> {
    let frame = s.frame;
    let tl = s.timeline();
    let mut bindings = tl.layers.iter().filter_map(|l| l.bone_data_at(s.frame).filter(|a| a.is_layer_rig()).map(|a| (l,a)))
        .flat_map(|(l,a)| a.joint_effectors.iter().filter(move |e| e.clip == clip).map(move |e| (l,a,e)));
    let (bones, arm, binding) = bindings.next().ok_or_else(|| EngineError::State("this clip is not a bound joint effector".into()))?;
    if bindings.next().is_some() { return Err(EngineError::State("a clip driving multiple joints has no unique T-pose target".into())); }
    drop(bindings);
    if arm.t_pose { return Err(EngineError::State("Switch off T-pose before resetting an animation key".into())); }
    let reset_owner = bones.stable_ik.then_some(bones.id);
    let joint = binding.joint;
    let rest = arm.bone_into(joint).map(|b| b.tail).or_else(|| arm.bones.iter().find(|b| b.parent == joint).map(|b| b.head))
        .ok_or_else(|| EngineError::State("effector joint not found".into()))?;
    let layer = tl.layer(lid).ok_or_else(|| EngineError::State("effector layer not found".into()))?;
    let (_, elements) = anicraft_doc::evaluate_layer_elements_in(&s.doc, layer, frame).ok_or_else(|| EngineError::State("no effector at the current key".into()))?;
    let el = elements.iter().find(|e| e.id == clip && matches!(e.kind, ElementKind::Symbol { .. })).ok_or_else(|| EngineError::State("no effector at the current key".into()))?;
    let host = bones.parent.unwrap_or(bones.id);
    let host_space = tl.rig_space(host, frame, s.doc.stage.fps);
    let clip_space = s.layer_space(lid);
    let to_host = host_space.inverse().ok_or_else(|| EngineError::State("singular rig transform".into()))?;
    let mut local = to_host.mul(&clip_space).mul(&el.transform).decompose();
    local.tx = rest.x;
    local.ty = rest.y;
    if let Some(offset) = binding.rotation_offset { local.rotation = -offset; }
    let target = host_space.mul(&local.compose());
    if !target.is_finite() { return Err(EngineError::State("invalid effector rest transform".into())); }
    drop(elements);
    // editable_keyframe hands us stage-space elements and preserves motion
    // tracks/undo using the ordinary property edit machinery.
    let active = s.layer;
    s.layer = lid;
    let result = (|| {
        let key = s.editable_keyframe()?;
        let element = key.elements.iter_mut().find(|e| e.id == clip).ok_or_else(|| EngineError::State("effector missing from key".into()))?;
        Arc::make_mut(element).transform = target;
        Ok(json!({"layer":lid.0,"clip":clip.0,"frame":frame,"reset":true}))
    })();
    s.layer = active;
    if result.is_ok() {
        if let Some(owner) = reset_owner {
            let layer = s.layer_mut(Some(owner))?;
            if let Some(index) = layer.keyframe_starting_at(frame) {
                Arc::make_mut(&mut layer.keyframes[index]).stable_reset = true;
            }
        }
    }
    result
}

fn pose(s: &mut Session, p: &Value) -> Result<Value> {
    let bone = opt_u64(p, "bone")?.map(BoneId);
    let (angle, rotate_by, dx, dy) = (opt_f32(p, "angle")?, opt_f32(p, "rotate_by")?, opt_f32(p, "dx")?, opt_f32(p, "dy")?);
    let (slide_x, slide_y) = (opt_f32(p, "slide_x")?, opt_f32(p, "slide_y")?);
    let (push_along, push_normal, push_scale) = (opt_f32(p, "push_along")?, opt_f32(p, "push_normal")?, opt_f32(p, "push_scale")?);
    if [push_along, push_normal].into_iter().flatten().any(|v| v.abs() > MAX_SLIDE) || push_scale.is_some_and(|v| !(MIN_PUSHUP_SCALE * 100.0..=MAX_PUSHUP_SCALE * 100.0).contains(&v)) {
        return Err(EngineError::Param("Pushup offsets must be within ±10,000 px and scale within 5–800%".into()));
    }
    if [slide_x, slide_y].into_iter().flatten().any(|v| !v.is_finite() || v.abs() > MAX_SLIDE) {
        return Err(EngineError::Param("params 'slide_x' and 'slide_y' must be within ±10,000 px".into()));
    }
    let frame = opt_u32(p, "frame")?.unwrap_or(s.frame);
    let lid = match (bone, opt_u64(p, "layer")?) {
        (Some(b), _) => find_bone(s, b)?.0,
        (None, Some(l)) => LayerId(l),
        (None, None) => s.layer,
    };
    if bone.is_none() && (angle.is_some() || rotate_by.is_some() || slide_x.is_some() || slide_y.is_some() || push_along.is_some() || push_normal.is_some() || push_scale.is_some()) {
        return Err(EngineError::Param("param 'bone' says which joint 'angle', 'rotate_by' or the slide moves".into()));
    }
    let v = edit_pose(s, lid, frame, |arm, kf| {
        let mut out = json!({"layer": lid.0});
        if let Some(b) = bone.and_then(|b| arm.bone(b)) {
            let cur = kf.pose.angle(b.id);
            let next = b.allow(angle.map_or(cur, f32::to_radians) + rotate_by.unwrap_or(0.0).to_radians());
            kf.pose.set(b.id, next);
            out["bone"] = json!(b.id.0);
            out["angle"] = json!(next.to_degrees());
            if slide_x.is_some() || slide_y.is_some() {
                if b.layer_joint && arm.bone_into(b.parent).is_some() {
                    return Err(EngineError::State("a connected joint cannot slide away from its parent; use bone.move_joint".into()));
                }
                if !b.slides() {
                    return Err(EngineError::State("that joint doesn't slide: turn on its X or Y translation first (bone.set_translation)".into()));
                }
                let was = kf.pose.slide(b.id);
                let v = b.allow_slide(Vec2::new(slide_x.unwrap_or(was.x), slide_y.unwrap_or(was.y)));
                if b.layer_joint {
                    for sibling in arm.bones.iter().filter(|other| other.layer_joint && other.parent == b.parent) {
                        kf.pose.set_slide(sibling.id, v);
                    }
                } else { kf.pose.set_slide(b.id, v); }
                out["slide"] = json!([v.x, v.y]);
            }
            if push_along.is_some() || push_normal.is_some() || push_scale.is_some() {
                let was = kf.pose.pushup(b.id);
                let pushup = if arm.is_layer_rig() { arm.joint_pushup(b.parent) } else { b.pushup };
                let value = pushup.allowed(push_along.unwrap_or(was.0), push_normal.unwrap_or(was.1), push_scale.map_or(was.2, |v| v / 100.0));
                kf.pose.set_pushup(b.id, value.0, value.1, value.2);
                out["pushup"] = json!({"along":value.0,"normal":value.1,"scale":value.2 * 100.0});
            }
        }
        if dx.is_some() || dy.is_some() {
            let by = Affine::translate(dx.unwrap_or(0.0), dy.unwrap_or(0.0));
            let roots = arm.roots();
            for e in kf.elements.iter_mut().filter(|e| roots.contains(&e.id)) {
                let m = by.mul(&e.transform);
                let t = m.translation();
                if m.is_finite() && t.x.abs() <= MAX_COORD && t.y.abs() <= MAX_COORD {
                    Arc::make_mut(e).transform = m;
                }
            }
            // An armature of native-only joints has no Element root. Its first joint
            // has real frame-keyed XY translation instead; no phantom Shape is saved.
            for root in arm.bones.iter().filter(|b| (b.native.is_some() || b.layer_joint) && roots.contains(&b.parent)) {
                let v = kf.pose.slide(root.id);
                kf.pose.set_slide(root.id, root.allow_slide(Vec2::new(v.x + dx.unwrap_or(0.0), v.y + dy.unwrap_or(0.0))));
            }
        }
        Ok(out)
    })?;
    Ok(v)
}

/// Translate an actual LayerRig joint in the keyed pose, never in rest/bind.
/// Find/create the rig's dedicated authoring control layer. Regular geometry
/// and MovieClip instances can live here, but the output evaluator omits it.
fn ensure_effector_layer(s: &mut Session, bones: LayerId) -> Result<LayerId> {
    if let Some(layer) = s.timeline().effector_sublayer(bones) { return Ok(layer.id); }
    let rig = s.timeline().layer(bones).ok_or_else(|| EngineError::State("missing Bones layer".into()))?;
    if !rig.is_layer_rig() || rig.kind != LayerKind::Armature { return Err(EngineError::State("Effectors require a modern Bones sublayer".into())); }
    let at = s.timeline().layers.iter().position(|layer| layer.id == bones).ok_or_else(|| EngineError::State("Bones layer has no timeline index".into()))?;
    if s.timeline().layers.len() >= 1000 || s.timeline().depth(at) + 1 >= anicraft_doc::MAX_LAYER_DEPTH {
        return Err(EngineError::State("Effectors cannot be added at the timeline layer count/depth limit".into()));
    }
    let id = LayerId(s.doc.alloc_id());
    let mut layer = Layer::new(id, "Effectors");
    layer.parent = Some(bones);
    layer.editor_only = true;
    layer.color = Rgba::hex(0x26dcb0);
    layer.post_visibility = OutsideFrameMode::Continue;
    if let Some(key) = layer.keyframe_mut(0) { key.duration = s.frame_count().max(1); }
    let tl = crate::editing::edited_mut(&mut s.doc, s.scene, &s.editing)?;
    tl.layers.insert(at + 1, Arc::new(layer));
    tl.repair_masks();
    if tl.layer(id).is_none_or(|layer| layer.parent != Some(bones)) {
        return Err(EngineError::State("Effectors hierarchy could not be preserved".into()));
    }
    Ok(id)
}

/// Prefer an existing MovieClip named Locator. A Graphic Locator is copied as a
/// MovieClip (without modifying its source). With no template, create a real
/// reusable MovieClip containing a two-stroke cross centered on its origin.
fn effector_symbol(s: &mut Session) -> SymbolId {
    if let Some(locator) = s.doc.library.iter().find(|symbol| symbol.name.eq_ignore_ascii_case("Locator") && symbol.kind == SymbolKind::MovieClip) {
        return locator.id;
    }
    let existing = s.doc.library.iter().find(|symbol| symbol.name.eq_ignore_ascii_case("Locator")).cloned();
    if let Some(locator) = existing {
        let id = SymbolId(s.doc.alloc_id());
        let mut copied = (*locator).clone();
        copied.id = id;
        copied.name = s.doc.unique_name(None, "Locator (MovieClip)");
        copied.kind = SymbolKind::MovieClip;
        copied.linkage = None;
        s.doc.library.push(Arc::new(copied));
        return id;
    }
    if let Some(symbol) = s.doc.library.iter().find(|symbol| symbol.name == "Joint Effector Locator" && symbol.kind == SymbolKind::MovieClip) {
        return symbol.id;
    }
    let id = SymbolId(s.doc.alloc_id());
    let mut layer = Layer::new(LayerId(s.doc.alloc_id()), "Locator");
    layer.post_visibility = OutsideFrameMode::Continue;
    let make_line = |id: ElementId, a: Vec2, b: Vec2| Arc::new(Element {
        id, name: String::new(), transform: Affine::IDENTITY, color: ColorEffect::default(),
        kind: ElementKind::Shape(Shape { path: Arc::new(Path::line(a,b)), fill: None,
            stroke: Some(Stroke::new(Rgba::hex(0x26dcb0), 2.0)),
            fill_rule: Default::default(), merge: false, warp: None }),
    });
    let horizontal = ElementId(s.doc.alloc_id());
    let vertical = ElementId(s.doc.alloc_id());
    let key = layer.keyframe_mut(0).expect("new layer has first keyframe");
    key.elements.push(make_line(horizontal, Vec2::new(-9.0,0.0), Vec2::new(9.0,0.0)));
    key.elements.push(make_line(vertical, Vec2::new(0.0,-9.0), Vec2::new(0.0,9.0)));
    s.doc.library.push(Arc::new(Symbol { description: String::new(),
        id, name: "Joint Effector Locator".into(), kind: SymbolKind::MovieClip,
        linkage: None, scale_grid: None, scale_grid_kept: None,
        timeline: Timeline { layers: vec![Arc::new(layer)] }, usd: None,
    }));
    id
}

fn create_joint_effector(s: &mut Session, p: &Value) -> Result<Value> {
    let (bones, arm, joint, _) = find_joint_target(s, p)?;
    unlocked(s, bones)?;
    if !arm.is_layer_rig() { return Err(EngineError::State("a joint effector requires LayerRig".into())); }
    // Repeat Create is idempotent while the original generated clip exists.
    if let Some(driver) = arm.joint_effector(joint) {
        if let Some(found) = find_instance(s,driver.clip).filter(|found|driver.editor_only || s.timeline().layer(found.layer).is_some_and(|l|l.editor_only)) {
            return Ok(json!({"layer":found.layer.0,"clip":driver.clip.0,"joint":joint.0,"created":false}));
        }
    }
    let host = s.timeline().layer(bones).and_then(|l| l.parent).ok_or_else(|| EngineError::State("Bones has no artwork host".into()))?;
    // Sample the same evaluated pose that Stage and the joint overlay display.
    // pose_at alone misses springs and already-bound joint effectors.
    let bones_layer = s.timeline().layer(bones).ok_or_else(|| EngineError::State("Bones layer missing".into()))?;
    let pose = anicraft_doc::layer_rig_pose(&s.doc, s.timeline(), bones_layer, host, s.frame);
    let seen = armature::bones_at(&arm, &[], &pose);
    let local = seen.iter().find_map(|shown| arm.bone(shown.id).filter(|bone| bone.child == joint).map(|_| shown.tail))
        .or_else(|| seen.iter().find_map(|shown| arm.bone(shown.id).filter(|bone| bone.parent == joint).map(|_| shown.head)))
        .ok_or_else(|| EngineError::State("joint rest/pose location not found".into()))?;
    // A joint's displayed orientation includes its ancestor rotations, plus
    // its independent joint channel. A T-pose joint uses its authored rest turn.
    let parent_angle = armature::place(&arm, &[], &pose).get(&joint).map_or(0.0, |transform| transform.decompose().rotation);
    let joint_angle = if arm.t_pose { arm.joint_style(joint).map_or(0.0, |style| style.rest_rotation) }
        else { pose.joint_rotation(&arm, joint) };
    let joint_in_host = Affine::translate(local.x, local.y).mul(&Affine::rotate(parent_angle + joint_angle));
    let joint_in_stage = s.timeline().rig_space(host, s.frame, s.doc.stage.fps).mul(&joint_in_host);
    let outgoing = arm.bones.iter().find(|bone| bone.parent == joint);
    let incoming = arm.bone_into(joint);
    let bone_name = incoming.or(outgoing).map_or_else(|| "Bone".to_string(), |bone| if bone.name.is_empty() { format!("Bone_{}",bone.id.0) } else { bone.name.clone() });
    let joint_name = arm.joint_style(joint).map(|style| style.name.as_str()).filter(|name| !name.is_empty()).map(str::to_owned).unwrap_or_else(|| format!("Joint_{}", joint.0));
    let base = format!("{}_{}", bone_name, joint_name);
    let max_base = MAX_NAME.saturating_sub("_effector".len());
    let cut = if base.len() > max_base { (0..=max_base).rev().find(|&i| base.is_char_boundary(i)).unwrap_or(0) } else { base.len() };
    let clip_name = format!("{}_effector", &base[..cut]);
    let layer = ensure_effector_layer(s, bones)?;
    unlocked(s, layer)?;
    // Store the controller in its own layer coordinates: rig-parented layers
    // must not accidentally apply the host transform twice.
    let stage_to_effectors = s.timeline().rig_space(layer, s.frame, s.doc.stage.fps).inverse()
        .ok_or_else(|| EngineError::State("Effectors layer has a singular transform".into()))?;
    let transform = stage_to_effectors.mul(&joint_in_stage);
    if !transform.is_finite() { return Err(EngineError::State("joint effector transform is not finite".into())); }
    let symbol = effector_symbol(s);
    let clip = ElementId(s.doc.alloc_id());
    let element = Element { id: clip, name: clip_name.clone(),
        transform, color: ColorEffect::default(),
        kind: ElementKind::Symbol { symbol, loop_mode: LoopMode::Loop, first_frame: 0,
            playback: Default::default(), blend: Default::default(), filters: Vec::new(),
            events: Vec::new(), pivot: None } };
    let frame = s.frame;
    let effector_layer = s.layer_mut(Some(layer))?;
    insert_keyframe_at(effector_layer, frame, true)?;
    let key = effector_layer.keyframe_starting_at(frame).and_then(|i| effector_layer.keyframe_mut(i)).ok_or_else(|| EngineError::State("no editable Effector keyframe".into()))?;
    key.elements.push(Arc::new(element));
    // Use the shared binding command to capture rotation calibration.
    let result = effector(s, &json!({"layer":bones.0,"joint":joint.0,"clip":clip.0,"strength":100.0}))?;
    Ok(json!({"layer":layer.0,"clip":clip.0,"joint":joint.0,"name":clip_name,"symbol":symbol.0,"created":true,"binding":result}))
}

fn show_in_clip(s: &mut Session, p: &Value) -> Result<Value> {
    let (lid, source, joint, _) = find_joint_target(s, p)?;
    unlocked(s, lid)?;
    if source.bone_into(joint).is_some() { return Err(EngineError::Param("expected root joint".into())); }
    let enabled = opt_bool(p, "enabled")?.ok_or_else(|| EngineError::Param("enabled required".into()))?;
    let mut arm = (*source).clone();
    arm.joint_style_mut(joint).show_in_clip = enabled;
    store_bone_data(s, lid, arm)?;
    Ok(json!({"joint":joint.0,"enabled":enabled}))
}

fn rename_joint(s: &mut Session, p: &Value) -> Result<Value> {
    let (lid, source, joint, _) = find_joint_target(s, p)?;
    unlocked(s, lid)?;
    let name = str_req(p,"name")?.trim();
    if name.len() > MAX_NAME { return Err(EngineError::Param("joint name too long".into())); }
    let mut arm = (*source).clone();
    arm.joint_style_mut(joint).name = name.to_string();
    store_bone_data(s,lid,arm)?;
    Ok(json!({"joint":joint.0,"layer":lid.0,"name":name}))
}

fn rename_bone(s: &mut Session, p: &Value) -> Result<Value> {
    let id = bone_param(p)?;
    let name = str_req(p,"name")?.trim();
    if name.len() > MAX_NAME { return Err(EngineError::Param("bone name too long".into())); }
    let (lid, source) = find_bone(s, id)?;
    unlocked(s,lid)?;
    let mut arm = (*source).clone();
    let bone = arm.bones.iter_mut().find(|bone| bone.id == id).ok_or_else(|| EngineError::State("bone missing".into()))?;
    bone.name = name.to_string();
    store_bone_data(s,lid,arm)?;
    Ok(json!({"bone":id.0,"layer":lid.0,"name":name}))
}

/// Root joints have no incoming bone to solve. Move all branches starting at
/// that root together by the same offset, preserving their shared position.
/// Other joints use the existing IK solver on their incoming bone.
/// Store a stable source clip identity without copying its transform into
/// the rig. Rendering resolves the origin at the current frame on its layer.
fn effector(s: &mut Session, p: &Value) -> Result<Value> {
    let (lid, source, joint, _) = find_joint_target(s, p)?;
    unlocked(s, lid)?;
    if !source.is_layer_rig() { return Err(EngineError::State("effectors require a LayerRig joint".into())); }
    let clip = match p.get("clip") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(_) => Some(Some(ElementId(opt_u64(p, "clip")?.ok_or_else(|| EngineError::Param("clip must be a MovieClip element ID or null".into()))?))),
    };
    let strength = opt_f32(p, "strength")?;
    if clip.is_none() && strength.is_none() { return Err(EngineError::Param("provide clip or strength".into())); }
    if strength.is_some_and(|s| !s.is_finite() || !(1.0..=100.0).contains(&s)) { return Err(EngineError::Param("strength must be 1–100".into())); }
    if let Some(Some(id)) = clip {
        let found = find_instance(s, id).ok_or_else(|| EngineError::State("the clip is not present on the current scene frame".into()))?;
        if !matches!(found.el.kind, ElementKind::Symbol { .. }) { return Err(EngineError::Param("the effector target must be a symbol/movie clip instance".into())); }
    }
    let mut arm = (*source).clone();
    let current = arm.joint_effector(joint);
    let desired = clip.unwrap_or(current.map(|v| v.clip));
    // Calibrate in the same LayerRig coordinates used during evaluation.
    // An existing driver keeps its offset across strength edits, whereas a
    // new driver starts at the current authored joint angle without snapping.
    let rotation_offset = desired.and_then(|id| {
        if let Some(old) = current.filter(|old| old.clip == id).and_then(|old| old.rotation_offset) { return Some(old); }
        let found = find_instance(s, id)?;
        let bones = s.timeline().layer(lid)?;
        let host = bones.parent.unwrap_or(lid);
        let stage_to_host = s.timeline().rig_space(host, s.frame, s.doc.stage.fps).inverse()?;
        let world = s.timeline().rig_space(found.layer, s.frame, s.doc.stage.fps).mul(&found.el.transform);
        let clip_angle = stage_to_host.mul(&world).decompose().rotation;
        // Calibrate against the actual current pose (springs and existing
        // drivers included), not the raw authored key, to avoid a pose jump.
        let pose = anicraft_doc::layer_rig_pose(&s.doc, s.timeline(), bones, host, s.frame);
        let offset = pose.joint_rotation(&arm, joint) - clip_angle;
        offset.is_finite().then_some(offset)
    });
    arm.joint_effectors.retain(|item| item.joint != joint);
    if let Some(id) = desired {
        // A dedicated service layer already excludes the clip. The separate
        // persisted flag is needed only after relocation to an ordinary layer.
        let editor_only = current.is_some_and(|old|old.clip==id && old.editor_only);
        arm.joint_effectors.push(anicraft_doc::armature::JointEffector { joint, clip: id, strength: strength.map_or(current.map_or(1.0, |v| v.strength), |v| v / 100.0), rotation_offset, editor_only });
    }
    store_bone_data(s,lid,arm)?;
    Ok(json!({"layer":lid.0,"joint":joint.0,"clip":desired.map(|id|id.0),"strength":strength}))
}

fn stable_drag(s:&Session, layer:LayerId, frame:u32)->Option<(f32,Option<armature::Pose>)> {
    let tl=s.timeline();
    let l=tl.layer(layer).filter(|l| l.stable_ik && l.is_layer_rig_at(frame))?;
    let previous=frame.checked_sub(1).filter(|&f| l.bone_data_at(f).is_some_and(|a| !a.t_pose && a.is_layer_rig()))
        .map(|f|anicraft_doc::layer_rig_pose(&s.doc,tl,l,l.parent.unwrap_or(layer),f));
    Some((l.ik_crossing_deg,previous))
}

fn move_joint(s: &mut Session, p: &Value) -> Result<Value> {
    let (layer, rig, joint, _) = find_joint_target(s, p)?;
    if !rig.is_layer_rig() { return Err(EngineError::State("joint pose movement requires LayerRig".into())); }
    if !s.timeline().layer(layer).is_some_and(|l| l.stable_ik) && rig.joint_pinned(joint) { return Err(EngineError::State("that joint is pinned: unpin it to move it".into())); }
    let target = Vec2::new(f32_req(p, "x")?, f32_req(p, "y")?);
    if !target.x.is_finite() || !target.y.is_finite() || target.x.abs() > MAX_COORD || target.y.abs() > MAX_COORD {
        return Err(EngineError::Param("the joint target must be finite and within ±1,000,000 px".into()));
    }
    let frame = opt_u32(p, "frame")?.unwrap_or(s.frame);
    let stable=stable_drag(s,layer,frame);
    edit_pose(s, layer, frame, |arm, key| {
        let mut unpinned;
        let arm=if stable.is_some() {
            unpinned=arm.clone();
            unpinned.pinned_joints.clear();
            unpinned.sticky_joints.clear();
            for b in &mut unpinned.bones { b.pinned=false; }
            &unpinned
        } else { arm };
        let shown = armature::bones_at(arm, &key.elements, &key.pose);
        if let Some(incoming) = arm.bone_into(joint) {
            if armature::movable_chain(arm, incoming.id).is_empty() {
                return Err(EngineError::State("this joint cannot move while its chain is pinned".into()));
            }
            let result = if let Some((gate,prev))=&stable {
                anicraft_doc::stable_ik::solve(arm,&key.pose,prev.as_ref(),incoming.id,incoming.tail,target,*gate)
            } else { armature::solve(arm, &key.elements, &key.pose, incoming.id, incoming.tail, target) }
                .ok_or_else(|| EngineError::State("unable to evaluate the joint pose".into()))?;
            key.pose = result.pose;
            Ok(json!({"joint":joint.0,"layer":layer.0,"frame":frame,"root":false,"reached":result.error <= 0.5,"error":result.error}))
        } else {
            // Moving a root translates its entire branch. A pinned descendant
            // would otherwise be moved indirectly even though its pin must hold.
            if arm.bones.iter().any(|b| arm.joint_pinned(b.child) && arm.chain(b.id).last().is_some_and(|root| root.parent == joint)) {
                return Err(EngineError::State("the root has a pinned descendant: unpin it before moving the branch".into()));
            }
            let start = shown.iter().find(|at| arm.bone(at.id).is_some_and(|b| b.parent == joint))
                .map(|at| at.head).ok_or_else(|| EngineError::State("the root joint has no outgoing bone".into()))?;
            let offset = target - start;
            for bone in arm.bones.iter().filter(|b| b.parent == joint) {
                let old = key.pose.slide(bone.id);
                key.pose.set_slide(bone.id, bone.allow_slide(old + offset));
            }
            let updated = armature::bones_at(arm, &key.elements, &key.pose);
            let reached = updated.iter().find(|at| arm.bone(at.id).is_some_and(|b| b.parent == joint))
                .map_or(f32::INFINITY, |at| at.head.distance(target));
            Ok(json!({"joint":joint.0,"layer":layer.0,"frame":frame,"root":true,"reached":reached <= 0.5,"error":reached}))
        }
    })
}

fn solve(s: &mut Session, p: &Value) -> Result<Value> {
    let id = bone_param(p)?;
    let target = Vec2::new(f32_req(p, "x")?, f32_req(p, "y")?);
    if target.x.abs() > MAX_COORD || target.y.abs() > MAX_COORD {
        return Err(EngineError::Param("the target must be within ±1,000,000 px".into()));
    }
    let local = opt_point(p, "local")?;
    let frame = opt_u32(p, "frame")?.unwrap_or(s.frame);
    let (lid, arm) = find_bone(s, id)?;
    let stable=stable_drag(s,lid,frame);
    if stable.is_none() && armature::movable_chain(&arm, id).is_empty() {
        return Err(EngineError::State("that bone is pinned, or hangs from a pinned bone: unpin it to drag it".into()));
    }
    let tail = arm.bone(id).map_or(Vec2::new(0.0, 0.0), |b| b.tail);
    edit_pose(s, lid, frame, |arm, kf| {
        let r = if let Some((gate,prev))=&stable {
            anicraft_doc::stable_ik::solve(arm,&kf.pose,prev.as_ref(),id,local.unwrap_or(tail),target,*gate)
        } else { armature::solve(arm, &kf.elements, &kf.pose, id, local.unwrap_or(tail), target) }.ok_or_else(|| EngineError::State("the bone's instances aren't on this frame".into()))?;
        kf.pose = r.pose;
        Ok(json!({"bone": id.0, "reached": r.error <= 0.5, "error": r.error, "chain": r.chain}))
    })
}

fn info(s: &mut Session, p: &Value) -> Result<Value> {
    let frame = opt_u32(p, "frame")?.unwrap_or(s.frame).min(MAX_FRAME);
    let only = opt_u64(p, "layer")?.map(LayerId);
    let with_points = opt_bool(p, "points")?.unwrap_or(false);
    let tl = s.timeline();
    let deg = |v: f32| v.to_degrees();
    let pt = |v: Vec2| json!([v.x, v.y]);
    let list: Vec<Value> = tl
        .layers
        .iter()
        .filter(|l| l.kind == LayerKind::Armature && only.is_none_or(|o| o == l.id))
        .filter_map(|l| {
            let arm = l.bone_data_at(frame)?;
            let pose = armature::pose_at(l, frame).unwrap_or_default();
            let shown = anicraft_doc::spring::sprung_pose(l, frame, s.doc.stage.fps).unwrap_or_default();
            let (_, els) = evaluate_layer_elements(l, frame).unwrap_or((0, std::borrow::Cow::Borrowed(&[])));
            let at = armature::bones_at(arm, &els, &pose);
            let limits = |l: Option<Limits>| l.map(|l| json!({"min": l.min, "max": l.max, "constrain": l != FREE}));
            let bones: Vec<Value> = arm
                .bones
                .iter()
                .map(|b| {
                    let g = at.iter().find(|g| g.id == b.id);
                    let style = if arm.is_layer_rig() { arm.joint_pushup(b.parent) } else { b.pushup };
                    let pushup_value = style.allowed(pose.pushup(b.id).0, pose.pushup(b.id).1, pose.pushup(b.id).2);
                    let pushup = json!({
                        "enabled": style.enabled,
                        "radius": style.radius,
                        "falloff_radius": style.falloff(),
                        "along": pushup_value.0,
                        "normal": pushup_value.1,
                        "scale": pushup_value.2 * 100.0,
                        "limit_along": limits(style.along),
                        "limit_normal": limits(style.normal),
                        "limit_scale": limits(style.scale),
                        "center": g.map(|p| pt(p.pushup_center)),
                        "evaluated_radius": g.map(|p| p.pushup_radius),
                    });
                    json!({
                        "id": b.id.0, "name": b.name, "from": b.parent.0, "to": b.child.0,
                        "parent_bone": arm.parent_bone(b).map(|x| x.id.0),
                        "head": g.map(|g| pt(g.head)), "tail": g.map(|g| pt(g.tail)),
                        "angle": deg(b.allow(pose.angle(b.id))),
                        "min": b.limits.map(|l| deg(l.min)), "max": b.limits.map(|l| deg(l.max)),
                        "pinned": arm.joint_pinned(b.child),
        "joint": b.child.0,
        "color": if arm.is_layer_rig() { Value::Null } else { json!(b.color.map(Rgba::to_hex)) },
                        "bind_regions": &b.bind_regions,
                        "attraction_head": if arm.is_layer_rig() { Some(b.attraction_head) } else { None },
                        "attraction_tail": if arm.is_layer_rig() { Some(b.attraction_tail) } else { None },
                        "attraction_head_inner": if arm.is_layer_rig() { Some(b.head_inner()) } else { None },
                        "attraction_tail_inner": if arm.is_layer_rig() { Some(b.tail_inner()) } else { None },
                        "slide": g.map(|g| pt(g.slide)),
                        "slide_x": limits(b.slide_x), "slide_y": limits(b.slide_y),
                        "spring": b.spring.map(|sp| json!({"strength": sp.strength * 100.0, "damping": sp.damping * 100.0})),
                        "swing": deg(shown.angle(b.id) - b.allow(pose.angle(b.id))),
                        "shape": b.shape.map(|e| e.0), "native": b.native, "layer_joint": b.layer_joint,
                        "pushup": pushup,
                        "points": b.shape.map(|_| arm.bound_count(b.id)).or_else(|| b.native.map(|_| s.doc.native_objects.iter().map(|obj| obj.anchors.iter().filter(|a| a.bone == b.id).count()).sum::<usize>())),
                    })
                })
                .collect();
            let points = |k: &Skin| skin::points_shown(k, &els).iter().zip(&k.points).map(|(at, b)| json!({"at": pt(*at), "bones": b.bones.iter().map(|i| json!([i.0.0, i.1])).collect::<Vec<_>>(), "manual": b.manual})).collect::<Vec<_>>();
            let shapes: Vec<Value> = arm
                .skins
                .iter()
                .map(|k| {
                    let mut v = json!({"shape": k.shape.0, "bones": arm.bones_in(k.shape).map(|b| b.id.0).collect::<Vec<_>>(), "count": k.points.len()});
                    if with_points {
                        v["points"] = json!(points(k));
                    }
                    v
                })
                .collect();
            // Nodes are first-class in automation too: the root has no
            // incoming bone, so it cannot be discovered from `to` alone.
            let mut seen = Vec::<ElementId>::new();
            let mut joints = Vec::<Value>::new();
            for bone in &arm.bones {
                let shown = at.iter().find(|sample| sample.id == bone.id);
                for (node, point) in [(bone.parent, shown.map(|sample| sample.head)), (bone.child, shown.map(|sample| sample.tail))] {
                    if seen.contains(&node) { continue; }
                    seen.push(node);
                    joints.push(json!({
                        "id":node.0,
                        "at":point.map(|value| pt(value)),
                        "pinned":arm.joint_pinned(node),
                        "sticky":arm.joint_stickiness(node).map(|v| v * 100.0),
                        "color":arm.joint_color(node).map(Rgba::to_hex),
                        "pushup":if arm.is_layer_rig() { Some(arm.joint_pushup(node)) } else { None },
                        "incoming":arm.bone_into(node).map(|b| b.id.0),
                        "outgoing":arm.bones.iter().filter(|b| b.parent == node).map(|b| b.id.0).collect::<Vec<_>>(),
                    }));
                }
            }
            let first = arm.skins.first();
            let mut out = json!({"layer": l.id.0, "solver":if l.stable_ik {"stable"} else {"classic"}, "crossing_deg":l.ik_crossing_deg, "system": if l.is_layer_rig() { "layer_rig" } else { "legacy" }, "name": l.name, "roots": arm.roots().iter().map(|e| e.0).collect::<Vec<_>>(), "members": arm.members().iter().map(|e| e.0).collect::<Vec<_>>(), "poses": poses(l), "bones": bones, "joints": joints, "angle_links": arm.angle_links.iter().map(|link| json!({"id":link.id,"name":link.name,"enabled":link.enabled,"joint":link.joint.0,"first":link.first.0,"second":link.second.0,"rest_angle":link.rest_angle.to_degrees(),"stiffness":link.stiffness * 100.0})).collect::<Vec<_>>(), "shape": first.map(|k| k.shape.0), "shapes": shapes, "mixed": arm.is_mixed(), "springs": !arm.springs_off, "display_opacity": arm.display_opacity * 100.0, "display_width": arm.display_width * 100.0, "t_pose": arm.t_pose});
            if with_points && let Some(k) = first {
                out["points"] = json!(points(k));
            }
            Some(out)
        })
        .collect();
    Ok(json!({"frame": frame, "armatures": list}))
}

/// A Native NURBS has no Shape/Element proxy. Its armature is a conventional
/// LayerKind::Armature with real Bone IDs, real Timeline pose keys and virtual
/// joints resolved in the document FK/IK implementation. Only the original
/// NURBS control anchor and its Bone ID are serialized in the native object.
fn add_native(s: &mut Session, p: &Value) -> Result<Value> {
    let native = opt_u64(p, "native")?.filter(|id| *id > 0).ok_or_else(|| EngineError::Param("native must be a nonzero ID".into()))?;
    let curve = opt_u64(p, "curve")?.filter(|id| *id > 0).ok_or_else(|| EngineError::Param("curve must be a nonzero ID".into()))?;
    let head = opt_point(p, "head")?.ok_or_else(|| EngineError::Param("head is required".into()))?;
    let tail = opt_point(p, "tail")?.ok_or_else(|| EngineError::Param("tail is required".into()))?;
    let parent = opt_u64(p, "parent")?.map(BoneId);
    if head.distance(tail) < 1.0 { return Err(EngineError::Param("a bone needs a length: drag from its joint to its end".into())); }
    let obj = s.doc.native_object(native).cloned().ok_or_else(|| EngineError::State("native object not found".into()))?;
    let source = match obj.owner {
        NativeOwner::Layer(layer) if s.timeline().layer(layer).is_some() => layer,
        NativeOwner::Symbol(symbol) if s.editing_symbol() == Some(symbol) => s.layer,
        _ => return Err(EngineError::State("open the owning native timeline before drawing bones".into())),
    };
    unlocked(s, source)?;
    let index = s.timeline().layers.iter().position(|l| l.id == source).ok_or_else(|| EngineError::State("native owner layer missing".into()))?;
    let (sampled, file) = obj.sampled(s.frame as f32 + 1.0, None).map_err(EngineError::Param)?;
    let record = file.curves.iter().find(|item| item.id.0 == curve).ok_or_else(|| EngineError::State("native curve not found".into()))?;
    // Attach to an authored principal CV, not a tessellated point. The anchor is
    // stored in the curve's control coordinate space and survives frame sampling.
    let (position, _) = record.curve.path.controls().iter().filter_map(|cp| {
        let local = record.curve.xf * cp.position;
        let stage = sampled.transform.apply(Vec2::new(local.x as f32, local.y as f32));
        (stage.x.is_finite() && stage.y.is_finite()).then_some(([cp.position.x, cp.position.y], stage.distance(tail)))
    }).min_by(|a, b| a.1.total_cmp(&b.1)).ok_or_else(|| EngineError::State("native curve has no finite control points".into()))?;
    let scale = sampled.transform.mean_scale().abs().max(0.0001);
    let radius = opt_f32(p, "radius")?.unwrap_or((head.distance(tail) / scale).clamp(25.0, 250.0));
    if !radius.is_finite() || !(0.01..=1_000_000.0).contains(&radius) { return Err(EngineError::Param("native anchor radius must be finite and in 0.01..=1000000".into())); }
    if obj.anchors.len() >= 256 { return Err(EngineError::State("native object already has 256 main anchors".into())); }
    let existing = match parent {
        Some(id) => {
            let (layer, arm) = find_bone(s, id)?;
            if arm.bone(id).and_then(|b| b.native) != Some(native) { return Err(EngineError::State("a native bone chain must stay on the same NURBS object".into())); }
            unlocked(s, layer)?;
            if arm.bones.len() >= MAX_BONES { return Err(EngineError::State(format!("an armature has at most {MAX_BONES} bones"))); }
            Some((layer, arm))
        },
        None => {
            // A second chain is intentionally a new rig; existing anchors stay intact.
            if s.timeline().layers.len() >= 1000 { return Err(EngineError::State("too many layers (limit 1000)".into())); }
            None
        }
    };
    // Validate the proposed binding before any document or timeline mutation.
    let mut proposed = obj.clone();
    proposed.anchors.push(NativeAnchor { id: s.doc.next_id.max(1), curve, bone: BoneId(s.doc.next_id.saturating_add(1).max(2)), position, radius: f64::from(radius) });
    proposed.validate().map_err(EngineError::Param)?;
    let bone_id = BoneId(s.doc.alloc_id());
    let child = ElementId(s.doc.alloc_id());
    let anchor_id = s.doc.alloc_id();
    let (lid, created) = match existing {
        Some((layer, arm)) => {
            let parent_id = parent.ok_or_else(|| EngineError::State("parent bone missing".into()))?;
            let pb = arm.bone(parent_id).ok_or_else(|| EngineError::State("parent bone missing".into()))?;
            let l = s.timeline().layer(layer).ok_or_else(|| EngineError::State("armature layer missing".into()))?;
            let pose = armature::pose_at(l, s.frame).unwrap_or_default();
            let world = armature::place(&arm, &[], &pose).get(&pb.child).copied().ok_or_else(|| EngineError::State("native parent joint not placed".into()))?;
            let inverse = world.inverse().ok_or_else(|| EngineError::State("native parent joint has non-invertible transform".into()))?;
            let shown = armature::bones_at(&arm, &[], &pose).into_iter().find(|b| b.id == parent_id).ok_or_else(|| EngineError::State("native parent bone not visible at this frame".into()))?;
            let mut b = Bone::new(bone_id, pb.child, child, inverse.apply(shown.tail), tail, inverse);
            b.native = Some(native);
            let mut updated = (*arm).clone();
            updated.bones.push(b);
            store_bone_data(s,layer,updated)?;
            (layer, false)
        },
        None => {
            let root = ElementId(s.doc.alloc_id());
            let mut b = Bone::new(bone_id, root, child, head, tail, Affine::IDENTITY);
            b.native = Some(native);
            // Root translation is a normal frame-keyed joint channel for native rigs.
            b.slide_x = Some(Limits { min: -MAX_SLIDE, max: MAX_SLIDE });
            b.slide_y = Some(Limits { min: -MAX_SLIDE, max: MAX_SLIDE });
            (armature_layer(s, source, index, Vec::new(), Armature { bones: vec![b], ..Default::default() })?, true)
        }
    };
    let obj = Arc::make_mut(&mut s.doc.native_objects).iter_mut().find(|obj| obj.id == native).ok_or_else(|| EngineError::State("native object disappeared".into()))?;
    obj.anchors.push(NativeAnchor { id: anchor_id, curve, bone: bone_id, position, radius: f64::from(radius) });
    s.layer = lid;
    s.selection.clear();
    Ok(json!({"bone": bone_id.0, "layer": lid.0, "native": native, "curve": curve, "anchor": anchor_id, "created": created}))
}

/// Delete a native virtual-joint subtree, its matching NURBS anchors and, for the
/// last bone, the armature layer itself. Never create an empty "freed shapes" layer.
fn remove_native_bone(s: &mut Session, lid: LayerId, arm: &Arc<Armature>, gone: &[BoneId]) -> Result<Value> {
    let shared: Vec<_> = s.timeline().layer(lid).into_iter().flat_map(|l|&l.keyframes).filter(|k| !k.covers(s.frame)).filter_map(|k|k.skeleton()).flat_map(|a|a.bones.iter().map(|b|b.id)).collect();
    for obj in Arc::make_mut(&mut s.doc.native_objects) { obj.anchors.retain(|a| shared.contains(&a.bone) || !gone.contains(&a.bone)); }
    let mut left = (**arm).clone();
    left.bones.retain(|b| !gone.contains(&b.id));
    left.angle_links.retain(|link| !gone.contains(&link.first) && !gone.contains(&link.second));
    let dissolve = false;
    let frame=s.frame;
    let tl = crate::editing::edited_mut(&mut s.doc, s.scene, &s.editing)?;
    let layer = tl.layer_mut(lid).ok_or_else(|| EngineError::State("armature layer disappeared".into()))?;
    if !layer.set_bone_data_at(frame,left) {return Err(EngineError::State("the armature has no keyframe at the playhead".into()));}
    if let Some(index)=layer.keyframe_index_at(frame) && let Some(key)=layer.keyframes.get_mut(index) {Arc::make_mut(key).pose.retain(|bone|!gone.contains(&bone));}
    s.selection.clear();
    Ok(json!({"removed": gone.iter().map(|b| b.0).collect::<Vec<_>>(), "freed": [], "unbound": [], "layer": lid.0, "armature_removed": dissolve}))
}

fn add_in_shape(s: &mut Session, p: &Value) -> Result<Value> {
    let shape = opt_u64(p, "shape")?.map(ElementId);
    let parent = opt_u64(p, "parent")?.map(BoneId);
    let head = opt_point(p, "head")?;
    let tail = opt_point(p, "tail")?.ok_or_else(|| EngineError::Param("param 'tail' ([x, y], stage px: where the bone ends) is required".into()))?;
    let name = opt_str(p, "name")?.unwrap_or("").trim().to_string();
    if name.len() > MAX_NAME {
        return Err(EngineError::Param(format!("param 'name' must be at most {MAX_NAME} bytes")));
    }
    let frame = s.frame;
    // The armature the bone joins (none yet for the first bone), the shape, the node the bone
    // starts on, and its joint on the stage.
    let (existing, found, from, head) = match (parent, shape) {
        (Some(b), _) => {
            let (lid, arm) = find_bone(s, b)?;
            let pb = arm.bone(b).ok_or_else(|| EngineError::State("no such bone".into()))?;
            // A bone inside a shape continues inside it from its joint node; a bone that ends on
            // a shape (ADR 0098) continues with that shape's first bone inside it.
            let (sh, node) = match pb.shape {
                Some(sh) => (sh, pb.child),
                None => (pb.child, pb.child),
            };
            if shape.is_some_and(|x| x != sh) {
                return Err(EngineError::Param("that bone is in another shape".into()));
            }
            let f = find_instance(s, sh).ok_or_else(|| EngineError::State(format!("the bone's shape isn't on the stage at frame {}", frame + 1)))?;
            if !matches!(f.el.kind, ElementKind::Shape(_)) {
                return Err(EngineError::State("that bone ends on a symbol instance: continue it to another instance or shape with bone.add".into()));
            }
            let end = s.timeline().layer(lid).and_then(|l| {
                let (_, els) = evaluate_layer_elements(l, frame)?;
                let pose = armature::pose_at(l, frame).unwrap_or_default();
                armature::bones_at(&arm, &els, &pose).into_iter().find(|g| g.id == b).map(|g| g.tail)
            });
            let head = head.or(end).ok_or_else(|| EngineError::State(format!("the bone isn't on the stage at frame {}", frame + 1)))?;
            (Some((lid, arm)), f, node, head)
        }
        (None, Some(sh)) => {
            let f = find_instance(s, sh).ok_or_else(|| EngineError::State(format!("no shape with id {} on the stage at frame {}", sh.0, frame + 1)))?;
            let ElementKind::Shape(shp) = &f.el.kind else {
                return Err(EngineError::State("bones inside a shape need a shape: for symbol instances, drag from one to another (bone.add)".into()));
            };
            let head = head.ok_or_else(|| EngineError::Param("param 'head' ([x, y], stage px: where the bone starts, inside the shape) is required".into()))?;
            let existing = match f.kind {
                LayerKind::Normal => None,
                LayerKind::Armature => {
                    let arm = s.timeline().layer(f.layer).and_then(|l| l.bone_data_at(frame)).cloned().map(Arc::new).filter(|a| a.contains(sh)).ok_or_else(|| EngineError::State("that shape isn't the armature's".into()))?;
                    Some((f.layer, arm))
                }
                _ => return Err(EngineError::State("bones go inside shapes on normal layers (not on guide or mask layers)".into())),
            };
            // A bone starts inside the shape (on its fill, or on its line).
            let reach = shp.stroke.as_ref().map_or(0.0, |k| k.width * 0.5 * f.el.transform.mean_scale()) + 2.0;
            let inside = (shp.fill.is_some() && shp.path.contains(head, &f.el.transform, shp.fill_rule)) || shp.path.distance_to_edge(head, &f.el.transform) <= reach;
            if !inside {
                return Err(EngineError::State("start the bone inside the shape".into()));
            }
            (existing, f, sh, head)
        }
        (None, None) => return Err(EngineError::Param("give 'shape' (the shape's id, for the first bone) or 'parent' (a bone to continue from)".into())),
    };
    unlocked(s, found.layer)?;
    if head.distance(tail) < 1.0 {
        return Err(EngineError::Param("a bone needs a length: drag from its joint to its end".into()));
    }
    let ElementKind::Shape(shp) = &found.el.kind else { return Err(EngineError::State("that isn't a shape".into())) };
    let sh = found.el.id;
    // The node the bone starts on, as placed at the playhead: the bone's points go back through
    // it to the shape as drawn (a new bone is at rest in every pose).
    let node = match &existing {
        Some((lid, arm)) => {
            let l = s.timeline().layer(*lid).ok_or_else(|| EngineError::State("the armature layer went away".into()))?;
            let (_, els) = evaluate_layer_elements(l, frame).ok_or_else(|| EngineError::State("the armature isn't on this frame".into()))?;
            let pose = armature::pose_at(l, frame).unwrap_or_default();
            armature::place(arm, &els, &pose).get(&from).copied()
        }
        None => Some(found.el.transform),
    };
    let inv = node.and_then(|m| m.inverse()).ok_or_else(|| EngineError::State("a shape scaled to nothing can't hold a bone".into()))?;
    let (h, t) = (inv.apply(head), inv.apply(tail));
    if !(h.x.is_finite() && h.y.is_finite() && t.x.is_finite() && t.y.is_finite()) {
        return Err(EngineError::State("a shape scaled to nothing can't hold a bone".into()));
    }
    if existing.as_ref().is_some_and(|(_, a)| a.bones.len() >= MAX_BONES) {
        return Err(EngineError::State(format!("an armature has at most {MAX_BONES} bones")));
    }
    // The shape's first bone binds its points: the outline as it is drawn is its rest outline.
    let first = existing.as_ref().is_none_or(|(_, a)| a.skin(sh).is_none());
    if first && skin::anchors(&shp.path).len() > MAX_SKIN_POINTS {
        return Err(EngineError::State(format!("bones go inside shapes of at most {MAX_SKIN_POINTS} points: simplify it first (Modify › Shape › Optimize)")));
    }
    let id = BoneId(s.doc.alloc_id());
    let child = ElementId(s.doc.alloc_id());
    let bone = Bone { name, ..Bone::in_shape(id, sh, from, child, h, t) };
    let (lid, created) = match existing {
        Some((lid, arm)) => {
            let mut arm = (*arm).clone();
            arm.bones.push(bone);
            if first {
                // A shape a bone already moves as a whole (ADR 0098): it has never been bent, so
                // every keyframe holds the outline as drawn.
                arm.skins.push(Skin::new(sh, shp.path.clone()));
            }
            skin::rebind(&mut arm);
            let l = s.layer_mut(Some(lid))?;
            if !l.set_bone_data_at(frame,arm) {return Err(EngineError::State("the armature has no keyframe at the playhead".into()));}
            rebake(l,frame);
            (lid, false)
        }
        None => {
            // An armature's shape is an object: merge drawing (ADR 0031) no longer cuts it.
            let mut arm = Armature { bones: vec![bone], skins: vec![Skin::new(sh, shp.path.clone())], ..Default::default() };
            skin::rebind(&mut arm);
            take_off(s, found.layer, sh)?;
            (armature_layer(s, found.layer, found.index, vec![as_member(&found.el)], arm)?, true)
        }
    };
    s.layer = lid;
    s.selection.clear();
    let bound = s.timeline().layer(lid).and_then(|l| l.bone_data_at(frame)).map_or(0, |a| a.bound_count(id));
    Ok(json!({"bone": id.0, "layer": lid.0, "created": created, "points": bound, "shape": sh.0}))
}

/// The shape bone `id` is inside; an error for a bone that moves an instance or a whole shape.
fn shape_of(arm: &Armature, id: BoneId, what: &str) -> Result<ElementId> {
    arm.bone(id).and_then(|b| b.shape).ok_or_else(|| EngineError::State(format!("that bone joins symbol instances: only bones inside a shape {what}")))
}

fn bind(s: &mut Session, p: &Value) -> Result<Value> {
    let id = bone_param(p)?;
    let mode = opt_str(p, "mode")?.unwrap_or("only");
    if !matches!(mode, "only" | "add" | "remove" | "auto") {
        return Err(EngineError::Param("param 'mode' must be \"only\", \"add\", \"remove\" or \"auto\"".into()));
    }
    let (lid, arm) = find_bone(s, id)?;
    unlocked(s, lid)?;
    let sh = shape_of(&arm, id, "bind its points")?;
    let n = arm.skin(sh).map_or(0, |k| k.points.len());
    let bad = || EngineError::Param(format!("param 'points' must be a list of point indices below {n} (see bone.info with points)"));
    let points: Vec<usize> = match p.get("points") {
        None | Some(Value::Null) => (0..n).collect(),
        Some(Value::Array(a)) if a.len() <= MAX_SKIN_POINTS => a.iter().map(|v| v.as_u64().and_then(|i| usize::try_from(i).ok()).filter(|i| *i < n).ok_or_else(bad)).collect::<Result<_>>()?,
        Some(_) => return Err(bad()),
    };
    let mut arm = (*arm).clone();
    let segments = skin::rest_segments(&arm, sh);
    let Some(k) = arm.skin_mut(sh) else { return Err(EngineError::State("that bone isn't inside a shape".into())) };
    let anchors = skin::anchors(&k.rest);
    let mut changed = 0usize;
    for i in points {
        let (Some(b), Some(&at)) = (k.points.get_mut(i), anchors.get(i)) else { continue };
        let next = match mode {
            "only" => Binding { bones: vec![Influence(id, 1.0)], manual: true },
            "add" if b.weight(id) > 0.0 => continue,
            "add" => {
                // An equal share with the bones the point already follows.
                let share = 1.0 / (b.bones.len() + 1) as f32;
                let mut x = Binding { bones: b.bones.iter().map(|i| Influence(i.0, i.1 * (1.0 - share))).collect(), manual: true };
                x.bones.push(Influence(id, share));
                x.normalize(|_| true);
                x
            }
            "remove" => {
                let mut x = Binding { bones: b.bones.iter().copied().filter(|i| i.0 != id).collect(), manual: true };
                x.normalize(|_| true);
                x
            }
            _ => skin::auto_binding(&segments, at),
        };
        if *b != next {
            *b = next;
            changed += 1;
        }
    }
    let bound = k.points.iter().filter(|b| b.weight(id) > 0.0).count();
    let frame=s.frame;
    let l = s.layer_mut(Some(lid))?;
    if !l.set_bone_data_at(frame,arm) {return Err(EngineError::State("the armature has no keyframe at the playhead".into()));}
    rebake(l,frame);
    Ok(json!({"bone": id.0, "changed": changed, "bound": bound, "shape": sh.0}))
}

/// The point indices in param `key`, each below `n`.
fn point_list(p: &Value, key: &str, n: usize) -> Result<Vec<usize>> {
    let bad = || EngineError::Param(format!("param '{key}' must be a list of point indices below {n} (see bone.info with points)"));
    match p.get(key) {
        Some(Value::Array(a)) if a.len() <= MAX_SKIN_POINTS => a.iter().map(|v| v.as_u64().and_then(|i| usize::try_from(i).ok()).filter(|i| *i < n).ok_or_else(bad)).collect(),
        _ => Err(bad()),
    }
}

/// A bone inside a shape, its unlocked armature layer, the armature and the shape.
fn shape_bone(s: &Session, id: BoneId) -> Result<(LayerId, Arc<Armature>, ElementId)> {
    let (lid, arm) = find_bone(s, id)?;
    unlocked(s, lid)?;
    let sh = shape_of(&arm, id, "have weights on its points")?;
    Ok((lid, arm, sh))
}

fn paint_weights(s: &mut Session, p: &Value) -> Result<Value> {
    let id = bone_param(p)?;
    let bad = || EngineError::Param(format!("param 'at' must be a list of at most {MAX_DABS} [x, y] points (stage px, within ±1,000,000)"));
    let list = p.get("at").and_then(Value::as_array).filter(|a| a.len() <= MAX_DABS).ok_or_else(bad)?;
    let dabs: Vec<Vec2> = list
        .iter()
        .map(|v| {
            let a = v.as_array().filter(|a| a.len() == 2).ok_or_else(bad)?;
            let n = |i: usize| a.get(i).and_then(Value::as_f64).filter(|v| v.is_finite() && v.abs() <= f64::from(MAX_COORD)).map(|v| v as f32).ok_or_else(bad);
            Ok(Vec2::new(n(0)?, n(1)?))
        })
        .collect::<Result<_>>()?;
    let radius = opt_f32(p, "radius")?.unwrap_or(20.0);
    if !(1.0..=MAX_RADIUS).contains(&radius) {
        return Err(EngineError::Param(format!("param 'radius' must be between 1 and {MAX_RADIUS} px")));
    }
    let strength = opt_f32(p, "strength")?.unwrap_or(25.0);
    if !(0.0..=100.0).contains(&strength) {
        return Err(EngineError::Param("param 'strength' must be between 0 and 100".into()));
    }
    let brush = match opt_str(p, "mode")? {
        None => Brush::Add,
        Some(m) => Brush::parse(m).ok_or_else(|| EngineError::Param("param 'mode' must be \"add\", \"subtract\" or \"smooth\"".into()))?,
    };
    let frame = opt_u32(p, "frame")?.unwrap_or(s.frame).min(MAX_FRAME);
    let (lid, arm, sh) = shape_bone(s, id)?;
    // The points where the stage shows them at the frame: the brush paints what the artist sees.
    let shown = s.timeline().layer(lid).and_then(|l| evaluate_layer_elements(l, frame)).zip(arm.skin(sh)).map(|((_, els), k)| skin::points_shown(k, &els)).unwrap_or_default();
    if shown.is_empty() {
        return Err(EngineError::State(format!("the bone's shape isn't on the stage at frame {}", frame + 1)));
    }
    let mut arm = (*arm).clone();
    let segments = skin::rest_segments(&arm, sh);
    let changed = match arm.skin_mut(sh) {
        Some(k) => weights::paint(k, &segments, &shown, id, &dabs, Dab { brush, radius, strength: strength / 100.0 }),
        None => 0,
    };
    let bound = arm.bound_count(id);
    if changed > 0 {
        let l = s.layer_mut(Some(lid))?;
        if !l.set_bone_data_at(frame,arm) {return Err(EngineError::State("the armature has no keyframe at the requested frame".into()));}
        rebake(l,frame);
    }
    Ok(json!({"bone": id.0, "changed": changed, "bound": bound, "mode": brush.key()}))
}

fn set_weight(s: &mut Session, p: &Value) -> Result<Value> {
    let id = bone_param(p)?;
    let w = f32_req(p, "weight")?;
    if !(0.0..=100.0).contains(&w) {
        return Err(EngineError::Param("param 'weight' must be between 0 and 100".into()));
    }
    let (lid, arm, sh) = shape_bone(s, id)?;
    let n = arm.skin(sh).map_or(0, |k| k.points.len());
    let points = point_list(p, "points", n)?;
    let mut arm = (*arm).clone();
    let segments = skin::rest_segments(&arm, sh);
    let Some(k) = arm.skin_mut(sh) else { return Err(EngineError::State("that bone isn't inside a shape".into())) };
    let rest = skin::anchors(&k.rest);
    let mut changed = 0usize;
    for &i in &points {
        let (Some(b), Some(&at)) = (k.points.get_mut(i), rest.get(i)) else { continue };
        let next = weights::with_share(b, id, w / 100.0, || weights::others_at(&segments, id, at));
        if *b != next {
            *b = next;
            changed += 1;
        }
    }
    let shares: Vec<Value> = points.iter().map(|&i| json!(k.points.get(i).map(|b| b.bones.iter().map(|x| json!([x.0.0, x.1 * 100.0])).collect::<Vec<_>>()).unwrap_or_default())).collect();
    let bound = arm.bound_count(id);
    let frame=s.frame;
    let l = s.layer_mut(Some(lid))?;
    if !l.set_bone_data_at(frame,arm) {return Err(EngineError::State("the armature has no keyframe at the playhead".into()));}
    rebake(l,frame);
    Ok(json!({"bone": id.0, "changed": changed, "bound": bound, "weights": shares}))
}

/// Whether element `id` is a shape with bones inside it on the active layer (so point edits
/// reshape its skin instead of a keyframe's artwork).
pub(crate) fn is_skin_shape(s: &Session, id: ElementId) -> bool {
    s.timeline().layer(s.layer).is_some_and(|l| l.kind == LayerKind::Armature && l.bone_data_at(s.frame).is_some_and(|a| a.skin(id).is_some()))
}

/// Reshaping a bound shape (ADR 0090): `edit` changes the shape's outline as drawn (its rest
/// outline, with the shape's transform at the playhead), which needs the armature at rest there.
/// The binding is carried over to the new outline (moved points keep their weights, new points
/// blend their neighbours', deleted ones drop theirs) and every pose bends the new outline. One
/// undo step, like any command.
pub(crate) fn reshape<T>(s: &mut Session, id: ElementId, edit: impl FnOnce(&mut Shape, Affine) -> Result<T>) -> Result<T> {
    let (lid, frame) = (s.layer, s.frame);
    unlocked(s, lid)?;
    let tl = s.timeline();
    let l = tl.layer(lid).ok_or_else(|| EngineError::State("the armature layer went away".into()))?;
    let arm = l.bone_data_at(frame).cloned().map(Arc::new).ok_or_else(|| EngineError::State("that is not an armature layer".into()))?;
    let k = arm.skin(id).ok_or_else(|| EngineError::State("that shape isn't the armature's".into()))?;
    let pose = armature::pose_at(l, frame).ok_or_else(|| EngineError::State(format!("the armature isn't on frame {}", frame + 1)))?;
    if skin::matrices(&arm, k, &pose).values().any(|m| *m != Affine::IDENTITY) {
        return Err(EngineError::State("reshape a shape with bones at its rest pose: go to a frame where every bone is as drawn (angle 0, no slide), or pose them back".into()));
    }
    let (_, els) = evaluate_layer_elements(l, frame).ok_or_else(|| EngineError::State(format!("the armature isn't on frame {}", frame + 1)))?;
    let el = els.iter().find(|e| e.id == id).ok_or_else(|| EngineError::State(format!("element {} is not on the active layer at this frame", id.0)))?;
    let ElementKind::Shape(shape) = &el.kind else { return Err(EngineError::State("that isn't a shape".into())) };
    let mut shape = shape.clone();
    shape.path = k.rest.clone();
    let out = edit(&mut shape, el.transform)?;
    if *shape.path == *k.rest {
        return Ok(out);
    }
    let n = skin::anchors(&shape.path).len();
    if n > MAX_SKIN_POINTS {
        return Err(EngineError::State(format!("a shape with bones has at most {MAX_SKIN_POINTS} points")));
    }
    let skin = weights::reshaped(k, shape.path.clone(), &skin::rest_segments(&arm, id));
    let mut arm = (*arm).clone();
    if let Some(slot) = arm.skin_mut(id) {
        *slot = skin;
    }
    let l = s.layer_mut(Some(lid))?;
    if !l.set_bone_data_at(frame,arm) {return Err(EngineError::State("the armature has no keyframe at the playhead".into()));}
    rebake(l,frame);
    Ok(out)
}
