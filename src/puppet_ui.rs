//! Puppet authoring is a view mode. Declarations and values are normal document commands.
use crate::app::App;
use anicraft_engine::doc::{Element, ElementKind, Property, SymbolKind, Channel, FilterParam, FilterProp, puppet::{self, Control, Field, Target}};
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
#[derive(Clone)]
struct Row{control:Control,address:String,name:String,default:f32,value:Option<f32>,key:bool}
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
        F::JointColor(_)=>("Joint color".into(),(0..4).map(F::JointColor).collect(),Some(vec![1.0;4])),
        F::FillComponent(_)=>("Fill color".into(),(0..4).map(F::FillComponent).collect(),Some(vec![1.0;4])),
        F::StrokeComponent(_)=>("Stroke color".into(),(0..4).map(F::StrokeComponent).collect(),Some(vec![1.0;4])),
        F::Attachment{target,param:puppet::AttachmentParam::Color(_)}=>{
            let fields:Vec<_>=(0..4).map(|i|F::Attachment{target,param:puppet::AttachmentParam::Color(i)}).collect();
            (format!("{} · Color",fields[0].label().trim_end_matches(" · R")),fields,Some(vec![1.0;4]))
        }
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
    let speed=match row.control.field {
        Field::Attachment{param:puppet::AttachmentParam::From|puppet::AttachmentParam::To|puppet::AttachmentParam::Position|puppet::AttachmentParam::U,..}=>0.001,
        Field::EffectorStrength|Field::Attachment{..}=>0.01,
        _=>0.1,
    };
    let mut drag=crate::numeric_drag::DragValue::new(&mut v).speed(speed).range(range).clamp_existing_to_range(false);
    if !unit.is_empty(){drag=drag.suffix(format!(" {unit}"));}
    if compact{let label=match row.control.field{Field::Motion(Property::X|Property::ScaleX)=>"X",Field::Motion(Property::Y|Property::ScaleY)=>"Y",Field::NativeControl{component:0,..}=>"X",Field::NativeControl{component:1,..}=>"Y",_=>""};if !label.is_empty(){drag=drag.prefix(format!("{label} "));}}
    let changed=ui.add(drag).on_hover_text(row.control.field.label()).changed();(v,changed)
}
fn controls_row(app:&mut App,ui:&mut egui::Ui,label:&str,rows:&[Row],color:Option<&[f32]>,in_motion:bool,limits:Option<[f32;2]>){
    ui.horizontal_wrapped(|ui| controls_inline(app,ui,label,rows,color,in_motion,limits));
}
fn controls_inline(app:&mut App,ui:&mut egui::Ui,label:&str,rows:&[Row],color:Option<&[f32]>,in_motion:bool,limits:Option<[f32;2]>){
    controls_inline_impl(app,ui,label,rows,color,in_motion,limits,true);
}
fn clip_controls_inline(app:&mut App,ui:&mut egui::Ui,label:&str,rows:&[Row],in_motion:bool,effector:bool){
    controls_inline_impl(app,ui,label,rows,None,in_motion,None,effector);
}
fn controls_inline_impl(app:&mut App,ui:&mut egui::Ui,label:&str,rows:&[Row],color:Option<&[f32]>,in_motion:bool,limits:Option<[f32;2]>,effector:bool){
    let controls:Vec<_>=rows.iter().map(|r|r.control).collect();
    ui.push_id((controls.first(),label),|ui|{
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
            if let [row]=rows && matches!(row.control.field,Field::JointConstraint|Field::JointEffector){
                let mut options=Vec::new();
                if row.control.field==Field::JointConstraint{
                    options.extend([(0.0,"Free".to_string()),(1.0,"Pinned".into()),(2.0,"Sticky".into())]);
                }else{
                    if effector && row.default<0.0 {options.push((-1.0,"Internal".to_string()));}
                    if effector {options.push((0.0,"None".into()));}
                    if let Some(parent)=selected_puppet(app){
                        options.extend(puppet::effector_choices(&app.s.doc,app.s.timeline(),app.s.frame,parent.id)
                            .into_iter().map(|(id,name)|(id.0 as f32,if effector{name}else{name.replace(" / ",".")})));
                    }
                }
                let current=row.shown();
                let title=options.iter().find(|(v,_)|*v==current).map(|(_,label)|label.clone())
                    .unwrap_or_else(||format!("Missing clip #{current}"));
                egui::ComboBox::from_id_salt("joint_choice").selected_text(title).show_ui(ui,|ui|{
                    for (v,mut name) in options{
                        if v<0.0 {name="Revert".into();}
                        if ui.selectable_label(v==current,name).clicked(){
                            if v<0.0{
                                if validation::allow(app,&[(row.control,None)]){
                                    app.run("element.set_puppet_values",json!({"values":[{"control":row.control,"value":null}]}));
                                }
                            }else{send_values(app,rows,&[v]);}
                            ui.close();
                        }
                    }
                });
            }else if let Some(max)=color{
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
        if ui.add_enabled(!phases.is_empty(),egui::Button::new("Edit UI…")).clicked(){
            layout_editor::open(app,ui.ctx(),*symbol,current);
            app.show_panel(crate::dock::Panel::PuppetUiEditor);
        }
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

fn instance_values_for(app:&mut App,ui:&mut egui::Ui,e:&Element,only:Option<Target>){
    let ElementKind::Symbol{symbol,playback,..}=&e.kind else{return};
    let Some(sym)=app.s.doc.library.iter().find(|s|s.id==*symbol&&puppet::ready(s))else{ui.small("Puppet definition is unavailable or its label layer is incomplete.");return};
    let Some(frame)=playback.puppet_phase else{return};let Some(phase)=puppet::phase(&sym.timeline,frame)else{ui.small("Puppet phase is unavailable.");return};
    let motion=app.s.timeline().layer(app.s.layer).and_then(|l|l.keyframe_at(app.s.frame)).and_then(|k|{
        let m=k.motion.as_ref()?;if k.elements.get(m.target_index(&k.elements)?)?.id!=e.id{return None;}Some((m,app.s.frame-k.start))
    });
    let in_motion=motion.is_some();
    let mut rows:Vec<_>=phase.puppet_controls.iter().filter(|c|only.is_none_or(|t|c.target==t)).filter_map(|c|{
        let (name,default)=puppet::source_value(&app.s.doc,sym,frame,*c)?;
        let value=playback.puppet_values.iter().rev().find(|v|v.phase==phase.label&&v.control==*c).map(|v|v.value);
        let key=motion.is_some_and(|(m,f)|m.puppet_tracks.iter().any(|t|t.symbol==*symbol&&t.phase==phase.label&&t.control==*c&&t.keys.iter().any(|k|k.frame==f)));
        Some(Row{control:*c,address:puppet::channel_address(&app.s.doc,sym,frame,*c),name,default,value,key})
    }).collect();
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
                let tabs=layout::resolve(&app.s.doc,sym,frame,&rows,spec);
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
    let mut targets=Vec::new();for r in rows{if !targets.contains(&r.control.target){targets.push(r.control.target);}}
    for target in targets{
        let Some(r)=rows.iter().find(|r|r.control.target==target) else{continue};
        let object_rows:Vec<_>=rows.iter().filter(|r|r.control.target==target).cloned().collect();
        egui::CollapsingHeader::new(r.name.as_str()).id_salt(("puppet_object",app.s.object_document_id,instance,target))
            .default_open(false).show(ui,|ui|{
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
                egui::CollapsingHeader::new(kind).id_salt(("puppet_attachment_kind",kind)).default_open(false).show(ui,|ui|{
                    for parent in parents{
                        let members:Vec<_>=object_rows.iter().filter(|r|attachment_parent(r.control.field)==Some(parent)).cloned().collect();
                        let Some(first)=members.first()else{continue};
                        let label=attachment_label(app,frame,first.control,&first.control.field.label());
                        let name=label.split(" · ").next().unwrap_or(&label).strip_prefix(kind).unwrap_or(&label).trim();
                        egui::CollapsingHeader::new(name).id_salt(("puppet_attachment",parent)).default_open(false).show(ui,|ui|{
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
            if group.len()==fields.len(){for r in &group{used.insert(r.control);}let label=label_for(app,r.control,&label);controls_row(app,ui,&label,&group,color.as_deref(),in_motion,None);continue;}
        }
        used.insert(r.control);let label=label_for(app,r.control,&r.control.field.label());controls_row(app,ui,&label,std::slice::from_ref(r),None,in_motion,None);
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
