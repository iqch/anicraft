//! Transport-independent authored-object reads, file copies and FX schema validation.
use crate::{Session, doc::{Document, Element, ElementKind, Layer, LayerId, LayerKind, Scene, Stage, Timeline, references::apply_scene_overrides}, format, cmds_template, sequence_eval::SequenceResolver};
use serde_json::{Value, json};
use std::{collections::HashMap, path::{Path, PathBuf}};

#[derive(Debug)]
pub enum ApiError { Value(String), Reference(String), Runtime(String) }
impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self { Self::Value(s) | Self::Reference(s) | Self::Runtime(s) => f.write_str(s) }
    }
}
impl std::error::Error for ApiError {}
pub type ApiResult<T> = Result<T, ApiError>;
pub fn error(message: impl ToString) -> ApiError { ApiError::Runtime(message.to_string()) }
pub fn param(message: impl ToString) -> ApiError { ApiError::Value(message.to_string()) }
pub fn reference(message: impl ToString) -> ApiError { ApiError::Reference(message.to_string()) }
pub fn text<'a>(p: &'a Value, name: &str) -> ApiResult<&'a str> {
    p.get(name).and_then(Value::as_str).filter(|s| !s.trim().is_empty()).ok_or_else(|| param(format!("{name} must be nonempty text")))
}
pub fn id(p: &Value) -> ApiResult<u64> {
    p.get("document").and_then(Value::as_u64).ok_or_else(|| param("document id required"))
}

pub fn stage(s: &Stage) -> Value {
    json!({"width":s.width,"height":s.height,"fps":s.fps,"background":s.background.to_hex_alpha()})
}

pub fn normalized(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| {
        path.parent().and_then(|p| p.canonicalize().ok()).and_then(|p| path.file_name().map(|n| p.join(n))).unwrap_or_else(|| path.to_path_buf())
    })
}
pub fn same_file(a: &Path, b: &Path) -> bool { normalized(a) == normalized(b) }
pub fn output_path(p: &Value) -> ApiResult<PathBuf> {
    let path = PathBuf::from(text(p, "path")?);
    if !path.extension().is_some_and(|x| x.eq_ignore_ascii_case("anicraft")) { return Err(param("Expected an .anicraft file")); }
    let path = std::path::absolute(path).map_err(error)?;
    crate::access::check(&path, crate::access::Access::Write).map_err(error)?;
    Ok(path)
}

pub fn copy_document(s: &Session) -> ApiResult<Document> {
    let mut d = s.doc.clone();
    for link in d.references.symbol_libraries.iter_mut().chain(d.references.scenes.iter_mut()) {
        let path = crate::reference_symbols::resolve_path(s.path.as_deref(), &link.path).map_err(error)?;
        link.path = std::path::absolute(path).map_err(error)?.to_str().ok_or_else(|| error("Reference path is not Unicode"))?.to_owned();
    }
    Ok(d)
}

pub fn layer_params(l: &Layer) -> Value {
    json!({"id":l.id.0,"name":l.name,"description":l.description,"kind":format!("{:?}",l.kind).to_lowercase(),"parent_id":l.parent.map(|x|x.0),"rig_parent_id":l.rig_parent.map(|x|x.0),"visible":l.visible,"locked":l.locked,"outline":l.outline,"color":l.color.to_hex_alpha(),"onion":l.onion,"height":l.height_rows,"depth":l.depth,"attached":l.attached,"volume":l.volume,"muted":l.muted,"mask_mode":l.mask_mode,"opacity":l.opacity,"pre_visibility":l.pre_visibility,"post_visibility":l.post_visibility,"motion_blur":l.motion_blur,"fx_stack":l.fx_stack,"depth_keys":l.depth_keys,"rig_keys":l.keyframes.iter().filter(|k|k.skeleton().is_some()).map(|k|k.start).collect::<Vec<_>>(),"armature":l.armature,"layer_rig":l.layer_rig,"video":l.video,"keyframe_count":l.keyframes.len(),"frame_count":l.end_frame()})
}
pub fn tree_with_keys(t: &Timeline, include_keys: bool) -> Value {
    // Parent IDs describe folders AND masks/guides. Keep every layer and its original order.
    // Sanitized documents keep the parents above their descendants. Invalid forward/missing parents
    // are treated as roots, preventing cycles and avoiding silently losing rows.
    let mut children: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
    let mut seen: HashMap<LayerId, usize> = HashMap::new();
    for (index, l) in t.layers.iter().enumerate() {
        let parent = l.parent.and_then(|p| seen.get(&p).copied());
        children.entry(parent).or_default().push(index);
        seen.insert(l.id, index);
    }
    fn nodes(t: &Timeline, children: &HashMap<Option<usize>, Vec<usize>>, parent: Option<usize>, include_keys: bool) -> Vec<Value> {
        children.get(&parent).into_iter().flatten().map(|&index| {
            let l = &t.layers[index];
            let mut v = json!({"group":l.kind == LayerKind::Folder,"parameters":layer_params(l),"children":nodes(t, children, Some(index), include_keys)});
            if include_keys { v["keyframes"] = json!(l.keyframes); }
            v
        }).collect()
    }
    json!(nodes(t,&children,None,include_keys))
}
pub fn scene_params(s: &Scene, st: &Stage) -> Value {
    json!({"name":s.name,"description":s.description,"duration_frames":s.duration_frames,"frame_count":s.frame_count(),"stage":stage(st),"guides":s.guides})
}
pub fn scene_value(s: &Scene, st: &Stage, index: usize, reference: Option<&Value>) -> Value {
    json!({"name":s.name,"index":index,"reference":reference,"read_only":reference.is_some(),"available":true,"parameters":scene_params(s,st),"timeline":tree_with_keys(s.resolved_timeline.as_ref().unwrap_or(&s.timeline),reference.is_some())})
}
pub fn contents(s: &Session) -> Value {
    let mut scenes: Vec<_> = s.doc.scenes.iter().enumerate().map(|(i, sc)| scene_value(sc,&s.doc.stage,i,None)).collect();
    let mut refs = Vec::new();
    let mut resolver = SequenceResolver::default();
    for (kind, links) in [("symbols", &s.doc.references.symbol_libraries), ("scenes", &s.doc.references.scenes)] {
        for link in links {
            let mut reference = json!({"kind":kind,"namespace":link.namespace,"path":link.path,"enabled":link.enabled,"parameters":{"symbols":link.symbols,"scenes":link.scenes,"folders":link.folders,"symbol_entries":link.symbol_entries,"refresh_revision":link.refresh_revision}});
            let identity = json!({"kind":kind,"namespace":link.namespace});
            let mut external = Vec::new();
            match resolver.source(s.path.as_deref(), &link.path) {
                Ok(doc) => {
                    reference["available"] = json!(true);
                    reference["error"] = Value::Null;
                    if kind == "scenes" {
                        for (i, sc) in doc.scenes.iter().enumerate() {
                            let mut sc = sc.as_ref().clone();
                            apply_scene_overrides(&mut sc.timeline,&s.doc.references,&link.namespace,&sc.name);
                            external.push(scene_value(&sc,&doc.stage,i,Some(&identity)));
                        }
                    }
                }
                Err(e) => {
                    reference["available"] = json!(false);
                    reference["error"] = json!(e);
                    if kind == "scenes" {
                        for name in &link.scenes {
                            external.push(json!({"name":name,"index":null,"read_only":true,"available":false,"reference":identity,"parameters":null,"timeline":null}));
                        }
                    }
                }
            }
            scenes.extend(external.iter().cloned());
            reference["scenes"] = json!(external);
            refs.push(reference);
        }
    }
    json!({"scenes":scenes,"references":refs,"revision":s.revision})
}

pub fn check_revision(s: &Session, p: &Value) -> ApiResult<()> {
    if p.get("reference").is_some_and(|v| !v.is_null()) || p["read_only"] == json!(true) { return Err(reference("Referenced data is read-only; use document.contents")); }
    if p["revision"].as_u64() != Some(s.revision) { return Err(reference("Stale object handle; enumerate document.scenes again")); }
    Ok(())
}
pub fn scene_read(s: &Session, p: &Value) -> ApiResult<Value> {
    check_revision(s,p)?;
    let scene = p["scene"].as_u64().and_then(|x|usize::try_from(x).ok()).and_then(|x|s.doc.scenes.get(x)).ok_or_else(||reference("Scene no longer exists"))?;
    Ok(scene_params(scene, &s.doc.stage))
}
pub fn fx_catalog() -> Value {
    use crate::fx_catalog::ParamKind;
    let (packages, errors) = crate::fx_catalog::scan();
    let mut items: Vec<_> = packages.iter().map(|p| json!({"package":p.manifest.id,"name":p.manifest.name,"parameters":p.manifest.parameters.iter().map(|d| json!({"name":d.name,"type":match d.kind { ParamKind::Float=>"float",ParamKind::Color=>"color",ParamKind::Texture=>"texture",ParamKind::Enum=>"enum",ParamKind::Spline=>"spline" },"default":d.default,"options":d.options})).collect::<Vec<_>>() })).collect();
    items.push(json!({"package":crate::doc::COMPOSECRAFT_FX_PACKAGE,"name":"ComposeCraft","parameters":[{"name":"context","type":"json_object","default":{},"options":[]}]}));
    // Discovery is based only on application-configured package directories.
    // Avoid exporting their absolute diagnostic filenames through agent calls.
    let errors=if crate::access::active(){errors.iter().map(|_|"FX package discovery error; inspect the application catalogue".to_owned()).collect()}else{errors};
    json!({"packages":items,"errors":errors})
}
pub fn lower_read(s: &Session, p: &Value) -> ApiResult<Value> {
    check_revision(s,p)?;
    let scene = p["scene"].as_u64().and_then(|x|usize::try_from(x).ok()).and_then(|x|s.doc.scenes.get(x)).ok_or_else(||reference("Scene no longer exists"))?;
    let layer = LayerId(p["layer"].as_u64().ok_or_else(||param("layer id required"))?);
    let l = scene.resolved_timeline.as_ref().unwrap_or(&scene.timeline).layer(layer).ok_or_else(||reference("Layer no longer exists"))?;
    if let Some(start) = p.get("start") {
        let start = start.as_u64().and_then(|x|u32::try_from(x).ok()).ok_or_else(||param("start must be an unsigned frame"))?;
        let key = l.keyframe_starting_at(start).and_then(|i|l.keyframes.get(i)).ok_or_else(||reference("Keyframe no longer exists"))?;
        if let Some(path) = p.get("path") {
            fn find(elements: &[std::sync::Arc<Element>], id: u64) -> ApiResult<&Element> {
                let mut matches = elements.iter().filter(|e|e.id.0==id);
                let found = matches.next().ok_or_else(||reference("Object no longer exists"))?;
                if matches.next().is_some() { return Err(reference("Ambiguous object ID")); }
                Ok(found.as_ref())
            }
            let mut e=find(&key.elements,path["id"].as_u64().ok_or_else(||param("Object ID required"))?)?;
            let empty = Vec::new();
            let parts = match path.get("children") { None => &empty, Some(v) => v.as_array().ok_or_else(||param("Object children path must be an array"))? };
            if parts.len()>crate::doc::MAX_GROUP_DEPTH { return Err(param("Object path too deep")); }
            for part in parts {
                let ElementKind::Group { members } = &e.kind else { return Err(reference("Parent is no longer a group")); };
                let layer=LayerId(part["layer"].as_u64().ok_or_else(||param("Group layer ID required"))?);
                let layer=members.layer(layer).ok_or_else(||reference("Group layer no longer exists"))?;
                let start=part["start"].as_u64().and_then(|x|u32::try_from(x).ok()).ok_or_else(||param("Group frame required"))?;
                let key=layer.keyframe_starting_at(start).and_then(|i|layer.keyframes.get(i)).ok_or_else(||reference("Group keyframe no longer exists"))?;
                e=find(&key.elements,part["id"].as_u64().ok_or_else(||param("Group object ID required"))?)?;
            }
            return serde_json::to_value(e).map_err(error);
        }
        return serde_json::to_value(key).map_err(error);
    }
    let mut v = json!({"parameters":layer_params(l)});
    if p["keys"] == json!(true) { v["keyframes"] = serde_json::to_value(&l.keyframes).map_err(error)?; }
    Ok(v)
}
pub fn templates(folder: Option<&Path>) -> Value {
    let builtin: Vec<Value> = crate::doc::templates::TEMPLATES.iter().map(|t| {
        let d = (t.build)();
        json!({"id":t.id,"kind":"builtin","name":t.name,"category":t.category,"description":t.description,"stage":stage(&d.stage),"frames":d.frame_count(),"path":null})
    }).collect();
    let user: Vec<Value> = folder.map(|dir| cmds_template::user_templates(dir).into_iter().map(|t| {
        json!({"id":t.path,"kind":"user","name":t.name,"category":t.category,"path":t.path,"thumbnail":t.thumbnail})
    }).collect()).unwrap_or_default();
    json!({"builtin":builtin,"user":user})
}
// `scan` only reads installed application manifests, not paths supplied by an agent.
// Texture values themselves are checked against the automation read roots.
pub fn validate_effect_parameters(fx: &crate::doc::LayerFx, values: &serde_json::Map<String, Value>) -> ApiResult<()> {
    use crate::fx_catalog::ParamKind;
    if fx.package == crate::doc::COMPOSECRAFT_FX_PACKAGE {
        for (name, value) in values {
            if name != crate::doc::COMPOSECRAFT_CONTEXT_PARAM { return Err(param("Only Context can be edited on ComposeCraft FX")); }
            crate::doc::validate_composecraft_context(value).map_err(param)?;
        }
        return Ok(());
    }
    let (packages, _) = crate::fx_catalog::scan();
    let manifest = packages.iter().find(|item| item.manifest.id == fx.package).map(|item| &item.manifest);
    for (name, value) in values {
        let Some(manifest) = manifest else {
            if !fx.parameters.contains_key(name) { return Err(param(format!("Missing FX package; unknown parameter {name}"))); }
            if crate::access::active() && fx.parameters.get(name) != Some(value) { return Err(param("Cannot validate a changed parameter of a missing FX package during automation")); }
            continue;
        };
        let d = manifest.parameters.iter().find(|d| &d.name == name).ok_or_else(||param(format!("Unknown FX parameter {name}")))?;
        let valid = match d.kind {
            ParamKind::Float => value.as_f64().is_some_and(|n| (n as f32).is_finite()),
            ParamKind::Color => value.as_array().is_some_and(|v| v.len()==4 && v.iter().all(|n| n.as_f64().is_some_and(|n| (0.0..=1.0).contains(&n)))),
            ParamKind::Texture => value.is_null() || value.is_string(),
            ParamKind::Enum => value.as_str().is_some_and(|v|d.options.iter().any(|o|o==v)),
            ParamKind::Spline => crate::doc::fx_curve::FxCurve::parse(value).is_some(),
        };
        if !valid { return Err(param(format!("Invalid FX parameter {name}"))); }
        if matches!(d.kind, ParamKind::Texture) && let Some(path) = value.as_str().filter(|s| !s.is_empty() && !s.strip_prefix("bitmap:").is_some_and(|id| id.parse::<u64>().is_ok())) {
            crate::access::check(Path::new(path), crate::access::Access::Read).map_err(error)?;
        }
    }
    Ok(())
}

pub fn save_copy(s: &Session, path: &Path, overwrite: bool) -> ApiResult<Value> {
    crate::access::check(path, crate::access::Access::Write).map_err(error)?;
    if crate::vfs::exists(path) && !overwrite { return Err(error("Copy destination exists; pass overwrite explicitly")); }
    let d = copy_document(s)?;
    format::save(&d, path).map_err(error)?;
    Ok(json!({"saved":path}))
}

pub fn save_template(s: &Session, folder: &Path, p: &Value) -> ApiResult<Value> {
    let name = text(p,"name")?;
    let category = text(p,"category")?;
    let path = cmds_template::template_path(folder,category,name).map_err(error)?;
    crate::access::check(&path,crate::access::Access::Write).map_err(error)?;
    let mut copy = Session::new(copy_document(s)?);
    let v = copy.execute("file.save_as_template", &json!({"folder":folder,"name":name,"category":category,"confirm":p["overwrite"].as_bool().unwrap_or(false)})).map_err(error)?;
    Ok(json!({"kind":"user","id":v["path"],"name":name.trim(),"category":category.trim(),"path":v["path"],"thumbnail":v["thumbnail"]}))
}

pub fn validate_effect_edit(s: &Session, p: &Value) -> ApiResult<()> {
    if p["target"] != "effect" { return Ok(()); }
    let Some(values) = p["changes"].get("parameters") else { return Ok(()); };
    let values = values.as_object().ok_or_else(||param("FX parameters must be an object"))?;
    check_revision(s,p)?;
    let scene = p["scene"].as_u64().and_then(|x|usize::try_from(x).ok()).and_then(|x|s.doc.scenes.get(x)).ok_or_else(||reference("Scene no longer exists"))?;
    let id=LayerId(p["layer"].as_u64().ok_or_else(||param("Layer ID required"))?);
    let fx_id=p["fx"].as_u64().ok_or_else(||param("FX ID required"))?;
    let package=p["package"].as_str().ok_or_else(||param("FX package required"))?;
    let fx=scene.timeline.layer(id).and_then(|l|l.fx_stack.iter().find(|fx|fx.instance_id==fx_id && fx.package==package)).ok_or_else(||reference("FX instance no longer exists"))?;
    validate_effect_parameters(fx,values)
}

/// Raw stack edits through agent commands cannot sidestep the individual-effect checks.
/// Native GUI and trusted embedded Python retain their existing full-stack semantics.
pub fn validate_automation_stack(old: &[crate::doc::LayerFx], new: &[crate::doc::LayerFx]) -> ApiResult<()> {
    if !crate::access::active() { return Ok(()); }
    for fx in new {
        let prior=old.iter().find(|v|v.instance_id==fx.instance_id && v.package==fx.package);
        if fx.package==crate::doc::COMPOSECRAFT_FX_PACKAGE {
            if fx.parameters.get("script")!=prior.and_then(|p|p.parameters.get("script")) {
                return Err(param("Agents can set ComposeCraft Context, not replace embedded graphs"));
            }
        }
        let mut values=serde_json::Map::new();
        for (name,value) in &fx.parameters {
            if prior.and_then(|p|p.parameters.get(name))!=Some(value) {
                values.insert(name.clone(),value.clone());
            }
        }
        if !values.is_empty() {
            let empty=crate::doc::LayerFx{instance_id:fx.instance_id,package:fx.package.clone(),enabled:false,parameters:Default::default()};
            validate_effect_parameters(prior.unwrap_or(&empty),&values)?;
        }
    }
    Ok(())
}

/// Same undo-aware metadata primitive as the embedded Python API.
pub fn metadata(s:&Session)->Value { json!({"revision":s.revision,"value":if s.doc.user_metadata.is_null(){json!({})}else{s.doc.user_metadata.clone()}}) }
pub fn set_metadata(s:&mut Session,p:&Value)->ApiResult<Value> {
    check_revision(s,p)?;
    if s.in_gesture() || !s.editing.is_empty() || s.live_cut().is_some() || s.floating.is_some() { return Err(error("Finish the current edit first")); }
    let value=p.get("value").ok_or_else(||param("value is required"))?;
    if value.to_string().len()>8*1024*1024 {return Err(param("Metadata too large"));}
    s.set_user_metadata(value.clone());
    Ok(metadata(s))
}

#[cfg(test)]
mod extended_scene_read_tests {
    use super::*;
    use crate::doc::{LayerFx, SceneExtension, SceneSource};
    use std::sync::Arc;

    #[test]
    fn document_contents_and_layer_read_preserve_inherited_fx() {
        let mut doc = Document::default();
        let inherited_id = doc.timeline(0).layers[0].id;
        doc.timeline_mut(0).layer_mut(inherited_id).unwrap().fx_stack.push(LayerFx {
            instance_id: 712, package: crate::doc::COMPOSECRAFT_FX_PACKAGE.into(),
            enabled: true, parameters: Default::default(),
        });
        let mut extension = Scene::new("Derived");
        extension.extension = Some(SceneExtension {
            source: SceneSource::Local { scene: 0 }, insertions: Vec::new(), overrides: Vec::new(), usd_views: Vec::new() });
        doc.scenes.push(Arc::new(extension));
        doc.rebuild_scene_extensions();
        let session = Session::new(doc);
        let overview = contents(&session);
        assert_eq!(overview["scenes"][1]["timeline"][0]["parameters"]["id"], inherited_id.0);
        assert_eq!(overview["scenes"][1]["timeline"][0]["parameters"]["fx_stack"][0]["instance_id"], 712);
        assert_eq!(overview["scenes"][1]["timeline"][0]["parameters"]["fx_stack"][0]["enabled"], true);
        let read = lower_read(&session, &json!({"scene": 1, "layer": inherited_id.0, "revision": session.revision})).unwrap();
        assert_eq!(read["parameters"]["fx_stack"][0]["instance_id"], 712);
        assert!(session.doc.scenes[1].timeline.layers.is_empty());
    }
}
