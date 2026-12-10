# AniCraft fork extensions — engineering notes

**For upstream maintainers:** [Upstream collaboration proposal](../../UPSTREAM_PROPOSAL.md) — motivation, implemented extensions, verification status and topics for review.

> **Documentation audited for developer handoff:** 2026-12-10. **Review source: AC-R210** (full R205 snapshot + deltas R206–R210), with documentation-only **AC-R211**. Historical test evidence remains attached to its own revisions and does **not** certify this executable. [Current review and acceptance matrix](developer-handoff-r211.md).  
> **Scope:** Our fork-specific behavior, not a replacement for the upstream `docs/guide` and ADR documentation.

These notes document the additions developed alongside the VectorCraft integration. Keep them separate from upstream documentation so that routine upstream merges do not overwrite the explanations or blur upstream and fork features. Some API pages record contracts introduced in the R76 candidate; later R116 direct MCP, R186 scene extension and R201–R210 Stage/Reference Editor changes are not certified by those earlier tests. Dated notes remain historical, not current build instructions; implementation status is not equivalent to verification. See [verification status and review checklist](verification.md) for the evidence and open tasks.

| Document | Subject | Principal implementation |
|---|---|---|
| [layer-boundaries-and-scene-duration.md](layer-boundaries-and-scene-duration.md) | Before/after layer time range, no authored content, independent scene duration | `crates/doc/src/lib.rs`, `crates/engine/src/cmds_layer.rs`, `crates/engine/src/cmds_scene.rs`, `src/layer_props.rs` |
| [scene-and-layer-descriptions.md](scene-and-layer-descriptions.md) | Notes, Movie Explorer editors, JSON export/merge, commands | `crates/doc/src/lib.rs`, `src/movie_explorer.rs` |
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

The older reference/sequence pages are retained as dated implementation history. For the current R208–R210 UI, use [Reference Editor](references-editor.md); for review readiness, use [verification](verification.md).

## Referenced symbol placement and relinking (2026-11-19)

- [Referenced Symbol Instances](referenced-symbols.md): durable handles, transient source caching, missing markers, engine commands.
- [Reference Editor](references-editor.md): source list, immediate creation, default scene import, individual load/reload/delete, relink and missing-source recovery.

## Other reference notes

- [Reference library tree](reference-library-tree.md)
- [Referenced scene inspection](referenced-scene-inspection.md)
- [Referenced scene timeline (2026-11-19)](referenced-scene-timeline-20261119.md)
- [References and Continue Before](references-and-continue-before.md)

- [R182 named geometry Context (points, frames, curves)](composecraft-context.md#r182-named-geometry-selectors-source-candidate)
