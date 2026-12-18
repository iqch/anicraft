use crate::{ColorEffect, Document, ElementKind, LayerId, NativeOwner, SymbolKind, evaluate_shown};
use anicraft_geom::Affine;
use craft_nurbs::{ControlPoint, CurveFile, NurbsPath, geom::Point, model::{Appearance, Curve}};
use serde_json::{Map, Value, json};
use std::collections::HashSet;

pub const POINTS_KEY: &str = "geometry:points";
pub const FRAMES_KEY: &str = "geometry:frames";
pub const CURVES_KEY: &str = "geometry:curves";

fn requested<'a>(fields: &'a Value, key: &str) -> Option<Vec<&'a str>> {
    fields.get(key)?.as_array().map(|array| array.iter().filter_map(Value::as_str).collect())
}

fn target<'a>(timeline: &'a crate::Timeline, current_layer: LayerId, name: &'a str) -> Option<(&'a crate::Layer, &'a str)> {
    let mut matches: Vec<_> = timeline.layers.iter().filter_map(|layer| {
        let suffix = name.strip_prefix(layer.name.as_str())?.strip_prefix('.')?;
        (!suffix.is_empty()).then_some((layer.as_ref(), suffix))
    }).collect();
    matches.sort_by_key(|(layer, _)| std::cmp::Reverse(layer.name.len()));
    if let Some((layer, clip)) = matches.first().copied() {
        if matches.get(1).is_some_and(|(next, _)| next.name.len() == layer.name.len()) { return None; }
        return Some((layer, clip));
    }
    Some((timeline.layer(current_layer)?, name))
}

/// A named MovieClip at the current evaluated frame. The tint is authored on
/// that clip instance (not on its symbol definition): it is an optional colour
/// payload for a point, independent of the visual tint blend in the Stage.
fn clip_pose(doc: &Document, timeline: &crate::Timeline, current_layer: LayerId, frame: u32, name: &str) -> Option<(Affine, Option<[f32; 4]>)> {
    let (layer, clip_name) = target(timeline, current_layer, name)?;
    let shown = layer.display_clock(frame)?;
    let (_, elements) = evaluate_shown(layer, shown, None, doc.stage.fps)?;
    let mut clips = elements.iter().filter(|element| element.name == clip_name && match &element.kind {
        ElementKind::Symbol { symbol, .. } => doc.symbol(*symbol).is_some_and(|symbol| symbol.kind == SymbolKind::MovieClip),
        _ => false,
    });
    let element = clips.next()?;
    if clips.next().is_some() { return None; }
    let world = timeline.rig_space(layer.id, frame, doc.stage.fps).mul(&element.transform);
    if !world.is_finite() { return None; }
    let tint = match element.color.sanitized() {
        ColorEffect::Tint { color, amount } => Some([color.r, color.g, color.b, amount]),
        _ => None,
    };
    Some((world, tint))
}

pub fn resolve_composecraft_geometry_context(doc: &Document, layer: LayerId, frame: u32, fields: &Value) -> Result<Value, String> {
    let timeline = doc.fx_evaluation_timeline(layer).ok_or("FX source layer is missing")?;
    resolve_geometry_on_timeline(doc, timeline, layer, frame, fields)
}

/// Resolve on the effective timeline of the selected scene. Extended scenes
/// can reuse an inherited layer ID in multiple timelines: searching globally
/// would incorrectly select the first (usually base) scene's MovieClip pose.
pub fn resolve_composecraft_geometry_context_for_scene(doc: &Document, scene: usize, layer: LayerId, frame: u32, fields: &Value) -> Result<Value, String> {
    let timeline = doc.timeline(scene);
    if timeline.layer(layer).is_none() { return resolve_composecraft_geometry_context(doc, layer, frame, fields); }
    resolve_geometry_on_timeline(doc, timeline, layer, frame, fields)
}

fn resolve_geometry_on_timeline(doc: &Document, timeline: &crate::Timeline, layer: LayerId, frame: u32, fields: &Value) -> Result<Value, String> {
    crate::validate_composecraft_context(fields)?;
    let mut resolved = fields.as_object().cloned().ok_or("Context must be an object")?;
    let mut missing = Map::new();
    for (key, matrix) in [(POINTS_KEY, false), (FRAMES_KEY, true)] {
        let Some(names) = requested(fields, key) else { continue; };
        let mut entries = Map::new();
        let mut absent = Vec::new();
        for name in names {
            let pose = clip_pose(doc, timeline, layer, frame, name);
            if pose.is_none() { absent.push(name.to_owned()); }
            let (transform, tint) = pose.unwrap_or((Affine::IDENTITY, None));
            let [a, b, c, d, tx, ty] = transform.m;
            let value = if matrix {
                json!([[a, c, tx], [b, d, ty], [0.0, 0.0, 1.0]])
            } else if absent.last().is_some_and(|missing| missing == name) {
                json!([0.0, 0.0])
            } else if let Some([red, green, blue, amount]) = tint {
                // The first two fields remain x/y for existing bindings. CORE's
                // ExternalSource interprets six fields as a PointRgba channel.
                json!([tx, ty, red, green, blue, amount])
            } else {
                json!([tx, ty])
            };
            entries.insert(name.to_owned(), value);
        }
        resolved.insert(key.to_owned(), Value::Object(entries));
        if !absent.is_empty() { missing.insert(key.to_owned(), json!(absent)); }
    }
    if !missing.is_empty() { resolved.insert("geometry:missing".into(), Value::Object(missing)); }
    Ok(Value::Object(resolved))
}

fn fallback_curve(name: &str) -> Result<CurveFile, String> {
    let points = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let path = NurbsPath::with_topology(points.into_iter().map(|[x, y]| ControlPoint::new(Point::new(x, y), 1.0)).collect(), Vec::new(), true).map_err(|error| error.to_string())?;
    let mut file = CurveFile::new(Curve { path, xf: craft_nurbs::geom::Affine::IDENTITY, appearance: Appearance::default(), colored: None, opacity: 1.0, visible: true });
    if let Some(root) = file.curves.iter_mut().find(|record| record.id == file.root) { root.name = name.to_owned(); }
    file.validate().map_err(|error| error.to_string())?;
    Ok(file)
}

pub fn composecraft_curve_files(doc: &Document, layer_id: LayerId, fx: u64, frame: f32, fields: &Value) -> Result<Vec<CurveFile>, String> {
    let Some(names) = requested(fields, CURVES_KEY) else { return doc.fx_curve_files(layer_id, fx, frame); };
    let timeline = doc.fx_evaluation_timeline(layer_id).ok_or("FX source layer is missing")?;
    let tick = (frame.floor() as u32).saturating_sub(1);
    let routes = doc.native_route_snapshots(layer_id, fx, frame)?;
    let routed: HashSet<u64> = routes.iter().map(|route| route.source).collect();
    let mut available: Vec<(NativeOwner, String, CurveFile)> = Vec::new();
    // Explicit selectors may address geometry on another layer in the same scene;
    // no implicit cross-scene access or symbol-instance guessing is performed.
    for object in doc.native_objects_iter().filter(|object| !routed.contains(&object.id)) {
        let NativeOwner::Layer(source_id) = object.owner else { continue; };
        let Some(source_layer) = timeline.layer(source_id) else { continue; };
        let local_tick = source_layer.display_clock(tick).unwrap_or(tick);
        if object.keyed && !source_layer.keyframe_at(local_tick).is_some_and(|key| key.native_ids.contains(&object.id)) { continue; }
        let (state, mut file) = object.sampled(frame, None)?;
        if !state.visible || state.opacity <= 0.0 { continue; }
        crate::native_motion::apply_bone_anchors(&mut file, &state, doc, timeline, tick)?;
        doc.hide_transient_debris(object.id,&mut file);
        let m = timeline.rig_space(source_id, tick, doc.stage.fps).mul(&state.transform).m;
        let transform = craft_nurbs::geom::Affine::new([m[0] as f64, m[1] as f64, m[2] as f64, m[3] as f64, m[4] as f64, m[5] as f64]);
        for curve in &mut file.curves { curve.curve.xf = transform * curve.curve.xf; }
        file.validate().map_err(|error| error.to_string())?;
        available.push((object.owner, object.name_at(frame.floor() as u32).to_owned(), file));
    }
    for routed in routes {
        let object = doc.native_object(routed.source).ok_or("routed geometry disappeared")?;
        available.push((object.owner, object.name_at(frame.floor() as u32).to_owned(), routed.file));
    }
    let mut selected = Vec::with_capacity(names.len());
    for request in names {
        let (owner, name) = target(timeline, layer_id, request).map_or((None, request), |(layer, suffix)| (Some(NativeOwner::Layer(layer.id)), suffix));
        let mut matches = available.iter().filter(|(source_owner, curve_name, file)| {
            let matching_name = curve_name == name || file.curves.iter().any(|curve| curve.id == file.root && curve.name == name);
            matching_name && owner.is_none_or(|owner| owner == *source_owner)
        });
        let result = matches.next();
        if matches.next().is_some() { selected.push(fallback_curve(request)?); }
        else if let Some((_, _, file)) = result { selected.push(file.clone()); }
        else { selected.push(fallback_curve(request)?); }
    }
    if selected.len() > 1024 { return Err("FX has more than 1024 native curve sources".into()); }
    Ok(selected)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_and_layer_qualified_movieclip_names_are_independent() {
        use crate::{ColorEffect, Element, ElementId, Layer, LoopMode, MovieClipTiming, Symbol, SymbolId, Timeline};
        use std::sync::Arc;
        let mut doc = Document::default();
        let sid = SymbolId(997);
        doc.library.push(Arc::new(Symbol { description: String::new(),
            id: sid, name: "Locator".into(), kind: SymbolKind::MovieClip,
            linkage: None, scale_grid: None, scale_grid_kept: None, usd: None,
            timeline: Timeline { layers: vec![Arc::new(Layer::new(LayerId(999), "Shape"))] },
        }));
        let make = |id, x, y| Arc::new(Element {
            id: ElementId(id), name: "Hand".into(), transform: Affine::translate(x, y),
            color: ColorEffect::default(),
            kind: ElementKind::Symbol {
                symbol: sid, loop_mode: LoopMode::Loop, first_frame: 0,
                playback: MovieClipTiming::default(), blend: Default::default(),
                filters: Vec::new(), events: Vec::new(), pivot: None,
            },
        });
        let own = doc.timeline(0).layers[0].id;
        {
            let own_layer = doc.timeline_mut(0).layer_mut(own).unwrap();
            own_layer.name = "Drawing".into();
            own_layer.keyframe_mut(0).unwrap().elements.push(make(100, 13.0, 18.0));
        }
        let mut other = Layer::new(LayerId(998), "Controls");
        other.keyframe_mut(0).unwrap().elements.push(make(101, 71.0, 33.0));
        doc.timeline_mut(0).layers.push(Arc::new(other));
        let fields = json!({
            "geometry:points": ["Hand", "Controls.Hand"],
            "geometry:frames": ["Controls.Hand"]
        });
        let evaluated = resolve_composecraft_geometry_context(&doc, own, 0, &fields).unwrap();
        assert_eq!(evaluated[POINTS_KEY]["Hand"], json!([13.0, 18.0]));
        assert_eq!(evaluated[POINTS_KEY]["Controls.Hand"], json!([71.0, 33.0]));
        assert_eq!(evaluated[FRAMES_KEY]["Controls.Hand"][0][2], 71.0);
        assert_eq!(evaluated[FRAMES_KEY]["Controls.Hand"][1][2], 33.0);
    }

    #[test]
    fn qualified_movieclip_uses_selected_extended_scene_not_first_reused_layer_id() {
        use crate::{ColorEffect, Element, ElementId, Layer, LoopMode, MovieClipTiming, Scene, Symbol, SymbolId, Timeline};
        use std::sync::Arc;
        let mut doc = Document::default();
        let sid = SymbolId(123456);
        doc.library.push(Arc::new(Symbol { description: String::new(),
            id: sid, name: "Locator".into(), kind: SymbolKind::MovieClip,
            linkage: None, scale_grid: None, scale_grid_kept: None, usd: None,
            timeline: Timeline { layers: vec![Arc::new(Layer::new(LayerId(999999), "Shape"))] },
        }));
        let target_id = doc.timeline(0).layers[0].id;
        let make_scene = |x: f32, element_id: u64| {
            let mut target = Layer::new(target_id, "Layer 4");
            target.name = "Layer 4".into();
            let mut obj = Layer::new(LayerId(element_id + 100), "OBJ");
            obj.keyframe_mut(0).unwrap().elements.push(Arc::new(Element {
                id: ElementId(element_id), name: "emitter".into(), transform: Affine::translate(x, 23.0),
                color: ColorEffect::default(), kind: ElementKind::Symbol {
                    symbol: sid, loop_mode: LoopMode::Loop, first_frame: 0,
                    playback: MovieClipTiming::default(), blend: Default::default(),
                    filters: Vec::new(), events: Vec::new(), pivot: None,
                },
            }));
            Timeline { layers: vec![Arc::new(target), Arc::new(obj)] }
        };
        Arc::make_mut(&mut doc.scenes[0]).resolved_timeline = Some(make_scene(11.0, 201));
        doc.scenes.push(Arc::new(Scene::new("LOCALIZED")));
        Arc::make_mut(&mut doc.scenes[1]).resolved_timeline = Some(make_scene(93.0, 202));
        let selected = json!({"geometry:points": ["OBJ.emitter"]});
        let evaluated = resolve_composecraft_geometry_context_for_scene(&doc, 1, target_id, 0, &selected).unwrap();
        assert_eq!(evaluated[POINTS_KEY]["OBJ.emitter"], json!([93.0, 23.0]));
        assert!(evaluated.get("geometry:missing").is_none());
    }

    #[test]
    fn movieclip_tint_becomes_colored_point_and_amount_becomes_alpha() {
        use crate::{ColorEffect, Element, ElementId, Layer, LoopMode, MovieClipTiming, Rgba, Symbol, SymbolId, Timeline};
        use std::sync::Arc;
        let mut doc = Document::default();
        let symbol = SymbolId(987654);
        doc.library.push(Arc::new(Symbol { description: String::new(),
            id: symbol, name: "Emitter".into(), kind: SymbolKind::MovieClip,
            linkage: None, scale_grid: None, scale_grid_kept: None, usd: None,
            timeline: Timeline { layers: vec![Arc::new(Layer::new(LayerId(987655), "Content"))] },
        }));
        let current = doc.timeline(0).layers[0].id;
        let instance = |id: u64, name: &str, color| Arc::new(Element {
            id: ElementId(id), name: name.into(), transform: Affine::translate(11.0, 22.0), color,
            kind: ElementKind::Symbol {
                symbol, loop_mode: LoopMode::Loop, first_frame: 0,
                playback: MovieClipTiming::default(), blend: Default::default(),
                filters: Vec::new(), events: Vec::new(), pivot: None,
            },
        });
        let mut source = Layer::new(LayerId(987656), "OBJ");
        source.keyframe_mut(0).unwrap().elements.push(instance(1000, "emitter", ColorEffect::Tint { color: Rgba::new(0.8, 0.2, 0.1, 1.0), amount: 0.35 }));
        source.keyframe_mut(0).unwrap().elements.push(instance(1001, "plain", ColorEffect::None));
        doc.timeline_mut(0).layers.push(Arc::new(source));
        let fields = json!({ "geometry:points": ["OBJ.emitter", "OBJ.plain"], "geometry:frames": ["OBJ.emitter"] });
        let resolved = resolve_composecraft_geometry_context(&doc, current, 0, &fields).unwrap();
        let colored = resolved[POINTS_KEY]["OBJ.emitter"].as_array().unwrap();
        assert_eq!(colored.len(), 6);
        for (actual, expected) in colored.iter().zip([11.0, 22.0, 0.8, 0.2, 0.1, 0.35]) {
            assert!((actual.as_f64().unwrap() - expected).abs() < 1.0e-5);
        }
        assert_eq!(resolved[POINTS_KEY]["OBJ.plain"], json!([11.0, 22.0]));
        assert_eq!(resolved[FRAMES_KEY]["OBJ.emitter"][0][2], json!(11.0));
        assert!(resolved.get("geometry:missing").is_none());
    }

    #[test]
    fn missing_clip_and_curve_produce_stable_typed_defaults() {
        let doc = Document::default();
        let layer = doc.timeline(0).layers[0].id;
        let fields = json!({"geometry:points": ["Missing"], "geometry:frames": ["Missing"], "geometry:curves": ["Missing"]});
        let resolved = resolve_composecraft_geometry_context(&doc, layer, 17, &fields).unwrap();
        assert_eq!(resolved[POINTS_KEY]["Missing"], json!([0.0, 0.0]));
        assert_eq!(resolved[FRAMES_KEY]["Missing"], json!([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]));
        assert_eq!(fields[POINTS_KEY][0], "Missing");
        let files = composecraft_curve_files(&doc, layer, 99, 18.0, &fields).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].curves.iter().find(|curve| curve.id == files[0].root).unwrap().name, "Missing");
    }
}
