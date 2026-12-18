//! Clipboard (cut/copy/paste), transforms (free transform, rotate 90°, flip) and alignment.

use crate::params::*;
use crate::{CommandSpec, EngineError, Result, Session, TransformOrigin};
use anicraft_doc::{Element, ElementId, ElementKind, Layer, LayerId, LayerKind, NativeNurbsObject, NativeOwner, NativeRepresentation, MAX_NATIVE_OBJECTS};
use anicraft_geom::{Affine, Rect, Vec2};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

pub fn specs() -> Vec<CommandSpec> {
    let c = |id, label, menu, shortcut, params, mutates, run| CommandSpec { id, label, menu, shortcut, params, mutates, run };
    vec![
        c("edit.cut", "Cut", "Edit", Some("Ctrl+X"), "{native?: [object IDs]} cuts selected ordinary and native artwork", true, cut as crate::RunFn),
        c("edit.copy", "Copy", "Edit", Some("Ctrl+C"), "{native?: [object IDs]} copies selected ordinary and authored native objects across layers/documents", false, copy),
        c("edit.paste", "Paste in Center", "Edit", Some("Ctrl+V"), "{x?, y?, float?: true} (centre of the pasted artwork; default: offset 10 px). With float (as the editor pastes) raw shapes stay whole and selected on top, and go into the drawing when they are deselected or dropped after a move; without it they cut and join what they land on at once. Artwork copied from one layer lands on the active layer; from several, back on those layers when they are all here, else on the active layer and the ones below it, creating missing ones", true, paste),
        c("edit.paste_in_place", "Paste in Place", "Edit", Some("Ctrl+Shift+V"), "{float?: true} (layers and float as edit.paste)", true, paste_in_place),
        c("modify.transform", "Transform", "", None, "{a, b, c, d, e, f, origin?: selection|registration|center (default selection)} affine applied in stage space (free transform), to the selection on every layer. With origin registration or center, the matrix's scale, rotation and skew are applied to each selected object about its own point instead (see modify.transform_origin) and its move (e, f) is left out", true, transform),
        c("modify.rotate_cw", "Rotate 90° CW", "Modify/Transform", Some("Ctrl+Shift+9"), ABOUT_PARAMS, true, |s, p| about_center(s, p, Affine::rotate(std::f32::consts::FRAC_PI_2))),
        c("modify.rotate_ccw", "Rotate 90° CCW", "Modify/Transform", Some("Ctrl+Shift+7"), ABOUT_PARAMS, true, |s, p| about_center(s, p, Affine::rotate(-std::f32::consts::FRAC_PI_2))),
        c("modify.flip_h", "Flip Horizontal", "Modify/Transform", None, ABOUT_PARAMS, true, |s, p| about_center(s, p, Affine::scale(-1.0, 1.0))),
        c("modify.flip_v", "Flip Vertical", "Modify/Transform", None, ABOUT_PARAMS, true, |s, p| about_center(s, p, Affine::scale(1.0, -1.0))),
        c(
            "modify.transform_origin",
            "Next Transformation Origin",
            "Modify/Transform",
            None,
            "{mode?: selection|registration|center (default: the next one)} what several selected objects turn, scale and skew about with Free Transform and Modify › Transform: selection (one point for them all, as one arrangement; the default), registration (each about its own point: a symbol instance's or group's registration point, the centre of anything else) or center (each about the centre of its own box). Tool state, not part of the document → {mode}",
            false,
            transform_origin,
        ),
        c(
            "modify.transformation_point",
            "Set Transformation Point",
            "",
            None,
            "{x, y} (stage space, as modify.transform) moves the selected symbol instances' transformation point there (the white circle Free Transform shows): what each then turns, scales and skews about with Free Transform, the Modify › Transform commands, the Properties fields and in tweens. It is kept with the instance, in the instance's own space, so it travels with it. Anything else has no point of its own to keep (ADR 0111) → {set, x, y}",
            true,
            set_transformation_point,
        ),
        c(
            "modify.reset_transformation_point",
            "Reset Transformation Point",
            "Modify/Transform",
            None,
            "{} puts the selected symbol instances' transformation point back at the centre (none kept: tools use the centre of the box, tweens the registration point) → {reset}",
            true,
            reset_transformation_point,
        ),
        c("modify.remove_transform", "Remove Transform", "Modify/Transform", Some("Ctrl+Shift+Z"), "{}", true, |s, p| s.each_layer(true, |s| remove_transform(s, p))),
        c("modify.distribute_to_layers", "Distribute to Layers", "Modify/Timeline", Some("Ctrl+Shift+D"), "{} each selected object (symbol instance, group, drawing object, text, bitmap) on the keyframe at the playhead moves to a new layer of its own just above its layer, named after its symbol when it is an instance, for the same frames. Each new layer keeps its layer's settings (camera depth, attachment, the layer it follows). Raw shapes stay where they are; refused for a tweened keyframe or the end of a tween, an instance that goes on from the keyframe before or after, a layer below full opacity, and mask, guide and other special layers → {layers: [new layer ids], left_raw}", true, distribute_to_layers),
        c("align.left", "Left", "Modify/Align", Some("Ctrl+Alt+1"), "{to_stage?}", true, |s, p| align(s, p, Edge::Left)),
        c("align.hcenter", "Horizontal Center", "Modify/Align", Some("Ctrl+Alt+2"), "{to_stage?}", true, |s, p| align(s, p, Edge::HCenter)),
        c("align.right", "Right", "Modify/Align", Some("Ctrl+Alt+3"), "{to_stage?}", true, |s, p| align(s, p, Edge::Right)),
        c("align.top", "Top", "Modify/Align", Some("Ctrl+Alt+4"), "{to_stage?}", true, |s, p| align(s, p, Edge::Top)),
        c("align.vcenter", "Vertical Center", "Modify/Align", Some("Ctrl+Alt+5"), "{to_stage?}", true, |s, p| align(s, p, Edge::VCenter)),
        c("align.bottom", "Bottom", "Modify/Align", Some("Ctrl+Alt+6"), "{to_stage?}", true, |s, p| align(s, p, Edge::Bottom)),
        c("align.distribute_h", "Distribute Horizontal Centers", "Modify/Align", None, "{}", true, |s, _| distribute(s, true)),
        c("align.distribute_v", "Distribute Vertical Centers", "Modify/Align", None, "{}", true, |s, _| distribute(s, false)),
        c("align.match_width", "Match Width", "Modify/Align", None, "{to_stage?} sets each selected object's width to the widest one's (to_stage: the stage's width), keeping its height and its left edge; an object with no width (a vertical line) keeps none", true, |s, p| match_size(s, p, true, false)),
        c("align.match_height", "Match Height", "Modify/Align", None, "{to_stage?} sets each selected object's height to the tallest one's (to_stage: the stage's height), keeping its width and its top edge; an object with no height (a horizontal line) keeps none", true, |s, p| match_size(s, p, false, true)),
        c("align.match_size", "Match Width and Height", "Modify/Align", None, "{to_stage?} sets each selected object's width to the widest one's and its height to the tallest one's, which may be two different objects (to_stage: the stage's width and height), keeping its top-left corner; a side an object has no extent along stays as it is", true, |s, p| match_size(s, p, true, true)),
        c("align.space_h", "Space Evenly Horizontally", "Modify/Align", None, "{} moves the selected objects (three or more) so the gaps between them across are equal; the first and last (by their left edges) stay where they are. Refused when the objects overlap too much to keep their order", true, |s, _| space(s, true)),
        c("align.space_v", "Space Evenly Vertically", "Modify/Align", None, "{} moves the selected objects (three or more) so the gaps between them down are equal; the first and last (by their top edges) stay where they are. Refused when the objects overlap too much to keep their order", true, |s, _| space(s, false)),
    ]
}

// ----- clipboard --------------------------------------------------------------------------------

/// Copied artwork: elements as they look at the playhead, kept apart by the layer they came from,
/// plus every Library item they need, so a paste into another document is complete (ADR 0112).
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Clipboard {
    /// One entry per layer the selection was on, top to bottom.
    pub layers: Vec<ClipLayer>,
    /// The symbols, bitmaps and sounds the artwork uses, and the document it was copied in.
    pub carried: crate::transfer::Carried,
    /// Native authored objects share the same clipboard and cross-document lifetime.
    pub native: Vec<ClipNative>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ClipNative {
    pub layer: LayerId,
    pub object: NativeNurbsObject,
}

/// One layer's copied artwork.
#[derive(Clone, Serialize, Deserialize)]
pub struct ClipLayer {
    /// The layer it came from, and its name (for a layer a paste has to create).
    pub layer: LayerId,
    pub name: String,
    pub elements: Vec<Element>,
    /// The keyframe (its first frame) it was copied from with Edit Multiple Frames (ADR 0051),
    /// where Paste in Place on Multiple Frames puts it back; `None` for a copy on one frame.
    pub frame: Option<u32>,
}

impl Clipboard {
    pub fn is_empty(&self) -> bool {
        self.native.is_empty() && self.layers.iter().all(|l| l.elements.is_empty())
    }
    /// Every copied element, layer by layer.
    pub fn elements(&self) -> impl Iterator<Item = &Element> {
        self.layers.iter().flat_map(|l| l.elements.iter())
    }
    pub fn len(&self) -> usize {
        self.native.len() + self.layers.iter().map(|l| l.elements.len()).sum::<usize>()
    }
}

/// The Windows/macOS/Linux clipboard is text-based here. Unlike a fixed "Copied"
/// marker, this document data changes whenever the copied artwork changes and can
/// also be pasted into another AniCraft process. TextEdit's normal clipboard is
/// unaffected: these methods are called only by the Stage/Timeline Copy commands.
const CLIPBOARD_HEADER: &str = "AniCraft clipboard v1\n";
const MAX_IMPORTED_CLIPBOARD_BYTES: usize = 64 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", content = "data")]
enum SystemClipboard {
    Artwork(Clipboard),
    Frames(crate::cmds_frames::FrameClipboard),
}

impl Session {
    /// A complete, document-independent representation of the last copied selection.
    /// A `None` result leaves the existing OS clipboard untouched (e.g. empty copy).
    pub fn system_clipboard_text(&self, frames: bool) -> Option<String> {
        let payload = if frames {
            if self.frame_clipboard.is_empty() { return None; }
            SystemClipboard::Frames(self.frame_clipboard.clone())
        } else {
            if self.clipboard.is_empty() { return None; }
            SystemClipboard::Artwork(self.clipboard.clone())
        };
        serde_json::to_string(&payload).ok().map(|data| format!("{CLIPBOARD_HEADER}{data}"))
    }

    /// Restore a copy made in another AniCraft process. Never replace an
    /// internal clipboard with malformed, empty, or excessive external data.
    /// Returns the kind of clipboard that was restored.
    pub fn import_system_clipboard_text(&mut self, text: &str) -> Option<&'static str> {
        let data = text.strip_prefix(CLIPBOARD_HEADER)?;
        if data.len() > MAX_IMPORTED_CLIPBOARD_BYTES { return None; }
        match serde_json::from_str::<SystemClipboard>(data).ok()? {
            SystemClipboard::Artwork(mut clip) if !clip.is_empty() => {
                // A different process may use the same document-origin counter.
                // Never treat external Library IDs as references to this document.
                clip.carried.origin = crate::transfer::fresh_origin();
                self.clipboard = clip;
                Some("artwork")
            }
            SystemClipboard::Frames(mut clip) if !clip.is_empty() => {
                clip.carried.origin = crate::transfer::fresh_origin();
                self.frame_clipboard = clip;
                Some("frames")
            }
            _ => None,
        }
    }

    pub fn is_system_clipboard_text(text: &str) -> bool {
        text.starts_with(CLIPBOARD_HEADER)
    }
}

/// The GUI supplies selected native IDs because native curve selection has its own hit-test
/// state. Non-GUI callers can pass the same IDs to the ordinary Edit commands.
fn selected_native(s: &Session, p: &Value) -> Result<Vec<ClipNative>> {
    let ids: Vec<u64> = match p.get("native") {
        None => Vec::new(),
        Some(value) => serde_json::from_value(value.clone()).map_err(|_| EngineError::Param("'native' must be an array of object IDs".into()))?,
    };
    if ids.len() > MAX_NATIVE_OBJECTS { return Err(EngineError::Param("too many native objects selected".into())); }
    let mut selected = Vec::new();
    for id in ids {
        if selected.iter().any(|entry: &ClipNative| entry.object.id == id) { continue; }
        let object = s.doc.native_object(id).ok_or_else(|| EngineError::State(format!("no native object {id}")))?;
        let layer = match object.owner {
            NativeOwner::Layer(layer) if s.timeline().layer(layer).is_some() => layer,
            NativeOwner::Symbol(symbol) if s.editing_symbol() == Some(symbol) => s.layer,
            _ => return Err(EngineError::State("the selected native object is not in this timeline".into())),
        };
        selected.push(ClipNative { layer, object: object.clone() });
    }
    Ok(selected)
}

fn copy(s: &mut Session, p: &Value) -> Result<Value> {
    let native = selected_native(s, p)?;
    let layers = s.selected_layers();
    if layers.is_empty() && native.is_empty() { return Err(EngineError::State("nothing is selected".into())); }
    // What you see is what you copy: the evaluated state at the playhead (tweens applied).
    let mut copied = Vec::with_capacity(layers.len() + native.len());
    for l in layers {
        let elements: Vec<Element> = s.elements_on(l).iter().filter(|e| s.selection.contains(l, e.id)).map(|e| (**e).clone()).collect();
        let name = s.timeline().layer(l).map(|x| x.name.clone()).unwrap_or_default();
        if !elements.is_empty() { copied.push(ClipLayer { layer: l, name, elements, frame: None }); }
    }
    // Keep a layer entry even when it carries native artwork only: paste_targets uses these
    // entries to apply the normal same-layer/multi-layer paste rules.
    for item in &native {
        if !copied.iter().any(|entry: &ClipLayer| entry.layer == item.layer) {
            let name = s.timeline().layer(item.layer).map(|x| x.name.clone()).unwrap_or_default();
            copied.push(ClipLayer { layer: item.layer, name, elements: Vec::new(), frame: None });
        }
    }
    let all: Vec<Element> = copied.iter().flat_map(|c| c.elements.iter().cloned()).collect();
    let mut carried = crate::transfer::carry(s, &all, []);
    // Raster-on-Path references a bitmap stored in the document library. The clipboard
    // must carry that resource too, or a paste into another tab would leave a broken ID.
    for item in &native {
        for bitmap in item.object.region_bitmap_ids() {
            if !carried.bitmaps.iter().any(|b| b.id.0 == bitmap) {
                if let Some(source) = s.doc.bitmaps.iter().find(|b| b.id.0 == bitmap) { carried.bitmaps.push(source.clone()); }
            }
        }
        for representation in std::iter::once(&item.object.representation).chain(item.object.components.iter().map(|c| &c.representation)) {
            if let NativeRepresentation::RasterOnPath { bitmap, .. } = *representation
                && !carried.bitmaps.iter().any(|b| b.id.0 == bitmap)
                && let Some(source) = s.doc.bitmaps.iter().find(|b| b.id.0 == bitmap)
            {
                carried.bitmaps.push(source.clone());
            }
        }
    }
    if all.len() != s.selection.len() || (all.is_empty() && native.is_empty()) {
        return Err(EngineError::State("Cannot copy the entire selection at this frame".into()));
    }
    let n = all.len() + native.len();
    let layers = copied.len();
    s.clipboard = Clipboard { layers: copied, carried, native };
    Ok(json!({"copied": n, "layers": layers}))
}

fn cut(s: &mut Session, p: &Value) -> Result<Value> {
    copy(s, p)?;
    if !s.selection.is_empty() { crate::cmds_draw::delete_selection(s, p)?; }
    let ids: Vec<u64> = s.clipboard.native.iter().map(|entry| entry.object.id).collect();
    for id in &ids { s.doc.remove_native_object(*id); }
    Ok(json!({"cut": s.clipboard.len(), "native_removed": ids}))
}

fn clipboard_bounds(s: &Session) -> Rect {
    let mut bounds = s.clipboard.elements().fold(Rect::EMPTY, |r, e| r.union(&clip_element_bounds(s, e)));
    // Center Paste uses rendered native geometry, not a zero-sized fallback at the origin.
    for item in &s.clipboard.native {
        let Ok((object, geometry)) = item.object.sampled(s.frame as f32 + 1.0, None) else { continue };
        for record in geometry.curves.iter().filter(|curve| curve.curve.visible) {
            for index in 0..=64 {
                let Ok(point) = record.curve.path.evaluate(f64::from(index) / 64.0) else { continue };
                let local = record.curve.xf * point;
                let point = object.transform.apply(Vec2::new(local.x as f32, local.y as f32));
                if point.is_finite() { bounds.include(point); }
            }
        }
    }
    bounds
}

fn clip_element_bounds(s: &Session, e: &Element) -> Rect {
    // Symbols may come from another document: look them up in the clipboard first.
    let mut doc = s.doc.clone();
    for sym in &s.clipboard.carried.symbols {
        if doc.symbol(sym.id).is_none() {
            doc.library.push(sym.clone());
        }
    }
    e.bounds(&doc)
}

/// The layers a paste puts each copied layer's artwork on (ADR 0044). One copied layer goes on
/// the active layer. Several go back on the layers they came from when every one of them is in
/// this scene (same id and name) and can be drawn on; else on the active layer and the drawable
/// layers below it, in order, with missing layers created at the bottom named after the copied
/// ones, as Paste Frames does.
fn paste_targets(s: &mut Session) -> Result<Vec<LayerId>> {
    // Each layer the artwork came from once (a copy with Edit Multiple Frames has one entry per
    // keyframe, ADR 0051), in order.
    let mut src: Vec<(LayerId, String)> = Vec::new();
    for c in &s.clipboard.layers {
        if !src.iter().any(|(l, _)| *l == c.layer) {
            src.push((c.layer, c.name.clone()));
        }
    }
    let dst = layer_targets(s, &src)?;
    Ok(s.clipboard.layers.iter().map(|c| src.iter().position(|(l, _)| *l == c.layer).and_then(|i| dst.get(i)).copied().unwrap_or(s.layer)).collect())
}

/// [`paste_targets`] for each source layer (its id and name).
fn layer_targets(s: &mut Session, src: &[(LayerId, String)]) -> Result<Vec<LayerId>> {
    let n = src.len();
    if n <= 1 {
        return Ok(vec![s.layer]);
    }
    let tl = s.timeline();
    let drawable = |s: &Session, l: &Layer| s.selectable(l.id) && !matches!(l.kind, LayerKind::Folder | LayerKind::Camera | LayerKind::Armature);
    let home: Vec<LayerId> = src.iter().filter_map(|(id, name)| tl.layer(*id).filter(|l| l.name == *name && drawable(s, l)).map(|l| l.id)).collect();
    if home.len() == n {
        return Ok(home);
    }
    let at = s.active_layer_index().unwrap_or(0);
    let mut out = vec![s.layer];
    out.extend(tl.layers.iter().skip(at + 1).filter(|l| drawable(s, l)).map(|l| l.id).take(n - 1));
    let names: Vec<String> = src.iter().skip(out.len()).map(|(_, name)| name.clone()).collect();
    for name in names {
        if s.timeline().layers.len() >= 1000 {
            return Err(EngineError::State("too many layers (limit 1000)".into()));
        }
        let id = LayerId(s.doc.alloc_id());
        let count = s.timeline().layers.len();
        let mut layer = Layer::new(id, name);
        if let Some(k) = layer.keyframe_mut(0) {
            k.duration = s.frame_count().max(1);
        }
        layer.color = crate::cmds_timeline::layer_color(count + 1);
        let tl = crate::editing::edited_mut(&mut s.doc, s.scene, &s.editing)?;
        tl.layers.push(Arc::new(layer));
        tl.repair_masks();
        out.push(id);
    }
    Ok(out)
}

/// Whether pasting the clipboard would put a symbol inside itself: inside an open symbol, an
/// instance of it (or of one using it).
pub(crate) fn clipboard_nests(s: &Session) -> bool {
    // (Symbols from another document come in as new ones: they can't hold the open one.)
    s.clipboard.carried.origin == s.origin
        && s.clipboard.layers.iter().flat_map(|c| &c.elements).any(|e| matches!(e.kind, anicraft_doc::ElementKind::Symbol { symbol, .. } if crate::editing::would_nest(s, symbol)))
}

/// Add an independently authored native object. Curve IDs inside its CurveFile stay stable;
/// only the document-level native ID changes. Named curves get free aliases in the target
/// timeline so MovieClip/curve bindings remain unambiguous after duplication.
fn insert_native(s: &mut Session, source: &ClipNative, owner: NativeOwner, offset: Vec2, map: &crate::transfer::IdMap, cross_document: bool) -> Result<u64> {
    if s.doc.native_objects.len() >= MAX_NATIVE_OBJECTS { return Err(EngineError::State("too many native objects".into())); }
    let mut object = source.object.clone();
    object.id = s.doc.alloc_id();
    object.owner = owner;
    object.transform = Affine::translate(offset.x, offset.y).mul(&object.transform);
    if cross_document {
        // Per-instance overrides and bone IDs belong to the original document.
        object.instance_overrides.clear();
        object.anchors.clear();
    }
    for representation in std::iter::once(&mut object.representation).chain(object.components.iter_mut().map(|c| &mut c.representation)) {
        if let NativeRepresentation::RasterOnPath { bitmap, .. } = representation {
            *bitmap = map.bitmap(*bitmap);
        }
    }
    for style in object.region_styles.values_mut() {
        if let Some(bitmap) = &mut style.bitmap { *bitmap = map.bitmap(*bitmap); }
    }
    object.sampled_region_style = None;
    // Resolve aliases before inserting the new object, retaining local curve IDs and all
    // authored dynamic targets (tracks, Debris, pastes, widths and colors).
    let timeline = crate::native_namespace::timeline_of(&s.doc, owner).ok_or_else(|| EngineError::State("missing native target timeline".into()))?;
    let mut assigned = std::collections::HashSet::<String>::new();
    let mut aliases = std::collections::HashMap::<u64, String>::new();
    if let Some(curves) = object.curve_file.get_mut("curves").and_then(Value::as_array_mut) {
        for curve in curves {
            let Some(name) = curve.get("name").and_then(Value::as_str).filter(|name| !name.is_empty()) else { continue };
            let stem: String = name.chars().take(240).collect();
            let mut suffix = 1u32;
            let name = loop {
                let base = if suffix == 1 { stem.clone() } else { format!("{stem}_{suffix}") };
                let candidate = crate::native_namespace::unique(&s.doc, timeline, s.frame, &base);
                if assigned.insert(candidate.to_lowercase()) { break candidate; }
                suffix += 1;
            };
            if let Some(id) = curve.get("id").and_then(Value::as_u64) { aliases.insert(id, name.clone()); }
            curve["name"] = Value::String(name);
        }
    }
    for file in object.frame_curve_files.values_mut() {
        if let Some(curves) = file.get_mut("curves").and_then(Value::as_array_mut) {
            for curve in curves {
                if let Some(name) = curve.get("id").and_then(Value::as_u64).and_then(|id| aliases.get(&id)) { curve["name"] = Value::String(name.clone()); }
            }
        }
    }
    object.validate().map_err(EngineError::Param)?;
    let id = object.id;
    let keyed = object.keyed;
    Arc::make_mut(&mut s.doc.native_objects).push(object);
    if keyed { crate::cmds_native_nurbs_ext::attach_to_keyframe(s, owner, id)?; }
    Ok(id)
}

/// Copies native objects without replacing the user's shared clipboard.
pub(crate) fn duplicate_native(s: &mut Session, p: &Value) -> Result<Vec<u64>> {
    let native = selected_native(s, p)?;
    let dx = opt_f32(p, "dx")?.unwrap_or(10.0);
    let dy = opt_f32(p, "dy")?.unwrap_or(10.0);
    let map = crate::transfer::IdMap::default();
    native.iter().map(|entry| insert_native(s, entry, entry.object.owner, Vec2::new(dx, dy), &map, false)).collect()
}

fn paste_with(s: &mut Session, offset: Vec2, float: bool) -> Result<Value> {
    if s.clipboard.is_empty() {
        return Err(EngineError::State("the clipboard is empty".into()));
    }
    if clipboard_nests(s) {
        return Err(EngineError::State("a symbol can't be pasted inside itself".into()));
    }
    let map = crate::transfer::bring(s, &s.clipboard.carried.clone());
    let targets = paste_targets(s)?;
    let copied = s.clipboard.layers.clone();
    let mut sel = crate::Selection::default();
    let mut all = Vec::new();
    let mut merged = false;
    let mut floating = Vec::new();
    for (c, &layer) in copied.iter().zip(&targets) {
        let (fresh, m) = if c.elements.is_empty() { (Vec::new(), false) } else { s.with_layer(layer, |s| paste_layer(s, &c.elements, offset, float, &map))? };
        merged |= m;
        if float {
            // The raw shapes among them: every pasted element that can merge.
            floating.extend(c.elements.iter().zip(&fresh).filter(|(e, _)| crate::merge::mergeable(e).is_some()).map(|(_, &id)| (layer, id)));
        }
        all.extend(fresh.iter().map(|e| e.0));
        sel.extend_on(layer, fresh);
    }
    let cross_document = s.clipboard.carried.origin != s.origin;
    let mut native_pasted = Vec::new();
    for entry in &s.clipboard.native.clone() {
        let index = copied.iter().position(|c| c.layer == entry.layer)
            .ok_or_else(|| EngineError::State("native clipboard lost its source layer".into()))?;
        let layer = *targets.get(index).ok_or_else(|| EngineError::State("native paste has no destination layer".into()))?;
        let owner = s.editing_symbol().map_or(NativeOwner::Layer(layer), NativeOwner::Symbol);
        native_pasted.push(insert_native(s, entry, owner, offset, &map, cross_document)?);
    }
    s.selection = sel;
    // Floating shapes wait for the selection to let go of them (`Session::settle_floating`).
    s.floating = (!floating.is_empty()).then_some(crate::Floating { items: floating, frame: s.frame });
    let mut layers: Vec<LayerId> = Vec::new();
    for l in &targets {
        if !layers.contains(l) {
            layers.push(*l);
        }
    }
    if let Some(&first) = layers.first()
        && layers.len() > 1
    {
        s.layer = first;
    }
    let mut v = json!({"pasted": all, "native_pasted": native_pasted, "merged": merged});
    if s.floating.is_some() {
        v["floating"] = json!(true);
    }
    if layers.len() > 1 {
        v["layers"] = json!(layers.iter().map(|l| l.0).collect::<Vec<_>>());
    }
    Ok(v)
}

/// Pastes `elements` moved by `offset` into the active layer's keyframe at the playhead; their
/// new ids, and whether raw shapes merged. With `float` raw shapes go on top whole, like
/// objects, so the new ids are in the order of `elements`.
/// `map`: what the Library items they use are called in this document (ADR 0112).
pub(crate) fn paste_layer(s: &mut Session, elements: &[Element], offset: Vec2, float: bool, map: &crate::transfer::IdMap) -> Result<(Vec<ElementId>, bool)> {
    let mut fresh = Vec::new();
    let mut out = Vec::new();
    let mut raw = Vec::new();
    for e in elements.iter().cloned() {
        let mut e = e;
        e.id = ElementId(s.doc.alloc_id());
        map.element(&mut e);
        e.transform = Affine::translate(offset.x, offset.y).mul(&e.transform);
        // Raw shapes go into the drawing where they land, cutting and joining what they touch
        // (ADR 0042); objects go on top.
        if !float && crate::merge::mergeable(&e).is_some() {
            raw.push(e);
        } else {
            fresh.push(e.id);
            out.push(Arc::new(e));
        }
    }
    let kf = s.editable_keyframe()?;
    if kf.elements.len() + out.len() + raw.len() > 100_000 {
        return Err(EngineError::State("too many elements on this keyframe".into()));
    }
    kf.elements.extend(out);
    let merged = !raw.is_empty();
    if merged {
        fresh.extend(crate::merge::merge_in(s, raw)?);
    }
    Ok((fresh, merged))
}

fn paste(s: &mut Session, p: &Value) -> Result<Value> {
    let offset = match (opt_f32(p, "x")?, opt_f32(p, "y")?) {
        (Some(x), Some(y)) => {
            let b = clipboard_bounds(s);
            if b.is_empty() { Vec2::new(10.0, 10.0) } else { Vec2::new(x, y) - b.center() }
        }
        _ => Vec2::new(10.0, 10.0),
    };
    paste_with(s, offset, opt_bool(p, "float")?.unwrap_or(false))
}

fn paste_in_place(s: &mut Session, p: &Value) -> Result<Value> {
    paste_with(s, Vec2::ZERO, opt_bool(p, "float")?.unwrap_or(false))
}

// ----- transforms -------------------------------------------------------------------------------

/// Applies `m` (stage space) to every selected element: `t' = m · t`.
pub(crate) fn apply(s: &mut Session, m: &Affine) -> Result<usize> {
    apply_each(s, |_| *m)
}

/// Applies a stage-space transform of its own to every selected element on the active layer.
fn apply_each(s: &mut Session, of: impl Fn(ElementId) -> Affine) -> Result<usize> {
    let els = s.selected_elements_mut()?;
    let n = els.len();
    for e in els {
        let m = of(e.id);
        if !m.is_finite() || m.determinant().abs() < 1e-8 {
            return Err(EngineError::Param("the transform is degenerate (it would collapse the artwork)".into()));
        }
        let t = m.mul(&e.transform);
        let d = t.decompose();
        if !t.is_finite() || d.sx.abs() > 10_000.0 || d.sy.abs() > 10_000.0 || d.sx.abs() < 1e-4 || d.sy.abs() < 1e-4 {
            return Err(EngineError::Param("the transform would make an element too large or too small".into()));
        }
        let delta = (d.rotation - e.transform.decompose().rotation).to_degrees();
        if delta.abs() > 0.00001 {
            e.record_rotation(e.rotation_degrees() + (delta + 180.0).rem_euclid(360.0) - 180.0);
        }
        e.transform = t;
    }
    Ok(n)
}

fn transform(s: &mut Session, p: &Value) -> Result<Value> {
    let m = Affine { m: [f32_req(p, "a")?, f32_req(p, "b")?, f32_req(p, "c")?, f32_req(p, "d")?, f32_req(p, "e")?, f32_req(p, "f")?] };
    if s.puppet_child_target().is_some(){return s.transform_puppet_child(m,origin_param(p)?.unwrap_or(TransformOrigin::Selection));}
    match origin_param(p)?.unwrap_or(TransformOrigin::Selection) {
        TransformOrigin::Selection => s.each_layer(true, |s| Ok(json!({"transformed": apply(s, &m)?}))),
        mode => about_own(s, &m, mode),
    }
}

/// Remove Transform: scale, rotation and skew go back to none; each element keeps its
/// position (registration point).
fn remove_transform(s: &mut Session, _: &Value) -> Result<Value> {
    let els = s.selected_elements_mut()?;
    let n = els.len();
    for e in els {
        let t = e.transform.translation();
        e.record_rotation(0.0);
        e.transform = Affine::translate(t.x, t.y);
    }
    Ok(json!({"reset": n}))
}

/// What the Modify › Transform commands take.
const ABOUT_PARAMS: &str = "{origin?: selection|registration|center (default: the mode set with modify.transform_origin; selection unless changed)} about the centre of the whole selection, or each selected object about its own point";

/// Param `origin`.
fn origin_param(p: &Value) -> Result<Option<TransformOrigin>> {
    match opt_str(p, "origin")? {
        None => Ok(None),
        Some(key) => TransformOrigin::from_key(key).map(Some).ok_or_else(|| EngineError::Param(format!("param 'origin' must be selection, registration or center, not '{key}'"))),
    }
}

/// `m` about the centre of the whole selection's bounds, on every layer it is on, or (by the
/// transformation origin, ADR 0109) its scale, rotation and skew on each object about its own
/// point.
fn about_center(s: &mut Session, p: &Value, m: Affine) -> Result<Value> {
    let mode = origin_param(p)?.unwrap_or(s.style.transform_origin);
    if mode != TransformOrigin::Selection {
        return about_own(s, &m, mode);
    }
    let b = s.selection_bounds();
    if b.is_empty() {
        return Err(EngineError::State("nothing is selected".into()));
    }
    // One instance with a transformation point of its own turns about it (ADR 0111).
    let c = s.transformation_point().filter(|(_, own)| *own).map_or(b.center(), |(at, _)| at);
    let full = Affine::translate(c.x, c.y).mul(&m).mul(&Affine::translate(-c.x, -c.y));
    s.each_layer(true, |s| Ok(json!({"transformed": apply(s, &full)?})))
}

/// `modify.transformation_point`: the selected instances' point, given in stage space, kept in
/// each instance's own.
fn set_transformation_point(s: &mut Session, p: &Value) -> Result<Value> {
    let at = Vec2::new(f32_req(p, "x")?, f32_req(p, "y")?);
    if !at.is_finite() {
        return Err(EngineError::Param("params 'x' and 'y' must be numbers".into()));
    }
    change_transformation_point(s, Some(at)).map(|n| json!({"set": n, "x": at.x, "y": at.y}))
}

fn reset_transformation_point(s: &mut Session, _: &Value) -> Result<Value> {
    change_transformation_point(s, None).map(|n| json!({"reset": n}))
}

/// Sets (stage space) or clears the transformation point of every selected instance, on every
/// layer the selection is on; answers how many.
fn change_transformation_point(s: &mut Session, at: Option<Vec2>) -> Result<usize> {
    let keeps = |e: &Element| matches!(e.kind, ElementKind::Symbol { .. });
    if s.selection.is_empty() {
        return Err(EngineError::State("nothing is selected".into()));
    }
    if !s.selected_elements().iter().any(|(_, e)| keeps(e)) {
        return Err(EngineError::State("only a symbol instance keeps a transformation point: select one (Modify › Convert to Symbol makes one)".into()));
    }
    let mut n = 0;
    s.each_layer(false, |s| {
        if !s.selected_elements().iter().any(|(_, e)| keeps(e)) {
            return Ok(Value::Null);
        }
        for e in s.selected_elements_mut()?.into_iter().filter(|e| keeps(e)) {
            let own = match at {
                None => None,
                Some(at) => {
                    let inv = e.transform.inverse().ok_or_else(|| EngineError::State("the instance is flattened to nothing: it has no point to place".into()))?;
                    let own = inv.apply(at);
                    if !own.is_finite() || own.x.abs() > anicraft_doc::MAX_PIVOT || own.y.abs() > anicraft_doc::MAX_PIVOT {
                        return Err(EngineError::Param("the point is too far from the instance".into()));
                    }
                    Some(own)
                }
            };
            e.set_pivot(own);
            n += 1;
        }
        Ok(Value::Null)
    })?;
    Ok(n)
}

impl Session {
    /// The point Free Transform shows and turns the selection about (stage space), and whether
    /// it is one the selected instance keeps (ADR 0111): a single selected element's own
    /// transformation point when it has one, else the centre of its box (which its transform
    /// carries); for several elements, the centre of the selection's bounds. `None` with
    /// nothing selected.
    pub fn transformation_point(&self) -> Option<(Vec2, bool)> {
        let (frame, bounds) = self.transform_frame()?;
        if self.puppet_child_target().is_some(){return Some((frame.apply(bounds.center()),false));}
        if let [(_, e)] = self.selected_elements().as_slice()
            && let Some(p) = e.pivot()
        {
            let at = e.transform.apply(p);
            if at.is_finite() {
                return Some((at, true));
            }
        }
        Some((frame.apply(bounds.center()), false))
    }

    /// The selection's box as Free Transform draws it (ADR 0111): a box and the transform that
    /// places it on the stage. One selected element shows its own box, turned, scaled and
    /// skewed as it is (the box of what it draws at the playhead, in its own space, under its
    /// transform); anything else (several elements, raw pieces, a flattened element) the
    /// upright bounds of the selection under the identity. `None` with nothing to show.
    pub fn transform_frame(&self) -> Option<(Affine, Rect)> {
        if self.puppet_child_target().is_some(){return self.puppet_child_frame();}
        let selected = self.selected_elements();
        if let [(layer, e)] = selected.as_slice()
            && !matches!(e.kind, ElementKind::Camera)
            && let Some(inv) = e.transform.inverse()
        {
            // A linked scene MovieClip owns the source Stage rectangle, not
            // the union of visible shapes. Keep that local rectangle under the
            // instance affine so Free Transform, its pivot and the Properties
            // panel all agree, including after rotations and scaling.
            if let ElementKind::Symbol { symbol, .. } = &e.kind
                && let Some(source) = self.doc.resolved_scene_sources.iter().find(|s| s.symbol == *symbol)
            {
                return Some((e.transform, Rect::new(0.0, 0.0,
                    source.document.stage.width.max(1) as f32,
                    source.document.stage.height.max(1) as f32)));
            }
            let mut own = Rect::EMPTY;
            for item in self.display_list().items.iter().filter(|i| i.layer == *layer && i.element == e.id) {
                let pad = item.stroke.as_ref().map_or(0.0, anicraft_doc::Stroke::reach);
                own = own.union(&item.path.bounds().inflate(pad).transformed(&inv.mul(&item.transform)));
            }
            if !own.is_empty() && own.min.is_finite() && own.max.is_finite() {
                return Some((e.transform, own));
            }
        }
        let b = self.selection_bounds();
        (!b.is_empty()).then_some((Affine::IDENTITY, b))
    }
}

/// `modify.transform_origin`: sets the mode, or moves to the next one.
fn transform_origin(s: &mut Session, p: &Value) -> Result<Value> {
    let mode = match opt_str(p, "mode")? {
        None => s.style.transform_origin.next(),
        Some(key) => TransformOrigin::from_key(key).ok_or_else(|| EngineError::Param(format!("param 'mode' must be selection, registration or center, not '{key}'")))?,
    };
    s.style.transform_origin = mode;
    Ok(json!({"mode": mode.key()}))
}

/// The point each selected object is transformed about in `mode`, with the elements that go
/// with it (ADR 0109). An object is one element; the selected raw pieces of one drawing (a
/// fill and the lines on its edge, ADR 0042) are one object, so a drawing keeps its outline.
///
/// * A symbol instance's or a group's own point is its registration point (its origin).
/// * The centre is the centre of the object's own box: of its artwork in its own space,
///   carried by its transform. Turning or scaling an object about that point leaves the point
///   where it is, so a drag applied a little at a time ends where one transform would.
/// * Anything without a registration point of its own (shapes, drawings, bitmaps, text) is
///   transformed about its centre in both modes.
pub fn transform_origins(s: &Session, mode: TransformOrigin) -> Vec<(Vec<Item>, Vec2)> {
    let els: std::collections::HashMap<Item, Arc<Element>> = s.selected_elements().into_iter().map(|(l, e)| ((l, e.id), e)).collect();
    selected_units(s, false)
        .into_iter()
        .map(|(items, bounds)| {
            let members: Vec<&Arc<Element>> = items.iter().filter_map(|i| els.get(i)).collect();
            let at = match members.as_slice() {
                [e] if mode == TransformOrigin::Registration && matches!(e.kind, ElementKind::Symbol { .. } | ElementKind::Group { .. }) => e.transform.translation(),
                // The box of the object's artwork in its first element's own space (one
                // element: its own box), which the transform carries along.
                [first, ..] => match first.transform.inverse() {
                    Some(inv) => {
                        let own = members.iter().fold(Rect::EMPTY, |r, e| r.union(&e.local_bounds(&s.doc).transformed(&inv.mul(&e.transform))));
                        if own.is_empty() { bounds.center() } else { first.transform.apply(own.center()) }
                    }
                    None => bounds.center(),
                },
                [] => bounds.center(),
            };
            (items, at)
        })
        .collect()
}

/// The scale, rotation and skew of `m` applied to each selected object about its own point.
fn about_own(s: &mut Session, m: &Affine, mode: TransformOrigin) -> Result<Value> {
    let [a, b, c, d, _, _] = m.m;
    let linear = Affine { m: [a, b, c, d, 0.0, 0.0] };
    let mut by: std::collections::HashMap<Item, Affine> = std::collections::HashMap::new();
    for (items, at) in transform_origins(s, mode) {
        let full = Affine::translate(at.x, at.y).mul(&linear).mul(&Affine::translate(-at.x, -at.y));
        by.extend(items.into_iter().map(|i| (i, full)));
    }
    if by.is_empty() {
        return Err(EngineError::State("nothing is selected".into()));
    }
    s.each_layer(true, |s| {
        let layer = s.layer;
        Ok(json!({"transformed": apply_each(s, |id| by.get(&(layer, id)).copied().unwrap_or(Affine::IDENTITY))?}))
    })
}

// ----- align ------------------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum Edge {
    Left,
    HCenter,
    Right,
    Top,
    VCenter,
    Bottom,
}

/// A selected element: its layer and id.
pub type Item = (LayerId, ElementId);

/// What align and distribute place: the elements of one unit (see [`selected_units`]) and their
/// combined bounds.
type Unit = (Vec<Item>, Rect);

fn moves_for(units: &[Unit], target: Rect, edge: Edge) -> Vec<(Item, Vec2)> {
    units
        .iter()
        .flat_map(|(items, b)| {
            let d = match edge {
                Edge::Left => Vec2::new(target.min.x - b.min.x, 0.0),
                Edge::HCenter => Vec2::new(target.center().x - b.center().x, 0.0),
                Edge::Right => Vec2::new(target.max.x - b.max.x, 0.0),
                Edge::Top => Vec2::new(0.0, target.min.y - b.min.y),
                Edge::VCenter => Vec2::new(0.0, target.center().y - b.center().y),
                Edge::Bottom => Vec2::new(0.0, target.max.y - b.max.y),
            };
            items.iter().map(move |id| (*id, d))
        })
        .collect()
}

/// Distribute to Layers (#517): each selected object at the playhead to a new layer of its own,
/// directly above the layer it was on (in the same folder or under the same mask), stacked as
/// the objects were. The new layer holds it for the frames its keyframe covered.
fn distribute_to_layers(s: &mut Session, _: &Value) -> Result<Value> {
    let frame = s.frame;
    let mut made: Vec<(LayerId, ElementId)> = Vec::new();
    let mut left_raw = 0;
    for source in s.selected_layers() {
        let Some(layer) = s.timeline().layer(source).cloned() else { continue };
        if layer.kind != LayerKind::Normal {
            return Err(EngineError::State(format!("'{}' is not an ordinary layer: Distribute to Layers moves artwork from ordinary layers only", layer.name)));
        }
        if layer.opacity < 1.0 {
            // Its artwork fades as one group; spread over layers it would fade piece by piece.
            return Err(EngineError::State(format!("'{}' is below full opacity: set it to 100 % first", layer.name)));
        }
        let Some(kf) = layer.keyframe_at(frame) else { continue };
        let (start, duration) = (kf.start, kf.duration);
        // The keyframes either side: a tween into this one ends on its artwork, and an instance
        // that goes on from one to the next plays on from where it was.
        let before = layer.keyframes.iter().find(|k| k.start + k.duration == start);
        let after = layer.keyframes.iter().find(|k| k.start == start + duration);
        if kf.tween.is_some() || kf.motion.is_some() || before.is_some_and(|k| k.tween.is_some() || k.motion.is_some()) {
            return Err(EngineError::State(format!("'{}' is tweened at this frame: Distribute to Layers moves still artwork only", layer.name)));
        }
        // Bottom first, each new layer going in just above the last: the topmost object ends
        // up on the topmost new layer.
        let moving: Vec<Arc<Element>> = kf.elements.iter().filter(|e| s.selection.contains(source, e.id)).cloned().collect();
        left_raw += moving.iter().filter(|e| crate::merge::mergeable(e).is_some()).count();
        let moving: Vec<Arc<Element>> = moving.into_iter().filter(|e| crate::merge::mergeable(e).is_none()).collect();
        if moving.is_empty() {
            continue;
        }
        let goes_on = |id: ElementId| [before, after].into_iter().flatten().any(|k| k.elements.iter().any(|e| e.id == id));
        if moving.iter().any(|e| matches!(e.kind, ElementKind::Symbol { .. }) && goes_on(e.id)) {
            return Err(EngineError::State("a selected instance goes on from the keyframe before or after: on a layer of its own it would start playing again. Insert a blank keyframe around it first".into()));
        }
        if s.timeline().layers.len() + moving.len() > 1000 {
            return Err(EngineError::State("too many layers (limit 1000)".into()));
        }
        let ids: Vec<ElementId> = moving.iter().map(|e| e.id).collect();
        s.with_layer(source, |s| -> Result<()> {
            let kf = s.editable_keyframe()?;
            kf.elements.retain(|e| !ids.contains(&e.id));
            Ok(())
        })?;
        let mut above = source;
        for el in moving {
            let named = match &el.kind {
                ElementKind::Symbol { symbol, .. } => s.doc.symbol(*symbol).map(|x| x.name.clone()),
                _ => None,
            };
            let count = s.timeline().layers.len();
            let id = LayerId(s.doc.alloc_id());
            // The source's settings (folder or mask it is in, camera depth and attachment, the
            // layer it follows, sound volume), with its own name, colour and frames.
            let mut new = layer.clone();
            new.id = id;
            new.name = named.unwrap_or_else(|| format!("Layer {}", count + 1));
            new.color = crate::cmds_timeline::layer_color(count + 1);
            new.video = None;
            let mut keys = Vec::new();
            if start > 0 {
                keys.push(Arc::new(anicraft_doc::Keyframe::new(0, start)));
            }
            let mut k = anicraft_doc::Keyframe::new(start, duration);
            k.elements.push(el.clone());
            keys.push(Arc::new(k));
            new.keyframes = keys;
            let tl = crate::editing::edited_mut(&mut s.doc, s.scene, &s.editing)?;
            let at = tl.layers.iter().position(|l| l.id == above).unwrap_or(0);
            tl.layers.insert(at, Arc::new(new));
            tl.repair_masks();
            above = id;
            made.push((id, el.id));
        }
    }
    if made.is_empty() {
        let why = if left_raw > 0 { "raw shapes stay on their layer: group them or make them drawing objects first" } else { "nothing is selected" };
        return Err(EngineError::State(why.into()));
    }
    s.selection.clear();
    for (l, e) in &made {
        s.selection.extend_on(*l, [*e]);
    }
    Ok(json!({"layers": made.iter().map(|(l, _)| l.0).collect::<Vec<_>>(), "left_raw": left_raw}))
}

/// Moves each element by its own amount, on its own layer.
fn translate_each(s: &mut Session, moves: &[(Item, Vec2)]) -> Result<usize> {
    let mut layers: Vec<LayerId> = Vec::new();
    for ((l, _), _) in moves {
        if !layers.contains(l) {
            layers.push(*l);
        }
    }
    let mut n = 0;
    for layer in layers {
        let mine: Vec<(ElementId, Vec2)> = moves.iter().filter(|((l, _), d)| *l == layer && (d.x != 0.0 || d.y != 0.0)).map(|((_, id), d)| (*id, *d)).collect();
        if mine.is_empty() {
            continue; // untouched layers stay shared with the undo snapshot
        }
        n += s.with_layer(layer, |s| -> Result<usize> {
            let kf = s.editable_keyframe()?;
            let mut n = 0;
            for (id, d) in &mine {
                for e in kf.elements_mut_where(|e| e == *id) {
                    e.transform = Affine::translate(d.x, d.y).mul(&e.transform);
                    n += 1;
                }
            }
            Ok(n)
        })?;
    }
    Ok(n)
}

/// What align and distribute place, over every layer (alignment works across layers): each
/// selected object on its own, and each raw drawing as one (#301). A raw drawing is the selected
/// raw pieces on a layer that touch, such as a fill and the strokes on its edges (ADR 0042), so a
/// shape keeps its outline where it goes.
///
/// With `outlines`, a unit's bounds are where its outlines' points are, without the width of
/// its strokes (#569): what align and distribute line up. Otherwise they are what it covers.
fn selected_units(s: &Session, outlines: bool) -> Vec<Unit> {
    let mut units: Vec<Unit> = Vec::new();
    // Per layer: each raw piece, what it covers (which says which touch) and its own bounds.
    type Piece = (Item, Rect, Rect);
    let mut raw: Vec<(LayerId, Vec<Piece>)> = Vec::new();
    for (l, e) in s.selected_elements() {
        let b = s.element_bounds_on(l, e.id);
        if b.is_empty() {
            continue;
        }
        let own = if outlines { s.element_outline_bounds_on(l, e.id) } else { b };
        if crate::merge::mergeable(&e).is_none() {
            units.push((vec![(l, e.id)], own));
            continue;
        }
        match raw.iter_mut().find(|(k, _)| *k == l) {
            Some((_, pieces)) => pieces.push(((l, e.id), b, own)),
            None => raw.push((l, vec![((l, e.id), b, own)])),
        }
    }
    for (_, pieces) in raw {
        let boxes: Vec<Rect> = pieces.iter().map(|p| p.1).collect();
        for group in crate::merge::touching_groups(&boxes) {
            let items: Vec<Item> = group.iter().filter_map(|&i| pieces.get(i).map(|p| p.0)).collect();
            let b = group.iter().filter_map(|&i| pieces.get(i)).fold(Rect::EMPTY, |r, p| r.union(&p.2));
            units.push((items, b));
        }
    }
    units
}

/// What To Stage aligns to: the stage, or inside an open symbol its own space, where the
/// symbol's registration point stands for the stage (#568): centring there centres the
/// artwork on that point, and Left and Top put its edge on it. A group or drawing object opened
/// inside a symbol is still inside that symbol.
fn stage_in_edit_space(s: &Session) -> Rect {
    if s.editing.iter().any(|l| l.symbol().is_some()) {
        Rect::new(0.0, 0.0, 0.0, 0.0)
    } else {
        Rect::new(0.0, 0.0, s.doc.stage.width as f32, s.doc.stage.height as f32)
    }
}

fn align(s: &mut Session, p: &Value, edge: Edge) -> Result<Value> {
    let units = selected_units(s, true);
    if units.is_empty() {
        return Err(EngineError::State("nothing is selected".into()));
    }
    // One element (or one raw drawing) aligns to the stage: there is nothing else to align it with.
    let to_stage = opt_bool(p, "to_stage")?.unwrap_or(units.len() == 1);
    let target = if to_stage {
        stage_in_edit_space(s)
    } else {
        units.iter().fold(Rect::EMPTY, |r, (_, b)| r.union(b))
    };
    let moves = moves_for(&units, target, edge);
    let n = translate_each(s, &moves)?;
    Ok(json!({"moved": n, "to_stage": to_stage}))
}

/// Match Size (#566): each selected object (a raw drawing as one, as align takes them) scaled
/// about its top-left corner to the largest one's width and/or height, or the stage's.
/// Objects with no extent along a matched side (a straight line along the other) keep it.
fn match_size(s: &mut Session, p: &Value, width: bool, height: bool) -> Result<Value> {
    let units = selected_units(s, true);
    if units.is_empty() {
        return Err(EngineError::State("nothing is selected".into()));
    }
    let to_stage = opt_bool(p, "to_stage")?.unwrap_or(false);
    let (w, h) = if to_stage {
        (s.doc.stage.width as f32, s.doc.stage.height as f32)
    } else {
        units.iter().fold((0.0f32, 0.0f32), |(w, h), (_, b)| (w.max(b.width()), h.max(b.height())))
    };
    const MIN: f32 = 1e-3;
    let mut by: std::collections::HashMap<Item, Affine> = std::collections::HashMap::new();
    for (items, b) in units {
        let sx = if width && b.width() > MIN { w / b.width() } else { 1.0 };
        let sy = if height && b.height() > MIN { h / b.height() } else { 1.0 };
        let m = Affine::translate(b.min.x, b.min.y).mul(&Affine::scale(sx, sy)).mul(&Affine::translate(-b.min.x, -b.min.y));
        by.extend(items.into_iter().map(|i| (i, m)));
    }
    s.each_layer(true, |s| {
        let layer = s.layer;
        Ok(json!({"transformed": apply_each(s, |id| by.get(&(layer, id)).copied().unwrap_or(Affine::IDENTITY))?}))
    })
}

/// Space Evenly (#566): the objects between the first and the last (by their left or top
/// edges) move so every gap between neighbours is the same; the outer two stay put.
fn space(s: &mut Session, horizontal: bool) -> Result<Value> {
    let mut units = selected_units(s, true);
    if units.len() < 3 {
        return Err(EngineError::State("select at least three elements to space evenly".into()));
    }
    // Where an object starts along the axis, and how long it is.
    let lo = |b: &Rect| if horizontal { (b.min.x, b.width()) } else { (b.min.y, b.height()) };
    units.sort_by(|a, b| lo(&a.1).0.total_cmp(&lo(&b.1).0));
    let (Some(first), Some(last)) = (units.first(), units.last()) else { return Ok(json!({"moved": 0})) };
    let (start, _) = lo(&first.1);
    let (last_at, last_len) = lo(&last.1);
    // In f64, so rounding doesn't add up over many objects and move the last one.
    let end = f64::from(last_at) + f64::from(last_len);
    let total: f64 = units.iter().map(|u| f64::from(lo(&u.1).1)).sum();
    let gap = (end - f64::from(start) - total) / (units.len() - 1) as f64;
    // A gap so negative that an object would pass the next one (one long object over short
    // ones) has no even spacing that keeps their order: refuse rather than shuffle them.
    if units.iter().take(units.len() - 1).any(|u| f64::from(lo(&u.1).1) + gap < 0.0) {
        return Err(EngineError::State("these objects overlap too much to space evenly in their order".into()));
    }
    let mut at = f64::from(start);
    let mut moves: Vec<(Item, Vec2)> = Vec::new();
    for (items, b) in &units {
        let (l, n) = lo(b);
        let d = (at - f64::from(l)) as f32;
        let d = if horizontal { Vec2::new(d, 0.0) } else { Vec2::new(0.0, d) };
        moves.extend(items.iter().map(|id| (*id, d)));
        at += f64::from(n) + gap;
    }
    let n = translate_each(s, &moves)?;
    Ok(json!({"moved": n}))
}

fn distribute(s: &mut Session, horizontal: bool) -> Result<Value> {
    let mut units = selected_units(s, true);
    if units.len() < 3 {
        return Err(EngineError::State("select at least three elements to distribute".into()));
    }
    let key = |b: &Rect| if horizontal { b.center().x } else { b.center().y };
    units.sort_by(|a, b| key(&a.1).total_cmp(&key(&b.1)));
    let (Some(first), Some(last)) = (units.first(), units.last()) else { return Ok(json!({"moved": 0})) };
    let (a, z) = (key(&first.1), key(&last.1));
    let step = (z - a) / (units.len() - 1) as f32;
    let moves: Vec<(Item, Vec2)> = units
        .iter()
        .enumerate()
        .flat_map(|(i, (items, b))| {
            let d = a + step * i as f32 - key(b);
            let d = if horizontal { Vec2::new(d, 0.0) } else { Vec2::new(0.0, d) };
            items.iter().map(move |id| (*id, d))
        })
        .collect();
    let n = translate_each(s, &moves)?;
    Ok(json!({"moved": n}))
}

#[cfg(test)]
mod native_clipboard_tests {
    use super::*;
    use anicraft_doc::Document;

    fn native(s: &mut Session) -> u64 {
        let layer = s.layer.0;
        s.execute("native.create_curve", &json!({"layer":layer,"points":[[10.0,20.0],[50.0,25.0],[70.0,45.0]]}))
            .expect("create native")["native"].as_u64().expect("native ID")
    }

    #[test]
    fn native_copy_paste_in_place_duplicate_and_undo() {
        let mut s = Session::new(Document::default());
        let source = native(&mut s);
        let original = s.doc.native_object(source).unwrap().clone();
        let copy = s.execute("edit.copy", &json!({"native":[source]})).expect("copy native");
        assert_eq!(copy["copied"], 1);
        assert_eq!(s.clipboard.len(), 1);
        let paste = s.execute("edit.paste_in_place", &json!({"float":true})).expect("paste in place");
        let pasted = paste["native_pasted"][0].as_u64().unwrap();
        assert_ne!(pasted, source);
        let inserted = s.doc.native_object(pasted).unwrap();
        assert_eq!(inserted.transform, original.transform, "paste in place keeps world transform");
        assert_eq!(inserted.curve_file["format"], original.curve_file["format"]);
        assert_eq!(inserted.owner, original.owner);
        assert_eq!(inserted.keyed, original.keyed);
        assert!(s.timeline().layer(s.layer).unwrap().keyframe_at(s.frame).unwrap().native_ids.contains(&pasted));
        s.undo().expect("undo native paste");
        assert!(s.doc.native_object(pasted).is_none());
        s.redo().expect("redo native paste");
        assert!(s.doc.native_object(pasted).is_some());
        let duplicate = s.execute("edit.duplicate", &json!({"native":[source],"dx":14,"dy":-6})).expect("duplicate native");
        let dupe = duplicate["native_created"][0].as_u64().unwrap();
        assert_ne!(dupe, source);
        let moved = s.doc.native_object(dupe).unwrap().transform.translation();
        let initial = original.transform.translation();
        assert!((moved.x - initial.x - 14.0).abs() < 0.001);
        assert!((moved.y - initial.y + 6.0).abs() < 0.001);
        assert_eq!(s.clipboard.len(), 1, "Duplicate must not replace Copy buffer");
    }

    #[test]
    fn native_cut_and_cross_document_paste_keep_document_ownership() {
        let mut a = Session::new(Document::default());
        let source = native(&mut a);
        let cut = a.execute("edit.cut", &json!({"native":[source]})).expect("cut native");
        assert_eq!(cut["cut"], 1);
        assert!(a.doc.native_object(source).is_none());
        a.undo().expect("undo cut");
        assert!(a.doc.native_object(source).is_some());
        let mut b = Session::new(Document::default());
        let target_layer = b.layer;
        b.take_shared(&mut a);
        let pasted = b.execute("edit.paste_in_place", &json!({})).expect("paste another document");
        let id = pasted["native_pasted"][0].as_u64().unwrap();
        assert_eq!(b.doc.native_object(id).unwrap().owner, NativeOwner::Layer(target_layer));
        assert!(b.doc.validate_native_objects().is_ok());
    }

    #[test]
    fn mixed_ordinary_and_native_selection_uses_one_shared_clipboard() {
        let mut s = Session::new(Document::default());
        let source = native(&mut s);
        s.execute("draw.rect", &json!({"x":3,"y":4,"w":20,"h":15,"object":true})).expect("ordinary rectangle");
        assert!(!s.selection.is_empty());
        let copied = s.execute("edit.copy", &json!({"native":[source]})).expect("copy mixed");
        assert_eq!(copied["copied"], 2);
        let pasted = s.execute("edit.paste_in_place", &json!({"float":true})).expect("paste mixed");
        assert_eq!(pasted["pasted"].as_array().unwrap().len(), 1);
        assert_eq!(pasted["native_pasted"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn system_clipboard_text_changes_with_each_copy_and_imports_latest_artwork() {
        let mut source = Session::new(Document::default());
        let first = native(&mut source);
        let second = native(&mut source);
        source.execute("edit.copy", &json!({"native":[first]})).expect("copy first");
        let first_text = source.system_clipboard_text(false).expect("first OS payload");
        source.execute("edit.copy", &json!({"native":[second]})).expect("copy second");
        let second_text = source.system_clipboard_text(false).expect("second OS payload");
        assert_ne!(first_text, second_text, "the OS clipboard must be replaced with the newly selected object");
        assert!(Session::is_system_clipboard_text(&second_text));
        let mut destination = Session::new(Document::default());
        assert_eq!(destination.import_system_clipboard_text(&second_text), Some("artwork"));
        assert_eq!(destination.clipboard.native.len(), 1);
        assert_eq!(destination.clipboard.native[0].object.id, second);
        let pasted = destination.execute("edit.paste_in_place", &json!({})).expect("paste imported clipboard");
        assert_eq!(pasted["native_pasted"].as_array().unwrap().len(), 1);
        assert!(destination.doc.validate_native_objects().is_ok());
        let valid = destination.clipboard.native[0].object.id;
        assert_eq!(destination.import_system_clipboard_text("AniCraft clipboard v1\n{garbage"), None);
        assert_eq!(destination.clipboard.native[0].object.id, valid, "a malformed external payload does not overwrite the clipboard");
    }

    #[test]
    fn system_clipboard_frames_are_separate_from_artwork() {
        let mut source = Session::new(Document::default());
        let original = native(&mut source);
        source.execute("edit.copy", &json!({"native":[original]})).expect("copy artwork");
        source.execute("draw.rect", &json!({"x":0,"y":0,"w":30,"h":20})).expect("draw frame contents");
        source.execute("timeline.copy_frames", &json!({"frame":0,"count":1})).expect("copy frames");
        let text = source.system_clipboard_text(true).expect("frame OS clipboard");
        let mut destination = Session::new(Document::default());
        let art = native(&mut destination);
        destination.execute("edit.copy", &json!({"native":[art]})).expect("copy other artwork");
        assert_eq!(destination.import_system_clipboard_text(&text), Some("frames"));
        assert_eq!(destination.clipboard.native[0].object.id, art, "imported frames cannot erase copied artwork");
        assert!(!destination.frame_clipboard.is_empty());
    }

    #[test]
    fn two_native_objects_paste_as_two_new_objects() {
        let mut s = Session::new(Document::default());
        let first = native(&mut s);
        let second = native(&mut s);
        s.execute("edit.copy", &json!({"native":[first,second]})).expect("copy two native");
        let pasted = s.execute("edit.paste_in_place", &json!({})).expect("paste two native");
        let ids = pasted["native_pasted"].as_array().expect("IDs");
        assert_eq!(ids.len(), 2);
        assert_ne!(ids[0], ids[1]);
        assert_eq!(s.doc.native_objects.len(), 4);
        assert!(s.doc.validate_native_objects().is_ok());
    }
}
