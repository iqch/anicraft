//! Local, content-bound Puppet approval files. Never load executable data from blobs.
use sha2::{Digest, Sha256};
use std::{collections::HashMap, path::PathBuf, sync::{Mutex, OnceLock}};

type Cache = HashMap<(String,String,String), bool>;
static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
static DIRS: OnceLock<Vec<PathBuf>> = OnceLock::new();
pub fn directories() -> &'static [PathBuf] {
    DIRS.get_or_init(|| {
        let mut dirs: Vec<_> = std::env::var_os("ANICRAFT_TRUST_BLOBS").map(|v| std::env::split_paths(&v).filter(|p| !p.as_os_str().is_empty()).collect()).unwrap_or_default();
        if dirs.is_empty() { if let Ok(dir) = std::env::current_dir() { dirs.push(dir); } }
        dirs.into_iter().filter_map(|p| std::path::absolute(p).ok()).collect()
    })
}
fn digest(phase: &str, symbol: &str, source: &str) -> String {
    let mut h = Sha256::new();
    h.update(b"AniCraft Puppet trust v1\0");
    for s in [phase,symbol,source] { h.update((s.len() as u64).to_le_bytes()); h.update(s.as_bytes()); }
    format!("{:x}",h.finalize())
}
fn key(phase: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(phase).ok()?;
    let k = v.get("trust key")?.as_str()?;
    (k.len()==64 && k.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())).then(||k.to_owned())
}
pub fn filename(key: &str) -> String { format!("{key}.ac-trust") }
pub fn new_key() -> Result<String,String> {
    let mut bytes=[0u8;32];
    getrandom::fill(&mut bytes).map_err(|e|e.to_string())?;
    Ok(bytes.iter().map(|b|format!("{b:02x}")).collect::<Vec<_>>().join(""))
}
/// Explicit process-wide opt-in for trusted Puppet Python, including headless evaluation.
pub fn trust_all_python() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("ANICRAFT_TRUST_PUPPET_PYTHONCODE").is_ok_and(|v| v == "1"))
}
pub fn trusted(phase: &str, symbol: &str, source: &str) -> bool {
    if trust_all_python() { return true; }
    if !phase.contains("trust key") && !phase.contains('\\') { return false; }
    let Ok(mut cache)=CACHE.get_or_init(||Mutex::new(HashMap::new())).lock() else {return false};
    let entry=(phase.to_owned(),symbol.to_owned(),source.to_owned());
    if let Some(v)=cache.get(&entry){return *v;}
    let approved=key(phase).is_some_and(|k| {
        let expected=digest(phase,symbol,source);
        directories().iter().any(|dir| {
            use std::io::Read;
            let Ok(file)=std::fs::File::open(dir.join(filename(&k))) else {return false};
            let mut data=Vec::new();
            file.take(65).read_to_end(&mut data).is_ok() && data==expected.as_bytes()
        })
    });
    cache.insert(entry,approved);
    approved
}
pub fn create(dir:&std::path::Path, phase:&str,symbol:&str,source:&str)->Result<PathBuf,String>{
    use std::io::Write;
    let k=key(phase).ok_or("Invalid trust key")?;
    let path=dir.join(filename(&k));
    let mut options=std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)] { use std::os::unix::fs::OpenOptionsExt; options.mode(0o600); }
    let mut file=options.open(&path).map_err(|e|e.to_string())?;
    if let Err(e)=file.write_all(digest(phase,symbol,source).as_bytes()).and_then(|_|file.sync_all()) { drop(file); let _=std::fs::remove_file(&path); return Err(e.to_string()); }
    Ok(path)
}
