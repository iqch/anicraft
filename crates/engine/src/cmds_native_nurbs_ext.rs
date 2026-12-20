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
        c("native.key", "Key Native Property", "{native, target:'object'|{'curve':id}|{'debris':id}|{'paste':{curve,name_id}}, channel, frame:1-based, value, instance?:id}; frame-scoped key using the AniCraft easing contract", true, key as crate::RunFn),
        c("native.debris_cutout","Debris Cutout","{native,debris,enabled}",true,debris_cutout),
        c("native.transient","Transient Debris","{native,debris,enabled}",true,transient),
        c("native.clip_pin","Pin MovieClip","{layer,element,sources?,unpin?}",true,clip_pin),
        c("native.edit_points","Transform NURBS points","{points}",true,edit_points),
        c("native.unkey", "Remove Native Property Key", "{native, target, channel, frame, instance?:id}", true, unkey),
        c("native.load_state", "Load NURBS State at Frame", "{native, frame:1-based, curve_file:CN.007 JSON}; one-time frame state import; incompatible animated topology is rejected", true, load_state),
        c("native.bind_anchor", "Bind NURBS Main Anchor", "{native, curve, bone, x, y, radius}; bind a principal attachment, not every control vertex", true, bind_anchor),
        c("native.unbind_anchor", "Unbind NURBS Anchor", "{native, anchor}", true, unbind_anchor),
        c("native.represent", "Convert Native Representation", "{native, kind:'colored_nurbs'|'region'|'raster_on_path', outer?, inner?, curve?, bitmap?}; Region is a live, nondestructive view; RasterOnPath uses a native AniCraft bitmap", true, represent),
        c("native.component_add", "Add Native Component", "{native, representation:{kind,...}, opacity?:0..1, blend?:'normal'|'multiply'|'screen', index?:position}; ordered non-destructive native composition", true, component_add),
        c("native.component_remove", "Remove Native Component", "{native, component}; returns to default representation when all components removed", true, component_remove),
        c("native.component_move", "Reorder Native Component", "{native, component, index}; index is 0-based", true, component_move),
        c("native.component_set", "Change Native Component", "{native, component, representation?, opacity?, blend?}", true, component_set),
        c("native.edit_attachment", "Key NURBS Attachment", "{native,target:{debris:id}|{paste:{curve,name_id}},frame:1-based,start?,end?,position?,scale?,phase?,offset?,r?,g?,b?,a?,ease?,key_controls?:bool}; atomic attachment property keys", true, edit_attachment),
        c("native.edit_attachment_control", "Edit Attachment CV", "{native,target:{debris:id}|{paste:{curve,name_id}},index:0-based,frame:1-based,u?,tangent?,normal?,weight?,corner?,x?,y?,ease?}; offsets in binding space or desired base-local x/y", true, edit_attachment_control),
        c("native.edit_debris", "Edit NURBS Debris", "{native, debris, blend?, scale?, offset?}; update authored binding non-destructively", true, edit_debris),
        c("native.create_curve", "Draw Native NURBS", "{symbol?:id,layer?:id,points?:[[x,y],...],closed?:bool,appearance?,opacity?,x0?,y0?,x1?,y1?}; commit one complete authored curve in a single undo step", true, create_curve),
        c("native.edit_control", "Edit NURBS Control", "{native, curve, index, frame?: 1-based, x?, y?, weight?, r?, g?, b?, a?}; frame>1 auto-keys one CV (position/weight/RGBA), omitted frame edits authored data", true, edit_control),
        c("native.paste_curve", "Paste NURBS Curve", "{native:base id,source:child id,curve?:base curve id}; bind the current source pose to the base, consume source on the current key", true, paste_curve),
        c("native.add_debris", "Add NURBS Debris", "{native:base id,source:child id,curve?:base curve id,debris?:existing binding id,phase?:new phase key}; attach source or add a phase", true, add_debris),
        c("native.extract_debris", "Extract Debris as NURBS", "{native:base id,debris:binding id}; independent current-frame NURBS snapshot, preserves original binding", true, extract_debris),
        c("native.rename_attachment", "Rename NURBS Attachment", "{native,target,name}; rename across authored states and preserve attachment animation", true, rename_attachment),
        c("native.remove_attachment", "Remove NURBS Attachment", "{native,target:{debris:id}|{paste:{curve,name_id}}}; remove from all authored states and property tracks", true, remove_attachment),
        c("native.create_region", "Create NURBS Region", "{outer,inner}; two selected closed native objects on the active layer, captured at the current keyframe", true, create_region),
        c("native.region_style", "Edit NURBS Region", "{native,frame?:1-based,paint?,bitmap?:id|null,opacity?:0..1,points?:[[u,alpha],...]}; key the independent material", true, region_style),
        c("native.region_swap", "Swap Region Contours", "{native}; interchange inner and outer roles", true, region_swap),
        c("native.break_apart", "Break Apart Native NURBS", "{native}; static NURBS to shapes, Region to bitmap and two native contours on the current keyframe", true, break_apart),
        c("native.bake_bitmap", "Bake Native NURBS to Bitmap", "{native,frame:1-based,instance?:id}; produces separate AniCraft bitmap, preserves author CurveFile", true, bake_bitmap),
        c("native.length_opacity", "Edit NURBS Length Opacity", "{native,curve,points:[[u,alpha],...]}; editable longitudinal opacity, author RGB unaffected", true, length_opacity),
        c("native.profile", "Edit Colored NURBS Profile", "{native,curve,profile:'width'|'offset'|'opacity'|'length_opacity',points:[[u,value],...]}; preserve source topology", true, profile),
        c("native.colored", "Enable Colored NURBS", "{native,curve,enabled}; enable optional colored stroke only on request", true, colored),
        c("native.colored_options", "Set Colored NURBS Options", "{native,curve,offset_amount?,interpolation?,width_domain?,offset_domain?,gradient_domain?}; optional color-specific controls", true, colored_options),
        c("native.rename", "Rename Native NURBS", "{native,curve?,name}; rename the native object or an authored curve with Undo/Redo", true, rename),
        c("native.style", "Style Native NURBS", "{native,curve,fill?,stroke?,width?,opacity?,join?,cap?,miter_limit?}; fill/stroke are Craft NURBS Paint values", true, style),
        c("native.stack", "Native Layer Stacking", "{native, position:0-based slot among symbols/text/Hýdra} sets the native object's draw order between ordinary objects, above all Shapes", true, stack),
        c("native.transform", "Transform Native NURBS", "{native,frame,rotation} in degrees or {native,matrix:[a,b,c,d,tx,ty]}; apply a stage-space affine to the native object", true, transform),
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
        Some(frame) => obj.curve_file_with_sampled_appearance(frame as f32).map_err(EngineError::Param),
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

/// Other authored timeline keys must retain their pre-edit pose, even when a
/// particular channel has never been animated or has no key at that marker.
fn native_pose_frames(s: &Session, obj: &anicraft_doc::NativeNurbsObject) -> Vec<u32> {
    let mut frames = vec![1];
    frames.extend(obj.frame_curve_files.keys().copied());
    if let anicraft_doc::NativeOwner::Layer(layer) = obj.owner {
        if let Some(layer) = s.timeline().layer(layer) {
            frames.extend(layer.keyframes.iter().filter(|k| !obj.keyed || k.native_ids.contains(&obj.id)).map(|k| k.start+1));
        }
    }
    frames.sort_unstable();
    frames.dedup();
    frames
}

fn put_pose_key(track: &mut NativeTrack, frame: u32, value: f32, ease: Option<&Easing>) -> Result<()> {
    match track.keys.binary_search_by_key(&frame, |k| k.frame) {
        Ok(i) => { track.keys[i].value = value; if let Some(ease) = ease { track.keys[i].ease = ease.clone(); } }
        Err(i) => {
            if track.keys.len() >= 10_000 { return Err(EngineError::Param("native track exceeds 10,000 keys".into())); }
            let inherited = i.checked_sub(1).and_then(|j| track.keys.get(j)).map(|k| k.ease.clone()).unwrap_or(Easing::Linear);
            track.keys.insert(i, PropertyKey { frame, value, ease: ease.cloned().unwrap_or(inherited) });
        }
    }
    Ok(())
}

/// Sample every hold from the original track, not from a track already altered
/// by another inserted hold. This is important for nonlinear easing.
fn preserve_pose_keys(track: &mut NativeTrack, frame: u32, holds: &[u32], fallback: impl Fn(u32) -> Result<Option<f32>>) -> Result<()> {
    let old = track.clone();
    for &at in holds {
        if at == frame || old.keys.binary_search_by_key(&at, |k| k.frame).is_ok() { continue; }
        let value = match old.at(at as f32) { Some(v) => Some(v), None => fallback(at)? };
        if let Some(value) = value { put_pose_key(track, at, value, None)?; }
    }
    Ok(())
}

fn store_edit_curve_at(s: &Session, obj: &mut anicraft_doc::NativeNurbsObject, frame: Option<u32>, file: craft_nurbs::CurveFile) -> Result<()> {
    if let Some(frame) = frame {
        // Snapshot edits (e.g. moving an entire contour) otherwise leak into
        // every later F6 marker that still inherits the old CurveFile.
        let mut saved = Vec::new();
        for at in native_pose_frames(s,obj) {
            if at != frame && !obj.frame_curve_files.contains_key(&at) {
                let pose = obj.curve_file_with_sampled_appearance(at as f32).map_err(EngineError::Param)?;
                saved.push((at,serde_json::to_value(pose).map_err(|e| EngineError::Param(e.to_string()))?));
            }
        }
        obj.frame_curve_files.extend(saved);
    }
    store_curve_at(obj,frame,file)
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
    // The object opacity slider uses native.key. Seed the authored start on
    // its first later-frame edit, just like the CV and transform editors.
    let initial = if instance.is_none() && target == NativeTarget::Object && channel == NativeChannel::Opacity && frame > 1 {
        vec![PropertyKey { frame: 1, value: obj.opacity, ease: Easing::Linear }]
    } else { Vec::new() };
    let holds = if instance.is_none() && target == NativeTarget::Object && channel == NativeChannel::Opacity { native_pose_frames(s,&obj) } else { Vec::new() };
    let opacity = obj.opacity;
    let tracks = get_tracks_mut(&mut obj, instance);
    if !tracks.iter().any(|t| t.target == target && t.channel == channel) {
        tracks.push(NativeTrack { target, channel, keys: initial });
    }
    let track = tracks.iter_mut().find(|t| t.target == target && t.channel == channel).ok_or_else(|| EngineError::State("native track allocation failed".into()))?;
    preserve_pose_keys(track,frame,&holds, |_| Ok(Some(opacity)))?;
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
    let exists = s.doc.timelines().flat_map(|tl| tl.layers.iter()).any(|layer| layer.bone_data_at(s.frame).is_some_and(|arm| arm.bone(bone).is_some()));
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
    if !obj.region_styles.is_empty() && kind != "region" {
        return Err(EngineError::Param("use Break Apart to convert an authored Region".into()));
    }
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
/// Set one binding-space key without writing any sampled anchors back into
/// the source file. New tracks start at zero; preceding explicit hold keys
/// preserve their original CV pose even when the first CV edit comes later.
fn put_attachment_control_key(obj: &mut anicraft_doc::NativeNurbsObject, target: NativeTarget, channel: NativeChannel,
    frame: u32, value: f32, ease: Option<&Easing>, holds: &[u32]) -> Result<()> {
    let index = if let Some(i) = obj.tracks.iter().position(|t| t.target == target && t.channel == channel) { i } else {
        obj.tracks.push(NativeTrack {target,channel,keys:Vec::new()});
        obj.tracks.len()-1
    };
    let track = &mut obj.tracks[index];
    preserve_pose_keys(track,frame,holds, |_| Ok(Some(0.0)))?;
    put_pose_key(track,frame,value,ease)
}

fn edit_attachment_control(s: &mut Session, p: &Value) -> Result<Value> {
    use anicraft_doc::native_attachment_controls as cv;
    let native = id(p,"native")?;
    let parent = target(p)?;
    let index = opt_u32(p,"index")?.ok_or_else(|| EngineError::Param("missing CV index".into()))?;
    let target = parent.attachment_control(index).ok_or_else(|| EngineError::Param("not an attachment target".into()))?;
    let frame = opt_u32(p,"frame")?.filter(|f| *f > 0).ok_or_else(|| EngineError::Param("frame must be 1-based".into()))?;
    let mut obj = editable(s,native)?;
    let mut holds = native_pose_frames(s,&obj);
    if let anicraft_doc::NativeOwner::Layer(layer_id) = obj.owner {
        let layer = s.timeline().layer(layer_id).ok_or_else(|| EngineError::State("native layer is not in the active timeline".into()))?;
        if layer.locked || s.timeline().locked_by_folder(layer_id) { return Err(EngineError::State("native layer is locked".into())); }
    }
    let (shown,nominal) = obj.sampled_attachment_base(frame as f32,None).map_err(EngineError::Param)?;
    if !shown.visible { return Err(EngineError::State("native object is hidden".into())); }
    cv::control_path(&nominal,parent).map_err(EngineError::Param)?;
    let position_valid = cv::valid_control(&nominal,target);
    let weight = opt_f32(p,"weight")?;
    let corner = match p.get("corner") { Some(value) => Some(value.as_bool().ok_or_else(|| EngineError::Param("corner must be boolean".into()))?), None => None };
    if weight.is_some() && !cv::valid_channel(&nominal,target,NativeChannel::AttachmentControlWeight) || corner.is_some() && !cv::valid_channel(&nominal,target,NativeChannel::AttachmentControlCorner) {
        return Err(EngineError::Param("invalid attachment CV attribute".into()));
    }
    // Key Attachment has a Scale key even before a CV channel exists. Preserve
    // these explicit attachment poses, including symbol-owned NURBS.
    for track in &obj.tracks {
        if track.target == parent && matches!(track.channel,NativeChannel::PasteScale|NativeChannel::DebrisScale) {
            holds.extend(track.keys.iter().map(|k| k.frame));
        }
    }
    holds.sort_unstable(); holds.dedup();
    let ease = crate::params::opt_easing(p,"ease")?;
    let previous = cv::sampled_offsets(&obj,frame as f32,None,target);
    let mut values = [None;3];
    for (i,field) in cv::FIELDS.into_iter().enumerate() { values[i] = opt_f32(p,field)?; }
    let xy = (opt_f32(p,"x")?,opt_f32(p,"y")?);
    match xy {
        (Some(x),Some(y)) if values.iter().all(Option::is_none) => {
            let offsets = cv::drag_offsets(&nominal,target,previous,Point::new(f64::from(x),f64::from(y))).map_err(EngineError::Param)?;
            values = offsets.map(|v| Some(v as f32));
        }
        (None,None) => {}
        _ => return Err(EngineError::Param("supply both x/y or binding-space offsets, not both".into())),
    }
    if !position_valid && values.iter().any(Option::is_some) { return Err(EngineError::Param("open-paste endpoints use domain handles".into())); }
    if values.iter().all(Option::is_none) && weight.is_none() && corner.is_none() { return Err(EngineError::Param("no attachment CV attributes supplied".into())); }
    if weight.is_some() && corner != Some(false) {
        let (_,evaluated) = obj.sampled(frame as f32,None).map_err(EngineError::Param)?;
        if cv::style_value(&evaluated,target,NativeChannel::AttachmentControlCorner).map_err(EngineError::Param)? != 0.0 {
            return Err(EngineError::Param("disable Corner before editing its weight".into()));
        }
    }
    let original = obj.clone();
    for (channel,value) in cv::CHANNELS.into_iter().zip(values) {
        if let Some(value) = value { put_attachment_control_key(&mut obj,target,channel,frame,value,ease.as_ref(),&holds)?; }
    }
    for (channel,value) in [(NativeChannel::AttachmentControlWeight,weight),(NativeChannel::AttachmentControlCorner,corner.map(|v| if v {1.0} else {0.0}))] {
        let Some(value) = value else {continue;};
        let i = if let Some(i) = obj.tracks.iter().position(|t| t.target == target && t.channel == channel) { i } else {
            obj.tracks.push(NativeTrack {target,channel,keys:Vec::new()}); obj.tracks.len()-1
        };
        preserve_pose_keys(&mut obj.tracks[i],frame,&holds,|at| {
            let (_,file) = original.sampled_attachment_base(at as f32,None).map_err(EngineError::Param)?;
            if !cv::valid_channel(&file,target,channel) { return Ok(None); }
            Ok(cv::style_value(&file,target,channel).ok())
        })?;
        put_pose_key(&mut obj.tracks[i],frame,value,ease.as_ref())?;
    }
    obj.validate().map_err(EngineError::Param)?;
    let (_,evaluated) = obj.sampled(frame as f32,None).map_err(EngineError::Param)?;
    cv::control_path(&evaluated,parent).map_err(EngineError::Param)?;
    ensure_native_control_key(s,native,frame)?;
    let current = editable(s,native)?;
    obj.keyed = current.keyed;
    obj.stack_position = current.stack_position;
    assign(s,obj)
}

/// Key existing per-CV channels without creating thousands of unused tracks.
/// The attachment's own hold key supplies the zero baseline for future channels.
fn key_attachment_controls(obj: &mut anicraft_doc::NativeNurbsObject, parent: NativeTarget, frame: u32) -> Result<()> {
    let keys: Vec<_> = obj.tracks.iter().filter(|t| t.target.attachment_parent() == Some(parent))
        .filter_map(|t| t.at(frame as f32).map(|value| (t.target,t.channel,value))).collect();
    for (target,channel,value) in keys { put_attachment_control_key(obj,target,channel,frame,value,None,&[])?; }
    Ok(())
}

// Key all supplied fields in one undoable command. Domain endpoints must be
// validated and written together, including when a whole interval is dragged.
fn edit_attachment(s: &mut Session, p: &Value) -> Result<Value> {
    use anicraft_doc::native_attachments as attach;
    use NativeChannel::*;
    let native = id(p, "native")?;
    let target = target(p)?;
    let frame = opt_u32(p, "frame")?.filter(|f| *f > 0).ok_or_else(|| EngineError::Param("frame must be 1-based".into()))?;
    let mut obj = editable(s, native)?;
    let (_, mut file) = obj.sampled_attachment_base(frame as f32, None).map_err(EngineError::Param)?;
    let (_, range) = attach::attachment_domain(&file, target).map_err(EngineError::Param)?;
    let mut values = Vec::new();
    let mut start = opt_f32(p, "start")?;
    let mut end = opt_f32(p, "end")?;
    if let Some(position) = opt_f32(p,"position")? {
        if start.is_some() || end.is_some() { return Err(EngineError::Param("position and explicit domain endpoints are mutually exclusive".into())); }
        let (base,_) = attach::attachment_domain(&file,target).map_err(EngineError::Param)?;
        let periodic = file.curve(base).is_some_and(|c| c.path.is_periodic());
        let moved = attach::move_domain(range,f64::from(position),periodic).map_err(EngineError::Param)?;
        start = Some(moved[0] as f32); end = Some(moved[1] as f32);
    }
    let mut requested_range = None;
    if start.is_some() || end.is_some() {
        // Quantize both endpoints to the actual PropertyKey precision before
        // validation, so the saved frame cannot differ from the accepted edit.
        let range = [start.unwrap_or(range[0] as f32), end.unwrap_or(range[1] as f32)];
        let bounds = range.map(f64::from);
        match target {
            NativeTarget::Debris(id) => attach::set_debris_domain(&mut file, id, bounds).map_err(EngineError::Param)?,
            NativeTarget::Paste { curve, name_id } => {
                let record = file.curves.iter_mut().find(|r| r.id.0 == curve).ok_or_else(|| EngineError::Param("missing paste base".into()))?;
                let name = attach::paste_name(&record.curve.path, name_id).ok_or_else(|| EngineError::Param("missing pasted curve".into()))?.to_owned();
                record.curve.path = attach::set_paste_domain(&record.curve.path, &name, bounds).map_err(EngineError::Param)?;
            }
            _ => return Err(EngineError::Param("not an attachment target".into())),
        }
        values.push((AttachmentStart, range[0])); values.push((AttachmentEnd, range[1]));
        requested_range = Some(bounds);
    }
    let fields: &[(&str, NativeChannel)] = match target {
        NativeTarget::Debris(_) => &[("phase", DebrisBlend), ("scale", DebrisScale), ("offset", DebrisOffset), ("r", DebrisRed), ("g", DebrisGreen), ("b", DebrisBlue), ("a", DebrisAlpha)],
        NativeTarget::Paste { .. } => &[("scale", PasteScale),("r",Red),("g",Green),("b",Blue),("a",Alpha)],
        _ => return Err(EngineError::Param("not an attachment target".into())),
    };
    for &(field, channel) in fields { if let Some(value) = opt_f32(p, field)? { values.push((channel, value)); } }
    if values.is_empty() { return Err(EngineError::Param("no attachment attributes supplied".into())); }
    let ease = crate::params::opt_easing(p, "ease")?;
    let base_value = |authored: &craft_nurbs::CurveFile, channel: NativeChannel| -> Result<f32> {
        let (_, base_range) = attach::attachment_domain(authored, target).map_err(EngineError::Param)?;
        if channel == AttachmentStart { return Ok(base_range[0] as f32); }
        if channel == AttachmentEnd { return Ok(base_range[1] as f32); }
        match target {
            NativeTarget::Debris(id) => {
                let binding = authored.debris.iter().find(|b| b.id.0 == id).ok_or_else(|| EngineError::Param("missing authored Debris".into()))?;
                let color = attach::debris_color(authored,binding);
                Ok(match channel { DebrisBlend => binding.blend as f32, DebrisScale => binding.scale as f32, DebrisOffset => binding.offset as f32,
                    DebrisRed => color[0].clamp(0.0,1.0), DebrisGreen => color[1].clamp(0.0,1.0), DebrisBlue => color[2].clamp(0.0,1.0), DebrisAlpha => color[3],
                    _ => return Err(EngineError::Param("invalid Debris channel".into())), })
            }
            NativeTarget::Paste { curve, name_id } => {
                let path = &authored.curve(NodeId(curve)).ok_or_else(|| EngineError::Param("missing authored paste base".into()))?.path;
                let name = attach::paste_name(path,name_id).ok_or_else(|| EngineError::Param("missing authored paste".into()))?;
                let child = path.pastes().iter().find(|p| p.name == name).ok_or_else(|| EngineError::Param("missing authored paste".into()))?;
                if channel == PasteScale { return Ok(child.scale as f32); }
                let index = match channel { Red => 0, Green => 1, Blue => 2, Alpha => 3, _ => return Err(EngineError::Param("invalid paste channel".into())) };
                Ok(child.curve.controls().first().ok_or_else(|| EngineError::Param("missing paste controls".into()))?.color[index].clamp(0.0,1.0) as f32)
            }
            _ => Err(EngineError::Param("invalid attachment channel".into())),
        }
    };
    let mut holds = native_pose_frames(s,&obj);
    for track in &obj.tracks {
        if track.target == target { holds.extend(track.keys.iter().map(|k| k.frame)); }
    }
    holds.sort_unstable(); holds.dedup();
    let original = obj.clone();
    for (channel, value) in values {
        let index = if let Some(index) = obj.tracks.iter().position(|t| t.target == target && t.channel == channel) { index } else {
            obj.tracks.push(NativeTrack { target, channel, keys: Vec::new() });
            obj.tracks.len()-1
        };
        let track = &mut obj.tracks[index];
        preserve_pose_keys(track,frame,&holds,|at| {
            let source = original.curve_file_with_sampled_appearance(at as f32).map_err(EngineError::Param)?;
            // A target can be absent before an imported snapshot introduces it.
            if attach::attachment_domain(&source,target).is_err() { return Ok(None); }
            base_value(&source,channel).map(Some)
        })?;
        put_pose_key(track,frame,value,ease.as_ref())?;
    }
    if p.get("key_controls").and_then(Value::as_bool).unwrap_or(false) { key_attachment_controls(&mut obj,target,frame)?; }
    // Validate before touching the timeline. Also verify the domain was not
    // rejected by the playback overlap guard due to another animated target.
    obj.validate().map_err(EngineError::Param)?;
    let (_, evaluated) = obj.sampled_attachment_base(frame as f32, None).map_err(EngineError::Param)?;
    obj.sampled(frame as f32,None).map_err(EngineError::Param)?;
    if let Some(expected) = requested_range {
        let (_, actual) = attach::attachment_domain(&evaluated, target).map_err(EngineError::Param)?;
        if (actual[0]-expected[0]).abs() > 1e-6 || (actual[1]-expected[1]).abs() > 1e-6 {
            return Err(EngineError::Param("attachment domain conflicts with another animated domain".into()));
        }
    }
    ensure_native_control_key(s, native, frame)?;
    let current = editable(s, native)?;
    obj.keyed = current.keyed;
    obj.stack_position = current.stack_position;
    assign(s, obj)
}

/// F6 captures the current attachment pose, just as it does ordinary motion
/// properties. This provides an explicit hold point even before the first edit.
pub(crate) fn key_attachments_at(s: &mut Session, layer: anicraft_doc::LayerId, zero_frame: u32) -> Result<()> {
    use anicraft_doc::native_attachments as attach;
    let frame = zero_frame + 1;
    let ids = s.timeline().layer(layer).and_then(|l| l.keyframe_at(zero_frame)).map(|k| k.native_ids.clone()).unwrap_or_default();
    for native in ids {
        let mut object = editable(s,native)?;
        let mut changed = false;
        for track in &mut object.tracks {
            if !matches!(track.target, NativeTarget::Object | NativeTarget::Curve(_) | NativeTarget::Control { .. }) { continue; }
            if track.keys.binary_search_by_key(&frame, |k| k.frame).is_ok() { continue; }
            if let Some(value) = track.at(frame as f32) { put_pose_key(track,frame,value,None)?; changed = true; }
        }
        if changed { assign(s,object.clone())?; }
        // Legacy incomplete CurveFiles are still accepted as ordinary artwork;
        // F6 must not become unavailable just because they cannot be sampled.
        let Ok((shown,file)) = object.sampled_attachment_base(frame as f32,None) else { continue; };
        let mut keys = Vec::new();
        for record in &file.curves {
            for child in record.curve.path.pastes().iter().filter(|p| p.enabled) {
                let target = NativeTarget::Paste {curve:record.id.0,name_id:attach::paste_id(&child.name)};
                let range = record.curve.path.paste_ranges(&child.name).map_err(|e| EngineError::Param(e.to_string()))?.0;
                let mut fields = json!({"native":native,"target":target,"frame":frame,"scale":child.scale,"key_controls":true});
                if attach::set_paste_domain(&record.curve.path,&child.name,range.map(|v| f64::from(v as f32))).is_ok() {
                    fields["start"] = json!(range[0]); fields["end"] = json!(range[1]);
                }
                if let Some(cp) = child.curve.controls().first() {
                    for (i,(name,channel)) in [("r",NativeChannel::Red),("g",NativeChannel::Green),("b",NativeChannel::Blue),("a",NativeChannel::Alpha)].into_iter().enumerate() {
                        if shown.tracks.iter().any(|t| t.target == target && t.channel == channel) { fields[name] = json!(cp.color[i].clamp(0.0,1.0)); }
                    }
                }
                keys.push(fields);
            }
        }
        for binding in file.debris.iter().filter(|b| b.display != craft_nurbs::DebrisDisplay::Mute) {
            let target = NativeTarget::Debris(binding.id.0);
            let mut fields = json!({"native":native,"target":target,"frame":frame,"offset":binding.offset,"phase":binding.blend,"key_controls":true});
            fields["scale"] = json!(binding.scale);
            if let Ok(range) = attach::debris_domain(&file,binding) {
                // An imported point-like binding may not have an editable
                // finite-width interval; do not block the unrelated F6 pose.
                let mut trial = file.clone();
                if attach::set_debris_domain(&mut trial,binding.id.0,range.map(|v| f64::from(v as f32))).is_ok() {
                    fields["start"] = json!(range[0]); fields["end"] = json!(range[1]);
                }
            }
            // A uniform RGBA override is optional. Never flatten an unkeyed
            // source gradient or colored stroke just by inserting F6.
            if let Some(rgba) = shown.sampled_debris_colors.get(&binding.id.0) {
                for (name,value) in ["r","g","b","a"].into_iter().zip(rgba) { fields[name] = json!(value); }
            }
            keys.push(fields);
        }
        for fields in keys { edit_attachment(s,&fields)?; }
    }
    Ok(())
}

fn edit_debris(s: &mut Session, p: &Value) -> Result<Value> {
    if p.get("frame").is_some() {
        let mut keyed = p.clone();
        keyed["target"] = json!({"debris":id(p,"debris")?});
        if let Some(blend) = p.get("blend") { keyed["phase"] = blend.clone(); }
        return edit_attachment(s,&keyed);
    }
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
    store_edit_curve_at(s, &mut obj, frame, file)?;
    assign(s, obj)
}

fn edit_control(s: &mut Session, p: &Value) -> Result<Value> {
    let native = id(p, "native")?;
    let curve_id = id(p, "curve")?;
    let index = opt_u32(p, "index")?.ok_or_else(|| EngineError::Param("index required".into()))? as usize;
    let frame = requested_frame(s, p, native)?;
    let mut obj = editable(s, native)?;
    let mut geometry = match frame {
        Some(frame) => obj.sampled_attachment_base(frame as f32, None).map_err(EngineError::Param)?.1,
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
        if base.is_some() {
            let target = NativeTarget::Control { curve: curve_id, index: index as u32 };
            let holds = native_pose_frames(s,&obj);
            let original = obj.clone();
            for (field, channel, value) in [
                ("x", NativeChannel::ControlX, cp.position.x),
                ("y", NativeChannel::ControlY, cp.position.y),
                ("weight", NativeChannel::ControlWeight, cp.weight),
                ("r", NativeChannel::ControlRed, cp.color[0]),
                ("g", NativeChannel::ControlGreen, cp.color[1]),
                ("b", NativeChannel::ControlBlue, cp.color[2]),
                ("a", NativeChannel::ControlAlpha, cp.color[3]),
            ] {
                if p.get(field).is_none() { continue; }
                let i = if let Some(i) = obj.tracks.iter().position(|t| t.target == target && t.channel == channel) { i } else {
                    obj.tracks.push(NativeTrack { target, channel, keys: Vec::new() });
                    obj.tracks.len()-1
                };
                let track = &mut obj.tracks[i];
                preserve_pose_keys(track,frame,&holds,|at| {
                    let file = original.curve_file_with_sampled_appearance(at as f32).map_err(EngineError::Param)?;
                    let Some(control) = file.curve(NodeId(curve_id)).and_then(|r|r.path.controls().get(index)) else { return Ok(None); };
                    Ok(Some(match channel {
                        NativeChannel::ControlX => control.position.x, NativeChannel::ControlY => control.position.y,
                        NativeChannel::ControlWeight => control.weight, NativeChannel::ControlRed => control.color[0],
                        NativeChannel::ControlGreen => control.color[1], NativeChannel::ControlBlue => control.color[2],
                        NativeChannel::ControlAlpha => control.color[3], _ => return Ok(None),
                    } as f32))
                })?;
                put_pose_key(track,frame,value as f32,None)?;
            }
        } else {
            // A newly inserted CV exists only in a frame-local topology state.
            curve.curve.path = curve.curve.path.set_control(index, cp).map_err(|e| EngineError::Param(e.to_string()))?;
            store_edit_curve_at(s, &mut obj, Some(frame), geometry)?;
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
    let opacity=opt_f32(p,"opacity")?.unwrap_or(1.0);
    if !opacity.is_finite() || !(0.0..=1.0).contains(&opacity) { return Err(EngineError::Param("opacity must be within 0..1".into())); }
    let curve = craft_nurbs::model::Curve {
        path,
        xf: craft_nurbs::geom::Affine::IDENTITY,
        appearance,
        colored: None, opacity, visible: true,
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
fn key_rotation(obj: &mut anicraft_doc::NativeNurbsObject, frame: u32, degrees: f32, holds: &[u32]) -> Result<()> {
    if !degrees.is_finite() { return Err(EngineError::Param("finite rotation required".into())); }
    let mut rotation = NativeTrack { target: NativeTarget::Object, channel: NativeChannel::Rotation, keys: Vec::new() };
    let index = obj.tracks.iter().position(|t| t.channel == NativeChannel::Rotation);
    if let Some(i) = index {
        rotation = obj.tracks[i].clone();
    } else if let Some(legacy) = obj.tracks.iter().find(|t| t.channel == NativeChannel::TransformA) {
        for key in &legacy.keys {
            put_pose_key(&mut rotation, key.frame, obj.rotation_at(key.frame as f32), Some(&key.ease))?;
        }
    }
    preserve_pose_keys(&mut rotation, frame, holds, |at| Ok(Some(obj.rotation_at(at as f32))))?;
    put_pose_key(&mut rotation, frame, degrees, None)?;
    if let Some(i) = index { obj.tracks[i] = rotation; } else { obj.tracks.push(rotation); }
    Ok(())
}

fn key_transform_channels(s: &mut Session, native: u64, frame: u32, xf: anicraft_geom::Affine, channels: &[(NativeChannel, usize)]) -> Result<Value> {
    if frame == 0 || frame > 1_000_000 { return Err(EngineError::Param("native frame must be 1..=1000000".into())); }
    ensure_native_control_key(s, native, frame)?;
    let mut obj = editable(s, native)?;
    let holds = native_pose_frames(s,&obj);
    if channels.iter().any(|(_, i)| *i == 0) {
        let current = obj.rotation_at(frame as f32);
        let principal = xf.decompose().rotation.to_degrees();
        let delta = (principal - current % 360.0 + 180.0).rem_euclid(360.0) - 180.0;
        key_rotation(&mut obj, frame, current + delta, &holds)?;
    }
    for &(channel, index) in channels {
        let rest = obj.transform.m[index];
        let i = if let Some(i) = obj.tracks.iter().position(|t|t.target == NativeTarget::Object && t.channel == channel) { i } else {
            obj.tracks.push(NativeTrack {target:NativeTarget::Object,channel,keys:Vec::new()});
            obj.tracks.len()-1
        };
        let track = &mut obj.tracks[i];
        preserve_pose_keys(track,frame,&holds, |_| Ok(Some(rest)))?;
        put_pose_key(track,frame,xf.m[index],None)?;
    }
    assign(s, obj)
}

/// The two source contours must be ordinary, independently owned native curves.
/// Capture their evaluated current-frame geometry and preserve the source objects on
/// other keys. Their placement is rebased into the outer object's local space.
fn conversion_source(s: &Session, native: u64, operation: &str) -> Result<(anicraft_doc::NativeNurbsObject, craft_nurbs::CurveFile)> {
    conversion_source_with_rig(s, native, operation, false)
}

/// Attachments are authored in the sampled, pre-skinning geometry of the host.
/// They follow its deformation rather than acquiring an independent rig binding.
fn conversion_source_with_rig(s: &Session, native: u64, operation: &str, allow_rig: bool) -> Result<(anicraft_doc::NativeNurbsObject, craft_nurbs::CurveFile)> {
    use anicraft_doc::{LayerKind, NativeOwner};
    let obj = editable(s, native)?;
    if obj.owner != NativeOwner::Layer(s.layer) || s.timeline().locked_by_folder(s.layer) {
        return Err(EngineError::State(format!("{operation}: curves must be on the same active unlocked layer")));
    }
    let layer = s.timeline().layer(s.layer).ok_or_else(|| EngineError::State(format!("{operation}: missing active layer")))?;
    if layer.locked || !layer.visible || !matches!(layer.kind, LayerKind::Normal | LayerKind::Mask) {
        return Err(EngineError::State(format!("{operation} requires an unlocked, visible ordinary artwork layer")));
    }
    if !allow_rig && (layer.is_layer_rig() || layer.rig_parent.is_some() || s.timeline().bone_sublayer(s.layer).is_some()) {
        return Err(EngineError::State(format!("{operation} requires an artwork layer without a rig")));
    }
    if obj.keyed && !layer.keyframe_at(s.frame).is_some_and(|key| key.native_ids.contains(&native)) {
        return Err(EngineError::State(format!("{operation}: source is not present at this frame")));
    }
    if !allow_rig && !obj.anchors.is_empty() {
        return Err(EngineError::State(format!("{operation} of bone-bound artwork needs explicit detachment first")));
    }
    if !obj.instance_overrides.is_empty() || s.doc.native_routing.routes.iter().any(|r| r.source == native) {
        return Err(EngineError::State(format!("{operation} of instance-overridden or routed artwork needs explicit detachment first")));
    }
    let (shown, file) = obj.sampled(s.frame as f32 + 1.0, None).map_err(EngineError::Param)?;
    if !shown.visible { return Err(EngineError::State(format!("{operation}: source is hidden"))); }
    Ok((shown, file))
}

/// Replace artwork only in the newly authored/current key. A held span changes as
/// ordinary frame artwork does; other explicit keys keep the original native IDs.
fn detach_conversion_sources(s: &mut Session, sources: &[u64]) -> Result<()> {
    let frame = s.frame;
    for &source in sources { ensure_native_control_key(s, source, frame + 1)?; }
    let layer = s.layer_mut(None)?;
    let index = layer.keyframe_starting_at(frame).ok_or_else(|| EngineError::State("missing conversion edit keyframe".into()))?;
    let key = layer.keyframe_mut(index).ok_or_else(|| EngineError::State("missing conversion edit keyframe".into()))?;
    key.native_ids.retain(|id| !sources.contains(id));
    // Do not discard objects still referenced at another keyframe.
    for &source in sources {
        let used = s.doc.timelines().any(|tl| tl.layers.iter().any(|l| l.keyframes.iter().any(|k| k.native_ids.contains(&source))));
        if !used { s.doc.remove_native_object(source); }
    }
    Ok(())
}

/// Paste is a topology edit, but the stable attachment ID must exist in every
/// authored state for NativeTrack validation. Earlier states carry a disabled
/// child; the insertion frame and later authored states carry the enabled child.
fn paste_curve(s: &mut Session, p: &Value) -> Result<Value> {
    use anicraft_doc::native_attachments as attach;
    use craft_nurbs::{NurbsPaste, PasteMode, geom::Affine};
    let native = id(p, "native")?;
    let source = id(p, "source")?;
    if native == source { return Err(EngineError::Param("select distinct base and pasted curves".into())); }
    let (base_shown, base_file) = conversion_source_with_rig(s, native, "Paste", true)?;
    let (child_shown, child_file) = conversion_source_with_rig(s, source, "Paste", true)?;
    if base_shown.representation != NativeRepresentation::ColoredNurbs || !base_shown.components.is_empty()
        || child_shown.representation != NativeRepresentation::ColoredNurbs || !child_shown.components.is_empty()
        || child_file.curves.len() != 1 || !child_file.debris.is_empty() {
        return Err(EngineError::Param("paste requires ordinary NURBS and a single source curve without Debris".into()));
    }
    let curve = NodeId(opt_u64(p, "curve")?.unwrap_or(base_file.root.0));
    let base = base_file.curve(curve).ok_or_else(|| EngineError::Param("missing paste base curve".into()))?;
    let child = &child_file.curves[0];
    let base_xf = Affine::new(base_shown.transform.m.map(f64::from)) * base.xf;
    let child_xf = Affine::new(child_shown.transform.m.map(f64::from)) * child.curve.xf;
    if !base_xf.determinant().is_finite() || base_xf.determinant().abs() < 1e-12 {
        return Err(EngineError::Param("paste base transform is singular".into()));
    }
    let child_path = child.curve.path.transformed(base_xf.inverse() * child_xf).map_err(|e| EngineError::Param(e.to_string()))?;
    let mut obj = editable(s, native)?;
    let frame = s.frame + 1;
    let mut current = editable_curve_at(&obj, Some(frame))?;
    // Names must be unique across all states, including dormant children.
    let mut names = std::collections::HashSet::new();
    for state in std::iter::once(&obj.curve_file).chain(obj.frame_curve_files.values()) {
        let file: craft_nurbs::CurveFile = serde_json::from_value(state.clone()).map_err(|e| EngineError::Param(e.to_string()))?;
        let path = &file.curve(curve).ok_or_else(|| EngineError::Param("paste base must exist in all authored states".into()))?.path;
        names.extend(path.pastes().iter().map(|child| attach::paste_id(&child.name)));
    }
    let stem = if child.name.trim().is_empty() { "Pasted curve" } else { child.name.as_str() };
    let mut name = None;
    for n in 1..=10_001 {
        let suffix = if n == 1 { String::new() } else { format!(" ({n})") };
        let mut candidate = stem.to_owned();
        while candidate.len() + suffix.len() > 256 { candidate.pop(); }
        candidate.push_str(&suffix);
        if !names.contains(&attach::paste_id(&candidate)) { name = Some(candidate); break; }
    }
    let name = name.ok_or_else(|| EngineError::Param("no unique pasted curve name available".into()))?;
    // Craft NURBS projects in base-local coordinates. Its open-paste interval
    // validation is authoritative; closed pasted contours may overlap freely.
    let projected = base.path.paste_curve(child_path, name.clone(), PasteMode::Normalized, 1.0)
        .map_err(|e| EngineError::Param(format!("cannot paste curve: {e}")))?;
    let paste = projected.pastes().iter().find(|p| p.name == name).cloned()
        .ok_or_else(|| EngineError::State("missing newly projected paste".into()))?;
    let append = |file: &mut craft_nurbs::CurveFile, enabled: bool| -> Result<()> {
        let record = file.curves.iter_mut().find(|r| r.id == curve).ok_or_else(|| EngineError::Param("missing paste base in authored state".into()))?;
        let mut children = record.curve.path.pastes().to_vec();
        let mut child: NurbsPaste = paste.clone();
        child.enabled = enabled;
        children.push(child);
        record.curve.path = record.curve.path.clone().with_pastes(children).map_err(|e| EngineError::Param(format!("cannot bind paste in authored state: {e}")))?;
        file.validate().map_err(|e| EngineError::Param(e.to_string()))
    };
    append(&mut current, true)?;
    let mut authored = obj.typed_curve_file().map_err(EngineError::Param)?;
    append(&mut authored, frame == 1)?;
    store_curve_at(&mut obj, None, authored)?;
    for (&at, value) in &mut obj.frame_curve_files {
        let mut file: craft_nurbs::CurveFile = serde_json::from_value(value.clone()).map_err(|e| EngineError::Param(e.to_string()))?;
        append(&mut file, at >= frame)?;
        *value = serde_json::to_value(file).map_err(|e| EngineError::Param(e.to_string()))?;
    }
    store_curve_at(&mut obj, Some(frame), current)?;
    obj.validate().map_err(EngineError::Param)?;
    // Reject a binding that changes an existing animated attachment's current
    // domain instead of silently falling back to its authored domain.
    let (_, evaluated) = obj.sampled(frame as f32, None).map_err(EngineError::Param)?;
    let actual = &evaluated.curve(curve).ok_or_else(|| EngineError::State("missing evaluated paste base".into()))?.path;
    for sibling in base.path.pastes() {
        let old = base.path.paste_ranges(&sibling.name).map_err(|e| EngineError::Param(e.to_string()))?.0;
        let new = actual.paste_ranges(&sibling.name).map_err(|e| EngineError::Param(e.to_string()))?.0;
        if old.iter().zip(new).any(|(a,b)| (*a-b).abs() > 1e-6) {
            return Err(EngineError::Param("paste conflicts with an animated open domain".into()));
        }
    }
    ensure_native_control_key(s, native, frame)?;
    let existing = editable(s, native)?;
    obj.keyed = existing.keyed;
    obj.stack_position = existing.stack_position;
    assign(s, obj)?;
    detach_conversion_sources(s, &[source])?;
    Ok(json!({"native":native,"curve":curve.0,"target":NativeTarget::Paste {curve:curve.0,name_id:attach::paste_id(&name)},"name":name}))
}

/// Create a live Debris binding from the second selected object. The source
/// is captured as a hidden, file-local curve; only the generated result draws.
/// A second source can become a new phase of an already selected Debris.
fn add_debris(s: &mut Session, p: &Value) -> Result<Value> {
    use craft_nurbs::{CurveRecord, DebrisBinding, DebrisDisplay, DebrisPhase, geom::Affine, nurbs::debris::DebrisFrames};
    let native = id(p, "native")?;
    let source = id(p, "source")?;
    if native == source { return Err(EngineError::Param("select distinct base and Debris source curves".into())); }
    let (shown, sampled) = conversion_source_with_rig(s, native, "Debris", true)?;
    let (_, nominal) = editable(s,native)?.sampled_attachment_base(s.frame as f32 + 1.0,None).map_err(EngineError::Param)?;
    let (child_shown, child_file) = conversion_source_with_rig(s, source, "Debris", true)?;
    if shown.representation != NativeRepresentation::ColoredNurbs || !shown.components.is_empty()
        || child_shown.representation != NativeRepresentation::ColoredNurbs || !child_shown.components.is_empty()
        || child_file.curves.len() != 1 || !child_file.debris.is_empty() || !child_file.curves[0].curve.path.pastes().is_empty() {
        return Err(EngineError::Param("Debris requires ordinary NURBS and one source contour without attachments".into()));
    }
    let existing_id = opt_u64(p, "debris")?.map(NodeId);
    let existing = existing_id.map(|id| nominal.debris.iter().find(|b| b.id == id && b.display != DebrisDisplay::Mute)
        .ok_or_else(|| EngineError::Param("missing active Debris for new phase".into()))).transpose()?;
    let curve = existing.map(|b| b.base).unwrap_or(NodeId(opt_u64(p, "curve")?.unwrap_or(sampled.root.0)));
    let base = sampled.curve(curve).ok_or_else(|| EngineError::Param("missing Debris base".into()))?;
    let child = &child_file.curves[0];
    let base_xf = Affine::new(shown.transform.m.map(f64::from)) * base.xf;
    let source_xf = Affine::new(child_shown.transform.m.map(f64::from)) * child.curve.xf;
    if !base_xf.determinant().is_finite() || base_xf.determinant().abs() < 1e-12 {
        return Err(EngineError::Param("Debris base transform is singular".into()));
    }
    let mut obj = editable(s, native)?;
    let frame = s.frame + 1;
    let mut current = editable_curve_at(&obj, Some(frame))?;
    // Reserve IDs globally across the base object's snapshots; never reuse an
    // ID that could identify an animated phase or binding in another state.
    let mut max_id = 0;
    for state in std::iter::once(&obj.curve_file).chain(obj.frame_curve_files.values()) {
        let file: craft_nurbs::CurveFile = serde_json::from_value(state.clone()).map_err(|e| EngineError::Param(e.to_string()))?;
        for id in file.curves.iter().map(|r| r.id.0).chain(file.debris.iter().map(|b| b.id.0)) { max_id = max_id.max(id); }
    }
    let source_id = NodeId(max_id.checked_add(1).ok_or_else(|| EngineError::Param("Debris ID space exhausted".into()))?);
    let binding_id = if let Some(id) = existing_id { id } else { NodeId(source_id.0.checked_add(1).ok_or_else(|| EngineError::Param("Debris ID space exhausted".into()))?) };
    let (map, scale, offset) = existing.map(|b| (b.map,b.scale,b.offset)).unwrap_or(([0.0,1.0],1.0,0.0));
    if scale.abs() < 1e-12 { return Err(EngineError::Param("set Debris scale away from zero before adding a phase".into())); }
    let key = opt_f32(p, "phase")?.map(f64::from).unwrap_or_else(|| existing.and_then(|b| b.phases.last()).map_or(0.0, |phase| phase.key + 1.0));
    if let Some(binding) = existing {
        if binding.phases.iter().any(|phase| phase.key == key) { return Err(EngineError::Param("Debris phase key already exists".into())); }
        for phase in &binding.phases {
            let other = nominal.curve(phase.source).ok_or_else(|| EngineError::Param("adding phases to generated Debris sources is unsupported".into()))?;
            let (a,b) = (&child.curve.path,&other.path);
            if a.controls().len() != b.controls().len() || a.knots() != b.knots() || a.corners() != b.corners() || a.is_periodic() != b.is_periodic() {
                return Err(EngineError::Param("Debris phases require matching control count, knots, corners and closure".into()));
            }
        }
    }
    let reference = base.path.clone().with_pastes(Vec::new()).map_err(|e| EngineError::Param(e.to_string()))?;
    let frames = DebrisFrames::new(&reference).map_err(|e| EngineError::Param(e.to_string()))?;
    let mut anchors = Vec::new();
    let xf = base_xf.inverse() * source_xf;
    let mut around = map[0] + map[1] * 0.5;
    for (index,cp) in child.curve.path.controls().iter().enumerate() {
        let mut anchor = frames.project(xf * cp.position, around, scale, offset).map_err(|e| EngineError::Param(e.to_string()))?;
        around = anchor.u;
        // The source is authored in its displayed pose. Shared per-CV tracks
        // will be applied after phase evaluation; remove their current contribution
        // from the saved anchor so the new phase matches the selected source.
        let delta = existing_id.map(|id| anicraft_doc::native_attachment_controls::sampled_offsets(&shown,frame as f32,None,NativeTarget::DebrisControl {debris:id.0,index:index as u32})).unwrap_or([0.0;3]);
        anchor.u = (anchor.u - map[0] - delta[0]) / map[1];
        anchor.tangent -= delta[1];
        anchor.normal -= delta[2];
        anchors.push(anchor);
    }
    let mut hidden = child.curve.clone();
    hidden.xf = base.xf * xf;
    hidden.visible = false;
    // Preserve the source's effective opacity (separate object -> internal record).
    hidden.opacity *= child_shown.opacity;
    let name = if child.name.trim().is_empty() { format!("Debris {}",binding_id.0) } else { child.name.clone() };
    let record = CurveRecord { id:source_id, name: format!("{name} (Debris source {})",source_id.0), curve:hidden };
    let phase = DebrisPhase { key, source:source_id, reference, bind_scale:scale, bind_offset:offset, bind_map:map, anchors, signature:0 };
    let append = |file: &mut craft_nurbs::CurveFile, active: bool| -> Result<()> {
        if file.curve(curve).is_none() { return Err(EngineError::Param("Debris base must exist in all authored states".into())); }
        file.curves.push(record.clone());
        if existing_id.is_some() {
            let binding = file.debris.iter_mut().find(|b| b.id == binding_id).ok_or_else(|| EngineError::Param("Debris must exist in all authored states to add a phase".into()))?;
            if binding.phases.iter().any(|p| p.key == key) { return Err(EngineError::Param("duplicate Debris phase key in authored state".into())); }
            binding.phases.push(phase.clone());
            binding.phases.sort_by(|a,b| a.key.total_cmp(&b.key));
        } else {
            file.debris.push(DebrisBinding { cutout: false, id:binding_id, name:name.clone(), base:curve, phases:vec![phase.clone()], blend:key, scale, offset, map,
                display:if active { DebrisDisplay::Normal } else { DebrisDisplay::Mute } });
        }
        file.validate().map_err(|e| EngineError::Param(e.to_string()))
    };
    append(&mut current, true)?;
    let mut authored = obj.typed_curve_file().map_err(EngineError::Param)?;
    append(&mut authored, frame == 1)?;
    store_curve_at(&mut obj, None, authored)?;
    for (&at, value) in &mut obj.frame_curve_files {
        let mut file: craft_nurbs::CurveFile = serde_json::from_value(value.clone()).map_err(|e| EngineError::Param(e.to_string()))?;
        append(&mut file, at >= frame)?;
        *value = serde_json::to_value(file).map_err(|e| EngineError::Param(e.to_string()))?;
    }
    store_curve_at(&mut obj, Some(frame), current)?;
    obj.validate().map_err(EngineError::Param)?;
    obj.sampled(frame as f32,None).map_err(EngineError::Param)?;
    ensure_native_control_key(s,native,frame)?;
    let current = editable(s,native)?;
    obj.keyed = current.keyed;
    obj.stack_position = current.stack_position;
    assign(s,obj)?;
    detach_conversion_sources(s,&[source])?;
    // Show the newly added phase, without replacing its other animated properties.
    let target = NativeTarget::Debris(binding_id.0);
    if existing_id.is_some() {
        edit_attachment(s,&json!({"native":native,"target":target,"frame":frame,"phase":key}))?;
    }
    Ok(json!({"native":native,"curve":curve.0,"target":target,"name":name,"phase":key}))
}

/// Copy the generated Debris at the playhead, including the interpolated phase,
/// CV corrections, weights, corners and material. Do not consume the binding.
fn extract_debris(s: &mut Session, p: &Value) -> Result<Value> {
    let native = id(p,"native")?;
    let debris = NodeId(id(p,"debris")?);
    let (shown, file) = conversion_source(s,native,"Extract Debris")?;
    if shown.representation != NativeRepresentation::ColoredNurbs || !shown.components.is_empty() {
        return Err(EngineError::Param("Extract Debris requires ordinary NURBS".into()));
    }
    let binding = file.debris.iter().find(|b| b.id == debris).ok_or_else(|| EngineError::Param("missing Debris".into()))?;
    let curve = anicraft_doc::native_debris_snapshot(&shown,&file,debris).map_err(EngineError::Param)?;
    let mut snapshot = craft_nurbs::CurveFile::new(curve);
    let timeline = crate::native_namespace::timeline_of(&s.doc,shown.owner).ok_or_else(|| EngineError::State("missing native owner timeline".into()))?;
    let stem = if binding.name.trim().is_empty() { "Debris snapshot".to_owned() } else { format!("{} snapshot",binding.name) };
    let name = crate::native_namespace::unique(&s.doc,timeline,s.frame,&stem);
    snapshot.curves[0].name = name.clone();
    let data = serde_json::to_value(snapshot).map_err(|e| EngineError::Param(e.to_string()))?;
    let created = s.doc.add_native_curve_file(shown.owner,name,data).map_err(EngineError::Param)?;
    if let Some(obj) = Arc::make_mut(&mut s.doc.native_objects).iter_mut().find(|o| o.id == created) {
        obj.transform = shown.transform;
        obj.opacity = shown.opacity;
        obj.sampling = shown.sampling;
    }
    attach_to_keyframe(s,shown.owner,created)?;
    Ok(json!({"native":created,"curve":1,"source":native,"debris":debris.0}))
}

/// Paste names are part of track identities. Change every reference with
/// the authored name in the same undoable transaction.
fn rename_attachment(s:&mut Session,p:&Value)->Result<Value>{
    use anicraft_doc::{ElementKind, Timeline, puppet::{Control,Field,Target}};
    use anicraft_doc::native_attachments as attach;
    let native=id(p,"native")?;
    let old=target(p)?;
    let name=p["name"].as_str().unwrap_or("").trim();
    if name.is_empty() || name.chars().count()>256{
        return Err(EngineError::Param("Attachment name must have 1..=256 characters".into()));
    }
    let mut obj=editable(s,native)?;
    if let anicraft_doc::NativeOwner::Layer(layer)=obj.owner {
        if s.timeline().locked_by_folder(layer)||s.timeline().layer(layer).is_some_and(|l|l.locked){
            return Err(EngineError::State("native layer is locked".into()));
        }
    }
    let new=match old{
        NativeTarget::Debris(_)=>old,
        NativeTarget::Paste{curve,..}=>NativeTarget::Paste{curve,name_id:attach::paste_id(name)},
        _=>return Err(EngineError::Param("not an attachment target".into())),
    };
    let mut found=false;
    for value in std::iter::once(&mut obj.curve_file).chain(obj.frame_curve_files.values_mut()){
        let mut file:craft_nurbs::CurveFile=serde_json::from_value(value.clone()).map_err(|e|EngineError::Param(e.to_string()))?;
        let changed=match old{
            NativeTarget::Debris(id)=>{
                if let Some(b)=file.debris.iter_mut().find(|b|b.id.0==id){b.name=name.to_owned();true}else{false}
            }
            NativeTarget::Paste{curve,name_id}=>{
                if let Some(rec)=file.curves.iter_mut().find(|r|r.id.0==curve){
                    let mut pastes=rec.curve.path.pastes().to_vec();
                    if let Some(i)=pastes.iter().position(|b|attach::paste_id(&b.name)==name_id){
                        if pastes.iter().enumerate().any(|(j,b)|i!=j&&attach::paste_id(&b.name)==attach::paste_id(name)){
                            return Err(EngineError::Param("Pasted curve name is already in use".into()));
                        }
                        pastes[i].name=name.to_owned();
                        rec.curve.path=rec.curve.path.clone().with_pastes(pastes).map_err(|e|EngineError::Param(e.to_string()))?;
                        true
                    }else{
                        if new!=old&&pastes.iter().any(|b|attach::paste_id(&b.name)==attach::paste_id(name)){
                            return Err(EngineError::Param("Pasted curve name is already in use on another key".into()));
                        }
                        false
                    }
                }else{false}
            }
            _=>unreachable!(),
        };
        if changed{
            found=true;
            file.validate().map_err(|e|EngineError::Param(e.to_string()))?;
            *value=serde_json::to_value(file).map_err(|e|EngineError::Param(e.to_string()))?;
        }
    }
    if !found{return Err(EngineError::Param("Attachment is missing".into()));}
    fn remap(target:&mut NativeTarget,old:NativeTarget,new:NativeTarget){
        if *target==old{*target=new;}
        else if target.attachment_parent()==Some(old){
            if let Some(index)=target.attachment_control_index(){
                if let Some(next)=new.attachment_control(index as u32){*target=next;}
            }
        }
    }
    fn control(c:&mut Control,native:u64,old:NativeTarget,new:NativeTarget){
        if c.target== (Target::Native{id:native}) && let Field::Attachment{target,..}=&mut c.field{
            remap(target,old,new);
        }
    }
    fn description(text:&mut String,native:u64,old:NativeTarget,new:NativeTarget,prefixes:&[String]){
        let Ok(mut doc)=serde_json::from_str::<Value>(text) else{return};
        let Some(entries)=doc.get_mut("controls").and_then(Value::as_array_mut) else{return};
        let (NativeTarget::Paste{curve,name_id:a},NativeTarget::Paste{name_id:b,..})=(old,new) else{return};
        let old_label=format!("Pasted {curve}/{a:x}");
        let new_label=format!("Pasted {curve}/{b:x}");
        let mut changed=false;
        for entry in entries{
            let Some(address)=entry.get_mut("#") else{continue};
            let Some(value)=address.as_str() else{continue};
            if let Ok(mut c)=serde_json::from_str::<Control>(value){
                let before=c;control(&mut c,native,old,new);
                if c!=before && let Ok(next)=serde_json::to_string(&c){*address=json!(next);changed=true;}
            }else if prefixes.iter().any(|p|value.starts_with(p)) && value.contains(&old_label){
                *address=json!(value.replace(&old_label,&new_label));changed=true;
            }
        }
        if changed && let Ok(next)=serde_json::to_string_pretty(&doc){*text=next;}
    }
    fn timeline(tl:&mut Timeline,native:u64,old:NativeTarget,new:NativeTarget,prefixes:&[String]){
        for layer in &mut tl.layers{
            for key in &mut Arc::make_mut(layer).keyframes{
                let key=Arc::make_mut(key);
                for c in &mut key.puppet_controls{control(c,native,old,new);}
                description(&mut key.description,native,old,new,prefixes);
                if let Some(m)=&mut key.motion{for track in &mut m.puppet_tracks{control(&mut track.control,native,old,new);}}
                for el in &mut key.elements{
                    if matches!(&el.kind,ElementKind::Symbol{..}|ElementKind::Group{..}){
                        match &mut Arc::make_mut(el).kind{
                            ElementKind::Symbol{playback,..}=>for v in &mut playback.puppet_values{control(&mut v.control,native,old,new);},
                            ElementKind::Group{members}=>timeline(members,native,old,new,prefixes),
                            _=>{}
                        }
                    }
                }
            }
        }
    }
    if old!=new{
        for track in obj.tracks.iter_mut().chain(obj.instance_overrides.values_mut().flatten()){remap(&mut track.target,old,new);}
    }
    // Capture the actual address prefixes before changing the geometry.
    let mut prefixes=Vec::new();
    if old!=new{
        for sym in &s.doc.library{
            for layer in &sym.timeline.layers{
                for key in &layer.keyframes{
                    for c in &key.puppet_controls{
                        if c.target!=(Target::Native{id:native}){continue;}
                        let Field::Attachment{target,..}=c.field else{continue};
                        if target!=old&&target.attachment_parent()!=Some(old){continue;}
                        for address in [anicraft_doc::puppet::channel_address(&s.doc,sym,key.start,*c),anicraft_doc::puppet::legacy_channel_address(sym,*c)]{
                            if let Some((prefix,_))=address.split_once("Pasted "){prefixes.push(prefix.to_owned());}
                        }
                    }
                }
            }
        }
    }
    let owner=obj.owner;
    let result=assign(s,obj)?;
    if old!=new{
        for pin in s.doc.native_routing.clip_pins.values_mut(){
            for source in &mut pin.sources{if source.native==native{remap(&mut source.target,old,new);}}
        }
        for scene in &mut s.doc.scenes{timeline(&mut Arc::make_mut(scene).timeline,native,old,new,&[]);}
        for sym in &mut s.doc.library{
            let sym=Arc::make_mut(sym);
            let owns=owner==anicraft_doc::NativeOwner::Symbol(sym.id)||sym.timeline.layers.iter().any(|l|matches!(owner,anicraft_doc::NativeOwner::Layer(id) if id==l.id));
            let scoped=if owns{prefixes.as_slice()}else{&[]};
            description(&mut sym.description,native,old,new,scoped);
            timeline(&mut sym.timeline,native,old,new,scoped);
        }
    }
    Ok(json!({"native":native,"changed":result["changed"],"target":new}))
}

/// Structural deletion is intentionally global for the selected attachment,
/// rather than deleting the base object or leaving dangling animated targets.
fn remove_attachment(s: &mut Session, p: &Value) -> Result<Value> {
    use anicraft_doc::native_attachments as attach;
    let native = id(p,"native")?;
    let target = target(p)?;
    let mut obj = editable(s,native)?;
    if let anicraft_doc::NativeOwner::Layer(layer) = obj.owner {
        if s.timeline().locked_by_folder(layer) || s.timeline().layer(layer).is_some_and(|l| l.locked) {
            return Err(EngineError::State("native layer is locked".into()));
        }
    }
    let (_, current) = obj.sampled(s.frame as f32 + 1.0,None).map_err(EngineError::Param)?;
    attach::attachment_domain(&current,target).map_err(EngineError::Param)?;
    let remove = |file: &mut craft_nurbs::CurveFile| -> Result<()> {
        match target {
            NativeTarget::Paste { curve,name_id } => {
                if let Some(rec) = file.curves.iter_mut().find(|r| r.id.0 == curve) {
                    if let Some(name) = attach::paste_name(&rec.curve.path,name_id).map(str::to_owned) {
                        rec.curve.path = rec.curve.path.remove_paste(&name).map_err(|e| EngineError::Param(e.to_string()))?;
                    }
                }
            }
            NativeTarget::Debris(id) => {
                if file.debris.iter().any(|b| b.id.0 != id && b.phases.iter().any(|phase| phase.source.0 == id)) {
                    return Err(EngineError::Param("Debris is a source for another binding; remove the dependent Debris first".into()));
                }
                // Hidden phase sources can be shared or keyed; retain them
                // rather than silently deleting independently authored geometry.
                file.debris.retain(|b| b.id.0 != id);
            }
            _ => return Err(EngineError::Param("not an attachment target".into())),
        }
        file.validate().map_err(|e| EngineError::Param(e.to_string()))
    };
    let mut authored = obj.typed_curve_file().map_err(EngineError::Param)?;
    remove(&mut authored)?;
    store_curve_at(&mut obj,None,authored)?;
    for value in obj.frame_curve_files.values_mut() {
        let mut file: craft_nurbs::CurveFile = serde_json::from_value(value.clone()).map_err(|e| EngineError::Param(e.to_string()))?;
        remove(&mut file)?;
        *value = serde_json::to_value(file).map_err(|e| EngineError::Param(e.to_string()))?;
    }
    let keep = |t: &NativeTrack| t.target != target && t.target.attachment_parent() != Some(target);
    obj.tracks.retain(keep);
    for tracks in obj.instance_overrides.values_mut() { tracks.retain(keep); }
    obj.instance_overrides.retain(|_, tracks| !tracks.is_empty());
    let result=assign(s,obj)?;
    if let NativeTarget::Debris(id)=target && let Some(list)=s.doc.native_routing.transient_debris.get_mut(&native){
        list.retain(|&v|v!=id);
        if list.is_empty(){s.doc.native_routing.transient_debris.remove(&native);}
    }
    Ok(result)
}

fn create_region(s: &mut Session, p: &Value) -> Result<Value> {
    use anicraft_doc::{NativeOwner, native_nurbs::NativeRegionStyle};
    let outer_id = id(p, "outer")?;
    let inner_id = id(p, "inner")?;
    if outer_id == inner_id { return Err(EngineError::Param("Region requires two distinct curves".into())); }
    let (outer, mut file) = conversion_source(s, outer_id, "Region")?;
    let (inner, inner_file) = conversion_source(s, inner_id, "Region")?;
    for (obj, source) in [(&outer, &file), (&inner, &inner_file)] {
        if obj.representation != NativeRepresentation::ColoredNurbs || !obj.components.is_empty() || source.curves.len() != 1 || !source.debris.is_empty() || !source.curves[0].curve.path.is_periodic() {
            return Err(EngineError::Param("select two ordinary single closed NURBS curves without Debris".into()));
        }
    }
    let inv = outer.transform.inverse().ok_or_else(|| EngineError::Param("outer curve transform is singular".into()))?;
    let relative = inv.mul(&inner.transform);
    let mut inner_record = inner_file.curves[0].clone();
    inner_record.id = NodeId(2);
    inner_record.curve.xf = craft_nurbs::geom::Affine::new(relative.m.map(f64::from)) * inner_record.curve.xf;
    inner_record.curve.opacity *= inner.opacity;
    file.root = NodeId(1);
    file.curves[0].id = NodeId(1);
    file.curves[0].curve.opacity *= outer.opacity;
    file.curves.push(inner_record);
    file.validate().map_err(|e| EngineError::Param(e.to_string()))?;
    let style = NativeRegionStyle::new(anicraft_doc::NativeNurbsObject::legacy_region_style(&file).paint);
    style.validate().map_err(EngineError::Param)?;
    let value = serde_json::to_value(&file).map_err(|e| EngineError::Param(e.to_string()))?;
    let owner = NativeOwner::Layer(s.layer);
    // Validation and payload preparation precede all document mutations. Session
    // owns rollback and Undo/Redo for the complete conversion command.
    detach_conversion_sources(s, &[outer_id, inner_id])?;
    let native = s.doc.add_native_curve_file(owner, "Region".into(), value).map_err(EngineError::Param)?;
    let mut obj = editable(s, native)?;
    obj.transform = outer.transform;
    obj.sampling = outer.sampling;
    obj.representation = NativeRepresentation::Region { outer: 1, inner: 2 };
    obj.region_styles.insert(1, style);
    assign(s, obj)?;
    attach_to_keyframe(s, owner, native)?;
    s.selection.clear();
    Ok(json!({"native":native,"outer":1,"inner":2}))
}

fn region_style(s: &mut Session, p: &Value) -> Result<Value> {
    let native = id(p, "native")?;
    let frame = opt_u32(p, "frame")?.unwrap_or(s.frame + 1);
    if frame == 0 || frame > 1_000_000 { return Err(EngineError::Param("Region frame must be 1..=1000000".into())); }
    let mut obj = editable(s, native)?;
    if obj.owner != anicraft_doc::NativeOwner::Layer(s.layer) || s.timeline().locked_by_folder(s.layer) || s.timeline().layer(s.layer).is_none_or(|l| l.locked) {
        return Err(EngineError::State("select a Region on the active unlocked layer".into()));
    }
    if !matches!(obj.representation, NativeRepresentation::Region { .. }) || !obj.components.is_empty() {
        return Err(EngineError::Param("Region material needs a standalone Region".into()));
    }
    let (_, file) = obj.sampled(frame as f32, None).map_err(EngineError::Param)?;
    let mut style = obj.region_style_at(frame as f32, &file);
    if let Some(paint) = p.get("paint") {
        style.paint = serde_json::from_value(paint.clone()).map_err(|e| EngineError::Param(format!("Region paint: {e}")))?;
        style.bitmap = None;
    }
    if let Some(bitmap) = p.get("bitmap") {
        style.bitmap = if bitmap.is_null() { None } else { Some(bitmap.as_u64().filter(|v| *v > 0).ok_or_else(|| EngineError::Param("Region bitmap must be a nonzero id or null".into()))?) };
    }
    if let Some(bitmap) = style.bitmap {
        if s.doc.bitmap(anicraft_doc::BitmapId(bitmap)).is_none() { return Err(EngineError::Param("Region bitmap is not in the Library".into())); }
    }
    if let Some(points) = p.get("points") {
        style.profile.points = serde_json::from_value(points.clone()).map_err(|e| EngineError::Param(format!("Region blend spline: {e}")))?;
    }
    if let Some(opacity) = opt_f32(p,"opacity")? { style.opacity=opacity; }
    if p.get("paint").is_none() && p.get("bitmap").is_none() && p.get("points").is_none() && p.get("opacity").is_none() { return Err(EngineError::Param("no Region material changes supplied".into())); }
    style.validate().map_err(EngineError::Param)?;
    if obj.region_styles.is_empty() {
        let base = obj.typed_curve_file().map_err(EngineError::Param)?;
        obj.region_styles.insert(1, anicraft_doc::NativeNurbsObject::legacy_region_style(&base));
    }
    obj.region_styles.insert(frame, style);
    obj.sampled_region_style = None;
    obj.validate().map_err(EngineError::Param)?;
    ensure_native_control_key(s, native, frame)?;
    let current = editable(s, native)?;
    obj.keyed = current.keyed;
    obj.stack_position = current.stack_position;
    assign(s, obj)
}

fn region_swap(s: &mut Session, p: &Value) -> Result<Value> {
    let native = id(p, "native")?;
    let mut obj = editable(s, native)?;
    if obj.owner != anicraft_doc::NativeOwner::Layer(s.layer) || s.timeline().locked_by_folder(s.layer) || s.timeline().layer(s.layer).is_none_or(|l| l.locked) {
        return Err(EngineError::State("select a Region on the active unlocked layer".into()));
    }
    let NativeRepresentation::Region { outer, inner } = obj.representation else { return Err(EngineError::Param("not a Region".into())); };
    if !obj.components.is_empty() { return Err(EngineError::Param("select a standalone Region".into())); }
    obj.representation = NativeRepresentation::Region { outer: inner, inner: outer };
    assign(s, obj)
}

fn break_region(s: &mut Session, native: u64) -> Result<Value> {
    use anicraft_doc::{Bitmap, BitmapId, Element, ElementId, ElementKind, Paint, Shape};
    let (obj, file) = conversion_source(s, native, "Region")?;
    let NativeRepresentation::Region { outer, inner } = obj.representation else { return Err(EngineError::Param("not a Region".into())); };
    if !obj.components.is_empty() || file.curves.len() != 2 || !file.debris.is_empty() {
        return Err(EngineError::Param("Break Apart supports standalone two-contour Regions".into()));
    }
    let frame = s.frame as f32 + 1.0;
    let baked = s.doc.bake_native_rgba(native, frame, None).map_err(EngineError::Param)?;
    let bitmap_id = BitmapId(s.doc.next_id.max(1));
    let bitmap = Bitmap::from_rgba(bitmap_id, format!("Region {} frame {}", native, frame as u32), baked.width, baked.height, baked.rgba)
        .ok_or_else(|| EngineError::Param("unable to encode Region bitmap".into()))?;
    let mut curves = Vec::new();
    for id in [outer, inner] {
        let record = file.curves.iter().find(|r| r.id == NodeId(id)).ok_or_else(|| EngineError::Param("Region contour disappeared".into()))?;
        let mut standalone = craft_nurbs::CurveFile::new(record.curve.clone());
        standalone.curves[0].name = record.name.clone();
        curves.push((record.name.clone(), standalone));
    }
    // Allocate the exact predicted bitmap ID before adding other elements.
    if s.doc.alloc_id() != bitmap_id.0 { return Err(EngineError::State("Region bitmap ID allocation failed".into())); }
    s.doc.bitmaps.push(Arc::new(bitmap));
    detach_conversion_sources(s, &[native])?;
    let element_id = ElementId(s.doc.alloc_id());
    let transform = obj.transform.mul(&anicraft_geom::Affine::translate(baked.x as f32, baked.y as f32));
    let shape = Element { id: element_id, name: format!("Region {} bitmap", native), transform, color: Default::default(),
        kind: ElementKind::Shape(Shape { path: Arc::new(anicraft_geom::Path::rect(0.0, 0.0, baked.width as f32, baked.height as f32)),
            fill: Some(Paint::Bitmap { bitmap: bitmap_id, repeat: false, matrix: anicraft_geom::Affine::IDENTITY }),
            stroke: None, fill_rule: anicraft_geom::FillRule::NonZero, merge: false, warp: None }) };
    // The key has already been explicitly created. Insert on that same key, not
    // through a second potentially tween-materializing edit path.
    let playhead = s.frame;
    let layer = s.layer_mut(None)?;
    let index = layer.keyframe_starting_at(playhead).ok_or_else(|| EngineError::State("Region key disappeared".into()))?;
    layer.keyframe_mut(index).ok_or_else(|| EngineError::State("Region key disappeared".into()))?.elements.push(Arc::new(shape));
    let mut restored = Vec::new();
    for (name, file) in curves {
        let payload = serde_json::to_value(file).map_err(|e| EngineError::Param(e.to_string()))?;
        let id = s.doc.add_native_curve_file(obj.owner, name, payload).map_err(EngineError::Param)?;
        let mut curve = editable(s, id)?;
        curve.transform = obj.transform;
        curve.sampling = obj.sampling;
        assign(s, curve)?;
        attach_to_keyframe(s, obj.owner, id)?;
        restored.push(id);
    }
    s.select_only([element_id]);
    Ok(json!({"native":native,"bitmap":bitmap_id.0,"element":element_id.0,"curves":restored}))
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
    if matches!(obj.representation, NativeRepresentation::Region { .. }) { return break_region(s, native); }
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
    if let Some(degrees) = opt_f32(p, "rotation")? {
        let frame = opt_u32(p, "frame")?.unwrap_or(s.frame + 1);
        if !(1..=1_000_000).contains(&frame) { return Err(EngineError::Param("invalid native frame".into())); }
        ensure_native_control_key(s, native, frame)?;
        let mut obj = editable(s, native)?;
        let holds = native_pose_frames(s, &obj);
        key_rotation(&mut obj, frame, degrees, &holds)?;
        return assign(s, obj);
    }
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
    let transform = if let Some(frame) = frame { obj.sampled(frame as f32,None).map_err(EngineError::Param)?.0.transform } else { obj.transform };
    let inverse = transform.inverse().ok_or_else(|| EngineError::Param("native transform cannot be inverted".into()))?;
    let local = inverse.apply_vector(anicraft_geom::Vec2::new(dx, dy));
    let record = file.curves.iter_mut().find(|r| r.id == NodeId(curve_id)).ok_or_else(|| EngineError::Param("missing native curve".into()))?;
    let transform = &mut record.curve.xf;
    *transform = craft_nurbs::geom::Affine::translate((f64::from(local.x), f64::from(local.y))) * *transform;
    file.validate().map_err(|e| EngineError::Param(e.to_string()))?;
    store_edit_curve_at(s, &mut obj, frame, file)?;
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
        // Existing native.key CurveOpacity channels take precedence over the
        // snapshot. Edit that channel as well instead of masking the GUI edit.
        if let Some(frame) = frame {
            if let Some(track) = obj.tracks.iter_mut().find(|t| t.target == NativeTarget::Curve(curve_id) && t.channel == NativeChannel::CurveOpacity) {
                match track.keys.binary_search_by_key(&frame, |k| k.frame) {
                    Ok(i) => track.keys[i].value = value,
                    Err(i) => {
                        let ease = i.checked_sub(1).and_then(|n| track.keys.get(n)).map(|k| k.ease.clone()).unwrap_or(Easing::Linear);
                        track.keys.insert(i, PropertyKey { frame, value, ease });
                    }
                }
            }
        }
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
    store_edit_curve_at(s, &mut obj, frame, file)?;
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
    store_edit_curve_at(s, &mut obj, frame, file)?;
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
    store_edit_curve_at(s, &mut obj, frame, file)?;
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
    store_edit_curve_at(s, &mut obj, frame, file)?;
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
    store_edit_curve_at(s, &mut obj, frame, file)?;
    assign(s, obj)
}
fn edit_topology(s: &mut Session, p: &Value) -> Result<Value> {
    let native = id(p, "native")?;
    let curve_id = id(p, "curve")?;
    let operation = opt_str(p, "operation")?.ok_or_else(|| EngineError::Param("topology operation is required".into()))?;
    if operation == "periodic" && p.get("periodic").and_then(Value::as_bool) == Some(false)
        && matches!(editable(s,native)?.representation, NativeRepresentation::Region { outer, inner } if curve_id == outer || curve_id == inner) {
        return Err(EngineError::Param("Region contours must remain closed; Break Apart to open them".into()));
    }
    let frame = requested_frame(s, p, native)?;
    let mut obj = editable(s, native)?;
    let mut file = editable_curve_at(&obj, frame)?;
    if obj.tracks.iter().chain(obj.instance_overrides.values().flatten()).any(|track| {
        if let NativeTarget::DebrisControl { debris, .. } = track.target {
            file.debris.iter().any(|b| b.id.0 == debris && b.phases.iter().any(|p| p.source.0 == curve_id))
        } else { false }
    }) { return Err(EngineError::Param("Debris phase source topology is referenced by animated attachment CVs".into())); }
    let is_control_track = |track: &NativeTrack| matches!(track.target, NativeTarget::Control { curve, .. } if curve == curve_id);
    let changes_count = matches!(operation, "insert" | "append" | "remove");
    let has_controls = obj.tracks.iter().any(is_control_track);
    let has_overrides = obj.instance_overrides.values().flatten().any(is_control_track);
    let fold_static_controls = changes_count && has_controls && !has_overrides
        && native_pose_frames(s, &obj).iter().all(|&at| at == 1)
        && obj.tracks.iter().filter(|t| is_control_track(t)).all(|t| t.keys.iter().all(|k| k.frame == 1));
    if changes_count && (has_controls || has_overrides) && !fold_static_controls {
        return Err(EngineError::Param("animated NURBS controls require key-aware topology remapping before adding/removing CVs".into()));
    }
    if fold_static_controls {
        // Fold only this contour's static CV channels, not unrelated appearance or attachments.
        let mut source = obj.clone();
        source.tracks.retain(is_control_track);
        source.instance_overrides.clear();
        let sampled = source.sampled_attachment_base(1.0, None).map_err(EngineError::Param)?.1;
        let path = sampled.curve(NodeId(curve_id)).ok_or_else(|| EngineError::Param("native curve not found".into()))?.path.clone();
        file.curves.iter_mut().find(|rec| rec.id == NodeId(curve_id)).ok_or_else(|| EngineError::Param("native curve not found".into()))?.curve.path = path;
    }
    let record = file.curves.iter_mut().find(|rec| rec.id == NodeId(curve_id)).ok_or_else(|| EngineError::Param("native curve not found".into()))?;
    let path = &record.curve.path;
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
    if fold_static_controls {
        let mut base = obj.typed_curve_file().map_err(EngineError::Param)?;
        base.curves.iter_mut().find(|rec| rec.id == NodeId(curve_id)).ok_or_else(|| EngineError::Param("native curve not found".into()))?.curve.path = new.clone();
        store_curve_at(&mut obj, None, base)?;
        obj.tracks.retain(|track| !is_control_track(track));
        // The sole authored snapshot must agree with the shared topology even for headless edits.
        if frame.is_none() && obj.frame_curve_files.contains_key(&1) {
            let mut snapshot = obj.typed_curve_file_at(1).map_err(EngineError::Param)?;
            snapshot.curves.iter_mut().find(|rec| rec.id == NodeId(curve_id)).ok_or_else(|| EngineError::Param("native curve not found".into()))?.curve.path = new.clone();
            store_curve_at(&mut obj, Some(1), snapshot)?;
        }
    }
    record.curve.path = new;
    file.validate().map_err(|e| EngineError::Param(e.to_string()))?;
    store_edit_curve_at(s, &mut obj, frame, file)?;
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
        "pose": "unapplied", "debris_colors": sampled.sampled_debris_colors, "representation":obj.representation, "geometry_owner":obj.owner}))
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
    fn editing_first_key_preserves_later_base_and_attachment_pose() {
        use anicraft_doc::native_attachment_controls as cv;
        let mut s = Session::new(anicraft_doc::Document::default());
        let layer = s.doc.scenes[0].timeline.layers[0].id.0;
        let base = s.execute("native.create_curve", &json!({"layer":layer,"points":[[0,0],[100,0]],"closed":false})).unwrap()["native"].as_u64().unwrap();
        let source = s.execute("native.create_curve", &json!({"layer":layer,"points":[[20,0],[30,20],[40,0]],"closed":false})).unwrap()["native"].as_u64().unwrap();
        let inserted = s.execute("native.paste_curve", &json!({"native":base,"source":source})).unwrap();
        let target: NativeTarget = serde_json::from_value(inserted["target"].clone()).unwrap();
        s.execute("timeline.insert_keyframe",&json!({"layer":layer,"frame":10})).unwrap();
        s.execute("native.edit_control",&json!({"native":base,"curve":1,"index":0,"frame":11,"x":-40.0})).unwrap();
        s.execute("native.edit_attachment",&json!({"native":base,"target":target,"frame":11,"scale":2.0})).unwrap();
        let before = s.doc.native_object(base).unwrap().sampled(11.0,None).unwrap().1;
        s.execute("native.edit_control",&json!({"native":base,"curve":1,"index":0,"frame":1,"y":-20.0})).unwrap();
        s.execute("native.edit_attachment",&json!({"native":base,"target":target,"frame":1,"position":0.55})).unwrap();
        s.execute("native.edit_attachment_control",&json!({"native":base,"target":target,"index":1,"frame":1,"normal":6.0})).unwrap();
        let after = s.doc.native_object(base).unwrap().sampled(11.0,None).unwrap().1;
        let a = before.curve(NodeId(1)).unwrap(); let b = after.curve(NodeId(1)).unwrap();
        assert_eq!(a.path.controls(),b.path.controls());
        let a = cv::control_path(&before,target).unwrap().1; let b = cv::control_path(&after,target).unwrap().1;
        for (a,b) in a.controls().iter().zip(b.controls()) { assert!(a.position.distance(b.position)<1e-4); }
    }

    #[test]
    fn attachment_weight_corner_and_signed_scale_are_keyed() {
        use anicraft_doc::native_attachment_controls as cv;
        for command in ["native.paste_curve","native.add_debris"] {
            let mut s = Session::new(anicraft_doc::Document::default());
            let layer = s.doc.scenes[0].timeline.layers[0].id.0;
            let base = s.execute("native.create_curve", &json!({"layer":layer,"points":[[0,0],[100,0]],"closed":false})).unwrap()["native"].as_u64().unwrap();
            let source = s.execute("native.create_curve", &json!({"layer":layer,"points":[[20,0],[30,20],[40,0]],"closed":false})).unwrap()["native"].as_u64().unwrap();
            let inserted = s.execute(command,&json!({"native":base,"source":source})).unwrap();
            let target: NativeTarget = serde_json::from_value(inserted["target"].clone()).unwrap();
            s.execute("native.edit_attachment",&json!({"native":base,"target":target,"frame":11,"scale":-2.0})).unwrap();
            s.execute("native.edit_attachment_control",&json!({"native":base,"target":target,"index":1,"frame":11,"weight":3.0})).unwrap();
            let file = s.doc.native_object(base).unwrap().sampled(11.0,None).unwrap().1;
            assert!((cv::control_path(&file,target).unwrap().1.controls()[1].weight-3.0).abs()<1e-5);
            if command == "native.paste_curve" { assert_eq!(file.curve(NodeId(1)).unwrap().path.pastes()[0].scale,-2.0); }
            else { assert_eq!(file.debris[0].scale,-2.0); }
            s.execute("native.edit_attachment_control",&json!({"native":base,"target":target,"index":1,"frame":11,"corner":true})).unwrap();
            let obj = s.doc.native_object(base).unwrap();
            assert!(!cv::control_path(&obj.sampled(10.0,None).unwrap().1,target).unwrap().1.is_corner(1));
            assert!(cv::control_path(&obj.sampled(11.0,None).unwrap().1,target).unwrap().1.is_corner(1));
        }
    }

    #[test]
    fn pasted_cv_keys_follow_base_and_domain_without_baking_anchors() {
        use anicraft_doc::native_attachment_controls as cv;
        let mut s = Session::new(anicraft_doc::Document::default());
        let layer = s.doc.scenes[0].timeline.layers[0].id.0;
        let base = s.execute("native.create_curve", &json!({"layer":layer,"points":[[0,0],[100,0]],"closed":false})).unwrap()["native"].as_u64().unwrap();
        let child = s.execute("native.create_curve", &json!({"layer":layer,"points":[[20,0],[30,20],[40,0]],"closed":false})).unwrap()["native"].as_u64().unwrap();
        let inserted = s.execute("native.paste_curve", &json!({"native":base,"source":child})).unwrap();
        let target: NativeTarget = serde_json::from_value(inserted["target"].clone()).unwrap();
        let original = s.doc.native_object(base).unwrap().curve_file.clone();
        let point = |file: &CurveFile,index: usize| cv::control_path(file,target).unwrap().1.controls()[index].position;
        let first = s.doc.native_object(base).unwrap().sampled(1.0,None).unwrap().1;
        s.execute("timeline.insert_keyframe",&json!({"layer":layer,"frame":5})).unwrap();
        s.execute("native.edit_attachment_control",&json!({"native":base,"target":target,"index":1,"frame":11,"u":0.02,"tangent":3.0,"normal":10.0})).unwrap();
        let obj = s.doc.native_object(base).unwrap();
        let hold = obj.sampled(6.0,None).unwrap().1;
        let mid = obj.sampled(8.5,None).unwrap().1;
        let last = obj.sampled(11.0,None).unwrap().1;
        assert!(point(&hold,1).distance(point(&first,1)) < 1e-4);
        let delta = point(&last,1)-point(&first,1);
        assert!((delta.x-5.0).abs()<1e-3 && (delta.y-10.0).abs()<1e-3);
        assert!(point(&mid,1).distance(point(&first,1)+delta*0.5)<1e-3);
        for i in [0,2] { assert!(point(&first,i).distance(point(&last,i))<1e-6); }
        assert_eq!(obj.curve_file,original);
        // Domain and scale animate independently; per-CV offsets remain intact.
        s.execute("native.edit_attachment",&json!({"native":base,"target":target,"frame":11,"start":0.4,"end":0.6,"scale":2.0})).unwrap();
        let obj = s.doc.native_object(base).unwrap();
        let (_,nominal) = obj.sampled_attachment_base(11.0,None).unwrap();
        let (_,actual) = obj.sampled(11.0,None).unwrap();
        let delta = point(&actual,1)-point(&nominal,1);
        assert!((delta.x-8.0).abs()<1e-3 && (delta.y-20.0).abs()<1e-3);
        // Rotate the base itself, not the object affine. The CV correction
        // must rotate with the guide's tangent/normal frame.
        let curve = nominal.root.0;
        s.execute("native.edit_control",&json!({"native":base,"curve":curve,"index":0,"frame":11,"x":0.0,"y":-50.0})).unwrap();
        s.execute("native.edit_control",&json!({"native":base,"curve":curve,"index":1,"frame":11,"x":0.0,"y":50.0})).unwrap();
        let obj = s.doc.native_object(base).unwrap();
        let (_,nominal) = obj.sampled_attachment_base(11.0,None).unwrap();
        let (_,actual) = obj.sampled(11.0,None).unwrap();
        let delta = point(&actual,1)-point(&nominal,1);
        assert!((delta.x+20.0).abs()<1e-3 && (delta.y-8.0).abs()<1e-3);
        let before = obj.clone();
        assert!(s.execute("native.edit_attachment_control",&json!({"native":base,"target":target,"index":0,"frame":11,"normal":10.0})).is_err());
        assert_eq!(s.doc.native_object(base).unwrap(),&before);
        s.execute("native.remove_attachment",&json!({"native":base,"target":target})).unwrap();
        assert!(s.doc.native_object(base).unwrap().tracks.iter().all(|t| t.target != target && t.target.attachment_parent() != Some(target)));
        s.undo().unwrap();
        assert_eq!(s.doc.native_object(base).unwrap(),&before);
    }

    #[test]
    fn debris_cv_drag_edits_blended_geometry_and_keys_without_mutating_phase_sources() {
        use anicraft_doc::native_attachment_controls as cv;
        let mut s = Session::new(anicraft_doc::Document::default());
        let layer = s.doc.scenes[0].timeline.layers[0].id.0;
        let base = s.execute("native.create_curve", &json!({"layer":layer,"points":[[0,0],[100,0]],"closed":false})).unwrap()["native"].as_u64().unwrap();
        let source = s.execute("native.create_curve", &json!({"layer":layer,"points":[[20,10],[30,25],[40,10]],"closed":false})).unwrap()["native"].as_u64().unwrap();
        let inserted = s.execute("native.add_debris", &json!({"native":base,"source":source})).unwrap();
        let target: NativeTarget = serde_json::from_value(inserted["target"].clone()).unwrap();
        let id = inserted["target"]["debris"].as_u64().unwrap();
        let source = s.execute("native.create_curve", &json!({"layer":layer,"points":[[25,15],[35,40],[45,15]],"closed":false})).unwrap()["native"].as_u64().unwrap();
        s.execute("native.add_debris",&json!({"native":base,"source":source,"debris":id})).unwrap();
        s.execute("native.edit_attachment",&json!({"native":base,"target":target,"frame":1,"phase":0.0})).unwrap();
        s.execute("native.edit_attachment",&json!({"native":base,"target":target,"frame":11,"phase":0.5,"scale":2.0})).unwrap();
        let obj = s.doc.native_object(base).unwrap();
        let authored = obj.curve_file.clone();
        let (_,nominal) = obj.sampled_attachment_base(11.0,None).unwrap();
        let point = |file: &CurveFile,index: usize| cv::control_path(file,target).unwrap().1.controls()[index].position;
        let desired = point(&nominal,1)+craft_nurbs::geom::Vec2::new(5.0,12.0);
        s.execute("native.edit_attachment_control",&json!({"native":base,"target":target,"index":1,"frame":11,"x":desired.x,"y":desired.y})).unwrap();
        let obj = s.doc.native_object(base).unwrap();
        let (_,actual) = obj.sampled(11.0,None).unwrap();
        assert!(point(&actual,1).distance(desired)<1e-3);
        for i in [0,2] { assert!(point(&actual,i).distance(point(&nominal,i))<1e-6); }
        assert_eq!(actual.curves,nominal.curves);
        assert_eq!(obj.curve_file,authored);
        let (_,mid) = obj.sampled(6.0,None).unwrap();
        let (_,mid_nominal) = obj.sampled_attachment_base(6.0,None).unwrap();
        let distance = point(&mid,1).distance(point(&mid_nominal,1));
        assert!(distance>0.01 && distance<13.0);
        s.execute("timeline.insert_keyframe",&json!({"layer":layer,"frame":5})).unwrap();
        let obj = s.doc.native_object(base).unwrap();
        let cv_target = target.attachment_control(1).unwrap();
        let cv_tracks: Vec<_> = obj.tracks.iter().filter(|t| t.target == cv_target).collect();
        assert_eq!(cv_tracks.len(),3);
        assert!(cv_tracks.iter().all(|t| t.keys.iter().any(|k| k.frame == 6)));
        assert!(point(&obj.sampled(6.0,None).unwrap().1,1).distance(point(&mid,1))<1e-3);
    }

    #[test]
    fn paste_selected_curve_rebases_geometry_and_is_undoable() {
        let mut s = Session::new(anicraft_doc::Document::default());
        let layer = s.doc.scenes[0].timeline.layers[0].id.0;
        let base = s.execute("native.create_curve", &json!({"layer":layer,"points":[[100,100],[200,100]],"closed":false})).unwrap()["native"].as_u64().unwrap();
        let child = s.execute("native.create_curve", &json!({"layer":layer,"points":[[120,100],[130,120],[140,100]],"closed":false})).unwrap()["native"].as_u64().unwrap();
        let result = s.execute("native.paste_curve", &json!({"native":base,"source":child})).unwrap();
        let target: NativeTarget = serde_json::from_value(result["target"].clone()).unwrap();
        let (_, file) = s.doc.native_object(base).unwrap().sampled(1.0,None).unwrap();
        let (_, range) = anicraft_doc::native_attachments::attachment_domain(&file,target).unwrap();
        assert!((range[0]-0.2).abs()<1e-5 && (range[1]-0.4).abs()<1e-5);
        assert!(s.doc.native_object(child).is_none());
        s.undo().unwrap();
        assert!(s.doc.native_object(child).is_some());
        assert!(s.doc.native_object(base).unwrap().typed_curve_file().unwrap().curves[0].curve.path.pastes().is_empty());
        s.execute("native.paste_curve", &json!({"native":base,"source":child})).unwrap();
        let overlap = s.execute("native.create_curve", &json!({"layer":layer,"points":[[130,100],[145,120],[150,100]],"closed":false})).unwrap()["native"].as_u64().unwrap();
        let before = crate::format::to_json(&s.doc).unwrap();
        assert!(s.execute("native.paste_curve", &json!({"native":base,"source":overlap})).is_err());
        assert_eq!(crate::format::to_json(&s.doc).unwrap(),before);
        let closed = s.execute("native.create_curve", &json!({"layer":layer,"points":[[125,95],[135,95],[135,105],[125,105]],"closed":true})).unwrap()["native"].as_u64().unwrap();
        let result = s.execute("native.paste_curve", &json!({"native":base,"source":closed})).unwrap();
        let target: NativeTarget = serde_json::from_value(result["target"].clone()).unwrap();
        s.execute("native.edit_attachment", &json!({"native":base,"target":target,"frame":1,"start":0.25,"end":0.35,"scale":1.5})).unwrap();
        let (_, file) = s.doc.native_object(base).unwrap().sampled(1.0,None).unwrap();
        assert_eq!(file.curves[0].curve.path.pastes().len(),2);
        assert!(s.doc.validate_native_objects().is_ok());
    }

    #[test]
    fn paste_on_later_key_preserves_earlier_artwork_and_attachment_keys() {
        let mut s = Session::new(anicraft_doc::Document::default());
        let layer = s.doc.scenes[0].timeline.layers[0].id.0;
        let base = s.execute("native.create_curve", &json!({"layer":layer,"points":[[0,0],[100,0]],"closed":false})).unwrap()["native"].as_u64().unwrap();
        let child = s.execute("native.create_curve", &json!({"layer":layer,"points":[[20,0],[30,20],[40,0]],"closed":false})).unwrap()["native"].as_u64().unwrap();
        crate::cmds_timeline::insert_keyframe_at(s.layer_mut(None).unwrap(), 5, true).unwrap();
        s.frame = 5;
        let result = s.execute("native.paste_curve", &json!({"native":base,"source":child})).unwrap();
        let target: NativeTarget = serde_json::from_value(result["target"].clone()).unwrap();
        s.execute("native.edit_attachment", &json!({"native":base,"target":target,"frame":6,"scale":1.5})).unwrap();
        let obj = s.doc.native_object(base).unwrap();
        let (_, early) = obj.sampled(1.0,None).unwrap();
        let (_, current) = obj.sampled(6.0,None).unwrap();
        assert!(!early.curves[0].curve.path.pastes()[0].enabled);
        assert!(current.curves[0].curve.path.pastes()[0].enabled);
        assert!((current.curves[0].curve.path.pastes()[0].scale-1.5).abs()<1e-6);
        let layer = s.timeline().layer(anicraft_doc::LayerId(layer)).unwrap();
        assert!(layer.keyframe_at(0).unwrap().native_ids.contains(&child));
        assert!(!layer.keyframe_at(5).unwrap().native_ids.contains(&child));
        assert!(s.doc.validate_native_objects().is_ok());
    }

    #[test]
    fn f6_captures_attachment_pose_before_later_edit() {
        let mut s = Session::new(anicraft_doc::Document::default());
        let layer = s.doc.scenes[0].timeline.layers[0].id.0;
        let base = s.execute("native.create_curve", &json!({"layer":layer,"points":[[0,0],[100,0]],"closed":false})).unwrap()["native"].as_u64().unwrap();
        let child = s.execute("native.create_curve", &json!({"layer":layer,"points":[[20,0],[30,20],[40,0]],"closed":false})).unwrap()["native"].as_u64().unwrap();
        let result = s.execute("native.paste_curve", &json!({"native":base,"source":child})).unwrap();
        let target: NativeTarget = serde_json::from_value(result["target"].clone()).unwrap();
        s.execute("timeline.insert_keyframe", &json!({"layer":layer,"frame":5})).unwrap();
        s.execute("native.edit_attachment", &json!({"native":base,"target":target,"frame":11,"start":0.4,"end":0.6,"scale":2.0})).unwrap();
        let obj = s.doc.native_object(base).unwrap();
        let file = obj.sampled(4.0,None).unwrap().1;
        let (_,range) = anicraft_doc::native_attachments::attachment_domain(&file,target).unwrap();
        assert!((range[0]-0.2).abs()<1e-6);
        assert!((file.curves[0].curve.path.pastes()[0].scale-1.0).abs()<1e-6);
        let file = obj.sampled(8.5,None).unwrap().1;
        let (_,range) = anicraft_doc::native_attachments::attachment_domain(&file,target).unwrap();
        assert!((range[0]-0.3).abs()<1e-6);
        assert!((file.curves[0].curve.path.pastes()[0].scale-1.5).abs()<1e-6);
    }

    #[test]
    fn attachment_delete_removes_keys_and_restores_with_undo() {
        let mut s = Session::new(anicraft_doc::Document::default());
        let layer = s.doc.scenes[0].timeline.layers[0].id.0;
        let base = s.execute("native.create_curve", &json!({"layer":layer,"points":[[0,0],[100,0]],"closed":false})).unwrap()["native"].as_u64().unwrap();
        let child = s.execute("native.create_curve", &json!({"layer":layer,"points":[[20,0],[30,20],[40,0]],"closed":false})).unwrap()["native"].as_u64().unwrap();
        let result = s.execute("native.paste_curve", &json!({"native":base,"source":child})).unwrap();
        let target = result["target"].clone();
        s.execute("native.edit_attachment", &json!({"native":base,"target":target,"frame":11,"start":0.5,"end":0.7,"scale":2.0})).unwrap();
        let before = s.doc.native_object(base).unwrap().clone();
        s.execute("native.remove_attachment", &json!({"native":base,"target":target})).unwrap();
        let after = s.doc.native_object(base).unwrap();
        assert!(after.tracks.is_empty());
        for frame in [1,6,11] { assert!(after.sampled(frame as f32,None).unwrap().1.curves[0].curve.path.pastes().is_empty()); }
        s.undo().unwrap();
        assert_eq!(s.doc.native_object(base).unwrap(),&before);
    }

    #[test]
    fn add_debris_phase_and_animate_independent_binding() {
        let mut s = Session::new(anicraft_doc::Document::default());
        let layer = s.doc.scenes[0].timeline.layers[0].id.0;
        let base = s.execute("native.create_curve", &json!({"layer":layer,"points":[[100,100],[200,100]],"closed":false})).unwrap()["native"].as_u64().unwrap();
        let source = s.execute("native.create_curve", &json!({"layer":layer,"points":[[120,110],[130,125],[140,110]],"closed":false})).unwrap()["native"].as_u64().unwrap();
        let result = s.execute("native.add_debris", &json!({"native":base,"source":source})).unwrap();
        let target = result["target"].clone();
        let id = target["debris"].as_u64().unwrap();
        assert!(s.doc.native_object(source).is_none());
        let file = s.doc.native_object(base).unwrap().sampled(1.0,None).unwrap().1;
        let binding = &file.debris[0];
        assert_eq!(file.curves.len(),2);
        assert!(!file.curves[1].curve.visible);
        assert!(file.curves[0].curve.path.pastes().is_empty());
        let range = anicraft_doc::native_attachments::debris_domain(&file,binding).unwrap();
        assert!((range[0]-0.2).abs()<1e-5 && (range[1]-0.4).abs()<1e-5);
        let generated = anicraft_doc::native_debris_preview_curves(&file).next().unwrap();
        let stage = s.doc.native_object(base).unwrap().transform;
        for (cp,expected) in generated.path.controls().iter().zip([[120.0,110.0],[130.0,125.0],[140.0,110.0]]) {
            let local = generated.xf * cp.position;
            let actual = stage.apply(anicraft_geom::Vec2::new(local.x as f32,local.y as f32));
            assert!((actual.x-expected[0]).abs()<1e-3 && (actual.y-expected[1]).abs()<1e-3);
        }
        let phase = s.execute("native.create_curve", &json!({"layer":layer,"points":[[120,115],[130,145],[140,115]],"closed":false})).unwrap()["native"].as_u64().unwrap();
        s.execute("native.add_debris", &json!({"native":base,"source":phase,"debris":id})).unwrap();
        s.execute("native.edit_attachment", &json!({"native":base,"target":target,"frame":1,"phase":0.0})).unwrap();
        s.execute("native.edit_attachment", &json!({"native":base,"target":target,"frame":11,"start":0.4,"end":0.6,"phase":1.0,"scale":2.0,"offset":10.0,"r":0.25})).unwrap();
        let (shown,file) = s.doc.native_object(base).unwrap().sampled(6.0,None).unwrap();
        let binding = &file.debris[0];
        assert_eq!(binding.phases.len(),2);
        assert_eq!((binding.blend,binding.scale,binding.offset),(0.5,1.5,5.0));
        let range = anicraft_doc::native_attachments::debris_domain(&file,binding).unwrap();
        assert!((range[0]-0.3).abs()<1e-5 && (range[1]-0.5).abs()<1e-5);
        assert!(shown.sampled_debris_colors.contains_key(&id));
        assert_eq!(anicraft_doc::native_debris_preview_curves(&file).count(),1);
        let before = s.doc.native_object(base).unwrap().clone();
        s.execute("native.remove_attachment", &json!({"native":base,"target":target})).unwrap();
        assert!(s.doc.native_object(base).unwrap().typed_curve_file().unwrap().debris.is_empty());
        assert!(s.doc.native_object(base).unwrap().tracks.is_empty());
        s.undo().unwrap();
        assert_eq!(s.doc.native_object(base).unwrap(),&before);
    }

    #[test]
    fn extract_evaluated_debris_and_add_explicit_phase() {
        let mut s = Session::new(anicraft_doc::Document::default());
        let layer = s.doc.scenes[0].timeline.layers[0].id.0;
        let base = s.execute("native.create_curve", &json!({"layer":layer,"points":[[100,100],[200,100]],"closed":false})).unwrap()["native"].as_u64().unwrap();
        let source = s.execute("native.create_curve", &json!({"layer":layer,"points":[[120,110],[130,125],[140,110]],"closed":false})).unwrap()["native"].as_u64().unwrap();
        let target = s.execute("native.add_debris", &json!({"native":base,"source":source})).unwrap()["target"].clone();
        let debris = target["debris"].as_u64().unwrap();
        let phase = s.execute("native.create_curve", &json!({"layer":layer,"points":[[120,115],[130,145],[140,115]],"closed":false})).unwrap()["native"].as_u64().unwrap();
        s.execute("native.add_debris", &json!({"native":base,"source":phase,"debris":debris,"phase":2.5})).unwrap();
        s.execute("native.edit_attachment", &json!({"native":base,"target":target,"frame":1,"phase":1.25,"scale":1.5,"offset":3.0})).unwrap();
        let original = s.doc.native_object(base).unwrap().clone();
        let (shown,file) = original.sampled(1.0,None).unwrap();
        assert_eq!(file.debris[0].phases[1].key,2.5);
        let expected = anicraft_doc::native_debris_snapshot(&shown,&file,NodeId(debris)).unwrap();
        let copy = s.execute("native.extract_debris", &json!({"native":base,"debris":debris})).unwrap()["native"].as_u64().unwrap();
        let actual = s.doc.native_object(copy).unwrap();
        assert!(actual.tracks.is_empty());
        assert_eq!(actual.transform,shown.transform);
        assert_eq!(actual.typed_curve_file().unwrap().curves[0].curve,expected);
        assert_eq!(s.doc.native_object(base).unwrap(),&original);
        let saved = crate::format::to_json(&s.doc).unwrap();
        assert!(s.execute("native.add_debris", &json!({"native":base,"source":copy,"debris":debris,"phase":2.5})).is_err());
        assert_eq!(crate::format::to_json(&s.doc).unwrap(),saved);
        s.undo().unwrap();
        assert!(s.doc.native_object(copy).is_none());
    }

    #[test]
    fn attachment_command_seeds_frame_one_and_rejects_overlap_atomically() {
        use craft_nurbs::nurbs::PasteMode;
        use anicraft_doc::native_attachments as attach;
        let line = |points: &[(f64,f64)]| NurbsPath::from_controls(points.iter().map(|&(x,y)| ControlPoint::new(Point::new(x,y),1.0)).collect()).unwrap();
        let mut geometry:CurveFile=serde_json::from_value(file()).unwrap();
        geometry.curves[0].curve.path=line(&[(0.0,0.0),(100.0,0.0)])
            .paste_curve(line(&[(10.0,0.0),(15.0,10.0),(20.0,0.0)]),"first".into(),PasteMode::Normalized,1.0).unwrap()
            .paste_curve(line(&[(60.0,0.0),(65.0,10.0),(70.0,0.0)]),"second".into(),PasteMode::Normalized,1.0).unwrap();
        let mut session=Session::new(anicraft_doc::Document::default());
        let layer=session.doc.scenes[0].timeline.layers[0].id.0;
        let id=session.execute("native.import_curve_file",&json!({"layer":layer,"curve_file":geometry})).unwrap()["native"].as_u64().unwrap();
        let target=NativeTarget::Paste{curve:1,name_id:attach::paste_id("first")};
        session.execute("native.edit_attachment",&json!({"native":id,"target":target,"frame":11,"start":0.3,"end":0.4,"scale":2.0})).unwrap();
        let object=session.doc.native_object(id).unwrap();
        assert_eq!(object.tracks.len(),3);
        assert!(object.tracks.iter().all(|t|t.keys.len()==2 && t.keys[0].frame==1 && t.keys[1].frame==11));
        let (_,sampled)=object.sampled(6.0,None).unwrap();
        let (_,range)=attach::attachment_domain(&sampled,target).unwrap();
        assert!((range[0]-0.2).abs()<1e-6 && (range[1]-0.3).abs()<1e-6);
        let saved=crate::format::to_json(&session.doc).unwrap();
        assert!(session.execute("native.edit_attachment",&json!({"native":id,"target":target,"frame":13,"start":0.55,"end":0.65})).is_err());
        assert_eq!(crate::format::to_json(&session.doc).unwrap(),saved);
        session.undo().unwrap();
        assert!(session.doc.native_object(id).unwrap().tracks.is_empty());
    }
    #[test]
    fn style_edits_interpolate_existing_snapshots_and_insert_without_resetting_other_values() {
        let mut session = Session::new(anicraft_doc::Document::default());
        let layer = session.doc.scenes[0].timeline.layers[0].id.0;
        let id = session.execute("native.import_curve_file", &json!({"layer":layer,"curve_file":file()})).unwrap()["native"].as_u64().unwrap();
        session.execute("native.style", &json!({"native":id,"curve":1,"frame":11,"width":13.0,"stroke":Paint::solid(Color::BLACK)})).unwrap();
        let before = session.doc.native_object(id).unwrap().sampled(6.0,None).unwrap().1;
        assert_eq!(before.curves[0].curve.appearance.stroke.width,8.0);
        session.execute("native.style", &json!({"native":id,"curve":1,"frame":6,"opacity":0.5})).unwrap();
        let edited = session.doc.native_object(id).unwrap().sampled(6.0,None).unwrap().1;
        assert_eq!(edited.curves[0].curve.appearance.stroke,before.curves[0].curve.appearance.stroke);
        assert_eq!(edited.curves[0].curve.opacity,0.5);
        assert_eq!(session.doc.native_object(id).unwrap().sampled(11.0,None).unwrap().1.curves[0].curve.appearance.stroke.width,13.0);
        session.undo().unwrap();
        assert_eq!(session.doc.native_object(id).unwrap().sampled(6.0,None).unwrap().1,before);
        session.execute("native.key", &json!({"native":id,"target":"object","channel":"opacity","frame":11,"value":0.0})).unwrap();
        assert_eq!(session.doc.native_object(id).unwrap().sampled(6.0,None).unwrap().0.opacity,0.5);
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
    fn region_create_material_and_break_apart() {
        let mut s=Session::new(anicraft_doc::Document::default());
        let layer=s.layer.0;
        let a=s.execute("native.create_curve",&json!({"layer":layer,"points":[[0,0],[100,0],[100,100],[0,100]],"closed":true})).unwrap()["native"].as_u64().unwrap();
        let b=s.execute("native.create_curve",&json!({"layer":layer,"points":[[35,35],[65,35],[65,65],[35,65]],"closed":true})).unwrap()["native"].as_u64().unwrap();
        let n=s.execute("native.create_region",&json!({"outer":a,"inner":b})).unwrap()["native"].as_u64().unwrap();
        assert!(s.doc.native_object(a).is_none() && s.doc.native_object(b).is_none());
        s.execute("native.region_style",&json!({"native":n,"frame":1,"points":[[0.0,1.0],[0.5,0.8],[1.0,0.0]]})).unwrap();
        s.execute("native.region_style",&json!({"native":n,"frame":11,"points":[[0.0,1.0],[0.5,0.2],[1.0,0.0]]})).unwrap();
        let o=s.doc.native_object(n).unwrap();
        let (shown,file)=o.sampled(6.0,None).unwrap();
        assert!((shown.effective_region_style(&file).profile.points[1][1]-0.5).abs()<1e-6);
        assert!(s.execute("native.edit_topology",&json!({"native":n,"curve":1,"operation":"periodic","periodic":false})).is_err());
        let result=s.execute("native.break_apart",&json!({"native":n})).unwrap();
        assert_eq!(result["curves"].as_array().unwrap().len(),2);
        assert!(s.doc.bitmap(anicraft_doc::BitmapId(result["bitmap"].as_u64().unwrap())).is_some());
        assert!(s.doc.validate_native_objects().is_ok());
        s.undo().unwrap();
        assert!(s.doc.native_object(n).is_some());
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

// A binding flag shared across authored geometry snapshots, not a numeric track.
fn debris_cutout(s: &mut Session, p: &Value) -> Result<Value> {
    let native = id(p, "native")?;
    let debris = NodeId(id(p, "debris")?);
    let enabled = p["enabled"].as_bool().ok_or_else(|| EngineError::Param("expected boolean enabled".into()))?;
    let mut obj = editable(s, native)?;
    let mut found = false;
    for state in std::iter::once(&mut obj.curve_file).chain(obj.frame_curve_files.values_mut()) {
        let Some(bindings) = state.get_mut("debris").and_then(Value::as_array_mut) else { continue };
        for binding in bindings {
            if binding.get("id").and_then(Value::as_u64) == Some(debris.0) {
                found = true;
                if enabled { binding["cutout"] = json!(true); }
                else if let Some(fields) = binding.as_object_mut() { fields.remove("cutout"); }
            }
        }
    }
    if !found { return Err(EngineError::Param("native Debris not found".into())); }
    assign(s, obj)
}

fn transient(s:&mut Session,p:&Value)->Result<Value>{
    let native=id(p,"native")?;
    let debris=id(p,"debris")?;
    let obj=editable(s,native)?;
    if let anicraft_doc::NativeOwner::Layer(layer)=obj.owner
        && (s.timeline().layer(layer).is_none_or(|l|l.locked) || s.timeline().locked_by_folder(layer)) {
        return Err(EngineError::State("Locked or missing Native layer".into()));
    }
    let (_,file)=obj.sampled(s.frame as f32+1.0,None).map_err(EngineError::Param)?;
    if !file.debris.iter().any(|b|b.id.0==debris){return Err(EngineError::State("Missing Debris".into()));}
    let on=p["enabled"].as_bool().ok_or_else(||EngineError::Param("enabled must be boolean".into()))?;
    let map=&mut s.doc.native_routing.transient_debris;
    let list=map.entry(native).or_default();
    list.retain(|&v|v!=debris);
    if on {list.push(debris);}
    if list.is_empty(){map.remove(&native);}
    Ok(json!({"enabled":on}))
}

fn clip_pin(s:&mut Session,p:&Value)->Result<Value>{
    use anicraft_doc::{ElementId,LayerId,ElementKind,SymbolKind,Property,native_pin::ClipPin};
    let element=ElementId(id(p,"element")?);
    let layer=LayerId(id(p,"layer")?);
    if !s.selectable(layer){return Err(EngineError::State("Locked or unavailable MovieClip layer".into()));}
    let current=s.elements_on(layer).into_iter().find(|e|e.id==element).ok_or_else(||EngineError::State("MovieClip not on this frame".into()))?;
    if !matches!(&current.kind,ElementKind::Symbol{symbol,..} if s.doc.symbol(*symbol).is_some_and(|sym|sym.kind==SymbolKind::MovieClip)){
        return Err(EngineError::Param("Pin requires a MovieClip".into()));
    }
    let unpin=p["unpin"].as_bool().unwrap_or(false);
    if unpin!=s.doc.native_routing.clip_pins.contains_key(&element.0){return Err(EngineError::State("Pin state has changed".into()));}
    let inv=s.layer_space(layer).inverse().ok_or_else(||EngineError::State("Singular layer".into()))?;
    let local=inv.mul(&current.transform);
    let raw=anicraft_doc::evaluate_layer_elements_in(&s.doc,s.timeline().layer(layer).unwrap(),s.frame)
        .and_then(|(_,els)|els.iter().find(|e|e.id==element).map(|e|e.rotation_degrees()))
        .ok_or_else(||EngineError::State("No authored clip".into()))?;
    let pin=if unpin {None} else {
        let sources=serde_json::from_value(p["sources"].clone()).map_err(|e|EngineError::Param(format!("Pin sources: {e}")))?;
        let bounds=s.element_bounds_on(layer,element);
        let center=if bounds.is_empty(){current.transform.translation()}else{bounds.center()};
        Some(ClipPin::bind(&s.doc,s.timeline(),s.frame,sources,current.transform,center)
            .ok_or_else(||EngineError::State("Select one curve or two distinct axis points and an optional third point".into()))?)
    };
    let turn=if unpin {local.decompose().rotation.to_degrees()-raw} else {-raw};
    let position=local.translation();
    for key in &mut s.layer_mut(Some(layer))?.keyframes {
        if !key.elements.iter().any(|el|el.id==element){continue;}
        let key=Arc::make_mut(key);
        let driven=key.motion.as_ref().and_then(|m|m.target_index(&key.elements)).is_some_and(|i|key.elements[i].id==element);
        if driven && let Some(m)=&mut key.motion {
            m.tracks.retain(|t|!matches!(t.property,Property::X|Property::Y));
            m.path=None;
            m.pins.clear();
            m.orient=false;
            if let Some(track)=m.track_mut(Property::Rotation){
                for k in &mut track.keys {k.value+=turn;}
            }
            if m.tracks.is_empty() && m.puppet_tracks.is_empty(){key.motion=None;}
        }
        for el in key.elements.iter_mut().filter(|e|e.id==element){
            let mut d=el.transform.decompose();
            d.tx=position.x;
            d.ty=position.y;
            let degrees = el.rotation_degrees() + turn;
            d.rotation = (degrees % 360.0).to_radians();
            let target = Arc::make_mut(el);
            target.record_rotation(degrees);
            target.transform = d.compose();
        }
    }
    if let Some(pin)=pin {
        Arc::make_mut(&mut s.doc.data).bindings.retain(|v|v.element!=element || !matches!(v.property,anicraft_doc::BoundProperty::X|anicraft_doc::BoundProperty::Y));
        s.doc.native_routing.clip_pins.insert(element.0,pin);
    }
    else {s.doc.native_routing.clip_pins.remove(&element.0);}
    Ok(json!({"pinned":!unpin}))
}

fn edit_points(s:&mut Session,p:&Value)->Result<Value>{
    let rows=p["points"].as_array().ok_or_else(||EngineError::Param("Missing points".into()))?;
    let before=s.doc.clone();
    for row in rows {
        let obj=editable(s,id(row,"native")?)?;
        if let anicraft_doc::NativeOwner::Layer(layer)=obj.owner
            && (s.timeline().layer(layer).is_none_or(|l|l.locked) || s.timeline().locked_by_folder(layer)) {
            s.doc=before;
            return Err(EngineError::State("Locked or missing NURBS layer".into()));
        }
        let result=if row.get("curve").is_some(){edit_control(s,row)}
            else if row.get("index").is_some(){edit_attachment_control(s,row)}
            else {edit_attachment(s,row)};
        if let Err(error)=result {s.doc=before;return Err(error);}
    }
    Ok(json!({"count":rows.len()}))
}
