# AniCraft R142 — USD Hydra camera controls and Timeline keys

- Unified layout with VectorCraft Hydra: camera/scene properties on left, preview centre, Pitch/Roll/FOV vertical sliders on right, Yaw/Zoom horizontal sliders beneath preview. One numeric editor per slider.
- Free camera widgets disable for a named USD camera; Distance/Target disabled when Frame Scene is enabled. Dragging the preview or sliders continues to use the existing USD worker with debounced re-render.
- Replaced bespoke Set/Update/Remove key toolbar with the regular property-style diamond next to Camera (filled when keyed here).
- Standard Timeline F6 inserts a USD camera/view key for USD symbols on target layers. Shift+F6 clears matching keys when removing a Timeline keyframe. Dragging keyframes inside the same layer retimes matching camera keys. Timeline displays camera/view diamonds along placed USD symbol spans.
- Editing values updates/creates a key when view animation exists, following the existing Motion Editor auto-key convention. For an unanimated USD object it changes the static view. The renderer/scene settings remain unkeyed.
- Camera controls coalesce pointer gestures into one Undo step. Old USD metadata and serialized view keys remain compatible.
- Updated the opt-in ANICRAFT_REVISION display to AC-R142.

## Validation

Static source comparison and ZIP CRC check performed. Rust compiler, Cargo tests, actual Hydra render and interactive GUI validation were unavailable. Added regression tests for F6, Shift+F6 and moving camera keys along the same layer.

## Known boundaries

Camera keys still live in the USD symbol metadata, shared by instances of the same library symbol; moving or copying a keyframe between different layers, inserting/removing time before an existing key, and fully automated Hydra animation export are not synchronized here. Do not consider these cases complete until they are implemented and tested.
