//! External source declarations and non-linear sequence editing.
//! Source files are not embedded and are never opened by these document-only commands.

use crate::{CommandSpec, EngineError, Result, Session};
use anicraft_doc::{ColorEffect, Element, ElementId, ElementKind, FileReference, LayerId, LinkedSymbol, LoopMode, SceneSource, SequenceClip, SymbolId};
use anicraft_geom::Affine;
use std::sync::Arc;
use anicraft_doc::references::{MAX_REFERENCES, MAX_SEQUENCE_CLIPS, ReferenceKind, ReferenceSymbolEntry, validate_namespace};
use serde_json::{json, Value};

pub fn specs() -> Vec<CommandSpec> {
    let c = |id, label, params, mutates, run| CommandSpec { id, label, menu: "", shortcut: None, params, mutates, run };
    vec![
        c("reference.list", "List External References", "{}", false, list_references),
        c("reference.catalog", "List Referenced Symbols", "{namespace,kind?} → symbols; kind scenes also exposes its library", false, catalog_symbols),
        c("reference.scene_catalog", "List Referenced Scenes", "{namespace} → scenes and frame counts", false, catalog_scenes),
        c("reference.scene_visibility", "Referenced Scene Layer Visibility", "{namespace,scene,layer,visible}; host override applied to every linked use of scene", true, scene_visibility),
        c("reference.scene_motion_blur", "Referenced Scene Layer Motion Blur", "{namespace,scene,layer,enabled}; host override applied to linked MovieClips and render", true, scene_motion_blur),
        c("reference.scene_fx", "Referenced Scene FX Switch", "{namespace,scene,layer?,instance?,enabled}; scene/layer gate or FX instance override in host document", true, scene_fx),
        c("reference.scene_blur", "Referenced Scene Motion Blur Master", "{namespace,scene,enabled}; host-only scene-wide Motion Blur gate", true, scene_blur),
        c("reference.scene_place", "Place Referenced Scene MovieClip", "{namespace,scene,x?,y?}; linked MovieClip on active local keyframe", true, place_scene_movieclip),
        c("reference.refresh", "Refresh All References", "{} → warnings; updates source catalogs (undoable when changed)", true, refresh),
        c("reference.set_enabled", "Enable or Disable Reference", "{kind,namespace,enabled}; preserves the link and source catalogue", true, set_enabled),
        c("reference.set_import_scenes", "Enable Referenced Scenes", "{kind,namespace,enabled}; moves reference between symbols-only and scenes+symbols", true, set_import_scenes),
        c("reference.reload", "Reload Reference", "{kind,namespace} → warnings; refresh just this source and its catalog", true, reload_one),
        c("reference.rename", "Rename Reference Namespace", "{kind,namespace,new_namespace}; updates scene clips and linked symbol handles", true, rename_reference),
        c("reference.update", "Update Reference", "{kind,namespace,new_namespace?,path}; atomically changes source and namespace", true, update_reference),
        c("reference.symbol_place", "Place Linked Symbol", "{namespace,symbol,x?,y?}; keeps a symbolic link, not a copied asset", true, place_linked_symbol),
        c("reference.symbol_replace", "Replace Symbol Instance", "{layer,id,symbol_id? | namespace,symbol}; updates one stage instance preserving transform and timeline", true, replace_instance),
        c("reference.add", "Add External Reference", "{kind:'symbols'|'scenes',namespace,path}; two independent namespace scopes", true, add_reference),
        c("reference.remove", "Remove External Reference", "{kind:'symbols'|'scenes',namespace}; leaves missing linked symbols and scene clips relinkable", true, remove_reference),
        c("sequence.list", "List Sequence Clips", "{}", false, list_sequence),
        c("sequence.rename", "Rename Sequence", "{name}", true, rename_sequence),
        c("sequence.clip_add", "Add Sequence Clip", "{name?,source:{kind:'local',scene:index}|{kind:'referenced',namespace,scene},track?,start?,length?,source_in?,source_out?,speed?,opacity?}", true, add_clip),
        c("sequence.clip_update", "Edit Sequence Clip", "{id, name?, track?, start?, length?, source_in?, source_out?, speed?, opacity?, source?, retime?: [{at,source_frame},...]}", true, update_clip),
        c("sequence.clip_remove", "Remove Sequence Clip", "{id}", true, remove_clip),
    ]
}

fn string<'a>(p: &'a Value, key: &str) -> Result<&'a str> {
    p.get(key).and_then(Value::as_str).ok_or_else(|| EngineError::Param(format!("'{key}' must be text")))
}

fn numeric(p: &Value, key: &str, default: u32) -> Result<u32> {
    match p.get(key) {
        None => Ok(default),
        Some(v) => v.as_u64().and_then(|v| u32::try_from(v).ok()).ok_or_else(|| EngineError::Param(format!("'{key}' must be a nonnegative integer"))),
    }
}

fn real(p: &Value, key: &str, default: f64) -> Result<f64> {
    match p.get(key) {
        None => Ok(default),
        Some(v) => v.as_f64().filter(|v| v.is_finite()).ok_or_else(|| EngineError::Param(format!("'{key}' must be a finite number"))),
    }
}

fn kind(p: &Value) -> Result<bool> {
    match string(p, "kind")? {
        "symbols" => Ok(true),
        "scenes" => Ok(false),
        _ => Err(EngineError::Param("'kind' must be 'symbols' or 'scenes'".into())),
    }
}

fn list_references(s: &mut Session, _p: &Value) -> Result<Value> {
    serde_json::to_value(&s.doc.references).map_err(|e| EngineError::Format(e.to_string()))
}

fn add_reference(s: &mut Session, p: &Value) -> Result<Value> {
    let symbols = kind(p)?;
    let namespace = string(p, "namespace")?.to_owned();
    validate_namespace(&namespace).map_err(EngineError::Param)?;
    let path = string(p, "path")?.to_owned();
    let mut reference = FileReference { namespace: namespace.clone(), path, enabled: true, symbols: Vec::new(), scenes: Vec::new(), folders: Vec::new(), symbol_entries: Vec::new(), refresh_revision: 0 };
    let _ = scan_reference(&mut reference, symbols, s.path.as_deref());
    let refs = if symbols { &mut s.doc.references.symbol_libraries } else { &mut s.doc.references.scenes };
    if let Some(existing) = refs.iter_mut().find(|r| r.namespace == namespace) {
        *existing = reference;
    } else {
        if refs.len() >= MAX_REFERENCES { return Err(EngineError::State("too many external references".into())); }
        refs.push(reference);
    }
    s.doc.references.check().map_err(EngineError::Param)?;
    crate::reference_symbols::refresh(&mut s.doc, s.path.as_deref());
    Ok(json!({"namespace":namespace,"kind":if symbols { "symbols" } else { "scenes" }}))
}

/// Change namespace and source path in a single undoable operation. Validate before mutating.
fn update_reference(s: &mut Session, p: &Value) -> Result<Value> {
    let symbols = kind(p)?;
    let old = string(p, "namespace")?.to_owned();
    let new = p.get("new_namespace").and_then(Value::as_str).unwrap_or(&old).to_owned();
    let path = string(p, "path")?.to_owned();
    validate_namespace(&new).map_err(EngineError::Param)?;
    if path.trim().is_empty() || path.len() > 4096 || path.contains('\0') {
        return Err(EngineError::Param("invalid reference path".into()));
    }
    let refs = if symbols { &s.doc.references.symbol_libraries } else { &s.doc.references.scenes };
    let index = refs.iter().position(|r| r.namespace == old).ok_or_else(|| EngineError::State("reference does not exist".into()))?;
    if new != old && refs.iter().any(|r| r.namespace == new) {
        return Err(EngineError::Param(format!("namespace '{new}' already exists")));
    }
    let previous = if symbols { &s.doc.references.symbol_libraries[index] } else { &s.doc.references.scenes[index] };
    let mut changed = FileReference { namespace: new.clone(), path, enabled: previous.enabled, symbols: previous.symbols.clone(), scenes: previous.scenes.clone(), folders: previous.folders.clone(), symbol_entries: previous.symbol_entries.clone(), refresh_revision: previous.refresh_revision };
    let _ = scan_reference(&mut changed, symbols, s.path.as_deref());
    if symbols { s.doc.references.symbol_libraries[index] = changed; }
    else { s.doc.references.scenes[index] = changed; }
    if new != old {
        if symbols {
            for binding in &mut s.doc.references.linked_symbols {
                if binding.namespace == old && binding.source_kind == (if symbols { ReferenceKind::Symbols } else { ReferenceKind::Scenes }) { binding.namespace = new.clone(); }
            }
        } else {
            for binding in &mut s.doc.references.linked_symbols {
                if binding.namespace == old && binding.source_kind == ReferenceKind::Scenes { binding.namespace = new.clone(); }
            }
            for clip in &mut s.doc.sequence.clips {
                if let SceneSource::Referenced { namespace, .. } = &mut clip.source {
                    if *namespace == old { *namespace = new.clone(); }
                }
            }
            for item in &mut s.doc.references.scene_visibility {
                if item.namespace == old { item.namespace = new.clone(); }
            }
            for item in &mut s.doc.references.scene_motion_blur {
                if item.namespace == old { item.namespace = new.clone(); }
            }
            for item in &mut s.doc.references.scene_fx {
                if item.namespace == old { item.namespace = new.clone(); }
            }
            for item in &mut s.doc.references.scene_blur {
                if item.namespace == old { item.namespace = new.clone(); }
            }
        }
    }
    s.doc.references.check().map_err(EngineError::Param)?;
    crate::reference_symbols::refresh(&mut s.doc, s.path.as_deref());
    Ok(json!({"namespace":new,"kind":if symbols { "symbols" } else { "scenes" }}))
}

/// Reversible visibility toggle, distinct from deleting or detaching the reference.
/// Its linked SymbolIds and sequence clips are deliberately not changed.
fn set_enabled(s: &mut Session, p: &Value) -> Result<Value> {
    let symbols = kind(p)?;
    let namespace = string(p, "namespace")?.to_owned();
    let enabled = p.get("enabled").and_then(Value::as_bool)
        .ok_or_else(|| EngineError::Param("'enabled' must be boolean".into()))?;
    let sources = if symbols { &mut s.doc.references.symbol_libraries } else { &mut s.doc.references.scenes };
    let source = sources.iter_mut().find(|r| r.namespace == namespace)
        .ok_or_else(|| EngineError::State("reference does not exist".into()))?;
    if source.enabled == enabled { return Ok(json!({"namespace":namespace,"enabled":enabled})); }
    source.enabled = enabled;
    let mut warnings = Vec::new();
    if enabled {
        if let Err(error) = scan_reference(source, symbols, s.path.as_deref()) {
            warnings.push(format!("{}: {error}", namespace));
        }
    }
    warnings.extend(crate::reference_symbols::refresh(&mut s.doc, s.path.as_deref()));
    Ok(json!({"namespace":namespace,"enabled":enabled,"warnings":warnings}))
}

/// Toggle scene import without changing the source path or the namespace.
/// Symbol handles follow the source when its type changes; scene clips remain in the
/// document when disabled, so re-enabling the same reference restores their targets.
fn set_import_scenes(s: &mut Session, p: &Value) -> Result<Value> {
    let old_symbols = kind(p)?;
    let namespace = string(p, "namespace")?.to_owned();
    let enabled = p.get("enabled").and_then(Value::as_bool).ok_or_else(|| EngineError::Param("'enabled' must be boolean".into()))?;
    let new_symbols = !enabled;
    if old_symbols == new_symbols { return Ok(json!({"namespace":namespace,"enabled":enabled})); }
    let from = if old_symbols { &s.doc.references.symbol_libraries } else { &s.doc.references.scenes };
    let at = from.iter().position(|r| r.namespace == namespace).ok_or_else(|| EngineError::State("reference does not exist".into()))?;
    let to = if new_symbols { &s.doc.references.symbol_libraries } else { &s.doc.references.scenes };
    if to.iter().any(|r| r.namespace == namespace) { return Err(EngineError::Param("a reference with this namespace exists in the destination scope".into())); }
    if to.len() >= MAX_REFERENCES { return Err(EngineError::State("too many references".into())); }
    let mut item = if old_symbols { s.doc.references.symbol_libraries.remove(at) } else { s.doc.references.scenes.remove(at) };
    let _ = scan_reference(&mut item, new_symbols, s.path.as_deref());
    if new_symbols { s.doc.references.symbol_libraries.push(item); } else { s.doc.references.scenes.push(item); }
    for link in &mut s.doc.references.linked_symbols {
        if link.namespace == namespace && link.source_kind == (if old_symbols { ReferenceKind::Symbols } else { ReferenceKind::Scenes }) {
            link.source_kind = if new_symbols { ReferenceKind::Symbols } else { ReferenceKind::Scenes };
        }
    }
    crate::reference_symbols::refresh(&mut s.doc, s.path.as_deref());
    Ok(json!({"namespace":namespace,"enabled":enabled}))
}

fn remove_reference(s: &mut Session, p: &Value) -> Result<Value> {
    let symbols = kind(p)?;
    let namespace = string(p, "namespace")?;
    let refs = if symbols { &mut s.doc.references.symbol_libraries } else { &mut s.doc.references.scenes };
    let before = refs.len();
    refs.retain(|r| r.namespace != namespace);
    if before == refs.len() { return Err(EngineError::State("reference does not exist".into())); }
    // Keep linked instances, even when their source disappears: they become red placeholders.
    crate::reference_symbols::refresh(&mut s.doc, s.path.as_deref());
    Ok(json!({"removed":namespace}))
}


/// A successful source scan updates the persisted name catalog. Missing files retain
/// their previous name list, so offline references stay visible and relinkable.
fn scan_reference(reference: &mut FileReference, symbols_only: bool, host: Option<&std::path::Path>) -> std::result::Result<(), String> {
    // Even a failed reload invalidates transient artwork and must redraw missing markers.
    // Recording the attempt as part of the host document makes Refresh an undoable edit.
    reference.refresh_revision = reference.refresh_revision.saturating_add(1);
    let path = crate::reference_symbols::resolve_path(host, &reference.path)?;
    let source = crate::format::load_unresolved(&path).map_err(|error| error.to_string())?;
    let mut symbols: Vec<String> = source.library.iter().map(|s| s.name.clone()).collect();
    symbols.sort();
    symbols.dedup();
    let mut scenes: Vec<String> = if symbols_only { Vec::new() } else { source.scenes.iter().map(|s| s.name.clone()).collect() };
    scenes.sort();
    scenes.dedup();
    reference.symbols = symbols;
    reference.scenes = scenes;
    let mut folders = source.library_tree.folders.iter().map(|f| source.entry_path(anicraft_doc::LibraryEntry::Folder(f.id))).collect::<Vec<_>>();
    folders.sort();
    folders.dedup();
    reference.folders = folders;
    let mut entries = source.library.iter().map(|symbol| {
        let folder = source.parent_of(anicraft_doc::LibraryEntry::Item(anicraft_doc::LibraryItem::Symbol(symbol.id)))
            .map(|id| source.entry_path(anicraft_doc::LibraryEntry::Folder(id))).unwrap_or_default();
        ReferenceSymbolEntry { name: symbol.name.clone(), folder }
    }).collect::<Vec<_>>();
    entries.sort_by(|a, b| a.folder.cmp(&b.folder).then(a.name.cmp(&b.name)));
    reference.symbol_entries = entries;
    Ok(())
}

/// Reconcile catalogs on every open, so external additions/removals are visible as soon
/// as the host loads. Failed or intentionally disabled sources keep their last catalog.
/// Only changed persisted metadata makes the host dirty; an ordinary reopen does not.
pub(crate) fn refresh_open_catalogs(doc: &mut anicraft_doc::Document, host: Option<&std::path::Path>) -> bool {
    let mut changed = false;
    for (symbols_only, sources) in [(true, &mut doc.references.symbol_libraries), (false, &mut doc.references.scenes)] {
        for source in sources {
            if !source.enabled { continue; }
            let mut scanned = source.clone();
            if scan_reference(&mut scanned, symbols_only, host).is_err() { continue; }
            if scanned.symbols != source.symbols || scanned.scenes != source.scenes
                || scanned.folders != source.folders || scanned.symbol_entries != source.symbol_entries
                || source.refresh_revision == 0 {
                *source = scanned;
                changed = true;
            }
        }
    }
    changed
}

fn refresh(s: &mut Session, _p: &Value) -> Result<Value> {
    let mut warnings = Vec::new();
    let host = s.path.as_deref();
    for source in &mut s.doc.references.symbol_libraries {
        if !source.enabled { continue; }
        if let Err(error) = scan_reference(source, true, host) { warnings.push(format!("{}: {}", source.namespace, error)); }
    }
    for source in &mut s.doc.references.scenes {
        if !source.enabled { continue; }
        if let Err(error) = scan_reference(source, false, host) { warnings.push(format!("{}: {}", source.namespace, error)); }
    }
    warnings.extend(crate::reference_symbols::refresh(&mut s.doc, s.path.as_deref()));
    Ok(json!({"warnings":warnings,"loaded":s.doc.resolved_symbols.len()}))
}

fn reload_one(s: &mut Session, p: &Value) -> Result<Value> {
    let symbols = kind(p)?;
    let namespace = string(p, "namespace")?;
    let entries = if symbols { &mut s.doc.references.symbol_libraries } else { &mut s.doc.references.scenes };
    let item = entries.iter_mut().find(|r| r.namespace == namespace).ok_or_else(|| EngineError::State(format!("reference '{namespace}' does not exist")))?;
    let mut warnings = Vec::new();
    if !item.enabled { return Ok(json!({"warnings":warnings,"namespace":namespace,"enabled":false})); }
    if let Err(error) = scan_reference(item, symbols, s.path.as_deref()) { warnings.push(format!("{namespace}: {error}")); }
    warnings.extend(crate::reference_symbols::refresh(&mut s.doc, s.path.as_deref()));
    Ok(json!({"warnings":warnings,"namespace":namespace}))
}

fn catalog_symbols(s: &mut Session, p: &Value) -> Result<Value> {
    let namespace = string(p, "namespace")?;
    let source_kind = if p.get("kind").and_then(Value::as_str) == Some("scenes") { ReferenceKind::Scenes } else { ReferenceKind::Symbols };
    let link = s.doc.references.source(source_kind, namespace).ok_or_else(|| EngineError::State(format!("no reference namespace '{namespace}'")))?;
    let path = crate::reference_symbols::resolve_path(s.path.as_deref(), &link.path).map_err(EngineError::State)?;
    let source = crate::format::load_unresolved(&path)?;
    let symbols = source.library.iter().map(|v| json!({"name":v.name,"kind":format!("{:?}",v.kind),"frames":v.timeline.frame_count()})).collect::<Vec<_>>();
    Ok(json!({"namespace":namespace,"path":path.display().to_string(),"symbols":symbols}))
}

fn catalog_scenes(s: &mut Session, p: &Value) -> Result<Value> {
    let namespace = string(p, "namespace")?;
    let link = s.doc.references.scene_source(namespace).ok_or_else(|| EngineError::State(format!("no scene namespace '{namespace}'")))?;
    let path = crate::reference_symbols::resolve_path(s.path.as_deref(), &link.path).map_err(EngineError::State)?;
    let source = crate::format::load_unresolved(&path)?;
    let scenes = source.scenes.iter().map(|v| json!({"name":v.name,"frames":v.frame_count()})).collect::<Vec<_>>();
    Ok(json!({"namespace":namespace,"path":path.display().to_string(),"scenes":scenes}))
}

fn rename_reference(s: &mut Session, p: &Value) -> Result<Value> {
    let symbols = kind(p)?;
    let old = string(p,"namespace")?.to_owned();
    let new = string(p,"new_namespace")?.to_owned();
    validate_namespace(&new).map_err(EngineError::Param)?;
    let refs = if symbols { &mut s.doc.references.symbol_libraries } else { &mut s.doc.references.scenes };
    if !refs.iter().any(|r| r.namespace == old) { return Err(EngineError::State(format!("no reference named '{old}'"))); }
    if new != old && refs.iter().any(|r| r.namespace == new) { return Err(EngineError::Param(format!("namespace '{new}' already exists"))); }
    for r in refs.iter_mut().filter(|r| r.namespace == old) { r.namespace = new.clone(); }
    if symbols {
        for binding in &mut s.doc.references.linked_symbols {
            if binding.namespace == old && binding.source_kind == (if symbols { ReferenceKind::Symbols } else { ReferenceKind::Scenes }) { binding.namespace = new.clone(); }
        }
        crate::reference_symbols::refresh(&mut s.doc, s.path.as_deref());
    } else {
        for binding in &mut s.doc.references.linked_symbols {
            if binding.namespace == old && binding.source_kind == ReferenceKind::Scenes { binding.namespace = new.clone(); }
        }
        for clip in &mut s.doc.sequence.clips {
            if let SceneSource::Referenced { namespace, .. } = &mut clip.source {
                if *namespace == old { *namespace = new.clone(); }
            }
        }
        for item in &mut s.doc.references.scene_visibility {
            if item.namespace == old { item.namespace = new.clone(); }
        }
        for item in &mut s.doc.references.scene_motion_blur {
            if item.namespace == old { item.namespace = new.clone(); }
        }
        for item in &mut s.doc.references.scene_fx {
            if item.namespace == old { item.namespace = new.clone(); }
        }
        for item in &mut s.doc.references.scene_blur {
            if item.namespace == old { item.namespace = new.clone(); }
        }
    }
    s.doc.references.check().map_err(EngineError::Param)?;
    crate::reference_symbols::refresh(&mut s.doc, s.path.as_deref());
    Ok(json!({"namespace":new}))
}

fn place_linked_symbol(s: &mut Session, p: &Value) -> Result<Value> {
    let namespace = string(p,"namespace")?.to_owned();
    validate_namespace(&namespace).map_err(EngineError::Param)?;
    let source_kind = if p.get("kind").and_then(Value::as_str) == Some("scenes") { ReferenceKind::Scenes } else { ReferenceKind::Symbols };
    if !s.doc.references.source_enabled(source_kind, &namespace) {
        return Err(EngineError::State(format!("symbol namespace '{namespace}' is not enabled")));
    }
    let name = string(p,"symbol")?.to_owned();
    let folder = p.get("folder").and_then(Value::as_str).unwrap_or("").to_owned();
    if folder.contains('\0') || folder.len() > 4096 { return Err(EngineError::Param("invalid source folder".into())); }
    if name.is_empty() || name.len() > 256 { return Err(EngineError::Param("invalid symbol name".into())); }
    let x = real(p,"x", f64::from(s.doc.stage.width) / 2.0)?;
    let y = real(p,"y", f64::from(s.doc.stage.height) / 2.0)?;
    if x.abs() > 1.0e6 || y.abs() > 1.0e6 { return Err(EngineError::Param("placement outside stage limits".into())); }
    let handle = SymbolId(s.doc.alloc_id());
    let id = ElementId(s.doc.alloc_id());
    let el = Element { id, name: format!("{namespace}::{name}"), transform: Affine::translate(x as f32,y as f32), color: ColorEffect::default(),
        kind: ElementKind::Symbol { symbol: handle, loop_mode: LoopMode::Loop, first_frame: 0, blend: Default::default(), filters: Vec::new(), events: Vec::new() , playback: Default::default(), pivot: None } };
    s.editable_keyframe()?.elements.push(Arc::new(el));
    s.doc.references.linked_symbols.push(LinkedSymbol { id: handle, namespace, symbol: name, folder, source_kind, scene: None });
    crate::reference_symbols::refresh(&mut s.doc, s.path.as_deref());
    s.select_only([id]);
    Ok(json!({"element":id.0,"handle":handle.0}))
}

fn replace_instance(s: &mut Session, p: &Value) -> Result<Value> {
    let layer = LayerId(p.get("layer").and_then(Value::as_u64).ok_or_else(|| EngineError::Param("'layer' must be an id".into()))?);
    let id = ElementId(p.get("id").and_then(Value::as_u64).ok_or_else(|| EngineError::Param("'id' must be an element id".into()))?);
    let replacement = if let Some(local_id) = p.get("symbol_id").and_then(Value::as_u64) {
        let symbol = SymbolId(local_id);
        if !s.doc.library.iter().any(|x| x.id == symbol) { return Err(EngineError::State("local symbol not found".into())); }
        symbol
    } else {
        let namespace = string(p,"namespace")?.to_owned();
        let name = string(p,"symbol")?.to_owned();
        let folder = p.get("folder").and_then(Value::as_str).unwrap_or("").to_owned();
        if folder.contains('\0') || folder.len() > 4096 { return Err(EngineError::Param("invalid source folder".into())); }
        let source_kind = if p.get("kind").and_then(Value::as_str) == Some("scenes") { ReferenceKind::Scenes } else { ReferenceKind::Symbols };
        if s.doc.references.source(source_kind, &namespace).is_none() || name.is_empty() || name.len() > 256 {
            return Err(EngineError::Param("invalid external symbol namespace or name".into()));
        }
        let handle = SymbolId(s.doc.alloc_id());
        s.doc.references.linked_symbols.push(LinkedSymbol { id: handle, namespace, symbol: name, folder, source_kind, scene: None });
        handle
    };
    // A symbol instance may be held across multiple keyframes with its ElementId unchanged.
    // Replace all occurrences with that id in this layer, preserving the transforms and effects.
    let mut count = 0;
    if let Some(l) = crate::editing::edited_mut(&mut s.doc, s.scene, &s.editing)?.layer_mut(layer) {
        for frame in &mut l.keyframes {
            for element in &mut Arc::make_mut(frame).elements {
                if element.id == id {
                    if let ElementKind::Symbol { symbol, .. } = &mut Arc::make_mut(element).kind {
                        *symbol = replacement;
                        count += 1;
                    }
                }
            }
        }
    }
    if count == 0 { return Err(EngineError::State("symbol instance not found on the specified layer".into())); }
    crate::reference_symbols::refresh(&mut s.doc, s.path.as_deref());
    Ok(json!({"replaced":count,"element":id.0,"symbol":replacement.0}))
}

/// Host-only visibility override for the read-only referenced-scene inspector.
fn scene_visibility(s: &mut Session, p: &Value) -> Result<Value> {
    let namespace = string(p, "namespace")?.to_owned();
    let scene = string(p, "scene")?.to_owned();
    let id = LayerId(p.get("layer").and_then(Value::as_u64)
        .ok_or_else(|| EngineError::Param("'layer' must be an id".into()))?);
    let visible = p.get("visible").and_then(Value::as_bool)
        .ok_or_else(|| EngineError::Param("'visible' must be boolean".into()))?;
    if id.0 == 0 || s.doc.references.scene_source(&namespace).is_none() || scene.is_empty() {
        return Err(EngineError::Param("invalid scene reference or layer".into()));
    }
    let overrides = &mut s.doc.references.scene_visibility;
    if let Some(item) = overrides.iter_mut().find(|item| item.namespace == namespace && item.scene == scene && item.layer == id) {
        item.visible = visible;
    } else {
        overrides.push(anicraft_doc::references::SceneLayerVisibility { namespace, scene, layer: id, visible });
    }
    // Invalidate and rebuild transient MovieClip proxies immediately.  This also makes
    // the change visible in normal Stage, ordinary export and the interactive player.
    // Only the host document's metadata changes; the referenced file stays untouched.
    crate::reference_symbols::refresh(&mut s.doc, s.path.as_deref());
    Ok(json!({"visible":visible,"layer":id.0}))
}

/// Reversible host-level motion blur override; preserving the referenced layer's
/// shutter, spline and sampling mode. This is distinct from a preview-only global mute.
fn scene_motion_blur(s: &mut Session, p: &Value) -> Result<Value> {
    let namespace = string(p, "namespace")?.to_owned();
    let scene = string(p, "scene")?.to_owned();
    let id = LayerId(p.get("layer").and_then(Value::as_u64)
        .ok_or_else(|| EngineError::Param("'layer' must be an id".into()))?);
    let enabled = p.get("enabled").and_then(Value::as_bool)
        .ok_or_else(|| EngineError::Param("'enabled' must be boolean".into()))?;
    if id.0 == 0 || s.doc.references.scene_source(&namespace).is_none() || scene.is_empty() {
        return Err(EngineError::Param("invalid scene reference or layer".into()));
    }
    let overrides = &mut s.doc.references.scene_motion_blur;
    if let Some(item) = overrides.iter_mut().find(|item| item.namespace == namespace && item.scene == scene && item.layer == id) {
        item.enabled = enabled;
    } else {
        overrides.push(anicraft_doc::references::SceneLayerMotionBlur { namespace, scene, layer: id, enabled });
    }
    crate::reference_symbols::refresh(&mut s.doc, s.path.as_deref());
    Ok(json!({"enabled":enabled,"layer":id.0}))
}

/// Switch one source FX, mute a layer's entire stack, or mute the scene's FX.
/// The host stores the instruction; source files and effect parameters are never edited.
fn scene_fx(s: &mut Session, p: &Value) -> Result<Value> {
    let namespace = string(p, "namespace")?.to_owned();
    let scene = string(p, "scene")?.to_owned();
    let layer = p.get("layer").filter(|v| !v.is_null()).map(|v| v.as_u64().filter(|id| *id > 0).map(LayerId).ok_or_else(|| EngineError::Param("'layer' must be a positive id".into()))).transpose()?;
    let instance = p.get("instance").filter(|v| !v.is_null()).map(|v| v.as_u64().filter(|id| *id > 0).ok_or_else(|| EngineError::Param("'instance' must be a positive id".into()))).transpose()?;
    let enabled = p.get("enabled").and_then(Value::as_bool).ok_or_else(|| EngineError::Param("'enabled' must be boolean".into()))?;
    if scene.is_empty() || s.doc.references.scene_source(&namespace).is_none() || (instance.is_some() && layer.is_none()) {
        return Err(EngineError::Param("invalid referenced FX target".into()));
    }
    let overrides = &mut s.doc.references.scene_fx;
    if let Some(found) = overrides.iter_mut().find(|entry| entry.namespace == namespace && entry.scene == scene && entry.layer == layer && entry.instance == instance) {
        found.enabled = enabled;
    } else {
        overrides.push(anicraft_doc::references::SceneFxOverride { namespace, scene, layer, instance, enabled });
    }
    s.doc.references.check().map_err(EngineError::Param)?;
    crate::reference_symbols::refresh(&mut s.doc, s.path.as_deref());
    Ok(json!({"layer":layer.map(|id| id.0),"instance":instance,"enabled":enabled}))
}

fn scene_blur(s: &mut Session, p: &Value) -> Result<Value> {
    let namespace = string(p, "namespace")?.to_owned();
    let scene = string(p, "scene")?.to_owned();
    let enabled = p.get("enabled").and_then(Value::as_bool).ok_or_else(|| EngineError::Param("'enabled' must be boolean".into()))?;
    if scene.is_empty() || s.doc.references.scene_source(&namespace).is_none() {
        return Err(EngineError::Param("invalid scene reference".into()));
    }
    let overrides = &mut s.doc.references.scene_blur;
    if let Some(found) = overrides.iter_mut().find(|entry| entry.namespace == namespace && entry.scene == scene) {
        found.enabled = enabled;
    } else {
        overrides.push(anicraft_doc::references::SceneBlurOverride { namespace, scene, enabled });
    }
    s.doc.references.check().map_err(EngineError::Param)?;
    crate::reference_symbols::refresh(&mut s.doc, s.path.as_deref());
    Ok(json!({"enabled":enabled}))
}

/// Creates a *linked* MovieClip proxy on the active local scene's keyframe. The scene's
/// source layers are resolved transiently whenever its reference is reloaded.
fn place_scene_movieclip(s: &mut Session, p: &Value) -> Result<Value> {
    let namespace = string(p, "namespace")?.to_owned();
    let scene = string(p, "scene")?.to_owned();
    let source = s.doc.references.scene_source(&namespace)
        .ok_or_else(|| EngineError::State(format!("scene reference '{namespace}' is missing")))?;
    if !source.enabled { return Err(EngineError::State("scene reference is disabled".into())); }
    if !source.scenes.iter().any(|name| name == &scene) {
        return Err(EngineError::State(format!("scene '{scene}' is not in the reference catalogue")));
    }
    if !s.editing.is_empty() { return Err(EngineError::State("exit symbol editing before placing a scene".into())); }
    let x = real(p, "x", 0.0)?;
    let y = real(p, "y", 0.0)?;
    if x.abs() > 1.0e6 || y.abs() > 1.0e6 { return Err(EngineError::Param("placement outside stage limits".into())); }
    // The reference identity keeps its original namespace and scene separately.
    // Instance names are document identifiers and cannot contain a colon.
    let base_name = format!("{namespace}_{scene}").replace(':', "_");
    let names: std::collections::HashSet<_> = s.editable_keyframe()?.elements.iter().map(|element| element.name.as_str().to_owned()).collect();
    let mut instance_name = base_name.clone();
    let mut serial = 2u32;
    while names.contains(&instance_name) {
        instance_name = format!("{base_name}_{serial}");
        serial += 1;
    }
    let handle = SymbolId(s.doc.alloc_id());
    let id = ElementId(s.doc.alloc_id());
    let instance = Element {
        id, name: instance_name, transform: Affine::translate(x as f32, y as f32),
        color: ColorEffect::default(),
        kind: ElementKind::Symbol { symbol: handle, loop_mode: LoopMode::Loop, first_frame: 0,
            blend: Default::default(), filters: Vec::new(), events: Vec::new() , playback: Default::default(), pivot: None },
    };
    s.editable_keyframe()?.elements.push(Arc::new(instance));
    s.doc.references.linked_symbols.push(LinkedSymbol {
        id: handle, namespace, symbol: scene.clone(), folder: String::new(),
        source_kind: ReferenceKind::Scenes, scene: Some(scene),
    });
    crate::reference_symbols::refresh(&mut s.doc, s.path.as_deref());
    s.select_only([id]);
    Ok(json!({"element":id.0,"handle":handle.0}))
}

fn list_sequence(s: &mut Session, _p: &Value) -> Result<Value> {
    serde_json::to_value(&s.doc.sequence).map_err(|e| EngineError::Format(e.to_string()))
}

fn rename_sequence(s: &mut Session, p: &Value) -> Result<Value> {
    let name = string(p, "name")?;
    if name.len() > 256 { return Err(EngineError::Param("sequence name is too long".into())); }
    s.doc.sequence.name = name.to_owned();
    Ok(json!({"name":name}))
}

fn add_clip(s: &mut Session, p: &Value) -> Result<Value> {
    if s.doc.sequence.clips.len() >= MAX_SEQUENCE_CLIPS { return Err(EngineError::State("sequence has too many clips".into())); }
    let source: SceneSource = serde_json::from_value(p.get("source").cloned().ok_or_else(|| EngineError::Param("'source' is required".into()))?)
        .map_err(|e| EngineError::Param(format!("invalid scene source: {e}")))?;
    let new_id = s.doc.alloc_id();
    let name = p.get("name").and_then(Value::as_str).unwrap_or("Clip").to_owned();
    let clip = SequenceClip {
        id: new_id, name, source, track: numeric(p, "track", 0)?, start: numeric(p, "start", 0)?,
        length: numeric(p, "length", 24)?, source_in: real(p, "source_in", 0.0)?,
        source_out: real(p, "source_out", f64::from(numeric(p, "length", 24)?))?,
        speed: real(p, "speed", 1.0)?, retime: Vec::new(), opacity: real(p, "opacity", 1.0)? as f32,
    };
    clip.check().map_err(EngineError::Param)?;
    s.doc.sequence.clips.push(clip);
    s.doc.sequence.check(&s.doc.references, s.doc.scenes.len()).map_err(EngineError::Param)?;
    Ok(json!({"id":new_id}))
}

fn update_clip(s: &mut Session, p: &Value) -> Result<Value> {
    let id = p.get("id").and_then(Value::as_u64).ok_or_else(|| EngineError::Param("'id' must be a clip id".into()))?;
    let at = s.doc.sequence.clips.iter().position(|c| c.id == id).ok_or_else(|| EngineError::State("sequence clip does not exist".into()))?;
    let mut value = serde_json::to_value(&s.doc.sequence.clips[at]).map_err(|e| EngineError::Format(e.to_string()))?;
    let map = p.as_object().ok_or_else(|| EngineError::Param("clip updates must be JSON objects".into()))?;
    for (key, v) in map {
        if key == "id" { continue; }
        if !matches!(key.as_str(), "name" | "source" | "track" | "start" | "length" | "source_in" | "source_out" | "speed" | "retime" | "opacity") {
            return Err(EngineError::Param(format!("unknown clip property '{key}'")));
        }
        value[key] = v.clone();
    }
    let updated: SequenceClip = serde_json::from_value(value).map_err(|e| EngineError::Param(format!("invalid clip update: {e}")))?;
    updated.check().map_err(EngineError::Param)?;
    s.doc.sequence.clips[at] = updated;
    s.doc.sequence.check(&s.doc.references, s.doc.scenes.len()).map_err(EngineError::Param)?;
    Ok(json!({"id":id}))
}

fn remove_clip(s: &mut Session, p: &Value) -> Result<Value> {
    let id = p.get("id").and_then(Value::as_u64).ok_or_else(|| EngineError::Param("'id' must be a clip id".into()))?;
    let before = s.doc.sequence.clips.len();
    s.doc.sequence.clips.retain(|clip| clip.id != id);
    if s.doc.sequence.clips.len() == before { return Err(EngineError::State("sequence clip does not exist".into())); }
    Ok(json!({"removed":id}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use anicraft_doc::Document;

    #[test]
    fn linked_scene_clip_has_safe_identifier_stage_bounds_and_editable_numeric_transform() {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let folder = std::env::temp_dir().join(format!("anicraft-linked-clip-bounds-{}-{}",
            std::process::id(), SEQUENCE.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&folder).unwrap();
        let mut source = Document::default();
        source.stage.width = 512;
        source.stage.height = 384;
        let scene = source.scenes[0].name.clone();
        crate::format::save(&source, &folder.join("source.anicraft")).unwrap();
        let mut session = Session::new(Document::default());
        session.path = Some(folder.join("host.anicraft"));
        session.execute("reference.add", &json!({"kind":"scenes","namespace":"shots", "path":"source.anicraft"})).unwrap();
        let first = session.execute("reference.scene_place", &json!({"namespace":"shots", "scene":scene, "x":24.0,"y":35.0})).unwrap();
        let first_id = ElementId(first["element"].as_u64().unwrap());
        let placed = session.selected_elements();
        assert_eq!(placed.len(), 1);
        assert!(!placed[0].1.name.contains(':'), "a reference namespace cannot leak into an instance identifier");
        assert_eq!(session.doc.references.linked_symbol(SymbolId(first["handle"].as_u64().unwrap())).unwrap().namespace, "shots");
        let bounds = session.selection_bounds();
        assert!((bounds.max.x - bounds.min.x - 512.0).abs() < 0.01);
        assert!((bounds.max.y - bounds.min.y - 384.0).abs() < 0.01);
        session.execute("element.set_transform", &json!({"x":100.0,"y":120.0,"rotation":30.0,"sx":1.5})).unwrap();
        let moved = session.selected_elements();
        let transform = moved[0].1.transform.decompose();
        assert!((transform.tx - 100.0).abs() < 0.01);
        assert!((transform.ty - 120.0).abs() < 0.01);
        assert!((transform.rotation.to_degrees() - 30.0).abs() < 0.01);
        assert!((transform.sx - 1.5).abs() < 0.01);
        let second = session.execute("reference.scene_place", &json!({"namespace":"shots", "scene":scene})).unwrap();
        let other = session.selected_elements();
        assert_ne!(other[0].1.name, moved[0].1.name, "multiple linked scene clips require distinct instance identifiers");
        assert!(!other[0].1.name.contains(':'));
        let host_path = folder.join("host.anicraft");
        crate::format::save(&session.doc, &host_path).unwrap();
        let reopened = crate::format::load(&host_path).unwrap();
        let first_saved = reopened.timeline(0).layers.iter().flat_map(|layer| layer.keyframes.iter())
            .flat_map(|key| key.elements.iter()).find(|element| element.id == first_id).unwrap();
        assert_eq!(first_saved.name, moved[0].1.name);
        assert!((first_saved.transform.decompose().tx - 100.0).abs() < 0.01);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn linked_scene_movieclip_picks_painted_geometry_and_transforms_full_stage() {
        use anicraft_geom::{Affine, Rect, Vec2};
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let folder = std::env::temp_dir().join(format!("anicraft-r205-linked-scene-pick-{}-{}",
            std::process::id(), SEQUENCE.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&folder).unwrap();
        let mut source = Session::new(Document::default());
        source.doc.stage.width = 512;
        source.doc.stage.height = 384;
        source.execute("draw.rect", &json!({"x":80.0,"y":60.0,"w":100.0,"h":90.0,
            "object":true,"stroke":null})).unwrap();
        source.execute("layer.new", &json!({"name":"Upper artwork"})).unwrap();
        source.execute("draw.rect", &json!({"x":310.0,"y":70.0,"w":90.0,"h":80.0,
            "object":true,"stroke":null})).unwrap();
        let scene = source.doc.scenes[0].name.clone();
        crate::format::save(&source.doc, &folder.join("source.anicraft")).unwrap();

        let mut host = Session::new(Document::default());
        host.path = Some(folder.join("host.anicraft"));
        host.execute("reference.add", &json!({"kind":"scenes","namespace":"shots",
            "path":"source.anicraft"})).unwrap();
        let clip = host.execute("reference.scene_place", &json!({"namespace":"shots",
            "scene":scene,"x":24.0,"y":35.0})).unwrap();
        let id = ElementId(clip["element"].as_u64().unwrap());
        let layer = host.layer;
        // Pick the shape inside the linked MovieClip, not only its rubberband.
        host.selection.clear();
        assert_eq!(host.hit_test(Vec2::new(130.0, 125.0), 1.0), Some((layer, id)));
        assert_eq!(host.hit_test(Vec2::new(364.0, 135.0), 1.0), Some((layer, id)),
            "geometry on the source's upper layer must pick the linked instance");
        assert_eq!(host.hit_test(Vec2::new(25.0, 36.0), 1.0), None,
            "the stage's unused area must not catch a geometric click");
        host.execute("element.pick", &json!({"x":130.0,"y":125.0})).unwrap();
        assert!(host.selection.contains(layer, id));
        let (xf, own) = host.transform_frame().unwrap();
        assert_eq!(own, Rect::new(0.0,0.0,512.0,384.0));
        assert_eq!(xf, Affine::translate(24.0,35.0));

        host.execute("element.translate", &json!({"dx":20.0,"dy":10.0})).unwrap();
        assert_eq!(host.hit_test(Vec2::new(150.0, 135.0), 1.0), Some((layer,id)));
        assert_eq!(host.hit_test(Vec2::new(384.0, 145.0), 1.0), Some((layer,id)),
            "an upper-layer hit must follow the full source-stage transform");
        let (xf, own) = host.transform_frame().unwrap();
        assert_eq!(own, Rect::new(0.0,0.0,512.0,384.0));
        assert_eq!(xf, Affine::translate(44.0,45.0));
        host.execute("element.set_transform", &json!({"rotation":30.0,"sx":1.5})).unwrap();
        let (xf, own) = host.transform_frame().unwrap();
        assert_eq!(own, Rect::new(0.0,0.0,512.0,384.0));
        assert!(xf.m.iter().zip(Affine::translate(44.0,45.0).m).any(|(a,b)| (a-b).abs()>1.0e-3));
        let full_bounds = own.transformed(&xf);
        let shown_bounds = host.selection_bounds();
        assert!((full_bounds.min - shown_bounds.min).length() < 0.01);
        assert!((full_bounds.max - shown_bounds.max).length() < 0.01);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn linked_symbol_round_trip_relink_and_missing_marker() {
        use anicraft_doc::{ElementKind, SymbolId, evaluate_scene};
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!("anicraft-refs-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).unwrap();
        let source_path = dir.join("assets.anicraft");
        let host_path = dir.join("host.anicraft");
        let source = anicraft_doc::sample::demo();
        crate::format::save(&source, &source_path).unwrap();

        let mut s = Session::new(Document::default());
        s.path = Some(host_path.clone());
        s.execute("reference.add", &json!({"kind":"symbols","namespace":"assets","path":"assets.anicraft"})).unwrap();
        let placed = s.execute("reference.symbol_place", &json!({"namespace":"assets","symbol":"Ball","x":180.0,"y":160.0})).unwrap();
        let element_id = placed["element"].as_u64().unwrap();
        let handle = SymbolId(placed["handle"].as_u64().unwrap());
        assert!(s.doc.symbol(handle).is_some(), "the linked source is available in memory");
        assert!(!evaluate_scene(&s.doc, 0, 0).items.is_empty(), "source shapes must draw on stage");
        assert!(s.doc.library.is_empty(), "referenced symbols must not enter the saved local Library");

        let wire = crate::format::to_json(&s.doc).unwrap();
        assert!(!wire.contains("resolved_symbols"), "loaded asset snapshots must not be serialized");
        let decoded = crate::format::from_json(&wire).unwrap();
        assert_eq!(decoded.references.linked_symbol(handle).unwrap().symbol, "Ball");
        assert!(decoded.symbol(handle).is_none(), "a freshly deserialized doc resolves only when opened with its path");
        let mut reopened = Session::new(Document::default());
        reopened.replace_document(decoded, Some(host_path.clone()));
        assert!(reopened.doc.symbol(handle).is_some());

        reopened.execute("reference.update", &json!({"kind":"symbols","namespace":"assets","new_namespace":"characters","path":"assets.anicraft"})).unwrap();
        assert!(reopened.doc.symbol(handle).is_some(), "namespace rename preserves instances");
        let binding = reopened.doc.references.linked_symbol(handle).unwrap();
        assert_eq!(binding.namespace, "characters");
        let frame = reopened.doc.timeline(0).layers[0].keyframes[0].elements[0].clone();
        assert_eq!(frame.id.0, element_id);
        assert!(matches!(&frame.kind, ElementKind::Symbol { symbol, .. } if *symbol == handle));

        reopened.mark_saved();
        std::fs::remove_file(source_path).unwrap();
        reopened.execute("reference.refresh", &json!({})).unwrap();
        assert!(reopened.doc.symbol(handle).is_none(), "missing file must not leave stale art");
        assert_eq!(evaluate_scene(&reopened.doc, 0, 0).items.len(), 1, "the empty red square is a pickable DisplayItem");
        assert!(reopened.is_dirty(), "refreshing source metadata must require saving the host document");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn reload_persists_source_folders_and_requires_save() {
        use anicraft_doc::{FolderId, LibraryFolder, LibraryItem, LibraryTree};
        use std::collections::BTreeMap;
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!("anicraft-catalog-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).unwrap();
        let source_path = dir.join("symbols.anicraft");
        let mut source = anicraft_doc::sample::demo();
        let sym = source.library[0].id;
        source.library_tree = Arc::new(LibraryTree {
            folders: vec![LibraryFolder { id: FolderId(9000), name: "Characters".to_owned(), parent: None }],
            placed: BTreeMap::from([(LibraryItem::Symbol(sym), FolderId(9000))]),
        });
        crate::format::save(&source, &source_path).unwrap();
        let mut session = Session::new(Document::default());
        session.path = Some(dir.join("host.anicraft"));
        session.execute("reference.add", &json!({"kind":"symbols","namespace":"actors","path":"symbols.anicraft"})).unwrap();
        let item = &session.doc.references.symbol_libraries[0];
        assert!(item.folders.iter().any(|f| f == "Characters"));
        assert!(item.symbol_entries.iter().any(|e| e.name == "Ball" && e.folder == "Characters"));
        session.mark_saved();
        assert!(!session.is_dirty());
        session.execute("reference.reload", &json!({"kind":"symbols","namespace":"actors"})).unwrap();
        assert!(session.is_dirty(), "a manual source reload changes saved reference metadata");
        let serialized = crate::format::to_json(&session.doc).unwrap();
        let decoded = crate::format::from_json(&serialized).unwrap();
        assert_eq!(decoded.references.symbol_libraries[0].folders, vec!["Characters"]);
        // Catalog entries are sorted by folder, then name; root symbols come first.
        // Verify placement by symbol identity rather than position in the sorted list.
        let entries = &decoded.references.symbol_libraries[0].symbol_entries;
        assert_eq!(entries.len(), 2);
        assert_eq!(entries.iter().find(|e| e.name == "Ball").unwrap().folder, "Characters");
        assert_eq!(entries.iter().find(|e| e.name == "Star").unwrap().folder, "");
        assert_eq!(entries[0].name, "Star", "root entries precede nested entries");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn scene_reference_exposes_its_symbol_library() {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!("anicraft-scenes-ref-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).unwrap();
        let source = anicraft_doc::sample::demo();
        crate::format::save(&source, &dir.join("scenes.anicraft")).unwrap();
        let mut s = Session::new(Document::default());
        s.path = Some(dir.join("host.anicraft"));
        s.execute("reference.add", &json!({"kind":"scenes","namespace":"shots","path":"scenes.anicraft"})).unwrap();
        assert!(!s.doc.references.scenes[0].symbols.is_empty());
        assert!(!s.doc.references.scenes[0].scenes.is_empty());
        let placed = s.execute("reference.symbol_place", &json!({"kind":"scenes","namespace":"shots","symbol":"Ball"})).unwrap();
        let handle = SymbolId(placed["handle"].as_u64().unwrap());
        assert!(s.doc.symbol(handle).is_some());
        assert_eq!(s.doc.references.linked_symbol(handle).unwrap().source_kind, ReferenceKind::Scenes);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn missing_symbol_can_be_replaced_with_local_library_symbol_without_moving() {
        use anicraft_doc::{ElementKind, SymbolId};
        let mut s = Session::new(Document::default());
        s.doc.library.push(Arc::new(anicraft_doc::sample::demo().library[0].as_ref().clone()));
        s.execute("reference.add", &json!({"kind":"symbols","namespace":"broken","path":"missing.anicraft"})).unwrap();
        let placed = s.execute("reference.symbol_place", &json!({"namespace":"broken","symbol":"Gone","x":140.0,"y":75.0})).unwrap();
        let id = placed["element"].as_u64().unwrap();
        let layer = s.layer.0;
        let original = s.doc.timeline(0).layers[0].keyframes[0].elements[0].clone();
        let local = s.doc.library[0].id.0;
        s.execute("reference.symbol_replace", &json!({"layer":layer,"id":id,"symbol_id":local})).unwrap();
        let after = &s.doc.timeline(0).layers[0].keyframes[0].elements[0];
        assert_eq!(after.id, original.id);
        assert_eq!(after.transform, original.transform);
        assert!(matches!(&after.kind, ElementKind::Symbol { symbol, .. } if *symbol == SymbolId(1)));
    }

    #[test]
    fn author_two_namespaces_and_overlapping_clips_with_undo() {
        let mut s = Session::new(Document::default());
        s.execute("reference.add", &json!({"kind":"symbols","namespace":"hero","path":"hero.anicraft"})).unwrap();
        s.execute("reference.add", &json!({"kind":"scenes","namespace":"hero","path":"shots.anicraft"})).unwrap();
        s.execute("sequence.clip_add", &json!({"name":"A","source":{"kind":"local","scene":0},"start":0,"length":48})).unwrap();
        s.execute("sequence.clip_add", &json!({"name":"B","source":{"kind":"referenced","namespace":"hero","scene":"Intro"},"start":24,"track":1,"length":48})).unwrap();
        assert_eq!(s.doc.sequence.active_clips(32).len(), 2);
        assert!(s.execute("reference.remove", &json!({"kind":"scenes","namespace":"hero"})).is_ok());
        assert!(s.execute("reference.remove", &json!({"kind":"symbols","namespace":"hero"})).is_ok());
        let back = crate::format::from_json(&crate::format::to_json(&s.doc).unwrap()).unwrap();
        assert_eq!(s.doc, back);
    }
}

#[cfg(test)]
mod enabled_reference_tests {
    use super::*;

    #[test]
    fn disabled_source_retains_namespace_catalog_and_instance_bindings() {
        let mut session = Session::new(anicraft_doc::Document::default());
        session.execute("reference.add", &json!({
            "kind": "symbols", "namespace": "characters", "path": "absent.anicraft"
        })).unwrap();
        let source = session.doc.references.symbol_libraries.first_mut().unwrap();
        source.symbols.push("Hero".into());
        session.doc.references.linked_symbols.push(LinkedSymbol {
            id: SymbolId(923), namespace: "characters".into(), symbol: "Hero".into(),
            folder: String::new(), source_kind: ReferenceKind::Symbols, scene: None,
        });
        session.execute("reference.set_enabled", &json!({
            "kind": "symbols", "namespace": "characters", "enabled": false
        })).unwrap();
        assert!(!session.doc.references.symbol_libraries[0].enabled);
        assert_eq!(session.doc.references.symbol_libraries[0].symbols, vec!["Hero".to_string()]);
        assert_eq!(session.doc.references.linked_symbols[0].id, SymbolId(923));
        let saved = crate::format::to_json(&session.doc).unwrap();
        let loaded = crate::format::from_json(&saved).unwrap();
        assert!(!loaded.references.symbol_libraries[0].enabled);
        assert_eq!(loaded.references.linked_symbols[0].id, SymbolId(923));
        session.execute("reference.set_enabled", &json!({
            "kind": "symbols", "namespace": "characters", "enabled": true
        })).unwrap();
        assert!(session.doc.references.symbol_libraries[0].enabled);
        assert_eq!(session.doc.references.symbol_libraries[0].symbols, vec!["Hero".to_string()]);
        assert_eq!(session.doc.references.linked_symbols[0].id, SymbolId(923));
    }
}

#[cfg(test)]
mod linked_scene_movieclip_tests {
    use super::*;

    #[test]
    fn referenced_scene_becomes_transient_movieclip_and_roundtrips() {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!("anicraft-linked-scene-{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).unwrap();
        let source = anicraft_doc::sample::demo();
        let name = source.scenes[0].name.clone();
        crate::format::save(&source, &dir.join("source.anicraft")).unwrap();
        let mut host = Session::new(anicraft_doc::Document::default());
        host.path = Some(dir.join("host.anicraft"));
        host.execute("reference.add", &json!({"kind":"scenes","namespace":"shots","path":"source.anicraft"})).unwrap();
        let result = host.execute("reference.scene_place", &json!({"namespace":"shots","scene":name})).unwrap();
        let id = SymbolId(result["handle"].as_u64().unwrap());
        assert!(host.doc.symbol(id).is_some_and(|symbol| symbol.kind == anicraft_doc::SymbolKind::MovieClip));
        assert_eq!(host.doc.references.linked_symbol(id).unwrap().scene.as_deref(), Some(name.as_str()));
        let json = crate::format::to_json(&host.doc).unwrap();
        let loaded = crate::format::from_json(&json).unwrap();
        assert_eq!(loaded.references.linked_symbol(id).unwrap().scene.as_deref(), Some(name.as_str()));
        std::fs::remove_file(dir.join("source.anicraft")).unwrap();
        let _ = crate::reference_symbols::refresh(&mut host.doc, host.path.as_deref());
        assert_eq!(host.doc.references.linked_symbol(id).unwrap().scene.as_deref(), Some(name.as_str()));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn visibility_change_updates_placed_movieclip_undo_and_reopen() {
        let dir = std::env::temp_dir().join(format!("anicraft-scene-visibility-command-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let source_path = dir.join("source.anicraft");
        let host_path = dir.join("host.anicraft");
        let source = anicraft_doc::sample::demo();
        let scene_name = source.scenes[0].name.clone();
        let layer = source.timeline(0).layers[0].id;
        crate::format::save(&source, &source_path).unwrap();
        let mut host = Session::new(anicraft_doc::Document::default());
        host.path = Some(host_path.clone());
        host.execute("reference.add", &json!({
            "kind":"scenes", "namespace":"shots", "path":"source.anicraft"
        })).unwrap();
        let placed = host.execute("reference.scene_place", &json!({"namespace":"shots","scene":scene_name})).unwrap();
        let proxy = SymbolId(placed["handle"].as_u64().unwrap());
        assert!(host.doc.symbol(proxy).unwrap().timeline.layers[0].visible);
        host.execute("reference.scene_visibility", &json!({
            "namespace":"shots", "scene":scene_name, "layer":layer.0, "visible":false
        })).unwrap();
        assert!(!host.doc.symbol(proxy).unwrap().timeline.layers[0].visible,
            "the host's linked MovieClip must update immediately");
        host.undo().unwrap();
        assert!(host.doc.symbol(proxy).unwrap().timeline.layers[0].visible,
            "undo restores the old MovieClip view");
        host.redo().unwrap();
        assert!(!host.doc.symbol(proxy).unwrap().timeline.layers[0].visible,
            "redo reapplies the layer override");
        crate::format::save(&host.doc, &host_path).unwrap();
        let reopened = crate::format::load(&host_path).unwrap();
        assert!(!reopened.symbol(proxy).unwrap().timeline.layers[0].visible,
            "an exported or reopened document must resolve the same artwork");
        let untouched = crate::format::load_unresolved(&source_path).unwrap();
        assert!(untouched.timeline(0).layers[0].visible, "the source document is read only");
        std::fs::remove_file(&source_path).unwrap();
        std::fs::remove_file(&host_path).unwrap();
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn scene_layer_visibility_override_is_persistent_and_source_independent() {
        let mut host = Session::new(anicraft_doc::Document::default());
        host.execute("reference.add", &json!({"kind":"scenes","namespace":"shots","path":"missing.anicraft"})).unwrap();
        host.execute("reference.scene_visibility", &json!({"namespace":"shots","scene":"Take","layer":42,"visible":false})).unwrap();
        let saved = crate::format::to_json(&host.doc).unwrap();
        let loaded = crate::format::from_json(&saved).unwrap();
        assert_eq!(loaded.references.scene_visibility.len(), 1);
        assert!(!loaded.references.scene_visibility[0].visible);
        assert_eq!(loaded.references.scene_visibility[0].layer.0, 42);
    }
}
