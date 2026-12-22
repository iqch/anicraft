//! Shared selection context for desktop and headless Python.
use serde_json::{Value,json};
pub fn puppet_context(s: &crate::Session) -> Result<Value, String> {
    use crate::doc::{ElementKind, puppet};
    let selected = s.selected_elements();
    let [(layer, el)] = selected.as_slice() else { return Err("Select one Puppet instance".to_owned()); };
    let ElementKind::Symbol { symbol, playback, .. } = &el.kind else { return Err("Select a Puppet MovieClip".to_owned()); };
    let frame = playback.puppet_phase.ok_or_else(|| "Select a Puppet phase".to_owned())?;
    let sym = s.doc.library.iter().find(|sym| sym.id == *symbol && puppet::ready(sym)).ok_or_else(|| "Puppet definition unavailable".to_owned())?;
    let label_layer = puppet::label_layer(&sym.timeline).ok_or_else(|| "Puppet label layer unavailable".to_owned())?;
    let phase = puppet::phase(&sym.timeline, frame).ok_or_else(|| "Puppet phase unavailable".to_owned())?;
    let scope: Vec<Value> = s.editing.iter().map(|level| json!({"symbol":level.symbol().map(|id|id.0),"instance":level.instance.map(|(l,e)|[l.0,e.0]),"group_frame":if level.symbol().is_none(){Some(level.frame)}else{None}})).collect();
    let identity = json!({"document":s.object_document_id,"scene":s.scene,"scope":scope,"layer":layer.0,"id":el.id.0,"symbol":symbol.0,"label_layer":label_layer.id.0,"phase_frame":frame,"module_frame":phase.start,"phase":phase.label});
    let rows: Vec<Value> = puppet::phase_controls(phase).iter().filter_map(|c| {
        let (name, default) = puppet::source_value(&s.doc, sym, frame, *c)?;
        let value = playback.puppet_values.iter().rev().find(|v| v.phase == phase.label && v.control == *c).map_or(default, |v| v.value);
        let animated = s.timeline().layer(*layer).and_then(|l| l.keyframe_at(s.frame)).and_then(|k| {
            let m = k.motion.as_ref()?;
            if k.elements.get(m.target_index(&k.elements)?)?.id != el.id { return None; }
            Some(m.puppet_tracks.iter().any(|t| t.symbol == *symbol && t.phase == phase.label && t.control == *c && !t.keys.is_empty()))
        }).unwrap_or(false);
        let choices=match c.field{
            puppet::Field::JointConstraint=>vec![(0_i64,"Free".to_owned()),(1,"Pinned".into()),(2,"Sticky".into())],
            puppet::Field::Custom{kind:3,..}=>puppet::declared_channel(phase,*c).map_or_else(Vec::new,|d|d.choices.into_iter().map(|(n,s)|(i64::from(n),s)).collect()),
            puppet::Field::JointEffector=>{
                let mut items=vec![(0_i64,"None".to_owned())];
                if default<0.0{items.push((-1,"Revert".into()));}
                items.extend(puppet::effector_choices(&s.doc,s.timeline(),s.frame,el.id).into_iter().map(|(id,name)|(id.0 as i64,name)));
                items
            }
            _=>Vec::new(),
        };
        Some(json!({"control":c,"choices":choices,"address":puppet::channel_address(&s.doc,sym,frame,*c),"legacy_address":puppet::legacy_channel_address(sym,*c),"name":name,"property":puppet::declared_channel(phase,*c).map_or_else(||c.field.label(),|d|d.label),"channel_type":match c.field{puppet::Field::Custom{kind:3,..}=>"enum",puppet::Field::NativeClosed(_)|puppet::Field::NativeFillEnabled(_)|puppet::Field::NativeStrokeEnabled(_)|puppet::Field::Custom{kind:4,..}|puppet::Field::JointShowInClip=>"bool",puppet::Field::Custom{kind:1,..}=>"int",puppet::Field::Custom{kind:2,..}=>"color_component",puppet::Field::Custom{..}=>"float",_=>"number"},"default":default,"value":value,"animated":animated}))
    }).collect();
    let mut clips=Vec::new();
    for l in &sym.timeline.layers {
        let Some((_,elements))=crate::doc::evaluate_timeline_layer(&s.doc,&sym.timeline,l.id,frame) else{continue};
        for e in elements.iter() {
            let target=puppet::Target::Element{layer:l.id,id:e.id};
            let Some(child)=puppet::evaluated_child(&s.doc,sym,playback,frame,target) else{continue};
            let ElementKind::Symbol{symbol,playback,..}=&child.kind else{continue};
            let Some(def)=s.doc.symbol(*symbol) else{continue};
            let phases:Vec<_>=puppet::label_layer(&def.timeline).into_iter().flat_map(|l|l.keyframes.iter()).map(|k|json!({"name":k.label,"frame":k.start})).collect();
            clips.push(json!({"name":child.name,"control":puppet::Control{target,field:puppet::Field::ClipFrame},"frame":playback.puppet_phase.unwrap_or(0),"frames":def.timeline.frame_count(),"phases":phases}));
        }
    }
    let mut instance: Vec<u64> = s.editing.iter().filter_map(|level| level.instance).flat_map(|(l,e)| [l.0,e.0]).collect();
    instance.extend([layer.0,el.id.0]);
    Ok(json!({"clips":clips,"document":s.doc.puppet_session_id,"symbol_id":symbol.0,"label_layer":label_layer.id.0,"phase_frame":frame,"module_frame":phase.start,"phase":phase.label,"instance":instance,"runtime_document":s.doc.puppet_session_id,"identity":identity,"name":el.name,"host_frame":s.frame,"source":phase.python_source,"phase_description":phase.description,"symbol_description":sym.description,"child_target":s.puppet_child_target(),"controls":rows}))
}

