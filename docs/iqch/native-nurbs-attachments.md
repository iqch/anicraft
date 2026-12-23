# Native NURBS — Pasted curves and Debris authoring and animation (AC-R241)

**Status:** AC-R241 source candidate; R240 documents the R239 attachment implementation. Uses the existing Craft NURBS API; CN.011 stable Corner parameterization is a separate library candidate, not confirmed linked by the supplied host lockfile. No new portable CurveFile envelope version is introduced by R235–R239. [Implementation record](../progress/2026-12-13-r219-native-attachments.md).

## Artist workflow

Select a Native NURBS object and choose a named attachment in Properties → **Attachments**, in the side-by-side **Pasted** or **Debris** selectors. Selection enters Native NURBS Edit; the Stage displays the selected attachment CV polygon by default. Uncheck **Edit CVs on Stage** to display the whole-attachment guide handles. An open pasted contour substitutes a portion of the parent curve; a closed pasted contour attaches without substituting an interval; Debris is a separate, potentially phased curve mapped along its base. Pasted selection lists direct children of the selected base; the Debris selector lists bindings in the file by name (unnamed entries have a fallback label). They are not interchangeable types.

| Control | Pasted | Debris | Meaning |
|---|---|---|---|
| U0 / U1 (domain endpoints) | Yes | Yes | Interval on the base curve; may cross the seam on a periodic base |
| Position | Yes | Yes | Translate the whole interval along the base without changing its length |
| Scale | Yes | Yes | Signed scale of attachment geometry independently of domain length; zero disables inverse CV drag |
| Phase | No | Yes | Current blend/phase of the Debris source |
| Normal offset | No | Yes | Shift across the base curve |
| Color RGBA | Colored NURBS vertex color only | Yes | Pasted vertex RGBA; Debris instance RGB replacement and alpha multiplier |
| CV U/Length, Tangent, Normal | Yes | Yes | Individual binding-space position corrections |
| CV Weight / Corner | Yes | Yes | Continuous weight / discrete Corner; open paste endpoints cannot be Corner controls |

With **Edit CVs on Stage** off, Stage handles edit U0, U1, Position, Scale and (Debris only) Offset. They respect the file/object affine transforms but are not independently skinned CVs. Alignment to a deformed rig is not yet verified. Phase and color are Properties controls. Pasted contours share base fill/stroke styling; their vertex RGBA is editable for Colored NURBS only. There is no independent pasted phase or material.

## Create, add phases, extract and remove (R235–R239)

1. In Selection, select the base, then Shift-select a separate source NURBS. In Properties use **Paste NURBS Curve** or **Add Debris**. The source is consumed on the current artwork key (not erased from other keys). The new attachment is selected for editing and becomes active from the insertion frame. Both objects must be ordinary NURBS on the active visible unlocked unrigged layer (ordinary or mask). Bone-bound, instance-overridden or routed artwork requires explicit detachment first. The source must contain one curve without Debris; for Debris creation it must also have no pasted attachments. The UI uses the root base; commands accept an explicit `curve` ID. Transforms are converted to base-local coordinates. Invalid geometry is rejected without consuming the source.
2. For an additional Debris phase, select the base and source in the same order. Select the recipient Debris in Properties, enter a unique numeric **Phase** coordinate (default last + 1 within the UI range ±10⁷, fractional values allowed), and press **Add Debris Phase**. The phase coordinate is not a Timeline frame. Existing phases require matching control count, knots, corners and closure. The new phase becomes current; generated phase sources are not supported and zero Scale prevents adding a phase. A duplicate coordinate is rejected.
3. Select a Debris in Attachments and press **Extract Debris** to create a new independent editable NURBS at the current key, including the evaluated phase, CV corrections, material and transform. It does not remove the original binding, nor duplicate its animation. The new object is selected in NURBS Edit. Extraction requires ordinary NURBS on the active unlocked unrigged layer.
4. **Remove Attachment** removes the chosen Pasted or Debris from all authored states and its property/CV tracks. Undo restores the binding and tracks. Hidden phase source records may remain to preserve shared geometry. This is structural deletion, not a visibility key.

## Domain and animation contract

- Pasted geometry uses `NurbsPath::paste_ranges` / `update_paste`; Debris domain uses `map` and the union of phase-anchor source ranges, not a measured silhouette. Direct deferred sources use saved reference projection; nested generated Debris and point-like sources have a conservative unit editing interval.
- Only enabled open pasted replacement intervals on the same base must be disjoint; closed pasted curves and Debris may overlap. Adjacent open intervals may touch, and periodic domains are checked across the seam. Existing imported overlaps are not silently repaired.
- All numeric edits use `NativeTrack`, `PropertyKey`, `Easing` and the ordinary Timeline. Existing artwork/hold keys are preserved when a new channel is keyed; domain endpoints key together. The first later-frame edit also seeds the initial authored state where needed. Invalid edits are rejected before Timeline mutation. Interpolated domain proposals are evaluated together; invalid final combinations fall back to authored/accepted domains rather than solving collisions automatically. This is not a continuous collision solver and does not guarantee continuous motion around conflicts.
- Debris color changes the evaluated transient instance, not shared source phases: fill/stroke/CV RGB replacement and alpha multiplication. `native.evaluate` exposes sampled `debris_colors` separately. RGBA tracks live in the AniCraft document, so a standalone exported CurveFile does not gain a new portable color field.

## Attachment CV animation (R237–R238)

Select an attachment and enable **Edit CVs on Stage**. Green squares and their control polygon show the evaluated attachment; the selected CV is yellow. Open pasted endpoints are orange diamonds in NURBS Edit. Click or drag a CV, or select its zero-based index in Properties. **Key CV** records the current correction and available weight/Corner; **Reset CV** keys zero position corrections (not a weight/Corner reset). **Key Attachment** and F6 capture already animated CV channels. On first editing an unused CV channel, pre-edit values are preserved at the existing artwork/attachment hold keys, rather than writing keys for every untouched vertex.

The tracks store independent offsets in binding space, not absolute world X/Y:

- `Δ U`: normalized base parameter for normal/parameter pastes and Debris. For a Length-mode paste, `Δ Length` uses its native arc-length coordinate. Pasted CV anchors remain within their nominal interval; Debris uses the open guide's valid parameter domain or the unwrapped periodic seam.
- `Δ Tangent` and `Δ Normal`: local, unscaled corrections to the CV's binding frame. Attachment Scale acts on these offsets. The base deformation, global domain/scale/offset and Debris phase are sampled before CV corrections are applied.
- The two endpoints of an open pasted replacement must remain on the base. Drag them along the base to animate Domain From/To (the direction of a reversed child is preserved). They cannot take independent tangent/normal offsets.
- Debris CV offsets apply to corresponding authored controls of all phases, including newly added compatible phases. Drag inverse mapping solves the weighted tangent/normal frame of the currently blended CV. If the phase frames cancel or scale is zero, the inverse drag is rejected; numeric offsets remain editable. Deferred authored phase anchors are reconstructed through the renderer's existing binding-time projection. Generated Debris-as-phase sources are not supported for CV editing.

The original anchors and phase source curves are unchanged. Evaluated CV weights and Corner state can be overridden by their own tracks; vertex RGBA is an attachment-level control for Colored NURBS, not an independent per-CV color editor. CV insertion/removal within attachments is not supplied. CV offsets and weight/Corner overrides are sampled into a temporary CurveFile consumed by Stage, rendering, baking and geometry routes. The nominal global domain displayed in Properties is not recomputed from edited CV extents. `Remove Attachment` deletes its CV tracks as well, including instance overrides.

## Native command surface

`native.edit_attachment` performs an atomic edit with optional frame/easing. A target is `{ "debris": id }` or `{ "paste": { "curve": id, "name_id": fnv1a64(name) } }`. Resolve names and IDs from the real document; ambiguous names are rejected. The existing framed `native.edit_debris` delegates to this path, while its unframed edits retain authored behavior. `native.key` / `native.unkey` address the new channels using the same track infrastructure. Undo/Redo uses native history. The actual command registry is authoritative; these examples are conceptual target shapes, not a complete request schema.

`native.edit_attachment_control` accepts `{ "native": id, "target": attachment, "index": 0, "frame": 1, "u": 0.01, "tangent": 2, "normal": 5 }` (optional fields include `weight` and boolean `corner`; at least one edit required) or both `x` and `y` in the base curve’s local coordinates, not world space. Optional `ease` uses ordinary AniCraft easing. The serialized per-CV targets are `{ "paste_control": { "curve": id, "name_id": hash, "index": n } }` and `{ "debris_control": { "debris": id, "index": n } }`, with `attachment_control_u`, `attachment_control_tangent`, `attachment_control_normal`, `attachment_control_weight` and `attachment_control_corner` channels.

Additional registered commands (IDs are document-local; frame numbering in the edit commands is one-based):

| Command | Arguments and behavior |
|---|---|
| `native.paste_curve` | `native`, `source`, optional `curve`; create pasted contour |
| `native.add_debris` | `native`, `source`, optional `curve`, `debris`, `phase`; create binding or append a phase |
| `native.extract_debris` | `native`, `debris`; independent evaluated snapshot |
| `native.remove_attachment` | `native`, `target`; remove attachment globally |
| `native.edit_attachment` | `native`, `target`, optional `frame`, `start`, `end`, `position`, `scale`, `phase`, `offset`, `r`, `g`, `b`, `a`, `ease`, `key_controls`; Position is exclusive with start/end |

Source entry points: `crates/doc/src/native_attachment_controls.rs`, `crates/doc/src/native_attachments.rs`, `native_motion.rs`, `native_nurbs.rs`, `native_render.rs`, `crates/engine/src/cmds_native_nurbs_ext.rs`, `src/native_tool.rs`, `src/app.rs`, `src/stage.rs`.

## Acceptance still required

Test open/periodic bases, touching/overlapping intervals, muted and multiple-phase Debris, reversed mappings, saved pre-existing overlaps, edits at later frames, interpolation/easing, save/reopen, Undo/Redo, independent color and cache invalidation. Compare Stage handles to actual deformed output; compare native rendering, export and compositor geometry routing. Source regression tests exist. The operator reported basic operation of R237 and later reported a Corner-induced jump; no complete R239 compiled test report or GUI acceptance is supplied. Verify the CN.011 dependency pin, stable seam/landmarks and a pasted contour on the opposite side of a toggled Corner; verify open and periodic paths, before and after save/reopen. A mapped file should not be edited with an older library.

### AC-R238 — editing and key isolation

- In NURBS Edit, open-paste endpoints have orange diamond handles. Position translates both domain endpoints without changing width, via `native.edit_attachment` (`position` is exclusive with `start`/`end`). Periodic domains stay unwrapped and the existing overlap guard checks the seam; open bases clamp the translated interval.
- Signed Scale is supported for both attachment types. Zero scale is allowed for evaluation but the inverse CV drag is undefined at zero.
- `native.edit_attachment_control` accepts `weight` and `corner` with separate per-CV tracks. Corner is held (discrete). As in Craft NURBS, corner weights are locked while the corner is enabled. Open-paste endpoints cannot be Corner controls but retain weight editing. Debris styles are evaluated on private phase copies and require matching authored phase topology.
- Existing timeline keys preserve their pre-edit samples when a previously missing channel is keyed; frame-local geometry edits preserve inherited snapshots at neighboring markers. F6 also records existing base channels. This does not reconstruct keys overwritten by earlier versions.
- Selection uses composed visible contours, including Debris; exact fill/stroke hits outrank the picking halo and ties follow layer/stack order. Shift-click toggles the native selection without opening NURBS Edit. Hit geometry is an approximation, not pixel picking of the composited result.

### AC-R239 — attachment selection, extraction and authored phase values

- `Pasted` and `Debris` selectors share one row; only one attachment is active. Hidden phase sources are excluded from the normal curve selector.
- `Extract Debris` / `native.extract_debris {native,debris}` creates an independent NURBS of the current sampled phase, CV corrections and evaluated material, keeping the original binding. It copies the evaluated object transform, opacity and sampling. It creates normal current-key artwork, not a phase track or a copy of the base animation. Requires ordinary NURBS on the active unlocked unrigged layer.
- To add a phase, select the base first and a compatible source second (Shift). Choose the target Debris, enter a unique numeric Phase coordinate, and press `Add Debris Phase`. The suggested coordinate is the last phase key plus one. `native.add_debris {native,source,debris,phase}` accepts that coordinate; it is not a frame number. Duplicate keys are rejected, and successful addition shows the new phase on the current key. Source contours must match the authored topology; shared per-CV overrides still apply.
- Build distinguishes a click from a handle drag without dropping nearby distinct points. Edit selects a picked curve immediately, follows the selected layer when entering Edit, and prioritizes active CVs. Guide/transform/hint drags do not intercept NURBS Edit.
- Regression test added for an explicit fractional phase, extraction and duplicate rejection. Compilation and interactive acceptance remain outstanding.

## R241 appearance and compact Properties

- During Build with a live draft, fill, stroke, width, opacity and stroke ends update the draft; the same appearance is committed by Enter/right-click. When Build is idle with the completed curve selected, Properties instead edits that curve on the current frame. The next click begins a new draft and inherits the latest selected appearance and opacity. Very large draft preview ROIs retain the existing centerline-only fallback.
- Selection draws a non-interactive frame around the main contour (outer contour for a Region), without the Pasted and Debris extensions. The registration point remains visible. Full composed picking bounds and Free Transform are unchanged. The frame is not a skinning or raster-coverage measurement.
- Rows group CV editing/index/weight/Corner, binding-space CV offsets, key buttons, Domain From/To/Position/Scale, Debris phase/offset/color, base appearance (Closed/Fill/Stroke/width/Opacity), and join/miter/caps. Scroll horizontally inside a narrow row to reach additional controls. No material model change: Pasted shares base fill/stroke, Debris retains its existing instance RGBA.
- `native.create_curve` now accepts optional `opacity` in [0,1]; omission preserves the old default of 1. No portable format or dependency change.
- New source regression tests check Build commit and subsequent paint changes against actual DisplayList pixels and check that the Selection frame excludes a protruding paste. Build, tests and interactive GUI still require execution.

## R274 — Attachment names and selection

Select one pasted or debris curve and edit its Name field. Commit with Enter or by leaving the field. Renaming applies to the authored object across its frame states. Duplicate paste names are rejected. Property tracks, per-instance overrides, Pin sources and Puppet controls are remapped for a renamed paste. Since the portable paste identifier is derived from its name, externally saved channel IDs or addresses must be refreshed after renaming.

Ctrl-click on an unchecked entry selects that entry alone, clearing selections in both Pasted and Debris. Ctrl-click on an already checked entry unchecks it normally. The Cutout, Transient, Extract Debris and Remove Attachment actions share one horizontally scrollable row.

## R255–R257 — Cutout and published channels

Cutout on closed base/Debris removes the overlapping fill from both; strokes are unchanged and open bases retain the earlier behavior. Publish attachment numeric fields and supported RGBA components with P; see [Puppet controls](puppet-controls.md) and [current handoff](developer-handoff-r276.md).

## R373–R374 — native Cutout rendering and appearance publication

R373 implements mutual fill-mask subtraction for intersecting closed base and Cutout Debris in the native raster renderer, independent of paint color/opacity. Non-overlapping Debris remains visible and both strokes are retained. Open bases and lightweight outline preview retain their previous behavior. R374 extends base appearance publication; see [Puppet controls](puppet-controls.md).
