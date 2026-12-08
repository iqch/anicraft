//! Transient symbol library resolver. Linked art is NEVER copied into the saved host document.
//! A broken file/symbol leaves its stable proxy ID in the document, so the stage can draw an
//! obvious missing-reference marker and the user can relink the same instance later.

use crate::format;
use anicraft_doc::{Bitmap, BitmapId, Document, ElementKind, Paint, Symbol, SymbolId, SymbolKind, Timeline};
use anicraft_doc::references::ReferenceKind;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const TRANSIENT_START: u64 = 1 << 62;

/// Resolves relative paths against the directory containing the *host document*, never CWD.
/// Absolute paths are accepted unchanged. An unsaved host needs absolute reference paths.
pub fn resolve_path(host: Option<&Path>, source: &str) -> Result<PathBuf, String> {
    let source = Path::new(source);
    if source.is_absolute() { return Ok(source.to_path_buf()); }
    let base = host.and_then(Path::parent).ok_or_else(||
        "Save the AniCraft document to resolve relative reference paths".to_string())?;
    Ok(base.join(source))
}

fn remap_timeline(timeline: &mut Timeline, symbols: &BTreeMap<SymbolId, SymbolId>, bitmaps: &BTreeMap<BitmapId, BitmapId>, depth: usize) {
    if depth > anicraft_doc::MAX_GROUP_DEPTH { return; }
    for layer in &mut timeline.layers {
        for frame in &mut Arc::make_mut(layer).keyframes {
            for element in &mut Arc::make_mut(frame).elements {
                match &mut Arc::make_mut(element).kind {
                    ElementKind::Symbol { symbol, .. } => {
                        // An unresolved external dependency never accidentally resolves to a
                        // symbol with the same ID in the host document.
                        *symbol = symbols.get(symbol).copied().unwrap_or(SymbolId(0));
                    }
                    ElementKind::Shape(shape) => {
                        if let Some(Paint::Bitmap { bitmap, .. }) = &mut shape.fill {
                            *bitmap = bitmaps.get(bitmap).copied().unwrap_or(BitmapId(0));
                        }
                    }
                    ElementKind::Group { members } => remap_timeline(members, symbols, bitmaps, depth + 1),
                    ElementKind::Text(_) | ElementKind::Camera => {},
                }
            }
        }
    }
}

fn new_virtual_id(next: &mut u64) -> Option<u64> {
    let id = *next;
    *next = next.checked_add(1)?;
    Some(id)
}

/// Load/refresh linked libraries and the symbols they use transitively (one file per namespace).
/// The source's own linked libraries are NOT followed: this prevents recursive/cyclic loading.
/// A failed library load is reported but never deletes the host's placed instances.
pub fn refresh(doc: &mut Document, host: Option<&Path>) -> Vec<String> {
    doc.resolved_symbols.clear();
    doc.resolved_bitmaps.clear();
    let bindings = doc.references.linked_symbols.clone();
    // External scenes make their symbol libraries available under the scene namespace.
    // A matching namespace in the Symbols scope remains a separate source.
    let libraries: Vec<_> = doc.references.symbol_libraries.iter().map(|r| (ReferenceKind::Symbols, r.clone()))
        .chain(doc.references.scenes.iter().map(|r| (ReferenceKind::Scenes, r.clone()))).collect();
    let mut warnings = Vec::new();
    let mut next_virtual = TRANSIENT_START;
    let host_canonical = host.and_then(|p| p.canonicalize().ok());
    for (kind, link) in &libraries {
        if !link.enabled { continue; }
        let uses: Vec<_> = bindings.iter().filter(|b| b.namespace == link.namespace && b.source_kind == *kind).collect();
        if uses.is_empty() { continue; }
        let path = match resolve_path(host, &link.path) {
            Ok(p) => p,
            Err(e) => { warnings.push(format!("{}: {}", link.namespace, e)); continue; }
        };
        if host_canonical.as_ref().is_some_and(|own| path.canonicalize().ok().as_ref() == Some(own)) {
            warnings.push(format!("{}: self-references are not supported", link.namespace));
            continue;
        }
        let source = match format::load_unresolved(&path) {
            Ok(source) => source,
            Err(e) => { warnings.push(format!("{}: {}", link.namespace, e)); continue; }
        };
        let mut symbol_ids = BTreeMap::new();
        let mut bitmap_ids = BTreeMap::new();
        for symbol in &source.library {
            if let Some(new_id) = new_virtual_id(&mut next_virtual) {
                symbol_ids.insert(symbol.id, SymbolId(new_id));
            }
        }
        for bitmap in &source.bitmaps {
            if let Some(new_id) = new_virtual_id(&mut next_virtual) {
                bitmap_ids.insert(bitmap.id, BitmapId(new_id));
            }
        }
        for bitmap in &source.bitmaps {
            if let Some(&id) = bitmap_ids.get(&bitmap.id) {
                let mut copy: Bitmap = (**bitmap).clone();
                copy.id = id;
                doc.resolved_bitmaps.push(Arc::new(copy));
            }
        }
        for symbol in &source.library {
            if let Some(&id) = symbol_ids.get(&symbol.id) {
                let mut copy: Symbol = (**symbol).clone();
                copy.id = id;
                remap_timeline(&mut copy.timeline, &symbol_ids, &bitmap_ids, 0);
                doc.resolved_symbols.push(Arc::new(copy));
            }
        }
        for use_ref in uses {
            if let Some(scene_name) = &use_ref.scene {
                let Some(scene) = source.scenes.iter().find(|item| &item.name == scene_name) else {
                    warnings.push(format!("{}:{}: referenced scene not found", link.namespace, scene_name));
                    continue;
                };
                let mut timeline = scene.timeline.clone();
                // One host-level visibility override must affect every use of this scene,
                // including linked MovieClips in normal Stage and movie exports.
                anicraft_doc::references::apply_scene_visibility(
                    &mut timeline, &doc.references.scene_visibility, &link.namespace, scene_name,
                );
                anicraft_doc::references::apply_scene_motion_blur(
                    &mut timeline, &doc.references.scene_motion_blur, &link.namespace, scene_name,
                );
                remap_timeline(&mut timeline, &symbol_ids, &bitmap_ids, 0);
                // References never enter doc.library; this root has a stable proxy id.
                doc.resolved_symbols.push(Arc::new(Symbol { usd: None,
                    id: use_ref.id, name: format!("{}:{}", link.namespace, scene.name),
                    kind: SymbolKind::MovieClip, linkage: None, scale_grid: None,
                    scale_grid_kept: None, timeline,
                }));
                continue;
            }
            let Some(symbol) = source.library.iter().find(|s| {
                if s.name != use_ref.symbol { return false; }
                let folder = source.parent_of(anicraft_doc::LibraryEntry::Item(anicraft_doc::LibraryItem::Symbol(s.id)))
                    .map(|id| source.entry_path(anicraft_doc::LibraryEntry::Folder(id))).unwrap_or_default();
                folder == use_ref.folder
            }) else {
                warnings.push(format!("{}::{}: symbol not found in {}", link.namespace, use_ref.symbol, link.path));
                continue;
            };
            let mut root: Symbol = (**symbol).clone();
            root.id = use_ref.id;
            root.name = format!("{}::{}", link.namespace, root.name);
            remap_timeline(&mut root.timeline, &symbol_ids, &bitmap_ids, 0);
            doc.resolved_symbols.push(Arc::new(root));
        }
    }
    for binding in &bindings {
        if !libraries.iter().any(|(kind, r)| *kind == binding.source_kind && r.namespace == binding.namespace) {
            warnings.push(format!("{}::{}: reference namespace is missing", binding.namespace, binding.symbol));
        }
    }
    warnings
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paths_are_based_on_host_file() {
        let p = resolve_path(Some(Path::new("/root/jobs/scene.anicraft")), "../lib/characters.anicraft").unwrap();
        assert_eq!(p, PathBuf::from("/root/jobs/../lib/characters.anicraft"));
        assert!(resolve_path(None, "characters.anicraft").is_err());
    }
}

#[cfg(test)]
mod referenced_scene_visibility_tests {
    use super::*;
    use anicraft_doc::references::{FileReference, LinkedSymbol, ReferenceKind, SceneLayerVisibility};

    #[test]
    fn linked_movieclip_uses_host_visibility_and_preserves_source_file() {
        let folder = std::env::temp_dir().join(format!("anicraft-ref-visibility-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let foreign_path = folder.join("shot.anicraft");
        let host_path = folder.join("host.anicraft");
        let foreign = anicraft_doc::sample::demo();
        let target_layer = foreign.timeline(0).layers[0].id;
        let scene_name = foreign.scenes[0].name.clone();
        crate::format::save(&foreign, &foreign_path).unwrap();
        let mut host = Document::default();
        host.references.scenes.push(FileReference {
            namespace: "shots".into(), path: "shot.anicraft".into(), enabled: true,
            symbols: Vec::new(), scenes: vec![scene_name.clone()], folders: Vec::new(),
            symbol_entries: Vec::new(), refresh_revision: 0,
        });
        let proxy = SymbolId(400001);
        host.references.linked_symbols.push(LinkedSymbol {
            id: proxy, namespace: "shots".into(), symbol: scene_name.clone(),
            folder: String::new(), source_kind: ReferenceKind::Scenes, scene: Some(scene_name.clone()),
        });
        let warnings = refresh(&mut host, Some(&host_path));
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(host.symbol(proxy).unwrap().timeline.layers[0].visible);
        host.references.scene_visibility.push(SceneLayerVisibility {
            namespace: "shots".into(), scene: scene_name, layer: target_layer, visible: false,
        });
        let warnings = refresh(&mut host, Some(&host_path));
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(!host.symbol(proxy).unwrap().timeline.layers[0].visible);
        assert!(crate::format::load_unresolved(&foreign_path).unwrap().timeline(0).layers[0].visible);
        std::fs::remove_file(&foreign_path).unwrap();
        let _ = std::fs::remove_dir(&folder);
    }
}
