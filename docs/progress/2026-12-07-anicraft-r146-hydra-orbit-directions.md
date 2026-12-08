# AniCraft AC-R146 — USD Hydra camera controls

Date: 2026-12-07 (Europe/Chisinau)
Baseline: AC-R145.

## Change

- Removed the visible `Inspect` toolbar button from USD Hydra. USD metadata is still fetched automatically upon selecting an USD object; the metadata operation and camera list/prim tree/renderer settings remain supported.
- Inverted user-facing Yaw and Pitch controls consistently, including the single numeric value for each slider. The displayed camera angles are the inverse of the existing Hydra-stored angles. This keeps previously saved scene orientation, USD view animation keys and helper protocol unchanged.
- Aligned preview-orbit pointer drag with the new slider directions: moving right corresponds to the rightward Yaw slider direction; moving up corresponds to the upward Pitch slider direction.
- Did not modify Roll, FOV, Zoom, rendering, USD assets, the document format or keyframe commands.

## Verification

- Static diff review against R145, one test added to `src/usd_hydra.rs` for pointer/slider directions and preserved round-trip value conversion.
- Rust/Cargo and Hydra runtime are not installed here; the compile and GUI behavior require verification in AniCraft.

## Apply

Extract `ac-R146-20261207_0234.zip` onto the AniCraft tree after R145, then run the usual build. Test drag right/left, up/down, both slider tracks and a saved camera keyframe. The image orientation before editing a saved camera must remain unchanged.
