//! Shared numeric drag fields. Keep egui's text entry, ranges and formatting.
use egui::{self, Response, Ui, Widget};
use egui::emath::Numeric;
use std::ops::RangeInclusive;

pub struct DragValue<'a> { inner: egui::DragValue<'a>, speed: f64 }
impl<'a> DragValue<'a> {
    pub fn new<N: Numeric>(value: &'a mut N) -> Self { Self { inner: egui::DragValue::new(value), speed: 1.0 } }
    pub fn speed(mut self, speed: impl Into<f64>) -> Self { self.speed = speed.into(); self }
    pub fn range<N: Numeric>(mut self, range: RangeInclusive<N>) -> Self { self.inner = self.inner.range(range); self }
    pub fn prefix(mut self, text: impl ToString) -> Self { self.inner = self.inner.prefix(text.to_string()); self }
    pub fn suffix(mut self, text: impl ToString) -> Self { self.inner = self.inner.suffix(text.to_string()); self }
    pub fn max_decimals(mut self, n: usize) -> Self { self.inner = self.inner.max_decimals(n); self }
    pub fn fixed_decimals(mut self, n: usize) -> Self { self.inner = self.inner.fixed_decimals(n); self }
    pub fn clamp_existing_to_range(mut self, yes: bool) -> Self { self.inner = self.inner.clamp_existing_to_range(yes); self }
    pub fn custom_formatter(mut self, f: impl Fn(f64, RangeInclusive<usize>) -> String + 'a) -> Self { self.inner = self.inner.custom_formatter(f); self }
    pub fn custom_parser(mut self, f: impl Fn(&str) -> Option<f64> + 'a) -> Self { self.inner = self.inner.custom_parser(f); self }
}
impl Widget for DragValue<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let m = ui.input(|i| i.modifiers);
        let factor = (if m.ctrl { 4.0 } else { 1.0 }) * (if m.alt { 0.25 } else { 1.0 });
        let response = self.inner.speed(self.speed * factor).ui(ui);
        #[cfg(windows)]
        if response.dragged_by(egui::PointerButton::Primary) { windows::begin(ui); windows::wrap(ui); }
        response
    }
}

pub fn raw_input(ctx: &egui::Context, raw: &mut egui::RawInput) {
    #[cfg(windows)] windows::correct(ctx, raw);
    #[cfg(not(windows))] let _ = (ctx, raw);
}

#[cfg(windows)]
mod windows {
    use std::cell::Cell;
    use egui::{Pos2, Vec2};
    #[derive(Clone, Copy)] struct Drag {
        origin: Pos2, physical: Pos2, logical: Pos2,
        pending: Option<Vec2>, viewport: egui::ViewportId,
    }
    thread_local! { static ACTIVE: Cell<Option<Drag>> = const { Cell::new(None) }; }
    pub fn begin(ui: &egui::Ui) {
        if ACTIVE.with(|p| p.get().is_some()) { return; }
        if let Some((origin, point)) = ui.input(|i| Some((i.pointer.press_origin()?, i.pointer.latest_pos()?))) {
            ACTIVE.with(|p| p.set(Some(Drag { origin, physical: point, logical: point, pending: None, viewport: ui.ctx().viewport_id() })));
        }
    }
    pub fn wrap(ui: &egui::Ui) {
        let Some(mut drag) = ACTIVE.with(|p| p.get()) else { return };
        if drag.viewport != ui.ctx().viewport_id() || drag.pending.is_some() { return; }
        let delta = ui.input(|i| i.pointer.delta());
        let Some((origin, size)) = ui.input(|i| {
            let v = i.viewport();
            Some((v.inner_rect?.min, v.monitor_size?))
        }) else { return };
        let point = origin + drag.physical.to_vec2();
        let mut dest = point;
        if point.x <= 1.0 && delta.x < 0.0 { dest.x = size.x - 3.0; }
        else if point.x >= size.x - 1.0 && delta.x > 0.0 { dest.x = 2.0; }
        if point.y <= 1.0 && delta.y < 0.0 { dest.y = size.y - 3.0; }
        else if point.y >= size.y - 1.0 && delta.y > 0.0 { dest.y = 2.0; }
        if dest == point { return; }
        let shift = dest - point;
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::CursorPosition(drag.physical + shift));
        drag.pending = Some(shift);
        ACTIVE.with(|p| p.set(Some(drag)));
        ui.ctx().request_repaint();
    }
    fn advance(drag: &mut Drag, point: Pos2) {
        let mut delta = point - drag.physical;
        if let Some(shift) = drag.pending {
            // Ignore only the actual crossing, not an earlier queued motion event.
            if delta.dot(shift) > shift.length_sq() * 0.5 {
                delta -= shift;
                drag.pending = None;
            }
        }
        drag.physical = point;
        drag.logical += delta;
    }
    pub fn correct(ctx: &egui::Context, raw: &mut egui::RawInput) {
        let Some(mut drag) = ACTIVE.with(|p| p.get()) else { return };
        if raw.viewport_id != drag.viewport { return; }
        if !raw.focused { ACTIVE.with(|p| p.set(None)); return; }
        let previous = drag.logical;
        let mut released = false;
        // Both absolute pointer deltas and relative mouse motion must describe
        // the same continuous drag. Never expose the teleport to egui.
        raw.events.retain(|e| !matches!(e, egui::Event::MouseMoved(_)));
        for event in &mut raw.events {
            match event {
                egui::Event::PointerMoved(point) if !released => {
                    advance(&mut drag, *point);
                    *point = drag.logical;
                }
                egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, .. } => {
                    advance(&mut drag, *pos);
                    *pos = drag.logical;
                    released = true;
                }
                _ => {}
            }
        }
        raw.events.push(egui::Event::MouseMoved(drag.logical - previous));
        if released {
            ACTIVE.with(|p| p.set(None));
            ctx.send_viewport_cmd_to(drag.viewport, egui::ViewportCommand::CursorPosition(drag.origin));
            ctx.request_repaint();
        } else {
            ACTIVE.with(|p| p.set(Some(drag)));
            if drag.pending.is_some() { ctx.request_repaint(); }
        }
    }
}
