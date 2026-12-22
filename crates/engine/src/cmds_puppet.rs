//! Puppet authoring and per-instance overrides, through normal undoable commands.
use crate::{CommandSpec, EngineError, Result, Session};
use crate::params::{opt_u32,opt_u64};
use std::collections::BTreeMap;
use anicraft_doc::{ElementKind, LayerId, NativeOwner, SymbolId, SymbolKind, puppet::{self, Control, Target, Field, PuppetTrack}};
use serde_json::{Value, json};
use std::sync::Arc;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec { id:"motion.puppet_key", label:"Edit Puppet Key", menu:"", shortcut:None, params:"{action:set|move|remove|ease,control,frame,to?,value?,easing?}", mutates:true, run:motion_channel },
        CommandSpec {id:"puppet.phases",label:"Puppet Phases",menu:"",shortcut:None,params:"{symbol:id} returns readiness and named phases",mutates:false,run:phases},
        CommandSpec {id:"puppet.inspect",label:"Puppet Phase Objects",menu:"",shortcut:None,params:"{symbol:id,phase?:u32} returns targets, exposed controls and raw symbol/phase descriptions",mutates:false,run:inspect},
        CommandSpec { id:"puppet.set_label_layer", label:"Puppet Label Layer", menu:"", shortcut:None, params:"{layer:u64} designate a complete named-frame layer of the open MovieClip", mutates:true, run:set_label_layer },
        CommandSpec { id:"puppet.expose", label:"Expose Puppet Property", menu:"", shortcut:None, params:"{control:Control, enabled:bool} on the current named phase", mutates:true, run:expose },
        CommandSpec { id:"puppet.set_selectable", label:"Puppet Child Selectability", menu:"", shortcut:None, params:"{target:Target,enabled:bool} on current named phase", mutates:true, run:set_selectable },
        CommandSpec { id:"puppet.expose_many", label:"Expose Puppet Properties", menu:"", shortcut:None, params:"{controls:[Control],enabled:bool}", mutates:true, run:expose_many },
        CommandSpec { id:"file.list_puppet_presets", label:"List Puppet Presets", menu:"", shortcut:None, params:"{directory:string}", mutates:false, run:list_presets },
        CommandSpec { id:"file.read_puppet_preset", label:"Read Puppet Preset", menu:"", shortcut:None, params:"{directory:string,preset:string}", mutates:false, run:read_preset },
        CommandSpec { id:"file.save_puppet_preset", label:"Save Puppet Preset", menu:"", shortcut:None, params:"{directory:string,preset:string,overwrite?:bool}", mutates:false, run:save_preset },
        CommandSpec { id:"element.reset_puppet_channels", label:"Reset Channels", menu:"", shortcut:None, params:"{} reset the selected Puppet phase, keying only at existing keys", mutates:true, run:reset_channels },
        CommandSpec { id:"element.set_puppet_values", label:"Set Puppet Values", menu:"", shortcut:None, params:"{values:[{control,value:number|null}]}", mutates:true, run:set_values },
        CommandSpec { id:"element.remove_puppet_key", label:"Remove Puppet Property Key", menu:"", shortcut:None, params:"{controls:[Control]} at current motion key", mutates:true, run:remove_keys },
        CommandSpec { id:"element.set_puppet_ease", label:"Puppet Property Ease", menu:"", shortcut:None, params:"{controls:[Control],easing}", mutates:true, run:set_ease },
        CommandSpec { id:"element.set_puppet_value", label:"Set Puppet Value", menu:"", shortcut:None, params:"{control:Control, value:number|null} on selected Puppet instance; null resets to source", mutates:true, run:set_value },
    ]
}
fn state(msg: &str) -> EngineError { EngineError::State(msg.into()) }
fn param(msg: &str) -> EngineError { EngineError::Param(msg.into()) }
fn open_clip(s:&Session)->Result<SymbolId> {
    let id=s.editing_symbol().ok_or_else(||state("Open a MovieClip for editing"))?;
    if !s.doc.library.iter().any(|sym|sym.id==id && sym.kind==SymbolKind::MovieClip && sym.usd.is_none()) { return Err(state("Puppet authoring requires a local MovieClip")); }
    Ok(id)
}
fn set_label_layer(s:&mut Session,p:&Value)->Result<Value> {
    open_clip(s)?;
    let id=LayerId(p["layer"].as_u64().ok_or_else(||param("Expected label layer ID"))?);
    let tl=s.timeline();
    let layer=tl.layer(id).ok_or_else(||state("Label layer is missing"))?;
    if !puppet::valid_label_layer(layer,tl.frame_count()) { return Err(state("Puppet requires an empty layer with a unique named key on every frame")); }
    let tl=crate::editing::edited_mut(&mut s.doc,s.scene,&s.editing)?;
    // Keep declarations on the old layer (not active) if the user chooses another one.
    for layer in &mut tl.layers {
        let on=layer.id==id;
        if layer.puppet_labels!=on { Arc::make_mut(layer).puppet_labels=on; }
        Arc::make_mut(layer).discrete_phase=true;
    }
    Ok(json!({"layer":id.0}))
}
fn control(p:&Value)->Result<Control> { serde_json::from_value(p["control"].clone()).map_err(|_|param("Invalid Puppet control address")) }
fn expose(s:&mut Session,p:&Value)->Result<Value> {
    let symbol=open_clip(s)?;
    let c=control(p)?;
    let enabled=p["enabled"].as_bool().ok_or_else(||param("Expected enabled boolean"))?;
    let sym=s.doc.symbol(symbol).ok_or_else(||state("MovieClip is missing"))?;
    let layer=puppet::label_layer(&sym.timeline).ok_or_else(||state("MovieClip has no complete Puppet label layer"))?.id;
    let phase=puppet::phase(&sym.timeline,s.frame).ok_or_else(||state("Current frame has no Puppet phase"))?;
    if enabled && puppet::source_value(&s.doc,sym,s.frame,c).is_none() { return Err(state("This property is not available in the current phase")); }
    if enabled && !phase.puppet_controls.contains(&c) && phase.puppet_controls.len()>=puppet::MAX_CONTROLS { return Err(state("Too many Puppet controls on one phase")); }
    let frame=s.frame;
    let tl=crate::editing::edited_mut(&mut s.doc,s.scene,&s.editing)?;
    let layer=tl.layer_mut(layer).ok_or_else(||state("Puppet label layer is missing"))?;
    let i=layer.keyframe_starting_at(frame).ok_or_else(||state("Puppet phase is missing"))?;
    let key=layer.keyframe_mut(i).ok_or_else(||state("Puppet phase is missing"))?;
    key.puppet_controls.retain(|x|*x!=c);
    if enabled { key.puppet_controls.push(c); }
    Ok(json!({"enabled":enabled}))
}
fn expose_many(s:&mut Session,p:&Value)->Result<Value>{
    let controls:Vec<Control>=serde_json::from_value(p["controls"].clone()).map_err(|_|param("Invalid Puppet controls"))?;
    if controls.is_empty()||controls.len()>puppet::MAX_CONTROLS{return Err(param("Invalid control count"));}
    for c in &controls{expose(s,&json!({"control":c,"enabled":p["enabled"]}))?;}
    Ok(json!({"updated":controls.len()}))
}
fn set_selectable(s:&mut Session,p:&Value)->Result<Value>{
    let symbol=open_clip(s)?;
    let target:Target=serde_json::from_value(p["target"].clone()).map_err(|_|param("Invalid Puppet target"))?;
    let enabled=p["enabled"].as_bool().ok_or_else(||param("Expected enabled boolean"))?;
    let sym=s.doc.symbol(symbol).ok_or_else(||state("MovieClip missing"))?;
    let layer=puppet::label_layer(&sym.timeline).ok_or_else(||state("Puppet label layer missing"))?.id;
    if enabled && puppet::child_movieclip(&s.doc,sym,s.frame,target).is_none(){return Err(state("Select a visible child MovieClip"));}
    let frame=s.frame;
    let tl=crate::editing::edited_mut(&mut s.doc,s.scene,&s.editing)?;
    let layer=tl.layer_mut(layer).ok_or_else(||state("Puppet label layer missing"))?;
    let i=layer.keyframe_starting_at(frame).ok_or_else(||state("Puppet phase missing"))?;
    let key=layer.keyframe_mut(i).ok_or_else(||state("Puppet phase missing"))?;
    key.puppet_selectable.retain(|t|*t!=target);
    if enabled{if key.puppet_selectable.len()>=puppet::MAX_CONTROLS{return Err(state("Too many selectable children"));}key.puppet_selectable.push(target);}
    Ok(json!({"enabled":enabled}))
}
impl Session {
    /// Collect the complete phase independently of layout visibility and child selection.
    pub fn puppet_reset_edits(&self) -> Result<Vec<(Control, Option<f32>)>> {
        let selected = self.selected_elements();
        let [(layer, el)] = selected.as_slice() else { return Err(state("Select one Puppet instance")); };
        if *layer != self.layer || !self.selectable(*layer) { return Err(state("Select an editable Puppet instance")); }
        let ElementKind::Symbol { symbol, playback, .. } = &el.kind else { return Err(state("Select a Puppet MovieClip")); };
        let sym = self.doc.symbol(*symbol).filter(|s| puppet::ready(s)).ok_or_else(|| state("Puppet definition is not ready"))?;
        let frame = playback.puppet_phase.ok_or_else(|| state("Select a Puppet phase"))?;
        let phase = puppet::phase(&sym.timeline, frame).ok_or_else(|| state("Puppet phase missing"))?;
        let mut controls = puppet::phase_controls(phase);
        controls.extend(playback.puppet_values.iter().filter(|v| v.phase == phase.label && v.control.field == Field::ClipFrame).map(|v| v.control));
        let mut seen = std::collections::HashSet::new();
        Ok(controls.into_iter().filter(|c| seen.insert(*c)).filter_map(|c| {
            let (_, value) = puppet::source_value(&self.doc, sym, frame, c)?;
            Some((c, Some(value)))
        }).collect())
    }
}

fn preset_component(name: &str) -> Result<&str> {
    if name.is_empty() || name.trim() != name || name.ends_with('.') || name.chars().any(|c| c.is_control() || "/\\:<>|?*\"".contains(c)) {
        return Err(param("Invalid preset path component"));
    }
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.as_bytes()[3].is_ascii_digit()) {
        return Err(param("Reserved preset path component"));
    }
    Ok(name)
}

fn preset_folder(s: &Session, p: &Value) -> Result<std::path::PathBuf> {
    let selected = s.selected_elements();
    let [(_, el)] = selected.as_slice() else { return Err(state("Select one Puppet instance")); };
    let ElementKind::Symbol { symbol, playback, .. } = &el.kind else { return Err(state("Select a Puppet MovieClip")); };
    let sym = s.doc.symbol(*symbol).filter(|s| puppet::ready(s)).ok_or_else(|| state("Puppet definition is not ready"))?;
    let frame = playback.puppet_phase.ok_or_else(|| state("Select a Puppet phase"))?;
    let phase = puppet::phase(&sym.timeline, frame).ok_or_else(|| state("Puppet phase missing"))?;
    let directory = p["directory"].as_str().filter(|v| !v.is_empty()).ok_or_else(|| param("Expected preset directory"))?;
    Ok(std::path::Path::new(directory).join(preset_component(&sym.name)?).join(preset_component(&phase.label)?))
}

fn list_presets(s: &mut Session, p: &Value) -> Result<Value> {
    let folder = preset_folder(s, p)?;
    crate::access::check(&folder, crate::access::Access::Read)?;
    let mut names: Vec<String> = crate::vfs::list(&folder, 100_000).into_iter().filter_map(|path| {
        if path.extension()?.to_str()? != "json" || !crate::vfs::is_file(&path) { return None; }
        let name = path.file_stem()?.to_str()?;
        preset_component(name).ok().map(str::to_owned)
    }).collect();
    names.sort();
    names.dedup();
    Ok(json!({"presets":names}))
}

fn read_preset(s: &mut Session, p: &Value) -> Result<Value> {
    let folder = preset_folder(s, p)?;
    let preset = preset_component(p["preset"].as_str().ok_or_else(|| param("Expected preset key"))?)?;
    let bytes = crate::vfs::read_bounded(&folder.join(format!("{preset}.json")), 16 * 1024 * 1024)?;
    let values: BTreeMap<String, Value> = serde_json::from_slice(&bytes).map_err(|e| EngineError::Format(e.to_string()))?;
    let selected = s.selected_elements();
    let [(_, el)] = selected.as_slice() else { return Err(state("Select one Puppet instance")); };
    let ElementKind::Symbol { symbol, playback, .. } = &el.kind else { return Err(state("Select a Puppet MovieClip")); };
    let sym = s.doc.symbol(*symbol).filter(|s| puppet::ready(s)).ok_or_else(|| state("Puppet definition is not ready"))?;
    let frame = playback.puppet_phase.ok_or_else(|| state("Select a Puppet phase"))?;
    let phase = puppet::phase(&sym.timeline, frame).ok_or_else(|| state("Puppet phase missing"))?;
    let mut edits = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for control in puppet::phase_controls(phase) {
        let address = puppet::channel_address(&s.doc, sym, frame, control);
        let Some(raw) = values.get(&address) else { continue; };
        if !seen.insert(address.clone()) { return Err(state("Duplicate published channel address")); }
        let declared = puppet::declared_channel(phase, control);
        let value = match control.field {
            Field::Custom { kind: 3, .. } => declared.as_ref().and_then(|d| d.choices.iter().find(|(_, label)| raw.as_str() == Some(label.as_str()))).map(|(n, _)| *n as f32),
            Field::NativeClosed(_) | Field::NativeFillEnabled(_) | Field::NativeStrokeEnabled(_) | Field::Custom { kind: 4, .. } | Field::JointShowInClip => raw.as_bool().map(|v| if v { 1.0 } else { 0.0 }),
            _ => raw.as_f64().map(|v| v as f32),
        }.filter(|v| v.is_finite() && control.field.accepts(*v) && declared.as_ref().is_none_or(|d| d.accepts(*v)))
            .ok_or_else(|| EngineError::Param(format!("Invalid preset value: {address}")))?;
        edits.push(json!({"control":control,"value":value}));
    }
    Ok(json!({"values":edits,"ignored":values.len().saturating_sub(seen.len())}))
}

fn save_preset(s: &mut Session, p: &Value) -> Result<Value> {
    let selected = s.selected_elements();
    let [(_, el)] = selected.as_slice() else { return Err(state("Select one Puppet instance")); };
    let ElementKind::Symbol { symbol, playback, .. } = &el.kind else { return Err(state("Select a Puppet MovieClip")); };
    let sym = s.doc.symbol(*symbol).filter(|s| puppet::ready(s)).ok_or_else(|| state("Puppet definition is not ready"))?;
    let frame = playback.puppet_phase.ok_or_else(|| state("Select a Puppet phase"))?;
    let phase = puppet::phase(&sym.timeline, frame).ok_or_else(|| state("Puppet phase missing"))?;
    let directory = p["directory"].as_str().filter(|v| !v.is_empty()).ok_or_else(|| param("Expected preset directory"))?;
    let preset = preset_component(p["preset"].as_str().ok_or_else(|| param("Expected preset key"))?)?;
    let folder = std::path::Path::new(directory).join(preset_component(&sym.name)?).join(preset_component(&phase.label)?);
    let path = folder.join(format!("{preset}.json"));
    let values: std::collections::HashMap<_, _> = playback.puppet_values.iter().filter(|v| v.phase == phase.label).map(|v| (v.control, v.value)).collect();
    let mut channels = BTreeMap::new();
    for control in puppet::phase_controls(phase) {
        let (_, default) = puppet::source_value(&s.doc, sym, frame, control).ok_or_else(|| state("Published channel is unavailable"))?;
        let address = puppet::channel_address(&s.doc, sym, frame, control);
        let value = values.get(&control).copied().unwrap_or(default);
        if !value.is_finite() { return Err(state("Non-finite channel value")); }
        let choices = puppet::declared_channel(phase, control).map(|d| d.choices).unwrap_or_default();
        let row = anicraft_doc::puppet_address::Row { control, address: address.clone(), name: String::new(), default, value: Some(value), key: false, animated: false, choices };
        let typed = row.typed(value);
        if typed.is_null() || channels.insert(address, typed).is_some() { return Err(state("Invalid or duplicate published channel address")); }
    }
    let data = serde_json::to_vec_pretty(&channels).map_err(|e| EngineError::Format(e.to_string()))?;
    let overwrite = p["overwrite"].as_bool().unwrap_or(false);
    if !overwrite && crate::vfs::exists(&path) { return Ok(json!({"exists":true,"path":path})); }
    crate::vfs::create_dir_all(&folder)?;
    if overwrite { crate::vfs::write(&path, data)?; } else { crate::vfs::write_new(&path, data)?; }
    Ok(json!({"saved":true,"path":path,"channels":channels.len()}))
}

fn reset_channels(s: &mut Session, _: &Value) -> Result<Value> {
    let edits = s.puppet_reset_edits()?;
    if edits.is_empty() { return Ok(json!({"updated":0})); }
    let (lid, id) = s.selection.first().ok_or_else(|| state("Select one Puppet instance"))?;
    let layer = s.timeline().layer(lid).ok_or_else(|| state("Layer missing"))?;
    let index = layer.keyframe_index_at(s.frame).ok_or_else(|| state("Missing Puppet span"))?;
    let key = layer.keyframes.get(index).ok_or_else(|| state("Missing Puppet span"))?;
    let offset = s.frame - key.start;
    let motion = key.motion.as_ref().filter(|m| m.target_index(&key.elements)
        .and_then(|i| key.elements.get(i)).is_some_and(|el| el.id == id));
    if offset == 0 || motion.is_some_and(|m| m.key_frames().contains(&offset)) {
        let child = s.puppet_child.take();
        let result = write_values(s, &edits);
        s.puppet_child = child;
        return result;
    }
    // editable_keyframe would split a classic tween. Edit only the held base,
    // leaving all existing tracks and their easing untouched.
    if layer.locked || s.timeline().locked_by_folder(lid) { return Err(state("Layer locked")); }
    let base = key.elements.iter().find(|el| el.id == id).ok_or_else(|| state("Missing Puppet instance"))?;
    let ElementKind::Symbol { symbol, playback, .. } = &base.kind else { return Err(state("Select a Puppet MovieClip")); };
    let selected = s.doc.symbol(*symbol).and_then(|sym| puppet::phase(&sym.timeline, playback.puppet_phase?))
        .ok_or_else(|| state("Puppet phase missing"))?.label.clone();
    let tl = crate::editing::edited_mut(&mut s.doc, s.scene, &s.editing)?;
    let key = tl.layer_mut(lid).and_then(|l| l.keyframe_mut(index)).ok_or_else(|| state("Missing Puppet span"))?;
    let el = key.elements_mut_where(|candidate| candidate == id).into_iter().next().ok_or_else(|| state("Missing Puppet instance"))?;
    let ElementKind::Symbol { playback, .. } = &mut el.kind else { return Err(state("Select a Puppet MovieClip")); };
    playback.puppet_values.retain(|v| v.phase != selected || !edits.iter().any(|(c, _)| *c == v.control));
    Ok(json!({"updated":edits.len(),"keyed":false}))
}

fn set_value(s:&mut Session,p:&Value)->Result<Value>{set_values(s,&json!({"values":[p]}))}
fn set_values(s:&mut Session,p:&Value)->Result<Value>{
    let rows=p["values"].as_array().filter(|r|!r.is_empty()&&r.len()<=puppet::MAX_CONTROLS).ok_or_else(||param("Expected Puppet values"))?;
    let mut edits=Vec::new();
    for row in rows{
        let c=control(row)?;
        let value=match row.get("value"){
            Some(Value::Null)=>None,
            Some(v)=>{let raw=v.as_f64().ok_or_else(||param("Puppet value must be numeric"))?;
                let n=raw as f32;
                if matches!(c.field,Field::ClipFrame|Field::JointShowInClip|Field::JointConstraint|Field::JointEffector) && f64::from(n)!=raw{return Err(param("Invalid Puppet choice"));}
                if !c.field.accepts(n){return Err(param("Puppet value is outside its range"));}Some(n)},
            None=>return Err(param("Expected value or null")),
        };
        if edits.iter().any(|(old,_)|*old==c){return Err(param("Duplicate Puppet control"));}
        edits.push((c,value));
    }
    write_values(s,&edits)
}
pub(crate) fn write_values(s:&mut Session,edits:&[(Control,Option<f32>)])->Result<Value>{
    if edits.is_empty(){return Ok(json!({"updated":0}));}
    let selected=s.selected_elements();
    let [(layer,el)]=selected.as_slice() else{return Err(state("Select one Puppet instance"));};
    if *layer!=s.layer||!s.selectable(*layer){return Err(state("Select an editable Puppet instance"));}
    let ElementKind::Symbol{symbol,playback,..}=&el.kind else{return Err(state("Select a Puppet MovieClip"));};
    let symbol=*symbol;let id=el.id;
    let sym=s.doc.library.iter().find(|sym|sym.id==symbol&&puppet::ready(sym)).ok_or_else(||state("Puppet definition is not ready"))?;
    let phase=playback.puppet_phase.ok_or_else(||state("Select a Puppet phase"))?;
    let key=puppet::phase(&sym.timeline,phase).ok_or_else(||state("Puppet phase missing"))?;
    let name=key.label.clone();let mut validated=Vec::new();
    if let Some(child)=s.puppet_child_target(){if edits.iter().any(|(c,_)|c.target!=child && c.field!=Field::ClipFrame){return Err(state("Only the selected Puppet child is editable"));}}
    for (c,value) in edits{
        if !(puppet::exposed(key,*c)||c.field==Field::ClipFrame)||value.is_some_and(|v|!c.field.accepts(v)){return Err(state("Property is not exposed or value is invalid"));}
        let (_,default)=puppet::source_value(&s.doc,sym,phase,*c).ok_or_else(||state("Property unavailable"))?;
        if let Some(d)=puppet::declared_channel(key,*c) && value.is_some_and(|v|!d.accepts(v)){return Err(param("Declared channel outside limits"));}
        if c.field==Field::ClipFrame {
            let child=puppet::child_movieclip(&s.doc,sym,phase,c.target).ok_or_else(||state("Child MovieClip unavailable"))?;
            let ElementKind::Symbol{symbol,..}=&child.kind else{return Err(state("Child MovieClip unavailable"));};
            let length=s.doc.symbol(*symbol).ok_or_else(||state("Child symbol unavailable"))?.timeline.frame_count();
            if value.is_some_and(|v|v>=length as f32){return Err(param("Child frame out of range"));}
        }
        if c.field==Field::JointEffector && let Some(v)=*value && v>0.0
            && !puppet::effector_choices(&s.doc,s.timeline(),s.frame,id).iter().any(|(clip,_)|clip.0==v as u64){
            return Err(param("Choose a named MovieClip on the containing timeline"));
        }
        validated.push((*c,*value,default));
    }
    // Motion tween keys live in its ordinary span, not on the source clip or on an isolated
    // instance time axis. Use the original base to seed a first key, not the sampled override.
    let frame=s.frame;let lid=*layer;
    let motion_base=s.timeline().layer(lid).and_then(|l|l.keyframe_at(frame)).and_then(|k|{
        let m=k.motion.as_ref()?;let base=k.elements.get(m.target_index(&k.elements)?)?;
        if base.id!=id{return None;}let ElementKind::Symbol{symbol:base_symbol,playback,..}=&base.kind else{return None};
        (*base_symbol==symbol).then(||(k.start,playback.puppet_values.clone()))
    });
    if let Some((start,base))=motion_base{
        let offset=frame-start;
        let tl=crate::editing::edited_mut(&mut s.doc,s.scene,&s.editing)?;
        let l=tl.layer_mut(lid).ok_or_else(||state("Layer missing"))?;
        let k=l.keyframe_starting_at(start).and_then(|i|l.keyframe_mut(i)).ok_or_else(||state("Motion span missing"))?;
        let m=k.motion.as_mut().ok_or_else(||state("Motion span missing"))?;
        let mut addresses:std::collections::HashSet<_>=base.iter().map(|v|(v.phase.clone(),v.control)).collect();
        addresses.extend(m.puppet_tracks.iter().filter(|t|t.symbol==symbol).map(|t|(t.phase.clone(),t.control)));
        addresses.extend(validated.iter().map(|(c,_,_)|(name.clone(),*c)));
        if addresses.len()>puppet::MAX_VALUES{return Err(state("Too many Puppet values and tracks"));}
        for (c,value,default) in &validated{
            let own=base.iter().rev().find(|v|v.phase==name&&v.control==*c).map_or(*default,|v|v.value);
            let i=if let Some(i)=m.puppet_tracks.iter().position(|t|t.symbol==symbol&&t.phase==name&&t.control==*c){i}else{
                if m.puppet_tracks.len()>=puppet::MAX_VALUES{return Err(state("Too many Puppet tracks"));}
                let mut track=PuppetTrack{symbol,phase:name.clone(),control:*c,keys:Vec::new()};
                if offset>0{track.set(0,own);}m.puppet_tracks.push(track);m.puppet_tracks.len()-1
            };
            let t=&mut m.puppet_tracks[i];
            if t.keys.len()>=puppet::MAX_VALUES&&!t.keys.iter().any(|k|k.frame==offset){return Err(state("Too many Puppet keys"));}
            // Reset in a tween is a key with the source value, not deletion of the track.
            t.set(offset,value.unwrap_or(*default));
        }
        return Ok(json!({"updated":validated.len(),"keyed":true}));
    }
    let mut count=0;
    for el in s.selected_props_mut()?{
        if el.id!=id{continue;}
        if let ElementKind::Symbol{playback,..}=&mut el.kind{
            for (c,value,_) in &validated{puppet::set_override(playback,&name,*c,*value);}
            if playback.puppet_values.len()>puppet::MAX_VALUES{return Err(state("Too many Puppet override values"));}
            count+=1;
        }
    }
    if count==0{return Err(state("Puppet instance is not editable"));}
    Ok(json!({"updated":count}))
}
/// Capture all exposed parameters for F6, including those without an existing track.
/// The source definition is read before obtaining a mutable host layer.
pub(crate) fn motion_keys_at(doc:&anicraft_doc::Document,layer:&anicraft_doc::Layer,frame:u32)->Vec<(SymbolId,String,Control,f32,f32)>{
    let Some(k)=layer.keyframe_at(frame)else{return Vec::new()};
    let Some(m)=&k.motion else{return Vec::new()};
    let Some(base)=m.target_index(&k.elements).and_then(|i|k.elements.get(i))else{return Vec::new()};
    let ElementKind::Symbol{symbol,playback,..}=&base.kind else{return Vec::new()};
    let Some(sym)=doc.symbol(*symbol).filter(|s|puppet::ready(s))else{return Vec::new()};
    let Some(phase_frame)=playback.puppet_phase else{return Vec::new()};
    let Some(phase)=puppet::phase(&sym.timeline,phase_frame)else{return Vec::new()};
    let offset=frame.saturating_sub(k.start);
    let mut controls=puppet::phase_controls(phase);
    for c in playback.puppet_values.iter().filter(|v|v.phase==phase.label).map(|v|v.control).chain(m.puppet_tracks.iter().filter(|t|t.symbol==*symbol&&t.phase==phase.label).map(|t|t.control)) {
        if c.field==Field::ClipFrame && !controls.contains(&c){controls.push(c);}
    }
    controls.iter().filter_map(|c|{
        let (_,default)=puppet::source_value(doc,sym,phase_frame,*c)?;
        let own=playback.puppet_values.iter().rev().find(|v|v.phase==phase.label&&v.control==*c).map_or(default,|v|v.value);
        let value=m.puppet_tracks.iter().find(|t|t.symbol==*symbol&&t.phase==phase.label&&t.control==*c).and_then(|t|t.value_at(offset as f32)).unwrap_or(own);
        (c.field.accepts(own)&&c.field.accepts(value)).then_some((*symbol,phase.label.clone(),*c,own,value))
    }).collect()
}
pub(crate) fn apply_motion_keys(layer:&mut anicraft_doc::Layer,frame:u32,keys:Vec<(SymbolId,String,Control,f32,f32)>)->Result<()> {
    if keys.is_empty(){return Ok(());}
    let k=layer.keyframe_index_at(frame).and_then(|i|layer.keyframe_mut(i)).ok_or_else(||state("Motion span missing"))?;
    let offset=frame-k.start;
    let m=k.motion.as_mut().ok_or_else(||state("Motion span missing"))?;
    for (symbol,phase,control,own,value) in keys{
        let i=if let Some(i)=m.puppet_tracks.iter().position(|t|t.symbol==symbol&&t.phase==phase&&t.control==control){i}else{
            if m.puppet_tracks.len()>=puppet::MAX_VALUES{return Err(state("Too many Puppet tracks"));}
            let mut t=PuppetTrack{symbol,phase,control,keys:Vec::new()};
            if offset>0{t.set(0,own);}m.puppet_tracks.push(t);m.puppet_tracks.len()-1
        };
        let t=&mut m.puppet_tracks[i];
        if t.keys.len()>=puppet::MAX_VALUES&&!t.keys.iter().any(|k|k.frame==offset){return Err(state("Too many Puppet keys"));}
        t.set(offset,value);
    }
    Ok(())
}
pub(crate) fn motion_phase(s: &Session, layer: LayerId, frame: u32) -> Option<(SymbolId,String)> {
    let k = s.timeline().layer(layer)?.keyframe_at(frame)?;
    let target = k.elements.get(k.motion.as_ref()?.target_index(&k.elements)?)?;
    let ElementKind::Symbol {symbol,playback,..} = &target.kind else {return None};
    let phase = puppet::phase(&s.doc.symbol(*symbol)?.timeline,playback.puppet_phase?)?;
    Some((*symbol,phase.label.clone()))
}

fn motion_channel(s: &mut Session, p: &Value) -> Result<Value> {
    let control: Control = serde_json::from_value(p["control"].clone()).map_err(|_| param("Invalid Puppet control"))?;
    let layer = s.layer;
    if !s.selectable(layer) || s.puppet_child_target().is_some_and(|child| child != control.target) {
        return Err(state("Puppet channel is not editable"));
    }
    let key = s.active_layer().and_then(|l| l.keyframe_at(s.frame)).ok_or_else(|| state("Missing span"))?;
    let motion = key.motion.as_ref().ok_or_else(|| state("Expected motion tween"))?;
    let el = motion.target_index(&key.elements).and_then(|i| key.elements.get(i)).ok_or_else(|| state("Missing target"))?;
    let ElementKind::Symbol { symbol, playback, .. } = &el.kind else { return Err(state("Expected Puppet")); };
    let symbol = *symbol;
    let sym = s.doc.symbol(symbol).ok_or_else(|| state("Missing symbol"))?;
    let phase = playback.puppet_phase.and_then(|f| puppet::phase(&sym.timeline, f)).ok_or_else(|| state("Missing phase"))?;
    let name = phase.label.clone();
    let start = key.start;
    let offset = |field: &str| -> Result<u32> {
        p[field].as_u64().and_then(|n| u32::try_from(n).ok()).and_then(|f| f.checked_sub(start))
            .filter(|f| *f < key.duration).ok_or_else(|| param("Frame outside motion span"))
    };
    let frame = offset("frame")?;
    let index = motion.puppet_tracks.iter().position(|t| t.symbol == symbol && t.phase == name && t.control == control);
    let mut track = index.map(|i| motion.puppet_tracks[i].clone()).unwrap_or_else(|| PuppetTrack {
        symbol, phase: name.clone(), control, keys: Vec::new(),
    });
    let at = track.keys.binary_search_by_key(&frame, |k| k.frame);
    match p["action"].as_str() {
        Some("remove") => { track.keys.remove(at.map_err(|_| state("Missing key"))?); }
        Some("ease") => {
            let i = at.map_err(|_| state("Missing key"))?;
            if control.field.holds_value() || i + 1 >= track.keys.len() { return Err(state("No interpolated segment")); }
            track.keys[i].ease = crate::params::opt_easing_in(s, p, "easing")?.ok_or_else(|| param("Missing ease"))?;
        }
        Some("set" | "move") => {
            let value = p["value"].as_f64().ok_or_else(|| param("Missing value"))? as f32;
            if !control.field.accepts(value) || puppet::declared_channel(phase, control).is_some_and(|d| !d.accepts(value)) {
                return Err(param("Value outside Puppet channel limits"));
            }
            if control.field == Field::JointEffector && value > 0.0 &&
                !puppet::effector_choices(&s.doc, s.timeline(), s.frame, el.id).iter().any(|(id,_)| id.0 == value as u64) {
                return Err(param("Invalid effector"));
            }
            if control.field == Field::ClipFrame {
                let child = puppet::child_movieclip(&s.doc, sym, phase.start, control.target).ok_or_else(|| state("Missing child"))?;
                let ElementKind::Symbol {symbol: child_id, ..} = &child.kind else { return Err(state("Missing clip")); };
                if s.doc.symbol(*child_id).is_none_or(|c| value >= c.timeline.frame_count() as f32) { return Err(param("Invalid clip frame")); }
            }
            if p["action"] == "move" {
                let to = offset("to")?;
                let i = at.map_err(|_| state("Missing key"))?;
                if to != frame && track.keys.iter().any(|k| k.frame == to) { return Err(state("Frame already keyed")); }
                track.keys[i].frame = to;
                track.keys[i].value = value;
                track.keys.sort_by_key(|k| k.frame);
            } else {
                if index.is_none() {
                    if !puppet::exposed(phase, control) && control.field != Field::ClipFrame { return Err(state("Channel not exposed")); }
                    let mut addresses: std::collections::HashSet<_> = playback.puppet_values.iter().map(|v| (&v.phase,v.control)).collect();
                    addresses.extend(motion.puppet_tracks.iter().map(|t| (&t.phase,t.control)));
                    addresses.insert((&name,control));
                    if addresses.len() > puppet::MAX_VALUES || motion.puppet_tracks.len() >= puppet::MAX_VALUES { return Err(state("Too many channels")); }
                    if frame > 0 {
                        let base = playback.puppet_values.iter().rev().find(|v| v.phase == name && v.control == control).map(|v| v.value)
                            .or_else(|| puppet::source_value(&s.doc,sym,phase.start,control).map(|v|v.1)).ok_or_else(|| state("Missing source"))?;
                        track.set(0,base);
                    }
                }
                if at.is_err() && track.keys.len() >= puppet::MAX_VALUES { return Err(state("Too many keys")); }
                track.set(frame,value);
            }
        }
        _ => return Err(param("Invalid channel action")),
    }
    let tl = crate::editing::edited_mut(&mut s.doc,s.scene,&s.editing)?;
    let l = tl.layer_mut(layer).ok_or_else(|| state("Missing layer"))?;
    let m = l.keyframe_starting_at(start).and_then(|i| l.keyframe_mut(i)).and_then(|k| k.motion.as_mut()).ok_or_else(|| state("Missing tween"))?;
    match index {
        Some(i) if track.keys.is_empty() => { m.puppet_tracks.remove(i); }
        Some(i) => m.puppet_tracks[i] = track,
        None => m.puppet_tracks.push(track),
    }
    Ok(json!({"frame":start+frame}))
}

fn edit_tracks(s:&mut Session,p:&Value,remove:bool)->Result<Value>{
    let controls:Vec<Control>=serde_json::from_value(p["controls"].clone()).map_err(|_|param("Invalid controls"))?;
    if let Some(child)=s.puppet_child_target(){if controls.iter().any(|c|c.target!=child){return Err(state("Only the selected Puppet child is editable"));}}
    let ease=if remove{None}else{Some(crate::params::opt_easing_in(s,p,"easing")?.ok_or_else(||param("Expected easing"))?)};
    let selected=s.selected_elements();let [(lid,el)]=selected.as_slice() else{return Err(state("Select one Puppet instance"));};
    if *lid!=s.layer||!s.selectable(*lid){return Err(state("Layer is not editable"));}
    let ElementKind::Symbol{symbol,playback,..}=&el.kind else{return Err(state("Select a Puppet instance"));};
    let sym=s.doc.symbol(*symbol).ok_or_else(||state("Symbol missing"))?;
    let phase=playback.puppet_phase.and_then(|f|puppet::phase(&sym.timeline,f)).ok_or_else(||state("Puppet phase missing"))?.label.clone();
    let symbol=*symbol;let id=el.id;let frame=s.frame;let lid=*lid;
    let tl=crate::editing::edited_mut(&mut s.doc,s.scene,&s.editing)?;
    let layer=tl.layer_mut(lid).ok_or_else(||state("Layer missing"))?;
    let k=layer.keyframe_index_at(frame).and_then(|i|layer.keyframe_mut(i)).ok_or_else(||state("Motion span missing"))?;
    let offset=frame-k.start;let m=k.motion.as_mut().ok_or_else(||state("No motion tween"))?;
    if m.target_index(&k.elements).and_then(|i|k.elements.get(i)).is_none_or(|e|e.id!=id){return Err(state("Wrong motion target"));}
    let mut changed=0;
    for t in m.puppet_tracks.iter_mut().filter(|t|t.symbol==symbol&&t.phase==phase&&controls.contains(&t.control)){
        if remove{let n=t.keys.len();t.keys.retain(|k|k.frame!=offset);changed+=n-t.keys.len();}
        else if !matches!(t.control.field,Field::Motion(p) if p.is_stepped()){
            let i=t.keys.partition_point(|k|k.frame<=offset);if i>0&&i<t.keys.len(){t.keys[i-1].ease=ease.clone().unwrap();changed+=1;}
        }
    }
    m.puppet_tracks.retain(|t|!t.keys.is_empty());
    Ok(json!({"updated":changed}))
}
fn remove_keys(s:&mut Session,p:&Value)->Result<Value>{edit_tracks(s,p,true)}
fn set_ease(s:&mut Session,p:&Value)->Result<Value>{edit_tracks(s,p,false)}

/// A transient selection of a direct child of one placed Puppet. The ordinary selection
/// remains the parent so all changes are recorded against its host timeline and undo stack.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct ChildSelection {pub parent_layer:LayerId,pub parent:anicraft_doc::ElementId,pub symbol:SymbolId,pub phase:u32,pub target:Target}
fn controller_target(sym: &anicraft_doc::Symbol, layer: LayerId, id: anicraft_doc::ElementId) -> bool {
    sym.timeline.is_editor_effector(id) || sym.timeline.layer(layer).is_some_and(|l| l.editor_only || l.kind == anicraft_doc::LayerKind::Guide)
}

fn selectable_target(doc: &anicraft_doc::Document, sym: &anicraft_doc::Symbol, frame: u32, key: &anicraft_doc::Keyframe, target: Target) -> bool {
    let Target::Element { layer, .. } = target else { return false };
    sym.scale_grid.is_none() && sym.timeline.layer(layer).is_some_and(|l| l.kind != anicraft_doc::LayerKind::Armature)
        && sym.timeline.bone_sublayer(layer).is_none() && key.puppet_selectable.contains(&target)
        && key.puppet_controls.iter().any(|c| c.target == target && puppet::source_value(doc,sym,frame,*c).is_some())
        && puppet::child_movieclip(doc,sym,frame,target).is_some()
}

impl Session {
    /// Read the actual drawn placement, not the un-guided or unbound properties
    /// from the inspector. The same timeline-local sample is used for picking
    /// and the overlay (layer parenting applied once).
    fn puppet_parent_on(&self, layer: LayerId, id: anicraft_doc::ElementId) -> Option<Arc<anicraft_doc::Element>> {
        let (_, elements) = anicraft_doc::evaluate_timeline_layer(&self.doc, self.timeline(), layer, self.frame)?;
        self.shown_on(layer, elements.into_owned()).into_iter().find(|el| el.id == id)
    }
    fn child_context(&self,sel:ChildSelection)->Option<(Arc<anicraft_doc::Element>,Arc<anicraft_doc::Element>)>{
        let selected=self.selected_elements();let [(lid,parent)]=selected.as_slice() else{return None};
        if *lid!=sel.parent_layer||parent.id!=sel.parent||!self.selectable(*lid){return None;}
        let parent=self.puppet_parent_on(*lid,parent.id)?;
        let ElementKind::Symbol{symbol,playback,..}=&parent.kind else{return None};
        if *symbol!=sel.symbol||playback.puppet_phase!=Some(sel.phase){return None;}
        let sym=self.doc.library.iter().find(|s|s.id==*symbol&&puppet::ready(s))?;
        let key=puppet::phase(&sym.timeline,sel.phase)?;
        if !selectable_target(&self.doc,sym,sel.phase,key,sel.target){return None;}
        let child=puppet::evaluated_child(&self.doc,sym,playback,sel.phase,sel.target)?;
        Some((parent.clone(),child))
    }
    pub fn puppet_child_target(&self)->Option<Target>{let sel=self.puppet_child?;self.child_context(sel)?;Some(sel.target)}
    pub fn clear_puppet_child(&mut self){self.puppet_child=None;}
    /// Guide artwork belonging to explicitly selectable direct controllers of the selected Puppet.
    /// Separate from the movie DisplayList, so locators cannot affect render bounds or exports.
    pub fn puppet_controller_guides(&self) -> Vec<anicraft_doc::DisplayItem> {
        self.puppet_controller_display().items
    }

    /// Preserve group opacity, filters and the actual instance artwork for editor rendering.
    pub fn puppet_controller_display(&self) -> anicraft_doc::DisplayList {
        let selected = self.selected_elements();
        let [(layer, parent)] = selected.as_slice() else { return Default::default() };
        if !self.selectable(*layer) { return Default::default() }
        let Some(parent) = self.puppet_parent_on(*layer,parent.id) else { return Default::default() };
        let ElementKind::Symbol { symbol, playback, .. } = &parent.kind else { return Default::default() };
        let Some(frame) = playback.puppet_phase else { return Default::default() };
        let Some(sym) = self.doc.library.iter().find(|s| s.id == *symbol && puppet::ready(s)) else { return Default::default() };
        let Some(key) = puppet::phase(&sym.timeline, frame) else { return Default::default() };
        if sym.scale_grid.is_some() || !key.puppet_selectable.iter().any(|target| matches!(target, Target::Element {layer,id} if controller_target(sym,*layer,*id))) { return Default::default() }
        let mut dl = anicraft_doc::evaluate_placed_puppet(&self.doc,self.timeline(),self.frame,&parent,true);
        dl.items.retain(|it| it.guide && controller_target(sym, it.layer, it.element) && selectable_target(&self.doc, sym, frame, key, Target::Element {layer:it.layer,id:it.element}));
        // The selected parent's colour effect is part of the same instance chain.
        let parent_color = parent.color.transform();
        for item in &mut dl.items { item.color = parent_color.concat(&item.color); }
        dl
    }

    /// A selected Puppet's controller may lie outside its rendered artwork. Try it before ordinary picking.
    pub fn pick_selected_puppet_controller(&mut self, point: anicraft_geom::Vec2, slop: f32) -> bool {
        let selected = self.selected_elements();
        let [(layer, parent)] = selected.as_slice() else { return false };
        let dl = self.puppet_controller_display();
        let Some(i) = crate::pick_index(&dl, point, slop, |_,it| it.masks.is_none()) else { return false };
        let item = &dl.items[i];
        let ElementKind::Symbol { symbol, playback, .. } = &parent.kind else { return false };
        let Some(phase) = playback.puppet_phase else { return false };
        let target = Target::Element { layer: item.layer, id: item.element };
        self.puppet_child = Some(ChildSelection { parent_layer: *layer, parent: parent.id, symbol: *symbol, phase, target });
        self.layer = *layer;
        true
    }

    pub fn pick_puppet_child(&mut self,layer:LayerId,id:anicraft_doc::ElementId,point:anicraft_geom::Vec2,slop:f32)->bool{
        self.puppet_child=None;
        if !self.selectable(layer){return false;}
        let Some(parent)=self.puppet_parent_on(layer,id)else{return false};
        let ElementKind::Symbol{symbol,playback,..}=&parent.kind else{return false};
        let Some(frame)=playback.puppet_phase else{return false};
        let Some(sym)=self.doc.library.iter().find(|s|s.id==*symbol&&puppet::ready(s))else{return false};
        let Some(key)=puppet::phase(&sym.timeline,frame)else{return false};
        if key.puppet_selectable.is_empty(){return false;}
        // Service locators have priority over overlapping artwork, but only if this phase opted in.
        let guides = anicraft_doc::evaluate_placed_puppet(&self.doc,self.timeline(),self.frame,&parent,true);
        let controller = crate::pick_index(&guides,point,slop,|_,it|it.guide&&it.masks.is_none()&&controller_target(sym,it.layer,it.element)&&selectable_target(&self.doc,sym,frame,key,Target::Element{layer:it.layer,id:it.element}));
        let target = if let Some(i) = controller {
            let it=&guides.items[i]; Target::Element{layer:it.layer,id:it.element}
        } else {
            let dl=anicraft_doc::evaluate_placed_puppet(&self.doc,self.timeline(),self.frame,&parent,false);
            let Some(i)=crate::pick_index(&dl,point,slop,|_,it|!it.guide&&it.masks.is_none())else{return false};
            let it=&dl.items[i]; Target::Element{layer:it.layer,id:it.element}
        };
        if !selectable_target(&self.doc,sym,frame,key,target){return false;}
        let sel=ChildSelection{parent_layer:layer,parent:id,symbol:*symbol,phase:frame,target};
        self.selection=crate::Selection::only(layer,[id]);self.layer=layer;self.puppet_child=Some(sel);true
    }
    pub fn puppet_child_frame(&self)->Option<(anicraft_geom::Affine,anicraft_geom::Rect)>{
        let sel=self.puppet_child?;let (parent,child)=self.child_context(sel)?;
        let ElementKind::Symbol{symbol,playback,..}=&parent.kind else{return None};let sym=self.doc.symbol(*symbol)?;
        let Target::Element{layer,id}=sel.target else{return None};
        let xf=parent.transform.mul(&puppet::child_layer_space(&self.doc,sym,playback,sel.phase,layer)).mul(&child.transform);let inv=xf.inverse()?;
        let dl=if controller_target(sym,layer,id) {
            anicraft_doc::evaluate_placed_puppet(&self.doc,self.timeline(),self.frame,&parent,true)
        } else {
            anicraft_doc::evaluate_placed_puppet(&self.doc,self.timeline(),self.frame,&parent,false)
        };
        let mut bounds=anicraft_geom::Rect::EMPTY;
        for it in dl.items.iter().filter(|it|it.layer==layer&&it.element==id&&(!it.guide||controller_target(sym,layer,id))&&it.masks.is_none()){
            let pad=it.stroke.as_ref().map_or(0.0,anicraft_doc::Stroke::reach);
            bounds=bounds.union(&it.path.bounds().inflate(pad).transformed(&inv.mul(&it.transform)));
        }
        (!bounds.is_empty()).then_some((xf,bounds))
    }
    /// Propose the exact exposed values for an interactive move/transform without mutating
    /// the document or creating keys. The desktop UI can validate before committing.
    pub fn puppet_child_edit_values(&self, command: &str, params: &Value) -> Result<Vec<(Control, Option<f32>)>> {
        use crate::params::f32_req;
        let (delta, origin) = match command {
            "element.translate" => (anicraft_geom::Affine::translate(f32_req(params,"dx")?, f32_req(params,"dy")?), crate::TransformOrigin::Selection),
            "modify.transform" => {
                let matrix = anicraft_geom::Affine { m: [f32_req(params,"a")?, f32_req(params,"b")?, f32_req(params,"c")?, f32_req(params,"d")?, f32_req(params,"e")?, f32_req(params,"f")?] };
                let origin = match params.get("origin").filter(|v| !v.is_null()) {
                    Some(v) => v.as_str().and_then(crate::TransformOrigin::from_key).ok_or_else(|| param("Invalid transform origin"))?,
                    None => crate::TransformOrigin::Selection,
                };
                (matrix, origin)
            }
            _ => return Err(param("Not a Puppet child transform command")),
        };
        self.puppet_child_transform_values(delta,origin)
    }
    pub(crate) fn transform_puppet_child(&mut self,delta:anicraft_geom::Affine,origin:crate::TransformOrigin)->Result<Value>{
        let edits = self.puppet_child_transform_values(delta, origin)?;
        write_values(self, &edits)
    }
    fn puppet_child_transform_values(&self,delta:anicraft_geom::Affine,origin:crate::TransformOrigin)->Result<Vec<(Control,Option<f32>)>>{
        let sel=self.puppet_child.ok_or_else(||state("No Puppet child selected"))?;
        let (parent,child)=self.child_context(sel).ok_or_else(||state("Puppet child is no longer selectable"))?;
        let sym=self.doc.symbol(sel.symbol).ok_or_else(||state("Puppet definition missing"))?;
        let key=puppet::phase(&sym.timeline,sel.phase).ok_or_else(||state("Puppet phase missing"))?;
        let Target::Element{layer,..}=sel.target else{return Err(state("Not a MovieClip child"));};
        let ElementKind::Symbol { playback, .. } = &parent.kind else { return Err(state("Not a Puppet instance")) };
        let space=parent.transform.mul(&puppet::child_layer_space(&self.doc,sym,playback,sel.phase,layer));
        let inv=space.inverse().ok_or_else(||state("Puppet instance transform is singular"))?;
        let mut delta=delta;
        if origin!=crate::TransformOrigin::Selection {
            let at=if origin==crate::TransformOrigin::Registration{space.apply(child.transform.translation())}else{self.puppet_child_frame().map(|(m,b)|m.apply(b.center())).ok_or_else(||state("Child has no bounds"))?};
            delta.m[4]=0.0;delta.m[5]=0.0;
            delta=anicraft_geom::Affine::translate(at.x,at.y).mul(&delta).mul(&anicraft_geom::Affine::translate(-at.x,-at.y));
        }
        let target_xf=inv.mul(&delta).mul(&space).mul(&child.transform);
        if !target_xf.is_finite(){return Err(state("Invalid Puppet transformation"));}
        let edited=anicraft_doc::Element{transform:target_xf,..(*child).clone()};
        let mut edits=Vec::new();
        for c in key.puppet_controls.iter().filter(|c|c.target==sel.target){
            if !matches!(c.field,Field::Motion(p) if p.is_transform()){continue;}
            if let (Some(a),Some(b))=(puppet::element_value(&child,c.field),puppet::element_value(&edited,c.field)){
                if (a-b).abs()>1e-4&&c.field.accepts(b){edits.push((*c,Some(b)));}
            }
        }
        Ok(edits)
    }
}

fn definition<'a>(s: &'a Session, p: &Value) -> Result<&'a anicraft_doc::Symbol> {
    let id = opt_u64(p, "symbol")?.filter(|id| *id != 0).ok_or_else(|| EngineError::Param("symbol ID required".into()))?;
    let symbol = s.doc.symbol(SymbolId(id)).ok_or_else(|| EngineError::State("Puppet symbol not found".into()))?;
    if symbol.kind != SymbolKind::MovieClip { return Err(EngineError::State("Puppet phases require a MovieClip symbol".into())); }
    Ok(symbol)
}

fn named_phases(symbol: &anicraft_doc::Symbol) -> BTreeMap<u32, String> {
    if let Some(layer) = puppet::label_layer(&symbol.timeline) {
        return layer.keyframes.iter().map(|key|(key.start,key.label.clone())).collect();
    }
    // Retain old discovery for unprepared symbols, but flag that they are not ready.
    let mut result = BTreeMap::from([(0, String::from("Start"))]);
    for layer in &symbol.timeline.layers {
        for key in &layer.keyframes {
            if !key.label.trim().is_empty() && key.start < symbol.timeline.frame_count() {
                result.entry(key.start).or_insert_with(|| key.label.clone());
                if key.start == 0 { result.insert(0, key.label.clone()); }
            }
        }
    }
    result
}

fn phases(s: &mut Session, p: &Value) -> Result<Value> {
    let symbol = definition(s, p)?;
    let list: Vec<_> = named_phases(symbol).into_iter().map(|(frame,name)| json!({"frame":frame,"name":name})).collect();
    Ok(json!({"symbol":symbol.id.0,"ready":puppet::ready(symbol) && s.doc.library.iter().any(|s|s.id==symbol.id),"phases":list}))
}

fn inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let symbol = definition(s, p)?;
    let frame = opt_u32(p, "phase")?.unwrap_or(0);
    let max = symbol.timeline.frame_count().max(1);
    if frame >= max { return Err(EngineError::Param(format!("Puppet phase {frame} is outside symbol timeline [0, {})", max))); }
    let mut labels = named_phases(symbol);
    let label = labels.remove(&frame);
    let mut targets = Vec::new();
    for layer in &symbol.timeline.layers {
        let Some(key) = layer.keyframe_at(frame) else { continue };
        for element in &key.elements {
            let kind = match &element.kind {
                ElementKind::Symbol { .. } => "symbol",
                ElementKind::Shape(_) => "shape",
                ElementKind::Text(_) => "text",
                ElementKind::Group { .. } => "group",
                ElementKind::Camera => "camera",
            };
            targets.push(json!({"id":element.id.0,"name":element.name,"layer":layer.id.0,"kind":kind,
                "properties":["position.x","position.y","rotation","scale.x","scale.y","alpha"], "available":true}));
        }
        for object in s.doc.native_objects.iter().filter(|obj| obj.owner == NativeOwner::Layer(layer.id) && (!obj.keyed || key.native_ids.contains(&obj.id))) {
            native_targets(&mut targets, object);
        }
    }
    for object in s.doc.native_objects.iter().filter(|obj| obj.owner == NativeOwner::Symbol(symbol.id)) {
        native_targets(&mut targets, object);
    }
    let selectable=puppet::phase(&symbol.timeline,frame).map(|k|k.puppet_selectable.clone()).unwrap_or_default();
    let controls:Vec<_>=puppet::phase(&symbol.timeline,frame).into_iter().flat_map(puppet::phase_controls).filter_map(|c| {
        let (name,value)=puppet::source_value(&s.doc,symbol,frame,c)?;
        Some(json!({"control":c,"name":name,"property":c.field.label(),"value":value,"unit":c.field.unit()}))
    }).collect();
    Ok(json!({"symbol":symbol.id.0,"phase":frame,"name":label.unwrap_or_else(|| format!("{frame}")),"targets":targets,"controls":controls,"selectable":selectable,"symbol_description":symbol.description,"phase_description":puppet::phase(&symbol.timeline,frame).map(|k|k.description.as_str()).unwrap_or(""),"phase_python":puppet::phase(&symbol.timeline,frame).map(|k|k.python_source.as_str()).unwrap_or(""),"ready":puppet::ready(symbol) && s.doc.library.iter().any(|s|s.id==symbol.id)}))
}

fn native_targets(targets: &mut Vec<Value>, object: &anicraft_doc::NativeNurbsObject) {
    if let Some(curves) = object.curve_file.get("curves").and_then(Value::as_array) {
        for curve in curves {
            let Some(id) = curve.get("id").and_then(Value::as_u64) else { continue };
            let name = curve.get("name").and_then(Value::as_str).unwrap_or("");
            targets.push(json!({"id":object.id,"curve":id,"name":name,"kind":"nurbs_curve","available":true,
                "properties":["position.x","position.y","opacity","control[*].x","control[*].y","control[*].weight","control[*].rgba"]}));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anicraft_doc::{ColorEffect, Document, Element, ElementId, Keyframe, Layer, LayerId, Property, Symbol, SymbolId, Timeline};
    use anicraft_geom::Affine;
    use std::sync::Arc;

    #[test]
    fn puppet_child_motion_values_are_keyed_on_host_and_do_not_edit_library(){
        let mut doc=Document::default();
        let child_sym=SymbolId(doc.alloc_id());let outer=SymbolId(doc.alloc_id());
        let child_lid=LayerId(doc.alloc_id());let art_lid=LayerId(doc.alloc_id());let label_lid=LayerId(doc.alloc_id());
        let shape_id=ElementId(doc.alloc_id());let child_id=ElementId(doc.alloc_id());let parent_id=ElementId(doc.alloc_id());
        let instance=|id,symbol,playback|Arc::new(Element{id,name:"instance".into(),transform:Affine::IDENTITY,color:ColorEffect::default(),kind:ElementKind::Symbol{symbol,loop_mode:Default::default(),first_frame:0,playback,blend:Default::default(),filters:Vec::new(),events:Vec::new(),pivot:None}});
        let symbol=|id,name:&str,layers|Arc::new(Symbol{ description: String::new(),id,name:name.into(),kind:SymbolKind::MovieClip,linkage:None,scale_grid:None,scale_grid_kept:None,timeline:Timeline{layers},usd:None});
        let mut child_layer=Layer::new(child_lid,"Paint");let mut ck=Keyframe::new(0,1);
        ck.elements.push(Arc::new(Element{id:shape_id,name:"square".into(),transform:Affine::IDENTITY,color:ColorEffect::default(),kind:ElementKind::Shape(anicraft_doc::Shape::filled(anicraft_geom::Path::rect(0.0,0.0,10.0,10.0),anicraft_doc::Paint::Solid(anicraft_doc::Rgba::BLACK)))}));
        child_layer.keyframes=vec![Arc::new(ck)];doc.library.push(symbol(child_sym,"Child",vec![Arc::new(child_layer)]));
        let target=Target::Element{layer:art_lid,id:child_id};let control=Control{target,field:Field::Motion(Property::X)};
        let mut labels=Layer::new(label_lid,"Phases");labels.puppet_labels=true;let mut lk=Keyframe::new(0,1);lk.label="Rest".into();lk.puppet_controls.push(control);lk.puppet_selectable.push(target);labels.keyframes=vec![Arc::new(lk)];
        let mut art=Layer::new(art_lid,"Art");let mut ak=Keyframe::new(0,1);ak.elements.push(instance(child_id,child_sym,Default::default()));art.keyframes=vec![Arc::new(ak)];
        doc.library.push(symbol(outer,"Outer",vec![Arc::new(labels),Arc::new(art)]));
        let mut host=Keyframe::new(0,12);host.elements.push(instance(parent_id,outer,anicraft_doc::MovieClipTiming{puppet_phase:Some(0),..Default::default()}));host.motion=Some(anicraft_doc::MotionTween::new(parent_id));
        Arc::make_mut(&mut doc.timeline_mut(0).layers[0]).keyframes=vec![Arc::new(host)];
        let mut s=Session::new(doc);let layer=s.layer;s.selection=crate::Selection::only(layer,[parent_id]);
        s.set_frame(10);s.execute("element.set_puppet_value",&json!({"control":control,"value":100.0})).unwrap();
        s.set_frame(5);let selected=s.selected_elements();let ElementKind::Symbol{playback,..}=&selected[0].1.kind else{panic!("not Puppet")};
        assert_eq!(playback.puppet_values[0].value,50.0);
        assert_eq!(puppet::source_value(&s.doc,s.doc.symbol(outer).unwrap(),0,control).unwrap().1,0.0);
        assert!(s.pick_puppet_child(layer,parent_id,anicraft_geom::Vec2::new(55.0,5.0),0.1));
        let before = s.doc.clone();
        let proposal = s.puppet_child_edit_values("element.translate", &json!({"dx":10.0,"dy":20.0})).unwrap();
        assert_eq!(proposal, vec![(control,Some(60.0))]);
        assert!(s.doc == before);
        s.execute("element.translate",&json!({"dx":10.0,"dy":20.0})).unwrap();
        let selected=s.selected_elements();let ElementKind::Symbol{playback,..}=&selected[0].1.kind else{panic!("not Puppet")};
        assert_eq!(playback.puppet_values[0].value,60.0);assert_eq!(playback.puppet_values.len(),1);
        assert_eq!(selected[0].1.transform,Affine::IDENTITY);
        assert_eq!(crate::format::version_for(&s.doc),12);
        // F6 keys Puppet along with the normal properties. A later edit must not
        // change the newly keyed intermediate value, even after reopening.
        s.clear_puppet_child();s.set_frame(3);
        s.execute("timeline.insert_keyframe",&json!({"frame":3})).unwrap();
        let read=|s:&Session|{
            let selected=s.selected_elements();let ElementKind::Symbol{playback,..}=&selected[0].1.kind else{panic!("not Puppet")};
            playback.puppet_values.iter().find(|v|v.control==control).unwrap().value
        };
        let at3=read(&s);assert!((at3-36.0).abs()<0.001);
        s.set_frame(5);s.execute("element.set_puppet_value",&json!({"control":control,"value":80.0})).unwrap();
        s.set_frame(3);assert_eq!(read(&s),at3);
        // A Classic Tween made from previously edited ordinary keys must not
        // require the source/default value to be manually entered at both ends.
        let mut doc=s.doc.clone();let mut start=Keyframe::new(0,10);let mut end=Keyframe::new(10,1);
        start.elements.push(instance(parent_id,outer,anicraft_doc::MovieClipTiming{puppet_phase:Some(0),..Default::default()}));
        let mut timing=anicraft_doc::MovieClipTiming{puppet_phase:Some(0),..Default::default()};
        puppet::set_override(&mut timing,"Rest",control,Some(100.0));
        end.elements.push(instance(parent_id,outer,timing));start.tween=Some(anicraft_doc::Tween::default());
        Arc::make_mut(&mut doc.timeline_mut(0).layers[0]).keyframes=vec![Arc::new(start),Arc::new(end)];
        let mut classic=Session::new(doc);classic.selection=crate::Selection::only(classic.layer,[parent_id]);
        classic.set_frame(5);assert!((read(&classic)-50.0).abs()<0.001);
        let display=anicraft_doc::evaluate_scene(&classic.doc,0,5);assert!(display.items.iter().any(|item|(item.transform.translation().x-50.0).abs()<0.001));
        classic.execute("timeline.insert_keyframe",&json!({"frame":5})).unwrap();
        assert!((read(&classic)-50.0).abs()<0.001);

    }
    #[test]
    fn puppet_service_movieclips_can_be_exposed_picked_and_moved_without_rendering() {
        for (kind, editor_only) in [(anicraft_doc::LayerKind::Normal, true), (anicraft_doc::LayerKind::Guide, false)] {
            use anicraft_geom::{Path, Vec2};
            let mut doc = Document::default();
            let locator_symbol = SymbolId(doc.alloc_id());
            let character_symbol = SymbolId(doc.alloc_id());
            let locator_art = LayerId(doc.alloc_id());
            let controller_layer = LayerId(doc.alloc_id());
            let phase_layer = LayerId(doc.alloc_id());
            let character_art = LayerId(doc.alloc_id());
            let child_id = ElementId(doc.alloc_id());
            let parent_id = ElementId(doc.alloc_id());
            let locator_shape = ElementId(doc.alloc_id());
            let body_shape = ElementId(doc.alloc_id());
            let shape = |id, x| Arc::new(Element { id, name: "Paint".into(), transform: Affine::translate(x, 0.0), color: ColorEffect::default(), kind: ElementKind::Shape(anicraft_doc::Shape::filled(Path::rect(0.0, 0.0, 10.0, 10.0), anicraft_doc::Paint::Solid(anicraft_doc::Rgba::BLACK))) });
            let instance = |id, symbol, x, playback| Arc::new(Element { id, name: "Clip".into(), transform: Affine::translate(x, 0.0), color: ColorEffect::default(), kind: ElementKind::Symbol { symbol, loop_mode: Default::default(), first_frame: 0, playback, blend: Default::default(), filters: Vec::new(), events: Vec::new(), pivot: None } });
            let definition = |id, name: &str, layers| Arc::new(Symbol { id, name: name.into(), description: String::new(), kind: SymbolKind::MovieClip, linkage: None, scale_grid: None, scale_grid_kept: None, timeline: Timeline { layers }, usd: None });
            let mut marker = Layer::new(locator_art, "Marker");
            marker.keyframe_mut(0).unwrap().elements.push(shape(locator_shape, 0.0));
            doc.library.push(definition(locator_symbol, "Locator", vec![Arc::new(marker)]));
            let mut controllers = Layer::new(controller_layer, "Root movement");
            controllers.kind = kind;
            controllers.editor_only = editor_only;
            let mut child = instance(child_id, locator_symbol, 60.0, Default::default());
            Arc::make_mut(&mut child).color=ColorEffect::Tint {color:anicraft_doc::Rgba::hex(0x33ff00),amount:1.0};
            controllers.keyframe_mut(0).unwrap().elements.push(child);
            let mut phases = Layer::new(phase_layer, "Phases");
            phases.puppet_labels = true;
            phases.keyframe_mut(0).unwrap().label = "BASE".into();
            let mut art = Layer::new(character_art, "Character");
            art.keyframe_mut(0).unwrap().elements.push(shape(body_shape, 200.0));
            doc.library.push(definition(character_symbol, "Character", vec![Arc::new(phases), Arc::new(controllers), Arc::new(art)]));
            let host = Arc::make_mut(&mut doc.timeline_mut(0).layers[0]);
            host.keyframe_mut(0).unwrap().elements.push(instance(parent_id, character_symbol, 250.0, anicraft_doc::MovieClipTiming { puppet_phase: Some(0), ..Default::default() }));
            let mut s = Session::new(doc);
            let target = Target::Element { layer: controller_layer, id: child_id };
            let control = Control { target, field: Field::Motion(Property::X) };
            s.execute("symbol.edit", &json!({"symbol": character_symbol.0})).unwrap();
            s.execute("puppet.expose", &json!({"control":control,"enabled":true})).unwrap();
            s.execute("puppet.set_selectable", &json!({"target":target,"enabled":true})).unwrap();
            s.execute("symbol.exit", &json!({})).unwrap();
            let layer = s.doc.timeline(0).layers[0].id;
            s.selection = crate::Selection::only(layer, [parent_id]);
            s.layer = layer;
            assert!(s.puppet_controller_guides().iter().any(|it| it.layer == controller_layer && it.element == child_id && it.guide && it.color.apply(anicraft_doc::Rgba::BLACK)==anicraft_doc::Rgba::hex(0x33ff00) && (it.transform.translation().x-310.0).abs()<0.001));
            assert!(s.display_list().items.iter().all(|it| !it.guide));
            assert!(s.hit_test(Vec2::new(315.0, 5.0), 0.1).is_none(), "locator is outside the ordinary artwork");
            assert!(s.pick_selected_puppet_controller(Vec2::new(315.0, 5.0), 0.1));
            assert_eq!(s.puppet_child_target(), Some(target));
            assert!(s.puppet_child_frame().is_some());
            s.execute("element.translate", &json!({"dx":40.0,"dy":0.0})).unwrap();
            assert!(s.puppet_controller_guides().iter().any(|it| (it.transform.translation().x - 350.0).abs() < 0.001));
            assert_eq!(puppet::source_value(&s.doc, s.doc.symbol(character_symbol).unwrap(), 0, control).unwrap().1, 60.0);
            let output = anicraft_doc::evaluate(&s.doc, 0);
            assert!(output.items.iter().all(|it| !it.guide && it.transform.translation().x >= 449.0), "controller leaked into movie evaluation");
        }
    }

    #[test]
    fn phase_inspection_allows_different_named_children() {
        let mut doc = Document::default();
        let symbol_id = SymbolId(doc.alloc_id());
        let mut layer = Layer::new(LayerId(doc.alloc_id()), "Controller");
        let named = |id: u64, name: &str| Arc::new(Element { id: ElementId(id), name: name.to_string(), transform: Affine::IDENTITY,
            color: ColorEffect::default(), kind: ElementKind::Group { members: Timeline::default() } });
        let mut rest = Keyframe::new(0, 1);
        rest.elements.push(named(doc.alloc_id(), "jaw"));
        let mut smile = Keyframe::new(1, 1);
        smile.label = "Smile".to_string();
        smile.elements.push(named(doc.alloc_id(), "eye"));
        layer.keyframes = vec![Arc::new(rest), Arc::new(smile)];
        doc.library.push(Arc::new(Symbol { description: String::new(), usd: None,  id: symbol_id, name: "Face".into(), kind: SymbolKind::MovieClip,
            linkage: None, scale_grid: None, scale_grid_kept: None, timeline: Timeline { layers: vec![Arc::new(layer)] } }));
        let mut session = Session::new(doc);
        let first = session.execute("puppet.inspect", &json!({"symbol":symbol_id.0,"phase":0})).expect("rest phase");
        let next = session.execute("puppet.inspect", &json!({"symbol":symbol_id.0,"phase":1})).expect("smile phase");
        assert_eq!(first["targets"][0]["name"], "jaw");
        assert_eq!(next["targets"][0]["name"], "eye");
        assert!(first["targets"].as_array().unwrap().iter().all(|e| e["name"] != "eye"));
        assert_eq!(next["name"], "Smile");
        let catalog = session.execute("puppet.phases", &json!({"symbol":symbol_id.0})).expect("phase catalog");
        assert_eq!(catalog["phases"][1]["name"], "Smile");
    }
}
