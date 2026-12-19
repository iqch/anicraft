//! Non-modal, phase-local editor for the controls array. Description metadata
//! outside the array is merged from the live authored key at save time.
use super::{layout, Row};
use crate::app::App;
use anicraft_engine::doc::{SymbolId,LayerId,Symbol,Keyframe,puppet};
use serde_json::{json,Value};

#[derive(Clone,Copy,PartialEq,Eq,Hash,Debug)]
struct Target { document:u64, symbol:SymbolId, layer:LayerId, frame:u32 }
#[derive(Clone,Copy)]
enum Pending { Open(Target) }
#[derive(Clone)]
enum Recovery { Reload, Overwrite(Option<Value>) }
#[derive(Clone)]
struct Preview {
    revision:u64,
    description:String,
    label:String,
    rows:Vec<Row>,
    live:Result<Option<Value>,String>,
    checked:Option<(String,Result<(),String>,bool)>,
}
#[derive(Clone)]
struct Editor {
    preview:Option<Preview>,
    target:Target,
    symbol_name:String,
    phase_name:String,
    text:String,
    original:String,
    original_controls:Option<Value>,
    pending:Option<Pending>,
    recovery:Option<Recovery>,
    insertion:Option<String>,
    value_insertion:Option<String>,
}
fn slot()->egui::Id{egui::Id::unique("puppet_layout_editor")}
fn source(app:&App,target:Target)->Option<(&Symbol,&Keyframe)> {
    if target.document!=app.s.object_document_id{return None;}
    let sym=app.s.doc.symbol(target.symbol)?;
    let layer=puppet::label_layer(&sym.timeline)?;
    if layer.id!=target.layer{return None;}
    let key=layer.keyframe_starting_at(target.frame).and_then(|i|layer.keyframes.get(i))?;
    Some((sym,key))
}
fn wrapper(text:&str)->Result<Value,String>{
    if text.trim_start().starts_with('{'){
        let value:Value=serde_json::from_str(text).map_err(|e|format!("Invalid Description JSON: {e}"))?;
        if !value.is_object(){return Err("Description must be a JSON object".into());}
        Ok(value)
    }else if text.trim().is_empty(){Ok(json!({}))}
    else{Ok(json!({"description":text}))}
}
fn load(app:&App,target:Target)->Option<Editor>{
    let (sym,key)=source(app,target)?;
    let root=wrapper(&key.description);
    let original_controls=root.ok().and_then(|v|v.get("controls").cloned());
    let text=serde_json::to_string_pretty(&original_controls.clone().unwrap_or_else(||json!([]))).ok()?;
    Some(Editor{preview:None,target,symbol_name:sym.name.clone(),phase_name:key.label.clone(),original:text.clone(),text,original_controls,pending:None,recovery:None,insertion:None,value_insertion:None})
}
fn dirty(e:&Editor)->bool{e.text!=e.original}
pub(super) fn open(app:&App,ctx:&egui::Context,symbol:SymbolId,frame:u32){
    let Some(sym)=app.s.doc.symbol(symbol) else{return};
    let Some(layer)=puppet::label_layer(&sym.timeline) else{return};
    let Some(key)=layer.keyframe_at(frame) else{return};
    let target=Target{document:app.s.object_document_id,symbol,layer:layer.id,frame:key.start};
    let old=ctx.data_mut(|d|d.get_temp_mut_or_default::<Option<Editor>>(slot()).take());
    let next=match old{
        Some(mut e) if e.target==target=>{e.pending=None;Some(e)}
        Some(mut e) if e.target.document==target.document&&dirty(&e)=>{e.pending=Some(Pending::Open(target));Some(e)}
        _=>load(app,target),
    };
    if let Some(e)=next{ctx.data_mut(|d|d.insert_temp(slot(),Some(e)));ctx.request_repaint();}
}
fn rows(app:&App,e:&Editor)->Vec<Row>{
    let Some((sym,key))=source(app,e.target) else{return Vec::new()};
    puppet::phase_controls(key).iter().filter_map(|c|{
        let (name,default)=puppet::source_value(&app.s.doc,sym,e.target.frame,*c)?;
        Some(Row{control:*c,address:puppet::channel_address(&app.s.doc,sym,e.target.frame,*c),name,default,value:None,key:false,animated:false,choices:puppet::phase(&sym.timeline,e.target.frame).and_then(|k|puppet::declared_channel(k,*c)).map_or_else(Vec::new,|d|d.choices)})
    }).collect()
}
fn live_controls(app:&App,e:&Editor)->Result<Option<Value>,String>{
    let (_,key)=source(app,e.target).ok_or("The authored phase is no longer available")?;
    Ok(wrapper(&key.description)?.get("controls").cloned())
}
fn validated(app:&App,e:&Editor,rows:&[Row],overwrite:Option<&Option<Value>>)->Result<Value,String>{
    let (sym,key)=source(app,e.target).ok_or("The authored phase is no longer available")?;
    if key.label!=e.phase_name{return Err("The phase was renamed. Reopen the editor.".into());}
    let mut root=wrapper(&key.description)?;
    if root.get("controls")!=overwrite.unwrap_or(&e.original_controls).as_ref(){return Err("Controls changed outside this editor. Use Reload or Overwrite.".into());}
    if e.text.len()>256*1024{return Err("Controls exceed 256 KiB".into());}
    let controls:Value=serde_json::from_str(&e.text).map_err(|err|err.to_string())?;
    if !controls.is_array(){return Err("Controls must be a JSON array [ ... ]".into());}
    root["controls"]=controls;
    layout::validate_editor(&app.s.doc,sym,e.target.frame,rows,&root)?;
    Ok(root)
}
fn save(app:&mut App,e:&mut Editor,rows:&[Row],overwrite:Option<&Option<Value>>)->bool{
    let Ok(root)=validated(app,e,rows,overwrite) else{return false};
    let Ok(text)=serde_json::to_string_pretty(&root) else{return false};
    if app.run("description.set",json!({"symbol":e.target.symbol.0,"layer":e.target.layer.0,"frame":e.target.frame,"text":text})).is_none(){return false;}
    e.original_controls=root.get("controls").cloned();
    e.original=e.text.clone();
    true
}
const TAGS:&[(&str,&str)]=&[
    ("type","float | int | enum | bool | color | clip | rgb | rgba | vec2 | tab | group | label | icon | button"),
    ("controls","array of child controls for group"),
    ("opt","local | effector; string or array"),
    ("name","string; title / property label"),
    ("#","channel address or label / icon / button body"),
    ("lim","[min, max]; numeric properties"),
    ("slider","true | false; int / float"),
    ("onscreen","true | false; movable Stage control"),
    ("no wrap","true | false"),
    ("pre-space","0–1024"),
    ("post-space","0–1024"),
    ("hidden","true | false"),
    ("size","1–256; icon size"),
    ("icon","PNG / SVG path; button or group icon"),
    ("python:call","function name"),
    ("python:run","Python source string"),
    ("default","initial value for addressless control"),
    ("python:onChange","function name for a property"),
    ("auto","true"),
];

fn byte_at(s:&str,index:usize)->usize{s.char_indices().nth(index).map(|(i,_)|i).unwrap_or(s.len())}
// Locate the nearest JSON key, ignoring colons inside quoted strings.
fn nearest_value(s:&str,cursor:usize)->Option<(usize,usize)>{
    let mut best=None;let mut distance=usize::MAX;
    let mut quoted=false;let mut escaped=false;let mut closing=None;
    for (i,c) in s.char_indices(){
        if quoted {if escaped{escaped=false;}else if c=='\\'{escaped=true;}else if c=='"'{quoted=false;closing=Some(i);}continue;}
        if c=='"'{quoted=true;continue;}
        if c!=':'{if !c.is_whitespace(){closing=None;}continue;}
        let Some(key_end)=closing.take() else{continue};
        let tail=&s[i+1..];let a=i+1+tail.len()-tail.trim_start().len();
        let mut stream=serde_json::Deserializer::from_str(&s[a..]).into_iter::<Value>();
        let b=if matches!(stream.next(),Some(Ok(_))){a+stream.byte_offset()}else{a};
        let d=s[..key_end].chars().count().abs_diff(cursor);
        if d<distance{distance=d;best=Some((s[..a].chars().count(),s[..b].chars().count()));}
    }best
}

pub(crate) fn panel(app:&mut App,ui:&mut egui::Ui){
    let ctx=&ui.ctx().clone();
    let Some(mut e)=ctx.data_mut(|d|d.get_temp_mut_or_default::<Option<Editor>>(slot()).take()) else{ui.label("Choose Edit UI… beside a Puppet phase to begin.");return};
    if e.target.document!=app.s.object_document_id{ui.label("Choose Edit UI… in the current document.");ctx.data_mut(|d|d.insert_temp(slot(),Some(e)));return;}
    let key=source(app,e.target).map(|(_,k)|k);
    let mut preview=e.preview.take().filter(|p|p.revision==app.s.revision &&
        p.live.is_ok() && key.is_some_and(|k|k.description==p.description && k.label==p.label))
        .unwrap_or_else(||Preview{
            revision:app.s.revision,
            description:key.map_or_else(String::new,|k|k.description.to_string()),
            label:key.map_or_else(String::new,|k|k.label.to_string()),
            rows:rows(app,&e),live:live_controls(app,&e),checked:None,
        });
    let rows=&preview.rows;
    let mut save_clicked=false;
    let mut recovery_confirmed=false;
    let live=&preview.live;
    let conflict=live.as_ref().is_ok_and(|v|v!=&e.original_controls);
    let mut decision=None; // true = save, false = discard
    let id=egui::Id::unique(("puppet_layout_text",e.target));
        let (draft,status,can_overwrite)=preview.checked.take()
            .filter(|(text,_,_)|*text==e.text)
            .unwrap_or_else(||{
                let status=validated(app,&e,rows,None).map(|_|());
                let allow=conflict && live.as_ref().is_ok_and(|v|validated(app,&e,rows,Some(v)).is_ok());
                (e.text.clone(),status,allow)
            });
        ui.horizontal_wrapped(|ui|{
            ui.heading(format!("{} / {} (frame {})",e.symbol_name,e.phase_name,e.target.frame+1));
            save_clicked=ui.add_enabled(status.is_ok(),egui::Button::new("Save")).clicked();
            if ui.add_enabled(source(app,e.target).is_some(),egui::Button::new("Reload")).clicked(){e.recovery=Some(Recovery::Reload);}
            if conflict {
                if let Ok(current)=live {
                    if ui.add_enabled(can_overwrite,egui::Button::new("Overwrite")).clicked(){e.recovery=Some(Recovery::Overwrite(current.clone()));}
                }
            }
            match &status{Ok(_)=>{ui.label("Valid JSON controls");},Err(err)=>{ui.colored_label(egui::Color32::LIGHT_RED,err);}}
            if dirty(&e){ui.label("Unsaved changes");}
        });
        ui.separator();
        let width=ui.available_width().max(1.0);
        let footer=4.0+if e.pending.is_some(){65.0}else{0.0}+if e.recovery.is_some(){65.0}else{0.0};
        let height=(ui.available_height()-footer).max(40.0);
        let side=(width*0.24).clamp(1.0,270.0);
        let center=(width-2.0*side-2.0*ui.spacing().item_spacing.x).max(1.0);
        ui.horizontal_top(|ui|{
            ui.allocate_ui_with_layout(egui::vec2(side,height),egui::Layout::top_down(egui::Align::Min),|ui|{
                ui.set_width(side);
                ui.strong("Channels");
                egui::ScrollArea::vertical().id_salt("channels").max_height((height-28.0).max(1.0)).show(ui,|ui|{
                    for row in rows{
                        if ui.add(egui::Button::new(row.address.as_str()).wrap()).clicked(){
                            // Feed a normal paste event into the text editor,
                            // preserving its Unicode cursor, selection and local undo history.
                            let address=if rows.iter().filter(|r|r.address.chars().filter(|c|!c.is_whitespace()).flat_map(char::to_lowercase).eq(row.address.chars().filter(|c|!c.is_whitespace()).flat_map(char::to_lowercase))).count()>1{
                                serde_json::to_string(&row.control).unwrap_or_else(|_|row.address.clone())
                            }else{row.address.clone()};
                            e.insertion=Some(format!("\"#\":{},",json!(address)));
                            ctx.request_repaint();
                        }
                    }
                });
            });
            ui.allocate_ui_with_layout(egui::vec2(center,height),egui::Layout::top_down(egui::Align::Min),|ui|{
                ui.set_width(center);
                ui.strong("controls");
                egui::ScrollArea::vertical().id_salt("controls_text").max_height((height-28.0).max(1.0)).auto_shrink([false,false]).show(ui,|ui|{
                    crate::panels::description_begin(ui,id,true);
                    let response=ui.add(egui::TextEdit::multiline(&mut e.text).id(id).code_editor().desired_width((center-14.0).max(1.0)).min_size(egui::vec2((center-14.0).max(1.0),(height-32.0).max(40.0))));
                    crate::panels::description_menu(ui,&response,true);
                    if response.has_focus() {
                        if let Some(range)=egui::TextEdit::load_state(ctx,id).and_then(|st|st.cursor.char_range()) {
                            ctx.data_mut(|d|d.insert_temp(id.with("insert_selection"),range));
                        }
                    }
                });
            });
            ui.allocate_ui_with_layout(egui::vec2(side,height),egui::Layout::top_down(egui::Align::Min),|ui|{
                ui.set_width(side);
                ui.strong("Supported tags");
                egui::ScrollArea::vertical().id_salt("tags").max_height((height-28.0).max(1.0)).show(ui,|ui|{
                    for (tag,values) in TAGS{
                        let default=match *tag { "lim"=>"[0, 0]", "controls"=>"[]", "no wrap"|"hidden"=>"false", "slider"|"onscreen"|"auto"=>"true", "pre-space"|"post-space"=>"0", "size"=>"1", "default"=>"0", _=>"\"\"" };
                        if ui.add(egui::Button::new(*tag).fill(egui::Color32::from_rgb(0,153,0))).clicked(){e.insertion=Some(format!("{}:{},",json!(tag),default));}
                        let options:&[&str]=match *tag {
                            "type"=>&["float","int","enum","bool","color","clip","rgb","rgba","vec2","tab","group","label","icon","button"],
                            "no wrap"|"hidden"|"onscreen"|"slider"=>&["true","false"],
                            "opt"=>&["local","effector"],
                            _=>&[],
                        };
                        if options.is_empty(){ui.label(*values);}else{ui.horizontal_wrapped(|ui|{
                            for value in options {if ui.small_button(*value).clicked(){e.value_insertion=Some(if matches!(*tag,"type"|"opt"){json!(value).to_string()}else{value.to_string()});}}
                        });}
                        ui.add_space(3.0);
                    }
                });
            });
        });
        if e.insertion.is_some() || e.value_insertion.is_some() {
            let range=ctx.data(|d|d.get_temp::<egui::text::CCursorRange>(id.with("insert_selection")))
                .or_else(||egui::TextEdit::load_state(ctx,id).and_then(|st|st.cursor.char_range()));
            let count=e.text.chars().count();
            let (mut start,mut end)=range.map(|r| {
                let a: usize = r.primary.index.into();
                let b: usize = r.secondary.index.into();
                (a.min(b).min(count), a.max(b).min(count))
            }).unwrap_or((count,count));
            let fragment=if let Some(value)=e.value_insertion.take(){
                if let Some((a,b))=nearest_value(&e.text,start){start=a;end=b;Some(value)}else{None}
            }else{e.insertion.take()};
            if let Some(fragment)=fragment {
                let a=byte_at(&e.text,start);let b=byte_at(&e.text,end);
                e.text.replace_range(a..b,&fragment);
                let cursor=egui::text::CCursorRange::one(egui::text::CCursor::new(start+fragment.chars().count()));
                if let Some(mut st)=egui::TextEdit::load_state(ctx,id){st.cursor.set_char_range(Some(cursor));st.store(ctx,id);}
                ctx.data_mut(|d|d.insert_temp(id.with("insert_selection"),cursor));
                ctx.memory_mut(|m|m.request_focus(id));ctx.request_repaint();
            }
        }
        if let Some(recovery)=e.recovery.clone(){
            ui.separator();
            let (message,enabled)=match &recovery {
                Recovery::Reload=>("Reload current controls and discard the editor draft?",source(app,e.target).is_some()),
                Recovery::Overwrite(expected)=>("Replace the current document controls with this draft?",can_overwrite && live.as_ref().ok()==Some(expected)),
            };
            ui.label(message);
            ui.horizontal(|ui|{
                if ui.add_enabled(enabled,egui::Button::new("Confirm")).clicked(){recovery_confirmed=true;}
                if ui.button("Cancel").clicked(){e.recovery=None;}
            });
        }
        if e.pending.is_some(){
            ui.separator();
            ui.label("Save changes before leaving this phase?");
            ui.horizontal(|ui|{
                if ui.add_enabled(status.is_ok(),egui::Button::new("Save and continue")).clicked(){decision=Some(true);}
                if ui.button("Discard changes").clicked(){decision=Some(false);}
                if ui.button("Cancel").clicked(){e.pending=None;}
            });
        }
    if draft != e.text { ctx.request_repaint(); }
    if !recovery_confirmed && !save_clicked && decision.is_none(){
        preview.checked=Some((draft,status,can_overwrite));
        e.preview=Some(preview);
        ctx.data_mut(|d|d.insert_temp(slot(),Some(e)));
        return;
    }
    let fresh=self::rows(app,&e);
    if recovery_confirmed {
        match e.recovery.take(){
            Some(Recovery::Reload)=>{if let Some(mut next)=load(app,e.target){next.pending=e.pending;e=next;ctx.data_mut(|d|d.remove::<egui::text::CCursorRange>(id.with("insert_selection")));}},
            Some(Recovery::Overwrite(expected))=>{save(app,&mut e,&fresh,Some(&expected));},
            None=>{}
        }
    }
    if save_clicked{save(app,&mut e,&fresh,None);}
    if let Some(do_save)=decision{
        if !do_save||save(app,&mut e,&fresh,None){
            match e.pending.take(){
                Some(Pending::Open(target))=>{if let Some(next)=load(app,target){e=next;}},
                None=>{}
            }
        }
    }
    ctx.data_mut(|d|d.insert_temp(slot(),Some(e)));
}
