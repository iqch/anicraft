//! Per-CV animation of direct NURBS attachments. The authored CurveFile remains
//! unchanged: keys are offsets in binding coordinates, evaluated after domain,
//! scale and phase animation. No generated CV participates in skeletal binding.
use crate::{NativeChannel, NativeNurbsObject, NativeTarget, native_attachments::paste_id};
use craft_nurbs::{CurveFile, NodeId, NurbsPath, NurbsPaste, PasteMode, DebrisBinding, DebrisDisplay, DebrisPhase, geom::{Point, Vec2}, nurbs::debris::{DebrisAnchor, DebrisFrames}};
use std::collections::{BTreeMap, BTreeSet};

pub const CHANNELS: [NativeChannel; 3] = [NativeChannel::AttachmentControlU, NativeChannel::AttachmentControlTangent, NativeChannel::AttachmentControlNormal];
pub const FIELDS: [&str; 3] = ["u", "tangent", "normal"];
pub type Offsets = [f64; 3];

impl NativeTarget {
    pub fn attachment_parent(self) -> Option<Self> {
        match self {
            Self::PasteControl { curve, name_id, .. } => Some(Self::Paste { curve, name_id }),
            Self::DebrisControl { debris, .. } => Some(Self::Debris(debris)),
            _ => None,
        }
    }
    pub fn attachment_control(self, index: u32) -> Option<Self> {
        match self {
            Self::Paste { curve, name_id } => Some(Self::PasteControl { curve, name_id, index }),
            Self::Debris(debris) => Some(Self::DebrisControl { debris, index }),
            _ => None,
        }
    }
    pub fn attachment_control_index(self) -> Option<usize> {
        match self {
            Self::PasteControl { index, .. } | Self::DebrisControl { index, .. } => Some(index as usize),
            _ => None,
        }
    }
}

fn paste(file: &CurveFile, curve: u64, name_id: u64) -> Result<(&craft_nurbs::model::Curve, &NurbsPaste), String> {
    let base = file.curve(NodeId(curve)).ok_or("missing paste base")?;
    let name = crate::native_attachments::paste_name(&base.path, name_id).ok_or("missing pasted curve")?;
    let child = base.path.pastes().iter().find(|p| p.name == name).ok_or("missing pasted curve")?;
    Ok((base, child))
}
fn debris(file: &CurveFile, id: u64) -> Result<&DebrisBinding, String> {
    file.debris.iter().find(|b| b.id.0 == id).ok_or_else(|| "missing Debris".into())
}

/// Editing a Debris with generated phase sources is intentionally not enabled:
/// phase CV correspondence must be authored and stable, not inferred from a
/// dependency's evaluated topology. Deferred *authored* sources are supported.
fn debris_count(file: &CurveFile, binding: &DebrisBinding) -> Option<usize> {
    let first = file.curve(binding.phases.first()?.source)?;
    let path = &first.path;
    let count = path.controls().len();
    binding.phases.iter().all(|phase| file.curve(phase.source).is_some_and(|c| {
        c.path.controls().len() == count && c.path.knots() == path.knots() && c.path.corners() == path.corners()
            && c.path.is_periodic() == path.is_periodic() && (phase.anchors.is_empty() || phase.anchors.len() == count)
    })).then_some(count)
}

/// Valid in muted/inactive snapshots as well, since attachments are added with
/// their IDs reserved in all snapshots. Open paste endpoints are domain handles.
pub fn valid_control(file: &CurveFile, target: NativeTarget) -> bool {
    let Some(index) = target.attachment_control_index() else { return false; };
    match target {
        NativeTarget::PasteControl { curve, name_id, .. } => paste(file, curve, name_id).is_ok_and(|(_, p)| {
            index < p.anchors.len() && (p.curve.is_periodic() || (index > 0 && index + 1 < p.anchors.len()))
        }),
        NativeTarget::DebrisControl { debris: id, .. } => debris(file, id).ok().and_then(|b| debris_count(file,b)).is_some_and(|n| index < n),
        _ => false,
    }
}

/// CV position channels exclude constrained open-paste endpoints. Weight is
/// independent of position; a Corner toggle is only valid at an interior CV
/// or on a periodic contour.
pub fn valid_channel(file: &CurveFile, target: NativeTarget, channel: NativeChannel) -> bool {
    if CHANNELS.contains(&channel) { return valid_control(file,target); }
    if !matches!(channel, NativeChannel::AttachmentControlWeight | NativeChannel::AttachmentControlCorner) { return false; }
    let Some(index) = target.attachment_control_index() else { return false; };
    let path = match target {
        NativeTarget::PasteControl {curve,name_id,..} => paste(file,curve,name_id).ok().map(|(_,child)| &child.curve),
        NativeTarget::DebrisControl {debris:id,..} => debris(file,id).ok().and_then(|b| {
            debris_count(file,b)?;
            file.curve(b.phases.first()?.source).map(|source| &source.path)
        }),
        _ => None,
    };
    path.is_some_and(|path| index < path.controls().len() && (channel != NativeChannel::AttachmentControlCorner || path.is_periodic() || (index > 0 && index + 1 < path.controls().len())))
}

/// Absolute attribute baseline, including the current Debris phase blend.
pub fn style_value(file: &CurveFile, target: NativeTarget, channel: NativeChannel) -> Result<f32,String> {
    let index = target.attachment_control_index().ok_or("missing attachment CV")?;
    let (_,path) = control_path(file,target.attachment_parent().ok_or("missing attachment parent")?)?;
    let cp = path.controls().get(index).ok_or("missing attachment CV")?;
    match channel {
        NativeChannel::AttachmentControlWeight => Ok(cp.weight as f32),
        NativeChannel::AttachmentControlCorner => Ok(if path.is_corner(index) {1.0} else {0.0}),
        _ => Err("not an attachment CV attribute".into()),
    }
}

#[derive(Clone, Copy, Default)]
struct CvStyle { weight: Option<f64>, corner: Option<bool> }

fn apply_cv_styles(mut path: NurbsPath, edits: &BTreeMap<usize,CvStyle>) -> Result<NurbsPath,String> {
    let count = path.controls().len();
    // Remove corners before changing their weights. Craft NURBS deliberately
    // locks a corner's rational weight while it is a corner.
    for (&index,style) in edits {
        if style.corner == Some(false) && path.is_corner(index) {
            path = path.toggle_corner(index).map_err(|e| e.to_string())?;
        }
    }
    for (&index,style) in edits {
        if let Some(weight) = style.weight {
            if !path.is_corner(index) {
                let mut cp = *path.controls().get(index).ok_or("missing attachment CV")?;
                if cp.weight != weight {
                    cp.weight = weight;
                    path = path.set_control(index,cp).map_err(|e| e.to_string())?;
                }
            }
        }
    }
    for (&index,style) in edits {
        if style.corner == Some(true) && !path.is_corner(index) {
            path = path.toggle_corner(index).map_err(|e| e.to_string())?;
        }
    }
    if path.controls().len() != count { return Err("attachment Corner edit changed the CV count".into()); }
    Ok(path)
}

/// Apply attributes only to the evaluated file. Debris phases receive private
/// transient source records so another Debris or a visible authored source
/// sharing the same source ID cannot inherit these edits. Capture the original
/// projected anchors before changing the phase topology or weights.
pub(crate) fn apply_styles(object: &NativeNurbsObject, file: &mut CurveFile, time: f32, instance: Option<u64>) -> Result<(),String> {
    let mut parents = Vec::<(NativeTarget,BTreeMap<usize,CvStyle>)>::new();
    for track in object.tracks.iter().chain(instance.and_then(|id| object.instance_overrides.get(&id)).into_iter().flatten()) {
        if !matches!(track.channel,NativeChannel::AttachmentControlWeight | NativeChannel::AttachmentControlCorner) { continue; }
        let (Some(parent),Some(index),Some(value)) = (track.target.attachment_parent(),track.target.attachment_control_index(),track.at(time)) else {continue;};
        let i = if let Some(i) = parents.iter().position(|(p,_)| *p == parent) { i } else { parents.push((parent,BTreeMap::new())); parents.len()-1 };
        let style = parents[i].1.entry(index).or_default();
        if track.channel == NativeChannel::AttachmentControlWeight { style.weight = Some(f64::from(value)); } else { style.corner = Some(value != 0.0); }
    }
    if parents.is_empty() { return Ok(()); }
    let mut used: BTreeSet<u64> = file.curves.iter().map(|r| r.id.0).chain(file.debris.iter().map(|b| b.id.0)).collect();
    let mut next = 1u64;
    for (parent,edits) in parents {
        match parent {
            NativeTarget::Paste {curve,name_id} => {
                let record = file.curves.iter_mut().find(|r| r.id.0 == curve).ok_or("missing paste base")?;
                let mut children = record.curve.path.pastes().to_vec();
                let child = children.iter_mut().find(|p| paste_id(&p.name) == name_id).ok_or("missing pasted curve")?;
                if !child.enabled { continue; }
                child.curve = apply_cv_styles(child.curve.clone(),&edits)?;
                record.curve.path = record.curve.path.clone().with_pastes(children).map_err(|e| e.to_string())?;
            }
            NativeTarget::Debris(id) => {
                let binding = debris(file,id)?.clone();
                if binding.display == DebrisDisplay::Mute { continue; }
                let mut updated = binding.clone();
                let mut copies = Vec::new();
                for phase in &mut updated.phases {
                    let mut source = file.curves.iter().find(|r| r.id == phase.source).ok_or("CV attributes require an authored Debris phase source")?.clone();
                    phase.anchors = phase_anchors(file,&binding,phase)?;
                    source.curve.path = apply_cv_styles(source.curve.path,&edits)?;
                    source.curve.visible = false;
                    while !used.insert(next) { next = next.checked_add(1).ok_or("no free transient curve ID")?; }
                    source.id = NodeId(next);
                    phase.source = source.id;
                    copies.push(source);
                }
                // All phase sources must still have compatible topology. In
                // particular changing a corner is an all-phase operation.
                let first = &copies[0].curve.path;
                if copies.iter().any(|r| r.curve.path.controls().len()!=first.controls().len() || r.curve.path.knots()!=first.knots() || r.curve.path.corners()!=first.corners() || r.curve.path.is_periodic()!=first.is_periodic()) {
                    return Err("Debris CV attributes produce incompatible phase topology".into());
                }
                file.curves.extend(copies);
                *file.debris.iter_mut().find(|b| b.id.0 == id).ok_or("missing Debris")? = updated;
            }
            _ => {}
        }
    }
    file.validate().map_err(|e| e.to_string())
}

/// Materialized CV polygon in the base curve's local coordinates. This is the
/// very same phase evaluator used by raster/outline playback.
pub fn control_path(file: &CurveFile, parent: NativeTarget) -> Result<(NodeId, NurbsPath), String> {
    match parent {
        NativeTarget::Paste { curve, name_id } => {
            let (base, child) = paste(file, curve, name_id)?;
            if !child.enabled { return Err("pasted curve is inactive".into()); }
            Ok((NodeId(curve), base.path.materialize_paste(&child.name).map_err(|e| e.to_string())?))
        }
        NativeTarget::Debris(id) => {
            let binding = debris(file,id)?;
            if binding.display == DebrisDisplay::Mute { return Err("Debris is inactive".into()); }
            if debris_count(file,binding).is_none() { return Err("CV editing requires matching authored Debris phase topology".into()); }
            let curve = crate::native_render::resolve_curve(binding.id,file,&mut BTreeMap::new(),&mut BTreeSet::new())?;
            Ok((binding.base, curve.path))
        }
        _ => Err("not an attachment".into()),
    }
}

/// Native coordinate units: normalized base parameter for Normalized/Parameter,
/// local arc length for Length. For an open paste the stored replacement interval
/// is immutable under an interior CV edit. Closed children use their nominal
/// interval as well; tangent/normal can extend beyond it without moving domains.
fn coordinate_bounds(child: &NurbsPaste) -> [f64; 2] {
    if child.curve.is_periodic() {
        child.anchors.iter().fold([f64::INFINITY, f64::NEG_INFINITY], |[a,b], v| [a.min(v.coordinate), b.max(v.coordinate)])
    } else {
        let a = child.anchors.first().map_or(0.0, |v| v.coordinate);
        let b = child.anchors.last().map_or(0.0, |v| v.coordinate);
        [a.min(b), a.max(b)]
    }
}
fn parameter(path: &NurbsPath, mode: PasteMode, coordinate: f64) -> Result<f64,String> {
    if mode == PasteMode::Length { Ok(path.length_range_to_parameters([coordinate;2]).map_err(|e| e.to_string())?[0]) } else { Ok(coordinate) }
}
fn moved_anchor(a: DebrisAnchor, map: [f64;2], periodic: bool, offsets: Offsets) -> DebrisAnchor {
    // U is an additive normalized BASE parameter; the binding stores source U.
    let u = if offsets[0] == 0.0 { a.u } else {
        let mut u = map[0] + map[1] * a.u + offsets[0];
        if !periodic { u = u.clamp(0.0, 1.0); }
        // Respect the portable CurveFile's bounded anchor range, even with
        // an extreme animated map scale. Never poison an intermediate frame.
        ((u-map[0])/map[1]).clamp(-1e12,1e12)
    };
    DebrisAnchor { u, tangent: (a.tangent+offsets[1]).clamp(-1e12,1e12), normal: (a.normal+offsets[2]).clamp(-1e12,1e12) }
}
fn phase_anchors(file: &CurveFile, binding: &DebrisBinding, phase: &DebrisPhase) -> Result<Vec<DebrisAnchor>,String> {
    let base = file.curve(binding.base).ok_or("missing Debris base")?;
    let source = file.curve(phase.source).ok_or("CV editing requires an authored Debris phase source")?;
    crate::native_render::phase_anchors(phase, base, source)
}

/// Instance tracks take precedence over the master in precisely the same order
/// as ordinary native properties. Missing channels are zero, not sampled X/Y.
pub fn sampled_offsets(object: &NativeNurbsObject, time: f32, instance: Option<u64>, target: NativeTarget) -> Offsets {
    let mut result = [0.0;3];
    for track in object.tracks.iter().chain(instance.and_then(|id| object.instance_overrides.get(&id)).into_iter().flatten()) {
        if track.target != target { continue; }
        if let Some(i) = CHANNELS.iter().position(|c| *c == track.channel) {
            if let Some(v) = track.at(time) { result[i] = f64::from(v); }
        }
    }
    result
}

/// Apply all per-CV keys as one operation per base/binding. Never rewrite an
/// authored source, and never bake phase or global-domain animation into keys.
pub(crate) fn apply(object: &NativeNurbsObject, file: &mut CurveFile, time: f32, instance: Option<u64>) -> Result<(),String> {
    let mut edits = Vec::<(NativeTarget,Offsets)>::new();
    for track in object.tracks.iter().chain(instance.and_then(|id| object.instance_overrides.get(&id)).into_iter().flatten()) {
        if track.target.attachment_parent().is_none() { continue; }
        let Some(i) = CHANNELS.iter().position(|c| *c == track.channel) else { continue; };
        let Some(value) = track.at(time) else { continue; };
        let at = if let Some(i) = edits.iter().position(|(t,_)| *t == track.target) { i } else { edits.push((track.target,[0.0;3])); edits.len()-1 };
        edits[at].1[i] = f64::from(value);
    }
    let mut pastes = BTreeMap::<u64,Vec<(u64,usize,Offsets)>>::new();
    let mut debris_edits = BTreeMap::<u64,Vec<(usize,Offsets)>>::new();
    for (target, values) in edits {
        if values == [0.0;3] { continue; }
        match target {
            NativeTarget::PasteControl {curve,name_id,index} => pastes.entry(curve).or_default().push((name_id,index as usize,values)),
            NativeTarget::DebrisControl {debris,index} => debris_edits.entry(debris).or_default().push((index as usize,values)),
            _ => {}
        }
    }
    if pastes.is_empty() && debris_edits.is_empty() { return Ok(()); }
    for (curve, edits) in pastes {
        let record = file.curves.iter_mut().find(|r| r.id.0 == curve).ok_or("missing paste base")?;
        let mut children = record.curve.path.pastes().to_vec();
        // Bounds come from the nominal domain, not from a previously edited CV.
        let bounds: Vec<_> = children.iter().map(coordinate_bounds).collect();
        for (name_id,index,values) in edits {
            let i = children.iter().position(|p| paste_id(&p.name) == name_id).ok_or("missing pasted curve")?;
            let child = &mut children[i];
            if !child.enabled { continue; }
            let a = child.anchors.get_mut(index).ok_or("missing pasted CV")?;
            a.coordinate = (a.coordinate+values[0]).clamp(bounds[i][0],bounds[i][1]);
            a.tangent += values[1];
            a.normal += values[2];
        }
        record.curve.path = record.curve.path.clone().with_pastes(children).map_err(|e| e.to_string())?;
    }
    for (id, edits) in debris_edits {
        let binding = debris(file,id)?;
        if binding.display == DebrisDisplay::Mute { continue; }
        let periodic = file.curve(binding.base).ok_or("missing Debris base")?.path.is_periodic();
        let mut updated = binding.clone();
        for phase in &mut updated.phases {
            phase.anchors = phase_anchors(file,binding,phase)?;
            for &(index, values) in &edits {
                let a = phase.anchors.get_mut(index).ok_or("missing Debris CV")?;
                *a = moved_anchor(*a, binding.map, periodic, values);
            }
        }
        *file.debris.iter_mut().find(|b| b.id.0 == id).ok_or("missing Debris")? = updated;
    }
    file.validate().map_err(|e| e.to_string())
}

/// Stage drag -> binding coordinates. Use the sampled nominal guide, including
/// global domain/scale/phase and base CV animation. The caller inverts object
/// and curve transforms first. Open pasted endpoints use domain handles.
pub fn drag_offsets(file: &CurveFile, target: NativeTarget, old: Offsets, desired: Point) -> Result<Offsets,String> {
    if !desired.x.is_finite() || !desired.y.is_finite() || !valid_control(file,target) { return Err("invalid attachment control drag".into()); }
    let index = target.attachment_control_index().ok_or("missing CV index")?;
    match target {
        NativeTarget::PasteControl { curve,name_id,.. } => {
            let (base,child) = paste(file,curve,name_id)?;
            if child.scale.abs() < 1e-12 { return Err("set attachment scale away from zero before dragging CVs".into()); }
            let a = child.anchors[index];
            let [lo,hi] = coordinate_bounds(child);
            let coord = (a.coordinate+old[0]).clamp(lo,hi);
            let u = parameter(&base.path,child.mode,coord)?;
            let frames = DebrisFrames::new(&base.path).map_err(|e| e.to_string())?;
            let projected = frames.project(desired,u,child.scale,0.0).map_err(|e| e.to_string())?;
            let dc = if child.mode == PasteMode::Length {
                frames.length_at(projected.u).map_err(|e| e.to_string())? - frames.length_at(u).map_err(|e| e.to_string())?
            } else { projected.u-u };
            let coord = (coord+dc).clamp(lo,hi);
            // Use the paste evaluator's exact length->parameter table for the
            // final frame; any projection approximation becomes tangent offset.
            let (p,t,n) = frames.frame(parameter(&base.path,child.mode,coord)?).map_err(|e| e.to_string())?;
            let d = desired-p;
            Ok([coord-a.coordinate,d.dot(t)/child.scale-a.tangent,d.dot(n)/child.scale-a.normal])
        }
        NativeTarget::DebrisControl {debris:id,..} => {
            let binding = debris(file,id)?;
            if binding.scale.abs() < 1e-12 { return Err("set Debris scale away from zero before dragging CVs".into()); }
            let base = file.curve(binding.base).ok_or("missing Debris base")?;
            let frames = DebrisFrames::new(&base.path).map_err(|e| e.to_string())?;
            let right = binding.phases.partition_point(|p| p.key < binding.blend);
            let left = right.saturating_sub(1).min(binding.phases.len()-1);
            let right = right.min(binding.phases.len()-1);
            let mix = if left == right { 0.0 } else { ((binding.blend-binding.phases[left].key)/(binding.phases[right].key-binding.phases[left].key)).clamp(0.0,1.0) };
            let a = phase_anchors(file,binding,&binding.phases[left])?[index];
            let b = if left == right { a } else { phase_anchors(file,binding,&binding.phases[right])?[index] };
            let weighted = [(a,1.0-mix),(b,mix)];
            let mut current = Vec2::ZERO;
            let mut around = 0.0;
            for (a,w) in weighted {
                let a = moved_anchor(a,binding.map,base.path.is_periodic(),old);
                let p = frames.materialize(a,binding.map,binding.scale,binding.offset).map_err(|e| e.to_string())?;
                current += p.to_vec2()*w;
                around += (binding.map[0]+binding.map[1]*a.u)*w;
            }
            let old_u = frames.project(Point::new(current.x,current.y),around,1.0,0.0).map_err(|e| e.to_string())?.u;
            let new_u = frames.project(desired,old_u,1.0,0.0).map_err(|e| e.to_string())?.u;
            let du = old[0]+new_u-old_u;
            // The renderer blends phase CV positions. Solve the blended local
            // tangent/normal basis, rather than editing just the nearest phase.
            // If frames cancel, retain the old U and retry before rejecting.
            for du in [du,old[0]] {
                let mut origin = Vec2::ZERO;
                let mut tangent = Vec2::ZERO;
                let mut normal = Vec2::ZERO;
                for (a,w) in weighted {
                    let a = moved_anchor(a,binding.map,base.path.is_periodic(),[du,0.0,0.0]);
                    let (p,t,n) = frames.frame(binding.map[0]+binding.map[1]*a.u).map_err(|e| e.to_string())?;
                    origin += (p.to_vec2()+t*(a.tangent*binding.scale)+n*(a.normal*binding.scale+binding.offset))*w;
                    tangent += t*(binding.scale*w);
                    normal += n*(binding.scale*w);
                }
                if tangent.hypot2() > 1e-18 && normal.hypot2() > 1e-18 {
                    let d = desired.to_vec2()-origin;
                    return Ok([du,d.dot(tangent)/tangent.hypot2(),d.dot(normal)/normal.hypot2()]);
                }
            }
            Err("Debris phase tangent frames cancel at this CV".into())
        }
        _ => Err("not an attachment CV".into()),
    }
}
