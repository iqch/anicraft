# AC-R203 — USD Stage drag without stale image or release blink

During a USD symbol move, the GPU preview was drawn on top of an old, complete composited Stage frame, leaving an image at the starting position. On mouse-up, the GPU preview was removed immediately, before replacement tiles completed.

The Stage now keeps an immutable, render-only version of the current scene omitting only the moved instance. Its GPU-tiled backdrop is warmed when a Hydra instance is selected, and the original USD image is drawn once at its current transform during dragging. Old composite tiles intersecting the starting USD image are not used as placeholders. After mouse-up, the backdrop and GPU image remain visible until all new tiles are ready; presentation switches atomically.

No bitmap is written to the AniCraft Library, and no new Hydra render is requested solely for a stage transform.

Regression test verifies that the temporary underlay removes only the selected element from local and resolved inherited timelines, leaves source document unchanged, and preserves rendered pixels of other artwork.

Validation: checked source structure, patch scope and packaging. Rust/Cargo not available in the current environment; build and Windows GUI behaviour remain unverified.
