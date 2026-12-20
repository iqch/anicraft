//! UI-only, pre-commit validation of Puppet property edits. The engine's scripting and
//! animation entry points intentionally do not depend on Python or the GUI.
use super::{Row, layout, selected_puppet};
use crate::app::App;
use anicraft_engine::doc::{ElementKind, puppet::{self, Control}};
use serde_json::{Value, json};

struct Spec {
    rows: Vec<Row>,
    validators: Vec<layout::Validator>,
}

fn spec(app: &App) -> Option<Spec> {
    spec_for(app,selected_puppet(app)?.as_ref())
}
fn spec_for(app:&App,element:&anicraft_engine::doc::Element)->Option<Spec> {
    let ElementKind::Symbol { symbol, playback, .. } = &element.kind else { return None };
    let sym = app.s.doc.library.iter().find(|s| s.id == *symbol && puppet::ready(s))?;
    let frame = playback.puppet_phase?;
    let phase = puppet::phase(&sym.timeline, frame)?;
    // Preserve the standard editor for malformed layouts (R228). Only a successfully
    // resolved, exposed property can have an onChange binding.
    let tabs = layout::parse_scopes(&phase.description, &sym.description).ok().flatten()?;
    if !layout::has_validators(&tabs) { return None; }
    let rows: Vec<_> = puppet::phase_controls(phase).iter().filter_map(|control| {
        let (name, default) = puppet::source_value(&app.s.doc, sym, frame, *control)?;
        let value = playback.puppet_values.iter().rev().find(|v| v.phase == phase.label && v.control == *control).map(|v| v.value);
        Some(Row { control: *control, address: puppet::channel_address(&app.s.doc,sym,frame,*control), name, default, value, key: false, animated:false, choices:puppet::declared_channel(phase,*control).map_or_else(Vec::new,|d|d.choices) })
    }).collect();
    let validators = layout::validators(&app.s.doc, sym, frame, &rows, tabs);
    if validators.is_empty() { return None; }
    Some(Spec { rows, validators })
}

fn scalar_or_vector(values: &[Value]) -> Value {
    if values.len() == 1 { json!(values[0]) } else { json!(values) }
}

/// Construct a batch of callbacks in layout order. A compound parameter sees its full
/// old/new value, including unchanged components, even on an individual-channel edit.
fn events(spec: &Spec, edits: &[(Control, Option<f32>)]) -> (Vec<Value>, Vec<Control>) {
    let mut pending: Vec<_> = edits.iter().map(|(c, _)| *c).collect();
    let mut result = Vec::new();
    for validator in &spec.validators {
        if !validator.controls.iter().any(|c| edits.iter().any(|(edited, _)| edited == c)) { continue; }
        let mut old = Vec::new();
        let mut new = Vec::new();
        for c in &validator.controls {
            let Some(row) = spec.rows.iter().find(|r| r.control == *c) else { break };
            let value = row.shown();
            old.push(row.typed(value));
            new.push(row.typed(edits.iter().find(|(edited, _)| edited == c).map_or(value, |(_, v)| v.unwrap_or(row.default))));
        }
        if old.len() != validator.controls.len() || old == new { continue; }
        for c in &validator.controls { if !pending.contains(c) { pending.push(*c); } }
        result.push(json!({"callback":validator.name,"parameter":validator.parameter,"old":scalar_or_vector(&old),"new":scalar_or_vector(&new)}));
    }
    (result, pending)
}

/// Called only from GUI input handlers, not from Session::execute or timeline evaluation.
pub(super) fn allow(app: &mut App, edits: &[(Control, Option<f32>)]) -> bool {
    if edits.is_empty() { return true; }
    let Some(spec) = spec(app) else { return true };
    let (events, pending) = events(&spec, edits);
    if events.is_empty() { return true; }
    if events.iter().any(|event| !event["callback"].as_str().is_some_and(layout::valid_callback_name)) {
        app.status_err("Puppet: python:onChange requires a bare function name");
        return false;
    }
    #[cfg(all(feature = "python", not(target_arch = "wasm32")))]
    {
        let manual:Vec<_>=events.into_iter().filter(|e|e["parameter"]["auto"]!=true).collect();
        manual.is_empty() || crate::python::validate_puppet_change(app, &json!(manual), &json!(pending))
    }
    #[cfg(not(all(feature = "python", not(target_arch = "wasm32"))))]
    {
        let _ = pending;
        app.status_err("Puppet: python:onChange requires desktop Python");
        false
    }
}

/// Stage Selection/Free Transform and keyboard nudges use the same validation as widgets.
/// The pure engine proposal is recomputed after the callback to avoid committing a stale
/// transformation if Python changed the parent/child geometry or the selection.
pub(crate) fn interactive_transform(app: &mut App, command: &str, params: Value) -> Option<Value> {
    if app.s.puppet_child_target().is_some() {
        let edits = match app.s.puppet_child_edit_values(command, &params) {
            Ok(edits) => edits,
            Err(err) => { app.status_err(err.to_string()); return None; }
        };
        if !allow(app, &edits) { return None; }
        match app.s.puppet_child_edit_values(command, &params) {
            Ok(current) if current == edits => {},
            _ => { app.status_err("Puppet: transformation changed during validation"); return None; }
        }
    }
    app.run(command, params)
}

#[cfg(test)]
mod tests {
    use super::*;
    use anicraft_engine::doc::{ElementId, LayerId, puppet::{Field, Target}};
    #[test]
    fn grouped_edits_and_reset_report_full_values_and_skip_noops() {
        let target = Target::Element { layer: LayerId(1), id: ElementId(2) };
        let controls: Vec<_> = (0..3).map(|i| Control { target, field: Field::FillComponent(i) }).collect();
        let rows = controls.iter().enumerate().map(|(i,c)| Row { control:*c, address:String::new(), name:"Shape".into(), default:0.0, value:Some(if i == 0 { 1.0 } else { 0.5 }), key:false, animated:false, choices:Vec::new() }).collect();
        let spec = Spec { rows, validators:vec![layout::Validator { name:"check".into(), parameter:json!({"type":"rgb"}), controls:controls.clone() }] };
        let (changes,pending) = events(&spec, &[(controls[1],Some(0.25))]);
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0]["old"], json!([1.0,0.5,0.5]));
        assert_eq!(changes[0]["new"], json!([1.0,0.25,0.5]));
        assert_eq!(pending.len(), 3);
        assert_eq!(events(&spec, &[(controls[1],None)]).0[0]["new"], json!([1.0,0.0,0.5]));
        assert!(events(&spec, &[(controls[1],Some(0.5))]).0.is_empty());
    }
}
