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
<p align="center">
  <img src="assets/app-icon/hicolor/256x256/apps/ai.storyteller.anicraft.png" width="128" height="128" alt="AniCraft icon: an engraved rabbit on a yellow tile">
</p>

<h1 align="center">AniCraft</h1>

<p align="center">
  <b>2D vector animation studio; an open-source, clean-room reimplementation of Adobe Animate, rebuilt in pure Rust.</b>
</p>

<p align="center">
  A native 2D vector animation editor with timeline, layers, keyframes, classic and shape tweens,
  onion skinning, and an egui stage. It runs natively on macOS, Windows, Linux and FreeBSD,
  and in the browser via WebAssembly. Built by the ArtCraft team.
</p>

<p align="center">
  <img alt="Status: early alpha" src="https://img.shields.io/badge/status-early%20alpha-dac604?style=flat-square">
  <img alt="Written in pure Rust" src="https://img.shields.io/badge/pure-Rust-b7410e?style=flat-square&logo=rust&logoColor=white">
  <img alt="Runs on macOS, Windows, Linux, FreeBSD and the web" src="https://img.shields.io/badge/runs%20on-macOS%20%C2%B7%20Windows%20%C2%B7%20Linux%20%C2%B7%20FreeBSD%20%C2%B7%20Web-555555?style=flat-square">
  <img alt="MCP server for agents" src="https://img.shields.io/badge/agents-MCP%20server-555555?style=flat-square">
  <img alt="License: MIT OR Apache-2.0" src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-555555?style=flat-square">
  <br>
  <a href="https://sonarcloud.io/project/overview?id=storytold_anicraft"><img alt="Scanned by SonarCloud" src="https://img.shields.io/badge/Scanned_by-SonarCloud-4b9fd5?style=flat-square&logo=sonarqubecloud&logoColor=white"></a>
  <a href="https://coderabbit.ai"><img alt="Reviewed by CodeRabbit" src="https://img.shields.io/coderabbit/prs/github/storytold/anicraft?style=flat-square&label=Reviewed%20by%20CodeRabbit&logo=coderabbit"></a>
</p>

<p align="center">
  <a href="https://discord.gg/artcraft"><img alt="Join the ArtCraft community on Discord" src="https://img.shields.io/badge/Join%20us%20on%20Discord-5865F2?style=for-the-badge&logo=discord&logoColor=white" height="40"></a>
</p>

<p align="center">
  <a href="https://getartcraft.com/apps/anicraft"><b>AniCraft on getartcraft.com</b></a> ·
  <a href="https://getartcraft.com/">ArtCraft</a> ·
  <a href="https://getartcraft.com/apps">All Crafting Apps</a>
</p>

**Fork review: AC-R279 (documentation synchronized with AC-R275 runtime source).** The [final upstream proposal](UPSTREAM_PROPOSAL.md), [GitHub issue draft](docs/iqch/upstream-issue.md) and [R240 acceptance matrix](docs/iqch/developer-handoff-r240.md) describe the source candidates and remaining verification. AC-R235–R239 extend Native NURBS attachment authoring and animation; AC-R220 restores selectable Legacy and LayerRig authoring workflows.

**R217 Stage cache + Tint points:** Timeline dark-green markers show resident full Stage images; View → Stage Rendering controls the memory limit. `geometry:points` carries a MovieClip Tint as PointRgba (alpha = Tint amount) with CORE-R73. [Details](docs/progress/2026-12-10-ac-r217-stage-cache-tint-point.md).

**R182 geometry Context:** per-FX lists of named MovieClip origins (`geometry:points`), MovieClip matrices (`geometry:frames`) and typed NURBS bundles (`geometry:curves`), with scoped names and stable missing-object defaults. [Contract](docs/iqch/composecraft-context.md#r182-named-geometry-selectors-source-candidate).

**Fork extensions and upstream collaboration:** [What this fork adds](#extensions-in-the-iqch-fork) | [Proposal for AniCraft maintainers](UPSTREAM_PROPOSAL.md) | [Engineering documentation](docs/iqch/README.md).

<br>

<p align="center">
  <img src="docs/images/shot-1-stage.png" alt="AniCraft with the sample animation open: the stage shows a ball, a star and a sun over hills at dusk; the timeline below has five layers with violet classic-tween spans, and the Properties panel shows the selected tween's easing curve" width="100%">
  <br><sub><b>The sample animation</b>: stage, tools, timeline with classic tweens, and Properties with the easing curve · <code>cargo run</code></sub>
</p>

> [!NOTE]
> **ArtCraft is a community of artists from all walks of life.** Painters, animators, filmmakers,
> illustrators, game makers &mdash; if you make things, you're one of us. **[Come say hi on Discord](https://discord.gg/artcraft).**

<p align="center">
  <a href="#a-look-around">A look around</a> ·
  <a href="#made-in-anicraft">Made in AniCraft</a> ·
  <a href="#why-anicraft">Why AniCraft</a> ·
  <a href="#features">Features</a> ·
  <a href="#extensions-in-the-iqch-fork">Fork extensions</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#status">Status</a> ·
  <a href="#downloads">Downloads</a> ·
  <a href="#the-crafting-apps">The Crafting Apps</a> ·
  <a href="#license-and-credits">License</a>
</p>

## A look around

<table>
<tr>
<td width="50%" valign="top">
  <img src="docs/images/shot-2-subselection.png" alt="The Subselection tool showing anchor points and Bézier handles on a blue shape, next to a wavy line drawn with the Pencil; the Properties panel shows the shape's position, scale, fill and stroke" width="100%">
  <p align="center"><sub><b>Subselection, Pen and Pencil</b>: real Bézier anchors and handles, curve-fitted freehand lines</sub></p>
</td>
<td width="50%" valign="top">
  <img src="docs/images/shot-3-frames.png" alt="A block of frames selected across three layers in the timeline, with the ball squashed mid-tween on the stage" width="100%">
  <p align="center"><sub><b>Timeline</b>: frame ranges across layers, keyframes you drag, classic and shape tweens</sub></p>
</td>
</tr>
<tr>
<td width="50%" valign="top">
  <img src="docs/images/shot-4-transform.png" alt="Free Transform on the ball with corner and edge handles; the Properties panel shows the symbol instance's position, scale, rotation, alpha and looping" width="100%">
  <p align="center"><sub><b>Free Transform and symbols</b>: scale, rotate and move instances with nested timelines</sub></p>
</td>
<td width="50%" valign="top">
  <img src="docs/images/shot-5-palette.png" alt="The command palette open over the stage, searching for key and listing the keyframe commands with their shortcuts" width="100%">
  <p align="center"><sub><b>Command palette</b>: every engine command, one search away (<code>Ctrl+K</code>)</sub></p>
</td>
</tr>
<tr>
<td width="50%" valign="top">
  <img src="docs/images/shot-6-shortcuts.png" alt="The Keyboard Shortcuts editor listing essentials and tools with their keys, a filter box and reset buttons" width="100%">
  <p align="center"><sub><b>Shortcut editor</b>: rebind, add or clear the key for any command or tool (<code>F1</code>)</sub></p>
</td>
<td width="50%" valign="top">
  <img src="docs/images/shot-7-preferences.png" alt="The Preferences window with interface and data fonts, interface scale, stage rendering mode, timeline, file dialog and safety settings" width="100%">
  <p align="center"><sub><b>Preferences</b>: fonts, interface scale, stage rendering and confirmations</sub></p>
</td>
</tr>
</table>

## Made in AniCraft

The sample animation, exported as an animated GIF by AniCraft's own renderer from the command line
(`anicraft-cli gif --sample --out sample.gif --scale 0.5`).

<p align="center">
  <img src="docs/images/sample-animation.gif" alt="The sample animation: a ball bounces and squashes across hills at dusk while a star spins and the sun pulses" width="640">
  <br><sub><b>Sample animation</b>: classic tweens with easing, symbols with their own timelines, 48 frames at 24 fps</sub>
</p>

## Why AniCraft

- **Familiar.** Stage, tools, timeline, layers, keyframes, Properties and Library are where your hands
  expect them. If you know Adobe Animate or Flash, you already know AniCraft.
- **Fast.** A pure Rust engine with a deterministic, analytic anti-aliasing CPU renderer, band-parallel
  rendering, a tiled stage and a background render worker. No Electron, no webview, no waiting.
- **Robust.** No `unsafe` code (`unsafe_code = "forbid"`), no panics on input, every command fuzzed, and
  undo with structural sharing (`Arc`), so history stays instant and memory-proportional.
- **Time is a function.** The document is plain data, and the picture at a frame is a pure function,
  `evaluate(doc, frame)`. Classic tweens with easing presets and shape tweens with contour morphing.
- **Open.** A documented native format (`.anicraft`, JSON). Opens Adobe Animate documents (`.fla`,
  `.xfl`, XFL folders), imports SVG to the stage, and exports PNG frames and sequences, animated GIF,
  SVG frames, sprite sheets, Lottie, and WebM/MP4 through your own ffmpeg.
- **Agent-native.** Every action is an engine command. Drive the same engine from the UI, the CLI, a
  JSON-lines channel or the **MCP server**, so Claude and other agents can draw, animate and export.

## Features

### Stage and drawing tools
* **Selection & Subselection**: select, move, nudge with arrow keys, anchor and Bézier handle editing on paths (`Subselection (A)`), add and delete points.
* **Vector drawing**: Pen (`P`) with smooth handles and corner conversion, Pencil (`Shift+Y`) with Schneider curve fitting and smoothing, Rectangle (with corner radii), Oval, PolyStar, Line and Text (`T`).
* **Merge drawing**: shapes on a layer cut and join each other as in Animate (fills replace or join, lines split where they cross), with click-a-segment selection, double-click for connected parts, and Object Drawing (`J`) to keep shapes separate.
* **Free Transform (`Q`)**: interactive scaling, corner/edge handles with proportional Shift and centre Alt modifiers, and rotation with 15° snapping.
* **Fills and strokes**: Paint Bucket (`K`) with gap closing, Ink Bottle (`S`), solid colours, linear/radial gradients, bitmap fills and stroke styling.
* **Arrangement & alignment**: align left/center/right/top/middle/bottom (with stage alignment), distribute, rotate 90° CW/CCW, and horizontal/vertical flipping.

### Timeline and animation
* **Layers & organization**: normal, guide, motion-guide and mask layers, and nestable layer folders.
* **Frame management**: keyframes (`F6`), blank keyframes (`F7`), frame insertion (`F5`), span dragging, multi-frame selection across layers, and cut/copy/paste frames.
* **Classic & shape tweens**: classic tweens with 8 easing presets and custom ease curves; shape tweens morphing between arbitrary vector contours.
* **Onion skinning**: a visual range before and after the playhead for in-betweening.
* **Symbols & instances**: graphic symbols with nested timelines and loop modes (Loop, Play Once, Single Frame), movie clips, filters and blend modes, and scenes.

### Workflow and customization
* **Shortcut editor (`F1`)**: interactive keymap editor to customize, rebind or clear any tool or command shortcut.
* **Command palette (`Ctrl+K`)**: quick fuzzy search and execution of all engine commands.
* **Safety & recovery**: tiered confirmation for destructive actions, unsaved-changes guards, crash-recovery autosave, and non-overwriting untitled imports.

## Extensions in the iqch fork

This fork builds on the [upstream AniCraft project](https://github.com/storytold/anicraft)
with extensions for connected animation and digital production workflows. The Features
section above describes the upstream foundation; the following highlights the areas
added or extended in this fork, rather than claiming every underlying capability as new.

**Current review scope: AC-R391 runtime source, AC-R392 documentation.** This section is a map of fork capabilities, **not a claim of current Windows release acceptance**. The [final upstream proposal](UPSTREAM_PROPOSAL.md) and [developer handoff](docs/iqch/developer-handoff-r240.md) distinguish verified historical runs from later source candidates. AC-R222 adds continuous appearance interpolation for existing Native NURBS frame states.

### Current additions (R373–R391)

- **Asset Warp (R383–R389):** Classic/ARAP deformation, Grid/Alpha topology, bone-driven pins and optional contour constraints, weight overlays and Ctrl-drag pin relocation. [Workflow and limits](docs/iqch/asset-warp.md).
- **LayerRig (R379–R391):** spring-aware opposing IK candidates, root-to-leaf effectors, Split/Mirror, interactive rest-subtree rotation, and T-pose switching independently of layer locks. [Rig workflow](docs/iqch/layer-rig-joint-effectors.md).
- **Stage and Timeline (R377–R380):** relocated navigation, U/Ctrl+U, shared rig preparation, bounded NURBS cache, ordered parallel rasterization, interactive cancellation and cumulative diagnostics. [GUI and rendering](docs/iqch/gui-and-workflow.md).
- **Puppet and NURBS (R373–R382):** native Debris Cutout, expanded appearance channels, non-modal Python editor and resizable per-instance onscreen controls. [Puppet](docs/iqch/puppet-controls.md) · [Attachments](docs/iqch/native-nurbs-attachments.md).

### Animation and production workflow

* **External references**: link symbol libraries and scenes from other `.anicraft` files. The **Reference Editor** presents a selectable source list, per-reference unload/reload/remove, and **File → Create Reference…**; choosing a file creates and selects the link immediately, with scene import enabled by default. Imported scenes are inspected without editing the source. [Workflow](docs/iqch/references-editor.md) · [Architecture](docs/iqch/external-references.md).
* **Extended scenes (AC-R186+, source candidate)**: create a new local scene inheriting the individual layers and layer FX of an existing local or externally linked scene. Insert editable local layers between source layers and override inherited layer visibility, motion blur or individual FX without modifying the base. Scene MovieClip references also retain native NURBS and nested source FX. [Details](docs/iqch/scene-extension.md).
* **Copy Scene to MovieClip (R244):** Modify > Scene > Copy Scene to MovieClip creates an editable local Library symbol from the scene timeline, leaving the original untouched. Native NURBS and authored keys are copied; internal FX routing, bone anchors, effectors and data bindings are remapped. Nested Library assets and external inputs remain shared. Ordinary scenes without a camera are supported. Command: `scene.copy_to_movieclip` (`scene?`, `name?`).
* **Puppet service-layer controllers (R245):** direct MovieClips on visible editor-only and Guide layers can expose numeric controls and opt in to per-phase selection. Selected Puppet instances show editor-only locators; exposed transforms drive layer parenting and clip-effector IK for ordinary artwork and Native NURBS. Locators remain outside the movie display list. [Workflow and limits](docs/iqch/puppet-controls.md#r245--service-layer-controllers).
* **Linked Scene MovieClips**: place a local or referenced scene as a host-owned clip with full source-Stage transform bounds and independent In Time, Out Time and Playing Speed (R218). Source artwork remains read-only. [Details](docs/progress/2026-12-10-ac-r218-movieclip-playing-speed.md).
* **Phase-local Puppet MovieClips (R224–R226)**: author a dedicated layer with one unique frame label per phase, expose supported numeric object properties with P in Properties, then select a named phase and edit per-instance values on Stage without changing the Library definition. R226 adds animation on the host timeline, grouped color/vector controls and phase-local selection of opted-in direct MovieClip children. Recursive exposure and full property coverage remain unfinished. [Workflow and limitations](docs/iqch/puppet-controls.md).
* **Sequence Editor (early prototype)**: non-linear assembly of local and referenced scenes on multiple tracks, with overlapping clips, trimming, signed playback speed, retiming and opacity. [Details](docs/iqch/sequence-editor.md).
* **Layer timing and scene duration**: independent scene length and Off / Hold / Continue modes before and after each layer's authored frame range. [Details](docs/iqch/layer-boundaries-and-scene-duration.md).
* **Motion blur**: configurable shutter, exposure curve, temporal and subpixel sampling, stochastic sampling and reconstruction filters, with layer/folder settings and preview bypass. [Details](docs/iqch/layer-motion-blur-and-gpu-effects.md).
* **Layer and folder effects**: ordered, reorderable and individually bypassable FX, with parameterized WGSL effect packages and embedded ComposeCraft graph execution, including OpenFX hosting. ComposeCraft serves as the external graph editor; AniCraft renders the saved graph locally. Typed per-instance Context, parameter bindings and AnimCurve splines support procedural animation driven by fractional frame time. [Details](docs/iqch/composecraft-context.md).

### Native NURBS and in-layer composition

* **Editable Native NURBS**: Craft NURBS `CurveFile` geometry is stored as native artwork, with rational control vertices, weights, closed/open topology, per-vertex color/opacity, pasted components and Debris. The dedicated Draw NURBS and Edit NURBS tools support direct authoring and control-point editing without converting the source to a regular Shape.
* **AC-R235–R239 — animated NURBS attachments and editing workflow:** create Pasted curves and live Debris from two selected native objects; open pasted contours replace a base interval, closed pasted contours attach without replacing it. Edit the shared domain, Position, signed Scale, and individual CV offsets in the base's parameter/tangent/normal frame; weight is continuous, Corner is stepped. Debris supports Phase, Normal offset, instance RGBA, explicit new phase coordinates and extraction as independent current-frame NURBS. Colored NURBS additionally supports pasted vertex RGBA (not a separate material). Remove Attachment removes the binding and its animation from all authored states, with Undo. Only enabled open pasted replacement intervals on the same base must be disjoint, including across the periodic seam; closed pasted contours and Debris may overlap. Existing key values are preserved when editing a different key; F6/Key Attachment/Key CV, composed-contour picking, Shift selection and Build/Edit gesture corrections use the existing engine and Timeline. [Workflow, commands and limits](docs/iqch/native-nurbs-attachments.md).
* **Shared Corner parameterization (Craft NURBS CN.011):** stable public CV parameter landmarks and periodic seam across Corner changes, using the optional `parameter_map` in the shared native path. This changes the shared library, not AniCraft's key storage. The supplied AniCraft lockfile still resolves the previous Git SHA; update to a validated CN.011-or-later commit and rebuild before claiming the correction in the host. Legacy paths without a map retain their saved evaluation; old readers can discard newly mapped data. The library and host require separate acceptance.
* **Animated NURBS appearance (R222)**: existing frame-scoped styles interpolate fill and stroke colors, width, opacity, miter limit, compatible gradient values and Colored NURBS profiles. Discrete material/topology choices remain stepped. [Appearance animation](docs/iqch/native-nurbs-keyframes-and-bones.md#ac-r222-continuous-appearance).
* **Colored NURBS gradient preview (R223)**: color remains visible independently of stroke opacity profiles, with intrinsic alpha shown separately. [Preview behavior](docs/iqch/native-nurbs-keyframes-and-bones.md#ac-r223-visible-colored-nurbs-gradient-preview).
* **Timeline and derived bind geometry**: Native geometry and properties participate in the existing keyframe workflow. A shape-preserving, arc-length-distributed knot-refinement pass can create extra binding control points without overwriting authored CVs or including Debris/pasted components in bone capture.
* **Ordering and selection**: Normal Shapes retain the lower portion of a layer's display order; Native NURBS, ordinary symbol instances and Hydra-backed instances share the non-Shape order. Native objects expose a stack slot through Properties/Arrange. Objects on hidden layers or below hidden folders cannot be selected; equal-slot and nested-symbol ordering still have limitations.
* **FX integration**: Evaluated Native NURBS curves can be routed as frame-scoped geometry to the shared composition runtime without making an external graph editor a requirement for drawing or skinning. R206 adds candidate native-resolution linked-scene and independent layer/FX surface caches, with parallel preparation and ordered compositing. [Technical review](docs/iqch/developer-handoff-r211.md#linked-scene-and-stage-rendering).

### Rigging: Legacy armature and LayerRig

* **Selectable bone system (R220)**: Preferences → Rigging → Bone system switches the same Bone/Bind buttons and shortcuts between Legacy armature (drag construction and manual weights) and LayerRig (new, default; joint-chain construction and automatic influence inspection). Existing rigs are not converted; selection and posing follow the stored rig type. [Preference contract](docs/iqch/bone-system-preference.md).

* **Bones child layer**: A connected, branching joint hierarchy belongs to a dedicated child of the artwork layer. T-pose editing defines rest geometry; posing uses the existing Stage and Timeline. Source Shapes and Native NURBS stay on their artwork layer, while symbol instances can follow the rig.
* **NURBS multi-edit and MovieClip Pin (R250)**. [Selection, Transient, transforms and pinning](#ac-r250--nurbs-multi-edit-and-movieclip-pins).
* **LayerRig evaluation (R249)**: the current timeline host layer defines all modern rig membership, not individual Native anchors or outer MovieClip IDs. Shape/rigid artwork and Native curves consume one evaluated pose per host; Native evaluation uses the sampled local transform. Legacy anchor deformation is separate. The source regression compares actual Native artwork in direct symbol evaluation, Stage editing and a placed clip; runtime verification remains pending.
* **Rigged scene copy, effector placement and object transfer (R248)**: Copy Scene to MovieClip leaves the source intact and remaps the copy's rig, Native owners, pose/effector links and IDs. Inside a symbol new Native curves belong to the active timeline layer. Selectable Puppet effectors use their real tinted MovieClip artwork and the same local phase/transform for display and interaction, without leaking into output. F8 accepts Native selections and ordinary objects (static unbound NURBS; reject unsafe animation flattening). Right-click a selected object → Move to Layer transfers its authored exposures, property keys and Puppet addresses, creates destination keys, and collapses identical unanimated source holds. The current one-tween-per-span model refuses destructive merges of independent overlapping tweens or incompatible eased/classic splits. Relocated service effectors use file envelope v16. [Details](docs/iqch/layer-rig-joint-effectors.md).
* **Keyed skeletal changes / Reset to T-pose (R247)**: At an exact keyframe, thicker bone outlines and extra joint rings distinguish authored channels that differ from the preceding key (neutral rest for the first pose key); held/in-between frames do not light up merely because a parent, spring or IK solver moved them. A changed bound controller key also marks its driven joint. Select bones, a joint or a bound effector and choose Reset to T-pose in Properties or the Stage context menu. Only the selected channels at that layer's current exact key are reset; rest geometry, constraints and other keys remain intact. Joint reset does not clear upstream IK bends or disable its effector; reset the bound clip separately to put its target at the authored rest joint with calibrated neutral rotation. Clip scale/skew and other instance properties stay unchanged in rig space. `bone.reset_pose` accepts `layer` and one of `bones`, `joint`, `clip`.
* **T-pose branch translation (R246)**: Drag a joint to edit only its rest position. Alt-drag a joint with Selection or Bone to translate its whole descendant branch, or its root to translate the connected skeleton. Other branches, authored artwork and stored animation keys remain unchanged; the rest bind and measured spring angles are recomputed. Automation: `bone.set_joint_rest` with `subtree: true`.
* **Joint constraints**: Free joints, hard **Pinned** joints and soft **Sticky** joints are distinct modes. Pinned has priority over other influences; Sticky has a configurable attraction to its T-pose location. A joint can also be driven by a scene MovieClip/Graphic instance on another layer; modern joint effectors use both position and rotation, with a calibrated angular offset.
* **Named and rotatable joints (R177 source candidate)**: Bones and joints have independently editable, persisted names. A joint owns a rotation channel that turns all attached outgoing bones together, in addition to each bone's own angle. Joint rotation can be edited with a Stage handle, keyed and interpolated on the Bones Timeline, or used to rotate the rest subtree in T-pose. Its dedicated Motion Editor curve lane is **not yet implemented**.
* **Editor-only effector geometry (R177 source candidate)**: Every new LayerRig creates a drawable `Effectors` sublayer under Bones. **Create Joint Effector** inserts a Library `Locator` MovieClip or fallback cross and names it `<bone>_<joint>_effector`; the controller's position and rotation drive the joint. The layer is visible **over the deforming geometry while editing** but is excluded from output frames, FX, motion blur, scripts and sound. Effectors from ordinary external layers remain supported and follow those layers' normal render rules. [Commands, persistence and limitations](docs/iqch/layer-rig-joint-effectors.md).
* **Continuous effectors and stable instance names (R181 source candidate)**: In Joint Properties, **Effector clip** ends with **Create New Joint Effector…**. Clip-driven joints receive controller rotation before position solving, with a free-root fallback subject to pins and slide limits. An instance's name is tied to its ID and cannot vary between keyframes: renaming a MovieClip on frame 12 renames that same instance on frame 1 too. Older projects with inconsistent keyed names are reconciled on load, leaving the animation keys unchanged. These changes require final Windows build and Stage acceptance.
* **Equal-status angular springs**: Springs connect any two bones meeting at a joint, with multiple links permitted. Both bones participate in the angular response; no driver/follower relationship is imposed. **Rest angle** is derived from T-pose geometry and is read-only, not a manually animated value.
* **Geodesic / Harmonic skinning**: Choose **Skinning Method** in the Bones layer's Properties. Geodesic uses bone capture zones and interior distances; the first Harmonic implementation uses a bounded 2D Laplace-style grid with seeded weights. An open curve is treated as a thick ribbon for the binding domain. Harmonic iterations and open-curve width are layer settings; degenerate domains may fall back to Geodesic.
* **Weights and diagnostics**: Inner/outer influence radii belong to bones and can be inspected in T-pose. Positive weights are normalized among contributing bones, so one contributing bone receives the full normalized weight. The Stage can display weights for all selected bones together, scaling each point by their combined influence.
* **Skeleton overlays (R212–R213)**: per-layer opacity and bone width, right-click angle-limit capture and compact spring arcs, without changing the solver or export. [Details](docs/progress/2026-12-10-ac-r212-skeleton-overlay-and-spring-arcs.md).
* **Pushup and smoothing**: Joint-local Pushup is applied after skinning; Native NURBS then uses Delta Mush to reduce deformation artifacts. Pushup radii are not yet coupled to a VIPER-style rod/volume solver. This first harmonic mode is not a complete physical or triangular-FEM implementation.

### USD / Hydra scene instances and Stage performance

* **Reusable USD assets**: Import `.usd`, `.usda`, `.usdc` or `.usdz` to Stage or Library as symbol-backed objects. Instances retain ordinary selection, transforms, stacking and FX behavior; **Break Apart** can create a raster intentionally, while normal Hydra refreshes reuse an internal image cache.
* **Animated USD view**: The Timeline can key point of interest (POI), camera distance/zoom, pitch, yaw and USD frame. On the Stage, Ctrl-drag over nontransparent rendered pixels orbits the view; Shift-horizontal-drag adjusts zoom. A scene can refresh even when its instance is not selected.
* **Replacing a USD source**: **Replace USD file** updates the referenced scene without replacing its symbol identity. It resets free-camera edits and camera keys while retaining USD-frame keys, then requests **one** Hydra render with Frame Scene enabled. AniCraft no longer measures rendered alpha to rerender for framing. The exact visible margin depends on the external helper's USD-stage bounding-box implementation; a precise 5% margin has not been independently verified.
* **Optional rendering boundary**: `hydra-render.exe` performs the USD/Hydra work outside the core Rust document engine; Hydra plugin search paths may use `ANICRAFT_HYDRA_PLUGIN_PATH`. The external renderer and its native SDK are optional integration components, not dependencies of normal vector drawing. AC-R203/R206/R207 introduce a private image plus ghost-free clean-underlay drag presentation, still awaiting final Windows acceptance. [Detailed lifecycle](docs/usd-hydra-object.md).

* **Hydra diagnostics (R214–R215)**: retained renderer/delegate selector, latest-attempt `anicraft-hydra-last.log`, visible errors and desktop clipboard copying. RenderMan CPU was reported working; GPU XPU and other delegates are not certified. [Details](docs/progress/2026-12-10-ac-r215-hydra-clipboard-xpu.md).
* **Stage rendering and cache (R206–R217)**: native-resolution linked-source images, eligible independent layer/FX surface caches, parallel preparation and ordered composition. Timeline dark-green markers indicate resident full Stage images; View → Stage Rendering sets the memory budget. Full-scene static-hold reuse is conservative. [Cache details](docs/progress/2026-12-10-ac-r217-stage-cache-tint-point.md).

These systems are **experimental fork features** and should be evaluated on actual documents and target platforms before being treated as production-ready. The architecture and remaining limitations are described in [the upstream collaboration proposal](UPSTREAM_PROPOSAL.md).

### Pipeline integration and extensibility

* **VectorCraft exchange**: transfer supported vector and raster artwork into AniCraft in update, copy or raw mode; refresh shared graphic symbols while retaining their animated instances, and transfer a top-level group as one symbol. [Details](docs/iqch/vectorcraft-exchange.md).
* **Production metadata**: persistent scene, layer, symbol and keyframe descriptions, independent Movie Explorer note editors, and JSON export/merge for production hand-offs. [Details](docs/iqch/scene-and-layer-descriptions.md).
* **Embedded Python scripting**: optional CPython runtime, a dockable multi-tab script editor and output console, startup scripts, custom menus, PySide6 tools and asynchronous callbacks. `anicraft.ui.selection` exposes selected authored artwork as Python objects. The object API supports addressed document, scene, layer, keyframe and artwork operations, including Motion Blur and individual FX parameters, with native undo and revision checks. [Embedding](docs/iqch/python-embedding.md) · [Object API](docs/iqch/python-object-api.md).
* **Extended Agent API / MCP**: builds on the existing upstream MCP interface with structured object reads and addressed edits, including inactive document tabs in live mode. Python and MCP share Engine operations and validation; headless MCP has its own document session. [Details](docs/iqch/agent-object-api.md).
* **Shared Rust libraries**: [craft-nurbs](https://github.com/iqch/craft-nurbs) for reusable NURBS functionality and [craft-compositor](https://github.com/iqch/craft-compositor) for a common GUI-independent composition runtime. The compositor is consumed from GitHub `main` via `Cargo.lock`, **not by a numbered ComposeCraft release**; [current source/update policy](docs/iqch/current-compositor-dependency.md), [integration design](UPSTREAM_PROPOSAL.md#9-dependencies-compatibility-and-evidence).
* **Companion compositor work**: independent CORE-R84 / CC-R155 source candidates include deferred-coordinate rendering, Transform/Pan/4Points, Solid/Blur, particle modification and diagnostics. These are not confirmed to be the versions linked by AniCraft or requirements for upstream adoption. [Companion stack status](docs/iqch/companion-compositor-status.md).

### Upstream collaboration and verification

These are experimental production-oriented extensions, not a separate claim of production readiness.
The Windows merged baseline passed its release build and workspace tests; the later R74 embedded
Python API passed **156/156 automated checks**. The R75 effects API, R76 structured MCP interface,
and end-to-end compositor/GUI scenarios have separate outstanding integration checks. The newer
Native NURBS, LayerRig, Harmonic, Hydra, reference and Stage-cache source candidates through AC-R275 have source-level checks and targeted regression tests in source, but no complete AC-R219–R275 Windows Cargo, UI and export acceptance run is documented. External Hydra framing and delegate support, and the latest companion compositor builds, also require acceptance. See the [R240 acceptance matrix](docs/iqch/developer-handoff-r240.md).
This overview describes the fork relative to its integrated upstream baseline, not a current
commit-by-commit comparison with upstream main.

**[Proposal for AniCraft maintainers](UPSTREAM_PROPOSAL.md)** ·
[Engineering documentation](docs/iqch/README.md) ·
[GitHub issue draft](docs/iqch/upstream-issue.md) ·
[Verification and reproduction](docs/iqch/verification.md) ·
[Cross-platform build and optional Python](docs/iqch/cross-platform-build.md)

## Quick start

To build the fork, clone its repository and check out the intended published revision or review branch. The upstream project is [storytold/anicraft](https://github.com/storytold/anicraft). The commands below are the native upstream-style workflow; optional integrations and platform-specific prerequisites are described in the [fork build notes](docs/iqch/cross-platform-build.md).

```sh
git clone https://github.com/iqch/anicraft
cd anicraft

cargo run --release                                     # desktop app with the sample animation
cargo run --release -- --screenshot shots/now.png       # draw ~120 frames, save the window, exit
cargo run --release -p anicraft-cli -- info --sample
cargo run --release -p anicraft-cli -- render --sample --frame 12 --out frame12.png
cargo run --release -p anicraft-cli -- render-seq --sample --out-dir frames --scale 0.5
cargo run --release -p anicraft-cli -- gif --sample --out animation.gif
cargo run --release -p anicraft-cli -- commands         # the command registry as JSON
cargo run --release -p anicraft-cli -- guide --out guide  # the user guide as HTML pages
cargo run --release -p anicraft-cli -- exec --sample draw.rect '{"x":10,"y":10,"w":80,"h":40}' --save out.anicraft
cargo run --release -p anicraft-cli -- serve --sample   # JSON-lines on stdin/stdout
cargo test                                              # all crates
```

The interface typefaces (Inter and JetBrains Mono) come from [storytold/craft-fonts](https://github.com/storytold/craft-fonts),
an optional build input: `CRAFT_FONTS_DIR="$PWD/../craft-fonts" cargo run --release` (an absolute path). Without it, AniCraft
uses egui's built-in fonts. See [`docs/development.md`](docs/development.md).

The `serve` protocol takes one JSON request per line, `{"id": 1, "cmd": "timeline.insert_keyframe", "params": {"frame": 10}}`,
and answers with its status, `{"id": 1, "ok": true, "result": {}, "revision": 7, "frame": 0}`. Send `{"cmd": "quit"}` to exit.

### Use it from Claude Code and other agents

Register the MCP server with Claude Code:

```sh
claude mcp add anicraft -- /path/to/anicraft-cli mcp \
  --automation-read-root /path/to/project --automation-write-root /path/to/project
```

The two folders are required: the assistant's commands read files only inside the first and
write only inside the second.

The details, including the server entry for other MCP clients, are in [`docs/mcp.md`](docs/mcp.md). This example is for a headless document session. For live GUI integration and the distinct transport/lifecycle, see [the fork agent API](docs/iqch/agent-object-api.md) and [control protocol](docs/control-protocol.md).

## Status

> [!IMPORTANT]
> **Early alpha: not yet for production animation work.** The core document model, vector renderer,
> egui shell, classic and shape tweens, and the first XFL and SVG imports work; much is still to come.

[**docs/roadmap.md**](docs/roadmap.md) has the prioritised backlog, where every open pull request fits, and the honest status by dimension; [**docs/parity.md**](docs/parity.md) compares AniCraft with the reference app feature by feature.

**Fork status:** AC-R392 is a source candidate for discussion, not a production-ready release. The Sequence Editor is a prototype; general cross-object property links and optional Python expressions are design-only; phase-local Puppet controls include host-timeline animation and direct-child manipulation in source. Full deferred compositor migration and genuine Viewer proxy computation remain unfinished. [Scope and limitations](UPSTREAM_PROPOSAL.md#8-explicitly-experimental-or-design-only).

**What's missing (upstream foundation):** ActionScript beyond the timeline subset (frame scripts are kept, and those
that control the timeline run; ADR 0013), and motion tweens from XFL.

**Workspace:** strict downward-only layering, checked by `cargo test`:

```text
crates/geom     L0  Vec2, Affine (decompose/compose), Rect, Path, flattening, hit testing
crates/xml      L0  Bounded XML element reader shared by the importers (XFL, SVG)
crates/doc      L1  Document model, easing, timeline evaluation, sample scene
crates/text     L1  Fonts on this computer, shaping and line layout into outlines (ADR 0012)
crates/render   L2  CPU oracle renderer (coverage accumulation, paints, strokes, PNG)
crates/xfl      L2  XFL/FLA import: own XML + zip readers, edges → paths (ADR 0009)
crates/svg      L2  SVG import: shapes, groups, use, styles, transforms, gradients → shapes
crates/engine   L3  Session, undo (with gesture coalescing), command registry, .anicraft format
crates/cli      L4  anicraft-cli: info/render/render-seq/commands/exec/run/new/serve/mcp
src/            L5  egui shell (app, menus, stage, timeline, panels, theme)
```

No code below `src/` depends on egui, eframe or windowing libraries.

**New to AniCraft?** The [**user guide**](docs/guide/index.md) is written for artists: getting started, every
workflow, a chapter for people [coming from Animate](docs/guide/coming-from-animate.md), and generated
[command](docs/guide/reference/commands.md) and [shortcut](docs/guide/reference/shortcuts.md) references. It also
opens offline from **Help › User Guide**.

Agent and contributor rules (clean room, the asset policy, no panics in shipped code) are in [`AGENTS.md`](AGENTS.md).
[`docs/requirements.md`](docs/requirements.md) has the scope, [`docs/architecture.md`](docs/architecture.md) the design,
[`docs/product-principles.md`](docs/product-principles.md) the design and user experience principles,
[`docs/accessibility.md`](docs/accessibility.md) keyboard, screen-reader, high-contrast and scaling support, and
[`docs/development.md`](docs/development.md) the setup, testing and build hygiene. Every bundled asset is listed
with its licence in [`ATTRIBUTION.md`](ATTRIBUTION.md).

## Downloads

**New to AniCraft?** Download it from the [AniCraft page on getartcraft.com](https://getartcraft.com/apps/anicraft). That's the easiest way to install it.

**Want a specific build or format?** On GitHub, the [latest release](https://github.com/storytold/anicraft/releases/latest) has the desktop packages listed below. Browse [all releases](https://github.com/storytold/anicraft/releases) for earlier versions and their notes. `<ver>` in the file names is the version number, and `SHA256SUMS.txt` lists a checksum for every file.

### Windows

| Build | Installer | Portable |
|---|---|---|
| x64 (64-bit Intel/AMD) | `anicraft-<ver>-windows-x64.msi` | `anicraft-<ver>-windows-x64-portable.zip` |
| arm64 (Snapdragon and other ARM PCs) | `anicraft-<ver>-windows-arm64.msi` | `anicraft-<ver>-windows-arm64-portable.zip` |

Installers and executables are code-signed.

### macOS

| Build | File | Notes |
|---|---|---|
| App, universal (Apple silicon + Intel) | `anicraft-<ver>-macos-universal.dmg` | Signed and notarized |
| Command-line tool, universal | `anicraft-cli-<ver>-macos-universal.zip` | Signed and notarized |

### Linux

| Format | x86_64 | aarch64 (ARM64) | Notes |
|---|---|---|---|
| AppImage | `anicraft-<ver>-linux-x86_64.AppImage` | `anicraft-<ver>-linux-aarch64.AppImage` | Runs anywhere; updates itself with [AppImageUpdate](https://github.com/AppImageCommunity/AppImageUpdate) (`.zsync` files) |
| Flatpak | `anicraft-<ver>-linux-x86_64.flatpak` | `anicraft-<ver>-linux-aarch64.flatpak` | Sandboxed; `flatpak install --user <file>` |
| Debian/Ubuntu | `anicraft-<ver>-linux-x86_64.deb` | `anicraft-<ver>-linux-aarch64.deb` | |
| Fedora/RHEL/openSUSE | `anicraft-<ver>-linux-x86_64.rpm` | `anicraft-<ver>-linux-aarch64.rpm` | |
| Arch Linux | `anicraft-<ver>-linux-x86_64.pkg.tar.zst` | `anicraft-<ver>-linux-aarch64.pkg.tar.zst` | |
| Tarball | `anicraft-<ver>-linux-x86_64.tar.gz` | `anicraft-<ver>-linux-aarch64.tar.gz` | Unpack anywhere |

RISC-V (riscv64) packages are `anicraft-<ver>-linux-riscv64.deb`,
`anicraft-<ver>-linux-riscv64.rpm`, and `anicraft-<ver>-linux-riscv64.tar.gz`.

### FreeBSD

| Build | File |
|---|---|
| x86_64 | `anicraft-<ver>-freebsd-x86_64.tar.gz` |
| aarch64 (ARM64) | `anicraft-<ver>-freebsd-aarch64.tar.gz` |

### Web (WebAssembly)

| Build | File | Notes |
|---|---|---|
| Static site | `anicraft-web-<ver>.zip` | Not in the releases yet: build it yourself with `packaging/web/package.sh` ([docs/web.md](docs/web.md)), then host it on any static server |

## The Crafting Apps

AniCraft is one of the **Crafting Apps**: free, open-source creative tools from the
[ArtCraft](https://getartcraft.com/) team, each written from scratch in Rust and each able to
stand on its own.

| | App | What it's for | Code | Learn more |
|:-:|---|---|---|---|
| <img src="https://raw.githubusercontent.com/storytold/photocraft/main/assets/app-icon/hicolor/64x64/apps/ai.storyteller.photocraft.png" alt="" width="32" height="32"> | **PhotoCraft** | Image editing: layers, masks, type and real PSD files | [GitHub](https://github.com/storytold/photocraft) | [Website](https://getartcraft.com/apps/photocraft) |
| <img src="https://raw.githubusercontent.com/storytold/vectorcraft/main/assets/app-icon/hicolor/64x64/apps/ai.storyteller.vectorcraft.png" alt="" width="32" height="32"> | **VectorCraft** | Vector illustration | [GitHub](https://github.com/storytold/vectorcraft) | [Website](https://getartcraft.com/apps/vectorcraft) |
| <img src="https://raw.githubusercontent.com/storytold/filmcraft/main/assets/app-icon/hicolor/64x64/apps/ai.storyteller.filmcraft.png" alt="" width="32" height="32"> | **FilmCraft** | Video editing, color and sound | [GitHub](https://github.com/storytold/filmcraft) | [Website](https://getartcraft.com/apps/filmcraft) |
| <img src="https://raw.githubusercontent.com/storytold/lightcraft/main/assets/app-icon/hicolor/64x64/apps/ai.storyteller.lightcraft.png" alt="" width="32" height="32"> | **LightCraft** | Photo library and raw development | [GitHub](https://github.com/storytold/lightcraft) | [Website](https://getartcraft.com/apps/lightcraft) |
| <img src="https://raw.githubusercontent.com/storytold/pdfcraft/main/assets/app-icon/hicolor/64x64/apps/ai.storyteller.pdfcraft.png" alt="" width="32" height="32"> | **PdfCraft** | Reading, organizing and protecting PDFs | [GitHub](https://github.com/storytold/pdfcraft) | [Website](https://getartcraft.com/apps/pdfcraft) |
| <img src="https://raw.githubusercontent.com/storytold/effectcraft/main/assets/app-icon/hicolor/64x64/apps/ai.storyteller.effectcraft.png" alt="" width="32" height="32"> | **EffectCraft** | Motion graphics and visual effects | [GitHub](https://github.com/storytold/effectcraft) | [Website](https://getartcraft.com/apps/effectcraft) |
| <img src="https://raw.githubusercontent.com/storytold/designcraft/main/assets/app-icon/hicolor/64x64/apps/ai.storyteller.designcraft.png" alt="" width="32" height="32"> | **DesignCraft** | Page layout and publishing | [GitHub](https://github.com/storytold/designcraft) | [Website](https://getartcraft.com/apps/designcraft) |
| <img src="https://raw.githubusercontent.com/storytold/figcraft/main/assets/app-icon/hicolor/64x64/apps/ai.storyteller.figcraft.png" alt="" width="32" height="32"> | **FigCraft** | Interface design and prototyping | [GitHub](https://github.com/storytold/figcraft) | [Website](https://getartcraft.com/apps/figcraft) |
| <img src="https://raw.githubusercontent.com/storytold/wordcraft/main/assets/app-icon/hicolor/64x64/apps/ai.storyteller.wordcraft.png" alt="" width="32" height="32"> | **WordCraft** | Word processing and documents | [GitHub](https://github.com/storytold/wordcraft) | [Website](https://getartcraft.com/apps/wordcraft) |
| <img src="https://raw.githubusercontent.com/storytold/soundcraft/main/assets/app-icon/hicolor/64x64/apps/ai.storyteller.soundcraft.png" alt="" width="32" height="32"> | **SoundCraft** | Audio recording and editing | [GitHub](https://github.com/storytold/soundcraft) | [Website](https://getartcraft.com/apps/soundcraft) |
| <img src="https://raw.githubusercontent.com/storytold/deckcraft/main/assets/app-icon/hicolor/64x64/apps/ai.storyteller.deckcraft.png" alt="" width="32" height="32"> | **DeckCraft** | Presentations and slide decks | [GitHub](https://github.com/storytold/deckcraft) | [Website](https://getartcraft.com/apps/deckcraft) |
| <img src="https://raw.githubusercontent.com/storytold/cadcraft/main/assets/app-icon/hicolor/64x64/apps/ai.storyteller.cadcraft.png" alt="" width="32" height="32"> | **CADCraft** | Computer-aided design | [GitHub](https://github.com/storytold/cadcraft) | [Website](https://getartcraft.com/apps/cadcraft) |
| <img src="https://raw.githubusercontent.com/storytold/gridcraft/main/assets/app-icon/hicolor/64x64/apps/ai.storyteller.gridcraft.png" alt="" width="32" height="32"> | **GridCraft** | Spreadsheets and data | [GitHub](https://github.com/storytold/gridcraft) | [Website](https://getartcraft.com/apps/gridcraft) |
| <img src="https://raw.githubusercontent.com/storytold/texturecraft/main/assets/app-icon/hicolor/64x64/apps/ai.storyteller.texturecraft.png" alt="" width="32" height="32"> | **TextureCraft** | 3D texture painting | [GitHub](https://github.com/storytold/texturecraft) | [Website](https://getartcraft.com/apps/texturecraft) |
| <img src="https://raw.githubusercontent.com/storytold/craft-anything/main/assets/app-icon/hicolor/64x64/apps/ai.storyteller.craft-anything.png" alt="" width="32" height="32"> | **Craft Anything** | See how any software works, then build your own | [GitHub](https://github.com/storytold/craft-anything) | [Website](https://getartcraft.com/apps/craft-anything) |
| <img src="assets/app-icon/hicolor/64x64/apps/ai.storyteller.anicraft.png" alt="" width="32" height="32"> | **AniCraft** | **2D vector animation · you are here** | [GitHub](https://github.com/storytold/anicraft) | [Website](https://getartcraft.com/apps/anicraft) |
| <img src="https://raw.githubusercontent.com/tangency-labs/solidcraft/main/assets/icons/app/linux/exports/hicolor/64x64/apps/io.tangencylabs.solidcraft.png" alt="" width="32" height="32"> | **SolidCraft** | Parametric 3D CAD by Tangency Labs (community app) | [GitHub](https://github.com/tangency-labs/solidcraft) | |

And [**ArtCraft**](https://getartcraft.com/) itself, our AI image and video studio for artists who want real control.

<br>

<p align="center">
  <a href="https://discord.gg/artcraft"><img alt="Join the ArtCraft community on Discord" src="https://img.shields.io/badge/Join%20us%20on%20Discord-5865F2?style=for-the-badge&logo=discord&logoColor=white" height="40"></a>
</p>

<h3 align="center">Come make things with us</h3>

<p align="center">
  Our Discord is where artists of every kind hang out: people who paint, shoot, draw, cut film,
  set type, and people still figuring out what they like to make. Share what you're working on,
  ask for help, tell us what's broken, or tell us what you wish these tools could do.
  Whatever your medium and however long you've been at it, you're welcome here.
</p>

<p align="center">
  <a href="https://discord.gg/artcraft"><b>discord.gg/artcraft</b></a> ·
  <a href="https://getartcraft.com/">getartcraft.com</a> ·
  <a href="https://getartcraft.com/apps">The Crafting Apps</a> ·
  <a href="https://getartcraft.com/apps/anicraft">AniCraft</a>
</p>

## Star history

[![Star History Chart](https://api.star-history.com/svg?repos=storytold/anicraft&type=Date&legend=top-left)](https://www.star-history.com/?repos=storytold%2Fanicraft&type=date&legend=top-left)

## License and credits

AniCraft is dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
Copyright (c) 2026 ArtCraft Team and the AniCraft contributors. Required notices are in [NOTICE](NOTICE).

Bundled fonts, icons, images and other assets keep their own open licenses; each one is listed
with its author, source and license in [ATTRIBUTION.md](ATTRIBUTION.md).

The app icon (an engraved rabbit on AniCraft yellow, `#dac604`) is the owner's original artwork; its
palette and files are in [`assets/app-icon/`](assets/app-icon/README.md).

The ArtCraft name, wordmark and logos in [`docs/brand/`](docs/brand/) are trademarks of the
ArtCraft Team and are not covered by this license. They may be used only unmodified, and only as
part of this repository and AniCraft, under [`docs/brand/LICENSE-brand.txt`](docs/brand/LICENSE-brand.txt).
Forks and modified versions must remove them.

<sub>Adobe, Animate and Flash are trademarks or registered trademarks of Adobe Inc. in the United States and/or other countries. AniCraft is an independent, open-source project and is not affiliated with, sponsored by or endorsed by Adobe Inc.; these names are used only to describe the workflows and file formats it is compatible with.</sub>



**AC-R224–R226 — Puppet controls:** named-frame authoring, instance-local animated overrides, grouped editors and opt-in direct child manipulation. See [Puppet controls](docs/iqch/puppet-controls.md) for readiness, supported properties and current limitations. Source candidate; build and UI acceptance pending.

**AC-R227 — authored descriptions:** multiline text or JSON on scenes, symbols and individual keyframes (including named Puppet phases), editable through Properties and the description commands. The Puppet inspection API exposes raw symbol/phase descriptions; R228 adds declarative Puppet layouts using the existing external controls. [Contract and limitations](docs/iqch/frame-and-symbol-descriptions.md).

**AC-R228 — JSON Puppet layout:** phase-specific tabs, named RGB/RGBA/float/vec2 widgets, numeric ranges, existing exposed-channel validation and Description clipboard handling. Classic Tween resolves missing Puppet endpoints from their source and F6 captures Puppet controls. [Protocol and acceptance](docs/iqch/puppet-json-layout.md). No new native document format.

**AC-R229 — contextual Puppet Controls:** a separate tab next to Properties, shown only when a single placed MovieClip in Puppet mode is selected. JSON layouts and child-filtered controls live inside it. Leaving Puppet or clearing the selection returns to normal Properties. No document format or animation changes. [Usage and acceptance](docs/iqch/puppet-controls.md).

**AC-R230 — Puppet layout extensions:** Phase selection moves into Puppet Controls. Authored JSON supports inline rows (`no wrap`), `pre-space` / `post-space`, `hidden`, rich text labels, local PNG/outline-SVG icons and explicit Python action buttons. First execution of each exact Python source requires session approval; no code runs on loading or changing phases. [Protocol and acceptance](docs/iqch/puppet-json-layout.md#r230--layout-and-actions). No document format or animation changes.

**AC-R231 — frame Python modules and Puppet calls:** `python:run` executes inline code; `python:call` resolves a named callable in Python builtins or the current named frame module and passes the live Puppet instance. Frame Properties provides a separate Python editor; modules are loaded lazily after explicit approval, exposed as `puppet.module`, and cached per instance and phase. Nonempty source uses native format v14. [Protocol and acceptance](docs/iqch/puppet-json-layout.md#r231--python-modules-and-calls).

**AC-R232 — shared Puppet icon lookup:** Puppet `icon` entries and button icons reuse the named asset resolver shared with Python menus. Extensionless Puppet names mean PNG; explicit SVG remains supported. [Protocol and acceptance](docs/iqch/puppet-json-layout.md#r232--shared-icon-resources). No document or animation changes.

**AC-R233 — interactive Puppet validation:** `python:onChange` calls a named builtin/frame-module function with `(puppet, parameter, [old, new])` before committing a user edit. `False` vetoes, `True` or `None` accepts; scripts and animation bypass it. Exact-source session approval is required. No document format changes. [Protocol and acceptance](docs/iqch/puppet-json-layout.md#r233--interactive-python-validation).

**AC-R234 — Native NURBS Regions:** two closed editable contours, independent color/gradient/bitmap fill, animated blend spline and compatible geometry, scale-aware native rasterization, and current-key Break Apart into bitmap plus both source curves. [Implementation and acceptance](docs/iqch/native-nurbs-regions.md). Rust/Windows acceptance pending.

**AC-R240 — documentation synchronization:** no runtime logic or dependency change. See the [R240 handoff](docs/iqch/developer-handoff-r240.md) and [attachment workflow](docs/iqch/native-nurbs-attachments.md).

**AC-R241 — Native NURBS editor polish:** active drafts and committed selections have distinct appearance targets; preview and committed paint/opacity agree. Selection shows a base-contour frame. Related appearance and CV/attachment controls occupy single horizontal rows (scrollable in a narrow Properties dock). [Workflow and limits](docs/iqch/native-nurbs-attachments.md#r241-appearance-and-compact-properties). Source candidate; build and GUI acceptance pending.

## AC-R250 — NURBS multi-edit and MovieClip pins

Pasted and Debris checkboxes share a selection. None clears both lists. Only a single selected attachment shows its properties. Mark a Debris instance Transient to keep it available as an editor outline when its base is selected and as a live pin source. The flag is stored only in AniCraft.

In NURBS Edit, Shift-click CVs to add or remove them in order across the base and its editable attachments. Drag a selected CV to move the set, Alt-drag to rotate, Alt+Shift-drag to scale uniformly around its centroid. Open pasted endpoints remain constrained to the base domain.

Right-click a MovieClip in the same timeline and choose Pin. With two CVs the first two clicks define a directed axis. Along-axis position is proportional to the current length and normal offset is in scene units. The third CV adds its signed height change. With one selected curve and no explicit CV selection the nearest parameter is retained, together with the local frame offset and angle. Rotation is a relative adjustment. Pin clears X/Y animation and path positioning across the clip's keys. Unpin in Properties or the context menu releases at the current placement. Avoid changing source CV order while pinned. If a source is missing or the axis collapses, the authored fallback transform is used.

Documents using these settings require AniCraft envelope v17. Build and runtime acceptance pending.


### AC-R257 Puppet attachments

In a named Puppet phase, select one Pasted or Debris attachment. Use P next to From, To, Position, Scale or a supported CV weight and offset. Debris also exposes Phase and Normal offset. The color menu exposes RGBA together or by channel. Pasted vertex color requires Colored NURBS. In Puppet Controls, Position centers the interval after From and To set its width. Overrides belong to this instance and phase.


## R270 — Named addresses

Readable addresses prefer authored element and curve names, with #ID for unnamed objects. Dots, percent signs and hash signs in names are percent-escaped. Duplicate addresses are ambiguous; use the stable ID or legacy numeric address. LayerRig bone and joint channels are supported from R271; see the following section.


### AC-R271: LayerRig Puppet channels

In Puppet authoring mode, select a bone or joint outside T-pose and use its Properties Puppet P menu. Bone Angle and joint X, Y, Rotation, Pushup along, Pushup normal and Pushup scale are exposed through the existing channel API and JSON address resolver. Positions are in rig-local pixels, angles in degrees, scale is a multiplier. Joint positions use IK and obey pins and constraints; clip effectors run afterwards. Named addresses use the authored rig layer and bone/joint name, with numeric fallback and stable serialized IDs. Rest Pushup radius/falloff and legacy armatures are not exposed by this revision.

**AC-R274 — Puppet groups and attachment naming:** automatic Puppet Controls follow Timeline order with collapsed per-object sections. Pasted and Debris attachments can be renamed without discarding their animation, and Ctrl-check provides exclusive selection across both lists. [Attachment workflow](docs/iqch/native-nurbs-attachments.md#r274--attachment-names-and-selection).

**AC-R275 — Puppet UI editor:** the Phase selector opens a non-modal editor for its authored controls array, with channel insertion, tag reference, validation and undoable save. [Protocol](docs/iqch/puppet-json-layout.md#r275--phase-ui-editor).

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

Puppet controls with `auto: true` and `python:onChange` can execute in the shared document evaluator in Python-enabled builds. Approve the phase code in Puppet Controls; for trusted headless jobs build CLI with `--features python` and explicitly set `ANICRAFT_TRUST_PUPPET_AUTO=1`. Automatic callbacks receive `[None, sampled_value]` on each evaluation, must be deterministic, and write transient channels or child clip frames, not document keys. Do not enable this for untrusted documents.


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
