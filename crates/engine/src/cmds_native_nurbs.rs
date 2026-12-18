//! Native Craft NURBS import/persistence commands, without any ComposeCraft dependency.
//! The engine exposes a headless/Python gateway. Frame evaluation, property tracks and
//! control editing live in the extended command registry; no GUI editor is implied.

use crate::params::{opt_bool, opt_f32, opt_str, opt_u64, opt_u32};
use crate::{CommandSpec, EngineError, Result, Session};
use anicraft_doc::{LayerId, NativeOwner, SymbolId, MAX_CURVE_FILE_BYTES};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;

pub fn specs() -> Vec<CommandSpec> {
    let c = |id, label, params, mutates, run| CommandSpec { id, label, menu: "", shortcut: None, params, mutates, run };
    vec![
        c("native.import_curve_file", "Import Native NURBS", "{symbol: id | layer: id, name?: text, curve_file?: the CN.007 JSON object/string, path?: file path, keyframe?: bool (attach to keyframe), at_frame?:1-based target frame; exactly one of curve_file/path} → {native, owner}; embeds the complete authored CurveFile without creating extra layers", true, import_curve_file as crate::RunFn),
        c("native.list", "List Native NURBS", "{symbol?: id, layer?: id} → {objects: [{native, owner, name, visible, opacity, placement}]}", false, list),
        c("native.typed_validate", "Validate CN.007 Geometry", "{native: id} → {valid: true, level: cn007, curves, debris}; validates complete CN.007 NURBS geometry without modifying the authored document", false, typed_validate),
        c("native.validate", "Validate Native NURBS Container", "{native: id} → {valid: true, native}; structural validation only, not a substitute for CN.007 typed geometry validation", false, validate),
        c("native.get", "Get Native NURBS", "{native: id} → {object} including the embedded full CurveFile", false, get),
        c("native.set", "Set Native NURBS Properties", "{native: id, name?, visible?, opacity?, max_segment_length_px?, max_deviation_px?} → {native, changed}; stores authored properties and CN.009 raster quality", true, set),
        c("native.remove", "Remove Native NURBS", "{native: id} removes the embedded bundle from the owning symbol/layer (undoable)", true, remove),
    ]
}

fn owner(p: &Value) -> Result<NativeOwner> {
    let symbol = opt_u64(p, "symbol")?;
    let layer = opt_u64(p, "layer")?;
    match (symbol, layer) {
        (Some(id), None) if id > 0 => Ok(NativeOwner::Symbol(SymbolId(id))),
        (None, Some(id)) if id > 0 => Ok(NativeOwner::Layer(LayerId(id))),
        _ => Err(EngineError::Param("provide exactly one nonzero 'symbol' or 'layer' owner id".into())),
    }
}

fn bundle(p: &Value) -> Result<Value> {
    let path = opt_str(p, "path")?;
    let inline = p.get("curve_file").filter(|v| !v.is_null());
    let text = match (path, inline) {
        (Some(path), None) if !path.trim().is_empty() => {
            let path = Path::new(path);
            if crate::vfs::len(path)? > MAX_CURVE_FILE_BYTES as u64 {
                return Err(EngineError::Param("native CurveFile exceeds 8 MiB".into()));
            }
            crate::vfs::read_to_string(path)?
        }
        (None, Some(Value::String(text))) => text.clone(),
        (None, Some(obj @ Value::Object(_))) => {
            // This is a typed JSON command; the object is already parsed by the dispatcher.
            return Ok(obj.clone());
        }
        _ => return Err(EngineError::Param("provide exactly one of 'curve_file' or 'path'".into())),
    };
    if text.len() > MAX_CURVE_FILE_BYTES { return Err(EngineError::Param("native CurveFile exceeds 8 MiB".into())); }
    serde_json::from_str(&text).map_err(|e| EngineError::Param(format!("CurveFile JSON: {e}")))
}

pub(crate) fn import_curve_file(s: &mut Session, p: &Value) -> Result<Value> {
    let owner = owner(p)?;
    let json = bundle(p)?;
    let target_frame = opt_u32(p, "at_frame")?.unwrap_or(s.frame + 1);
    let local_frame = target_frame.checked_sub(1).ok_or_else(|| EngineError::Param("at_frame must be >= 1".into()))?;
    // Imported authored curve names are preserved exactly. Reject collisions instead of
    // silently renaming source records and breaking external binding addresses.
    let timeline = crate::native_namespace::timeline_of(&s.doc, owner).ok_or_else(|| EngineError::State("missing native owner timeline".into()))?;
    let mut names = std::collections::HashSet::new();
    if let Some(curves) = json.get("curves").and_then(Value::as_array) {
        for curve in curves {
            let Some(curve_name) = curve.get("name").and_then(Value::as_str) else { continue };
            if curve_name.trim().is_empty() { continue; }
            if !names.insert(curve_name.to_lowercase()) || crate::native_namespace::taken(&s.doc, timeline, local_frame, curve_name, None, None) {
                return Err(EngineError::Param("import contains a duplicate curve name or conflicts with an existing MovieClip/curve in this frame".into()));
            }
        }
    }
    let name = opt_str(p, "name")?.map(str::to_string).unwrap_or_else(|| match owner {
        NativeOwner::Symbol(_) => "Native NURBS".to_string(),
        NativeOwner::Layer(_) => "Native NURBS on Layer".to_string(),
    });
    let id = s.doc.add_native_curve_file(owner, name, json).map_err(EngineError::Param)?;
    if p.get("keyframe").and_then(Value::as_bool).unwrap_or(false) { crate::cmds_native_nurbs_ext::attach_to_keyframe_at(s, owner, id, target_frame)?; }
    Ok(json!({"native": id, "owner": owner}))
}

fn list(s: &mut Session, p: &Value) -> Result<Value> {
    let symbol = opt_u64(p, "symbol")?;
    let layer = opt_u64(p, "layer")?;
    if symbol.is_some() && layer.is_some() { return Err(EngineError::Param("filter by one owner at a time".into())); }
    let wanted = symbol.map(|id| NativeOwner::Symbol(SymbolId(id))).or_else(|| layer.map(|id| NativeOwner::Layer(LayerId(id))));
    let objects: Vec<Value> = s.doc.native_objects.iter().filter(|obj| wanted.is_none_or(|w| obj.owner == w)).map(|obj| json!({
        "native": obj.id, "owner": obj.owner, "name": obj.name_at(s.frame + 1), "visible": obj.visible,
        "opacity": obj.opacity, "placement": obj.placement, "representation": obj.representation,
        "tracks": obj.tracks.len(), "anchors": obj.anchors.len(), "components": obj.components.len(),
    })).collect();
    Ok(json!({"objects": objects}))
}

fn validate(s: &mut Session, p: &Value) -> Result<Value> {
    let id = opt_u64(p, "native")?.ok_or_else(|| EngineError::Param("'native' object id is required".into()))?;
    let obj = s.doc.native_object(id).ok_or_else(|| EngineError::State(format!("no native object {id}")))?;
    obj.validate().map_err(EngineError::Param)?;
    Ok(json!({"native":id,"valid":true,"level":"structural"}))
}

fn typed_validate(s: &mut Session, p: &Value) -> Result<Value> {
    let id = opt_u64(p, "native")?.ok_or_else(|| EngineError::Param("'native' object id is required".into()))?;
    let object = s.doc.native_object(id).ok_or_else(|| EngineError::State(format!("no native object {id}")))?;
    let geometry = object.typed_curve_file().map_err(EngineError::Param)?;
    Ok(json!({"native": id, "valid": true, "level": "cn007", "curves": geometry.curves.len(), "debris": geometry.debris.len()}))
}

fn get(s: &mut Session, p: &Value) -> Result<Value> {
    let id = opt_u64(p, "native")?.ok_or_else(|| EngineError::Param("'native' object id is required".into()))?;
    let obj = s.doc.native_object(id).ok_or_else(|| EngineError::State(format!("no native object {id}")))?;
    Ok(json!({"object": obj}))
}

fn set(s: &mut Session, p: &Value) -> Result<Value> {
    let id = opt_u64(p, "native")?.ok_or_else(|| EngineError::Param("'native' object id is required".into()))?;
    let name = opt_str(p, "name")?;
    let visible = opt_bool(p, "visible")?;
    let opacity = opt_f32(p, "opacity")?;
    let length = opt_f32(p, "max_segment_length_px")?.map(f64::from);
    let deviation = opt_f32(p, "max_deviation_px")?.map(f64::from);
    if name.is_none() && visible.is_none() && opacity.is_none() && length.is_none() && deviation.is_none() { return Err(EngineError::Param("no properties supplied".into())); }
    if opacity.is_some_and(|x| !(0.0..=1.0).contains(&x)) { return Err(EngineError::Param("opacity must be in 0..=1".into())); }
    if name.is_some_and(|n| n.trim().is_empty() || n.chars().count() > 256) { return Err(EngineError::Param("name must be 1..=256 characters".into())); }
    if let Some(new_name) = name {
        let object = s.doc.native_object(id).ok_or_else(|| EngineError::State(format!("no native object {id}")))?;
        let root = object.root_id().ok_or_else(|| EngineError::Param("missing native root curve".into()))?;
        let timeline = crate::native_namespace::timeline_of(&s.doc, object.owner).ok_or_else(|| EngineError::State("missing native owner timeline".into()))?;
        if crate::native_namespace::taken(&s.doc, timeline, s.frame, new_name, None, Some((id, root))) {
            return Err(EngineError::Param("curve name conflicts with another curve or MovieClip instance in this frame".into()));
        }
    }
    let obj = Arc::make_mut(&mut s.doc.native_objects).iter_mut().find(|obj| obj.id == id).ok_or_else(|| EngineError::State(format!("no native object {id}")))?;
    let before = obj.clone();
    if let Some(n) = name { let root = obj.root_id().ok_or_else(|| EngineError::Param("missing native root curve".into()))?; obj.rename_curve(root, n).map_err(EngineError::Param)?; }
    if let Some(v) = visible { obj.visible = v; }
    if let Some(a) = opacity { obj.opacity = a; }
    if let Some(v) = length { obj.sampling.max_segment_length_px = v; }
    if let Some(v) = deviation { obj.sampling.max_deviation_px = v; }
    if let Err(error) = obj.sampling.validate() { *obj = before; return Err(EngineError::Param(error)); }
    Ok(json!({"native": id, "changed": *obj != before}))
}

fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    let id = opt_u64(p, "native")?.ok_or_else(|| EngineError::Param("'native' object id is required".into()))?;
    if !s.doc.remove_native_object(id) { return Err(EngineError::State(format!("no native object {id}"))); }
    Ok(json!({"removed": id}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use anicraft_doc::Document;

    fn curve_file() -> Value {
        // Structural fixture, not a typed geometry fixture. Later Craft NURBS adapter tests
        // must verify topology, evaluation, pasted subtrees and Debris shape.
        json!({"format":"craft-nurbs-curve","version":1,"root":1,
            "curves":[{"id":1,"name":"C","curve":{"preserved":{"rgba":[0.3,0.8,0.1,0.0]}}}],
            "debris":[{"id":5,"base":1,"phases":[{"source":1}]}]})
    }

    #[test]
    fn native_import_save_reopen_undo_redo_and_remove() {
        let mut s = Session::new(Document::default());
        let sym = s.doc.alloc_id();
        s.doc.library.push(Arc::new(anicraft_doc::Symbol { description: String::new(), usd: None,  id: SymbolId(sym), name: "NURBS owner".into(), kind: Default::default(), linkage: None, scale_grid: None, scale_grid_kept: None, timeline: Default::default() }));
        let fixture = curve_file();
        let v = s.execute("native.import_curve_file", &json!({"symbol":sym,"curve_file":fixture})).unwrap();
        let id = v["native"].as_u64().unwrap();
        assert_eq!(s.execute("native.get", &json!({"native":id})).unwrap()["object"]["curve_file"], curve_file());
        assert_eq!(s.execute("native.validate", &json!({"native":id})).unwrap()["level"], "structural");
        // The legacy test fixture is intentionally a structurally valid but
        // mathematically incomplete native curve; the typed gateway rejects it.
        assert!(s.execute("native.typed_validate", &json!({"native":id})).is_err());
        let encoded = crate::format::to_json(&s.doc).unwrap();
        assert_eq!(crate::format::version_for(&s.doc), crate::format::NATIVE_NURBS_VERSION);
        let reopened = crate::format::from_json(&encoded).unwrap();
        assert_eq!(reopened.native_object(id).unwrap().curve_file, curve_file());
        s.undo().unwrap();
        assert!(s.doc.native_object(id).is_none());
        s.redo().unwrap();
        assert!(s.doc.native_object(id).is_some());
        s.execute("native.set", &json!({"native":id,"visible":false,"opacity":0.0})).unwrap();
        assert_eq!(s.doc.native_object(id).unwrap().curve_file, curve_file());
        s.execute("native.remove", &json!({"native":id})).unwrap();
        assert!(s.doc.native_object(id).is_none());
    }

    #[test]
    fn native_object_lifetime_tracks_layer_scene_and_symbol_owners() {
        let mut s = Session::new(Document::default());
        let layer = s.doc.scenes[0].timeline.layers[0].id;
        let first = s.execute("native.import_curve_file", &json!({"layer":layer.0,"curve_file":curve_file()})).unwrap()["native"].as_u64().unwrap();
        let copied = s.execute("layer.duplicate", &json!({"layer":layer.0})).unwrap();
        let new_layer = copied["layer"].as_u64().unwrap();
        assert!(s.doc.native_objects.iter().any(|o| o.owner == NativeOwner::Layer(LayerId(new_layer)) && o.id != first));
        let scene_count = s.doc.scenes.len();
        s.execute("scene.duplicate", &json!({"scene":0})).unwrap();
        assert_eq!(s.doc.scenes.len(), scene_count + 1);
        assert_eq!(s.doc.native_objects.len(), 4);
        s.execute("scene.delete", &json!({"scene":1,"confirm":true})).unwrap();
        assert_eq!(s.doc.native_objects.len(), 2);
        s.doc.validate_native_objects().unwrap();
        s.execute("layer.delete", &json!({"layer":new_layer,"confirm":true})).unwrap();
        assert_eq!(s.doc.native_objects.len(), 1);
        assert_eq!(s.doc.native_objects[0].id, first);
        s.doc.validate_native_objects().unwrap();
        let symbol = s.doc.alloc_id();
        s.doc.library.push(Arc::new(anicraft_doc::Symbol { description: String::new(), usd: None,  id: SymbolId(symbol), name: "NURBS owner".into(), kind: Default::default(), linkage: None, scale_grid: None, scale_grid_kept: None, timeline: Default::default() }));
        s.execute("native.import_curve_file", &json!({"symbol":symbol,"curve_file":curve_file()})).unwrap();
        let duplicate = s.doc.duplicate_symbol(SymbolId(symbol), "NURBS owner copy".into()).unwrap();
        assert_eq!(s.doc.native_objects.iter().filter(|o| o.owner == NativeOwner::Symbol(duplicate)).count(), 1);
        s.doc.validate_native_objects().unwrap();
    }

    #[test]
    fn f8_converts_native_selection_in_scene_and_open_symbol() {
        let mut s=Session::new(Document::default());
        let layer=s.layer;
        let id=s.execute("native.create_curve",&json!({"layer":layer.0,"points":[[40,40],[100,40],[100,100]],"closed":true})).unwrap()["native"].as_u64().unwrap();
        let before=s.element_bounds_on(layer,anicraft_doc::ElementId(id));
        let made=s.execute("modify.convert_to_symbol",&json!({"name":"Native Clip","kind":"movie_clip","native":[id]})).unwrap();
        let symbol=SymbolId(made["symbol"].as_u64().unwrap());
        assert!(s.doc.native_object(id).is_none());
        assert!(!before.is_empty());
        let after=s.element_bounds_on(layer,anicraft_doc::ElementId(made["instance"].as_u64().unwrap()));
        assert!(before.center().distance(after.center())<0.1);
        s.execute("symbol.edit",&json!({"symbol":symbol.0})).unwrap();
        let inner=s.layer;
        let id=s.execute("native.create_curve",&json!({"layer":inner.0,"points":[[0,0],[20,20]],"closed":false})).unwrap()["native"].as_u64().unwrap();
        assert_eq!(s.doc.native_object(id).unwrap().owner,NativeOwner::Layer(inner));
        s.execute("modify.convert_to_symbol",&json!({"name":"Nested","kind":"movie_clip","native":[id]})).unwrap();
        s.doc.validate_native_objects().unwrap();
    }

    #[test]
    fn scene_movieclip_copy_preserves_source_and_native_keys() {
        let mut s = Session::new(Document::default());
        let layer = s.doc.scenes[0].timeline.layers[0].id;
        let original = s.execute("native.import_curve_file", &json!({"layer":layer.0,"curve_file":curve_file()})).unwrap()["native"].as_u64().unwrap();
        s.execute("scene.set_duration", &json!({"frames":37})).unwrap();
        let source = s.doc.scenes[0].clone();
        let before_frame = s.frame;
        let before_layer = s.layer;
        let result = s.execute("scene.copy_to_movieclip", &json!({})).unwrap();
        let id = anicraft_doc::SymbolId(result["symbol"].as_u64().unwrap());
        let clip = s.doc.symbol(id).unwrap();
        assert_eq!(clip.kind, anicraft_doc::SymbolKind::MovieClip);
        assert_eq!(clip.timeline.frame_count(), 37);
        assert_eq!(s.doc.scenes.len(), 1);
        assert_eq!(s.doc.scenes[0], source);
        assert_eq!((s.scene, s.frame, s.layer), (0, before_frame, before_layer));
        let copied_layer = clip.timeline.layers[0].id;
        assert_ne!(copied_layer, layer);
        let copied = s.doc.native_objects.iter().find(|o| o.owner == NativeOwner::Layer(copied_layer)).unwrap();
        assert_ne!(copied.id, original);
        s.doc.validate_native_objects().unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(s.doc.symbol(id).is_none());
        assert_eq!(s.doc.scenes[0], source);
        assert_eq!(s.doc.native_objects.len(), 1);
    }

    #[test]
    fn native_file_cannot_be_written_as_old_document_format() {
        let mut s = Session::new(Document::default());
        let owner = s.doc.scenes[0].timeline.layers[0].id.0;
        s.execute("native.import_curve_file", &json!({"layer":owner,"curve_file":curve_file()})).unwrap();
        let json = crate::format::to_json(&s.doc).unwrap();
        let mut altered: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(altered["version"], json!(5));
        altered["version"] = json!(3);
        assert!(crate::format::from_json(&altered.to_string()).is_err());
    }

    #[test]
    fn refused_import_does_not_change_document() {
        let mut s = Session::new(Document::default());
        let original = s.doc.clone();
        assert!(s.execute("native.import_curve_file", &json!({"symbol":99999,"curve_file":curve_file()})).is_err());
        assert_eq!(s.doc, original);
    }
}
