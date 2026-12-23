//! Per-phase Puppet controls. Declarations belong to the named source key;
//! values belong to one placed MovieClip. Evaluation never edits the source.
use crate::{ColorStyle, Document, Element, ElementId, ElementKind, Keyframe, Layer, LayerId, LayerKind, MovieClipTiming, NativeNurbsObject, NativeOwner, Paint, Property, Props, Rgba, Symbol, SymbolKind, Timeline};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, sync::Arc};

use crate::{NativeTarget as N, NativeChannel as C, native_attachments as att, native_attachment_controls as cv};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all="snake_case")]
pub enum AttachmentParam { From, To, Position, Scale, Phase, Offset, Color(u8), Weight, U, Tangent, Normal }

impl AttachmentParam {
    fn channel(self, target: N) -> Option<C> {
        use AttachmentParam::*;
        Some(match (target,self) {
            (N::Paste{..}|N::Debris(_), From) => C::AttachmentStart,
            (N::Paste{..}|N::Debris(_), To) => C::AttachmentEnd,
            (N::Paste{..}, Scale) => C::PasteScale,
            (N::Debris(_), Scale) => C::DebrisScale,
            (N::Debris(_), Phase) => C::DebrisBlend,
            (N::Debris(_), Offset) => C::DebrisOffset,
            (N::Debris(_), Color(i)) => *[C::DebrisRed,C::DebrisGreen,C::DebrisBlue,C::DebrisAlpha].get(i as usize)?,
            (N::Paste{..}, Color(i)) => *[C::Red,C::Green,C::Blue,C::Alpha].get(i as usize)?,
            (N::PasteControl{..}|N::DebrisControl{..}, Weight) => C::AttachmentControlWeight,
            (N::PasteControl{..}|N::DebrisControl{..}, U) => C::AttachmentControlU,
            (N::PasteControl{..}|N::DebrisControl{..}, Tangent) => C::AttachmentControlTangent,
            (N::PasteControl{..}|N::DebrisControl{..}, Normal) => C::AttachmentControlNormal,
            _ => return None,
        })
    }
}

fn attachment_value(obj:&NativeNurbsObject, file:&craft_nurbs::CurveFile, time:f32, target:N, param:AttachmentParam) -> Option<f32> {
    use AttachmentParam::*;
    if target.attachment_parent().is_some() {
        let channel = param.channel(target)?;
        if !cv::valid_channel(file,target,channel) { return None; }
        if param == Weight { return cv::style_value(file,target,channel).ok(); }
        let i = cv::CHANNELS.iter().position(|c| *c == channel)?;
        return Some(cv::sampled_offsets(obj,time,None,target)[i] as f32);
    }
    if matches!(param,From|To|Position) {
        let (_, [a,b]) = att::attachment_domain(file,target).ok()?;
        return Some((if param == From {a} else if param == To {b} else {(a+b)*0.5}) as f32);
    }
    match target {
        N::Paste{curve,name_id} => {
            let path = &file.curve(craft_nurbs::NodeId(curve))?.path;
            let child = path.pastes().iter().find(|p|p.enabled && att::paste_id(&p.name)==name_id)?;
            match param {
                Scale => Some(child.scale as f32),
                Color(i) => Some(*child.curve.controls().first()?.color.get(i as usize)? as f32),
                _ => None,
            }
        }
        N::Debris(id) => {
            let b=file.debris.iter().find(|b|b.id.0==id && b.display!=craft_nurbs::DebrisDisplay::Mute)?;
            match param {
                Scale => Some(b.scale as f32), Offset => Some(b.offset as f32), Phase => Some(b.blend as f32),
                Color(i) => obj.sampled_debris_colors.get(&id).copied().unwrap_or_else(||att::debris_color(file,b)).get(i as usize).copied(),
                _ => None,
            }
        }
        _ => None,
    }
}

pub const MAX_CONTROLS: usize = 4096;
pub const MAX_VALUES: usize = 16384;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target { Element { layer: LayerId, id: ElementId }, Native { id: u64 }, Bone { layer: LayerId, id: crate::armature::BoneId }, Joint { layer: LayerId, id: ElementId } }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    ClipFrame,
    Custom { id:u64, kind:u8, component:u8 },
    RigAngle, JointX, JointY, JointRotation, JointColor(u8), JointShowInClip, JointConstraint, JointEffector, EffectorStrength, PushAlong, PushNormal, PushScale,
    Motion(Property), StrokeWidth, FillComponent(u8), StrokeComponent(u8),
    NativeStrokeWidth(u64), NativeCurveOpacity(u64), NativeMiter(u64),
    NativeFillColor(u64,u8), NativeStrokeColor(u64,u8), NativeClosed(u64), NativeFillEnabled(u64), NativeStrokeEnabled(u64), NativeJoin(u64), NativeCap(u64),
    Attachment { target: N, param: AttachmentParam },
    NativeControl { curve: u64, index: u32, component: u8 },
}

impl Field {
    pub fn label(self) -> String {
        match self {
            Self::ClipFrame => "Frame".into(),
            Self::Custom{kind:2,component,..} => component_name(component).into(),
            Self::Custom{..} => "Value".into(),
            Self::JointColor(i) => format!("Joint color {}",component_name(i)),
            Self::JointShowInClip => "Show in Clip".into(),
            Self::JointConstraint => "Joint constraint".into(),
            Self::JointEffector => "Effector".into(),
            Self::EffectorStrength => "Effector strength".into(),
            Self::RigAngle => "Angle".into(), Self::JointX => "X".into(), Self::JointY => "Y".into(), Self::JointRotation => "Rotation".into(), Self::PushAlong => "Pushup along".into(), Self::PushNormal => "Pushup normal".into(), Self::PushScale => "Pushup scale".into(),
            Self::Motion(p) => match p.filter() { Some(f) => format!("Filter {} · {}", f.slot + 1, p.label()), None => p.label().to_owned() },
            Self::StrokeWidth => "Stroke width".into(),
            Self::FillComponent(i) => format!("Fill {}", component_name(i)),
            Self::StrokeComponent(i) => format!("Stroke {}", component_name(i)),
            Self::NativeStrokeWidth(c) => format!("Curve {c} · Stroke width"),
            Self::NativeCurveOpacity(c) => format!("Curve {c} · Opacity"),
            Self::Attachment{target,param} => {
                let name=match target.attachment_parent().unwrap_or(target) {
                    N::Paste{curve,name_id} => format!("Pasted {curve}/{name_id:x}"),
                    N::Debris(id) => format!("Debris {id}"),
                    _ => "Attachment".to_owned(),
                };
                let point=target.attachment_control_index().map(|i|format!(" · CV {}",i+1)).unwrap_or_default();
                let label=match param {
                    AttachmentParam::Color(i)=>component_name(i).to_owned(),
                    AttachmentParam::Offset=>"Normal offset".to_owned(),
                    AttachmentParam::U=>"Δ U / Length".to_owned(),
                    AttachmentParam::Normal=>"Δ Normal".to_owned(),
                    AttachmentParam::Tangent=>"Δ Tangent".to_owned(),
                    other=>format!("{other:?}"),
                };
                format!("{name}{point} · {label}")
            }
            Self::NativeFillColor(c,i) => format!("Curve {c} · Fill {}",component_name(i)),
            Self::NativeStrokeColor(c,i) => format!("Curve {c} · Stroke {}",component_name(i)),
            Self::NativeClosed(c) => format!("Curve {c} · Closed"),
            Self::NativeFillEnabled(c) => format!("Curve {c} · Fill enabled"),
            Self::NativeStrokeEnabled(c) => format!("Curve {c} · Stroke enabled"),
            Self::NativeJoin(c) => format!("Curve {c} · Corner join"),
            Self::NativeCap(c) => format!("Curve {c} · End caps"),
            Self::NativeMiter(c) => format!("Curve {c} · Miter limit"),
            Self::NativeControl {curve,index,component} => format!("Curve {curve} · CV {} · {}",index+1,["X","Y","Weight","R","G","B","A"].get(component as usize).copied().unwrap_or("?")),
        }
    }
    pub fn unit(self) -> &'static str {
        match self { Self::RigAngle | Self::JointRotation => "°", Self::JointX | Self::JointY | Self::PushAlong | Self::PushNormal => "px", Self::Motion(p) => p.unit(), Self::StrokeWidth | Self::NativeStrokeWidth(_) => "px", _ => "" }
    }
    pub fn range(self) -> std::ops::RangeInclusive<f32> {
        match self {
            Self::RigAngle | Self::JointRotation | Self::JointX | Self::JointY | Self::PushAlong | Self::PushNormal => -1_000_000.0..=1_000_000.0,
            Self::ClipFrame => 0.0..=1_000_000.0,
            Self::Custom{kind:2|4,..} => 0.0..=1.0,
            Self::Custom{kind:3,..} => 0.0..=16_777_215.0,
            Self::Custom{kind:1,..} => -16_777_216.0..=16_777_216.0,
            Self::Custom{..} => -f32::MAX..=f32::MAX,
            Self::JointShowInClip => 0.0..=1.0,
            Self::JointConstraint => 0.0..=2.0,
            Self::JointEffector => -1.0..=16_777_216.0,
            Self::JointColor(_) | Self::EffectorStrength => 0.0..=1.0,
            Self::PushScale => 0.001..=1000.0,
            Self::Motion(p) => p.range(),
            Self::StrokeWidth | Self::NativeStrokeWidth(_) => 0.0..=100_000.0,
            Self::FillComponent(_) | Self::StrokeComponent(_) | Self::NativeCurveOpacity(_) => 0.0..=1.0,
            Self::Attachment{param:AttachmentParam::Color(_),..} => 0.0..=1.0,
            Self::Attachment{param:AttachmentParam::Weight,..} => 0.0001..=100_000.0,
            Self::Attachment{..} => -1_000_000.0..=1_000_000.0,
            Self::NativeFillColor(..) | Self::NativeStrokeColor(..) | Self::NativeClosed(_) | Self::NativeFillEnabled(_) | Self::NativeStrokeEnabled(_) => 0.0..=1.0,
            Self::NativeJoin(_) | Self::NativeCap(_) => 0.0..=2.0,
            Self::NativeMiter(_) => 1.0..=1000.0,
            Self::NativeControl {component:0|1,..} => -1_000_000.0..=1_000_000.0,
            Self::NativeControl {component:2,..} => 0.0001..=100_000.0,
            Self::NativeControl {..} => 0.0..=1.0,
        }
    }
    pub fn holds_value(self) -> bool {
        matches!(self, Self::NativeClosed(_) | Self::NativeFillEnabled(_) | Self::NativeStrokeEnabled(_) | Self::NativeJoin(_) | Self::NativeCap(_) | Self::ClipFrame | Self::JointShowInClip | Self::JointConstraint | Self::JointEffector | Self::Custom {kind:1|3|4,..})
            || matches!(self, Self::Motion(p) if p.is_stepped())
    }
    pub fn accepts(self, v: f32) -> bool {
        v.is_finite() && self.range().contains(&v) && match self {
            Self::Custom{kind:1|3|4,component:0,..} => v.fract()==0.0,
            Self::Custom{kind:0,component:0,..} => true,
            Self::Custom{kind:2,component,..} => component<4,
            Self::Custom{..} => false,
            Self::NativeClosed(_) | Self::NativeFillEnabled(_) | Self::NativeStrokeEnabled(_) | Self::NativeJoin(_) | Self::NativeCap(_) | Self::ClipFrame | Self::JointShowInClip | Self::JointConstraint | Self::JointEffector => v.fract()==0.0,
            Self::JointColor(i) | Self::FillComponent(i) | Self::StrokeComponent(i) => i < 4,
            Self::Attachment{target,param} => param.channel(target).is_some() || (param == AttachmentParam::Position && matches!(target,N::Debris(_)|N::Paste{..})),
            Self::NativeFillColor(_,i) | Self::NativeStrokeColor(_,i) => i < 3,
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
/// Phase-local declared channels reuse the existing scalar Puppet tracks.
#[derive(Clone)]
pub struct DeclaredChannel { pub control:Control, pub name:String, pub label:String, pub default:f32, pub limits:[f32;2], pub choices:Vec<(u32,String)> }
impl DeclaredChannel {
    pub fn accepts(&self,v:f32)->bool { self.control.field.accepts(v) && v>=self.limits[0] && v<=self.limits[1] && (!matches!(self.control.field,Field::Custom{kind:3,..}) || self.choices.iter().any(|(n,_)|*n as f32==v)) }
}
fn channel_id(name:&str)->u64 { name.bytes().fold(0xcbf29ce484222325_u64, |h,b| (h ^ u64::from(b)).wrapping_mul(0x100000001b3)) }
// One immutable declaration table per worker. Never cache instance values or permissions.
struct Declarations {
    text:String,
    channels:Vec<DeclaredChannel>,
    index:std::collections::HashMap<Control,usize>,
}
fn with_declarations<T>(key:&Keyframe,read:impl FnOnce(&Declarations)->T)->T {
    thread_local! {
        static LAST:std::cell::RefCell<Option<Declarations>>=const { std::cell::RefCell::new(None) };
    }
    LAST.with(|slot|{
        let mut cache=slot.borrow_mut();
        if let Some(d)=cache.as_ref().filter(|d|d.text==key.description){return read(d);}
        let channels=parse_declarations(key);
        let index=channels.iter().enumerate().map(|(i,c)|(c.control,i)).collect();
        let d=Declarations{text:key.description.to_string(),channels,index};
        let result=read(&d);
        if d.text.len()<=256*1024{*cache=Some(d);}
        result
    })
}
pub fn declared_channels(key:&Keyframe)->Vec<DeclaredChannel>{with_declarations(key,|d|d.channels.clone())}
fn parse_declarations(key:&Keyframe)->Vec<DeclaredChannel>{
    let Ok(root)=serde_json::from_str::<serde_json::Value>(&key.description) else{return Vec::new()};
    let Some(items)=root.get("channels").and_then(|v|v.as_array()) else{return Vec::new()};
    let mut out=Vec::new();let mut seen=HashSet::new();
    for item in items.iter().take(MAX_CONTROLS){
        let Some(name)=item.get("name").and_then(|v|v.as_str()).filter(|n|!n.is_empty()&&n.chars().all(|c|c.is_ascii_alphanumeric()||c=='_')) else{continue};
        let id=channel_id(name); if !seen.insert(id){continue;}
        let kind=match item.get("type").and_then(|v|v.as_str()){Some("float")=>0,Some("int")=>1,Some("color")=>2,Some("enum")=>3,Some("bool")=>4,_=>continue};
        let label=item.get("label").and_then(|v|v.as_str()).unwrap_or(name);
        let mut choices=Vec::new();
        if kind==3 {
            let Some(values)=item.get("values").and_then(|v|v.as_array()) else{continue};
            if values.is_empty() || values.len()>MAX_CONTROLS {continue;}
            let mut codes=HashSet::new();
            for value in values { let Some(text)=value.as_str() else{break}; let code=(channel_id(text)&0xffffff) as u32; if !codes.insert(code){break;} choices.push((code,text.to_owned())); }
            if choices.len()!=values.len(){continue;}
        }
        let count=if kind==2{4}else{1};let mut pending=Vec::new();
        for component in 0..count {
            let field=Field::Custom{id,kind,component};let control=Control{target:Target::Native{id:0},field};
            let Some(default)=item.get("default").and_then(|v|match kind {3=>choices.iter().find(|(_,s)|Some(s.as_str())==v.as_str()).map(|(n,_)|*n as f32),4=>v.as_bool().map(|b|if b{1.0}else{0.0}),2=>v.get(component as usize)?.as_f64().map(|v|v as f32),_=>v.as_f64().map(|v|v as f32)}) else{break};
            let range=field.range();let mut limits=[*range.start(),*range.end()];
            if let Some(lim)=item.get("lim") {if let Some(a)=lim.as_array(){if !a.is_empty(){if a.len()!=2{break;}let (Some(lo),Some(hi))=(a[0].as_f64(),a[1].as_f64())else{break};limits=[limits[0].max(lo as f32),limits[1].min(hi as f32)];}}else{break;}}
            if !field.accepts(default)||default<limits[0]||default>limits[1]{break;}
            pending.push(DeclaredChannel{control,name:name.to_owned(),label:label.to_owned(),default,limits,choices:choices.clone()});
        }
        if pending.len()==count as usize && out.len()+pending.len()<=MAX_CONTROLS{out.extend(pending);}
    }
    out
}
pub fn declared_channel(key:&Keyframe,c:Control)->Option<DeclaredChannel>{if !matches!(c.field,Field::Custom{..}){return None;}with_declarations(key,|d|d.index.get(&c).map(|&i|d.channels[i].clone()))}
pub fn phase_controls(key:&Keyframe)->Vec<Control>{let mut controls=key.puppet_controls.clone();with_declarations(key,|d|controls.extend(d.channels.iter().map(|v|v.control)));controls}
pub fn exposed(key:&Keyframe,c:Control)->bool{key.puppet_controls.contains(&c)||declared_channel(key,c).is_some()}
pub fn ready(sym: &Symbol) -> bool { sym.kind == SymbolKind::MovieClip && sym.usd.is_none() && label_layer(&sym.timeline).is_some() }
pub(crate) fn visible_layer(tl: &Timeline, id: LayerId) -> bool {
    tl.layers.iter().position(|l| l.id == id).is_some_and(|i| {
        let l = &tl.layers[i];
        l.visible && !l.editor_only && !l.puppet_labels && !matches!(l.kind, LayerKind::Folder | LayerKind::Camera | LayerKind::Guide) && !tl.hidden_by_folder(i)
    })
}

/// Controller layers are valid element targets but remain excluded from native artwork exposure.
pub(crate) fn element_layer(tl: &Timeline, id: LayerId) -> bool {
    tl.layers.iter().position(|l| l.id == id).is_some_and(|i| {
        let l = &tl.layers[i];
        l.visible && !l.puppet_labels && !matches!(l.kind, LayerKind::Folder | LayerKind::Camera) && !tl.hidden_by_folder(i)
    })
}

pub fn element_value(el: &Element, field: Field) -> Option<f32> {
    match field {
        Field::ClipFrame => match &el.kind { ElementKind::Symbol{playback,..} => Some(playback.puppet_phase.unwrap_or(0) as f32), _=>None },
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
        Field::NativeFillColor(id,i) | Field::NativeStrokeColor(id,i) => {
            let a=&file.curves.iter().find(|c|c.id.0==id)?.curve.appearance;
            let paint=if matches!(field,Field::NativeFillColor(..)){&a.fill}else{&a.stroke.paint};
            let craft_nurbs::color::Paint::Solid{color,..}=paint else{return None};
            *color.to_rgb().get(i as usize)?
        },
        Field::NativeClosed(id) => if file.curves.iter().find(|c|c.id.0==id)?.curve.path.is_periodic(){1.0}else{0.0},
        Field::NativeFillEnabled(id) => if file.curves.iter().find(|c|c.id.0==id)?.curve.appearance.fill.is_none(){0.0}else{1.0},
        Field::NativeStrokeEnabled(id) => if file.curves.iter().find(|c|c.id.0==id)?.curve.appearance.stroke.paint.is_none(){0.0}else{1.0},
        Field::NativeJoin(id) => match file.curves.iter().find(|c|c.id.0==id)?.curve.appearance.stroke.join {craft_nurbs::LineJoin::Miter=>0.0,craft_nurbs::LineJoin::Round=>1.0,craft_nurbs::LineJoin::Bevel=>2.0},
        Field::NativeCap(id) => match file.curves.iter().find(|c|c.id.0==id)?.curve.appearance.stroke.cap {craft_nurbs::LineCap::Butt=>0.0,craft_nurbs::LineCap::Round=>1.0,craft_nurbs::LineCap::Square=>2.0},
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

/// Human-readable address, with a numeric layer fallback for ambiguous names.
pub fn legacy_channel_address(sym: &Symbol, control: Control) -> String {
    let prefix = match control.target {
        Target::Bone { layer,id } => format!("#layer{}.#bone{}",layer.0,id.0),
        Target::Joint { layer,id } => format!("#layer{}.#joint{}",layer.0,id.0),
        Target::Native { id } => format!("#native{id}"),
        Target::Element { layer, id } => {
            let name = sym.timeline.layer(layer).map(|l| l.name.as_str()).unwrap_or("");
            let normalize = |s: &str| s.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect::<String>();
            let unique = !name.is_empty() && !name.contains('.') && !name.starts_with('#') && sym.timeline.layers.iter().filter(|l| normalize(&l.name) == normalize(name)).count() == 1;
            let layer_name = if unique { name.to_owned() } else { format!("#layer{}", layer.0) };
            format!("{layer_name}.#{}", id.0)
        }
    };
    format!("{prefix}.{}", control.field.label())
}

/// Names are presentation addresses; the serialized Control remains the stable identity.
pub fn channel_address(doc: &Document, sym: &Symbol, frame: u32, control: Control) -> String {
    channel_address_impl(doc,sym,frame,control,2)
}
/// Pre-R285 readable address, retained for existing layouts.
pub fn previous_channel_address(doc:&Document,sym:&Symbol,frame:u32,control:Control)->String {
    channel_address_impl(doc,sym,frame,control,0)
}
pub fn r285_channel_address(doc:&Document,sym:&Symbol,frame:u32,control:Control)->String {
    channel_address_impl(doc,sym,frame,control,1)
}
fn channel_address_impl(doc:&Document,sym:&Symbol,frame:u32,control:Control,address_version:u8)->String {
    if let Some(c)=phase(&sym.timeline,frame).and_then(|k|declared_channel(k,control)){return if matches!(control.field,Field::Custom{kind:2,..}){format!("#{}.{}",c.name,control.field.label())}else{format!("#{}",c.name)};}
    let legacy = legacy_channel_address(sym, control);
    // Escape delimiters without losing authored names or confusing them with numeric IDs.
    let segment = |name: &str| name.replace('%', "%25").replace('.', "%2E").replace('#', "%23");
    match control.target {
        Target::Bone { layer,.. } | Target::Joint { layer,.. } => {
            let Some(l)=sym.timeline.layer(layer) else {return legacy};
            let Some(arm)=l.bone_data_at(frame) else {return legacy};
            let (name,fallback)=match control.target {
                Target::Bone{id,..} => (arm.bone(id).map(|b|b.name.as_str()).unwrap_or(""),format!("#bone{}",id.0)),
                Target::Joint{id,..} => (arm.joint_style(id).map(|j|j.name.as_str()).unwrap_or(""),format!("#joint{}",id.0)),
                _=>unreachable!(),
            };
            format!("{}.{}.{}",segment(&l.name),if name.trim().is_empty(){fallback}else{segment(name)},control.field.label())
        }
        Target::Element { .. } => {
            let Some(el) = source_element(doc, sym, frame, control.target) else { return legacy; };
            if el.name.trim().is_empty() { return legacy; }
            let layer = legacy.split('.').next().unwrap_or("");
            format!("{layer}.{}.{}", segment(&el.name), control.field.label())
        }
        Target::Native { id } => {
            let Some(obj) = doc.native_object(id) else { return legacy; };
            let Ok(file) = obj.typed_curve_file_at(frame + 1) else { return legacy; };
            let curve_id = match control.field {
                Field::NativeFillColor(c,_) | Field::NativeStrokeColor(c,_) | Field::NativeClosed(c) | Field::NativeFillEnabled(c) | Field::NativeStrokeEnabled(c) | Field::NativeJoin(c) | Field::NativeCap(c) | Field::NativeStrokeWidth(c) | Field::NativeCurveOpacity(c) | Field::NativeMiter(c) | Field::NativeControl { curve: c, .. } => c,
                _ => file.root.0,
            };
            let Some(curve) = file.curves.iter().find(|c| c.id.0 == curve_id) else { return legacy; };
            let name = if curve.name.trim().is_empty() { format!("#{}", curve_id) } else { segment(&curve.name) };
            let layer = match obj.owner {
                NativeOwner::Layer(l) => sym.timeline.layer(l).map(|l| segment(&l.name)).unwrap_or_else(|| format!("#layer{}", l.0)),
                _ => format!("#native{id}"),
            };
            let mut label = control.field.label();
            if address_version != 0 {
                if let Field::Attachment{target,..}=control.field {
                    let attachment=match target.attachment_parent().unwrap_or(target) {
                        N::Paste{curve,name_id}=>file.curve(craft_nurbs::NodeId(curve)).and_then(|base|att::paste_name(&base.path,name_id)).filter(|n|!n.trim().is_empty()).map(|n|format!("Pasted {}",segment(n))),
                        N::Debris(id)=>file.debris.iter().find(|b|b.id.0==id&&!b.name.trim().is_empty()).map(|b|format!("Debris {}",segment(&b.name))),
                        _=>None,
                    };
                    if let (Some(name),Some((_,tail)))=(attachment,label.split_once(" · ")) {label=format!("{name} · {tail}");}
                }
            }
            if address_version == 2 {
                if let Field::Attachment{target,..}=control.field {
                    let (kind, attachment_name)=match target.attachment_parent().unwrap_or(target) {
                        N::Paste{curve,name_id} => ("pasted", file.curve(craft_nurbs::NodeId(curve)).and_then(|base|att::paste_name(&base.path,name_id)).filter(|n|!n.trim().is_empty()).map(|n|segment(n)).unwrap_or_else(||format!("#{curve}/{name_id:x}"))),
                        N::Debris(id) => ("debris",file.debris.iter().find(|b|b.id.0==id&&!b.name.trim().is_empty()).map(|b|segment(&b.name)).unwrap_or_else(||format!("#{id}"))),
                        _ => return legacy,
                    };
                    let field_label=control.field.label();
                    if let Some((_,tail))=field_label.split_once(" · ") {
                        return format!("{layer}.{name}.{kind}.{attachment_name}.{}",tail.replace(" · ","."));
                    }
                }
            }
            let curve_prefix = format!("Curve {curve_id} · ");
            format!("{layer}.{name}.{}", label.strip_prefix(&curve_prefix).unwrap_or(&label))
        }
    }
}

/// Source value as evaluated on this phase, and the target's name. Ignore missing or hidden
/// targets rather than accidentally binding a different element after a source edit.
pub fn source_value(doc: &Document, sym: &Symbol, frame: u32, control: Control) -> Option<(String, f32)> {
    if matches!(control.field,Field::Custom{..}) {let c=declared_channel(phase(&sym.timeline,frame)?,control)?;return Some((c.label,c.default));}
    let posed = sym.timeline.posed_instance();
    let tl = posed.as_ref();
    match control.target {
        Target::Bone { layer,.. } | Target::Joint { layer,.. } => {
            let l=tl.layer(layer)?; let arm=l.bone_data_at(frame)?;
            if !l.is_layer_rig_at(frame) {return None;}
            let pose=l.keyframe_at(l.displayed_frame(frame)?)?.pose.clone();
            let address=channel_address(doc,sym,frame,control);
            let name=address.rsplit_once('.').map_or(address.as_str(),|(prefix,_)|prefix).to_owned();
            Some((name,rig_value(arm,&pose,control,l.color)?))
        }
        Target::Element { layer, id: _ } => {
            let el = source_element(doc,sym,frame,control.target)?;
            let l = tl.layer(layer)?;
            let id = el.id;
            let name = if el.name.trim().is_empty() { format!("{} / #{}", l.name,id.0) }
                else if matches!(&el.kind,ElementKind::Symbol{..}) {el.name.clone()}
                else { format!("{} / {}",l.name,el.name) };
            if control.field==Field::ClipFrame { child_movieclip(doc,sym,frame,control.target)?; }
            Some((name, element_value(&el,control.field)?))
        }
        Target::Native { id } => {
            let obj = doc.native_object(id)?;
            let held=obj.held_at(frame.saturating_add(1));
            let obj=held.as_ref();
            match obj.owner {
                NativeOwner::Symbol(owner) if owner == sym.id => {},
                NativeOwner::Layer(layer) if visible_layer(tl,layer) => {
                    let l = tl.layer(layer)?;
                    let shown = l.displayed_frame(frame)?;
                    if obj.keyed && !l.keyframe_at(shown).is_some_and(|k| k.native_ids.contains(&id)) { return None; }
                }
                _ => return None,
            }
            let layer_name=match obj.owner {
                NativeOwner::Layer(id)=>tl.layer(id).map(|l|l.name.clone()).unwrap_or_else(||format!("#layer{}",id.0)),
                NativeOwner::Symbol(_)=>sym.name.clone(),
            };
            let display_name=|file:&craft_nurbs::CurveFile|{
                let name=file.curves.iter().find(|c|c.id==file.root).map(|c|c.name.as_str()).unwrap_or("");
                if name.trim().is_empty(){format!("{layer_name} / #native{id}")}else{format!("{layer_name} / {name}")}
            };
            if let Field::Attachment{target,param}=control.field {
                let time=frame as f32+1.0;
                let (sampled,file)=if param==AttachmentParam::Weight {obj.sampled(time,None)} else {obj.sampled_attachment_base(time,None)}.ok()?;
                if !sampled.visible {return None;}
                return Some((display_name(&file),attachment_value(&sampled,&file,time,target,param)?));
            }
            let (sampled,file) = obj.sampled(frame as f32 + 1.0,None).ok()?;
            if !sampled.visible { return None; }
            Some((display_name(&file),native_value(&sampled,&file,control.field)?))
        }
    }.filter(|(_,v)| v.is_finite())
}

/// Sample a direct child without mutating its definition.
pub fn source_element(doc:&Document,sym:&Symbol,frame:u32,target:Target)->Option<Arc<Element>> {
    let Target::Element {layer,id}=target else{return None};
    let posed=sym.timeline.posed_instance();
    let tl=posed.as_ref();
    if !element_layer(tl,layer){return None;}
    let (_,elements)=crate::evaluate_timeline_layer(doc,tl,layer,frame)?;
    elements.iter().find(|e|e.id==id).cloned()
}
pub fn child_movieclip(doc:&Document,sym:&Symbol,frame:u32,target:Target)->Option<Arc<Element>> {
    let el=source_element(doc,sym,frame,target)?;
    let ElementKind::Symbol {symbol,..}=&el.kind else{return None};
    (doc.symbol(*symbol)?.kind==SymbolKind::MovieClip).then_some(el)
}
/// Placement of a child layer with the current instance's exposed lead-object values.
pub fn child_layer_space(doc: &Document, sym: &Symbol, timing: &MovieClipTiming, frame: u32, layer: LayerId) -> anicraft_geom::Affine {
    sym.timeline.posed_instance().rig_space_scoped(layer, frame, doc.stage.fps, Scope::new(sym, timing, frame))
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
        if self.control.field.holds_value(){return Some(a.value);}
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
    if field.holds_value(){return a;}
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
        Field::Attachment{param:AttachmentParam::Color(_),..}=>pr.color,
        Field::Attachment{param:AttachmentParam::Scale,..}=>pr.scale,
        Field::Attachment{param:AttachmentParam::Position|AttachmentParam::From|AttachmentParam::To|AttachmentParam::Offset|AttachmentParam::U|AttachmentParam::Normal|AttachmentParam::Tangent,..}=>pr.position,
        Field::JointX|Field::JointY|Field::PushAlong|Field::PushNormal=>pr.position,
        Field::RigAngle|Field::JointRotation=>pr.rotation,
        Field::PushScale=>pr.scale,
        Field::Motion(Property::X|Property::Y)=>pr.position,
        Field::Motion(Property::ScaleX|Property::ScaleY)=>pr.scale,
        Field::Motion(Property::Rotation|Property::Skew)=>pr.rotation,
        Field::Motion(p) if p.is_filter()=>pr.filters,
        Field::Motion(p) if p.style().is_some()=>pr.color,
        Field::NativeFillColor(..)|Field::NativeStrokeColor(..)|Field::JointColor(_)|Field::FillComponent(_)|Field::StrokeComponent(_)|Field::NativeCurveOpacity(_)|Field::NativeControl{component:3..=6,..}=>pr.color,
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
        if name!=key.label||!(exposed(key,c)||c.field==Field::ClipFrame){return None;}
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

fn joint_point(arm:&crate::armature::Armature,pose:&crate::armature::Pose,id:ElementId)->Option<anicraft_geom::Vec2>{
    crate::armature::bones_at(arm,&[],pose).iter().find_map(|at|{let b=arm.bone(at.id)?;if b.parent==id{Some(at.head)}else if b.child==id{Some(at.tail)}else{None}})
}
fn push_driver(arm:&crate::armature::Armature,id:ElementId)->Option<crate::armature::BoneId>{
    arm.bones.iter().find(|b|b.parent==id).or_else(||arm.bone_into(id)).map(|b|b.id)
}
fn rig_value(arm:&crate::armature::Armature,pose:&crate::armature::Pose,c:Control,color:Rgba)->Option<f32>{
    match c.target {
        Target::Bone{id,..} if c.field==Field::RigAngle => Some(arm.bone(id)?.allow(pose.angle(id)).to_degrees()),
        Target::Joint{id,..} if arm.contains(id) => Some(match c.field {
            Field::JointColor(i)=>component(arm.joint_color(id).unwrap_or(color),i)?,
            Field::JointShowInClip if arm.bone_into(id).is_none()=>if arm.joint_style(id).is_some_and(|s|s.show_in_clip){1.0}else{0.0},
            Field::JointConstraint=>if arm.joint_pinned(id){1.0}else if arm.joint_stickiness(id).is_some(){2.0}else{0.0},
            Field::JointEffector=>if arm.joint_effector(id).is_some(){-1.0}else{0.0},
            Field::EffectorStrength=>arm.joint_effector(id).map_or(1.0,|e|e.strength),
            Field::JointX=>joint_point(arm,pose,id)?.x, Field::JointY=>joint_point(arm,pose,id)?.y,
            Field::JointRotation=>pose.joint_rotation(arm,id).to_degrees(),
            Field::PushAlong=>pose.pushup(push_driver(arm,id)?).0, Field::PushNormal=>pose.pushup(push_driver(arm,id)?).1, Field::PushScale=>pose.pushup(push_driver(arm,id)?).2,
            _=>return None,
        }), _=>None,
    }
}

/// Positive values identify named host instances. Keep integer IDs exact on float tracks.
pub fn effector_choices(doc:&Document,tl:&Timeline,frame:u32,parent:ElementId)->Vec<(ElementId,String)>{
    let mut result=Vec::new();
    for layer in &tl.layers{
        let shown=crate::evaluate_layer_elements(layer,frame).or_else(||{
            let last=layer.end_frame().checked_sub(1)?;
            (frame>last).then(||crate::evaluate_layer_elements(layer,last)).flatten()
        });
        if let Some((_,els))=shown{
            for el in els.iter(){
                let ElementKind::Symbol{symbol,..}=&el.kind else{continue};
                if el.id!=parent && (1..=16_777_216).contains(&el.id.0) && !el.name.trim().is_empty()
                    && doc.symbol(*symbol).is_some_and(|s|s.kind==SymbolKind::MovieClip){
                    result.push((el.id,format!("{} / {}",layer.name,el.name)));
                }
            }
        }
    }
    result
}

/// Borrowed phase-local evaluation context. It is replaced, not inherited, at nested MovieClips.
#[derive(Clone, Copy)]
pub(crate) struct Scope<'a> { pub(crate) host: Option<(&'a Timeline,LayerId,ElementId,u32,&'a Symbol,&'a [u64])>, key: &'a Keyframe, values: &'a [Override], pub(crate) external: &'a [(ElementId,anicraft_geom::Affine)] }
impl<'a> Scope<'a> {
    pub(crate) fn new(sym: &'a Symbol, timing: &'a MovieClipTiming, frame: u32) -> Option<Self> {
        if timing.puppet_phase != Some(frame) || timing.puppet_values.is_empty() || !ready(sym) { return None; }
        Some(Self { host:None, key: phase(&sym.timeline,frame)?, values: &timing.puppet_values, external:&[] })
    }
    fn values(self, target: Target) -> impl Iterator<Item=(Field,f32)> + 'a {
        self.key.puppet_controls.iter().filter(move |c| c.target == target && c.field!=Field::ClipFrame).filter_map(move |c| {
            let v = self.values.iter().rev().find(|v| v.phase == self.key.label && v.control == *c)?.value;
            c.field.accepts(v).then_some((c.field,v))
        }).chain(self.values.iter().rev().find(|v|v.phase==self.key.label && v.control.target==target && v.control.field==Field::ClipFrame && v.control.field.accepts(v.value)).map(|v|(v.control.field,v.value)))
    }
    pub(crate) fn with_external(self,external:&'a [(ElementId,anicraft_geom::Affine)])->Self{
        Self{external,..self}
    }
    pub(crate) fn drivers(self) -> impl Iterator<Item=(LayerId,ElementId,ElementId)> + 'a {
        self.key.puppet_controls.iter().filter_map(move |c| {
            let Target::Joint{layer,id}=c.target else{return None};
            if c.field!=Field::JointEffector{return None;}
            let (_,v)=self.values(c.target).find(|(f,_)|*f==Field::JointEffector)?;
            (v>=0.0).then_some((layer,id,ElementId(v as u64)))
        })
    }
    pub(crate) fn driver_axes(self,clip:ElementId)->(bool,bool,bool){
        let mut axes=(false,false,false);
        for c in &self.key.puppet_controls{
            if !matches!(c.target,Target::Element{id,..} if id==clip){continue;}
            match c.field{
                Field::Motion(Property::X)=>axes.0=true,
                Field::Motion(Property::Y)=>axes.1=true,
                Field::Motion(Property::Rotation)=>axes.2=true,
                _=>{}
            }
        }
        if axes==(false,false,false){(true,true,true)}else{axes}
    }
    pub(crate) fn hidden(self,tl:&Timeline,clip:ElementId)->bool {
        self.drivers().any(|(layer,joint,_)|tl.layer(layer).and_then(Layer::bone_data)
            .and_then(|arm|arm.joint_effector(joint)).is_some_and(|e|e.clip==clip))
    }
    pub(crate) fn instance_arm(self,layer:&Layer,source:&crate::armature::Armature)->Option<crate::armature::Armature>{
        if source.t_pose{return None;}
        let mut copy=None;
        for id in source.members(){
            let target=Target::Joint{layer:layer.id,id};
            let mut driver=source.joint_effector(id);
            let mut strength=driver.map_or(1.0,|e|e.strength);
            let mut changed=false;
            for (field,v) in self.values(target){
                match field {
                    Field::JointColor(i)=>{
                        let arm=copy.get_or_insert_with(||source.clone());
                        set_component(arm.joint_style_mut(id).color.get_or_insert(layer.color),i,v);
                    }
                    Field::JointShowInClip if source.bone_into(id).is_none()=>{
                        let arm=copy.get_or_insert_with(||source.clone());
                        arm.joint_style_mut(id).show_in_clip=v==1.0;
                    }
                    Field::JointConstraint=>{
                        let arm=copy.get_or_insert_with(||source.clone());
                        arm.set_joint_pin(id,v==1.0);
                        arm.set_joint_sticky(id,(v==2.0).then(||source.joint_stickiness(id).unwrap_or(0.9)));
                    }
                    Field::EffectorStrength=>{strength=v;changed=true;}
                    Field::JointEffector if v>=0.0=>{
                        changed=true;
                        if v==0.0 {driver=None;}
                        else if driver.is_none(){
                            driver=Some(crate::armature::JointEffector{joint:id,clip:ElementId(v as u64),strength,rotation_offset:Some(0.0),editor_only:false});
                        }
                    }
                    _=>{}
                }
            }
            if changed {
                let arm=copy.get_or_insert_with(||source.clone());
                if let Some(mut e)=driver{
                    e.strength=strength;
                    if let Some(old)=arm.joint_effectors.iter_mut().find(|x|x.joint==id){*old=e;}else{arm.joint_effectors.push(e);}
                }else{arm.joint_effectors.retain(|e|e.joint!=id);}
            }
        }
        copy
    }
    pub(crate) fn apply_rig(self,layer:LayerId,arm:&crate::armature::Armature,pose:&mut crate::armature::Pose){
        self.apply_rig_inner(layer,arm,pose,None);
    }
    pub(crate) fn apply_rig_inner(self,layer:LayerId,arm:&crate::armature::Armature,pose:&mut crate::armature::Pose,mut targets:Option<&mut Vec<crate::stable_ik::Target>>){
        if arm.t_pose || !arm.is_layer_rig() || !self.key.puppet_controls.iter().any(|c|matches!(c.target,Target::Bone{layer:l,..}|Target::Joint{layer:l,..} if l==layer)){return;}
        for b in &arm.bones {for (f,v) in self.values(Target::Bone{layer,id:b.id}) {if f==Field::RigAngle {pose.set(b.id,b.allow(v.to_radians()));}}}
        for id in arm.members(){
            for (f,v) in self.values(Target::Joint{layer,id}) {
                match f {
                    Field::JointRotation=>{pose.set_joint_rotation(arm,id,v.to_radians());},
                    Field::PushAlong|Field::PushNormal|Field::PushScale=>if let Some(b)=push_driver(arm,id){let (mut a,mut n,mut s)=pose.pushup(b);match f{Field::PushAlong=>a=v,Field::PushNormal=>n=v,_=>s=v};pose.set_pushup(b,a,n,s);},
                    _=>{},
                }
            }
        }
        for id in arm.members(){
            let values:Vec<_>=self.values(Target::Joint{layer,id}).filter(|(f,_)|matches!(f,Field::JointX|Field::JointY)).collect();
            if values.is_empty(){continue;}
            let Some(mut point)=joint_point(arm,pose,id) else {continue};let current=point;
            for (f,v) in values{match f{Field::JointX=>point.x=v,Field::JointY=>point.y=v,_=>{}}}
            if let Some(list)=targets.as_deref_mut(){list.push((id,point,1.,None));continue;}
            if point==current || arm.joint_pinned(id){continue;}
            if let Some(b)=arm.bone_into(id){if let Some(solved)=crate::armature::solve_effector_target(arm,&[],pose,b.id,b.tail,point,28,true){*pose=solved.pose;}}
            else {for b in arm.bones.iter().filter(|b|b.parent==id){pose.set_slide(b.id,b.allow_slide(pose.slide(b.id)+point-current));}}
        }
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
                    Field::ClipFrame => if let ElementKind::Symbol{playback,..}=&mut el.kind { playback.puppet_phase=Some(value as u32); },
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
            if transform { let m = props.transform(); let m=if position {m} else {el.about_pivot(m)}; if m.is_finite() { el.transform = m; el.record_rotation(props.get(Property::Rotation)); } }
            if !styles.is_empty() { if el.color.style() != ColorStyle::None && !styles.contains(&el.color.style()) { styles.push(el.color.style()); } el.color = props.color_effect(&styles); }
            if let Some(a) = alpha { el.color = el.color.with_alpha(a); }
        }
    }
    pub(crate) fn sample_native(self, obj:&NativeNurbsObject, time:f32, instance:Option<u64>) -> Result<(NativeNurbsObject,craft_nurbs::CurveFile),String> {
        let held=obj.held_at(time.floor() as u32);
        let obj=held.as_ref();
        use AttachmentParam::*;
        let fields:Vec<_> = self.values(Target::Native{id:obj.id}).filter_map(|(field,v)| {
            if let Field::Attachment{target,param}=field { Some((target,param,v)) } else { None }
        }).collect();
        let (mut shown,mut file) = if fields.is_empty() {
            obj.sampled(time,instance)?
        } else {
            let (_,nominal)=obj.sampled_attachment_base(time,instance)?;
            let mut local=obj.clone();
            let mut set=|target:N,channel:C,value:f32| {
                let key=crate::PropertyKey{frame:1,value,ease:crate::Easing::Linear};
                let track=crate::NativeTrack{target,channel,keys:vec![key]};
                if track.validate(&nominal).is_err() { return; }
                if let Some(overrides)=instance.and_then(|id|local.instance_overrides.get_mut(&id)) {
                    overrides.retain(|t|t.target!=target || t.channel!=channel);
                }
                if let Some(t)=local.tracks.iter_mut().find(|t|t.target==target && t.channel==channel) { *t=track; }
                else {local.tracks.push(track);}
            };
            for &(target,param,value) in &fields {
                if let Some(channel)=param.channel(target) { set(target,channel,value); }
            }
            for &(target,param,value) in &fields {
                if param!=Position { continue; }
                let Ok((base,mut range))=att::attachment_domain(&nominal,target) else {continue};
                let Some(curve)=nominal.curve(base) else {continue};
                for &(other,field,v) in &fields {
                    if other==target && matches!(field,From|To) {range[usize::from(field==To)]=f64::from(v);}
                }
                if let Ok([a,b])=att::move_domain(range,value.into(),curve.path.is_periodic()) {
                    set(target,C::AttachmentStart,a as f32);
                    set(target,C::AttachmentEnd,b as f32);
                }
            }
            local.sampled(time,instance).or_else(|_|obj.sampled(time,instance))?
        };
        self.apply_native(&mut shown,&mut file);
        Ok((shown,file))
    }
    pub(crate) fn apply_native(self, obj: &mut NativeNurbsObject, file: &mut craft_nurbs::CurveFile) {
        let mut values: Vec<_> = self.values(Target::Native { id:obj.id }).filter(|(f,_)| native_value(obj,file,*f).is_some()).collect();
        if values.is_empty() { return; }
        values.sort_by_key(|(f,_)|matches!(f,Field::NativeFillEnabled(_)|Field::NativeStrokeEnabled(_)));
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
                Field::NativeFillColor(id,i) | Field::NativeStrokeColor(id,i) => if let Some(c)=file.curves.iter_mut().find(|c|c.id.0==id) {
                    let a=&mut c.curve.appearance;
                    let paint=if matches!(field,Field::NativeFillColor(..)){&mut a.fill}else{&mut a.stroke.paint};
                    if let craft_nurbs::color::Paint::Solid{color,swatch,tint}=paint {
                        let mut rgb=color.to_rgb();
                        if let Some(ch)=rgb.get_mut(i as usize){*ch=v;*color=craft_nurbs::color::Color::rgb(rgb[0],rgb[1],rgb[2]);*swatch=None;*tint=1.0;}
                    }
                },
                Field::NativeClosed(id) => if let Some(c)=file.curves.iter_mut().find(|c|c.id.0==id) { if c.curve.path.is_periodic()!=(v!=0.0) {if let Ok(path)=c.curve.path.clone().with_periodic(v!=0.0){c.curve.path=path;}} },
                Field::NativeFillEnabled(id) | Field::NativeStrokeEnabled(id) => if let Some(c)=file.curves.iter_mut().find(|c|c.id.0==id) {
                    let a=&mut c.curve.appearance;
                    let paint=if matches!(field,Field::NativeFillEnabled(_)){&mut a.fill}else{&mut a.stroke.paint};
                    if v==0.0 {*paint=craft_nurbs::color::Paint::None;} else if paint.is_none(){*paint=craft_nurbs::color::Paint::solid(craft_nurbs::color::Color::WHITE);}
                },
                Field::NativeJoin(id) => if let Some(c)=file.curves.iter_mut().find(|c|c.id.0==id) {c.curve.appearance.stroke.join=match v as u8{1=>craft_nurbs::LineJoin::Round,2=>craft_nurbs::LineJoin::Bevel,_=>craft_nurbs::LineJoin::Miter};},
                Field::NativeCap(id) => if let Some(c)=file.curves.iter_mut().find(|c|c.id.0==id) {c.curve.appearance.stroke.cap=match v as u8{1=>craft_nurbs::LineCap::Round,2=>craft_nurbs::LineCap::Square,_=>craft_nurbs::LineCap::Butt};},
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
