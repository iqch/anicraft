//! Scene commands: a movie is a list of scenes that play in order, each with its own main
//! timeline. The session edits one scene at a time (`Session::scene`).

use crate::params::*;
use crate::{CommandSpec, EngineError, Result, Session};
use anicraft_doc::{ElementId, Layer, LayerId, MAX_SCENES, Scene, SceneExtension, SceneInheritedSwitch, SceneLayerInsertion, SceneSource, Timeline};
use serde_json::{Value, json};
use std::sync::Arc;

pub fn specs() -> Vec<CommandSpec> {
    let c = |id, label, menu, shortcut, params, mutates, run| CommandSpec { id, label, menu, shortcut, params, mutates, run };
    vec![
        c("scene.set_presets_dir", "Set Scene Presets Directory", "", None, "{directory:string}", true, set_presets_dir),
        c("scene.new", "New Scene", "Insert", None, "{name?}", true, new_scene as crate::RunFn),
        c("scene.extend", "Create Extended Scene", "Insert", None, "{source:{kind:local,scene:index}|{kind:referenced,namespace,scene},name?}: linked source layers plus local editable overlays", true, extend_scene),
        c("scene.inherit_override", "Override Inherited Layer", "Modify/Scene", None, "{layer,visible?|fx?|motion_blur?|instance?,enabled?}: source remains read only", true, inherit_override),
        c("scene.insert_local_layer", "Position Local Layer in Extended Scene", "Modify/Scene", None, "{layer,before?: inherited layer id|null}", true, position_overlay),
        c("scene.duplicate", "Duplicate Scene", "Modify/Scene", None, "{scene?}", true, duplicate_scene),
        c("scene.copy_to_movieclip", "Copy Scene to MovieClip", "Modify/Scene", None, "{scene?,name?}: create an independent editable Library symbol without replacing the scene", true, copy_to_movieclip),
        c("scene.rename", "Rename Scene", "Modify/Scene", None, "{name, scene?}", true, rename_scene),
        c("scene.set_duration", "Set Scene Duration", "Modify/Scene", None, "{frames: positive integer (1..100000) | 0 (automatic), scene?}: minimum movie length independent of layers' last authored frame", true, set_duration),
        c("scene.delete", "Delete Scene", "Modify/Scene", None, "{scene?}", true, delete_scene),
        c("scene.move_up", "Move Scene Earlier", "Modify/Scene", None, "{scene?}", true, |s, p| move_scene(s, p, -1)),
        c("scene.move_down", "Move Scene Later", "Modify/Scene", None, "{scene?}", true, |s, p| move_scene(s, p, 1)),
        c("scene.select", "Go to Scene", "", None, "{scene: index}", false, select_scene),
        c("scene.prev", "Previous Scene", "Control", Some("Shift+PageUp"), "{}", false, |s, _| step_scene(s, -1)),
        c("scene.next", "Next Scene", "Control", Some("Shift+PageDown"), "{}", false, |s, _| step_scene(s, 1)),
    ]
}

/// The scene a command targets: `scene` (an index), else the one being edited.
pub(crate) fn target_scene(s: &Session, p: &Value) -> Result<usize> {
    match opt_u64(p, "scene")? {
        None => Ok(s.scene),
        Some(i) => usize::try_from(i)
            .ok()
            .filter(|i| *i < s.doc.scenes.len())
            .ok_or_else(|| EngineError::Param(format!("there is no scene {} (the movie has {})", u128::from(i) + 1, s.doc.scenes.len()))),
    }
}

/// Opens scene `i` at its first frame, on its top layer.
pub(crate) fn open_scene(s: &mut Session, i: usize) {
    // A scene is edited from its own timeline: open symbols close first (ADR 0045).
    s.exit_all();
    s.scene = i.min(s.doc.scenes.len().saturating_sub(1));
    s.frame = 0;
    s.layer = s.timeline().layers.first().map_or(LayerId(0), |l| l.id);
    s.selection.clear();
}

fn set_presets_dir(s: &mut Session, p: &Value) -> Result<Value> {
    let directory = p["directory"].as_str().ok_or_else(|| EngineError::Param("Expected directory".into()))?;
    let scene = s.doc.scenes.get_mut(s.scene).ok_or_else(|| EngineError::State("Scene missing".into()))?;
    Arc::make_mut(scene).presets_dir = directory.to_owned();
    Ok(json!({"directory":directory}))
}

fn scene_json(s: &Session) -> Value {
    let name = s.doc.scenes.get(s.scene).map_or("", |sc| sc.name.as_str());
    json!({"scene": s.scene, "name": name, "scenes": s.doc.scenes.len(), "frames": s.frame_count()})
}

fn unused_name(s: &Session, base: &str) -> String {
    let taken = |n: &str| s.doc.scenes.iter().any(|sc| sc.name == n);
    if !taken(base) {
        return base.to_string();
    }
    (2..).map(|k| format!("{base} {k}")).find(|n| !taken(n)).unwrap_or_else(|| base.to_string())
}

fn check_room(s: &Session) -> Result<()> {
    if s.doc.scenes.len() >= MAX_SCENES {
        return Err(EngineError::State(format!("a movie can have at most {MAX_SCENES} scenes")));
    }
    Ok(())
}

// Scene sources are stored by index; regular scene insertion/removal must
// remap those indices so links remain attached to the original source.
fn shift_source_indices(s: &mut Session, at: usize, inserted: bool) {
    for item in &mut s.doc.scenes {
        if let Some(SceneExtension { source: SceneSource::Local { scene }, .. }) = &mut Arc::make_mut(item).extension {
            if inserted && *scene >= at { *scene += 1; }
            if !inserted && *scene > at { *scene -= 1; }
        }
    }
}

/// Insert › Scene: an empty scene after the current one, opened.
fn new_scene(s: &mut Session, p: &Value) -> Result<Value> {
    check_room(s)?;
    let name = match opt_str(p, "name")? {
        Some(n) if !n.trim().is_empty() => n.chars().take(256).collect(),
        _ => (1..).map(|k| format!("Scene {k}")).find(|n| !s.doc.scenes.iter().any(|sc| &sc.name == n)).unwrap_or_else(|| "Scene".into()),
    };
    let mut scene = Scene::new(name);
    let id = LayerId(s.doc.alloc_id());
    scene.timeline.layers.push(Arc::new(Layer::new(id, "Layer 1")));
    let at = (s.scene + 1).min(s.doc.scenes.len());
    s.doc.scenes.insert(at, Arc::new(scene));
    shift_source_indices(s, at, true);
    open_scene(s, at);
    Ok(scene_json(s))
}

/// Create a genuine expanded scene, not a wrapped MovieClip. Only the local
/// layers and source/override metadata are stored in the destination document.
fn extend_scene(s: &mut Session, p: &Value) -> Result<Value> {
    check_room(s)?;
    let source: SceneSource = serde_json::from_value(p.get("source").cloned()
        .ok_or_else(|| EngineError::Param("source is required".into()))?)
        .map_err(|e| EngineError::Param(format!("invalid scene source: {e}")))?;
    match &source {
        SceneSource::Local { scene } if *scene >= s.doc.scenes.len() => return Err(EngineError::Param("source scene does not exist".into())),
        SceneSource::Referenced { namespace, scene } => {
            let Some(reference) = s.doc.references.scene_source(namespace) else { return Err(EngineError::Param("unknown external scene namespace".into())); };
            if !reference.enabled || !reference.scenes.contains(scene) { return Err(EngineError::Param("external source scene is not enabled or not found".into())); }
        }
        _ => {},
    }
    let proposed = match &source {
        SceneSource::Local { scene } => format!("{} extended", s.doc.scenes[*scene].name),
        SceneSource::Referenced { scene, .. } => format!("{scene} extended"),
    };
    let name = unused_name(s, opt_str(p, "name")?.filter(|v| !v.trim().is_empty()).unwrap_or(&proposed));
    let mut derived = Scene::new(name);
    derived.extension = Some(SceneExtension { source, insertions: Vec::new(), overrides: Vec::new() , usd_views: Vec::new() });
    // Append rather than shifting existing local source indices. This also
    // guarantees every local base precedes its extension (acyclic resolution).
    let at = s.doc.scenes.len();
    s.doc.scenes.insert(at, Arc::new(derived));
    crate::reference_symbols::refresh(&mut s.doc, s.path.as_deref());
    open_scene(s, at);
    Ok(scene_json(s))
}

fn inherit_override(s: &mut Session, p: &Value) -> Result<Value> {
    let layer = LayerId(opt_u64(p, "layer")?.ok_or_else(|| EngineError::Param("layer is required".into()))?);
    let is_inherited = s.doc.timeline(s.scene).layer(layer).is_some()
        && s.doc.scenes[s.scene].timeline.layer(layer).is_none();
    if !is_inherited { return Err(EngineError::State("select an inherited source layer".into())); }
    let visible = opt_bool(p, "visible")?;
    let fx = opt_bool(p, "fx")?;
    let blur = opt_bool(p, "motion_blur")?;
    let instance = opt_u64(p, "instance")?;
    let enabled = opt_bool(p, "enabled")?;
    if visible.is_none() && fx.is_none() && blur.is_none() && instance.is_none() {
        return Err(EngineError::Param("pass visible, fx, motion_blur, or instance plus enabled".into()));
    }
    if instance.is_some() && enabled.is_none() { return Err(EngineError::Param("instance requires enabled".into())); }
    let Some(extension) = Arc::make_mut(&mut s.doc.scenes[s.scene]).extension.as_mut() else { return Err(EngineError::State("scene is not extended".into())); };
    let choice = if let Some(choice) = extension.overrides.iter_mut().find(|item| item.layer == layer) { choice }
        else { extension.overrides.push(SceneInheritedSwitch::new(layer));
            extension.overrides.last_mut().ok_or_else(|| EngineError::State("override was not stored".into()))? };
    if let Some(value) = visible { choice.visible = Some(value); }
    if let Some(value) = fx { choice.fx = Some(value); }
    if let Some(value) = blur { choice.motion_blur = Some(value); }
    if let (Some(instance), Some(enabled)) = (instance, enabled) {
        if let Some(item) = choice.instances.iter_mut().find(|(id, _)| *id == instance) { item.1 = enabled; }
        else { choice.instances.push((instance, enabled)); }
    }
    s.doc.rebuild_scene_extensions();
    Ok(json!({"layer":layer.0,"visible":visible,"fx":fx,"motion_blur":blur,"instance":instance}))
}

fn position_overlay(s: &mut Session, p: &Value) -> Result<Value> {
    let layer = LayerId(opt_u64(p, "layer")?.ok_or_else(|| EngineError::Param("layer is required".into()))?);
    let before = opt_u64(p, "before")?.map(LayerId);
    let scene = &s.doc.scenes[s.scene];
    if scene.extension.is_none() || scene.timeline.layer(layer).is_none() { return Err(EngineError::State("select a local overlay layer".into())); }
    if before.is_some_and(|id| s.doc.timeline(s.scene).layer(id).is_none() || scene.timeline.layer(id).is_some()) {
        return Err(EngineError::Param("before must refer to an inherited source layer".into()));
    }
    let Some(ext) = Arc::make_mut(&mut s.doc.scenes[s.scene]).extension.as_mut() else { return Err(EngineError::State("scene extension disappeared".into())); };
    if let Some(entry) = ext.insertions.iter_mut().find(|entry| entry.layer == layer) { entry.before = before; entry.after_all = false; }
    else { ext.insertions.push(SceneLayerInsertion { layer, before, after_all: false }); }
    s.doc.rebuild_scene_extensions();
    Ok(json!({"layer":layer.0,"before":before.map(|value|value.0)}))
}

/// A copy of `tl` with fresh layer and element ids (ids are unique across the whole document),
/// and mask links pointing at the copied masks.
pub(crate) fn reid(s: &mut Session, tl: &Timeline) -> Timeline {
    use anicraft_doc::{BoneId, ElementKind};
    use std::collections::BTreeMap;
    let mut layer_ids = BTreeMap::new();
    let mut element_ids = BTreeMap::new();
    // Allocate once for the entire timeline, not independently for each row.
    // A joint can reference artwork in a different row; its identity must be
    // identical to the identity carried by that artwork in the copy.
    for layer in &tl.layers {
        layer_ids.insert(layer.id, LayerId(s.doc.alloc_id()));
        for key in &layer.keyframes {
            for element in &key.elements {
                element_ids.entry(element.id).or_insert_with(|| ElementId(s.doc.alloc_id()));
            }
        }
    }
    for layer in &tl.layers {
        for armature in layer.keyframes.iter().filter_map(|k|layer.bone_data_at(k.start)) {
            for bone in &armature.bones {
                element_ids.entry(bone.parent).or_insert_with(|| ElementId(s.doc.alloc_id()));
                element_ids.entry(bone.child).or_insert_with(|| ElementId(s.doc.alloc_id()));
                if let Some(shape) = bone.shape {
                    element_ids.entry(shape).or_insert_with(|| ElementId(s.doc.alloc_id()));
                }
            }
            for skin in &armature.skins {
                element_ids.entry(skin.shape).or_insert_with(|| ElementId(s.doc.alloc_id()));
            }
        }
    }
    let mut result = Vec::with_capacity(tl.layers.len());
    for layer in &tl.layers {
        let mut cloned = (**layer).clone();
        cloned.id = layer_ids[&layer.id];
        cloned.parent = layer.parent.and_then(|p| layer_ids.get(&p).copied());
        cloned.rig_parent = layer.rig_parent.and_then(|p| layer_ids.get(&p).copied());
        let mut bone_ids = BTreeMap::<BoneId, BoneId>::new();
        for key in &layer.keyframes {
            let Some(armature) = layer.bone_data_at(key.start) else {continue};
            let mut armature = armature.clone();
            for bone in &armature.bones {
                bone_ids.entry(bone.id).or_insert_with(|| BoneId(s.doc.alloc_id()));
            }
            for bone in &mut armature.bones {
                bone.id = bone_ids.get(&bone.id).copied().unwrap_or(bone.id);
                bone.parent = element_ids.get(&bone.parent).copied().unwrap_or(bone.parent);
                bone.child = element_ids.get(&bone.child).copied().unwrap_or(bone.child);
                bone.shape = bone.shape.map(|shape| element_ids.get(&shape).copied().unwrap_or(shape));
            }
            for joint in &mut armature.pinned_joints {
                *joint = element_ids.get(joint).copied().unwrap_or(*joint);
            }
            for skin in &mut armature.skins {
                skin.shape = element_ids.get(&skin.shape).copied().unwrap_or(skin.shape);
                for point in &mut skin.points {
                    for influence in &mut point.bones {
                        influence.0 = bone_ids.get(&influence.0).copied().unwrap_or(influence.0);
                    }
                }
            }
            cloned.set_bone_data_at(key.start, armature);
        }
        let mut new_keys = Vec::with_capacity(layer.keyframes.len());
        for key in &layer.keyframes {
            let mut copied = (**key).clone();
            if let Some(local) = cloned.keyframe_at(key.start) { copied.armature = local.armature.clone(); copied.layer_rig = local.layer_rig.clone(); }
            let mut new_elements = Vec::with_capacity(key.elements.len());
            for element in &key.elements {
                let mut e = (**element).clone();
                e.id = element_ids.get(&e.id).copied().unwrap_or(e.id);
                if let ElementKind::Group { members } = &mut e.kind {
                    *members = reid(s, members);
                }
                new_elements.push(Arc::new(e));
            }
            copied.elements = new_elements;
            if let Some(motion) = &mut copied.motion {
                motion.target = element_ids.get(&motion.target).copied().unwrap_or(motion.target);
            }
            for joint in &mut copied.pose.0 {
                joint.bone = bone_ids.get(&joint.bone).copied().unwrap_or(joint.bone);
            }
            new_keys.push(Arc::new(copied));
        }
        cloned.keyframes = new_keys;
        result.push(Arc::new(cloned));
    }
    Timeline { layers: result }
}

/// IDs of layers in a timeline, including the layers of nested Group elements.
pub(crate) fn layer_ids_deep(tl: &Timeline, ids: &mut std::collections::HashSet<LayerId>) {
    for layer in &tl.layers {
        ids.insert(layer.id);
        for key in &layer.keyframes {
            for element in &key.elements {
                if let anicraft_doc::ElementKind::Group { members } = &element.kind {
                    layer_ids_deep(members, ids);
                }
            }
        }
    }
}

/// Copy authored native objects when `reid` duplicates scene/layer/group timelines.
/// The source and target layers/elements preserve their order; only IDs are fresh.
pub(crate) fn copy_native_for_reid(s: &mut Session, before: &Timeline, after: &mut Timeline) -> Result<()> {
    fn collect(before: &Timeline, after: &Timeline, ids: &mut std::collections::HashMap<LayerId, LayerId>) {
        for (old, new) in before.layers.iter().zip(&after.layers) {
            ids.insert(old.id, new.id);
            for (key_old, key_new) in old.keyframes.iter().zip(&new.keyframes) {
                for (element_old, element_new) in key_old.elements.iter().zip(&key_new.elements) {
                    if let (anicraft_doc::ElementKind::Group { members: a }, anicraft_doc::ElementKind::Group { members: b }) = (&element_old.kind, &element_new.kind) {
                        collect(a, b, ids);
                    }
                }
            }
        }
    }
    let mut ids = std::collections::HashMap::new();
    collect(before, after, &mut ids);
    let copies: Vec<_> = s.doc.native_objects.iter().filter_map(|object| {
        let anicraft_doc::NativeOwner::Layer(id) = object.owner else { return None };
        ids.get(&id).copied().map(|new_id| (new_id, object.clone()))
    }).collect();
    if copies.len().saturating_add(s.doc.native_objects.len()) > anicraft_doc::MAX_NATIVE_OBJECTS {
        return Err(EngineError::State("too many native objects to duplicate".into()));
    }
    let mut remap = std::collections::HashMap::new();
    for (new_id, mut object) in copies {
        let old_id = object.id;
        // Legacy implicit stacking is based on creation IDs. New native IDs
        // follow all new element IDs, so materialize the original slot first.
        if object.stack_position.is_none() && object.placement == anicraft_doc::NativePlacement::AboveTimeline {
            if let anicraft_doc::NativeOwner::Layer(old_layer) = object.owner {
                if let Some(row) = before.layer(old_layer) {
                    if let Some(key) = row.keyframes.iter().find(|key| !object.keyed || key.native_ids.contains(&old_id)) {
                        object.stack_position = Some(key.elements.iter().filter(|el| !matches!(el.kind, anicraft_doc::ElementKind::Shape(_)) && el.id.0 < old_id).count() as u32);
                    }
                }
            }
        }
        for anchor in &mut object.anchors { anchor.id = s.doc.alloc_id(); }
        object.id = s.doc.alloc_id();
        object.owner = anicraft_doc::NativeOwner::Layer(new_id);
        remap.insert(old_id, object.id);
        Arc::make_mut(&mut s.doc.native_objects).push(object);
    }
    fn rebind(tl: &mut Timeline, remap: &std::collections::HashMap<u64, u64>) {
        for layer in &mut tl.layers {
            for key in &mut Arc::make_mut(layer).keyframes {
                let key = Arc::make_mut(key);
                for id in &mut key.native_ids { if let Some(new) = remap.get(id) { *id = *new; } }
                for element in &mut key.elements {
                    if let anicraft_doc::ElementKind::Group { members } = &mut Arc::make_mut(element).kind {
                        rebind(members, remap);
                    }
                }
            }
        }
    }
    rebind(after, &remap);
    Ok(())
}

fn duplicate_scene(s: &mut Session, p: &Value) -> Result<Value> {
    check_room(s)?;
    let i = target_scene(s, p)?;
    let Some(src) = s.doc.scenes.get(i).cloned() else { return Err(EngineError::State("no such scene".into())) };
    let mut timeline = reid(s, &src.timeline);
    copy_native_for_reid(s, &src.timeline, &mut timeline)?;
    finish_movieclip_links(s, &src.timeline, &mut timeline)?;
    let name = unused_name(s, &format!("{} copy", src.name));
    s.doc.scenes.insert(i + 1, Arc::new(Scene { name, description: src.description.clone(), presets_dir: src.presets_dir.clone(), duration_frames: src.duration_frames, timeline, extension: None, resolved_timeline: None, inherited_source: None, guides: src.guides.clone() }));
    shift_source_indices(s, i + 1, true);
    open_scene(s, i + 1);
    Ok(scene_json(s))
}

/// Map document-owned references across the copied scene, including links that
/// cross layer boundaries. Curve-file IDs and FX instance IDs are local to their
/// respective owners and must not be renumbered.
fn finish_movieclip_links(s: &mut Session, before: &Timeline, after: &mut Timeline) -> Result<()> {
    use std::collections::HashMap;
    use anicraft_doc::{BoneId, ElementKind, NativeOwner, puppet::Target};
    #[derive(Default)]
    struct Ids {
        layers: HashMap<LayerId, LayerId>,
        elements: HashMap<ElementId, ElementId>,
        bones: HashMap<BoneId, BoneId>,
        natives: HashMap<u64, u64>,
    }
    fn collect(a: &Timeline, b: &Timeline, ids: &mut Ids) {
        for (old, new) in a.layers.iter().zip(&b.layers) {
            ids.layers.insert(old.id, new.id);
            for (a,b) in old.keyframes.iter().filter_map(|k|old.bone_data_at(k.start).zip(new.bone_data_at(k.start))) {
                for (a, b) in a.bones.iter().zip(&b.bones) {
                    ids.bones.insert(a.id, b.id);
                    ids.elements.insert(a.parent, b.parent);
                    ids.elements.insert(a.child, b.child);
                    if let (Some(a), Some(b)) = (a.shape,b.shape) { ids.elements.insert(a,b); }
                }
            }
            for (a, b) in old.keyframes.iter().zip(&new.keyframes) {
                for (a, b) in a.native_ids.iter().zip(&b.native_ids) { ids.natives.insert(*a, *b); }
                for (a, b) in a.elements.iter().zip(&b.elements) {
                    ids.elements.insert(a.id, b.id);
                    if let (ElementKind::Group { members: a }, ElementKind::Group { members: b }) = (&a.kind, &b.kind) {
                        collect(a, b, ids);
                    }
                }
            }
        }
    }
    let mut ids = Ids::default();
    collect(before, after, &mut ids);
    // Include legacy always-visible Native objects as well as keyed geometry.
    for (old, new) in &ids.layers {
        let a = s.doc.native_objects.iter().filter(|o| o.owner == NativeOwner::Layer(*old));
        let b = s.doc.native_objects.iter().filter(|o| o.owner == NativeOwner::Layer(*new));
        for (a, b) in a.zip(b) { ids.natives.insert(a.id, b.id); }
    }
    fn target(t: &mut Target, ids: &Ids) {
        match t {
            Target::Element { layer, id } => {
                if let Some(new) = ids.layers.get(layer) { *layer = *new; }
                if let Some(new) = ids.elements.get(id) { *id = *new; }
            }
            Target::Bone { layer,id } => {if let Some(new)=ids.layers.get(layer){*layer=*new;} if let Some(new)=ids.bones.get(id){*id=*new;}},
            Target::Joint { layer,id } => {if let Some(new)=ids.layers.get(layer){*layer=*new;} if let Some(new)=ids.elements.get(id){*id=*new;}},
            Target::Native { id } => if let Some(new) = ids.natives.get(id) { *id = *new; },
        }
    }
    fn remap_effector(value:&mut f32,ids:&Ids){
        if *value>0.0 {
            *value=ids.elements.get(&ElementId(*value as u64)).filter(|id|id.0<=16_777_216).map_or(0.0,|id|id.0 as f32);
        }
    }
    fn fix(s: &mut Session, a: &Timeline, b: &mut Timeline, ids: &Ids) {
        for (old, new) in a.layers.iter().zip(&mut b.layers) {
            let new = Arc::make_mut(new);
            for key in &old.keyframes {
                let Some((old,new_arm)) = old.bone_data_at(key.start).zip(new.bone_data_at(key.start)) else {continue};
                let mut arm = new_arm.clone();
                for bone in &mut arm.bones {
                    if let Some(id) = bone.native { bone.native = ids.natives.get(&id).copied(); }
                }
                for item in &mut arm.sticky_joints {
                    if let Some(id) = ids.elements.get(&item.joint) { item.joint = *id; }
                }
                for item in &mut arm.joint_styles {
                    if let Some(id) = ids.elements.get(&item.joint) { item.joint = *id; }
                }
                arm.joint_effectors = old.joint_effectors.iter().filter_map(|e| {
                    Some(anicraft_doc::armature::JointEffector { joint: *ids.elements.get(&e.joint)?, clip: *ids.elements.get(&e.clip)?, ..*e })
                }).collect();
                arm.angle_links = old.angle_links.iter().filter_map(|link| {
                    let mut link = link.clone();
                    link.joint = *ids.elements.get(&link.joint)?;
                    link.first = *ids.bones.get(&link.first)?;
                    link.second = *ids.bones.get(&link.second)?;
                    link.id = s.doc.alloc_id();
                    Some(link)
                }).collect();
                new.set_bone_data_at(key.start,arm);
            }
            for (a, b) in old.keyframes.iter().zip(&mut new.keyframes) {
                let b = Arc::make_mut(b);
                if let Some(motion)=&mut b.motion {
                    for track in &mut motion.puppet_tracks {
                        if track.control.field==anicraft_doc::puppet::Field::JointEffector {
                            for key in &mut track.keys {remap_effector(&mut key.value,ids);}
                        }
                    }
                }
                for control in &mut b.puppet_controls { target(&mut control.target, ids); }
                for item in &mut b.puppet_selectable { target(item, ids); }
                for (a, b) in a.elements.iter().zip(&mut b.elements) {
                    if let ElementKind::Symbol{playback,..}=&mut Arc::make_mut(b).kind {
                        for item in &mut playback.puppet_values {
                            if item.control.field==anicraft_doc::puppet::Field::JointEffector {remap_effector(&mut item.value,ids);}
                        }
                    }
                    if let (ElementKind::Group { members: a }, ElementKind::Group { members: b }) = (&a.kind, &mut Arc::make_mut(b).kind) {
                        fix(s, a, b, ids);
                    }
                }
            }
        }
    }
    fix(s, before, after, &ids);
    // Check the actual remapped references instead of accepting a character
    // whose bones exist but whose controller or Native geometry still points
    // to the source scene. A failure rolls back the entire undoable command.
    fn check(a: &Timeline, b: &Timeline, ids: &Ids) -> Result<()> {
        for (old,new) in a.layers.iter().zip(&b.layers) {
            for (old_arm,new_arm) in old.keyframes.iter().filter_map(|k|old.bone_data_at(k.start).zip(new.bone_data_at(k.start))) {
                if old_arm.bones.len()!=new_arm.bones.len()
                    || old_arm.joint_effectors.len()!=new_arm.joint_effectors.len()
                    || old_arm.angle_links.len()!=new_arm.angle_links.len()
                    || old_arm.bones.iter().zip(&new_arm.bones).any(|(a,b)| a.id==b.id || a.parent==b.parent || a.child==b.child || a.native.is_some_and(|id|ids.natives.get(&id).copied()!=b.native))
                { return Err(EngineError::State("The copied rig has unresolved bone, native or controller references".into())); }
            }
            for (ak,bk) in old.keyframes.iter().zip(&new.keyframes) {
                for (ae,be) in ak.elements.iter().zip(&bk.elements) {
                    if let (ElementKind::Group { members:a }, ElementKind::Group { members:b }) = (&ae.kind,&be.kind) { check(a,b,ids)?; }
                }
            }
        }
        Ok(())
    }
    check(before, after, &ids)?;
    for (old,new) in &ids.natives {
        if let Some(flags)=s.doc.native_routing.transient_debris.get(old).cloned(){
            s.doc.native_routing.transient_debris.insert(*new,flags);
        }
    }
    for (old,new) in &ids.elements {
        if let Some(mut pin)=s.doc.native_routing.clip_pins.get(&old.0).cloned(){
            for src in &mut pin.sources {
                if let Some(id)=ids.natives.get(&src.native){src.native=*id;}
            }
            s.doc.native_routing.clip_pins.insert(new.0,pin);
        }
    }
    let copied_native: std::collections::HashSet<_> = ids.natives.values().copied().collect();
    for object in Arc::make_mut(&mut s.doc.native_objects) {
        if copied_native.contains(&object.id) {
            object.anchors.retain_mut(|anchor| {
                if let Some(id) = ids.bones.get(&anchor.bone) { anchor.bone = *id; true } else { false }
            });
            object.instance_overrides = object.instance_overrides.iter().filter_map(|(id, tracks)| {
                ids.elements.get(&ElementId(*id)).map(|new| (new.0, tracks.clone()))
            }).collect();
        } else if matches!(object.owner, NativeOwner::Symbol(_)) {
            // The nested library asset stays shared, but its placed instances are new.
            let overrides: Vec<_> = object.instance_overrides.iter().filter_map(|(id, tracks)| {
                ids.elements.get(&ElementId(*id)).map(|new| (new.0, tracks.clone()))
            }).collect();
            object.instance_overrides.extend(overrides);
        }
    }
    let bindings: Vec<_> = s.doc.data.bindings.iter().filter_map(|b| {
        let mut b = b.clone();
        b.element = *ids.elements.get(&b.element)?;
        Some(b)
    }).collect();
    for binding in bindings {
        if !Arc::make_mut(&mut s.doc.data).bind(binding) { return Err(EngineError::State("too many data bindings to copy scene".into())); }
    }
    let routes: Vec<_> = s.doc.native_routing.routes.iter().filter_map(|route| {
        let mut route = route.clone();
        route.destination_layer = *ids.layers.get(&route.destination_layer)?;
        // A shared Library source remains shared; a source in this scene is copied.
        route.source = ids.natives.get(&route.source).copied().unwrap_or(route.source);
        if let Some(instance) = route.instance {
            route.instance = Some(ids.elements.get(&ElementId(instance)).map_or(instance, |id| id.0));
        }
        Some(route)
    }).collect();
    if s.doc.native_routing.routes.len() + routes.len() > anicraft_doc::MAX_NATIVE_ROUTES {
        return Err(EngineError::State("too many native FX routes to copy scene".into()));
    }
    for mut route in routes {
        route.id = s.doc.alloc_id();
        s.doc.native_routing.routes.push(route);
    }
    for (old, new) in ids.layers {
        if let Some(mode) = s.doc.native_routing.owner_overrides.get(&old.0).copied() {
            s.doc.native_routing.owner_overrides.insert(new.0, mode);
        }
    }
    Ok(())
}

/// Copy the authored scene into a regular library symbol, leaving the scene and
/// its view untouched. Nested library assets retain their normal shared identity.
fn copy_to_movieclip(s: &mut Session, p: &Value) -> Result<Value> {
    let i = target_scene(s, p)?;
    let src = s.doc.scenes.get(i).cloned().ok_or_else(|| EngineError::State("no such scene".into()))?;
    if src.extension.is_some() {
        return Err(EngineError::State("Copying an extended scene to a MovieClip requires materializing inherited assets first".into()));
    }
    if src.timeline.layers.iter().any(|l| l.kind == anicraft_doc::LayerKind::Camera) {
        return Err(EngineError::State("A scene camera cannot be copied into a regular MovieClip".into()));
    }
    let name = match opt_str(p, "name")? {
        Some(n) => s.doc.check_name(None, &n.replace(':', "_"), None).map_err(|e| EngineError::Param(e.to_string()))?,
        None => s.doc.unique_name(None, &src.name.replace(':', "_")),
    };
    let mut timeline = reid(s, &src.timeline);
    copy_native_for_reid(s, &src.timeline, &mut timeline)?;
    finish_movieclip_links(s, &src.timeline, &mut timeline)?;
    // Symbols derive duration from their layers; a blank guide carries any
    // additional scene duration without changing existing spans or Hold/Continue.
    let frames = src.frame_count();
    if timeline.layers.is_empty() || timeline.frame_count() < frames {
        let mut layer = Layer::new(LayerId(s.doc.alloc_id()), "Scene duration");
        layer.kind = anicraft_doc::LayerKind::Guide;
        layer.keyframes = vec![Arc::new(anicraft_doc::Keyframe::new(0, frames))];
        timeline.layers.push(Arc::new(layer));
    }
    let id = anicraft_doc::SymbolId(s.doc.alloc_id());
    s.doc.library.push(Arc::new(anicraft_doc::Symbol {
        id, name: name.clone(), description: src.description.clone(),
        kind: anicraft_doc::SymbolKind::MovieClip, linkage: None,
        scale_grid: None, scale_grid_kept: None, timeline, usd: None,
    }));
    Ok(json!({"symbol":id.0,"name":name,"scene":i,"frames":frames}))
}

fn rename_scene(s: &mut Session, p: &Value) -> Result<Value> {
    let name: String = str_req(p, "name")?.chars().take(256).collect();
    if name.trim().is_empty() {
        return Err(EngineError::Param("a scene name must not be empty".into()));
    }
    let i = target_scene(s, p)?;
    if let Some(sc) = s.doc.scenes.get_mut(i) {
        Arc::make_mut(sc).name = name.clone();
    }
    Ok(json!({"scene": i, "name": name}))
}

/// Set an independent scene length. When absent (zero), derive it from authored keyframes.
/// Frames beyond the last keyed frame can now show Off/Hold/Continue consistently in the
/// editor, movie player, exported sequences, GIFs and movies.
fn set_duration(s: &mut Session, p: &Value) -> Result<Value> {
    let frames = opt_u32(p, "frames")?.ok_or_else(|| EngineError::Param("param 'frames' is required".into()))?;
    if frames > crate::MAX_FRAME {
        return Err(EngineError::Param("param 'frames' must be 0..100000".into()));
    }
    let i = target_scene(s, p)?;
    if let Some(scene) = s.doc.scenes.get_mut(i) {
        Arc::make_mut(scene).duration_frames = frames;
    }
    Ok(json!({"scene": i, "duration_frames": frames, "frames": s.doc.scenes[i].frame_count()}))
}

fn delete_scene(s: &mut Session, p: &Value) -> Result<Value> {
    if s.doc.scenes.len() <= 1 {
        return Err(EngineError::State("a movie needs at least one scene".into()));
    }
    let i = target_scene(s, p)?;
    if s.doc.scenes.iter().any(|scene| matches!(&scene.extension,
        Some(SceneExtension { source: SceneSource::Local { scene }, .. }) if *scene == i)) {
        return Err(EngineError::State("Cannot delete a scene used as the base of an extended scene; delete its extensions first".into()));
    }
    let mut removed_layers = std::collections::HashSet::new();
    layer_ids_deep(&s.doc.scenes[i].timeline, &mut removed_layers);
    s.doc.scenes.remove(i);
    shift_source_indices(s, i, false);
    if s.doc.native_objects.iter().any(|o| matches!(o.owner, anicraft_doc::NativeOwner::Layer(id) if removed_layers.contains(&id))) {
        Arc::make_mut(&mut s.doc.native_objects).retain(|o| !matches!(o.owner, anicraft_doc::NativeOwner::Layer(id) if removed_layers.contains(&id)));
    }
    s.doc.prune_native_routing();
    if i < s.scene {
        // The same scene is still open at its new index.
        s.scene -= 1;
    } else if i == s.scene {
        open_scene(s, i.min(s.doc.scenes.len() - 1));
    }
    Ok(scene_json(s))
}

fn move_scene(s: &mut Session, p: &Value, d: i64) -> Result<Value> {
    let i = target_scene(s, p)?;
    let j = i as i64 + d;
    if j < 0 || j as usize >= s.doc.scenes.len() {
        return Ok(json!({"scene": i}));
    }
    let j = j as usize;
    let swapped = |index: usize| if index == i { j } else if index == j { i } else { index };
    for (at, scene) in s.doc.scenes.iter().enumerate() {
        if let Some(SceneExtension { source: SceneSource::Local { scene: source }, .. }) = &scene.extension {
            if swapped(*source) >= swapped(at) {
                return Err(EngineError::State("A base scene must precede its extension; move dependent scenes first".into()));
            }
        }
    }
    s.doc.scenes.swap(i, j);
    for item in &mut s.doc.scenes {
        if let Some(SceneExtension { source: SceneSource::Local { scene }, .. }) = &mut Arc::make_mut(item).extension {
            *scene = swapped(*scene);
        }
    }
    // The scene being edited stays the one being edited.
    if s.scene == i {
        s.scene = j;
    } else if s.scene == j {
        s.scene = i;
    }
    Ok(json!({"scene": j}))
}

fn select_scene(s: &mut Session, p: &Value) -> Result<Value> {
    if p.get("scene").is_none() {
        return Err(EngineError::Param("pass {\"scene\": index}".into()));
    }
    let i = target_scene(s, p)?;
    if i != s.scene {
        open_scene(s, i);
    }
    Ok(scene_json(s))
}

fn step_scene(s: &mut Session, d: i64) -> Result<Value> {
    let n = s.doc.scenes.len() as i64;
    let i = (s.scene as i64 + d).clamp(0, n - 1) as usize;
    if i != s.scene {
        open_scene(s, i);
    }
    Ok(scene_json(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deleting_an_earlier_scene_preserves_the_active_edit() {
        let mut s = Session::default();
        s.execute("scene.new", &json!({"name": "Current"})).unwrap();
        s.execute("draw.rect", &json!({"x": 10, "y": 10, "w": 20, "h": 20, "fill": "#0000ff", "stroke": null, "object": true})).unwrap();
        s.execute("modify.convert_to_symbol", &json!({"name": "Box"})).unwrap();
        s.execute("symbol.edit", &json!({})).unwrap();
        let symbol = s.editing_symbol().unwrap();
        let layer = s.layer;
        s.execute("timeline.insert_frame", &json!({"count": 2, "advance": true})).unwrap();
        s.execute("layer.new", &json!({})).unwrap();
        s.execute("layer.select", &json!({"layer": layer.0, "select": true})).unwrap();
        let selection = s.selection.clone();
        assert!(!selection.is_empty());

        let assert_edit = |s: &Session, index, count| {
            assert_eq!((s.scene, s.doc.scenes.len()), (index, count));
            assert_eq!(s.doc.scenes[index].name, "Current");
            assert_eq!(s.editing_symbol(), Some(symbol));
            assert_eq!((s.frame, s.layer), (2, layer));
            assert_eq!(s.selection, selection);
        };
        assert_edit(&s, 1, 2);
        let steps = s.history_len();
        s.execute("scene.delete", &json!({"scene": 0})).unwrap();
        assert_eq!(s.history_len(), steps + 1);
        assert_edit(&s, 0, 1);

        s.undo().unwrap();
        assert_edit(&s, 1, 2);
        s.redo().unwrap();
        assert_edit(&s, 0, 1);
    }

    #[test]
    fn extended_scene_can_insert_local_layer_without_mutating_source() {
        let mut session = Session::default();
        let source = session.doc.timeline(0).layers[0].id;
        session.execute("scene.extend", &json!({"source":{"kind":"local","scene":0}})).unwrap();
        assert_eq!(session.doc.scenes[1].timeline.layers.len(), 0);
        assert!(session.doc.timeline(1).layer(source).unwrap().locked);
        assert!(session.execute("layer.delete", &json!({"layer":source.0})).is_err());
        session.execute("scene.inherit_override", &json!({"layer":source.0,"visible":false})).unwrap();
        assert!(!session.doc.timeline(1).layer(source).unwrap().visible);
        session.execute("layer.new", &json!({"name":"Overlay"})).unwrap();
        let overlay = session.layer;
        assert_ne!(source, overlay);
        assert_eq!(session.doc.timeline(1).layers[0].id, overlay);
        assert_eq!(session.doc.scenes[0].timeline.layers.len(), 1);
        assert!(session.doc.scenes[0].timeline.layer(source).unwrap().visible);
        session.execute("scene.select", &json!({"scene":0})).unwrap();
        session.execute("layer.rename", &json!({"layer":source.0,"name":"Updated base"})).unwrap();
        assert_eq!(session.doc.timeline(1).layer(source).unwrap().name, "Updated base");
    }

    #[test]
    fn extended_local_overlay_moves_and_deletes_without_touching_inherited_rows() {
        let mut session = Session::default();
        let bottom = session.layer;
        session.execute("layer.new", &json!({"name":"Upper source"})).unwrap();
        let top = session.layer;
        session.execute("scene.extend", &json!({"source":{"kind":"local","scene":0}})).unwrap();
        session.execute("layer.new", &json!({"name":"Middle overlay"})).unwrap();
        let middle = session.layer;
        session.execute("layer.move", &json!({"layer":middle.0,"after":top.0})).unwrap();
        assert_eq!(session.doc.timeline(1).layers.iter().map(|l| l.id).collect::<Vec<_>>(), vec![top,middle,bottom]);
        assert_eq!(session.doc.scenes[1].timeline.layers.len(), 1);
        let before = session.doc.clone();
        assert!(session.execute("layer.delete", &json!({"layer":bottom.0,"confirm":true})).is_err());
        assert_eq!(session.doc, before);
        assert!(session.execute("layer.move", &json!({"layer":top.0,"after":bottom.0})).is_err());
        assert_eq!(session.doc, before);
        session.execute("layer.move", &json!({"layer":middle.0,"after":bottom.0})).unwrap();
        assert_eq!(session.doc.timeline(1).layers.iter().map(|l| l.id).collect::<Vec<_>>(), vec![top,bottom,middle]);
        let saved = serde_json::to_value(&session.doc).unwrap();
        let mut restored: anicraft_doc::Document = serde_json::from_value(saved).unwrap();
        restored.rebuild_scene_extensions();
        assert_eq!(restored.timeline(1).layers.iter().map(|l| l.id).collect::<Vec<_>>(), vec![top,bottom,middle]);
        session.execute("layer.move", &json!({"layer":middle.0,"before":bottom.0})).unwrap();
        assert_eq!(session.doc.timeline(1).layers.iter().map(|l| l.id).collect::<Vec<_>>(), vec![top,middle,bottom]);
        session.execute("layer.delete", &json!({"layer":middle.0,"confirm":true})).unwrap();
        assert_eq!(session.doc.timeline(1).layers.iter().map(|l| l.id).collect::<Vec<_>>(), vec![top,bottom]);
        assert!(session.doc.scenes[1].timeline.layers.is_empty());
        assert_eq!(session.doc.timeline(0).layers.iter().map(|l| l.id).collect::<Vec<_>>(), vec![top,bottom]);
    }

    #[test]
    fn oversized_scene_indices_are_errors_without_edits() {
        let mut s = Session::default();
        s.execute("scene.new", &json!({})).unwrap();
        s.execute("draw.rect", &json!({"x": 0, "y": 0, "w": 10, "h": 10})).unwrap();
        let before = s.doc.clone();
        let info = s.info();
        let params = json!({"scene": u64::MAX});
        assert!(s.confirmation("scene.delete", &params).is_none());
        for id in ["scene.select", "scene.duplicate", "scene.rename", "scene.delete", "scene.move_up", "scene.move_down"] {
            let mut p = params.clone();
            if id == "scene.rename" {
                p["name"] = json!("Renamed");
            }
            let error = s.execute(id, &p).unwrap_err();
            assert_eq!(error.to_string(), "there is no scene 18446744073709551616 (the movie has 2)", "{id}");
            assert_eq!(s.doc, before, "{id} changed the document");
            assert_eq!(s.info(), info, "{id} changed the view, revision or history");
        }
        assert_eq!(target_scene(&s, &json!({"scene": 0})).unwrap(), 0);
        assert_eq!(target_scene(&s, &json!({})).unwrap(), s.scene);
    }
}
