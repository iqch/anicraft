# AniCraft R135 — one authored name for each Native NURBS curve

Based on AniCraft R134 (which includes the R133 FX native curve session and the R134 cleanup correction).

`NativeNurbsObject.name` is removed from the persistent model. The authored root `CurveRecord.name` inside the embedded Craft NURBS `CurveFile` is the single user-facing name. The Properties panel no longer offers a separate `Instance` text field; its `Name` field edits that authored record. `NativeObject::name()`/`name_at(frame)` resolve the authored root. The name used for the Stage dropdown, listing, and automatic/routed FX curve snapshots now comes from the same source.

Saved older AniCraft documents containing an independent `native_objects[*].name` remain deserialize-compatible: Serde ignores the legacy field and derives the correct name from the native curve. A subsequent save omits the old field. Numeric IDs are retained only for topology, stable animation references and links, never as display aliases.

Both `native.set` and `native.rename` edit the root CurveFile record rather than a separate string. An explicit rename updates the base and all stored frame snapshots for the same curve ID; an old document with intentionally different curve names per frame can still be read and evaluated as authored until the user renames it. `native.rename` and `native.set` both enforce the shared MovieClip/native curve namespace. Duplication assigns unique CurveFile curve names consistently to keyed frames. Existing geometry and effect routing are otherwise unchanged.

Regression cases cover legacy serialized name ignored, original root name used, propagation of explicit renames to keyed frames, Core FX input name at the selected frame, persistence and reopening. Cargo/rustc tests and runtime validation have not been run here; rebuilding AniCraft is required.
