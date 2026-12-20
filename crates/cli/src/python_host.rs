//! Headless adapter for the shared Python object model and engine session.
use anicraft_engine::{Session, object_api::ApiError, doc::puppet_auto};
use pyo3::{prelude::*, exceptions::{PyRuntimeError, PyValueError, PyReferenceError}, types::{PyModule, PyDict}};
use serde_json::{Value,json};
use std::{ffi::CString, path::Path};
scoped_tls_hkt::scoped_thread_local!(static mut SESSION: Session);
fn with_session<T>(f: impl FnOnce(&mut Session)->PyResult<T>)->PyResult<T>{
    if puppet_auto::render_document().is_some() { return Err(PyRuntimeError::new_err("Live session unavailable during render evaluation")); }
    if !SESSION.is_set(){return Err(PyRuntimeError::new_err("No headless session in this callback"));}
    SESSION.with(f)
}
fn parse(s:&str)->PyResult<Value>{serde_json::from_str(s).map_err(|e|PyValueError::new_err(e.to_string()))}
fn api_error(e:ApiError)->PyErr{match e{ApiError::Value(s)=>PyValueError::new_err(s),ApiError::Reference(s)=>PyReferenceError::new_err(s),ApiError::Runtime(s)=>PyRuntimeError::new_err(s)}}
#[pyfunction]
fn _object_api(operation:String,params:String)->PyResult<String>{
    let p=parse(&params)?;
    if let Some(doc) = puppet_auto::render_document() {
        if !matches!(operation.as_str(), "documents" | "document.info" | "document.contents" | "document.metadata" | "scene.details" | "layer.details" | "fx.catalog") {
            return Err(PyRuntimeError::new_err("Authored document mutations are unavailable during render evaluation"));
        }
        let id = doc.puppet_session_id;
        let mut snapshot = Session::new(doc);
        snapshot.object_document_id = id;
        return crate::object_api::call(&mut snapshot,&operation,&p).map(|v|v.to_string()).map_err(api_error);
    }
    let (result, changed) = with_session(|s| {
        let before = s.doc.puppet_session_id;
        let mut result = crate::object_api::call(s,&operation,&p).map_err(api_error)?;
        let changed = before != s.doc.puppet_session_id;
        if changed { s.object_document_id = s.doc.puppet_session_id; s.own_python_document(); result["id"] = json!(s.object_document_id); }
        Ok((result, changed.then(|| s.doc.clone())))
    })?;
    if let Some(doc) = changed { puppet_auto::prepare_modules(&doc); }
    Ok(result.to_string())
}
#[pyfunction]
fn _execute(command:String,params:String)->PyResult<String>{
    let p=parse(&params)?;
    if puppet_auto::render_document().is_some() { return Err(PyRuntimeError::new_err("Commands are unavailable during render evaluation")); }
    let (result, changed) = with_session(|s| {
        let before = s.doc.puppet_session_id;
        let result = s.execute(&command,&p).map_err(|e|PyRuntimeError::new_err(e.to_string()))?;
        let changed = before != s.doc.puppet_session_id;
        if changed { s.object_document_id = s.doc.puppet_session_id; s.own_python_document(); }
        Ok((result, changed.then(|| s.doc.clone())))
    })?;
    if let Some(doc) = changed { puppet_auto::prepare_modules(&doc); }
    Ok(result.to_string())
}
#[pyfunction]
fn _metadata(value:Option<String>)->PyResult<String>{
    if let Some(doc) = puppet_auto::render_document() {
        if value.is_some() { return Err(PyRuntimeError::new_err("Metadata mutations are unavailable during render evaluation")); }
        return Ok(if doc.user_metadata.is_null(){"{}".into()}else{doc.user_metadata.to_string()});
    }
    with_session(|s|{
    if let Some(v)=value{s.set_user_metadata(parse(&v)?);}
    Ok(if s.doc.user_metadata.is_null(){"{}".into()}else{s.doc.user_metadata.to_string()})
})}
#[pyfunction]
fn _puppet_context()->PyResult<String>{with_session(|s|anicraft_engine::puppet_context::puppet_context(s).map(|v|v.to_string()).map_err(PyRuntimeError::new_err))}
#[pyfunction]
fn _puppet_set_values(identity:String,values:String)->PyResult<String>{
    let identity=parse(&identity)?;let values=parse(&values)?;
    with_session(|s|{
        if anicraft_engine::puppet_context::puppet_context(s).map_err(PyRuntimeError::new_err)?["identity"]!=identity{return Err(PyReferenceError::new_err("Puppet selection changed"));}
        s.execute("element.set_puppet_values",&json!({"values":values})).map(|v|v.to_string()).map_err(|e|PyRuntimeError::new_err(e.to_string()))
    })
}
#[pyfunction]
fn _edit_menu(_operation:String,_path:Vec<String>,_label:String,_enabled:bool)->PyResult<usize>{Err(PyRuntimeError::new_err("Desktop menu unavailable"))}
fn initialize(py:Python<'_>)->PyResult<()> {
    static READY:pyo3::sync::PyOnceLock<()> = pyo3::sync::PyOnceLock::new();
    READY.get_or_try_init(py,||->PyResult<()>{
        let native=PyModule::new(py,"_anicraft")?;
        native.add_function(wrap_pyfunction!(_object_api,&native)?)?;
        native.add_function(wrap_pyfunction!(_execute,&native)?)?;
        native.add_function(wrap_pyfunction!(_metadata,&native)?)?;
        native.add_function(wrap_pyfunction!(_puppet_context,&native)?)?;
        native.add_function(wrap_pyfunction!(_puppet_set_values,&native)?)?;
        native.add_function(wrap_pyfunction!(_edit_menu,&native)?)?;
        py.import("sys")?.getattr("modules")?.set_item("_anicraft",native)?;
        puppet_auto::initialize_runtime().map_err(PyRuntimeError::new_err)?;
        let globals=PyDict::new(py);
        let code=CString::new(concat!(include_str!("python_headless.py"),"\n",include_str!("../../../src/python_common.py"),"\n",include_str!("python_headless_tail.py"),"\n",include_str!("../../../src/python_objects.py"))).map_err(|e|PyValueError::new_err(e.to_string()))?;
        py.run(&code,Some(&globals),Some(&globals))?;
        Ok(())
    })?;
    Ok(())
}
pub fn prepare(s:&mut Session)->Result<(),String>{
    s.object_document_id = s.doc.puppet_session_id;
    s.own_python_document();
    let doc=s.doc.clone();
    SESSION.set(s,||{
        Python::attach(initialize).map_err(|e|e.to_string())?;
        puppet_auto::prepare_modules(&doc);
        Ok(())
    })
}
pub fn run(s:&mut Session,path:&Path)->Result<(),String>{
    let source=std::fs::read_to_string(path).map_err(|e|e.to_string())?;
    let code=CString::new(source).map_err(|e|e.to_string())?;
    SESSION.set(s,||Python::attach(|py|->PyResult<()>{
        initialize(py)?;
        let globals=PyDict::new(py);
        globals.set_item("__name__","__main__")?;
        globals.set_item("__file__",path.to_string_lossy().as_ref())?;
        globals.set_item("anicraft",py.import("anicraft")?)?;
        py.run(&code,Some(&globals),Some(&globals))
    })).map_err(|e|e.to_string())
}
