# Verification status and upstream review checklist

**Updated:** 2026-11-30. **Source candidate:** AC-R76; R77 changes documentation only. This page separates source implementation, reported execution and remaining acceptance tasks. The actual checkout, Cargo.lock and executable used for any new run should be recorded with its report.

## Evidence to date

| Scope | Status and evidence |
|---|---|
| Merged AniCraft 0.3.0 baseline (R55B/R56) | Windows release workspace tests and desktop/CLI build passed. 2,673 independent successful test executions plus one nested successful execution; 21 ignored; zero failures. Local merge commit `1d15e3aec0cfb4a3aa17cc5c2f18afe8cf4ef25d`, tree `6b453a1092e98cf28d486135b0349260358eee4f`. This is historical evidence, not a test of R76. |
| R58 Windows Qt resize freeze | User reported the reproduced freeze disappeared with the nested Qt native-event pass disabled; this became the default. No claim of a general deadlock proof. |
| R62–R74 Python | 156/156 automated checks passed in the actual Windows application. The synchronous run contains 151 and the separate asynchronous run 5. See below. |
| R75 scene / MotionBlur / Effect API | Implementation and integration test supplied; two facade mock tests reported successful. No real R75 test report available. |
| R76 structured MCP and shared Rust service | Implementation and headless/live tests supplied. Python facade mocks and simulated MCP transport passed during preparation; real R76 desktop/CLI build and MCP reports are pending in the available evidence. R74 passes cannot certify this refactor. |
| Craft Compositor | CORE-R20 reported built and tested successfully by the user after OFX fixture synchronization. CORE-R22 is the current required timing/binding contract; no complete CORE-R22 pipeline report available here. |
| ComposeCraft | R12.62 is the latest supplied editor candidate. No complete build/GUI report for that candidate available here. |
| Console, dialogs, PySide | User exercised the editor; modal handling improved in user testing. Full manual matrix (shortcuts, profile, ANSI, docking, external windows) not recorded. General native floating-window/main-menu order remains unresolved; console follows the Timeline docking policy. |
| Compositing and OpenFX | Context dictionary persistence and validation are covered by R74, not pixel results. End-to-end binding/AnimCurve, external-editor exchange, export, fractional timing, blur and plugin-specific image tests remain separate tasks. |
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

## Reproduce on the current candidate

Use the separately supplied R76 regression package if the scripts are not already installed. The instructions below are for a Windows checkout, using its own configured Python 3.14 installation. Run from the repository root unless executing inside the embedded console.

1. Resolve the library dependency to CORE-R22 or a verified compatible successor. Build desktop with `scripts/build/build.cmd`; if an older build is awaiting publication, finish that publication and run a fresh build. The normal desktop script does not build CLI. See [build workflow](gui-and-workflow.md#build-time-and-release-workflow).
2. Build the current CLI separately:

   ```bat
   cargo build --release --locked -p anicraft-cli --jobs 4 --target-dir target\_cargo_cache
   ```

3. Run `scripts/tests/regression/run_python_api_regression.py`, `scripts/tests/python_effects_api.py` and `scripts/tests/regression/python_async_api.py` separately inside the new desktop console. Close modal dialogs and external FX editors first. Use the actual script path or load via the console; run the complete script, not just a selection. These tests create their own fixtures and do not modify original documents; failed test tabs can remain for diagnosis. Recent files and playback state can change.
4. With a terminal Python (not the embedded console), run the headless MCP suite:

   ```bat
   python scripts\tests\mcp_regression\run_mcp_regression.py --mode headless
   ```

   Then start the current desktop with `--control 9878` or `ANICRAFT_CONTROL_PORT=9878`. Open a saved test document, close modals/FX editors, stop playback and avoid editing during the test. Use the configured authenticated bridge:

   ```bat
   python scripts\tests\mcp_regression\run_mcp_regression.py --mode live --bridge 9878
   ```

   Use `--cli` if the executable is in a different location. The scripts test actual MCP stdio, not the Python facade. They do not retry timed-out writes. An absent WGSL catalog is reported as SKIP rather than a successful parameter test. See the supplied `scripts/tests/mcp_regression/README.md` for details.
5. Collect `RESULT_ZIP` reports in `scripts/build/reports`. Keep headless, live, Python aggregate, effects and async results separate. Do not publish control tokens or unredacted reports. No Git operation is required for these tests.

Additional focused Rust tests (after dependencies are resolved):

```sh
cargo test --locked -p anicraft-cli --lib --jobs 8 addressed_objects_share_revision_and_engine_undo
cargo test --locked -p anicraft --features python --jobs 8 addressed_edits_restore_active_tab_and_stale_handles_fail
```

See [embedded compositor verification](composecraft-context.md#integration--verification) for targeted Context tests, and [Python console](python-embedding.md#python-console-script-editor) for manual acceptance. The supplied `scripts/tests/regression/README.md` also lists interactive compositor and console cases.

## Upstream discussion versus release acceptance

There is sufficient evidence to start an engineering discussion now. This is not a request to accept every change or a claim of production certification. The maintainers' chosen target revision, contribution boundaries, dependency/licensing policy, compatibility requirements and review process should guide preparation of an actual contribution. Before releasing a concrete new binary, record its source and dependency lock, complete appropriate workspace and targeted tests, and repeat affected integration checks. Do not reuse historical test counts as evidence for untested code. Do not publish or push without explicit authorization.
