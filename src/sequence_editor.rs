//! Separate non-linear Sequence Editor. This window never changes a scene's authored timeline.
//! All changes go through undoable engine commands; the preview uses the CPU renderer.

use crate::app::App;
use crate::a11y::Named;
use crate::theme::{text, Type, T};
use anicraft_engine::sequence_eval::{SequenceResolver, render_sequence};
use egui::{self, TextureHandle, TextureOptions};
use serde_json::json;

#[derive(Default)]
pub struct SequenceEditor {
    resolver: SequenceResolver,
    selected: Option<u64>,
    playhead: u32,
    pixels_per_frame: f32,
    symbol_namespace: String,
    symbol_path: String,
    scene_namespace: String,
    scene_path: String,
    external_name: String,
    chosen_namespace: String,
    retime_text: String,
    preview: Option<TextureHandle>,
    preview_at: Option<(u32, u64)>,
    warnings: Vec<String>,
    export_kind: String,
    export_path: String,
}

fn sequence_change(app: &mut App, id: u64, key: &str, value: serde_json::Value) {
    let mut params = json!({"id": id});
    params[key] = value;
    app.run("sequence.clip_update", params);
}

fn field(ui: &mut egui::Ui, value: &mut String, name: &str) -> egui::Response {
    ui.label(name);
    let width = (ui.available_width().min(ui.clip_rect().right() - ui.cursor().left()) - 16.0).clamp(1.0, 280.0);
    ui.add(egui::TextEdit::singleline(value).desired_width(width)).named(name)
}

impl SequenceEditor {
    fn invalidate(&mut self) { self.preview_at = None; }

    fn preview(&mut self, app: &App, ui: &mut egui::Ui) {
        let stamp = (self.playhead, app.s.revision);
        if self.preview_at != Some(stamp) {
            self.preview_at = Some(stamp);
            let stage = &app.s.doc.stage;
            let scale = 480.0 / stage.width.max(1) as f32;
            match render_sequence(&app.s.doc, app.s.path.as_deref(), self.playhead, scale, &mut self.resolver) {
                Ok((pm, warnings)) => {
                    self.warnings = warnings;
                    let image = egui::ColorImage::from_rgba_unmultiplied([pm.width as usize, pm.height as usize], &pm.to_rgba8());
                    self.preview = Some(ui.ctx().load_texture("anicraft-sequence-preview", image, TextureOptions::LINEAR));
                }
                Err(error) => {
                    self.preview = None;
                    self.warnings = vec![error.to_string()];
                }
            }
        }
        if let Some(texture) = &self.preview {
            let source = texture.size_vec2();
            let max_width = ui.available_width().min(ui.clip_rect().right() - ui.cursor().left()).min(480.0).max(1.0);
            ui.image((texture.id(), source * (max_width / source.x.max(1.0))));
        }
        for warning in &self.warnings {
            ui.label(text(Type::Caption, warning).color(T.error));
        }
    }

    fn references(&mut self, app: &mut App, ui: &mut egui::Ui) {
        crate::theme::section_closed(ui, "sequence_symbol_libraries", crate::theme::Section::Rule, tr!("External symbol libraries"), None, |ui| {
            for link in &app.s.doc.references.symbol_libraries {
                ui.label(text(Type::Path, format!("{} :: {}", link.namespace, link.path)));
            }
            field(ui, &mut self.symbol_namespace, tr!("Namespace"));
            field(ui, &mut self.symbol_path, tr!("File"));
            ui.horizontal_wrapped(|ui| {
                #[cfg(not(target_arch = "wasm32"))]
                if ui.button(tr!("Browse…")).clicked()
                    && let Some(path) = crate::platform::native_file_dialog(|| crate::platform::file_picker().add_filter("AniCraft", &["anicraft"]).pick_file()) {
                    self.symbol_path = path.display().to_string();
                }
            });
            if ui.add(egui::Button::new(tr!("Link symbol library")).wrap()).clicked() {
                app.run("reference.add", json!({"kind":"symbols", "namespace":self.symbol_namespace, "path":self.symbol_path}));
                self.invalidate();
            }
        });
        crate::theme::section_closed(ui, "sequence_external_scenes", crate::theme::Section::Rule, tr!("External scenes"), None, |ui| {
            for link in &app.s.doc.references.scenes {
                ui.label(text(Type::Path, format!("{} :: {}", link.namespace, link.path)));
            }
            field(ui, &mut self.scene_namespace, tr!("Namespace"));
            field(ui, &mut self.scene_path, tr!("File"));
            ui.horizontal_wrapped(|ui| {
                #[cfg(not(target_arch = "wasm32"))]
                if ui.button(tr!("Browse…")).clicked()
                    && let Some(path) = crate::platform::native_file_dialog(|| crate::platform::file_picker().add_filter("AniCraft", &["anicraft"]).pick_file()) {
                    self.scene_path = path.display().to_string();
                }
            });
            if ui.add(egui::Button::new(tr!("Link scenes")).wrap()).clicked() {
                app.run("reference.add", json!({"kind":"scenes", "namespace":self.scene_namespace, "path":self.scene_path}));
                self.resolver.clear();
                self.invalidate();
            }
        });
    }

    fn add_clips(&mut self, app: &mut App, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.menu_button(tr!("Add local scene"), |ui| {
                let choices: Vec<_> = app.s.doc.scenes.iter().enumerate().map(|(i, s)| (i, s.name.clone(), s.frame_count())).collect();
                for (scene, name, length) in choices {
                    if ui.button(&name).clicked() {
                        let start = app.s.doc.sequence.frame_count();
                        app.run("sequence.clip_add", json!({"name":name,"source":{"kind":"local","scene":scene},"start":start,"length":length,"source_in":0,"source_out":length}));
                        self.invalidate();
                        ui.close();
                    }
                }
            });
        });
        field(ui, &mut self.chosen_namespace, tr!("External namespace"));
        field(ui, &mut self.external_name, tr!("Scene"));
        ui.horizontal_wrapped(|ui| {
            if ui.add(egui::Button::new(tr!("Add referenced scene")).wrap()).clicked() {
                let start = app.s.doc.sequence.frame_count();
                let namespace = self.chosen_namespace.clone();
                let scene = self.external_name.clone();
                app.run("sequence.clip_add", json!({"name":scene,"source":{"kind":"referenced","namespace":namespace,"scene":scene},"start":start,"length":24}));
                self.invalidate();
            }
            if ui.button(tr!("Refresh sources")).clicked() {
                self.resolver.clear();
                self.invalidate();
            }
        });
    }

    fn tracks(&mut self, app: &mut App, ui: &mut egui::Ui) {
        let max_track = app.s.doc.sequence.clips.iter().map(|clip| clip.track).max().unwrap_or(0).min(16);
        let zoom = if self.pixels_per_frame <= 0.0 { 5.0 } else { self.pixels_per_frame };
        let all = app.s.doc.sequence.clips.clone();
        let total = app.s.doc.sequence.frame_count().saturating_add(30).max(120);
        let mut moved = Vec::new();
        ui.vertical(|ui| {
            ui.spacing_mut().slider_width = 64.0;
            ui.label(tr!("Zoom"));
            ui.add(egui::Slider::new(&mut self.pixels_per_frame, 2.0..=30.0).show_value(false)).named(tr!("Sequence zoom"));
            ui.label(text(Type::Key, trn!("{n} frame", "{n} frames", total)));
        });
        let track_width = ui.available_width().min(ui.clip_rect().right() - ui.cursor().left()).max(1.0);
        egui::ScrollArea::horizontal().id_salt("sequence_tracks").max_width(track_width).show(ui, |ui| {
            let width = (total as f32 * zoom).min(100_000.0);
            for track in (0..=max_track.saturating_add(1)).rev() {
                ui.horizontal(|ui| {
                    ui.label(text(Type::Key, format!("T{track:02}")));
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 30.0), egui::Sense::hover());
                    ui.painter().rect_filled(rect, T.rc(), T.field);
                    for clip in all.iter().filter(|clip| clip.track == track) {
                        let start = rect.min.x + clip.start as f32 * zoom;
                        let end = rect.min.x + clip.end() as f32 * zoom;
                        let clip_rect = egui::Rect::from_min_max(egui::pos2(start, rect.min.y + 2.0), egui::pos2(end, rect.max.y - 2.0));
                        let response = ui.interact(clip_rect, ui.scope_id().with(("seqclip",clip.id)), egui::Sense::click_and_drag());
                        let fill = if Some(clip.id) == self.selected { T.accent } else { T.span };
                        ui.painter().rect_filled(clip_rect, T.rc(), fill);
                        ui.painter().text(clip_rect.left_center() + egui::vec2(6.0, 0.0), egui::Align2::LEFT_CENTER, &clip.name, crate::theme::font(Type::Caption), T.ink);
                        if response.clicked() { self.selected = Some(clip.id); self.retime_text = serde_json::to_string_pretty(&clip.retime).unwrap_or_default(); }
                        if response.drag_stopped() {
                            let frames = (response.drag_delta().x / zoom).round() as i64;
                            let at = (i64::from(clip.start) + frames).clamp(0, i64::from(anicraft_engine::doc::references::MAX_SEQUENCE_FRAMES));
                            moved.push((clip.id, at as u32));
                            self.selected = Some(clip.id);
                        }
                        response.on_hover_text(tr!("Drag to move. Select to edit timing and trims below."));
                    }
                    let head_x = rect.min.x + self.playhead as f32 * zoom;
                    ui.painter().vline(head_x, rect.y_range(), egui::Stroke::new(1.0, T.playhead));
                });
            }
        });
        for (id, start) in moved { sequence_change(app, id, "start", json!(start)); self.invalidate(); }
    }

    fn selected_clip(&mut self, app: &mut App, ui: &mut egui::Ui) {
        let Some(mut clip) = self.selected.and_then(|id| app.s.doc.sequence.clips.iter().find(|c| c.id == id).cloned()) else { return };
        ui.separator();
        ui.label(text(Type::Label, tr!("Selected clip")));
        let mut changed = false;
        changed |= field(ui, &mut clip.name, tr!("Name")).lost_focus();
        ui.horizontal_wrapped(|ui| {
            ui.label(tr!("Track"));
            changed |= ui.add(crate::numeric_drag::DragValue::new(&mut clip.track).range(0..=127)).named(tr!("Track")).changed();
            ui.label(tr!("Position"));
            changed |= ui.add(crate::numeric_drag::DragValue::new(&mut clip.start).range(0..=9_000_000)).named(tr!("Position")).changed();
            ui.label(tr!("Duration"));
            changed |= ui.add(crate::numeric_drag::DragValue::new(&mut clip.length).range(1..=1_000_000)).named(tr!("Duration")).changed();
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(tr!("Source in"));
            changed |= ui.add(crate::numeric_drag::DragValue::new(&mut clip.source_in).speed(0.25).range(0.0..=9_000_000.0)).named(tr!("Source in")).changed();
            ui.label(tr!("Source out"));
            changed |= ui.add(crate::numeric_drag::DragValue::new(&mut clip.source_out).speed(0.25).range(0.0..=9_000_000.0)).named(tr!("Source out")).changed();
            ui.label(tr!("Speed"));
            changed |= ui.add(crate::numeric_drag::DragValue::new(&mut clip.speed).speed(0.05).range(-100.0..=100.0)).named(tr!("Speed")).changed();
            ui.label(tr!("Opacity"));
            ui.spacing_mut().slider_width = 56.0;
            changed |= crate::a11y::slider(ui, &mut clip.opacity, 0.0..=1.0, tr!("Opacity"), Default::default()).changed();
        });
        if changed {
            app.run("sequence.clip_update", json!({"id":clip.id,"name":clip.name,"track":clip.track,"start":clip.start,"length":clip.length,"source_in":clip.source_in,"source_out":clip.source_out,"speed":clip.speed,"opacity":clip.opacity}));
            self.invalidate();
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(tr!("Time-warp keys (JSON)"));
            if ui.button(tr!("Apply retime")).clicked() {
                match serde_json::from_str::<serde_json::Value>(&self.retime_text) {
                    Ok(keys) => { sequence_change(app, clip.id, "retime", keys); self.invalidate(); }
                    Err(e) => app.status_err(tr!("Invalid time-warp JSON: {error}", error = e)),
                }
            }
            if ui.button(tr!("Delete clip")).clicked() {
                app.run("sequence.clip_remove", json!({"id":clip.id}));
                self.selected = None;
                self.invalidate();
            }
        });
        ui.add(egui::TextEdit::multiline(&mut self.retime_text).desired_rows(3).desired_width(ui.available_width())).named(tr!("Time-warp keys (JSON)"));
    }

    /// Export the actual non-linear edit, not the authored movie in scene order.
    fn export_controls(&mut self, app: &mut App, ui: &mut egui::Ui) {
        ui.separator();
        ui.label(text(Type::Label, tr!("Export sequence")));
        if self.export_kind.is_empty() { self.export_kind = "webm".into(); }
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("sequence-export-format")
                .selected_text(self.export_kind.as_str())
                .show_ui(ui, |ui| {
                    for (name, label) in [
                        ("webm", tr!("WebM video")), ("mp4", tr!("MP4 video")),
                        ("gif", tr!("Animated GIF")), ("apng", tr!("Animated PNG")),
                        ("webp", tr!("Animated WebP")), ("png_sequence", tr!("PNG sequence")),
                        ("sprite_sheet", tr!("Sprite sheet")), ("png", tr!("PNG frame")), ("svg", tr!("SVG frame")),
                    ] { ui.selectable_value(&mut self.export_kind, name.into(), label); }
                }).response.set_name(tr!("Export format"));
        });
        field(ui, &mut self.export_path, tr!("Destination"));
        ui.horizontal_wrapped(|ui| {
            #[cfg(not(target_arch = "wasm32"))]
            if ui.button(tr!("Browse…")).clicked() {
                let file = if self.export_kind == "png_sequence" {
                    crate::platform::native_file_dialog(|| crate::platform::file_picker().pick_folder())
                } else {
                    let ext = match self.export_kind.as_str() {
                        "apng" | "sprite_sheet" | "png" => "png",
                        "webm" => "webm", "mp4" => "mp4", "gif" => "gif",
                        "webp" => "webp", "svg" => "svg", _ => "png",
                    };
                    crate::platform::native_file_dialog(|| crate::platform::file_picker().add_filter(tr!("Export"), &[ext]).save_file())
                };
                if let Some(file) = file { self.export_path = file.display().to_string(); }
            }
        });
        ui.horizontal_wrapped(|ui| {
            let has_clips = !app.s.doc.sequence.clips.is_empty();
            if ui.add_enabled(has_clips && !self.export_path.trim().is_empty(), egui::Button::new(tr!("Export sequence")).wrap()).clicked() {
                let kind = self.export_kind.as_str();
                let command = match kind {
                    "webm" | "mp4" => "file.export_video",
                    "gif" => "file.export_gif",
                    "apng" => "file.export_apng",
                    "webp" => "file.export_webp",
                    "png_sequence" => "file.export_png_sequence",
                    "sprite_sheet" => "file.export_sprite_sheet",
                    "png" => "file.export_png",
                    "svg" => "file.export_svg",
                    _ => "file.export_png_sequence",
                };
                let field = if kind == "png_sequence" { "dir" } else { "path" };
                let mut params = json!({"source": "sequence", "audio": false, "frame": self.playhead.min(app.s.doc.sequence.frame_count().saturating_sub(1))});
                params[field] = json!(self.export_path);
                app.request(command, params);
            }
            if ui.add_enabled(has_clips, egui::Button::new(tr!("Publish sequence")).wrap()).on_hover_text(tr!("Publish sequence with enabled formats")).clicked() {
                app.request("file.publish", json!({"source": "sequence"}));
            }
        });
        ui.label(text(Type::Caption, tr!("Sequence export uses the montage timing, trims and overlaps. Video is currently silent; HTML, Lottie and soundtrack publish are skipped.")));
    }

    fn draw(&mut self, app: &mut App, ui: &mut egui::Ui) {
        ui.label(text(Type::Caption, tr!("Referenced documents remain independent. The sequence is separate from the authored scenes.")));
        self.references(app, ui);
        ui.separator();
        self.add_clips(app, ui);
        ui.separator();
        self.tracks(app, ui);
        self.selected_clip(app, ui);
        ui.separator();
        let duration = app.s.doc.sequence.frame_count();
        ui.vertical(|ui| {
            ui.spacing_mut().slider_width = 64.0;
            ui.label(tr!("Sequence frame"));
            if crate::a11y::slider(ui, &mut self.playhead, 0..=duration.max(1), tr!("Sequence frame"), Default::default()).changed() { self.invalidate(); }
        });
        self.preview(app, ui);
        self.export_controls(app, ui);
    }
}

/// Dock panel content; the normal dock UI owns its tabs, floating windows and visibility.
pub fn panel(app: &mut App, ui: &mut egui::Ui) {
    let mut state = std::mem::take(&mut app.sequence_editor);
    let width = ui.available_width();
    egui::ScrollArea::vertical().id_salt("sequence-editor-dock").max_width(width).auto_shrink([false, false]).show(ui, |ui| {
        ui.set_max_width(width);
        state.draw(app, ui);
    });
    app.sequence_editor = state;
}

