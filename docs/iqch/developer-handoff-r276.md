# AC-R276 — current engineering handoff

2026-12-18. Documentation review of AC-R261 archive plus AC-R262–R275 deltas. Earlier R240 handoff remains historical. No build, tests or benchmark executed.

## Current workflow additions (AC-R251–R275)

- **Editing and animation:** Move to Layer also works in symbol editing; stage clipboard operations preserve authored artwork. Pinned clip rotation is additive to the pin frame. Rotation tracks retain authored turns rather than shortest-arc matrix interpolation; old matrix-only keys cannot recover lost turns. Native document v18 records the newer angle representation.
- **Native NURBS:** Debris Cutout removes overlap from both closed fills; open base curves retain their previous behavior. Published attachment channels include domain, position, scale, Debris phase/normal offset, CV offsets/weights and supported color components. Single attachment rename remaps authored references; externally stored pasted IDs may need refreshing. Ctrl-check selects exclusively across both lists; attachment actions share one row.
- **LayerRig:** batch CV position updates through Craft NURBS CN.016 API (publish CN.017 or later), cached rest geometry and Delta Mush, reusable smoothing buffers, inactive Pushup filtering, corner preservation and adaptive boundary sampling. No measured speedup is claimed.
- **Puppet:** stable IDs and readable named addresses are accepted in Python and JSON; numeric aliases remain valid. Bone angle, joint X/Y/rotation, animated Pushup along/normal/scale, joint RGBA, constraint, effector and strength are publishable. Instance-local pose overrides precede clip effectors and skinning. Named host MovieClips can replace internal effectors; None disables, Revert restores. Default groups follow layer order, collapse by default and omit numeric suffixes for named clips; shape/curve headings retain layer context. Custom layouts keep their authored order.
- **Python and UI authoring:** selection handles, live Puppet channels, clipboard shortcuts and context menus, line comments, line numbers, indentation-based folding and Ctrl+wheel console font sizing. Description fields share clipboard handling. Edit UI beside Phase edits only the controls array in a non-modal window with channel insertion, tag reference, validation and dirty-target prompts.

## Puppet API and limits

```python
import anicraft
obj = anicraft.ui.selection[0]
for channel in obj.puppet.channels:
	print(channel.name, channel.id, channel.address, channel.choices)
```

Use the returned address or ID verbatim as the JSON `#` value or Python collection key. Names escape `%`, `.` and `#`; duplicate readable addresses require a stable ID. Selection handles refer to authored local scene elements; nested/inherited snapshots are read-only and native CVs are not Object handles. Reacquire channels after phase/selection changes. Python writes bypass interactive onChange. Joint X/Y are rig-local pixels, angles degrees, strength 0–1. Constraint Free=0, Pinned=1, Sticky=2. Effector -1 restores the authored binding, 0 disables it, positive values identify named MovieClips on the containing timeline. Choice tracks hold between keys; IDs above 16777216 are excluded. Replacement preserves internal binding settings and uses published X/Y/Rotation axes (original mask when no axis is published). With no internal locator, external origin/angle are used with zero offset. Internal locator is hidden, not deleted. Legacy armatures, rest Pushup radius/falloff and limits are not exposed; some adjacent joints share a Pushup pose carrier.

## Phase editor

Edit UI edits only the controls array. It validates the actual parser and published bindings, preserves other Description fields, wraps plain text as `description`, and refuses malformed wrapper JSON or concurrent controls changes. Array text limit 256 KiB. Save/Discard/Cancel on dirty close or target switch within the document. No Python runs during editing. See [JSON protocol](puppet-json-layout.md).

## Dependencies and verification

Publish CN.017 or later and update AniCraft's locked Git dependency before compiling; a separate craft-compositor build is not needed for Cargo source dependencies. Do not infer the locked commit from a revision label. No dependency lock changes in R276. Verify clipboard focus across layouts, folded source execution, named address ambiguity, independent Puppet instances, external effector replacement/revert, attachment rename and animation preservation, and skinning quality/performance in a future authorized acceptance run. Historical reports are not current passing results.
