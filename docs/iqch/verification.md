# Verification status and upstream review checklist

**Current review pointer (2026-12-16):** [AC-R240 handoff](developer-handoff-r240.md) documents the supplied R239 runtime source and the pending CN.011 integration. The R235–R239 attachment tests are source-level evidence only; the operator reported basic R237/R238 functionality and the Corner parameter jump, not a complete acceptance run. The detailed evidence below is retained at its original revision.

**Historical review updated:** 2026-12-10. **Runtime source examined:** AC-R205 full snapshot plus AC-R206–R210 sequential deltas. Documentation-only revision **AC-R211** does not change runtime behavior. Historical Windows test evidence is from older baselines, largely R55–R76. We have **no supplied AC-R210 Windows build/test log or interactive acceptance report**; the R201–R210 code and dated progress notes are source evidence, not passing test evidence. Record the real checkout, dependency lock SHA and binary hash for each new run. [Dependency policy](current-compositor-dependency.md) · [Reviewer handoff](developer-handoff-r211.md).

## Evidence to date

| Scope | Status and evidence |
|---|---|
| Merged AniCraft 0.3.0 baseline (R55B/R56) | Windows release workspace tests and desktop/CLI build passed. 2,673 independent successful test executions plus one nested successful execution; 21 ignored; zero failures. Local merge commit `1d15e3aec0cfb4a3aa17cc5c2f18afe8cf4ef25d`, tree `6b453a1092e98cf28d486135b0349260358eee4f`. This is historical evidence, not a test of R76. |
| R58 Windows Qt resize freeze | User reported the reproduced freeze disappeared with the nested Qt native-event pass disabled; this became the default. No claim of a general deadlock proof. |
| R62–R74 Python | 156/156 automated checks passed in the actual Windows application. The synchronous run contains 151 and the separate asynchronous run 5. See below. |
| R75 scene / MotionBlur / Effect API | Implementation and integration test supplied; two facade mock tests reported successful. No real R75 test report available. |
| R76 structured MCP and shared Rust service | Implementation and headless/live tests supplied. Python facade mocks and simulated MCP transport passed during preparation; real R76 desktop/CLI build and MCP reports are pending in the available evidence. R74 passes cannot certify this refactor. |
| Craft-Compositor (`iqch/craft-compositor`) | AC-R210 supplied `Cargo.toml` declares `main` for `composecraft-runtime`, `composition-core` and `composition-engine`. The supplied lock resolves the compositor Git source to **`f43087005dbd2a889a1651f73a36c5c53a2c48c7`**. This is the **snapshot lock SHA**, not verified GitHub HEAD or a tested latest update. Recheck the lock after dependency refresh. |
| ComposeCraft editor | Optional external graph editor, not a library source/version constraint. Its current installed source or release and compatibility with the embedded runtime were not verified in this snapshot. Historical R12.62 notes remain dated evidence only. |
| Console, dialogs, PySide | User exercised the editor; modal handling improved in user testing. Full manual matrix (shortcuts, profile, ANSI, docking, external windows) not recorded. General native floating-window/main-menu order remains unresolved; console follows the Timeline docking policy. |
| Compositing and OpenFX | Context dictionary persistence and validation are covered by R74, not pixel results. End-to-end binding/AnimCurve, external-editor exchange, export, fractional timing, blur and plugin-specific image tests remain separate tasks. |
| R174 LayerRig IK and R177 joint/effectors | Continuity-aware IK, joint-owned rotation, generated `Effectors` layer and editor-only output filtering are candidate source changes. Added regression tests are **not** passing-test evidence until run in a current Windows build. Verify branching, pins, T-pose, Timeline pose keys, external MovieClip binding, output/FX/MB/sound exclusion; joint-angle editing in Motion Editor remains pending. See [LayerRig documentation](layer-rig-joint-effectors.md). |
| R186 nested FX and Scene Extension | Source-level implementation; the supplied R205 tree contains these features, and R206 optimizes source/FX composition. Windows compile, GPU/WGSL acceptance, saved-project reload and pixel parity for the final R210 runtime remain unverified. [Verification steps](scene-extension.md#verification-checklist-pending-on-windows). |
| AC-R201–R207 linked MovieClip, layer cache and Hydra presentation | Dated source fragments, R205 tree and R206/R207 deltas identify implementation and regression tests. No current Windows execution report, cache benchmark, complete ghost-free drag or Break Apart acceptance report was supplied. [Stage review](developer-handoff-r211.md#linked-scene-and-stage-rendering). |
| AC-R208–R210 Reference Editor and creation | Code adds list-based Reference Editor, immediate `reference.add`, default scenes and window bounds; R210 includes layout regressions in source. Windows compile, auto-create/selection, unload/reload/delete, and repeated-frame UI size checks remain pending. [Workflow](references-editor.md). |
| Direct GUI MCP (R116+ source contract) | [Direct Streamable HTTP endpoint](../control-protocol.md) is the current app-to-app design. The existing `--mode live --bridge` runner calls an older CLI path, not a direct HTTP test. No current authenticated direct-endpoint live report is included in this audit. |
| Other platforms | No complete current Linux, macOS or WASM verification available. |

### R74 in-application regression — 30 November 2026

| Suite | Passed | Scope |
|---|---:|---|
| Upper API (R62) | 56/56 | Documents, templates, scenes, references, tree, UI/menu, legacy compatibility |
| Lower API (R71) | 30/30 | Keys, nested objects, properties, inactive documents, history, persistence, stale and reference guards |
| Extended R74 | 64/64 | Save As safety, metadata, run_steps, validation, locks, MB, symbols/tween, typed per-instance FX Context |
| Session cleanup | 1/1 | Original tabs unchanged, no retained test tabs |
| Async | 5/5 | Cooperative coroutine, execute_async, queued callbacks |
| **Total** | **156/156** | **PASSED** |

The standalone extended report is identical to the nested report and is not counted twice. The aggregate and async JSON summaries record PASSED. Diagnostic source files are local evidence, not public attachments; raw logs and fixture paths should be redacted before sharing. Labels identify test suites rather than a full source provenance record.

## AC-R210 acceptance matrix (pending on the target Windows workstation)

| Area | Minimum acceptance | Source evidence | Current outcome |
|---|---|---|---|
| References UI | File → Create Reference… immediately creates and selects; Import scenes on by default; per-row unload/reload/delete and confirmation; full paths preserved; layout stays bounded after repeated egui frames | R208–R210 source deltas and progress fragments | **NOT RUN** for this handoff |
| Linked scene MovieClip | Hit painted shapes on lower and upper source layers, select the **host instance**, transform within full source Stage bounds; saved link survives reopen | R204–R206 source tests | **NOT RUN** |
| Native source composition | Compare local source Stage with linked MovieClip at native resolution, including NURBS, built-in and ComposeCraft FX; multiple instances and frame offsets | R186, R206 source paths | **NOT RUN** |
| Independent cache | Moving one instance must not trigger unrelated expensive layer/FX recalculations; invalidate only changed sources; verify pixel identity across cached and uncached renders | R206 source caches/parallel preparation | **NOT RUN**; no benchmark |
| Hydra Stage | Exactly one image during drag; no old-position ghost, blank scenery or release blink; correct alpha; deselected refresh; resolved Break Apart produces a real Library bitmap | R201, R203, R206, R207 source deltas | **NOT RUN** |
| Extended Scene | Inherited layer order, local overlays, view/MB/FX overrides, read-only source, round-trip version 10, correct missing-source recovery | R186 source | **NOT RUN** |
| Animation and APIs | Native NURBS CV frame keys, LayerRig/IK/effector targets, Undo, Python console, MCP direct endpoint, exports | source plus dated historical test reports | **NOT RUN** for R210 |
| Portability | Windows with/without Python; Linux/macOS and optional Hydra absent; docs and test commands | manifests and engineering notes | **NOT RUN** |

**Do not conflate:** source regression *test code exists* ≠ compiled suite passed ≠ Windows GUI accepted ≠ upstream maintainer approved. The R74 156/156 result applies to its historical application build, not AC-R210.

## Reproduce on the current candidate

Before validating the **AC-R210 runtime** (or the documentation-only AC-R211 tree), record `REVISION`, the source Git commit or archive manifest, `Cargo.lock` compositor/craft-nurbs SHA and the resulting EXE hash. Refresh dependencies from GitHub `main` **only if the intention is to test the latest dependencies**; for reproducibility, build the current lock explicitly. The supplied R205 snapshot **does contain** `scripts/tests` and `scripts/build/update-craft-compositor.ps1`, but not the separately maintained Windows desktop `scripts/build/build.cmd`. Check whether your local working copy supplies that launcher. Use the packaged Cargo commands otherwise. Do not assume a newer upstream library commit is compatible until compiled and tested.

1. Run `scripts/build/update-craft-compositor.ps1` to refresh the GitHub `main` dependency and inspect the lockfile; then build the desktop with your local `scripts/build/build.cmd`, if installed. The locally maintained desktop build script is absent from the R172 source ZIP; if unavailable, use the cross-platform Cargo commands in [build instructions](cross-platform-build.md). See [workflow](gui-and-workflow.md#build-time-and-release-workflow).
2. Build the current CLI separately:

   ```bat
   cargo build --release --locked -p anicraft-cli --jobs 4 --target-dir target\_cargo_cache
   ```

3. Run `scripts/tests/regression/run_python_api_regression.py`, `scripts/tests/python_effects_api.py` and `scripts/tests/regression/python_async_api.py` separately inside the new desktop console. Close modal dialogs and external FX editors first. Use the actual script path or load via the console; run the complete script, not just a selection. These tests create their own fixtures and do not modify original documents; failed test tabs can remain for diagnosis. Recent files and playback state can change.
4. With a terminal Python (not the embedded console), run the headless MCP suite:

   ```bat
   python scripts\tests\mcp_regression\run_mcp_regression.py --mode headless
   ```

   **Important transport difference:** the runner in this snapshot still implements `--mode live --bridge`, which launches an `anicraft-cli --bridge` relay. That is a **legacy transport test**, not acceptance of the current direct GUI HTTP MCP server. Run it only to diagnose the historical CLI bridge path. For the current GUI, start with `--control 9878` or `ANICRAFT_CONTROL_PORT=9878`, then test a real authenticated Streamable HTTP `initialize`, `tools/list` and a read/write tool call at `/mcp` using the private token from the local control file and the root-policy contract in [control-protocol.md](../control-protocol.md). Also test bad token, wrong Origin, invalid file roots, restart and port-in-use cases. Do not commit, publish or log the control token. This direct-server acceptance script is **not part of this documentation patch**. An absent WGSL catalog should be reported as SKIP, not success.
5. Collect test reports, screenshots and EXE hashes under the local support/reports directory chosen for the run. Keep headless, **direct HTTP live**, legacy bridge, Python, FX and async evidence separate. Mark unavailable tests as **NOT RUN**, never PASS. Do not publish control tokens, personal paths or unredacted reports. No Git operation is required for testing.

Additional focused Rust tests (after dependencies are resolved):

```sh
cargo test --locked -p anicraft-cli --lib --jobs 8 addressed_objects_share_revision_and_engine_undo
cargo test --locked -p anicraft --features python --jobs 8 addressed_edits_restore_active_tab_and_stale_handles_fail
```

See [embedded compositor verification](composecraft-context.md#integration--verification) for targeted Context tests, and [Python console](python-embedding.md#python-console-script-editor) for manual acceptance. The supplied `scripts/tests/regression/README.md` also lists interactive compositor and console cases.

## Upstream discussion versus release acceptance

There is sufficient evidence to start an engineering discussion now. This is not a request to accept every change or a claim of production certification. The maintainers' chosen target revision, contribution boundaries, dependency/licensing policy, compatibility requirements and review process should guide preparation of an actual contribution. Before releasing a concrete new binary, record its source and dependency lock, complete appropriate workspace and targeted tests, and repeat affected integration checks. Do not reuse historical test counts as evidence for untested code. Do not publish or push without explicit authorization.

## AC-R276 documentation review (2026-12-18)

Current source inventory: supplied AC-R261 plus AC-R262–R275. Documentation only; no Cargo build, tests, GUI acceptance, performance measurements or upstream HEAD comparison performed. Earlier acceptance records remain historical. See [current handoff](developer-handoff-r276.md).
