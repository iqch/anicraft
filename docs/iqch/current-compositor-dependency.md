# AniCraft — current shared compositor dependency policy

**Reviewed for the AC-R211 documentation handoff (2026-12-10; AC-R210 runtime source).** This is a source/build contract, not a claim that current GitHub HEAD has been fetched or tested in this environment.

## Authority and version selection

- **Craft-Compositor is a library repository:** `https://github.com/iqch/craft-compositor`, branch **`main`**. The native AniCraft dependencies `composecraft-runtime`, `composition-core` and `composition-engine` all resolve from that Git repository through workspace `Cargo.toml` declarations. The external **ComposeCraft** editor is a *separate application*, launched only for interactive graph editing (`COMPOSECRAFT_EDITOR_EXE`); its application release number is **not** a native library version or build prerequisite.
- Do **not** require CORE-Rxx, ComposeCraft Rxx, sibling `../composecraft` checkouts, path overrides, `bind-consumers.py` or hardcoded historical Git commits as the current build baseline. Old references in `CHANGELOG.md`, `docs/integration/` and dated engineering notes explain earlier implementations only.
- The build must use the **newest available commit on `craft-compositor/main` at dependency-refresh time**. Cargo's Git `branch = "main"` declaration does **not** move an already resolved `Cargo.lock`: run the refresh step before a build that is intended to use the newest upstream commit. `cargo build --locked` and `build.cmd resume` intentionally keep a previously recorded lock; they are reproducible builds, not dependency updates.
- Keep `Cargo.lock` checked in for reproducible application builds. Do **not** manually fabricate or erase a SHA. Every package fetched from this Git repository must resolve to the **same** commit in the lockfile. Record that SHA with a real verification report. If upstream HEAD cannot be reached, do **not** claim a new/updated dependency; either build the locked checkout explicitly as such or stop the update.
- A *newer* commit is not automatically *compatible*. Compilation, tests, runtime and external-editor exchange need verification. This document does not change the external editor protocol or the `frame`/`time` contract (`frame` is integral local scene frame; `time` is its fractional frame coordinate, **not seconds**).

## Windows: refresh from anywhere

Run `scripts/build/update-craft-compositor.ps1` (it finds the AniCraft root relative to its own path); no working directory argument is required:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build\update-craft-compositor.ps1
```

The path in this example is relative only for **launching** the file; the script itself changes to the correct repository root. It checks GitHub `main`, refreshes the three Cargo packages and verifies that all `craft-compositor` Git sources in the resulting `Cargo.lock` agree. It does **not** build, publish, delete outputs, commit or push.

Equivalent manual commands from the repository root on any supported platform:

```sh
cargo update -p composecraft-runtime -p composition-core -p composition-engine
cargo build --release --locked -p anicraft -p anicraft-cli
```

The second command does not silently update the lock. The lockfile must be reviewed before any commit, and the native render integration re-tested against the resolved library revision.

## Snapshot dependency evidence (not a live update)

- In the supplied **AC-R210** tree, `Cargo.toml` selects `iqch/craft-compositor` `main` for `composecraft-runtime`, `composition-core` and `composition-engine`. The corresponding Git-source entries in `Cargo.lock` resolve to **`f43087005dbd2a889a1651f73a36c5c53a2c48c7`**. This is the archive's **locked** commit, not an independently checked latest HEAD.
- Rebuilding with `--locked` uses that snapshot SHA. Refreshing to newer Craft Compositor `main` alters the tested combination and requires a fresh engine/API/FX/Stage verification run; do not silently describe it as the AC-R210 lock.

## Historical evidence vs. current checkout

- R172 archive declarations: the three direct packages use `git = "https://github.com/iqch/craft-compositor", branch = "main"`.
- R172 archive lockfile: all three are resolved to `ba3a5b6b340f488b5bcfcb900e0dc9748c265e42`. **This is a snapshot SHA, not a requested pin or verified GitHub HEAD.**
- Historical CORE-R18/CORE-R22 and ComposeCraft R12.x references remain readable as implementation and test provenance. They must not be reused as "currently required" versions.
- The upstream `AGENTS.md` favors Git sources from `storytold` and a shared `craft-libs` rev; the `iqch` fork's actual manifests depart from that policy. This needs explicit upstream review rather than a fictitious claim that the manifest satisfies the upstream rule.
