## AC-R355 — Publish root joint Show in Clip as a stepped Boolean Puppet channel; instance overrides affect editor overlays only.

## AC-R354 — Fix Show in Clip field ownership: declare the serde-defaulted flag on JointStyle, not Bone.

## AC-R353 — Root Joint Properties: Show in Clip (default off), editor-only descendant rig overlay in placed clips using evaluated instance pose and transform. No artwork or export changes.

## AC-R352 — Timeline: separate disclosure and layer icon hit targets for rig hosts and Bones with Effectors. Double-click the layer icon to open Layer Properties; disclosure and rename remain independent.

## AC-R351 — Fix Puppet binding preview compilation: adapt layer iterator predicates to Arc<Layer> and use the current egui unique tooltip ID API. No binding math changes.

## AC-R350 — Bind Regions: discard nonpositive final weights after all region operations, then normalize positive weights jointly per vertex without an influence cap. Shape, NURBS, pins and binding diagnostics share the result. Unbound vertices retain their rest skinning position. Supersedes R343 raw-weight behavior.

## AC-R348 — Artwork Layer Properties: Delta Mush enabled by default; disabling skips native layer-rig smoothing in rendering, geometry queries and pins, preserving skinning and Pushup. Undoable layer.set_properties delta_mush boolean.

## AC-R347 — Puppet authoring: selected-bone binding overlay in working pose, with signed corrected weights on hover. Reuse asynchronous binding diagnostics; display posed CVs before Delta Mush smoothing. No editing or binding changes.

## AC-R346 — Stage renderer diagnostics and explicit preview reset. Report background batch counters, queue, worker state, retired results and scene item counts. Reset clears preview caches and recreates the GPU preview renderer; a terminated worker can be restarted. No document changes.

## AC-R345 — Independent artwork, Bones and Effectors row locks. Bone hit testing, selection upkeep and pose reset no longer inherit the artwork host lock. Existing per-layer lock persistence and explicit folder-wide locking are retained. Timeline lock tooltips identify the independent editing scope.

## AC-R344 — Fix R343 Shape skinning compilation: expose region-aware deformation with an explicit raw-weight flag; preserve normalized legacy entry point.

## AC-R343 — Active Bind Regions correct modern layer-rig weights in stored order using Craft NURBS R17 default distance profile (first contour inner, second outer). Add uses value to zero; Mult value to one; Replace constant value. Only sites inside outer contour are affected, including previously unbound sites. Zero final weights are removed; no renormalization or influence cap after correction. Shape and native deformation and T-pose diagnostics share the correction. Invalid region snapshots are skipped. Legacy skinning unchanged.

## AC-R342 — Bind Regions: select two ordinary closed single-contour NURBS (without attachments), then select one bone. Properties > Create Bind Region captures independent pre-skinning contour snapshots in timeline coordinates in the current bone key. Each region has Active (true), Value (1.0), Mode (Add/Mult/Replace; Add default), and Remove. Commands bone.bind_region_add/set/remove are undoable. Existing documents default to an empty region list. No skinning or pose changes are performed by these commands.

<!-- AC-R341 — Onscreen Puppet controls use an explicit drag grip and session-local Stage-relative positions. Overlay input is above the Stage; property widgets retain their own interaction. -->

## AC-R340 — Preserve authoring T-pose in the synthetic Stage symbol; placed instances retain working poses. Restrict binding and Pushup previews to native artwork in the displayed key. Legacy anchor deformation skips T-pose.

AC-R339 — Bone keys store independent skeletons, poses and skin bindings. F6 copies the current rig and F7 starts an empty key. Older layer rigs migrate to keys on load. Puppet phases hold internal geometry and joint poses between labels. Placed puppets use the working pose and retain external control animation.

<!-- AC-R338 — Reset to T-pose resets the selected bone/joint subtree and bound effectors by default in the UI; Ctrl preserves single-target behavior. The command accepts subtree:true, defaults to the historical behavior for API callers, and uses exact authored keys. Locked, missing or ambiguous effector targets reject the entire command. -->

<!-- AC-R337 — Library deletion removes native geometry owned by deleted symbol timelines, including nested group layers, while preserving surviving layer owners. Existing save validation remains enabled. -->

<!-- AC-R336 — Parallel harmonic bone fields (batches of four) and Jacobi grid updates (4096+ cells); parallel Delta Mush smoothing and detail restoration (256+ CVs). Preserve iteration barriers and influence order. Puppet sliders commit on release or after 100 ms without value changes while held; other widgets retain R314 timing. Thresholds are provisional. -->

<!-- AC-R335 — Fix R333 parallel deformation compilation: return false for a non-invertible Shape transform inside the worker closure; explicitly preserve the native object reference lifetime through the batch worker. No change to parallel scheduling or deformation math. -->

<!-- AC-R334 — Parallel indexed NURBS CV deformation and Pushup (64+ controls), coordinate transforms (256+ controls), and legacy anchor displacement (64+ controls). Reuse Rayon; preserve influence order, ordered path updates and sequential Delta Mush. Thresholds are provisional; no build or benchmark. -->

<!-- AC-R333 — Parallel bone deformation of independent native objects in bounded batches within a layer stack slot or symbol stratum; parallel LayerRig shape processing. Preserve ordered DisplayList emission, serial Puppet sampling and raster pixel budget. No change to skinning math or file format. -->

<!-- AC-R332 — Reuse sampled and bone-deformed Geometry Pin source files and resolved paths across pins and layers within one timeline evaluation. Keep authored-CV and refined geometry separate; discard cache at evaluation end. No change to deformation math or document format. -->

<!-- AC-R331 — Headless render callbacks can read the evaluated document snapshot through the shared object API; authored mutations remain forbidden during evaluation. Release headless Python registrations on session destruction and prepare replacements opened by CLI or Python. -->
<!-- AC-R330 — Headless Python script command using shared Python object classes, engine object service and Puppet selection context. Initialize API before phase modules. Render-worker document API and full headless lifecycle remain pending. -->

<!-- AC-R329 — Prepare Python modules on GUI open and startup and all CLI open paths; identify modules by authored phase key; automatic evaluation uses prepared modules only. -->
<!-- AC-R328 — Shared Puppet identity registry for automatic and interactive access; thread-local sampled context; release on tab close/session replacement; CLI file-open module preparation. -->
<!-- AC-R327 — Shared phase module registry for automatic and interactive callbacks; eager preparation on GUI document revision; initialize replacement before editor Save; selected_puppet exposes the module. Separate live and sampled Puppet handles remain. -->

<!-- AC-R326 — Remove Puppet Python trust gates, approval dialogs and trust epoch. Retain previous interactive module until replacement initialization succeeds. Unified runtime and eager initialization remain pending. -->

<!-- AC-R325 — Share the automatic Python evaluator across threads; retain one user module and Puppet per document, symbol, instance and phase. Refresh sampled context and clear writes for each evaluation; recreate on source or trust epoch changes. Serialize Python evaluation across workers. Runtime objects remain until process exit; interactive Python path unchanged. -->
<!-- AC-R324 — Reuse the automatic Puppet Python evaluator per thread and cache up to 64 compiled phase sources per evaluator. Each callback evaluation still creates a fresh Puppet and user module. No change to frame cache or callback ordering. -->

<!-- AC-R316 — Insert auto as a JSON boolean true; highlight supported tag buttons in #009900. Resolve animation status using the selected instance layer, including authored Puppet overrides at ordinary timeline keys and sampled Classic Tween channels. -->

<!-- AC-R315 — Retain Puppet selection, channel rows and resolved inspector tabs across UI passes until document revision, frame or selection context changes. Ignore unchanged numeric slider samples and commit settled edits as discrete commands. Automatic Python evaluation remains unchanged. -->

<!-- AC-R314 — Debounce interactive Puppet widget edits for 250 ms after the last change, with no commit while a pointer button is held. Draft values remain visible; accepted changes are committed after onChange. Automatic evaluation and Stage transforms retain their existing behavior. -->

<!-- AC-R313 — Restore automatic Puppet callback Row initialization and enum/bool metadata and typed event values lost in R312; retain process-wide Python trust setting. -->

<!-- AC-R312 — `ANICRAFT_TRUST_PUPPET_PYTHONCODE=1` grants process-wide Puppet Python approval without prompts or trust blobs, including actions, interactive onChange and automatic evaluation in Python-enabled builds. Callback return values, errors and layout validation remain effective. Set only for trusted documents; code executes with local permissions. Restart to change the setting. -->

<!-- AC-R311 — Stage selection skips unused Free Transform calculations, limits merge-shape lookup to selection and hover, skips stipple preparation for symbols, and reuses motion previews and single-selection bounds. -->

<!-- AC-R310 — Share selected layer evaluation within each Puppet UI pass. Cache parsed layouts and onscreen descriptors by exact description text, index live values and tracks, and throttle icon filesystem lookups (including misses) to once per second per icon. -->

<!-- AC-R309 — Puppet numeric sliders use remaining row width before the value field. Motion track keys use #009900, sampled track values #779900; color swatches retain their color with a status outline. Double-click value widgets replaces Reset buttons and uses the existing reset command. Addressless widgets reset to their session default. -->

<!-- AC-R308 — Puppet groups accept an optional icon using the standard PNG/SVG lookup and 20-point size. Missing icons are omitted without a placeholder. -->

<!-- AC-R307 — Resolve phase-local #channel addresses separately from geometry addresses; report missing or invalid declarations and incompatible widgets explicitly. Existing channel declarations and keys are not modified. -->

<!-- AC-R306 — Set `"onscreen": true` on a Puppet controls entry to show it over the Stage when its instance is selected. Drag the left grip to move it independently of the artwork. The panel remains available. -->

<!-- AC-R305: Puppet enum and bool declarations, dropdown/checkbox, stepped keys and typed Python values. Enum strings use stable 24-bit scalar codes; colliding declarations are rejected. Removed choices display Missing value. -->
<!-- AC-R304 — Puppet JSON controls support optional slider:true for scalar int/float widgets alongside the numeric editor. Slider bounds intersect field, declared channel and widget limits; integer sliders use whole steps. Unbounded controls without usable limits retain the numeric editor. Addressless float controls require lim for a slider. Existing validation and key writing are reused. -->

<!-- AC-R303 — Puppet UI Editor places path, Save, Reload, Overwrite and validation/dirty status in the header, reclaiming editor height. Confirmation prompts remain below the editor. -->

<!-- AC-R302 — Local Puppet trust blobs: phase Description `trust key` identifies a 256-bit random key. The blob binds exact phase and symbol Description plus Python module by SHA-256. Local trusted directories are configured with ANICRAFT_TRUST_BLOBS (platform path list); current directory fallback when unset. Positive and negative decisions are cached per exact content for the process. Trust key menu on writable Puppet label frames creates a new blob and updates Description. Covers button actions, interactive validators and automatic evaluation. Keep directories writable only by trusted users; blobs are local approval records, not signatures. Restart to revoke or discover externally added blobs; changes to bound content require a new approval. -->

<!-- AC-R301 — On Windows with Python, floating panels, Test Movie and dialogs use separate owned windows. They stay above AniCraft without global topmost. Modal dialogs block input to the owner and sibling tools until dismissal. Embedded hosts retain the in-editor fallback. -->
<!-- AC-R300 — Puppet UI Editor reuses rows and draft validation across unchanged repaints. Save and Overwrite revalidate live data. Phase declarations use a per-thread index. Auto callback clip enumeration samples each eligible posed layer once per traversal. -->
<!-- AC-R299: Puppet UI Editor offers confirmed Reload and Overwrite recovery. Overwrite validates the draft against the live phase, preserves all other Description fields, and refuses if controls changed again after confirmation was requested. Reload discards the draft only after confirmation. -->
<!-- R298: auto onChange old is the last successful sampled value per document, instance path, phase and callback/control identity; first sample uses None. Identical consecutive inputs reuse output; history is bounded to 256 entries. Parallel sampling order is not timeline order. -->
<!-- R297: shared Puppet address resolver, document-session approval and bounded evaluation memoization. Auto callbacks receive the declared/source default as old, not the previous timeline sample. Evaluation proxies support channels and clips, not live document editing. -->
# AniCraft: production workflow extensions and upstream collaboration proposal

**Discussion package · 2026-12-23 · AC-R392 (documentation for AC-R391 runtime source)**
**Upstream:** [storytold/anicraft](https://github.com/storytold/anicraft) · **Fork:** [iqch/anicraft](https://github.com/iqch/anicraft)

This proposal describes the production-oriented work in our fork and invites an architectural discussion with the maintainers. It is not a request to merge the entire fork, replace upstream's workflow, or accept every external dependency. We would like to determine which ideas fit AniCraft, which interfaces would be useful to upstream, and how to separate any contributions into reviewable changes.

Start with the [issue text](docs/iqch/upstream-issue.md), [developer handoff](docs/iqch/developer-handoff-r240.md) and [engineering index](docs/iqch/README.md). The current source inventory is based on AC-R378 plus R379–R391 deltas; R240 updates documentation only, R241 refines appearance, selection and Properties; R244–R248 extend scene copies, Puppet controller editing and rig workflow. The older [R211 handoff](docs/iqch/developer-handoff-r211.md) and [verification records](docs/iqch/verification.md) remain historical evidence. No current upstream HEAD or passing AC-R219–R275 build is asserted.

## Current source additions (R373–R391)

- **Asset Warp (R383–R389):** Classic/ARAP deformation, Grid/Alpha topology, bone-driven pins and optional contour constraints, weight overlays and Ctrl-drag pin relocation. [Workflow and limits](docs/iqch/asset-warp.md).
- **LayerRig (R379–R391):** spring-aware opposing IK candidates, root-to-leaf effectors, Split/Mirror, interactive rest-subtree rotation, and T-pose switching independently of layer locks. [Rig workflow](docs/iqch/layer-rig-joint-effectors.md).
- **Stage and Timeline (R377–R380):** relocated navigation, U/Ctrl+U, shared rig preparation, bounded NURBS cache, ordered parallel rasterization, interactive cancellation and cumulative diagnostics. [GUI and rendering](docs/iqch/gui-and-workflow.md).
- **Puppet and NURBS (R373–R382):** native Debris Cutout, expanded appearance channels, non-modal Python editor and resizable per-instance onscreen controls. [Puppet](docs/iqch/puppet-controls.md) · [Attachments](docs/iqch/native-nurbs-attachments.md).

Upstream review should isolate mesh topology and deformation from editor state, preserve serialized defaults and deterministic compositing, and verify spring/effector constraints, cache invalidation, cancellation and export parity independently. Alpha topology and ARAP are source implementations, not validated production guarantees. R392 changes documentation only.

## 1. Production motivation

Our goal is to extend AniCraft into a connected 2D production workflow without duplicating its animation engine: editable artwork, reusable scenes and assets, character rigs, shot assembly, layer effects, external geometry and pipeline automation. Source documents should remain independent; hosts should own their local placements and overrides; artists should be able to work interactively without flattening the underlying scene prematurely. Existing upstream facilities are reused rather than claimed as fork inventions. A comparison against the maintainers' chosen upstream commit is still needed to establish exact contribution boundaries.

## 2. Scene organization, timing and references

- **External references:** namespaced external symbol libraries and scene documents, reusable linked instances, source inspection and reload, missing-link handling. The Reference Editor has per-source unload/delete/reload, immediately creates and selects a new reference, imports scenes by default and keeps its window bounded. See [references](docs/iqch/external-references.md) and [Reference Editor](docs/iqch/references-editor.md).
- **Phase-local Puppet controls (R224–R226):** a prepared local MovieClip defines named phases and phase-specific externally editable numeric properties. Placed instances select a named phase and override declared values without modifying the Library definition. Initial direct-artwork implementation; R226 adds Motion Tween keys, compound property editors and direct child selection; recursive exposure remains pending; native and LayerRig channels were added in later revisions. [Contract and acceptance](docs/iqch/puppet-controls.md).
- **Copy Scene to MovieClip (R244):** Modify > Scene > Copy Scene to MovieClip creates an editable local Library symbol from the scene timeline, leaving the original untouched. Native NURBS and authored keys are copied; internal FX routing, bone anchors, effectors and data bindings are remapped. Nested Library assets and external inputs remain shared. Ordinary scenes without a camera are supported. Command: `scene.copy_to_movieclip` (`scene?`, `name?`).
- **NURBS editing and Pin (R250)**. Multi-select attachment CVs, transform the set, hide transient Debris from output and constrain a MovieClip to a curve or an ordered pair/triple of CVs. AniCraft stores the constraints and flags locally in v17. No change to the Craft NURBS file format. [Workflow](README.md#ac-r250--nurbs-multi-edit-and-movieclip-pins).
- **LayerRig evaluation (R249):** a modern Bones sublayer owns every drawable on its host layer, in the currently evaluated timeline, including MovieClips. The single host pose drives ordinary and native artwork; legacy anchor assignments cannot gate modern NURBS deformation. The source regression covers actual pixel/geometry changes, not just joint references. Runtime acceptance and the reported document repro remain pending.
- **Puppet service-layer controllers (R245):** direct MovieClips on visible editor-only and Guide layers can expose numeric controls and opt in to per-phase selection. Selected Puppet instances show editor-only locators; exposed transforms drive layer parenting and clip-effector IK for ordinary artwork and Native NURBS. Locators remain outside the movie display list. [Workflow and limits](docs/iqch/puppet-controls.md#r245--service-layer-controllers).
- **Linked Scene MovieClip:** a linked scene can be placed as one host-owned clip with full source-Stage transform bounds. Source layers, native curves and supported FX are rendered into a transient native-resolution source image. Picking a painted part selects the local clip rather than an element in the source. In Time, Out Time and Playing Speed are per-instance, including linked and armature MovieClips; source symbols remain transient/read-only. Puppet retains its authored fixed phase. See [R205](docs/progress/2026-12-09-ac-r205-linked-movieclip-selection-and-hydra-layout.md) and [R218](docs/progress/2026-12-10-ac-r218-movieclip-playing-speed.md).
- **Extended Scene:** a local or externally referenced scene can be a base whose individual source layers are inherited into the derived Timeline. Inherited layers remain read-only and ordered; local artwork layers may be inserted between them. Visibility, motion blur, all FX and individual existing effects may be overridden locally. Persist overlays and overrides, not copies of the resolved base. This is distinct from placing a whole-scene MovieClip; the extended document may require format v10. Recursive foreign references, source time offsets and GPU FX parity need further validation. See [Scene Extension](docs/iqch/scene-extension.md).
- **Layer timing:** independent scene duration and before/after authored-range modes Off, Hold and Continue support exposure without manufacturing artwork on empty layers. See [timing](docs/iqch/layer-boundaries-and-scene-duration.md).
- **Sequence Editor:** early prototype for local/referenced clips, tracks, overlap, trim, signed speed, retiming and opacity. It is not a completed non-linear editor. See [Sequence Editor](docs/iqch/sequence-editor.md).
- **Production metadata:** persistent scene/layer/symbol/keyframe descriptions, Movie Explorer note editors and JSON export/merge. See [metadata](docs/iqch/scene-and-layer-descriptions.md).

## 3. Native NURBS artwork

Native CurveFile-backed objects preserve rational curve geometry and color through editing, animation, skinning and composition. Supported source candidates include colored strokes, Debris, Raster on Path and Region representations, import/export and routing of geometry to layer FX. Native Draw/Edit tools expose authored CVs, weights and style. Existing Timeline keys address geometry and animatable values; no separate animation engine is introduced. Native shapes remain independently selectable and transformable, with ordering shared by symbol/Hydra instances in the non-Shape portion of a layer. See [native geometry](docs/iqch/native-nurbs-keyframes-and-bones.md) and [implementation notes](docs/iqch/native-nurbs-phase-a-r80.md).

**AC-R235–R239 — animated NURBS attachments and editing workflow:** create Pasted curves and live Debris from two selected native objects; open pasted contours replace a base interval, closed pasted contours attach without replacing it. Edit the shared domain, Position, signed Scale, and individual CV offsets in the base's parameter/tangent/normal frame; weight is continuous, Corner is stepped. Debris supports Phase, Normal offset, instance RGBA, explicit new phase coordinates and extraction as independent current-frame NURBS. Colored NURBS additionally supports pasted vertex RGBA (not a separate material). Remove Attachment removes the binding and its animation from all authored states, with Undo. Only enabled open pasted replacement intervals on the same base must be disjoint, including across the periodic seam; closed pasted contours and Debris may overlap. Existing key values are preserved when editing a different key; F6/Key Attachment/Key CV, composed-contour picking, Shift selection and Build/Edit gesture corrections use the existing engine and Timeline. [Workflow, commands and limits](docs/iqch/native-nurbs-attachments.md).

**Shared Corner parameterization (Craft NURBS CN.011):** stable public CV parameter landmarks and periodic seam across Corner changes, using the optional `parameter_map` in the shared native path. This changes the shared library, not AniCraft's key storage. The supplied AniCraft lockfile still resolves the previous Git SHA; update to a validated CN.011-or-later commit and rebuild before claiming the correction in the host. Legacy paths without a map retain their saved evaluation; old readers can discard newly mapped data. The library and host require separate acceptance.

Binding-only shape-preserving refinement adds derived CVs without rewriting authored geometry or treating inserted/pasted/Debris components as independent bone capture points. Direct editing temporarily bypasses expensive layer FX/motion blur preview during drags while retaining the original effect stack and final-output settings. Shared geometry and render parity across Stage, export and FX still require acceptance testing.

**AC-R222 — continuous native appearance:** existing authored frame states now interpolate fill/stroke colors, thickness, opacity, miter limit, compatible gradients, vertex colors and Colored NURBS profiles at fractional frames. Existing explicit property tracks still take precedence. Material-kind and topology changes remain stepped. [Appearance animation and constraints](docs/iqch/native-nurbs-keyframes-and-bones.md#ac-r222-continuous-appearance).

**AC-R223 — gradient preview:** the Properties ramp shows longitudinal color separately from intrinsic alpha and stroke opacity profiles, without changing Stage rendering. [Preview behavior](docs/iqch/native-nurbs-keyframes-and-bones.md#ac-r223-visible-colored-nurbs-gradient-preview).

## 4. Modern LayerRig and character deformation

A dedicated Bones child layer owns a shared named joint/bone hierarchy for its parent artwork. T-pose edits establish rest geometry and binding; animation uses the same Timeline. Alt-drag a rest joint translates its descendant branch, including the entire connected skeleton when grabbing its root (R246); ordinary drag edits only the joint. The automation command `bone.set_joint_rest` accepts `subtree: true`. Authored artwork and stored animation keys remain unchanged. R247 adds exact-key skeletal change indicators and Reset to T-pose for selected bone channels, joint channels and bound effector targets through Properties, the Stage context menu and `bone.reset_pose`. Reset only the current authored key, not the rest bind or other keys; solver constraints and other active controllers still apply. Joints may be free, hard pinned or softly sticky. IK favors continuity; joints have a keyed rotation channel shared by outgoing bones. Bone constraints, named joints and clip-driven position/rotation effectors support complex posing. The generated Locator MovieClip lives on an editor-only Effectors child layer and must not enter rendered pixels, FX, motion blur, sound or scripts.

Geodesic binding uses endpoint capture zones and interior distances; the alternative harmonic implementation uses a bounded 2D grid solve, including ribbon domains for open curves. Normalized weights, derived NURBS refinement, joint-local Pushup and post-skin Delta Mush support smoother deformation. This is not a complete physical rod/volume solver or triangular FEM implementation. Legacy rigs remain a supported, independently selectable authoring workflow; migration between systems is not automatic. A dedicated Motion Editor joint-rotation lane is not claimed.

**New in AC-R220 — selectable bone system.** Preferences → Rigging → Bone system offers Legacy armature and LayerRig (new), with LayerRig as the default. The same Bone and Bind buttons and shortcuts select the appropriate authoring workflow: legacy drag construction and manual point weights, or modern click-built layer skeletons and automatic influence inspection. Selection/posing continues to use the stored rig type; the preference neither converts nor rewrites documents. Legacy and modern rigs can coexist in a scene, but legacy construction must not move artwork from an existing modern host. See [bone system preference](docs/iqch/bone-system-preference.md).

R212–R213 refine the editing overlay: right-click a min/max angle field to capture the current posed angle; set Skeleton opacity and Bone width per Bones layer; pick a spring arc at 25% of the shorter incident bone's length, with interpolated bone colors. The final guide is thinner, not thicker; these display settings do not change export or the spring solver. See [LayerRig](docs/iqch/layer-rig-joint-effectors.md), [R212](docs/progress/2026-12-10-ac-r212-skeleton-overlay-and-spring-arcs.md) and [R213](docs/progress/2026-12-10-ac-r213-thinner-bone-guides.md).

## 5. USD/Hydra and Stage rendering

USD/USDZ assets can be reusable symbol-backed instances with ordinary selection, transforms, ordering and FX behavior. The optional external Hydra helper supplies private RGBA images; routine updates do not create public Library bitmaps. Explicit Break Apart produces an ordinary bitmap-filled shape. Keyed POI, distance, pitch, yaw and USD-frame controls animate the view; deselection does not prevent refresh. Source replacement preserves identity and requests one framing render. R203–R207 add native-resolution source caching and a clean backdrop for moving instances without an old-position ghost.

R214–R215 add a retained delegate combo, latest-attempt `anicraft-hydra-last.log` beside the executable, visible error reporting and desktop clipboard copying. The historical operator report confirmed the RenderMan CPU delegate worked; its XPU GPU loader reported ORT/CUDA dependency failures. This is not certification of XPU, Karma, Arnold or cross-platform helper support. The helper remains an optional external component, with SDK/delegate deployment outside the core drawing engine. See [Hydra contract](docs/usd-hydra-object.md) and [R215](docs/progress/2026-12-10-ac-r215-hydra-clipboard-xpu.md).

Stage work includes immutable native-resolution linked-source images, independent eligible layer/FX surface caches, bounded parallel preparation and ordered final alpha composition. R217 exposes cache budget (128–4096 MiB, default 768 MiB subject to platform caps), dark-green resident-frame markers and conservative full-scene static-hold aliasing. A held layer alone does not imply a frozen full frame. Correct invalidation, memory bounds, output parity and speedups require measurement. See [R217](docs/progress/2026-12-10-ac-r217-stage-cache-tint-point.md).

## 6. Layer effects and the shared compositor

Per-layer motion blur offers shutter, weighted exposure curves, temporal/subpixel sampling, deterministic stochastic sampling, reconstruction filters and preview bypass. Ordered layer/folder FX support WGSL packages and external ComposeCraft graph editing with embedded Craft Compositor execution. The editor is optional; saved graphs execute through the shared Rust runtime. Per-effect typed Context, parameter bindings and AnimCurve values allow effects to follow the host's frame/time and geometry. `frame` is integral and `time` is the fractional frame coordinate, not seconds.

R216 isolates the actual selected layer in an extended/referenced scene, using its resolved Timeline; empty layers can run generator FX. Scene-qualified named geometry selectors avoid accidental matches in unrelated scenes. R217 passes MovieClip Tint as `[x,y,r,g,b,amount]` through `geometry:points` (or legacy `[x,y]` without Tint); the amount is point alpha. A compatible compositor interprets the six-component data as `PointRgba`, including birth color for particles. `geometry:frames` remains unchanged. See [Context](docs/iqch/composecraft-context.md), [R216](docs/progress/2026-12-10-ac-r216-composecraft-layer-geometry.md) and [R217](docs/progress/2026-12-10-ac-r217-stage-cache-tint-point.md).

The companion compositor repositories also contain a newer hybrid deferred-coordinate renderer, Transform/Pan/4Points spatial metadata, Solid/Blur, particle modification with mass, and GUI diagnostics/working range. These are independently reviewable developments, **not prerequisites that upstream must adopt as a whole**. Their latest supplied source snapshots are CORE-R84 and CC-R155; they are not confirmed to be the exact revisions linked into AniCraft. See [companion stack status](docs/iqch/companion-compositor-status.md).

## 7. Pipeline integration and automation

- **VectorCraft exchange:** update/copy/raw transfer of supported vector/raster content, stable symbol refresh, top-level group as one symbol. [Exchange](docs/iqch/vectorcraft-exchange.md).
- **Python:** optional embedded CPython, script startup paths and userSetup, multi-tab dockable editor/output, custom menu registration, PySide6 and asyncio integration, and addressed object API for documents/scenes/references/layers/keyframes/artwork, MB and FX. `anicraft.ui.selection` exposes selected authored artwork as Python objects. Python uses the native Engine validation/history rather than a second document model. [Embedding](docs/iqch/python-embedding.md), [Object API](docs/iqch/python-object-api.md).
- **MCP / agent API:** structured reads and addressed edits, shared validation and revision checks; live GUI and headless document sessions have distinct transport/lifecycle. Direct GUI MCP is the current integration direction, not the historical CLI bridge. [Agent API](docs/iqch/agent-object-api.md), [Control protocol](docs/control-protocol.md).

## 8. Explicitly experimental or design-only

Phase-local Puppet numeric overrides were introduced in R224 and extended in R226 with animation, grouped controls and direct-child selection; recursive exposure of nested artwork, general cross-object property links and optional Python expression evaluation remain design proposals. The Sequence Editor is an early prototype. A cross-platform original SeExpr integration via a possible Rust/C++ adapter has been discussed for the companion stack, but no implementation or dependency adoption is claimed. Full deferred renderer migration, all-platform Hydra, universal GPU FX parity, true Viewer proxy evaluation, and isolated per-job compositor statistics are unfinished.

## 9. Dependencies, compatibility and evidence

[craft-nurbs](https://github.com/iqch/craft-nurbs) and [craft-compositor](https://github.com/iqch/craft-compositor) are shared Rust library repositories; [ComposeCraft](https://github.com/iqch/composecraft) is an independent editor, not a mandatory sibling checkout. The supplied AC-R234–R239 lock resolves craft-nurbs to `9b6a12d1d05183bf3e414a7fd3fa5e785c9e7ca3` and the compositor packages to `6235a72e56ade2120490c8cd871459ba2e77a849`. These are archive SHAs, not verified current HEADs or evidence of a linked CORE-R84 or CN.011. R240 and R241 do not change the lockfile. See [dependency policy](docs/iqch/current-compositor-dependency.md).

Upstream's Rust-only and dependency preferences, optional Python/Qt, license/attribution and SDK distribution constraints are explicit review topics. New serialized references, Extended Scene and native object channels need version/round-trip and downgrade rules. Keep unsupported integrations feature-isolated and preserve ordinary vector editing, native builds without Python and the existing web build where possible.

Historical merged Windows baseline and R74 Python 156/156 in-app checks are recorded in [verification](docs/iqch/verification.md), not repeated here. The latest supplied compositor R83 log passes workspace check, 26 OFX, 52 runtime and 113 core tests and 71/72 engine tests; R84 addresses the remaining Solid format error in source only. No full AC-R219–R275, CC-R155 or CORE-R84 acceptance run is available. A regression test present in source is not evidence it passed. See the [R240 acceptance matrix](docs/iqch/developer-handoff-r240.md).

## 10. Discussion and contribution approach

We would appreciate maintainer guidance on:

1. Which production workflows belong in upstream AniCraft, and which should stay optional or independent?
2. What document-format, reference, scene-inheritance and stable ID contracts should be established first?
3. How should Native NURBS, LayerRig, skinning and editor-only effectors be separated into reviewable contributions?
4. Which rendering/cache interfaces should be shared, and what dependencies, feature isolation and platform support are acceptable?
5. Which native command and extension APIs should Python and MCP share? Would another extension boundary be preferable?
6. What scope, tests, migration evidence and maintenance responsibilities would make an initial PR useful?

A possible first contribution is a small, agreed document/workflow or API change, followed by independent references, geometry/rigging, rendering and optional integration proposals. We will adapt the implementation to maintainer feedback rather than propose an all-or-nothing merge. The goal of this final proposal text is to start that conversation, not to certify a release or announce upstream adoption.


**AC-R224–R226 — Puppet controls:** named-frame authoring, instance-local animated overrides, grouped editors and opt-in direct child manipulation. See [Puppet controls](docs/iqch/puppet-controls.md) for readiness, supported properties and current limitations. Source candidate; build and UI acceptance pending.

**AC-R227 — authored descriptions:** multiline text or JSON on scenes, symbols and individual keyframes (including named Puppet phases), editable through Properties and the description commands. The Puppet inspection API exposes raw symbol/phase descriptions; R228 adds declarative Puppet layouts using the existing external controls. [Contract and limitations](docs/iqch/frame-and-symbol-descriptions.md).

**AC-R228 — JSON Puppet layout:** phase-specific tabs, named RGB/RGBA/float/vec2 widgets, numeric ranges, existing exposed-channel validation and Description clipboard handling. [Protocol and acceptance](docs/iqch/puppet-json-layout.md). No new native document format.

AC-R228 Puppet layout uses the existing animated parameter store. Matching-phase Classic Tween resolves missing endpoint overrides from the source definition; F6 also captures exposed Puppet controls in Motion Tween. These are source candidates requiring normal GUI/Cargo acceptance.

**AC-R229 — contextual Puppet Controls:** a separate tab next to Properties, shown only when a single placed MovieClip in Puppet mode is selected. JSON layouts and child-filtered controls live inside it. Leaving Puppet or clearing the selection returns to normal Properties. No document format or animation changes. [Usage and acceptance](docs/iqch/puppet-controls.md).

**AC-R230 — Puppet layout extensions:** Phase selection moves into Puppet Controls. Authored JSON supports inline rows (`no wrap`), `pre-space` / `post-space`, `hidden`, rich text labels, local PNG/outline-SVG icons and explicit Python action buttons. First execution of each exact Python source requires session approval; no code runs on loading or changing phases. [Protocol and acceptance](docs/iqch/puppet-json-layout.md#r230--layout-and-actions). No document format or animation changes.

**AC-R231 — frame Python modules and Puppet calls:** `python:run` executes inline code; `python:call` resolves a named callable in Python builtins or the current named frame module and passes the live Puppet instance. Frame Properties provides a separate Python editor; modules are loaded lazily after explicit approval, exposed as `puppet.module`, and cached per instance and phase. Nonempty source uses native format v14. [Protocol and acceptance](docs/iqch/puppet-json-layout.md#r231--python-modules-and-calls).

**AC-R232 — shared Puppet icon lookup:** Puppet `icon` entries and button icons reuse the named asset resolver shared with Python menus. Extensionless Puppet names mean PNG; explicit SVG remains supported. [Protocol and acceptance](docs/iqch/puppet-json-layout.md#r232--shared-icon-resources). No document or animation changes.

**AC-R233 — interactive Puppet validation:** `python:onChange` calls a named builtin/frame-module function with `(puppet, parameter, [old, new])` before committing a user edit. `False` vetoes, `True` or `None` accepts; scripts and animation bypass it. Exact-source session approval is required. No document format changes. [Protocol and acceptance](docs/iqch/puppet-json-layout.md#r233--interactive-python-validation).

**AC-R234 — Native NURBS Regions:** two closed editable contours, independent color/gradient/bitmap fill, animated blend spline and compatible geometry, scale-aware native rasterization, and current-key Break Apart into bitmap plus both source curves. [Implementation and acceptance](docs/iqch/native-nurbs-regions.md). Rust/Windows acceptance pending.

**AC-R240 — documentation synchronization:** consolidates R235–R239 without changing the runtime or dependencies. Shared-library Corner correction is a separate candidate and requires a verified host pin.

**AC-R241 — Native NURBS editor polish:** live draft appearance and opacity, committed-curve appearance after completion without leaving Build, main-contour selection frames, and compact scrollable Properties rows. [Workflow](docs/iqch/native-nurbs-attachments.md#r241-appearance-and-compact-properties). No new dependency or portable document format. Tests added in source; Windows/GUI acceptance pending.


**AC-R248 — Rigged scene copies, F8 and layer transfer.** Copy authored scene content independently, remap the skeleton and controller/Native IDs as a consistent graph, and create Native objects on a real timeline layer when editing symbols. Selectable service controllers are editor-rendered with their instance appearance and actual phase placement. F8 includes Native selection; the layer transfer command preserves stable object identity and authored animation, refusing overlaps or nonlinear splits that cannot be represented losslessly in the current shared-span tween model. Format v16 records editor-only status when a service controller is relocated. Static/source verification only; Windows build and GUI acceptance pending.


## R270 — Named addresses

Readable addresses prefer authored element and curve names, with #ID for unnamed objects. Dots, percent signs and hash signs in names are percent-escaped. Duplicate addresses are ambiguous; use the stable ID or legacy numeric address. LayerRig bone and joint channels are supported from R271; see the following section.


### AC-R271: LayerRig Puppet channels

In Puppet authoring mode, select a bone or joint outside T-pose and use its Properties Puppet P menu. Bone Angle and joint X, Y, Rotation, Pushup along, Pushup normal and Pushup scale are exposed through the existing channel API and JSON address resolver. Positions are in rig-local pixels, angles in degrees, scale is a multiplier. Joint positions use IK and obey pins and constraints; clip effectors run afterwards. Named addresses use the authored rig layer and bone/joint name, with numeric fallback and stable serialized IDs. Rest Pushup radius/falloff and legacy armatures are not exposed by this revision.

## Current workflow additions (AC-R251–R275)

- **Editing and animation:** Move to Layer also works in symbol editing; stage clipboard operations preserve authored artwork. Pinned clip rotation is additive to the pin frame. Rotation tracks retain authored turns rather than shortest-arc matrix interpolation; old matrix-only keys cannot recover lost turns. Native document v18 records the newer angle representation.
- **Native NURBS:** Debris Cutout removes overlap from both closed fills; open base curves retain their previous behavior. Published attachment channels include domain, position, scale, Debris phase/normal offset, CV offsets/weights and supported color components. Single attachment rename remaps authored references; externally stored pasted IDs may need refreshing. Ctrl-check selects exclusively across both lists; attachment actions share one row.
- **LayerRig:** batch CV position updates through Craft NURBS CN.016 API (publish CN.017 or later), cached rest geometry and Delta Mush, reusable smoothing buffers, inactive Pushup filtering, corner preservation and adaptive boundary sampling. No measured speedup is claimed.
- **Puppet:** stable IDs and readable named addresses are accepted in Python and JSON; numeric aliases remain valid. Bone angle, joint X/Y/rotation, animated Pushup along/normal/scale, joint RGBA, constraint, effector and strength are publishable. Instance-local pose overrides precede clip effectors and skinning. Named host MovieClips can replace internal effectors; None disables, Revert restores. Default groups follow layer order, collapse by default and omit numeric suffixes for named clips; shape/curve headings retain layer context. Custom layouts keep their authored order.
- **Python and UI authoring:** selection handles, live Puppet channels, clipboard shortcuts and context menus, line comments, line numbers, indentation-based folding and Ctrl+wheel console font sizing. Description fields share clipboard handling. Edit UI beside Phase edits only the controls array in a non-modal window with channel insertion, tag reference, validation and dirty-target prompts.

See the [current engineering handoff](docs/iqch/developer-handoff-r276.md) for API examples, restrictions and verification boundaries. AC-R279 adds shared numeric drag fields: Ctrl ×4, Alt ×0.25, and safe viewport cursor wrapping for a primary monitor at desktop origin. AC-R279 also adds clickable Puppet UI tags and direct channel insertion. No new build or runtime acceptance is asserted.

AC-R280 corrects the Puppet UI editor cursor index conversion for egui 0.37. No runtime acceptance run.

AC-R281: T-pose is an authoring state of the directly edited timeline. Placed symbols and nested instances evaluate keyed poses, springs, effectors and skinning independently of the stored source T-pose. Movie evaluation ignores the authoring state.

AC-R282: Bone and Joint Puppet publication menus are available in both T-pose and animation editing modes. Published defaults use the posed instance, not rest editing state.

AC-R283: Windows numeric drags restore the cursor to the original press position on primary-button release, even after edge wrapping. Focus loss cancels restoration.

AC-R284: Numeric drag uses continuous logical pointer coordinates and matching relative motion; monitor-edge teleport is excluded from both. Cursor restoration and modifiers remain unchanged. Runtime verification pending.

### AC-R285 — Puppet clip selector and attachment addresses

Named Pasted/Debris addresses use the attachment name; previous readable addresses and serialized IDs remain accepted. JSON `type: "clip"` selects a named host MovieClip for an exposed Effector channel. `opt` accepts a string or array; `effector` takes precedence over `local` (default) and includes None/Revert where applicable. Local displays layer.clip paths.

### AC-R288 — Custom Puppet groups

Custom JSON controls support `{"type":"group","name":"Head","controls":[...]}`. Groups are collapsed by default, preserve authored order and can contain nested groups (maximum 16 levels). Tabs remain top-level only. Groups do not change channel addresses or permissions. Hidden groups hide their descendants; property validators remain registered independently of visibility. Python buttons retain existing approval rules. Group boundaries break no-wrap rows. The UI editor offers `group` and `controls` (default `[]`) and validates nested entries.

### AC-R287 — Puppet attachment groups

All controls groups published attachment channels by Pasted / Debris and then by attachment name (ID fallback), with both levels collapsed by default. Component controls and CV labels remain intact; custom JSON layouts and channel addresses are unchanged.

### AC-R286 — Puppet attachment paths and unknown widgets

Attachment channel addresses use `layer.curve.debris.name.property` or `layer.curve.pasted.name.property`, with numeric fallback for unnamed attachments and `.CV N.` for control points. Earlier scalar JSON addresses remain accepted. Unknown or missing widget types display the literal `#` body as red italic text instead of rejecting the layout. Known widget types retain validation.


Puppet UI Editor is a dockable workspace panel (Window > Puppet UI Editor), opened by Edit UI beside Phase. It can be tabbed beside Timeline/Python Console, floated or hidden; hiding retains the draft for the current session. Switching authored phases retains the Save/Discard/Cancel prompt.

### Python host idle scheduling (AC-R290)

The host stops periodic repaint requests when no Python tasks, callbacks or Qt application remain. Asyncio uses ready work and timer deadlines with a 50 ms pending-task I/O fallback; Qt retains 33 ms visible / 100 ms hidden servicing. New host work requests a repaint. No performance measurements yet.

### AC-R291 — Attachments on rigged layers

Pasted and Debris creation (including new Debris phases) accepts rigged artwork layers and bone-bound native curves. Attachments are authored in sampled pre-skinning coordinates and follow the base deformation; the base retains its anchors. Independent source anchors are not transferred. Other conversion operations retain their rig restrictions. Locked/hidden layers, routing and instance override guards remain.

### AC-R292 — Native NURBS layer transfer

Native NURBS Move to Layer accepts artwork hosts with a child LayerRig on either side. The object retains its ID, authored animation and attachments; modern skinning follows the destination host, not the source skeleton. Legacy rig-parent compatibility and other transfer guards remain.


AC-R293: a sole first-frame native CV key no longer blocks topology edits. Static CV channels of the edited contour are folded into authored geometry before insertion, append or removal; multi-frame CV tracks and instance overrides retain their topology guard.

## AC-R294 — Puppet child clips and script controls

`puppet.clips["eye"].frame = 2` selects zero-based child frame; `.phase = "Closed"` selects a named phase. Direct child instance names must be unique. Frame overrides are instance-local and stepped. Addressless `float`, `vec2`, `rgb`, `rgba` controls require `default` and `python:onChange`; their widget values are session-local, not document channels. Callback side effects can author ordinary instance keys.

### AC-R295 — declared Puppet channels (partial implementation)

Phase Description accepts `channels`, with `type` (`float`, `int`, `color`), `name`, `lim`, `default`, and `label`. Declared scalar channels use `#name`; RGBA components use `#name.R` through `#name.A`, and a color widget can bind `#name`. Existing Puppet override and motion track storage is reused. Integer interpolation is stepped. Limits are checked on writes. Invalid declarations are skipped. The Python collection exposes scalar channels and an RGBA lookup by `#name`. Automatic evaluation-time Python callbacks (`auto`) are NOT implemented in this revision; interactive callbacks retain their existing behavior. No build or tests were run.

AC-R296: evaluation-local Puppet Python callbacks are opt-in, independent of panel visibility, with transient overrides in the shared evaluator. Remaining compatibility work: change-only dispatch, full live/evaluation API parity, compound/legacy address resolution parity, trust lifecycle and build/runtime verification.


AC-R318 — Preserve text selection before secondary pointer input, restore it for context-menu clipboard commands, and explicitly retain text-editor keyboard focus for Puppet UI and shared metadata editors.

AC-R317 — Automatic Puppet callbacks honor the same local trust blobs as interactive callbacks. Process-wide trust remains supported.


AC-R319 — PuppetClip.frame accepts in-range float samples and truncates them to an integer frame in both automatic and interactive Python contexts. Boolean, nonfinite and out-of-range values remain invalid. This addresses direct assignment of interpolated float channels to child frames; the reported callback has not been supplied or verified.

AC-R320 — Frame Python module editor uses shared clipboard and selection-preserving context menu, fills available dialog space and remains open after Save. Explicit int conversion in the reported eyeOpen callback rules out direct float assignment as the reported auto issue.

AC-R321 — Player traversal, controller overlays and child picking apply transient Puppet auto output after host tween sampling, including child clip frames. Empty phase controls fall back to the symbol layout.

AC-R322 — An automatic callback that raises or returns False loses its own writes only. Invalid output values are skipped individually. The former Auto · last evaluation panel was removed in R381; automatic evaluation remains.

## AC-R361–R371 — unified animation editing, IK and render diagnostics

- **Motion Editor:** ordinary clip properties and published Puppet channels of the active phase share one list, graph, key selection and Edit Ease workflow. Puppet rows carry `P ·`. The Channels menu provides checkboxes, search, All, None and Keyed; hidden channels are excluded from the All key lane without deleting animation. Continuous tracks use curves and Bézier handles; discrete tracks hold values. Scrubbing is read-only: R371 prevents numeric range clamping from authoring keys merely by displaying an evaluated value.
- **LayerRig IK:** positional effector targets are processed from joints nearest the root toward descendants. Previously solved chains constrain subsequent IK without introducing rest-pose pins; driven angles and free spring-linked branches participate in the evaluated pose. Hard pins and root-slide restrictions remain; exact convergence is not guaranteed for incompatible targets.
- **Render Diagnostics:** the former ComposeCraft FX Diagnostics window now covers Stage rendering as well as FX. Copy all, Copy renderer status and Ctrl+C support system clipboard output; the first RefCell panic per process logs its location and backtrace. Cache misses release mutable thread-local borrows before nested computations.
- **Properties:** shared collapsible section headings use a larger heading font, bold when available, and a neutral `#999999` border, accent strip and focus outline.

See [Motion Editor](docs/iqch/motion-editor.md), [LayerRig effectors](docs/iqch/layer-rig-joint-effectors.md) and [GUI workflow](docs/iqch/gui-and-workflow.md). These describe the R371 source state; R372 is documentation-only. No new build, test or runtime acceptance is claimed.

### Upstream review topics for the R371 source state

Review the shared property/Puppet curve abstraction and undoable retiming as a single editor integration, rather than a second Puppet-specific editor. Keep evaluation separate from authoring, especially when a Bézier sample overshoots a channel range. Review root-to-leaf effector ordering, temporary chain locks versus authored pins, and the interaction with angular springs and Sticky. Renderer cache re-entry and clipboard handling are independent review areas. The reported improvement in IK is user observation, not a quantified solver acceptance result.
