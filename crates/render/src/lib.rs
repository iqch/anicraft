//! AniCraft CPU oracle renderer (layer L2).
//!
//! Deterministic: the same display list and view always produce the same bytes, whatever the
//! thread count. Each output row is written by exactly one task and shapes composite in order.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod paint;
pub mod raster;
pub mod stroke;
pub mod filters;
pub mod hairline;
pub mod html;
pub mod lottie;
mod lottie_keys;
pub mod svg;
pub mod warp;
pub mod motion_blur;
#[cfg(not(target_arch = "wasm32"))]
pub mod lifecycle_trace;

use anicraft_doc::{BitmapId, BlendMode, ColorTransform, DisplayItem, DisplayList, Document, LayerFx, LayerId, LayerKind, MaskMode, Paint, Rgba, evaluate};
use serde_json::Value;
use std::sync::Arc;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{Mutex, OnceLock};
#[cfg(not(target_arch = "wasm32"))]
use std::collections::VecDeque;
use anicraft_geom::{Affine, FillRule, Rect, Vec2};
use paint::{Premul, Shader, premultiply};
use raster::{Coverage, IRect};
use rayon::prelude::*;

/// Largest surface we allocate (pixels): 4096 × 4096.
pub const MAX_PIXELS: u64 = 4096 * 4096;
/// Flattening tolerance in output pixels.
pub const TOLERANCE: f32 = 0.1;

#[derive(Debug, thiserror::Error)]
pub enum RenderError {
    #[error("image {0}×{1} is too large (limit {MAX_PIXELS} pixels)")]
    TooLarge(u32, u32),
    #[error("PNG encoding failed: {0}")]
    Png(String),
    #[error("ComposeCraft FX failed: {0}")]
    Composition(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// Premultiplied f32 RGBA surface.
#[derive(Clone, Debug, PartialEq)]
pub struct Pixmap {
    pub width: u32,
    pub height: u32,
    pub data: Vec<Premul>,
}

impl Pixmap {
    pub fn new(width: u32, height: u32) -> Result<Pixmap, RenderError> {
        let n = u64::from(width) * u64::from(height);
        if n > MAX_PIXELS {
            return Err(RenderError::TooLarge(width, height));
        }
        Ok(Pixmap { width, height, data: vec![[0.0; 4]; n as usize] })
    }

    pub fn fill(&mut self, c: Rgba) {
        let p = premultiply(c);
        self.data.fill(p);
    }

    /// Straight-alpha 8-bit RGBA bytes.
    pub fn to_rgba8(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.data.len() * 4);
        for p in &self.data {
            let a = p[3].clamp(0.0, 1.0);
            let un = |v: f32| if a > 1e-6 { (v / a).clamp(0.0, 1.0) } else { 0.0 };
            let q = |v: f32| (v * 255.0 + 0.5) as u8;
            out.extend_from_slice(&[q(un(p[0])), q(un(p[1])), q(un(p[2])), q(a)]);
        }
        out
    }

    /// Premultiplied 8-bit RGBA (what GPU textures with premultiplied alpha expect).
    pub fn to_premul_rgba8(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.data.len() * 4);
        for p in &self.data {
            let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            out.extend_from_slice(&[q(p[0]), q(p[1]), q(p[2]), q(p[3])]);
        }
        out
    }

    pub fn encode_png(&self) -> Result<Vec<u8>, RenderError> {
        encode_png(self.width, self.height, &self.to_rgba8())
    }

    pub fn pixel(&self, x: u32, y: u32) -> Option<Premul> {
        if x >= self.width || y >= self.height {
            return None;
        }
        self.data.get(y as usize * self.width as usize + x as usize).copied()
    }
}

/// Encodes straight-alpha RGBA8 as PNG.
pub fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, RenderError> {
    let img = craft_image_codecs::Image::from_u8(width, height, craft_image_codecs::ChannelLayout::Rgba, rgba.to_vec())
        .map_err(|e| RenderError::Png(e.to_string()))?;
    craft_image_codecs::encode(&img, craft_image_codecs::Format::Png, &craft_image_codecs::EncodeOptions::default())
        .map_err(|e| RenderError::Png(e.to_string()))
}

/// Where and how to draw.
#[derive(Clone, Copy, Debug)]
pub struct View {
    /// Stage → pixel transform.
    pub transform: Affine,
    pub width: u32,
    pub height: u32,
    /// Fill colour before drawing (`None` = transparent).
    pub background: Option<Rgba>,
}

impl View {
    /// The whole stage at `scale`.
    pub fn stage(doc: &Document, scale: f32) -> View {
        let s = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
        View {
            transform: Affine::scale(s, s),
            width: ((doc.stage.width as f32 * s).round() as u32).max(1),
            height: ((doc.stage.height as f32 * s).round() as u32).max(1),
            background: Some(doc.stage.background),
        }
    }
}

/// Statistics from one render (for the status bar and perf logs).
#[derive(Clone, Copy, Debug, Default)]
pub struct RenderStats {
    pub items: usize,
    pub drawn: usize,
    /// Items skipped because they lie outside the view.
    pub culled: usize,
    pub edges: usize,
    pub pixels_touched: u64,
}

/// Renders frame `frame` of `doc` at `scale` with the stage background.
pub fn render_frame(doc: &Document, frame: u32, scale: f32) -> Result<Pixmap, RenderError> {
    render_frame_with_background(doc, frame, scale, Some(doc.stage.background))
}

/// Background-aware CPU movie renderer, shared by the single-frame and animated exporters.
pub fn render_frame_with_background(doc: &Document, frame: u32, scale: f32, background: Option<Rgba>) -> Result<Pixmap, RenderError> {
    render_frame_with_background_noting(doc, frame, scale, background).map(|(pixels, _)| pixels)
}

/// Render once and report whether any display list used by the frame exhausted
/// its evaluation budget. Temporal samples contribute to the same flag.
pub fn render_frame_with_background_noting(doc: &Document, frame: u32, scale: f32, background: Option<Rgba>) -> Result<(Pixmap, bool), RenderError> {
    let composed = prepare_linked_scene_movieclips(doc, frame)?;
    let doc = composed.as_ref().unwrap_or(doc);
    let (scene, local) = doc.locate(frame);
    let mut view = View::stage(doc, scale);
    view.background = background;
    if doc.timeline(scene).layers.iter().any(|layer| layer.visible && !layer.editor_only && layer.motion_blur.valid() && layer.motion_blur.enabled && layer.motion_blur.shutter > 0.0 && matches!(layer.kind, LayerKind::Normal | LayerKind::Armature | LayerKind::Folder)) {
        let left_out = std::sync::atomic::AtomicBool::new(false);
        let pixels = motion_blur::render_view_motion_blur_noting(doc, frame, &view, true, true, &left_out)?;
        return Ok((pixels, left_out.load(std::sync::atomic::Ordering::Relaxed)));
    }
    let display = evaluate(doc, frame);
    let left_out = display.left_out;
    let fx_layers = active_layer_fx(doc, scene);
    let (pixels, _) = if fx_layers.is_empty() {
        render(&display, &view)?
    } else {
        render_with_layer_fx(doc, scene, FxClock::new(frame as i32, f64::from(local)), &display, &view, &fx_layers)?
    };
    Ok((pixels, left_out))
}


// The source of a linked MovieClip is immutable while its host instance moves.
// Cache the *finished, FX-composited* source pixels by source identity, source frame
// and live USD generations, not by the host Document state or instance transform.
// Keep the source Arc alive to prevent pointer reuse and bound decoded+PNG memory.
#[cfg(not(target_arch = "wasm32"))]
const LINKED_SCENE_CACHE_BYTES: usize = 192 * 1024 * 1024;

#[cfg(not(target_arch = "wasm32"))]
struct LinkedSceneImage {
    source: Arc<Document>,
    scene: usize,
    frame: u32,
    overrides: Vec<(anicraft_doc::SymbolId, anicraft_doc::SymbolId, u64)>,
    image: Arc<anicraft_doc::Bitmap>,
}

#[cfg(not(target_arch = "wasm32"))]
fn linked_scene_images() -> &'static Mutex<VecDeque<LinkedSceneImage>> {
    static IMAGES: OnceLock<Mutex<VecDeque<LinkedSceneImage>>> = OnceLock::new();
    IMAGES.get_or_init(|| Mutex::new(VecDeque::new()))
}

#[cfg(not(target_arch = "wasm32"))]
fn linked_scene_cached(source: &Arc<Document>, scene: usize, frame: u32,
    overrides: &[(anicraft_doc::SymbolId, anicraft_doc::SymbolId, u64)]) -> Option<Arc<anicraft_doc::Bitmap>> {
    let mut cache = linked_scene_images().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let at = cache.iter().position(|entry| Arc::ptr_eq(&entry.source, source)
        && entry.scene == scene && entry.frame == frame && entry.overrides == overrides)?;
    let entry = cache.remove(at)?;
    let image = Arc::clone(&entry.image);
    cache.push_back(entry);
    Some(image)
}

#[cfg(not(target_arch = "wasm32"))]
fn remember_linked_scene(source: &Arc<Document>, scene: usize, frame: u32,
    overrides: Vec<(anicraft_doc::SymbolId, anicraft_doc::SymbolId, u64)>, image: Arc<anicraft_doc::Bitmap>) -> Arc<anicraft_doc::Bitmap> {
    let mut cache = linked_scene_images().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(at) = cache.iter().position(|entry| Arc::ptr_eq(&entry.source, source)
        && entry.scene == scene && entry.frame == frame && entry.overrides == overrides) {
        if let Some(entry) = cache.remove(at) {
            let existing = Arc::clone(&entry.image);
            cache.push_back(entry);
            return existing;
        }
    }
    cache.push_back(LinkedSceneImage { source: Arc::clone(source), scene, frame, overrides, image: Arc::clone(&image) });
    let mut bytes: usize = cache.iter().map(|entry| entry.image.png.len().saturating_add(
        entry.image.width as usize * entry.image.height as usize * 4)).sum();
    while bytes > LINKED_SCENE_CACHE_BYTES && cache.len() > 1 {
        if let Some(old) = cache.pop_front() {
            bytes = bytes.saturating_sub(old.image.png.len().saturating_add(
                old.image.width as usize * old.image.height as usize * 4));
        }
    }
    image
}

/// Prepare one complete source-scene picture per placed scene MovieClip before
/// the normal host DisplayList is evaluated. Flattening the foreign Timeline
/// directly discards its layer FX and all Document-owned Native NURBS. A temporary
/// bitmap symbol instead gives the host a correctly filtered, native-resolution
/// scene while preserving its instance transform and layer stacking. The bitmap,
/// like the resolved foreign scene itself, is never serialized.
pub fn prepare_linked_scene_movieclips(doc: &Document, frame: u32) -> Result<Option<Document>, RenderError> {
    if doc.resolved_scene_sources.is_empty() { return Ok(None); }
    let (scene_index, local_frame) = doc.locate(frame);
    let timeline = doc.timeline(scene_index);
    let mut prepared: Option<Document> = None;
    for (i, binding) in doc.resolved_scene_sources.iter().enumerate() {
        let Some(original_scene) = binding.document.scenes.get(binding.scene) else { continue };
        let mut playhead = None;
        for layer in &timeline.layers {
            if !layer.visible || layer.editor_only { continue; }
            let Some(shown_at) = layer.displayed_frame(local_frame) else { continue };
            let Some(key) = layer.keyframe_at(shown_at) else { continue };
            for element in &key.elements {
                if let anicraft_doc::ElementKind::Symbol { symbol, playback, .. } = &element.kind {
                    if *symbol == binding.symbol {
                        // MovieClip elapsed time is local to the instance exposure.
                        let elapsed = local_frame.saturating_sub(key.start) as f32;
                        playhead = playback.sample(elapsed, original_scene.frame_count());
                        break;
                    }
                }
            }
            if playhead.is_some() { break; }
        }
        let Some(time) = playhead else { continue };
        let source_frame = (time.floor() as u32).min(original_scene.frame_count().saturating_sub(1));
        // The clip's imported Document is an immutable snapshot. Host-side USD
        // camera controls and Hydra render results live in resolved_symbols, not
        // in that snapshot. Resolve only the matching USD definitions into an
        // ephemeral source copy so the clip's final pixels use the current image.
        let mut live_source = None;
        let mut latest: std::collections::BTreeMap<anicraft_doc::SymbolId, &anicraft_doc::Symbol> = std::collections::BTreeMap::new();
        for &(foreign_id, host_id) in &binding.usd_symbols {
            let Some(symbol) = doc.symbol(host_id).filter(|symbol| symbol.usd.is_some()) else { continue };
            let generation = symbol.usd.as_ref().map_or(0, |usd| usd.cache_generation);
            if latest.get(&foreign_id).is_none_or(|existing| existing.usd.as_ref().map_or(0, |usd| usd.cache_generation) < generation) {
                latest.insert(foreign_id, symbol);
            }
        }
        // The tuple includes the winning host definition: an instance position
        // change cannot invalidate these pixels; an updated Hydra image does.
        let overrides: Vec<_> = latest.iter().map(|(&foreign, symbol)|
            (foreign, symbol.id, symbol.usd.as_ref().map_or(0, |usd| usd.cache_generation))).collect();
        #[cfg(not(target_arch = "wasm32"))]
        let hit = linked_scene_cached(&binding.document, binding.scene, source_frame, &overrides);
        #[cfg(target_arch = "wasm32")]
        let hit: Option<Arc<anicraft_doc::Bitmap>> = None;
        if hit.is_none() { for (foreign_id, host_symbol) in latest {
            let source = live_source.get_or_insert_with(|| binding.document.as_ref().clone());
            let Some(original) = source.library.iter_mut().find(|symbol| symbol.id == foreign_id) else { continue };
            let target = Arc::make_mut(original);
            target.usd = host_symbol.usd.clone();
            // usd.cache also changes the child rectangle's Bitmap fill and
            // image-to-object matrix; its old paint cannot render new pixels.
            if let (Some(host_layer), Some(target_layer)) = (host_symbol.timeline.layers.first(), target.timeline.layers.first_mut()) {
                if let (Some(host_key), Some(target_key)) = (host_layer.keyframes.first(), Arc::make_mut(target_layer).keyframes.first_mut()) {
                    if let (Some(host_element), Some(target_element)) = (host_key.elements.first(), Arc::make_mut(target_key).elements.first_mut()) {
                        if let (anicraft_doc::ElementKind::Shape(host_shape), anicraft_doc::ElementKind::Shape(target_shape)) =
                            (&host_element.kind, &mut Arc::make_mut(target_element).kind) {
                            target_shape.fill = host_shape.fill.clone();
                        }
                    }
                }
            }
        }
        }
        let bitmap_id = anicraft_doc::BitmapId(u64::MAX.saturating_sub(i as u64));
        let shared = if let Some(cached) = hit { cached } else {
            let source = live_source.as_ref().unwrap_or(binding.document.as_ref());
            let source_scene = &source.scenes[binding.scene];
            let source_view = View { transform: Affine::IDENTITY,
                width: source.stage.width.max(1), height: source.stage.height.max(1), background: None };
            let has_blur = source.timeline(binding.scene).layers.iter().any(|layer| layer.visible && !layer.editor_only && layer.motion_blur.enabled && layer.motion_blur.shutter > 0.0);
            let picture = if has_blur {
                motion_blur::render_view_motion_blur_with_filters(source, source.scene_start(binding.scene).saturating_add(source_frame), &source_view, true, true)?
            } else {
                let source_display = anicraft_doc::evaluate_scene_camera(source, binding.scene, source_frame);
                let source_fx = active_layer_fx(source, binding.scene);
                if source_fx.is_empty() { render(&source_display, &source_view)?.0 }
                else { render_with_layer_fx(source, binding.scene,
                    FxClock::new(source_frame as i32, 0.0), &source_display, &source_view, &source_fx)?.0 }
            };
            let Some(bitmap) = anicraft_doc::Bitmap::from_rgba(anicraft_doc::BitmapId(0),
                format!("Referenced scene {}", source_scene.name), picture.width, picture.height, picture.to_rgba8())
            else { return Err(RenderError::TooLarge(picture.width, picture.height)); };
            let image = Arc::new(bitmap);
            #[cfg(not(target_arch = "wasm32"))]
            let image = remember_linked_scene(&binding.document, binding.scene, source_frame, overrides, image);
            image
        };
        // The prepared host may have multiple linked scenes. Give each a local
        // BitmapId but share the immutable encoded and decoded source bytes.
        let mut bitmap = (*shared).clone();
        bitmap.id = bitmap_id;
        let host = prepared.get_or_insert_with(|| doc.clone());
        host.resolved_bitmaps.push(std::sync::Arc::new(bitmap));
        if let Some(symbol) = host.resolved_symbols.iter_mut().find(|symbol| symbol.id == binding.symbol) {
            let mut layer = anicraft_doc::Layer::new(anicraft_doc::LayerId(u64::MAX.saturating_sub(10000 + i as u64)), "Composited referenced scene");
            if let Some(key) = layer.keyframe_mut(0) {
                key.duration = u32::MAX;
                key.elements.push(std::sync::Arc::new(anicraft_doc::Element {
                    id: anicraft_doc::ElementId(u64::MAX.saturating_sub(20000 + i as u64)),
                    name: binding.document.scenes[binding.scene].name.clone(), transform: Affine::IDENTITY,
                    color: anicraft_doc::ColorEffect::default(),
                    kind: anicraft_doc::ElementKind::Shape(anicraft_doc::Shape {
                        path: std::sync::Arc::new(anicraft_geom::Path::rect(0.0, 0.0, shared.width as f32, shared.height as f32)),
                        fill: Some(anicraft_doc::Paint::Bitmap { bitmap: bitmap_id, repeat: false, matrix: Affine::IDENTITY }),
                        stroke: None, fill_rule: anicraft_geom::FillRule::NonZero, merge: false, warp: None,
                    }),
                }));
            }
            std::sync::Arc::make_mut(symbol).timeline = anicraft_doc::Timeline { layers: vec![std::sync::Arc::new(layer)] };
        }
    }
    Ok(prepared)
}

/// Whether an authored scene can enter the embedded compositor. This deliberately
/// follows the same visible/enabled predicate as the Stage and CPU layer renderer.
pub fn scene_uses_composecraft_fx(doc: &Document, scene: usize) -> bool {
    doc.timeline(scene).layers.iter().any(|layer| layer.visible && !layer.editor_only && layer.fx_stack.iter().any(|fx| fx.enabled && fx.package == anicraft_doc::COMPOSECRAFT_FX_PACKAGE))
}

/// Movie export must not launch a Rayon frame fan-out around the separate ROI
/// pool when any scene uses embedded FX. Sequence exports have their own path.
pub fn movie_uses_composecraft_fx(doc: &Document) -> bool {
    (0..doc.scenes.len()).any(|scene| scene_uses_composecraft_fx(doc, scene))
}

/// Process-wide craft-compositor ROI pool statistics (CORE-R18 or newer).
#[cfg(not(target_arch = "wasm32"))]
pub fn composecraft_scheduler_stats() -> composition_engine::SchedulerStats {
    composition_engine::scheduler_stats()
}

fn active_layer_fx(doc: &Document, scene: usize) -> Vec<(LayerId, Vec<LayerFx>)> {
    doc.timeline(scene)
        .layers
        .iter()
        .filter(|layer| layer.visible && !layer.editor_only && !layer.fx_stack.is_empty())
        .map(|layer| (layer.id, layer.fx_stack.clone()))
        .collect()
}

pub(crate) fn select_layer_with_masks(mut list: DisplayList, id: LayerId) -> DisplayList {
    list.items.retain(|item| item.layer == id || item.masks.is_some());
    list
}

pub(crate) fn composite_over(dst: &mut [Premul], src: &[Premul]) {
    for (d, s) in dst.iter_mut().zip(src.iter().copied()) {
        let remain = 1.0 - s[3].clamp(0.0, 1.0);
        for c in 0..4 {
            d[c] = (s[c] + d[c] * remain).clamp(0.0, 1.0);
        }
    }
}

fn fx_float(fx: &LayerFx, key: &str, default: f32) -> f32 {
    fx.parameters.get(key).and_then(Value::as_f64).filter(|v| v.is_finite()).map(|v| v as f32).unwrap_or(default)
}

fn fx_color(fx: &LayerFx, key: &str, default: [f32; 4]) -> [f32; 4] {
    let Some(values) = fx.parameters.get(key).and_then(Value::as_array).filter(|values| values.len() == 4) else { return default; };
    let mut out = default;
    for (slot, value) in out.iter_mut().zip(values) {
        if let Some(v) = value.as_f64().filter(|v| v.is_finite()) {
            *slot = (v as f32).clamp(0.0, 1.0);
        }
    }
    out
}

fn fx_enum<'a>(fx: &'a LayerFx, key: &str, default: &'a str) -> &'a str {
    fx.parameters.get(key).and_then(Value::as_str).unwrap_or(default)
}

fn fx_texture<'a>(fx: &'a LayerFx, key: &str) -> Option<&'a str> {
    fx.parameters.get(key).and_then(Value::as_str).filter(|v| !v.trim().is_empty())
}

fn fx_spline(fx: &LayerFx, key: &str, default: &[(f32, f32)]) -> anicraft_doc::fx_curve::FxCurve {
    let fallback = serde_json::json!(default.iter().map(|&(x, y)| [x, y]).collect::<Vec<_>>());
    let mut curve = anicraft_doc::fx_curve::FxCurve::from_value(fx.parameters.get(key).unwrap_or(&fallback), &fallback);
    if key == "profile" {
        if let Some(&(x, y)) = default.first() { curve.points[0] = [x, y]; }
        if let Some(&(x, y)) = default.last() {
            let last = curve.points.len() - 1;
            curve.points[last] = [x, y];
        }
    }
    curve
}

fn sample_spline(curve: &anicraft_doc::fx_curve::FxCurve, x: f32) -> f32 { curve.sample(x) }

/// Conservative padding, in output pixels. GPU and CPU use the same FX reach.
fn fx_reach(stack: &[LayerFx], scale: f32) -> u32 {
    let mut total = 0.0f32;
    for fx in stack.iter().filter(|f| f.enabled) {
        let width = (fx_float(fx, "width", 0.0).max(0.0) * scale).min(2048.0);
        total += match fx.package.as_str() {
            "anicraft.builtin.blur" => width * 0.5 + 2.0,
            "anicraft.builtin.shadow" => width * 0.5 + fx_float(fx, "offset_x", 6.0).abs().max(fx_float(fx, "offset_y", 6.0).abs()) * scale + 2.0,
            "anicraft.builtin.environment_mapping" => width + 2.0,
            _ => 0.0,
        };
    }
    total.ceil().clamp(0.0, 4096.0) as u32
}

fn gaussian_blur(input: &[Premul], w: usize, h: usize, width: f32) -> Vec<Premul> {
    if w == 0 || h == 0 || input.len() != w * h || width <= 1.0 { return input.to_vec(); }
    let radius = (width.clamp(0.0, 64.0) * 0.5).ceil() as i32;
    let sigma = (width / 2.8).max(0.55);
    let weights: Vec<f32> = (-radius..=radius).map(|i| (-0.5 * (i as f32 / sigma).powi(2)).exp()).collect();
    let norm: f32 = weights.iter().sum::<f32>().max(1.0e-6);
    let mut horizontal = vec![[0.0f32; 4]; input.len()];
    let mut result = vec![[0.0f32; 4]; input.len()];
    for y in 0..h {
        for x in 0..w {
            let mut out = [0.0f32; 4];
            for (i, weight) in weights.iter().copied().enumerate() {
                let xx = x as i32 + i as i32 - radius;
                if xx >= 0 && (xx as usize) < w {
                    let sample = input[y * w + xx as usize];
                    for c in 0..4 { out[c] += sample[c] * weight; }
                }
            }
            horizontal[y * w + x] = out.map(|v| v / norm);
        }
    }
    for y in 0..h {
        for x in 0..w {
            let mut out = [0.0f32; 4];
            for (i, weight) in weights.iter().copied().enumerate() {
                let yy = y as i32 + i as i32 - radius;
                if yy >= 0 && (yy as usize) < h {
                    let sample = horizontal[yy as usize * w + x];
                    for c in 0..4 { out[c] += sample[c] * weight; }
                }
            }
            result[y * w + x] = out.map(|v| (v / norm).clamp(0.0, 1.0));
        }
    }
    result
}

fn apply_shadow(pm: &mut Pixmap, width: f32, offset_x: f32, offset_y: f32, tint: [f32;4]) {
    let w = pm.width as usize;
    let h = pm.height as usize;
    let mask: Vec<Premul> = pm.data.iter().map(|p| [p[3], 0.0, 0.0, p[3]]).collect();
    let blurred = gaussian_blur(&mask, w, h, width);
    let dx = offset_x.round().clamp(-128.0, 128.0) as i32;
    let dy = offset_y.round().clamp(-128.0, 128.0) as i32;
    for y in 0..h {
        for x in 0..w {
            let px = x as i32 - dx;
            let py = y as i32 - dy;
            let coverage = if px >= 0 && py >= 0 && (px as usize) < w && (py as usize) < h {
                blurred[py as usize * w + px as usize][0]
            } else { 0.0 };
            let shadow_a = (coverage * tint[3]).clamp(0.0, 1.0);
            let index = y * w + x;
            let front = pm.data[index];
            let remain = 1.0 - front[3];
            for c in 0..3 { pm.data[index][c] = (front[c] + tint[c] * shadow_a * remain).clamp(0.0, 1.0); }
            pm.data[index][3] = (front[3] + shadow_a * remain).clamp(0.0, 1.0);
        }
    }
}

fn load_fx_texture(doc: Option<&Document>, source: &str) -> Option<Arc<anicraft_doc::Pixels>> {
    if let Some(id) = source.strip_prefix("bitmap:") {
        let id = id.trim().parse::<u64>().ok()?;
        return doc.and_then(|d| d.bitmap(BitmapId(id))).and_then(|b| b.pixels());
    }
    let bytes = std::fs::read(source).ok()?;
    let bitmap = anicraft_doc::Bitmap::from_image(BitmapId(0), source, bytes).ok()?;
    bitmap.pixels()
}

fn apply_tint(pm: &mut Pixmap, tint: [f32; 4], amount: f32) {
    let factor = (amount.clamp(0.0, 1.0) * tint[3]).clamp(0.0, 1.0);
    for pixel in &mut pm.data {
        for c in 0..3 {
            pixel[c] = pixel[c] * (1.0 - factor) + tint[c] * pixel[3] * factor;
        }
    }
}

fn apply_curve_correct(pm: &mut Pixmap, curves: [&anicraft_doc::fx_curve::FxCurve; 4]) {
    // Exact neutral curves are no-ops, including linked RGB. Never recolour a layer
    // just because the white selector is active in the UI.
    if curves.iter().all(|curve| curve.points.len() == 2 && curve.points[0] == [0.0, 0.0] && curve.points[1] == [1.0, 1.0]) { return; }
    for pixel in &mut pm.data {
        let alpha = sample_spline(curves[3], pixel[3]);
        let inv = pixel[3].max(1.0e-6);
        let r = sample_spline(curves[0], (pixel[0] / inv).clamp(0.0, 1.0));
        let g = sample_spline(curves[1], (pixel[1] / inv).clamp(0.0, 1.0));
        let b = sample_spline(curves[2], (pixel[2] / inv).clamp(0.0, 1.0));
        pixel[0] = (r * alpha).clamp(0.0, alpha);
        pixel[1] = (g * alpha).clamp(0.0, alpha);
        pixel[2] = (b * alpha).clamp(0.0, alpha);
        pixel[3] = alpha;
    }
}

/// The same equirectangular spherical mapping as the GPU WGSL: bilinear samples,
/// longitude wraps, latitude clamps; the stored bitmap bytes are straight RGBA.
fn env_sample(pixels: &anicraft_doc::Pixels, u: f32, v: f32) -> [f32; 4] {
    let w = pixels.width as i32;
    let h = pixels.height as i32;
    if w <= 0 || h <= 0 { return [0.0; 4]; }
    let fx = u.rem_euclid(1.0) * w as f32 - 0.5;
    let fy = v.clamp(0.0, 1.0) * (h - 1) as f32;
    let x0 = fx.floor() as i32;
    let y0 = fy.floor() as i32;
    let tx = fx - fx.floor();
    let ty = fy - fy.floor();
    let get = |x: i32, y: i32| -> [f32;4] {
        let xx = x.rem_euclid(w);
        let yy = y.clamp(0, h - 1);
        let index = ((yy * w + xx) * 4) as usize;
        let mut color = [0.0; 4];
        for (c, value) in color.iter_mut().enumerate() {
            *value = f32::from(pixels.rgba.get(index + c).copied().unwrap_or(0)) / 255.0;
        }
        color
    };
    let a = get(x0, y0);
    let b = get(x0 + 1, y0);
    let c = get(x0, y0 + 1);
    let d = get(x0 + 1, y0 + 1);
    std::array::from_fn(|i| (a[i] * (1.0 - tx) + b[i] * tx) * (1.0 - ty) + (c[i] * (1.0 - tx) + d[i] * tx) * ty)
}

/// The EDT is only a *spatial accelerator*: it gives the closest boundary-pixel
/// seed. The final distance is evaluated against continuous contour segments.
fn edt_line(input: &[f32]) -> (Vec<f32>, Vec<usize>) {
    let n = input.len();
    if n == 0 { return (Vec::new(), Vec::new()); }
    let mut v = vec![0usize; n];
    let mut z = vec![0.0f32; n + 1];
    let mut distance = vec![0.0f32; n];
    let mut nearest = vec![0usize; n];
    let mut k = 0usize;
    z[0] = f32::NEG_INFINITY;
    z[1] = f32::INFINITY;
    for q in 1..n {
        let intersection = |a: usize| {
            (input[q] + (q as f32) * (q as f32) - input[a] - (a as f32) * (a as f32)) / (2.0 * (q - a) as f32)
        };
        let mut cut = intersection(v[k]);
        while k > 0 && cut <= z[k] {
            k -= 1;
            cut = intersection(v[k]);
        }
        if cut > z[k] {
            k += 1;
            v[k] = q;
            z[k] = cut;
            z[k + 1] = f32::INFINITY;
        } else {
            v[0] = q;
        }
    }
    k = 0;
    for (q, item) in distance.iter_mut().enumerate() {
        while z[k + 1] < q as f32 { k += 1; }
        let dx = q as f32 - v[k] as f32;
        *item = dx * dx + input[v[k]];
        nearest[q] = v[k];
    }
    (distance, nearest)
}

#[derive(Clone, Copy)]
struct ContourSegment {
    a: (f32, f32),
    b: (f32, f32),
}

impl ContourSegment {
    fn distance_squared(self, x: f32, y: f32) -> f32 {
        let dx = self.b.0 - self.a.0;
        let dy = self.b.1 - self.a.1;
        let len_squared = dx * dx + dy * dy;
        let t = if len_squared > 1.0e-12 {
            (((x - self.a.0) * dx + (y - self.a.1) * dy) / len_squared).clamp(0.0, 1.0)
        } else { 0.0 };
        let px = x - (self.a.0 + t * dx);
        let py = y - (self.a.1 + t * dy);
        px * px + py * py
    }
}

/// Trace the half-alpha isoline with marching squares. Each cell contributes
/// zero, one or two continuous line segments, with interpolated intersections.
/// A one-pixel transparent halo supplies the contour along the image edge.
fn contour_segments(input: &[Premul], w: usize, h: usize) -> (Vec<ContourSegment>, Vec<[u32; 2]>) {
    let mut segments = Vec::new();
    let mut cells = vec![[u32::MAX; 2]; (w + 1) * (h + 1)];
    let alpha_at = |x: isize, y: isize| -> f32 {
        if x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h {
            input[y as usize * w + x as usize][3].clamp(0.0, 1.0)
        } else { 0.0 }
    };
    for cy in 0..=h {
        let y = cy as isize - 1;
        for cx in 0..=w {
            let x = cx as isize - 1;
            let alphas = [alpha_at(x, y), alpha_at(x + 1, y), alpha_at(x + 1, y + 1), alpha_at(x, y + 1)];
            let positions = [
                (x as f32, y as f32),
                ((x + 1) as f32, y as f32),
                ((x + 1) as f32, (y + 1) as f32),
                (x as f32, (y + 1) as f32),
            ];
            let mut crossings = Vec::with_capacity(4);
            for edge in 0..4 {
                let next = (edge + 1) % 4;
                if (alphas[edge] >= 0.5) == (alphas[next] >= 0.5) { continue; }
                let delta = alphas[next] - alphas[edge];
                let fraction = if delta.abs() < 1.0e-6 { 0.5 } else { ((0.5 - alphas[edge]) / delta).clamp(0.0, 1.0) };
                let a = positions[edge];
                let b = positions[next];
                crossings.push((a.0 + fraction * (b.0 - a.0), a.1 + fraction * (b.1 - a.1)));
            }
            let mut push = |slot: usize, a: (f32, f32), b: (f32, f32)| {
                if segments.len() < u32::MAX as usize {
                    cells[cy * (w + 1) + cx][slot] = segments.len() as u32;
                    segments.push(ContourSegment { a, b });
                }
            };
            match crossings.as_slice() {
                [a, b] => push(0, *a, *b),
                [a, b, c, d] => {
                    // Ambiguous saddle: select the connection using the bilinear centre.
                    let center_inside = alphas.iter().sum::<f32>() * 0.25 >= 0.5;
                    if center_inside == (alphas[0] >= 0.5) {
                        push(0, *a, *b);
                        push(1, *c, *d);
                    } else {
                        push(0, *a, *d);
                        push(1, *b, *c);
                    }
                }
                _ => {}
            }
        }
    }
    (segments, cells)
}

/// Signed Euclidean distance to the *continuous* half-alpha contour, not to
/// boundary-pixel centres. This removes the scalloped normal along straight
/// diagonals which the environment reflection exaggerated into visible bands.
fn signed_distance_field(input: &[Premul], w: usize, h: usize) -> Vec<f32> {
    if w == 0 || h == 0 { return Vec::new(); }
    let big = 1.0e12f32;
    let mask: Vec<bool> = input.iter().map(|p| p[3] >= 0.5).collect();
    let (segments, cell_segments) = contour_segments(input, w, h);
    let mut seeds = vec![big; w * h];
    for y in 0..h {
        for x in 0..w {
            let opaque = mask[y * w + x];
            let edge = [(x as isize - 1, y as isize), (x as isize + 1, y as isize), (x as isize, y as isize - 1), (x as isize, y as isize + 1)]
                .iter().any(|&(nx, ny)| {
                    let other = nx >= 0 && ny >= 0 && (nx as usize) < w && (ny as usize) < h
                        && mask[ny as usize * w + nx as usize];
                    opaque != other
                });
            if edge { seeds[y * w + x] = 0.0; }
        }
    }
    let mut vertical = vec![big; w * h];
    let mut vertical_sites = vec![0usize; w * h];
    for x in 0..w {
        let column: Vec<f32> = (0..h).map(|y| seeds[y * w + x]).collect();
        let (distances, sites) = edt_line(&column);
        for y in 0..h {
            vertical[y * w + x] = distances[y];
            vertical_sites[y * w + x] = sites[y];
        }
    }
    let mut sdf = vec![0.0f32; w * h];
    for y in 0..h {
        let (distances, sites) = edt_line(&vertical[y * w..(y + 1) * w]);
        for x in 0..w {
            let sx = sites[x];
            let sy = vertical_sites[y * w + sx];
            let mut best = f32::INFINITY;
            // The closest contour segment touches a pixel near the closest
            // boundary seed. Search a slightly wider cell halo around that seed.
            for cy in (sy as isize - 3)..=(sy as isize + 2) {
                if cy < -1 || cy >= h as isize { continue; }
                for cx in (sx as isize - 3)..=(sx as isize + 2) {
                    if cx < -1 || cx >= w as isize { continue; }
                    let index = (cy + 1) as usize * (w + 1) + (cx + 1) as usize;
                    for &segment in &cell_segments[index] {
                        if let Some(line) = segments.get(segment as usize) {
                            best = best.min(line.distance_squared(x as f32, y as f32));
                        }
                    }
                }
            }
            let d = if best.is_finite() { best.sqrt() } else { (distances[x].sqrt() - 0.5).max(0.0) };
            sdf[y * w + x] = if mask[y * w + x] { -d } else { d };
        }
    }
    sdf
}

fn bilinear_distance(field: &[f32], w: usize, h: usize, x: f32, y: f32) -> f32 {
    let xx = x.clamp(0.0, (w - 1) as f32);
    let yy = y.clamp(0.0, (h - 1) as f32);
    let (x0, y0) = (xx.floor() as usize, yy.floor() as usize);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (tx, ty) = (xx - x0 as f32, yy - y0 as f32);
    let a = field[y0 * w + x0] * (1.0 - tx) + field[y0 * w + x1] * tx;
    let b = field[y1 * w + x0] * (1.0 - tx) + field[y1 * w + x1] * tx;
    a * (1.0 - ty) + b * ty
}

fn env_surface_color(env: &anicraft_doc::Pixels, profile: &anicraft_doc::fx_curve::FxCurve, radius: f32, distance: f32, outward: (f32, f32), inset: bool, angle: f32) -> [f32; 4] {
    // Inset: front-facing interior until the last radius at the edge.
    // Outset: front-facing interior, bevel only in the exterior extension.
    let near_rim = if inset { (-distance).max(0.0) } else { distance.max(0.0) };
    let mut normal = [0.0f32, 0.0, 1.0];
    if near_rim <= radius && radius > 1.0e-5 && (inset || distance >= 0.0) {
        let t = (near_rim / radius).clamp(0.0, 1.0);
        let dt = 0.01;
        let slope = (sample_spline(profile, (t + dt).min(1.0)) - sample_spline(profile, (t - dt).max(0.0))) / (2.0 * dt);
        let k = (-slope * 1.5).clamp(-8.0, 8.0);
        let norm = (1.0 + k * k).sqrt();
        normal = [outward.0 * k / norm, outward.1 * k / norm, 1.0 / norm];
    }
    let (sin_a, cos_a) = angle.to_radians().sin_cos();
    let nx = normal[0] * cos_a - normal[1] * sin_a;
    let ny = normal[0] * sin_a + normal[1] * cos_a;
    let u = 0.5 + nx.atan2(normal[2]) / std::f32::consts::TAU;
    let v = ny.clamp(-1.0, 1.0).acos() / std::f32::consts::PI;
    env_sample(env, u, v)
}

fn apply_environment_mapping(pm: &mut Pixmap, width: f32, inset: bool, env: &anicraft_doc::Pixels, profile: &anicraft_doc::fx_curve::FxCurve, angle: f32) {
    if pm.width == 0 || pm.height == 0 || env.width == 0 || env.height == 0 { return; }
    let (w, h) = (pm.width as usize, pm.height as usize);
    let radius = width.max(0.0).min(2048.0);
    let input = pm.data.clone();
    let sdf = signed_distance_field(&input, w, h);
    let taps = [(-0.25f32, -0.25f32), (0.25, -0.25), (-0.25, 0.25), (0.25, 0.25)];
    for y in 0..h {
        for x in 0..w {
            let index = y * w + x;
            let source_alpha = input[index][3];
            if inset && source_alpha == 0.0 { pm.data[index] = [0.0; 4]; continue; }
            let mut sum = [0.0f32; 4];
            for &(ox, oy) in &taps {
                let px = x as f32 + ox;
                let py = y as f32 + oy;
                let d = bilinear_distance(&sdf, w, h, px, py);
                // SDF-feather integrates coverage at four subpixel positions.
                let coverage = if inset {
                    source_alpha
                } else if d < 0.0 {
                    source_alpha
                } else if radius > 0.0 {
                    (radius + 0.5 - d).clamp(0.0, 1.0)
                } else { 0.0 };
                if coverage <= 0.0 { continue; }
                // Signed-distance gradient gives a smooth outward normal across
                // neighboring triangles and tiled geometry; no nearest-pixel staircase.
                let gx = bilinear_distance(&sdf, w, h, px + 0.5, py) - bilinear_distance(&sdf, w, h, px - 0.5, py);
                let gy = bilinear_distance(&sdf, w, h, px, py + 0.5) - bilinear_distance(&sdf, w, h, px, py - 0.5);
                let length = gx.hypot(gy);
                let outward = if length > 1.0e-5 { (gx / length, gy / length) } else { (0.0, -1.0) };
                let sampled = env_surface_color(env, profile, radius, d, outward, inset, angle);
                let alpha = (coverage * sampled[3]).clamp(0.0, 1.0);
                for c in 0..3 { sum[c] += sampled[c] * alpha * 0.25; }
                sum[3] += alpha * 0.25;
            }
            pm.data[index] = sum;
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn composecraft_error_queue() -> &'static Mutex<VecDeque<String>> {
    static QUEUE: OnceLock<Mutex<VecDeque<String>>> = OnceLock::new();
    QUEUE.get_or_init(|| Mutex::new(VecDeque::new()))
}

#[cfg(not(target_arch = "wasm32"))]
fn report_composecraft_error(message: String) {
    let mut queue = composecraft_error_queue().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if queue.iter().any(|existing| existing == &message) { return; }
    if queue.len() == 128 { queue.pop_front(); }
    queue.push_back(message);
}

#[cfg(not(target_arch = "wasm32"))]
pub fn drain_composecraft_fx_errors() -> Vec<String> {
    composecraft_error_queue().lock().unwrap_or_else(|poisoned| poisoned.into_inner()).drain(..).collect()
}

#[cfg(not(target_arch = "wasm32"))]
fn composecraft_stage_bounds(pm: &Pixmap, doc: &Document, view: &View) -> Result<Option<(u32, u32, u32, u32, Affine)>, String> {
    if doc.stage.width == 0 || doc.stage.height == 0 { return Ok(None); }
    let inverse = view.transform.inverse().ok_or("Stage transform is not invertible")?;
    let width = doc.stage.width as f32;
    let height = doc.stage.height as f32;
    let corners = [
        view.transform.apply(Vec2::new(0.0, 0.0)),
        view.transform.apply(Vec2::new(width, 0.0)),
        view.transform.apply(Vec2::new(0.0, height)),
        view.transform.apply(Vec2::new(width, height)),
    ];
    if corners.iter().any(|point| !point.x.is_finite() || !point.y.is_finite()) { return Err("Stage transform has non-finite coordinates".into()); }
    let x0 = corners.iter().map(|point| point.x).fold(f32::INFINITY, f32::min).floor().clamp(0.0, pm.width as f32) as u32;
    let x1 = corners.iter().map(|point| point.x).fold(f32::NEG_INFINITY, f32::max).ceil().clamp(0.0, pm.width as f32) as u32;
    let y0 = corners.iter().map(|point| point.y).fold(f32::INFINITY, f32::min).floor().clamp(0.0, pm.height as f32) as u32;
    let y1 = corners.iter().map(|point| point.y).fold(f32::NEG_INFINITY, f32::max).ceil().clamp(0.0, pm.height as f32) as u32;
    if x0 >= x1 || y0 >= y1 { return Ok(None); }
    Ok(Some((x0, y0, x1, y1, inverse)))
}

#[cfg(not(target_arch = "wasm32"))]
fn composecraft_stage_contains(mask: Option<(Affine, f32, f32)>, x: u32, y: u32) -> bool {
    let Some((inverse, stage_width, stage_height)) = mask else { return true; };
    let point = inverse.apply(Vec2::new(x as f32 + 0.5, y as f32 + 0.5));
    point.x >= 0.0 && point.y >= 0.0 && point.x < stage_width && point.y < stage_height
}

#[cfg(not(target_arch = "wasm32"))]
fn composecraft_stage_input(pm: &Pixmap, x0: u32, y0: u32, x1: u32, y1: u32, mask: Option<(Affine, f32, f32)>, transfer: impl Fn(Premul) -> Premul + Sync) -> Vec<Premul> {
    let width = (x1 - x0) as usize;
    let height = (y1 - y0) as usize;
    if width == 0 || height == 0 { return Vec::new(); }
    let mut input = vec![[0.0; 4]; width * height];
    input.par_chunks_mut(width).enumerate().for_each(|(row, dest)| {
        let y = y0 + row as u32;
        let start = y as usize * pm.width as usize + x0 as usize;
        for (column, pixel) in dest.iter_mut().enumerate() {
            let x = x0 + column as u32;
            if composecraft_stage_contains(mask, x, y) { *pixel = transfer(pm.data[start + column]); }
        }
    });
    input
}

#[cfg(not(target_arch = "wasm32"))]
fn composecraft_linear_to_srgb(value: f32) -> f32 {
    if value <= 0.0031308 { value * 12.92 } else { 1.055 * value.powf(1.0 / 2.4) - 0.055 }
}

#[cfg(not(target_arch = "wasm32"))]
fn composecraft_convert_premul(pixel: Premul, transfer: fn(f32) -> f32) -> Premul {
    let alpha = pixel[3];
    if alpha <= 0.0 { return [0.0; 4]; }
    [transfer(pixel[0] / alpha) * alpha, transfer(pixel[1] / alpha) * alpha, transfer(pixel[2] / alpha) * alpha, alpha]
}

#[cfg(not(target_arch = "wasm32"))]
fn render_composecraft_fx(pm: &mut Pixmap, doc: Option<&Document>, view: Option<&View>, script: &Value, clock: FxClock, fields: Option<&Value>, fx_instance: Option<u64>, layer_hint: Option<LayerId>) -> Result<(), String> {
    let target_layer = layer_hint.or_else(|| match (doc, fx_instance) {
        (Some(document), Some(instance)) => document.scenes.iter().flat_map(|scene| scene.resolved_timeline.as_ref().unwrap_or(&scene.timeline).layers.iter()).find(|layer| {
            layer.fx_stack.iter().any(|fx| fx.instance_id == instance && fx.package == anicraft_doc::COMPOSECRAFT_FX_PACKAGE)
        }).map(|layer| layer.id),
        _ => None,
    });
    let context = composecraft_context_in_layer(clock, doc, target_layer, fields)?;
    let stage = match (doc, view) {
        (Some(document), Some(render_view)) => composecraft_stage_bounds(pm, document, render_view)?.map(|(x0, y0, x1, y1, inverse)| (x0, y0, x1, y1, Some((inverse, document.stage.width as f32, document.stage.height as f32)))),
        _ => Some((0, 0, pm.width, pm.height, None)),
    };
    let Some((x0, y0, x1, y1, stage_mask)) = stage else { return Ok(()); };
    let width = x1 - x0;
    let height = y1 - y0;
    let _trace = lifecycle_trace::span("fx.embedded.total");
    let input = composecraft_stage_input(pm, x0, y0, x1, y1, stage_mask, composecraft_runtime::srgb_premul_to_linear);
    // Source geometry is an immutable, typed frame snapshot; the FX graph never owns it.
    // Render with both channels when routes are enabled, otherwise preserve the old API.
    let native_curves = match (doc, fx_instance, target_layer) {
        (Some(document), Some(instance), Some(layer)) => {
            let empty = serde_json::json!({});
            anicraft_doc::geometry_context::composecraft_curve_files(document, layer, instance, (clock.scene_position + 1.0) as f32, fields.unwrap_or(&empty))?
        }
        _ => Vec::new(),
    };
    let result = {
        let _trace = lifecycle_trace::span("fx.embedded.runtime");
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| composecraft_runtime::render_with_native_curves_and_context(script, width, height, clock.render_frame.saturating_add(1), &context, &input, &native_curves)))
            .map_err(|_| "embedded composition renderer panicked".to_owned())??
    };
    if result.pixels.len() != input.len() { return Err(format!("output samples={} expected={}", result.pixels.len(), input.len())); }
    if result.pixels.iter().flatten().any(|value| !value.is_finite()) { return Err("embedded composition returned non-finite pixels".into()); }
    // The runtime has completed its ROI work. Only now use the host Rayon pool
    // again: disjoint destination rows, no overlapping writes or nested ROI jobs.
    let stride = pm.width as usize;
    pm.data[y0 as usize * stride..y1 as usize * stride].par_chunks_mut(stride).enumerate().for_each(|(row, dest)| {
        let y = y0 + row as u32;
        for (column, pixel) in dest[x0 as usize..x1 as usize].iter_mut().enumerate() {
            let x = x0 + column as u32;
            if !composecraft_stage_contains(stage_mask, x, y) { continue; }
            let src = row * width as usize + column;
            let visible = result.crop_bounds.is_none_or(|[left, top, right, bottom]| column as u32 >= left && (column as u32) < right && row as u32 >= top && (row as u32) < bottom);
            *pixel = if visible { composecraft_convert_premul(result.pixels[src], composecraft_linear_to_srgb) } else { [0.0; 4] };
        }
    });
    Ok(())
}

/// Absolute frame for the legacy Reader/OFX path, plus the evaluated local
/// scene position (zero-based, potentially fractional).
#[derive(Clone, Copy)]
pub(crate) struct FxClock {
    render_frame: i32,
    scene_position: f64,
}
impl FxClock {
    pub(crate) fn new(render_frame: i32, scene_position: f64) -> Self {
        Self { render_frame, scene_position }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn composecraft_context_in_layer(clock: FxClock, doc: Option<&Document>, layer: Option<anicraft_doc::LayerId>, fields: Option<&Value>) -> Result<composecraft_runtime::ContextNode, String> {
    let empty = serde_json::json!({});
    let fields = fields.unwrap_or(&empty);
    anicraft_doc::validate_composecraft_context(fields)?;
    let resolved = match (doc, layer) {
        (Some(document), Some(id)) => anicraft_doc::geometry_context::resolve_composecraft_geometry_context_for_scene(document, document.locate(clock.render_frame.max(0) as u32).0, id, clock.scene_position.floor().max(0.0) as u32, fields)?,
        _ => fields.clone(),
    };
    let frame = (clock.scene_position.floor() as i32).saturating_add(1);
    composecraft_runtime::ContextNode::from_json(frame, clock.scene_position + 1.0, &resolved)
}

#[cfg(test)]
pub(crate) fn apply_layer_fx_to_pixmap(pm: &mut Pixmap, doc: Option<&Document>, fx_stack: &[LayerFx], stage_to_pixel: f32, frame: i32) -> Result<(), RenderError> {
    apply_layer_fx_to_pixmap_in_view(pm, doc, fx_stack, stage_to_pixel, FxClock::new(frame, f64::from(frame)), None, None)
}

pub(crate) fn apply_layer_fx_to_pixmap_in_view(pm: &mut Pixmap, doc: Option<&Document>, fx_stack: &[LayerFx], stage_to_pixel: f32, clock: FxClock, view: Option<&View>, source_layer: Option<LayerId>) -> Result<(), RenderError> {
    #[cfg(target_arch = "wasm32")]
    let _ = (clock.render_frame, clock.scene_position);
    let scale = if stage_to_pixel.is_finite() && stage_to_pixel > 0.0 { stage_to_pixel } else { 1.0 };
    for fx in fx_stack.iter().filter(|fx| fx.enabled) {
        let _fx_time = anicraft_doc::render_perf::FX.start();
        match fx.package.as_str() {
            anicraft_doc::COMPOSECRAFT_FX_PACKAGE => {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let context = format!("FX #{} frame={} input={}x{}", fx.instance_id, clock.render_frame, pm.width, pm.height);
                    let result = fx.parameters.get("script").ok_or_else(|| "missing composition script".to_owned())
                        .and_then(|script| render_composecraft_fx(pm, doc, view, script, clock, fx.parameters.get(anicraft_doc::COMPOSECRAFT_CONTEXT_PARAM), Some(fx.instance_id), source_layer));
                    if let Err(message) = result {
                        let message = format!("{context}: {message}");
                        report_composecraft_error(message.clone());
                        // The Stage service can draw the unfiltered display list at the
                        // requested view. Export must not silently publish missing FX.
                        return Err(RenderError::Composition(message));
                    }
                }
            }
            "anicraft.builtin.blur" => {
                let width = (fx_float(fx, "width", 7.0).max(0.0) * scale).min(2048.0);
                pm.data = gaussian_blur(&pm.data, pm.width as usize, pm.height as usize, width);
            }
            "anicraft.builtin.tint" => {
                apply_tint(pm, fx_color(fx, "tint", [1.0, 0.2, 0.2, 1.0]), fx_float(fx, "amount", 1.0));
            }
            "anicraft.builtin.curve_correct" => {
                let red = fx_spline(fx, "Red", &[(0.0, 0.0), (1.0, 1.0)]);
                let green = fx_spline(fx, "Green", &[(0.0, 0.0), (1.0, 1.0)]);
                let blue = fx_spline(fx, "Blue", &[(0.0, 0.0), (1.0, 1.0)]);
                let alpha = fx_spline(fx, "Alpha", &[(0.0, 0.0), (1.0, 1.0)]);
                apply_curve_correct(pm, [&red, &green, &blue, &alpha]);
            }
            "anicraft.builtin.shadow" => {
                let width = (fx_float(fx, "width", 8.0).max(0.0) * scale).min(2048.0);
                let tint = fx_color(fx, "tint", [0.0, 0.0, 0.0, 0.6]);
                apply_shadow(pm, width, fx_float(fx, "offset_x", 6.0) * scale, fx_float(fx, "offset_y", 6.0) * scale, tint);
            }
            "anicraft.builtin.environment_mapping" => {
                if let Some(source) = fx_texture(fx, "source").and_then(|path| load_fx_texture(doc, path)) {
                    let width = (fx_float(fx, "width", 8.0).max(0.0) * scale).min(2048.0);
                    let inset = fx_enum(fx, "mode", "inset") != "outset";
                    let profile = fx_spline(fx, "profile", &[(0.0, 1.0), (1.0, 0.0)]);
                    apply_environment_mapping(pm, width, inset, source.as_ref(), &profile, fx_float(fx, "angle", 0.0).clamp(-180.0, 180.0));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// Render a Stage display list with the same built-in layer FX as raster/video export.
/// Used by the CPU Stage and by GPU fallback; custom WGSL packages need the GPU path.
/// The caller keeps preview bypass and onion/on-stage editing choices in control.
pub fn render_stage_with_layer_fx(doc: &Document, frame: u32, display: &DisplayList, view: &View) -> Result<(Pixmap, RenderStats), RenderError> {
    let prepared = prepare_linked_scene_movieclips(doc, frame)?;
    let doc = prepared.as_ref().unwrap_or(doc);
    let (scene, local) = doc.locate(frame);
    let embedded_display;
    let display = if prepared.is_some() {
        embedded_display = anicraft_doc::evaluate_scene(doc, scene, local);
        &embedded_display
    } else { display };
    render_prepared_stage_with_layer_fx(doc, frame, display, view)
}

/// Same final compositor as `render_stage_with_layer_fx`, for a Document
/// whose linked sources were already prepared once for this render batch.
/// The caller may rasterize independent tiles concurrently without repeatedly
/// preparing or re-encoding the referenced source scene.
pub fn render_prepared_stage_with_layer_fx(doc: &Document, frame: u32, display: &DisplayList, view: &View) -> Result<(Pixmap, RenderStats), RenderError> {
    let (scene, local) = doc.locate(frame);
    let fx_layers = active_layer_fx(doc, scene);
    if fx_layers.is_empty() {
        // Independent, flat layers can recycle their already-rendered tile
        // surfaces even without any FX. Keep the original ordered rasterizer
        // for symbol groups, masks and very large full-resolution views, where
        // partitioning a single display list would either alter semantics or
        // allocate too much intermediate memory.
        let layers = &doc.timeline(scene).layers;
        let independent = layers.iter().filter(|layer| layer.visible
            && matches!(layer.kind, LayerKind::Normal | LayerKind::Armature)).count() > 1;
        let flat = layers.iter().all(|layer| layer.parent.is_none() && layer.kind != LayerKind::Folder);
        let no_cross_layer_groups = display.groups.is_empty() && display.clip_parents.is_empty()
            && display.items.iter().all(|item| item.clip.is_none() && item.masks.is_none());
        if independent && flat && no_cross_layer_groups
            && u64::from(view.width) * u64::from(view.height) <= 2_500_000 {
            return render_layer_fx_composite(doc, scene, FxClock::new(frame as i32, f64::from(local)), display, view, &[]);
        }
        render(display, view)
    } else { render_with_layer_fx(doc, scene, FxClock::new(frame as i32, f64::from(local)), display, view, &fx_layers) }
}

/// Walk through mask parents to the nearest folder. The folder is a compositing
/// surface, not an authored drawable. Nested folders are resolved bottom-to-top.
pub(crate) fn parent_folder(timeline: &anicraft_doc::Timeline, mut parent: Option<LayerId>) -> Option<LayerId> {
    for _ in 0..64 {
        let id = parent?;
        let layer = timeline.layer(id)?;
        if layer.kind == LayerKind::Folder { return Some(id); }
        parent = layer.parent;
    }
    None
}

/// Render a folder's children into a single transparent surface before applying
/// folder FX. Effects on each child execute first and keep their authored order.
// A layer's isolated pixels depend on the *evaluated items in that layer*, its
// own enabled effects and the view, not on a global host state ID. A change in
// another layer must therefore not discard this surface. Masks are included in
// the layer display list; changes to a mask invalidate every affected layer.
// Dynamic/external FX are deliberately not cached: they can read other layers
// or external files without changing the isolated layer's display list.
#[cfg(not(target_arch = "wasm32"))]
const LAYER_SURFACE_CACHE_BYTES: usize = 160 * 1024 * 1024;

#[cfg(not(target_arch = "wasm32"))]
struct LayerSurface {
    display: DisplayList,
    view: View,
    fx: Vec<LayerFx>,
    frame: i32,
    position: f64,
    pixels: Arc<Pixmap>,
    stats: RenderStats,
}

fn same_layer_artwork(a: &DisplayList, b: &DisplayList) -> bool {
    if a.items.len() != b.items.len() || a.clip_parents != b.clip_parents
        || a.clip_modes != b.clip_modes || a.groups != b.groups || a.links != b.links
        || a.left_out != b.left_out { return false; }
    a.items.iter().zip(&b.items).all(|(x, y)| {
        let same_image = match (&x.image, &y.image) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        };
        let same_warp = match (&x.warp, &y.warp) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        };
        (Arc::ptr_eq(&x.path, &y.path) || x.path == y.path)
            && x.transform == y.transform && x.fill == y.fill && x.stroke == y.stroke
            && x.fill_rule == y.fill_rule && x.color == y.color
            && x.layer == y.layer && x.element == y.element && x.outline == y.outline
            && x.clip == y.clip && x.masks == y.masks && x.guide == y.guide
            && x.group == y.group && x.smooth == y.smooth && same_image && same_warp
    })
}

#[cfg(not(target_arch = "wasm32"))]
fn layer_surface_cache() -> &'static Mutex<VecDeque<LayerSurface>> {
    static SURFACES: OnceLock<Mutex<VecDeque<LayerSurface>>> = OnceLock::new();
    SURFACES.get_or_init(|| Mutex::new(VecDeque::new()))
}

// Only built-in effects without document-dependent texture lookups are safe to
// treat as pure functions of this layer and its clock. Other FX still benefit
// from the source-scene cache, but remain live for external dependencies.
fn isolated_fx_cacheable(fx: &[LayerFx]) -> bool {
    fx.iter().filter(|effect| effect.enabled).all(|effect| {
        effect.package.starts_with("anicraft.builtin.")
            && effect.package != "anicraft.builtin.environment_mapping"
    })
}

fn render_independent_layer(doc: &Document, layer: LayerId, display: &DisplayList, view: &View,
    fx: &[LayerFx], clock: FxClock) -> Result<Option<(Arc<Pixmap>, RenderStats)>, RenderError> {
    let subset = select_layer_with_masks(display.clone(), layer);
    // A ComposeCraft graph can generate a raster from context/geometry even
    // when its owning layer has no artwork. Do not skip its FX evaluation.
    if subset.items.is_empty() && !fx.iter().any(|effect| effect.enabled && effect.package == anicraft_doc::COMPOSECRAFT_FX_PACKAGE) { return Ok(None); }
    #[cfg(not(target_arch = "wasm32"))]
    let cacheable = isolated_fx_cacheable(fx);
    #[cfg(not(target_arch = "wasm32"))]
    if cacheable {
        let mut cache = layer_surface_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(at) = cache.iter().position(|entry| entry.view.width == view.width
            && entry.view.height == view.height && entry.view.transform == view.transform
            && entry.view.background == view.background && entry.fx == fx
            && (fx.is_empty() || (entry.frame == clock.render_frame && entry.position == clock.scene_position))
            && same_layer_artwork(&entry.display, &subset)) {
            if let Some(entry) = cache.remove(at) {
                let result = (Arc::clone(&entry.pixels), entry.stats);
                cache.push_back(entry);
                return Ok(Some(result));
            }
        }
    }
    let (mut pixels, stats) = render(&subset, view)?;
    if !fx.is_empty() {
        apply_layer_fx_to_pixmap_in_view(&mut pixels, Some(doc), fx, view.transform.mean_scale(), clock, Some(view), Some(layer))?;
    }
    let pixels = Arc::new(pixels);
    #[cfg(not(target_arch = "wasm32"))]
    if cacheable {
        let mut cache = layer_surface_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        cache.push_back(LayerSurface { display: subset, view: *view, fx: fx.to_vec(),
            frame: clock.render_frame, position: clock.scene_position,
            pixels: Arc::clone(&pixels), stats });
        let mut bytes: usize = cache.iter().map(|entry|
            entry.pixels.data.len().saturating_mul(std::mem::size_of::<[f32; 4]>())).sum();
        while bytes > LAYER_SURFACE_CACHE_BYTES && cache.len() > 1 {
            if let Some(old) = cache.pop_front() {
                bytes = bytes.saturating_sub(old.pixels.data.len().saturating_mul(std::mem::size_of::<[f32; 4]>()));
            }
        }
    }
    Ok(Some((pixels, stats)))
}

fn render_layer_fx_composite(doc: &Document, scene: usize, clock: FxClock, display: &DisplayList, view: &View, fx_layers: &[(LayerId, Vec<LayerFx>)]) -> Result<(Pixmap, RenderStats), RenderError> {
    let mut out = Pixmap::new(view.width, view.height)?;
    if let Some(bg) = view.background { out.fill(bg); }
    let mut stats = RenderStats::default();
    let timeline = doc.timeline(scene);
    let layer_map: std::collections::HashMap<LayerId, &Vec<LayerFx>> = fx_layers.iter().map(|(id, fx)| (*id, fx)).collect();
    let mut folders: std::collections::HashMap<LayerId, Pixmap> = std::collections::HashMap::new();
    let mut transparent = *view;
    transparent.background = None;
    let ordered: Vec<_> = timeline.layers.iter().enumerate().rev().collect();
    // Bound concurrent full-resolution surfaces. Their preparation can run on
    // separate Rayon workers; the completed surfaces are still blended strictly
    // bottom-to-top. A custom/ComposeCraft FX executes serially, since its plugin
    // may have external state and already uses an internal parallel ROI pool.
    let surface_bytes = view.width as usize * view.height as usize * std::mem::size_of::<[f32; 4]>();
    let parallel = (128 * 1024 * 1024usize / surface_bytes.max(1)).clamp(1, 4);
    for chunk in ordered.chunks(parallel) {
        let prepare = |&(i, layer): &(usize, &Arc<anicraft_doc::Layer>)| {
            if !layer.visible || timeline.hidden_by_folder(i)
                || !matches!(layer.kind, LayerKind::Normal | LayerKind::Armature) {
                return Ok(None);
            }
            render_independent_layer(doc, layer.id, display, &transparent,
                layer_map.get(&layer.id).map_or(&[], |fx| fx.as_slice()), clock)
        };
        let parallel_safe = chunk.iter().all(|(_, layer)|
            layer_map.get(&layer.id).is_none_or(|fx| isolated_fx_cacheable(fx)));
        let prepared: Vec<_> = if parallel_safe && parallel > 1 {
            chunk.par_iter().map(prepare).collect()
        } else {
            chunk.iter().map(prepare).collect()
        };
        for ((i, layer), ready) in chunk.iter().zip(prepared) {
            if !layer.visible || timeline.hidden_by_folder(*i) { continue; }
            let group = if layer.kind == LayerKind::Folder {
                let Some(mut surface) = folders.remove(&layer.id) else { continue; };
                if let Some(fx) = layer_map.get(&layer.id) {
                    apply_layer_fx_to_pixmap_in_view(&mut surface, Some(doc), fx, view.transform.mean_scale(), clock, Some(view), Some(layer.id))?;
                }
                Arc::new(surface)
            } else if matches!(layer.kind, LayerKind::Normal | LayerKind::Armature) {
                let Some((surface, st)) = ready? else { continue; };
                stats.items += st.items;
                stats.drawn += st.drawn;
                stats.culled += st.culled;
                stats.edges += st.edges;
                stats.pixels_touched += st.pixels_touched;
                surface
            } else { continue; };
            if let Some(folder_id) = parent_folder(timeline, layer.parent) {
                if !folders.contains_key(&folder_id) { folders.insert(folder_id, Pixmap::new(view.width, view.height)?); }
                if let Some(dst) = folders.get_mut(&folder_id) { composite_over(&mut dst.data, &group.data); }
            } else {
                composite_over(&mut out.data, &group.data);
            }
        }
    }
    Ok((out, stats))
}

pub(crate) fn render_with_layer_fx(doc: &Document, scene: usize, clock: FxClock, display: &DisplayList, view: &View, fx_layers: &[(LayerId, Vec<LayerFx>)]) -> Result<(Pixmap, RenderStats), RenderError> {
    // One shared gutter encloses the entire hierarchy, including any folder
    // effects. Cropping happens AFTER the topmost folder has been filtered.
    let scale = view.transform.mean_scale();
    let reach: u32 = fx_layers.iter().fold(0u32, |acc, (_, fx)| acc.saturating_add(fx_reach(fx, scale))).min(4096);
    let (w, h) = (u64::from(view.width), u64::from(view.height));
    let pad = if (w + 2 * u64::from(reach)) * (h + 2 * u64::from(reach)) <= MAX_PIXELS { reach } else { 0 };
    if pad == 0 { return render_layer_fx_composite(doc, scene, clock, display, view, fx_layers); }
    let padded = View {
        transform: Affine::translate(pad as f32, pad as f32).mul(&view.transform),
        width: view.width + 2 * pad,
        height: view.height + 2 * pad,
        background: view.background,
    };
    let (full, stats) = render_layer_fx_composite(doc, scene, clock, display, &padded, fx_layers)?;
    let mut cropped = Pixmap::new(view.width, view.height)?;
    let source_width = padded.width as usize;
    let dest_width = view.width as usize;
    for y in 0..view.height as usize {
        let at = (y + pad as usize) * source_width + pad as usize;
        let dest = y * dest_width;
        cropped.data[dest..dest + dest_width].copy_from_slice(&full.data[at..at + dest_width]);
    }
    Ok((cropped, stats))
}

/// Renders a display list.
pub fn render(dl: &DisplayList, view: &View) -> Result<(Pixmap, RenderStats), RenderError> {
    render_cut(dl, view, true)
}

/// [`render`]; `cut` off prepares every item whole (see [`unseen`]), which draws the same
/// pixels more slowly: the tests compare the two.
fn render_cut(dl: &DisplayList, view: &View, cut: bool) -> Result<(Pixmap, RenderStats), RenderError> {
    let mut pm = Pixmap::new(view.width, view.height)?;
    // The background is filled band by band, in parallel, just before each band draws (a
    // serial fill of a 1080p float buffer cost as much as all the drawing).
    let background = view.background.map(premultiply);
    let surface = IRect { x0: 0, y0: 0, x1: view.width as i32, y1: view.height as i32 };

    // Filtered groups are drawn on their own, filtered, and come back as one image each.
    let runs = filtered_runs(dl);
    let in_run = in_runs(dl, &runs);

    // Phase 1 (parallel over items): cull, flatten, stroke and build shaders. Output keeps
    // display-list order.
    let mut prepared: Vec<Vec<Prepared>> = dl.items.par_iter().zip(&in_run).map(|(item, &skip)| if skip { Vec::new() } else { prepare(item, &view.transform, surface, soft_art(dl, item), cut) }).collect();
    for r in &runs {
        if let (Some(op), Some(slot)) = (filtered_group(dl, r, view, surface)?, prepared.get_mut(r.start)) {
            slot.push(op);
        }
    }
    let mut stats = RenderStats { items: dl.items.len(), ..Default::default() };
    let mut ops: Vec<Prepared> = Vec::with_capacity(prepared.len());
    let mut mask_ops: Vec<Prepared> = Vec::new();
    for (i, p) in prepared.into_iter().enumerate() {
        if p.is_empty() && !in_run.get(i).copied().unwrap_or(false) {
            stats.culled += 1;
        }
        for op in p {
            if op.masks.is_some() { mask_ops.push(op) } else { ops.push(op) }
        }
    }
    let clips = Clips::new(&dl.clip_parents, &dl.clip_modes, mask_ops);
    // A clipped op can only touch its clip's area; an op whose clip is empty draws nothing.
    ops.retain_mut(|op| {
        let Some(c) = op.clip else { return true };
        op.bounds = op.bounds.intersect(&clips.bounds(c));
        !op.bounds.is_empty()
    });
    stats.drawn = ops.len();
    for op in &ops {
        stats.edges += op.polys.iter().map(Vec::len).sum::<usize>();
        stats.pixels_touched += (op.bounds.width() * op.bounds.height()) as u64;
    }

    // Phase 2 (parallel over horizontal bands): each band rasterizes every op that touches
    // it, in order, into its own rows. A row is owned by exactly one band, so the result is
    // identical to a serial render whatever the thread count.
    let w = view.width as usize;
    let chains = group_chains(&dl.groups);
    pm.data.par_chunks_mut(BAND_ROWS * w.max(1)).enumerate().for_each(|(bi, rows)| {
        if let Some(bg) = background {
            rows.fill(bg);
        }
        let y0 = (bi * BAND_ROWS) as i32;
        let band = IRect { x0: 0, y0, x1: surface.x1, y1: (y0 + BAND_ROWS as i32).min(surface.y1) };
        let mut cov = Coverage::new(IRect { x0: 0, y0: 0, x1: 0, y1: 0 });
        let mut row = Vec::new();
        let mut band_clips = BandClips::default();
        // Open groups, outermost first: each composites into its own band buffer, which blends
        // into the one below at the group's alpha when the group's run of ops ends.
        let mut open: Vec<OpenGroup> = Vec::new();
        for op in &ops {
            let b = IRect { x0: op.bounds.x0, y0: op.bounds.y0.max(band.y0), x1: op.bounds.x1, y1: op.bounds.y1.min(band.y1) };
            if b.is_empty() {
                continue;
            }
            let want = op.group.and_then(|g| chains.get(g as usize)).map_or(&[][..], Vec::as_slice);
            let keep = open.iter().zip(want).take_while(|(o, g)| o.id == **g).count();
            while open.len() > keep {
                close_group(&mut open, rows, &dl.groups, band.y0, w);
            }
            for &g in want.iter().skip(keep) {
                open.push(OpenGroup { id: g, buf: vec![[0.0; 4]; rows.len()], dirty: NO_PIXELS });
            }
            let mask = op.clip.map(|c| band_clips.get(&clips, c, band, w, &mut cov, &mut row));
            if op.hairline {
                cov.reset_direct(b);
                for poly in &op.polys {
                    cov.add_hairline(poly);
                }
            } else {
                cov.reset(b);
                for poly in &op.polys {
                    cov.add_polygon(poly);
                }
            }
            match open.last_mut() {
                Some(top) => {
                    top.dirty = top.dirty.union(&b);
                    composite(&cov, op, b, band.y0, w, &mut top.buf, &mut row, mask.as_deref().map(Vec::as_slice));
                }
                None => composite(&cov, op, b, band.y0, w, rows, &mut row, mask.as_deref().map(Vec::as_slice)),
            }
        }
        while !open.is_empty() {
            close_group(&mut open, rows, &dl.groups, band.y0, w);
        }
    });
    // Tens of thousands of small polygon buffers: free them on the pool, off the frame's
    // critical path (it cost about 2 ms at 1080p).
    drop_in_background((ops, clips));
    Ok((pm, stats))
}

/// Frees `x` on the thread pool, off the caller's path. In the browser (wasm32, one thread, ADR
/// 0036) it is freed here: rayon runs a spawned job only when the thread next waits on the pool.
pub fn drop_in_background<T: Send + 'static>(x: T) {
    #[cfg(not(target_arch = "wasm32"))]
    rayon::spawn(move || drop(x));
    #[cfg(target_arch = "wasm32")]
    drop(x);
}

/// Why a display list (or one stage tile of it) needs the full renderer: what another renderer
/// drawing a prepared [`Scene`] can't (see [`prepare_scene`] and, for the GPU stage's limits,
/// ADR 0032).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NeedsFull {
    /// Mask layers nested deeper than the other renderer handles.
    Clips,
    /// Symbol instances nested deeper than the other renderer handles.
    Groups,
    /// Filtered symbols nested deeper than the other renderer handles.
    Filters,
    /// More bitmaps at once, or larger ones, than the other renderer handles.
    Bitmaps,
}

impl std::fmt::Display for NeedsFull {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            NeedsFull::Clips => "deeply nested masks",
            NeedsFull::Groups => "deeply nested symbols",
            NeedsFull::Filters => "deeply nested filters",
            NeedsFull::Bitmaps => "too many or too large bitmaps",
        })
    }
}

/// One fill operation in surface pixels, exactly as this renderer prepares it: flattened at
/// [`TOLERANCE`], strokes already outlined by the stroker, the paint's shader (with its gradient
/// table) built, and pixel bounds clamped to the surface (and to its clip's bounds). Other
/// renderers (the GPU stage, ADR 0019 and 0029) start from these, so the geometry and the
/// colours are the oracle's own.
#[derive(Clone)]
pub struct Fill {
    pub polys: Vec<Vec<Vec2>>,
    pub rule: FillRule,
    pub shader: Shader,
    pub bounds: IRect,
    /// Drawn only inside this clip ([`Scene::clips`]): coverage times the clip's coverage.
    pub clip: Option<u32>,
    /// Composited inside this group ([`Scene::groups`]) and the groups around it.
    pub group: Option<u32>,
    /// The pixels of this filtered layer ([`Scene::layers`]), where it covers the fill (a
    /// rectangle on whole pixels), instead of `shader` (then a transparent placeholder). As
    /// [`render`] draws it: the layer's pixel at `(x, y)` is at `(x - x0, y - y0)` of its
    /// `bounds`, transparent outside.
    pub layer: Option<u32>,
    /// Root timeline layer of the source display item.
    pub root_layer: anicraft_doc::LayerId,
    /// A hairline (outline mode, ADR 0048): `polys` are open polylines (a closed one repeats
    /// its first point), drawn by [`hairline`]'s distance coverage; `rule` doesn't apply.
    pub hairline: bool,
}

/// A filtered group (a symbol instance with filters) as [`render`] draws it: its items on
/// their own, into a transparent buffer of `bounds` (its artwork grown by how far its filters
/// reach, within the surface's room), then its filters in order. The result is composited as
/// one fill ([`Fill::layer`]) in the group, clipped by the clip around the instance.
pub struct FilterLayer {
    /// The group's items, with the group neutral (its opacity and blend mode apply when the
    /// layer is composited) and clips from outside it removed. It may hold filtered groups of
    /// its own (nested symbols): prepare it as its own scene.
    pub list: DisplayList,
    /// Where `list` draws: `bounds`' size, transparent.
    pub view: View,
    /// The buffer's place, in surface pixels.
    pub bounds: IRect,
    /// The group's filters, resolved for the view's scale ([`filters::resolve`]).
    pub filters: Vec<filters::FilterOp>,
}

/// A clip (a mask layer's area) as [`render`] composites it.
pub struct ClipLayer {
    /// The clip this one is inside (always an earlier one; a malformed link is already `None`
    /// and its bounds empty, as [`render`] treats it).
    pub parent: Option<u32>,
    /// How the artwork reveals (ADR 0070). Coverage: `art` is solid fill areas whose coverages
    /// unite (`a + b − ab`). Alpha or luminance: `art` is painted fills (their strokes too)
    /// composited src-over onto transparent, and the result's opacity, or its luminance
    /// ([`MaskMode::reveal`]), is the clip's coverage.
    pub mode: MaskMode,
    pub art: Vec<Fill>,
    /// Where the clip, and so anything drawn inside it, can be non-zero.
    pub bounds: IRect,
}

/// A group (a symbol instance composited on its own) as [`render`] composites it.
pub struct GroupLayer {
    /// The groups it is in, outermost first, ending with itself.
    pub chain: Vec<u32>,
    /// Opacity, already sanitized as [`render`] uses it (finite, `0..=1`).
    pub alpha: f32,
    pub blend: BlendMode,
}

/// A display list prepared exactly as [`render`] prepares it, for another renderer: the fills
/// in drawing order, with the clips and groups they are drawn in. Compositing it per pixel as
/// [`render`]'s band compositor does reproduces [`render`]: each fill's analytic coverage under
/// its fill rule, times its clip's coverage (the union of the clip's artwork, times its parent
/// clip's), src-over into the innermost open group; a group opens (transparent) when the first
/// of its fills draws and blends into what is below at its alpha and in its blend mode
/// ([`blend`]) when its run of fills ends.
pub struct Scene {
    pub fills: Vec<Fill>,
    pub clips: Vec<ClipLayer>,
    pub groups: Vec<GroupLayer>,
    /// Filtered groups, drawn and filtered before the fills that show them ([`Fill::layer`]).
    pub layers: Vec<FilterLayer>,
}

/// The display list as a [`Scene`], with the same culling and statistics as [`render`]. Bitmap
/// fills come as [`Shader::Bitmap`]; filtered groups as [`Scene::layers`]. It doesn't fail
/// today; the `Err` is for what a future display list could hold that only [`render`] draws.
pub fn prepare_scene(dl: &DisplayList, view: &View) -> Result<(Scene, RenderStats), NeedsFull> {
    let surface = IRect { x0: 0, y0: 0, x1: view.width as i32, y1: view.height as i32 };
    let runs = filtered_runs(dl);
    let in_run = in_runs(dl, &runs);
    let mut prepared: Vec<Vec<Prepared>> = dl.items.par_iter().zip(&in_run).map(|(item, &skip)| if skip { Vec::new() } else { prepare(item, &view.transform, surface, soft_art(dl, item), true) }).collect();
    let mut layers = Vec::new();
    for r in &runs {
        if let (Some(setup), Some(slot)) = (filter_setup(dl, r, view, surface), prepared.get_mut(r.start)) {
            let mut op = setup.op(Shader::Solid([0.0; 4]));
            op.layer = Some(layers.len() as u32);
            slot.push(op);
            layers.push(setup.layer);
        }
    }
    let mut stats = RenderStats { items: dl.items.len(), ..Default::default() };
    let mut ops: Vec<Prepared> = Vec::with_capacity(prepared.len());
    let mut mask_ops: Vec<Prepared> = Vec::new();
    for (i, p) in prepared.into_iter().enumerate() {
        if p.is_empty() && !in_run.get(i).copied().unwrap_or(false) {
            stats.culled += 1;
        }
        for op in p {
            if op.masks.is_some() { mask_ops.push(op) } else { ops.push(op) }
        }
    }
    // The same clips, bounds and culling of clipped fills as `render`.
    let clips = Clips::new(&dl.clip_parents, &dl.clip_modes, mask_ops);
    ops.retain_mut(|op| {
        let Some(c) = op.clip else { return true };
        op.bounds = op.bounds.intersect(&clips.bounds(c));
        !op.bounds.is_empty()
    });
    let fill = |op: Prepared| Fill { polys: op.polys, rule: op.rule, shader: op.shader, bounds: op.bounds, clip: op.clip, group: op.group, layer: op.layer, root_layer: op.root_layer, hairline: op.hairline };
    let mut fills = Vec::with_capacity(ops.len());
    for op in ops {
        stats.edges += op.polys.iter().map(Vec::len).sum::<usize>();
        stats.pixels_touched += (op.bounds.width() * op.bounds.height()) as u64;
        fills.push(fill(op));
    }
    stats.drawn = fills.len();
    let Clips { parents, modes, art, bounds } = clips;
    let clips = parents.into_iter().zip(modes).zip(art).zip(bounds).map(|(((parent, mode), art), bounds)| ClipLayer { parent, mode, art: art.into_iter().map(fill).collect(), bounds }).collect();
    let groups = group_chains(&dl.groups)
        .into_iter()
        .zip(&dl.groups)
        .map(|(chain, g)| GroupLayer { chain, alpha: if g.alpha.is_finite() { g.alpha.clamp(0.0, 1.0) } else { 1.0 }, blend: g.blend })
        .collect();
    Ok((Scene { fills, clips, groups, layers }, stats))
}


/// A run of items inside a filtered group that has no filtered group around it.
struct FilteredRun {
    group: u32,
    start: usize,
    end: usize,
}

fn filtered_runs(dl: &DisplayList) -> Vec<FilteredRun> {
    if dl.groups.iter().all(|g| g.filters.is_empty()) {
        return Vec::new();
    }
    let chains = group_chains(&dl.groups);
    let top = |i: usize| -> Option<u32> {
        let g = dl.items.get(i)?.group?;
        chains.get(g as usize)?.iter().copied().find(|&c| dl.groups.get(c as usize).is_some_and(|x| !x.filters.is_empty()))
    };
    let mut out: Vec<FilteredRun> = Vec::new();
    for i in 0..dl.items.len() {
        match (top(i), out.last_mut()) {
            (Some(g), Some(last)) if last.group == g && last.end == i => last.end = i + 1,
            (Some(g), _) => out.push(FilteredRun { group: g, start: i, end: i + 1 }),
            (None, _) => {}
        }
    }
    out
}

/// Which items are inside a filtered run (drawn with their group, not on their own).
fn in_runs(dl: &DisplayList, runs: &[FilteredRun]) -> Vec<bool> {
    let mut in_run = vec![false; dl.items.len()];
    for r in runs {
        for f in in_run.iter_mut().take(r.end).skip(r.start) {
            *f = true;
        }
    }
    in_run
}

/// Largest buffer a filtered group is drawn into (pixels): what [`render`] accepts.
const MAX_FILTER_PIXELS: i64 = MAX_PIXELS as i64;

/// A filtered group set up for drawing: the layer, and the part of it the surface shows, with
/// the clip and group it is composited in.
struct FilterSetup {
    layer: FilterLayer,
    shown: IRect,
    clip: Option<u32>,
    group: u32,
    root_layer: anicraft_doc::LayerId,
}

impl FilterSetup {
    /// The op that composites the layer (a rectangle on whole pixels), painted by `shader`.
    fn op(&self, shader: Shader) -> Prepared {
        let s = self.shown;
        let (x0, y0, x1, y1) = (s.x0 as f32, s.y0 as f32, s.x1 as f32, s.y1 as f32);
        Prepared {
            polys: vec![vec![Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]],
            rule: FillRule::NonZero,
            shader,
            bounds: s,
            clip: self.clip,
            masks: None,
            group: Some(self.group),
            layer: None,
            root_layer: self.root_layer,
            hairline: false,
        }
    }
}

/// Where and how a filtered group's items are drawn on their own (the group neutral, clips from
/// outside it left for later); `None` when nothing of it can show.
fn filter_setup(dl: &DisplayList, run: &FilteredRun, view: &View, surface: IRect) -> Option<FilterSetup> {
    let group = dl.groups.get(run.group as usize)?;
    let items = dl.items.get(run.start..run.end).unwrap_or(&[]);
    let scale = view.transform.mean_scale();
    let margin = (group.filters.iter().map(anicraft_doc::Filter::margin).sum::<f32>() * scale).ceil() + 2.0;
    // Where it can draw: its artwork's bounds, grown by how far the filters spread.
    let mut r = Rect::EMPTY;
    for it in items.iter().filter(|i| i.masks.is_none() && !i.guide) {
        let pad = it.stroke.as_ref().map_or(0.0, anicraft_doc::Stroke::reach) + 1.0;
        r = r.union(&it.path.bounds().inflate(pad).transformed(&view.transform.mul(&it.transform)));
    }
    if r.is_empty() || !r.min.x.is_finite() || !r.max.y.is_finite() {
        return None;
    }
    let reach = margin.clamp(0.0, (i32::MAX / 4) as f32) as i32;
    // How far past the surface it draws: the reach, but no further than keeps the buffer within
    // what `render` accepts (the largest `c` with (w + 2c)(h + 2c) <= the limit); a filter
    // reaching further is cut there, off the surface.
    let (sw, sh) = (surface.width() as f64, surface.height() as f64);
    let room = ((((sw + sh).powi(2) - 4.0 * (sw * sh - MAX_FILTER_PIXELS as f64)).max(0.0).sqrt() - (sw + sh)) / 4.0).floor().max(0.0) as i32;
    let around = reach.min(room);
    let limit = IRect { x0: surface.x0.saturating_sub(around), y0: surface.y0.saturating_sub(around), x1: surface.x1.saturating_add(around), y1: surface.y1.saturating_add(around) };
    let b = IRect {
        x0: (r.min.x.floor() as i32).saturating_sub(reach),
        y0: (r.min.y.floor() as i32).saturating_sub(reach),
        x1: (r.max.x.ceil() as i32).saturating_add(reach),
        y1: (r.max.y.ceil() as i32).saturating_add(reach),
    }
    .intersect(&limit);
    if b.is_empty() || (b.width() as i64) * (b.height() as i64) > MAX_FILTER_PIXELS {
        return None;
    }
    let shown = b.intersect(&surface);
    if shown.is_empty() {
        return None;
    }
    // The group's own clips (masks inside the symbol) apply before filtering; others after.
    let inner: std::collections::HashSet<u32> = items.iter().filter_map(|i| i.masks).collect();
    let mut groups = dl.groups.clone();
    if let Some(g) = groups.get_mut(run.group as usize) {
        *g = anicraft_doc::Group { parent: None, alpha: 1.0, blend: BlendMode::Normal, filters: Default::default(), clip: None };
    }
    let list = DisplayList {
        items: items.iter().map(|i| DisplayItem { clip: i.clip.filter(|c| inner.contains(c)), ..i.clone() }).collect(),
        clip_parents: dl.clip_parents.iter().map(|p| p.filter(|c| inner.contains(c))).collect(),
        clip_modes: dl.clip_modes.clone(),
        groups,
        links: Vec::new(),
        clip_bones: Vec::new(), left_out: dl.left_out,
    };
    let sub_view = View { transform: Affine::translate(-b.x0 as f32, -b.y0 as f32).mul(&view.transform), width: b.width() as u32, height: b.height() as u32, background: None };
    let filters = group.filters.iter().map(|f| filters::resolve(f, scale)).collect();
    Some(FilterSetup { layer: FilterLayer { list, view: sub_view, bounds: b, filters }, shown, clip: group.clip, group: run.group, root_layer: items.first().map_or(anicraft_doc::LayerId(0), |item| item.layer) })
}

/// Draws a filtered group's items on their own, applies its filters, and returns the result as
/// one image op in the group, clipped by the clip in force where the instance is.
fn filtered_group(dl: &DisplayList, run: &FilteredRun, view: &View, surface: IRect) -> Result<Option<Prepared>, RenderError> {
    let Some(setup) = filter_setup(dl, run, view, surface) else { return Ok(None) };
    let Some(group) = dl.groups.get(run.group as usize) else { return Ok(None) };
    let b = setup.layer.bounds;
    let (mut pm, _) = render(&setup.layer.list, &setup.layer.view)?;
    filters::apply(&mut pm.data, b.width(), b.height(), &group.filters, view.transform.mean_scale());
    Ok(Some(setup.op(Shader::Image { data: std::sync::Arc::new(pm.data), x0: b.x0, y0: b.y0, w: b.width() })))
}

/// A group being composited in one band: its own buffer (laid out like the band's rows) and
/// the part of it drawn into.
struct OpenGroup {
    id: u32,
    buf: Vec<Premul>,
    dirty: IRect,
}

/// Each group's chain of groups, outermost first. A malformed parent link (not earlier in the
/// list) is treated as no parent.
pub(crate) fn group_chains(groups: &[anicraft_doc::Group]) -> Vec<Vec<u32>> {
    let mut out: Vec<Vec<u32>> = Vec::with_capacity(groups.len());
    for (i, g) in groups.iter().enumerate() {
        let mut chain = g.parent.filter(|&p| (p as usize) < i).and_then(|p| out.get(p as usize)).cloned().unwrap_or_default();
        chain.push(i as u32);
        out.push(chain);
    }
    out
}

/// Blends the innermost open group into what is below it, at the group's alpha and in its
/// blend mode.
fn close_group(open: &mut Vec<OpenGroup>, rows: &mut [Premul], groups: &[anicraft_doc::Group], band_y0: i32, w: usize) {
    let Some(g) = open.pop() else { return };
    let alpha = groups.get(g.id as usize).map_or(1.0, |x| if x.alpha.is_finite() { x.alpha.clamp(0.0, 1.0) } else { 1.0 });
    let mode = groups.get(g.id as usize).map_or(BlendMode::Normal, |x| x.blend);
    let dst: &mut [Premul] = match open.last_mut() {
        Some(below) => {
            below.dirty = below.dirty.union(&g.dirty);
            &mut below.buf
        }
        None => rows,
    };
    let d = g.dirty;
    if d.is_empty() || alpha <= 0.0 {
        return;
    }
    if !matches!(mode, BlendMode::Normal | BlendMode::Layer) {
        for py in d.y0..d.y1 {
            let start = (py - band_y0) as usize * w + d.x0 as usize;
            let (Some(src), Some(out)) = (g.buf.get(start..start + d.width()), dst.get_mut(start..start + d.width())) else { continue };
            for (o, s) in out.iter_mut().zip(src) {
                if s[3] > 0.0 {
                    *o = blend(mode, [s[0] * alpha, s[1] * alpha, s[2] * alpha, s[3] * alpha], *o);
                }
            }
        }
        return;
    }
    for py in d.y0..d.y1 {
        let start = (py - band_y0) as usize * w + d.x0 as usize;
        let (Some(src), Some(out)) = (g.buf.get(start..start + d.width()), dst.get_mut(start..start + d.width())) else { continue };
        for (o, s) in out.iter_mut().zip(src) {
            let sa = s[3] * alpha;
            if sa <= 0.0 {
                continue;
            }
            let inv = 1.0 - sa;
            o[0] = s[0] * alpha + o[0] * inv;
            o[1] = s[1] * alpha + o[1] * inv;
            o[2] = s[2] * alpha + o[2] * inv;
            o[3] = sa + o[3] * inv;
        }
    }
}

/// Source `s` over backdrop `b` (both premultiplied) in blend mode `mode`: the W3C
/// compositing formula `Cr = (1 − αb)·Cs + (1 − αs)·Cb + αs·αb·B(cb, cs)` for the separable
/// modes; Alpha and Erase keep or clear the backdrop by the source's opacity.
pub(crate) fn blend(mode: BlendMode, s: Premul, b: Premul) -> Premul {
    let (sa, ba) = (s[3].clamp(0.0, 1.0), b[3].clamp(0.0, 1.0));
    match mode {
        BlendMode::Alpha => return [b[0] * sa, b[1] * sa, b[2] * sa, ba * sa],
        BlendMode::Erase => {
            let k = 1.0 - sa;
            return [b[0] * k, b[1] * k, b[2] * k, ba * k];
        }
        _ => {}
    }
    let un = |c: f32, a: f32| if a > 1e-6 { (c / a).clamp(0.0, 1.0) } else { 0.0 };
    let f = |cb: f32, cs: f32| -> f32 {
        let hard = |cb: f32, cs: f32| if cs <= 0.5 { cb * 2.0 * cs } else { let t = 2.0 * cs - 1.0; cb + t - cb * t };
        match mode {
            BlendMode::Multiply => cb * cs,
            BlendMode::Screen => cb + cs - cb * cs,
            BlendMode::Darken => cb.min(cs),
            BlendMode::Lighten => cb.max(cs),
            BlendMode::Difference => (cb - cs).abs(),
            BlendMode::Add => (cb + cs).min(1.0),
            BlendMode::Subtract => (cb - cs).max(0.0),
            BlendMode::Invert => 1.0 - cb,
            BlendMode::HardLight => hard(cb, cs),
            BlendMode::Overlay => hard(cs, cb),
            BlendMode::Normal | BlendMode::Layer | BlendMode::Alpha | BlendMode::Erase => cs,
        }
    };
    let mut out = [0.0; 4];
    for i in 0..3 {
        let (cs, cb) = (un(s[i], sa), un(b[i], ba));
        out[i] = (1.0 - ba) * s[i] + (1.0 - sa) * b[i] + sa * ba * f(cb, cs);
    }
    out[3] = sa + ba - sa * ba;
    out
}

/// Rows per parallel band.
const BAND_ROWS: usize = 32;

/// One fill operation, ready to rasterize: polygons in pixel space, its paint and bounds.
struct Prepared {
    polys: Vec<Vec<Vec2>>,
    rule: FillRule,
    shader: Shader,
    bounds: IRect,
    /// Drawn only inside this clip.
    clip: Option<u32>,
    /// Mask artwork for this clip (not drawn).
    masks: Option<u32>,
    /// Composited inside this group (and its parents).
    group: Option<u32>,
    /// A filtered layer's pixels instead of `shader` ([`Fill::layer`]; only in [`prepare_scene`]).
    layer: Option<u32>,
    root_layer: anicraft_doc::LayerId,
    /// A hairline ([`Fill::hairline`]).
    hairline: bool,
}

/// The clips of a display list: their mask artwork and where each can be non-zero.
struct Clips {
    parents: Vec<Option<u32>>,
    modes: Vec<MaskMode>,
    /// Mask artwork, grouped by clip.
    art: Vec<Vec<Prepared>>,
    bounds: Vec<IRect>,
}

const NO_PIXELS: IRect = IRect { x0: 0, y0: 0, x1: 0, y1: 0 };

impl Clips {
    fn new(parents: &[Option<u32>], modes: &[MaskMode], mask_ops: Vec<Prepared>) -> Clips {
        let n = parents.len();
        let modes = (0..n).map(|i| modes.get(i).copied().unwrap_or_default()).collect();
        let mut art: Vec<Vec<Prepared>> = (0..n).map(|_| Vec::new()).collect();
        for op in mask_ops {
            if let Some(a) = op.masks.and_then(|c| art.get_mut(c as usize)) {
                a.push(op);
            }
        }
        // A parent always precedes its children, so one pass in order intersects the chain.
        // A malformed parent link (not earlier in the list) masks everything out.
        let mut bounds: Vec<IRect> = Vec::with_capacity(n);
        let mut clean: Vec<Option<u32>> = Vec::with_capacity(n);
        for (i, a) in art.iter().enumerate() {
            let own = a.iter().fold(NO_PIXELS, |r, op| r.union(&op.bounds));
            let parent = parents.get(i).copied().flatten();
            let b = match parent {
                None => own,
                Some(p) => bounds.get(p as usize).filter(|_| (p as usize) < i).map_or(NO_PIXELS, |pb| own.intersect(pb)),
            };
            bounds.push(b);
            clean.push(parent.filter(|&p| (p as usize) < i));
        }
        Clips { parents: clean, modes, art, bounds }
    }

    fn bounds(&self, c: u32) -> IRect {
        self.bounds.get(c as usize).copied().unwrap_or(NO_PIXELS)
    }
}

/// Clip coverage for one band, computed on first use: `w × band height` values in `0..=1`.
#[derive(Default)]
struct BandClips {
    cov: Vec<Option<std::rc::Rc<Vec<f32>>>>,
}

impl BandClips {
    fn get(&mut self, clips: &Clips, c: u32, band: IRect, w: usize, cov: &mut Coverage, row: &mut Vec<f32>) -> std::rc::Rc<Vec<f32>> {
        let i = c as usize;
        if self.cov.len() < clips.parents.len() {
            self.cov.resize(clips.parents.len(), None);
        }
        if let Some(Some(done)) = self.cov.get(i) {
            return done.clone();
        }
        let parent = clips.parents.get(i).copied().flatten().map(|p| self.get(clips, p, band, w, cov, row));
        let mut buf = vec![0.0f32; w * band.height()];
        let mode = clips.modes.get(i).copied().unwrap_or_default();
        if mode.is_soft() {
            // A soft mask: its artwork painted onto transparent, then each pixel's opacity or
            // luminance.
            let mut px: Vec<Premul> = vec![[0.0; 4]; w * band.height()];
            for op in clips.art.get(i).into_iter().flatten() {
                let b = op.bounds.intersect(&band);
                if b.is_empty() {
                    continue;
                }
                cov.reset(b);
                for poly in &op.polys {
                    cov.add_polygon(poly);
                }
                composite(cov, op, b, band.y0, w, &mut px, row, None);
            }
            for (d, p) in buf.iter_mut().zip(&px) {
                *d = mode.reveal(*p);
            }
        }
        // Union of the artwork's coverage (a ∪ b = a + b − ab), anti-aliased like any fill.
        for op in clips.art.get(i).into_iter().flatten().filter(|_| !mode.is_soft()) {
            let b = op.bounds.intersect(&band);
            if b.is_empty() {
                continue;
            }
            cov.reset(b);
            for poly in &op.polys {
                cov.add_polygon(poly);
            }
            row.clear();
            row.resize(b.width(), 0.0);
            for ry in 0..b.height() {
                cov.resolve_row(ry, op.rule, row);
                let start = (b.y0 + ry as i32 - band.y0) as usize * w + b.x0 as usize;
                let Some(dst) = buf.get_mut(start..start + b.width()) else { continue };
                for (d, &k) in dst.iter_mut().zip(row.iter()) {
                    let k = k.clamp(0.0, 1.0);
                    *d = *d + k - *d * k;
                }
            }
        }
        if let Some(p) = parent {
            for (d, m) in buf.iter_mut().zip(p.iter()) {
                *d *= m;
            }
        }
        let buf = std::rc::Rc::new(buf);
        if let Some(slot) = self.cov.get_mut(i) {
            *slot = Some(buf.clone());
        }
        buf
    }
}

/// Whether `item` is artwork of a soft mask (drawn with its paint, ADR 0070).
fn soft_art(dl: &DisplayList, item: &DisplayItem) -> bool {
    item.masks.is_some_and(|c| dl.clip_mode(c).is_soft())
}

/// Whether every point of `pts` is in one of the three places where an edge between two of them
/// adds nothing to any pixel of `surface`: above it, below it, or to its right (ADR 0132).
///
/// The rasterizer skips an edge above or below the rows it fills, and what an edge at or past
/// the right end of a row deposits falls in cells no pixel reads. An edge to the *left* does
/// count (it carries the winding into the row), so the left is not one of the places. Above is
/// exact at the surface's first row; below and right start `far` pixels out, for a caller that
/// asks about points it has not computed (a curve's hull: its points are sums of the hull's,
/// rounded).
fn unseen(pts: &[Vec2], surface: IRect, far: f32) -> bool {
    let (top, bottom, right) = (surface.y0 as f32, surface.y1 as f32 + far, surface.x1 as f32 + far);
    pts.iter().all(|p| p.y <= top) || pts.iter().all(|p| p.y >= bottom) || pts.iter().all(|p| p.x >= right)
}

/// How far past the surface's bottom and right a curve's hull must be for the curve to be left
/// as its chord: more than the rounding of its points' sums could be (a few parts in ten
/// million of the coordinates, which is under a pixel at any surface size the renderer takes).
fn far(surface: IRect) -> f32 {
    1.0 + surface.x1.max(surface.y1) as f32 * 1e-4
}

/// Whether the end points of `path`'s segments under `m` reach all four sides of `surface` or
/// beyond: then its pixel bounds are the whole surface whatever its curves do in between, and
/// the curves off the surface may be left as chords without moving them.
fn spans(path: &anicraft_geom::Path, m: &Affine, surface: IRect) -> bool {
    use anicraft_geom::PathCmd;
    let mut r = Rect::EMPTY;
    let (mut start, mut last) = (Vec2::ZERO, Vec2::ZERO);
    for c in &path.cmds {
        match *c {
            PathCmd::MoveTo(p) => {
                start = m.apply(p);
                last = start;
            }
            PathCmd::LineTo(p) | PathCmd::QuadTo(_, p) | PathCmd::CubicTo(_, _, p) => {
                let p = m.apply(p);
                // Both ends of a drawn segment are among the flattened points.
                if last.is_finite() && p.is_finite() {
                    r.include(last);
                    r.include(p);
                }
                last = p;
            }
            PathCmd::Close => last = start,
        }
    }
    r.min.x <= surface.x0 as f32 && r.min.y <= surface.y0 as f32 && r.max.x >= surface.x1 as f32 && r.max.y >= surface.y1 as f32
}

/// Takes out of each closed polygon the points between two neighbours when all three are
/// above, below or to the right of `surface` ([`unseen`]): the two edges at such a point add
/// nothing to any pixel, and neither does the one edge that replaces them, so the pixels are
/// the same to the last bit with fewer edges to walk. One place at a time: a chord between two
/// points above the surface is above it, but not one from above it to its right.
fn drop_unseen(polys: &mut [Vec<Vec2>], surface: IRect) {
    let (top, bottom, right) = (surface.y0 as f32, surface.y1 as f32, surface.x1 as f32);
    let places: [&dyn Fn(&Vec2) -> bool; 3] = [&|p| p.y <= top, &|p| p.y >= bottom, &|p| p.x >= right];
    let mut inside: Vec<bool> = Vec::new();
    for poly in polys.iter_mut() {
        for place in places {
            inside.clear();
            inside.extend(poly.iter().map(place));
            if !inside.windows(3).any(|w| w.iter().all(|b| *b)) {
                continue;
            }
            let mut i = 0usize;
            poly.retain(|_| {
                let at = i;
                i += 1;
                !(at > 0 && inside.get(at - 1..at + 2).is_some_and(|w| w.iter().all(|b| *b)))
            });
        }
    }
}

/// Turns a display item into fill operations (fill, then stroke), or none when culled. `soft`:
/// the item is a soft mask's artwork, prepared with its paints like any artwork (still marked
/// as mask artwork). `cut`: what can't reach a pixel is left out ([`unseen`]); off, the item is
/// prepared whole, for the tests that show the pixels are the same.
fn prepare(item: &DisplayItem, view: &Affine, surface: IRect, soft: bool, cut: bool) -> Vec<Prepared> {
    let mut out = Vec::new();
    let m = view.mul(&item.transform);
    if !m.is_finite() {
        return out;
    }
    // Guide artwork is for editing only: it never renders.
    if item.guide {
        return out;
    }
    // Mask artwork is its fill area only: no strokes, no opacity (as animators expect); a soft
    // mask's artwork is drawn as it looks.
    let is_mask = item.masks.is_some() && !soft;
    if is_mask && item.fill.is_none() {
        return out;
    }
    // Cull before flattening: control-point bounds are a cheap, conservative superset.
    let pad = if is_mask { 1.0 } else { item.stroke.as_ref().map_or(0.0, anicraft_doc::Stroke::reach) + 1.0 };
    let bounds = item.path.bounds().inflate(pad).transformed(&m);
    let surface_rect = Rect::new(0.0, 0.0, surface.x1 as f32, surface.y1 as f32);
    if bounds.is_empty() || bounds.intersect(&surface_rect).is_empty() {
        return out;
    }
    // Zoomed far into a large filled shape (a drawing merged from many brush strokes), nearly
    // all of its curves are off the surface: those above, below or right of it become one line
    // each instead of being cut into pieces nobody sees (ADR 0132). Only where that provably
    // changes nothing: a fill alone (a stroke's dashes and width follow the length along the
    // whole line), not a hairline, and a path that spans the surface (see `spans`).
    let outlined = item.outline.is_some() && item.masks.is_none();
    let filled_only = !outlined && (is_mask || item.stroke.is_none());
    let lines = if cut && filled_only && spans(&item.path, &m, surface) {
        let far = far(surface);
        item.path.flatten_with(&m, TOLERANCE, |hull| hull.iter().all(|p| p.is_finite()) && unseen(hull, surface, far))
    } else {
        item.path.flatten(&m, TOLERANCE)
    };
    if lines.is_empty() {
        return out;
    }
    let (clip, masks, group) = (item.clip, item.masks, item.group);
    // (Mask artwork is never outlined: it draws nothing of its own.)
    if let Some(color) = item.outline.filter(|_| item.masks.is_none()) {
        // Outline mode: a hairline in the layer colour, no fill (ADR 0048).
        let shader = Shader::Solid(premultiply(color));
        if shader.is_solid().is_some_and(|c| c[3] <= 0.0) {
            return out;
        }
        let polys: Vec<Vec<Vec2>> = lines
            .into_iter()
            .map(|l| {
                let mut pts = l.points;
                if l.closed
                    && let Some(&first) = pts.first()
                {
                    pts.push(first);
                }
                pts
            })
            .collect();
        if let Some(b) = hairline::bounds(&polys, surface) {
            out.push(Prepared { polys, rule: FillRule::NonZero, shader, bounds: b, clip, masks, group, layer: None, root_layer: item.layer, hairline: true });
        }
        return out;
    }
    let mut push = |mut polys: Vec<Vec<Vec2>>, rule, shader: Shader| {
        if shader.is_solid().is_some_and(|c| c[3] <= 0.0) {
            return;
        }
        // The bounds first, from every point: they place the coverage buffer.
        if let Some((b, beyond)) = pixel_bounds_of(&polys, surface) {
            if cut && beyond {
                drop_unseen(&mut polys, surface);
            }
            out.push(Prepared { polys, rule, shader, bounds: b, clip, masks, group, layer: None, root_layer: item.layer, hairline: false });
        }
    };

    if is_mask {
        push(lines.iter().map(|l| l.points.clone()).collect(), item.fill_rule, Shader::Solid([1.0; 4]));
        return out;
    }
    // The stroke is outlined from the flattened lines first, so the fill can then take them
    // without a copy; it is still drawn after the fill.
    let stroke = item.stroke.as_ref().and_then(|st| {
        // Caps, joins, dashes (ADR 0046) and width profiles (ADR 0018); thin strokes and
        // sub-pixel dash patterns fade instead of dropping out.
        let (polys, alpha) = stroke::stroke_geometry(&lines, st, &m, true)?;
        let fx = ColorTransform::alpha(alpha).concat(&item.color);
        Some((polys, Shader::new(&Paint::Solid(st.color), &m, &fx, None)))
    });
    if let Some(fill) = &item.fill {
        let polys: Vec<Vec<Vec2>> = lines.into_iter().map(|l| l.points).collect();
        let shader = match (&item.warp, fill, &item.image) {
            // A warped bitmap (ADR 0079): the image drawn through its mesh, prepared once over
            // the fill's pixels and shown one image pixel per surface pixel.
            (Some(mesh), Paint::Bitmap { repeat, matrix, .. }, Some(px)) => {
                let prepared = pixel_bounds(&polys, surface).and_then(|b| Some((warp::texture(mesh, &m, matrix, *repeat, px, item.smooth, b)?, b)));
                match prepared {
                    Some((tex, b)) => Shader::Bitmap { inv: Affine::translate(-(b.x0 as f32), -(b.y0 as f32)), pixels: tex, repeat: false, fx: item.color, smooth: false },
                    None => Shader::Solid([0.0; 4]),
                }
            }
            _ => Shader::new(fill, &m, &item.color, item.image.as_ref()).smoothed(item.smooth),
        };
        push(polys, item.fill_rule, shader);
    }
    if let Some((polys, shader)) = stroke {
        push(polys, FillRule::NonZero, shader);
    }
    out
}

fn pixel_bounds(polys: &[Vec<Vec2>], surface: IRect) -> Option<IRect> {
    pixel_bounds_of(polys, surface).map(|(b, _)| b)
}

/// The pixels of `surface` that `polys` can touch, and whether they reach above, below or
/// right of it (then some of their points may be [`unseen`]).
fn pixel_bounds_of(polys: &[Vec<Vec2>], surface: IRect) -> Option<(IRect, bool)> {
    let mut r = Rect::EMPTY;
    for p in polys.iter().flatten() {
        r.include(*p);
    }
    if !(r.max.x >= r.min.x && r.max.y >= r.min.y) {
        return None; // no points
    }
    let b = IRect {
        x0: (r.min.x.floor().max(surface.x0 as f32)) as i32,
        y0: (r.min.y.floor().max(surface.y0 as f32)) as i32,
        x1: (r.max.x.ceil().min(surface.x1 as f32)) as i32,
        y1: (r.max.y.ceil().min(surface.y1 as f32)) as i32,
    };
    let beyond = r.min.y <= surface.y0 as f32 || r.max.y >= surface.y1 as f32 || r.max.x >= surface.x1 as f32;
    (!b.is_empty()).then_some((b, beyond))
}

/// Composites coverage `cov` (over `b`) of `op` into the band whose first row is `band_y0`,
/// scaled by the band's clip coverage `mask` when the op is clipped.
#[allow(clippy::too_many_arguments)]
fn composite(cov: &Coverage, op: &Prepared, b: IRect, band_y0: i32, w: usize, rows: &mut [Premul], c: &mut Vec<f32>, mask: Option<&[f32]>) {
    let bw = b.width();
    c.clear();
    c.resize(bw, 0.0);
    let solid = op.shader.is_solid();
    for ry in 0..b.height() {
        cov.resolve_row(ry, op.rule, c);
        let py = b.y0 + ry as i32;
        let start = (py - band_y0) as usize * w + b.x0 as usize;
        if let Some(mask) = mask {
            let Some(m) = mask.get(start..start + bw) else { continue };
            for (k, m) in c.iter_mut().zip(m) {
                *k *= m;
            }
        }
        let Some(dst) = rows.get_mut(start..start + bw) else { continue };
        for (i, (d, &k)) in dst.iter_mut().zip(c.iter()).enumerate() {
            if k <= 1e-4 {
                continue;
            }
            let s = match solid {
                Some(s) => s,
                None => op.shader.at(b.x0 + i as i32, py),
            };
            let sa = s[3] * k;
            let inv = 1.0 - sa;
            d[0] = s[0] * k + d[0] * inv;
            d[1] = s[1] * k + d[1] * inv;
            d[2] = s[2] * k + d[2] * inv;
            d[3] = sa + d[3] * inv;
        }
    }
}

#[cfg(test)]
mod nine_slice_tests;

#[cfg(test)]
mod layer_opacity_tests;
#[cfg(test)]
mod cut_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_only_effector_layer_never_enters_export_fx_or_motion_blur() {
        use anicraft_doc::{ColorEffect, Element, ElementId, ElementKind, Layer, Shape};
        use std::sync::Arc;
        let mut doc = Document::default();
        doc.stage.width = 32;
        doc.stage.height = 32;
        let base = render_frame(&doc, 0, 1.0).expect("render blank document");
        let mut eff = Layer::new(LayerId(912), "Effectors");
        eff.editor_only = true;
        eff.motion_blur.enabled = true;
        eff.motion_blur.shutter = 2.0;
        eff.fx_stack.push(LayerFx {
            instance_id: 1, package: anicraft_doc::COMPOSECRAFT_FX_PACKAGE.into(),
            enabled: true, parameters: Default::default(),
        });
        eff.keyframe_mut(0).expect("first keyframe").elements.push(Arc::new(Element {
            id: ElementId(913), name: "editor cross".into(),
            transform: Affine::IDENTITY, color: ColorEffect::default(),
            kind: ElementKind::Shape(Shape::filled(
                anicraft_geom::Path::rect(0.0, 0.0, 31.0, 31.0),
                Paint::Solid(Rgba::new(1.0, 0.0, 0.0, 1.0)),
            )),
        }));
        doc.timeline_mut(0).layers.insert(0, Arc::new(eff));
        assert!(!scene_uses_composecraft_fx(&doc, 0));
        assert!(active_layer_fx(&doc, 0).is_empty());
        let exported = render_frame(&doc, 0, 1.0).expect("editor-only invalid FX must not run");
        assert_eq!(exported.to_rgba8(), base.to_rgba8(), "even a fully opaque editor-only layer must never affect exported pixels");
    }

    #[test]
    fn environment_sdf_keeps_a_straight_diagonal_planar() {
        let (w, h) = (48usize, 48usize);
        let mut pixels = vec![[0.0f32; 4]; w * h];
        for y in 0..h {
            for x in 0..w {
                pixels[y * w + x][3] = (26.5 - x as f32 - y as f32).clamp(0.0, 1.0);
            }
        }
        let sdf = signed_distance_field(&pixels, w, h);
        let reference = sdf[11 * w + 19];
        for y in 8..=18 {
            let x = 30 - y;
            assert!((sdf[y * w + x] - reference).abs() < 0.15, "diagonal y={y}");
        }
    }

    #[test]
    fn environment_sdf_measures_to_contour_segments_not_seed_centers() {
        let (w, h) = (40usize, 32usize);
        let mut pixels = vec![[0.0f32; 4]; w * h];
        for y in 0..h {
            for x in 0..w {
                pixels[y * w + x][3] = if x < 16 { 1.0 } else { 0.0 };
            }
        }
        let sdf = signed_distance_field(&pixels, w, h);
        for y in 5..(h - 5) {
            assert!((sdf[y * w + 18] - 2.5).abs() < 1.0e-4, "right side: y={y}");
            assert!((sdf[y * w + 13] + 2.5).abs() < 1.0e-4, "left side: y={y}");
        }
    }
    use anicraft_doc::{ElementId, LayerId, sample};
    use anicraft_geom::Path;
    use std::sync::Arc;

    fn item(path: Path, fill: Paint) -> DisplayItem {
        DisplayItem {
            path: Arc::new(path),
            transform: Affine::IDENTITY,
            fill: Some(fill),
            stroke: None,
            fill_rule: FillRule::NonZero,
            color: ColorTransform::IDENTITY,
            layer: LayerId(0),
            element: ElementId(0),
            outline: None,
            clip: None,
            masks: None,
            guide: false,
            group: None,
            image: None,
            smooth: true,
            warp: None,
        }
    }

    fn list(items: Vec<DisplayItem>) -> DisplayList {
        DisplayList { clip_bones: Vec::new(), left_out: false, links: Vec::new(), clip_modes: Vec::new(), items, clip_parents: Vec::new(), groups: Vec::new() }
    }

    /// A 40 × 40 opaque blue square masked by `art` in `mode`, on transparent.
    fn soft(mode: MaskMode, art: Vec<DisplayItem>) -> Pixmap {
        let mut square = item(Path::rect(0.0, 0.0, 40.0, 40.0), Paint::Solid(Rgba::new(0.0, 0.0, 1.0, 1.0)));
        square.clip = Some(0);
        let mut items = vec![square];
        items.extend(art.into_iter().map(|mut a| {
            a.masks = Some(0);
            a
        }));
        let mut dl = DisplayList { items, clip_parents: vec![None], ..Default::default() };
        dl.set_clip_mode(0, mode);
        render(&dl, &view(40, 40)).unwrap().0
    }

    #[test]
    fn soft_masks_reveal_by_opacity_or_luminance() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        let half_red = || item(Path::rect(0.0, 0.0, 40.0, 40.0), Paint::Solid(Rgba::new(1.0, 0.0, 0.0, 0.5)));
        // Alpha: the artwork's opacity is the coverage; its colour doesn't matter.
        let pm = soft(MaskMode::Alpha, vec![half_red()]);
        assert!(close(pm.pixel(20, 20).unwrap()[3], 0.5) && close(pm.pixel(20, 20).unwrap()[2], 0.5), "{:?}", pm.pixel(20, 20));
        // Coverage (today's masks): the same artwork reveals fully.
        assert_eq!(soft(MaskMode::Coverage, vec![half_red()]).pixel(20, 20).unwrap(), [0.0, 0.0, 1.0, 1.0]);
        // Luminance: 0.2125 r + 0.7154 g + 0.0721 b, times the opacity.
        let pm = soft(MaskMode::Luminance, vec![half_red()]);
        assert!(close(pm.pixel(20, 20).unwrap()[3], 0.2125 * 0.5), "{:?}", pm.pixel(20, 20));
        for (c, want) in [(Rgba::WHITE, 1.0), (Rgba::BLACK, 0.0), (Rgba::new(0.0, 1.0, 0.0, 1.0), 0.7154), (Rgba::new(0.5, 0.5, 0.5, 1.0), 0.5)] {
            let pm = soft(MaskMode::Luminance, vec![item(Path::rect(0.0, 0.0, 40.0, 40.0), Paint::Solid(c))]);
            assert!(close(pm.pixel(5, 5).unwrap()[3], want), "{c:?}: {:?}", pm.pixel(5, 5));
        }
        // Overlapping artwork composites (src-over) before it masks: two 0.5 layers give 0.75.
        let pm = soft(MaskMode::Alpha, vec![half_red(), half_red()]);
        assert!(close(pm.pixel(20, 20).unwrap()[3], 0.75));
        // The artwork's colour effect (an instance's alpha) counts.
        let mut faded = item(Path::rect(0.0, 0.0, 40.0, 40.0), Paint::Solid(Rgba::WHITE));
        faded.color = ColorTransform::alpha(0.25);
        assert!(close(soft(MaskMode::Alpha, vec![faded]).pixel(20, 20).unwrap()[3], 0.25));
        // Strokes count in a soft mask (not in a coverage one).
        let mut ring = item(Path::rect(10.0, 10.0, 20.0, 20.0), Paint::Solid(Rgba::TRANSPARENT));
        ring.stroke = Some(anicraft_doc::Stroke::new(Rgba::WHITE, 4.0));
        assert!(close(soft(MaskMode::Alpha, vec![ring.clone()]).pixel(10, 20).unwrap()[3], 1.0));
        assert_eq!(soft(MaskMode::Coverage, vec![ring]).pixel(10, 1).unwrap()[3], 0.0);
        // Outside the artwork nothing shows.
        let small = item(Path::rect(0.0, 0.0, 10.0, 10.0), Paint::Solid(Rgba::WHITE));
        assert_eq!(soft(MaskMode::Alpha, vec![small]).pixel(30, 30).unwrap()[3], 0.0);
    }

    #[test]
    fn an_alpha_gradient_mask_fades_linearly() {
        // Transparent at x = 0 to opaque at x = 40: pixel x reveals (x + 0.5) / 40.
        let stops = vec![anicraft_doc::GradientStop { offset: 0.0, color: Rgba::new(1.0, 1.0, 1.0, 0.0) }, anicraft_doc::GradientStop { offset: 1.0, color: Rgba::WHITE }];
        let grad = item(Path::rect(0.0, 0.0, 40.0, 40.0), Paint::linear(Vec2::new(0.0, 0.0), Vec2::new(40.0, 0.0), stops));
        let pm = soft(MaskMode::Alpha, vec![grad.clone()]);
        for x in [0u32, 10, 20, 30, 39] {
            let a = pm.pixel(x, 20).unwrap()[3];
            // The gradient table has 256 steps: within one step.
            assert!((a - (x as f32 + 0.5) / 40.0).abs() < 1.0 / 255.0 + 1e-3, "x {x}: {a}");
        }
        // White to transparent as luminance: the same ramp (white's luminance is 1).
        let lum = soft(MaskMode::Luminance, vec![grad]);
        assert!(pm.data.iter().zip(&lum.data).all(|(a, b)| (a[3] - b[3]).abs() < 1e-4));
    }

    #[test]
    fn a_soft_mask_inside_another_mask_multiplies() {
        // Clip 1 (alpha, 0.5) inside clip 0 (coverage, left half): right half hidden, left at 0.5.
        let mut square = item(Path::rect(0.0, 0.0, 40.0, 40.0), Paint::Solid(Rgba::new(0.0, 0.0, 1.0, 1.0)));
        square.clip = Some(1);
        let mut outer = item(Path::rect(0.0, 0.0, 20.0, 40.0), Paint::Solid(Rgba::WHITE));
        outer.masks = Some(0);
        let mut inner = item(Path::rect(0.0, 0.0, 40.0, 40.0), Paint::Solid(Rgba::new(1.0, 1.0, 1.0, 0.5)));
        inner.masks = Some(1);
        inner.clip = Some(0);
        let mut dl = DisplayList { items: vec![square, outer, inner], clip_parents: vec![None, Some(0)], ..Default::default() };
        dl.set_clip_mode(1, MaskMode::Alpha);
        let (pm, _) = render(&dl, &view(40, 40)).unwrap();
        assert!((pm.pixel(5, 5).unwrap()[3] - 0.5).abs() < 1e-4);
        assert_eq!(pm.pixel(30, 5).unwrap()[3], 0.0);
        // And the scene a GPU renderer gets carries the mode.
        let (scene, _) = prepare_scene(&dl, &view(40, 40)).unwrap();
        assert_eq!(scene.clips.iter().map(|c| c.mode).collect::<Vec<_>>(), vec![MaskMode::Coverage, MaskMode::Alpha]);
    }

    #[test]
    fn mask_reveals_only_its_fill_area() {
        // A 40 × 40 square masked by a circle of radius 10: only the circle's area shows, in
        // the square's colour; the mask's own colour, stroke and opacity play no part.
        let mut square = item(Path::rect(0.0, 0.0, 40.0, 40.0), Paint::Solid(Rgba::new(0.0, 0.0, 1.0, 1.0)));
        square.clip = Some(0);
        let mut mask = item(Path::ellipse(20.0, 20.0, 10.0, 10.0), Paint::Solid(Rgba::new(1.0, 0.0, 0.0, 0.2)));
        mask.masks = Some(0);
        mask.stroke = Some(anicraft_doc::Stroke::new(Rgba::BLACK, 8.0));
        let dl = DisplayList { clip_bones: Vec::new(), left_out: false, links: Vec::new(), clip_modes: Vec::new(), items: vec![square, mask], clip_parents: vec![None], groups: Vec::new() };
        let (pm, _) = render(&dl, &view(40, 40)).unwrap();
        // Pixel for pixel, the same as the circle drawn in the square's colour.
        let circle = item(Path::ellipse(20.0, 20.0, 10.0, 10.0), Paint::Solid(Rgba::new(0.0, 0.0, 1.0, 1.0)));
        let (plain, _) = render(&list(vec![circle]), &view(40, 40)).unwrap();
        assert!(pm.data.iter().zip(&plain.data).all(|(a, b)| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5)));
        let area = alpha_sum(&plain);
        assert_eq!(pm.pixel(20, 20).unwrap(), [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(pm.pixel(2, 2).unwrap()[3], 0.0);
        // Two overlapping mask shapes reveal their union, not a cancelled overlap.
        let mut dl2 = dl.clone();
        let mut m2 = item(Path::rect(20.0, 0.0, 20.0, 40.0), Paint::Solid(Rgba::WHITE));
        m2.masks = Some(0);
        dl2.items.push(m2);
        let (pm2, _) = render(&dl2, &view(40, 40)).unwrap();
        assert_eq!(pm2.pixel(25, 20).unwrap()[3], 1.0);
        assert_eq!(pm2.pixel(35, 2).unwrap()[3], 1.0);
        assert!((alpha_sum(&pm2) - (800.0 + area / 2.0)).abs() < 8.0, "{}", alpha_sum(&pm2));
    }

    #[test]
    fn colour_transforms_apply_to_solids_gradients_and_bitmaps_alike() {
        // ADR 0056: each straight channel c·mul + add, clamped, on every kind of paint.
        let fx = ColorTransform { mul: [-1.0, 0.5, 1.0, 0.8], add: [1.0, 0.25, -0.5, 0.0] };
        let want = |c: Rgba| {
            let o = fx.apply(c);
            [o.r * o.a, o.g * o.a, o.b * o.a, o.a]
        };
        let near = |p: [f32; 4], q: [f32; 4]| p.iter().zip(q).all(|(a, b)| (a - b).abs() < 2e-3);
        let c = Rgba::new(0.2, 0.6, 0.9, 1.0);
        // Solid.
        let mut solid = item(Path::rect(0.0, 0.0, 4.0, 4.0), Paint::Solid(c));
        solid.color = fx;
        let (pm, _) = render(&list(vec![solid]), &view(4, 4)).unwrap();
        assert!(near(pm.pixel(2, 2).unwrap(), want(c)), "{:?} vs {:?}", pm.pixel(2, 2), want(c));
        // A two-stop gradient of one colour is that colour, through the transform.
        let stops = vec![anicraft_doc::GradientStop { offset: 0.0, color: c }, anicraft_doc::GradientStop { offset: 1.0, color: c }];
        let mut grad = item(Path::rect(0.0, 0.0, 4.0, 4.0), Paint::linear(Vec2::new(0.0, 0.0), Vec2::new(4.0, 0.0), stops));
        grad.color = fx;
        let (pm, _) = render(&list(vec![grad]), &view(4, 4)).unwrap();
        assert!(near(pm.pixel(1, 2).unwrap(), want(c)));
        // A bitmap of one colour, sampled anywhere.
        let px = Arc::new(anicraft_doc::Pixels { width: 2, height: 2, rgba: [51u8, 153, 230, 255].repeat(4) });
        let b = Rgba::new(51.0 / 255.0, 153.0 / 255.0, 230.0 / 255.0, 1.0);
        let mut bmp = item(Path::rect(0.0, 0.0, 4.0, 4.0), Paint::Bitmap { bitmap: anicraft_doc::BitmapId(1), repeat: true, matrix: Affine::IDENTITY });
        bmp.image = Some(px);
        bmp.color = fx;
        let (pm, _) = render(&list(vec![bmp]), &view(4, 4)).unwrap();
        assert!(near(pm.pixel(1, 1).unwrap(), want(b)), "{:?} vs {:?}", pm.pixel(1, 1), want(b));
        // Nested transforms compose exactly: drawing through the composition is drawing through
        // one then the other.
        let inner = ColorTransform::tint(Rgba::new(1.0, 0.0, 0.0, 1.0), 0.5);
        let outer = ColorTransform::brightness(-0.4);
        let mut nested = item(Path::rect(0.0, 0.0, 4.0, 4.0), Paint::Solid(c));
        nested.color = outer.concat(&inner);
        let (pm, _) = render(&list(vec![nested]), &view(4, 4)).unwrap();
        let o = outer.apply(inner.apply(c));
        assert!(near(pm.pixel(2, 2).unwrap(), [o.r, o.g, o.b, 1.0]));
    }

    #[test]
    fn groups_fade_as_one() {
        // A red square under a blue one, overlapping, in a group at 50% over white.
        let white = View { background: Some(Rgba::WHITE), ..view(12, 4) };
        let mut red = item(Path::rect(0.0, 0.0, 8.0, 4.0), Paint::Solid(Rgba::new(1.0, 0.0, 0.0, 1.0)));
        let mut blue = item(Path::rect(4.0, 0.0, 8.0, 4.0), Paint::Solid(Rgba::new(0.0, 0.0, 1.0, 1.0)));
        red.group = Some(0);
        blue.group = Some(0);
        let grouped = DisplayList { clip_bones: Vec::new(), left_out: false, links: Vec::new(), clip_modes: Vec::new(), items: vec![red.clone(), blue.clone()], clip_parents: vec![], groups: vec![anicraft_doc::Group { parent: None, alpha: 0.5, blend: Default::default(), filters: Default::default(), clip: None }] };
        let (pm, _) = render(&grouped, &white).unwrap();
        let near = |p: Premul, q: [f32; 4]| p.iter().zip(q).all(|(a, b)| (a - b).abs() < 1e-4);
        // In the overlap only the top square shows through: half blue, half white, no red.
        assert!(near(pm.pixel(6, 1).unwrap(), [0.5, 0.5, 1.0, 1.0]), "{:?}", pm.pixel(6, 1));
        assert!(near(pm.pixel(1, 1).unwrap(), [1.0, 0.5, 0.5, 1.0]));
        // Fading each square on its own would let the red show through the blue.
        let (mut r2, mut b2) = (red, blue);
        (r2.group, b2.group) = (None, None);
        r2.color = ColorTransform::alpha(0.5);
        b2.color = ColorTransform::alpha(0.5);
        let (each, _) = render(&list(vec![r2, b2]), &white).unwrap();
        assert!(each.pixel(6, 1).unwrap()[0] > 0.2, "per-shape fading mixes in red");
        // Nested groups multiply; a group with a bad parent link is a top-level group.
        let mut inner = item(Path::rect(0.0, 0.0, 12.0, 4.0), Paint::Solid(Rgba::BLACK));
        inner.group = Some(1);
        let nested = DisplayList { clip_bones: Vec::new(), left_out: false, links: Vec::new(),
            clip_modes: Vec::new(),
            items: vec![inner],
            clip_parents: vec![],
            groups: vec![anicraft_doc::Group { parent: None, alpha: 0.5, blend: Default::default(), filters: Default::default(), clip: None }, anicraft_doc::Group { parent: Some(0), alpha: 0.5, blend: Default::default(), filters: Default::default(), clip: None }],
        };
        let (n, _) = render(&nested, &white).unwrap();
        assert!(near(n.pixel(3, 2).unwrap(), [0.75, 0.75, 0.75, 1.0]), "{:?}", n.pixel(3, 2));
        let mut bad = nested.clone();
        bad.groups[1].parent = Some(7);
        let (b, _) = render(&bad, &white).unwrap();
        assert!(near(b.pixel(3, 2).unwrap(), [0.5, 0.5, 0.5, 1.0]));
        // Spanning several render bands changes nothing.
        let mut tall = item(Path::rect(0.0, 0.0, 4.0, 100.0), Paint::Solid(Rgba::BLACK));
        tall.group = Some(0);
        let (t, _) = render(&DisplayList { clip_bones: Vec::new(), left_out: false, links: Vec::new(), clip_modes: Vec::new(), items: vec![tall], clip_parents: vec![], groups: vec![anicraft_doc::Group { parent: None, alpha: 0.25, blend: Default::default(), filters: Default::default(), clip: None }] }, &View { background: Some(Rgba::WHITE), ..view(4, 100) }).unwrap();
        assert!((0..100).all(|y| near(t.pixel(1, y).unwrap(), [0.75, 0.75, 0.75, 1.0])));
    }

    #[test]
    fn prepared_scenes_match_the_renderers_preparation_and_name_what_needs_more() {
        // A filled, stroked square and an off-screen circle: fill then stroke, one culled.
        let mut sq = item(Path::rect(2.0, 2.0, 8.0, 8.0), Paint::Solid(Rgba::BLACK));
        sq.stroke = Some(anicraft_doc::Stroke::new(Rgba::WHITE, 2.0));
        let off = item(Path::ellipse(500.0, 500.0, 10.0, 10.0), Paint::Solid(Rgba::BLACK));
        let dl = list(vec![sq.clone(), off]);
        let (scene, st) = prepare_scene(&dl, &view(16, 16)).unwrap();
        let (_, rst) = render(&dl, &view(16, 16)).unwrap();
        let fills = &scene.fills;
        assert_eq!(fills.len(), 2);
        assert_eq!((st.drawn, st.culled, st.edges), (rst.drawn, rst.culled, rst.edges));
        assert!(fills[0].shader.is_solid() == Some([0.0, 0.0, 0.0, 1.0]) && fills[1].shader.is_solid() == Some([1.0; 4]));
        assert!(fills.iter().all(|f| f.bounds.x0 >= 0 && f.bounds.x1 <= 16 && f.clip.is_none() && f.group.is_none()));
        // Clips: the mask artwork is the clip's, not a fill; a clipped fill is cut to the
        // clip's bounds; a nested clip's bounds are inside its parent's; a clip whose parent
        // link is bad is empty, and what it clips is culled, as `render` does.
        let mut clipped = sq.clone();
        clipped.stroke = None;
        clipped.clip = Some(1);
        let mut outer = item(Path::rect(0.0, 0.0, 6.0, 16.0), Paint::Solid(Rgba::WHITE));
        outer.masks = Some(0);
        let mut inner = item(Path::rect(4.0, 0.0, 12.0, 16.0), Paint::Solid(Rgba::WHITE));
        inner.masks = Some(1);
        let mut lost = clipped.clone();
        lost.clip = Some(2);
        let dl = DisplayList { clip_bones: Vec::new(), left_out: false, links: Vec::new(), clip_modes: Vec::new(), items: vec![clipped, outer, inner, lost], clip_parents: vec![None, Some(0), Some(9)], groups: Vec::new() };
        let (scene, st) = prepare_scene(&dl, &view(16, 16)).unwrap();
        let (_, rst) = render(&dl, &view(16, 16)).unwrap();
        assert_eq!((st.drawn, st.edges, st.pixels_touched), (rst.drawn, rst.edges, rst.pixels_touched));
        assert_eq!(scene.fills.len(), 1);
        assert_eq!((scene.fills[0].clip, scene.fills[0].bounds), (Some(1), raster::IRect { x0: 4, y0: 2, x1: 6, y1: 10 }));
        assert_eq!(scene.clips.len(), 3);
        assert_eq!((scene.clips[1].parent, scene.clips[1].art.len(), scene.clips[1].bounds), (Some(0), 1, raster::IRect { x0: 4, y0: 0, x1: 6, y1: 16 }));
        assert!(scene.clips[2].parent.is_none() && scene.clips[2].bounds.is_empty());
        // Groups: chains outermost first, alpha sanitized.
        let mut grouped = sq.clone();
        grouped.group = Some(1);
        let g = |parent, alpha| anicraft_doc::Group { parent, alpha, blend: BlendMode::Multiply, filters: Default::default(), clip: None };
        let dl = DisplayList { clip_bones: Vec::new(), left_out: false, links: Vec::new(), clip_modes: Vec::new(), items: vec![grouped], clip_parents: vec![], groups: vec![g(None, 2.0), g(Some(0), f32::NAN)] };
        let (scene, _) = prepare_scene(&dl, &view(16, 16)).unwrap();
        assert!(scene.fills.iter().all(|f| f.group == Some(1)));
        assert_eq!((scene.groups[1].chain.clone(), scene.groups[0].alpha, scene.groups[1].alpha, scene.groups[1].blend), (vec![0, 1], 1.0, 1.0, BlendMode::Multiply));
        // A filtered group is one layer, shown by one fill in the outermost filtered group, its
        // filters resolved for the view; drawing the layer and filtering it is what `render`
        // composites there.
        let mut filtered = dl.clone();
        filtered.groups[0].filters = std::sync::Arc::from(vec![anicraft_doc::Filter::Blur { blur_x: 4.0, blur_y: 4.0, quality: 1 }]);
        let (scene, st) = prepare_scene(&filtered, &view(16, 16)).unwrap();
        let (pm, rst) = render(&filtered, &view(16, 16)).unwrap();
        assert_eq!((st.drawn, st.culled), (rst.drawn, rst.culled));
        assert_eq!(scene.layers.len(), 1);
        let (f, l) = (&scene.fills[0], &scene.layers[0]);
        assert_eq!((scene.fills.len(), f.layer, f.group, f.bounds), (1, Some(0), Some(0), raster::IRect { x0: 0, y0: 0, x1: 16, y1: 16 }));
        assert_eq!(l.filters, vec![filters::FilterOp::Blur(filters::BoxBlur { nx: 4, ny: 4, passes: 1 })]);
        assert_eq!((l.view.width, l.view.height), (l.bounds.width() as u32, l.bounds.height() as u32));
        let (mut layer, _) = render(&l.list, &l.view).unwrap();
        filters::apply(&mut layer.data, l.bounds.width(), l.bounds.height(), &filtered.groups[0].filters, 1.0);
        let at = |x: i32, y: i32| layer.data[((y - l.bounds.y0) * l.bounds.width() as i32 + x - l.bounds.x0) as usize];
        assert_eq!(pm.pixel(5, 6).unwrap(), at(5, 6), "the group is opaque and normal: the layer as it is");
        // Bitmap fills come as bitmap shaders.
        let px = std::sync::Arc::new(anicraft_doc::Pixels { width: 1, height: 1, rgba: vec![255; 4] });
        let mut bm = item(Path::rect(0.0, 0.0, 4.0, 4.0), Paint::Bitmap { bitmap: anicraft_doc::BitmapId(1), repeat: false, matrix: Affine::IDENTITY });
        bm.image = Some(px);
        let (scene, _) = prepare_scene(&list(vec![bm]), &view(16, 16)).unwrap();
        assert!(matches!(scene.fills[0].shader, Shader::Bitmap { .. }) && scene.layers.is_empty());
    }

    #[test]
    fn guide_artwork_never_renders() {
        let mut g = item(Path::rect(0.0, 0.0, 8.0, 8.0), Paint::Solid(Rgba::BLACK));
        g.guide = true;
        let (pm, st) = render(&list(vec![g]), &view(8, 8)).unwrap();
        assert_eq!((alpha_sum(&pm), st.drawn), (0.0, 0));
    }

    #[test]
    fn empty_mask_hides_everything_and_unclipped_items_are_untouched() {
        let mut clipped = item(Path::rect(0.0, 0.0, 8.0, 8.0), Paint::Solid(Rgba::BLACK));
        clipped.clip = Some(0);
        let free = item(Path::rect(0.0, 0.0, 2.0, 2.0), Paint::Solid(Rgba::BLACK));
        let (pm, st) = render(&DisplayList { clip_bones: Vec::new(), left_out: false, links: Vec::new(), clip_modes: Vec::new(), items: vec![clipped, free.clone()], clip_parents: vec![None], groups: Vec::new() }, &view(8, 8)).unwrap();
        assert_eq!(st.drawn, 1);
        assert_eq!(pm, render(&list(vec![free]), &view(8, 8)).unwrap().0);
    }

    #[test]
    fn nested_clips_intersect_and_bad_links_draw_nothing() {
        let mut fill = item(Path::rect(0.0, 0.0, 64.0, 64.0), Paint::Solid(Rgba::BLACK));
        fill.clip = Some(1);
        let mut outer = item(Path::rect(0.0, 0.0, 32.0, 64.0), Paint::Solid(Rgba::BLACK));
        outer.masks = Some(0);
        let mut inner = item(Path::rect(0.0, 16.0, 64.0, 32.0), Paint::Solid(Rgba::BLACK));
        inner.masks = Some(1);
        let items = vec![fill, outer, inner];
        // Clip 1 lies inside clip 0: a 32 × 32 square across two render bands survives.
        let (pm, _) = render(&DisplayList { clip_bones: Vec::new(), left_out: false, links: Vec::new(), clip_modes: Vec::new(), items: items.clone(), clip_parents: vec![None, Some(0)], groups: Vec::new() }, &view(64, 64)).unwrap();
        assert!((alpha_sum(&pm) - 32.0 * 32.0).abs() < 1e-2, "{}", alpha_sum(&pm));
        // A parent link pointing forward (malformed) or out of range masks everything out.
        for parents in [vec![Some(1), Some(1)], vec![None, Some(9)]] {
            let (pm, _) = render(&DisplayList { clip_bones: Vec::new(), left_out: false, links: Vec::new(), clip_modes: Vec::new(), items: items.clone(), clip_parents: parents, groups: Vec::new() }, &view(64, 64)).unwrap();
            assert_eq!(alpha_sum(&pm), 0.0);
        }
    }

    fn view(w: u32, h: u32) -> View {
        View { transform: Affine::IDENTITY, width: w, height: h, background: None }
    }

    fn alpha_sum(p: &Pixmap) -> f32 {
        p.data.iter().map(|c| c[3]).sum()
    }

    #[test]
    fn circle_area_matches_pi_r2() {
        let r = 40.0;
        let dl = list(vec![item(Path::ellipse(50.0, 50.0, r, r), Paint::Solid(Rgba::BLACK))]);
        let (pm, _) = render(&dl, &view(100, 100)).unwrap();
        let area = std::f32::consts::PI * r * r;
        let err = (alpha_sum(&pm) - area).abs() / area;
        assert!(err < 0.005, "relative error {err}");
    }

    #[test]
    fn rect_is_pixel_exact_and_clipped() {
        let dl = list(vec![item(Path::rect(-10.0, 2.0, 15.0, 3.0), Paint::Solid(Rgba::WHITE))]);
        let (pm, _) = render(&dl, &view(8, 8)).unwrap();
        assert_eq!(pm.pixel(0, 2).unwrap(), [1.0, 1.0, 1.0, 1.0]);
        assert_eq!(pm.pixel(4, 4).unwrap(), [1.0, 1.0, 1.0, 1.0]);
        assert_eq!(pm.pixel(5, 3).unwrap()[3], 0.0);
        assert_eq!(pm.pixel(0, 1).unwrap()[3], 0.0);
        assert!((alpha_sum(&pm) - 15.0).abs() < 1e-3);
    }

    #[test]
    fn stroke_covers_expected_area() {
        let mut it = item(Path::line(Vec2::new(10.0, 20.0), Vec2::new(90.0, 20.0)), Paint::Solid(Rgba::BLACK));
        it.fill = None;
        it.stroke = Some(anicraft_doc::Stroke::new(Rgba::BLACK, 4.0));
        let (pm, _) = render(&list(vec![it]),&view(100, 40)).unwrap();
        // 80 × 4 body plus two round caps (π · 2²)
        let expected = 80.0 * 4.0 + std::f32::consts::PI * 4.0;
        assert!((alpha_sum(&pm) - expected).abs() / expected < 0.01, "{}", alpha_sum(&pm));
    }

    fn stroked(path: Path, width: f32, profile: Option<anicraft_doc::WidthProfile>) -> DisplayItem {
        let mut it = item(path, Paint::Solid(Rgba::BLACK));
        it.fill = None;
        it.stroke = Some(anicraft_doc::Stroke::new(Rgba::BLACK, width).with_profile(profile));
        it
    }

    #[test]
    fn a_tapered_stroke_covers_the_profile_integral() {
        // Taper both ends on an 80-unit line, nominal width 8: the half-width is 4·f(t), f the
        // monotone cubic 0 → 1 → 0. Each half is a Hermite segment (h = ½, ends 0 and 1,
        // tangents 2 and 0), whose integral is h·(0 + 1)/2 + h²·(2 − 0)/12 = 7/24; no caps.
        let taper = anicraft_doc::ProfilePreset::TaperBoth.profile();
        let (pm, _) = render(&list(vec![stroked(Path::line(Vec2::new(10.0, 20.0), Vec2::new(90.0, 20.0)), 8.0, taper.clone())]), &view(100, 40)).unwrap();
        let expected = 2.0 * 4.0 * 80.0 * (7.0 / 12.0);
        assert!((alpha_sum(&pm) - expected).abs() / expected < 0.01, "{} vs {expected}", alpha_sum(&pm));
        // Thin at the ends, full in the middle.
        assert_eq!(pm.pixel(50, 17).unwrap()[3], 1.0);
        assert_eq!(pm.pixel(12, 17).unwrap()[3], 0.0);
        // The profile lives in the shape's space: twice the scale, four times the area.
        let mut big = stroked(Path::line(Vec2::new(10.0, 20.0), Vec2::new(90.0, 20.0)), 8.0, taper);
        big.transform = Affine::scale(2.0, 2.0);
        let (pm2, _) = render(&list(vec![big]), &view(200, 80)).unwrap();
        assert!((alpha_sum(&pm2) / alpha_sum(&pm) - 4.0).abs() < 0.04, "{}", alpha_sum(&pm2) / alpha_sum(&pm));
    }

    #[test]
    fn constant_profiles_match_uniform_strokes_and_one_side_stays_on_its_side() {
        let line = || Path::line(Vec2::new(10.0, 20.0), Vec2::new(90.0, 20.0));
        let p = |l: f32, r: f32| anicraft_doc::WidthProfile::new(vec![anicraft_doc::WidthPoint::new(0.5, l, r)]);
        // 1.5 × a 4-wide stroke is a 6-wide one: body plus round caps.
        let (wide, _) = render(&list(vec![stroked(line(), 4.0, p(1.5, 1.5))]), &view(100, 40)).unwrap();
        let expected = 80.0 * 6.0 + std::f32::consts::PI * 9.0;
        assert!((alpha_sum(&wide) - expected).abs() / expected < 0.01, "{}", alpha_sum(&wide));
        // All on the left (above a line heading right): a 4-wide band, with half-disc caps.
        let (left, _) = render(&list(vec![stroked(line(), 4.0, p(2.0, 0.0))]), &view(100, 40)).unwrap();
        let expected = 80.0 * 4.0 + std::f32::consts::PI * 4.0;
        assert!((alpha_sum(&left) - expected).abs() / expected < 0.01, "{}", alpha_sum(&left));
        assert_eq!(left.pixel(50, 17).unwrap()[3], 1.0);
        assert_eq!(left.pixel(50, 22).unwrap()[3], 0.0, "nothing on the right");
        // A mirror swaps the sides as seen on screen.
        let mut flipped = stroked(line(), 4.0, p(2.0, 0.0));
        flipped.transform = Affine::translate(0.0, 40.0).mul(&Affine::scale(1.0, -1.0));
        let (f, _) = render(&list(vec![flipped]), &view(100, 40)).unwrap();
        assert_eq!(f.pixel(50, 22).unwrap()[3], 1.0);
        assert_eq!(f.pixel(50, 17).unwrap()[3], 0.0);
    }

    /// `cargo test -p anicraft-render --release -- --ignored --nocapture variable_stroke_cost`
    #[test]
    #[ignore = "measurement"]
    fn variable_stroke_cost() {
        use anicraft_doc::{Cap, Dash, Join, StrokeStyle};
        let strokes = |profile: Option<anicraft_doc::WidthProfile>, style: StrokeStyle| {
            let items = (0..300)
                .map(|i| {
                    let (x, y) = ((i % 20) as f32 * 64.0, (i / 20) as f32 * 48.0);
                    let mut p = Path::new();
                    p.move_to(Vec2::new(x, y + 40.0)).cubic_to(Vec2::new(x + 10.0, y - 20.0), Vec2::new(x + 50.0, y + 80.0), Vec2::new(x + 60.0, y + 10.0));
                    let mut it = stroked(p, 6.0, profile.clone());
                    it.stroke = it.stroke.map(|st| st.with_style(style.clone()));
                    it
                })
                .collect();
            list(items)
        };
        let round = StrokeStyle::default();
        let miter = StrokeStyle { cap: Cap::Square, join: Join::Miter, ..StrokeStyle::default() };
        let dashed = StrokeStyle { cap: Cap::Butt, dash: Dash::dashed(8.0, 4.0), ..StrokeStyle::default() };
        let dotted = StrokeStyle { dash: Dash::dotted(4.0), ..StrokeStyle::default() };
        let taper = || anicraft_doc::ProfilePreset::TaperBoth.profile();
        for (name, dl) in [
            ("uniform", strokes(None, round.clone())),
            ("taper_both", strokes(taper(), round)),
            ("bulge", strokes(anicraft_doc::ProfilePreset::Bulge.profile(), StrokeStyle::default())),
            ("square + miter", strokes(None, miter)),
            ("dashed 8/4", strokes(None, dashed.clone())),
            ("dotted 4", strokes(None, dotted)),
            ("taper_both dashed", strokes(taper(), dashed)),
        ] {
            let mut ms: Vec<f64> = (0..9)
                .map(|_| {
                    let t = std::time::Instant::now();
                    let _ = render(&dl, &view(1280, 720)).unwrap();
                    t.elapsed().as_secs_f64() * 1000.0
                })
                .collect();
            ms.sort_by(f64::total_cmp);
            println!("300 strokes, 1280x720, {name}: median {:.2} ms", ms[4]);
        }
    }

    #[test]
    fn src_over_order() {
        let a = item(Path::rect(0.0, 0.0, 4.0, 4.0), Paint::Solid(Rgba::new(1.0, 0.0, 0.0, 1.0)));
        let b = item(Path::rect(0.0, 0.0, 4.0, 4.0), Paint::Solid(Rgba::new(0.0, 0.0, 1.0, 0.5)));
        let (pm, _) = render(&list(vec![a, b]),&view(4, 4)).unwrap();
        let p = pm.pixel(1, 1).unwrap();
        assert!((p[0] - 0.5).abs() < 1e-5 && (p[2] - 0.5).abs() < 1e-5 && (p[3] - 1.0).abs() < 1e-5);
    }

    #[test]
    fn demo_renders_deterministically() {
        let d = sample::demo();
        let a = render_frame(&d, 7, 0.5).unwrap();
        let b = render_frame(&d, 7, 0.5).unwrap();
        assert_eq!(a.to_rgba8(), b.to_rgba8());
        assert_eq!((a.width, a.height), (640, 360));
        // Frames differ because things move.
        let c = render_frame(&d, 20, 0.5).unwrap();
        assert_ne!(a.to_rgba8(), c.to_rgba8());
        let png = a.encode_png().unwrap();
        assert_eq!(&png[1..4], b"PNG");
    }

    #[test]
    fn offscreen_items_are_culled_without_changing_pixels() {
        let on = item(Path::rect(2.0, 2.0, 4.0, 4.0), Paint::Solid(Rgba::BLACK));
        let off = item(Path::ellipse(500.0, 500.0, 10.0, 10.0), Paint::Solid(Rgba::BLACK));
        let (a, sa) = render(&list(vec![on.clone(), off]),&view(16, 16)).unwrap();
        let (b, _) = render(&list(vec![on]),&view(16, 16)).unwrap();
        assert_eq!(sa.culled, 1);
        assert_eq!(sa.drawn, 1);
        assert_eq!(a, b);
    }

    #[test]
    fn band_boundaries_do_not_change_coverage() {
        // A rectangle with fractional edges spanning three 32-row bands keeps its exact area.
        let dl = list(vec![item(Path::rect(3.25, 20.5, 40.0, 61.75), Paint::Solid(Rgba::BLACK))]);
        let (pm, _) = render(&dl, &view(64, 100)).unwrap();
        assert!((alpha_sum(&pm) - 40.0 * 61.75).abs() < 1e-2, "{}", alpha_sum(&pm));
        // and a full row inside the shape is fully covered on both sides of a band edge
        for y in [31, 32] {
            assert_eq!(pm.pixel(10, y).unwrap()[3], 1.0);
        }
    }

    #[test]
    fn many_shapes_render_identically_across_runs() {
        let d = sample::stress(4, 300, 24);
        let a = render_frame(&d, 5, 0.5).unwrap();
        for _ in 0..3 {
            assert_eq!(render_frame(&d, 5, 0.5).unwrap(), a);
        }
    }

    #[test]
    fn huge_surface_is_refused() {
        assert!(matches!(Pixmap::new(100_000, 100_000), Err(RenderError::TooLarge(..))));
    }

    #[test]
    fn blend_modes_follow_the_compositing_formulas() {
        let red = [1.0, 0.0, 0.0, 1.0];
        let grey = [0.5, 0.5, 0.5, 1.0];
        let close = |a: Premul, b: [f32; 4]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5);
        assert!(close(blend(BlendMode::Multiply, red, grey), [0.5, 0.0, 0.0, 1.0]));
        assert!(close(blend(BlendMode::Screen, red, grey), [1.0, 0.5, 0.5, 1.0]));
        assert!(close(blend(BlendMode::Darken, red, grey), [0.5, 0.0, 0.0, 1.0]));
        assert!(close(blend(BlendMode::Lighten, red, grey), [1.0, 0.5, 0.5, 1.0]));
        assert!(close(blend(BlendMode::Difference, red, grey), [0.5, 0.5, 0.5, 1.0]));
        assert!(close(blend(BlendMode::Add, red, grey), [1.0, 0.5, 0.5, 1.0]));
        assert!(close(blend(BlendMode::Subtract, red, grey), [0.0, 0.5, 0.5, 1.0]));
        assert!(close(blend(BlendMode::Invert, red, grey), [0.5, 0.5, 0.5, 1.0]));
        assert!(close(blend(BlendMode::Erase, red, grey), [0.0, 0.0, 0.0, 0.0]));
        assert!(close(blend(BlendMode::Alpha, [0.0, 0.0, 0.0, 0.5], grey), [0.25, 0.25, 0.25, 0.5]));
        // Over nothing, a blend mode is just the source; a clear source leaves the backdrop.
        assert!(close(blend(BlendMode::Multiply, red, [0.0; 4]), red));
        assert!(close(blend(BlendMode::Multiply, [0.0; 4], grey), grey));
    }

    #[test]
    fn a_multiply_group_darkens_what_is_below() {
        let bg = item(Path::rect(0.0, 0.0, 20.0, 10.0), Paint::Solid(Rgba::new(0.5, 0.5, 1.0, 1.0)));
        let mut top = item(Path::rect(0.0, 0.0, 10.0, 10.0), Paint::Solid(Rgba::new(1.0, 0.0, 0.0, 1.0)));
        top.group = Some(0);
        let dl = DisplayList { clip_bones: Vec::new(), left_out: false, links: Vec::new(), clip_modes: Vec::new(), items: vec![bg, top], clip_parents: vec![], groups: vec![anicraft_doc::Group { parent: None, alpha: 1.0, blend: BlendMode::Multiply, filters: Default::default(), clip: None }] };
        let (pm, _) = render(&dl, &View { background: Some(Rgba::WHITE), ..view(20, 10) }).unwrap();
        let p = pm.pixel(5, 5).unwrap();
        assert!((p[0] - 0.5).abs() < 1e-3 && p[1].abs() < 1e-3 && p[2].abs() < 1e-3, "red × lavender: {p:?}");
        let q = pm.pixel(15, 5).unwrap();
        assert!((q[2] - 1.0).abs() < 1e-3, "outside the group unchanged: {q:?}");
    }
}

#[cfg(test)]
#[path = "warp_tests.rs"]
mod warp_tests;

#[cfg(test)]
mod layer_fx_cpu_tests {
    use super::*;
    use std::collections::BTreeMap;

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn invalid_embedded_script_preserves_pixels_and_reports_failure() {
        let original = [0.2, 0.3, 0.4, 1.0];
        let mut image = Pixmap { width: 1, height: 1, data: vec![original] };
        let fx = LayerFx { instance_id: 991, package: anicraft_doc::COMPOSECRAFT_FX_PACKAGE.into(), enabled: true, parameters: BTreeMap::new() };
        let following = LayerFx { instance_id: 992, package: "anicraft.builtin.tint".into(), enabled: true, parameters: BTreeMap::new() };
        let error = apply_layer_fx_to_pixmap(&mut image, None, &[fx, following], 1.0, 1).unwrap_err();
        assert!(matches!(error, RenderError::Composition(ref reason) if reason.contains("missing composition script") && reason.contains("FX #991")));
        assert_eq!(image.data[0], original, "a failing effect must not modify the source or execute following effects");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn composecraft_context_uses_local_scene_time_without_changing_reader_frame() {
        let mut doc = Document::default();
        doc.stage.fps = 25.0;
        let a = FxClock::new(120, 2.25);
        let b = FxClock::new(120, 2.75);
        let fields = serde_json::json!({"amount": 0.5, "flag": true});
        let first = composecraft_context_in_layer(a, Some(&doc), None, Some(&fields)).unwrap();
        let second = composecraft_context_in_layer(b, Some(&doc), None, None).unwrap();
        assert_eq!(first.frame(), 3);
        assert_eq!(second.frame(), 3);
        assert!((first.time() - 3.25).abs() < 1e-12);
        assert!((second.time() - 3.75).abs() < 1e-12);
        assert_eq!(first.get("amount"), Some(serde_json::json!(0.5)));
        assert_eq!(second.get("amount"), None);
        assert_eq!(a.render_frame, b.render_frame);
        assert!(composecraft_context_in_layer(a, Some(&doc), None, Some(&serde_json::json!({"time": 99}))).is_err());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn composecraft_effect_is_clipped_to_stage_without_changing_the_pasteboard() {
        let mut doc = Document::default();
        doc.stage.width = 2;
        doc.stage.height = 2;
        let mut script = composecraft_runtime::template(2, 2).unwrap();
        let (mut prepared, boundaries) = composecraft_runtime::validate_script(&script).unwrap();
        let invert = prepared.graph.add(composition_core::NodeOp::Invert, "Invert").unwrap();
        prepared.graph.connect(boundaries.reader, invert, 0).unwrap();
        prepared.graph.connect(invert, boundaries.writer, 0).unwrap();
        script["graph"] = serde_json::to_value(prepared.graph).unwrap();
        let fx = LayerFx { instance_id: 992, package: anicraft_doc::COMPOSECRAFT_FX_PACKAGE.into(), enabled: true, parameters: BTreeMap::from([("script".into(), script)]) };
        let mut image = Pixmap { width: 4, height: 2, data: vec![[0.2, 0.3, 0.4, 1.0]; 8] };
        let view = View { transform: Affine::translate(1.0, 0.0), width: 4, height: 2, background: None };
        apply_layer_fx_to_pixmap_in_view(&mut image, Some(&doc), &[fx], 1.0, FxClock::new(1, 1.0), Some(&view), None).unwrap();
        assert_eq!(image.data[0], [0.2, 0.3, 0.4, 1.0]);
        assert_eq!(image.data[3], [0.2, 0.3, 0.4, 1.0]);
        let middle = image.data[1];
        for (actual, expected) in middle[..3].iter().zip([0.98530468, 0.96708974, 0.93915606]) { assert!((*actual - expected).abs() < 1e-5); }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn composecraft_rotated_stage_masks_source_pixels_outside_the_stage() {
        let mut doc = Document::default();
        doc.stage.width = 2;
        doc.stage.height = 2;
        let transform = Affine::translate(4.0, 1.0).mul(&Affine::rotate(std::f32::consts::FRAC_PI_4));
        let view = View { transform, width: 8, height: 6, background: None };
        let mut image = Pixmap { width: 8, height: 6, data: vec![[0.9, 0.1, 0.1, 1.0]; 48] };
        let (x0, y0, x1, y1, inverse) = composecraft_stage_bounds(&image, &doc, &view).unwrap().unwrap();
        let stage_mask = Some((inverse, doc.stage.width as f32, doc.stage.height as f32));
        assert!(x0 <= 2 && x1 > 4 && y0 <= 1 && y1 > 2);
        assert!(!composecraft_stage_contains(stage_mask, 2, 1));
        assert!(composecraft_stage_contains(stage_mask, 4, 2));
        let input = composecraft_stage_input(&image, x0, y0, x1, y1, stage_mask, |pixel| pixel);
        let at = |x: u32, y: u32| ((y - y0) * (x1 - x0) + x - x0) as usize;
        assert_eq!(input[at(2, 1)], [0.0; 4]);
        assert_eq!(input[at(4, 2)], [0.9, 0.1, 0.1, 1.0]);
        let mut script = composecraft_runtime::template(x1 - x0, y1 - y0).unwrap();
        let (mut prepared, boundaries) = composecraft_runtime::validate_script(&script).unwrap();
        let invert = prepared.graph.add(composition_core::NodeOp::Invert, "Invert").unwrap();
        prepared.graph.connect(boundaries.reader, invert, 0).unwrap();
        prepared.graph.connect(invert, boundaries.writer, 0).unwrap();
        script["graph"] = serde_json::to_value(prepared.graph).unwrap();
        render_composecraft_fx(&mut image, Some(&doc), Some(&view), &script, FxClock::new(1, 1.0), None, None).unwrap();
        assert_eq!(image.pixel(2, 1), Some([0.9, 0.1, 0.1, 1.0]));
        let inside = image.pixel(4, 2).unwrap();
        for (actual, expected) in inside[..3].iter().zip([0.49842659, 0.99558118, 0.99558118]) { assert!((*actual - expected).abs() < 1e-5); }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn composecraft_stage_accepts_smaller_upstream_output_format() {
        // Stage is 4×2 while the selected AC_RESULT branch renders at 2×2.
        // The embedded in-memory Writer accepts the smaller canvas without
        // distorting its pixels or issuing a request beyond its source bounds.
        let mut image = Pixmap::new(4, 2).unwrap();
        image.data.fill([0.0; 4]);
        let mut script = composecraft_runtime::template(4, 2).unwrap();
        let (mut prepared, boundaries) = composecraft_runtime::validate_script(&script).unwrap();
        let small = prepared.graph.add(composition_core::NodeOp::Checkerboard {
            color_a: [0.8, 0.2, 0.1, 1.0], color_b: [0.8, 0.2, 0.1, 1.0],
            cell_size: 1.0, width: 2, height: 2,
        }, "smaller source").unwrap();
        prepared.graph.connect(small, boundaries.writer, 0).unwrap();
        script["graph"] = serde_json::to_value(prepared.graph).unwrap();
        render_composecraft_fx(&mut image, None, None, &script, FxClock::new(1, 1.0), None, None).unwrap();
        assert_eq!((image.width, image.height), (4, 2));
        for y in 0..2usize {
            for x in 0..4usize {
                let pixel = image.data[y * 4 + x];
                if x < 2 {
                    assert!(pixel[0] > 0.79 && pixel[3] > 0.99);
                } else {
                    assert_eq!(pixel, [0.0; 4], "do not stretch the smaller source across Stage");
                }
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn composecraft_crop_clears_outside_pixels_without_resizing_stage() {
        let mut image = Pixmap::new(4, 3).unwrap();
        image.data.fill([0.2, 0.3, 0.4, 1.0]);
        let mut script = composecraft_runtime::template(4, 3).unwrap();
        let (mut prepared, bounds) = composecraft_runtime::validate_script(&script).unwrap();
        let crop = prepared.graph.add(composition_core::NodeOp::Crop { x: 1, y: 1, width: 2, height: 1 }, "Crop").unwrap();
        prepared.graph.connect(bounds.reader, crop, 0).unwrap();
        prepared.graph.connect(crop, bounds.writer, 0).unwrap();
        script["graph"] = serde_json::to_value(&prepared.graph).unwrap();
        render_composecraft_fx(&mut image, None, None, &script, FxClock::new(1, 1.0), None, None).unwrap();
        assert_eq!((image.width, image.height), (4, 3));
        for y in 0..3 {
            for x in 0..4 {
                let value = image.data[y * 4 + x];
                if (1..3).contains(&x) && y == 1 { for (actual, expected) in value.iter().zip([0.2, 0.3, 0.4, 1.0]) { assert!((*actual - expected).abs() < 1e-6); } }
                else { assert_eq!(value, [0.0; 4]); }
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn composecraft_color_boundary_matches_srgb_reader_and_viewer() {
        let mut script = composecraft_runtime::template(3, 1).unwrap();
        let (mut prepared, boundaries) = composecraft_runtime::validate_script(&script).unwrap();
        let invert = prepared.graph.add(composition_core::NodeOp::Invert, "Invert").unwrap();
        prepared.graph.connect(boundaries.reader, invert, 0).unwrap();
        prepared.graph.connect(invert, boundaries.writer, 0).unwrap();
        script["graph"] = serde_json::to_value(prepared.graph).unwrap();
        let mut image = Pixmap { width: 3, height: 1, data: vec![[0.2, 0.3, 0.4, 1.0], [0.1, 0.15, 0.2, 0.5], [0.0; 4]] };
        render_composecraft_fx(&mut image, None, None, &script, FxClock::new(1, 1.0), None, None).unwrap();
        let expected = [0.98530468, 0.96708974, 0.93915606, 1.0];
        for (actual, reference) in image.data[0].iter().zip(expected) { assert!((*actual - reference).abs() < 1e-5); }
        for (actual, reference) in image.data[1].iter().zip(expected.map(|channel| channel * 0.5)) { assert!((*actual - reference).abs() < 1e-5); }
        assert_eq!(image.data[2], [0.0; 4]);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn composecraft_roi_bands_keep_color_alpha_and_global_crop() {
        // More than two default 16-row ROI bands; distinct rows and alpha expose
        // misordered bands, wrong coordinates and straight/premultiplied mixups.
        let (width, height) = (11, 53);
        let mut image = Pixmap::new(width, height).unwrap();
        for y in 0..height {
            for x in 0..width {
                let a = (x + 1) as f32 / width as f32;
                image.data[(y * width + x) as usize] = [a * y as f32 / height as f32, a * 0.25, a * 0.7, a];
            }
        }
        let before = image.clone();
        let mut script = composecraft_runtime::template(width, height).unwrap();
        let (mut prepared, bounds) = composecraft_runtime::validate_script(&script).unwrap();
        let crop = prepared.graph.add(composition_core::NodeOp::Crop { x: 2, y: 7, width: 7, height: 38 }, "Crop").unwrap();
        prepared.graph.connect(bounds.reader, crop, 0).unwrap();
        prepared.graph.connect(crop, bounds.writer, 0).unwrap();
        script["graph"] = serde_json::to_value(prepared.graph).unwrap();
        render_composecraft_fx(&mut image, None, None, &script, FxClock::new(0, 0.0), None, None).unwrap();
        for y in 0..height {
            for x in 0..width {
                let index = (y * width + x) as usize;
                if (2..9).contains(&x) && (7..45).contains(&y) {
                    for (actual, expected) in image.data[index].iter().zip(before.data[index]) { assert!((*actual - expected).abs() < 1e-5); }
                } else { assert_eq!(image.data[index], [0.0; 4]); }
            }
        }
        let stats = composecraft_scheduler_stats();
        assert!((1..=32).contains(&stats.capacity));
        assert!(stats.peak > 0, "embedded runtime must use the CORE-R18 scheduler");
    }

    #[test]
    fn composecraft_identity_preserves_shape_in_a_keyframe() {
        use anicraft_doc::{ColorEffect, Element, ElementId, ElementKind, Keyframe, Layer, Shape};
        use anicraft_geom::Path;
        use std::sync::Arc;
        let mut doc = Document::default();
        doc.stage.width = 32;
        doc.stage.height = 32;
        let mut key = Keyframe::new(5, 1);
        key.elements.push(Arc::new(Element {
            id: ElementId(17), name: String::new(), transform: Affine::IDENTITY,
            color: ColorEffect::default(),
            kind: ElementKind::Shape(Shape::filled(Path::rect(4.0, 4.0, 20.0, 20.0), Paint::Solid(Rgba::new(0.9, 0.2, 0.1, 1.0)))),
        }));
        let mut layer = Layer::new(LayerId(18), "keyed artwork");
        layer.keyframes = vec![Arc::new(key)];
        doc.timeline_mut(0).layers = vec![Arc::new(layer)];
        let base = render_frame(&doc, 5, 1.0).expect("unfiltered keyed artwork");
        assert!(base.pixel(10, 10).is_some_and(|pixel| pixel[0] > 0.5));
        let script = composecraft_runtime::template(32, 32).expect("default identity graph");
        let layer = doc.timeline_mut(0).layer_mut(LayerId(18)).expect("artwork layer");
        layer.fx_stack.push(LayerFx {
            instance_id: 1, package: anicraft_doc::COMPOSECRAFT_FX_PACKAGE.into(), enabled: true,
            parameters: BTreeMap::from([("script".into(), script)]),
        });
        let filtered = render_frame(&doc, 5, 1.0).expect("ComposeCraft identity graph");
        assert_eq!(filtered.to_rgba8(), base.to_rgba8(), "a newly assigned identity FX must preserve displayed pixels");
        let fx = &mut doc.timeline_mut(0).layer_mut(LayerId(18)).expect("artwork layer").fx_stack[0];
        fx.parameters.insert(anicraft_doc::COMPOSECRAFT_CONTEXT_PARAM.into(), serde_json::json!({"strength": 0.8, "shot": "S1"}));
        let with_context = render_frame(&doc, 5, 1.0).expect("identity with context");
        assert_eq!(with_context.to_rgba8(), base.to_rgba8());
        let fx = &mut doc.timeline_mut(0).layer_mut(LayerId(18)).expect("artwork layer").fx_stack[0];
        fx.parameters.insert(anicraft_doc::COMPOSECRAFT_CONTEXT_PARAM.into(), serde_json::json!({"frame": 3}));
        assert!(matches!(render_frame(&doc, 5, 1.0), Err(RenderError::Composition(_))));
    }

    #[test]
    fn cpu_tint_changes_premultiplied_pixels() {
        let mut image = Pixmap { width: 1, height: 1, data: vec![[0.2, 0.4, 0.6, 0.8]] };
        let mut parameters = BTreeMap::new();
        parameters.insert("tint".to_string(), serde_json::json!([1.0, 0.0, 0.0, 0.5]));
        let fx = LayerFx { instance_id: 1, package: "anicraft.builtin.tint".into(), enabled: true, parameters };
        apply_layer_fx_to_pixmap(&mut image, None, std::slice::from_ref(&fx), 1.0, 1).unwrap();
        // The built-in WGSL and CPU Tint mix premultiplied RGB with
        // weight = amount * tint alpha. Coverage is never multiplied by tint alpha.
        let px = image.data[0];
        for (actual, expected) in px.iter().zip([0.5_f32, 0.2, 0.3, 0.8]) {
            assert!((*actual - expected).abs() < 0.0001, "Tint: {px:?}");
        }
        let mut fx = fx;
        for (amount, expected) in [(0.0, [0.2, 0.4, 0.6, 0.8]), (0.5, [0.35, 0.3, 0.45, 0.8])] {
            image.data[0] = [0.2, 0.4, 0.6, 0.8];
            fx.parameters.insert("amount".into(), serde_json::json!(amount));
            apply_layer_fx_to_pixmap(&mut image, None, std::slice::from_ref(&fx), 1.0, 1).unwrap();
            for (actual, expected) in image.data[0].iter().zip(expected) {
                assert!((*actual - expected).abs() < 0.0001, "Tint amount {amount}: {:?}", image.data[0]);
            }
        }
    }
}

#[cfg(test)]
mod linked_scene_movieclip_tests {
    use super::*;
    use anicraft_doc::{BlendMode, ColorEffect, Element, ElementId, ElementKind, LoopMode,
        MovieClipTiming, ResolvedSceneSource, Shape, Symbol, SymbolId, SymbolKind};
    use anicraft_geom::{Affine, Path};
    use std::sync::Arc;

    #[test]
    fn linked_movieclip_uses_live_host_hydra_pixels_not_stale_source_snapshot() {
        use anicraft_doc::{Bitmap, BitmapId, Layer, LayerId, UsdHydra};
        let foreign_id = SymbolId(201);
        let virtual_id = SymbolId(202);
        let clip_id = SymbolId(777);
        let mut source = Document::default();
        source.stage.width = 32;
        source.stage.height = 24;
        let mut symbol_layer = Layer::new(LayerId(301), "USD image");
        let original_image = Bitmap::from_rgba(BitmapId(401), "old USD", 32, 24, vec![0, 0, 255, 255].repeat(32 * 24)).unwrap();
        symbol_layer.keyframe_mut(0).unwrap().elements.push(Arc::new(Element {
            id: ElementId(302), name: String::new(), transform: Affine::IDENTITY,
            color: ColorEffect::default(), kind: ElementKind::Shape(Shape::filled(
                Path::rect(4.0, 4.0, 20.0, 12.0), Paint::Bitmap {
                    bitmap: original_image.id, repeat: false, matrix: Affine::IDENTITY,
                })),
        }));
        let original = Symbol { description: String::new(),
            id: foreign_id, name: "USD tree".into(), kind: SymbolKind::Graphic,
            linkage: None, scale_grid: None, scale_grid_kept: None,
            timeline: anicraft_doc::Timeline { layers: vec![Arc::new(symbol_layer)] },
            usd: Some(UsdHydra { spec: Default::default(), cached_signature: None,
                embedded_image: Some(original_image), cache_generation: 1, view_keys: Vec::new() }),
        };
        source.library.push(Arc::new(original.clone()));
        let scene_layer = Arc::make_mut(&mut Arc::make_mut(&mut source.scenes[0]).timeline.layers[0]);
        scene_layer.keyframe_mut(0).unwrap().elements.push(Arc::new(Element {
            id: ElementId(303), name: String::new(), transform: Affine::IDENTITY,
            color: ColorEffect::default(), kind: ElementKind::Symbol {
                symbol: foreign_id, loop_mode: LoopMode::Loop, first_frame: 0,
                playback: MovieClipTiming::default(), blend: BlendMode::Normal,
                filters: Vec::new(), events: Vec::new(), pivot: None,
            },
        }));
        let mut host = Document::default();
        host.stage.width = 32;
        host.stage.height = 24;
        let instance = Element { id: ElementId(778), name: "clip".into(),
            transform: Affine::IDENTITY, color: ColorEffect::default(),
            kind: ElementKind::Symbol { symbol: clip_id, loop_mode: LoopMode::Loop,
                first_frame: 0, playback: MovieClipTiming::default(), blend: BlendMode::Normal,
                filters: Vec::new(), events: Vec::new(), pivot: None },
        };
        Arc::make_mut(&mut Arc::make_mut(&mut host.scenes[0]).timeline.layers[0])
            .keyframe_mut(0).unwrap().elements.push(Arc::new(instance));
        host.resolved_symbols.push(Arc::new(Symbol { description: String::new(), id: clip_id, name: "linked scene".into(),
            kind: SymbolKind::MovieClip, linkage: None, scale_grid: None, scale_grid_kept: None,
            timeline: source.timeline(0).clone(), usd: None }));
        let mut current = original;
        current.id = virtual_id;
        let updated_image = Bitmap::from_rgba(BitmapId(402), "new USD", 32, 24,
            vec![255, 0, 0, 255].repeat(32 * 24)).unwrap();
        current.usd.as_mut().unwrap().embedded_image = Some(updated_image.clone());
        current.usd.as_mut().unwrap().cache_generation += 1;
        let layer = Arc::make_mut(&mut current.timeline.layers[0]);
        let key = Arc::make_mut(&mut layer.keyframes[0]);
        let ElementKind::Shape(shape) = &mut Arc::make_mut(&mut key.elements[0]).kind else { panic!("missing Hydra image rectangle") };
        shape.fill = Some(Paint::Bitmap { bitmap: updated_image.id, repeat: false, matrix: Affine::IDENTITY });
        host.resolved_symbols.push(Arc::new(current.clone()));
        host.resolved_scene_sources.push(ResolvedSceneSource { symbol: clip_id,
            document: Arc::new(source), scene: 0, usd_symbols: vec![(foreign_id, virtual_id)] });
        let at = (8 * 32 + 8) * 4;
        let pix = render_frame_with_background(&host, 0, 1.0, None).unwrap();
        assert_eq!(&pix.to_rgba8()[at..at + 4], &[255, 0, 0, 255],
            "the linked scene must draw the host's updated Hydra image");
        // A linked Library proxy is another host-side copy of the same foreign
        // definition. Whichever copy was rendered most recently must win.
        let proxy_id = SymbolId(203);
        let mut proxy = current;
        proxy.id = proxy_id;
        let newer = Bitmap::from_rgba(BitmapId(403), "proxy render", 32, 24,
            vec![0, 255, 0, 255].repeat(32 * 24)).unwrap();
        proxy.usd.as_mut().unwrap().embedded_image = Some(newer.clone());
        proxy.usd.as_mut().unwrap().cache_generation += 1;
        let layer = Arc::make_mut(&mut proxy.timeline.layers[0]);
        let key = Arc::make_mut(&mut layer.keyframes[0]);
        let ElementKind::Shape(shape) = &mut Arc::make_mut(&mut key.elements[0]).kind else { panic!("missing proxy image rectangle") };
        shape.fill = Some(Paint::Bitmap { bitmap: newer.id, repeat: false, matrix: Affine::IDENTITY });
        host.resolved_symbols.push(Arc::new(proxy));
        host.resolved_scene_sources[0].usd_symbols.push((foreign_id, proxy_id));
        let pix = render_frame_with_background(&host, 0, 1.0, None).unwrap();
        assert_eq!(&pix.to_rgba8()[at..at + 4], &[0, 255, 0, 255],
            "the newer linked USD proxy image must take precedence");
        let old = host.resolved_scene_sources[0].document.library[0].usd.as_ref()
            .unwrap().embedded_image.as_ref().unwrap().pixels().unwrap();
        assert_eq!(&old.rgba[at..at + 4], &[0, 0, 255, 255],
            "the foreign document snapshot is never modified");
    }

    #[test]
    fn linked_movieclip_prepares_a_bitmap_of_the_actual_source_document() {
        let mut source = Document::default();
        source.stage.width = 32;
        source.stage.height = 24;
        let source_layer = Arc::make_mut(&mut source.scenes[0]);
        let layer = Arc::make_mut(&mut source_layer.timeline.layers[0]);
        layer.keyframe_mut(0).unwrap().elements.push(Arc::new(Element {
            id: ElementId(33), name: "red-shape".into(), transform: Affine::IDENTITY,
            color: ColorEffect::default(), kind: ElementKind::Shape(Shape::filled(
                Path::rect(4.0, 4.0, 20.0, 12.0), Paint::Solid(Rgba::new(1.0, 0.0, 0.0, 1.0)))),
        }));
        let id = SymbolId(777);
        let mut host = Document::default();
        host.stage.width = 32;
        host.stage.height = 24;
        let instance = Element { id: ElementId(778), name: "linked".into(),
            transform: Affine::IDENTITY, color: ColorEffect::default(),
            kind: ElementKind::Symbol { symbol:id, loop_mode:LoopMode::Loop,
                first_frame:0, playback:MovieClipTiming::default(), blend:BlendMode::Normal,
                filters:Vec::new(), events:Vec::new(), pivot:None },
        };
        Arc::make_mut(&mut Arc::make_mut(&mut host.scenes[0]).timeline.layers[0])
            .keyframe_mut(0).unwrap().elements.push(Arc::new(instance));
        host.resolved_symbols.push(Arc::new(Symbol { description: String::new(),id, name:"linked".into(),
            kind:SymbolKind::MovieClip, linkage:None, scale_grid:None,
            scale_grid_kept:None, timeline:source.timeline(0).clone(), usd:None}));
        host.resolved_scene_sources.push(ResolvedSceneSource {
            symbol:id, document:Arc::new(source), scene:0, usd_symbols: Vec::new(),
        });
        let prepared = prepare_linked_scene_movieclips(&host,0).unwrap().unwrap();
        assert_eq!(prepared.resolved_bitmaps.len(), 1);
        assert_eq!(prepared.resolved_bitmaps[0].width, 32);
        let pix = render_frame_with_background(&host, 0, 1.0, None).unwrap();
        let rgba = pix.to_rgba8();
        let at = (8 * 32 + 8) * 4;
        assert_eq!(&rgba[at..at+4], &[255, 0, 0, 255]);
    }
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn linked_scene_source_pixels_survive_unrelated_host_transform() {
        let mut source = Document::default();
        source.stage.width = 16;
        source.stage.height = 16;
        let clip = SymbolId(88);
        let instance = Element { id: ElementId(89), name: "instance".into(),
            transform: Affine::IDENTITY, color: ColorEffect::default(),
            kind: ElementKind::Symbol { symbol: clip, loop_mode: LoopMode::Loop,
                first_frame: 0, playback: MovieClipTiming::default(), blend: BlendMode::Normal,
                filters: Vec::new(), events: Vec::new(), pivot: None } };
        let source_layer = Arc::make_mut(&mut Arc::make_mut(&mut source.scenes[0]).timeline.layers[0]);
        source_layer.keyframe_mut(0).unwrap().elements.push(Arc::new(Element {
            id: ElementId(45), name: "source fill".into(), transform: Affine::IDENTITY,
            color: ColorEffect::default(), kind: ElementKind::Shape(Shape::filled(
                Path::rect(0.0, 0.0, 16.0, 16.0), Paint::Solid(Rgba::new(0.0, 1.0, 0.0, 1.0)))) }));
        let mut host = Document::default();
        Arc::make_mut(&mut Arc::make_mut(&mut host.scenes[0]).timeline.layers[0])
            .keyframe_mut(0).unwrap().elements.push(Arc::new(instance));
        host.resolved_symbols.push(Arc::new(Symbol { description: String::new(), id: clip, name: "linked".into(),
            kind: SymbolKind::MovieClip, linkage: None, scale_grid: None, scale_grid_kept: None,
            timeline: source.timeline(0).clone(), usd: None }));
        host.resolved_scene_sources.push(ResolvedSceneSource {
            symbol: clip, document: Arc::new(source), scene: 0, usd_symbols: Vec::new() });
        let first = prepare_linked_scene_movieclips(&host, 0).unwrap().unwrap();
        let before = &first.resolved_bitmaps[0];
        let key = &mut Arc::make_mut(&mut Arc::make_mut(&mut host.scenes[0]).timeline.layers[0]).keyframes[0];
        let previous = (**key.elements.first().unwrap()).clone();
        Arc::make_mut(key).elements[0] = Arc::new(Element {
            transform: Affine::translate(4.0, 6.0), ..previous });
        let moved = prepare_linked_scene_movieclips(&host, 0).unwrap().unwrap();
        assert!(Arc::ptr_eq(&before.png, &moved.resolved_bitmaps[0].png),
            "changing the instance affine must reuse the source frame PNG and FX");
    }

    #[test]
    fn flat_parallel_layer_blend_preserves_ordered_raster_pixels() {
        let mut doc = Document::default();
        doc.stage.width = 32;
        doc.stage.height = 32;
        Arc::make_mut(&mut Arc::make_mut(&mut doc.scenes[0]).timeline.layers[0])
            .keyframe_mut(0).unwrap().elements.push(Arc::new(Element {
                id: ElementId(66), name: "background".into(), transform: Affine::IDENTITY,
                color: ColorEffect::default(), kind: ElementKind::Shape(Shape::filled(
                    Path::rect(3.0, 3.0, 22.0, 22.0), Paint::Solid(Rgba::new(0.0, 0.8, 0.0, 0.8)))) }));
        let mut upper = anicraft_doc::Layer::new(LayerId(99), "top");
        upper.keyframe_mut(0).unwrap().elements.push(Arc::new(Element {
            id: ElementId(67), name: "foreground".into(), transform: Affine::IDENTITY,
            color: ColorEffect::default(), kind: ElementKind::Shape(Shape::filled(
                Path::rect(9.0, 9.0, 18.0, 17.0), Paint::Solid(Rgba::new(0.8, 0.0, 0.0, 0.5)))) }));
        Arc::make_mut(&mut doc.scenes[0]).timeline.layers.insert(0, Arc::new(upper));
        let list = anicraft_doc::evaluate_scene(&doc, 0, 0);
        let view = View::stage(&doc, 1.0);
        let expected = render(&list, &view).unwrap().0;
        let layered = render_prepared_stage_with_layer_fx(&doc, 0, &list, &view).unwrap().0;
        assert_eq!(layered.to_rgba8(), expected.to_rgba8(),
            "parallel surface preparation must preserve deterministic paint order and alpha");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn empty_layer_still_evaluates_its_composecraft_generator() {
        let mut doc = Document::default();
        doc.stage.width = 8;
        doc.stage.height = 4;
        let id = doc.timeline(0).layers[0].id;
        let script = composecraft_runtime::template(8, 4).unwrap();
        let fx = LayerFx {
            instance_id: 44, package: anicraft_doc::COMPOSECRAFT_FX_PACKAGE.into(), enabled: true,
            parameters: std::collections::BTreeMap::from([("script".to_owned(), script)]),
        };
        let display = anicraft_doc::evaluate_scene(&doc, 0, 0);
        let view = View { transform: Affine::IDENTITY, width: 8, height: 4, background: None };
        let result = render_independent_layer(&doc, id, &display, &view, &[fx], FxClock::new(0, 0.0)).unwrap();
        assert!(result.is_some(), "a generator on an empty layer must still be evaluated");
        assert!(result.unwrap().0.data.iter().all(|rgba| rgba[3] == 0.0));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn identical_layer_pixels_are_reused_across_other_layer_changes() {
        let mut doc = Document::default();
        doc.stage.width = 16;
        doc.stage.height = 16;
        let id = doc.timeline(0).layers[0].id;
        Arc::make_mut(&mut Arc::make_mut(&mut doc.scenes[0]).timeline.layers[0])
            .keyframe_mut(0).unwrap().elements.push(Arc::new(Element {
                id: ElementId(40), name: "static".into(), transform: Affine::IDENTITY,
                color: ColorEffect::default(), kind: ElementKind::Shape(Shape::filled(
                    Path::rect(0.0, 0.0, 10.0, 10.0), Paint::Solid(Rgba::new(1.0, 0.0, 0.0, 1.0)))) }));
        let view = View { transform: Affine::IDENTITY, width: 16, height: 16, background: None };
        let list = anicraft_doc::evaluate_scene(&doc, 0, 0);
        let first = render_independent_layer(&doc, id, &list, &view, &[], FxClock::new(0, 0.0)).unwrap().unwrap().0;
        // A new unrelated element on a different layer is not part of the
        // original layer's evaluated display list or its dependencies.
        let mut other = anicraft_doc::Layer::new(anicraft_doc::LayerId(99), "changed layer");
        other.keyframe_mut(0).unwrap().elements.push(Arc::new(Element {
            id: ElementId(98), name: "other".into(), transform: Affine::IDENTITY,
            color: ColorEffect::default(), kind: ElementKind::Shape(Shape::filled(
                Path::rect(12.0, 12.0, 3.0, 3.0), Paint::Solid(Rgba::new(0.0, 0.0, 1.0, 1.0)))) }));
        Arc::make_mut(&mut doc.scenes[0]).timeline.layers.push(Arc::new(other));
        let updated_list = anicraft_doc::evaluate_scene(&doc, 0, 0);
        let second = render_independent_layer(&doc, id, &updated_list, &view, &[], FxClock::new(0, 0.0)).unwrap().unwrap().0;
        assert!(Arc::ptr_eq(&first, &second), "untouched isolated layer pixels must stay cached");
    }

}
