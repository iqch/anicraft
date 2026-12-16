//! Editable domains for native pasted contours and independent Debris bindings.
//! Coordinates are normalized on the authored BASE path (unwrapped at a periodic seam).
use craft_nurbs::{CurveFile, DebrisBinding, NodeId, NurbsPath, nurbs::debris::DebrisFrames};

const EPS: f64 = 1e-7;

/// A stable, deterministic identifier for the name of a direct pasted child.
/// Unlike a list index it survives reordering. Ambiguous names/hashes are rejected.
pub fn paste_id(name: &str) -> u64 {
    name.bytes().fold(0xcbf29ce484222325u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3))
}
pub fn paste_name(path: &NurbsPath, id: u64) -> Option<&str> {
    let mut matches = path.pastes().iter().filter(|p| paste_id(&p.name) == id);
    let name = matches.next()?.name.as_str();
    if matches.next().is_some() { None } else { Some(name) }
}

fn parts(range: [f64; 2], periodic: bool) -> Vec<[f64; 2]> {
    if !periodic { return vec![range]; }
    let width = range[1] - range[0];
    if width >= 1.0 - EPS { return vec![[0.0, 1.0]]; }
    let a = range[0].rem_euclid(1.0);
    let b = a + width;
    if b <= 1.0 { vec![[a, b]] } else { vec![[a, 1.0], [0.0, b - 1.0]] }
}
pub fn domains_overlap(a: [f64; 2], b: [f64; 2], periodic: bool) -> bool {
    parts(a, periodic).iter().any(|x| parts(b, periodic).iter().any(|y| x[0] < y[1] - EPS && x[1] > y[0] + EPS))
}
fn check_range(range: [f64; 2], periodic: bool) -> Result<(), String> {
    if !range.iter().all(|v| v.is_finite() && v.abs() <= 1e6) || range[1] - range[0] <= EPS ||
        (periodic && range[1] - range[0] > 1.0 + EPS) || (!periodic && (range[0] < -EPS || range[1] > 1.0 + EPS)) {
        return Err("attachment domain must be nonempty and within one base-curve turn".into());
    }
    Ok(())
}

/// Translate the entire unwrapped normalized interval without resizing it.
/// A periodic base deliberately does not wrap either endpoint independently.
pub fn move_domain(range: [f64;2], position: f64, periodic: bool) -> Result<[f64;2],String> {
    check_range(range,periodic)?;
    if !position.is_finite() { return Err("invalid attachment position".into()); }
    let mut delta = position - (range[0]+range[1])*0.5;
    if !periodic {
        if range[1]-range[0] > 1.0 { return Err("attachment interval exceeds the open base domain".into()); }
        delta = delta.clamp(-range[0],1.0-range[1]);
    }
    let result = [range[0]+delta,range[1]+delta];
    check_range(result,periodic)?;
    Ok(result)
}

/// Only open, enabled replacement intervals must be disjoint. Craft NURBS
/// owns that invariant; overlapping closed contours are valid independent holes.
pub fn set_paste_domain(path: &NurbsPath, name: &str, range: [f64; 2]) -> Result<NurbsPath, String> {
    check_range(range, path.is_periodic())?;
    path.update_paste(name, Some(range), None).map_err(|e| e.to_string())
}

/// Union of the phase anchor ranges. Deferred native-source anchors are projected
/// in their saved binding frame, exactly as the renderer does. A deferred
/// dependency on another generated Debris cannot be resolved here; reserve the
/// full normalized source domain rather than guessing a smaller interval.
pub fn debris_source_range(file: &CurveFile, binding: &DebrisBinding) -> Result<[f64; 2], String> {
    let base = file.curve(binding.base).ok_or("missing Debris base")?;
    let mut range = [f64::INFINITY, f64::NEG_INFINITY];
    for phase in &binding.phases {
        if !phase.anchors.is_empty() {
            for anchor in &phase.anchors { range[0] = range[0].min(anchor.u); range[1] = range[1].max(anchor.u); }
        } else if let Some(source) = file.curve(phase.source) {
            let frames = DebrisFrames::new(&phase.reference).map_err(|e| e.to_string())?;
            let xf = base.xf.inverse() * source.xf;
            let count = source.path.controls().len();
            for (i, control) in source.path.controls().iter().enumerate() {
                let pos = if count > 1 { i as f64 / (count - 1) as f64 } else { 0.0 };
                let around = (pos - phase.bind_map[0]) / phase.bind_map[1];
                let a = frames.project(xf * control.position, around, phase.bind_scale, phase.bind_offset).map_err(|e| e.to_string())?;
                range[0] = range[0].min(a.u); range[1] = range[1].max(a.u);
            }
        } else {
            range[0] = range[0].min(0.0); range[1] = range[1].max(1.0);
        }
    }
    if !range.iter().all(|v| v.is_finite()) { return Err("missing Debris source domain".into()); }
    // A point-like attachment has no extent to resize; the editor still has a
    // well-defined map control, using a unit source interval around its anchor.
    if range[1] - range[0] <= EPS { range[1] = range[0] + 1.0; }
    Ok(range)
}
pub fn debris_domain(file: &CurveFile, binding: &DebrisBinding) -> Result<[f64; 2], String> {
    let [a, b] = debris_source_range(file, binding)?;
    let x = binding.map[0] + binding.map[1] * a;
    let y = binding.map[0] + binding.map[1] * b;
    Ok([x.min(y), x.max(y)])
}
pub fn set_debris_domain(file: &mut CurveFile, id: u64, range: [f64; 2]) -> Result<(), String> {
    let binding = file.debris.iter().find(|b| b.id.0 == id).ok_or("missing Debris")?;
    let periodic = file.curve(binding.base).ok_or("missing Debris base")?.path.is_periodic();
    check_range(range, periodic)?;
    let [a, b] = debris_source_range(file, binding)?;
    let reverse = binding.map[1] < 0.0;
    let scale = (range[1] - range[0]) / (b - a) * if reverse { -1.0 } else { 1.0 };
    let offset = (if reverse { range[1] } else { range[0] }) - scale * a;
    if !offset.is_finite() || !scale.is_finite() || scale.abs() < 1e-12 || offset.abs() > 1e6 || scale.abs() > 1e6 { return Err("invalid Debris map".into()); }
    file.debris.iter_mut().find(|b| b.id == NodeId(id)).ok_or("missing Debris")?.map = [offset, scale];
    Ok(())
}

/// Initial color for an independent Debris, without modifying its shared phase source.
pub fn debris_color(file: &CurveFile, binding: &DebrisBinding) -> [f32; 4] {
    let Some(source) = binding.phases.iter().min_by(|a,b| (a.key-binding.blend).abs().total_cmp(&(b.key-binding.blend).abs())).and_then(|p| file.curve(p.source)) else { return [1.0;4]; };
    let paint = source.appearance.fill.color().or_else(|| source.appearance.stroke.paint.color());
    let rgb = paint.map(|c| c.to_rgb_uncalibrated()).unwrap_or([1.0;3]);
    [rgb[0], rgb[1], rgb[2], 1.0]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn intervals_respect_periodic_seam_and_allow_touching() {
        let moved = move_domain([0.85,0.95],1.03,true).unwrap();
        assert!((moved[0]-0.98).abs()<1e-9 && (moved[1]-1.08).abs()<1e-9);
        assert!(domains_overlap(moved,[0.02,0.12],true));
        assert!(!domains_overlap(moved,[0.10,0.20],true));
        let clamped = move_domain([0.2,0.4],1.03,false).unwrap();
        assert!((clamped[0]-0.8).abs()<1e-9 && (clamped[1]-1.0).abs()<1e-9);
        assert!(domains_overlap([0.9,1.1],[0.05,0.2],true));
        assert!(!domains_overlap([0.9,1.1],[0.1,0.2],true));
        assert!(!domains_overlap([0.2,0.4],[0.4,0.6],false));
        assert!(domains_overlap([0.2,0.4],[0.3,0.6],false));
        assert!(check_range([0.9,1.1],false).is_err());
        assert!(check_range([0.9,1.1],true).is_ok());
        assert!(check_range([0.0,1.1],true).is_err());
    }
}

/// Returns the base record and editable normalized domain for a selected attachment.
pub fn attachment_domain(file: &CurveFile, target: crate::NativeTarget) -> Result<(NodeId, [f64; 2]), String> {
    match target {
        crate::NativeTarget::Debris(id) => {
            let binding = file.debris.iter().find(|b| b.id.0 == id).ok_or("missing Debris")?;
            Ok((binding.base, debris_domain(file, binding)?))
        }
        crate::NativeTarget::Paste { curve, name_id } => {
            let base = file.curve(NodeId(curve)).ok_or("missing paste base")?;
            let name = paste_name(&base.path, name_id).ok_or("missing pasted curve")?;
            Ok((NodeId(curve), base.path.paste_ranges(name).map_err(|e| e.to_string())?.0))
        }
        _ => Err("not an attachment target".into()),
    }
}
