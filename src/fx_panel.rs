//! Non-modal editor for the selected local layer's ordered FX stack.
//! Assignments are document data and go through the undoable layer.set_properties command.
//! Assigned packages execute on GPU stage tiles; the document owns their parameters.

use crate::app::App;
use crate::gpu_fx::{self, FxPackage, ParamKind, Parameter};
use crate::theme::{text, Type};
use anicraft_engine::doc::{LayerFx, MAX_LAYER_FX, COMPOSECRAFT_CONTEXT_PARAM, validate_composecraft_context};
use egui;
use serde_json::{Value, json};
use std::collections::{BTreeSet, VecDeque};
use web_time::Instant;

/// Bounded in-memory diagnostic history. Rendering threads never touch egui: the
/// Stage receives their completed FrameImage and reports it here on the UI thread.
#[derive(Default)]
pub struct FxDiagnostics {
    pub open: bool,
    entries: VecDeque<String>,
    started: Option<Instant>,
    last_stage_signature: Option<String>,
    errors: usize,
    capture_paused: bool,
    copy_status: String,
}

impl FxDiagnostics {
    const LIMIT: usize = 300;

    fn append(&mut self, severity: &str, message: impl AsRef<str>) {
        let start = *self.started.get_or_insert_with(Instant::now);
        let elapsed = start.elapsed().as_secs_f64();
        if self.entries.len() == Self::LIMIT { self.entries.pop_front(); }
        self.entries.push_back(format!("[+{elapsed:09.3}s] {severity} {}", message.as_ref())); // i18n-exempt: English diagnostic report for bug reports
        if severity == "ERROR" { self.errors = self.errors.saturating_add(1); }
    }

    pub fn capturing_stage(&self) -> bool { !self.capture_paused }
    pub fn event(&mut self, message: impl AsRef<str>) { self.append("EVENT", message); }
    pub fn error(&mut self, message: impl AsRef<str>) { self.append("ERROR", message); }

    /// One summary per scene/frame/document-revision/result. A frame may consist
    /// of many tiles: logging them all would drown the actual failure.
    pub fn stage(&mut self, revision: u64, scene: usize, frame: u32, layers: &str, image: &anicraft_engine::render_service::FrameImage) {
        if self.capture_paused { return; }
        let problem = image.error.as_deref().or_else(|| image.fallback.as_deref().filter(|why| why.starts_with("ComposeCraft FX error:")));
        let status = if problem.is_some() { "ERROR" } else { "OK" };
        let reason = problem.unwrap_or("embedded CPU graph finished"); // i18n-exempt: English diagnostic report for bug reports
        let signature = format!("{revision}:{scene}:{frame}:{layers}:{status}:{reason}");
        if self.last_stage_signature.as_deref() == Some(signature.as_str()) { return; }
        self.last_stage_signature = Some(signature);
        let (sampled, nonzero_alpha, nonzero_rgb) = sample_rgba8(&image.rgba_premul);
        let message = format!("Stage scene={} frame={} picture_key={} FX=[{}] tile={}x{} time={:.2}ms renderer={} result={} sampled_rgba8={} alpha_nonzero={} rgb_nonzero={} native_gpu={} fallback={} error={}", // i18n-exempt: English diagnostic report for bug reports
            scene + 1, frame + 1, revision, layers, image.width, image.height, image.ms,
            if image.gpu { "GPU" } else { "CPU" }, status, sampled, nonzero_alpha, nonzero_rgb, image.native.is_some(),
            image.fallback.as_deref().unwrap_or("none"), image.error.as_deref().unwrap_or("none"));
        self.append(status, message);
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.last_stage_signature = None;
        self.errors = 0;
        self.started = None;
    }

    fn report(&self) -> String {
        let revision = crate::app::displayed_revision().map_or_else(String::new, |revision| format!("AniCraft revision label: {revision}\n")); // i18n-exempt: English diagnostic report for bug reports
        format!("{revision}Embedded craft-compositor runtime: {}\n{}\n{}", crate::app::CRAFT_COMPOSITOR_REVISION, compositor_pool_status(), self.entries.iter().cloned().collect::<Vec<_>>().join("\n")) // i18n-exempt: English diagnostic report for bug reports
    }
}

fn compositor_pool_status() -> String {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let stats = anicraft_engine::render::composecraft_scheduler_stats();
        format!("ROI pool: active={} / {} peak={} in-flight={} reserved={} bytes; CORE-R18 embedded default=4", stats.active, stats.capacity, stats.peak, stats.in_flight, stats.reserved_pixel_bytes) // i18n-exempt: English diagnostic report for bug reports
    }
    #[cfg(target_arch = "wasm32")]
    { "ROI pool: native runtime unavailable".to_owned() } // i18n-exempt: English diagnostic report for bug reports
}

/// A deterministic, bounded sample rather than an O(whole-frame) scan per tile.
fn sample_rgba8(data: &[u8]) -> (usize, usize, usize) {
    let pixels = data.len() / 4;
    if pixels == 0 { return (0, 0, 0); }
    let stride = (pixels / 1024).max(1);
    let mut sampled = 0;
    let mut alpha = 0;
    let mut rgb = 0;
    for index in (0..pixels).step_by(stride).take(1024) {
        let p = &data[index * 4..index * 4 + 4];
        sampled += 1;
        alpha += usize::from(p[3] != 0);
        rgb += usize::from(p[..3].iter().any(|v| *v != 0));
    }
    (sampled, alpha, rgb)
}

#[derive(Default)]
pub struct FxPanel {
    pub open: bool,
    pub diagnostics: FxDiagnostics,
    packages: Vec<FxPackage>,
    errors: Vec<String>,
    selected_package: String,
    loaded: bool,
    /// UI-only state keyed by (layer ID, FX instance ID); never stored in the document.
    collapsed: BTreeSet<(u64, u64)>,
    selected: BTreeSet<(u64, u64)>,
    clipboard: Vec<LayerFx>,
    #[cfg(not(target_arch = "wasm32"))]
    editors: crate::composecraft_fx::Editors,
}

impl FxPanel {
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn shutdown_editors(&mut self) { self.editors.shutdown(); }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn has_active_editors(&self) -> bool { self.editors.has_active() }

    fn refresh(&mut self) {
        let (packages, errors) = gpu_fx::scan();
        self.packages = packages;
        self.errors = errors;
        if !self.packages.iter().any(|p| p.manifest.id == self.selected_package) {
            self.selected_package = self.packages.first().map_or(String::new(), |p| p.manifest.id.clone());
        }
        self.loaded = true;
    }
}

pub fn open(app: &mut App) {
    app.fx_panel.open = true;
    if !app.fx_panel.loaded { app.fx_panel.refresh(); }
}

#[derive(Clone, Copy)]
enum RowAction { Up, Down, Remove }

// Bundled packages are application UI. Third-party package names remain author data.
fn package_label(manifest: &gpu_fx::FxManifest) -> &str {
    match manifest.id.as_str() {
        "anicraft.builtin.blur" => tr!("Blur"),
        "anicraft.builtin.curve_correct" => tr!("Curve Correct"),
        "anicraft.builtin.environment_mapping" => tr!("Environment Mapping"),
        "anicraft.builtin.shadow" => tr!("Shadow"),
        "anicraft.builtin.tint" => tr!("Tint"),
        "anicraft.example.tint" => tr!("Tint Example (template only)"),
        _ => &manifest.name,
    }
}

fn add_fx(stack: &mut Vec<LayerFx>, package: &FxPackage) -> bool {
	if stack.len() >= MAX_LAYER_FX { return false; }
	let id = stack.iter().map(|entry| entry.instance_id).max().unwrap_or(0).saturating_add(1);
	if id == 0 || stack.iter().any(|entry| entry.instance_id == id) { return false; }
	let parameters = package.manifest.parameters.iter().map(|p| (p.name.clone(), p.default.clone())).collect();
	stack.push(LayerFx { instance_id: id, package: package.manifest.id.clone(), enabled: true, parameters });
	true
}

fn parameter(ui: &mut egui::Ui, entry: &mut LayerFx, descriptor: &Parameter, bitmaps: &[(u64, String)]) -> bool {
    if matches!(descriptor.kind, ParamKind::Texture) {
        let item = entry.parameters.entry(descriptor.name.clone()).or_insert_with(|| descriptor.default.clone());
        let mut path = item.as_str().unwrap_or_default().to_owned();
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.label(&descriptor.name);
            #[cfg(not(target_arch = "wasm32"))]
            if ui.small_button("…").on_hover_text(tr!("Choose environment image file")).clicked() {
                if let Some(chosen) = crate::platform::native_file_dialog(|| crate::platform::file_picker().add_filter(tr!("Images"), &["png", "jpg", "jpeg", "bmp", "tif", "tiff", "exr"]).pick_file()) {
                    path = chosen.to_string_lossy().into_owned(); changed = true;
                }
            }
            if !bitmaps.is_empty() {
                egui::ComboBox::from_id_salt(("fx_bitmap", entry.instance_id, &descriptor.name)).selected_text(tr!("Bitmap"))
                    .width(75.0).show_ui(ui, |ui| {
                        for (id, label) in bitmaps { changed |= ui.selectable_value(&mut path, format!("bitmap:{id}"), label).changed(); }
                    });
            }
            let width = ui.available_width().max(90.0);
            changed |= ui.add(egui::TextEdit::singleline(&mut path).desired_width(width).hint_text(tr!("File path or bitmap:<id>"))).changed();
        });
        if changed { *item = Value::String(path); }
        return changed;
    }
    let item = entry.parameters.entry(descriptor.name.clone()).or_insert_with(|| descriptor.default.clone());
    let mut changed = false;
    ui.horizontal(|ui| {
        if !matches!(descriptor.kind, ParamKind::Spline) { ui.label(&descriptor.name); }
        match descriptor.kind {
            ParamKind::Float => {
                let mut n = item.as_f64().unwrap_or_else(|| descriptor.default.as_f64().unwrap_or(0.0));
                let drag = crate::numeric_drag::DragValue::new(&mut n).speed(if descriptor.name == "amount" { 0.005 } else { 0.05 });
                let drag = match descriptor.name.as_str() {
                    "amount" => drag.range(0.0..=1.0),
                    "width" => drag.range(0.0..=100000.0),
                    "angle" => drag.range(-180.0..=180.0),
                    _ => drag,
                };
                if ui.add(drag).changed() {
                    if let Some(value) = serde_json::Number::from_f64(n) { *item = Value::Number(value); changed = true; }
                }
            }
            ParamKind::Color => {
                let mut rgba = [1.0f32; 4];
                if let Some(a) = item.as_array() {
                    for (i, value) in a.iter().take(4).enumerate() { rgba[i] = value.as_f64().unwrap_or(1.0).clamp(0.0, 1.0) as f32; }
                }
                let mut rgba8 = rgba.map(|n| (n.clamp(0.0, 1.0) * 255.0).round() as u8);
                if crate::colour::button_alpha(ui, &mut rgba8).on_hover_text(tr!("Edit FX color and alpha")).changed() {
                    rgba = rgba8.map(|n| f32::from(n) / 255.0);
                    *item = json!(rgba);
                    changed = true;
                }
            }
            ParamKind::Enum => {
                let mut current = item.as_str().unwrap_or_default().to_string();
                egui::ComboBox::from_id_salt(("fx_enum", entry.instance_id, &descriptor.name))
                    .selected_text(&current)
                    .show_ui(ui, |ui| {
                        for option in &descriptor.options { changed |= ui.selectable_value(&mut current, option.clone(), option).changed(); }
                    });
                if changed { *item = Value::String(current); }
            }
            ParamKind::Spline => { /* Edited below with the full curve widget. */ }
            ParamKind::Texture => {
                let mut path = item.as_str().unwrap_or_default().to_string();
                changed |= ui.add(egui::TextEdit::singleline(&mut path).hint_text("File path or bitmap:<id>").desired_width(205.0)).changed();
                #[cfg(not(target_arch = "wasm32"))]
                if ui.small_button("…").on_hover_text(tr!("Select PNG, JPEG, BMP, TIFF or EXR")).clicked() {
                    if let Some(chosen) = crate::platform::native_file_dialog(|| crate::platform::file_picker().add_filter(tr!("Images"), &["png", "jpg", "jpeg", "bmp", "tif", "tiff", "exr"]).pick_file()) {
                        path = chosen.to_string_lossy().into_owned();
                        changed = true;
                    }
                }
                if !bitmaps.is_empty() {
                    egui::ComboBox::from_id_salt(("fx_bitmap", entry.instance_id, &descriptor.name))
                        .selected_text(tr!("Bitmap Symbol"))
                        .show_ui(ui, |ui| {
                            for &(id, ref label) in bitmaps {
                                changed |= ui.selectable_value(&mut path, format!("bitmap:{id}"), label).changed();
                            }
                        });
                }
                if changed { *item = Value::String(path); }
            }
        }
    });
    if matches!(descriptor.kind, ParamKind::Spline) {
        changed |= crate::fx_spline::edit(ui, entry.instance_id, &descriptor.name, item, &descriptor.default);
    }
    changed
}

pub fn show_diagnostics(app: &mut App, ctx: &egui::Context) {
    if !app.fx_panel.diagnostics.open { return; }
    let mut reset_renderer = false;
    let renderer_status = app.stage_cache.service.as_ref().map(|s| s.diagnostics()).unwrap_or_else(|| "Stage renderer not started".into());
    let log = &mut app.fx_panel.diagnostics;
    let mut open = log.open;
    crate::windows::new(ctx, tr!("Render Diagnostics").to_string())
        .id(egui::Id::unique("anicraft_composecraft_fx_diagnostics"))
        .open(&mut open)
        .resizable(true)
        .default_size([790.0, 410.0])
        .show(ctx, |ui| {
            let mut copy = None;
            let mut copy_all = false;
            ui.horizontal(|ui| {
                if let Some(revision) = crate::app::displayed_revision() {
                    ui.label(tr!("Revision: {revision}", revision = revision));
                    ui.separator();
                }
                ui.label(tr!("{count} entries / {errors} errors", count = log.entries.len(), errors = log.errors));
                let mut capture = !log.capture_paused;
                if ui.checkbox(&mut capture, tr!("Capture Stage")).changed() { log.capture_paused = !capture; }
                if ui.small_button(tr!("Copy all")).clicked() { copy_all = true; }
                if ui.small_button(tr!("Clear")).clicked() { log.clear(); }
            });
            ui.horizontal(|ui| {
                if ui.small_button("Reset Renderer").clicked() { reset_renderer = true; }
                if ui.small_button("Copy renderer status").clicked() { copy = Some(renderer_status.clone()); }
            });
            if !log.copy_status.is_empty() { ui.label(&log.copy_status); }
            ui.add(egui::Label::new(text(Type::Path, renderer_status.as_str())).wrap());
            ui.label(text(Type::Path, compositor_pool_status()));
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
            ui.separator();
            let id = ui.make_persistent_id("render_diagnostics_text");
            let active = ui.memory(|m| m.has_focus(id)) ||
                (ui.ctx().viewport_id() != egui::ViewportId::ROOT && ui.input(|i| i.focused));
            crate::text_clipboard::prepare_text_keys(ui, id, true);
            let shortcut = active && ui.input_mut(|i| {
                let is_copy = |e: &egui::Event| match e {
                    egui::Event::Copy => true,
                    egui::Event::Key { key, physical_key, modifiers, pressed: true, .. } =>
                        (modifiers.command || modifiers.ctrl) && !modifiers.alt &&
                        physical_key.unwrap_or(*key) == egui::Key::C,
                    _ => false,
                };
                let pressed = i.raw.events.iter().chain(i.events.iter()).any(is_copy);
                i.events.retain(|e| !is_copy(e));
                pressed
            });
            let body = log.entries.iter().map(String::as_str).collect::<Vec<_>>().join("\n");
            egui::ScrollArea::vertical().id_salt("composecraft_fx_diagnostics_scroll").auto_shrink([false, false]).show(ui, |ui| {
                let mut view = body.as_str();
                let output = egui::TextEdit::multiline(&mut view).id(id).font(egui::TextStyle::Monospace)
                    .desired_width(f32::INFINITY).show(ui);
                if shortcut && let Some(range) = output.cursor_range {
                    let a = range.primary.index.0;
                    let b = range.secondary.index.0;
                    if a != b { copy = Some(body.chars().skip(a.min(b)).take(a.abs_diff(b)).collect()); }
                }
            });
            if copy_all || (shortcut && copy.is_none()) {
                copy = Some(format!("{renderer_status}\n{}", log.report()));
            }
            if let Some(value) = copy {
                ui.ctx().copy_text(value.clone());
                #[cfg(not(target_arch = "wasm32"))]
                {
                    log.copy_status = match arboard::Clipboard::new().and_then(|mut clipboard| clipboard.set_text(value)) {
                        Ok(()) => "Copied".into(),
                        Err(error) => format!("Clipboard error: {error}"),
                    };
                }
            }
        });
    log.open = open;
    if reset_renderer {
        app.stage_cache.reset_renderer();
        ctx.request_repaint();
    }
}

pub fn poll(app: &mut App, ctx: &egui::Context) {
    #[cfg(target_arch = "wasm32")]
    let _ = (app, ctx);
    #[cfg(not(target_arch = "wasm32"))]
    {
        let previous_message = app.fx_panel.editors.message.clone();
        let previous_error = app.fx_panel.editors.message_is_error;
        let changes = app.fx_panel.editors.poll();
        let next_message = app.fx_panel.editors.message.clone();
        if (next_message != previous_message || previous_error != app.fx_panel.editors.message_is_error) && !next_message.is_empty() {
            if app.fx_panel.editors.message_is_error {
                app.fx_panel.diagnostics.error(&next_message);
            } else { app.fx_panel.diagnostics.event(&next_message); }
        }
        for change in changes {
            if app.s.path != change.document { continue; }
            let valid = app.s.doc.scenes.get(change.scene).and_then(|_| app.s.doc.timeline(change.scene).layer(anicraft_engine::doc::LayerId(change.layer))).is_some_and(|layer| layer.fx_stack.iter().any(|fx| fx.instance_id == change.instance && fx.package == anicraft_engine::doc::COMPOSECRAFT_FX_PACKAGE));
            if valid {
                let node_count = change.script.pointer("/graph/nodes").and_then(Value::as_array).map_or(0, Vec::len);
                let mut params = json!({ "scene": change.scene, "layer": change.layer, "fx": change.instance, "script": change.script });
                if let Some(fields) = change.context_fields { params["context"] = fields; }
                if app.run("layer.fx.script.set", params).is_some_and(|result| result.get("applied").and_then(Value::as_bool) == Some(true)) {
                    app.fx_panel.diagnostics.event(format!("Editor sync applied: scene={} layer={} FX={} nodes={}", change.scene + 1, change.layer, change.instance, node_count)); // i18n-exempt: English diagnostic report for bug reports
                } else {
                    let reason = app.status.as_ref().map(|status| status.text.as_str()).unwrap_or("unknown error");
                    app.fx_panel.diagnostics.error(format!("Editor sync rejected: scene={} layer={} FX={}: {reason}", change.scene + 1, change.layer, change.instance)); // i18n-exempt: English diagnostic report for bug reports
                }
            } else {
                app.fx_panel.diagnostics.error(format!("Editor sync ignored: scene={} layer={} FX={} is no longer present", change.scene + 1, change.layer, change.instance)); // i18n-exempt: English diagnostic report for bug reports
            }
        }
        // Apply incoming graph changes before checking the source snapshot revision.
        for message in app.fx_panel.editors.refresh_rasters(&app.s.doc, app.s.state, app.s.frame, &app.s.path) {
            if message.contains("failed") { app.fx_panel.diagnostics.error(message); } else { app.fx_panel.diagnostics.event(message); }
        }
        if app.fx_panel.editors.has_active() { ctx.request_repaint_after(std::time::Duration::from_millis(100)); }
    }
}

/// Invalid or unfinished text is UI-only. The document owns only applied JSON.
fn edit_context(ui: &mut egui::Ui, entry: &mut LayerFx, draft_id: egui::Id) -> bool {
    let stored = entry.parameters.get(COMPOSECRAFT_CONTEXT_PARAM).cloned().unwrap_or_else(|| json!({}));
    let original = serde_json::to_string_pretty(&stored).unwrap_or_else(|_| "{}".into());
    let (mut baseline, mut draft) = ui.ctx().data_mut(|data| data.get_temp::<(String, String)>(draft_id))
        .filter(|(baseline, _)| baseline == &original).unwrap_or_else(|| (original.clone(), original.clone()));
    ui.label(tr!("Context (JSON object)"));
    ui.small(tr!("frame and time are supplied by AniCraft."));
    ui.add(egui::TextEdit::multiline(&mut draft).id(draft_id.with("editor")).code_editor().desired_rows(4).desired_width(f32::INFINITY));
    let parsed = serde_json::from_str::<Value>(&draft).map_err(|error| error.to_string())
        .and_then(|value| { validate_composecraft_context(&value)?; Ok(value) });
    let mut changed = false;
    ui.horizontal(|ui| {
        if ui.add_enabled(parsed.as_ref().is_ok_and(|value| value != &stored), egui::Button::new(tr!("Apply"))).clicked() {
            if let Ok(value) = &parsed {
                entry.parameters.insert(COMPOSECRAFT_CONTEXT_PARAM.into(), value.clone());
                baseline = serde_json::to_string_pretty(value).unwrap_or_default();
                draft.clone_from(&baseline);
                changed = true;
            }
        }
        if ui.add_enabled(draft != baseline, egui::Button::new(tr!("Revert"))).clicked() {
            draft.clone_from(&baseline);
        }
    });
    if let Err(error) = parsed { ui.colored_label(egui::Color32::LIGHT_RED, error); }
    ui.ctx().data_mut(|data| data.insert_temp(draft_id, (baseline, draft)));
    changed
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    if !app.fx_panel.open { return; }
    if app.reference_scene.is_some() {
        let mut open = app.fx_panel.open;
        crate::windows::new(ctx, tr!("Referenced Scene FX"))
            .id(egui::Id::unique("anicraft_reference_fx_overrides"))
            .open(&mut open).resizable(true).default_width(520.0)
            .show(ctx, |ui| crate::reference_scene_view::overrides_body(app, ui));
        app.fx_panel.open = open;
        return;
    }
    // Armature sublayers contain joint data only; they never own an FX stack.
    if app.s.timeline().layer(app.s.layer).is_some_and(|l| l.kind == anicraft_engine::doc::LayerKind::Armature) {
        app.fx_panel.open = false;
        return;
    }
    let bitmaps: Vec<(u64, String)> = app.s.doc.bitmaps.iter().map(|bitmap| (bitmap.id.0, bitmap.name.clone())).collect();
    let preview_enabled = app.preview_fx;
    let gpu_state = app.stage_cache.gpu.state();
    let drawn_on_gpu = app.stage_cache.drawn_by.as_ref().is_some_and(|(gpu, _)| *gpu);
    let fallback_reason = app.stage_cache.drawn_by.as_ref().and_then(|(_, why)| why.clone());
    let is_reference = app.reference_scene.is_some();
    let layer_id = app.s.layer;
    let scene_id = app.s.scene;
    let document_id = app.tabs.active_id();
    let doc_path = app.s.path.clone();
    let stage_size = (app.s.doc.stage.width, app.s.doc.stage.height);
    let current = if is_reference { None } else { app.s.timeline().layer(layer_id) };
    let (layer_name, mut stack) = current.map_or((String::new(), Vec::new()), |l| (l.name.clone(), l.fx_stack.clone()));
    let mut changed = false;
    let mut edit_request: Option<(u64, Value)> = None;
    let mut open = app.fx_panel.open;
    let panel = &mut app.fx_panel;
    if !panel.loaded { panel.refresh(); }

    crate::windows::new(ctx, tr!("Layer FX"))
        .id(egui::Id::unique("anicraft_layer_fx_panel"))
        .open(&mut open)
        .resizable(true)
        .collapsible(true)
        .default_pos(egui::pos2(190.0, 110.0))
        .default_width(520.0)
        .show(ctx, |ui| {
            ui.set_min_width(320.0);
            if !preview_enabled {
                ui.colored_label(egui::Color32::YELLOW, tr!("Stage FX preview is bypassed. Turn FX on in the Timeline header."));
            } else if !drawn_on_gpu {
                ui.label(tr!("Stage currently renders on CPU: built-in FX are supported, but custom WGSL FX need a working GPU Stage."));
                if let Some(reason) = &fallback_reason { ui.small(tr!("GPU fallback: {reason}", reason = reason)); }
                if let crate::gpu_stage::State::Failed(reason) | crate::gpu_stage::State::Stopped { why: reason, .. } = &gpu_state { ui.small(reason); }
            }
            ui.horizontal(|ui| {
                if ui.small_button(tr!("Render Diagnostics")).clicked() { panel.diagnostics.open = true; }
                let errors = panel.diagnostics.errors;
                if errors > 0 { ui.label(tr!("{errors} FX render/session errors", errors = errors)); }
            });
            ui.horizontal(|ui| {
                ui.label(text(Type::Body, tr!("Selected layer")));
                if !layer_name.is_empty() { ui.strong(&layer_name); }
                if ui.small_button(tr!("Refresh FX catalog")).clicked() { panel.refresh(); }
                #[cfg(not(target_arch = "wasm32"))]
                if ui.add_enabled(!is_reference && !layer_name.is_empty() && stack.len() < MAX_LAYER_FX, egui::Button::new(tr!("Add ComposeCraft FX"))).clicked() {
                    match composecraft_runtime::template(stage_size.0, stage_size.1) {
                        Ok(script) => {
                            let next_id = stack.iter().map(|fx| fx.instance_id).max().unwrap_or(0).saturating_add(1);
                            if next_id > 0 {
                                let mut parameters = std::collections::BTreeMap::new();
                                parameters.insert("script".into(), script);
                                stack.push(LayerFx { instance_id: next_id, package: anicraft_engine::doc::COMPOSECRAFT_FX_PACKAGE.into(), enabled: true, parameters });
                                changed = true;
                            }
                        }
                        Err(error) => { panel.editors.message_is_error = true; panel.editors.message = tr!("Cannot create ComposeCraft FX: {error}", error = error); },
                    }
                }
            });
            #[cfg(not(target_arch = "wasm32"))]
            if !panel.editors.message.is_empty() { ui.label(text(Type::Caption, panel.editors.message.as_str())); }
            if layer_name.is_empty() {
                ui.label(tr!("Select a layer in the Timeline to edit its FX stack."));
                return;
            }
            ui.horizontal(|ui| {
                let mut requested: Option<String> = None;
                egui::ComboBox::from_id_salt("anicraft_fx_catalog_select")
                    .width(225.0)
                    .selected_text(panel.packages.iter().find(|p| p.manifest.id == panel.selected_package).map(|p| package_label(&p.manifest).to_owned()).unwrap_or_else(|| tr!("Choose FX").to_string()))
                    .show_ui(ui, |ui| {
                        for package in &panel.packages {
                            ui.horizontal(|ui| {
                                ui.selectable_value(&mut panel.selected_package, package.manifest.id.clone(), package_label(&package.manifest));
                                if ui.add_enabled(stack.len() < MAX_LAYER_FX, egui::Button::new("+")).on_hover_text(tr!("Add this FX")).clicked() {
                                    requested = Some(package.manifest.id.clone());
                                    ui.close();
                                }
                            });
                        }
                    });
                let can_add = !panel.selected_package.is_empty() && stack.len() < MAX_LAYER_FX;
                if ui.add_enabled(can_add, egui::Button::new(tr!("Add FX"))).clicked() {
                    requested = Some(panel.selected_package.clone());
                }
                if let Some(id) = requested {
                    if let Some(package) = panel.packages.iter().find(|p| p.manifest.id == id) {
                        changed |= add_fx(&mut stack, package);
                    }
                }
            });
            if panel.packages.is_empty() {
                ui.label(tr!("No WGSL FX packages found. Add manifests under assets/gpufx or ANICRAFTGPUFX_PATHS."));
            }
            for message in panel.errors.iter().take(3) { ui.label(message); }
            ui.separator();
            if stack.is_empty() {
                ui.label(tr!("This layer has no assigned FX."));
                if ui.small_button(tr!("Paste FX")).clicked() {
                    #[cfg(not(target_arch = "wasm32"))]
                    let external = arboard::Clipboard::new().ok().and_then(|mut clipboard| clipboard.get_text().ok());
                    #[cfg(target_arch = "wasm32")]
                    let external: Option<String> = None;
                    let to_paste = external.as_deref().and_then(|text| text.strip_prefix("ANICRAFT_LAYER_FX_V1\n"))
                        .and_then(|text| serde_json::from_str::<Vec<LayerFx>>(text).ok()).unwrap_or_else(|| panel.clipboard.clone());
                    for fx in to_paste {
                        if stack.len() >= MAX_LAYER_FX { break; }
                        let id = stack.iter().map(|entry| entry.instance_id).max().unwrap_or(0).saturating_add(1);
                        if id == 0 { break; }
                        stack.push(LayerFx { instance_id: id, ..fx });
                        changed = true;
                    }
                }
            }
            if !stack.is_empty() {
                ui.horizontal(|ui| {
                    if ui.small_button(tr!("Collapse all")).clicked() {
                        panel.collapsed.extend(stack.iter().map(|fx| (layer_id.0, fx.instance_id)));
                    }
                    if ui.small_button(tr!("Expand all")).clicked() {
                        for fx in &stack { panel.collapsed.remove(&(layer_id.0, fx.instance_id)); }
                    }
                    let all_folded = stack.iter().all(|fx| panel.collapsed.contains(&(layer_id.0, fx.instance_id)));
                    let count = stack.iter().filter(|fx| panel.selected.contains(&(layer_id.0, fx.instance_id))).count();
                    if ui.add_enabled(all_folded && count > 0, egui::Button::new(tr!("Copy selected"))).clicked() {
                        panel.clipboard = stack.iter().filter(|fx| panel.selected.contains(&(layer_id.0, fx.instance_id))).cloned().collect();
                        if let Ok(encoded) = serde_json::to_string(&panel.clipboard) {
                            let value = format!("ANICRAFT_LAYER_FX_V1\n{encoded}");
                            ctx.copy_text(value.clone());
                            #[cfg(not(target_arch = "wasm32"))]
                            if let Ok(mut clipboard) = arboard::Clipboard::new() { let _ = clipboard.set_text(value); }
                        }
                    }
                    if ui.small_button(tr!("Paste FX")).clicked() {
                        #[cfg(not(target_arch = "wasm32"))]
                        let external = arboard::Clipboard::new().ok().and_then(|mut clipboard| clipboard.get_text().ok());
                        #[cfg(target_arch = "wasm32")]
                        let external: Option<String> = None;
                        let to_paste = external.as_deref().and_then(|text| text.strip_prefix("ANICRAFT_LAYER_FX_V1\n"))
                            .and_then(|text| serde_json::from_str::<Vec<LayerFx>>(text).ok()).unwrap_or_else(|| panel.clipboard.clone());
                        for fx in to_paste {
                            if stack.len() >= MAX_LAYER_FX { break; }
                            let id = stack.iter().map(|entry| entry.instance_id).max().unwrap_or(0).saturating_add(1);
                            if id == 0 { break; }
                            stack.push(LayerFx { instance_id: id, ..fx });
                            changed = true;
                        }
                    }
                });
            }
            let mut action: Option<(usize, RowAction)> = None;
            let stack_len = stack.len();
            let all_folded = !stack.is_empty() && stack.iter().all(|fx| panel.collapsed.contains(&(layer_id.0, fx.instance_id)));
            egui::ScrollArea::vertical().id_salt("layer_fx_scroll").auto_shrink([true, true]).max_height(540.0).show(ui, |ui| {
                for i in 0..stack_len {
                    let uid = stack[i].instance_id;
                    let fold_key = (layer_id.0, uid);
                    ui.push_id(uid, |ui| {
                        let entry = &mut stack[i];
                        let manifest = panel.packages.iter().find(|p| p.manifest.id == entry.package).map(|p| &p.manifest);
                        let caption = if entry.package == anicraft_engine::doc::COMPOSECRAFT_FX_PACKAGE { tr!("ComposeCraft Composition").to_string() } else { manifest.map_or(entry.package.as_str(), package_label).to_string() };
                        let collapsed = panel.collapsed.contains(&fold_key);
                        let mut toggle = false;
                        ui.horizontal(|ui| {
                            if ui.small_button(if collapsed { "▸" } else { "▾" })
                                .on_hover_text(if collapsed { tr!("Expand FX parameters") } else { tr!("Collapse FX parameters") }).clicked() { toggle = true; }
                            if all_folded {
                                let mut selected = panel.selected.contains(&fold_key);
                                if ui.checkbox(&mut selected, "").on_hover_text(tr!("Select FX for copy")).changed() {
                                    if selected { panel.selected.insert(fold_key); } else { panel.selected.remove(&fold_key); }
                                }
                            }
                            changed |= ui.checkbox(&mut entry.enabled, "").on_hover_text(tr!("Enable/disable this FX instance")).changed();
                            ui.strong(format!("{}. {caption}", i + 1));
                            #[cfg(not(target_arch = "wasm32"))]
                            if entry.package == anicraft_engine::doc::COMPOSECRAFT_FX_PACKAGE {
                                if ui.small_button(tr!("Edit graph…")).clicked() {
                                    if let Some(script) = entry.parameters.get("script") { edit_request = Some((entry.instance_id, script.clone())); }
                                }
                            }
                            if ui.add_enabled(i > 0, egui::Button::new("↑")).on_hover_text(tr!("Move FX up")).clicked() { action = Some((i, RowAction::Up)); }
                            if ui.add_enabled(i + 1 < stack_len, egui::Button::new("↓")).on_hover_text(tr!("Move FX down")).clicked() { action = Some((i, RowAction::Down)); }
                            if ui.small_button("×").on_hover_text(tr!("Remove FX instance")).clicked() { action = Some((i, RowAction::Remove)); }
                        });
                        if toggle {
                            if collapsed { panel.collapsed.remove(&fold_key); }
                            else { panel.collapsed.insert(fold_key); }
                        }
                        if !panel.collapsed.contains(&fold_key) {
                            if let Some(manifest) = manifest.filter(|_| entry.package != anicraft_engine::doc::COMPOSECRAFT_FX_PACKAGE) {
                                ui.indent("fx_parameters", |ui| {
                                    if entry.package == "anicraft.builtin.curve_correct" {
                                        changed |= crate::fx_spline::edit_rgba(ui, entry.instance_id, &mut entry.parameters);
                                    } else if entry.package == "anicraft.builtin.tint" {
                                        ui.horizontal(|ui| {
                                            for descriptor in &manifest.parameters { changed |= parameter(ui, entry, descriptor, &bitmaps); }
                                        });
                                    } else if entry.package == "anicraft.builtin.environment_mapping" {
                                        ui.horizontal(|ui| {
                                            for descriptor in &manifest.parameters {
                                                if matches!(descriptor.name.as_str(), "width" | "mode" | "angle") { changed |= parameter(ui, entry, descriptor, &bitmaps); }
                                            }
                                        });
                                        for descriptor in &manifest.parameters {
                                            if matches!(descriptor.kind, ParamKind::Texture | ParamKind::Spline) { changed |= parameter(ui, entry, descriptor, &bitmaps); }
                                        }
                                    } else if entry.package == "anicraft.builtin.shadow" {
                                        ui.horizontal(|ui| {
                                            for descriptor in &manifest.parameters {
                                                if matches!(descriptor.name.as_str(), "width" | "tint") { changed |= parameter(ui, entry, descriptor, &bitmaps); }
                                            }
                                        });
                                        ui.horizontal(|ui| {
                                            for descriptor in &manifest.parameters {
                                                if matches!(descriptor.name.as_str(), "offset_x" | "offset_y") { changed |= parameter(ui, entry, descriptor, &bitmaps); }
                                            }
                                            let (rect, response) = ui.allocate_exact_size(egui::vec2(54.0, 24.0), egui::Sense::drag());
                                            let painter = ui.painter_at(rect);
                                            painter.rect_filled(rect, 4.0, ui.visuals().widgets.inactive.bg_fill);
                                            painter.rect_stroke(rect, 4.0, ui.visuals().widgets.inactive.bg_stroke, egui::StrokeKind::Inside);
                                            painter.line_segment([rect.center() - egui::vec2(9.0, 0.0), rect.center() + egui::vec2(9.0, 0.0)], (1.0, ui.visuals().text_color()));
                                            painter.line_segment([rect.center() - egui::vec2(0.0, 9.0), rect.center() + egui::vec2(0.0, 9.0)], (1.0, ui.visuals().text_color()));
                                            if response.dragged() {
                                                for (key, delta) in [("offset_x", response.drag_delta().x), ("offset_y", response.drag_delta().y)] {
                                                    let value = entry.parameters.get(key).and_then(Value::as_f64).unwrap_or(6.0);
                                                    entry.parameters.insert(key.to_owned(), json!(value + f64::from(delta)));
                                                }
                                                changed = true;
                                            }
                                            response.on_hover_text(tr!("Drag to move the shadow"));
                                        });
                                    } else {
                                        for descriptor in &manifest.parameters { changed |= parameter(ui, entry, descriptor, &bitmaps); }
                                    }
                                });
                            } else if entry.package == anicraft_engine::doc::COMPOSECRAFT_FX_PACKAGE {
                                ui.label(tr!("The graph is stored with this FX; editing uses a separate ComposeCraft window."));
                                let draft_id = egui::Id::unique(("composecraft_context", document_id, scene_id, layer_id.0, entry.instance_id));
                                changed |= edit_context(ui, entry, draft_id);
                            } else {
                                ui.label(tr!("Package is missing; its parameters are preserved."));
                            }
                            ui.add_space(4.0);
                        }
                        ui.separator();
                    });
                }
            });
            if let Some((index, move_action)) = action {
                match move_action {
                    RowAction::Up if index > 0 => { stack.swap(index, index - 1); changed = true; }
                    RowAction::Down if index + 1 < stack.len() => { stack.swap(index, index + 1); changed = true; }
                    RowAction::Remove if index < stack.len() => {
                        panel.collapsed.remove(&(layer_id.0, stack[index].instance_id));
                        panel.selected.remove(&(layer_id.0, stack[index].instance_id));
                        stack.remove(index);
                        changed = true;
                    }
                    _ => {}
                }
            }
            ui.separator();
            ui.label(text(Type::Caption, tr!("FX execute in order on GPU Stage. Raster and video export on the CPU now execute the built-in FX stack too; custom WGSL packages still require the GPU Stage path.")));
        });
    panel.open = open;
    if changed { app.run("layer.set_properties", json!({"layer": layer_id.0, "fx_stack": stack})); }
    #[cfg(not(target_arch = "wasm32"))]
    if let Some((fx_id, script)) = edit_request {
        let scene_name = app.s.doc.scenes.get(scene_id).map(|scene| scene.name.as_str()).unwrap_or(tr!("Scene"));
        let title = tr!("{scene} / {layer} / ComposeCraft FX {id}", scene = scene_name, layer = layer_name, id = fx_id);
        let source_raster = crate::composecraft_fx::source_raster(&app.s.doc, scene_id, app.s.frame, layer_id.0, fx_id);
        let launch = source_raster.and_then(|raster| app.fx_panel.editors.launch(scene_id, layer_id.0, fx_id, doc_path, title.clone(), script, &raster));
        match launch {
            Ok(()) => app.fx_panel.diagnostics.event(format!("Editor launch: {title}")), // i18n-exempt: English diagnostic report for bug reports
            Err(error) => {
                app.fx_panel.diagnostics.error(format!("Editor launch: {title}: {error}")); // i18n-exempt: English diagnostic report for bug reports
                app.status_err(error);
            }
        }
    }
}

#[cfg(test)]
mod composecraft_diagnostics_tests {
    use super::*;

    #[test]
    fn sampling_classifies_visible_shape_pixels() {
        assert_eq!(sample_rgba8(&[255, 0, 0, 255, 0, 0, 0, 0]), (2, 1, 1));
        assert_eq!(sample_rgba8(&[]), (0, 0, 0));
    }

    #[test]
    fn stage_log_deduplicates_tiles_but_keeps_error_context() {
        let mut diagnostics = FxDiagnostics::default();
        let image = anicraft_engine::render_service::FrameImage {
            key: 101, set: 101, frame: 0, width: 2, height: 1, rgba_premul: vec![255, 0, 0, 255, 0, 0, 0, 0],
            native: None, ms: 1.25, stats: anicraft_render::RenderStats::default(),
            error: None, gpu: false, fallback: Some("ComposeCraft FX error: FX #9 script validation failed; showing the unfiltered Stage".into()),
        };
        diagnostics.stage(42, 0, 0, "Layer 4 / FX #9", &image);
        diagnostics.stage(42, 0, 0, "Layer 4 / FX #9", &image);
        assert_eq!(diagnostics.entries.len(), 1);
        assert_eq!(diagnostics.errors, 1);
        assert!(diagnostics.report().contains("FX #9 script validation failed"));
        assert!(diagnostics.report().contains("alpha_nonzero=1"));
        diagnostics.stage(43, 0, 0, "Layer 4 / FX #9", &image);
        assert_eq!(diagnostics.entries.len(), 2, "a changed document must generate a new diagnostic");
    }

    #[test]
    fn error_log_is_bounded_and_copyable() {
        let mut diagnostics = FxDiagnostics::default();
        for i in 0..400 { diagnostics.error(format!("test failure {i}")); }
        assert_eq!(diagnostics.entries.len(), FxDiagnostics::LIMIT);
        assert_eq!(diagnostics.errors, 400);
        assert!(diagnostics.report().contains("test failure 399"));
        assert!(!diagnostics.report().contains("test failure 0\n"));
        diagnostics.clear();
        assert!(diagnostics.entries.is_empty());
        assert_eq!(diagnostics.errors, 0);
    }
}
