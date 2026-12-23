//! Process-wide work totals. Parallel tasks contribute their own elapsed time.
use std::sync::{Arc, atomic::{AtomicBool, AtomicU64, Ordering::Relaxed}};

#[derive(Default)]
pub struct Counter {
    calls: AtomicU64,
    micros: AtomicU64,
}

impl Counter {
    const fn new() -> Self { Self { calls: AtomicU64::new(0), micros: AtomicU64::new(0) } }
    #[must_use]
    pub fn start(&self) -> Span<'_> {
        Span { counter: self, #[cfg(not(target_arch = "wasm32"))] start: std::time::Instant::now() }
    }
    fn summary(&self) -> String {
        let n = self.calls.load(Relaxed);
        let us = self.micros.load(Relaxed);
        format!("{:.2} ms/{} calls", us as f64 / 1000.0, n)
    }
}

pub struct Span<'a> {
    counter: &'a Counter,
    #[cfg(not(target_arch = "wasm32"))]
    start: std::time::Instant,
}
impl Drop for Span<'_> {
    fn drop(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        self.counter.micros.fetch_add(self.start.elapsed().as_micros() as u64, Relaxed);
        self.counter.calls.fetch_add(1, Relaxed);
    }
}

pub(crate) static RIG: Counter = Counter::new();
pub(crate) static DEFORM: Counter = Counter::new();
pub(crate) static RASTER: Counter = Counter::new();
pub static FX: Counter = Counter::new();
pub(crate) static HITS: AtomicU64 = AtomicU64::new(0);
pub(crate) static MISSES: AtomicU64 = AtomicU64::new(0);
pub(crate) static BYTES: AtomicU64 = AtomicU64::new(0);
pub(crate) static ENTRIES: AtomicU64 = AtomicU64::new(0);

pub fn summary() -> String {
    format!("Process totals (inclusive) | Rig {} | Deform {} | NURBS raster {} | Layer FX {}\nNURBS cache: {} hits, {} misses, {} entries, {:.2} MiB RGBA",
        RIG.summary(), DEFORM.summary(), RASTER.summary(), FX.summary(),
        HITS.load(Relaxed), MISSES.load(Relaxed), ENTRIES.load(Relaxed), BYTES.load(Relaxed) as f64 / 1048576.0)
}

// Installed only during the background Stage display-list walk. Never hold
// a RefCell borrow across callbacks or carry the token into tile rendering.
thread_local! {
    static CANCEL: std::cell::RefCell<Option<Arc<AtomicBool>>> = const { std::cell::RefCell::new(None) };
}
pub fn with_stage_cancel<T>(token: Arc<AtomicBool>, f: impl FnOnce() -> T) -> T {
    struct Restore(Option<Arc<AtomicBool>>);
    impl Drop for Restore {
        fn drop(&mut self) { CANCEL.with(|c| c.replace(self.0.take())); }
    }
    let _restore = Restore(CANCEL.with(|c| c.replace(Some(token))));
    f()
}
pub(crate) fn cancelled() -> bool {
    CANCEL.with(|c| c.borrow().as_ref().is_some_and(|v| v.load(Relaxed)))
}
