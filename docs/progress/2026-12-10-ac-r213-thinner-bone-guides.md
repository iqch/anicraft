# AC-R213 — thinner skeleton overlay (corrective follow-up to AC-R212)

The operator corrected the intended direction: bones should be drawn **thinner**, not thicker.

- Reduce the wedge half-width profile at 100% Bone width from `clamp(length * 0.12, 6.0, 12.5)` to `clamp(length * 0.07, 3.9, 8.125)` screen points.
- Reduce the unselected line width from 2.4 to 0.85 points and the selected line from 4.6 to 2.8 points.
- Reduce the interior fill from 42% to 30% of the configured guide color.
- Keep the configurable layer-wide width multiplier (50–300%, 100% default) and adjust hit testing to the new maximum wedge half-width. Joint circles and spring arcs are not changed.
- Rendering/export, rig behavior, serialization and default saved settings are unchanged.

## Verification

Small, localized Stage-only change; source structural checks and ZIP integrity checks performed. Rust/Cargo and Windows GUI not available in this environment, so no successful build or visual acceptance asserted.
