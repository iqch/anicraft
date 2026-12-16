//! Puppet authoring is a view mode. Declarations and values are normal document commands.
use crate::app::App;
use anicraft_engine::doc::{Element, ElementKind, Property, SymbolKind, Channel, FilterParam, FilterProp, puppet::{self, Control, Field, Target}};
use serde_json::json;
#[path = "puppet_layout.rs"]
mod layout;
#[path = "puppet_validation.rs"]
mod validation;
pub(crate) use validation::interactive_transform;

fn mode_id(app: &App) -> Option<egui::Id> {
    let id=app.s.editing_symbol()?;
    let sym=app.s.doc.library.iter().find(|s|s.id==id && s.kind==SymbolKind::MovieClip && s.usd.is_none())?;
    Some(egui::Id::unique(("puppet_authoring",app.s.object_document_id,sym.id.0)))
}
pub fn active(app:&App,ui:&egui::Ui)->bool {
    mode_id(app).is_some_and(|id| ui.data(|d|d.get_temp::<bool>(id).unwrap_or(false))) && puppet::phase(app.s.timeline(),app.s.frame).is_some()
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
fn grouped_menu(app:&mut App,ui:&mut egui::Ui,target:Target,fields:impl IntoIterator<Item=Field>){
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
#[derive(Clone)]
struct Row{control:Control,name:String,default:f32,value:Option<f32>,key:bool}
impl Row{fn shown(&self)->f32{self.value.unwrap_or(self.default)}}
// A group is kept in component order. Color units specify each channel's maximum.
fn group(field:Field)->Option<(String,Vec<Field>,Option<Vec<f32>>)> {
    use Property as P;use Field as F;
    let motion=|a:&[Property]|a.iter().copied().map(F::Motion).collect::<Vec<_>>();
    Some(match field{
        F::Motion(P::X|P::Y)=>("Position".into(),motion(&[P::X,P::Y]),None),
        F::Motion(P::ScaleX|P::ScaleY)=>("Scale".into(),motion(&[P::ScaleX,P::ScaleY]),None),
        F::Motion(P::TintRed|P::TintGreen|P::TintBlue)=>("Tint color".into(),motion(&[P::TintRed,P::TintGreen,P::TintBlue]),Some(vec![255.0;3])),
        F::Motion(P::RedMultiplier|P::GreenMultiplier|P::BlueMultiplier|P::AlphaMultiplier)=>("Color multipliers".into(),motion(&P::ADVANCED[..4]),None),
        F::Motion(P::RedOffset|P::GreenOffset|P::BlueOffset|P::AlphaOffset)=>("Color offsets".into(),motion(&P::ADVANCED[4..]),None),
        F::FillComponent(_)=>("Fill color".into(),(0..4).map(F::FillComponent).collect(),Some(vec![1.0;4])),
        F::StrokeComponent(_)=>("Stroke color".into(),(0..4).map(F::StrokeComponent).collect(),Some(vec![1.0;4])),
        F::NativeControl{curve,index,component:0|1}=>(format!("Curve {curve} · CV {} position",index+1),(0..2).map(|component|F::NativeControl{curve,index,component}).collect(),None),
        F::NativeControl{curve,index,component:3..=6}=>(format!("Curve {curve} · CV {} color",index+1),(3..7).map(|component|F::NativeControl{curve,index,component}).collect(),Some(vec![1.0;4])),
        F::Motion(P::Filter(f))=>if let Some((color,_))=f.param.color(){
            (format!("Filter {} · {}",f.slot+1,color.key()),Channel::ALL.map(|ch|F::Motion(P::Filter(FilterProp{slot:f.slot,param:FilterParam::Color(color,ch)}))).to_vec(),Some(vec![255.0,255.0,255.0,100.0]))
        }else if matches!(f.param,FilterParam::BlurX|FilterParam::BlurY){
            (format!("Filter {} · Blur",f.slot+1),[FilterParam::BlurX,FilterParam::BlurY].map(|param|F::Motion(P::Filter(FilterProp{slot:f.slot,param}))).to_vec(),None)
        }else{return None},
        _=>return None,
    })
}
fn send_values(app:&mut App,rows:&[Row],values:&[f32]){
    if rows.len()!=values.len()||rows.iter().zip(values).any(|(r,v)|!r.control.field.accepts(*v)){return;}
    let edits: Vec<_> = rows.iter().zip(values).map(|(r,v)| (r.control,Some(*v))).collect();
    if !validation::allow(app, &edits) { return; }
    let data:Vec<_>=edits.iter().map(|(control,value)|json!({"control":control,"value":value})).collect();
    crate::panels::live(app,"Puppet value","element.set_puppet_values",json!({"values":data}));
}
fn numeric(ui:&mut egui::Ui,row:&Row,compact:bool,limits:Option<[f32;2]>)->(f32,bool){
    let mut v=row.shown();let unit=row.control.field.unit();
    let range=row.control.field.range();
    let range=if let Some([lo,hi])=limits { (*range.start()).max(lo)..=(*range.end()).min(hi) } else {range};
    let mut drag=egui::DragValue::new(&mut v).speed(0.1).range(range).clamp_existing_to_range(false);
    if !unit.is_empty(){drag=drag.suffix(format!(" {unit}"));}
    if compact{let label=match row.control.field{Field::Motion(Property::X|Property::ScaleX)=>"X",Field::Motion(Property::Y|Property::ScaleY)=>"Y",Field::NativeControl{component:0,..}=>"X",Field::NativeControl{component:1,..}=>"Y",_=>""};if !label.is_empty(){drag=drag.prefix(format!("{label} "));}}
    let changed=ui.add(drag).on_hover_text(row.control.field.label()).changed();(v,changed)
}
fn controls_row(app:&mut App,ui:&mut egui::Ui,label:&str,rows:&[Row],color:Option<&[f32]>,in_motion:bool,limits:Option<[f32;2]>){
    ui.horizontal_wrapped(|ui| controls_inline(app,ui,label,rows,color,in_motion,limits));
}
fn controls_inline(app:&mut App,ui:&mut egui::Ui,label:&str,rows:&[Row],color:Option<&[f32]>,in_motion:bool,limits:Option<[f32;2]>){
    let controls:Vec<_>=rows.iter().map(|r|r.control).collect();
    ui.push_id((controls.first(),label),|ui|{
            ui.label(label);
            if let Some(max)=color{
                let mut rgba=[255u8;4];
                for (i,r) in rows.iter().enumerate(){rgba[i]=(r.shown()/max[i]*255.0).round().clamp(0.0,255.0) as u8;}
                let changed=if rows.len()==3{let mut rgb=[rgba[0],rgba[1],rgba[2]];let changed=crate::colour::button(ui,&mut rgb).changed();rgba[..3].copy_from_slice(&rgb);changed}else{crate::colour::button_alpha(ui,&mut rgba).changed()};
                if changed{send_values(app,rows,&(0..rows.len()).map(|i|rgba[i] as f32/255.0*max[i]).collect::<Vec<_>>());}
            }else{
                let mut changed=false;let mut values=Vec::new();
                for r in rows{ui.push_id(r.control,|ui|{let (v,c)=numeric(ui,r,rows.len()>1,limits);values.push(v);changed|=c;});}
                if changed{send_values(app,rows,&values);}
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
            if rows.iter().any(|r|r.value.is_some()) && ui.small_button("Reset").clicked(){
                let edits: Vec<_> = controls.iter().map(|c| (*c,None)).collect();
                if validation::allow(app, &edits) {
                    let values:Vec<_>=controls.iter().map(|c|json!({"control":c,"value":null})).collect();
                    app.run("element.set_puppet_values",json!({"values":values}));
                }
            }
            if rows.len()>1{ui.menu_button("…",|ui|{
                for r in rows{ui.horizontal(|ui|{ui.label(r.control.field.label());let (v,changed)=numeric(ui,r,false,limits);if changed{send_values(app,std::slice::from_ref(r),&[v]);}});}
            }).response.on_hover_text("Individual channels");}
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

pub(crate) fn controls_available(app: &App) -> bool {
    selected_puppet(app).is_some()
}

/// The contextual inspector uses the exact same command/animation path as R228.
pub(crate) fn controls_panel(app: &mut App, ui: &mut egui::Ui) {
    let Some(element) = selected_puppet(app) else { return };
    // Phase is a property of the outer instance, including when a child is selected.
    // Rebuild rows only on the next UI pass after a successful phase change.
    if phase_selector(app, ui, &element) { return; }
    ui.separator();
    if app.s.puppet_child_target().is_some() {
        child_heading(app, ui);
    }
    let target = app.s.puppet_child_target();
    validation::trust_ui(app, ui);
    instance_values_for(app, ui, &element, target);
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
    });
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
fn instance_values_for(app:&mut App,ui:&mut egui::Ui,e:&Element,only:Option<Target>){
    let ElementKind::Symbol{symbol,playback,..}=&e.kind else{return};
    let Some(sym)=app.s.doc.library.iter().find(|s|s.id==*symbol&&puppet::ready(s))else{ui.small("Puppet definition is unavailable or its label layer is incomplete.");return};
    let Some(frame)=playback.puppet_phase else{return};let Some(phase)=puppet::phase(&sym.timeline,frame)else{ui.small("Puppet phase is unavailable.");return};
    let motion=app.s.timeline().layer(app.s.layer).and_then(|l|l.keyframe_at(app.s.frame)).and_then(|k|{
        let m=k.motion.as_ref()?;if k.elements.get(m.target_index(&k.elements)?)?.id!=e.id{return None;}Some((m,app.s.frame-k.start))
    });
    let in_motion=motion.is_some();
    let rows:Vec<_>=phase.puppet_controls.iter().filter(|c|only.is_none_or(|t|c.target==t)).filter_map(|c|{
        let (name,default)=puppet::source_value(&app.s.doc,sym,frame,*c)?;
        let value=playback.puppet_values.iter().rev().find(|v|v.phase==phase.label&&v.control==*c).map(|v|v.value);
        let key=motion.is_some_and(|(m,f)|m.puppet_tracks.iter().any(|t|t.symbol==*symbol&&t.phase==phase.label&&t.control==*c&&t.keys.iter().any(|k|k.frame==f)));
        Some(Row{control:*c,name,default,value,key})
    }).collect();
    // JSON is presentation only. Resolve against the current phase's already exposed rows.
    if only.is_none() {
        let parsed=layout::parse_scopes(&phase.description,&sym.description);
        match parsed {
            Ok(Some(spec)) => {
                let tabs=layout::resolve(&app.s.doc,sym,frame,&rows,spec);
                let id=ui.make_persistent_id(("puppet_layout_tab",app.s.object_document_id,symbol.0,e.id.0,frame));
                let module = phase.python_source.clone();
                if layout::show(app,ui,id,&tabs,in_motion,&module) {return;}
            }
            Err(error) => {ui.small(format!("Puppet layout: {error}"));}
            Ok(None) => {}
        }
    }
    default_rows(app,ui,&rows,in_motion);
}
fn default_rows(app:&mut App,ui:&mut egui::Ui,rows:&[Row],in_motion:bool){
    if rows.is_empty(){ui.small("No exposed properties on this phase");return;}
    let mut used=std::collections::HashSet::new();
    let mut targets=Vec::new();for r in rows{if !targets.contains(&r.control.target){targets.push(r.control.target);}}
    for target in targets{
        if let Some(r)=rows.iter().find(|r|r.control.target==target){ui.label(egui::RichText::new(r.name.as_str()).strong());}
        for r in rows.iter().filter(|r|r.control.target==target){
            if used.contains(&r.control){continue;}
            if let Some((label,fields,color))=group(r.control.field){
                let group:Vec<_>=fields.iter().filter_map(|f|rows.iter().find(|r|r.control==(Control{target,field:*f})).cloned()).collect();
                if group.len()==fields.len(){for r in &group{used.insert(r.control);}controls_row(app,ui,&label,&group,color.as_deref(),in_motion,None);continue;}
            }
            used.insert(r.control);controls_row(app,ui,&r.control.field.label(),std::slice::from_ref(r),None,in_motion,None);
        }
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
    if app.s.puppet_child_target().is_none() || !controls_available(app) { return false; }
    child_heading(app, ui);
    if app.s.puppet_child_target().is_some() && ui.button(tr!("Puppet Controls")).clicked() {
        app.dock_view.puppet_controls_tab = true;
    }
    true
}
