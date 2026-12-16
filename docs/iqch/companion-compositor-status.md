# Companion compositor stack — source status, 2026-12-15

The separate Craft Compositor and ComposeCraft projects are not included in the AC-R220 patch. Reviewed source history: CORE-R75 through R84 and CC-R147 through R155. These numbers describe supplied source candidates, not installed AniCraft dependency versions. Refer to the actual `Cargo.lock` and rebuild with the selected compatible commit when integrating.

| Workstream | Source behavior and limits |
|---|---|
| Particle rendering | Velocity stroke width via Size Scale, length via Velocity stroke scale, center position 0–1 and asymmetric alpha falloff (0 linear to ends, 1 constant); antialiased coverage. Angles displayed in degrees. |
| Spatial metadata | Transform/Pan attach composed matrices to selected channels/objects rather than immediately resampling; FourPoints supplies a projective mapping. Three affine anchors and Rotate/Scale pivots support translation, rotation, scaling and shear. |
| Particle Modify | Raster sampling by particle location; selected position, velocity, acceleration, RGBA, mass, size or lifetime; activate and arithmetic operation. Force / mass affects acceleration, direct acceleration independent. |
| Deferred rendering | Hybrid backwards coordinate evaluation shared by Viewer/Writer; supported transforms, color operations, Merge, Solid, Blur; direct affine PolyCurve path with constant background and stable raster tiles elsewhere. OpenFX and unsupported operations still materialize. Container flattening is partial; temporal history remains conservative. |
| GUI | Compact Controls, collapsed Bindings, pinned panels, cancel node wiring by Escape, stop playback from the frame indicator, Viewer Full/1/2/1/4 with Ctrl+1/2/3, working In/Out frame range, node diagnostics including deferred stages. |
| Build/publish | Staged publishing and explicit failure for locked binaries, actual CMD error propagation; scripts are separately deployed and require Windows acceptance. |

Viewer reduction presently reduces the display texture, not graph computation. Complete deferred rendering for all nodes, correct ROI and transform propagation in every mixed path, per-job diagnostics isolation and measured speedups are still open. The R83 Windows log passed workspace check, 26 OFX, 52 runtime, 113 core, and 71/72 engine tests; the remaining Solid format error was addressed in R84 source. No passing R84 build or CC-R155 UI acceptance is available here. SeExpr is a design discussion only; no dependency has been adopted.
