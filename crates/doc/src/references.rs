//! External document references and non-linear sequence data.
//!
//! Persistence only: file I/O and cache ownership belong to the engine, never to the pure
//! document model. Source namespaces for symbol libraries and scenes are independent.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const MAX_REFERENCES: usize = 256;
pub const MAX_SEQUENCE_TRACKS: u32 = 128;
pub const MAX_SEQUENCE_CLIPS: usize = 16_384;
pub const MAX_SEQUENCE_FRAMES: u32 = 10_000_000;
pub const MAX_RETIME_KEYS: usize = 1024;

/// A named external `.anicraft` file. Paths are stored as the artist supplied them;
/// the engine resolves relative paths against the directory containing this document.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileReference {
    pub namespace: String,
    pub path: String,
    /// Disabling a reference hides its content without losing names, links or scene clips.
    #[serde(default = "enabled_by_default", skip_serializing_if = "is_enabled")]
    pub enabled: bool,
    /// Last successfully scanned symbol names. Kept if the source goes offline.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub symbols: Vec<String>,
    /// Last successfully scanned scene names (only populated for scene references).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scenes: Vec<String>,
    /// Source folder tree, retained when a reference is temporarily unavailable.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<String>,
    /// Symbol name and its source folder path. This is metadata, not imported artwork.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub symbol_entries: Vec<ReferenceSymbolEntry>,
    /// A successful explicit reload changes persisted state, even if names stay the same.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub refresh_revision: u64,
}

fn is_zero(value: &u64) -> bool { *value == 0 }
fn enabled_by_default() -> bool { true }
fn is_enabled(value: &bool) -> bool { *value }

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReferenceSymbolEntry {
    pub name: String,
    /// Slash-separated path within the referenced Library; empty for top-level items.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub folder: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct References {
    /// Per-instance stable handles for linked library symbols. These are local IDs,
    /// but artwork is loaded transiently and never serialized into the host Library.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub linked_symbols: Vec<LinkedSymbol>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub symbol_libraries: Vec<FileReference>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scenes: Vec<FileReference>,
    /// Overrides for visibility when inspecting an external scene. Never written into its source.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scene_visibility: Vec<SceneLayerVisibility>,
    /// Host-only motion blur switches for externally referenced layers; source is unchanged.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scene_motion_blur: Vec<SceneLayerMotionBlur>,
    /// Host-only FX gates and per-instance switches. Omitted layer = whole scene;
    /// omitted instance = whole layer. Source stacks and parameters stay untouched.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scene_fx: Vec<SceneFxOverride>,
    /// Master Motion Blur bypass for a referenced scene; layer settings remain intact.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scene_blur: Vec<SceneBlurOverride>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SceneLayerVisibility {
    pub namespace: String,
    pub scene: String,
    pub layer: crate::LayerId,
    pub visible: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SceneLayerMotionBlur {
    pub namespace: String,
    pub scene: String,
    pub layer: crate::LayerId,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SceneFxOverride {
    pub namespace: String,
    pub scene: String,
    /// None targets the entire referenced scene.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<crate::LayerId>,
    /// None targets the complete layer FX stack (or all stacks for scene scope).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance: Option<u64>,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SceneBlurOverride {
    pub namespace: String,
    pub scene: String,
    pub enabled: bool,
}

/// The scene/layer switches are *gates*: unmuting does not enable FX intentionally
/// disabled in the source. An individual instance switch may override source state,
/// but it remains subject to the enclosing layer/scene gates.
pub fn apply_scene_fx(timeline: &mut crate::Timeline, overrides: &[SceneFxOverride], namespace: &str, scene: &str) {
    let scoped: Vec<&SceneFxOverride> = overrides.iter().filter(|entry| entry.namespace == namespace && entry.scene == scene).collect();
    let scene_gate = scoped.iter().find(|entry| entry.layer.is_none()).is_none_or(|entry| entry.enabled);
    for layer in &mut timeline.layers {
        let gate = scene_gate && scoped.iter().find(|entry| entry.layer == Some(layer.id) && entry.instance.is_none()).is_none_or(|entry| entry.enabled);
        let layer = std::sync::Arc::make_mut(layer);
        for fx in &mut layer.fx_stack {
            let source = fx.enabled;
            let enabled = scoped.iter().find(|entry| entry.layer == Some(layer.id) && entry.instance == Some(fx.instance_id)).map_or(source, |entry| entry.enabled);
            fx.enabled = enabled && gate;
        }
    }
}

pub fn apply_scene_blur(timeline: &mut crate::Timeline, overrides: &[SceneBlurOverride], namespace: &str, scene: &str) {
    if overrides.iter().any(|entry| entry.namespace == namespace && entry.scene == scene && !entry.enabled) {
        for layer in &mut timeline.layers { std::sync::Arc::make_mut(layer).motion_blur.enabled = false; }
    }
}

/// Apply all host-only instructions in a predictable order. Layer/instance switches
/// precede the master gates; no copy is written back to the referenced file.
pub fn apply_scene_overrides(timeline: &mut crate::Timeline, refs: &References, namespace: &str, scene: &str) {
    apply_scene_visibility(timeline, &refs.scene_visibility, namespace, scene);
    apply_scene_motion_blur(timeline, &refs.scene_motion_blur, namespace, scene);
    apply_scene_fx(timeline, &refs.scene_fx, namespace, scene);
    apply_scene_blur(timeline, &refs.scene_blur, namespace, scene);
}

/// Apply host-level switches to a transient copy, never the referenced source file.
pub fn apply_scene_motion_blur(timeline: &mut crate::Timeline, overrides: &[SceneLayerMotionBlur], namespace: &str, scene: &str) {
    for layer in &mut timeline.layers {
        if let Some(item) = overrides.iter().find(|item| item.namespace == namespace && item.scene == scene && item.layer == layer.id) {
            std::sync::Arc::make_mut(layer).motion_blur.enabled = item.enabled;
        }
    }
}

/// Apply the host document's scene-layer visibility choices to an *in-memory copy*
/// of a referenced scene. The external .anicraft file is never modified.
/// Use this at each boundary that evaluates the referenced scene: inspector,
/// linked MovieClip and sequence/export, rather than only in the inspector UI.
pub fn apply_scene_visibility(
    timeline: &mut crate::Timeline,
    overrides: &[SceneLayerVisibility],
    namespace: &str,
    scene: &str,
) {
    for layer in &mut timeline.layers {
        if let Some(item) = overrides.iter().find(|item| {
            item.namespace == namespace && item.scene == scene && item.layer == layer.id
        }) {
            std::sync::Arc::make_mut(layer).visible = item.visible;
        }
    }
}


/// Persistent link target, keyed by the local instance's virtual SymbolId.
/// A missing namespace, file or symbol is intentional: the instance remains editable.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkedSymbol {
    pub id: crate::SymbolId,
    pub namespace: String,
    pub symbol: String,
    /// Source folder path; lets identically named symbols in different folders coexist.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub folder: String,
    /// Scene references provide their symbols too. This disambiguates equal namespaces
    /// declared separately for symbol libraries and scene sources.
    #[serde(default, skip_serializing_if = "is_symbol_source")]
    pub source_kind: ReferenceKind,
    /// An external scene wrapped as a MovieClip, rather than a Library symbol.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReferenceKind { #[default] Symbols, Scenes }

fn is_symbol_source(value: &ReferenceKind) -> bool { *value == ReferenceKind::Symbols }

impl References {
    pub fn linked_symbol(&self, id: crate::SymbolId) -> Option<&LinkedSymbol> {
        self.linked_symbols.iter().find(|x| x.id == id)
    }

    pub fn check(&self) -> Result<(), String> {
        for (kind, refs) in [("symbol library", &self.symbol_libraries), ("scene", &self.scenes)] {
            if refs.len() > MAX_REFERENCES { return Err(format!("too many {kind} references")); }
            let mut seen = BTreeSet::new();
            for item in refs {
                validate_namespace(&item.namespace)?;
                if item.path.trim().is_empty() || item.path.len() > 4096 || item.path.contains('\0') {
                    return Err(format!("invalid path for {kind} namespace '{}'", item.namespace));
                }
                if !seen.insert(item.namespace.as_str()) {
                    return Err(format!("duplicate {kind} namespace '{}'", item.namespace));
                }
            }
        }
        let mut visibility_keys = BTreeSet::new();
        for item in &self.scene_visibility {
            validate_namespace(&item.namespace)?;
            if item.scene.is_empty() || item.scene.len() > 256 || item.layer.0 == 0
                || !visibility_keys.insert((item.namespace.as_str(), item.scene.as_str(), item.layer)) {
                return Err("invalid or duplicated scene visibility override".into());
            }
        }
        let mut blur_keys = BTreeSet::new();
        for item in &self.scene_motion_blur {
            validate_namespace(&item.namespace)?;
            if item.scene.is_empty() || item.scene.len() > 256 || item.layer.0 == 0
                || !blur_keys.insert((item.namespace.as_str(), item.scene.as_str(), item.layer)) {
                return Err("invalid or duplicated scene motion blur override".into());
            }
        }
        let mut fx_keys = BTreeSet::new();
        for item in &self.scene_fx {
            validate_namespace(&item.namespace)?;
            if item.scene.is_empty() || item.scene.len() > 256 || item.layer.is_some_and(|id| id.0 == 0)
                || item.instance.is_some_and(|id| id == 0 || item.layer.is_none())
                || !fx_keys.insert((item.namespace.as_str(), item.scene.as_str(), item.layer, item.instance)) {
                return Err("invalid or duplicate referenced FX override".into());
            }
        }
        let mut scene_blur_keys = BTreeSet::new();
        for item in &self.scene_blur {
            validate_namespace(&item.namespace)?;
            if item.scene.is_empty() || item.scene.len() > 256 || !scene_blur_keys.insert((item.namespace.as_str(), item.scene.as_str())) {
                return Err("invalid or duplicate referenced scene blur override".into());
            }
        }
        let mut ids = BTreeSet::new();
        for binding in &self.linked_symbols {
            if !ids.insert(binding.id) || binding.id.0 == 0 {
                return Err("duplicate or invalid linked symbol id".into());
            }
            validate_namespace(&binding.namespace)?;
            if binding.scene.as_ref().is_some_and(|name| name.is_empty() || name.len() > 256)
                || (binding.scene.is_some() && binding.source_kind != ReferenceKind::Scenes) {
                return Err("invalid linked scene MovieClip".into());
            }
            if binding.symbol.is_empty() || binding.symbol.len() > 256 {
                return Err("invalid linked symbol name".into());
            }
        }
        Ok(())
    }

    pub fn symbol_library(&self, namespace: &str) -> Option<&FileReference> {
        self.symbol_libraries.iter().find(|r| r.namespace == namespace)
    }

    pub fn source_enabled(&self, kind: ReferenceKind, namespace: &str) -> bool {
        self.source(kind, namespace).is_some_and(|source| source.enabled)
    }

    pub fn scene_source(&self, namespace: &str) -> Option<&FileReference> {
        self.scenes.iter().find(|r| r.namespace == namespace)
    }

    pub fn source(&self, kind: ReferenceKind, namespace: &str) -> Option<&FileReference> {
        match kind {
            ReferenceKind::Symbols => self.symbol_library(namespace),
            ReferenceKind::Scenes => self.scene_source(namespace),
        }
    }
}

/// Namespaces use stable ASCII identifiers. Different resource kinds have distinct scopes.
pub fn validate_namespace(value: &str) -> Result<(), String> {
    if value.len() > 96 || value.is_empty() { return Err("namespace must be 1..96 characters".into()); }
    for part in value.split("::") {
        let mut chars = part.chars();
        if !chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            || !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(format!("invalid namespace '{value}': use identifiers separated by ::"));
        }
    }
    Ok(())
}

/// A source scene in this file, or a scene from an external scene reference.
/// For external documents scenes currently use names (not indices); renaming a scene in its
/// source document requires relinking the clip.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SceneSource {
    Local { scene: usize },
    Referenced { namespace: String, scene: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RetimeKey {
    /// Offset in destination frames measured from the beginning of this clip.
    pub at: u32,
    /// Source scene frame (may be fractional, interpolated in between keys).
    pub source_frame: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SequenceClip {
    pub id: u64,
    pub name: String,
    pub source: SceneSource,
    /// Destination track: 0 is bottom, higher tracks are composited above it.
    pub track: u32,
    pub start: u32,
    pub length: u32,
    /// Source trim-in, inclusive, in source frames.
    pub source_in: f64,
    /// Source trim-out, exclusive, in source frames (must be > source_in).
    pub source_out: f64,
    /// Base playback rate. 1.0 follows elapsed seconds at source FPS; negative values reverse.
    pub speed: f64,
    /// Optional piecewise-linear absolute time map; replaces the speed formula when nonempty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub retime: Vec<RetimeKey>,
    /// Global clip opacity, for compositing overlapping scenes.
    #[serde(default = "opaque")]
    pub opacity: f32,
}

fn opaque() -> f32 { 1.0 }

impl SequenceClip {
    pub fn check(&self) -> Result<(), String> {
        if self.id == 0 || self.name.len() > 256 || self.length == 0 || self.track >= MAX_SEQUENCE_TRACKS
            || self.start.checked_add(self.length).is_none_or(|end| end > MAX_SEQUENCE_FRAMES) {
            return Err("invalid clip id, name, track, start or length".into());
        }
        if !(self.source_in.is_finite() && self.source_out.is_finite() && self.source_in >= 0.0 && self.source_in < self.source_out && self.source_out <= f64::from(MAX_SEQUENCE_FRAMES)) {
            return Err("source trim must be a finite, ascending frame range".into());
        }
        if !self.speed.is_finite() || self.speed.abs() > 1000.0 || !self.opacity.is_finite() || !(0.0..=1.0).contains(&self.opacity) {
            return Err("invalid clip speed or opacity".into());
        }
        if let SceneSource::Referenced { namespace, scene } = &self.source {
            validate_namespace(namespace)?;
            if scene.is_empty() || scene.len() > 256 { return Err("invalid source scene name".into()); }
        }
        if self.retime.len() > MAX_RETIME_KEYS { return Err("too many retime keys".into()); }
        let mut previous = None;
        for key in &self.retime {
            if key.at >= self.length || !key.source_frame.is_finite() || key.source_frame < self.source_in || key.source_frame >= self.source_out
                || previous.is_some_and(|at| key.at <= at) {
                return Err("retime keys must be ordered, inside the clip and source trim".into());
            }
            previous = Some(key.at);
        }
        Ok(())
    }

    pub fn end(&self) -> u32 { self.start.saturating_add(self.length) }

    /// Source time at a destination frame. Returns `None` after trimming or outside the clip.
    /// Fractional source time is preserved for future subframe interpolation; scene evaluation
    /// currently uses the integer frame (floor).
    pub fn source_time(&self, output_frame: u32, destination_fps: f32, source_fps: f32) -> Option<f64> {
        if output_frame < self.start || output_frame >= self.end() || destination_fps <= 0.0 || source_fps <= 0.0
            || !destination_fps.is_finite() || !source_fps.is_finite() { return None; }
        let local = output_frame - self.start;
        let time = if self.retime.is_empty() {
            let elapsed = f64::from(local) * f64::from(source_fps) / f64::from(destination_fps) * self.speed;
            if self.speed < 0.0 { self.source_out - 1.0 + elapsed } else { self.source_in + elapsed }
        } else {
            match self.retime.binary_search_by_key(&local, |key| key.at) {
                Ok(index) => self.retime.get(index)?.source_frame,
                Err(0) => self.retime.first()?.source_frame,
                Err(index) if index >= self.retime.len() => self.retime.last()?.source_frame,
                Err(index) => {
                    let a = self.retime.get(index - 1)?;
                    let b = self.retime.get(index)?;
                    let t = f64::from(local - a.at) / f64::from(b.at - a.at);
                    a.source_frame + (b.source_frame - a.source_frame) * t
                }
            }
        };
        (time.is_finite() && time >= self.source_in && time < self.source_out).then_some(time)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Sequence {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clips: Vec<SequenceClip>,
}

impl Sequence {
    pub fn check(&self, _refs: &References, local_scene_count: usize) -> Result<(), String> {
        if self.name.len() > 256 || self.clips.len() > MAX_SEQUENCE_CLIPS { return Err("invalid sequence".into()); }
        let mut ids = BTreeSet::new();
        for clip in &self.clips {
            clip.check()?;
            if !ids.insert(clip.id) { return Err(format!("duplicate clip id {}", clip.id)); }
            match &clip.source {
                SceneSource::Local { scene } if *scene >= local_scene_count => return Err("sequence refers to a missing local scene".into()),
                _ => {}
            }
        }
        Ok(())
    }

    pub fn frame_count(&self) -> u32 { self.clips.iter().map(SequenceClip::end).max().unwrap_or(0) }

    /// Active clips, ordered for back-to-front compositing; overlapping clips all remain active.
    pub fn active_clips(&self, frame: u32) -> Vec<&SequenceClip> {
        let mut clips: Vec<_> = self.clips.iter().filter(|clip| clip.start <= frame && frame < clip.end()).collect();
        clips.sort_by_key(|clip| (clip.track, clip.id));
        clips
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip() -> SequenceClip {
        SequenceClip { id: 1, name: "Shot".into(), source: SceneSource::Local { scene: 0 }, track: 0, start: 10, length: 20,
            source_in: 4.0, source_out: 60.0, speed: 1.0, retime: Vec::new(), opacity: 1.0 }
    }

    #[test]
    fn motion_blur_override_only_applies_to_the_matching_scene_and_namespace() {
        let source = crate::sample::demo();
        let original = source.timeline(0).clone();
        let layer = original.layers[0].id;
        let key = SceneLayerMotionBlur { namespace: "shots".into(), scene: "Intro".into(), layer, enabled: !original.layers[0].motion_blur.enabled };
        let mut selected = original.clone();
        apply_scene_motion_blur(&mut selected, &[key.clone()], "shots", "Intro");
        assert_ne!(selected.layers[0].motion_blur.enabled, original.layers[0].motion_blur.enabled);
        let mut wrong_namespace = original.clone();
        apply_scene_motion_blur(&mut wrong_namespace, &[key.clone()], "other", "Intro");
        assert_eq!(wrong_namespace.layers[0].motion_blur.enabled, original.layers[0].motion_blur.enabled);
        let mut wrong_scene = original.clone();
        apply_scene_motion_blur(&mut wrong_scene, &[key], "shots", "Other");
        assert_eq!(wrong_scene.layers[0].motion_blur.enabled, original.layers[0].motion_blur.enabled);
    }

    #[test]
    fn namespaces_are_independent() {
        let r = FileReference { namespace: "characters".into(), path: "assets/characters.anicraft".into(), enabled: true, symbols: Vec::new(), scenes: Vec::new(), folders: Vec::new(), symbol_entries: Vec::new(), refresh_revision: 0 };
        let refs = References { symbol_libraries: vec![r.clone()], scenes: vec![r], scene_visibility: Vec::new(), scene_motion_blur: Vec::new(), scene_fx: Vec::new(), scene_blur: Vec::new(), linked_symbols: Vec::new() };
        assert!(refs.check().is_ok());
        assert!(validate_namespace("shots::intro").is_ok());
        assert!(validate_namespace("bad/name").is_err());
        assert!(References { symbol_libraries: refs.symbol_libraries.clone(), scenes: vec![refs.scenes[0].clone(), refs.scenes[0].clone()], scene_visibility: Vec::new(), scene_motion_blur: Vec::new(), scene_fx: Vec::new(), scene_blur: Vec::new(), linked_symbols: Vec::new() }.check().is_err());
    }

    #[test]
    fn overlaps_and_trims_keep_multiple_tracks() {
        let mut lower = clip();
        lower.source_out = 9.0;
        let mut upper = clip();
        upper.id = 2;
        upper.track = 1;
        upper.start = 12;
        assert_eq!(Sequence { name: String::new(), clips: vec![upper.clone(), lower.clone()] }.active_clips(15).iter().map(|c| c.id).collect::<Vec<_>>(), vec![1, 2]);
        assert_eq!(lower.source_time(10, 24.0, 24.0), Some(4.0));
        assert_eq!(lower.source_time(15, 24.0, 24.0), None);
        assert_eq!(lower.source_time(30, 24.0, 24.0), None);
    }

    #[test]
    fn retime_supports_reverse_and_freeze() {
        let mut c = clip();
        c.retime = vec![RetimeKey { at: 0, source_frame: 40.0 }, RetimeKey { at: 10, source_frame: 20.0 }, RetimeKey { at: 19, source_frame: 20.0 }];
        assert_eq!(c.source_time(15, 24.0, 24.0), Some(30.0));
        assert_eq!(c.source_time(27, 24.0, 24.0), Some(20.0));
        assert!(c.check().is_ok());
        c.retime[1].at = 0;
        assert!(c.check().is_err());
    }

    #[test]
    fn time_matches_seconds_across_fps() {
        let c = clip();
        assert_eq!(c.source_time(22, 24.0, 30.0), Some(19.0));
        let mut reversed = c.clone();
        reversed.speed = -2.0;
        assert_eq!(reversed.source_time(11, 24.0, 24.0), Some(57.0));
    }
}

#[cfg(test)]
mod reference_enabled_tests {
    use super::*;

    #[test]
    fn enabled_defaults_to_true_and_false_round_trips() {
        let legacy = r#"{"namespace":"characters","path":"characters.anicraft"}"#;
        let decoded: FileReference = serde_json::from_str(legacy).unwrap();
        assert!(decoded.enabled);
        let mut offline = decoded.clone();
        offline.enabled = false;
        let json = serde_json::to_string(&offline).unwrap();
        assert_eq!(serde_json::from_str::<FileReference>(&json).unwrap(), offline);
        assert!(json.contains("\"enabled\":false"));
    }
}

#[cfg(test)]
mod visibility_application_tests {
    use super::*;

    #[test]
    fn host_visibility_applies_only_to_the_requested_scene_and_namespace() {
        let source = crate::sample::demo();
        let original = source.timeline(0);
        let target = original.layers[0].id;
        assert!(original.layers[0].visible);
        let item = SceneLayerVisibility {
            namespace: "shots".into(), scene: "Scene 1".into(), layer: target, visible: false,
        };
        let mut other_namespace = original.clone();
        apply_scene_visibility(&mut other_namespace, &[item.clone()], "another", "Scene 1");
        assert!(other_namespace.layers[0].visible);
        let mut other_scene = original.clone();
        apply_scene_visibility(&mut other_scene, &[item.clone()], "shots", "Scene 2");
        assert!(other_scene.layers[0].visible);
        let mut selected = original.clone();
        apply_scene_visibility(&mut selected, &[item], "shots", "Scene 1");
        assert!(!selected.layers[0].visible);
        assert!(original.layers[0].visible, "source document may never be changed");
    }
}

#[cfg(test)]
mod host_scene_override_tests {
    use super::*;
    use crate::LayerFx;

    #[test]
    fn inherited_visibility_and_fx_are_restored_from_source_on_refresh() {
        let source = crate::sample::demo();
        let mut timeline = source.timeline(0).clone();
        let layer_id = timeline.layers[0].id;
        std::sync::Arc::make_mut(&mut timeline.layers[0]).fx_stack = vec![
            LayerFx { instance_id: 1, package: "anicraft.builtin.tint".into(), enabled: true, parameters: Default::default() },
            LayerFx { instance_id: 2, package: crate::COMPOSECRAFT_FX_PACKAGE.into(), enabled: true, parameters: Default::default() },
        ];
        let source_timeline = timeline.clone();
        let mut refs = References::default();
        refs.scene_visibility.push(SceneLayerVisibility { namespace: "shots".into(), scene: "Take".into(), layer: layer_id, visible: false });
        refs.scene_fx.push(SceneFxOverride { namespace: "shots".into(), scene: "Take".into(), layer: None, instance: None, enabled: false });
        refs.scene_motion_blur.push(SceneLayerMotionBlur { namespace: "shots".into(), scene: "Take".into(), layer: layer_id, enabled: true });
        refs.scene_blur.push(SceneBlurOverride { namespace: "shots".into(), scene: "Take".into(), enabled: false });
        assert!(refs.check().is_ok());
        apply_scene_overrides(&mut timeline, &refs, "shots", "Take");
        assert!(!timeline.layers[0].visible);
        assert!(timeline.layers[0].fx_stack.iter().all(|fx| !fx.enabled));
        assert!(!timeline.layers[0].motion_blur.enabled);
        assert!(source_timeline.layers[0].visible);
        assert!(source_timeline.layers[0].fx_stack.iter().all(|fx| fx.enabled));
        assert!(!timeline.layers[0].motion_blur.enabled);
        // The caller applies host instructions to a fresh source clone after a toggle.
        refs.scene_visibility[0].visible = true;
        refs.scene_fx[0].enabled = true;
        refs.scene_blur[0].enabled = true;
        let mut restored = source_timeline.clone();
        apply_scene_overrides(&mut restored, &refs, "shots", "Take");
        assert!(restored.layers[0].visible);
        assert!(restored.layers[0].fx_stack.iter().all(|fx| fx.enabled));
        assert!(restored.layers[0].motion_blur.enabled);
    }

    #[test]
    fn individual_fx_and_layer_gate_do_not_leak_between_namespaces() {
        let source = crate::sample::demo();
        let mut timeline = source.timeline(0).clone();
        let id = timeline.layers[0].id;
        std::sync::Arc::make_mut(&mut timeline.layers[0]).fx_stack = vec![
            LayerFx { instance_id: 17, package: "anicraft.builtin.tint".into(), enabled: true, parameters: Default::default() },
            LayerFx { instance_id: 23, package: crate::COMPOSECRAFT_FX_PACKAGE.into(), enabled: true, parameters: Default::default() },
        ];
        let original = timeline.clone();
        let mut refs = References::default();
        refs.scene_fx.push(SceneFxOverride { namespace: "shots".into(), scene: "Take".into(), layer: Some(id), instance: Some(23), enabled: false });
        apply_scene_overrides(&mut timeline, &refs, "shots", "Take");
        assert!(timeline.layers[0].fx_stack[0].enabled);
        assert!(!timeline.layers[0].fx_stack[1].enabled);
        let mut untouched = original.clone();
        apply_scene_overrides(&mut untouched, &refs, "another", "Take");
        assert!(untouched.layers[0].fx_stack.iter().all(|fx| fx.enabled));
        refs.scene_fx.push(SceneFxOverride { namespace: "shots".into(), scene: "Take".into(), layer: Some(id), instance: None, enabled: false });
        let mut layer_muted = original.clone();
        apply_scene_overrides(&mut layer_muted, &refs, "shots", "Take");
        assert!(layer_muted.layers[0].fx_stack.iter().all(|fx| !fx.enabled));
    }

    #[test]
    fn fx_and_layer_visibility_in_host_document_round_trip_without_source_edit() {
        let mut refs = References::default();
        refs.scene_visibility.push(SceneLayerVisibility { namespace: "shots".into(), scene: "Take".into(), layer: crate::LayerId(3), visible: false });
        refs.scene_fx.push(SceneFxOverride { namespace: "shots".into(), scene: "Take".into(), layer: Some(crate::LayerId(3)), instance: Some(5), enabled: false });
        refs.scene_blur.push(SceneBlurOverride { namespace: "shots".into(), scene: "Take".into(), enabled: false });
        assert!(refs.check().is_ok());
        let payload = serde_json::to_string(&refs).unwrap();
        assert_eq!(serde_json::from_str::<References>(&payload).unwrap(), refs);
        let legacy: References = serde_json::from_str(r#"{"scene_visibility": []}"#).unwrap();
        assert!(legacy.scene_fx.is_empty());
        assert!(legacy.scene_blur.is_empty());
    }
}
