//! Adapted from PhotoCraft crates/algo/src/puppet.rs for AniCraft RGBA8 bitmaps.
//! Mesh generation only. Topology is shared by keys and both solvers.
// MIT License
// 
// Copyright (c) 2026 ArtCraft Team and the PhotoCraft contributors
// 
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
// 
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
// 
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.

use std::collections::{BTreeMap,HashMap,HashSet};
use super::{Grid, Vec2, Path, PathCmd, barycentric};
use serde::{Deserialize,Serialize};
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AlphaMesh {
    pub(super) vertices: Vec<Vec2>,
    pub(super) tris: Vec<[u32;3]>,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct PuppetMesh {
    pub verts: Vec<[f64; 2]>,
    pub tris: Vec<[usize; 3]>,

}
/// The outline field's longest side, in blocks: how finely the mesh edge follows the outline.
const FIELD_BLOCKS: f64 = 1024.0;

/// The puppet's region as a signed distance field over a block grid: negative inside the
/// opaque area grown (or shrunk) by the expansion, positive outside, in px.
struct Field {
    x0: f64,
    y0: f64,
    /// Block size (px).
    g: f64,
    bw: usize,
    bh: usize,
    /// Signed distance from each block centre to the opaque outline (px, negative inside).
    sd: Vec<f32>,
    expansion: f64,
}

impl Field {
    fn new(src:&crate::Pixels, expansion:f64) -> Field {
        let (w,h)=(src.width as usize,src.height as usize);
        let g=((w.max(h) as f64+2.0*expansion+8.0)/FIELD_BLOCKS).ceil().max(1.0) as usize;
        let pad=2+(expansion.ceil() as usize).div_ceil(g);
        let (bw,bh)=(w.div_ceil(g)+2*pad,h.div_ceil(g)+2*pad);
        let mut cov=vec![false;bw*bh];
        use rayon::prelude::*;
        cov.par_chunks_mut(bw).enumerate().for_each(|(by,row)| {
            if by<pad {return;}
            let y0=(by-pad)*g;
            for y in y0..(y0+g).min(h) {
                for (x,px) in src.rgba[y*w*4..(y+1)*w*4].chunks_exact(4).enumerate() {
                    if px[3]!=0 {row[pad+x/g]=true;}
                }
            }
        });
        let origin=-((pad*g) as f64);
        let outside = edt(&cov, true, bw, bh);
        let inside = edt(&cov, false, bw, bh);
        let gf = g as f64;
        let sd = cov
            .iter()
            .zip(outside.iter().zip(&inside))
            .map(|(&c, (&o, &i))| if c { (-(i.sqrt() - 0.5) * gf) as f32 } else { ((o.sqrt() - 0.5) * gf) as f32 })
            .collect();
        Field { x0: origin, y0: origin, g: gf, bw, bh, sd, expansion }
    }

    /// The field at a block centre (exact, no interpolation).
    fn at(&self, bx: usize, by: usize) -> f64 {
        self.sd.get(by * self.bw + bx).map_or(f64::MAX, |&d| f64::from(d) - self.expansion)
    }

    /// The field at `p` (bilinear between block centres; clamped to the grid, which ends
    /// outside the region).
    fn value(&self, p: [f64; 2]) -> f64 {
        let fx = ((p[0] - self.x0) / self.g - 0.5).clamp(0.0, (self.bw - 1) as f64);
        let fy = ((p[1] - self.y0) / self.g - 0.5).clamp(0.0, (self.bh - 1) as f64);
        let (ix, iy) = (fx.floor() as usize, fy.floor() as usize);
        let (ix1, iy1) = ((ix + 1).min(self.bw - 1), (iy + 1).min(self.bh - 1));
        let (tx, ty) = (fx - ix as f64, fy - iy as f64);
        let top = self.at(ix, iy) * (1.0 - tx) + self.at(ix1, iy) * tx;
        let bottom = self.at(ix, iy1) * (1.0 - tx) + self.at(ix1, iy1) * tx;
        top * (1.0 - ty) + bottom * ty
    }

    /// The outline (where the field crosses zero) as closed loops, traced by marching squares
    /// over the block centres. The field's border blocks lie outside, so every loop closes.
    fn outline(&self) -> Vec<Vec<[f64; 2]>> {
        let (bw, bh) = (self.bw, self.bh);
        if bw < 2 || bh < 2 {
            return Vec::new();
        }
        let inside = |x: usize, y: usize| self.at(x, y) < 0.0;
        // A crossing is named by its block edge: 2·block for the edge to the right neighbour,
        // 2·block + 1 for the edge to the one below.
        let id = |x: usize, y: usize, down: bool| 2 * (y * bw + x) + usize::from(down);
        let point = |id: usize| {
            let b = id / 2;
            let (x, y) = (b % bw, b / bw);
            let (x2, y2) = if id.is_multiple_of(2) { (x + 1, y) } else { (x, y + 1) };
            let (fa, fb) = (self.at(x, y), self.at(x2, y2));
            let t = if (fa - fb).abs() > 1e-12 { (fa / (fa - fb)).clamp(0.0, 1.0) } else { 0.5 };
            let (dx, dy) = ((x2 - x) as f64, (y2 - y) as f64);
            [self.x0 + (x as f64 + 0.5 + dx * t) * self.g, self.y0 + (y as f64 + 0.5 + dy * t) * self.g]
        };
        let mut links: HashMap<usize, [usize; 2]> = HashMap::new();
        let mut link = |a: usize, b: usize| {
            for (p, q) in [(a, b), (b, a)] {
                let e = links.entry(p).or_insert([usize::MAX; 2]);
                if e[0] == usize::MAX {
                    e[0] = q;
                } else {
                    e[1] = q;
                }
            }
        };
        for y in 0..bh - 1 {
            for x in 0..bw - 1 {
                let c = [inside(x, y), inside(x + 1, y), inside(x + 1, y + 1), inside(x, y + 1)];
                if c.iter().all(|&v| v == c[0]) {
                    continue;
                }
                // Top, right, bottom, left.
                let edges = [id(x, y, false), id(x + 1, y, true), id(x, y + 1, false), id(x, y, true)];
                let cross = [c[0] != c[1], c[1] != c[2], c[3] != c[2], c[0] != c[3]];
                let ks: Vec<usize> = (0..4).filter(|&k| cross[k]).collect();
                if let [a, b] = ks[..] {
                    link(edges[a], edges[b]);
                } else if ks.len() == 4 {
                    // A saddle: the centre decides which diagonal pair is joined.
                    let centre = self.at(x, y) + self.at(x + 1, y) + self.at(x + 1, y + 1) + self.at(x, y + 1) < 0.0;
                    if c[0] == centre {
                        link(edges[0], edges[1]);
                        link(edges[2], edges[3]);
                    } else {
                        link(edges[3], edges[0]);
                        link(edges[1], edges[2]);
                    }
                }
            }
        }
        let mut keys: Vec<usize> = links.keys().copied().collect();
        keys.sort_unstable();
        let mut seen: HashSet<usize> = HashSet::with_capacity(keys.len());
        let mut loops = Vec::new();
        for &start in &keys {
            if seen.contains(&start) {
                continue;
            }
            let mut lp = Vec::new();
            let (mut prev, mut cur) = (usize::MAX, start);
            loop {
                seen.insert(cur);
                lp.push(point(cur));
                let Some(&[a, b]) = links.get(&cur) else { break };
                let next = if a != prev { a } else { b };
                if next == usize::MAX || seen.contains(&next) {
                    break;
                }
                (prev, cur) = (cur, next);
            }
            if lp.len() >= 3 {
                loops.push(lp);
            }
        }
        loops
    }
}

/// Squared Euclidean distance (in blocks) from every block to the nearest block whose `mask`
/// equals `site` (Felzenszwalb & Huttenlocher's separable lower-envelope transform). About
/// 1e20 when there is none.
fn edt(mask: &[bool], site: bool, w: usize, h: usize) -> Vec<f64> {
    const FAR: f64 = 1e20;
    let mut d: Vec<f64> = mask.iter().map(|&m| if m == site { 0.0 } else { FAR }).collect();
    let mut f = vec![0.0; w.max(h)];
    let mut out = vec![0.0; w.max(h)];
    let mut v = vec![0usize; w.max(h)];
    let mut z = vec![0.0; w.max(h) + 1];
    for x in 0..w {
        for (y, fy) in f[..h].iter_mut().enumerate() {
            *fy = d[y * w + x];
        }
        edt_1d(&f[..h], &mut out[..h], &mut v, &mut z);
        for (y, o) in out[..h].iter().enumerate() {
            d[y * w + x] = *o;
        }
    }
    for row in d.chunks_mut(w) {
        f[..w].copy_from_slice(row);
        edt_1d(&f[..w], row, &mut v, &mut z);
    }
    d
}

/// One-dimensional squared distance transform of the sampled function `f`.
fn edt_1d(f: &[f64], out: &mut [f64], v: &mut [usize], z: &mut [f64]) {
    let n = f.len();
    if n == 0 {
        return;
    }
    let mut k = 0usize;
    v[0] = 0;
    z[0] = f64::NEG_INFINITY;
    z[1] = f64::INFINITY;
    let meet = |q: usize, p: usize| {
        let (qf, pf) = (q as f64, p as f64);
        ((f[q] + qf * qf) - (f[p] + pf * pf)) / (2.0 * (qf - pf))
    };
    for q in 1..n {
        let mut s = meet(q, v[k]);
        while k > 0 && s <= z[k] {
            k -= 1;
            s = meet(q, v[k]);
        }
        k += 1;
        v[k] = q;
        z[k] = s;
        z[k + 1] = f64::INFINITY;
    }
    k = 0;
    for (q, o) in out.iter_mut().enumerate() {
        let qf = q as f64;
        while z[k + 1] < qf {
            k += 1;
        }
        let p = v[k];
        *o = (qf - p as f64).powi(2) + f[p];
    }
}

/// Distance from `p` to the segment `a`–`b`.
fn seg_dist(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 0.0 { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
    dist2(p, [a[0] + dx * t, a[1] + dy * t]).sqrt()
}

/// Simplifies a closed loop (Douglas–Peucker, within `tol` px), which keeps its corners.
fn simplify(lp: &[[f64; 2]], tol: f64) -> Vec<[f64; 2]> {
    let n = lp.len();
    if n < 4 {
        return lp.to_vec();
    }
    let far = (1..n).max_by(|&a, &b| dist2(lp[0], lp[a]).total_cmp(&dist2(lp[0], lp[b]))).unwrap_or(n / 2);
    let mut keep = vec![false; n];
    keep[0] = true;
    keep[far] = true;
    // Spans (a, b) of the loop; b == n stands for point 0.
    let mut stack = vec![(0, far), (far, n)];
    while let Some((a, b)) = stack.pop() {
        let (pa, pb) = (lp[a], lp[b % n]);
        let mut best = (0.0, 0);
        for (i, &p) in lp.iter().enumerate().take(b).skip(a + 1) {
            let d = seg_dist(p, pa, pb);
            if d > best.0 {
                best = (d, i);
            }
        }
        if best.0 > tol {
            keep[best.1] = true;
            stack.push((a, best.1));
            stack.push((best.1, b));
        }
    }
    let out: Vec<[f64; 2]> = (0..n).filter(|&i| keep[i]).map(|i| lp[i]).collect();
    if out.len() >= 3 {
        return out;
    }
    // A speck thinner than the tolerance: keep a few of its points.
    (0..n).step_by((n / 4).max(1)).map(|i| lp[i]).collect()
}

/// Splits the sides of a closed loop longer than `step` into equal parts.
fn densify(lp: &[[f64; 2]], step: f64) -> Vec<[f64; 2]> {
    let mut out = Vec::with_capacity(lp.len());
    for (k, &a) in lp.iter().enumerate() {
        let b = lp[(k + 1) % lp.len()];
        let parts = (dist2(a, b).sqrt() / step).ceil().clamp(1.0, 1e4) as usize;
        for i in 0..parts {
            out.push(lerp(a, b, i as f64 / parts as f64));
        }
    }
    out
}

fn lerp(a: [f64; 2], b: [f64; 2], t: f64) -> [f64; 2] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

fn orient(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

/// Positive when `d` lies inside the circumcircle of the positively oriented `a`, `b`, `c`.
fn in_circle(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> f64 {
    let (ax, ay) = (a[0] - d[0], a[1] - d[1]);
    let (bx, by) = (b[0] - d[0], b[1] - d[1]);
    let (cx, cy) = (c[0] - d[0], c[1] - d[1]);
    (ax * ax + ay * ay) * (bx * cy - cx * by) - (bx * bx + by * by) * (ax * cy - cx * ay) + (cx * cx + cy * cy) * (ax * by - bx * ay)
}

const NONE: usize = usize::MAX;

/// A triangle of the Delaunay triangulation: vertices (positively oriented) and the neighbour
/// across the edge opposite each vertex.
#[derive(Clone, Copy)]
struct DTri {
    v: [usize; 3],
    n: [usize; 3],
    alive: bool,
}

/// Incremental Delaunay triangulation (Bowyer–Watson), started from a triangle around the area.
/// Vertices 0..3 are that triangle's.
struct Delaunay {
    pts: Vec<[f64; 2]>,
    tris: Vec<DTri>,
    stamp: Vec<u32>,
    pass: u32,
    last: usize,
}

impl Delaunay {
    fn new(lo: [f64; 2], hi: [f64; 2]) -> Delaunay {
        let (cx, cy) = (0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1]));
        let d = (hi[0] - lo[0]).max(hi[1] - lo[1]).max(1.0) * 4.0;
        let mut pts = vec![[cx - 2.0 * d, cy - d], [cx + 2.0 * d, cy - d], [cx, cy + 2.0 * d]];
        if orient(pts[0], pts[1], pts[2]) < 0.0 {
            pts.swap(1, 2);
        }
        Delaunay { pts, tris: vec![DTri { v: [0, 1, 2], n: [NONE; 3], alive: true }], stamp: vec![0], pass: 0, last: 0 }
    }

    /// The triangle holding `p`: a visibility walk from the last one made.
    fn locate(&self, p: [f64; 2]) -> Option<usize> {
        let mut t = if self.tris.get(self.last).is_some_and(|t| t.alive) { self.last } else { self.tris.iter().position(|t| t.alive)? };
        for _ in 0..self.tris.len() + 3 {
            let tri = self.tris.get(t)?;
            let step = (0..3).find(|&k| orient(self.pts[tri.v[(k + 1) % 3]], self.pts[tri.v[(k + 2) % 3]], p) < 0.0);
            match step {
                None => return Some(t),
                Some(k) if tri.n[k] != NONE => t = tri.n[k],
                Some(_) => return None,
            }
        }
        self.tris.iter().position(|tri| tri.alive && (0..3).all(|k| orient(self.pts[tri.v[(k + 1) % 3]], self.pts[tri.v[(k + 2) % 3]], p) >= 0.0))
    }

    /// Inserts `p`; returns its vertex index (an existing vertex's when `p` coincides with it).
    fn insert(&mut self, p: [f64; 2]) -> Option<usize> {
        let t0 = self.locate(p)?;
        if let Some(&v) = self.tris[t0].v.iter().find(|&&v| dist2(self.pts[v], p) < 1e-12) {
            return Some(v);
        }
        self.pass = self.pass.wrapping_add(1);
        let pass = self.pass;
        // The cavity: every triangle whose circumcircle holds `p`, grown from `t0`.
        let mut bad = vec![t0];
        self.stamp[t0] = pass;
        let mut i = 0;
        while let Some(&t) = bad.get(i) {
            i += 1;
            for k in 0..3 {
                let nb = self.tris[t].n[k];
                if nb == NONE || self.stamp[nb] == pass {
                    continue;
                }
                let [a, b, c] = self.tris[nb].v.map(|v| self.pts[v]);
                if in_circle(a, b, c, p) > 0.0 {
                    self.stamp[nb] = pass;
                    bad.push(nb);
                }
            }
        }
        let mut rim: Vec<(usize, usize, usize)> = Vec::new();
        for &t in &bad {
            let tri = self.tris[t];
            for k in 0..3 {
                let nb = tri.n[k];
                if nb == NONE || self.stamp[nb] != pass {
                    rim.push((tri.v[(k + 1) % 3], tri.v[(k + 2) % 3], nb));
                }
            }
            self.tris[t].alive = false;
        }
        let pi = self.pts.len();
        self.pts.push(p);
        let base = self.tris.len();
        for (i, &(a, b, o)) in rim.iter().enumerate() {
            self.tris.push(DTri { v: [a, b, pi], n: [NONE, NONE, o], alive: true });
            self.stamp.push(0);
            if let Some(ot) = self.tris.get_mut(o) {
                for k in 0..3 {
                    let (x, y) = (ot.v[(k + 1) % 3], ot.v[(k + 2) % 3]);
                    if (x == b && y == a) || (x == a && y == b) {
                        ot.n[k] = base + i;
                    }
                }
            }
        }
        for (i, &(a, b, _)) in rim.iter().enumerate() {
            let across_b = rim.iter().position(|r| r.0 == b).map_or(NONE, |j| base + j);
            let across_a = rim.iter().position(|r| r.1 == a).map_or(NONE, |j| base + j);
            self.tris[base + i].n[0] = across_b;
            self.tris[base + i].n[1] = across_a;
        }
        self.last = base;
        Some(pi)
    }

    fn edges(&self) -> HashSet<(usize, usize)> {
        let mut e = HashSet::new();
        for t in self.tris.iter().filter(|t| t.alive) {
            for k in 0..3 {
                let (a, b) = (t.v[k], t.v[(k + 1) % 3]);
                e.insert((a.min(b), a.max(b)));
            }
        }
        e
    }
}

/// Even-odd point-in-polygon test against closed outline segments, bucketed by row.
struct Inside<'a> {
    pts: &'a [[f64; 2]],
    segs: &'a [(usize, usize)],
    y0: f64,
    row: f64,
    rows: Vec<Vec<usize>>,
}

impl<'a> Inside<'a> {
    fn new(pts: &'a [[f64; 2]], segs: &'a [(usize, usize)], row: f64) -> Self {
        let y0 = segs.iter().flat_map(|&(a, b)| [pts[a][1], pts[b][1]]).fold(f64::MAX, f64::min);
        let y1 = segs.iter().flat_map(|&(a, b)| [pts[a][1], pts[b][1]]).fold(f64::MIN, f64::max);
        let n = if y1 >= y0 { ((y1 - y0) / row).floor().clamp(0.0, 1e5) as usize + 1 } else { 0 };
        let mut rows = vec![Vec::new(); n];
        for (i, &(a, b)) in segs.iter().enumerate() {
            let (lo, hi) = (pts[a][1].min(pts[b][1]), pts[a][1].max(pts[b][1]));
            let (r0, r1) = (((lo - y0) / row).floor() as usize, ((hi - y0) / row).floor() as usize);
            for r in rows.iter_mut().take(r1 + 1).skip(r0) {
                r.push(i);
            }
        }
        Inside { pts, segs, y0, row, rows }
    }

    fn contains(&self, p: [f64; 2]) -> bool {
        if p[1] < self.y0 {
            return false;
        }
        let Some(row) = self.rows.get(((p[1] - self.y0) / self.row).floor() as usize) else { return false };
        let mut odd = false;
        for &i in row {
            let (a, b) = (self.pts[self.segs[i].0], self.pts[self.segs[i].1]);
            if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]) {
                odd = !odd;
            }
        }
        odd
    }
}

/// Most outline points the mesh takes; a busier outline is simplified more coarsely.
const MAX_OUTLINE_POINTS: usize = 3200;

/// Builds the mesh over the covered part of `src` inside `bounds`.
///
/// The outline of the opaque region grown by `expansion` is traced, simplified (corners kept)
/// and split into sides no longer than the density's spacing; a triangular lattice at that
/// spacing fills the inside, at least half a step from the outline. The mesh is the
/// Delaunay triangulation of those points with the outline's sides recovered (split until
/// each is an edge), minus the triangles outside the outline.
fn build_mesh(src:&crate::Pixels, density:u32) -> PuppetMesh {
    let long=f64::from(src.width.max(src.height));
    let spacing=(long/f64::from(density)).max(2.0);
    let field=Field::new(src, (long/1024.0).max(1.0));
    let loops = field.outline();
    let empty = PuppetMesh::default();
    if loops.is_empty() {
        return empty;
    }
    let mut tol = (0.5 * field.g).max(0.5);
    let rings = loop {
        let rings: Vec<Vec<[f64; 2]>> = loops.iter().map(|l| densify(&simplify(l, tol), spacing)).collect();
        if rings.iter().map(Vec::len).sum::<usize>() <= MAX_OUTLINE_POINTS || tol > spacing {
            break rings;
        }
        tol *= 2.0;
    };
    if rings.iter().map(Vec::len).sum::<usize>() > MAX_OUTLINE_POINTS {return empty;}
    let (lo, hi) = ([field.x0, field.y0], [field.x0 + field.bw as f64 * field.g, field.y0 + field.bh as f64 * field.g]);
    let mut dl = Delaunay::new(lo, hi);
    let mut segs: Vec<(usize, usize)> = Vec::new();
    for ring in &rings {
        let idx: Vec<usize> = ring.iter().filter_map(|&p| dl.insert(p)).collect();
        for (k, &a) in idx.iter().enumerate() {
            let b = idx[(k + 1) % idx.len()];
            if a != b {
                segs.push((a, b));
            }
        }
    }
    // Deterministic jitter breaks long grid lines without crowding the boundary.
    let rise = spacing * 3f64.sqrt() / 2.0;
    let rows = ((hi[1] - lo[1]) / rise).ceil() as usize;
    let cols = ((hi[0] - lo[0]) / spacing).ceil() as usize;
    for j in 0..=rows {
        for i in 0..=cols {
            let phase = (i as f64 * 12.9898 + j as f64 * 78.233).sin();
            let offset = (i as f64 * 43.17 - j as f64 * 5.71).sin();
            let p = [lo[0] + (i as f64 + 0.5 * (j % 2) as f64 + phase*0.16) * spacing,
                     lo[1] + (j as f64 + offset*0.16) * rise];
            if field.value(p) < -0.5 * spacing {
                dl.insert(p);
            }
        }
    }
    // Recover the outline's sides: split a side the triangulation lacks at its midpoint.
    let mut budget = segs.len() * 2;
    for _ in 0..8 {
        let edges = dl.edges();
        let mut next = Vec::with_capacity(segs.len());
        let mut split = false;
        for &(a, b) in &segs {
            if budget == 0 || edges.contains(&(a.min(b), a.max(b))) {
                next.push((a, b));
                continue;
            }
            match dl.insert(lerp(dl.pts[a], dl.pts[b], 0.5)) {
                Some(c) if c != a && c != b => {
                    next.push((a, c));
                    next.push((c, b));
                    budget -= 1;
                    split = true;
                }
                _ => next.push((a, b)),
            }
        }
        segs = next;
        if !split {
            break;
        }
    }
    let inside = Inside::new(&dl.pts, &segs, spacing);
    let mut tris: Vec<[usize; 3]> = Vec::new();
    for t in dl.tris.iter().filter(|t| t.alive && t.v.iter().all(|&v| v >= 3)) {
        let [a, b, c] = t.v.map(|v| dl.pts[v]);
        if orient(a, b, c) > 1e-9 && inside.contains([(a[0] + b[0] + c[0]) / 3.0, (a[1] + b[1] + c[1]) / 3.0]) {
            tris.push(t.v);
        }
    }
    if tris.is_empty() {
        return empty;
    }
    // Keep the vertices in use, numbered for a narrow band in the solver's matrix.
    let pos = &dl.pts;
    let order = band_order(pos, &tris);
    let mut remap = vec![usize::MAX; pos.len()];
    for (new, &old) in order.iter().enumerate() {
        remap[old] = new;
    }
    PuppetMesh { verts: order.iter().map(|&i| pos[i]).collect(), tris: tris.iter().map(|t| t.map(|i| remap[i])).collect() }
}

/// The vertices `tris` use, in reverse Cuthill–McKee order (breadth first from the topmost
/// vertex of each piece, lower degrees first), which keeps the solver's banded factor small.
fn band_order(pos: &[[f64; 2]], tris: &[[usize; 3]]) -> Vec<usize> {
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); pos.len()];
    for t in tris {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            adj[a].push(b);
            adj[b].push(a);
        }
    }
    for a in &mut adj {
        a.sort_unstable();
        a.dedup();
    }
    let mut starts: Vec<usize> = (0..pos.len()).filter(|&i| !adj[i].is_empty()).collect();
    starts.sort_by(|&a, &b| pos[a][1].total_cmp(&pos[b][1]).then(pos[a][0].total_cmp(&pos[b][0])));
    let mut seen = vec![false; pos.len()];
    let mut order = Vec::with_capacity(starts.len());
    for s in starts {
        if seen[s] {
            continue;
        }
        seen[s] = true;
        let first = order.len();
        order.push(s);
        let mut i = first;
        while let Some(&v) = order.get(i) {
            i += 1;
            let mut next: Vec<usize> = adj[v].iter().copied().filter(|&w| !seen[w]).collect();
            next.sort_by_key(|&w| adj[w].len());
            for w in next {
                seen[w] = true;
                order.push(w);
            }
        }
    }
    order.reverse();
    order
}
fn dist2(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)
}

impl AlphaMesh {
    pub(super) fn valid(&self)->bool {
        let n=self.vertices.len();
        (3..=6400).contains(&n) && !self.tris.is_empty() && self.tris.len()<=12800
            && self.vertices.iter().all(|p|p.is_finite() && p.x.abs()<=super::MAX_EXTENT && p.y.abs()<=super::MAX_EXTENT)
            && self.tris.iter().all(|t|t.iter().all(|&i|(i as usize)<n))
    }

    pub fn counts(&self)->(usize,usize) { (self.vertices.len(),self.tris.len()) }

    pub fn build(grid:Grid, pixels:&crate::Pixels, matrix:anicraft_geom::Affine)->Option<Self> {
        let (w,h)=(pixels.width as usize,pixels.height as usize);
        if w==0 || h==0 || pixels.rgba.len()!=w*h*4 || matrix.m[1]!=0.0 || matrix.m[2]!=0.0 {return None;}
        let a=matrix.apply(Vec2::ZERO);
        let b=matrix.apply(Vec2::new(w as f32,h as f32));
        if a.distance(grid.min)>0.5 || b.distance(grid.max)>0.5 {return None;}
        let mesh=build_mesh(pixels,grid.nx.max(grid.ny));
        let vertices=mesh.verts.iter().map(|&[x,y]|matrix.apply(Vec2::new(x as f32,y as f32))).collect();
        let tris=mesh.tris.iter().map(|t|t.map(|i|i as u32)).collect();
        let result=Self{vertices,tris};
        result.valid().then_some(result)
    }
    // Pins just outside the silhouette use the closest point on a mesh edge.
    pub(super) fn locate(&self,p:Vec2)->([u32;3],Vec2) {
        let mut best=(f32::INFINITY,self.tris[0],p);
        for &tri in &self.tris {
            let v=tri.map(|i|self.vertices[i as usize]);
            if let Some((a,b,c))=barycentric(v[0],v[1],v[2],p) && a.min(b).min(c)>=-1e-5 {return (tri,p);}
            for k in 0..3 {
                let a=v[k];
                let d=v[(k+1)%3]-a;
                let q=a+d*((p-a).dot(d)/d.dot(d).max(1e-20)).clamp(0.,1.);
                let dist=q.distance(p);
                if dist<best.0 {best=(dist,tri,q);}
            }
        }
        (best.1,best.2)
    }

    pub(super) fn outline(&self,shown:&[Vec2])->Path {
        let mut edges=BTreeMap::new();
        for &[a,b,c] in &self.tris {
            for (i,j) in [(a,b),(b,c),(c,a)] {
                if edges.remove(&(j,i)).is_none() {edges.insert((i,j),());}
            }
        }
        let mut cmds=Vec::new();
        while let Some(((start,mut end),()))=edges.pop_first() {
            cmds.push(PathCmd::MoveTo(shown[start as usize]));
            while end!=start {
                cmds.push(PathCmd::LineTo(shown[end as usize]));
                let Some((&edge,_))=edges.range((end,0)..=(end,u32::MAX)).next() else {break};
                edges.remove(&edge);
                end=edge.1;
            }
            cmds.push(PathCmd::Close);
        }
        Path{cmds}
    }
}
