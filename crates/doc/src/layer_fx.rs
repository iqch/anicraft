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
            let max_bytes = if fx.package == COMPOSECRAFT_FX_PACKAGE && key == "script" { MAX_COMPOSECRAFT_SCRIPT_BYTES } else { 4096 };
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
    fn rejects_duplicate_instance_id() {
        let entries = vec![
            LayerFx { instance_id: 1, package: "tint".into(), enabled: true, parameters: BTreeMap::new() },
            LayerFx { instance_id: 1, package: "glow".into(), enabled: true, parameters: BTreeMap::new() },
        ];
        assert!(validate_layer_fx(&entries).is_err());
    }
}
