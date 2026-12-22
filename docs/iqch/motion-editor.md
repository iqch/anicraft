# Unified Motion Editor

**Source state:** AC-R371; documented in AC-R372. Supersedes the separate Property/Puppet modes of R365–R366.

## Workflow

1. Select a placed clip with a Motion Tween. For Puppet channels, select its active named phase.
2. Open Motion Editor. Ordinary properties and available published Puppet channels appear in one list; Puppet rows are prefixed `P ·`.
3. Open **Channels** and check the channels to display. Search filters the menu labels. **All** shows all available channels, **None** hides them, and **Keyed** selects those with authored keys in the current tween. The visibility choice is editor-session state, not an animation edit.
4. Select a row to display its curve. The diamond and numeric field allow explicit key/value editing. Double-click the graph to add a key; drag keys to change time/value, Shift-click to extend selection, and use the arrow keys to move selected keys in time. The **All** lane combines visible channels for group retiming.
5. Continuous segments use the existing Bézier handles and Edit Ease workflow. Discrete channels use held values and do not expose continuous ease handles. Existing animation storage and undoable engine commands are reused.

Hiding a channel does not remove keys or change playback. Hidden channels are omitted from the combined key lane. Retiming must preserve key ordering and avoid collisions, including mixed property/Puppet selections. Phase-local channels are not a global list of every phase's controls. Addressless UI-only widgets are not document animation channels.

## Evaluation versus authoring (R371)

Moving the playhead forward or backward must not create, delete or modify keys. The displayed sample may overshoot the declared range due to easing; numeric display must not clamp that sample and write it back. The value widget identity includes document, scene, instance, channel and frame. Numeric range clamping of existing values is disabled and write dispatch requires a changed value. Explicit editing still uses the channel's range and discrete-value rules.

## Implementation and acceptance

`src/motion_editor.rs` owns the shared curve/list/filter UI; `src/ease_editor.rs` provides ease editing. `crates/engine/src/cmds_puppet.rs`, `cmds_motion.rs`, `cmds_ease.rs` and `cmds_retime.rs` provide authoring operations. Puppet tracks remain in the Motion Tween model.

Pending runtime acceptance: mixed-channel retiming and Undo; continuous and stepped editing; filtering without data loss; forward/backward scrubbing across an overshooting `#eyeOpen` curve with an unchanged authored key set. These are acceptance criteria, not executed tests.
