//! Declarative, phase-local Puppet presentation. No new property or permission is created here.
use super::{Row, controls_inline, clip_controls_inline, group};
#[path = "puppet_layout_assets.rs"]
mod assets;
use crate::app::App;
use anicraft_engine::doc::{Document, ElementKind, Symbol, puppet::{self, Control, Field, Target}};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct Entry {
    #[serde(default)]
    name: String,
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(rename = "#")]
    address: Option<String>,
    #[serde(default)]
    controls: Option<Vec<Entry>>,
    lim: Option<[f32; 2]>,
    opt: Option<ClipOptions>,
    #[serde(rename = "no wrap", default)]
    no_wrap: bool,
    #[serde(rename = "pre-space", default)]
    pre_space: f32,
    #[serde(rename = "post-space", default)]
    post_space: f32,
    #[serde(default)]
    hidden: bool,
    size: Option<f32>,
    icon: Option<String>,
    #[serde(rename = "python:call")]
    python_call: Option<String>,
    #[serde(rename = "python:run")]
    python_run: Option<String>,
    #[serde(rename = "python:onChange")]
    python_on_change: Option<String>,
}
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum ClipOptions { One(String), Many(Vec<String>) }
impl ClipOptions {
    fn effector(&self)->bool {match self {Self::One(s)=>s.eq_ignore_ascii_case("effector"),Self::Many(v)=>v.iter().any(|s|s.eq_ignore_ascii_case("effector"))}}
}
#[derive(Debug)]
pub(super) struct Tab { name: String, entries: Vec<Entry>, hidden: bool }

fn parse(text: &str) -> Result<Option<Vec<Tab>>, String> {
    // Descriptions remain arbitrary text. Only a JSON object with a controls array opts in.
    if !text.trim_start().starts_with('{') { return Ok(None); }
    if text.len() > 256 * 1024 { return Err("JSON layout exceeds 256 KiB".into()); }
    let json: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let Some(controls) = json.get("controls") else { return Ok(None) };
    let entries: Vec<Entry> = serde_json::from_value(controls.clone()).map_err(|e| e.to_string())?;
    fn check(entries: &[Entry], depth: usize, count: &mut usize) -> Result<(), String> {
        if depth > 16 { return Err("Group nesting exceeds 16 levels".into()); }
        for entry in entries {
            *count += 1;
            if *count > puppet::MAX_CONTROLS { return Err("Too many layout entries".into()); }
            if entry.kind.eq_ignore_ascii_case("group") {
                if entry.name.trim().is_empty() { return Err("Empty group name".into()); }
                check(entry.controls.as_deref().ok_or("Missing group controls array")?, depth + 1, count)?;
            } else if depth > 0 && entry.kind.eq_ignore_ascii_case("tab") {
                return Err("Tabs must be at the top level".into());
            }
        }
        Ok(())
    }
    let mut count = 0;
    check(&entries, 0, &mut count)?;
    let mut tabs: Vec<Tab> = Vec::new();
    for entry in entries {
        if entry.kind.eq_ignore_ascii_case("tab") {
            if entry.name.trim().is_empty() && !entry.hidden { return Err("Empty tab name".into()); }
            tabs.push(Tab { name: entry.name, entries: Vec::new(), hidden: entry.hidden });
        } else {
            if tabs.is_empty() { tabs.push(Tab { name: "Controls".into(), entries: Vec::new(), hidden: false }); }
            if let Some(tab) = tabs.last_mut() { tab.entries.push(entry); }
        }
    }
    if tabs.is_empty() { return Ok(None); }
    Ok(Some(tabs))
}

pub(super) fn parse_scopes(phase: &str, symbol: &str) -> Result<Option<Vec<Tab>>, String> {
    match parse(phase)? { Some(tabs) => Ok(Some(tabs)), None => parse(symbol) }
}

fn normalized(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect()
}

/// `#shape3` is an element ID, not an ordinal. Never select the first of ambiguous layers.
fn target(doc: &Document, sym: &Symbol, frame: u32, address: &str) -> Result<(Target, bool, String), String> {
    let mut parts = address.splitn(3, '.');
    let (Some(layer_name), Some(object), Some(property)) = (parts.next(), parts.next(), parts.next()) else {
        return Err("Expected Layer.#shapeID.Property".into());
    };
    let mut layers = sym.timeline.layers.iter().filter(|l| normalized(&l.name) == normalized(layer_name));
    let layer = layers.next().ok_or_else(|| format!("Unknown layer: {layer_name}"))?;
    if layers.next().is_some() { return Err(format!("Ambiguous layer: {layer_name}")); }
    let object = normalized(object);
    let selector = object.strip_prefix('#').ok_or("Object must use #ID, #shapeID or #clipID")?;
    let (digits, expected) = if let Some(s) = selector.strip_prefix("shape") { (s, Some(true)) }
        else if let Some(s) = selector.strip_prefix("clip") { (s, Some(false)) } else { (selector, None) };
    let id: u64 = digits.parse().map_err(|_| "Invalid object ID")?;
    let target = Target::Element { layer: layer.id, id: anicraft_engine::doc::ElementId(id) };
    let el = puppet::source_element(doc, sym, frame, target).ok_or("Object is not visible on this phase")?;
    let shape = matches!(&el.kind, ElementKind::Shape(_));
    if expected == Some(true) && !shape || expected == Some(false) && puppet::child_movieclip(doc, sym, frame, target).is_none() {
        return Err("Object type does not match address".into());
    }
    Ok((target, shape, normalized(property)))
}

#[derive(Debug, PartialEq, Eq)]
enum Kind { Float, Rgb, Rgba, Vec2 }
impl Kind {
    fn parse(s: &str) -> Result<Self, String> { match s.to_ascii_lowercase().as_str() {
        "float" | "clip" => Ok(Self::Float), "rgb" => Ok(Self::Rgb), "rgba" => Ok(Self::Rgba), "vec2" => Ok(Self::Vec2),
        _ => Err(format!("Unsupported widget type: {s}")),
    } }
}

fn fields(rows: &[Row], target: Target, shape: bool, property: &str, kind: Kind) -> Result<(Vec<Row>, Option<Vec<f32>>), String> {
    // On a raw shape the visible fill is the colour requested by the sample's Tint Color.
    // On an actual tinted clip Tint Color still means the three real Tint channels.
    let property = if shape && property == "tintcolor" { "fillcolor" } else { property };
    if kind == Kind::Float {
        let mut matches = rows.iter().filter(|r| r.control.target == target && normalized(&r.control.field.label()) == property);
        let row = matches.next().ok_or("Property is not exposed on this phase")?;
        if matches.next().is_some() { return Err("Ambiguous property".into()); }
        return Ok((vec![row.clone()], None));
    }
    for row in rows.iter().filter(|r| r.control.target == target) {
        let Some((name, mut fields, mut color)) = group(row.control.field) else { continue };
        if normalized(&name) != property { continue; }
        match kind {
            Kind::Rgb if color.is_some() && fields.len() >= 3 => { fields.truncate(3); if let Some(max) = &mut color { max.truncate(3); } }
            Kind::Rgba if color.is_some() && fields.len() == 4 => {}
            Kind::Vec2 if color.is_none() && fields.len() == 2 => {}
            _ => return Err("Widget type does not match property components".into()),
        }
        let found: Option<Vec<Row>> = fields.iter().map(|field| rows.iter().find(|r| r.control == (Control { target, field: *field })).cloned()).collect();
        return found.map(|r| (r, color)).ok_or_else(|| "Not all requested components are exposed on this phase".into());
    }
    Err("Property is not exposed on this phase".into())
}

// Both Python's serialized Control ID and the advertised readable address resolve
// exclusively against the exposed rows of this phase.
fn addressed_fields(doc: &Document, sym: &Symbol, frame: u32, rows: &[Row], address: &str, kind: Kind) -> Result<(Vec<Row>, Option<Vec<f32>>), String> {
    if address.trim_start().starts_with('{') {
        let control: Control = serde_json::from_str(address).map_err(|_| "Invalid channel ID")?;
        let row = rows.iter().find(|r| r.control == control).ok_or("Channel is not exposed on this phase")?;
        if kind == Kind::Float { return Ok((vec![row.clone()], None)); }
        let (label, _, _) = group(control.field).ok_or("Channel has no compound property")?;
        return fields(rows, control.target, false, &normalized(&label), kind);
    }
    let mut matched = rows.iter().filter(|r| !r.address.is_empty() && (normalized(&r.address) == normalized(address) || normalized(&puppet::legacy_channel_address(sym, r.control)) == normalized(address) || normalized(&puppet::previous_channel_address(doc,sym,frame,r.control)) == normalized(address) || normalized(&puppet::r285_channel_address(doc,sym,frame,r.control)) == normalized(address)));
    if let Some(row) = matched.next() {
        if matched.next().is_some() { return Err("Ambiguous channel address".into()); }
        if kind == Kind::Float { return Ok((vec![row.clone()], None)); }
        let (label, _, _) = group(row.control.field).ok_or("Channel has no compound property")?;
        return fields(rows, row.control.target, false, &normalized(&label), kind);
    }
    // Compound native and numeric-layer addresses use the same prefix as scalar channels.
    if kind != Kind::Float {
        let mut found = None;
        for row in rows {
            let Some((label, _, _)) = group(row.control.field) else { continue };
            let legacy = puppet::legacy_channel_address(sym, row.control);
            let scalar = &row.address;
            let field_label = row.control.field.label();
            let (short_field, short_label) = match row.control.field {
                Field::NativeControl { curve, .. } => {
                    let prefix = format!("Curve {curve} · ");
                    (field_label.strip_prefix(&prefix).unwrap_or(&field_label), label.strip_prefix(&prefix).unwrap_or(&label))
                }
                Field::Attachment { .. } => (field_label.rsplit(" · ").next().unwrap_or(&field_label), "Color"),
                _ => (field_label.as_str(), label.as_str()),
            };
            let named_match = scalar.strip_suffix(short_field).is_some_and(|p| normalized(&format!("{p}{short_label}")) == normalized(address));
            let old_named = puppet::r285_channel_address(doc,sym,frame,row.control);
            let old_match = old_named.strip_suffix(short_field).is_some_and(|p| normalized(&format!("{p}{short_label}")) == normalized(address));
            if !named_match && !old_match && !legacy.strip_suffix(&field_label).is_some_and(|p| normalized(&format!("{p}{label}")) == normalized(address)) { continue; }
            if found.as_ref().is_some_and(|(t, l)| *t != row.control.target || l != &label) { return Err("Ambiguous compound address".into()); }
            found = Some((row.control.target, label));
        }
        if let Some((t, property)) = found {
            return fields(rows, t, false, &normalized(&property), kind);
        }
    }
    let (target, shape, property) = target(doc, sym, frame, address)?;
    fields(rows, target, shape, &property, kind)
}

struct Widget { name: String, rows: Vec<Row>, color: Option<Vec<f32>>, limits: Option<[f32; 2]>, clip: Option<bool> }
#[derive(Clone, Debug, PartialEq, Eq)]
enum Action { Run(String), Call(String) }
impl Action {
    fn confirmation(&self, module: &str) -> String {
        match self {
            Self::Run(source) => format!("python:run\n{source}"),
            Self::Call(name) => format!("python:call {name}(puppet)\n\nFrame module source:\n{module}"),
        }
    }
}
fn function_name(name: &str) -> bool {
    name.len() <= 256 && name.chars().next().is_some_and(|c| c == '_' || c.is_alphabetic()) && name.chars().all(|c| c == '_' || c.is_alphanumeric())
}
fn button_action(entry: &Entry) -> Result<Action, String> {
    match (&entry.python_run, &entry.python_call) {
        (Some(source), None) if !source.trim().is_empty() && source.len() <= 64 * 1024 && !source.contains('\0') => Ok(Action::Run(source.clone())),
        (None, Some(name)) if function_name(name) => Ok(Action::Call(name.clone())),
        (Some(_), Some(_)) => Err("Choose either python:run or python:call".into()),
        (None, Some(_)) => Err("python:call expects a function name; move inline code to python:run".into()),
        (Some(_), None) => Err("Invalid Python source (64 KiB maximum)".into()),
        _ => Err("Missing python:run or python:call".into()),
    }
}
enum Content {
    Property(Widget),
    Group(Vec<Item>),
    Label(String),
    UnknownLabel(String),
    Icon { path: String, size: f32 },
    Button { label: String, action: Action, icon: Option<String>, size: f32 },
}
struct Item {
    index: usize,
    name: String,
    no_wrap: bool,
    pre_space: f32,
    post_space: f32,
    content: Result<Content, String>,
}
pub(super) struct ResolvedTab { name: String, items: Vec<Item> }

fn resolve_property(doc: &Document, sym: &Symbol, frame: u32, rows: &[Row], entry: &Entry) -> Result<Widget, String> {
    if entry.name.trim().is_empty() { return Err("Missing property name".into()); }
    let address = entry.address.as_deref().ok_or("Missing # address")?;
    let kind = Kind::parse(&entry.kind)?;
    let (rows, color) = addressed_fields(doc, sym, frame, rows, address, kind)?;
    let clip=entry.kind.eq_ignore_ascii_case("clip").then(||entry.opt.as_ref().is_some_and(ClipOptions::effector));
    if clip.is_some() && !matches!(rows.as_slice(),[row] if row.control.field==Field::JointEffector) {return Err("clip requires an exposed Effector channel".into());}
    if let Some([lo, hi]) = entry.lim {
        if color.is_some() || !lo.is_finite() || !hi.is_finite() || lo > hi || rows.iter().any(|r| {
            let range = r.control.field.range(); lo.max(*range.start()) > hi.min(*range.end())
        }) { return Err("Invalid lim for this property".into()); }
    }
    Ok(Widget { name: entry.name.clone(), rows, color, limits: entry.lim, clip })
}

/// A validator belongs to the addressed property, not the widget currently being painted.
/// Hidden entries and inactive tabs retain the same interactive validation contract.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Validator {
    pub name: String,
    pub parameter: serde_json::Value,
    pub controls: Vec<Control>,
}
pub(super) fn validators(doc: &Document, sym: &Symbol, frame: u32, rows: &[Row], tabs: Vec<Tab>) -> Vec<Validator> {
    let mut result = Vec::new();
    fn flatten(entries: Vec<Entry>, out: &mut Vec<Entry>) {
        for mut entry in entries {
            if entry.kind.eq_ignore_ascii_case("group") {
                flatten(entry.controls.take().unwrap_or_default(), out);
            } else { out.push(entry); }
        }
    }
    let mut entries = Vec::new();
    for tab in tabs { flatten(tab.entries, &mut entries); }
    for entry in entries {
        let Some(name) = entry.python_on_change.as_ref() else { continue };
        // Resolve the property independently of presentation-only limits and spacing.
        // Never bind a callback to a property that the phase has not exposed.
        let Some(address) = entry.address.as_deref() else { continue };
        let Ok(kind) = Kind::parse(&entry.kind) else { continue };
        let Ok((resolved, _)) = addressed_fields(doc, sym, frame, rows, address, kind) else { continue };
        let controls: Vec<_> = resolved.iter().map(|r| r.control).collect();
        let label = if entry.name.is_empty() { address } else { entry.name.as_str() };
        let parameter = serde_json::json!({"name":label,"address":address,"type":entry.kind,"controls":controls});
        let validator = Validator { name: name.clone(), parameter, controls };
        // Multiple visual representations of the same callback/property should not invoke twice.
        if !result.iter().any(|v: &Validator| v.name == validator.name && v.controls == validator.controls) {
            result.push(validator);
        }
    }
    result
}
pub(super) fn valid_callback_name(name: &str) -> bool { function_name(name) }
pub(super) fn has_validators(tabs: &[Tab]) -> bool {
    fn has(entries: &[Entry]) -> bool {
        entries.iter().any(|entry| entry.python_on_change.is_some() || (entry.kind.eq_ignore_ascii_case("group") && entry.controls.as_deref().is_some_and(has)))
    }
    tabs.iter().any(|tab| has(&tab.entries))
}

fn valid_space(value: f32) -> bool { value.is_finite() && (0.0..=1024.0).contains(&value) }
fn icon_size(entry: &Entry) -> Result<f32, String> {
    let size = entry.size.unwrap_or(20.0);
    if size.is_finite() && (1.0..=256.0).contains(&size) { Ok(size) } else { Err("Invalid icon size (1–256)".into()) }
}
fn resolve_content(doc: &Document, sym: &Symbol, frame: u32, rows: &[Row], entry: &Entry) -> Result<Content, String> {
    if !valid_space(entry.pre_space) || !valid_space(entry.post_space) { return Err("Invalid pre-space/post-space (0–1024)".into()); }
    let body = || entry.address.as_deref().ok_or_else(|| "Missing # body".to_owned());
    match entry.kind.to_ascii_lowercase().as_str() {
        "group" => Ok(Content::Group(resolve_items(doc, sym, frame, rows, entry.controls.as_deref().unwrap_or_default()))),
        "label" => Ok(Content::Label(body()?.to_owned())),
        "icon" => {
            let path = body()?;
            if path.trim().is_empty() { return Err("Empty icon path".into()); }
            Ok(Content::Icon { path: path.to_owned(), size: icon_size(entry)? })
        }
        "button" => {
            let label = body()?;
            let action = button_action(entry)?;
            let icon = entry.icon.as_ref().filter(|p| !p.trim().is_empty()).cloned();
            if label.trim().is_empty() && icon.is_none() { return Err("Button needs a label or icon".into()); }
            Ok(Content::Button { label: label.to_owned(), action, icon, size: icon_size(entry)? })
        }
        "float" | "rgb" | "rgba" | "vec2" | "clip" => resolve_property(doc, sym, frame, rows, entry).map(Content::Property),
        _ => Ok(Content::UnknownLabel(entry.address.clone().unwrap_or_default())),
    }
}
/// Use the same parser and channel resolver as the actual Puppet UI.
pub(super) fn validate_editor(doc:&Document,sym:&Symbol,frame:u32,rows:&[Row],root:&serde_json::Value)->Result<(),String>{
    let text=serde_json::to_string_pretty(root).map_err(|e|e.to_string())?;
    if let Some(tabs)=parse(&text)?{
        fn validate_entries(doc: &Document, sym: &Symbol, frame: u32, rows: &[Row], entries: &[Entry], hidden: bool) -> Result<(), String> {
            for entry in entries {
                if let Some(name)=&entry.python_on_change && !valid_callback_name(name) {
                    return Err(format!("{}: Invalid python:onChange function name",entry.name));
                }
                if entry.kind.eq_ignore_ascii_case("group") {
                    validate_entries(doc,sym,frame,rows,entry.controls.as_deref().unwrap_or_default(),hidden || entry.hidden)?;
                }
                if !hidden && !entry.hidden {
                    resolve_content(doc,sym,frame,rows,entry).map_err(|e|format!("{}: {e}",entry.name))?;
                }
            }
            Ok(())
        }
        for tab in tabs { validate_entries(doc,sym,frame,rows,&tab.entries,tab.hidden)?; }
    }
    Ok(())
}

pub(super) fn resolve(doc: &Document, sym: &Symbol, frame: u32, rows: &[Row], tabs: Vec<Tab>) -> Vec<ResolvedTab> {
    tabs.into_iter().filter(|tab| !tab.hidden).map(|tab| ResolvedTab { name: tab.name, items: resolve_items(doc,sym,frame,rows,&tab.entries) }).collect()
}
fn resolve_items(doc: &Document, sym: &Symbol, frame: u32, rows: &[Row], entries: &[Entry]) -> Vec<Item> {
    entries.iter().enumerate().filter(|(_, e)| !e.hidden).map(|(index, entry)| Item {
        index, name: if entry.name.is_empty() { entry.kind.clone() } else { entry.name.clone() },
        no_wrap: entry.no_wrap, pre_space: if valid_space(entry.pre_space) { entry.pre_space } else { 0.0 },
        post_space: if valid_space(entry.post_space) { entry.post_space } else { 0.0 },
        content: resolve_content(doc, sym, frame, rows, entry),
    }).collect()
}

/// A visible entry with no wrap joins the following visible entry (hidden ones occupy no space).
fn row_end(items: &[Item], start: usize) -> usize {
    let mut end = start + 1;
    while end < items.len() && items[end - 1].no_wrap && !is_group(&items[end - 1]) && !is_group(&items[end]) { end += 1; }
    end
}

fn is_group(item: &Item) -> bool { matches!(&item.content, Ok(Content::Group(_))) }

fn show_item(app: &mut App, ui: &mut egui::Ui, item: &Item, in_motion: bool, clicked: &mut Option<Action>) {
    ui.push_id(item.index, |ui| {
        if item.pre_space > 0.0 { ui.add_space(item.pre_space); }
        match &item.content {
            Ok(Content::Group(items)) => {
                egui::CollapsingHeader::new(item.name.as_str()).id_salt("group").default_open(false).show(ui, |ui| {
                    show_items(app,ui,items,in_motion,clicked);
                });
            }
            Ok(Content::Property(w)) => {
                if let Some(effector)=w.clip {clip_controls_inline(app,ui,&w.name,&w.rows,in_motion,effector);}
                else {controls_inline(app, ui, &w.name, &w.rows, w.color.as_deref(), in_motion, w.limits);}
            },
            Ok(Content::Label(body)) => assets::label(ui, body),
            Ok(Content::UnknownLabel(body)) => { ui.label(egui::RichText::new(body.as_str()).color(egui::Color32::RED).italics()); },
            Ok(Content::Icon { path, size }) => assets::icon(ui, app.s.path.as_deref(), path, *size),
            Ok(Content::Button { label, action, icon, size }) => {
                let enabled = cfg!(all(feature = "python", not(target_arch = "wasm32")));
                let response = assets::button(ui, app.s.path.as_deref(), label, icon.as_deref(), *size, enabled);
                if response.on_disabled_hover_text("Requires the desktop Python feature").clicked() { *clicked = Some(action.clone()); }
            }
            Err(error) => { ui.small(format!("{}: {error}", item.name)); }
        }
        if item.post_space > 0.0 { ui.add_space(item.post_space); }
    });
}

#[cfg(all(feature = "python", not(target_arch = "wasm32")))]
fn contains_action(items: &[Item], action: &Action) -> bool {
    items.iter().any(|item| match &item.content {
        Ok(Content::Button { action: a, .. }) => a == action,
        Ok(Content::Group(children)) => contains_action(children, action),
        _ => false,
    })
}

/// Explicit clicks only. First use of the exact source in a document session requires approval.
/// Never evaluate description text while parsing, changing phase or painting controls.
#[cfg(all(feature = "python", not(target_arch = "wasm32")))]
fn handle_action(app: &mut App, ui: &mut egui::Ui, id: egui::Id, tab: &ResolvedTab, clicked: Option<Action>, module: &str) {
    let document_id = app.s.object_document_id;
    let approval = |text: &str| egui::Id::unique(("puppet_action_approved", document_id, text));
    let pending_id = id.with("python_action_pending");
    let mut pending = ui.data(|d| d.get_temp::<Option<(u32, Action, String)>>(pending_id).flatten());
    let mut run = None;
    if let Some(action) = clicked {
        let text = action.confirmation(module);
        if ui.data(|d| d.get_temp::<bool>(approval(&text)).unwrap_or(false)) {
            run = Some(action);
            pending = None;
        } else { pending = Some((app.s.frame, action, text)); }
    }
    if let Some((frame, action, text)) = pending.as_ref() {
        if *frame != app.s.frame || *text != action.confirmation(module) || !contains_action(&tab.items, action) {
            pending = None;
        } else {
            let mut approve = false;
            let mut cancel = false;
            egui::Modal::new(id.with("python_action_confirm")).show(ui.ctx(), |ui| {
                ui.set_width(460.0);
                ui.heading("Run Puppet Python action?");
                ui.label("This code runs in the AniCraft Python session with your local permissions. Only run scripts you trust.");
                egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| { ui.monospace(text); });
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() { cancel = true; }
                    if ui.button("Trust this code in this document session and run").clicked() { approve = true; }
                });
            });
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) { cancel = true; }
            if approve && !cancel {
                ui.data_mut(|d| d.insert_temp(approval(text), true));
                run = Some(action.clone());
            }
            if approve || cancel { pending = None; }
        }
    }
    ui.data_mut(|d| d.insert_temp(pending_id, pending));
    match run {
        Some(Action::Run(source)) => crate::python::run_puppet_action(app, &source),
        Some(Action::Call(name)) => crate::python::call_puppet_action(app, &name, module),
        None => {}
    }
}
#[cfg(not(all(feature = "python", not(target_arch = "wasm32"))))]
fn handle_action(_app: &mut App, _ui: &mut egui::Ui, _id: egui::Id, _tab: &ResolvedTab, _clicked: Option<Action>, _module: &str) {}

/// Return false for the existing generic view. Custom tabs are the default, with a generic
/// escape hatch for authored properties omitted from the layout or invalid descriptors.
pub(super) fn show(app: &mut App, ui: &mut egui::Ui, id: egui::Id, tabs: &[ResolvedTab], in_motion: bool, module: &str) -> bool {
    let mut selected = ui.data(|d| d.get_temp::<usize>(id).unwrap_or(0)).min(tabs.len());
    ui.horizontal_wrapped(|ui| {
        for (index, tab) in tabs.iter().enumerate() {
            if ui.selectable_label(selected == index, &tab.name).clicked() { selected = index; }
        }
        if ui.selectable_label(selected == tabs.len(), "All controls").clicked() { selected = tabs.len(); }
    });
    ui.data_mut(|d| d.insert_temp(id, selected));
    let Some(tab) = tabs.get(selected) else { return false };
    ui.separator();
    if tab.items.is_empty() { ui.small("No controls in this tab"); }
    let mut clicked = None;
    ui.push_id((id, selected), |ui| show_items(app,ui,&tab.items,in_motion,&mut clicked));
    handle_action(app, ui, id.with(selected), tab, clicked, module);
    true
}

fn show_items(app: &mut App, ui: &mut egui::Ui, items: &[Item], in_motion: bool, clicked: &mut Option<Action>) {
    let mut start = 0;
    while start < items.len() {
        let end = row_end(items, start);
        ui.push_id(start, |ui| {
            if is_group(&items[start]) {
                show_item(app,ui,&items[start],in_motion,clicked);
            } else {
                let mut row = |ui: &mut egui::Ui| {
                    for item in &items[start..end] { show_item(app,ui,item,in_motion,clicked); }
                };
                if end > start + 1 || items[start].no_wrap {
                    egui::ScrollArea::horizontal().id_salt("no_wrap_row").auto_shrink([true,true]).show(ui, |ui| { ui.horizontal(&mut row); });
                } else { ui.horizontal_wrapped(&mut row); }
            }
        });
        start = end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anicraft_engine::doc::{ElementId, LayerId, Property, puppet::Field};
    fn row(field: Field) -> Row { Row { control: Control { target: Target::Element { layer: LayerId(1), id: ElementId(3) }, field }, address: String::new(), name: "shape".into(), default: 1.0, value: None, key: false } }
    const EXAMPLE: &str = r##"{"controls":[{"name":"CONTROLS","type":"tab"},{"name":"Shape Color","#":"Layer1.#shape3.Tint Color","type":"rgb"},{"name":"Stroke Color","#":"Layer1.#shape3.Stroke Color","type":"rgb"},{"name":"Stroke Width","#":"Layer1.#shape3.Stroke Width","type":"float","lim":[0.5,100]}]}"##;
    #[test]
    fn sample_layout_uses_named_tabs_and_numeric_limits() {
        let tabs = parse_scopes(EXAMPLE, "plain notes").unwrap().unwrap();
        assert_eq!(tabs[0].name, "CONTROLS");
        assert_eq!(tabs[0].entries.len(), 3);
        assert_eq!(tabs[0].entries[2].lim, Some([0.5, 100.0]));
        assert_eq!(normalized("Layer 1"), normalized("Layer1"));
        assert!(parse_scopes("{", EXAMPLE).is_err());
        assert!(parse_scopes("notes", EXAMPLE).unwrap().is_some());
    }
    #[test]
    fn sample_resolves_real_shape_and_never_an_unexposed_property() {
        use anicraft_engine::doc::{ColorEffect, Element, Keyframe, Layer, Paint, Rgba, Shape, Stroke, SymbolId, SymbolKind, Timeline};
        use anicraft_geom::{Affine, Path};
        use std::sync::Arc;
        let shape = Shape { path: Arc::new(Path::rect(0.0, 0.0, 10.0, 10.0)), fill: Some(Paint::Solid(Rgba::hex(0x3388ff))), stroke: Some(Stroke::new(Rgba::hex(0x112233), 2.0)), fill_rule: Default::default(), merge: false, warp: None };
        let mut layer = Layer::new(LayerId(1), "Layer 1");
        let mut key = Keyframe::new(0, 1);
        key.elements.push(Arc::new(Element { id: ElementId(3), name: String::new(), transform: Affine::IDENTITY, color: ColorEffect::default(), kind: ElementKind::Shape(shape) }));
        layer.keyframes = vec![Arc::new(key)];
        let sym = Symbol { id: SymbolId(7), name: "asset".into(), description: String::new(), kind: SymbolKind::MovieClip, linkage: None, scale_grid: None, scale_grid_kept: None, timeline: Timeline { layers: vec![Arc::new(layer)] }, usd: None };
        let mut doc = Document::default();
        doc.library.push(Arc::new(sym.clone()));
        let rows: Vec<_> = (0..4).map(Field::FillComponent).chain((0..4).map(Field::StrokeComponent)).chain([Field::StrokeWidth]).map(row).filter_map(|mut row| {
            row.default = puppet::source_value(&doc, &sym, 0, row.control)?.1;
            Some(row)
        }).collect();
        let tabs = resolve(&doc, &sym, 0, &rows, parse(EXAMPLE).unwrap().unwrap());
        assert!(tabs[0].items.iter().all(|item| item.content.is_ok()));
        let Ok(Content::Property(width)) = &tabs[0].items[2].content else { panic!("expected width property") };
        assert_eq!(width.rows[0].control.field, Field::StrokeWidth);
        assert_eq!(width.limits, Some([0.5, 100.0]));
        let tabs = resolve(&doc, &sym, 0, &rows[..rows.len()-1], parse(EXAMPLE).unwrap().unwrap());
        assert!(tabs[0].items[2].content.is_err());
        assert!(target(&doc, &sym, 0, "Layer1.#shape999.Stroke Width").is_err());
        let hooks = r##"{"controls":[{"type":"tab","name":"Hidden","hidden":true},{"name":"Color","type":"rgb","#":"Layer1.#shape3.Tint Color","python:onChange":"validate_color","hidden":true},{"name":"Width","type":"float","#":"Layer1.#shape3.Stroke Width","python:onChange":"validate_width"}]}"##;
        let validators = super::validators(&doc, &sym, 0, &rows, parse(hooks).unwrap().unwrap());
        assert_eq!(validators.len(), 2);
        assert_eq!(validators[0].controls.iter().map(|c| c.field).collect::<Vec<_>>(), vec![Field::FillComponent(0), Field::FillComponent(1), Field::FillComponent(2)]);
        assert_eq!(validators[1].controls[0].field, Field::StrokeWidth);
        assert_eq!(super::validators(&doc, &sym, 0, &rows[..rows.len()-1], parse(hooks).unwrap().unwrap()).len(), 1);
    }
    #[test]
    fn layout_rows_skip_hidden_entries_and_preserve_decorative_controls() {
        use anicraft_engine::doc::{SymbolId, SymbolKind, Timeline};
        let doc = Document::default();
        let sym = Symbol { id: SymbolId(1), name: "Puppet".into(), description: String::new(), kind: SymbolKind::MovieClip, linkage: None, scale_grid: None, scale_grid_kept: None, timeline: Timeline { layers: vec![] }, usd: None };
        let text = r##"{"controls":[
            {"name":"Hidden tab","type":"tab","hidden":true},
            {"type":"label","#":"not shown"},
            {"name":"Tools","type":"tab"},
            {"type":"label","#":"<b>Tools</b>","no wrap":true,"pre-space":5,"post-space":9},
            {"type":"button","hidden":true,"#":"Hidden","python:run":"raise Exception()"},
            {"type":"icon","#":"tools/run.svg","size":20,"no wrap":true},
            {"type":"button","#":"Run","python:run":"print('123')","icon":"tools/run.png"},
            {"type":"label","#":"New line"},
            {"type":"icon","#":"invalid.png","size":0},
            {"type":"button","#":"Invalid","pre-space":-1,"python:run":"print(1)"},
            {"type":"button","#":"No script"}
        ]}"##;
        let tabs = resolve(&doc, &sym, 0, &[], parse(text).unwrap().unwrap());
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0].name, "Tools");
        let items = &tabs[0].items;
        assert_eq!(items.len(), 7);
        assert_eq!(row_end(items, 0), 3);
        assert_eq!(row_end(items, 3), 4);
        assert_eq!((items[0].pre_space, items[0].post_space), (5.0, 9.0));
        assert!(matches!(&items[0].content, Ok(Content::Label(s)) if s == "<b>Tools</b>"));
        assert!(matches!(&items[1].content, Ok(Content::Icon { path, size }) if path == "tools/run.svg" && *size == 20.0));
        assert!(matches!(&items[2].content, Ok(Content::Button { label, action: Action::Run(source), icon, size }) if label == "Run" && source == "print('123')" && icon.as_deref() == Some("tools/run.png") && *size == 20.0));
        assert!(items[4..].iter().all(|item| item.content.is_err()));
    }
    #[test]
    fn named_calls_and_inline_runs_are_distinct_and_approval_includes_module() {
        let parse_entry = |v: &str| serde_json::from_str::<Entry>(v).unwrap();
        let run = parse_entry(r##"{"type":"button","#":"Run","python:run":"print('123')"}"##);
        let call = parse_entry(r##"{"type":"button","#":"Call","python:call":"greet"}"##);
        assert_eq!(button_action(&run), Ok(Action::Run("print('123')".into())));
        let action = button_action(&call).unwrap();
        assert_eq!(action, Action::Call("greet".into()));
        assert_ne!(action.confirmation("a"), action.confirmation("b"));
        assert!(button_action(&parse_entry(r##"{"type":"button","#":"Bad","python:call":"greet()"}"##)).is_err());
        assert!(button_action(&parse_entry(r##"{"type":"button","#":"Bad","python:call":"greet","python:run":"print(1)"}"##)).is_err());
    }
    #[test]
    fn onchange_is_named_and_hidden_tabs_keep_descriptors() {
        let spec = r##"{"controls":[{"type":"tab","name":"Hidden","hidden":true},{"name":"Width","type":"float","#":"Layer1.#shape3.Stroke Width","python:onChange":"validate_width","hidden":true}]}"##;
        let tabs = parse(spec).unwrap().unwrap();
        assert!(tabs[0].hidden);
        assert_eq!(tabs[0].entries[0].python_on_change.as_deref(), Some("validate_width"));
        assert!(valid_callback_name("validate_width"));
        assert!(!valid_callback_name("validate_width()"));
    }
    #[test]
    fn rgb_uses_exposed_fill_not_alpha_and_rejects_missing_component() {
        let rows: Vec<_> = (0..4).map(|i| row(Field::FillComponent(i))).collect();
        let target = rows[0].control.target;
        let (rgb, _) = fields(&rows, target, true, "tintcolor", Kind::Rgb).unwrap();
        assert_eq!(rgb.len(), 3);
        assert!(!rgb.iter().any(|r| r.control.field == Field::FillComponent(3)));
        assert!(fields(&rows[..2], target, true, "tintcolor", Kind::Rgb).is_err());
        assert!(fields(&rows, target, true, "strokecolor", Kind::Rgb).is_err());
        let tint = [Property::TintRed, Property::TintGreen, Property::TintBlue].map(|p| row(Field::Motion(p)));
        assert!(fields(&tint, target, false, "tintcolor", Kind::Rgb).is_ok());
    }
}
