# AniCraft R205 — linked scene MovieClip selection and Hydra controls

Base: AC-R204. Revision: AC-R205.

## Interaction

- Selection clicks on painted content of a linked-scene MovieClip select its local instance; no rubberband is required.
- Press and drag on that painted content start the ordinary SnapMove gesture, including when the selected instance lives on a different layer from the active one. Transform tool also picks the underlying instance when starting a drag from another selection.
- The editability of a bone-host layer is not used as the sole test for ordinary instance selection. Locked layers remain unselectable.
- Free Transform uses the referenced source document's complete Stage dimensions as the instance-local rectangle under the element affine. Its rotated/scaled oriented box, selection pivot and selection bounds therefore agree.
- Element translation and numeric transform continue to modify the local instance, not the referenced scene.

## Hydra View

- Renderer buttons and Resolution Width/Height are now on one horizontal row above the camera controls. The renderer choices scroll horizontally when necessary. The backend plugin identifier remains hidden.

## Tests added

- `linked_scene_movieclip_picks_painted_geometry_and_transforms_full_stage` in engine `cmds_references.rs` checks visible-geometry hit, empty-space non-hit, selection, move, Free Transform orientation, rotation and stage-sized bounds.
- `referenced_scene_movieclip_can_be_picked_and_dragged_with_selection_tool` in `src/stage.rs` checks GUI Selection press and SnapMove of a linked-scene clip.

## Verification and limits

Source edits and patch contents have been checked, but Rust/Cargo were unavailable in the preparation environment. Compile, test and Windows GUI behaviour must be confirmed after applying the delta. Do not treat static checks as a passing build.
