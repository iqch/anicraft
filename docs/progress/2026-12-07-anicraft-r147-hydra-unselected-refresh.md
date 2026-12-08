# AC-R147 — USD/Hydra background refresh independent of selection

## Cause

The USD scheduler in `src/usd_hydra.rs` called `selected(app)` to discover the only cache candidate and required the same selection when submitting the debounced job. A USD symbol stopped receiving frame-driven renders on deselection, even though its animated `UsdHydra::spec_at(frame)` had changed.

## Changes

- Discover USD symbols referenced by visible layers in the current scene, recursively through nested symbols/groups with a depth/work limit.
- Schedule refreshes independently of the USD dock and selection. Prioritize selected objects initially but rotate across all visible symbols to avoid starvation.
- Use one existing Hydra worker, one pending job and one embedded bitmap per USD symbol; no new Library bitmaps or Undo entries.
- Identify requests by stable document ID, scene, frame, symbol and spec signature, rather than invalidating a valid result on an unrelated document-state change.
- Debounce when editing paused. During playback, sample up to approximately four requests/second and accept a completed sampled frame only when the corresponding USD settings are still valid. Playback previews may lag; this is not an offline frame-accurate export implementation.
- Reject outdated documents/scenes/specs; do not overwrite the selected object's inspection data with results for another USD.
- Extend `usd.cache` to accept optional `at` (frame number) for internally sampled playback frames, keeping its trusted-desktop-only access policy and signature verification.
- Cancel suppresses an automatic immediate retry of the same render.

## Checks

Added regression tests in USD Hydra frontend for unselected/multiple USD instances, and in `cmds_usd_hydra.rs` for a sampled frame installed after the playhead advances while preserving the private cache. Archive integrity and static cross-reference checks are completed. Rust/Cargo compilation and test execution are not available in this environment.

## Known limits

Rendering remains asynchronous and bounded by Hydra latency. Multiple visible USD definitions are processed in rotation, not all in parallel. This does not add frame-exact animation export. USD resources not instantiated on visible active-scene layers are not background-rendered.
