//! Application-owned console scripts. External files are import/export only.
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, fs, io::{self, Write}, path::{Path, PathBuf}, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};

pub(super) const AUTOSAVE: Duration = Duration::from_secs(25);
const MAX_TABS: usize = 128;
const MAX_PROFILE_BYTES: usize = 128 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Script {
    pub id: u64,
    pub source: String,
    pub name: Option<String>,
}
impl Script {
    pub fn title(&self) -> String {
        self.name.clone()
            .unwrap_or_else(|| format!("{} {}", tr!("Script"), self.id))
    }
    pub fn needs_confirmation(&self) -> bool {
        !self.source.is_empty()
    }
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub(super) struct Workspace {
    version: u32,
    pub tabs: Vec<Script>,
    pub active: u64,
    next_id: u64,
    pub split: f32,
}
impl Default for Workspace {
    fn default() -> Self {
        Self { version: 2, tabs: vec![Script { id: 1, source: String::new(), name: None }], active: 1, next_id: 2, split: 0.5 }
    }
}
impl Workspace {
    pub fn index(&self) -> usize { self.tabs.iter().position(|s| s.id == self.active).unwrap_or(0) }
    pub fn can_add(&self) -> bool { self.tabs.len() < MAX_TABS && self.next_id < u64::MAX }
    pub fn add(&mut self, source: String, name: Option<String>) -> bool {
        if !self.can_add() { return false; }
        let id = self.next_id;
        self.next_id += 1;
        self.tabs.push(Script { id, source, name });
        self.active = id;
        true
    }
    pub fn close(&mut self, id: u64) {
        if let Some(index) = self.tabs.iter().position(|s| s.id == id) {
            if self.tabs.len() == 1 {
                // Keep an empty editor, but never reuse a closed tab's text-widget ID.
                if !self.can_add() { return; }
                self.add(String::new(), None);
                self.tabs.remove(index);
            } else {
                self.tabs.remove(index);
                if self.active == id { self.active = self.tabs[index.min(self.tabs.len() - 1)].id; }
            }
        }
    }
    fn validate(&self) -> bool {
        let mut ids = HashSet::new();
        self.version == 2 && !self.tabs.is_empty() && self.tabs.len() <= MAX_TABS && self.next_id < u64::MAX
            && self.split.is_finite() && (0.0..=1.0).contains(&self.split)
            && self.tabs.iter().all(|s| s.id > 0 && s.id < self.next_id && ids.insert(s.id))
            && ids.contains(&self.active)
    }
}

// R68 stored external file associations. Migrate only their display names;
// never open or write the old paths. The new profile contains no associations.
#[derive(Deserialize)]
struct LegacyScript {
    id: u64,
    source: String,
    path: Option<PathBuf>,
}
#[derive(Deserialize)]
struct LegacyWorkspace {
    version: u32,
    tabs: Vec<LegacyScript>,
    active: u64,
    next_id: u64,
    split: f32,
}
pub(super) fn script_name(path: &Path) -> Option<String> {
    path.file_name().map(|name| name.to_string_lossy().into_owned())
}
fn decode_profile(bytes: &[u8]) -> Option<(Workspace, bool)> {
    if let Ok(data) = serde_json::from_slice::<Workspace>(bytes) && data.validate() {
        return Some((data, false));
    }
    let old: LegacyWorkspace = serde_json::from_slice(bytes).ok()?;
    if old.version != 1 { return None; }
    let data = Workspace {
        version: 2,
        tabs: old.tabs.into_iter().map(|script| Script {
            id: script.id, source: script.source,
            name: script.path.as_deref().and_then(script_name),
        }).collect(),
        active: old.active, next_id: old.next_id, split: old.split,
    };
    data.validate().then_some((data, true))
}

fn profile_path() -> Option<PathBuf> {
    if cfg!(test) { return None; }
    // A launcher-selected/portable profile stays isolated from the ordinary user profile.
    let placement = crate::platform::placement();
    if let Some(root) = placement.portable.as_ref() {
        return Some(root.join("python-console.json"));
    }
    let key = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(key).filter(|p| !p.is_empty()).map(|p| PathBuf::from(p).join(".anicraft").join("python-console.json"))
}

fn read_limited(path: &Path, limit: usize) -> io::Result<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    fs::File::open(path)?.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > limit { return Err(io::Error::new(io::ErrorKind::InvalidData, "File exceeds console size limit")); }
    Ok(bytes)
}

// A unique, exclusively created sibling temp file. Never truncate a user's existing .tmp file.
fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let mut name = path.as_os_str().to_os_string();
    name.push(format!(".{}.{}.tmp", std::process::id(), stamp));
    let tmp = PathBuf::from(name);
    let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
    let result = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    let result = result.and_then(|()| fs::rename(&tmp, path));
    if result.is_err() { let _ = fs::remove_file(&tmp); }
    result
}

pub(super) fn load_script(path: &Path) -> Result<String, String> {
    let bytes = read_limited(path, super::MAX_EDITOR_BYTES).map_err(|e| e.to_string())?;
    let source = String::from_utf8(bytes).map_err(|_| "Python script must be UTF-8".to_owned())?;
    Ok(source.trim_start_matches('\u{feff}').replace("\r\n", "\n").replace('\r', "\n"))
}
pub(super) fn save_script(path: &Path, source: &str) -> Result<(), String> {
    atomic_write(path, source.as_bytes()).map_err(|e| e.to_string())
}

pub(super) struct Runtime {
    pub data: Workspace,
    pub dirty: bool,
    pub last_attempt: Instant,
    pub warning: Option<String>,
    pub closing: Option<u64>,
    #[cfg(target_os = "macos")]
    pub picker: Option<(super::FileAction, u64, String, bool)>,
    path: Option<PathBuf>,
    // Refuse to overwrite a malformed profile or changes made by another process.
    expected: Option<Vec<u8>>,
    blocked: bool,
}
impl Runtime {
    pub fn new() -> Self { Self::load(profile_path()) }
    fn load(path: Option<PathBuf>) -> Self {
        let mut r = Self { data: Workspace::default(), dirty: false, last_attempt: Instant::now(), warning: None, closing: None, #[cfg(target_os = "macos")] picker: None, path, expected: None, blocked: false };
        if let Some(path) = &r.path {
            match read_limited(path, MAX_PROFILE_BYTES) {
                Ok(bytes) => match decode_profile(&bytes) {
                    Some((data, migrated)) => { r.data = data; r.expected = Some(bytes); r.dirty = migrated; }
                    _ => { r.blocked = true; r.warning = Some(format!("Invalid console profile; original preserved: {}", path.display())); }
                },
                Err(e) if e.kind() == io::ErrorKind::NotFound => {},
                Err(e) => { r.blocked = true; r.warning = Some(format!("Cannot read console profile {}: {e}", path.display())); }
            }
        }
        if r.dirty { r.flush(true); }
        r
    }
    pub fn flush(&mut self, force: bool) -> bool {
        if !self.dirty { return !self.blocked; }
        if !force && self.last_attempt.elapsed() < AUTOSAVE { return true; }
        self.last_attempt = Instant::now();
        let result = self.write_profile();
        match result {
            Ok(()) => { self.dirty = false; self.warning = None; true }
            Err(e) => { self.warning = Some(e); false }
        }
    }
    fn write_profile(&mut self) -> Result<(), String> {
        if self.blocked { return Err(self.warning.clone().unwrap_or_else(|| "Console profile is unavailable".into())); }
        let path = self.path.as_ref().ok_or("No user profile path for Python console")?;
        let actual = match read_limited(path, MAX_PROFILE_BYTES) {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.to_string()),
        };
        if actual != self.expected { return Err(format!("Console profile changed outside this session: {}", path.display())); }
        let bytes = serde_json::to_vec(&self.data).map_err(|e| e.to_string())?;
        if bytes.len() > MAX_PROFILE_BYTES { return Err("Console profile exceeds size limit; existing profile preserved".into()); }
        if let Some(dir) = path.parent() { fs::create_dir_all(dir).map_err(|e| e.to_string())?; }
        atomic_write(path, &bytes).map_err(|e| e.to_string())?;
        self.expected = Some(bytes);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(name: &str) -> PathBuf {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        std::env::temp_dir().join(format!("anicraft-console-{name}-{}-{nonce}", std::process::id()))
    }
    #[test]
    fn drafts_roundtrip_and_ids_are_not_reused() {
        let dir = fixture("roundtrip");
        let path = dir.join("console.json");
        let mut r = Runtime::load(Some(path.clone()));
        r.data.tabs[0].source = "def f():\n\treturn '🐍'".into();
        r.data.add("print(2)".into(), Some("script.py".into()));
        r.data.split = 0.65;
        r.dirty = true;
        assert!(r.flush(true));
        let mut loaded = Runtime::load(Some(path));
        assert_eq!(loaded.data, r.data);
        let old = loaded.data.active;
        loaded.data.close(old);
        loaded.data.add(String::new(), None);
        assert_ne!(old, loaded.data.active);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn failed_and_concurrent_loads_do_not_overwrite_existing_drafts() {
        let dir = fixture("conflict");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("console.json");
        fs::write(&path, "broken").unwrap();
        let mut r = Runtime::load(Some(path.clone()));
        r.dirty = true;
        assert!(!r.flush(true));
        assert_eq!(fs::read_to_string(&path).unwrap(), "broken");
        fs::remove_file(&path).unwrap();
        let mut first = Runtime::load(Some(path.clone()));
        let mut second = Runtime::load(Some(path.clone()));
        first.dirty = true; second.dirty = true;
        assert!(first.flush(true));
        assert!(!second.flush(true));
        assert!(second.dirty);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn profile_autosave_does_not_touch_explicit_script() {
        let dir = fixture("script");
        fs::create_dir_all(&dir).unwrap();
        let script = dir.join("example.py");
        save_script(&script, "print('original')\n").unwrap();
        let mut r = Runtime::load(Some(dir.join("console.json")));
        r.data.tabs[0].name = script_name(&script);
        r.data.tabs[0].source = "print('draft')".into();
        r.dirty = true;
        assert!(r.flush(false));
        assert!(r.dirty, "not due yet");
        r.last_attempt -= AUTOSAVE;
        assert!(r.flush(false));
        assert!(!r.dirty);
        assert_eq!(load_script(&script).unwrap(), "print('original')\n");
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn imports_are_independent_and_exports_do_not_attach_paths() {
        let dir = fixture("owned");
        fs::create_dir_all(&dir).unwrap();
        let original = dir.join("original.py");
        let exported = dir.join("exported.py");
        save_script(&original, "print(1)").unwrap();
        let mut r = Runtime::load(Some(dir.join("console.json")));
        for _ in 0..2 {
            assert!(r.data.add(load_script(&original).unwrap(), script_name(&original)));
        }
        let i = r.data.index();
        r.data.tabs[i].source = "print(2)".into();
        save_script(&exported, &r.data.tabs[i].source).unwrap();
        r.data.tabs[i].source = "print(3)".into();
        r.dirty = true;
        assert!(r.flush(true));
        assert_eq!(load_script(&original).unwrap(), "print(1)");
        assert_eq!(load_script(&exported).unwrap(), "print(2)");
        assert_eq!(r.data.tabs[i-1].source, "print(1)");
        let json = fs::read_to_string(dir.join("console.json")).unwrap();
        assert!(!json.contains("\"path\""));
        assert!(!json.contains("exported.py"));
        assert_eq!(r.data.tabs[i].name.as_deref(), Some("original.py"));
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn legacy_profile_migrates_without_touching_external_script() {
        let dir = fixture("legacy");
        fs::create_dir_all(&dir).unwrap();
        let script = dir.join("original.py");
        let path = dir.join("console.json");
        save_script(&script, "original").unwrap();
        let old = serde_json::json!({"version": 1, "tabs": [{"id": 7, "source": "draft", "path": script, "modified": true}], "active": 7, "next_id": 8, "split": 0.6});
        fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
        let r = Runtime::load(Some(path.clone()));
        assert!(!r.dirty);
        assert_eq!(r.data.active, 7);
        assert_eq!(r.data.tabs[0].source, "draft");
        assert_eq!(r.data.tabs[0].name.as_deref(), Some("original.py"));
        let new: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(new["version"].as_u64(), Some(2));
        assert!(new["tabs"][0].get("path").is_none());
        assert_eq!(load_script(&script).unwrap(), "original");
        fs::remove_dir_all(dir).unwrap();
    }

}
