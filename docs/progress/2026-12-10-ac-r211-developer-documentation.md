# AC-R211 — developer documentation and upstream proposal audit

Date: 2026-12-10 (Europe/Chisinau).  
Runtime source reviewed: **AC-R210** (full R205 snapshot, sequential R206–R210 root-relative deltas).  
Changes: documentation and root `REVISION` only. **No Rust logic changes.**

## Scope

- Correct the top-level [UPSTREAM_PROPOSAL.md](../../UPSTREAM_PROPOSAL.md) and fork [README.md](../../README.md) to report current source through R210, distinguish historical tested baselines from new candidates, and describe R204–R210 linked scenes, independent FX/layer caching, Hydra drag and Reference Editor.
- Replace stale Reference Manager / Refresh All workflow instructions with Reference Editor's immediate create/select, default scene import, row actions and bounded window behavior.
- Expand [USD/Hydra](../usd-hydra-object.md) and [scene extension](../iqch/scene-extension.md) explanations without changing their document-format contracts.
- Correct the [engineering index](../iqch/README.md), [verification checklist](../iqch/verification.md), [compositor dependency snapshot](../iqch/current-compositor-dependency.md), [linked symbols](../iqch/referenced-symbols.md) and historical [Agent API](../iqch/agent-object-api.md) transport note.
- Add [developer handoff](../iqch/developer-handoff-r211.md) with architecture, review slices, acceptance matrix and explicit known gaps. Summarize R201–R210 in the root changelog without altering older dated progress fragments.

## Evidence rules

- Historical Windows baseline and R74 Python tests are preserved **as historical**; they do not certify the R210 implementation.
- AC-R210 supplied `Cargo.lock` resolves Craft Compositor Git sources to `f43087005dbd2a889a1651f73a36c5c53a2c48c7`. This is a source-snapshot SHA, **not** verified live `main`.
- `scripts/tests/mcp_regression/run_mcp_regression.py --mode live --bridge` is a legacy bridge test. The current GUI server uses direct MCP Streamable HTTP and requires a separate acceptance test.
- R201–R210 source fragments include unrun Rust regression tests and GUI candidates. No compilation or benchmark is claimed for AC-R211.

## Required follow-up before public release

Compile the source on Windows, exercise complete reference create/select/reload/delete workflow, link/FX/Hydra Stage parity and source cache invalidation, rerun API/regression tests with the current dependency lock, and verify direct GUI MCP. Capture binary and source SHA, outputs, test outcomes and platform/toolchain. Obtain explicit authorization before publishing or creating upstream PRs.
