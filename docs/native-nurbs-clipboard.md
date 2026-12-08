# Native NURBS and the standard Edit clipboard

The editor's Stage native selection (`native_selected`) has document-native IDs that do not
appear in the ordinary `Session.selection`. Standard Edit actions pass those IDs to the
same engine commands using the optional `native: [u64, ...]` parameter.

- **Duplicate** (`Ctrl+D`, `edit.duplicate`) creates independent native objects on their
  original owner, with fresh document IDs and a default `(10, 10)` stage offset (or
  explicit `dx` / `dy`). Duplicate does not change the clipboard.
- **Copy** (`Ctrl+C`, `edit.copy`) captures native objects with their authored CurveFile,
  per-object tracks, components, profiles and supported library bitmap references, in
  the ordinary document clipboard alongside any selected standard elements.
- **Paste** (`Ctrl+V`, `edit.paste`) creates new objects on the destination's active layer
  or current symbol, and applies the normal Paste placement offset.
- **Paste in Place** (`Ctrl+Shift+V`, `edit.paste_in_place`) creates independent objects
  with their original stage transform (`offset = 0`).
- **Cut** (`Ctrl+X`, `edit.cut`) uses the same clipboard and removes the source native
  objects, with normal document Undo/Redo.

When pasting between documents, document-local per-instance overrides and bone anchors
are deliberately not carried across because the referenced instance/bone IDs are not
portable. Ordinary authored geometry, tracks, components and bitmap resources are carried.
Original curve node IDs are preserved inside the new CurveFile; curve aliases are made
unique within the destination timeline to avoid conflicts with existing MovieClips and
named curves. A newly pasted keyed native object is attached to the destination keyframe.

The clipboard is an editor-level session resource and is shared when switching document
tabs. This integration does not add separate NURBS Copy/Paste commands or a second clipboard.

Regression tests cover independent native duplication, native Copy/Paste in Place,
Undo/Redo, Cut, cross-document paste, multi-native paste and mixed native/ordinary selections.
