//! Joint-chain Bone tool, layer-wide skeletons and Pushup influence handles.
//!
//! Bone construction is an editable draft of successive joints. Enter, Escape
//! or right-click commits a chain to an actual Armature child layer of the
//! artwork layer. No object selection or Shape proxy is required: the rig
//! deforms every shape and native NURBS on its parent layer, while symbols
//! follow the bone closest to their origin. Draft joint moves never rebind.
//!
//! The selected bone exposes a solid Pushup volume circle and a separate
//! dashed falloff circle with a draggable square at its local normal. Selection
//! continues to pose bones; falloff edits change no pose or geometry binding.

use crate::app::{App, Drag, Tool};
use crate::pathtools::Xf;
use crate::theme::{T, to_color32};
use anicraft_engine::doc::armature::{self, Armature, BoneAt};
use anicraft_engine::doc::{BoneId, Element, ElementId, ElementKind, Layer, LayerId, LayerKind, evaluate_layer_elements, evaluate_shown};
use anicraft_engine::geom::Vec2;
use egui::{Color32, Key, Modifiers, Pos2, Stroke, pos2};
use serde_json::json;

/// How close (screen points) a press must be to a bone's end to grab it, or to its wedge.
const GRAB_END: f32 = 8.0;
const GRAB_BODY: f32 = 6.0;
/// Joint radius on screen, and the widest a wedge gets.
const JOINT: f32 = 6.0;
const END: f32 = 4.2;
const WIDE: f32 = 12.5;
/// On-screen hit target of the Pushup falloff handle.
const FALLOFF_GRAB: f32 = 10.0;

/// One armature as the stage shows it at the playhead.
pub struct Shown {
    pub layer: LayerId,
    pub color: egui::Color32,
    pub opacity: f32,
    pub width: f32,
    pub locked: bool,
    pub bones: Vec<BoneAt>,
}

/// Every visible armature on the scene at the playhead, bottom layer first.
pub fn shown(app: &App) -> Vec<Shown> {
    let tl = app.s.timeline();
    tl.layers
        .iter()
        .enumerate()
        .rev()
        .filter(|(i, l)| l.kind == LayerKind::Armature && l.visible && !tl.hidden_by_folder(*i) && tool_accepts_layer(app, l))
        .filter_map(|(_, l)| {
            let arm = l.bone_data_at(app.s.frame)?;
            // Exactly the same final pose as the host artwork: bone keys,
            // springs, Pinned/Sticky and clip-driven joint effectors. Without
            // this, a clip can deform the artwork while the visible skeleton
            // (and hit testing) remains frozen at its keyed pose.
            let (_, els) = evaluate_shown(l, app.s.frame, None, app.s.doc.stage.fps)?;
            let pose = anicraft_engine::doc::layer_rig_pose(&app.s.doc, tl, l, l.parent.unwrap_or(l.id), app.s.frame);
            Some(Shown { layer: l.id, color: to_color32(l.color), opacity: arm.display_opacity, width: arm.display_width, locked: l.locked || tl.locked_by_folder(l.id), bones: armature::bones_at(arm, &els, &pose) })
        })
        .collect()
}

/// The modern Bind tool is a read-only weight inspector. It selects the
/// independently stored LayerRig; historical hand-binding is not invoked on
/// the modern layer-wide rig.
pub fn modern_active(app: &App) -> bool {
    app.prefs.bone_system == crate::prefs::BoneSystem::LayerRig
}

/// Bone/Bind target only the selected authoring system. Ordinary Selection
/// continues to pose existing rigs according to their actual stored kind.
fn tool_accepts_layer(app: &App, layer: &Layer) -> bool {
    !matches!(app.tool, Tool::Bone | Tool::Bind) || app.prefs.bone_system.accepts(layer.is_layer_rig())
}

/// The legacy engine moves authored shapes/instances into a legacy armature.
/// Do not steal artwork already owned by a modern rig (even in its rest pose).
fn legacy_artwork(app: &App, layer: &Layer) -> bool {
    !layer.is_layer_rig() && app.s.timeline().bone_sublayer(layer.id).is_none()
}

/// What part of a bone a point is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    End,
    Body,
}

/// Exactly one target can be selected at once. Joints are document nodes, not
/// aliases for whichever incident bone happened to be hit first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RigPick {
    Joint(LayerId, ElementId),
    Bone(LayerId, BoneId),
    AngleLink(LayerId, u64),
}

/// Hit a joint by its stable node ID, including the root (which is never a
/// bone child). Look at all visible endpoints rather than only bone tails.
pub fn hit_joint(app: &App, xf: Xf, p: Pos2) -> Option<(LayerId, ElementId)> {
    for s in shown(app).iter().rev().filter(|s| !s.locked && s.opacity > 0.001) {
        let Some(arm) = app.s.timeline().layer(s.layer).filter(|l| l.is_layer_rig_at(app.s.frame)).and_then(|l| l.bone_data_at(app.s.frame)) else { continue };
        let mut nearest: Option<(ElementId, f32)> = None;
        for at in &s.bones {
            let Some(bone) = arm.bone(at.id) else { continue };
            for (node, world) in [(bone.parent, at.head), (bone.child, at.tail)] {
                let distance = xf.to_screen(world).distance(p);
                if distance <= GRAB_END && nearest.is_none_or(|(_, old)| distance < old) {
                    nearest = Some((node, distance));
                }
            }
        }
        if let Some((node, _)) = nearest { return Some((s.layer, node)); }
    }
    None
}

/// Shared picker for the Selection and Bone tools. Joint discs take priority
/// over bone bodies, including where several bones meet at one node.
pub fn pick(app: &App, xf: Xf, p: Pos2) -> Option<RigPick> {
    if let Some((layer, id)) = hit_angle_link(app, xf, p) { return Some(RigPick::AngleLink(layer, id)); }
    if let Some((layer, node)) = hit_joint(app, xf, p) { return Some(RigPick::Joint(layer, node)); }
    hit(app, xf, p).map(|(layer, bone, _)| RigPick::Bone(layer, bone))
}

/// The bone under screen point `p` (ends before bodies, top layer first) on an unlocked
/// armature.
pub fn hit(app: &App, xf: Xf, p: Pos2) -> Option<(LayerId, BoneId, Part)> {
    let all = shown(app);
    let open = || all.iter().rev().filter(|s| !s.locked && s.opacity > 0.001);
    for s in open() {
        if let Some(b) = s.bones.iter().find(|b| xf.to_screen(b.tail).distance(p) <= GRAB_END) {
            return Some((s.layer, b.id, Part::End));
        }
    }
    for s in open() {
        if let Some(b) = s.bones.iter().find(|b| segment_distance(p, xf.to_screen(b.head), xf.to_screen(b.tail)) <= GRAB_BODY.max(WIDE * 0.65 * s.width)) {
            return Some((s.layer, b.id, Part::Body));
        }
    }
    None
}

/// A short, circular arc joins the bones at one shared radius: one quarter of
/// the SHORTER posed bone's length from their common joint. It follows the posed
/// rays and zoom (not a fixed screen-space radius), and remains hit-testable.
fn spring_arc(arm: &Armature, bones: &[BoneAt], link: &armature::AngleLink, _index: usize, xf: Xf) -> Option<Vec<Pos2>> {
    let (first, second) = (arm.bone(link.first)?, arm.bone(link.second)?);
    let (a, b) = (bones.iter().find(|b| b.id == first.id)?, bones.iter().find(|b| b.id == second.id)?);
    let center = if first.parent == link.joint { a.head } else { a.tail };
    let outward = |model: &armature::Bone, at: &BoneAt| if model.parent == link.joint { at.tail - center } else { at.head - center };
    let (u, v) = (outward(first, a), outward(second, b));
    if !u.is_finite() || !v.is_finite() || u.length() < 1e-4 || v.length() < 1e-4 { return None; }
    let radius = u.length().min(v.length()) * xf.zoom.abs() * 0.25;
    let (u, v) = (u.normalized(), v.normalized());
    let start = u.y.atan2(u.x);
    let sweep = (u.x * v.y - u.y * v.x).atan2(u.x * v.x + u.y * v.y);
    let steps = ((sweep.abs() / 0.13).ceil() as usize).clamp(6, 32);
    let origin = xf.to_screen(center);
    Some((0..=steps).map(|i| {
        let t = i as f32 / steps as f32;
        let theta = start + sweep * t;
        origin + egui::vec2(theta.cos(), theta.sin()) * radius
    }).collect())
}

/// Each end of the spring arc gets the midpoint colour of its attached bone's
/// two joints, not a generic spring colour or the single shared joint colour.
fn spring_bone_color(arm: &Armature, id: BoneId, fallback: Color32) -> Color32 {
    let Some(bone) = arm.bone(id) else { return fallback };
    let start = arm.joint_color(bone.parent).or(bone.color).map(to_color32).unwrap_or(fallback);
    let end = arm.joint_color(bone.child).or(bone.color).map(to_color32).unwrap_or(fallback);
    let avg = |a: u8, b: u8| ((u16::from(a) + u16::from(b)) / 2) as u8;
    Color32::from_rgba_unmultiplied(avg(start.r(), end.r()), avg(start.g(), end.g()), avg(start.b(), end.b()), avg(start.a(), end.a()))
}

fn spring_gradient_color(start: Color32, end: Color32, t: f32) -> Color32 {
    let mix = |a: u8, b: u8| (a as f32 * (1.0 - t) + b as f32 * t).round() as u8;
    Color32::from_rgba_unmultiplied(mix(start.r(), end.r()), mix(start.g(), end.g()), mix(start.b(), end.b()), mix(start.a(), end.a()))
}

/// Alpha is a property of the Bones layer only; it never changes render pixels.
fn fade_guide(color: Color32, opacity: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), ((color.a() as f32) * opacity.clamp(0.0, 1.0)).round() as u8)
}

/// Reduce colour competition with the artwork while keeping selected joints legible.
fn bone_guide_color(color: Color32, opacity: f32, picked: bool) -> Color32 {
    let neutral = 172.0;
    let retain = if picked { 0.62 } else { 0.43 };
    let mix = |channel: u8| (neutral * (1.0 - retain) + channel as f32 * retain).round() as u8;
    fade_guide(Color32::from_rgba_unmultiplied(mix(color.r()), mix(color.g()), mix(color.b()), color.a()), opacity)
}

/// Springs remain explicit hit targets; clicking their arcs never drags the bones.
fn hit_angle_link(app: &App, xf: Xf, p: Pos2) -> Option<(LayerId, u64)> {
    for shown in shown(app).iter().rev().filter(|shown| !shown.locked && shown.opacity > 0.001) {
        let Some(arm) = app.s.timeline().layer(shown.layer).and_then(|layer| layer.bone_data_at(app.s.frame)) else { continue };
        for (index, link) in arm.angle_links.iter().enumerate() {
            if spring_arc(arm, &shown.bones, link, index, xf).is_some_and(|curve| curve.windows(2).any(|edge| segment_distance(p, edge[0], edge[1]) <= 7.5)) {
                return Some((shown.layer, link.id));
            }
        }
    }
    None
}

fn segment_distance(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let (ab, ap) = (b - a, p - a);
    let t = if ab.length_sq() > 0.0 { (ap.dot(ab) / ab.length_sq()).clamp(0.0, 1.0) } else { 0.0 };
    (a + ab * t).distance(p)
}

/// What a Bone tool press can start a bone on: an instance, a shape on a normal layer, or a
/// shape of an armature.
fn rig_target(app: &App, l: &Layer, e: &Element) -> bool {
    match e.kind {
        ElementKind::Symbol { .. } => true,
        ElementKind::Shape(_) => l.kind == LayerKind::Normal || l.bone_data_at(app.s.frame).is_some_and(|a| a.contains(e.id)),
        _ => false,
    }
}

/// The topmost item under stage point `sp` other than `skip`, on an unlocked layer, that `want`
/// accepts: its layer and id.
fn item_at(app: &App, sp: Vec2, slop: f32, skip: Option<ElementId>, want: impl Fn(&Layer, &Element) -> bool) -> Option<(LayerId, ElementId)> {
    let dl = app.s.display_list();
    let tl = app.s.timeline();
    for item in dl.items.iter().rev() {
        if Some(item.element) == skip || item.guide || item.masks.is_some() {
            continue;
        }
        let Some(layer) = tl.layer(item.layer).filter(|l| !l.locked && !tl.locked_by_folder(l.id)) else { continue };
        if app.tool == Tool::Bone && !modern_active(app) && !legacy_artwork(app, layer) { continue; }
        if item.clip.is_some_and(|c| !dl.clip_contains(c, sp)) {
            continue;
        }
        let hw = item.stroke.as_ref().map_or(0.0, |s| s.reach() * item.transform.mean_scale());
        let inside = item.fill.is_some() && item.path.contains(sp, &item.transform, item.fill_rule);
        if !(inside || item.path.distance_to_edge(sp, &item.transform) <= hw + slop) {
            continue;
        }
        let wanted = evaluate_layer_elements(layer, app.s.frame).is_some_and(|(_, els)| els.iter().any(|e| e.id == item.element && want(layer, e)));
        if wanted {
            return Some((layer.id, item.element));
        }
    }
    None
}

/// Selects bone `bone` on armature layer `layer` (its layer becomes the active one), and the
/// instance it moves, so Properties shows that instance's colour effect, blending and filters
/// to edit in place (ADR 0084).
pub fn select(app: &mut App, layer: LayerId, bone: Option<BoneId>) {
    app.bone_sel = bone;
    app.bone_multi = bone.into_iter().collect();
    app.angle_link_sel = None;
    app.joint_sel = None;
    if bone.is_some() && app.s.layer != layer {
        app.run("layer.select", json!({"layer": layer.0}));
    }
    // (A bone inside a shape moves points, and a bone into a whole shape has no such look.)
    let child = bone.and_then(|b| app.s.timeline().layer(layer).and_then(|l| l.bone_data_at(app.s.frame)).and_then(|a| a.bone(b)).filter(|b| b.shape.is_none()).map(|b| b.child));
    if let Some(child) = child.filter(|c| is_shape(app, *c) == Some(false)) {
        app.run("element.select", json!({"ids": [child.0], "layer": layer.0}));
    }
}

/// Select a node, not one of the bones touching it. In particular this works
/// at a layer rig's root where no incoming bone exists.
pub fn select_joint(app: &mut App, layer: LayerId, joint: ElementId) {
    let exists = app.s.timeline().layer(layer).and_then(|l| l.bone_data_at(app.s.frame)).is_some_and(|arm| arm.contains(joint));
    if !exists || !app.s.timeline().layer(layer).is_some_and(|l|l.is_layer_rig_at(app.s.frame)) { return; }
    app.bone_sel = None;
    app.bone_multi.clear();
    app.angle_link_sel = None;
    app.joint_sel = Some((layer, joint));
    app.s.selection.clear();
    if app.s.layer != layer { app.run("layer.select", json!({"layer":layer.0})); }
}

/// Select an independent angle spring. Its two bones stay intact.
pub fn select_link(app: &mut App, layer: LayerId, id: u64) {
    if !app.s.timeline().layer(layer).and_then(|l| l.bone_data_at(app.s.frame)).is_some_and(|arm| arm.angle_links.iter().any(|link| link.id == id)) { return; }
    app.bone_sel = None;
    app.bone_multi.clear();
    app.joint_sel = None;
    app.angle_link_sel = Some((layer, id));
    app.s.selection.clear();
    if app.s.layer != layer { app.run("layer.select", json!({"layer": layer.0})); }
}

/// Ctrl-click toggles a bone without manipulating its animation or the other
/// selected bones. Exactly two bones may be linked by the Properties command.
fn toggle_bone(app: &mut App, layer: LayerId, id: BoneId) {
    let same_layer = app.bone_sel.is_some_and(|current| app.s.timeline().layer(layer).and_then(|l| l.bone_data_at(app.s.frame)).is_some_and(|arm| arm.bone(current).is_some()));
    if !same_layer || app.angle_link_sel.is_some() { app.bone_multi.clear(); }
    if app.bone_multi.is_empty() { if same_layer { if let Some(current) = app.bone_sel { app.bone_multi.push(current); } } }
    if let Some(index) = app.bone_multi.iter().position(|bone| *bone == id) { app.bone_multi.remove(index); }
    else { app.bone_multi.push(id); }
    app.bone_sel = app.bone_multi.last().copied();
    app.joint_sel = None;
    app.angle_link_sel = None;
    app.s.selection.clear();
    if app.s.layer != layer { app.run("layer.select", json!({"layer":layer.0})); }
}

/// An incident bone and which end of it the selected joint occupies. The
/// incoming bone wins so terminal nodes are fully editable; roots use their
/// first outgoing bone.
pub fn joint_handle(arm: &Armature, joint: ElementId) -> Option<(BoneId, bool)> {
    arm.bones.iter().find(|b| b.child == joint).map(|b| (b.id, true))
        .or_else(|| arm.bones.iter().find(|b| b.parent == joint).map(|b| (b.id, false)))
}

/// Authored joint location, independent of the current animated pose.
pub fn joint_rest(arm: &Armature, joint: ElementId) -> Option<Vec2> {
    arm.bones.iter().find(|b| b.child == joint).map(|b| b.tail)
        .or_else(|| arm.bones.iter().find(|b| b.parent == joint).map(|b| b.head))
}

/// A joint-chain draft stays in the UI until the user finishes it. There is
/// no object binding and no document mutation when points are added or dragged.
#[derive(Clone, Debug)]
pub struct BoneDraft {
    pub host: LayerId,
    pub parent: Option<BoneId>,
    /// Continue from any existing node, even an armature root.
    pub start_joint: Option<ElementId>,
    pub joints: Vec<Vec2>,
    pub hover: Vec2,
    pub selected: Option<usize>,
}

fn target_host(app: &App) -> Option<LayerId> {
    let layer = app.s.timeline().layer(app.s.layer)?;
    match layer.kind {
        LayerKind::Normal => Some(layer.id),
        LayerKind::Armature if layer.is_layer_rig() => {
            layer.parent.filter(|p| app.s.timeline().layer(*p).is_some_and(|l| l.kind == LayerKind::Normal))
        },
        _ => None,
    }
}

/// Editing an artwork host with a layer-wide skeleton is allowed exclusively
/// in the rest pose. Locking the artwork also disables all selection/editing,
/// without locking skeleton posing on its separate child layer.
pub fn geometry_editable(app: &App, layer_id: LayerId) -> bool {
    let timeline = app.s.timeline();
    let Some(layer) = timeline.layer(layer_id) else { return false };
    let Some(index) = timeline.layers.iter().position(|layer| layer.id == layer_id) else { return false; };
    if !layer.visible || timeline.hidden_by_folder(index) { return false; }
    if app.s.inherited_effector(layer_id) { return layer.editor_only; }
    if layer.locked || timeline.locked_by_folder(layer_id) { return false; }
    if let Some(skeleton) = timeline.bone_sublayer(layer_id) {
        return skeleton.bone_data_at(app.s.frame).is_none_or(|arm| arm.is_empty() || arm.t_pose);
    }
    layer.kind != LayerKind::Armature
}

fn attraction_grip(at: &BoneAt, radius: f32, tail: bool) -> Vec2 {
    let direction = (at.tail - at.head).normalized();
    let normal = if direction == Vec2::ZERO { Vec2::new(0.0, 1.0) } else { direction.perp() };
    (if tail { at.tail } else { at.head }) + normal * radius
}

fn inner_attraction_grip(at: &BoneAt, radius: f32, tail: bool) -> Vec2 {
    let center = if tail { at.tail } else { at.head };
    center * 2.0 - attraction_grip(at, radius, tail)
}

pub fn attraction_hit(app: &App, xf: Xf, point: Pos2) -> Option<(BoneId, bool, bool)> {
    let id = app.bone_sel?;
    let shown = shown(app).into_iter().find(|s| !s.locked && s.bones.iter().any(|b| b.id == id))?;
    let layer = app.s.timeline().layer(shown.layer)?;
    let arm = layer.bone_data_at(app.s.frame)?;
    if !layer.is_layer_rig_at(app.s.frame) || !arm.t_pose { return None; }
    let model = arm.bone(id)?;
    let at = shown.bones.iter().find(|b| b.id == id)?;
    [(false, false, model.attraction_head), (true, false, model.attraction_tail),
        (false, true, model.head_inner()), (true, true, model.tail_inner())].into_iter()
        .find_map(|(tail, inner, radius)| (xf.to_screen(if inner { inner_attraction_grip(at, radius, tail) } else { attraction_grip(at, radius, tail) }).distance(point) <= FALLOFF_GRAB).then_some((id, tail, inner)))
}

fn attraction_drag_start(app: &mut App, xf: Xf, point: Pos2) -> Option<Drag> {
    let (bone, tail, inner) = attraction_hit(app, xf, point)?;
    app.s.begin_gesture(tr_noop!("Bone Attraction Radius"));
    Some(Drag::BoneAttraction { bone, tail, inner })
}

/// Only the selected bone exposes its independent falloff grip; this avoids
/// stealing clicks from the unfinished joint chain or unrelated artwork.
pub fn falloff_hit(app: &App, xf: Xf, press: Pos2) -> Option<BoneId> {
    if app.bone_draft.is_some() { return None; }
    if let Some((layer, joint)) = app.joint_sel {
        let rig = app.s.timeline().layer(layer)?;
        let arm = rig.bone_data_at(app.s.frame)?;
        if rig.is_layer_rig_at(app.s.frame) && arm.t_pose {
            let driver = arm.bones.iter().find(|b| b.parent == joint).or_else(|| arm.bones.iter().find(|b| b.child == joint))?.id;
            let center = joint_rest(arm, joint)?;
            let circle = armature::pushup_circles(arm, &[], &anicraft_engine::doc::Pose::default()).into_iter()
                .find(|b| b.id == driver && b.head.distance(center) < 0.1)?;
            let tip = xf.to_screen(falloff_grip(&circle));
            return (tip.distance(press) <= FALLOFF_GRAB).then_some(driver);
        }
        return None;
    }
    let id = app.bone_sel?;
    let bone = shown(app).into_iter().filter(|s| !s.locked).flat_map(|s| s.bones).find(|b| b.id == id)?;
    let from = xf.to_screen(bone.head);
    let tip = xf.to_screen(falloff_grip(&bone));
    (from.distance(press) > FALLOFF_GRAB && tip.distance(press) <= FALLOFF_GRAB).then_some(id)
}

fn falloff_grip(b: &BoneAt) -> Vec2 {
    let along = (b.tail - b.head).normalized();
    let along = if along == Vec2::ZERO { Vec2::new(1.0, 0.0) } else { along };
    b.head + along.perp() * b.pushup_falloff_radius
}

fn volume_grip(circle: &BoneAt) -> Vec2 {
    let tangent = (circle.tail - circle.head).normalized();
    circle.pushup_center + (if tangent == Vec2::ZERO { Vec2::new(1.0, 0.0) } else { tangent }) * circle.pushup_radius
}

fn pushup_radius_hit(app: &App, xf: Xf, press: Pos2) -> Option<(LayerId, ElementId)> {
    let (layer, joint) = app.joint_sel?;
    let rig = app.s.timeline().layer(layer)?;
    let arm = rig.bone_data_at(app.s.frame).filter(|arm| rig.is_layer_rig_at(app.s.frame) && arm.t_pose)?;
    let center = joint_rest(arm, joint)?;
    let circle = armature::pushup_circles(arm, &[], &anicraft_engine::doc::Pose::default()).into_iter()
        .find(|circle| circle.head.distance(center) < 0.1)?;
    (xf.to_screen(volume_grip(&circle)).distance(press) <= FALLOFF_GRAB).then_some((layer, joint))
}

fn pushup_radius_drag_start(app: &mut App, xf: Xf, press: Pos2) -> Option<Drag> {
    let (layer, joint) = pushup_radius_hit(app, xf, press)?;
    app.s.begin_gesture(tr_noop!("Joint Pushup Rest Size"));
    Some(Drag::PushupRadius { layer, joint })
}

fn falloff_drag_start(app: &mut App, xf: Xf, press: Pos2) -> Option<Drag> {
    let bone = falloff_hit(app, xf, press)?;
    app.s.begin_gesture(tr_noop!("Pushup Falloff Radius"));
    Some(Drag::PushupFalloff { bone })
}

/// A dedicated handle keeps joint translation on the disc itself, while
/// rotation stays available in both T-pose and animated modes.
fn joint_rotation_handle(app: &App, xf: Xf) -> Option<(LayerId, ElementId, Pos2)> {
    let (layer, joint) = app.joint_sel?;
    let arm = app.s.timeline().layer(layer)?.bone_data_at(app.s.frame)?;
    if !arm.is_layer_rig() { return None; }
    let center = shown(app).iter().find(|shown| shown.layer == layer)?.bones.iter().find_map(|at| {
        let bone = arm.bone(at.id)?;
        if bone.child == joint { Some(at.tail) }
        else if bone.parent == joint { Some(at.head) }
        else { None }
    })?;
    Some((layer, joint, xf.to_screen(center)))
}

fn joint_rotation_drag_start(app: &mut App, xf: Xf, press: Pos2) -> Option<Drag> {
    let (layer, joint, screen_center) = joint_rotation_handle(app, xf)?;
    if (screen_center + egui::vec2(24.0, 0.0)).distance(press) > 9.0 { return None; }
    let center = xf.to_stage(screen_center);
    let start = xf.to_stage(press);
    app.s.begin_gesture(tr_noop!("Rotate Joint"));
    Some(Drag::JointRotate { layer, joint, pivot: pos2(center.x, center.y), last: pos2(start.x, start.y) })
}

pub fn tpose_joint_drag(app: &mut App, xf: Xf, press: Pos2, subtree: bool) -> Option<Drag> {
    let (layer, joint) = hit_joint(app, xf, press)?;
    let rig = app.s.timeline().layer(layer)?.bone_data_at(app.s.frame)?;
    if !app.s.timeline().layer(layer)?.is_layer_rig_at(app.s.frame) || !rig.t_pose { return None; }
    let (bone, end) = joint_handle(rig, joint)?;
    let rest = joint_rest(rig, joint)?;
    let pressed = xf.to_stage(press);
    let offset = egui::vec2(rest.x - pressed.x, rest.y - pressed.y);
    select_joint(app, layer, joint);
    app.s.begin_gesture(if subtree { tr_noop!("Move Rest Branch") } else { tr_noop!("Edit Rest Joint") });
    Some(Drag::BoneRestJoint { bone, end, subtree, offset })
}

fn rest_bone_drag_start(app: &mut App, xf: Xf, press: Pos2) -> Option<Drag> {
    let (layer, bone, Part::Body) = hit(app, xf, press)? else { return None; };
    let l = app.s.timeline().layer(layer)?;
    let rig = l.bone_data_at(app.s.frame)?;
    if !rig.is_layer_rig() || !rig.t_pose || l.keyframe_starting_at(app.s.frame).is_none() { return None; }
    let head = rig.bone(bone)?.head;
    let cursor = xf.to_stage(press);
    select(app, layer, Some(bone));
    app.s.begin_gesture(tr_noop!("Rotate Rest Bone"));
    Some(Drag::BoneRestRotate { bone, pivot: pos2(head.x, head.y), last: pos2(cursor.x, cursor.y) })
}

fn legacy_drag_start(app: &mut App, xf: Xf, press: Pos2) -> Drag {
    if let Some(d) = falloff_drag_start(app, xf, press) { return d; }
    if let Some((layer, parent, Part::End)) = hit(app, xf, press) {
        let Some(bone) = app.s.timeline().layer(layer).and_then(|l| l.bone_data_at(app.s.frame)).and_then(|arm| arm.bone(parent)) else { return Drag::None; };
        let Some(at) = shown(app).into_iter().find(|s| s.layer == layer).and_then(|s| s.bones.into_iter().find(|b| b.id == parent)) else { return Drag::None; };
        let head = pos2(at.tail.x, at.tail.y);
        if let Some(native) = bone.native {
            let Some(curve) = app.s.doc.native_object(native).and_then(|o| o.anchors.iter().find(|a| a.bone == parent)).map(|a| a.curve) else { return Drag::None; };
            return Drag::NativeBone { native, curve, parent: Some(parent), head, cur: head };
        }
        return Drag::Bone { from: bone.child, parent: Some(parent), head, cur: head };
    }
    let point = xf.to_stage(press);
    let head = pos2(point.x, point.y);
    let native_hit = crate::native_tool::hit_curve(app, press, |p| xf.to_screen(p)).map(|(n,c,_)| (n,c))
        .or_else(|| crate::native_tool::hit_fill(app, press, |p| xf.to_screen(p)));
    if let Some((native, curve)) = native_hit {
        let owner = app.s.doc.native_object(native).map(|o| o.owner);
        let layer = match owner {
            Some(anicraft_engine::doc::NativeOwner::Layer(layer)) => Some(layer),
            Some(anicraft_engine::doc::NativeOwner::Symbol(_)) => Some(app.s.layer),
            None => None,
        };
        if layer.and_then(|id| app.s.timeline().layer(id)).is_some_and(|l| legacy_artwork(app, l) && !l.locked && !app.s.timeline().locked_by_folder(l.id)) {
            return Drag::NativeBone { native, curve, parent: None, head, cur: head };
        }
        return Drag::None;
    }
    if let Some((_, from)) = item_at(app, point, 3.0 / xf.zoom.max(1e-3), None, |l,e| rig_target(app,l,e)) {
        return Drag::Bone { from, parent: None, head, cur: head };
    }
    Drag::None
}

pub fn drag_start(app: &mut App, xf: Xf, press: Pos2, subtree: bool) -> Drag {
    if !modern_active(app) { return legacy_drag_start(app, xf, press); }
    // Draft handles take priority over the underlying completed rig. Moving a
    // draft joint must never rewrite the rest bind of an existing joint.
    if let Some(draft) = &app.bone_draft {
        if let Some(index) = draft.joints.iter().enumerate().rev().find_map(|(i, p)|
            (xf.to_screen(*p).distance(press) <= GRAB_END && !(i == 0 && (draft.parent.is_some() || draft.start_joint.is_some()))).then_some(i)) {
            return Drag::BoneDraftJoint { index };
        }
        return Drag::None;
    }
    if subtree && let Some(d) = tpose_joint_drag(app, xf, press, true) { return d; }
    if let Some(d) = joint_rotation_drag_start(app, xf, press) { return d; }
    if let Some(d) = attraction_drag_start(app, xf, press) { return d; }
    if let Some(d) = pushup_radius_drag_start(app, xf, press) { return d; }
    if let Some(d) = falloff_drag_start(app, xf, press) { return d; }
    if let Some(d) = tpose_joint_drag(app, xf, press, false) { return d; }
    if let Some(d) = rest_bone_drag_start(app, xf, press) { return d; }
    Drag::None
}

/// Place the next joint with a click. A bone tip can be selected first, then
/// construction continues from its saved rest joint on the next click.
pub fn draft_click(app: &mut App, xf: Xf, screen: Pos2) {
    if !modern_active(app) { click(app, xf, screen, false); return; }
    if falloff_hit(app, xf, screen).is_some() || attraction_hit(app, xf, screen).is_some() || pushup_radius_hit(app, xf, screen).is_some() { return; }
    let point = xf.to_stage(screen);
    if !point.x.is_finite() || !point.y.is_finite() { return; }
    if let Some(draft) = &mut app.bone_draft {
        if let Some(index) = draft.joints.iter().enumerate().rev().find_map(|(i,p)| (xf.to_screen(*p).distance(screen) <= GRAB_END).then_some(i)) {
            draft.selected = Some(index);
            return;
        }
        if draft.joints.len() >= armature::MAX_BONES + 1 { return; }
        if draft.joints.last().is_some_and(|p| p.distance(point) < 0.001) { return; }
        draft.joints.push(point);
        draft.hover = point;
        draft.selected = Some(draft.joints.len() - 1);
        return;
    }
    // Selecting a completed joint is not itself a construction click.
    if let Some(target) = pick(app, xf, screen) {
        match target {
            RigPick::Joint(layer, node) => select_joint(app, layer, node),
            RigPick::Bone(layer, bone) => select(app, layer, Some(bone)),
            RigPick::AngleLink(layer, id) => select_link(app, layer, id),
        }
        return;
    }
    let Some(host) = target_host(app) else {
        app.status_ok(tr!("Select an artwork layer, or its Bones sublayer, to construct an armature."));
        return;
    };
    let rig = app.s.timeline().bone_sublayer(host).and_then(|l| l.bone_data_at(app.s.frame));
    let start_joint = app.joint_sel.and_then(|(layer, joint)| {
        app.s.timeline().bone_sublayer(host).filter(|l| l.id == layer)
            .and_then(|l| l.bone_data_at(app.s.frame)).filter(|a| a.contains(joint)).map(|_| joint)
    });
    let parent = if start_joint.is_some() { None } else {
        app.bone_sel.and_then(|id| rig.and_then(|a| a.bone(id).filter(|b| b.layer_joint).map(|b| (id, b.tail))))
    };
    let mut joints = Vec::new();
    if let Some(at) = start_joint.and_then(|joint| rig.and_then(|a| joint_rest(a, joint))) { joints.push(at); }
    else if let Some((_, at)) = parent { joints.push(at); }
    if joints.last().is_none_or(|p| p.distance(point) > 0.001) { joints.push(point); }
    let selected = joints.len().checked_sub(1);
    app.bone_draft = Some(BoneDraft { host, parent: parent.map(|p| p.0), start_joint, joints, hover: point, selected });
}

/// Keep the pending endpoint live under the pointer without changing any binding.
pub fn hover(app: &mut App, point: Pos2) {
    if let Some(draft) = &mut app.bone_draft { draft.hover = Vec2::new(point.x, point.y); }
}

pub fn draft_move(app: &mut App, index: usize, point: Vec2) {
    if let Some(draft) = &mut app.bone_draft {
        if index == 0 && (draft.parent.is_some() || draft.start_joint.is_some()) { return; }
        if point.x.is_finite() && point.y.is_finite() && let Some(j) = draft.joints.get_mut(index) {
            *j = point;
            draft.selected = Some(index);
        }
    }
}

/// Commit exactly once, leaving all artwork on the host layer. A failed write
/// leaves the draft available for editing/correction.
pub fn finish_draft(app: &mut App) -> bool {
    let Some(draft) = app.bone_draft.take() else { return false; };
    if draft.joints.len() < 2 {
        // A solitary start joint is an incomplete draft, not an error. Esc,
        // Enter or a tool switch must still leave the creation tool.
        app.status_ok(tr!("Bone construction finished; no complete segment was created."));
        return true;
    }
    let points: Vec<[f32;2]> = draft.joints.iter().map(|p| [p.x,p.y]).collect();
    let params = json!({"layer":draft.host.0,"parent":draft.parent.map(|b|b.0),"start_joint":draft.start_joint.map(|j|j.0),"joints":points});
    if let Some(result) = app.run("bone.layer_chain", params) {
        added(app, &result, tr!("Bone chain created on its own child layer. Every shape and Native NURBS curve on the parent deforms; symbols follow the bone nearest their origin. {undo} to undo.", undo = app.undo_key()));
        true
    } else {
        app.bone_draft = Some(draft);
        app.status_err(tr!("The bone chain could not be finished. The draft was kept so you can try again."));
        false
    }
}

/// What kind of element `id` is at the playhead: `Some(true)` a shape, `Some(false)` a symbol
/// instance, `None` neither (a joint node inside a shape is no element).
fn is_shape(app: &App, id: ElementId) -> Option<bool> {
    app.s.timeline().layers.iter().find_map(|l| {
        let (_, els) = evaluate_layer_elements(l, app.s.frame)?;
        els.iter().find(|e| e.id == id).and_then(|e| match e.kind {
            ElementKind::Shape(_) => Some(true),
            ElementKind::Symbol { .. } => Some(false),
            _ => None,
        })
    })
}

/// Selects the new bone a command made and says what to do next.
fn added(app: &mut App, v: &serde_json::Value, hint: String) {
    let (layer, bone) = (LayerId(v["layer"].as_u64().unwrap_or(0)), v["bone"].as_u64().map(BoneId));
    select(app, layer, bone);
    app.status_ok(hint);
}

/// Ends a Bone tool drag that began on `from` (an instance, a shape, or with `parent` the end
/// of that bone) at joint `head`: the bone goes to the instance or shape under the release, or
/// stays inside the shape it began in. Instances and shapes mix in one armature (ADR 0098):
///
/// * from an instance (or the end of a bone that moves one): the bone moves the instance or
///   shape it is released over;
/// * from inside a shape: the bone is drawn inside it, ending where it is released;
/// * from the end of a bone inside a shape, or of a bone that ends on a shape: released over a
///   symbol instance that is in no armature yet, the bone carries that instance; anywhere else
///   it continues inside the shape.
pub fn drag_end(app: &mut App, xf: Xf, from: ElementId, parent: Option<BoneId>, head: Pos2, cur: Pos2) {
    let tail = Vec2::new(cur.x, cur.y);
    if modern_active(app) || tail.distance(Vec2::new(head.x, head.y)) < 1.0 { return; }
    let slop = 3.0 / xf.zoom.max(1e-3);
    let undo = app.undo_key();
    // Whether the bone can go on inside a shape: it began in one, or on the end of a bone that
    // is inside one or ends on one.
    let node = parent.is_some() && is_shape(app, from).is_none();
    let shape = node || is_shape(app, from) == Some(true);
    let inside_hint = tr!("Added a bone inside the shape; its points follow the nearest bones. Drag a bone with the Selection tool to bend it, or adjust the points with the Bind tool. {undo} to undo.", undo = undo);
    if shape {
        // An instance on a normal layer under the release joins the armature on this bone.
        let free = |l: &Layer, e: &Element| l.kind == LayerKind::Normal && matches!(e.kind, ElementKind::Symbol { .. });
        if let Some(p) = parent
            && let Some((_, to)) = item_at(app, tail, slop, Some(from), |_, e| matches!(e.kind, ElementKind::Symbol { .. } | ElementKind::Shape(_))).filter(|(l, id)| app.s.timeline().layer(*l).is_some_and(|l| evaluate_layer_elements(l, app.s.frame).is_some_and(|(_, els)| els.iter().any(|e| e.id == *id && free(l, e)))))
        {
            if let Some(v) = app.run("bone.add", json!({"parent": p.0, "to": to.0, "tail": [tail.x, tail.y]})) {
                added(app, &v, tr!("Added a bone from the shape to the instance: it follows the shape's bones. Drag bones or the instance with the Selection tool to pose them together. {undo} to undo.", undo = undo));
            }
            return;
        }
        let p = match parent {
            Some(b) => json!({"parent": b.0, "tail": [tail.x, tail.y]}),
            None => json!({"shape": from.0, "head": [head.x, head.y], "tail": [tail.x, tail.y]}),
        };
        if let Some(v) = app.run("bone.add_in_shape", p) {
            added(app, &v, inside_hint);
        }
        return;
    }
    let Some((_, to)) = item_at(app, tail, slop, Some(from), |_, e| matches!(e.kind, ElementKind::Symbol { .. } | ElementKind::Shape(_))) else {
        app.status_ok(tr!("A bone ends on another symbol instance or a shape: release over the one it should move."));
        return;
    };
    let p = match parent {
        Some(b) => json!({"parent": b.0, "to": to.0, "tail": [tail.x, tail.y]}),
        None => json!({"from": from.0, "to": to.0, "head": [head.x, head.y], "tail": [tail.x, tail.y]}),
    };
    if let Some(v) = app.run("bone.add", p) {
        let hint = if is_shape(app, to) == Some(true) {
            tr!("Added a bone to the shape: it moves as a whole. Drag from this bone's end inside the shape to give it bones of its own. {undo} to undo.", undo = undo)
        } else {
            tr!("Added a bone. Drag a bone or an instance with the Selection tool to pose the armature. {undo} to undo.", undo = undo)
        };
        added(app, &v, hint);
    }
}

/// Draw a real bone with a virtual joint chain on the NURBS owner. The engine validates
/// the curve and binds the nearest authored main anchor; no Shape is inserted.
pub fn native_drag_end(app: &mut App, native: u64, curve: u64, parent: Option<BoneId>, head: Pos2, cur: Pos2) {
    if modern_active(app) || head.distance(cur) < 1.0 { return; }
    let undo = app.undo_key();
    if let Some(result) = app.run("bone.add_native", json!({"native": native, "curve": curve, "parent": parent.map(|id| id.0), "head": [head.x, head.y], "tail": [cur.x, cur.y]})) {
        added(app, &result, tr!("Added a native NURBS bone and bound its main control anchor. Drag its end to continue the chain; use Selection to pose it on the Timeline. {undo} to undo.", undo = undo));
    }
}

/// A Bone tool click: picks the bone there (or none).
pub fn click(app: &mut App, xf: Xf, p: Pos2, ctrl: bool) {
    match pick(app, xf, p) {
        Some(RigPick::Joint(layer, id)) => select_joint(app, layer, id),
        Some(RigPick::Bone(layer, id)) if ctrl => toggle_bone(app, layer, id),
        Some(RigPick::Bone(layer, id)) => select(app, layer, Some(id)),
        Some(RigPick::AngleLink(layer, id)) => select_link(app, layer, id),
        None => { app.bone_sel = None; app.bone_multi.clear(); app.angle_link_sel = None; app.joint_sel = None; }
    }
}

/// Inspect geodesic weights with the modern Bind tool, selecting the bone or
/// independent joint without touching the old per-shape Skin weight editor.
pub fn click_modern_bind(app: &mut App, xf: Xf, p: Pos2) {
    match pick(app, xf, p) {
        Some(RigPick::Bone(layer, bone)) if app.s.timeline().layer(layer).is_some_and(Layer::is_layer_rig) => select(app, layer, Some(bone)),
        Some(RigPick::Joint(layer, joint)) if app.s.timeline().layer(layer).is_some_and(Layer::is_layer_rig) => select_joint(app, layer, joint),
        Some(RigPick::AngleLink(layer, id)) if app.s.timeline().layer(layer).is_some_and(Layer::is_layer_rig) => select_link(app, layer, id),
        _ => { app.bone_sel = None; app.bone_multi.clear(); app.angle_link_sel = None; app.joint_sel = None; }
    }
}

/// A Selection tool drag starting at screen point `press` on an armature: posing (on a bone, or
/// an instance a bone moves) or moving the whole armature (on its root). `None` when the press
/// isn't on an armature.
pub fn select_drag_start(app: &mut App, xf: Xf, press: Pos2) -> Option<Drag> {
    if hit_angle_link(app, xf, press).is_some() { return Some(Drag::None); }
    if let Some(d) = joint_rotation_drag_start(app, xf, press) { return Some(d); }
    if let Some(d) = attraction_drag_start(app, xf, press) { return Some(d); }
    if let Some(d) = pushup_radius_drag_start(app, xf, press) { return Some(d); }
    if let Some(d) = falloff_drag_start(app, xf, press) { return Some(d); }
    if let Some(d) = tpose_joint_drag(app, xf, press, false) { return Some(d); }
    if let Some((layer, joint)) = hit_joint(app, xf, press) {
        let rig = app.s.timeline().layer(layer).and_then(|l| l.bone_data_at(app.s.frame))?;
        let modern = rig.is_layer_rig() && !rig.t_pose;
        let pinned = rig.joint_pinned(joint);
        let world = shown(app).iter().find(|s| s.layer == layer).and_then(|s| {
            s.bones.iter().find_map(|at| {
                let bone = rig.bone(at.id)?;
                if bone.child == joint { Some(at.tail) } else if bone.parent == joint { Some(at.head) } else { None }
            })
        });
        select_joint(app, layer, joint);
        if !modern || pinned { return Some(Drag::None); }
        let Some(world) = world else { return Some(Drag::None); };
        let pressed = xf.to_stage(press);
        app.s.begin_gesture(tr_noop!("Pose Joint"));
        return Some(Drag::JointPose { layer, joint, offset: egui::vec2(world.x - pressed.x, world.y - pressed.y) });
    }
    if let Some(d) = rest_bone_drag_start(app, xf, press) { return Some(d); }
    // In LayerRig animation mode, the body rotates only that bone. It must
    // not be passed to bone.solve, which would pull its end with IK instead.
    if let Some((layer, bone, Part::Body)) = hit(app, xf, press) {
        let rig = app.s.timeline().layer(layer).and_then(|l| l.bone_data_at(app.s.frame))?;
        if rig.is_layer_rig() {
            let can_rotate = !rig.t_pose && !armature::movable_chain(rig, bone).is_empty();
            let head = shown(app).iter().find(|s| s.layer == layer)
                .and_then(|s| s.bones.iter().find(|at| at.id == bone).map(|at| at.head));
            select(app, layer, Some(bone));
            if !can_rotate { return Some(Drag::None); }
            let Some(head) = head else { return Some(Drag::None); };
            let cursor = xf.to_stage(press);
            app.s.begin_gesture(tr_noop!("Rotate Bone"));
            return Some(Drag::BoneRotate { bone, pivot: pos2(head.x, head.y), last: pos2(cursor.x, cursor.y) });
        }
    }
    let sp = xf.to_stage(press);
    let tl = app.s.timeline();
    let (layer, bone, local) = match hit(app, xf, press) {
        Some((layer, id, Part::End)) => (layer, Some(id), None),
        // Along a bone: the point grabbed follows the pointer (pulling the bone's end there would
        // make the chain jump, #239); on the joint a root's bone starts at, the armature moves.
        Some((layer, id, Part::Body)) => {
            let l = tl.layer(layer)?;
            let arm = l.bone_data_at(app.s.frame)?;
            let (_, els) = evaluate_layer_elements(l, app.s.frame)?;
            let pose = armature::pose_at(l, app.s.frame).unwrap_or_default();
            let from_root = arm.bone(id).is_some_and(|b| arm.bone_into(b.parent).is_none());
            let at_head = armature::bones_at(arm, &els, &pose).iter().find(|b| b.id == id).is_some_and(|b| xf.to_screen(b.head).distance(press) <= GRAB_END);
            if from_root && at_head {
                (layer, None, None)
            } else {
                (layer, Some(id), armature::grab_point(arm, &els, &pose, id, sp))
            }
        }
        None => {
            let (layer, el) = item_at(app, sp, 3.0 / xf.zoom.max(1e-3), None, |l,e| rig_target(app,l,e)).filter(|(l, _)| tl.layer(*l).is_some_and(|l| l.kind == LayerKind::Armature))?;
            let l = tl.layer(layer)?;
            let into = l.bone_data_at(app.s.frame).and_then(|a| a.bone_into(el)).map(|b| b.id);
            // The point grabbed, in the instance's own space: it follows the pointer.
            let w = evaluate_layer_elements(l, app.s.frame).and_then(|(_, els)| els.iter().find(|e| e.id == el).map(|e| e.transform))?;
            (layer, into, w.inverse().map(|m| m.apply(sp)))
        }
    };
    match bone {
        Some(id) => {
            select(app, layer, Some(id));
            let arm = app.s.timeline().layer(layer).and_then(|l| l.bone_data_at(app.s.frame).cloned()).map(std::sync::Arc::new)?;
            if armature::movable_chain(&arm, id).is_empty() {
                app.status_ok(tr!("That bone is pinned (or hangs from a pinned bone): unpin it in Properties to drag it."));
                return Some(Drag::None);
            }
            app.s.begin_gesture(tr_noop!("Pose Armature"));
            let local = local.or_else(|| arm.bone(id).map(|b| b.tail)).unwrap_or(Vec2::new(0.0, 0.0));
            Some(Drag::BonePose { bone: id, local: pos2(local.x, local.y) })
        }
        None => {
            select(app, layer, None);
            app.run("layer.select", json!({"layer": layer.0}));
            app.s.begin_gesture(tr_noop!("Move Armature"));
            Some(Drag::ArmatureMove { layer, last: pos2(sp.x, sp.y) })
        }
    }
}

/// Continues a pose or armature drag to stage point `c`.
pub fn drag_to(app: &mut App, drag: &mut Drag, c: Pos2) {
    match drag {
        Drag::JointPose { layer, joint, offset } => {
            app.run("bone.move_joint", json!({"layer":layer.0,"joint":joint.0,"x":c.x + offset.x,"y":c.y + offset.y}));
        }
        Drag::JointRotate { layer, joint, pivot, last } => {
            let previous = *last - *pivot;
            let next = c - *pivot;
            if previous.length_sq() > 1e-6 && next.length_sq() > 1e-6 {
                let delta = (previous.x * next.y - previous.y * next.x).atan2(previous.dot(next));
                if delta.is_finite() && delta.abs() > 1e-7 {
                    app.run("bone.rotate_joint", json!({"layer":layer.0,"joint":joint.0,"rotate_by":delta.to_degrees()}));
                }
            }
            *last = c;
        }
        Drag::BoneRestRotate { bone, pivot, last } => {
            let previous = *last - *pivot;
            let next = c - *pivot;
            if previous.length_sq() > 1e-6 && next.length_sq() > 1e-6 {
                let delta = (previous.x * next.y - previous.y * next.x).atan2(previous.dot(next));
                if delta.is_finite() && delta.abs() > 1e-7 && app.run("bone.rotate_rest_branch", json!({"bone":bone.0,"rotate_by":delta.to_degrees()})).is_some() { *last = c; }
            }
        }
        Drag::BoneRotate { bone, pivot, last } => {
            let previous = *last - *pivot;
            let next = c - *pivot;
            if previous.length_sq() > 1e-6 && next.length_sq() > 1e-6 {
                let delta = (previous.x * next.y - previous.y * next.x).atan2(previous.dot(next));
                if delta.is_finite() && delta.abs() > 1e-7 {
                    app.run("bone.pose", json!({"bone":bone.0,"rotate_by":delta.to_degrees()}));
                }
            }
            *last = c;
        }
        Drag::BonePose { bone, local } => {
            app.run("bone.solve", json!({"bone": bone.0, "x": c.x, "y": c.y, "local": [local.x, local.y]}));
        }
        Drag::ArmatureMove { layer, last } => {
            let d = c - *last;
            if d.length_sq() > 0.0 {
                *last = c;
                app.run("bone.pose", json!({"layer": layer.0, "dx": d.x, "dy": d.y}));
            }
        }
        Drag::Bone { cur, .. } | Drag::NativeBone { cur, .. } => *cur = c,
        Drag::BoneDraftJoint { index } => draft_move(app, *index, Vec2::new(c.x, c.y)),
        Drag::BoneRestJoint { bone, end, subtree, offset } => {
            app.run("bone.set_joint_rest", json!({"bone":bone.0,"end":*end,"subtree":*subtree,"point":[c.x + offset.x,c.y + offset.y]}));
        },
        Drag::PushupFalloff { bone } => {
            if let Some((layer, joint)) = app.joint_sel {
                if let Some(arm) = app.s.timeline().layer(layer).and_then(|l| l.bone_data_at(app.s.frame)) {
                    if let Some(center) = joint_rest(arm, joint) {
                        let radius = (Vec2::new(c.x, c.y) - center).length().clamp(1.0, armature::MAX_PUSHUP_RADIUS);
                        app.run("bone.set_pushup", json!({"joint":joint.0,"layer":layer.0,"falloff_radius":radius}));
                    }
                }
            } else if let Some(b) = shown(app).into_iter().flat_map(|s| s.bones).find(|b| b.id == *bone) {
                let radius = (Vec2::new(c.x, c.y) - b.head).length().clamp(1.0, armature::MAX_PUSHUP_RADIUS);
                app.run("bone.set_pushup", json!({"bone": bone.0, "falloff_radius": radius}));
            }
        }
        Drag::PushupRadius { layer, joint } => {
            if let Some(arm) = app.s.timeline().layer(*layer).and_then(|l| l.bone_data_at(app.s.frame)) {
                if let Some(center) = joint_rest(arm, *joint) {
                    let radius = (Vec2::new(c.x, c.y) - center).length().clamp(1.0, armature::MAX_PUSHUP_RADIUS);
                    app.run("bone.set_pushup", json!({"joint":joint.0,"layer":layer.0,"radius":radius}));
                }
            }
        }
        Drag::BoneAttraction { bone, tail, inner } => {
            if let Some(at) = shown(app).into_iter().flat_map(|s| s.bones).find(|b| b.id == *bone) {
                let center = if *tail { at.tail } else { at.head };
                let radius = (Vec2::new(c.x, c.y) - center).length().clamp(1.0, armature::MAX_PUSHUP_RADIUS);
                let args = match (*tail, *inner) {
                    (false, false) => json!({"bone":bone.0,"head":radius}),
                    (true, false) => json!({"bone":bone.0,"tail":radius}),
                    (false, true) => json!({"bone":bone.0,"head_inner":radius}),
                    (true, true) => json!({"bone":bone.0,"tail_inner":radius}),
                };
                app.run("bone.set_attraction", args);
            }
        }
        _ => {}
    }
}

/// Clockwise order of outgoing bones about their shared parent. A sibling
/// without another sibling is deliberately a no-op, never a wrap to itself.
fn sibling_bone(arm: &Armature, bone: BoneId, direction: Key) -> Option<BoneId> {
    let b = arm.bone(bone)?;
    let mut siblings: Vec<_> = arm.bones.iter().filter(|other| other.parent == b.parent).collect();
    if siblings.len() < 2 { return None; }
    siblings.sort_by(|a, b| {
        let angle = |b: &&armature::Bone| (b.tail.y - b.head.y).atan2(b.tail.x - b.head.x);
        angle(a).total_cmp(&angle(b)).then_with(|| a.id.cmp(&b.id))
    });
    let index = siblings.iter().position(|other| other.id == bone)?;
    let next = match direction {
        Key::ArrowRight => (index + 1) % siblings.len(),
        Key::ArrowLeft => (index + siblings.len() - 1) % siblings.len(),
        _ => return None,
    };
    Some(siblings[next].id)
}

/// A selected bone's vertical arrows select its two *joint nodes* rather than
/// different bones. Horizontal arrows stay on bone siblings.
fn bone_navigation(arm: &Armature, bone: BoneId, direction: Key) -> Option<RigNode> {
    let b = arm.bone(bone)?;
    if !arm.is_layer_rig() {
        return match direction {
            Key::ArrowUp => arm.bone_into(b.parent).map(|p| RigNode::Bone(p.id)),
            Key::ArrowDown => arm.bones.iter().find(|child| child.parent == b.child).map(|child| RigNode::Bone(child.id)),
            Key::ArrowLeft | Key::ArrowRight => sibling_bone(arm, bone, direction).map(RigNode::Bone),
            _ => None,
        };
    }
    match direction {
        Key::ArrowUp => Some(RigNode::Joint(b.child)),
        Key::ArrowDown => Some(RigNode::Joint(b.parent)),
        Key::ArrowRight | Key::ArrowLeft => sibling_bone(arm, bone, direction).map(RigNode::Bone),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RigNode { Joint(ElementId), Bone(BoneId) }

/// Once a joint is selected, all arrows stay within the joint hierarchy.
/// Down selects the first outgoing child in clockwise order; left/right move
/// around siblings with the same parent. Root has no parent or siblings.
fn joint_navigation(arm: &Armature, node: ElementId, direction: Key) -> Option<ElementId> {
    match direction {
        Key::ArrowUp => arm.bone_into(node).map(|b| b.parent),
        Key::ArrowDown => {
            let mut children: Vec<_> = arm.bones.iter().filter(|b| b.parent == node).collect();
            children.sort_by(|a, b| {
                (a.tail.y-a.head.y).atan2(a.tail.x-a.head.x)
                    .total_cmp(&(b.tail.y-b.head.y).atan2(b.tail.x-b.head.x)).then_with(|| a.id.cmp(&b.id))
            });
            children.first().map(|b| b.child)
        },
        Key::ArrowRight | Key::ArrowLeft => {
            let incoming = arm.bone_into(node)?;
            sibling_bone(arm, incoming.id, direction).and_then(|id| arm.bone(id).map(|b| b.child))
        },
        _ => None,
    }
}

fn navigate(app: &mut App, direction: Key) -> bool {
    if let Some((layer, node)) = app.joint_sel {
        let next = app.s.timeline().layer(layer).and_then(|l| l.bone_data_at(app.s.frame))
            .and_then(|arm| joint_navigation(arm, node, direction));
        if let Some(next) = next { select_joint(app, layer, next); return true; }
        return false;
    }
    let Some(id) = app.bone_sel else { return false; };
    let result = app.s.timeline().layers.iter().find_map(|l| l.bone_data_at(app.s.frame)
        .and_then(|arm| arm.bone(id).and_then(|_| bone_navigation(arm, id, direction))).map(|node| (l.id, node)));
    match result {
        Some((layer, RigNode::Joint(node))) => { select_joint(app, layer, node); true },
        Some((layer, RigNode::Bone(bone))) => { select(app, layer, Some(bone)); true },
        None => false,
    }
}

/// With an active bone or joint selection, consume arrows before the global
/// stage nudge and timeline handlers. Keep selection unchanged at leaf/root.
pub fn consume_keys(app: &mut App, ctx: &egui::Context) {
    if !matches!(app.tool, Tool::Bone | Tool::Bind | Tool::Select) { return; }
    let take = |k: Key| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
    if app.tool == Tool::Bone && app.bone_draft.is_some() {
        if take(Key::Enter) || take(Key::Escape) {
            if finish_draft(app) { app.tool = Tool::Select; }
        } else if take(Key::Delete) || take(Key::Backspace) {
            if let Some(draft) = &mut app.bone_draft {
                draft.joints.pop();
                draft.selected = draft.joints.len().checked_sub(1);
            }
        }
        return;
    }
    if app.bone_sel.is_none() && app.joint_sel.is_none() && app.angle_link_sel.is_none() { return; }
    if app.angle_link_sel.is_some() {
        if take(Key::Escape) { app.angle_link_sel = None; }
        else if (take(Key::Delete) || take(Key::Backspace)) && let Some((_, id)) = app.angle_link_sel {
            app.request("bone.angle_link_remove", json!({"id":id}));
        }
        return;
    }
    for direction in [Key::ArrowUp, Key::ArrowDown, Key::ArrowRight, Key::ArrowLeft] {
        if take(direction) { navigate(app, direction); return; }
    }
    if take(Key::Escape) {
        app.bone_sel = None;
        app.bone_multi.clear();
        app.angle_link_sel = None;
        app.joint_sel = None;
    } else if app.bone_sel.is_some() && (take(Key::Delete) || take(Key::Backspace)) {
        if let Some(id) = app.bone_sel { app.request("bone.remove", json!({"bone": id.0})); }
    }
}

/// Drop selections whose bones/joints no longer exist.
pub fn upkeep(app: &mut App) {
    // Do not silently throw away a draft on a transient tool change.
    // Explicit commits are performed by the Stage, key handler and toolbar.
    if app.bone_draft.as_ref().is_some_and(|draft| app.s.timeline().layer(draft.host).is_none()) { app.bone_draft = None; }
    let tl = app.s.timeline();
    // A locked armature must lose its selection immediately. Its guides may
    // remain visible, but must never keep a stale selected joint/bone.
    let system = app.prefs.bone_system;
    let filter_system = matches!(app.tool, Tool::Bone | Tool::Bind);
    let visible = |id: LayerId| tl.layers.iter().position(|layer| layer.id == id).is_some_and(|i| {
        (!filter_system || system.accepts(tl.layers[i].is_layer_rig())) && tl.layers[i].visible && !tl.layers[i].locked && !tl.hidden_by_folder(i) && !tl.locked_by_folder(id)
    });
    if let Some(id) = app.bone_sel {
        if !tl.layers.iter().any(|l| visible(l.id) && l.kind == LayerKind::Armature && l.bone_data_at(app.s.frame).is_some_and(|a| a.bone(id).is_some())) {
            app.bone_sel = None;
        }
    }
    app.bone_multi.retain(|id| tl.layers.iter().any(|l| visible(l.id) && l.bone_data_at(app.s.frame).is_some_and(|arm| arm.bone(*id).is_some())));
    if app.bone_sel.is_none() { app.bone_multi.clear(); }
    if let Some((layer, id)) = app.angle_link_sel {
        if !visible(layer) || !tl.layer(layer).and_then(|l| l.bone_data_at(app.s.frame)).is_some_and(|arm| arm.angle_links.iter().any(|link| link.id == id)) { app.angle_link_sel = None; }
    }
    if let Some((layer, joint)) = app.joint_sel {
        if !visible(layer) || !tl.layer(layer).and_then(|l| l.bone_data_at(app.s.frame)).is_some_and(|arm| arm.contains(joint)) {
            app.joint_sel = None;
        }
    }
}

/// Exact authored key vs the preceding authored key (or neutral rest for the
/// first key). Do not compare evaluated world positions: that would mark every
/// descendant of a moved root and every transient spring/IK correction.
fn key_changes(layer: &Layer, frame: u32) -> (std::collections::HashSet<BoneId>, std::collections::HashSet<ElementId>) {
    let mut bones = std::collections::HashSet::new();
    let mut joints = std::collections::HashSet::new();
    let Some(arm) = layer.bone_data_at(frame).filter(|a| !a.t_pose) else { return (bones, joints); };
    let Some(index) = layer.keyframe_starting_at(frame) else { return (bones, joints); };
    let neutral = armature::Pose::default();
    let now = &layer.keyframes[index].pose;
    let previous = index.checked_sub(1).map_or(&neutral, |i| &layer.keyframes[i].pose);
    let changed = |a: f32, b: f32| (a-b).abs() > 1e-5;
    for bone in &arm.bones {
        let bend = changed(now.angle(bone.id), previous.angle(bone.id));
        let slide = now.slide(bone.id).distance(previous.slide(bone.id)) > 1e-5;
        let (a,n,s) = now.pushup(bone.id);
        let (pa,pn,ps) = previous.pushup(bone.id);
        let push = changed(a,pa) || changed(n,pn) || changed(s,ps);
        if bend || (!bone.layer_joint && (slide || push)) { bones.insert(bone.id); }
        if bend { joints.insert(bone.child); }
        if slide || push { joints.insert(bone.parent); }
        if bone.layer_joint {
            for joint in [bone.parent,bone.child] {
                if changed(now.joint_rotation(arm,joint), previous.joint_rotation(arm,joint)) { joints.insert(joint); }
            }
        }
    }
    (bones,joints)
}

/// A changed controller key is an authored joint edit even when the Bones
/// row itself has no key at this frame. Only compare local keyed transforms.
fn changed_effector_keys(app: &App) -> std::collections::HashSet<ElementId> {
    let mut changed = std::collections::HashSet::new();
    let tl = app.s.timeline();
    let clips: std::collections::HashSet<_> = tl.layers.iter().filter_map(|l| l.bone_data_at(app.s.frame).filter(|a| !a.t_pose))
        .flat_map(|arm| arm.joint_effectors.iter().map(|item| item.clip)).collect();
    if clips.is_empty() { return changed; }
    for layer in &tl.layers {
        let Some(i) = layer.keyframe_starting_at(app.s.frame) else { continue; };
        let Some(prev) = i.checked_sub(1).and_then(|j| layer.keyframes.get(j)) else { continue; };
        for item in layer.keyframes[i].elements.iter().filter(|e| clips.contains(&e.id)) {
            if prev.elements.iter().find(|e| e.id == item.id).is_some_and(|old| {
                old.transform.m.iter().zip(item.transform.m.iter()).any(|(a,b)| (a-b).abs() > 1e-5)
            }) { changed.insert(item.id); }
        }
    }
    changed
}

/// One common action for Properties and the Stage context menu. Only an
/// actual key is editable; never silently rewrite the preceding held key.
fn reset_target(app: &App) -> Option<(serde_json::Value, bool)> {
    if app.s.puppet_child_target().is_some() { return None; }
    let tl = app.s.timeline();
    let ready = |layer: &Layer| !layer.locked && !tl.locked_by_folder(layer.id)
        && layer.keyframe_starting_at(app.s.frame).is_some();
    if let Some((lid,joint)) = app.joint_sel {
        let layer = tl.layer(lid)?;
        let arm = layer.bone_data_at(app.s.frame).filter(|a| a.is_layer_rig() && a.contains(joint))?;
        return Some((json!({"layer":lid.0,"joint":joint.0}), ready(layer) && !arm.t_pose));
    }
    if let Some(id) = app.bone_sel {
        let layer = tl.layers.iter().find(|l| l.bone_data_at(app.s.frame).is_some_and(|a| a.bone(id).is_some()))?;
        let arm = layer.bone_data_at(app.s.frame)?;
        let ids = if app.bone_multi.is_empty() { vec![id.0] } else { app.bone_multi.iter().map(|b| b.0).collect() };
        return Some((json!({"layer":layer.id.0,"bones":ids}), ready(layer) && !arm.t_pose));
    }
    let mut selected = app.s.selection.iter();
    let (lid,clip) = selected.next()?;
    if selected.next().is_some() { return None; }
    let mut owners = tl.layers.iter().filter_map(|l| l.bone_data_at(app.s.frame)).filter(|a| a.joint_effectors.iter().any(|e| e.clip == clip));
    let owner = owners.next()?;
    let unique = owners.next().is_none() && owner.joint_effectors.iter().filter(|e| e.clip == clip).count() == 1;
    Some((json!({"layer":lid.0,"clip":clip.0}), ready(tl.layer(lid)?) && !owner.t_pose && unique))
}

pub struct MirrorPick {
    pub document: u64,
    pub scene: usize,
    pub editing: Vec<anicraft_engine::editing::EditLevel>,
    pub frame: u32,
    pub layer: LayerId,
    pub bone: BoneId,
    pub origin: Vec2,
}

pub fn topology_menu(app: &mut App, ui: &mut egui::Ui) -> bool {
    let Some(id) = app.bone_sel else { return false; };
    let Some((layer, origin, ready)) = app.s.timeline().layers.iter().find_map(|l| {
        let arm = l.bone_data_at(app.s.frame)?;
        let bone = arm.bone(id)?;
        (arm.is_layer_rig() && arm.t_pose).then_some((l.id,bone.head,!l.locked && !app.s.timeline().locked_by_folder(l.id) && l.keyframe_starting_at(app.s.frame).is_some()))
    }) else { return false; };
    let ready = ready && app.s.puppet_child_target().is_none();
    if ui.add_enabled(ready,egui::Button::new(tr!("Split"))).clicked() {
        app.run("bone.split",json!({"bone":id.0})); ui.close();
    }
    if ui.add_enabled(ready,egui::Button::new(tr!("Mirror"))).clicked() {
        app.bone_mirror = Some(MirrorPick { document:app.s.object_document_id,scene:app.s.scene,editing:app.s.editing.clone(),frame:app.s.frame,layer,bone:id,origin });
        app.status_ok(tr!("Choose the second point of the mirror axis. Escape cancels.")); ui.close();
    }
    true
}

pub fn reset_button(app: &mut App, ui: &mut egui::Ui) -> bool {
    let Some((mut params, enabled)) = reset_target(app) else { return false; };
    if app.bone_sel.is_some_and(|id| app.s.timeline().layers.iter().any(|l| l.bone_data_at(app.s.frame).is_some_and(|a| a.t_pose && a.bone(id).is_some()))) { return false; }
    if ui.add_enabled(enabled, egui::Button::new(tr!("Reset to T-pose")))
        .on_hover_text(tr!("Reset this branch and its effectors at the current key. Hold Ctrl to reset only the selected target. Rest geometry and other keys are unchanged.")).clicked() {
        params["subtree"] = json!(!ui.input(|i| i.modifiers.ctrl));
        app.run("bone.reset_pose", params);
        return true;
    }
    false
}

/// The bones of every visible armature, and the bone being drawn.
pub fn draw(app: &App, painter: &egui::Painter, xf: Xf) {
    for &(head, tail, a, b, opacity, width) in &app.s.display_list().clip_bones {
        if opacity > 0.001 {
            wedge_gradient(painter, xf.to_screen(head), xf.to_screen(tail), bone_guide_color(to_color32(a), opacity, false), bone_guide_color(to_color32(b), opacity, false), false, width);
        }
    }
    draw_tpose_onion(app, painter, xf);
    draw_selected_weights(app, painter, xf);
    draw_joint_pushup_coverage(app, painter, xf);
    let tool = matches!(app.tool, Tool::Bone | Tool::Bind | Tool::Select);
    // One evaluated skeleton for the whole paint pass. In particular, do not
    // resolve clip effectors/IK again for springs and joint selection rings.
    let visible = shown(app);
    let effector_changes = changed_effector_keys(app);
    let changes: std::collections::HashMap<_,_> = visible.iter().filter_map(|s| {
        let layer = app.s.timeline().layer(s.layer)?;
        let (bones,mut joints) = key_changes(layer,app.s.frame);
        if let Some(arm) = layer.bone_data_at(app.s.frame).filter(|a| !a.t_pose) {
            joints.extend(arm.joint_effectors.iter().filter(|e| effector_changes.contains(&e.clip)).map(|e| e.joint));
        }
        Some((s.layer,(bones,joints)))
    }).collect();
    for s in visible.iter().filter(|s| s.opacity > 0.001) {
        for b in &s.bones {
            let picked = app.bone_sel == Some(b.id) || app.bone_multi.contains(&b.id);
            let arm = app.s.timeline().layer(s.layer).and_then(|l| l.bone_data_at(app.s.frame));
            let model = arm.and_then(|arm| arm.bone(b.id));
            let modern = arm.is_some_and(|arm| arm.is_layer_rig());
            let head = if modern { model.and_then(|m| arm.and_then(|a| a.joint_color(m.parent))) }
                else { model.and_then(|m| m.color) };
            let tail = if modern { model.and_then(|m| arm.and_then(|a| a.joint_color(m.child))) }
                else { head };
            let mut head_color = head.map(to_color32).unwrap_or(s.color);
            let mut tail_color = tail.map(to_color32).unwrap_or(s.color);
            if !tool || s.locked { head_color = head_color.gamma_multiply(0.5); tail_color = tail_color.gamma_multiply(0.5); }
            head_color = bone_guide_color(head_color, s.opacity, picked);
            tail_color = bone_guide_color(tail_color, s.opacity, picked);
            let keyed = changes.get(&s.layer).is_some_and(|(bones,_)| bones.contains(&b.id));
            wedge_gradient(painter, xf.to_screen(b.head), xf.to_screen(b.tail), head_color, tail_color, picked, s.width * if keyed { 1.5 } else { 1.0 });
            if picked && !modern && matches!(app.tool, Tool::Bone | Tool::Select) {
                pushup_rings(painter, xf, b, head_color);
            }
            if picked && modern && arm.is_some_and(|a| a.t_pose) {
                if let Some(model) = model { attraction_rings(painter, xf, b, model.head_inner(), model.attraction_head, model.tail_inner(), model.attraction_tail, head_color, tail_color); }
            }
        }
    }
    // Minimal arcs between each connected pair, rather than large circular icons.
    for shown in visible.iter().filter(|shown| shown.opacity > 0.001) {
        let Some(arm) = app.s.timeline().layer(shown.layer).and_then(|layer| layer.bone_data_at(app.s.frame)) else { continue };
        for (index, link) in arm.angle_links.iter().enumerate() {
            let Some(curve) = spring_arc(arm, &shown.bones, link, index, xf) else { continue };
            let picked = app.angle_link_sel == Some((shown.layer, link.id));
            let first = spring_bone_color(arm, link.first, shown.color);
            let second = spring_bone_color(arm, link.second, shown.color);
            let (start, end) = (bone_guide_color(first, shown.opacity, picked), bone_guide_color(second, shown.opacity, picked));
            let segments = curve.len().saturating_sub(1);
            for (segment, edge) in curve.windows(2).enumerate() {
                let t = (segment as f32 + 0.5) / segments.max(1) as f32;
                let color = spring_gradient_color(start, end, t);
                let color = if link.enabled { color } else { color.gamma_multiply(0.4) };
                painter.line_segment([edge[0], edge[1]], Stroke::new(if picked { 3.4 } else { 2.0 }, color));
            }
        }
    }
    // Joint selection is independent of bone selection. A ring, not the
    // filled wedge, marks the root and all other selected joints.
    for s in visible.iter().filter(|s| s.opacity > 0.001) {
        let Some(arm) = app.s.timeline().layer(s.layer).and_then(|l| l.bone_data_at(app.s.frame)) else { continue };
        let mut marked = std::collections::HashSet::new();
        for b in &s.bones {
            let Some(model) = arm.bone(b.id) else { continue };
            for (node, point) in [(model.parent, b.head), (model.child, b.tail)] {
                if !marked.insert(node) { continue; }
                if changes.get(&s.layer).is_some_and(|(_,joints)| joints.contains(&node)) {
                    let color = if arm.is_layer_rig() { arm.joint_color(node).map(to_color32).unwrap_or(s.color) }
                        else { model.color.map(to_color32).unwrap_or(s.color) };
                    painter.circle_stroke(xf.to_screen(point), JOINT + 1.5, Stroke::new(2.0, bone_guide_color(color,s.opacity,false)));
                }
                if app.joint_sel == Some((s.layer, node)) {
                    let color = if arm.is_layer_rig() { arm.joint_color(node).map(to_color32).unwrap_or(s.color) }
                        else { model.color.map(to_color32).unwrap_or(s.color) };
                    // Selection is conveyed by weight and thickness, never by a hue change.
                    let color = bone_guide_color(color, s.opacity, true);
                    painter.circle_stroke(xf.to_screen(point), JOINT + 4.0, Stroke::new(3.5, color));
                    if arm.is_layer_rig() && matches!(app.tool, Tool::Select | Tool::Bone) {
                        let handle = xf.to_screen(point) + egui::vec2(24.0, 0.0);
                        painter.line_segment([xf.to_screen(point) + egui::vec2(JOINT + 5.0, 0.0), handle], Stroke::new(1.4, color));
                        painter.circle_filled(handle, 8.0, fade_guide(Color32::from_rgb(30, 35, 37), s.opacity));
                        painter.circle_stroke(handle, 8.0, Stroke::new(1.8, color));
                        painter.text(handle, egui::Align2::CENTER_CENTER, "↻", egui::FontId::proportional(11.0), color);
                    }
                }
            }
        }
    }
    if let Some((layer, joint)) = app.joint_sel.filter(|(layer, _)| visible.iter().any(|s| s.layer == *layer && s.opacity > 0.001)) {
        if let Some(bones) = app.s.timeline().layer(layer) {
            if let Some(arm) = bones.bone_data_at(app.s.frame).filter(|a| a.is_layer_rig()) {
                let current_joint = visible.iter().find(|s| s.layer == layer).and_then(|s| {
                    s.bones.iter().find_map(|at| {
                        let model = arm.bone(at.id)?;
                        if model.child == joint { Some(at.tail) }
                        else if model.parent == joint { Some(at.head) }
                        else { None }
                    })
                });
                if let Some(center) = current_joint {
                    let pose = anicraft_engine::doc::layer_rig_pose(&app.s.doc, app.s.timeline(), bones, bones.parent.unwrap_or(layer), app.s.frame);
                    if let Some(circle) = armature::pushup_circles(arm, &[], &pose).into_iter().find(|circle| circle.head.distance(center) < 0.1) {
                        let color = bone_guide_color(arm.joint_color(joint).map(to_color32).unwrap_or_else(|| to_color32(bones.color)), arm.display_opacity, true);
                        pushup_rings(painter, xf, &circle, color);
                    }
                }
            }
        }
    }
    if let Some(draft) = &app.bone_draft {
        for (index, pair) in draft.joints.windows(2).enumerate() {
            wedge(painter, xf.to_screen(pair[0]), xf.to_screen(pair[1]), T.selection, draft.selected == Some(index + 1));
        }
        if let Some(&last) = draft.joints.last() {
            painter.line_segment([xf.to_screen(last), xf.to_screen(draft.hover)], Stroke::new(1.5, T.selection));
            painter.circle_stroke(xf.to_screen(last), JOINT + 2.0, Stroke::new(1.5,T.selection));
        }
    }
    match app.drag {
        Drag::Bone { head, cur, .. } | Drag::NativeBone { head, cur, .. } => {
            let (a, b) = (xf.to_screen(Vec2::new(head.x, head.y)), xf.to_screen(Vec2::new(cur.x, cur.y)));
            wedge(painter, a, b, T.selection, true);
        }
        _ => {}
    }
}

/// Asynchronous, generation-checked T-pose bind diagnostics. The main thread
/// only snapshots authored geometry (once per edit), never runs a geodesic
/// distance field while a native control is under the mouse.
#[derive(Clone, Copy, PartialEq, Eq)]
struct PreviewKey { symbol: Option<anicraft_engine::doc::SymbolId>, layer: LayerId, frame: u32, document_id: u64, generation: u64, method: u8, iterations: u16, width_bits: u32 }

struct PreviewResult {
    key: PreviewKey,
    controls: Vec<(Vec2, anicraft_engine::doc::skin::Binding)>,
    native_controls: Vec<(usize, Vec2)>,
    pin_controls: Vec<(usize, Vec2)>,
}

struct PreviewTask {
    key: PreviewKey,
    host: Layer,
    arm: armature::Armature,
    natives: Vec<anicraft_engine::doc::NativeNurbsObject>,
    segments: Vec<(BoneId, Vec2, Vec2)>,
    captures: Vec<anicraft_engine::doc::skin::Capture>,
    method: anicraft_engine::doc::armature::SkinningMethod,
    harmonic_iterations: u16,
    harmonic_open_width: f32,
}

#[derive(Default)]
struct PreviewState {
    generation: u64,
    editing: bool,
    inflight: Option<PreviewKey>,
    submit: Option<std::sync::mpsc::Sender<PreviewTask>>,
    receive: Option<std::sync::mpsc::Receiver<PreviewResult>>,
    ready: Option<std::sync::Arc<PreviewResult>>,
}

thread_local! {
    static PREVIEW: std::cell::RefCell<PreviewState> = std::cell::RefCell::new(PreviewState::default());
}

/// Called after a successfully committed geometry/rest-rig command. Invalidates
/// only the diagnostic data; untouched cached per-bone geodesic fields are
/// retained in anicraft-doc and will be reused by the worker.
pub fn invalidate_binding_preview() {
    PREVIEW.with(|cell| {
        let mut state = cell.borrow_mut();
        state.generation = state.generation.wrapping_add(1);
        state.ready = None;
    });
}

/// Native CV/curve drags and rest-rig radius/joint drags must never submit
/// binding work on each pointer motion. Release re-enables scheduling.
pub fn set_binding_preview_dragging(editing: bool) {
    PREVIEW.with(|cell| {
        cell.borrow_mut().editing = editing;
    });
}

fn preview_task(app: &App, key: PreviewKey) -> Option<PreviewTask> {
    let layer = app.s.timeline().layer(key.layer)?;
    let arm = layer.bone_data_at(app.s.frame).filter(|arm| arm.is_layer_rig())?;
    let host = app.s.timeline().layer(layer.parent?)?;
    if !host.visible { return None; }
    let segments = armature::layer_segments(arm);
    if segments.is_empty() { return None; }
    let captures = armature::layer_captures(arm);
    let natives = app.s.doc.native_objects.iter()
        .filter(|obj| obj.visible && obj.owner == anicraft_engine::doc::NativeOwner::Layer(host.id) && (!obj.keyed || host.displayed_frame(key.frame).and_then(|f| host.keyframe_at(f)).is_some_and(|k| k.native_ids.contains(&obj.id)))).cloned().collect();
    Some(PreviewTask { key, host: host.clone(), arm: (*arm).clone(), natives, segments, captures, method: arm.skinning_method, harmonic_iterations: arm.harmonic_iterations, harmonic_open_width: arm.harmonic_open_width })
}

fn calculate_preview(task: PreviewTask) -> PreviewResult {
    let mut controls = Vec::new();
    let mut native_controls = Vec::new();
    let mut pin_controls = Vec::new();
    let regions = anicraft_engine::doc::skin::BindRegionFields::new(&task.arm);
    if let Some((_, elements)) = evaluate_layer_elements(&task.host, task.key.frame) {
        for element in elements.iter() {
            if let ElementKind::Shape(shape) = &element.kind {
                if let Some(warp) = shape.live_warp() {
                    if warp.bind_pins {
                    let (sites, bindings) = armature::warp_pin_bindings(warp, element.transform, shape.fill_rule, &task.segments, &task.captures, task.method, task.harmonic_iterations, &regions);
                    let start = controls.len();
                    pin_controls.extend(warp.pins.iter().enumerate().map(|(i, pin)| (start + i, element.transform.apply(pin.at))));
                    controls.extend(sites.into_iter().zip(bindings));
                    }
                    if warp.bind_contour {
                        let mut probe = warp.clone();
                        probe.pins = warp.contour_constraints();
                        let (sites, bindings) = armature::warp_pin_bindings(&probe, element.transform, shape.fill_rule, &task.segments, &task.captures, task.method, task.harmonic_iterations, &regions);
                        let start = controls.len();
                        pin_controls.extend(probe.pins.iter().enumerate().map(|(i, pin)| (start + i, element.transform.apply(pin.at))));
                        controls.extend(sites.into_iter().zip(bindings));
                    }
                    continue;
                }
                let mut bindings = if task.method == armature::SkinningMethod::Harmonic {
                    anicraft_engine::doc::skin::harmonic_path_bindings_with_capture(&shape.path, &element.transform, shape.fill_rule, shape.fill.is_some(), shape.stroke.as_ref().map(|s| s.width), &task.segments, &task.captures, task.harmonic_iterations, task.harmonic_open_width)
                } else if shape.fill.is_some() {
                    anicraft_engine::doc::skin::geodesic_filled_path_bindings_with_capture(&shape.path, &element.transform, shape.fill_rule, &task.segments, &task.captures)
                } else {
                    anicraft_engine::doc::skin::geodesic_path_bindings_with_capture(&shape.path, &element.transform, &task.segments, &task.captures)
                };
                let sites: Vec<_> = anicraft_engine::doc::skin::anchors(&shape.path).into_iter().map(|point| element.transform.apply(point)).collect();
                regions.apply(sites.iter().copied(), &mut bindings);
                controls.extend(sites.into_iter().zip(bindings));
            }
        }
    }
    for object in &task.natives {
        let Ok((sampled, file)) = object.sampled(task.host.display_clock(task.key.frame).unwrap_or(task.key.frame) as f32 + 1.0, None) else { continue };
        if file.curve(file.root).is_none() { continue; }
        let Ok(refined) = anicraft_engine::doc::native_motion::layer_root_bind_geometry(&file, &sampled) else { continue };
        let Ok((sites, mut bindings)) = anicraft_engine::doc::native_motion::layer_curve_sites_and_bindings_with_capture(&refined, &sampled, &task.segments, &task.captures, task.method, task.harmonic_iterations, task.harmonic_open_width) else { continue };
        regions.apply(sites.iter().copied(), &mut bindings);
        let start = controls.len();
        native_controls.extend(refined.path.controls().iter().enumerate().map(|(i, cp)| {
            let p = refined.xf * cp.position;
            (start + i, sampled.transform.apply(Vec2::new(p.x as f32, p.y as f32)))
        }));
        controls.extend(sites.into_iter().zip(bindings));
    }
    PreviewResult { key: task.key, controls, native_controls, pin_controls }
}

fn current_preview(app: &App, painter: &egui::Painter) -> Option<std::sync::Arc<PreviewResult>> {
    let timeline = app.s.timeline();
    let puppet = crate::puppet_ui::active_context(app, painter.ctx());
    let eligible = |layer: &Layer| layer.is_layer_rig() && layer.visible && tool_accepts_layer(app, layer)
        && layer.bone_data_at(app.s.frame).is_some_and(|arm| arm.t_pose || ((puppet || matches!(app.tool, Tool::Bone | Tool::Bind | Tool::Select)) && (app.bone_sel.is_some_and(|id| arm.bone(id).is_some()) || app.bone_multi.iter().any(|id| arm.bone(*id).is_some()))));
    let layer = timeline.layers.iter().filter(|layer| eligible(layer.as_ref())).find(|layer| layer.id == app.s.layer || layer.parent == Some(app.s.layer))
        .or_else(|| timeline.layers.iter().find(|layer| eligible(layer.as_ref())))?;
    PREVIEW.with(|cell| {
        let mut state = cell.borrow_mut();
        let arm = layer.bone_data_at(app.s.frame)?;
        let key = PreviewKey { symbol: app.s.editing_symbol(), layer: layer.id, frame: app.s.frame, document_id: app.s.object_document_id, generation: state.generation,
            method: u8::from(arm.skinning_method == armature::SkinningMethod::Harmonic), iterations: arm.harmonic_iterations, width_bits: arm.harmonic_open_width.to_bits() };
        if let Some(receiver) = state.receive.as_ref() {
            match receiver.try_recv() {
                Ok(result) => {
                    if result.key == key { state.ready = Some(std::sync::Arc::new(result)); }
                    state.inflight = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    state.submit = None;
                    state.receive = None;
                    state.inflight = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {},
            }
        }
        if state.ready.as_ref().is_some_and(|result| result.key != key) { state.ready = None; }
        if !state.editing && state.ready.is_none() && state.inflight.is_none() {
            if let Some(task) = preview_task(app, key) {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    if state.submit.is_none() {
                        let (task_send, task_receive) = std::sync::mpsc::channel::<PreviewTask>();
                        let (result_send, result_receive) = std::sync::mpsc::channel::<PreviewResult>();
                        let ctx = painter.ctx().clone();
                        // One reusable worker keeps its rest-space per-bone
                        // geodesic caches across edits; a new thread for each
                        // mouse-up would invalidate every cache field again.
                        let _ = std::thread::Builder::new().name("anicraft-bind-preview".into()).spawn(move || {
                            while let Ok(task) = task_receive.recv() {
                                let result = calculate_preview(task);
                                if result_send.send(result).is_err() { break; }
                                ctx.request_repaint();
                            }
                        }).ok();
                        state.submit = Some(task_send);
                        state.receive = Some(result_receive);
                    }
                    if state.submit.as_ref().is_some_and(|sender| sender.send(task).is_ok()) {
                        state.inflight = Some(key);
                    }
                }
                #[cfg(target_arch = "wasm32")]
                { state.ready = Some(std::sync::Arc::new(calculate_preview(task))); }
            }
        }
        if state.editing { None } else { state.ready.clone() }
    })
}

/// The first overlay pass is deliberately before bones/joints: visible CV
/// diagnostics for all selected bones and tiny black crosses for completely
/// unbound points are below the selectable skeletal controls, not painted
/// across them.
fn draw_selected_weights(app: &App, painter: &egui::Painter, xf: Xf) {
    let Some(preview) = current_preview(app, painter) else { return };
    let Some(arm) = app.s.timeline().layer(preview.key.layer).and_then(|layer| layer.bone_data_at(app.s.frame)) else { return };
    if arm.display_opacity <= 0.001 { return; }
    let mut selected: Vec<BoneId> = app.bone_multi.iter().copied().filter(|id| arm.bone(*id).is_some()).collect();
    if let Some(id) = app.bone_sel.filter(|id| arm.bone(*id).is_some()) {
        if !selected.contains(&id) { selected.push(id); }
    }
    let layer_color = app.s.timeline().layer(preview.key.layer).map(|layer| to_color32(layer.color)).unwrap_or(Color32::LIGHT_BLUE);
    let infos: Vec<(BoneId, Color32, Color32, Vec2, Vec2)> = selected.into_iter().filter_map(|id| {
        let bone = arm.bone(id)?;
        Some((
            id,
            arm.joint_color(bone.parent).map(to_color32).unwrap_or(layer_color),
            arm.joint_color(bone.child).map(to_color32).unwrap_or(layer_color),
            bone.head,
            bone.tail,
        ))
    }).collect();
    let puppet = crate::puppet_ui::active_context(app, painter.ctx());
    let posed = !arm.t_pose;
    let pose = posed.then(|| anicraft_engine::doc::layer_rig_pose(&app.s.doc, app.s.timeline(), app.s.timeline().layer(preview.key.layer).unwrap(), app.s.timeline().layer(preview.key.layer).and_then(|l| l.parent).unwrap_or(preview.key.layer), app.s.frame));
    let matrices = pose.as_ref().map(|pose| armature::place(arm, &[], pose));
    let circles = pose.as_ref().map(|pose| armature::pushup_circles(arm, &[], pose)).unwrap_or_default();
    let pointer = painter.ctx().input(|i| i.pointer.hover_pos()).filter(|p| painter.clip_rect().contains(*p));
    let mut hover = None;
    let mut hover_distance = 8.0f32;
    let mut native = preview.native_controls.iter().peekable();
    let mut pins = preview.pin_controls.iter().peekable();
    let pin_space = app.s.timeline().layer(preview.key.layer).and_then(|l| l.parent).map(|host| app.s.timeline().rig_space(host, app.s.frame, app.s.doc.stage.fps));
    for (index, (point, binding)) in preview.controls.iter().take(16_384).enumerate() {
        let mut point = point;
        if native.peek().is_some_and(|entry| entry.0 == index) {
            if let Some((_, cv)) = native.next() { if puppet { point = cv; } }
        }
        if !point.is_finite() { continue; }
        let pin = if pins.peek().is_some_and(|entry| entry.0 == index) { pins.next().map(|(_, at)| *at) } else { None };
        let mut position = pin.unwrap_or(*point);
        let mut rest_position = *point;
        let authored = position;
        if let Some(matrices) = &matrices {
            for &anicraft_engine::doc::skin::Influence(id, weight) in &binding.bones {
                if let Some(matrix) = arm.bone(id).and_then(|bone| matrices.get(&bone.child)) {
                    position = position + (matrix.apply(authored) - authored) * weight;
                    rest_position = rest_position + (matrix.apply(*point) - *point) * weight;
                }
            }
            position = position + armature::pushup_displacement(&circles, if pin.is_some() { rest_position } else { position });
        }
        let at = xf.to_screen(if pin.is_some() { pin_space.as_ref().map_or(position, |space| space.apply(position)) } else { position });
        if (puppet || pin.is_some()) && !infos.is_empty() {
            if let Some(pointer) = pointer {
                let distance = pointer.distance(at);
                if distance < hover_distance { hover_distance = distance; hover = Some((at, binding)); }
            }
        }
        if binding.bones.is_empty() {
            for (a, b) in [(egui::vec2(-3.0, -3.0), egui::vec2(3.0, 3.0)), (egui::vec2(-3.0, 3.0), egui::vec2(3.0, -3.0))] {
                painter.line_segment([at + a, at + b], Stroke::new(2.4, fade_guide(Color32::WHITE, arm.display_opacity)));
                painter.line_segment([at + a, at + b], Stroke::new(1.4, fade_guide(Color32::BLACK, arm.display_opacity)));
            }
            continue;
        }
        if infos.is_empty() { continue; }
        let mut total = 0.0f32;
        let mut red = 0.0f32;
        let mut green = 0.0f32;
        let mut blue = 0.0f32;
        for (id, first, last, head, tail) in &infos {
            let weight = binding.weight(*id).clamp(0.0, 1.0);
            if weight <= 0.0 { continue; }
            let axis = *tail - *head;
            let axis_len_sq = axis.dot(axis);
            let along = if axis_len_sq > 1e-10 { ((*point - *head).dot(axis) / axis_len_sq).clamp(0.0, 1.0) } else { 0.0 };
            let mix = |a: u8, b: u8| a as f32 * (1.0 - along) + b as f32 * along;
            total += weight;
            red += weight * mix(first.r(), last.r());
            green += weight * mix(first.g(), last.g());
            blue += weight * mix(first.b(), last.b());
        }
        if total <= 0.0 {
            if puppet || pin.is_some() { painter.circle_stroke(at, 2.5, Stroke::new(1.0, fade_guide(Color32::GRAY, arm.display_opacity))); }
            continue;
        }
        let clamped = total.clamp(0.0, 1.0);
        let inv = 1.0 / total;
        let color = Color32::from_rgba_unmultiplied(
            (red * inv).round().clamp(0.0, 255.0) as u8,
            (green * inv).round().clamp(0.0, 255.0) as u8,
            (blue * inv).round().clamp(0.0, 255.0) as u8,
            255,
        );
        let radius = if pin.is_some() { 4.5 } else { 2.5 } + 4.0 * clamped;
        painter.circle_filled(at, radius, fade_guide(color, arm.display_opacity));
        painter.circle_stroke(at, radius, Stroke::new(0.75, fade_guide(Color32::BLACK, arm.display_opacity)));
    }
    if let Some((at, binding)) = hover {
        let text = infos.iter().filter_map(|(id, ..)| arm.bone(*id).map(|bone| format!("{}: {:.6}", bone.name, binding.weight(*id)))).collect::<Vec<_>>().join("\n");
        let galley = painter.layout_no_wrap(text, crate::theme::font(crate::theme::Type::Data), T.text);
        let size = galley.size() + egui::vec2(12.0, 8.0);
        let clip = painter.clip_rect();
        let origin = pos2((at.x + 12.0).min(clip.max.x - size.x).max(clip.min.x), (at.y + 12.0).min(clip.max.y - size.y).max(clip.min.y));
        let rect = egui::Rect::from_min_size(origin, size);
        let overlay = painter.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("puppet_bind_weight")));
        overlay.rect_filled(rect, 4.0, T.panel);
        overlay.galley(origin + egui::vec2(6.0, 4.0), galley, T.text);
    }
}

/// Post-skin Pushup preview: marks all authored attachments within the
/// selected joint's radial falloff, independently of the bone-binding weights.
fn draw_joint_pushup_coverage(app: &App, painter: &egui::Painter, xf: Xf) {
    if PREVIEW.with(|state| state.borrow().editing) { return; }
    let Some((layer_id, joint)) = app.joint_sel else { return; };
    let tl = app.s.timeline();
    let Some(layer) = tl.layer(layer_id) else { return; };
    let Some(arm) = layer.bone_data_at(app.s.frame).filter(|arm| arm.is_layer_rig() && arm.t_pose && arm.display_opacity > 0.001) else { return };
    let Some(center) = joint_rest(arm, joint) else { return; };
    let Some(host) = layer.parent.and_then(|id| tl.layer(id)) else { return; };
    let pushup = arm.joint_pushup(joint);
    if !pushup.enabled { return; }
    let radius = pushup.falloff();
    let color = arm.joint_color(joint).map(to_color32).unwrap_or_else(|| to_color32(layer.color));
    let mut sites = Vec::new();
    if let Some((_, els)) = evaluate_layer_elements(host, app.s.frame) {
        for el in els.iter() {
            if let ElementKind::Shape(shape) = &el.kind {
                sites.extend(anicraft_engine::doc::skin::anchors(&shape.path).into_iter().map(|p| el.transform.apply(p)));
            }
        }
    }
    for object in app.s.doc.native_objects.iter().filter(|o| o.owner == anicraft_engine::doc::NativeOwner::Layer(host.id) && o.visible && (!o.keyed || host.displayed_frame(app.s.frame).and_then(|f| host.keyframe_at(f)).is_some_and(|k| k.native_ids.contains(&o.id)))) {
        let Ok((sampled, file)) = object.sampled(host.display_clock(app.s.frame).unwrap_or(app.s.frame) as f32 + 1.0, None) else { continue; };
        // Pushup coverage is a preview of the same base-control attachments.
        // Debris is driven indirectly by the base and has no joint-owned sites.
        if file.curve(file.root).is_some() {
            if let Ok(refined) = anicraft_engine::doc::native_motion::layer_root_bind_geometry(&file, &sampled) {
                if let Ok(at) = anicraft_engine::doc::native_motion::owned_spline_attachments(&refined, &sampled) { sites.extend(at); }
            }
        }
    }
    for point in sites.into_iter().take(16_384) {
        let d = center.distance(point);
        if d >= radius || !point.is_finite() { continue; }
        let t = (1.0 - d / radius).clamp(0.0, 1.0);
        let alpha = ((70.0 + 185.0 * t) * arm.display_opacity).round() as u8;
        painter.circle_filled(xf.to_screen(point), 2.0 + 3.0 * t, Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha));
    }
}

fn attraction_rings(painter: &egui::Painter, xf: Xf, at: &BoneAt, head_inner: f32, head_outer: f32, tail_inner: f32, tail_outer: f32, first: Color32, last: Color32) {
    // The effective field is a swept, tapered capture corridor along the entire
    // bone. Endpoint circles alone misleadingly suggest two disconnected discs.
    let axis = at.tail - at.head;
    let side = axis.normalized().perp();
    if side.is_finite() && axis.length() > 1e-5 {
        for (start_radius, end_radius, dashed, color) in [(head_outer, tail_outer, false, first), (head_inner, tail_inner, true, last)] {
            for sign in [-1.0f32, 1.0] {
                let a = xf.to_screen(at.head + side * (start_radius * sign));
                let b = xf.to_screen(at.tail + side * (end_radius * sign));
                if dashed {
                    for step in (0..24).step_by(3) {
                        let start = a + (b - a) * (step as f32 / 24.0);
                        let end = a + (b - a) * ((step + 2) as f32 / 24.0);
                        painter.line_segment([start, end], Stroke::new(1.1, color.gamma_multiply(0.9)));
                    }
                } else {
                    painter.line_segment([a, b], Stroke::new(1.4, color));
                }
            }
        }
    }
    for (tail, inner, outer, color) in [(false, head_inner, head_outer, first), (true, tail_inner, tail_outer, last)] {
        let center = xf.to_screen(if tail { at.tail } else { at.head });
        painter.circle_stroke(center, outer * xf.zoom, Stroke::new(1.4, color));
        // The inner limit is dashed to distinguish the 100% region from the
        // C1 falloff annulus ending at the solid outer (zero-weight) limit.
        let radius = inner * xf.zoom;
        if radius > 1.0 {
            for segment in (0..48).step_by(3) {
                let p = |i: usize| {
                    let a = std::f32::consts::TAU * i as f32 / 48.0;
                    center + egui::vec2(radius * a.cos(), radius * a.sin())
                };
                painter.line_segment([p(segment), p(segment + 2)], Stroke::new(1.1, color.gamma_multiply(0.9)));
            }
        }
        let outer_grip = xf.to_screen(attraction_grip(at, outer, tail));
        let outer_rect = egui::Rect::from_center_size(outer_grip, egui::vec2(9.0, 9.0));
        painter.rect_filled(outer_rect, 1.0, Color32::WHITE);
        painter.rect_stroke(outer_rect, 1.0, Stroke::new(1.5, color), egui::StrokeKind::Outside);
        let inner_grip = xf.to_screen(inner_attraction_grip(at, inner, tail));
        painter.circle_filled(inner_grip, 4.5, Color32::WHITE);
        painter.circle_stroke(inner_grip, 4.5, Stroke::new(1.5, color));
    }
}

/// With onion skin enabled, display the actual animated geometry as a faint
/// outline while the foreground remains in editable T-pose. Use the canonical
/// document evaluator so this includes nested symbols and Native NURBS too.
/// Rest edits are reflected immediately because the preview re-evaluates the
/// current source with the skeleton T-pose switch disabled in a transient copy.
fn draw_tpose_onion(app: &App, painter: &egui::Painter, xf: Xf) {
    // Onion preview evaluates posed geometry: defer it while the live CV editor
    // is dragging, otherwise it would silently trigger synchronous binding.
    if PREVIEW.with(|cell| cell.borrow().editing) { return; }
    if !app.onion.ghosts || app.playing { return; }
    let mut timeline = app.s.timeline().clone();
    let mut hosts = Vec::new();
    for child in &mut timeline.layers {
        if !tool_accepts_layer(app, child) { continue; }
        if let Some(arm) = child.bone_data_at(app.s.frame).filter(|a| a.t_pose && child.is_layer_rig()) {
            if let Some(host) = child.parent {
                hosts.push(host);
                let mut next = arm.clone();
                next.t_pose = false;
                std::sync::Arc::make_mut(child).set_bone_data_at(app.s.frame, next);
            }
        }
    }
    if hosts.is_empty() { return; }
    let preview = anicraft_engine::doc::evaluate_timeline(&app.s.doc, &timeline, app.s.frame);
    let to_px = anicraft_engine::geom::Affine::translate(xf.origin.x, xf.origin.y).mul(&anicraft_engine::geom::Affine::scale(xf.zoom,xf.zoom));
    let stroke = Stroke::new(1.25, Color32::from_rgba_unmultiplied(246, 160, 96, 130));
    for item in preview.items.iter().filter(|item| hosts.contains(&item.layer) && !item.guide && item.masks.is_none()).take(2_000) {
        for poly in item.path.flatten(&to_px.mul(&item.transform), 0.75) {
            if poly.points.len() < 2 { continue; }
            let points: Vec<Pos2> = poly.points.into_iter().take(4096).map(|p| pos2(p.x,p.y)).collect();
            if poly.closed { painter.add(egui::Shape::closed_line(points, stroke)); }
            else { painter.add(egui::Shape::line(points, stroke)); }
        }
    }
}

/// Draw two independent guides for a joint: the solid circle is the Pushup
/// volume, and the dashed ring is its distance-based influence/falloff.
/// The square on the ring's local normal is an editable stage handle.
fn pushup_rings(painter: &egui::Painter, xf: Xf, b: &BoneAt, color: Color32) {
    let center = xf.to_screen(b.head);
    let volume = xf.to_screen(b.pushup_center);
    let fade = if b.pushup_enabled { color } else { color.gamma_multiply(0.35) };
    painter.circle_stroke(volume, b.pushup_radius * xf.zoom, Stroke::new(1.5, fade));
    let size_grip = xf.to_screen(volume_grip(b));
    let size_box = egui::Rect::from_center_size(size_grip, egui::vec2(9.0, 9.0));
    painter.rect_filled(size_box, 1.0, fade_guide(Color32::WHITE, color.a() as f32 / 255.0));
    painter.rect_stroke(size_box, 1.0, Stroke::new(1.5, fade), egui::StrokeKind::Outside);
    let r = b.pushup_falloff_radius * xf.zoom;
    let segments = ((r * 0.25).ceil() as usize).clamp(32, 192);
    let points: Vec<Pos2> = (0..=segments).map(|i| {
        let angle = i as f32 * std::f32::consts::TAU / segments as f32;
        center + egui::vec2(angle.cos() * r, angle.sin() * r)
    }).collect();
    painter.add(egui::Shape::dashed_line(&points, Stroke::new(1.5, fade), 5.0, 4.0));
    let grip = xf.to_screen(falloff_grip(b));
    let square = egui::Rect::from_center_size(grip, egui::vec2(9.0, 9.0));
    painter.rect_filled(square, 1.0, fade_guide(Color32::WHITE, color.a() as f32 / 255.0));
    painter.rect_stroke(square, 1.0, Stroke::new(1.5, fade), egui::StrokeKind::Outside);
}

/// A bone from joint `a` to end `b` on screen: a wedge, widest just past the joint, with a
/// round joint and a smaller round end.
fn wedge(painter: &egui::Painter, a: Pos2, b: Pos2, color: Color32, strong: bool) {
    wedge_gradient(painter, a, b, color, color, strong, 1.0);
}

fn wedge_gradient(painter: &egui::Painter, a: Pos2, b: Pos2, start: Color32, end: Color32, strong: bool, thickness: f32) {
    let d = b - a;
    let len = d.length();
    // Keep the default Stage overlay slimmer than the pre-R212 wedge; the layer multiplier still applies.
    let width = (if strong { 2.8 } else { 0.85 }) * thickness;
    if len > JOINT * 2.0 {
        let dir = d / len;
        let n = egui::vec2(-dir.y, dir.x);
        let w = (len * 0.07).clamp(JOINT * 0.65, WIDE * 0.65) * thickness;
        let shoulder = a + dir * (w * 1.2).min(len * 0.3);
        // Finish beneath the end disc, not beyond the visible joint.
        let tip = b - dir * END;
        let mut mesh = egui::Mesh::default();
        for (point, color) in [(a, start), (shoulder + n * w, start), (tip, end), (shoulder - n * w, start)] {
            mesh.colored_vertex(point, color.gamma_multiply(0.30));
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        painter.add(egui::Shape::mesh(mesh));
        for from in [shoulder + n * w, shoulder - n * w] {
            painter.line_segment([a, from], Stroke::new(width, start));
            painter.line_segment([from, tip], Stroke::new(width, end));
        }
    }
    painter.circle(a, JOINT, start.gamma_multiply(0.8), Stroke::new(width, start));
    painter.circle(b, END, end.gamma_multiply(0.8), Stroke::new(width, end));
}

#[cfg(test)]
mod tests {
    use super::*;
    use anicraft_engine::Session;
    use anicraft_engine::doc::{Document, Rgba};

    const XF: Xf = Xf { origin: Pos2::ZERO, zoom: 1.0 };

    #[test]
    fn spring_arc_uses_quarter_of_shorter_bone_and_joint_midpoint_colours() {
        let root = ElementId(200);
        let (first, second) = (BoneId(201), BoneId(202));
        let mut arm = Armature::default();
        for (id, child, tail) in [(first, ElementId(203), Vec2::new(120.0, 0.0)), (second, ElementId(204), Vec2::new(0.0, 80.0))] {
            let mut b = armature::Bone::new(id, root, child, Vec2::ZERO, tail, anicraft_engine::geom::Affine::IDENTITY);
            b.layer_joint = true;
            arm.bones.push(b);
        }
        arm.joint_style_mut(root).color = Some(Rgba::hex(0x202020));
        arm.joint_style_mut(ElementId(203)).color = Some(Rgba::hex(0xe02020));
        arm.joint_style_mut(ElementId(204)).color = Some(Rgba::hex(0x20a0e0));
        let link = armature::AngleLink { id: 1, name: String::new(), enabled: true, joint: root, first, second, rest_angle: 0.0, stiffness: 0.8 };
        let pose = armature::Pose::default();
        let bones = armature::bones_at(&arm, &[], &pose);
        let a = bones.iter().find(|b| b.id == first).unwrap();
        let b = bones.iter().find(|b| b.id == second).unwrap();
        let arc = spring_arc(&arm, &bones, &link, 0, XF).unwrap();
        let joint = XF.to_screen(a.head);
        let quarter_shortest = XF.to_screen(a.tail).distance(joint).min(XF.to_screen(b.tail).distance(joint)) * 0.25;
        assert!((arc.first().unwrap().distance(joint) - quarter_shortest).abs() < 0.01);
        assert!((arc.last().unwrap().distance(joint) - quarter_shortest).abs() < 0.01);
        assert!((arc.first().unwrap().distance(joint) - arc.last().unwrap().distance(joint)).abs() < 0.01, "spring must be a circular arc, even for unequal bone lengths");
        assert!(arc.iter().all(|point| (point.distance(joint) - quarter_shortest).abs() < 0.01), "the whole spring stays at one quarter of the shorter bone");
        let another_at_the_same_joint = spring_arc(&arm, &bones, &link, 3, XF).unwrap();
        assert!(another_at_the_same_joint.iter().zip(&arc).all(|(other, original)| other.distance(*original) < 0.01), "a second spring may not move past the shorter bone's quarter length");
        let zoomed = Xf { origin: Pos2::ZERO, zoom: 1.5 };
        let zoomed_arc = spring_arc(&arm, &bones, &link, 0, zoomed).unwrap();
        assert!((zoomed_arc[0].distance(zoomed.to_screen(a.head)) - quarter_shortest * 1.5).abs() < 0.01);
        assert_eq!(spring_bone_color(&arm, first, Color32::WHITE), Color32::from_rgb(0x80, 0x20, 0x20));
        assert_eq!(spring_bone_color(&arm, second, Color32::WHITE), Color32::from_rgb(0x20, 0x60, 0x80));
    }

    fn app() -> App {
        let ctx = egui::Context::default();
        let mut app = App::with_context(&ctx, Session::new(Document::default()), Some(std::path::PathBuf::from("unused.png")));
        app.run("draw.path", json!({"d":"M40 40 L80 40 L80 90 Z", "fill":"#335577", "object":true})).expect("shape");
        app.tool = Tool::Bone;
        app
    }

    #[test]
    fn key_indication_marks_local_edits_not_held_or_inherited_motion() {
        let mut app = app();
        let host = app.s.layer;
        let made = app.run("bone.layer_chain",json!({"layer":host.0,"joints":[[30,30],[80,30],[110,60]]})).unwrap();
        let lid = LayerId(made["layer"].as_u64().unwrap());
        let arm = app.s.timeline().layer(lid).unwrap().bone_data().unwrap().clone();
        let first = arm.bones[0].id;
        let second = arm.bones[1].id;
        let root = arm.bones[0].parent;
        let elbow = arm.bones[0].child;
        app.run("bone.pose",json!({"bone":first.0,"angle":25.0})).unwrap();
        let (bones,joints) = key_changes(app.s.timeline().layer(lid).unwrap(),0);
        assert_eq!(bones,std::collections::HashSet::from([first]));
        assert_eq!(joints,std::collections::HashSet::from([elbow]));
        app.run("timeline.insert_keyframe",json!({"layer":lid.0,"frame":8})).unwrap();
        app.s.frame = 8;
        app.run("bone.rotate_joint",json!({"layer":lid.0,"joint":root.0,"angle":20.0})).unwrap();
        let row = app.s.timeline().layer(lid).unwrap();
        let (bones,joints) = key_changes(row,8);
        assert!(bones.is_empty() && joints == std::collections::HashSet::from([root]));
        assert!(!bones.contains(&second));
        let (bones,joints) = key_changes(row,4);
        assert!(bones.is_empty() && joints.is_empty());
    }

    #[test]
    fn shared_bone_tool_switches_authoring_without_converting_existing_rigs() {
        use crate::prefs::BoneSystem;
        let mut app = app();
        let ctx = egui::Context::default();
        let mut prefs = app.prefs.clone();
        prefs.bone_system = BoneSystem::Legacy;
        app.set_prefs(&ctx, prefs);
        // The same Stage entry points now start and commit a legacy shape bone.
        let mut drag = drag_start(&mut app, XF, pos2(70.0, 45.0), false);
        drag_to(&mut app, &mut drag, pos2(76.0, 68.0));
        let Drag::Bone { from, parent, head, cur } = drag else { panic!("legacy shape drag"); };
        drag_end(&mut app, XF, from, parent, head, cur);
        let legacy = app.s.layer;
        assert!(app.s.timeline().layer(legacy).is_some_and(|l| l.armature.is_some() && !l.is_layer_rig()));
        assert!(app.bone_draft.is_none());
        app.tool = Tool::Bind;
        assert!(!modern_active(&app));
        assert!(shown(&app).iter().any(|s| s.layer == legacy));
        let before = app.s.doc.clone();
        let mut prefs = app.prefs.clone();
        prefs.bone_system = BoneSystem::LayerRig;
        app.set_prefs(&ctx, prefs);
        assert_eq!(app.s.doc, before, "switching is not a document edit");
        assert!(modern_active(&app));
        assert!(!shown(&app).iter().any(|s| s.layer == legacy));
        app.run("layer.new", json!({"name":"Modern artwork"})).expect("new host");
        let host = app.s.layer;
        app.tool = Tool::Bone;
        draft_click(&mut app, XF, pos2(200.0, 200.0));
        draft_click(&mut app, XF, pos2(260.0, 200.0));
        assert!(finish_draft(&mut app));
        let modern = app.s.timeline().bone_sublayer(host).expect("modern child").id;
        assert!(shown(&app).iter().any(|s| s.layer == modern));
        app.tool = Tool::Select;
        assert!(shown(&app).iter().any(|s| s.layer == legacy));
        assert!(shown(&app).iter().any(|s| s.layer == modern));
    }

    #[test]
    fn displayed_skeleton_follows_clip_effector_after_clip_translation() {
        let mut app = app();
        let host = app.s.layer;
        // A normal MovieClip instance is the effector; it remains independently
        // editable on its artwork layer while Bones is a child layer.
        let clip = app.run("modify.convert_to_symbol", json!({"name":"Controller", "kind":"movie_clip"})).expect("controller clip");
        let clip = ElementId(clip["instance"].as_u64().expect("clip instance id"));
        let created = app.run("bone.layer_chain", json!({"layer":host.0,"joints":[[20.0,20.0],[50.0,20.0]]})).expect("bone chain");
        let bones = LayerId(created["layer"].as_u64().expect("Bones layer"));
        let id = BoneId(created["bone"].as_u64().expect("bone id"));
        let tip = app.s.timeline().layer(bones).unwrap().bone_data().unwrap().bone(id).unwrap().child;
        app.run("bone.effector", json!({"layer":bones.0,"joint":tip.0,"clip":clip.0,"strength":100.0})).expect("joint effector");
        let displayed = |app: &App| -> Vec2 {
            shown(app).iter().find(|s| s.layer == bones).and_then(|s| s.bones.iter().find(|b| b.id == id)).expect("visible posed bone").tail
        };
        let before = displayed(&app);
        let keyed = {
            let layer = app.s.timeline().layer(bones).unwrap();
            let arm = layer.bone_data().unwrap();
            let pose = armature::pose_at(layer, app.s.frame).unwrap_or_default();
            armature::bones_at(arm, &[], &pose).into_iter().find(|b| b.id == id).unwrap().tail
        };
        assert!(before.distance(keyed) > 0.5, "the overlay must include the effector rather than draw only the keyed pose");
        app.s.layer = host;
        app.s.select_only([clip]);
        app.run("element.translate", json!({"dx":-80.0,"dy":45.0})).expect("move controller");
        let after = displayed(&app);
        assert!(before.distance(after) > 1.0, "moving the controller must immediately move the visible skeleton");
        let layer = app.s.timeline().layer(bones).unwrap();
        let arm = layer.bone_data().unwrap();
        let pose = anicraft_engine::doc::layer_rig_pose(&app.s.doc, app.s.timeline(), layer, host, app.s.frame);
        let expected = armature::bones_at(arm, &[], &pose).into_iter().find(|b| b.id == id).unwrap().tail;
        assert!(after.distance(expected) < 0.001, "drawn bone endpoints and evaluated scene pose must agree");
    }

    #[test]
    fn finish_draft_commits_when_the_artwork_host_is_locked() {
        let mut app = app();
        let host = app.s.layer;
        app.run("layer.toggle_lock", json!({"layer":host.0,"on":true})).expect("lock artwork");
        draft_click(&mut app, XF, pos2(30.0, 30.0));
        draft_click(&mut app, XF, pos2(60.0, 30.0));
        assert!(app.bone_draft.is_some());
        assert!(finish_draft(&mut app), "a locked geometry layer cannot prevent committing its child Bones layer");
        assert!(app.bone_draft.is_none());
        assert!(app.s.timeline().layer(host).unwrap().locked);
        assert!(app.s.timeline().bone_sublayer(host).is_some_and(|l| l.bone_data().is_some()));
    }

    #[test]
    fn draft_is_editable_without_touching_artwork_then_creates_a_child_skeleton() {
        let mut app = app();
        let host = app.s.layer;
        let before = app.s.doc.clone();
        draft_click(&mut app, XF, pos2(45.0, 40.0));
        draft_click(&mut app, XF, pos2(60.0, 55.0));
        draft_move(&mut app, 1, Vec2::new(60.0, 70.0));
        draft_click(&mut app, XF, pos2(80.0, 80.0));
        assert_eq!(app.s.doc, before, "draft joint adjustments never mutate bind or drawing");
        finish_draft(&mut app);
        assert!(app.bone_draft.is_none());
        let tl = app.s.timeline();
        let host_index = tl.layers.iter().position(|l| l.id == host).expect("source layer");
        let host_layer = &tl.layers[host_index];
        let child = &tl.layers[host_index+1];
        assert_eq!(host_layer.kind, LayerKind::Normal);
        assert!(host_layer.keyframes[0].elements.len() > 0, "artwork has not migrated");
        assert_eq!(child.parent, Some(host));
        assert_eq!(child.kind, LayerKind::Armature);
        assert_eq!(tl.bone_sublayer(host).map(|l| l.id), Some(child.id));
        let rig = child.bone_data().expect("bone model");
        assert_eq!(rig.bones.len(), 2);
        assert!(rig.bones.iter().all(|b| b.layer_joint && b.native.is_none() && b.shape.is_none()));
        assert_eq!(rig.bones[0].tail, Vec2::new(60.0,70.0));
        assert_eq!(rig.bones[1].head, rig.bones[0].tail);
    }

    #[test]
    fn root_joint_can_be_selected_and_navigated_without_becoming_a_bone() {
        let mut app = app();
        let host = app.s.layer;
        let result = app.run("bone.layer_chain", json!({"layer":host.0,"joints":[[30.0,20.0],[70.0,20.0]]})).expect("first bone");
        let layer = LayerId(result["layer"].as_u64().unwrap());
        let id = BoneId(result["bone"].as_u64().unwrap());
        let root = app.s.timeline().layer(layer).unwrap().bone_data().unwrap().bone(id).unwrap().parent;
        assert_eq!(pick(&app, XF, pos2(30.0, 20.0)), Some(RigPick::Joint(layer, root)));
        click(&mut app, XF, pos2(30.0, 20.0));
        assert_eq!(app.joint_sel, Some((layer, root)));
        assert!(app.bone_sel.is_none());
        assert!(!navigate(&mut app, Key::ArrowUp), "root has no parent joint");
        assert_eq!(app.joint_sel, Some((layer, root)));
        assert!(navigate(&mut app, Key::ArrowDown), "joint-down selects child joint");
        let tail = app.joint_sel.unwrap().1;
        assert_ne!(tail, root);
        assert!(navigate(&mut app, Key::ArrowUp), "joint-up selects parent joint");
        assert_eq!(app.joint_sel, Some((layer, root)));
        select(&mut app, layer, Some(id));
        assert!(navigate(&mut app, Key::ArrowDown), "bone-down selects its start joint");
        assert_eq!(app.joint_sel, Some((layer, root)));
        select(&mut app, layer, Some(id));
        assert!(navigate(&mut app, Key::ArrowUp), "bone-up selects its end joint");
        assert_eq!(app.joint_sel, Some((layer, tail)));
    }

    #[test]
    fn root_pin_and_new_branches_preserve_joint_id_and_sibling_navigation() {
        let mut app = app();
        let host = app.s.layer;
        let first = app.run("bone.layer_chain", json!({"layer":host.0,"joints":[[10.0,10.0],[35.0,10.0]]})).expect("first chain");
        let layer = LayerId(first["layer"].as_u64().unwrap());
        let first_id = BoneId(first["bone"].as_u64().unwrap());
        let root = app.s.timeline().layer(layer).unwrap().bone_data().unwrap().bone(first_id).unwrap().parent;
        assert!(app.run("bone.pin", json!({"layer":layer.0,"joint":root.0,"pinned":true})).is_some());
        assert!(app.s.timeline().layer(layer).unwrap().bone_data().unwrap().joint_pinned(root));
        let added = app.run("bone.layer_chain", json!({"layer":host.0,"start_joint":root.0,"joints":[[10.0,10.0],[10.0,40.0]]})).expect("branch from root");
        let second_id = BoneId(added["bone"].as_u64().unwrap());
        let arm = app.s.timeline().layer(layer).unwrap().bone_data().unwrap();
        assert_eq!(arm.bones.len(), 2);
        assert_eq!(arm.bone(second_id).unwrap().parent, root);
        select(&mut app, layer, Some(first_id));
        assert!(navigate(&mut app, Key::ArrowRight));
        assert_eq!(app.bone_sel, Some(second_id));
        let second_joint = app.s.timeline().layer(layer).unwrap().bone_data().unwrap().bone(second_id).unwrap().child;
        select_joint(&mut app, layer, second_joint);
        assert!(navigate(&mut app, Key::ArrowLeft));
        let first_joint = app.s.timeline().layer(layer).unwrap().bone_data().unwrap().bone(first_id).unwrap().child;
        assert_eq!(app.joint_sel, Some((layer, first_joint)));
        assert!(!navigate(&mut app, Key::ArrowDown), "leaf joint has no children");
        assert_eq!(app.joint_sel, Some((layer, first_joint)));
    }

    #[test]
    fn falloff_grip_changes_only_pushup_not_the_artwork_or_pose() {
        let mut app = app();
        let host = app.s.layer;
        for pt in [pos2(40.0, 40.0), pos2(90.0, 40.0)] { draft_click(&mut app, XF, pt); }
        finish_draft(&mut app);
        let selected = app.bone_sel.expect("new joint selected");
        let bone_layer = app.s.timeline().bone_sublayer(host).unwrap().id;
        let root = app.s.timeline().layer(bone_layer).unwrap().bone_data().unwrap().bone(selected).unwrap().parent;
        app.run("bone.t_pose", json!({"layer":bone_layer.0,"enabled":true}));
        select_joint(&mut app, bone_layer, root);
        let artwork = app.s.timeline().layer(host).unwrap().keyframes[0].elements.clone();
        let bone = shown(&app).into_iter().flat_map(|s| s.bones).find(|b| b.id == selected).unwrap();
        let arm = app.s.timeline().layer(bone_layer).unwrap().bone_data().unwrap();
        let circle = armature::pushup_circles(arm, &[], &anicraft_engine::doc::Pose::default()).into_iter().find(|c| c.head.distance(bone.head) < 0.1).unwrap();
        let handle = XF.to_screen(falloff_grip(&circle));
        assert_eq!(falloff_hit(&app, XF, handle), Some(selected));
        let mut drag = drag_start(&mut app, XF, handle, false);
        assert!(matches!(drag, Drag::PushupFalloff { .. }));
        drag_to(&mut app, &mut drag, pos2(bone.head.x, bone.head.y + 100.0));
        app.s.end_gesture();
        let timeline = app.s.timeline();
        assert_eq!(timeline.layer(host).unwrap().keyframes[0].elements, artwork);
        let child = timeline.bone_sublayer(host).unwrap();
        assert_eq!(child.bone_data().unwrap().joint_pushup(root).falloff_radius, Some(100.0));
        assert_eq!(child.keyframes[0].pose.pushup(selected), (0.0, 0.0, 1.0));
    }

    #[test]
    fn rest_branch_drag_keeps_pointer_offset_and_moves_the_root_tree() {
        let mut app = app();
        let host = app.s.layer;
        let made = app.run("bone.layer_chain", json!({"layer":host.0,"joints":[[30,30],[80,30],[100,50]]})).unwrap();
        let layer = LayerId(made["layer"].as_u64().unwrap());
        app.run("bone.t_pose", json!({"layer":layer.0,"enabled":true})).unwrap();
        app.tool = Tool::Select;
        let mut drag = tpose_joint_drag(&mut app, XF, pos2(32.0,31.0), true).expect("rest root drag");
        assert!(matches!(drag, Drag::BoneRestJoint { subtree: true, .. }));
        drag_to(&mut app, &mut drag, pos2(52.0,41.0));
        app.s.end_gesture();
        let rig = app.s.timeline().layer(layer).unwrap().bone_data().unwrap();
        assert_eq!(rig.bones[0].head, Vec2::new(50.0,40.0));
        assert_eq!(rig.bones[0].tail, Vec2::new(100.0,40.0));
        assert_eq!(rig.bones[1].head, rig.bones[0].tail);
        assert_eq!(rig.bones[1].tail, Vec2::new(120.0,60.0));
    }

    #[test]
    fn selection_drag_moves_root_joint_in_pose_without_rebinding_rest() {
        let mut app = app();
        let host = app.s.layer;
        let result = app.run("bone.layer_chain", json!({"layer":host.0,"joints":[[30.0,30.0],[80.0,30.0]]})).unwrap();
        let layer = LayerId(result["layer"].as_u64().unwrap());
        let bone = BoneId(result["bone"].as_u64().unwrap());
        let rest = app.s.timeline().layer(layer).unwrap().bone_data().unwrap().bone(bone).unwrap().clone();
        app.tool = Tool::Select;
        let mut drag = select_drag_start(&mut app, XF, pos2(30.0,30.0)).expect("root selected");
        assert!(matches!(drag, Drag::JointPose { .. }), "a selected root must be draggable");
        drag_to(&mut app, &mut drag, pos2(50.0,45.0));
        app.s.end_gesture();
        let rig = app.s.timeline().layer(layer).unwrap();
        let posed = armature::pose_at(rig, app.s.frame).unwrap();
        let ends = armature::bones_at(rig.bone_data().unwrap(), &[], &posed);
        assert!(ends[0].head.distance(Vec2::new(50.0,45.0)) < 0.5, "root drags its whole branch");
        assert!(ends[0].tail.distance(Vec2::new(100.0,45.0)) < 0.5, "the child moves with the root");
        assert_eq!(*rig.bone_data().unwrap().bone(bone).unwrap(), rest, "rest and bind never change when posing");
    }

    #[test]
    fn central_joint_moves_by_ik_and_body_drag_rotates_without_moving_root() {
        let mut app = app();
        let host = app.s.layer;
        let result = app.run("bone.layer_chain", json!({"layer":host.0,"joints":[[20.0,20.0],[60.0,20.0],[95.0,20.0]]})).unwrap();
        let layer = LayerId(result["layer"].as_u64().unwrap());
        let model = app.s.timeline().layer(layer).unwrap().bone_data().unwrap().clone();
        let first = model.bones[0].id;
        app.tool = Tool::Select;
        let mut drag = select_drag_start(&mut app, XF, pos2(60.0,20.0)).expect("central joint selected");
        assert!(matches!(drag, Drag::JointPose { .. }));
        drag_to(&mut app, &mut drag, pos2(50.0,42.0));
        app.s.end_gesture();
        let rig = app.s.timeline().layer(layer).unwrap();
        let posed = armature::pose_at(rig, app.s.frame).unwrap();
        let at = armature::bones_at(rig.bone_data().unwrap(), &[], &posed);
        assert!(at[0].tail.distance(Vec2::new(50.0,42.0)) < 1.0, "internal joint reaches the dragged point");
        assert_eq!(rig.bone_data().unwrap().bones, model.bones, "moving a joint does not alter the skeleton rest data");
        // Test body rotation on a fresh rest pose so the body hit is unambiguous.
        let mut other = app();
        let host = other.s.layer;
        let result = other.run("bone.layer_chain", json!({"layer":host.0,"joints":[[20.0,20.0],[60.0,20.0]]})).unwrap();
        let layer = LayerId(result["layer"].as_u64().unwrap());
        let bone = BoneId(result["bone"].as_u64().unwrap());
        other.tool = Tool::Select;
        let mut rotation = select_drag_start(&mut other, XF, pos2(40.0,20.0)).expect("bone body selected");
        assert!(matches!(rotation, Drag::BoneRotate { .. }));
        drag_to(&mut other, &mut rotation, pos2(20.0,40.0));
        other.s.end_gesture();
        let rig = other.s.timeline().layer(layer).unwrap();
        let pose = armature::pose_at(rig, other.s.frame).unwrap();
        let out = armature::bones_at(rig.bone_data().unwrap(), &[], &pose);
        assert!(pose.angle(bone).abs() > 0.5, "body drag keys a rotation");
        assert!(out[0].head.distance(Vec2::new(20.0,20.0)) < 1e-3, "rotating a bone keeps its start joint stationary");
        assert_ne!(first, BoneId(0));
    }

    #[test]
    fn pose_move_rejects_pinned_root_and_rest_edit_mode() {
        let mut app = app();
        let host = app.s.layer;
        let result = app.run("bone.layer_chain", json!({"layer":host.0,"joints":[[15.0,20.0],[65.0,20.0]]})).unwrap();
        let layer = LayerId(result["layer"].as_u64().unwrap());
        let root = app.s.timeline().layer(layer).unwrap().bone_data().unwrap().bones[0].parent;
        app.run("bone.pin", json!({"joint":root.0,"layer":layer.0,"pinned":true})).unwrap();
        assert!(app.run("bone.move_joint", json!({"layer":layer.0,"joint":root.0,"x":30.0,"y":30.0})).is_none());
        app.run("bone.pin", json!({"joint":root.0,"layer":layer.0,"pinned":false})).unwrap();
        app.run("bone.t_pose", json!({"layer":layer.0,"enabled":true})).unwrap();
        assert!(app.run("bone.move_joint", json!({"layer":layer.0,"joint":root.0,"x":30.0,"y":30.0})).is_none());
    }

    #[test]
    fn next_sequence_continues_from_selected_tip_and_removal_keeps_the_host() {
        let mut app = app();
        let host = app.s.layer;
        for p in [pos2(0.0,0.0), pos2(30.0,0.0)] { draft_click(&mut app, XF, p); }
        finish_draft(&mut app);
        let first = app.bone_sel.expect("first bone selected");
        draft_click(&mut app, XF, pos2(50.0,20.0));
        assert_eq!(app.bone_draft.as_ref().and_then(|d|d.parent), Some(first));
        finish_draft(&mut app);
        let child = app.s.timeline().bone_sublayer(host).expect("child");
        assert_eq!(child.bone_data().unwrap().bones.len(), 2);
        app.run("bone.remove", json!({"bone":first.0})).expect("remove skeleton");
        assert!(app.s.timeline().bone_sublayer(host).is_none());
        assert_eq!(app.s.timeline().layer(host).unwrap().kind, LayerKind::Normal);
    }
}

#[cfg(test)]
mod pushup_falloff_tests {
    use super::*;

    #[test]
    fn editable_ring_is_perpendicular_to_the_joint_and_tracks_its_radius() {
        let base = BoneAt {
            id: BoneId(10), head: Vec2::new(20.0, 30.0), tail: Vec2::new(70.0, 30.0),
            angle: 0.0, slide: Vec2::ZERO, pushup_center: Vec2::new(20.0, 30.0),
            pushup_radius: 24.0, pushup_base: 24.0, pushup_falloff_radius: 40.0, pushup_enabled: true,
        };
        assert_eq!(falloff_grip(&base), Vec2::new(20.0, 70.0));
        let posed = BoneAt { tail: Vec2::new(20.0, 80.0), ..base };
        assert_eq!(falloff_grip(&posed), Vec2::new(-20.0, 30.0));
    }
}
