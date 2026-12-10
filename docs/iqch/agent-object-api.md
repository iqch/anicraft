# Structured agent object API (AC-R76; historical API introduction)

> **Transport update for current source:** R116+ provides a native MCP Streamable HTTP server in the running AniCraft GUI. The older `anicraft-cli --bridge` relay is not the current VectorCraft-to-AniCraft transport. The operations described below began with R76, but live-session access, authentication and compatibility must be checked against [the direct GUI MCP contract](../control-protocol.md). Do not treat the old bridge regression as proof of direct-server interoperability.

See [Python object API](python-object-api.md) for the shared authored property schema, [Context](composecraft-context.md) for compositor timing/fields, and [verification status](verification.md) for confirmed and pending tests.

This is an extension of the existing authenticated AniCraft MCP protocol (ADR 0104, 0124), not a second document model. The GUI-thread object service is used by embedded Python and live MCP. Headless MCP owns one Engine Session. Authored reads, revision checks, property edits, FX catalogue/parameter checks and history are shared Engine operations. The existing seven-tool MCP interface includes the five previous tools unchanged in name and two new tools:

* `anicraft_objects`: read-only operations.
* `anicraft_object_edit`: mutations. The live GUI service uses the existing busy/gesture queue and does not automatically replay mutation requests.

Both accept `{"operation":"…","params":{…}}`; the text content of the tool result contains a JSON value on success, and `isError=true` on an operation error. Bad tool arguments can instead produce a JSON-RPC error. Discover the tools using `tools/list`.

## Reads

| Operation | Parameters | Result |
|---|---|---|
| documents | none | list of document IDs, path, name, dirty/active state, revision |
| document.info | document | above plus stage, frame and scene counts |
| document.contents | document | revision, scenes with timeline trees, references including unavailable entries |
| scene.details | document, revision, scene | scene properties |
| layer.details | document, revision, scene, layer; optional keys:true | layer parameters and optionally authored keyframes |
| layer.details | additionally start | authored keyframe starting at this frame |
| layer.details | additionally path:{id,children:[{layer,start,id},…]} | nested authored object |
| document.metadata | document | revision and metadata value |
| templates | optional folder | builtin templates; user templates from explicit permitted folder for confined calls |
| fx.catalog | none | installed manifests, parameter types/defaults/options, ComposeCraft Context |
| ui | none | live viewport/timeline and active document state; headless has no GUI |

`scene` and `start` are zero-based indices. Object paths use authoring IDs, not evaluated draw order. Read-only referenced scenes and their authored keyframes are returned as snapshots within `document.contents`. A reference is not an editable local scene even if its scene index is the same. Do not strip reference identity to address an external object. Re-enumerate after any authored edit, Undo/Redo, or reload. IDs are valid within one running session, not stable across restarts. A headless replacement gives a new document ID. Live documents use the existing tab IDs; the startup placeholder can be replaced by the first real document.

## Writes

* `documents.new`: width/height/fps optional. `documents.open`: path. `documents.new_from_template`: template (builtin ID) or path. Headless replaces the current session and requires explicit `confirm:true` if dirty. Live opens or selects a tab.
* `document.save`: document, optional path/overwrite. `document.save_copy`: document, path, optional overwrite; does not mark original saved or change its path. `document.save_as_template`: document, folder, category, name, optional overwrite. Agent folder must be explicit/allowed for headless. Live protects paths of other open tabs. Never set overwrite without user consent.
* `document.activate`: document. `document.close`: document; only clean live tabs. Headless close is intentionally unsupported; use new/open or close the client.
* `document.undo`, `document.redo`: document and current revision.
* `document.set_metadata`: document, revision, value (JSON).
* `object.set_properties`: document, revision, scene, target, changes; layer for layer/keyframe/object/effect; start for keyframe/object; path for object; fx and package for effect. Uses the same authored-property command as Python, including validation and undo history. `changes` is an atomic patch. It is not a general JSON replacement of model internals. Example (numbers are placeholders obtained by reading):

```json
{"operation":"object.set_properties","params":{"document":12,"revision":8,"scene":0,"layer":3,"target":"effect","fx":1,"package":"anicraft.composecraft.graph","changes":{"parameters":{"context":{"strength":0.75,"center":[0.25,0.5]}}}}}
```

The Context value replaces that instance's dictionary; to patch fields read it first, merge locally, send back with current revision. `frame`/`time` are reserved. Layer and folder MB and FX stack have the same data contract as R75; there is no scene-level stack in the current model. Read `fx.catalog` for WGSL types; effect updates only write supplied parameter keys. Assign disabled instances via `target:layer`, `changes:{fx_stack:[…]}` if needed. The Engine validates individual FX parameters and changed values on confined stack edits (including legacy `layer.set_properties`). For a missing manifest, changed parameter values are rejected for agents. Embedded graph replacement is not offered to confined agents, including via legacy `layer.fx.script.set`. The trusted local editor and embedded Python retain their previous full-stack capabilities.

## Boundaries

No arbitrary Python execution, Python callbacks/menu editing, new addressed viewport/timeline setters, symbol-definition traversal or general graph mutation. Existing legacy commands remain discoverable and work on the active session. File roots are inherited from the existing automation policy; new paths and explicit texture inputs are checked. Installed FX manifests are trusted app resources, not arbitrary agent-supplied paths. This does not claim sandboxing of the contents of existing documents, shader code or all downstream external rendering/GUI integrations. Live tool execution uses the authenticated loopback MCP endpoint described in [the direct protocol](../control-protocol.md). Do not share its token or publish unredacted diagnostic logs.

## Verification

New Rust tests in CLI MCP and desktop object service check address/revision/undo and active tab restoration. Use `scripts/tests/mcp_regression/run_mcp_regression.py` from the separately supplied testing package for historical MCP stdio headless and authenticated CLI-bridge tests. Direct GUI HTTP MCP needs its own validation. Run the previous Python regression and R75 FX suite too. The R74 result of 156/156 is historical evidence for the Python API before the R76 refactor. It does not certify R75/R76. R76 Python facade mock tests and the simulated MCP transport passed during preparation, but no real headless/live MCP result or full R76 build result has been supplied. See [verification.md](verification.md) for the current status and CLI build instructions.
