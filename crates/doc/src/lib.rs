//! AniCraft document model (layer L1).
//!
//! A document is plain data. Time is a function: [`evaluate`] turns a document and a frame into
//! a flat [`DisplayList`], which renderers draw. Nothing here mutates during playback.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub use anicraft_audio as audio;
pub use anicraft_actions as actions;

pub mod aids;
pub mod references;
pub mod native_nurbs;
pub mod usd_hydra;
pub mod native_motion;
pub mod native_attachment_controls;
pub mod native_attachments;
pub mod puppet;
pub mod puppet_address;
#[cfg(all(feature="puppet-python",not(target_arch="wasm32")))]
pub mod puppet_auto;

/// Release Python state for a session that is permanently replaced.
pub fn release_python_document(document: u64) {
    #[cfg(all(feature="puppet-python",not(target_arch="wasm32")))]
    puppet_auto::release_document(document);
    #[cfg(not(all(feature="puppet-python",not(target_arch="wasm32"))))]
    let _ = document;
}

pub mod native_routing;
pub mod native_pin;
pub mod geometry_context;
mod native_render;
pub mod render_perf;
mod native_bake;
pub use native_bake::NativeBake;
pub use usd_hydra::{UsdHydra, UsdHydraSpec};
pub use native_render::{with_native_display_scale, native_debris_preview_curves, native_debris_preview_records, native_debris_snapshot};
pub mod parenting;
pub mod armature;
pub mod layer_rig;
pub mod spring;
pub mod skin;
pub mod weights;
pub mod warp;
mod bitmap;
mod color_effect;
pub mod camera;
pub mod data;
mod filter;
mod easing;
mod eval;
pub mod stable_ik;
pub mod field;
mod hints;
pub mod nine_slice;
pub mod library;
pub mod motion;
pub mod motion_blur;
mod layer_fx;
pub mod fx_curve;
pub mod path_table;
pub mod width;
pub mod stroke_style;
pub mod player;
pub mod publish;
pub mod html_text;
pub mod rich_text;
pub mod sample;
pub mod templates;
pub mod sound;
pub mod swatch;
pub mod video;

pub use filter::{Channel, FILTER_PARAMS, Filter, FilterColor, FilterEntry, FilterParam, FilterProp, FilterSide, MAX_FILTER_SLOTS, pairing as filter_pairing, active as active_filters, any_active as any_active_filter, pairs_up as filters_pair_up, MAX_BLUR, MAX_QUALITY, MAX_RAMP_STOPS, REST_SNAP, default_bevel_ramp, default_glow_ramp, pinned_stop, ramp_at};
pub use bitmap::{Bitmap, BitmapId, ImageError, MAX_BITMAP_EDGE, Pixels, base64_decode, base64_encode, decode_png, image_to_png};
pub use easing::{CustomEase, EaseDir, EaseFamily, EasePoint, Easing, Handle, MAX_EASE_NAME, MAX_EASE_POINTS, MAX_EASE_SAMPLES, MAX_EASE_Y, MAX_SAVED_EASES, SampledEase, SavedEase, ease_name};
pub use color_effect::{ADVANCED_ADD, ADVANCED_MUL, ColorEffect, ColorStyle, ColorTransform};
pub use hints::{HINT_TOLERANCE, HintSide, MAX_SHAPE_HINTS, ShapeHint, hint_index, hint_letter, nearest_outline, placed_on, shapes_centre};
pub use library::{FolderId, LibraryEntry, LibraryFolder, LibraryItem, LibraryTree, NameError};
pub use references::LinkedSymbol;
pub use native_nurbs::{NativeNurbsObject, NativeOwner, NativePlacement, NativeRepresentation, NativeComponent, NativeBlend, NativeSampling, MAX_CURVE_FILE_BYTES, MAX_NATIVE_OBJECTS};
pub use native_motion::{NativeAnchor, NativeChannel, NativeTarget, NativeTrack};
pub use native_routing::{NativeRouting, NativeRoute, NativeRouteMode, NativeRouteSpace, NativeRouteSnapshot, MAX_NATIVE_ROUTES};
pub use references::{FileReference, References, SceneSource, Sequence, SequenceClip, RetimeKey};
pub use motion_blur::{ExposurePoint, MotionBlur, SamplingMode, SubpixelFilter, MAX_GRID_SUBPIXEL, MAX_EXPOSURE_POINTS, MAX_MOTION_SAMPLES, MAX_SUBPIXEL, MAX_SHUTTER_FRAMES};
pub use layer_fx::{LayerFx, MAX_LAYER_FX, MAX_FX_PARAMS, COMPOSECRAFT_FX_PACKAGE, COMPOSECRAFT_CONTEXT_PARAM, validate_composecraft_context, validate_layer_fx};
pub use motion::{KeyRef, MotionTween, OnPath, PROPERTIES, Pin, PinError, Property, PropertyKey, Props, Track, filter_properties, motion_path, own_value};
pub use sound::{EnvelopePoint, FrameSound, Sound, SoundEffect, SoundFormat, SoundId, SoundSync};
pub use width::{MAX_WIDTH_FACTOR, MAX_WIDTH_POINTS, ProfilePreset, WidthPoint, WidthProfile};
pub use stroke_style::{Cap, Dash, DashKind, Join, StrokeStyle};
pub use camera::{Camera, DepthKey};
pub use data::{Binding, BoundProperty, DataColumn, DataId, DataSet, DataTable, Interp};
pub use swatch::{MAX_SWATCHES, Swatch, SwatchPaint};
pub use parenting::{MAX_RIG_DEPTH, RigError};
pub use aids::{Aids, GUIDE_REACH, Grid, Guide, GuideAxis, MAX_GUIDES};
pub use nine_slice::symbol_box;
pub use rich_text::{BaselineShift, CharStyle, MAX_TEXT_RUNS, MAX_URL, ParagraphStyle, StyleSummary, TextFill, TextRun, safe_url};
pub use armature::{Armature, Bone, BoneId, JointAngle, Limits, Pose};
pub use layer_rig::LayerRig;
pub use eval::{DisplayItem, DisplayList, Group, MAX_EVAL_ELEMENTS, MAX_SYMBOL_DEPTH, evaluate, evaluate_guided, evaluate_layer_elements, evaluate_layer_elements_in, evaluate_shown, evaluate_player, evaluate_scene, evaluate_scene_camera, evaluate_scene_fractional, evaluate_scene_camera_fractional, evaluate_timeline, evaluate_timeline_at, evaluate_timeline_layer, evaluate_puppet_children, evaluate_puppet_controllers, evaluate_placed_puppet, guide_walk, instance_start, layer_rig_pose};
pub use actions::{Action, ButtonEvent, EventHandler, FrameScript, Language, PluginScript, SourceScript};

use anicraft_geom::{Affine, FillRule, Path, Rect, Vec2};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Straight-alpha sRGB colour, components in `0..=1`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const BLACK: Rgba = Rgba::new(0.0, 0.0, 0.0, 1.0);
    pub const WHITE: Rgba = Rgba::new(1.0, 1.0, 1.0, 1.0);
    pub const TRANSPARENT: Rgba = Rgba::new(0.0, 0.0, 0.0, 0.0);

    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Rgba { r, g, b, a }
    }
    /// Default colour of a newly-created stage; invalid values fall back to white.
    /// Hex values may be written as #RRGGBB, RRGGBB or 0xRRGGBB.
    pub fn default_stage_color() -> Self {
        let Ok(raw) = std::env::var("ANICRAFT_DEFAULT_STAGE_COLOR") else { return Self::WHITE };
        let raw = raw.trim().trim_start_matches('#');
        let raw = raw.strip_prefix("0x").or_else(|| raw.strip_prefix("0X")).unwrap_or(raw);
        if raw.len() != 6 || !raw.bytes().all(|c| c.is_ascii_hexdigit()) { return Self::WHITE; }
        u32::from_str_radix(raw, 16).map_or(Self::WHITE, Self::hex)
    }

    /// From `0xRRGGBB`.
    pub fn hex(rgb: u32) -> Self {
        Rgba::new(((rgb >> 16) & 0xff) as f32 / 255.0, ((rgb >> 8) & 0xff) as f32 / 255.0, (rgb & 0xff) as f32 / 255.0, 1.0)
    }
    pub fn with_alpha(self, a: f32) -> Self {
        Rgba { a, ..self }
    }
    pub fn lerp(self, o: Rgba, t: f32) -> Rgba {
        use anicraft_geom::lerp;
        Rgba::new(lerp(self.r, o.r, t), lerp(self.g, o.g, t), lerp(self.b, o.b, t), lerp(self.a, o.a, t))
    }
    /// Clamped to `0..=1`, NaN mapped to 0.
    pub fn sanitized(self) -> Rgba {
        let c = |v: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        Rgba::new(c(self.r), c(self.g), c(self.b), c(self.a))
    }
    /// Always the opaque `#rrggbb`, alpha left out: what the SVG, HTML and Lottie writers and
    /// the layer colours put where six digits are expected (they carry opacity themselves).
    /// [`Rgba::to_hex_alpha`] is the form that reads back as the same colour.
    pub fn to_hex(self) -> String {
        let s = self.sanitized();
        let b = |v: f32| (v * 255.0).round() as u8;
        format!("#{:02x}{:02x}{:02x}", b(s.r), b(s.g), b(s.b))
    }
    /// `#rrggbb`, or `#rrggbbaa` when not opaque: [`Rgba::parse_hex`] reads it back as the
    /// same colour, to the 8 bits a channel is written in.
    pub fn to_hex_alpha(self) -> String {
        let s = self.sanitized();
        let a = (s.a * 255.0).round() as u8;
        if a == u8::MAX { s.to_hex() } else { format!("{}{a:02x}", s.to_hex()) }
    }
    /// Parses `#rrggbb`, `rrggbb` or `#rrggbbaa`.
    pub fn parse_hex(s: &str) -> Option<Rgba> {
        let s = s.trim();
        let h = s.strip_prefix('#').unwrap_or(s);
        if !h.bytes().all(|c| c.is_ascii_hexdigit()) || (h.len() != 6 && h.len() != 8) {
            return None;
        }
        let byte = |i: usize| h.get(i..i + 2).and_then(|x| u8::from_str_radix(x, 16).ok()).map(|v| v as f32 / 255.0);
        let a = if h.len() == 8 { byte(6)? } else { 1.0 };
        Some(Rgba::new(byte(0)?, byte(2)?, byte(4)?, a))
    }
}

/// A gradient colour stop.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GradientStop {
    pub offset: f32,
    pub color: Rgba,
}

/// What a gradient shows past its ends (Animate's Overflow / Flow, SVG's `spreadMethod`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Spread {
    /// The end colours carry on (Animate's Extend, SVG's `pad`).
    #[default]
    Pad,
    /// The ramp mirrors back and forth.
    Reflect,
    /// The ramp starts again.
    Repeat,
}

impl Spread {
    pub const ALL: [Spread; 3] = [Spread::Pad, Spread::Reflect, Spread::Repeat];
    pub fn is_pad(&self) -> bool {
        *self == Spread::Pad
    }
    /// The key commands and files use (`extend` is Animate's name for `pad`).
    pub fn key(self) -> &'static str {
        match self {
            Spread::Pad => "extend",
            Spread::Reflect => "reflect",
            Spread::Repeat => "repeat",
        }
    }
    pub fn from_key(s: &str) -> Option<Spread> {
        match s {
            "extend" | "pad" => Some(Spread::Pad),
            "reflect" => Some(Spread::Reflect),
            "repeat" => Some(Spread::Repeat),
            _ => None,
        }
    }
    /// Gradient position `t` (0 at the start, 1 at the end) → where on the ramp, in `0..=1`.
    /// Non-finite positions read the start.
    pub fn apply(self, t: f32) -> f32 {
        if !t.is_finite() {
            return 0.0;
        }
        match self {
            Spread::Pad => t.clamp(0.0, 1.0),
            Spread::Repeat => {
                let f = t.rem_euclid(1.0);
                // `rem_euclid` can round up to exactly 1 for tiny negative values.
                if f >= 1.0 { 0.0 } else { f }
            }
            Spread::Reflect => {
                let m = t.rem_euclid(2.0);
                (if m > 1.0 { 2.0 - m } else { m }).clamp(0.0, 1.0)
            }
        }
    }
}

/// Most stops a fill gradient may have (Animate allows 15).
pub const MAX_GRADIENT_STOPS: usize = 15;
/// How far the focal point may sit from the centre, as a share of the radius (a focal point on
/// the ring itself is undefined; Animate's focal ratio runs to ±1 too).
pub const MAX_FOCAL: f32 = 0.98;

/// How a region is painted. Gradient geometry is in the element's local space.
///
/// Gradients may carry options that older files don't have (ADR 0074): what shows past the ends
/// (`spread`), interpolation in linear light (`linear_rgb`), and for a radial gradient a focal
/// point and a `matrix` that turns its circle into any ellipse. Each is written only when set,
/// so a plain gradient is stored as before.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Paint {
    Solid(Rgba),
    Linear {
        start: Vec2,
        end: Vec2,
        stops: Vec<GradientStop>,
        #[serde(default, skip_serializing_if = "Spread::is_pad")]
        spread: Spread,
        /// Mix the stops in linear light (Animate's "Linear RGB"), not in sRGB.
        #[serde(default, skip_serializing_if = "is_false")]
        linear_rgb: bool,
    },
    /// The circle of `radius` round `center`, carried by `matrix` (an ellipse at any angle).
    Radial {
        center: Vec2,
        radius: f32,
        stops: Vec<GradientStop>,
        #[serde(default, skip_serializing_if = "Spread::is_pad")]
        spread: Spread,
        #[serde(default, skip_serializing_if = "is_false")]
        linear_rgb: bool,
        /// Where the ramp starts, along the gradient's own x axis from the centre, as a share
        /// of the radius in `-MAX_FOCAL..=MAX_FOCAL` (Animate's focal point ratio).
        #[serde(default, skip_serializing_if = "is_zero")]
        focal: f32,
        /// Gradient space → shape space (identity: the plain circle).
        #[serde(default, skip_serializing_if = "is_identity")]
        matrix: Affine,
    },
    /// A bitmap, its pixel (x, y) at local `matrix · (x, y)`; `repeat` tiles it, otherwise it
    /// shows once (an imported image is a rectangle of exactly its size, with no matrix).
    Bitmap {
        bitmap: BitmapId,
        #[serde(default)]
        repeat: bool,
        /// Image pixels → shape space (identity: one pixel per unit, at the origin).
        #[serde(default, skip_serializing_if = "is_identity")]
        matrix: Affine,
    },
}

fn is_identity(m: &Affine) -> bool {
    *m == Affine::IDENTITY
}

/// The canonical box a fill's frame maps: `-1..=1` on both axes (Animate's gradient square).
pub const FRAME_BOX: Rect = Rect { min: Vec2 { x: -1.0, y: -1.0 }, max: Vec2 { x: 1.0, y: 1.0 } };

impl Paint {
    /// A linear gradient from `start` to `end`, with no options.
    pub fn linear(start: Vec2, end: Vec2, stops: Vec<GradientStop>) -> Paint {
        Paint::Linear { start, end, stops, spread: Spread::Pad, linear_rgb: false }
    }
    /// A radial gradient: the circle of `radius` round `center`, with no options.
    pub fn radial(center: Vec2, radius: f32, stops: Vec<GradientStop>) -> Paint {
        Paint::Radial { center, radius, stops, spread: Spread::Pad, linear_rgb: false, focal: 0.0, matrix: Affine::IDENTITY }
    }

    /// A representative colour (first stop for gradients) for swatches and the properties panel.
    pub fn primary_color(&self) -> Rgba {
        match self {
            Paint::Solid(c) => *c,
            Paint::Linear { stops, .. } | Paint::Radial { stops, .. } => stops.first().map_or(Rgba::BLACK, |s| s.color),
            Paint::Bitmap { .. } => Rgba::hex(0x808080),
        }
    }

    /// A gradient's colour stops.
    pub fn stops(&self) -> Option<&[GradientStop]> {
        match self {
            Paint::Linear { stops, .. } | Paint::Radial { stops, .. } => Some(stops),
            _ => None,
        }
    }
    pub fn stops_mut(&mut self) -> Option<&mut Vec<GradientStop>> {
        match self {
            Paint::Linear { stops, .. } | Paint::Radial { stops, .. } => Some(stops),
            _ => None,
        }
    }
    pub fn is_gradient(&self) -> bool {
        matches!(self, Paint::Linear { .. } | Paint::Radial { .. })
    }

    /// The paint carried by `m` (its geometry moved from one space to another), so a shape in
    /// the new space shows it where it was: gradient ends are mapped, a radial gradient's and a
    /// bitmap's matrix is composed (exact under any transform).
    pub fn transformed(&self, m: &Affine) -> Paint {
        match self {
            Paint::Solid(_) => self.clone(),
            Paint::Linear { start, end, stops, spread, linear_rgb } => Paint::Linear { start: m.apply(*start), end: m.apply(*end), stops: stops.clone(), spread: *spread, linear_rgb: *linear_rgb },
            Paint::Radial { .. } => match self.frame(None) {
                Some(f) => self.with_frame(&m.mul(&f), None),
                None => self.clone(),
            },
            Paint::Bitmap { bitmap, repeat, matrix } => Paint::Bitmap { bitmap: *bitmap, repeat: *repeat, matrix: m.mul(matrix) },
        }
    }

    /// The fill's frame: the map from [`FRAME_BOX`] to the paint's space, which the Gradient
    /// Transform tool edits (ADR 0074).
    ///
    /// * Linear: x from −1 at the start to 1 at the end, y square to it at the same scale.
    /// * Radial: the unit circle onto the gradient's ring (x is its own axis, where the focal
    ///   point sits).
    /// * Bitmap: the box onto one copy of the image (`image` is its size in pixels).
    ///
    /// `None` for solid colours and a bitmap of unknown size.
    pub fn frame(&self, image: Option<(f32, f32)>) -> Option<Affine> {
        match self {
            Paint::Solid(_) => None,
            Paint::Linear { start, end, .. } => {
                let mid = start.lerp(*end, 0.5);
                let h = (*end - *start) * 0.5;
                Some(Affine { m: [h.x, h.y, -h.y, h.x, mid.x, mid.y] })
            }
            Paint::Radial { center, radius, matrix, .. } => Some(matrix.mul(&Affine::translate(center.x, center.y)).mul(&Affine::scale(*radius, *radius))),
            Paint::Bitmap { matrix, .. } => {
                let (w, h) = image?;
                Some(matrix.mul(&Affine::translate(w * 0.5, h * 0.5)).mul(&Affine::scale(w * 0.5, h * 0.5)))
            }
        }
    }

    /// This paint with its frame set to `f` (see [`Paint::frame`]); the stops and options stay.
    /// A linear gradient keeps only the frame's x axis. A radial gradient is stored as a
    /// circle when `f` is one, else with a matrix about its centre. Solid colours (and bitmaps
    /// without a size) are returned unchanged.
    pub fn with_frame(&self, f: &Affine, image: Option<(f32, f32)>) -> Paint {
        let finite = f.m.iter().all(|v| v.is_finite());
        if !finite {
            return self.clone();
        }
        match self {
            Paint::Solid(_) => self.clone(),
            Paint::Linear { stops, spread, linear_rgb, .. } => Paint::Linear { start: f.apply(Vec2::new(-1.0, 0.0)), end: f.apply(Vec2::new(1.0, 0.0)), stops: stops.clone(), spread: *spread, linear_rgb: *linear_rgb },
            Paint::Radial { stops, spread, linear_rgb, focal, .. } => {
                let center = f.apply(Vec2::ZERO);
                let [a, b, c, d, ..] = f.m;
                let radius = Vec2::new(a, b).length();
                let (matrix, radius) = if radius > 1e-9 {
                    // The linear part with the x axis's length taken out, about the centre.
                    let l = Affine { m: [a / radius, b / radius, c / radius, d / radius, 0.0, 0.0] };
                    let plain = (l.m[0] - 1.0).abs() < 1e-6 && l.m[1].abs() < 1e-6 && l.m[2].abs() < 1e-6 && (l.m[3] - 1.0).abs() < 1e-6;
                    if plain { (Affine::IDENTITY, radius) } else { (Affine::translate(center.x, center.y).mul(&l).mul(&Affine::translate(-center.x, -center.y)), radius) }
                } else {
                    (Affine::IDENTITY, 0.0)
                };
                Paint::Radial { center, radius, stops: stops.clone(), spread: *spread, linear_rgb: *linear_rgb, focal: *focal, matrix }
            }
            Paint::Bitmap { bitmap, repeat, .. } => match image {
                Some((w, h)) if w > 0.0 && h > 0.0 => Paint::Bitmap { bitmap: *bitmap, repeat: *repeat, matrix: f.mul(&Affine::scale(2.0 / w, 2.0 / h)).mul(&Affine::translate(-w * 0.5, -h * 0.5)) },
                _ => self.clone(),
            },
        }
    }

    /// This gradient or bitmap placed on `bounds` (shape space), as Animate pours an unlocked
    /// fill: a linear gradient across the width, left to right; a radial one centred, its
    /// ring touching the longer side; a bitmap tiled from the top-left at its own size.
    /// The stops and options stay.
    pub fn fitted(&self, bounds: &Rect) -> Paint {
        if bounds.is_empty() || !(bounds.min.is_finite() && bounds.max.is_finite()) {
            return self.clone();
        }
        let c = bounds.center();
        match self {
            Paint::Solid(_) => self.clone(),
            Paint::Linear { .. } => {
                let hw = (bounds.width() * 0.5).max(0.5);
                self.with_frame(&Affine { m: [hw, 0.0, 0.0, hw, c.x, c.y] }, None)
            }
            Paint::Radial { .. } => {
                let r = (bounds.width().max(bounds.height()) * 0.5).max(0.5);
                self.with_frame(&Affine { m: [r, 0.0, 0.0, r, c.x, c.y] }, None)
            }
            Paint::Bitmap { bitmap, .. } => Paint::Bitmap { bitmap: *bitmap, repeat: true, matrix: Affine::translate(bounds.min.x, bounds.min.y) },
        }
    }

    pub fn lerp(&self, o: &Paint, t: f32) -> Paint {
        let lerp_stops = |a: &[GradientStop], b: &[GradientStop]| -> Option<Vec<GradientStop>> {
            (a.len() == b.len()).then(|| {
                a.iter().zip(b).map(|(x, y)| GradientStop { offset: anicraft_geom::lerp(x.offset, y.offset, t), color: x.color.lerp(y.color, t) }).collect()
            })
        };
        match (self, o) {
            (Paint::Solid(a), Paint::Solid(b)) => Paint::Solid(a.lerp(*b, t)),
            (Paint::Linear { start: s0, end: e0, stops: a, spread, linear_rgb }, Paint::Linear { start: s1, end: e1, stops: b, .. }) => match lerp_stops(a, b) {
                Some(stops) => Paint::Linear { start: s0.lerp(*s1, t), end: e0.lerp(*e1, t), stops, spread: *spread, linear_rgb: *linear_rgb },
                None => self.clone(),
            },
            (Paint::Radial { stops: a, .. }, Paint::Radial { stops: b, focal: f1, .. }) => match (lerp_stops(a, b), self.frame(None), o.frame(None)) {
                (Some(stops), Some(fa), Some(fb)) => {
                    let mut m = [0.0; 6];
                    for (k, v) in m.iter_mut().enumerate() {
                        *v = anicraft_geom::lerp(fa.m[k], fb.m[k], t);
                    }
                    let mut p = self.with_frame(&Affine { m }, None);
                    if let Paint::Radial { stops: s, focal, .. } = &mut p {
                        *s = stops;
                        *focal = anicraft_geom::lerp(*focal, *f1, t);
                    }
                    p
                }
                _ => self.clone(),
            },
            _ => self.clone(),
        }
    }
}

/// A line: colour, width, an optional width profile (ADR 0018) and its style: caps, joins,
/// miter limit, dashes (ADR 0046).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "StrokeFile")]
pub struct Stroke {
    pub color: Rgba,
    /// Nominal width; a profile varies it along the stroke.
    pub width: f32,
    /// How the width varies along each subpath (`None`: the same everywhere). Never uniform.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<WidthProfile>,
    /// Caps, joins and dashes. The default (round, solid) is written as nothing, so strokes
    /// without a style are stored as before.
    #[serde(default, skip_serializing_if = "StrokeStyle::is_default")]
    pub style: StrokeStyle,
}

/// What a file may hold for a stroke (a uniform profile is dropped on load, the style is
/// sanitized).
#[derive(Deserialize)]
struct StrokeFile {
    color: Rgba,
    width: f32,
    #[serde(default)]
    profile: Option<WidthProfile>,
    #[serde(default)]
    style: StrokeStyle,
}

impl From<StrokeFile> for Stroke {
    fn from(f: StrokeFile) -> Stroke {
        Stroke { color: f.color, width: f.width, profile: f.profile.filter(|p| !p.is_uniform()), style: f.style.sanitized() }
    }
}

impl Stroke {
    /// A solid stroke of one width with round caps and joins.
    pub fn new(color: Rgba, width: f32) -> Stroke {
        Stroke { color, width, profile: None, style: StrokeStyle::default() }
    }
    pub fn with_profile(self, profile: Option<WidthProfile>) -> Stroke {
        Stroke { profile: profile.filter(|p| !p.is_uniform()), ..self }
    }
    /// The same stroke with caps, joins and dashes from `style` (sanitized).
    pub fn with_style(self, style: StrokeStyle) -> Stroke {
        Stroke { style: style.sanitized(), ..self }
    }
    /// The farthest the stroke reaches from its path (local units): half its nominal width
    /// times the profile's widest factor, times what miter corners and square caps add.
    pub fn reach(&self) -> f32 {
        let w = if self.width.is_finite() { self.width.max(0.0) } else { 0.0 };
        w * 0.5 * self.profile.as_ref().map_or(1.0, WidthProfile::max_factor) * self.style.reach_factor()
    }
    /// The stroke of a shape scaled by `k` (mean scale): the width and the dashes scale.
    pub fn scaled(&self, k: f32) -> Stroke {
        Stroke { width: self.width * k, style: self.style.scaled(k), ..self.clone() }
    }
    /// The stroke `t` of the way to `o` (shape tweens): colour, width, profile and style blend.
    pub fn lerp(&self, o: &Stroke, t: f32) -> Stroke {
        Stroke {
            color: self.color.lerp(o.color, t),
            width: anicraft_geom::lerp(self.width, o.width, t),
            profile: WidthProfile::lerp(self.profile.as_ref(), o.profile.as_ref(), t),
            style: self.style.lerp(&o.style, t),
        }
    }
}

/// `Arc` equality that short-circuits on shared pointers. Unchanged subtrees of two document
/// versions share their `Arc`s, so comparing versions costs O(changed), not O(document).
pub fn arc_eq<T: PartialEq>(a: &Arc<T>, b: &Arc<T>) -> bool {
    Arc::ptr_eq(a, b) || **a == **b
}

/// [`arc_eq`] over slices.
pub fn arcs_eq<T: PartialEq>(a: &[Arc<T>], b: &[Arc<T>]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| arc_eq(x, y))
}

/// Vector shape content.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Shape {
    #[serde(with = "path_table")]
    pub path: Arc<Path>,
    #[serde(default)]
    pub fill: Option<Paint>,
    #[serde(default)]
    pub stroke: Option<Stroke>,
    #[serde(default)]
    pub fill_rule: FillRule,
    /// Part of its layer's merged drawing (ADR 0031): cut and joined by what is drawn over it.
    /// Otherwise a drawing object, which keeps to itself.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub merge: bool,
    /// Asset Warp (ADR 0079): the mesh and pins that bend the outline (and a bitmap fill). The
    /// path is the bent outline; the warp keeps the outline as drawn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warp: Option<Arc<warp::Warp>>,
}

impl PartialEq for Shape {
    fn eq(&self, o: &Shape) -> bool {
        // Every field is named here, so a new one cannot be left out: a field this missed
        // would make an edit to it alone look like no change (no undo step, no redraw).
        let Shape { path, fill, stroke, fill_rule, merge, warp } = self;
        arc_eq(path, &o.path)
            && *fill == o.fill
            && *stroke == o.stroke
            && *fill_rule == o.fill_rule
            && *merge == o.merge
            && match (warp, &o.warp) {
                (Some(a), Some(b)) => arc_eq(a, b),
                (None, None) => true,
                _ => false,
            }
    }
}

impl Shape {
    pub fn filled(path: Path, fill: Paint) -> Shape {
        Shape { path: Arc::new(path), fill: Some(fill), stroke: None, fill_rule: FillRule::NonZero, merge: false, warp: None }
    }
    pub fn with_stroke(mut self, color: Rgba, width: f32) -> Shape {
        self.stroke = Some(Stroke::new(color, width));
        self
    }
}

/// How a graphic symbol instance picks its internal frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LoopMode {
    #[default]
    Loop,
    PlayOnce,
    SingleFrame,
}

impl LoopMode {
    /// Local frame for `offset` frames into the instance's span.
    pub fn local_frame(&self, offset: u32, first: u32, len: u32) -> u32 {
        let len = len.max(1);
        match self {
            LoopMode::Loop => first.saturating_add(offset) % len,
            LoopMode::PlayOnce => first.saturating_add(offset).min(len - 1),
            LoopMode::SingleFrame => first.min(len - 1),
        }
    }
}

fn movie_speed_one() -> f32 { 1.0 }
fn movie_speed_is_one(value: &f32) -> bool { *value == 1.0 }

/// A source-time interval played when a trimmed MovieClip reaches outside its own frames.
/// Values are in source frames, with an exclusive `out_time` (None means the last frame + 1).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClipTimeRange {
    #[serde(default)]
    pub in_time: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub out_time: Option<f32>,
    #[serde(default = "movie_speed_one", skip_serializing_if = "movie_speed_is_one")]
    pub playing_speed: f32,
}

impl Default for ClipTimeRange {
    fn default() -> Self {
        Self { in_time: 0.0, out_time: None, playing_speed: 1.0 }
    }
}

impl ClipTimeRange {
    pub fn valid(&self) -> bool {
        self.in_time.is_finite() && self.in_time.abs() <= 1_000_000.0
            && self.out_time.is_none_or(|t| t.is_finite() && t.abs() <= 1_000_000.0 && t > self.in_time)
            && self.playing_speed.is_finite() && self.playing_speed.abs() <= 64.0
    }

    pub fn sample(&self, offset: f32, length: u32) -> Option<f32> {
        let source_end = length.max(1) as f32;
        let start = self.in_time.clamp(0.0, source_end - 1.0);
        let end = self.out_time.unwrap_or(source_end).clamp(start + 0.001, source_end);
        let speed = if self.playing_speed.is_finite() { self.playing_speed.clamp(-64.0, 64.0) } else { 1.0 };
        let time = start + (offset * speed).rem_euclid(end - start);
        time.is_finite().then_some(time.clamp(0.0, source_end - 0.0001))
    }
}

/// Independent playback controls for one MovieClip instance on the Stage.
/// The main window may extend before source frame 0 or beyond its duration. In those
/// portions, `before_first` and `after_last` can repeat another source interval; when
/// absent, the artwork is transparent. Legacy instances use [0, source duration) in a loop.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MovieClipTiming {
    /// Signed, unwrapped degrees of this symbol key, including Pin trim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation_degrees: Option<f32>,
    #[serde(default)]
    pub in_time: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub out_time: Option<f32>,
    #[serde(default = "movie_speed_one", skip_serializing_if = "movie_speed_is_one")]
    pub playing_speed: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_first: Option<ClipTimeRange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_last: Option<ClipTimeRange>,
    /// Puppet mode: do not advance this instance's timeline; show this authored phase
    /// (0-based), independently of other instances of the same MovieClip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub puppet_phase: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub puppet_values: Vec<puppet::Override>,
}

impl Default for MovieClipTiming {
    fn default() -> Self {
        Self { rotation_degrees: None, in_time: 0.0, out_time: None, playing_speed: 1.0, before_first: None, after_last: None, puppet_phase: None, puppet_values: Vec::new() }
    }
}

impl MovieClipTiming {
    pub fn is_default(&self) -> bool { *self == Self::default() }

    pub fn valid(&self) -> bool {
        self.rotation_degrees.is_none_or(f32::is_finite) && self.in_time.is_finite() && self.in_time.abs() <= 1_000_000.0
            && self.out_time.is_none_or(|t| t.is_finite() && t.abs() <= 1_000_000.0 && t > self.in_time)
            && self.playing_speed.is_finite() && self.playing_speed.abs() <= 64.0
            && self.before_first.as_ref().is_none_or(ClipTimeRange::valid)
            && self.after_last.as_ref().is_none_or(ClipTimeRange::valid)
            && self.puppet_phase.is_none_or(|phase| phase <= 1_000_000)
            && self.puppet_values.len() <= puppet::MAX_VALUES
            && self.puppet_values.iter().all(|v| !v.phase.trim().is_empty() && v.control.field.accepts(v.value))
    }

    /// `elapsed` is the host timeline's time relative to the instance's first frame.
    /// Returned source time may be fractional; `None` means invisible in that portion.
    pub fn sample(&self, elapsed: f32, length: u32) -> Option<f32> {
        let source_end = length.max(1) as f32;
        if !elapsed.is_finite() || !self.valid() { return None; }
        if let Some(phase) = self.puppet_phase { return Some(phase.min(length.saturating_sub(1)) as f32); }
        let start = self.in_time;
        let end = self.out_time.unwrap_or(source_end).max(start + 0.001);
        let raw = start + (elapsed * self.playing_speed).rem_euclid(end - start);
        if raw < 0.0 {
            self.before_first.as_ref().and_then(|edge| edge.sample(raw, length))
        } else if raw >= source_end {
            self.after_last.as_ref().and_then(|edge| edge.sample(raw - source_end, length))
        } else {
            Some(raw)
        }
    }
}

#[cfg(test)]
mod movieclip_time_tests {
    use super::{ClipTimeRange, MovieClipTiming};

    #[test]
    fn trimmed_instances_have_independent_speed() {
        let clip = MovieClipTiming { in_time: 2.0, out_time: Some(6.0), playing_speed: 2.0, ..Default::default() };
        assert_eq!(clip.sample(0.0, 12), Some(2.0));
        assert_eq!(clip.sample(1.0, 12), Some(4.0));
        assert_eq!(clip.sample(2.0, 12), Some(2.0));
        assert_eq!(MovieClipTiming::default().sample(13.0, 12), Some(1.0));
    }

    #[test]
    fn puppet_phase_does_not_advance_and_is_instance_specific() {
        let puppet = MovieClipTiming { puppet_phase: Some(3), ..Default::default() };
        assert_eq!(puppet.sample(0.0, 7), Some(3.0));
        assert_eq!(puppet.sample(129.5, 7), Some(3.0));
        assert_eq!(puppet.sample(-30.0, 7), Some(3.0));
        assert_eq!(puppet.sample(11.0, 2), Some(1.0));
        assert_eq!(MovieClipTiming::default().puppet_phase, None);
        let restored: MovieClipTiming = serde_json::from_str(&serde_json::to_string(&puppet).unwrap()).unwrap();
        assert_eq!(restored, puppet);
    }

    #[test]
    fn outer_source_regions_use_individual_ranges() {
        let mut clip = MovieClipTiming { in_time: -2.0, out_time: Some(13.0), ..Default::default() };
        assert_eq!(clip.sample(0.0, 10), None);
        assert_eq!(clip.sample(14.0, 10), None);
        clip.before_first = Some(ClipTimeRange { in_time: 1.0, out_time: Some(4.0), playing_speed: 1.0 });
        clip.after_last = Some(ClipTimeRange { in_time: 6.0, out_time: Some(9.0), playing_speed: 1.0 });
        assert_eq!(clip.sample(0.0, 10), Some(2.0));
        assert_eq!(clip.sample(14.0, 10), Some(8.0));
    }
}

/// Unique id of a symbol in the library.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SymbolId(pub u64);

/// Unique id of an element instance within a document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ElementId(pub u64);

/// Unique id of a layer within a document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct LayerId(pub u64);

/// What an element draws.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ElementKind {
    Shape(Shape),
    Symbol {
        symbol: SymbolId,
        #[serde(default)]
        loop_mode: LoopMode,
        #[serde(default)]
        first_frame: u32,
        /// Source-time trimming and playback rate for this instance (MovieClip only).
        #[serde(default, skip_serializing_if = "MovieClipTiming::is_default")]
        playback: MovieClipTiming,
        /// How the instance blends with what is below it (movie clips and buttons).
        #[serde(default, skip_serializing_if = "BlendMode::is_normal")]
        blend: BlendMode,
        /// Filters, applied in order (movie clips and buttons); each may be switched off
        /// (ADR 0091).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        filters: Vec<FilterEntry>,
        /// What the instance does on pointer events in the player (buttons and movie clips;
        /// ADR 0024), one handler per event.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        events: Vec<EventHandler>,
        /// The transformation point (ADR 0111), in the instance's own space: what Free
        /// Transform, the Properties fields and tweens turn, scale and skew it about. `None`
        /// until the artist moves it: tools then use the centre of its box, and tweens its
        /// registration point (as files from before it did). Read through [`Element::pivot`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pivot: Option<Vec2>,
    },
    /// A block of text (ADR 0012).
    Text(Arc<TextBlock>),
    /// The camera, on a camera layer (ADR 0027): the element's transform is the camera on the
    /// stage and its tint colours the view. It draws nothing itself.
    Camera,
    /// A group (Modify › Group, ADR 0073): elements kept together without a Library symbol. Its
    /// members are a one-layer, one-frame timeline, so double-clicking it edits them in place
    /// with every tool, and raw shapes inside merge only with each other. The group's transform
    /// and colour effect apply to its members; it is always drawn at its members' frame 0.
    Group {
        #[serde(default)]
        members: Timeline,
    },
}

impl ElementKind {
    /// The filter list of what takes filters: a symbol instance (movie clips and buttons draw
    /// them) or a block of text (ADR 0099). `None` for everything else.
    pub fn filters(&self) -> Option<&[FilterEntry]> {
        match self {
            ElementKind::Symbol { filters, .. } => Some(filters),
            ElementKind::Text(t) => Some(&t.filters),
            _ => None,
        }
    }

    /// The same list, to change (a text block shared with another element is copied first).
    pub fn filters_mut(&mut self) -> Option<&mut Vec<FilterEntry>> {
        match self {
            ElementKind::Symbol { filters, .. } => Some(filters),
            ElementKind::Text(t) => Some(&mut Arc::make_mut(t).filters),
            _ => None,
        }
    }

    /// A group of `elements` (ADR 0073), on one layer with id `layer`.
    pub fn group(layer: LayerId, elements: Vec<Arc<Element>>) -> ElementKind {
        let mut l = Layer::new(layer, "Layer 1");
        if let Some(k) = l.keyframe_mut(0) {
            k.elements = elements;
        }
        ElementKind::Group { members: Timeline { layers: vec![Arc::new(l)] } }
    }

    /// A group's members as they are drawn: every layer's elements at frame 0, bottom layer
    /// first (back to front). Empty for anything else.
    pub fn group_members(&self) -> Vec<Arc<Element>> {
        match self {
            ElementKind::Group { members } => members.layers.iter().rev().filter_map(|l| l.keyframe_at(0)).flat_map(|k| k.elements.iter().cloned()).collect(),
            _ => Vec::new(),
        }
    }
}

/// Groups nested deeper than this are not drawn, walked or kept (guards hostile files).
pub const MAX_GROUP_DEPTH: usize = 32;

/// `elements` with every group replaced by its members, however deep (ADR 0073), in drawing
/// order, each placed and coloured as the group shows it (the group's transform and colour
/// effect composed into it); borrowed when there is no group. For walkers that look for what is
/// placed (symbol instances, sounds, the player's instances): members keep their own ids.
pub fn expand_groups(elements: &[Arc<Element>]) -> std::borrow::Cow<'_, [Arc<Element>]> {
    if !elements.iter().any(|e| matches!(e.kind, ElementKind::Group { .. })) {
        return std::borrow::Cow::Borrowed(elements);
    }
    fn walk(els: &[Arc<Element>], at: Option<(&Affine, &ColorEffect)>, depth: usize, out: &mut Vec<Arc<Element>>) {
        for e in els {
            let placed = |e: &Arc<Element>| match at {
                None => e.clone(),
                Some((xf, fx)) => {
                    let mut c = (**e).clone();
                    c.transform = xf.mul(&e.transform);
                    c.color = fx.nested(&e.color);
                    Arc::new(c)
                }
            };
            match &e.kind {
                ElementKind::Group { .. } if depth < MAX_GROUP_DEPTH => {
                    let g = placed(e);
                    walk(&e.kind.group_members(), Some((&g.transform, &g.color)), depth + 1, out);
                }
                ElementKind::Group { .. } => {}
                _ => out.push(placed(e)),
            }
        }
    }
    let mut out = Vec::new();
    walk(elements, None, 0, &mut out);
    std::borrow::Cow::Owned(out)
}

/// How an instance's pixels combine with what is below it, as Animate's Blending menu. Every
/// mode except Normal composites the instance on its own first (as Layer does), then blends
/// the result.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BlendMode {
    #[default]
    Normal,
    Layer,
    Darken,
    Multiply,
    Lighten,
    Screen,
    Overlay,
    #[serde(rename = "hardlight")]
    HardLight,
    Add,
    Subtract,
    Difference,
    Invert,
    /// Shows what is below only where the instance is opaque.
    Alpha,
    /// Clears what is below where the instance is opaque.
    Erase,
}

impl BlendMode {
    pub const ALL: [BlendMode; 14] = [
        BlendMode::Normal,
        BlendMode::Layer,
        BlendMode::Darken,
        BlendMode::Multiply,
        BlendMode::Lighten,
        BlendMode::Screen,
        BlendMode::Overlay,
        BlendMode::HardLight,
        BlendMode::Add,
        BlendMode::Subtract,
        BlendMode::Difference,
        BlendMode::Invert,
        BlendMode::Alpha,
        BlendMode::Erase,
    ];

    pub fn is_normal(&self) -> bool {
        *self == BlendMode::Normal
    }

    /// The name used in files, commands and Animate documents (`hardlight`, `multiply`…).
    pub fn key(self) -> &'static str {
        match self {
            BlendMode::Normal => "normal",
            BlendMode::Layer => "layer",
            BlendMode::Darken => "darken",
            BlendMode::Multiply => "multiply",
            BlendMode::Lighten => "lighten",
            BlendMode::Screen => "screen",
            BlendMode::Overlay => "overlay",
            BlendMode::HardLight => "hardlight",
            BlendMode::Add => "add",
            BlendMode::Subtract => "subtract",
            BlendMode::Difference => "difference",
            BlendMode::Invert => "invert",
            BlendMode::Alpha => "alpha",
            BlendMode::Erase => "erase",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            BlendMode::HardLight => "Hard Light",
            m => {
                const L: [&str; 14] = ["Normal", "Layer", "Darken", "Multiply", "Lighten", "Screen", "Overlay", "Hard Light", "Add", "Subtract", "Difference", "Invert", "Alpha", "Erase"];
                L.get(BlendMode::ALL.iter().position(|x| *x == m).unwrap_or(0)).copied().unwrap_or("Normal")
            }
        }
    }

    pub fn from_key(s: &str) -> Option<BlendMode> {
        let s = s.trim().to_ascii_lowercase().replace([' ', '_', '-'], "");
        BlendMode::ALL.into_iter().find(|m| m.key() == s)
    }
}

/// Horizontal alignment of a text block's lines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

/// A block of text: its source and style, and the outlines the engine laid out from them
/// (ADR 0012). Rendering uses only the outlines, so the block looks the same on computers
/// without its font.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextBlock {
    pub text: String,
    /// Font family the outlines were laid out with.
    pub font: String,
    /// Font size in pixels.
    pub size: f32,
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub italic: bool,
    pub color: Rgba,
    #[serde(default)]
    pub align: TextAlign,
    /// Extra space between characters and between lines, in pixels.
    #[serde(default)]
    pub letter_spacing: f32,
    #[serde(default)]
    pub line_spacing: f32,
    /// Lines wrap to this width; `None` keeps each paragraph on one line.
    #[serde(default)]
    pub width: Option<f32>,
    /// Glyph outlines, local coordinates, the box's top-left corner at the origin.
    #[serde(with = "path_table")]
    pub outline: Arc<Path>,
    /// The layout box.
    pub box_width: f32,
    pub box_height: f32,
    /// A dynamic or input text field (ADR 0066); `None`: static text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<TextField>,
    /// Text on a path (ADR 0070): its baseline follows this path instead of running in lines;
    /// `outline` holds the glyphs set along it. Static text only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_path: Option<TextPath>,
    /// Filters, applied in order to the text as it is drawn (its box and border included), as
    /// on a movie clip (ADR 0099); each may be switched off.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filters: Vec<FilterEntry>,
    /// The first run's baseline shift, underline and link (ADR 0085).
    #[serde(default, skip_serializing_if = "rich_text_is_normal")]
    pub shift: BaselineShift,
    #[serde(default, skip_serializing_if = "is_false")]
    pub underline: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub url: String,
    /// The first paragraph's indent and margins (ADR 0085).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub indent: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub left_margin: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub right_margin: f32,
    /// Styled runs covering the text, when its characters differ in style (ADR 0085; empty:
    /// all in the style above). Set with [`TextBlock::set_styles`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<TextRun>,
    /// One style per paragraph, when they differ (empty: all as above).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paragraphs: Vec<ParagraphStyle>,
    /// The outline cut into pieces by colour and link, in order (empty: all in `color`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fills: Vec<TextFill>,
    #[serde(skip)]
    pub fill_cache: rich_text::FillCache,
}

fn rich_text_is_normal(s: &BaselineShift) -> bool {
    *s == BaselineShift::Normal
}

impl Default for TextBlock {
    fn default() -> Self {
        TextBlock {
            text: String::new(),
            font: String::new(),
            size: 32.0,
            bold: false,
            italic: false,
            color: Rgba::BLACK,
            align: TextAlign::Left,
            letter_spacing: 0.0,
            line_spacing: 0.0,
            width: None,
            outline: Arc::new(Path::new()),
            box_width: 0.0,
            box_height: 0.0,
            field: None,
            on_path: None,
            filters: Vec::new(),
            shift: BaselineShift::Normal,
            underline: false,
            url: String::new(),
            indent: 0.0,
            left_margin: 0.0,
            right_margin: 0.0,
            runs: Vec::new(),
            paragraphs: Vec::new(),
            fills: Vec::new(),
            fill_cache: rich_text::FillCache::default(),
        }
    }
}

/// The path a text block follows (ADR 0070), and where along it the text sits.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextPath {
    /// The baseline's path, in the block's own space (its first subpath counts).
    pub path: Path,
    /// Where the text is anchored along the path (pixels from its start): the block's
    /// alignment says how (left: starts there, centre: centred on it, right: ends there).
    #[serde(default)]
    pub offset: f32,
    /// The text runs along the path backwards, on its other side.
    #[serde(default, skip_serializing_if = "is_false")]
    pub flip: bool,
}

/// Longest stretch along a path a text's offset may be (pixels either way).
pub const MAX_PATH_OFFSET: f32 = 1_000_000.0;

impl TextBlock {
    /// What kind of text it is: static, dynamic or input.
    pub fn kind(&self) -> TextKind {
        self.field.as_ref().map_or(TextKind::Static, |f| f.kind)
    }
}

/// Animate's three text types (ADR 0066).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextKind {
    /// Drawn as laid out; scripts can't reach it.
    #[default]
    Static,
    /// Scripts set and read its text (`field.text`) while the movie plays.
    Dynamic,
    /// The viewer types into it while the movie plays; scripts read what was typed.
    Input,
}

impl TextKind {
    pub const ALL: [TextKind; 3] = [TextKind::Static, TextKind::Dynamic, TextKind::Input];
    pub fn key(self) -> &'static str {
        match self {
            TextKind::Static => "static",
            TextKind::Dynamic => "dynamic",
            TextKind::Input => "input",
        }
    }
    pub fn from_key(s: &str) -> Option<TextKind> {
        TextKind::ALL.into_iter().find(|k| k.key() == s.trim().to_ascii_lowercase())
    }
}

/// A field's line type, as Animate's Properties name them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineType {
    /// One line: Enter types nothing, the text scrolls sideways to keep the caret in view.
    #[default]
    Single,
    /// Lines wrap at the field's width.
    Multiline,
    /// Lines break only where the text does.
    MultilineNoWrap,
    /// One line, drawn as `*` (input fields).
    Password,
}

impl LineType {
    pub const ALL: [LineType; 4] = [LineType::Single, LineType::Multiline, LineType::MultilineNoWrap, LineType::Password];
    pub fn key(self) -> &'static str {
        match self {
            LineType::Single => "single",
            LineType::Multiline => "multiline",
            LineType::MultilineNoWrap => "multiline_no_wrap",
            LineType::Password => "password",
        }
    }
    pub fn from_key(s: &str) -> Option<LineType> {
        let s = s.trim().to_ascii_lowercase().replace([' ', '-'], "_");
        LineType::ALL.into_iter().find(|k| k.key() == s)
    }
    /// More than one line (Enter starts a new one).
    pub fn multiline(self) -> bool {
        matches!(self, LineType::Multiline | LineType::MultilineNoWrap)
    }
}

/// The inset of text in a field's box, on every side, in pixels (as Animate's fields have).
pub const FIELD_GUTTER: f32 = 2.0;
/// Longest text a field holds (characters).
pub const MAX_FIELD_CHARS: usize = 16_384;
/// Longest instance or variable name (characters).
pub const MAX_FIELD_NAME: usize = 256;

/// A dynamic or input text field (ADR 0066): how it is drawn and how the viewer may use it. The
/// element's name is its instance name; the block's text is what it shows before a script or the
/// viewer changes it. Its box is the block's `box_width` × `box_height` (fixed, not the text's
/// size), and its outline is the shown text laid out [`FIELD_GUTTER`] inside the box, so
/// everything that draws or measures text works on fields unchanged.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextField {
    pub kind: TextKind,
    #[serde(default)]
    pub lines: LineType,
    /// The viewer can select its text (dynamic fields; input fields always can).
    #[serde(default = "yes")]
    pub selectable: bool,
    /// A line around the box, and a fill behind the text.
    #[serde(default)]
    pub border: bool,
    #[serde(default = "black")]
    pub border_color: Rgba,
    #[serde(default)]
    pub background: bool,
    #[serde(default = "white")]
    pub background_color: Rgba,
    /// Most characters the viewer may type (0: no limit).
    #[serde(default)]
    pub max_chars: u32,
    /// The ActionScript 1/2 variable the field shows (kept from Animate documents, not run).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub variable: String,
    /// What the field does when the viewer changes its text (input fields; ADR 0107): actions
    /// run in the timeline the field is on, as an instance's event handlers are.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on_change: Vec<actions::Action>,
    /// The characters whose glyph outlines the HTML export carries for this field's font
    /// (ADR 0107), so text a script sets is drawn in the author's font where the font's licence
    /// allows; empty: the viewer's browser fonts. Each character once, at most
    /// [`MAX_EMBED_CHARS`].
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub embed: String,
}

/// Most characters a field embeds.
pub const MAX_EMBED_CHARS: usize = 1024;

/// A list of characters to embed as a field keeps it: each once, in order, no control
/// characters, at most [`MAX_EMBED_CHARS`].
pub fn embed_chars(chars: &str) -> String {
    let mut seen = std::collections::BTreeSet::new();
    chars.chars().take(MAX_EMBED_CHARS * 64).filter(|c| !c.is_control() && seen.insert(*c)).take(MAX_EMBED_CHARS).collect()
}

fn black() -> Rgba {
    Rgba::BLACK
}
fn white() -> Rgba {
    Rgba::WHITE
}

impl TextField {
    /// A single-line field of `kind`.
    pub fn new(kind: TextKind) -> TextField {
        TextField { kind, lines: LineType::Single, selectable: true, border: false, border_color: Rgba::BLACK, background: false, background_color: Rgba::WHITE, max_chars: 0, variable: String::new(), on_change: Vec::new(), embed: String::new() }
    }

    /// The width text wraps at in a box `box_width` wide, if its lines wrap.
    pub fn wrap_width(&self, box_width: f32) -> Option<f32> {
        (self.lines == LineType::Multiline).then(|| (box_width - 2.0 * FIELD_GUTTER).max(1.0))
    }

    /// What a field shows for `text`: `*` for each character of a password.
    pub fn shown(&self, text: &str) -> String {
        if self.lines == LineType::Password && self.kind == TextKind::Input { text.chars().map(|_| '*').collect() } else { text.to_string() }
    }

    /// The viewer can focus it: an input field, or a selectable dynamic one.
    pub fn focusable(&self) -> bool {
        self.kind == TextKind::Input || (self.kind == TextKind::Dynamic && self.selectable)
    }

    /// Values in range: names cut to length, at most [`MAX_FIELD_CHARS`] typed.
    pub fn sanitized(&self) -> TextField {
        let mut on_change = self.on_change.clone();
        actions::sanitize_actions(&mut on_change);
        TextField { max_chars: self.max_chars.min(MAX_FIELD_CHARS as u32), variable: self.variable.chars().take(MAX_FIELD_NAME).collect(), on_change, embed: embed_chars(&self.embed), ..self.clone() }
    }
}

/// An instance on a keyframe.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Element {
    pub id: ElementId,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub transform: Affine,
    #[serde(default)]
    pub color: ColorEffect,
    pub kind: ElementKind,
}

impl Element {
    pub fn authored_rotation(&self) -> Option<f32> {
        match &self.kind {
            ElementKind::Symbol { playback, .. } => playback.rotation_degrees.filter(|v| v.is_finite()),
            _ => None,
        }
    }

    pub fn rotation_degrees(&self) -> f32 {
        self.authored_rotation().unwrap_or_else(|| self.transform.decompose().rotation.to_degrees())
    }

    pub fn record_rotation(&mut self, degrees: f32) {
        if let ElementKind::Symbol { playback, .. } = &mut self.kind {
            playback.rotation_degrees = degrees.is_finite().then_some(degrees);
        }
    }

    /// The transformation point the artist set (ADR 0111), in the element's own space: only a
    /// symbol instance keeps one. `None` when it was never moved, or isn't finite.
    pub fn pivot(&self) -> Option<Vec2> {
        match &self.kind {
            ElementKind::Symbol { pivot, .. } => pivot.filter(|p| p.is_finite() && p.x.abs() <= MAX_PIVOT && p.y.abs() <= MAX_PIVOT),
            _ => None,
        }
    }
    /// Sets or clears the transformation point (own space). Answers whether the element keeps
    /// one (a symbol instance does).
    pub fn set_pivot(&mut self, at: Option<Vec2>) -> bool {
        match &mut self.kind {
            ElementKind::Symbol { pivot, .. } => {
                *pivot = at.filter(|p| p.is_finite() && p.x.abs() <= MAX_PIVOT && p.y.abs() <= MAX_PIVOT);
                true
            }
            _ => false,
        }
    }
    /// `transform` moved so that the transformation point (when one is set) stays where
    /// `self.transform` has it in the parent's space: how a new scale, rotation or skew is
    /// applied about the point. Without a point, `transform` as given.
    pub fn about_pivot(&self, transform: Affine) -> Affine {
        let Some(p) = self.pivot() else { return transform };
        let d = self.transform.apply(p) - transform.apply(p);
        let m = Affine::translate(d.x, d.y).mul(&transform);
        if m.is_finite() { m } else { transform }
    }
    /// Local-space bounds (control-point bounds for shapes, `None` for symbols).
    pub fn local_bounds(&self, doc: &Document) -> Rect {
        element_bounds(doc, self, &Affine::IDENTITY, 0, &eval::Work::new(MAX_EVAL_ELEMENTS))
    }
    /// Bounds in the parent's space.
    pub fn bounds(&self, doc: &Document) -> Rect {
        element_bounds(doc, self, &self.transform, 0, &eval::Work::new(MAX_EVAL_ELEMENTS))
    }
}

/// `work` is the query's allowance ([`MAX_EVAL_ELEMENTS`]): past it the rest adds nothing, as in
/// evaluation. A shape pays for the outline measured here, and a symbol for each of its layers.
fn element_bounds(doc: &Document, el: &Element, xf: &Affine, depth: usize, work: &eval::Work) -> Rect {
    if depth > MAX_SYMBOL_DEPTH || !work.visit(el) {
        return Rect::EMPTY;
    }
    match &el.kind {
        ElementKind::Shape(s) => {
            let pad = s.stroke.as_ref().map_or(0.0, Stroke::reach);
            s.path.bounds().inflate(pad).transformed(xf)
        }
        ElementKind::Text(t) => Rect::new(0.0, 0.0, t.box_width.max(0.0), t.box_height.max(0.0)).transformed(xf),
        ElementKind::Camera => Rect::EMPTY,
        ElementKind::Group { .. } => {
            let mut r = Rect::EMPTY;
            for child in el.kind.group_members() {
                r = r.union(&element_bounds(doc, &child, &xf.mul(&child.transform), depth + 1, work));
            }
            r
        }
        ElementKind::Symbol { symbol, .. } => {
            // A referenced scene MovieClip represents the entire source Stage,
            // not just the visible artwork (or the first layer) at this frame.
            if let Some(source) = doc.resolved_scene_sources.iter().find(|source| source.symbol == *symbol) {
                return Rect::new(0.0, 0.0, source.document.stage.width.max(1) as f32,
                    source.document.stage.height.max(1) as f32).transformed(xf);
            }
            let Some(sym) = work.symbol(doc, *symbol) else {
                return if !work.ran_out() && doc.references.linked_symbol(*symbol).is_some() {
                    Rect::new(-25.0, -25.0, 50.0, 50.0).transformed(xf)
                } else { Rect::EMPTY };
            };
            let mut r = Rect::EMPTY;
            for layer in &sym.timeline.layers {
                if !work.spend(1) {
                    return r;
                }
                if let Some(kf) = layer.keyframes.first() {
                    for child in &kf.elements {
                        let m = xf.mul(&child.transform);
                        r = r.union(&element_bounds(doc, child, &m, depth + 1, work));
                    }
                }
            }
            r
        }
    }
}

/// What a tween interpolates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TweenKind {
    /// Transform, colour effect and same-structure shape edits (symbols, moved points).
    #[default]
    Classic,
    /// Also morphs between shapes of any structure (a square into a star).
    Shape,
}

/// The property groups a classic tween may ease separately (ADR 0081), as Animate's custom
/// ease offers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EaseGroup {
    /// Where the object is (and how far along a motion guide).
    Position,
    /// Its rotation and skew.
    Rotation,
    Scale,
    /// Its colour effect.
    Color,
    Filters,
}

impl EaseGroup {
    pub const ALL: [EaseGroup; 5] = [EaseGroup::Position, EaseGroup::Rotation, EaseGroup::Scale, EaseGroup::Color, EaseGroup::Filters];

    /// The name commands use (`position`, `rotation`, `scale`, `color`, `filters`).
    pub fn key(self) -> &'static str {
        match self {
            EaseGroup::Position => "position",
            EaseGroup::Rotation => "rotation",
            EaseGroup::Scale => "scale",
            EaseGroup::Color => "color",
            EaseGroup::Filters => "filters",
        }
    }

    pub fn from_key(k: &str) -> Option<EaseGroup> {
        let k = k.trim().to_ascii_lowercase();
        let k = if k == "colour" { "color" } else { k.as_str() };
        EaseGroup::ALL.into_iter().find(|g| g.key() == k)
    }

    pub fn label(self) -> &'static str {
        match self {
            EaseGroup::Position => "Position",
            EaseGroup::Rotation => "Rotation",
            EaseGroup::Scale => "Scale",
            EaseGroup::Color => "Colour",
            EaseGroup::Filters => "Filters",
        }
    }
}

/// A tween from a keyframe to the next one.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Tween {
    /// The ease of everything, and of each property group without its own.
    #[serde(default)]
    pub easing: Easing,
    #[serde(default, skip_serializing_if = "is_classic")]
    pub kind: TweenKind,
    /// On a guided layer: turn with the motion guide as it bends.
    #[serde(default, skip_serializing_if = "is_false")]
    pub orient: bool,
    /// Property groups eased their own way (classic tweens; ADR 0081). Empty: one ease for all
    /// properties.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<(EaseGroup, Easing)>,
    /// Keep area (ADR 0115): the two scale axes move geometrically instead of in straight
    /// lines, so squash and stretch between keys of one area keeps that area on every frame.
    #[serde(default, skip_serializing_if = "is_false")]
    pub keep_area: bool,
}

impl Tween {
    /// A tween of `kind` eased by `easing`.
    pub fn new(easing: Easing, kind: TweenKind) -> Tween {
        Tween { easing, kind, ..Tween::default() }
    }

    /// The ease of group `g`: its own, else the tween's.
    pub fn ease(&self, g: EaseGroup) -> &Easing {
        self.groups.iter().find(|(x, _)| *x == g).map_or(&self.easing, |(_, e)| e)
    }

    /// Whether group `g` has its own ease.
    pub fn has_own(&self, g: EaseGroup) -> bool {
        self.groups.iter().any(|(x, _)| *x == g)
    }

    /// Gives group `g` its own ease, or (with `None`) the tween's again. Groups are kept in
    /// their fixed order, once each.
    pub fn set_ease(&mut self, g: EaseGroup, e: Option<Easing>) {
        self.groups.retain(|(x, _)| *x != g);
        if let Some(e) = e {
            self.groups.push((g, e));
        }
        self.groups.sort_by_key(|(x, _)| EaseGroup::ALL.iter().position(|y| y == x));
    }
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_classic(k: &TweenKind) -> bool {
    *k == TweenKind::Classic
}

/// A keyframe and the span of frames it covers.
///
/// Elements are `Arc`-shared: copying a keyframe (F6), taking an undo snapshot or handing the
/// document to the render thread shares them, and editing one element clones only that element
/// (`Arc::make_mut`), never its siblings.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Keyframe {
    /// First frame (0-based).
    pub start: u32,
    /// Number of frames covered, at least 1.
    pub duration: u32,
    #[serde(default)]
    pub elements: Vec<Arc<Element>>,
    /// References to document-owned native geometry active in this authored keyframe.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub native_ids: Vec<u64>,
    #[serde(default)]
    pub tween: Option<Tween>,
    /// A motion tween over this span (ADR 0016). A span has a classic or shape tween (`tween`)
    /// or a motion tween, never both; commands keep it so, and a motion tween wins.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motion: Option<MotionTween>,
    /// Shape hints for the shape tween this keyframe starts (ADR 0023), `a` first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hints: Vec<ShapeHint>,
    #[serde(default)]
    pub label: String,
    /// Authored metadata for this keyframe, independent of its label and actions.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Python module source for explicit Puppet actions, not a playback action.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub python_source: String,
    /// Externally exposed properties on this named Puppet phase.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub puppet_controls: Vec<puppet::Control>,
    /// Direct child MovieClips selectable from this named Puppet phase only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub puppet_selectable: Vec<puppet::Target>,
    /// The sound that starts (or, for Stop, ends) on this keyframe (ADR 0020).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sound: Option<FrameSound>,
    /// What runs when the player enters this keyframe: frame actions or a plug-in frame
    /// script (ADR 0024). Rendering and exports ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script: Option<FrameScript>,
    /// On an armature layer: the joint angles this keyframe poses the armature with (ADR 0043).
    #[serde(default, skip_serializing_if = "Pose::is_empty")]
    pub pose: Pose,
    /// Explicit reset starts a new Stable IK history at this key.
    #[serde(default, skip_serializing_if = "is_false")]
    pub stable_reset: bool,
    /// Complete legacy skeleton authored for this keyframe. Missing data falls
    /// back to the pre-R339 layer field while an old document is migrated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub armature: Option<Arc<Armature>>,
    /// Complete modern layer rig authored for this keyframe.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer_rig: Option<Arc<LayerRig>>,
}

impl PartialEq for Keyframe {
    fn eq(&self, o: &Keyframe) -> bool {
        // Every field is named, so a new one cannot be left out (as in `Shape::eq`).
        let Keyframe { start, duration, elements, native_ids, tween, motion, hints, label, description, python_source, puppet_controls, puppet_selectable, sound, script, pose, stable_reset, armature, layer_rig } = self;
        *start == o.start && *duration == o.duration && native_ids == &o.native_ids && *tween == o.tween && *motion == o.motion && *hints == o.hints && *label == o.label && *description == o.description && *python_source == o.python_source && *puppet_controls == o.puppet_controls && *puppet_selectable == o.puppet_selectable && *sound == o.sound && *script == o.script && *pose == o.pose && *stable_reset == o.stable_reset && armature == &o.armature && layer_rig == &o.layer_rig && arcs_eq(elements, &o.elements)
    }
}

impl Keyframe {
    pub fn skeleton(&self) -> Option<&Armature> {
        self.layer_rig.as_ref().map(|r|r.skeleton()).or(self.armature.as_deref())
    }
    pub fn new(start: u32, duration: u32) -> Self {
        Keyframe { start, duration: duration.max(1), elements: Vec::new(), native_ids: Vec::new(), tween: None, motion: None, hints: Vec::new(), label: String::new(), description: String::new(), python_source: String::new(), puppet_controls: Vec::new(), puppet_selectable: Vec::new(), sound: None, script: None, pose: Pose::default(), stable_reset: false, armature: None, layer_rig: None }
    }
    /// Mutable access to the elements whose ids satisfy `pick`, cloning only those.
    pub fn elements_mut_where(&mut self, mut pick: impl FnMut(ElementId) -> bool) -> Vec<&mut Element> {
        self.elements.iter_mut().filter(|e| pick(e.id)).map(Arc::make_mut).collect()
    }
    pub fn end(&self) -> u32 {
        self.start.saturating_add(self.duration.max(1))
    }
    pub fn covers(&self, frame: u32) -> bool {
        frame >= self.start && frame < self.end()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LayerKind {
    #[default]
    Normal,
    /// Authoring aid, never in output: a plain guide, or a motion guide whose first path the
    /// tweens on the layers it guides (its children) follow.
    Guide,
    /// Its fills are not drawn: they reveal the layers masked by it (see [`Layer::parent`]).
    Mask,
    /// Holds layers (its children name it as their [`Layer::parent`]); draws nothing itself.
    /// Hiding or locking a folder hides or locks everything in it.
    Folder,
    /// The camera (ADR 0027): at most one per scene timeline, always the top layer; its
    /// keyframes hold the camera, which views every other layer. Draws nothing itself.
    Camera,
    /// An armature (ADR 0043): symbol instances joined by bones ([`Layer::armature`]), posed
    /// on each keyframe ([`Keyframe::pose`]) and tweened between poses.
    Armature,
}

/// Deepest nesting of folders (and a mask inside them) that is kept.
pub const MAX_LAYER_DEPTH: usize = 16;

/// How a layer behaves before its first or after its last authored frame.
/// `Hold` freezes internal symbol time at the boundary, while `Continue` allows it to
/// advance with the scene clock. Neither mode fills gaps between internal keyframes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OutsideFrameMode {
    #[default]
    Off,
    Hold,
    Continue,
}

impl OutsideFrameMode {
    pub const ALL: [OutsideFrameMode; 3] = [OutsideFrameMode::Off, OutsideFrameMode::Hold, OutsideFrameMode::Continue];
    pub fn is_off(&self) -> bool { *self == Self::Off }
    pub fn key(self) -> &'static str {
        match self { Self::Off => "off", Self::Hold => "hold", Self::Continue => "continue" }
    }
    pub fn from_key(key: &str) -> Option<Self> { Self::ALL.into_iter().find(|value| value.key() == key) }
}

/// A timeline layer. Keyframes are `Arc`-shared (see [`Keyframe`]).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Layer {
    pub id: LayerId,
    pub name: String,
    /// Per-layer notes, saved with the movie.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Dedicated named-frame control layer of a Puppet-ready MovieClip.
    #[serde(default, skip_serializing_if = "is_false")]
    pub puppet_labels: bool,
    #[serde(skip)]
    pub discrete_phase: bool,
    #[serde(default)]
    pub kind: LayerKind,
    /// The folder this layer is in, or the mask layer it is masked by. A layer sits below its
    /// parent, inside the parent's unbroken run of descendants ([`Timeline::repair_masks`]
    /// keeps it so); any other link is dropped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<LayerId>,
    #[serde(default = "yes")]
    pub visible: bool,
    /// Scene authoring controls only: completely excluded from rendering, export,
    /// FX, motion blur, playback, scripts and audio. Drawn as guides in the editor
    /// above ordinary artwork. Set on automatically created bone effector layers.
    #[serde(default, skip_serializing_if = "is_false")]
    pub editor_only: bool,
    /// Outside the first keyed frame: hidden, frozen, or visible with running symbols.
    /// Gaps between authored keyframes are never filled.
    #[serde(default, skip_serializing_if = "OutsideFrameMode::is_off")]
    pub pre_visibility: OutsideFrameMode,
    /// Outside the last keyed frame: hidden, frozen, or visible with running symbols.
    #[serde(default, skip_serializing_if = "OutsideFrameMode::is_off")]
    pub post_visibility: OutsideFrameMode,
    /// Temporal exposure / motion blur for this layer, disabled unless explicitly enabled.
    #[serde(default, skip_serializing_if = "MotionBlur::is_default")]
    pub motion_blur: MotionBlur,
    /// Rest-relative smoothing of modern native layer-rig deformation.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub delta_mush: bool,
    /// Solver settings belong to the Bones layer, across all its keys.
    #[serde(default, skip_serializing_if = "stable_ik::classic")]
    pub stable_ik: bool,
    #[serde(default = "stable_ik::default_crossing", skip_serializing_if = "stable_ik::default_angle")]
    pub ik_crossing_deg: f32,
    /// Artist-assigned FX instances, bottom-to-top in execution order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fx_stack: Vec<LayerFx>,
    #[serde(default)]
    pub locked: bool,
    /// View as Outlines (ADR 0061): the stage draws the layer's artwork as hairlines in
    /// [`Layer::color`]. Never in the movie or an export.
    #[serde(default)]
    pub outline: bool,
    #[serde(default = "default_layer_color")]
    pub color: Rgba,
    /// Onion skin draws this layer's frames around the playhead (ADR 0061); off, only its
    /// playhead frame shows.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub onion: bool,
    /// Row height on the timeline as a multiple of a normal row (ADR 0061): 1, 2 or 3 (100,
    /// 200 or 300 %), as Animate's Layer Properties offer. Read through [`Layer::height`].
    #[serde(default = "one", skip_serializing_if = "is_one", rename = "height")]
    pub height_rows: u8,
    #[serde(default)]
    pub keyframes: Vec<Arc<Keyframe>>,
    /// Layer depth (ADR 0027), pixels behind the stage (negative: in front): the camera's pans
    /// move a deeper layer less (parallax). Not the nesting depth ([`Timeline::depth`]).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub depth: f32,
    /// Depth over time (ADR 0082): with keys, the depth at a frame is theirs
    /// ([`Layer::depth_at`]) and `depth` plays no part. Sorted by frame, one per frame.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depth_keys: Vec<camera::DepthKey>,
    /// Attached to the camera (ADR 0082): the camera's moves leave the layer where it is on
    /// screen (titles, HUDs); its coordinates are the output's.
    #[serde(default, skip_serializing_if = "is_false")]
    pub attached: bool,
    /// Volume of the sounds on this layer (and in the symbols on it), `0..=1` (ADR 0039).
    #[serde(default = "full", skip_serializing_if = "is_full")]
    pub volume: f32,
    /// The layer's sounds are silent (in playback and every export).
    #[serde(default, skip_serializing_if = "is_false")]
    pub muted: bool,
    /// Legacy ADR-0043 Shape/Symbol armature; kept intact for existing documents.
    /// Modern layer-wide skeletons are saved to `layer_rig` instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub armature: Option<Arc<Armature>>,
    /// New layer-wide rig, separate from legacy Shape/Symbol armatures.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer_rig: Option<Arc<LayerRig>>,
    /// How a mask layer's artwork reveals what it masks (ADR 0070): its fill area (Animate's
    /// masks), or its opacity or brightness (soft masks). Ignored on other kinds of layer.
    #[serde(default, skip_serializing_if = "MaskMode::is_coverage")]
    pub mask_mode: MaskMode,
    /// The layer's opacity, `0..=1` (ADR 0111): its artwork is drawn together, then shown this
    /// strongly, in the movie and every export. A folder's fades the layers in it. Read
    /// through [`Layer::shown_opacity`].
    #[serde(default = "full", skip_serializing_if = "is_full")]
    pub opacity: f32,
    /// The parent layer (ADR 0113, layer parenting): this layer's artwork is placed in the
    /// space of the first object on that layer at every frame, so it follows it. Not the
    /// folder or mask the layer sits in (that is [`Layer::parent`]). Kept sound by
    /// [`Timeline::repair_rig`]; read through [`Timeline::rig_spaces`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rig_parent: Option<LayerId>,
    /// A reference video to trace over (ADR 0116): shown on the stage under this layer's
    /// artwork, never in the movie or an export. Its pictures are not in the document.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video: Option<Arc<video::VideoRef>>,
}

/// How a mask layer's artwork reveals the layers it masks (ADR 0070).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MaskMode {
    /// Its fills' area, fully opaque: colours, opacity and strokes don't matter (as in Animate).
    #[default]
    Coverage,
    /// Its artwork as drawn (fills, strokes, gradients, bitmaps, opacity): the artwork's
    /// opacity reveals (Animate users get this with alpha-gradient masks; SVG `mask-type: alpha`).
    Alpha,
    /// Its artwork's brightness times its opacity reveals: white shows, black hides (SVG's
    /// default `mask`). Luminance uses the sRGB coefficients 0.2125, 0.7154, 0.0721.
    Luminance,
}

impl MaskMode {
    pub const ALL: [MaskMode; 3] = [MaskMode::Coverage, MaskMode::Alpha, MaskMode::Luminance];
    pub fn is_coverage(&self) -> bool {
        *self == MaskMode::Coverage
    }
    /// Whether the artwork's colours and opacity count (not just its area).
    pub fn is_soft(self) -> bool {
        self != MaskMode::Coverage
    }
    pub fn key(self) -> &'static str {
        match self {
            MaskMode::Coverage => "coverage",
            MaskMode::Alpha => "alpha",
            MaskMode::Luminance => "luminance",
        }
    }
    pub fn from_key(k: &str) -> Option<MaskMode> {
        MaskMode::ALL.into_iter().find(|m| m.key() == k)
    }
    /// How much a premultiplied colour reveals in this mode, `0..=1`.
    pub fn reveal(self, premul: [f32; 4]) -> f32 {
        let v = match self {
            MaskMode::Coverage | MaskMode::Alpha => premul[3],
            MaskMode::Luminance => LUMA[0] * premul[0] + LUMA[1] * premul[1] + LUMA[2] * premul[2],
        };
        if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 }
    }
}

/// The luminance coefficients of a luminance mask (SVG's `luminanceToAlpha`, on sRGB values).
pub const LUMA: [f32; 3] = [0.2125, 0.7154, 0.0721];

fn is_zero(v: &f32) -> bool {
    *v == 0.0
}
fn full() -> f32 {
    1.0
}
fn is_full(v: &f32) -> bool {
    *v == 1.0
}
fn is_true(v: &bool) -> bool {
    *v
}
fn one() -> u8 {
    1
}
fn is_one(v: &u8) -> bool {
    *v == 1
}

/// Farthest a transformation point may be from its instance's registration point, in the
/// instance's own units (ADR 0111).
pub const MAX_PIVOT: f32 = 1.0e6;

/// Tallest a layer's timeline row gets, in normal rows (300 %).
pub const MAX_LAYER_HEIGHT: u8 = 3;

impl PartialEq for Layer {
    fn eq(&self, o: &Layer) -> bool {
        // Every field is named, so a new one cannot be left out (as in `Shape::eq`).
        let Layer { id, name, description, puppet_labels, discrete_phase: _, pre_visibility, post_visibility, motion_blur, delta_mush, stable_ik, ik_crossing_deg, fx_stack, kind, parent, visible, editor_only, locked, outline, color, onion, height_rows, keyframes, depth, depth_keys, attached, volume, muted, armature, layer_rig, mask_mode, opacity, rig_parent, video } = self;
        *id == o.id
            && *name == o.name
            && *description == o.description
            && *puppet_labels == o.puppet_labels
            && *pre_visibility == o.pre_visibility
            && *post_visibility == o.post_visibility
            && *motion_blur == o.motion_blur
            && *delta_mush == o.delta_mush && *stable_ik == o.stable_ik && *ik_crossing_deg == o.ik_crossing_deg
            && *fx_stack == o.fx_stack
            && *kind == o.kind
            && *parent == o.parent
            && *visible == o.visible
            && *editor_only == o.editor_only
            && *locked == o.locked
            && *outline == o.outline
            && *color == o.color
            && *onion == o.onion
            && *height_rows == o.height_rows
            && depth.to_bits() == o.depth.to_bits()
            && *depth_keys == o.depth_keys
            && *attached == o.attached
            && volume.to_bits() == o.volume.to_bits()
            && *muted == o.muted
            && *mask_mode == o.mask_mode
            && opacity.to_bits() == o.opacity.to_bits()
            && *rig_parent == o.rig_parent
            && *video == o.video
            && match (armature, &o.armature) {
                (Some(a), Some(b)) => arc_eq(a, b),
                (a, b) => a.is_none() && b.is_none(),
            }
            && match (layer_rig, &o.layer_rig) {
                (Some(a), Some(b)) => arc_eq(a, b),
                (a, b) => a.is_none() && b.is_none(),
            }
            && arcs_eq(keyframes, &o.keyframes)
    }
}

fn yes() -> bool {
    true
}
fn default_layer_color() -> Rgba {
    Rgba::hex(0x4fa3ff)
}

impl Layer {
    /// Read-only evaluation: modern LayerRig has priority, legacy data is kept
    /// unchanged and evaluated with the original ADR-0043 mechanisms.
    pub fn bone_data(&self) -> Option<&Armature> {
        self.layer_rig.as_ref().map(|r| r.skeleton()).or(self.armature.as_deref()).or_else(|| self.keyframes.iter().find_map(|k| k.skeleton()))
    }

    /// The complete skeleton belonging to the keyframe shown at `frame`.
    /// Layer fields are only a compatibility fallback for documents saved
    /// before key-local rigs were introduced.
    pub fn bone_data_at(&self, frame: u32) -> Option<&Armature> {
        self.displayed_frame(frame)
            .and_then(|shown| self.keyframe_at(shown))
            .and_then(|key| key.layer_rig.as_ref().map(|rig| rig.skeleton()).or(key.armature.as_deref()))
            .or_else(|| self.layer_rig.as_ref().map(|r|r.skeleton()).or(self.armature.as_deref()))
    }

    pub fn layer_rig_at(&self, frame: u32) -> Option<&LayerRig> {
        self.displayed_frame(frame)
            .and_then(|shown| self.keyframe_at(shown))
            .and_then(|key| key.layer_rig.as_deref())
            .or(self.layer_rig.as_deref())
    }

    pub fn is_layer_rig_at(&self, frame: u32) -> bool {
        self.displayed_frame(frame)
            .and_then(|shown| self.keyframe_at(shown))
            .map_or_else(|| self.layer_rig.is_some(), |key| key.layer_rig.is_some() || (key.armature.is_none() && self.layer_rig.is_some()))
    }

    /// Replace only the selected keyframe's complete skeleton.
    pub fn set_bone_data_at(&mut self, frame: u32, data: Armature) -> bool {
        let Some(index) = self.displayed_frame(frame).and_then(|shown| self.keyframe_index_at(shown)) else { return false };
        let modern = self.is_layer_rig_at(frame);
        let Some(key) = self.keyframes.get_mut(index) else { return false };
        let key = Arc::make_mut(key);
        if modern {
            key.layer_rig = Some(Arc::new(LayerRig(data)));
            key.armature = None;
        } else {
            key.armature = Some(Arc::new(data));
            key.layer_rig = None;
        }
        true
    }

    /// Update the chosen subsystem without accidentally converting legacy bones.
    pub fn set_bone_data(&mut self, data: Armature) {
        if self.layer_rig.is_some() { self.layer_rig = Some(Arc::new(LayerRig(data))); }
        else { self.armature = Some(Arc::new(data)); }
    }

    pub fn is_layer_rig(&self) -> bool { self.layer_rig.is_some() || self.keyframes.iter().any(|k|k.layer_rig.is_some()) }

    pub fn new(id: LayerId, name: impl Into<String>) -> Self {
        Layer {
            id,
            name: name.into(),
            description: String::new(),
            puppet_labels: false,
            discrete_phase: false,
            kind: LayerKind::Normal,
            parent: None,
            visible: true,
            editor_only: false,
            pre_visibility: OutsideFrameMode::Off,
            post_visibility: OutsideFrameMode::Off,
            motion_blur: MotionBlur::default(),
            delta_mush: true,
            stable_ik: false,
            ik_crossing_deg: stable_ik::default_crossing(),
            fx_stack: Vec::new(),
            locked: false,
            outline: false,
            color: default_layer_color(),
            onion: true,
            height_rows: 1,
            keyframes: vec![Arc::new(Keyframe::new(0, 1))],
            depth: 0.0,
            depth_keys: Vec::new(),
            attached: false,
            volume: 1.0,
            muted: false,
            armature: None,
            layer_rig: None,
            mask_mode: MaskMode::Coverage,
            opacity: 1.0,
            rig_parent: None,
            video: None,
        }
    }
    /// The layer's own opacity, `0..=1` whatever a file says (not a number: opaque).
    pub fn shown_opacity(&self) -> f32 {
        if self.opacity.is_finite() { self.opacity.clamp(0.0, 1.0) } else { 1.0 }
    }
    /// The row height in normal rows, `1..=MAX_LAYER_HEIGHT` whatever a file says.
    pub fn height(&self) -> u8 {
        self.height_rows.clamp(1, MAX_LAYER_HEIGHT)
    }
    /// The gain this layer gives its sounds: its volume, or silence when muted.
    pub fn sound_gain(&self) -> f32 {
        if self.muted {
            0.0
        } else if self.volume.is_finite() {
            self.volume.clamp(0.0, 1.0)
        } else {
            1.0
        }
    }
    /// Whether a keyframe of this layer holds a sound.
    pub fn has_sounds(&self) -> bool {
        self.keyframes.iter().any(|k| k.sound.is_some())
    }
    /// Mutable keyframe `i` (copy-on-write: clones it only if it is shared).
    pub fn keyframe_mut(&mut self, i: usize) -> Option<&mut Keyframe> {
        self.keyframes.get_mut(i).map(Arc::make_mut)
    }
    /// Index of the keyframe whose span covers `frame`.
    pub fn keyframe_index_at(&self, frame: u32) -> Option<usize> {
        // keyframes are sorted by start: binary search on start, then check the span.
        let idx = self.keyframes.partition_point(|k| k.start <= frame);
        let i = idx.checked_sub(1)?;
        self.keyframes.get(i).filter(|k| k.covers(frame)).map(|_| i)
    }
    pub fn keyframe_at(&self, frame: u32) -> Option<&Keyframe> {
        self.keyframe_index_at(frame).and_then(|i| self.keyframes.get(i)).map(|k| &**k)
    }
    /// The authored frame whose artwork is shown. Empty layers and internal keyframe gaps
    /// never show artwork. Outside the authored range the first/last frame is sampled
    /// when the respective mode is Hold or Continue. Editing still needs a real keyframe.
    pub fn displayed_frame(&self, frame: u32) -> Option<u32> {
        if self.keyframe_index_at(frame).is_some() {
            return Some(frame);
        }
        let first = self.keyframes.first()?;
        if frame < first.start {
            return (self.pre_visibility != OutsideFrameMode::Off).then_some(first.start);
        }
        let last = self.keyframes.last()?;
        if frame >= last.end() {
            return (self.post_visibility != OutsideFrameMode::Off).then_some(last.end().saturating_sub(1));
        }
        None
    }
    /// Clock used by the nested symbol instances. In Hold the artwork and its internal
    /// animation both freeze at the boundary; Continue retains the scene's actual time.
    pub fn display_clock(&self, frame: u32) -> Option<u32> {
        let sampled = self.displayed_frame(frame)?;
        let mode = if frame < sampled { self.pre_visibility } else if frame > sampled { self.post_visibility } else { OutsideFrameMode::Continue };
        Some(if mode == OutsideFrameMode::Hold { sampled } else { frame })
    }
    /// Index of the keyframe starting exactly at `frame`.
    pub fn keyframe_starting_at(&self, frame: u32) -> Option<usize> {
        self.keyframes.iter().position(|k| k.start == frame)
    }
    /// One past the last frame with content.
    pub fn end_frame(&self) -> u32 {
        self.keyframes.last().map_or(0, |k| k.end())
    }
    /// Restores invariants after edits: sorted, durations ≥ 1, no overlaps. Touches (and so
    /// un-shares) only keyframes whose duration actually changes.
    pub fn normalize(&mut self) {
        // A loaded motion tween is repaired, and it replaces a classic tween on the same span.
        for i in 0..self.keyframes.len() {
            let bad = self.keyframes.get(i).is_some_and(|k| k.motion.as_ref().is_some_and(|m| !m.is_sane() || k.tween.is_some()));
            if bad && let Some(k) = self.keyframe_mut(i) {
                k.tween = None;
                if let Some(m) = k.motion.as_mut() {
                    m.sanitize();
                }
            }
        }
        if !self.keyframes.is_sorted_by_key(|k| k.start) {
            self.keyframes.sort_by_key(|k| k.start);
        }
        self.keyframes.dedup_by_key(|k| k.start);
        let n = self.keyframes.len();
        for i in 0..n {
            let next_start = self.keyframes.get(i + 1).map(|k| k.start);
            let Some(k) = self.keyframes.get(i) else { continue };
            let mut want = k.duration.max(1);
            if let Some(ns) = next_start {
                want = want.min(ns.saturating_sub(k.start)).max(1);
            }
            if want != k.duration
                && let Some(k) = self.keyframe_mut(i)
            {
                k.duration = want;
            }
        }
    }
}

/// An ordered stack of layers. Index 0 is the top layer. Layers are `Arc`-shared.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Timeline {
    pub layers: Vec<Arc<Layer>>,
}

impl PartialEq for Timeline {
    fn eq(&self, o: &Timeline) -> bool {
        let Timeline { layers } = self;
        arcs_eq(layers, &o.layers)
    }
}

impl Timeline {
    /// Instance evaluation must not inherit the source's authoring T-pose.
    /// Share all unaffected layers and keys; never modify the definition.
    pub(crate) fn posed_instance(&self) -> std::borrow::Cow<'_, Self> {
        if !self.layers.iter().any(|layer| layer.bone_data().is_some_and(|arm| arm.t_pose) || layer.keyframes.iter().any(|key| key.layer_rig.as_ref().is_some_and(|rig| rig.0.t_pose) || key.armature.as_ref().is_some_and(|arm| arm.t_pose))) {
            return std::borrow::Cow::Borrowed(self);
        }
        let mut timeline = self.clone();
        for layer in &mut timeline.layers {
            if let Some(arm) = layer.layer_rig.as_ref().map(|r|r.skeleton()).or(layer.armature.as_deref()).filter(|arm| arm.t_pose) {
                let mut arm = arm.clone();
                arm.t_pose = false;
                Arc::make_mut(layer).set_bone_data(arm);
            }
            if !layer.keyframes.iter().any(|k|k.skeleton().is_some_and(|a|a.t_pose)) {continue;}
            for key in &mut Arc::make_mut(layer).keyframes {
                let key = Arc::make_mut(key);
                if let Some(rig) = &mut key.layer_rig {
                    if rig.0.t_pose { Arc::make_mut(rig).0.t_pose=false; }
                }
                if let Some(arm) = &mut key.armature {
                    if arm.t_pose { Arc::make_mut(arm).t_pose=false; }
                }
            }
        }
        std::borrow::Cow::Owned(timeline)
    }

    /// A bound joint effector is an editor controller even after it moves
    /// out of the dedicated Effectors layer.
    pub fn is_joint_effector(&self, id: ElementId) -> bool {
        self.layers.iter().any(|layer| layer.keyframes.iter().filter_map(|k|layer.bone_data_at(k.start)).any(|arm| arm.joint_effectors.iter().any(|e| e.clip == id)))
    }

    /// A service locator is not rendered or played even on a regular art layer.
    /// Ordinary visible clips used as IK targets retain their previous behavior.
    pub fn is_editor_effector(&self, id: ElementId) -> bool {
        self.layers.iter().any(|layer| layer.keyframes.iter().filter_map(|k|layer.bone_data_at(k.start)).any(|arm| arm.joint_effectors.iter().any(|e| e.clip == id && e.editor_only)))
    }

    /// Number of frames (at least 1).
    pub fn frame_count(&self) -> u32 {
        self.layers.iter().map(|l| l.end_frame()).max().unwrap_or(1).max(1)
    }
    pub fn layer(&self, id: LayerId) -> Option<&Layer> {
        self.layers.iter().find(|l| l.id == id).map(|l| &**l)
    }
    /// Mutable layer (copy-on-write).
    pub fn layer_mut(&mut self, id: LayerId) -> Option<&mut Layer> {
        self.layers.iter_mut().find(|l| l.id == id).map(Arc::make_mut)
    }

    fn index_of(&self, id: LayerId) -> Option<usize> {
        self.layers.iter().position(|l| l.id == id)
    }

    /// Whether layer `ancestor` contains the layer at `index` (directly or through folders).
    pub fn is_inside(&self, index: usize, ancestor: LayerId) -> bool {
        let mut cur = self.layers.get(index).and_then(|l| l.parent);
        for _ in 0..=MAX_LAYER_DEPTH {
            let Some(p) = cur else { return false };
            if p == ancestor {
                return true;
            }
            cur = self.layer(p).and_then(|l| l.parent);
        }
        false
    }

    /// How many folders and masks contain the layer at `index` (its indent in the timeline).
    pub fn depth(&self, index: usize) -> usize {
        let mut cur = self.layers.get(index).and_then(|l| l.parent);
        let mut d = 0;
        while let Some(p) = cur {
            if d >= MAX_LAYER_DEPTH {
                break;
            }
            d += 1;
            cur = self.layer(p).and_then(|l| l.parent);
        }
        d
    }

    /// The modern LayerRig-only sublayer of a drawable layer, if one exists. The
    /// source layer keeps all its artwork, and the child keeps only bones/poses.
    /// Authoring-only controls beneath the corresponding Bones layer.
    pub fn effector_sublayer(&self, bones: LayerId) -> Option<&Layer> {
        self.layers.iter().find(|l| l.parent == Some(bones) && l.editor_only && l.kind == LayerKind::Normal).map(|l| &**l)
    }

    pub fn bone_sublayer(&self, host: LayerId) -> Option<&Layer> {
        self.layers.iter().find(|l| l.kind == LayerKind::Armature && l.parent == Some(host) && l.is_layer_rig()).map(|l| &**l)
    }

    /// The parent a layer of `kind` gets when placed at `index`, from the layer directly above:
    /// under a folder it goes in the folder; under a mask (or a masked layer) a normal layer is
    /// masked, anything else sits beside the mask; otherwise it shares the above layer's parent.
    pub fn container_at(&self, index: usize, kind: LayerKind) -> Option<LayerId> {
        let above = self.layers.get(index.checked_sub(1)?)?;
        let slot = match above.kind {
            LayerKind::Folder | LayerKind::Mask | LayerKind::Guide => Some(above.id),
            // A sibling after a bone child inherits the artwork host's outer container.
            _ => above.parent.and_then(|p| self.layer(p)).and_then(|p| if p.kind == LayerKind::Normal { p.parent } else { Some(p.id) }),
        };
        let p = self.layer(slot?)?;
        if matches!(p.kind, LayerKind::Mask | LayerKind::Guide) && kind != LayerKind::Normal {
            return p.parent;
        }
        let too_deep = self.index_of(p.id).is_none_or(|pi| self.depth(pi) + 1 >= MAX_LAYER_DEPTH);
        if too_deep { p.parent } else { Some(p.id) }
    }

    /// The mask a normal layer placed at `index` would be masked by.
    pub fn mask_above(&self, index: usize) -> Option<LayerId> {
        self.container_at(index, LayerKind::Normal).filter(|p| self.layer(*p).is_some_and(|l| l.kind == LayerKind::Mask))
    }

    /// The motion guide a normal layer placed at `index` would be guided by.
    pub fn guide_above(&self, index: usize) -> Option<LayerId> {
        self.container_at(index, LayerKind::Normal).filter(|p| self.layer(*p).is_some_and(|l| l.kind == LayerKind::Guide))
    }

    /// Indices `i..j` of the layer at `i` and everything inside it (a folder's layers, a mask's
    /// masked layers).
    pub fn group_range(&self, i: usize) -> std::ops::Range<usize> {
        let Some(l) = self.layers.get(i) else { return i..i };
        let mut j = i + 1;
        while j < self.layers.len() && self.is_inside(j, l.id) {
            j += 1;
        }
        i..j
    }

    /// Whether a folder containing the layer at `index` is hidden (so the layer is too).
    pub fn hidden_by_folder(&self, index: usize) -> bool {
        self.folders_of(index).any(|f| !f.visible)
    }

    /// How strongly the layer at `index` shows (ADR 0111): its own opacity times that of every
    /// folder it is in.
    pub fn layer_opacity(&self, index: usize) -> f32 {
        let own = self.layers.get(index).map_or(1.0, |l| l.shown_opacity());
        self.folders_of(index).fold(own, |a, f| a * f.shown_opacity())
    }

    /// Whether a folder containing layer `id` is locked (so the layer is too).
    pub fn locked_by_folder(&self, id: LayerId) -> bool {
        self.index_of(id).is_some_and(|i| self.folders_of(i).any(|f| f.locked))
    }

    /// The folders containing the layer at `index`, innermost first.
    fn folders_of(&self, index: usize) -> impl Iterator<Item = &Layer> {
        let mut cur = self.layers.get(index).and_then(|l| l.parent);
        let mut n = 0;
        std::iter::from_fn(move || {
            while let Some(p) = cur {
                n += 1;
                if n > MAX_LAYER_DEPTH {
                    return None;
                }
                let l = self.layer(p)?;
                cur = l.parent;
                if l.kind == LayerKind::Folder {
                    return Some(l);
                }
            }
            None
        })
    }

    /// Drops parent links that no longer hold. A layer in a folder sits below the folder inside
    /// its unbroken run; a masked layer is a normal layer directly under its mask or another
    /// layer masked by it; nesting stops at [`MAX_LAYER_DEPTH`]. Touches only layers that change.
    pub fn repair_masks(&mut self) {
        let discrete = self.layers.iter().any(|l|l.puppet_labels);
        for l in &mut self.layers {
            if l.discrete_phase != discrete { Arc::make_mut(l).discrete_phase = discrete; }
        }
        // The camera layer sits on top, outside any folder (ADR 0027).
        self.repair_camera();
        // Parent-layer links that can't hold are dropped (ADR 0113).
        self.repair_rig();
        for i in 0..self.layers.len() {
            let Some(l) = self.layers.get(i) else { continue };
            let Some(p) = l.parent else { continue };
            // A broken link falls back to the nearest enclosing parent that still holds (a layer
            // whose mask stops being a mask stays in the folder the mask is in).
            let mut cand = Some(p);
            for _ in 0..=MAX_LAYER_DEPTH {
                let Some(c) = cand else { break };
                if self.link_holds(i, c) {
                    break;
                }
                cand = self.layer(c).and_then(|x| x.parent);
            }
            let cand = cand.filter(|c| self.link_holds(i, *c));
            if cand != Some(p)
                && let Some(l) = self.layers.get_mut(i)
            {
                Arc::make_mut(l).parent = cand;
            }
        }
    }

    /// Whether the layer at `i` may name `p` as its parent. (Layers above `i` are already
    /// repaired, so their chains are valid.)
    fn link_holds(&self, i: usize, p: LayerId) -> bool {
        let Some(l) = self.layers.get(i) else { return false };
        let above = i.checked_sub(1).and_then(|a| self.layers.get(a));
        match self.layer(p).filter(|_| self.index_of(p).is_some_and(|pi| pi < i)).map(|x| x.kind) {
            Some(LayerKind::Folder) => above.is_some_and(|a| a.id == p || self.is_inside(i - 1, p)) && self.depth_of_parent(p) + 1 < MAX_LAYER_DEPTH,
            Some(LayerKind::Mask | LayerKind::Guide) => l.kind == LayerKind::Normal && above.is_some_and(|a| a.id == p || a.parent == Some(p) || (a.kind == LayerKind::Armature && self.is_inside(i - 1, p))),
            // A normal, authoring-only Effectors row sits immediately beneath Bones.
            // It must not be treated as a regular mask/guide or a sibling of artwork.
            Some(LayerKind::Armature) => l.editor_only && l.kind == LayerKind::Normal
                && self.layer(p).is_some_and(Layer::is_layer_rig)
                && above.is_some_and(|a| a.id == p)
                && self.depth_of_parent(p) + 1 < MAX_LAYER_DEPTH,
            // A layer skeleton is a real child row, not an independent drawing layer.
            // It must immediately follow its host in the timeline stack.
            Some(LayerKind::Normal) => l.kind == LayerKind::Armature && l.is_layer_rig() && above.is_some_and(|a| a.id == p) && self.depth_of_parent(p) + 1 < MAX_LAYER_DEPTH,
            _ => false,
        }
    }

    /// The folder directly containing the layer at `index`, if any.
    pub fn folder_of(&self, index: usize) -> Option<LayerId> {
        self.folders_of(index).next().map(|f| f.id)
    }

    fn depth_of_parent(&self, p: LayerId) -> usize {
        self.index_of(p).map_or(0, |i| self.depth(i))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SymbolKind {
    #[default]
    Graphic,
    MovieClip,
    Button,
}

/// A reusable symbol in the library.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Symbol {
    /// Authored metadata shared by all instances of the symbol.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    // (PartialEq is fast: `Timeline` compares its layers by pointer first.)
    pub id: SymbolId,
    pub name: String,
    #[serde(default)]
    pub kind: SymbolKind,
    /// The class scripts know the symbol by (Animate's "linkage"), kept as text (ADR 0013).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linkage: Option<Linkage>,
    /// Guides for 9-slice scaling (ADR 0055): an instance scaled keeps the corners outside them
    /// unscaled. `None`: the symbol scales as a whole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale_grid: Option<ScaleGrid>,
    /// The guides as they were when 9-slice scaling was switched off (ADR 0057): switching it on
    /// again brings them back where they were. Only kept, never drawn or applied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale_grid_kept: Option<ScaleGrid>,
    pub timeline: Timeline,
    /// A USD-backed rectangular image. Normal symbol transforms, filters and rigging apply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usd: Option<UsdHydra>,
}

/// The four 9-slice guides of a symbol (ADR 0055), in the symbol's own space: two vertical
/// lines at `x = left` and `x = right`, two horizontal ones at `y = top` and `y = bottom`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScaleGrid {
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
}

impl ScaleGrid {
    /// Guides a quarter of the way in from each edge of `bounds` (what turning guides on gives).
    pub fn inset(bounds: &Rect) -> ScaleGrid {
        let (w, h) = (bounds.width() * 0.25, bounds.height() * 0.25);
        ScaleGrid { left: bounds.min.x + w, right: bounds.max.x - w, top: bounds.min.y + h, bottom: bounds.max.y - h }
    }

    /// Whether the guides are usable: finite, within the format's range, and in order.
    pub fn check(&self) -> Result<(), String> {
        let v = [self.left, self.right, self.top, self.bottom];
        if !v.iter().all(|x| x.is_finite() && x.abs() <= MAX_GRID_COORD) {
            return Err(format!("9-slice guides must be numbers within ±{MAX_GRID_COORD}"));
        }
        if self.left > self.right {
            return Err("the left 9-slice guide must not be right of the right one".into());
        }
        if self.top > self.bottom {
            return Err("the top 9-slice guide must not be below the bottom one".into());
        }
        Ok(())
    }
}

/// Largest 9-slice guide coordinate accepted from files and commands.
pub const MAX_GRID_COORD: f32 = 1_000_000.0;

/// A symbol's script class: what scripts create it by, and the class it extends. Kept with
/// the document and shown, never run (ADR 0013 tier 1).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Linkage {
    /// A dotted class name (`com.example.Hero`), or an older document's linkage identifier.
    pub class: String,
    /// The class it extends, when the file names one (`flash.display.MovieClip`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub base: String,
}

impl Linkage {
    pub fn check(&self) -> Result<(), String> {
        if !actions::valid_class_name(&self.class) {
            return Err(format!("“{}” isn't a class name: letters, digits, _ and $ joined by dots, at most {} characters", self.class, actions::MAX_CLASS_CHARS));
        }
        if !self.base.is_empty() && !actions::valid_class_name(&self.base) {
            return Err(format!("“{}” isn't a class name", self.base));
        }
        Ok(())
    }
}

/// Stage settings.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stage {
    pub width: u32,
    pub height: u32,
    pub fps: f32,
    pub background: Rgba,
}

impl Default for Stage {
    fn default() -> Self {
        Stage { width: 1280, height: 720, fps: 24.0, background: Rgba::default_stage_color() }
    }
}

/// Largest stage edge accepted from files and commands.
pub const MAX_STAGE_EDGE: u32 = 16_384;

/// Last addressable frame (0-based); about 70 minutes at 24 fps.
pub const MAX_FRAME: u32 = 100_000;

/// Drops keyframes past [`MAX_FRAME`] and trims durations to it (files skip command checks).
fn clamp_frames(l: &mut Layer) {
    l.keyframes.retain(|k| k.start <= MAX_FRAME);
    for k in &mut l.keyframes {
        if k.end() > MAX_FRAME + 1 {
            Arc::make_mut(k).duration = MAX_FRAME + 1 - k.start;
        }
    }
}

/// A local scene extends a source scene without duplicating its authored layers.
/// `Scene.timeline` stores only local overlays. `resolved_timeline` is assembled
/// transiently from the source and the overlays for Stage, export and Timeline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SceneExtension {
    pub source: SceneSource,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub insertions: Vec<SceneLayerInsertion>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overrides: Vec<SceneInheritedSwitch>,
    /// Local camera and renderer settings for referenced USD symbols. Source files are untouched.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub usd_views: Vec<SceneUsdViewOverride>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SceneUsdViewOverride {
    pub symbol: SymbolId,
    pub spec: UsdHydraSpec,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub view_keys: Vec<usd_hydra::UsdViewKey>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SceneLayerInsertion {
    pub layer: LayerId,
    /// Place the local layer immediately above this inherited source layer.
    /// None places the overlay at the top of the extended scene.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<LayerId>,
    /// True when the overlay belongs below every inherited row. Older files
    /// omit this field and retain the original top-of-stack behaviour.
    #[serde(default)]
    pub after_all: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SceneInheritedSwitch {
    pub layer: LayerId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fx: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motion_blur: Option<bool>,
    /// Individual existing FX instance switches, source values untouched.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub instances: Vec<(u64, bool)>,
}


impl SceneInheritedSwitch {
    /// Override record bound to an existing inherited source layer.
    /// No fictitious LayerId is required for construction.
    pub fn new(layer: LayerId) -> Self {
        Self { layer, visible: None, fx: None, motion_blur: None, instances: Vec::new() }
    }
}

/// A scene: one part of the movie with its own main timeline. Scenes play in order.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Scene {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub presets_dir: String,
    /// Scene-level text notes, independent from every layer.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Minimum playable/exportable duration, independent of the last layer's keyed frame.
    /// Zero keeps legacy automatic length from the timeline. It never truncates keyed data.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub duration_frames: u32,
    #[serde(default)]
    pub timeline: Timeline,
    /// Optional non-destructive scene-layer inheritance. The source is either a
    /// preceding scene in this document or a named external reference.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extension: Option<SceneExtension>,
    /// Computed scene used for rendering and Timeline. Never written to disk.
    #[serde(skip)]
    pub resolved_timeline: Option<Timeline>,
    /// External source layer tree, refreshed from its referenced file.
    #[serde(skip)]
    pub inherited_source: Option<Timeline>,
    /// The scene's guides (View › Guides, ADR 0076), in stage pixels. Animate keeps guides per
    /// scene too; they show on the stage only, never in a picture or an export.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guides: Vec<Guide>,
}

fn is_zero_u32(value: &u32) -> bool { *value == 0 }

// Preview caches and external base copies must not enter history/dirty state.
impl PartialEq for Scene {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name && self.description == other.description
            && self.presets_dir == other.presets_dir && self.duration_frames == other.duration_frames && self.timeline == other.timeline
            && self.extension == other.extension && self.guides == other.guides
    }
}

impl Scene {
    pub fn new(name: impl Into<String>) -> Scene {
        Scene { name: name.into(), description: String::new(), presets_dir: String::new(), duration_frames: 0, timeline: Timeline::default(), extension: None, resolved_timeline: None, inherited_source: None, guides: Vec::new() }
    }

    /// Duration of the scene for every output: stage, player, and all export formats.
    pub fn frame_count(&self) -> u32 {
        self.resolved_timeline.as_ref().unwrap_or(&self.timeline).frame_count().max(self.duration_frames).max(1)
    }
}

/// An external source scene resolved for a linked MovieClip. Its own Timeline,
/// Native NURBS and FX remain intact; only the host's reference overrides alter
/// the in-memory copy. Never serialized into the receiving document.
#[derive(Clone, Debug)]
pub struct ResolvedSceneSource {
    pub symbol: SymbolId,
    pub document: Arc<Document>,
    pub scene: usize,
    /// Foreign USD symbol ID -> transient host USD symbol ID. Linked scene clips
    /// evaluate their original document, so live local camera/image changes must
    /// be projected into that document before rendering. Never serialized.
    pub usd_symbols: Vec<(SymbolId, SymbolId)>,
}

/// Most scenes in a document.
pub const MAX_SCENES: usize = 1_000;

/// A whole AniCraft document: a persistent (structurally shared) tree.
///
/// `clone()` is O(scenes + layers + symbols) pointer copies, which makes undo snapshots and
/// render-thread hand-off cheap, and `==` costs O(changed) because shared subtrees compare by
/// pointer. There is always at least one scene ([`Document::sanitize`] keeps it so).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(from = "DocumentFile")]
pub struct Document {
    #[serde(skip)]
    pub puppet_session_id: u64,
    /// Synthetic Stage symbol only; never persisted.
    #[serde(skip)]
    pub authoring_preview_symbol: Option<SymbolId>,
    pub stage: Stage,
    pub scenes: Vec<Arc<Scene>>,
    pub library: Vec<Arc<Symbol>>,
    /// Authored native NURBS objects owned by symbol definitions or free timeline layers.
    /// These require no extra Layer and do not change existing Bezier Shapes.
    #[serde(default, skip_serializing_if = "native_objects_are_empty")]
    pub native_objects: Arc<Vec<NativeNurbsObject>>,
    /// Project geometry routing to independent composition layer effects.
    #[serde(default, skip_serializing_if = "NativeRouting::is_empty")]
    pub native_routing: NativeRouting,
    /// Resolved artwork for external symbol instances (session-only; never saved).
    #[serde(skip)]
    pub resolved_symbols: Vec<Arc<Symbol>>,
    /// Transient bitmaps referenced by resolved external symbols.
    #[serde(skip)]
    pub resolved_bitmaps: Vec<Arc<Bitmap>>,
    /// Source documents for linked scene MovieClips. Rendered at the source's
    /// native resolution with its own complete per-layer FX and native curves.
    #[serde(skip)]
    pub resolved_scene_sources: Vec<ResolvedSceneSource>,
    /// Linked Native NURBS owned by inherited external layers; never saved.
    #[serde(skip)]
    pub resolved_native_objects: Vec<NativeNurbsObject>,
    /// External libraries and scenes; kept by namespace and source file.
    #[serde(default, skip_serializing_if = "references_is_empty")]
    pub references: References,
    /// Non-linear editing timeline (independent from the sequential scene player).
    #[serde(default, skip_serializing_if = "sequence_is_empty")]
    pub sequence: Sequence,
    /// Images, shown through [`Paint::Bitmap`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bitmaps: Vec<Arc<Bitmap>>,
    /// Sounds in the library, placed on keyframes through [`FrameSound`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sounds: Vec<Arc<Sound>>,
    /// The Library's folders and which folder each item is in (ADR 0050).
    #[serde(default, skip_serializing_if = "library_tree_is_empty")]
    pub library_tree: Arc<LibraryTree>,
    /// The class scripts run the main timeline as (Animate's "document class"), kept as text
    /// (ADR 0013 tier 1); empty when there is none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub document_class: String,
    /// Script-owned JSON metadata; saved with the AniCraft document.
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub user_metadata: serde_json::Value,
    /// File › Publish Settings: the formats Publish writes and their options (ADR 0060).
    #[serde(default, skip_serializing_if = "publish_is_default")]
    pub publish: Arc<publish::PublishProfile>,
    /// The Swatches panel's colours and gradients (ADR 0078). A file without them opens with
    /// the default set, which is written only once changed.
    #[serde(default = "default_swatches", skip_serializing_if = "swatches_are_default")]
    pub swatches: Arc<Vec<Swatch>>,
    /// How the grid and the guides look (ADR 0076).
    #[serde(default, skip_serializing_if = "aids_is_default")]
    pub aids: Arc<Aids>,
    /// Eases the artist saved by name (ADR 0081), offered with the presets.
    #[serde(default, skip_serializing_if = "eases_is_empty")]
    pub eases: Arc<Vec<SavedEase>>,
    /// Data tables and what they drive (ADR 0118). Left out of a file that has none.
    #[serde(default, skip_serializing_if = "data_is_empty")]
    pub data: Arc<DataSet>,
    /// Next free id for layers, elements and symbols.
    pub next_id: u64,
}

fn native_objects_are_empty(objects: &Arc<Vec<NativeNurbsObject>>) -> bool { objects.is_empty() }

fn references_is_empty(refs: &References) -> bool { refs.symbol_libraries.is_empty() && refs.scenes.is_empty() && refs.linked_symbols.is_empty() && refs.scene_visibility.is_empty() && refs.scene_motion_blur.is_empty() && refs.scene_fx.is_empty() && refs.scene_blur.is_empty() }

fn sequence_is_empty(sequence: &Sequence) -> bool { sequence.name.is_empty() && sequence.clips.is_empty() }

fn default_swatches() -> Arc<Vec<Swatch>> {
    Arc::new(swatch::default_set())
}

fn swatches_are_default(v: &Arc<Vec<Swatch>>) -> bool {
    swatch::is_default_set(v)
}

/// What a document file may hold: `scenes`, or (files before scenes) a single `timeline`.
#[derive(Deserialize)]
struct DocumentFile {
    #[serde(default)]
    stage: Stage,
    #[serde(default)]
    scenes: Vec<Arc<Scene>>,
    #[serde(default)]
    timeline: Option<Timeline>,
    #[serde(default)]
    library: Vec<Arc<Symbol>>,
    #[serde(default)]
    native_objects: Arc<Vec<NativeNurbsObject>>,
    #[serde(default)]
    native_routing: NativeRouting,
    #[serde(default)]
    references: References,
    #[serde(default)]
    sequence: Sequence,
    #[serde(default)]
    bitmaps: Vec<Arc<Bitmap>>,
    #[serde(default)]
    sounds: Vec<Arc<Sound>>,
    #[serde(default)]
    library_tree: Arc<LibraryTree>,
    #[serde(default)]
    document_class: String,
    #[serde(default)]
    user_metadata: serde_json::Value,
    #[serde(default)]
    publish: Arc<publish::PublishProfile>,
    #[serde(default = "default_swatches")]
    swatches: Arc<Vec<Swatch>>,
    #[serde(default)]
    aids: Arc<Aids>,
    #[serde(default)]
    eases: Arc<Vec<SavedEase>>,
    #[serde(default)]
    data: Arc<DataSet>,
    #[serde(default = "first_id")]
    next_id: u64,
}

impl From<DocumentFile> for Document {
    fn from(f: DocumentFile) -> Document {
        let mut scenes = f.scenes;
        if let Some(tl) = f.timeline {
            scenes.insert(0, Arc::new(Scene { name: "Scene 1".into(), description: String::new(), presets_dir: String::new(), duration_frames: 0, timeline: tl, extension: None, resolved_timeline: None, inherited_source: None, guides: Vec::new() }));
        }
        Document { puppet_session_id: new_puppet_session_id(), authoring_preview_symbol: None, stage: f.stage, scenes, library: f.library, native_objects: f.native_objects, native_routing: f.native_routing, resolved_symbols: Vec::new(), resolved_bitmaps: Vec::new(), resolved_scene_sources: Vec::new(), resolved_native_objects: Vec::new(), references: f.references, sequence: f.sequence, bitmaps: f.bitmaps, sounds: f.sounds, library_tree: f.library_tree, document_class: f.document_class, user_metadata: f.user_metadata, publish: f.publish, aids: f.aids, swatches: f.swatches, eases: f.eases, data: f.data, next_id: f.next_id }
    }
}

fn first_id() -> u64 {
    1
}

fn library_tree_is_empty(t: &Arc<LibraryTree>) -> bool {
    t.is_empty()
}

fn data_is_empty(d: &Arc<DataSet>) -> bool {
    d.is_empty()
}

fn eases_is_empty(e: &Arc<Vec<SavedEase>>) -> bool {
    e.is_empty()
}

fn aids_is_default(a: &Arc<Aids>) -> bool {
    a.is_default()
}

fn publish_is_default(p: &Arc<publish::PublishProfile>) -> bool {
    p.is_default()
}

/// What `timeline(i)` returns for a scene that does not exist (never for a sanitized document).
static NO_TIMELINE: Timeline = Timeline { layers: Vec::new() };

impl PartialEq for Document {
    fn eq(&self, o: &Document) -> bool {
        // Every field is named, so a new one cannot be left out (as in `Shape::eq`).
        let Document { puppet_session_id: _, authoring_preview_symbol: _, stage, scenes, library, native_objects, native_routing, resolved_symbols: _, resolved_bitmaps: _, resolved_scene_sources: _, resolved_native_objects: _, references, sequence, user_metadata, bitmaps, sounds, library_tree, document_class, publish, swatches, aids, eases, data, next_id } = self;
        *stage == o.stage && arc_eq(native_objects, &o.native_objects) && *native_routing == o.native_routing && *references == o.references && *sequence == o.sequence && *user_metadata == o.user_metadata && *next_id == o.next_id && *document_class == o.document_class && arcs_eq(scenes, &o.scenes) && arcs_eq(library, &o.library) && arcs_eq(bitmaps, &o.bitmaps) && arcs_eq(sounds, &o.sounds) && arc_eq(library_tree, &o.library_tree) && arc_eq(publish, &o.publish) && arc_eq(aids, &o.aids) && arc_eq(swatches, &o.swatches) && arc_eq(eases, &o.eases) && arc_eq(data, &o.data)
    }
}

fn new_puppet_session_id() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl Default for Document {
    fn default() -> Self {
        let mut d = Document { puppet_session_id: new_puppet_session_id(), authoring_preview_symbol: None, stage: Stage::default(), scenes: vec![Arc::new(Scene::new("Scene 1"))], library: Vec::new(), native_objects: Arc::default(), native_routing: NativeRouting::default(), resolved_symbols: Vec::new(), resolved_bitmaps: Vec::new(), resolved_scene_sources: Vec::new(), resolved_native_objects: Vec::new(), references: References::default(), sequence: Sequence::default(), bitmaps: Vec::new(), sounds: Vec::new(), library_tree: Arc::default(), document_class: String::new(), user_metadata: serde_json::Value::Null, publish: Arc::default(), aids: Arc::default(), swatches: default_swatches(), eases: Arc::default(), data: Arc::default(), next_id: 1 };
        let id = LayerId(d.alloc_id());
        d.timeline_mut(0).layers.push(Arc::new(Layer::new(id, "Layer 1")));
        d
    }
}

impl Document {
    /// A fresh id, unique within this document.
    pub fn alloc_id(&mut self) -> u64 {
        let id = self.next_id.max(1);
        self.next_id = id.saturating_add(1);
        id
    }
    pub fn bitmap(&self, id: BitmapId) -> Option<&Bitmap> {
        self.bitmaps.iter().chain(self.resolved_bitmaps.iter()).find(|b| b.id == id).map(|b| &**b)
            .or_else(|| self.library.iter().chain(self.resolved_symbols.iter())
                .filter_map(|sym|sym.usd.as_ref().and_then(|hydra|hydra.embedded_image.as_ref()))
                .find(|bitmap|bitmap.id==id))
    }
    pub fn sound(&self, id: SoundId) -> Option<&Sound> {
        self.sounds.iter().find(|s| s.id == id).map(|s| &**s)
    }
    pub fn symbol(&self, id: SymbolId) -> Option<&Symbol> {
        self.library.iter().chain(self.resolved_symbols.iter()).find(|s| s.id == id).map(|s| &**s)
    }
    /// Scene `i`'s main timeline (an empty one when there is no such scene).
    pub fn timeline(&self, i: usize) -> &Timeline {
        self.scenes.get(i).map_or(&NO_TIMELINE, |s| s.resolved_timeline.as_ref().unwrap_or(&s.timeline))
    }
    /// Find the evaluated timeline for an FX layer, including inherited layers
    /// that exist only in a scene's transient resolved timeline. Do not include
    /// them in `timelines()`: that iterator is also used by editing commands.
    pub fn fx_evaluation_timeline(&self, layer: LayerId) -> Option<&Timeline> {
        // FX may execute on inherited external layers and on virtual linked symbols.
        // Neither appears in the authored-timeline iterator used by editing commands.
        let mut timelines: Vec<&Timeline> = self.scenes.iter()
            .map(|scene| scene.resolved_timeline.as_ref().unwrap_or(&scene.timeline))
            .chain(self.library.iter().chain(self.resolved_symbols.iter()).map(|symbol| &symbol.timeline))
            .chain(self.resolved_scene_sources.iter().map(|source| source.document.timeline(source.scene)))
            .collect();
        let roots = timelines.clone();
        for timeline in roots { group_timelines(timeline, 0, &mut timelines); }
        timelines.into_iter().find(|timeline| timeline.layer(layer).is_some())
    }
    /// Authored and transient linked native curves as one read-only evaluation stream.
    pub fn native_objects_iter(&self) -> impl Iterator<Item = &NativeNurbsObject> {
        self.native_objects.iter().chain(self.resolved_native_objects.iter())
    }
    /// Assemble every extended scene. Local scenes must extend earlier local
    /// scenes, which prevents cycles and makes propagation deterministic.
    pub fn rebuild_scene_extensions(&mut self) {
        for index in 0..self.scenes.len() {
            let extension = self.scenes[index].extension.clone();
            let Some(extension) = extension else { continue };
            let base = match &extension.source {
                SceneSource::Local { scene } if *scene < index => Some(self.timeline(*scene).clone()),
                SceneSource::Referenced { .. } => self.scenes[index].inherited_source.clone(),
                _ => None,
            };
            let merged = base.map(|base| {
                let own = &self.scenes[index].timeline;
                let mut layers = Vec::with_capacity(base.layers.len() + own.layers.len());
                let mut placed = std::collections::BTreeSet::new();
                // Unanchored overlays are always above all base layers.
                for local in &own.layers {
                    // A locally editable Effectors shadow retains its inherited ID and
                    // occupies the original layer's position, never a top overlay slot.
                    if base.layer(local.id).is_some() { continue; }
                    if !extension.insertions.iter().any(|entry| entry.layer == local.id && (entry.before.is_some() || entry.after_all)) {
                        layers.push(local.clone());
                        placed.insert(local.id);
                    }
                }
                for inherited in &base.layers {
                    for local in &own.layers {
                        if !placed.contains(&local.id) && extension.insertions.iter().any(|entry| entry.layer == local.id && entry.before == Some(inherited.id)) {
                            layers.push(local.clone());
                            placed.insert(local.id);
                        }
                    }
                    let mut copy = own.layer(inherited.id).cloned().unwrap_or_else(|| (**inherited).clone());
                    // Locally shadowed Effectors can be edited without mutating the source.
                    let effector_shadow = own.layer(inherited.id).is_some_and(|layer| layer.editor_only);
                    // An inherited layer can be selected but never modified/deleted
                    // through the normal local-layer editor commands.
                    copy.locked = !effector_shadow;
                    if let Some(choice) = extension.overrides.iter().find(|item| item.layer == inherited.id) {
                        if let Some(value) = choice.visible { copy.visible = value; }
                        if let Some(value) = choice.motion_blur { copy.motion_blur.enabled = value; }
                        if let Some(value) = choice.fx {
                            for fx in &mut copy.fx_stack { fx.enabled = value && fx.enabled; }
                        }
                        for (id, enabled) in &choice.instances {
                            if let Some(fx) = copy.fx_stack.iter_mut().find(|fx| fx.instance_id == *id) { fx.enabled = *enabled; }
                        }
                    }
                    layers.push(Arc::new(copy));
                    placed.insert(inherited.id);
                }
                for local in &own.layers {
                    if !placed.contains(&local.id) { layers.push(local.clone()); }
                }
                Timeline { layers }
            });
            Arc::make_mut(&mut self.scenes[index]).resolved_timeline = merged;
        }
    }
    /// Scene `i`'s main timeline, copy-on-write; the last scene when `i` is out of range (and a
    /// first scene is created if there is none).
    pub fn timeline_mut(&mut self, i: usize) -> &mut Timeline {
        if self.scenes.is_empty() {
            self.scenes.push(Arc::new(Scene::new("Scene 1")));
        }
        // In range: the list is non-empty and `i` is clamped to its last index.
        let i = i.min(self.scenes.len() - 1);
        &mut Arc::make_mut(&mut self.scenes[i]).timeline
    }
    /// The whole movie's length: every scene, one after the other.
    pub fn frame_count(&self) -> u32 {
        self.scenes.iter().map(|s| s.frame_count()).fold(0u32, u32::saturating_add).max(1)
    }
    /// Which scene a movie frame falls in, and the frame within that scene.
    pub fn locate(&self, movie_frame: u32) -> (usize, u32) {
        let mut f = movie_frame;
        for (i, s) in self.scenes.iter().enumerate() {
            let n = s.frame_count();
            if f < n {
                return (i, f);
            }
            f -= n;
        }
        // Do not clamp away post-visibility at the end of the last scene. Explicit
        // requests for later frames must reach the layer evaluator unchanged.
        let last = self.scenes.len().saturating_sub(1);
        let last_duration = self.scenes.get(last).map_or(0, |s| s.frame_count());
        (last, f.saturating_add(last_duration))
    }
    /// The movie frame where scene `i` starts.
    pub fn scene_start(&self, i: usize) -> u32 {
        self.scenes.iter().take(i).map(|s| s.frame_count()).fold(0u32, u32::saturating_add)
    }
    /// Every timeline: the scenes', then the library symbols', then the groups' inside them (ADR
    /// 0073), so whatever walks every timeline (Library uses, sounds, paths) sees inside groups.
    pub fn timelines(&self) -> impl Iterator<Item = &Timeline> {
        let top: Vec<&Timeline> = self.scenes.iter().map(|s| &s.timeline).chain(self.library.iter().map(|s| &s.timeline)).collect();
        let mut all = top.clone();
        for tl in top {
            group_timelines(tl, 0, &mut all);
        }
        all.into_iter()
    }
    /// Whether any armature of the document is mixed (ADR 0098): instances and shapes in one
    /// armature, or several shapes with bones. Such a document is written as format version 4,
    /// which earlier builds refuse by its number; every other document is written as before.
    pub fn has_mixed_armatures(&self) -> bool {
        self.timelines().flat_map(|tl| &tl.layers).any(|l| l.kind == LayerKind::Armature && l.keyframes.iter().any(|k|l.bone_data_at(k.start).is_some_and(|a|a.is_mixed())))
    }
    /// An instance name belongs to the stable ElementId, never to a keyframe.
    /// Update all authored copies without changing their individual transforms or poses.
    /// Also works for symbol timelines and instances nested inside groups.
    pub fn set_element_name(&mut self, id: ElementId, name: &str) -> usize {
        let names = std::collections::HashMap::from([(id, name.to_owned())]);
        let mut changed = 0;
        for scene in &mut self.scenes {
            changed += replace_element_names(&mut Arc::make_mut(scene).timeline, &names, 0);
        }
        for symbol in &mut self.library {
            changed += replace_element_names(&mut Arc::make_mut(symbol).timeline, &names, 0);
        }
        changed
    }

    /// Repair older documents where the same instance was renamed on only one
    /// keyframe. The earliest nonempty authored name becomes the canonical name.
    pub fn unify_element_names(&mut self) {
        let mut names: std::collections::HashMap<ElementId, String> = std::collections::HashMap::new();
        for tl in self.timelines() {
            for layer in &tl.layers {
                for key in &layer.keyframes {
                    for element in &key.elements {
                        if !element.name.is_empty() {
                            names.entry(element.id).or_insert_with(|| element.name.clone());
                        }
                    }
                }
            }
        }
        for scene in &mut self.scenes {
            replace_element_names(&mut Arc::make_mut(scene).timeline, &names, 0);
        }
        for symbol in &mut self.library {
            replace_element_names(&mut Arc::make_mut(symbol).timeline, &names, 0);
        }
    }

    /// Repairs a loaded document: ids, sizes and keyframe order.
    pub fn sanitize(&mut self) {
        let s = &mut self.stage;
        s.width = s.width.clamp(1, MAX_STAGE_EDGE);
        s.height = s.height.clamp(1, MAX_STAGE_EDGE);
        if !s.fps.is_finite() || s.fps <= 0.0 {
            s.fps = 24.0;
        }
        s.fps = s.fps.clamp(1.0, 240.0);
        s.background = s.background.sanitized();
        let aids = self.aids.sanitized();
        if aids != *self.aids {
            self.aids = Arc::new(aids);
        }
        let eases = easing::sanitized_eases(&self.eases);
        if eases != *self.eases {
            self.eases = Arc::new(eases);
        }
        let mut max_id = 0u64;
        let scan = |l: &Layer, max_id: &mut u64| {
            *max_id = (*max_id).max(l.id.0).max(l.video.as_ref().map_or(0, |v| v.id.0));
            for b in l.armature.iter().flat_map(|a| &a.bones).chain(l.layer_rig.iter().flat_map(|r| &r.0.bones )).chain(l.keyframes.iter().filter_map(|k|k.skeleton()).flat_map(|a|&a.bones)) {
                // A shape armature's joint nodes take ids from the same counter (ADR 0071).
                *max_id = (*max_id).max(b.id.0).max(b.child.0).max(b.parent.0);
            }
            for k in &l.keyframes {
                for e in &k.elements {
                    *max_id = (*max_id).max(e.id.0);
                    // Warp pins take ids from the same counter (ADR 0079).
                    if let ElementKind::Shape(s) = &e.kind {
                        for p in s.warp.iter().flat_map(|w| &w.pins) {
                            *max_id = (*max_id).max(p.id.0);
                        }
                    }
                }
            }
        };
        if self.scenes.is_empty() {
            self.scenes.push(Arc::new(Scene::new("Scene 1")));
        }
        self.scenes.truncate(MAX_SCENES);
        for (i, scene) in self.scenes.iter_mut().enumerate() {
            if scene.name.trim().is_empty() || scene.name.len() > 256 {
                Arc::make_mut(scene).name = format!("Scene {}", i + 1);
            }
            if scene.guides.len() > MAX_GUIDES || scene.guides.iter().any(|g| !(g.at.is_finite() && g.at.abs() <= GUIDE_REACH)) {
                aids::sanitize_guides(&mut Arc::make_mut(scene).guides);
            }
            let is_extended_scene = scene.extension.is_some();
            let tl = &mut Arc::make_mut(scene).timeline;
            for l in &mut tl.layers {
                clamp_frames(Arc::make_mut(l));
                Arc::make_mut(l).normalize();
                sanitize_scripts(l);
                sanitize_depth(l);
                sanitize_armature(l);
                sanitize_warps(l);
                sanitize_video(l);
                scan(l, &mut max_id);
                sanitize_groups(l, 0, &mut max_id);
            }
            // A local Effectors shadow can reference a Bones layer supplied by the
            // extended source. That parent is intentionally absent from this authored
            // overlay timeline, so the ordinary repair pass must not erase its link.
            let inherited_effector_parents: Vec<_> = if is_extended_scene {
                tl.layers.iter().filter(|layer| layer.editor_only).filter_map(|layer| layer.parent.map(|parent| (layer.id, parent))).collect()
            } else { Vec::new() };
            tl.repair_masks();
            for (id, parent) in inherited_effector_parents {
                if let Some(layer) = tl.layer_mut(id) { layer.parent = Some(parent); }
            }
        }
        // Script class names are text nothing runs yet; ones that aren't names are dropped.
        if !self.document_class.is_empty() && !actions::valid_class_name(&self.document_class) {
            self.document_class.clear();
        }
        // Swatches that can't be repaired are dropped; at most MAX_SWATCHES are kept.
        let swatches: Vec<Swatch> = self.swatches.iter().filter_map(Swatch::sanitized).take(MAX_SWATCHES).collect();
        if swatches != *self.swatches {
            self.swatches = Arc::new(swatches);
        }
        let mut publish = (*self.publish).clone();
        publish.sanitize();
        if publish != *self.publish {
            self.publish = Arc::new(publish);
        }
        // Migrate R136–R138 USD caches from visible Library bitmaps into their owning USD
        // symbols. Old orphaned render results are removed, but images used by ordinary
        // Shapes remain normal Library assets.
        let legacy_usd_bitmaps: std::collections::HashMap<BitmapId,Bitmap> = self.bitmaps.iter()
            .filter(|b|b.name=="USD render").map(|b|(b.id,(**b).clone())).collect();
        for sym in &mut self.library {
            if sym.usd.as_ref().is_some_and(|u|u.embedded_image.is_none()) {
                let old_id=sym.timeline.layers.first().and_then(|l|l.keyframes.first())
                    .and_then(|k|k.elements.first()).and_then(|e|match &e.kind {
                        ElementKind::Shape(shape)=>match &shape.fill {Some(Paint::Bitmap{bitmap,..})=>Some(*bitmap),_=>None},
                        _=>None,
                    });
                if let Some(image)=old_id.and_then(|id|legacy_usd_bitmaps.get(&id)) {
                    if let Some(hydra)=&mut Arc::make_mut(sym).usd {hydra.embedded_image=Some(image.clone());}
                }
            }
        }
        let mut normal_bitmap_uses=std::collections::HashSet::new();
        for scene in &self.scenes {
            crate::library::visit_refs(&scene.timeline,|item|if let crate::library::LibraryItem::Bitmap(id)=item {normal_bitmap_uses.insert(id);});
        }
        for sym in self.library.iter().filter(|sym|sym.usd.is_none()) {
            crate::library::visit_refs(&sym.timeline,|item|if let crate::library::LibraryItem::Bitmap(id)=item {normal_bitmap_uses.insert(id);});
        }
        for object in self.native_objects.iter() {
            normal_bitmap_uses.extend(object.region_bitmap_ids().map(BitmapId));
        }
        self.bitmaps.retain(|b| b.name!="USD render" || normal_bitmap_uses.contains(&b.id));
        for sym in &mut self.library {
            max_id = max_id.max(sym.id.0);
            if let Some(image)=sym.usd.as_ref().and_then(|u|u.embedded_image.as_ref()) {max_id=max_id.max(image.id.0);}
            if let Some(hydra)=&mut Arc::make_mut(sym).usd {
                hydra.view_keys.sort_by_key(|key|key.at);
                hydra.view_keys.dedup_by_key(|key|key.at);
                hydra.view_keys.truncate(10000);
            }
            if sym.linkage.as_ref().is_some_and(|l| l.check().is_err()) {
                Arc::make_mut(sym).linkage = None;
            }
            // 9-slice guides that aren't usable are dropped: the symbol scales as a whole.
            if sym.scale_grid.as_ref().is_some_and(|g| g.check().is_err()) {
                Arc::make_mut(sym).scale_grid = None;
            }
            // Kept guides (ADR 0057) only while 9-slice is off, and only usable ones.
            if sym.scale_grid_kept.as_ref().is_some_and(|g| sym.scale_grid.is_some() || g.check().is_err()) {
                Arc::make_mut(sym).scale_grid_kept = None;
            }
            let tl = &mut Arc::make_mut(sym).timeline;
            for l in &mut tl.layers {
                clamp_frames(Arc::make_mut(l));
                Arc::make_mut(l).normalize();
                sanitize_scripts(l);
                // Only a scene has a camera; a symbol's camera layer is kept as a normal layer.
                if l.kind == LayerKind::Camera {
                    Arc::make_mut(l).kind = LayerKind::Normal;
                }
                sanitize_depth(l);
                sanitize_armature(l);
                sanitize_warps(l);
                sanitize_video(l);
                scan(l, &mut max_id);
                sanitize_groups(l, 0, &mut max_id);
            }
            tl.repair_masks();
        }
        for object in self.native_objects.iter() {
            max_id = max_id.max(object.id);
        }
        for b in &self.bitmaps {
            max_id = max_id.max(b.id.0);
        }
        for s in &self.sounds {
            max_id = max_id.max(s.id.0);
        }
        self.sanitize_library_tree(&mut max_id);
        // Sequence clips share the same stable ID allocator as document elements.
        for clip in &self.sequence.clips { max_id = max_id.max(clip.id); }
        for binding in &self.references.linked_symbols { max_id = max_id.max(binding.id.0); }
        self.sanitize_data(&mut max_id);
        // Keyframed element.name was permitted in older releases; collapse it
        // to one identity-scoped name on load. Geometry and animation are untouched.
        self.unify_element_names();
        self.next_id = self.next_id.max(max_id.saturating_add(1));
    }
}

/// A reference video (ADR 0116) a file can't mean is repaired, or dropped. Touches only what
/// needs it.
fn sanitize_video(layer: &mut Arc<Layer>) {
    let Some(v) = &layer.video else { return };
    let fixed = v.sanitized();
    if fixed.as_ref() != Some(&**v) {
        Arc::make_mut(layer).video = fixed.map(Arc::new);
    }
}

/// Synchronizes instance names across authored frames, including group contents.
/// Only instances with a changed name are unshared via Arc::make_mut.
fn replace_element_names(tl: &mut Timeline, names: &std::collections::HashMap<ElementId, String>, depth: usize) -> usize {
    if depth > MAX_GROUP_DEPTH || names.is_empty() { return 0; }
    let mut changed = 0;
    for layer in &mut tl.layers {
        if !layer.keyframes.iter().any(|k| k.elements.iter().any(|e| names.get(&e.id).is_some_and(|name| name != &e.name) || matches!(e.kind, ElementKind::Group { .. }))) { continue; }
        for key in &mut Arc::make_mut(layer).keyframes {
            if !key.elements.iter().any(|e| names.get(&e.id).is_some_and(|name| name != &e.name) || matches!(e.kind, ElementKind::Group { .. })) { continue; }
            for element in &mut Arc::make_mut(key).elements {
                let rename = names.get(&element.id).filter(|name| *name != &element.name);
                if rename.is_none() && !matches!(element.kind, ElementKind::Group { .. }) { continue; }
                let element = Arc::make_mut(element);
                if let Some(name) = rename { element.name.clone_from(name); changed += 1; }
                if let ElementKind::Group { members } = &mut element.kind {
                    changed += replace_element_names(members, names, depth + 1);
                }
            }
        }
    }
    changed
}

/// The members' timelines of every group on `tl`'s keyframes, and of the groups inside them, in
/// order, up to [`MAX_GROUP_DEPTH`] deep.
fn group_timelines<'a>(tl: &'a Timeline, depth: usize, out: &mut Vec<&'a Timeline>) {
    if depth >= MAX_GROUP_DEPTH {
        return;
    }
    for e in tl.layers.iter().flat_map(|l| l.keyframes.iter()).flat_map(|k| k.elements.iter()) {
        if let ElementKind::Group { members } = &e.kind {
            out.push(members);
            group_timelines(members, depth + 1, out);
        }
    }
}

/// Repairs the groups on a loaded layer (ADR 0073), however deep: each group's members are one
/// frame of normal layers (a camera or armature layer inside one becomes a normal layer), every
/// layer at least one keyframe at frame 0, and groups past [`MAX_GROUP_DEPTH`] are dropped. Ids
/// inside count towards `max_id`. Touches only what needs it.
fn sanitize_groups(layer: &mut Arc<Layer>, depth: usize, max_id: &mut u64) {
    let has_groups = layer.keyframes.iter().any(|k| k.elements.iter().any(|e| matches!(e.kind, ElementKind::Group { .. })));
    if !has_groups {
        return;
    }
    let l = Arc::make_mut(layer);
    for k in &mut l.keyframes {
        if !k.elements.iter().any(|e| matches!(e.kind, ElementKind::Group { .. })) {
            continue;
        }
        let k = Arc::make_mut(k);
        if depth >= MAX_GROUP_DEPTH {
            k.elements.retain(|e| !matches!(e.kind, ElementKind::Group { .. }));
            continue;
        }
        for e in &mut k.elements {
            if !matches!(e.kind, ElementKind::Group { .. }) {
                continue;
            }
            let ElementKind::Group { members } = &mut Arc::make_mut(e).kind else { continue };
            for gl in &mut members.layers {
                *max_id = (*max_id).max(gl.id.0);
                let bad_kind = matches!(gl.kind, LayerKind::Camera | LayerKind::Armature | LayerKind::Folder);
                let bad_frames = gl.keyframes.len() != 1 || gl.keyframes.first().is_some_and(|k| k.start != 0 || k.duration != 1 || k.tween.is_some() || k.motion.is_some());
                if bad_kind || bad_frames {
                    let g = Arc::make_mut(gl);
                    if bad_kind {
                        g.kind = LayerKind::Normal;
                        g.armature = None;
                        g.layer_rig = None;
                    }
                    if bad_frames {
                        // The frame a group shows (its first), as its only one.
                        let mut first = g.keyframes.iter().find(|k| k.start == 0).map_or_else(|| Keyframe::new(0, 1), |k| (**k).clone());
                        first.duration = 1;
                        first.tween = None;
                        first.motion = None;
                        g.keyframes = vec![Arc::new(first)];
                    }
                }
                for ge in gl.keyframes.iter().flat_map(|k| k.elements.iter()) {
                    *max_id = (*max_id).max(ge.id.0);
                }
                sanitize_groups(gl, depth + 1, max_id);
            }
            members.repair_masks();
        }
    }
}

/// Repairs the warps on a loaded layer's shapes (ADR 0079): a warp with nothing usable left
/// goes (the shape keeps the outline it shows), and hostile pins are dropped. Touches only what
/// needs it.
fn sanitize_warps(layer: &mut Arc<Layer>) {
    let bad = |e: &Element| match &e.kind {
        ElementKind::Shape(Shape { warp: Some(w), .. }) => {
            let mut x = (**w).clone();
            !x.sanitize() || x != **w
        }
        _ => false,
    };
    if !layer.keyframes.iter().any(|k| k.elements.iter().any(|e| bad(e))) {
        return;
    }
    for k in &mut Arc::make_mut(layer).keyframes {
        if !k.elements.iter().any(|e| bad(e)) {
            continue;
        }
        for e in &mut Arc::make_mut(k).elements {
            if !bad(e) {
                continue;
            }
            if let ElementKind::Shape(s) = &mut Arc::make_mut(e).kind
                && let Some(w) = &s.warp
            {
                let mut x = (**w).clone();
                s.warp = x.sanitize().then(|| Arc::new(x));
            }
        }
    }
}

/// Keeps a loaded layer's depth and depth keys finite and in range (touching it only if they
/// aren't).
fn sanitize_depth(layer: &mut Arc<Layer>) {
    let d = camera::clamp_depth(layer.depth);
    if d.to_bits() != layer.depth.to_bits() {
        Arc::make_mut(layer).depth = d;
    }
    if !layer.depth_keys_clean() {
        Arc::make_mut(layer).sanitize_depth_keys();
    }
}

/// Repairs a loaded layer's armature (ADR 0043): only an armature layer has one, its bones are
/// sane and ordered, and its keyframes' poses are finite. Touches only what needs it.
fn sanitize_armature(layer: &mut Arc<Layer>) {
    let is_armature = layer.kind == LayerKind::Armature;
    // (A pose on another layer's keyframe, pasted from an armature, is kept and plays no part.)
    if !is_armature {
        if layer.armature.is_some() || layer.layer_rig.is_some() || layer.keyframes.iter().any(|key| key.armature.is_some() || key.layer_rig.is_some()) {
            let changed = Arc::make_mut(layer);
            changed.armature = None;
            changed.layer_rig = None;
            for key in &mut changed.keyframes {
                let key = Arc::make_mut(key);
                key.armature = None;
                key.layer_rig = None;
            }
        }
        return;
    }
    // Older versions (R109-R119) saved layer-wide bones in `armature`.
    // Migrate only bones explicitly tagged layer_joint. Older Shape/Symbol
    // armatures retain the original field and format without conversion.
    if layer.layer_rig.is_none() && layer.armature.as_deref().is_some_and(|a| a.is_layer_rig() && a.bones.iter().all(|b| b.layer_joint)) {
        let layer = Arc::make_mut(layer);
        if let Some(old) = layer.armature.take() {
            layer.layer_rig = Some(Arc::new(LayerRig((*old).clone())));
        }
    }
    if let Some(a) = &layer.layer_rig {
        let mut fixed = (**a).clone();
        fixed.0.sanitize();
        if *a.as_ref() != fixed { Arc::make_mut(layer).layer_rig = Some(Arc::new(fixed)); }
    }
    if let Some(a) = &layer.armature {
        let mut fixed = (**a).clone();
        if fixed.sanitize() {
            Arc::make_mut(layer).armature = Some(Arc::new(fixed));
        }
    }
    // Upgrade old layer-wide data into an independent snapshot on every key.
    // The compatibility fields remain readable by old code, but R339 readers
    // and editors always prefer the key-local copy.
    let legacy_armature = layer.armature.clone();
    let legacy_rig = layer.layer_rig.clone();
    if layer.keyframes.iter().any(|key| key.armature.is_none() && key.layer_rig.is_none()) {
        for key in &mut Arc::make_mut(layer).keyframes {
            let key = Arc::make_mut(key);
            if key.armature.is_none() && key.layer_rig.is_none() {
                key.armature = legacy_armature.clone();
                key.layer_rig = legacy_rig.clone();
            }
        }
    }
    if !layer.keyframes.is_empty() {
        let l = Arc::make_mut(layer);
        l.armature = None;
        l.layer_rig = None;
    }
    for key in &mut Arc::make_mut(layer).keyframes {
        let key = Arc::make_mut(key);
        if let Some(rig) = &key.layer_rig {
            let mut fixed = (**rig).clone();
            fixed.0.sanitize();
            if *rig.as_ref() != fixed { key.layer_rig = Some(Arc::new(fixed)); }
        }
        if let Some(arm) = &key.armature {
            let mut fixed = (**arm).clone();
            if fixed.sanitize() { key.armature = Some(Arc::new(fixed)); }
        }
    }
    let bad = |k: &Keyframe| {
        let mut p = k.pose.clone();
        p.sanitize()
    };
    if layer.keyframes.iter().any(|k| bad(k)) {
        for k in &mut Arc::make_mut(layer).keyframes {
            if bad(k) {
                Arc::make_mut(k).pose.sanitize();
            }
        }
    }
}

/// Repairs a loaded layer's frame scripts and instance event handlers (ADR 0024). Touches (and
/// so un-shares) only keyframes that need it.
fn sanitize_scripts(layer: &mut Arc<Layer>) {
    let bad_script = |k: &Keyframe| k.script.as_ref().is_some_and(FrameScript::needs_repair);
    let bad_events = |e: &Element| match &e.kind {
        ElementKind::Symbol { events, .. } => {
            events.len() > actions::MAX_HANDLERS || events.iter().enumerate().any(|(i, h)| events.iter().take(i).any(|o| o.event == h.event) || actions::check_actions(&h.actions).is_err())
        }
        _ => false,
    };
    if !layer.keyframes.iter().any(|k| bad_script(k) || k.elements.iter().any(|e| bad_events(e))) {
        return;
    }
    let l = Arc::make_mut(layer);
    for k in &mut l.keyframes {
        if !(bad_script(k) || k.elements.iter().any(|e| bad_events(e))) {
            continue;
        }
        let k = Arc::make_mut(k);
        if k.script.as_mut().is_some_and(|s| !s.sanitize()) {
            k.script = None;
        }
        for e in k.elements.iter_mut().filter(|e| bad_events(e)) {
            if let ElementKind::Symbol { events, .. } = &mut Arc::make_mut(e).kind {
                actions::sanitize_handlers(events);
            }
        }
    }
}

#[cfg(test)]
#[path = "gradient_tests.rs"]
mod gradient_tests;

#[cfg(test)]
#[path = "camera_tests.rs"]
mod camera_tests;

#[cfg(test)]
#[path = "parenting_tests.rs"]
mod parenting_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merged_document_fields_roundtrip_together() -> Result<(), serde_json::Error> {
        let mut doc = sample::demo();
        doc.sequence.name = "Edit".into();
        doc.references.linked_symbols.push(LinkedSymbol { id: SymbolId(9000), namespace: "ext".into(), symbol: "Ball".into(), folder: String::new(), source_kind: Default::default(), scene: None });
        doc.user_metadata = serde_json::json!({"pipeline": "test"});
        Arc::make_mut(&mut doc.data).tables.push(Arc::new(DataTable::new(DataId(9001), "Table", vec![DataColumn { name: "X".into(), values: vec![Some(2.0)] }], None)));
        let layer = Arc::make_mut(&mut doc.timeline_mut(0).layers[0]);
        layer.description = "notes".into();
        layer.pre_visibility = OutsideFrameMode::Continue;
        layer.post_visibility = OutsideFrameMode::Hold;
        layer.motion_blur.enabled = true;
        layer.fx_stack.push(LayerFx { instance_id: 1, package: COMPOSECRAFT_FX_PACKAGE.into(), enabled: false, parameters: Default::default() });
        layer.opacity = 0.5;
        let el = Arc::make_mut(&mut Arc::make_mut(&mut layer.keyframes[0]).elements[0]);
        assert!(matches!(&el.kind, ElementKind::Symbol { .. }));
        if let ElementKind::Symbol { pivot, playback, .. } = &mut el.kind {
            *pivot = Some(Vec2::new(12.0, 3.0));
            playback.playing_speed = 2.0;
        }
        let encoded = serde_json::to_string(&doc)?;
        let mut restored: Document = serde_json::from_str(&encoded)?;
        assert_eq!(doc, restored);
        restored.sanitize();
        assert!(restored.next_id > 9001);
        assert_eq!(restored.sequence.name, "Edit");
        assert_eq!(restored.references.linked_symbols[0].id, SymbolId(9000));
        Ok(())
    }

    #[test]
    fn budgeted_evaluation_includes_resolved_library_symbols() {
        let mut doc = sample::demo();
        let count = evaluate_scene(&doc, 0, 0).items.len();
        assert!(count > 0);
        doc.resolved_symbols = std::mem::take(&mut doc.library);
        let display = evaluate_scene(&doc, 0, 0);
        assert_eq!(display.items.len(), count);
        assert!(!display.left_out);
        let fractional = evaluate_scene_fractional(&doc, 0, 0.0);
        assert_eq!(fractional.items.len(), count);
        assert!(!fractional.left_out);
    }

    #[test]
    fn hex_with_signs_is_rejected() {
        for bad in ["#+1+2+3", "#-1-2-3", "#12345g", "#12345+"] {
            assert_eq!(Rgba::parse_hex(bad), None, "{bad}");
        }
        assert!(Rgba::parse_hex("#0a1B2c").is_some());
        assert!(Rgba::parse_hex("#0a1B2cFF").is_some());
    }

    #[test]
    fn keyframe_lookup() {
        let mut l = Layer::new(LayerId(1), "a");
        l.keyframes = [Keyframe::new(0, 5), Keyframe::new(5, 3), Keyframe::new(10, 2)].map(Arc::new).to_vec();
        assert_eq!(l.keyframe_index_at(0), Some(0));
        assert_eq!(l.keyframe_index_at(4), Some(0));
        assert_eq!(l.keyframe_index_at(7), Some(1));
        assert_eq!(l.keyframe_index_at(8), None); // gap
        assert_eq!(l.keyframe_index_at(11), Some(2));
        assert_eq!(l.keyframe_index_at(12), None);
        assert_eq!(l.end_frame(), 12);
    }

    #[test]
    fn normalize_removes_overlap() {
        let mut l = Layer::new(LayerId(1), "a");
        l.keyframes = [Keyframe::new(4, 10), Keyframe::new(0, 100)].map(Arc::new).to_vec();
        l.normalize();
        assert_eq!(l.keyframes[0].start, 0);
        assert_eq!(l.keyframes[0].duration, 4);
        assert_eq!(l.keyframes[1].duration, 10);
    }

    #[test]
    fn loop_modes() {
        assert_eq!(LoopMode::Loop.local_frame(7, 0, 5), 2);
        assert_eq!(LoopMode::PlayOnce.local_frame(7, 0, 5), 4);
        assert_eq!(LoopMode::SingleFrame.local_frame(7, 3, 5), 3);
        assert_eq!(LoopMode::Loop.local_frame(u32::MAX, u32::MAX, 0), 0);
    }

    #[test]
    fn hex_roundtrip_keeps_alpha() {
        let c = Rgba::parse_hex("#ff000080").unwrap();
        assert_eq!(c.to_hex_alpha(), "#ff000080");
        assert_eq!(Rgba::parse_hex(&c.to_hex_alpha()).unwrap(), c);
        // Six digits where six are expected, whatever the alpha: the exporters' contract.
        assert_eq!(c.to_hex(), "#ff0000");
        // An alpha that rounds to opaque is written as opaque, so both forms agree.
        assert_eq!(Rgba::new(1.0, 0.0, 0.0, 0.999).to_hex_alpha(), "#ff0000");
    }

    #[test]
    fn hex_roundtrip() {
        let c = Rgba::parse_hex("#ff8000").unwrap();
        assert_eq!(c.to_hex(), "#ff8000");
        assert!(Rgba::parse_hex("zz").is_none());
        assert!(Rgba::parse_hex("ééé").is_none());
        assert!(Rgba::parse_hex("##ff0000").is_none());
        assert!(Rgba::parse_hex("ff0000").is_some());
    }

    #[test]
    fn clones_share_structure_and_edits_copy_only_their_path() {
        let a = sample::demo();
        let mut b = a.clone();
        assert!(a.timeline(0).layers.iter().zip(&b.timeline(0).layers).all(|(x, y)| Arc::ptr_eq(x, y)));
        // Edit one element on the top layer.
        let layer = Arc::make_mut(&mut b.timeline_mut(0).layers[0]);
        let kf = layer.keyframe_mut(1).unwrap();
        Arc::make_mut(&mut kf.elements[0]).name = "edited".into();
        assert!(!Arc::ptr_eq(&a.timeline(0).layers[0], &b.timeline(0).layers[0]));
        // siblings stay shared
        assert!(Arc::ptr_eq(&a.timeline(0).layers[0].keyframes[0], &b.timeline(0).layers[0].keyframes[0]));
        assert!(a.timeline(0).layers[1..].iter().zip(&b.timeline(0).layers[1..]).all(|(x, y)| Arc::ptr_eq(x, y)));
        assert!(a.library.iter().zip(&b.library).all(|(x, y)| Arc::ptr_eq(x, y)));
        assert_ne!(a, b);
        // Equal content in fresh allocations still compares equal.
        let c: Document = serde_json::from_str(&serde_json::to_string(&a).unwrap()).unwrap();
        assert_eq!(a, c);
    }

    #[test]
    fn normalize_does_not_unshare_valid_keyframes() {
        let a = sample::demo();
        let mut b = a.clone();
        let layer = Arc::make_mut(&mut b.timeline_mut(0).layers[0]);
        layer.normalize();
        assert!(a.timeline(0).layers[0].keyframes.iter().zip(&layer.keyframes).all(|(x, y)| Arc::ptr_eq(x, y)));
    }

    #[test]
    fn sanitize_repairs_hostile_document() {
        let mut d = Document::default();
        d.stage.width = 0;
        d.stage.fps = f32::NAN;
        d.next_id = 0;
        Arc::make_mut(&mut d.timeline_mut(0).layers[0]).keyframes = [Keyframe::new(0, u32::MAX), Keyframe::new(u32::MAX - 1, 5)].map(Arc::new).to_vec();
        d.sanitize();
        assert_eq!(d.frame_count(), MAX_FRAME + 1, "frames past the limit are dropped or trimmed");
        let keys = &d.timeline(0).layers[0].keyframes;
        assert_eq!(keys.len(), 1);
        assert_eq!((keys[0].start, keys[0].duration), (0, MAX_FRAME + 1));
        assert_eq!(d.stage.width, 1);
        assert_eq!(d.stage.fps, 24.0);
        assert!(d.next_id > d.timeline(0).layers[0].id.0);
    }

    #[test]
    fn sanitize_clamps_main_and_symbol_timelines_at_the_inclusive_limit() {
        let cases = [
            (vec![Keyframe::new(MAX_FRAME, 10), Keyframe::new(MAX_FRAME + 1, 1)], vec![(MAX_FRAME, 1)]),
            (vec![Keyframe::new(0, MAX_FRAME + 1)], vec![(0, MAX_FRAME + 1)]),
            (vec![Keyframe::new(0, u32::MAX), Keyframe::new(u32::MAX - 1, 5)], vec![(0, MAX_FRAME + 1)]),
        ];
        for (keys, expected) in cases {
            let mut d = Document::default();
            Arc::make_mut(&mut d.timeline_mut(0).layers[0]).keyframes = keys.into_iter().map(Arc::new).collect();
            let timeline = d.timeline(0).clone();
            d.library.push(Arc::new(Symbol { description: String::new(), usd: None, id: SymbolId(100), name: "boundary".into(), kind: SymbolKind::Graphic, linkage: None, scale_grid_kept: None, scale_grid: None, timeline }));
            d.sanitize();
            for timeline in [d.timeline(0), &d.library[0].timeline] {
                let actual: Vec<_> = timeline.layers[0].keyframes.iter().map(|k| (k.start, k.duration)).collect();
                assert_eq!(actual, expected);
                assert_eq!(timeline.frame_count(), MAX_FRAME + 1);
            }
        }
    }
}

#[cfg(test)]
mod scene_extension_tests {
    use super::*;

    #[test]
    fn local_inheritance_preserves_fx_and_updates_after_base_edits() {
        let mut doc = Document::default();
        let base = doc.timeline(0).layers[0].id;
        let mut second = Layer::new(LayerId(doc.alloc_id()), "Second source");
        second.fx_stack.push(LayerFx { instance_id: 11, package: COMPOSECRAFT_FX_PACKAGE.into(),
            enabled: true, parameters: Default::default() });
        doc.timeline_mut(0).layers.push(Arc::new(second));
        let mut derived = Scene::new("Extended");
        derived.extension = Some(SceneExtension { source: SceneSource::Local { scene: 0 },
            insertions: Vec::new(), overrides: vec![SceneInheritedSwitch { layer: base,
                visible: Some(false), ..SceneInheritedSwitch::new(base) }] , usd_views: Vec::new() });
        doc.scenes.push(Arc::new(derived));
        doc.rebuild_scene_extensions();
        assert_eq!(doc.timeline(1).layers.len(), 2);
        assert!(!doc.timeline(1).layers[0].visible);
        assert!(doc.timeline(1).layers[1].fx_stack[0].enabled);
        let own = LayerId(doc.alloc_id());
        Arc::make_mut(&mut doc.scenes[1]).timeline.layers.push(Arc::new(Layer::new(own, "Local")));
        Arc::make_mut(&mut doc.scenes[1]).extension.as_mut().unwrap().insertions.push(SceneLayerInsertion {
            layer: own, before: Some(base), after_all: false,
        });
        doc.rebuild_scene_extensions();
        assert_eq!(doc.timeline(1).layers.iter().map(|layer|layer.id).collect::<Vec<_>>(),
            vec![own, base, doc.timeline(0).layers[1].id]);
        Arc::make_mut(&mut doc.timeline_mut(0).layers[1]).name = "Source renamed".into();
        doc.rebuild_scene_extensions();
        assert_eq!(doc.timeline(1).layers[2].name, "Source renamed");
        assert_eq!(doc.scenes[1].timeline.layers.len(), 1);
    }

    #[test]
    fn local_effectors_shadow_replaces_source_in_place_without_duplicating_ids() {
        let mut doc = Document::default();
        let mut controllers = Layer::new(LayerId(doc.alloc_id()), "Effectors");
        controllers.editor_only = true;
        let effectors = controllers.id;
        doc.timeline_mut(0).layers.push(Arc::new(controllers));
        let mut derived = Scene::new("Extended");
        derived.extension = Some(SceneExtension { source: SceneSource::Local { scene: 0 }, insertions: Vec::new(), overrides: Vec::new() , usd_views: Vec::new() });
        doc.scenes.push(Arc::new(derived));
        doc.rebuild_scene_extensions();
        let mut shadow = doc.timeline(1).layer(effectors).unwrap().clone();
        shadow.locked = false;
        Arc::make_mut(&mut doc.scenes[1]).timeline.layers.push(Arc::new(shadow));
        doc.rebuild_scene_extensions();
        assert_eq!(doc.timeline(1).layers.iter().filter(|l| l.id == effectors).count(), 1);
        assert!(!doc.timeline(1).layer(effectors).unwrap().locked);
        assert!(doc.timeline(0).layer(effectors).unwrap().editor_only);
        let copy = serde_json::to_value(&doc).unwrap();
        let mut loaded: Document = serde_json::from_value(copy).unwrap();
        loaded.rebuild_scene_extensions();
        assert_eq!(loaded.timeline(1).layers.iter().filter(|l| l.id == effectors).count(), 1);
        assert!(!loaded.timeline(1).layer(effectors).unwrap().locked);
    }

    #[test]
    fn inherited_scene_serializes_only_overlays_and_local_switches() {
        let mut doc = Document::default();
        let base = doc.timeline(0).layers[0].id;
        let mut derived = Scene::new("Derived");
        derived.extension = Some(SceneExtension { source: SceneSource::Local {scene: 0},
            insertions: Vec::new(), overrides: vec![SceneInheritedSwitch {
                layer: base, motion_blur: Some(false), fx: Some(false), ..SceneInheritedSwitch::new(base)
            }] , usd_views: Vec::new() });
        doc.scenes.push(Arc::new(derived));
        doc.rebuild_scene_extensions();
        let saved = serde_json::to_value(&doc).unwrap();
        let scene = &saved["scenes"][1];
        assert!(scene.get("resolved_timeline").is_none());
        assert!(scene.get("inherited_source").is_none());
        assert!(scene["timeline"]["layers"].as_array().unwrap().is_empty());
        assert_eq!(scene["extension"]["source"]["kind"], "local");
        assert_eq!(scene["extension"]["overrides"][0]["fx"], false);
        let mut loaded: Document = serde_json::from_value(saved).unwrap();
        loaded.rebuild_scene_extensions();
        assert_eq!(loaded.timeline(1).layers[0].id, base);
    }

    #[test]
    fn unresolved_external_inheritance_does_not_duplicate_its_base() {
        let mut doc = Document::default();
        let mut derived = Scene::new("External extension");
        derived.extension = Some(SceneExtension { source: SceneSource::Referenced {
            namespace: "city".into(), scene: "Main".into(),
        }, insertions: Vec::new(), overrides: Vec::new() , usd_views: Vec::new() });
        let base_layer = Layer::new(LayerId(777), "Foreign");
        derived.inherited_source = Some(Timeline { layers: vec![Arc::new(base_layer)] });
        doc.scenes.push(Arc::new(derived));
        doc.rebuild_scene_extensions();
        assert_eq!(doc.timeline(1).layers.len(), 1);
        assert_eq!(doc.scenes[1].timeline.layers.len(), 0);
        assert!(doc.timeline(1).layers[0].locked);
    }
}
