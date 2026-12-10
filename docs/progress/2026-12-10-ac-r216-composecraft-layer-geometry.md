# AniCraft AC-R216 — layer-scoped ComposeCraft FX and scene-qualified points

## Reported issue

In an inherited/extended scene, a ComposeCraft effect on an empty layer received the raster of unrelated layers (whole-scene image). A context selector `{"geometry:points":["OBJ.emitter"]}` did not appear as a typed point in the ComposeCraft inspector.

## Source changes

1. `src/composecraft_fx.rs`: apply source isolation to the evaluated scene's `resolved_timeline` when present rather than only the authored `timeline`. Truncate the target FX stack before the currently evaluated ComposeCraft effect. Keep ancestor/descendant masks; hide unrelated layers.
2. `crates/doc/src/geometry_context.rs`: add explicit-scene context evaluation. The long-form selector `Layer.MovieClip` resolves from that layer at the selected frame. Duplicate layer IDs across referenced scenes no longer choose the first unrelated timeline.
3. `crates/render/src/lib.rs`: evaluate a ComposeCraft FX even when there is no source geometry, so generators on empty layers are not skipped; use the selected scene for context resolution in Stage FX.
4. ComposeCraft CC-R145 complements this by showing live, typed Point channels in DataFilter with cache invalidation and missing-name diagnostics.

## Verification and compatibility

Test sources cover empty inherited layers, sibling visibility, context resolution in two extended scenes, and generator execution on a transparent input. The `.anicraft` file format and JSON context selector syntax are unchanged. These source tests have not been executed with Cargo or Windows GUI. Apply over AC-R215. Pair with CC-R145 over CC-R144. CORE-R72 is unchanged.
