//! Puppet authoring is a view mode. Declarations and values are normal document commands.
use crate::app::App;
use anicraft_engine::doc::{Element, ElementKind, Property, SymbolKind, puppet::{self, Control, Field, Target}};
use serde_json::json;
#[path = "puppet_layout.rs"]
mod layout;
#[path = "puppet_layout_editor.rs"]
mod layout_editor;
pub(crate) use layout_editor::panel as layout_editor_panel;
#[path = "puppet_validation.rs"]
mod validation;
pub(crate) use validation::interactive_transform;

fn mode_id(app: &App) -> Option<egui::Id> {
    let id=app.s.editing_symbol()?;
    let sym=app.s.doc.library.iter().find(|s|s.id==id && s.kind==SymbolKind::MovieClip && s.usd.is_none())?;
    Some(egui::Id::unique(("puppet_authoring",app.s.object_document_id,sym.id.0)))
}
pub fn active(app:&App,ui:&egui::Ui)->bool {
    active_context(app, ui.ctx())
}
pub(crate) fn active_context(app: &App, ctx: &egui::Context) -> bool {
    mode_id(app).is_some_and(|id| ctx.data(|d|d.get_temp::<bool>(id).unwrap_or(false))) && puppet::phase(app.s.timeline(),app.s.frame).is_some()
}
pub fn toolbar(app:&mut App,ui:&mut egui::Ui) {
    let Some(id)=mode_id(app) else {return};
    let ready=puppet::label_layer(app.s.timeline()).is_some();
    let layer=app.s.layer;
    let candidates:Vec<_>=app.s.timeline().layers.iter().filter(|l|puppet::valid_label_layer(l,app.s.timeline().frame_count())).map(|l|(l.id,l.name.clone())).collect();
    let candidate=candidates.iter().find(|(id,_)|*id==layer).or_else(||if candidates.len()==1 {candidates.first()} else {None}).map(|(id,_)|*id);
    let on=active(app,ui);
    let response=ui.add_enabled_ui(ready||candidate.is_some(),|ui|ui.selectable_label(on,"Puppet")).inner
        .on_hover_text(if ready {"Edit externally controlled parameters on the current named frame"} else {"Select the dedicated empty layer with a unique label on every frame, then click Puppet"});
    if response.clicked() {
        if !ready {let Some(layer)=candidate else{return};if app.run("puppet.set_label_layer",json!({"layer":layer.0})).is_none() {return;}}
        ui.data_mut(|d|d.insert_temp(id,!on));
    }
    response.context_menu(|ui| {
        for (layer,name) in &candidates {
            if ui.button(format!("Use label layer: {name}")).clicked() {
                if app.run("puppet.set_label_layer",json!({"layer":layer.0})).is_some() {ui.data_mut(|d|d.insert_temp(id,true));}
                ui.close();
            }
        }
    });
}
fn button(app:&mut App,ui:&mut egui::Ui,c:Control) {
    if !active(app,ui) {return;}
    let Some(sym)=app.s.editing_symbol().and_then(|id|app.s.doc.symbol(id)) else {return};
    let Some(phase)=puppet::phase(&sym.timeline,app.s.frame) else {return};
    let on=phase.puppet_controls.contains(&c);
    if !on && puppet::source_value(&app.s.doc,sym,app.s.frame,c).is_none() {return;}
    ui.push_id(("puppet_control",c),|ui| {
        if ui.selectable_label(on,"P").on_hover_text(format!("Externally controlled · {}",c.field.label())).clicked() {
            app.run("puppet.expose",json!({"control":c,"enabled":!on}));
        }
    });
}
pub fn field(app:&mut App,ui:&mut egui::Ui,e:&Element,field:Field) {
    if !active(app,ui) {return;}
    let selected=app.s.selected_elements();
    if let [(layer,el)]=selected.as_slice() && el.id==e.id {button(app,ui,Control {target:Target::Element {layer:*layer,id:e.id},field});}
}
pub fn selected_field(app:&mut App,ui:&mut egui::Ui,field:Field) {
    if !active(app,ui) {return;}
    let selected=app.s.selected_elements();
    if let [(layer,e)]=selected.as_slice() {button(app,ui,Control {target:Target::Element {layer:*layer,id:e.id},field});}
}
pub fn motion(app:&mut App,ui:&mut egui::Ui,p:Property) {selected_field(app,ui,Field::Motion(p));}
pub fn native(app:&mut App,ui:&mut egui::Ui,id:u64,field:Field) {
    if app.native_pick.is_some_and(|pick|pick.0==id) {button(app,ui,Control {target:Target::Native {id},field});}
}
/// A composite declaration is one click; individual channels are still available.
pub(crate) fn grouped_menu(app:&mut App,ui:&mut egui::Ui,target:Target,fields:impl IntoIterator<Item=Field>){
    if !active(app,ui){return;}
    let Some(sym)=app.s.editing_symbol().and_then(|id|app.s.doc.symbol(id))else{return};
    let Some(phase)=puppet::phase(&sym.timeline,app.s.frame)else{return};
    let controls:Vec<_>=fields.into_iter().map(|field|Control{target,field}).filter(|c|puppet::source_value(&app.s.doc,sym,app.s.frame,*c).is_some()).collect();
    if controls.is_empty(){return;}
    let all=controls.iter().all(|c|phase.puppet_controls.contains(c));
    ui.push_id(("puppet_group",target,controls.first()),|ui|{
        ui.menu_button(if all{"P ✓"}else{"P"},|ui|{
            if ui.selectable_label(all,"All components").clicked(){app.run("puppet.expose_many",json!({"controls":controls,"enabled":!all}));ui.close();}
            ui.separator();
            for c in &controls{ui.horizontal(|ui|{ui.label(c.field.label());button(app,ui,*c);});}
        }).response.on_hover_text("Expose a complete property or individual components");
    });
}
pub fn menu(app:&mut App,ui:&mut egui::Ui,fields:impl IntoIterator<Item=Field>){
    if !active(app,ui){return;}
    let selected=app.s.selected_elements();
    if let [(layer,e)]=selected.as_slice(){grouped_menu(app,ui,Target::Element{layer:*layer,id:e.id},fields);}
}
pub fn native_menu(app:&mut App,ui:&mut egui::Ui,id:u64,fields:impl IntoIterator<Item=Field>){
    if app.native_pick.is_some_and(|p|p.0==id){grouped_menu(app,ui,Target::Native{id},fields);}
}
/// The flag belongs to the source phase, not the ordinary instance's global selectability.
pub fn selectability(app:&mut App,ui:&mut egui::Ui,e:&Element){
    if !active(app,ui){return;}
    let selected=app.s.selected_elements();let [(layer,el)]=selected.as_slice()else{return};if el.id!=e.id{return;}
    let target=Target::Element{layer:*layer,id:e.id};
    let Some(sym)=app.s.editing_symbol().and_then(|id|app.s.doc.symbol(id))else{return};
    let Some(phase)=puppet::phase(&sym.timeline,app.s.frame)else{return};
    if puppet::child_movieclip(&app.s.doc,sym,app.s.frame,target).is_none(){return;}
    let mut on=phase.puppet_selectable.contains(&target);
    if ui.checkbox(&mut on,"Selectable in Puppet mode").on_hover_text("Select and manipulate this child from a placed Puppet, on this phase only. Only exposed properties can change.").changed(){app.run("puppet.set_selectable",json!({"target":target,"enabled":on}));}
}
use anicraft_engine::doc::puppet_address::Row;

// A group is kept in component order. Color units specify each channel's maximum.
use anicraft_engine::doc::puppet_address::group;
fn send_values(app:&mut App,rows:&[Row],values:&[f32]){
    if rows.len()!=values.len()||rows.iter().zip(values).any(|(r,v)|!r.control.field.accepts(*v)){return;}
    let edits: Vec<_> = rows.iter().zip(values).map(|(r,v)| (r.control,Some(*v))).collect();
    if !validation::allow(app, &edits) { return; }
    let data:Vec<_>=edits.iter().map(|(control,value)|json!({"control":control,"value":value})).collect();
    app.run("element.set_puppet_values",json!({"values":data}));
}
fn value_background(ui:&mut egui::Ui, rows:&[Row]) {
    let color=if rows.iter().all(|r|r.key) {Some(egui::Color32::from_rgb(0,153,0))} else if rows.iter().any(|r|r.animated) {Some(egui::Color32::from_rgb(119,153,0))} else {None};
    if let Some(c)=color { let w=&mut ui.visuals_mut().widgets; for v in [&mut w.inactive,&mut w.hovered,&mut w.active,&mut w.open] {v.bg_fill=c;v.weak_bg_fill=c;} }
}
fn numeric(ui:&mut egui::Ui,row:&Row,compact:bool,limits:Option<[f32;2]>,initial:Option<f32>)->(f32,bool,bool){
    let mut v=initial.unwrap_or_else(||row.shown());let unit=row.control.field.unit();
    let range=row.control.field.range();
    let range=if let Some([lo,hi])=limits { (*range.start()).max(lo)..=(*range.end()).min(hi) } else {range};
    let speed=match row.control.field {
        Field::Attachment{param:puppet::AttachmentParam::From|puppet::AttachmentParam::To|puppet::AttachmentParam::Position|puppet::AttachmentParam::U,..}=>0.001,
        Field::EffectorStrength|Field::Attachment{..}=>0.01,
        _=>0.1,
    };
    let mut drag=crate::numeric_drag::DragValue::new(&mut v).speed(speed).range(range).clamp_existing_to_range(false);
    if !unit.is_empty(){drag=drag.suffix(format!(" {unit}"));}
    if compact{let label=match row.control.field{Field::Motion(Property::X|Property::ScaleX)=>"X",Field::Motion(Property::Y|Property::ScaleY)=>"Y",Field::NativeControl{component:0,..}=>"X",Field::NativeControl{component:1,..}=>"Y",_=>""};if !label.is_empty(){drag=drag.prefix(format!("{label} "));}}
    if matches!(row.control.field,Field::Custom{kind:1,..}){drag=drag.speed(1.0).max_decimals(0);}
    let response=ui.scope(|ui|{value_background(ui,std::slice::from_ref(row));ui.add(drag)}).inner.on_hover_text(row.control.field.label());let reset=response.double_clicked();if reset {response.surrender_focus();} if matches!(row.control.field,Field::Custom{kind:1,..}){v=v.round();}(v,response.changed()&&!reset,reset)
}
fn controls_row(app:&mut App,ui:&mut egui::Ui,label:&str,rows:&[Row],color:Option<&[f32]>,in_motion:bool,limits:Option<[f32;2]>){
    ui.horizontal_wrapped(|ui| controls_inline(app,ui,label,rows,color,in_motion,limits));
}
fn controls_inline(app:&mut App,ui:&mut egui::Ui,label:&str,rows:&[Row],color:Option<&[f32]>,in_motion:bool,limits:Option<[f32;2]>){
    controls_inline_impl(app,ui,label,rows,color,in_motion,limits,true,None);
}
fn clip_controls_inline(app:&mut App,ui:&mut egui::Ui,label:&str,rows:&[Row],in_motion:bool,effector:bool){
    controls_inline_impl(app,ui,label,rows,None,in_motion,None,effector,None);
}
// Draft values stay in the UI until the gesture has ended and settled.
const CHANGE_DELAY: f64 = 0.25;
#[derive(Clone)]
struct PendingValues { edits: Vec<Option<f32>>, time: f64 }
fn queue_values(ui: &egui::Ui, id: egui::Id, edits: Vec<Option<f32>>) {
    let time=ui.input(|i|i.time);
    ui.data_mut(|d|d.insert_temp(id,PendingValues{edits,time}));
    ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(0.1));
}
fn settled(ui:&egui::Ui, time:f64, slider:bool)->bool {
    let (now,down)=ui.input(|i|(i.time,i.pointer.any_down()));
    let delay = if slider { 0.1 } else { CHANGE_DELAY };
    if (down || now-time<delay) && (!slider || (down && now-time<delay)) {
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(if !slider && down { delay } else { (delay-(now-time)).max(0.001) }));
        false
    } else {true}
}
fn controls_inline_impl(app:&mut App,ui:&mut egui::Ui,label:&str,rows:&[Row],color:Option<&[f32]>,in_motion:bool,limits:Option<[f32;2]>,effector:bool,slider:Option<([f32;2],bool)>){
    let controls:Vec<_>=rows.iter().map(|r|r.control).collect();
    ui.push_id((controls.first(),label),|ui|{
            let Some(parent)=view_selection(app,ui) else{return};
            let id=ui.make_persistent_id(("settled_values",app.s.object_document_id,app.s.scene,app.s.frame,app.s.revision,parent.id.0,&controls));
            let mut draft=rows.to_vec();
            if let Some(p)=ui.data(|d|d.get_temp::<PendingValues>(id)) {
                for (r,v) in draft.iter_mut().zip(p.edits) {r.value=v;}
            }
            let rows=draft.as_slice();
            ui.label(label).on_hover_text(rows.iter().map(|r| r.address.as_str()).collect::<Vec<_>>().join("\n")).context_menu(|ui| {
                for r in rows {
                    ui.label(r.address.as_str());
                    if ui.button("Copy channel address").clicked() { ui.ctx().copy_text(r.address.clone()); ui.close(); }
                    if ui.button("Copy channel ID").clicked() {
                        if let Ok(id) = serde_json::to_string(&r.control) { ui.ctx().copy_text(id); }
                        ui.close();
                    }
                }
            });
            let mut reset=false;
            if let [row]=rows && matches!(row.control.field,Field::NativeClosed(_)|Field::NativeFillEnabled(_)|Field::NativeStrokeEnabled(_)|Field::Custom{kind:3|4,..}|Field::JointShowInClip) {
                if matches!(row.control.field,Field::NativeClosed(_)|Field::NativeFillEnabled(_)|Field::NativeStrokeEnabled(_)|Field::Custom{kind:4,..}|Field::JointShowInClip) { let mut v=row.shown()!=0.0; let r=ui.scope(|ui|{value_background(ui,rows);ui.checkbox(&mut v,"")}).inner;reset=r.double_clicked();if r.changed()&&!reset{queue_values(ui,id,vec![Some(if v{1.0}else{0.0})]);} }
                else { let current=row.shown(); let title=row.choices.iter().find(|(n,_)|*n as f32==current).map(|(_,s)|s.as_str()).unwrap_or("Missing value"); let response=ui.scope(|ui|{value_background(ui,rows);egui::ComboBox::from_id_salt("enum_choice").selected_text(title).show_ui(ui,|ui|{for (n,s) in &row.choices {if ui.selectable_label(*n as f32==current,s).clicked(){queue_values(ui,id,vec![Some(*n as f32)]);ui.close();}}}).response}).inner;reset=response.double_clicked(); }
            }else if let [row]=rows && matches!(row.control.field,Field::NativeJoin(_)|Field::NativeCap(_)|Field::JointConstraint|Field::JointEffector){
                let mut options=Vec::new();
                if matches!(row.control.field,Field::NativeJoin(_)){options.extend([(0.0,"Miter".into()),(1.0,"Round".into()),(2.0,"Bevel".into())]);}else if matches!(row.control.field,Field::NativeCap(_)){options.extend([(0.0,"Butt".into()),(1.0,"Round".into()),(2.0,"Square".into())]);}else if row.control.field==Field::JointConstraint{
                    options.extend([(0.0,"Free".to_string()),(1.0,"Pinned".into()),(2.0,"Sticky".into())]);
                }else{
                    if effector && row.default<0.0 {options.push((-1.0,"Internal".to_string()));}
                    if effector {options.push((0.0,"None".into()));}
                    if let Some(parent)=view_selection(app,ui){
                        options.extend(puppet::effector_choices(&app.s.doc,app.s.timeline(),app.s.frame,parent.id)
                            .into_iter().map(|(id,name)|(id.0 as f32,if effector{name}else{name.replace(" / ",".")})));
                    }
                }
                let current=row.shown();
                let title=options.iter().find(|(v,_)|*v==current).map(|(_,label)|label.clone())
                    .unwrap_or_else(||format!("Missing clip #{current}"));
                let response=ui.scope(|ui|{value_background(ui,rows);egui::ComboBox::from_id_salt("joint_choice").selected_text(title).show_ui(ui,|ui|{
                    for (v,mut name) in options{
                        if v<0.0 {name="Revert".into();}
                        if ui.selectable_label(v==current,name).clicked(){
                            if v<0.0{
                                queue_values(ui,id,vec![None]);
                            }else{queue_values(ui,id,vec![Some(v)]);}
                            ui.close();
                        }
                    }
                }).response}).inner;reset=response.double_clicked();
            }else if let Some(max)=color{
                let mut rgba=[255u8;4];
                for (i,r) in rows.iter().enumerate(){rgba[i]=(r.shown()/max[i]*255.0).round().clamp(0.0,255.0) as u8;}
                let response=if rows.len()==3{let mut rgb=[rgba[0],rgba[1],rgba[2]];let response=crate::colour::button(ui,&mut rgb);rgba[..3].copy_from_slice(&rgb);response}else{crate::colour::button_alpha(ui,&mut rgba)};reset=response.double_clicked();if rows.iter().any(|r|r.key||r.animated){let c=if rows.iter().all(|r|r.key){egui::Color32::from_rgb(0,153,0)}else{egui::Color32::from_rgb(119,153,0)};ui.painter().rect_stroke(response.rect,2.0,egui::Stroke::new(2.0,c),egui::StrokeKind::Inside);}let changed=response.changed()&&!reset;
                if changed{queue_values(ui,id,(0..rows.len()).map(|i|Some(rgba[i] as f32/255.0*max[i])).collect());}
            }else{
                let mut changed=false;let mut values=Vec::new();let mut slider_value=None;
                if let (Some((bounds,integer)),[r])=(slider,rows) {let mut v=r.shown();let reserve=ui.spacing().interact_size.x+24.0+if in_motion{28.0}else{0.0};if layout::numeric_slider(ui,&mut v,bounds,integer,reserve){slider_value=Some(v);changed=true;}}
                for r in rows{ui.push_id(r.control,|ui|{let (v,c,d)=numeric(ui,r,rows.len()>1,limits,slider_value);values.push(v);changed|=c;reset|=d;});}
                if changed&&!reset && values.iter().zip(rows).any(|(v,r)|*v!=r.shown()){queue_values(ui,id,values.into_iter().map(Some).collect());}
            }
            if in_motion{
                let keyed=rows.iter().all(|r|r.key);
                let response=ui.small_button(if keyed{"◆"}else{"◇"}).on_hover_text("Set property key at this frame; right-click to remove keys or change easing");
                if response.clicked(){send_values(app,rows,&rows.iter().map(Row::shown).collect::<Vec<_>>());}
                response.context_menu(|ui|{
                    if ui.button("Remove key at playhead").clicked(){app.run("element.remove_puppet_key",json!({"controls":controls}));ui.close();}
                    for (label,ease) in [("Linear","linear"),("Ease in","ease_in"),("Ease out","ease_out"),("Ease in/out","ease_in_out")]{if ui.button(label).clicked(){app.run("element.set_puppet_ease",json!({"controls":controls,"easing":ease}));ui.close();}}
                });
            }
            if reset && rows.iter().any(|r|r.value.is_some()){queue_values(ui,id,vec![None;rows.len()]);}
            if rows.len()>1{ui.menu_button("…",|ui|{
                for (index,r) in rows.iter().enumerate(){ui.horizontal(|ui|{ui.label(r.control.field.label());let (v,changed,reset)=numeric(ui,r,false,limits,None);if reset||changed{let mut edits=rows.iter().map(|r|r.value).collect::<Vec<_>>();edits[index]=if reset{None}else{Some(v)};queue_values(ui,id,edits);}});}
            }).response.on_hover_text("Individual channels");}
            if let Some(p)=ui.data(|d|d.get_temp::<PendingValues>(id)) {
                if settled(ui,p.time,slider.is_some()) {
                    ui.data_mut(|d|d.remove::<PendingValues>(id));
                    let edits:Vec<_>=controls.iter().copied().zip(p.edits).collect();
                    if edits.iter().all(|(c,v)|v.is_none_or(|v|c.field.accepts(v))) && validation::allow(app,&edits) {
                        let data:Vec<_>=edits.iter().map(|(control,value)|json!({"control":control,"value":value})).collect();
                        app.run("element.set_puppet_values",json!({"values":data}));
                    }
                }
            }
    });
}
/// The contextual tab belongs to one selected, placed MovieClip in Puppet mode.
/// Selection is evaluated at the host playhead, just like ordinary Properties.
fn selected_puppet(app: &App) -> Option<std::sync::Arc<Element>> {
    let selected = app.s.selected_elements();
    let [(_, element)] = selected.as_slice() else { return None };
    let ElementKind::Symbol { symbol, playback, .. } = &element.kind else { return None };
    if playback.puppet_phase.is_none() || app.s.doc.symbol(*symbol)?.kind != SymbolKind::MovieClip {
        return None;
    }
    Some(element.clone())
}

// Evaluating a selected layer can run the entire symbol graph. Share only
// across paint passes until the document or selection context changes.
fn view_selection(app:&App, ui:&egui::Ui)->Option<std::sync::Arc<Element>> {
    if app.s.selection.len()!=1 {return None;}
    let (layer,id)=app.s.selection.first()?;
    let stamp=egui::Id::unique((app.s.object_document_id,app.s.scene,app.s.editing_symbol(),app.s.revision,app.s.frame,layer.0,id.0));
    let slot=egui::Id::unique("puppet_view_selection");
    type Snapshot=(egui::Id,Option<std::sync::Arc<Element>>);
    if let Some((previous,value))=ui.data(|d|d.get_temp::<Snapshot>(slot)) {
        if previous==stamp {return value;}
    }
    let value=selected_puppet(app);
    ui.data_mut(|d|d.insert_temp(slot,(stamp,value.clone())));
    value
}

pub(crate) fn controls_available(app: &App, ui:&egui::Ui) -> bool {
    view_selection(app,ui).is_some()
}

/// The contextual inspector uses the exact same command/animation path as R228.
pub(crate) fn controls_panel(app: &mut App, ui: &mut egui::Ui) {
    let Some(element) = view_selection(app,ui) else { return };
    // Phase is a property of the outer instance, including when a child is selected.
    // Rebuild rows only on the next UI pass after a successful phase change.
    if phase_selector(app, ui, &element) { return; }
    ui.separator();
    if app.s.puppet_child_target().is_some() {
        child_heading(app, ui);
    }
    let target = app.s.puppet_child_target();
    instance_values_for(app, ui, &element, target, false);
}
fn phase_selector(app: &mut App, ui: &mut egui::Ui, element: &Element) -> bool {
    let ElementKind::Symbol { symbol, playback, .. } = &element.kind else { return false; };
    let Some(current) = playback.puppet_phase else { return false; };
    let phases: Vec<(u32, String)> = app.s.doc.library.iter().find(|s| s.id == *symbol && puppet::ready(s))
        .and_then(|s| puppet::label_layer(&s.timeline))
        .map(|l| l.keyframes.iter().map(|k| (k.start, k.label.clone())).collect()).unwrap_or_default();
    let title = phases.iter().find(|(f, _)| *f == current).map(|(_, name)| name.clone())
        .unwrap_or_else(|| format!("Unavailable ({})", current + 1));
    let mut chosen = None;
    let mut reset = false;
    let mut save_preset = false;
    #[cfg(not(target_arch = "wasm32"))]
    let mut loaded = false;
    crate::theme::form_row(ui, crate::theme::FORM_LABEL_DOCK, tr!("Phase"), |ui| {
        ui.add_enabled_ui(!phases.is_empty(), |ui| {
            egui::ComboBox::from_id_salt(("puppet_phases", element.id.0)).selected_text(title).show_ui(ui, |ui| {
                for (frame, name) in &phases {
                    if ui.selectable_label(current == *frame, format!("{} · {name}", frame + 1)).clicked() && current != *frame {
                        chosen = Some(*frame);
                    }
                }
            });
        });
        if ui.add_enabled(!phases.is_empty(),egui::Button::new("Edit UI…")).clicked(){
            layout_editor::open(app,ui.ctx(),*symbol,current);
            app.show_panel(crate::dock::Panel::PuppetUiEditor);
        }
        save_preset = ui.add_enabled(!cfg!(target_arch = "wasm32") && phases.iter().any(|(f, _)| *f == current), egui::Button::new(tr!("Save Preset…"))).clicked();
        #[cfg(not(target_arch = "wasm32"))]
        if phases.iter().any(|(f, _)| *f == current) { loaded = preset_selector(app, ui, element, current); }
        reset = ui.add_enabled(phases.iter().any(|(f, _)| *f == current), egui::Button::new("Reset Channels"))
            .on_hover_text("Reset all channels of this phase. Between keys, reset base values and preserve animation.").clicked();
    });
    #[cfg(not(target_arch = "wasm32"))]
    {
        preset_dialog(app, ui, element, current, save_preset);
        if loaded { return true; }
    }
    #[cfg(target_arch = "wasm32")]
    let _ = save_preset;
    if reset {
        match app.s.puppet_reset_edits() {
            Ok(edits) => {
                if !edits.is_empty() && validation::allow(app, &edits)
                    && app.run("element.reset_puppet_channels", json!({})).is_some()
                {
                    ui.ctx().request_repaint();
                    return true;
                }
            }
            Err(error) => app.status_err(error.to_string()),
        }
    }
    if phases.is_empty() { ui.small("Puppet label layer is missing or incomplete; return to Movie Clip or repair the labels."); }
    if let Some(frame) = chosen {
        // The engine intentionally rejects ordinary instance edits while a child is selected.
        // Phase always targets the outer instance, so leave child selection first.
        app.s.clear_puppet_child();
        if app.run("element.set_movieclip_timing", json!({"puppet_phase":frame})).is_some() {
            ui.ctx().request_repaint();
            return true;
        }
    }
    false
}
#[cfg(not(target_arch = "wasm32"))]
fn preset_selector(app: &mut App, ui: &mut egui::Ui, element: &Element, phase: u32) -> bool {
    let configured = app.s.doc.scenes.get(app.s.scene).map(|s| s.presets_dir.clone()).unwrap_or_default();
    let mut directory = if configured.trim().is_empty() { std::env::var("ANICRAFT_SCENE_PRESETS").unwrap_or_default() } else { configured };
    if directory.trim().is_empty() {
        if !ui.button(tr!("Choose presets directory…")).clicked() { return false; }
        let Some(path) = crate::platform::native_file_dialog(|| crate::platform::file_picker().set_title(tr!("Choose scene presets directory")).pick_folder()) else { return false; };
        let Some(path) = path.to_str() else { app.status_err("Invalid preset directory encoding"); return false; };
        if app.run("scene.set_presets_dir", json!({"directory":path})).is_none() { return false; }
        directory = path.to_owned();
    }
    let mut chosen = None;
    egui::ComboBox::from_id_salt(("puppet_presets", app.s.object_document_id, element.id.0, phase))
        .selected_text(tr!("Presets…")).show_ui(ui, |ui| {
            if let Some(result) = app.run("file.list_puppet_presets", json!({"directory":directory})) {
                if let Some(names) = result["presets"].as_array() {
                    if names.is_empty() { ui.label(tr!("No presets")); }
                    for name in names.iter().filter_map(|v| v.as_str()) {
                        if ui.selectable_label(false, name).clicked() { chosen = Some(name.to_owned()); ui.close(); }
                    }
                }
            }
        });
    let Some(preset) = chosen else { return false; };
    let params = json!({"directory":directory,"preset":preset});
    let Some(result) = app.run("file.read_puppet_preset", params.clone()) else { return false; };
    let Some(rows) = result["values"].as_array() else { return false; };
    let edits: Vec<(Control, Option<f32>)> = rows.iter().filter_map(|row| Some((serde_json::from_value(row["control"].clone()).ok()?, Some(row["value"].as_f64()? as f32)))).collect();
    if edits.len() != rows.len() || edits.is_empty() { app.status_err("Preset has no applicable channels"); return false; }
    let context = (app.s.object_document_id, app.s.scene, app.s.frame);
    if !validation::allow(app, &edits) { return false; }
    if context != (app.s.object_document_id, app.s.scene, app.s.frame) { return false; }
    let selected = app.s.selected_elements();
    if !matches!(selected.as_slice(), [(_, el)] if el.id == element.id && matches!(&el.kind, ElementKind::Symbol { playback, .. } if playback.puppet_phase == Some(phase))) { return false; }
    if app.run("file.read_puppet_preset", params).as_ref() != Some(&result) { app.status_err("Preset changed during validation"); return false; }
    app.s.clear_puppet_child();
    if app.run("element.set_puppet_values", json!({"values":rows})).is_some() {
        app.status_ok(format!("Preset loaded: {preset}"));
        ui.ctx().request_repaint();
        return true;
    }
    false
}

#[cfg(not(target_arch = "wasm32"))]
fn preset_dialog(app: &mut App, ui: &mut egui::Ui, element: &Element, phase: u32, start: bool) {
    let id = egui::Id::unique(("puppet_save_preset", app.s.object_document_id, app.s.scene, app.s.frame, element.id.0, phase));
    type Draft = (String, String, bool);
    if start {
        let configured = app.s.doc.scenes.get(app.s.scene).map(|s| s.presets_dir.clone()).unwrap_or_default();
        let directory = if configured.trim().is_empty() { std::env::var("ANICRAFT_SCENE_PRESETS").unwrap_or_default() } else { configured };
        let directory = if directory.trim().is_empty() {
            let Some(path) = crate::platform::native_file_dialog(|| crate::platform::file_picker().set_title(tr!("Choose scene presets directory")).pick_folder()) else { return; };
            let Some(directory) = path.to_str() else { app.status_err("Invalid preset directory encoding"); return; };
            if app.run("scene.set_presets_dir", json!({"directory":directory})).is_none() { return; }
            directory.to_owned()
        } else { directory };
        ui.data_mut(|d| d.insert_temp(id, (directory, String::new(), false)));
    }
    let Some((directory, mut key, mut overwrite)) = ui.data(|d| d.get_temp::<Draft>(id)) else { return; };
    let mut open = true;
    let mut save = false;
    let mut cancel = false;
    egui::Window::new(tr!("Save Preset…")).id(id.with("window")).collapsible(false).open(&mut open).show(ui.ctx(), |ui| {
        ui.label(&directory);
        ui.label(tr!("Preset key"));
        let response = ui.text_edit_singleline(&mut key);
        if start { response.request_focus(); }
        if response.changed() { overwrite = false; }
        if overwrite { ui.label(tr!("Preset already exists. Replace it?")); }
        ui.horizontal(|ui| {
            save = ui.add_enabled(!key.trim().is_empty(), egui::Button::new(if overwrite { tr!("Replace") } else { tr!("Save") })).clicked();
            cancel = ui.button(tr!("Cancel")).clicked();
        });
    });
    if save {
        if let Some(result) = app.run("file.save_puppet_preset", json!({"directory":directory,"preset":key,"overwrite":overwrite})) {
            if result["exists"].as_bool() == Some(true) { overwrite = true; }
            else if result["saved"].as_bool() == Some(true) { app.status_ok(format!("Preset saved: {}", result["path"].as_str().unwrap_or(""))); open = false; }
        }
    }
    ui.data_mut(|d| { if open && !cancel { d.insert_temp(id, (directory, key, overwrite)); } else { d.remove::<Draft>(id); } });
}

fn attachment_label(app:&App,frame:u32,control:Control,label:&str)->String {
    use anicraft_engine::doc::{NativeTarget as N,native_attachments as att};
    let (Target::Native{id},Field::Attachment{target,..})=(control.target,control.field) else {return label.into()};
    let Some(file)=app.s.doc.native_object(id).and_then(|obj|obj.typed_curve_file_at(frame+1).ok()) else {return label.into()};
    let name=match target.attachment_parent().unwrap_or(target) {
        N::Paste{curve,name_id}=>file.curve(craft_nurbs::NodeId(curve)).and_then(|base|att::paste_name(&base.path,name_id)).map(|name|format!("Pasted {name}")),
        N::Debris(id)=>file.debris.iter().find(|b|b.id.0==id && !b.name.is_empty()).map(|b|format!("Debris {}",b.name)),
        _=>None,
    };
    if let (Some(name),Some((_,tail)))=(name,label.split_once(" · ")) {format!("{name} · {tail}")} else {label.into()}
}

pub(crate) fn onscreen(app:&mut App,ui:&mut egui::Ui) {
    if app.s.selection.len()!=1 || app.start.is_some() || app.reference_scene.is_some() || app.modal_open()
        || app.s.puppet_child_target().is_some() || crate::camera_tool::previewing(app) {return;}
    let Some(element)=view_selection(app,ui) else{return};
    instance_values_for(app,ui,&element,None,true);
}

fn instance_values_for(app:&mut App,ui:&mut egui::Ui,e:&Element,only:Option<Target>,screen:bool){
    let ElementKind::Symbol{symbol,playback,..}=&e.kind else{return};
    let Some(sym)=app.s.doc.library.iter().find(|s|s.id==*symbol&&puppet::ready(s))else{if !screen {ui.small("Puppet definition is unavailable or its label layer is incomplete.");}return};
    let Some(frame)=playback.puppet_phase else{return};let Some(phase)=puppet::phase(&sym.timeline,frame)else{if !screen {ui.small("Puppet phase is unavailable.");}return};
    let overlay=if screen {
        let Some(items)=layout::screen_entries(&phase.description,&sym.description) else{return};
        Some(items)
    } else {None};
    let selected_layer=app.s.selection.first().map(|(layer,_)|layer).unwrap_or(app.s.layer);
    #[cfg(all(feature="python",not(target_arch="wasm32")))]
    if !screen && (phase.description.contains("python:onChange") || sym.description.contains("python:onChange")) {
        crate::theme::property_block(ui,"auto_evaluation","Auto · last evaluation", |ui| {
            let message=anicraft_engine::doc::puppet_auto::last_auto(app.s.doc.puppet_session_id,symbol.0,frame,&[selected_layer.0,e.id.0]);
            ui.monospace(message.as_deref().unwrap_or("No recorded auto call for this instance and phase"));
        });
    }
    let layer=app.s.timeline().layer(selected_layer);
    let motion=layer.and_then(|l|l.keyframe_at(app.s.frame)).and_then(|k|{
        let m=k.motion.as_ref()?;if k.elements.get(m.target_index(&k.elements)?)?.id!=e.id{return None;}Some((m,app.s.frame-k.start))
    });
    let in_motion=motion.is_some();
    // Index live values once. Last authored override wins, first matching track wins.
    let values:std::collections::HashMap<_,_>=playback.puppet_values.iter()
        .filter(|v|v.phase==phase.label).map(|v|(v.control,v.value)).collect();
    let mut keys=std::collections::HashMap::new();
    if let Some((m,f))=motion {
        for t in &m.puppet_tracks {
            if t.symbol==*symbol && t.phase==phase.label && !t.keys.is_empty() {
                keys.entry(t.control).or_insert_with(||t.keys.iter().any(|k|k.frame==f));
            }
        }
    }
    // Ordinary timeline keys store Puppet overrides on the instance itself.
    // Classic interpolation pairs elements by index, just like evaluate_tweened_at.
    if !in_motion && let Some(l)=layer && let Some(shown)=l.displayed_frame(app.s.frame)
        && let Some(i)=l.keyframe_index_at(shown) {
        let k=&l.keyframes[i];
        if let Some((index,base))=k.elements.iter().enumerate().find(|(_,el)|el.id==e.id)
            && let ElementKind::Symbol{playback:base_playback,..}=&base.kind {
            if shown==k.start {
                for v in &base_playback.puppet_values {
                    if v.phase==phase.label {keys.insert(v.control,true);}
                }
            } else if k.motion.is_none() && k.tween.is_some()
                && let Some(next)=l.keyframes.get(i+1).filter(|next|next.start==k.end())
                && let Some(end)=next.elements.get(index)
                && let ElementKind::Symbol{symbol:end_symbol,playback:end_playback,..}=&end.kind
                && *end_symbol==*symbol && base_playback.puppet_phase==end_playback.puppet_phase {
                for v in base_playback.puppet_values.iter().chain(&end_playback.puppet_values) {
                    if v.phase==phase.label && values.contains_key(&v.control) {keys.insert(v.control,false);}
                }
            }
        }
    }
    let stamp=egui::Id::unique((app.s.object_document_id,app.s.scene,app.s.editing_symbol(),app.s.revision,app.s.frame,selected_layer.0,e.id.0,symbol.0,frame,only));
    let slot=egui::Id::unique("puppet_inspector_rows");
    type RowsSnapshot=(egui::Id,std::sync::Arc<Vec<Row>>);
    let cached=ui.data(|d|d.get_temp::<RowsSnapshot>(slot)).filter(|(key,_)|*key==stamp);
    let mut rows:Vec<_>=if let Some((_,rows))=cached {rows.as_ref().clone()} else {
    let rows:Vec<_>=puppet::phase_controls(phase).iter().filter(|c|only.is_none_or(|t|c.target==t)).filter_map(|c|{
        let (name,default,address,choices)=if let Some(d)=puppet::declared_channel(phase,*c) {
            let address=if matches!(c.field,Field::Custom{kind:2,..}){format!("#{}.{}",d.name,c.field.label())}else{format!("#{}",d.name)};
            (d.label,d.default,address,d.choices)
        } else {
            let (name,default)=puppet::source_value(&app.s.doc,sym,frame,*c)?;
            (name,default,puppet::channel_address(&app.s.doc,sym,frame,*c),Vec::new())
        };
        let value=values.get(c).copied();
        let key=keys.get(c).copied().unwrap_or(false);
        Some(Row{control:*c,address,name,default,value,key,animated:keys.contains_key(c),choices})
    }).collect();
    ui.data_mut(|d|d.insert_temp(slot,(stamp,std::sync::Arc::new(rows.clone()))));
    rows
    };
    if let Some(items)=overlay {
        let id=egui::Id::unique(("puppet_overlay",app.s.object_document_id,app.s.scene,symbol.0,e.id.0,frame));
        let widgets=layout::screen_widgets(&app.s.doc,sym,frame,&rows,items);
        let module=phase.python_source.clone();
        layout::draw_screen(app,ui,id,widgets,in_motion,&module);
        return;
    }
    // Timeline layers are stored in display order (including folder children).
    rows.sort_by_key(|row|{
        let layer=match row.control.target {
            Target::Element{layer,..}|Target::Bone{layer,..}|Target::Joint{layer,..}=>Some(layer),
            Target::Native{id}=>app.s.doc.native_object(id).and_then(|o|match o.owner{
                anicraft_engine::doc::NativeOwner::Layer(layer)=>Some(layer),_=>None,
            }),
        };
        layer.and_then(|id|sym.timeline.layers.iter().position(|l|l.id==id)).unwrap_or(usize::MAX)
    });
    // JSON is presentation only. Resolve against the current phase's already exposed rows.
    if only.is_none() {
        let parsed=layout::parse_scopes(&phase.description,&sym.description);
        match parsed {
            Ok(Some(spec)) => {
                let slot=egui::Id::unique("puppet_resolved_tabs");
                type TabsSnapshot=(egui::Id,std::sync::Arc<Vec<layout::ResolvedTab>>);
                let tabs=if let Some((_,tabs))=ui.data(|d|d.get_temp::<TabsSnapshot>(slot)).filter(|(key,_)|*key==stamp){tabs}else{
                    let tabs=std::sync::Arc::new(layout::resolve(&app.s.doc,sym,frame,&rows,spec));
                    ui.data_mut(|d|d.insert_temp(slot,(stamp,tabs.clone())));
                    tabs
                };
                let id=ui.make_persistent_id(("puppet_layout_tab",app.s.object_document_id,symbol.0,e.id.0,frame));
                let module = phase.python_source.clone();
                if layout::show(app,ui,id,&tabs,in_motion,&module) {return;}
            }
            Err(error) => {ui.small(format!("Puppet layout: {error}"));}
            Ok(None) => {}
        }
    }
    default_rows(app,ui,&rows,in_motion,frame,(*symbol,e.id));
}
fn attachment_parent(field:Field)->Option<anicraft_engine::doc::NativeTarget>{
    match field {Field::Attachment{target,..}=>{let parent=target.attachment_parent().unwrap_or(target);matches!(parent,anicraft_engine::doc::NativeTarget::Paste{..}|anicraft_engine::doc::NativeTarget::Debris(_)).then_some(parent)},_=>None}
}
fn default_rows(app:&mut App,ui:&mut egui::Ui,rows:&[Row],in_motion:bool,frame:u32,instance:(anicraft_engine::doc::SymbolId,anicraft_engine::doc::ElementId)){
    use anicraft_engine::doc::NativeTarget as N;
    if rows.is_empty(){ui.small("No exposed properties on this phase");return;}
    let custom:Vec<_>=rows.iter().filter(|r|matches!(r.control.field,Field::Custom{..})).cloned().collect();
    if !custom.is_empty(){crate::theme::property_block(ui,("declared_channels",instance),"Channels",|ui|{render_default_rows(app,ui,&custom,in_motion,frame,false);});}
    let mut targets=Vec::new();for r in rows{if matches!(r.control.field,Field::Custom{..}){continue;}if !targets.contains(&r.control.target){targets.push(r.control.target);}}
    for target in targets{
        let Some(r)=rows.iter().find(|r|r.control.target==target) else{continue};
        let object_rows:Vec<_>=rows.iter().filter(|r|r.control.target==target).cloned().collect();
        crate::theme::property_block(ui,("puppet_object",app.s.object_document_id,instance,target),r.name.as_str(),|ui|{
            let base:Vec<_>=object_rows.iter().filter(|r|attachment_parent(r.control.field).is_none()).cloned().collect();
            render_default_rows(app,ui,&base,in_motion,frame,false);
            for (kind,pasted) in [("Pasted",true),("Debris",false)]{
                let mut parents=Vec::new();
                for r in &object_rows{
                    if let Some(parent)=attachment_parent(r.control.field){
                        if (if pasted {matches!(parent,N::Paste{..})}else{matches!(parent,N::Debris(_))}) && !parents.contains(&parent){parents.push(parent);}
                    }
                }
                if parents.is_empty(){continue;}
                crate::theme::property_block(ui,("puppet_attachment_kind",kind),kind,|ui|{
                    for parent in parents{
                        let members:Vec<_>=object_rows.iter().filter(|r|attachment_parent(r.control.field)==Some(parent)).cloned().collect();
                        let Some(first)=members.first()else{continue};
                        let label=attachment_label(app,frame,first.control,&first.control.field.label());
                        let name=label.split(" · ").next().unwrap_or(&label).strip_prefix(kind).unwrap_or(&label).trim();
                        crate::theme::property_block(ui,("puppet_attachment",parent),name,|ui|{
                            render_default_rows(app,ui,&members,in_motion,frame,true);
                        });
                    }
                });
            }
        });
    }
}
fn render_default_rows(app:&mut App,ui:&mut egui::Ui,rows:&[Row],in_motion:bool,frame:u32,nested:bool){
    let mut used=std::collections::HashSet::new();
    let label_for=|app:&App,control:Control,label:&str|{
        if nested {label.split_once(" · ").map(|(_,tail)|tail).unwrap_or(label).to_owned()}else{attachment_label(app,frame,control,label)}
    };
    for r in rows{
        if used.contains(&r.control){continue;}
        let target=r.control.target;
        if let Some((label,fields,color))=group(r.control.field){
            let group:Vec<_>=fields.iter().filter_map(|f|rows.iter().find(|r|r.control==(Control{target,field:*f})).cloned()).collect();
            if group.len()==fields.len(){for r in &group{used.insert(r.control);}let label=if matches!(r.control.field,Field::Custom{..}){r.name.clone()}else{label_for(app,r.control,&label)};controls_row(app,ui,&label,&group,color.as_deref(),in_motion,None);continue;}
        }
        used.insert(r.control);let label=if matches!(r.control.field,Field::Custom{..}){r.name.clone()}else{label_for(app,r.control,&r.control.field.label())};controls_row(app,ui,&label,std::slice::from_ref(r),None,in_motion,None);
    }
}
fn child_heading(app: &mut App, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Puppet child").strong());
        if ui.button("Outer Puppet").clicked() { app.s.clear_puppet_child(); }
    });
}

/// Do not expose the outer transform when editing a selected child. Its editable
/// controls now live in the neighbouring contextual tab, not in Properties.
pub fn child_properties(app: &mut App, ui: &mut egui::Ui) -> bool {
    if app.s.puppet_child_target().is_none() || !controls_available(app,ui) { return false; }
    child_heading(app, ui);
    if app.s.puppet_child_target().is_some() && ui.button(tr!("Puppet Controls")).clicked() {
        app.dock_view.puppet_controls_tab = true;
    }
    true
}
