//! Inspect externally referenced scenes using the same Stage navigation and Timeline renderer.
//! Reference documents are loaded into an isolated read-only preview session: commands and
//! changes in the host Session are never directed at a reference during inspection.

use crate::a11y::{self, Named};
use crate::app::App;
use crate::dock::Panel;
use crate::icons::Icon;
use crate::theme::{text, Type, T};
use anicraft_engine::doc::{Document, LayerId, references::References};
use egui::{self, Color32, Key, Modifiers, PointerButton, Rect, Sense, Stroke, StrokeKind, pos2, vec2};

pub struct ReferenceSceneView {
    pub namespace: String,
    pub scene: String,
    pub document: Document,
    source_document: Document,
    source_path: Option<std::path::PathBuf>,
    source_stamp: Option<(std::time::SystemTime, u64)>,
    last_source_check: f64,
    pub scene_index: usize,
    pub frame: u32,
    /// Separate document state for the normal Timeline renderer; never the host's Session.
    timeline_session: Option<anicraft_engine::Session>,
    pub zoom: f32,
    pub pan: egui::Vec2,
    fit: bool,
    fitted: Option<(egui::Vec2, f32)>,
    rendered: Option<(u32, f32, bool, bool, egui::TextureHandle)>,
    render_status: Option<String>,
    playing: bool,
    last_tick: Option<f64>,
    frame_fraction: f64,
    collapsed: std::collections::HashSet<LayerId>,
}

impl ReferenceSceneView {
    fn new(namespace: &str, scene: &str, document: Document, scene_index: usize) -> Self {
        let mut timeline_session = anicraft_engine::Session::new(document.clone());
        timeline_session.scene = scene_index;
        timeline_session.layer = timeline_session.doc.timeline(scene_index).layers.first().map_or(LayerId(0), |layer| layer.id);
        Self {
            namespace: namespace.to_owned(), scene: scene.to_owned(), source_document: document.clone(), document, scene_index,
            source_path: None, source_stamp: None, last_source_check: 0.0,
            frame: 0, timeline_session: Some(timeline_session),
            zoom: 1.0, pan: egui::Vec2::ZERO, fit: true, fitted: None,
            rendered: None, render_status: None, playing: false, last_tick: None, frame_fraction: 0.0,
            collapsed: Default::default(),
        }
    }

    pub fn invalidate_render(&mut self) { self.rendered = None; }

    /// Rebuild solely from the original source, then apply the host's persisted instructions.
    /// This restores source values when a master gate is turned back on.
    fn refresh_overrides(&mut self, refs: &References) {
        self.document = self.source_document.clone();
        if let Some(source_scene) = self.document.scenes.get_mut(self.scene_index) {
            anicraft_engine::doc::references::apply_scene_overrides(
                &mut std::sync::Arc::make_mut(source_scene).timeline, refs, &self.namespace, &self.scene,
            );
        }
        let selected = self.timeline_session.as_ref().map(|session| session.layer);
        let mut session = anicraft_engine::Session::new(self.document.clone());
        session.scene = self.scene_index;
        session.layer = selected.filter(|id| session.doc.timeline(self.scene_index).layer(*id).is_some())
            .unwrap_or_else(|| session.doc.timeline(self.scene_index).layers.first().map_or(LayerId(0), |layer| layer.id));
        session.set_frame(self.frame);
        self.timeline_session = Some(session);
        self.rendered = None;
    }

    fn stamp(path: &std::path::Path) -> Option<(std::time::SystemTime, u64)> {
        let meta = std::fs::metadata(path).ok()?;
        Some((meta.modified().ok()?, meta.len()))
    }

    /// Inspecting a source that is already open in another AniCraft tab must not keep an
    /// indefinitely stale copy after the source is saved. Reload only on a changed file stamp;
    /// preserve the host's overrides, the playhead, selection and the viewport.
    fn refresh_disk_if_changed(&mut self, refs: &References, now: f64) {
        if now - self.last_source_check < 1.0 { return; }
        self.last_source_check = now;
        let Some(path) = self.source_path.as_ref() else { return; };
        let stamp = Self::stamp(path);
        if stamp.is_none() || stamp == self.source_stamp { return; }
        match anicraft_engine::format::load(path) {
            Ok(doc) => {
                if let Some(index) = doc.scenes.iter().position(|scene| scene.name == self.scene) {
                    self.source_document = doc;
                    self.scene_index = index;
                    self.source_stamp = stamp;
                    self.refresh_overrides(refs);
                } else {
                    self.render_status = Some(format!("Referenced scene '{}' no longer exists in source file", self.scene));
                }
            }
            Err(error) => self.render_status = Some(format!("Reference reload failed: {error}")),
        }
    }

    fn frames(&self) -> u32 {
        self.document.scenes.get(self.scene_index).map_or(1, |scene| scene.frame_count().max(1))
    }

    fn seek(&mut self, frame: u32) {
        self.frame = frame.min(self.frames().saturating_sub(1));
        if let Some(session) = &mut self.timeline_session { session.set_frame(self.frame); }
    }

    fn tick(&mut self, now: f64) {
        let elapsed = self.last_tick.replace(now).map_or(0.0, |previous| (now - previous).clamp(0.0, 0.2));
        if !self.playing { return; }
        self.frame_fraction += elapsed * f64::from(self.document.stage.fps.max(1.0));
        if self.frame_fraction >= 1.0 {
            let steps = self.frame_fraction.floor() as u32;
            self.frame_fraction -= f64::from(steps);
            self.seek(self.frame.wrapping_add(steps) % self.frames());
        }
    }
}

/// A referenced scene must use the same GPU Layer FX path as the normal Stage when the
/// GPU Stage is active. This is a read-back preview, cached per frame/scale by the caller:
/// it does not modify the source document or make its tools editable.
#[cfg(gpu_stage)]
fn render_reference_gpu(doc: &Document, scene: usize, display: &anicraft_engine::doc::DisplayList, target: &anicraft_engine::render::View) -> Result<egui::ColorImage, String> {
    use anicraft_gpu::{GpuRenderer, LayerFxStack, Output};
    use std::cell::RefCell;
    thread_local! {
        static DEVICE: RefCell<Option<Result<GpuRenderer, String>>> = const { RefCell::new(None) };
    }
    let layers = doc.timeline(scene).layers.iter()
        .filter(|layer| layer.visible && !layer.editor_only && layer.fx_stack.iter().any(|fx| fx.enabled))
        .map(|layer| LayerFxStack { layer: layer.id, fx: layer.fx_stack.clone() })
        .collect::<Vec<_>>();
    DEVICE.with(|storage| {
        let mut storage = storage.borrow_mut();
        let renderer = storage.get_or_insert_with(|| GpuRenderer::new().map_err(|error| error.to_string()));
        let renderer = renderer.as_ref().map_err(Clone::clone)?;
        let frame = renderer.render_with_layer_fx_document(display, target, Output::Premul8, &layers, doc)
            .map_err(|error| error.to_string())?;
        Ok(egui::ColorImage::from_rgba_premultiplied([frame.width as usize, frame.height as usize], &frame.premul8))
    })
}

/// The CPU oracle knows built-in and ComposeCraft graph FX, but not custom WGSL packages.
/// Never silently present a custom-FX preview as an exact match when the GPU is unavailable.
fn reference_needs_gpu_fx(doc: &Document, scene: usize) -> bool {
    doc.timeline(scene).layers.iter().any(|layer| layer.visible && layer.fx_stack.iter().any(|fx| {
        fx.enabled && fx.package != anicraft_engine::doc::COMPOSECRAFT_FX_PACKAGE && !fx.package.starts_with("anicraft.builtin.")
    }))
}

/// The same action is shared by both Stage and Timeline selectors.
pub fn select_external(app: &mut App, namespace: &str, scene: &str) {
    let Some(source) = app.s.doc.references.scene_source(namespace) else {
        app.status_err(tr!("Scene reference '{name}' is not available", name = namespace));
        return;
    };
    if !source.enabled {
        app.reference_scene = Some(ReferenceSceneView::new(namespace, scene, Document::default(), 0));
        app.playing = false;
        app.frame_sel = None;
        app.show_panel(Panel::Timeline);
        return;
    }
    let path = match anicraft_engine::reference_symbols::resolve_path(app.s.path.as_deref(), &source.path) {
        Ok(path) => path,
        Err(error) => { app.status_err(error); return; }
    };
    let doc = match anicraft_engine::format::load(&path) {
        Ok(doc) => doc,
        Err(error) => { app.status_err(error.to_string()); return; }
    };
    // If the linked file changed since the last host catalogue scan, refresh its persisted
    // scene list before drawing another dropdown. No mutation is performed when unchanged.
    let mut names: Vec<String> = doc.scenes.iter().map(|item| item.name.clone()).collect();
    names.sort();
    names.dedup();
    if app.s.doc.references.scene_source(namespace).is_some_and(|source| source.scenes != names) {
        let _ = app.run("reference.reload", serde_json::json!({"kind":"scenes", "namespace":namespace}));
    }
    let Some(index) = doc.scenes.iter().position(|item| item.name == scene) else {
        app.status_err(tr!("Scene '{name}' is no longer present in the reference", name = scene));
        return;
    };
    // Keep the untouched source so host-only overrides can be reversed without
    // reloading or editing the referenced file.
    let mut view = ReferenceSceneView::new(namespace, scene, doc, index);
    view.source_stamp = ReferenceSceneView::stamp(&path);
    view.source_path = Some(path);
    view.refresh_overrides(&app.s.doc.references);
    app.reference_scene = Some(view);
    app.playing = false;
    app.frame_sel = None;
    app.tl_scroll = 0.0;
    app.tl_vscroll = 0.0;
    app.show_panel(Panel::Timeline);
}

/// Create an editable extension and switch away from the read-only source preview.
/// The command selects the new scene in the Session; the viewer state must follow it.
pub fn create_extended(app: &mut App, source: serde_json::Value) -> bool {
    if app.run("scene.extend", serde_json::json!({"source": source})).is_none() { return false; }
    select_local(app, app.s.scene);
    true
}

pub fn select_local(app: &mut App, scene: usize) {
    app.reference_scene = None;
    app.playing = false;
    app.frame_sel = None;
    if app.s.scene != scene {
        app.run("scene.select", serde_json::json!({"scene":scene}));
    } else if !app.s.editing.is_empty() {
        app.run("symbol.exit", serde_json::json!({"all":true}));
    }
    app.show_panel(Panel::Timeline);
}

pub fn extension_origin_label(app: &App) -> Option<String> {
    let source = &app.s.doc.scenes.get(app.s.scene)?.extension.as_ref()?.source;
    match source {
        anicraft_engine::doc::SceneSource::Local { scene } => Some(format!("local:{}", app.s.doc.scenes.get(*scene).map_or("?", |origin| origin.name.as_str()))),
        anicraft_engine::doc::SceneSource::Referenced { namespace, scene } => Some(format!("{namespace}:{scene}")),
    }
}

pub fn scene_dropdown_compact(app: &mut App, ui: &mut egui::Ui, salt: &str, width: f32) {
    scene_dropdown_impl(app, ui, salt, Some(width));
}

fn scene_dropdown_impl(app: &mut App, ui: &mut egui::Ui, salt: &str, width: Option<f32>) {
    let shown = app.reference_scene.as_ref().map_or_else(
        || app.s.doc.scenes.get(app.s.scene).map_or_else(|| tr!("Scene").to_owned(), |s| s.name.clone()),
        |view| format!("{}:{}", view.namespace, view.scene),
    );
    let shown = extension_origin_label(app).map_or(shown.clone(), |origin| format!("↳ {origin}  ·  {shown}"));
    let caption = if let Some(width) = width {
        let max_chars = ((width - 30.0) / 7.5).floor().max(3.0) as usize;
        if shown.chars().count() > max_chars {
            format!("{}…", shown.chars().take(max_chars.saturating_sub(1)).collect::<String>())
        } else { shown.clone() }
    } else { shown.clone() };
    let mut selector = egui::ComboBox::from_id_salt(("anicraft_scene_select", salt))
        .selected_text(text(Type::Body, caption).strong()).height(460.0);
    if let Some(width) = width { selector = selector.width(width); }
    selector.show_ui(ui, |ui| {
        ui.set_min_width(245.0);
        let local = app.s.doc.scenes.iter().enumerate().map(|(i, s)| {
            let origin = s.extension.as_ref().map(|ext| match &ext.source {
                anicraft_engine::doc::SceneSource::Local { scene } => format!("local:{}", app.s.doc.scenes.get(*scene).map_or("?", |base| base.name.as_str())),
                anicraft_engine::doc::SceneSource::Referenced { namespace, scene } => format!("{namespace}:{scene}"),
            });
            (i, s.name.clone(), s.frame_count(), origin)
        }).collect::<Vec<_>>();
        for (index, name, frames, origin) in local {
            let selected = app.reference_scene.is_none() && app.s.scene == index;
            ui.horizontal(|ui| {
                let label = origin.as_ref().map_or_else(|| format!("{name}  ·  {frames} f"), |source| format!("{name}  ←  {source}  ·  {frames} f"));
                if ui.selectable_label(selected, label).clicked() {
                    select_local(app, index); ui.close();
                }
                if ui.button("+ Extend").on_hover_text(tr!("Create an editable scene extension linked to this scene")).clicked() {
                    if create_extended(app, serde_json::json!({"kind":"local","scene":index})) { ui.close(); }
                }
            });
        }
        let external = app.s.doc.references.scenes.iter().map(|source| (source.namespace.clone(), source.scenes.clone())).collect::<Vec<_>>();
        for (namespace, scenes) in external {
            ui.separator();
            ui.label(egui::RichText::new(format!("🎬 {namespace}:")).italics().weak()); // i18n-exempt: namespace and icon, not prose
            for name in scenes {
                let active = app.reference_scene.as_ref().is_some_and(|view| view.namespace == namespace && view.scene == name);
                let disabled = app.s.doc.references.scene_source(&namespace).is_none_or(|r| !r.enabled);
                ui.horizontal(|ui| {
                    let caption = if disabled { tr!("{namespace}:{name} (disabled)", namespace = namespace, name = name) } else { format!("{namespace}:{name}") };
                    if ui.selectable_label(active, caption).clicked() {
                        select_external(app, &namespace, &name);
                        ui.close();
                    }
                    if ui.add_enabled(!disabled, egui::Button::new(tr!("+ MovieClip"))).on_hover_text(tr!("Insert this linked scene on the local Timeline at the current frame")).clicked() {
                        place_scene_movieclip(app, &namespace, &name);
                        ui.close();
                    }
                    if ui.add_enabled(!disabled, egui::Button::new("+ Extend")).on_hover_text(tr!("Create an editable scene extension linked to this external scene")).clicked() {
                        if create_extended(app, serde_json::json!({"kind":"referenced","namespace":namespace,"scene":name})) { ui.close(); }
                    }
                });
            }
        }
        if app.reference_scene.is_none() {
            ui.separator();
            for id in ["scene.new", "scene.duplicate", "scene.copy_to_movieclip", "scene.rename", "scene.delete", "scene.move_up", "scene.move_down"] {
                crate::menus::cmd_item(app, ui, id);
            }
        }
    }).response.on_hover_text(shown).set_name(tr!("Scene"));
}

/// Place a referenced scene as a linked MovieClip on the local scene's active layer.
/// Switching back to the local view never edits the external scene file.
pub fn place_scene_movieclip(app: &mut App, namespace: &str, scene: &str) {
    let local_scene = app.s.scene;
    if app.run("reference.scene_place", serde_json::json!({"namespace":namespace,"scene":scene})).is_some() {
        select_local(app, local_scene);
    }
}

fn unavailable(app: &App) -> bool {
    app.reference_scene.as_ref().is_some_and(|view| app.s.doc.references.scene_source(&view.namespace).is_none_or(|source| !source.enabled))
}

/// Same viewport navigation as Stage: fit, cursor-centred zoom, wheel/trackpad pan, middle
/// drag or Space+drag, and Ctrl+plus/minus/0/1. Drawing tools cannot act on this surface.
pub fn show_stage(app: &mut App, ui: &mut egui::Ui) {
    if unavailable(app) {
        ui.label(text(Type::Caption, tr!("Reference disabled — enable it in Reference Editor to restore this scene")));
        return;
    }
    let now = ui.input(|input| input.time);
    if let Some(view) = app.reference_scene.as_mut() {
        view.refresh_disk_if_changed(&app.s.doc.references, now);
    }
    let Some(view) = app.reference_scene.as_mut() else { return; };
    view.tick(now);
    if view.playing { ui.ctx().request_repaint(); }
    let canvas = ui.available_rect_before_wrap();
    let response = ui.allocate_rect(canvas, Sense::click_and_drag());
    a11y::anchor(ui, a11y::Region::Stage, canvas, &response);
    let stage = &view.document.stage;
    let size = vec2(stage.width.max(1) as f32, stage.height.max(1) as f32);
    if let Some((was, z)) = view.fitted
        && was != canvas.size() && (view.zoom - z).abs() < 1e-4 && view.pan == egui::Vec2::ZERO
    { view.fit = true; }
    if view.fit && canvas.width() > 10.0 && canvas.height() > 10.0 {
        view.zoom = ((canvas.width() - 64.0) / size.x).min((canvas.height() - 64.0) / size.y).clamp(0.05, 64.0);
        view.pan = egui::Vec2::ZERO;
        view.fit = false;
        view.fitted = Some((canvas.size(), view.zoom));
    }
    let zoom_about = |view: &mut ReferenceSceneView, at: egui::Pos2, next_zoom: f32| {
        let next_zoom = next_zoom.clamp(0.05, 64.0);
        let origin = canvas.center() + view.pan - size * view.zoom * 0.5;
        let point = (at - origin) / view.zoom;
        view.pan = at - point * next_zoom - canvas.center() + size * next_zoom * 0.5;
        view.zoom = next_zoom;
        view.fitted = None;
    };
    if response.hovered() {
        let (factor, scroll) = ui.input(|input| (input.zoom_delta(), input.smooth_scroll_delta));
        if let Some(at) = response.hover_pos() {
            if (factor - 1.0).abs() > 1e-4 {
                let next = view.zoom * factor;
                zoom_about(view, at, next);
            }
            else if scroll != egui::Vec2::ZERO { view.pan += scroll; view.fitted = None; }
        }
    }
    let space = ui.input(|input| input.key_down(Key::Space));
    if response.dragged_by(PointerButton::Middle) || ((space || app.tool == crate::app::Tool::Hand) && response.dragged()) {
        view.pan += ui.input(|input| input.pointer.delta());
        view.fitted = None;
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    } else if (space || app.tool == crate::app::Tool::Hand) && response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    if app.tool == crate::app::Tool::Zoom && response.clicked() {
        if let Some(at) = response.interact_pointer_pos() {
            let factor = if ui.input(|input| input.modifiers.alt) { 0.5 } else { 2.0 };
            let next = view.zoom * factor;
            zoom_about(view, at, next);
        }
    }
    if response.hovered() && a11y::keyboard(ui.ctx()) != a11y::Keyboard::Text {
        let (zin, zout, fit, one) = ui.input_mut(|input| (
            input.consume_key(Modifiers::COMMAND, Key::Equals) || input.consume_key(Modifiers::COMMAND, Key::Plus),
            input.consume_key(Modifiers::COMMAND, Key::Minus),
            input.consume_key(Modifiers::COMMAND, Key::Num0),
            input.consume_key(Modifiers::COMMAND, Key::Num1),
        ));
        if zin { let next = view.zoom * 1.5; zoom_about(view, canvas.center(), next); }
        if zout { let next = view.zoom / 1.5; zoom_about(view, canvas.center(), next); }
        if fit { view.fit = true; }
        if one { zoom_about(view, canvas.center(), 1.0); }
    }
    let screen = Rect::from_center_size(canvas.center() + view.pan, size * view.zoom);
    let painter = ui.painter_at(canvas);
    painter.rect_filled(canvas, 0.0, T.panel);
    painter.rect_filled(screen, 0.0, T.panel_alt);
    let temporal = app.preview_motion_blur && view.document.timeline(view.scene_index).layers.iter().any(|layer| {
        layer.visible && layer.motion_blur.enabled && layer.motion_blur.valid() && layer.motion_blur.shutter > 0.0
    });
    // This read-only Stage uses synchronous textures; cap CPU temporal preview size to
    // avoid an expensive full-resolution render on every frame of an external scene.
    let max_dimension = if temporal { 768.0 } else { 3072.0 };
    let render_scale = view.zoom.min((max_dimension / size.x).min(max_dimension / size.y)).max(0.01);
    if view.rendered.as_ref().is_none_or(|(frame, scale, fx, mb, _)| *frame != view.frame || (*scale - render_scale).abs() > 0.0001 || *fx != app.preview_fx || *mb != app.preview_motion_blur) {
        let target = anicraft_engine::render::View::stage(&view.document, render_scale);
        view.render_status = None;
        let document = &view.document;
        let scene_index = view.scene_index;
        let scene_frame = view.frame;
        let show_fx = app.preview_fx;
        let embedded_fx = show_fx && anicraft_engine::render::scene_uses_composecraft_fx(document, scene_index);
        let cpu = || -> Result<egui::ColorImage, String> {
            let pixels = if embedded_fx {
                // Reuse the normal Stage's fixed native-resolution cached ComposeCraft pass.
                // Passing the current zoom directly to a composition changes its result.
                anicraft_engine::render_service::render_reference_fixed_fx(document, scene_index, scene_frame, &target, temporal)?
            } else if temporal {
                let absolute = document.scene_start(scene_index).saturating_add(scene_frame);
                anicraft_engine::render::motion_blur::render_view_motion_blur_with_filters(document, absolute, &target, true, show_fx)
                    .map_err(|error| error.to_string())?
            } else {
                let mut display = anicraft_engine::doc::evaluate_scene_camera(document, scene_index, scene_frame);
                if show_fx {
                    let absolute = document.scene_start(scene_index).saturating_add(scene_frame);
                    anicraft_engine::render::render_stage_with_layer_fx(document, absolute, &display, &target).map(|(pixels, _)| pixels)
                        .map_err(|error| error.to_string())?
                } else {
                    for group in &mut display.groups { group.filters = std::sync::Arc::from(Vec::new()); }
                    anicraft_engine::render::render(&display, &target).map(|(pixels, _)| pixels)
                        .map_err(|error| error.to_string())?
                }
            };
            Ok(egui::ColorImage::from_rgba_premultiplied([pixels.width as usize, pixels.height as usize], &pixels.to_premul_rgba8()))
        };
        #[cfg(gpu_stage)]
        let image = if app.preview_fx && !embedded_fx && !temporal && matches!(app.stage_cache.gpu.state(), crate::gpu_stage::State::Running { .. }) {
            let display = anicraft_engine::doc::evaluate_scene_camera(&view.document, view.scene_index, view.frame);
            match render_reference_gpu(&view.document, view.scene_index, &display, &target) {
                Ok(image) => Ok(image),
                Err(error) => {
                    view.render_status = Some(format!("Reference GPU FX preview failed ({error}); CPU fallback may omit custom WGSL FX"));
                    cpu()
                }
            }
        } else { cpu() };
        #[cfg(not(gpu_stage))]
        let image = cpu();
        if app.preview_fx && reference_needs_gpu_fx(&view.document, view.scene_index) && view.render_status.is_none() {
            #[cfg(gpu_stage)]
            let gpu_active = !embedded_fx && !temporal && matches!(app.stage_cache.gpu.state(), crate::gpu_stage::State::Running { .. });
            #[cfg(not(gpu_stage))]
            let gpu_active = false;
            if !gpu_active {
                view.render_status = Some("Custom WGSL FX need GPU preview; this CPU reference preview may not match the source".into());
            }
        }
        match image {
            Ok(image) => {
                view.rendered = Some((view.frame, render_scale, app.preview_fx, app.preview_motion_blur, ui.ctx().load_texture("anicraft-reference-scene", image, egui::TextureOptions::LINEAR)));
            }
            Err(error) => {
                view.rendered = None;
                view.render_status = Some(format!("Reference render failed: {error}"));
            }
        }
    }
    if let Some((_, _, _, _, texture)) = &view.rendered {
        painter.image(texture.id(), screen, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    }
    painter.rect_stroke(screen, 0.0, Stroke::new(1.0, T.border), StrokeKind::Inside);
    if let Some(message) = &view.render_status {
        let rect = Rect::from_min_size(canvas.left_top() + vec2(8.0, 34.0), vec2((canvas.width() - 16.0).max(10.0), 27.0));
        painter.rect_filled(rect, T.rc(), T.panel_alt);
        painter.text(rect.left_center() + vec2(8.0, 0.0), egui::Align2::LEFT_CENTER, message, crate::theme::font(Type::Caption), T.error);
    }
    let notice = Rect::from_min_size(canvas.left_top() + vec2(8.0, 8.0), vec2(260.0, 23.0));
    painter.rect_filled(notice, T.rc(), T.panel_alt);
    painter.text(notice.center(), egui::Align2::CENTER_CENTER, tr!("Source read only · overrides editable"), crate::theme::font(Type::Caption), T.text_dim);
}

/// Reference Stage's edit bar: the familiar zoom chooser applies to the reference camera,
/// not to the host document's viewport. No local symbol or editing controls are shown.
pub fn stage_toolbar(app: &mut App, ui: &mut egui::Ui) {
    let Some(view) = app.reference_scene.as_mut() else { return; };
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let zoom = view.zoom;
        egui::ComboBox::from_id_salt("reference_stage_zoom")
            .width(84.0)
            .selected_text(text(Type::Data, format!("{:>4.0}%", zoom * 100.0)))
            .show_ui(ui, |ui| {
                if ui.selectable_label(false, tr!("Fit in window")).clicked() { view.fit = true; }
                for percent in [25.0f32, 50.0, 100.0, 200.0, 400.0, 800.0] {
                    if ui.selectable_label((zoom * 100.0 - percent).abs() < 0.5, text(Type::Data, format!("{percent:>4.0}%"))).clicked() {
                        let next = percent / 100.0;
                        view.pan *= next / view.zoom.max(0.001);
                        view.zoom = next;
                        view.fit = false;
                        view.fitted = None;
                    }
                }
            }).response.set_name(tr!("Zoom"));
        let stage = &view.document.stage;
        ui.label(text(Type::Data, format!("{} × {} px", stage.width, stage.height)).color(T.text_faint)); // i18n-exempt: numeric dimensions and unit
        ui.label(text(Type::Caption, tr!("Read only")).color(T.text_dim));
    });
}

/// Read-only transport in the *normal* Timeline dock header. Editing buttons are absent.
pub fn timeline_header(app: &mut App, ui: &mut egui::Ui, width: f32) {
    let Some(view) = app.reference_scene.as_mut() else { return; };
    view.tick(ui.input(|input| input.time));
    if view.playing { ui.ctx().request_repaint(); }
    let frames = view.frames();
    let fps = view.document.stage.fps.max(1.0);
    let mut zoom = app.tl_cell_w;
    let output = egui::ScrollArea::horizontal().id_salt("ref_tl_header").max_width(width.max(40.0)).show(ui, |ui| {
        ui.horizontal(|ui| {
            for (name, icon, target) in [
                (tr!("First frame"), Icon::First, 0),
                (tr!("Previous frame"), Icon::Prev, 1),
                (tr!("Next frame"), Icon::Next, 3),
                (tr!("Last frame"), Icon::Last, 4),
            ] {
                if target == 3 {
                    if crate::timeline::icon_button(ui, tr!("Play / Stop"), Some(view.playing), if view.playing { Icon::Pause } else { Icon::Play }).clicked() {
                        view.playing = !view.playing;
                        view.last_tick = None;
                        view.frame_fraction = 0.0;
                    }
                }
                if crate::timeline::icon_button(ui, name, None, icon).clicked() {
                    view.playing = false;
                    let current = view.frame;
                    view.seek(match target { 0 => 0, 1 => current.saturating_sub(1), 3 => (current + 1).min(frames - 1), _ => frames - 1 });
                }
            }
            ui.label(text(Type::DataLarge, format!("{}", view.frame + 1)).color(T.accent_text));
            ui.label(text(Type::Data, format!("{fps} fps")).color(T.text_dim));
            ui.label(text(Type::Data, format!("{:.2} s", view.frame as f32 / fps)).color(T.text_dim));
            ui.label(text(Type::Caption, tr!("Source locked · host overrides editable")));
            ui.spacing_mut().slider_width = 60.0;
            ui.add(egui::Slider::new(&mut zoom, crate::timeline::CELL_RANGE).show_value(false)).on_hover_text(tr!("Frame zoom"));
        });
    });
    app.tl_cell_w = zoom;
    app.tl_header_spill = output.content_size.x - output.inner_rect.width();
    if ui.button(tr!("Reload source")).on_hover_text(tr!("Reload the external file and refresh linked scenes without changing the original")).clicked() {
        if let Some((namespace, scene)) = app.reference_scene.as_ref().map(|v| (v.namespace.clone(), v.scene.clone())) {
            let state = app.reference_scene.as_ref().map(|v| (v.frame, v.zoom, v.pan, v.fit));
            let _ = app.run("reference.reload", serde_json::json!({"kind":"scenes", "namespace":namespace}));
            select_external(app, &namespace, &scene);
            if let (Some((frame, zoom, pan, fit)), Some(view)) = (state, &mut app.reference_scene) {
                view.zoom = zoom;
                view.pan = pan;
                view.fit = fit;
                view.seek(frame);
                view.invalidate_render();
            }
        }
    }
    ui.menu_button(tr!("Reference overrides"), |ui| {
        ui.set_min_width(350.0);
        overrides_body(app, ui);
    });
}

/// The exact Timeline grid drawing code is reused, with a separate Session and disabled edits.
/// The local Session and its undo state are restored before this function returns.
/// Control panel for host-owned reference instructions. No effect stack can be
/// added/reordered or given new parameters through this read-only surface.
pub fn overrides_body(app: &mut App, ui: &mut egui::Ui) {
    let Some(view) = app.reference_scene.as_ref() else { return; };
    let (namespace, scene) = (view.namespace.clone(), view.scene.clone());
    let layers = view.source_document.scenes.get(view.scene_index)
        .map(|source| source.timeline.layers.iter().map(|layer| (layer.id, layer.name.clone(), layer.visible, layer.motion_blur.enabled, layer.fx_stack.clone())).collect::<Vec<_>>())
        .unwrap_or_default();
    let host = app.s.doc.references.clone();
    let mut dirty = false;
    let scene_fx = host.scene_fx.iter().find(|item| item.namespace == namespace && item.scene == scene && item.layer.is_none()).is_none_or(|item| item.enabled);
    let scene_blur = host.scene_blur.iter().find(|item| item.namespace == namespace && item.scene == scene).is_none_or(|item| item.enabled);
    ui.label(tr!("Overrides are saved in this document, not the referenced source."));
    ui.horizontal(|ui| {
        let mut value = scene_fx;
        if ui.checkbox(&mut value, tr!("All scene FX")).changed() {
            dirty |= app.run("reference.scene_fx", serde_json::json!({"namespace":namespace,"scene":scene,"enabled":value})).is_some();
        }
        let mut blur = scene_blur;
        if ui.checkbox(&mut blur, tr!("Scene Motion Blur")).changed() {
            dirty |= app.run("reference.scene_blur", serde_json::json!({"namespace":namespace,"scene":scene,"enabled":blur})).is_some();
        }
    });
    ui.separator();
    egui::ScrollArea::vertical().max_height(430.0).show(ui, |ui| {
        for (id, name, visible, motion, fx_stack) in layers {
            let effective_visible = host.scene_visibility.iter().find(|item| item.namespace == namespace && item.scene == scene && item.layer == id).map_or(visible, |item| item.visible);
            let effective_motion = host.scene_motion_blur.iter().find(|item| item.namespace == namespace && item.scene == scene && item.layer == id).map_or(motion, |item| item.enabled);
            let fx_gate = host.scene_fx.iter().find(|item| item.namespace == namespace && item.scene == scene && item.layer == Some(id) && item.instance.is_none()).is_none_or(|item| item.enabled);
            ui.push_id(id.0, |ui| {
                egui::CollapsingHeader::new(format!("{}  ·  {}", name, id.0)).default_open(fx_stack.iter().any(|fx| fx.enabled)).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let mut eye = effective_visible;
                        if ui.checkbox(&mut eye, tr!("Visible")).changed() {
                            dirty |= app.run("reference.scene_visibility", serde_json::json!({"namespace":namespace,"scene":scene,"layer":id.0,"visible":eye})).is_some();
                        }
                        let mut mb = effective_motion;
                        if ui.checkbox(&mut mb, tr!("Motion Blur")).changed() {
                            dirty |= app.run("reference.scene_motion_blur", serde_json::json!({"namespace":namespace,"scene":scene,"layer":id.0,"enabled":mb})).is_some();
                        }
                        let mut gate = fx_gate;
                        if ui.checkbox(&mut gate, tr!("Layer FX")).changed() {
                            dirty |= app.run("reference.scene_fx", serde_json::json!({"namespace":namespace,"scene":scene,"layer":id.0,"enabled":gate})).is_some();
                        }
                    });
                    for (index, fx) in fx_stack.iter().enumerate() {
                        let mut enabled = host.scene_fx.iter().find(|item| item.namespace == namespace && item.scene == scene && item.layer == Some(id) && item.instance == Some(fx.instance_id)).map_or(fx.enabled, |item| item.enabled);
                        if ui.checkbox(&mut enabled, format!("{}. {}  ·  #{}", index + 1, fx.package, fx.instance_id))
                            .on_hover_text(tr!("Override only this FX instance; source graph and parameters remain unchanged")).changed() {
                            dirty |= app.run("reference.scene_fx", serde_json::json!({"namespace":namespace,"scene":scene,"layer":id.0,"instance":fx.instance_id,"enabled":enabled})).is_some();
                        }
                    }
                });
            });
        }
    });
    if dirty {
        if let Some(view) = &mut app.reference_scene { view.refresh_overrides(&app.s.doc.references); }
    }
}

enum ReferenceToggle {
    Visibility(LayerId, bool),
    MotionBlur(LayerId, bool),
    LayerFx(LayerId, bool),
    OpenFxPanel,
}

pub fn show_timeline(app: &mut App, ui: &mut egui::Ui) {
    if unavailable(app) {
        ui.label(text(Type::Caption, tr!("Reference disabled — scene contents are temporarily hidden")));
        return;
    }
    let Some(mut preview) = app.reference_scene.as_mut().and_then(|view| view.timeline_session.take()) else { return; };
    let host_fx = app.s.doc.references.scene_fx.clone();
    let namespace_scene = app.reference_scene.as_ref().map(|view| (view.namespace.clone(), view.scene.clone()));
    let saved_selection = app.frame_sel.take();
    let saved_layer = app.tl_last_layer;
    // Never allow a file dropped on a reference Timeline to target the local document.
    app.drop.timeline = None;
    let saved_collapsed = std::mem::take(&mut app.tl_collapsed);
    if let Some(view) = &mut app.reference_scene {
        std::mem::swap(&mut app.tl_collapsed, &mut view.collapsed);
        preview.set_frame(view.frame);
    }
    std::mem::swap(&mut app.s, &mut preview);
    let canvas = ui.available_rect_before_wrap();
    ui.add_enabled_ui(false, |ui| crate::timeline::show_readonly_body(app, ui));
    // A read-only interaction layer on top of the normal painter. Only navigation is active:
    // frame seek, layer focus, folder folding and horizontal panning. No engine commands run.
    let changed_visibility = timeline_navigation(app, ui, canvas, &host_fx, namespace_scene.as_ref());
    std::mem::swap(&mut app.s, &mut preview);
    app.frame_sel = saved_selection;
    app.tl_last_layer = saved_layer;
    app.drop.timeline = None;
    if let Some(view) = &mut app.reference_scene {
        view.frame = preview.frame;
        view.timeline_session = Some(preview);
        std::mem::swap(&mut app.tl_collapsed, &mut view.collapsed);
    }
    app.tl_collapsed = saved_collapsed;
    if let Some(change) = changed_visibility {
        if matches!(&change, ReferenceToggle::OpenFxPanel) {
            app.fx_panel.open = true;
        } else {
            let target = app.reference_scene.as_ref().map(|v| (v.namespace.clone(), v.scene.clone()));
            if let Some((namespace, scene)) = target {
                let (cmd, layer, enabled, field) = match change {
                    ReferenceToggle::Visibility(layer, value) => ("reference.scene_visibility", layer, value, "visible"),
                    ReferenceToggle::MotionBlur(layer, value) => ("reference.scene_motion_blur", layer, value, "enabled"),
                    ReferenceToggle::LayerFx(layer, value) => ("reference.scene_fx", layer, value, "enabled"),
                    ReferenceToggle::OpenFxPanel => unreachable!(),
                };
                let params = if field == "visible" {
                    serde_json::json!({"namespace":namespace,"scene":scene,"layer":layer.0,"visible":enabled})
                } else {
                    serde_json::json!({"namespace":namespace,"scene":scene,"layer":layer.0,"enabled":enabled})
                };
                if app.run(cmd, params).is_some() {
                    if let Some(view) = &mut app.reference_scene { view.refresh_overrides(&app.s.doc.references); }
                }
            }
        }
    }
}

fn timeline_navigation(app: &mut App, ui: &mut egui::Ui, canvas: Rect, host_fx: &[anicraft_engine::doc::references::SceneFxOverride], namespace_scene: Option<&(String, String)>) -> Option<ReferenceToggle> {
    let mut change = None;
    let layer_width = crate::timeline::layer_column_width(app, canvas.width());
    let cell_width = app.tl_cell_w.clamp(*crate::timeline::CELL_RANGE.start(), *crate::timeline::CELL_RANGE.end());
    let ruler = Rect::from_min_max(pos2(canvas.left() + layer_width, canvas.top()), pos2(canvas.right(), canvas.top() + 24.0));
    let ruler_response = ui.interact(ruler, ui.scope_id().with("reference_frame_seek"), Sense::click_and_drag());
    if (ruler_response.clicked() || ruler_response.dragged()) && let Some(at) = ruler_response.interact_pointer_pos() {
        let padding = (22.0 * 0.5 - cell_width * 0.5).max(0.0) + 1.0 + app.prefs.timeline_start_gap;
        let frame = (((at.x - ruler.left() - padding) / cell_width + app.tl_scroll).floor().max(0.0) as u32)
            .min(app.s.frame_count().saturating_sub(1));
        app.s.set_frame(frame);
        if let Some(view) = &mut app.reference_scene { view.playing = false; }
    }

    // Folder disclosure controls and row selection occupy the same positions as the editable
    // Timeline's rows. The timeline itself remains disabled; these only change view state.
    // Snapshot the read-only row metadata before processing input. Holding `timeline` while
    // assigning app.s.layer would mutably borrow the same Session (E0506).
    let row_info: Vec<(LayerId, usize, f32, bool, bool, bool, bool, bool, bool)> = {
        let timeline = app.s.timeline();
        (0..timeline.layers.len())
            .filter(|&index| {
                if app.tl_only_active { timeline.layers[index].id == app.s.layer }
                else { !app.tl_collapsed.iter().any(|folder| timeline.is_inside(index, *folder)) }
            })
            .filter_map(|index| {
                let layer = timeline.layers.get(index)?;
                let supports_fx = !layer.editor_only && matches!(layer.kind, anicraft_engine::doc::LayerKind::Normal | anicraft_engine::doc::LayerKind::Folder);
                let allows_motion_blur = supports_fx;
                Some((layer.id, timeline.depth(index), crate::timeline::base_row_h(app.prefs.timeline_short_rows) * f32::from(layer.height()), layer.kind == anicraft_engine::doc::LayerKind::Folder, layer.visible, layer.motion_blur.enabled, allows_motion_blur, supports_fx, layer.fx_stack.iter().any(|fx| fx.enabled)))
            }).collect()
    };
    let first = app.tl_vscroll.floor().max(0.0) as usize;
    let mut y = canvas.top() + 24.0;
    for (i, (id, depth, height, folder, visible, motion_blur, allows_motion_blur, supports_fx, fx_enabled)) in row_info.iter().enumerate().skip(first) {
        if i > first && y + height > canvas.bottom() - 38.0 { break; }
        let mid = y + height * 0.5;
        // Matches the Eye icon drawn by Timeline's normal row renderer (TOGGLE = 24).
        let eye_x = canvas.left() + layer_width - 16.0 - 2.0 * (24.0 + 2.0);
        let eye_rect = Rect::from_center_size(pos2(eye_x, mid), vec2(22.0, height.min(22.0)));
        let eye = ui.interact(eye_rect, ui.scope_id().with(("reference_eye", id.0)), Sense::click());
        if eye.on_hover_text(tr!("Override referenced layer visibility in this document")).clicked() {
            change = Some(ReferenceToggle::Visibility(*id, !*visible));
        }
        crate::icons::paint(ui.painter(), Rect::from_center_size(eye_rect.center(), vec2(15.0, 15.0)),
            if *visible { Icon::Eye } else { Icon::EyeOff }, if *visible { T.text } else { T.text_faint });
        if *allows_motion_blur {
            let mb_x = eye_x - (24.0 + 2.0);
            let mb_rect = Rect::from_center_size(pos2(mb_x, mid), vec2(22.0, height.min(22.0)));
            let mb = ui.interact(mb_rect, ui.scope_id().with(("reference_mb", id.0)), Sense::click());
            if mb.on_hover_text(tr!("Override referenced layer Motion Blur (saved in host document)")).clicked() {
                change = Some(ReferenceToggle::MotionBlur(*id, !*motion_blur));
            }
            ui.painter().text(mb_rect.center(), egui::Align2::CENTER_CENTER, "MB", crate::theme::font(Type::DataSmall), if *motion_blur { T.accent_text } else { T.text_faint });
        }
        if *supports_fx {
            // Match the normal Timeline: Eye is k=2, MB k=3, FX k=4.
            let fx_rect = Rect::from_center_size(pos2(eye_x - 2.0 * (24.0 + 2.0), mid), vec2(22.0, height.min(22.0)));
            let fx = ui.interact(fx_rect, ui.scope_id().with(("reference_fx", id.0)), Sense::click());
            if fx.secondary_clicked() {
                app.s.layer = *id;
                change = Some(ReferenceToggle::OpenFxPanel);
            } else if fx.on_hover_text(tr!("Click to enable/disable this referenced layer's FX; right-click for individual FX")).clicked() {
                let current = namespace_scene.is_none_or(|(namespace, scene)| host_fx.iter().find(|entry| entry.namespace == *namespace && entry.scene == *scene && entry.layer == Some(*id) && entry.instance.is_none()).is_none_or(|entry| entry.enabled));
                change = Some(ReferenceToggle::LayerFx(*id, !current));
            }
            ui.painter().text(fx_rect.center(), egui::Align2::CENTER_CENTER, "FX", crate::theme::font(Type::DataSmall), if *fx_enabled { T.accent_text } else { T.text_faint });
        }
        if *folder {
            let x = canvas.left() + 18.0 + *depth as f32 * 14.0;
            let chevron = Rect::from_center_size(pos2(x, mid), vec2(20.0, height.min(22.0)));
            let response = ui.interact(chevron, ui.scope_id().with(("ref_folder", id.0)), Sense::click());
            if response.clicked() && !app.tl_collapsed.remove(id) { app.tl_collapsed.insert(*id); }
        }
        let name_end = app.s.timeline().layer(*id).map_or(eye_x - 12.0, |layer| {
            let onion = !matches!(layer.kind, anicraft_engine::doc::LayerKind::Camera | anicraft_engine::doc::LayerKind::Folder);
            let attach = app.s.timeline().camera_layer().is_some() && app.s.editing.is_empty() && crate::layer_depth::has_depth(layer.kind);
            let extra = 2 * (*allows_motion_blur as usize) + (onion as usize) + (layer.has_sounds() as usize) + (attach as usize);
            eye_x - extra as f32 * (24.0 + 2.0) - 12.0
        });
        let name = Rect::from_min_max(pos2(canvas.left() + 36.0 + *depth as f32 * 14.0, y), pos2(name_end, y + height));
        if name.is_positive() && ui.interact(name, ui.scope_id().with(("ref_layer", id.0)), Sense::click()).clicked() {
            app.s.layer = *id;
        }
        y += height;
    }

    // The normal read-only grid can also be panned along time by dragging its footer track.
    let footer = Rect::from_min_max(pos2(canvas.left() + layer_width, canvas.bottom() - 38.0), pos2((canvas.right() - 168.0).max(canvas.left() + layer_width), canvas.bottom()));
    if footer.width() > 12.0 {
        let response = ui.interact(footer, ui.scope_id().with("ref_timeline_pan"), Sense::drag());
        if response.dragged() {
            let movement = ui.input(|input| input.pointer.delta().x);
            app.tl_scroll = (app.tl_scroll - movement / cell_width).max(0.0);
        }
    }
    change
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_navigation_uses_its_own_session_and_clamps_frames() {
        let host = anicraft_engine::Session::new(Document::default());
        let source = Document::default();
        let mut reference = ReferenceSceneView::new("external", "Scene 1", source, 0);
        assert_eq!(reference.timeline_session.as_ref().map(|session| session.frame), Some(0));
        reference.seek(u32::MAX);
        assert_eq!(reference.frame, reference.frames().saturating_sub(1));
        assert_eq!(reference.timeline_session.as_ref().map(|session| session.frame), Some(reference.frame));
        assert_eq!(host.scene, 0);
        assert_eq!(host.frame, 0);
    }

    #[test]
    fn source_layer_visibility_is_reversible_without_editing_foreign_document() {
        let source = Document::default();
        let scene = source.scenes[0].name.clone();
        let layer = source.timeline(0).layers[0].id;
        let mut view = ReferenceSceneView::new("shots", &scene, source.clone(), 0);
        let mut refs = References::default();
        refs.scene_visibility.push(anicraft_engine::doc::references::SceneLayerVisibility {
            namespace: "shots".into(), scene: scene.clone(), layer, visible: false,
        });
        view.refresh_overrides(&refs);
        assert!(!view.document.timeline(0).layers[0].visible);
        assert!(view.source_document.timeline(0).layers[0].visible);
        refs.scene_visibility[0].visible = true;
        view.refresh_overrides(&refs);
        assert!(view.document.timeline(0).layers[0].visible);
        assert!(source.timeline(0).layers[0].visible);
    }

    #[test]
    fn reference_fx_overrides_are_host_only_and_reversible() {
        use anicraft_engine::doc::{LayerFx, references::SceneFxOverride};
        let mut source = Document::default();
        let scene = source.scenes[0].name.clone();
        let id = source.timeline(0).layers[0].id;
        source.timeline_mut(0).layer_mut(id).unwrap().fx_stack.push(LayerFx {
            instance_id: 9, package: "anicraft.builtin.tint".into(), enabled: true, parameters: Default::default(),
        });
        let mut view = ReferenceSceneView::new("shots", &scene, source.clone(), 0);
        let mut refs = References::default();
        view.refresh_overrides(&refs);
        assert!(view.document.timeline(0).layer(id).unwrap().fx_stack[0].enabled);
        refs.scene_fx.push(SceneFxOverride { namespace: "shots".into(), scene: scene.clone(), layer: Some(id), instance: None, enabled: false });
        view.refresh_overrides(&refs);
        assert!(!view.document.timeline(0).layer(id).unwrap().fx_stack[0].enabled);
        assert!(view.source_document.timeline(0).layer(id).unwrap().fx_stack[0].enabled);
        refs.scene_fx[0].enabled = true;
        view.refresh_overrides(&refs);
        assert!(view.document.timeline(0).layer(id).unwrap().fx_stack[0].enabled);
        assert!(source.timeline(0).layer(id).unwrap().fx_stack[0].enabled);
    }

    #[test]
    fn native_reference_preview_recognizes_gpu_only_fx() {
        use anicraft_engine::doc::LayerFx;
        let mut doc = Document::default();
        assert!(!reference_needs_gpu_fx(&doc, 0));
        let id = doc.timeline(0).layers[0].id;
        doc.timeline_mut(0).layer_mut(id).unwrap().fx_stack.push(LayerFx {
            instance_id: 9, package: "custom.wgsl.example".into(), enabled: true, parameters: Default::default(),
        });
        assert!(reference_needs_gpu_fx(&doc, 0));
        doc.timeline_mut(0).layer_mut(id).unwrap().fx_stack[0].enabled = false;
        assert!(!reference_needs_gpu_fx(&doc, 0));
    }

    #[test]
    fn creating_extension_from_reference_view_switches_to_editable_scene() {
        let ctx = egui::Context::default();
        let document = Document::default();
        let session = anicraft_engine::Session::new(document.clone());
        let mut app = App::with_context(&ctx, session, None);
        app.reference_scene = Some(ReferenceSceneView::new("shots", "Source", document, 0));
        assert!(create_extended(&mut app, serde_json::json!({"kind":"local","scene":0})));
        assert!(app.reference_scene.is_none(), "new extension should not remain in the source preview");
        assert!(app.s.doc.scenes[app.s.scene].extension.is_some(), "new scene must be an editable extension");
    }

    #[test]
    fn extended_scene_selector_displays_source_namespace() {
        let ctx = egui::Context::default();
        let session = anicraft_engine::Session::new(Document::default());
        let mut app = App::with_context(&ctx, session, None);
        assert!(create_extended(&mut app, serde_json::json!({"kind":"local","scene":0})));
        assert_eq!(extension_origin_label(&app).as_deref(), Some("local:Scene 1"));
        let extension = std::sync::Arc::make_mut(&mut app.s.doc.scenes[app.s.scene]).extension.as_mut().unwrap();
        extension.source = anicraft_engine::doc::SceneSource::Referenced { namespace: "shots".into(), scene: "Source".into() };
        assert_eq!(extension_origin_label(&app).as_deref(), Some("shots:Source"));
    }

    #[test]
    fn referenced_scene_playback_wraps_within_source_scene() {
        let mut reference = ReferenceSceneView::new("external", "Scene 1", Document::default(), 0);
        reference.playing = true;
        reference.tick(0.0);
        reference.tick(0.1);
        assert!(reference.frame < reference.frames());
        assert_eq!(reference.timeline_session.as_ref().map(|session| session.frame), Some(reference.frame));
    }
}
