//! Triangle ARAP. The local step fits one proper 2D rotation per triangle.
//! The global step minimizes rotated edge residuals plus stiff barycentric
//! pin constraints. Conflicting handles in one triangle get a least-squares fit.
use super::{Grid, Vec2, barycentric, mls_rigid};
use std::cell::RefCell;
use std::sync::Arc;
use super::AlphaMesh;

type Point = [f64; 2];
const STIFFNESS: f64 = 100_000.0;
const ITERATIONS: usize = 12;

fn point(p: Vec2) -> Point { [f64::from(p.x), f64::from(p.y)] }

// Lower triangle stored by row, diagonal first. Grid edges and the three
// vertices of any constraint all fit within one grid row plus one diagonal.
struct Band {
    stride: usize,
    data: Vec<f64>,
}

impl Band {
    fn add(&mut self, i: usize, j: usize, value: f64) {
        let row = i.max(j);
        self.data[row * self.stride + i.abs_diff(j)] += value;
    }

    fn factor(&mut self, n: usize) -> Option<()> {
        let s = self.stride;
        for i in 0..n {
            let first = i.saturating_sub(s - 1);
            for j in first..=i {
                let index = i * s + (i - j);
                let mut a = self.data[index];
                for k in first..j {
                    a -= self.data[i*s + (i-k)] * self.data[j*s + (j-k)];
                }
                self.data[index] = if i == j {
                    if !a.is_finite() || a <= 1e-12 { return None; }
                    a.sqrt()
                } else { a / self.data[j*s] };
            }
        }
        Some(())
    }

    fn solve(&self, b: &mut [Point]) {
        let s = self.stride;
        for i in 0..b.len() {
            let [mut x, mut y] = b[i];
            for j in i.saturating_sub(s-1)..i {
                let a = self.data[i*s + (i-j)];
                x -= a * b[j][0];
                y -= a * b[j][1];
            }
            b[i] = [x / self.data[i*s], y / self.data[i*s]];
        }
        for i in (0..b.len()).rev() {
            let [mut x, mut y] = b[i];
            for j in i+1..(i+s).min(b.len()) {
                let a = self.data[j*s + (j-i)];
                x -= a * b[j][0];
                y -= a * b[j][1];
            }
            b[i] = [x / self.data[i*s], y / self.data[i*s]];
        }
    }
}

struct System {
    grid: Grid,
    alpha: Option<Arc<AlphaMesh>>,
    offsets: Vec<Vec2>,
    sites: Vec<Vec2>,
    constraints: Vec<[(usize, f64); 3]>,
    faces: Vec<[(usize, usize, Point); 3]>,
    lower: Band,
    last: Option<(Vec<Vec2>, Vec<Vec2>)>,
}

impl System {
    fn build(grid: Grid, rest: &[Vec2], pins: &[(Vec2, Vec2)], alpha: Option<&Arc<AlphaMesh>>) -> Option<Self> {
        let triangles = alpha.map_or_else(||grid.triangles(), |m|m.tris.clone());
        let stride = triangles.iter().map(|&[a,b,c]| (a.max(b).max(c)-a.min(b).min(c)) as usize + 1).max()?;
        if stride > 192 || rest.len()*stride*stride > 64_000_000 { return None; }
        let mut offsets = Vec::new();
        let mut lower = Band { stride, data: vec![0.0; rest.len() * stride] };
        let mut faces = Vec::new();
        if alpha.is_some() {
            // Stabilize the translation nullspace of disconnected islands.
            for i in 0..rest.len() { lower.add(i,i,1e-8); }
        }
        for tri in triangles {
            let [a,b,c] = tri.map(|v| v as usize);
            faces.push([(a,b),(b,c),(c,a)].map(|(i,j)| {
                lower.add(i,i,1.0);
                lower.add(j,j,1.0);
                lower.add(i,j,-1.0);
                (i,j,point(rest[i] - rest[j]))
            }));
        }
        let mut constraints = Vec::with_capacity(pins.len());
        for &(p, _) in pins {
            let (tri, q) = alpha.map_or_else(||(grid.locate(p), p), |m|m.locate(p));
            offsets.push(p-q);
            let [a,b,c] = tri.map(|v|v as usize);
            let p = q;
            let (u,v,w) = barycentric(rest[a],rest[b],rest[c],p)?;
            let sum = f64::from(u) + f64::from(v) + f64::from(w);
            if !sum.is_finite() || sum.abs() < 1e-10 { return None; }
            let row = [(a,f64::from(u)/sum),(b,f64::from(v)/sum),(c,f64::from(w)/sum)];
            for (k, &(i, wi)) in row.iter().enumerate() {
                for &(j, wj) in &row[..=k] { lower.add(i,j,STIFFNESS * wi * wj); }
            }
            constraints.push(row);
        }
        lower.factor(rest.len())?;
        Some(Self { grid, alpha:alpha.cloned(), offsets, sites: pins.iter().map(|p| p.0).collect(), constraints, faces, lower, last: None })
    }

    fn deform(&mut self, rest: &[Vec2], pins: &[(Vec2, Vec2)]) -> Option<Vec<Vec2>> {
        if let Some((targets, result)) = &self.last
            && targets.iter().copied().eq(pins.iter().map(|p| p.1)) {
            return Some(result.clone());
        }
        let mut fixed = vec![[0.0; 2]; rest.len()];
        if self.alpha.is_some() {
            for (b, &p) in fixed.iter_mut().zip(rest) { *b = point(p).map(|v|v*1e-8); }
        }
        for ((row, &(_, target)), &offset) in self.constraints.iter().zip(pins).zip(&self.offsets) {
            let target = target-offset;
            let [x,y] = point(target);
            for &(i,w) in row {
                fixed[i][0] += STIFFNESS * w * x;
                fixed[i][1] += STIFFNESS * w * y;
            }
        }
        // Start from the same pose regardless of playback/scrubbing order.
        let mut q: Vec<_> = rest.iter().map(|&p| point(mls_rigid(pins,p))).collect();
        let mut rhs = fixed.clone();
        for _ in 0..ITERATIONS {
            rhs.copy_from_slice(&fixed);
            for face in &self.faces {
                let (mut dot, mut cross) = (0.0, 0.0);
                for &(i,j,[x,y]) in face {
                    let dx = q[i][0] - q[j][0];
                    let dy = q[i][1] - q[j][1];
                    dot += x*dx + y*dy;
                    cross += x*dy - y*dx;
                }
                let len = dot.hypot(cross);
                let (c,s) = if len > 1e-14 { (dot/len,cross/len) } else { (1.0,0.0) };
                for &(i,j,[x,y]) in face {
                    let (dx,dy) = (c*x-s*y, s*x+c*y);
                    rhs[i][0] += dx;
                    rhs[i][1] += dy;
                    rhs[j][0] -= dx;
                    rhs[j][1] -= dy;
                }
            }
            self.lower.solve(&mut rhs);
            let converged = q.iter().zip(&rhs).all(|(a,b)| (a[0]-b[0]).abs().max((a[1]-b[1]).abs()) < 1e-4);
            std::mem::swap(&mut q, &mut rhs);
            if converged { break; }
        }
        let result: Vec<_> = q.into_iter().map(|[x,y]| Vec2::new(x as f32,y as f32)).collect();
        if result.iter().any(|p| !p.is_finite()) { return None; }
        self.last = Some((pins.iter().map(|p| p.1).collect(), result.clone()));
        Some(result)
    }
}

thread_local! {
    static CACHE: RefCell<Option<System>> = const { RefCell::new(None) };
}

pub(super) fn solve(grid: Grid, rest: &[Vec2], pins: &[(Vec2, Vec2)], alpha: Option<&Arc<AlphaMesh>>) -> Option<Vec<Vec2>> {
    if let &[(from,to)] = pins {
        let delta = to - from;
        return Some(rest.iter().map(|&p| p + delta).collect());
    }
    // Never hold a cache borrow across a solve.
    let cached = CACHE.with(|slot| slot.take());
    let mut system = match cached {
        Some(s) if s.grid == grid && s.alpha.as_ref() == alpha && s.sites.iter().copied().eq(pins.iter().map(|p| p.0)) => s,
        _ => System::build(grid,rest,pins,alpha)?,
    };
    let result = system.deform(rest,pins);
    CACHE.with(|slot| slot.replace(Some(system)));
    result
}
