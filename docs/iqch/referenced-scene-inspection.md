# Reference scenes: read-only Stage and Timeline inspection

This document describes the fork's read-only scene preview. It does not change the referenced `.anicraft` file.

## Behaviour

- Select a scene under its namespace in either the Stage scene selector or Timeline dock selector. The reference stays linked to the source document and is not imported into the host document.
- Stage shows the source scene at the selected frame, with the normal zoom/pan workflow: pointer-centred wheel/pinch zoom, wheel/trackpad pan, Space+drag, middle-button drag, Hand tool drag, Zoom tool click/Alt-click and Ctrl/Cmd+Plus/Minus/0/1 (while the stage has the pointer). The Stage zoom dropdown acts on this reference camera, not the host camera.
- Timeline uses the **existing local Timeline renderer** on an isolated `anicraft_engine::Session` built from the referenced document. Layer hierarchy, keyframes, tween markings, frame ruler and frame widths are rendered identically to local scenes.
- The read-only Timeline header keeps frame navigation, playback, frame/time readout and timeline zoom. Editing controls are absent from this header. Layer creation/deletion/movement buttons are absent from the footer. Layer edit menus and interactions are disabled. Only frame seeking, scrolling, timeline panning, choosing a layer and folder expansion/collapse are enabled through an interaction overlay.
- Stage and Timeline share `ReferenceSceneView.frame`, including when playing. Playback wraps within the chosen scene and does not modify the host document or its local playhead.
- If a reference is disabled, its scene remains in the dropdown but its contents are hidden; enabling it and reselecting the scene restores inspection.

## Isolation

`ReferenceSceneView` holds its own document and an independent preview `Session`. Before painting the existing Timeline, the renderer temporarily swaps `App.s` with the preview Session, and **always swaps the host Session back before returning**. The read-only UI is disabled for engine editing; an enabled navigation overlay changes only preview playback and folder selection. Drag-and-drop timeline geometry is disabled while inspecting a reference.

The reference Stage is rendered through the CPU renderer and is not interactive for drawing tools. The Stage camera is separate from the host's camera. Preview resolution is bounded to avoid oversized GPU textures at very high zoom.

## Suggested Windows verification

1. Open a host `.anicraft` and attach a source file containing several scenes, nested layer folders, tweens and animations.
2. Choose a referenced scene from Stage and Timeline. Confirm the same layer structure, frame spans and normal timeline visual styles as the source document.
3. Scrub the frame ruler, use transport buttons and Play/Stop; confirm the Stage picture changes and Timeline follows the same frame.
4. Zoom at a point, pan with the middle mouse button, hold Space+drag, select the Hand tool and click Zoom tool with and without Alt. Confirm the Stage scale readout reflects the reference.
5. Expand/collapse a folder, scroll vertically and horizontally and adjust timeline zoom.
6. Attempt to edit a referenced layer/keyframe. Editing controls must not be usable, and neither the source file nor the host document must be marked modified by inspection.
7. Return to a local scene; confirm its playhead, layers, undo/redo and editing still work. Disable the reference and check the empty-state message and preserved dropdown item.

## Verification status

Source consistency and delimiter checks were performed, but Rust/Cargo compilation and interactive Windows testing were unavailable in the packaging environment. The patch must be built and checked locally before merging into the development branch.
