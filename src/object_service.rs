//! GUI-thread object operations shared by embedded Python and live MCP.
use crate::{app::App, tabs};
use anicraft_engine::{Session, object_api::{self, ApiResult, error, param, reference, text, id, stage, same_file, output_path}};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
fn session(app: &App, id: u64) -> ApiResult<&Session> {
    tabs::session_by_id(app, id).ok_or_else(|| reference(format!("Document {id} is no longer open")))
}
fn ready(app: &App) -> ApiResult<()> {
    if tabs::api_ready(app) { Ok(()) } else { Err(error("Finish the open dialog, export, close operation or FX editor first")) }
}
fn command_error(app: &App, command: &str) -> anicraft_engine::object_api::ApiError {
    error(app.status.as_ref().filter(|s| s.error).map(|s| s.text.clone()).unwrap_or_else(|| format!("{command} did not complete")))
}

fn tab_info(t: &tabs::TabInfo) -> Value {
    json!({"id":t.id,"name":t.name,"path":t.path,"imported":t.imported,"dirty":t.dirty,"active":t.active})
}
fn document_info(app: &App, id: u64) -> ApiResult<Value> {
    let s = session(app, id)?;
    let t = tabs::infos(app).into_iter().find(|t| t.id == id).ok_or_else(|| reference("Document is no longer open"))?;
    let mut v = tab_info(&t);
    v["revision"] = json!(s.revision);
    v["stage"] = stage(&s.doc.stage);
    v["scene_count"] = json!(s.doc.scenes.len());
    v["frame_count"] = json!(s.doc.frame_count());
    Ok(v)
}

// Existing GUI path: duplicate opens select the existing tab, new files use a new tab.
fn open_document(app: &mut App, command: &str, params: Value) -> ApiResult<Value> {
    ready(app)?;
    anicraft_engine::access::check_params(command,&params,app.s.path.as_deref()).map_err(error)?;
    if let Some(index) = tabs::already_open(app, command, &params) {
        if !tabs::activate(app, index) { return Err(command_error(app, command)); }
        app.start = None;
        return Ok(app.s.info());
    }
    app.perform(command, params).ok_or_else(|| command_error(app, command))
}
fn activate(app: &mut App, id: u64) -> ApiResult<()> {
    session(app, id)?;
    ready(app)?;
    if !tabs::activate_id(app, id) { return Err(command_error(app, "activate document")); }
    app.start = None;
    Ok(())
}

fn prevent_open_overwrite(app: &App, path: &Path, except: Option<u64>) -> ApiResult<()> {
    if tabs::infos(app).iter().any(|t| Some(t.id) != except && t.path.as_deref().is_some_and(|x| same_file(x,path))) {
        return Err(error("Destination belongs to an open document"));
    }
    Ok(())
}
fn save(app: &mut App, doc_id: u64, p: &Value) -> ApiResult<Value> {
    ready(app)?;
    let s = session(app, doc_id)?;
    let explicit = p.get("path").is_some_and(|v| !v.is_null());
    let path = if explicit { output_path(p)? } else { s.path.clone().ok_or_else(|| param("Untitled document: supply a save path"))? };
    anicraft_engine::access::check(&path,anicraft_engine::access::Access::Write).map_err(error)?;
    prevent_open_overwrite(app, &path, Some(doc_id))?;
    let old = app.tabs.active_id();
    activate(app, doc_id)?;
    let params = if explicit && !app.s.path.as_deref().is_some_and(|old_path| same_file(old_path, &path)) { json!({"path":path,"confirm":p["overwrite"].as_bool().unwrap_or(false)}) } else { json!({}) };
    let result = app.perform_here("file.save", params).ok_or_else(|| command_error(app, "file.save"));
    // The document addressed by the handle is saved even when it was parked. Restore the previous tab.
    if old != doc_id && !tabs::activate_id(app, old) { return Err(error("Save finished or failed; could not restore the previously active tab")); }
    result
}


fn save_copy(app: &mut App, doc_id: u64, p: &Value) -> ApiResult<Value> {
    ready(app)?;
    crate::ink::flush(app);
    let path = output_path(p)?;
    prevent_open_overwrite(app,&path,None)?;
    object_api::save_copy(session(app,doc_id)?,&path,p["overwrite"]==json!(true))
}
fn save_template(app: &mut App, doc_id: u64, p: &Value) -> ApiResult<Value> {
    ready(app)?;
    crate::ink::flush(app);
    let folder = match p.get("folder") { Some(v) if !v.is_null()=>PathBuf::from(text(p,"folder")?), _=>crate::templates::folder(app).ok_or_else(||error("No template folder configured"))? };
    let path = anicraft_engine::cmds_template::template_path(&folder,text(p,"category")?,text(p,"name")?).map_err(error)?;
    anicraft_engine::access::check(&path,anicraft_engine::access::Access::Write).map_err(error)?;
    prevent_open_overwrite(app,&path,None)?;
    let v=object_api::save_template(session(app,doc_id)?,&folder,p)?;
    anicraft_engine::access::unconfined(||crate::templates::announce(app,"file.save_as_template",&v));
    Ok(v)
}
// Local handles carry a document revision. A scene index/key start alone is not identity.
fn checked_session<'a>(app: &'a App, p: &Value) -> ApiResult<&'a Session> {
    let s = session(app, id(p)?)?;
    object_api::check_revision(s,p)?;
    Ok(s)
}

fn lower_write(app: &mut App, p: &Value) -> ApiResult<Value> {
    ready(app)?;
    checked_session(app,p)?;
    let doc_id=id(p)?;
    let old=app.tabs.active_id();
    activate(app,doc_id)?;
    let result = (|| {
        crate::ink::flush(app);
        checked_session(app,p)?;
        if app.playing || app.text_edit.is_some() || app.pen.is_some() || app.s.in_gesture() || !app.s.editing.is_empty() { return Err(error("Stop playback and finish the current edit first")); }
        object_api::validate_effect_edit(&app.s,p)?;
        app.perform_here("object_api.set_properties",p.clone()).ok_or_else(||command_error(app,"object_api.set_properties"))?;
        Ok(json!({"revision":app.s.revision}))
    })();
    if old != doc_id && !tabs::activate_id(app,old) { return Err(error("Could not restore the previous active tab after editing")); }
    result
}
fn ui_state(app: &App) -> Value {
    let active = tabs::api_infos(app).iter().find(|t| t.active).map(|t| t.id);
    let (zoom,pan,frame,frames,name,namespace,selection) = if let Some(r) = &app.reference_scene {
        (r.zoom,r.pan,r.frame,r.document.scenes.get(r.scene_index).map_or(1, |s| s.frame_count()),Some(r.scene.clone()),Some(r.namespace.clone()),Vec::new())
    } else {
        (app.view.zoom,app.view.pan,app.s.frame,app.s.frame_count(),app.s.doc.scenes.get(app.s.scene).map(|s| s.name.clone()),None,app.s.picked_layers().iter().map(|x| x.0).collect::<Vec<_>>())
    };
    json!({"active_document":active,"viewport":{"zoom":zoom,"pan":[pan.x,pan.y],"reference_namespace":namespace},"timeline":{"frame":frame,"frame_count":frames,"scene":name,"reference_namespace":namespace,"selected_layer_ids":selection,"scroll":app.tl_scroll,"cell_width":app.tl_cell_w,"vertical_scroll":app.tl_vscroll}})
}


// Resolve the selection against the authored exposure, not an interpolated render copy.
fn ui_selection(app: &App) -> Value {
    let Some(tab) = tabs::api_infos(app).into_iter().find(|t| t.active) else { return json!([]); };
    if app.reference_scene.is_some() { return json!([]); }
    let s = &app.s;
    let timeline = s.timeline();
    let tree = object_api::tree_with_keys(timeline, false);
    fn node(tree: &Value, id: u64) -> Option<&Value> {
        for row in tree.as_array()? {
            if row["parameters"]["id"].as_u64() == Some(id) { return Some(row); }
            if let Some(found) = node(&row["children"], id) { return Some(found); }
        }
        None
    }
    let mut rows = Vec::new();
    for (layer_id, element_id) in s.selection.iter() {
        let Some(layer) = timeline.layer(layer_id) else { continue; };
        let Some(frame) = layer.displayed_frame(s.frame) else { continue; };
        let Some(key) = layer.keyframe_at(frame) else { continue; };
        let Some(element) = key.elements.iter().find(|e| e.id == element_id) else { continue; };
        let local = s.editing.is_empty() && s.doc.scenes.get(s.scene)
            .and_then(|scene| scene.timeline.layer(layer_id))
            .and_then(|l| l.keyframe_at(frame))
            .is_some_and(|k| k.start == key.start && k.elements.iter().any(|e| e.id == element_id));
        let Some(layer_node) = node(&tree, layer_id.0) else { continue; };
        let mut layer_node = layer_node.clone();
        if !local { layer_node["keyframes"] = json!(layer.keyframes); }
        rows.push(json!({"document":tab.id,"revision":s.revision,"scene":s.scene,
            "live":local,"layer":layer_node,
            "key":key,"element":element}));
    }
    json!(rows)
}

pub(crate) fn call(app: &mut App, operation: &str, p: &Value) -> ApiResult<Value> {
    if !p.is_object() { return Err(param("Expected an object")); }
        let v = match operation {
            "documents" => json!(tabs::api_infos(app).iter().map(|t| {
                let mut v = tab_info(t);
                v["revision"] = json!(session(app,t.id).ok().map(|s|s.revision));
                v
            }).collect::<Vec<_>>()),
            "document.info" => document_info(app,id(p)?)?,
            "document.contents" => object_api::contents(session(app,id(p)?)?),
            "document.metadata" => object_api::metadata(session(app,id(p)?)?),
            "layer.details" => object_api::lower_read(checked_session(app,p)?,p)?,
            "scene.details" => object_api::scene_read(checked_session(app,p)?,p)?,
            "fx.catalog" => object_api::fx_catalog(),
            "object.set_properties" => lower_write(app,p)?,
            "document.save" => save(app,id(p)?,p)?,
            "document.save_copy" => save_copy(app,id(p)?,p)?,
            "document.save_as_template" => save_template(app,id(p)?,p)?,
            "document.activate" => { activate(app,id(p)?)?; Value::Null },
            "document.close" => { let id=id(p)?; session(app,id)?; if !tabs::api_close_clean(app,id) { return Err(error("Document is dirty or GUI is busy; save it or close it in the UI")); } Value::Null },
            "documents.new" | "documents.open" | "documents.new_from_template" => {
                let command = match operation { "documents.new"=>"file.new", "documents.open"=>"file.open", _=>"file.new_from_template" };
                open_document(app,command,p.clone())?;
                document_info(app,app.tabs.active_id())?
            },
            "document.undo" | "document.redo" | "document.set_metadata" => {
                ready(app)?;
                let doc_id=id(p)?;
                checked_session(app,p)?;
                let old=app.tabs.active_id();
                activate(app,doc_id)?;
                let command=if operation=="document.undo" {"edit.undo"} else {"edit.redo"};
                let result=(|| {
                    crate::ink::flush(app);
                    checked_session(app,p)?;
                    if app.playing || app.text_edit.is_some() || app.pen.is_some() || app.s.in_gesture() { return Err(error("Finish the current edit first")); }
                    if operation=="document.set_metadata" {return object_api::set_metadata(&mut app.s,p);}
                    app.perform_here(command,json!({})).ok_or_else(||command_error(app,command))?;
                    Ok(json!({"revision":app.s.revision}))
                })();
                if old!=doc_id && !tabs::activate_id(app,old) { return Err(error("Could not restore the previous active tab")); }
                result?
            },
            "templates" => {
                let folder = if let Some(v)=p.get("folder").filter(|v|!v.is_null()) {
                    let folder=PathBuf::from(v.as_str().ok_or_else(||param("folder must be text"))?);
                    anicraft_engine::access::check(&folder,anicraft_engine::access::Access::Read).map_err(error)?;
                    Some(folder)
                } else if anicraft_engine::access::active() { None } else { crate::templates::folder(app) };
                object_api::templates(folder.as_deref())
            },
            "ui" => ui_state(app),
            "ui.selection" => ui_selection(app),
            _ => return Err(param(format!("Unknown object API operation: {operation}"))),
        };
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn addressed_edits_restore_active_tab_and_stale_handles_fail() {
        let ctx=egui::Context::default();
        let mut app=App::with_context(&ctx,Session::default(),Some(std::path::PathBuf::from("unused.png")));
        let a=call(&mut app,"documents.new",&json!({})).unwrap()["id"].as_u64().unwrap();
        let b=call(&mut app,"documents.new",&json!({})).unwrap()["id"].as_u64().unwrap();
        assert_ne!(a,b);
        let data=call(&mut app,"document.contents",&json!({"document":a})).unwrap();
        let layer=data["scenes"][0]["timeline"][0]["parameters"]["id"].as_u64().unwrap();
        let p=json!({"document":a,"revision":data["revision"],"scene":0,"layer":layer,"target":"layer","changes":{"name":"MCP A"}});
        let new=call(&mut app,"object.set_properties",&p).unwrap();
        assert_eq!(app.tabs.active_id(),b);
        assert_eq!(session(&app,a).unwrap().doc.scenes[0].timeline.layers[0].name,"MCP A");
        assert!(call(&mut app,"object.set_properties",&p).is_err());
        assert!(call(&mut app,"document.close",&json!({"document":a})).is_err());
        call(&mut app,"document.undo",&json!({"document":a,"revision":new["revision"]})).unwrap();
        assert_eq!(app.tabs.active_id(),b);
        assert_ne!(session(&app,a).unwrap().doc.scenes[0].timeline.layers[0].name,"MCP A");
    }
}
