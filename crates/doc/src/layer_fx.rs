//! Ordered, serializable per-layer GPU FX assignments.
//! This is the document contract only. A missing WGSL package is intentionally preserved
//! so linked assets are not lost when an artist opens the document on another machine.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_LAYER_FX: usize = 32;
pub const MAX_FX_PARAMS: usize = 64;
pub const COMPOSECRAFT_FX_PACKAGE: &str = "anicraft.composecraft.graph";
pub const MAX_COMPOSECRAFT_SCRIPT_BYTES: usize = 8 * 1024 * 1024;
pub const COMPOSECRAFT_CONTEXT_PARAM: &str = "context";
pub const MAX_COMPOSECRAFT_CONTEXT_BYTES: usize = 1024 * 1024;

/// The per-effect dictionary excludes the two runtime-owned fields.
pub fn validate_composecraft_context(value: &Value) -> Result<(), String> {
    let fields = value.as_object().ok_or("Context must be a JSON object")?;
    if value.to_string().len() > MAX_COMPOSECRAFT_CONTEXT_BYTES {
        return Err("Context exceeds the 1 MiB serialized size limit".into());
    }
    for name in fields.keys() {
        if matches!(name.as_str(), "frame" | "time") {
            return Err(format!("Context.{name} is reserved by the host"));
        }
        if name.is_empty() || name.chars().any(char::is_control) {
            return Err("Context field names must be nonempty and contain no control characters".into());
        }
        if name == "geometry:missing" { return Err("Context.geometry:missing is reserved for runtime diagnostics".into()); }
        if matches!(name.as_str(), "geometry:points" | "geometry:frames" | "geometry:curves") {
            let selectors = fields[name].as_array().ok_or_else(|| format!("Context.{name} must be an array of names"))?;
            if selectors.len() > 256 { return Err(format!("Context.{name} exceeds 256 selectors")); }
            let mut unique = BTreeSet::new();
            for item in selectors {
                let value = item.as_str().ok_or_else(|| format!("Context.{name} selectors must be strings"))?;
                if value.trim() != value || value.is_empty() || value.len() > 256 || value.chars().any(char::is_control) || !unique.insert(value) {
                    return Err(format!("Context.{name} contains an invalid or duplicate name"));
                }
            }
        }
    }
    Ok(())
}

fn default_enabled() -> bool { true }
fn enabled(value: &bool) -> bool { *value }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LayerFx {
    /// Unique within one layer. Stable across reordering and document reload.
    pub instance_id: u64,
    /// FxManifest.id, not an absolute file path.
    pub package: String,
    #[serde(default = "default_enabled", skip_serializing_if = "enabled")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub parameters: BTreeMap<String, Value>,
}

pub fn validate_layer_fx(stack: &[LayerFx]) -> Result<(), String> {
    if stack.len() > MAX_LAYER_FX { return Err(format!("at most {MAX_LAYER_FX} FX may be assigned to a layer")); }
    let mut ids = BTreeSet::new();
    for fx in stack {
        if fx.instance_id == 0 || !ids.insert(fx.instance_id) { return Err("duplicate or invalid FX instance ID".into()); }
        if fx.package.is_empty() || fx.package.len() > 128 || fx.package.chars().any(char::is_control) {
            return Err("invalid FX package ID".into());
        }
        if fx.parameters.len() > MAX_FX_PARAMS { return Err("too many FX parameters".into()); }
        for (key, value) in &fx.parameters {
            let max_bytes = if fx.package == COMPOSECRAFT_FX_PACKAGE && key == "script" { MAX_COMPOSECRAFT_SCRIPT_BYTES }
                else if fx.package == COMPOSECRAFT_FX_PACKAGE && key == COMPOSECRAFT_CONTEXT_PARAM {
                    validate_composecraft_context(value)?;
                    MAX_COMPOSECRAFT_CONTEXT_BYTES
                } else { 4096 };
            if key.is_empty() || key.len() > 128 || key.chars().any(char::is_control) || value.to_string().len() > max_bytes {
                return Err("invalid FX parameter".into());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiple_instances_reorder_disable_and_roundtrip() {
        let mut stack = vec![
            LayerFx { instance_id: 1, package: "tint".into(), enabled: true, parameters: BTreeMap::new() },
            LayerFx { instance_id: 2, package: "tint".into(), enabled: false, parameters: BTreeMap::new() },
        ];
        stack.swap(0, 1);
        assert!(validate_layer_fx(&stack).is_ok());
        let encoded = serde_json::to_string(&stack);
        assert!(encoded.is_ok());
        let decoded: Option<Vec<LayerFx>> = encoded.ok().and_then(|data| serde_json::from_str(&data).ok());
        assert_eq!(decoded, Some(stack));
    }

    #[test]
    fn embedded_graph_can_exceed_regular_parameter_text_limit() {
        let mut parameters = BTreeMap::new();
        parameters.insert("script".into(), serde_json::json!({"graph": "x".repeat(5000)}));
        let fx = LayerFx { instance_id: 1, package: COMPOSECRAFT_FX_PACKAGE.into(), enabled: true, parameters };
        assert!(validate_layer_fx(&[fx]).is_ok());
    }

    #[test]
    fn context_is_per_effect_validated_and_roundtrips() {
        let make = |id, fields| LayerFx { instance_id: id, package: COMPOSECRAFT_FX_PACKAGE.into(), enabled: true,
            parameters: BTreeMap::from([(COMPOSECRAFT_CONTEXT_PARAM.into(), fields)]) };
        let stack = vec![make(1, serde_json::json!({"large": "x".repeat(5000), "a": [1, true, null]})), make(2, serde_json::json!({"other": 1.25}))];
        assert!(validate_layer_fx(&stack).is_ok());
        let bytes = serde_json::to_vec(&stack).unwrap();
        assert_eq!(serde_json::from_slice::<Vec<LayerFx>>(&bytes).unwrap(), stack);
        for bad in [serde_json::json!({"frame": 1}), serde_json::json!({"time": 1.0}), serde_json::json!([]), Value::Null, serde_json::json!({"": 1}), serde_json::json!({"x": "a".repeat(MAX_COMPOSECRAFT_CONTEXT_BYTES)})] {
            assert!(validate_layer_fx(&[make(1, bad)]).is_err());
        }
    }

    #[test]
    fn rejects_duplicate_instance_id() {
        let entries = vec![
            LayerFx { instance_id: 1, package: "tint".into(), enabled: true, parameters: BTreeMap::new() },
            LayerFx { instance_id: 1, package: "glow".into(), enabled: true, parameters: BTreeMap::new() },
        ];
        assert!(validate_layer_fx(&entries).is_err());
    }
}
