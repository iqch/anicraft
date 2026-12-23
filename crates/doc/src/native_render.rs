//! Native CN.007 rendering shared by Stage, CPU oracle, GPU and frame export.
//!
//! This adapter never persists sampled geometry or pixels. Every request starts from the
//! authored CurveFile, prepares the root and its live Debris dependencies, and composites
//! premultiplied tiles before handing straight-alpha pixels to the AniCraft DisplayList.
//! The source-only entries in CurveFile are *not* independently drawn.
use crate::{native_nurbs::{NativeNurbsObject, NativeRepresentation, NativeBlend, NativeComponent, NativeSampling}, Pixels};
use craft_nurbs::{
    color::{Paint, Color},
    colored::Domain,
    geom::{Affine as NativeAffine, Point, Shape},
    model::Curve,
    nurbs::debris::DebrisFrames,
    prepare::{PreparedCurve, PreparedRegion, PreparedStroke},
    region::{Region, Sources},
    raster::{self, Request},
    CurveFile, DebrisBinding, DebrisDisplay, DebrisPhase, NodeId,
};
use std::{cell::Cell, collections::{BTreeMap, BTreeSet, HashMap, VecDeque}, sync::{Arc, Mutex, OnceLock}};
use rayon::prelude::*;

thread_local! {
    static DISPLAY_SCALE: Cell<f32> = const { Cell::new(1.0) };
}

/// Scoped preview-quality scale, separate from authored CurveFile and export.
/// Restore even during a panic: worker threads also evaluate ordinary 1:1 frames.
pub fn with_native_display_scale<R>(scale: f32, call: impl FnOnce() -> R) -> R {
    struct Restore(f32);
    impl Drop for Restore {
        fn drop(&mut self) { DISPLAY_SCALE.with(|cell| cell.set(self.0)); }
    }
    let scale = if scale.is_finite() { scale.clamp(1.0, 8.0) } else { 1.0 };
    let old = DISPLAY_SCALE.with(|cell| cell.replace(scale));
    let _restore = Restore(old);
    call()
}

pub(crate) fn display_scale() -> f32 { DISPLAY_SCALE.with(Cell::get) }

/// The native renderer caps each independent ROI at 512² including a two-pixel AA halo.
const TILE: u32 = 512;
/// Additional pixels rendered outside every tile, then discarded before DisplayList.
/// Their coverage/colored-strip neighbors remove hard 512-pixel raster seams.
const TILE_HALO: u32 = 3;
/// Match Craft Compositor: Bezier geometry precision is independent of colored
/// centerline sample spacing and max deviation. Passing max_deviation here
/// makes the very same authored NURBS outline change when adjusting quality.
const NATIVE_BEZIER_TOLERANCE: f64 = 0.025;
/// Vello CPU limits each isolated request (including its own 2 px halo) to 4 MP.
const MAX_CRAFT_ROI_PIXELS: u64 = 4 << 20;
/// A single bitmap avoids Stage bilinear seams along independent source tiles.
/// Larger dimensions retain the original bounded-tile fallback.
const MAX_DISPLAY_TEXTURE_EDGE: u64 = 8192;
/// Also enforced at the evaluation boundary for all symbol instances combined.
const MAX_OBJECT_PIXELS: u64 = 16_000_000;
const MAX_COORD: f64 = 1_000_000.0;

/// One straight-alpha tile with pixel coordinates in the native object's local space.
#[derive(Clone)]
pub(crate) struct NativePreview {
    pub x: f32,
    pub y: f32,
    /// Raster pixels per original authored curve-space pixel.
    pub scale: f32,
    pub pixels: Arc<Pixels>,
}

/// Byte-bounded derived pixels shared by Stage and export.
/// Native object placement/opacity are deliberately absent from the key because
/// emit_native applies those in the DisplayList. Moving a selected object no
/// longer rerasterizes a multi-megapixel bitmap on every mouse event.
struct NativeRenderKey {
    file: CurveFile,
    debris_colors: BTreeMap<u64, [f32; 4]>,
    representation: NativeRepresentation,
    components: Vec<NativeComponent>,
    region_style: Option<crate::native_nurbs::NativeRegionStyle>,
    sampling: NativeSampling,
    scale: u32,
    bitmaps: Vec<(u64, Arc<Pixels>)>,
}
impl PartialEq for NativeRenderKey {
    fn eq(&self, other: &Self) -> bool {
        self.debris_colors == other.debris_colors && self.representation == other.representation && self.components == other.components
            && self.region_style == other.region_style && self.sampling == other.sampling && self.scale == other.scale && self.bitmaps.len() == other.bitmaps.len()
            && self.bitmaps.iter().zip(&other.bitmaps).all(|((id, image), (other_id, other_image))| id == other_id && Arc::ptr_eq(image, other_image)) && self.file == other.file
    }
}
// Account for both output buffers and retained input images. Count shared
// sources conservatively per entry. Bound the number of geometry keys too.
const CACHE_BYTES: usize = 64 * 1024 * 1024;
const CACHE_ENTRIES: usize = 64;
struct Entry {
    key: NativeRenderKey,
    previews: Arc<Vec<NativePreview>>,
    bytes: usize,
}
#[derive(Default)]
struct PreviewCache {
    entries: VecDeque<Entry>,
    bytes: usize,
}
fn render_cache() -> &'static Mutex<PreviewCache> {
    static CACHE: OnceLock<Mutex<PreviewCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(PreviewCache::default()))
}
fn cached_render(object: &NativeNurbsObject, file: &CurveFile, style: &Option<crate::native_nurbs::NativeRegionStyle>,
    scale: u32, images: &[(u64, Arc<Pixels>)]) -> Option<Vec<NativePreview>> {
    let mut cache = render_cache().lock().ok()?;
    let index = cache.entries.iter().rposition(|entry| {
        let k = &entry.key;
        k.scale == scale && k.representation == object.representation && k.sampling == object.sampling
            && &k.region_style == style && k.components == object.components && k.debris_colors == object.sampled_debris_colors
            && k.bitmaps.len() == images.len() && k.bitmaps.iter().zip(images).all(|((a, x), (b, y))| a == b && Arc::ptr_eq(x, y))
            && &k.file == file
    })?;
    let entry = cache.entries.remove(index)?;
    let previews = Arc::clone(&entry.previews);
    cache.entries.push_back(entry);
    drop(cache);
    Some(previews.as_ref().clone())
}
fn remember_render(key: NativeRenderKey, previews: &[NativePreview]) {
    use std::sync::atomic::Ordering::Relaxed;
    let bytes = previews.iter().map(|t| t.pixels.rgba.capacity())
        .chain(key.bitmaps.iter().map(|(_, p)| p.rgba.capacity())).fold(0usize, usize::saturating_add);
    if bytes > CACHE_BYTES || previews.is_empty() { return; }
    let entry = Entry { key, previews: Arc::new(previews.to_vec()), bytes };
    let mut retired = Vec::new();
    let Ok(mut cache) = render_cache().lock() else { return; };
    if cache.entries.iter().any(|old| old.key == entry.key) { return; }
    while cache.bytes + bytes > CACHE_BYTES || cache.entries.len() >= CACHE_ENTRIES {
        let Some(old) = cache.entries.pop_front() else { break };
        cache.bytes -= old.bytes;
        retired.push(old);
    }
    cache.bytes += bytes;
    cache.entries.push_back(entry);
    crate::render_perf::BYTES.store(cache.bytes as u64, Relaxed);
    crate::render_perf::ENTRIES.store(cache.entries.len() as u64, Relaxed);
    drop(cache);
    drop(retired);
}

/// Resolve one authored source/debris record, with transient memoization for shared inputs.
/// A dependency may refer to an earlier or later binding: serialization order is irrelevant.
pub(crate) fn resolve_curve(id: NodeId, file: &CurveFile, cache: &mut BTreeMap<NodeId, Curve>, visiting: &mut BTreeSet<NodeId>) -> Result<Curve, String> {
    if let Some(curve) = cache.get(&id) { return Ok(curve.clone()); }
    if let Some(curve) = file.curve(id) { return Ok(curve.clone()); }
    if !visiting.insert(id) { return Err("cyclic native Debris dependency".into()); }
    let result = (|| {
        let binding = file.debris.iter().find(|item| item.id == id).ok_or("missing native Debris source")?;
        let result = materialize_binding(binding, file, cache, visiting)?;
        Ok::<_, String>(result)
    })();
    visiting.remove(&id);
    let result = result?;
    cache.insert(id, result.clone());
    Ok(result)
}

/// Evaluated independent contours for the Stage's lightweight outline preview.
/// Use exactly the same binding/phase evaluator as the full raster renderer.
pub fn native_debris_preview_curves(file: &CurveFile) -> impl Iterator<Item = Curve> + '_ {
    native_debris_preview_records(file).map(|(_,curve)| curve)
}

/// As above, with the authored base ID for selection of generated geometry.
pub fn native_debris_preview_records(file: &CurveFile) -> impl Iterator<Item = (NodeId,Curve)> + '_ {
    let mut cache = BTreeMap::new();
    let mut visiting = BTreeSet::new();
    file.debris.iter().filter(|b| b.display != DebrisDisplay::Mute).filter_map(move |binding| {
        resolve_curve(binding.id, file, &mut cache, &mut visiting).ok().map(|curve| (binding.base,curve))
    })
}

/// Materialize a binding at its authored blend key. Interpolate *controls*, not their
/// flattened contours, so pasted children, rational weights and the source topology remain
/// available. If phase topology differs, flag it as unsupported instead of inventing shape.
fn materialize_binding(binding: &DebrisBinding, file: &CurveFile, cache: &mut BTreeMap<NodeId, Curve>, visiting: &mut BTreeSet<NodeId>) -> Result<Curve, String> {
    let base = file.curve(binding.base).ok_or("Debris base must be an authored native curve")?;
    let phases = &binding.phases;
    let right = phases.partition_point(|phase| phase.key < binding.blend);
    let left = right.saturating_sub(1).min(phases.len() - 1);
    let right = right.min(phases.len() - 1);
    let a = materialize_phase(binding, &phases[left], base, file, cache, visiting)
        .map_err(|error| format!("Debris {} phase {} source {}: {error}", binding.id.0, phases[left].key, phases[left].source.0))?;
    if left == right { return Ok(a); }
    let b = materialize_phase(binding, &phases[right], base, file, cache, visiting)
        .map_err(|error| format!("Debris {} phase {} source {}: {error}", binding.id.0, phases[right].key, phases[right].source.0))?;
    let width = phases[right].key - phases[left].key;
    if width <= 0.0 { return Err("invalid native Debris phase interval".into()); }
    let t = ((binding.blend - phases[left].key) / width).clamp(0.0, 1.0);
    if t >= 1.0 { return Ok(b); }
    if a.path.controls().len() != b.path.controls().len() || a.path.knots() != b.path.knots()
        || a.path.corners() != b.path.corners() || a.path.is_periodic() != b.path.is_periodic() {
        return Err("Debris phase interpolation requires matching native topology".into());
    }
    let mut curve = a;
    let initial_controls = curve.path.controls().to_vec();
    for (i, (ac, bc)) in initial_controls.iter().zip(b.path.controls()).enumerate() {
        let mut control = *ac;
        control.position = Point::new(ac.position.x + (bc.position.x - ac.position.x) * t, ac.position.y + (bc.position.y - ac.position.y) * t);
        // Craft NURBS locks rational weights at explicit corners.
        // Switch the locked weight at the next phase rather than rejecting the blend.
        control.weight = if curve.path.is_corner(i) { ac.weight } else { ac.weight + (bc.weight - ac.weight) * t };
        control.color = std::array::from_fn(|k| ac.color[k] + (bc.color[k] - ac.color[k]) * t);
        let updated = curve.path.set_control(i, control).map_err(|error| error.to_string())?;
        curve.path = updated;
    }
    Ok(curve)
}

/// Read or reconstruct anchors using exactly the renderer's binding-time frame.
pub(crate) fn phase_anchors(phase: &DebrisPhase, base: &Curve, source: &Curve) -> Result<Vec<craft_nurbs::nurbs::debris::DebrisAnchor>, String> {
    let count = source.path.controls().len();
    let source_to_base = base.xf.inverse() * source.xf;
    if !source_to_base.as_coeffs().iter().all(|v| v.is_finite()) {
        return Err("non-invertible Debris source coordinate frame".into());
    }
    let anchors = if phase.anchors.len() == count {
        phase.anchors.clone()
    } else if phase.anchors.is_empty() {
        let frames = DebrisFrames::new(&phase.reference).map_err(|error| error.to_string())?;
        let mut rebuilt = Vec::with_capacity(count);
        for (index, control) in source.path.controls().iter().enumerate() {
            let local = source_to_base * control.position;
            let position = if count > 1 { index as f64 / (count - 1) as f64 } else { 0.0 };
            let around = (position - phase.bind_map[0]) / phase.bind_map[1];
            rebuilt.push(frames.project(local, around, phase.bind_scale, phase.bind_offset).map_err(|error| error.to_string())?);
        }
        rebuilt
    } else {
        return Err(format!("saved Debris anchors have {} entries, but source has {} controls; rebind explicitly", phase.anchors.len(), count));
    };
    Ok(anchors)
}

/// A phase's saved anchors are binding-time controls in the source's original topology.
/// A host can save them empty for deferred binding; reconstruct those anchors transiently
/// from the *saved reference path* and source controls, not the current base path.
fn materialize_phase(binding: &DebrisBinding, phase: &DebrisPhase, base: &Curve, file: &CurveFile, cache: &mut BTreeMap<NodeId, Curve>, visiting: &mut BTreeSet<NodeId>) -> Result<Curve, String> {
    let mut source = resolve_curve(phase.source, file, cache, visiting)?;
    let anchors = phase_anchors(phase, base, &source)?;
    let frames = DebrisFrames::new(&base.path).map_err(|error| error.to_string())?;
    for (i, anchor) in anchors.iter().enumerate() {
        let p = frames.materialize(*anchor, binding.map, binding.scale, binding.offset).map_err(|error| error.to_string())?;
        let mut control = *source.path.controls().get(i).ok_or("missing Debris source control")?;
        control.position = p;
        source.path = source.path.set_control(i, control).map_err(|error| error.to_string())?;
    }
    // All newly materialized positions use the base curve's local coordinates.
    source.xf = base.xf;
    // The authored source may intentionally be hidden (hideSource in VectorCraft).
    // Only the evaluated Debris instance is visible. Never mutate the CurveFile
    // or reveal source-only CurveRecords as independent artwork.
    source.visible = true;
    // The user's custom image/gradient fill belongs to an authored NURBS curve,
    // not to its generated Debris instances. Evaluate their geometry and own
    // display style independently, without replacing the source CurveRecord.
    // Flatten only unsupported custom fills on the *temporary* Debris copy.
    if !matches!(&source.appearance.fill, Paint::None | Paint::Solid { .. }) {
        let color = if let Paint::Gradient(gradient) = &source.appearance.fill {
            gradient.gradient.stops.first().map(|stop| stop.color.clone()).unwrap_or(Color::WHITE)
        } else { Color::WHITE };
        source.appearance.fill = Paint::solid(color);
    }
    if binding.display == DebrisDisplay::Outline {
        // An Outline must also be visible for a fill-only authored source.
        // Treat it as independent display geometry; do not alter Normal or Mute.
        source.appearance.fill = Paint::None;
        source.appearance.stroke = craft_nurbs::model::StrokeStyle::new(Paint::solid(Color::BLACK), 1.0);
        source.colored = None;
    }
    Ok(source)
}

fn prepared_bounds(prepared: &PreparedCurve) -> Option<craft_nurbs::geom::Rect> {
    if !prepared.visible || prepared.opacity == 0.0 { return None; }
    let mut bounds = if prepared.fill.is_none() { None } else { Some(prepared.outline.bounding_box()) };
    if let Some(stroke) = &prepared.stroke {
        let other = match stroke {
            PreparedStroke::Plain { outline, .. } => outline.bounding_box(),
            PreparedStroke::Colored(strip) => strip.outline.bounding_box(),
        };
        bounds = Some(bounds.map_or(other, |current| current.union(other)));
    }
    bounds
}

enum NativePrepared {
    // A closed pasted path contributes an additional contour to the root's fill.
    // EvenOdd subtracts its enclosed region independently of contour winding.
    Curve(PreparedCurve, bool),
    CutoutCurve(Arc<PreparedCurve>, bool, Vec<(Arc<PreparedCurve>, bool)>),
    Region(PreparedRegion, Paint, Option<Arc<Pixels>>, f32),
    RasterOnPath(PreparedRaster),
}
impl NativePrepared {
    fn bounds(&self) -> Option<craft_nurbs::geom::Rect> {
        match self {
            Self::Curve(curve, _) => prepared_bounds(curve),
            Self::CutoutCurve(curve, _, _) => prepared_bounds(curve),
            Self::Region(region, _, _, _) => Some(region.outline.bounding_box()),
            Self::RasterOnPath(raster) => Some(raster.bounds),
        }
    }
    fn rasterize(&self, request: Request) -> Result<raster::Raster, String> {
        match self {
            Self::Curve(curve, false) => curve.rasterize(request),
            Self::Curve(curve, true) => rasterize_holes(curve, request),
            Self::CutoutCurve(curve, false, masks) if masks.is_empty() => curve.rasterize(request),
            Self::CutoutCurve(curve, even_odd, masks) => rasterize_cutout(curve, *even_odd, masks, request),
            Self::Region(region, paint, None, opacity) => {
                let mut raster=region.rasterize(request,paint)?;
                if *opacity < 1.0 { for v in &mut raster.pixels { *v=(f32::from(*v)* *opacity).round() as u8; } }
                Ok(raster)
            },
            Self::Region(region, _, Some(image), opacity) => {
                // The distance field and AA coverage are evaluated at the output
                // resolution. Only the authored image material is a finite raster.
                let mut mask = region.rasterize(request, &Paint::solid(Color::WHITE))?;
                let bounds = region.outline.bounding_box();
                if bounds.width() <= 0.0 || bounds.height() <= 0.0 { return Ok(mask); }
                for (index, pixel) in mask.pixels.chunks_exact_mut(4).enumerate() {
                    let alpha = f32::from(pixel[3]) / 255.0 * *opacity;
                    if alpha <= 0.0 { pixel.fill(0); continue; }
                    let p = request.point((index % request.width as usize) as u32, (index / request.width as usize) as u32);
                    let x = (p.x-bounds.x0)/bounds.width()*f64::from(image.width)-0.5;
                    let y = (p.y-bounds.y0)/bounds.height()*f64::from(image.height)-0.5;
                    let x0 = x.floor() as i64; let y0 = y.floor() as i64;
                    let tx = (x-x.floor()) as f32; let ty = (y-y.floor()) as f32;
                    // Interpolate premultiplied texels to avoid RGB bleeding at alpha zero.
                    let mut rgba = [0.0f32; 4];
                    for (dx, wx) in [(0, 1.0-tx), (1, tx)] {
                        for (dy, wy) in [(0, 1.0-ty), (1, ty)] {
                            let c = image.at(x0+dx, y0+dy); let w = wx*wy;
                            for i in 0..3 { rgba[i] += c[i]*c[3]*w; }
                            rgba[3] += c[3]*w;
                        }
                    }
                    for i in 0..4 { pixel[i] = (rgba[i]*alpha*255.0).clamp(0.0,255.0).round() as u8; }
                }
                Ok(mask)
            },
            Self::RasterOnPath(raster) => raster.rasterize(request),
        }
    }
}


/// Render the *same* prepared curve with EvenOdd filling when the authored NURBS
/// contains a pasted closed contour. Craft NURBS already materializes those contours
/// into `PreparedCurve::outline`, with the source CurveFile and every affine intact.
/// Its default NonZero fill cannot guarantee holes when child and parent wind in
/// the same direction. Keep its existing stroke (including colored strokes),
/// original paint, visibility and opacity unchanged.
fn rasterize_holes(curve: &PreparedCurve, request: Request) -> Result<raster::Raster, String> {
    rasterize_cutout(curve, true, &[], request)
}

fn rasterize_cutout(curve: &PreparedCurve, even_odd: bool, masks: &[(Arc<PreparedCurve>, bool)], request: Request) -> Result<raster::Raster, String> {
    if !curve.visible { return raster::transparent(request); }
    let mut target = raster::rasterize_fill_parallel(&curve.outline, request, even_odd,
        raster::paint_sampler(&curve.fill, curve.outline.bounding_box())?)?;
    // Subtract geometric coverage, independent of cutter paint and opacity.
    for (mask, holes) in masks {
        let coverage = raster::rasterize_fill_parallel(&mask.outline, request, *holes,
            raster::paint_sampler(&Paint::solid(Color::WHITE), mask.outline.bounding_box())?)?;
        for (pixel, cutter) in target.pixels.chunks_exact_mut(4).zip(coverage.pixels.chunks_exact(4)) {
            let keep = 255 - u16::from(cutter[3]);
            for value in pixel { *value = ((u16::from(*value) * keep + 127) / 255) as u8; }
        }
    }
    if let Some(stroke) = &curve.stroke {
        let layer = match stroke {
            PreparedStroke::Plain { outline, paint } => raster::rasterize_fill_parallel(outline, request, false,
                raster::paint_sampler(paint, outline.bounding_box())?)?,
            PreparedStroke::Colored(strip) => raster::rasterize_quads(&strip.outline, &strip.quads, request, 1.0, true, false)?,
        };
        raster::over(&mut target, &layer)?;
    }
    for value in &mut target.pixels { *value = (f32::from(*value) * curve.opacity).round() as u8; }
    Ok(target)
}

/// Raster-on-path is a *texture of a Craft NURBS stroke*, not a free-standing
/// nearest-segment ribbon. Its width, colored width profile and caps come from
/// the authored curve. The stored RasterOnPath width is a legacy fallback for
/// curves without an authored stroke width.
#[derive(Clone, Copy)]
struct RasterSegment {
    a: [f64; 2],
    delta: [f64; 2],
    squared_length: f64,
    length: f64,
    origin: f64,
    u0: f64,
    u1: f64,
}

struct PreparedRaster {
    mask: PreparedCurve,
    segments: Vec<RasterSegment>,
    cells: HashMap<(i32, i32), Vec<usize>>,
    cell_size: f64,
    total: f64,
    width: f64,
    closed: bool,
    path: craft_nurbs::NurbsPath,
    stroke_paint: Paint,
    colored: Option<craft_nurbs::colored::ColorStroke>,
    bounds: craft_nurbs::geom::Rect,
    image: Arc<Pixels>,
}
impl PreparedRaster {
    fn new(file: &CurveFile, curve_id: NodeId, image: Arc<Pixels>, fallback_width: u32, sampling: NativeSampling) -> Result<Self, String> {
        let curve = file.curve(curve_id).ok_or("missing RasterOnPath centerline")?;
        if fallback_width == 0 || image.width == 0 || image.height == 0 {
            return Err("RasterOnPath needs nonzero fallback width and nonempty bitmap".into());
        }
        let expected = usize::try_from(u64::from(image.width) * u64::from(image.height) * 4).map_err(|_| "RasterOnPath bitmap is too large")?;
        if image.rgba.len() != expected { return Err("RasterOnPath bitmap has invalid decoded pixel count".into()); }
        // A stroke width edited in Properties takes precedence over the saved,
        // pre-R101 RasterOnPath width (historically initialized from image height).
        let width = if curve.appearance.stroke.width > 0.0 { curve.appearance.stroke.width } else { f64::from(fallback_width) };
        if !width.is_finite() || width <= 0.0 { return Err("invalid RasterOnPath stroke width".into()); }
        let mut mask_curve = curve.clone();
        // The selected RasterOnPath consumes geometric centerline data even when
        // the authored source-only record is hidden or has no paint.
        mask_curve.visible = true;
        mask_curve.opacity = 1.0;
        mask_curve.appearance.fill = Paint::None;
        mask_curve.appearance.stroke.width = width;
        // A disabled solid stroke must not prevent a selected RasterOnPath
        // representation from rendering. Its *shape* still follows that stroke.
        mask_curve.appearance.stroke.paint = Paint::solid(Color::WHITE);
        let mask = PreparedCurve::new_with_sampling(&mask_curve, NATIVE_BEZIER_TOLERANCE, NativeAffine::IDENTITY, sampling.options())?;
        let bounds = prepared_bounds(&mask).ok_or("RasterOnPath has no visible stroke bounds")?;
        // The same native sampling metric controls the stroke and texture UVs.
        let samples = curve.path.sample_by_length(curve.xf, sampling.options()).map_err(|e| e.to_string())?;
        let mut segments = Vec::with_capacity(samples.len().saturating_sub(1));
        let mut total = 0.0;
        for pair in samples.windows(2) {
            let a = curve.xf * pair[0].point;
            let b = curve.xf * pair[1].point;
            if ![a.x, a.y, b.x, b.y].iter().all(|v| v.is_finite()) { return Err("non-finite RasterOnPath centerline".into()); }
            let delta = [b.x - a.x, b.y - a.y];
            let squared_length = delta[0] * delta[0] + delta[1] * delta[1];
            if squared_length <= 1e-18 { continue; }
            let length = squared_length.sqrt();
            segments.push(RasterSegment { a: [a.x, a.y], delta, squared_length, length, origin: total, u0: pair[0].u, u1: pair[1].u });
            total += length;
        }
        if total <= 1e-8 || !total.is_finite() { return Err("RasterOnPath centerline has zero or invalid length".into()); }

        // Equivalent spatial bins to the working Craft Compositor mapping. Build
        // them once for all output ROI tiles instead of searching all segments
        // for *every* pixel in the object's bounding rectangle.
        let profile_max = curve.colored.as_ref().map_or(1.0, |c| c.width.points.iter().map(|p| p[1]).fold(0.0_f64, f64::max));
        let offset = curve.colored.as_ref().map_or(0.0, |c| c.offset_amount.abs());
        let margin = (width * 0.5 * profile_max.max(1.0) + offset + 3.0).max(4.0);
        let cell_size = (margin * 2.0).max(32.0);
        let mut cells: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
        for (index, segment) in segments.iter().enumerate() {
            let b = [segment.a[0] + segment.delta[0], segment.a[1] + segment.delta[1]];
            let lo_x = ((segment.a[0].min(b[0]) - margin) / cell_size).floor() as i32;
            let lo_y = ((segment.a[1].min(b[1]) - margin) / cell_size).floor() as i32;
            let hi_x = ((segment.a[0].max(b[0]) + margin) / cell_size).floor() as i32;
            let hi_y = ((segment.a[1].max(b[1]) + margin) / cell_size).floor() as i32;
            for cy in lo_y..=hi_y { for cx in lo_x..=hi_x { cells.entry((cx, cy)).or_default().push(index); } }
        }
        Ok(Self { mask, segments, cells, cell_size, total, width, closed: curve.path.is_periodic(),
            path: curve.path.clone(), stroke_paint: curve.appearance.stroke.paint.clone(), colored: curve.colored.clone(), bounds, image })
    }

    /// Find the closest segment only among spatially relevant segments. For
    /// an open curve, reject the tangent extensions beyond either endpoint.
    fn uv(&self, x: f64, y: f64) -> Option<(f64, f64, f64, f64)> {
        let key = ((x / self.cell_size).floor() as i32, (y / self.cell_size).floor() as i32);
        let candidates = self.cells.get(&key)?;
        let mut nearest = (f64::INFINITY, 0.0, 0.0, 0.0);
        for &index in candidates {
            let segment = self.segments[index];
            let dx = x - segment.a[0];
            let dy = y - segment.a[1];
            let raw_t = (dx * segment.delta[0] + dy * segment.delta[1]) / segment.squared_length;
            let t = raw_t.clamp(0.0, 1.0);
            let off_x = dx - segment.delta[0] * t;
            let off_y = dy - segment.delta[1] * t;
            let distance = off_x * off_x + off_y * off_y;
            if distance < nearest.0 {
                let side = (segment.delta[0] * dy - segment.delta[1] * dx) / segment.length;
                let along = (segment.origin + segment.length * t) / self.total;
                let parameter = segment.u0 + (segment.u1 - segment.u0) * t;
                let beyond_endpoint = !self.closed && ((index == 0 && raw_t < 0.0) || (index + 1 == self.segments.len() && raw_t > 1.0));
                nearest = (distance, along, side, if beyond_endpoint { f64::NAN } else { parameter });
            }
        }
        if !nearest.0.is_finite() || !nearest.3.is_finite() { return None; }
        let mut width = self.width;
        let mut offset = 0.0;
        if let Some(colored) = &self.colored {
            let (length, parameter) = (nearest.1, nearest.3);
            let width_u = if colored.width_domain == Domain::Length { length } else { parameter };
            let offset_u = if colored.offset_domain == Domain::Length { length } else { parameter };
            width *= colored.width.at(width_u);
            // Craft NURBS uses the right normal for offset; the local UV side
            // is left-normal, so account for that sign when sampling the image.
            offset = colored.offset.at(offset_u) * colored.offset_amount;
        }
        if width <= 1e-12 { return None; }
        let v = 0.5 + (nearest.2 + offset) / width;
        (0.0..=1.0).contains(&v).then_some((nearest.1.clamp(0.0, 1.0), v, nearest.3.clamp(0.0, 1.0), nearest.1.clamp(0.0, 1.0)))
    }

    /// Effective RGBA multiplier from the authored colored NURBS stroke. This restores
    /// the historical AniCraft behavior: the source raster is modulated by the curve's
    /// interpolated color along the path, plus any painted stroke and opacity profiles.
    fn tint_rgba(&self, curve_u: f64, length_u: f64, v: f64) -> [f64; 4] {
        let Some(colored) = &self.colored else { return [1.0, 1.0, 1.0, 1.0]; };
        let hsv = colored.interpolation == craft_nurbs::colored::ColorMode::Hsv;
        let vertex = self.path.evaluate_color(curve_u, hsv).unwrap_or([1.0; 4]);
        let mut rgba = match &self.stroke_paint {
            Paint::Solid { color, .. } => {
                let [r, g, b] = color.to_rgb();
                [vertex[0] * f64::from(r), vertex[1] * f64::from(g), vertex[2] * f64::from(b), vertex[3]]
            }
            Paint::Gradient(g) => {
                let t = if colored.gradient_domain == Domain::Length { length_u } else { curve_u };
                let stops = &g.gradient.stops;
                let before = stops.iter().filter(|s| f64::from(s.offset) <= t).max_by(|a, b| a.offset.total_cmp(&b.offset));
                let after = stops.iter().filter(|s| f64::from(s.offset) > t).min_by(|a, b| a.offset.total_cmp(&b.offset));
                let stop_rgba = |s: &craft_nurbs::color::GradientStop| {
                    let [r, g, b] = s.color.to_rgb();
                    [f64::from(r), f64::from(g), f64::from(b), f64::from(s.opacity)]
                };
                match (before, after) {
                    (Some(a), Some(b)) => craft_nurbs::nurbs::mix_color(stop_rgba(a), stop_rgba(b), ((t - f64::from(a.offset)) / f64::from(b.offset - a.offset)).clamp(0.0, 1.0), hsv),
                    (Some(a), None) | (None, Some(a)) => stop_rgba(a),
                    _ => [0.0; 4],
                }
            }
            Paint::None => vertex,
            _ => vertex,
        };
        rgba[0] = rgba[0].clamp(0.0, 1.0);
        rgba[1] = rgba[1].clamp(0.0, 1.0);
        rgba[2] = rgba[2].clamp(0.0, 1.0);
        rgba[3] = rgba[3].clamp(0.0, 1.0);
        rgba[3] *= colored.opacity.at(v.clamp(0.0, 1.0)) * colored.length_opacity.at(length_u.clamp(0.0, 1.0));
        rgba
    }

    /// Bilinear, premultiplied-alpha sampling, then tint by the CN.009 stroke
    /// coverage and the colored-NURBS ramp. The transparent image cannot leak outside
    /// the native outline.
    fn texel(&self, u: f64, v: f64, curve_u: f64, length_u: f64, coverage: f64) -> [u8; 4] {
        let width = self.image.width as usize;
        let height = self.image.height as usize;
        let x = u * (width - 1) as f64;
        let y = v * (height - 1) as f64;
        let left = x.floor() as usize;
        let top = y.floor() as usize;
        let right = (left + 1).min(width - 1);
        let bottom = (top + 1).min(height - 1);
        let tx = x - left as f64;
        let ty = y - top as f64;
        let mut premul = [0.0; 4];
        for (col, row, weight) in [(left, top, (1.0 - tx) * (1.0 - ty)), (right, top, tx * (1.0 - ty)), (left, bottom, (1.0 - tx) * ty), (right, bottom, tx * ty)] {
            let at = (row * width + col) * 4;
            let src = &self.image.rgba[at..at + 4];
            let alpha = f64::from(src[3]) / 255.0;
            for c in 0..3 { premul[c] += f64::from(src[c]) / 255.0 * alpha * weight; }
            premul[3] += alpha * weight;
        }
        let tint = self.tint_rgba(curve_u, length_u, v);
        premul[0] *= tint[0];
        premul[1] *= tint[1];
        premul[2] *= tint[2];
        premul[3] *= tint[3];
        std::array::from_fn(|c| (premul[c] * coverage * 255.0).clamp(0.0, 255.0).round() as u8)
    }

    fn rasterize(&self, request: Request) -> Result<raster::Raster, String> {
        let mask = self.mask.rasterize(request)?;
        let mut output = raster::transparent(request)?;
        for row in 0..request.height {
            for col in 0..request.width {
                let index = ((row as usize * request.width as usize) + col as usize) * 4;
                let coverage = f64::from(mask.pixels[index + 3]) / 255.0;
                if coverage <= 0.0 { continue; }
                let point = request.point(col, row);
                let Some((u, v, curve_u, length_u)) = self.uv(point.x, point.y) else { continue; };
                output.pixels[index..index + 4].copy_from_slice(&self.texel(u, v, curve_u, length_u, coverage));
            }
        }
        Ok(output)
    }
}

/// Borrow periodic authored contours by stable CN.007 ID; no derived contour copies.
struct RegionSources<'a>(&'a CurveFile);
impl Sources for RegionSources<'_> {
    fn periodic_curve(&self, id: NodeId) -> Option<(&craft_nurbs::NurbsPath, NativeAffine)> {
        self.0.curve(id).and_then(|curve| curve.path.is_periodic().then_some((&curve.path, curve.xf)))
    }
}

/// Once per distinct issue, so animation and tiled previews do not flood the log.
/// Resolve the *locked* library SHA, not the package's 0.23.0 version label.
fn locked_nurbs_sha() -> &'static str {
    static SHA: OnceLock<String> = OnceLock::new();
    SHA.get_or_init(|| {
        let lock = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.lock"));
        lock.split("[[package]]").find(|entry| entry.contains("name = \"craft-nurbs\""))
            .and_then(|entry| entry.lines().find(|line| line.trim_start().starts_with("source = \"git+")))
            .and_then(|line| line.split('#').nth(1)).map(|sha| sha.trim().trim_end_matches('"').to_owned())
            .unwrap_or_else(|| "unknown".into())
    }).as_str()
}

pub(crate) fn report_native_issue(object: &NativeNurbsObject, context: &str, detail: &str) {
    static REPORTED: OnceLock<Mutex<BTreeSet<String>>> = OnceLock::new();
    let key = format!("{}:{context}:{detail}", object.id);
    let Ok(mut seen) = REPORTED.get_or_init(|| Mutex::new(BTreeSet::new())).lock() else { return; };
    if seen.len() >= 1024 || !seen.insert(key) { return; }
    eprintln!("AniCraft native render: id={} name={:?} context={context} root={} craft-nurbs-sha={} error={detail}",
        object.id, object.name(), object.curve_file.get("root").and_then(serde_json::Value::as_u64).unwrap_or(0), locked_nurbs_sha());
}

/// Resolve one visible Debris with the same sampled material as the renderer.
/// The returned curve uses the base curve's local coordinates and retains its CV topology.
pub fn native_debris_snapshot(object: &NativeNurbsObject, file: &CurveFile, id: NodeId) -> Result<Curve, String> {
    let binding = file.debris.iter().find(|b| b.id == id && b.display != DebrisDisplay::Mute).ok_or("missing active Debris")?;
    let source = resolve_curve(id, file, &mut BTreeMap::new(), &mut BTreeSet::new())?;
    debris_appearance(object, binding, source)
}

fn debris_appearance(object: &NativeNurbsObject, binding: &DebrisBinding, mut source: Curve) -> Result<Curve, String> {
    if binding.display == DebrisDisplay::Normal {
        if let Some(&rgba) = object.sampled_debris_colors.get(&binding.id.0) {
            let paint = Paint::solid(Color::rgb(rgba[0], rgba[1], rgba[2]));
            if !source.appearance.fill.is_none() { source.appearance.fill = paint.clone(); }
            if !source.appearance.stroke.paint.is_none() { source.appearance.stroke.paint = paint; }
            if source.colored.is_some() {
                for i in 0..source.path.controls().len() {
                    let mut cv = source.path.controls()[i];
                    for c in 0..3 { cv.color[c] = f64::from(rgba[c]); }
                    source.path = source.path.set_control(i, cv).map_err(|e| e.to_string())?;
                }
            }
            source.opacity *= rgba[3];
        }
    }
    Ok(source)
}

fn prepare_file(file: &CurveFile, representation: &NativeRepresentation, bitmap: Option<Arc<Pixels>>, sampling: NativeSampling, object: &NativeNurbsObject) -> Result<Vec<NativePrepared>, String> {
    match *representation {
        NativeRepresentation::Region { outer, inner } => {
            let mut spec = Region::new(NodeId(outer), NodeId(inner));
            let style = object.effective_region_style(file);
            spec.profile = style.profile;
            let prepared = PreparedRegion::new(&spec, &RegionSources(file), sampling.max_deviation_px.min(0.25))?;
            if style.bitmap.is_some() && bitmap.is_none() { return Err("Region bitmap resource is not available".into()); }
            Ok(vec![NativePrepared::Region(prepared, style.paint, bitmap, style.opacity)])
        }
        NativeRepresentation::RasterOnPath { curve, width, .. } => {
            let image = bitmap.ok_or("RasterOnPath bitmap resource is not available")?;
            Ok(vec![NativePrepared::RasterOnPath(PreparedRaster::new(file, NodeId(curve), image, width, sampling)?)])
        },
        NativeRepresentation::ColoredNurbs => {
            let mut cache = BTreeMap::new();
            let mut visiting = BTreeSet::new();
            let mut curves = Vec::with_capacity(file.debris.len() + 1);
            let root = file.curve(file.root).ok_or("missing native root curve")?;
            curves.push((file.root, root.path.is_periodic(), Arc::new(PreparedCurve::new_with_sampling(root, NATIVE_BEZIER_TOLERANCE, NativeAffine::IDENTITY, sampling.options())
                .map_err(|error| format!("root curve {} preparation (cv={}, knots={}, periodic={}, corners={}): {error}",
                    file.root.0, root.path.controls().len(), root.path.knots().len(), root.path.is_periodic(), root.path.corners().len()))?),
                root.path.has_closed_pastes()));
            for binding in &file.debris {
                if binding.display == DebrisDisplay::Mute { continue; }
                let derived = resolve_curve(binding.id, file, &mut cache, &mut visiting)
                    .and_then(|source| {
                        let source = debris_appearance(object, binding, source)?;
                        let even_odd = source.path.has_closed_pastes();
                        let closed = source.path.is_periodic();
                        PreparedCurve::new_with_sampling(&source, NATIVE_BEZIER_TOLERANCE, NativeAffine::IDENTITY, sampling.options())
                            .map(|curve| (curve, even_odd, closed)).map_err(|error| error.to_string())
                    });
                match derived {
                    Ok((curve, even_odd, closed)) => curves.push((binding.id, closed, Arc::new(curve), even_odd)),
                    Err(error) => report_native_issue(object, &format!("Debris {} base {}", binding.id.0, binding.base.0), &error),
                }
            }
            let mut cutters: BTreeMap<NodeId, Vec<(Arc<PreparedCurve>, bool)>> = BTreeMap::new();
            for binding in file.debris.iter().filter(|b| b.cutout && b.display == DebrisDisplay::Normal) {
                let Some(base) = curves.iter().find(|c| c.0 == binding.base && c.1) else { continue; };
                let Some(debris) = curves.iter().find(|c| c.0 == binding.id && c.1) else { continue; };
                if !base.2.visible || !debris.2.visible { continue; }
                cutters.entry(base.0).or_default().push((Arc::clone(&debris.2), debris.3));
                cutters.entry(debris.0).or_default().push((Arc::clone(&base.2), base.3));
            }
            let prepared = curves.into_iter().map(|(id, _, curve, holes)| {
                if let Some(masks) = cutters.remove(&id) {
                    NativePrepared::CutoutCurve(curve, holes, masks)
                } else {
                    match Arc::try_unwrap(curve) {
                        Ok(curve) => NativePrepared::Curve(curve, holes),
                        Err(curve) => NativePrepared::CutoutCurve(curve, holes, Vec::new()),
                    }
                }
            }).collect();
            Ok(prepared)
        }
    }
}

/// Correct premultiplied RGBA8 composition for the non-normal authored blending modes.
fn blend_native(destination: &mut [u8], source: &[u8], mode: NativeBlend) -> Result<(), String> {
    if destination.len() != source.len() { return Err("native component tile dimensions differ".into()); }
    for (dst, src) in destination.chunks_exact_mut(4).zip(source.chunks_exact(4)) {
        let a = f32::from(src[3]) / 255.0;
        let b = f32::from(dst[3]) / 255.0;
        let out_alpha = a + b * (1.0 - a);
        for c in 0..3 {
            let sc = f32::from(src[c]) / 255.0;
            let dc = f32::from(dst[c]) / 255.0;
            let s = if a > 0.0 { sc / a } else { 0.0 };
            let d = if b > 0.0 { dc / b } else { 0.0 };
            let mixed = match mode {
                NativeBlend::Multiply => s * d,
                NativeBlend::Screen => s + d - s * d,
                NativeBlend::Normal => s,
            };
            let premul = dc * (1.0 - a) + sc * (1.0 - b) + a * b * mixed;
            dst[c] = (premul.clamp(0.0, out_alpha) * 255.0).round() as u8;
        }
        dst[3] = (out_alpha * 255.0).round() as u8;
    }
    Ok(())
}

fn lookup_bitmap(representation: &NativeRepresentation, region_bitmap: Option<u64>, lookup: &mut impl FnMut(u64) -> Option<Arc<Pixels>>) -> Option<Arc<Pixels>> {
    match *representation {
        NativeRepresentation::RasterOnPath { bitmap, .. } => lookup(bitmap),
        NativeRepresentation::Region { .. } => region_bitmap.and_then(lookup),
        _ => None,
    }
}

/// An independent output tile. The source raster request includes an additional
/// halo, but the DisplayList receives exactly this original non-overlapping rectangle.
#[derive(Clone, Copy)]
struct TilePlan { x: i32, y: i32, width: u32, height: u32 }

fn raster_tile(prepared: &[(NativePrepared, f32, NativeBlend)], tile: TilePlan, threads: u16, scale: f32) -> Result<Option<NativePreview>, String> {
    let request = Request { view: NativeAffine::new([f64::from(scale), 0.0, 0.0, f64::from(scale), 0.0, 0.0]), x: tile.x - TILE_HALO as i32, y: tile.y - TILE_HALO as i32,
        width: tile.width + 2 * TILE_HALO, height: tile.height + 2 * TILE_HALO, threads };
    let mut raster = raster::transparent(request)?;
    // Preserve the authored component order inside every independent ROI.
    for (component, opacity, blend) in prepared {
        let mut pixels = component.rasterize(request)?;
        if *opacity < 1.0 {
            for channel in &mut pixels.pixels { *channel = (f32::from(*channel) * *opacity).round() as u8; }
        }
        match blend {
            NativeBlend::Normal => raster::over(&mut raster, &pixels)?,
            NativeBlend::Multiply | NativeBlend::Screen => blend_native(&mut raster.pixels, &pixels.pixels, *blend)?,
        }
    }
    // The halo belongs to the rasterization computation, NOT to the returned
    // DisplayList tile. Every output pixel has precisely one owner at tile edges.
    let source_stride = request.width as usize * 4;
    let output_stride = tile.width as usize * 4;
    let mut output = Vec::with_capacity(output_stride * tile.height as usize);
    for row in 0..tile.height as usize {
        let offset = (row + TILE_HALO as usize) * source_stride + TILE_HALO as usize * 4;
        output.extend_from_slice(&raster.pixels[offset..offset + output_stride]);
    }
    if output.chunks_exact(4).all(|pixel| pixel[3] == 0) { return Ok(None); }
    // Convert display-sRGB premultiplied samples to AniCraft straight RGBA.
    // Authored RGB with A=0 remains unchanged in the full CurveFile.
    for pixel in output.chunks_exact_mut(4) {
        let alpha = u32::from(pixel[3]);
        if alpha == 0 { pixel[..3].fill(0); }
        else { for channel in &mut pixel[..3] { *channel = ((u32::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8; } }
    }
    Ok(Some(NativePreview { x: tile.x as f32 / scale, y: tile.y as f32 / scale, scale,
        pixels: Arc::new(Pixels { width: tile.width, height: tile.height, rgba: output }) }))
}

/// Assemble AA-safe internal raster tiles into one *straight-alpha* texture.
///
/// In R101, each 512-pixel output tile was exposed as a separate DisplayItem.
/// At fractional Stage zoom its own bilinear shader samples transparent texels
/// at the tile boundary; this creates visible seams even if CPU source pixels
/// match exactly. Assemble in pixel space *before* the Stage applies filtering.
/// Do not blend here: the tiles have disjoint output pixels and are already
/// composited in authored order by raster_tile.
fn stitch_native_tiles(tiles: Vec<NativePreview>, rect: TilePlan) -> Result<Vec<NativePreview>, String> {
    if tiles.is_empty() { return Ok(Vec::new()); }
    let stride = usize::try_from(rect.width).map_err(|_| "native stitch width overflow")?.checked_mul(4).ok_or("native stitch stride overflow")?;
    let byte_count = stride.checked_mul(rect.height as usize).ok_or("native stitch byte count overflow")?;
    let mut rgba = vec![0u8; byte_count];
    for tile in &tiles {
        let x = (tile.x as i64) - i64::from(rect.x);
        let y = (tile.y as i64) - i64::from(rect.y);
        if x < 0 || y < 0 || x + i64::from(tile.pixels.width) > i64::from(rect.width)
            || y + i64::from(tile.pixels.height) > i64::from(rect.height) {
            return Err("native preview tile lies outside stitched bounds".into());
        }
        let source_stride = (tile.pixels.width as usize).checked_mul(4).ok_or("native tile stride overflow")?;
        if tile.pixels.rgba.len() != source_stride * tile.pixels.height as usize {
            return Err("native preview tile byte count mismatch".into());
        }
        for row in 0..tile.pixels.height as usize {
            let start = (y as usize + row) * stride + x as usize * 4;
            let source = row * source_stride;
            rgba[start..start + source_stride].copy_from_slice(&tile.pixels.rgba[source..source + source_stride]);
        }
    }
    let scale = tiles[0].scale;
    Ok(vec![NativePreview { x: rect.x as f32 / scale, y: rect.y as f32 / scale, scale,
        pixels: Arc::new(Pixels { width: rect.width, height: rect.height, rgba }) }])
}

/// Render in global object coordinates. Small bounds use *one* Craft NURBS ROI,
/// just as Craft Compositor does for its output; large bounds rasterize internally
/// in parallel and are stitched into a single image before display sampling.
/// Very long (>8192-pixel) bounds keep separate tiles to respect GPU limits.
/// The cache holds the final display pixels, so transform-only mouse movement
/// does not incur an extra stitching pass.
pub(crate) fn render_previews(object: &NativeNurbsObject, file: &CurveFile, bitmap_lookup: impl FnMut(u64) -> Option<Arc<Pixels>>) -> Result<Vec<NativePreview>, String> {
    prepare_preview(object, file, bitmap_lookup)?.finish(false)
}

// Only small, single-ROI rasters are deferred to the ordered worker batch.
// Larger plans finish immediately, preserving their existing tile budget.
pub(crate) struct PreviewPlan(Plan);
enum Plan {
    Ready(Vec<NativePreview>),
    Small(Box<SmallRaster>),
}
struct SmallRaster {
    key: NativeRenderKey,
    prepared: Vec<(NativePrepared, f32, NativeBlend)>,
    whole: TilePlan,
    scale: f32,
}
impl PreviewPlan {
    pub(crate) fn pending(&self) -> bool { matches!(&self.0, Plan::Small(_)) }
    pub(crate) fn large(&self) -> bool {
        matches!(&self.0, Plan::Ready(tiles) if tiles.iter().map(|t| t.pixels.rgba.len()).sum::<usize>() > 1024 * 1024)
    }
    pub(crate) fn finish(self, parallel: bool) -> Result<Vec<NativePreview>, String> {
        match self.0 {
            Plan::Ready(tiles) => Ok(tiles),
            Plan::Small(work) => {
                let _time = crate::render_perf::RASTER.start();
                let SmallRaster { key, prepared, whole, scale } = *work;
                let previews: Vec<_> = raster_tile(&prepared, whole, if parallel { 1 } else { 4 }, scale)?.into_iter().collect();
                remember_render(key, &previews);
                Ok(previews)
            }
        }
    }
}

pub(crate) fn prepare_preview(object: &NativeNurbsObject, file: &CurveFile, mut bitmap_lookup: impl FnMut(u64) -> Option<Arc<Pixels>>) -> Result<PreviewPlan, String> {
    if !object.visible || object.opacity == 0.0 { return Ok(PreviewPlan(Plan::Ready(Vec::new()))); }
    // Resolve each distinct bitmap once. Pointer identity is safe because AniCraft
    // bitmaps expose immutable, shared Arc<Pixels>; replacing an image changes its Arc.
    let representations: Vec<NativeRepresentation> = if object.components.is_empty() {
        vec![object.representation]
    } else { object.components.iter().map(|part| part.representation).collect() };
    let region_style = representations.iter().any(|r| matches!(r, NativeRepresentation::Region { .. })).then(|| object.effective_region_style(file));
    let region_bitmap = region_style.as_ref().and_then(|style| style.bitmap);
    let mut images: Vec<(u64, Arc<Pixels>)> = Vec::new();
    if let Some(bitmap) = region_bitmap {
        let image = bitmap_lookup(bitmap).ok_or("Region bitmap resource is not available")?;
        images.push((bitmap, image));
    }
    for representation in &representations {
        if let NativeRepresentation::RasterOnPath { bitmap, .. } = *representation {
            if !images.iter().any(|(id, _)| *id == bitmap) {
                if let Some(image) = bitmap_lookup(bitmap) { images.push((bitmap, image)); }
                else { report_native_issue(object, "RasterOnPath", &format!("bitmap {} resource is not available", bitmap)); }
            }
        }
    }
    // The same display-scale path as ordinary native NURBS, additionally
    // accounting for the Region's own object enlargement (not its translation).
    let requested_scale = if region_style.is_some() {
        let m = object.transform.m;
        (display_scale() * m[0].hypot(m[1]).max(m[2].hypot(m[3])).max(1.0)).clamp(1.0, 8.0)
    } else { display_scale() };
    use std::sync::atomic::Ordering::Relaxed;
    if let Some(tiles) = cached_render(object, file, &region_style, requested_scale.to_bits(), &images) {
        crate::render_perf::HITS.fetch_add(1, Relaxed);
        return Ok(PreviewPlan(Plan::Ready(tiles)));
    }
    crate::render_perf::MISSES.fetch_add(1, Relaxed);
    let mut prepared = Vec::new();
    let mut component_failures = 0usize;
    // A finer tessellation is needed at high zoom, in addition to a higher-resolution
    // raster request: subdividing the same low-resolution bitmap would stay blurry.
    let sampling = NativeSampling {
        max_segment_length_px: (object.sampling.max_segment_length_px / f64::from(requested_scale)).max(0.1),
        max_deviation_px: (object.sampling.max_deviation_px / f64::from(requested_scale)).max(0.01),
    };
    if object.components.is_empty() {
        let mut source = |id: u64| images.iter().find(|(bitmap, _)| *bitmap == id).map(|(_, image)| Arc::clone(image));
        for item in prepare_file(file, &object.representation, lookup_bitmap(&object.representation, region_bitmap, &mut source), sampling, object)? { prepared.push((item, 1.0f32, NativeBlend::Normal)); }
    } else {
        for component in &object.components {
            let mut source = |id: u64| images.iter().find(|(bitmap, _)| *bitmap == id).map(|(_, image)| Arc::clone(image));
            match prepare_file(file, &component.representation, lookup_bitmap(&component.representation, region_bitmap, &mut source), sampling, object) {
                Ok(items) => { for item in items { prepared.push((item, component.opacity, component.blend)); } },
                Err(error) => {
                    component_failures += 1;
                    report_native_issue(object, &format!("component {} {:?}", component.id, component.representation), &error);
                },
            }
        }
    }
    if prepared.is_empty() && component_failures > 0 {
        return Err(format!("all {component_failures} native components failed preparation (see native render diagnostics)"));
    }
    let Some(bounds) = prepared.iter().filter_map(|(item, _, _)| item.bounds()).reduce(|a, b| a.union(b)) else { return Ok(PreviewPlan(Plan::Ready(Vec::new()))); };
    let coordinates = [bounds.x0, bounds.y0, bounds.x1, bounds.y1];
    if !coordinates.iter().all(|n| n.is_finite() && n.abs() <= MAX_COORD) { return Err("native geometry bounds are not finite or exceed the coordinate budget".into()); }
    if bounds.x1 <= bounds.x0 || bounds.y1 <= bounds.y0 { return Ok(PreviewPlan(Plan::Ready(Vec::new()))); }
    // Bound additional high-DPI work by the existing object pixel budget. Native
    // artwork larger than this still gets the best affordable sampling scale.
    let area = ((bounds.x1 - bounds.x0) + 8.0).max(1.0) * ((bounds.y1 - bounds.y0) + 8.0).max(1.0);
    // Leave margin for rounding, bounds padding and the downstream ROI halo.
    let budget_scale = ((MAX_OBJECT_PIXELS as f64 / area).sqrt() * 0.95).max(1.0);
    let coordinate_scale = coordinates.iter().fold(f64::INFINITY, |s, v| if *v == 0.0 { s } else { s.min(f64::from(i32::MAX / 4) / v.abs()) });
    let scale = f64::from(requested_scale).min(budget_scale).min(coordinate_scale).max(1.0) as f32;
    let x0 = (bounds.x0 * f64::from(scale)).floor() as i32 - 2;
    let y0 = (bounds.y0 * f64::from(scale)).floor() as i32 - 2;
    let x1 = (bounds.x1 * f64::from(scale)).ceil() as i32 + 2;
    let y1 = (bounds.y1 * f64::from(scale)).ceil() as i32 + 2;
    let width = u64::try_from(i64::from(x1) - i64::from(x0)).map_err(|e| e.to_string())?;
    let height = u64::try_from(i64::from(y1) - i64::from(y0)).map_err(|e| e.to_string())?;
    if width.saturating_mul(height) > MAX_OBJECT_PIXELS { return Err("native render exceeds the 16 MP per-object work budget".into()); }
    let whole = TilePlan { x: x0, y: y0, width: u32::try_from(width).map_err(|e| e.to_string())?,
        height: u32::try_from(height).map_err(|e| e.to_string())? };
    // Request.validate checks the request plus Craft NURBS' own 2px halo.
    // raster_tile additionally allocates our AA-safe 3px halo on each side.
    let safe_width = width + 2 * u64::from(TILE_HALO) + 4;
    let safe_height = height + 2 * u64::from(TILE_HALO) + 4;
    let key = NativeRenderKey { file: file.clone(), debris_colors: object.sampled_debris_colors.clone(), representation: object.representation,
        components: object.components.clone(), region_style, sampling: object.sampling, scale: requested_scale.to_bits(), bitmaps: images };
    if safe_width * safe_height <= 262_144 && safe_width <= 4096 && safe_height <= 4096 {
        return Ok(PreviewPlan(Plan::Small(Box::new(SmallRaster { key, prepared, whole, scale }))));
    }
    let _time = crate::render_perf::RASTER.start();
    let previews = if safe_width.saturating_mul(safe_height) <= MAX_CRAFT_ROI_PIXELS
        && safe_width <= u64::from(u16::MAX) && safe_height <= u64::from(u16::MAX) {
        raster_tile(&prepared, whole, 4, scale)?.into_iter().collect()
    } else {
        let mut plans = Vec::new();
        for y in (y0..y1).step_by(TILE as usize) {
            for x in (x0..x1).step_by(TILE as usize) {
                plans.push(TilePlan { x, y,
                    width: u32::try_from((i64::from(x1) - i64::from(x)).min(i64::from(TILE))).map_err(|e| e.to_string())?,
                    height: u32::try_from((i64::from(y1) - i64::from(y)).min(i64::from(TILE))).map_err(|e| e.to_string())? });
            }
        }
        let parallel = plans.len() >= 3 && rayon::current_num_threads() > 1;
        let tiles: Vec<Option<NativePreview>> = if parallel {
            plans.par_iter().map(|tile| raster_tile(&prepared, *tile, 1, scale)).collect::<Result<Vec<_>, _>>()?
        } else {
            plans.iter().map(|tile| raster_tile(&prepared, *tile, 4, scale)).collect::<Result<Vec<_>, _>>()?
        };
        let tiles: Vec<_> = tiles.into_iter().flatten().collect();
        if width <= MAX_DISPLAY_TEXTURE_EDGE && height <= MAX_DISPLAY_TEXTURE_EDGE {
            stitch_native_tiles(tiles, whole)?
        } else { tiles }
    };
    remember_render(key, &previews);
    Ok(PreviewPlan(Plan::Ready(previews)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{native_nurbs::{NativeOwner, NativePlacement}, LayerId};
    use std::collections::BTreeMap;
    use anicraft_geom::Affine;
    use craft_nurbs::{ControlPoint, CurveRecord, DebrisBinding, DebrisDisplay, DebrisPhase, NurbsPath, color::{Color, Paint}, geom::Point, model::{Appearance, Curve, StrokeStyle}};

    fn make_curve(points: &[(f64, f64)]) -> Curve {
        let path = NurbsPath::from_controls(points.iter().map(|&(x, y)| ControlPoint::new(Point::new(x, y), 1.0)).collect()).expect("native path");
        Curve { path, xf: NativeAffine::IDENTITY, appearance: Appearance { fill: Paint::None, stroke: StrokeStyle::new(Paint::solid(Color::WHITE), 5.0) }, colored: None, opacity: 1.0, visible: true }
    }
    fn fixture() -> NativeNurbsObject {
        let curve = make_curve(&[(6.0, 12.0), (24.0, 4.0), (36.0, 20.0)]);
        NativeNurbsObject { id: 7, owner: NativeOwner::Layer(LayerId(4)), keyed: false, visible: true, transform: Affine::IDENTITY,
            opacity: 1.0, sampling: NativeSampling::default(), placement: NativePlacement::AboveTimeline, stack_position: None, curve_file: serde_json::to_value(CurveFile::new(curve)).expect("fixture JSON"), frame_curve_files: BTreeMap::new(), tracks: Vec::new(), instance_overrides: BTreeMap::new(), anchors: Vec::new(), representation: NativeRepresentation::ColoredNurbs, components: Vec::new(), inactive_colored: BTreeMap::new(), sampled_debris_colors: BTreeMap::new(), region_styles: BTreeMap::new(), sampled_region_style: None }
    }

    #[test]
    fn ordered_components_retain_authoring_and_render_as_one_tile_set() {
        let mut object = fixture();
        let authored = object.curve_file.clone();
        let file = object.typed_curve_file().expect("typed");
        let solo = render_previews(&object, &file, |_| None).expect("solo");
        object.components.push(crate::NativeComponent { id: 70, representation: NativeRepresentation::ColoredNurbs,
            opacity: 0.5, blend: NativeBlend::Normal });
        object.components.push(crate::NativeComponent { id: 71, representation: NativeRepresentation::ColoredNurbs,
            opacity: 0.5, blend: NativeBlend::Screen });
        object.validate().expect("typed components");
        let layered = render_previews(&object, &file, |_| None).expect("layered");
        assert!(!solo.is_empty() && !layered.is_empty());
        assert_eq!(object.curve_file, authored);
        assert!(layered.iter().all(|tile| tile.pixels.rgba.len() == (tile.pixels.width * tile.pixels.height * 4) as usize));
    }
    #[test]
    fn renders_root_without_mutating_authoring() {
        let object = fixture();
        let original = object.curve_file.clone();
        let tiles = render_previews(&object, &object.typed_curve_file().expect("typed fixture"), |_| None).expect("native rendering");
        assert!(tiles.iter().any(|tile| tile.pixels.rgba.chunks_exact(4).any(|p| p[3] > 0)));
        assert_eq!(object.curve_file, original);
    }
    #[test]
    fn halo_tiles_match_full_roi_at_512_pixel_seam() {
        // A line crossing the boundary is shaded in identical global coordinates.
        // Check both plain strokes and colored ribbon quads, including alpha.
        for colored in [false, true] {
            let mut curve = make_curve(&[(12.0, 28.0), (800.0, 78.0)]);
            if colored { curve.colored = Some(craft_nurbs::colored::ColorStroke::default()); }
            let source = [(NativePrepared::Curve(PreparedCurve::new(&curve, 0.25, 256).expect("prepared"), false), 1.0, NativeBlend::Normal)];
            let full = raster_tile(&source, TilePlan { x: 0, y: 0, width: 864, height: 120 }, 1).expect("full").expect("full raster");
            let left = raster_tile(&source, TilePlan { x: 0, y: 0, width: TILE, height: 120 }, 1).expect("left").expect("left raster");
            let right = raster_tile(&source, TilePlan { x: TILE as i32, y: 0, width: 864 - TILE, height: 120 }, 1).expect("right").expect("right raster");
            for row in 0..120usize {
                let whole = &full.pixels.rgba[row * 864 * 4..(row + 1) * 864 * 4];
                assert_eq!(&left.pixels.rgba[row * TILE as usize * 4..(row + 1) * TILE as usize * 4], &whole[..TILE as usize * 4], "left halo mismatch at row {row} colored={colored}");
                assert_eq!(&right.pixels.rgba[row * (864 - TILE) as usize * 4..(row + 1) * (864 - TILE) as usize * 4], &whole[TILE as usize * 4..], "right halo mismatch at row {row} colored={colored}");
            }
        }
    }

    #[test]
    fn long_nurbs_stays_one_continuous_stage_texture() {
        let mut object = fixture();
        object.curve_file = serde_json::to_value(CurveFile::new(make_curve(&[(0.0, 0.0), (2600.0, 0.0)]))).expect("fixture JSON");
        let tiles = render_previews(&object, &object.typed_curve_file().expect("typed fixture"), |_| None).expect("native rendering");
        assert_eq!(tiles.len(), 1, "Stage must not bilinearly filter independent 512px textures");
        assert!(tiles[0].pixels.width > 2600);
        let y = (tiles[0].pixels.height / 2) as usize;
        for x in [510usize, 511, 512, 513, 1023, 1024, 2047, 2048] {
            let i = (y * tiles[0].pixels.width as usize + x) * 4;
            assert!(tiles[0].pixels.rgba[i + 3] > 0, "seam at x={x}");
        }
    }

    #[test]
    fn bezier_outline_quality_does_not_follow_strip_sampling_controls() {
        // The host's max_deviation_px describes the adaptive *colored strip*
        // sampler. The common Bezier contour tolerance must stay at the same
        // fixed value used by Craft Compositor, even for a curved source.
        let curve = make_curve(&[(0.0, 25.0), (70.0, -60.0), (140.0, 110.0), (220.0, 0.0)]);
        let fine = NativeSampling { max_segment_length_px: 0.5, max_deviation_px: 0.05 };
        let coarse = NativeSampling { max_segment_length_px: 16.0, max_deviation_px: 3.0 };
        let first = PreparedCurve::new_with_sampling(&curve, NATIVE_BEZIER_TOLERANCE, NativeAffine::IDENTITY, fine.options()).expect("fine");
        let second = PreparedCurve::new_with_sampling(&curve, NATIVE_BEZIER_TOLERANCE, NativeAffine::IDENTITY, coarse.options()).expect("coarse");
        assert_eq!(first.outline.elements(), second.outline.elements());
    }

    #[test]
    fn stitch_preserves_edge_pixels_for_fractional_zoom() {
        // A pixel on the edge of one source tile must be the pixel beside the
        // next tile's first pixel. Independent display textures would read
        // transparent taps at that junction when filtered at 47% or 86% zoom.
        let make = |x: f32, color: u8| NativePreview { x, y: 0.0, scale: 1.0,
            pixels: Arc::new(Pixels { width: 512, height: 2, rgba: [color, 20, 30, 255].repeat(1024) }) };
        let result = stitch_native_tiles(vec![make(0.0, 80), make(512.0, 160)],
            TilePlan { x: 0, y: 0, width: 1024, height: 2 }).expect("stitch");
        assert_eq!(result.len(), 1);
        for y in 0..2usize {
            let px = &result[0].pixels.rgba;
            assert_eq!(px[(y * 1024 + 511) * 4], 80);
            assert_eq!(px[(y * 1024 + 512) * 4], 160);
            assert_eq!(px[(y * 1024 + 513) * 4], 160);
            assert_eq!(px[(y * 1024 + 511) * 4 + 3], 255);
            assert_eq!(px[(y * 1024 + 512) * 4 + 3], 255);
        }
    }
    #[test]
    fn debris_with_deferred_anchors_is_drawn_without_editing_curve_file() {
        let base = make_curve(&[(10.0, 10.0), (110.0, 10.0)]);
        let source = make_curve(&[(35.0, 15.0), (40.0, 30.0), (50.0, 15.0)]);
        let mut file = CurveFile::new(base.clone());
        file.curves.push(CurveRecord { id: NodeId(2), name: "source".into(), curve: source });
        file.debris.push(DebrisBinding { cutout: false, id: NodeId(3), name: "attachment".into(), base: NodeId(1),
            phases: vec![DebrisPhase { key: 0.0, source: NodeId(2), reference: base.path,
                bind_scale: 1.0, bind_offset: 0.0, bind_map: [0.0, 1.0], anchors: Vec::new(), signature: 0 }],
            blend: 0.0, scale: 1.0, offset: 0.0, map: [0.0, 1.0], display: DebrisDisplay::Normal });
        let mut object = fixture();
        object.curve_file = serde_json::to_value(&file).expect("debris JSON");
        let original = object.curve_file.clone();
        let result = render_previews(&object, &object.typed_curve_file().expect("typed fixture"), |_| None).expect("resolved Debris");
        assert!(!result.is_empty());
        assert_eq!(object.curve_file, original);
        let mut root_only = file;
        root_only.debris.clear();
        object.curve_file = serde_json::to_value(root_only).expect("root-only JSON");
        let root = render_previews(&object, &object.typed_curve_file().expect("typed fixture"), |_| None).expect("root-only rendering");
        let painted = |tiles: &[NativePreview]| tiles.iter().flat_map(|tile| tile.pixels.rgba.chunks_exact(4)).filter(|p| p[3] != 0).count();
        assert!(painted(&result) > painted(&root));
    }
    fn hidden_source_fixture(display: DebrisDisplay, fill_only: bool) -> (CurveFile, NativeNurbsObject) {
        let mut root = make_curve(&[(10.0, 10.0), (110.0, 10.0)]);
        root.visible = false; // Geometry-only Debris guide, not painted independently.
        let mut source = make_curve(&[(30.0, 35.0), (45.0, 55.0), (65.0, 35.0)]);
        source.visible = false; // VectorCraft hideSource=true.
        source.opacity = 0.65;
        if fill_only {
            source.appearance.fill = Paint::solid(Color::WHITE);
            source.appearance.stroke = StrokeStyle::new(Paint::None, 0.0);
        }
        let mut file = CurveFile::new(root.clone());
        file.curves.push(CurveRecord { id: NodeId(2), name: "hidden authored source".into(), curve: source });
        file.debris.push(DebrisBinding { cutout: false, id: NodeId(3), name: "derived".into(), base: NodeId(1),
            phases: vec![DebrisPhase { key: 0.0, source: NodeId(2), reference: root.path,
                bind_scale: 1.0, bind_offset: 0.0, bind_map: [0.0, 1.0], anchors: Vec::new(), signature: 0 }],
            blend: 0.0, scale: 1.0, offset: 0.0, map: [0.0, 1.0], display });
        let mut object = fixture();
        object.curve_file = serde_json::to_value(&file).expect("authored JSON");
        (file, object)
    }

    #[test]
    fn hidden_authored_source_is_visible_only_as_normal_debris_instance() {
        let (mut file, object) = hidden_source_fixture(DebrisDisplay::Normal, false);
        let authored = object.curve_file.clone();
        let mut cache = BTreeMap::new();
        let mut visiting = BTreeSet::new();
        let instance = resolve_curve(NodeId(3), &file, &mut cache, &mut visiting).expect("normal instance");
        assert!(instance.visible, "materialized instance must override source-only visibility");
        assert_eq!(instance.opacity, 0.65, "authored opacity remains independent of visibility");
        assert!(!file.curve(NodeId(2)).expect("source").visible);
        let previews = render_previews(&object, &file, |_| None).expect("debris raster");
        assert!(previews.iter().any(|tile| tile.pixels.rgba.chunks_exact(4).any(|pixel| pixel[3] > 0)));
        file.debris.clear();
        assert!(render_previews(&object, &file, |_| None).expect("hidden source only").is_empty(), "source-only records are not independently drawn");
        assert_eq!(object.curve_file, authored, "rendering must not mutate stored JSON");
    }

    #[test]
    fn independent_debris_color_invalidates_preview_cache_without_recoloring_source() {
        let (file, mut object) = hidden_source_fixture(DebrisDisplay::Normal, false);
        object.sampled_debris_colors.insert(3,[1.0,0.0,0.0,1.0]);
        let red = render_previews(&object,&file,|_|None).expect("red Debris");
        object.sampled_debris_colors.insert(3,[0.0,1.0,0.0,1.0]);
        let green = render_previews(&object,&file,|_|None).expect("green Debris");
        assert!(red.iter().any(|t|t.pixels.rgba.chunks_exact(4).any(|p|p[3]>32 && p[0]>p[1])));
        assert!(green.iter().any(|t|t.pixels.rgba.chunks_exact(4).any(|p|p[3]>32 && p[1]>p[0])));
        assert_eq!(object.typed_curve_file().expect("unchanged authored file"),file);
    }

    #[test]
    fn outline_of_hidden_fill_only_source_is_visible_and_mute_is_not() {
        let (outline, object) = hidden_source_fixture(DebrisDisplay::Outline, true);
        let out = render_previews(&object, &outline, |_| None).expect("outline");
        assert!(out.iter().any(|tile| tile.pixels.rgba.chunks_exact(4).any(|pixel| pixel[3] > 0)), "Outline needs its own stroke, even for fill-only sources");
        let (muted, object) = hidden_source_fixture(DebrisDisplay::Mute, true);
        assert!(render_previews(&object, &muted, |_| None).expect("mute").is_empty(), "mute must not produce artwork");
    }

    #[test]
    fn malformed_independent_debris_phase_does_not_erase_valid_debris() {
        let (mut file, object) = hidden_source_fixture(DebrisDisplay::Normal, false);
        let good = render_previews(&object, &file, |_| None).expect("valid Debris");
        let mut bad = file.debris[0].clone();
        bad.id = NodeId(4);
        bad.name = "invalid independent Debris".into();
        bad.phases[0].source = NodeId(999);
        file.debris.push(bad);
        let partial = render_previews(&object, &file, |_| None).expect("valid branch retained");
        let painted = |tiles: &[NativePreview]| tiles.iter().map(|tile| tile.pixels.rgba.chunks_exact(4).filter(|pixel| pixel[3] > 0).count()).sum::<usize>();
        assert_eq!(painted(&good), painted(&partial), "an invalid second binding must not discard the first");
    }

    #[test]
    fn source_only_hidden_raster_path_is_still_usable_as_geometry() {
        let mut curve = make_curve(&[(10.0, 20.0), (90.0, 20.0)]);
        curve.visible = false;
        curve.appearance = Appearance { fill: Paint::None, stroke: StrokeStyle::new(Paint::None, 0.0) }; // Geometry-only path.
        let file = CurveFile::new(curve);
        let mut object = fixture();
        object.representation = NativeRepresentation::RasterOnPath { curve: 1, bitmap: 47, width: 8 };
        let image = Arc::new(Pixels { width: 1, height: 1, rgba: vec![250, 80, 40, 255] });
        let previews = render_previews(&object, &file, |_| Some(image.clone())).expect("raster-on-path");
        assert!(previews.iter().any(|tile| tile.pixels.rgba.chunks_exact(4).any(|pixel| pixel[3] > 0)));
    }

    #[test]
    fn independent_preparation_failure_does_not_hide_valid_components() {
        let mut object = fixture();
        object.components = vec![
            crate::NativeComponent { id: 81, representation: NativeRepresentation::ColoredNurbs, opacity: 1.0, blend: NativeBlend::Normal },
            crate::NativeComponent { id: 82, representation: NativeRepresentation::RasterOnPath { curve: 1, bitmap: 999, width: 8 }, opacity: 1.0, blend: NativeBlend::Normal },
        ];
        let file = object.typed_curve_file().expect("valid root");
        let previews = render_previews(&object, &file, |_| None).expect("valid branch retained");
        assert!(!previews.is_empty());
    }

    #[test]
    fn shared_stage_and_export_display_lists_contain_native_pixels() {
        let mut document = crate::Document::default();
        let layer = document.timeline(0).layers[0].id;
        let object = fixture();
        let native_id = document.add_native_curve_file(NativeOwner::Layer(layer), "test".into(), object.curve_file.clone()).expect("import");
        let stage = crate::evaluate_scene(&document, 0, 0);
        let export = crate::evaluate_scene_camera(&document, 0, 0);
        assert!(!stage.left_out && !export.left_out);
        for list in [&stage, &export] { assert!(list.items.iter().any(|item| item.element.0 == native_id && item.image.is_some())); }
        assert_eq!(document.native_object(native_id).expect("native object").curve_file, object.curve_file);
    }
    #[test]
    fn symbol_definition_has_native_pixels_without_extra_layer() {
        let mut document = crate::Document::default();
        let symbol = crate::SymbolId(document.alloc_id());
        document.library.push(Arc::new(crate::Symbol { description: String::new(), usd: None,  id: symbol, name: "Root".into(), kind: Default::default(), linkage: None,
            scale_grid: None, scale_grid_kept: None, timeline: Default::default() }));
        let obj = fixture();
        let id = document.add_native_curve_file(NativeOwner::Symbol(symbol), "root".into(), obj.curve_file).expect("import");
        let view = crate::evaluate_timeline(&document, &document.library[0].timeline, 0);
        assert!(view.items.iter().any(|item| item.element.0 == id && item.image.is_some()));
    }
    #[test]
    fn hidden_object_never_allocates_tiles() {
        let mut object = fixture();
        object.visible = false;
        assert!(render_previews(&object, &object.typed_curve_file().expect("typed fixture"), |_| None).expect("hidden rendering").is_empty());
    }
}

#[cfg(test)]
mod view_tests {
    use super::*;
    use crate::{NativeOwner, NativePlacement, LayerId};
    use anicraft_geom::Affine;
    use craft_nurbs::{ControlPoint, CurveRecord, NurbsPath, model::{Curve, Appearance, StrokeStyle}};
    use std::collections::BTreeMap;
    fn closed_curve(cx: f64, cy: f64, radius: f64) -> Curve {
        let controls = (0..8).map(|i| {
            let t = i as f64 * std::f64::consts::TAU / 8.0;
            ControlPoint::new(Point::new(cx + radius * t.cos(), cy + radius * t.sin()), 1.0)
        }).collect();
        Curve { path: NurbsPath::with_topology(controls, Vec::new(), true).expect("periodic"),
            xf: NativeAffine::IDENTITY, appearance: Appearance { fill: Paint::solid(Color::WHITE), stroke: StrokeStyle::new(Paint::None, 0.0) },
            colored: None, opacity: 1.0, visible: true }
    }
    fn object(file: CurveFile, representation: NativeRepresentation) -> NativeNurbsObject {
        NativeNurbsObject { id: 5, owner: NativeOwner::Layer(LayerId(3)), keyed: false, visible: true,
            transform: Affine::IDENTITY, opacity: 1.0, sampling: NativeSampling::default(), placement: NativePlacement::AboveTimeline, stack_position: None,
            curve_file: serde_json::to_value(file).expect("serialize"), frame_curve_files: BTreeMap::new(), tracks: Vec::new(),
            instance_overrides: BTreeMap::new(), anchors: Vec::new(), representation, components: Vec::new(), inactive_colored: BTreeMap::new(), sampled_debris_colors: BTreeMap::new(), region_styles: BTreeMap::new(), sampled_region_style: None }
    }
    fn alpha_at(tiles: &[NativePreview], x: i32, y: i32) -> u8 {
        for tile in tiles {
            let local_x = x - tile.x as i32;
            let local_y = y - tile.y as i32;
            if local_x >= 0 && local_y >= 0 && local_x < tile.pixels.width as i32 && local_y < tile.pixels.height as i32 {
                return tile.pixels.rgba[((local_y as usize * tile.pixels.width as usize + local_x as usize) * 4) + 3];
            }
        }
        0
    }

    #[test]
    fn zoomed_native_preview_has_more_pixels_without_changing_authored_stage_coordinates() {
        let file = CurveFile::new(closed_curve(90.0, 80.0, 25.0));
        let original = object(file.clone(), NativeRepresentation::ColoredNurbs);
        let one = render_previews(&original, &file, |_| None).expect("native 1:1 preview");
        let zoomed = with_native_display_scale(2.0, || render_previews(&original, &file, |_| None)).expect("native 2:1 preview");
        assert_eq!(one.len(), 1);
        assert_eq!(zoomed.len(), 1);
        assert!(zoomed[0].pixels.width > one[0].pixels.width, "zoom changes source sampling, not only the Stage texture size");
        assert!(zoomed[0].pixels.height > one[0].pixels.height);
        assert!((zoomed[0].x - one[0].x).abs() < 3.0 && (zoomed[0].y - one[0].y).abs() < 3.0);
        assert_eq!(zoomed[0].scale, 2.0);
        let restored = render_previews(&original, &file, |_| None).expect("scale restored");
        assert_eq!(restored[0].scale, 1.0, "zoom must not leak into export or another worker job");
        assert_eq!(original.curve_file, object(file, NativeRepresentation::ColoredNurbs).curve_file,
            "the authored file must not change when Zoom changes");
    }

    #[test]
    fn closed_pasted_nurbs_is_an_actual_hole_in_parent_fill() {
        let mut outer = closed_curve(100.0, 100.0, 70.0);
        let child = closed_curve(100.0, 100.0, 18.0);
        outer.path = outer.path.paste_closed_curve(child.path, "inner hole".into(), craft_nurbs::PasteMode::Normalized, 1.0)
            .expect("closed paste");
        assert!(outer.path.has_closed_pastes(), "pasted closed topology must survive in the CurveFile");
        let file = CurveFile::new(outer);
        let original = file.clone();
        let tiles = render_previews(&object(file.clone(), NativeRepresentation::ColoredNurbs), &file, |_| None).expect("rasterize hole");
        assert_eq!(alpha_at(&tiles, 100, 100), 0, "center of pasted loop is transparent");
        assert!(alpha_at(&tiles, 143, 100) > 0, "parent fill outside the hole remains opaque");
        assert_eq!(file, original, "render must never rewrite the authored paste or anchors");
    }

    #[test]
    fn authored_curve_transform_and_native_object_placement_are_separate() {
        let source = closed_curve(100.0, 100.0, 36.0);
        let baseline = CurveFile::new(source.clone());
        let before = render_previews(&object(baseline.clone(), NativeRepresentation::ColoredNurbs), &baseline, |_| None)
            .expect("baseline");
        let mut moved = source;
        moved.xf = NativeAffine::translate((38.0, 21.0));
        let file = CurveFile::new(moved);
        let mut instance = object(file.clone(), NativeRepresentation::ColoredNurbs);
        let after = render_previews(&instance, &file, |_| None).expect("curve transform");
        assert_eq!(after[0].x - before[0].x, 38.0, "authored CurveFile affine moves the raster geometry");
        assert_eq!(after[0].y - before[0].y, 21.0);
        // Rotation makes the composition order observable; two translations alone would commute.
        instance.transform = Affine::translate(12.0, 45.0).mul(&Affine::rotate(0.35));
        let placed = render_previews(&instance, &file, |_| None).expect("native object placement");
        assert_eq!((placed[0].x, placed[0].y), (after[0].x, after[0].y),
            "outer AniCraft transform is applied by the DisplayList, not baked twice into its pixels");
        let mut doc = crate::Document::default();
        let layer = doc.timeline(0).layers[0].id;
        let native = doc.add_native_curve_file(NativeOwner::Layer(layer), "transformed".into(), serde_json::to_value(file).unwrap()).unwrap();
        std::sync::Arc::make_mut(&mut doc.native_objects).iter_mut().find(|obj| obj.id == native).unwrap().transform = instance.transform;
        let stage = crate::evaluate_scene(&doc, 0, 0);
        let item = stage.items.iter().find(|item| item.element.0 == native && item.image.is_some()).expect("stage native item");
        let local_sample = anicraft_geom::Vec2::new(138.0, 121.0); // Authored point (100,100) plus source affine.
        let expected = instance.transform.apply(local_sample);
        let actual = item.transform.apply(local_sample);
        assert!((actual.x - expected.x).abs() < 0.01 && (actual.y - expected.y).abs() < 0.01,
            "DisplayList must apply object rotation/translation after the CurveFile affine");
    }

    #[test]
    fn periodic_geometry_remains_available_with_hidden_paint_and_stroke() {
        let mut curve = closed_curve(60.0, 60.0, 25.0);
        curve.visible = false;
        curve.appearance.fill = Paint::None;
        curve.appearance.stroke = StrokeStyle::new(Paint::None, 0.0);
        let samples = curve.path.sample_by_length(curve.xf, NativeSampling::default().options()).expect("geometry-only centerline");
        assert!(samples.len() > 3);
        assert!(samples.iter().all(|sample| sample.point.x.is_finite() && sample.point.y.is_finite()));
        let file = CurveFile::new(curve);
        assert!(render_previews(&object(file.clone(), NativeRepresentation::ColoredNurbs), &file, |_| None).expect("hidden artwork").is_empty());
    }

    #[test]
    fn native_region_is_live_and_keeps_source_curves_unchanged() {
        let mut file = CurveFile::new(closed_curve(70.0, 70.0, 50.0));
        file.curves.push(CurveRecord { id: NodeId(2), name: "inner".into(), curve: closed_curve(70.0, 70.0, 15.0) });
        let original = serde_json::to_value(&file).expect("serialize");
        let obj = object(file.clone(), NativeRepresentation::Region { outer: 1, inner: 2 });
        let tiles = render_previews(&obj, &file, |_| None).expect("region tiles");
        assert!(tiles.iter().any(|p| p.pixels.rgba.chunks_exact(4).any(|px| px[3] > 0)));
        assert_eq!(obj.curve_file, original);
    }
    #[test]
    fn region_bitmap_fill_preserves_alpha_and_tracks_resolution() {
        let mut file=CurveFile::new(closed_curve(70.0,70.0,50.0));
        file.curves.push(CurveRecord {id:NodeId(2),name:"inner".into(),curve:closed_curve(70.0,70.0,15.0)});
        let mut o=object(file.clone(),NativeRepresentation::Region {outer:1,inner:2});
        let mut style=crate::native_nurbs::NativeRegionStyle::new(Paint::solid(Color::WHITE));
        style.bitmap=Some(8); o.region_styles.insert(1,style);
        let image=Arc::new(Pixels {width:1,height:1,rgba:vec![255,0,0,128]});
        let tiles=render_previews(&o,&file,|id| (id==8).then(||image.clone())).unwrap();
        let center=raster_rgba(&tiles,70,70);
        assert!(center[0]>240 && center[1]<5 && (126..=129).contains(&center[3]));
        let zoom=with_native_display_scale(2.0,||render_previews(&o,&file,|_|Some(image.clone()))).unwrap();
        assert!(zoom.iter().map(|t|u64::from(t.pixels.width)*u64::from(t.pixels.height)).sum::<u64>()>tiles.iter().map(|t|u64::from(t.pixels.width)*u64::from(t.pixels.height)).sum::<u64>());
    }
    #[test]
    fn separate_bitmap_resources_are_looked_up_per_component() {
        let file = CurveFile::new(Curve { path: NurbsPath::from_controls(vec![
            ControlPoint::new(Point::new(1.0, 10.0), 1.0), ControlPoint::new(Point::new(32.0, 10.0), 1.0)]).expect("path"),
            xf: NativeAffine::IDENTITY, appearance: Appearance::default(), colored: None, opacity: 1.0, visible: true });
        let mut obj = object(file.clone(), NativeRepresentation::ColoredNurbs);
        obj.components.push(crate::NativeComponent { id: 81, representation: NativeRepresentation::RasterOnPath { curve: 1, bitmap: 4, width: 8 }, opacity: 1.0, blend: NativeBlend::Normal });
        obj.components.push(crate::NativeComponent { id: 82, representation: NativeRepresentation::RasterOnPath { curve: 1, bitmap: 5, width: 8 }, opacity: 0.7, blend: NativeBlend::Screen });
        let pixels = Arc::new(Pixels { width: 2, height: 2, rgba: vec![255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255] });
        let mut looked_up = Vec::new();
        let tiles = render_previews(&obj, &file, |id| { looked_up.push(id); Some(pixels.clone()) }).expect("composed bitmap paths");
        assert_eq!(looked_up, vec![4, 5]);
        assert!(!tiles.is_empty());
    }
    fn raster_alpha(tiles: &[NativePreview], x: i32, y: i32) -> u8 {
        for tile in tiles {
            let tx = x - tile.x as i32;
            let ty = y - tile.y as i32;
            if tx >= 0 && ty >= 0 && tx < tile.pixels.width as i32 && ty < tile.pixels.height as i32 {
                return tile.pixels.rgba[((ty as usize * tile.pixels.width as usize) + tx as usize) * 4 + 3];
            }
        }
        0
    }

    fn raster_rgba(tiles: &[NativePreview], x: i32, y: i32) -> [u8; 4] {
        for tile in tiles {
            let tx = x - tile.x as i32;
            let ty = y - tile.y as i32;
            if tx >= 0 && ty >= 0 && tx < tile.pixels.width as i32 && ty < tile.pixels.height as i32 {
                let at = ((ty as usize * tile.pixels.width as usize) + tx as usize) * 4;
                return tile.pixels.rgba[at..at + 4].try_into().expect("rgba");
            }
        }
        [0; 4]
    }

    fn raster_fixture(stroke_width: f64, cap: craft_nurbs::LineCap) -> (CurveFile, NativeNurbsObject, Arc<Pixels>) {
        let mut stroke = StrokeStyle::new(Paint::solid(Color::WHITE), stroke_width);
        stroke.cap = cap;
        let file = CurveFile::new(Curve { path: NurbsPath::from_controls(vec![
            ControlPoint::new(Point::new(10.0, 20.0), 1.0), ControlPoint::new(Point::new(90.0, 20.0), 1.0)]).expect("open path"),
            xf: NativeAffine::IDENTITY, appearance: Appearance { fill: Paint::None, stroke },
            colored: None, opacity: 1.0, visible: true });
        let obj = object(file.clone(), NativeRepresentation::RasterOnPath { curve: 1, bitmap: 17, width: 120 });
        let image = Arc::new(Pixels { width: 2, height: 2, rgba: vec![255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255] });
        (file, obj, image)
    }

    #[test]
    fn raster_on_path_uses_authored_stroke_width_not_source_bitmap_height() {
        let (file, obj, image) = raster_fixture(6.0, craft_nurbs::LineCap::Butt);
        let tiles = render_previews(&obj, &file, |_| Some(image.clone())).expect("render path");
        assert!(raster_alpha(&tiles, 50, 20) > 0);
        assert_eq!(raster_alpha(&tiles, 50, 29), 0, "must not create a 120px ribbon");
    }

    #[test]
    fn raster_on_path_clips_tangent_extensions_even_when_stroke_cap_is_round() {
        let (file, obj, image) = raster_fixture(12.0, craft_nurbs::LineCap::Round);
        let tiles = render_previews(&obj, &file, |_| Some(image.clone())).expect("render path");
        assert!(raster_alpha(&tiles, 50, 20) > 0);
        assert_eq!(raster_alpha(&tiles, 7, 20), 0, "source texture may not extend before start");
        assert_eq!(raster_alpha(&tiles, 93, 20), 0, "source texture may not extend beyond end");
    }

    #[test]
    fn moving_only_the_native_object_reuses_the_identical_derived_raster() {
        let (file, mut obj, image) = raster_fixture(8.0, craft_nurbs::LineCap::Butt);
        let first = render_previews(&obj, &file, |_| Some(image.clone())).expect("first preview");
        obj.transform = Affine::translate(200.0, -40.0);
        let second = render_previews(&obj, &file, |_| Some(image.clone())).expect("same geometry after move");
        assert!(!first.is_empty() && !second.is_empty());
        assert!(Arc::ptr_eq(&first[0].pixels, &second[0].pixels), "moving a native instance must not recompute raster tiles");
    }

    #[test]
    fn raster_on_path_is_tinted_by_interpolated_curve_colors() {
        let mut curve = Curve { path: NurbsPath::from_controls(vec![
            ControlPoint::new(Point::new(0.0, 10.0), 1.0), ControlPoint::new(Point::new(30.0, 10.0), 1.0)]).expect("path"),
            xf: NativeAffine::IDENTITY,
            appearance: Appearance { fill: Paint::None, stroke: StrokeStyle::new(Paint::solid(Color::WHITE), 8.0) },
            colored: Some(craft_nurbs::colored::ColorStroke::default()), opacity: 1.0, visible: true };
        let mut first = curve.path.controls()[0];
        first.color = [1.0, 0.0, 0.0, 1.0];
        curve.path = curve.path.set_control(0, first).expect("left color");
        let mut second = curve.path.controls()[1];
        second.color = [0.0, 1.0, 0.0, 1.0];
        curve.path = curve.path.set_control(1, second).expect("right color");
        let file = CurveFile::new(curve);
        let obj = object(file.clone(), NativeRepresentation::RasterOnPath { curve: 1, bitmap: 4, width: 8 });
        let pixels = Arc::new(Pixels { width: 1, height: 1, rgba: vec![255, 255, 255, 255] });
        let tiles = render_previews(&obj, &file, |_| Some(pixels.clone())).expect("warped tiles");
        let left = raster_rgba(&tiles, 4, 10);
        let right = raster_rgba(&tiles, 26, 10);
        assert!(left[0] > left[1], "left side must keep the red vertex tint: {left:?}");
        assert!(right[1] > right[0], "right side must keep the green vertex tint: {right:?}");
        assert!(left[3] > 0 && right[3] > 0);
    }

    #[test]
    fn raster_on_path_samples_anicraft_straight_rgba_bitmap() {
        let file = CurveFile::new(Curve { path: NurbsPath::from_controls(vec![
            ControlPoint::new(Point::new(0.0, 10.0), 1.0), ControlPoint::new(Point::new(30.0, 10.0), 1.0)]).expect("path"),
            xf: NativeAffine::IDENTITY, appearance: Appearance::default(), colored: None, opacity: 1.0, visible: true });
        let obj = object(file.clone(), NativeRepresentation::RasterOnPath { curve: 1, bitmap: 4, width: 8 });
        let pixels = Arc::new(Pixels { width: 2, height: 2, rgba: vec![255, 0, 0, 255, 0, 0, 255, 255, 255, 0, 0, 255, 0, 0, 255, 255] });
        let tiles = render_previews(&obj, &file, |_| Some(pixels.clone())).expect("warped tiles");
        assert!(tiles.iter().any(|p| p.pixels.rgba.chunks_exact(4).any(|px| px[3] > 0)));
        assert_eq!(obj.curve_file, serde_json::to_value(file).expect("same authored curves"));
    }
}
