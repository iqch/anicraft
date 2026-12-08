//! Embedded Python adapter for the same GUI service as live MCP.
use super::with_app;
use anicraft_engine::object_api::ApiError;
use pyo3::{exceptions::{PyRuntimeError, PyValueError, PyReferenceError}, prelude::*};
use serde_json::Value;
fn python_error(e: ApiError) -> PyErr {
    match e {
        ApiError::Value(s) => PyValueError::new_err(s),
        ApiError::Reference(s) => PyReferenceError::new_err(s),
        ApiError::Runtime(s) => PyRuntimeError::new_err(s),
    }
}
#[pyfunction]
pub(super) fn _object_api(operation: String, params: String) -> PyResult<String> {
    if params.len() > 8*1024*1024 { return Err(PyValueError::new_err("Request too large")); }
    let p: Value = serde_json::from_str(&params).map_err(|e|PyValueError::new_err(e.to_string()))?;
    with_app(|app| crate::object_service::call(app,&operation,&p).map(|v|v.to_string()).map_err(python_error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use anicraft_engine::{Session, doc::Document, object_api::tree_with_keys};
    use serde_json::{Value,json};
    #[test]
    fn python_objects_scope_is_not_available_outside_callback() {
        assert!(with_app(|_| Ok(())).is_err());
    }
    #[test]
    fn python_objects_nested_timeline_preserves_order() {
        let mut s = Session::new(Document::default());
        let folder = s.execute("layer.new_folder", &json!({"name":"Folder"})).unwrap()["layer"].as_u64().unwrap();
        let layer = s.execute("layer.new", &json!({"name":"Inside"})).unwrap()["layer"].as_u64().unwrap();
        s.execute("layer.move", &json!({"layer":layer,"into":folder})).unwrap();
        let t = s.timeline();
        fn flatten(v: &Value, ids: &mut Vec<u64>) {
            for n in v.as_array().unwrap() {
                ids.push(n["parameters"]["id"].as_u64().unwrap());
                flatten(&n["children"], ids);
            }
        }
        let out = tree_with_keys(t,false);
        let mut ids = Vec::new();
        flatten(&out, &mut ids);
        assert_eq!(ids, t.layers.iter().map(|l| l.id.0).collect::<Vec<_>>());
        let f = out.as_array().unwrap().iter().find(|n| n["parameters"]["id"] == json!(folder)).unwrap();
        assert_eq!(f["group"], json!(true));
        assert!(f["children"].as_array().unwrap().iter().any(|n| n["parameters"]["id"] == json!(layer)));
    }
    #[test]
    fn python_objects_default_timeline_has_all_rows() {
        let doc = Document::default();
        let t = &doc.scenes[0].timeline;
        fn count(v: &Value) -> usize { v.as_array().unwrap().iter().map(|n| 1+count(&n["children"])).sum() }
        assert_eq!(count(&tree_with_keys(t,false)),t.layers.len());
    }
}
