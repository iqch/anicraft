//! Clamped non-rational NURBS for layer-FX channel curves and environment profiles.
//! Degree is 1, 2, or 3 depending on the number of control vertices. Knot vectors
//! are persisted so Boehm knot insertion preserves the *entire* curve, not merely
//! the value at the mouse click. Old two-element arrays remain readable.
use serde_json::{Value, json};

pub const MAX_FX_CURVE_POINTS: usize = 16;

#[derive(Clone, Debug, PartialEq)]
pub struct FxCurve {
    pub points: Vec<[f32; 2]>,
    pub degree: usize,
    pub knots: Vec<f32>,
}

impl FxCurve {
    pub fn from_value(value: &Value, default: &Value) -> Self {
        Self::parse(value).or_else(|| Self::parse(default)).unwrap_or_else(|| Self::from_points(vec![[0.0, 0.0], [1.0, 1.0]]))
    }

    pub fn parse(value: &Value) -> Option<Self> {
        let array = value.as_array().or_else(|| value.get("points").and_then(Value::as_array))?;
        if !(2..=MAX_FX_CURVE_POINTS).contains(&array.len()) { return None; }
        let mut points = Vec::with_capacity(array.len());
        for pair in array {
            let p = pair.as_array().filter(|p| p.len() == 2)?;
            let x = p[0].as_f64()? as f32;
            let y = p[1].as_f64()? as f32;
            if !x.is_finite() || !y.is_finite() || !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y)
                || points.last().is_some_and(|last: &[f32; 2]| x <= last[0]) { return None; }
            points.push([x, y]);
        }
        let degree = value.get("degree").and_then(Value::as_u64).map_or((points.len() - 1).min(3), |n| n as usize);
        if degree != (points.len() - 1).min(3) { return None; }
        let mut curve = Self::from_points(points);
        if let Some(knots) = value.get("knots") {
            let entries = knots.as_array().filter(|k| k.len() == curve.points.len() + degree + 1)?;
            let mut parsed = Vec::with_capacity(entries.len());
            for value in entries {
                let k = value.as_f64()? as f32;
                if !k.is_finite() || !(0.0..=1.0).contains(&k) || parsed.last().is_some_and(|v| k < *v) { return None; }
                parsed.push(k);
            }
            if parsed.iter().take(degree + 1).any(|v| *v != 0.0) || parsed.iter().rev().take(degree + 1).any(|v| *v != 1.0) { return None; }
            curve.knots = parsed;
        }
        Some(curve)
    }

    pub fn from_points(mut points: Vec<[f32; 2]>) -> Self {
        if points.len() < 2 { points = vec![[0.0, 0.0], [1.0, 1.0]]; }
        let degree = points.len().saturating_sub(1).min(3);
        let n = points.len();
        let mut knots = vec![0.0; degree + 1];
        if n > degree {
            for i in 1..n - degree { knots.push(i as f32 / (n - degree) as f32); }
        }
        knots.extend(std::iter::repeat_n(1.0, degree + 1));
        Self { points, degree, knots }
    }

    pub fn to_value(&self) -> Value {
        json!({"points": self.points, "degree": self.degree, "knots": self.knots})
    }

    fn eval_parameter(&self, t: f32) -> [f32; 2] {
        let p = self.degree;
        let n = self.points.len();
        if t <= 0.0 { return self.points[0]; }
        if t >= 1.0 { return self.points[n - 1]; }
        let span = (p..n).find(|&k| t >= self.knots[k] && t < self.knots[k + 1]).unwrap_or(n - 1);
        let mut d = [[0.0; 2]; 4];
        for (j, entry) in d.iter_mut().enumerate().take(p + 1) { *entry = self.points[span - p + j]; }
        for r in 1..=p {
            for j in (r..=p).rev() {
                let i = span - p + j;
                let denom = self.knots[i + p - r + 1] - self.knots[i];
                let alpha = if denom > 0.0 { ((t - self.knots[i]) / denom).clamp(0.0, 1.0) } else { 0.0 };
                for c in 0..2 { d[j][c] = d[j - 1][c] * (1.0 - alpha) + d[j][c] * alpha; }
            }
        }
        d[p]
    }

    fn parameter_for_x(&self, x: f32) -> f32 {
        let mut lo = 0.0f32;
        let mut hi = 1.0f32;
        for _ in 0..24 {
            let mid = (lo + hi) * 0.5;
            if self.eval_parameter(mid)[0] < x { lo = mid; } else { hi = mid; }
        }
        (lo + hi) * 0.5
    }

    pub fn sample(&self, x: f32) -> f32 {
        if x <= self.points[0][0] { return self.points[0][1]; }
        if x >= self.points[self.points.len() - 1][0] { return self.points[self.points.len() - 1][1]; }
        self.eval_parameter(self.parameter_for_x(x))[1].clamp(0.0, 1.0)
    }

    /// Insert at the requested curve abscissa without deforming the existing curve.
    /// Before degree 3 this is Bezier degree elevation; afterwards it is Boehm
    /// knot insertion, which also moves adjacent control vertices as required.
    pub fn insert_at_x(&mut self, x: f32) -> Option<usize> {
        if self.points.len() >= MAX_FX_CURVE_POINTS || self.points[self.points.len() - 1][0] - self.points[0][0] <= 0.0002 { return None; }
        if self.degree < 3 {
            let p = self.degree + 1;
            let mut points = Vec::with_capacity(self.points.len() + 1);
            points.push(self.points[0]);
            for i in 1..p {
                let alpha = i as f32 / p as f32;
                let a = self.points[i - 1];
                let b = self.points[i];
                points.push([a[0] * alpha + b[0] * (1.0 - alpha), a[1] * alpha + b[1] * (1.0 - alpha)]);
            }
            points.push(*self.points.last()?);
            *self = Self::from_points(points);
            return Some((1..self.points.len() - 1).min_by(|&a, &b| (self.points[a][0] - x).abs().total_cmp(&(self.points[b][0] - x).abs())).unwrap_or(1));
        }
        let u = self.parameter_for_x(x.clamp(self.points[0][0] + 0.0001, self.points[self.points.len() - 1][0] - 0.0001));
        let n = self.points.len();
        let p = self.degree;
        let k = (p..n).find(|&i| u >= self.knots[i] && u < self.knots[i + 1]).unwrap_or(n - 1);
        let s = self.knots.iter().filter(|&&v| (u - v).abs() < 1.0e-6).count();
        if s >= p { return None; }
        let mut pts = vec![[0.0; 2]; n + 1];
        for i in 0..=k - p { pts[i] = self.points[i]; }
        for i in k - s..n { pts[i + 1] = self.points[i]; }
        for i in k - p + 1..=k - s {
            let denominator = self.knots[i + p] - self.knots[i];
            let alpha = if denominator > 0.0 { (u - self.knots[i]) / denominator } else { 0.0 };
            for channel in 0..2 { pts[i][channel] = alpha * self.points[i][channel] + (1.0 - alpha) * self.points[i - 1][channel]; }
        }
        let mut knots = self.knots.clone();
        knots.insert(k + 1, u);
        self.points = pts;
        self.knots = knots;
        Some((k - p + 1).min(self.points.len() - 2))
    }

    pub fn remove_control(&mut self, i: usize) {
        if i == 0 || i + 1 >= self.points.len() || self.points.len() <= 2 { return; }
        let mut points = self.points.clone();
        points.remove(i);
        *self = Self::from_points(points);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn insertion_preserves_curve_at_every_degree() {
        let mut curve = FxCurve::from_points(vec![[0.0, 0.2], [1.0, 0.8]]);
        for x in [0.15, 0.72, 0.33, 0.56, 0.82, 0.44] {
            let before: Vec<f32> = (0..=100).map(|i| curve.sample(i as f32 / 100.0)).collect();
            assert!(curve.insert_at_x(x).is_some());
            for (i, old) in before.into_iter().enumerate() {
                assert!((curve.sample(i as f32 / 100.0) - old).abs() < 0.0005);
            }
        }
    }
}
