//! Non-linear composition of scene display lists. External scene files are read on demand and
//! cached outside the document. Existing sequential `evaluate` and export stay unchanged.

use crate::format;
use anicraft_doc::{DisplayList, Document, Group, SceneSource, SequenceClip, evaluate_scene_camera};
use anicraft_doc::references::{References, SceneLayerVisibility, SceneLayerMotionBlur, SceneFxOverride, SceneBlurOverride, apply_scene_overrides};
use anicraft_render::{Pixmap, View};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Source-document cache; one per open Sequence Editor. Clearing refreshes all external shots.
#[derive(Default)]
pub struct SequenceResolver {
    files: BTreeMap<PathBuf, std::result::Result<Arc<Document>, String>>,
    /// Cache prepared source-document views by resolved file, namespace and scene.
    /// Signature includes all host overrides, so edits invalidate the view
    /// without requiring a file reload or reloading every frame of an export.
    views: BTreeMap<(PathBuf, String, String), (SceneOverrideSignature, Arc<Document>)>,
}

#[derive(Clone, PartialEq, Eq)]
struct SceneOverrideSignature {
    visibility: Vec<SceneLayerVisibility>,
    motion: Vec<SceneLayerMotionBlur>,
    fx: Vec<SceneFxOverride>,
    blur: Vec<SceneBlurOverride>,
}

impl SceneOverrideSignature {
    fn for_scene(refs: &References, namespace: &str, scene: &str) -> Self {
        Self {
            visibility: refs.scene_visibility.iter().filter(|item| item.namespace == namespace && item.scene == scene).cloned().collect(),
            motion: refs.scene_motion_blur.iter().filter(|item| item.namespace == namespace && item.scene == scene).cloned().collect(),
            fx: refs.scene_fx.iter().filter(|item| item.namespace == namespace && item.scene == scene).cloned().collect(),
            blur: refs.scene_blur.iter().filter(|item| item.namespace == namespace && item.scene == scene).cloned().collect(),
        }
    }
}

impl SequenceResolver {
    pub fn clear(&mut self) { self.files.clear(); self.views.clear(); }

    /// Only loads the actual document format, not nested sequences; no recursive file loading.
    pub fn source<'a>(&'a mut self, document_path: Option<&Path>, reference_path: &str) -> std::result::Result<&'a Document, String> {
        let path = Path::new(reference_path);
        let resolved = if path.is_absolute() {
            path.to_path_buf()
        } else {
            document_path.and_then(Path::parent).ok_or_else(|| "save the host document before resolving relative references".to_string())?.join(path)
        };
        // A reference to the host document isn't needed: local scenes should use local sources.
        if document_path.is_some_and(|p| p == resolved) { return Err("a document cannot reference itself as an external scene".into()); }
        let entry = self.files.entry(resolved.clone()).or_insert_with(|| {
            let source = format::load(&resolved).map_err(|e| e.to_string())?;
            Ok(Arc::new(source))
        });
        entry.as_ref().map(|doc| doc.as_ref()).map_err(Clone::clone)
    }

    /// A namespace-specific, visibility-adjusted view of a referenced scene. The original
    /// cache remains immutable and shared; applying an override cannot leak into another
    /// namespace that points to the same file or into the source file on disk.
    pub fn referenced_scene<'a>(
        &'a mut self,
        document_path: Option<&Path>, reference_path: &str,
        namespace: &str, scene: &str, refs: &References,
    ) -> std::result::Result<(&'a Document, usize), String> {
        let path = crate::reference_symbols::resolve_path(document_path, reference_path)?;
        let key = (path, namespace.to_owned(), scene.to_owned());
        let signature = SceneOverrideSignature::for_scene(refs, namespace, scene);
        let stale = self.views.get(&key).is_none_or(|(old, _)| old != &signature);
        if stale {
            let mut prepared = self.source(document_path, reference_path)?.clone();
            let index = prepared.scenes.iter().position(|s| s.name == scene)
                .ok_or_else(|| format!("scene '{namespace}::{scene}' was not found in {reference_path}"))?;
            let timeline = &mut Arc::make_mut(&mut prepared.scenes[index]).timeline;
            apply_scene_overrides(timeline, refs, namespace, scene);
            self.views.insert(key.clone(), (signature, Arc::new(prepared)));
        }
        let prepared = self.views.get(&key).ok_or_else(|| "reference scene cache unavailable".to_string())?;
        let index = prepared.1.scenes.iter().position(|s| s.name == scene)
            .ok_or_else(|| format!("scene '{namespace}::{scene}' was not found in {reference_path}"))?;
        Ok((prepared.1.as_ref(), index))
    }
}

/// The single source frame to draw, or an explanation of a disabled/missing clip.
fn eval_clip(doc: &Document, document_path: Option<&Path>, clip: &SequenceClip, frame: u32, resolver: &mut SequenceResolver) -> std::result::Result<Option<DisplayList>, String> {
    match &clip.source {
        SceneSource::Local { scene } => {
            if doc.scenes.get(*scene).is_none() { return Err(format!("local scene {scene} is missing")); }
            let Some(t) = clip.source_time(frame, doc.stage.fps, doc.stage.fps) else { return Ok(None); };
            Ok(Some(evaluate_scene_camera(doc, *scene, t.floor() as u32)))
        }
        SceneSource::Referenced { namespace, scene } => {
            let source_ref = doc.references.scene_source(namespace).ok_or_else(|| format!("scene namespace '{namespace}' is missing"))?;
            if !source_ref.enabled { return Ok(None); }
            let (foreign, index) = resolver.referenced_scene(document_path, &source_ref.path,
                namespace, scene, &doc.references)?;
            let Some(t) = clip.source_time(frame, doc.stage.fps, foreign.stage.fps) else { return Ok(None); };
            Ok(Some(evaluate_scene_camera(foreign, index, t.floor() as u32)))
        }
    }
}

/// Append an opacity group around an evaluated scene without changing its existing masks/groups.
fn append_scene(out: &mut DisplayList, dl: DisplayList, opacity: f32) {
    if opacity <= 0.0 { return; }
    if opacity >= 1.0 { out.append(dl); return; }
    let top = out.groups.len() as u32;
    out.groups.push(Group { parent: None, alpha: opacity, blend: Default::default(), filters: Arc::from([]), clip: None });
    let start_items = out.items.len();
    out.append(dl);
    for group in out.groups.iter_mut().skip(top as usize + 1) {
        if group.parent.is_none() { group.parent = Some(top); }
    }
    for item in out.items.iter_mut().skip(start_items) {
        if item.group.is_none() { item.group = Some(top); }
    }
}

/// Compose scene clips under this document's stage; return warnings for sources that couldn't
/// be loaded. A broken reference never makes the host document unloadable.
pub fn evaluate_sequence(doc: &Document, document_path: Option<&Path>, frame: u32, resolver: &mut SequenceResolver) -> (DisplayList, Vec<String>) {
    let mut display = DisplayList::default();
    let mut warnings = Vec::new();
    for clip in doc.sequence.active_clips(frame) {
        match eval_clip(doc, document_path, clip, frame, resolver) {
            Ok(Some(dl)) => append_scene(&mut display, dl, clip.opacity),
            Ok(None) => {},
            Err(reason) => warnings.push(format!("{}: {reason}", clip.name)),
        }
    }
    (display, warnings)
}

/// Render a source shot through its own LayerFx pipeline before combining it with
/// the other sequence clips. Flattening all sources into one DisplayList and then
/// calling `render` silently dropped both native and ComposeCraft FX.
fn render_clip(doc: &Document, document_path: Option<&Path>, clip: &SequenceClip, frame: u32, resolver: &mut SequenceResolver, target: &View) -> std::result::Result<Option<Pixmap>, String> {
    let (source, scene, local) = match &clip.source {
        SceneSource::Local { scene } => {
            if doc.scenes.get(*scene).is_none() { return Err(format!("local scene {scene} is missing")); }
            let Some(time) = clip.source_time(frame, doc.stage.fps, doc.stage.fps) else { return Ok(None); };
            (doc, *scene, time.floor() as u32)
        }
        SceneSource::Referenced { namespace, scene } => {
            let source_ref = doc.references.scene_source(namespace).ok_or_else(|| format!("scene namespace '{namespace}' is missing"))?;
            if !source_ref.enabled { return Ok(None); }
            let (foreign, index) = resolver.referenced_scene(document_path, &source_ref.path, namespace, scene, &doc.references)?;
            let Some(time) = clip.source_time(frame, doc.stage.fps, foreign.stage.fps) else { return Ok(None); };
            (foreign, index, time.floor() as u32)
        }
    };
    let absolute = source.scene_start(scene).saturating_add(local);
    let temporal = source.timeline(scene).layers.iter().any(|layer| layer.visible && layer.motion_blur.enabled && layer.motion_blur.valid() && layer.motion_blur.shutter > 0.0);
    if temporal {
        anicraft_render::motion_blur::render_view_motion_blur_with_filters(source, absolute, target, true, true).map(Some).map_err(|error| error.to_string())
    } else {
        let display = evaluate_scene_camera(source, scene, local);
        anicraft_render::render_stage_with_layer_fx(source, absolute, &display, target).map(|(pixels, _)| Some(pixels)).map_err(|error| error.to_string())
    }
}

/// CPU sequence preview: source FX and per-source motion blur are evaluated before
/// the clip opacity blend. Each shot is isolated, so the host FX override cannot
/// leak into another namespace or another clip using the same file.
pub fn render_sequence(doc: &Document, document_path: Option<&Path>, frame: u32, scale: f32, resolver: &mut SequenceResolver) -> std::result::Result<(Pixmap, Vec<String>), crate::EngineError> {
    let mut view = View::stage(doc, scale);
    let mut pixels = Pixmap::new(view.width, view.height)?;
    if let Some(background) = view.background { pixels.fill(background); }
    view.background = None;
    let mut warnings = Vec::new();
    for clip in doc.sequence.active_clips(frame) {
        match render_clip(doc, document_path, clip, frame, resolver, &view) {
            Ok(Some(shot)) => {
                let opacity = clip.opacity.clamp(0.0, 1.0);
                for (dst, source) in pixels.data.iter_mut().zip(shot.data) {
                    let alpha = (source[3] * opacity).clamp(0.0, 1.0);
                    let remain = 1.0 - alpha;
                    for channel in 0..3 { dst[channel] = (source[channel] * opacity + dst[channel] * remain).clamp(0.0, 1.0); }
                    dst[3] = (alpha + dst[3] * remain).clamp(0.0, 1.0);
                }
            }
            Ok(None) => {}
            Err(error) => warnings.push(format!("{}: {error}", clip.name)),
        }
    }
    Ok((pixels, warnings))
}

#[cfg(test)]
mod tests {
    use super::*;
    use anicraft_doc::{SceneSource, SequenceClip};

    #[test]
    fn referenced_scene_visibility_applies_to_sequence_and_cache_invalidates() {
        use anicraft_doc::references::{FileReference, SceneLayerVisibility};
        let folder = std::env::temp_dir().join(format!("anicraft-sequence-vis-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let source_file = folder.join("external.anicraft");
        let host_file = folder.join("host.anicraft");
        let source = anicraft_doc::sample::demo();
        crate::format::save(&source, &source_file).unwrap();
        let scene = source.scenes[0].name.clone();
        let layer = source.timeline(0).layers[0].id;
        let mut host = Document::default();
        host.stage.fps = source.stage.fps;
        for namespace in ["shots", "other"] {
            host.references.scenes.push(FileReference {
                namespace: namespace.into(), path: "external.anicraft".into(), enabled: true,
                symbols: Vec::new(), scenes: vec![scene.clone()], folders: Vec::new(),
                symbol_entries: Vec::new(), refresh_revision: 0,
            });
        }
        host.sequence.clips.push(SequenceClip {
            id: 8901, name: "shot".into(),
            source: SceneSource::Referenced { namespace: "shots".into(), scene: scene.clone() },
            track: 0, start: 0, length: 5, source_in: 0.0, source_out: 5.0,
            speed: 1.0, retime: Vec::new(), opacity: 1.0,
        });
        let mut resolver = SequenceResolver::default();
        let (full, warnings) = evaluate_sequence(&host, Some(&host_file), 0, &mut resolver);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(!full.items.is_empty());
        host.references.scene_visibility.push(SceneLayerVisibility {
            namespace: "shots".into(), scene: scene.clone(), layer, visible: false,
        });
        let (hidden, warnings) = evaluate_sequence(&host, Some(&host_file), 0, &mut resolver);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(hidden.items.len() < full.items.len());
        // Another namespace pointing to the same file must not inherit this override.
        host.sequence.clips[0].source = SceneSource::Referenced { namespace: "other".into(), scene: scene.clone() };
        let (other, warnings) = evaluate_sequence(&host, Some(&host_file), 0, &mut resolver);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(other.items.len(), full.items.len());
        host.sequence.clips[0].source = SceneSource::Referenced { namespace: "shots".into(), scene };
        host.references.scene_visibility[0].visible = true;
        let (restored, warnings) = evaluate_sequence(&host, Some(&host_file), 0, &mut resolver);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(restored.items.len(), full.items.len());
        assert!(crate::format::load_unresolved(&source_file).unwrap().timeline(0).layers[0].visible);
        std::fs::remove_file(&source_file).unwrap();
        let _ = std::fs::remove_dir(&folder);
    }

    #[test]
    fn reference_motion_blur_override_invalidates_the_sequence_source_cache() {
        use anicraft_doc::references::SceneLayerMotionBlur;
        let folder = std::env::temp_dir().join(format!("anicraft-sequence-mb-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let source_file = folder.join("source.anicraft");
        let host_file = folder.join("host.anicraft");
        let mut source = anicraft_doc::sample::demo();
        let scene = source.scenes[0].name.clone();
        let layer = source.timeline(0).layers[0].id;
        if let Some(l) = source.timeline_mut(0).layer_mut(layer) { l.motion_blur.enabled = true; }
        crate::format::save(&source, &source_file).unwrap();
        let mut resolver = SequenceResolver::default();
        let (doc, index) = resolver.referenced_scene(Some(&host_file), "source.anicraft", "shots", &scene, &References::default()).unwrap();
        assert!(doc.timeline(index).layers[0].motion_blur.enabled);
        let override_off = SceneLayerMotionBlur { namespace: "shots".into(), scene: scene.clone(), layer, enabled: false };
        let (doc, index) = resolver.referenced_scene(Some(&host_file), "source.anicraft", "shots", &scene, &References { scene_motion_blur: vec![override_off], ..Default::default() }).unwrap();
        assert!(!doc.timeline(index).layers[0].motion_blur.enabled);
        let (doc, index) = resolver.referenced_scene(Some(&host_file), "source.anicraft", "other", &scene, &References::default()).unwrap();
        assert!(doc.timeline(index).layers[0].motion_blur.enabled);
        assert!(crate::format::load_unresolved(&source_file).unwrap().timeline(0).layers[0].motion_blur.enabled);
        let _ = std::fs::remove_file(&source_file);
        let _ = std::fs::remove_dir(&folder);
    }

    #[test]
    fn referenced_fx_visibility_and_blur_changes_invalidate_only_that_scene_cache() {
        use anicraft_doc::references::{SceneFxOverride, SceneBlurOverride};
        let folder = std::env::temp_dir().join(format!("anicraft-r175-sequence-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let source_file = folder.join("shot.anicraft");
        let host_file = folder.join("host.anicraft");
        let mut source = anicraft_doc::sample::demo();
        let scene = source.scenes[0].name.clone();
        let layer = source.timeline(0).layers[0].id;
        source.timeline_mut(0).layer_mut(layer).unwrap().fx_stack.push(anicraft_doc::LayerFx {
            instance_id: 13, package: "anicraft.builtin.tint".into(), enabled: true, parameters: Default::default(),
        });
        crate::format::save(&source, &source_file).unwrap();
        let mut resolver = SequenceResolver::default();
        let mut refs = References::default();
        let (full, index) = resolver.referenced_scene(Some(&host_file), "shot.anicraft", "shots", &scene, &refs).unwrap();
        assert!(full.timeline(index).layers[0].fx_stack[0].enabled);
        assert!(full.timeline(index).layers[0].visible);
        refs.scene_fx.push(SceneFxOverride { namespace: "shots".into(), scene: scene.clone(), layer: Some(layer), instance: Some(13), enabled: false });
        refs.scene_visibility.push(SceneLayerVisibility { namespace: "shots".into(), scene: scene.clone(), layer, visible: false });
        refs.scene_blur.push(SceneBlurOverride { namespace: "shots".into(), scene: scene.clone(), enabled: false });
        let (off, index) = resolver.referenced_scene(Some(&host_file), "shot.anicraft", "shots", &scene, &refs).unwrap();
        assert!(!off.timeline(index).layers[0].fx_stack[0].enabled);
        assert!(!off.timeline(index).layers[0].visible);
        let (other, index) = resolver.referenced_scene(Some(&host_file), "shot.anicraft", "other", &scene, &refs).unwrap();
        assert!(other.timeline(index).layers[0].fx_stack[0].enabled);
        assert!(other.timeline(index).layers[0].visible);
        refs.scene_fx.clear();
        refs.scene_visibility.clear();
        let (restored, index) = resolver.referenced_scene(Some(&host_file), "shot.anicraft", "shots", &scene, &refs).unwrap();
        assert!(restored.timeline(index).layers[0].fx_stack[0].enabled);
        assert!(restored.timeline(index).layers[0].visible);
        std::fs::remove_file(&source_file).unwrap();
        let _ = std::fs::remove_dir(&folder);
    }

    #[test]
    fn local_scene_sequence_is_pure_and_overlaps() {
        let mut doc = anicraft_doc::sample::demo();
        let make = |id, track, start, opacity| SequenceClip { id, name: format!("C{id}"), source: SceneSource::Local { scene: 0 }, track, start, length: 10, source_in: 0.0, source_out: 10.0, speed: 1.0, retime: Vec::new(), opacity };
        doc.sequence.clips.push(make(1234, 0, 0, 1.0));
        doc.sequence.clips.push(make(1235, 1, 2, 0.5));
        let mut resolver = SequenceResolver::default();
        let (one, warnings) = evaluate_sequence(&doc, None, 5, &mut resolver);
        assert!(warnings.is_empty());
        assert_eq!(one.groups.iter().filter(|g| g.alpha < 1.0).count(), 1);
        assert!(one.items.len() >= anicraft_doc::evaluate_scene_camera(&doc, 0, 5).items.len());
        assert_eq!(one.items.len(), evaluate_sequence(&doc, None, 5, &mut resolver).0.items.len());
    }
}
