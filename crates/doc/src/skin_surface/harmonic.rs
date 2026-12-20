//! Bounded 2D harmonic skin weights on the same occupied region used by geodesic
//! LayerRig. The rest pose is the only input: frame evaluation reuses cached
//! weights. This first solver uses uniform-grid finite differences rather than
//! triangle-mesh cotangents. It never modifies authored splines or Pushup data.
use super::{surface_key, RegionGrid};
#[cfg(test)] use super::filled_at;
use crate::armature::BoneId;
use crate::skin::{attraction_score_soft, Binding, Capture, Influence, FAINT};
use anicraft_geom::{FillRule, Polyline, Vec2, segment_distance};
use rayon::prelude::*;
use std::{cell::RefCell, collections::VecDeque};

const HARMONIC_CACHE_LIMIT: usize = 6;
thread_local! {
    static CACHE: RefCell<VecDeque<(Vec<u32>, Vec<Binding>)>> = const { RefCell::new(VecDeque::new()) };
}

/// Width is measured in stage units. The ribbon is only a binding domain;
/// authored geometry, open/closed state and its stroke stay untouched.
pub(super) fn open_ribbon(points: &[Vec2], width: f32) -> Option<Polyline> {
    if !width.is_finite() || width <= 0.0 { return None; }
    let mut pts = Vec::new();
    for &p in points {
        if !p.is_finite() { return None; }
        if pts.last().is_none_or(|q: &Vec2| q.distance(p) > 1e-4) { pts.push(p); }
    }
    if pts.len() < 2 { return None; }
    let half = width * 0.5;
    let mut left = Vec::with_capacity(pts.len());
    let mut right = Vec::with_capacity(pts.len());
    for i in 0..pts.len() {
        let prev = if i > 0 { pts[i] - pts[i - 1] } else { pts[1] - pts[0] };
        let next = if i + 1 < pts.len() { pts[i + 1] - pts[i] } else { pts[i] - pts[i - 1] };
        let n0 = prev.normalized().perp();
        let n1 = next.normalized().perp();
        let bisector = n0 + n1;
        let normal = if bisector.length() > 1e-4 { bisector.normalized() } else { n1 };
        // Limit miters so a very sharp corner cannot make an enormous domain.
        let scale = (half / normal.dot(n1).abs().max(0.4)).min(half * 2.5);
        left.push(pts[i] + normal * scale);
        right.push(pts[i] - normal * scale);
    }
    left.extend(right.into_iter().rev());
    (left.len() >= 4).then_some(Polyline { points: left, closed: true })
}

fn sample(grid: &RegionGrid, values: &[f32], point: Vec2) -> f32 {
    let Some(entry) = grid.surface_entry(point) else { return 0.0 };
    let x = ((entry.x - grid.min.x) / grid.step - 0.5).round() as isize;
    let y = ((entry.y - grid.min.y) / grid.step - 0.5).round() as isize;
    let mut candidates = Vec::new();
    for dy in -4..=4 {
        for dx in -4..=4 {
            let nx = x + dx; let ny = y + dy;
            if nx < 0 || ny < 0 || nx >= grid.cols as isize || ny >= grid.rows as isize { continue; }
            let index = ny as usize * grid.cols + nx as usize;
            if !grid.occupied[index] || !grid.visible(entry, grid.center(index)) { continue; }
            candidates.push((entry.distance(grid.center(index)), index));
        }
    }
    candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut value = 0.0;
    let mut sum = 0.0;
    for &(distance, index) in candidates.iter().take(4) {
        let weight = 1.0 / (distance + grid.step * 0.2).powi(2);
        value += values[index] * weight;
        sum += weight;
    }
    if sum > 0.0 { (value / sum).clamp(0.0, 1.0) } else { 0.0 }
}

fn field(grid: &RegionGrid, head: Vec2, tail: Vec2, area: Capture, steps: usize) -> Vec<f32> {
    let n = grid.occupied.len();
    let mut values = vec![0.0f32; n];
    let mut fixed = vec![true; n];
    let distances = grid.from_segment(head, tail, area.outer());
    let axis = tail - head;
    let len_sq = axis.dot(axis);
    let mut nearest = None;
    for i in 0..n {
        if !grid.occupied[i] { continue; }
        let p = grid.center(i);
        let t = if len_sq > 1e-10 { ((p - head).dot(axis) / len_sq).clamp(0.0, 1.0) } else { 0.0 };
        let inner = anicraft_geom::lerp(area.head_inner, area.tail_inner, t);
        let outer = anicraft_geom::lerp(area.head_outer, area.tail_outer, t);
        let d = distances[i];
        if !d.is_finite() || d >= outer || segment_distance(p, head, tail) >= outer { continue; }
        let score = attraction_score_soft(p, d, head, tail, area);
        values[i] = score;
        if d > inner { fixed[i] = false; }
        if nearest.is_none_or(|(best, _): (f32, usize)| d < best) { nearest = Some((d, i)); }
    }
    // Capture can be smaller than one pixel of the bounded grid. At least one
    // seed is required for a nontrivial Laplace solution on that component.
    if let Some((_, i)) = nearest {
        fixed[i] = true;
        values[i] = 1.0;
    }
    let mut scratch = values.clone();
    for _ in 0..steps {
        let update = |(i, out): (usize, &mut f32)| {
            if fixed[i] { *out = values[i]; return; }
            let mut value = 0.0;
            let mut sum = 0.0;
            for (j, distance) in grid.neighbors(i) {
                let weight = 1.0 / distance.powi(2);
                value += values[j] * weight;
                sum += weight;
            }
            *out = if sum > 0.0 { (value / sum).clamp(0.0, 1.0) } else { values[i] };
        };
        if n >= 4096 { scratch.par_iter_mut().enumerate().for_each(update); }
        else { scratch.iter_mut().enumerate().for_each(update); }
        std::mem::swap(&mut values, &mut scratch);
    }
    values
}

/// Harmonic interpolation per bone inside its finite capture region. Dirichlet
/// values are 1 near its capsule and 0 beyond its outer radius; the silhouette
/// and holes are no-flux graph boundaries. Weights are then normalized between
/// bones as in Geodesic (a single bone gets weight 1, never rest share).
pub(super) fn bindings(points: &[Vec2], contours: &[Polyline], rule: FillRule, segments: &[(BoneId, Vec2, Vec2)], captures: &[Capture], iterations: u16) -> Option<Vec<Binding>> {
    if points.is_empty() { return Some(Vec::new()); }
    if segments.is_empty() { return Some(vec![Binding::default(); points.len()]); }
    let mut key = surface_key(points, contours, rule);
    key.push(u32::from(iterations));
    key.push(segments.len() as u32);
    for &(id, head, tail) in segments {
        key.extend_from_slice(&[id.0 as u32, (id.0 >> 32) as u32, head.x.to_bits(), head.y.to_bits(), tail.x.to_bits(), tail.y.to_bits()]);
        if let Some(area) = captures.iter().find(|area| area.bone == id) {
            key.extend_from_slice(&[area.head_inner.to_bits(), area.head_outer.to_bits(), area.tail_inner.to_bits(), area.tail_outer.to_bits()]);
        }
    }
    if let Some(hit) = CACHE.with(|slot| slot.borrow().iter().find(|(cached, _)| *cached == key).map(|(_, values)| values.clone())) { return Some(hit); }
    let grid = RegionGrid::new(contours, rule)?;
    let mut result = vec![Binding::default(); points.len()];
    let solve = |&(id, head, tail): &(BoneId, Vec2, Vec2)| {
        let distance = head.distance(tail).max(grid.step);
        let area = captures.iter().find(|area| area.bone == id).copied()
            .unwrap_or_else(|| Capture::from_legacy(id, distance * 2.0, distance * 2.0));
        let values = field(&grid, head, tail, area, usize::from(iterations.clamp(8, 256)));
        let weights = points.iter().map(|&point| {
            if !point.is_finite() { return 0.0; }
            // The outer capture boundary remains an exact zero regardless of
            // grid discretization or sampling interpolation.
            if segment_distance(point, head, tail) >= area.outer() { return 0.0; }
            sample(&grid, &values, point)
        }).collect::<Vec<_>>();
        (id, weights)
    };
    // Bound temporary fields and preserve authored bone order.
    for batch in segments.chunks(4) {
        let solved: Vec<_> = if batch.len() > 1 { batch.par_iter().map(solve).collect() }
            else { batch.iter().map(solve).collect() };
        for (id, weights) in solved {
            for (binding, weight) in result.iter_mut().zip(weights) {
                if weight > 0.0 && weight.is_finite() { binding.bones.push(Influence(id, weight)); }
            }
        }
    }
    for binding in &mut result {
        binding.normalize(|_| true);
        binding.bones.retain(|value| value.1 >= FAINT);
        binding.normalize(|_| true);
    }
    CACHE.with(|slot| {
        let mut cache = slot.borrow_mut();
        cache.push_front((key, result.clone()));
        while cache.len() > HARMONIC_CACHE_LIMIT { cache.pop_back(); }
    });
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_curve_ribbon_has_area_and_harmonic_weights_stay_normalized() {
        let points = [Vec2::new(0.0, 0.0), Vec2::new(120.0, 0.0)];
        let band = open_ribbon(&points, 20.0).unwrap();
        assert!(filled_at(&[band.clone()], FillRule::NonZero, Vec2::new(30.0, 0.0)));
        assert!(!filled_at(&[band.clone()], FillRule::NonZero, Vec2::new(30.0, 30.0)));
        let ids = [BoneId(1), BoneId(2)];
        let bones = [(ids[0], points[0], Vec2::new(55.0, 0.0)), (ids[1], Vec2::new(65.0, 0.0), points[1])];
        let areas = ids.map(|id| Capture::from_legacy(id, 32.0, 32.0));
        let at = [Vec2::new(30.0, 0.0), Vec2::new(60.0, 0.0), Vec2::new(90.0, 0.0)];
        let result = bindings(&at, &[band], FillRule::NonZero, &bones, &areas, 72).unwrap();
        assert!(result.iter().all(|b| !b.bones.is_empty()));
        assert!(result.iter().all(|b| (b.bones.iter().map(|i| i.1).sum::<f32>() - 1.0).abs() < 1e-4));
        assert!(result[0].weight(ids[0]) > result[0].weight(ids[1]));
        assert!(result[2].weight(ids[1]) > result[2].weight(ids[0]));
    }

    #[test]
    fn bone_outer_capture_is_zero_and_two_islands_do_not_interfere() {
        let one = Polyline { closed: true, points: vec![Vec2::new(0.0,0.0), Vec2::new(80.0,0.0), Vec2::new(80.0,80.0), Vec2::new(0.0,80.0)] };
        let two = Polyline { closed: true, points: vec![Vec2::new(200.0,0.0), Vec2::new(280.0,0.0), Vec2::new(280.0,80.0), Vec2::new(200.0,80.0)] };
        let bone = BoneId(41);
        let b = [(bone, Vec2::new(30.0,40.0), Vec2::new(50.0,40.0))];
        let r = [Capture::from_legacy(bone, 30.0, 30.0)];
        let found = bindings(&[Vec2::new(40.0,40.0), Vec2::new(240.0,40.0)], &[one,two], FillRule::NonZero, &b, &r, 48).unwrap();
        assert_eq!(found[0].weight(bone), 1.0);
        assert!(found[1].bones.is_empty());
    }
}
