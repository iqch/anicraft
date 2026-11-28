# Referenced scenes — read-only Timeline, visibility and linked MovieClips

Implementation target: AniCraft 0.3.0 fork, 2026-11-19.

## Scene selector

The Stage and Timeline use the same `reference_scene_view::scene_dropdown_impl`; it enumerates current local scenes and the persisted catalogs of scene references. In a docked or floating Timeline, the selector occupies a fixed-width slot between transport controls and the dock menu. Source namespace and scene name are displayed as `namespace:scene`.

## Layer visibility

Referenced scene inspection uses a separate in-memory document. The layer eye icon is interactive but other editing commands remain disabled. A toggle runs the undoable `reference.scene_visibility` command in the *host* session. Overrides are serialized in the host `.anicraft` under `references.scene_visibility`, keyed by `(namespace, scene, layer-id)`. No changes are sent to the external file. Reloading a referenced scene reapplies the overrides. These host-level overrides are render-affecting and are applied consistently when inspecting the referenced scene, rendering any linked MovieClip built from it, playing the authored movie, and composing or exporting that scene through Sequence Editor. Updating the eye changes every use of the corresponding scene in the host document. If the source recreates layers with new IDs, older overrides may not match until remapped.

## Scenes placed as MovieClip

Each referenced scene entry offers **+ MovieClip**. This calls `reference.scene_place`, which inserts a normal `ElementKind::Symbol` at the selected local layer/keyframe, using `LoopMode::Loop` and a stable local handle. Its `LinkedSymbol` binding specifies `source_kind = scenes` and `scene = Some(name)`. On reference refresh the engine loads its source scene's Timeline into a transient `SymbolKind::MovieClip` under the existing handle, remapping nested local symbols and bitmap IDs. The timeline is *not* embedded in the saved host file; reloading the source updates the linked animation. Missing source references keep the persistent handle and instance transform. Default placement offset is `(0, 0)` for scene-sized artwork.

The destination keyframe must span the desired playback interval; inserting a MovieClip does not automatically extend surrounding keyframes. Source stage cameras, FPS conversion, nested external references, audio and scripted actions may not behave like a fully fledged scene composition; use Sequence Editor when full scene mixing is required.

## Smoke tests

- Select local and referenced scenes using both Stage and Timeline selectors. Ensure the current scene is highlighted after each selection.
- Toggle the eye on a referenced layer; verify Stage hides it, and Timeline retains its row and keyframes. The same layer must disappear in placed linked MovieClips, in Sequence preview and in exported frames. Save and reopen the host file; visibility is preserved while the source file remains unmodified.
- Choose **+ MovieClip** on a referenced scene; verify a linked instance is added to the current local scene, and the selector returns to that scene.
- Change the source scene and reload the reference; the MovieClip updates without re-placing it. Disable/enable the reference; the instance retains its ID and transform.
- Remove the referenced file temporarily; existing handles remain and the missing-reference fallback is shown.

## Build checks

`cargo test -p anicraft-doc`

`cargo test -p anicraft-engine linked_scene_movieclip_tests`

`scripts\build\build.cmd`

The Rust build and GUI smoke test could not be executed in the response environment; validate in the Windows checkout before merging.

On opening a referenced scene, the UI compares the loaded file's scene-name list to the stored catalog. If names have changed, it calls `reference.reload` to update the host catalog and mark it dirty. An unchanged catalog does not cause a reload.
