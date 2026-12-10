# AC-R212 — skeleton display controls and angle-spring arcs

Changes over AC-R211 (2026-12-10):

- Right-click either rotation-limit numeric field in Bone Properties to set its
  minimum/maximum to the currently posed bone angle. Keep the opposite limit
  coherent and use the existing `bone.set_limits` undoable engine command.
  Enabling limits preserves the current pose outside ±90°.
- Replace the spring's circular icon with a pickable colored arc between its
  two incident bone directions at the common joint. **Radius = 25% of the
  shorter posed bone's length**, on BOTH sides, even when bone lengths differ;
  no per-link radius offset. Color interpolates between the midpoint colors of
  the two bones' joint endpoints.
- Make bones thicker and calmer in color, with layer-wide `Skeleton opacity`
  (0–100%) and `Bone width` (50–300%) sliders in Bones Layer Properties.
  These change only editable Stage overlays. Width follows the Stage display
  scale; drawing and hit testing share the width setting.
- Store layer opacity and width on the Armature with backwards-compatible
  100% defaults, bounded deserialization and registered undoable commands
  `bone.set_display_opacity` / `bone.set_display_width`. No changes to the
  render/export pixels, skinning, Timeline frame model or spring solver.
- Tests cover saved defaults/round-trips, engine command validation,
  and arc placement for unequal bone lengths, multiple links and zoom.

## Verification

Source differences, archive contents and basic Rust structural balance checked
in the patch-authoring environment. Cargo, rustc, Windows GUI and live Stage
rendering are unavailable here; no build or interactive result is claimed.
Verify context-menu limits, save/reopen skeleton widths and opacity, and arc
hit targets at different zoom levels in a local Windows build.
