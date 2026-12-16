//! Shared, frame-scoped addressable names for MovieClip instances and native curves.
//! The geometry keeps stable numeric IDs; names are presentation/binding aliases.
use anicraft_doc::{Document, ElementId, ElementKind, NativeOwner, SymbolKind, Timeline};

pub(crate) fn timeline_of(doc: &Document, owner: NativeOwner) -> Option<&Timeline> {
    match owner {
        NativeOwner::Symbol(id) => doc.symbol(id).map(|symbol| &symbol.timeline),
        NativeOwner::Layer(id) => doc.scenes.iter().find(|scene| scene.timeline.layer(id).is_some()).map(|scene| &scene.timeline)
            .or_else(|| doc.library.iter().find(|symbol| symbol.timeline.layer(id).is_some()).map(|symbol| &symbol.timeline)),
    }
}

/// Name collisions are evaluated among the objects visible in one authored frame.
/// An older document can contain conflicts: commands refuse new ones, but do not rewrite
/// old authored names or NURBS topology without an explicit user operation.
pub(crate) fn taken(doc: &Document, timeline: &Timeline, frame: u32, name: &str, except_element: Option<ElementId>, except_curve: Option<(u64, u64)>) -> bool {
    if name.trim().is_empty() { return false; }
    for layer in &timeline.layers {
        let Some(keyframe) = layer.keyframe_at(frame) else { continue };
        for element in &keyframe.elements {
            if Some(element.id) == except_element { continue; }
            if let ElementKind::Symbol { symbol, .. } = &element.kind {
                if doc.symbol(*symbol).is_some_and(|symbol| symbol.kind == SymbolKind::MovieClip)
                    && !element.name.is_empty() && element.name.eq_ignore_ascii_case(name) { return true; }
            }
        }
        for object in doc.native_objects.iter().filter(|object| object.owner == NativeOwner::Layer(layer.id) && (!object.keyed || keyframe.native_ids.contains(&object.id))) {
            if curve_name_taken(object.id, &object.curve_file, name, except_curve) { return true; }
        }
    }
    // Native objects owned directly by a symbol have no extra timeline layer.
    for symbol in &doc.library {
        if std::ptr::eq(timeline, &symbol.timeline) {
            for object in doc.native_objects.iter().filter(|object| object.owner == NativeOwner::Symbol(symbol.id)) {
                if curve_name_taken(object.id, &object.curve_file, name, except_curve) { return true; }
            }
            break;
        }
    }
    false
}

fn curve_name_taken(native: u64, source: &serde_json::Value, name: &str, except: Option<(u64, u64)>) -> bool {
    source.get("curves").and_then(serde_json::Value::as_array).is_some_and(|curves| curves.iter().any(|curve| {
        let id = curve.get("id").and_then(serde_json::Value::as_u64);
        if id.is_some_and(|id| except == Some((native, id))) { return false; }
        curve.get("name").and_then(serde_json::Value::as_str).is_some_and(|current| !current.is_empty() && current.eq_ignore_ascii_case(name))
    }))
}

pub(crate) fn unique(doc: &Document, timeline: &Timeline, frame: u32, stem: &str) -> String {
    if !taken(doc, timeline, frame, stem, None, None) { return stem.to_string(); }
    for suffix in 2..=100_000 {
        let proposed = format!("{stem}_{suffix}");
        if !taken(doc, timeline, frame, &proposed, None, None) { return proposed; }
    }
    format!("{stem}_{}", doc.next_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use anicraft_doc::{ColorEffect, Element, LoopMode, Symbol, SymbolId};
    use anicraft_geom::Affine;
    use std::sync::Arc;

    #[test]
    fn movieclip_and_curve_aliases_share_one_frame_namespace() {
        let mut doc = Document::default();
        let symbol = SymbolId(doc.alloc_id());
        doc.library.push(Arc::new(Symbol { description: String::new(), usd: None,  id: symbol, name: "Doll".into(), kind: SymbolKind::MovieClip, linkage: None, scale_grid: None, scale_grid_kept: None, timeline: Timeline::default() }));
        let element = ElementId(doc.alloc_id());
        let layer = Arc::make_mut(&mut doc.timeline_mut(0).layers[0]);
        let key = Arc::make_mut(&mut layer.keyframes[0]);
        key.elements.push(Arc::new(Element { id: element, name: "arm".into(), transform: Affine::IDENTITY, color: ColorEffect::default(), kind: ElementKind::Symbol {
            symbol, loop_mode: LoopMode::Loop, first_frame: 0, playback: Default::default(), blend: Default::default(), filters: Vec::new(), events: Vec::new(), pivot: None,
        } }));
        assert!(taken(&doc, doc.timeline(0), 0, "ARM", None, None));
        assert!(!taken(&doc, doc.timeline(0), 0, "arm", Some(element), None));
        assert_eq!(unique(&doc, doc.timeline(0), 0, "arm"), "arm_2");
        let source = serde_json::json!({"curves":[{"id":11,"name":"Jaw"},{"id":12,"name":"Eye"}]});
        assert!(curve_name_taken(99, &source, "jaw", None));
        assert!(!curve_name_taken(99, &source, "jaw", Some((99, 11))));
        assert!(curve_name_taken(99, &source, "jaw", Some((99, 12))));
    }
}
