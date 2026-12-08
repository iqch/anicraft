# AniCraft R133 — Native curves forwarded into ComposeCraft FX

- The FX source for a layer includes automatically sampled, visible Native NURBS objects owned by that layer, plus explicitly routed external curves, without duplicate IDs.
- Root CurveFile names are taken from AniCraft native object names so external filter checkboxes have a stable user-facing identity.
- The editor handoff sends the frame's native CurveFile list as an ephemeral `curves.json` file alongside the PNG and RGBA32F source. These transient bytes are not embedded in the persistent FX script.
- The embedded render forwards the typed native.curves channel while maintaining the existing raster source boundary.
- Raster snapshots for editor preview are captured from the effect-free source copy, while curve routing snapshots are taken from the original document at the correct local frame.

Static/source checks only. Requires Craft Compositor CORE R29 for new RasterMix graphs and ComposeCraft R111 for checkbox UI and CurveSelect.
