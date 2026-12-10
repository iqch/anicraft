//! Reference management. Catalogs are persisted metadata; linked artwork remains external.
//! External source folders/symbols open this manager via the Library's context menu.

use crate::app::App;
use crate::theme::{text, Type, T};
use anicraft_engine::doc::{ElementId, ElementKind, LayerId};
use egui::{self, Context};
use serde_json::json;

#[derive(Clone, Copy, PartialEq, Eq)]
enum RefKind { Symbols, Scenes }
impl RefKind {
    fn key(self) -> &'static str { match self { Self::Symbols => "symbols", Self::Scenes => "scenes" } }
    fn label(self) -> &'static str { match self { Self::Symbols => tr!("Symbol library"), Self::Scenes => tr!("Scenes and symbols") } }
    fn mark(self) -> &'static str { match self { Self::Symbols => "▣", Self::Scenes => "🎬" } }
}

#[derive(Default)]
pub struct ReferencesEditor {
    pub open: bool,
    pub relink: Option<(LayerId, ElementId)>,
    selection: Option<(RefKind, String)>,
    edit_namespace: String,
    edit_path: String,
    pending_add: bool,
    pending_remove: Option<(RefKind, String)>,
    catalog: Vec<(RefKind, String, String, String)>,
    last_revision: u64,
    warnings: Vec<String>,
    host_file: Option<std::path::PathBuf>,
}

pub fn missing_at(app: &App, layer: LayerId, element: ElementId) -> bool {
    app.s.elements_on(layer).iter().any(|el| {
        el.id == element && match &el.kind {
            ElementKind::Symbol { symbol, .. } =>
                app.s.doc.references.linked_symbol(*symbol).is_some_and(|binding| {
                    !app.s.doc.references.source(binding.source_kind, &binding.namespace).is_some_and(|r| !r.enabled)
                }) && app.s.doc.symbol(*symbol).is_none(),
            _ => false,
        }
    })
}

fn picked_file(dst: &mut String, app: &App) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(p) = crate::platform::native_file_dialog(|| crate::platform::file_picker().add_filter("AniCraft", &["anicraft"]).pick_file()) {
        let parent = app.s.path.as_ref().and_then(|p| p.parent());
        *dst = parent.and_then(|base| p.strip_prefix(base).ok()).unwrap_or(p.as_path()).display().to_string();
        return true;
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (dst, app);
    false
}

// Keep floating editor content bounded independently of its previous frame's size.
// The scroll list must never use its own (potentially growing) available width as
// a minimum width: doing so creates a positive layout feedback loop in egui.
const EDITOR_WIDTH: f32 = 720.0;
const EDITOR_HEIGHT: f32 = 440.0;
const EDITOR_MAX_WIDTH: f32 = 920.0;
const EDITOR_MAX_HEIGHT: f32 = 620.0;

fn editor_max_size(work_area: egui::Rect) -> egui::Vec2 {
    egui::vec2((work_area.width() - 32.0).clamp(280.0, EDITOR_MAX_WIDTH),
        (work_area.height() - 32.0).clamp(240.0, EDITOR_MAX_HEIGHT))
}

/// Shorten the displayed path, not the saved source path or hover tooltip.
fn display_path(path: &str, max_chars: usize) -> String {
    let len = path.chars().count();
    if len <= max_chars { return path.to_owned(); }
    format!("…{}", path.chars().skip(len - max_chars.saturating_sub(1)).collect::<String>())
}

fn suggested_namespace(path: &str) -> String {
    let name = std::path::Path::new(path).file_stem().and_then(|s| s.to_str()).unwrap_or("library");
    let mut out = String::new();
    for c in name.chars().take(90) {
        if c.is_ascii_alphanumeric() || c == '_' { out.push(c); } else { out.push('_'); }
    }
    if out.is_empty() { out.push_str("library"); }
    if !out.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') { out.insert(0, '_'); }
    out
}


/// Choose a free namespace rather than replacing an existing reference with the same file stem.
fn available_namespace(path: &str, occupied: impl Fn(&str) -> bool) -> Option<String> {
    let stem = suggested_namespace(path);
    if !occupied(&stem) { return Some(stem); }
    // A document contains at most 512 references across both kinds.
    for index in 2..=1024 {
        let suffix = format!("_{index}");
        let prefix = &stem[..stem.len().min(96 - suffix.len())];
        let namespace = format!("{prefix}{suffix}");
        if !occupied(&namespace) { return Some(namespace); }
    }
    None
}

impl ReferencesEditor {
    pub fn open_reference(&mut self, scene_reference: bool, namespace: &str, path: &str) {
        let kind = if scene_reference { RefKind::Scenes } else { RefKind::Symbols };
        self.choose(kind, namespace, path);
        self.open = true;
    }

    /// Open the editor and request the native source picker after the File menu closes.
    pub fn request_create(&mut self) {
        self.open = true;
        self.pending_add = true;
    }

    fn choose(&mut self, kind: RefKind, namespace: &str, path: &str) {
        self.pending_remove = None;
        self.selection = Some((kind, namespace.to_owned()));
        self.edit_namespace = namespace.to_owned();
        self.edit_path = path.to_owned();
    }

    /// Build the UI list without rereading source files or changing the host document.
    fn rebuild_catalog(&mut self, app: &App) {
        self.catalog.clear();
        for (kind, sources) in [(RefKind::Symbols, &app.s.doc.references.symbol_libraries), (RefKind::Scenes, &app.s.doc.references.scenes)] {
            for source in sources {
                if source.symbol_entries.is_empty() {
                    for symbol in &source.symbols {
                        self.catalog.push((kind, source.namespace.clone(), symbol.clone(), String::new()));
                    }
                } else {
                    for symbol in &source.symbol_entries {
                        self.catalog.push((kind, source.namespace.clone(), symbol.name.clone(), symbol.folder.clone()));
                    }
                }
            }
        }
        self.host_file = app.s.path.clone();
        self.last_revision = app.s.revision;
    }

    fn reload_selected(&mut self, app: &mut App, kind: RefKind, namespace: &str) {
        if let Some(result) = app.run("reference.reload", json!({"kind":kind.key(),"namespace":namespace})) {
            self.warnings = result["warnings"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()).unwrap_or_default();
        }
        self.rebuild_catalog(app);
        if let Some((current, scene)) = app.reference_scene.as_ref().map(|v| (v.namespace.clone(), v.scene.clone())) {
            if kind == RefKind::Scenes && current == namespace { crate::reference_scene_view::select_external(app, &current, &scene); }
        }
    }

    fn set_loaded(&mut self, app: &mut App, kind: RefKind, namespace: &str, enabled: bool) {
        if let Some(result) = app.run("reference.set_enabled", json!({"kind":kind.key(),"namespace":namespace,"enabled":enabled})) {
            self.warnings = result["warnings"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()).unwrap_or_default();
            self.rebuild_catalog(app);
            // A referenced scene currently open in the viewer must follow the new state.
            if let Some((current, scene)) = app.reference_scene.as_ref().map(|v| (v.namespace.clone(), v.scene.clone())) {
                if kind == RefKind::Scenes && current == namespace { crate::reference_scene_view::select_external(app, &current, &scene); }
            }
        }
    }

    fn start_add(&mut self, app: &mut App) {
        let mut path = String::new();
        // Picking a source creates it immediately; Cancel leaves the document untouched.
        if !picked_file(&mut path, app) { return; }
        let Some(namespace) = available_namespace(&path, |name| {
            app.s.doc.references.symbol_libraries.iter().chain(&app.s.doc.references.scenes)
                .any(|source| source.namespace == name)
        }) else {
            self.warnings = vec![tr!("No available namespace for the reference").to_owned()];
            return;
        };
        // Most references need their scenes. The selected row exposes the checkbox to turn
        // scene import off later, without a second confirmation dialog.
        let kind = RefKind::Scenes;
        if app.run("reference.add", json!({"kind":kind.key(),"namespace":namespace,"path":path})).is_some() {
            self.warnings.clear();
            self.choose(kind, &namespace, &path);
            self.rebuild_catalog(app);
        }
    }

    fn refs(&mut self, app: &mut App, ui: &mut egui::Ui) {
        ui.label(text(Type::Caption, tr!("Paths may be relative to the current .anicraft file. Reloading reference metadata changes the document and requires saving.")));
        let choices = app.s.doc.references.symbol_libraries.iter().cloned().map(|r| (RefKind::Symbols, r))
            .chain(app.s.doc.references.scenes.iter().cloned().map(|r| (RefKind::Scenes, r))).collect::<Vec<_>>();
        ui.label(text(Type::Label, tr!("References")));
        // Capture the width outside ScrollArea. Reading its inner available_width()
        // and feeding that back into set_min_width() grew the floating window
        // on every layout pass after the native file picker returned.
        // Leave room for the dedicated vertical scrollbar lane. Without this
        // reserve, egui can add its width to the parent in each frame.
        let bar_lane = ui.spacing().scroll.bar_width.max(ui.spacing().scroll.floating_allocated_width);
        let list_width = (ui.available_width() - bar_lane - 8.0).clamp(220.0, EDITOR_MAX_WIDTH - 48.0);
        egui::ScrollArea::vertical().id_salt("reference-source-list").max_height(225.0)
            .auto_shrink([false, true]).show(ui, |ui| {
            ui.set_width(list_width);
            if ui.add_sized([list_width, 26.0], egui::Button::new(tr!("+ Create Reference…"))).clicked() {
                self.start_add(app);
                ui.ctx().request_repaint();
            }
            if choices.is_empty() {
                ui.label(text(Type::Caption, tr!("No references in this document")));
            }
            for (kind, source) in &choices {
                ui.push_id((kind.key(), source.namespace.as_str()), |ui| {
                    ui.horizontal(|ui| {
                        let selected = self.selection.as_ref().is_some_and(|(k, ns)| k == kind && ns == &source.namespace);
                        let status = if source.enabled { "" } else { tr!(" (unloaded)") };
                        let caption = format!("{}  {}{}", kind.mark(), source.namespace, status);
                        let width = (ui.available_width() - 69.0).max(140.0);
                        // The full (unbounded) path as right_text could also
                        // force a wider minimum button/window on later frames.
                        let chars = (((width - 170.0).max(80.0) / 7.0) as usize).clamp(12, 52);
                        let shown_path = display_path(&source.path, chars);
                        if ui.add_sized([width, 25.0], egui::Button::selectable(selected, caption)
                            .right_text(text(Type::Path, shown_path).color(T.text_faint)))
                            .on_hover_text(&source.path).clicked() {
                            self.choose(*kind, &source.namespace, &source.path);
                        }
                        // Unload disables the source without breaking any of its links.
                        let action = if source.enabled { tr!("Unload reference (keep linked instances)") } else { tr!("Load reference") };
                        let symbol = if source.enabled { "⏏" } else { "↻" };
                        if ui.add_sized([26.0, 25.0], egui::Button::new(symbol)).on_hover_text(action).clicked() {
                            self.set_loaded(app, *kind, &source.namespace, !source.enabled);
                        }
                        if crate::timeline::icon_button_wide(ui, &tr!("Delete reference {name}", name = source.namespace), None, crate::icons::Icon::Trash, 26.0).clicked() {
                            self.pending_remove = Some((*kind, source.namespace.clone()));
                        }
                    });
                });
            }
        });
        if let Some((kind, namespace)) = self.pending_remove.clone() {
            ui.separator();
            ui.label(text(Type::Caption, tr!("Delete reference {name}? Existing linked objects will retain missing-source links.", name = namespace)).color(T.error));
            ui.horizontal(|ui| {
                if ui.button(tr!("Delete reference")).clicked() {
                    if app.run("reference.remove", json!({"kind":kind.key(),"namespace":namespace})).is_some() {
                        if self.selection.as_ref() == Some(&(kind, namespace.clone())) { self.selection = None; }
                        self.rebuild_catalog(app);
                        if kind == RefKind::Scenes && app.reference_scene.as_ref().is_some_and(|v| v.namespace == namespace) {
                            let scene = app.s.scene;
                            crate::reference_scene_view::select_local(app, scene);
                        }
                    }
                    self.pending_remove = None;
                }
                if ui.button(tr!("Cancel")).clicked() { self.pending_remove = None; }
            });
        }
        if let Some((kind, old_namespace)) = self.selection.clone() {
            // Read the live document, not the list snapshot taken before the file picker.
            // A newly created reference is selected and editable in this same UI pass.
            let sources = match kind {
                RefKind::Symbols => &app.s.doc.references.symbol_libraries,
                RefKind::Scenes => &app.s.doc.references.scenes,
            };
            if let Some(source) = sources.iter().find(|source| source.namespace == old_namespace).cloned() {
                ui.separator();
                ui.label(text(Type::Label, format!("{}: {}", kind.label(), old_namespace)));
                let mut active = source.enabled;
                if ui.checkbox(&mut active, tr!("Enable reference (keep connections while disabled)")).changed() {
                    self.set_loaded(app, kind, &old_namespace, active);
                }
                ui.horizontal(|ui| { ui.label(tr!("Namespace")); ui.text_edit_singleline(&mut self.edit_namespace); });
                ui.horizontal(|ui| {
                    ui.label(tr!("Path"));
                    ui.text_edit_singleline(&mut self.edit_path);
                    if ui.button(tr!("Browse…")).clicked() { picked_file(&mut self.edit_path, app); }
                });
                let mut import_scenes = kind == RefKind::Scenes;
                if ui.checkbox(&mut import_scenes, tr!("Import scenes (symbols are always available)")).changed() {
                    if app.run("reference.set_import_scenes", json!({"kind":kind.key(),"namespace":old_namespace,"enabled":import_scenes})).is_some() {
                        let new_kind = if import_scenes { RefKind::Scenes } else { RefKind::Symbols };
                        self.choose(new_kind, &old_namespace, &source.path);
                        self.rebuild_catalog(app);
                    }
                }
                ui.label(text(Type::Caption, tr!("{symbols} · {scenes} · {folders}", symbols = trn!("{n} symbol", "{n} symbols", source.symbols.len()), scenes = trn!("{n} scene", "{n} scenes", source.scenes.len()), folders = trn!("{n} folder", "{n} folders", source.folders.len()))));
                ui.horizontal_wrapped(|ui| {
                    if ui.button(tr!("Apply namespace and path")).clicked() {
                        if app.run("reference.update", json!({"kind":kind.key(),"namespace":old_namespace,"new_namespace":self.edit_namespace,"path":self.edit_path})).is_some() {
                            self.choose(kind, &self.edit_namespace.clone(), &self.edit_path.clone());
                            self.rebuild_catalog(app);
                        }
                    }
                    if ui.button(tr!("Reload Reference")).clicked() { self.reload_selected(app, kind, &old_namespace); }
                });
            } else { self.selection = None; }
        }
        for warning in &self.warnings { ui.label(text(Type::Caption, warning).color(T.error)); }
    }

    fn relink(&mut self, app: &mut App, ui: &mut egui::Ui, layer: LayerId, element: ElementId) {
        ui.label(tr!("The linked symbol is missing. Pick a replacement; the instance keeps its transform, animation and ID."));
        ui.separator();
        ui.label(text(Type::Label, tr!("Local library")));
        let local: Vec<_> = app.s.doc.library.iter().map(|s| (s.id, s.name.clone())).collect();
        egui::ScrollArea::vertical().max_height(130.0).show(ui, |ui| {
            for (id, name) in local {
                if ui.button(&name).clicked() && app.run("reference.symbol_replace", json!({"layer":layer.0,"id":element.0,"symbol_id":id.0})).is_some() {
                    self.relink = None;
                }
            }
        });
        ui.separator();
        ui.horizontal(|ui| {
            ui.label(text(Type::Label, tr!("Referenced libraries")));
            if ui.button(tr!("Reference Editor")).clicked() { self.open = true; }
        });
        egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
            for (kind, namespace, symbol, folder) in self.catalog.clone() {
                if ui.button(format!("{} {}:{}", kind.mark(), namespace, symbol)).clicked()
                    && app.run("reference.symbol_replace", json!({"layer":layer.0,"id":element.0,"namespace":namespace,"symbol":symbol,"folder":folder,"kind":kind.key()})).is_some() {
                    self.relink = None;
                }
            }
        });
    }
}

pub fn show(app: &mut App, ctx: &Context) {
    if !app.references_editor.open && app.references_editor.relink.is_none() { return; }
    let mut state = std::mem::take(&mut app.references_editor);
    if state.host_file != app.s.path || state.last_revision != app.s.revision { state.rebuild_catalog(app); }
    if state.pending_add {
        state.pending_add = false;
        state.start_add(app);
    }
    if state.open {
        let mut open = state.open;
        let max_size = editor_max_size(crate::windows::work_area(ctx));
        crate::windows::new(ctx, tr!("Reference Editor")).id(egui::Id::unique("anicraft_reference_editor"))
            .open(&mut open)
            .default_size(egui::vec2(EDITOR_WIDTH.min(max_size.x), EDITOR_HEIGHT.min(max_size.y)))
            .max_width(max_size.x).max_height(max_size.y)
            .resizable(true).show(ctx, |ui| state.refs(app, ui));
        state.open = open;
    }
    if let Some((layer, element)) = state.relink {
        let mut open = true;
        crate::windows::new(ctx, tr!("Replace missing symbol")).id(egui::Id::unique("anicraft_reference_relink"))
            .open(&mut open).default_width(470.0).resizable(true).show(ctx, |ui| state.relink(app, ui, layer, element));
        if !open { state.relink = None; }
    }
    app.references_editor = state;
}

#[cfg(test)]
mod tests {
    use super::{available_namespace, display_path, editor_max_size, EDITOR_MAX_HEIGHT, EDITOR_MAX_WIDTH};
    use egui::{self, pos2, vec2};

    #[test]
    fn editor_dimensions_remain_bounded_across_layout_passes() {
        // A repeated pass must never increase the permitted floating-window
        // dimensions even when the host viewport is much wider than the editor.
        let viewport = egui::Rect::from_min_size(pos2(0.0, 28.0), vec2(1920.0, 1052.0));
        let first = editor_max_size(viewport);
        assert_eq!(first, vec2(EDITOR_MAX_WIDTH, EDITOR_MAX_HEIGHT));
        for _ in 0..24 { assert_eq!(editor_max_size(viewport), first); }
        let small = editor_max_size(egui::Rect::from_min_size(pos2(0.0, 28.0), vec2(640.0, 480.0)));
        assert!(small.x < first.x && small.y < first.y);
    }

    #[test]
    fn long_reference_rows_do_not_enlarge_a_floating_editor_over_frames() {
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(1920.0, 1080.0));
        let work_area = egui::Rect::from_min_max(pos2(0.0, 28.0), screen.max);
        let max_size = editor_max_size(work_area);
        let long_path = "deep/folder/".repeat(80);
        let mut previous = None;
        for pass in 0..12 {
            let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
            let mut rect = egui::Rect::NOTHING;
            let mut output = ctx.run_ui(input, |ui| {
                let ctx = ui.ctx().clone();
                if let Some(window) = egui::Window::new("Reference Editor")
                    .id(egui::Id::unique("reference-size-regression"))
                    .default_size(vec2(720.0, 440.0))
                    .max_width(max_size.x).max_height(max_size.y).resizable(true)
                    .show(&ctx, |ui| {
                        let bar_lane = ui.spacing().scroll.bar_width.max(ui.spacing().scroll.floating_allocated_width);
                        let list_width = (ui.available_width() - bar_lane - 8.0).clamp(220.0, EDITOR_MAX_WIDTH - 48.0);
                        egui::ScrollArea::vertical().id_salt("reference-source-list")
                            .max_height(225.0).auto_shrink([false, true]).show(ui, |ui| {
                                ui.set_width(list_width);
                                ui.add_sized([list_width, 26.0], egui::Button::new("+ Create Reference"));
                                for _ in 0..12 {
                                    ui.add_sized([list_width - 69.0, 25.0],
                                        egui::Button::new("scene")
                                            .right_text(display_path(&long_path, 48)));
                                }
                            });
                    }) { rect = window.response.rect; }
            });
            output.textures_delta.clear();
            assert!(rect.width().is_finite() && rect.width() <= max_size.x + 40.0,
                "Reference Editor escaped width limit: {rect:?}");
            assert!(rect.height() <= max_size.y + 40.0, "Reference Editor escaped height limit: {rect:?}");
            if pass >= 3 {
                if let Some(prior) = previous {
                    assert!(rect.width() <= prior + 2.0, "Reference Editor grows each frame: {prior} -> {}", rect.width());
                }
            }
            previous = Some(rect.width());
        }
    }

    #[test]
    fn reference_path_caption_never_requests_full_source_width() {
        let full = format!("C:/projects/{}/scene.anicraft", "deep/".repeat(90));
        let caption = display_path(&full, 32);
        assert!(caption.chars().count() <= 32);
        assert!(caption.starts_with('…') && caption.ends_with("scene.anicraft"));
        assert_eq!(display_path("a.anicraft", 32), "a.anicraft");
    }


    #[test]
    fn repeated_filenames_do_not_replace_existing_reference_namespaces() {
        let names = ["scenes_mount", "scenes_mount_2"];
        let next = available_namespace("scenes_mount.anicraft", |name| names.contains(&name));
        assert_eq!(next.as_deref(), Some("scenes_mount_3"));
    }

    #[test]
    fn long_filename_namespace_with_suffix_stays_valid() {
        let stem = "a".repeat(90);
        let path = format!("{stem}.anicraft");
        let next = available_namespace(&path, |name| name == stem);
        let next = next.expect("another reference namespace is available");
        assert!(next.len() <= 96);
        assert_ne!(next, stem);
    }
}
