//! Background rendering of stage tiles and frames, with a memory-bounded cache.
//!
//! The stage is drawn from **tiles** (ADR 0007): fixed-size pieces of the stage at a zoom level,
//! each a [`FrameJob`]. The UI asks for the tiles it needs as one **batch**. The worker takes the
//! whole batch, evaluates the scene **once per (state, frame, onion)** (the job's `scene`), and
//! renders ordinary tiles in parallel. Embedded FX use a shared ROI pool and small groups of
//! presentations of one native Stage raster. Newer batches replace older pending ones, so a
//! drag or a fast pan never builds a backlog. Jobs carry a `Document` clone, which is O(layers)
//! thanks to structural sharing. Keys hash the document *state id*, so undoing back to a state
//! already rendered is a cache hit.
//!
//! The CPU oracle draws by default. A [`Rasterizer`] (the GPU stage, ADR 0019) can take over;
//! whatever it hands back (content it doesn't draw yet, or a failed device) the oracle draws, so
//! the picture is always complete. Keys include which rasterizer drew them. A rasterizer may
//! keep its pictures on the GPU ([`Raster::Native`], ADR 0029): the cache then holds them, under
//! a budget of their own, and only the shell knows what they are.
//!
//! **What the cache keeps (ADR 0132).** Every picture belongs to a *picture set*: one document
//! state at one scale ([`set_key`]). The stage says which set it shows
//! ([`RenderService::show`]); the cache keeps that set and the one shown before it, and lets the
//! others go at once. A drag makes a new state on every pointer move and a zoom gesture a new
//! scale on every frame: their pictures can never be asked for again, so memory follows what is
//! on screen and the frames played, not how long the document has been edited. The byte budgets
//! still bound the sets that are kept.
//!
//! **Order of work.** What the screen needs is drawn before any look-ahead, in batches of its
//! own, so a visible tile never waits for a tile nobody sees yet.
//!
//! **Without a render thread** (the browser, ADR 0036) a request draws on the caller's thread.
//! [`RenderService::request_batch_within`] stops after a time budget, so moving around the stage
//! costs a bounded part of each frame and the rest arrives over the next frames.

use crate::editing::Front;
use crate::history::StateId;
use crate::onion::OnionSkin;
use anicraft_doc::{DisplayList, Document, evaluate_scene, evaluate_scene_camera};
use anicraft_render::{Pixmap, RenderStats, View, render};
use anicraft_geom::{Affine, Vec2};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use web_time::Instant;

/// One image to render: a whole frame or one stage tile.
#[derive(Clone)]
pub struct FrameJob {
    pub key: u64,
    /// Which rasterizer the key was made for (0: the CPU oracle); see [`RenderService::job`].
    pub raster: u64,
    /// The picture set the image belongs to ([`set_key`]): the cache keeps the newest sets.
    pub set: u64,
    /// Identity of the evaluated scene (`scene_key`): tiles of one frame share it.
    pub scene: u64,
    pub doc: Document,
    pub frame: u32,
    pub view: View,
    /// Onion skin or Edit Multiple Frames (ADR 0047); `None`: the frame alone.
    pub onion: Option<OnionSkin>,
    /// Seen through the scene's camera (View › Preview Through Camera, ADR 0027): what the
    /// movie shows, rather than the stage as edited.
    pub camera: bool,
    /// View-only global bypass controls; do not affect export or Document.
    pub preview_motion_blur: bool,
    pub preview_fx: bool,
    /// Native object raster resolution relative to authored local pixels. Export is 1:1.
    pub native_scale: f32,
    /// A symbol open in place, in front of the picture (ADR 0045): onion skin composes its own
    /// frames (ADR 0051). Set with [`FrameJob::inside`].
    pub front: Option<Arc<Front>>,
    /// The reference videos' pictures for this frame (ADR 0116): the stage's alone, never an
    /// export's. Set with [`FrameJob::with_reference`].
    pub reference: Option<Arc<Vec<crate::video::RefFrame>>>,
}

impl FrameJob {
    /// Embedded graphs already split their native raster into CORE-R18 ROI bands.
    pub fn uses_composecraft_fx(&self) -> bool {
        let (scene, _) = self.doc.locate(self.frame);
        // Referenced scenes are already flattened to cached native-resolution
        // bitmaps. Their host instances must use ordinary parallel tiles, not
        // force a new full-Stage ComposeCraft raster after every unrelated edit.
        self.preview_fx && anicraft_render::scene_uses_composecraft_fx(&self.doc, scene)
    }

    /// Stage-only: reevaluate Native NURBS at the presented pixel density.
    /// Its scene key must change even though ordinary vector geometry is identical.
    pub fn with_native_scale(mut self, scale: f32) -> FrameJob {
        let scale = if scale.is_finite() { scale.clamp(1.0, 8.0) } else { 1.0 };
        if scale.to_bits() != self.native_scale.to_bits() {
            let mix = |k: u64| {
                let mut h = std::collections::hash_map::DefaultHasher::new();
                (k, "native-scale", scale.to_bits()).hash(&mut h);
                h.finish()
            };
            self.scene = mix(self.scene);
            self.key = mix(self.key);
        }
        self.native_scale = scale;
        self
    }

    pub fn preview_effects(mut self, motion_blur: bool, fx: bool) -> FrameJob {
        if !motion_blur || !fx {
            let mix = |k: u64| {
                let mut h = std::collections::hash_map::DefaultHasher::new();
                (k, "preview_effects", motion_blur, fx).hash(&mut h);
                h.finish()
            };
            self.key = mix(self.key);
            self.scene = mix(self.scene);
        }
        self.preview_motion_blur = motion_blur;
        self.preview_fx = fx;
        self
    }

    /// The same job with the reference videos' pictures `frames` under the artwork, keyed
    /// apart by which pictures they are.
    pub fn with_reference(mut self, frames: Option<Arc<Vec<crate::video::RefFrame>>>) -> FrameJob {
        if let Some(f) = frames.filter(|f| !f.is_empty()) {
            let mix = |k: u64| {
                let mut h = std::collections::hash_map::DefaultHasher::new();
                (k, "video").hash(&mut h);
                for r in f.iter() {
                    (r.element.0, r.serial).hash(&mut h);
                }
                h.finish()
            };
            self.key = mix(self.key);
            self.scene = mix(self.scene);
            self.reference = Some(f);
        }
        self
    }

    /// The same job seen through the scene's camera (`on`), keyed apart from the plain one.
    pub fn through_camera(mut self, on: bool) -> FrameJob {
        if on && !self.camera {
            let mix = |k: u64| {
                let mut h = std::collections::hash_map::DefaultHasher::new();
                (k, "camera").hash(&mut h);
                h.finish()
            };
            self.key = mix(self.key);
            self.scene = mix(self.scene);
            self.camera = true;
        }
        self
    }

    /// The same job for a stage picture whose top layer is the open symbol `front` (from
    /// [`crate::editing::StagePicture::front`]): onion skin and Edit Multiple Frames then compose
    /// the symbol's frames, not the picture's one frame. Keyed apart from the plain job.
    pub fn inside(mut self, front: Option<Arc<Front>>) -> FrameJob {
        if let Some(f) = front {
            if self.onion.is_some() {
                let mix = |k: u64| {
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    (k, "front", f.layer.0).hash(&mut h);
                    h.finish()
                };
                self.key = mix(self.key);
                self.scene = mix(self.scene);
            }
            self.front = Some(f);
        }
        self
    }

    /// What the job draws: its frame with what its onion settings add (ADR 0047), on the open
    /// symbol's own timeline when there is one (ADR 0051).
    pub fn display_list(&self) -> DisplayList {
        // Native preview quality is allowed to rise with Stage zoom, but the evaluation
        // still has a hard shared bitmap budget. An oversized preview sets `left_out`;
        // caching that partial scene would make the *artwork* vanish while bones and
        // other tool overlays remain visible. Retry at progressively lower raster
        // density instead. This changes only ephemeral preview pixels, not exported
        // images, authored curves, or any frame-to-frame animation state.
        if self.native_scale <= 1.0 || self.doc.native_objects.is_empty() {
            return anicraft_doc::with_native_display_scale(self.native_scale, || self.display_list_unscaled());
        }
        native_preview_with_fallback(self.native_scale, |scale| {
            anicraft_doc::with_native_display_scale(scale, || self.display_list_unscaled())
        })
    }

    fn display_list_unscaled(&self) -> DisplayList {
        let onion = self.onion.as_ref().filter(|o| o.shows());
        let mut dl = match (&self.front, onion) {
            (Some(front), Some(skin)) => display_list_inside(&self.doc, self.frame, front, skin),
            _ => display_list_for(&self.doc, self.frame, self.onion.as_ref(), self.camera),
        };
        if let Some(frames) = &self.reference {
            crate::video::fill(&mut dl, frames);
        }
        if !self.preview_fx {
            for group in &mut dl.groups { group.filters = Arc::from(Vec::new()); }
        }
        dl
    }
}

/// Keep the authored scene visible when increasing preview resolution would exceed
/// the shared native-image work limit. Never retry 1:1/export evaluation: at that
/// scale a `left_out` result is a genuine document/budget error to report.
fn native_preview_with_fallback(mut scale: f32, mut evaluate: impl FnMut(f32) -> DisplayList) -> DisplayList {
    loop {
        let picture = evaluate(scale);
        if !picture.left_out || scale <= 1.0 { return picture; }
        // The extra work at high zoom is quadratic in raster density. Halving the
        // density gives the next try roughly four times the pixel headroom.
        scale = (scale * 0.5).max(1.0);
    }
}

/// A stage picture's frame with the open symbol in front composed by `skin`: the timelines around
/// it as they are, then the symbol's frames, each layer's onion frames under its artwork. With
/// onion skin on (not Edit Multiple Frames), the timeline the symbol was opened from shows its
/// own onion frames too, dimmed with it (ADR 0061).
pub fn display_list_inside(doc: &Document, frame: u32, front: &Front, skin: &OnionSkin) -> DisplayList {
    let (scene, local) = doc.locate(frame);
    let tl = &front.timeline;
    let parent = front.parent.as_ref().filter(|_| skin.ghosts && !skin.edit_multiple);
    let mut dl = DisplayList::default();
    // Back to front: the picture's layers from the bottom up, each its own timeline.
    for l in doc.timeline(scene).layers.iter().rev() {
        if l.id == front.layer {
            dl.append(crate::onion::compose_timeline(tl, front.frame, Some(skin), |f| anicraft_doc::evaluate_timeline_at(doc, tl, f, front.at)));
        } else if let Some(p) = parent.filter(|p| p.layer == l.id) {
            dl.append(parent_onion(doc, p, front, skin));
        } else {
            dl.append(anicraft_doc::evaluate_timeline(doc, &anicraft_doc::Timeline { layers: vec![l.clone()] }, local));
        }
    }
    dl
}

/// The timeline around an open symbol with its onion frames, all at its dim opacity. Markers that
/// follow the playhead reach as many frames from the parent's frame; anchored ones (which name
/// the symbol's frames) as far as they reach from the symbol's playhead.
fn parent_onion(doc: &Document, p: &crate::editing::Around, front: &Front, skin: &OnionSkin) -> DisplayList {
    let mut own = *skin;
    if skin.anchored() {
        let (first, last) = skin.range(front.frame, front.timeline.frame_count());
        own.markers = crate::onion::Markers::Relative { before: front.frame.saturating_sub(first), after: last.saturating_sub(front.frame) };
    }
    let composed = crate::onion::compose_timeline(&p.timeline, p.frame, Some(&own), |f| anicraft_doc::evaluate_timeline_at(doc, &p.timeline, f, p.at));
    // It fades as one, as the dimmed instance it replaces does: everything in a group at `dim`.
    let alpha = if p.dim.is_finite() { p.dim.clamp(0.0, 1.0) } else { 1.0 };
    let mut dl = DisplayList::default();
    dl.groups.push(anicraft_doc::Group { parent: None, alpha, blend: Default::default(), filters: Arc::from(Vec::new()), clip: None });
    dl.append(composed);
    for g in dl.groups.iter_mut().skip(1) {
        g.parent = Some(g.parent.unwrap_or(0));
    }
    for it in dl.items.iter_mut().filter(|i| i.masks.is_none()) {
        it.group = Some(it.group.unwrap_or(0));
    }
    dl
}

/// A finished image: premultiplied RGBA8, ready for a texture upload, or (`native`) an image
/// already on the GPU.
pub struct FrameImage {
    pub key: u64,
    /// The picture set it belongs to ([`set_key`]).
    pub set: u64,
    pub frame: u32,
    pub width: u32,
    pub height: u32,
    /// Empty when the picture is [`FrameImage::native`].
    pub rgba_premul: Vec<u8>,
    /// The rasterizer's own GPU image (ADR 0029), shown as it is; `None` for bytes.
    pub native: Option<NativeImage>,
    pub ms: f32,
    pub stats: RenderStats,
    pub error: Option<String>,
    /// Drawn by the rasterizer rather than the CPU oracle.
    pub gpu: bool,
    /// Why the oracle drew it although a rasterizer is set (for example "masks").
    pub fallback: Option<String>,
}

/// A picture a rasterizer keeps on the GPU. The engine stays GPU-free: only the shell, which
/// set the rasterizer, knows the concrete type (and how to show it).
pub type NativeImage = Arc<dyn std::any::Any + Send + Sync>;

/// What a [`Rasterizer`] drew.
pub enum Raster {
    /// Premultiplied RGBA8 bytes, `width × height × 4` of them.
    Premul8(Vec<u8>),
    /// A `width × height` picture on the GPU (no bytes on the CPU).
    Native { image: NativeImage, width: u32, height: u32 },
}

/// Draws a display list in place of the CPU oracle, or says why it can't (then the oracle
/// draws it).
pub type Rasterizer = Arc<dyn Fn(&FrameJob, &DisplayList, &View) -> Result<(Raster, RenderStats), String> + Send + Sync>;

/// What onion settings add to a key: nothing when they show nothing.
fn onion_key(onion: Option<&OnionSkin>) -> u64 {
    onion.filter(|o| o.shows()).map_or(0, OnionSkin::key)
}

/// Identity of an evaluated scene: the display list depends on these and nothing else.
pub fn scene_key(state: StateId, frame: u32, onion: Option<&OnionSkin>) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (state, frame, onion_key(onion)).hash(&mut h);
    h.finish()
}

/// Identity of a **picture set** (ADR 0132): every picture of document state `state` at `view`'s
/// scale and turn, whatever the frame, the tile or the overlays. Where the view is doesn't
/// count, so every tile of a stage view is in one set, and so are the frames played at it.
pub fn set_key(state: StateId, view: &View) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (state, "set").hash(&mut h);
    for v in view.transform.m.iter().take(4) {
        v.to_bits().hash(&mut h);
    }
    h.finish()
}

/// Cache key for a scene seen through a view (a frame or a tile).
pub fn frame_key(state: StateId, frame: u32, view: &View, onion: Option<&OnionSkin>) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    state.hash(&mut h);
    frame.hash(&mut h);
    for v in view.transform.m {
        v.to_bits().hash(&mut h);
    }
    view.width.hash(&mut h);
    view.height.hash(&mut h);
    if let Some(bg) = view.background {
        [bg.r, bg.g, bg.b, bg.a].map(f32::to_bits).hash(&mut h);
    }
    onion_key(onion).hash(&mut h);
    h.finish()
}

/// An identical rendered picture can serve multiple frames only when *every* visible
/// layer is a truly static hold. A single held layer does not make the composed
/// frame static: other layers may animate independently. Conservative exclusions
/// include animated symbols, cameras, FX, rigs, native geometry and video.
/// Return the first frame of the common unchanging interval, in movie time.
pub fn static_hold_source(doc: &Document, frame: u32) -> Option<u32> {
    use anicraft_doc::{ElementKind, LayerKind};
    if !doc.resolved_scene_sources.is_empty() { return None; }
    let (scene, local) = doc.locate(frame);
    let mut start = 0u32;
    let mut end = u32::MAX;
    let mut artwork = false;
    for layer in &doc.timeline(scene).layers {
        if matches!(layer.kind, LayerKind::Camera) { return None; }
        if !layer.visible || layer.editor_only || matches!(layer.kind, LayerKind::Folder | LayerKind::Guide) { continue; }
        if !matches!(layer.kind, LayerKind::Normal | LayerKind::Mask)
            || layer.video.is_some() || layer.motion_blur.enabled || !layer.fx_stack.is_empty()
            || layer.layer_rig.is_some() || layer.armature.is_some() || layer.rig_parent.is_some()
            || !layer.depth_keys.is_empty() { return None; }
        // Legacy unkeyed native artwork may not appear in Keyframe.native_ids.
        // Exclude its layer, but do not disable aliases in unrelated scenes.
        if doc.native_objects_iter().any(|obj| !obj.keyed && obj.owner == anicraft_doc::NativeOwner::Layer(layer.id)) { return None; }
        if layer.keyframes.is_empty() { continue; }
        let key = layer.keyframe_at(local)?;
        if key.motion.is_some() || key.tween.is_some() || !key.pose.is_empty() || !key.native_ids.is_empty()
            || key.elements.iter().any(|e| !matches!(&e.kind, ElementKind::Shape(_))) { return None; }
        start = start.max(key.start);
        end = end.min(key.end());
        artwork = true;
    }
    (artwork && end > start.saturating_add(1) && local >= start && local < end)
        .then(|| doc.scene_start(scene).saturating_add(start))
}

/// A job whose `scene` is derived from the same inputs as its key.
pub fn make_job(state: StateId, doc: &Document, frame: u32, view: View, onion: Option<&OnionSkin>) -> FrameJob {
    let onion = onion.filter(|o| o.shows()).copied();
    let source = if onion.is_none() { static_hold_source(doc, frame).unwrap_or(frame) } else { frame };
    FrameJob { key: frame_key(state, source, &view, onion.as_ref()), raster: 0, set: set_key(state, &view), scene: scene_key(state, source, onion.as_ref()), doc: doc.clone(), frame, view, onion, camera: false, front: None, reference: None, preview_motion_blur: true, preview_fx: true, native_scale: 1.0 }
}

/// A job for rasterizer `raster` (from [`RenderService::raster_id`]; 0 is the CPU oracle, and
/// gives [`make_job`]'s key), keyed apart from other rasterizers' pictures.
pub fn make_job_for(raster: u64, state: StateId, doc: &Document, frame: u32, view: View, onion: Option<&OnionSkin>) -> FrameJob {
    let mut j = make_job(state, doc, frame, view, onion);
    if raster != 0 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (j.key, raster).hash(&mut h);
        j.key = h.finish();
        j.raster = raster;
    }
    j
}

/// Movie frame `frame`'s display list, with what `onion` adds underneath (onion frames or Edit
/// Multiple Frames' keyframes, ADR 0047), taken from the same scene only.
pub fn display_list_with_onion(doc: &Document, frame: u32, onion: Option<&OnionSkin>) -> DisplayList {
    display_list_for(doc, frame, onion, false)
}

/// [`display_list_with_onion`], seen through the scene's camera when `camera` (ADR 0027).
pub fn display_list_for(doc: &Document, frame: u32, onion: Option<&OnionSkin>, camera: bool) -> DisplayList {
    let (scene, local) = doc.locate(frame);
    crate::onion::compose(doc, scene, local, onion, |scene, f| if camera { evaluate_scene_camera(doc, scene, f) } else { evaluate_scene(doc, scene, f) })
}

/// Renders a job against an already evaluated scene, on the CPU oracle.
pub fn render_job_with(job: &FrameJob, dl: &DisplayList) -> FrameImage {
    render_job_by(job, dl, None)
}

/// An invalid embedded composition must never hide unrelated Stage artwork.
/// This recovery is preview-only: export keeps the strict error contract and
/// never silently substitutes an unfiltered image.
fn unfiltered_stage_after_composition_error(job: &FrameJob, dl: &DisplayList, started: &Instant, reason: &str) -> FrameImage {
    let fallback = Some(format!("ComposeCraft FX error: {reason}; showing the unfiltered Stage"));
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| render(dl, &job.view)));
    let (rgba_premul, stats, error) = match result {
        Ok(Ok((pm, stats))) => (pm.to_premul_rgba8(), stats, None),
        Ok(Err(error)) => (Vec::new(), RenderStats::default(), Some(format!("ComposeCraft FX error: {reason}; unfiltered Stage also failed: {error}"))),
        Err(_) => (Vec::new(), RenderStats::default(), Some(format!("ComposeCraft FX error: {reason}; unfiltered Stage renderer panicked"))),
    };
    let (width, height) = if error.is_none() { (job.view.width, job.view.height) } else { (0, 0) };
    FrameImage { key: job.key, set: job.set, frame: job.frame, width, height, rgba_premul, native: None,
        ms: started.elapsed().as_secs_f32() * 1000.0, stats, error, gpu: false, fallback }
}

// ComposeCraft is a full-image graph: its Reader, Crop, Pan, Merge and OFX operations
// use pixel coordinates in the source image, NOT the current Stage tile. Rendering
// those operations into the screen's 64/128px tile at the current zoom changes
// the effective source resolution and makes discontinuities at tile boundaries.
// Keep a bounded cache of the composited *full Stage at native (1:1) resolution*
// and only resample that completed picture into Stage tiles for presentation.
// Movie export continues to render at its explicitly requested output resolution.
const FIXED_FX_CACHE_BYTES: usize = 128 * 1024 * 1024;

struct FixedFxStage {
    scene_key: u64,
    frame: u32,
    camera: bool,
    temporal: bool,
    doc: Document,
    pixels: Arc<Pixmap>,
}

fn fixed_fx_stage_cache() -> &'static Mutex<VecDeque<FixedFxStage>> {
    static CACHE: OnceLock<Mutex<VecDeque<FixedFxStage>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(VecDeque::new()))
}

fn full_stage_for_fx(job: &FrameJob, display: &DisplayList, temporal: bool) -> Result<Arc<Pixmap>, String> {
    let matches = |entry: &FixedFxStage| entry.scene_key == job.scene && entry.frame == job.frame && entry.camera == job.camera && entry.temporal == temporal && entry.doc == job.doc;
    {
        let mut cache = fixed_fx_stage_cache().lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(index) = cache.iter().position(&matches)
            && let Some(entry) = cache.remove(index) {
            let pixels = Arc::clone(&entry.pixels);
            cache.push_back(entry);
            return Ok(pixels);
        }
    }
    let full_view = View {
        transform: Affine::IDENTITY,
        width: job.doc.stage.width.max(1),
        height: job.doc.stage.height.max(1),
        background: None,
    };
    // Never hold the cache lock across nested Rayon work or foreign OFX calls.
    // FX tiles are scheduled serially within a batch; separate callers may miss
    // concurrently. Prefer a duplicate computation over blocking a Rayon worker.
    #[cfg(not(target_arch = "wasm32"))]
    let _trace = anicraft_render::lifecycle_trace::span("fx.stage.cache_miss");
    let full = if temporal {
        anicraft_render::motion_blur::render_view_motion_blur_with_filters(&job.doc, job.frame, &full_view, job.camera, job.preview_fx)
    } else {
        anicraft_render::render_stage_with_layer_fx(&job.doc, job.frame, display, &full_view).map(|(pixels, _)| pixels)
    }.map_err(|error| format!("fixed-resolution Stage FX render: {error}"))?;
    let pixels = Arc::new(full);
    let mut cache = fixed_fx_stage_cache().lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(index) = cache.iter().position(&matches)
        && let Some(entry) = cache.remove(index) {
            let existing = Arc::clone(&entry.pixels);
            cache.push_back(entry);
            return Ok(existing);
        }
    cache.push_back(FixedFxStage {
        scene_key: job.scene, frame: job.frame, camera: job.camera,
        temporal, doc: job.doc.clone(), pixels: Arc::clone(&pixels),
    });
    let mut bytes: usize = cache.iter().map(|entry| entry.pixels.data.len().saturating_mul(std::mem::size_of::<[f32; 4]>())).sum();
    while bytes > FIXED_FX_CACHE_BYTES && cache.len() > 1 {
        if let Some(old) = cache.pop_front() {
            bytes = bytes.saturating_sub(old.pixels.data.len().saturating_mul(std::mem::size_of::<[f32; 4]>()));
        }
    }
    Ok(pixels)
}

/// A read-only referenced-scene preview must present embedded ComposeCraft graphs from
/// exactly the same native-resolution Stage raster used by the normal Stage. Rendering a
/// graph directly at the inspector's current zoom changes ROI, pattern scales and masks.
/// This is a view operation: source documents and host overrides are never mutated.
pub fn render_reference_fixed_fx(doc: &Document, scene: usize, local_frame: u32, view: &View, temporal: bool) -> Result<Pixmap, String> {
    if doc.scenes.get(scene).is_none() { return Err("referenced scene is missing".into()); }
    let absolute = doc.scene_start(scene).saturating_add(local_frame);
    let mut job = make_job(0, doc, absolute, *view, None);
    job.camera = true;
    job.preview_fx = true;
    job.preview_motion_blur = temporal;
    let display = evaluate_scene_camera(doc, scene, local_frame);
    let stage = full_stage_for_fx(&job, &display, temporal)?;
    present_fixed_fx_stage(&stage, view)
}

fn sample_fixed_fx(stage: &Pixmap, point: Vec2) -> [f32; 4] {
    if stage.width == 0 || stage.height == 0 || !point.x.is_finite() || !point.y.is_finite()
        || point.x < 0.0 || point.y < 0.0 || point.x >= stage.width as f32 || point.y >= stage.height as f32 {
        return [0.0; 4];
    }
    // Native pixel cells define the support of the completed Stage raster.
    // Do not let the presentation filter resurrect pixels in transparent cells
    // (e.g. the first pixel immediately outside a hard ComposeCraft Crop).
    // Keep bilinear premultiplied filtering inside that support.
    let cell_x = point.x.floor() as usize;
    let cell_y = point.y.floor() as usize;
    if stage.data[cell_y * stage.width as usize + cell_x][3] <= 0.0 {
        return [0.0; 4];
    }
    // Pixel centres in Stage space are (x + 0.5, y + 0.5). Interpolate
    // premultiplied RGBA; interpolating straight-alpha colours causes halos.
    let sx = (point.x - 0.5).clamp(0.0, stage.width.saturating_sub(1) as f32);
    let sy = (point.y - 0.5).clamp(0.0, stage.height.saturating_sub(1) as f32);
    let x0 = sx.floor() as usize;
    let y0 = sy.floor() as usize;
    let x1 = (x0 + 1).min(stage.width as usize - 1);
    let y1 = (y0 + 1).min(stage.height as usize - 1);
    let (tx, ty) = (sx - x0 as f32, sy - y0 as f32);
    let w = stage.width as usize;
    let (a, b, c, d) = (stage.data[y0 * w + x0], stage.data[y0 * w + x1], stage.data[y1 * w + x0], stage.data[y1 * w + x1]);
    let mut sample = [0.0; 4];
    for channel in 0..4 {
        sample[channel] = (a[channel] * (1.0 - tx) + b[channel] * tx) * (1.0 - ty)
            + (c[channel] * (1.0 - tx) + d[channel] * tx) * ty;
    }
    sample
}

fn present_fixed_fx_stage(stage: &Pixmap, view: &View) -> Result<Pixmap, String> {
    let inverse = view.transform.inverse().ok_or_else(|| "Stage view transform is not invertible".to_owned())?;
    let mut presented = Pixmap::new(view.width, view.height).map_err(|error| error.to_string())?;
    if let Some(background) = view.background { presented.fill(background); }
    if view.width == 0 { return Ok(presented); }
    presented.data.par_chunks_mut(view.width as usize).enumerate().for_each(|(y, row)| {
        for (x, target) in row.iter_mut().enumerate() {
            let stage_point = inverse.apply(Vec2::new(x as f32 + 0.5, y as f32 + 0.5));
            let source = sample_fixed_fx(stage, stage_point);
            if source[3] <= 0.0 { continue; }
            let remain = 1.0 - source[3].clamp(0.0, 1.0);
            for channel in 0..4 { target[channel] = (source[channel] + target[channel] * remain).clamp(0.0, 1.0); }
        }
    });
    Ok(presented)
}

/// Renders a job with `raster` when given (falling back to the oracle for what it hands back).
fn render_job_by(job: &FrameJob, dl: &DisplayList, raster: Option<&Rasterizer>) -> FrameImage {
    let t0 = Instant::now();
    // A blurred Stage tile requires temporal evaluation, not just the sharp display list.
    // Bypass the GPU rasterizer for this tile until it supports temporal compositing.
    let (scene, _) = job.doc.locate(job.frame);
    let composition_fx = job.uses_composecraft_fx();
    let blurred = job.preview_motion_blur && job.front.is_none() && job.onion.is_none() && job.doc.timeline(scene).layers.iter().any(|layer| {
        layer.visible && !layer.editor_only && matches!(layer.kind, anicraft_doc::LayerKind::Normal | anicraft_doc::LayerKind::Armature | anicraft_doc::LayerKind::Folder)
            && layer.motion_blur.enabled && layer.motion_blur.valid() && layer.motion_blur.shutter > 0.0
    });
    if composition_fx && job.front.is_none() && job.onion.is_none() {
        // The source pixels of every ComposeCraft graph stay at native Stage
        // resolution even if the user zooms, pans, or crosses a tile boundary.
        let fixed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let full = full_stage_for_fx(job, dl, blurred)?;
            present_fixed_fx_stage(&full, &job.view)
        }));
        return match fixed {
            Ok(Ok(tile)) => FrameImage {
                key: job.key, set: job.set, frame: job.frame, width: job.view.width, height: job.view.height,
                rgba_premul: tile.to_premul_rgba8(), native: None, ms: t0.elapsed().as_secs_f32() * 1000.0,
                stats: RenderStats::default(), error: None, gpu: false,
                fallback: Some("ComposeCraft FX: fixed-resolution Stage raster (independent of zoom)".into()),
            },
            Ok(Err(error)) => unfiltered_stage_after_composition_error(job, dl, &t0, &error),
            Err(_) => unfiltered_stage_after_composition_error(job, dl, &t0, "the fixed-resolution FX renderer panicked"),
        };
    }
    if blurred {
        let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            anicraft_render::motion_blur::render_view_motion_blur_with_filters(&job.doc, job.frame, &job.view, job.camera, job.preview_fx)
        }));
        // In Stage only, retain the geometry if an embedded composition fails
        // during temporal sampling; export still propagates the real error.
        if let Ok(Err(anicraft_render::RenderError::Composition(reason))) = &out {
            return unfiltered_stage_after_composition_error(job, dl, &t0, reason);
        }
        if out.is_err() && composition_fx {
            return unfiltered_stage_after_composition_error(job, dl, &t0, "the temporal compositor panicked while an embedded FX was enabled");
        }
        let (rgba_premul, error) = match out {
            Ok(Ok(pm)) => (pm.to_premul_rgba8(), None),
            Ok(Err(e)) => (Vec::new(), Some(e.to_string())),
            Err(_) => (Vec::new(), Some("the temporal renderer failed on this frame".to_string())),
        };
        let (width, height) = if error.is_none() { (job.view.width, job.view.height) } else { (0, 0) };
        return FrameImage {
            key: job.key, set: job.set, frame: job.frame, width, height, rgba_premul, native: None,
            ms: t0.elapsed().as_secs_f32() * 1000.0, stats: RenderStats::default(), error,
            gpu: false, fallback: Some("Motion Blur preview uses CPU temporal sampling".to_string()),
        };
    }
    // A linked scene has already been composited at its own fixed resolution
    // (with native geometry, its own layer FX and live Hydra images). Treat that
    // finished bitmap just like an ordinary alpha raster in the host Stage.
    // Tiled host renders can now run in parallel and recycle unaffected layers.
    if job.preview_fx && !job.doc.resolved_scene_sources.is_empty()
        && job.front.is_none() && job.onion.is_none() && !composition_fx {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let prepared = anicraft_render::prepare_linked_scene_movieclips(&job.doc, job.frame)?;
            let doc = prepared.as_ref().unwrap_or(&job.doc);
            let (source_scene, local) = doc.locate(job.frame);
            let display = if job.camera {
                anicraft_doc::evaluate_scene_camera(doc, source_scene, local)
            } else {
                anicraft_doc::evaluate_scene(doc, source_scene, local)
            };
            anicraft_render::render_prepared_stage_with_layer_fx(doc, job.frame, &display, &job.view)
        }));
        let (rgba_premul, stats, error) = match result {
            Ok(Ok((pixels, stats))) => (pixels.to_premul_rgba8(), stats, None),
            Ok(Err(error)) => (Vec::new(), RenderStats::default(), Some(error.to_string())),
            Err(_) => (Vec::new(), RenderStats::default(), Some("linked scene tile compositor failed".into())),
        };
        let (width, height) = if error.is_none() { (job.view.width, job.view.height) } else { (0, 0) };
        return FrameImage { key: job.key, set: job.set, frame: job.frame, width, height, rgba_premul,
            native: None, ms: t0.elapsed().as_secs_f32() * 1000.0, stats, error,
            gpu: false, fallback: None };
    }
    let folder_fx = job.preview_fx && job.doc.timeline(scene).layers.iter().any(|layer| layer.kind == anicraft_doc::LayerKind::Folder && layer.visible && layer.fx_stack.iter().any(|fx| fx.enabled));
    let mut fallback = if composition_fx { Some("ComposeCraft FX execute in the embedded CPU composition runtime".to_string()) } else if folder_fx { Some("Folder FX use the grouped CPU compositor".to_string()) } else { None };
    if let Some(r) = raster.filter(|_| !folder_fx && !composition_fx) {
        // Last-resort guard: a renderer bug must not take the editor down with it.
        let (w, h) = (job.view.width, job.view.height);
        let done = |rgba_premul: Vec<u8>, native: Option<NativeImage>, stats: RenderStats| {
            let ms = t0.elapsed().as_secs_f32() * 1000.0;
            FrameImage { key: job.key, set: job.set, frame: job.frame, width: w, height: h, rgba_premul, native, ms, stats, error: None, gpu: true, fallback: None }
        };
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| r(job, dl, &job.view))) {
            Ok(Ok((Raster::Premul8(rgba), stats))) if rgba.len() == w as usize * h as usize * 4 => return done(rgba, None, stats),
            Ok(Ok((Raster::Native { image, width, height }, stats))) if (width, height) == (w, h) => return done(Vec::new(), Some(image), stats),
            Ok(Ok(_)) => fallback = Some("the GPU returned a wrong-sized image".to_string()),
            Ok(Err(why)) => fallback = Some(why),
            Err(_) => fallback = Some("the GPU renderer failed".to_string()),
        }
    }
    let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // A GPU failure or the CPU renderer choice must not silently drop assigned
        // built-in FX from the Stage. Onion and in-place editing keep their own
        // display-list semantics; their custom WGSL path still needs GPU support.
        if job.preview_fx && job.front.is_none() && job.onion.is_none() {
            anicraft_render::render_stage_with_layer_fx(&job.doc, job.frame, dl, &job.view)
        } else {
            render(dl, &job.view)
        }
    }));
    if let Ok(Err(anicraft_render::RenderError::Composition(reason))) = &out {
        return unfiltered_stage_after_composition_error(job, dl, &t0, reason);
    }
    if out.is_err() && composition_fx {
        return unfiltered_stage_after_composition_error(job, dl, &t0, "the CPU compositor panicked while an embedded FX was enabled");
    }
    let (rgba, stats, error) = match out {
        Ok(Ok((pm, stats))) => (pm.to_premul_rgba8(), stats, None),
        Ok(Err(e)) => (Vec::new(), RenderStats::default(), Some(e.to_string())),
        Err(_) => (Vec::new(), RenderStats::default(), Some("the renderer failed on this frame".into())),
    };
    let (width, height) = if error.is_none() { (job.view.width, job.view.height) } else { (0, 0) };
    FrameImage { key: job.key, set: job.set, frame: job.frame, width, height, rgba_premul: rgba, native: None, ms: t0.elapsed().as_secs_f32() * 1000.0, stats, error, gpu: false, fallback }
}

/// Renders a job synchronously, evaluating its scene.
pub fn render_job(job: &FrameJob) -> FrameImage {
    render_job_with(job, &job.display_list())
}

/// Renders a batch: one scene evaluation per distinct `scene`, then all images in parallel.
pub fn render_batch(jobs: &[FrameJob]) -> Vec<FrameImage> {
    render_batch_by(jobs, &RasterSlot::default())
}

/// Evaluated scenes by [`FrameJob::scene`].
type Scenes = HashMap<u64, Arc<DisplayList>>;

/// [`render_batch`] with the service's rasterizer for the jobs made for it.
fn render_batch_by(jobs: &[FrameJob], slot: &RasterSlot) -> Vec<FrameImage> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(||
        render_batch_from(jobs, slot, &Scenes::new(), || false).0))
        .unwrap_or_else(|payload| failed_batch(jobs, payload))
}

fn failed_batch(jobs: &[FrameJob], payload: Box<dyn std::any::Any + Send>) -> Vec<FrameImage> {
    let reason = payload.downcast_ref::<String>().map(String::as_str)
        .or_else(|| payload.downcast_ref::<&str>().copied()).unwrap_or("unknown panic");
    jobs.iter().map(|job| FrameImage {
        key: job.key, set: job.set, frame: job.frame, width: 0, height: 0,
        rgba_premul: Vec::new(), native: None, ms: 0.0, stats: RenderStats::default(),
        error: Some(format!("Render panic (frame {}, scene {:x}): {reason}", job.frame, job.scene)),
        gpu: false, fallback: None,
    }).collect()
}

#[cfg(test)]
fn render_batch_by_until(jobs: &[FrameJob], slot: &RasterSlot, cancelled: impl Fn() -> bool + Sync) -> Vec<FrameImage> {
    render_batch_from(jobs, slot, &Scenes::new(), cancelled).0
}

/// Reuse evaluated scenes across passes, while allowing the worker to stop before
/// starting another evaluation or tile when the service is shutting down.
fn render_batch_from(jobs: &[FrameJob], slot: &RasterSlot, known: &Scenes, cancelled: impl Fn() -> bool + Sync) -> (Vec<FrameImage>, Scenes) {
    render_batch_scoped(jobs, slot, known, cancelled, None)
}

fn render_batch_scoped(jobs: &[FrameJob], slot: &RasterSlot, known: &Scenes, cancelled: impl Fn() -> bool + Sync, token: Option<&Arc<AtomicBool>>) -> (Vec<FrameImage>, Scenes) {
    let mut scenes = Scenes::new();
    for j in jobs {
        if cancelled() { return (Vec::new(), Scenes::new()); }
        scenes.entry(j.scene).or_insert_with(|| known.get(&j.scene).cloned().unwrap_or_else(|| {
            let dl = match token {
                Some(flag) => anicraft_doc::render_perf::with_stage_cancel(flag.clone(), || j.display_list()),
                None => j.display_list(),
            };
            Arc::new(dl)
        }));
        // A cancelled walk can be partial. Never retain it for another batch.
        if cancelled() { return (Vec::new(), Scenes::new()); }
    }
    let draw = |j: &FrameJob| {
        if cancelled() { return None; }
        // A job made for another rasterizer (queued before a switch) is drawn by the oracle.
        let raster = slot.raster.as_ref().filter(|_| j.raster != 0 && j.raster == slot.id);
        let image = match scenes.get(&j.scene) {
            Some(dl) => render_job_by(j, dl, raster),
            None => render_job_by(j, &j.display_list(), raster),
        };
        if cancelled() { None } else { Some(image) }
    };
    // Prepare linked source-frame images once on the render-service thread,
    // before the parallel tile fan-out. This prevents a cold-cache stampede of
    // independent workers all starting the same costly nested FX composition.
    let mut primed = HashSet::new();
    for job in jobs {
        if cancelled() { return (Vec::new(), Scenes::new()); }
        if !job.doc.resolved_scene_sources.is_empty() && job.preview_fx
            && primed.insert(job.scene) {
            // The tile renderer reports any preparation error in its FrameImage.
            let _ = anicraft_render::prepare_linked_scene_movieclips(&job.doc, job.frame);
        }
    }
    // Whole-frame ComposeCraft FX already parallelize internally. Launch them
    // from the calling thread; ordinary linked-image tiles use Rayon workers.
    let imgs = if jobs.iter().any(FrameJob::uses_composecraft_fx) {
        #[cfg(not(target_arch = "wasm32"))]
        let _trace = anicraft_render::lifecycle_trace::span("fx.stage.batch");
        jobs.iter().filter_map(draw).collect()
    } else {
        jobs.par_iter().filter_map(draw).collect()
    };
    (imgs, scenes)
}

/// The rasterizer in use and its id (0 and `None`: the oracle).
#[derive(Clone, Default)]
struct RasterSlot {
    id: u64,
    raster: Option<Rasterizer>,
}

/// LRU cache of finished images, bounded by bytes: those in memory, and (apart) those a
/// rasterizer keeps on the GPU, counted at 4 bytes a pixel.
pub struct FrameCache {
    map: HashMap<u64, (Arc<FrameImage>, u64)>,
    tick: u64,
    bytes: usize,
    native_bytes: usize,
    pub budget_bytes: usize,
    pub native_budget_bytes: usize,
    pub hits: u64,
    pub misses: u64,
    /// How many times the cache was cleared: a picture whose drawing began before a clear
    /// belongs to the document that was put aside, and is not kept.
    cleared: u64,
    /// The picture sets kept, the one on screen first (ADR 0132); empty until
    /// [`FrameCache::show`] is first called, and then every set is kept.
    recent: VecDeque<u64>,
    /// Complete sets of viewport tile keys per frame, not a history of rendered frames.
    expected: HashMap<(u64, u32), Vec<u64>>,
    /// Shared held pictures should leave the cache after ordinary disposable pictures.
    reusable: HashSet<u64>,
}

/// Picture sets the cache keeps: the one on screen and the one before it, so undo then redo,
/// or a zoom there and back, finds its pictures.
pub const KEEP_SETS: usize = 2;

/// `(bytes in memory, bytes on the GPU)` an image holds.
fn cost(img: &FrameImage) -> (usize, usize) {
    let gpu = if img.native.is_some() { img.width as usize * img.height as usize * 4 } else { 0 };
    (img.rgba_premul.len() + std::mem::size_of::<FrameImage>(), gpu)
}

impl FrameCache {
    pub fn new(budget_bytes: usize) -> Self {
        FrameCache { map: HashMap::new(), tick: 0, bytes: 0, native_bytes: 0, budget_bytes, native_budget_bytes: DEFAULT_NATIVE_CACHE_BYTES, hits: 0, misses: 0, cleared: 0, recent: VecDeque::new(), expected: HashMap::new(), reusable: HashSet::new() }
    }
    pub fn get(&mut self, key: u64) -> Option<Arc<FrameImage>> {
        self.tick += 1;
        let tick = self.tick;
        match self.map.get_mut(&key) {
            Some((img, t)) => {
                *t = tick;
                self.hits += 1;
                Some(img.clone())
            }
            None => {
                self.misses += 1;
                None
            }
        }
    }
    pub fn contains(&self, key: u64) -> bool {
        self.map.contains_key(&key)
    }
    /// The stage shows picture set `set` from now on: it and the set shown before it are kept,
    /// and the pictures of every other set go. How many went.
    pub fn show(&mut self, set: u64) -> usize {
        if self.recent.front() == Some(&set) {
            return 0;
        }
        // Shown again (undo then redo): it moves to the front and nothing goes.
        if let Some(at) = self.recent.iter().position(|s| *s == set) {
            self.recent.remove(at);
            self.recent.push_front(set);
            return 0;
        }
        self.recent.push_front(set);
        self.recent.truncate(KEEP_SETS);
        let gone: Vec<u64> = self.map.iter().filter(|(_, (i, _))| !self.recent.contains(&i.set)).map(|(&k, _)| k).collect();
        for k in &gone {
            if let Some((old, _)) = self.map.remove(k) {
                self.forget(&old);
            }
        }
        let recent = self.recent.clone();
        self.expected.retain(|(s, _), _| recent.contains(s));
        gone.len()
    }

    /// Keep the displayed picture and a clean, immutable drag backdrop together.
    /// A USD Stage backdrop is an ordinary separately keyed picture set. Keeping
    /// only the displayed set would discard prefetched backdrop tiles as soon as
    /// they finish, and the pointer would reveal the old USD image underneath.
    /// Update both sets atomically so the render worker cannot observe a moment
    /// when its backdrop set is unpinned.
    pub fn show_with_secondary(&mut self, primary: u64, secondary: Option<u64>) -> usize {
        let Some(secondary) = secondary.filter(|set| *set != primary) else {
            return self.show(primary);
        };
        if self.recent.front() == Some(&primary) && self.recent.get(1) == Some(&secondary) {
            return 0;
        }
        self.recent.clear();
        self.recent.push_back(primary);
        self.recent.push_back(secondary);
        let gone: Vec<u64> = self.map.iter()
            .filter(|(_, (image, _))| !self.recent.contains(&image.set))
            .map(|(&key, _)| key).collect();
        for key in &gone {
            if let Some((old, _)) = self.map.remove(key) { self.forget(&old); }
        }
        let recent = self.recent.clone();
        self.expected.retain(|(s, _), _| recent.contains(s));
        gone.len()
    }

    /// Whether pictures of `set` are kept (all are until a set is shown).
    pub fn keeps(&self, set: u64) -> bool {
        self.recent.is_empty() || self.recent.contains(&set)
    }

    /// Register exactly the tiles needed for the Stage at this frame and zoom.
    /// A green Timeline mark means *all* of these keys are still resident.
    pub fn track_frame(&mut self, set: u64, frame: u32, keys: Vec<u64>, reusable: bool) {
        if keys.is_empty() { return; }
        if self.expected.len() >= 4096 && !self.expected.contains_key(&(set, frame)) {
            self.expected.clear(); // Bounded metadata on very long playback sessions.
        }
        if reusable { self.reusable.extend(keys.iter().copied()); }
        self.expected.insert((set, frame), keys);
    }

    /// The cache owns the truth: partially rendered or evicted frames are not marked.
    pub fn ready_frames(&self, set: u64, first: u32, last: u32) -> Vec<u32> {
        self.expected.iter().filter_map(|(&(s, f), keys)| {
            (s == set && first <= f && f <= last && !keys.is_empty()
                && keys.iter().all(|k| self.map.contains_key(k))).then_some(f)
        }).collect()
    }

    pub fn resize_budget(&mut self, bytes: usize) {
        self.budget_bytes = bytes.max(1);
        self.evict_over_budget();
    }

    fn evict_over_budget(&mut self) {
        loop {
            let over_gpu = self.native_bytes > self.native_budget_bytes;
            if !(over_gpu || self.bytes > self.budget_bytes) || self.map.len() <= 1 { break; }
            let victim = self.map.iter()
                .filter(|(_, (img, _))| !over_gpu || img.native.is_some())
                .min_by_key(|(k, (_, age))| (self.reusable.contains(*k), *age))
                .map(|(&key, _)| key);
            let Some(victim) = victim else { break };
            if let Some((old, _)) = self.map.remove(&victim) { self.forget(&old); }
        }
    }

    pub fn insert(&mut self, img: Arc<FrameImage>) {
        // Drawn for a set that is no longer kept (it finished late): nobody will ask for it.
        if !self.keeps(img.set) {
            return;
        }
        self.tick += 1;
        let (cpu, gpu) = cost(&img);
        if let Some((old, _)) = self.map.insert(img.key, (img, self.tick)) {
            self.forget(&old);
        }
        self.bytes += cpu;
        self.native_bytes += gpu;
        self.evict_over_budget();
    }

    fn forget(&mut self, img: &FrameImage) {
        let (cpu, gpu) = cost(img);
        self.bytes = self.bytes.saturating_sub(cpu);
        self.native_bytes = self.native_bytes.saturating_sub(gpu);
        self.reusable.remove(&img.key);
    }
    /// Forgets every picture (the document they show is no longer on screen, ADR 0112).
    pub fn clear(&mut self) {
        self.map.clear();
        self.expected.clear();
        self.reusable.clear();
        self.bytes = 0;
        self.native_bytes = 0;
        self.cleared += 1;
        self.recent.clear();
    }
    pub fn len(&self) -> usize {
        self.map.len()
    }
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
    pub fn bytes(&self) -> usize {
        self.bytes
    }
    /// Bytes of the images kept on the GPU.
    pub fn native_bytes(&self) -> usize {
        self.native_bytes
    }
}

#[derive(Default)]
struct Queue {
    /// What the screen needs now (replaced by each new batch).
    urgent: VecDeque<FrameJob>,
    /// Look-ahead: margin tiles and upcoming playback frames (replaced wholesale).
    prefetch: VecDeque<FrameJob>,
    busy: HashSet<u64>,
    active: Option<(Vec<u64>, Arc<AtomicBool>)>,
    active_prefetch: bool,
    shutdown: bool,
    started: u64,
    completed: u64,
    discarded: u64,
    items: usize,
    last_issue: String,
}

impl Queue {
    // Repeated requests for other tiles of the same scene must not starve it.
    // Once cancelled, a batch stays cancelled even if the user scrubs back.
    fn supersede(&self, wanted: &[FrameJob]) -> bool {
        let Some((scenes, token)) = &self.active else { return false };
        if !wanted.iter().any(|j| scenes.contains(&j.scene)) {
            token.store(true, Ordering::Release);
        }
        token.load(Ordering::Acquire)
    }

    /// Do not mix urgent work with speculative look-ahead. One FX tile can
    /// trigger a complete native Stage render: allow only a small group of
    /// presentations of that same raster, then check the latest urgent queue.
    fn take_batch(&mut self) -> Vec<FrameJob> {
        let urgent = !self.urgent.is_empty();
        let most = if urgent { BATCH } else { lookahead_batch() };
        let pending = if urgent { &mut self.urgent } else { &mut self.prefetch };
        let Some(first) = pending.pop_front() else { return Vec::new(); };
        let embedded = first.uses_composecraft_fx();
        let mut batch = vec![first];
        if embedded {
            // The fixed native Stage is reused across these tiles. Do not
            // pre-dequeue a second frame or a different document revision.
            if let Some(first) = batch.first().filter(|job| job.front.is_none() && job.onion.is_none()) {
                let scene = first.scene;
                while batch.len() < 4.min(most) && pending.front().is_some_and(|job| job.scene == scene && job.front.is_none() && job.onion.is_none() && job.uses_composecraft_fx()) {
                    if let Some(job) = pending.pop_front() { batch.push(job); }
                }
            }
        } else {
            while batch.len() < most && pending.front().is_some_and(|job| !job.uses_composecraft_fx()) {
                if let Some(job) = pending.pop_front() { batch.push(job); }
            }
        }
        self.started += 1;
        self.busy.extend(batch.iter().map(|job| job.key));
        batch
    }
}

struct Shared {
    stopping: AtomicBool,
    queue: Mutex<Queue>,
    raster: Mutex<RasterSlot>,
    wake: Condvar,
    cache: Mutex<FrameCache>,
    notify: Option<Box<dyn Fn() + Send + Sync>>,
    /// The scene last evaluated on the caller's thread (no render thread): the frames a view
    /// takes to fill in share it.
    scene: Mutex<Option<(u64, Arc<DisplayList>)>>,
}

/// Default image-cache budget.
pub const DEFAULT_CACHE_BYTES: usize = 768 * 1024 * 1024;
/// Default budget for pictures a rasterizer keeps on the GPU (graphics memory is scarcer).
pub const DEFAULT_NATIVE_CACHE_BYTES: usize = 384 * 1024 * 1024;
/// Most jobs the worker renders in one parallel pass.
const BATCH: usize = 32;

/// Most look-ahead jobs in one pass: one per thread, so a pass takes about as long as one
/// picture and what the screen asks for meanwhile starts that soon.
pub fn lookahead_batch() -> usize {
    rayon::current_num_threads().clamp(1, BATCH)
}

/// A render thread plus its cache.
pub struct RenderService {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}

impl RenderService {
    /// Starts the worker. `notify` runs on the worker after each finished batch (the UI passes
    /// "request a repaint"). If no thread can be spawned, requests render synchronously.
    pub fn new(cache_bytes: usize, notify: Option<Box<dyn Fn() + Send + Sync>>) -> RenderService {
        let shared = Self::shared(cache_bytes, notify);
        let s = shared.clone();
        let worker = std::thread::Builder::new().name("anicraft-render".into()).spawn(move || worker_loop(&s)).ok();
        RenderService { shared, worker }
    }

    /// A service with no render thread, as in the browser (ADR 0036): requests draw on the
    /// caller's thread. On builds that have threads, this is how that way of working is
    /// measured and tested.
    pub fn without_thread(cache_bytes: usize) -> RenderService {
        RenderService { shared: Self::shared(cache_bytes, None), worker: None }
    }

    fn shared(cache_bytes: usize, notify: Option<Box<dyn Fn() + Send + Sync>>) -> Arc<Shared> {
        Arc::new(Shared { stopping: AtomicBool::new(false), queue: Mutex::new(Queue::default()), raster: Mutex::new(RasterSlot::default()), wake: Condvar::new(), cache: Mutex::new(FrameCache::new(cache_bytes)), notify, scene: Mutex::new(None) })
    }

    /// Whether pictures are drawn on a render thread (not in the browser).
    pub fn has_thread(&self) -> bool {
        self.worker.is_some()
    }

    /// The stage shows picture set `set` (a job's [`FrameJob::set`]) from now on: the cache
    /// keeps it and the set before it and lets the rest go (ADR 0132). Cheap when nothing
    /// changed, so the stage calls it every frame.
    pub fn show(&self, set: u64) {
        self.cache().show(set);
    }

    /// Retain the actively displayed Stage and its USD-free drag backdrop.
    /// This is only a cache policy; neither picture edits the authored document.
    pub fn show_with_secondary(&self, primary: u64, secondary: Option<u64>) {
        self.cache().show_with_secondary(primary, secondary);
    }

    fn cache(&self) -> std::sync::MutexGuard<'_, FrameCache> {
        self.shared.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn queue(&self) -> std::sync::MutexGuard<'_, Queue> {
        self.shared.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn slot(&self) -> RasterSlot {
        self.shared.raster.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Draws with `raster` from now on (`None`: the CPU oracle). Pictures are keyed by who drew
    /// them, so the stage keeps showing the previous ones as placeholders until the new ones
    /// arrive, and switching back finds the oracle's pictures still cached.
    pub fn set_rasterizer(&self, raster: Option<Rasterizer>) {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let mut s = self.shared.raster.lock().unwrap_or_else(PoisonError::into_inner);
        s.id = if raster.is_some() { NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) } else { 0 };
        s.raster = raster;
    }

    /// Whether a rasterizer is set.
    pub fn has_rasterizer(&self) -> bool {
        self.slot().raster.is_some()
    }

    /// The rasterizer in use (0: the CPU oracle), for [`make_job_for`].
    pub fn raster_id(&self) -> u64 {
        self.slot().id
    }

    /// A job for the rasterizer in use ([`make_job_for`] with [`RenderService::raster_id`]).
    pub fn job(&self, state: StateId, doc: &Document, frame: u32, view: View, onion: Option<&OnionSkin>) -> FrameJob {
        make_job_for(self.raster_id(), state, doc, frame, view, onion)
    }

    /// Images that are ready, in order; the missing ones become the new urgent batch
    /// (replacing any older pending batch).
    pub fn request_batch(&self, jobs: Vec<FrameJob>) -> Vec<Option<Arc<FrameImage>>> {
        self.request_some(jobs, None)
    }

    /// [`RenderService::request_batch`] for moving around a picture (a pan, a zoom that has
    /// come to rest): with no render thread, drawing stops once `budget` is spent (after at
    /// least one picture), and the rest come back `None` to be asked for again next frame, in
    /// the order given. With a render thread nothing is drawn here and the budget is not used.
    pub fn request_batch_within(&self, jobs: Vec<FrameJob>, budget: std::time::Duration) -> Vec<Option<Arc<FrameImage>>> {
        self.request_some(jobs, Some(budget))
    }

    fn request_some(&self, jobs: Vec<FrameJob>, budget: Option<std::time::Duration>) -> Vec<Option<Arc<FrameImage>>> {
        let mut out = Vec::with_capacity(jobs.len());
        let mut missing = Vec::new();
        let generation;
        {
            let mut cache = self.cache();
            generation = cache.cleared;
            for j in jobs {
                match cache.get(j.key) {
                    Some(img) => out.push(Some(img)),
                    None => {
                        out.push(None);
                        missing.push(j);
                    }
                }
            }
        }
        if missing.is_empty() {
            // The new visible view is already cached. Old urgent requests are
            // no longer wanted, even if no replacement render is necessary.
            let mut q = self.queue();
            if !q.active_prefetch { q.supersede(&[]); }
            q.urgent.clear();
            return out;
        }
        if self.worker.is_none() {
            // No thread available: render here, so the caller still gets pictures.
            let imgs: Vec<Arc<FrameImage>> = match budget {
                None => render_batch_by(&missing, &self.slot()).into_iter().map(Arc::new).collect(),
                Some(budget) => std::panic::catch_unwind(std::panic::AssertUnwindSafe(||
                    self.render_within(&missing, budget, generation))).unwrap_or_else(|payload|
                        failed_batch(&missing, payload).into_iter().map(Arc::new).collect()),
            };
            let mut cache = self.cache();
            if cache.cleared != generation { return out; }
            for img in &imgs {
                cache.insert(img.clone());
            }
            // In order: the ones the budget left out stay `None`.
            let mut it = imgs.into_iter();
            for slot in out.iter_mut().filter(|s| s.is_none()) {
                *slot = it.next();
            }
            return out;
        }
        let mut q = self.queue();
        if self.cache().cleared != generation { return out; }
        let cancelled = q.supersede(&missing);
        let urgent = missing.into_iter().filter(|j| cancelled || !q.busy.contains(&j.key)).collect();
        q.urgent = urgent;
        // The caller may enqueue fresh look-ahead for the new frame after this.
        q.prefetch.clear();
        if !q.urgent.is_empty() {
            self.shared.wake.notify_one();
        }
        out
    }

    /// The first of `jobs`, one after another on this thread, until `budget` is spent (always
    /// at least one). Their scene is evaluated once and kept for the next call.
    fn render_within(&self, jobs: &[FrameJob], budget: std::time::Duration, generation: u64) -> Vec<Arc<FrameImage>> {
        let started = Instant::now();
        let slot = self.slot();
        let mut out = Vec::new();
        for j in jobs {
            if !out.is_empty() && started.elapsed() >= budget {
                break;
            }
            let hit = {
                let memo = self.shared.scene.lock().unwrap_or_else(PoisonError::into_inner);
                memo.as_ref().filter(|(k, _)| *k == j.scene).map(|(_, dl)| dl.clone())
            };
            let dl = if let Some(dl) = hit { dl } else {
                let dl = Arc::new(j.display_list());
                let cache = self.cache();
                if cache.cleared != generation { break; }
                *self.shared.scene.lock().unwrap_or_else(PoisonError::into_inner) = Some((j.scene, dl.clone()));
                dl
            };
            let raster = slot.raster.as_ref().filter(|_| j.raster != 0 && j.raster == slot.id);
            out.push(Arc::new(render_job_by(j, &dl, raster)));
        }
        out
    }

    /// Single-image form of [`RenderService::request_batch`].
    pub fn request(&self, job: FrameJob) -> Option<Arc<FrameImage>> {
        self.request_batch(vec![job]).into_iter().next().flatten()
    }

    /// Renders on the calling thread (one scene evaluation, tiles in parallel) and caches the
    /// results: for edits, where showing the change in this frame matters most.
    pub fn render_now_batch(&self, jobs: Vec<FrameJob>) -> Vec<Arc<FrameImage>> {
        let (mut out, missing, generation): (Vec<Option<Arc<FrameImage>>>, Vec<FrameJob>, u64) = {
            let mut cache = self.cache();
            let mut missing = Vec::new();
            let out = jobs
                .into_iter()
                .map(|j| {
                    let hit = cache.get(j.key);
                    if hit.is_none() {
                        missing.push(j);
                    }
                    hit
                })
                .collect();
            (out, missing, cache.cleared)
        };
        let fresh: Vec<Arc<FrameImage>> = render_batch_by(&missing, &self.slot()).into_iter().map(Arc::new).collect();
        {
            let mut cache = self.cache();
            if cache.cleared == generation {
                for img in &fresh { cache.insert(img.clone()); }
            }
        }
        let mut it = fresh.into_iter();
        for slot in out.iter_mut().filter(|s| s.is_none()) {
            *slot = it.next();
        }
        out.into_iter().flatten().collect()
    }

    /// Single-image form of [`RenderService::render_now_batch`].
    pub fn render_now(&self, job: FrameJob) -> Arc<FrameImage> {
        let (key, set) = (job.key, job.set);
        let frame = job.frame;
        self.render_now_batch(vec![job]).into_iter().next().unwrap_or_else(|| {
            Arc::new(FrameImage { key, set, frame, width: 0, height: 0, rgba_premul: Vec::new(), native: None, ms: 0.0, stats: RenderStats::default(), error: Some("render failed".into()), gpu: false, fallback: None })
        })
    }

    /// Replaces the look-ahead queue (images already cached are skipped).
    pub fn prefetch(&self, jobs: Vec<FrameJob>) {
        if self.worker.is_none() {
            return;
        }
        let jobs: VecDeque<FrameJob> = {
            let cache = self.cache();
            jobs.into_iter().filter(|j| !cache.contains(j.key)).collect()
        };
        let mut q = self.queue();
        let pending = jobs.into_iter().filter(|job| !q.busy.contains(&job.key) && !q.urgent.iter().any(|urgent| urgent.key == job.key)).collect();
        q.prefetch = pending;
        if !q.prefetch.is_empty() {
            self.shared.wake.notify_one();
        }
    }

    /// Snapshot of background work, without evaluating any scene.
    pub fn diagnostics(&self) -> String {
        let q = self.queue();
        let worker = match &self.worker {
            None => "inline",
            Some(w) if w.is_finished() => "stopped",
            Some(_) if !q.busy.is_empty() => "rendering",
            Some(_) => "idle",
        };
        format!("Worker: {} | batches started/completed: {}/{} | queued: {} | in flight: {} | discarded tiles: {} | last scene items: {} | {}\n{}",
            worker, q.started, q.completed, q.urgent.len() + q.prefetch.len(), q.busy.len(), q.discarded, q.items, q.last_issue, anicraft_doc::render_perf::summary())
    }

    /// Recover a terminated worker without retaining its abandoned busy keys.
    pub fn recover_worker(&mut self) {
        if !self.worker.as_ref().is_some_and(|w| w.is_finished()) { return; }
        if let Some(w) = self.worker.take() { let _ = w.join(); }
        {
            let mut q = self.queue();
            q.active = None;
            q.busy.clear();
            q.urgent.clear();
            q.prefetch.clear();
            q.last_issue = "Render worker terminated; restarted".into();
        }
        self.forget_pictures();
        let s = self.shared.clone();
        self.worker = std::thread::Builder::new().name("anicraft-render".into()).spawn(move || worker_loop(&s)).ok();
    }

    /// Whether the worker has queued or in-flight work.
    pub fn busy(&self) -> bool {
        let q = self.queue();
        !q.busy.is_empty() || !q.urgent.is_empty() || !q.prefetch.is_empty()
    }

    /// Forgets every finished picture, in memory and on the GPU: an editor showing another
    /// document calls it, so the one put aside keeps no pictures (ADR 0112).
    ///
    /// Work still waiting is dropped, and a batch the worker is drawing right now is thrown
    /// away when it finishes (it began before the clear), so nothing of that document comes
    /// back into the cache afterwards.
    pub fn forget_pictures(&self) {
        {
            // The cache is cleared while the queue is held, so the worker takes a batch either
            // before the clear (and sees the older count, throwing the batch away) or after it
            // (and finds the queue empty). Lock order: queue, then cache.
            let mut q = self.queue();
            q.urgent.clear();
            q.prefetch.clear();
            q.supersede(&[]);
            let mut cache = self.cache();
            cache.clear();
            *self.shared.scene.lock().unwrap_or_else(PoisonError::into_inner) = None;
        }
    }

    /// Change the memory limit without clearing existing frame pictures.
    pub fn set_cache_budget(&self, bytes: usize) {
        let mut cache = self.cache();
        if cache.budget_bytes != bytes { cache.resize_budget(bytes); }
    }

    /// Record which complete Stage images can be used for a Timeline cache indicator.
    pub fn track_frame(&self, set: u64, frame: u32, keys: Vec<u64>, reusable: bool) {
        self.cache().track_frame(set, frame, keys, reusable);
    }

    pub fn ready_frames(&self, set: u64, first: u32, last: u32) -> Vec<u32> {
        self.cache().ready_frames(set, first, last)
    }

    /// `(images, bytes, hits, misses)`.
    pub fn cache_stats(&self) -> (usize, usize, u64, u64) {
        let c = self.cache();
        (c.len(), c.bytes(), c.hits, c.misses)
    }

    /// Blocks until `key` is rendered (tests, headless tools). Times out after `ms`.
    pub fn wait_for(&self, key: u64, ms: u64) -> Option<Arc<FrameImage>> {
        let deadline = Instant::now() + std::time::Duration::from_millis(ms);
        while Instant::now() < deadline {
            if let Some(img) = self.cache().get(key) {
                return Some(img);
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        None
    }
}

impl Drop for RenderService {
    fn drop(&mut self) {
        self.shared.stopping.store(true, Ordering::Release);
        {
            let mut q = self.queue();
            q.shutdown = true;
            q.urgent.clear();
            q.prefetch.clear();
        }
        self.shared.wake.notify_all();
        if let Some(w) = self.worker.take() {
            #[cfg(not(target_arch = "wasm32"))]
            let _trace = anicraft_render::lifecycle_trace::span("shutdown.render_worker.join");
            let _ = w.join();
        }
    }
}

fn worker_loop(s: &Shared) {
    // The scenes of the pass before, for the passes of one view.
    let mut scenes = Scenes::new();
    let mut scene_generation = None;
    loop {
        // Bounded batches from one priority class; the cache generation is
        // captured under the queue lock, just as in forget_pictures.
        let (jobs, cleared, token) = {
            let mut q = s.queue.lock().unwrap_or_else(PoisonError::into_inner);
            loop {
                if q.shutdown {
                    return;
                }
                if !q.urgent.is_empty() || !q.prefetch.is_empty() {
                    q.active_prefetch = q.urgent.is_empty();
                    let batch = q.take_batch();
                    let token = Arc::new(AtomicBool::new(false));
                    q.active = Some((batch.iter().map(|j| j.scene).collect(), token.clone()));
                    let cleared = s.cache.lock().unwrap_or_else(PoisonError::into_inner).cleared;
                    break (batch, cleared, token);
                }
                q = s.wake.wait(q).unwrap_or_else(PoisonError::into_inner);
            }
        };
        if scene_generation != Some(cleared) {
            scenes.clear();
            scene_generation = Some(cleared);
        }
        let todo: Vec<FrameJob> = {
            let cache = s.cache.lock().unwrap_or_else(PoisonError::into_inner);
            // Not what is cached already, nor what the cache would not keep (its set went).
            jobs.iter().filter(|j| !cache.contains(j.key) && cache.keeps(j.set)).cloned().collect()
        };
        let slot = s.raster.lock().unwrap_or_else(PoisonError::into_inner).clone();
        #[cfg(not(target_arch = "wasm32"))]
        let _trace = anicraft_render::lifecycle_trace::span("render_worker.batch");
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(||
            render_batch_scoped(&todo, &slot, &scenes, || s.stopping.load(Ordering::Acquire) || token.load(Ordering::Acquire), Some(&token))));
        let (imgs, evaluated) = match result {
            Ok(result) => result,
            Err(payload) => {
                // Complete the failed work through the normal generation check and
                // busy-key cleanup. Newer edits may already be waiting in urgent.
                (failed_batch(&todo, payload), Scenes::new())
            }
        };
        let items = evaluated.values().map(|dl| dl.items.len()).sum();
        let mut discarded = jobs.len().saturating_sub(todo.len());
        let mut issue = if discarded > 0 { "Cached or retired picture set" } else { "" };
        let mut failure = None;
        scenes = evaluated;
        {
            let mut cache = s.cache.lock().unwrap_or_else(PoisonError::into_inner);
            // Cleared meanwhile (`forget_pictures`): these show a document put aside.
            if token.load(Ordering::Acquire) {
                discarded += todo.len();
                issue = "Superseded Stage request";
                scenes.clear();
            } else if cache.cleared == cleared {
                for img in imgs {
                    if !cache.keeps(img.set) { discarded += 1; issue = "Retired picture set"; }
                    else if let Some(error) = &img.error {
                        issue = "Render returned an error";
                        failure = Some(error.clone());
                    }
                    cache.insert(Arc::new(img));
                }
            } else {
                discarded += imgs.len();
                issue = "Cache generation changed";
            }
        }
        {
            let mut q = s.queue.lock().unwrap_or_else(PoisonError::into_inner);
            q.active = None;
            q.completed += 1;
            q.discarded += discarded as u64;
            q.items = items;
            if !issue.is_empty() { q.last_issue = failure.unwrap_or_else(|| issue.into()); }
            for j in &jobs {
                q.busy.remove(&j.key);
            }
            if q.shutdown { return; }
            // Nothing more to draw: an idle worker holds no document's scene.
            if q.urgent.is_empty() && q.prefetch.is_empty() {
                scenes.clear();
            }
        }
        if let Some(n) = &s.notify {
            n();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anicraft_doc::sample;
    use anicraft_geom::Affine;

    fn job(doc: &Document, state: u64, frame: u32) -> FrameJob {
        let view = View { transform: Affine::scale(0.25, 0.25), width: 320, height: 180, background: Some(doc.stage.background) };
        make_job(state, doc, frame, view, None)
    }

    #[test]
    fn linked_movieclip_without_host_composecraft_uses_parallel_tile_path() {
        let mut doc = Document::default();
        doc.resolved_scene_sources.push(anicraft_doc::ResolvedSceneSource {
            symbol: anicraft_doc::SymbolId(8801),
            document: Arc::new(Document::default()), scene: 0, usd_symbols: Vec::new(),
        });
        assert!(!job(&doc, 1, 0).uses_composecraft_fx(),
            "an external MovieClip is not itself a ComposeCraft host FX");
    }

    #[test]
    fn fx_queue_yields_to_latest_urgent_work_before_prefetch() {
        let mut doc = Document::default();
        let layer = doc.timeline(0).layers[0].id;
        doc.timeline_mut(0).layer_mut(layer).expect("layer").fx_stack.push(anicraft_doc::LayerFx {
            instance_id: 3, package: anicraft_doc::COMPOSECRAFT_FX_PACKAGE.into(), enabled: true, parameters: Default::default(),
        });
        let first = job(&doc, 1, 0);
        let mut alternate_view = first.view;
        alternate_view.transform = Affine::translate(1.0, 0.0);
        let same_stage = make_job(1, &doc, 0, alternate_view, None);
        let old = job(&doc, 2, 0);
        let latest = job(&doc, 3, 0);
        let future = job(&doc, 4, 1);
        let mut queue = Queue { urgent: VecDeque::from([first.clone(), same_stage.clone(), old]), prefetch: VecDeque::from([future.clone()]), ..Queue::default() };
        let batch = queue.take_batch();
        assert_eq!(batch.iter().map(|job| job.key).collect::<Vec<_>>(), vec![first.key, same_stage.key]);
        assert!(queue.busy.remove(&first.key));
        assert!(queue.busy.remove(&same_stage.key));
        queue.urgent = VecDeque::from([latest.clone()]);
        assert_eq!(queue.take_batch()[0].key, latest.key);
        assert_eq!(queue.take_batch()[0].key, future.key);
    }

    #[test]
    fn ordinary_queue_still_batches_and_does_not_take_prefetch_with_urgent() {
        let doc = Document::default();
        let first = job(&doc, 1, 0);
        let second = job(&doc, 2, 0);
        let future = job(&doc, 3, 1);
        let mut queue = Queue { urgent: VecDeque::from([first.clone(), second.clone()]), prefetch: VecDeque::from([future.clone()]), ..Queue::default() };
        assert_eq!(queue.take_batch().iter().map(|job| job.key).collect::<Vec<_>>(), vec![first.key, second.key]);
        assert_eq!(queue.take_batch()[0].key, future.key);
    }

    #[test]
    fn render_pass_reuses_evaluated_scene_and_keeps_picture_set() {
        let doc = Document::default();
        let first = job(&doc, 31, 0);
        let mut view = first.view;
        view.transform.m[4] += 1.0;
        let second = make_job(31, &doc, 0, view, None);
        let (images, scenes) = render_batch_from(std::slice::from_ref(&first), &RasterSlot::default(), &Scenes::new(), || false);
        assert_eq!(images[0].set, first.set);
        let (images, next) = render_batch_from(std::slice::from_ref(&second), &RasterSlot::default(), &scenes, || false);
        assert_eq!(images[0].set, second.set);
        assert_eq!(first.scene, second.scene);
        assert!(Arc::ptr_eq(&scenes[&first.scene], &next[&second.scene]));
    }

    #[test]
    fn ordinary_prefetch_pass_is_bounded() {
        let doc = Document::default();
        let most = lookahead_batch();
        let mut queue = Queue::default();
        queue.prefetch = (0..=most).map(|i| job(&doc, i as u64 + 1, 0)).collect();
        assert_eq!(queue.take_batch().len(), most);
        assert_eq!(queue.prefetch.len(), 1);
    }

    #[test]
    fn cancelled_render_batch_does_not_start_queued_jobs() {
        let doc = sample::demo();
        let jobs = vec![job(&doc, 21, 0), job(&doc, 21, 1)];
        assert!(render_batch_by_until(&jobs, &RasterSlot::default(), || true).is_empty());
    }

    /// Regression: a failing embedded graph must not make shapes in keyframes
    /// (including other layers) disappear from the interactive Stage.
    #[test]
    fn invalid_composecraft_fx_keeps_existing_stage_geometry_visible() {
        let plain = sample::demo();
        let mut with_fx = plain.clone();
        let target = with_fx.timeline(0).layers.iter().find(|layer| layer.name == "Sun").map(|layer| layer.id).expect("demo sun layer");
        let layer = with_fx.timeline_mut(0).layer_mut(target).expect("demo sun layer");
        layer.fx_stack.push(anicraft_doc::LayerFx {
            instance_id: 1,
            package: anicraft_doc::COMPOSECRAFT_FX_PACKAGE.into(),
            enabled: true,
            parameters: std::collections::BTreeMap::new(),
        });
        let expected = render_job(&job(&plain, 11, 9));
        let image = render_job(&job(&with_fx, 12, 9));
        assert!(expected.error.is_none());
        assert!(image.error.is_none(), "Stage may display the unfiltered preview: {:?}", image.error);
        assert_eq!(image.rgba_premul, expected.rgba_premul, "unrelated keyed shapes must survive an invalid effect");
        assert!(image.fallback.as_deref().is_some_and(|message| message.starts_with("ComposeCraft FX error:")));
        #[cfg(not(target_arch = "wasm32"))]
        assert!(matches!(anicraft_render::render_frame(&with_fx, 9, 0.25), Err(anicraft_render::RenderError::Composition(_))), "export must not silently omit a failed effect");
    }

    /// The composition's Crop coordinates are native Stage pixels. A 4px-wide
    /// crop must not restart at x=0 in the right tile, even when the user zooms.
    /// This caught the visible vertical seam in an AniCraft / ComposeCraft scene.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn embedded_crop_is_independent_of_stage_zoom_and_tile_origin() {
        use anicraft_doc::{ColorEffect, Element, ElementId, ElementKind, Keyframe, LayerFx, Paint, Rgba, Shape};
        use anicraft_geom::Path;
        use std::collections::BTreeMap;

        let mut doc = Document::default();
        doc.stage.width = 8;
        doc.stage.height = 4;
        let layer_id = doc.timeline(0).layers[0].id;
        let mut keyframe = Keyframe::new(1, 1);
        keyframe.elements.push(Arc::new(Element {
            id: ElementId(41), name: String::new(), transform: Affine::IDENTITY,
            color: ColorEffect::default(),
            kind: ElementKind::Shape(Shape::filled(Path::rect(0.0, 0.0, 8.0, 4.0), Paint::Solid(Rgba::new(1.0, 0.2, 0.0, 1.0)))),
        }));
        doc.timeline_mut(0).layer_mut(layer_id).expect("default layer").keyframes = vec![Arc::new(keyframe)];
        let mut script = composecraft_runtime::template(8, 4).expect("identity graph");
        let (mut graph, boundaries) = composecraft_runtime::validate_script(&script).expect("graph is valid");
        let crop = graph.graph.add(composition_core::NodeOp::Crop { x: 0, y: 0, width: 4, height: 4 }, "Crop").expect("crop node");
        graph.graph.connect(boundaries.reader, crop, 0).expect("crop source");
        graph.graph.connect(crop, boundaries.writer, 0).expect("crop result");
        script["graph"] = serde_json::to_value(&graph.graph).expect("serialize graph");
        doc.timeline_mut(0).layer_mut(layer_id).expect("default layer").fx_stack.push(LayerFx {
            instance_id: 63, package: anicraft_doc::COMPOSECRAFT_FX_PACKAGE.into(), enabled: true,
            parameters: BTreeMap::from([("script".into(), script)]),
        });
        let bg = None;
        let left = View { transform: Affine::IDENTITY, width: 4, height: 4, background: bg };
        let right = View { transform: Affine::translate(-4.0, 0.0), width: 4, height: 4, background: bg };
        let full = View { transform: Affine::IDENTITY, width: 8, height: 4, background: bg };
        let left_image = render_job(&make_job(101, &doc, 1, left, None));
        let right_image = render_job(&make_job(101, &doc, 1, right, None));
        let full_image = render_job(&make_job(101, &doc, 1, full, None));
        assert!(left_image.error.is_none() && right_image.error.is_none() && full_image.error.is_none());
        let referenced_left = render_reference_fixed_fx(&doc, 0, 1, &left, false).expect("referenced scene at left viewport");
        let referenced_right = render_reference_fixed_fx(&doc, 0, 1, &right, false).expect("referenced scene at right viewport");
        assert_eq!(referenced_left.to_premul_rgba8(), left_image.rgba_premul, "reference cannot rerun Crop against its viewport");
        assert_eq!(referenced_right.to_premul_rgba8(), right_image.rgba_premul, "reference cannot restart the effect at tile zero");
        assert!(left_image.rgba_premul.chunks_exact(4).all(|pixel| pixel[3] >= 254), "left crop must remain visible");
        assert!(right_image.rgba_premul.chunks_exact(4).all(|pixel| pixel[3] == 0), "right tile cannot run its own crop");
        for row in 0..4usize {
            assert_eq!(&left_image.rgba_premul[row * 16..(row + 1) * 16], &full_image.rgba_premul[row * 32..row * 32 + 16]);
            assert_eq!(&right_image.rgba_premul[row * 16..(row + 1) * 16], &full_image.rgba_premul[row * 32 + 16..(row + 1) * 32]);
        }
        // A cold multi-tile batch must not lock out its own nested Rayon work.
        let jobs = vec![make_job(102, &doc, 1, left, None), make_job(102, &doc, 1, right, None)];
        let pool = rayon::ThreadPoolBuilder::new().num_threads(2).build().expect("test pool");
        let images = pool.install(|| render_batch(&jobs));
        assert_eq!(images[0].rgba_premul, left_image.rgba_premul);
        assert_eq!(images[1].rgba_premul, right_image.rgba_premul);
        let zoomed_right = View { transform: Affine::translate(-8.0, 0.0).mul(&Affine::scale(2.0, 2.0)), width: 8, height: 8, background: bg };
        let zoomed_image = render_job(&make_job(101, &doc, 1, zoomed_right, None));
        assert!(zoomed_image.error.is_none());
        assert!(zoomed_image.rgba_premul.chunks_exact(4).all(|pixel| pixel[3] == 0), "zooming cannot change Crop output bounds");
    }

    #[test]
    fn fixed_stage_sampling_respects_native_transparent_cells() {
        let mut stage = Pixmap::new(3, 1).expect("small test raster");
        stage.data = vec![[1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0], [0.0; 4]];
        assert_eq!(sample_fixed_fx(&stage, Vec2::new(1.0, 0.5)), [0.5, 0.5, 0.0, 1.0], "interior filtering remains bilinear");
        assert_eq!(sample_fixed_fx(&stage, Vec2::new(2.0, 0.5)), [0.0; 4], "native crop edge");
        assert_eq!(sample_fixed_fx(&stage, Vec2::new(2.25, 0.5)), [0.0; 4], "no alpha outside native support");
        assert!(sample_fixed_fx(&stage, Vec2::new(1.75, 0.5))[3] > 0.0);
    }

    #[test]
    fn fixed_stage_presentation_matches_tiles_at_fractional_zoom() {
        let mut full = Pixmap::new(8, 6).expect("small test image");
        for y in 0..6u32 {
            for x in 0..8u32 {
                full.data[(y * 8 + x) as usize] = [x as f32 / 8.0, y as f32 / 6.0, 0.25, 1.0];
            }
        }
        let zoom = 1.5;
        let scale = Affine::scale(zoom, zoom);
        let all = View { transform: scale, width: 12, height: 9, background: None };
        let right = View { transform: Affine::translate(-6.0, 0.0).mul(&scale), width: 6, height: 9, background: None };
        let complete = present_fixed_fx_stage(&full, &all).expect("complete presentation");
        let tile = present_fixed_fx_stage(&full, &right).expect("tile presentation");
        for y in 0..9usize {
            for x in 0..6usize {
                let expected = complete.pixel((x + 6) as u32, y as u32).expect("pixel");
                let actual = tile.pixel(x as u32, y as u32).expect("tile pixel");
                assert!(actual.iter().zip(expected).all(|(a, b)| (a - b).abs() < 0.00001));
            }
        }
    }

    #[test]
    fn worker_matches_synchronous_render() {
        let doc = sample::demo();
        let svc = RenderService::new(64 << 20, None);
        let j = job(&doc, 1, 9);
        let direct = render_job(&j);
        assert!(svc.request(j.clone()).is_none(), "first request is queued");
        let img = svc.wait_for(j.key, 10_000).unwrap();
        assert_eq!(img.rgba_premul, direct.rgba_premul);
        // second request is a cache hit
        assert!(svc.request(j).is_some());
    }

    /// Forgetting the pictures (another document is shown, ADR 0112) also covers the ones
    /// still being drawn: none of them lands in the cache afterwards.
    #[test]
    fn pictures_in_progress_are_not_kept_once_forgotten() {
        let doc = sample::demo();
        for round in 0..20u64 {
            let svc = RenderService::new(64 << 20, None);
            svc.prefetch((0..8).map(|f| job(&doc, 100 + round, f)).collect());
            // At a different moment of the worker's batch each round.
            std::thread::sleep(std::time::Duration::from_micros(round * 150));
            svc.forget_pictures();
            for _ in 0..10_000 {
                if !svc.busy() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            assert!(!svc.busy(), "the worker finished");
            assert_eq!(svc.cache_stats().0, 0, "round {round}: a picture drawn for the forgotten document was kept");
        }
    }

    #[test]
    fn render_now_is_synchronous_and_cached() {
        let doc = sample::demo();
        let svc = RenderService::new(64 << 20, None);
        let j = job(&doc, 3, 4);
        let img = svc.render_now(j.clone());
        assert_eq!(img.rgba_premul, render_job(&j).rgba_premul);
        assert!(svc.request(j).is_some(), "available to later requests without re-rendering");
    }

    /// Tiles rendered separately and stitched match one full render to within 1/255 per
    /// channel (float rounding differs at anti-aliased edges when coordinates are offset), with
    /// differences rare: no visible seams. Each tile itself is deterministic.
    #[test]
    fn stitched_tiles_match_a_full_render() {
        let doc = sample::demo();
        let z = 0.37f32; // deliberately odd zoom
        let (w, h) = ((1280.0 * z).ceil() as u32, (720.0 * z).ceil() as u32);
        let bg = Some(doc.stage.background);
        let full = render_job(&make_job(1, &doc, 13, View { transform: Affine::scale(z, z), width: w, height: h, background: bg }, None));
        let t = 128u32;
        let mut jobs = Vec::new();
        for ty in 0..h.div_ceil(t) {
            for tx in 0..w.div_ceil(t) {
                let view = View {
                    transform: Affine::translate(-((tx * t) as f32), -((ty * t) as f32)).mul(&Affine::scale(z, z)),
                    width: t.min(w - tx * t),
                    height: t.min(h - ty * t),
                    background: bg,
                };
                jobs.push((tx, ty, make_job(1, &doc, 13, view, None)));
            }
        }
        let batch: Vec<FrameJob> = jobs.iter().map(|(_, _, j)| j.clone()).collect();
        let imgs = render_batch(&batch);
        assert!(jobs.windows(2).all(|p| p[0].2.scene == p[1].2.scene), "one scene for all tiles");
        let (mut differing, mut total) = (0usize, 0usize);
        for ((tx, ty, _), img) in jobs.iter().zip(&imgs) {
            for y in 0..img.height {
                for x in 0..img.width {
                    let (gx, gy) = (tx * t + x, ty * t + y);
                    let a = ((y * img.width + x) * 4) as usize;
                    let b = ((gy * w + gx) * 4) as usize;
                    let (p, q) = (&img.rgba_premul[a..a + 4], &full.rgba_premul[b..b + 4]);
                    let d = p.iter().zip(q).map(|(u, v)| u.abs_diff(*v)).max().unwrap_or(0);
                    assert!(d <= 1, "tile ({tx},{ty}) px ({x},{y}): {p:?} vs {q:?}");
                    differing += usize::from(d > 0);
                    total += 1;
                }
            }
        }
        assert!(differing * 200 < total, "{differing} of {total} pixels differ (by 1/255)");
        // determinism: the same tile twice gives the same bytes
        assert_eq!(render_batch(&batch[..1])[0].rgba_premul, imgs[0].rgba_premul);
    }

    #[test]
    fn batches_replace_pending_work_and_complete() {
        let doc = sample::demo();
        let svc = RenderService::new(64 << 20, None);
        let first: Vec<FrameJob> = (0..8).map(|f| job(&doc, 7, f)).collect();
        let second: Vec<FrameJob> = (20..24).map(|f| job(&doc, 7, f)).collect();
        let keys: Vec<u64> = second.iter().map(|j| j.key).collect();
        let _ = svc.request_batch(first);
        let r = svc.request_batch(second);
        assert!(r.iter().all(Option::is_none));
        for k in keys {
            assert!(svc.wait_for(k, 10_000).is_some(), "the latest batch is always rendered");
        }
    }

    #[test]
    fn prefetch_fills_cache() {
        let doc = sample::demo();
        let svc = RenderService::new(64 << 20, None);
        let jobs: Vec<FrameJob> = (0..6).map(|f| job(&doc, 2, f)).collect();
        let keys: Vec<u64> = jobs.iter().map(|j| j.key).collect();
        svc.prefetch(jobs);
        for k in keys {
            assert!(svc.wait_for(k, 10_000).is_some());
        }
    }

    #[test]
    fn a_rasterizer_draws_what_it_can_and_the_oracle_the_rest() {
        let doc = sample::demo();
        let svc = RenderService::new(64 << 20, None);
        let view = View { transform: Affine::scale(0.25, 0.25), width: 320, height: 180, background: Some(doc.stage.background) };
        let cpu = svc.job(1, &doc, 9, view, None);
        assert_eq!(cpu.key, make_job(1, &doc, 9, view, None).key, "no rasterizer: the oracle's keys");
        // A stand-in GPU that paints everything one colour, and refuses onion-skinned frames.
        let plain = display_list_with_onion(&doc, 9, None).items.len();
        let flat: Rasterizer = Arc::new(move |_, dl: &DisplayList, v: &View| {
            if dl.items.len() > plain {
                return Err("too much".into());
            }
            Ok((Raster::Premul8([10u8, 20, 30, 255].repeat(v.width as usize * v.height as usize)), RenderStats::default()))
        });
        svc.set_rasterizer(Some(flat));
        assert!(svc.has_rasterizer());
        let gpu = svc.job(1, &doc, 9, view, None);
        assert_ne!(gpu.key, cpu.key, "pictures are keyed by who drew them");
        let img = svc.render_now(gpu.clone());
        assert!(img.gpu && img.fallback.is_none() && img.rgba_premul[..4] == [10, 20, 30, 255]);
        // What it refuses, the oracle draws, saying why.
        let onion = svc.job(1, &doc, 9, view, Some(&OnionSkin::default()));
        let img = svc.render_now(onion.clone());
        assert!(!img.gpu && img.fallback.as_deref() == Some("too much"));
        assert_eq!(img.rgba_premul, render_job(&make_job(1, &doc, 9, view, Some(&OnionSkin::default()))).rgba_premul);
        // Through the worker too; and a job made for an older rasterizer is drawn by the oracle.
        let ahead = svc.job(1, &doc, 10, view, None);
        svc.prefetch(vec![ahead.clone()]);
        assert!(svc.wait_for(ahead.key, 10_000).is_some_and(|i| i.gpu));
        svc.set_rasterizer(None);
        let stale = FrameJob { key: 77, ..ahead };
        assert!(!render_batch_by(&[stale], &svc.slot())[0].gpu);
        assert_eq!(svc.job(1, &doc, 9, view, None).key, cpu.key, "back to the oracle's keys");
    }

    #[test]
    fn motion_blur_preview_bypasses_sharp_gpu_and_matches_cpu_shutter() {
        let mut doc = sample::demo();
        let id = doc.timeline(0).layers.iter().find(|l| matches!(l.kind, anicraft_doc::LayerKind::Normal | anicraft_doc::LayerKind::Armature)).map(|l| l.id);
        let Some(layer) = id.and_then(|id| doc.timeline_mut(0).layer_mut(id)) else { return };
        layer.motion_blur.enabled = true;
        layer.motion_blur.shutter = 2.0;
        layer.motion_blur.samples = 8;
        let view = View { transform: Affine::scale(0.25, 0.25), width: 320, height: 180, background: Some(doc.stage.background) };
        let job = make_job(45, &doc, 6, view, None);
        let fake_gpu: Rasterizer = Arc::new(|_, _, v| Ok((Raster::Premul8(vec![255; v.width as usize * v.height as usize * 4]), RenderStats::default())));
        let img = render_job_by(&job, &job.display_list(), Some(&fake_gpu));
        assert!(!img.gpu, "the Stage must not use a sharp GPU image for a blurred layer");
        assert!(img.error.is_none(), "the CPU temporal preview must render successfully: {:?}", img.error);
        let expected = anicraft_render::motion_blur::render_view_motion_blur(&doc, 6, &view, false).unwrap();
        assert_eq!(img.rgba_premul, expected.to_premul_rgba8());
    }

    #[test]
    fn static_holds_share_cached_tiles_but_mixed_frames_do_not() {
        use anicraft_doc::{Layer, LayerId};
        let mut doc = Document::default();
        let id = doc.timeline(0).layers[0].id;
        doc.timeline_mut(0).layer_mut(id).unwrap().keyframe_mut(0).unwrap().duration = 12;
        let a = job(&doc, 43, 2);
        let b = job(&doc, 43, 9);
        assert_eq!(a.key, b.key, "unmodified held artwork uses one cached picture");
        assert_eq!(static_hold_source(&doc, 9), static_hold_source(&doc, 2));
        // A second layer with independent duration invalidates a whole-frame alias.
        let mut moving = Layer::new(LayerId(9601), "Animated");
        moving.keyframe_mut(0).unwrap().duration = 1;
        doc.timeline_mut(0).layers.push(Arc::new(moving));
        assert_ne!(job(&doc, 43, 2).key, job(&doc, 43, 0).key);
    }

    #[test]
    fn resident_frames_and_shared_holds_outlast_disposable_tiles() {
        let img = |key, frame| Arc::new(FrameImage {
            key, set: 55, frame, width: 1, height: 1, rgba_premul: vec![0; 800],
            native: None, ms: 0.0, stats: RenderStats::default(), error: None, gpu: false, fallback: None,
        });
        let cost_two = cost(&img(1, 0)).0 * 2;
        let mut c = FrameCache::new(cost_two);
        c.track_frame(55, 0, vec![1, 2], false);
        c.insert(img(1, 0));
        assert!(c.ready_frames(55, 0, 0).is_empty(), "incomplete frame must not be green");
        c.track_frame(55, 1, vec![1], true);
        c.insert(img(2, 0));
        assert_eq!(c.ready_frames(55, 0, 1).len(), 2);
        c.insert(img(3, 2));
        assert!(c.contains(1) && c.contains(3) && !c.contains(2), "ordinary image is evicted before shared hold source");
        assert_eq!(c.ready_frames(55, 0, 1), vec![1]);
        c.resize_budget(cost(&img(1, 0)).0);
        assert!(c.bytes() <= cost(&img(1, 0)).0);
        c.clear();
        assert!(c.ready_frames(55, 0, 1).is_empty());
    }

    #[test]
    fn cache_respects_budget_lru() {
        let mut c = FrameCache::new(3 * 1000);
        for k in 0..10u64 {
            c.insert(Arc::new(FrameImage { key: k, set: 0, frame: 0, width: 0, height: 0, rgba_premul: vec![0; 800], native: None, ms: 0.0, stats: RenderStats::default(), error: None, gpu: false, fallback: None }));
        }
        assert!(c.bytes() <= 3000);
        assert!(c.contains(9) && !c.contains(0));
    }

    #[test]
    fn usd_free_backdrop_stays_cached_while_the_moving_stage_state_changes() {
        let mut cache = FrameCache::new(1 << 20);
        let image = |key, set| Arc::new(FrameImage {
            key, set, frame: 0, width: 1, height: 1, rgba_premul: vec![0; 4],
            native: None, ms: 0.0, stats: RenderStats::default(),
            error: None, gpu: false, fallback: None,
        });
        cache.show_with_secondary(11, Some(90));
        cache.insert(image(1, 11));
        cache.insert(image(2, 90));
        assert!(cache.contains(2), "the worker must be allowed to cache the clean backdrop");
        for moved_state in 12..20 {
            cache.show_with_secondary(moved_state, Some(90));
            assert!(cache.contains(2), "the same backdrop survives every pointer movement");
            cache.insert(image(moved_state, moved_state));
            assert!(cache.contains(2));
        }
        cache.show(42);
        cache.show(43);
        assert!(!cache.contains(2), "the clean backdrop is released after normal Stage use resumes");
    }

    #[test]
    fn gpu_pictures_have_a_budget_of_their_own() {
        // 10 × 10 pictures on the GPU (400 bytes each) under a 1,000-byte GPU budget: the
        // oldest GPU pictures go, the ones in memory stay.
        let mut c = FrameCache::new(1 << 20);
        c.native_budget_bytes = 1000;
        let img = |k: u64, native: bool| {
            let n: Option<NativeImage> = native.then(|| Arc::new(k) as NativeImage);
            Arc::new(FrameImage { key: k, set: 0, frame: 0, width: 10, height: 10, rgba_premul: if native { Vec::new() } else { vec![0; 400] }, native: n, ms: 0.0, stats: RenderStats::default(), error: None, gpu: native, fallback: None })
        };
        c.insert(img(100, false));
        for k in 0..5 {
            c.insert(img(k, true));
        }
        assert!(c.native_bytes() <= 1000 && c.contains(4) && c.contains(3) && !c.contains(0));
        assert!(c.contains(100), "pictures in memory are not evicted for GPU memory");
        // Replacing a picture does not count it twice.
        c.insert(img(4, true));
        assert_eq!(c.native_bytes(), 800);
    }

    #[test]
    fn a_rasterizer_may_keep_its_pictures_on_the_gpu() {
        let doc = sample::demo();
        let svc = RenderService::new(64 << 20, None);
        let view = View { transform: Affine::scale(0.25, 0.25), width: 320, height: 180, background: Some(doc.stage.background) };
        // A stand-in that keeps its picture as a number, and gets the size wrong once.
        let wrong = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let w2 = wrong.clone();
        let native: Rasterizer = Arc::new(move |_, _: &DisplayList, v: &View| {
            let bad = w2.load(std::sync::atomic::Ordering::Relaxed);
            Ok((Raster::Native { image: Arc::new(7u32), width: v.width + u32::from(bad), height: v.height }, RenderStats::default()))
        });
        svc.set_rasterizer(Some(native));
        let img = svc.render_now(svc.job(1, &doc, 3, view, None));
        assert!(img.gpu && img.rgba_premul.is_empty());
        assert_eq!(img.native.as_ref().and_then(|n| n.downcast_ref::<u32>()), Some(&7));
        wrong.store(true, std::sync::atomic::Ordering::Relaxed);
        let img = svc.render_now(svc.job(1, &doc, 4, view, None));
        assert!(!img.gpu && img.native.is_none() && img.fallback.as_deref() == Some("the GPU returned a wrong-sized image"));
        assert_eq!(img.rgba_premul.len(), 320 * 180 * 4, "the oracle drew it instead");
    }

    #[test]
    fn zoom_preview_reduces_native_raster_density_instead_of_dropping_artwork() {
        let mut scales = Vec::new();
        let shown = native_preview_with_fallback(5.27, |scale| {
            scales.push(scale);
            // Two previews each require ~1 MP at native size. Beyond ~2.8x
            // their combined raster exceeds the scene's 16 MP cap.
            DisplayList { left_out: scale > 2.8, ..Default::default() }
        });
        assert!(!shown.left_out, "the completed Stage picture may not omit artwork");
        assert_eq!(scales.len(), 2, "stop once the scene fits the raster budget");
        assert!(scales[0] > scales[1] && scales[1] > 1.0,
            "reduce sampling quality while retaining more detail than the base raster");
    }

    #[test]
    fn native_preview_at_base_density_does_not_hide_a_real_scene_limit() {
        let mut tries = 0usize;
        let shown = native_preview_with_fallback(8.0, |_| {
            tries += 1;
            DisplayList { left_out: true, ..Default::default() }
        });
        assert!(shown.left_out, "do not conceal errors that also affect the native-resolution scene");
        assert_eq!(tries, 4, "fall back to native resolution exactly once, without an infinite retry");
    }

    #[test]
    fn native_preview_zoom_is_part_of_both_tile_and_scene_cache_keys() {
        let doc = sample::demo();
        let view = View { transform: Affine::IDENTITY, width: 320, height: 180, background: Some(doc.stage.background) };
        let baseline = make_job(1, &doc, 1, view, None);
        let zoomed = baseline.clone().with_native_scale(2.0);
        assert_ne!(zoomed.scene, baseline.scene, "different NURBS raster density needs fresh evaluated geometry");
        assert_ne!(zoomed.key, baseline.key, "the Stage must not reuse a previous zoom's tile");
        assert_eq!(zoomed.key, baseline.clone().with_native_scale(2.0).key);
        assert_eq!(baseline.key, baseline.clone().with_native_scale(1.0).key, "export and default preview remain unchanged");
    }

    #[test]
    fn keys_distinguish_state_frame_and_view() {
        let doc = sample::demo();
        let a = job(&doc, 1, 0).key;
        assert_ne!(a, job(&doc, 2, 0).key);
        assert_ne!(a, job(&doc, 1, 1).key);
        assert_eq!(a, job(&doc, 1, 0).key);
    }

    #[test]
    fn onion_adds_neighbour_frames() {
        let doc = sample::demo();
        let plain = display_list_with_onion(&doc, 10, None).items.len();
        let onion = display_list_with_onion(&doc, 10, Some(&OnionSkin::default())).items.len();
        // ±2 frames of every unlocked layer (Animate doesn't onion-skin locked ones).
        let tl = doc.timeline(0);
        let unlocked = display_list_with_onion(&doc, 10, None).items.iter().filter(|i| tl.layer(i.layer).is_some_and(|l| !l.locked)).count();
        assert!(unlocked < plain, "the sample has a locked layer");
        assert_eq!(onion, plain + 4 * unlocked);
    }
}
