# Integration checklist — external references + sequence editor (2026-11-19)

**Source baseline**: `ac.030.zip`, AniCraft 0.3.0, shared November 16, 2026.
**Build status**: NOT COMPILED in the artifact environment (Rust/Cargo unavailable).
**Scope**: initial end-to-end scene montage with CPU preview; external symbol libraries as reference declarations only.

## Install

Keep your existing local source branch as-is and create a separate feature branch before applying:

```bat
git switch -c feature/references-sequence
```

Extract the companion `anicraft_references_sequence_*.zip` into the AniCraft checkout root,
retaining paths, replacing the listed existing files. All modified Rust files are supplied
**complete**, not as diffs. This bundle does not modify `crates/doc/src/eval.rs`, which may
contain a separate layer-boundary fix from the earlier AniCraft development session.

Run:

```bat
cargo test -p anicraft-doc references::
cargo test -p anicraft-engine cmds_references::
cargo test -p anicraft-engine sequence_eval::
scripts\build\build.cmd
```

Start AniCraft and choose **Window → Sequence Editor**. Use the Add Local Scene menu first,
then link another document under an External Scenes namespace and add it by its scene name.
Test two tracks overlapping, speed `-1`, trim in/out, empty-source warnings and Refresh Sources.

## Files included

- `crates/doc/src/references.rs`: reference declarations and clip/sequence time math
- `crates/doc/src/lib.rs`: persistent `references`/`sequence` fields, compatibility defaults,
  equality and clip-ID sanitation
- `crates/doc/src/sample.rs`: updated full struct constructors
- `crates/engine/src/cmds_references.rs`: undoable engine commands + tests
- `crates/engine/src/sequence_eval.rs`: source cache, scene rendering and blending + tests
- `crates/engine/src/lib.rs`: command and rendering module registration
- `crates/engine/src/cmds_plugin.rs`: namespace policy
- `crates/engine/src/history.rs`: undo memory accounting and constructor
- `src/sequence_editor.rs`: separate editor window, inspector, timeline and CPU preview
- `src/app.rs`, `src/main.rs`, `src/menus.rs`: window integration
- `docs/iqch`: implementation notes and this checklist

## Boundaries

No existing files were modified in the user's checkout or published to GitHub. This is a
candidate source replacement set. It is **not** a verified Release build. The symbol
library declarations do not yet supply placeable external symbols; complete cross-document
symbol binding and source-ID preservation still require implementation. Standard playback,
NLE audio and export integration are not included in this first slice.

Do not merge into `main` without a green build and verification against the latest checkout.
