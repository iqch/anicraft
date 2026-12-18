//! Native two-pane Python editor and transcript. No second interpreter or Qt event loop.
use super::{ConsoleLine, HOST, python_error, trace, with_session};
use crate::{a11y::Named, app::App, theme::T};
use egui::{Color32, FontId, Id, Rect, Response, Stroke, Ui, pos2, vec2};
use egui::text::{LayoutJob, TextFormat};
use pyo3::prelude::*;
#[path = "python_console_workspace.rs"]
mod workspace;
use workspace::{Runtime, AUTOSAVE};
use std::cell::RefCell;
thread_local! { static WORKSPACE: RefCell<Option<Runtime>> = const { RefCell::new(None) }; }

fn editor_id(ctx: &egui::Context, tab: u64) -> Id { field_id(ctx, "editor").with(tab) }
fn editor_font() -> FontId { FontId::new(FONT, egui::FontFamily::Name("python-console-mono".into())) }

/// Called even when the console panel is hidden. No file IO when no drafts changed.
pub(crate) fn autosave(ctx: &egui::Context) {
    WORKSPACE.with(|cell| {
        if let Ok(mut slot) = cell.try_borrow_mut() && let Some(r) = slot.as_mut() && r.dirty {
            r.flush(false);
            if r.dirty { ctx.request_repaint_after(AUTOSAVE.saturating_sub(r.last_attempt.elapsed())); }
        }
    });
}
pub(crate) fn finish() {
    WORKSPACE.with(|cell| {
        if let Ok(mut slot) = cell.try_borrow_mut() && let Some(r) = slot.as_mut() && !r.flush(true) {
            eprintln!("Python console: {}", r.warning.as_deref().unwrap_or("profile save failed"));
        }
    });
}


const FONT: f32 = 13.0;
const MAX_TRANSCRIPT_BYTES: usize = 512 * 1024;
const MAX_EDITOR_BYTES: usize = 4 * 1024 * 1024;

/// The console is a singleton panel; use a stable identity per native viewport,
/// independent of the surrounding dock/tab strip and toolbar wrapping.
fn field_id(ctx: &egui::Context, field: &'static str) -> Id {
    Id::NULL.with(("anicraft_python_console", ctx.viewport_id(), field))
}

pub(crate) fn console_has_keyboard(ctx: &egui::Context) -> bool {
    let tab = WORKSPACE.with(|cell| cell.try_borrow().ok().and_then(|slot| slot.as_ref().map(|r| r.data.active)).unwrap_or(1));
    let editor = editor_id(ctx, tab);
    let output = field_id(ctx, "output");
    let path = field_id(ctx, "path");
    let preview = editor.with("preview");
    ctx.memory(|m| m.has_focus(editor) || m.has_focus(preview) || m.has_focus(output) || m.has_focus(path))
}

use crate::text_clipboard::prepare_text_keys;
#[cfg(test)]
use crate::text_clipboard::normalize_edit_events;

fn char_byte(text: &str, index: usize) -> usize {
    text.char_indices().nth(index).map_or(text.len(), |(at, _)| at)
}

fn selection(ui: &Ui, id: Id, text: &str) -> (usize, usize) {
    let n = text.chars().count();
    egui::TextEdit::load_state(ui.ctx(), id).and_then(|state| state.cursor.char_range())
        .map_or((n, n), |r| {
            let a = r.primary.index.0.min(n);
            let b = r.secondary.index.0.min(n);
            (a.min(b), a.max(b))
        })
}

fn selected_or_all(text: &str, range: (usize, usize)) -> &str {
    if range.0 == range.1 { text } else { &text[char_byte(text, range.0)..char_byte(text, range.1)] }
}

fn set_all(ui: &Ui, id: Id, n: usize) {
    if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), id) {
        state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(n))));
        state.store(ui.ctx(), id);
    }
    ui.memory_mut(|m| m.request_focus(id));
}

fn replace_selection(text: &mut String, range: (usize, usize), paste: &str) -> usize {
    let a = char_byte(text, range.0);
    let b = char_byte(text, range.1);
    text.replace_range(a..b, paste);
    range.0 + paste.chars().count()
}

pub(super) fn run_source(app: &mut App, source: &str) {
    if source.trim().is_empty() { return; }
    let source = source.replace("\r\n", "\n").replace('\r', "\n");
    if source.len() > MAX_EDITOR_BYTES {
        HOST.with(|h| super::push_line(&mut h.borrow_mut(), "Python source exceeds the console size limit".into(), true)); // i18n-exempt: console error
        return;
    }
    HOST.with(|cell| {
        let mut h = cell.borrow_mut();
        if !h.output_pending.is_empty() {
            let pending = std::mem::take(&mut h.output_pending);
            let error = h.output_pending_error;
            super::push_line(&mut h, pending, error);
        }
        // Echo the executed source, not the untouched editor contents.
        for (i, line) in source.lines().enumerate() {
            if h.output.len() >= 2000 { h.output.remove(0); }
            let prefix = if i == 0 { ">>> " } else { "... " };
            h.output.push(ConsoleLine { text: format!("{prefix}{}", line.chars().take(16384).collect::<String>()), error: false, prompt: true });
        }

    });
    // Never hold HOST or egui's input lock while invoking Python.
    with_session(app, || Python::attach(|py| {
        if let Err(err) = py.import("anicraft").and_then(|m| m.getattr("_console_run")?.call1((source,)).map(|_| ())) {
            python_error(err, py);
        }
    }));
}

fn text_format(color: Color32) -> TextFormat {
    TextFormat { font_id: FontId::monospace(FONT), color, ..Default::default() }
}

/// A lightweight lexer: it never changes source bytes (including Unicode), and
/// handles multiline strings/comments without invoking Python on every keystroke.
pub(super) fn python_job(source: &str, wrap: f32, dark: bool) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap;
    let normal = T.text;
    let keyword = if dark { Color32::from_rgb(199, 151, 249) } else { Color32::from_rgb(111, 45, 157) };
    let string = if dark { Color32::from_rgb(164, 211, 133) } else { Color32::from_rgb(39, 112, 53) };
    let comment = T.text_dim;
    let number = if dark { Color32::from_rgb(246, 183, 107) } else { Color32::from_rgb(153, 85, 18) };
    let builtin = if dark { Color32::from_rgb(112, 191, 241) } else { Color32::from_rgb(0, 90, 153) };
    let mut at = 0;
    let bytes = source.as_bytes();
    while at < bytes.len() {
        let start = at;
        let ch = source[at..].chars().next().unwrap();
        at += ch.len_utf8();
        let color = if ch == '#' {
            at = source[at..].find('\n').map_or(bytes.len(), |n| at + n);
            comment
        } else if matches!(ch, '\'' | '"') {
            let quote = ch as u8;
            let triple = bytes.get(at..at + 2).is_some_and(|b| b == [quote, quote]);
            if triple { at += 2; }
            while at < bytes.len() {
                if bytes[at] == b'\\' {
                    at += 1;
                    if at < bytes.len() { at += source[at..].chars().next().unwrap().len_utf8(); }
                } else if bytes[at] == quote && (!triple || bytes.get(at..at + 3).is_some_and(|b| b == [quote, quote, quote])) {
                    at += if triple { 3 } else { 1 };
                    break;
                } else if !triple && bytes[at] == b'\n' { break; }
                else { at += source[at..].chars().next().unwrap().len_utf8(); }
            }
            string
        } else if ch == '_' || ch.is_alphabetic() {
            while at < bytes.len() {
                let c = source[at..].chars().next().unwrap();
                if c != '_' && !c.is_alphanumeric() { break; }
                at += c.len_utf8();
            }
            match &source[start..at] {
                "False" | "None" | "True" | "and" | "as" | "assert" | "async" | "await" | "break" | "class" | "continue" | "def" | "del" | "elif" | "else" | "except" | "finally" | "for" | "from" | "global" | "if" | "import" | "in" | "is" | "lambda" | "nonlocal" | "not" | "or" | "pass" | "raise" | "return" | "try" | "while" | "with" | "yield" | "match" | "case" | "type" => keyword,
                "print" | "len" | "range" | "str" | "int" | "float" | "bool" | "list" | "dict" | "tuple" | "set" | "enumerate" | "zip" | "open" | "isinstance" | "super" | "self" | "Exception" => builtin,
                _ => normal,
            }
        } else if ch.is_ascii_digit() {
            while at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || matches!(bytes[at], b'_' | b'.')) { at += 1; }
            number
        } else {
            // Coalesce whitespace/punctuation to avoid a layout section per space.
            while at < bytes.len() {
                let c = source[at..].chars().next().unwrap();
                if matches!(c, '#' | '\'' | '"' | '_') || c.is_alphanumeric() { break; }
                at += c.len_utf8();
            }
            normal
        };
        let mut format = text_format(color);
        format.font_id = editor_font();
        job.append(&source[start..at], 0.0, format);
    }
    job
}

#[derive(Clone, Copy, Default)]
struct AnsiStyle {
    fg: Option<Color32>, bg: Option<Color32>, bold: bool, dim: bool,
    italic: bool, underline: bool, strike: bool, reverse: bool, hidden: bool,
}

fn palette(n: u16) -> Color32 {
    const BASIC: [[u8; 3]; 16] = [
        [25, 25, 25], [205, 49, 49], [13, 188, 121], [229, 229, 16],
        [36, 114, 200], [188, 63, 188], [17, 168, 205], [229, 229, 229],
        [102, 102, 102], [241, 76, 76], [35, 209, 139], [245, 245, 67],
        [59, 142, 234], [214, 112, 214], [41, 184, 219], [255, 255, 255],
    ];
    if n < 16 { let [r, g, b] = BASIC[n as usize]; Color32::from_rgb(r, g, b) }
    else if n < 232 {
        let v = n - 16;
        let c = |x: u16| if x == 0 { 0 } else { (55 + 40 * x) as u8 };
        Color32::from_rgb(c(v / 36), c(v / 6 % 6), c(v % 6))
    } else { Color32::from_gray((8 + (n.min(255) - 232) * 10) as u8) }
}

impl AnsiStyle {
    fn sgr(&mut self, params: &str) {
        let p: Vec<_> = params.split(';').map(|s| if s.is_empty() { Some(0) } else { s.parse::<u16>().ok() }).collect();
        let mut i = 0;
        while i < p.len() {
            match p[i] {
                Some(0) => *self = Self::default(),
                Some(1) => self.bold = true, Some(2) => self.dim = true,
                Some(3) => self.italic = true, Some(4 | 21) => self.underline = true,
                Some(7) => self.reverse = true, Some(8) => self.hidden = true, Some(9) => self.strike = true,
                Some(22) => { self.bold = false; self.dim = false; }
                Some(23) => self.italic = false, Some(24) => self.underline = false,
                Some(27) => self.reverse = false, Some(28) => self.hidden = false, Some(29) => self.strike = false,
                Some(n @ 30..=37) => self.fg = Some(palette(n - 30)),
                Some(n @ 90..=97) => self.fg = Some(palette(n - 90 + 8)),
                Some(n @ 40..=47) => self.bg = Some(palette(n - 40)),
                Some(n @ 100..=107) => self.bg = Some(palette(n - 100 + 8)),
                Some(39) => self.fg = None, Some(49) => self.bg = None,
                Some(n @ (38 | 48)) => {
                    let color = match p.get(i + 1).copied().flatten() {
                        Some(5) => { let c = p.get(i + 2).copied().flatten().filter(|v| *v <= 255).map(palette); i += 2; c }
                        Some(2) => {
                            let rgb = p.get(i + 2..i + 5).and_then(|v| match v { [Some(r), Some(g), Some(b)] if *r <= 255 && *g <= 255 && *b <= 255 => Some(Color32::from_rgb(*r as u8, *g as u8, *b as u8)), _ => None });
                            i += 4; rgb
                        }
                        _ => { i += 1; None }
                    };
                    if let Some(c) = color { if n == 38 { self.fg = Some(c); } else { self.bg = Some(c); } }
                }
                _ => {}
            }
            i += 1;
        }
    }

    fn format(self, error: bool) -> TextFormat {
        let default_fg = if error { Color32::from_rgb(255, 145, 145) } else { Color32::from_rgb(223, 229, 238) };
        let terminal_bg = Color32::from_rgb(25, 27, 32);
        let mut fg = self.fg.unwrap_or(default_fg);
        let mut bg = self.bg.unwrap_or(Color32::TRANSPARENT);
        if self.bold { fg = fg.gamma_multiply(1.25); }
        if self.dim { fg = fg.gamma_multiply(0.65); }
        if self.reverse { let effective_bg = self.bg.unwrap_or(terminal_bg); bg = fg; fg = effective_bg; }
        if self.hidden { fg = if bg == Color32::TRANSPARENT { terminal_bg } else { bg }; }
        TextFormat { color: fg, background: bg, italics: self.italic,
            underline: if self.underline { Stroke::new(1.0, fg) } else { Stroke::NONE },
            strikethrough: if self.strike { Stroke::new(1.0, fg) } else { Stroke::NONE },
            ..text_format(fg) }
    }
}

fn append_terminal(job: &mut LayoutJob, value: &str, style: AnsiStyle, error: bool) {
    let format = style.format(error);
    let mut start = 0;
    for (offset, ch) in value.char_indices() {
        // Unicode is retained in the selectable transcript. egui renders glyphs,
        // not multi-layer color emoji; tint common status symbols where available.
        let tint = if style.fg.is_none() && !style.reverse && !style.hidden { match ch {
            '✅' | '🐍' | '✔' | '🌿' => Some(Color32::from_rgb(85, 218, 120)),
            '❌' | '🛑' | '❗' => Some(Color32::from_rgb(244, 90, 90)),
            '⚠' | '💡' | '⭐' => Some(Color32::from_rgb(245, 193, 70)),
            '🔥' | '🎉' | '🚀' => Some(Color32::from_rgb(250, 133, 86)),
            _ => None,
        } } else { None };
        let emoji = matches!(ch as u32, 0x1f000..=0x1faff | 0x2600..=0x27bf);
        if tint.is_some() || emoji || (ch.is_control() && !matches!(ch, '\t' | '\n')) {
            if offset > start { job.append(&value[start..offset], 0.0, format.clone()); }
            if tint.is_some() || emoji {
                job.append(&value[offset..offset + ch.len_utf8()], 0.0, TextFormat { color: tint.unwrap_or(format.color), font_id: FontId::proportional(14.0), ..format.clone() });
            }
            start = offset + ch.len_utf8();
        }
    }
    if start < value.len() { job.append(&value[start..], 0.0, format); }
}

/// Strip terminal controls from the actual selectable text, applying SGR styles.
/// CSI and OSC control sequences that are not styling are consumed, not shown.
fn ansi_line(job: &mut LayoutJob, line: &str, style: &mut AnsiStyle, error: bool) {
    let bytes = line.as_bytes();
    let mut at = 0;
    while let Some(offset) = line[at..].find('\x1b') {
        let start = at + offset;
        append_terminal(job, &line[at..start], *style, error);
        let mut end = start + 1;
        match bytes.get(end) {
            Some(b'[') => {
                end += 1;
                let params = end;
                while end < bytes.len() && (0x20..=0x3f).contains(&bytes[end]) { end += 1; }
                if end == bytes.len() { return; }
                if (0x40..=0x7e).contains(&bytes[end]) {
                    if bytes[end] == b'm' { style.sgr(&line[params..end]); }
                    end += 1;
                }
            }
            Some(b']') | Some(b'P') | Some(b'_') | Some(b'^') | Some(b'X') => {
                end += 1;
                while end < bytes.len() {
                    if bytes[end] == 7 { end += 1; break; }
                    if bytes[end] == 27 && bytes.get(end + 1) == Some(&b'\\') { end += 2; break; }
                    end += 1;
                }
            }
            Some(c) if (0x40..=0x5f).contains(c) => end += 1,
            _ => {}
        }
        at = end;
    }
    append_terminal(job, &line[at..], *style, error);
}

fn transcript_job(rows: &[ConsoleLine]) -> LayoutJob {
    let mut job = LayoutJob::default();
    let mut style = AnsiStyle::default();
    let mut error_style = AnsiStyle::default();
    for (i, row) in rows.iter().enumerate() {
        if row.prompt {
            let (prefix, code) = row.text.split_at(4);
            job.append(prefix, 0.0, text_format(Color32::from_rgb(118, 170, 255)));
            append_terminal(&mut job, code, AnsiStyle::default(), false);
        } else {
            ansi_line(&mut job, &row.text, if row.error { &mut error_style } else { &mut style }, row.error);
        }
        if i + 1 < rows.len() { job.append("\n", 0.0, text_format(Color32::from_rgb(223, 229, 238))); }
    }
    job
}

fn snapshot() -> Vec<ConsoleLine> {
    HOST.with(|cell| {
        let h = cell.borrow();
        let mut bytes = h.output_pending.len();
        let mut rows = Vec::new();
        for row in h.output.iter().rev() {
            bytes += row.text.len() + 1;
            if bytes > MAX_TRANSCRIPT_BYTES { break; }
            rows.push(row.clone());
        }
        rows.reverse();
        if !h.output_pending.is_empty() {
            rows.push(ConsoleLine { text: h.output_pending.clone(), error: h.output_pending_error, prompt: false });
        }
        rows
    })
}

fn clear_output() {
    HOST.with(|cell| {
        let mut h = cell.borrow_mut();
        h.output.clear();
        h.output_pending.clear();
    });
}

#[path = "python_console_edit.rs"]
mod edit;

#[derive(Clone, Copy)]
enum EditorAction { Load, Save, Run, Copy, Cut, Paste, SelectAll, Comment, Inline, Expand }

fn editor(ui: &mut Ui, source: &mut String, tab: u64, action: Option<EditorAction>) -> (Option<String>, bool) {
    use egui::{Event, Key};
    let base = editor_id(ui.ctx(), tab);
    let fold_key = base.with("folds");
    let mut folds = ui.data(|d| d.get_temp::<edit::Folds>(fold_key)).unwrap_or_default();
    let mut view = edit::View::new(source, &folds);
    let folded_id = base.with("preview");
    let mut id = if view.folded() { folded_id } else { base };
    let pending = base.with("menu_action");
    let mut command = action.or_else(|| ui.data_mut(|d| d.remove_temp::<Option<EditorAction>>(pending).flatten()));
    let focused = ui.memory(|m| m.has_focus(id));
    prepare_text_keys(ui, id, false);
    let menu_range = base.with("menu_range");
    let current = view.range(selection(ui, id, &view.text));
    let before = if command.is_some() && action.is_none() {
        ui.data(|d| d.get_temp::<(usize,usize)>(menu_range)).unwrap_or(current)
    } else { current };
    let marker = base.with("inline_comment");
    let inline_at = ui.data(|d| d.get_temp::<usize>(marker));
    let mut paste = None;
    let mut typing = false;
    if focused {
        ui.input_mut(|input| {
            input.events.retain(|event| {
                match event {
                    Event::Copy => command = Some(EditorAction::Copy),
                    Event::Cut => command = Some(EditorAction::Cut),
                    Event::Paste(text) => { paste = Some(text.clone()); command = Some(EditorAction::Paste); }
                    Event::Key { key, physical_key, modifiers, pressed: true, .. }
                        if (modifiers.command || modifiers.ctrl) && !modifiers.alt &&
                           (*key == Key::Slash || *physical_key == Some(Key::Slash)) => {
                            command = Some(EditorAction::Comment);
                        }
                    Event::Key { key: Key::Enter, modifiers, pressed: true, .. }
                        if modifiers.command || modifiers.ctrl => command = Some(EditorAction::Run),
                    Event::Text(t) if matches!(command, Some(EditorAction::Comment)) && t == "/" => {}
                    Event::Key { key: Key::Backspace | Key::Delete | Key::Enter | Key::Tab | Key::Z | Key::Y, pressed: true, .. }
                    | Event::Text(_) | Event::Ime(_) => { typing = true; return true; }
                    _ => return true,
                }
                false
            });
        });
    }
    let run = matches!(command, Some(EditorAction::Run)).then(|| selected_or_all(source, before).to_owned());
    let mut changed = false;
    let original_lines = if view.folded() { source.bytes().filter(|&c| c == b'\n').count() } else { 0 };
    let mut next = None;
    if command.is_some() { ui.memory_mut(|m| m.request_focus(id)); }
    let expand = matches!(command, Some(EditorAction::Expand));
    let mut toggle = None;
    let mut range = before;
    match command {
        Some(EditorAction::Copy | EditorAction::Cut) => {
            if before.0 != before.1 || matches!(command, Some(EditorAction::Copy)) {
                ui.ctx().copy_text(selected_or_all(source, before).to_owned());
                if matches!(command, Some(EditorAction::Cut)) {
                    let at = replace_selection(source, before, "");
                    next = Some((at, at));
                }
            }
        }
        Some(EditorAction::Paste) => {
            if let Some(text) = paste.or_else(crate::platform::clipboard_text).filter(|s| !s.is_empty()) {
                let text = text.replace("\r\n", "\n").replace('\r', "\n");
                let at = replace_selection(source, before, &text);
                next = Some((at, at));
            }
        }
        Some(EditorAction::Comment | EditorAction::Inline) => {
            let inline = matches!(command, Some(EditorAction::Inline)) ||
                (before.0 == before.1 && inline_at == Some(before.0) && source[char_byte(source, before.0)..].starts_with('#'));
            let inserting = inline && !source[char_byte(source, before.0)..].starts_with('#');
            next = Some(edit::comment(source, before, inline));
            ui.data_mut(|d| {
                d.remove::<usize>(marker);
                if inserting { d.insert_temp(marker, before.0); }
            });
        }
        Some(EditorAction::SelectAll) => set_all(ui, id, view.text.chars().count()),
        _ => {}
    }
    // Only the complete source may ever be mutable or enter the undo history.
    // Use a separate read-only TextEdit for a collapsed view.
    let editing = next.is_some() || typing;
    let restore = view.folded() && editing && !expand;
    let line_at = |at| view.lines[view.lines.partition_point(|l| view.full(l.at) <= at).saturating_sub(1)].number;
    let (start_line, end_line) = if restore { (line_at(before.0), line_at(before.1)) } else { (0, 0) };
    if view.folded() && (editing || expand) {
        id = base;
        edit::select(ui, id, before.0, before.1);
        if expand { folds.0.clear(); }
        if next.is_none() { view = edit::View::new(source, &edit::Folds::default()); }
    }
    if let Some((a,b)) = next {
        edit::select(ui, id, a, b);
        changed = true;
        view = edit::View::new(source, &edit::Folds::default());
    }
    let area = ui.available_rect_before_wrap();
    let font = edit::font(ui, area);
    let mut layouter = |ui: &Ui, buf: &dyn egui::TextBuffer, wrap: f32| {
        let mut job = python_job(buf.as_str(), wrap, T.dark);
        for section in &mut job.sections { section.format.font_id.size = font.size; }
        ui.fonts_mut(|f| f.layout_job(job))
    };
    ui.painter().rect_filled(area, 2.0, T.field);
    let mut caret = None;
    let response: Response = ui.scope(|ui| {
        ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
        egui::ScrollArea::vertical().id_salt(("python_editor_scroll", tab)).auto_shrink([false, false])
            .max_height(area.height().max(1.0)).show(ui, |ui| {
                let gutter = 23.0 + font.size * 0.65 * view.lines.last().map_or(2, |l| (l.number+1).to_string().len().max(2)) as f32;
                let left = ui.cursor().left();
                let width = (ui.available_width() - gutter).max(1.0);
                let mut preview = view.text.as_str();
                let field = if view.folded() { egui::TextEdit::multiline(&mut preview) } else { egui::TextEdit::multiline(&mut *source) };
                let output = ui.horizontal_top(|ui| {
                    ui.add_space(gutter);
                    field.id(id).code_editor().font(font.clone())
                        .frame(egui::Frame::NONE).margin(egui::Margin::same(4)).desired_width(width)
                        .desired_rows(12).min_size(vec2(width, (area.height()-8.0).max(0.0)))
                        .layouter(&mut layouter).hint_text(tr!("Python script")).show(ui)
                }).inner;
                let height = ui.fonts_mut(|f| f.row_height(&font));
                let pos = |i| output.galley.pos_from_cursor(egui::text::CCursor::new(i)).translate(output.galley_pos.to_vec2());
                if output.response.has_focus() && let Some(r) = output.cursor_range {
                    let rect = output.galley.pos_from_cursor(r.primary).translate(output.galley_pos.to_vec2());
                    caret = Some((rect, height, ui.clip_rect()));
                }
                if !output.response.changed() {
                    let clip = ui.clip_rect();
                    let first = view.lines.partition_point(|line| pos(line.at).bottom() < clip.top() - height);
                    for line in &view.lines[first..] {
                        let y = pos(line.at).top() + height * 0.5;
                        if y > clip.bottom()+height { break; }
                        let x = left + gutter - 18.0;
                        ui.painter().text(pos2(x-2.0, y), egui::Align2::RIGHT_CENTER, (line.number+1).to_string(),
                            FontId::monospace(font.size * 0.9), T.text_dim);
                        if !line.block { continue; }
                        let button = Rect::from_center_size(pos2(x+9.0, y), vec2(17.0, height));
                        let hit = ui.interact(button, base.with(("fold", line.number)), egui::Sense::click());
                        ui.painter().text(button.center(), egui::Align2::CENTER_CENTER, if line.closed { "+" } else { "−" },
                            FontId::monospace(font.size), if hit.hovered() { T.accent } else { T.text });
                        if hit.clicked() { toggle = Some(line.number); }
                        if line.closed {
                            let end = pos(line.end);
                            let w = font.size * 1.9;
                            let rect = Rect::from_min_size(pos2((end.left()+6.0).min(output.response.rect.right()-w-2.0), end.top()), vec2(w,height));
                            ui.painter().rect_filled(rect, 3.0, T.field);
                            ui.painter().rect_stroke(rect, 3.0, Stroke::new(1.0, T.accent), egui::StrokeKind::Inside);
                            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "…", FontId::proportional(font.size), T.text);
                            if ui.interact(rect, base.with(("expand",line.number)), egui::Sense::click()).clicked() { toggle = Some(line.number); }
                        }
                    }
                }
                <Response as Clone>::clone(&output.response).named(tr!("Python script"))
            }).inner
    }).inner;
    if response.secondary_clicked() {
        ui.data_mut(|d| d.insert_temp(menu_range, before));
    }
    response.context_menu(|ui| {
        for (name, act) in [
            ("Cut    Ctrl+X", EditorAction::Cut), ("Copy    Ctrl+C", EditorAction::Copy),
            ("Paste    Ctrl+V", EditorAction::Paste), ("Select all    Ctrl+A", EditorAction::SelectAll),
            ("Toggle line comment    Ctrl+/", EditorAction::Comment),
            ("Toggle comment at cursor", EditorAction::Inline), ("Expand all", EditorAction::Expand),
        ] {
            if ui.button(name).clicked() {
                ui.data_mut(|d| d.insert_temp(pending, Some(act)));
                ui.close();
                ui.ctx().request_repaint();
            }
        }
    });
    ui.painter().rect_stroke(area, 2.0, Stroke::new(1.0, if response.has_focus() { T.accent } else { T.separator }), egui::StrokeKind::Inside);
    if let Some((rect, height, clip)) = caret {
        let color = if T.dark { Color32::WHITE } else { Color32::BLACK };
        let painter = ui.painter().with_clip_rect(area.intersect(clip));
        painter.line_segment([rect.left_top(), pos2(rect.left(), rect.top() + rect.height().max(height))], Stroke::new(2.0, color));
    }
    if restore || toggle.is_some() {
        if restore {
            range = selection(ui, base, source);
            let count = source.bytes().filter(|&c| c == b'\n').count();
            let shift = count as isize - original_lines as isize;
            folds.0.retain_mut(|n| {
                if *n > end_line { *n = n.saturating_add_signed(shift); true } else { *n < start_line }
            });
        }
        if let Some(n) = toggle {
            if folds.0.contains(&n) { folds.0.retain(|&v| v != n); } else { folds.0.push(n); }
        }
        let new = edit::View::new(source, &folds);
        let target = if new.folded() { folded_id } else { base };
        edit::select(ui, target, new.visible(range.0), new.visible(range.1));
        ui.ctx().request_repaint();
    }
    ui.data_mut(|d| d.insert_temp(fold_key, folds));
    (run, changed || response.changed())
}

fn output(ui: &mut Ui) {
    let id = field_id(ui.ctx(), "output");
    prepare_text_keys(ui, id, true);
    let rows = snapshot();
    let font_size = edit::font(ui, ui.available_rect_before_wrap()).size;
    let mut job = transcript_job(&rows);
    for section in &mut job.sections { section.format.font_id.size = font_size; }
    let range = selection(ui, id, &job.text);
    let mut clear = ui.memory(|m| m.has_focus(id)) && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::L));
    let mut all = false;
    ui.horizontal_wrapped(|ui| {
        if ui.small_button(tr!("Copy")).on_hover_text("Ctrl+C").clicked() { ui.ctx().copy_text(selected_or_all(&job.text, range).to_owned()); ui.memory_mut(|m| m.request_focus(id)); }
        if ui.small_button(tr!("Copy all")).clicked() { ui.ctx().copy_text(job.text.clone()); }
        if ui.small_button(tr!("Select all")).on_hover_text("Ctrl+A").clicked() { all = true; }
        clear |= ui.small_button(tr!("Clear output")).on_hover_text(tr!("Clear output; keep scripts and variables")).clicked();
    });
    if clear {
        clear_output();
        if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), id) {
            state.cursor.set_char_range(None);
            state.store(ui.ctx(), id);
        }
        ui.ctx().request_repaint();
        return;
    }
    ui.separator();
    let area = ui.available_rect_before_wrap();
    let mut plain = job.text.as_str(); // &str TextBuffer is immutable, but supports text selection and copying.
    let mut layouter = |ui: &Ui, _: &dyn egui::TextBuffer, wrap: f32| {
        let mut layout = job.clone();
        layout.wrap.max_width = wrap;
        ui.fonts_mut(|f| f.layout_job(layout))
    };
    ui.painter().rect_filled(area, 2.0, T.field);
    ui.scope(|ui| {
        ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
        egui::ScrollArea::vertical().id_salt("python_output_scroll").auto_shrink([false, false]).stick_to_bottom(true)
            .max_height(area.height().max(1.0)).show(ui, |ui| {
                let width = ui.available_width().max(1.0);
                ui.add(egui::TextEdit::multiline(&mut plain).id(id).font(FontId::monospace(font_size)).desired_width(width)
                    .frame(egui::Frame::NONE).margin(egui::Margin::same(4)).desired_rows(1)
                    .min_size(vec2(width, (area.height() - 8.0).max(0.0))).layouter(&mut layouter)).named(tr!("Python output"));
            });
    });
    ui.painter().rect_stroke(area, 2.0, Stroke::new(1.0, T.separator), egui::StrokeKind::Inside);
    if all { set_all(ui, id, plain.chars().count()); }
}

/// Change tab selection without leaking the previous tab's editor focus.
fn switch_tab(ui: &Ui, r: &mut Runtime, id: u64) {
    if r.data.active != id {
        let old = editor_id(ui.ctx(), r.data.active);
        ui.memory_mut(|m| { m.surrender_focus(old); m.surrender_focus(old.with("preview")); });
        r.data.active = id;
        r.dirty = true;
    }
}

/// Keep operations and script tabs on a single non-wrapping row.
fn editor_toolbar(ui: &mut Ui, r: &mut Runtime) -> Option<EditorAction> {
    let mut select = None;
    let mut close = None;
    let mut action = None;
    ui.horizontal(|ui| {
        ui.menu_button(tr!("Menu"), |ui| {
            if ui.add_enabled(r.data.can_add(), egui::Button::new(tr!("Load script"))).clicked() {
                action = Some(EditorAction::Load); ui.close();
            }
            if ui.button(tr!("Save script")).clicked() {
                action = Some(EditorAction::Save); ui.close();
            }
            ui.separator();
            for (label, command, hint) in [
                (tr!("Copy"), EditorAction::Copy, "Ctrl+C"),
                (tr!("Cut"), EditorAction::Cut, "Ctrl+X"),
                (tr!("Paste"), EditorAction::Paste, "Ctrl+V"),
                (tr!("Select all"), EditorAction::SelectAll, "Ctrl+A"),
            ] {
                if ui.button(label).on_hover_text(hint).clicked() { action = Some(command); ui.close(); }
            }
        });
        if ui.button(tr!("Run")).on_hover_text(tr!("Run selected text or the whole script (Ctrl+Enter)")).clicked() {
            action = Some(EditorAction::Run);
        }
        if ui.add_enabled(r.data.can_add(), egui::Button::new("+")).on_hover_text(tr!("New script")).clicked() {
            let old = r.data.active;
            if r.data.add(String::new(), None) {
                let new = r.data.active;
                r.data.active = old;
                switch_tab(ui, r, new);
                r.flush(true);
            }
        }
        egui::ScrollArea::horizontal().id_salt("python_script_tabs").auto_shrink([false, true]).show(ui, |ui| {
            ui.horizontal(|ui| {
                for script in &r.data.tabs {
                    ui.push_id(script.id, |ui| {
                        if ui.selectable_label(script.id == r.data.active, script.title()).clicked() { select = Some(script.id); }
                        if ui.small_button("×").on_hover_text(tr!("Close script")).clicked() { close = Some(script.id); }
                    });
                }
            });
        });
    });
    if let Some(id) = select { switch_tab(ui, r, id); }
    if let Some(id) = close {
        if r.data.tabs.iter().any(|s| s.id == id && s.needs_confirmation()) { r.closing = Some(id); }
        else { close_tab(ui, r, id); }
    }
    if let Some(id) = r.closing {
        ui.horizontal_wrapped(|ui| {
            ui.label(tr!("Delete this script from the console workspace?"));
            if ui.button(tr!("Discard")).clicked() { close_tab(ui, r, id); r.closing = None; }
            if ui.button(tr!("Cancel")).clicked() { r.closing = None; }
        });
    }
    action
}
fn close_tab(ui: &Ui, r: &mut Runtime, id: u64) {
    r.data.close(id);
    let field = editor_id(ui.ctx(), id);
    ui.memory_mut(|m| { m.surrender_focus(field); m.surrender_focus(field.with("preview")); });
    r.dirty = true;
    r.flush(true);
}

#[derive(Clone, Copy)]
enum FileAction { Load, Save }
#[cfg(not(target_os = "macos"))]
fn file_action(ui: &mut Ui, r: &mut Runtime, action: FileAction) {
    let name = r.data.tabs[r.data.index()].name.as_deref().unwrap_or("script.py");
    let picked = match action {
        FileAction::Load => crate::platform::native_file_dialog(|| crate::platform::file_picker().set_title(tr!("Load Python script")).add_filter("Python", &["py"]).pick_file()),
        FileAction::Save => crate::platform::native_file_dialog(|| crate::platform::file_picker().set_title(tr!("Save Python script")).add_filter("Python", &["py"]).set_file_name(name).save_file()),
    };
    if let Some(path) = picked { apply_file_action(ui, r, action, path); }
}
#[cfg(target_os = "macos")]
fn file_action(_ui: &mut Ui, r: &mut Runtime, action: FileAction) {
    r.picker = Some((action, r.data.active, String::new(), false));
}
#[cfg(target_os = "macos")]
fn path_entry(ui: &mut Ui, r: &mut Runtime) {
    let Some((action, tab, mut text, mut overwrite)) = r.picker.take() else { return; };
    if tab != r.data.active { return; }
    let mut accepted = false;
    let mut cancelled = false;
    ui.horizontal_wrapped(|ui| {
        ui.label(tr!("Python script path"));
        let id = field_id(ui.ctx(), "path");
        prepare_text_keys(ui, id, false);
        ui.add(egui::TextEdit::singleline(&mut text).id(id));
        if !matches!(action, FileAction::Load) { ui.checkbox(&mut overwrite, tr!("Overwrite existing file")); }
        accepted = ui.button(tr!("OK")).clicked();
        cancelled = ui.button(tr!("Cancel")).clicked();
    });
    if cancelled { return; }
    if accepted && !text.trim().is_empty() {
        let mut path = std::path::PathBuf::from(text.trim());
        if !matches!(action, FileAction::Load) && path.extension().is_none() { path.set_extension("py"); }
        if matches!(action, FileAction::Load) || !path.exists() || overwrite {
            apply_file_action(ui, r, action, path);
            return;
        }
    }
    r.picker = Some((action, tab, text, overwrite));
}
fn apply_file_action(ui: &mut Ui, r: &mut Runtime, action: FileAction, path: std::path::PathBuf) {
    let result = match action {
        FileAction::Load => workspace::load_script(&path).and_then(|source| {
            // Each import creates an independent application-owned buffer.
            let old = r.data.active;
            if !r.data.add(source, workspace::script_name(&path)) { return Err("Too many open scripts".into()); }
            let new = r.data.active;
            r.data.active = old;
            switch_tab(ui, r, new);
            r.flush(true);
            Ok(())
        }),
        FileAction::Save => workspace::save_script(&path, &r.data.tabs[r.data.index()].source),
    };
    if let Err(e) = result {
        HOST.with(|h| super::push_line(&mut h.borrow_mut(), format!("Python script: {e}"), true));
    }
}

fn editor_pane(ui: &mut Ui, r: &mut Runtime) -> Option<String> {
    let action = match editor_toolbar(ui, r) {
        Some(EditorAction::Load) => { file_action(ui, r, FileAction::Load); None }
        Some(EditorAction::Save) => { file_action(ui, r, FileAction::Save); None }
        other => other,
    };
    #[cfg(target_os = "macos")]
    path_entry(ui, r);
    if let Some(warning) = &r.warning { ui.colored_label(ui.visuals().error_fg_color, warning); }
    let index = r.data.index();
    let script = &mut r.data.tabs[index];
    let (run, changed) = editor(ui, &mut script.source, script.id, action);
    if changed { r.dirty = true; }
    if run.is_some() {
        // Persist the complete editor buffers before running even a selection.
        r.dirty = true;
        if !r.flush(true) {
            HOST.with(|h| super::push_line(&mut h.borrow_mut(), format!("Python run cancelled: {}", r.warning.as_deref().unwrap_or("profile save failed")), true));
            return None;
        }
    }
    run
}

/// Draw a horizontal splitter with separately clipped editor and transcript.
pub(crate) fn console(app: &mut App, ui: &mut Ui) {
    trace("console.enter");
    if std::env::var("ANICRAFT_REPL_SAFE_MODE").is_ok_and(|value| value == "1") {
        ui.label(tr!("Python REPL UI temporarily disabled for diagnostics; Python host remains active"));
        return;
    }
    let rect = ui.available_rect_before_wrap();
    if rect.width() < 20.0 || rect.height() < 20.0 { return; }
    let Some(run) = WORKSPACE.with(|cell| {
        let mut slot = cell.try_borrow_mut().ok()?;
        let r = slot.get_or_insert_with(Runtime::new);
        let gap = 8.0;
        let width = rect.width() - gap;
        let minimum = (width * 0.3).min(160.0);
        let split = (width * r.data.split).clamp(minimum, width - minimum);
        let grip = Rect::from_min_size(pos2(rect.left() + split, rect.top()), vec2(gap, rect.height()));
        let drag = ui.interact(grip, ui.scope_id().with("python_console_splitter"), egui::Sense::drag());
        if drag.dragged() && let Some(pos) = drag.interact_pointer_pos() {
            r.data.split = ((pos.x - rect.left() - gap * 0.5) / width).clamp(minimum / width, 1.0 - minimum / width);
            r.dirty = true;
            ui.ctx().request_repaint();
        }
        let hot = drag.hovered() || drag.dragged();
        drag.on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        ui.painter().rect_filled(grip.shrink2(vec2(2.0, 0.0)), 1.0, if hot { T.accent } else { T.separator });
        let left = Rect::from_min_max(rect.min, pos2(grip.left(), rect.bottom()));
        let mut left_ui = pane(ui, left, "python_left");
        let run = editor_pane(&mut left_ui, r);
        if r.dirty { ui.ctx().request_repaint_after_for(AUTOSAVE.saturating_sub(r.last_attempt.elapsed()), egui::ViewportId::ROOT); }
        Some((run, Rect::from_min_max(pos2(grip.right(), rect.top()), rect.max)))
    }) else { return; };
    // Never hold the workspace borrow during Python callbacks.
    if let Some(code) = run.0 {
        run_source(app, &code);
        ui.ctx().request_repaint();
        ui.ctx().request_repaint_of(egui::ViewportId::ROOT);
    }
    let mut right_ui = pane(ui, run.1, "python_right");
    output(&mut right_ui);
    ui.allocate_rect(rect, egui::Sense::hover());
    trace("console.exit");
}
fn pane(ui: &mut Ui, r: Rect, id: &'static str) -> Ui {
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::top_down(egui::Align::Min)).id_salt(id));
    child.set_clip_rect(r.intersect(ui.clip_rect()));
    child
}

#[cfg(test)]
mod tests {
    use super::*;
    fn command(key: egui::Key) -> egui::Event {
        egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND }
    }

    #[test]
    fn editor_id_and_keyboard_survive_multiple_frames() {
        use egui::{Event, Key, Modifiers, RawInput};
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx, None, None, &[]);
        let id = editor_id(&ctx, 1);
        assert_eq!(id, editor_id(&ctx, 1), "TextEdit must not get a new ID every frame");
        let mut script = String::from("print(1)");
        let frame = |script: &mut String, events: Vec<Event>, focus: bool| {
            let input = RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0,0.0),vec2(1000.0,640.0))), events, ..Default::default() };
            ctx.run_ui(input, |ui| {
                if focus {ui.memory_mut(|m| m.request_focus(id));}
                editor(ui, script, 1, None);
            })
        };
        let _ = frame(&mut script, vec![], true);
        let _ = frame(&mut script, vec![], false);
        assert!(console_has_keyboard(&ctx));
        let _ = frame(&mut script, vec![Event::Key {key:Key::End,physical_key:None,pressed:true,repeat:false,modifiers:Modifiers::NONE}], false);
        let _ = frame(&mut script, vec![Event::Key {key:Key::Enter,physical_key:None,pressed:true,repeat:false,modifiers:Modifiers::NONE}], false);
        assert!(script.contains('\n'), "Enter inserts a line break instead of losing the editor's focus");
        assert!(console_has_keyboard(&ctx));
    }

    #[test]
    fn console_clipboard_handles_native_and_raw_shortcuts_without_duplication() {
        use egui::{Event, Key};
        let mut events = vec![command(Key::C), Event::Copy, command(Key::X), command(Key::V), command(Key::A)];
        normalize_edit_events(&mut events, false, || Some("a\r\n🐍".into()));
        assert_eq!(events.len(), 4);
        assert!(matches!(&events[0], Event::Copy));
        assert!(matches!(&events[1], Event::Cut));
        assert!(matches!(&events[2], Event::Paste(text) if text == "a\n🐍"));
        assert!(matches!(&events[3], Event::Key { key: Key::A, modifiers, .. } if modifiers.command));
        let mut events = vec![command(Key::V), Event::Paste("native".into())];
        normalize_edit_events(&mut events, false, || panic!("must not read clipboard twice"));
        assert!(matches!(events.as_slice(), [Event::Paste(text)] if text == "native"));
    }

    #[test]
    fn transcript_accepts_copy_and_select_all_but_not_cut_or_paste() {
        use egui::{Event, Key};
        let mut events = vec![command(Key::X), Event::Cut, command(Key::V), Event::Paste("bad".into()), command(Key::C), command(Key::A)];
        normalize_edit_events(&mut events, true, || panic!("read-only"));
        assert!(matches!(events.as_slice(), [Event::Copy, Event::Key { key: Key::A, .. }]));
    }

    #[test]
    fn console_editor_handles_select_copy_paste_and_cut_in_egui() {
        use egui::{Event, Key, RawInput};
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx, None, None, &[]);
        let mut source = "print('🐍')".to_owned();
        let frame = |source: &mut String, events: Vec<Event>, focus: bool| {
            let input = RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 500.0))), events, ..Default::default() };
            ctx.run_ui(input, |ui| {
                if focus {
                    let id = editor_id(ui.ctx(), 1);
                    ui.memory_mut(|m| m.request_focus(id));
                }
                let _ = editor(ui, source, 1, None);
            })
        };
        let _ = frame(&mut source, vec![], true);
        let _ = frame(&mut source, vec![], false);
        assert!(console_has_keyboard(&ctx));
        let _ = frame(&mut source, vec![command(Key::A)], false);
        let out = frame(&mut source, vec![Event::Copy], false);
        assert!(out.platform_output.commands.iter().any(|c| matches!(c, egui::OutputCommand::CopyText(text) if text == "print('🐍')")));
        let _ = frame(&mut source, vec![Event::Paste("new text".into())], false);
        assert_eq!(source, "new text");
        let _ = frame(&mut source, vec![command(Key::A)], false);
        let out = frame(&mut source, vec![command(Key::X)], false);
        assert!(out.platform_output.commands.iter().any(|c| matches!(c, egui::OutputCommand::CopyText(text) if text == "new text")));
        assert!(source.is_empty());
    }

    #[test]
    fn compact_toolbar_actions_use_the_editor_selection() {
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx, None, None, &[]);
        let mut source = "print(1)\nprint(2)".to_owned();
        let mut executed = None;
        let input = || egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 500.0))), ..Default::default() };
        let _ = ctx.run_ui(input(), |ui| { let _ = editor(ui, &mut source, 1, None); });
        let _ = ctx.run_ui(input(), |ui| {
            let id = editor_id(ui.ctx(), 1);
            let mut state = egui::TextEdit::load_state(ui.ctx(), id).expect("editor state");
            state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(9), egui::text::CCursor::new(17))));
            state.store(ui.ctx(), id);
            executed = editor(ui, &mut source, 1, Some(EditorAction::Run)).0;
        });
        assert_eq!(executed.as_deref(), Some("print(2)"));
        let _ = ctx.run_ui(input(), |ui| { let _ = editor(ui, &mut source, 1, Some(EditorAction::SelectAll)); });
        let out = ctx.run_ui(input(), |ui| { let _ = editor(ui, &mut source, 1, Some(EditorAction::Copy)); });
        assert!(out.platform_output.commands.iter().any(|c| matches!(c, egui::OutputCommand::CopyText(text) if text == &source)));
        let _ = ctx.run_ui(input(), |ui| { let _ = editor(ui, &mut source, 1, Some(EditorAction::Cut)); });
        assert!(source.is_empty());
    }

    #[test]
    fn unicode_selection_and_replacement() {
        let mut s = "a🐍β\nlast".to_string();
        assert_eq!(selected_or_all(&s, (1, 3)), "🐍β");
        assert_eq!(selected_or_all(&s, (2, 2)), s);
        assert_eq!(replace_selection(&mut s, (1, 3), "✅"), 2);
        assert_eq!(s, "a✅\nlast");
    }
    #[test]
    fn syntax_highlighting_is_lossless() {
        let src = "def f(β):\n\t'''string\n🐍'''\n\t# comment\n\treturn 42 + β\n";
        assert_eq!(python_job(src, 500.0, true).text, src);
    }
    #[test]
    fn ansi_keeps_color_across_lines_and_removes_controls() {
        let row = |text: &str| ConsoleLine { text: text.into(), error: false, prompt: false };
        let job = transcript_job(&[row("\x1b[38;2;1;2;3mone"), row("two\x1b[0m\x1b[2J\x1b]0;title\x07🐍")]);
        assert_eq!(job.text, "one\ntwo🐍");
        assert_eq!(job.sections[0].format.color, Color32::from_rgb(1, 2, 3));
        assert!(job.sections.iter().any(|s| &job.text[s.byte_range.clone()] == "two" && s.format.color == Color32::from_rgb(1, 2, 3)));
    }
    #[test]
    fn ansi_background_and_reset() {
        let mut style = AnsiStyle::default();
        style.sgr("48;5;196;4;3");
        let f = style.format(false);
        assert_eq!(f.background, Color32::from_rgb(255, 0, 0));
        assert!(f.italics && f.underline.width > 0.0);
        style.sgr("0");
        assert_eq!(style.format(false).background, Color32::TRANSPARENT);
    }
}
