//! User WGSL effect catalogue and manifest validation.
//! FX stacks are editable per layer and executed by the GPU Stage runtime.
//! Existing built-in FX continue to use the normal, tested CPU/GPU pipelines.

use serde::Deserialize;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const MAX_SHADER_BYTES: u64 = 1_048_576;
const MAX_PACKAGES: usize = 256;

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamKind { Float, Color, Texture, Enum, Spline }

#[derive(Clone, Debug, Deserialize)]
pub struct Parameter {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: ParamKind,
    #[serde(default)]
    pub default: serde_json::Value,
    #[serde(default)]
    pub options: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct FxManifest {
    pub id: String,
    pub name: String,
    pub shader: String,
    #[serde(default)]
    pub parameters: Vec<Parameter>,
}

pub struct FxPackage {
    pub manifest: FxManifest,
    pub path: PathBuf,
    pub source: PathBuf,
}

/// Search priority: assets/gpufx followed by semicolon-separated external directories.
/// Relative external directories are resolved against the current working directory.
pub fn search_paths() -> Vec<PathBuf> {
    let mut roots = vec![PathBuf::from("assets").join("gpufx"), PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/gpufx")];
    if let Some(value) = std::env::var_os("ANICRAFTGPUFX_PATHS") {
        for path in value.to_string_lossy().split(';') {
            if !path.trim().is_empty() { roots.push(PathBuf::from(path.trim())); }
        }
    }
    roots
}

fn safe_shader_name(name: &str) -> bool {
    let path = Path::new(name);
    name.ends_with(".wgsl") && !name.contains('/') && !name.contains('\\')
        && path.file_name().is_some_and(|component| component.to_string_lossy() == name)
}

fn valid_param(parameter: &Parameter) -> bool {
    let name_ok = !parameter.name.is_empty() && parameter.name.len() <= 128;
    name_ok && match parameter.kind {
        ParamKind::Float => parameter.default.as_f64().is_some_and(f64::is_finite),
        ParamKind::Color => parameter.default.as_array().is_some_and(|values| values.len() == 4 && values.iter().all(|v| v.as_f64().is_some_and(|n| n.is_finite() && (0.0..=1.0).contains(&n)))),
        ParamKind::Texture => parameter.default.is_null() || parameter.default.is_string(),
        ParamKind::Spline => valid_spline(&parameter.default),
        ParamKind::Enum => !parameter.options.is_empty() && parameter.options.len() <= 64
            && parameter.default.as_str().is_some_and(|value| parameter.options.iter().any(|item| item == value)),
    }
}

pub fn valid_spline(value: &serde_json::Value) -> bool {
    let Some(points) = value.as_array().filter(|points| (2..=16).contains(&points.len())) else { return false; };
    let mut last = -1.0;
    for point in points {
        let Some(pair) = point.as_array().filter(|pair| pair.len() == 2) else { return false; };
        let (Some(x), Some(y)) = (pair[0].as_f64(), pair[1].as_f64()) else { return false; };
        if !x.is_finite() || !y.is_finite() || !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) || x <= last { return false; }
        last = x;
    }
    true
}

fn read_package(manifest_path: &Path) -> Result<FxPackage, String> {
    let bytes = std::fs::read(manifest_path).map_err(|e| e.to_string())?;
    if bytes.len() > 65_536 { return Err(tr!("manifest exceeds 64 KiB").to_string()); }
    let manifest: FxManifest = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if manifest.id.is_empty() || manifest.id.len() > 128 || manifest.name.is_empty() || manifest.name.len() > 128
        || manifest.parameters.len() > 64 || !safe_shader_name(&manifest.shader)
        || !manifest.parameters.iter().all(valid_param)
        || manifest.parameters.iter().map(|p| p.name.as_str()).collect::<BTreeSet<_>>().len() != manifest.parameters.len()
    { return Err(tr!("invalid metadata, parameter or shader filename").to_string()); }
    let dir = manifest_path.parent().ok_or(tr!("manifest has no parent"))?;
    let source = dir.join(&manifest.shader);
    let metadata = std::fs::metadata(&source).map_err(|e| e.to_string())?;
    if !metadata.is_file() || metadata.len() > MAX_SHADER_BYTES { return Err(tr!("WGSL file missing or over 1 MiB").to_string()); }
    if source.canonicalize().ok().zip(dir.canonicalize().ok()).is_none_or(|(file, folder)| !file.starts_with(folder)) {
        return Err(tr!("shader must stay in its package directory").to_string());
    }
    Ok(FxPackage { manifest, path: manifest_path.to_path_buf(), source })
}

pub fn scan() -> (Vec<FxPackage>, Vec<String>) {
    let mut packages = Vec::new();
    let mut errors = Vec::new();
    let mut ids = BTreeSet::new();
    for root in search_paths() {
        let Ok(folder) = std::fs::read_dir(&root) else { continue };
        let dirs = std::iter::once(root.clone()).chain(folder.flatten().map(|item| item.path()).filter(|path| path.is_dir()));
        for dir in dirs {
            let Ok(items) = std::fs::read_dir(&dir) else { continue };
            for entry in items.flatten() {
                let path = entry.path();
                if !path.file_name().is_some_and(|n| n.to_string_lossy().ends_with(".gpufx.json")) { continue; }
                if packages.len() >= MAX_PACKAGES { errors.push(tr!("GPU FX package limit reached").to_string()); return (packages, errors); }
                match read_package(&path) {
                    Ok(package) if packages.iter().any(|p: &FxPackage| p.manifest.id == package.manifest.id && p.source.canonicalize().ok() == package.source.canonicalize().ok()) => {},
                    Ok(package) if ids.insert(package.manifest.id.clone()) => packages.push(package),
                    Ok(_) => errors.push(tr!("{path}: duplicate FX id", path = path.display())),
                    Err(reason) => errors.push(format!("{}: {reason}", path.display())),
                }
            }
        }
    }
    packages.sort_by(|a,b| a.manifest.name.cmp(&b.manifest.name));
    (packages, errors)
}

/// Right-click on FX in the Timeline to verify which packages AniCraft discovers.
/// This is a catalogue inspector; edit the document FX stack in the floating Layer FX window.
pub fn catalog_menu(ui: &mut egui::Ui) {
    ui.label(tr!("WGSL GPU FX — catalog"));
    ui.separator();
    for path in search_paths() { ui.label(path.display().to_string()); }
    ui.separator();
    let (packages, errors) = scan();
    if packages.is_empty() { ui.label(tr!("No WGSL packages discovered")); }
    for item in packages {
        crate::theme::section_closed(ui, &item.manifest.id, crate::theme::Section::Rule, &item.manifest.name, None, |ui| {
            ui.label(format!("ID: {}", item.manifest.id));
            ui.label(item.source.display().to_string());
            ui.label(item.path.display().to_string());
            for param in &item.manifest.parameters {
                ui.label(format!("{} · {:?} · {}", param.name, param.kind, param.default));
            }
        });
    }
    for error in errors { ui.label(error); }
    ui.separator();
    ui.label(tr!("Use the FX button on a Timeline layer to assign effects. Runtime shaders execute on the GPU Stage; restart AniCraft after adding or changing packages."));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shader_file_must_be_local_and_wgsl() {
        assert!(safe_shader_name("tint.wgsl"));
        assert!(!safe_shader_name("../tint.wgsl"));
        assert!(!safe_shader_name("folder/tint.wgsl"));
        assert!(!safe_shader_name("folder\\tint.wgsl"));
    }
}
