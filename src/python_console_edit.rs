//! Character offsets are Unicode scalar indices, matching egui's CCursor.
use super::*;

#[derive(Default, Clone)]
pub(super) struct Folds(pub Vec<usize>);

pub(super) struct Line {
    pub number: usize,
    pub at: usize,
    pub end: usize,
    pub block: bool,
    pub closed: bool,
}

pub(super) struct View {
    pub text: String,
    pub lines: Vec<Line>,
    // Each gap begins immediately after the visible header.
    gaps: Vec<(usize, usize)>,
}

impl View {
    pub fn new(source: &str, folds: &Folds) -> Self {
        let lines: Vec<_> = source.split('\n').collect();
        let mut ends = vec![0; lines.len()];
        let mut stack: Vec<(usize, usize)> = Vec::new();
        let mut last = 0;
        for (i, line) in lines.iter().enumerate() {
            let body = line.trim_start();
            if body.is_empty() { continue; }
            let indent = line[..line.len()-body.len()].chars().fold(0, |n,c| if c == '\t' { n + 8 - n % 8 } else { n + 1 });
            while let Some(&(start, level)) = stack.last() {
                if level < indent { break; }
                ends[start] = last;
                stack.pop();
            }
            if !body.starts_with('#') && (body.ends_with(':') || body.split('#').next().unwrap_or("").trim_end().ends_with(':')) {
                stack.push((i, indent));
            }
            last = i;
        }
        for (start, _) in stack { ends[start] = last; }
        let mut view = Self { text: String::new(), lines: Vec::new(), gaps: Vec::new() };
        let mut i = 0;
        let mut at = 0;
        while i < lines.len() {
            let block = ends[i] > i;
            let closed = block && folds.0.contains(&i);
            let end = at + lines[i].chars().count();
            view.lines.push(Line { number: i, at, end, block, closed });
            view.text.push_str(lines[i]);
            if closed {
                let hidden = lines[i+1..=ends[i]].iter().map(|s| 1 + s.chars().count()).sum();
                view.gaps.push((end, hidden));
                i = ends[i];
            }
            i += 1;
            if i < lines.len() { view.text.push('\n'); }
            at = end + 1;
        }
        view
    }

    pub fn folded(&self) -> bool { !self.gaps.is_empty() }

    pub fn full(&self, at: usize) -> usize {
        at + self.gaps.iter().filter(|&&(p,_)| p < at).map(|&(_,n)| n).sum::<usize>()
    }

    pub fn range(&self, r: (usize, usize)) -> (usize, usize) {
        let mut end = self.full(r.1);
        if r.0 != r.1 && r.1 == self.lines.last().map_or(0, |l| l.end)
            && let Some(&(p, n)) = self.gaps.last() && p == r.1 { end += n; }
        (self.full(r.0), end)
    }

    pub fn visible(&self, mut at: usize) -> usize {
        for &(p, n) in &self.gaps {
            if at <= p { break; }
            at = at.saturating_sub(n).max(p);
        }
        at
    }
}

pub(super) fn select(ui: &Ui, id: Id, a: usize, b: usize) {
    use egui::text::{CCursor, CCursorRange};
    let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
    state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(a), CCursor::new(b))));
    state.store(ui.ctx(), id);
    ui.memory_mut(|m| m.request_focus(id));
}

pub(super) fn comment(text: &mut String, range: (usize, usize), inline: bool) -> (usize, usize) {
    let (a, b) = range;
    let start = char_byte(text, a);
    if inline {
        let count = if text[start..].starts_with("# ") { 2 } else if text[start..].starts_with('#') { 1 } else { 0 };
        text.replace_range(start..start+count, if count == 0 { "# " } else { "" });
        return (a, a);
    }
    let left = text[..start].rfind('\n').map_or(0, |i| i+1);
    let end = char_byte(text, b);
    let stop = if a != b && text[..end].ends_with('\n') { end-1 } else { end };
    let right = text[stop..].find('\n').map_or(text.len(), |n| stop+n);
    let lines: Vec<_> = text[left..right].split('\n').collect();
    let uncomment = lines.iter().any(|l| l.trim_start().starts_with('#')) && lines.iter().all(|l| l.trim_start().starts_with('#') || (lines.len()>1 && l.trim().is_empty()));
    let skip_empty = lines.len() > 1 && lines.iter().any(|l| !l.trim().is_empty());
    let mut result = String::new();
    let mut cursor = a;
    for (i, line) in lines.iter().enumerate() {
        if i > 0 { result.push('\n'); }
        let body = line.trim_start();
        let indent = &line[..line.len()-body.len()];
        result.push_str(indent);
        if skip_empty && body.is_empty() { continue; }
        let count = if uncomment { if body.starts_with("# ") { 2 } else { 1 } } else { 0 };
        if !uncomment { result.push_str("# "); }
        result.push_str(&body[count..]);
        if a == b {
            let marker = text[..left].chars().count() + indent.chars().count();
            if a >= marker { cursor = if uncomment { a.saturating_sub(count).max(marker) } else { a+2 }; }
        }
    }
    text.replace_range(left..right, &result);
    if a == b { (cursor, cursor) } else {
        let first = text[..left].chars().count();
        (first, first + result.chars().count())
    }
}

pub(super) fn font(ui: &Ui, area: Rect) -> FontId {
    let key = field_id(ui.ctx(), "font_size");
    let mut font = editor_font();
    font.size = ui.data(|d| d.get_temp::<f32>(key)).unwrap_or(FONT);
    if ui.rect_contains_pointer(area) {
        ui.input_mut(|state| {
            state.events.retain(|event| {
                if let egui::Event::MouseWheel { delta, modifiers, .. } = event
                    && (modifiers.ctrl || modifiers.command) && delta.y != 0.0 {
                    font.size = (font.size + delta.y.signum()).clamp(8.0, 48.0);
                    return false;
                }
                true
            });
        });
        ui.data_mut(|d| d.insert_temp(key, font.size));
    }
    font
}
