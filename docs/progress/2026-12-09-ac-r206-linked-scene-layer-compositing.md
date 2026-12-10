# AniCraft R206 — linked scene, independent layer cache, Hydra Stage

**Base:** AC-R205 / Craft-Compositor Core R64.  **Revision:** AC-R206.

## Changes

- Source MovieClip frames are rendered into a single private native-resolution bitmap, indexed by immutable source document identity, scene/frame and live linked Hydra image generations. Their host transform no longer invalidates source rendering or source FX; sibling instances can share the same decoded pixels.
- A linked MovieClip is not intrinsically a host ComposeCraft FX job. Ordinary linked clips use regular parallel tiled host rendering, instead of forcing serial, full-stage fixed-resolution FX composition on every host edit.
- Flat ordinary layers without FX can reuse their completed CPU tile surfaces independently across edits to other layers. In the FX path, normal and armature layers reuse isolated surfaces, including pure built-in effects, by evaluated artwork, view and FX settings. External/stateful ComposeCraft FX remain live.
- Independent layer surfaces are prepared concurrently in bounded Rayon groups (up to four; controlled by 128 MiB prepared-surface budget), then composited strictly bottom-to-top. Group and mask semantics retain the prior safe pathways.
- Linked-scene selection now considers painted geometry on all source layers, and maps that hit to the local MovieClip instance. Its transform bounds continue to use the full source Stage rectangle.
- Hydra drag preserves a complete old stage tile when its clean underlay is unavailable rather than deleting everything behind its old bounds. The fast USD alpha image continues to follow the pointer; the clean underlay replaces stale pixels as soon as it is available. The source's hidden private bitmap is not added to the Library until Break Apart.
- Move and Transform no longer draw temporary path outlines while their new stage tiles are pending. Break Apart can bake private Hydra bitmap content from both local and transient resolved definitions into an ordinary bitmap shape and real Library bitmap.
- Tests added/extended for source-image cache reuse across host transform, FX layer cache independence, parallel flat-layer alpha order, upper/lower linked-scene hit, ordinary linked-tile scheduling and resolved Hydra Break Apart.

## Scope and caveats

- No saved .anicraft schema change and no automatic conversion of existing assets.
- The no-FX independent-layer optimization is restricted to flat, mask/group-free CPU compositions up to 2.5 million pixels; complex groups and dynamic ComposeCraft effects retain correctness-first paths. GPU rendering retains its existing Stage tile cache.
- While the clean USD underlay is being computed, a former USD position may briefly remain visible as a stale old tile, but scenery is no longer blanked. Eliminating even this transient overlap would require atomic front/back composite presentation.
- Workspace had no Rust/Cargo toolchain. Rust compilation, tests and Windows manual interaction have **not** been run. Structural delimiters and delta archive integrity were checked. Validate with local Cargo before publication.
