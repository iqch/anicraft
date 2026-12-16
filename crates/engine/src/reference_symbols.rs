//! Transient symbol library resolver. Linked art is NEVER copied into the saved host document.
//! A broken file/symbol leaves its stable proxy ID in the document, so the stage can draw an
//! obvious missing-reference marker and the user can relink the same instance later.

use crate::format;
use anicraft_doc::{Bitmap, BitmapId, Document, ElementKind, LayerId, NativeOwner, Paint, SceneSource, Symbol, SymbolId, SymbolKind, Timeline};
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

fn remap_native_ids(timeline: &mut Timeline, ids: &BTreeMap<u64, u64>, depth: usize) {
    if depth > anicraft_doc::MAX_GROUP_DEPTH { return; }
    for layer in &mut timeline.layers {
        for key in &mut Arc::make_mut(layer).keyframes {
            let key = Arc::make_mut(key);
            for id in &mut key.native_ids {
                *id = ids.get(id).copied().unwrap_or(*id);
            }
            for element in &mut key.elements {
                if let ElementKind::Group { members } = &mut Arc::make_mut(element).kind {
                    remap_native_ids(members, ids, depth + 1);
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
    doc.resolved_scene_sources.clear();
    doc.resolved_native_objects.clear();
    for scene in &mut doc.scenes { Arc::make_mut(scene).inherited_source = None; }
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
        let extensions: Vec<_> = doc.scenes.iter().enumerate().filter(|(_, scene)| {
            matches!(&scene.extension, Some(ext) if matches!(&ext.source,
                SceneSource::Referenced { namespace, .. } if namespace == &link.namespace))
        }).map(|(index, _)| index).collect();
        let extensions = if *kind == ReferenceKind::Scenes { extensions } else { Vec::new() };
        if uses.is_empty() && extensions.is_empty() { continue; }
        let path = match resolve_path(host, &link.path) {
            Ok(p) => p,
            Err(e) => { warnings.push(format!("{}: {}", link.namespace, e)); continue; }
        };
        if host_canonical.as_ref().is_some_and(|own| path.canonicalize().ok().as_ref() == Some(own)) {
            warnings.push(format!("{}: self-references are not supported", link.namespace));
            continue;
        }
        let mut source = match format::load_unresolved(&path) {
            Ok(source) => source,
            Err(e) => { warnings.push(format!("{}: {}", link.namespace, e)); continue; }
        };
        // Resolve local scene inheritance in the foreign document before copying
        // its layers. The authored timeline contains overlays only.
        source.rebuild_scene_extensions();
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
        // USD/Hydra owns its render inside the symbol, not in Document.bitmaps.
        // Preserve that private image when a reference is remapped: otherwise the
        // child's bitmap fill is mapped to ID 0 and the preview vanishes.
        for symbol in &source.library {
            if let Some(image) = symbol.usd.as_ref().and_then(|usd| usd.embedded_image.as_ref()) {
                if !bitmap_ids.contains_key(&image.id) {
                    if let Some(new_id) = new_virtual_id(&mut next_virtual) {
                        bitmap_ids.insert(image.id, BitmapId(new_id));
                    }
                }
            }
        }
        // Native curves owned by external symbol definitions have their own
        // document-level storage; remap both their owners and every native_id
        // in the foreign symbol keyframes, otherwise symbol artwork vanishes.
        let native_symbol_ids: BTreeMap<u64, u64> = source.native_objects.iter()
            .filter(|obj| matches!(obj.owner, NativeOwner::Symbol(_)))
            .filter_map(|obj| new_virtual_id(&mut next_virtual).map(|id| (obj.id, id))).collect();
        for obj in source.native_objects.iter().filter(|obj| matches!(obj.owner, NativeOwner::Symbol(_))) {
            if let Some(&id) = native_symbol_ids.get(&obj.id) {
                let mut copy = obj.clone();
                copy.id = id;
                if let NativeOwner::Symbol(owner) = obj.owner {
                    copy.owner = NativeOwner::Symbol(symbol_ids.get(&owner).copied().unwrap_or(owner));
                }
                doc.resolved_native_objects.push(copy);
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
                if let Some(image) = copy.usd.as_mut().and_then(|usd| usd.embedded_image.as_mut()) {
                    image.id = bitmap_ids.get(&image.id).copied().unwrap_or(BitmapId(0));
                }
                remap_native_ids(&mut copy.timeline, &native_symbol_ids, 0);
                doc.resolved_symbols.push(Arc::new(copy));
            }
        }
        // A Scene Extension is not a MovieClip: imported layers remain separately
        // composited (including their own FX), and host overlays may sit between
        // inherited layers. Foreign IDs are put in a deterministic virtual space.
        for &target_index in &extensions {
            let Some(ext) = doc.scenes[target_index].extension.as_ref() else { continue };
            let SceneSource::Referenced { scene: name, .. } = &ext.source else { continue };
            let Some(foreign) = source.scenes.iter().find(|candidate| &candidate.name == name) else {
                warnings.push(format!("{}:{}: extended source scene not found", link.namespace, name));
                continue;
            };
            let virtual_id = |id: u64| -> u64 {
                use std::hash::{Hash, Hasher};
                let mut hash = std::collections::hash_map::DefaultHasher::new();
                (link.namespace.as_str(), name.as_str()).hash(&mut hash);
                (1u64 << 63) | ((hash.finish() & 0xffff) << 46) | (id & ((1u64 << 46) - 1))
            };
            let layer_ids: BTreeMap<LayerId, LayerId> = foreign.resolved_timeline.as_ref().unwrap_or(&foreign.timeline).layers.iter()
                .map(|layer| (layer.id, LayerId(virtual_id(layer.id.0)))).collect();
            let native_ids: BTreeMap<u64, u64> = source.native_objects.iter()
                .filter(|obj| matches!(obj.owner, NativeOwner::Layer(id) if layer_ids.contains_key(&id)))
                .map(|obj| (obj.id, virtual_id(obj.id))).collect();
            let mut base = foreign.resolved_timeline.as_ref().unwrap_or(&foreign.timeline).clone();
            remap_timeline(&mut base, &symbol_ids, &bitmap_ids, 0);
            for layer in &mut base.layers {
                let item = Arc::make_mut(layer);
                item.id = layer_ids.get(&item.id).copied().unwrap_or(item.id);
                item.parent = item.parent.and_then(|id| layer_ids.get(&id).copied());
                item.rig_parent = item.rig_parent.and_then(|id| layer_ids.get(&id).copied());
                for key in &mut item.keyframes {
                    for id in &mut Arc::make_mut(key).native_ids {
                        *id = native_ids.get(id).copied().unwrap_or(*id);
                    }
                }
            }
            for object in source.native_objects.iter().filter(|obj| match obj.owner {
                NativeOwner::Layer(id) => layer_ids.contains_key(&id),
                NativeOwner::Symbol(_) => false, // already imported once for the shared symbol library
            }) {
                let mut copy = object.clone();
                copy.id = native_ids.get(&object.id).copied().unwrap_or_else(|| virtual_id(object.id));
                copy.owner = match object.owner {
                    NativeOwner::Layer(id) => NativeOwner::Layer(layer_ids.get(&id).copied().unwrap_or(id)),
                    NativeOwner::Symbol(id) => NativeOwner::Symbol(symbol_ids.get(&id).copied().unwrap_or(id)),
                };
                if !doc.resolved_native_objects.iter().any(|existing| existing.id == copy.id) {
                    doc.resolved_native_objects.push(copy);
                }
            }
            Arc::make_mut(&mut doc.scenes[target_index]).inherited_source = Some(base);
        }
        for use_ref in uses.iter().copied() {
            if let Some(scene_name) = &use_ref.scene {
                let Some(scene) = source.scenes.iter().find(|item| &item.name == scene_name) else {
                    warnings.push(format!("{}:{}: referenced scene not found", link.namespace, scene_name));
                    continue;
                };
                // Preserve the entire foreign document for nested scene rendering.
                // Copying only its Timeline drops native NURBS (which are owned by
                // Document.native_objects) and also bypasses per-layer ComposeCraft FX.
                let mut source_document = source.clone();
                let source_scene_index = source_document.scenes.iter().position(|candidate| candidate.name == *scene_name).unwrap_or(0);
                if let Some(target) = source_document.scenes.get_mut(source_scene_index) {
                    anicraft_doc::references::apply_scene_overrides(
                        &mut Arc::make_mut(target).timeline, &doc.references, &link.namespace, scene_name,
                    );
                }
                let mut usd_symbols: Vec<_> = source.library.iter().filter(|symbol| symbol.usd.is_some())
                    .filter_map(|symbol| symbol_ids.get(&symbol.id).map(|virtual_id| (symbol.id, *virtual_id))).collect();
                // The same foreign USD can also be placed as a linked Library
                // symbol using its stable proxy ID. Camera edits on that proxy
                // must reach scene MovieClips importing the same definition.
                for linked in &uses {
                    if linked.scene.is_some() { continue; }
                    let foreign = source.library.iter().find(|symbol| {
                        if symbol.usd.is_none() || symbol.name != linked.symbol { return false; }
                        let folder = source.parent_of(anicraft_doc::LibraryEntry::Item(anicraft_doc::library::LibraryItem::Symbol(symbol.id)))
                            .map(|id| source.entry_path(anicraft_doc::LibraryEntry::Folder(id))).unwrap_or_default();
                        folder == linked.folder
                    });
                    if let Some(symbol) = foreign { usd_symbols.push((symbol.id, linked.id)); }
                }
                doc.resolved_scene_sources.push(anicraft_doc::ResolvedSceneSource {
                    symbol: use_ref.id, document: Arc::new(source_document), scene: source_scene_index, usd_symbols,
                });
                let mut timeline = scene.resolved_timeline.as_ref().unwrap_or(&scene.timeline).clone();
                // One host-level visibility override must affect every use of this scene,
                // including linked MovieClips in normal Stage and movie exports.
                anicraft_doc::references::apply_scene_overrides(&mut timeline, &doc.references, &link.namespace, scene_name);
                remap_timeline(&mut timeline, &symbol_ids, &bitmap_ids, 0);
                // References never enter doc.library; this root has a stable proxy id.
                doc.resolved_symbols.push(Arc::new(Symbol { description: scene.description.clone(), usd: None,
                    id: use_ref.id, name: format!("{}_{}", link.namespace, scene.name).replace(':', "_"),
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
            if let Some(image) = root.usd.as_mut().and_then(|usd| usd.embedded_image.as_mut()) {
                image.id = bitmap_ids.get(&image.id).copied().unwrap_or(BitmapId(0));
            }
            remap_native_ids(&mut root.timeline, &native_symbol_ids, 0);
            doc.resolved_symbols.push(Arc::new(root));
        }
    }
    // Apply host-local Hydra camera overrides after the referenced symbol IDs are
    // remapped. Never write these controls back into the referenced source file.
    for scene in &doc.scenes {
        if let Some(extension) = &scene.extension {
            for view in &extension.usd_views {
                if let Some(symbol) = doc.resolved_symbols.iter_mut().find(|entry| entry.id == view.symbol) {
                    if let Some(hydra) = Arc::make_mut(symbol).usd.as_mut() {
                        hydra.spec = view.spec.clone();
                        hydra.view_keys = view.view_keys.clone();
                        hydra.cached_signature = None;
                    }
                }
            }
        }
    }
    doc.rebuild_scene_extensions();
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
    #[test]
    fn referenced_layer_visibility_and_fx_are_independent_of_source() {
        let folder = std::env::temp_dir().join(format!("anicraft-r175-ref-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let source_file = folder.join("shot.anicraft");
        let host_path = folder.join("host.anicraft");
        let mut source = anicraft_doc::sample::demo();
        let id = source.timeline(0).layers[0].id;
        let scene = source.scenes[0].name.clone();
        source.timeline_mut(0).layer_mut(id).unwrap().fx_stack.push(anicraft_doc::LayerFx {
            instance_id: 41, package: "anicraft.builtin.tint".into(), enabled: true, parameters: Default::default(),
        });
        crate::format::save(&source, &source_file).unwrap();
        let mut host = Document::default();
        host.references.scenes.push(FileReference { namespace: "shots".into(), path: "shot.anicraft".into(), enabled: true,
            symbols: Vec::new(), scenes: vec![scene.clone()], folders: Vec::new(), symbol_entries: Vec::new(), refresh_revision: 0 });
        let proxy = SymbolId(744001);
        host.references.linked_symbols.push(LinkedSymbol { id: proxy, namespace: "shots".into(), symbol: scene.clone(),
            folder: String::new(), source_kind: ReferenceKind::Scenes, scene: Some(scene.clone()) });
        host.references.scene_visibility.push(SceneLayerVisibility { namespace: "shots".into(), scene: scene.clone(), layer: id, visible: false });
        host.references.scene_fx.push(anicraft_doc::references::SceneFxOverride { namespace: "shots".into(), scene: scene.clone(), layer: Some(id), instance: Some(41), enabled: false });
        assert!(refresh(&mut host, Some(&host_path)).is_empty());
        let resolved = host.symbol(proxy).unwrap();
        assert!(!resolved.timeline.layers[0].visible);
        assert!(!resolved.timeline.layers[0].fx_stack[0].enabled);
        let original = crate::format::load_unresolved(&source_file).unwrap();
        assert!(original.timeline(0).layers[0].visible);
        assert!(original.timeline(0).layers[0].fx_stack[0].enabled);
        std::fs::remove_file(&source_file).unwrap();
        let _ = std::fs::remove_dir(&folder);
    }

}

#[cfg(test)]
mod extended_source_fx_tests {
    use super::*;
    use anicraft_doc::{LayerFx, Scene, SceneExtension, COMPOSECRAFT_FX_PACKAGE};
    use anicraft_doc::references::FileReference;

    #[test]
    fn external_extension_inherits_layers_and_fx_from_extended_source_scene() {
        let dir = std::env::temp_dir().join(format!("anicraft-r189-extended-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let source_path = dir.join("source.anicraft");
        let host_path = dir.join("host.anicraft");
        let mut source = Document::default();
        let layer = source.timeline(0).layers[0].id;
        source.timeline_mut(0).layer_mut(layer).unwrap().fx_stack.push(LayerFx {
            instance_id: 813, package: COMPOSECRAFT_FX_PACKAGE.into(), enabled: true,
            parameters: Default::default(),
        });
        let mut extended = Scene::new("Source extension");
        extended.extension = Some(SceneExtension {
            source: SceneSource::Local { scene: 0 }, insertions: Vec::new(), overrides: Vec::new(), usd_views: Vec::new() });
        source.scenes.push(Arc::new(extended));
        crate::format::save(&source, &source_path).unwrap();
        let mut host = Document::default();
        host.references.scenes.push(FileReference {
            namespace: "shots".into(), path: "source.anicraft".into(), enabled: true,
            symbols: Vec::new(), scenes: vec!["Source extension".into()], folders: Vec::new(),
            symbol_entries: Vec::new(), refresh_revision: 0,
        });
        let mut derived = Scene::new("Host extension");
        derived.extension = Some(SceneExtension {
            source: SceneSource::Referenced { namespace: "shots".into(), scene: "Source extension".into() },
            insertions: Vec::new(), overrides: Vec::new(), usd_views: Vec::new() });
        host.scenes.push(Arc::new(derived));
        let warnings = refresh(&mut host, Some(&host_path));
        assert!(warnings.is_empty(), "{warnings:?}");
        let layer = &host.timeline(1).layers[0];
        assert_ne!(layer.id, source.timeline(0).layers[0].id);
        assert_eq!(layer.fx_stack[0].instance_id, 813);
        assert!(layer.fx_stack[0].enabled);
        // A reference extension's virtual LayerId does not exist in the authored
        // host timeline, but its ComposeCraft FX must still resolve an input.
        let virtual_layer = layer.id;
        assert!(host.timelines().all(|timeline| timeline.layer(virtual_layer).is_none()));
        assert!(anicraft_doc::geometry_context::composecraft_curve_files(
            &host, virtual_layer, 813, 1.0, &serde_json::json!({})
        ).is_ok());
        assert!(anicraft_doc::geometry_context::composecraft_curve_files(
            &host, virtual_layer, 813, 1.0, &serde_json::json!({"geometry:curves": ["Missing"]})
        ).is_ok());
        let _ = std::fs::remove_file(source_path);
        let _ = std::fs::remove_dir(dir);
    }
}

#[cfg(test)]
mod referenced_hydra_embedded_image_tests {
    use super::*;
    use anicraft_doc::{Bitmap, Scene, SceneExtension};
    use anicraft_doc::references::{FileReference, LinkedSymbol, ReferenceKind};
    use serde_json::json;

    #[test]
    fn extended_reference_keeps_hydra_render_private_and_resolvable() {
        let dir = std::env::temp_dir().join(format!("anicraft-r192-hydra-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let source_path = dir.join("hydra.anicraft");
        let host_path = dir.join("host.anicraft");
        let mut session = crate::Session::default();
        let result = session.execute("usd.create", &json!({"scene":"scene.usda", "spec":{"width":16,"height":16}, "displayWidth":16})).unwrap();
        let source_id = SymbolId(result["symbol"].as_u64().unwrap());
        let private_id = BitmapId(session.doc.alloc_id());
        let pixels: Vec<u8> = (0..16 * 16).flat_map(|i| [(i % 256) as u8, (i / 16 * 12) as u8, 220, 255]).collect();
        let bitmap = Bitmap::from_rgba(private_id, "Internal USD preview", 16, 16, pixels.clone()).unwrap();
        let symbol = session.doc.library.iter_mut().find(|symbol| symbol.id == source_id).unwrap();
        let symbol = Arc::make_mut(symbol);
        symbol.usd.as_mut().unwrap().embedded_image = Some(bitmap);
        let layer = Arc::make_mut(&mut symbol.timeline.layers[0]);
        let key = Arc::make_mut(&mut layer.keyframes[0]);
        let element = Arc::make_mut(&mut key.elements[0]);
        if let ElementKind::Shape(shape) = &mut element.kind {
            shape.fill = Some(Paint::Bitmap { bitmap: private_id, repeat: false, matrix: anicraft_geom::Affine::IDENTITY });
        } else { panic!("USD rectangle missing"); }
        assert!(session.doc.bitmaps.is_empty(), "Hydra has no public bitmap dependency");
        let name = session.doc.scenes[0].name.clone();
        let usd_name = session.doc.symbol(source_id).unwrap().name.clone();
        crate::format::save(&session.doc, &source_path).unwrap();

        let mut host = Document::default();
        host.references.scenes.push(FileReference { namespace: "shots".into(), path: "hydra.anicraft".into(), enabled: true,
            symbols: Vec::new(), scenes: vec![name.clone()], folders: Vec::new(),
            symbol_entries: Vec::new(), refresh_revision: 0 });
        let scene_proxy = SymbolId(840001);
        let usd_proxy = SymbolId(840002);
        host.references.linked_symbols.push(LinkedSymbol {
            id: scene_proxy, namespace: "shots".into(), symbol: name.clone(),
            folder: String::new(), source_kind: ReferenceKind::Scenes, scene: Some(name.clone()),
        });
        host.references.linked_symbols.push(LinkedSymbol {
            id: usd_proxy, namespace: "shots".into(), symbol: usd_name,
            folder: String::new(), source_kind: ReferenceKind::Scenes, scene: None,
        });
        let mut extended = Scene::new("Extended shot");
        extended.extension = Some(SceneExtension {source: SceneSource::Referenced {namespace: "shots".into(), scene: name},
            insertions: Vec::new(), overrides: Vec::new(), usd_views: Vec::new() });
        host.scenes.push(Arc::new(extended));
        let warnings = refresh(&mut host, Some(&host_path));
        assert!(warnings.is_empty(), "{warnings:?}");
        let resolved = host.resolved_symbols.iter().find(|symbol| symbol.usd.is_some()).expect("USD imported");
        let hydra = resolved.usd.as_ref().unwrap();
        let mapping = &host.resolved_scene_sources[0].usd_symbols;
        assert!(mapping.contains(&(source_id, resolved.id)), "linked scene maps its foreign USD to the live imported symbol");
        assert!(mapping.contains(&(source_id, usd_proxy)), "linked scene also observes the linked USD proxy");
        let image = hydra.embedded_image.as_ref().expect("internal image retained");
        assert_ne!(image.id, private_id, "imported image must have a namespaced ID");
        let paint_id = match &resolved.timeline.layers[0].keyframes[0].elements[0].kind {
            ElementKind::Shape(shape) => match &shape.fill {Some(Paint::Bitmap {bitmap,..})=>*bitmap,_=>panic!("render fill missing")},
            _=>panic!("USD rectangle missing"),
        };
        assert_eq!(paint_id, image.id, "fill and embedded image must share the remapped ID");
        assert!(host.bitmap(paint_id).is_some(), "the referenced Hydra image must resolve");
        let shown = anicraft_doc::evaluate_scene(&host, 1, 0);
        let rendered_image = shown.items.iter().find_map(|item| {
            matches!(&item.fill, Some(Paint::Bitmap { bitmap, .. }) if *bitmap == paint_id)
                .then(|| item.image.as_ref()).flatten()
        }).expect("the Stage DisplayList must carry actual USD render pixels");
        assert_eq!(rendered_image.rgba, pixels, "the Stage must receive the stored USD image, not a placeholder");
        assert!(host.bitmaps.is_empty(), "no synthetic Library bitmap is allowed");
        // A camera change in the host must survive reloading the source and must
        // not replace the USD metadata in the source document.
        let symbol_id = resolved.id;
        let mut edited = hydra.spec.clone();
        edited.yaw += 30.0;
        let original_yaw = hydra.spec.yaw;
        Arc::make_mut(&mut host.scenes[1]).extension.as_mut().unwrap().usd_views.push(anicraft_doc::SceneUsdViewOverride {
            symbol: symbol_id, spec: edited.clone(), view_keys: Vec::new(),
        });
        let saved = serde_json::to_value(&host).unwrap();
        assert!(saved["scenes"][1]["extension"]["usd_views"].is_array());
        let warnings = refresh(&mut host, Some(&host_path));
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(host.symbol(symbol_id).unwrap().usd.as_ref().unwrap().spec.yaw, edited.yaw);
        assert_eq!(crate::format::load_unresolved(&source_path).unwrap().symbol(source_id).unwrap().usd.as_ref().unwrap().spec.yaw, original_yaw);
        let _ = std::fs::remove_file(source_path);
        let _ = std::fs::remove_dir(dir);
    }
}
