//! Declarative, phase-local Puppet presentation. No new property or permission is created here.
use super::{Row, clip_controls_inline};
#[path = "puppet_layout_assets.rs"]
mod assets;
use crate::app::App;
use anicraft_engine::doc::{Document, ElementKind, Symbol, puppet::{self, Control, Field}};
use serde::Deserialize;

#[derive(Clone, Debug, Deserialize)]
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
    #[serde(default)]
    slider: bool,
    #[serde(default)]
    onscreen: bool,
    default: Option<serde_json::Value>,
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
    #[serde(default)]
    auto: bool,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum ClipOptions { One(String), Many(Vec<String>) }
impl ClipOptions {
    fn effector(&self)->bool {match self {Self::One(s)=>s.eq_ignore_ascii_case("effector"),Self::Many(v)=>v.iter().any(|s|s.eq_ignore_ascii_case("effector"))}}
}
#[derive(Clone, Debug)]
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
    cached_layout(phase,symbol).tabs.clone()
}

// Only cache description syntax. Resolution and permissions depend on live state.
struct LayoutSyntax {
    phase:String, symbol:String,
    tabs:Result<Option<Vec<Tab>>,String>,
    screen:Option<ScreenEntries>,
}
fn cached_layout(phase:&str,symbol:&str)->std::rc::Rc<LayoutSyntax>{
    use std::rc::Rc;
    thread_local! {
        static LAST:std::cell::RefCell<Option<Rc<LayoutSyntax>>>=const {std::cell::RefCell::new(None)};
    }
    LAST.with(|slot|{
        if let Some(hit)=slot.borrow().as_ref().filter(|v|v.phase==phase && v.symbol==symbol) {
            return hit.clone();
        }
        let tabs=parse(phase).and_then(|t|if t.is_some(){Ok(t)}else{parse(symbol)});
        let screen=tabs.as_ref().ok().and_then(|v|v.as_deref()).and_then(collect_screen);
        let keep=phase.len()<=256*1024 && symbol.len()<=256*1024;
        let item=Rc::new(LayoutSyntax{phase:if keep{phase.into()}else{String::new()},
            symbol:if keep{symbol.into()}else{String::new()},tabs,screen});
        if keep {*slot.borrow_mut()=Some(item.clone());}
        item
    })
}

use anicraft_engine::doc::puppet_address::{addressed_fields, Kind};
struct Widget { name: String, rows: Vec<Row>, color: Option<Vec<f32>>, limits: Option<[f32; 2]>, clip: Option<bool>, slider: Option<([f32; 2], bool)> }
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
    Script(ScriptWidget),
    Property(Widget),
    Group(Vec<Item>, Option<String>),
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

#[derive(Debug)]
struct ScriptWidget { name:String, kind:String, callback:String, default:Vec<f32>, limits:Option<[f32;2]>, slider:bool }
fn script_widget(entry:&Entry)->Result<ScriptWidget,String>{
    let kind=Kind::parse(&entry.kind)?;
    if entry.kind.eq_ignore_ascii_case("clip") {return Err("clip requires an address".into());}
    let callback=entry.python_on_change.as_ref().filter(|n|function_name(n)).ok_or("Missing python:onChange")?.clone();
    if entry.name.trim().is_empty(){return Err("Missing property name".into());}
    let count=match kind {Kind::Float=>1,Kind::Vec2=>2,Kind::Rgb=>3,Kind::Rgba=>4};
    let value=entry.default.as_ref().ok_or("Missing default")?;
    let values=if count==1 {vec![value.as_f64()]}else{value.as_array().ok_or("Expected default array")?.iter().map(|v|v.as_f64()).collect()};
    let default:Vec<f32>=values.into_iter().map(|v|v.map(|n|n as f32).filter(|n|n.is_finite()).ok_or("Invalid default")).collect::<Result<_,_>>()?;
    if default.len()!=count{return Err("Wrong default component count".into());}
    let color=matches!(kind,Kind::Rgb|Kind::Rgba);
    let limits=if color {Some([0.0,1.0])}else{entry.lim};
    if let Some([lo,hi])=limits {if !lo.is_finite()||!hi.is_finite()||lo>hi||default.iter().any(|v|*v<lo||*v>hi){return Err("Invalid default or lim".into());}}
    Ok(ScriptWidget{name:entry.name.clone(),kind:entry.kind.clone(),callback,default,limits,slider:entry.slider && entry.kind == "float"})
}
fn resolve_property(doc: &Document, sym: &Symbol, frame: u32, rows: &[Row], entry: &Entry) -> Result<Widget, String> {
    if entry.name.trim().is_empty() { return Err("Missing property name".into()); }
    let address = entry.address.as_deref().ok_or("Missing # address")?;
    let kind = Kind::parse(&entry.kind)?;
    let (rows, color) = addressed_fields(doc, sym, frame, rows, address, kind)?;
    if matches!(entry.kind.as_str(),"enum"|"bool") && !matches!(rows.as_slice(),[r] if matches!((entry.kind.as_str(),r.control.field),("enum",Field::Custom{kind:3,..})|("bool",Field::Custom{kind:4,..}))) {return Err("Widget type does not match declared channel".into());}
    let clip=entry.kind.eq_ignore_ascii_case("clip").then(||entry.opt.as_ref().is_some_and(ClipOptions::effector));
    if clip.is_some() && !matches!(rows.as_slice(),[row] if row.control.field==Field::JointEffector) {return Err("clip requires an exposed Effector channel".into());}
    if let Some([lo, hi]) = entry.lim {
        if color.is_some() || !lo.is_finite() || !hi.is_finite() || lo > hi || rows.iter().any(|r| {
            let range = r.control.field.range(); lo.max(*range.start()) > hi.min(*range.end())
        }) { return Err("Invalid lim for this property".into()); }
    }
    let mut limits = entry.lim;
    let mut slider = None;
    if entry.slider && matches!(entry.kind.as_str(), "int" | "float") && !rows.iter().any(|r|matches!(r.control.field,Field::Custom{kind:3|4,..})) {
        if let [row] = rows.as_slice() {
            let range = row.control.field.range();
            let mut bounds = [*range.start(), *range.end()];
            if let Some(declared) = puppet::phase(&sym.timeline, frame).and_then(|phase| puppet::declared_channel(phase, row.control)) {
                bounds = [bounds[0].max(declared.limits[0]), bounds[1].min(declared.limits[1])];
            }
            if let Some([lo, hi]) = limits { bounds = [bounds[0].max(lo), bounds[1].min(hi)]; }
            let integer = entry.kind == "int" || matches!(row.control.field, Field::Custom { kind: 1, .. } | Field::ClipFrame);
            if integer { bounds = [bounds[0].ceil(), bounds[1].floor()]; }
            if bounds[0] > bounds[1] { return Err("Invalid slider limits".into()); }
            if bounds[0] > -f32::MAX && bounds[1] < f32::MAX {
                limits = Some(bounds);
                slider = Some((bounds, integer));
            }
        }
    }
    Ok(Widget { name: entry.name.clone(), rows, color, limits, clip, slider })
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
        let Some(address) = entry.address.as_deref() else {
            if let Ok(w)=script_widget(&entry){result.push(Validator{name:w.callback,parameter:serde_json::json!({"name":w.name,"address":null,"type":w.kind,"controls":[]}),controls:Vec::new()});}
            continue;
        };
        let Ok(kind) = Kind::parse(&entry.kind) else { continue };
        let Ok((resolved, _)) = addressed_fields(doc, sym, frame, rows, address, kind) else { continue };
        let controls: Vec<_> = resolved.iter().map(|r| r.control).collect();
        let label = if entry.name.is_empty() { address } else { entry.name.as_str() };
        let parameter = serde_json::json!({"name":label,"address":address,"type":entry.kind,"controls":controls,"auto":entry.auto});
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
        "group" => Ok(Content::Group(resolve_items(doc, sym, frame, rows, entry.controls.as_deref().unwrap_or_default()), entry.icon.clone())),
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
        "float" | "rgb" | "rgba" | "vec2" if entry.address.is_none() => script_widget(entry).map(Content::Script),
        "float" | "int" | "enum" | "bool" | "color" | "rgb" | "rgba" | "vec2" | "clip" => resolve_property(doc, sym, frame, rows, entry).map(Content::Property),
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

fn is_group(item: &Item) -> bool { matches!(&item.content, Ok(Content::Group(..))) }

// Clamp only the temporary display value: opening a layout must not write a key.
pub(super) fn numeric_slider(ui: &mut egui::Ui, value: &mut f32, bounds: [f32; 2], integer: bool, reserve:f32) -> bool {
    let mut shown = value.clamp(bounds[0], bounds[1]);
    let before=shown;
    let mut slider = egui::Slider::new(&mut shown, bounds[0]..=bounds[1]).show_value(false);
    if integer { slider = slider.step_by(1.0); }
    if ui.scope(|ui| {ui.spacing_mut().slider_width=(ui.available_width()-reserve-ui.spacing().item_spacing.x).max(24.0);ui.add_enabled(bounds[0] < bounds[1], slider)}).inner.changed() && shown!=before {
        *value = if integer { shown.round().clamp(bounds[0], bounds[1]) } else { shown };
        true
    } else { false }
}
fn show_script(app:&mut App,ui:&mut egui::Ui,w:&ScriptWidget){
    let Some(el)=super::view_selection(app,ui) else{return};
    let ElementKind::Symbol{symbol,playback,..}=&el.kind else{return};
    let Some(sym)=app.s.doc.symbol(*symbol) else{return};
    let Some(frame)=playback.puppet_phase else{return};
    let Some(phase)=puppet::phase(&sym.timeline,frame) else{return};
    let approval=(app.s.object_document_id,phase.description.clone(),sym.description.clone(),phase.python_source.clone());
    let id=egui::Id::unique(("puppet_script_value",app.s.object_document_id,app.s.scene,el.id.0,symbol.0,frame,&w.name,&w.callback,&approval.1,&approval.2));
    let old=ui.data(|d|d.get_temp::<Vec<f32>>(id)).unwrap_or_else(||w.default.clone());
    let pending_id=id.with("pending");
    let mut new=ui.data(|d|d.get_temp::<(Vec<f32>,f64)>(pending_id)).map(|p|p.0).unwrap_or_else(||old.clone());
    #[cfg(all(feature="python",not(target_arch="wasm32")))]
    let before=new.clone();
    #[cfg(all(feature="python",not(target_arch="wasm32")))]
    let trusted=app.puppet_validation_trust.contains(&approval)||anicraft_engine::doc::puppet_trust::trusted(&approval.1,&approval.2,&approval.3);
    #[cfg(not(all(feature="python",not(target_arch="wasm32"))))]
    let trusted=false;
    ui.add_enabled_ui(trusted,|ui|{ui.horizontal(|ui|{
        ui.label(&w.name);
        if w.slider { if let Some(bounds)=w.limits {let reserve=ui.spacing().interact_size.x+24.0;numeric_slider(ui,&mut new[0],bounds,false,reserve);} }
        let mut reset=false;
        match w.kind.to_ascii_lowercase().as_str(){
            "rgb"=>{let mut c=[new[0],new[1],new[2]];reset|=ui.color_edit_button_rgb(&mut c).double_clicked();new.copy_from_slice(&c);},
            "rgba"=>{let mut c=[new[0],new[1],new[2],new[3]];reset|=ui.color_edit_button_rgba_unmultiplied(&mut c).double_clicked();new.copy_from_slice(&c);},
            _=>for v in &mut new{let mut drag=egui::DragValue::new(v).speed(0.1);if let Some([lo,hi])=w.limits{drag=drag.range(lo..=hi);}let r=ui.add(drag);if r.double_clicked(){r.surrender_focus();reset=true;}},
        }
        if reset{new=w.default.clone();}
    });});
    #[cfg(all(feature="python",not(target_arch="wasm32")))]
    if trusted && new!=before && new.iter().all(|v|v.is_finite()) {
        let time=ui.input(|i|i.time);
        ui.data_mut(|d|d.insert_temp(pending_id,(new,time)));
    }
    #[cfg(all(feature="python",not(target_arch="wasm32")))]
    if trusted && let Some((new,time))=ui.data(|d|d.get_temp::<(Vec<f32>,f64)>(pending_id)) && super::settled(ui,time) {
        ui.data_mut(|d|d.remove::<(Vec<f32>,f64)>(pending_id));
        if new==old{return;}
        let value=|v:&[f32]|if v.len()==1{serde_json::json!(v[0])}else{serde_json::json!(v)};
        let events=serde_json::json!([{"callback":w.callback,"parameter":{"name":w.name,"address":null,"type":w.kind,"controls":[],"value":value(&old)},"old":value(&old),"new":value(&new)}]);
        if crate::python::validate_puppet_change(app,&events,&serde_json::json!([])){ui.data_mut(|d|d.insert_temp(id,new));}
    }
}
fn show_item(app: &mut App, ui: &mut egui::Ui, item: &Item, in_motion: bool, clicked: &mut Option<Action>) {
    ui.push_id(item.index, |ui| {
        if item.pre_space > 0.0 { ui.add_space(item.pre_space); }
        match &item.content {
            Ok(Content::Group(items, icon)) => {
                let id = ui.make_persistent_id("group");
                let header = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false)
                    .show_header(ui, |ui| {
                        if let Some(path) = icon.as_deref() {
                            assets::optional_icon(ui, app.s.path.as_deref(), path, 20.0);
                        }
                        ui.add(egui::Label::new(item.name.as_str()).sense(egui::Sense::click())).clicked()
                    });
                let (_, label, _) = header.body(|ui| {
                    show_items(app,ui,items,in_motion,clicked);
                });
                if label.inner {
                    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false);
                    state.toggle(ui);
                    state.store(ui.ctx());
                }
            }
            Ok(Content::Script(w)) => show_script(app,ui,w),
            Ok(Content::Property(w)) => {
                if let Some(effector)=w.clip {clip_controls_inline(app,ui,&w.name,&w.rows,in_motion,effector);}
                else {
                    super::controls_inline_impl(app, ui, &w.name, &w.rows, w.color.as_deref(), in_motion, w.limits,true,w.slider);
                }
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
        Ok(Content::Group(children, _)) => contains_action(children, action),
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
        let blob_trusted = anicraft_engine::doc::puppet_trust::trust_all_python() || super::selected_puppet(app).and_then(|el| {
            let ElementKind::Symbol {symbol,playback,..} = &el.kind else {return None};
            let sym=app.s.doc.symbol(*symbol)?;
            let phase=puppet::phase(&sym.timeline,playback.puppet_phase?)?;
            Some(anicraft_engine::doc::puppet_trust::trusted(&phase.description,&sym.description,&phase.python_source))
        }).unwrap_or(false);
        if blob_trusted || ui.data(|d| d.get_temp::<bool>(approval(&text)).unwrap_or(false)) {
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
            let (dismiss, _) = crate::windows::question(ui.ctx(),id.with("python_action_confirm"),"Puppet Python",[510.,390.],|ui| {
                ui.set_width(460.0);
                ui.heading("Run Puppet Python action?");
                ui.label("This code runs in the AniCraft Python session with your local permissions. Only run scripts you trust.");
                egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| { ui.monospace(text); });
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() { cancel = true; }
                    if ui.button("Trust this code in this document session and run").clicked() { approve = true; }
                });
            });
            cancel |= dismiss;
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

#[derive(Clone)]
pub(super) struct ScreenEntries(Vec<(Vec<usize>,Entry)>);

pub(super) fn screen_entries(phase:&str,symbol:&str)->Option<ScreenEntries>{
    if ![phase,symbol].iter().any(|s|s.contains("onscreen") || s.contains('\\')) {return None;}
    cached_layout(phase,symbol).screen.clone()
}
fn collect_screen(tabs:&[Tab])->Option<ScreenEntries>{
    fn collect(entries:&[Entry],path:&mut Vec<usize>,out:&mut Vec<(Vec<usize>,Entry)>){
        for (i,entry) in entries.iter().enumerate(){
            if entry.hidden {continue;}
            path.push(i);
            if entry.onscreen {out.push((path.clone(),entry.clone()));}
            else if entry.kind.eq_ignore_ascii_case("group") {
                collect(entry.controls.as_deref().unwrap_or_default(),path,out);
            }
            path.pop();
        }
    }
    let mut out=Vec::new();
    for (i,tab) in tabs.iter().enumerate(){
        if !tab.hidden {collect(&tab.entries,&mut vec![i],&mut out);}
    }
    (!out.is_empty()).then_some(ScreenEntries(out))
}

pub(super) fn screen_widgets(doc:&Document,sym:&Symbol,frame:u32,rows:&[Row],entries:ScreenEntries)->Vec<(Vec<usize>,ResolvedTab)>{
    entries.0.into_iter().map(|(path,entry)|{
        let items=resolve_items(doc,sym,frame,rows,std::slice::from_ref(&entry));
        (path,ResolvedTab{name:String::new(),items})
    }).collect()
}

pub(super) fn draw_screen(app:&mut App,host:&mut egui::Ui,base:egui::Id,widgets:Vec<(Vec<usize>,ResolvedTab)>,motion:bool,module:&str){
    let ctx=host.ctx().clone();
    let canvas=app.stage_cache.canvas.shrink(4.0);
    if canvas.width()<64.0 || canvas.height()<36.0 {return;}
    let per_col=((canvas.height()-8.0)/46.0).floor().max(1.0) as usize;

    for (i,(path,tab)) in widgets.into_iter().enumerate(){
        let id=base.with(path);
        let at=canvas.min+egui::vec2(6.0+(i/per_col) as f32*320.0,6.0+(i%per_col) as f32*46.0);
        let mut clicked=None;
        egui::Area::new(id).order(egui::Order::Middle).default_pos(at).movable(true)
            .constrain_to(canvas).show(&ctx,|ui|{
                ui.set_max_width((canvas.width()-16.0).clamp(48.0,490.0));
                egui::Frame::popup(ui.style()).show(ui,|ui|{
                    ui.horizontal_wrapped(|ui|{
                        ui.add(egui::Label::new("::").sense(egui::Sense::hover()))
                            .on_hover_cursor(egui::CursorIcon::Grab).on_hover_text("Drag to move this control");
                        for item in &tab.items {show_item(app,ui,item,motion,&mut clicked);}
                    });
                });
            });
        handle_action(app,host,id,&tab,clicked,module);

    }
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
    use anicraft_engine::doc::{ElementId, LayerId, Property, puppet::{Field,Target}, puppet_address::{normalized,fields,target}};
    fn row(field: Field) -> Row { Row { control: Control { target: Target::Element { layer: LayerId(1), id: ElementId(3) }, field }, address: String::new(), name: "shape".into(), default: 1.0, value: None, key: false, animated:false, choices:Vec::new() } }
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
