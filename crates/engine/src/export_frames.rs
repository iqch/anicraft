//! Explicit export source: the authored movie (legacy default), or the non-linear sequence.
//! A missing external shot is an export error, never a silently empty frame.

use crate::{EngineError, Result};
use crate::sequence_eval::{SequenceResolver, evaluate_sequence};
use anicraft_doc::{DisplayList, Document, SceneSource};
use serde_json::Value;
use rayon::prelude::*;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source { Movie, Sequence }

pub(crate) fn source(p: &Value) -> Result<Source> {
    match p.get("source") {
        None | Some(Value::Null) => Ok(Source::Movie),
        Some(Value::String(v)) if v == "movie" => Ok(Source::Movie),
        Some(Value::String(v)) if v == "sequence" => Ok(Source::Sequence),
        _ => Err(EngineError::Param("'source' must be 'movie' (default) or 'sequence'".into())),
    }
}

pub(crate) fn last(doc: &Document, src: Source) -> Result<u32> {
    match src {
        Source::Movie => Ok(doc.frame_count().saturating_sub(1)),
        Source::Sequence if doc.sequence.clips.is_empty() => Err(EngineError::State("the Sequence Editor has no clips to export".into())),
        Source::Sequence => Ok(doc.sequence.frame_count().saturating_sub(1)),
    }
}

/// Validate all clip origins before writing output, so a broken reference does not leave
/// a partly exported PNG sequence or a half-encoded video on disk.
pub(crate) fn preflight(doc: &Document, doc_path: Option<&Path>, src: Source) -> Result<()> {
    if src == Source::Movie { return Ok(()); }
    last(doc, src)?;
    let mut resolver = SequenceResolver::default();
    for clip in &doc.sequence.clips {
        match &clip.source {
            SceneSource::Local { scene } => {
                if doc.scenes.get(*scene).is_none() {
                    return Err(EngineError::State(format!("sequence clip '{}': local scene {} not found", clip.name, scene)));
                }
            }
            SceneSource::Referenced { namespace, scene } => {
                let source = doc.references.scene_source(namespace).ok_or_else(|| EngineError::State(format!("sequence clip '{}': scene namespace '{}' is missing", clip.name, namespace)))?;
                if !source.enabled { continue; } // An intentionally disabled reference has no artwork to validate.
                let foreign = resolver.source(doc_path, &source.path).map_err(|e| EngineError::State(format!("sequence clip '{}': {e}", clip.name)))?;
                if !foreign.scenes.iter().any(|s| &s.name == scene) {
                    return Err(EngineError::State(format!("sequence clip '{}': scene '{}::{}' is missing", clip.name, namespace, scene)));
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn display(doc: &Document, doc_path: Option<&Path>, frame: u32, src: Source, resolver: &mut SequenceResolver) -> Result<DisplayList> {
    if src == Source::Movie { return Ok(anicraft_doc::evaluate(doc, frame)); }
    let last = last(doc, src)?;
    if frame > last { return Err(EngineError::Param(format!("sequence frame {} exceeds its {} frames", frame + 1, last + 1))); }
    let (display, warnings) = evaluate_sequence(doc, doc_path, frame, resolver);
    if !warnings.is_empty() { return Err(EngineError::State(format!("sequence frame {}: {}", frame + 1, warnings.join("; ")))); }
    Ok(display)
}

/// One layer/FX graph at a time for movies with embedded composition effects:
/// CORE-R18 owns the inner ROI fan-out. Ordinary movies keep their existing
/// frame-level Rayon parallelism. Both paths preserve the input order.
pub(crate) fn map_movie_frames<I, T, U, F>(doc: &Document, items: I, render: F) -> Result<Vec<U>>
where I: IntoIterator<Item = T>, T: Send, U: Send, F: Fn(T) -> Result<U> + Send + Sync {
    let items: Vec<T> = items.into_iter().collect();
    if anicraft_render::movie_uses_composecraft_fx(doc) {
        items.into_iter().map(render).collect()
    } else {
        items.into_par_iter().map(render).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use anicraft_doc::{SceneSource, SequenceClip};

    #[test]
    fn movie_with_embedded_fx_coordinates_frames_on_calling_thread() {
        let mut doc = Document::default();
        let layer = doc.timeline(0).layers[0].id;
        doc.timeline_mut(0).layer_mut(layer).unwrap().fx_stack.push(anicraft_doc::LayerFx {
            instance_id: 17, package: anicraft_doc::COMPOSECRAFT_FX_PACKAGE.into(), enabled: true, parameters: Default::default(),
        });
        let caller = std::thread::current().id();
        let result = map_movie_frames(&doc, [3, 1, 2], |frame| {
            assert_eq!(std::thread::current().id(), caller);
            Ok(frame)
        }).unwrap();
        assert_eq!(result, vec![3, 1, 2]);
        doc.timeline_mut(0).layer_mut(layer).unwrap().fx_stack[0].enabled = false;
        assert!(!anicraft_render::movie_uses_composecraft_fx(&doc));
        assert_eq!(map_movie_frames(&doc, [3, 1, 2], |frame| Ok(frame)).unwrap(), vec![3, 1, 2]);
    }

    #[test]
    fn defaults_to_movie_and_rejects_unknown_sources() {
        assert_eq!(source(&json!({})).ok(), Some(Source::Movie));
        assert_eq!(source(&json!({"source":"sequence"})).ok(), Some(Source::Sequence));
        assert!(source(&json!({"source":"broken"})).is_err());
    }

    #[test]
    fn sequence_range_tracks_montage_not_authored_movie() {
        let mut d = anicraft_doc::sample::demo();
        assert!(last(&d, Source::Sequence).is_err());
        let movie_last = last(&d, Source::Movie).unwrap_or_default();
        d.sequence.clips.push(SequenceClip { id: 9001, name: "shot".into(), source: SceneSource::Local { scene: 0 }, track: 0, start: 20, length: 8, source_in: 0.0, source_out: 8.0, speed: 1.0, retime: Vec::new(), opacity: 1.0 });
        assert_eq!(last(&d, Source::Sequence).ok(), Some(27));
        assert_eq!(last(&d, Source::Movie).ok(), Some(movie_last));
        let mut resolver = SequenceResolver::default();
        assert!(display(&d, None, 27, Source::Sequence, &mut resolver).is_ok());
        assert!(display(&d, None, 28, Source::Sequence, &mut resolver).is_err());
    }

    #[test]
    fn publish_sequence_uses_montage_range_and_skips_structural_formats() {
        use anicraft_doc::publish::PublishFormat;
        let mut d = anicraft_doc::sample::demo();
        d.sequence.clips.push(SequenceClip { id: 9003, name: "edit".into(), source: SceneSource::Local { scene: 0 }, track: 0, start: 48, length: 12, source_in: 0.0, source_out: 12.0, speed: 1.0, retime: Vec::new(), opacity: 1.0 });
        let list = [PublishFormat::Gif, PublishFormat::Video, PublishFormat::Html];
        let steps = crate::publish::plan_with_source(&d, Some(Path::new("edit.anicraft")), Some(&list), "sequence");
        assert!(steps.is_ok());
        let steps = steps.unwrap_or_default();
        assert!(steps.iter().any(|x| x.format == PublishFormat::Gif && x.frames == 60 && x.params["source"] == "sequence"));
        assert!(steps.iter().any(|x| x.format == PublishFormat::Video && x.params["audio"] == false));
        assert!(steps.iter().any(|x| x.format == PublishFormat::Html && x.skip.is_some()));
        assert!(crate::publish::plan_with_source(&d, Some(Path::new("edit.anicraft")), Some(&list), "unknown").is_err());
    }

    #[test]
    fn publish_command_plan_uses_same_source_for_confirmation_and_execution() {
        use anicraft_doc::publish::PublishFormat;
        let mut d = anicraft_doc::sample::demo();
        let path = Some(Path::new("edit.anicraft"));
        let params = json!({"source":"sequence", "formats":["png", "svg", "apng", "webp", "sprite_sheet", "png_sequence", "lottie", "audio"]});
        assert!(crate::publish::plan_from_params(&d, path, &params).is_err());
        d.sequence.clips.push(SequenceClip { id: 9004, name: "edit".into(), source: SceneSource::Local { scene: 0 }, track: 0, start: 48, length: 12, source_in: 0.0, source_out: 12.0, speed: 1.0, retime: Vec::new(), opacity: 1.0 });
        let profile = std::sync::Arc::make_mut(&mut d.publish);
        profile.png.frame = 100;
        profile.svg.frame = 100;
        let steps = crate::publish::plan_from_params(&d, path, &params).unwrap();
        assert_eq!(steps.len(), 8);
        for step in &steps {
            assert_eq!(step.params["source"], "sequence");
            match step.format {
                PublishFormat::Png | PublishFormat::Svg => {
                    assert_eq!(step.params["frame"], 59);
                    assert_eq!(step.scene, 0);
                    assert_eq!(step.frames, 1);
                }
                PublishFormat::Apng | PublishFormat::Webp | PublishFormat::SpriteSheet | PublishFormat::PngSequence => {
                    assert_eq!(step.frames, 60);
                    assert!(step.skip.is_none());
                }
                PublishFormat::Lottie | PublishFormat::Audio => assert!(step.skip.is_some()),
                _ => panic!("unexpected format"),
            }
        }
        assert!(crate::publish::plan_from_params(&d, path, &json!({"source": 7})).is_err());
        let movie = crate::publish::plan_from_params(&d, path, &json!({"formats":["gif"]})).unwrap();
        assert!(movie[0].params.get("source").is_none());
        assert_eq!(movie[0].frames, u64::from(d.frame_count()));
    }

    #[test]
    fn unresolved_external_shot_fails_instead_of_exporting_empty_frame() {
        let mut d = anicraft_doc::sample::demo();
        d.sequence.clips.push(SequenceClip { id: 9002, name: "missing".into(), source: SceneSource::Referenced { namespace: "lost".into(), scene: "shot".into() }, track: 0, start: 0, length: 3, source_in: 0.0, source_out: 3.0, speed: 1.0, retime: Vec::new(), opacity: 1.0 });
        let mut resolver = SequenceResolver::default();
        assert!(preflight(&d, None, Source::Sequence).is_err());
        assert!(display(&d, None, 0, Source::Sequence, &mut resolver).is_err());
    }
}
