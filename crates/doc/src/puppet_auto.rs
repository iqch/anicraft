//! Evaluation-only Python callbacks. No document mutation or UI dependency.
use crate::{Document, Symbol, MovieClipTiming, ElementKind};
use crate::puppet::{self, Control, Field, Target};
use serde_json::{Value,json};
use crate::puppet_address::{Row,Kind,addressed_fields};
use std::sync::{Mutex,OnceLock};
type Approval=(u64,String,String,String);
static TRUST_EPOCH:std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(0);
static TRUST:OnceLock<Mutex<Vec<Approval>>>=OnceLock::new();
pub fn trust(document:u64,phase:&str,symbol:&str,source:&str,enabled:bool){
    if let Ok(mut entries)=TRUST.get_or_init(||Mutex::new(Vec::new())).lock(){
        TRUST_EPOCH.fetch_add(1,std::sync::atomic::Ordering::Relaxed);
        let key=(document,phase.into(),symbol.into(),source.into());entries.retain(|v|v!=&key);if enabled{entries.push(key);}
    }
}
fn trusted(document:u64,phase:&str,symbol:&str,source:&str)->bool{
    crate::puppet_trust::trusted(phase,symbol,source) || std::env::var("ANICRAFT_TRUST_PUPPET_AUTO").is_ok_and(|v|v=="1") || TRUST.get().is_some_and(|m|m.lock().is_ok_and(|v|v.iter().any(|k|k.0==document&&k.1==phase&&k.2==symbol&&k.3==source)))
}
fn entries<'a>(items:&'a [Value],out:&mut Vec<&'a Value>,depth:usize){
    if depth>16{return;}for item in items{if out.len()>=puppet::MAX_CONTROLS{return;}if item["type"].as_str().is_some_and(|s|s.eq_ignore_ascii_case("group")){if let Some(a)=item["controls"].as_array(){entries(a,out,depth+1);}}else if item["auto"]==true&&item["python:onChange"].is_string()&&item["#"].is_string(){out.push(item);}}
}
type TraceKey=(u64,u64,u32,Vec<u64>);
static TRACE:OnceLock<Mutex<std::collections::VecDeque<(TraceKey,String)>>>=OnceLock::new();

/// Inspect the last evaluation without launching Python from a paint pass.
pub fn last_auto(document:u64,symbol:u64,phase:u32,instance:&[u64])->Option<String>{
    let history=TRACE.get()?.lock().ok()?;
    history.iter().rev().find(|((d,s,f,path),_)| *d==document && *s==symbol && *f==phase && path.as_slice()==instance)
        .map(|(_,msg)|msg.clone())
}
fn record(context:&Value,message:String){
    let Some(path)=context["instance"].as_array() else{return};
    let key=(context["document"].as_u64().unwrap_or_default(),context["symbol_id"].as_u64().unwrap_or_default(),
        context["phase_frame"].as_u64().unwrap_or_default() as u32,path.iter().filter_map(Value::as_u64).collect());
    if let Ok(mut history)=TRACE.get_or_init(||Mutex::new(std::collections::VecDeque::new())).lock(){
        history.retain(|(k,_)|*k!=key);
        if history.len()>=256 {history.pop_front();}
        history.push_back((key,message.chars().take(2048).collect()));
    }
}
pub(crate) fn evaluate(doc:&Document,sym:&Symbol,timing:&MovieClipTiming,frame:u32,instance:&[u64])->Option<MovieClipTiming>{
    if timing.puppet_phase!=Some(frame)||!puppet::ready(sym){return None;}
    let key=puppet::phase(&sym.timeline,frame)?;
    // Escaped JSON member names require the full parser.
    if ![key.description.as_str(),sym.description.as_str()].iter()
        .any(|s|s.contains("python:onChange") || s.contains('\\')){return None;}
    let phase_json=serde_json::from_str::<Value>(&key.description).ok();
    // Match the editor's fallback when the phase has channels but no layout.
    let root=phase_json.filter(|v|v["controls"].as_array().is_some_and(|a|!a.is_empty()))
        .or_else(||serde_json::from_str::<Value>(&sym.description).ok())?;
    let mut hooks=Vec::new();entries(root["controls"].as_array()?,&mut hooks,0);
    if hooks.is_empty(){return None;}
    let skipped=|reason:&str|{
        record(&json!({"instance":instance,"symbol_id":sym.id.0,"document":doc.puppet_session_id,"phase_frame":frame}),reason.to_owned());
        None
    };
    if !trusted(doc.puppet_session_id,&key.description,&sym.description,&key.python_source){return skipped("Python approval missing");}
    let mut rows=Vec::new();
    let mut address_rows=Vec::new();
    for c in puppet::phase_controls(key){
        let Some((name,default))=puppet::source_value(doc,sym,frame,c) else{continue};
        let value=timing.puppet_values.iter().rev().find(|v|v.phase==key.label&&v.control==c).map_or(default,|v|v.value);
        let address=puppet::channel_address(doc,sym,frame,c);
        address_rows.push(Row{control:c,address:address.clone(),name:name.clone(),default,value:Some(value),key:false,animated:false,choices:puppet::declared_channel(key,c).map_or_else(Vec::new,|d|d.choices)});
        rows.push(json!({"control":c,"name":name,"address":address,"legacy_address":puppet::legacy_channel_address(sym,c),"property":puppet::declared_channel(key,c).map_or_else(||c.field.label(),|d|d.label),"choices":puppet::declared_channel(key,c).map_or_else(Vec::new,|d|d.choices),"channel_type":match c.field{Field::Custom{kind:3,..}=>"enum",Field::Custom{kind:4,..}=>"bool",Field::Custom{kind:1,..}=>"int",Field::Custom{kind:2,..}=>"color_component",Field::Custom{..}=>"float",_=>"number"},"default":default,"value":value,"animated":false}));
    }
    let mut events=Vec::new();
    for h in hooks{
        let address=h["#"].as_str()?;let kind=h["type"].as_str().unwrap_or("float");
        let Ok(widget_kind)=Kind::parse(kind) else{continue};
        let Ok((matched,_))=addressed_fields(doc,sym,frame,&address_rows,address,widget_kind) else{continue};
        let controls:Vec<_>=matched.iter().map(|r|r.control).collect();
        let values:Vec<_>=matched.iter().map(|r|r.typed(r.shown())).collect();
        let value=if values.len()==1{json!(values[0])}else{json!(values)};
        let event=json!({"callback":h["python:onChange"],"parameter":{"name":h["name"].as_str().unwrap_or(address),"address":address,"type":kind,"controls":controls},"value":value});
        if !events.iter().any(|e:&Value|e["callback"]==event["callback"]&&e["parameter"]["controls"]==event["parameter"]["controls"]){events.push(event);}
    }
    if events.is_empty(){return skipped("No matching channel for auto controls");}
    let mut clips=Vec::new();
    let posed=sym.timeline.posed_instance();
    let tl=posed.as_ref();
    let scope=puppet::Scope::new(sym,timing,frame);
    for l in &tl.layers{
        if !puppet::element_layer(tl,l.id){continue;}
        let Some((_,els))=crate::evaluate_timeline_layer(doc,tl,l.id,frame) else{continue};
        for e in els.iter(){
            let ElementKind::Symbol{symbol,..}=&e.kind else{continue};
            if !doc.symbol(*symbol).is_some_and(|d|d.kind==crate::SymbolKind::MovieClip){continue;}
            let target=Target::Element{layer:l.id,id:e.id};
            let mut child=std::sync::Arc::clone(e);
            if let Some(scope)=scope{scope.apply_elements(l.id,std::slice::from_mut(&mut child));}
            let ElementKind::Symbol{symbol,playback,..}=&child.kind else{continue};let Some(def)=doc.symbol(*symbol)else{continue};
            let phases:Vec<_>=puppet::label_layer(&def.timeline).into_iter().flat_map(|l|l.keyframes.iter()).map(|k|json!({"name":k.label,"frame":k.start})).collect();
            clips.push(json!({"name":child.name,"control":Control{target,field:Field::ClipFrame},"frame":playback.puppet_phase.unwrap_or(0),"frames":def.timeline.frame_count(),"phases":phases}));
        }
    }
    let context=json!({"instance":instance,"symbol_id":sym.id.0,"document":doc.puppet_session_id,"trust_epoch":TRUST_EPOCH.load(std::sync::atomic::Ordering::Relaxed),"controls":rows,"clips":clips,"phase":key.label,"phase_frame":frame,"name":sym.name});
    let output=run_cached(&key.python_source,&context,&events,key)?;
    let changes=&output["changes"];
    let mut result=timing.clone();
    for change in changes.as_array()? {
        let Some((c,v))=valid_change(change,&context,key) else{continue};
        puppet::set_override(&mut result,&key.label,c,Some(v));
    }
    Some(result)
}
fn valid_change(change:&Value,context:&Value,key:&crate::Keyframe)->Option<(Control,f32)>{
    let c:Control=serde_json::from_value(change["control"].clone()).ok()?;
    let v=change["value"].as_f64()? as f32;
    if !c.field.accepts(v){return None;}
    if c.field==Field::ClipFrame {
        if !context["clips"].as_array()?.iter().any(|r|r["control"]==change["control"]&&r["frames"].as_u64().is_some_and(|n|v>=0.0&&(v as u64)<n)){return None;}
    } else if !puppet::exposed(key,c){return None;}
    if let Some(d)=puppet::declared_channel(key,c) && (v<d.limits[0]||v>d.limits[1]){return None;}
    Some((c,v))
}

fn run(source:&str,context:&Value,events:&[Value])->Option<Value>{
    use pyo3::prelude::*;
    thread_local! { static ACTIVE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
    if ACTIVE.with(|a|a.replace(true)){return None;}
    struct Reset; impl Drop for Reset {fn drop(&mut self){ACTIVE.with(|a|a.set(false));}}
    let _reset=Reset;
    use pyo3::types::PyDict;
    Python::attach(|py|{
        let globals=PyDict::new(py);
        let result=(||->PyResult<String>{
            let code=std::ffi::CString::new(include_str!("puppet_auto.py")).map_err(|e|pyo3::exceptions::PyValueError::new_err(e.to_string()))?;
            py.run(&code,Some(&globals),Some(&globals))?;
            globals.get_item("evaluate")?.ok_or_else(||pyo3::exceptions::PyRuntimeError::new_err("Missing evaluator"))?.call1((source,context.to_string(),serde_json::to_string(events).unwrap_or_default()))?.extract()
        })();
        match result{Ok(s)=>serde_json::from_str(&s).ok(),Err(e)=>{record(context,e.to_string());e.print(py);None}}
    })
}

// Keep the last successful sample per instance and phase, not a cache of arbitrary
// historical inputs: A -> B -> A must see B as old on the last transition.
fn run_cached(source:&str,context:&Value,events:&[Value],key:&crate::Keyframe)->Option<Value>{
    use std::collections::VecDeque;
    struct Sample { identity:String, input:String, events:Vec<Value>, output:Value }
    static HISTORY:OnceLock<Mutex<VecDeque<Sample>>>=OnceLock::new();
    let history=HISTORY.get_or_init(||Mutex::new(VecDeque::new()));
    let identity=serde_json::to_string(&(source,&context["document"],&context["trust_epoch"],&context["instance"],&context["symbol_id"],&context["phase_frame"],&context["phase"])).ok()?;
    let input=serde_json::to_string(&(context,events)).ok()?;
    let previous={
        let mut h=history.lock().ok()?;
        if let Some(i)=h.iter().position(|s|s.identity==identity){
            let sample=h.remove(i)?;
            if sample.input==input{let output=sample.output.clone();h.push_back(sample);return Some(output);}
            let values=sample.events.clone();h.push_back(sample);values
        }else{Vec::new()}
    };
    let mut pending=events.to_vec();
    for event in &mut pending{
        let old=previous.iter().find(|p|p["callback"]==event["callback"]&&p["parameter"]["controls"]==event["parameter"]["controls"]).map(|p|p["value"].clone()).unwrap_or(Value::Null);
        event["old"]=old;
    }
    let output=run(source,context,&pending)?;
    let mut lines:Vec<String>=events.iter().map(|e|format!("{} = {} → {}",e["parameter"]["address"].as_str().unwrap_or("?"),e["value"],e["callback"].as_str().unwrap_or("?"))).collect();
    for change in output["changes"].as_array()? {
        if valid_change(change,context,key).is_none(){
            lines.push(format!("Rejected value {}",change["value"]));
        } else if let Some(clip)=context["clips"].as_array()?.iter().find(|r|r["control"]==change["control"]){
            lines.push(format!("{}.frame = {}",clip["name"].as_str().unwrap_or("?"),change["value"]));
        }
    }
    lines.extend(output["issues"].as_array()?.iter().filter_map(Value::as_str).map(str::to_owned));
    record(context,lines.join("\n"));
    if let Ok(mut h)=history.lock(){
        h.retain(|s|s.identity!=identity);
        while h.len()>=256{h.pop_front();}
        h.push_back(Sample{identity,input,events:events.to_vec(),output:output.clone()});
    }
    Some(output)
}
