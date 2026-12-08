//! AniCraft USD/Hydra object specification (native helper protocol compatible with VectorCraft).
//! No SDK is loaded in AniCraft. The helper is an independent child process.
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UsdHydra {
    pub spec: UsdHydraSpec,
    /// Signature of the last image actually installed in the symbol.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_signature: Option<String>,
    /// One self-contained encoded image. It is not a Library bitmap and is not an independent
    /// resource until Break Apart materializes a normal Shape/Bitmap pair.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedded_image: Option<crate::Bitmap>,
    /// Changes when a re-render replaces pixels without changing any USD settings.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cache_generation: u64,
    /// Frame-to-frame view/camera keys in the existing scene's zero-based time space.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub view_keys: Vec<UsdViewKey>,
}
fn is_zero(n: &u64) -> bool { *n == 0 }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsdViewPose {
    pub camera: String,
    pub frame: f64,
    pub yaw: f64,
    pub pitch: f64,
    pub roll: f64,
    pub zoom: f64,
    pub distance: f64,
    pub target: [f64; 3],
    pub fov: f64,
    pub frame_scene: bool,
}
impl UsdViewPose {
    pub fn from_spec(s: &UsdHydraSpec) -> Self {
        Self { camera:s.camera.clone(), frame:s.frame, yaw:s.yaw, pitch:s.pitch, roll:s.roll,
            zoom:s.zoom, distance:s.distance, target:s.target, fov:s.fov, frame_scene:s.frame_scene }
    }
    pub fn apply(&self, s: &mut UsdHydraSpec) {
        s.camera=self.camera.clone(); s.frame=self.frame; s.yaw=self.yaw; s.pitch=self.pitch;
        s.roll=self.roll; s.zoom=self.zoom; s.distance=self.distance; s.target=self.target;
        s.fov=self.fov; s.frame_scene=self.frame_scene;
    }
    fn between(a: &Self, b: &Self, t: f64) -> Self {
        let lerp=|x:f64,y:f64| x+(y-x)*t;
        Self { camera:if t < 1.0 {a.camera.clone()} else {b.camera.clone()},
            frame:lerp(a.frame,b.frame), yaw:lerp(a.yaw,b.yaw), pitch:lerp(a.pitch,b.pitch),
            roll:lerp(a.roll,b.roll), zoom:lerp(a.zoom,b.zoom), distance:lerp(a.distance,b.distance),
            target:std::array::from_fn(|i|lerp(a.target[i],b.target[i])), fov:lerp(a.fov,b.fov),
            frame_scene:if t < 1.0 {a.frame_scene} else {b.frame_scene} }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UsdViewKey {
    pub at: u32,
    pub view: UsdViewPose,
}
impl UsdHydra {
    /// Evaluate view keys at a local scene frame; all non-view settings stay on the symbol.
    pub fn spec_at(&self, frame: u32) -> UsdHydraSpec {
        let mut spec=self.spec.clone();
        let first=self.view_keys.first();
        let last=self.view_keys.last();
        let view=match (first,last) {
            (None,_) => None,
            (Some(first),_) if frame <= first.at => Some(first.view.clone()),
            (_,Some(last)) if frame >= last.at => Some(last.view.clone()),
            _ => self.view_keys.windows(2).find(|pair|pair[0].at<=frame && frame<=pair[1].at)
                .map(|pair| {
                    let width=pair[1].at.saturating_sub(pair[0].at).max(1);
                    let t=f64::from(frame.saturating_sub(pair[0].at))/f64::from(width);
                    UsdViewPose::between(&pair[0].view,&pair[1].view,t)
                }),
        };
        if let Some(view)=view {view.apply(&mut spec);}
        spec
    }
    pub fn put_view_key(&mut self, frame: u32, pose: UsdViewPose) {
        match self.view_keys.binary_search_by_key(&frame,|k|k.at) {
            Ok(i)=>self.view_keys[i].view=pose,
            Err(i)=>self.view_keys.insert(i,UsdViewKey{at:frame,view:pose}),
        }
    }
}


#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct UsdHydraSpec {
    pub scene: String,
    pub camera: String,
    pub renderer: String,
    pub frame: f64,
    pub width: u32,
    pub height: u32,
    pub yaw: f64,
    pub pitch: f64,
    pub roll: f64,
    pub zoom: f64,
    pub distance: f64,
    pub target: [f64; 3],
    pub fov: f64,
    pub frame_scene: bool,
    pub samples: u32,
    pub iterations: u32,
    pub timeout: u32,
    pub complexity: f64,
    pub draw_mode: String,
    pub cull_style: String,
    pub lighting: bool,
    pub scene_materials: bool,
    pub scene_lights: bool,
    pub show_guides: bool,
    pub show_proxy: bool,
    pub show_render: bool,
    pub excluded_paths: Vec<String>,
    pub renderer_settings: serde_json::Map<String, Value>,
}
impl Default for UsdHydraSpec {
    fn default() -> Self {
        Self {
            scene: String::new(),
            camera: String::new(),
            renderer: "HdStormRendererPlugin".into(),
            frame: 1.0,
            width: 1024,
            height: 768,
            yaw: 45.0,
            pitch: 25.0,
            roll: 0.0,
            zoom: 1.0,
            distance: 10.0,
            target: [0.0; 3],
            fov: 45.0,
            frame_scene: true,
            samples: 64,
            iterations: 256,
            timeout: 60,
            complexity: 1.0,
            draw_mode: "smooth".into(),
            cull_style: "none".into(),
            lighting: true,
            scene_materials: true,
            scene_lights: true,
            show_guides: false,
            show_proxy: true,
            show_render: true,
            excluded_paths: Vec::new(),
            renderer_settings: serde_json::Map::new(),
        }
    }
}
impl UsdHydraSpec {
    pub fn validate(&self) -> std::result::Result<(), String> {
        if self.scene.trim().is_empty()
            || self.scene.len() > 32768
            || self.camera.len() > 4096
            || self.renderer.is_empty()
            || self.renderer.len() > 256
        {
            return Err("invalid USD path, camera or renderer id".into());
        }
        if self.width == 0
            || self.height == 0
            || self.width > 16384
            || self.height > 16384
            || u64::from(self.width) * u64::from(self.height) > 16_777_216
        {
            return Err("resolution must contain 1..16 million pixels; each side at most 16384".into());
        }
        if ![
            self.frame,
            self.yaw,
            self.pitch,
            self.roll,
            self.zoom,
            self.distance,
            self.fov,
            self.complexity,
            self.target[0],
            self.target[1],
            self.target[2],
        ]
        .iter()
        .all(|v| v.is_finite() && v.abs() <= 1e12)
            || !(-90.0..=90.0).contains(&self.pitch)
            || !(-180.0..=180.0).contains(&self.roll)
            || !(0.01..=100.0).contains(&self.zoom)
            || !(1.0..180.0).contains(&self.fov)
            || !(1.0..=2.0).contains(&self.complexity)
            || self.distance <= 0.0
        {
            return Err("invalid frame or camera values".into());
        }
        if self.samples == 0 || self.samples > 1_048_576 || self.iterations == 0 || self.iterations > 4096 || self.timeout == 0 || self.timeout > 3600
        {
            return Err("invalid render samples, iterations or timeout".into());
        }
        if !["points", "wireframe", "wireOnSurface", "flat", "smooth", "geometry", "geometryFlat", "geometrySmooth"]
            .contains(&self.draw_mode.as_str())
            || !["none", "back", "front", "backUnlessDoubleSided"].contains(&self.cull_style.as_str())
        {
            return Err("invalid Hydra draw mode or cull style".into());
        }
        if self.excluded_paths.len() > 4096
            || self.excluded_paths.iter().any(|p| {
                p.len() > 4096
                    || !p.starts_with('/')
                    || p.len() < 2
                    || p.split('/').skip(1).any(str::is_empty)
                    || p.chars().any(|c| c.is_whitespace() || matches!(c, '.' | '{' | '}' | '[' | ']'))
            })
        {
            return Err("excludedPaths must contain at most4096 absolute USD prim paths".into());
        }
        if self.renderer_settings.len() > 128
            || self.renderer_settings.iter().any(|(k, v)| {
                k.is_empty()
                    || k.len() > 256
                    || match v {
                        Value::Bool(_) => false,
                        Value::Number(n) => !n.as_f64().is_some_and(|v| v.is_finite()),
                        Value::String(s) => s.len() > 4096,
                        _ => true,
                    }
            })
        {
            return Err("rendererSettings must contain scalar bool, number or string values".into());
        }
        Ok(())
    }
    pub fn signature(&self) -> std::result::Result<String, String> {
        serde_json::to_string(self).map_err(|e| e.to_string())
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hydra_settings_roundtrip_and_validate() {
        let mut spec = UsdHydraSpec::default();
        spec.scene = "character.usdz".into();
        assert!(spec.validate().is_ok());
        let encoded = serde_json::to_string(&spec).unwrap_or_default();
        assert_eq!(serde_json::from_str::<UsdHydraSpec>(&encoded).ok(), Some(spec));
    }
    #[test]
    fn camera_keys_interpolate_without_touching_render_settings() {
        let mut h=UsdHydra{spec:UsdHydraSpec::default(),cached_signature:None,embedded_image:None,cache_generation:0,view_keys:Vec::new()};
        h.spec.scene="test.usd".into();
        let mut a=UsdViewPose::from_spec(&h.spec);
        a.yaw=0.0;
        a.frame=1.0;
        let mut b=a.clone(); b.yaw=90.0; b.frame=21.0;
        h.put_view_key(0,a);
        h.put_view_key(10,b);
        let middle=h.spec_at(5);
        assert_eq!(middle.yaw,45.0);
        assert_eq!(middle.frame,11.0,"USD Frame must interpolate with ordinary camera keys");
        assert_eq!(middle.samples,h.spec.samples);
        let json=serde_json::to_string(&h).unwrap_or_default();
        assert_eq!(serde_json::from_str::<UsdHydra>(&json).ok().map(|loaded|loaded.spec_at(5).yaw),Some(45.0));
    }
}
