> **Historical AC-FX integration note.** Versioned ComposeCraft requirements below apply only to the named 2026 development patch, **not** to the current AniCraft source. Today the host uses `iqch/craft-compositor/main` and `Cargo.lock`; see [current policy](../iqch/current-compositor-dependency.md).

# AniCraft AC-FX-R06 — identifiable binary and embedded runtime revisions

The AniCraft window title now displays `AC-FX-R06` and the exact source-revision constant compiled into the adjacent ComposeCraft runtime. The Layer FX diagnostic window displays the AniCraft revision, its Copy all report includes the embedded runtime revision, and the application startup journal logs both. These labels make it possible to detect an old AniCraft executable that has not been recompiled after editing `composecraft-runtime`.

This diagnostic change does not alter the script synchronization protocol, Layer FX document persistence, renderer, script API, image buffers, or error/fallback behavior. The separate ComposeCraft editor remains script-only and will not display raster pixels supplied by AniCraft. The AniCraft Stage is the correct place to inspect the processed image.

Apply AniCraft AC-FX-R06 over AC-FX-R05 after ComposeCraft R12.24 is installed. Build AniCraft again, then confirm the title and diagnostics show `AC-FX-R06 / CC-NESTED-CONTAINER-GRAPHS-R12.24`. If the Stage is black even with a simple transparent shape and the default pass-through graph, copy the Stage diagnostics for the same frame and FX; the title identifies the exact executable used for that experiment.

The source and archive are statically checked, but Windows compilation and the resulting GUI have not been executed in this environment.
