# AniCraft AC-R209 — Create references immediately after choosing the source

Base: AC-R208; affects Reference Editor only.

## Regressed workflow

`File > Create Reference…` and `+ Create Reference…` both opened a native file picker but then displayed an extra "New reference" form. That form defaulted to "Symbols only", and a second "Create reference" click was necessary. Also, the list snapshot could clear a just-created selection during the same UI pass.

## New workflow

1. Pick a `.anicraft` file. Immediately run the registered `reference.add` engine command; no second confirmation dialog.
2. New references default to `kind = scenes` (Import scenes checked); referenced symbols stay available. The checkbox in the selected reference's properties can still disable scene import later.
3. On success select the new reference and expose its existing per-reference settings. Read these settings from the current document, not the pre-picker list snapshot. Repaint the list to show its newly created entry.
4. Canceling the OS picker does not add a reference or change selection.
5. If an automatically derived namespace is already used in either reference scope, pick a unique numbered namespace instead of replacing the existing source (which the engine's `reference.add` otherwise allows).

## Changed files

- `REVISION` — `AC-R209`
- `src/references_editor.rs` — immediate creation and selection; default to scenes; namespace collision safety; regression tests.
- This progress note.

No document format, engine API, symbol linking, Hydra or Craft Compositor changes. Extract the delta at the AniCraft project root over R208.

## Validation

- Rust lexer punctuation/token-balance static check passed.
- Verified immediate `reference.add` → `choose` path, default scenes kind, live selection lookup and namespace uniqueness helper.
- ZIP CRC validated.
- `cargo`/`rustc` are not available in the current environment; compilation, automated Rust tests and GUI interaction on Windows are **not verified**.

## Windows acceptance

- Use `File > Create Reference…`, pick a source, verify immediately listed and selected with Import scenes checked and correct scenes count; no extra confirmation.
- Repeat from `+ Create Reference…` inside Reference Editor.
- Cancel the native picker; verify no new reference or selection change.
- Add two files with identical filename stems; ensure both coexist under unique namespace values.
- Disable Import scenes for a created reference; ensure symbols remain available.
