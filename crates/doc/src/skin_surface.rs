//! Region-constrained, discrete geodesic binding for filled paths.
//!
//! Unlike control-contour arc lengths, paths in this graph travel through the
//! *filled interior*, and can never cross an exterior gap or a hole. The uniform
//! bounded grid approximates continuous planar geodesics; it does not pretend
//! to be exact triangulated-surface geodesic distance.
use super::{cache, attraction_score_soft, Binding, BoneId, Capture, NEAR};
use rayon::prelude::*;
#[cfg(test)]
use super::auto_binding;
use anicraft_geom::{FillRule, Polyline, Vec2, segment_distance};
use std::{cell::RefCell, cmp::Ordering, collections::{BinaryHeap, VecDeque}};

// Evaluation of a held pose must not rebuild an entire shortest-path field
// on every frame. Keying by the *complete* geometry/rest-skeleton avoids hash
// collision or stale bindings after authoring edits. Worker-local caches avoid
// a global renderer lock; only the last few independent shapes are retained.
thread_local! {
    static SURFACE_CACHE: RefCell<VecDeque<SurfaceRecord>> = const { RefCell::new(VecDeque::new()) };
}
const CACHE_LIMIT: usize = 12;

#[path = "skin_surface/harmonic.rs"]
mod harmonic;

pub fn harmonic_surface_bindings_with_capture(points: &[Vec2], contours: &[Polyline], rule: FillRule, segments: &[(BoneId, Vec2, Vec2)], captures: &[Capture], iterations: u16) -> Option<Vec<Binding>> {
    harmonic::bindings(points, contours, rule, segments, captures, iterations)
}

pub fn open_ribbon(points: &[Vec2], width: f32) -> Option<Polyline> {
    harmonic::open_ribbon(points, width)
}

fn surface_key(points: &[Vec2], contours: &[Polyline], rule: FillRule) -> Vec<u32> {
    let mut key = Vec::with_capacity(points.len() * 2 + 16);
    key.push(match rule { FillRule::NonZero => 0, FillRule::EvenOdd => 1 });
    key.push(points.len() as u32);
    for p in points { key.extend_from_slice(&[p.x.to_bits(), p.y.to_bits()]); }
    key.push(contours.len() as u32);
    for contour in contours {
        key.push(u32::from(contour.closed));
        key.push(contour.points.len() as u32);
        for p in &contour.points { key.extend_from_slice(&[p.x.to_bits(), p.y.to_bits()]); }
    }
    key
}

const GRID_SIDE: f32 = 88.0;
const MAX_NODES: usize = 96 * 96;
const NEIGHBORS: [(isize, isize); 8] = [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (-1, 1), (1, -1), (1, 1)];

#[derive(Clone, Copy, PartialEq)]
struct Visit { d: f32, at: usize }
impl Eq for Visit {}
impl PartialOrd for Visit {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> { Some(self.cmp(other)) }
}
impl Ord for Visit {
    fn cmp(&self, other: &Self) -> Ordering { other.d.total_cmp(&self.d).then_with(|| self.at.cmp(&other.at)) }
}

struct RegionGrid {
    loops: Vec<Polyline>,
    rule: FillRule,
    min: Vec2,
    step: f32,
    cols: usize,
    rows: usize,
    occupied: Vec<bool>,
    components: Vec<usize>,
    component_count: usize,
}

fn filled_at(loops: &[Polyline], rule: FillRule, p: Vec2) -> bool {
    let mut winding = 0i32;
    for poly in loops.iter().filter(|c| c.closed && c.points.len() >= 3) {
        for edge in 0..poly.points.len() {
            let a = poly.points[edge];
            let b = poly.points[(edge + 1) % poly.points.len()];
            if a.y <= p.y {
                if b.y > p.y && (b - a).cross(p - a) > 0.0 { winding += 1; }
            } else if b.y <= p.y && (b - a).cross(p - a) < 0.0 { winding -= 1; }
        }
    }
    match rule { FillRule::NonZero => winding != 0, FillRule::EvenOdd => winding.rem_euclid(2) != 0 }
}

impl RegionGrid {
    fn new(loops: &[Polyline], rule: FillRule) -> Option<Self> {
        let mut low = Vec2::new(f32::INFINITY, f32::INFINITY);
        let mut high = Vec2::new(f32::NEG_INFINITY, f32::NEG_INFINITY);
        let mut has_closed = false;
        for p in loops.iter().filter(|p| p.closed && p.points.len() >= 3) {
            has_closed = true;
            for q in &p.points {
                if !q.is_finite() { return None; }
                low.x = low.x.min(q.x); low.y = low.y.min(q.y);
                high.x = high.x.max(q.x); high.y = high.y.max(q.y);
            }
        }
        if !has_closed { return None; }
        let extent = (high.x - low.x).max(high.y - low.y);
        if !extent.is_finite() || extent <= 0.0 { return None; }
        let step = (extent / GRID_SIDE).max(0.25);
        let cols = (((high.x - low.x) / step).ceil() as usize).saturating_add(3);
        let rows = (((high.y - low.y) / step).ceil() as usize).saturating_add(3);
        if cols == 0 || rows == 0 || cols.checked_mul(rows).is_none_or(|n| n > MAX_NODES) { return None; }
        let min = low - Vec2::new(step, step);
        let mut occupied = Vec::with_capacity(cols * rows);
        for y in 0..rows {
            for x in 0..cols {
                let p = min + Vec2::new((x as f32 + 0.5) * step, (y as f32 + 0.5) * step);
                occupied.push(filled_at(loops, rule, p));
            }
        }
        if !occupied.contains(&true) { return None; }
        let mut grid = Self { loops: loops.to_vec(), rule, min, step, cols, rows, occupied, components: vec![usize::MAX; cols * rows], component_count: 0 };
        for first in 0..grid.occupied.len() {
            if !grid.occupied[first] || grid.components[first] != usize::MAX { continue; }
            let component = grid.component_count;
            grid.component_count += 1;
            grid.components[first] = component;
            let mut queue = VecDeque::from([first]);
            while let Some(idx) = queue.pop_front() {
                for (other, _) in grid.neighbors(idx) {
                    if grid.components[other] == usize::MAX {
                        grid.components[other] = component;
                        queue.push_back(other);
                    }
                }
            }
        }
        Some(grid)
    }

    fn center(&self, idx: usize) -> Vec2 {
        self.min + Vec2::new((idx % self.cols) as f32 * self.step + self.step * 0.5, (idx / self.cols) as f32 * self.step + self.step * 0.5)
    }

    fn neighbors(&self, idx: usize) -> Vec<(usize, f32)> {
        let x = idx % self.cols; let y = idx / self.cols;
        let mut neighbors = Vec::with_capacity(8);
        for (dx, dy) in NEIGHBORS {
            let nx = x as isize + dx; let ny = y as isize + dy;
            if nx < 0 || ny < 0 || nx >= self.cols as isize || ny >= self.rows as isize { continue; }
            let j = ny as usize * self.cols + nx as usize;
            if !self.occupied[j] { continue; }
            if dx != 0 && dy != 0 && (!self.occupied[y * self.cols + nx as usize] || !self.occupied[ny as usize * self.cols + x]) { continue; }
            neighbors.push((j, if dx != 0 && dy != 0 { self.step * std::f32::consts::SQRT_2 } else { self.step }));
        }
        neighbors
    }

    fn visible(&self, a: Vec2, b: Vec2) -> bool {
        // Endpoints may lie exactly on a border. Check strictly interior samples.
        [0.2, 0.4, 0.6, 0.8].into_iter().all(|t| filled_at(&self.loops, self.rule, a + (b - a) * t))
    }

    fn from_segment(&self, head: Vec2, tail: Vec2, outer: f32) -> Vec<f32> {
        let mut d = vec![f32::INFINITY; self.occupied.len()];
        let mut queue = BinaryHeap::new();
        let mut closest = vec![(f32::INFINITY, usize::MAX); self.component_count];
        let direction = tail - head;
        let length_sq = direction.dot(direction);
        for idx in 0..d.len() {
            if !self.occupied[idx] { continue; }
            let p = self.center(idx);
            let t = if length_sq > 1e-10 { ((p - head).dot(direction) / length_sq).clamp(0.0, 1.0) } else { 0.0 };
            let foot = head + direction * t;
            let gap = segment_distance(p, head, tail);
            // No point outside the outside capture radius can receive a
            // positive geodesic score. A few grid steps cover sampling slack.
            if gap > outer + self.step * 8.0 { continue; }
            let comp = self.components[idx];
            if gap < closest[comp].0 { closest[comp] = (gap, idx); }
            if gap <= self.step * 0.85 && self.visible(p, foot) {
                d[idx] = gap.max(NEAR);
                queue.push(Visit { d: d[idx], at: idx });
            }
        }
        // A separate island still belongs to the layer rig. If the bone never
        // enters it, use its closest boundary ingress, not a line through a hole.
        for (gap, idx) in closest {
            if idx != usize::MAX && gap < d[idx] {
                d[idx] = gap.max(NEAR);
                queue.push(Visit { d: d[idx], at: idx });
            }
        }
        while let Some(Visit { d: here, at }) = queue.pop() {
            if here > d[at] { continue; }
            for (j, length) in self.neighbors(at) {
                let candidate = here + length;
                if candidate < d[j] && candidate <= outer + self.step * 8.0 {
                    d[j] = candidate;
                    queue.push(Visit { d: candidate, at: j });
                }
            }
        }
        d
    }

    /// Off-surface authoring controls are not material points of the filled
    /// region. Project them onto its evaluated boundary *before* asking the
    /// interior distance field. This makes the weight depend on the path
    /// through the fill, not on a straight line from a CV to a bone.
    fn surface_entry(&self, point: Vec2) -> Option<Vec2> {
        if filled_at(&self.loops, self.rule, point) { return Some(point); }
        let mut nearest = None;
        let mut smallest = f32::INFINITY;
        for contour in self.loops.iter().filter(|p| p.closed && p.points.len() >= 3) {
            for edge in 0..contour.points.len() {
                let a = contour.points[edge];
                let b = contour.points[(edge + 1) % contour.points.len()];
                let axis = b - a;
                let len_sq = axis.dot(axis);
                if !len_sq.is_finite() || len_sq <= 1e-12 { continue; }
                let t = ((point - a).dot(axis) / len_sq).clamp(0.0, 1.0);
                let foot = a + axis * t;
                let distance = point.distance(foot);
                if distance < smallest { smallest = distance; nearest = Some(foot); }
            }
        }
        nearest
    }

    fn sample(&self, distances: &[f32], point: Vec2) -> Option<f32> {
        let entry = self.surface_entry(point)?;
        let ix = ((entry.x - self.min.x) / self.step - 0.5).floor() as isize;
        let iy = ((entry.y - self.min.y) / self.step - 0.5).floor() as isize;
        let mut best = f32::INFINITY;
        for y in iy - 4..=iy + 4 {
            for x in ix - 4..=ix + 4 {
                if x < 0 || y < 0 || x >= self.cols as isize || y >= self.rows as isize { continue; }
                let i = y as usize * self.cols + x as usize;
                if !self.occupied[i] || !distances[i].is_finite() { continue; }
                let center = self.center(i);
                if self.visible(center, entry) { best = best.min(distances[i] + center.distance(entry)); }
            }
        }
        best.is_finite().then_some(best)
    }
}

/// Returns one binding per authored anchor using shortest paths over an
/// interior occupancy graph. Inaccessible regions do not transmit influence
/// across the exterior. `None` means no usable filled surface was available.
pub fn geodesic_surface_bindings(points: &[Vec2], contours: &[Polyline], rule: FillRule, segments: &[(BoneId, Vec2, Vec2)]) -> Option<Vec<Binding>> {
    geodesic_surface_bindings_with_attraction(points, contours, rule, segments, &[])
}

pub fn geodesic_surface_bindings_with_attraction(points: &[Vec2], contours: &[Polyline], rule: FillRule, segments: &[(BoneId, Vec2, Vec2)], radii: &[(BoneId, f32, f32)]) -> Option<Vec<Binding>> {
    let captures: Vec<Capture> = radii.iter().map(|&(id, head, tail)| Capture::from_legacy(id, head, tail)).collect();
    geodesic_surface_bindings_with_capture(points, contours, rule, segments, &captures)
}

struct SurfaceRecord {
    fields: cache::CachedScores,
    grid: RegionGrid,
}

/// Reuses the grid across rest-rig edits and retains one independently cached
/// score field per bone. Only changed bones compute a new geodesic field; only
/// controls whose score changed get their normalized influences rebuilt.
pub fn geodesic_surface_bindings_with_capture(points: &[Vec2], contours: &[Polyline], rule: FillRule, segments: &[(BoneId, Vec2, Vec2)], captures: &[Capture]) -> Option<Vec<Binding>> {
    if points.is_empty() { return Some(Vec::new()); }
    let key = surface_key(points, contours, rule);
    let mut saved = SURFACE_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache.iter().position(|entry| entry.fields.key == key).and_then(|index| cache.remove(index))
    });
    if saved.is_none() {
        saved = Some(SurfaceRecord { fields: cache::CachedScores::new(key, points.len()), grid: RegionGrid::new(contours, rule)? });
    }
    let mut saved = saved?;
    let specs: Vec<(BoneId, Vec<u32>)> = segments.iter().map(|&(id, head, tail)| {
        let area = captures.iter().find(|a| a.bone == id);
        let mut stamp = vec![head.x.to_bits(), head.y.to_bits(), tail.x.to_bits(), tail.y.to_bits()];
        if let Some(a) = area { stamp.extend([a.head_inner.to_bits(), a.head_outer.to_bits(), a.tail_inner.to_bits(), a.tail_outer.to_bits()]); }
        (id, stamp)
    }).collect();
    if !saved.fields.is_current(&specs) {
        let dirty = saved.fields.dirty(&specs);
        let grid = &saved.grid;
        let compute = |&j: &usize| {
            let (id, head, tail) = segments[j];
            let area = captures.iter().find(|a| a.bone == id).copied();
            let outer = area.map_or(f32::INFINITY, Capture::outer);
            let mut scores = vec![0.0; points.len()];
            // A necessary Euclidean bound is cheap and cannot reject any
            // geodesic route that reaches the control within its capture area.
            let candidates: Vec<usize> = points.iter().enumerate()
                .filter_map(|(i, &point)| (segment_distance(point, head, tail) < outer).then_some(i)).collect();
            if candidates.is_empty() { return (id, scores); }
            let distances = grid.from_segment(head, tail, outer);
            let softness = (head.distance(tail) * 0.18).max(grid.step * 1.5).max(NEAR);
            for i in candidates {
                let Some(distance) = grid.sample(&distances, points[i]) else { continue; };
                let score = if let Some(a) = area {
                    attraction_score_soft(points[i], distance, head, tail, a)
                } else { 1.0 / (distance.max(NEAR) + softness).powi(2) };
                if score.is_finite() { scores[i] = score; }
            }
            (id, scores)
        };
        let changes: Vec<_> = if dirty.len() >= 3 && points.len() >= 64 {
            dirty.par_iter().map(compute).collect()
        } else { dirty.iter().map(compute).collect() };
        saved.fields.apply(&specs, changes);
    }
    let result = saved.fields.bindings();
    SURFACE_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache.push_front(saved);
        while cache.len() > CACHE_LIMIT { cache.pop_back(); }
    });
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filled_single_bone_normalizes_inside_outer_limit() {
        let rectangle = Polyline { closed: true, points: vec![
            Vec2::new(0.0, 0.0), Vec2::new(200.0, 0.0),
            Vec2::new(200.0, 60.0), Vec2::new(0.0, 60.0),
        ] };
        let id = BoneId(83);
        let bones = [(id, Vec2::new(50.0, 20.0), Vec2::new(150.0, 20.0))];
        let capture = [Capture { bone: id, head_inner: 10.0, head_outer: 50.0, tail_inner: 10.0, tail_outer: 50.0 }];
        let points = [Vec2::new(100.0, 21.0), Vec2::new(100.0, 38.0), Vec2::new(100.0, 85.0)];
        let weights = geodesic_surface_bindings_with_capture(&points, &[rectangle], FillRule::EvenOdd, &bones, &capture).expect("filled surface");
        assert_eq!(weights[0].weight(id), 1.0);
        assert_eq!(weights[1].weight(id), 1.0, "one positive bone influence is normalized to full attachment");
        assert_eq!(weights[2].weight(id), 0.0, "outside the outer radius must remain unbound");
    }

    #[test]
    fn surface_geodesic_routes_around_an_open_notch_instead_of_crossing_empty_space() {
        // A concave U: x=20..40 is an empty channel for y<80.
        let outline = Polyline { closed: true, points: vec![
            Vec2::new(0.0,0.0), Vec2::new(20.0,0.0), Vec2::new(20.0,80.0),
            Vec2::new(40.0,80.0), Vec2::new(40.0,0.0), Vec2::new(60.0,0.0),
            Vec2::new(60.0,100.0), Vec2::new(0.0,100.0),
        ] };
        let sample = Vec2::new(19.0,5.0);
        let left = BoneId(1);
        let right = BoneId(2);
        let bones = [(left, Vec2::new(8.0,48.0), Vec2::new(8.0,58.0)),
                     (right, Vec2::new(50.0,5.0), Vec2::new(50.0,15.0))];
        assert!(auto_binding(&bones, sample).weight(right) > auto_binding(&bones, sample).weight(left), "straight-line distance wrongly prefers the other side of the notch");
        let mapped = geodesic_surface_bindings(&[sample], &[outline], FillRule::EvenOdd, &bones).expect("filled surface");
        assert!(mapped[0].weight(left) > mapped[0].weight(right), "filled-surface route must not cut through the notch: {:?}", mapped[0]);
        let sum: f32 = mapped[0].bones.iter().map(|b| b.1).sum();
        assert!((sum - 1.0).abs() < 1e-4);
    }

    #[test]
    fn external_nurbs_controls_sample_the_geodesic_surface_not_euclidean_bones() {
        // The first control of a NURBS can lie above/outside the filled U.
        // Direct CV-to-bone distances prefer the right arm, even though its
        // only interior route must go all the way round the base of the U.
        let outline = Polyline { closed: true, points: vec![
            Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 80.0),
            Vec2::new(40.0, 80.0), Vec2::new(40.0, 0.0), Vec2::new(60.0, 0.0),
            Vec2::new(60.0, 100.0), Vec2::new(0.0, 100.0),
        ] };
        let external_control = Vec2::new(19.0, -12.0);
        let left = BoneId(1);
        let right = BoneId(2);
        let bones = [(left, Vec2::new(8.0, 48.0), Vec2::new(8.0, 58.0)),
                     (right, Vec2::new(50.0, 5.0), Vec2::new(50.0, 15.0))];
        assert!(auto_binding(&bones, external_control).weight(right) > auto_binding(&bones, external_control).weight(left));
        let bindings = geodesic_surface_bindings(&[external_control], &[outline], FillRule::EvenOdd, &bones).expect("filled region");
        assert!(bindings[0].weight(left) > bindings[0].weight(right), "outside authoring control must inherit an interior geodesic field: {:?}", bindings[0]);
        assert!((bindings[0].bones.iter().map(|i| i.1).sum::<f32>() - 1.0).abs() < 1e-4);
    }

    #[test]
    fn surface_binding_keeps_a_smooth_transition_between_neighboring_bones() {
        let outline = Polyline { closed: true, points: vec![
            Vec2::new(0.0,0.0), Vec2::new(100.0,0.0),
            Vec2::new(100.0,40.0), Vec2::new(0.0,40.0),
        ] };
        let left = BoneId(1);
        let right = BoneId(2);
        let bones = [(left, Vec2::new(5.0,20.0), Vec2::new(45.0,20.0)),
                     (right, Vec2::new(55.0,20.0), Vec2::new(95.0,20.0))];
        let bindings = geodesic_surface_bindings(&[Vec2::new(40.0,20.0), Vec2::new(50.0,20.0), Vec2::new(60.0,20.0)], &[outline], FillRule::EvenOdd, &bones).expect("filled region");
        assert!(bindings[0].weight(left) > bindings[1].weight(left));
        assert!(bindings[1].weight(left) > bindings[2].weight(left));
        assert!(bindings[1].weight(left) > 0.0 && bindings[1].weight(right) > 0.0);
    }

    #[test]
    fn holes_are_excluded_and_cannot_be_traversed_by_diagonal_grid_edges() {
        let rect = |lo: f32, hi: f32| Polyline { closed: true, points: vec![
            Vec2::new(lo,lo), Vec2::new(hi,lo), Vec2::new(hi,hi), Vec2::new(lo,hi),
        ] };
        let outer = rect(0.0,100.0);
        let inner = rect(40.0,60.0);
        let polygons = [outer, inner];
        let grid = RegionGrid::new(&polygons, FillRule::EvenOdd).expect("ring mesh");
        assert!(!filled_at(&polygons, FillRule::EvenOdd, Vec2::new(50.0,50.0)));
        assert!(filled_at(&polygons, FillRule::EvenOdd, Vec2::new(30.0,50.0)));
        let dist = grid.from_segment(Vec2::new(30.0,50.0),Vec2::new(30.0,50.0), f32::INFINITY);
        let around = grid.sample(&dist, Vec2::new(70.0,50.0)).expect("same connected ring");
        assert!(around > 45.0, "hole must force a detour longer than the 40px straight line: {around}");
    }
    #[test]
    fn endpoint_capture_areas_change_filled_geodesic_weights() {
        let outline = Polyline { closed: true, points: vec![
            Vec2::new(0.0, 0.0), Vec2::new(200.0, 0.0),
            Vec2::new(200.0, 100.0), Vec2::new(0.0, 100.0),
        ] };
        let a = BoneId(15);
        let b = BoneId(16);
        let segments = [
            (a, Vec2::new(40.0, 50.0), Vec2::new(90.0, 50.0)),
            (b, Vec2::new(110.0, 50.0), Vec2::new(160.0, 50.0)),
        ];
        // Outside the small bone's full-influence region while still inside
        // its outer falloff: the larger capture must dominate.
        let pts = [Vec2::new(100.0, 65.0)];
        let capture = [(a, 150.0, 150.0), (b, 20.0, 20.0)];
        let mapped = geodesic_surface_bindings_with_attraction(&pts, &[outline], FillRule::EvenOdd, &segments, &capture).unwrap();
        assert!(mapped[0].weight(a) > mapped[0].weight(b));
        assert!((mapped[0].bones.iter().map(|i| i.1).sum::<f32>() - 1.0).abs() < 1e-4);
    }

}
