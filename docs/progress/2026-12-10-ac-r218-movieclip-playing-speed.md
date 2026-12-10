# AC-R218 — MovieClip playback properties

## Reproduction and cause

The Properties panel displayed `Playing Speed` for linked-scene MovieClips because `Document::symbol` resolves both authored library definitions and `resolved_symbols`. The registered `element.set_movieclip_timing` command, however, checked only `doc.library`. For proxies created by `reference.scene_place` this set is empty; the command returned `select a MovieClip instance` and the panel reverted to the old value.

The armature Properties branch exited before showing MovieClip timing, and the command's `selected_elements_mut` path was not suited to applying per-instance attributes across all armature poses.

## Change

- In `crates/engine/src/cmds_draw.rs`, include resolved symbols in the allowed MovieClip ID set, and use `selected_props_mut` for per-instance timing on armatures.
- In `src/panels.rs`, extract common `movieclip_clock_rows`, shown for local, linked, and armature MovieClip instances.
- Continue to serialize `playing_speed`, `in_time`, `out_time` only on the host instance. Do not modify source symbols or invent an alternative clock for MovieClips created from a scene.

## Regression coverage / pending verification

- Local MovieClip speed changes by registered command and affects time sampling.
- Linked scene proxy (present in `resolved_symbols`, absent from `doc.library`) can be edited, persists its speed to the host document, and does not copy the referenced symbol into the local library.
- MovieClip on an armature uses per-instance property editing.
- On Windows, verify Properties typed/drag edits at speed ×0.5, ×2 and negative; regular MovieClip, linked scene MovieClip, and armature MovieClip. Check Save → Reopen, Timeline playback, and undo/redo. `Puppet` remains fixed at its authored phase.

**Build status:** changed source inspected and zipped; no Rust/Cargo or interactive Windows GUI build in this environment.
