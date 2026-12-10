#![cfg(not(target_arch = "wasm32"))]

use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone)]
pub struct ScriptChange {
    pub scene: usize,
    pub layer: u64,
    pub instance: u64,
    pub document: Option<PathBuf>,
    pub script: Value,
    pub context_fields: Option<Value>,
}

struct Editor {
    child: Child,
    file: PathBuf,
    raster_file: PathBuf,
    bounds_file: PathBuf,
    request_file: PathBuf,
    control_port: u16,
    scene: usize,
    layer: u64,
    instance: u64,
    document: Option<PathBuf>,
    last_text: String,
    last_semantic: String,
    last_context_fields: Value,
    pending: Option<Value>,
    refresh_requested: bool,
}

pub struct SourceRaster {
    png: Vec<u8>,
    float_raster: Vec<u8>,
    canvas: [u32; 2],
    layer_bounds: [u32; 4],
    content_bounds: [u32; 4],
    context: Value,
    authored_context: Value,
    native_curves: Vec<craft_nurbs::CurveFile>,
}

impl SourceRaster {
    fn curve_bytes(&self) -> Result<Vec<u8>, String> { serde_json::to_vec(&self.native_curves).map_err(|error| error.to_string()) }

    fn metadata(&self) -> String {
        serde_json::json!({
            "canvas": self.canvas,
            "bounds": self.layer_bounds,
            "layer_bounds": self.layer_bounds,
            "content_bounds": self.content_bounds,
            "context": self.context,
            "context_selectors": self.authored_context,
            "native_curve_count": self.native_curves.len(),
        }).to_string()
    }
}

type EditorKey = (Option<PathBuf>, usize, u64, u64);

/// A CPU-only refresh carries an owned immutable document snapshot. It cannot
/// access an Editor, its child process, the GUI or any session files.
struct RefreshStamp {
    key: EditorKey,
    session_file: PathBuf,
    state: u64,
    frame: u32,
}

impl RefreshStamp {
    fn is_current(&self, session_file: &std::path::Path, state: u64, frame: u32, document: &Option<PathBuf>) -> bool {
        self.session_file.as_path() == session_file && self.state == state && self.frame == frame && &self.key.0 == document
    }
}

struct PendingRefresh {
    stamp: RefreshStamp,
    result: mpsc::Receiver<Result<SourceRaster, String>>,
}

#[derive(Default)]
pub struct Editors {
    active: HashMap<EditorKey, Editor>,
    pub message: String,
    pub message_is_error: bool,
    last_poll: Option<Instant>,
    pending_refresh: Option<PendingRefresh>,
}

fn semantic(data: &Value) -> String {
    let normalized = strip_context_fields(data.clone());
    serde_json::to_string(&json!({"graph":normalized.get("graph"),"render":normalized.get("render"),"settings":normalized.get("settings")})).unwrap_or_default()
}

fn strip_context_fields(mut data: Value) -> Value {
    if let Some(graph) = data.get_mut("graph").and_then(Value::as_object_mut) { graph.remove("context_fields"); }
    if let Some(object) = data.as_object_mut() { object.remove("context_fields"); }
    data
}

fn free_composecraft_port(occupied: &HashSet<u16>) -> Result<u16, String> {
    for _ in 0..16 {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).map_err(|error| format!("ComposeCraft control port allocation failed: {error}"))?;
        let port = listener.local_addr().map_err(|error| format!("ComposeCraft control port inspection failed: {error}"))?.port();
        drop(listener);
        if port != 0 && !occupied.contains(&port) { return Ok(port); }
    }
    Err("ComposeCraft control port allocation failed: no distinct free port".into())
}

fn editor_executable() -> Result<PathBuf, String> {
    let path = std::env::var_os("COMPOSECRAFT_EDITOR_EXE").filter(|path| !path.is_empty()).ok_or_else(|| tr!("Set COMPOSECRAFT_EDITOR_EXE to the ComposeCraft GUI executable").to_owned())?;
    let path = PathBuf::from(path);
    if !path.is_file() { return Err(tr!("ComposeCraft editor not found: {path}", path = path.display())); }
    Ok(path)
}

fn source_document(doc: &anicraft_engine::doc::Document, scene: usize, layer: u64, instance: u64) -> Result<anicraft_engine::doc::Document, String> {
    if scene >= doc.scenes.len() { return Err(tr!("source scene no longer exists").into()); }
    let mut source = doc.clone();
    // An extended or referenced scene renders its resolved timeline, not the
    // authored one returned by timeline_mut(). Filtering the authored layers
    // alone left *all* inherited art visible in the external FX source.
    let scene_state = Arc::make_mut(&mut source.scenes[scene]);
    let timeline = scene_state.resolved_timeline.as_mut().unwrap_or(&mut scene_state.timeline);
    let target = timeline.layer_mut(anicraft_engine::doc::LayerId(layer)).ok_or(tr!("source layer no longer exists"))?;
    let fx_position = target.fx_stack.iter().position(|effect| effect.instance_id == instance && effect.package == anicraft_engine::doc::COMPOSECRAFT_FX_PACKAGE).ok_or(tr!("source FX no longer exists"))?;
    target.fx_stack.truncate(fx_position);
    let mut included = HashSet::from([anicraft_engine::doc::LayerId(layer)]);
    loop {
        let mut changed = false;
        for entry in &timeline.layers {
            if entry.parent.is_some_and(|parent| included.contains(&parent)) { changed |= included.insert(entry.id); }
        }
        if !changed { break; }
    }
    loop {
        let mut changed = false;
        for entry in &timeline.layers {
            if included.contains(&entry.id) {
                if let Some(parent) = entry.parent { changed |= included.insert(parent); }
            }
        }
        if !changed { break; }
    }
    for entry in &mut timeline.layers { if !included.contains(&entry.id) { Arc::make_mut(entry).visible = false; } }
    Ok(source)
}

fn pixel_bounds(width: u32, height: u32, alpha: impl Iterator<Item = f32>) -> [u32; 4] {
    let mut bounds = [width, height, 0, 0];
    for (index, value) in alpha.enumerate() {
        if !value.is_finite() || value <= 1.0 / 255.0 { continue; }
        let x = index as u64 % width.max(1) as u64;
        let y = index as u64 / width.max(1) as u64;
        if y >= height as u64 { break; }
        let x = x as u32;
        let y = y as u32;
        bounds[0] = bounds[0].min(x);
        bounds[1] = bounds[1].min(y);
        bounds[2] = bounds[2].max(x.saturating_add(1));
        bounds[3] = bounds[3].max(y.saturating_add(1));
    }
    if bounds[0] >= bounds[2] || bounds[1] >= bounds[3] { [0, 0, 0, 0] } else { bounds }
}

pub fn source_raster(doc: &anicraft_engine::doc::Document, scene: usize, local_frame: u32, layer: u64, instance: u64) -> Result<SourceRaster, String> {
    let _trace = anicraft_render::lifecycle_trace::span("ipc.source_raster");
    let source = source_document(doc, scene, layer, instance)?;
    let fields = doc.timeline(scene).layer(anicraft_engine::doc::LayerId(layer))
        .and_then(|layer| layer.fx_stack.iter().find(|fx| fx.instance_id == instance && fx.package == anicraft_engine::doc::COMPOSECRAFT_FX_PACKAGE))
        .and_then(|fx| fx.parameters.get(anicraft_engine::doc::COMPOSECRAFT_CONTEXT_PARAM))
        .cloned().unwrap_or_else(|| json!({}));
    anicraft_engine::doc::validate_composecraft_context(&fields)?;
    let absolute_frame = source.scene_start(scene).saturating_add(local_frame.min(source.scenes[scene].frame_count().saturating_sub(1)));
    let image = anicraft_render::render_frame_with_background(&source, absolute_frame, 1.0, None).map_err(|error| tr!("source frame render: {error}", error = error))?;
    let content_bounds = pixel_bounds(image.width, image.height, image.data.iter().map(|pixel| pixel[3]));
    let png = image.encode_png().map_err(|error| tr!("source PNG encoding: {error}", error = error))?;
    let float_raster = composecraft_runtime::encode_float_raster(image.width, image.height, i32::try_from(absolute_frame).unwrap_or(i32::MAX).saturating_add(1), &image.data)?;
    let (_, local) = source.locate(absolute_frame);
    let evaluated = anicraft_engine::doc::geometry_context::resolve_composecraft_geometry_context_for_scene(doc, scene, anicraft_engine::doc::LayerId(layer), local, &fields)?;
    let context = composecraft_runtime::ContextNode::from_json(i32::try_from(local).unwrap_or(i32::MAX).saturating_add(1), f64::from(local) + 1.0, &evaluated)?;
    let context = serde_json::to_value(context.parameters()).map_err(|error| error.to_string())?;
    let native_curves = anicraft_engine::doc::geometry_context::composecraft_curve_files(doc, anicraft_engine::doc::LayerId(layer), instance, local_frame as f32 + 1.0, &fields)?;
    Ok(SourceRaster { native_curves, png, float_raster, canvas: [image.width, image.height], layer_bounds: [0, 0, image.width, image.height], content_bounds, context, authored_context: fields })
}

impl Editors {
    pub fn has_active(&self) -> bool { !self.active.is_empty() || self.pending_refresh.is_some() }

    pub fn launch(&mut self, scene: usize, layer: u64, instance: u64, document: Option<PathBuf>, title: String, mut script: Value, raster: &SourceRaster) -> Result<(), String> {
        let key = (document.clone(), scene, layer, instance);
        if let Some(existing) = self.active.get_mut(&key) {
            if existing.child.try_wait().map_err(|error| error.to_string())?.is_none() {
                self.message_is_error = false;
                self.message = tr!("This FX is already being edited: {title}", title = title);
                return Ok(());
            }
        }
        self.active.remove(&key);
        let fields = raster.authored_context.clone();
        anicraft_engine::doc::validate_composecraft_context(&fields)?;
        composecraft_runtime::validate_script(&script)?;
        if let Some(graph) = script.get_mut("graph").and_then(Value::as_object_mut) { graph.insert("context_fields".into(),fields.clone()); }
        if let Some(object) = script.as_object_mut() { object.insert("context_fields".into(),fields.clone()); }
        let executable = editor_executable()?;
        let occupied_ports = self.active.values().map(|editor| editor.control_port).collect();
        let control_port = free_composecraft_port(&occupied_ports)?;
        let root = std::env::temp_dir().join("anicraft-composecraft-sessions");
        std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|error| error.to_string())?.as_nanos();
        let path = root.join(format!("fx-{}-{scene}-{layer}-{instance}-{stamp}.json", std::process::id()));
        let contents = serde_json::to_string_pretty(&script).map_err(|error| error.to_string())?;
        std::fs::write(&path, &contents).map_err(|error| tr!("cannot create ComposeCraft script session: {error}", error = error))?;
        let raster_file = path.with_extension("png");
        let bounds_file = raster_file.with_extension("bounds.json");
        let curves_file = raster_file.with_extension("curves.json");
        let request_file = path.with_extension("request");
        let curve_bytes = match raster.curve_bytes() {
            Ok(bytes) => bytes,
            Err(error) => { let _ = std::fs::remove_file(&path); return Err(error); }
        };
        if let Err(error) = std::fs::write(&curves_file, &curve_bytes).and_then(|_| std::fs::write(raster_file.with_extension("rgba32f"), &raster.float_raster)).and_then(|_| std::fs::write(&raster_file, &raster.png)).and_then(|_| std::fs::write(&bounds_file, raster.metadata())) {
            let _ = std::fs::remove_file(&path);
            let _ = std::fs::remove_file(raster_file.with_extension("rgba32f"));
            let _ = std::fs::remove_file(&raster_file);
            let _ = std::fs::remove_file(&bounds_file);
            let _ = std::fs::remove_file(&curves_file);
            return Err(tr!("cannot send initial FX raster and bounds: {error}", error = error));
        }
        let process = Command::new(&executable).arg("--anicraft-effect-file").arg(&path).arg("--anicraft-effect-raster").arg(&raster_file).arg("--anicraft-effect-title").arg(&title).env("COMPOSECRAFT_CONTROL_PORT", control_port.to_string()).spawn();
        match process {
            Ok(child) => {
                let last_semantic = semantic(&script);
                self.active.insert(key, Editor { child, file: path, raster_file, bounds_file, request_file, control_port, scene, layer, instance, document, last_text: contents, last_semantic, last_context_fields: fields, pending: None, refresh_requested: false });
                self.message_is_error = false;
                self.message = tr!("Editing {title}", title = title);
                Ok(())
            }
            Err(error) => {
                let _ = std::fs::remove_file(path);
                let _ = std::fs::remove_file(raster_file.with_extension("rgba32f"));
                let _ = std::fs::remove_file(raster_file);
                let _ = std::fs::remove_file(bounds_file);
                let _ = std::fs::remove_file(curves_file);
                Err(tr!("cannot start ComposeCraft: {error}", error = error))
            }
        }
    }

    /// Consume refresh markers, accept at most one result, then launch at most
    /// one background source render. Further markers coalesce per editor.
    pub fn refresh_rasters(&mut self, doc: &anicraft_engine::doc::Document, state: u64, local_frame: u32, current_document: &Option<PathBuf>) -> Vec<String> {
        let mut messages = Vec::new();
        for editor in self.active.values_mut() {
            if editor.request_file.exists() && std::fs::remove_file(&editor.request_file).is_ok() {
                if &editor.document == current_document { editor.refresh_requested = true; }
            }
            if &editor.document != current_document { editor.refresh_requested = false; }
        }
        if let Some(pending) = self.pending_refresh.take() {
            match pending.result.try_recv() {
                Err(mpsc::TryRecvError::Empty) => { self.pending_refresh = Some(pending); }
                received => {
                    if let Some(editor) = self.active.get_mut(&pending.stamp.key).filter(|editor| editor.file == pending.stamp.session_file && &editor.document == current_document) {
                        if pending.stamp.is_current(&editor.file, state, local_frame, current_document) {
                            editor.refresh_requested = false;
                            let result = received.unwrap_or_else(|_| Err(tr!("source raster worker disconnected").into()));
                            match result.and_then(|raster| publish_refresh(editor, &raster)) {
                                Ok(()) => messages.push(format!("FX source raster and bounds refreshed: scene={} layer={} fx={}", editor.scene + 1, editor.layer, editor.instance)), // i18n-exempt: English diagnostic event
                                Err(error) => messages.push(format!("FX source raster refresh failed: {error}")), // i18n-exempt: English diagnostic event
                            }
                        } else {
                            // A changed frame or document state invalidates this
                            // result. Refresh the latest snapshot, never publish old pixels.
                            editor.refresh_requested = true;
                        }
                    }
                }
            }
        }
        if self.pending_refresh.is_none() {
            if let Some((key, editor)) = self.active.iter_mut().find(|(_, editor)| editor.refresh_requested && &editor.document == current_document) {
                let stamp = RefreshStamp { key: key.clone(), session_file: editor.file.clone(), state, frame: local_frame };
                editor.refresh_requested = false;
                let (scene, layer, instance) = (editor.scene, editor.layer, editor.instance);
                let snapshot = doc.clone();
                let (tx, rx) = mpsc::channel();
                match std::thread::Builder::new().name("anicraft-fx-source".into()).spawn(move || {
                    let _trace = anicraft_render::lifecycle_trace::span("ipc.refresh_raster");
                    let raster = source_raster(&snapshot, scene, local_frame, layer, instance);
                    let _ = tx.send(raster);
                }) {
                    Ok(worker) => {
                        // CPU snapshot only. The UI owns publication; closing
                        // the receiver discards the result without joining.
                        drop(worker);
                        self.pending_refresh = Some(PendingRefresh { stamp, result: rx });
                    }
                    Err(error) => messages.push(format!("FX source raster refresh failed: {error}")), // i18n-exempt: English diagnostic event
                }
            }
        }
        messages
    }

    pub fn poll(&mut self) -> Vec<ScriptChange> {
        if self.last_poll.is_some_and(|last| last.elapsed() < Duration::from_millis(100)) { return Vec::new(); }
        self.last_poll = Some(Instant::now());
        let mut changes = Vec::new();
        let mut finished = Vec::new();
        for (key, editor) in &mut self.active {
            let _trace = anicraft_render::lifecycle_trace::span("ipc.poll_editor");
            let exited = match editor.child.try_wait() {
                Ok(Some(status)) => {
                    if !status.success() { self.message_is_error = true; self.message = tr!("ComposeCraft FX editor exited with status {status}", status = status); }
                    true
                },
                Ok(None) => false,
                Err(error) => { self.message_is_error = true; self.message = tr!("ComposeCraft session: {error}", error = error); true },
            };
            if std::fs::metadata(&editor.file).is_ok_and(|meta| meta.len() <= 8 * 1024 * 1024) {
                match std::fs::read_to_string(&editor.file) {
                    Ok(contents) if contents != editor.last_text => {
                        if let Ok(data) = serde_json::from_str::<Value>(&contents) {
                            match composecraft_runtime::validate_script(&data) {
                                Ok(_) => {
                                    editor.last_text = contents;
                                    let signature = semantic(&data);
                                    let incoming = data.get("context_fields").cloned();
                                    let context_fields = incoming.filter(|v| v != &editor.last_context_fields);
                                    if let Some(fields) = &context_fields {
                                        if let Err(error) = anicraft_engine::doc::validate_composecraft_context(fields) { self.message_is_error = true; self.message = error; continue; }
                                        editor.last_context_fields = fields.clone();
                                    }
                                    let data = strip_context_fields(data);
                                    editor.pending = Some(data.clone());
                                    if signature != editor.last_semantic || context_fields.is_some() {
                                        editor.last_semantic = signature;
                                        changes.push(ScriptChange { scene: editor.scene, layer: editor.layer, instance: editor.instance, document: editor.document.clone(), script: data, context_fields });
                                        editor.pending = None;
                                    }
                                }
                                Err(error) => { self.message_is_error = true; self.message = tr!("Invalid ComposeCraft FX graph: {error}", error = error); },
                            }
                        } else { self.message_is_error = true; self.message = tr!("ComposeCraft FX file contains invalid JSON").into(); }
                    }
                    Ok(_) => {},
                    Err(error) => { self.message_is_error = true; self.message = tr!("Cannot read ComposeCraft FX changes: {error}", error = error); },
                }
            }
            if exited {
                if let Some(data) = editor.pending.take() {
                    changes.push(ScriptChange { scene: editor.scene, layer: editor.layer, instance: editor.instance, document: editor.document.clone(), script: data, context_fields: None });
                }
                finished.push(key.clone());
            }
        }
        for key in finished {
            if let Some(editor) = self.active.remove(&key) {
                let _ = std::fs::remove_file(editor.file);
                let _ = std::fs::remove_file(editor.raster_file.with_extension("rgba32f"));
                let _ = std::fs::remove_file(&editor.raster_file);
                let _ = std::fs::remove_file(editor.bounds_file);
                let _ = std::fs::remove_file(editor.raster_file.with_extension("curves.json"));
                let _ = std::fs::remove_file(editor.request_file);
            }
        }
        changes
    }
}

fn publish_refresh(editor: &Editor, raster: &SourceRaster) -> Result<(), String> {
    let temp = editor.raster_file.with_extension(format!("{}.tmp", std::process::id()));
    let temp_bounds = editor.bounds_file.with_extension(format!("{}.tmp", std::process::id()));
    let float_path = editor.raster_file.with_extension("rgba32f");
    let temp_float = editor.raster_file.with_extension(format!("{}.rgba32f.tmp", std::process::id()));
    let curves = editor.raster_file.with_extension("curves.json");
    let temp_curves = editor.raster_file.with_extension(format!("{}.curves.tmp", std::process::id()));
    let curve_bytes = raster.curve_bytes()?;
    let written = std::fs::write(&temp_curves, &curve_bytes)
        .and_then(|_| std::fs::write(&temp_float, &raster.float_raster))
        .and_then(|_| std::fs::write(&temp, &raster.png))
        .and_then(|_| std::fs::write(&temp_bounds, raster.metadata()))
        .and_then(|_| std::fs::rename(&temp_curves, &curves))
        .and_then(|_| std::fs::rename(&temp_float, &float_path))
        .and_then(|_| std::fs::rename(&temp, &editor.raster_file))
        .and_then(|_| std::fs::rename(&temp_bounds, &editor.bounds_file));
    let _ = std::fs::remove_file(temp_curves);
    let _ = std::fs::remove_file(temp_float);
    let _ = std::fs::remove_file(temp);
    let _ = std::fs::remove_file(temp_bounds);
    written.map_err(|error| error.to_string())
}

impl Editors {
    pub(crate) fn shutdown(&mut self) {
        // Invalidate publication before cleaning any IPC files. The detached
        // refresh worker owns no GUI/GPU or editor resources.
        drop(self.pending_refresh.take());
        let _trace = anicraft_render::lifecycle_trace::span("shutdown.editors");
        // Ask all children to stop before polling them, with one shared deadline.
        for editor in self.active.values_mut() {
            if !matches!(editor.child.try_wait(), Ok(Some(_))) {
                let _trace = anicraft_render::lifecycle_trace::span("shutdown.editor.kill");
                if let Err(error) = editor.child.kill() {
                    anicraft_render::lifecycle_trace::event(&format!("editor kill failed: {error}")); // i18n-exempt: English lifecycle trace
                }
            }
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        for (_, mut editor) in self.active.drain() {
            let _trace = anicraft_render::lifecycle_trace::span("shutdown.editor.reap");
            let exited = loop {
                match editor.child.try_wait() {
                    Ok(Some(_)) => break true,
                    Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
                    _ => break false,
                }
            };
            if !exited {
                // An unconfirmed child may still need its session files. Keep them.
                anicraft_render::lifecycle_trace::event(&format!("editor pid={} not reaped; session files retained", editor.child.id())); // i18n-exempt: English lifecycle trace
                continue;
            }
            let _ = std::fs::remove_file(editor.file);
            let _ = std::fs::remove_file(editor.raster_file.with_extension("rgba32f"));
            let _ = std::fs::remove_file(&editor.raster_file);
            let _ = std::fs::remove_file(editor.raster_file.with_extension("curves.json"));
            let _ = std::fs::remove_file(editor.bounds_file);
            let _ = std::fs::remove_file(editor.request_file);
        }
    }
}

impl Drop for Editors {
    fn drop(&mut self) { self.shutdown(); }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refresh_stamp_rejects_old_frame_revision_and_replaced_session() {
        let document = Some(PathBuf::from("movie.anicraft"));
        let file = PathBuf::from("session.json");
        let stamp = RefreshStamp { key: (document.clone(), 0, 1, 2), session_file: file.clone(), state: 11, frame: 5 };
        assert!(stamp.is_current(&file, 11, 5, &document));
        assert!(!stamp.is_current(&file, 12, 5, &document));
        assert!(!stamp.is_current(&file, 11, 6, &document));
        assert!(!stamp.is_current(&file, 11, 5, &None));
        assert!(!stamp.is_current(std::path::Path::new("new-session.json"), 11, 5, &document));
    }

    #[test]
    fn composecraft_editors_receive_distinct_available_control_ports() {
        let first = free_composecraft_port(&HashSet::new()).expect("a local port must be available");
        let occupied = HashSet::from([first]);
        let second = free_composecraft_port(&occupied).expect("a second local port must be available");
        assert_ne!(first, second);
        assert_ne!(first, 0);
        assert_ne!(second, 0);
    }

    #[test]
    fn source_without_matching_effect_is_rejected() {
        let document = anicraft_engine::doc::Document::default();
        assert!(source_raster(&document, 0, 0, u64::MAX, u64::MAX).is_err());
    }

    #[test]
    fn source_snapshot_preserves_live_layers_and_preceding_fx() {
        use anicraft_engine::doc::{Layer, LayerFx, LayerId, COMPOSECRAFT_FX_PACKAGE};
        let mut document = anicraft_engine::doc::Document::default();
        let target_id = document.timeline(0).layers[0].id;
        let other_id = LayerId(document.alloc_id());
        document.timeline_mut(0).layers.push(Arc::new(Layer::new(other_id, "Independent layer")));
        let target = document.timeline_mut(0).layer_mut(target_id).expect("default layer exists");
        target.fx_stack.push(LayerFx { instance_id: 11, package: "previous.fx".into(), enabled: true, parameters: Default::default() });
        target.fx_stack.push(LayerFx { instance_id: 12, package: COMPOSECRAFT_FX_PACKAGE.into(), enabled: true, parameters: Default::default() });
        let original = document.clone();

        let source = source_document(&document, 0, target_id.0, 12).expect("source snapshot");
        let snapshot_target = source.timeline(0).layer(target_id).expect("snapshot target");
        assert_eq!(snapshot_target.fx_stack.len(), 1);
        assert_eq!(snapshot_target.fx_stack[0].instance_id, 11);
        assert!(!source.timeline(0).layer(other_id).expect("snapshot unrelated layer").visible);
        assert_eq!(document, original, "the original document must not be modified");
        assert_eq!(document.timeline(0).layer(target_id).expect("original target").fx_stack.len(), 2);
        assert!(document.timeline(0).layer(other_id).expect("original unrelated layer").visible);
    }

    #[test]
    fn inherited_empty_fx_layer_does_not_pull_unrelated_resolved_layers() {
        use anicraft_engine::doc::{Layer, LayerFx, LayerId, Timeline, COMPOSECRAFT_FX_PACKAGE};
        let mut document = anicraft_engine::doc::Document::default();
        document.stage.width = 8;
        document.stage.height = 4;
        let inherited_id = LayerId(document.alloc_id());
        let unrelated_id = LayerId(document.alloc_id());
        let mut inherited = Layer::new(inherited_id, "Layer 4");
        inherited.fx_stack.push(LayerFx { instance_id: 77, package: COMPOSECRAFT_FX_PACKAGE.into(), enabled: true, parameters: Default::default() });
        let mut unrelated = Layer::new(unrelated_id, "OBJ");
        unrelated.keyframe_mut(0).unwrap().elements.push(Arc::new(anicraft_engine::doc::Element {
            id: anicraft_engine::doc::ElementId(document.alloc_id()), name: "visible elsewhere".into(),
            transform: anicraft_geom::Affine::IDENTITY, color: anicraft_engine::doc::ColorEffect::default(),
            kind: anicraft_engine::doc::ElementKind::Shape(anicraft_engine::doc::Shape::filled(
                anicraft_geom::Path::rect(0.0, 0.0, 8.0, 4.0),
                anicraft_engine::doc::Paint::Solid(anicraft_engine::doc::Rgba::new(1.0, 0.0, 0.0, 1.0)),
            )),
        }));
        // The inherited effect does not exist in the authored timeline.
        Arc::make_mut(&mut document.scenes[0]).resolved_timeline = Some(Timeline { layers: vec![Arc::new(inherited), Arc::new(unrelated)] });
        let original = document.clone();
        let isolated = source_document(&document, 0, inherited_id.0, 77).expect("resolved source layer");
        assert!(!isolated.timeline(0).layer(unrelated_id).unwrap().visible);
        assert!(isolated.timeline(0).layer(inherited_id).unwrap().fx_stack.is_empty());
        assert!(document.timeline(0).layer(unrelated_id).unwrap().visible);
        assert_eq!(document, original, "source isolation must not edit the document");
        let whole_scene = anicraft_render::render_frame_with_background(&document, 0, 1.0, None).unwrap();
        assert!(whole_scene.data.iter().any(|pixel| pixel[3] > 0.0), "other visible layer has artwork");
        let raster = source_raster(&document, 0, 0, inherited_id.0, 77).expect("empty inherited layer raster");
        assert_eq!(raster.content_bounds, [0, 0, 0, 0], "the FX must not receive the whole scene");
    }

    #[test]
    fn remote_layer_bounds_are_independent_of_nontransparent_content() {
        use anicraft_engine::doc::{LayerFx, COMPOSECRAFT_FX_PACKAGE};
        let mut document = anicraft_engine::doc::Document::default();
        document.stage.width = 8;
        document.stage.height = 4;
        let layer_id = document.timeline(0).layers[0].id;
        document.timeline_mut(0).layer_mut(layer_id).expect("layer").fx_stack.push(LayerFx {
            instance_id: 3, package: COMPOSECRAFT_FX_PACKAGE.into(), enabled: true,
            parameters: std::collections::BTreeMap::from([(anicraft_engine::doc::COMPOSECRAFT_CONTEXT_PARAM.into(), json!({"strength": 0.75}))]),
        });
        let raster = source_raster(&document, 0, 0, layer_id.0, 3).expect("FX source raster");
        let metadata: serde_json::Value = serde_json::from_str(&raster.metadata()).expect("bounds JSON");
        assert_eq!(metadata["canvas"], json!([8, 4]));
        assert_eq!(metadata["layer_bounds"], json!([0, 0, 8, 4]));
        assert_eq!(metadata["bounds"], metadata["layer_bounds"]);
        assert_eq!(metadata["content_bounds"], json!([0, 0, 0, 0]));
        assert_eq!(metadata["context"], json!({"frame": 1, "time": 1.0, "strength": 0.75}));
    }

    #[test]
    fn content_area_bounds_follow_nontransparent_pixels() {
        let pixels = [0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
        assert_eq!(pixel_bounds(4, 3, pixels.into_iter()), [0, 0, 3, 3]);
        assert_eq!(pixel_bounds(4, 3, [0.0; 12].into_iter()), [0, 0, 0, 0]);
    }

    #[test]
    fn geometric_changes_are_not_semantic() {
        let original = composecraft_runtime::template(64, 32).unwrap();
        let mut edited = original.clone();
        edited["ui"]["positions"] = json!({"1":[100,300]});
        assert_eq!(semantic(&edited), semantic(&original));
        edited["graph"]["nodes"][0]["name"] = json!("Different reader");
        assert_ne!(semantic(&edited), semantic(&original));
    }
}
