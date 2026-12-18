//! Clipboard event normalization shared by text editors, independent of Python.
/// egui-winit normally sends clipboard events, not Ctrl+C/X/V key presses.
/// Also accept raw Ctrl/Cmd keys (e.g. a platform backend or scripted input).
/// Leave actual edits to TextEdit so its cursor and undo history stay consistent.
pub(crate) fn normalize_edit_events(events: &mut Vec<egui::Event>, read_only: bool, mut clipboard: impl FnMut() -> Option<String>) {
    use egui::{Event, Key};
    if events.is_empty() { return; }
    let has_copy = events.iter().any(|e| matches!(e, Event::Copy));
    let has_cut = events.iter().any(|e| matches!(e, Event::Cut));
    let has_paste = events.iter().any(|e| matches!(e, Event::Paste(_)));
    let mut normalized = Vec::with_capacity(events.len());
    for mut event in std::mem::take(events) {
        if let Event::Key { key, pressed: true, modifiers, .. } = &mut event
            && (modifiers.command || (!cfg!(target_os = "macos") && modifiers.ctrl)) && !modifiers.alt
        {
            if !modifiers.shift {
                match *key {
                    Key::C => { if !has_copy { normalized.push(Event::Copy); } continue; }
                    Key::X => { if !has_cut && !read_only { normalized.push(Event::Cut); } continue; }
                    Key::V => {
                        if !has_paste && !read_only && let Some(text) = clipboard() {
                            normalized.push(Event::Paste(text.replace("\r\n", "\n").replace('\r', "\n")));
                        }
                        continue;
                    }
                    _ => {}
                }
            }
            if matches!(*key, Key::A | Key::Z | Key::Y | Key::Enter | Key::L) {
                modifiers.command = true;
            }
        }
        if read_only && matches!(&event, Event::Cut | Event::Paste(_)) { continue; }
        normalized.push(event);
    }
    *events = normalized;
}

pub(crate) fn prepare_text_keys(ui: &egui::Ui, id: egui::Id, read_only: bool) {
    if ui.memory(|m| m.has_focus(id)) {
        use egui::{Event, Key};
        ui.input_mut(|i| {
            // Some platform/menu integrations have already consumed the logical
            // shortcut. Recover its original clipboard payload only for this field.
            for event in &i.raw.events {
                let missing = match event {
                    Event::Copy => !i.events.iter().any(|e| matches!(e, Event::Copy)),
                    Event::Cut => !i.events.iter().any(|e| matches!(e, Event::Cut)),
                    Event::Paste(_) => !i.events.iter().any(|e| matches!(e, Event::Paste(_))),
                    Event::Key { key, physical_key, modifiers, pressed: true, .. }
                        if (modifiers.command || modifiers.ctrl) && !modifiers.alt &&
                           matches!(physical_key.unwrap_or(*key), Key::C | Key::X | Key::V | Key::Slash) =>
                        !i.events.iter().any(|e| matches!(e, Event::Key { key: k, pressed: true, .. } if k == key)),
                    _ => false,
                };
                if missing { i.events.push(event.clone()); }
            }
            for event in &mut i.events {
                if let Event::Key { key, physical_key: Some(code), modifiers, .. } = event
                    && (modifiers.command || modifiers.ctrl) && !modifiers.alt && !modifiers.shift
                    && matches!(*code, Key::C | Key::X | Key::V | Key::Slash)
                    && !matches!(*key, Key::C | Key::X | Key::V | Key::Slash) {
                    *key = *code;
                }
            }
            normalize_edit_events(&mut i.events, read_only, crate::platform::clipboard_text);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Key, Modifiers};
    fn key(key: Key) -> Event {
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND }
    }
    #[test]
    fn raw_and_native_clipboard_events_are_not_duplicated() {
        let mut events = vec![key(Key::C), Event::Copy, key(Key::V)];
        normalize_edit_events(&mut events, false, || Some("a\r\nb".into()));
        assert!(matches!(events.as_slice(), [Event::Copy, Event::Paste(text)] if text == "a\nb"));
        let mut events = vec![key(Key::X), key(Key::V), key(Key::C)];
        normalize_edit_events(&mut events, true, || panic!("read-only clipboard"));
        assert!(matches!(events.as_slice(), [Event::Copy]));
    }
}
