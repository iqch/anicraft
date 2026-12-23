//! Frame-scoped native NURBS properties and bone-anchor evaluation.
//!
//! Keys reuse AniCraft's `PropertyKey` and `Easing`; no evaluated geometry is written to
//! a document. Native curve/anchor IDs are the stable IDs from the CN.007 authoring file.
use crate::{armature, motion::PropertyKey, Document, NativeNurbsObject, Timeline, native_attachments as attachments};
use craft_nurbs::{CurveFile, NodeId, geom::Point};
use serde::{Deserialize, Serialize};
use rayon::prelude::*;
use std::collections::{BTreeMap, HashSet};

// Keep small contours serial; Rayon reuses the existing pool even inside an
// object-level parallel batch. Indexed collection preserves authored CV order.
fn map_cv<T: Sync, U: Send>(points: &[T], min_parallel: usize, map: impl Fn(usize, &T) -> U + Sync + Send) -> Vec<U> {
    if points.len() >= min_parallel && rayon::current_num_threads() > 1 {
        points.par_iter().enumerate().map(|(i, point)| map(i, point)).collect()
    } else {
        points.iter().enumerate().map(|(i, point)| map(i, point)).collect()
    }
}

const MAX_TRACKS: usize = 4096;
const MAX_ANCHORS: usize = 256;
const MAX_TRACK_KEYS: usize = 10_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeChannel {
    Opacity, X, Y, Visible, Rotation,
    TransformA, TransformB, TransformC, TransformD,
    CurveOpacity, CurveVisible, Red, Green, Blue, Alpha,
    ControlX, ControlY, ControlWeight, ControlRed, ControlGreen, ControlBlue, ControlAlpha,
    DebrisBlend, DebrisScale, DebrisOffset,
    AttachmentStart, AttachmentEnd, PasteScale, DebrisRed, DebrisGreen, DebrisBlue, DebrisAlpha,
    AttachmentControlU, AttachmentControlTangent, AttachmentControlNormal,
    AttachmentControlWeight, AttachmentControlCorner,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeTarget {
    Object,
    Curve(u64),
    /// Stable curve plus authored control index; topology changes with keyed controls must be resolved explicitly.
    Control { curve: u64, index: u32 },
    Debris(u64),
    Paste { curve: u64, name_id: u64 },
    /// Direct attachment control index; independent of the base CV topology.
    PasteControl { curve: u64, name_id: u64, index: u32 },
    DebrisControl { debris: u64, index: u32 },
}

/// Frame 1 is the first authored frame in the owner's timeline (no seconds/FPS conversion).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NativeTrack {
    pub target: NativeTarget,
    pub channel: NativeChannel,
    pub keys: Vec<PropertyKey>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NativeAnchor {
    /// Stable authoring ID, not a per-frame generated control point.
    pub id: u64,
    pub curve: u64,
    pub bone: armature::BoneId,
    /// Local position of the main attachment anchor, *not* a binding of each CV.
    pub position: [f64; 2],
    /// A smooth, finite influence radius over authored controls around this anchor.
    pub radius: f64,
}

impl NativeTrack {
    pub fn validate(&self, geometry: &CurveFile) -> Result<(), String> {
        if self.keys.is_empty() || self.keys.len() > MAX_TRACK_KEYS || self.keys[0].frame == 0 {
            return Err("native track requires 1..=10000 keys, starting from frame >= 1".into());
        }
        if !self.keys.windows(2).all(|p| p[0].frame < p[1].frame) || !self.keys.iter().all(|k| k.value.is_finite()) {
            return Err("native track keys must be strictly ordered and finite".into());
        }
        let valid_target = match self.target {
            NativeTarget::Object => matches!(self.channel, NativeChannel::Rotation | NativeChannel::Opacity | NativeChannel::X | NativeChannel::Y | NativeChannel::Visible | NativeChannel::TransformA | NativeChannel::TransformB | NativeChannel::TransformC | NativeChannel::TransformD),
            NativeTarget::Curve(id) => geometry.curve(NodeId(id)).is_some() && matches!(self.channel, NativeChannel::CurveOpacity | NativeChannel::CurveVisible | NativeChannel::Red | NativeChannel::Green | NativeChannel::Blue | NativeChannel::Alpha),
            NativeTarget::Control { curve, index } => geometry.curve(NodeId(curve)).is_some_and(|r| (index as usize) < r.path.controls().len()) && matches!(self.channel, NativeChannel::ControlX | NativeChannel::ControlY | NativeChannel::ControlWeight | NativeChannel::ControlRed | NativeChannel::ControlGreen | NativeChannel::ControlBlue | NativeChannel::ControlAlpha),
            NativeTarget::Debris(id) => geometry.debris.iter().any(|d| d.id.0 == id) && matches!(self.channel, NativeChannel::DebrisBlend | NativeChannel::DebrisScale | NativeChannel::DebrisOffset | NativeChannel::AttachmentStart | NativeChannel::AttachmentEnd | NativeChannel::DebrisRed | NativeChannel::DebrisGreen | NativeChannel::DebrisBlue | NativeChannel::DebrisAlpha),
            NativeTarget::Paste { curve, name_id } => geometry.curve(NodeId(curve)).is_some_and(|c| attachments::paste_name(&c.path, name_id).is_some()) && matches!(self.channel, NativeChannel::AttachmentStart | NativeChannel::AttachmentEnd | NativeChannel::PasteScale | NativeChannel::Red | NativeChannel::Green | NativeChannel::Blue | NativeChannel::Alpha),
            NativeTarget::PasteControl { .. } | NativeTarget::DebrisControl { .. } => crate::native_attachment_controls::valid_channel(geometry,self.target,self.channel),
        };
        if !valid_target { return Err("native track refers to a missing or incompatible curve/Debris field".into()); }
        for key in &self.keys {
            let value = key.value;
            let allowed = match self.channel {
                NativeChannel::Rotation => value.is_finite(),
                NativeChannel::Opacity | NativeChannel::CurveOpacity | NativeChannel::Red | NativeChannel::Green | NativeChannel::Blue | NativeChannel::Alpha | NativeChannel::ControlRed | NativeChannel::ControlGreen | NativeChannel::ControlBlue | NativeChannel::ControlAlpha | NativeChannel::DebrisRed | NativeChannel::DebrisGreen | NativeChannel::DebrisBlue | NativeChannel::DebrisAlpha => (0.0..=1.0).contains(&value),
                NativeChannel::Visible | NativeChannel::CurveVisible | NativeChannel::AttachmentControlCorner => value == 0.0 || value == 1.0,
                NativeChannel::X | NativeChannel::Y | NativeChannel::ControlX | NativeChannel::ControlY | NativeChannel::DebrisOffset => value.abs() <= 1_000_000.0,
                NativeChannel::TransformA | NativeChannel::TransformB | NativeChannel::TransformC | NativeChannel::TransformD => value.abs() <= 1_000_000.0,
                NativeChannel::ControlWeight | NativeChannel::AttachmentControlWeight => (0.0001..=100_000.0).contains(&value),
                NativeChannel::DebrisScale => (-1_000_000.0..=1_000_000.0).contains(&value),
                NativeChannel::DebrisBlend | NativeChannel::AttachmentStart | NativeChannel::AttachmentEnd | NativeChannel::PasteScale | NativeChannel::AttachmentControlU | NativeChannel::AttachmentControlTangent | NativeChannel::AttachmentControlNormal => (-1_000_000.0..=1_000_000.0).contains(&value),
            };
            if !allowed { return Err("native keyframe value is out of range".into()); }
        }
        Ok(())
    }

    /// Uses the same eased PropertyKey segments as the existing AniCraft motion editor.
    pub fn at(&self, time: f32) -> Option<f32> {
        let first = self.keys.first()?;
        if !time.is_finite() || time < first.frame as f32 { return None; }
        if time == first.frame as f32 { return Some(first.value); }
        let last = self.keys.last()?;
        if time >= last.frame as f32 { return Some(last.value); }
        let right = self.keys.partition_point(|k| (k.frame as f32) <= time);
        let left = self.keys.get(right.checked_sub(1)?)?;
        let next = self.keys.get(right)?;
        if matches!(self.channel, NativeChannel::Visible | NativeChannel::CurveVisible | NativeChannel::AttachmentControlCorner) { return Some(left.value); }
        let width = (next.frame - left.frame).max(1) as f32;
        let t = left.ease.apply(((time - left.frame as f32) / width).clamp(0.0, 1.0));
        if self.channel == NativeChannel::Rotation {
            return Some(lerp32(left.value, next.value, f64::from(t)));
        }
        Some(left.value + (next.value - left.value) * t)
    }
}

// Frame snapshots are also appearance keys. Only continuous appearance values
// are interpolated here; topology and discrete material choices remain held.
// NativeTrack values are applied afterwards, as before.
fn lerp64(a: f64, b: f64, t: f64) -> f64 { if a == b { a } else { a * (1.0 - t) + b * t } }
fn lerp32(a: f32, b: f32, t: f64) -> f32 { lerp64(f64::from(a), f64::from(b), t) as f32 }
fn lerp_point(a: Point, b: Point, t: f64) -> Point { Point::new(lerp64(a.x,b.x,t), lerp64(a.y,b.y,t)) }

fn lerp_color(a: craft_nurbs::color::Color, b: craft_nurbs::color::Color, t: f64) -> craft_nurbs::color::Color {
    use craft_nurbs::color::Color;
    let l = |a,b| lerp32(a,b,t);
    // Work in the authored color model (convert the right endpoint if needed).
    match (a, b.in_model(a.model())) {
        (Color::Rgb {r,g,b}, Color::Rgb {r:rr,g:gg,b:bb}) => Color::rgb(l(r,rr),l(g,gg),l(b,bb)),
        (Color::Cmyk {c,m,y,k}, Color::Cmyk {c:cc,m:mm,y:yy,k:kk}) => Color::cmyk(l(c,cc),l(m,mm),l(y,yy),l(k,kk)),
        (Color::Gray {k}, Color::Gray {k:kk}) => Color::gray(l(k,kk)),
        (Color::Lab {l:ll,a,b}, Color::Lab {l:rl,a:ra,b:rb}) => Color::lab(l(ll,rl),l(a,ra),l(b,rb)),
        _ => a,
    }
}

fn lerp_paint(left: &mut craft_nurbs::color::Paint, right: &craft_nurbs::color::Paint, t: f64) {
    use craft_nurbs::color::Paint;
    if *left == *right { return; }
    match (left, right) {
        (Paint::Solid {color,swatch,tint}, Paint::Solid {color:other,swatch:other_link,tint:other_tint}) => {
            *color = lerp_color(*color,*other,t);
            if *swatch == *other_link { *tint = lerp32(*tint,*other_tint,t); }
            else { *swatch = None; *tint = 1.0; }
        }
        (Paint::Gradient(a), Paint::Gradient(b)) if a.gradient.kind == b.gradient.kind => {
            a.angle = lerp64(a.angle,b.angle,t);
            if a.gradient.stops.len() == b.gradient.stops.len() {
                for (x,y) in a.gradient.stops.iter_mut().zip(&b.gradient.stops) {
                    x.offset = lerp32(x.offset,y.offset,t);
                    x.color = lerp_color(x.color,y.color,t);
                    x.opacity = lerp32(x.opacity,y.opacity,t);
                    x.midpoint = lerp32(x.midpoint,y.midpoint,t);
                    if x.swatch == y.swatch {
                        x.tint = lerp32(x.tint,y.tint,t);
                        if let (Some(p),Some(q)) = (&mut x.plates,&y.plates) {
                            for (v,w) in p.iter_mut().zip(q) { *v = lerp32(*v,*w,t); }
                        }
                    } else { x.swatch = None; x.tint = 1.0; x.plates = None; }
                }
            }
            if let (Some(x),Some(y)) = (&mut a.geom,&b.geom) {
                let start = x.start;
                if x.focal.is_some() || y.focal.is_some() {
                    x.focal = Some(lerp_point(x.focal.unwrap_or(start),y.focal.unwrap_or(y.start),t));
                }
                x.start = lerp_point(start,y.start,t);
                x.end = lerp_point(x.end,y.end,t);
                x.aspect = lerp64(x.aspect,y.aspect,t);
            }
            if let (Some(x),Some(y)) = (&mut a.freeform,&b.freeform) {
                if x.points.len() == y.points.len() && x.lines == y.lines {
                    for (p,q) in x.points.iter_mut().zip(&y.points) {
                        p.at = lerp_point(p.at,q.at,t);
                        p.color = lerp_color(p.color,q.color,t);
                        p.opacity = lerp32(p.opacity,q.opacity,t);
                        p.spread = lerp32(p.spread,q.spread,t);
                    }
                }
            }
            if a.swatch != b.swatch { a.swatch = None; }
        }
        (Paint::Pattern {pattern,xf}, Paint::Pattern {pattern:other,xf:target}) if *pattern == *other => {
            let a = xf.as_coeffs(); let b = target.as_coeffs();
            let m = std::array::from_fn(|i| lerp64(a[i],b[i],t));
            // A singular placement cannot be sampled by a pattern renderer.
            let [a,b,c,d,_,_] = m;
            if m.iter().all(|v| v.is_finite()) && (a*d-b*c).abs() > 1e-12 { *xf = craft_nurbs::geom::Affine::new(m); }
        }
        _ => {}, // A change of paint kind or pattern resource is a discrete key.
    }
}

fn lerp_profile(left: &mut craft_nurbs::colored::Profile, right: &craft_nurbs::colored::Profile, t: f64, range: (f64,f64)) {
    if left.points.len() != right.points.len() { return; }
    let candidate = craft_nurbs::colored::Profile { points: left.points.iter().zip(&right.points).map(|(a,b)| [lerp64(a[0],b[0],t),lerp64(a[1],b[1],t)]).collect() };
    // Preserve endpoint precision and all Craft NURBS profile invariants.
    if candidate.valid(range.0,range.1) { *left = candidate; }
}

fn lerp_appearance(left: &mut craft_nurbs::model::Curve, right: &craft_nurbs::model::Curve, t: f64) {
    left.opacity = lerp32(left.opacity,right.opacity,t);
    lerp_paint(&mut left.appearance.fill,&right.appearance.fill,t);
    let a = &mut left.appearance.stroke;
    let b = &right.appearance.stroke;
    lerp_paint(&mut a.paint,&b.paint,t);
    a.width = lerp64(a.width,b.width,t);
    a.miter_limit = lerp64(a.miter_limit,b.miter_limit,t);
    if let (Some(a),Some(b)) = (&mut left.colored,&right.colored) {
        a.offset_amount = lerp64(a.offset_amount,b.offset_amount,t);
        if a.width_domain == b.width_domain { lerp_profile(&mut a.width,&b.width,t,(0.0,2.0)); }
        if a.offset_domain == b.offset_domain { lerp_profile(&mut a.offset,&b.offset,t,(-1.0,1.0)); }
        lerp_profile(&mut a.opacity,&b.opacity,t,(0.0,1.0));
        lerp_profile(&mut a.length_opacity,&b.length_opacity,t,(0.0,1.0));
    }
}

/// Interpolate snapshot attachments independently of NativeTrack overrides.
/// Only matching identities and topology are continuous. Visibility is held.
fn lerp_pastes(left: &craft_nurbs::NurbsPath, right: &craft_nurbs::NurbsPath, t: f64) -> craft_nurbs::NurbsPath {
    if left.pastes().is_empty() { return left.clone(); }
    let mut children = left.pastes().to_vec();
    for child in &mut children {
        let Some(other) = right.pastes().iter().find(|p| p.name == child.name && p.enabled && child.enabled) else { continue; };
        if child.mode != other.mode || child.anchors.len() != other.anchors.len() || child.curve.is_periodic() != other.curve.is_periodic() { continue; }
        child.scale = lerp64(child.scale, other.scale, t);
        for (a,b) in child.anchors.iter_mut().zip(&other.anchors) {
            a.coordinate = lerp64(a.coordinate,b.coordinate,t);
            a.tangent = lerp64(a.tangent,b.tangent,t);
            a.normal = lerp64(a.normal,b.normal,t);
        }
        if child.curve.controls().len() == other.curve.controls().len() && child.curve.corners() == other.curve.corners() {
            for i in 0..child.curve.controls().len() {
                let mut cp = child.curve.controls()[i];
                let old = cp.color;
                cp.color = std::array::from_fn(|j| lerp64(old[j],other.curve.controls()[i].color[j],t));
                if cp.color != old {
                    if let Ok(path) = child.curve.set_control(i,cp) { child.curve = path; }
                }
            }
        }
    }
    left.clone().with_pastes(children).unwrap_or_else(|_| left.clone())
}

impl NativeNurbsObject {
    /// Legacy keys have no turn count. Decode their endpoint orientations
    /// only, never the orientation of an interpolated matrix.
    fn linear_at(&self, time: f32, instance: Option<u64>) -> (anicraft_geom::Decomposed, f32) {
        let overrides = instance.and_then(|id| self.instance_overrides.get(&id));
        let find = |channel| overrides.into_iter().flatten().filter(|t| t.keys.first().is_some_and(|k| k.frame as f32 <= time))
            .chain(self.tracks.iter()).find(|t| t.target == NativeTarget::Object && t.channel == channel);
        let channels = [NativeChannel::TransformA, NativeChannel::TransformB, NativeChannel::TransformC, NativeChannel::TransformD].map(find);
        let endpoint = |at: f32| {
            let mut xf = self.transform;
            for (i, track) in channels.iter().enumerate() {
                if let Some(value) = track.and_then(|t| t.at(at)) { xf.m[i] = value; }
            }
            xf.decompose()
        };
        let mut d = self.transform.decompose();
        let mut degrees = d.rotation.to_degrees();
        if let Some(track) = channels.iter().flatten().next() {
            let right = track.keys.partition_point(|k| k.frame as f32 <= time);
            if let Some(left) = right.checked_sub(1).and_then(|i| track.keys.get(i)) {
                d = endpoint(left.frame as f32);
                degrees = d.rotation.to_degrees();
                if let Some(next) = track.keys.get(right) {
                    let t = left.ease.apply((time - left.frame as f32) / (next.frame - left.frame) as f32);
                    let end = endpoint(next.frame as f32);
                    degrees = lerp32(degrees, end.rotation.to_degrees(), f64::from(t));
                    d.sx += (end.sx - d.sx) * t;
                    d.sy += (end.sy - d.sy) * t;
                    d.skew += (end.skew - d.skew) * t;
                }
            }
        }
        let rotation = find(NativeChannel::Rotation).and_then(|t| t.at(time)).unwrap_or(degrees);
        d.rotation = (rotation % 360.0).to_radians();
        (d, rotation)
    }

    pub fn rotation_at(&self, time: f32) -> f32 { self.linear_at(time, None).1 }

    pub fn validate_dynamic(&self, geometry: &CurveFile) -> Result<(), String> {
        if self.tracks.len() > MAX_TRACKS || self.anchors.len() > MAX_ANCHORS || self.instance_overrides.len() > 1024 {
            return Err("too many native tracks/anchors/instance overrides".into());
        }
        let validate_tracks = |tracks: &[NativeTrack]| -> Result<(), String> {
            let mut channels = HashSet::new();
            for track in tracks {
                track.validate(geometry)?;
                if !channels.insert((track.target, track.channel)) { return Err("duplicate native property track".into()); }
            }
            Ok(())
        };
        validate_tracks(&self.tracks)?;
        for (instance, overrides) in &self.instance_overrides {
            if *instance == 0 || overrides.len() > MAX_TRACKS { return Err("invalid native instance overrides".into()); }
            validate_tracks(overrides)?;
        }
        let mut seen = HashSet::new();
        for anchor in &self.anchors {
            if anchor.id == 0 || anchor.bone.0 == 0 || !seen.insert(anchor.id) || geometry.curve(NodeId(anchor.curve)).is_none() ||
                !anchor.position.iter().all(|v| v.is_finite() && v.abs() < 1_000_000.0) ||
                !anchor.radius.is_finite() || !(0.01..=1_000_000.0).contains(&anchor.radius) {
                return Err("invalid native bone anchor".into());
            }
        }
        Ok(())
    }

    /// Sample visual values between the existing frame-scoped authoring keys.
    /// Geometry, identities, and discrete choices still use the held source.
    /// This is also the edit baseline for a new snapshot: unrelated visual
    /// fields must not jump back to the preceding authored key on insertion.
    pub fn curve_file_with_sampled_appearance(&self, time: f32) -> Result<CurveFile, String> {
        if !time.is_finite() || time < 1.0 { return Err("native frame must be finite and >= 1".into()); }
        let frame = time.floor() as u32;
        let mut file = self.typed_curve_file_at(frame)?;
        let left = self.frame_curve_files.range(..=frame).next_back().map_or(1, |(&key,_)| key);
        // Exact keys and the final held segment must preserve authored values bit-for-bit.
        if f64::from(time) <= f64::from(left) { return Ok(file); }
        let Some((&right,_)) = self.frame_curve_files.range((std::ops::Bound::Excluded(frame), std::ops::Bound::Unbounded)).next() else { return Ok(file); };
        let t = ((f64::from(time)-f64::from(left))/f64::from(right-left)).clamp(0.0,1.0);
        let next = self.typed_curve_file_at(right)?;
        for rec in &mut file.curves {
            if let Some(other) = next.curve(rec.id) {
                lerp_appearance(&mut rec.curve,other,t);
                // Imported frame states can also carry vertex colors without
                // NativeTracks. Stable control indices are required; never
                // infer a correspondence across a topology change.
                let path = &rec.curve.path;
                if path.controls().len() == other.path.controls().len() && path.is_periodic() == other.path.is_periodic() && path.corners() == other.path.corners() {
                    let region_compatible = matches!(self.representation, crate::NativeRepresentation::Region { .. }) && path.knots() == other.path.knots();
                    if region_compatible {
                        let a = rec.curve.xf.as_coeffs(); let b = other.xf.as_coeffs();
                        let xf = craft_nurbs::geom::Affine::new(std::array::from_fn(|i| lerp64(a[i],b[i],t)));
                        if xf.inverse().as_coeffs().iter().all(|v| v.is_finite()) { rec.curve.xf = xf; }
                    }
                    let edits: Vec<_> = path.controls().iter().copied().zip(other.path.controls()).enumerate().filter_map(|(i,(mut a,b))| {
                        if region_compatible {
                            a.position = lerp_point(a.position, b.position, t);
                            a.weight = lerp64(a.weight, b.weight, t);
                        }
                        a.color = std::array::from_fn(|k| lerp64(a.color[k],b.color[k],t));
                        (a != path.controls()[i]).then_some((i,a))
                    }).collect();
                    for (i,control) in edits { rec.curve.path = rec.curve.path.set_control(i,control).map_err(|e| e.to_string())?; }
                }
                rec.curve.path = lerp_pastes(&rec.curve.path, &other.path, t);
            }
        }
        for binding in &mut file.debris {
            let Some(other) = next.debris.iter().find(|b| b.id == binding.id && b.base == binding.base) else { continue; };
            if binding.display == craft_nurbs::DebrisDisplay::Mute || other.display == craft_nurbs::DebrisDisplay::Mute { continue; }
            binding.blend = lerp64(binding.blend, other.blend, t);
            binding.scale = lerp64(binding.scale, other.scale, t);
            binding.offset = lerp64(binding.offset, other.offset, t);
            // Reversing the map orientation is a discrete edit, not a zero-width map.
            if binding.map[1].signum() == other.map[1].signum() {
                binding.map = std::array::from_fn(|i| lerp64(binding.map[i], other.map[i], t));
            }
        }
        Ok(file)
    }

    pub fn region_style_at(&self, time: f32, file: &CurveFile) -> crate::native_nurbs::NativeRegionStyle {
        let frame = time.floor() as u32;
        let Some((&left, style)) = self.region_styles.range(..=frame).next_back() else { return Self::legacy_region_style(file); };
        let mut result = style.clone();
        if let Some((&right, next)) = self.region_styles.range((std::ops::Bound::Excluded(frame), std::ops::Bound::Unbounded)).next() {
            let t = ((f64::from(time)-f64::from(left))/f64::from(right-left)).clamp(0.0,1.0);
            lerp_profile(&mut result.profile, &next.profile, t, (0.0,1.0));
            result.opacity = lerp32(result.opacity,next.opacity,t);
            if result.bitmap.is_none() && next.bitmap.is_none() { lerp_paint(&mut result.paint, &next.paint, t); }
        }
        result
    }

    /// Evaluate authoring properties, then the particular symbol-instance override, without
    /// duplicating the symbol's authored CurveFile or changing its stable IDs.
    pub(crate) fn held_at(&self, frame:u32) -> std::borrow::Cow<'_,Self> {
        let future = |t:&NativeTrack| t.keys.last().is_some_and(|k|k.frame>frame);
        if !self.frame_curve_files.keys().any(|f|*f>frame) && !self.region_styles.keys().any(|f|*f>frame)
            && !self.tracks.iter().chain(self.instance_overrides.values().flatten()).any(future) {
            return std::borrow::Cow::Borrowed(self);
        }
        let mut held=self.clone();
        held.frame_curve_files.retain(|f,_|*f<=frame);
        held.region_styles.retain(|f,_|*f<=frame);
        for track in held.tracks.iter_mut().chain(held.instance_overrides.values_mut().flatten()) {
            track.keys.retain(|k| k.frame<=frame);
        }
        held.tracks.retain(|t|!t.keys.is_empty());
        for tracks in held.instance_overrides.values_mut() { tracks.retain(|t|!t.keys.is_empty()); }
        std::borrow::Cow::Owned(held)
    }
    pub fn sampled(&self, time: f32, instance: Option<u64>) -> Result<(Self, CurveFile), String> {
        let (object, mut file) = self.sampled_attachment_base(time, instance)?;
        crate::native_attachment_controls::apply(self, &mut file, time, instance)?;
        crate::native_attachment_controls::apply_styles(self, &mut file, time, instance)?;
        Ok((object, file))
    }

    /// Nominal attachment domains are independent of CV offsets. Properties,
    /// domain keys and CV inverse mapping use this pre-offset sampled pose.
    pub fn sampled_attachment_base(&self, time: f32, instance: Option<u64>) -> Result<(Self, CurveFile), String> {
        let mut object = self.clone();
        if !time.is_finite() || time < 1.0 { return Err("native frame must be finite and >= 1".into()); }
        let mut file = self.curve_file_with_sampled_appearance(time)?;
        self.validate_dynamic(&file)?;
        object.sampled_debris_colors.clear();
        if !self.region_styles.is_empty() && matches!(self.representation, crate::NativeRepresentation::Region { .. }) {
            object.sampled_region_style = Some(self.region_style_at(time, &file));
        }
        // Range endpoints are evaluated together: never create an invalid temporary
        // interval while applying one animated endpoint before the other.
        let mut attachment_values = Vec::<(NativeTarget, Vec<(NativeChannel, f32)>)>::new();
        let mut linear_keys = false;
        for track in self.tracks.iter().chain(instance.and_then(|id| self.instance_overrides.get(&id)).into_iter().flatten()) {
            if track.target.attachment_parent().is_some() { continue; }
            if track.target == NativeTarget::Object && matches!(track.channel, NativeChannel::Rotation | NativeChannel::TransformA | NativeChannel::TransformB | NativeChannel::TransformC | NativeChannel::TransformD) {
                linear_keys = true;
                continue;
            }
            let Some(value) = track.at(time) else { continue };
            if matches!(track.target, NativeTarget::Debris(_) | NativeTarget::Paste { .. }) {
                let index = match attachment_values.iter().position(|(target, _)| *target == track.target) {
                    Some(i) => i,
                    None => { attachment_values.push((track.target, Vec::new())); attachment_values.len()-1 }
                };
                let values = &mut attachment_values[index].1;
                if let Some(entry) = values.iter_mut().find(|(channel,_)| *channel == track.channel) { entry.1 = value; }
                else { values.push((track.channel, value)); }
                continue;
            }
            match track.target {
                NativeTarget::Object => match track.channel {
                    NativeChannel::Opacity => object.opacity = value,
                    NativeChannel::Visible => object.visible = value >= 0.5,
                    NativeChannel::X => object.transform.m[4] = value,
                    NativeChannel::Y => object.transform.m[5] = value,
                    _ => return Err("invalid object native property".into()),
                },
                NativeTarget::Curve(id) => {
                    let curve = file.curves.iter_mut().find(|c| c.id == NodeId(id)).ok_or("missing native animated curve")?;
                    match track.channel {
                        NativeChannel::CurveOpacity => curve.curve.opacity = value,
                        NativeChannel::CurveVisible => curve.curve.visible = value >= 0.5,
                        NativeChannel::Red | NativeChannel::Green | NativeChannel::Blue | NativeChannel::Alpha => {
                            let channel = match track.channel { NativeChannel::Red => 0, NativeChannel::Green => 1, NativeChannel::Blue => 2, _ => 3 };
                            let controls: Vec<_> = curve.curve.path.controls().iter().copied().enumerate().collect();
                            for (i, mut control) in controls {
                                control.color[channel] = f64::from(value);
                                curve.curve.path = curve.curve.path.set_control(i, control).map_err(|e| e.to_string())?;
                            }
                        },
                        _ => return Err("invalid animated curve property".into()),
                    }
                }
                NativeTarget::Control { curve, index } => {
                    let rec = file.curves.iter_mut().find(|r| r.id == NodeId(curve)).ok_or("missing native animated curve")?;
                    let mut control = *rec.curve.path.controls().get(index as usize).ok_or("missing animated control")?;
                    match track.channel {
                        NativeChannel::ControlX => control.position.x = f64::from(value),
                        NativeChannel::ControlY => control.position.y = f64::from(value),
                        NativeChannel::ControlWeight => control.weight = f64::from(value),
                        NativeChannel::ControlRed => control.color[0] = f64::from(value),
                        NativeChannel::ControlGreen => control.color[1] = f64::from(value),
                        NativeChannel::ControlBlue => control.color[2] = f64::from(value),
                        NativeChannel::ControlAlpha => control.color[3] = f64::from(value),
                        _ => return Err("invalid animated control property".into()),
                    }
                    rec.curve.path = rec.curve.path.set_control(index as usize, control).map_err(|e| e.to_string())?;
                }
                NativeTarget::Debris(_) | NativeTarget::Paste { .. } | NativeTarget::PasteControl { .. } | NativeTarget::DebrisControl { .. } => return Err("unexpected attachment dispatch".into()),
            }
        }
        if linear_keys {
            let mut d = self.linear_at(time, instance).0;
            d.tx = object.transform.m[4];
            d.ty = object.transform.m[5];
            object.transform = d.compose();
        }
        // Evaluate all children of a base together. An intermediate move can
        // overlap a sibling's OLD domain even when their final domains are disjoint.
        let mut pasted_edits = BTreeMap::<u64, Vec<(u64, Option<f64>, Option<f64>, Option<f64>, [Option<f64>;4])>>::new();
        for (target, values) in attachment_values {
            let value = |channel| values.iter().find(|(c,_)| *c == channel).map(|(_,v)| f64::from(*v));
            let start = value(NativeChannel::AttachmentStart);
            let end = value(NativeChannel::AttachmentEnd);
            match target {
                NativeTarget::Debris(id) => {
                    let binding = file.debris.iter_mut().find(|b| b.id == NodeId(id)).ok_or("missing native animated Debris")?;
                    if let Some(v) = value(NativeChannel::DebrisBlend) { binding.blend = v; }
                    if let Some(v) = value(NativeChannel::DebrisScale) { binding.scale = v.clamp(-1_000_000.0,1_000_000.0); }
                    if let Some(v) = value(NativeChannel::DebrisOffset) { binding.offset = v; }
                    let binding = file.debris.iter().find(|b| b.id == NodeId(id)).ok_or("missing native animated Debris")?;
                    let color_channels = [NativeChannel::DebrisRed, NativeChannel::DebrisGreen, NativeChannel::DebrisBlue, NativeChannel::DebrisAlpha];
                    if color_channels.iter().any(|c| value(*c).is_some()) {
                        let mut rgba = attachments::debris_color(&file, binding);
                        for (i, channel) in color_channels.into_iter().enumerate() { if let Some(v) = value(channel) { rgba[i] = v.clamp(0.0,1.0) as f32; } }
                        object.sampled_debris_colors.insert(id, rgba);
                    }
                    if start.is_some() || end.is_some() {
                        if let Ok(range) = attachments::debris_domain(&file, binding) {
                            // On a conflict leave the authored/previously accepted map intact.
                            let _ = attachments::set_debris_domain(&mut file, id, [start.unwrap_or(range[0]), end.unwrap_or(range[1])]);
                        }
                    }
                }
                NativeTarget::Paste { curve, name_id } => {
                    pasted_edits.entry(curve).or_default().push((name_id, start, end, value(NativeChannel::PasteScale), [NativeChannel::Red,NativeChannel::Green,NativeChannel::Blue,NativeChannel::Alpha].map(value)));
                }
                _ => return Err("unexpected non-attachment target".into()),
            }
        }
        for (curve, edits) in pasted_edits {
            let rec = file.curves.iter_mut().find(|r| r.id == NodeId(curve)).ok_or("missing animated paste base")?;
            let original = &rec.curve.path;
            let mut children = original.pastes().to_vec();
            for (name_id, start, end, scale, rgba) in edits {
                let name = attachments::paste_name(original, name_id).ok_or("missing animated paste")?;
                let child = children.iter_mut().find(|p| p.name == name).ok_or("missing animated paste")?;
                if let Some(scale) = scale { child.scale = scale; }
                if rgba.iter().any(Option::is_some) {
                    for i in 0..child.curve.controls().len() {
                        let mut control = child.curve.controls()[i];
                        for (j, value) in rgba.iter().enumerate() { if let Some(v) = value { control.color[j] = v.clamp(0.0,1.0); } }
                        child.curve = child.curve.set_control(i,control).map_err(|e| e.to_string())?;
                    }
                }
                if !child.enabled || (start.is_none() && end.is_none()) { continue; }
                // Remove siblings only in a temporary path. The combined path is
                // validated once, so no intermediate overlap influences animation.
                let isolated = original.clone().with_pastes(vec![child.clone()]).map_err(|e| e.to_string())?;
                let range = isolated.paste_ranges(name).map_err(|e| e.to_string())?.0;
                if let Ok(path) = attachments::set_paste_domain(&isolated, name, [start.unwrap_or(range[0]), end.unwrap_or(range[1])]) {
                    *child = path.pastes()[0].clone();
                }
            }
            if let Ok(path) = original.clone().with_pastes(children.clone()) {
                rec.curve.path = path;
            } else {
                // Invalid user-authored overlap: preserve the valid base domains,
                // but don't discard independent scale animation.
                let mut fallback = original.pastes().to_vec();
                for (a,b) in fallback.iter_mut().zip(&children) { a.scale = b.scale; a.curve = b.curve.clone(); }
                rec.curve.path = original.clone().with_pastes(fallback).map_err(|e| e.to_string())?;
            }
        }
        file.validate().map_err(|e| e.to_string())?;
        if !object.transform.is_finite() { return Err("non-finite sampled native transform".into()); }
        Ok((object, file))
    }
}

/// The site belonging to a NURBS control must remain inside that control's
/// actual nonzero basis-function support. Searching the entire drawn contour
/// can incorrectly attach a CV to a visually close but unrelated branch.
/// Each nonzero knot span is searched independently, including cyclic spans
/// around the seam and both neighboring pieces of a shared corner control.
fn closest_point_on_owned_span(piece: &craft_nurbs::NurbsCurve, start: f64, end: f64, authored: anicraft_geom::Vec2, curve: &craft_nurbs::model::Curve, object: &NativeNurbsObject) -> Result<(f32, anicraft_geom::Vec2), String> {
    let at = |u: f64| -> Result<anicraft_geom::Vec2, String> {
        let point = piece.evaluate(u).map_err(|error| format!("NURBS binding evaluation failed: {error}"))?;
        let local = curve.xf * point;
        let stage = object.transform.apply(anicraft_geom::Vec2::new(local.x as f32, local.y as f32));
        if !stage.is_finite() { return Err("non-finite NURBS binding site".into()); }
        Ok(stage)
    };
    let mut best_at = at(start)?;
    let mut best_distance = (best_at - authored).dot(best_at - authored);
    let mut best_index = 0;
    const STEPS: usize = 12;
    for i in 1..=STEPS {
        let u = start + (end - start) * i as f64 / STEPS as f64;
        let candidate = at(u)?;
        let delta = candidate - authored;
        let distance = delta.dot(delta);
        if distance < best_distance { best_distance = distance; best_at = candidate; best_index = i; }
    }
    // Refine the best local interval and return an evaluated point, not the
    // straight-chord projection of a tessellated polyline segment.
    let mut lo = start + (end - start) * best_index.saturating_sub(1) as f64 / STEPS as f64;
    let mut hi = start + (end - start) * (best_index + 1).min(STEPS) as f64 / STEPS as f64;
    const RATIO: f64 = 0.618_033_988_749_894_9;
    for _ in 0..16 {
        let a = hi - (hi - lo) * RATIO;
        let b = lo + (hi - lo) * RATIO;
        let da = at(a)? - authored;
        let db = at(b)? - authored;
        if da.dot(da) <= db.dot(db) { hi = b; } else { lo = a; }
    }
    let refined = at((lo + hi) * 0.5)?;
    let delta = refined - authored;
    let distance = delta.dot(delta);
    if distance < best_distance { Ok((distance, refined)) } else { Ok((best_distance, best_at)) }
}

/// For each authored CV, select a point on the portions of the actual NURBS
/// boundary controlled by that CV. In joined paths a corner contributes to
/// two adjacent spline pieces; in periodic paths the support can wrap across
/// the seam. The piece-to-public-control permutation is serialized as
/// `control_start`; reading it avoids guessing ownership from coincident CVs.
pub fn owned_spline_attachments(curve: &craft_nurbs::model::Curve, object: &NativeNurbsObject) -> Result<Vec<anicraft_geom::Vec2>, String> {
    let path = &curve.path;
    let count = path.controls().len();
    if count == 0 { return Ok(Vec::new()); }
    let metadata = serde_json::to_value(path).map_err(|error| format!("NURBS binding topology read failed: {error}"))?;
    let control_start = metadata.get("control_start").and_then(serde_json::Value::as_u64).unwrap_or(0) as usize;
    if control_start >= count { return Err("invalid NURBS control order for bone binding".into()); }
    let controls: Vec<anicraft_geom::Vec2> = path.controls().iter().map(|cp| {
        let local = curve.xf * cp.position;
        object.transform.apply(anicraft_geom::Vec2::new(local.x as f32, local.y as f32))
    }).collect();
    if controls.iter().any(|p| !p.is_finite()) { return Err("non-finite authored NURBS controls".into()); }
    let mut best: Vec<Option<(f32, anicraft_geom::Vec2)>> = vec![None; count];
    let mut offset = 0usize;
    for piece in path.pieces() {
        let n = piece.controls().len();
        let degree = piece.degree();
        let knots = piece.knots();
        let span_end = n + if piece.is_periodic() { degree } else { 0 };
        // Visit each knot span once and only its p+1 owning basis controls.
        // Iterating all (control, span) pairs would be quadratic for a large
        // authored NURBS and could stall animation and weight previews.
        for k in degree..span_end {
            let start = knots[k].max(0.0);
            let end = knots[k + 1].min(1.0);
            if end - start <= f64::EPSILON { continue; }
            for basis in k - degree..=k {
                let local_index = basis % n;
                let raw_index = (offset + local_index) % count;
                let control_index = (raw_index + control_start) % count;
                let (distance, site) = closest_point_on_owned_span(piece, start, end, controls[control_index], curve, object)?;
                if best[control_index].is_none_or(|(old, _)| distance < old) { best[control_index] = Some((distance, site)); }
            }
        }
        offset += n - 1;
    }
    best.into_iter().enumerate().map(|(index, match_)| {
        match_.map(|(_, site)| site).ok_or_else(|| format!("NURBS control {index} has no owning spline span"))
    }).collect()
}

/// Authoritative on-curve bind site per control. Geodesic weights, deformed CVs,
/// and their weight-preview markers use the same mapping. The authored CVs
/// themselves remain unchanged in the stored document.
pub fn layer_curve_geodesic_sites_and_bindings(curve: &craft_nurbs::model::Curve, object: &NativeNurbsObject, segments: &[(armature::BoneId, anicraft_geom::Vec2, anicraft_geom::Vec2)]) -> Result<(Vec<anicraft_geom::Vec2>, Vec<crate::skin::Binding>), String> {
    layer_curve_geodesic_sites_and_bindings_with_attraction(curve, object, segments, &[])
}

pub fn layer_curve_geodesic_sites_and_bindings_with_attraction(curve: &craft_nurbs::model::Curve, object: &NativeNurbsObject, segments: &[(armature::BoneId, anicraft_geom::Vec2, anicraft_geom::Vec2)], radii: &[(armature::BoneId, f32, f32)]) -> Result<(Vec<anicraft_geom::Vec2>, Vec<crate::skin::Binding>), String> {
    let captures: Vec<crate::skin::Capture> = radii.iter().map(|&(bone, head, tail)| crate::skin::Capture::from_legacy(bone, head, tail)).collect();
    layer_curve_geodesic_sites_and_bindings_with_capture(curve, object, segments, &captures)
}

pub fn layer_curve_geodesic_sites_and_bindings_with_capture(curve: &craft_nurbs::model::Curve, object: &NativeNurbsObject, segments: &[(armature::BoneId, anicraft_geom::Vec2, anicraft_geom::Vec2)], captures: &[crate::skin::Capture]) -> Result<(Vec<anicraft_geom::Vec2>, Vec<crate::skin::Binding>), String> {
    layer_curve_sites_and_bindings_with_capture(curve, object, segments, captures, armature::SkinningMethod::Geodesic, armature::HARMONIC_DEFAULT_ITERATIONS, armature::HARMONIC_DEFAULT_OPEN_WIDTH)
}

type RigPoint = anicraft_geom::Vec2;
type PreparedSites = (Vec<RigPoint>, Vec<RigPoint>);

struct RigEntry<T> {
    path: craft_nurbs::NurbsPath,
    xf: craft_nurbs::geom::Affine,
    transform: anicraft_geom::Affine,
    sampling: crate::NativeSampling,
    boundary: bool,
    data: std::rc::Rc<T>,
}

type RigCache<T> = std::cell::RefCell<std::collections::VecDeque<RigEntry<T>>>;
thread_local! {
    static REFINED: RigCache<craft_nurbs::NurbsPath> = Default::default();
    static SITES: RigCache<PreparedSites> = Default::default();
}

// Only cache geometry. Pose and capture changes still reach the weight solver.
fn prepared<T: 'static>(
    cache: &'static std::thread::LocalKey<RigCache<T>>,
    curve: &craft_nurbs::model::Curve, object: &NativeNurbsObject, boundary: bool,
    build: impl FnOnce() -> Result<T, String>,
) -> Result<std::rc::Rc<T>, String> {
    cache.with(|cell| {
        let mut entries = cell.borrow_mut();
        if let Some(i) = entries.iter().position(|e| e.boundary == boundary &&
            e.transform == object.transform && e.xf == curve.xf &&
            e.sampling == object.sampling && e.path == curve.path) {
            let entry = entries.remove(i).expect("matched rig entry");
            let data = entry.data.clone();
            entries.push_front(entry);
            return Ok(data);
        }
        // Nested rig evaluation can re-enter the same thread-local cache.
        drop(entries);
        let data = std::rc::Rc::new(build()?);
        let mut entries = cell.borrow_mut();
        entries.truncate(11);
        entries.push_front(RigEntry { path: curve.path.clone(), xf: curve.xf,
            transform: object.transform, sampling: object.sampling, boundary, data: data.clone() });
        Ok(data)
    })
}

fn rig_boundary(curve: &craft_nurbs::model::Curve, object: &NativeNurbsObject) -> Result<Vec<RigPoint>, String> {
    let params = curve.path.control_parameters();
    let mut corners: Vec<_> = curve.path.corners().iter().map(|&i| params[i]).collect();
    corners.sort_by(f64::total_cmp);
    let metric = craft_nurbs::geom::Affine::new(object.transform.m.map(f64::from)) * curve.xf;
    let samples = curve.path.sample_by_length_with_parameters(metric, object.sampling.options(), &corners)
        .map_err(|e| format!("native rig boundary: {e}"))?;
    let points: Vec<_> = samples.iter().map(|s| {
        let p = curve.xf * s.point;
        object.transform.apply(RigPoint::new(p.x as f32, p.y as f32))
    }).collect();
    if points.len() < 3 { return Ok(points); }
    // Split independently at exact corner landmarks. Bound the work on
    // adversarial zigzags by retaining all remaining samples at depth 24.
    let mut keep = vec![false; points.len()];
    let mut stack = Vec::new();
    let mut start = 0;
    keep[0] = true;
    for (i, sample) in samples.iter().enumerate().skip(1) {
        if i + 1 == points.len() || corners.binary_search_by(|u| u.total_cmp(&sample.u)).is_ok() {
            keep[i] = true;
            stack.push((start, i, 0));
            start = i;
        }
    }
    let tol = (object.sampling.max_deviation_px as f32 * 0.25).min(0.1);
    while let Some((a, b, depth)) = stack.pop() {
        if b <= a + 1 { continue; }
        if depth >= 24 { keep[a..=b].fill(true); continue; }
        let axis = points[b] - points[a];
        let length2 = axis.dot(axis).max(f32::MIN_POSITIVE);
        let mut worst = tol * tol;
        let mut split = None;
        for i in a + 1..b {
            let v = points[i] - points[a];
            let d = v - axis * (v.dot(axis) / length2).clamp(0.0, 1.0);
            if d.dot(d) > worst { worst = d.dot(d); split = Some(i); }
        }
        if let Some(i) = split {
            keep[i] = true;
            stack.push((a, i, depth + 1));
            stack.push((i, b, depth + 1));
        }
    }
    let mut result: Vec<_> = points.iter().zip(keep).filter_map(|(&p, k)| k.then_some(p)).collect();
    result.dedup_by(|a, b| a.distance(*b) < 1e-5);
    if curve.path.is_periodic() && result.len() < 4 { return Ok(points); }
    Ok(result)
}

/// A single authoritative binding implementation for evaluated NURBS and the
/// asynchronous T-pose diagnostic, including the envelope of open curves.
pub fn layer_curve_sites_and_bindings_with_capture(curve: &craft_nurbs::model::Curve, object: &NativeNurbsObject, segments: &[(armature::BoneId, anicraft_geom::Vec2, anicraft_geom::Vec2)], captures: &[crate::skin::Capture], method: armature::SkinningMethod, iterations: u16, open_width: f32) -> Result<(Vec<anicraft_geom::Vec2>, Vec<crate::skin::Binding>), String> {
    let closed = curve.path.is_periodic();
    let need_boundary = closed || method == armature::SkinningMethod::Harmonic;
    let data = prepared(&SITES, curve, object, need_boundary, || {
        let sites = owned_spline_attachments(curve, object)?;
        let boundary = if need_boundary && !sites.is_empty() { rig_boundary(curve, object)? } else { Vec::new() };
        Ok((sites, boundary))
    })?;
    let (sites, mut boundary) = data.as_ref().clone();
    if sites.is_empty() { return Ok((sites, Vec::new())); }
    if !closed || boundary.len() < 3 {
        let bindings = if method == armature::SkinningMethod::Harmonic {
            crate::skin::open_curve_binding_domain(&boundary, open_width)
                .and_then(|domain| crate::skin::surface_harmonic_with_capture(&sites, &[domain], anicraft_geom::FillRule::NonZero, segments, captures, iterations))
                .unwrap_or_else(|| crate::skin::geodesic_polyline_bindings_with_capture(&sites, segments, false, captures))
        } else { crate::skin::geodesic_polyline_bindings_with_capture(&sites, segments, closed, captures) };
        return Ok((sites, bindings));
    }
    let contour = anicraft_geom::Polyline { points: std::mem::take(&mut boundary), closed: true };
    let bindings = if method == armature::SkinningMethod::Harmonic {
        crate::skin::surface_harmonic_with_capture(&sites, &[contour], anicraft_geom::FillRule::NonZero, segments, captures, iterations)
    } else { crate::skin::surface_geodesic_with_capture(&sites, &[contour], anicraft_geom::FillRule::NonZero, segments, captures) }
        .unwrap_or_else(|| crate::skin::geodesic_polyline_bindings_with_capture(&sites, segments, true, captures));
    Ok((sites, bindings))
}

/// Compatibility API for the deformation path: same weights/ordering as the
/// attachment visualization; the original CV positions are still deformed.
pub fn layer_curve_geodesic_bindings(curve: &craft_nurbs::model::Curve, object: &NativeNurbsObject, segments: &[(armature::BoneId, anicraft_geom::Vec2, anicraft_geom::Vec2)]) -> Result<Vec<crate::skin::Binding>, String> {
    layer_curve_geodesic_bindings_with_attraction(curve, object, segments, &[])
}

pub fn layer_curve_geodesic_bindings_with_attraction(curve: &craft_nurbs::model::Curve, object: &NativeNurbsObject, segments: &[(armature::BoneId, anicraft_geom::Vec2, anicraft_geom::Vec2)], radii: &[(armature::BoneId, f32, f32)]) -> Result<Vec<crate::skin::Binding>, String> {
    layer_curve_geodesic_sites_and_bindings_with_attraction(curve, object, segments, radii).map(|(_, bindings)| bindings)
}

pub fn layer_curve_geodesic_bindings_with_capture(curve: &craft_nurbs::model::Curve, object: &NativeNurbsObject, segments: &[(armature::BoneId, anicraft_geom::Vec2, anicraft_geom::Vec2)], captures: &[crate::skin::Capture]) -> Result<Vec<crate::skin::Binding>, String> {
    layer_curve_geodesic_sites_and_bindings_with_capture(curve, object, segments, captures).map(|(_, bindings)| bindings)
}

// Rig-only topology: this is a derived path, never an edit to the authored CurveFile.
// Insert rational NURBS knots (not interpolated polygon points), so the T-pose,
// colors, weights, corners, seams and every pasted child keep their exact source.
// Bone weights are evaluated at the *new* control sites in world/stage coordinates.
// The two budgets keep the geodesic solve and knot insertion tractable even for
// very long curves; large curves receive the best resolution within that budget.
const MAX_RIG_SPAN_PX: f64 = 12.0;
const MAX_RIG_EXTRA_CONTROLS: usize = 512;
const MAX_RIG_CONTROLS: usize = 1_024;

/// Choose insertion parameters from equal **cumulative contour lengths**, not
/// from each adaptive tessellation sample. A max-segment-length sampler also
/// splits at source knot boundaries, corners, and curvature hot spots: inserting
/// at all of those samples over-refines their neighbourhoods and can exhaust
/// the work budget before reaching the remainder of the contour.
///
/// The samples are monotonically ordered by parameter; length_px is measured
/// in stage units. Interpolation only inverts the sampled arclength map to
/// recover knot parameters. Knot insertion itself preserves the exact NURBS.
fn uniform_rig_parameters(samples: &[craft_nurbs::CurveSample], budget: usize) -> Vec<f64> {
    let length = samples.last().map_or(0.0, |s| s.length_px);
    if samples.len() < 2 || !length.is_finite() || length <= MAX_RIG_SPAN_PX || budget == 0 { return Vec::new(); }
    // Keep the insert count bounded *before* processing the contour. Even when
    // saturated, the allocation stays uniform across its entire length.
    let count = ((length / MAX_RIG_SPAN_PX).ceil() as usize).saturating_sub(1).min(budget);
    if count == 0 { return Vec::new(); }
    let spacing = length / (count + 1) as f64;
    let mut parameters = Vec::with_capacity(count);
    for i in 1..=count {
        let distance = spacing * i as f64;
        let upper = samples.partition_point(|sample| sample.length_px < distance).clamp(1, samples.len() - 1);
        let lower = upper - 1;
        let before = &samples[lower];
        let after = &samples[upper];
        let d = after.length_px - before.length_px;
        let fraction = if d > 0.0 { ((distance - before.length_px) / d).clamp(0.0, 1.0) } else { 0.0 };
        let u = before.u + (after.u - before.u) * fraction;
        // A zero-length span or a full-multiplicity corner can map targets to
        // identical parameters. Never spend the same knot twice.
        if u.is_finite() && u > 1e-9 && u < 1.0 - 1e-9 && parameters.last().is_none_or(|prev| u - *prev > 1e-10) {
            parameters.push(u);
        }
    }
    parameters
}

/// A private, frame-scoped bind/render mesh for the *base* curve. The authored
/// curve, stable CV indices (used by property keys), Debris records and pasted
/// subtrees are never changed. Call before geodesic weight evaluation.
pub fn layer_curve_bind_geometry(curve: &craft_nurbs::model::Curve, object: &NativeNurbsObject) -> Result<craft_nurbs::model::Curve, String> {
    let path = prepared(&REFINED, curve, object, false, || refine_for_rig(curve, object).map(|c| c.path))?;
    let mut result = curve.clone();
    result.path = path.as_ref().clone();
    Ok(result)
}

fn refine_for_rig(curve: &craft_nurbs::model::Curve, object: &NativeNurbsObject) -> Result<craft_nurbs::model::Curve, String> {
    let source = &curve.path;
    let capacity = MAX_RIG_CONTROLS.saturating_sub(source.controls().len()).min(MAX_RIG_EXTRA_CONTROLS);
    if capacity < 4 { return Ok(curve.clone()); }
    // Sampling on the BASE contour, not the composed/pasted silhouette: those
    // subcurves are not independent bind targets and must not consume its budget.
    let base = source.clone().with_pastes(Vec::new()).map_err(|e| e.to_string())?;
    let m = object.transform.m;
    let world = craft_nurbs::geom::Affine::new([m[0] as f64, m[1] as f64, m[2] as f64, m[3] as f64, m[4] as f64, m[5] as f64]);
    let metric = world * curve.xf;
    // The coarse pass cheaply estimates the length for an adaptive sampling
    // resolution. Fine sampling is only an arclength lookup; its samples are
    // NOT themselves insertion requests.
    let coarse = match base.sample_by_length(metric, craft_nurbs::SamplingOptions { max_segment_length_px: 64.0, max_deviation_px: 4.0 }) {
        Ok(value) => value,
        Err(_) => return Ok(curve.clone()),
    };
    let approximate_length = coarse.last().map_or(0.0, |sample| sample.length_px);
    if !approximate_length.is_finite() || approximate_length <= MAX_RIG_SPAN_PX { return Ok(curve.clone()); }
    let lookup_step = (approximate_length / 4_096.0).max(4.0);
    let samples = match base.sample_by_length(metric, craft_nurbs::SamplingOptions { max_segment_length_px: lookup_step, max_deviation_px: 0.75 }) {
        Ok(value) => value,
        Err(_) => coarse, // Keep a global arclength map even if fine sampling overflows.
    };
    // Reserve up to three controls for degree elevation when the source is a
    // line or a quadratic. Crucially, do not fill all capacity by inserting
    // every adaptive sampler breakpoint from the start of the curve.
    let parameters = uniform_rig_parameters(&samples, capacity.saturating_sub(3));
    if parameters.is_empty() { return Ok(curve.clone()); }
    let mut refined = base;
    let max_count = source.controls().len() + capacity;
    // Visit the middle of the length domain, then its quarters, eighths, etc.
    // If degree elevation on many corner pieces unexpectedly uses the budget,
    // even an early stop still covers the whole silhouette rather than only
    // the beginning. Exact knot insertion is independent of visit order.
    let mut intervals = std::collections::VecDeque::new();
    intervals.push_back((0usize, parameters.len()));
    while let Some((start, end)) = intervals.pop_front() {
        if start >= end { continue; }
        let mid = start + (end - start) / 2;
        let u = parameters[mid];
        intervals.push_back((start, mid));
        intervals.push_back((mid + 1, end));
        match refined.insert_vertex(u) {
            Ok(next) if next.controls().len() <= max_count => refined = next,
            Ok(_) | Err(craft_nurbs::NurbsError::Size) => break,
            Err(craft_nurbs::NurbsError::Multiplicity | craft_nurbs::NurbsError::Parameter) => continue,
            Err(_) => return Ok(curve.clone()),
        }
    }
    if refined.controls().len() == source.controls().len() { return Ok(curve.clone()); }
    let Ok(refined) = refined.with_pastes(source.pastes().to_vec()) else { return Ok(curve.clone()); };
    let mut result = curve.clone();
    result.path = refined;
    Ok(result)
}

/// The preview and the renderer must use the same root topology. When Debris
/// uses the root as a phase source, saved anchors have authored CV indices;
/// preserving them takes precedence over optional skin refinement.
pub fn layer_root_bind_geometry(file: &CurveFile, object: &NativeNurbsObject) -> Result<craft_nurbs::model::Curve, String> {
    let root = file.curve(file.root).ok_or("missing native root curve")?;
    if file.debris.iter().any(|binding| binding.phases.iter().any(|phase| phase.source == file.root)) {
        return Ok(root.clone());
    }
    layer_curve_bind_geometry(root, object)
}

/// A layer-wide rig affects only the base (root) NURBS of each CurveFile on
/// the artwork layer. Curves used as Debris sources are authored templates: they
/// must retain their original CVs and must not receive independent bone weights.
/// Debris instances are materialized after the deformed base has been evaluated.
/// No per-object Bone binding or Shape proxy is stored.
pub(crate) fn apply_layer_skeleton(file: &mut CurveFile, object: &NativeNurbsObject, arm: &armature::Armature, pose: &armature::Pose, delta_mush: bool) -> Result<(), String> {
    apply_pin_skeleton(file,object,arm,pose,false,delta_mush)
}

pub(crate) fn apply_pin_skeleton(file: &mut CurveFile, object: &NativeNurbsObject, arm: &armature::Armature, pose: &armature::Pose, authored_indices: bool, delta_mush: bool) -> Result<(), String> {
    LayerSkin::new(arm, pose).apply(file, object, authored_indices, delta_mush)
}

// Lifetime is one evaluated layer, including all stacking slots in that layer.
// None is a valid identity/T-pose, distinct from a legacy object without a rig.
pub(crate) struct LayerSkin<'a> {
    arm: &'a armature::Armature,
    data: Option<SkinData>,
}
struct SkinData {
    segments: Vec<(armature::BoneId, anicraft_geom::Vec2, anicraft_geom::Vec2)>,
    captures: Vec<crate::skin::Capture>,
    matrices: std::collections::HashMap<armature::BoneId, anicraft_geom::Affine>,
    circles: Vec<armature::BoneAt>,
    regions: crate::skin::BindRegionFields,
}
impl<'a> LayerSkin<'a> {
    pub(crate) fn new(arm: &'a armature::Armature, pose: &armature::Pose) -> Self {
        let _time = crate::render_perf::RIG.start();
        Self { arm, data: SkinData::prepare(arm, pose) }
    }

    pub(crate) fn apply(&self, file: &mut CurveFile, object: &NativeNurbsObject, authored_indices: bool, delta_mush: bool) -> Result<(), String> {
        let Some(SkinData { segments, captures, matrices, circles, regions }) = &self.data else { return Ok(()) };
        let arm = self.arm;
        let inv_object = object.transform.inverse().ok_or("non-invertible native object in layer rig")?;
        // Only the root curve is the layer-rig target. Additional CurveRecords are
        // source geometry (e.g. hidden Debris phases), not separate skin members.
        let root = file.root;
        let refined_root = if authored_indices { file.curve(root).ok_or("missing root")?.clone() } else { layer_root_bind_geometry(file, object)? };
        for rec in file.curves.iter_mut().filter(|record| record.id == root) {
            // The evaluated CurveFile is transient: enhance only the root's skin
            // geometry before computing weights; authored CV indices are untouched.
            rec.curve = refined_root.clone();
            let inv_curve = rec.curve.xf.inverse();
            if !inv_curve.as_coeffs().iter().all(|v| v.is_finite()) { return Err("non-invertible native curve in layer rig".into()); }
            let (sites, mut bindings) = layer_curve_sites_and_bindings_with_capture(&rec.curve, object, segments, captures, arm.skinning_method, arm.harmonic_iterations, arm.harmonic_open_width)?;
            regions.apply(sites, &mut bindings);
            // Evaluate every original control in stage space, then refine the transient
            // contour as one object. A point-by-point edit would hide neighbourhood
            // information from the rest-relative Delta Mush pass.
            let curve_xf = rec.curve.xf;
            let object_xf = object.transform;
            let rest = map_cv(rec.curve.path.controls(), 256, |_, cp| {
                let control = curve_xf * cp.position;
                object_xf.apply(anicraft_geom::Vec2::new(control.x as f32, control.y as f32))
            });
            let posed = map_cv(&rest, 64, |index, &point| {
                let mut offset = anicraft_geom::Vec2::ZERO;
                if let Some(binding) = bindings.get(index) {
                    for &crate::skin::Influence(bone, weight) in &binding.bones {
                        if let Some(matrix) = matrices.get(&bone) { offset = offset + (matrix.apply(point) - point) * weight; }
                    }
                }
                let moved = point + offset;
                moved + armature::pushup_displacement(circles, moved)
            });
            let smoothed = if delta_mush {
                let mut bound: Vec<bool> = bindings.iter().map(|binding| !binding.bones.is_empty()).collect();
                // Corners separate smoothing spans.
                for &i in rec.curve.path.corners() {
                    if let Some(flag) = bound.get_mut(i) { *flag = false; }
                }
                crate::skin::delta_mush_contour(&rest, &posed, &bound, rec.curve.path.is_periodic())
            } else { posed };
            if smoothed != rest {
                let controls = rec.curve.path.controls();
                let positions = map_cv(&smoothed, 256, |i, &moved| {
                    if moved == rest[i] { return controls[i].position; }
                    let local = inv_object.apply(moved);
                    inv_curve * Point::new(f64::from(local.x), f64::from(local.y))
                });
                rec.curve.path = rec.curve.path.with_control_positions(&positions).map_err(|e| e.to_string())?;
            }
        }
        file.validate().map_err(|e| e.to_string())
    }
}

impl SkinData {
    fn prepare(arm: &armature::Armature, pose: &armature::Pose) -> Option<Self> {
        // In T-pose the live editor must display authored NURBS immediately;
        // only the off-thread diagnostics recalculate rest-space bindings.
        if arm.t_pose { return None; }
        let segments = armature::layer_segments(arm);
        let captures = armature::layer_captures(arm);
        if segments.is_empty() { return None }
        // Shape instances, Native NURBS and FX exports must all use the same
        // scene-evaluated pose, including keyed motion, springs and clip effectors.
        let placed = armature::place(arm, &[], pose);
        let matrices: std::collections::HashMap<armature::BoneId, anicraft_geom::Affine> = arm.bones.iter().filter(|b| b.layer_joint)
            .filter_map(|b| placed.get(&b.child).copied().map(|m| (b.id, m))).collect();
        let circles = armature::active_layer_pushups(arm, pose);
        let active_pushups = !circles.is_empty();
        if matrices.values().all(|m| *m == anicraft_geom::Affine::IDENTITY) && !active_pushups { return None }
        Some(Self { segments, captures, matrices, circles, regions: crate::skin::BindRegionFields::new(arm) })
    }
}

/// Evaluate the modern host rig, or (only without a LayerRig) the old named
/// anchor deformation. Debris is resolved after the transient base curve.
pub(crate) fn apply_bone_anchors(file: &mut CurveFile, object: &NativeNurbsObject, document: &Document, timeline: &Timeline, frame: u32) -> Result<(), String> {
    if let crate::NativeOwner::Layer(host) = object.owner {
        if let Some(bones) = timeline.bone_sublayer(host) {
            if let Some(arm) = bones.bone_data_at(frame) {
                let pose = crate::eval::layer_rig_pose(document, timeline, bones, host, frame);
                return apply_layer_skeleton(file, object, arm, &pose, timeline.layer(host).is_none_or(|l| l.delta_mush));
            }
        }
    }
    apply_legacy_bone_anchors(file, object, timeline, frame)
}

/// Legacy anchors are not membership data for a LayerRig. A modern host owns
/// all of its artwork and exclusively uses the evaluated layer skeleton.
pub(crate) fn apply_legacy_bone_anchors(file: &mut CurveFile, object: &NativeNurbsObject, timeline: &Timeline, frame: u32) -> Result<(), String> {
    if object.anchors.is_empty() { return Ok(()); }
    let mut shifts = BTreeMap::<u64, Vec<([f64; 2], [f64; 2], f64)>>::new();
    for layer in &timeline.layers {
        if layer.is_layer_rig_at(frame) { continue; }
        let Some(arm) = layer.bone_data_at(frame) else { continue };
        if arm.t_pose || !object.anchors.iter().any(|a| arm.bone(a.bone).is_some()) { continue; }
        let Some((_, elements)) = crate::eval::evaluate_tweened(layer, frame, None) else { continue; };
        let rest_elements = elements.into_owned();
        let rest = armature::bones_at(arm, &rest_elements, &armature::Pose::default());
        let pose = armature::pose_at(layer, layer.displayed_frame(frame).unwrap_or(frame)).unwrap_or_default();
        let mut posed_elements = rest_elements.clone();
        armature::apply(arm, &mut posed_elements, &pose);
        let shown = armature::bones_at(arm, &posed_elements, &pose);
        for a in &object.anchors {
            let Some(p) = rest.iter().find(|b| b.id == a.bone) else { continue; };
            let Some(q) = shown.iter().find(|b| b.id == a.bone) else { continue; };
            // Tail motion is in layer coordinates. Reverse the object's local transform.
            let delta = q.tail - p.tail;
            let inverse = object.transform.inverse().ok_or("non-invertible native object transform for bone anchor")?;
            let local = inverse.apply_vector(delta);
            if !local.x.is_finite() || !local.y.is_finite() { return Err("non-finite native bone displacement".into()); }
            shifts.entry(a.curve).or_default().push((a.position, [f64::from(local.x), f64::from(local.y)], a.radius));
        }
    }
    for curve in &mut file.curves {
        let Some(anchors) = shifts.get(&curve.id.0) else { continue; };
        // A curve may have its own authored affine transform. Project the bone displacement
        // into the path's control frame; do not bend CVs in the wrong coordinate space.
        let inverse_curve = curve.curve.xf.inverse();
        if !inverse_curve.as_coeffs().iter().all(|v| v.is_finite()) { return Err("non-invertible native curve transform for bone anchors".into()); }
        let native_origin = inverse_curve * Point::new(0.0, 0.0);
        let updates = map_cv(curve.curve.path.controls(), 64, |_, control| {
            let mut cp = (*control).clone();
            let mut dx = 0.0;
            let mut dy = 0.0;
            let mut total = 0.0;
            for (position, offset, radius) in anchors {
                let d = (cp.position.x - position[0]).hypot(cp.position.y - position[1]);
                if d < *radius {
                    let k = (1.0 - d / radius).powi(2);
                    let path_offset = inverse_curve * Point::new(offset[0], offset[1]);
                    dx += (path_offset.x - native_origin.x) * k;
                    dy += (path_offset.y - native_origin.y) * k;
                    total += k;
                }
            }
            if total > 0.0 {
                let scale = 1.0 / total.max(1.0);
                cp.position = Point::new(cp.position.x + dx * scale, cp.position.y + dy * scale);
                Some(cp)
            } else { None }
        });
        // Keep the existing ordered path edits and validation semantics.
        for (index, update) in updates.into_iter().enumerate() {
            if let Some(cp) = update {
                curve.curve.path = curve.curve.path.set_control(index, cp).map_err(|e| e.to_string())?;
            }
        }
    }
    file.validate().map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use anicraft_geom::Affine;
    use crate::{NativeOwner, NativePlacement, NativeRepresentation, LayerId};
    use craft_nurbs::{ControlPoint, NurbsPath, model::{Curve, Appearance, StrokeStyle}, color::{Color, Paint}};
    fn authored() -> NativeNurbsObject {
        let mut a = ControlPoint::new(Point::new(8.0, 10.0), 1.0);
        a.color = [0.9, 0.15, 0.4, 0.0];
        let b = ControlPoint::new(Point::new(20.0, 12.0), 2.0);
        let curve = Curve { path: NurbsPath::from_controls(vec![a, b]).expect("path"), xf: craft_nurbs::geom::Affine::IDENTITY,
            appearance: Appearance { fill: Paint::None, stroke: StrokeStyle::new(Paint::solid(Color::WHITE), 2.0) }, colored: None, opacity: 1.0, visible: true };
        NativeNurbsObject { id: 17, owner: NativeOwner::Layer(LayerId(19)), keyed: false, visible: true,
            transform: Affine::IDENTITY, opacity: 1.0, sampling: crate::NativeSampling::default(), placement: NativePlacement::AboveTimeline, stack_position: None,
            curve_file: serde_json::to_value(CurveFile::new(curve)).expect("json"), frame_curve_files: BTreeMap::new(), tracks: Vec::new(),
            instance_overrides: BTreeMap::new(), anchors: Vec::new(), representation: NativeRepresentation::ColoredNurbs, components: Vec::new(), inactive_colored: BTreeMap::new(), sampled_debris_colors: BTreeMap::new(), region_styles: BTreeMap::new(), sampled_region_style: None }
    }
    fn attachment_line(points: &[(f64,f64)]) -> NurbsPath {
        NurbsPath::from_controls(points.iter().map(|&(x,y)| ControlPoint::new(Point::new(x,y),1.0)).collect()).unwrap()
    }
    fn attachment_track(target: NativeTarget, channel: NativeChannel, a: f32, b: f32) -> NativeTrack {
        NativeTrack { target, channel, keys: vec![PropertyKey {frame:1,value:a,ease:crate::Easing::Linear}, PropertyKey {frame:11,value:b,ease:crate::Easing::Linear}] }
    }
    #[test]
    fn pasted_domain_and_scale_are_keyed_without_crossing_other_contours() {
        use craft_nurbs::nurbs::PasteMode;
        let mut object = authored();
        let mut file = object.typed_curve_file().unwrap();
        let root = &mut file.curves[0].curve;
        root.path = attachment_line(&[(0.0,0.0),(100.0,0.0)])
            .paste_curve(attachment_line(&[(10.0,0.0),(15.0,10.0),(20.0,0.0)]),"first".into(),PasteMode::Normalized,1.0).unwrap()
            .paste_curve(attachment_line(&[(55.0,0.0),(60.0,10.0),(65.0,0.0)]),"second".into(),PasteMode::Normalized,1.0).unwrap();
        let original = root.path.paste_ranges("first").unwrap().0;
        object.curve_file = serde_json::to_value(&file).unwrap();
        let target = NativeTarget::Paste {curve:file.root.0,name_id:attachments::paste_id("first")};
        object.tracks = vec![attachment_track(target,NativeChannel::AttachmentStart,0.1,0.45),attachment_track(target,NativeChannel::AttachmentEnd,0.2,0.60),attachment_track(target,NativeChannel::PasteScale,1.0,2.0)];
        let (_, mid) = object.sampled(6.0,None).unwrap();
        let path = &mid.curve(mid.root).unwrap().path;
        let domain = path.paste_ranges("first").unwrap().0;
        assert!((domain[0]-0.275).abs()<1e-6 && (domain[1]-0.4).abs()<1e-6);
        assert!((path.pastes()[0].scale-1.5).abs()<1e-6);
        let (_, conflict) = object.sampled(11.0,None).unwrap();
        let range = conflict.curve(conflict.root).unwrap().path.paste_ranges("first").unwrap().0;
        assert!((range[0]-original[0]).abs()<1e-6 && (range[1]-original[1]).abs()<1e-6);
        assert_eq!(object.typed_curve_file().unwrap(), file);
    }
    #[test]
    fn sibling_domains_are_sampled_as_one_final_state() {
        use craft_nurbs::nurbs::PasteMode;
        let mut object = authored();
        let mut file = object.typed_curve_file().unwrap();
        file.curves[0].curve.path = attachment_line(&[(0.0,0.0),(100.0,0.0)])
            .paste_curve(attachment_line(&[(10.0,0.0),(15.0,10.0),(20.0,0.0)]),"first".into(),PasteMode::Normalized,1.0).unwrap()
            .paste_curve(attachment_line(&[(30.0,0.0),(35.0,10.0),(40.0,0.0)]),"second".into(),PasteMode::Normalized,1.0).unwrap();
        object.curve_file = serde_json::to_value(&file).unwrap();
        let first = NativeTarget::Paste {curve:file.root.0,name_id:attachments::paste_id("first")};
        let second = NativeTarget::Paste {curve:file.root.0,name_id:attachments::paste_id("second")};
        object.tracks = vec![attachment_track(first,NativeChannel::AttachmentStart,0.1,0.5),attachment_track(first,NativeChannel::AttachmentEnd,0.2,0.6),
            attachment_track(second,NativeChannel::AttachmentStart,0.3,0.7),attachment_track(second,NativeChannel::AttachmentEnd,0.4,0.8)];
        let (_, mid) = object.sampled(6.0,None).unwrap();
        for (target,expected) in [(first,[0.3,0.4]),(second,[0.5,0.6])] {
            let (_, range) = attachments::attachment_domain(&mid,target).unwrap();
            assert!(range.iter().zip(expected).all(|(a,b)| (*a-b).abs()<1e-6));
        }
        // Snapshot-only native files must also animate, without explicit tracks.
        object.tracks.clear();
        let mut next = file.clone();
        let path = next.curves[0].curve.path.clone().update_paste("second",Some([0.7,0.8]),Some(2.0)).unwrap()
            .update_paste("first",Some([0.5,0.6]),Some(3.0)).unwrap();
        next.curves[0].curve.path = path;
        object.frame_curve_files.insert(11,serde_json::to_value(next).unwrap());
        let (_, mid) = object.sampled(6.0,None).unwrap();
        let (_, range) = attachments::attachment_domain(&mid,first).unwrap();
        assert!((range[0]-0.3).abs()<1e-6 && (range[1]-0.4).abs()<1e-6);
        assert!((mid.curves[0].curve.path.pastes()[0].scale-2.0).abs()<1e-6);
    }
    #[test]
    fn debris_domains_phase_scale_offset_and_color_use_native_tracks() {
        use craft_nurbs::{CurveRecord, DebrisBinding, DebrisPhase, DebrisDisplay, nurbs::debris::DebrisAnchor};
        let mut object = authored();
        let mut file = object.typed_curve_file().unwrap();
        let source = file.curves[0].curve.clone();
        file.curves.push(CurveRecord {id:NodeId(2),name:"source".into(),curve:source.clone()});
        file.debris.push(DebrisBinding { cutout: false, id:NodeId(3),name:"debris".into(),base:file.root,phases:vec![DebrisPhase {key:0.0,source:NodeId(2),reference:source.path.clone(),bind_scale:1.0,bind_offset:0.0,bind_map:[0.0,1.0],anchors:[0.2,0.4].map(|u| DebrisAnchor{u,tangent:0.0,normal:5.0}).to_vec(),signature:0}],blend:0.0,scale:1.0,offset:0.0,map:[0.0,1.0],display:DebrisDisplay::Normal});
        object.curve_file = serde_json::to_value(&file).unwrap();
        let target=NativeTarget::Debris(3);
        object.tracks=vec![attachment_track(target,NativeChannel::AttachmentStart,0.2,0.5),attachment_track(target,NativeChannel::AttachmentEnd,0.4,0.8),attachment_track(target,NativeChannel::DebrisBlend,0.0,1.0),attachment_track(target,NativeChannel::DebrisScale,1.0,3.0),attachment_track(target,NativeChannel::DebrisOffset,0.0,10.0),attachment_track(target,NativeChannel::DebrisRed,0.0,1.0),attachment_track(target,NativeChannel::DebrisAlpha,1.0,0.0)];
        let (shown,sampled)=object.sampled(6.0,None).unwrap();
        let b=&sampled.debris[0];
        let range=attachments::debris_domain(&sampled,b).unwrap();
        assert!((range[0]-0.35).abs()<1e-6 && (range[1]-0.6).abs()<1e-6);
        assert_eq!((b.blend,b.scale,b.offset),(0.5,2.0,5.0));
        assert_eq!(shown.sampled_debris_colors[&3],[0.5,1.0,1.0,0.5]);
        assert_eq!(sampled.curves[1].curve,source);
        let restored:NativeNurbsObject=serde_json::from_value(serde_json::to_value(&object).unwrap()).unwrap();
        assert_eq!(restored.sampled(6.0,None).unwrap().0.sampled_debris_colors,shown.sampled_debris_colors);
    }
    #[test]
    fn rig_knot_targets_are_even_in_arclength_not_parameter() {
        // The source is parametrized very unevenly; the lookup also has extra
        // curvature samples in the first small portion of its length.
        let samples = [
            craft_nurbs::CurveSample { u: 0.0, point: Point::new(0.0, 0.0), length_px: 0.0 },
            craft_nurbs::CurveSample { u: 0.01, point: Point::new(1.0, 0.0), length_px: 1.0 },
            craft_nurbs::CurveSample { u: 0.02, point: Point::new(2.0, 0.0), length_px: 2.0 },
            craft_nurbs::CurveSample { u: 0.2, point: Point::new(20.0, 0.0), length_px: 20.0 },
            craft_nurbs::CurveSample { u: 1.0, point: Point::new(120.0, 0.0), length_px: 120.0 },
        ];
        let targets = uniform_rig_parameters(&samples, 3);
        assert_eq!(targets.len(), 3);
        // A saturated budget must cover all quarters of the contour instead
        // of using all three slots in the first 20 stage units.
        assert!(targets[0] > 0.2 && targets[0] < targets[1]);
        assert!(targets[1] < targets[2] && targets[2] < 1.0);
        let lengths: Vec<f64> = targets.iter().map(|u| 20.0 + (u - 0.2) * 125.0).collect();
        assert!(lengths.windows(2).all(|pair| (pair[1] - pair[0] - 30.0).abs() < 1e-8));
    }

    #[test]
    fn layer_rig_refinement_preserves_exact_shape_colors_and_authored_cv_indices() {
        let mut object = authored();
        let mut file = object.typed_curve_file().expect("native curve");
        let mut a = ControlPoint::new(Point::new(0.0, 0.0), 1.0);
        a.color = [0.9, 0.2, 0.7, 0.0]; // invisible RGB is still authored data
        let mut b = ControlPoint::new(Point::new(240.0, 0.0), 1.0);
        b.color = [0.1, 0.8, 0.4, 0.0];
        file.curves[0].curve.path = NurbsPath::from_controls(vec![a, b]).expect("long line");
        object.curve_file = serde_json::to_value(&file).expect("authored JSON");
        let original = file.curves[0].curve.clone();
        let refined = layer_curve_bind_geometry(&original, &object).expect("derived skin geometry");
        assert!(refined.path.controls().len() >= 16, "a sparse 240px span needs additional bone controls");
        assert!(refined.path.controls().len() <= MAX_RIG_CONTROLS);
        // An inserted cubic control polygon on a straight segment should not
        // still contain a sparse tail after saturating early adaptive samples.
        let gaps: Vec<f64> = refined.path.controls().windows(2).map(|pair| pair[0].position.distance(pair[1].position)).collect();
        assert!(gaps.iter().all(|gap| *gap < MAX_RIG_SPAN_PX * 1.75), "derived straight contour has an uneven control gap");
        assert!(refined.path.controls().iter().all(|cp| cp.color[3] == 0.0));
        for i in 0..=200 {
            let u = i as f64 / 200.0;
            let source = original.path.evaluate(u).expect("source point");
            let result = refined.path.evaluate(u).expect("refined point");
            assert!(source.distance(result) < 1e-7, "shape changed at parameter {u}");
            let source_color = original.path.evaluate_color(u, false).expect("authored color");
            let result_color = refined.path.evaluate_color(u, false).expect("refined color");
            for c in 0..4 { assert!((source_color[c] - result_color[c]).abs() < 1e-7); }
        }
        assert_eq!(object.typed_curve_file().expect("authoring").curves[0].curve.path.controls(), &[a, b]);
    }

    #[test]
    fn layer_rig_refinement_retains_pasted_children_and_periodic_corners() {
        let object = authored();
        let base = NurbsPath::from_controls(vec![
            ControlPoint::new(Point::new(0.0, 0.0), 1.0),
            ControlPoint::new(Point::new(280.0, 0.0), 1.0),
        ]).expect("base");
        let child = NurbsPath::from_controls(vec![
            ControlPoint::new(Point::new(60.0, 0.0), 1.0),
            ControlPoint::new(Point::new(100.0, 35.0), 1.0),
            ControlPoint::new(Point::new(160.0, 0.0), 1.0),
        ]).expect("pasted child");
        let attached = base.paste_curve(child, "bump".into(), craft_nurbs::PasteMode::Normalized, 1.0).expect("attached path");
        let mut curve = object.typed_curve_file().expect("source").curves[0].curve.clone();
        curve.path = attached.clone();
        let refined = layer_curve_bind_geometry(&curve, &object).expect("refined pasted path");
        assert!(refined.path.controls().len() > curve.path.controls().len());
        assert_eq!(refined.path.pastes(), curve.path.pastes(), "pasted subtree/anchors must remain authored");
        for i in 0..=100 {
            let u = i as f64 / 100.0;
            assert!(refined.path.evaluate(u).unwrap().distance(attached.evaluate(u).unwrap()) < 1e-6);
            assert!(refined.path.evaluate_composed(u).unwrap().distance(attached.evaluate_composed(u).unwrap()) < 1e-4);
        }
        let periodic = NurbsPath::with_topology(vec![
            ControlPoint::new(Point::new(0.0, 0.0), 1.0),
            ControlPoint::new(Point::new(150.0, 0.0), 1.0),
            ControlPoint::new(Point::new(220.0, 60.0), 1.0),
            ControlPoint::new(Point::new(150.0, 120.0), 1.0),
            ControlPoint::new(Point::new(0.0, 120.0), 1.0),
            ControlPoint::new(Point::new(-50.0, 60.0), 1.0),
        ], vec![2, 4], true).expect("periodic corners");
        curve.path = periodic.clone();
        let refined = layer_curve_bind_geometry(&curve, &object).expect("periodic skin");
        assert!(refined.path.is_periodic());
        assert!(refined.path.controls().len() >= periodic.controls().len());
        for i in 0..=100 {
            let u = i as f64 / 100.0;
            assert!(refined.path.evaluate(u).unwrap().distance(periodic.evaluate(u).unwrap()) < 1e-5, "periodic seam changed at {u}");
        }
    }

    #[test]
    fn attachment_never_jumps_to_a_nearby_unrelated_branch() {
        let mut obj = authored();
        let mut file = obj.typed_curve_file().expect("NURBS");
        // Control 1 is close to the final branch, but the final branch
        // is outside its basis support [U1, U5] = [0, 0.4]. A nearest
        // projection on the entire curve would produce the wrong bind.
        let controls = [(17.8, -5.0), (-65.2, -69.0), (-2.8, 59.1), (24.2, -85.6),
            (-43.0, 54.4), (15.2, 69.9), (-47.1, 36.2), (-77.1, -80.2)];
        file.curves[0].curve.path = NurbsPath::from_controls(controls.iter().map(|&(x, y)| ControlPoint::new(Point::new(x, y), 1.0)).collect()).expect("folded spline");
        obj.curve_file = serde_json::to_value(&file).expect("JSON");
        let path = &file.curves[0].curve.path;
        let sites = owned_spline_attachments(&file.curves[0].curve, &obj).expect("owned sites");
        let piece = &path.pieces()[0];
        let authored_control = anicraft_geom::Vec2::new(-65.2, -69.0);
        let support_hi = piece.knots()[1 + piece.degree() + 1];
        let support_distance = (0..=250).map(|i| piece.evaluate(support_hi * i as f64 / 250.0).expect("evaluate"))
            .map(|p| anicraft_geom::Vec2::new(p.x as f32, p.y as f32).distance(sites[1]))
            .fold(f32::INFINITY, f32::min);
        let unrelated_end_distance = (900..=1000).map(|i| piece.evaluate(i as f64 / 1000.0).expect("evaluate"))
            .map(|p| anicraft_geom::Vec2::new(p.x as f32, p.y as f32).distance(authored_control))
            .fold(f32::INFINITY, f32::min);
        assert!(support_distance < 0.3, "site must remain on its own knot-support intervals");
        assert!(sites[1].distance(authored_control) > unrelated_end_distance * 2.0,
            "an unrelated nearby branch must not steal the control's attachment");
    }

    #[test]
    fn shared_corner_control_attaches_to_an_adjacent_piece() {
        let mut obj = authored();
        let mut file = obj.typed_curve_file().expect("NURBS");
        let controls = [(0.0, 0.0), (30.0, 60.0), (70.0, 0.0), (110.0, 60.0), (160.0, 0.0)];
        file.curves[0].curve.path = NurbsPath::with_topology(controls.iter().map(|&(x,y)| ControlPoint::new(Point::new(x, y), 1.0)).collect(), vec![2], false).expect("two corner pieces");
        obj.curve_file = serde_json::to_value(&file).expect("JSON");
        let sites = owned_spline_attachments(&file.curves[0].curve, &obj).expect("corner attachment");
        assert_eq!(sites.len(), controls.len());
        assert!(sites[2].distance(anicraft_geom::Vec2::new(70.0, 0.0)) < 1e-4, "shared corner is on both adjacent pieces");
    }

    #[test]
    fn rotated_periodic_corners_keep_their_public_control_ids() {
        let mut obj = authored();
        let mut file = obj.typed_curve_file().expect("NURBS");
        let controls = [(0.0, 0.0), (50.0, 0.0), (80.0, 30.0), (65.0, 90.0),
            (5.0, 80.0), (-30.0, 35.0)];
        file.curves[0].curve.path = NurbsPath::with_topology(controls.iter().map(|&(x,y)| ControlPoint::new(Point::new(x,y), 1.0)).collect(), vec![2, 4], true).expect("periodic corners");
        obj.curve_file = serde_json::to_value(&file).expect("JSON");
        let sites = owned_spline_attachments(&file.curves[0].curve, &obj).expect("ordered attachments");
        assert_eq!(sites.len(), controls.len());
        for &index in &[2, 4] {
            let (x, y) = controls[index];
            assert!(sites[index].distance(anicraft_geom::Vec2::new(x as f32, y as f32)) < 0.01,
                "a corner must retain its own public ID after cyclic reorder");
        }
    }

    #[test]
    fn periodic_control_support_wraps_across_parameter_seam() {
        let mut obj = authored();
        let mut file = obj.typed_curve_file().expect("NURBS");
        let controls = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)];
        file.curves[0].curve.path = NurbsPath::with_topology(controls.iter().map(|&(x,y)| ControlPoint::new(Point::new(x,y), 1.0)).collect(), Vec::new(), true).expect("periodic path");
        obj.curve_file = serde_json::to_value(&file).expect("JSON");
        let sites = owned_spline_attachments(&file.curves[0].curve, &obj).expect("periodic attachment");
        assert_eq!(sites.len(), controls.len());
        assert!(sites.iter().all(|p| p.is_finite()));
    }

    #[test]
    fn nurbs_binding_and_preview_sites_are_the_same_real_curve_locations() {
        let mut object = authored();
        let mut file = object.typed_curve_file().expect("native source");
        let controls = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)];
        file.curves[0].curve.path = NurbsPath::with_topology(controls.iter().map(|&(x,y)| ControlPoint::new(Point::new(x,y), 1.0)).collect(), Vec::new(), true).expect("periodic path");
        object.curve_file = serde_json::to_value(&file).expect("source JSON");
        let original_json = object.curve_file.clone();
        let curve = &file.curves[0].curve;
        let (sites, bindings) = layer_curve_geodesic_sites_and_bindings(curve, &object, &[]).expect("binding sites");
        assert_eq!(sites.len(), controls.len());
        assert_eq!(bindings.len(), controls.len());
        let evaluated = curve.path.sample_by_length(curve.xf, object.sampling.options()).expect("sample curve");
        let evaluated: Vec<_> = evaluated.iter().map(|s| anicraft_geom::Vec2::new(s.point.x as f32, s.point.y as f32)).collect();
        for site in &sites {
            let nearest = evaluated.windows(2).map(|segment| {
                let axis = segment[1] - segment[0];
                let t = ((*site - segment[0]).dot(axis) / axis.dot(axis).max(1e-12)).clamp(0.0, 1.0);
                (segment[0] + axis * t).distance(*site)
            }).fold(f32::INFINITY, f32::min);
            assert!(nearest < 0.1, "binding site must lie on the evaluated curve");
        }
        assert!(sites.iter().zip(controls).any(|(site, &(x,y))| site.distance(anicraft_geom::Vec2::new(x as f32,y as f32)) > 1.0), "binding sites should not simply duplicate the control polygon");
        assert_eq!(object.curve_file, original_json);
        assert_eq!(layer_curve_geodesic_bindings(curve, &object, &[]).expect("deformation weights"), bindings);
    }

    #[test]
    fn layer_rig_deforms_base_without_binding_hidden_debris_source() {
        use craft_nurbs::{CurveRecord, DebrisBinding, DebrisDisplay, DebrisPhase};
        let mut object = authored();
        let mut file = object.typed_curve_file().expect("base curve");
        // A sparse base makes the before/after CV count observable.
        file.curves[0].curve.path = NurbsPath::from_controls(vec![
            ControlPoint::new(Point::new(8.0, 10.0), 1.0),
            ControlPoint::new(Point::new(180.0, 10.0), 1.0),
        ]).expect("long rig base");
        let root = file.curve(file.root).expect("root").clone();
        let mut source = root.clone();
        source.visible = false;
        source.path = NurbsPath::from_controls(vec![
            ControlPoint::new(Point::new(10.0, 25.0), 1.0),
            ControlPoint::new(Point::new(24.0, 30.0), 1.0),
        ]).expect("source path");
        file.curves.push(CurveRecord { id: NodeId(2), name: "hidden Debris source".into(), curve: source.clone() });
        file.debris.push(DebrisBinding { cutout: false, id: NodeId(3), name: "materialized Debris".into(), base: file.root,
            phases: vec![DebrisPhase { key: 0.0, source: NodeId(2), reference: root.path.clone(),
                bind_scale: 1.0, bind_offset: 0.0, bind_map: [0.0, 1.0], anchors: Vec::new(), signature: 0 }],
            blend: 0.0, scale: 1.0, offset: 0.0, map: [0.0, 1.0], display: DebrisDisplay::Normal });
        file.validate().expect("valid CurveFile with a hidden Debris source");
        object.curve_file = serde_json::to_value(&file).expect("authored file");
        let authored_json = object.curve_file.clone();
        let before_base = file.curve(file.root).expect("base").path.controls().to_vec();
        let before_source = file.curve(NodeId(2)).expect("source").path.controls().to_vec();
        let mut bone = armature::Bone::new(armature::BoneId(77), crate::ElementId(81), crate::ElementId(82),
            anicraft_geom::Vec2::new(0.0, 0.0), anicraft_geom::Vec2::new(60.0, 0.0), Affine::IDENTITY);
        bone.layer_joint = true;
        let mut rig = crate::Layer::new(LayerId(20), "Bones");
        rig.kind = crate::LayerKind::Armature;
        rig.parent = Some(LayerId(19));
        rig.layer_rig = Some(std::sync::Arc::new(crate::LayerRig(armature::Armature {
            bones: vec![bone], ..Default::default()
        })));
        rig.keyframe_mut(0).expect("rig key").pose.set(armature::BoneId(77), 0.65);
        let timeline = Timeline { layers: vec![
            std::sync::Arc::new(crate::Layer::new(LayerId(19), "Artwork")),
            std::sync::Arc::new(rig),
        ] };
        apply_bone_anchors(&mut file, &object, &Document::default(), &timeline, 0).expect("evaluated frame");
        assert!(file.curve(file.root).expect("deformed base").path.controls().len() > before_base.len(),
            "a posed long NURBS must acquire transient render/bind controls");
        assert!(file.curve(file.root).expect("deformed base").path.controls().iter()
            .zip(before_base.iter()).any(|(now, old)| now.position != old.position),
            "the root curve must receive the joint pose");
        assert_eq!(file.curve(NodeId(2)).expect("source after rig").path.controls(), before_source.as_slice(),
            "a Debris source must not receive any independent bone deformation");
        assert_eq!(file.debris[0].phases[0].source, NodeId(2));
        assert_eq!(object.curve_file, authored_json, "evaluation must not rewrite the authored source");
    }

    #[test]
    fn debris_phase_using_root_as_source_retains_its_saved_cv_binding_indices() {
        use craft_nurbs::{DebrisBinding, DebrisDisplay, DebrisPhase};
        let object = authored();
        let mut file = object.typed_curve_file().expect("root");
        file.curves[0].curve.path = NurbsPath::from_controls(vec![
            ControlPoint::new(Point::new(0.0, 0.0), 1.0),
            ControlPoint::new(Point::new(240.0, 0.0), 1.0),
        ]).expect("long root");
        let source = file.curve(file.root).expect("source").clone();
        let anchors = [0.0, 1.0].map(|u| craft_nurbs::nurbs::debris::DebrisAnchor { u, tangent: 0.0, normal: 0.0 }).to_vec();
        file.debris.push(DebrisBinding { cutout: false, id: NodeId(3), name: "root-phase".into(), base: file.root,
            phases: vec![DebrisPhase { key: 0.0, source: file.root, reference: source.path.clone(),
                bind_scale: 1.0, bind_offset: 0.0, bind_map: [0.0, 1.0], anchors, signature: 0 }],
            blend: 0.0, scale: 1.0, offset: 0.0, map: [0.0, 1.0], display: DebrisDisplay::Normal });
        file.validate().expect("valid root-source Debris");
        let mut bone = armature::Bone::new(armature::BoneId(77), crate::ElementId(81), crate::ElementId(82),
            anicraft_geom::Vec2::new(0.0, 0.0), anicraft_geom::Vec2::new(60.0, 0.0), Affine::IDENTITY);
        bone.layer_joint = true;
        let mut rig = crate::Layer::new(LayerId(20), "Bones");
        rig.kind = crate::LayerKind::Armature;
        rig.parent = Some(LayerId(19));
        rig.layer_rig = Some(std::sync::Arc::new(crate::LayerRig(armature::Armature { bones: vec![bone], ..Default::default() })));
        rig.keyframe_mut(0).expect("rig pose").pose.set(armature::BoneId(77), 0.65);
        let timeline = Timeline { layers: vec![
            std::sync::Arc::new(crate::Layer::new(LayerId(19), "Artwork")), std::sync::Arc::new(rig),
        ] };
        apply_bone_anchors(&mut file, &object, &Document::default(), &timeline, 0).expect("deformed root with saved source anchors");
        assert_eq!(file.curve(file.root).unwrap().path.controls().len(), source.path.controls().len());
        assert_eq!(file.debris[0].phases[0].anchors.len(), source.path.controls().len());
        file.validate().expect("Debris links survive layer rig");
    }

    fn key(frame: u32, value: f32) -> PropertyKey { PropertyKey { frame, value, ease: crate::Easing::Linear } }

    #[test]
    fn frame_channels_preserve_authoring_and_alpha_zero_rgb() {
        let mut obj = authored();
        let original = obj.curve_file.clone();
        obj.tracks = vec![NativeTrack { target: NativeTarget::Object, channel: NativeChannel::X,
            keys: vec![key(1, 0.0), key(11, 100.0)] },
            NativeTrack { target: NativeTarget::Curve(1), channel: NativeChannel::Red,
                keys: vec![key(1, 0.8), key(11, 0.5)] }];
        let (at, file) = obj.sampled(6.0, None).expect("sample");
        assert!((at.transform.m[4] - 50.0).abs() < 0.01);
        let points = file.curve(NodeId(1)).expect("root").path.controls();
        assert_eq!(points[0].color[3], 0.0);
        assert!((points[0].color[0] - 0.65).abs() < 0.001);
        assert_eq!(obj.curve_file, original);
    }

    #[test]
    fn instance_override_does_not_duplicate_or_mutate_symbol_authoring() {
        let mut obj = authored();
        obj.tracks.push(NativeTrack { target: NativeTarget::Object, channel: NativeChannel::Opacity,
            keys: vec![key(1, 0.8)] });
        obj.instance_overrides.insert(77, vec![NativeTrack { target: NativeTarget::Object,
            channel: NativeChannel::Opacity, keys: vec![key(1, 0.25)] }]);
        let original = obj.curve_file.clone();
        assert_eq!(obj.sampled(1.0, Some(77)).expect("instance").0.opacity, 0.25);
        assert_eq!(obj.sampled(1.0, Some(78)).expect("other").0.opacity, 0.8);
        assert_eq!(obj.curve_file, original);
        let encoded = serde_json::to_string(&obj).expect("serialize");
        let restored: NativeNurbsObject = serde_json::from_str(&encoded).expect("deserialize");
        assert_eq!(restored, obj);
    }

    #[test]
    fn existing_appearance_snapshots_interpolate_without_modifying_authored_keys() {
        let mut object = authored();
        let mut base = object.typed_curve_file().unwrap();
        let curve = &mut base.curves[0].curve;
        curve.appearance.fill = Paint::solid(Color::rgb(1.0,0.0,0.0));
        curve.appearance.stroke.paint = Paint::solid(Color::BLACK);
        curve.colored = Some(craft_nurbs::colored::ColorStroke::default());
        object.curve_file = serde_json::to_value(&base).unwrap();
        let mut end = base.clone();
        let curve = &mut end.curves[0].curve;
        curve.appearance.fill = Paint::solid(Color::rgb(0.0,0.0,1.0));
        curve.appearance.stroke.paint = Paint::solid(Color::WHITE);
        curve.appearance.stroke.width = 10.0;
        curve.appearance.stroke.miter_limit = 20.0;
        curve.appearance.stroke.cap = craft_nurbs::LineCap::Round;
        curve.opacity = 0.0;
        let colored = curve.colored.as_mut().unwrap();
        colored.width = craft_nurbs::colored::Profile::constant(2.0);
        colored.offset_amount = 20.0;
        colored.length_opacity = craft_nurbs::colored::Profile::constant(0.0);
        object.frame_curve_files.insert(11,serde_json::to_value(&end).unwrap());
        let original = object.clone();
        let (_, mid) = object.sampled(6.0,None).unwrap();
        let c = &mid.curves[0].curve;
        assert_eq!(c.appearance.fill.color(),Some(Color::rgb(0.5,0.0,0.5)));
        assert_eq!(c.appearance.stroke.paint.color(),Some(Color::rgb(0.5,0.5,0.5)));
        assert_eq!(c.appearance.stroke.width,6.0);
        assert_eq!(c.appearance.stroke.miter_limit,15.0);
        assert_eq!(c.appearance.stroke.cap,craft_nurbs::LineCap::Butt);
        assert_eq!(c.opacity,0.5);
        let colored = c.colored.as_ref().unwrap();
        assert_eq!(colored.width.at(0.5),1.5);
        assert_eq!(colored.offset_amount,10.0);
        assert_eq!(colored.length_opacity.at(0.5),0.5);
        assert_eq!(c.path,base.curves[0].curve.path);
        assert_eq!(object.sampled(1.0,None).unwrap().1,base);
        assert_eq!(object.sampled(11.0,None).unwrap().1,end);
        assert_eq!(object.sampled(16.0,None).unwrap().1,end);
        assert_eq!(object,original);
        let restored: NativeNurbsObject = serde_json::from_str(&serde_json::to_string(&object).unwrap()).unwrap();
        assert_eq!(restored.sampled(6.0,None).unwrap().1,mid);
        assert_eq!(restored.sampled(3.5,None).unwrap().1.curves[0].curve.appearance.stroke.width,4.0);
    }

    #[test]
    fn gradient_stops_and_geometry_interpolate_with_discrete_choices_held() {
        use craft_nurbs::color::{Gradient,GradientPaint,GradientGeom};
        let mut a = GradientPaint::new(Gradient::default());
        a.geom = Some(GradientGeom { start:Point::new(0.0,0.0),end:Point::new(10.0,0.0),aspect:1.0,focal:None });
        let mut b = a.clone();
        b.gradient.stops[0].color = Color::BLACK;
        b.gradient.stops[0].opacity = 0.0;
        b.angle = 30.0;
        b.geom.as_mut().unwrap().end.x = 30.0;
        let mut left = Paint::Gradient(Box::new(a));
        lerp_paint(&mut left,&Paint::Gradient(Box::new(b)),0.5);
        assert!(matches!(&left,Paint::Gradient(_)));
        let Paint::Gradient(mid) = &left else { return; };
        assert_eq!(mid.gradient.stops[0].color,Color::rgb(0.5,0.5,0.5));
        assert_eq!(mid.gradient.stops[0].opacity,0.5);
        assert_eq!(mid.angle,15.0);
        assert_eq!(mid.geom.unwrap().end.x,20.0);
        let before = left.clone();
        lerp_paint(&mut left,&Paint::None,0.5);
        assert_eq!(left,before);
    }

    #[test]
    fn frame_curve_files_are_held_independently_and_survive_serialization() {
        let mut object = authored();
        let base = object.typed_curve_file().expect("base CurveFile");
        let original_name = base.curves[0].name.clone();
        let mut frame_ten = base.clone();
        frame_ten.curves[0].name = "frame ten".into();
        object.frame_curve_files.insert(10, serde_json::to_value(&frame_ten).expect("frame ten JSON"));
        assert_eq!(object.sampled(1.0, None).expect("first frame").1.curves[0].name, original_name);
        assert_eq!(object.sampled(9.75, None).expect("before key").1.curves[0].name, original_name);
        assert_eq!(object.sampled(10.0, None).expect("at key").1.curves[0].name, "frame ten");
        let mut frame_twenty = frame_ten.clone();
        frame_twenty.curves[0].name = "frame twenty".into();
        object.frame_curve_files.insert(20, serde_json::to_value(&frame_twenty).expect("frame twenty JSON"));
        assert_eq!(object.sampled(10.0, None).expect("unchanged first key").1.curves[0].name, "frame ten");
        assert_eq!(object.sampled(25.0, None).expect("held second key").1.curves[0].name, "frame twenty");
        assert_eq!(object.typed_curve_file().expect("unaltered source").curves[0].name, original_name);
        let json = serde_json::to_string(&object).expect("serialize native object");
        let reloaded: NativeNurbsObject = serde_json::from_str(&json).expect("deserialize native object");
        assert_eq!(reloaded, object);
        assert_eq!(reloaded.sampled(10.0, None).expect("reloaded first key").1.curves[0].name, "frame ten");
        assert_eq!(reloaded.sampled(20.0, None).expect("reloaded second key").1.curves[0].name, "frame twenty");
    }

    #[test]
    fn visibility_uses_stepped_keys_and_duplicate_channels_fail_validation() {
        let mut obj = authored();
        let track = NativeTrack { target: NativeTarget::Object, channel: NativeChannel::Visible,
            keys: vec![key(1, 0.0), key(6, 1.0)] };
        obj.tracks.push(track.clone());
        assert!(!obj.sampled(5.9, None).expect("before key").0.visible);
        assert!(obj.sampled(6.0, None).expect("at key").0.visible);
        obj.tracks.push(track);
        assert!(obj.typed_curve_file().is_err());
    }
}
