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
