# Embedded composition Context, bindings and animation

**R173 integration reference.** The Context implementation was introduced and documented in the AC-R72–R76 development series. For current source selection use [Craft-Compositor on `main`](current-compositor-dependency.md); historical CORE and ComposeCraft app revision numbers are not build requirements. Context was introduced in R72, binding and editor exchange in R73, and fractional-frame timing in R74. No AniCraft document schema version bump is needed for Context: extra fields are stored in the existing LayerFx.parameters["context"] JSON object, alongside "script". Missing context means an empty object. Each effect instance owns its own dictionary. The FX parameter validator, including the Python object API, rejects non-object dictionaries, reserved top-level names `frame` and `time`, empty or control-character field names and serialized dictionaries larger than 1 MiB. Nested JSON values are preserved. This is an explicit host storage limit, not a limit on field count.

## UI

Open Layer FX, add a ComposeCraft FX, expand it, and edit Context (JSON object). Apply replaces the whole dictionary through the existing undoable layer.set_properties command. Revert restores the applied value in the text editor. Invalid or unfinished text is not a document change. `{}` removes all additional fields. Old projects work without modifications. Copy/paste FX and document save/reopen preserve applied context.

Example:

```json
{"strength": 0.75, "character": "Alice", "enabled": true, "tint": [0.9, 0.2, 0.1, 1.0]}
```

## Time and render contract

Context.frame is the **one-based local scene frame** (timeline convention); Context.time is **one-based fractional scene frame**. For fractional samples, frame is floor(zero-based local sample position)+1; time is the zero-based fractional position plus one (independent of FPS). This is separate from the existing absolute one-based render_frame argument passed to the compositor for Reader/OFX and other pre-existing animated-node behavior. No change to their timing is intended.

The same path handles Stage, raster/video export and preceding effects in the source-render bridge. Existing post-exposure FX still execute once on the accumulated full layer/folder at the nominal frame time. Child FX already evaluated inside folder exposure receive the actual fractional sample time; this includes the existing stochastic folder path. This revision does not move post-exposure effects inside temporal integration or redesign the existing stochastic spatial FX algorithm. A future context-driven FX can require such a design decision; do not claim that all FX execute once per subframe.

Every call creates a fresh ContextNode and supplies it to render_with_metadata_and_context. No shared mutable context or script rewrite is required. Stage cache identity remains governed by the existing document revision, frame and view; within the motion-blur path each FX execution constructs its own sample snapshot.

The editor session JSON carries the extra dictionary in `graph.context_fields` and a top-level `context_fields` exchange field. AniCraft seeds both on launch. ComposeCraft publishes changes via the existing session-file sync. AniCraft validates the received dictionary and applies it together with the graph in one undoable `layer.fx.script.set` command. Host-only fields `frame` and `time` are transmitted in `.bounds.json` and are never accepted back as user fields. The editor reads timing on source refresh; changes to the host dictionary while the editor is open do not replace the editor's draft. Close/reopen the editor to reload the host dictionary. Standalone scripts persist their own extra fields. The embedded script stored in the AniCraft document has the top-level context fields stripped, leaving the effect instance dictionary authoritative.

## R182: named geometry selectors (source candidate)

Each ComposeCraft FX has its own **authored** JSON selection, evaluated against the host scene on every FX sample. In Layer FX / Context add any of these fields:

```json
{
  "geometry:points": ["Hand", "Controls.Target"],
  "geometry:frames": ["Hand", "Controls.CameraFrame"],
  "geometry:curves": ["Body", "Outline.Wave"]
}
```

* `geometry:points` asks for the **origin** of each named MovieClip instance in stage space; it does not use the visual bounds centre. Without Tint, it resolves to the original `[x, y]` pair. With a **Tint colour effect on that MovieClip instance**, it resolves to `[x, y, r, g, b, a]`, where RGB is the selected straight Tint colour normalized to `0..1` and `a` is Tint amount normalized from `0..100%` to `0..1` (not the instance's opacity). No additional colour picker is needed for the exported point; the clip's own Tint control is the authoring UI. The first two components stay `x, y` for existing parameter bindings and scripts.
* `geometry:frames` asks for that MovieClip's complete stage-space homogeneous transformation as rows `[[a,c,tx],[b,d,ty],[0,0,1]]`, with translation, rotation, scale and skew. The same instance may be requested in both arrays.
* `geometry:curves` selects named native NURBS curve bundles for delivery through the **existing typed** `native.curves` channel on the ExternalSource's combined/curves outputs, not through a JSON raster conversion. Without this field, the previous implicit source-layer + explicitly routed curve selection remains unchanged. The explicit list can select a named layer-owned curve from another layer in the same scene, or an already explicitly routed curve. Symbol-instance expansion is not inferred.

A short name (`Hand`) searches **only the layer that owns this FX**; an explicitly qualified name (`Controls.Hand`) searches the named layer in the same scene. The longest matching layer prefix is used, and ambiguous duplicate names are treated as missing. The name strings are preserved exactly in the authored FX dictionary and in external-editor exchange; they are not replaced with coordinates in the `.anicraft` file.

At render time, missing or ambiguous objects become deterministic **zero points**, **identity matrices**, or a **four-control-point closed unit-square NURBS bundle** bearing the requested name. A runtime-only `geometry:missing` dictionary reports missing point/frame names. The compositor can also apply typed zero/identity defaults when a standalone graph has only the selectors and no AniCraft resolver. `geometry:missing` is reserved and cannot be authored in an FX dictionary.

The common compositor exposes `Point` (without Tint), `PointRgba` (with Tint) and `Matrix` packet channels on ExternalSource for each requested name, both as the name itself (e.g. `Hand`) and a namespace-qualified alias (`points.Hand`, `frames.Hand`). For a name used by both selectors, the unprefixed channel keeps the point; use `frames.Hand` for the matrix. ExternalSource's native-curve channel remains `native.curves`. Parameter bindings can inspect components such as `$geometry:points.Hand.x` and `$geometry:frames.Hand[0][2]` after resolution; this is distinct from typed point/matrix input ports.

The host resolves its current layer transform, **evaluated MovieClip Tint at the same frame**, and keyframe pose, including active rig parenting, independently of image zoom. Tint intensity acts as the alpha of the *point channel*, not as an additional multiplier on the clip's rendered image. This data is available to Particle Emit and other consumers of `PointRgba`. The coordinate-only `Point` remains the fallback when the clip has no Tint. Missing and ambiguous names still produce `[0,0]` and `geometry:missing`. In a live external ComposeCraft editor, the `.bounds.json` sidecar carries resolved values in `context` and the original name lists in `context_selectors`. The editor displays the resolved snapshot read-only and only uses it for a matching frame and unchanged selectors. Publishing an edit sends **only the authored selectors**, never a resolved geometry snapshot. Opening a new frame requires a fresh AniCraft source refresh before the snapshot is valid. Existing `frame`/`time` rules remain unchanged.

This R182 contract is source-level only until AniCraft, current Craft-Compositor `main`, and ComposeCraft are built together and the preview/export regression tests pass. No Cargo release pin is introduced.

## Parameter bindings and animation

The common compositor resolves bindings before rendering, including parameter-only nodes without raster connections. A binding is a string; `Exposure1.stops` addresses a named provider in the same graph, `$strength` addresses Context. Node names cannot start with `$`. Context array components can be addressed as `$center[0]` or `$center.x` (likewise y/z/w for 1/2/3); numeric indexing also supports larger arrays. Integer, float and bool values are mutually convertible; strings bind to strings. Whole-array binding requires compatible element types and shape. Arbitrary JSON objects and null can be stored in the dictionary but are not general bindable values. Unresolved, ambiguous, cyclic or incompatible bindings return typed zero, false, empty text or zero/empty array components of the target shape, without overwriting authored values. Native parameter constraints still apply; a fallback may fail node validation. Removing a binding restores the authored value. Provider renames do not automatically rewrite binding addresses; cross-container node lookup is not implemented.

`AnimCurve` is a parameter-only node. Its float `time` input defaults to `$time`; each named spline has its own domain, RGB color, points, and independent `constant` or `slope` extrapolation on either side. The first implementation uses cubic Hermite interpolation with automatic tangents and endpoint secants for slope extrapolation. A one-point curve is constant. An output such as `Anim1.opacity` can drive another node's parameter. Time coordinates are frames, not seconds. No automatic conversion of older seconds-based curves is provided.

The Curve Editor behavior recorded for the historical ComposeCraft R12.62 editor candidate uses timeline frame coordinates, multiple visible curves and one editable curve (outlined in the tree). Double-click another plotted curve to switch, or the active one to insert/select a key; double-click a tree name to rename. Numeric fields and previous/next buttons edit/select keys. Ctrl/Alt drag moves the selected and following/preceding keys, respectively; both modifiers move all. K inserts a key at playhead time. The yellow playhead is draggable; Ctrl snaps it to integral frames. Intersection values are displayed as white numbers. Extrapolated portions are thin dashed lines. Local embedded preview changes `$time` and integer `$frame` (floor) while using the last received source raster; it does not change AniCraft's timeline. The fractional preview uses a separate graph snapshot rather than the integer Writer cache.

The Bindings inspector supports Copy parameter, Paste value, Paste binding and Remove binding. K over a node in the Node Graph toggles transient provider/consumer arrows, which are not serialized. This is separate from K in the Curve Editor. See the shared library and editor repositories for their full contracts; this page describes the host integration.

Python and MCP can read/change instance Context, not the internal graph, via [Python Effect API](python-object-api.md#composecraft-fx) and [agent object API](agent-object-api.md).

## Integration / verification

1. Update the AniCraft lockfile from the latest available commit of `https://github.com/iqch/craft-compositor` branch `main`, according to [the dependency policy](current-compositor-dependency.md). Verify that the three direct packages and other packages from that Git source resolve to a single commit. Never treat historical CORE-Rxx labels or local Cargo path overrides as the current requirement.
2. Build AniCraft using the refreshed lockfile; build a current ComposeCraft editor separately **only** when testing external editing. Use the same frame/time units and confirm the actual editor/runtime protocol is compatible. `ANICRAFT_SHOW_REVISION=ON` exposes the AniCraft label; check the resolved library SHA and compositor runtime revision separately.
3. Targeted Rust tests (after resolving dependencies): `cargo test -p anicraft-doc context_is_per_effect_validated_and_roundtrips`, `cargo test -p anicraft-render composecraft_context_uses_local_scene_time_without_changing_reader_frame`, `cargo test -p anicraft-render composecraft_identity_preserves_shape_in_a_keyframe`, `cargo test -p anicraft remote_layer_bounds_are_independent_of_nontransparent_content`.
4. In the GUI, create two instances of the same FX and apply different dictionaries. Try `[]`, `{"frame":1}`, and incomplete JSON. Apply must stay disabled and previous values remain effective. Apply `{}` to one instance; the other must remain unchanged. Test Undo/Redo, FX copy/paste, save/reload, changing scenes and frames. Open the external editor and inspect its `.bounds.json`; confirm local frame/time and the applied fields at launch and after a source refresh request. Check that an identity graph still renders unchanged and old scripts still work. Test `$strength` bound to Exposure.stops, `$center.x` versus `$center[0]`, and `AnimCurve.value` bound to a float parameter. Add, change and remove fields in the external editor and verify the FX dictionary in AniCraft.

Historical evidence: R74 in-application tests passed Context storage, validation and persistence, not rendered image output; an earlier CORE-R20 build/tests run was reported. These are **not** verification of the current `main` HEAD, the R173 executable, external editor exchange or fractional preview. See [verification.md](verification.md).
