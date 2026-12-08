# AniCraft fork extensions — engineering notes

**For upstream maintainers:** [Upstream collaboration proposal](../../UPSTREAM_PROPOSAL.md) — motivation, implemented extensions, verification status and topics for review.

> **Last updated:** 2026-11-30. **Baseline:** verified merged AniCraft 0.3.0; source documentation updated through AC-R76 (documentation-only R77).  
> **Scope:** Our fork-specific behavior, not a replacement for the upstream `docs/guide` and ADR documentation.

These notes document the additions developed alongside the VectorCraft integration. Keep them separate from upstream documentation so that routine upstream merges do not overwrite the explanations or blur upstream and fork features. The current API and integration pages describe the R76 source candidate. Earlier dated notes remain historical; implementation status is not equivalent to verification. See [verification status and review checklist](verification.md) for the evidence and open tasks.

| Document | Subject | Principal implementation |
|---|---|---|
| [layer-boundaries-and-scene-duration.md](layer-boundaries-and-scene-duration.md) | Before/after layer time range, no authored content, independent scene duration | `crates/doc/src/lib.rs`, `crates/engine/src/cmds_layer.rs`, `crates/engine/src/cmds_scene.rs`, `src/layer_props.rs` |
| [scene-and-layer-descriptions.md](scene-and-layer-descriptions.md) | Notes, Movie Explorer editors, JSON export/merge, commands | `crates/doc/src/lib.rs`, `src/movie_explorer.rs` |
| [vectorcraft-exchange.md](vectorcraft-exchange.md) | One-way VC → AniCraft SVG/raster and symbol exchange; update/copy/raw behavior | bridge implementation, document user metadata, symbol library |
| [cross-platform-build.md](cross-platform-build.md) | Native build prerequisites, optional Python selection and portability review | Cargo features, PyO3, platform adapters |
| [python-embedding.md](python-embedding.md) | CPython 3.14, script workspace, legacy API, menus, PySide6 and Qt | `src/python.rs`, `src/python_console.rs` |
| [python-object-api.md](python-object-api.md) | Documents, templates, scenes, references, layers, keys, artwork, MB, FX and UI | `src/python_objects.py`, `src/python_objects.rs`, `src/object_service.rs` |
| [agent-object-api.md](agent-object-api.md) | Structured MCP reads and writes, headless/live, shared validation and security boundaries | `crates/cli/src/mcp.rs`, `crates/engine/src/object_api.rs`, `src/object_service.rs`, `src/remote.rs` |
| [composecraft-context.md](composecraft-context.md) | Embedded graphs, Context, bindings and AnimCurve, host timing and editor exchange | `crates/doc/src/layer_fx.rs`, `crates/render/src/lib.rs`, `src/composecraft_fx.rs` |
| [layer-motion-blur-and-gpu-effects.md](layer-motion-blur-and-gpu-effects.md) | Layer/folder MB and GPU effects (earlier design notes) | document/render model |
| [motion-blur-stochastic-gpufx.md](motion-blur-stochastic-gpufx.md) | Stochastic sampling and FX (earlier design notes) | render pipeline |
| [gpu-fx-runtime.md](gpu-fx-runtime.md) | WGSL effect package contract | GPU FX runtime |
| [verification.md](verification.md) | Evidence, current candidates, regression procedures and upstream review readiness | test reports and test packages |
| [gui-and-workflow.md](gui-and-workflow.md) | Default stage color, controls, docks, icons, run/build and other desktop polish | `crates/doc/src/lib.rs`, `src/movie_explorer.rs`, `src/python.rs`, desktop GUI |
| [external-references.md](external-references.md) | Scene and symbol-library namespaces, source-file references, missing-source behavior | `crates/doc/src/references.rs`, `crates/engine/src/cmds_references.rs` |
| [sequence-editor.md](sequence-editor.md) | Non-linear scene assembly, overlapping clips, trimming, signed speed and time-warp keys | `crates/engine/src/sequence_eval.rs`, `src/sequence_editor.rs` |
| [sequence-patch-verification.md](sequence-patch-verification.md) | Candidate install, tests and explicitly unfinished work | All reference/sequence modules |

## Compatibility and maintenance

- The parent repository is [storytold/anicraft](https://github.com/storytold/anicraft); these files cover only our additions in [iqch/anicraft](https://github.com/iqch/anicraft).
- Behavior is intended for the desktop Release build. Browser/WASM and non-Windows native Qt behavior may differ; see each page.
- The merged Windows baseline passed release tests/builds; the later R74 Python regression passed 156/156 checks. R75/R76 and end-to-end compositor/GUI acceptance are tracked separately in [verification.md](verification.md).
- After upstream merges, recheck the commands, JSON fields, paths and GUI labels against the new source; update the date at the top of the affected document.
- In case of disagreement, implementation code and the active command registry are authoritative. Do not change serialized keys or protocol behavior solely to match prose.

## Quick checks

1. Confirm stage default via `ANICRAFT_DEFAULT_STAGE_COLOR` and a new document.
2. Open Layer Properties and inspect both outside-frame controls; test one Graphic Symbol spanning the boundary.
3. Open two independent scene/layer note windows in Movie Explorer, then export and merge JSON.
4. Send VectorCraft selection in each transfer mode and verify that an updated Graphic Symbol retains existing instances.
5. Open the Python Console, run `import anicraft`, check a menu from `userSetup.py`, and exercise a PySide6 window without running `QApplication.exec()`.

The 2026-11-19 reference/sequence implementation adds Rust changes outside this documentation directory; consult the module-specific status and limitations before applying them.

## Referenced symbol placement and relinking (2026-11-19)

- [Referenced Symbol Instances](referenced-symbols.md): durable handles, transient source caching, missing markers, engine commands.
- [Reference Manager](references-editor.md): namespace/path editing, source refresh, placement and missing-symbol replacement workflow.

## Other reference notes

- [Reference library tree](reference-library-tree.md)
- [Referenced scene inspection](referenced-scene-inspection.md)
- [Referenced scene timeline (2026-11-19)](referenced-scene-timeline-20261119.md)
- [References and Continue Before](references-and-continue-before.md)
