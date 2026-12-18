//! USD scene controls and persistent out-of-process Hydra renderer.
//! The native OpenUSD/Houdini SDK is loaded only in hydra-render.exe, never in AniCraft.
#![cfg(not(target_arch = "wasm32"))]
use crate::app::App;
use anicraft_engine::doc::{Document, ElementKind, BitmapId, SymbolId, Timeline, UsdHydraSpec, Paint, evaluate_layer_elements};
use anicraft_engine::geom::{Affine, Vec2};
use anicraft_engine::doc::Pixels;
use egui::{Ui, TextureHandle, ColorImage, TextureOptions, Sense};
use serde_json::{json, Value};
use std::{collections::{HashMap, HashSet}, fs, io::{self, Read, Seek, SeekFrom, Write}, path::{Path, PathBuf}, process::{Child, Command, Stdio}, sync::{Arc,atomic::{AtomicBool, Ordering},mpsc::{channel, Receiver, Sender}},time::{Duration, Instant}};

#[derive(Default)]
pub struct Runtime {
    pub source: String,
    pub sdk: String,
    pub plugins: String,
    pub message: String,
    clipboard_status: String,
    pub info: Value,
    renderer_choices: Vec<RendererChoice>,
    pub(crate) info_source: Option<(SymbolId,String,String)>,
    pub tab: usize,
    pub live: bool,
    last_selected: Option<(Option<PathBuf>, SymbolId)>,
    pub tree_filter: String,
    pub collapsed: std::collections::HashSet<String>,
    preview_bitmap: Option<(BitmapId,u64)>,
    last_requested: HashMap<SymbolId, String>,
    active_document: Option<u64>,
    next_playback_render: Option<Instant>,
    last_background_symbol: Option<SymbolId>,
    preview: Option<TextureHandle>,
    stage_drag_texture: Option<(SymbolId, u64, TextureHandle)>,
    draft: Option<(SymbolId, String, UsdHydraSpec)>,
    worker: Option<Worker>,
    running: Option<Job>,
    pending: Option<(SymbolId, UsdHydraSpec, u32, Instant)>,
    camera_gesture_active: bool,
}
impl Runtime { pub fn new_live() -> Self { let mut runtime = Self::default(); runtime.live = true; runtime } }

#[derive(Clone, Debug, PartialEq, Eq)]
struct RendererChoice { id: String, label: String }

/// Render delegate discovery is a session capability, not a render result.
/// A failed delegate render/inspection must not remove previously discovered options.
fn remember_renderer_choices(saved: &mut Vec<RendererChoice>, info: &Value) {
    let Some(items)=info.get("renderers").and_then(Value::as_array) else {return};
    let mut next=Vec::new();
    for item in items {
        let Some(id)=item.get("id").and_then(Value::as_str).or_else(||item.as_str()) else {continue};
        if id.is_empty() || next.iter().any(|entry: &RendererChoice|entry.id==id) {continue};
        let label=item.get("label").and_then(Value::as_str)
            .unwrap_or_else(||id.strip_suffix("RendererPlugin").unwrap_or(id).trim_start_matches("Hd"));
        next.push(RendererChoice {id:id.into(),label:label.into()});
    }
    if !next.is_empty() {*saved=next;}
}

const LAST_HYDRA_LOG: &str="anicraft-hydra-last.log";
fn last_hydra_log_path(helper: &Path) -> PathBuf {
    helper.parent().unwrap_or_else(||Path::new(".")).join(LAST_HYDRA_LOG)
}

fn begin_last_hydra_log(path: &Path, request: &Value, sdk: &Path, helper: &Path) -> Result<fs::File,String> {
    let mut log=fs::File::create(path)
        .map_err(|e|format!("Cannot write Hydra diagnostic log {}: {e}",path.display()))?;
    let operation=request.get("operation").and_then(Value::as_str).unwrap_or("unknown");
    let renderer=request.get("renderer").and_then(Value::as_str).unwrap_or("(automatic)");
    let scene=request.get("scene").and_then(Value::as_str).unwrap_or("(none)");
    writeln!(log,"AniCraft Hydra — latest attempt\nOperation: {operation}\nRenderer: {renderer}\nScene: {scene}\nSDK: {}\nHelper: {}\n--- Native output ---",sdk.display(),helper.display())
        .and_then(|()|log.flush()).map_err(|e|format!("Cannot initialize Hydra log: {e}"))?;
    Ok(log)
}

/// Copy the worker's output since the start of this request; the helper process
/// may be reused, so earlier requests must never leak into the current log.
fn copy_worker_output(client: &Client, destination: &mut fs::File, position: &mut u64) -> io::Result<()> {
    let mut source=fs::File::open(client.folder.join("worker.log"))?;
    let length=source.metadata()?.len();
    if length<*position {*position=0;}
    source.seek(SeekFrom::Start(*position))?;
    let copied=io::copy(&mut source.take(8*1024*1024),destination)?;
    *position+=copied;
    destination.flush()
}

/// Keep log browsing bounded: a native delegate may write megabytes of output.
fn read_last_hydra_log(path: &Path, maximum: u64) -> io::Result<String> {
    let mut file=fs::File::open(path)?;
    let length=file.metadata()?.len();
    file.seek(SeekFrom::Start(length.saturating_sub(maximum)))?;
    let mut bytes=Vec::new();
    file.read_to_end(&mut bytes)?;
    let prefix=if length>maximum {"[Showing the last part of the log]\n"} else {""};
    Ok(format!("{prefix}{}",String::from_utf8_lossy(&bytes)))
}

/// The preview is intentionally bounded, but Copy log must copy the actual file,
/// not the 64-KiB tail shown in the dock.
fn full_log_for_clipboard(path: &Path) -> Result<String, String> {
    const MAX_CLIPBOARD_LOG: u64=16*1024*1024;
    let len=fs::metadata(path).map_err(|e|format!("Cannot read Hydra log: {e}"))?.len();
    if len>MAX_CLIPBOARD_LOG {
        return Err(format!("Hydra log is too large for clipboard ({len} bytes); open the file to read it"));
    }
    fs::read(path).map(|bytes|String::from_utf8_lossy(&bytes).into_owned())
        .map_err(|e|format!("Cannot read Hydra log: {e}"))
}

/// Egui's queued clipboard output can be lost when the host processes other
/// platform output in the same frame. On desktop, use the OS clipboard directly
/// and return any failure to the UI instead of claiming a successful copy.
fn copy_text_through(text: &str, writer: impl FnOnce(&str) -> Result<(), String>) -> Result<usize, String> {
    writer(text)?;
    Ok(text.chars().count())
}

fn copy_to_system_clipboard(text: &str) -> Result<usize, String> {
    copy_text_through(text, |value| {
        let mut clipboard=arboard::Clipboard::new().map_err(|e|format!("Cannot access system clipboard: {e}"))?;
        clipboard.set_text(value.to_owned()).map_err(|e|format!("Cannot copy to system clipboard: {e}"))
    })
}

fn hydra_problem_hints(report: &str) -> Vec<&'static str> {
    let lower=report.to_ascii_lowercase();
    let mut hints=Vec::new();
    if lower.contains("requested api version") && lower.contains("ort version") {
        hints.push("ONNX Runtime mismatch in a loaded native plugin: API 20 was requested but the installed ORT offers only API 1-17. Check the actual onnxruntime.dll used by the failing delegate. This does not imply that the regular RenderMan CPU delegate is broken or that hydra-render.exe must be replaced.");
    }
    if lower.contains("cuda 0.0") || lower.contains("w12014") {
        hints.push("RenderMan XPU GPU cannot initialize a suitable CUDA device/driver (W12014). This applies to XPU GPU, not the normal RenderMan CPU delegate: if CPU rendering works, keep using it. For XPU GPU check GPU support, NVIDIA driver and CUDA compatibility; rebuilding hydra-render.exe alone will not fix this warning.");
    }
    hints
}

struct Work {
    helper: PathBuf,
    sdk: PathBuf,
    plugins: String,
    request: Value,
    cancel: Arc<AtomicBool>,
    reply: Sender<Result<(Value, Vec<u8>), String>>,
}
struct Worker { tx: Sender<Work>, stop: Arc<AtomicBool> }
impl Drop for Worker { fn drop(&mut self) { self.stop.store(true,Ordering::Relaxed); } }
struct Job {
    symbol: SymbolId,
    signature: String,
    document: Option<PathBuf>,
    document_id: u64,
    scene: usize,
    frame: u32,
    playback: bool,
    cancel: Arc<AtomicBool>,
    rx: Receiver<Result<(Value, Vec<u8>), String>>,
}
impl Drop for Runtime { fn drop(&mut self) { if let Some(job)=&self.running { job.cancel.store(true,Ordering::Relaxed); } } }
struct Client { folder: PathBuf, process: Child, key: (PathBuf, PathBuf, String) }
impl Drop for Client {
    fn drop(&mut self) {
        let _=self.process.kill(); let _=self.process.wait();
        for f in ["request.json","request.tmp","response.json","response.tmp","pixels.rgba","worker.log"] { let _=fs::remove_file(self.folder.join(f)); }
        let _=fs::remove_dir(&self.folder);
    }
}
fn selected(app: &App) -> Option<(SymbolId, UsdHydraSpec, String)> {
    let chosen = app.s.selected_elements();
    if chosen.len()!=1 { return None; }
    let ElementKind::Symbol { symbol, .. }=&chosen[0].1.kind else { return None };
    let hydra=app.s.doc.symbol(*symbol)?.usd.as_ref()?;
    let effective=hydra.spec_at(app.s.frame);
    let signature=effective.signature().ok()?;
    Some((*symbol,effective,signature))
}
/// USD updates belong to the current scene, not to the current selection or dock.
/// Traverse visible instances (including nested symbols and groups); visit each USD
/// definition only once because its embedded image is shared by its instances.
fn scene_usd_symbols(doc: &Document, scene: usize, frame: u32) -> Vec<SymbolId> {
    fn visit(doc: &Document, timeline: &Timeline, frame: u32, depth: usize,
             remaining: &mut usize, visiting: &mut HashSet<SymbolId>,
             found: &mut HashSet<SymbolId>, out: &mut Vec<SymbolId>) {
        if depth >= 32 || *remaining == 0 { return; }
        for (i, layer) in timeline.layers.iter().enumerate() {
            if !layer.visible || timeline.hidden_by_folder(i) { continue; }
            let Some((_, elements)) = evaluate_layer_elements(layer, frame) else { continue; };
            for element in elements.iter() {
                if *remaining == 0 { return; }
                *remaining -= 1;
                match &element.kind {
                    ElementKind::Symbol {symbol, ..} => {
                        let Some(def) = doc.symbol(*symbol) else { continue; };
                        if def.usd.is_some() {
                            if found.insert(*symbol) { out.push(*symbol); }
                        } else if visiting.insert(*symbol) {
                            visit(doc, &def.timeline, frame, depth+1, remaining, visiting, found, out);
                            visiting.remove(symbol);
                        }
                    },
                    ElementKind::Group {members} => visit(doc, members, frame, depth+1, remaining, visiting, found, out),
                    _ => {},
                }
            }
        }
    }
    let mut out=Vec::new();
    let mut visited=HashSet::new();
    let mut visiting=HashSet::new();
    let mut remaining=100_000;
    visit(doc, doc.timeline(scene), frame, 0, &mut remaining, &mut visiting, &mut visited, &mut out);
    out
}

/// Prefer the currently edited USD if it is in the scene, while never excluding
/// unselected instances from the background refresh queue.
fn refresh_order(ids: Vec<SymbolId>, selected: Option<SymbolId>) -> Vec<SymbolId> {
    let mut ids=ids;
    if let Some(id)=selected {
        if let Some(i)=ids.iter().position(|candidate|*candidate==id) { ids.swap(0,i); }
    }
    ids
}

/// Straight-alpha sample in the *source* image, not the preview texture or
/// the shape's bounding box. Geometry may be rotated, scaled or translated.
fn stage_image_alpha(image: &Pixels, image_to_local: &Affine, local_to_stage: &Affine, point: Vec2) -> u8 {
    let Some(stage_to_local) = local_to_stage.inverse() else { return 0; };
    let Some(local_to_image) = image_to_local.inverse() else { return 0; };
    let pixel = local_to_image.apply(stage_to_local.apply(point));
    if !pixel.x.is_finite() || !pixel.y.is_finite() || pixel.x < 0.0 || pixel.y < 0.0 || pixel.x >= image.width as f32 || pixel.y >= image.height as f32 { return 0; }
    let x = pixel.x.floor() as usize;
    let y = pixel.y.floor() as usize;
    image.rgba.get((y * image.width as usize + x) * 4 + 3).copied().unwrap_or(0)
}

/// Stage-space hit test of actual Hydra pixels. The transparent parts of a USD
/// image's rectangle never capture a gesture, including after it was transformed.
/// There is deliberately no tolerance/slop: the press must be on nonzero alpha.
pub fn stage_drag_hit(app: &App, point: Vec2) -> Option<SymbolId> {
    let display = app.s.display_list();
    for item in display.items.iter().rev() {
        if item.fill.is_none() || !item.path.contains(point, &item.transform, item.fill_rule) { continue; }
        if item.clip.is_some_and(|clip| !display.clip_contains(clip, point)) { continue; }
        let Some(layer) = app.s.timeline().layer(item.layer) else { continue; };
        if !app.s.selectable(layer.id) { continue; }
        let Some(el) = app.s.elements_on(item.layer).into_iter().find(|el| el.id == item.element) else { return None; };
        let ElementKind::Symbol { symbol, .. } = &el.kind else { return None; };
        let Some(hydra) = app.s.doc.symbol(*symbol).and_then(|sym| sym.usd.as_ref()) else { return None; };
        if hydra.spec_at(app.s.frame).camera.is_empty() {
            let (Some(Paint::Bitmap { matrix, .. }), Some(image)) = (&item.fill, &item.image) else { return None; };
            let alpha = stage_image_alpha(image, matrix, &item.transform, point);
            if alpha != 0 && item.color.apply(anicraft_engine::doc::Rgba::new(1.0, 1.0, 1.0, alpha as f32 / 255.0)).a > 0.0 {
                return Some(*symbol);
            }
        }
        // A transparent pixel is not an object hit. Continue to objects below it.
    }
    None
}

/// Ordinary Stage moves do not change the Hydra render signature: the private
/// embedded image is already a complete raster. Show that image directly while
/// the normal composited tiles wait for the end of the gesture.
pub fn fast_drag_active(app: &App) -> bool {
    if !matches!(app.drag, crate::app::Drag::Move { .. } | crate::app::Drag::SnapMove { .. } | crate::app::Drag::Transform { .. }) {
        return false;
    }
    let chosen = app.s.selected_elements();
    if chosen.len() != 1 { return false; }
    let ElementKind::Symbol { symbol, .. } = &chosen[0].1.kind else { return false; };
    app.s.doc.symbol(*symbol).and_then(|def| def.usd.as_ref()).and_then(|usd| usd.embedded_image.as_ref()).is_some()
}

/// Lightweight GPU preview of the *same* pixels as the USD symbol; this does
/// not introduce an ordinary bitmap resource and does not invoke Hydra.
pub fn paint_fast_drag_preview(app: &mut App, painter: &egui::Painter, origin: egui::Pos2, zoom: f32) {
    let chosen = app.s.selected_elements();
    if chosen.len() != 1 { return; }
    let ElementKind::Symbol { symbol, .. } = &chosen[0].1.kind else { return; };
    let Some(hydra) = app.s.doc.symbol(*symbol).and_then(|def| def.usd.as_ref()) else { return; };
    let generation = hydra.cache_generation;
    let element_id = chosen[0].1.id;
    let display = app.s.display_list();
    let Some(item) = display.items.iter().rev().find(|item| item.element == element_id && item.image.is_some() && item.masks.is_none() && item.clip.is_none() && item.warp.is_none()) else { return; };
    let (Some(Paint::Bitmap { matrix, .. }), Some(image)) = (&item.fill, item.image.as_ref()) else { return; };
    if app.usd_rt.stage_drag_texture.as_ref().is_none_or(|(id, rev, _)| *id != *symbol || *rev != generation) {
        let Some(pixels) = hydra.embedded_image.as_ref().and_then(|bitmap| bitmap.pixels()) else { return; };
        let stride = (pixels.width.max(pixels.height)/1024).max(1) as usize;
        let w = (pixels.width as usize).div_ceil(stride);
        let h = (pixels.height as usize).div_ceil(stride);
        let mut bytes = Vec::with_capacity(w.saturating_mul(h).saturating_mul(4));
        for y in 0..h { for x in 0..w {
            let index = ((y*stride*pixels.width as usize)+(x*stride))*4;
            bytes.extend_from_slice(pixels.rgba.get(index..index+4).unwrap_or(&[0,0,0,0]));
        }}
        let texture = painter.ctx().load_texture(format!("usd-drag-{}-{generation}", symbol.0), ColorImage::from_rgba_unmultiplied([w,h],&bytes), TextureOptions::LINEAR);
        app.usd_rt.stage_drag_texture = Some((*symbol,generation,texture));
    }
    let Some((_, _, texture)) = app.usd_rt.stage_drag_texture.as_ref() else { return; };
    let transform = Affine::translate(origin.x, origin.y).mul(&Affine::scale(zoom, zoom)).mul(&item.transform).mul(matrix);
    let width = image.width as f32;
    let height = image.height as f32;
    let corners = [(0.0,0.0),(width,0.0),(width,height),(0.0,height)];
    let uvs = [(0.0,0.0),(1.0,0.0),(1.0,1.0),(0.0,1.0)];
    let mut mesh = egui::Mesh::with_texture(texture.id());
    for (corner,uv) in corners.into_iter().zip(uvs) {
        let position = transform.apply(Vec2::new(corner.0,corner.1));
        if !position.is_finite() { return; }
        mesh.vertices.push(egui::epaint::Vertex { pos: egui::pos2(position.x,position.y), uv: egui::pos2(uv.0,uv.1), color: egui::Color32::WHITE });
    }
    mesh.indices.extend_from_slice(&[0,1,2,0,2,3]);
    painter.add(egui::Shape::mesh(mesh));
}

/// The renderer's rectangle is only a hit candidate, not a drawable-alpha hit.
/// Prevent a failed modified Hydra drag from falling through to normal symbol move.
pub fn stage_transparent_drag_candidate(app: &App, point: Vec2) -> bool {
    let Some((layer, id)) = app.s.hit_test(point, 0.0) else { return false; };
    let Some(element) = app.s.elements_on(layer).into_iter().find(|element| element.id == id) else { return false; };
    let ElementKind::Symbol { symbol, .. } = &element.kind else { return false; };
    app.s.doc.symbol(*symbol).is_some_and(|definition| definition.usd.is_some()) && stage_drag_hit(app, point).is_none()
}

/// Same camera mutation path as the Hydra dock. Screen-pixel deltas make the
/// gesture independent of stage zoom and preserve slider orbit directions.
pub fn stage_drag_update(app: &mut App, symbol: SymbolId, zoom: bool, delta: egui::Vec2) {
    if delta == egui::Vec2::ZERO { return; }
    let Some(hydra) = app.s.doc.symbol(symbol).and_then(|s| s.usd.as_ref()) else { return; };
    let mut spec = hydra.spec_at(app.s.frame);
    if !spec.camera.is_empty() { return; }
    let keyed = !hydra.view_keys.is_empty();
    if zoom {
        // Left zooms in, right zooms out (larger zoom means a closer view).
        spec.zoom = (spec.zoom * (-f64::from(delta.x) * 0.01).exp()).clamp(0.01, 100.0);
    } else {
        orbit_camera_drag(&mut spec, delta);
    }
    let command = if keyed { "usd.key.set" } else { "usd.set" };
    if app.run(command, json!({"symbol":symbol.0,"at":app.s.frame,"values":serde_json::to_value(&spec).unwrap_or(Value::Null)})).is_some() {
        app.usd_rt.draft = None;
        if app.usd_rt.live { app.usd_rt.pending = Some((symbol, spec, app.s.frame, Instant::now())); }
    }
}

/// Replace the shared source and let Hydra frame the USD world bounds.
/// Do not render, measure alpha, change camera, and render again.
pub fn replace_selected_scene_menu(app: &mut App, ui: &mut Ui) {
    let Some((symbol, _, _)) = selected(app) else { return; };
    if ui.button("Replace USD file…").on_hover_text("Replace the USD, reset camera edits, and render once with Hydra Frame Scene").clicked() {
        ui.close();
        if let Some(path) = crate::platform::file_picker().add_filter("USD", &["usd", "usda", "usdc", "usdz"]).pick_file() {
            if let Err(error) = replace_scene(app, symbol, path) { app.status_err(error); }
        }
    }
}

fn replace_scene(app: &mut App, symbol: SymbolId, path: PathBuf) -> Result<(), String> {
    let source = path.to_string_lossy().into_owned();
    let extension = path.extension().and_then(|ext| ext.to_str()).unwrap_or("").to_ascii_lowercase();
    if !["usd", "usda", "usdc", "usdz"].contains(&extension.as_str()) { return Err("Expected a USD, USDZ, USDA or USDC file".into()); }
    if !path.is_file() { return Err(format!("USD file is not accessible: {}", path.display())); }
    if app.s.doc.symbol(symbol).and_then(|sym| sym.usd.as_ref()).is_none() { return Err("Selected symbol is not a Hydra object".into()); }
    // This command is one document mutation, rather than two merged JSON
    // patches. In particular, it avoids snake_case fields being rejected by
    // UsdHydraSpec's camelCase serde contract (the original WinError path).
    if app.run("usd.replace_scene", json!({"symbol":symbol.0,"scene":source})).is_none() {
        return Err("Could not replace USD source and reset the camera".into());
    }
    let spec = app.s.doc.symbol(symbol).and_then(|sym| sym.usd.as_ref()).ok_or("Hydra symbol lost after replacement")?.spec_at(app.s.frame);
    app.usd_rt.info_source = None;
    app.usd_rt.info = Value::Null;
    app.usd_rt.draft = None;
    app.usd_rt.pending = None;
    // One Hydra request: the helper computes scene bounds for Frame Scene
    // before producing the image. The camera settings are left unchanged
    // afterwards, so the completed render signature remains valid.
    start(app, symbol, spec, "reload")?;
    Ok(())
}

fn spawn_client(helper: &Path, sdk: &Path, plugins: &str) -> Result<Client, String> {
    static NEXT: std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(0);
    let mut folder=None;
    for _ in 0..64 {
        let p=std::env::temp_dir().join(format!("anicraft-hydra-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
        match fs::create_dir(&p) {
            Ok(())=> { folder=Some(p); break },
            Err(e) if e.kind()==std::io::ErrorKind::AlreadyExists=>continue,
            Err(e)=>return Err(e.to_string()),
        }
    }
    let folder=folder.ok_or("cannot create Hydra session directory")?;
    let start=(|| {
        let log=fs::File::create(folder.join("worker.log")).map_err(|e|e.to_string())?;
        let mut path=vec![sdk.join("bin")];
        path.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()));
        let mut usd_paths=vec![sdk.join("bin/usd_plugins")];
        if !plugins.is_empty() { usd_paths.extend(std::env::split_paths(plugins)); }
        let mut cmd=Command::new(helper);
        cmd.arg("--serve").arg(&folder).arg(std::process::id().to_string())
            .env("HFS",sdk)
            .env("PATH",std::env::join_paths(path).map_err(|e|e.to_string())?)
            .env("PXR_PLUGINPATH_NAME",std::env::join_paths(usd_paths).map_err(|e|e.to_string())?)
            .stdin(Stdio::null()).stderr(Stdio::from(log.try_clone().map_err(|e|e.to_string())?)).stdout(Stdio::from(log));
        #[cfg(windows)] { use std::os::windows::process::CommandExt; cmd.creation_flags(0x08000000); }
        cmd.spawn().map_err(|e|e.to_string())
    })();
    match start {
        Ok(process)=>Ok(Client {folder,process,key:(helper.to_owned(),sdk.to_owned(),plugins.into())}),
        Err(e)=> { let _=fs::remove_file(folder.join("worker.log")); let _=fs::remove_dir(&folder); Err(e) },
    }
}
fn run_worker(helper: &Path, sdk: &Path, plugins: &str, request: &Value, cancel: &AtomicBool, client: &mut Option<Client>) -> Result<(Value,Vec<u8>),String> {
    let log_path=last_hydra_log_path(helper);
    // Creating the file truncates the previous attempt. It is never deleted on
    // success, cancellation, worker crash or application shutdown.
    let mut log=begin_last_hydra_log(&log_path,request,sdk,helper)?;
    let operation=request.get("operation").and_then(Value::as_str).unwrap_or("unknown");
    let renderer=request.get("renderer").and_then(Value::as_str).unwrap_or("(automatic)");

    let key=(helper.to_owned(),sdk.to_owned(),plugins.into());
    let reusable=client.as_mut().is_some_and(|c|c.key==key && matches!(c.process.try_wait(),Ok(None)));
    let preparation=if reusable {Ok(())} else {
        *client=None;
        spawn_client(helper,sdk,plugins).map(|new_client| {*client=Some(new_client);})
    };
    let mut log_position=if reusable {
        client.as_ref().and_then(|c|fs::metadata(c.folder.join("worker.log")).ok()).map_or(0,|m|m.len())
    } else {0};
    let first_position=log_position;
    let run=preparation.and_then(|()| {
        let c=client.as_mut().ok_or("Hydra worker unavailable")?;
        let response=c.folder.join("response.json");
        if response.exists() { fs::remove_file(&response).map_err(|e|e.to_string())?; }
        let temp=c.folder.join("request.tmp");
        fs::write(&temp,serde_json::to_vec(request).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
        fs::rename(temp,c.folder.join("request.json")).map_err(|e|e.to_string())?;
        let started=Instant::now();
        let timeout=Duration::from_secs(request.get("timeout").and_then(Value::as_u64).unwrap_or(60).saturating_add(15));
        loop {
            copy_worker_output(c,&mut log,&mut log_position).map_err(|e|format!("Cannot capture Hydra output: {e}"))?;
            if cancel.load(Ordering::Relaxed) { return Err("Hydra cancelled".into()); }
            if started.elapsed()>timeout || log_position.saturating_sub(first_position)>8*1024*1024 { return Err("Hydra timed out or exceeded log limit".into()); }
            if response.exists() { break; }
            if let Some(status)=c.process.try_wait().map_err(|e|e.to_string())? { return Err(format!("hydra-render.exe exited: {status}")); }
            std::thread::sleep(Duration::from_millis(10));
        }
        if fs::metadata(&response).map_err(|e|e.to_string())?.len()>4*1024*1024 { return Err("oversized Hydra response".into()); }
        let info: Value=serde_json::from_slice(&fs::read(response).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
        if info.get("ok").and_then(Value::as_bool)!=Some(true) {
            return Err(info.get("error").and_then(Value::as_str).unwrap_or("Hydra failed").into());
        }
        if request.get("operation").and_then(Value::as_str)!=Some("render") { return Ok((info,Vec::new())); }
        let (w,h)=(request.get("width").and_then(Value::as_u64).unwrap_or(0),request.get("height").and_then(Value::as_u64).unwrap_or(0));
        if w==0 || h==0 || w>8192 || h>8192 || w*h>16_777_216 || info.get("width").and_then(Value::as_u64)!=Some(w) || info.get("height").and_then(Value::as_u64)!=Some(h) { return Err("invalid Hydra frame dimensions".into()); }
        let raw=c.folder.join("pixels.rgba");
        if fs::metadata(&raw).map_err(|e|e.to_string())?.len()!=w*h*4 { return Err("incomplete straight RGBA8 pixels".into()); }
        let pixels=fs::read(raw).map_err(|e|e.to_string())?;
        Ok((info,pixels))
    });
    // Drain the final stderr/stdout even when the helper has already crashed.
    // This must happen BEFORE dropping Client (its transient worker.log is removed).
    if let Some(c)=client.as_ref() {
        if let Err(e)=copy_worker_output(c,&mut log,&mut log_position) {
            let _=writeln!(log,"[Could not read native worker output: {e}]");
        }
    }
    match &run {
        Ok((info,_)) => {let _=writeln!(log,"--- Outcome ---\nSUCCESS: {operation}; delegate: {renderer}; response: {}",info.get("ok").and_then(Value::as_bool).unwrap_or(false));},
        Err(e) => {let _=writeln!(log,"--- Outcome ---\nERROR: {e}");},
    }
    let _=log.flush();
    if run.is_err() {*client=None;}
    run
}
fn start(app: &mut App, symbol: SymbolId, spec: UsdHydraSpec, operation: &str) -> Result<(),String> {
    // Insert > USD may start the first render before the next editor poll.
    if app.usd_rt.active_document!=Some(app.s.object_document_id) {
        if let Some(job)=app.usd_rt.running.take() {job.cancel.store(true,Ordering::Relaxed);}
        app.usd_rt.active_document=Some(app.s.object_document_id);
        app.usd_rt.pending=None;
        app.usd_rt.last_requested.clear();
        app.usd_rt.last_background_symbol=None;
        app.usd_rt.next_playback_render=None;
    }
    spec.validate()?;
    let helper=std::env::current_exe().map_err(|e|e.to_string())?.parent().ok_or("cannot find application folder")?.join("hydra-render.exe");
    if !helper.is_file() { return Err(format!("hydra-render.exe is missing beside AniCraft: {}",helper.display())); }
    if app.usd_rt.sdk.is_empty() {
        app.usd_rt.sdk=std::env::var("ANICRAFT_HYDRA_SDK").unwrap_or_else(|_|"C:/Program Files/Side Effects Software/Houdini 22.0.508".into());
    }
    let sdk=PathBuf::from(&app.usd_rt.sdk);
    let plugins=if app.usd_rt.plugins.is_empty() { std::env::var("ANICRAFT_HYDRA_PLUGIN_PATH").unwrap_or_default() } else { app.usd_rt.plugins.clone() };
    let signature=spec.signature()?;
    let mut request=serde_json::to_value(spec).map_err(|e|e.to_string())?;
    request["operation"]=json!(if operation=="reload" {"render"} else {operation});
    request["reload"]=json!(operation=="reload");
    if let Some(job)=app.usd_rt.running.take() {
        job.cancel.store(true,Ordering::Relaxed);
        if app.usd_rt.last_requested.get(&job.symbol).is_some_and(|sig|sig==&job.signature) {app.usd_rt.last_requested.remove(&job.symbol);}
    }
    if app.usd_rt.worker.is_none() {
        let (sender,receiver)=channel::<Work>();
        let stop=Arc::new(AtomicBool::new(false));
        let stopped=stop.clone();
        std::thread::Builder::new().name("anicraft-hydra-session".into()).spawn(move|| {
            let mut client=None;
            while !stopped.load(Ordering::Relaxed) {
                match receiver.recv_timeout(Duration::from_millis(100)) {
                    Ok(work)=> { let result=if work.cancel.load(Ordering::Relaxed) {Err("cancelled".into())} else {run_worker(&work.helper,&work.sdk,&work.plugins,&work.request,&work.cancel,&mut client)}; let _=work.reply.send(result); },
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout)=>continue,
                    Err(_)=>break,
                }
            }
        }).map_err(|e|e.to_string())?;
        app.usd_rt.worker=Some(Worker {tx:sender,stop});
    }
    let cancel=Arc::new(AtomicBool::new(false));
    let (tx,rx)=channel();
    app.usd_rt.worker.as_ref().ok_or("USD worker unavailable")?.tx.send(Work {helper,sdk,plugins,request,cancel:cancel.clone(),reply:tx}).map_err(|e|e.to_string())?;
    if operation=="render" || operation=="reload" {app.usd_rt.last_requested.insert(symbol,signature.clone());}
    if app.playing {app.usd_rt.next_playback_render=Some(Instant::now()+Duration::from_millis(250));}
    app.usd_rt.running=Some(Job {symbol,signature,document:app.s.path.clone(),document_id:app.s.object_document_id,scene:app.s.scene,frame:app.s.frame,playback:app.playing,cancel,rx});
    app.usd_rt.message="Hydra rendering…".into();
    Ok(())
}

pub fn poll(app: &mut App, ctx: &egui::Context) {
    // A document may be reopened at the same path. Never let background work or
    // a failed-request memo from the previous document leak into this session.
    if app.usd_rt.active_document!=Some(app.s.object_document_id) {
        if let Some(job)=app.usd_rt.running.take() {job.cancel.store(true,Ordering::Relaxed);}
        app.usd_rt.pending=None;
        app.usd_rt.last_requested.clear();
        app.usd_rt.next_playback_render=None;
        app.usd_rt.last_background_symbol=None;
        app.usd_rt.active_document=Some(app.s.object_document_id);
        app.usd_rt.last_selected=None;
        app.usd_rt.info_source=None;
        app.usd_rt.info=Value::Null;
        app.usd_rt.preview=None;
        app.usd_rt.preview_bitmap=None;
    }
    let now_selected=selected(app).map(|(id,_,_)|(app.s.path.clone(),id));
    if now_selected!=app.usd_rt.last_selected {
        if app.usd_rt.camera_gesture_active {app.s.end_gesture();app.usd_rt.camera_gesture_active=false;}
        let has_selected=now_selected.is_some();
        app.usd_rt.last_selected=now_selected;
        if has_selected {app.show_panel(crate::dock::Panel::Hydra);}
        app.usd_rt.preview_bitmap=None;
        app.usd_rt.preview=None;
        // Do not reset the per-symbol request cache: selection is UI state.
        app.usd_rt.info=Value::Null;
        app.usd_rt.info_source=None;
    }
    if let Some(job)=app.usd_rt.running.as_ref() {
        let expected=app.s.doc.symbol(job.symbol).and_then(|s|s.usd.as_ref())
            .and_then(|u|u.spec_at(job.frame).signature().ok());
        if app.s.object_document_id!=job.document_id || app.s.scene!=job.scene || (app.s.frame!=job.frame && !(job.playback && app.playing))
            || expected.as_deref()!=Some(job.signature.as_str()) {
            job.cancel.store(true,Ordering::Relaxed);
        }
        let response=match job.rx.try_recv() {
            Ok(result)=>Some(result),
            Err(std::sync::mpsc::TryRecvError::Empty)=>None,
            Err(_)=>Some(Err("Hydra worker channel closed".into())),
        };
        if let Some(response)=response {
            if let Some(job)=app.usd_rt.running.take() {
                let current=app.s.doc.symbol(job.symbol).and_then(|s|s.usd.as_ref())
                    .and_then(|u|u.spec_at(job.frame).signature().ok());
                if job.cancel.load(Ordering::Relaxed) || app.s.object_document_id!=job.document_id
                    || app.s.scene!=job.scene || app.s.path!=job.document || (app.s.frame!=job.frame && !(job.playback && app.playing))
                    || current.as_deref()!=Some(job.signature.as_str()) {
                    if app.usd_rt.last_requested.get(&job.symbol).is_some_and(|sig|sig==&job.signature) {
                        app.usd_rt.last_requested.remove(&job.symbol);
                    }
                    app.usd_rt.message="Stale/cancelled Hydra result discarded".into();
                } else {
                    match response {
                        Ok((info,pixels)) => {
                            // Inspection metadata belong to the selected object only.
                            // An invisible background job may not overwrite another
                            // selected object's camera list or preview texture.
                            remember_renderer_choices(&mut app.usd_rt.renderer_choices,&info);
                            if selected(app).is_some_and(|(id,_,_)|id==job.symbol) {
                                app.usd_rt.info=info.clone();
                                app.usd_rt.preview_bitmap=None;
                            }
                            if !pixels.is_empty() {
                                let temporary=std::env::temp_dir().join(format!("anicraft-usd-cache-{}-{}.rgba",std::process::id(),job.symbol.0));
                                let result=fs::write(&temporary,pixels).map_err(|e|e.to_string())
                                    .and_then(|_|app.s.execute("usd.cache",&json!({"symbol":job.symbol.0,"at":job.frame,"signature":job.signature,"path":temporary.to_string_lossy()})).map(|_|()).map_err(|e|e.to_string()));
                                let _=fs::remove_file(temporary);
                                // USD cache is installed through Session::execute (a non-history
                                // command). The stage owns a separate tile/render-service cache;
                                // clearing only Session::dl_cache is not sufficient to replace
                                // the previous camera image on the canvas.
                                if result.is_ok() {
                                    app.stage_cache.refresh_embedded_image();
                                }
                                app.usd_rt.message=match result {Ok(())=>"Hydra image updated".into(),Err(e)=>e};
                                ctx.request_repaint();
                            } else {app.usd_rt.message="Hydra scene inspected".into();}
                        },
                        Err(e)=>{
                            app.usd_rt.message=e;
                        },
                    }
                }
            }
        } else {ctx.request_repaint_after(Duration::from_millis(50));}
    }
    // Scan the active scene, not the selection. A USD object must refresh its
    // camera/frame cache even when some other object is selected or no dock is open.
    if app.usd_rt.live && app.usd_rt.running.is_none() && app.usd_rt.pending.is_none()
        && (!app.playing || app.usd_rt.next_playback_render.is_none_or(|at|Instant::now()>=at)) {
        let chosen=selected(app).map(|(id,_,_)|id);
        let mut ids=refresh_order(scene_usd_symbols(&app.s.doc,app.s.scene,app.s.frame),chosen);
        if let Some(last)=app.usd_rt.last_background_symbol
            && let Some(at)=ids.iter().position(|id|*id==last) {
            let len=ids.len();
            ids.rotate_left((at+1)%len);
        }
        for symbol in ids {
            let Some(hydra)=app.s.doc.symbol(symbol).and_then(|s|s.usd.as_ref()) else {continue;};
            let spec=hydra.spec_at(app.s.frame);
            let Ok(signature)=spec.signature() else {continue;};
            if hydra.cached_signature.as_deref()==Some(signature.as_str()) {continue;}
            if app.usd_rt.last_requested.get(&symbol).is_some_and(|last|last==&signature) {continue;}
            app.usd_rt.pending=Some((symbol,spec,app.s.frame,Instant::now()));
            app.usd_rt.last_background_symbol=Some(symbol);
            break;
        }
    }
    if let Some((symbol,spec,frame,at))=app.usd_rt.pending.clone() {
        ctx.request_repaint_after(Duration::from_millis(50));
        if app.usd_rt.running.is_none() && (app.playing || at.elapsed()>=Duration::from_millis(250)) {
            app.usd_rt.pending=None;
            let current=app.s.doc.symbol(symbol).and_then(|s|s.usd.as_ref()).map(|u|u.spec_at(app.s.frame));
            // The target need not be selected; its content and frame must match.
            if frame==app.s.frame && current.as_ref()==Some(&spec) {
                if let Err(e)=start(app,symbol,spec.clone(),"render") {
                    app.usd_rt.last_requested.insert(symbol,spec.signature().unwrap_or_default());
                    app.usd_rt.message=e;
                }
            }
        }
    }
}

/// Keep all camera fields in fixed rows. Nothing in these rows depends on the
/// Hydra worker state or on whether a new image has arrived.
fn camera_fields(ui: &mut Ui, spec: &mut UsdHydraSpec, info: &Value) {
    let free_camera=spec.camera.is_empty();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x=4.0;
        ui.label("Camera");
        egui::ComboBox::from_id_salt("usd_camera").width(126.0).selected_text(if spec.camera.is_empty() {"Free camera"} else {&spec.camera}).show_ui(ui, |ui| {
            ui.selectable_value(&mut spec.camera,String::new(),"Free camera");
            if let Some(cameras)=info.get("cameras").and_then(Value::as_array) {
                for camera in cameras {if let Some(name)=camera.as_str() {ui.selectable_value(&mut spec.camera,name.to_owned(),name);}}
            }
        });
        if ui.add_enabled(free_camera,egui::Checkbox::new(&mut spec.frame_scene,"Frame Scene")).changed() && !spec.frame_scene {
            // Keep the current pose when leaving automatic framing.
            if let Some(distance)=info.get("resolvedDistance").and_then(Value::as_f64) {spec.distance=distance*spec.zoom;}
            if let Some(target)=info.get("resolvedTarget").and_then(Value::as_array) {
                for (i,component) in spec.target.iter_mut().enumerate() {
                    if let Some(value)=target.get(i).and_then(Value::as_f64) {*component=value;}
                }
            }
        }
    });
    let enabled=spec.camera.is_empty() && !spec.frame_scene;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x=4.0;
        ui.label("Distance");
        ui.add_enabled(enabled,crate::numeric_drag::DragValue::new(&mut spec.distance).speed(0.1).range(0.01..=1e9));
        ui.separator();
        ui.label("POI").on_hover_text("Point of interest (camera target)");
        for (label,component) in ["X","Y","Z"].into_iter().zip(spec.target.iter_mut()) {
            ui.label(label);
            ui.add_enabled(enabled,crate::numeric_drag::DragValue::new(component).speed(0.1));
        }
    });
}

// Width shared by the three camera angle controls; the image is fitted into
// the remainder of the dock, never sized from the asynchronously loaded texture.
const CAMERA_RAIL_WIDTH: f32 = 142.0;
const CAMERA_RAIL_GAP: f32 = 6.0;
const CAMERA_MIN_DOCK_WIDTH: f32 = 320.0;
const CAMERA_MAX_IMAGE_HEIGHT: f32 = 340.0;

fn camera_preview_geometry(available: f32, raster_width: u32, raster_height: u32) -> (f32, f32) {
    let dock_width=available.max(CAMERA_MIN_DOCK_WIDTH);
    let aspect=(raster_width.max(1) as f32/raster_height.max(1) as f32).clamp(0.05,20.0);
    let image_width=(dock_width-CAMERA_RAIL_WIDTH-CAMERA_RAIL_GAP).min(CAMERA_MAX_IMAGE_HEIGHT*aspect).max(1.0);
    (image_width,(image_width/aspect).max(1.0))
}

// Hydra stores signed orbit angles in the original camera coordinate convention.
// The View controls expose the opposite sign so that moving Yaw right and
// Pitch up moves the camera in the same direction. The serialized camera
// values, keyframes, and Hydra worker protocol remain unchanged.
fn orbit_ui_angle(internal_angle: f64) -> f64 { -internal_angle }

fn orbit_camera_drag(spec: &mut UsdHydraSpec, delta: egui::Vec2) {
    // Pointer delta is positive right/down. Both axes must match the controls.
    spec.yaw=(spec.yaw-f64::from(delta.x)*0.35).clamp(-360.0,360.0);
    spec.pitch=(spec.pitch+f64::from(delta.y)*0.35).clamp(-90.0,90.0);
}

fn camera_preview(ui: &mut Ui, spec: &mut UsdHydraSpec, preview: Option<&TextureHandle>, width: f32, height: f32) {
    if let Some(texture)=preview {
        let response=ui.add(egui::Image::new((texture.id(),egui::vec2(width,height))).sense(Sense::drag()));
        if response.dragged() && spec.camera.is_empty() {
            let delta=ui.input(|i| i.pointer.delta());
            orbit_camera_drag(spec,delta);
        }
    } else {
        let (rect,_) = ui.allocate_exact_size(egui::vec2(width,height),Sense::hover());
        ui.painter().rect_filled(rect,0.0,egui::Color32::from_gray(30));
        ui.painter().text(rect.center(),egui::Align2::CENTER_CENTER,"Hydra preview (Render to update)",egui::FontId::proportional(12.0),egui::Color32::LIGHT_GRAY);
    }
}

/// One numeric value per slider.  Explicit widths keep the tracks aligned
/// with the preview edges instead of egui's default narrow slider width.
fn camera_horizontal_slider(ui: &mut Ui, value: &mut f64, range: std::ops::RangeInclusive<f64>, label: &str, width: f32, logarithmic: bool, orbit_axis: bool) {
    let mut shown=if orbit_axis {orbit_ui_angle(*value)} else {*value};
    ui.allocate_ui_with_layout(egui::vec2(width,24.0),egui::Layout::left_to_right(egui::Align::Center),|ui| {
        ui.spacing_mut().item_spacing.x=4.0;
        ui.spacing_mut().slider_width=(width-122.0).max(24.0);
        ui.add(egui::Slider::new(&mut shown,range).show_value(false).logarithmic(logarithmic));
        ui.add_sized([70.0,22.0],crate::numeric_drag::DragValue::new(&mut shown).speed(0.1));
        ui.label(label);
    });
    *value=if orbit_axis {orbit_ui_angle(shown)} else {shown};
}
fn camera_horizontal_sliders(ui: &mut Ui, spec: &mut UsdHydraSpec, width: f32) {
    ui.spacing_mut().item_spacing.y=3.0;
    camera_horizontal_slider(ui,&mut spec.yaw,-360.0..=360.0,"Yaw",width,false,true);
    camera_horizontal_slider(ui,&mut spec.zoom,0.01..=100.0,"Zoom ×",width,true,false);
}

/// The actual vertical slider tracks (not merely their enclosing columns)
/// span the entire height of the Hydra image. The label and single numeric
/// input are below each track, outside the image-aligned region.
fn camera_vertical_sliders(ui: &mut Ui, spec: &mut UsdHydraSpec, height: f32) {
    ui.allocate_ui_with_layout(egui::vec2(CAMERA_RAIL_WIDTH,height+44.0),egui::Layout::left_to_right(egui::Align::Min),|ui| {
        ui.spacing_mut().item_spacing.x=3.0;
        for (label,value,range) in [
            ("Pitch",&mut spec.pitch,-90.0..=90.0),
            ("Roll",&mut spec.roll,-180.0..=180.0),
            ("FOV",&mut spec.fov,1.0..=179.0),
        ] {
            let orbit_axis=label=="Pitch";
            let mut shown=if orbit_axis {orbit_ui_angle(*value)} else {*value};
            ui.allocate_ui_with_layout(egui::vec2(44.0,height+44.0),egui::Layout::top_down(egui::Align::Center),|ui| {
                ui.spacing_mut().item_spacing.y=2.0;
                ui.spacing_mut().slider_width=height;
                ui.add_sized([44.0,height],egui::Slider::new(&mut shown,range).vertical().show_value(false));
                ui.add_sized([44.0,16.0],egui::Label::new(label));
                ui.add_sized([44.0,22.0],crate::numeric_drag::DragValue::new(&mut shown).speed(0.1));
            });
            *value=if orbit_axis {orbit_ui_angle(shown)} else {shown};
        }
    });
}

fn renderer_picker(ui: &mut Ui, spec: &mut UsdHydraSpec, choices: &[RendererChoice], max_width: f32) {
    ui.label("Renderer");
    let label=choices.iter().find(|choice|choice.id==spec.renderer)
        .map_or(spec.renderer.as_str(),|choice|choice.label.as_str());
    egui::ComboBox::from_id_salt("usd-renderer-delegate")
        .width(max_width.clamp(56.0,240.0))
        .selected_text(if label.is_empty() {"Choose renderer…"} else {label})
        .show_ui(ui, |ui| {
            for choice in choices {
                if ui.selectable_label(spec.renderer==choice.id,&choice.label).on_hover_text(&choice.id).clicked() {
                    spec.renderer=choice.id.clone();
                    spec.renderer_settings.clear();
                }
            }
            if choices.is_empty() {ui.label("No renderer discovered yet");}
        });
}
fn controls(ui: &mut Ui, spec: &mut UsdHydraSpec, info: &Value, choices: &[RendererChoice], tab: usize, preview: Option<&TextureHandle>) {
    if tab==0 {
        // Renderer and resolution are on one row above all camera controls.
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            let width = ui.available_width();
            renderer_picker(ui, spec, choices, (width - 280.0).max(56.0));
            ui.label("Resolution");
            ui.add_sized([54.0, 20.0], crate::numeric_drag::DragValue::new(&mut spec.width).prefix("W ").range(1..=8192));
            ui.add_sized([54.0, 20.0], crate::numeric_drag::DragValue::new(&mut spec.height).prefix("H ").range(1..=8192));
        });
        camera_fields(ui,spec,info);
        ui.separator();
        let (preview_width,preview_height)=camera_preview_geometry(ui.available_width(),spec.width,spec.height);
        // For unusually narrow docks scroll only this block horizontally; never
        // switch to a different column arrangement at a width threshold.
        egui::ScrollArea::horizontal().id_salt("usd-camera-controls").show(ui,|ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x=CAMERA_RAIL_GAP;
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y=4.0;
                    camera_preview(ui,spec,preview,preview_width,preview_height);
                    ui.add_enabled_ui(spec.camera.is_empty(),|ui|camera_horizontal_sliders(ui,spec,preview_width));
                });
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y=4.0;
                    ui.add_enabled_ui(spec.camera.is_empty(),|ui|camera_vertical_sliders(ui,spec,preview_height));
                    // Time is independent of whether a named camera is selected.
                    // It is part of UsdViewPose and is keyed through the Timeline.
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x=3.0;
                        ui.label("USD Frame");
                        ui.add(crate::numeric_drag::DragValue::new(&mut spec.frame).speed(0.5));
                    });
                });
            });
        });
    } else {
        ui.horizontal(|ui| {ui.label("Scene");ui.text_edit_singleline(&mut spec.scene);});
        ui.horizontal(|ui| {ui.label("Samples");ui.add(crate::numeric_drag::DragValue::new(&mut spec.samples).range(1..=1_048_576));});
        ui.horizontal(|ui| {ui.label("Iterations");ui.add(crate::numeric_drag::DragValue::new(&mut spec.iterations).range(1..=4096));});
        ui.horizontal(|ui| {ui.label("Timeout (s)");ui.add(crate::numeric_drag::DragValue::new(&mut spec.timeout).range(1..=3600));});
        ui.horizontal(|ui| {ui.label("Draw mode");egui::ComboBox::from_id_salt("usd_draw_mode").selected_text(&spec.draw_mode).show_ui(ui,|ui| {for name in ["points","wireframe","wireOnSurface","flat","smooth","geometry","geometryFlat","geometrySmooth"] {ui.selectable_value(&mut spec.draw_mode,name.to_string(),name);} });});
        ui.horizontal(|ui| {ui.label("Cull");egui::ComboBox::from_id_salt("usd_cull").selected_text(&spec.cull_style).show_ui(ui,|ui| {for name in ["none","back","front","backUnlessDoubleSided"] {ui.selectable_value(&mut spec.cull_style,name.to_string(),name);} });});
        ui.checkbox(&mut spec.lighting,"Lighting");ui.checkbox(&mut spec.scene_materials,"Materials");ui.checkbox(&mut spec.scene_lights,"Scene lights");
        ui.checkbox(&mut spec.show_guides,"Guides");ui.checkbox(&mut spec.show_proxy,"Proxy geometry");ui.checkbox(&mut spec.show_render,"Render geometry");
        ui.horizontal(|ui|{ui.label("Detail");ui.add(egui::Slider::new(&mut spec.complexity,1.0..=2.0));});

    }
}

pub fn panel(app: &mut App, ui: &mut Ui) {
    let Some((symbol,stored,signature))=selected(app) else {
        ui.label("Select a USD Hydra object on the stage.");
        ui.horizontal(|ui| {ui.label("USD path");ui.text_edit_singleline(&mut app.usd_rt.source);});
        if ui.button("Choose USD…").clicked() {
            if let Some(path)=crate::platform::file_picker().add_filter("USD", &["usd","usda","usdc","usdz"]).pick_file() {app.usd_rt.source=path.to_string_lossy().into_owned();}
        }
        if ui.button("Create USD object").clicked() {
            let path=app.usd_rt.source.clone();
            if !path.is_empty() {app.run("usd.create",json!({"scene":path}));}
        }
        ui.label(&app.usd_rt.message);
        return;
    };
    // Keep the rendered image as a texture for the dock's View tab. Native Hydra owns only
    // the raster cache; it does not change the symbol's transform or its actual stage image.
    let cached=app.s.doc.symbol(symbol).and_then(|sym|sym.usd.as_ref());
    let bitmap_id=cached.and_then(|usd|usd.embedded_image.as_ref().map(|image|(image.id,usd.cache_generation)));
    if bitmap_id!=app.usd_rt.preview_bitmap {
        app.usd_rt.preview_bitmap=bitmap_id;
        app.usd_rt.preview=cached.and_then(|usd|usd.embedded_image.as_ref()).and_then(|bitmap|bitmap.pixels()).map(|px| {
            // A private USD image is not exposed as a standalone Bitmap in the Library.
            let stride=(px.width.max(px.height)/1024).max(1) as usize;
            let (w,h)=((px.width as usize).div_ceil(stride),(px.height as usize).div_ceil(stride));
            let mut bytes=Vec::with_capacity(w*h*4);
            for y in 0..h {for x in 0..w {let i=((y*stride*px.width as usize)+(x*stride))*4;bytes.extend_from_slice(px.rgba.get(i..i+4).unwrap_or(&[0,0,0,0]));}}
            ui.ctx().load_texture(format!("usd-preview-{}-{}",symbol.0,bitmap_id.map(|(_,generation)|generation).unwrap_or(0)),ColorImage::from_rgba_unmultiplied([w,h],&bytes),TextureOptions::LINEAR)
        });
    }
    let info_key=(symbol,stored.scene.clone(),stored.renderer.clone());
    if app.usd_rt.info_source.as_ref()!=Some(&info_key) && app.usd_rt.running.is_none() && app.usd_rt.pending.is_none() {
        app.usd_rt.info_source=Some(info_key);
        app.usd_rt.info=Value::Null;
        if let Err(e)=start(app,symbol,stored.clone(),"inspect") { app.usd_rt.message=e; }
    }
    let mut spec=app.usd_rt.draft.as_ref().filter(|(id,s,_)|*id==symbol && *s==signature).map(|(_,_,v)|v.clone()).unwrap_or(stored);
    let before=spec.clone();
    let frame=app.s.frame;
    let keys=app.s.doc.symbol(symbol).and_then(|sym|sym.usd.as_ref()).map(|usd|usd.view_keys.clone()).unwrap_or_default();
    let has_keys=!keys.is_empty();
    let mut render=false;let mut reload=false;
    ui.horizontal_wrapped(|ui| {
        ui.selectable_value(&mut app.usd_rt.tab,0,"View");
        ui.selectable_value(&mut app.usd_rt.tab,1,"Scene / Renderer");
        ui.checkbox(&mut app.usd_rt.live,"Upd").on_hover_text("Debounced Hydra render while editing (no new Library bitmaps)");
        if ui.button("Render").clicked(){render=true;}
        if ui.button("Reload").clicked(){reload=true;}
        // Always reserve the Cancel button in the toolbar.  Inserting it beside
        // the Camera label while rendering shifted every preview control.
        if ui.add_enabled(app.usd_rt.running.is_some(),egui::Button::new("Cancel")).clicked() {
            if let Some(job)=app.usd_rt.running.take() {
                job.cancel.store(true,Ordering::Relaxed);
                // Suppress automatic retry for this exact spec; explicit Render can
                // still retry, and a changed camera/frame gets a different signature.
                app.usd_rt.last_requested.insert(job.symbol,job.signature);
            }
            app.usd_rt.pending=None;
            app.usd_rt.message="Hydra render cancelled".into();
        }
    });
    ui.separator();
    controls(ui,&mut spec,&app.usd_rt.info,&app.usd_rt.renderer_choices,app.usd_rt.tab,app.usd_rt.preview.as_ref());
    if app.usd_rt.tab==1 {
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("Replace scene");
            if ui.button("Choose USD…").clicked() {
                if let Some(path)=crate::platform::file_picker().add_filter("USD", &["usd","usda","usdc","usdz"]).pick_file() {
                    spec.scene=path.to_string_lossy().into_owned();spec.camera.clear();spec.excluded_paths.clear();
                }
            }
        });
        ui.collapsing("Renderer settings", |ui|delegate_settings(ui,&mut spec,&app.usd_rt.info));
        scene_tree(ui,&mut spec,&app.usd_rt.info,&mut app.usd_rt.tree_filter,&mut app.usd_rt.collapsed);
        ui.separator();
        ui.label("Native runtime");
        ui.horizontal(|ui|{ui.label("SDK");ui.text_edit_singleline(&mut app.usd_rt.sdk);});
        ui.horizontal(|ui|{ui.label("Additional plugins");ui.text_edit_singleline(&mut app.usd_rt.plugins);});
        ui.label("ANICRAFT_HYDRA_PLUGIN_PATH: semicolon-separated plugin folders on Windows");
    }
    let changed=spec!=before;
    let view_changed=anicraft_engine::doc::usd_hydra::UsdViewPose::from_spec(&spec)!=anicraft_engine::doc::usd_hydra::UsdViewPose::from_spec(&before);
    if changed || render || reload {
        if let Err(e)=spec.validate() {app.usd_rt.message=e;} else if spec.width>8192 || spec.height>8192 {app.usd_rt.message="maximum cached image edge is 8192".into();} else {
            if changed {
                let command=if view_changed && has_keys {"usd.key.set"} else {"usd.set"};
                if changed && ui.input(|i|i.pointer.any_down()) {
                    app.s.begin_gesture("USD Camera/View");
                    app.usd_rt.camera_gesture_active=true;
                }
                if app.run(command,json!({"symbol":symbol.0,"at":frame,"values":serde_json::to_value(&spec).unwrap_or(Value::Null)})).is_none() {
                    app.usd_rt.message="Failed to update USD view settings".into();
                } else if app.usd_rt.live {app.usd_rt.pending=Some((symbol,spec.clone(),app.s.frame,Instant::now()));}
            }
            if render || reload {
                app.usd_rt.pending=None;
                let operation=if reload {"reload"} else {"render"};
                if let Err(e)=start(app,symbol,spec.clone(),operation) {app.usd_rt.message=e;}
            }
        }
    }
    if app.usd_rt.camera_gesture_active && !ui.input(|i|i.pointer.any_down()) {
        app.s.end_gesture();
        app.usd_rt.camera_gesture_active=false;
    }
    app.usd_rt.draft=Some((symbol,spec.signature().unwrap_or_default(),spec));
    ui.separator();
    ui.label(&app.usd_rt.message);
    hydra_log_panel(ui,&mut app.usd_rt.clipboard_status);
}

fn hydra_log_panel(ui: &mut Ui, clipboard_status: &mut String) {
    let Ok(exe)=std::env::current_exe() else {return};
    let path=last_hydra_log_path(&exe);
    ui.collapsing("Last Hydra attempt / error log", |ui| {
        ui.horizontal(|ui| {
            if ui.small_button("Copy path").clicked() {
                *clipboard_status=match copy_to_system_clipboard(&path.to_string_lossy()) {
                    Ok(_)=>"Hydra log path copied to system clipboard".into(),
                    Err(e)=>e,
                };
            }
            ui.add(egui::Label::new(path.display().to_string()).truncate())
                .on_hover_text(path.display().to_string());
        });
        match read_last_hydra_log(&path,64*1024) {
            Ok(report) => {
                if ui.small_button("Copy log").clicked() {
                    *clipboard_status=match full_log_for_clipboard(&path).and_then(|text|copy_to_system_clipboard(&text)) {
                        Ok(characters)=>format!("Complete Hydra log copied ({characters} characters)"),
                        Err(e)=>e,
                    };
                }
                for hint in hydra_problem_hints(&report) {ui.label(hint);}
                let mut display=report;
                ui.add_sized([ui.available_width().max(120.0),160.0],
                    egui::TextEdit::multiline(&mut display).font(egui::TextStyle::Monospace).interactive(false));
            },
            Err(e) => {ui.label(format!("No Hydra log available: {e}"));},
        }
        if !clipboard_status.is_empty() {ui.label(clipboard_status.as_str());}
    });
}

fn scene_tree(ui: &mut Ui, spec: &mut UsdHydraSpec, info: &Value, filter: &mut String, collapsed: &mut std::collections::HashSet<String>) {
    ui.horizontal(|ui| {
        ui.label("USD Tree");
        ui.add(egui::TextEdit::singleline(filter).hint_text("Search USD prims").desired_width(180.0));
        if ui.button("Enable All").clicked() { spec.excluded_paths.clear(); }
    });
    let Some(nodes)=info.get("tree").and_then(Value::as_array) else {ui.label("USD scene hierarchy loads automatically when the object is selected");return;};
    if info.get("treeTruncated").and_then(Value::as_bool)==Some(true) {ui.label("Tree truncated at 20,000 prims");}
    let search=filter.to_lowercase();
    let visible:Vec<_>=nodes.iter().enumerate().filter_map(|(index,node)| {
        let path=node.get("path")?.as_str()?;
        if !search.is_empty() && !path.to_lowercase().contains(&search) {return None;}
        if search.is_empty() && collapsed.iter().any(|x|path.starts_with(&format!("{x}/"))) {return None;}
        Some((index,node,path))
    }).collect();
    egui::ScrollArea::vertical().id_salt("anicraft-usd-tree").max_height(340.0).show_rows(ui,22.0,visible.len(),|ui,range| {
        for index in range {
            let Some((raw,node,path))=visible.get(index) else {continue};
            ui.push_id(raw,|ui| {
                ui.horizontal(|ui| {
                    ui.add_space((path.matches('/').count().saturating_sub(1)*12).min(150) as f32);
                    let has_children=nodes.get(*raw+1).and_then(|n|n.get("path")).and_then(Value::as_str).is_some_and(|p|p.starts_with(&format!("{path}/")));
                    if has_children {
                        if ui.small_button(if collapsed.contains(*path) {"▶"} else {"▼"}).clicked() {
                            if !collapsed.remove(*path) {collapsed.insert((*path).into());}
                        }
                    } else {ui.add_space(22.0);}
                    let inherited=spec.excluded_paths.iter().any(|p|path.starts_with(&format!("{p}/")));
                    let mut on=!inherited && !spec.excluded_paths.iter().any(|p|p.as_str()==*path);
                    let changed=ui.add_enabled(!inherited,egui::Checkbox::new(&mut on,node.get("name").and_then(Value::as_str).unwrap_or(path))).on_hover_text(*path).changed();
                    if changed {
                        spec.excluded_paths.retain(|p|p.as_str()!=*path);
                        if !on {spec.excluded_paths.push((*path).into());}
                    }
                    ui.label(node.get("type").and_then(Value::as_str).unwrap_or(""));
                });
            });
        }
    });
}

fn delegate_settings(ui: &mut Ui, spec: &mut UsdHydraSpec, info: &Value) {
    let Some(settings)=info.get("rendererSettings").and_then(Value::as_array) else {ui.label("USD renderer settings load automatically when the object is selected");return;};
    for setting in settings {
        let Some(key)=setting.get("key").and_then(Value::as_str) else {continue};
        let label=setting.get("label").and_then(Value::as_str).unwrap_or(key);
        let default=setting.get("value").cloned().unwrap_or(Value::Null);
        let mut current=spec.renderer_settings.get(key).cloned().unwrap_or_else(||default.clone());
        let before=current.clone();
        ui.horizontal(|ui| {
            ui.label(label);
            match &mut current {
                Value::Bool(x)=> {ui.checkbox(x,"");},
                Value::Number(x)=> {
                    if let Some(mut n)=x.as_f64() {if ui.add(crate::numeric_drag::DragValue::new(&mut n).speed(0.01)).changed() {if let Some(v)=serde_json::Number::from_f64(n){*x=v;}}}
                },
                Value::String(x)=>{ui.text_edit_singleline(x);},
                _=>{ui.label("Unsupported setting");},
            }
            if ui.small_button("Reset").clicked() {current=default.clone();}
        });
        if current!=before { spec.renderer_settings.insert(key.to_string(),current); }
    }
}

/// Immediately schedule the first image after importing a USD Hydra Object.
pub fn render_selected(app: &mut App) {
    if let Some((symbol,spec,_))=selected(app) {
        if let Err(e)=start(app,symbol,spec,"render") {app.usd_rt.message=e;}
    }
}

#[cfg(test)]
mod camera_layout_tests {
    use super::{camera_preview_geometry,orbit_camera_drag,orbit_ui_angle,UsdHydraSpec,CAMERA_MIN_DOCK_WIDTH,CAMERA_RAIL_GAP,CAMERA_RAIL_WIDTH,CAMERA_MAX_IMAGE_HEIGHT};

    #[test]
    fn hydra_stage_hit_uses_source_alpha_with_affine_and_strict_bounds() {
        use super::{stage_image_alpha, Affine, Vec2, Pixels};
        // Only pixel (1,0) is opaque; (0,0) and the bottom row are transparent.
        let pixels = Pixels { width: 2, height: 2, rgba: vec![0,0,0,0, 0,0,0,255, 0,0,0,0, 0,0,0,0] };
        let image_to_local = Affine::scale(10.0, 10.0);
        let local_to_stage = Affine::translate(50.0, 40.0).mul(&Affine::rotate(std::f32::consts::FRAC_PI_2));
        let stage = |x: f32, y: f32| local_to_stage.apply(image_to_local.apply(Vec2::new(x,y)));
        assert_eq!(stage_image_alpha(&pixels, &image_to_local, &local_to_stage, stage(1.5,0.5)), 255);
        assert_eq!(stage_image_alpha(&pixels, &image_to_local, &local_to_stage, stage(0.5,0.5)), 0);
        assert_eq!(stage_image_alpha(&pixels, &image_to_local, &local_to_stage, stage(1.5,1.5)), 0);
        assert_eq!(stage_image_alpha(&pixels, &image_to_local, &local_to_stage, stage(2.5,0.5)), 0);
        assert_eq!(stage_image_alpha(&pixels, &image_to_local, &Affine::scale(0.0,0.0), stage(1.5,0.5)), 0);
    }

    #[test]
    fn camera_orbit_controls_and_drag_share_the_same_direction() {
        let mut camera=UsdHydraSpec::default();
        let original_yaw=orbit_ui_angle(camera.yaw);
        let original_pitch=orbit_ui_angle(camera.pitch);
        orbit_camera_drag(&mut camera,egui::vec2(18.0,-18.0));
        assert!(orbit_ui_angle(camera.yaw)>original_yaw,"dragging right must move Yaw toward the right slider end");
        assert!(orbit_ui_angle(camera.pitch)>original_pitch,"dragging up must move Pitch toward the upper slider end");
        for value in [-90.0,-30.0,0.0,30.0,90.0] {
            assert_eq!(orbit_ui_angle(orbit_ui_angle(value)),value,"UI conversion must preserve stored camera key values");
        }
    }


    #[test]
    fn preview_and_slider_rail_keep_shared_edges_at_different_dock_widths() {
        for width in [250.0,360.0,420.0,600.0,1200.0] {
            for (rw,rh) in [(1920,1080),(1080,1920),(1024,1024)] {
                let (image_width,image_height)=camera_preview_geometry(width,rw,rh);
                assert!(image_width.is_finite() && image_height.is_finite());
                assert!(image_width>0.0 && image_height>0.0);
                assert!(image_height<=CAMERA_MAX_IMAGE_HEIGHT+0.01);
                assert!(image_width+CAMERA_RAIL_WIDTH+CAMERA_RAIL_GAP<=width.max(CAMERA_MIN_DOCK_WIDTH)+0.01);
                assert!((image_width/image_height-rw as f32/rh as f32).abs()<0.01);
            }
        }
    }

    #[test]
    fn preview_geometry_does_not_depend_on_render_state() {
        let baseline=camera_preview_geometry(590.0,1920,1080);
        assert_eq!(baseline,camera_preview_geometry(590.0,1920,1080));
    }
}

#[cfg(test)]
mod background_refresh_tests {
    use super::{refresh_order, scene_usd_symbols};
    use anicraft_engine::{doc::SymbolId, Session};
    use serde_json::json;

    #[test]
    fn usd_in_current_scene_is_found_without_selection() {
        let mut session=Session::default();
        let result=session.execute("usd.create", &json!({"scene":"background.usda"})).expect("create USD");
        let id=SymbolId(result["symbol"].as_u64().expect("USD symbol ID"));
        session.execute("edit.deselect", &json!({})).expect("deselect USD");
        assert!(session.selected_elements().is_empty());
        assert!(scene_usd_symbols(&session.doc,session.scene,session.frame).contains(&id));
    }

    #[test]
    fn selecting_one_usd_does_not_remove_others_from_background_queue() {
        let mut session=Session::default();
        let first=session.execute("usd.create", &json!({"scene":"first.usda"})).expect("first USD");
        let second=session.execute("usd.create", &json!({"scene":"second.usda"})).expect("second USD");
        let a=SymbolId(first["symbol"].as_u64().expect("first symbol"));
        let b=SymbolId(second["symbol"].as_u64().expect("second symbol"));
        let candidates=scene_usd_symbols(&session.doc,session.scene,session.frame);
        assert!(candidates.contains(&a) && candidates.contains(&b));
        let priority=refresh_order(candidates,Some(b));
        assert_eq!(priority.first(),Some(&b));
        assert!(priority.contains(&a));
    }
}


#[cfg(test)]
mod hydra_diagnostics_tests {
    use super::{begin_last_hydra_log,copy_text_through,full_log_for_clipboard,hydra_problem_hints,last_hydra_log_path,read_last_hydra_log,remember_renderer_choices,RendererChoice};
    use serde_json::json;
    use std::{fs,io::Write,path::Path};

    #[test]
    fn copied_hydra_log_uses_complete_file_not_preview_and_propagates_errors() {
        let dir=std::env::temp_dir().join(format!("anicraft-hydra-clipboard-test-{}-{:?}",std::process::id(),std::thread::current().id()));
        fs::create_dir_all(&dir).expect("test folder");
        let path=dir.join("hydra-last.log");
        let expected=format!("initial diagnostic\n{}\nfinal failure", "X".repeat(70*1024));
        fs::write(&path,&expected).expect("write full log");
        let preview=read_last_hydra_log(&path,64*1024).expect("preview");
        assert!(!preview.contains("initial diagnostic"));
        let complete=full_log_for_clipboard(&path).expect("full log");
        let mut copied=String::new();
        let chars=copy_text_through(&complete,|value| {copied=value.to_owned();Ok(())}).expect("copied");
        assert_eq!(chars,expected.chars().count());
        assert_eq!(copied,expected);
        assert_eq!(copy_text_through("test",|_|Err("clipboard unavailable".into())).unwrap_err(),"clipboard unavailable");
        fs::remove_file(path).expect("remove log");
        fs::remove_dir(dir).expect("remove folder");
    }

    #[test]
    fn xpu_errors_explain_runtime_and_cuda_separately() {
        let hints=hydra_problem_hints("The requested API version [20] is not available. Current ORT version is 1.17.1\nW12014: installed NVIDIA driver supports only CUDA 0.0");
        assert_eq!(hints.len(),2);
        assert!(hints[0].contains("ONNX Runtime"));
        assert!(hints[1].contains("CUDA"));
        assert!(hints[1].contains("CPU"));
        assert!(hints[0].contains("CPU"));
        assert!(hydra_problem_hints("render succeeded").is_empty());
        assert!(hydra_problem_hints("Renderer: HdPrmanRendererPlugin\nRenderMan CPU render succeeded").is_empty());
    }

    #[test]
    fn remembered_delegates_survive_failed_or_incomplete_inspection() {
        let mut saved=Vec::new();
        remember_renderer_choices(&mut saved,&json!({"renderers":[
            {"id":"HdArnoldRendererPlugin","label":"Arnold"},
            {"id":"HdPrmanRendererPlugin","label":"RenderMan"}
        ]}));
        assert_eq!(saved.len(),2);
        remember_renderer_choices(&mut saved,&json!({"ok":false,"error":"delegate crashed"}));
        remember_renderer_choices(&mut saved,&json!({"renderers":[]}));
        assert_eq!(saved[0].label,"Arnold");
        assert_eq!(saved[1].id,"HdPrmanRendererPlugin");
        remember_renderer_choices(&mut saved,&json!({"renderers":[{"id":"Karma","label":"Karma"}]}));
        assert_eq!(saved,[RendererChoice{id:"Karma".into(),label:"Karma".into()}]);
    }

    #[test]
    fn last_attempt_log_is_truncated_and_retained_after_error() {
        let dir=std::env::temp_dir().join(format!("anicraft-hydra-log-test-{}-{:?}",std::process::id(),std::thread::current().id()));
        fs::create_dir_all(&dir).expect("test folder");
        let helper=dir.join("hydra-render.exe");
        let path=last_hydra_log_path(&helper);
        {
            let mut log=begin_last_hydra_log(&path,&json!({"operation":"render","renderer":"Arnold"}),Path::new("C:/SDK"),&helper).expect("first log");
            writeln!(log,"ERROR: previous crash").expect("write first error");
        }
        {
            let mut log=begin_last_hydra_log(&path,&json!({"operation":"render","renderer":"RenderMan"}),Path::new("C:/SDK"),&helper).expect("second log");
            writeln!(log,"ERROR: latest crash").expect("write second error");
        }
        let content=read_last_hydra_log(&path,65536).expect("saved log");
        assert!(content.contains("RenderMan"));
        assert!(content.contains("latest crash"));
        assert!(!content.contains("Arnold"));
        assert!(!content.contains("previous crash"));
        fs::remove_file(&path).expect("remove test log");
        fs::remove_dir(&dir).expect("remove test folder");
    }
}
