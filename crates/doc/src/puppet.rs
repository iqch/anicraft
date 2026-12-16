//! Per-phase Puppet controls. Declarations belong to the named source key;
//! values belong to one placed MovieClip. Evaluation never edits the source.
use crate::{ColorStyle, Document, Element, ElementId, ElementKind, Keyframe, Layer, LayerId, LayerKind, MovieClipTiming, NativeNurbsObject, NativeOwner, Paint, Property, Props, Rgba, Symbol, SymbolKind, Timeline};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, sync::Arc};

pub const MAX_CONTROLS: usize = 4096;
pub const MAX_VALUES: usize = 16384;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target { Element { layer: LayerId, id: ElementId }, Native { id: u64 } }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    Motion(Property), StrokeWidth, FillComponent(u8), StrokeComponent(u8),
    NativeStrokeWidth(u64), NativeCurveOpacity(u64), NativeMiter(u64),
    NativeControl { curve: u64, index: u32, component: u8 },
}

impl Field {
    pub fn label(self) -> String {
        match self {
            Self::Motion(p) => match p.filter() { Some(f) => format!("Filter {} · {}", f.slot + 1, p.label()), None => p.label().to_owned() },
            Self::StrokeWidth => "Stroke width".into(),
            Self::FillComponent(i) => format!("Fill {}", component_name(i)),
            Self::StrokeComponent(i) => format!("Stroke {}", component_name(i)),
            Self::NativeStrokeWidth(c) => format!("Curve {c} · Stroke width"),
            Self::NativeCurveOpacity(c) => format!("Curve {c} · Opacity"),
            Self::NativeMiter(c) => format!("Curve {c} · Miter limit"),
            Self::NativeControl {curve,index,component} => format!("Curve {curve} · CV {} · {}",index+1,["X","Y","Weight","R","G","B","A"].get(component as usize).copied().unwrap_or("?")),
        }
    }
    pub fn unit(self) -> &'static str {
        match self { Self::Motion(p) => p.unit(), Self::StrokeWidth | Self::NativeStrokeWidth(_) => "px", _ => "" }
    }
    pub fn range(self) -> std::ops::RangeInclusive<f32> {
        match self {
            Self::Motion(p) => p.range(),
            Self::StrokeWidth | Self::NativeStrokeWidth(_) => 0.0..=100_000.0,
            Self::FillComponent(_) | Self::StrokeComponent(_) | Self::NativeCurveOpacity(_) => 0.0..=1.0,
            Self::NativeMiter(_) => 1.0..=1000.0,
            Self::NativeControl {component:0|1,..} => -1_000_000.0..=1_000_000.0,
            Self::NativeControl {component:2,..} => 0.0001..=100_000.0,
            Self::NativeControl {..} => 0.0..=1.0,
        }
    }
    pub fn accepts(self, v: f32) -> bool {
        v.is_finite() && self.range().contains(&v) && match self {
            Self::FillComponent(i) | Self::StrokeComponent(i) => i < 4,
            Self::NativeControl {component,..} => component < 7,
            Self::Motion(p) if p.is_stepped() => v.fract() == 0.0,
            Self::Motion(Property::ScaleX | Property::ScaleY) => v.abs() >= 0.1,
            _ => true,
        }
    }
}
fn component_name(i: u8) -> &'static str { ["R", "G", "B", "A"].get(i as usize).copied().unwrap_or("?") }
fn component(c: Rgba, i: u8) -> Option<f32> { [c.r,c.g,c.b,c.a].get(i as usize).copied() }
fn set_component(c: &mut Rgba, i: u8, v: f32) { match i { 0=>c.r=v, 1=>c.g=v, 2=>c.b=v, 3=>c.a=v, _=>{} } }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Control { pub target: Target, pub field: Field }
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Override { pub phase: String, pub control: Control, pub value: f32 }

/// A dedicated, empty artwork layer with one distinct nonempty label for every frame.
pub fn valid_label_layer(layer: &Layer, frames: u32) -> bool {
    if !matches!(layer.kind, LayerKind::Normal | LayerKind::Guide) || layer.parent.is_some() || layer.keyframes.len() != frames as usize { return false; }
    let mut names = HashSet::new();
    layer.keyframes.iter().enumerate().all(|(i,k)| k.start == i as u32 && k.duration == 1 && !k.label.trim().is_empty() && names.insert(k.label.trim()) && k.elements.is_empty() && k.native_ids.is_empty())
}
pub fn label_layer(tl: &Timeline) -> Option<&Layer> {
    let mut marked = tl.layers.iter().filter(|l| l.puppet_labels);
    let layer = marked.next()?;
    (marked.next().is_none() && valid_label_layer(layer, tl.frame_count())).then_some(layer.as_ref())
}
pub fn phase(tl: &Timeline, frame: u32) -> Option<&Keyframe> { label_layer(tl)?.keyframe_at(frame) }
pub fn ready(sym: &Symbol) -> bool { sym.kind == SymbolKind::MovieClip && sym.usd.is_none() && label_layer(&sym.timeline).is_some() }
pub(crate) fn visible_layer(tl: &Timeline, id: LayerId) -> bool {
    tl.layers.iter().position(|l| l.id == id).is_some_and(|i| {
        let l = &tl.layers[i];
        l.visible && !l.editor_only && !l.puppet_labels && !matches!(l.kind, LayerKind::Folder | LayerKind::Camera | LayerKind::Guide) && !tl.hidden_by_folder(i)
    })
}

pub fn element_value(el: &Element, field: Field) -> Option<f32> {
    match field {
        Field::Motion(p) => {
            if matches!(el.kind, ElementKind::Camera) { return None; }
            if p == Property::Alpha { return Some(el.color.alpha() * 100.0); }
            if p.style().is_some_and(|style| style != el.color.style()) { return None; }
            crate::own_value(el, p)
        }
        _ => {
            let ElementKind::Shape(sh) = &el.kind else { return None; };
            match field {
                Field::StrokeWidth => Some(sh.stroke.as_ref()?.width),
                Field::StrokeComponent(i) => component(sh.stroke.as_ref()?.color, i),
                Field::FillComponent(i) => match sh.fill.as_ref()? { Paint::Solid(c) => component(*c,i), _ => None },
                _ => None,
            }
        }
    }
}
fn native_value(obj: &NativeNurbsObject, file: &craft_nurbs::CurveFile, field: Field) -> Option<f32> {
    let d = obj.transform.decompose();
    Some(match field {
        Field::Motion(Property::X) => d.tx, Field::Motion(Property::Y) => d.ty,
        Field::Motion(Property::ScaleX) => d.sx * 100.0, Field::Motion(Property::ScaleY) => d.sy * 100.0,
        Field::Motion(Property::Rotation) => d.rotation.to_degrees(), Field::Motion(Property::Skew) => d.skew.atan().to_degrees(),
        Field::Motion(Property::Alpha) => obj.opacity * 100.0,
        Field::NativeStrokeWidth(id) => file.curves.iter().find(|c| c.id.0 == id)?.curve.appearance.stroke.width as f32,
        Field::NativeCurveOpacity(id) => file.curves.iter().find(|c| c.id.0 == id)?.curve.opacity,
        Field::NativeMiter(id) => file.curves.iter().find(|c| c.id.0 == id)?.curve.appearance.stroke.miter_limit as f32,
        Field::NativeControl {curve,index,component} => {
            let c=file.curves.iter().find(|c|c.id.0==curve)?.curve.path.controls().get(index as usize)?;
            (match component {0=>c.position.x,1=>c.position.y,2=>c.weight,3..=6=>c.color[(component-3) as usize],_=>return None}) as f32
        },
        _ => return None,
    })
}

/// Source value as evaluated on this phase, and the target's name. Ignore missing or hidden
/// targets rather than accidentally binding a different element after a source edit.
pub fn source_value(doc: &Document, sym: &Symbol, frame: u32, control: Control) -> Option<(String, f32)> {
    let tl = &sym.timeline;
    match control.target {
        Target::Element { layer, id: _ } => {
            let el = source_element(doc,sym,frame,control.target)?;
            let l = tl.layer(layer)?;
            let id = el.id;
            let name = if el.name.trim().is_empty() { format!("{} / #{}", l.name,id.0) } else { format!("{} / {} #{}",l.name,el.name,id.0) };
            Some((name, element_value(&el,control.field)?))
        }
        Target::Native { id } => {
            let obj = doc.native_object(id)?;
            match obj.owner {
                NativeOwner::Symbol(owner) if owner == sym.id => {},
                NativeOwner::Layer(layer) if visible_layer(tl,layer) => {
                    let l = tl.layer(layer)?;
                    let shown = l.displayed_frame(frame)?;
                    if obj.keyed && !l.keyframe_at(shown).is_some_and(|k| k.native_ids.contains(&id)) { return None; }
                }
                _ => return None,
            }
            let (sampled,file) = obj.sampled(frame as f32 + 1.0,None).ok()?;
            if !sampled.visible { return None; }
            Some((obj.name_at(frame+1).to_owned(),native_value(&sampled,&file,control.field)?))
        }
    }.filter(|(_,v)| v.is_finite())
}

/// Sample a direct child without mutating its definition.
pub fn source_element(doc:&Document,sym:&Symbol,frame:u32,target:Target)->Option<Arc<Element>> {
    let Target::Element {layer,id}=target else{return None};
    let tl=&sym.timeline;
    if !visible_layer(tl,layer){return None;}
    let l=tl.layer(layer)?;
    let walk=l.parent.and_then(|p|tl.layer(p)).filter(|l|l.kind==LayerKind::Guide).and_then(|l|crate::guide_walk(l,frame));
    let (_,elements)=crate::evaluate_shown(l,frame,walk.as_ref(),doc.stage.fps)?;
    doc.bound_elements(elements,frame).iter().find(|e|e.id==id).cloned()
}
pub fn child_movieclip(doc:&Document,sym:&Symbol,frame:u32,target:Target)->Option<Arc<Element>> {
    let el=source_element(doc,sym,frame,target)?;
    let ElementKind::Symbol {symbol,..}=&el.kind else{return None};
    (doc.symbol(*symbol)?.kind==SymbolKind::MovieClip).then_some(el)
}
pub fn evaluated_child(doc:&Document,sym:&Symbol,timing:&MovieClipTiming,frame:u32,target:Target)->Option<Arc<Element>> {
    let mut el=child_movieclip(doc,sym,frame,target)?;
    let Target::Element {layer,..}=target else{return None};
    if let Some(scope)=Scope::new(sym,timing,frame){scope.apply_elements(layer,std::slice::from_mut(&mut el));}
    Some(el)
}

/// A track uses the normal motion key and easing data, with a phase-local Puppet address.
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
pub struct PuppetTrack {pub symbol:crate::SymbolId,pub phase:String,pub control:Control,pub keys:Vec<crate::PropertyKey>}
impl PuppetTrack {
    pub fn value_at(&self,frame:f32)->Option<f32>{
        let first=self.keys.first()?;let last=self.keys.last()?;
        if !frame.is_finite()||frame<=first.frame as f32{return Some(first.value)}
        if frame>=last.frame as f32{return Some(last.value)}
        let i=self.keys.partition_point(|k|k.frame as f32<=frame);
        let (a,b)=(&self.keys[i-1],&self.keys[i]);
        if matches!(self.control.field,Field::Motion(p) if p.is_stepped()){return Some(a.value);}
        Some(blend_value(self.control.field,a.value,b.value,a.ease.apply((frame-a.frame as f32)/(b.frame-a.frame) as f32)))
    }
    pub fn set(&mut self,frame:u32,value:f32){
        if !self.control.field.accepts(value){return;}
        match self.keys.binary_search_by_key(&frame,|k|k.frame){
            Ok(i)=>self.keys[i].value=value,
            Err(i)=>{let ease=i.checked_sub(1).map_or(crate::Easing::Linear,|j|self.keys[j].ease.clone());if self.keys.len()<MAX_VALUES{self.keys.insert(i,crate::PropertyKey{frame,value,ease});}}
        }
    }
    pub fn sane(&self)->bool{!self.phase.trim().is_empty()&&!self.keys.is_empty()&&self.keys.len()<=MAX_VALUES&&self.keys.windows(2).all(|w|w[0].frame<w[1].frame)&&self.keys.iter().all(|k|self.control.field.accepts(k.value))}
    pub fn split_at(&self,frame:u32)->Option<Self>{
        let mut tail=self.clone();let value=self.value_at(frame as f32)?;
        let ease=self.keys.iter().rev().find(|k|k.frame<=frame).map_or(crate::Easing::Linear,|k|k.ease.clone());
        tail.keys=vec![crate::PropertyKey{frame:0,value,ease}];
        tail.keys.extend(self.keys.iter().filter(|k|k.frame>frame).map(|k|crate::PropertyKey{frame:k.frame-frame,..k.clone()}));Some(tail)
    }
}
fn blend_value(field:Field,a:f32,b:f32,t:f32)->f32{
    if matches!(field,Field::Motion(p) if p.is_stepped()){return a;}
    let v=(a+(b-a)*t).clamp(*field.range().start(),*field.range().end());
    if field.accepts(v){v}else if t<0.5{a}else{b}
}
pub fn set_override(timing:&mut MovieClipTiming,phase:&str,control:Control,value:Option<f32>){
    timing.puppet_values.retain(|v|v.phase!=phase||v.control!=control);
    if let Some(value)=value{timing.puppet_values.push(Override{phase:phase.to_owned(),control,value});}
}
pub fn sample_tracks(el:&mut Element,tracks:&[PuppetTrack],frame:f32){
    let ElementKind::Symbol{symbol,playback,..}=&mut el.kind else{return};
    if playback.puppet_phase.is_none(){return;}
    for t in tracks.iter().filter(|t|t.symbol==*symbol){if let Some(v)=t.value_at(frame){set_override(playback,&t.phase,t.control,Some(v));}}
}
fn classic_progress(field:Field,pr:crate::eval::Progress)->f32 {
    match field {
        Field::Motion(Property::X|Property::Y)=>pr.position,
        Field::Motion(Property::ScaleX|Property::ScaleY)=>pr.scale,
        Field::Motion(Property::Rotation|Property::Skew)=>pr.rotation,
        Field::Motion(p) if p.is_filter()=>pr.filters,
        Field::Motion(p) if p.style().is_some()=>pr.color,
        Field::FillComponent(_)|Field::StrokeComponent(_)|Field::NativeCurveOpacity(_)|Field::NativeControl{component:3..=6,..}=>pr.color,
        _=>pr.main,
    }
}

/// Resolve an absent endpoint as the phase's source value, never as zero or the other key.
/// With no document, retain the old intersection-only behaviour for geometry-only callers.
pub fn classic_values(a:&MovieClipTiming,b:&MovieClipTiming,pr:crate::eval::Progress)->Vec<Override>{
    classic_values_resolved(a,b,pr,|_,_|None)
}
pub fn classic_values_in(doc:&Document,symbol:crate::SymbolId,a:&MovieClipTiming,b:&MovieClipTiming,pr:crate::eval::Progress)->Vec<Override>{
    if a.puppet_phase.is_none()||a.puppet_phase!=b.puppet_phase||(a.puppet_values.is_empty()&&b.puppet_values.is_empty()){return a.puppet_values.clone();}
    let Some(sym)=doc.symbol(symbol).filter(|s|ready(s)) else{return classic_values(a,b,pr)};
    let Some(frame)=a.puppet_phase else{return a.puppet_values.clone()};
    let Some(key)=phase(&sym.timeline,frame) else{return a.puppet_values.clone()};
    classic_values_resolved(a,b,pr,|name,c|{
        if name!=key.label||!key.puppet_controls.contains(&c){return None;}
        let value=source_value(doc,sym,frame,c)?.1;
        c.field.accepts(value).then_some(value)
    })
}
fn classic_values_resolved(a:&MovieClipTiming,b:&MovieClipTiming,pr:crate::eval::Progress,mut source:impl FnMut(&str,Control)->Option<f32>)->Vec<Override>{
    let mut values=a.puppet_values.clone();
    if a.puppet_phase.is_none()||a.puppet_phase!=b.puppet_phase{return values;}
    for v in &mut values {
        let end=b.puppet_values.iter().rev().find(|e|e.phase==v.phase&&e.control==v.control).map(|e|e.value).or_else(||source(&v.phase,v.control));
        if let Some(end)=end{v.value=blend_value(v.control.field,v.value,end,classic_progress(v.control.field,pr));}
    }
    for end in &b.puppet_values {
        if values.len()>=MAX_VALUES{break;}
        if values.iter().any(|v|v.phase==end.phase&&v.control==end.control){continue;}
        if let Some(start)=source(&end.phase,end.control){
            values.push(Override{phase:end.phase.clone(),control:end.control,value:blend_value(end.control.field,start,end.value,classic_progress(end.control.field,pr))});
        }
    }
    values
}

/// Borrowed phase-local evaluation context. It is replaced, not inherited, at nested MovieClips.
#[derive(Clone, Copy)]
pub(crate) struct Scope<'a> { key: &'a Keyframe, values: &'a [Override] }
impl<'a> Scope<'a> {
    pub(crate) fn new(sym: &'a Symbol, timing: &'a MovieClipTiming, frame: u32) -> Option<Self> {
        if timing.puppet_phase != Some(frame) || timing.puppet_values.is_empty() || !ready(sym) { return None; }
        Some(Self { key: phase(&sym.timeline,frame)?, values: &timing.puppet_values })
    }
    fn values(self, target: Target) -> impl Iterator<Item=(Field,f32)> + 'a {
        self.key.puppet_controls.iter().filter(move |c| c.target == target).filter_map(move |c| {
            let v = self.values.iter().rev().find(|v| v.phase == self.key.label && v.control == *c)?.value;
            c.field.accepts(v).then_some((c.field,v))
        })
    }
    pub(crate) fn apply_elements(self, layer: LayerId, els: &mut [Arc<Element>]) {
        for slot in els {
            let values: Vec<_> = self.values(Target::Element { layer,id:slot.id }).filter(|(p,_)| element_value(slot,*p).is_some()).collect();
            if values.is_empty() { continue; }
            let el = Arc::make_mut(slot);
            let mut props = Props::of(el);
            let mut transform = false;
            let mut position = false;
            let mut styles = Vec::new();
            let mut alpha = None;
            for (field,value) in values {
                match field {
                    Field::Motion(p) if p.is_transform() => { props.set(p,value); transform = true; position |= matches!(p,Property::X|Property::Y); }
                    Field::Motion(Property::Alpha) => alpha = Some(value/100.0),
                    Field::Motion(p) if p.style().is_some() => { props.set(p,value); if let Some(s) = p.style() { if !styles.contains(&s) { styles.push(s); } } }
                    Field::Motion(p) => { if let Some(f) = p.filter() { if let Some(e) = el.kind.filters_mut().and_then(|filt| filt.get_mut(f.slot as usize)) { e.filter.set_param(f.param,value); } } }
                    _ => if let ElementKind::Shape(sh) = &mut el.kind {
                        match field {
                            Field::StrokeWidth => if let Some(s) = &mut sh.stroke { s.width = value; },
                            Field::FillComponent(i) => if let Some(Paint::Solid(c)) = &mut sh.fill { set_component(c,i,value); },
                            Field::StrokeComponent(i) => if let Some(s) = &mut sh.stroke { set_component(&mut s.color,i,value); },
                            _ => {},
                        }
                    },
                }
            }
            if transform { let m = props.transform(); let m=if position {m} else {el.about_pivot(m)}; if m.is_finite() { el.transform = m; } }
            if !styles.is_empty() { if el.color.style() != ColorStyle::None && !styles.contains(&el.color.style()) { styles.push(el.color.style()); } el.color = props.color_effect(&styles); }
            if let Some(a) = alpha { el.color = el.color.with_alpha(a); }
        }
    }
    pub(crate) fn apply_native(self, obj: &mut NativeNurbsObject, file: &mut craft_nurbs::CurveFile) {
        let values: Vec<_> = self.values(Target::Native { id:obj.id }).filter(|(f,_)| native_value(obj,file,*f).is_some()).collect();
        if values.is_empty() { return; }
        let mut d = obj.transform.decompose();
        let mut transform = false;
        for (field,v) in values {
            match field {
                Field::Motion(Property::X) => { d.tx=v; transform=true; },
                Field::Motion(Property::Y) => { d.ty=v; transform=true; },
                Field::Motion(Property::ScaleX) => { d.sx=v/100.0; transform=true; },
                Field::Motion(Property::ScaleY) => { d.sy=v/100.0; transform=true; },
                Field::Motion(Property::Rotation) => { d.rotation=v.to_radians(); transform=true; },
                Field::Motion(Property::Skew) => { d.skew=v.to_radians().tan(); transform=true; },
                Field::Motion(Property::Alpha) => obj.opacity=v/100.0,
                Field::NativeStrokeWidth(id) => if let Some(c)=file.curves.iter_mut().find(|c| c.id.0==id) { c.curve.appearance.stroke.width=v.into(); },
                Field::NativeCurveOpacity(id) => if let Some(c)=file.curves.iter_mut().find(|c| c.id.0==id) { c.curve.opacity=v; },
                Field::NativeMiter(id) => if let Some(c)=file.curves.iter_mut().find(|c| c.id.0==id) { c.curve.appearance.stroke.miter_limit=v.into(); },
                Field::NativeControl {curve,index,component} => if let Some(c)=file.curves.iter_mut().find(|c| c.id.0==curve) {
                    if let Some(mut cp)=c.curve.path.controls().get(index as usize).copied() {
                        match component {0=>cp.position.x=v.into(),1=>cp.position.y=v.into(),2=>cp.weight=v.into(),3..=6=>cp.color[(component-3) as usize]=v.into(),_=>continue}
                        if let Ok(path)=c.curve.path.set_control(index as usize,cp) {c.curve.path=path;}
                    }
                },
                _ => {},
            }
        }
        if transform { let m=d.compose(); if m.is_finite() { obj.transform=m; } }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ColorEffect, SymbolId};
    use anicraft_geom::Affine;

    fn definition() -> (Symbol, Control, Arc<Element>) {
        let mut labels=Layer::new(LayerId(1),"Phases");
        labels.puppet_labels=true;
        let control=Control {target:Target::Element {layer:LayerId(2),id:ElementId(3)},field:Field::Motion(Property::X)};
        let mut a=Keyframe::new(0,1);
        a.label="Rest".into(); a.puppet_controls.push(control);
        let mut b=Keyframe::new(1,1); b.label="Smile".into();
        labels.keyframes=vec![Arc::new(a),Arc::new(b)];
        let el=Arc::new(Element {id:ElementId(3),name:"Eye".into(),transform:Affine::IDENTITY,color:ColorEffect::default(),kind:ElementKind::Group {members:Timeline::default()}});
        let mut art=Layer::new(LayerId(2),"Artwork");
        let mut key=Keyframe::new(0,2); key.elements.push(el.clone()); art.keyframes=vec![Arc::new(key)];
        (Symbol { description: String::new(),id:SymbolId(4),name:"Face".into(),kind:SymbolKind::MovieClip,linkage:None,scale_grid:None,scale_grid_kept:None,timeline:Timeline {layers:vec![Arc::new(labels),Arc::new(art)]},usd:None},control,el)
    }
    #[test]
    fn external_motion_keys_use_normal_interpolation_and_serialization(){
        let (_,control,_)=definition();
        let mut track=PuppetTrack{symbol:SymbolId(4),phase:"Rest".into(),control,keys:Vec::new()};
        track.set(0,0.0);track.set(10,100.0);
        assert!(track.sane());assert_eq!(track.value_at(5.0),Some(50.0));
        assert_eq!(track.value_at(2.5),Some(25.0));
        track.set(5,30.0);assert_eq!(track.value_at(5.0),Some(30.0));
        let tail=track.split_at(5).unwrap();assert_eq!(tail.value_at(0.0),Some(30.0));assert_eq!(tail.value_at(5.0),Some(100.0));
        let round:PuppetTrack=serde_json::from_str(&serde_json::to_string(&track).unwrap()).unwrap();assert_eq!(track,round);
    }
    #[test]
    fn classic_controls_interpolate_matching_phase_and_hold_other_phase(){
        let (_,control,_)=definition();
        let a=MovieClipTiming{puppet_phase:Some(0),puppet_values:vec![Override{phase:"Rest".into(),control,value:20.0}],..Default::default()};
        let mut b=a.clone();b.puppet_values[0].value=60.0;
        let mid=classic_values(&a,&b,crate::eval::Progress::uniform(0.5));assert_eq!(mid[0].value,40.0);
        b.puppet_phase=Some(1);assert_eq!(classic_values(&a,&b,crate::eval::Progress::uniform(0.5)),a.puppet_values);
    }
    #[test]
    fn classic_sparse_keys_use_source_at_either_end_without_reassigning(){
        let (sym,control,_)=definition();let mut doc=Document::default();let id=sym.id;doc.library.push(Arc::new(sym));
        let a=MovieClipTiming{puppet_phase:Some(0),..Default::default()};
        let mut b=a.clone();set_override(&mut b,"Rest",control,Some(100.0));
        let progress=crate::eval::Progress::uniform(0.25);
        assert_eq!(classic_values_in(&doc,id,&a,&b,progress)[0].value,25.0);
        assert_eq!(classic_values_in(&doc,id,&b,&a,progress)[0].value,75.0);
        assert!(a.puppet_values.is_empty());
        let mut other=b.clone();other.puppet_phase=Some(1);
        assert!(classic_values_in(&doc,id,&a,&other,progress).is_empty());
    }
    #[test]
    fn readiness_requires_every_frame_and_unique_names() {
        let (mut sym,_,_)=definition(); assert!(ready(&sym));
        let labels=Arc::make_mut(&mut sym.timeline.layers[0]);
        Arc::make_mut(&mut labels.keyframes[1]).label="Rest".into(); assert!(!ready(&sym));
    }
    #[test]
    fn overrides_are_per_instance_and_phase_and_leave_source_unchanged() {
        let (sym,control,el)=definition();
        let timing=|value| MovieClipTiming {puppet_phase:Some(0),puppet_values:vec![Override {phase:"Rest".into(),control,value}],..Default::default()};
        let a=timing(20.0); let b=timing(40.0);
        let mut ea=vec![el.clone()]; let mut eb=vec![el.clone()];
        Scope::new(&sym,&a,0).unwrap().apply_elements(LayerId(2),&mut ea);
        Scope::new(&sym,&b,0).unwrap().apply_elements(LayerId(2),&mut eb);
        assert_eq!(ea[0].transform.decompose().tx,20.0); assert_eq!(eb[0].transform.decompose().tx,40.0);
        assert_eq!(el.transform,Affine::IDENTITY);
        let mut other=a.clone(); other.puppet_phase=Some(1);
        let mut ec=vec![el.clone()]; Scope::new(&sym,&other,1).unwrap().apply_elements(LayerId(2),&mut ec);
        assert_eq!(ec[0].transform,Affine::IDENTITY);
        let restored:MovieClipTiming=serde_json::from_str(&serde_json::to_string(&a).unwrap()).unwrap(); assert_eq!(restored,a);
    }
}
