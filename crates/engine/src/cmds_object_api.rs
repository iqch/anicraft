//! Explicit authored-data edits for the embedded object API. No implicit playhead,
//! selection, stage-space conversion or auto-key. Session::execute owns history.
use crate::{CommandSpec, EngineError, Result, Session};
use anicraft_doc::{ColorEffect, Element, ElementKind, Keyframe, Layer, LayerId, LayerKind, MaskMode, MotionBlur, OutsideFrameMode, Paint, Rgba, Stroke, MAX_FRAME, MAX_GROUP_DEPTH, MAX_LAYER_HEIGHT, validate_layer_fx};
use anicraft_geom::{Affine, Vec2};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

pub fn specs() -> Vec<CommandSpec> {
    vec![CommandSpec { id: "object_api.set_properties", label: "Set Authored Properties", menu: "", shortcut: None, params: "{scene, layer?, revision, target:scene|layer|keyframe|object|effect, fx?, package?, start?, path?, changes:{...}} explicit authored data; revision-guarded", mutates: true, run: edit }]
}
fn param(s: impl Into<String>) -> EngineError { EngineError::Param(s.into()) }
fn state(s: impl Into<String>) -> EngineError { EngineError::State(s.into()) }
fn typed<T: serde::de::DeserializeOwned>(v: &Value, key: &str) -> Result<T> {
    serde_json::from_value(v.clone()).map_err(|e| param(format!("{key}: {e}")))
}
fn uint(p: &Value, key: &str) -> Result<u64> { p[key].as_u64().ok_or_else(|| param(format!("{key} must be an unsigned integer"))) }
fn number(v: &Value, key: &str, min: f32, max: f32) -> Result<f32> {
    let n = v.as_f64().ok_or_else(|| param(format!("{key} must be a number")))?;
    if n < f64::from(min) || n > f64::from(max) || !n.is_finite() { return Err(param(format!("{key} outside [{min}, {max}]"))); }
    Ok(n as f32)
}
fn string(v: &Value, key: &str, max: usize) -> Result<String> {
    let s = v.as_str().ok_or_else(|| param(format!("{key} must be text")))?;
    if s.chars().count() > max { return Err(param(format!("{key} is too long"))); }
    Ok(s.to_owned())
}
fn rgba(v: &Value, key: &str) -> Result<Rgba> {
    v.as_str().and_then(Rgba::parse_hex).ok_or_else(|| param(format!("{key} must be #RRGGBB or #RRGGBBAA")))
}
fn readonly(key: &str) -> EngineError { param(format!("Property {key} is not writable through this API")) }

#[derive(Deserialize)]
struct ChildAddress { layer: u64, start: u32, id: u64 }
#[derive(Deserialize)]
struct ObjectAddress { id: u64, #[serde(default)] children: Vec<ChildAddress> }
fn element_mut(elements: &mut [Arc<Element>], id: u64) -> Result<&mut Element> {
    let mut matches = elements.iter_mut().filter(|e| e.id.0 == id);
    let first = matches.next().ok_or_else(|| state("Object no longer exists"))?;
    if matches.next().is_some() { return Err(state("Ambiguous object ID")); }
    Ok(Arc::make_mut(first))
}
fn key_mut(layer: &mut Layer, start: u32) -> Result<&mut Keyframe> {
    let index = layer.keyframe_starting_at(start).ok_or_else(|| state("Keyframe no longer exists"))?;
    layer.keyframe_mut(index).ok_or_else(|| state("Keyframe no longer exists"))
}
fn descendant<'a>(e: &'a mut Element, path: &[ChildAddress]) -> Result<&'a mut Element> {
    let Some((part, rest)) = path.split_first() else { return Ok(e); };
    let ElementKind::Group { members } = &mut e.kind else { return Err(state("Object is not a group")); };
    let layer_id = LayerId(part.layer);
    if members.locked_by_folder(layer_id) { return Err(state("Group member folder is locked")); }
    let l = members.layer_mut(layer_id).ok_or_else(|| state("Group member layer no longer exists"))?;
    if l.locked { return Err(state("Group member layer is locked")); }
    let k = key_mut(l, part.start)?;
    descendant(element_mut(&mut k.elements, part.id)?, rest)
}
fn patch_layer(l: &mut Layer, changes: &serde_json::Map<String, Value>) -> Result<()> {
    for (key, v) in changes {
        match key.as_str() {
            "name" => { let n = string(v,key,256)?; if n.trim().is_empty() { return Err(param("Layer name must not be empty")); } l.name = n; },
            "description" => l.description = string(v,key,65536)?,
            "visible" => l.visible = typed(v,key)?, "locked" => l.locked = typed(v,key)?,
            "outline" => l.outline = typed(v,key)?, "onion" => l.onion = typed(v,key)?,
            "color" => l.color = rgba(v,key)?.with_alpha(1.0),
            "height" => { let n: u8 = typed(v,key)?; if !(1..=MAX_LAYER_HEIGHT).contains(&n) { return Err(param("height must be 1..3 rows")); } l.height_rows = n; },
            "opacity" => l.opacity = number(v,key,0.0,1.0)?,
            "volume" => l.volume = number(v,key,0.0,1.0)?, "muted" => l.muted = typed(v,key)?,
            "depth" => l.depth = number(v,key,-1_000_000.0,1_000_000.0)?, "attached" => l.attached = typed(v,key)?,
            "pre_visibility" => l.pre_visibility = OutsideFrameMode::from_key(&string(v,key,32)?).ok_or_else(|| param("Expected off, hold or continue"))?,
            "post_visibility" => l.post_visibility = OutsideFrameMode::from_key(&string(v,key,32)?).ok_or_else(|| param("Expected off, hold or continue"))?,
            "mask_mode" if l.kind == LayerKind::Mask => l.mask_mode = MaskMode::from_key(&string(v,key,32)?).ok_or_else(|| param("Invalid mask mode"))?,
            "motion_blur" => { let b: MotionBlur = typed(v,key)?; if !b.valid() || (b.enabled && !matches!(l.kind,LayerKind::Normal|LayerKind::Armature|LayerKind::Folder)) { return Err(param("Invalid motion blur for this layer")); } l.motion_blur = b; },
            "fx_stack" => { let stack: Vec<anicraft_doc::LayerFx> = typed(v,key)?; validate_layer_fx(&stack).map_err(param)?; crate::object_api::validate_automation_stack(&l.fx_stack,&stack).map_err(|e|param(e.to_string()))?; l.fx_stack = stack; },
            _ => return Err(readonly(key)),
        }
    }
    Ok(())
}
fn patch_scene(scene: &mut anicraft_doc::Scene, changes: &serde_json::Map<String, Value>) -> Result<()> {
    for (key, v) in changes {
        match key.as_str() {
            "name" => { let n = string(v,key,256)?; if n.trim().is_empty() { return Err(param("Scene name must not be empty")); } scene.name = n; },
            "description" => scene.description = string(v,key,65536)?,
            "duration_frames" => { let n: u32 = typed(v,key)?; if n > MAX_FRAME { return Err(param("Scene duration exceeds frame limit")); } scene.duration_frames = n; },
            "guides" => { let guides: Vec<anicraft_doc::Guide> = typed(v,key)?; if guides.len() > anicraft_doc::MAX_GUIDES || guides.iter().any(|g| !g.at.is_finite() || g.at.abs() > anicraft_doc::GUIDE_REACH) { return Err(param("Invalid scene guides")); } scene.guides = guides; },
            "motion_blur" | "fx_stack" => return Err(param("Scenes have no independent motion blur or FX stack in this document model; edit layers or folders")),
            _ => return Err(readonly(key)),
        }
    }
    Ok(())
}
fn patch_effect(layer: &mut Layer, p: &Value, changes: &serde_json::Map<String, Value>) -> Result<()> {
    let id = uint(p,"fx")?;
    let package = p["package"].as_str().ok_or_else(|| param("FX package required"))?;
    let mut stack = layer.fx_stack.clone();
    let effect = stack.iter_mut().find(|fx| fx.instance_id == id && fx.package == package).ok_or_else(|| state("FX instance no longer exists"))?;
    for (key, v) in changes {
        match key.as_str() {
            "enabled" => effect.enabled = typed(v,key)?,
            "parameters" => {
                let values = v.as_object().ok_or_else(|| param("FX parameters must be an object"))?;
                crate::object_api::validate_effect_parameters(effect,values).map_err(|e|param(e.to_string()))?;
                for (name, value) in values {
                    if package == anicraft_doc::COMPOSECRAFT_FX_PACKAGE && name != anicraft_doc::COMPOSECRAFT_CONTEXT_PARAM { return Err(readonly(name)); }
                    effect.parameters.insert(name.clone(), value.clone());
                }
            },
            _ => return Err(readonly(key)),
        }
    }
    validate_layer_fx(&stack).map_err(param)?;
    layer.fx_stack = stack;
    Ok(())
}
fn patch_key(l: &mut Layer, start: u32, changes: &serde_json::Map<String, Value>) -> Result<()> {
    let index = l.keyframe_starting_at(start).ok_or_else(|| state("Keyframe no longer exists"))?;
    let limit = l.keyframes.get(index+1).map_or(MAX_FRAME+1, |k| k.start);
    let k = l.keyframe_mut(index).ok_or_else(|| state("Keyframe no longer exists"))?;
    for (key,v) in changes {
        match key.as_str() {
            "label" => k.label = string(v,key,256)?,
            "description" => k.description = string(v,key,65536)?,
            "python_source" => { let text = string(v,key,4*1024*1024)?; if text.len()>4*1024*1024 || text.contains('\0') { return Err(param("Invalid frame Python source")); } k.python_source=text; },
            "tween_orient" => k.tween.as_mut().ok_or_else(||state("Keyframe has no classic/shape tween"))?.orient=typed(v,key)?,
            "tween_keep_area" => k.tween.as_mut().ok_or_else(||state("Keyframe has no classic/shape tween"))?.keep_area=typed(v,key)?,
            "tween_easing" => {
                let easing = crate::params::opt_easing(&json!({"easing":v}),"easing")?.ok_or_else(||param("easing is required"))?;
                k.tween.as_mut().ok_or_else(||state("Keyframe has no classic/shape tween"))?.easing=easing;
            },
            "duration" => { let n: u32 = typed(v,key)?; if n == 0 || n > limit.saturating_sub(start) { return Err(param("Duration would overlap the next key or exceed the frame limit")); } if n != k.duration && (k.tween.is_some() || k.motion.is_some() || k.sound.is_some() || k.script.is_some() || !k.hints.is_empty()) { return Err(param("Use timeline commands to resize a key with tween, sound, script or hints")); } k.duration = n; },
            _ => return Err(readonly(key)),
        }
    }
    Ok(())
}
fn patch_object(e: &mut Element, changes: &serde_json::Map<String, Value>) -> Result<()> {
    // Raw merged shapes need the normal merge tools for geometry/paint changes.
    let raw = matches!(&e.kind,ElementKind::Shape(s) if s.merge);
    if changes.contains_key("color") && changes.contains_key("alpha") { return Err(param("Set either color or alpha, not both in one call")); }
    if let Some(v)=changes.get("text_properties") {
        let fields=v.as_object().ok_or_else(||param("text_properties must be an object"))?;
        for key in fields.keys() {
            if !matches!(key.as_str(),"text"|"font"|"size"|"bold"|"italic"|"color"|"letter_spacing"|"shift"|"underline"|"url"|"align"|"indent"|"left_margin"|"right_margin"|"line_spacing"|"width"|"runs"|"paragraphs") { return Err(readonly(key)); }
        }
        crate::cmds_text::edit_authored_text(e,v)?;
    }
    for (key,v) in changes {
        match key.as_str() {
            "text_properties" => {},
            "name" => e.name = string(v,key,256)?,
            "transform" if !raw => { let m: Affine = typed(v,key)?; if !m.is_finite() || m.m.iter().any(|x| x.abs()>1_000_000.0) { return Err(param("Invalid transform")); } e.transform=m; },
            "color" => { let c: ColorEffect = typed(v,key)?; if c != c.sanitized() { return Err(param("Color effect outside valid range")); } e.color=c; },
            "alpha" => e.color=e.color.with_alpha(number(v,key,0.0,1.0)?),
            "fill_color" if !raw => { let ElementKind::Shape(sh) = &mut e.kind else { return Err(readonly(key)); }; sh.fill=if v.is_null() { None } else { Some(Paint::Solid(rgba(v,key)?)) }; },
            "stroke_color" if !raw => { let ElementKind::Shape(sh) = &mut e.kind else { return Err(readonly(key)); }; if v.is_null() { sh.stroke=None; } else { let c=rgba(v,key)?; sh.stroke.get_or_insert_with(|| Stroke::new(c,1.0)).color=c; } },
            "stroke_width" if !raw => { let ElementKind::Shape(sh) = &mut e.kind else { return Err(readonly(key)); }; let st=sh.stroke.as_mut().ok_or_else(|| param("Shape has no stroke"))?; st.width=number(v,key,0.0,10_000.0)?; },
            "loop_mode" => { let ElementKind::Symbol { loop_mode,.. }=&mut e.kind else { return Err(readonly(key)); }; *loop_mode=typed(v,key)?; },
            "first_frame" => { let ElementKind::Symbol { first_frame,.. }=&mut e.kind else { return Err(readonly(key)); }; let n:u32=typed(v,key)?; if n>MAX_FRAME { return Err(param("Frame exceeds limit")); } *first_frame=n; },
            "playback" => { let ElementKind::Symbol { playback,.. }=&mut e.kind else { return Err(readonly(key)); }; let timing:anicraft_doc::MovieClipTiming=typed(v,key)?; if !timing.valid() { return Err(param("Invalid playback timing")); } *playback=timing; },
            "pivot" => { let p:Option<Vec2>=typed(v,key)?; if p.is_some_and(|p| !p.is_finite() || p.x.abs()>anicraft_doc::MAX_PIVOT || p.y.abs()>anicraft_doc::MAX_PIVOT) || !e.set_pivot(p) { return Err(param("Invalid or unsupported pivot")); } },
            _ => return Err(readonly(key)),
        }
    }
    Ok(())
}
fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    crate::object_api::check_revision(s,p).map_err(|e|state(e.to_string()))?;
    if s.in_gesture() || !s.editing.is_empty() || s.live_cut().is_some() || s.floating.is_some() { return Err(state("Finish the current gesture, floating selection or symbol/group editing first")); }
    let scene=usize::try_from(uint(p,"scene")?).map_err(|_| param("Scene index overflows"))?;
    if scene>=s.doc.scenes.len() { return Err(state("Scene no longer exists")); }
    let target=p["target"].as_str().ok_or_else(|| param("target required"))?;
    let changes=p["changes"].as_object().ok_or_else(|| param("changes must be an object"))?;
    if target == "scene" {
        patch_scene(Arc::make_mut(&mut s.doc.scenes[scene]), changes)?;
        return Ok(json!({"updated":true}));
    }
    let id=LayerId(uint(p,"layer")?);
    let mut changed_name: Option<(anicraft_doc::ElementId, String)> = None;
    let tl=s.doc.timeline_mut(scene);
    if tl.locked_by_folder(id) { return Err(state("Parent folder is locked")); }
    let l=tl.layer_mut(id).ok_or_else(|| state("Layer no longer exists"))?;
    if target=="layer" { patch_layer(l,changes)?; }
    else if target=="effect" { patch_effect(l,p,changes)?; }
    else {
        if l.locked { return Err(state("Layer is locked")); }
        let start=u32::try_from(uint(p,"start")?).map_err(|_| param("Frame overflows"))?;
        if target=="keyframe" { patch_key(l,start,changes)?; }
        else if target=="object" {
            let addr:ObjectAddress=typed(&p["path"],"path")?;
            if addr.children.len()>MAX_GROUP_DEPTH { return Err(param("Object path too deep")); }
            let k=key_mut(l,start)?;
            let e=descendant(element_mut(&mut k.elements,addr.id)?, &addr.children)?;
            patch_object(e,changes)?;
            if changes.contains_key("name") { changed_name = Some((e.id, e.name.clone())); }
        } else { return Err(param("Unknown target")); }
    }
    if let Some((id, name)) = changed_name { s.doc.set_element_name(id, &name); }
    Ok(json!({"updated":true}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use anicraft_doc::Document;
    #[test]
    fn authored_edit_is_atomic_and_undoable() {
        let mut s=Session::new(Document::default());
        let id=s.timeline().layers[0].id.0;
        let p=|rev,changes| json!({"scene":0,"layer":id,"revision":rev,"target":"layer","changes":changes});
        let original=s.doc.clone();
        assert!(s.execute("object_api.set_properties",&p(s.revision,json!({"name":"New","opacity":2}))).is_err());
        assert_eq!(s.doc,original);
        let rev=s.revision;
        s.execute("object_api.set_properties",&p(rev,json!({"name":"New","opacity":0.5}))).unwrap();
        assert_eq!(s.doc.scenes[0].timeline.layers[0].name,"New");
        assert!(s.execute("object_api.set_properties",&p(rev,json!({"name":"Stale"}))).is_err());
        s.undo().unwrap();
        assert_eq!(s.doc,original);
    }
    #[test]
    fn scene_and_fx_edits_are_undoable_and_instance_scoped() {
        let mut s = Session::new(Document::default());
        let id = s.timeline().layers[0].id.0;
        let original = s.doc.clone();
        let rev = s.revision;
        s.execute("object_api.set_properties", &json!({"scene":0,"revision":rev,"target":"scene","changes":{"name":"API Scene","duration_frames":30}})).unwrap();
        assert_eq!(s.doc.scenes[0].name,"API Scene");
        assert_eq!(s.doc.scenes[0].duration_frames,30);
        s.undo().unwrap();
        assert_eq!(s.doc,original);
        let package = anicraft_doc::COMPOSECRAFT_FX_PACKAGE;
        let rev = s.revision;
        s.execute("object_api.set_properties", &json!({"scene":0,"layer":id,"revision":rev,"target":"layer","changes":{"fx_stack":[{"instance_id":1,"package":package,"enabled":false,"parameters":{"script":{"graph":[]},"context":{"x":1}}},{"instance_id":2,"package":package,"enabled":false,"parameters":{"context":{"x":2}}}]}})).unwrap();
        let before = s.doc.clone();
        let rev = s.revision;
        let params = |changes| json!({"scene":0,"layer":id,"revision":rev,"target":"effect","fx":1,"package":package,"changes":changes});
        assert!(s.execute("object_api.set_properties", &params(json!({"enabled":true,"parameters":{"context":{"time":1}}}))).is_err());
        assert_eq!(s.doc,before);
        s.execute("object_api.set_properties", &params(json!({"parameters":{"context":{"x":3}}}))).unwrap();
        let stack = &s.timeline().layers[0].fx_stack;
        assert_eq!(stack[0].parameters["script"],json!({"graph":[]}));
        assert_eq!(stack[0].parameters["context"],json!({"x":3}));
        assert_eq!(stack[1].parameters["context"],json!({"x":2}));
        s.undo().unwrap();
        assert_eq!(s.doc,before);
    }
    #[test]
    fn authored_name_is_shared_but_other_properties_are_keyed() {
        let mut s=Session::new(Document::default());
        let id=s.timeline().layers[0].id.0;
        s.execute("draw.rect",&json!({"x":0,"y":0,"w":20,"h":20,"object":true,"fill":"#ff0000"})).unwrap();
        s.execute("timeline.insert_keyframe",&json!({"layer":id,"frame":3})).unwrap();
        let e=s.timeline().layers[0].keyframes[0].elements[0].id.0;
        let p=json!({"scene":0,"layer":id,"revision":s.revision,"target":"object","start":3,"path":{"id":e},"changes":{"name":"PersistentClip","alpha":0.4}});
        // F6 may allocate a distinct ID; take the actual second key's ID.
        let mut p=p; p["path"]["id"]=json!(s.timeline().layers[0].keyframes[1].elements[0].id.0);
        s.execute("object_api.set_properties",&p).unwrap();
        assert_eq!(s.timeline().layers[0].keyframes[0].elements[0].name,"PersistentClip");
        assert_eq!(s.timeline().layers[0].keyframes[1].elements[0].name,"PersistentClip");
        assert_ne!(s.timeline().layers[0].keyframes[0].elements[0].color, s.timeline().layers[0].keyframes[1].elements[0].color,
            "alpha is still a per-keyframe property");
    }
}
