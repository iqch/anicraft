//! Inspect externally referenced scenes using the same Stage navigation and Timeline renderer.
//! Reference documents are loaded into an isolated read-only preview session: commands and
//! changes in the host Session are never directed at a reference during inspection.

use crate::a11y::{self, Named};
use crate::app::App;
use crate::dock::Panel;
use crate::icons::Icon;
use crate::theme::{text, Type, T};
use anicraft_engine::doc::{Document, LayerId};
use egui::{self, Color32, Key, Modifiers, PointerButton, Rect, Sense, Stroke, StrokeKind, pos2, vec2};

pub struct ReferenceSceneView {
    pub namespace: String,
    pub scene: String,
    pub document: Document,
    pub scene_index: usize,
    pub frame: u32,
    /// Separate document state for the normal Timeline renderer; never the host's Session.
    timeline_session: Option<anicraft_engine::Session>,
    pub zoom: f32,
    pub pan: egui::Vec2,
    fit: bool,
    fitted: Option<(egui::Vec2, f32)>,
    rendered: Option<(u32, f32, egui::TextureHandle)>,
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
            namespace: namespace.to_owned(), scene: scene.to_owned(), document, scene_index,
            frame: 0, timeline_session: Some(timeline_session),
            zoom: 1.0, pan: egui::Vec2::ZERO, fit: true, fitted: None,
            rendered: None, playing: false, last_tick: None, frame_fraction: 0.0,
            collapsed: Default::default(),
        }
    }

    pub fn invalidate_render(&mut self) { self.rendered = None; }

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
    let mut doc = match anicraft_engine::format::load(&path) {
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
    // The same visibility overlay is applied to the inspector, linked MovieClips,
    // Sequence Editor and export; source files remain untouched.
    anicraft_engine::doc::references::apply_scene_visibility(
        &mut std::sync::Arc::make_mut(&mut doc.scenes[index]).timeline,
        &app.s.doc.references.scene_visibility, namespace, scene,
    );
    anicraft_engine::doc::references::apply_scene_motion_blur(
        &mut std::sync::Arc::make_mut(&mut doc.scenes[index]).timeline,
        &app.s.doc.references.scene_motion_blur, namespace, scene,
    );
    app.reference_scene = Some(ReferenceSceneView::new(namespace, scene, doc, index));
    app.playing = false;
    app.frame_sel = None;
    app.tl_scroll = 0.0;
    app.tl_vscroll = 0.0;
    app.show_panel(Panel::Timeline);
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

pub fn scene_dropdown_compact(app: &mut App, ui: &mut egui::Ui, salt: &str, width: f32) {
    scene_dropdown_impl(app, ui, salt, Some(width));
}

fn scene_dropdown_impl(app: &mut App, ui: &mut egui::Ui, salt: &str, width: Option<f32>) {
    let shown = app.reference_scene.as_ref().map_or_else(
        || app.s.doc.scenes.get(app.s.scene).map_or_else(|| tr!("Scene").to_owned(), |s| s.name.clone()),
        |view| format!("{}:{}", view.namespace, view.scene),
    );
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
        let local = app.s.doc.scenes.iter().enumerate().map(|(i, s)| (i, s.name.clone(), s.frame_count())).collect::<Vec<_>>();
        for (index, name, frames) in local {
            let selected = app.reference_scene.is_none() && app.s.scene == index;
            if ui.selectable_label(selected, format!("{}  ·  {} f", name, frames)).clicked() {
                select_local(app, index); ui.close();
            }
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
                });
            }
        }
        if app.reference_scene.is_none() {
            ui.separator();
            for id in ["scene.new", "scene.duplicate", "scene.rename", "scene.delete", "scene.move_up", "scene.move_down"] {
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
        ui.label(text(Type::Caption, tr!("Reference disabled — enable it in Reference Manager to restore this scene")));
        return;
    }
    let Some(view) = app.reference_scene.as_mut() else { return; };
    view.tick(ui.input(|input| input.time));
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
    if view.rendered.as_ref().is_none_or(|(frame, scale, _)| *frame != view.frame || (*scale - render_scale).abs() > 0.0001) {
        let target = anicraft_engine::render::View::stage(&view.document, render_scale);
        let result = if temporal {
            let absolute = view.document.scene_start(view.scene_index).saturating_add(view.frame);
            anicraft_engine::render::motion_blur::render_view_motion_blur_with_filters(&view.document, absolute, &target, true, app.preview_fx)
        } else {
            let mut display = anicraft_engine::doc::evaluate_scene_camera(&view.document, view.scene_index, view.frame);
            if !app.preview_fx {
                for group in &mut display.groups { group.filters = std::sync::Arc::from(Vec::new()); }
            }
            anicraft_engine::render::render(&display, &target).map(|(pixels, _)| pixels)
        };
        match result {
            Ok(pixels) => {
                let image = egui::ColorImage::from_rgba_premultiplied([pixels.width as usize, pixels.height as usize], &pixels.to_premul_rgba8());
                view.rendered = Some((view.frame, render_scale, ui.ctx().load_texture("anicraft-reference-scene", image, egui::TextureOptions::LINEAR)));
            }
            Err(error) => {
                view.rendered = None;
                painter.text(canvas.center(), egui::Align2::CENTER_CENTER, error.to_string(), crate::theme::font(Type::Caption), T.error);
            }
        }
    }
    if let Some((_, _, texture)) = &view.rendered {
        painter.image(texture.id(), screen, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    }
    painter.rect_stroke(screen, 0.0, Stroke::new(1.0, T.border), StrokeKind::Inside);
    let notice = Rect::from_min_size(canvas.left_top() + vec2(8.0, 8.0), vec2(154.0, 23.0));
    painter.rect_filled(notice, T.rc(), T.panel_alt);
    painter.text(notice.center(), egui::Align2::CENTER_CENTER, tr!("Reference · read only"), crate::theme::font(Type::Caption), T.text_dim);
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
            ui.label(text(Type::Caption, tr!("Read only")));
            ui.spacing_mut().slider_width = 60.0;
            ui.add(egui::Slider::new(&mut zoom, crate::timeline::CELL_RANGE).show_value(false)).on_hover_text(tr!("Frame zoom"));
        });
    });
    app.tl_cell_w = zoom;
    app.tl_header_spill = output.content_size.x - output.inner_rect.width();
}

/// The exact Timeline grid drawing code is reused, with a separate Session and disabled edits.
/// The local Session and its undo state are restored before this function returns.
enum ReferenceToggle {
    Visibility(LayerId, bool),
    MotionBlur(LayerId, bool),
}

pub fn show_timeline(app: &mut App, ui: &mut egui::Ui) {
    if unavailable(app) {
        ui.label(text(Type::Caption, tr!("Reference disabled — scene contents are temporarily hidden")));
        return;
    }
    let Some(mut preview) = app.reference_scene.as_mut().and_then(|view| view.timeline_session.take()) else { return; };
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
    let changed_visibility = timeline_navigation(app, ui, canvas);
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
        let target = app.reference_scene.as_ref().map(|v| (v.namespace.clone(), v.scene.clone()));
        if let Some((namespace, scene)) = target {
            let (cmd, layer, enabled, field) = match change {
                ReferenceToggle::Visibility(layer, value) => ("reference.scene_visibility", layer, value, "visible"),
                ReferenceToggle::MotionBlur(layer, value) => ("reference.scene_motion_blur", layer, value, "enabled"),
            };
            let params = if field == "visible" {
                serde_json::json!({"namespace":namespace,"scene":scene,"layer":layer.0,"visible":enabled})
            } else {
                serde_json::json!({"namespace":namespace,"scene":scene,"layer":layer.0,"enabled":enabled})
            };
            if app.run(cmd, params).is_some() {
                if let Some(view) = &mut app.reference_scene {
                    let index = view.scene_index;
                    if let Some(source_layer) = std::sync::Arc::make_mut(&mut view.document.scenes[index]).timeline.layer_mut(layer) {
                        if field == "visible" { source_layer.visible = enabled; }
                        else { source_layer.motion_blur.enabled = enabled; }
                    }
                    if let Some(session) = &mut view.timeline_session {
                        if let Some(preview_layer) = std::sync::Arc::make_mut(&mut session.doc.scenes[index]).timeline.layer_mut(layer) {
                            if field == "visible" { preview_layer.visible = enabled; }
                            else { preview_layer.motion_blur.enabled = enabled; }
                        }
                    }
                    view.rendered = None;
                }
            }
        }
    }
}

fn timeline_navigation(app: &mut App, ui: &mut egui::Ui, canvas: Rect) -> Option<ReferenceToggle> {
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
    let row_info: Vec<(LayerId, usize, f32, bool, bool, bool, bool)> = {
        let timeline = app.s.timeline();
        (0..timeline.layers.len())
            .filter(|&index| {
                if app.tl_only_active { timeline.layers[index].id == app.s.layer }
                else { !app.tl_collapsed.iter().any(|folder| timeline.is_inside(index, *folder)) }
            })
            .filter_map(|index| {
                let layer = timeline.layers.get(index)?;
                let allows_motion_blur = matches!(layer.kind, anicraft_engine::doc::LayerKind::Normal | anicraft_engine::doc::LayerKind::Armature | anicraft_engine::doc::LayerKind::Folder);
                Some((layer.id, timeline.depth(index), crate::timeline::base_row_h(app.prefs.timeline_short_rows) * f32::from(layer.height()), layer.kind == anicraft_engine::doc::LayerKind::Folder, layer.visible, layer.motion_blur.enabled, allows_motion_blur))
            }).collect()
    };
    let first = app.tl_vscroll.floor().max(0.0) as usize;
    let mut y = canvas.top() + 24.0;
    for (i, (id, depth, height, folder, visible, motion_blur, allows_motion_blur)) in row_info.iter().enumerate().skip(first) {
        if i > first && y + height > canvas.bottom() - 38.0 { break; }
        let mid = y + height * 0.5;
        // Matches the Eye icon drawn by Timeline's normal row renderer (TOGGLE = 24).
        let eye_x = canvas.left() + layer_width - 16.0 - 2.0 * (24.0 + 2.0);
        let eye_rect = Rect::from_center_size(pos2(eye_x, mid), vec2(22.0, height.min(22.0)));
        let eye = ui.interact(eye_rect, ui.scope_id().with(("reference_eye", id.0)), Sense::click());
        if eye.on_hover_text(tr!("Toggle referenced layer visibility (saved in this document)")).clicked() {
            change = Some(ReferenceToggle::Visibility(*id, !*visible));
        }
        if *allows_motion_blur {
            let mb_x = eye_x - (24.0 + 2.0);
            let mb_rect = Rect::from_center_size(pos2(mb_x, mid), vec2(22.0, height.min(22.0)));
            let mb = ui.interact(mb_rect, ui.scope_id().with(("reference_mb", id.0)), Sense::click());
            if mb.on_hover_text(tr!("Override referenced layer Motion Blur (saved in host document)")).clicked() {
                change = Some(ReferenceToggle::MotionBlur(*id, !*motion_blur));
            }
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
    fn referenced_scene_playback_wraps_within_source_scene() {
        let mut reference = ReferenceSceneView::new("external", "Scene 1", Document::default(), 0);
        reference.playing = true;
        reference.tick(0.0);
        reference.tick(0.1);
        assert!(reference.frame < reference.frames());
        assert_eq!(reference.timeline_session.as_ref().map(|session| session.frame), Some(reference.frame));
    }
}
