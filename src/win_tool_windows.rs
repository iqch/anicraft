//! Windows tool-window ownership and root-dialog visibility.
//! Keep Rust's forbid(unsafe_code): use the existing embedded Python runtime for
//! HWND operations and borrow the real eframe Frame for native picker parents.

use pyo3::{prelude::*, types::PyModule};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{cell::Cell, ffi::CString, sync::OnceLock};

scoped_tls_hkt::scoped_thread_local!(static ROOT_FRAME: eframe::Frame);

#[derive(Clone, Copy, Default, Debug)]
struct ModalState {
    root_dialog: bool,
    picker_depth: usize,
}
impl ModalState {
    fn active(self) -> bool { self.root_dialog || self.picker_depth != 0 }
}

thread_local! {
    static ROOT: Cell<isize> = const { Cell::new(0) };
    static CHANGING_VISIBILITY: Cell<bool> = const { Cell::new(false) };
    static MODAL: Cell<ModalState> = const { Cell::new(ModalState { root_dialog: false, picker_depth: 0 }) };
}

fn native<T>(call: impl for<'py> FnOnce(&Bound<'py, PyModule>) -> PyResult<T>) -> Option<T> {
    static MODULE: OnceLock<Py<PyModule>> = OnceLock::new();
    Python::attach(|py| {
        let result: PyResult<T> = (|| {
            if MODULE.get().is_none() {
                let code = CString::new(include_str!("win_tool_windows.py"))
                    .map_err(|e| pyo3::exceptions::PyRuntimeError::new_err(e.to_string()))?;
                let module = PyModule::from_code(py, &code, c"win_tool_windows.py", c"_anicraft_win_tools")?;
                let _ = MODULE.set(module.unbind());
            }
            let module = MODULE.get().ok_or_else(|| pyo3::exceptions::PyRuntimeError::new_err("Win32 tool module unavailable"))?;
            call(module.bind(py))
        })();
        match result {
            Ok(value) => Some(value),
            Err(err) => { err.print(py); None }
        }
    })
}

/// The actual root handle comes from eframe; it is not reconstructed from an integer.
pub(crate) fn with_root_frame<T>(frame: &eframe::Frame, draw: impl FnOnce() -> T) -> T {
    ROOT_FRAME.set(frame, || {
        if let Ok(handle) = frame.window_handle() {
            if let RawWindowHandle::Win32(handle) = handle.as_raw() {
                let hwnd = handle.hwnd.get();
                if ROOT.replace(hwnd) != hwnd && MODAL.get().picker_depth != 0 { show_tools(hwnd, false); }
            }
        }
        draw()
    })
}

pub(crate) fn root() -> isize { ROOT.get() }

fn show_tools(hwnd: isize, show: bool) {
    if hwnd != 0 && !CHANGING_VISIBILITY.replace(true) {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) { CHANGING_VISIBILITY.set(false); }
        }
        let _reset = Reset;
        // Do not pump messages here; publish modal state before this native call.
        let _ = native(|m| { m.getattr("show_tools")?.call1((hwnd, show))?; Ok(()) });
    }
}

pub(crate) fn modal_active() -> bool { MODAL.get().active() }

fn change_modal(change: impl FnOnce(&mut ModalState)) {
    let old = MODAL.get();
    let mut new = old;
    change(&mut new);
    MODAL.set(new);
    if (old.picker_depth == 0) != (new.picker_depth == 0) { show_tools(root(), new.picker_depth == 0); }
}

pub(crate) fn root_dialog(open: bool) {
    change_modal(|s| s.root_dialog = open);
}

pub(crate) fn newly_owned() {
    let state = MODAL.get();
    if state.picker_depth != 0 { show_tools(root(), false); }
}

pub(crate) struct PickerGuard;
impl PickerGuard {
    pub(crate) fn new() -> Self {
        change_modal(|s| s.picker_depth += 1);
        Self
    }
}
impl Drop for PickerGuard {
    fn drop(&mut self) {
        change_modal(|s| s.picker_depth = s.picker_depth.saturating_sub(1));
        newly_owned();
    }
}

/// Borrow the actual Frame for rfd during the root UI callback. No fabricated
/// WindowHandle, no raw-pointer lifetime and no parent when called out of scope.
pub(crate) fn parent_picker(dialog: rfd::FileDialog) -> rfd::FileDialog {
    if ROOT_FRAME.is_set() { ROOT_FRAME.with(|frame| dialog.set_parent(frame)) } else { dialog }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn root_modal_and_nested_picker_have_independent_lifetimes() {
        assert!(!modal_active());
        root_dialog(true);
        assert!(modal_active());
        {
            let _outer = PickerGuard::new();
            {
                let _inner = PickerGuard::new();
                root_dialog(false);
                assert!(modal_active());
            }
            assert!(modal_active());
            root_dialog(true);
        }
        assert!(modal_active());
        root_dialog(false);
        assert!(!modal_active());
    }
    #[test]
    fn cancelled_or_unwound_picker_releases_guard() {
        let _ = std::panic::catch_unwind(|| {
            let _guard = PickerGuard::new();
            assert!(modal_active());
            std::panic::resume_unwind(Box::new("test unwind"));
        });
        assert!(!modal_active());
    }
}

type Entry = (String,String,bool);
thread_local! {
    static WINDOWS: std::cell::RefCell<Vec<Entry>> = const { std::cell::RefCell::new(Vec::new()) };
    static APPLIED: std::cell::RefCell<(isize,Vec<Entry>)> = const { std::cell::RefCell::new((0,Vec::new())) };
}

// winit creates secondary HWNDs inside the immediate-viewport call. Use a unique
// creation caption, never match another window by a localized user-visible name.
pub(crate) fn register(id:egui::ViewportId,title:&str,modal:bool)->String {
    use std::hash::{Hash,Hasher};
    let mut h=std::collections::hash_map::DefaultHasher::new();
    id.hash(&mut h);
    let token=format!("AniCraft@{:x}-{:016x}",root(),h.finish());
    WINDOWS.with_borrow_mut(|v|v.push((token.clone(),title.to_owned(),modal)));
    token
}

pub(crate) fn finish(ctx:&egui::Context) {
    let list=WINDOWS.with_borrow_mut(std::mem::take);
    let owner=root();
    if list.is_empty() && APPLIED.with_borrow(|old|old.1.is_empty() && old.0==0) {return;}
    if owner==0 || APPLIED.with_borrow(|old|old.0==owner && old.1==list){return;}
    let result=native(|m|m.getattr("sync_windows")?.call1((owner,list.clone()))?.extract::<bool>());
    if result==Some(true) {
        APPLIED.with_borrow_mut(|old|*old=(owner,list));
        ctx.request_repaint();
    } else {
        APPLIED.with_borrow_mut(|old|*old=(0,list));
        if result==Some(false){ctx.request_repaint_after(std::time::Duration::from_millis(100));}
    }
}
