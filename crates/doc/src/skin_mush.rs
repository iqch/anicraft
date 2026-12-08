//! Rest-relative 2D Delta Mush for transient, ordered NURBS skin controls.
//!
//! Work entirely in stage coordinates. Smooth rest and posed positions with
//! identical, rest-derived coefficients, then put rest details back in the
//! deformed local tangent frame. The authored controls and keyframes are never
//! edited; this runs only after the bone blend and before drawing the curve.
use anicraft_geom::Vec2;

const ROUNDS: usize = 5;
const STEP: f32 = 0.42;
const STRENGTH: f32 = 0.85;
const EPS: f32 = 1e-5;

fn smooth(points: &[Vec2], edges: &[(f32, f32)], pinned: &[bool], periodic: bool) -> Vec<Vec2> {
    let n = points.len();
    let mut current = points.to_vec();
    for _ in 0..ROUNDS {
        let mut next = current.clone();
        for i in 0..n {
            if pinned[i] { continue; }
            let (left, right) = if periodic { ((i + n - 1) % n, (i + 1) % n) } else { (i.saturating_sub(1), (i + 1).min(n - 1)) };
            if left == i || right == i { continue; }
            let (wl, wr) = edges[i];
            let total = wl + wr;
            if total > 0.0 {
                let average = (current[left] * wl + current[right] * wr) * (1.0 / total);
                next[i] = current[i] + (average - current[i]) * STEP;
            }
        }
        current = next;
    }
    current
}

fn tangent(points: &[Vec2], i: usize, periodic: bool) -> Vec2 {
    let n = points.len();
    let left = if periodic { (i + n - 1) % n } else { i.saturating_sub(1) };
    let right = if periodic { (i + 1) % n } else { (i + 1).min(n - 1) };
    let dir = points[right] - points[left];
    let norm = dir.dot(dir).sqrt();
    if norm > EPS && norm.is_finite() { dir * (1.0 / norm) } else { Vec2::new(1.0, 0.0) }
}

/// Delta Mush on the derived CV polygon. `bound[i]` says whether the vertex can
/// be influenced by a bone; unbound vertices and open endpoints remain exact.
/// A periodic path wraps the contour, without a fictitious doubled seam.
pub(crate) fn delta_mush_contour(rest: &[Vec2], posed: &[Vec2], bound: &[bool], periodic: bool) -> Vec<Vec2> {
    let n = rest.len();
    if n < 4 || n != posed.len() || n != bound.len() || rest == posed || !rest.iter().chain(posed).all(|p| p.is_finite()) { return posed.to_vec(); }
    let mut pinned: Vec<bool> = bound.iter().map(|&b| !b).collect();
    if !periodic { pinned[0] = true; pinned[n - 1] = true; }
    if pinned.iter().all(|&x| x) { return posed.to_vec(); }
    // Fixed weights derived from the rest shape: a rigidly transformed pose
    // commutes with smoothing and must not acquire deformation artifacts.
    let edges: Vec<(f32, f32)> = (0..n).map(|i| {
        let left = if periodic { (i + n - 1) % n } else { i.saturating_sub(1) };
        let right = if periodic { (i + 1) % n } else { (i + 1).min(n - 1) };
        let dl = rest[i].distance(rest[left]).max(EPS);
        let dr = rest[i].distance(rest[right]).max(EPS);
        (1.0 / dl, 1.0 / dr)
    }).collect();
    let smooth_rest = smooth(rest, &edges, &pinned, periodic);
    let smooth_posed = smooth(posed, &edges, &pinned, periodic);
    posed.iter().enumerate().map(|(i, &p)| {
        if pinned[i] { return p; }
        let tr = tangent(&smooth_rest, i, periodic);
        let tp = tangent(&smooth_posed, i, periodic);
        let nr = Vec2::new(-tr.y, tr.x);
        let np = Vec2::new(-tp.y, tp.x);
        let detail = rest[i] - smooth_rest[i];
        let restored = smooth_posed[i] + tp * detail.dot(tr) + np * detail.dot(nr);
        let result = p + (restored - p) * STRENGTH;
        if result.is_finite() { result } else { p }
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rest_and_unbound_vertices_are_exact() {
        let rest = (0..9).map(|i| Vec2::new(i as f32, (i % 3) as f32 * 0.5)).collect::<Vec<_>>();
        assert_eq!(delta_mush_contour(&rest, &rest, &[true; 9], false), rest);
        let mut posed = rest.clone();
        posed[4].y += 4.0;
        let mut bound = [true; 9];
        bound[3] = false;
        let got = delta_mush_contour(&rest, &posed, &bound, false);
        assert_eq!(got[0], posed[0]);
        assert_eq!(got[3], posed[3]);
        assert_eq!(got[8], posed[8]);
        assert!(got[4].y < posed[4].y, "a sharp joint spike must be reduced");
    }

    #[test]
    fn rigid_rotation_preserves_the_bump_on_a_periodic_contour() {
        let rest = vec![Vec2::new(0.0, 0.0), Vec2::new(2.0, 0.0), Vec2::new(3.0, 1.0), Vec2::new(2.0, 2.0), Vec2::new(1.0, 3.0), Vec2::new(0.0, 2.0)];
        let posed: Vec<Vec2> = rest.iter().map(|p| Vec2::new(-p.y + 12.0, p.x + 8.0)).collect();
        let got = delta_mush_contour(&rest, &posed, &[true; 6], true);
        for (a, b) in got.iter().zip(&posed) { assert!(a.distance(*b) < 1e-3, "a rigid pose must not change silhouette: {a:?} vs {b:?}"); }
    }

    #[test]
    fn local_fold_is_reduced_without_shifting_unaffected_open_ends() {
        let rest: Vec<Vec2> = (0..11).map(|i| Vec2::new(i as f32 * 2.0, 0.0)).collect();
        let mut posed = rest.clone();
        posed[5].y = 8.0;
        let got = delta_mush_contour(&rest, &posed, &[true; 11], false);
        assert!(got[5].y < posed[5].y);
        assert_eq!(got[0], rest[0]);
        assert_eq!(got[10], rest[10]);
    }
}
