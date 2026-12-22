use crate::{Document, Symbol, ElementKind, Property, Channel, FilterParam, FilterProp, puppet::{self, Control, Field, Target}};
#[derive(Clone)]
pub struct Row { pub control:Control, pub address:String, pub name:String, pub default:f32, pub value:Option<f32>, pub key:bool, pub animated:bool, pub choices:Vec<(u32,String)> }
impl Row { pub fn shown(&self)->f32 { self.value.unwrap_or(self.default) } pub fn typed(&self,v:f32)->serde_json::Value { match self.control.field { Field::Custom{kind:3,..}=>self.choices.iter().find(|(n,_)|*n as f32==v).map(|(_,s)|serde_json::json!(s)).unwrap_or(serde_json::Value::Null), Field::NativeClosed(_)|Field::NativeFillEnabled(_)|Field::NativeStrokeEnabled(_)|Field::Custom{kind:4,..}|Field::JointShowInClip=>serde_json::json!(v!=0.0), _=>serde_json::json!(v) } } }
pub fn group(field:Field)->Option<(String,Vec<Field>,Option<Vec<f32>>)> {
    use Property as P;use Field as F;
    let motion=|a:&[Property]|a.iter().copied().map(F::Motion).collect::<Vec<_>>();
    Some(match field{
        F::Motion(P::X|P::Y)=>("Position".into(),motion(&[P::X,P::Y]),None),
        F::Motion(P::ScaleX|P::ScaleY)=>("Scale".into(),motion(&[P::ScaleX,P::ScaleY]),None),
        F::Motion(P::TintRed|P::TintGreen|P::TintBlue)=>("Tint color".into(),motion(&[P::TintRed,P::TintGreen,P::TintBlue]),Some(vec![255.0;3])),
        F::Motion(P::RedMultiplier|P::GreenMultiplier|P::BlueMultiplier|P::AlphaMultiplier)=>("Color multipliers".into(),motion(&P::ADVANCED[..4]),None),
        F::Motion(P::RedOffset|P::GreenOffset|P::BlueOffset|P::AlphaOffset)=>("Color offsets".into(),motion(&P::ADVANCED[4..]),None),
        F::Custom{id,kind:2,..}=>("Color".into(),(0..4).map(|component|F::Custom{id,kind:2,component}).collect(),Some(vec![1.0;4])),
        F::JointColor(_)=>("Joint color".into(),(0..4).map(F::JointColor).collect(),Some(vec![1.0;4])),
        F::FillComponent(_)=>("Fill color".into(),(0..4).map(F::FillComponent).collect(),Some(vec![1.0;4])),
        F::StrokeComponent(_)=>("Stroke color".into(),(0..4).map(F::StrokeComponent).collect(),Some(vec![1.0;4])),
        F::Attachment{target,param:puppet::AttachmentParam::Color(_)}=>{
            let fields:Vec<_>=(0..4).map(|i|F::Attachment{target,param:puppet::AttachmentParam::Color(i)}).collect();
            (format!("{} · Color",fields[0].label().trim_end_matches(" · R")),fields,Some(vec![1.0;4]))
        }
        F::NativeFillColor(curve,_) => (format!("Curve {curve} · Fill color"),(0..3).map(|i|F::NativeFillColor(curve,i)).collect(),Some(vec![1.0;3])),
        F::NativeStrokeColor(curve,_) => (format!("Curve {curve} · Stroke color"),(0..3).map(|i|F::NativeStrokeColor(curve,i)).collect(),Some(vec![1.0;3])),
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
pub fn normalized(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect()
}

/// `#shape3` is an element ID, not an ordinal. Never select the first of ambiguous layers.
pub fn target(doc: &Document, sym: &Symbol, frame: u32, address: &str) -> Result<(Target, bool, String), String> {
    let mut parts = address.splitn(3, '.');
    let (Some(layer_name), Some(object), Some(property)) = (parts.next(), parts.next(), parts.next()) else {
        return Err("Expected Layer.#shapeID.Property".into());
    };
    let mut layers = sym.timeline.layers.iter().filter(|l| normalized(&l.name) == normalized(layer_name));
    let layer = layers.next().ok_or_else(|| format!("Unknown layer: {layer_name}"))?;
    if layers.next().is_some() { return Err(format!("Ambiguous layer: {layer_name}")); }
    let object = normalized(object);
    let selector = object.strip_prefix('#').ok_or("Object must use #ID, #shapeID or #clipID")?;
    let (digits, expected) = if let Some(s) = selector.strip_prefix("shape") { (s, Some(true)) }
        else if let Some(s) = selector.strip_prefix("clip") { (s, Some(false)) } else { (selector, None) };
    let id: u64 = digits.parse().map_err(|_| "Invalid object ID")?;
    let target = Target::Element { layer: layer.id, id: crate::ElementId(id) };
    let el = puppet::source_element(doc, sym, frame, target).ok_or("Object is not visible on this phase")?;
    let shape = matches!(&el.kind, ElementKind::Shape(_));
    if expected == Some(true) && !shape || expected == Some(false) && puppet::child_movieclip(doc, sym, frame, target).is_none() {
        return Err("Object type does not match address".into());
    }
    Ok((target, shape, normalized(property)))
}

#[derive(Debug, PartialEq, Eq)]
pub enum Kind { Float, Rgb, Rgba, Vec2 }
impl Kind {
    pub fn parse(s: &str) -> Result<Self, String> { match s.to_ascii_lowercase().as_str() {
        "float" | "int" | "enum" | "bool" | "clip" => Ok(Self::Float), "rgb" => Ok(Self::Rgb), "rgba" | "color" => Ok(Self::Rgba), "vec2" => Ok(Self::Vec2),
        _ => Err(format!("Unsupported widget type: {s}")),
    } }
}

pub fn fields(rows: &[Row], target: Target, shape: bool, property: &str, kind: Kind) -> Result<(Vec<Row>, Option<Vec<f32>>), String> {
    // On a raw shape the visible fill is the colour requested by the sample's Tint Color.
    // On an actual tinted clip Tint Color still means the three real Tint channels.
    let property = if shape && property == "tintcolor" { "fillcolor" } else { property };
    if kind == Kind::Float {
        let mut matches = rows.iter().filter(|r| r.control.target == target && normalized(&r.control.field.label()) == property);
        let row = matches.next().ok_or("Property is not exposed on this phase")?;
        if matches.next().is_some() { return Err("Ambiguous property".into()); }
        return Ok((vec![row.clone()], None));
    }
    for row in rows.iter().filter(|r| r.control.target == target) {
        let Some((name, mut fields, mut color)) = group(row.control.field) else { continue };
        if normalized(&name) != property { continue; }
        match kind {
            Kind::Rgb if color.is_some() && fields.len() >= 3 => { fields.truncate(3); if let Some(max) = &mut color { max.truncate(3); } }
            Kind::Rgba if color.is_some() && fields.len() == 4 => {}
            Kind::Vec2 if color.is_none() && fields.len() == 2 => {}
            _ => return Err("Widget type does not match property components".into()),
        }
        let found: Option<Vec<Row>> = fields.iter().map(|field| rows.iter().find(|r| r.control == (Control { target, field: *field })).cloned()).collect();
        return found.map(|r| (r, color)).ok_or_else(|| "Not all requested components are exposed on this phase".into());
    }
    Err("Property is not exposed on this phase".into())
}

// Both Python's serialized Control ID and the advertised readable address resolve
// exclusively against the exposed rows of this phase.
pub fn addressed_fields(doc: &Document, sym: &Symbol, frame: u32, rows: &[Row], address: &str, kind: Kind) -> Result<(Vec<Row>, Option<Vec<f32>>), String> {
    // A leading # denotes a phase-local declared channel, not a layer selector.
    if address.trim().starts_with('#') {
        let address = address.trim();
        let mut exact = rows.iter().filter(|r| matches!(r.control.field, Field::Custom { .. }) && r.address == address);
        if let Some(row) = exact.next() {
            if exact.next().is_some() { return Err(format!("Ambiguous Puppet channel: {address}")); }
            if kind == Kind::Float { return Ok((vec![row.clone()], None)); }
        }
        let base = address.split('.').next().unwrap_or(address);
        let mut components: Vec<_> = rows.iter().filter(|r| matches!(r.control.field, Field::Custom { kind: 2, .. }) && r.address.rsplit_once('.').is_some_and(|(prefix, _)| prefix == base)).cloned().collect();
        components.sort_by_key(|r| match r.control.field { Field::Custom { component, .. } => component, _ => 0 });
        if components.len() == 4 && matches!(kind, Kind::Rgb | Kind::Rgba) {
            if kind == Kind::Rgb { components.truncate(3); }
            let n = components.len();
            return Ok((components, Some(vec![1.0; n])));
        }
        let name = base.trim_start_matches('#');
        let phase = puppet::phase(&sym.timeline, frame).ok_or("No active Puppet phase")?;
        if puppet::declared_channels(phase).iter().any(|c| c.name == name) {
            return Err(format!("Puppet channel {address}: incompatible widget type or unavailable component"));
        }
        let raw = serde_json::from_str::<serde_json::Value>(&phase.description).ok();
        if raw.as_ref().and_then(|v| v.get("channels")).and_then(|v| v.as_array()).is_some_and(|items| items.iter().any(|v| v.get("name").and_then(|v| v.as_str()) == Some(name))) {
            return Err(format!("Invalid declaration of Puppet channel {address}: check type, default, limits and values"));
        }
        return Err(format!("Puppet channel {address} is not declared in this phase's channels array"));
    }
    if address.trim_start().starts_with('{') {
        let control: Control = serde_json::from_str(address).map_err(|_| "Invalid channel ID")?;
        let row = rows.iter().find(|r| r.control == control).ok_or("Channel is not exposed on this phase")?;
        if kind == Kind::Float { return Ok((vec![row.clone()], None)); }
        let (label, _, _) = group(control.field).ok_or("Channel has no compound property")?;
        return fields(rows, control.target, false, &normalized(&label), kind);
    }
    let mut matched = rows.iter().filter(|r| !r.address.is_empty() && (normalized(&r.address) == normalized(address) || normalized(&puppet::legacy_channel_address(sym, r.control)) == normalized(address) || normalized(&puppet::previous_channel_address(doc,sym,frame,r.control)) == normalized(address) || normalized(&puppet::r285_channel_address(doc,sym,frame,r.control)) == normalized(address)));
    if let Some(row) = matched.next() {
        if matched.next().is_some() { return Err("Ambiguous channel address".into()); }
        if kind == Kind::Float { return Ok((vec![row.clone()], None)); }
        let (label, _, _) = group(row.control.field).ok_or("Channel has no compound property")?;
        return fields(rows, row.control.target, false, &normalized(&label), kind);
    }
    // Compound native and numeric-layer addresses use the same prefix as scalar channels.
    if kind != Kind::Float {
        let mut found = None;
        for row in rows {
            let Some((label, _, _)) = group(row.control.field) else { continue };
            let legacy = puppet::legacy_channel_address(sym, row.control);
            let scalar = &row.address;
            let field_label = row.control.field.label();
            let (short_field, short_label) = match row.control.field {
                Field::NativeFillColor(curve,_) | Field::NativeStrokeColor(curve,_) | Field::NativeControl { curve, .. } => {
                    let prefix = format!("Curve {curve} · ");
                    (field_label.strip_prefix(&prefix).unwrap_or(&field_label), label.strip_prefix(&prefix).unwrap_or(&label))
                }
                Field::Attachment { .. } => (field_label.rsplit(" · ").next().unwrap_or(&field_label), "Color"),
                _ => (field_label.as_str(), label.as_str()),
            };
            let named_match = scalar.strip_suffix(short_field).is_some_and(|p| normalized(&format!("{p}{short_label}")) == normalized(address));
            let old_named = puppet::r285_channel_address(doc,sym,frame,row.control);
            let old_match = old_named.strip_suffix(short_field).is_some_and(|p| normalized(&format!("{p}{short_label}")) == normalized(address));
            if !named_match && !old_match && !legacy.strip_suffix(&field_label).is_some_and(|p| normalized(&format!("{p}{label}")) == normalized(address)) { continue; }
            if found.as_ref().is_some_and(|(t, l)| *t != row.control.target || l != &label) { return Err("Ambiguous compound address".into()); }
            found = Some((row.control.target, label));
        }
        if let Some((t, property)) = found {
            return fields(rows, t, false, &normalized(&property), kind);
        }
    }
    let (target, shape, property) = target(doc, sym, frame, address)?;
    fields(rows, target, shape, &property, kind)
}

