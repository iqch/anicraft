# AniCraft AC-R207 — ghost-free Hydra movement

Date: 2026-12-09 21:05:08 +0200 (Europe/Chisinau)
Base: AC-R206, source archive `ac-R206-20261209_2003.zip`.

## Report

When dragging a Hydra symbol with a cached private RGBA image, the old instance
remained visible as a ghost behind the immediate GPU preview. The R206 Stage
explicitly painted an old full-composite tile while waiting for the USD-free
background. That background was not registered as a retained picture set in the
render-service cache; the background worker could therefore discard it as stale.

## Correction

- Retain exactly two render-service picture sets during selection/drag: the
  current Stage and the stable composition without the selected Hydra symbol.
  Update the pair atomically under the existing render-cache mutex.
- Retain the clean background through each new Stage state produced by mouse
  movements. An idle selected Hydra continues to prefetch the stable background.
- At the start of a drag, ask the render cache for the clean tiles and render
  only those still unavailable, once. All subsequent moves reuse those tiles;
  the Hydra image itself remains the existing private GPU texture/mesh.
- Never paint a former Stage tile beneath the moved Hydra preview. On mouse-up,
  keep the clean background and GPU preview until the complete new Stage image
  has arrived, then hand off atomically.
- Preserve other layer contents, FX, alpha and normal Break Apart behavior.
  No document model or bitmap resource changes.

## Scope

- `REVISION`: `AC-R207`.
- `crates/engine/src/render_service.rs`: retained secondary set and cache regression.
- `src/stage.rs`: reusable keyed underlay jobs, background retention, first-gesture
  fallback, no stale-tile painting.
- `docs/progress/2026-12-09-ac-r207-hydra-ghost-free-drag.md`: this progress fragment.

## Checks and limitations

- Verified that the baseline files match the R206 package before editing.
- Checked changed Rust source delimiters and tokenization with Pygments Rust lexer.
- Verified delta ZIP structure and CRC.
- Rust/Cargo not available in this environment; no compilation, live Windows
  Stage drag, GPU behavior, or timing has been validated.
- A very fast first drag before the background prefetch completes can incur one
  synchronous clean-tile render. Subsequent drag frames reuse the finished cache.

## Windows regression scenario

1. Select a Hydra symbol in a scene containing other symbols and effect layers.
2. Drag immediately after selecting it. Verify exactly one visible Hydra image.
3. Move it repeatedly over overlapping geometry, including outside the old
   location; the previous position must contain only the underlying scene.
4. Release the pointer before the final composite finishes; verify no ghost or
   blank scenery, and verify the handoff is seamless.
5. Repeat after changing the Stage zoom, frame, selection and Hydra source.
6. Run the workspace tests (especially `usd_free_backdrop_stays_cached_while_the_moving_stage_state_changes`
   and `usd_underlay_drops_only_the_moved_instance_and_never_edits_the_document`).
