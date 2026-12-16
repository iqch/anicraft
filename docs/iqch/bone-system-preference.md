# Bone system preference (AC-R220)

## User workflow

Open **Preferences → Rigging → Bone system**. On macOS the window is named Settings. The choice is stored in the application's existing preferences JSON and applied immediately without restarting; it is not part of the `.anicraft` document. The default is **LayerRig (new)**, including for settings files that predate the preference.

| Same control | Legacy armature | LayerRig (new) |
|---|---|---|
| Bone (`M`, default) | Drag from a shape or symbol to create a bone; drag from a bone tip to extend. Native NURBS uses the existing principal-anchor bone commands. | Click successive joints; adjust draft joints, then Enter/Esc/right-click to commit a Bones child layer. |
| Bind (`Shift+M`, default) | Select a shape bone and click/box control points or paint weights. Native NURBS legacy anchor controls remain available in its Properties. | Pick a bone/joint to inspect automatically calculated layer-wide weights; no manual per-shape weight painting. |
| Selection | Pose either stored rig type regardless of preference. | Same. |

The Bone and Bind tools only show/hit the chosen kind of skeleton. Selection continues to expose both types and the appropriate stored-model properties. Existing LayerRig T-pose controls remain available for existing LayerRig layers. No duplicate toolbar buttons are added. A mode switch clears transient bone/joint/angle-link selections and binding-point focus. A switch during an active Stage drag or uncommitted bone draft is rejected with a message so no partial construction is lost. Finish the gesture/draft before switching.

## Document and implementation contract

- The settings key `bone_system` is `Legacy` or `LayerRig`. Missing/unknown values fall back to LayerRig without discarding other preferences. `Prefs` persists through the ordinary settings mechanism.
- Legacy commands (`bone.add`, `bone.add_in_shape`, `bone.add_native`, `bone.bind`, `bone.paint_weights`) and modern `bone.layer_chain` remain separate. The switch is an editor routing policy, not a new document field or a change to headless/Python/MCP command semantics.
- The legacy Bone hit path excludes artwork already owned by a modern Bones sublayer. Existing legacy armatures and modern skeletons are not converted or removed by the preference. Rendering and saved pose semantics still follow each actual rig. The editor does not offer automatic conversion between models.
- Source: `src/prefs.rs`, `src/dialogs.rs`, `src/app.rs`, `src/bone_tool.rs`, `src/bind_tool.rs`, `src/stage.rs`, `src/panels.rs`, `src/native_tool.rs`.

## Acceptance (not yet executed)

Build AC-R220. In an empty document draw a shape, choose Legacy, create a bone by dragging within it, extend from the tip, bind a point and paint weights. Test symbol links and a Native NURBS principal anchor. Verify pose/Undo/Redo. Switch to LayerRig, create a new artwork layer, build a click-chain and inspect weights, T-pose and pose controls. Confirm the two existing rigs retain their model, that switching alone does not mark the document dirty, and that Selection still poses both. Save/reopen document and restart application to check persistence. Try a switch during a draft and check locked/hidden layers. Check screen-reader name and keyboard access to the combo. Added source tests cover preference serialization and basic mode routing; full compilation and interactive acceptance have not been performed.
