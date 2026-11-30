//! Opt-in cross-thread lifecycle trace. The append handle is never held across work.
use std::{io::Write, path::PathBuf, sync::OnceLock, time::{Instant, SystemTime, UNIX_EPOCH}};

fn path() -> Option<&'static PathBuf> {
    static PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
    PATH.get_or_init(|| std::env::var_os("ANICRAFT_FREEZE_LOG").filter(|p| !p.is_empty()).map(PathBuf::from)).as_ref()
}

pub fn event(message: &str) {
    let Some(path) = path() else { return };
    let ms = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let thread = std::thread::current();
    let line = format!("{ms} unix-ms | pid={} | {:?} {} | {message}\n", std::process::id(), thread.id(), thread.name().unwrap_or("unnamed"));
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = file.write_all(line.as_bytes());
    }
}

/// Paired markers, also when a Result returns early or a panic unwinds.
pub struct Span {
    label: &'static str,
    started: Option<Instant>,
}

pub fn span(label: &'static str) -> Span {
    let started = path().map(|_| { event(&format!("{label}.begin")); Instant::now() });
    Span { label, started }
}

impl Drop for Span {
    fn drop(&mut self) {
        if let Some(started) = self.started {
            event(&format!("{}.end | {} ms | panicking={}", self.label, started.elapsed().as_millis(), std::thread::panicking()));
        }
    }
}
