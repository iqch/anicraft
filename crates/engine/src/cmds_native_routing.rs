//! Undoable routing of typed native curves into existing Composition Layer FX instances.
//! No extra layers, graph ownership or ComposeCraft application process are created.
use crate::{CommandSpec, EngineError, Result, Session};
use crate::params::{opt_u64, opt_f32};
use anicraft_doc::{LayerId, NativeRoute, NativeRouteMode, NativeRouteSpace};
use serde_json::{json, Value};

pub fn specs() -> Vec<CommandSpec> {
    let c = |id, label, params, mutates, run| CommandSpec { id, label, menu: "", shortcut: None, params, mutates, run };
    vec![
        c("native.route.add", "Route Native Geometry", "{source, destination_layer, destination_fx, component?, mode?, space?, enabled?, include_hidden?, instance?}; mode defaults to project/layer policy", true, add as crate::RunFn),
        c("native.route.set", "Edit Native Route", "{route, source?, destination_layer?, destination_fx?, component?, mode?, space?, enabled?, include_hidden?, instance?}", true, set),
        c("native.route.remove", "Remove Native Route", "{route}; removes one routing link without changing its source", true, remove),
        c("native.route.list", "List Native Routes", "{}; project policy, owner overrides and typed destinations", false, list),
        c("native.route.snapshot", "Evaluate Native Input", "{destination_layer, destination_fx, frame:1-based float}; tagged frame-scoped CurveFiles without mutation", false, snapshot),
        c("native.route.default", "Set Native Routing Policy", "{mode:'ignore'|'colored_geometry'|'mask'|'path_guide'|'region_roi'|'raster_on_path'|'debris_source', owner?:id}; sets project default or per owner", true, policy),
    ]
}

fn required(p: &Value, key: &str) -> Result<u64> {
    opt_u64(p, key)?.filter(|id| *id > 0).ok_or_else(|| EngineError::Param(format!("'{key}' must be nonzero")))
}
fn field<T: serde::de::DeserializeOwned>(p: &Value, key: &str) -> Result<Option<T>> {
    p.get(key).map(|value| serde_json::from_value::<T>(value.clone()).map_err(|error| EngineError::Param(format!("native route {key}: {error}")))).transpose()
}
fn route_from(p: &Value, id: u64) -> Result<NativeRoute> {
    let mode = field::<NativeRouteMode>(p, "mode")?;
    Ok(NativeRoute {
        id,
        source: required(p, "source")?,
        destination_layer: LayerId(required(p, "destination_layer")?),
        destination_fx: required(p, "destination_fx")?,
        component: opt_u64(p, "component")?,
        mode,
        space: field::<NativeRouteSpace>(p, "space")?.unwrap_or_default(),
        enabled: field::<bool>(p, "enabled")?.unwrap_or(true),
        include_hidden: field::<bool>(p, "include_hidden")?.unwrap_or(false),
        instance: opt_u64(p, "instance")?,
    })
}
fn add(s: &mut Session, p: &Value) -> Result<Value> {
    let id = s.doc.next_id.max(1);
    let route = route_from(p, id)?;
    s.doc.native_routing.routes.push(route);
    s.doc.validate_native_routing().map_err(EngineError::Param)?;
    let stable = s.doc.alloc_id();
    if let Some(last) = s.doc.native_routing.routes.last_mut() { last.id = stable; }
    Ok(json!({"route":stable}))
}
fn set(s: &mut Session, p: &Value) -> Result<Value> {
    let id = required(p, "route")?;
    let route = s.doc.native_routing.routes.iter_mut().find(|r| r.id == id).ok_or_else(|| EngineError::State(format!("native route {id} not found")))?;
    if let Some(source) = opt_u64(p, "source")? { route.source = source; }
    if let Some(dest) = opt_u64(p, "destination_layer")? { route.destination_layer = LayerId(dest); }
    if let Some(fx) = opt_u64(p, "destination_fx")? { route.destination_fx = fx; }
    if let Some(value) = p.get("component") { route.component = if value.is_null() { None } else { field::<u64>(p, "component")? }; }
    if let Some(value) = p.get("mode") { route.mode = if value.is_null() { None } else { field::<NativeRouteMode>(p, "mode")? }; }
    if let Some(space) = field::<NativeRouteSpace>(p, "space")? { route.space = space; }
    if let Some(enabled) = field::<bool>(p, "enabled")? { route.enabled = enabled; }
    if let Some(hidden) = field::<bool>(p, "include_hidden")? { route.include_hidden = hidden; }
    if let Some(value) = p.get("instance") { route.instance = if value.is_null() { None } else { field::<u64>(p, "instance")? }; }
    s.doc.validate_native_routing().map_err(EngineError::Param)?;
    Ok(json!({"route":id,"changed":true}))
}
fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    let id = required(p, "route")?;
    let count = s.doc.native_routing.routes.len();
    s.doc.native_routing.routes.retain(|route| route.id != id);
    if count == s.doc.native_routing.routes.len() { return Err(EngineError::State(format!("native route {id} not found"))); }
    Ok(json!({"removed":id}))
}
fn list(s: &mut Session, _p: &Value) -> Result<Value> { Ok(json!({"routing":s.doc.native_routing})) }
fn snapshot(s: &mut Session, p: &Value) -> Result<Value> {
    let dest = LayerId(required(p, "destination_layer")?);
    let fx = required(p, "destination_fx")?;
    let frame = opt_f32(p, "frame")?.ok_or_else(|| EngineError::Param("frame must be specified as one-based frame number".into()))?;
    let values: Vec<_> = s.doc.native_route_snapshots(dest, fx, frame).map_err(EngineError::Param)?.into_iter().map(|input| {
        json!({"route":input.route,"source":input.source,"mode":input.mode,"space":input.space,"representation":input.representation,"curve_file":input.file})
    }).collect();
    Ok(json!({"frame":frame,"inputs":values}))
}
fn policy(s: &mut Session, p: &Value) -> Result<Value> {
    let mode = field::<NativeRouteMode>(p, "mode")?.ok_or_else(|| EngineError::Param("mode required".into()))?;
    if let Some(owner) = opt_u64(p, "owner")? {
        if owner == 0 { return Err(EngineError::Param("owner ID must be positive".into())); }
        if mode == NativeRouteMode::Ignore { s.doc.native_routing.owner_overrides.remove(&owner); }
        else { s.doc.native_routing.owner_overrides.insert(owner, mode); }
    } else { s.doc.native_routing.project_default = mode; }
    s.doc.validate_native_routing().map_err(EngineError::Param)?;
    Ok(json!({"routing":s.doc.native_routing}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use anicraft_doc::{Document, LayerFx, COMPOSECRAFT_FX_PACKAGE};
    use std::sync::Arc;

    fn session() -> (Session, u64, u64) {
        let mut s = Session::new(Document::default());
        let layer = s.doc.scenes[0].timeline.layers[0].id.0;
        let fx = s.doc.alloc_id();
        let entry = Arc::make_mut(&mut s.doc.timeline_mut(0).layers[0]);
        entry.fx_stack.push(LayerFx { instance_id: fx, package: COMPOSECRAFT_FX_PACKAGE.into(), enabled: true, parameters: Default::default() });
        (s, layer, fx)
    }

    #[test]
    fn scene_movieclip_routes_use_copied_geometry_and_layers() {
        let (mut s, layer, fx) = session();
        let source = s.execute("native.create_curve", &json!({"layer":layer,"x0":0.0,"y0":0.0,"x1":75.0,"y1":25.0})).unwrap()["native"].as_u64().unwrap();
        s.execute("native.route.add", &json!({"source":source,"destination_layer":layer,"destination_fx":fx,"mode":"colored_geometry"})).unwrap();
        let original = s.doc.native_routing.routes[0].clone();
        let scene = s.doc.scenes[0].clone();
        let clip = s.execute("scene.copy_to_movieclip", &json!({})).unwrap()["symbol"].as_u64().unwrap();
        let copied_layer = s.doc.symbol(anicraft_doc::SymbolId(clip)).unwrap().timeline.layers[0].id;
        assert_eq!(s.doc.scenes[0], scene);
        assert_eq!(s.doc.native_routing.routes[0], original);
        let copied = &s.doc.native_routing.routes[1];
        assert_ne!(copied.id, original.id);
        assert_ne!(copied.source, source);
        assert_eq!(copied.destination_layer, copied_layer);
        assert_eq!(copied.destination_fx, fx);
        assert_eq!(s.doc.native_object(copied.source).unwrap().owner, anicraft_doc::NativeOwner::Layer(copied_layer));
        s.doc.validate_native_routing().unwrap();
        s.undo().unwrap();
        assert_eq!(s.doc.native_routing.routes, vec![original]);
    }

    #[test]
    fn live_native_route_round_trips_as_version_seven_and_preserves_source() {
        let (mut s, layer, fx) = session();
        let result = s.execute("native.create_curve", &json!({"layer":layer,"x0":0.0,"y0":0.0,"x1":75.0,"y1":25.0})).expect("create");
        let source = result["native"].as_u64().unwrap();
        let authored = s.doc.native_object(source).unwrap().curve_file.clone();
        let route = s.execute("native.route.add", &json!({"source":source,"destination_layer":layer,"destination_fx":fx,"mode":"colored_geometry","space":"local"})).expect("route")["route"].as_u64().unwrap();
        assert_eq!(crate::format::version_for(&s.doc), 7);
        let output = s.execute("native.route.snapshot", &json!({"destination_layer":layer,"destination_fx":fx,"frame":1.5})).expect("snapshot");
        assert_eq!(output["inputs"].as_array().unwrap().len(), 1);
        assert_eq!(output["inputs"][0]["route"], route);
        assert_eq!(output["inputs"][0]["curve_file"], authored);
        assert_eq!(s.doc.native_object(source).unwrap().curve_file, authored);
        let saved = crate::format::to_json(&s.doc).expect("save");
        let loaded = crate::format::from_json(&saved).expect("reopen");
        assert_eq!(loaded.native_routing.routes.len(), 1);
        assert_eq!(loaded.native_object(source).unwrap().curve_file, authored);
        s.execute("native.route.remove", &json!({"route":route})).expect("remove");
        assert!(s.doc.native_routing.routes.is_empty());
        s.undo().expect("undo");
        assert_eq!(s.doc.native_routing.routes[0].id, route);
    }

    #[test]
    fn invalid_route_cannot_mutate_document_and_hidden_sources_can_opt_in() {
        let (mut s, layer, fx) = session();
        assert!(s.execute("native.route.add", &json!({"source":999,"destination_layer":layer,"destination_fx":fx,"mode":"colored_geometry"})).is_err());
        assert!(s.doc.native_routing.routes.is_empty());
        s.execute("native.route.default", &json!({"mode":"colored_geometry"})).expect("policy");
        assert_eq!(s.doc.native_routing.project_default, NativeRouteMode::ColoredGeometry);
        let encoded = crate::format::to_json(&s.doc).expect("serialize");
        assert_eq!(crate::format::version_for(&crate::format::from_json(&encoded).expect("reopen")), 7);
        s.undo().expect("undo policy");
        assert!(s.doc.native_routing.is_empty());
    }
}
