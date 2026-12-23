# AniCraft fork extensions — engineering notes

**For upstream maintainers:** [Upstream collaboration proposal](../../UPSTREAM_PROPOSAL.md) — motivation, implemented extensions, verification status and topics for review.

> **Documentation consolidated:** 2026-12-16. **Review source: AC-R241** (supplied R234 plus R235–R241 deltas). Historical test evidence remains attached to its own revisions and does **not** certify this executable. [R240 review and acceptance matrix](developer-handoff-r240.md).
> **Scope:** Our fork-specific behavior, not a replacement for the upstream `docs/guide` and ADR documentation.

These notes document the additions developed alongside the VectorCraft integration. Keep them separate from upstream documentation so that routine upstream merges do not overwrite the explanations or blur upstream and fork features. Some API pages record contracts introduced in the R76 candidate; later R116 direct MCP, R186 scene extension and R201–R210 Stage/Reference Editor changes are not certified by those earlier tests. Dated notes remain historical, not current build instructions; implementation status is not equivalent to verification. See [verification status and review checklist](verification.md) for the evidence and open tasks.

**Earlier source additions (R361–R371):** [unified Motion Editor](motion-editor.md), [ordered IK and springs](layer-rig-joint-effectors.md#r361r362--ordered-positional-ik-and-angular-springs), and [render diagnostics / section headers](gui-and-workflow.md). R372 updates documentation only.

**Historical review:** [AC-R276 handoff](developer-handoff-r276.md) covers AC-R275 runtime source and supersedes earlier inventory pointers without replacing historical verification.

| Document | Subject | Principal implementation |
|---|---|---|
| [layer-boundaries-and-scene-duration.md](layer-boundaries-and-scene-duration.md) | Before/after layer time range, no authored content, independent scene duration | `crates/doc/src/lib.rs`, `crates/engine/src/cmds_layer.rs`, `crates/engine/src/cmds_scene.rs`, `src/layer_props.rs` |
| [scene-and-layer-descriptions.md](scene-and-layer-descriptions.md) | Notes, Movie Explorer editors, JSON export/merge, commands | `crates/doc/src/lib.rs`, `src/movie_explorer.rs` |
| [motion-editor.md](motion-editor.md) | Unified property/Puppet curves, channel filtering, read-only scrubbing | `src/motion_editor.rs`, `src/ease_editor.rs`, engine motion commands |
| [puppet-json-layout.md](puppet-json-layout.md) | R228 phase-local declarative widget tabs | `src/puppet_layout.rs`, `src/puppet_ui.rs`, `src/text_clipboard.rs` |
| [frame-and-symbol-descriptions.md](frame-and-symbol-descriptions.md) | R227 text/JSON metadata on symbol definitions and keys, including Puppet phases | `crates/doc/src/lib.rs`, `crates/engine/src/descriptions.rs`, `src/panels.rs` |
| [vectorcraft-exchange.md](vectorcraft-exchange.md) | One-way VC → AniCraft SVG/raster and symbol exchange; update/copy/raw behavior | bridge implementation, document user metadata, symbol library |
| [cross-platform-build.md](cross-platform-build.md) | Native build prerequisites, optional Python selection and portability review | Cargo features, PyO3, platform adapters |
| [python-embedding.md](python-embedding.md) | CPython 3.14, script workspace, legacy API, menus, PySide6 and Qt | `src/python.rs`, `src/python_console.rs` |
| [python-object-api.md](python-object-api.md) | Documents, templates, scenes, references, layers, keys, artwork, MB, FX and UI | `src/python_objects.py`, `src/python_objects.rs`, `src/object_service.rs` |
| [agent-object-api.md](agent-object-api.md) | Structured MCP reads and writes, headless/live, shared validation and security boundaries | `crates/cli/src/mcp.rs`, `crates/engine/src/object_api.rs`, `src/object_service.rs`, `src/remote.rs` |
| [current-compositor-dependency.md](current-compositor-dependency.md) | Current GitHub `main` dependency / Cargo.lock policy and distinction from the optional editor | `Cargo.toml`, `Cargo.lock`, refresh script |
| [composecraft-context.md](composecraft-context.md) | Embedded graphs, Context, bindings and AnimCurve, host timing and editor exchange | `crates/doc/src/layer_fx.rs`, `crates/render/src/lib.rs`, `src/composecraft_fx.rs` |
| [layer-rig-joint-effectors.md](layer-rig-joint-effectors.md) | Modern LayerRig named joints, keyed/T-pose rotation, generated MovieClip effector layer, editor-only output boundary, commands and known limitations (R177) | `crates/doc/src/armature.rs`, `crates/engine/src/cmds_bone.rs`, `src/bone_tool.rs`, document/render evaluators |
| [layer-motion-blur-and-gpu-effects.md](layer-motion-blur-and-gpu-effects.md) | Layer/folder MB and GPU effects (earlier design notes) | document/render model |
| [motion-blur-stochastic-gpufx.md](motion-blur-stochastic-gpufx.md) | Stochastic sampling and FX (earlier design notes) | render pipeline |
| [gpu-fx-runtime.md](gpu-fx-runtime.md) | WGSL effect package contract | GPU FX runtime |
| [developer-handoff-r240.md](developer-handoff-r240.md) | Historical source inventory and acceptance matrix | AC-R234 plus R235–R239 deltas; R240 documentation |
| [developer-handoff-r233.md](developer-handoff-r233.md) | Historical source inventory and acceptance matrix | AC-R233 implementation and prior progress records |
| [puppet-controls.md](puppet-controls.md) | R224 named phases, numeric per-instance controls and acceptance | `crates/doc/src/puppet.rs`, `crates/engine/src/cmds_puppet.rs`, `src/puppet_ui.rs` |
| [Puppet development checkpoint](checkpoint-puppet-20261215_0512.md) | Continuation handoff (Russian), R225 documentation | R224 historical implementation |
| [upstream-issue.md](upstream-issue.md) | Final draft for maintainer discussion | Upstream proposal |
| [bone-system-preference.md](bone-system-preference.md) | Legacy / LayerRig preferences, same buttons, unchanged document models | `src/prefs.rs`, `src/bone_tool.rs`, `src/bind_tool.rs` |
| [native-nurbs-attachments.md](native-nurbs-attachments.md) | Pasted/Debris authoring, phases/extraction, keyed CVs and weights/Corner, domain checks | `native_attachments.rs`, `src/native_tool.rs` |
| [companion-compositor-status.md](companion-compositor-status.md) | CORE-R84 / CC-R155 source and verification boundary | Companion repositories |
| [developer-handoff-r211.md](developer-handoff-r211.md) | Source inventory through AC-R210, major architecture changes, verified versus pending work, developer handoff matrix | source tree and R201–R210 progress notes |
| [references-editor.md](references-editor.md) | File/Create Reference, immediate creation and default scene import, list-based editor, per-reference actions and layout | `src/menus.rs`, `src/references_editor.rs` |
| [verification.md](verification.md) | Evidence, current candidates, regression procedures and upstream review readiness | test reports and test packages |
| [gui-and-workflow.md](gui-and-workflow.md) | Default stage color, controls, docks, icons, run/build and other desktop polish | `crates/doc/src/lib.rs`, `src/movie_explorer.rs`, `src/python.rs`, desktop GUI |
| [scene-extension.md](scene-extension.md) | Source-level linked scene inheritance, movable local overlays between source layers, persisted override switches and nested MovieClip FX render | `crates/doc/src/lib.rs`, `crates/engine/src/reference_symbols.rs`, `crates/render/src/lib.rs`, `src/panels.rs` |
| [external-references.md](external-references.md) | Scene and symbol-library namespaces, source-file references, missing-source behavior | `crates/doc/src/references.rs`, `crates/engine/src/cmds_references.rs` |
| [sequence-editor.md](sequence-editor.md) | Non-linear scene assembly, overlapping clips, trimming, signed speed and time-warp keys | `crates/engine/src/sequence_eval.rs`, `src/sequence_editor.rs` |
| [sequence-patch-verification.md](sequence-patch-verification.md) | Candidate install, tests and explicitly unfinished work | All reference/sequence modules |

## Compatibility and maintenance

- The parent repository is [storytold/anicraft](https://github.com/storytold/anicraft); these files cover only our additions in [iqch/anicraft](https://github.com/iqch/anicraft).
- Behavior is intended for the desktop Release build. Browser/WASM and non-Windows native Qt behavior may differ; see each page.
- The historical merged Windows baseline passed release tests/builds; the R74 Python regression passed 156/156 checks on its historical executable. R75/R76, direct GUI MCP and AC-R210 compositor/GUI acceptance are tracked separately in [verification.md](verification.md).
- After upstream merges, recheck the commands, JSON fields, paths and GUI labels against the new source; update the date at the top of the affected document.
- **Every AniCraft delta:** update the root `REVISION` file to match the patch number (e.g. `AC-R178`), even if the change is only documentation. `build.rs` embeds it into all diagnostics; `ANICRAFT_SHOW_REVISION=ON` enables display (legacy `ANICRAFT_REVISION=ON` is also recognized). An installed binary will keep its old label until it has actually been rebuilt and published.
- In case of disagreement, implementation code and the active command registry are authoritative. Do not change serialized keys or protocol behavior solely to match prose.

## Quick checks

1. Confirm stage default via `ANICRAFT_DEFAULT_STAGE_COLOR` and a new document.
2. Open Layer Properties and inspect both outside-frame controls; test one Graphic Symbol spanning the boundary.
3. Open two independent scene/layer note windows in Movie Explorer, then export and merge JSON.
4. Send VectorCraft selection in each transfer mode and verify that an updated Graphic Symbol retains existing instances.
5. Open the Python Console, run `import anicraft`, check a menu from `userSetup.py`, and exercise a PySide6 window without running `QApplication.exec()`.

The older reference/sequence pages are retained as dated implementation history. For the R208–R210 Reference Editor implementation, use [Reference Editor](references-editor.md); for review readiness, use [verification](verification.md).

## Referenced symbol placement and relinking (2026-11-19)

- [Referenced Symbol Instances](referenced-symbols.md): durable handles, transient source caching, missing markers, engine commands.
- [Reference Editor](references-editor.md): source list, immediate creation, default scene import, individual load/reload/delete, relink and missing-source recovery.

## Other reference notes

- [Reference library tree](reference-library-tree.md)
- [Referenced scene inspection](referenced-scene-inspection.md)
- [Referenced scene timeline (2026-11-19)](referenced-scene-timeline-20261119.md)
- [References and Continue Before](references-and-continue-before.md)

- [R182 named geometry Context (points, frames, curves)](composecraft-context.md#r182-named-geometry-selectors-source-candidate)


**AC-R224–R226 — Puppet controls:** named-frame authoring, instance-local animated overrides, grouped editors and opt-in direct child manipulation. See [Puppet controls](puppet-controls.md) for readiness, supported properties and current limitations. Source candidate; build and UI acceptance pending.

**AC-R227 — authored descriptions:** multiline text or JSON on scenes, symbols and individual keyframes (including named Puppet phases), editable through Properties and the description commands. The Puppet inspection API exposes raw symbol/phase descriptions; R228 adds declarative Puppet layouts using the existing external controls. [Contract and limitations](frame-and-symbol-descriptions.md).

**AC-R228 — JSON Puppet layout:** phase-specific tabs, named RGB/RGBA/float/vec2 widgets, numeric ranges, existing exposed-channel validation and Description clipboard handling. [Protocol and acceptance](puppet-json-layout.md). No new native document format.

**AC-R229 — contextual Puppet Controls:** a separate tab next to Properties, shown only when a single placed MovieClip in Puppet mode is selected. JSON layouts and child-filtered controls live inside it. Leaving Puppet or clearing the selection returns to normal Properties. No document format or animation changes. [Usage and acceptance](puppet-controls.md).

**AC-R230 — Puppet layout extensions:** Phase selection moves into Puppet Controls. Authored JSON supports inline rows (`no wrap`), `pre-space` / `post-space`, `hidden`, rich text labels, local PNG/outline-SVG icons and explicit Python action buttons. First execution of each exact Python source requires session approval; no code runs on loading or changing phases. [Protocol and acceptance](puppet-json-layout.md#r230--layout-and-actions). No document format or animation changes.

**AC-R231 — frame Python modules and Puppet calls:** `python:run` executes inline code; `python:call` resolves a named callable in Python builtins or the current named frame module and passes the live Puppet instance. Frame Properties provides a separate Python editor; modules are loaded lazily after explicit approval, exposed as `puppet.module`, and cached per instance and phase. Nonempty source uses native format v14. [Protocol and acceptance](puppet-json-layout.md#r231--python-modules-and-calls).

**AC-R232 — shared Puppet icon lookup:** Puppet `icon` entries and button icons reuse the named asset resolver shared with Python menus. Extensionless Puppet names mean PNG; explicit SVG remains supported. [Protocol and acceptance](puppet-json-layout.md#r232--shared-icon-resources). No document or animation changes.

**AC-R233 — interactive Puppet validation:** `python:onChange` calls a named builtin/frame-module function with `(puppet, parameter, [old, new])` before committing a user edit. `False` vetoes, `True` or `None` accepts; scripts and animation bypass it. Exact-source session approval is required. No document format changes. [Protocol and acceptance](puppet-json-layout.md#r233--interactive-python-validation).

**AC-R234 — Native NURBS Regions:** two closed editable contours, independent color/gradient/bitmap fill, animated blend spline and compatible geometry, scale-aware native rasterization, and current-key Break Apart into bitmap plus both source curves. [Implementation and acceptance](native-nurbs-regions.md). Rust/Windows acceptance pending.

**AC-R235–R239 — animated NURBS attachments and editing workflow:** create Pasted curves and live Debris from two selected native objects; open pasted contours replace a base interval, closed pasted contours attach without replacing it. Edit the shared domain, Position, signed Scale, and individual CV offsets in the base's parameter/tangent/normal frame; weight is continuous, Corner is stepped. Debris supports Phase, Normal offset, instance RGBA, explicit new phase coordinates and extraction as independent current-frame NURBS. Colored NURBS additionally supports pasted vertex RGBA (not a separate material). Remove Attachment removes the binding and its animation from all authored states, with Undo. Only enabled open pasted replacement intervals on the same base must be disjoint, including across the periodic seam; closed pasted contours and Debris may overlap. Existing key values are preserved when editing a different key; F6/Key Attachment/Key CV, composed-contour picking, Shift selection and Build/Edit gesture corrections use the existing engine and Timeline. [Workflow, commands and limits](native-nurbs-attachments.md).

**Shared Corner parameterization (Craft NURBS CN.011):** stable public CV parameter landmarks and periodic seam across Corner changes, using the optional `parameter_map` in the shared native path. This changes the shared library, not AniCraft's key storage. The supplied AniCraft lockfile still resolves the previous Git SHA; update to a validated CN.011-or-later commit and rebuild before claiming the correction in the host. Legacy paths without a map retain their saved evaluation; old readers can discard newly mapped data. The library and host require separate acceptance.

**AC-R241 — appearance and Properties:** [current workflow and limitations](native-nurbs-attachments.md#r241-appearance-and-compact-properties). Runtime source candidate, not yet build/GUI accepted.

## Current source (R391; documentation R392)

- **Asset Warp (R383–R389):** Classic/ARAP deformation, Grid/Alpha topology, bone-driven pins and optional contour constraints, weight overlays and Ctrl-drag pin relocation. [Workflow and limits](asset-warp.md).
- **LayerRig (R379–R391):** spring-aware opposing IK candidates, root-to-leaf effectors, Split/Mirror, interactive rest-subtree rotation, and T-pose switching independently of layer locks. [Rig workflow](layer-rig-joint-effectors.md).
- **Stage and Timeline (R377–R380):** relocated navigation, U/Ctrl+U, shared rig preparation, bounded NURBS cache, ordered parallel rasterization, interactive cancellation and cumulative diagnostics. [GUI and rendering](gui-and-workflow.md).
- **Puppet and NURBS (R373–R382):** native Debris Cutout, expanded appearance channels, non-modal Python editor and resizable per-instance onscreen controls. [Puppet](puppet-controls.md) · [Attachments](native-nurbs-attachments.md).
