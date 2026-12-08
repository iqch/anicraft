//! Native geometry editing, keyframes, principal bone anchors, and live geometry export.
//! All changes are normal Session commands: the existing history owns Undo/Redo.
use crate::{CommandSpec, EngineError, Result, Session};
use crate::params::{opt_u64, opt_u32, opt_f32, opt_str};
use anicraft_doc::{NativeAnchor, NativeChannel, NativeTarget, NativeTrack, NativeRepresentation, NativeComponent, NativeBlend, PropertyKey, Easing};
use craft_nurbs::{NodeId, geom::Point};
use serde_json::{json, Value};
use std::sync::Arc;

pub fn specs() -> Vec<CommandSpec> {
    let c = |id, label, params, mutates, run| CommandSpec { id, label, menu: "", shortcut: None, params, mutates, run };
    vec![
        c("native.key", "Key Native Property", "{native, target:'object'|{'curve':id}|{'debris':id}, channel, frame:1-based, value, instance?:id}; frame-scoped key using the AniCraft easing contract", true, key as crate::RunFn),
        c("native.unkey", "Remove Native Property Key", "{native, target, channel, frame, instance?:id}", true, unkey),
        c("native.load_state", "Load NURBS State at Frame", "{native, frame:1-based, curve_file:CN.007 JSON}; one-time frame state import; incompatible animated topology is rejected", true, load_state),
        c("native.bind_anchor", "Bind NURBS Main Anchor", "{native, curve, bone, x, y, radius}; bind a principal attachment, not every control vertex", true, bind_anchor),
        c("native.unbind_anchor", "Unbind NURBS Anchor", "{native, anchor}", true, unbind_anchor),
        c("native.represent", "Convert Native Representation", "{native, kind:'colored_nurbs'|'region'|'raster_on_path', outer?, inner?, curve?, bitmap?}; Region is a live, nondestructive view; RasterOnPath uses a native AniCraft bitmap", true, represent),
        c("native.component_add", "Add Native Component", "{native, representation:{kind,...}, opacity?:0..1, blend?:'normal'|'multiply'|'screen', index?:position}; ordered non-destructive native composition", true, component_add),
        c("native.component_remove", "Remove Native Component", "{native, component}; returns to default representation when all components removed", true, component_remove),
        c("native.component_move", "Reorder Native Component", "{native, component, index}; index is 0-based", true, component_move),
        c("native.component_set", "Change Native Component", "{native, component, representation?, opacity?, blend?}", true, component_set),
        c("native.edit_debris", "Edit NURBS Debris", "{native, debris, blend?, scale?, offset?}; update authored binding non-destructively", true, edit_debris),
        c("native.create_curve", "Draw Native NURBS", "{symbol?:id,layer?:id,points?:[[x,y],...],closed?:bool,x0?,y0?,x1?,y1?}; commit one complete authored curve in a single undo step", true, create_curve),
        c("native.edit_control", "Edit NURBS Control", "{native, curve, index, frame?: 1-based, x?, y?, weight?, r?, g?, b?, a?}; frame>1 auto-keys one CV (position/weight/RGBA), omitted frame edits authored data", true, edit_control),
        c("native.break_apart", "Break Apart Native NURBS", "{native}; convert non-colored, non-animated geometry into ordinary AniCraft shapes (Bezier approximation)", true, break_apart),
        c("native.bake_bitmap", "Bake Native NURBS to Bitmap", "{native,frame:1-based,instance?:id}; produces separate AniCraft bitmap, preserves author CurveFile", true, bake_bitmap),
        c("native.length_opacity", "Edit NURBS Length Opacity", "{native,curve,points:[[u,alpha],...]}; editable longitudinal opacity, author RGB unaffected", true, length_opacity),
        c("native.profile", "Edit Colored NURBS Profile", "{native,curve,profile:'width'|'offset'|'opacity'|'length_opacity',points:[[u,value],...]}; preserve source topology", true, profile),
        c("native.colored", "Enable Colored NURBS", "{native,curve,enabled}; enable optional colored stroke only on request", true, colored),
        c("native.colored_options", "Set Colored NURBS Options", "{native,curve,offset_amount?,interpolation?,width_domain?,offset_domain?,gradient_domain?}; optional color-specific controls", true, colored_options),
        c("native.rename", "Rename Native NURBS", "{native,curve?,name}; rename the native object or an authored curve with Undo/Redo", true, rename),
        c("native.style", "Style Native NURBS", "{native,curve,fill?,stroke?,width?,opacity?,join?,cap?,miter_limit?}; fill/stroke are Craft NURBS Paint values", true, style),
        c("native.stack", "Native Layer Stacking", "{native, position:0-based slot among symbols/text/Hýdra} sets the native object's draw order between ordinary objects, above all Shapes", true, stack),
        c("native.transform", "Transform Native NURBS", "{native,matrix:[a,b,c,d,tx,ty]}; apply a stage-space affine to the native object", true, transform),
        c("native.translate_curve", "Move Native NURBS Curve", "{native,curve,dx,dy}; move just one authored curve within a multi-curve bundle", true, translate_curve),
        c("native.translate", "Move Native NURBS", "{native,dx,dy}; move the native object without touching its authored CurveFile", true, translate),
        c("native.edit_topology", "Edit NURBS Topology", "{native,curve,operation:'insert'|'append'|'remove'|'periodic'|'corners', parameter?, index?, periodic?, corners?}; keep pastes and typed CurveFile", true, edit_topology),
        c("native.evaluate", "Evaluate Native CurveFile", "{native, frame:1-based, instance?:id}; returns typed frame-scoped CurveFile without modifying the document", false, evaluate),
    ]
}

fn id(p: &Value, key: &str) -> Result<u64> {
    opt_u64(p, key)?.filter(|id| *id > 0).ok_or_else(|| EngineError::Param(format!("'{key}' must be a nonzero id")))
}
fn target(p: &Value) -> Result<NativeTarget> {
    let v = p.get("target").ok_or_else(|| EngineError::Param("missing target".into()))?;
    serde_json::from_value(v.clone()).map_err(|e| EngineError::Param(format!("native target: {e}")))
}
fn channel(p: &Value) -> Result<NativeChannel> {
    let v = p.get("channel").ok_or_else(|| EngineError::Param("missing channel".into()))?;
    serde_json::from_value(v.clone()).map_err(|e| EngineError::Param(format!("native channel: {e}")))
}
fn stack(s: &mut Session, p: &Value) -> Result<Value> {
    let native = id(p, "native")?;
    let mut obj = editable(s, native)?;
    let layer_id = match obj.owner {
        anicraft_doc::NativeOwner::Layer(id) => id,
        _ => return Err(EngineError::State("native stacking is supported on timeline layers".into())),
    };
    let layer = s.timeline().layer(layer_id).ok_or_else(|| EngineError::State("native layer not found".into()))?;
    if layer.locked { return Err(EngineError::State("native layer is locked".into())); }
    let total = layer.keyframe_at(s.frame).map_or(0, |key| key.elements.iter().filter(|e| !matches!(e.kind, anicraft_doc::ElementKind::Shape(_))).count());
    let position = opt_u64(p, "position")?.ok_or_else(|| EngineError::Param("position is required".into()))?;
    if position > total as u64 || position > u32::MAX as u64 { return Err(EngineError::Param(format!("position must be 0..{total}"))); }
    obj.stack_position = Some(position as u32);
    assign(s, obj)
}

fn editable(s: &Session, native: u64) -> Result<anicraft_doc::NativeNurbsObject> {
    s.doc.native_object(native).cloned().ok_or_else(|| EngineError::State(format!("no native object {native}")))
}
fn assign(s: &mut Session, object: anicraft_doc::NativeNurbsObject) -> Result<Value> {
    let native = object.id;
    object.validate().map_err(EngineError::Param)?;
    let old = s.doc.native_object(native).ok_or_else(|| EngineError::State(format!("no native object {native}")))?;
    let changed = *old != object;
    if changed {
        let target = Arc::make_mut(&mut s.doc.native_objects).iter_mut().find(|obj| obj.id == native)
            .ok_or_else(|| EngineError::State(format!("no native object {native}")))?;
        *target = object;
    }
    Ok(json!({"native":native,"changed":changed}))
}
/// Legacy R80–R91 native objects were always visible on their layer. Attaching them to
/// all existing keys preserves that appearance while enabling native F6/F7 editing.
pub(crate) fn adopt_legacy_on_layer(s: &mut Session, layer_id: anicraft_doc::LayerId) -> Result<()> {
    let ids: Vec<u64> = s.doc.native_objects.iter()
        .filter(|o| o.owner == anicraft_doc::NativeOwner::Layer(layer_id) && !o.keyed)
        .map(|o| o.id).collect();
    if ids.is_empty() || s.timeline().layer(layer_id).is_none() { return Ok(()); }
    {
        let layer = s.layer_mut(Some(layer_id))?;
        if layer.keyframes.is_empty() { return Ok(()); }
        for key in &mut layer.keyframes {
            let key = Arc::make_mut(key);
            for native in &ids { if !key.native_ids.contains(native) { key.native_ids.push(*native); } }
        }
    }
    for object in Arc::make_mut(&mut s.doc.native_objects) {
        if ids.contains(&object.id) { object.keyed = true; }
    }
    Ok(())
}

/// Creating or modifying a CV on a new timeline frame creates a real keyframe marker;
/// the authored ControlPoint is unchanged and the animated channels live in NativeTrack.
fn ensure_native_control_key(s: &mut Session, native: u64, frame: u32) -> Result<()> {
    if frame == 0 { return Err(EngineError::Param("native frames are 1-based".into())); }
    let owner = editable(s, native)?.owner;
    if let anicraft_doc::NativeOwner::Layer(layer_id) = owner {
        adopt_legacy_on_layer(s, layer_id)?;
        if s.timeline().layer(layer_id).is_none() { return Ok(()); }
        let layer = s.layer_mut(Some(layer_id))?;
        let frame = frame - 1;
        if layer.keyframe_starting_at(frame).is_none() {
            crate::cmds_timeline::insert_keyframe_at(layer, frame, true)?;
        }
        let index = layer.keyframe_index_at(frame).ok_or_else(|| EngineError::State("native edit needs an authored keyframe".into()))?;
        let key = layer.keyframe_mut(index).ok_or_else(|| EngineError::State("native keyframe missing".into()))?;
        if !key.native_ids.contains(&native) { key.native_ids.push(native); }
        if let Some(object) = Arc::make_mut(&mut s.doc.native_objects).iter_mut().find(|o| o.id == native) { object.keyed = true; }
    }
    Ok(())
}

pub(crate) fn attach_to_keyframe_at(s: &mut Session, owner: anicraft_doc::NativeOwner, native: u64, frame: u32) -> Result<()> {
    let zero_frame = frame.checked_sub(1).ok_or_else(|| EngineError::Param("native frame must be 1-based".into()))?;
    if let anicraft_doc::NativeOwner::Layer(layer_id) = owner {
        if s.timeline().layer(layer_id).is_none() { return Ok(()); }
        let layer = s.layer_mut(Some(layer_id))?;
        if layer.keyframe_starting_at(zero_frame).is_none() {
            crate::cmds_timeline::insert_keyframe_at(layer, zero_frame, true)?;
        }
        let index = layer.keyframe_index_at(zero_frame).ok_or_else(|| EngineError::State("no keyframe for native object".into()))?;
        let key = layer.keyframe_mut(index).ok_or_else(|| EngineError::State("native keyframe disappeared".into()))?;
        if !key.native_ids.contains(&native) { key.native_ids.push(native); }
        let stack_position = key.elements.iter().filter(|e| !matches!(e.kind, anicraft_doc::ElementKind::Shape(_))).count() as u32;
        if let Some(object) = Arc::make_mut(&mut s.doc.native_objects).iter_mut().find(|obj| obj.id == native) {
            object.keyed = true;
            if object.stack_position.is_none() { object.stack_position = Some(stack_position); }
        }
    }
    Ok(())
}

pub(crate) fn attach_to_keyframe(s: &mut Session, owner: anicraft_doc::NativeOwner, native: u64) -> Result<()> {
    attach_to_keyframe_at(s, owner, native, s.frame + 1)
}

/// A UI edit with a frame belongs to that frame in the existing Timeline.
/// Omitting frame deliberately edits the shared authored definition (headless API).
fn requested_frame(s: &mut Session, p: &Value, native: u64) -> Result<Option<u32>> {
    let frame = opt_u32(p, "frame")?;
    if let Some(frame) = frame { ensure_native_control_key(s, native, frame)?; }
    Ok(frame)
}

fn editable_curve_at(obj: &anicraft_doc::NativeNurbsObject, frame: Option<u32>) -> Result<craft_nurbs::CurveFile> {
    match frame {
        Some(frame) => obj.typed_curve_file_at(frame).map_err(EngineError::Param),
        None => obj.typed_curve_file().map_err(EngineError::Param),
    }
}

fn store_curve_at(obj: &mut anicraft_doc::NativeNurbsObject, frame: Option<u32>, file: craft_nurbs::CurveFile) -> Result<()> {
    file.validate().map_err(|e| EngineError::Param(e.to_string()))?;
    let value = serde_json::to_value(file).map_err(|e| EngineError::Param(e.to_string()))?;
    if let Some(frame) = frame { obj.frame_curve_files.insert(frame, value); }
    else { obj.curve_file = value; }
    Ok(())
}

fn get_tracks_mut<'a>(obj: &'a mut anicraft_doc::NativeNurbsObject, instance: Option<u64>) -> &'a mut Vec<NativeTrack> {
    match instance {
        Some(id) => obj.instance_overrides.entry(id).or_default(),
        None => &mut obj.tracks,
    }
}
fn key(s: &mut Session, p: &Value) -> Result<Value> {
    let native = id(p, "native")?;
    let target = target(p)?;
    let channel = channel(p)?;
    let frame = opt_u32(p, "frame")?.filter(|f| *f > 0).ok_or_else(|| EngineError::Param("frame must be 1-based".into()))?;
    let value = opt_f32(p, "value")?.ok_or_else(|| EngineError::Param("missing numeric value".into()))?;
    let instance = opt_u64(p, "instance")?;
    let ease = crate::params::opt_easing(p, "ease")?;
    if instance == Some(0) { return Err(EngineError::Param("instance must be nonzero".into())); }
    if instance.is_none() { ensure_native_control_key(s, native, frame)?; }
    let mut obj = editable(s, native)?;
    let tracks = get_tracks_mut(&mut obj, instance);
    if !tracks.iter().any(|t| t.target == target && t.channel == channel) {
        tracks.push(NativeTrack { target, channel, keys: Vec::new() });
    }
    let track = tracks.iter_mut().find(|t| t.target == target && t.channel == channel).ok_or_else(|| EngineError::State("native track allocation failed".into()))?;
    match track.keys.binary_search_by_key(&frame, |key| key.frame) {
        Ok(i) => { track.keys[i].value = value; if let Some(e) = &ease { track.keys[i].ease = e.clone(); } },
        Err(i) => {
            if track.keys.len() >= 10_000 { return Err(EngineError::Param("native track exceeds 10,000 keys".into())); }
            let ease_default = i.checked_sub(1).and_then(|n| track.keys.get(n)).map(|k| k.ease.clone()).unwrap_or(Easing::Linear);
            track.keys.insert(i, PropertyKey { frame, value, ease: ease.unwrap_or(ease_default) });
        }
    }
    assign(s, obj)
}
fn unkey(s: &mut Session, p: &Value) -> Result<Value> {
    let native = id(p, "native")?;
    let target = target(p)?;
    let channel = channel(p)?;
    let frame = opt_u32(p, "frame")?.filter(|f| *f > 0).ok_or_else(|| EngineError::Param("frame must be 1-based".into()))?;
    let instance = opt_u64(p, "instance")?;
    let mut obj = editable(s, native)?;
    let tracks = get_tracks_mut(&mut obj, instance);
    if let Some(track) = tracks.iter_mut().find(|t| t.target == target && t.channel == channel) {
        track.keys.retain(|key| key.frame != frame);
    }
    tracks.retain(|t| !t.keys.is_empty());
    if let Some(instance) = instance { if obj.instance_overrides.get(&instance).is_some_and(Vec::is_empty) { obj.instance_overrides.remove(&instance); } }
    assign(s, obj)
}
/// Compare authored topology by stable IDs and control counts, not the appearance
/// or the positions of the controls (those are precisely what a frame may change).
fn compatible_native_topology(a: &craft_nurbs::CurveFile, b: &craft_nurbs::CurveFile) -> bool {
    a.root == b.root && a.curves.len() == b.curves.len() && a.debris.len() == b.debris.len()
        && a.curves.iter().all(|curve| b.curves.iter().any(|other| other.id == curve.id && other.curve.path.controls().len() == curve.curve.path.controls().len()))
        && a.debris.iter().all(|debris| b.debris.iter().any(|other| other.id == debris.id))
}

/// Imported JSON is a one-time source; it is not referenced again after this command.
/// When animation already exists, replacing the whole curve topology may invalidate
/// control tracks and bone anchors. Refuse rather than silently discarding them.
fn load_state(s: &mut Session, p: &Value) -> Result<Value> {
    let native = id(p, "native")?;
    let frame = opt_u32(p, "frame")?.filter(|v| *v > 0).ok_or_else(|| EngineError::Param("frame must be 1-based".into()))?;
    let value = p.get("curve_file").cloned().filter(|v| !v.is_null())
        .ok_or_else(|| EngineError::Param("curve_file is required".into()))?;
    let json = serde_json::to_string(&value).map_err(|e| EngineError::Param(e.to_string()))?;
    if json.len() > anicraft_doc::MAX_CURVE_FILE_BYTES { return Err(EngineError::Param("native CurveFile exceeds 8 MiB".into())); }
    let incoming = craft_nurbs::CurveFile::from_json(&json).map_err(|e| EngineError::Param(e.to_string()))?;
    incoming.validate().map_err(|e| EngineError::Param(e.to_string()))?;
    let object = editable(s, native)?;
    // A full CurveFile snapshot cannot safely overwrite evaluated per-CV/curve
    // property tracks: those tracks are applied after a frame snapshot, causing
    // the imported values to be silently changed. Refuse until a key-aware
    // channel remapper is implemented; keep the source animation intact.
    if !object.tracks.is_empty() || !object.instance_overrides.is_empty() {
        return Err(EngineError::State("CurveFile import into NURBS with animated property tracks would overwrite or mask keyed values; import as a separate native object".into()));
    }
    let earlier = object.typed_curve_file_at(frame).map_err(EngineError::Param)?;
    let animated = !object.tracks.is_empty() || !object.instance_overrides.is_empty() || !object.anchors.is_empty()
        || !object.frame_curve_files.is_empty()
        || match object.owner {
            anicraft_doc::NativeOwner::Layer(layer) => s.timeline().layer(layer).is_some_and(|layer| layer.keyframes.iter().filter(|key| key.native_ids.contains(&native)).count() > 1),
            anicraft_doc::NativeOwner::Symbol(_) => false,
        };
    if animated && !compatible_native_topology(&earlier, &incoming) {
        return Err(EngineError::State("incompatible CurveFile topology while NURBS has animation: preserve curve IDs and control counts, or import as a separate native object".into()));
    }
    // Validate the entire proposed document state before creating any timeline key,
    // so an incompatible file cannot leave a partial edit behind on failure.
    let mut proposed = object;
    proposed.frame_curve_files.insert(frame, value);
    proposed.validate().map_err(EngineError::Param)?;
    ensure_native_control_key(s, native, frame)?;
    // Ensure the assignment preserves the keyed ownership that the Timeline
    // update may have established for an originally unkeyed native object.
    proposed.keyed = editable(s, native)?.keyed;
    assign(s, proposed)?;
    Ok(json!({"native":native,"frame":frame,"replaced":true}))
}

fn bind_anchor(s: &mut Session, p: &Value) -> Result<Value> {
    let native = id(p, "native")?;
    let curve = id(p, "curve")?;
    let bone = anicraft_doc::armature::BoneId(id(p, "bone")?);
    let x = opt_f32(p, "x")?.ok_or_else(|| EngineError::Param("missing x".into()))?;
    let y = opt_f32(p, "y")?.ok_or_else(|| EngineError::Param("missing y".into()))?;
    let radius = opt_f32(p, "radius")?.ok_or_else(|| EngineError::Param("missing radius".into()))?;
    let exists = s.doc.timelines().flat_map(|tl| tl.layers.iter()).any(|layer| layer.bone_data().is_some_and(|arm| arm.bone(bone).is_some()));
    if !exists { return Err(EngineError::Param("bone id not found in document armatures".into())); }
    let mut obj = editable(s, native)?;
    let anchor_id = s.doc.next_id.max(1);
    obj.anchors.push(NativeAnchor { id: anchor_id, curve, bone, position: [f64::from(x), f64::from(y)], radius: f64::from(radius) });
    obj.validate().map_err(EngineError::Param)?;
    let stable_id = s.doc.alloc_id();
    if let Some(last) = obj.anchors.last_mut() { last.id = stable_id; }
    assign(s, obj)?;
    Ok(json!({"native":native,"anchor":stable_id}))
}
fn unbind_anchor(s: &mut Session, p: &Value) -> Result<Value> {
    let native = id(p, "native")?;
    let anchor = id(p, "anchor")?;
    let mut obj = editable(s, native)?;
    obj.anchors.retain(|a| a.id != anchor);
    assign(s, obj)
}
fn represent(s: &mut Session, p: &Value) -> Result<Value> {
    let native = id(p, "native")?;
    let kind = opt_str(p, "kind")?.ok_or_else(|| EngineError::Param("missing representation kind".into()))?;
    let mut obj = editable(s, native)?;
    obj.representation = match kind {
        "colored_nurbs" => NativeRepresentation::ColoredNurbs,
        "region" => NativeRepresentation::Region { outer: id(p, "outer")?, inner: id(p, "inner")? },
        "raster_on_path" => {
            let curve = id(p, "curve")?;
            let bitmap = id(p, "bitmap")?;
            let image = s.doc.bitmap(anicraft_doc::BitmapId(bitmap)).ok_or_else(|| EngineError::Param("RasterOnPath bitmap does not exist in AniCraft".into()))?;
            let width = opt_u32(p, "width")?.unwrap_or(image.height);
            NativeRepresentation::RasterOnPath { curve, bitmap, width }
        },
        _ => return Err(EngineError::Param("representation must be colored_nurbs, region or raster_on_path".into())),
    };
    assign(s, obj)
}
fn component_representation(p: &Value) -> Result<NativeRepresentation> {
    let value = p.get("representation").ok_or_else(|| EngineError::Param("missing native component representation".into()))?;
    serde_json::from_value(value.clone()).map_err(|e| EngineError::Param(format!("native representation: {e}")))
}
fn component_blend(p: &Value) -> Result<Option<NativeBlend>> {
    p.get("blend").map(|value| serde_json::from_value(value.clone()).map_err(|e| EngineError::Param(format!("native component blend: {e}")))).transpose()
}
fn check_component_resource(s: &Session, representation: NativeRepresentation) -> Result<()> {
    if let NativeRepresentation::RasterOnPath { bitmap, .. } = representation {
        if s.doc.bitmap(anicraft_doc::BitmapId(bitmap)).is_none() {
            return Err(EngineError::Param("native component references a missing AniCraft bitmap".into()));
        }
    }
    Ok(())
}
fn component_add(s: &mut Session, p: &Value) -> Result<Value> {
    let native = id(p, "native")?;
    let representation = component_representation(p)?;
    check_component_resource(s, representation)?;
    let opacity = opt_f32(p, "opacity")?.unwrap_or(1.0);
    let blend = component_blend(p)?.unwrap_or_default();
    let mut obj = editable(s, native)?;
    let position = opt_u32(p, "index")?.map(|value| value as usize).unwrap_or(obj.components.len());
    if position > obj.components.len() { return Err(EngineError::Param("native component position is out of range".into())); }
    if obj.components.len() >= 64 { return Err(EngineError::Param("native components exceed 64".into())); }
    let candidate_id = s.doc.next_id.max(1);
    obj.components.insert(position, NativeComponent { id: candidate_id, representation, opacity, blend });
    obj.validate().map_err(EngineError::Param)?;
    let component = s.doc.alloc_id();
    if let Some(item) = obj.components.get_mut(position) { item.id = component; }
    assign(s, obj)?;
    Ok(json!({"native":native,"component":component,"index":position}))
}
fn component_remove(s: &mut Session, p: &Value) -> Result<Value> {
    let native = id(p, "native")?;
    let component = id(p, "component")?;
    let mut obj = editable(s, native)?;
    let count = obj.components.len();
    obj.components.retain(|entry| entry.id != component);
    if count == obj.components.len() { return Err(EngineError::Param("native component not found".into())); }
    assign(s, obj)
}
fn component_move(s: &mut Session, p: &Value) -> Result<Value> {
    let native = id(p, "native")?;
    let component = id(p, "component")?;
    let position = opt_u32(p, "index")?.ok_or_else(|| EngineError::Param("component position required".into()))? as usize;
    let mut obj = editable(s, native)?;
    if position >= obj.components.len() { return Err(EngineError::Param("native component position is out of range".into())); }
    let from = obj.components.iter().position(|item| item.id == component).ok_or_else(|| EngineError::Param("native component not found".into()))?;
    let item = obj.components.remove(from);
    obj.components.insert(position, item);
    assign(s, obj)
}
fn component_set(s: &mut Session, p: &Value) -> Result<Value> {
    let native = id(p, "native")?;
    let component = id(p, "component")?;
    let representation = if p.get("representation").is_some() {
        let new = component_representation(p)?;
        check_component_resource(s, new)?;
        Some(new)
    } else { None };
    let mut obj = editable(s, native)?;
    let item = obj.components.iter_mut().find(|item| item.id == component).ok_or_else(|| EngineError::Param("native component not found".into()))?;
    if let Some(new) = representation { item.representation = new; }
    if let Some(value) = opt_f32(p, "opacity")? { item.opacity = value; }
    if let Some(value) = component_blend(p)? { item.blend = value; }
    assign(s, obj)
}
fn edit_debris(s: &mut Session, p: &Value) -> Result<Value> {
    let native = id(p, "native")?;
    let debris = id(p, "debris")?;
    let frame = requested_frame(s, p, native)?;
    let mut obj = editable(s, native)?;
    let mut file = editable_curve_at(&obj, frame)?;
    let binding = file.debris.iter_mut().find(|binding| binding.id == NodeId(debris)).ok_or_else(|| EngineError::Param("native Debris not found".into()))?;
    let mut changed = false;
    if let Some(value) = opt_f32(p, "blend")? { binding.blend = f64::from(value); changed = true; }
    if let Some(value) = opt_f32(p, "scale")? { binding.scale = f64::from(value); changed = true; }
    if let Some(value) = opt_f32(p, "offset")? { binding.offset = f64::from(value); changed = true; }
    if !changed { return Err(EngineError::Param("no Debris attributes supplied".into())); }
    file.validate().map_err(|e| EngineError::Param(e.to_string()))?;
    store_curve_at(&mut obj, frame, file)?;
    assign(s, obj)
}

fn edit_control(s: &mut Session, p: &Value) -> Result<Value> {
    let native = id(p, "native")?;
    let curve_id = id(p, "curve")?;
    let index = opt_u32(p, "index")?.ok_or_else(|| EngineError::Param("index required".into()))? as usize;
    let frame = requested_frame(s, p, native)?;
    let mut obj = editable(s, native)?;
    let mut geometry = match frame {
        Some(frame) => obj.sampled(frame as f32, None).map_err(EngineError::Param)?.1,
        None => obj.typed_curve_file().map_err(EngineError::Param)?,
    };
    let curve = geometry.curves.iter_mut().find(|rec| rec.id == NodeId(curve_id))
        .ok_or_else(|| EngineError::Param("missing native curve".into()))?;
    let mut cp = *curve.curve.path.controls().get(index).ok_or_else(|| EngineError::Param("control index out of range".into()))?;
    let mut changed = false;
    for (name, slot) in [("r", 0), ("g", 1), ("b", 2), ("a", 3)] {
        if let Some(value) = opt_f32(p, name)? { cp.color[slot] = f64::from(value); changed = true; }
    }
    if let Some(x) = opt_f32(p, "x")? { cp.position = Point::new(f64::from(x), cp.position.y); changed = true; }
    if let Some(y) = opt_f32(p, "y")? { cp.position = Point::new(cp.position.x, f64::from(y)); changed = true; }
    if let Some(w) = opt_f32(p, "weight")? { cp.weight = f64::from(w); changed = true; }
    if !changed { return Err(EngineError::Param("no control attributes supplied".into())); }
    if let Some(frame) = frame {
        let authored = obj.typed_curve_file().map_err(EngineError::Param)?;
        let base = authored.curves.iter().find(|rec| rec.id == NodeId(curve_id))
            .and_then(|rec| rec.curve.path.controls().get(index)).copied();
        if let Some(base) = base {
            let target = NativeTarget::Control { curve: curve_id, index: index as u32 };
            for (field, channel, start, value) in [
                ("x", NativeChannel::ControlX, base.position.x, cp.position.x),
                ("y", NativeChannel::ControlY, base.position.y, cp.position.y),
                ("weight", NativeChannel::ControlWeight, base.weight, cp.weight),
                ("r", NativeChannel::ControlRed, base.color[0], cp.color[0]),
                ("g", NativeChannel::ControlGreen, base.color[1], cp.color[1]),
                ("b", NativeChannel::ControlBlue, base.color[2], cp.color[2]),
                ("a", NativeChannel::ControlAlpha, base.color[3], cp.color[3]),
            ] {
                if p.get(field).is_none() { continue; }
                if !obj.tracks.iter().any(|t| t.target == target && t.channel == channel) {
                    let keys = if frame > 1 { vec![PropertyKey { frame: 1, value: start as f32, ease: Easing::Linear }] } else { Vec::new() };
                    obj.tracks.push(NativeTrack { target, channel, keys });
                }
                let track = obj.tracks.iter_mut().find(|t| t.target == target && t.channel == channel)
                    .ok_or_else(|| EngineError::State("native control track unavailable".into()))?;
                match track.keys.binary_search_by_key(&frame, |key| key.frame) {
                    Ok(i) => track.keys[i].value = value as f32,
                    Err(i) => track.keys.insert(i, PropertyKey { frame, value: value as f32, ease: Easing::Linear }),
                }
            }
        } else {
            // A newly inserted CV exists only in a frame-local topology state.
            curve.curve.path = curve.curve.path.set_control(index, cp).map_err(|e| EngineError::Param(e.to_string()))?;
            store_curve_at(&mut obj, Some(frame), geometry)?;
        }
    } else {
        curve.curve.path = curve.curve.path.set_control(index, cp).map_err(|e| EngineError::Param(e.to_string()))?;
        store_curve_at(&mut obj, None, geometry)?;
    }
    assign(s, obj)
}

fn bake_bitmap(s: &mut Session, p: &Value) -> Result<Value> {
    let native = id(p, "native")?;
    let frame = opt_f32(p, "frame")?.ok_or_else(|| EngineError::Param("one-based frame is required".into()))?;
    let instance = opt_u64(p, "instance")?;
    let baked = s.doc.bake_native_rgba(native, frame, instance).map_err(EngineError::Param)?;
    let id = anicraft_doc::BitmapId(s.doc.next_id.max(1));
    let bitmap = anicraft_doc::Bitmap::from_rgba(id, format!("Native {native} frame {frame}"), baked.width, baked.height, baked.rgba)
        .ok_or_else(|| EngineError::Param("unable to encode native baked bitmap".into()))?;
    let allocated = s.doc.alloc_id();
    if allocated != id.0 { return Err(EngineError::State("native baked bitmap ID allocation failed".into())); }
    s.doc.bitmaps.push(Arc::new(bitmap));
    let transform = s.doc.native_object(native).ok_or_else(|| EngineError::State("native source disappeared".into()))?.transform;
    Ok(json!({"bitmap":allocated,"origin":[baked.x,baked.y],"width":baked.width,"height":baked.height,"transform":transform,"source":native,"frame":frame}))
}

/// Rebase the newly authored control polygon around its bounding-box centre.
/// This is a change of coordinates, not a geometry transform or a CV bake.
fn centre_new_curve(coords: &[[f64; 2]]) -> (Vec<[f64; 2]>, [f64; 2]) {
    let mut min = [f64::INFINITY; 2];
    let mut max = [f64::NEG_INFINITY; 2];
    for p in coords {
        for axis in 0..2 {
            min[axis] = min[axis].min(p[axis]);
            max[axis] = max[axis].max(p[axis]);
        }
    }
    let centre = [(min[0] + max[0]) * 0.5, (min[1] + max[1]) * 0.5];
    (coords.iter().map(|p| [p[0] - centre[0], p[1] - centre[1]]).collect(), centre)
}

fn create_curve(s: &mut Session, p: &Value) -> Result<Value> {
    let owner = match (opt_u64(p, "symbol")?, opt_u64(p, "layer")?) {
        (Some(id), None) if id > 0 => anicraft_doc::NativeOwner::Symbol(anicraft_doc::SymbolId(id)),
        (None, Some(id)) if id > 0 => anicraft_doc::NativeOwner::Layer(anicraft_doc::LayerId(id)),
        _ => return Err(EngineError::Param("specify exactly one native owner (symbol or layer)".into())),
    };
    let coords: Vec<[f64; 2]> = if let Some(value) = p.get("points") {
        serde_json::from_value(value.clone()).map_err(|e| EngineError::Param(format!("points: {e}")))?
    } else {
        let pos = ["x0", "y0", "x1", "y1"].iter().map(|key| opt_f32(p, key)?.ok_or_else(|| EngineError::Param(format!("missing {key}")))).collect::<Result<Vec<_>>>()?;
        vec![[f64::from(pos[0]), f64::from(pos[1])], [f64::from(pos[2]), f64::from(pos[3])]]
    };
    if !(2..=16_384).contains(&coords.len()) || coords.iter().flatten().any(|v| !v.is_finite() || v.abs() > 1.0e8) || coords.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(EngineError::Param("a native curve requires 2..=16384 distinct consecutive finite points".into()));
    }
    let closed = p.get("closed").and_then(Value::as_bool).unwrap_or(false);
    // Rebase exactly once. A second rebase erases the original world-space centre
    // and makes the newly authored curve jump towards stage origin at commit.
    let (coords, centre) = centre_new_curve(&coords);
    let controls: Vec<craft_nurbs::ControlPoint> = coords.iter().map(|v| craft_nurbs::ControlPoint::new(Point::new(v[0], v[1]), 1.0)).collect();
    let path = craft_nurbs::NurbsPath::from_controls(controls).map_err(|e| EngineError::Param(e.to_string()))?;
    let path = path.with_periodic(closed).map_err(|e| EngineError::Param(e.to_string()))?;
    // NurbsPath::from_controls chooses min(number of CVs - 1, 3) by contract.
    let appearance = if let Some(value) = p.get("appearance") {
        serde_json::from_value::<craft_nurbs::model::Appearance>(value.clone()).map_err(|e| EngineError::Param(format!("appearance: {e}")))?
    } else { craft_nurbs::model::Appearance { fill: craft_nurbs::color::Paint::None, stroke: craft_nurbs::model::StrokeStyle::new(craft_nurbs::color::Paint::solid(craft_nurbs::color::Color::WHITE), 5.0) } };
    let curve = craft_nurbs::model::Curve {
        path,
        xf: craft_nurbs::geom::Affine::IDENTITY,
        appearance,
        colored: None, opacity: 1.0, visible: true,
    };
    let mut file = craft_nurbs::CurveFile::new(curve);
    let timeline = crate::native_namespace::timeline_of(&s.doc, owner).ok_or_else(|| EngineError::State("missing native owner timeline".into()))?;
    let name = crate::native_namespace::unique(&s.doc, timeline, s.frame, "Curve");
    if let Some(record) = file.curves.first_mut() { record.name = name.clone(); }
    let json = serde_json::to_value(file).map_err(|e| EngineError::Param(e.to_string()))?;
    let native = s.doc.add_native_curve_file(owner, name, json).map_err(EngineError::Param)?;
    // The origin becomes the object's registration point. No additional animation key
    // is needed: this is the rest transform of a newly constructed object.
    if let Some(obj) = Arc::make_mut(&mut s.doc.native_objects).iter_mut().find(|obj| obj.id == native) {
        obj.transform = anicraft_geom::Affine::translate(centre[0] as f32, centre[1] as f32);
    }
    attach_to_keyframe(s, owner, native)?;
    Ok(json!({"native": native, "curve": 1}))
}

/// Write stage-space native transforms to AniCraft's ordinary keyframes. These channels
/// reuse PropertyKey/Easing; no mutation of authored CurveFile or CV topology occurs.
/// Missing tracks receive a frame-1 rest value, so first edits at later frames animate
/// from the original state instead of snapping to the first edited frame.
fn key_transform_channels(s: &mut Session, native: u64, frame: u32, xf: anicraft_geom::Affine, channels: &[(NativeChannel, usize)]) -> Result<Value> {
    if frame == 0 || frame > 1_000_000 { return Err(EngineError::Param("native frame must be 1..=1000000".into())); }
    ensure_native_control_key(s, native, frame)?;
    let mut obj = editable(s, native)?;
    for &(channel, index) in channels {
        let tracks = &mut obj.tracks;
        if !tracks.iter().any(|t| t.target == NativeTarget::Object && t.channel == channel) {
            tracks.push(NativeTrack { target: NativeTarget::Object, channel, keys: vec![PropertyKey { frame: 1, value: obj.transform.m[index], ease: Easing::Linear }] });
        }
        let track = tracks.iter_mut().find(|t| t.target == NativeTarget::Object && t.channel == channel)
            .ok_or_else(|| EngineError::State("native transform channel not allocated".into()))?;
        match track.keys.binary_search_by_key(&frame, |key| key.frame) {
            Ok(i) => track.keys[i].value = xf.m[index],
            Err(i) => {
                if track.keys.len() >= 10_000 { return Err(EngineError::Param("too many native transform keys".into())); }
                track.keys.insert(i, PropertyKey { frame, value: xf.m[index], ease: Easing::Linear });
            }
        }
    }
    assign(s, obj)
}

/// A loss-aware conversion to ordinary editable AniCraft shapes. Craft NURBS supplies
/// bounded Bézier approximation, rather than treating the control polygon as the outline.
/// Animated, colored and composited sources are rejected; they need explicit Bake/Trace.
fn break_apart(s: &mut Session, p: &Value) -> Result<Value> {
    use anicraft_doc::{Element, ElementId, ElementKind, NativeOwner, Paint as DocPaint, Rgba, Shape, Stroke as DocStroke};
    use anicraft_geom::{Path as DocPath, Vec2};
    use craft_nurbs::geom::PathEl;
    let native = id(p, "native")?;
    let obj = editable(s, native)?;
    match obj.owner {
        NativeOwner::Layer(layer) if layer == s.layer => {},
        _ => return Err(EngineError::State("Break Apart NURBS requires an object on the active layer".into())),
    }
    // Stage drags at frame 1 generate one-key transform tracks, even though
    // there is no animation. These are static authoring values and must not
    // block Break Apart or make it revert to the pre-drag rest transform.
    // Multi-key tracks are real animation and still require Bake.
    let static_tracks = obj.tracks.iter().all(|track| track.keys.len() == 1 && track.keys[0].frame == 1);
    let (obj, file) = obj.sampled(1.0, None).map_err(EngineError::Param)?;
    if !matches!(obj.representation, NativeRepresentation::ColoredNurbs) || !obj.components.is_empty()
        || !static_tracks || !obj.instance_overrides.is_empty() || !obj.anchors.is_empty()
        || !file.debris.is_empty() || file.curves.iter().any(|r| r.curve.colored.is_some()) {
        return Err(EngineError::State("Break Apart supports ordinary static NURBS only; use explicit Bake for colored, keyed or composited curves".into()));
    }
    let color = |paint: &craft_nurbs::color::Paint, alpha: f32| -> Result<Option<Rgba>> {
        match paint {
            craft_nurbs::color::Paint::None => Ok(None),
            craft_nurbs::color::Paint::Solid { color, .. } => {
                let [r,g,b] = color.to_rgb();
                Ok(Some(Rgba::new(r, g, b, alpha.clamp(0.0, 1.0))))
            },
            _ => Err(EngineError::Param("Break Apart requires solid paints; use Bake for gradient or patterned NURBS".into())),
        }
    };
    // Build every shape first; only then touch document ownership.
    let mut shapes = Vec::new();
    for record in &file.curves {
        let curve = &record.curve;
        if !curve.visible { continue; }
        let bez = curve.path.to_bezpath(0.025).map_err(|e| EngineError::Param(e.to_string()))?;
        if bez.elements().len() > 16384 { return Err(EngineError::Param("Break Apart curve is too complex".into())); }
        let mut path = DocPath::new();
        // Keep the native object's transform on the resulting Element, rather
        // than baking it into the path: anisotropic scale and rotations must
        // also transform the raw stroke like the original native object.
        let point = |p: craft_nurbs::geom::Point| {
            let local = curve.xf * p;
            Vec2::new(local.x as f32, local.y as f32)
        };
        for el in bez.elements() {
            match *el {
                PathEl::MoveTo(v) => { path.move_to(point(v)); },
                PathEl::LineTo(v) => { path.line_to(point(v)); },
                PathEl::QuadTo(c, v) => { path.quad_to(point(c), point(v)); },
                PathEl::CurveTo(c1, c2, v) => { path.cubic_to(point(c1), point(c2), point(v)); },
                PathEl::ClosePath => { path.close(); },
            }
        }
        let alpha = (obj.opacity * curve.opacity).clamp(0.0, 1.0);
        let fill = color(&curve.appearance.fill, alpha)?.map(DocPaint::Solid);
        let stroke_color = color(&curve.appearance.stroke.paint, alpha)?;
        let stroke = stroke_color.map(|rgba| {
            let style = &curve.appearance.stroke;
            let mut converted = DocStroke::new(rgba, style.width as f32);
            converted.style.cap = match style.cap {
                craft_nurbs::model::LineCap::Butt => anicraft_doc::Cap::Butt,
                craft_nurbs::model::LineCap::Round => anicraft_doc::Cap::Round,
                craft_nurbs::model::LineCap::Square => anicraft_doc::Cap::Square,
            };
            converted.style.join = match style.join {
                craft_nurbs::model::LineJoin::Miter => anicraft_doc::Join::Miter,
                craft_nurbs::model::LineJoin::Round => anicraft_doc::Join::Round,
                craft_nurbs::model::LineJoin::Bevel => anicraft_doc::Join::Bevel,
            };
            converted.style.miter_limit = style.miter_limit as f32;
            converted
        });
        shapes.push((record.name.clone(), path, fill, stroke));
    }
    if shapes.is_empty() { return Err(EngineError::State("no visible curves to break apart".into())); }
    let count = shapes.len();
    // Raw shapes are merge=true, unlike Drawing Objects created by add_shape
    // with object=true. Insert as a single merge batch, preserving selection
    // and the exact authored affine across all resulting shapes.
    let mut elements = Vec::with_capacity(count);
    for (name, path, fill, stroke) in shapes {
        elements.push(Element {
            id: ElementId(s.doc.alloc_id()), name, transform: obj.transform,
            color: Default::default(),
            kind: ElementKind::Shape(Shape {
                path: Arc::new(path), fill, stroke,
                fill_rule: Default::default(), merge: true, warp: None,
            }),
        });
    }
    let converted = crate::merge::merge_in(s, elements)?;
    if !s.doc.remove_native_object(native) { return Err(EngineError::State("native source disappeared during Break Apart".into())); }
    s.select_only(converted.iter().copied());
    Ok(json!({"native":native,"shapes":count,"elements":converted.iter().map(|id| id.0).collect::<Vec<_>>()}))
}

fn translate(s: &mut Session, p: &Value) -> Result<Value> {
    let native = id(p, "native")?;
    let dx = opt_f32(p, "dx")?.ok_or_else(|| EngineError::Param("dx is required".into()))?;
    let dy = opt_f32(p, "dy")?.ok_or_else(|| EngineError::Param("dy is required".into()))?;
    if !dx.is_finite() || !dy.is_finite() { return Err(EngineError::Param("translation must be finite".into())); }
    if let Some(frame) = opt_u32(p, "frame")? {
        let obj = editable(s, native)?;
        let (shown, _) = obj.sampled(frame as f32, None).map_err(EngineError::Param)?;
        let mut xf = shown.transform;
        xf.m[4] += dx;
        xf.m[5] += dy;
        return key_transform_channels(s, native, frame, xf, &[(NativeChannel::X, 4), (NativeChannel::Y, 5)]);
    }
    let mut obj = editable(s, native)?;
    obj.transform.m[4] += dx;
    obj.transform.m[5] += dy;
    assign(s, obj)
}

fn transform(s: &mut Session, p: &Value) -> Result<Value> {
    let native = id(p, "native")?;
    let matrix: [f32;6] = serde_json::from_value(p.get("matrix").cloned().ok_or_else(|| EngineError::Param("transform matrix required".into()))?)
        .map_err(|e| EngineError::Param(format!("matrix: {e}")))?;
    let xf = anicraft_geom::Affine { m: matrix };
    if !xf.is_finite() || xf.determinant().abs() < 1.0e-8 { return Err(EngineError::Param("singular/nonfinite native transform".into())); }
    if let Some(frame) = opt_u32(p, "frame")? {
        let obj = editable(s, native)?;
        let (shown, _) = obj.sampled(frame as f32, None).map_err(EngineError::Param)?;
        let total = xf.mul(&shown.transform);
        if !total.is_finite() || total.determinant().abs() < 1.0e-8 { return Err(EngineError::Param("invalid animated native transform".into())); }
        return key_transform_channels(s, native, frame, total, &[
            (NativeChannel::TransformA, 0), (NativeChannel::TransformB, 1),
            (NativeChannel::TransformC, 2), (NativeChannel::TransformD, 3),
            (NativeChannel::X, 4), (NativeChannel::Y, 5),
        ]);
    }
    let mut object = editable(s, native)?;
    object.transform = xf.mul(&object.transform);
    assign(s, object)
}

fn translate_curve(s: &mut Session, p: &Value) -> Result<Value> {
    let native = id(p, "native")?;
    let curve_id = id(p, "curve")?;
    let dx = opt_f32(p, "dx")?.ok_or_else(|| EngineError::Param("dx required".into()))?;
    let dy = opt_f32(p, "dy")?.ok_or_else(|| EngineError::Param("dy required".into()))?;
    if !dx.is_finite() || !dy.is_finite() { return Err(EngineError::Param("finite translation required".into())); }
    let frame = requested_frame(s, p, native)?;
    let mut obj = editable(s, native)?;
    let mut file = editable_curve_at(&obj, frame)?;
    let inverse = obj.transform.inverse().ok_or_else(|| EngineError::Param("native transform cannot be inverted".into()))?;
    let local = inverse.apply_vector(anicraft_geom::Vec2::new(dx, dy));
    let record = file.curves.iter_mut().find(|r| r.id == NodeId(curve_id)).ok_or_else(|| EngineError::Param("missing native curve".into()))?;
    let transform = &mut record.curve.xf;
    *transform = craft_nurbs::geom::Affine::translate((f64::from(local.x), f64::from(local.y))) * *transform;
    file.validate().map_err(|e| EngineError::Param(e.to_string()))?;
    store_curve_at(&mut obj, frame, file)?;
    assign(s, obj)
}

fn rename(s: &mut Session, p: &Value) -> Result<Value> {
    let native = id(p, "native")?;
    let name = opt_str(p, "name")?.ok_or_else(|| EngineError::Param("name is required".into()))?;
    if name.trim().is_empty() || name.chars().count() > 256 { return Err(EngineError::Param("native name must have 1..=256 characters".into())); }
    if p.get("curve").is_some() { requested_frame(s, p, native)?; }
    let mut obj = editable(s, native)?;
    let curve = opt_u64(p, "curve")?.or(obj.root_id()).ok_or_else(|| EngineError::Param("missing native root curve".into()))?;
    let timeline = crate::native_namespace::timeline_of(&s.doc, obj.owner).ok_or_else(|| EngineError::State("missing native owner timeline".into()))?;
    if crate::native_namespace::taken(&s.doc, timeline, s.frame, name, None, Some((native, curve))) {
        return Err(EngineError::Param("curve name conflicts with another curve or MovieClip instance in this frame".into()));
    }
    obj.rename_curve(curve, name).map_err(EngineError::Param)?;
    assign(s, obj)
}

fn style(s: &mut Session, p: &Value) -> Result<Value> {
    let native = id(p, "native")?;
    let curve_id = id(p, "curve")?;
    let frame = requested_frame(s, p, native)?;
    let mut obj = editable(s, native)?;
    let mut file = editable_curve_at(&obj, frame)?;
    let record = file.curves.iter_mut().find(|rec| rec.id == NodeId(curve_id)).ok_or_else(|| EngineError::Param("native curve not found".into()))?;
    let mut changed = false;
    if let Some(value) = p.get("fill") {
        record.curve.appearance.fill = serde_json::from_value(value.clone()).map_err(|e| EngineError::Param(format!("fill: {e}")))?;
        changed = true;
    }
    if let Some(value) = p.get("stroke") {
        record.curve.appearance.stroke.paint = serde_json::from_value(value.clone()).map_err(|e| EngineError::Param(format!("stroke: {e}")))?;
        changed = true;
    }
    if let Some(value) = opt_f32(p, "width")? {
        if !value.is_finite() || !(0.0..=100_000.0).contains(&value) { return Err(EngineError::Param("stroke width must be within 0..100000".into())); }
        record.curve.appearance.stroke.width = f64::from(value);
        changed = true;
    }
    if let Some(value) = opt_f32(p, "opacity")? {
        if !value.is_finite() || !(0.0..=1.0).contains(&value) { return Err(EngineError::Param("opacity must be within 0..1".into())); }
        record.curve.opacity = value;
        changed = true;
    }
    if let Some(join) = p.get("join") {
        record.curve.appearance.stroke.join = serde_json::from_value(join.clone()).map_err(|e| EngineError::Param(format!("join: {e}")))?;
        changed = true;
    }
    if let Some(cap) = p.get("cap") {
        record.curve.appearance.stroke.cap = serde_json::from_value(cap.clone()).map_err(|e| EngineError::Param(format!("cap: {e}")))?;
        changed = true;
    }
    if let Some(value) = opt_f32(p, "miter_limit")? {
        if !value.is_finite() || !(1.0..=1000.0).contains(&value) { return Err(EngineError::Param("miter limit must be within 1..1000".into())); }
        record.curve.appearance.stroke.miter_limit = f64::from(value);
        changed = true;
    }
    if !changed { return Err(EngineError::Param("no style attributes supplied".into())); }
    file.validate().map_err(|e| EngineError::Param(e.to_string()))?;
    store_curve_at(&mut obj, frame, file)?;
    assign(s, obj)
}

fn colored(s: &mut Session, p: &Value) -> Result<Value> {
    let native = id(p, "native")?;
    let curve_id = id(p, "curve")?;
    let enabled: bool = serde_json::from_value(p.get("enabled").cloned().ok_or_else(|| EngineError::Param("enabled is required".into()))?)
        .map_err(|e| EngineError::Param(e.to_string()))?;
    let frame = requested_frame(s, p, native)?;
    let mut obj = editable(s, native)?;
    let mut file = editable_curve_at(&obj, frame)?;
    let record = file.curves.iter_mut().find(|rec| rec.id == NodeId(curve_id)).ok_or_else(|| EngineError::Param("native curve not found".into()))?;
    if enabled {
        if record.curve.colored.is_none() {
            let previous = if frame.is_some() {
                obj.inactive_colored.get(&curve_id).cloned().or_else(|| obj.typed_curve_file().ok().and_then(|base| base.curve(NodeId(curve_id)).and_then(|r| r.colored.clone())))
            } else { obj.inactive_colored.remove(&curve_id) };
            record.curve.colored = Some(previous.unwrap_or_default());
        }
    } else if let Some(previous) = record.curve.colored.take() {
        if frame.is_none() { obj.inactive_colored.insert(curve_id, previous); }
    }
    store_curve_at(&mut obj, frame, file)?;
    assign(s, obj)
}

fn colored_options(s: &mut Session, p: &Value) -> Result<Value> {
    let native = id(p, "native")?;
    let curve_id = id(p, "curve")?;
    let frame = requested_frame(s, p, native)?;
    let mut obj = editable(s, native)?;
    let mut file = editable_curve_at(&obj, frame)?;
    let record = file.curves.iter_mut().find(|rec| rec.id == NodeId(curve_id)).ok_or_else(|| EngineError::Param("native curve not found".into()))?;
    let colored = record.curve.colored.as_mut().ok_or_else(|| EngineError::Param("enable Colored NURBS first".into()))?;
    let mut changed = false;
    if let Some(amount) = opt_f32(p, "offset_amount")? {
        if !amount.is_finite() || amount.abs() > 1.0e6 { return Err(EngineError::Param("offset amount must be finite and within 1e6".into())); }
        colored.offset_amount = f64::from(amount);
        changed = true;
    }
    if let Some(value) = p.get("interpolation") {
        colored.interpolation = serde_json::from_value(value.clone()).map_err(|e| EngineError::Param(format!("interpolation: {e}")))?;
        changed = true;
    }
    for field in ["width_domain", "offset_domain", "gradient_domain"] {
        if let Some(value) = p.get(field) {
            let domain = serde_json::from_value(value.clone()).map_err(|e| EngineError::Param(format!("{field}: {e}")))?;
            match field { "width_domain" => colored.width_domain = domain, "offset_domain" => colored.offset_domain = domain, _ => colored.gradient_domain = domain };
            changed = true;
        }
    }
    if !changed { return Err(EngineError::Param("no colored options supplied".into())); }
    file.validate().map_err(|e| EngineError::Param(e.to_string()))?;
    store_curve_at(&mut obj, frame, file)?;
    assign(s, obj)
}

fn profile(s: &mut Session, p: &Value) -> Result<Value> {
    let native = id(p, "native")?;
    let curve_id = id(p, "curve")?;
    let kind = opt_str(p, "profile")?.ok_or_else(|| EngineError::Param("profile is required".into()))?;
    let points: Vec<[f64; 2]> = serde_json::from_value(p.get("points").cloned().ok_or_else(|| EngineError::Param("profile points are required".into()))?)
        .map_err(|e| EngineError::Param(format!("profile: {e}")))?;
    let edited = craft_nurbs::colored::Profile { points };
    let range = match kind { "width" => (0.0, 2.0), "offset" => (-1.0, 1.0), "opacity" | "length_opacity" => (0.0, 1.0), _ => return Err(EngineError::Param("unknown colored profile".into())) };
    if !edited.valid(range.0, range.1) { return Err(EngineError::Param("invalid profile: endpoints, ordering, length or value range".into())); }
    let frame = requested_frame(s, p, native)?;
    let mut obj = editable(s, native)?;
    let mut file = editable_curve_at(&obj, frame)?;
    let record = file.curves.iter_mut().find(|rec| rec.id == NodeId(curve_id)).ok_or_else(|| EngineError::Param("native curve not found".into()))?;
    let colored = record.curve.colored.as_mut().ok_or_else(|| EngineError::Param("enable Colored NURBS first".into()))?;
    match kind { "width" => colored.width = edited, "offset" => colored.offset = edited, "opacity" => colored.opacity = edited, _ => colored.length_opacity = edited };
    file.validate().map_err(|e| EngineError::Param(e.to_string()))?;
    store_curve_at(&mut obj, frame, file)?;
    assign(s, obj)
}

fn length_opacity(s: &mut Session, p: &Value) -> Result<Value> {
    let native = id(p, "native")?;
    let curve_id = id(p, "curve")?;
    let points: Vec<[f64;2]> = serde_json::from_value(p.get("points").cloned().ok_or_else(|| EngineError::Param("length opacity points required".into()))?)
        .map_err(|e| EngineError::Param(format!("length opacity profile: {e}")))?;
    let profile = craft_nurbs::colored::Profile { points };
    if !profile.valid(0.0, 1.0) { return Err(EngineError::Param("length opacity points must start at 0, end at 1, be strictly ordered and have alpha 0..1".into())); }
    let frame = requested_frame(s, p, native)?;
    let mut obj = editable(s, native)?;
    let mut file = editable_curve_at(&obj, frame)?;
    let curve = file.curves.iter_mut().find(|rec| rec.id == NodeId(curve_id)).ok_or_else(|| EngineError::Param("native curve not found".into()))?;
    let colored = curve.curve.colored.get_or_insert_with(craft_nurbs::colored::ColorStroke::default);
    colored.length_opacity = profile;
    file.validate().map_err(|e| EngineError::Param(e.to_string()))?;
    store_curve_at(&mut obj, frame, file)?;
    assign(s, obj)
}
fn edit_topology(s: &mut Session, p: &Value) -> Result<Value> {
    let native = id(p, "native")?;
    let curve_id = id(p, "curve")?;
    let operation = opt_str(p, "operation")?.ok_or_else(|| EngineError::Param("topology operation is required".into()))?;
    let frame = requested_frame(s, p, native)?;
    let mut obj = editable(s, native)?;
    let mut file = editable_curve_at(&obj, frame)?;
    let record = file.curves.iter_mut().find(|rec| rec.id == NodeId(curve_id)).ok_or_else(|| EngineError::Param("native curve not found".into()))?;
    let path = &record.curve.path;
    if matches!(operation, "insert" | "append" | "remove") && obj.tracks.iter().chain(obj.instance_overrides.values().flatten()).any(|track| matches!(track.target, NativeTarget::Control { curve, .. } if curve == curve_id)) {
        return Err(EngineError::Param("animated NURBS controls require key-aware topology remapping before adding/removing CVs".into()));
    }
    let new = match operation {
        "insert" => {
            let u = opt_f32(p, "parameter")?.ok_or_else(|| EngineError::Param("insert needs parameter 0..1".into()))?;
            path.insert_vertex(f64::from(u))
        }
        "append" => {
            let cp = *path.controls().last().ok_or_else(|| EngineError::Param("no control points".into()))?;
            path.append_control(cp)
        }
        "remove" => {
            let idx = opt_u32(p, "index")?.ok_or_else(|| EngineError::Param("remove needs index".into()))? as usize;
            if idx >= path.controls().len() || path.controls().len() <= 2 { return Err(EngineError::Param("cannot remove control (minimum two vertices)".into())); }
            let mut controls = path.controls().to_vec();
            controls.remove(idx);
            let corners = path.corners().iter().filter(|&&i| i != idx).map(|&i| if i > idx { i-1 } else { i }).collect();
            craft_nurbs::NurbsPath::with_topology(controls, corners, path.is_periodic())
        }
        "periodic" => {
            let periodic: bool = serde_json::from_value(p.get("periodic").cloned().ok_or_else(|| EngineError::Param("periodic value required".into()))?)
                .map_err(|e| EngineError::Param(e.to_string()))?;
            path.with_periodic(periodic)
        }
        "corners" => {
            let corners: Vec<usize> = serde_json::from_value(p.get("corners").cloned().ok_or_else(|| EngineError::Param("corners array required".into()))?)
                .map_err(|e| EngineError::Param(e.to_string()))?;
            craft_nurbs::NurbsPath::with_topology(path.controls().to_vec(), corners, path.is_periodic())
        }
        "toggle_corner" => {
            let idx = opt_u32(p, "index")?.ok_or_else(|| EngineError::Param("toggle_corner needs a control index".into()))? as usize;
            path.toggle_corner(idx)
        }
        _ => return Err(EngineError::Param("unknown topology operation (insert, append, remove, periodic, corners or toggle_corner)".into())),
    }.map_err(|e| EngineError::Param(e.to_string()))?;
    // Preserve paste trees for topology-preserving library methods. Destructive edits
    // of a pasted topology are rejected until an explicit materialize step is chosen.
    if !path.pastes().is_empty() && matches!(operation, "remove" | "corners") {
        return Err(EngineError::Param("removing controls or changing corners with pasted children requires explicit materialization".into()));
    }
    record.curve.path = new;
    file.validate().map_err(|e| EngineError::Param(e.to_string()))?;
    store_curve_at(&mut obj, frame, file)?;
    assign(s, obj)
}

fn evaluate(s: &mut Session, p: &Value) -> Result<Value> {
    let native = id(p, "native")?;
    let frame = opt_f32(p, "frame")?.filter(|f| *f >= 1.0).ok_or_else(|| EngineError::Param("frame must be >= 1 (fractional allowed)".into()))?;
    let instance = opt_u64(p, "instance")?;
    let obj = s.doc.native_object(native).ok_or_else(|| EngineError::State(format!("no native object {native}")))?;
    let (sampled, geometry) = obj.sampled(frame, instance).map_err(EngineError::Param)?;
    Ok(json!({"native": native, "frame": frame, "instance": instance, "visible":sampled.visible,
        "opacity":sampled.opacity, "transform":sampled.transform, "curve_file":geometry,
        "pose": "unapplied", "representation":obj.representation, "geometry_owner":obj.owner}))
}

#[cfg(test)]
mod tests {
    #[test]
    fn native_draw_rebases_local_controls_without_moving_the_curve() {
        let authored = [[102.0, 210.0], [220.0, 280.0], [163.0, 245.0]];
        let (local, centre) = super::centre_new_curve(&authored);
        for (p, initial) in local.iter().zip(authored) {
            for axis in 0..2 { assert!(((p[axis] + centre[axis]) - initial[axis]).abs() < 1.0e-9); }
        }
        assert!(local.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min) < 0.0);
        assert!(local.iter().map(|p| p[0]).fold(f64::NEG_INFINITY, f64::max) > 0.0);
    }

    use super::*;
    use craft_nurbs::{CurveFile, ControlPoint, NurbsPath, geom::{Affine, Point}, model::{Curve, Appearance, StrokeStyle}, color::{Color, Paint}};
    #[test]
    fn static_native_break_apart_converts_to_raw_shapes_after_first_frame_move() {
        let mut s = Session::new(anicraft_doc::Document::default());
        let layer = s.doc.scenes[0].timeline.layers[0].id.0;
        let native = s.execute("native.create_curve", &json!({"layer":layer,
            "points":[[0.0,0.0],[30.0,60.0],[90.0,0.0]],"closed":true}))
            .expect("create source")["native"].as_u64().unwrap();
        s.execute("native.translate", &json!({"native":native,"dx":13.0,"dy":19.0,"frame":1})).expect("move on first frame");
        let original = s.doc.native_object(native).expect("source");
        assert_eq!(original.tracks.len(), 2, "Stage drag creates constant keyed channels");
        let result = s.execute("native.break_apart", &json!({"native":native})).expect("break ordinary static NURBS");
        assert!(s.doc.native_object(native).is_none(), "source removed after conversion");
        assert!(result["shapes"].as_u64().unwrap() >= 1);
        let raw_ids: Vec<_> = s.editable_keyframe().expect("active frame").elements.iter().filter_map(|el| match &el.kind {
            anicraft_doc::ElementKind::Shape(sh) if sh.merge => Some(el.id), _ => None,
        }).collect();
        assert!(!raw_ids.is_empty(), "not Drawing Objects: converted shapes must be raw");
        let bounds = raw_ids.into_iter().fold(anicraft_geom::Rect::EMPTY, |b, id| b.union(&s.element_bounds_on(s.layer, id)));
        assert!(bounds.min.x > 5.0 && bounds.max.x > 90.0, "first-frame translation survives conversion: {bounds:?}");
    }

    #[test]
    fn break_apart_rejects_active_colored_but_accepts_disabled_colored_profile() {
        let mut s = Session::new(anicraft_doc::Document::default());
        let layer = s.doc.scenes[0].timeline.layers[0].id.0;
        let native = s.execute("native.create_curve", &json!({"layer":layer,
            "points":[[0.0,0.0],[25.0,40.0],[70.0,0.0]],"closed":true}))
            .unwrap()["native"].as_u64().unwrap();
        s.execute("native.colored", &json!({"native":native,"curve":1,"enabled":true})).unwrap();
        assert!(s.execute("native.break_apart", &json!({"native":native})).is_err());
        assert!(s.doc.native_object(native).is_some(), "rejected conversion must preserve source");
        s.execute("native.colored", &json!({"native":native,"curve":1,"enabled":false})).unwrap();
        s.execute("native.break_apart", &json!({"native":native})).expect("disabled colored profile is static geometry");
        assert!(s.doc.native_object(native).is_none());
    }

    #[test]
    fn native_draw_commit_keeps_every_control_in_stage_position() {
        let mut session = Session::new(anicraft_doc::Document::default());
        let owner = session.doc.scenes[0].timeline.layers[0].id.0;
        let authored = [[143.0, 212.0], [277.0, 238.0], [195.0, 358.0]];
        let id = session.execute("native.create_curve", &json!({"layer":owner,"points":authored,"closed":true})).expect("create curve")["native"].as_u64().expect("native id");
        let obj = session.doc.native_object(id).expect("created object");
        let file = obj.typed_curve_file().expect("CurveFile");
        for (control, expected) in file.curves[0].curve.path.controls().iter().zip(authored) {
            let world = obj.transform.apply(anicraft_geom::Vec2::new(control.position.x as f32, control.position.y as f32));
            assert!((f64::from(world.x) - expected[0]).abs() < 0.0001);
            assert!((f64::from(world.y) - expected[1]).abs() < 0.0001);
        }
    }


    fn file() -> Value {
        let points = vec![ControlPoint::new(Point::new(5.0, 10.0), 1.0), ControlPoint::new(Point::new(50.0, 20.0), 1.0)];
        let geometry = Curve { path: NurbsPath::from_controls(points).expect("path"), xf: Affine::IDENTITY,
            appearance: Appearance { fill: Paint::None, stroke: StrokeStyle::new(Paint::solid(Color::WHITE), 3.0) },
            colored: None, opacity: 1.0, visible: true };
        serde_json::to_value(CurveFile::new(geometry)).expect("geometry")
    }
    #[test]
    fn control_position_weight_and_rgba_animate_independently_of_authored_geometry() {
        let mut session = Session::new(anicraft_doc::Document::default());
        let layer = session.doc.scenes[0].timeline.layers[0].id.0;
        let id = session.execute("native.import_curve_file", &json!({"layer":layer,"curve_file":file()})).unwrap()["native"].as_u64().unwrap();
        let authored = session.doc.native_object(id).unwrap().curve_file.clone();
        session.execute("native.edit_control", &json!({"native":id,"curve":1,"index":0,"frame":11,"x":25.0,"y":30.0,"weight":3.0,"r":0.2,"g":0.4,"b":0.6,"a":0.0})).expect("key control at frame 11");
        let object = session.doc.native_object(id).unwrap();
        assert_eq!(object.curve_file, authored, "animating may not mutate authored CurveFile");
        assert_eq!(object.tracks.len(), 7);
        let (_, first) = object.sampled(1.0, None).unwrap();
        let (_, mid) = object.sampled(6.0, None).unwrap();
        let (_, last) = object.sampled(11.0, None).unwrap();
        let a = first.curves[0].curve.path.controls();
        let b = mid.curves[0].curve.path.controls();
        let c = last.curves[0].curve.path.controls();
        assert_eq!(a[0].position.x, 5.0);
        assert!((b[0].position.x - 15.0).abs() < 0.001);
        assert_eq!(c[0].position.x, 25.0);
        assert!((b[0].weight - 2.0).abs() < 0.001);
        assert!((b[0].color[0] - 0.6).abs() < 0.001);
        assert!((b[0].color[3] - 0.5).abs() < 0.001);
        assert_eq!(b[1], a[1], "other vertices are not animated accidentally");
        let encoded = crate::format::to_json(&session.doc).unwrap();
        let reopened = crate::format::from_json(&encoded).unwrap();
        assert_eq!(reopened.native_object(id).unwrap().tracks.len(), 7);
        session.undo().expect("undo control keyframe");
        assert!(session.doc.native_object(id).unwrap().tracks.is_empty());
    }

    #[test]
    fn new_native_object_participates_in_regular_f6_and_f7_keyframes() {
        let mut session = Session::new(anicraft_doc::Document::default());
        let layer_id = session.doc.scenes[0].timeline.layers[0].id;
        let native = session.execute("native.create_curve", &json!({"layer":layer_id.0,"points":[[5.0,5.0],[30.0,35.0]]})).unwrap()["native"].as_u64().unwrap();
        assert_eq!(crate::format::version_for(&session.doc), crate::format::NATIVE_KEYFRAME_VERSION);
        assert!(session.doc.native_object(native).unwrap().keyed);
        let first = session.timeline().layer(layer_id).unwrap().keyframe_at(0).unwrap();
        assert!(first.native_ids.contains(&native));
        session.execute("timeline.insert_keyframe", &json!({"layer":layer_id.0,"frame":10})).expect("F6");
        let next = session.timeline().layer(layer_id).unwrap().keyframe_at(10).unwrap();
        assert!(next.native_ids.contains(&native));
        session.execute("timeline.insert_blank_keyframe", &json!({"layer":layer_id.0,"frame":11})).expect("F7");
        assert!(session.timeline().layer(layer_id).unwrap().keyframe_at(11).unwrap().native_ids.is_empty());
        let encoded = crate::format::to_json(&session.doc).unwrap();
        let restored = crate::format::from_json(&encoded).unwrap();
        assert!(restored.scenes[0].timeline.layer(layer_id).unwrap().keyframe_at(0).unwrap().native_ids.contains(&native));
    }

    #[test]
    fn root_curve_name_is_the_same_for_properties_and_fx_roundtrip() {
        let mut session = Session::new(anicraft_doc::Document::default());
        let layer = session.doc.scenes[0].timeline.layers[0].id;
        let native = session.execute("native.create_curve", &json!({"layer":layer.0,"points":[[5.0,5.0],[30.0,15.0]]})).unwrap()["native"].as_u64().unwrap();
        session.execute("native.rename", &json!({"native":native,"curve":1,"name":"Green"})).unwrap();
        assert_eq!(session.doc.native_object(native).unwrap().name(), "Green");
        assert_eq!(session.doc.fx_curve_files(layer, 999, 1.0).unwrap()[0].curves[0].name, "Green");
        session.execute("native.set", &json!({"native":native,"name":"Updated"})).unwrap();
        assert_eq!(session.doc.fx_curve_files(layer, 999, 1.0).unwrap()[0].curves[0].name, "Updated");
        let encoded = crate::format::to_json(&session.doc).unwrap();
        let restored = crate::format::from_json(&encoded).unwrap();
        assert_eq!(restored.native_object(native).unwrap().name(), "Updated");
        assert_eq!(restored.fx_curve_files(layer, 999, 1.0).unwrap()[0].curves[0].name, "Updated");
    }

    #[test]
    fn new_curve_names_are_unique_in_one_frame_and_undoable() {
        let mut session = Session::new(anicraft_doc::Document::default());
        let layer = session.doc.scenes[0].timeline.layers[0].id.0;
        let first = session.execute("native.create_curve", &json!({"layer":layer,"points":[[2.0,3.0],[20.0,9.0]]})).expect("first")["native"].as_u64().unwrap();
        let second = session.execute("native.create_curve", &json!({"layer":layer,"points":[[4.0,3.0],[22.0,9.0]]})).expect("second")["native"].as_u64().unwrap();
        let get_name = |s: &Session, id: u64| s.doc.native_object(id).unwrap().typed_curve_file().unwrap().curves[0].name.clone();
        assert_eq!(get_name(&session, first), "Curve");
        assert_eq!(get_name(&session, second), "Curve_2");
        assert!(session.execute("native.rename", &json!({"native":second,"curve":1,"name":"curve"})).is_err());
        session.execute("native.rename", &json!({"native":second,"curve":1,"name":"Mouth"})).expect("rename");
        assert_eq!(get_name(&session, second), "Mouth");
        session.undo().expect("undo rename");
        assert_eq!(get_name(&session, second), "Curve_2");
    }

    #[test]
    fn multi_click_create_closed_open_and_undo() {
        let mut session = Session::new(anicraft_doc::Document::default());
        let owner = session.doc.scenes[0].timeline.layers[0].id.0;
        let points = [[0.0,0.0],[15.0,0.0],[15.0,22.0],[0.0,22.0]];
        let result = session.execute("native.create_curve", &json!({"layer":owner,"points":points,"closed":true})).expect("commit closed");
        let native = result["native"].as_u64().expect("id");
        let obj = session.doc.native_object(native).expect("persisted");
        let path = &obj.typed_curve_file().expect("typed").curves[0].curve.path;
        assert!(path.is_periodic());
        assert_eq!(path.controls().len(),4);
        session.undo().expect("undo one complete curve");
        assert!(session.doc.native_object(native).is_none());
        let open = session.execute("native.create_curve", &json!({"layer":owner,"points":[[0.0,0.0],[9.0,12.0]],"closed":false})).expect("open");
        let obj = session.doc.native_object(open["native"].as_u64().unwrap()).expect("open object");
        assert!(!obj.typed_curve_file().expect("typed").curves[0].curve.path.is_periodic());
        assert!(session.execute("native.create_curve", &json!({"layer":owner,"points":[[0.0,0.0]],"closed":true})).is_err());
    }

    #[test]
    fn native_affine_and_individual_curve_translation_are_undoable() {
        let mut session = Session::new(anicraft_doc::Document::default());
        let owner = session.doc.scenes[0].timeline.layers[0].id.0;
        let native = session.execute("native.create_curve", &json!({"layer":owner,"points":[[0.0,0.0],[10.0,3.0]]})).unwrap()["native"].as_u64().unwrap();
        session.execute("native.transform", &json!({"native":native,"matrix":[2.0,0.0,0.0,2.0,5.0,7.0]})).expect("scale");
        let obj = session.doc.native_object(native).unwrap();
        assert_eq!(obj.transform.m[4],5.0);
        session.execute("native.translate_curve", &json!({"native":native,"curve":1,"dx":8.0,"dy":0.0})).expect("isolated");
        let moved = session.doc.native_object(native).unwrap().typed_curve_file().unwrap();
        assert!((moved.curves[0].curve.xf.as_coeffs()[4]-4.0).abs()<1e-6);
        session.undo().expect("undo only curve move");
        assert_eq!(session.doc.native_object(native).unwrap().typed_curve_file().unwrap().curves[0].curve.xf, craft_nurbs::geom::Affine::IDENTITY);
    }

    #[test]
    fn composite_order_is_undoable_and_persists_with_v6() {
        let mut session = Session::new(anicraft_doc::Document::default());
        let owner = session.doc.scenes[0].timeline.layers[0].id.0;
        let imported = session.execute("native.import_curve_file", &json!({"layer":owner,"curve_file":file()})).expect("import");
        let native = imported["native"].as_u64().expect("native ID");
        let first = session.execute("native.component_add", &json!({"native":native,"representation":{"kind":"colored_nurbs"},"opacity":0.5})).expect("first component")["component"].as_u64().expect("first ID");
        let second = session.execute("native.component_add", &json!({"native":native,"representation":{"kind":"colored_nurbs"},"blend":"screen"})).expect("second component")["component"].as_u64().expect("second ID");
        assert_eq!(crate::format::version_for(&session.doc), 6);
        session.execute("native.component_move", &json!({"native":native,"component":second,"index":0})).expect("reorder");
        assert_eq!(session.doc.native_object(native).expect("object").components[0].id, second);
        session.execute("native.component_set", &json!({"native":native,"component":first,"opacity":0.7})).expect("opacity");
        let encoded = crate::format::to_json(&session.doc).expect("save");
        let reread = crate::format::from_json(&encoded).expect("load");
        assert_eq!(reread.native_object(native).expect("saved").components.len(), 2);
        let mut downgraded: Value = serde_json::from_str(&encoded).expect("parse");
        downgraded["version"] = json!(5);
        assert!(crate::format::from_json(&downgraded.to_string()).is_err());
        session.execute("native.component_remove", &json!({"native":native,"component":second})).expect("remove");
        session.undo().expect("undo remove");
        assert_eq!(session.doc.native_object(native).expect("undo").components.len(), 2);
    }

    #[test]
    fn native_key_and_control_edit_are_undoable_and_require_v6_format() {
        let mut session = Session::new(anicraft_doc::Document::default());
        let owner = session.doc.scenes[0].timeline.layers[0].id.0;
        let imported = session.execute("native.import_curve_file", &json!({"layer":owner,"curve_file":file()})).expect("import");
        let id = imported["native"].as_u64().expect("id");
        assert_eq!(crate::format::version_for(&session.doc), 5);
        session.execute("native.key", &json!({"native":id,"target":"object","channel":"x","frame":1,"value":2.0})).expect("key 1");
        session.execute("native.key", &json!({"native":id,"target":"object","channel":"x","frame":11,"value":22.0})).expect("key 11");
        assert_eq!(crate::format::version_for(&session.doc), crate::format::NATIVE_DYNAMIC_VERSION);
        let at = session.execute("native.evaluate", &json!({"native":id,"frame":6.0})).expect("evaluate");
        assert!((at["transform"]["m"][4].as_f64().expect("position") - 12.0).abs() < 0.01);
        let before = session.doc.native_object(id).expect("before").curve_file.clone();
        session.execute("native.edit_control", &json!({"native":id,"curve":1,"index":0,"r":0.6,"a":0.0,"weight":3.0})).expect("edit");
        assert_ne!(session.doc.native_object(id).expect("edited").curve_file, before);
        assert_eq!(session.doc.native_object(id).expect("edited").typed_curve_file().expect("typed").curve(NodeId(1)).expect("curve").path.controls()[0].color[3], 0.0);
        session.undo().expect("undo edit");
        assert_eq!(session.doc.native_object(id).expect("restored").curve_file, before);
        let persisted = crate::format::to_json(&session.doc).expect("save");
        let restored = crate::format::from_json(&persisted).expect("load");
        assert_eq!(restored.native_object(id).expect("restored native").tracks.len(), 1);
    }

    #[test]
    fn native_open_curve_end_caps_roundtrip_and_undo() {
        let mut s = Session::new(anicraft_doc::Document::default());
        let layer = s.doc.scenes[0].timeline.layers[0].id.0;
        let native = s.execute("native.create_curve", &json!({"layer":layer,"x0":0.0,"y0":0.0,"x1":50.0,"y1":10.0,"closed":false})).expect("create")["native"].as_u64().unwrap();
        let original = s.doc.native_object(native).unwrap().curve_file.clone();
        for cap in [craft_nurbs::LineCap::Round, craft_nurbs::LineCap::Square, craft_nurbs::LineCap::Butt] {
            s.execute("native.style", &json!({"native":native,"curve":1,"cap":cap})).expect("set cap");
            let file = s.doc.native_object(native).unwrap().typed_curve_file().unwrap();
            assert_eq!(file.curve(NodeId(1)).unwrap().appearance.stroke.cap, cap);
            let serialized = crate::format::to_json(&s.doc).expect("save");
            let restored = crate::format::from_json(&serialized).expect("reload");
            assert_eq!(restored.native_object(native).unwrap().typed_curve_file().unwrap().curve(NodeId(1)).unwrap().appearance.stroke.cap, cap);
        }
        for _ in 0..3 { s.undo().expect("undo cap"); }
        assert_eq!(s.doc.native_object(native).unwrap().curve_file, original);
    }

    #[test]
    fn native_appearance_colored_profiles_and_translation_are_undoable() {
        let mut s = Session::new(anicraft_doc::Document::default());
        let layer = s.doc.scenes[0].timeline.layers[0].id.0;
        let native = s.execute("native.create_curve", &json!({"layer":layer,"x0":5.0,"y0":7.0,"x1":40.0,"y1":20.0})).expect("create")["native"].as_u64().unwrap();
        let before = s.doc.native_object(native).unwrap().curve_file.clone();
        assert!(s.doc.native_object(native).unwrap().typed_curve_file().unwrap().curve(NodeId(1)).unwrap().colored.is_none());
        s.execute("native.style", &json!({"native":native,"curve":1,"fill":Paint::solid(Color::rgb8(255, 0, 50)),"stroke":Paint::solid(Color::rgb8(40, 80, 200)),"width":8.5})).expect("style");
        let styled = s.doc.native_object(native).unwrap().typed_curve_file().unwrap();
        let appearance = &styled.curve(NodeId(1)).unwrap().appearance;
        assert_eq!(appearance.stroke.width, 8.5);
        assert!(!appearance.fill.is_none());
        s.execute("native.colored", &json!({"native":native,"curve":1,"enabled":true})).expect("enable colored");
        s.execute("native.profile", &json!({"native":native,"curve":1,"profile":"length_opacity","points":[[0.0,0.0],[0.5,1.0],[1.0,0.2]]})).expect("profile");
        assert!(s.execute("native.profile", &json!({"native":native,"curve":1,"profile":"width","points":[[0.3,0.2],[1.0,1.0]]})).is_err());
        s.execute("native.colored", &json!({"native":native,"curve":1,"enabled":false})).expect("disable without discarding profiles");
        assert!(s.doc.native_object(native).unwrap().typed_curve_file().unwrap().curve(NodeId(1)).unwrap().colored.is_none());
        assert_eq!(crate::format::version_for(&s.doc), crate::format::NATIVE_DYNAMIC_VERSION);
        let dormant = crate::format::to_json(&s.doc).expect("save dormant");
        let restored = crate::format::from_json(&dormant).expect("reload dormant");
        assert_eq!(restored.native_object(native).unwrap().inactive_colored.get(&1).unwrap().length_opacity.points.len(), 3);
        s.execute("native.colored", &json!({"native":native,"curve":1,"enabled":true})).expect("restore colored");
        let saved = crate::format::to_json(&s.doc).expect("save");
        let reloaded = crate::format::from_json(&saved).expect("reload");
        assert_eq!(reloaded.native_object(native).unwrap().typed_curve_file().unwrap().curve(NodeId(1)).unwrap().colored.as_ref().unwrap().length_opacity.points.len(), 3);
        s.execute("native.translate", &json!({"native":native,"dx":4.0,"dy":-3.0})).expect("move");
        assert_eq!(s.doc.native_object(native).unwrap().transform.m[4], 4.0);
        s.undo().expect("undo move");
        assert_eq!(s.doc.native_object(native).unwrap().transform.m[4], 0.0);
        s.undo().expect("undo restore colored");
        s.undo().expect("undo disable colored");
        s.undo().expect("undo profile");
        s.undo().expect("undo enable");
        s.undo().expect("undo appearance");
        assert_eq!(s.doc.native_object(native).unwrap().curve_file, before);
    }

    #[test]
    fn insertion_at_curve_parameter_keeps_the_authored_shape() {
        let mut s = Session::new(anicraft_doc::Document::default());
        let layer = s.doc.scenes[0].timeline.layers[0].id.0;
        let native = s.execute("native.create_curve", &json!({"layer":layer,"x0":5.0,"y0":7.0,"x1":40.0,"y1":20.0})).expect("create")["native"].as_u64().unwrap();
        let old = s.doc.native_object(native).unwrap().typed_curve_file().unwrap();
        let before = old.curve(NodeId(1)).unwrap();
        let samples: Vec<_> = (0..=20).map(|i| before.path.evaluate(i as f64 / 20.0).unwrap()).collect();
        s.execute("native.edit_topology", &json!({"native":native,"curve":1,"operation":"insert","parameter":0.37})).expect("subdivide");
        let after = s.doc.native_object(native).unwrap().typed_curve_file().unwrap();
        let curve = after.curve(NodeId(1)).unwrap();
        assert!(curve.path.controls().len() > before.path.controls().len());
        for (i, a) in samples.iter().enumerate() {
            let b = curve.path.evaluate(i as f64 / 20.0).unwrap();
            assert!((a.x - b.x).abs() < 1e-5 && (a.y - b.y).abs() < 1e-5, "insertion changed curve at sample {i}");
        }
    }

    #[test]
    fn a_former_open_endpoint_can_become_a_corner_after_closing() {
        let mut s = Session::new(anicraft_doc::Document::default());
        let layer = s.doc.scenes[0].timeline.layers[0].id.0;
        let native = s.execute("native.create_curve", &json!({"layer":layer,"x0":0.0,"y0":0.0,"x1":80.0,"y1":0.0})).expect("create")["native"].as_u64().unwrap();
        for (x, y) in [(80.0, 80.0), (0.0, 80.0)] {
            s.execute("native.edit_topology", &json!({"native":native,"curve":1,"operation":"append"})).expect("append");
            let file = s.doc.native_object(native).unwrap().typed_curve_file().unwrap();
            let index = file.curve(NodeId(1)).unwrap().path.controls().len() - 1;
            s.execute("native.edit_control", &json!({"native":native,"curve":1,"index":index,"x":x,"y":y})).expect("move appended control");
        }
        s.execute("native.edit_topology", &json!({"native":native,"curve":1,"operation":"periodic","periodic":true})).expect("close");
        s.execute("native.edit_topology", &json!({"native":native,"curve":1,"operation":"toggle_corner","index":0})).expect("corner on old endpoint");
        let file = s.doc.native_object(native).unwrap().typed_curve_file().unwrap();
        assert!(file.curve(NodeId(1)).unwrap().path.is_corner(0));
        s.undo().expect("undo corner");
        assert!(!s.doc.native_object(native).unwrap().typed_curve_file().unwrap().curve(NodeId(1)).unwrap().path.is_corner(0));
    }

    #[test]
    fn native_stack_is_an_undoable_layer_order_property() {
        let mut s = Session::new(anicraft_doc::Document::default());
        let layer = s.doc.scenes[0].timeline.layers[0].id.0;
        let native = s.execute("native.create_curve", &json!({"layer":layer,"points":[[5.0,10.0],[45.0,25.0]]})).unwrap()["native"].as_u64().unwrap();
        assert!(s.doc.native_object(native).unwrap().stack_position.is_some());
        s.execute("native.stack", &json!({"native":native,"position":0})).unwrap();
        assert_eq!(s.doc.native_object(native).unwrap().stack_position, Some(0));
        assert!(s.execute("native.stack", &json!({"native":native,"position":999999})).is_err());
    }

    #[test]
    fn stage_create_and_length_opacity_edits_keep_rgb_and_undo() {
        let mut s = Session::new(anicraft_doc::Document::default());
        let owner = s.doc.scenes[0].timeline.layers[0].id.0;
        let native = s.execute("native.create_curve", &json!({"layer":owner,"x0":10.0,"y0":30.0,"x1":120.0,"y1":40.0})).expect("create")["native"].as_u64().unwrap();
        let before = s.doc.native_object(native).unwrap().curve_file.clone();
        s.execute("native.length_opacity", &json!({"native":native,"curve":1,"points":[[0.0,0.0],[0.5,1.0],[1.0,0.25]]})).expect("opacity");
        let file = s.doc.native_object(native).unwrap().typed_curve_file().expect("typed");
        assert_eq!(file.curve(NodeId(1)).unwrap().colored.as_ref().unwrap().length_opacity.points.len(), 3);
        assert_eq!(file.curve(NodeId(1)).unwrap().path.controls()[0].color[3], 1.0);
        assert!(s.execute("native.length_opacity", &json!({"native":native,"curve":1,"points":[[0.2,1.0],[1.0,1.0]]})).is_err());
        s.undo().expect("undo opacity");
        assert_eq!(s.doc.native_object(native).unwrap().curve_file, before);
        s.execute("native.edit_topology", &json!({"native":native,"curve":1,"operation":"insert","parameter":0.5})).expect("insert");
        assert!(s.doc.native_object(native).unwrap().typed_curve_file().unwrap().curve(NodeId(1)).unwrap().path.controls().len() > 2);
        s.undo().expect("undo topology");
        assert_eq!(s.doc.native_object(native).unwrap().curve_file, before);
    }

}
