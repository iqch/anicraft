<!-- AC-R341 — Onscreen Puppet controls use an explicit drag grip and session-local Stage-relative positions. Overlay input is above the Stage; property widgets retain their own interaction. -->

AC-R336 — Parallel harmonic bone fields (batches of four) and Jacobi grid updates (4096+ cells); parallel Delta Mush smoothing and detail restoration (256+ CVs). Preserve iteration barriers and influence order. Puppet sliders commit on release or after 100 ms without value changes while held; other widgets retain R314 timing. Thresholds are provisional.

<!-- AC-R316 — Insert auto as a JSON boolean true; highlight supported tag buttons in #009900. Resolve animation status using the selected instance layer, including authored Puppet overrides at ordinary timeline keys and sampled Classic Tween channels. -->

AC-R314 — Debounce interactive Puppet widget edits for 250 ms after the last change, with no commit while a pointer button is held. Draft values remain visible; accepted changes are committed after onChange. Automatic evaluation and Stage transforms retain their existing behavior.

AC-R312 — `ANICRAFT_TRUST_PUPPET_PYTHONCODE=1` grants process-wide Puppet Python approval without prompts or trust blobs, including actions, interactive onChange and automatic evaluation in Python-enabled builds. Callback return values, errors and layout validation remain effective. Set only for trusted documents; code executes with local permissions. Restart to change the setting.

AC-R300 — Puppet UI Editor reuses rows and draft validation across unchanged repaints. Save and Overwrite revalidate live data. Phase declarations use a per-thread index. Auto callback clip enumeration samples each eligible posed layer once per traversal.

# Puppet JSON layouts — AC-R228–R233

A named Puppet phase can describe how its external controls appear in the contextual Puppet Controls tab (R229). Paste a JSON object into **Frame → Description** on the designated phase layer. The `controls` array opts in to the protocol. A MovieClip's Symbol Description can provide a default layout when the selected phase does not define one. A phase layout takes precedence as a whole; arrays are not merged. Other descriptions remain ordinary text. No code executes during layout parsing, loading, or phase changes; R230 adds explicit Python action buttons; R231 separates inline execution from named module callbacks.

## Example

For a raw shape with actual element ID 3 on Layer 1, expose the Fill and Stroke RGB components and Stroke width in Puppet authoring. The example from the authoring request is:

```json
{
  "controls": [
    {"name":"CONTROLS", "type":"tab"},
    {"name":"Shape Color", "#":"Layer1.#shape3.Tint Color", "type":"rgb"},
    {"name":"Stroke Color", "#":"Layer1.#shape3.Stroke Color", "type":"rgb"},
    {"name":"Stroke Width", "#":"Layer1.#shape3.Stroke Width", "type":"float", "lim":[0.5,100]}
  ]
}
```

Place the prepared MovieClip as Puppet. Open **Puppet Controls**, beside Properties, and select the named phase at the top (R230). Inside it, the first custom tab is `CONTROLS`, with the two color pickers and a numeric width editor. A `tab` entry begins a new tab; subsequent entries belong to it until the next `tab`. Entries before the first explicit tab go into `Controls`. An extra **All controls** tab keeps the standard editor available. Tab selection is local GUI state, keyed by document, instance and phase. When a direct child is selected, Puppet Controls retains its target-filtered standard editor.

## Address and widget contract

- `name` is the visible tab or property label; `type` is the presentation. `#` addresses `Layer.Object.Property` by layer name and actual element ID (not a list index): `#shape3` requires a shape, `#clip3` a MovieClip, `#3` accepts the addressed direct element. Layer and property names ignore whitespace and case, so `Layer1` matches `Layer 1`. Duplicate normalized layer names are rejected. Layer names containing a dot and recursive element paths are not supported in this iteration.
- `Tint Color` on a shape is an alias for the **Fill color** group, while a tinted clip uses its actual Tint RGB channels. `Stroke Color` and `Stroke Width` address the existing stroke fields. Group names are the existing compound-editor names (e.g. Position, Scale); individual properties use their existing labels (e.g. X or Rotation).
- `rgb` uses three exposed color components and does not change alpha. `rgba` requires four exposed components. `float` uses one exposed numeric field; `vec2` uses a supported two-component group. `lim:[min,max]` restricts numeric editors to the intersection with the underlying field range. Limits are in the underlying UI units (e.g. pixels or percent), not a new engine constraint. Existing values are not automatically clamped when a layout opens; other editors/API and existing keys keep their previous values. Limits on color widgets, nonfinite limits, reversed or disjoint limits produce an entry error.
- The layout is presentation only: all addressed components must be visible and exposed on that phase. Values, Reset, individual channels, key diamonds and easing reuse the same commands as the original editor. The layout does not create or bypass declarations, change the source symbol, or create a parallel animation system.
- A malformed layout reports an error and leaves the standard editor available. Invalid addresses/types appear as diagnostic text in the custom tab; they do not bind to another property. JSON layouts are limited to 256 KiB and 4096 entries; the description field itself retains its original 8 MiB limit. A description without `controls` is not a layout. No new file version or dependency is required; the raw text remains stored as in R227.

## Clipboard

Description editors use stable focus and share native/raw Ctrl/Cmd+C, X, V and A normalization with the Python console, including builds without Python. Native clipboard events are not duplicated; raw paste falls back to platform clipboard text. Read-only descriptions can be selected/copied but not changed. The editor stays a plain text editor, not a JSON formatter.

## Acceptance

1. Paste the example using Ctrl+V, copy it back using Ctrl+A/C, save and reopen the source symbol. Check exact text, Unicode and multiline handling and that Stage clipboard commands do not run.
2. Expose RGB and width, switch placed instances and phases, confirm the custom tab, labels and width range. RGB edits must preserve alpha and use existing instance-local overrides. Confirm animation and Reset through existing keys, not a second value store.
3. Change the layer name, remove an exposure, try an invalid ID, add a duplicate layer name, switch to another phase, and paste invalid JSON. Confirm a diagnostic rather than wrong-object editing and that All controls remains available.
4. Check symbol-level default layout and phase-level precedence; confirm direct-child selection still shows only the selected child's exposed properties.

Parser/resolver and clipboard regression tests are included in source. No Cargo toolchain or Windows GUI was available to execute them during preparation; runtime acceptance remains pending.

## Animation consistency (R228)

Classic Tween now evaluates the union of matching-phase overrides, resolving a missing endpoint from the symbol phase without requiring an extra edit. F6 in Motion Tween keys exposed Puppet properties even if they have not been edited before; a split Classic key captures the evaluated state. Both custom and All controls use this path. Existing keys and format v13 are retained. Phase changes remain discrete, and spans without a tween remain holds. Regression scenarios: edit only one end of a Classic Tween, reverse the direction, Reset, split a Classic span, and use F6 before changing a Motion property.


## R230 — layout and actions

The inline `python:call` syntax in this historical example was replaced by `python:run` in R231; see the current protocol below.

```json
{
  "controls": [
    {"type":"tab","name":"CONTROLS"},
    {"type":"label","#":"LABEL BODY - <b>html enabled</b>","no wrap":true,"post-space":8},
    {"type":"icon","#":"icons/info.svg","size":20},
    {"name":"Stroke Width","#":"Layer1.#shape3.Stroke Width","type":"float","lim":[0.5,100],"pre-space":10},
    {"type":"button","#":"Button label","python:call":"print('123')","icon":"icons/run.png","size":20}
  ]
}
```

- `"no wrap":true` keeps the next visible item in the current row. Default false. Long explicit rows can scroll horizontally. `pre-space` and `post-space` are additional horizontal logical pixels (0–1024; default 0).
- `hidden:true` hides an item without taking space or resolving its property address; on a tab it hides the entire tab. This changes presentation only: existing exposed properties remain accessible in All controls.
- `label`: `#` is rich text, not a property address. Uses the shared AniCraft HTML text parser and native text layout: bold (where a bold system font is available, emphasis otherwise), italic, underline, supported font colors/sizes, line breaks and entities. No full browser/CSS, active links or script execution.
- `icon`: `#` is a local PNG or SVG path. `size` specifies the square display box in logical pixels (1–256, default 20). PNG retains color and aspect ratio; SVG uses AniCraft's existing outline subset and UI ink color. Absolute paths and paths relative to the saved document directory are supported; see [R232 shared icon resources](#r232--shared-icon-resources) for current search order and the PNG default. No network URLs; file/size limits apply. Missing icons show a diagnostic tooltip. Local icons are desktop-only.
- `button`: `#` is the button text; `icon` and `size` are optional. `python:call` is Python source (up to 64 KiB), executed only on explicit button interaction in the normal embedded Python session. First use of each exact source per open-document session requires confirmation showing the source; later clicks of approved code execute directly. This is not a sandbox: scripts run with the application's local permissions. Buttons are disabled without desktop Python support. Ordinary descriptions are never executed automatically. Missing icons do not prevent text button interaction.

Phase selection is above the JSON tabs; selecting another phase rebuilds its layout and clears any direct-child selection. All controls remains available; selection of a direct child keeps the existing child-filtered standard editor. No new native document format, binding or animation mechanism is introduced.

Acceptance: verify inline chains with hidden entries, spacing and narrow dock scrolling, hidden tabs, HTML styles and inert scripts, document-relative PNG/SVG, missing icons, old layouts, first-use approve/cancel, repeated approved clicks, changed source, disabled Python builds, phase change while a confirmation is open, and editing/animation after switching phases. Parser and asset regression tests are provided in source. Cargo and Windows GUI execution remain pending.

## R231 — Python modules and calls

In Frame Properties, choose **Python → Edit…** to edit the authored keyframe's Python module source in a separate multiline code editor. Save writes the entire text through `frame.python.set` (undoable); Cancel leaves the document unchanged. Source is separate from Actions, Label and Description. For a Puppet phase the source must be on its named keyframe on the designated label layer. A scene keyframe or a local symbol keyframe can store code as well; this revision invokes it only through a placed Puppet's phase buttons, not through timeline playback. The native document uses v14 only when at least one keyframe has nonempty source; older documents load with an empty field.

**Current JSON:**

```json
{"controls":[
  {"type":"tab","name":"CONTROLS"},
  {"type":"button","#":"Inline","python:run":"print('123')"},
  {"type":"button","#":"Apply","python:call":"apply"},
  {"type":"button","#":"Builtin","python:call":"print"}
]}
```

**Frame Python source:**

```python
count = 0

def apply(puppet):
	global count
	count += 1
	print(puppet.name, puppet.phase, puppet.module.count)
	for row in puppet.controls:
		if row['property'] == 'Stroke width':
			puppet.set_value(row['control'], 5.0)
	return
```

- `python:run`: the previous inline behavior, executed in the ordinary Python Console namespace (64 KiB). Replace legacy `python:call` code such as `print('123')` with this key. No automatic migration of arbitrary expressions.
- `python:call`: a bare callable name, not an expression or dotted path. Resolve from `builtins` first; if absent, resolve from the frame module. Invoke exactly `callback(puppet)`. Missing or noncallable names produce an error. Both action keys together are invalid. Existing icon, label and layout options are unchanged.
- A real Python module (`types.ModuleType`) is created on the first approved named call. Its full source is compiled and executed in its own namespace, with `anicraft` and `puppet` available, and is attached to the `anicraft.Puppet` object's `.module`. Calls reuse the module and its globals per document, placed instance and phase; a changed source replaces it. The cache is bounded to 64 entries; evicted/closed-document state is not persisted. Module loading never occurs when opening a document, painting a control, changing phase or saving source. First use of the exact action and module source requires approval. This is arbitrary local Python, not a sandbox.
- `puppet.id`, `symbol_id`, `document`, `name`, `phase`, `phase_frame`, `frame`, `controls`, `get_value(control)`, `set_value(control, value)`, `set_values([{control,value},...])` are available. `control` is the structured address from a row of `puppet.controls`. `None` resets a value. The engine uses normal exposed-property validation, animation and undo; the source definition is not changed. The live handle checks the active selected instance and phase, rejecting access after selection/context changes. It is not a general arbitrary-instance or recursive object API. Return values from callbacks are not used by the layout.
- `frame.python.get/set` take `scene` or `symbol`, `layer`, `frame` (zero-based authored key start); set also takes `source`. `puppet.inspect` includes `phase_python`. The editor is available without Python support, but executable buttons require desktop Python. Errors from module compilation or calls are reported to the normal Python error stream/status.

Acceptance: open and save the editor (including Ctrl+C/V), undo, reopen v14 and duplicate a symbol; verify a legacy document; call a builtin, a local function, and a missing name; verify persistent globals on repeated clicks, independent instance/phase modules, reload after editing, and animated values set by the callback. Confirm that no code runs on opening or changing phase. Rust compilation and GUI tests are pending.

## R232 — Shared icon resources

The `#` value of an `icon` entry and the `icon` value of a `button` use the same desktop asset search roots as Python menus. A Puppet name with no extension means `.png` only; request `.svg` explicitly. For example:

```json
{"controls":[{"type":"icon","#":"info","size":20},{"type":"button","#":"Apply","icon":"run","python:call":"apply"}]}
```

`info` resolves as `info.png`, and `run` as `run.png`. Bare names search the application's `<home>/assets/icons`, then each root in `ANICRAFT_ASSETS` in semicolon-list order (`<root>/icons`, or the root itself if already named `icons`). Duplicate roots are removed and quoted entries are accepted. A saved document's directory is a fallback for bare names. Explicit relative paths are tried beside the document first; `icons/foo` and `assets/icons/foo` also resolve as `foo.png` in the shared icons directories. Explicit absolute local paths remain supported. Older asset-relative paths outside `icons/` remain a fallback; unsaved documents may also use working-directory-relative paths. URLs and UNC/device paths remain rejected. Python menus retain their existing PNG/SVG fallback for extensionless names. Neither the decoder nor Python dispatch changes.

Acceptance: test standalone and button icons from multiple configured asset roots, root priority, a directly configured `icons` directory, PNG-only default, explicit SVG, and document-relative paths. A focused path-resolution regression is included; Rust and desktop execution remain pending.

## R233 — Interactive Python validation

A property descriptor (float, rgb, rgba or vec2) may declare a named `python:onChange` callback. It uses the **same builtin-first, phase-module-second lookup and cached Puppet/module** as `python:call`. The field is a bare callable name, not inline Python or a dotted expression.

```json
{"controls":[
  {"type":"tab","name":"CONTROLS"},
  {"name":"Stroke Width","#":"Layer1.#shape3.Stroke Width","type":"float","lim":[0.5,100],"python:onChange":"validate_width"},
  {"name":"Shape Color","#":"Layer1.#shape3.Tint Color","type":"rgb","python:onChange":"validate_color"}
]}
```

Frame Python source:

```python
def validate_width(puppet, parameter, values):
	old, new = values
	if new > 20:
		return False
	return

def validate_color(puppet, parameter, values):
	old, new = values
	print(parameter.name, old, new)
	return True
```

- Signature: `callback(puppet, parameter, [old, new])`. The third argument is one two-item list, not two separate arguments. `parameter` is an `anicraft.PuppetParameter` with read-only `name` (authored label), `address` (the `#` string), `type`, `controls` (structured addresses in component order), and `value` (current effective value). The latter reads through the live Puppet handle; access after a context change fails as with Puppet. Float values are scalars; RGB/RGBA/vec2 values are lists in component order and native control units. Shape fill/stroke RGBA are 0–1; other properties retain their existing units (e.g. Tint RGB is 0–255). A single component edit of a grouped descriptor still sends the complete group; unchanged components retain their current values.
- The callback runs synchronously **before** an interactive edit is committed. `parameter.value` still reads the old value. Exactly `False` rejects the proposed edit, `True` or `None` accepts it. Other results, a missing/noncallable function or an exception reject the edit and report a status/Python error. No proposed value or animation key is written by the UI on rejection; the normal gesture records no undo entry if the document has not changed. For multiple applicable callbacks, execute in layout order, stopping at the first veto. Duplicate bindings of the same callback to identical component addresses are collapsed. Acceptance writes the normal batch through the existing undoable animation path.
- Bindings apply to the exposed property across the JSON tabs, hidden entries, All controls, individual component editors, Reset and Selection/Free Transform/keyboard nudges of directly selectable children. A callback does not run for a no-op value, a key diamond without a value change, key insertion/removal or easing alone, playback/scrubbing, evaluation/rendering, document load, phase selection, Undo/Redo, or scripted/API edits (including `puppet.set_value(s)`). A malformed layout still falls back to the existing generic editor; only resolvable property descriptors in a valid active layout define callbacks. The existing phase-over-symbol layout precedence and address/exposure rules are unchanged.
- Before first use, explicitly enable **Python validation…** in Puppet Controls (the button is **Enable Python validation…**). Approval is scoped to the exact phase/symbol descriptions and module source in this document session, and can be revoked. Editing either description or source requires a fresh approval. No module runs on merely enabling, painting the controls or changing phase. Without approval or a desktop Python build, validated interactive edits are rejected, not silently accepted. As with other Puppet Python callbacks, this is arbitrary local Python, not a sandbox.
- A callback may deliberately perform script-side edits through the normal API; these do not recursively invoke onChange. Such explicit side effects are not rolled back by a veto. If the callback changes the pending property or its context (instance, selected child, phase, playhead or source/layout), an accepted proposal is discarded rather than writing stale data. Callbacks should be quick and normally be side-effect-free; dragging may invoke them for each proposed change.
- No new serialized fields or format version: the binding remains in Description and its implementation in Frame Python source. Existing scripts, modules and animation tracks remain unchanged.

Acceptance: test True/False/None and erroneous returns; unchanged values; scalar and grouped values including atomic components and Reset; reject without new keys/history; inspect the parameter object and module reuse with buttons; confirm All controls and direct-child Stage transform use the same contract; confirm script writes, F6, scrubbing, Undo/Redo and render do not call it; verify changed context/source, approval/revocation and no-Python build. `python scripts/tests/python_puppet_validation.py` exercises the actual embedded Python dispatcher using a mocked native host. Rust resolver, batch and pure-transform proposal regressions are included; Cargo and Windows GUI execution are pending.


## R268 — Channel addresses

Every exposed numeric channel has `id` (serialized Control) and `address` (readable path). Both can be used as the JSON `#` string and as a Python `puppet.channels[...]` key. `address` is `Layer.#ID.Property`, `#layerID.#ID.Property` for ambiguous or unsuitable layer names, or `#nativeID.Property` for Native NURBS, including Pasted and Debris. Use the exact returned address rather than constructing it. Right-click a Puppet Controls label to copy either identifier; compound controls list each component. A compound widget may use a component ID/address to select its group, provided all required components are exposed. Legacy `#shapeID` and `#clipID` paths remain supported. JSON layout and onChange resolve only exposed channels of the current phase. Renaming a layer can change its readable address; the serialized ID does not depend on its name.


## R270 — Named addresses

Readable addresses prefer authored element and curve names, with #ID for unnamed objects. Dots, percent signs and hash signs in names are percent-escaped. Duplicate addresses are ambiguous; use the stable ID or legacy numeric address. LayerRig bone and joint channels are supported from R271; see the following section.


### AC-R271: LayerRig Puppet channels

In Puppet authoring mode, select a bone or joint outside T-pose and use its Properties Puppet P menu. Bone Angle and joint X, Y, Rotation, Pushup along, Pushup normal and Pushup scale are exposed through the existing channel API and JSON address resolver. Positions are in rig-local pixels, angles in degrees, scale is a multiplier. Joint positions use IK and obey pins and constraints; clip effectors run afterwards. Named addresses use the authored rig layer and bone/joint name, with numeric fallback and stable serialized IDs. Rest Pushup radius/falloff and legacy armatures are not exposed by this revision.

## R274 — Default object groups

The automatic Puppet Controls list follows the timeline layer order and groups each object's parameters under a collapsed heading. Named symbol instances omit the numeric suffix. Shape and native curve headings include the owner layer. Explicit JSON layouts retain their authored ordering and grouping.

## R275 — Phase UI editor

Use Edit UI beside the Phase selector in Puppet Controls. The floating editor shows only the JSON controls array. Click a published channel in the left pane to insert its JSON address fragment at the text cursor; the right pane lists the supported fields and their allowed values. Save validates the actual layout parser and visible channel bindings, and updates the authored phase key's Description through the usual undoable command. No Python is executed during editing. Other JSON properties of Description are retained; existing plain-text notes are preserved in a description property when first creating a JSON layout. Malformed Description JSON must be corrected in the Description field before saving here.

Opening another symbol or phase while editing prompts to save, discard or cancel. Closing a dirty window offers the same choices. A later opening loads the current authored controls. If outside edits changed the controls array while the window is open, reopen the editor before saving.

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


AC-R303: The Puppet UI Editor header contains the phase path, Save/Reload, conditional Overwrite, JSON validation and unsaved status. Confirmation prompts remain below the editor.


## AC-R304 — Numeric sliders

AC-R304 — Puppet JSON controls support optional slider:true for scalar int/float widgets alongside the numeric editor. Slider bounds intersect field, declared channel and widget limits; integer sliders use whole steps. Unbounded controls without usable limits retain the numeric editor. Addressless float controls require lim for a slider. Existing validation and key writing are reused.

```json
{"type":"int","name":"Eye frame","#":"#eyeFrame","lim":[0,10],"slider":true}
```


### AC-R305 — enum and bool channels

Declare `{"type":"enum","name":"eyeState","values":["Open","Closed"],"default":"Open"}` or `{"type":"bool","name":"visible","default":true}` in phase `channels`. Bind with `{"type":"enum","name":"Eyes","#":"#eyeState"}` or `{"type":"bool","name":"Visible","#":"#visible"}`. Both use stepped keys. Enum dropdowns and bool checkboxes also appear in All controls. Python channel value/default and onChange arguments are strings or booleans; enum `values` lists choices. The existing numeric transport and tracks encode enum strings as stable 24-bit hashes and bool as 0/1. Reordering choices does not change keys; collisions within a declaration are rejected, removed choices are unresolved, and a replacement string with the same hash could alias an old key. No build or tests.


## Stage controls

AC-R306 — Set `"onscreen": true` on a Puppet controls entry to show it over the Stage when its instance is selected. Drag the left grip to move it independently of the artwork. The panel remains available. Positions belong to the UI session and are scoped by document, scene, symbol, instance, phase and layout path. Reordering the layout can reassign positions. Hidden tabs and hidden groups suppress descendants. Marking a group moves its contents together. Mark children individually to move them separately. Screen controls use the panel edit, key and callback paths. They are absent from rendered output.

```json
{"name":"Eyes","type":"enum","#":"#eyeState","onscreen":true}
```


AC-R317 — Automatic Puppet callbacks honor the same local trust blobs as interactive callbacks. Process-wide trust remains supported.


AC-R319 — PuppetClip.frame accepts in-range float samples and truncates them to an integer frame in both automatic and interactive Python contexts. Boolean, nonfinite and out-of-range values remain invalid. This addresses direct assignment of interpolated float channels to child frames; the reported callback has not been supplied or verified.

AC-R321 — Player traversal, controller overlays and child picking apply transient Puppet auto output after host tween sampling, including child clip frames. Empty phase controls fall back to the symbol layout.

AC-R322 — An automatic callback that raises or returns False loses its own writes only. Invalid output values are skipped individually. Puppet Controls → Auto · last evaluation shows the last recorded inputs, child frame writes and errors for the instance and phase. Opening it never runs Python.
