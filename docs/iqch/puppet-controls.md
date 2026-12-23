## AC-R351 — Fix Puppet binding preview compilation: adapt layer iterator predicates to Arc<Layer> and use the current egui unique tooltip ID API. No binding math changes.

## AC-R350 — Bind Regions: discard nonpositive final weights after all region operations, then normalize positive weights jointly per vertex without an influence cap. Shape, NURBS, pins and binding diagnostics share the result. Unbound vertices retain their rest skinning position. Supersedes R343 raw-weight behavior.

## AC-R344 — Fix R343 Shape skinning compilation: expose region-aware deformation with an explicit raw-weight flag; preserve normalized legacy entry point.

## AC-R343 — Active Bind Regions correct modern layer-rig weights in stored order using Craft NURBS R17 default distance profile (first contour inner, second outer). Add uses value to zero; Mult value to one; Replace constant value. Only sites inside outer contour are affected, including previously unbound sites. Zero final weights are removed; no renormalization or influence cap after correction. Shape and native deformation and T-pose diagnostics share the correction. Invalid region snapshots are skipped. Legacy skinning unchanged.

<!-- AC-R341 — Onscreen Puppet controls use an explicit drag grip and session-local Stage-relative positions. Overlay input is above the Stage; property widgets retain their own interaction. -->

AC-R339 — Bone keys store independent skeletons, poses and skin bindings. F6 copies the current rig and F7 starts an empty key. Older layer rigs migrate to keys on load. Puppet phases hold internal geometry and joint poses between labels. Placed puppets use the working pose and retain external control animation.

AC-R336 — Parallel harmonic bone fields (batches of four) and Jacobi grid updates (4096+ cells); parallel Delta Mush smoothing and detail restoration (256+ CVs). Preserve iteration barriers and influence order. Puppet sliders commit on release or after 100 ms without value changes while held; other widgets retain R314 timing. Thresholds are provisional.

<!-- AC-R327 — Shared phase module registry for automatic and interactive callbacks; eager preparation on GUI document revision; initialize replacement before editor Save; selected_puppet exposes the module. Separate live and sampled Puppet handles remain. -->

AC-R326 — Remove Puppet Python trust gates, approval dialogs and trust epoch. Retain previous interactive module until replacement initialization succeeds. Unified runtime and eager initialization remain pending.

AC-R325 — Share the automatic Python evaluator across threads; retain one user module and Puppet per document, symbol, instance and phase. Refresh sampled context and clear writes for each evaluation; recreate on source or trust epoch changes. Serialize Python evaluation across workers. Runtime objects remain until process exit; interactive Python path unchanged.

<!-- AC-R316 — Insert auto as a JSON boolean true; highlight supported tag buttons in #009900. Resolve animation status using the selected instance layer, including authored Puppet overrides at ordinary timeline keys and sampled Classic Tween channels. -->

AC-R314 — Debounce interactive Puppet widget edits for 250 ms after the last change, with no commit while a pointer button is held. Draft values remain visible; accepted changes are committed after onChange. Automatic evaluation and Stage transforms retain their existing behavior.

AC-R313 — Restore automatic Puppet callback Row initialization and enum/bool metadata and typed event values lost in R312; retain process-wide Python trust setting.

AC-R312 — `ANICRAFT_TRUST_PUPPET_PYTHONCODE=1` grants process-wide Puppet Python approval without prompts or trust blobs, including actions, interactive onChange and automatic evaluation in Python-enabled builds. Callback return values, errors and layout validation remain effective. Set only for trusted documents; code executes with local permissions. Restart to change the setting.

<!-- AC-R310 — Share selected layer evaluation within each Puppet UI pass. Cache parsed layouts and onscreen descriptors by exact description text, index live values and tracks, and throttle icon filesystem lookups (including misses) to once per second per icon. -->

AC-R309 — Puppet numeric sliders use remaining row width before the value field. Motion track keys use #009900, sampled track values #779900; color swatches retain their color with a status outline. Double-click value widgets replaces Reset buttons and uses the existing reset command. Addressless widgets reset to their session default.

# AC-R224–R231 — phase-local Puppet controls

1. Open a local MovieClip definition. Create a dedicated empty top-level normal or guide layer with a distinct nonempty label on a one-frame key for every frame of the clip. Select this layer and click Puppet on the Timeline toolbar. A sole valid candidate can be designated automatically. The toolbar context menu selects a different candidate.
2. Select artwork on the desired named frame. In Puppet authoring mode the P buttons expose supported fields; compound color and filter controls use a P menu. Declarations are stored on that phase's label key, not globally across the symbol.
3. Place a MovieClip instance. In Properties choose Type → Puppet (disabled if the definition is unprepared); the first named frame is selected. Open the adjacent **Puppet Controls** tab (R229) and select the phase in its dropdown (R230); it lists declared, currently available visible targets, with grouped color/vector editors, numeric values and Reset. Overrides are absolute values in the corresponding property units, not deltas. They apply only to this instance and named phase. A second instance uses the source values until overridden.

Supported in this iteration: ordinary element position, scale, rotation, skew, opacity, applicable numeric color-effect and filter fields, solid shape fill/stroke RGBA and stroke width; native object position, scale, rotation and opacity, curve stroke width/opacity/miter, CV position/weight/RGBA. Numeric values are applied to evaluated copies before display/export, not to the Library source. Controls use existing command/undo infrastructure. Phase changes preserve overrides for other phases. Reset removes the override on a held frame; in a Motion Tween it keys the current source value. Classic tween endpoints may store the source value explicitly.

Implementation: `Layer.puppet_labels`, `Keyframe.puppet_controls`, `MovieClipTiming.puppet_values`. `puppet.set_label_layer`, `puppet.expose`, `element.set_puppet_value`, existing `puppet.phases` and `puppet.inspect`. Command frame indices are zero-based. Native format v11 is written if declarations/overrides exist; old documents retain default empty fields. Previously authored fixed-phase instances remain readable; re-entering Puppet requires readiness. Earlier readers may reject v11.

Limitations: this is the direct-artwork numeric subset, not a recursive property system for every object. Nested group/clip contents, gradient stops, text layout, attachment/profile fields and discrete options are not universally exposed. R226 adds the controls described below; individual external curves are not yet exposed as draggable rows in the Motion Editor. CVs use indices; changing topology requires reviewing declarations. Phase names are override keys: renaming a label requires recreating corresponding overrides; reordering frames requires checking the selected phase. Rigged and referenced/linked definitions need separate acceptance. No automatic conversion of legacy clips. Rust unit tests are present; no Cargo or Windows interactive acceptance run was performed in the generation environment.


## R225 documentation handoff

R225 makes no functional change. See the [development checkpoint](checkpoint-puppet-20261215_0512.md) and the [historical acceptance matrix](developer-handoff-r225.md).

### Implementation boundaries

Authoring mode is temporary UI state, while layer designation and per-phase declarations persist. The prepared symbol must be a local non-USD MovieClip with exactly one designated valid label layer. Control addresses pair an element (layer and element ID) or native-object ID with a field; native CV fields currently include a curve ID and CV index. The instance stores a phase label, control address and finite numeric override; phase selection itself uses a zero-based frame index. The limits are 4,096 declarations per phase and 16,384 stored values per instance. `puppet.inspect` reports source targets as an inventory; its filtered `controls` list is the relevant list of exposed, available fields. It is not a promise that all reported target properties are exposable. A symbol replacement clears phase selection and overrides.

### Acceptance checklist (not yet executed)

- Reject missing, duplicate, held or incomplete labels and ambiguous layer designation; check the valid Normal/Guide label-layer path.
- Expose distinct properties in START/ON/TW/STOP; compare authoring and instance lists. Test visibility, deleted targets and unavailable fields.
- Place two instances, change position, color, stroke width, opacity and native CV values independently, switch phases, reset values, remove declarations and verify Library immutability.
- Verify undo/redo, save/reopen, v11 handling, old fixed-phase documents, replacement of symbols and invalid values. Review phase rename/reordering and CV topology changes.
- Verify Stage/export parity, rigged objects, linked/referenced symbols, cache invalidation and motion blur/FX before claiming production readiness.

No test result, published release or universal property support is asserted by this documentation update.

## R226 — animation, compound editors and child selectability

- Animate placed Puppet values on the host timeline. In Motion Tween, editing an exposed property creates/updates an ordinary `PropertyKey` in a `PuppetTrack` addressed by symbol, phase and control. The first late key seeds the span start. Each compound edit is atomic. The row diamond adds a key at the playhead; its context menu removes that key or sets the outgoing segment's ease. Span stretching and splitting include these tracks. Classic Tween resolves a missing endpoint from the source phase at evaluation time, in either direction, including already saved documents. Reset removes an override and can interpolate back to the source. F6 captures the evaluated Puppet state for Classic spans and keys exposed Puppet controls in Motion spans, including controls without previous tracks. No interpolation across a discrete phase change.
- Expose whole properties through **P → All components**, or individual channels. Complete RGB/RGBA sets use standard color pickers, XY and other supported groups share a row. The `…` menu keeps individual channels available. Partially exposed groups remain individual fields.
- Inside a prepared MovieClip, enable Puppet authoring and select a direct child MovieClip. **Selectable in Puppet mode** belongs to the current named frame. Place the parent as Puppet and choose that phase. Clicking the opted-in painted child with Selection selects it; Free Transform uses the child's bounds. Translation/scale/rotation/skew write only exposed transform fields, in the child's local layer space, through the same command and undo path. The contextual Puppet Controls tab shows the selected child’s exposed controls. **Outer Puppet** returns to the parent instance. No source modification, and ordinary playback/selection are unchanged.
- New document fields: `Keyframe.puppet_selectable`, `MotionTween.puppet_tracks`. Format v12 is selected if either is nonempty; v11 and older read defaults. Commands: `puppet.expose_many`, `puppet.set_selectable`, `element.set_puppet_values`, `element.remove_puppet_key`, `element.set_puppet_ease`. `puppet.inspect` includes the phase's selectable targets.

Limits: direct visible local children only; masked, bone-controlled or nine-slice parent cases are not covered by direct manipulation. No arbitrary recursive property path or editing unexposed attributes. Numeric controls still work on the supported R224 property set. At R224, dedicated Motion Editor curves/key dragging and general tween joins were incomplete; R367 adds the unified channel editor described below. Changing a discrete phase does not interpolate; held spans without a tween remain held. Selectability is phase-specific, not a global document flag.

Acceptance additions (source tests added; not executed): two motion keys including color, easing and midpoint; source remains immutable; two independent instances; phase changes; compound reset/undo; direct child selection and constrained transforms; normal MovieClip selection unchanged; v12 round trip; Stage/export parity. See [current acceptance matrix](developer-handoff-r226.md).

## R227 — authored metadata

The named phase key and its MovieClip definition can each carry arbitrary multiline description text (including JSON). `puppet.inspect` exposes both raw strings; R227 does not interpret the text; R228 adds the optional declarative layout described below. See [authored descriptions](frame-and-symbol-descriptions.md).

## R228 — custom layouts

A JSON object with `controls` in the named frame Description configures the tabs, labels and presentation of existing exposed properties. It does not change the property declarations, values or tween engine. See [protocol and acceptance](puppet-json-layout.md).

## R229 — contextual inspector tab

The outer **Puppet Controls** tab is beside **Properties** in the same dock group. It appears only for one selected MovieClip instance with Puppet mode enabled (including an opted-in child selection). Click Properties to edit ordinary instance settings and to change Type or Phase; click Puppet Controls to edit exposed values and nested JSON layout tabs. While a direct child is selected, its exposed controls are filtered as before; Outer Puppet returns to the parent. Leaving Puppet, clearing selection or selecting ordinary artwork hides the tab and resets its active state. It follows Properties into floating and collapsed docks; it is not independently dockable and is never stored in a workspace or document. The authoring P buttons and Selectability remain in ordinary Properties.

Acceptance: select a regular clip, enter Puppet, open the new tab and change an exposed animated value; verify the existing JSON layout, phase switching, child filtering and Reset. Clear the selection, select multiple objects, or return Type to Movie Clip; the tab must disappear. Reselect a Puppet and confirm Properties is the default tab. Repeat with floating and collapsed Properties. The UI regression is supplied in source but has not been run.

## R230 — phase selector and layout extensions

Phase is now at the top of Puppet Controls, not Properties; switching phases clears direct-child selection and updates the active layout. Type remains in Properties. The [JSON layout protocol](puppet-json-layout.md#r230--layout-and-actions) now supports inline rows, spacing, hidden entries, rich labels, local icons and explicit Python action buttons. Authored property permissions and animation are unchanged. Python buttons require explicit interaction and first-use approval per exact source and open-document session.

## R231 — frame Python modules

See the [Python action protocol](puppet-json-layout.md#r231--python-modules-and-calls). The named frame can store its own module, and named callbacks receive the live Puppet instance. Inline code moves to `python:run`. The normal host-timeline control/animation path is retained.

## R233 — Interactive validation

Exposed controls can be assigned a named `python:onChange` validator in the phase JSON layout. It is checked before interactive edits, including direct-child transforms, but not by animation evaluation or the scripting API. See [the callback contract](puppet-json-layout.md#r233--interactive-python-validation).


## R245 — service-layer controllers

Open the prepared local MovieClip, activate Puppet authoring on its named phase, and select a visible direct MovieClip on a normal, editor-only or Guide layer. Expose the required numeric fields with **P** (for a locator, usually Position X/Y and optionally Rotation). Enable **Selectable in Puppet mode** for that phase. On the parent timeline, select the placed Puppet. Opted-in service locators with at least one valid exposed field are drawn as editor-only outlines, including outside the character's painted bounds; click or drag a locator to manipulate exposed transforms. The same phase-local values appear in Puppet Controls and can be animated through the existing host timeline mechanisms. No change to source clips or the Library is required.

Instance overrides are applied to clip-effector inputs and layer-parent lead transforms before the layer-rig pose is evaluated. Ordinary artwork and Native NURBS use the same scoped pose. The placed Puppet's normal movie display list excludes its direct service locator artwork. Selected-locator overlay evaluation visits only opted-in service layers, rather than rerasterizing the entire character for the guides. Hidden layers and undeclared targets remain unavailable. The existing exclusions for masked, independently bone-controlled and nine-slice children remain for direct manipulation. Recursive child exposure and external FX/native geometry routes are not expanded by this revision. No file format change.

Regression cases cover exposing and selecting Normal editor-only and Guide MovieClips, picking outside the visible body, moving the locator without changing the Library source, excluding locator geometry from the movie, and independent instance values for IK and layer parenting. Windows compilation and GUI acceptance have not been run.


R248: selectable effectors use the same evaluated parent/child placement and phase as the Puppet instance; color and ordinary filter/alpha grouping are retained in a separate editor-only overlay. Changing the containing layer transfers the original ID and remaps the phase's selectable/control addresses and placed instance overrides/tracks.

## R257–R275 — current channel coverage and authoring

Native attachment numeric and supported RGBA fields, LayerRig bone angle, joint X/Y/rotation, Pushup along/normal/scale, joint RGBA, constraint, effector and strength can be exposed with P. The [current handoff](developer-handoff-r276.md) specifies limits and external effector semantics. Use Copy channel address or Copy channel ID on a control label; both resolve in JSON and Python. Automatic groups follow Timeline order and are collapsed by default. Named clip headings omit IDs; shape and curve headings include layer context. Edit UI beside Phase opens the [phase layout editor](puppet-json-layout.md#r275--phase-ui-editor).

## R294: child MovieClips and script-only widgets

`puppet.clips["eye"].frame = 2` fixes the direct child instance at zero-based frame 2. `puppet.clips["eye"].phase = "Closed"` resolves a named Puppet phase. Names must be unique; missing or ambiguous names raise KeyError. The frame override is saved on the outer instance and uses stepped motion keys. No publication is needed.

An addressless `float`, `vec2`, `rgb` or `rgba` descriptor requires `default` and `python:onChange`. For example:

```json
{"type":"float","name":"Eye frame","default":0,"lim":[0,5],"python:onChange":"set_eye"}
```

```python
def set_eye(puppet, parameter, values):
	old, new = values
	puppet.clips['eye'].frame = int(new)
	return
```

The standalone widget retains its accepted value in UI session memory; it is not a document channel and is not independently animated. Reset proposes the default through the same trusted callback. `parameter.address` is None, `parameter.controls` is empty and `parameter.value` is the old value. RGB/RGBA defaults use normalized 0–1 components. No callback runs on initial display or playback.

### AC-R295 — declared Puppet channels (partial implementation)

Phase Description accepts `channels`, with `type` (`float`, `int`, `color`), `name`, `lim`, `default`, and `label`. Declared scalar channels use `#name`; RGBA components use `#name.R` through `#name.A`, and a color widget can bind `#name`. Existing Puppet override and motion track storage is reused. Integer interpolation is stepped. Limits are checked on writes. Invalid declarations are skipped. The Python collection exposes scalar channels and an RGBA lookup by `#name`. Automatic evaluation-time Python callbacks (`auto`) are NOT implemented in this revision; interactive callbacks retain their existing behavior. No build or tests were run.


## Local Puppet trust (AC-R302)

AC-R302 — Local Puppet trust blobs: phase Description `trust key` identifies a 256-bit random key. The blob binds exact phase and symbol Description plus Python module by SHA-256. Local trusted directories are configured with ANICRAFT_TRUST_BLOBS (platform path list); current directory fallback when unset. Positive and negative decisions are cached per exact content for the process. Trust key menu on writable Puppet label frames creates a new blob and updates Description. Covers button actions, interactive validators and automatic evaluation. Keep directories writable only by trusted users; blobs are local approval records, not signatures. Restart to revoke or discover externally added blobs; changes to bound content require a new approval.


### AC-R305 — enum and bool channels

Declare `{"type":"enum","name":"eyeState","values":["Open","Closed"],"default":"Open"}` or `{"type":"bool","name":"visible","default":true}` in phase `channels`. Bind with `{"type":"enum","name":"Eyes","#":"#eyeState"}` or `{"type":"bool","name":"Visible","#":"#visible"}`. Both use stepped keys. Enum dropdowns and bool checkboxes also appear in All controls. Python channel value/default and onChange arguments are strings or booleans; enum `values` lists choices. The existing numeric transport and tracks encode enum strings as stable 24-bit hashes and bool as 0/1. Reordering choices does not change keys; collisions within a declaration are rejected, removed choices are unresolved, and a replacement string with the same hash could alias an old key. No build or tests.


## Stage controls

AC-R306 — Set `"onscreen": true` on a Puppet controls entry to show it over the Stage when its instance is selected. Drag the left grip to move it independently of the artwork. The panel remains available. Positions belong to the UI session and are scoped by document, scene, symbol, instance, phase and layout path. Reordering the layout can reassign positions. Hidden tabs and hidden groups suppress descendants. Marking a group moves its contents together. Mark children individually to move them separately. Screen controls use the panel edit, key and callback paths. They are absent from rendered output.

```json
{"name":"Eyes","type":"enum","#":"#eyeState","onscreen":true}
```


AC-R317 — Automatic Puppet callbacks honor the same local trust blobs as interactive callbacks. Process-wide trust remains supported.

## Unified Motion Editor (R365–R371)

Published channels of the active phase are available alongside ordinary clip properties in the same Motion Editor. The R365–R366 separate editor modes are superseded by R367. The shared Channels filter, graph, key selection and ease editor operate on existing Puppet motion tracks; discrete channels hold values. R371 prevents display-time range clamping from creating keys during scrubbing. See [workflow and acceptance](motion-editor.md).

## R374–R382 — appearance channels, Python editor and onscreen controls

NURBS Appearance publication includes Closed, Fill enable/RGB, Stroke enable/RGB/width, Opacity, Corner join, Miter limit and End caps. Numeric/color tracks interpolate; Boolean and enum tracks are stepped. Color publication is limited to solid paints; enabling a missing paint starts with white.

The Puppet frame Python editor is a non-modal in-app window; Save keeps it open. Its draft is scoped to the originating document and key, not the current selection. Clipboard shortcuts and context-menu commands use the shared text editing path. One module editor can be open at a time.

The **Onscreen** toggle after All controls controls Stage widgets per Puppet instance across phases. Visibility and slider size are session-local. Drag the left grip to move a widget and its right edge to resize a slider; value and key diamond stay in the same row. The Auto · last evaluation panel was removed in R381, without removing automatic evaluation.
