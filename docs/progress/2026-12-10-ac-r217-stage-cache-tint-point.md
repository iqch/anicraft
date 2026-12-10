# AC-R217 — Stage image caching and MovieClip Tint point transport

## Cache

The Stage RenderService already cached immutable image tiles. This change:

* shows a dark-green marker for a timeline frame only if all registered keys for that frame are still in its current cache set;
* adds a Stage Rendering memory-budget preference (128–4096 MiB, default 768 MiB, clamped by platform constraints);
* detects only conservative full-scene static holds for aliasing tile keys across frames, without equating one held layer to a frozen full composition;
* evicts ordinary transient frame images before reusable held images when over budget.

No extra redundant bitmap is allocated for a hold alias. FX, cameras, moving symbols, motion blur and other temporal features disqualify the full-scene hold shortcut. Changing the document revision or view invalidates stale keys.

## Named points with Tint

The same named MovieClip instance selected through `geometry:points` has its pose and Tint sampled at the same timeline frame. If the instance has `ColorEffect::Tint`, AniCraft emits `[x, y, r, g, b, amount]` in the runtime context (unit-range channels). Otherwise it emits legacy `[x, y]`. The amount is **the point's alpha**, not a duplicate optical opacity transform on the artwork. `geometry:frames` is unchanged.

Craft Compositor CORE-R73 extends ExternalSource context parsing to map six components to `Channel::PointRgba` and two components to `Channel::Point`, preserving the `points.NAME` and `NAME` aliases. Particle Emit already supports `PointRgba` as the source for inherited birth colour. Install/publish CORE-R73 and update AniCraft/ComposeCraft's common dependency before testing the coloured point end-to-end.

## Verification still needed

Run Cargo tests and GUI smoke tests in Windows. Confirm cache-marker eviction, stale clearing after edits, source reuse for static holds but not moving layers, and a tinted `OBJ.emitter` reaching Particle Emit with matching RGBA. Rust/Cargo was unavailable in the artifact-producing environment.
