//! MCP object operations for a single headless session. The desktop Host overrides this
//! dispatch with the same object service as Python. Authored reads/writes share Engine code.
use anicraft_engine::{Session, object_api::{self as api, ApiResult, error, param, reference}};
use serde_json::{Value,json};
use std::path::Path;

fn info(s:&Session)->Value {
    let name=s.path.as_deref().and_then(Path::file_name).map(|n|n.to_string_lossy().into_owned()).unwrap_or_else(||"Untitled".into());
    json!({"id":s.object_document_id,"revision":s.revision,"name":name,"path":s.path,"imported":s.imported.as_ref().map(|i|&i.source),"dirty":s.is_dirty(),"active":true,"stage":api::stage(&s.doc.stage),"scene_count":s.doc.scenes.len(),"frame_count":s.doc.frame_count()})
}
fn addressed(s:&Session,p:&Value)->ApiResult<()> {
    if api::id(p)?!=s.object_document_id {return Err(reference("Document is no longer open in this session"));}
    Ok(())
}
pub fn call(s:&mut Session, op:&str,p:&Value)->ApiResult<Value> {
    if !p.is_object(){return Err(param("Expected an object"));}
    let v=match op {
        "documents"=>json!([info(s)]),
        "document.info"=>{addressed(s,p)?;info(s)},
        "document.contents"=>{addressed(s,p)?;api::contents(s)},
        "document.metadata"=>{addressed(s,p)?;api::metadata(s)},
        "document.set_metadata"=>{addressed(s,p)?;api::set_metadata(s,p)?},
        "scene.details"=>{addressed(s,p)?;api::scene_read(s,p)?},
        "layer.details"=>{addressed(s,p)?;api::lower_read(s,p)?},
        "fx.catalog"=>api::fx_catalog(),
        "object.set_properties"=>{
            addressed(s,p)?;
            api::validate_effect_edit(s,p)?;
            s.execute("object_api.set_properties",p).map_err(error)?;
            json!({"revision":s.revision})
        },
        "document.undo"|"document.redo"=>{
            addressed(s,p)?;api::check_revision(s,p)?;
            s.execute(if op=="document.undo"{"edit.undo"}else{"edit.redo"},&json!({})).map_err(error)?;
            json!({"revision":s.revision})
        },
        "documents.new"|"documents.open"|"documents.new_from_template"=>{
            let cmd=match op{"documents.new"=>"file.new","documents.open"=>"file.open",_=>"file.new_from_template"};
            s.execute(cmd,p).map_err(error)?;info(s)
        },
        "document.activate"=>{addressed(s,p)?;Value::Null},
        "document.close"=>{addressed(s,p)?;return Err(error("Headless has one session; use documents.new (confirmation required for dirty work) or close the MCP connection"));},
        "document.save"=>{
            addressed(s,p)?;
            let explicit=p.get("path").is_some_and(|v|!v.is_null());
            let path=if explicit{api::output_path(p)?}else{s.path.clone().ok_or_else(||param("Untitled document: supply a save path"))?};
            anicraft_engine::access::check(&path,anicraft_engine::access::Access::Write).map_err(error)?;
            let params=if explicit&&!s.path.as_deref().is_some_and(|old|api::same_file(old,&path)){json!({"path":path,"confirm":p["overwrite"]==json!(true)})}else{json!({})};
            s.execute("file.save",&params).map_err(error)?
        },
        "document.save_copy"=>{
            addressed(s,p)?;let path=api::output_path(p)?;
            if s.path.as_deref().is_some_and(|old|api::same_file(old,&path)){return Err(error("Destination belongs to the open document"));}
            api::save_copy(s,&path,p["overwrite"]==json!(true))?
        },
        "document.save_as_template"=>{
            addressed(s,p)?;let folder=Path::new(api::text(p,"folder")?);
            let path=anicraft_engine::cmds_template::template_path(folder,api::text(p,"category")?,api::text(p,"name")?).map_err(error)?;
            anicraft_engine::access::check(&path,anicraft_engine::access::Access::Write).map_err(error)?;
            if s.path.as_deref().is_some_and(|old|api::same_file(old,&path)){return Err(error("Destination belongs to the open document"));}
            api::save_template(s,folder,p)?
        },
        "templates"=>{
            let folder=p.get("folder").filter(|v|!v.is_null()).map(|v|v.as_str().ok_or_else(||param("folder must be text"))).transpose()?.map(Path::new);
            if let Some(folder)=folder {anicraft_engine::access::check(folder,anicraft_engine::access::Access::Read).map_err(error)?;}
            api::templates(folder)
        },
        "ui"=>return Err(error("Desktop UI is unavailable in headless mode; use anicraft_document for the current playhead and selection")),
        _=>return Err(param(format!("Unknown object API operation: {op}"))),
    };Ok(v)
}
