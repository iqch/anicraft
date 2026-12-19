# Embedded Python object API 1.0

**API documentation originally validated for AC-R76; R173 is the current reviewed source snapshot, not an R76 build.** See [embedding and console](python-embedding.md), [agent object API](agent-object-api.md), and [verification status](verification.md).

Available in the desktop application with the `python` feature. The legacy `anicraft.version` remains `0.2`; `anicraft.object_api_version` is `1.0`. The new API is exposed directly by `import anicraft` with no external Python module to install. Existing `execute`, `get_metadata`, `set_metadata`, `run_steps`, `add_menu`, `find_menu`, Qt and asyncio APIs remain available. `execute` is still an Engine command on the current session, including its existing replacement confirmation semantics for `file.new` / `file.open`; use `documents` for normal multi-tab lifecycle operations.

## Object hierarchy

```text
anicraft
├─ documents: Documents
│  └─ Document (live handle by tab ID)
│     ├─ scenes: tuple[Scene, ...] (local then referenced)
│     │  └─ timeline: tuple[Layer | LayerGroup, ...]
│     │     ├─ children: recursive tuple
│     │     ├─ motion_blur: MotionBlur
│     │     ├─ effects: tuple[Effect, ...]
│     │     └─ keyframes: tuple[Keyframe, ...]
│     │        └─ objects: tuple[Object, ...] (nested children)
│     └─ references: tuple[Reference, ...]
│        └─ scenes: tuple[Scene, ...]
├─ templates: Templates
│  └─ Template
└─ ui: UI
   ├─ viewport: Viewport
   ├─ timeline: Timeline
   └─ menu: Menu (registry)
```

`Documents` and `Templates` are iterable, have `len()` and support positional indexing/slicing. Iteration returns a snapshot of the collection. A `Document` is a live process-local tab ID, not a scene or a file path. It remains bound to the original tab when another tab is selected/reordered. Closing or replacing that document invalidates the handle (`ReferenceError` on access). A start-screen-only untouched placeholder is not listed. Tab IDs are not persisted across process restarts.

```python
import anicraft

for doc in anicraft.documents:
	print(doc.id, doc.name, doc.path, doc.dirty)
	for scene in doc.scenes:
		print(scene.name, scene.read_only, scene.available)
```

## Documents

| Member | Meaning |
|---|---|
| `documents.active` | Current Document, or `None` on an untouched start screen |
| `documents.get(id)` | Validated live Document by its ID |
| `documents.new(width=None, height=None, fps=None)` | Create a document through the normal tab mechanism; omitted dimensions/rate use the Engine defaults |
| `documents.open(path)` | Open by path (native format or supported import); already open file selects its existing tab |
| `documents.new_from_template(template)` | New untitled document from a Template |
| `doc.id`, `.name`, `.path`, `.dirty`, `.active` | Live document information; path is None when untitled |
| `doc.parameters` / `.get_parameters()` | Detached dictionary: ID, name, file, imported source, dirty/active flags, stage settings, local scene count, movie frame count |
| `doc.save(path=None, overwrite=False)` | Save this document. Supply a path for an untitled document. A supplied new path acts as Save As. Existing unrelated file needs explicit overwrite. Returns the saved path. |
| `doc.save_as(path, overwrite=False)` | Alias for save with an explicit path |
| `doc.save_copy(path, overwrite=False)` | Write a copy without changing source path, saved-state or undo history; returns path |
| `doc.save_as_template(name, category='My Templates', overwrite=False)` | Save in the configured template directory; returns Template. Does not replace the live document. |
| `doc.activate()` | Select the tab via the GUI |
| `doc.close()` | Close a clean document. Refuses unsaved changes rather than discarding them. |

Paths accepted by Python are strings or `os.PathLike`; saves require `.anicraft`. Save Copy refuses a destination belonging to any open document, even when overwrite is requested. Save and Save As refuse a different open document's destination. Save of a parked tab briefly selects it through the normal GUI and restores the previous active tab, including on an engine error; as with ordinary tab switching, ongoing playback/gestures may be settled. Save As uses the existing Engine convention for relative references. Save Copy and Save as Template rewrite external file reference paths in the **copy** to absolute paths so relocated copies retain the sources. A relative reference in an unsaved source cannot be resolved and raises an error. No source/reference file is modified by these two operations. Existing user templates are opened via the normal Engine template loader; pre-existing relative references in those templates retain that loader's existing behavior.

## Templates

`anicraft.templates` enumerates built-in templates then user templates in the same categories/order as the application. `templates.get(id)` finds a template by its ID (built-in key or user template path). `Template` has `id`, `name`, `kind` (`builtin` / `user`), `category`, `path` (`None` for built-in), `parameters` and `new_document()`. Built-ins additionally expose stage settings and frame count in parameters; user entries expose path and thumbnail from the native catalog. Saving a template uses the existing template command and thumbnail renderer.

```python
for template in anicraft.templates:
	print(template.category, template.name)

doc = anicraft.templates.get('social-square').new_document()
```

## References, scenes and timeline tree

`doc.scenes` includes local scenes in document order, followed by direct scene references in reference order and scenes in the source document's order. `doc.references` lists both symbol-library and scene-file references; the same namespace may occur in both scopes. `Reference` exposes `namespace`, `name`, `kind` (`symbols` / `scenes`), `path`, `enabled`, `available`, `error`, `parameters` (cached native catalog, folders, symbols, refresh revision) and `scenes`. Symbol-only references do not expose their source scenes as scene references. No recursive traversal of references-of-references is performed. Direct references are read via the engine's sequence resolver; a disabled reference is still inspectable if its file is accessible. An unavailable source keeps catalogued scene names as unavailable entries, with `parameters=None` and a `RuntimeError` on `.timeline`. No fabricated scene data is returned.

`Scene`: `name`, `index` (0-based source scene index; None for offline), `reference` (Reference or None), `read_only` (external), `available`, `parameters` / `get_parameters()`, `timeline` / `get_timeline()`. Parameters include name, description, declared duration, effective frame count, stage width/height/fps/background, guides. Host-specific visibility and motion blur overrides are applied to a transient referenced scene copy; the external source remains unchanged.

`Layer` and `LayerGroup` contain `id`, `name`, `kind`, `parameters` / `get_parameters()`, `children`, `read_only` (external). Only folders are `LayerGroup`; mask/guide layers can also have children and keep their own kind. Top-level items and every children tuple are ordered from top to bottom in the timeline. Parameters include description, visibility, locking, opacity, outline, onion, depth, colour, volume, mute, row height, mask type, folder parent, rig parent, pre/post visibility, motion blur and FX stack, keyframe count and layer frame count. Authored keyframes, nested artwork and validated property edits are available in the lower API described below.

```python
def dump(items, indent=0):
	for item in items:
		print('\t' * indent + item.name, item.kind, item.parameters['visible'])
		dump(item.children, indent + 1)
	return

for scene in anicraft.documents.active.scenes:
	if scene.available:
		dump(scene.timeline)
```

Reference and Template remain snapshots. Since R75, local Scene, Layer, LayerGroup, Keyframe, Object, MotionBlur and Effect are revision-guarded handles; reference artwork remains a detached read-only snapshot. Dictionaries returned by `.parameters` are detached copies.

## UI

`anicraft.ui.active_document`, `ui.activate_document(doc)` share the Documents mechanism. `ui.viewport` and `ui.timeline` are persistent singleton objects with live state via `.parameters` / `.get_parameters()`. `viewport.zoom` is egui points per stage pixel (not the UI's device-pixel percentage); `viewport.pan` is an (x,y) tuple. `timeline.frame` is zero-based, `timeline.frame_count` is the current timeline length; parameters also include current scene, reference namespace, selected local layer IDs, horizontal/vertical scroll and cell width. The reference inspector uses its own frame/zoom/pan rather than the host session's. A reference timeline's selected layer IDs are currently empty. Viewport/timeline mutation, playback, zoom and selection operations are deliberately deferred, since the first requested version only reserves these objects and reads their state.

`anicraft.ui.selection` returns a tuple of `Object` handles in Stage selection order, or `()` when empty. It reads authored elements at the current exposure (not interpolated values). Local scene objects use the existing revision-bound writable handles; objects inside symbol/group editors and inherited-only layers are read-only snapshots. Native NURBS, bones and sub-object control points are not represented by this Object API. Reacquire after unrelated document edits.

```python
for obj in anicraft.ui.selection:
	print(obj.id, obj.name, obj.kind)
```

`ui.menu` is a `Menu` registry, compatible with the existing `Menu(path)` class and callbacks:

```python
menu = anicraft.ui.menu
menu.add_menu('Pipeline/Tools', before='Help')
menu.add('Pipeline/Tools/Show document', lambda: print(anicraft.documents.active.name))
menu.add_separator('Pipeline/Tools')
menu.set_enabled('Pipeline/Tools/Show document', False)
menu.remove('Pipeline/Tools/Show document')
menu.remove_menu('Pipeline/Tools')
```

`get_menus()` and `find(path)` enumerate/find custom registrations. Remove operations affect Python-registered entries only; built-in menu commands are never removed. Duplicate labels in one custom menu are all affected by remove/enable; return value is count of affected entries (subtree removal includes registered paths). Custom submenus and commands retain the existing rendering order (submenus first, then commands/separators in registration order). Old module-level functions still work. For Qt menu creation use the existing Menu handle's `add_qmenu` method.

## Thread and lifecycle contract

All App and custom menu calls require an owning GUI callback (console, userSetup, menu callback, cooperative coroutine, or queued `qt_callback`). A background thread or native reentrant App borrow receives `RuntimeError`, not a blocking wait. The App is borrowed only for the duration of the existing Python callback using an optional pinned `scoped-tls-hkt` dependency; no unsafe code is added to AniCraft. No nested Qt event loop is introduced. The Windows safe Qt pump remains the default; optional revision display uses `ANICRAFT_SHOW_REVISION=ON` (see [embedding](python-embedding.md)). File operations are synchronous, and opening large referenced files can be slow; no background I/O contract is introduced in this version. Mutating lifecycle operations refuse when modal UI, close flow, export or FX editor prevents a safe tab switch.

## Verification

Replace the example path with your checkout. The R74 regression run passed 156/156 checks in the real Windows application. R75 scene/MB/FX and R76 shared service regressions are still awaiting their own reports; see [verification.md](verification.md).

Use the normal build (`scripts\build\build.cmd`); this resolves the additional exact optional dependency using the existing update policy. No Cargo.lock from an older checkout is supplied. Run from AniCraft's Python Console (after closing modal dialogs / FX editors):

```python
exec(compile(open(r'C:\path\to\anicraft\scripts\tests\python_object_api.py', encoding='utf-8').read(), 'python_object_api.py', 'exec'))
```

The script creates only test documents and temporary uniquely named template/menu registrations, closes only clean test documents, and emits `RESULT_ZIP` under `scripts\build\reports`. Test fixtures remain in that report folder for reproduction. Dirty test documents on failure are retained and reported instead of discarded. Existing documents are not edited; test project paths may appear in Recent and tab switching can settle playback/gestures. The test uses the real Engine and embedded GUI bridge, not a mocked host. There are also three targeted Rust unit tests in `python_objects.rs` (run `cargo test -p anicraft --features python --locked --jobs 8 python_objects_` after Cargo.lock is updated, only if a Rust test build is desired). A successful normal build plus the console test avoids rebuilding the entire release test suite just for the API smoke test.

## Lower object API (R71)

`anicraft.lower_api_version == "1.0"`. `layer.keyframes` / `get_keyframes()` enumerate authored keys in increasing zero-based start order. `keyframe_at(frame)` returns the key whose authored span contains the frame, or None; it does not synthesize hold, tween or continuation frames. `layer.objects` / `get_objects()` concatenate root objects of all keys; `objects_at(frame)` returns root objects for that authored span. `key.objects` / `get_objects()` give root artwork; `iter_objects(recursive=True)` on a layer or key traverses groups depth-first. `Object.children` enumerates nested group members, not symbol definitions. Object IDs can repeat across keys; the handle identifies the complete authored address, including the nested group path.

```python
for scene in anicraft.documents.active.scenes:
	if not scene.available:
		continue
	def visit(items):
		for layer in items:
			for key in layer.keyframes:
				for obj in key.iter_objects():
					print(layer.name, key.start, obj.kind, obj.name)
			visit(layer.children)
		return
	visit(scene.timeline)
```

`get_parameters()`, `get_property(name)`, `set_property(name, value)`, `set_properties(**changes)` and `set_parameters(dict)` are shared by layer, key and object. A successful mutating call is one Engine undo step. Re-enumerate `doc.scenes` after external edits, Undo/Redo, or a stale-handle ReferenceError. Handles created from one enumeration share a revision token updated by their own successful edits. Scene indices and frame starts are not permanent IDs. Reference writes raise PermissionError. Locked artwork and locked parent folders are protected. For an inactive tab the host uses the normal tab activation path and restores the previous tab; no implicit playhead move or auto-key is requested.

### Writable properties

| Target | Supported fields |
|---|---|
| Layer / LayerGroup | name, description, visible, locked, outline, onion, color (hex), height (1–3), opacity, volume (0–1), muted, depth, attached, pre_visibility, post_visibility, mask_mode (mask), motion_blur, fx_stack |
| Keyframe | label, duration (positive, no overlap; simple keys only for resizing), tween_orient, tween_keep_area, tween_easing (existing classic/shape tween; native easing schema) |
| Object | name, transform (local affine `{"m":[a,b,c,d,e,f]}`), color (native ColorEffect), alpha (0–1), fill_color, stroke_color, stroke_width (non-merged shapes), loop_mode, first_frame, playback, pivot (symbols), text_properties (native text.edit fields) |

```python
layer.set_properties(name='Artwork', opacity=0.75)
key.set_property('label', 'Pose A')
obj.set_properties(name='Character', alpha=0.8)
# Text only:
text_object.set_properties(text_properties={'text':'New label', 'size':24})
```

Native serialized values in `parameters` and `kind_data` can be inspected, but not all fields are writable. In particular IDs, raw path geometry, merged shape paint/transform, rig links and bone data, symbol definitions, raw motion/sound/script/hints, key creation/removal and arbitrary structural changes are outside this API. Use existing Engine commands for those operations. This API addresses authored keys and does not evaluate interpolated objects. The internal Engine command is revision-guarded and is not a portable replay recipe.

Integration test: run `scripts/tests/python_lower_api.py` inside AniCraft and collect `RESULT_ZIP` in `scripts/build/reports`. Standalone facade test: `python scripts/tests/python_lower_api_facade.py` (mock backend only).

## Scene properties, motion blur and assigned effects (R75)

`anicraft.effects_api_version == "1.0"`. Existing `object_api_version` and
`lower_api_version` remain unchanged. Local Scene handles now use the same revision
binding as layers and keyframes. Reference scenes remain immutable snapshots.

```python
scene = anicraft.documents.active.scenes[0]
scene.set_properties(name='Shot 01', description='Notes', duration_frames=100)
scene.set_property('guides', [{'axis':'vertical', 'at':200.0}])
for layer in scene.iter_layers():
	print(layer.name, layer.motion_blur.parameters)
	for fx in layer.effects:
		print(fx.id, fx.package, fx.enabled, fx.parameters)
```

Scene properties writable in R75: name, description, minimum duration in frames
(zero means automatic), and guides. `frame_count` is derived, and the stage is a
shared document property, not an independent scene setting. `iter_layers()` walks
all timeline rows depth-first in timeline order; `recursive=False` returns roots.

**Scope boundary:** the current document/render model has no independent scene
motion-blur configuration or scene FX stack. Layer and folder motion blur and FX
are real authored values; there is no synthetic Scene.motion_blur or Scene.fx.
A real whole-scene effect or exposure requires a separate document/rendering
feature. A group in this API means LayerGroup (a timeline folder), not a vector
Group element inside an authored keyframe.

### MotionBlur

`layer.motion_blur` and `folder.motion_blur` return a live `MotionBlur` handle.
`parameters`/`get_parameters`, `get_property`, `set_property`, `set_properties` and
`set_parameters` work as in the other object APIs. Setters merge only the supplied
fields into the existing settings (unlike replacement of a raw `motion_blur`
dictionary). All existing fields are available: enabled, shutter (frames), samples,
sampling (`grid`/`stochastic`), filter (`box`/`gaussian`/`catmull_rom`/`sinc`),
subpixel_x, subpixel_y, and curve (ordered phase/visibility points). Existing native
limits and layer-kind checks apply. Unknown field names are rejected.

```python
layer.motion_blur.set_properties(enabled=True, shutter=0.5, samples=8)
layer.motion_blur.set_property('curve', [{'phase':0.0,'visibility':0.0}, {'phase':1.0,'visibility':1.0}])
```

### Effect

`layer.effects` (alias `layer.fx`) returns the ordered assigned FX instances;
`layer.get_effect(instance_id)` finds a specific instance. The handle is guarded
by document revision and addresses the assigned ID plus package within the layer.
`id`, `package`, `read_only` and `enabled` identify the instance. `schema` returns
the installed manifest description (or None for a missing package).
`parameters` includes manifest defaults where an authored value is absent.
`set_parameter`/`get_parameter` alias `set_property`/`get_property`.
`set_properties` and `set_parameters` patch the supplied parameter names only;
`configure(enabled=..., parameters={...})` can combine the enabled state and
parameter changes in one undo step. `set_enabled(bool)` is a convenience method.
Unknown manifest parameter names and invalid types are rejected on this API:
float (finite f32), RGBA color (four normalized components), texture (path/bitmap
string or null), enum (declared choices), spline (native array or NURBS object).
Manifest-independent limits of the document validator still apply. Missing
packages retain stored parameters; the dedicated setter can change existing keys
but cannot infer their absent schema or add unknown keys. R76 checks individual effect updates in the shared Engine as well as the Python facade. Confined agent calls reject changed values if the manifest is missing; trusted local Python may still update existing keys. Confined raw stack changes are also validated and cannot replace embedded graph scripts. See [agent-object-api.md](agent-object-api.md).

```python
fx = layer.effects[0]
print(fx.schema)
fx.set_parameter('amount', 0.5)  # if that parameter exists on the package
fx.set_enabled(False)
```

`anicraft.fx_catalog()` returns `{'packages': [...], 'errors': [...]}` with the
package ID, label, parameter name, type, default and enum options. This is a scan of
the existing manifest catalogue, not a shader loading/rendering operation.

### ComposeCraft FX

For `anicraft.composecraft.graph`, the dedicated Effect API exposes only the
per-instance Context dictionary as a parameter. `set_context(dict)` replaces it;
`update_context(**fields)` merges fields into the current dictionary. Values remain
JSON values (numbers, strings, bools, arrays, etc.); reserved `frame` and `time`
are host-owned and cannot be assigned. The existing 1 MiB limit remains in effect.
No graph edit, node control or binding edit is introduced. The original raw
`layer.set_property('fx_stack', ...)` API is kept for compatibility, including
existing stack assignment/replacement semantics.

```python
for fx in layer.effects:
	if fx.package == 'anicraft.composecraft.graph':
		fx.update_context(strength=0.75, center=[0.5, 0.5])
```

Changes go through the existing undoable authored-data command; sibling instances
and their order are preserved. Revision guards, reference read-only policy,
parent-folder locking and nonactive-document targeting are retained. Re-enumerate
after external edits or Undo/Redo. As in the previous raw-stack API, do not reuse
an instance ID for a different instance within the same enumeration.

### R75 verification

Run `scripts/tests/python_effects_api.py` in the embedded console, with modal
dialogs and external FX editors closed. It creates fresh fixture documents,
checks scene properties, all MB fields, each discovered manifest's parameters,
independent ComposeCraft context instances, rejected edits, Undo/Redo, references,
and save/reopen. It emits `RESULT_ZIP` in `scripts/build/reports`; the catalog is
included. It exercises stored parameters and validation, not image correctness.
The existing R74 regression suite remains applicable. Offline test:
`python scripts/tests/python_effects_api_facade.py` (transport simulation only).

## Puppet channels (R262)

Select one Puppet MovieClip with an active phase and obtain it from `anicraft.ui.selection`. `obj.puppet.channels` is a tuple-like collection of live numeric channels. Index by integer, unique property name, canonical `id`, or `target + " / " + name`. Ambiguous names raise KeyError. `value` is the sampled current value; assignment uses the existing Puppet engine command (None resets). `default`, `target`, `type`, `animated` (motion track in the current span), and `id` are read-only. Reacquire after changing selection or phase. The existing selection-scoped write restrictions apply; this is not an arbitrary off-selection object API. Python writes use engine validation, not the interactive layout onChange callback.


## R268 — Channel addresses

Every exposed numeric channel has `id` (serialized Control) and `address` (readable path). Both can be used as the JSON `#` string and as a Python `puppet.channels[...]` key. `address` is `Layer.#ID.Property`, `#layerID.#ID.Property` for ambiguous or unsuitable layer names, or `#nativeID.Property` for Native NURBS, including Pasted and Debris. Use the exact returned address rather than constructing it. Right-click a Puppet Controls label to copy either identifier; compound controls list each component. A compound widget may use a component ID/address to select its group, provided all required components are exposed. Legacy `#shapeID` and `#clipID` paths remain supported. JSON layout and onChange resolve only exposed channels of the current phase. Renaming a layer can change its readable address; the serialized ID does not depend on its name.


## R270 — Named addresses

Readable addresses prefer authored element and curve names, with #ID for unnamed objects. Dots, percent signs and hash signs in names are percent-escaped. Duplicate addresses are ambiguous; use the stable ID or legacy numeric address. LayerRig bone and joint channels are supported from R271; see the following section.


### AC-R271: LayerRig Puppet channels

In Puppet authoring mode, select a bone or joint outside T-pose and use its Properties Puppet P menu. Bone Angle and joint X, Y, Rotation, Pushup along, Pushup normal and Pushup scale are exposed through the existing channel API and JSON address resolver. Positions are in rig-local pixels, angles in degrees, scale is a multiplier. Joint positions use IK and obey pins and constraints; clip effectors run afterwards. Named addresses use the authored rig layer and bone/joint name, with numeric fallback and stable serialized IDs. Rest Pushup radius/falloff and legacy armatures are not exposed by this revision.

## R272 — Joint choices

`channel.choices` returns a dictionary of numeric values and display labels. Joint constraint uses Free=0, Pinned=1, Sticky=2. Effector uses -1 for the authored binding, 0 for None, or a named host MovieClip instance ID; choice tracks are stepped. IDs above 16777216 are excluded from the menu because tracks store f32. `None` assigned to `channel.value` resets the override; it is distinct from the numeric effector value 0. See [current handoff](developer-handoff-r276.md).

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


### AC-R305 — enum and bool channels

Declare `{"type":"enum","name":"eyeState","values":["Open","Closed"],"default":"Open"}` or `{"type":"bool","name":"visible","default":true}` in phase `channels`. Bind with `{"type":"enum","name":"Eyes","#":"#eyeState"}` or `{"type":"bool","name":"Visible","#":"#visible"}`. Both use stepped keys. Enum dropdowns and bool checkboxes also appear in All controls. Python channel value/default and onChange arguments are strings or booleans; enum `values` lists choices. The existing numeric transport and tracks encode enum strings as stable 24-bit hashes and bool as 0/1. Reordering choices does not change keys; collisions within a declaration are rejected, removed choices are unresolved, and a replacement string with the same hash could alias an old key. No build or tests.


AC-R319 — PuppetClip.frame accepts in-range float samples and truncates them to an integer frame in both automatic and interactive Python contexts. Boolean, nonfinite and out-of-range values remain invalid. This addresses direct assignment of interpolated float channels to child frames; the reported callback has not been supplied or verified.
