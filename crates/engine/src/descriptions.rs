//! Scene, layer, symbol and keyframe notes. Notes live in the document model, not shell state.
//! Export is a small, versioned JSON tree; merge preserves existing artwork and layer ids.

use crate::{CommandSpec, EngineError, Result, Session};
use anicraft_doc::{Document, Layer, LayerId, LayerKind, MAX_LAYER_DEPTH, MAX_SCENES, Scene, SymbolId, Timeline};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

const MAX_NOTE_BYTES: usize = 8 * 1024 * 1024;
const MAX_SCENE_LAYERS: usize = 1000;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct NotesFile {
    version: u32,
    scenes: Vec<SceneNotes>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SceneNotes {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    layers: Vec<LayerNotes>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct LayerNotes {
    name: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    layers: Vec<LayerNotes>,
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec { id: "frame.python.get", label: "Read Frame Python", menu: "", shortcut: None, params: "{scene:index | symbol:id, layer:id, frame:zero-based key start} -> {source}", mutates: false, run: python_get },
        CommandSpec { id: "frame.python.set", label: "Edit Frame Python", menu: "", shortcut: None, params: "{scene:index | symbol:id, layer:id, frame:zero-based key start, source:string}", mutates: true, run: python_set },
        CommandSpec { id: "description.set", label: "Edit Description", menu: "", shortcut: None, params: "{scene: index | symbol: id, layer?: id, frame?: zero-based key start, text: string}", mutates: true, run: set },
        CommandSpec { id: "description.get", label: "Read Description", menu: "", shortcut: None, params: "{scene: index | symbol: id, layer?: id, frame?: zero-based key start} -> {text}", mutates: false, run: get },
        CommandSpec { id: "description.export", label: "Export Descriptions", menu: "", shortcut: None, params: "{} -> {version:1, scenes:[...]} nested scene and layer descriptions", mutates: false, run: export },
        CommandSpec { id: "description.merge", label: "Import Descriptions", menu: "", shortcut: None, params: "{version:1, scenes:[...]} merge by scene and hierarchical layer names, never delete existing work", mutates: true, run: merge },
    ]
}

fn scene_index(s: &Session, p: &Value) -> Result<usize> {
    let raw = p.get("scene").and_then(Value::as_u64).ok_or_else(|| EngineError::Param("'scene' must be a zero-based scene index".into()))?;
    usize::try_from(raw).ok().filter(|&i| i < s.doc.scenes.len()).ok_or_else(|| EngineError::State("scene no longer exists".into()))
}

#[derive(Clone, Copy)]
enum Owner { Scene(usize), Symbol(SymbolId) }
#[derive(Clone, Copy)]
struct Target { owner: Owner, layer: Option<LayerId>, frame: Option<u32> }

fn target(s: &Session, p: &Value) -> Result<Target> {
    let owner = if let Some(symbol) = p.get("symbol") {
        if p.get("scene").is_some() { return Err(EngineError::Param("choose either scene or symbol".into())); }
        Owner::Symbol(SymbolId(symbol.as_u64().ok_or_else(|| EngineError::Param("'symbol' must be an integer ID".into()))?))
    } else { Owner::Scene(scene_index(s, p)?) };
    let layer = match p.get("layer") {
        None | Some(Value::Null) => None,
        Some(v) => Some(LayerId(v.as_u64().ok_or_else(|| EngineError::Param("'layer' must be an integer ID".into()))?)),
    };
    let frame = match p.get("frame") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_u64().and_then(|n| u32::try_from(n).ok()).filter(|n| *n <= crate::MAX_FRAME)
            .ok_or_else(|| EngineError::Param("'frame' must be a valid zero-based keyframe start".into()))?),
    };
    if frame.is_some() && layer.is_none() { return Err(EngineError::Param("a frame requires a layer ID".into())); }
    Ok(Target { owner, layer, frame })
}

fn missing() -> EngineError { EngineError::State("description target no longer exists or is read-only".into()) }

fn read<'a>(doc: &'a Document, t: Target) -> Result<&'a str> {
    let (note, timeline) = match t.owner {
        Owner::Scene(i) => { let scene = doc.scenes.get(i).ok_or_else(missing)?; (&scene.description, doc.timeline(i)) },
        Owner::Symbol(id) => { let symbol = doc.symbol(id).ok_or_else(missing)?; (&symbol.description, &symbol.timeline) },
    };
    let Some(id) = t.layer else { return Ok(note); };
    let layer = timeline.layer(id).ok_or_else(missing)?;
    let Some(frame) = t.frame else { return Ok(&layer.description); };
    let index = layer.keyframe_starting_at(frame).ok_or_else(missing)?;
    Ok(&layer.keyframes.get(index).ok_or_else(missing)?.description)
}

fn get(s: &mut Session, p: &Value) -> Result<Value> {
    Ok(json!({"text": read(&s.doc, target(s, p)?)?}))
}

fn set(s: &mut Session, p: &Value) -> Result<Value> {
    let t = target(s, p)?;
    let text = p.get("text").and_then(Value::as_str).ok_or_else(|| EngineError::Param("'text' must be a string".into()))?;
    if text.len() > MAX_NOTE_BYTES { return Err(EngineError::Param("a description cannot exceed 8 MiB".into())); }
    // Only authored definitions are writable, never a resolved external symbol or inherited layer.
    let (note, timeline) = match t.owner {
        Owner::Scene(i) => { let scene = Arc::make_mut(s.doc.scenes.get_mut(i).ok_or_else(missing)?); (&mut scene.description, &mut scene.timeline) },
        Owner::Symbol(id) => { let sym = Arc::make_mut(s.doc.library.iter_mut().find(|s| s.id == id).ok_or_else(missing)?); (&mut sym.description, &mut sym.timeline) },
    };
    if let Some(id) = t.layer {
        if let Some(frame) = t.frame {
            let layer = timeline.layer_mut(id).ok_or_else(missing)?;
            let index = layer.keyframe_starting_at(frame).ok_or_else(missing)?;
            layer.keyframe_mut(index).ok_or_else(missing)?.description = text.to_owned();
        } else {
            timeline.layer_mut(id).ok_or_else(missing)?.description = text.to_owned();
        }
    } else { *note = text.to_owned(); }
    let mut result = match t.owner {
        Owner::Scene(i) => json!({"scene": i}),
        Owner::Symbol(id) => json!({"symbol": id.0}),
    };
    result["layer"] = json!(t.layer.map(|id| id.0));
    if let Some(frame) = t.frame { result["frame"] = json!(frame); }
    result["bytes"] = json!(text.len());
    Ok(result)
}

fn python_get(s: &mut Session, p: &Value) -> Result<Value> {
    let t = target(s, p)?;
    let (Some(layer), Some(frame)) = (t.layer, t.frame) else { return Err(EngineError::Param("Python source requires an authored keyframe".into())); };
    let timeline = match t.owner {
        Owner::Scene(i) => s.doc.timeline(i),
        Owner::Symbol(id) => &s.doc.symbol(id).ok_or_else(missing)?.timeline,
    };
    let l = timeline.layer(layer).ok_or_else(missing)?;
    let k = l.keyframe_starting_at(frame).and_then(|i| l.keyframes.get(i)).ok_or_else(missing)?;
    Ok(json!({"source":k.python_source}))
}

fn python_set(s: &mut Session, p: &Value) -> Result<Value> {
    let t = target(s, p)?;
    let (Some(layer), Some(frame)) = (t.layer, t.frame) else { return Err(EngineError::Param("Python source requires an authored keyframe".into())); };
    let source = p["source"].as_str().ok_or_else(|| EngineError::Param("source must be a string".into()))?;
    if source.len() > 4 * 1024 * 1024 || source.contains('\0') { return Err(EngineError::Param("invalid Python source (4 MiB maximum, no NUL)".into())); }
    let timeline = match t.owner {
        Owner::Scene(i) => &mut Arc::make_mut(s.doc.scenes.get_mut(i).ok_or_else(missing)?).timeline,
        Owner::Symbol(id) => &mut Arc::make_mut(s.doc.library.iter_mut().find(|sym| sym.id == id).ok_or_else(missing)?).timeline,
    };
    let l = timeline.layer_mut(layer).ok_or_else(missing)?;
    let i = l.keyframe_starting_at(frame).ok_or_else(missing)?;
    l.keyframe_mut(i).ok_or_else(missing)?.python_source = source.to_owned();
    Ok(json!({"bytes":source.len()}))
}

fn kind_label(k: LayerKind) -> &'static str {
    match k {
        LayerKind::Normal => "normal",
        LayerKind::Folder => "folder",
        LayerKind::Mask => "mask",
        LayerKind::Guide => "guide",
        LayerKind::Camera => "camera",
        LayerKind::Armature => "armature",
    }
}

fn parse_kind(text: &str) -> Result<LayerKind> {
    match text {
        "" | "normal" => Ok(LayerKind::Normal),
        "folder" => Ok(LayerKind::Folder),
        "mask" => Ok(LayerKind::Mask),
        "guide" => Ok(LayerKind::Guide),
        "camera" => Ok(LayerKind::Camera),
        "armature" => Ok(LayerKind::Armature),
        _ => Err(EngineError::Param(format!("unknown layer kind '{text}'"))),
    }
}

fn layer_tree(tl: &Timeline, parent: Option<LayerId>) -> Vec<LayerNotes> {
    tl.layers.iter().filter(|layer| layer.parent == parent).map(|layer| LayerNotes {
        name: layer.name.clone(),
        kind: kind_label(layer.kind).into(),
        description: layer.description.clone(),
        layers: layer_tree(tl, Some(layer.id)),
    }).collect()
}

fn snapshot(doc: &Document) -> NotesFile {
    NotesFile {
        version: 1,
        scenes: doc.scenes.iter().map(|scene| SceneNotes {
            name: scene.name.clone(),
            description: scene.description.clone(),
            layers: layer_tree(&scene.timeline, None),
        }).collect(),
    }
}

fn export(s: &mut Session, _p: &Value) -> Result<Value> {
    serde_json::to_value(snapshot(&s.doc)).map_err(|e| EngineError::Format(e.to_string()))
}

fn validate_layer(node: &LayerNotes, depth: usize, count: &mut usize) -> Result<()> {
    *count += 1;
    if *count > MAX_SCENE_LAYERS || depth >= MAX_LAYER_DEPTH {
        return Err(EngineError::Param("description hierarchy exceeds layer count/depth limits".into()));
    }
    if node.name.trim().is_empty() || node.name.chars().count() > 128 || node.description.len() > MAX_NOTE_BYTES {
        return Err(EngineError::Param("invalid layer name or description size".into()));
    }
    let kind = parse_kind(&node.kind)?;
    if !node.layers.is_empty() && !matches!(kind, LayerKind::Folder | LayerKind::Mask | LayerKind::Guide) {
        return Err(EngineError::Param("only folders, masks and guides can contain layers".into()));
    }
    for child in &node.layers {
        if matches!(kind, LayerKind::Mask | LayerKind::Guide) && parse_kind(&child.kind)? != LayerKind::Normal {
            return Err(EngineError::Param("mask/guide children must be normal layers".into()));
        }
        validate_layer(child, depth + 1, count)?;
    }
    Ok(())
}

fn validate(tree: &NotesFile) -> Result<()> {
    if tree.version != 1 || tree.scenes.len() > MAX_SCENES {
        return Err(EngineError::Param("expected descriptions JSON version 1 with at most 1000 scenes".into()));
    }
    for scene in &tree.scenes {
        if scene.name.trim().is_empty() || scene.name.chars().count() > 256 || scene.description.len() > MAX_NOTE_BYTES {
            return Err(EngineError::Param("invalid scene name or description size".into()));
        }
        let mut count = 0;
        for layer in &scene.layers { validate_layer(layer, 0, &mut count)?; }
    }
    Ok(())
}

fn merge_layers(doc: &mut Document, scene_idx: usize, parent: Option<LayerId>, list: &[LayerNotes], created: &mut usize) -> Result<()> {
    for note in list {
        let kind = parse_kind(&note.kind)?;
        let hit = doc.scenes.get(scene_idx).and_then(|scene| scene.timeline.layers.iter()
            .find(|layer| layer.parent == parent && layer.name == note.name && layer.kind == kind).map(|layer| layer.id));
        let id = if let Some(id) = hit {
            id
        } else {
            let current = doc.scenes.get(scene_idx).map_or(0, |scene| scene.timeline.layers.len());
            if current >= MAX_SCENE_LAYERS {
                return Err(EngineError::State("scene has reached the 1000-layer limit".into()));
            }
            let id = LayerId(doc.alloc_id());
            let mut layer = Layer::new(id, note.name.clone());
            layer.kind = kind;
            layer.parent = parent;
            if matches!(kind, LayerKind::Folder | LayerKind::Camera) {
                layer.keyframes.clear();
            }
            let Some(scene) = doc.scenes.get_mut(scene_idx) else { return Err(EngineError::State("scene no longer exists".into())); };
            let timeline = &mut Arc::make_mut(scene).timeline;
            let insert_at = match parent {
                Some(pid) => timeline.layers.iter().position(|layer| layer.id == pid).map_or(timeline.layers.len(), |idx| timeline.group_range(idx).end),
                None => timeline.layers.len(),
            };
            timeline.layers.insert(insert_at, Arc::new(layer));
            *created += 1;
            id
        };
        if let Some(scene) = doc.scenes.get_mut(scene_idx) {
            if let Some(layer) = Arc::make_mut(scene).timeline.layer_mut(id) {
                layer.description.clone_from(&note.description);
            }
        }
        merge_layers(doc, scene_idx, Some(id), &note.layers, created)?;
    }
    Ok(())
}

fn merge(s: &mut Session, p: &Value) -> Result<Value> {
    let input: NotesFile = serde_json::from_value(p.clone()).map_err(|e| EngineError::Param(format!("invalid description hierarchy: {e}")))?;
    validate(&input)?;
    let mut scenes_added = 0;
    let mut layers_added = 0;
    for note in &input.scenes {
        let scene_idx = match s.doc.scenes.iter().position(|scene| scene.name == note.name) {
            Some(idx) => idx,
            None => {
                if s.doc.scenes.len() >= MAX_SCENES { return Err(EngineError::State("maximum number of scenes reached".into())); }
                s.doc.scenes.push(Arc::new(Scene::new(&note.name)));
                scenes_added += 1;
                s.doc.scenes.len() - 1
            }
        };
        if let Some(scene) = s.doc.scenes.get_mut(scene_idx) { Arc::make_mut(scene).description.clone_from(&note.description); }
        merge_layers(&mut s.doc, scene_idx, None, &note.layers, &mut layers_added)?;
        if s.doc.scenes.get(scene_idx).is_some_and(|scene| !scene.timeline.layers.iter().any(|layer| !matches!(layer.kind, LayerKind::Folder | LayerKind::Camera))) {
            let id = LayerId(s.doc.alloc_id());
            if let Some(scene) = s.doc.scenes.get_mut(scene_idx) {
                Arc::make_mut(scene).timeline.layers.push(Arc::new(Layer::new(id, "Layer 1")));
                layers_added += 1;
            }
        }
        if let Some(scene) = s.doc.scenes.get_mut(scene_idx) { Arc::make_mut(scene).timeline.repair_masks(); }
    }
    Ok(json!({"scenesAdded": scenes_added, "layersAdded": layers_added}))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    #[test]
    fn symbol_and_named_frame_descriptions_survive_undo_save_and_duplicate() {
        use anicraft_doc::{Keyframe, Symbol, SymbolKind};
        let mut s = Session::default();
        let id = SymbolId(s.doc.alloc_id());
        let layer = LayerId(s.doc.alloc_id());
        let mut labels = Layer::new(layer, "Phases");
        labels.puppet_labels = true;
        let mut a = Keyframe::new(0, 1);
        a.label = "START".into();
        let mut b = Keyframe::new(1, 1);
        b.label = "ON".into();
        labels.keyframes = vec![Arc::new(a), Arc::new(b)];
        s.doc.library.push(Arc::new(Symbol { description: String::new(), id, name: "Puppet".into(),
            kind: SymbolKind::MovieClip, linkage: None, scale_grid: None, scale_grid_kept: None,
            timeline: Timeline { layers: vec![Arc::new(labels)] }, usd: None }));
        let symbol = json!({"symbol": id.0});
        let first = json!({"symbol": id.0, "layer": layer.0, "frame": 0});
        let second = json!({"symbol": id.0, "layer": layer.0, "frame": 1});
        let note = "{\n  \"title\": \"Фаза\"\n}\n";
        let mut p = symbol.clone(); p["text"] = json!("Symbol text");
        s.execute("description.set", &p).unwrap();
        let mut p = first.clone(); p["text"] = json!(note);
        s.execute("description.set", &p).unwrap();
        assert_eq!(s.execute("description.get", &first).unwrap()["text"], json!(note));
        assert_eq!(s.execute("description.get", &second).unwrap()["text"], json!(""));
        s.undo().unwrap();
        assert_eq!(s.execute("description.get", &first).unwrap()["text"], json!(""));
        s.redo().unwrap();
        let inspected = s.execute("puppet.inspect", &json!({"symbol": id.0, "phase": 0})).unwrap();
        assert_eq!(inspected["name"], json!("START"));
        assert_eq!(inspected["symbol_description"], json!("Symbol text"));
        assert_eq!(inspected["phase_description"], json!(note));
        assert_eq!(crate::format::version_for(&s.doc), crate::format::FRAME_SYMBOL_DESCRIPTION_VERSION);
        let mut doc = crate::format::from_json(&crate::format::to_json(&s.doc).unwrap()).unwrap();
        assert_eq!(read(&doc, target(&s, &first).unwrap()).unwrap(), note);
        let copy_id = doc.duplicate_symbol(id, "Copy".into()).unwrap();
        let copy = doc.symbol(copy_id).unwrap();
        assert_eq!(copy.description, "Symbol text");
        assert_eq!(copy.timeline.layers[0].keyframes[0].description, note);
    }

    #[test]
    fn frame_python_module_is_separate_undoable_and_versioned() {
        use anicraft_doc::{Keyframe, Symbol, SymbolKind};
        let mut s = Session::default();
        let id = SymbolId(s.doc.alloc_id());
        let layer = LayerId(s.doc.alloc_id());
        let mut labels = Layer::new(layer, "Phases");
        labels.puppet_labels = true;
        let mut a = Keyframe::new(0, 1);
        a.label = "START".into();
        a.description = "metadata".into();
        let mut b = Keyframe::new(1, 1);
        b.label = "ON".into();
        labels.keyframes = vec![Arc::new(a), Arc::new(b)];
        s.doc.library.push(Arc::new(Symbol { description: String::new(), id, name: "Puppet".into(),
            kind: SymbolKind::MovieClip, linkage: None, scale_grid: None, scale_grid_kept: None,
            timeline: Timeline { layers: vec![Arc::new(labels)] }, usd: None }));
        let first = json!({"symbol":id.0,"layer":layer.0,"frame":0});
        let second = json!({"symbol":id.0,"layer":layer.0,"frame":1});
        let source = "def greet(puppet):\n\tprint('Привет', puppet.phase)\n\treturn\n";
        let mut p = first.clone(); p["source"] = json!(source);
        s.execute("frame.python.set", &p).unwrap();
        assert_eq!(s.execute("frame.python.get", &first).unwrap()["source"], source);
        assert_eq!(s.execute("frame.python.get", &second).unwrap()["source"], "");
        assert_eq!(s.execute("description.get", &first).unwrap()["text"], "metadata");
        s.undo().unwrap();
        assert_eq!(s.execute("frame.python.get", &first).unwrap()["source"], "");
        s.redo().unwrap();
        assert_eq!(s.execute("puppet.inspect", &json!({"symbol":id.0,"phase":0})).unwrap()["phase_python"], source);
        assert_eq!(crate::format::version_for(&s.doc), crate::format::FRAME_PYTHON_VERSION);
        let mut back = crate::format::from_json(&crate::format::to_json(&s.doc).unwrap()).unwrap();
        let copy = back.duplicate_symbol(id, "Copy".into()).unwrap();
        assert_eq!(back.symbol(copy).unwrap().timeline.layers[0].keyframes[0].python_source, source);
        let old: Keyframe = serde_json::from_value(json!({"start":0,"duration":1})).unwrap();
        assert!(old.python_source.is_empty());
    }

    #[test]
    fn frame_notes_do_not_create_keys_or_require_valid_json() {
        let mut s = Session::default();
        let layer = s.doc.scenes[0].timeline.layers[0].id;
        let key = Arc::make_mut(&mut Arc::make_mut(&mut s.doc.scenes[0]).timeline.layers[0]).keyframe_mut(0).unwrap();
        key.duration = 5;
        let n = s.doc.scenes[0].timeline.layers[0].keyframes.len();
        assert!(set(&mut s, &json!({"scene":0,"layer":layer.0,"frame":2,"text":"wrong frame"})).is_err());
        let raw = "{ unfinished JSON\n";
        set(&mut s, &json!({"scene":0,"layer":layer.0,"frame":0,"text":raw})).unwrap();
        assert_eq!(s.doc.scenes[0].timeline.layers[0].keyframes.len(), n);
        assert_eq!(get(&mut s, &json!({"scene":0,"layer":layer.0,"frame":0})).unwrap()["text"], json!(raw));
        let key: anicraft_doc::Keyframe = serde_json::from_value(json!({"start":0,"duration":1})).unwrap();
        assert!(key.description.is_empty());
    }

    #[test]
    fn roundtrip_merges_without_removing_existing_layers() {
        let mut source = Session::default();
        let first = source.doc.scenes[0].timeline.layers[0].id;
        set(&mut source, &json!({"scene":0,"layer":first.0,"text":"layer notes"})).unwrap();
        set(&mut source, &json!({"scene":0,"text":"scene notes"})).unwrap();
        let data = export(&mut source, &json!({})).unwrap();
        let mut target = Session::default();
        let old = target.doc.scenes[0].timeline.layers[0].id;
        merge(&mut target, &data).unwrap();
        assert_eq!(target.doc.scenes[0].timeline.layers[0].id, old);
        assert_eq!(target.doc.scenes[0].timeline.layers[0].description, "layer notes");
        assert_eq!(target.doc.scenes[0].description, "scene notes");
    }

    #[test]
    fn import_creates_nested_layers_and_is_idempotent() {
        let data = json!({"version":1,"scenes":[{"name":"Scene 1","description":"a","layers":[{"name":"Folder","kind":"folder","layers":[{"name":"Inner","description":"b"}]}]}]});
        let mut session = Session::default();
        let original = session.doc.scenes[0].timeline.layers.len();
        merge(&mut session, &data).unwrap();
        assert_eq!(session.doc.scenes[0].timeline.layers.len(), original + 2);
        assert_eq!(session.doc.scenes[0].timeline.layers[2].parent, Some(session.doc.scenes[0].timeline.layers[1].id));
        merge(&mut session, &data).unwrap();
        assert_eq!(session.doc.scenes[0].timeline.layers.len(), original + 2);
    }
}
