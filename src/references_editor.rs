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
impl Default for RefKind { fn default() -> Self { Self::Symbols } }

#[derive(Default)]
pub struct ReferencesEditor {
    pub open: bool,
    pub relink: Option<(LayerId, ElementId)>,
    selection: Option<(RefKind, String)>,
    edit_namespace: String,
    edit_path: String,
    adding: bool,
    new_kind: RefKind,
    new_namespace: String,
    new_path: String,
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

impl ReferencesEditor {
    pub fn open_reference(&mut self, scene_reference: bool, namespace: &str, path: &str) {
        let kind = if scene_reference { RefKind::Scenes } else { RefKind::Symbols };
        self.choose(kind, namespace, path);
        self.open = true;
    }

    fn choose(&mut self, kind: RefKind, namespace: &str, path: &str) {
        self.selection = Some((kind, namespace.to_owned()));
        self.edit_namespace = namespace.to_owned();
        self.edit_path = path.to_owned();
        self.adding = false;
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

    fn refresh_all(&mut self, app: &mut App) {
        if let Some(result) = app.run("reference.refresh", json!({})) {
            self.warnings = result["warnings"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()).unwrap_or_default();
        }
        self.rebuild_catalog(app);
        if let Some((namespace, scene)) = app.reference_scene.as_ref().map(|v| (v.namespace.clone(), v.scene.clone())) {
            crate::reference_scene_view::select_external(app, &namespace, &scene);
        }
    }

    fn reload_selected(&mut self, app: &mut App, kind: RefKind, namespace: &str) {
        if let Some(result) = app.run("reference.reload", json!({"kind":kind.key(),"namespace":namespace})) {
            self.warnings = result["warnings"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()).unwrap_or_default();
        }
        self.rebuild_catalog(app);
        if let Some((current, scene)) = app.reference_scene.as_ref().map(|v| (v.namespace.clone(), v.scene.clone())) {
            if current == namespace { crate::reference_scene_view::select_external(app, &current, &scene); }
        }
    }

    fn start_add(&mut self, app: &App) {
        let mut path = String::new();
        // Canceling the native dialog leaves the document AND this editor unchanged.
        if !picked_file(&mut path, app) { return; }
        self.new_namespace = suggested_namespace(&path);
        self.new_path = path;
        self.new_kind = RefKind::Symbols;
        self.adding = true;
    }

    fn refs(&mut self, app: &mut App, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.button(tr!("Add Reference…")).clicked() { self.start_add(app); }
            if ui.button(tr!("Refresh All")).clicked() { self.refresh_all(app); }
        });
        ui.label(text(Type::Caption, tr!("Paths may be relative to the current .anicraft file. Reloading reference metadata changes the document and requires saving.")));
        let choices = app.s.doc.references.symbol_libraries.iter().cloned().map(|r| (RefKind::Symbols, r))
            .chain(app.s.doc.references.scenes.iter().cloned().map(|r| (RefKind::Scenes, r))).collect::<Vec<_>>();
        let selected_text = self.selection.as_ref().map_or_else(|| tr!("Choose a reference").to_owned(), |(kind, ns)| format!("{}  {}", kind.mark(), ns));
        egui::ComboBox::from_id_salt("reference-all-sources").width(ui.available_width().min(610.0))
            .selected_text(selected_text).show_ui(ui, |ui| {
                for (kind, source) in &choices {
                    let selected = self.selection.as_ref().is_some_and(|(k, ns)| k == kind && ns == &source.namespace);
                    let status = if source.enabled { String::new() } else { format!(" {}", tr!("(disabled)")) };
                    if ui.selectable_label(selected, format!("{}  {}{status} — {}", kind.mark(), source.namespace, source.path)).clicked() {
                        self.choose(*kind, &source.namespace, &source.path);
                    }
                }
            });
        if self.adding {
            ui.separator();
            ui.label(text(Type::Label, tr!("New reference")));
            ui.horizontal(|ui| {
                ui.radio_value(&mut self.new_kind, RefKind::Symbols, tr!("Symbols only"));
                ui.radio_value(&mut self.new_kind, RefKind::Scenes, tr!("Scenes + symbols"));
            });
            ui.horizontal(|ui| { ui.label(tr!("Namespace")); ui.text_edit_singleline(&mut self.new_namespace); });
            ui.label(text(Type::Path, &self.new_path));
            ui.horizontal(|ui| {
                if ui.button(tr!("Create reference")).clicked() {
                    if app.run("reference.add", json!({"kind":self.new_kind.key(),"namespace":self.new_namespace,"path":self.new_path})).is_some() {
                        self.choose(self.new_kind, &self.new_namespace.clone(), &self.new_path.clone());
                        self.rebuild_catalog(app);
                    }
                }
                if ui.button(tr!("Cancel")).clicked() { self.adding = false; }
            });
        }
        if !self.adding {
        if let Some((kind, old_namespace)) = self.selection.clone() {
            if let Some(source) = choices.iter().find(|(k, r)| *k == kind && r.namespace == old_namespace).map(|(_,r)|r) {
                ui.separator();
                ui.label(text(Type::Label, format!("{}: {}", kind.label(), old_namespace)));
                let mut active = source.enabled;
                if ui.checkbox(&mut active, tr!("Enable reference (keep connections while disabled)")).changed() {
                    if let Some(result) = app.run("reference.set_enabled", json!({"kind":kind.key(),"namespace":old_namespace,"enabled":active})) {
                        self.warnings = result["warnings"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()).unwrap_or_default();
                        self.rebuild_catalog(app);
                        if active && app.reference_scene.as_ref().is_some_and(|v| v.namespace == old_namespace) {
                            let scene = app.reference_scene.as_ref().map(|v| v.scene.clone()).unwrap_or_default();
                            crate::reference_scene_view::select_external(app, &old_namespace, &scene);
                        }
                    }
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
                    if ui.button(tr!("Remove Reference")).clicked() {
                        if app.run("reference.remove", json!({"kind":kind.key(),"namespace":old_namespace})).is_some() {
                            self.selection = None;
                            self.rebuild_catalog(app);
                        }
                    }
                });
            } else { self.selection = None; }
        }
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
            if ui.button(tr!("Reload all")).clicked() { self.refresh_all(app); }
            if ui.button(tr!("Reference Manager")).clicked() { self.open = true; }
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
    if state.open {
        let mut open = state.open;
        crate::windows::new(ctx, tr!("Reference Manager")).id(egui::Id::unique("anicraft_reference_manager"))
            .open(&mut open).default_width(720.0).resizable(true).show(ctx, |ui| state.refs(app, ui));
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
