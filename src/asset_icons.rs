//! Shared desktop icon resource lookup for Python menus and Puppet controls.
use std::{ffi::OsStr, path::{Component, Path, PathBuf}};

pub(crate) fn path_identity(path: &Path) -> String {
    let normalized = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let text = normalized.to_string_lossy().into_owned();
    if cfg!(windows) { text.to_lowercase() } else { text }
}

pub(crate) fn dedup_roots(paths: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut seen = std::collections::HashSet::new();
    paths.into_iter().filter(|path| seen.insert(path_identity(path))).collect()
}

fn application_assets_home() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(root) = exe.ancestors().skip(1).take(7).find(|root| root.join("assets").is_dir()) {
            return Some(root.join("assets"));
        }
    }
    std::env::current_dir().ok().map(|cwd| cwd.join("assets"))
}

pub(crate) fn icon_asset_roots(home_assets: Option<PathBuf>, extras: Option<&OsStr>) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(home) = home_assets { roots.push(home); }
    if let Some(value) = extras {
        roots.extend(value.to_string_lossy().split(';').map(str::trim).map(|s| s.trim_matches('"'))
            .filter(|s| !s.is_empty()).map(PathBuf::from));
    }
    dedup_roots(roots)
}

pub(crate) fn roots() -> Vec<PathBuf> {
    let extra = std::env::var_os("ANICRAFT_ASSETS");
    icon_asset_roots(application_assets_home(), extra.as_deref())
}

fn icon_directory(root: &Path) -> PathBuf {
    if root.file_name().and_then(|s| s.to_str()).is_some_and(|s| s.eq_ignore_ascii_case("icons")) {
        root.to_owned()
    } else { root.join("icons") }
}

/// Resolve explicit filenames in the shared icons directories, in root priority order.
/// Relative subdirectories are supported, but resource lookup never traverses parents.
fn find_in_roots(roots: &[PathBuf], filenames: &[&Path]) -> Option<PathBuf> {
    for root in roots {
        let directory = icon_directory(root);
        for filename in filenames {
            if filename.as_os_str().is_empty() || !filename.components().all(|c| matches!(c, Component::Normal(_))) { continue; }
            let candidate = directory.join(filename);
            if candidate.is_file() { return Some(candidate); }
        }
    }
    None
}

/// Preserve the established menu API, including its historical SVG fallback.
#[cfg(feature = "python")]
pub(crate) fn find_menu_icon(name: &str) -> Option<PathBuf> {
    if name.is_empty() || name.len() > 128 || name.contains('/') || name.contains('\\') || name.contains("..") || name.contains(':') || name.contains('\0') { return None; }
    let candidates = if name.to_ascii_lowercase().ends_with(".png") || name.to_ascii_lowercase().ends_with(".svg") {
        vec![PathBuf::from(name)]
    } else { vec![PathBuf::from(format!("{name}.png")), PathBuf::from(format!("{name}.svg"))] };
    let filenames: Vec<&Path> = candidates.iter().map(PathBuf::as_path).collect();
    find_in_roots(&roots(), &filenames)
}

pub(crate) fn find_puppet_icon(document: Option<&Path>, name: &str, roots: &[PathBuf]) -> Option<PathBuf> {
    // Only local PNG/SVG files; retain the document-relative path option.
    if name.is_empty() || name.len() > 4096 || name.contains('\0') || name.contains("://") || name.starts_with("\\\\") || name.starts_with("//") { return None; }
    let mut path = PathBuf::from(name);
    if path.extension().is_none() { path.set_extension("png"); }
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if !matches!(ext.as_str(), "png" | "svg") { return None; }
    if path.is_absolute() { return path.is_file().then_some(path); }
    let relative_to_document = || document.and_then(Path::parent).filter(|p| !p.as_os_str().is_empty()).map(|p| p.join(&path)).filter(|p| p.is_file());
    // An explicit relative path keeps document priority. A plain name follows the
    // same resource precedence as menu icons, then falls back to the document.
    let plain_name = path.components().count() == 1;
    if !plain_name {
        if let Some(candidate) = relative_to_document() { return Some(candidate); }
    }
    let resource_name = path.strip_prefix("assets/icons").or_else(|_| path.strip_prefix("icons")).unwrap_or(&path);
    if let Some(candidate) = find_in_roots(roots, &[resource_name]) { return Some(candidate); }
    if plain_name {
        if let Some(candidate) = relative_to_document() { return Some(candidate); }
    }
    // Preserve older explicit asset-relative paths outside icons/ as a fallback.
    if path.components().all(|c| matches!(c, Component::Normal(_))) {
        for root in roots {
            let candidate = root.join(&path);
            if candidate.is_file() { return Some(candidate); }
        }
    }
    if document.is_none() && path.is_file() { return Some(path); }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn puppet_uses_shared_roots_and_defaults_to_png_only() {
        let base = std::env::temp_dir().join(format!("ac-puppet-icons-{}", std::process::id()));
        let home = base.join("assets");
        let custom = base.join("custom");
        let direct = base.join("other/icons");
        let doc = base.join("project/scene.anicraft");
        for dir in [home.join("icons"), custom.join("icons/tools"), direct.clone(), base.join("project/icons")] {
            std::fs::create_dir_all(dir).unwrap();
        }
        for p in [home.join("icons/run.png"), custom.join("icons/run.png"), custom.join("icons/tools/info.png"), direct.join("play.png"), custom.join("icons/only.svg"), base.join("project/icons/info.png"), base.join("project/run.png")] {
            std::fs::write(p, b"path fixture").unwrap();
        }
        let extra = format!(" {} ; \"{}\" ; {} ", custom.display(), direct.display(), custom.display());
        let roots = icon_asset_roots(Some(home.clone()), Some(OsStr::new(&extra)));
        assert_eq!(roots, vec![home.clone(), custom.clone(), direct.clone()]);
        let find = |name: &str| find_puppet_icon(Some(&doc), name, &roots);
        assert_eq!(find("run"), Some(home.join("icons/run.png")));
        assert_eq!(find("tools/info"), Some(custom.join("icons/tools/info.png")));
        assert_eq!(find("icons/tools/info"), Some(custom.join("icons/tools/info.png")));
        assert_eq!(find("assets/icons/tools/info"), Some(custom.join("icons/tools/info.png")));
        assert_eq!(find("play"), Some(direct.join("play.png")));
        assert_eq!(find("only"), None);
        assert_eq!(find("only.svg"), Some(custom.join("icons/only.svg")));
        assert_eq!(find("icons/info"), Some(base.join("project/icons/info.png")));
        assert_eq!(find("run.exe"), None);
        assert_eq!(find("https://example.invalid/icon.png"), None);
        assert_eq!(find("//server/icon.png"), None);
        std::fs::remove_dir_all(base).unwrap();
    }
}
