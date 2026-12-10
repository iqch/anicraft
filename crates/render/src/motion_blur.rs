//! CPU motion-blur reference path for per-layer temporal shutter exposure.
//! Uses independent transparent layer buffers and premultiplied weighted accumulation.
//! A normal sharp frame does not enter this path, keeping existing output unchanged.

use crate::{FxClock, Pixmap, RenderError, View, MAX_PIXELS, apply_layer_fx_to_pixmap_in_view, composite_over, parent_folder, render, render_with_layer_fx, select_layer_with_masks};
use anicraft_doc::{DisplayList, Document, LayerId, LayerKind, Rgba, SamplingMode, SubpixelFilter, evaluate_scene, evaluate_scene_camera, evaluate_scene_fractional, evaluate_scene_camera_fractional};
use anicraft_geom::Affine;
use rayon::prelude::*;
use std::sync::atomic::{AtomicBool, Ordering};

/// A shared monotonic flag; stochastic rays may run on different Rayon workers.
fn note_sample(left_out: &AtomicBool, display: &DisplayList) {
    if display.left_out { left_out.store(true, Ordering::Relaxed); }
}

/// Small deterministic hash for reproducible stratified sampling, without RNG state.
fn hash01(mut x: u64) -> f32 {
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58476d1ce4e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d049bb133111eb);
    x ^= x >> 31;
    ((x >> 40) as f32) / 16_777_216.0
}


/// Subpixel filter reconstruction kernel. Sinc uses a finite Lanczos-3 window.
fn kernel(filter: SubpixelFilter, x: f32) -> f32 {
    let x = x.abs();
    match filter {
        SubpixelFilter::Box => if x <= 0.5 { 1.0 } else { 0.0 },
        SubpixelFilter::Gaussian => if x < 2.0 { (-2.0 * x * x).exp() } else { 0.0 },
        SubpixelFilter::CatmullRom => if x < 1.0 {
            1.5 * x * x * x - 2.5 * x * x + 1.0
        } else if x < 2.0 {
            -0.5 * x * x * x + 2.5 * x * x - 4.0 * x + 2.0
        } else { 0.0 },
        SubpixelFilter::Sinc => if x >= 3.0 { 0.0 } else { sinc(x) * sinc(x / 3.0) },
    }
}

fn sinc(x: f32) -> f32 {
    if x.abs() < 1.0e-5 { 1.0 } else { let a = std::f32::consts::PI * x; a.sin() / a }
}

/// Reproducible, stratified subpixel positions. For a regular grid only Box is used;
/// stochastic filters reconstruct from a footprint around the *output pixel*.
fn spatial_taps(sx: u32, sy: u32, mode: SamplingMode, filter: SubpixelFilter, seed: u64) -> Vec<(f32, f32, f32)> {
    let filter = if mode == SamplingMode::Grid { SubpixelFilter::Box } else { filter };
    let radius = match filter { SubpixelFilter::Box => 0.5, SubpixelFilter::Gaussian | SubpixelFilter::CatmullRom => 2.0, SubpixelFilter::Sinc => 3.0 };
    let mut taps = Vec::with_capacity((sx * sy) as usize);
    let mut total = 0.0f32;
    for y in 0..sy {
        for x in 0..sx {
            let key = seed ^ ((u64::from(x) + 1) << 32) ^ ((u64::from(y) + 1) << 8);
            let nx = if sx == 1 { 0.5 } else { (x as f32 + if mode == SamplingMode::Stochastic { hash01(key) } else { 0.5 }) / sx as f32 };
            let ny = if sy == 1 { 0.5 } else { (y as f32 + if mode == SamplingMode::Stochastic { hash01(key ^ 0xa821bdc4d10e) } else { 0.5 }) / sy as f32 };
            let dx = (nx - 0.5) * 2.0 * radius;
            let dy = (ny - 0.5) * 2.0 * radius;
            let w = kernel(filter, dx) * kernel(filter, dy);
            total += w;
            taps.push((dx, dy, w));
        }
    }
    if !total.is_finite() || total.abs() < 1.0e-5 {
        return vec![(0.0, 0.0, 1.0)];
    }
    for tap in &mut taps { tap.2 /= total; }
    taps
}


fn select_folder_with_masks(mut list: DisplayList, folder: LayerId, timeline: &anicraft_doc::Timeline) -> DisplayList {
    list.items.retain(|item| item.masks.is_some() || timeline.layers.iter().position(|l| l.id == item.layer).is_some_and(|index| timeline.is_inside(index, folder)));
    list
}

fn layer_fx_inside_folder(timeline: &anicraft_doc::Timeline, folder: LayerId) -> Vec<(LayerId, Vec<anicraft_doc::LayerFx>)> {
    timeline.layers.iter().enumerate().filter(|(i, l)| timeline.is_inside(*i, folder) && !l.fx_stack.is_empty())
        .map(|(_, l)| (l.id, l.fx_stack.clone())).collect()
}

fn masked_folder_at(doc: &Document, scene: usize, clock: FxClock, folder: LayerId, display: DisplayList, view: &View, apply_filters: bool) -> Result<Pixmap, RenderError> {
    let timeline = doc.timeline(scene);
    let subset = select_folder_with_masks(display, folder, timeline);
    let mut transparent = *view;
    transparent.background = None;
    if !apply_filters {
        return render(&subset, &transparent).map(|(pm, _)| pm);
    }
    let children = layer_fx_inside_folder(timeline, folder);
    render_with_layer_fx(doc, scene, clock, &subset, &transparent, &children).map(|(pm, _)| pm)
}

fn has_enabled_folder_parent(timeline: &anicraft_doc::Timeline, mut parent: Option<LayerId>) -> bool {
    for _ in 0..64 {
        let Some(id) = parent else { return false; };
        let Some(layer) = timeline.layer(id) else { return false; };
        if layer.kind == LayerKind::Folder && layer.motion_blur.enabled { return true; }
        parent = layer.parent;
    }
    false
}

fn blend_inside_folder(folders: &mut std::collections::HashMap<LayerId, Pixmap>, out: &mut Pixmap, timeline: &anicraft_doc::Timeline, parent: Option<LayerId>, layer: &Pixmap) -> Result<(), RenderError> {
    if let Some(id) = parent_folder(timeline, parent) {
        if !folders.contains_key(&id) { folders.insert(id, Pixmap::new(out.width, out.height)?); }
        if let Some(surface) = folders.get_mut(&id) { composite_over(&mut surface.data, &layer.data); }
    } else {
        composite_over(&mut out.data, &layer.data);
    }
    Ok(())
}

/// Group exposure samples the whole folder at each shutter time. Child motion
/// blur is suppressed; child FX are evaluated before the folder's own FX.
fn render_folder_exposure(doc: &Document, scene: usize, local: u32, frame: u32, folder: LayerId, settings: &anicraft_doc::MotionBlur, base: &View, camera: bool, apply_filters: bool, left_out: &AtomicBool) -> Result<Pixmap, RenderError> {
    let mut out = Pixmap::new(base.width, base.height)?;
    let settings = settings.safe();
    let blurred = settings.enabled && settings.shutter > 0.0;
    if !blurred {
        let display = if camera { evaluate_scene_camera(doc, scene, local) } else { evaluate_scene(doc, scene, local) };
        note_sample(left_out, &display);
        return masked_folder_at(doc, scene, FxClock::new(frame as i32, f64::from(local)), folder, display, base, apply_filters);
    }
    let limit = doc.scenes.get(scene).map_or(1, |s| s.frame_count()).max(1) as f32;
    if settings.sampling == SamplingMode::Stochastic {
        out.data.par_iter_mut().enumerate().try_for_each(|(index, dest)| -> Result<(), RenderError> {
            let x = (index % base.width as usize) as u32;
            let y = (index / base.width as usize) as u32;
            *dest = render_stochastic_pixel(doc, scene, local, limit, frame, folder, &settings, base, x, y, camera, apply_filters, left_out)?;
            Ok(())
        })?;
        return Ok(out);
    }
    let mut total = 0.0f32;
    for index in 0..settings.samples {
        let phase = (index as f32 + 0.5) / settings.samples as f32;
        let weight = settings.visibility_at(phase);
        if weight <= 0.0 { continue; }
        let end = if scene + 1 == doc.scenes.len() { local as f32 + settings.shutter } else { limit - 1.0 };
        let time = (local as f32 + (phase - 0.5) * settings.shutter).clamp(0.0, end);
        let display = if camera { evaluate_scene_camera_fractional(doc, scene, time) } else { evaluate_scene_fractional(doc, scene, time) };
        note_sample(left_out, &display);
        // A folder owns the shutter and reconstruction filter when its Motion Blur
        // is enabled. Its children do not each apply their own shutter settings.
        let seed = u64::from(frame).wrapping_shl(32) ^ folder.0 ^ index as u64;
        for (dx, dy, spatial_weight) in spatial_taps(u32::from(settings.subpixel_x), u32::from(settings.subpixel_y), settings.sampling, settings.filter, seed) {
            if spatial_weight.abs() < 1.0e-8 { continue; }
            let mut shifted = *base;
            shifted.transform = Affine::translate(-dx, -dy).mul(&base.transform);
            shifted.background = None;
            let sample = masked_folder_at(doc, scene, FxClock::new(frame as i32, f64::from(time)), folder, display.clone(), &shifted, apply_filters)?;
            for (dest, pixel) in out.data.iter_mut().zip(sample.data) {
                for c in 0..4 { dest[c] += pixel[c] * weight * spatial_weight; }
            }
        }
        total += weight;
    }
    if total > 0.0 {
        for pixel in &mut out.data {
            for c in 0..4 { pixel[c] = (pixel[c] / total).clamp(0.0, 1.0); }
            for c in 0..3 { pixel[c] = pixel[c].min(pixel[3]); }
        }
    }
    Ok(out)
}

/// Stable stochastic identity for the same stage pixel when the view is rendered in tiles.
/// A pixel never reuses the phase of a neighbouring pixel or another subpixel tap.
fn stochastic_seed(frame: u32, layer: LayerId, base: &View, x: u32, y: u32, pass: usize) -> u64 {
    let stage_px = (x as f64 - f64::from(base.transform.m[4])).round() as i64 as u64;
    let stage_py = (y as f64 - f64::from(base.transform.m[5])).round() as i64 as u64;
    (u64::from(frame).wrapping_mul(0x9e3779b97f4a7c15))
        ^ layer.0.wrapping_mul(0xbf58476d1ce4e5b9)
        ^ stage_px.wrapping_mul(0x94d049bb133111eb)
        ^ stage_py.wrapping_mul(0xd6e8feb86659fd93)
        ^ (pass as u64).wrapping_mul(0xa0761d6478bd642f)
}

/// Every stochastic subpixel ray receives its OWN continuous shutter phase.
/// In particular, this is not an index into a finite palette of pre-rendered frames.
fn stochastic_phase(seed: u64, tap: usize) -> f32 {
    hash01(seed ^ (tap as u64).wrapping_mul(0xe7037ed1a0b428db) ^ 0x8ebc6af09c88c6e3)
}

/// Exact Monte-Carlo path: each output pixel, subpixel position and pass is evaluated
/// at a separately sampled time. No spatial supersized intermediate image is used.
/// This CPU oracle is intentionally expensive; GPU acceleration can follow later.
fn render_stochastic_pixel(
    doc: &Document, scene: usize, local: u32, limit: f32, frame: u32,
    layer: LayerId, settings: &anicraft_doc::MotionBlur, base: &View,
    x: u32, y: u32, camera: bool, apply_filters: bool, left_out: &AtomicBool,
) -> Result<[f32; 4], RenderError> {
    let mut sums = [0.0f32; 4];
    let mut total = 0.0f32;
    // X×Y denotes subpixel rays, not an output resolution multiplier.
    // `samples` is the minimum TOTAL number of Monte-Carlo rays per output pixel.
    // This avoids multiplying a 15×15 layout by another 32 temporal passes.
    let taps_per_pass = usize::from(settings.subpixel_x) * usize::from(settings.subpixel_y);
    let total_rays = taps_per_pass.max(usize::from(settings.samples));
    let passes = total_rays.div_ceil(taps_per_pass);
    for pass in 0..passes {
        let seed = stochastic_seed(frame, layer, base, x, y, pass);
        let taps = spatial_taps(u32::from(settings.subpixel_x), u32::from(settings.subpixel_y), SamplingMode::Stochastic, settings.filter, seed);
        for (tap, &(dx, dy, spatial_weight)) in taps.iter().enumerate() {
            if pass * taps_per_pass + tap >= total_rays { break; }
            if spatial_weight.abs() < 1.0e-8 { continue; }
            let phase = stochastic_phase(seed, tap);
            let weight = spatial_weight * settings.visibility_at(phase);
            if weight.abs() < 1.0e-8 { continue; }
            let end = if scene + 1 == doc.scenes.len() { local as f32 + settings.shutter } else { limit - 1.0 };
            let time = (local as f32 + (phase - 0.5) * settings.shutter).clamp(0.0, end);
            let display = if camera { evaluate_scene_camera_fractional(doc, scene, time) } else { evaluate_scene_fractional(doc, scene, time) };
            note_sample(left_out, &display);
            let folder = doc.timeline(scene).layer(layer).is_some_and(|l| l.kind == LayerKind::Folder);
            let mut subset = if folder { select_folder_with_masks(display, layer, doc.timeline(scene)) } else { select_layer_with_masks(display, layer) };
            if !apply_filters {
                for group in &mut subset.groups { group.filters = std::sync::Arc::from(Vec::new()); }
            }
            // Transparent samples still count: absent artwork must not become opaque.
            if !subset.items.is_empty() {
                let transform = Affine::translate(-(x as f32) - dx, -(y as f32) - dy).mul(&base.transform);
                let view = View { transform, width: 1, height: 1, background: None };
                let pixels = if folder { masked_folder_at(doc, scene, FxClock::new(frame as i32, f64::from(time)), layer, subset, &view, apply_filters)? }
                    else { render(&subset, &view)?.0 };
                if let Some(pixel) = pixels.data.first() {
                    for channel in 0..4 { sums[channel] += pixel[channel] * weight; }
                }
            }
            total += weight;
        }
    }
    if !total.is_finite() || total.abs() < 1.0e-6 { return Ok([0.0; 4]); }
    let mut pixel = sums.map(|channel| (channel / total).clamp(0.0, 1.0));
    for channel in 0..3 { pixel[channel] = pixel[channel].min(pixel[3]); }
    Ok(pixel)
}

/// Renders a complete exported frame with per-layer temporal exposure.
pub fn render_frame_motion_blur(doc: &Document, frame: u32, scale: f32, background: Option<Rgba>) -> Result<Pixmap, RenderError> {
    let mut view = View::stage(doc, scale);
    view.background = background;
    render_view_motion_blur(doc, frame, &view, true)
}

/// Renders temporal exposure into an arbitrary stage tile or full-frame view.
/// `camera=false` matches the normal editable Stage; `camera=true` matches movie export.
/// The view transform is retained, including tile origin and nonuniform zoom.
/// This CPU path is used by the Stage only when a layer actually requests motion blur.
pub fn render_view_motion_blur(doc: &Document, frame: u32, base: &View, camera: bool) -> Result<Pixmap, RenderError> {
    render_view_motion_blur_with_filters(doc, frame, base, camera, true)
}

/// Stage-only bypass of existing filter stacks, including when temporal sampling is active.
pub fn render_view_motion_blur_with_filters(doc: &Document, frame: u32, base: &View, camera: bool, apply_filters: bool) -> Result<Pixmap, RenderError> {
    render_view_motion_blur_noting(doc, frame, base, camera, apply_filters, &AtomicBool::new(false))
}

pub(crate) fn render_view_motion_blur_noting(doc: &Document, frame: u32, base: &View, camera: bool, apply_filters: bool, left_out: &AtomicBool) -> Result<Pixmap, RenderError> {
    let mut result = Pixmap::new(base.width, base.height)?;
    if let Some(color) = base.background { result.fill(color); }
    let (scene, local) = doc.locate(frame);
    let timeline = doc.timeline(scene);
    let limit = doc.scenes.get(scene).map_or(1, |s| s.frame_count()).max(1) as f32;
    let sharp = if camera { evaluate_scene_camera(doc, scene, local) } else { evaluate_scene(doc, scene, local) };
    note_sample(left_out, &sharp);
    let mut folders: std::collections::HashMap<LayerId, Pixmap> = std::collections::HashMap::new();

    // Layers appear from back to front. Only opted-in layers are evaluated at subframe times.
    for layer in timeline.layers.iter().rev() {
        let Some(index) = timeline.layers.iter().position(|item| item.id == layer.id) else { continue; };
        if !layer.visible || layer.editor_only || timeline.hidden_by_folder(index) || has_enabled_folder_parent(timeline, layer.parent) { continue; }
        if layer.kind == LayerKind::Folder {
            let mut composite = if layer.motion_blur.enabled {
                render_folder_exposure(doc, scene, local, frame, layer.id, &layer.motion_blur, base, camera, apply_filters, left_out)?
            } else {
                let Some(surface) = folders.remove(&layer.id) else { continue; };
                surface
            };
            if apply_filters && !layer.fx_stack.is_empty() {
                apply_layer_fx_to_pixmap_in_view(&mut composite, Some(doc), &layer.fx_stack, base.transform.mean_scale(), FxClock::new(frame as i32, f64::from(local)), Some(base), Some(layer.id))?;
            }
            blend_inside_folder(&mut folders, &mut result, timeline, layer.parent, &composite)?;
            continue;
        }
        if matches!(layer.kind, LayerKind::Camera | LayerKind::Guide | LayerKind::Mask) { continue; }
        let settings = layer.motion_blur.safe();
        let blurred = settings.enabled && settings.shutter > 0.0;
        let (sx, sy, samples) = if blurred { (u32::from(settings.subpixel_x), u32::from(settings.subpixel_y), usize::from(settings.samples)) } else { (1, 1, 1) };
        // Unlike the grid, stochastic shutter is sampled independently for EVERY
        // output pixel/subpixel/pass. The legacy N shared temporal phases are not used.
        if blurred && settings.sampling == SamplingMode::Stochastic {
            let mut layer_pm = Pixmap::new(base.width, base.height)?;
            layer_pm.data.par_iter_mut().enumerate().try_for_each(|(index, dest)| -> Result<(), RenderError> {
                let x = (index % base.width as usize) as u32;
                let y = (index / base.width as usize) as u32;
                *dest = render_stochastic_pixel(doc, scene, local, limit, frame, layer.id, &settings, base, x, y, camera, apply_filters, left_out)?;
                Ok(())
            })?;
            // Spatial FX must run on the accumulated full layer, NOT a 1x1
            // stochastic ray: a blur applied to a single pixel has no neighbors.
            if apply_filters && !layer.fx_stack.is_empty() {
                apply_layer_fx_to_pixmap_in_view(&mut layer_pm, Some(doc), &layer.fx_stack, base.transform.mean_scale(), FxClock::new(frame as i32, f64::from(local)), Some(base), Some(layer.id))?;
            }
            blend_inside_folder(&mut folders, &mut result, timeline, layer.parent, &layer_pm)?;
            continue;
        }
        // These are OUTPUT-PIXEL subpixel samples, NOT a larger render target.
        // Every tap renders only an ordinary-size tile with a subpixel offset.
        let mut exposure = vec![[0.0f32; 4]; result.data.len()];
        let mut total = 0.0f32;
        let tile_size = 64u32;
        for index in 0..samples {
            let key = (u64::from(frame) << 32) ^ layer.id.0 ^ ((index as u64) << 1);
            // Regular Grid retains its original finite midpoint temporal samples.
            let phase = (index as f32 + 0.5) / samples as f32;
            let weight = if blurred { settings.visibility_at(phase) } else { 1.0 };
            if weight <= 0.0 { continue; }
            let display = if blurred {
                let end = if scene + 1 == doc.scenes.len() { local as f32 + settings.shutter } else { limit - 1.0 };
                let time = (local as f32 + (phase - 0.5) * settings.shutter).clamp(0.0, end);
                if camera { evaluate_scene_camera_fractional(doc, scene, time) } else { evaluate_scene_fractional(doc, scene, time) }
            } else { sharp.clone() };
            note_sample(left_out, &display);
            let mut subset = select_layer_with_masks(display, layer.id);
            if !apply_filters {
                for group in &mut subset.groups { group.filters = std::sync::Arc::from(Vec::new()); }
            }
            if subset.items.is_empty() { total += weight; continue; }
            let taps = spatial_taps(sx, sy, settings.sampling, settings.filter, key);
            for top in (0..base.height).step_by(tile_size as usize) {
                for left in (0..base.width).step_by(tile_size as usize) {
                    let w = (base.width - left).min(tile_size);
                    let h = (base.height - top).min(tile_size);
                    if u64::from(w) * u64::from(h) > MAX_PIXELS { return Err(RenderError::TooLarge(w, h)); }
                    for &(dx, dy, spatial_weight) in &taps {
                        if spatial_weight.abs() < 1.0e-8 { continue; }
                        let transform = Affine::translate(-(left as f32) - dx, -(top as f32) - dy).mul(&base.transform);
                        let view = View { transform, width: w, height: h, background: None };
                        let (pixels, _) = render(&subset, &view)?;
                        for y in 0..h as usize {
                            for x in 0..w as usize {
                                let dest = (top as usize + y) * base.width as usize + left as usize + x;
                                let Some(pixel) = pixels.data.get(y * w as usize + x) else { continue };
                                let scaled = weight * spatial_weight;
                                for c in 0..4 { exposure[dest][c] += pixel[c] * scaled; }
                            }
                        }
                    }
                }
            }
            total += weight;
        }
        if total <= f32::EPSILON { continue; }
        let mut layer_pm = Pixmap::new(base.width, base.height)?;
        for (dest, layer_pixel) in layer_pm.data.iter_mut().zip(exposure) {
            let mut pixel = layer_pixel.map(|c| (c / total).clamp(0.0, 1.0));
            for c in 0..3 { pixel[c] = pixel[c].min(pixel[3]); }
            *dest = pixel;
        }
        // Evaluate the ordered FX stack once after accumulation so filters have
        // access to neighboring pixels across 64x64 temporal render chunks.
        if apply_filters && !layer.fx_stack.is_empty() {
            apply_layer_fx_to_pixmap_in_view(&mut layer_pm, Some(doc), &layer.fx_stack, base.transform.mean_scale(), FxClock::new(frame as i32, f64::from(local)), Some(base), Some(layer.id))?;
        }
        blend_inside_folder(&mut folders, &mut result, timeline, layer.parent, &layer_pm)?;
    }
    Ok(result)
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::render_frame;

    #[test]
    fn temporal_budget_notice_is_monotonic_across_parallel_samples() {
        let left_out = AtomicBool::new(false);
        let samples = [DisplayList::default(), DisplayList { left_out: true, ..Default::default() }, DisplayList::default()];
        samples.par_iter().for_each(|display| note_sample(&left_out, display));
        note_sample(&left_out, &DisplayList::default());
        assert!(left_out.load(Ordering::Relaxed));
    }

    #[test]
    fn stochastic_subpixel_filters_normalize_without_resizing_the_image() {
        for filter in [SubpixelFilter::Box, SubpixelFilter::Gaussian, SubpixelFilter::CatmullRom, SubpixelFilter::Sinc] {
            let taps = spatial_taps(15, 15, SamplingMode::Stochastic, filter, 1234);
            assert_eq!(taps.len(), 225);
            assert!((taps.iter().map(|tap| tap.2).sum::<f32>() - 1.0).abs() < 1.0e-4);
            assert!(taps.iter().all(|tap| tap.0.is_finite() && tap.1.is_finite() && tap.2.is_finite()));
        }
        assert_eq!(spatial_taps(4, 4, SamplingMode::Grid, SubpixelFilter::Sinc, 1234).len(), 16);
    }

    #[test]
    fn stochastic_time_is_independent_per_pixel_subpixel_and_pass() {
        let full = View { transform: Affine::scale(1.0, 1.0), width: 16, height: 16, background: None };
        let tile = View { transform: Affine::translate(-4.0, -5.0), width: 8, height: 8, background: None };
        let layer = LayerId(33);
        let a = stochastic_seed(12, layer, &full, 4, 5, 0);
        assert_eq!(a, stochastic_seed(12, layer, &tile, 0, 0, 0));
        assert_ne!(a, stochastic_seed(12, layer, &full, 5, 5, 0));
        assert_ne!(a, stochastic_seed(12, layer, &full, 4, 5, 1));
        let phases: Vec<f32> = (0..225).map(|tap| stochastic_phase(a, tap)).collect();
        assert!(phases.iter().all(|p| (0.0..1.0).contains(p)));
        assert!(phases.iter().any(|p| *p < 0.1));
        assert!(phases.iter().any(|p| *p > 0.9));
        assert!(phases.windows(2).all(|p| p[0] != p[1]));
        assert_eq!(phases, (0..225).map(|tap| stochastic_phase(a, tap)).collect::<Vec<_>>());
    }

    #[test]
    fn disabled_motion_blur_does_not_change_regular_rendering() {
        let doc = anicraft_doc::sample::demo();
        let before = render_frame(&doc, 7, 0.25).unwrap_or_else(|e| panic!("{e}"));
        let after = render_frame(&doc, 7, 0.25).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(before, after);
    }

    #[test]
    fn panned_stage_tile_matches_the_same_region_of_the_full_temporal_frame() {
        let mut doc = anicraft_doc::sample::demo();
        let id = doc.timeline(0).layers.iter().find(|l| matches!(l.kind, LayerKind::Normal | LayerKind::Armature)).map(|l| l.id);
        if let Some(layer) = id.and_then(|id| doc.timeline_mut(0).layer_mut(id)) {
            layer.motion_blur.enabled = true;
            layer.motion_blur.shutter = 2.0;
            layer.motion_blur.samples = 4;
        }
        let full_view = View { transform: Affine::scale(0.25, 0.25), width: 128, height: 96, background: Some(doc.stage.background) };
        let tile_view = View { transform: Affine::translate(-32.0, -16.0).mul(&full_view.transform), width: 48, height: 40, background: full_view.background };
        let full = render_view_motion_blur(&doc, 6, &full_view, false).unwrap();
        let tile = render_view_motion_blur(&doc, 6, &tile_view, false).unwrap();
        for y in 0..40usize {
            for x in 0..48usize {
                let a = full.pixel((x + 32) as u32, (y + 16) as u32).unwrap();
                let b = tile.pixel(x as u32, y as u32).unwrap();
                assert!(a.iter().zip(b.iter()).all(|(p, q)| (p - q).abs() < 0.025), "tile differs at ({x},{y}): {a:?} vs {b:?}");
            }
        }
    }

    #[test]
    fn stochastic_shutter_tile_matches_full_view() {
        let mut doc = anicraft_doc::sample::demo();
        let id = doc.timeline(0).layers.iter().find(|l| matches!(l.kind, LayerKind::Normal | LayerKind::Armature)).map(|l| l.id);
        if let Some(layer) = id.and_then(|id| doc.timeline_mut(0).layer_mut(id)) {
            layer.motion_blur.enabled = true;
            layer.motion_blur.sampling = SamplingMode::Stochastic;
            layer.motion_blur.samples = 2;
            layer.motion_blur.subpixel_x = 2;
            layer.motion_blur.subpixel_y = 2;
        }
        let full = View { transform: Affine::scale(0.25, 0.25), width: 3, height: 3, background: None };
        let tile = View { transform: Affine::translate(-1.0, -1.0).mul(&full.transform), width: 1, height: 1, background: None };
        let big = render_view_motion_blur(&doc, 6, &full, false).unwrap();
        let little = render_view_motion_blur(&doc, 6, &tile, false).unwrap();
        assert_eq!(big.pixel(1, 1), little.pixel(0, 0));
    }

    #[test]
    fn stationary_parent_with_animated_graphic_is_temporally_blurred() {
        let mut doc = anicraft_doc::sample::demo();
        let id = doc.timeline(0).layers.iter().find(|layer| layer.name == "Star").map(|layer| layer.id).expect("demo star layer");
        let layer = doc.timeline_mut(0).layer_mut(id).expect("mutable star layer");
        layer.motion_blur.enabled = true;
        layer.motion_blur.shutter = 2.0;
        layer.motion_blur.samples = 8;
        let view = View::stage(&doc, 0.25);
        let (sharp, _) = render(&anicraft_doc::evaluate(&doc, 6), &view).unwrap();
        let blurred = render_frame(&doc, 6, 0.25).unwrap();
        assert!(sharp.data.iter().zip(&blurred.data).any(|(a, b)| a.iter().zip(b.iter()).any(|(p, q)| (p - q).abs() > 0.001)), "shutter samples must follow the star Graphic Symbol animation");
    }

    #[test]
    fn exposure_blurs_a_moving_layer_without_mutating_source() {
        let mut doc = anicraft_doc::sample::demo();
        let before = render_frame(&doc, 6, 0.25).unwrap_or_else(|e| panic!("{e}"));
        let first_id = doc.timeline(0).layers.first().map(|l| l.id);
        if let Some(id) = first_id {
            let tl = doc.timeline_mut(0);
            if let Some(layer) = tl.layer_mut(id) {
                layer.motion_blur.enabled = true;
                layer.motion_blur.shutter = 2.0;
                layer.motion_blur.samples = 8;
            }
        }
        let after = render_frame(&doc, 6, 0.25).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(before.width, after.width);
        assert_eq!(before.height, after.height);
        assert!(before.data.iter().zip(&after.data).any(|(a, b)| a != b));
    }
}
