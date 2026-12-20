AC-R339 — Bone keys store independent skeletons, poses and skin bindings. F6 copies the current rig and F7 starts an empty key. Older layer rigs migrate to keys on load. Puppet phases hold internal geometry and joint poses between labels. Placed puppets use the working pose and retain external control animation.

AC-R337 — Library deletion removes native geometry owned by deleted symbol timelines, including nested group layers, while preserving surviving layer owners. Existing save validation remains enabled.

AC-R336 — Parallel harmonic bone fields (batches of four) and Jacobi grid updates (4096+ cells); parallel Delta Mush smoothing and detail restoration (256+ CVs). Preserve iteration barriers and influence order. Puppet sliders commit on release or after 100 ms without value changes while held; other widgets retain R314 timing. Thresholds are provisional.

<!-- AC-R335 — Fix R333 parallel deformation compilation: return false for a non-invertible Shape transform inside the worker closure; explicitly preserve the native object reference lifetime through the batch worker. No change to parallel scheduling or deformation math. -->

<!-- AC-R334 — Parallel indexed NURBS CV deformation and Pushup (64+ controls), coordinate transforms (256+ controls), and legacy anchor displacement (64+ controls). Reuse Rayon; preserve influence order, ordered path updates and sequential Delta Mush. Thresholds are provisional; no build or benchmark. -->

<!-- AC-R333 — Parallel bone deformation of independent native objects in bounded batches within a layer stack slot or symbol stratum; parallel LayerRig shape processing. Preserve ordered DisplayList emission, serial Puppet sampling and raster pixel budget. No change to skinning math or file format. -->

> **Historical Native NURBS/bone-anchor development note.** This page captures the original pre-LayerRig integration: its statement that a native NURBS object cannot be rigged directly does **not** describe the later R148–R172 layered bone system. Do not implement new constraints from this old limitation. Refer to the current source and [upstream proposal](../../UPSTREAM_PROPOSAL.md) for later LayerRig behavior; new validation is still required.

# Native NURBS: frame states, one-time import, and bone anchors

## Frame isolation

The AniCraft NURBS editor now sends an explicit one-based `frame` to all interactive edits of a curve's geometry, topology, color, stroke, named curve, and colored profiles. It uses the existing Timeline: when needed, the engine creates an authored keyframe. The base embedded CurveFile is not overwritten by edits on later frames. Object opacity is keyed through the existing native property track rather than stored as one global UI edit.

The underlying `NativeNurbsObject.curve_file` contains **embedded** authoring data. It is not a path to an external file and is never refreshed from the original import. `frame_curve_files` contains local authored snapshots for particular Timeline frames.

## Importing a CurveFile

When importing on a layer without a current key or with an existing native selection, choose whether to create a key at the current frame or initialize frame 1. With a selected native object you may ask to replace its state on that frame. `native.load_state` rejects incompatible topology (different root/curve/debris IDs or control counts) when the target is animated. It also refuses a whole-curve-state replacement when control/curve property tracks exist, because those animated tracks would otherwise override the imported data during evaluation. In that case import the source as a separate native object instead. A rejection must not mutate the document.

Headless import supports `{keyframe:true, at_frame:<one-based frame>}` with `native.import_curve_file`. `native.load_state` takes `{native,frame,curve_file}` and saves a snapshot without any external link. All operations use existing document Undo/Redo.

## Bone compatibility

The ordinary Bone tool currently creates bones on ordinary Shape/Symbol elements. NURBS objects are stored separately in `Document.native_objects` and do not yet provide the equivalent Shape rig target. Directly drawing a new armature **inside a native NURBS** is therefore not implemented by this change. The tool gives an explicit status message instead of silently doing nothing.

AniCraft already supports `native.bind_anchor` and frame-evaluated native deformation using existing BoneIds. The native Properties inspector now exposes **Bone anchors**: choose an existing bone, select the control point serving as a principal anchor, set influence radius, and bind or unbind it. This does **not** create hidden proxy shapes or write posed coordinates into the CurveFile. An independent native-armature creation path remains a separate engine/scene-model task.

## Verification

Source-level inspection and tests added: later-frame style isolation, frame-scoped CurveFile import/refusal of incompatible topology, and bind/unbind through the existing bone API. Rust/Cargo and Windows UI execution were unavailable in the patch-authoring environment. Run the repository's normal checks and exercise these operations in AniCraft before accepting the revision.


### Layer FX while editing CV (AC-R183)

In **Edit NURBS**, CVs always refer to the source geometry, not the post-FX output. If a layer has built-in/ComposeCraft FX or motion blur, AniCraft temporarily bypasses these effects in the **interactive Stage preview while dragging** a native CV or curve, then restores them on mouse release. This prevents full-stage FX renders from blocking pointer input. The effect list, parameters, authored NURBS, animation keys and exported image are unaffected. When an FX visually distorts a curve, editing the source is deliberate; the processed result returns after the gesture. Windows GUI verification is pending.

### AC-R184: Colored NURBS gradient preview

The **Gradient** strip in the Native NURBS Properties panel previews the authored control-point colors, taking the effective stroke multiplier and opacity profiles into account. `Paint::None` means there is no additional stroke paint; it must **not** suppress the colored NURBS control-point gradient. This editor preview is separate from the final renderer and does not modify keyed colors, control points, or Layer FX. The R184 source fix requires GUI verification on Windows.


## AC-R222: continuous appearance

`frame_curve_files` already stores the authored appearance at native Timeline keys. R222 samples the visual values between adjacent authored states (with the base CurveFile as frame 1 when no explicit earlier state exists), before applying `NativeTrack` and per-instance overrides. No document migration is required. Exact keys and the final held state are unchanged. Snapshot appearance interpolation is linear, including fractional frames; explicit property tracks retain their own easing.

Continuous fields include solid fill/stroke colors and linked tints, stroke width and miter limit, curve opacity, stable-index CV RGBA, compatible gradient stop offsets/colors/opacity/midpoints, angle, compatible placed geometry and freeform points, same-resource pattern placement, and compatible Colored NURBS width/offset/transverse-opacity/length-opacity profiles and offset amount. Color components interpolate in the left endpoint's authoring model, converting the right color when necessary. Solid Paint has no separate alpha channel in Craft NURBS R10: use curve/object opacity or the appropriate colored profile.

Material types, resource selection, visibility, cap/join, topology, and incompatible gradient/profile layouts remain stepped; profile correspondence is by ordered index. Geometry positions and weights continue to use the existing CV tracks. New frame-local edits start from the evaluated appearance so inserting a key does not reset unrelated visual values. The first later-frame object-opacity edit seeds its authored frame-1 value. Existing CurveOpacity tracks remain authoritative and receive explicit opacity edits. No new per-property style easing editor, representation/bitmap animation, sampling-quality animation or unrelated data-model changes are included.

Stage, exports and native evaluation already share the same `sampled` path. Native render cache keys include the sampled CurveFile. Legacy unkeyed native layers are excluded from static-hold aliases. Added source regressions cover old snapshots, new edits, fractional frames, gradients, save/reopen and Undo. Cargo and GUI verification are pending.

## AC-R223: visible Colored NURBS gradient preview

The Properties ramp no longer multiplies its color alpha by transverse opacity at the center of the stroke or by length opacity. These separate profiles remain active in Stage and export. The upper part of the existing swatch shows RGB at full opacity; the lower part shows intrinsic vertex/paint alpha over the checkerboard. Sampling uses the composed curve (including open pastes) and its placed length metric, with the selected RGB/HSV and Parameter/Length modes. Preview errors are displayed explicitly rather than as an empty checkerboard. Source-only fix; Windows UI and Rust tests remain unverified. No change to stroke tessellation, rendering or animation evaluation.


## AC-R332: Geometry Pin source reuse

AC-R332 — Reuse sampled and bone-deformed Geometry Pin source files and resolved paths across pins and layers within one timeline evaluation. Keep authored-CV and refined geometry separate; discard cache at evaluation end. No change to deformation math or document format. The bind operation also reuses its source paths. Cache keys distinguish native object, geometry representation and (for resolved paths) target; control indices do not trigger separate deformation. Missing sources are cached only for the current evaluation. Rendering and other deformation consumers remain separate. No build or runtime verification performed.
