# AniCraft AC-R210 — Reference Editor growing after it opens

Base: AC-R209. One GUI source file plus `REVISION`; no engine/document changes.

## Observed regression

Reference Editor initially opens at the expected size but expands progressively during subsequent egui frames, until it fills much of the main window. This occurs especially after opening a source via the native file picker and displaying a new reference row.

## Cause in AC-R209

The list used `ScrollArea::auto_shrink([false, false])` together with `ui.set_min_width(ui.available_width())`. This gives the scroll area's current width back to the layout as a new minimum, allowing a self-amplifying size negotiation across frames. The unbounded full source path in a button's `right_text` could also influence the minimum desired width. The outer `egui::Window` had `default_width`/`default_height` but no upper limit: *default* dimensions are not *maximum* dimensions.

## Correction

1. Remove the inner self-referential `set_min_width(ui.available_width())`. Capture a bounded width before entering ScrollArea, reserve the scrollbar lane, and use exactly that width within it. Permit the list to shrink vertically.
2. Truncate only the displayed path caption to a finite character budget based on row width. The complete path remains unchanged in the data and is still available in the tooltip and edit field.
3. Keep the window user-resizable but add responsive maximum width/height (920×620 logical points on a large viewport, less for smaller viewports). Keep the normal default around 720×440 points.
4. Add regressions covering bounded editor dimensions, long-path captions, and repeated egui layout passes with many long rows.

## Changed files

- `REVISION`: `AC-R210`.
- `src/references_editor.rs`: layout bounds, finite list geometry, abbreviated caption, regression tests.
- `docs/progress/2026-12-10-ac-r210-reference-editor-layout.md`: this note.

## Verification

Static source checks and ZIP integrity were performed in the authoring environment. Cargo/Rust GUI and automated tests were not run here; the changes must be compiled and interactively verified on Windows. Open Reference Editor, select a reference, and monitor its dimensions for several seconds; opening another source, toggling import scenes, and switching selections must not gradually enlarge the window. Manual user resizing must still work within the bounds.
