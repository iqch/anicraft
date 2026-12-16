//! USD objects are ordinary Graphic symbols with a USD specification and a raster child.
//! The Hydra executable is never linked to (or invoked from) the document engine.
use crate::{CommandSpec, EngineError, Result, Session};
use anicraft_doc::{Bitmap, BitmapId, ColorEffect, Element, ElementId, ElementKind, Layer, LayerId, Paint, Shape, Symbol, SymbolId, SymbolKind, Timeline, UsdHydra, UsdHydraSpec, SceneUsdViewOverride, usd_hydra::UsdViewPose};
use anicraft_geom::{Affine, FillRule, Path as ShapePath};
use std::path::Path;
use serde_json::{json, Value};
use std::sync::Arc;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec { id: "usd.create", label: "USD Hydra Object", menu: "", shortcut: None, params: "{scene, spec?, x?, y?, displayWidth?, libraryOnly?, name?: create a USD-backed Graphic symbol, optionally without a stage instance", mutates: true, run: create },
        CommandSpec { id: "usd.info", label: "USD Object Info", menu: "", shortcut: None, params: "{symbol?}: get spec and cache status", mutates: false, run: info },
        CommandSpec { id: "usd.set", label: "USD Settings", menu: "", shortcut: None, params: "{symbol?, values: object}: change Hydra settings, keep old pixels until a new render succeeds", mutates: true, run: set },
        CommandSpec { id: "usd.replace_scene", label: "Replace USD Source", menu: "", shortcut: None, params: "{symbol, scene}: replace source and reset all camera settings (retain USD frame animation)", mutates: true, run: replace_scene },
        // A renderer cache replacement is not an artist edit: do not record a huge undo snapshot.
        CommandSpec { id: "usd.cache", label: "USD Render Cache", menu: "", shortcut: None, params: "{symbol, at?, signature, path}: replace a private USD frame sample, not a Library bitmap", mutates: false, run: cache },
        CommandSpec { id: "usd.key.set", label: "USD View Key", menu: "", shortcut: None, params: "{symbol?, at?, values}: key camera/view controls on the scene Timeline", mutates: true, run: key_set },
        CommandSpec { id: "usd.key.remove", label: "Remove USD View Key", menu: "", shortcut: None, params: "{symbol?, at?}: remove a camera/view key on the scene Timeline", mutates: true, run: key_remove },
    ]
}

fn invalid(message: impl Into<String>) -> EngineError {
    EngineError::Param(message.into())
}

fn target(s: &Session, p: &Value) -> Result<SymbolId> {
    if let Some(id) = p.get("symbol").and_then(Value::as_u64) {
        return Ok(SymbolId(id));
    }
    let selected = s.selected_elements();
    if selected.len() != 1 {
        return Err(invalid("select exactly one USD object, or supply symbol ID"));
    }
    match &selected[0].1.kind {
        ElementKind::Symbol { symbol, .. } => Ok(*symbol),
        _ => Err(invalid("selected element is not a symbol")),
    }
}

fn config(s: &Session, symbol: SymbolId) -> Result<UsdHydra> {
    s.doc.symbol(symbol).and_then(|x| x.usd.clone()).ok_or_else(|| invalid("symbol is not a USD/Hydra object"))
}

/// Update a locally stored view override for one referenced USD definition.
/// The imported symbol remains transient and the foreign document is never edited.
fn record_reference_view(s: &mut Session, symbol: SymbolId) {
    if s.doc.library.iter().any(|entry| entry.id == symbol) { return; }
    let Some(hydra) = s.doc.resolved_symbols.iter().find(|entry| entry.id == symbol).and_then(|entry| entry.usd.clone()) else { return; };
    let Some(scene) = s.doc.scenes.get_mut(s.scene) else { return; };
    let Some(extension) = Arc::make_mut(scene).extension.as_mut() else { return; };
    let override_view = SceneUsdViewOverride { symbol, spec: hydra.spec, view_keys: hydra.view_keys };
    if let Some(existing) = extension.usd_views.iter_mut().find(|view| view.symbol == symbol) {
        *existing = override_view;
    } else {
        extension.usd_views.push(override_view);
    }
}

fn info(s: &mut Session, p: &Value) -> Result<Value> {
    let symbol = target(s, p)?;
    let state = config(s, symbol)?;
    let spec=state.spec_at(s.frame);
    let signature = spec.signature().map_err(invalid)?;
    Ok(json!({"symbol":symbol.0,"spec":spec,"keys":state.view_keys,"cached":state.embedded_image.is_some(),"stale":state.cached_signature.as_deref()!=Some(signature.as_str())}))
}

/// These are references to USD scenes, not images to decode or copy into the project.
/// Keep the same acceptance policy for stage and Library imports (case-insensitive).
pub(crate) fn is_usd_path(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "usd" | "usdz" | "usda" | "usdc"))
}

/// The regular File > Import commands use the same Hydra object format as usd.create.
/// A Library import creates only the reusable symbol, without an instance or a new layer
/// on the stage. The source stays an external reference and is read by the Hydra worker.
pub(crate) fn import_file(s: &mut Session, p: &Value, library_only: bool) -> Result<Value> {
    if crate::access::active() {
        return Err(invalid("USD/Hydra scenes may reference files outside automation roots; import from a trusted desktop session"));
    }
    let scene = p.get("path").and_then(Value::as_str).ok_or_else(|| invalid("path is required"))?;
    let path = Path::new(scene);
    if !is_usd_path(path) { return Err(invalid("USD scene must be .usd, .usdz, .usda or .usdc")); }
    let metadata = std::fs::metadata(path).map_err(|e| invalid(format!("cannot access USD scene {}: {e}", path.display())))?;
    if !metadata.is_file() { return Err(invalid("USD scene must be a regular file")); }
    let mut args = json!({"scene":scene,"libraryOnly":library_only});
    if let Some(name) = p.get("name").and_then(Value::as_str) { args["name"] = json!(name); }
    if !library_only {
        // The existing USD symbol uses a centred registration point; File > Import accepts
        // the same top-left and centre coordinates as SVG and raster imports.
        let display_width = p.get("displayWidth").and_then(Value::as_f64).unwrap_or(512.0);
        let reference_height = display_width * 768.0 / 1024.0;
        let (cx, cy) = (p.get("cx").and_then(Value::as_f64).unwrap_or(f64::from(s.doc.stage.width) * 0.5), p.get("cy").and_then(Value::as_f64).unwrap_or(f64::from(s.doc.stage.height) * 0.5));
        args["displayWidth"] = json!(display_width);
        args["x"] = json!(p.get("x").and_then(Value::as_f64).unwrap_or(cx - display_width * 0.5));
        args["y"] = json!(p.get("y").and_then(Value::as_f64).unwrap_or(cy - reference_height * 0.5));
        let where_to = p.get("layer").and_then(Value::as_str).unwrap_or("new");
        if where_to != "new" && where_to != "active" { return Err(invalid("USD import layer must be new or active")); }
        if where_to == "new" {
            let name = path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_else(|| "USD".into());
            crate::cmds_timeline::new_layer(s, &json!({"name":format!("USD - {name}")}))?;
        }
    }
    let mut result = create(s, &args)?;
    result["hydra"] = json!(true);
    Ok(result)
}

fn create(s: &mut Session, p: &Value) -> Result<Value> {
    if crate::access::active() { return Err(invalid("USD/Hydra sources may load dependencies outside automation roots; use a trusted interactive session")); }
    let mut spec: UsdHydraSpec = serde_json::from_value(p.get("spec").cloned().unwrap_or_else(|| json!({}))).map_err(|e| invalid(e.to_string()))?;
    if let Some(scene) = p.get("scene").and_then(Value::as_str) {
        spec.scene = scene.into();
    }
    spec.validate().map_err(invalid)?;
    // The bitmap store currently limits each dimension to 8192 pixels; reject values that it
    // cannot persist instead of producing a successful render followed by a missing cache.
    if spec.width > anicraft_doc::MAX_BITMAP_EDGE || spec.height > anicraft_doc::MAX_BITMAP_EDGE {
        return Err(invalid("AniCraft bitmap cache requires USD resolution no larger than 8192 per side"));
    }
    let x = p.get("x").and_then(Value::as_f64).unwrap_or(0.0);
    let y = p.get("y").and_then(Value::as_f64).unwrap_or(0.0);
    let width = p.get("displayWidth").and_then(Value::as_f64).unwrap_or(512.0);
    let height = width * f64::from(spec.height) / f64::from(spec.width);
    if ![x, y, width, height].iter().all(|v| v.is_finite() && v.abs() < 100_000.0) || width <= 0.0 || height <= 0.0 {
        return Err(invalid("invalid USD display rectangle"));
    }
    let filename = std::path::Path::new(&spec.scene).file_stem().map(|x| x.to_string_lossy().into_owned()).unwrap_or_else(|| "USD".into());
    if p.get("libraryOnly").and_then(Value::as_bool) == Some(true) {
        let wanted = p.get("name").and_then(Value::as_str).unwrap_or("");
        let preferred_name = if wanted.trim().is_empty() { format!("USD - {filename}") } else { wanted.to_owned() };
        let name = s.doc.unique_name(None, &preferred_name);
        let id = SymbolId(s.doc.alloc_id());
        let mut layer = Layer::new(LayerId(s.doc.alloc_id()), "Layer 1");
        let rectangle = Element {
            id: ElementId(s.doc.alloc_id()),
            name: String::new(),
            transform: Affine::IDENTITY,
            color: ColorEffect::default(),
            kind: ElementKind::Shape(Shape {
                path: Arc::new(ShapePath::rect(-(width as f32) * 0.5, -(height as f32) * 0.5, width as f32, height as f32)),
                fill: Some(Paint::Solid(anicraft_doc::Rgba::new(0.0, 0.0, 0.0, 0.0))),
                stroke: None,
                fill_rule: FillRule::NonZero,
                merge: false,
                warp: None,
            }),
        };
        let key = layer.keyframe_mut(0).ok_or_else(|| invalid("new USD Library symbol has no keyframe"))?;
        key.elements.push(Arc::new(rectangle));
        s.doc.library.push(Arc::new(Symbol { description: String::new(),
            id, name: name.clone(), kind: SymbolKind::Graphic, linkage: None,
            scale_grid: None, scale_grid_kept: None,
            timeline: Timeline { layers: vec![Arc::new(layer)] },
            usd: Some(UsdHydra { spec, cached_signature: None, embedded_image: None, cache_generation: 0, view_keys: Vec::new() }),
        }));
        return Ok(json!({"symbol":id.0,"name":name,"hydra":true}));
    }
    crate::cmds_draw::draw_rect(s, &json!({"x": x,"y": y,"w": width,"h": height,"fill":"#00000000","stroke":null,"object":true}))?;
    let name = p.get("name").and_then(Value::as_str).filter(|n| !n.trim().is_empty()).map(str::to_owned).unwrap_or_else(|| format!("USD - {filename}"));
    let created = crate::cmds_draw::convert_to_symbol(s, &json!({"name":name,"kind":"graphic"}))?;
    let id = created.get("symbol").and_then(Value::as_u64).ok_or_else(|| invalid("USD symbol creation returned no ID"))?;
    let symbol = s.doc.library.iter_mut().find(|x| x.id == SymbolId(id)).ok_or_else(|| invalid("new USD symbol is missing"))?;
    Arc::make_mut(symbol).usd = Some(UsdHydra { spec, cached_signature: None, embedded_image: None, cache_generation: 0, view_keys: Vec::new() });
    Ok(json!({"symbol":id,"instance":created.get("instance"),"name":created.get("name"),"hydra":true}))
}

fn set(s: &mut Session, p: &Value) -> Result<Value> {
    if crate::access::active() { return Err(invalid("USD/Hydra settings cannot be changed from a restricted automation session")); }
    let symbol = target(s, p)?;
    let state = config(s, symbol)?;
    let values = p.get("values").and_then(Value::as_object).ok_or_else(|| invalid("values must be an object"))?;
    let mut merged = serde_json::to_value(&state.spec).map_err(|e| invalid(e.to_string()))?;
    if let Some(dst) = merged.as_object_mut() {
        for (key, value) in values {
            dst.insert(key.clone(), value.clone());
        }
    }
    let new_spec: UsdHydraSpec = serde_json::from_value(merged).map_err(|e| invalid(e.to_string()))?;
    new_spec.validate().map_err(invalid)?;
    if new_spec.width > anicraft_doc::MAX_BITMAP_EDGE || new_spec.height > anicraft_doc::MAX_BITMAP_EDGE {
        return Err(invalid("USD raster cache dimensions must be at most 8192"));
    }
    let entry = s.doc.library.iter_mut().chain(s.doc.resolved_symbols.iter_mut()).find(|x| x.id == symbol).ok_or_else(|| invalid("USD symbol is missing"))?;
    if let Some(hydra) = &mut Arc::make_mut(entry).usd {
        hydra.spec = new_spec;
    }
    record_reference_view(s, symbol);
    info(s, &json!({"symbol":symbol.0}))
}

/// Replacing the source must never inherit a camera curve from the previous
/// asset. Keep the USD animation frame in each existing view key, but reset
/// every camera property to the ordinary default before the helper frames the
/// new stage's world bounding box. Changes are atomic in the document engine.
fn replace_scene(s: &mut Session, p: &Value) -> Result<Value> {
    if crate::access::active() { return Err(invalid("USD sources cannot be replaced from a restricted automation session")); }
    let symbol = target(s, p)?;
    let scene = p.get("scene").and_then(Value::as_str).filter(|s| !s.trim().is_empty()).ok_or_else(|| invalid("scene is required"))?;
    if !is_usd_path(Path::new(scene)) { return Err(invalid("expected a .usd, .usda, .usdc or .usdz scene")); }
    let mut state = config(s, symbol)?;
    let defaults = UsdHydraSpec::default();
    state.spec.scene = scene.to_owned();
    state.spec.camera = defaults.camera;
    state.spec.yaw = defaults.yaw;
    state.spec.pitch = defaults.pitch;
    state.spec.roll = defaults.roll;
    state.spec.zoom = defaults.zoom;
    state.spec.distance = defaults.distance;
    state.spec.target = defaults.target;
    state.spec.fov = defaults.fov;
    state.spec.frame_scene = true;
    state.spec.excluded_paths.clear();
    state.spec.validate().map_err(invalid)?;
    let clean_view = UsdViewPose::from_spec(&state.spec);
    for key in &mut state.view_keys {
        let usd_frame = key.view.frame;
        key.view = clean_view.clone();
        key.view.frame = usd_frame;
    }
    let key_count = state.view_keys.len();
    let entry = s.doc.library.iter_mut().chain(s.doc.resolved_symbols.iter_mut()).find(|x| x.id == symbol).ok_or_else(|| invalid("USD symbol missing"))?;
    Arc::make_mut(entry).usd = Some(state);
    record_reference_view(s, symbol);
    Ok(json!({"symbol":symbol.0,"scene":scene,"keys":key_count}))
}

fn key_set(s: &mut Session, p: &Value) -> Result<Value> {
    if crate::access::active() {return Err(invalid("USD/Hydra view keys require a trusted interactive session"));}
    let symbol=target(s,p)?;
    let at=p.get("at").and_then(Value::as_u64).unwrap_or(u64::from(s.frame));
    if at>999_999 {return Err(invalid("USD key frame is out of range"));}
    let state=config(s,symbol)?;
    let values=p.get("values").and_then(Value::as_object).ok_or_else(||invalid("view key requires values"))?;
    let mut merged=serde_json::to_value(state.spec_at(at as u32)).map_err(|e|invalid(e.to_string()))?;
    let Some(dst)=merged.as_object_mut() else {return Err(invalid("invalid USD view key data"));};
    for (k,v) in values {dst.insert(k.clone(),v.clone());}
    let result:UsdHydraSpec=serde_json::from_value(merged).map_err(|e|invalid(e.to_string()))?;
    result.validate().map_err(invalid)?;
    let entry=s.doc.library.iter_mut().chain(s.doc.resolved_symbols.iter_mut()).find(|sym|sym.id==symbol).ok_or_else(||invalid("USD symbol missing"))?;
    let hydra=Arc::make_mut(entry).usd.as_mut().ok_or_else(||invalid("USD metadata missing"))?;
    // A view key owns only camera and view data. Other controls remain ordinary symbol
    // settings, even when an artist changes them while positioned on a keyed frame.
    let mut base=result.clone();
    UsdViewPose::from_spec(&hydra.spec).apply(&mut base);
    hydra.spec=base;
    hydra.put_view_key(at as u32,UsdViewPose::from_spec(&result));
    let count=hydra.view_keys.len();
    record_reference_view(s, symbol);
    Ok(json!({"symbol":symbol.0,"at":at,"keys":count}))
}

fn key_remove(s: &mut Session, p: &Value) -> Result<Value> {
    let symbol=target(s,p)?;
    let at=p.get("at").and_then(Value::as_u64).unwrap_or(u64::from(s.frame));
    let entry=s.doc.library.iter_mut().chain(s.doc.resolved_symbols.iter_mut()).find(|sym|sym.id==symbol).ok_or_else(||invalid("USD symbol missing"))?;
    let hydra=Arc::make_mut(entry).usd.as_mut().ok_or_else(||invalid("USD metadata missing"))?;
    hydra.view_keys.retain(|key|u64::from(key.at)!=at);
    let count=hydra.view_keys.len();
    record_reference_view(s, symbol);
    Ok(json!({"symbol":symbol.0,"at":at,"keys":count}))
}

fn cache(s: &mut Session, p: &Value) -> Result<Value> {
    if crate::access::active() { return Err(invalid("USD/Hydra cache may only be installed by the trusted desktop worker")); }
    let symbol = target(s, p)?;
    let state = config(s, symbol)?;
    // A live Hydra preview may finish while the Timeline has advanced. Install the
    // completed sampled frame only if its own settings still match the request.
    // The next sample replaces this single embedded image; no Library bitmap is made.
    let at=p.get("at").and_then(Value::as_u64).and_then(|n|u32::try_from(n).ok()).unwrap_or(s.frame);
    let effective=state.spec_at(at);
    let signature = effective.signature().map_err(invalid)?;
    if p.get("signature").and_then(Value::as_str) != Some(signature.as_str()) {
        return Err(invalid("USD settings changed while rendering; stale result discarded"));
    }
    let path = p.get("path").and_then(Value::as_str).ok_or_else(|| invalid("path is required"))?;
    let expected=u64::from(effective.width)*u64::from(effective.height)*4;
    if std::fs::metadata(path).map_err(|e| invalid(e.to_string()))?.len()!=expected {
        return Err(invalid("USD cache dimensions or byte length differ from the requested frame"));
    }
    let bytes = std::fs::read(path).map_err(|e| invalid(format!("USD cache file: {e}")))?;
    // Reuse the embedded ID on every render. An ordinary document Bitmap is never created.
    let bitmap_id = match state.embedded_image.as_ref() {
        // Legacy projects can share an old USD image with an ordinary Shape. Detach the
        // private copy on the first new render so that the visible normal asset stays intact.
        Some(previous) if !s.doc.bitmaps.iter().any(|b|b.id==previous.id)=>previous.id,
        _=>BitmapId(s.doc.alloc_id()),
    };
    let bitmap = Bitmap::from_rgba(bitmap_id,"Internal USD preview",effective.width,effective.height,bytes)
        .ok_or_else(|| invalid("Hydra returned an invalid/oversized RGBA8 image"))?;
    let entry = s.doc.library.iter_mut().chain(s.doc.resolved_symbols.iter_mut()).find(|sym| sym.id == symbol).ok_or_else(|| invalid("USD symbol is missing"))?;
    let content = Arc::make_mut(entry);
    let layer = content.timeline.layers.first_mut().ok_or_else(|| invalid("USD symbol has no image layer"))?;
    let key = Arc::make_mut(layer).keyframes.first_mut().ok_or_else(|| invalid("USD symbol has no image frame"))?;
    let child = Arc::make_mut(key).elements.first_mut().ok_or_else(|| invalid("USD symbol has no rectangle"))?;
    let ElementKind::Shape(shape) = &mut Arc::make_mut(child).kind else { return Err(invalid("USD symbol child is not a rectangle")) };
    let bounds = shape.path.bounds();
    let m = Affine::translate(bounds.min.x, bounds.min.y).mul(&Affine::scale(bounds.width() / bitmap.width as f32, bounds.height() / bitmap.height as f32));
    shape.fill = Some(Paint::Bitmap { bitmap: bitmap_id, repeat: false, matrix: m });
    if let Some(hydra) = &mut content.usd {
        hydra.cached_signature = Some(signature);
        hydra.embedded_image=Some(bitmap);
        hydra.cache_generation=hydra.cache_generation.wrapping_add(1).max(1);
    }
    // Remove legacy, now-unused USD render assets after migrating a live R136–R138 session.
    let used=s.doc.library_uses();
    s.doc.bitmaps.retain(|b|b.name!="USD render" || used.contains_key(&anicraft_doc::library::LibraryItem::Bitmap(b.id)));
    let ids:std::collections::HashSet<_>=s.doc.bitmaps.iter().map(|b|b.id).collect();
    Arc::make_mut(&mut s.doc.library_tree).placed.retain(|item,_|match item {
        anicraft_doc::library::LibraryItem::Bitmap(id)=>ids.contains(id),
        _=>true,
    });
    // This is a disposable preview, not a history step. Keep the stage/cache state fresh and
    // mark the document dirty so its single embedded image is included on Save.
    s.dl_cache.replace(None);
    s.state=crate::history::fresh_state();
    s.revision=s.revision.saturating_add(1);
    Ok(json!({"symbol":symbol.0,"width":effective.width,"height":effective.height,"cached":true}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use anicraft_doc::ElementKind;

    #[test]
    fn referenced_usd_camera_is_stored_as_a_local_extension_override() {
        use anicraft_doc::{Scene, SceneExtension, SceneSource};
        let mut session = Session::default();
        let result = session.execute("usd.create", &json!({"scene":"forest.usda"})).unwrap();
        let id = SymbolId(result["symbol"].as_u64().unwrap());
        let inherited = session.doc.library.iter().find(|symbol| symbol.id == id).unwrap().clone();
        session.doc.library.retain(|symbol| symbol.id != id);
        session.doc.resolved_symbols.push(inherited);
        let mut scene = Scene::new("Camera override");
        scene.extension = Some(SceneExtension { source: SceneSource::Local { scene: 0 },
            insertions: Vec::new(), overrides: Vec::new(), usd_views: Vec::new() });
        session.doc.scenes.push(Arc::new(scene));
        session.scene = 1;
        set(&mut session, &json!({"symbol":id.0, "values":{"yaw":35.0,"distance":19.0}})).unwrap();
        let extension = session.doc.scenes[1].extension.as_ref().unwrap();
        assert_eq!(extension.usd_views.len(), 1);
        assert_eq!(extension.usd_views[0].symbol, id);
        assert_eq!(extension.usd_views[0].spec.yaw, 35.0);
        assert_eq!(extension.usd_views[0].spec.distance, 19.0);
        assert!(session.doc.library.iter().all(|symbol| symbol.id != id));
        let written = serde_json::to_value(&session.doc).unwrap();
        assert_eq!(written["scenes"][1]["extension"]["usd_views"][0]["symbol"], json!(id.0));
        assert!(written["resolved_symbols"].is_null());
    }

    #[test]
    fn usd_import_creates_hydra_stage_instance_or_library_only_symbol() {
        let path=std::env::temp_dir().join(format!("anicraft-usd-r153-{}.USDA",std::process::id()));
        std::fs::write(&path,b"#usda 1.0\n").expect("create temporary USD stage");
        let args=json!({"path":path.to_string_lossy()});
        let mut stage=Session::default();
        let placed=stage.execute("file.import",&args).expect("USD to stage");
        assert_eq!(placed["hydra"],true);
        let placed_id=SymbolId(placed["symbol"].as_u64().expect("USD symbol ID"));
        assert!(stage.doc.symbol(placed_id).and_then(|sym|sym.usd.as_ref()).is_some());
        assert_eq!(stage.selected_elements().len(),1,"stage import creates a selected instance");
        let mut library=Session::default();
        let initial_selection=library.selected_elements().len();
        let imported=library.execute("file.import_to_library",&args).expect("USD to library");
        assert_eq!(imported["hydra"],true);
        let imported_id=SymbolId(imported["symbol"].as_u64().expect("Library symbol ID"));
        assert_eq!(library.doc.symbol(imported_id).and_then(|sym|sym.usd.as_ref()).map(|state|state.spec.scene.as_str()),path.to_str());
        assert_eq!(library.selected_elements().len(),initial_selection,"Library import must not place an instance on stage");
        assert!(specs().iter().find(|spec|spec.id=="usd.create").is_some_and(|spec|spec.menu.is_empty()),"USD creation stays in the API, not Insert menu");
        let _=std::fs::remove_file(path);
    }

    #[test]
    fn usd_import_extensions_are_case_insensitive() {
        for ext in ["usd", "USD", "usdz", "USDZ", "usda", "USDA", "usdc", "USDC"] {
            assert!(is_usd_path(Path::new(&format!("test.{ext}"))));
        }
        assert!(!is_usd_path(Path::new("test.json")));
    }

    #[test]
    fn usd_symbol_is_rectangular_and_preserves_metadata_in_json() {
        let mut s=Session::default();
        let result=s.execute("usd.create",&json!({"scene":"test.usda","displayWidth":300,"x":50,"y":60})).expect("create USD object");
        let symbol=SymbolId(result["symbol"].as_u64().expect("symbol ID"));
        let recorded=config(&s,symbol).expect("USD metadata");
        assert_eq!(recorded.spec.scene,"test.usda");
        let instance=s.selected_elements()[0].1.clone();
        assert!(matches!(&instance.kind,ElementKind::Symbol{..}));
        assert!((instance.local_bounds(&s.doc).width()-300.0).abs()<0.001);
        let encoded=serde_json::to_string(&s.doc).expect("serialize document");
        let restored: anicraft_doc::Document=serde_json::from_str(&encoded).expect("restore document");
        assert_eq!(restored.symbol(symbol).and_then(|x|x.usd.as_ref()).map(|x|&x.spec.scene),Some(&"test.usda".to_owned()));
    }

    #[test]
    fn usd_cache_breaks_apart_as_ordinary_bitmap_filled_raw_shape() {
        let mut s=Session::default();
        let created=s.execute("usd.create",&json!({"scene":"dummy.usd","spec":{"width":2,"height":2}})).expect("create");
        let symbol=SymbolId(created["symbol"].as_u64().expect("id"));
        let metadata=config(&s,symbol).expect("metadata");
        let path=std::env::temp_dir().join(format!("anicraft-usd-test-{}.rgba",std::process::id()));
        std::fs::write(&path,vec![255_u8;16]).expect("temporary rgba");
        let installed=s.execute("usd.cache",&json!({"symbol":symbol.0,"signature":metadata.spec.signature().expect("signature"),"path":path}));
        let _=std::fs::remove_file(path);
        installed.expect("cache installed");
        assert!(s.doc.bitmaps.is_empty(),"USD cache must never enter the Library");
        assert!(s.doc.symbol(symbol).and_then(|s|s.usd.as_ref()).and_then(|u|u.embedded_image.as_ref()).is_some());
        // Linked Hydra definitions are resolved transiently, not saved to Library.
        // They must bake their private texture in exactly the same fashion.
        s.doc.resolved_symbols.extend(s.doc.library.drain(..));
        assert!(s.doc.library.is_empty());
        s.execute("modify.break_apart",&json!({})).expect("Break Apart from resolved USD");
        assert_eq!(s.doc.bitmaps.len(),1,"Break Apart creates the first normal Library bitmap");
        let selected=s.selected_elements();
        assert_eq!(selected.len(),1);
        assert!(matches!(&selected[0].1.kind,ElementKind::Shape(shape) if shape.merge && matches!(&shape.fill,Some(Paint::Bitmap{..}))));
    }

    #[test]
    fn sampled_playback_frame_replaces_one_private_cache_after_playhead_moves() {
        let mut s=Session::default();
        let created=s.execute("usd.create",&json!({"scene":"animated.usda","spec":{"width":2,"height":2}})).expect("USD create");
        let id=SymbolId(created["symbol"].as_u64().expect("id"));
        let base=config(&s,id).expect("USD spec").spec;
        let mut later=base.clone();
        later.frame=10.0;
        let symbol=s.doc.library.iter_mut().find(|entry|entry.id==id).expect("USD definition");
        let hydra=Arc::make_mut(symbol).usd.as_mut().expect("USD");
        hydra.put_view_key(0,UsdViewPose::from_spec(&base));
        hydra.put_view_key(10,UsdViewPose::from_spec(&later));
        let sampled_signature=hydra.spec_at(0).signature().expect("sample signature");
        s.frame=5;
        assert_ne!(sampled_signature,config(&s,id).expect("USD spec").spec_at(5).signature().expect("current signature"));
        let path=std::env::temp_dir().join(format!("anicraft-usd-sampled-{}-{}.rgba",std::process::id(),id.0));
        std::fs::write(&path,vec![255_u8;16]).expect("sample pixels");
        let result=s.execute("usd.cache",&json!({"symbol":id.0,"at":0,"signature":sampled_signature,"path":path}));
        let _=std::fs::remove_file(path);
        result.expect("sampled frame cache");
        let state=config(&s,id).expect("USD cached");
        assert_eq!(state.cached_signature.as_deref(),Some(sampled_signature.as_str()));
        assert!(state.embedded_image.is_some());
        assert!(s.doc.bitmaps.is_empty(),"playback may never create Library bitmaps");
    }

    #[test]
    fn referenced_usd_cache_replaces_stage_pixels_after_camera_update() {
        use anicraft_doc::{Scene, SceneExtension, SceneSource};
        let mut session = Session::default();
        let created = session.execute("usd.create", &json!({"scene":"dummy.usd","spec":{"width":2,"height":2},"displayWidth":16})).expect("create");
        let symbol = SymbolId(created["symbol"].as_u64().expect("symbol"));
        let inherited = session.doc.library.iter().find(|item| item.id == symbol).unwrap().clone();
        session.doc.library.retain(|item| item.id != symbol);
        session.doc.resolved_symbols.push(inherited);
        let mut scene = Scene::new("Extended USD");
        scene.extension = Some(SceneExtension { source: SceneSource::Local { scene: 0 }, insertions: Vec::new(), overrides: Vec::new(), usd_views: Vec::new() });
        session.doc.scenes.push(Arc::new(scene));
        session.scene = 1;
        session.doc.rebuild_scene_extensions();
        let path = std::env::temp_dir().join(format!("usd-reference-stage-r197-{}.rgba", std::process::id()));
        let read_stage = |s: &Session| -> Vec<u8> {
            anicraft_doc::evaluate_scene(&s.doc, 1, 0).items.iter().find_map(|item| item.image.as_ref().map(|image| image.rgba.clone())).expect("stage image")
        };
        for (yaw, shade) in [(0.0, 36u8), (45.0, 208u8)] {
            session.execute("usd.set", &json!({"symbol":symbol.0,"values":{"yaw":yaw}})).expect("camera");
            let signature = config(&session, symbol).unwrap().spec.signature().unwrap();
            std::fs::write(&path, vec![shade; 16]).expect("rgba");
            session.execute("usd.cache", &json!({"symbol":symbol.0,"signature":signature,"path":path})).expect("cache");
            assert_eq!(read_stage(&session), vec![shade; 16], "stage must display the latest cached Hydra pixels");
            // A referenced bitmap sharing the Hydra internal ID must never mask
            // the live USD picture. Rendering must use this symbol's own pixels.
            let private_id = config(&session, symbol).unwrap().embedded_image.unwrap().id;
            session.doc.resolved_bitmaps.clear();
            session.doc.resolved_bitmaps.push(Arc::new(Bitmap::from_rgba(private_id, "stale external bitmap", 2, 2, vec![0; 16]).unwrap()));
            assert_eq!(read_stage(&session), vec![shade; 16], "USD pixels override colliding reference bitmap IDs");
            session.doc.resolved_bitmaps.clear();
            assert!(session.doc.bitmaps.is_empty(), "reference USD image stays private");
        }
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn successive_usd_renders_replace_one_embedded_image() {
        let mut s=Session::default();
        let created=s.execute("usd.create",&json!({"scene":"dummy.usd","spec":{"width":2,"height":2}})).expect("create");
        let id=SymbolId(created["symbol"].as_u64().expect("symbol"));
        let signature=config(&s,id).expect("config").spec.signature().expect("signature");
        let path=std::env::temp_dir().join(format!("usd-rerender-{}-{}.rgba",std::process::id(),id.0));
        let mut image_ids=Vec::new();
        for value in [40u8,80,120] {
            std::fs::write(&path,vec![value;16]).expect("write frame");
            s.execute("usd.cache",&json!({"symbol":id.0,"signature":signature,"path":path})).expect("cache");
            assert!(s.doc.bitmaps.is_empty());
            image_ids.push(config(&s,id).expect("config").embedded_image.expect("image").id);
        }
        let _=std::fs::remove_file(path);
        assert!(image_ids.iter().all(|id|*id==image_ids[0]));
        assert_eq!(config(&s,id).expect("config").cache_generation,3);
    }

    #[test]
    fn old_usd_bitmaps_migrate_and_orphans_are_removed() {
        let mut s=Session::default();
        let created=s.execute("usd.create",&json!({"scene":"dummy.usd","spec":{"width":2,"height":2}})).expect("create");
        let id=SymbolId(created["symbol"].as_u64().expect("symbol"));
        let active=BitmapId(s.doc.alloc_id());
        let orphan=BitmapId(s.doc.alloc_id());
        for image_id in [active,orphan] {
            let bitmap=Bitmap::from_rgba(image_id,"USD render",2,2,vec![255;16]).expect("bitmap");
            s.doc.bitmaps.push(Arc::new(bitmap));
        }
        let sym=s.doc.library.iter_mut().find(|sym|sym.id==id).expect("symbol");
        let content=Arc::make_mut(sym);
        let layer=Arc::make_mut(content.timeline.layers.first_mut().expect("layer"));
        let key=Arc::make_mut(layer.keyframes.first_mut().expect("key"));
        let shape=Arc::make_mut(key.elements.first_mut().expect("element"));
        if let ElementKind::Shape(shape)=&mut shape.kind {
            shape.fill=Some(Paint::Bitmap{bitmap:active,repeat:false,matrix:Affine::IDENTITY});
        }
        let encoded=serde_json::to_string(&s.doc).expect("save");
        let mut restored:anicraft_doc::Document=serde_json::from_str(&encoded).expect("open");
        restored.sanitize();
        assert!(restored.bitmaps.is_empty(),"legacy images are not Library resources anymore");
        assert!(restored.symbol(id).and_then(|sym|sym.usd.as_ref()).and_then(|usd|usd.embedded_image.as_ref()).is_some());
        assert!(restored.bitmap(active).is_some(),"the embedded image still renders");
        assert!(restored.bitmap(orphan).is_none(),"unused historical USD images are removed");
    }

    #[test]
    fn usd_camera_key_is_sampled_at_intermediate_frame() {
        let mut s=Session::default();
        let created=s.execute("usd.create",&json!({"scene":"dummy.usd"})).expect("create");
        let id=created["symbol"].as_u64().expect("id");
        s.execute("usd.key.set",&json!({"symbol":id,"at":0,"values":{"yaw":0.0}})).expect("first");
        s.execute("usd.key.set",&json!({"symbol":id,"at":10,"values":{"yaw":90.0}})).expect("second");
        assert_eq!(config(&s,SymbolId(id)).expect("config").spec_at(5).yaw,45.0);
    }

    #[test]
    fn usd_view_keys_follow_standard_timeline_f6_and_clear() {
        let mut s=Session::default();
        let created=s.execute("usd.create",&json!({"scene":"dummy.usd"})).expect("create USD symbol");
        let symbol=SymbolId(created["symbol"].as_u64().expect("symbol"));
        s.execute("timeline.insert_keyframe",&json!({"frame":0})).expect("first F6 key");
        s.execute("timeline.insert_keyframe",&json!({"frame":6})).expect("second F6 key");
        let keys=&config(&s,symbol).expect("USD metadata").view_keys;
        assert!(keys.iter().any(|key|key.at==0),"F6 must key the USD view at frame zero");
        assert!(keys.iter().any(|key|key.at==6),"F6 must key the USD view at frame six");
        s.execute("usd.key.set",&json!({"symbol":symbol.0,"at":6,"values":{"yaw":90.0}})).expect("update a keyed frame");
        assert_eq!(config(&s,symbol).expect("USD metadata").spec_at(6).yaw,90.0);
        s.execute("timeline.clear_keyframe",&json!({"frame":6})).expect("standard keyframe removal");
        let state=config(&s,symbol).expect("USD metadata");
        assert!(!state.view_keys.iter().any(|key|key.at==6),"standard removal must clear the USD camera key");
        assert!(state.view_keys.iter().any(|key|key.at==0),"earlier camera key must remain");
    }

    #[test]
    fn usd_camera_keys_retime_when_timeline_keyframes_are_dragged() {
        let mut s=Session::default();
        let created=s.execute("usd.create",&json!({"scene":"dummy.usd"})).expect("create USD symbol");
        let symbol=SymbolId(created["symbol"].as_u64().expect("symbol"));
        s.execute("timeline.insert_keyframe",&json!({"frame":6})).expect("F6");
        s.execute("usd.key.set",&json!({"symbol":symbol.0,"at":6,"values":{"yaw":90.0}})).expect("update camera");
        s.execute("timeline.move_keyframes",&json!({"from":6,"to":6,"by":2})).expect("drag frame two cells");
        let state=config(&s,symbol).expect("metadata");
        assert!(!state.view_keys.iter().any(|key|key.at==6));
        assert!(state.view_keys.iter().any(|key|key.at==8 && key.view.yaw==90.0));
    }

    #[test]
    fn replacing_usd_resets_every_camera_key_without_losing_usd_frame_animation() {
        let mut session=Session::default();
        let result=session.execute("usd.create",&json!({"scene":"old.usd"})).expect("create");
        let symbol=result["symbol"].as_u64().expect("symbol");
        session.execute("usd.set",&json!({"symbol":symbol,"values":{"yaw":12.0,"pitch":65.0,"roll":13.0,"zoom":2.0,"distance":31.0,"fov":72.0,"target":[8.0,9.0,10.0],"camera":"SomeUsdCamera"}})).expect("settings");
        session.execute("usd.key.set",&json!({"symbol":symbol,"at":0,"values":{"frame":3.0,"yaw":5.0}})).expect("first key");
        session.execute("usd.key.set",&json!({"symbol":symbol,"at":10,"values":{"frame":22.0,"yaw":75.0}})).expect("second key");
        session.execute("usd.replace_scene",&json!({"symbol":symbol,"scene":"new.usd"})).expect("replace");
        let state=config(&session,SymbolId(symbol)).expect("new source");
        let defaults=UsdHydraSpec::default();
        assert_eq!(state.spec.scene,"new.usd");
        assert_eq!(state.spec.yaw,defaults.yaw);
        assert_eq!(state.spec.pitch,defaults.pitch);
        assert_eq!(state.spec.roll,defaults.roll);
        assert_eq!(state.spec.zoom,defaults.zoom);
        assert_eq!(state.spec.distance,defaults.distance);
        assert_eq!(state.spec.target,defaults.target);
        assert_eq!(state.spec.fov,defaults.fov);
        assert_eq!(state.spec.camera,defaults.camera);
        assert!(state.spec.frame_scene);
        assert_eq!(state.view_keys.len(),2);
        assert_eq!(state.view_keys[0].view.frame,3.0);
        assert_eq!(state.view_keys[1].view.frame,22.0);
        assert!(state.view_keys.iter().all(|key|key.view.frame_scene && key.view.yaw==defaults.yaw && key.view.target==defaults.target));
    }

    #[test]
    fn stale_hydra_image_never_replaces_the_latest_cache() {
        let mut s=Session::default();
        let created=s.execute("usd.create",&json!({"scene":"dummy.usd"})).expect("create");
        let symbol=created["symbol"].as_u64().expect("id");
        let old=config(&s,SymbolId(symbol)).expect("metadata").spec.signature().expect("signature");
        s.execute("usd.set",&json!({"symbol":symbol,"values":{"yaw":40.0}})).expect("set camera");
        let e=s.execute("usd.cache",&json!({"symbol":symbol,"signature":old,"path":"nonexistent.rgba"})).expect_err("stale cache blocked");
        assert!(e.to_string().contains("stale"));
    }
}
