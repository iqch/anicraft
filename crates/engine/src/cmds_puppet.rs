//! Puppet phase discovery. Stable IDs remain the binding addresses; labels are aliases.
//! This is a read-only foundation for future exposed parameters, not an expression engine.
use crate::{CommandSpec, EngineError, Result, Session};
use crate::params::{opt_u32, opt_u64};
use anicraft_doc::{ElementKind, NativeOwner, SymbolId, SymbolKind};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub fn specs() -> Vec<CommandSpec> {
    let c = |id, label, params, run| CommandSpec { id, label, menu: "", shortcut: None, params, mutates: false, run };
    vec![
        c("puppet.phases", "Puppet Phases", "{symbol:id} → {phases:[{frame,name}]} including Start at frame 0 and named authored keyframes", phases),
        c("puppet.inspect", "Puppet Phase Objects", "{symbol:id,phase?:u32} → {phase,targets:[{id,name,kind,properties,...}]}; direct named and unnamed children visible in one phase; read-only discovery, not live bindings", inspect),
    ]
}

fn definition<'a>(s: &'a Session, p: &Value) -> Result<&'a anicraft_doc::Symbol> {
    let id = opt_u64(p, "symbol")?.filter(|id| *id != 0).ok_or_else(|| EngineError::Param("symbol ID required".into()))?;
    let symbol = s.doc.symbol(SymbolId(id)).ok_or_else(|| EngineError::State("Puppet symbol not found".into()))?;
    if symbol.kind != SymbolKind::MovieClip { return Err(EngineError::State("Puppet phases require a MovieClip symbol".into())); }
    Ok(symbol)
}

fn named_phases(symbol: &anicraft_doc::Symbol) -> BTreeMap<u32, String> {
    let mut result = BTreeMap::from([(0, String::from("Start"))]);
    for layer in &symbol.timeline.layers {
        for key in &layer.keyframes {
            if !key.label.trim().is_empty() && key.start < symbol.timeline.frame_count() {
                result.entry(key.start).or_insert_with(|| key.label.clone());
                if key.start == 0 { result.insert(0, key.label.clone()); }
            }
        }
    }
    result
}

fn phases(s: &mut Session, p: &Value) -> Result<Value> {
    let symbol = definition(s, p)?;
    let list: Vec<_> = named_phases(symbol).into_iter().map(|(frame,name)| json!({"frame":frame,"name":name})).collect();
    Ok(json!({"symbol":symbol.id.0,"phases":list}))
}

fn inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let symbol = definition(s, p)?;
    let frame = opt_u32(p, "phase")?.unwrap_or(0);
    let max = symbol.timeline.frame_count().max(1);
    if frame >= max { return Err(EngineError::Param(format!("Puppet phase {frame} is outside symbol timeline [0, {})", max))); }
    let mut labels = named_phases(symbol);
    let label = labels.remove(&frame);
    let mut targets = Vec::new();
    for layer in &symbol.timeline.layers {
        let Some(key) = layer.keyframe_at(frame) else { continue };
        for element in &key.elements {
            let kind = match &element.kind {
                ElementKind::Symbol { .. } => "symbol",
                ElementKind::Shape(_) => "shape",
                ElementKind::Text(_) => "text",
                ElementKind::Group { .. } => "group",
                ElementKind::Camera => "camera",
            };
            targets.push(json!({"id":element.id.0,"name":element.name,"layer":layer.id.0,"kind":kind,
                "properties":["position.x","position.y","rotation","scale.x","scale.y","alpha"], "available":true}));
        }
        for object in s.doc.native_objects.iter().filter(|obj| obj.owner == NativeOwner::Layer(layer.id) && (!obj.keyed || key.native_ids.contains(&obj.id))) {
            native_targets(&mut targets, object);
        }
    }
    for object in s.doc.native_objects.iter().filter(|obj| obj.owner == NativeOwner::Symbol(symbol.id)) {
        native_targets(&mut targets, object);
    }
    Ok(json!({"symbol":symbol.id.0,"phase":frame,"name":label.unwrap_or_else(|| format!("{frame}")),"targets":targets}))
}

fn native_targets(targets: &mut Vec<Value>, object: &anicraft_doc::NativeNurbsObject) {
    if let Some(curves) = object.curve_file.get("curves").and_then(Value::as_array) {
        for curve in curves {
            let Some(id) = curve.get("id").and_then(Value::as_u64) else { continue };
            let name = curve.get("name").and_then(Value::as_str).unwrap_or("");
            targets.push(json!({"id":object.id,"curve":id,"name":name,"kind":"nurbs_curve","available":true,
                "properties":["position.x","position.y","opacity","control[*].x","control[*].y","control[*].weight","control[*].rgba"]}));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anicraft_doc::{ColorEffect, Document, Element, ElementId, Keyframe, Layer, LayerId, Symbol, SymbolId, Timeline};
    use anicraft_geom::Affine;
    use std::sync::Arc;

    #[test]
    fn phase_inspection_allows_different_named_children() {
        let mut doc = Document::default();
        let symbol_id = SymbolId(doc.alloc_id());
        let mut layer = Layer::new(LayerId(doc.alloc_id()), "Controller");
        let named = |id: u64, name: &str| Arc::new(Element { id: ElementId(id), name: name.to_string(), transform: Affine::IDENTITY,
            color: ColorEffect::default(), kind: ElementKind::Group { members: Timeline::default() } });
        let mut rest = Keyframe::new(0, 1);
        rest.elements.push(named(doc.alloc_id(), "jaw"));
        let mut smile = Keyframe::new(1, 1);
        smile.label = "Smile".to_string();
        smile.elements.push(named(doc.alloc_id(), "eye"));
        layer.keyframes = vec![Arc::new(rest), Arc::new(smile)];
        doc.library.push(Arc::new(Symbol { usd: None,  id: symbol_id, name: "Face".into(), kind: SymbolKind::MovieClip,
            linkage: None, scale_grid: None, scale_grid_kept: None, timeline: Timeline { layers: vec![Arc::new(layer)] } }));
        let mut session = Session::new(doc);
        let first = session.execute("puppet.inspect", &json!({"symbol":symbol_id.0,"phase":0})).expect("rest phase");
        let next = session.execute("puppet.inspect", &json!({"symbol":symbol_id.0,"phase":1})).expect("smile phase");
        assert_eq!(first["targets"][0]["name"], "jaw");
        assert_eq!(next["targets"][0]["name"], "eye");
        assert!(first["targets"].as_array().unwrap().iter().all(|e| e["name"] != "eye"));
        assert_eq!(next["name"], "Smile");
        let catalog = session.execute("puppet.phases", &json!({"symbol":symbol_id.0})).expect("phase catalog");
        assert_eq!(catalog["phases"][1]["name"], "Smile");
    }
}
