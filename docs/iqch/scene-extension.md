# Linked scene extension and nested-scene FX — AC-R186 source candidate

This is a **source-level candidate** pending a full Windows release build, GUI test and export comparison. It is not evidence of a verified release.

## The two scene-composition modes

- **Scene-as-MovieClip** is one transformed object, useful when a whole shot is reused as artwork. The renderer now retains the linked source `Document` and renders its complete scene **including native NURBS, built-in layer FX, ComposeCraft FX, and eligible source motion blur** before applying the host MovieClip transform. The transient bitmap does not enter the saved host file. CPU fixed-resolution processing is used for embedded ComposeCraft FX, rather than evaluating them on zoomed previews.
- **Extended Scene** is a distinct local scene, not a MovieClip. It inherits a local or external source's individual layers into its Timeline, at their natural stacking order, with their own FX. Its editable Timeline contains only locally created overlay layers. This supports artwork placed *between* inherited layers. In the scene chooser, use **+ Extend** beside a local or external source; **+ MovieClip** remains available separately.

## Data model

The first use of inheritance upgrades the `.anicraft` envelope to **format version 10**; ordinary non-extended documents keep their existing minimum format version. Earlier builds refuse version 10 instead of opening derived scenes with missing content.

`Scene.extension` is optional. `SceneExtension.source` uses the existing `SceneSource` contract (`{kind:local,scene:<index>}` or `{kind:referenced,namespace:<name>,scene:<name>}`). `insertions` stores the local layer ID and optional inherited-layer ID that it must appear **above**. `overrides` stores persistent visibility, motion blur, all-FX and individual `instance_id` enable switches per inherited layer. Base layers and Native NURBS are **not copied into the authored destination Timeline**.

`Scene.resolved_timeline`, `Scene.inherited_source` and `Document.resolved_native_objects` are session-only. The merged Timeline is reconstructed on load, when references refresh, and after local source edits. This keeps the original linked file unchanged and prevents inherited artwork being serialized independently. Local source dependencies must precede their extensions; scene reorder protects that invariant, and deletion of a referenced local base is refused.

Foreign layer/native IDs are deterministically mapped into a transient namespace, preventing collisions with host layer IDs. A missing/disabled external source leaves the link metadata and local overlays available, not an invented substitute scene. The reference resolver does not recursively follow foreign documents' other external references.

## Editor workflow and boundaries

1. Open a scene selector and press **+ Extend** next to the desired local or linked source.
2. Select any inherited layer and add a local layer: it appears directly above that source layer. You can also use the `scene.insert_local_layer` command to assign a precise `before` anchor.
3. Open **Inherited layers** in the scene toolbar. Toggle **Visible**, **Motion blur**, **All FX**, or an individual existing FX. Eye/MB/FX in the Timeline also affect *local overrides*, not the source.
4. Save the host scene. Its serialized `Scene.timeline` contains local layers only. Reopening the document rebuilds inherited contents from the current source.

Inherited layers are locked in the merged editor Timeline; generic geometry, rename, delete and reorder commands must not modify their source. Adding new effects or changing inherited FX parameters is not supported. Selecting a base layer does not grant editing authority over it.

### Engine commands

- `scene.extend`: `{"source":{"kind":"local","scene":0},"name":"Variation"}` or referenced `{"source":{"kind":"referenced","namespace":"environment","scene":"mount view"}}`.
- `scene.inherit_override`: `{"layer":123,"visible":false}`, `{"layer":123,"motion_blur":false}`, `{"layer":123,"fx":false}`, or `{"layer":123,"instance":1,"enabled":false}`.
- `scene.insert_local_layer`: `{"layer":456,"before":123}`; omit `before` to place the overlay at the top.

## Verification checklist (pending on Windows)

- Open the original `scenes_mount.anicraft` scene at the same frame and zoom as the derived scene. Compare snow geometry and color/ComposeCraft FX pixel-for-pixel at native resolution, without motion-blur temporal differences.
- In Scene-as-MovieClip, verify the mountain and snow no longer disappear when used on a different document's Stage, and the host clip transform moves the full composited scene.
- Create a local extended scene with two inherited layers and a new local layer between them; toggle visibility, blur, individual effects; save, reopen and check original is untouched.
- Create an external extended scene and repeat the above. Modify and save its source, then refresh the reference and check the inherited content updates while preserving local overlays and overrides.
- Render single-frame output and movie export, then test mask/folder FX, symbol-owned native geometry, hidden source layers, different source/host scene sizes and playback time offsets.

**Known constraints:** full nested WGSL-only GPU-effect parity requires its corresponding GPU path; source Scene-as-MovieClip currently bakes a single source-frame per unique linked MovieClip symbol, so simultaneous instances of the *same* referenced symbol with different local time offsets require a later per-instance resolver. External references are one level deep; recursive external scene inheritance is deliberately not traversed. This delta has not been compiled or GUI-tested in the artifact environment.


## Later source changes through AC-R210 (not a separate format upgrade)

AC-R204–R206 formalize the behavior of the **scene-as-MovieClip** variant without changing the Extended Scene data model above: its selection/Free Transform rectangle is the **complete source Stage**, its painted-geometry hit test visits **all source layers**, and the selected/moved object is the host-owned MovieClip instance. The linked source image is evaluated at native resolution and can be shared across host transforms and sibling instances by the R206 source cache. Eligible independent layer/built-in FX surfaces may be reused; masked/grouped and stateful/external FX retain conservative code paths. See [developer handoff](developer-handoff-r211.md#linked-scene-and-stage-rendering).

These are **source-level optimizations**, not verified Windows GPU equivalence or measured speedups. Full visual comparison, nested source FX, multiple MovieClip instances with different local time offsets, reference refresh and missing sources remain in the acceptance matrix.
