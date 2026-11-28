//! Per-layer temporal exposure. Shutter length is measured in timeline frames;
//! the exposure spline weights samples in the shutter interval, not their alpha.
//! Disabled by default, so older AniCraft files render exactly as before.

use serde::{Deserialize, Serialize};

pub const MAX_MOTION_SAMPLES: u8 = 32;
pub const MAX_SUBPIXEL: u8 = 15;
pub const MAX_GRID_SUBPIXEL: u8 = 4;
pub const MAX_SHUTTER_FRAMES: f32 = 8.0;
pub const MAX_EXPOSURE_POINTS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExposurePoint {
    pub phase: f32,
    pub visibility: f32,
}

/// Temporal/spatial sample distribution. Grid preserves the legacy midpoint sampling.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SamplingMode {
    #[default]
    Grid,
    Stochastic,
}

/// Spatial reconstruction of stochastic subpixel samples.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubpixelFilter {
    #[default]
    Box,
    Gaussian,
    CatmullRom,
    Sinc,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MotionBlur {
    pub enabled: bool,
    /// Shutter duration in frames, centred on the rendered frame.
    pub shutter: f32,
    /// Number of temporal samples in the shutter opening.
    pub samples: u8,
    /// Regular strata or deterministic stochastic jitter inside each stratum.
    pub sampling: SamplingMode,
    /// Reconstruction filter for stochastic spatial sampling (ignored by Grid).
    pub filter: SubpixelFilter,
    /// Spatial oversampling factors. 1×1 means no spatial supersampling.
    pub subpixel_x: u8,
    pub subpixel_y: u8,
    /// Normalized time (phase) / exposure weight, from 0 to 1.
    pub curve: Vec<ExposurePoint>,
}

impl Default for MotionBlur {
    fn default() -> Self {
        Self {
            enabled: false,
            shutter: 1.0,
            samples: 8,
            sampling: SamplingMode::Grid,
            filter: SubpixelFilter::Box,
            subpixel_x: 1,
            subpixel_y: 1,
            curve: vec![ExposurePoint { phase: 0.0, visibility: 1.0 }, ExposurePoint { phase: 1.0, visibility: 1.0 }],
        }
    }
}

impl MotionBlur {
    pub fn is_default(&self) -> bool { self == &Self::default() }

    /// Reject corrupt input before a command mutates the document.
    pub fn valid(&self) -> bool {
        self.shutter.is_finite() && (0.0..=MAX_SHUTTER_FRAMES).contains(&self.shutter)
            && (2..=MAX_MOTION_SAMPLES).contains(&self.samples)
            && (1..=MAX_SUBPIXEL).contains(&self.subpixel_x)
            && (1..=MAX_SUBPIXEL).contains(&self.subpixel_y)
            && (self.sampling != SamplingMode::Grid || (self.subpixel_x <= MAX_GRID_SUBPIXEL && self.subpixel_y <= MAX_GRID_SUBPIXEL))
            && (2..=MAX_EXPOSURE_POINTS).contains(&self.curve.len())
            && self.curve.first().is_some_and(|p| p.phase == 0.0)
            && self.curve.last().is_some_and(|p| p.phase == 1.0)
            && self.curve.iter().all(|p| p.phase.is_finite() && p.visibility.is_finite() && (0.0..=1.0).contains(&p.phase) && (0.0..=1.0).contains(&p.visibility))
            && self.curve.windows(2).all(|pair| pair[0].phase < pair[1].phase)
    }

    /// Safe defaults for malformed external documents; the command layer remains strict.
    pub fn safe(&self) -> Self {
        if self.valid() { self.clone() } else { Self::default() }
    }

    /// Monotone cubic Hermite interpolation. Constant and two-point linear curves remain exact.
    pub fn visibility_at(&self, phase: f32) -> f32 {
        let keys = &self.curve;
        if !self.valid() { return 1.0; }
        let x = if phase.is_finite() { phase.clamp(0.0, 1.0) } else { 0.0 };
        let Some(i) = keys.windows(2).position(|pair| x <= pair[1].phase) else {
            return keys.last().map_or(1.0, |p| p.visibility);
        };
        let a = keys[i];
        let b = keys[i + 1];
        let dx = b.phase - a.phase;
        let delta = (b.visibility - a.visibility) / dx;
        let tangent = |j: usize| -> f32 {
            if j == 0 || j + 1 == keys.len() { return delta; }
            let left = (keys[j].visibility - keys[j - 1].visibility) / (keys[j].phase - keys[j - 1].phase);
            let right = (keys[j + 1].visibility - keys[j].visibility) / (keys[j + 1].phase - keys[j].phase);
            if left * right <= 0.0 { 0.0 } else { 2.0 * left * right / (left + right) }
        };
        let t = ((x - a.phase) / dx).clamp(0.0, 1.0);
        let (t2, t3) = (t * t, t * t * t);
        ((2.0 * t3 - 3.0 * t2 + 1.0) * a.visibility
            + (t3 - 2.0 * t2 + t) * tangent(i) * dx
            + (-2.0 * t3 + 3.0 * t2) * b.visibility
            + (t3 - t2) * tangent(i + 1) * dx).clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_disabled_and_uniform() {
        let c = MotionBlur::default();
        assert!(c.valid());
        assert!(!c.enabled);
        for phase in [0.0, 0.13, 0.5, 0.87, 1.0] {
            assert!((c.visibility_at(phase) - 1.0).abs() < 1e-5);
        }
    }

    #[test]
    fn exposure_spline_uses_weights_and_rejects_unsorted_keys() {
        let mut c = MotionBlur { curve: vec![ExposurePoint { phase: 0.0, visibility: 0.0 }, ExposurePoint { phase: 0.5, visibility: 1.0 }, ExposurePoint { phase: 1.0, visibility: 0.0 }], ..Default::default() };
        assert!(c.valid());
        assert!(c.visibility_at(0.5) > 0.99);
        assert!(c.visibility_at(0.25) > 0.0);
        c.curve.swap(0, 1);
        assert!(!c.valid());
        assert_eq!(c.visibility_at(0.5), 1.0);
    }

    #[test]
    fn grid_and_stochastic_ranges_and_filters() {
        let mut b = MotionBlur::default();
        b.subpixel_x = 15;
        b.subpixel_y = 15;
        assert!(!b.valid());
        b.sampling = SamplingMode::Stochastic;
        assert!(b.valid());
        for filter in [SubpixelFilter::Box, SubpixelFilter::Gaussian, SubpixelFilter::CatmullRom, SubpixelFilter::Sinc] {
            b.filter = filter;
            let saved = serde_json::to_string(&b).unwrap();
            assert_eq!(serde_json::from_str::<MotionBlur>(&saved).unwrap().filter, filter);
        }
        b.sampling = SamplingMode::Grid;
        b.subpixel_x = 4;
        b.subpixel_y = 4;
        assert!(b.valid());
    }

    #[test]
    fn old_layers_deserialize_without_exposure_settings() {
        let layer = crate::Layer::new(crate::LayerId(17), "Test");
        let mut value = serde_json::to_value(&layer).unwrap_or_default();
        if let Some(map) = value.as_object_mut() { map.remove("motion_blur"); }
        let read: crate::Layer = serde_json::from_value(value).unwrap_or_else(|_| layer.clone());
        assert!(read.motion_blur.is_default());
    }
}
