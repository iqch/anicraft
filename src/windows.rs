//! Shared desktop dialog host and embedded fallback.
/// Where the area below the menu bar is kept for this frame.
fn key() -> egui::Id {
    egui::Id::unique("anicraft_work_area")
}

/// Records the work area: the window's content below the menu bar (`bar_bottom`).
pub fn set_work_area(ctx: &egui::Context, bar_bottom: f32) {
    let mut r = ctx.content_rect();
    if bar_bottom.is_finite() {
        r.min.y = bar_bottom.clamp(r.min.y, r.max.y);
    }
    ctx.data_mut(|d| d.insert_temp(key(), r));
}

/// The area floating windows stay in (the whole window before the menu bar has been laid out).
pub fn work_area(ctx: &egui::Context) -> egui::Rect {
    ctx.data(|d| d.get_temp::<egui::Rect>(key())).unwrap_or_else(|| ctx.content_rect())
}

/// Embedded windows are retained for the web, headless mode and explicit in-editor docking.
pub fn embedded(ctx: &egui::Context, title: impl Into<egui::WidgetText>) -> egui::Window<'static> {
    egui::Window::new(title).constrain_to(work_area(ctx))
}

pub struct Dialog<'a> {
    fallback: egui::Window<'a>,
    title: String,
    id: egui::Id,
    open: Option<&'a mut bool>,
    size: egui::Vec2,
    min: egui::Vec2,
    modal: bool,
}

pub fn new<'a>(ctx: &egui::Context, title: impl Into<egui::WidgetText>) -> Dialog<'a> {
    let widget: egui::WidgetText = title.into();
    let title = widget.text().to_string();
    Dialog {
        fallback: egui::Window::new(widget).constrain_to(work_area(ctx)),
        id: egui::Id::unique(("dialog", &title)), title, open: None,
        size: egui::vec2(510., 400.), min: egui::vec2(260., 120.), modal: false,
    }
}

pub fn owned(builder: egui::ViewportBuilder, id: egui::ViewportId, title: &str, modal: bool) -> egui::ViewportBuilder {
    #[cfg(all(windows, feature="python"))]
    if crate::win_tool_windows::root() != 0 {
        return builder.with_title(crate::win_tool_windows::register(id, title, modal));
    }
    let _ = (id, title, modal);
    builder
}

fn native(ctx: &egui::Context) -> bool {
    #[cfg(all(windows, feature="python"))]
    if !ctx.embed_viewports() && crate::win_tool_windows::root() != 0 { return true; }
    let _ = ctx;
    false
}

impl<'a> Dialog<'a> {
    pub fn modal(mut self) -> Self { self.modal = true; self }
    pub fn id(mut self, id: egui::Id) -> Self { self.id=id; self.fallback=self.fallback.id(id); self }
    pub fn open(mut self, flag: &'a mut bool) -> Self { self.open=Some(flag); self }
    pub fn collapsible(mut self, b: bool) -> Self { self.fallback=self.fallback.collapsible(b); self }
    pub fn resizable(mut self, b: bool) -> Self { self.fallback=self.fallback.resizable(b); self }
    pub fn pivot(mut self, a: egui::Align2) -> Self { self.fallback=self.fallback.pivot(a); self }
    pub fn default_pos(mut self, p: egui::Pos2) -> Self { self.fallback=self.fallback.default_pos(p); self }
    pub fn anchor(mut self, a: egui::Align2, v: impl Into<egui::Vec2>) -> Self { self.fallback=self.fallback.anchor(a,v.into()); self }
    pub fn default_size(mut self, v: impl Into<egui::Vec2>) -> Self { self.size=v.into(); self.fallback=self.fallback.default_size(self.size); self }
    pub fn default_width(mut self, w:f32) -> Self { self.size.x=w+24.; self.fallback=self.fallback.default_width(w); self }
    pub fn default_height(mut self, h:f32) -> Self { self.size.y=h+24.; self.fallback=self.fallback.default_height(h); self }
    pub fn min_size(mut self, v: impl Into<egui::Vec2>) -> Self { self.min=v.into(); self.fallback=self.fallback.min_size(self.min); self }
    pub fn min_width(mut self, w:f32) -> Self { self.min.x=w; self.fallback=self.fallback.min_width(w); self }
    pub fn max_width(mut self, w:f32) -> Self { self.fallback=self.fallback.max_width(w); self }
    pub fn max_height(mut self, h:f32) -> Self { self.fallback=self.fallback.max_height(h); self }
    #[cfg(test)]
    fn current_pos(mut self, p:egui::Pos2) -> Self { self.fallback=self.fallback.current_pos(p); self }

    pub fn show<R>(mut self, ctx:&egui::Context, body:impl FnOnce(&mut egui::Ui)->R) -> Option<egui::InnerResponse<Option<R>>> {
        if !native(ctx) {
            if let Some(flag)=self.open { self.fallback=self.fallback.open(flag); }
            return self.fallback.show(ctx,body);
        }
        if self.open.as_deref()==Some(&false) { return None; }
        let id=egui::ViewportId::from_hash_of(("anicraft_dialog",ctx.viewport_id(),self.id));
        let builder=egui::ViewportBuilder::default().with_title(self.title.clone())
            .with_inner_size(self.size.max(self.min)).with_min_inner_size(self.min).with_resizable(true);
        // Keep the initial placement stable when the parent moves or is resized.
        let placement=self.id.with(("dialog_origin",ctx.viewport_id()));
        let pos=ctx.data(|d|d.get_temp::<egui::Pos2>(placement)).or_else(||{
            let r=ctx.input(|i|i.viewport().inner_rect)?;
            let p=r.center()-self.size*0.5;
            ctx.data_mut(|d|d.insert_temp(placement,p));
            Some(p)
        });
        let builder=if let Some(p)=pos {builder.with_position(p)} else {builder};
        let builder=owned(crate::platform::secondary_window(builder),id,&self.title,self.modal);
        let _pause=(ctx.viewport_id()==egui::ViewportId::ROOT).then(crate::gpu_stage::paused);
        let parent=ctx.viewport_id();
        let mut draw=Some(body);
        ctx.show_viewport_immediate(id,builder,|ui,_|{
            let body=draw.take()?;
            let close=ui.input(|i|i.viewport().close_requested());
            if close {
                if let Some(flag)=self.open.as_deref_mut(){*flag=false;}
                ui.ctx().request_repaint_of(parent);
            }
            let response=egui::CentralPanel::default().show(ui,|ui|{
                egui::ScrollArea::both().auto_shrink([false,false]).show(ui,|ui|Some(body(ui))).inner
            });
            if ui.input(|i|!i.events.is_empty()){ui.ctx().request_repaint_of(parent);}
            Some(response)
        })
    }
}

pub fn cancelled(ui:&egui::Ui)->bool {
    let child=ui.ctx().viewport_id()!=egui::ViewportId::ROOT;
    ui.input(|i|i.key_pressed(egui::Key::Escape) ||
        (child && i.viewport().close_requested()))
}

/// Consume keys where the dialog has focus, including when hosted by a floating panel.
pub fn question(ctx:&egui::Context,id:egui::Id,title:&str,size:[f32;2],body:impl FnOnce(&mut egui::Ui))->(bool,bool) {
    let mut keys=(false,false);
    let content=|ui:&mut egui::Ui|{
        body(ui);
        let close=ui.ctx().viewport_id()!=egui::ViewportId::ROOT && ui.input(|i|i.viewport().close_requested());
        keys=ui.input_mut(|i|(close || i.consume_key(egui::Modifiers::NONE,egui::Key::Escape),
            i.consume_key(egui::Modifiers::NONE,egui::Key::Enter)));
    };
    if native(ctx) {
        new(ctx,title).id(id).modal().default_size(size).show(ctx,content);
    } else {
        egui::Modal::new(id).show(ctx,content);
    }
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs one frame of a 800 × 600 window with a 24 px bar, a window asked to sit at the very
    /// top, and returns where it was drawn.
    fn frame(ctx: &egui::Context, at: egui::Pos2) -> egui::Rect {
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))), ..Default::default() };
        let mut shown = egui::Rect::NOTHING;
        let mut out = ctx.run_ui(input, |ui| {
            let ctx = ui.ctx().clone();
            set_work_area(&ctx, 24.0);
            if let Some(r) = new(&ctx, "Custom Ease").id(egui::Id::unique("t")).current_pos(at).show(&ctx, |ui| {
                ui.label("graph");
            }) {
                shown = r.response.rect;
            }
        });
        out.textures_delta.clear();
        shown
    }

    #[test]
    fn windows_never_open_over_the_menu_bar() {
        let ctx = egui::Context::default();
        for at in [egui::pos2(100.0, 0.0), egui::pos2(100.0, -50.0), egui::pos2(-20.0, 10.0)] {
            let r = frame(&ctx, at);
            let r = frame(&ctx, at).union(r);
            assert!(r.min.y >= 24.0 - 0.5, "{at:?} → {r:?}");
            assert!(r.min.x >= -0.5);
        }
        // Lower down, a window stays where it was put.
        let lower = egui::Context::default();
        frame(&lower, egui::pos2(100.0, 200.0));
        let r = frame(&lower, egui::pos2(100.0, 200.0));
        assert!((r.min.y - 200.0).abs() < 1.0, "{r:?}");
        // Before a bar was laid out, the whole window is the area.
        assert_eq!(work_area(&egui::Context::default()), egui::Context::default().content_rect());
    }
}
