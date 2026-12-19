//! Embedded CPython 3.14 host: commands, document objects, menus and metadata.
//! Python accesses the GUI only during callbacks on the owning thread.
use crate::app::App;
use crate::asset_icons::{dedup_roots, find_menu_icon as find_icon, path_identity};
#[cfg(test)]
use crate::asset_icons::icon_asset_roots;
use pyo3::{exceptions::{PyRuntimeError, PyValueError}, prelude::*, types::{PyDict, PyModule}};
use serde_json::{Value, json};
use std::{cell::RefCell, collections::HashMap, ffi::CString, path::{Path, PathBuf}, io::Write, sync::{OnceLock, atomic::{AtomicUsize, Ordering}}};
use serde::Deserialize;
#[path = "python_objects.rs"]
mod objects;
#[path = "python_console.rs"]
mod console_ui;
pub(crate) use console_ui::{autosave as console_autosave, console, console_has_keyboard, finish as console_finish};

scoped_tls_hkt::scoped_thread_local!(static mut GUI_APP: App);

fn with_app<T>(f: impl FnOnce(&mut App) -> PyResult<T>) -> PyResult<T> {
    if !GUI_APP.is_set() {
        return Err(PyRuntimeError::new_err("AniCraft API requires a GUI callback (or an API call is already in progress)"));
    }
    GUI_APP.with(f)
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct ItemOptions {
    icon: String,
    bold: bool,
    italic: bool,
    enabled: Option<bool>,
    color: Option<[u8; 3]>,
    monochrome: bool,
    icon_color: Option<[u8; 4]>,
    separator: bool,
}
#[derive(Clone, Default)]
struct MenuOptions {
    icon: String,
    monochrome: bool,
    icon_color: Option<[u8; 4]>,
}
struct Item {
    id: u64,
    path: Vec<String>,
    label: String,
    callback: Py<PyAny>,
    options: ItemOptions,
}
#[derive(Clone)]
struct ConsoleLine {
    text: String,
    error: bool,
    prompt: bool,
}
#[derive(Default)]
struct Host {
    started: bool,
    paths: Vec<Vec<String>>,
    roots: Vec<(String, String)>,
    menu_options: HashMap<Vec<String>, MenuOptions>,
    items: Vec<Item>,
    next_item_id: u64,
    log: Vec<String>,
    errors: Vec<String>,
    open_console: bool,
    pump: bool,
    output: Vec<ConsoleLine>,
    output_pending: String,
    output_pending_error: bool,
}
thread_local! { static PUMP_CONTEXT: RefCell<Option<egui::Context>> = const { RefCell::new(None) }; }
thread_local! { static HOST: RefCell<Host> = RefCell::new(Host::default()); }
thread_local! { static ICON_CACHE: RefCell<HashMap<PathBuf, Option<IconAsset>>> = RefCell::new(HashMap::new()); }

// Temporary, opt-in diagnostics for the transition from Start Screen to a document.
// The log is opened and closed for each line, so a UI freeze still leaves readable evidence.
static DIAG_PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
static DIAG_FRAMES: AtomicUsize = AtomicUsize::new(0);
static DIAG_LINES: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn trace_document(event: &str) {
    DIAG_FRAMES.store(24, Ordering::Relaxed);
    trace(event);
}

pub(crate) fn trace(event: &str) {
    if DIAG_FRAMES.load(Ordering::Relaxed) == 0 && !event.starts_with("python.start") { return; }
    let Some(path) = DIAG_PATH.get_or_init(|| std::env::var_os("ANICRAFT_DIAG_LOG").filter(|s| !s.is_empty()).map(PathBuf::from)).as_ref() else { return; };
    if DIAG_LINES.fetch_add(1, Ordering::Relaxed) >= 1200 { return; }
    let millis = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{millis} | {:?} | {event}", std::thread::current().id()); // i18n-exempt: English lifecycle trace
    }
}

pub(crate) fn trace_frame_done() {
    if DIAG_FRAMES.load(Ordering::Relaxed) != 0 {
        trace("frame.end");
        DIAG_FRAMES.fetch_sub(1, Ordering::Relaxed);
    }
}

fn host<T>(f: impl FnOnce(&mut Host) -> PyResult<T>) -> PyResult<T> {
    HOST.with(|cell| {
        let mut h = cell.try_borrow_mut().map_err(|_| PyRuntimeError::new_err("Reentrant Python host call"))?; // i18n-exempt: Python API exception
        f(&mut h)
    })
}

fn push_line(h: &mut Host, text: String, error: bool) {
    if h.output.len() >= 2000 { h.output.remove(0); }
    h.output.push(ConsoleLine { text: text.chars().take(16384).collect(), error, prompt: false });
}

fn stream(h: &mut Host, value: &str, error: bool) {
    for part in value.chars().take(65536) {
        if error != h.output_pending_error && !h.output_pending.is_empty() {
            let previous = std::mem::take(&mut h.output_pending);
            let previous_error = h.output_pending_error;
            push_line(h, previous, previous_error);
        }
        h.output_pending_error = error;
        if part == '\n' {
            let line = std::mem::take(&mut h.output_pending);
            push_line(h, line, error);
        } else if part != '\r' {
            h.output_pending.push(part);
            if h.output_pending.len() > 16384 {
                let line = std::mem::take(&mut h.output_pending);
                push_line(h, line, error);
            }
        }
    }
}

fn valid_path(path: &[String]) -> bool {
    !path.is_empty() && path.len() <= 8 && path.iter().all(|p| !p.trim().is_empty() && p.len() <= 128)
}

#[pyfunction]
fn _execute(command: String, params: String) -> PyResult<String> {
    if params.len() > 8 * 1024 * 1024 { return Err(PyValueError::new_err("Request too large")); } // i18n-exempt: Python API exception
    let payload: Value = serde_json::from_str(&params).map_err(|e| PyValueError::new_err(e.to_string()))?;
    with_app(|app| {
        // The legacy engine API retains its current-session semantics, including confirmation
        // on replacement. A successful replacement invalidates existing Document handles.
        let v = app.s.execute(&command, &payload).map_err(|e| PyRuntimeError::new_err(e.to_string()))?;
        if crate::tabs::opens_document(&command) { crate::tabs::api_replaced_active(app); }
        Ok(v.to_string())
    })
}

/// A live, selection-scoped Puppet handle. Never retain an App or Element pointer in Python.
fn puppet_context(app: &App) -> PyResult<Value> {
    use anicraft_engine::doc::{ElementKind, puppet};
    let s = &app.s;
    let selected = s.selected_elements();
    let [(layer, el)] = selected.as_slice() else { return Err(PyRuntimeError::new_err("Select one Puppet instance")); };
    let ElementKind::Symbol { symbol, playback, .. } = &el.kind else { return Err(PyRuntimeError::new_err("Select a Puppet MovieClip")); };
    let frame = playback.puppet_phase.ok_or_else(|| PyRuntimeError::new_err("Select a Puppet phase"))?;
    let sym = s.doc.library.iter().find(|sym| sym.id == *symbol && puppet::ready(sym)).ok_or_else(|| PyRuntimeError::new_err("Puppet definition unavailable"))?;
    let label_layer = puppet::label_layer(&sym.timeline).ok_or_else(|| PyRuntimeError::new_err("Puppet label layer unavailable"))?;
    let phase = puppet::phase(&sym.timeline, frame).ok_or_else(|| PyRuntimeError::new_err("Puppet phase unavailable"))?;
    let scope: Vec<Value> = s.editing.iter().map(|level| json!({"symbol":level.symbol().map(|id|id.0),"instance":level.instance.map(|(l,e)|[l.0,e.0]),"group_frame":if level.symbol().is_none(){Some(level.frame)}else{None}})).collect();
    let identity = json!({"document":s.object_document_id,"scene":s.scene,"scope":scope,"layer":layer.0,"id":el.id.0,"symbol":symbol.0,"label_layer":label_layer.id.0,"phase_frame":frame,"phase":phase.label});
    let rows: Vec<Value> = puppet::phase_controls(phase).iter().filter_map(|c| {
        let (name, default) = puppet::source_value(&s.doc, sym, frame, *c)?;
        let value = playback.puppet_values.iter().rev().find(|v| v.phase == phase.label && v.control == *c).map_or(default, |v| v.value);
        let animated = s.timeline().layer(*layer).and_then(|l| l.keyframe_at(s.frame)).and_then(|k| {
            let m = k.motion.as_ref()?;
            if k.elements.get(m.target_index(&k.elements)?)?.id != el.id { return None; }
            Some(m.puppet_tracks.iter().any(|t| t.symbol == *symbol && t.phase == phase.label && t.control == *c && !t.keys.is_empty()))
        }).unwrap_or(false);
        let choices=match c.field{
            puppet::Field::JointConstraint=>vec![(0_i64,"Free".to_owned()),(1,"Pinned".into()),(2,"Sticky".into())],
            puppet::Field::Custom{kind:3,..}=>puppet::declared_channel(phase,*c).map_or_else(Vec::new,|d|d.choices.into_iter().map(|(n,s)|(i64::from(n),s)).collect()),
            puppet::Field::JointEffector=>{
                let mut items=vec![(0_i64,"None".to_owned())];
                if default<0.0{items.push((-1,"Revert".into()));}
                items.extend(puppet::effector_choices(&s.doc,s.timeline(),s.frame,el.id).into_iter().map(|(id,name)|(id.0 as i64,name)));
                items
            }
            _=>Vec::new(),
        };
        Some(json!({"control":c,"choices":choices,"address":puppet::channel_address(&s.doc,sym,frame,*c),"legacy_address":puppet::legacy_channel_address(sym,*c),"name":name,"property":puppet::declared_channel(phase,*c).map_or_else(||c.field.label(),|d|d.label),"channel_type":match c.field{puppet::Field::Custom{kind:3,..}=>"enum",puppet::Field::Custom{kind:4,..}=>"bool",puppet::Field::Custom{kind:1,..}=>"int",puppet::Field::Custom{kind:2,..}=>"color_component",puppet::Field::Custom{..}=>"float",_=>"number"},"default":default,"value":value,"animated":animated}))
    }).collect();
    let mut clips=Vec::new();
    for l in &sym.timeline.layers {
        let Some((_,elements))=anicraft_engine::doc::evaluate_timeline_layer(&s.doc,&sym.timeline,l.id,frame) else{continue};
        for e in elements.iter() {
            let target=puppet::Target::Element{layer:l.id,id:e.id};
            let Some(child)=puppet::evaluated_child(&s.doc,sym,playback,frame,target) else{continue};
            let ElementKind::Symbol{symbol,playback,..}=&child.kind else{continue};
            let Some(def)=s.doc.symbol(*symbol) else{continue};
            let phases:Vec<_>=puppet::label_layer(&def.timeline).into_iter().flat_map(|l|l.keyframes.iter()).map(|k|json!({"name":k.label,"frame":k.start})).collect();
            clips.push(json!({"name":child.name,"control":puppet::Control{target,field:puppet::Field::ClipFrame},"frame":playback.puppet_phase.unwrap_or(0),"frames":def.timeline.frame_count(),"phases":phases}));
        }
    }
    Ok(json!({"clips":clips,"identity":identity,"name":el.name,"host_frame":s.frame,"source":phase.python_source,"phase_description":phase.description,"symbol_description":sym.description,"child_target":s.puppet_child_target(),"controls":rows}))
}

#[pyfunction]
fn _puppet_context() -> PyResult<String> {
    with_app(|app| Ok(puppet_context(app)?.to_string()))
}

#[pyfunction]
fn _puppet_set_values(identity: String, values: String) -> PyResult<String> {
    if identity.len() > 65536 || values.len() > 8 * 1024 * 1024 { return Err(PyValueError::new_err("Puppet request too large")); }
    let identity: Value = serde_json::from_str(&identity).map_err(|e| PyValueError::new_err(e.to_string()))?;
    let values: Value = serde_json::from_str(&values).map_err(|e| PyValueError::new_err(e.to_string()))?;
    with_app(|app| {
        if puppet_context(app)?["identity"] != identity { return Err(PyRuntimeError::new_err("Puppet handle is no longer the selected instance and phase")); }
        let result = app.s.execute("element.set_puppet_values", &json!({"values":values})).map_err(|e| PyRuntimeError::new_err(e.to_string()))?;
        Ok(result.to_string())
    })
}

#[pyfunction]
fn _metadata(value: Option<String>) -> PyResult<String> {
    with_app(|app| {
        let session = &mut app.s;
        if let Some(data) = value {
            if data.len() > 8 * 1024 * 1024 { return Err(PyValueError::new_err("Metadata too large")); } // i18n-exempt: Python API exception
            let parsed = serde_json::from_str(&data).map_err(|e| PyValueError::new_err(e.to_string()))?;
            session.set_user_metadata(parsed);
        }
        let current = &session.doc.user_metadata;
        Ok(if current.is_null() { "{}".to_owned() } else { current.to_string() })
    })
}

#[pyfunction]
fn _register_menu(path: Vec<String>, before: String) -> PyResult<()> {
    if !GUI_APP.is_set() { return Err(PyRuntimeError::new_err("Menu API requires a GUI callback")); }
    if !valid_path(&path) { return Err(PyValueError::new_err("Invalid menu path")); } // i18n-exempt: Python API exception
    host(|h| {
        if h.paths.len() >= 128 && !h.paths.contains(&path) { return Err(PyValueError::new_err("Menu limit reached")); }
        if !h.paths.contains(&path) { h.paths.push(path.clone()); }
        if path.len() == 1 && !h.roots.iter().any(|(name, _)| name == &path[0]) {
            h.roots.push((path[0].clone(), before));
        }
        Ok(())
    })
}

#[pyfunction]
fn _menu_icon(path: Vec<String>, icon: String, monochrome: bool, icon_color: Option<Vec<u8>>) -> PyResult<()> {
    if !GUI_APP.is_set() { return Err(PyRuntimeError::new_err("Menu API requires a GUI callback")); }
    if !valid_path(&path) { return Err(PyValueError::new_err("Invalid menu path")); } // i18n-exempt: Python API exception
    let color = match icon_color.as_deref() {
        None => None,
        Some([r, g, b, a]) => Some([*r, *g, *b, *a]),
        _ => return Err(PyValueError::new_err("icon_color must be RGB/RGBA")), // i18n-exempt: Python API exception
    };
    host(|h| {
        if !h.paths.contains(&path) { return Err(PyValueError::new_err("Menu not registered")); }
        h.menu_options.insert(path, MenuOptions { icon, monochrome, icon_color: color });
        Ok(())
    })
}

#[pyfunction]
fn _asset_path(name: String) -> PyResult<String> {
    Ok(find_icon(&name).map_or_else(String::new, |p| p.display().to_string()))
}

#[pyfunction]
fn _menu_paths() -> PyResult<Vec<Vec<String>>> {
    if !GUI_APP.is_set() { return Err(PyRuntimeError::new_err("Menu API requires a GUI callback")); }
    host(|h| Ok(h.paths.clone()))
}

#[pyfunction]
fn _add_item(path: Vec<String>, label: String, callback: Py<PyAny>, options: String) -> PyResult<()> {
    if !GUI_APP.is_set() { return Err(PyRuntimeError::new_err("Menu API requires a GUI callback")); }
    if !valid_path(&path) || label.trim().is_empty() || label.len() > 128 {
        return Err(PyValueError::new_err("Invalid menu item")); // i18n-exempt: Python API exception
    }
    let options: ItemOptions = serde_json::from_str(&options).map_err(|e| PyValueError::new_err(e.to_string()))?;
    host(|h| {
        if h.items.len() >= 256 { return Err(PyValueError::new_err("Menu item limit reached")); } // i18n-exempt: Python API exception
        if !h.paths.contains(&path) { h.paths.push(path.clone()); }
        if !h.roots.iter().any(|(name, _)| name == &path[0]) {
            h.roots.push((path[0].clone(), "Help".into())); // i18n-exempt: canonical menu insertion key
        }
        let id = h.next_item_id;
        h.next_item_id += 1;
        h.items.push(Item { id, path, label, callback, options });
        Ok(())
    })
}

#[pyfunction]
fn _edit_menu(operation: String, path: Vec<String>, label: String, enabled: bool) -> PyResult<usize> {
    if !GUI_APP.is_set() { return Err(PyRuntimeError::new_err("Menu API requires a GUI callback")); }
    if !valid_path(&path) { return Err(PyValueError::new_err("Invalid menu path")); }
    // Drop Python callbacks only after releasing the RefCell: destructors may call Python.
    let (count, discarded) = host(|h| {
        if operation == "enabled" {
            let mut count = 0;
            for item in &mut h.items {
                if item.path == path && item.label == label && !item.options.separator {
                    item.options.enabled = Some(enabled);
                    count += 1;
                }
            }
            return Ok((count, Vec::new()));
        }
        if !matches!(operation.as_str(), "remove_item" | "remove_menu") {
            return Err(PyValueError::new_err("Unknown menu operation"));
        }
        let subtree = operation == "remove_menu";
        let (removed, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut h.items).into_iter().partition(|item| {
            if subtree { item.path.starts_with(&path) } else { item.path == path && item.label == label }
        });
        h.items = kept;
        let mut count = removed.len();
        if subtree {
            let n = h.paths.len();
            h.paths.retain(|p| !p.starts_with(&path));
            count += n - h.paths.len();
            h.menu_options.retain(|p, _| !p.starts_with(&path));
            if path.len() == 1 { h.roots.retain(|(name, _)| name != &path[0]); }
        }
        Ok((count, removed))
    })?;
    drop(discarded);
    Ok(count)
}

#[pyfunction]
fn _log(message: String) -> PyResult<()> {
    host(|h| {
        if h.log.len() >= 1000 { h.log.remove(0); }
        h.log.push(message.chars().take(16384).collect());
        stream(h, &(message + "\n"), false);
        Ok(())
    })
}

#[pyfunction]
fn _stream(text: String, error: bool) -> PyResult<()> {
    host(|h| { stream(h, &text, error); Ok(()) })
}

#[pyfunction]
fn _show_log() -> PyResult<()> {
    host(|h| { h.open_console = true; Ok(()) })
}

#[pyfunction]
fn _root_window_handle() -> isize {
    #[cfg(windows)]
    return crate::win_tool_windows::root();
    #[cfg(not(windows))]
    0
}

#[pyfunction]
fn _host_modal_active() -> bool {
    #[cfg(windows)]
    return crate::win_tool_windows::modal_active();
    #[cfg(not(windows))]
    false
}

#[pyfunction]
fn _refresh_owned_tools() {
    #[cfg(windows)]
    crate::win_tool_windows::newly_owned();
}

#[pyfunction]
fn _enable_pump() -> PyResult<()> {
    host(|h| { h.pump = true; Ok(()) })?;
    PUMP_CONTEXT.with(|c| { if let Some(ctx) = c.borrow().as_ref() { ctx.request_repaint(); } });
    Ok(())
}

#[derive(Clone)]
enum IconAsset {
    Png(egui::TextureHandle),
    Svg(Vec<anicraft_engine::geom::Path>),
}

fn load_icon(ctx: &egui::Context, path: &Path) -> Option<IconAsset> {
    // Each UI icon is decoded once. Oversized/invalid resources are ignored.
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() > 2 * 1024 * 1024 { return None; }
    if path.extension().and_then(|v| v.to_str()).is_some_and(|s| s.eq_ignore_ascii_case("png")) {
        let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = decoder.read_info().ok()?;
        let info = reader.info();
        let (w, h) = (info.width as usize, info.height as usize);
        if w == 0 || h == 0 || w > 1024 || h > 1024 { return None; }
        let mut buf = vec![0; reader.output_buffer_size()];
        let output = reader.next_frame(&mut buf).ok()?;
        let raw = &buf[..output.buffer_size()];
        let mut rgba = Vec::with_capacity(w * h * 4);
        match output.color_type {
            png::ColorType::Rgba => rgba.extend_from_slice(raw),
            png::ColorType::Rgb => for pixel in raw.chunks_exact(3) { rgba.extend_from_slice(&[pixel[0], pixel[1], pixel[2], 255]); },
            png::ColorType::Grayscale => for &gray in raw { rgba.extend_from_slice(&[gray, gray, gray, 255]); },
            png::ColorType::GrayscaleAlpha => for px in raw.chunks_exact(2) { rgba.extend_from_slice(&[px[0], px[0], px[0], px[1]]); },
            png::ColorType::Indexed => return None,
        }
        if rgba.len() != w * h * 4 { return None; }
        let image = egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba);
        let tex = ctx.load_texture(format!("anicraft:python-icon:{}", path.display()), image, egui::TextureOptions::LINEAR);
        Some(IconAsset::Png(tex))
    } else {
        let svg = String::from_utf8(bytes).ok()?;
        let paths = crate::icons::parse_svg(&svg);
        (!paths.is_empty() && paths.len() <= 512).then_some(IconAsset::Svg(paths))
    }
}

fn paint_menu_icon(ui: &egui::Ui, button: egui::Rect, icon: &str, monochrome: bool, color: Option<[u8; 4]>, right: bool) {
    let Some(path) = find_icon(icon) else { return; };
    let asset = ICON_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        cache.entry(path.clone()).or_insert_with(|| load_icon(ui.ctx(), &path)).clone()
    });
    let Some(asset) = asset else { return; };
    let side = 16.0f32.min((button.height() - 3.0).max(1.0));
    let left = button.left() + if right { 5.0 } else { 7.0 };
    let rect = egui::Rect::from_min_size(egui::pos2(left, button.center().y - side * 0.5), egui::vec2(side, side));
    let tint = color.map_or_else(|| ui.visuals().text_color(), |[r, g, b, a]| egui::Color32::from_rgba_unmultiplied(r, g, b, a));
    match asset {
        IconAsset::Png(tex) => {
            ui.painter().image(tex.id(), rect, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), if monochrome { tint } else { egui::Color32::WHITE });
        },
        IconAsset::Svg(paths) => {
            use anicraft_engine::geom::Affine;
            let bounds = paths.iter().map(|p| p.bounds()).filter(|b| !b.is_empty()).collect::<Vec<_>>();
            let min_x = bounds.iter().map(|b| b.min.x).fold(f32::INFINITY, f32::min);
            let min_y = bounds.iter().map(|b| b.min.y).fold(f32::INFINITY, f32::min);
            let max_x = bounds.iter().map(|b| b.max.x).fold(f32::NEG_INFINITY, f32::max);
            let max_y = bounds.iter().map(|b| b.max.y).fold(f32::NEG_INFINITY, f32::max);
            let span = (max_x - min_x).max(max_y - min_y);
            if !span.is_finite() || span <= 0.0 { return; }
            let scale = (side - 2.0) / span;
            let ox = rect.center().x - (min_x + max_x) * scale / 2.0;
            let oy = rect.center().y - (min_y + max_y) * scale / 2.0;
            let matrix = Affine::translate(ox, oy).mul(&Affine::scale(scale, scale));
            for p in paths {
                for line in p.flatten(&matrix, 0.25) {
                    let pts: Vec<egui::Pos2> = line.points.iter().map(|v| egui::pos2(v.x, v.y)).collect();
                    if pts.len() > 1 {
                        let stroke = egui::Stroke::new(1.3, tint);
                        if line.closed { ui.painter().add(egui::Shape::closed_line(pts, stroke)); }
                        else { ui.painter().add(egui::Shape::line(pts, stroke)); }
                    }
                }
            }
        }
    }
}

/// Paint a named image from ANICRAFT_ASSETS into a compact toolbar rect.
/// Return false when the name cannot be resolved (the caller paints a bundled icon).
pub(crate) fn paint_named_icon(ui: &egui::Ui, rect: egui::Rect, name: &str) -> bool {
    if find_icon(name).is_none() { return false; }
    paint_menu_icon(ui, rect.expand2(egui::vec2(7.0, 0.0)), name, false, None, false);
    true
}

pub(crate) fn root_label(title: &str, label: &str) -> String {
    let icon = HOST.with(|h| h.borrow().menu_options.get(&vec![title.to_owned()]).map(|o| o.icon.clone()).unwrap_or_default());
    if find_icon(&icon).is_some() {
        // A real image is drawn in the left 16-point gutter by decorate_root.
        format!("        {label}")
    } else if icon.chars().any(|c| !c.is_ascii()) && icon.chars().count() <= 4 {
        format!("{icon}  {label}")
    } else {
        label.to_owned()
    }
}

pub(crate) fn decorate_root(ui: &egui::Ui, response: &egui::Response, title: &str) {
    let opts = HOST.with(|h| h.borrow().menu_options.get(&vec![title.to_owned()]).cloned());
    if let Some(opts) = opts { paint_menu_icon(ui, response.rect, &opts.icon, opts.monochrome, opts.icon_color, true); }
}

// Kept as plain Python to preserve the existing VectorCraft-style setup script.
// Python functions intentionally expose no handles to AniCraft document objects.
// i18n-exempt: embedded Python source, not interface text
const BOOTSTRAP: &str = r#"
import asyncio as _asyncio
import code as _code
import json as _json
import os as _os
import sys as _sys
import traceback as _traceback
import types as _types
import time as _time
from _anicraft import _execute, _metadata, _register_menu, _menu_paths, _menu_icon, _add_item, _asset_path, _log, _show_log, _enable_pump, _stream, _root_window_handle, _host_modal_active, _refresh_owned_tools

m = _types.ModuleType('anicraft')
_loop_instance = None
_tasks = set()
_qt_app = None
_callbacks = []
_external_windows = {}
_external_filter = None
_qt_processing = False
_pump_active = False
_qt_last_native_pump = 0.0
_console_globals = {'__name__':'__anicraft_console__', '__builtins__':__builtins__, 'anicraft':m}
_interactive_console = _code.InteractiveConsole(locals=_console_globals)

class _Writer:
	def __init__(self, origin, error=False):
		self.origin, self.error = origin, error
		self.encoding = 'utf-8'
		return
	def write(self, value):
		text = str(value)
		if text:
			_stream(text, self.error)
		return len(text)
	def flush(self):
		return
	def isatty(self):
		return False

_sys.stdout = _Writer(_sys.stdout)
_sys.stderr = _Writer(_sys.stderr, True)

def execute(command, params=None):
	return _json.loads(_execute(command, _json.dumps(params if params is not None else {}, allow_nan=False)))

async def execute_async(command, params=None):
	return execute(command, params)

def get_metadata():
	return _json.loads(_metadata(None))

def set_metadata(value):
	return _json.loads(_metadata(_json.dumps(value, allow_nan=False)))

def update_metadata(values):
	data = get_metadata()
	if not isinstance(data, dict) or not isinstance(values, dict):
		raise TypeError('Metadata update requires dictionaries')
	data.update(values)
	return set_metadata(data)

def run_steps(name, steps, reset=False):
	steps = list(steps)
	labels = [label for label, callback in steps]
	if len(set(labels)) != len(labels):
		raise ValueError('Step names must be unique')
	data = get_metadata()
	checkpoints = data.setdefault('_scriptCheckpoints', {})
	state = checkpoints.get(name, {}) if not reset else {}
	if state and state.get('steps') != labels:
		raise ValueError('Step list changed; use reset=True')
	state = {'steps': labels, 'completed': state.get('completed', 0), 'status': 'running'}
	checkpoints[name] = state
	set_metadata(data)
	for index in range(state['completed'], len(steps)):
		try:
			steps[index][1]()
		except Exception as error:
			data = get_metadata()
			state.update(status='failed', error=str(error))
			data.setdefault('_scriptCheckpoints', {})[name] = state
			set_metadata(data)
			raise
		state.update(completed=index+1, status='running')
		data = get_metadata()
		data.setdefault('_scriptCheckpoints', {})[name] = state
		set_metadata(data)
	state['status'] = 'completed'
	data = get_metadata()
	data.setdefault('_scriptCheckpoints', {})[name] = state
	set_metadata(data)
	return state

def _path(path):
	parts = path.split('/') if isinstance(path, str) else list(path)
	if not parts or any(not isinstance(p, str) or not p.strip() for p in parts):
		raise ValueError('Menu path must contain nonempty strings')
	return parts

class Menu:
	def __init__(self, path):
		self.path = _path(path)
		return
	def add_item(self, label, callback, *, icon='', bold=False, italic=False, color=None, enabled=True, monochrome=False, icon_color=None):
		if not callable(callback):
			raise TypeError('Menu handler must be callable')
		options = {'icon':icon,'bold':bool(bold),'italic':bool(italic),'color':color,'enabled':bool(enabled),'monochrome':bool(monochrome),'icon_color':_icon_rgba(icon_color)}
		_add_item(self.path, str(label), callback, _json.dumps(options))
		return self
	def add_menu(self, label, *, icon='', monochrome=False, icon_color=None):
		return add_menu(self.path + [label], icon=icon, monochrome=monochrome, icon_color=icon_color)
	def set_icon(self, icon='', *, monochrome=False, icon_color=None):
		_menu_icon(self.path, str(icon), bool(monochrome), _icon_rgba(icon_color))
		return self
	def add_qmenu(self, label, menu, *, icon='', monochrome=False, icon_color=None):
		from PySide6.QtGui import QCursor
		qt_application()
		return self.add_item(label, lambda: menu.popup(QCursor.pos()), icon=icon, monochrome=monochrome, icon_color=icon_color)

def _icon_rgba(value):
	if value is None:
		return None
	value = tuple(value)
	if len(value) not in (3, 4) or any(not isinstance(v, int) or isinstance(v, bool) or not 0 <= v <= 255 for v in value):
		raise ValueError('icon_color must be an RGB/RGBA tuple of integers from 0 to 255')
	return value + (255,) if len(value) == 3 else value

def add_menu(path, before='Help', *, icon='', monochrome=False, icon_color=None):
	parts = _path(path)
	_register_menu(parts, str(before))
	if icon or icon_color is not None:
		_menu_icon(parts, str(icon), bool(monochrome), _icon_rgba(icon_color))
	return Menu(parts)

def asset_icon_path(name):
	return _asset_path(str(name))

def add_qmenu(menu, path=None, before='Help', *, icon='', monochrome=False, icon_color=None):
	from PySide6.QtGui import QCursor
	qt_application()
	result = add_menu(path or menu.title(), before=before, icon=icon, monochrome=monochrome, icon_color=icon_color)
	result.add_item(menu.title(), lambda: menu.popup(QCursor.pos()), icon=icon, monochrome=monochrome, icon_color=icon_color)
	return result

def get_menus():
	return [Menu(path) for path in _menu_paths()]

def find_menu(path):
	parts = _path(path)
	return Menu(parts) if parts in _menu_paths() else None

def log(message):
	_log(str(message))
	return

def show_log():
	_show_log()
	return

def _loop():
	global _loop_instance
	if _loop_instance is None:
		_loop_instance = _asyncio.new_event_loop()
	return _loop_instance

def run(coroutine):
	_enable_pump()
	task = _loop().create_task(coroutine)
	_tasks.add(task)
	task.add_done_callback(_task_done)
	return task

def _task_done(task):
	_tasks.discard(task)
	if not task.cancelled() and task.exception() is not None:
		log(''.join(_traceback.format_exception(task.exception())))
	return

def qt_application():
	global _qt_app
	_enable_pump()
	import PySide6
	from PySide6.QtCore import QCoreApplication
	from PySide6.QtWidgets import QApplication
	plugins = _os.path.join(_os.path.dirname(PySide6.__file__), 'plugins')
	if _os.path.isdir(plugins):
		QCoreApplication.addLibraryPath(plugins)
	_qt_app = QApplication.instance() or QApplication(['AniCraft'])
	_qt_app.setQuitOnLastWindowClosed(False)
	return _qt_app

def qt_callback(callback):
	"""Queue a Qt signal handler for a safe AniCraft host tick."""
	if not callable(callback):
		raise TypeError('qt_callback requires a callable')
	_enable_pump()
	def queued(*args, **kwargs):
		if len(_callbacks) >= 512:
			raise RuntimeError('Qt callback queue is full')
		_callbacks.append((callback, args, kwargs))
		_enable_pump()
		return
	return queued

def _main_window_id():
	"""Find this process' visible AniCraft winit top-level window on Windows."""
	if _sys.platform != 'win32':
		raise NotImplementedError('Native window ownership is currently Windows-only')
	hwnd = _root_window_handle()
	if hwnd:
		return hwnd
	import ctypes
	from ctypes import wintypes
	import os
	u32 = ctypes.WinDLL('user32', use_last_error=True)
	u32.GetWindowTextW.argtypes = (wintypes.HWND, wintypes.LPWSTR, ctypes.c_int)
	u32.GetWindowTextLengthW.argtypes = (wintypes.HWND,)
	u32.GetWindowTextLengthW.restype = ctypes.c_int
	u32.GetWindowThreadProcessId.argtypes = (wintypes.HWND, ctypes.POINTER(wintypes.DWORD))
	u32.GetWindowThreadProcessId.restype = wintypes.DWORD
	u32.IsWindowVisible.argtypes = (wintypes.HWND,)
	u32.IsWindowVisible.restype = wintypes.BOOL
	u32.GetWindow.argtypes = (wintypes.HWND, ctypes.c_uint)
	u32.GetWindow.restype = wintypes.HWND
	results = []
	visitor_type = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
	@visitor_type
	def visitor(hwnd, lparam):
		pid = wintypes.DWORD()
		if u32.GetWindowThreadProcessId(hwnd, ctypes.byref(pid)) and pid.value == os.getpid() and u32.IsWindowVisible(hwnd) and not u32.GetWindow(hwnd, 4):
			n = u32.GetWindowTextLengthW(hwnd)
			if 0 < n < 1024:
				buf = ctypes.create_unicode_buffer(n + 1)
				u32.GetWindowTextW(hwnd, buf, n + 1)
				if 'anicraft' in buf.value.lower():
					class_name = ctypes.create_unicode_buffer(256)
					u32.GetClassNameW(hwnd, class_name, 256)
					if not class_name.value.lower().startswith('qt'):
						results.append((int(hwnd), buf.value))
		return True
	u32.EnumWindows.argtypes = (visitor_type, wintypes.LPARAM)
	u32.EnumWindows.restype = wintypes.BOOL
	u32.GetClassNameW.argtypes = (wintypes.HWND, wintypes.LPWSTR, ctypes.c_int)
	u32.EnumWindows(visitor, 0)
	if not results:
		raise RuntimeError('AniCraft main window not found')
	return next((hwnd for hwnd, title in results if title == 'AniCraft'), results[0][0])

def _existing_window_id(widget):
	# winId() can create a new HWND, including during a Hide/Close event.
	# Only inspect an already native top-level widget; never create one here.
	if not widget.isWindow() or widget.windowHandle() is None:
		return 0
	return int(widget.effectiveWinId() or 0)

def _native_window_owner(winid, owner, *, expected_owner=None, allow_missing=False):
	import ctypes
	from ctypes import wintypes
	u32 = ctypes.WinDLL('user32', use_last_error=True)
	u32.GetWindowThreadProcessId.argtypes = (wintypes.HWND, ctypes.POINTER(wintypes.DWORD))
	u32.GetWindowThreadProcessId.restype = wintypes.DWORD
	def local_window(hwnd):
		pid = wintypes.DWORD()
		return bool(hwnd and u32.GetWindowThreadProcessId(hwnd, ctypes.byref(pid)) and pid.value == _os.getpid())
	if not local_window(winid) or (owner and not local_window(owner)):
		if allow_missing:
			return None
		raise ValueError('Expected live windows belonging to the AniCraft process')
	u32.GetWindow.argtypes = (wintypes.HWND, ctypes.c_uint)
	u32.GetWindow.restype = wintypes.HWND
	current = int(u32.GetWindow(winid, 4) or 0)  # GW_OWNER
	if current == owner or (expected_owner is not None and current != expected_owner):
		return current
	setter = u32.SetWindowLongPtrW if ctypes.sizeof(ctypes.c_void_p) == 8 else u32.SetWindowLongW
	setter.argtypes = (wintypes.HWND, ctypes.c_int, ctypes.c_ssize_t)
	setter.restype = ctypes.c_ssize_t
	ctypes.set_last_error(0)
	previous = setter(winid, -8, owner)
	error = ctypes.get_last_error()
	if previous == 0 and error:
		# The HWND may disappear between inspection and the native call.
		if allow_missing and error == 1400:  # ERROR_INVALID_WINDOW_HANDLE
			return None
		raise ctypes.WinError(error)
	if owner and owner == _root_window_handle():
		_refresh_owned_tools()
	return previous

def _track_external_window(widget, owner):
	"""Detach owned Qt windows on Close/Hide, preserving native close semantics."""
	global _external_filter
	from PySide6.QtCore import QObject, QEvent
	from PySide6.QtWidgets import QApplication
	if _external_filter is None:
		class _OwnerFilter(QObject):
			def eventFilter(self, watched, event):
				# Win32 temporarily hides owned windows while an AniCraft modal is
				# visible. That is not a user Close or a request to detach ownership.
				if event.type() == QEvent.Type.Hide and (_host_modal_active() or event.spontaneous()):
					return False
				if event.type() in (QEvent.Type.Close, QEvent.Type.Hide):
					entry = _external_windows.get(id(watched))
					if entry is not None:
						try:
							hwnd = _existing_window_id(watched)
							if hwnd:
								_native_window_owner(hwnd, 0, expected_owner=entry[1], allow_missing=True)
						except OSError as error:
							log(f'Cannot detach Qt tool window: {error}')
				return False
				return
		_external_filter = _OwnerFilter(QApplication.instance())
	key = id(widget)
	if key not in _external_windows:
		widget.installEventFilter(_external_filter)
		widget.destroyed.connect(lambda *_: _external_windows.pop(key, None))
	_external_windows[key] = (widget, owner)
	return

def _sync_external_windows():
	if not _external_windows:
		return
	from shiboken6 import isValid
	for key, (window, owner) in tuple(_external_windows.items()):
		if not isValid(window):
			_external_windows.pop(key, None)
		elif window.isVisible():
			hwnd = _existing_window_id(window)
			if hwnd:
				_native_window_owner(hwnd, owner, allow_missing=True)
	return

def parent_external_window_to_main(winid):
	"""Set AniCraft as the Win32 owner of an external PySide6 top-level window."""
	import ctypes
	from ctypes import wintypes
	import os
	winid = int(winid)
	owner = _main_window_id()
	if not winid or winid == owner:
		raise ValueError('Expected a separate top-level window')
	u32 = ctypes.WinDLL('user32', use_last_error=True)
	u32.GetWindowThreadProcessId.argtypes = (wintypes.HWND, ctypes.POINTER(wintypes.DWORD))
	u32.GetWindowThreadProcessId.restype = wintypes.DWORD
	p = wintypes.DWORD()
	if not u32.GetWindowThreadProcessId(winid, ctypes.byref(p)) or p.value != os.getpid():
		raise ValueError('Window does not belong to AniCraft process')
	getter = u32.GetWindowLongPtrW if ctypes.sizeof(ctypes.c_void_p) == 8 else u32.GetWindowLongW
	getter.argtypes = (wintypes.HWND, ctypes.c_int)
	getter.restype = ctypes.c_ssize_t
	if getter(winid, -16) & 0x40000000:
		raise ValueError('Expected a top-level window, not a child widget')
	_native_window_owner(winid, owner)
	if 'PySide6.QtWidgets' in _sys.modules:
		from PySide6.QtWidgets import QApplication
		widget = next((w for w in QApplication.topLevelWidgets() if _existing_window_id(w) == winid), None)
		if widget is not None:
			_track_external_window(widget, owner)
			_enable_pump()
	return

def _pump():
	global _qt_processing, _qt_last_native_pump, _pump_active
	if _pump_active:
		return 16
	_pump_active = True
	try:
		queued, _callbacks[:] = _callbacks[:], []
		for callback, args, kwargs in queued:
			try:
				value = callback(*args, **kwargs)
				if _asyncio.iscoroutine(value):
					run(value)
			except Exception:
				log(_traceback.format_exc())
		if _loop_instance is not None and not _loop_instance.is_closed() and not _loop_instance.is_running():
			_loop_instance.call_soon(_loop_instance.stop)
			_loop_instance.run_forever()
		if _qt_app is not None:
			from PySide6.QtCore import QCoreApplication, QEvent, QEventLoop
			if _sys.platform == 'win32':
				# winit owns Win32 message dispatch. Pumping native Qt messages here
				# can reenter winit during window move/resize and stall the host.
				# Keep the nested native pass off by default; explicit opt-in only.
				# Posted events and deferred deletion are handled below in either mode.
				enabled = _os.environ.get('ANICRAFT_QT_NATIVE_EVENTS', '0').strip().lower() in ('1', 'true', 'on', 'yes')
				now = _time.monotonic()
				if enabled and _external_windows and not _qt_processing and now - _qt_last_native_pump >= 0.05:
					_qt_processing = True
					_qt_last_native_pump = now
					try:
						_qt_app.processEvents(QEventLoop.ProcessEventsFlag.AllEvents, 1)
					finally:
						_qt_processing = False
				QCoreApplication.sendPostedEvents(None, 0)
			else:
				_qt_app.processEvents(QEventLoop.ProcessEventsFlag.AllEvents, 2)
			QCoreApplication.sendPostedEvents(None, QEvent.Type.DeferredDelete)
			if _sys.platform == 'win32' and _external_windows:
				_sync_external_windows()
	finally:
		_pump_active = False
	# No periodic host repaint when Python has no work. Qt still needs
	# servicing for posted events, timers and deferred deletion.
	delays = []
	if _callbacks:
		delays.append(0)
	if _loop_instance is not None and not _loop_instance.is_closed():
		if _loop_instance._ready:
			delays.append(0)
		else:
			when = min((h.when() for h in _loop_instance._scheduled if not h.cancelled()), default=None)
			if when is not None:
				delays.append(max(1, int((when - _loop_instance.time()) * 1000)))
			if _tasks:
				# Pending I/O may complete before the next timer.
				delays.append(50)
	if _qt_app is not None:
		delays.append(33 if any(w.isVisible() for w in _qt_app.topLevelWidgets()) else 100)
	return min(delays) if delays else None

def _console_push(line):
	"""Submit one physical line and return whether another line is required."""
	return bool(_interactive_console.push(line))

def _console_run(source):
	"""Execute an entire editor buffer (or its exact selection) in the existing session."""
	_interactive_console.resetbuffer()
	try:
		# Preserve REPL displayhook for a single expression, but compile suites as
		# one file so indentation, blank lines and multiple statements work normally.
		try:
			compiled = compile(source, '<anicraft-console>', 'eval')
		except SyntaxError:
			compiled = compile(source, '<anicraft-console>', 'exec')
			_interactive_console.runcode(compiled)
		else:
			_sys.displayhook(eval(compiled, _console_globals, _console_globals))
	except BaseException:
		_traceback.print_exc()
	return

def _console_reset():
	"""Cancel an unfinished compound statement without destroying session globals."""
	_interactive_console.resetbuffer()
	return

for key in ('execute', 'execute_async', 'get_metadata', 'set_metadata', 'update_metadata', 'run_steps', 'Menu', 'add_menu', 'get_menus', 'find_menu', 'log', 'show_log', 'run', 'qt_application', 'qt_callback', 'parent_external_window_to_main', 'asset_icon_path', 'add_qmenu'):
	setattr(m, key, globals()[key])
m._pump = _pump
m._console_push = _console_push
m._console_run = _console_run
m._console_reset = _console_reset
m.version = '0.2'
_sys.modules['anicraft'] = m
_console_globals['anicraft'] = m
"#;

fn with_session<T>(app: &mut App, f: impl FnOnce() -> T) -> T {
    // No App state is moved out, and no reference survives the callback.
    GUI_APP.set(app, f)
}

fn unique_setup_files(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut seen = std::collections::HashSet::new();
    roots.iter().map(|root| root.join("userSetup.py"))
        .filter(|path| path.is_file() && seen.insert(path_identity(path))).collect()
}

fn split_script_roots(value: &std::ffi::OsStr) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for entry in value.to_string_lossy().split(';') {
        let entry = entry.trim().trim_matches('"');
        if entry.is_empty() { continue; }
        let path = PathBuf::from(entry);
        if !roots.contains(&path) { roots.push(path); }
    }
    dedup_roots(roots)
}

fn script_roots() -> Vec<PathBuf> {
    let mut candidates = std::env::var_os("ANICRAFT_SCRIPTS_DIR")
        .map(|value| split_script_roots(&value)).unwrap_or_default();
    let mut fallback = Vec::new();
    if let Ok(cwd) = std::env::current_dir() { fallback.push(cwd.join("scripts")); }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            fallback.push(parent.join("scripts"));
            if let Some(root) = parent.parent().and_then(|p| p.parent()) {
                fallback.push(root.join("scripts"));
            }
        }
    }
    candidates.extend(fallback);
    dedup_roots(candidates)
}

fn scripts_dir() -> PathBuf {
    let candidates = script_roots();
    candidates.iter().find(|p| p.join("userSetup.py").is_file()).cloned()
        .or_else(|| candidates.iter().find(|p| p.is_dir()).cloned())
        .unwrap_or_else(|| PathBuf::from("scripts"))
}

#[cfg(test)]
mod script_roots_tests {
    use super::*;

    #[test]
    fn semicolon_paths_trim_quotes_deduplicate_and_keep_priority() {
        let roots = split_script_roots(std::ffi::OsStr::new(r#" C:\first ; "D:\second" ; ; C:\first "#));
        assert_eq!(roots, vec![PathBuf::from(r"C:\first"), PathBuf::from(r"D:\second")]);
    }

    #[test]
    fn discovers_all_unique_startup_files_in_priority_order() {
        let base = std::env::temp_dir().join(format!("ac-python-paths-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let first = base.join("first");
        let second = base.join("second");
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        std::fs::write(first.join("userSetup.py"), "pass").unwrap();
        std::fs::write(second.join("userSetup.py"), "pass").unwrap();
        let files = unique_setup_files(&[first.clone(), second.clone(), first.join("."), second]);
        assert_eq!(files, vec![first.join("userSetup.py"), base.join("second/userSetup.py")]);
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn assets_home_precedes_custom_semicolon_list() {
        let roots = icon_asset_roots(Some(PathBuf::from("application/assets")),
            Some(std::ffi::OsStr::new("custom;second;custom")));
        assert_eq!(roots, vec![PathBuf::from("application/assets"), PathBuf::from("custom"), PathBuf::from("second")]);
    }
}

fn python_error(err: PyErr, py: Python<'_>) {
    let message = err.to_string();
    HOST.with(|h| h.borrow_mut().errors.push(message));
    err.print(py);
}

fn start(app: &mut App) {
    if HOST.with(|h| h.borrow().started) { return; }
    trace("python.start.begin");
    HOST.with(|h| h.borrow_mut().started = true);
    with_session(app, || {
        Python::attach(|py| {
            let result: PyResult<()> = (|| {
                let native = PyModule::new(py, "_anicraft")?;
                native.add_function(wrap_pyfunction!(_execute, &native)?)?;
                native.add_function(wrap_pyfunction!(_metadata, &native)?)?;
                native.add_function(wrap_pyfunction!(_puppet_context, &native)?)?;
                native.add_function(wrap_pyfunction!(_puppet_set_values, &native)?)?;
                native.add_function(wrap_pyfunction!(_register_menu, &native)?)?;
                native.add_function(wrap_pyfunction!(_menu_paths, &native)?)?;
                native.add_function(wrap_pyfunction!(_menu_icon, &native)?)?;
                native.add_function(wrap_pyfunction!(_asset_path, &native)?)?;
                native.add_function(wrap_pyfunction!(_add_item, &native)?)?;
                native.add_function(wrap_pyfunction!(_edit_menu, &native)?)?;
                native.add_function(wrap_pyfunction!(objects::_object_api, &native)?)?;
                native.add_function(wrap_pyfunction!(_log, &native)?)?;
                native.add_function(wrap_pyfunction!(_stream, &native)?)?;
                native.add_function(wrap_pyfunction!(_show_log, &native)?)?;
                native.add_function(wrap_pyfunction!(_enable_pump, &native)?)?;
                native.add_function(wrap_pyfunction!(_root_window_handle, &native)?)?;
                native.add_function(wrap_pyfunction!(_host_modal_active, &native)?)?;
                native.add_function(wrap_pyfunction!(_refresh_owned_tools, &native)?)?;
                let sys = py.import("sys")?;
                sys.getattr("modules")?.set_item("_anicraft", native)?;
                let code = CString::new(format!("{BOOTSTRAP}\n{}", include_str!("python_objects.py"))).map_err(|e| PyRuntimeError::new_err(e.to_string()))?;
                py.run(code.as_c_str(), None, None)?;
                let roots = script_roots();
                let python_path = sys.getattr("path")?;
                // Prepend in reverse to preserve caller-specified search priority.
                for root in roots.iter().rev().filter(|root| root.is_dir()) {
                    python_path.call_method1("insert", (0, root.to_string_lossy().as_ref()))?;
                }
                let files = unique_setup_files(&roots);
                HOST.with(|h| stream(&mut h.borrow_mut(), &format!("AniCraft Python 3.14 · startup scripts: {}\n", files.len()), false)); // i18n-exempt: English Python console output
                let globals = PyDict::new(py);
                globals.set_item("__name__", "__main__")?;
                for file in &files {
                    let result: PyResult<()> = (|| {
                        let source = std::fs::read_to_string(file).map_err(|e| PyRuntimeError::new_err(e.to_string()))?;
                        let code = CString::new(source).map_err(|e| PyRuntimeError::new_err(e.to_string()))?;
                        globals.set_item("__file__", file.to_string_lossy().as_ref())?;
                        py.run(code.as_c_str(), Some(&globals), Some(&globals))
                    })();
                    match result {
                        Ok(()) => HOST.with(|h| stream(&mut h.borrow_mut(), &format!("Loaded {}\n", file.display()), false)),
                        Err(err) => {
                            HOST.with(|h| stream(&mut h.borrow_mut(), &format!("Startup failed in {}: {}\n", file.display(), err), true));
                            python_error(err, py);
                        }
                    }
                }
                Ok(())
            })();
            if let Err(err) = result { python_error(err, py); }
        });
    });
    trace("python.start.end");
}

/// Explicitly approved Puppet UI action, in the same interpreter and GUI session as the console.
pub(crate) fn frame_python_job(source: &str, wrap: f32) -> egui::text::LayoutJob {
    console_ui::python_job(source, wrap, crate::theme::T.dark)
}

pub(crate) fn run_puppet_action(app: &mut App, source: &str) {
    start(app);
    console_ui::run_source(app, source);
}

/// Run a named builtin or function from the current phase module, only after UI approval.
pub(crate) fn call_puppet_action(app: &mut App, name: &str, source: &str) {
    start(app);
    let failure = with_session(app, || Python::attach(|py| {
        let result = py.import("anicraft").and_then(|m| m.getattr("_call_puppet")?.call1((name, source)).map(|_| ()));
        match result {
            Ok(()) => None,
            Err(err) => { let message = err.to_string(); python_error(err, py); Some(message) }
        }
    }));
    if let Some(message) = failure { app.status_err(format!("Puppet Python: {message}")); }
}

/// Only a GUI edit reaches this dispatcher. Errors and non-boolean results fail closed.
pub(crate) fn validate_puppet_change(app: &mut App, events: &Value, pending_controls: &Value) -> bool {
    let mut expected = match puppet_context(app) {
        Ok(context) => context,
        Err(err) => { app.status_err(format!("Puppet Python: {err}")); return false; }
    };
    expected["pending_controls"] = pending_controls.clone();
    let source = expected["source"].as_str().unwrap_or_default().to_owned();
    start(app);
    let result = with_session(app, || Python::attach(|py| {
        let result = py.import("anicraft").and_then(|m| m.getattr("_validate_puppet_change")?
            .call1((source.as_str(), expected.to_string(), events.to_string()))?.extract::<bool>());
        match result {
            Ok(allowed) => Ok(allowed),
            Err(err) => { let message = err.to_string(); python_error(err, py); Err(message) }
        }
    }));
    match result {
        Ok(true) => true,
        Ok(false) => { app.status_err("Puppet: value rejected by python:onChange"); false }
        Err(message) => { app.status_err(format!("Puppet Python: {message}")); false }
    }
}

pub(crate) fn tick(app: &mut App, ctx: &egui::Context) {
    PUMP_CONTEXT.with(|c| *c.borrow_mut() = Some(ctx.clone()));
    trace("python.tick.begin");
    start(app);
    trace("python.tick.after_start");
    let show = HOST.with(|h| std::mem::take(&mut h.borrow_mut().open_console));
    if show {
        app.dock.show(crate::dock::Panel::PythonConsole);
        app.dock_changed();
    }
    if !HOST.with(|h| h.borrow().pump) { trace("python.tick.no_pump"); return; }
    crate::freeze_diag::mark(crate::freeze_diag::Phase::PythonPump);
    let delay = with_session(app, || Python::attach(|py| {
        let result: PyResult<Option<u64>> = (|| {
            let sys = py.import("sys")?;
            let api = sys.getattr("modules")?.get_item("anicraft")?;
            api.getattr("_pump")?.call0()?.extract()
        })();
        match result { Ok(delay) => delay, Err(err) => { python_error(err, py); Some(100) } }
    }));
    trace("python.tick.after_pump");
    if let Some(ms) = delay {
        ctx.request_repaint_after(std::time::Duration::from_millis(ms));
    } else {
        HOST.with(|h| h.borrow_mut().pump = false);
    }
}

pub(crate) fn info() -> Value {
    HOST.with(|h| {
        let h = h.borrow();
        json!({"python":"3.14","started":h.started,"script":scripts_dir().join("userSetup.py").display().to_string(),
            "scripts":unique_setup_files(&script_roots()).iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),"errors":h.errors,"log":h.log})
    })
}

fn child_menus(path: &[String], registered: &[Vec<String>]) -> Vec<String> {
    let mut children = Vec::new();
    for entry in registered {
        if entry.len() > path.len() && entry.starts_with(path) && !children.contains(&entry[path.len()]) {
            children.push(entry[path.len()].clone());
        }
    }
    children
}

/// (title, insert-before title), in registration order.
pub(crate) fn roots() -> Vec<(String, String)> {
    HOST.with(|h| h.borrow().roots.clone())
}

fn call_item(app: &mut App, id: u64) {
    with_session(app, || Python::attach(|py| {
        let callback = HOST.with(|h| h.borrow().items.iter().find(|item| item.id == id).map(|item| item.callback.clone_ref(py)));
        if let Some(callback) = callback {
            if let Err(err) = callback.call0(py) { python_error(err, py); }
        }
    }));
}

fn draw_items(app: &mut App, ui: &mut egui::Ui, path: &[String]) {
    let (children, entries, decorations) = HOST.with(|h| {
        let h = h.borrow();
        let children = child_menus(path, &h.paths);
        let entries = h.items.iter().filter(|i| i.path == path)
            .map(|i| (i.id, i.label.clone(), i.options.clone())).collect::<Vec<_>>();
        (children, entries, h.menu_options.clone())
    });
    for child in children {
        let mut nested = path.to_vec();
        nested.push(child.clone());
        let opts = decorations.get(&nested).cloned().unwrap_or_default();
        let decorated = if opts.icon.chars().any(|c| !c.is_ascii()) && opts.icon.chars().count() <= 4 && find_icon(&opts.icon).is_none() {
            format!("{}  {child}", opts.icon)
        } else { format!("      {child}") };
        let response = ui.menu_button(decorated, |ui| draw_items(app, ui, &nested));
        if !opts.icon.is_empty() { paint_menu_icon(ui, response.response.rect, &opts.icon, opts.monochrome, opts.icon_color, false); }
    }
    for (id, label, options) in entries {
        if options.separator { ui.separator(); continue; }
        let shown = if options.icon.chars().any(|c| !c.is_ascii()) && options.icon.chars().count() <= 4 && find_icon(&options.icon).is_none() {
            format!("{}  {label}", options.icon)
        } else { format!("      {label}") };
        let mut text = egui::RichText::new(shown);
        if options.bold { text = text.strong(); }
        if options.italic { text = text.italics(); }
        if let Some([r, g, b]) = options.color { text = text.color(egui::Color32::from_rgb(r, g, b)); }
        let response = ui.add_enabled(options.enabled.unwrap_or(true), egui::Button::new(text));
        if !options.icon.is_empty() { paint_menu_icon(ui, response.rect, &options.icon, options.monochrome, options.icon_color, false); }
        if response.clicked() {
            call_item(app, id);
            ui.close();
        }
    }
}

pub(crate) fn menu_contents(app: &mut App, ui: &mut egui::Ui, title: &str) {
    let root = vec![title.to_string()];
    draw_items(app, ui, &root);
}

