# AniCraft R139 — USD embedded cache, keyed camera/view, revision flag

## Core behavior

- USD Hydra keeps exactly one encoded image under `Symbol.usd.embedded_image`, never in `Document.bitmaps` before Break Apart. On every completed render, this private image is replaced in place with the same ID and a new cache-generation counter.
- `Document::bitmap(id)` resolves the internal image for draw/evaluation, but the Library enumerates only `Document.bitmaps`, so the USD cache never appears as a normal Bitmap item.
- The `usd.cache` command does not generate an Undo step per render; it explicitly invalidates the session display state and marks the document dirty for Save.
- Document sanitization migrates R136–R138 USD bitmap fillings into the owner symbol and removes orphaned legacy `USD render` Library assets. A bitmap also referenced by an ordinary Shape outside the USD symbol remains a normal bitmap.
- Break Apart creates one ordinary Bitmap asset for the selected USD definition at the moment of conversion. If the USD has never been rendered, Break Apart refuses to discard it.
- Library duplicate of a USD symbol carries the USD settings and its private image with a fresh internal image ID, instead of losing USD behavior.

## Camera/view keys

- `usd.key.set` and `usd.key.remove` are engine commands. They store view snapshots indexed by zero-based local scene frames.
- Hydra dock exposes `Set key` / `Remove key` for the active playhead. Editing camera/view controls while keys exist auto-keys the active frame.
- `Yaw`, `Pitch`, `Roll`, `Zoom`, `Distance`, `Target`, `FOV`, and USD `frame` interpolate linearly. The camera name and `frame_scene` selection step at keys.
- When playback is idle and the playhead reaches another keyed state, Hydra schedules a new preview with debounce. Only the latest successfully rendered frame is retained in the USD symbol. Stale/cancelled results are rejected using the frame and document-state check.
- **Limit:** the Hydra external renderer is not wired into the offline frame-by-frame export pipeline. During real-time Timeline playback, cache frames are not rendered at 24fps. The displayed image refreshes on settled playhead positions. Keys are serialized and can be accessed through engine commands, but full per-frame USD animation export is a separate step.

## Revision

- The desktop application displays `AC-R139` when `ANICRAFT_REVISION=ON` (not the legacy `ANICRAFT_SHOW_REVISION`). Its runtime revision remains linked to `composecraft_runtime::SOURCE_REVISION`.

## Verification status

- Added regression cases for single-image replacement, Break Apart, migration of legacy Library assets and camera interpolation/serialization.
- Static source diff and archive checks performed; Cargo/rustc unavailable, so release compilation, Hydra runtime and Rust test execution are **not verified**.
