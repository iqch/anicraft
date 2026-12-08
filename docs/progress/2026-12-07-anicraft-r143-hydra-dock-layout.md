# AniCraft R143 — stable USD Hydra camera dock layout

- Render toolbar now permanently reserves `Cancel` at the end of the existing Render/Reload/Inspect buttons (disabled while idle); the existing camera key diamond is in the same toolbar, not next to Camera.
- Camera chooser, Frame Scene and USD frame are on one compact row. Distance and Camera Center X/Y/Z share the next row.
- A single camera control layout replaces the wide-vs-narrow layout switch at 620 px. The preview is aspect-preserving and capped at 340 UI pixels tall; the three angle sliders share its row, with Yaw/Zoom directly underneath. Very narrow docks stack the sliders below the preview.
- Preview geometry uses configured output dimensions and dock width rather than the freshly rendered texture or the available height, preventing render completion from rescaling the panel.
- Existing USD scene data, Hydra camera semantics, Timeline keys, commands and file format are unchanged.
- `ANICRAFT_REVISION=ON` reports `AC-R143`.
- Regression tests cover preview geometry at different dock widths and raster aspect ratios. Build, GUI testing and Hydra runtime testing have **not** been performed in this environment.
