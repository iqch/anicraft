//! Timeline evaluation: `(document, frame) -> DisplayList`. Pure, deterministic, no caching.

use crate::camera::Camera;
use crate::nine_slice::Slicing;
use crate::player::PlayerState;
use crate::{ColorTransform, Document, Element, ElementId, ElementKind, Layer, LayerId, LayerKind, MaskMode, Paint, Rgba, Shape, Stroke, SymbolId, SymbolKind, Timeline, TweenKind};
use anicraft_geom::walk::PathWalk;
use anicraft_geom::{Affine, FillRule, Path, Vec2};
use std::borrow::Cow;
use crate::native_nurbs::{NativeOwner, NativePlacement};
use std::cell::Cell;
use std::sync::Arc;
use rayon::prelude::*;

/// Symbols nested deeper than this are not drawn (guards cyclic libraries).
pub const MAX_SYMBOL_DEPTH: usize = 32;

/// The work one evaluation (or one bounds query) may do, nested symbols and groups included
/// (ADR 0128). The depth cap alone leaves a symbol holding two instances of the next, 32 deep,
/// to expand 2^32 times, which no file may make AniCraft do: past the allowance the rest is
/// left out, so a hostile or damaged document draws in part instead of hanging or running
/// out of memory, and the result says so ([`DisplayList::left_out`]). Real scenes stay far
/// below it (the heaviest benchmark has 50,000 shapes).
///
/// A unit is one element or one layer visited. A shape costs one more for every
/// [`PATH_COMMANDS_PER_UNIT`] commands of its outline, and finding a symbol one more for every
/// [`LIBRARY_ENTRIES_PER_UNIT`] library entries passed, so neither a huge outline nor a huge
/// library, repeated by nesting, multiplies the work past what the allowance stands for.
pub const MAX_EVAL_ELEMENTS: u32 = 1_000_000;

/// A shape's outline costs one unit of work for each this many path commands.
pub const PATH_COMMANDS_PER_UNIT: usize = 256;

/// Finding a symbol costs one unit of work for each this many library entries looked at.
pub const LIBRARY_ENTRIES_PER_UNIT: usize = 1024;

/// An allowance of work (see [`MAX_EVAL_ELEMENTS`]) shared by everything one query visits, that
/// remembers whether it ran out.
pub(crate) struct Work {
    left: Cell<u32>,
    ran_out: Cell<bool>,
    native_pixels: Cell<u64>,
}

impl Work {
    pub(crate) fn new(units: u32) -> Work {
        Work { left: Cell::new(units), ran_out: Cell::new(false), native_pixels: Cell::new(0) }
    }

    /// Takes `units`; `false` once the allowance is spent (and from then on).
    pub(crate) fn spend(&self, units: u32) -> bool {
        match self.left.get().checked_sub(units) {
            Some(left) if !self.ran_out.get() => {
                self.left.set(left);
                true
            }
            _ => {
                self.left.set(0);
                self.ran_out.set(true);
                false
            }
        }
    }

    /// Keep all ephemeral bitmap previews in one evaluation below 64 MB, including
    /// nested symbol instances. Large native scenes need tiled/streaming evaluation.
    pub(crate) fn native_pixels(&self, count: u64) -> bool {
        let Some(total) = self.native_pixels.get().checked_add(count) else {
            self.ran_out.set(true);
            return false;
        };
        if total > 16_000_000 {
            self.ran_out.set(true);
            return false;
        }
        self.native_pixels.set(total);
        true
    }

    /// Something was left out because the allowance was spent.
    pub(crate) fn ran_out(&self) -> bool {
        self.ran_out.get()
    }

    /// Takes what visiting `el` costs.
    pub(crate) fn visit(&self, el: &Element) -> bool {
        let outline = match &el.kind {
            ElementKind::Shape(s) => s.path.cmds.len() / PATH_COMMANDS_PER_UNIT,
            _ => 0,
        };
        self.spend(u32::try_from(outline).unwrap_or(u32::MAX).saturating_add(1))
    }

    /// The library symbol `id`, paid for by how far into the library it is.
    pub(crate) fn symbol<'d>(&self, doc: &'d Document, id: SymbolId) -> Option<&'d crate::Symbol> {
        let at = doc.library.iter().chain(doc.resolved_symbols.iter()).position(|s| s.id == id);
        let passed = at.unwrap_or(doc.library.len().saturating_add(doc.resolved_symbols.len())) / LIBRARY_ENTRIES_PER_UNIT;
        if passed > 0 && !self.spend(u32::try_from(passed).unwrap_or(u32::MAX)) {
            return None;
        }
        at.and_then(|i| {
            if i < doc.library.len() { doc.library.get(i) } else { doc.resolved_symbols.get(i - doc.library.len()) }
        }).map(|s| &**s)
    }
}

/// One shape to draw, fully resolved to stage space.
#[derive(Clone, Debug)]
pub struct DisplayItem {
    pub path: Arc<Path>,
    /// Local → stage transform.
    pub transform: Affine,
    pub fill: Option<Paint>,
    pub stroke: Option<Stroke>,
    pub fill_rule: FillRule,
    /// The colour transform of every instance around it, composed (ADR 0056).
    pub color: ColorTransform,
    /// The top-level layer and element this item came from (for picking).
    pub layer: LayerId,
    pub element: ElementId,
    /// Outline-only display (layer outline mode).
    pub outline: Option<Rgba>,
    /// Drawn only inside this clip (an index into [`DisplayList::clip_parents`]).
    pub clip: Option<u32>,
    /// Mask artwork: not drawn; it forms this clip: its fill area (strokes and opacity
    /// ignored), or for a soft clip ([`DisplayList::clip_mode`]) its opacity or brightness as
    /// drawn.
    pub masks: Option<u32>,
    /// Guide artwork: shown while editing, never in output.
    pub guide: bool,
    /// The innermost group this item fades with (see [`DisplayList::groups`]); `color`
    /// leaves out the groups' opacity.
    pub group: Option<u32>,
    /// The decoded pixels a [`Paint::Bitmap`] fill shows (shared, never copied).
    pub image: Option<Arc<crate::Pixels>>,
    /// Whether `image` is filtered between its pixels (the bitmap's Allow Smoothing, ADR 0050);
    /// off, each pixel is a hard-edged square.
    pub smooth: bool,
    /// A warped bitmap fill (ADR 0079): the mesh, in the item's local space, that carries the
    /// image as drawn (`rest`) to where it shows (`shown`); renderers draw the image through
    /// its triangles. `None` for everything else (a warped shape's path is already bent).
    pub warp: Option<Arc<crate::warp::WarpMesh>>,
}

/// Back-to-front list of shapes.
#[derive(Clone, Debug, Default)]
pub struct DisplayList {
    pub items: Vec<DisplayItem>,
    /// Editor-only skeleton guides, never rasterized or exported as artwork.
    pub clip_bones: Vec<(Vec2, Vec2, Rgba, Rgba, f32, f32)>,
    /// One entry per clip: the enclosing clip it is intersected with. A parent always has a
    /// lower index than its children. A clip with no mask artwork hides everything in it.
    pub clip_parents: Vec<Option<u32>>,
    /// How each clip's artwork reveals (ADR 0070), by clip index. Sparse: a clip past its end
    /// is [`MaskMode::Coverage`], so lists that don't care leave it empty.
    pub clip_modes: Vec<MaskMode>,
    /// Groups that fade as one: a symbol instance with an opacity below 1 composites its
    /// items together, then blends the result at `alpha`, so overlapping parts don't show
    /// through each other. A group's items are one unbroken run of `items`, nested runs for
    /// nested groups; a parent always has a lower index.
    pub groups: Vec<Group>,
    /// Links on text (ADR 0085): `(item, url)` for each item drawing characters that link
    /// somewhere, in item order. Sparse: most lists have none.
    pub links: Vec<(u32, Arc<str>)>,
    /// The frame's allowance of work ([`MAX_EVAL_ELEMENTS`]) ran out, so artwork is missing
    /// from this list: whoever shows or exports it says so instead of passing it off as the
    /// whole frame (ADR 0128).
    pub left_out: bool,
}

/// A group that fades as one (see [`DisplayList::groups`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub parent: Option<u32>,
    pub alpha: f32,
    /// How the group's composited pixels combine with what is below.
    pub blend: crate::BlendMode,
    /// Filters applied to the group's composited pixels, in order (empty for most groups).
    pub filters: Arc<[crate::Filter]>,
    /// The clip in force where the instance is: a filtered group is clipped after filtering.
    pub clip: Option<u32>,
}

impl DisplayList {
    /// How clip `c`'s artwork reveals (coverage when unset).
    pub fn clip_mode(&self, c: u32) -> MaskMode {
        self.clip_modes.get(c as usize).copied().unwrap_or_default()
    }

    /// Sets clip `c`'s mode (only a soft mode is stored; coverage stays implicit).
    pub fn set_clip_mode(&mut self, c: u32, mode: MaskMode) {
        let i = c as usize;
        if mode.is_soft() && i < self.clip_parents.len() {
            if self.clip_modes.len() <= i {
                self.clip_modes.resize(i + 1, MaskMode::Coverage);
            }
            if let Some(m) = self.clip_modes.get_mut(i) {
                *m = mode;
            }
        }
    }

    /// The opacity an item ends up with: its own times every group's it is in (what an item
    /// looks like when nothing overlaps it; also what picking and outlines use).
    pub fn effective_alpha(&self, item: &DisplayItem) -> f32 {
        let mut a = item.color.opacity();
        let mut g = item.group;
        for _ in 0..self.groups.len() {
            let Some(id) = g else { break };
            let Some(grp) = self.groups.get(id as usize) else { break };
            a *= grp.alpha;
            g = grp.parent.filter(|&p| p < id);
        }
        a
    }

    /// Whether stage point `p` lies inside clip `clip` (and every clip enclosing it): the test
    /// that keeps masked-away parts of a shape from being picked.
    pub fn clip_contains(&self, clip: u32, p: anicraft_geom::Vec2) -> bool {
        let mut c = Some(clip);
        for _ in 0..self.clip_parents.len() {
            let Some(id) = c else { return true };
            if !self.items.iter().any(|i| i.masks == Some(id) && i.fill.is_some() && i.path.contains(p, &i.transform, i.fill_rule)) {
                return false;
            }
            c = self.clip_parents.get(id as usize).copied().flatten().filter(|&q| q < id);
        }
        c.is_none()
    }

    /// Appends `other`'s items (drawn on top), renumbering its clips and groups.
    pub fn append(&mut self, other: DisplayList) {
        let base = self.clip_parents.len() as u32;
        let shift = |c: Option<u32>| c.map(|c| c + base);
        let gbase = self.groups.len() as u32;
        let gshift = |g: Option<u32>| g.map(|g| g + gbase);
        self.clip_parents.extend(other.clip_parents.into_iter().map(shift));
        for (i, m) in other.clip_modes.into_iter().enumerate() {
            self.set_clip_mode(base + i as u32, m);
        }
        self.groups.extend(other.groups.into_iter().map(|g| Group { parent: gshift(g.parent), alpha: g.alpha, blend: g.blend, filters: g.filters, clip: shift(g.clip) }));
        self.left_out |= other.left_out;
        self.clip_bones.extend(other.clip_bones);
        let ibase = self.items.len() as u32;
        self.links.extend(other.links.into_iter().map(|(i, u)| (i + ibase, u)));
        self.items.extend(other.items.into_iter().map(|mut i| {
            i.clip = shift(i.clip);
            i.masks = shift(i.masks);
            i.group = gshift(i.group);
            i
        }));
    }
}

/// Evaluates movie frame `frame` (0-based): the scenes play one after the other, each seen
/// through its camera (ADR 0027). This is what every export draws.
pub fn evaluate(doc: &Document, frame: u32) -> DisplayList {
    let (scene, local) = doc.locate(frame);
    evaluate_scene_camera(doc, scene, local)
}

/// Evaluates scene `scene`'s timeline at its own `frame` in stage space, the camera not
/// applied: what the stage shows while editing (and what picking and bounds use).
pub fn evaluate_scene(doc: &Document, scene: usize, frame: u32) -> DisplayList {
    let mut out = DisplayList::default();
    let work = Work::new(MAX_EVAL_ELEMENTS);
    eval_timeline(doc, doc.timeline(scene), frame, &Ctx::top(Affine::IDENTITY, &work), &mut out, None, None);
    out.left_out |= work.ran_out();
    out
}

/// A symbol's timeline at its own `frame`, in the symbol's space, as the stage edits it while the
/// symbol is open for editing (ADR 0045): what picking and bounds use then. Its layers are the
/// top-level ones, as a scene's are in [`evaluate_scene`].
pub fn evaluate_timeline(doc: &Document, tl: &Timeline, frame: u32) -> DisplayList {
    let mut out = DisplayList::default();
    let work = Work::new(MAX_EVAL_ELEMENTS);
    eval_timeline(doc, tl, frame, &Ctx::top(Affine::IDENTITY, &work), &mut out, None, None);
    out.left_out |= work.ran_out();
    out
}

/// [`evaluate_timeline`] placed by `xf` (symbol space to stage space): what an instance of the
/// timeline at `xf` shows, but with the timeline's own layers as the top-level ones, so each item
/// still says which of them it is on. The stage draws a symbol open in place this way when onion
/// skin or Edit Multiple Frames composes its frames (ADR 0051).
pub fn evaluate_timeline_at(doc: &Document, tl: &Timeline, frame: u32, xf: Affine) -> DisplayList {
    let mut out = DisplayList::default();
    let work = Work::new(MAX_EVAL_ELEMENTS);
    eval_timeline(doc, tl, frame, &Ctx::top(xf, &work), &mut out, None, None);
    out.left_out |= work.ran_out();
    out
}

fn external_drivers(doc:&Document,tl:&Timeline,frame:u32,parent:ElementId,xf:Affine,view:Affine,
    outer:Option<crate::puppet::Scope<'_>>,scope:Option<crate::puppet::Scope<'_>>)->Vec<(ElementId,Affine)> {
    let mut result=Vec::new();
    let Some(scope)=scope else{return result};
    let Some(inv)=xf.inverse() else{return result};
    for (_,_,clip) in scope.drivers(){
        if clip.0==0 || clip==parent || result.iter().any(|(id,_)|*id==clip){continue;}
        if let Some(world)=clip_effector_transform(doc,tl,frame,clip,outer){
            result.push((clip,inv.mul(&view).mul(&world)));
        }
    }
    result
}

// Every consumer receives the already sampled host values. Keep callback output
// transient and use the same instance path for player, picking and drawing.
pub(crate) fn puppet_sample<'a>(doc:&Document, sym:&crate::Symbol, timing:&'a crate::MovieClipTiming, frame:u32, instance:&[u64]) -> Cow<'a,crate::MovieClipTiming> {
    #[cfg(all(feature="puppet-python",not(target_arch="wasm32")))]
    if let Some(result)=crate::puppet_auto::evaluate(doc,sym,timing,frame,instance) {
        return Cow::Owned(result);
    }
    #[cfg(not(all(feature="puppet-python",not(target_arch="wasm32"))))]
    let _=(doc,sym,frame,instance);
    Cow::Borrowed(timing)
}

/// Evaluate placed child geometry for stage picking in the same host frame as the display list.
pub fn evaluate_placed_puppet(doc:&Document,tl:&Timeline,host_frame:u32,parent:&Element,controllers:bool)->DisplayList{
    let mut out=DisplayList::default();
    let ElementKind::Symbol{symbol,playback,..}=&parent.kind else{return out};
    let Some(sym)=doc.symbol(*symbol).filter(|s|crate::puppet::ready(s)) else{return out};
    let Some(frame)=playback.puppet_phase else{return out};
    let Some(key)=crate::puppet::phase(&sym.timeline,frame) else{return out};
    let layer_id=tl.layers.iter().find(|l|l.displayed_frame(host_frame).and_then(|f|l.keyframe_at(f))
        .is_some_and(|k|k.elements.iter().any(|e|e.id==parent.id))).map_or(0,|l|l.id.0);
    let path=[layer_id,parent.id.0];
    let sampled=puppet_sample(doc,sym,playback,frame,&path);
    let scope=crate::puppet::Scope::new(sym,sampled.as_ref(),frame);
    let external=external_drivers(doc,tl,host_frame,parent.id,parent.transform,Affine::IDENTITY,None,scope);
    let work=Work::new(MAX_EVAL_ELEMENTS);
    let mut cx=Ctx::top(parent.transform,&work);
    cx.depth=1;
    cx.instance_path=&path;
    cx.puppet=scope.map(|s|{let mut v=s.with_external(&external); v.host=Some((tl,LayerId(layer_id),parent.id,host_frame,sym,&path)); v});
    eval_timeline_inner(doc,&sym.timeline,frame,&cx,&mut out,None,None,controllers.then_some(key.puppet_selectable.as_slice()));
    out.left_out|=work.ran_out();
    out
}

/// Puppet child picking uses the same phase-local overrides as rendering, retaining direct child IDs.
pub fn evaluate_puppet_children(doc:&Document,sym:&crate::Symbol,timing:&crate::MovieClipTiming,xf:Affine)->DisplayList {
    let mut out=DisplayList::default();let Some(frame)=timing.puppet_phase else{return out};
    if !crate::puppet::ready(sym){return out;}
    let sampled=puppet_sample(doc,sym,timing,frame,&[]);
    let timing=sampled.as_ref();
    let work=Work::new(MAX_EVAL_ELEMENTS);
    let mut cx=Ctx::top(xf,&work);cx.depth=1;cx.stage=true;cx.puppet=crate::puppet::Scope::new(sym,timing,frame);
    eval_timeline(doc,&sym.timeline,frame,&cx,&mut out,None,None);
    out.left_out|=work.ran_out();out
}

/// Evaluate only the opted-in controller layers of a placed Puppet for editor overlays.
/// Unlike a full child pick list, this does not rasterize the character's Native NURBS artwork.
pub fn evaluate_puppet_controllers(doc: &Document, sym: &crate::Symbol, timing: &crate::MovieClipTiming, xf: Affine) -> DisplayList {
    let mut out = DisplayList::default();
    let Some(frame) = timing.puppet_phase else { return out };
    if !crate::puppet::ready(sym) { return out }
    let Some(key) = crate::puppet::phase(&sym.timeline, frame) else { return out };
    if key.puppet_selectable.is_empty() { return out }
    let sampled=puppet_sample(doc,sym,timing,frame,&[]);
    let timing=sampled.as_ref();
    let work = Work::new(MAX_EVAL_ELEMENTS);
    let mut cx = Ctx::top(xf, &work);
    cx.depth = 1;
    cx.puppet = crate::puppet::Scope::new(sym, timing, frame);
    eval_timeline_inner(doc, &sym.timeline, frame, &cx, &mut out, None, None, Some(&key.puppet_selectable));
    out.left_out |= work.ran_out();
    out
}

/// Scene `scene` at its own `frame` as the movie shows it: through the scene's camera, each
/// layer shifted by its depth, the camera's tint over everything (ADR 0027). Without a camera
/// this is [`evaluate_scene`].
pub fn evaluate_scene_camera(doc: &Document, scene: usize, frame: u32) -> DisplayList {
    let tl = doc.timeline(scene);
    let mut out = DisplayList::default();
    let work = Work::new(MAX_EVAL_ELEMENTS);
    eval_timeline(doc, tl, frame, &Ctx::through(tl.camera_at(frame, &doc.stage), &work), &mut out, None, None);
    out.left_out |= work.ran_out();
    out
}

/// A scene at fractional frame time in editor-stage coordinates (without the camera).
/// Used by temporal previews; editing and picking still use integer-frame evaluation.
pub fn evaluate_scene_fractional(doc: &Document, scene: usize, time: f32) -> DisplayList {
    let time = if time.is_finite() { time.max(0.0) } else { 0.0 };
    let frame = time.floor().min(u32::MAX as f32) as u32;
    let mut out = DisplayList::default();
    let work = Work::new(MAX_EVAL_ELEMENTS);
    eval_timeline(doc, doc.timeline(scene), frame, &Ctx::top(Affine::IDENTITY, &work), &mut out, None, Some(time));
    out.left_out |= work.ran_out();
    out
}

/// Evaluates one scene at fractional frame time for temporal shutter sampling.
/// Classic and motion tweens interpolate at subframe time, including inside nested
/// Graphic and MovieClip symbols. Cameras and spring simulations remain frame-quantized.
pub fn evaluate_scene_camera_fractional(doc: &Document, scene: usize, time: f32) -> DisplayList {
    let time = if time.is_finite() { time.max(0.0) } else { 0.0 };
    let frame = time.floor().min(u32::MAX as f32) as u32;
    let tl = doc.timeline(scene);
    let mut out = DisplayList::default();
    let work = Work::new(MAX_EVAL_ELEMENTS);
    eval_timeline(doc, tl, frame, &Ctx::through(tl.camera_at(frame, &doc.stage), &work), &mut out, None, Some(time));
    out.left_out |= work.ran_out();
    out
}

/// What the player shows (ADR 0024): the scene and frame its main timeline is on, each movie
/// clip at its own playhead, buttons in their pointer state, and properties scripts set, seen
/// through the scene's camera.
pub fn evaluate_player(doc: &Document, state: &PlayerState) -> DisplayList {
    let mut out = DisplayList::default();
    let work = Work::new(MAX_EVAL_ELEMENTS);
    let play = Play { state, path: Vec::new() };
    let tl = doc.timeline(state.scene);
    eval_timeline(doc, tl, state.root.frame, &Ctx::through(tl.camera_at(state.root.frame, &doc.stage), &work), &mut out, Some(&play), None);
    out.left_out |= work.ran_out();
    out
}

/// A symbol's timeline at `frame`, drawn at `xf` (stage space): a button's hit area, or a movie
/// clip's artwork, as the player sees it when `play` is given.
///
/// `work` is the caller's allowance, so a player step that looks at many instances pays for
/// all of them from one.
pub(crate) fn evaluate_symbol(doc: &Document, tl: &Timeline, frame: u32, xf: Affine, play: Option<&Play<'_>>, work: &Work) -> DisplayList {
    let mut out = DisplayList::default();
    let mut cx = Ctx::top(xf, work);
    cx.depth = 1;
    cx.stage = false;
    eval_timeline(doc, tl, frame, &cx, &mut out, play, None);
    out.left_out |= work.ran_out();
    out
}

/// The player state an evaluation follows, and the instance path of the timeline being
/// evaluated (empty for the main timeline).
pub(crate) struct Play<'a> {
    pub state: &'a PlayerState,
    pub path: Vec<ElementId>,
}

impl<'a> Play<'a> {
    pub fn child(&self, id: ElementId) -> Play<'a> {
        let mut path = Vec::with_capacity(self.path.len() + 1);
        path.extend_from_slice(&self.path);
        path.push(id);
        Play { state: self.state, path }
    }
}

/// Elements of `layer` as they appear at `frame`, with tweens applied, plus the start frame of
/// the covering keyframe. `None` when the frame is empty on this layer.
pub fn evaluate_layer_elements(layer: &Layer, frame: u32) -> Option<(u32, Cow<'_, [Arc<Element>]>)> {
    evaluate_guided(layer, frame, None)
}
/// Document-aware evaluation resolves sparse Puppet values against their source phase.
pub fn evaluate_layer_elements_in<'a>(doc: &Document, layer: &'a Layer, frame: u32) -> Option<(u32, Cow<'a, [Arc<Element>]>)> {
    evaluate_guided_impl(layer, frame, None, Some(doc))
}

/// Sample an authored layer in its own coordinate system, with the same guide,
/// document-aware interpolation and data binding as the display evaluator.
pub fn evaluate_timeline_layer<'a>(doc: &Document, tl: &'a Timeline, layer: LayerId, frame: u32) -> Option<(u32, Cow<'a, [Arc<Element>]>)> {
    let l = tl.layer(layer)?;
    let walk = l.parent.and_then(|p| tl.layer(p)).filter(|g| g.kind == LayerKind::Guide).and_then(|g| guide_walk(g, frame));
    let (start, elements) = evaluate_shown_in(doc, l, frame, walk.as_ref(), doc.stage.fps)?;
    Some((start, doc.bound_elements(elements, frame)))
}

/// [`evaluate_layer_elements`] with a motion guide: tweened elements travel along `guide` (in
/// the layer's own space) from the point nearest their start to the point nearest their end,
/// turning with it when the tween orients to the path.
///
/// On an armature layer (ADR 0043) the instances are then placed by the pose at the frame
/// (tweened between pose keyframes): forward kinematics from the root's own transform.
pub fn evaluate_guided<'a>(layer: &'a Layer, frame: u32, guide: Option<&PathWalk>) -> Option<(u32, Cow<'a, [Arc<Element>]>)> {
    evaluate_guided_impl(layer, frame, guide, None)
}
fn evaluate_guided_impl<'a>(layer: &'a Layer, frame: u32, guide: Option<&PathWalk>, doc: Option<&Document>) -> Option<(u32, Cow<'a, [Arc<Element>]>)> {
    let (start, els) = evaluate_tweened_at(layer, frame, frame as f32, guide, doc)?;
    let Some(arm) = layer.bone_data_at(frame).filter(|a| layer.kind == crate::LayerKind::Armature && !a.is_empty()) else { return Some((start, els)) };
    let pose = crate::armature::pose_at(layer, layer.displayed_frame(frame)?).unwrap_or_default();
    let mut els = els.into_owned();
    if let Some(rig) = layer.layer_rig_at(frame) { rig.apply(&mut els, &pose); }
    else { crate::armature::apply(arm, &mut els, &pose); }
    Some((start, Cow::Owned(els)))
}

/// [`evaluate_guided`] as the movie shows the layer at `fps` frames a second: an armature's
/// springs (ADR 0084) swing its bones by the motion up to the frame. This is what every
/// renderer, export, the player and the stage draw; commands edit the keyed pose
/// ([`evaluate_guided`]). The same as [`evaluate_guided`] without springs.
pub fn evaluate_shown<'a>(layer: &'a Layer, frame: u32, guide: Option<&PathWalk>, fps: f32) -> Option<(u32, Cow<'a, [Arc<Element>]>)> {
    evaluate_shown_impl(layer, frame, guide, fps, None)
}
pub(crate) fn evaluate_shown_in<'a>(doc: &Document, layer: &'a Layer, frame: u32, guide: Option<&PathWalk>, fps: f32) -> Option<(u32, Cow<'a, [Arc<Element>]>)> {
    evaluate_shown_impl(layer, frame, guide, fps, Some(doc))
}
fn evaluate_shown_impl<'a>(layer: &'a Layer, frame: u32, guide: Option<&PathWalk>, fps: f32, doc: Option<&Document>) -> Option<(u32, Cow<'a, [Arc<Element>]>)> {
    let Some(arm) = layer.bone_data_at(frame).filter(|a| layer.kind == crate::LayerKind::Armature && a.has_springs()) else { return evaluate_guided_impl(layer, frame, guide, doc) };
    let (start, els) = evaluate_tweened_at(layer, frame, frame as f32, guide, doc)?;
    let pose = crate::spring::sprung_pose(layer, layer.displayed_frame(frame)?, fps).unwrap_or_default();
    let mut els = els.into_owned();
    if let Some(rig) = layer.layer_rig_at(frame) { rig.apply(&mut els, &pose); }
    else { crate::armature::apply(arm, &mut els, &pose); }
    Some((start, Cow::Owned(els)))
}

pub(crate) fn evaluate_tweened<'a>(layer: &'a Layer, frame: u32, guide: Option<&PathWalk>) -> Option<(u32, Cow<'a, [Arc<Element>]>)> {
    evaluate_tweened_at(layer, frame, frame as f32, guide, None)
}

fn evaluate_tweened_at<'a>(layer: &'a Layer, frame: u32, subframe: f32, guide: Option<&PathWalk>, doc: Option<&Document>) -> Option<(u32, Cow<'a, [Arc<Element>]>)> {
    let shown = layer.displayed_frame(frame)?;
    let subframe = if shown == frame && subframe.is_finite() { subframe.max(shown as f32) } else { shown as f32 };
    let frame = shown;
    let idx = layer.keyframe_index_at(frame)?;
    let kf = layer.keyframes.get(idx)?;
    if layer.discrete_phase { return Some((kf.start,Cow::Borrowed(&kf.elements))); }
    // A motion tween: its target follows the property curves (and its motion path, ADR 0030);
    // anything else on the key holds.
    if let Some(m) = &kf.motion {
        let Some(i) = m.target_index(&kf.elements).filter(|_| !m.tracks.is_empty() || !m.puppet_tracks.is_empty() || m.path.is_some()) else { return Some((kf.start, Cow::Borrowed(&kf.elements))) };
        let mut els = kf.elements.clone();
        if let Some(slot) = els.get_mut(i) {
            *slot = Arc::new(m.apply(slot, subframe - kf.start as f32));
        }
        return Some((kf.start, Cow::Owned(els)));
    }
    let Some(tween) = &kf.tween else { return Some((kf.start, Cow::Borrowed(&kf.elements))) };
    let Some(next) = layer.keyframes.get(idx + 1) else { return Some((kf.start, Cow::Borrowed(&kf.elements))) };
    if layer.bone_data_at(frame) != layer.bone_data_at(next.start) || next.start != kf.end() || subframe <= kf.start as f32 {
        return Some((kf.start, Cow::Borrowed(&kf.elements)));
    }
    let t = Progress::of(tween, (subframe - kf.start as f32) / kf.duration.max(1) as f32);
    let morph = tween.kind == TweenKind::Shape;
    let path = guide.map(|g| (g, tween.orient));
    let runs = |els: &[Arc<Element>]| els.iter().filter(|e| raw_stroke(e).is_some()).count();
    // Along a motion guide the runs are joined even when both keys have as many: a guide places
    // each element by its own origin, so runs left to pair one by one would each take their own
    // way along it and leave the fill they edge.
    if morph && (runs(&kf.elements) != runs(&next.elements) || (path.is_some() && runs(&kf.elements) > 0)) {
        return Some((kf.start, Cow::Owned(morph_raw_strokes(kf, next, t, path))));
    }
    let pairs = if morph && !kf.hints.is_empty() { crate::hints::hint_pairs(kf, next) } else { Vec::new() };
    let els = kf
        .elements
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let hints: Vec<_> = pairs.iter().filter(|h| h.0 == i).map(|h| (h.1, h.2)).collect();
            next.elements.get(i).and_then(|b| interpolate_in(a, b, t, morph, &hints, path, doc)).map_or_else(|| a.clone(), Arc::new)
        })
        .collect();
    Some((kf.start, Cow::Owned(els)))
}

/// Fractional evaluation for shutter accumulation, without mutating authoring keyframes.
fn evaluate_shown_fractional<'a>(doc: &Document, layer: &'a Layer, frame: u32, subframe: f32, guide: Option<&PathWalk>, fps: f32) -> Option<(u32, Cow<'a, [Arc<Element>]>)> {
    if layer.bone_data_at(frame).is_some_and(|a| a.has_springs()) { return evaluate_shown_in(doc, layer, frame, guide, fps); }
    let (start, els) = evaluate_tweened_at(layer, frame, subframe, guide, Some(doc))?;
    let Some(arm) = layer.bone_data_at(frame).filter(|a| layer.kind == LayerKind::Armature && !a.is_empty()) else { return Some((start, els)); };
    let pose = crate::armature::pose_at(layer, frame).unwrap_or_default();
    let mut els = els.into_owned();
    if let Some(rig) = layer.layer_rig_at(frame) { rig.apply(&mut els, &pose); }
    else { crate::armature::apply(arm, &mut els, &pose); }
    Some((start, Cow::Owned(els)))
}

/// How far a classic tween has gone, eased, for each property group (ADR 0081): `main` for
/// what has no group (outlines, fills, strokes, a group's members), the rest each by its
/// group's ease (the tween's own when the group has none).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Progress {
    pub main: f32,
    pub position: f32,
    pub rotation: f32,
    pub scale: f32,
    pub color: f32,
    pub filters: f32,
    /// The scale axes move geometrically (the tween's Keep area, ADR 0115).
    pub keep_area: bool,
}

impl Progress {
    /// Everything at `t`.
    pub fn uniform(t: f32) -> Progress {
        Progress { main: t, position: t, rotation: t, scale: t, color: t, filters: t, keep_area: false }
    }

    /// `tween` at linear progress `t`.
    pub fn of(tween: &crate::Tween, t: f32) -> Progress {
        let main = tween.easing.apply(t);
        if tween.groups.is_empty() {
            return Progress { keep_area: tween.keep_area, ..Progress::uniform(main) };
        }
        let g = |g: crate::EaseGroup| if tween.has_own(g) { tween.ease(g).apply(t) } else { main };
        Progress { main, position: g(crate::EaseGroup::Position), rotation: g(crate::EaseGroup::Rotation), scale: g(crate::EaseGroup::Scale), color: g(crate::EaseGroup::Color), filters: g(crate::EaseGroup::Filters), keep_area: tween.keep_area }
    }
}

/// A raw stroke run (merge drawing, ADR 0031): a raw shape's outline is stored as one element
/// per run of its stroke, apart from its fill.
fn raw_stroke(e: &Element) -> Option<&Stroke> {
    match &e.kind {
        ElementKind::Shape(s) if s.merge && s.fill.is_none() => s.stroke.as_ref(),
        _ => None,
    }
}

/// The raw fill of `els` that `path` (in `xf` space) edges: the one whose edge is within two
/// snaps of the middle of `path`, or that contains it, or the one whose origin is nearest `xf`'s.
/// The middle, not an end: a run ends at a corner, where the runs of the fill next door end
/// too, so an end says nothing about whose edge the run is. An edge two fills share (their
/// outlines joined there) goes with the lower of the two, the first in the stack.
fn fill_of(els: &[Arc<Element>], path: &Path, xf: &Affine) -> Option<usize> {
    let middle = |pl: anicraft_geom::Polyline| {
        let k = pl.points.len() / 2;
        match (pl.points.get(k.wrapping_sub(1)), pl.points.get(k)) {
            (Some(a), Some(b)) => Some(a.lerp(*b, 0.5)),
            (None, b) => b.copied(),
            (a, None) => a.copied(),
        }
    };
    if let Some(p) = path.flatten(xf, 0.25).into_iter().next().and_then(middle)
        && let Some((k, _)) = els.iter().enumerate().find(|(_, e)| {
            matches!(&e.kind, ElementKind::Shape(s) if s.merge && s.fill.is_some() && (s.path.contains(p, &e.transform, s.fill_rule) || s.path.distance_to_edge(p, &e.transform) <= 2.0 * anicraft_geom::planar::SNAP))
        })
    {
        return Some(k);
    }
    let own = xf.translation();
    els.iter()
        .enumerate()
        .filter(|(_, e)| matches!(&e.kind, ElementKind::Shape(s) if s.merge && s.fill.is_some()))
        .min_by(|(_, a), (_, b)| own.distance(a.transform.translation()).total_cmp(&own.distance(b.transform.translation())))
        .map(|(k, _)| k)
}

/// Raw stroke runs joined into one outline: the indices of the runs (the first one's space is
/// the outline's), the fill they edge, and the joined element.
struct Joined {
    members: Vec<usize>,
    fill: Option<usize>,
    el: Element,
}

/// Whether an outline's runs are chained into whole outlines by [`joined_runs`]: a stroke with
/// no dash pattern and no width profile. A dash pattern restarts, and a profile is measured, on
/// each run, so those runs stay apart.
fn chained(el: &Element) -> bool {
    raw_stroke(el).is_some_and(|st| st.style.dash.is_none() && st.profile.is_none())
}

/// The raw stroke runs of `els` joined into one element per stroke style (and scale, rotation
/// and skew, which the stroke's width follows, and colour effect), each in the space of its first run;
/// when `by_fill`, runs that edge different fills stay in separate outlines so each outline can
/// follow its own fill along a motion guide.
fn joined_runs(els: &[Arc<Element>], by_fill: bool) -> Vec<Joined> {
    let mut out: Vec<Joined> = Vec::new();
    for (i, e) in els.iter().enumerate() {
        let (Some(st), ElementKind::Shape(s)) = (raw_stroke(e), &e.kind) else { continue };
        let fill = by_fill.then(|| fill_of(els, &s.path, &e.transform)).flatten();
        let slot = out.iter_mut().find_map(|j| {
            let ElementKind::Shape(js) = &mut j.el.kind else { return None };
            let into = j.el.transform.inverse()?.mul(&e.transform);
            (j.fill == fill && j.el.transform.m[..4] == e.transform.m[..4] && js.stroke.as_ref() == Some(st) && j.el.color == e.color).then_some((&mut j.members, js, into))
        });
        match slot {
            Some((members, js, into)) => {
                members.push(i);
                Arc::make_mut(&mut js.path).cmds.extend(s.path.transformed(&into).cmds);
            }
            None => out.push(Joined { members: vec![i], fill, el: (**e).clone() }),
        }
    }
    for j in &mut out {
        // A dash pattern restarts, and a width profile is measured, on each run; chained, the
        // pattern and widths would jump on the first frame after the key. Such runs stay apart.
        if chained(&j.el) && let ElementKind::Shape(s) = &mut j.el.kind {
            s.path = Arc::new(anicraft_geom::morph::chain(&s.path, anicraft_geom::planar::SNAP));
        }
    }
    out
}

/// `e` with its origin moved to `origin` (in its parent's space) and its path moved back, so
/// it looks the same.
fn rebase(e: &mut Element, origin: anicraft_geom::Vec2) {
    let mut moved = e.transform;
    moved.m[4] = origin.x;
    moved.m[5] = origin.y;
    let (Some(inv), ElementKind::Shape(s)) = (moved.inverse(), &mut e.kind) else { return };
    let d = inv.apply(e.transform.translation());
    if !d.is_finite() {
        return;
    }
    s.path = Arc::new(s.path.transformed(&Affine::translate(d.x, d.y)));
    e.transform = moved;
}

/// What stands, in an in-between frame, for a run `x` joined into the outline `el`: nothing
/// drawn (no fill, no stroke) but the run's identity over the outline, so a run selected on a
/// key stays selected through the tween, with the outline's bounds.
fn joined_member(x: &Element, el: &Element) -> Element {
    let mut e = el.clone();
    e.id = x.id;
    e.name.clone_from(&x.name);
    if let ElementKind::Shape(s) = &mut e.kind {
        let pad = s.stroke.as_ref().map_or(0.0, Stroke::reach);
        let b = s.path.bounds();
        if (b.width() == 0.0 || b.height() == 0.0) && pad > 0.0 {
            let r = b.inflate(pad);
            s.path = Arc::new(Path::rect(r.min.x, r.min.y, r.width(), r.height()));
        }
        s.stroke = None;
        s.fill = None;
    }
    e
}

/// The partner on `b` of each joined outline of `a`: one with the same stroke and colour first, then the
/// rest in order.
fn pair_joined(a: &[Joined], b: &[Joined]) -> Vec<Option<usize>> {
    let mut taken = vec![false; b.len()];
    let mut out: Vec<Option<usize>> = a
        .iter()
        .map(|x| {
            let m = b.iter().zip(&taken).position(|(y, &used)| !used && raw_stroke(&y.el) == raw_stroke(&x.el) && y.el.color == x.el.color)?;
            if let Some(u) = taken.get_mut(m) {
                *u = true;
            }
            Some(m)
        })
        .collect();
    for slot in out.iter_mut().filter(|s| s.is_none()) {
        *slot = taken.iter().position(|&used| !used);
        if let Some(u) = slot.and_then(|m| taken.get_mut(m)) {
            *u = true;
        }
    }
    out
}

/// `el` with its runs chained into whole outlines, for a morph against an outline that is
/// chained: both ends then correspond along the whole outline, the way the fill's do. Only the
/// in-between frames see this; the keys keep their own runs.
fn chained_for_morph(el: &Element) -> Element {
    let mut e = el.clone();
    if let ElementKind::Shape(s) = &mut e.kind {
        s.path = Arc::new(anicraft_geom::morph::chain(&s.path, anicraft_geom::planar::SNAP));
    }
    e
}

/// `e` shrunk to the centre of its path: where an outline without a partner grows from or
/// shrinks to.
fn collapsed(e: &Element) -> Element {
    let mut e = e.clone();
    if let ElementKind::Shape(s) = &mut e.kind {
        let c = s.path.bounds().center();
        s.path = Arc::new(s.path.transformed(&Affine { m: [0.0, 0.0, 0.0, 0.0, c.x, c.y] }));
    }
    e
}

/// A shape tween between keyframes whose raw shapes have different numbers of stroke runs: the
/// runs of each keyframe are joined into whole outlines that morph like the fills, in place of
/// pairing the runs one by one. An outline with no partner shrinks away or grows in. Hints
/// steer the outlines (and the other elements) they are placed on at both ends. Everything else
/// pairs in order, as in a plain shape tween.
fn morph_raw_strokes(kf: &crate::Keyframe, next: &crate::Keyframe, t: Progress, guide: Option<(&PathWalk, bool)>) -> Vec<Arc<Element>> {
    let (a, b) = (&kf.elements, &next.elements);
    let (mut runs_a, mut runs_b) = (joined_runs(a, guide.is_some()), joined_runs(b, guide.is_some()));
    if guide.is_some() {
        // A guide places each element by its own origin, so an outline with an origin of its own
        // would take another path than the fill it edges. Each outline takes the origin of the
        // fill it edges, so it travels with that fill; with no fill, of the first outline.
        for (els, runs) in [(a, &mut runs_a), (b, &mut runs_b)] {
            let first = runs.first().map(|r| r.el.transform.translation());
            for r in runs.iter_mut() {
                let origin = r.fill.and_then(|k| els.get(k)).map(|e| e.transform.translation()).or(first);
                if let Some(origin) = origin {
                    rebase(&mut r.el, origin);
                }
            }
        }
    }
    let partner = pair_joined(&runs_a, &runs_b);
    let placed = if kf.hints.is_empty() { Vec::new() } else { crate::hints::placed_hints(kf, next) };
    // The hints placed on what `on_a` and `on_b` pick, in the spaces of `x` and `y`.
    let hints =
        |on_a: &dyn Fn(usize) -> bool, on_b: &dyn Fn(usize) -> bool, x: &Element, y: &Element| -> Vec<(anicraft_geom::Vec2, anicraft_geom::Vec2)> {
            let (Some(ia), Some(ib)) = (x.transform.inverse(), y.transform.inverse()) else { return Vec::new() };
            placed.iter().filter(|h| on_a(h.0) && on_b(h.1)).map(|h| (ia.apply(h.2), ib.apply(h.3))).collect()
        };
    let mut rest_b = b.iter().enumerate().filter(|(_, e)| raw_stroke(e).is_none());
    let mut out = Vec::with_capacity(a.len());
    // Which outline of the start key draws each of its runs, worked out once: searching the
    // outlines for every run would cost n(n+1)/2 comparisons for an outline of n runs.
    let mut outline_of: Vec<Option<usize>> = vec![None; a.len()];
    for (k, r) in runs_a.iter().enumerate() {
        for &m in &r.members {
            if let Some(slot) = outline_of.get_mut(m) {
                *slot = Some(k);
            }
        }
    }
    // Each joined outline of the start key, tweened; it stands in for its first run.
    let mut tweened: Vec<Option<Arc<Element>>> = vec![None; runs_a.len()];
    for (i, x) in a.iter().enumerate() {
        if raw_stroke(x).is_none() {
            let y = rest_b.next();
            out.push(
                y.and_then(|(j, y)| interpolate(x, y, t, true, &hints(&|h| h == i, &|h| h == j, x, y), guide)).map_or_else(|| x.clone(), Arc::new),
            );
            continue;
        }
        let Some((k, ra)) = outline_of.get(i).copied().flatten().and_then(|k| runs_a.get(k).map(|r| (k, r))) else { continue };
        if let Some(el) = tweened.get(k).and_then(Option::as_ref) {
            // A later run of the outline keeps its identity, drawn by the first.
            out.push(Arc::new(joined_member(x, el)));
            continue;
        }
        let el = match partner.get(k).copied().flatten().and_then(|m| runs_b.get(m)) {
            Some(rb) => {
                // A solid outline against a dashed or profiled one: only one of the two is
                // chained, so a whole outline would morph against the other key's loose runs and
                // the stroke would follow a different correspondence than the fill. Both are
                // chained for the morph.
                let (x, y) = if chained(&ra.el) == chained(&rb.el) {
                    (Cow::Borrowed(&ra.el), Cow::Borrowed(&rb.el))
                } else {
                    (Cow::Owned(chained_for_morph(&ra.el)), Cow::Owned(chained_for_morph(&rb.el)))
                };
                interpolate(&x, &y, t, true, &hints(&|h| ra.members.contains(&h), &|h| rb.members.contains(&h), &x, &y), guide)
            }
            // No partner on the end keyframe: it shrinks away.
            None => interpolate(&ra.el, &collapsed(&ra.el), t, false, &[], guide),
        };
        let el = Arc::new(el.unwrap_or_else(|| ra.el.clone()));
        if let Some(slot) = tweened.get_mut(k) {
            *slot = Some(el.clone());
        }
        out.push(el);
    }
    // Outlines only on the end keyframe grow in.
    for (_, rb) in runs_b.iter().enumerate().filter(|(m, _)| !partner.contains(&Some(*m))) {
        if let Some(el) = interpolate(&collapsed(&rb.el), &rb.el, t, false, &[], guide) {
            out.push(Arc::new(el));
        }
    }
    out
}

/// Interpolates two elements; `None` when they cannot tween. With `morph` (a shape tween),
/// shapes of different structure blend through [`anicraft_geom::morph`], steered by `hints`
/// (shape hints in each element's own space, ADR 0023); otherwise a shape changes only when
/// both keyframes share its structure.
fn interpolate(a: &Element, b: &Element, pr: Progress, morph: bool, hints: &[(anicraft_geom::Vec2, anicraft_geom::Vec2)], guide: Option<(&PathWalk, bool)>) -> Option<Element> {
    interpolate_in(a,b,pr,morph,hints,guide,None)
}
fn interpolate_in(a: &Element, b: &Element, pr: Progress, morph: bool, hints: &[(anicraft_geom::Vec2, anicraft_geom::Vec2)], guide: Option<(&PathWalk, bool)>, doc: Option<&Document>) -> Option<Element> {
    let t = pr.main;
    let mut kind = match (&a.kind, &b.kind) {
        (ElementKind::Shape(sa), ElementKind::Shape(sb)) => {
            // Warped on both keyframes (ADR 0079): the pins tween and bend the outline as drawn.
            let warp = match (sa.live_warp(), sb.live_warp()) {
                (Some(wa), Some(wb)) if !morph || hints.is_empty() => wa.lerp(wb, t),
                _ => None,
            };
            let path = if let Some(w) = &warp {
                w.outline()
            } else if Arc::ptr_eq(&sa.path, &sb.path) && hints.is_empty() {
                sa.path.clone()
            } else if morph {
                anicraft_geom::morph::morph_hinted(&sa.path, &sb.path, hints, t).map(Arc::new).unwrap_or_else(|| sa.path.clone())
            } else {
                sa.path.lerp(&sb.path, t).map(Arc::new).unwrap_or_else(|| sa.path.clone())
            };
            let fill = match (&sa.fill, &sb.fill) {
                (Some(x), Some(y)) => Some(x.lerp(y, t)),
                (x, _) => x.clone(),
            };
            let stroke = match (&sa.stroke, &sb.stroke) {
                (Some(x), Some(y)) => Some(x.lerp(y, t)),
                (x, _) => x.clone(),
            };
            let warp = match warp {
                Some(mut w) => {
                    w.shown = crate::warp::fingerprint(&path);
                    Some(Arc::new(w))
                }
                // Not tweening the pins: the shape keeps its warp only while it shows it.
                None => sa.warp.clone().filter(|w| w.shows(&path)),
            };
            ElementKind::Shape(Shape { path, fill, stroke, fill_rule: sa.fill_rule, merge: sa.merge, warp })
        }
        // An instance tweens its filters: pairwise when both keyframes have the same kinds in
        // the same order, else as Animate pairs them, a filter without a partner fading in or
        // out (ADR 0099).
        (ElementKind::Symbol { symbol: s1, filters: fa, .. }, ElementKind::Symbol { symbol: s2, filters: fb, .. }) if s1 == s2 => {
            let mut k = a.kind.clone();
            if let (ElementKind::Symbol { filters, .. }, Some(lerped)) = (&mut k, crate::filter::lerp_filters(fa, fb, pr.filters)) {
                *filters = lerped;
            }
            if let (ElementKind::Symbol {playback,..},ElementKind::Symbol {playback:pa,..},ElementKind::Symbol {playback:pb,..})=(&mut k,&a.kind,&b.kind){
                playback.puppet_values=if let Some(doc)=doc {crate::puppet::classic_values_in(doc,*s1,pa,pb,pr)} else {crate::puppet::classic_values(pa,pb,pr)};
            }
            k
        }
        // Text tweens its placement, colour effect and filters (ADR 0099); the words stay the
        // first keyframe's.
        (ElementKind::Text(ta), ElementKind::Text(tb)) => match crate::filter::lerp_filters(&ta.filters, &tb.filters, pr.filters) {
            Some(filters) => ElementKind::Text(Arc::new(crate::TextBlock { filters, ..(**ta).clone() })),
            None => a.kind.clone(),
        },
        (ElementKind::Camera, ElementKind::Camera) => ElementKind::Camera,
        // A group tweens its placement and colour effect, and its members pair by order, layer by
        // layer, tweening as they would on their own (ADR 0073); a member without a partner holds.
        (ElementKind::Group { members: ma }, ElementKind::Group { members: mb }) => {
            let mut members = ma.clone();
            for (la, lb) in members.layers.iter_mut().zip(&mb.layers) {
                let (Some(ka), Some(kb)) = (la.keyframe_at(0), lb.keyframe_at(0)) else { continue };
                let els: Vec<Arc<Element>> = ka.elements.iter().enumerate().map(|(i, x)| kb.elements.get(i).and_then(|y| interpolate_in(x, y, Progress::uniform(t), morph, &[], None, doc)).map_or_else(|| x.clone(), Arc::new)).collect();
                if let Some(k) = Arc::make_mut(la).keyframe_mut(0) {
                    k.elements = els;
                }
            }
            ElementKind::Group { members }
        }
        _ => return None,
    };
    let (da, db) = (a.transform.decompose(), b.transform.decompose());
    let mut d = da.lerp(&db, pr.position);
    if pr.rotation != pr.position || pr.scale != pr.position {
        let (r, s) = (da.lerp(&db, pr.rotation), da.lerp(&db, pr.scale));
        (d.rotation, d.skew, d.sx, d.sy) = (r.rotation, r.skew, s.sx, s.sy);
    }
    if let ElementKind::Symbol { playback, .. } = &mut kind {
        let start = f64::from(a.rotation_degrees());
        let end = f64::from(b.rotation_degrees());
        let degrees = (start + (end - start) * f64::from(pr.rotation)) as f32;
        playback.rotation_degrees = Some(degrees);
        d.rotation = (degrees % 360.0).to_radians();
    }
    // Keep area (ADR 0115): each scale axis goes geometrically from its key to the next, so
    // the area (sx · sy; skew and rotation don't change it) of two keys that share it stays on
    // every frame, and eases smoothly from one to the other when they don't.
    if pr.keep_area {
        d.sx = anicraft_geom::lerp_geometric(da.sx, db.sx, pr.scale);
        d.sy = anicraft_geom::lerp_geometric(da.sy, db.sy, pr.scale);
    }
    let mut transform = d.compose();
    // An instance with a transformation point (ADR 0111) turns, scales and skews about it: the
    // point travels from where the first keyframe has it to where the next does, and the
    // instance is placed round it. (A keyframe without one takes the other's.) Without a
    // point this is the registration point, as above.
    let pivot = match (a.pivot().or(b.pivot()), b.pivot().or(a.pivot())) {
        (Some(pa), Some(pb)) => {
            let (qa, qb) = (a.transform.apply(pa), b.transform.apply(pb));
            let (q, p) = (qa + (qb - qa) * pr.position, pa + (pb - pa) * pr.position);
            let about = Affine { m: [transform.m[0], transform.m[1], transform.m[2], transform.m[3], 0.0, 0.0] };
            let o = about.apply(p);
            let placed = Affine::translate(q.x - o.x, q.y - o.y).mul(&about);
            if placed.is_finite() {
                transform = placed;
            }
            Some(p)
        }
        _ => None,
    };
    if let Some((g, orient)) = guide {
        transform = follow(g, orient, &a.transform, &b.transform, pr.position, transform);
    }
    let mut el = Element { id: a.id, name: a.name.clone(), transform, color: a.color.lerp(&b.color, pr.color), kind };
    if pivot.is_some() {
        el.set_pivot(pivot);
    }
    Some(el)
}

/// What a timeline is evaluated inside of.
#[derive(Clone, Copy)]
struct Ctx<'a> {
    /// The evaluation's allowance of work ([`MAX_EVAL_ELEMENTS`]), shared by everything nested
    /// in it.
    work: &'a Work,
    /// Local → stage transform and colour effect of the enclosing instance.
    xf: Affine,
    color: ColorTransform,
    depth: usize,
    /// The top-level layer and element everything inside belongs to (for picking).
    root: Option<(LayerId, ElementId)>,
    outline: Option<Rgba>,
    /// The stage as edited (ADR 0061): layers in outline mode are drawn as outlines. Off for
    /// the movie (every export, the player): View as Outlines is an editing aid.
    stage: bool,
    /// The clip everything inside is drawn within.
    clip: Option<u32>,
    /// Set while evaluating mask artwork: everything inside forms this clip.
    masks: Option<u32>,
    /// Set while evaluating guide artwork.
    guide: bool,
    /// The group everything inside fades with.
    group: Option<u32>,
    /// The camera the scene's layers are seen through (main timeline only; each layer's
    /// transform comes from it and the layer's depth, and `xf` is ignored).
    camera: Option<Camera>,
    /// The 9-slice scaling of the instance whose timeline this is (ADR 0055): its own shapes go
    /// through it, in place of the scale in `xf`. Not passed on to nested symbols.
    slice: Option<Slicing>,
    puppet: Option<crate::puppet::Scope<'a>>,
    // Prepared placed Puppet even when it has no instance overrides yet.
    puppet_instance: bool,
    instance_path: &'a [u64],
}

impl<'a> Ctx<'a> {
    fn top(xf: Affine, work: &'a Work) -> Ctx<'a> {
        Ctx { work, xf, color: ColorTransform::IDENTITY, depth: 0, root: None, outline: None, stage: true, clip: None, masks: None, guide: false, group: None, camera: None, slice: None, puppet: None, puppet_instance: false, instance_path: &[] }
    }

    /// A main timeline seen through `camera`: its tint colours everything.
    fn through(camera: Option<Camera>, work: &'a Work) -> Ctx<'a> {
        let mut cx = Ctx::top(Affine::IDENTITY, work);
        cx.stage = false;
        if let Some(c) = camera {
            cx.color = c.color();
            cx.camera = Some(c);
        }
        cx
    }
}

/// The first frame of the unbroken run of keyframes on `layer`, up to `frame`, that hold
/// element `id` as an instance of `symbol`: where a movie clip instance started playing.
pub fn instance_start(layer: &Layer, frame: u32, id: ElementId, symbol: SymbolId) -> u32 {
    // An outside-span frame can display a held keyframe. Use that authored frame
    // to find the instance's original start, but retain the real clock outside.
    let sampled = layer.displayed_frame(frame).unwrap_or(frame);
    let Some(mut i) = layer.keyframe_index_at(sampled) else { return frame };
    let holds = |k: &crate::Keyframe| k.elements.iter().any(|e| e.id == id && matches!(e.kind, ElementKind::Symbol { symbol: s, .. } if s == symbol));
    let mut start = layer.keyframes.get(i).map_or(frame, |k| k.start);
    while let Some(prev) = i.checked_sub(1).and_then(|p| layer.keyframes.get(p)) {
        if prev.end() != start || !holds(prev) {
            break;
        }
        start = prev.start;
        i -= 1;
    }
    start
}

/// Most lines of a guide layer that are looked at when joining them into one path.
const MAX_GUIDE_LINES: usize = 512;

/// How near two line ends are to be one corner of the guide, in the layer's pixels. Lines drawn
/// with snapping, and the pieces merge drawing cuts a line into, meet much closer than this.
const GUIDE_JOIN: f32 = 0.75;

/// The path a guide layer traces at `frame`, in the layer's own space: its first shape's line,
/// continued through every other line on the layer that meets it end to end. A guide drawn as
/// several strokes (a zigzag made with the Line tool is one raw stroke per straight run, #490)
/// is one path, sharp corners and all; a closed outline is followed once round.
pub fn guide_walk(guide: &Layer, frame: u32) -> Option<PathWalk> {
    let (_, els) = evaluate_layer_elements(guide, frame)?;
    let mut lines = els
        .iter()
        .filter_map(|e| match &e.kind {
            ElementKind::Shape(s) => Some(s.path.flatten(&e.transform, 0.25)),
            ElementKind::Symbol { .. } | ElementKind::Text(_) | ElementKind::Camera | ElementKind::Group { .. } => None,
        })
        .flatten()
        .filter(|l| l.points.len() >= 2 && l.points.iter().all(|p| p.is_finite()))
        .take(MAX_GUIDE_LINES);
    let first = lines.next()?;
    let mut pts = first.points;
    if first.closed {
        // Round and back to its start: nothing joins a closed outline.
        if let Some(&start) = pts.first() {
            pts.push(start);
        }
        return PathWalk::new(&pts);
    }
    let mut rest: Vec<Vec<Vec2>> = lines.filter(|l| !l.closed).map(|l| l.points).collect();
    // Grow the path at its end, then at its start, one line at a time (each line is used once,
    // so this ends after at most `MAX_GUIDE_LINES` joins).
    let near = |a: Vec2, b: Vec2| a.distance(b) <= GUIDE_JOIN;
    while let (Some(&head), Some(&tail)) = (pts.first(), pts.last()) {
        let join = rest.iter().enumerate().find_map(|(i, l)| {
            let (a, b) = (*l.first()?, *l.last()?);
            // (which line, joins at the path's end, the line runs backwards)
            if near(tail, a) {
                Some((i, true, false))
            } else if near(tail, b) {
                Some((i, true, true))
            } else if near(head, b) {
                Some((i, false, false))
            } else if near(head, a) {
                Some((i, false, true))
            } else {
                None
            }
        });
        let Some((i, at_end, backwards)) = join else { break };
        let mut line = rest.swap_remove(i);
        if backwards {
            line.reverse();
        }
        if at_end {
            pts.extend(line.into_iter().skip(1));
        } else {
            line.pop();
            line.extend(pts);
            pts = line;
        }
    }
    PathWalk::new(&pts)
}

/// The tweened transform `tw` moved onto the guide: its origin travels from the point on the
/// guide nearest the start keyframe's origin to the point nearest the end's; with `orient`, it
/// also turns as the path turns.
fn follow(g: &PathWalk, orient: bool, from: &Affine, to: &Affine, t: f32, tw: Affine) -> Affine {
    let (s0, s1) = (g.project(from.translation()), g.project(to.translation()));
    let s = s0 + (s1 - s0) * t;
    let p = g.at(s);
    let [a, b, c, d, _, _] = tw.m;
    let mut lin = Affine { m: [a, b, c, d, 0.0, 0.0] };
    if orient {
        let (d0, d1) = (g.tangent(s0), g.tangent(s));
        lin = Affine::rotate(d1.y.atan2(d1.x) - d0.y.atan2(d0.x)).mul(&lin);
    }
    let [a, b, c, d, _, _] = lin.m;
    let out = Affine { m: [a, b, c, d, p.x, p.y] };
    if out.is_finite() { out } else { tw }
}

fn eval_timeline(doc: &Document, tl: &Timeline, frame: u32, cx: &Ctx<'_>, out: &mut DisplayList, play: Option<&Play<'_>>, subframe: Option<f32>) {
    eval_timeline_inner(doc, tl, frame, cx, out, play, subframe, None);
}

fn eval_timeline_inner(doc: &Document, tl: &Timeline, frame: u32, cx: &Ctx<'_>, out: &mut DisplayList, play: Option<&Play<'_>>, subframe: Option<f32>, controllers: Option<&[crate::puppet::Target]>) {
    if cx.depth > MAX_SYMBOL_DEPTH {
        return;
    }
    // A symbol definition can own native objects directly, without synthetic timeline layers.
    // This pointer identity is stable while a library Symbol is Arc-shared in the Document.
    let symbol_owner = if controllers.is_some() || (doc.native_objects.is_empty() && doc.resolved_native_objects.is_empty()) { None } else {
        doc.library.iter().chain(doc.resolved_symbols.iter()).find(|sym| std::ptr::eq(&sym.timeline, tl)).map(|sym| NativeOwner::Symbol(sym.id))
    };
    // Resolve the symbol owner before creating the temporary posed timeline:
    // native symbol artwork uses the original definition's pointer identity.
    let authoring_preview = cx.stage && doc.authoring_preview_symbol.and_then(|id| doc.symbol(id)).is_some_and(|sym| std::ptr::eq(&sym.timeline, tl));
    let instance_timeline = (!authoring_preview && (cx.depth > 0 || !cx.stage)).then(|| tl.posed_instance());
    let tl = instance_timeline.as_deref().unwrap_or(tl);
    if let Some(owner) = symbol_owner {
        emit_native(doc, owner, NativePlacement::BelowTimeline, cx, LayerId(0), tl, frame, subframe, out, None, None);
    }
    // One clip per visible mask layer, nested in the enclosing clip. Inside mask artwork every
    // layer is artwork, so masks there do not mask again. A hidden mask layer masks nothing.
    let mut clips: Vec<(LayerId, u32)> = Vec::new();
    if cx.masks.is_none() {
        for layer in tl.layers.iter().filter(|l| l.kind == LayerKind::Mask && l.visible) {
            let c = out.clip_parents.len() as u32;
            clips.push((layer.id, c));
            out.clip_parents.push(cx.clip);
            out.set_clip_mode(c, layer.mask_mode);
        }
    }
    let clip_of = |id: LayerId| clips.iter().find(|(l, _)| *l == id).map(|(_, c)| *c);
    // Folders draw nothing, and a hidden folder hides everything in it.
    let has_folders = tl.layers.iter().any(|l| l.kind == LayerKind::Folder);
    // Deepest first, ties in timeline order (ADR 0082); depth belongs to a scene's own layers.
    // (Only sorted when some layer has a depth: nested timelines allocate nothing.)
    let sorted = (cx.depth == 0 && tl.layers.iter().any(|l| l.has_depth())).then(|| tl.draw_order(frame));
    // Each layer's space (ADR 0113): a layer with a parent layer is placed by that layer's
    // lead object at this frame. (Only worked out when some layer has a parent.)
    let rig = tl.has_rig().then(|| tl.rig_spaces_scoped(frame, doc.stage.fps, cx.puppet));
    let n = tl.layers.len();
    let effectors: std::collections::HashSet<_> = tl.layers.iter().filter_map(|l| l.bone_data_at(frame))
        .flat_map(|arm| arm.joint_effectors.iter().filter(|e|e.editor_only).map(|e| e.clip)).collect();
    let mut pin_cache = crate::native_pin::PinCache::default();
    for k in 0..n {
        if crate::render_perf::cancelled() { return; }
        let index = sorted.as_ref().map_or(n - 1 - k, |o| o.get(k).copied().unwrap_or(n));
        let Some(layer) = tl.layers.get(index) else { continue };
        // A layer looked at counts as an element does, so a timeline of empty layers, repeated
        // by nesting, is bounded too.
        if !cx.work.spend(1) {
            return;
        }
        // Guide artwork is listed (marked, for editing) but never drawn; inside mask artwork
        // it plays no part at all.
        // Authoring-only controller artwork is never evaluated for the movie or export.
        // On the editor stage it is guide-marked so the final rasterizer, masks,
        // FX and shutter ignore it. Placed Puppet controls use a separate editor list.
        let is_guide = layer.kind == LayerKind::Guide || layer.editor_only;
        if layer.editor_only && (!cx.stage || cx.root.is_some()) { continue; }
        // A placed Puppet's direct locators are drawn separately when that instance is selected.
        // Keep the ordinary movie list free of its editor controls, even on the Stage.
        if is_guide && cx.puppet_instance && cx.root.is_some() { continue; }
        if let Some(targets) = controllers {
            if !targets.iter().any(|t| matches!(t, crate::puppet::Target::Element { layer: id, id: el } if *id == layer.id && (is_guide || effectors.contains(el)))) { continue; }
        }
        // The camera layer holds the camera, not artwork (ADR 0027).
        if !layer.visible || matches!(layer.kind, LayerKind::Folder | LayerKind::Camera) || (is_guide && cx.masks.is_some()) || (has_folders && tl.hidden_by_folder(index)) {
            continue;
        }
        let (clip, masks) = match (cx.masks, layer.kind) {
            (Some(_), _) => (cx.clip, cx.masks),
            (None, LayerKind::Mask) => (cx.clip, clip_of(layer.id)),
            (None, LayerKind::Guide) => (cx.clip, None),
            (None, _) => (layer.parent.and_then(clip_of).or(cx.clip), None),
        };
        let guide = cx.guide || is_guide;
        // A layer guided by a guide layer: its tweens follow the guide's first path.
        let walk = layer.parent.and_then(|p| tl.layer(p)).filter(|g| g.kind == LayerKind::Guide).and_then(|g| guide_walk(g, frame));
        let drawn_frame = layer.displayed_frame(frame);
        let sampled = subframe.filter(|_| drawn_frame == Some(frame));
        // A Puppet phase is an authored state, never an internal in-between.
        // Parent Puppet control tracks still interpolate and Scope applies the
        // resulting values below; geometry and bones inside the phase hold.
        let shown = if cx.puppet.is_some() && !layer.discrete_phase {
            layer.displayed_frame(frame).and_then(|shown| layer.keyframe_at(shown).map(|key| (key.start, Cow::Borrowed(key.elements.as_slice()))))
        } else {
            match sampled {
                Some(t) => evaluate_shown_fractional(doc, layer, frame, t, walk.as_ref(), doc.stage.fps),
                None => evaluate_shown_in(doc, layer, frame, walk.as_ref(), doc.stage.fps),
            }
        };
        let layer_outline = cx.outline.or(if layer.outline && cx.stage { Some(layer.color) } else { None });
        // Through a camera, each layer is placed by the camera and its own depth (an attached
        // layer stays put); a layer the camera has passed isn't drawn.
        let layer_xf = match cx.camera {
            Some(c) => match c.layer_view(&doc.stage, layer, frame) {
                Some(v) => v,
                None => continue,
            },
            None => cx.xf,
        };
        let host_view = layer_xf;
        let layer_xf = match rig.as_ref().and_then(|r| r.get(index)) {
            Some(space) => layer_xf.mul(space),
            None => layer_xf,
        };
        // A reference video (ADR 0116) goes under the layer's artwork: a placeholder with no
        // paint, marked as guide artwork, so it is in no movie and no export. The stage alone
        // fills it with the video's frame. Only on the timeline being looked at, never through
        // a symbol or in mask artwork.
        if let Some(v) = layer.video.as_deref().filter(|v| cx.depth == 0 && masks.is_none() && v.time_at(frame, doc.stage.fps).is_some()) {
            out.items.push(DisplayItem {
                path: Arc::new(Path::rect(0.0, 0.0, v.width as f32, v.height as f32)),
                transform: layer_xf.mul(&v.transform),
                fill: None,
                stroke: None,
                fill_rule: FillRule::NonZero,
                color: ColorTransform::alpha(tl.layer_opacity(index)),
                layer: layer.id,
                element: v.id,
                outline: None,
                clip: None,
                masks: None,
                guide: true,
                group: None,
                image: None,
                smooth: true,
                warp: None,
            });
        }
        let native_clock = layer.displayed_frame(frame).unwrap_or(frame);
        let has_native = controllers.is_none() && doc.native_objects_iter().any(|obj| obj.owner == NativeOwner::Layer(layer.id) && native_in_keyframe(layer, obj.id, obj.keyed, native_clock));
        if shown.is_none() && !has_native { continue; }
        let (kf_start, elements) = shown.unwrap_or_else(|| (frame, Cow::Borrowed(&[])));
        // Data bindings (ADR 0118): a table's column in place of a bound instance's property.
        let mut elements = doc.bound_elements(elements, frame);
        if let Some(scope) = cx.puppet && crate::puppet::element_layer(tl,layer.id) { scope.apply_elements(layer.id, elements.to_mut()); }
        if let Some(scope)=cx.puppet && scope.drivers().next().is_some() {
            elements.to_mut().retain(|el| !scope.hidden(tl,el.id));
        }
        if let Some(targets) = controllers {
            elements.to_mut().retain(|el| (is_guide || effectors.contains(&el.id)) && targets.contains(&crate::puppet::Target::Element { layer: layer.id, id: el.id }));
        } else if !effectors.is_empty() && (!cx.stage || cx.root.is_some()) {
            elements.to_mut().retain(|el| !effectors.contains(&el.id));
        }
        // Layer-wide armature lives on a dedicated child layer and affects ALL host
        // artwork in the canonical DisplayList used by stage, player and exports.
        // Evaluate a host's skeleton once, in THIS timeline's local space.
        // Native and ordinary geometry consume the very same pose; the outer
        // instance identity is only for picking, never for skin membership.
        let layer_pose = tl.bone_sublayer(layer.id).and_then(|bones| {
            scoped_skeleton(doc,tl,bones,layer.id,frame,cx.puppet)
        });
        if let Some((arm, pose)) = &layer_pose {
            if cx.stage && cx.depth > 0 && !guide && masks.is_none() && controllers.is_none() {
                let mut nodes: std::collections::HashSet<_> = arm.joint_styles.iter()
                    .filter(|j| j.show_in_clip && arm.bone_into(j.joint).is_none()).map(|j| j.joint).collect();
                if !nodes.is_empty() {
                    let mut ids = std::collections::HashSet::new();
                    // Bones are stored in parent-first order, as required by bones_at.
                    for b in &arm.bones {
                        if nodes.contains(&b.parent) { nodes.insert(b.child); ids.insert(b.id); }
                    }
                    for b in crate::armature::bones_at(arm, &elements, pose) {
                        if !ids.contains(&b.id) { continue; }
                        let Some(model) = arm.bone(b.id) else { continue; };
                        out.clip_bones.push((layer_xf.apply(b.head), layer_xf.apply(b.tail),
                            arm.joint_color(model.parent).unwrap_or(layer.color), arm.joint_color(model.child).unwrap_or(layer.color),
                            arm.display_opacity, arm.display_width));
                    }
                }
            }
            crate::armature::apply_layer_rig(arm, elements.to_mut(), pose);
        }
        if !doc.native_routing.clip_pins.is_empty() {
            crate::native_pin::apply_scoped(doc,tl,layer.id,frame,elements.to_mut(),cx.puppet,cx.root.map(|(_,id)|id.0),&mut pin_cache);
        }
        // Sample artwork at the boundary. Hold also freezes nested symbol time there;
        // Continue keeps the scene clock, including a backwards-running pre-span loop.
        let clock = layer.display_clock(frame).unwrap_or(frame);
        // Carry the fractional offset with the layer's display clock into nested symbols.
        // Hold freezes its clock, whereas Continue retains the fractional scene clock.
        let sample_time = subframe.filter(|_| clock == frame).map(|t| clock as f32 + (t - frame as f32));
        let lc = LayerCtx { timeline:tl, host_frame:frame, host_view, layer, frame: clock, sample_time, kf_start, clip, masks, guide, outline: layer_outline, xf: layer_xf };
        // A layer below full opacity (its own, or a folder's it is in; ADR 0111) fades as one:
        // its artwork composites in a group, and the group blends at the layer's opacity, so
        // its overlapping parts don't show through each other. Mask artwork ignores opacity,
        // and guide artwork is never in the movie; an empty frame needs no group.
        let fade = if masks.is_none() && (!guide || (cx.stage && (layer.editor_only || controllers.is_some()))) && (!elements.is_empty() || has_native) { tl.layer_opacity(index) } else { 1.0 };
        let faded;
        let cx = if fade < 1.0 - 1e-4 {
            let gid = out.groups.len() as u32;
            out.groups.push(Group { parent: cx.group, alpha: fade, blend: crate::BlendMode::Normal, filters: Arc::from(Vec::new()), clip });
            faded = Ctx { group: Some(gid), ..*cx };
            &faded
        } else {
            cx
        };
        let native_cx = Ctx { xf: layer_xf, clip, masks, guide, outline: layer_outline, ..*cx };
        // Shape pieces are the bottom of the artwork stratum. Native NURBS,
        // ordinary symbols and USD/Hydra clip instances occupy a unified
        // ordering above them, rather than drawing all NURBS last.
        for el in elements.iter().filter(|el| matches!(el.kind, ElementKind::Shape(_))) {
            let editor = layer.editor_only || effectors.contains(&el.id) || controllers.is_some();
            let lc = LayerCtx { guide: lc.guide || editor, clip: if editor { None } else { lc.clip }, ..lc };
            eval_element(doc, cx, &lc, el, out, play);
        }
        let non_shapes: Vec<_> = elements.iter().filter(|el| !matches!(el.kind, ElementKind::Shape(_))).collect();
        let native_objects: Vec<_> = doc.native_objects_iter().filter(|obj| controllers.is_none() && obj.owner == NativeOwner::Layer(layer.id) && native_in_keyframe(layer, obj.id, obj.keyed, native_clock)).collect();
        let skin = layer_pose.as_ref().filter(|_| !native_objects.is_empty())
            .map(|(arm, pose)| crate::native_motion::LayerSkin::new(arm, pose));
        for slot in 0..=non_shapes.len() {
            let batch: Vec<_> = native_objects.iter().copied().filter(|obj| {
                let position = obj.stack_position.map(|n| n as usize).unwrap_or_else(|| {
                    if obj.placement == NativePlacement::BelowTimeline { 0 } else {
                        // Historic objects had only Above/Below. Global document
                        // IDs reflect creation order, so reconstruct a useful
                        // position relative to symbols without mutating files.
                        non_shapes.iter().filter(|el| el.id.0 < obj.id).count()
                    }
                }).min(non_shapes.len());
                position == slot
            }).collect();
            emit_native_batch(doc, NativeOwner::Layer(layer.id), &native_cx, layer.id, tl, frame, subframe, out, &batch, skin.as_ref());
            if let Some(el) = non_shapes.get(slot) {
                let editor = layer.editor_only || effectors.contains(&el.id) || controllers.is_some();
                let lc = LayerCtx { guide: lc.guide || editor, clip: if editor { None } else { lc.clip }, ..lc };
                eval_element(doc, cx, &lc, el, out, play);
            }
        }
    }
    if let Some(owner) = symbol_owner {
        emit_native(doc, owner, NativePlacement::AboveTimeline, cx, LayerId(0), tl, frame, subframe, out, None, None);
    }
}

/// Resolve a joint's clip driver from the authored scene at the requested
/// frame, including the clip's layer parenting. Registration origin (0, 0)
/// is used, not the movable transform pivot. No display-list recursion or
/// rig feedback is allowed while reading a target: even a clip on the artwork
/// layer acts as an independently animated controller.
fn clip_effector_transform(doc: &Document, tl: &Timeline, frame: u32, clip: ElementId, scope: Option<crate::puppet::Scope<'_>>) -> Option<Affine> {
    let spaces = tl.has_rig().then(|| tl.rig_spaces_scoped(frame, doc.stage.fps, scope));
    for (index, layer) in tl.layers.iter().enumerate() {
        // A bound controller is an animation input, not a rendered layer.
        // A conventional Off exposure after its last keyframe must not make
        // the joint suddenly fall back to the un-driven pose: keep the final
        // authored transform until the link is explicitly changed/removed.
        let shown = evaluate_timeline_layer(doc, tl, layer.id, frame).or_else(|| {
            let last = layer.end_frame().checked_sub(1)?;
            (frame >= layer.end_frame()).then(|| evaluate_timeline_layer(doc, tl, layer.id, last)).flatten()
        });
        let Some((_, mut elements)) = shown else { continue; };
        if let Some(scope) = scope && crate::puppet::element_layer(tl, layer.id) { scope.apply_elements(layer.id, elements.to_mut()); }
        if let Some(el) = elements.iter().find(|el| el.id == clip && matches!(el.kind, ElementKind::Symbol { .. })) {
            let layer_space = spaces.as_ref().and_then(|spaces| spaces.get(index)).copied().unwrap_or(Affine::IDENTITY);
            let transform = layer_space.mul(&el.transform);
            return transform.is_finite().then_some(transform);
        }
    }
    None
}

/// Evaluate a Bones sublayer exactly as its host's artwork is evaluated.
/// This is the single source of pose for both rendering and the interactive
/// skeleton overlay (including picking and joint markers). Clip-driven joints
/// are evaluated from the requested scene frame, whereas the bone keyframes
/// and springs use the Bones sublayer's own display clock.
pub fn layer_rig_pose(doc: &Document, tl: &Timeline, bones: &Layer, host: LayerId, frame: u32) -> crate::armature::Pose {
    scoped_skeleton(doc,tl,bones,host,frame,None).map(|(_,pose)|pose).unwrap_or_default()
}

pub(crate) fn scoped_skeleton<'a>(doc:&Document,tl:&Timeline,bones:&'a Layer,host:LayerId,frame:u32,scope:Option<crate::puppet::Scope<'_>>)
    -> Option<(Cow<'a,crate::armature::Armature>,crate::armature::Pose)> {
    let sampled=bones.displayed_frame(frame).unwrap_or(frame);
    let source=bones.bone_data_at(sampled)?;
    let _rig_time = crate::render_perf::RIG.start();
    let mut arm=scope.and_then(|s|s.instance_arm(bones,source)).map(Cow::Owned).unwrap_or(Cow::Borrowed(source));
    if scope.is_some() && arm.t_pose {
        arm.to_mut().t_pose=false;
    }
    if bones.stable_ik && arm.is_layer_rig() && !arm.t_pose {
        crate::stable_ik::free(arm.to_mut());
        let pose=stable_history::evaluate(doc,tl,bones,host,frame,scope,&arm);
        return Some((arm,pose));
    }
    let mut base=if scope.is_some() {
        bones.keyframe_at(sampled).map(|key|key.pose.clone()).unwrap_or_default()
    } else {
        crate::spring::sprung_pose(bones,sampled,doc.stage.fps)
            .unwrap_or_else(||crate::armature::pose_at(bones,sampled).unwrap_or_default())
    };
    if let Some(scope)=scope {scope.apply_rig(bones.id,&arm,&mut base);}
    let pose=scene_effectored_pose_scoped(doc,tl,&arm,&base,host,frame,scope.map(|s|(s,bones.id)));
    Some((arm,pose))
}

mod stable_history;

fn collect_targets(doc:&Document,tl:&Timeline,arm:&crate::armature::Armature,host:LayerId,frame:u32,
    context:Option<(crate::puppet::Scope<'_>,LayerId)>,limit:usize)->Vec<crate::stable_ik::Target> {
    if arm.joint_effectors.is_empty() { return Vec::new(); }
    let scope=context.map(|(s,_)|s);
    let host_to_stage = tl.rig_space_scoped(host, frame, doc.stage.fps, scope);
    let Some(stage_to_host) = host_to_stage.inverse() else { return Vec::new(); };
    let mut targets = Vec::new();
    for item in arm.joint_effectors.iter().take(limit) {
        if !arm.contains(item.joint) { continue; }
        let replacement=context.and_then(|(s,layer)|s.drivers().find(|(l,j,_)|*l==layer && *j==item.joint).map(|(_,_,id)|(s,id)));
        let mut follow_rotation=true;
        let world=if let Some((s,id))=replacement {
            let Some((_,external))=s.external.iter().find(|(clip,_)|*clip==id) else{continue};
            let mut xf=*external;
            // An existing locator retains its own animated axes and orientation offset.
            if item.clip!=id {
                let (x,y,r)=s.driver_axes(item.clip);
                follow_rotation=r;
                if (!x || !y || !r) && let Some(base)=clip_effector_transform(doc,tl,frame,item.clip,scope){
                    if !x {xf.m[4]=base.m[4];}
                    if !y {xf.m[5]=base.m[5];}
                    if !r {xf.m[..4].copy_from_slice(&base.m[..4]);follow_rotation=true;}
                }
            }
            xf
        }else{
            let Some(xf)=clip_effector_transform(doc,tl,frame,item.clip,scope) else{continue};
            xf
        };
        let relative = stage_to_host.mul(&world);
        let local = relative.apply(Vec2::ZERO);
        let orientation = item.rotation_offset.filter(|_|follow_rotation).and_then(|offset| {
            let angle = relative.decompose().rotation + offset;
            angle.is_finite().then_some(angle)
        });
        if local.is_finite() { targets.push((item.joint, local, item.strength.clamp(0.0, 1.0), orientation)); }
    }
    targets
}

/// Evaluate clip-driven joints after the keyed/sprung pose, without modifying
/// animation keys. Hard pin has priority; a Free/Sticky joint uses the existing
/// bounded IK solver with its effector target. Targets are solved once in ascending hierarchy depth.
#[cfg(test)]
pub(crate) fn scene_effectored_pose(doc: &Document, tl: &Timeline, arm: &crate::armature::Armature, pose: &crate::armature::Pose, host: LayerId, frame: u32) -> crate::armature::Pose {
    scene_effectored_pose_scoped(doc, tl, arm, pose, host, frame, None)
}

fn scene_effectored_pose_scoped(doc: &Document, tl: &Timeline, arm: &crate::armature::Armature, pose: &crate::armature::Pose, host: LayerId, frame: u32, context: Option<(crate::puppet::Scope<'_>,LayerId)>) -> crate::armature::Pose {
    if arm.t_pose || arm.joint_effectors.is_empty() { return pose.clone(); }
    let mut targets=collect_targets(doc,tl,arm,host,frame,context,16);
    if targets.is_empty() { return pose.clone(); }
    let mut result = pose.clone();
    // A controller's rotation must be present DURING positional IK. Applying
    // it after solving moves the descendants away from their controllers,
    // which looks like a joint detaching on the next animated frame.
    for &(joint, _, strength, angle) in &targets {
        if strength <= 0.0 || arm.joint_pinned(joint) { continue; }
        let Some(target) = angle else { continue; };
        let current = result.joint_rotation(arm, joint);
        let delta = (target - current + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
        result.set_joint_rotation(arm, joint, current + delta * strength);
    }
    // Independent roots may follow independent controllers. A root already
    // governed by another active controller must not slide under a sibling's
    // IK request (the requests may be physically incompatible).
    let root_of = |mut joint: ElementId| {
        for _ in 0..arm.bones.len() {
            let Some(parent) = arm.bone_into(joint).filter(|b| b.layer_joint) else { break; };
            joint = parent.parent;
        }
        joint
    };
    targets.sort_by_key(|&(joint, ..)| arm.bone_into(joint).map_or(0, |b| arm.chain(b.id).len()));
    // CCD works on displayed angles, without projecting Sticky or springs
    // again on every trial. Pass links separately for branch scoring.
    // Bone locks here only bound movable_chain. They
    // are never added to pinned_joints, which would reset the pose to rest.
    let mut rig = crate::armature::Armature { bones: arm.bones.clone(), ..Default::default() };
    for bone in &mut rig.bones {
        bone.pinned = arm.joint_pinned(bone.child);
        if arm.bone_into(bone.parent).is_none() {
            // Shared translation is handled only by the explicit root fallback.
            bone.slide_x = None;
            bone.slide_y = None;
        }
    }
    result = result.allowed(arm);
    for &(joint, target, strength, _) in &targets {
        if strength <= 0.0 || arm.joint_pinned(joint) { continue; }
        let displayed = arm.constrained_pose(&result);
        let root = root_of(joint);
        let root_fixed = arm.joint_pinned(root) || arm.bones.iter().any(|b| arm.joint_pinned(b.child) && root_of(b.child) == root);
        let mut slide = None;
        if let Some(incoming) = arm.bone_into(joint).filter(|b| b.layer_joint) {
            let shared = targets.iter().any(|&(other, _, power, _)| other != joint && power > 0.0 && root_of(other) == root);
            let can_slide = !shared && !root_fixed && strength >= 0.999;
            let Some(solved) = crate::armature::solve_effector_target_with_links(&rig, &[], &displayed, incoming.id, incoming.tail, target, 96, can_slide, &arm.angle_links) else { continue };
            let blended = displayed.lerp(&solved.pose, strength, arm);
            let chain = crate::armature::movable_chain(&rig, incoming.id);
            if can_slide {
                if let Some(first) = chain.last() { slide = Some(blended.slide(first.id)); }
            }
            for bone in chain {
                if let Some(channel) = result.0.iter_mut().find(|j| j.bone == bone.id) {
                    channel.angle = blended.angle(bone.id);
                    channel.effector_driven = true;
                }
            }
            if let Some(b) = rig.bones.iter_mut().find(|b| b.id == incoming.id) { b.pinned = true; }
        } else if !root_fixed {
            let shown = crate::armature::bones_at(&rig, &[], &displayed);
            let Some(at) = shown.iter().find(|at| arm.bone(at.id).is_some_and(|b| b.parent == joint)) else { continue };
            slide = Some(displayed.slide(at.id) + (target - at.head) * strength);
        }
        if let Some(offset) = slide {
            for bone in arm.bones.iter().filter(|b| b.parent == root && b.layer_joint) {
                result.set_slide(bone.id, bone.allow_slide(offset));
                if let Some(channel) = result.0.iter_mut().find(|j| j.bone == bone.id) {
                    channel.effector_slide = true;
                }
            }
        }
    }
    result
}

/// New native geometry belongs to keyframes; unindexed R80–R91 data retains legacy visibility.
fn native_in_keyframe(layer: &Layer, native: u64, keyed: bool, frame: u32) -> bool {
    !keyed || layer.keyframe_at(frame).is_some_and(|key| key.native_ids.contains(&native))
}

/// Emit independent native raster tiles through the *same* DisplayList consumed by Stage,
/// the CPU renderer and frame export. Each tile inherits the native object's layer/clip,
/// mask, transform, color and symbol-instance identity. The renderer owns no authored data.
fn emit_native(doc: &Document, owner: NativeOwner, placement: NativePlacement, cx: &Ctx<'_>, layer: LayerId, tl: &Timeline, frame: u32, subframe: Option<f32>, out: &mut DisplayList, native_filter: Option<u64>, layer_pose: Option<&crate::native_motion::LayerSkin<'_>>) {
    let objects: Vec<_> = doc.native_objects_iter().filter(|obj| obj.owner == owner && obj.placement == placement && native_filter.is_none_or(|id| obj.id == id)).filter(|obj| {
        match owner {
            NativeOwner::Layer(id) => tl.layer(id).is_none_or(|layer| native_in_keyframe(layer, obj.id, obj.keyed, layer.displayed_frame(frame).unwrap_or(frame))),
            NativeOwner::Symbol(_) => true,
        }
    }).collect();
    emit_native_batch(doc, owner, cx, layer, tl, frame, subframe, out, &objects, layer_pose);
}

/// Sample on the evaluation thread, deform owned files and rasterize small
/// independent ROIs on Rayon, then publish in authored order. Never send the mutable Work
/// budget or Puppet context to workers. Bound speculative geometry to four objects.
fn emit_native_batch<'a>(doc: &Document, owner: NativeOwner, cx: &Ctx<'_>, layer: LayerId, tl: &Timeline, frame: u32, subframe: Option<f32>, out: &mut DisplayList, objects: &[&'a crate::native_nurbs::NativeNurbsObject], layer_pose: Option<&crate::native_motion::LayerSkin<'_>>) {
    let width = rayon::current_num_threads().clamp(1, 4);
    for batch in objects.chunks(width) {
        if crate::render_perf::cancelled() { return; }
        let mut jobs = Vec::with_capacity(batch.len());
        for &obj in batch {
            if !cx.work.spend(1) { break; }
            let sampled = (|| {
                let instance = cx.root.map(|(_, id)| id.0);
                let clock = match owner {
                    NativeOwner::Layer(id) => tl.layer(id).and_then(|layer| layer.display_clock(frame)).unwrap_or(frame),
                    NativeOwner::Symbol(_) => frame,
                };
                let time = subframe.filter(|_| clock == frame).unwrap_or(clock as f32);
                let (sampled, file) = if let Some(scope) = cx.puppet && (matches!(owner, NativeOwner::Symbol(_)) || crate::puppet::visible_layer(tl,layer)) {
                    scope.sample_native(obj,time+1.0,instance)?
                } else if tl.layers.iter().any(|l|l.puppet_labels) { obj.held_at(clock.saturating_add(1)).sampled(clock as f32+1.0,instance)? } else {obj.sampled(time+1.0,instance)?};
                Ok::<_, String>((sampled, file))
            })();
            jobs.push((obj, sampled));
        }
        let deform = |(obj, sampled): (&'a crate::native_nurbs::NativeNurbsObject, Result<(crate::native_nurbs::NativeNurbsObject, craft_nurbs::CurveFile), String>)| {
            let result = sampled.and_then(|(sampled, mut file)| {
                if sampled.visible && sampled.opacity != 0.0 {
                    let _time = crate::render_perf::DEFORM.start();
                    if let Some(skin) = layer_pose {
                        skin.apply(&mut file, &sampled, false, tl.layer(layer).is_none_or(|l| l.delta_mush))?;
                    } else {
                        crate::native_motion::apply_legacy_bone_anchors(&mut file, &sampled, tl, frame)?;
                    }
                }
                Ok((sampled, file))
            });
            (obj, result)
        };
        let jobs: Vec<_> = if jobs.len() > 1 && (layer_pose.is_some() || jobs.iter().any(|(obj, _)| !obj.anchors.is_empty())) {
            jobs.into_par_iter().map(deform).collect()
        } else { jobs.into_iter().map(deform).collect() };
        if crate::render_perf::cancelled() { return; }
        let mut jobs = jobs.into_iter().peekable();
        while jobs.peek().is_some() {
            let mut plans = Vec::with_capacity(jobs.len());
            let mut pending = 0usize;
            for (obj, sampled) in jobs.by_ref() {
                if crate::render_perf::cancelled() { return; }
                let sampled = sampled.and_then(|(sampled, mut file)| {
                    if !sampled.visible || sampled.opacity == 0.0 { return Ok((sampled, None)); }
                    doc.hide_transient_debris(obj.id,&mut file);
                    let previews = if matches!(sampled.representation, crate::NativeRepresentation::Region { .. }) {
                        // Inherited transforms can enlarge a Region even when its own
                        // matrix is unchanged. Evaluate at the resulting pixel density.
                        let m = cx.xf.m;
                        let parent = m[0].hypot(m[1]).max(m[2].hypot(m[3])).max(1.0);
                        crate::native_render::with_native_display_scale(crate::native_render::display_scale()*parent, || {
                            crate::native_render::prepare_preview(&sampled, &file, |bitmap| doc.bitmap(crate::BitmapId(bitmap)).and_then(|b| b.pixels()))
                        })?
                    } else {
                        crate::native_render::prepare_preview(&sampled, &file, |bitmap| doc.bitmap(crate::BitmapId(bitmap)).and_then(|b| b.pixels()))?
                    };
                    pending += usize::from(previews.pending());
                    Ok((sampled, Some(previews)))
                });
                // Account a large ready image against the frame budget before
                // preparing another one. Only small ROIs accumulate in a group.
                let flush = matches!(&sampled, Ok((_, Some(plan))) if plan.large());
                plans.push((obj, sampled));
                if flush { break; }
            }
            if crate::render_perf::cancelled() { return; }
            // The plan already owns the effective scale. No thread-local Stage
            // state, mutable frame budget or Puppet context crosses this boundary.
            let finish = |(obj, plan): (&'a crate::native_nurbs::NativeNurbsObject, Result<(crate::native_nurbs::NativeNurbsObject, Option<crate::native_render::PreviewPlan>), String>)| {
                let result = plan.and_then(|(sampled, plan)| {
                    let tiles = match plan { Some(plan) => plan.finish(pending > 1)?, None => Vec::new() };
                    Ok((sampled, tiles))
                });
                (obj, result)
            };
            let results: Vec<_> = if pending > 1 {
                plans.into_par_iter().map(finish).collect()
            } else { plans.into_iter().map(finish).collect() };
            for (obj, sampled) in results {
                match sampled {
                    Ok((sampled, previews)) => {
                        // Do not leave a partially tiled object if the evaluation memory cap is hit.
                        let needed: u64 = previews.iter().map(|tile| u64::from(tile.pixels.width) * u64::from(tile.pixels.height)).sum();
                        if !cx.work.native_pixels(needed) { out.left_out = true; return; }
                        for preview in previews {
                            let (x, y) = (preview.x, preview.y);
                            let (w, h) = (preview.pixels.width as f32 / preview.scale, preview.pixels.height as f32 / preview.scale);
                            let (layer, element) = cx.root.unwrap_or((layer, crate::ElementId(obj.id)));
                            out.items.push(DisplayItem {
                                path: Arc::new(Path::rect(x, y, w, h)),
                                transform: cx.xf.mul(&sampled.transform),
                                fill: Some(Paint::Bitmap { bitmap: crate::BitmapId(0), repeat: false, matrix: Affine::translate(x, y).mul(&Affine::scale(1.0 / preview.scale, 1.0 / preview.scale)) }),
                                stroke: None, fill_rule: FillRule::NonZero,
                                color: cx.color.concat(&ColorTransform::alpha(sampled.opacity)),
                                layer, element, outline: cx.outline, clip: cx.clip, masks: cx.masks,
                                guide: cx.guide, group: cx.group, image: Some(preview.pixels), smooth: true, warp: None,
                            });
                        }
                    }
                    // The native object remains authored, but the evaluation explicitly reports
                    // unsupported geometry or exhausted budgets instead of pretending to render it.
                    Err(error) => {
                        crate::native_render::report_native_issue(obj, "scene/evaluate", &error);
                        out.left_out = true;
                    }
                }
            }
        }
        if cx.work.ran_out() { return; }
    }
}

/// A Graphic Symbol follows the actual parent frame even when the host layer holds
/// its first/last keyed artwork outside the authored span. Looping symbols also run
/// backwards through their timeline during pre-visibility; PlayOnce and SingleFrame
/// retain their regular boundary behaviour.
pub(crate) fn graphic_frame(mode: crate::LoopMode, frame: u32, start: u32, first: u32, len: u32) -> u32 {
    if frame >= start || mode != crate::LoopMode::Loop {
        return mode.local_frame(frame.saturating_sub(start), first, len);
    }
    let len = i64::from(len.max(1));
    let offset = (i64::from(frame) - i64::from(start)).rem_euclid(len);
    mode.local_frame(offset as u32, first, len as u32)
}

/// The layer an element is drawn on, as [`eval_element`] needs it.
#[derive(Clone, Copy)]
struct LayerCtx<'a> {
    timeline: &'a Timeline,
    host_frame: u32,
    host_view: Affine,
    layer: &'a Layer,
    frame: u32,
    /// Fractional display clock, only while rendering temporal shutter samples.
    sample_time: Option<f32>,
    /// The first frame of the keyframe the element is on.
    kf_start: u32,
    clip: Option<u32>,
    masks: Option<u32>,
    guide: bool,
    outline: Option<Rgba>,
    /// The layer's space (and, inside a group, the group's) to stage space.
    xf: Affine,
}

fn eval_element(doc: &Document, cx: &Ctx<'_>, lc: &LayerCtx<'_>, el: &Element, out: &mut DisplayList, play: Option<&Play<'_>>) {
    // Every element drawn counts, however deep, and a shape by the size of its outline: see
    // MAX_EVAL_ELEMENTS.
    if !cx.work.visit(el) {
        return;
    }
    let LayerCtx { layer, frame, sample_time, kf_start, clip, masks, guide, outline: layer_outline, xf: layer_xf, .. } = *lc;
    // In the player, a symbol instance has its own path, and maybe properties a script set.
    let child = match (&el.kind, play) {
        (ElementKind::Symbol { .. }, Some(p)) => Some(p.child(el.id)),
        // So is a dynamic or input text field (ADR 0066).
        (ElementKind::Text(t), Some(p)) if t.field.is_some() => Some(p.child(el.id)),
        _ => None,
    };
    let set;
    let el: &Element = match child.as_ref().and_then(|c| c.state.props.get(&c.path)) {
        Some(ov) if !ov.shown() => return,
        Some(ov) => {
            set = ov.apply(el);
            &set
        }
        None => el,
    };
    let (root_layer, root_el) = cx.root.unwrap_or((layer.id, el.id));
    let mut instance_path = cx.instance_path.to_vec();
    instance_path.extend([layer.id.0, el.id.0]);
    let xf = layer_xf.mul(&el.transform);
    let fx = el.color.transform();
    let color = cx.color.concat(&fx);
    match &el.kind {
        ElementKind::Shape(s) => {
            // Inside a 9-slice instance, the shape's outline is cut and mapped (bitmap
            // fills scale normally, as in Animate).
            let sliced = cx.slice.filter(|_| !matches!(s.fill, Some(Paint::Bitmap { .. }))).map(|sl| sliced_shape(s, &el.transform, &sl));
            let is_sliced = sliced.is_some();
            let (path, transform, fill, stroke) = match sliced {
                Some(x) => x,
                None => (s.path.clone(), xf, s.fill.clone(), s.stroke.clone()),
            };
            out.items.push(DisplayItem {
                path,
                transform,
                fill,
                stroke,
                fill_rule: s.fill_rule,
                color,
                layer: root_layer,
                element: root_el,
                outline: layer_outline,
                clip,
                masks,
                guide,
                group: cx.group,
                image: match &s.fill {
                    Some(Paint::Bitmap { bitmap, .. }) => doc.bitmap(*bitmap).and_then(crate::Bitmap::pixels),
                    _ => None,
                },
                smooth: match &s.fill {
                    Some(Paint::Bitmap { bitmap, .. }) => doc.bitmap(*bitmap).is_none_or(|b| b.smoothing),
                    _ => true,
                },
                // A bitmap bent by its warp is drawn through the mesh (ADR 0079).
                warp: match &s.fill {
                    Some(Paint::Bitmap { .. }) if !is_sliced => s.live_warp().filter(|w| !w.at_rest()).and_then(crate::warp::Warp::mesh).map(Arc::new),
                    _ => None,
                },
            });
        }
        ElementKind::Text(t) => {
            // Text with filters draws on its own, as a movie clip does (ADR 0099): its items
            // composite in a group the filters run on, and the group fades at the text's alpha.
            // (Mask artwork takes neither.)
            let (color, group) = if masks.is_none() && crate::filter::any_active(&t.filters) {
                let gid = out.groups.len() as u32;
                out.groups.push(Group { parent: cx.group, alpha: fx.alpha_factor().unwrap_or(1.0), blend: crate::BlendMode::Normal, filters: crate::filter::active(&t.filters).into(), clip });
                let inner = if fx.alpha_factor().is_some() { fx.without_alpha() } else { fx };
                (cx.color.concat(&inner), Some(gid))
            } else {
                (color, cx.group)
            };
            let item = |path: Arc<Path>, transform: Affine, fill: Option<Paint>, stroke: Option<Stroke>, clip: Option<u32>, masks: Option<u32>| DisplayItem {
                path,
                transform,
                fill,
                stroke,
                fill_rule: FillRule::NonZero,
                color,
                layer: root_layer,
                element: root_el,
                outline: layer_outline,
                clip,
                masks,
                guide,
                group,
                image: None,
                smooth: true,
                warp: None,
            };
            match &t.field {
                // Mask artwork: a field's text masks; its box and border don't.
                Some(f) if masks.is_none() => {
                    let live = child.as_ref().map(|c| (c.state.fields.get(&c.path), c.state.focus.as_deref() == Some(c.path.as_slice())));
                    field_items(t, f, live, xf, clip, out, item);
                }
                _ => match child.as_ref().and_then(|c| c.state.fields.get(&c.path)).and_then(|s| s.look.as_ref()) {
                    Some(l) => out.items.push(item(l.outline.clone(), xf, Some(Paint::Solid(t.color)), None, clip, masks)),
                    // One item per colour (ADR 0085), with its link.
                    None => text_fills(t, out, |path, color| item(path, xf, Some(Paint::Solid(color)), None, clip, masks)),
                },
            }
        }
        ElementKind::Camera => {}
        // A group (ADR 0073): its members, placed and coloured by it, as if they stood on its layer
        // (graphics and movie clips inside keep time with it), picked as it. Below full opacity it
        // fades as one, as an instance does.
        ElementKind::Group { members } => {
            if cx.depth > MAX_SYMBOL_DEPTH + crate::MAX_GROUP_DEPTH {
                return;
            }
            let fade = fx.alpha_factor().unwrap_or(1.0);
            let (color, group) = if masks.is_none() && fade < 1.0 - 1e-4 {
                let gid = out.groups.len() as u32;
                out.groups.push(Group { parent: cx.group, alpha: fade, blend: crate::BlendMode::Normal, filters: Arc::from(Vec::new()), clip });
                (cx.color.concat(&fx.without_alpha()), Some(gid))
            } else {
                (color, cx.group)
            };
            let inner = Ctx { color, depth: cx.depth + 1, root: Some((root_layer, root_el)), group, slice: None, camera: None, puppet: None, puppet_instance: false, instance_path: &instance_path, ..*cx };
            let lc = LayerCtx { xf, ..*lc };
            for m in members.layers.iter().rev().filter(|l| l.visible && l.kind != LayerKind::Guide).filter_map(|l| l.keyframe_at(0)).flat_map(|k| k.elements.iter()) {
                eval_element(doc, &inner, &lc, m, out, play);
            }
        }
        ElementKind::Symbol { symbol, loop_mode, first_frame, playback, blend, filters, .. } => {
            let Some(sym) = cx.work.symbol(doc, *symbol) else {
                if cx.work.ran_out() { return; }
                if let Some(binding) = doc.references.linked_symbol(*symbol) {
                    if doc.references.source(binding.source_kind, &binding.namespace).is_some_and(|source| !source.enabled) { return; }
                    let mut stroke = Stroke::new(Rgba::hex(0xdf2828), 1.0);
                    stroke.style.dash = crate::Dash::dashed(4.0, 4.0);
                    stroke.style.cap = crate::Cap::Butt;
                    out.items.push(DisplayItem {
                        path: Arc::new(Path::rect(-25.0, -25.0, 50.0, 50.0)),
                        transform: xf,
                        fill: Some(Paint::Solid(Rgba::new(1.0, 1.0, 1.0, 0.001))),
                        stroke: Some(stroke),
                        fill_rule: FillRule::NonZero,
                        color: crate::ColorTransform::default(),
                        layer: root_layer, element: root_el, outline: None, clip,
                        masks, guide, group: cx.group, image: None, smooth: true, warp: None,
                    });
                }
                return;
            };
            let len = sym.timeline.frame_count();
            // Keep source time as a float: trimming and speed must also follow subframe
            // sampling (Motion Blur) rather than snapping to integer MovieClip frames.
            let elapsed = match (sym.kind, &child) {
                (SymbolKind::MovieClip, Some(_)) if layer.pre_visibility == crate::OutsideFrameMode::Continue
                    && layer.keyframes.first().is_some_and(|key| frame < key.start) =>
                    Some(frame as f32 - instance_start(layer, frame, el.id, *symbol) as f32),
                (SymbolKind::MovieClip, Some(c)) => Some(c.state.clip_frame(&c.path, len) as f32),
                (SymbolKind::MovieClip, None) => Some(frame as f32 - instance_start(layer, frame, el.id, *symbol) as f32),
                _ => None,
            };
            let clip_time = elapsed.and_then(|offset| playback.sample(offset + sample_time.map_or(0.0, f32::fract), len));
            if elapsed.is_some() && clip_time.is_none() { return; }
            let local = match (sym.kind, &child) {
                (SymbolKind::Graphic, _) => graphic_frame(*loop_mode, frame, kf_start, *first_frame, len),
                (SymbolKind::Button, Some(c)) => c.state.button_frame(&c.path, len),
                (SymbolKind::Button, None) => 0,
                (SymbolKind::MovieClip, _) => clip_time.unwrap_or(0.0).floor() as u32,
            };
            // An instance below full opacity fades as one: its contents composite in a
            // group at full opacity, and the group blends at the instance's alpha. (Mask
            // artwork ignores opacity, so it never needs one.)
            // A blend mode composites the instance on its own too, then blends it.
            // An alpha offset (Advanced) changes each item's alpha on its own: it stays
            // in the items' transform, and the group (for a blend or filters) is opaque.
            let fade = fx.alpha_factor().unwrap_or(1.0);
            let (color, group) = if masks.is_none() && (fade < 1.0 - 1e-4 || !blend.is_normal() || crate::filter::any_active(filters)) {
                let gid = out.groups.len() as u32;
                out.groups.push(Group { parent: cx.group, alpha: fade, blend: *blend, filters: crate::filter::active(filters).into(), clip });
                let inner = if fx.alpha_factor().is_some() { fx.without_alpha() } else { fx };
                (cx.color.concat(&inner), Some(gid))
            } else {
                (color, cx.group)
            };
            // A symbol with 9-slice guides, scaled: its shapes are sliced (ADR 0055).
            let slice = crate::nine_slice::slicing(doc, sym, &el.transform).map(|s| Slicing { post: layer_xf.mul(&s.post), ..s });
            // Sample the containing timeline at its own clock, before switching to the phase.
            let evaluated_timing=puppet_sample(doc,sym,playback,local,&instance_path);
            let playback=evaluated_timing.as_ref();
            let puppet=crate::puppet::Scope::new(sym,playback,local);
            let external=external_drivers(doc,lc.timeline,lc.host_frame,el.id,xf,lc.host_view,cx.puppet,puppet);
            let puppet=puppet.map(|scope|{let mut v=scope.with_external(&external); v.host=Some((lc.timeline,layer.id,el.id,lc.host_frame,sym,&instance_path)); v});
            let inner = Ctx { work: cx.work, xf, color, depth: cx.depth + 1, root: Some((root_layer, root_el)), outline: layer_outline, stage: cx.stage, clip, masks, guide, group, camera: None, slice, puppet, puppet_instance: playback.puppet_phase == Some(local) && crate::puppet::ready(sym), instance_path: &instance_path };
            // A symbol is not a still image: its own tween phase must follow the
            // shutter sample. The integer local frame keeps looping/instance-start
            // semantics; only its fractional remainder is carried into the child.
            // Single Frame graphics and Buttons intentionally remain frozen.
            let inner_time = match (sym.kind, sample_time) {
                (SymbolKind::Graphic, Some(t)) if *loop_mode != crate::LoopMode::SingleFrame => Some(local as f32 + t.fract()),
                (SymbolKind::MovieClip, Some(_)) => clip_time,
                _ => None,
            };
            let first_item = out.items.len();
            eval_timeline(doc, &sym.timeline, local, &inner, out, child.as_ref(), inner_time);
            // USD Hydra owns its image inside this symbol. A host document may also
            // contain a referenced bitmap with the same transient ID: global bitmap
            // lookup is not authoritative for this private raster. Bind the pixels
            // from the definition being evaluated, not from an unrelated Library item.
            if let Some(bitmap) = sym.usd.as_ref().and_then(|usd| usd.embedded_image.as_ref()) {
                if let Some(pixels) = bitmap.pixels() {
                    for item in &mut out.items[first_item..] {
                        if matches!(&item.fill, Some(Paint::Bitmap { bitmap: id, .. }) if *id == bitmap.id) {
                            item.image = Some(pixels.clone());
                            item.smooth = bitmap.smoothing;
                        }
                    }
                }
            }
        }
    }
}

/// A text block's authored outline as items, one per colour piece (ADR 0085), recording the
/// links of pieces that have one.
fn text_fills(t: &crate::TextBlock, out: &mut DisplayList, item: impl Fn(Arc<Path>, Rgba) -> DisplayItem) {
    for (color, url, path) in t.fill_paths() {
        if !url.is_empty() {
            out.links.push((out.items.len() as u32, Arc::from(url)));
        }
        out.items.push(item(path, color));
    }
}

/// The highlight behind selected text in a focused field.
pub const SELECTION: Rgba = Rgba::new(0.62, 0.78, 1.0, 1.0);

/// A dynamic or input field's items (ADR 0066): its background, its text cut to its box, the
/// selection and caret when it has the keyboard, and its border. `live` is its state in the
/// player (and whether it is focused); without one, it shows its authored outline.
fn field_items(t: &crate::TextBlock, f: &crate::TextField, live: Option<(Option<&crate::field::FieldState>, bool)>, xf: Affine, clip: Option<u32>, out: &mut DisplayList, item: impl Fn(Arc<Path>, Affine, Option<Paint>, Option<Stroke>, Option<u32>, Option<u32>) -> DisplayItem) {
    let (w, h) = (t.box_width.max(0.0), t.box_height.max(0.0));
    let rect = Arc::new(Path::rect(0.0, 0.0, w, h));
    if f.background {
        out.items.push(item(rect.clone(), xf, Some(Paint::Solid(f.background_color)), None, clip, None));
    }
    // The box clips what is inside it.
    let inner = out.clip_parents.len() as u32;
    out.clip_parents.push(clip);
    out.items.push(item(rect.clone(), xf, Some(Paint::Solid(Rgba::BLACK)), None, clip, Some(inner)));
    let (state, focused) = live.unwrap_or((None, false));
    let scroll = state.map_or(anicraft_geom::Vec2::ZERO, |s| s.scroll);
    let text_xf = xf.mul(&Affine::translate(-scroll.x, -scroll.y));
    let look = state.and_then(|s| s.look.as_deref());
    // The selection, under the text.
    if let (true, Some(st), Some(look)) = (focused, state, look) {
        let (a, b) = st.selection();
        if a != b {
            for (row, l) in look.lines.iter().enumerate() {
                let (from, to) = (a.max(l.start), b.min(l.end));
                if from > to || (from == to && !(a <= l.end && b > l.end)) {
                    continue;
                }
                // One stretch per direction the selection runs through (ADR 0130).
                let mut spans = l.spans(from, to);
                if b > l.end {
                    // The line break is selected too: a little past where the line ends.
                    let (x, tail) = (l.x_at(l.end), t.size * 0.25);
                    match spans.last_mut() {
                        Some(last) if !l.rtl && (last.1 - x).abs() < 1e-3 => last.1 = x + tail,
                        _ if l.rtl => spans.push((x - tail, x)),
                        _ => spans.push((x, x + tail)),
                    }
                }
                let y = row as f32 * look.line_height;
                for (x0, x1) in spans {
                    let r = Path::rect(crate::FIELD_GUTTER + x0, crate::FIELD_GUTTER + y, (x1 - x0).max(0.0), look.line_height);
                    out.items.push(item(Arc::new(r), text_xf, Some(Paint::Solid(SELECTION)), None, Some(inner), None));
                }
            }
        }
    }
    // The text: laid out by the player when it changed, else the authored outline (a field whose
    // text changed but couldn't be laid out shows none).
    match (state.and_then(|s| s.text.as_ref()), look) {
        (_, Some(l)) if !l.pieces.is_empty() => {
            for (color, piece) in l.pieces.iter() {
                out.items.push(item(piece.clone(), text_xf, Some(Paint::Solid(*color)), None, Some(inner), None));
            }
        }
        (_, Some(l)) => out.items.push(item(l.outline.clone(), text_xf, Some(Paint::Solid(t.color)), None, Some(inner), None)),
        (None, None) => text_fills(t, out, |path, color| item(path, text_xf, Some(Paint::Solid(color)), None, Some(inner), None)),
        (Some(_), None) => {}
    }
    // The caret, in an input field with the keyboard and nothing selected.
    if let (true, Some(st), crate::TextKind::Input) = (focused, state, f.kind)
        && st.caret == st.anchor
    {
        let (at, lh) = look.map_or((anicraft_geom::Vec2::ZERO, t.size * 1.2), |l| (l.caret_at(st.caret), l.line_height));
        let r = Path::rect(crate::FIELD_GUTTER + at.x - 0.5, crate::FIELD_GUTTER + at.y, 1.0, lh);
        out.items.push(item(Arc::new(r), text_xf, Some(Paint::Solid(t.color)), None, Some(inner), None));
    }
    if f.border {
        let mut s = Stroke::new(f.border_color, 1.0);
        s.style.join = crate::Join::Miter;
        out.items.push(item(rect, xf, None, Some(s), clip, None));
    }
}

/// A shape inside a 9-slice instance (ADR 0055): its outline placed by its own transform, then
/// cut at the guides and mapped piecewise; drawn by the instance's transform without its scale.
/// The stroke keeps its width (times the shape's own scale inside the symbol); gradients follow
/// the map, their size the shape's own scale times the instance's.
fn sliced_shape(s: &Shape, own: &Affine, sl: &Slicing) -> (Arc<Path>, Affine, Option<Paint>, Option<Stroke>) {
    let path = Arc::new(anicraft_geom::slice::slice_path(&s.path, own, &sl.map));
    let k = own.mean_scale();
    let stroke = s.stroke.as_ref().map(|st| if (k - 1.0).abs() > 1e-6 { st.scaled(k) } else { st.clone() });
    let at = |p: anicraft_geom::Vec2| sl.map.map(own.apply(p));
    let size = k * sl.scale.mean_scale();
    let fill = s.fill.as_ref().map(|f| {
        let mut f = f.clone();
        match &mut f {
            Paint::Linear { start, end, .. } => {
                *start = at(*start);
                *end = at(*end);
            }
            Paint::Radial { center, radius, matrix, .. } => {
                // The ring's shape (its matrix's linear part) stays, round the mapped centre.
                let c = at(matrix.apply(*center));
                let l = Affine { m: [matrix.m[0], matrix.m[1], matrix.m[2], matrix.m[3], 0.0, 0.0] };
                if *matrix != Affine::IDENTITY {
                    *matrix = Affine::translate(c.x, c.y).mul(&l).mul(&Affine::translate(-c.x, -c.y));
                }
                *center = c;
                *radius *= size;
            }
            Paint::Solid(_) | Paint::Bitmap { .. } => {}
        }
        f
    });
    (path, sl.post, fill, stroke)
}

#[cfg(test)]
mod fractional_symbol_tests {
    use super::*;

    #[test]
    fn graphic_symbol_tween_advances_inside_one_parent_frame() {
        let doc = crate::sample::demo();
        let id = doc.timeline(0).layers.iter().find(|layer| layer.name == "Star").map(|layer| layer.id).expect("demo Star layer");
        let at = |t| evaluate_scene_fractional(&doc, 0, t).items.iter().find(|item| item.layer == id).map(|item| item.transform);
        let a = at(3.2).expect("visible star at 3.2");
        let b = at(3.8).expect("visible star at 3.8");
        assert_ne!(a.m, b.m, "nested Graphic Symbol must advance between temporal shutter samples");
    }

    #[test]
    fn movieclip_tween_advances_inside_one_parent_frame() {
        let doc = crate::sample::interactive();
        let layer = doc.timeline(0).layers.iter().find(|layer| layer.name == "Show").expect("demo Show layer");
        let instance_id = layer.keyframe_at(6).and_then(|key| key.elements.iter().find(|element| element.name == "spinner")).map(|element| element.id).expect("animated MovieClip instance");
        let at = |t| evaluate_scene_fractional(&doc, 0, t).items.iter().filter(|item| item.element == instance_id).map(|item| item.transform).collect::<Vec<_>>();
        assert_ne!(at(6.2), at(6.8), "MovieClip's own tween must advance between shutter samples");
    }
}

#[cfg(test)]
#[path = "eval_tests.rs"]
pub(crate) mod tests;

#[cfg(test)]
#[path = "pivot_tests.rs"]
mod pivot_tests;
