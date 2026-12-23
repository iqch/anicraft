## AC-R348 — Artwork Layer Properties: Delta Mush enabled by default; disabling skips native layer-rig smoothing in rendering, geometry queries and pins, preserving skinning and Pushup. Undoable layer.set_properties delta_mush boolean.

<!-- AC-R338 — Reset to T-pose resets the selected bone/joint subtree and bound effectors by default in the UI; Ctrl preserves single-target behavior. The command accepts subtree:true, defaults to the historical behavior for API callers, and uses exact authored keys. Locked, missing or ambiguous effector targets reject the entire command. -->

# LayerRig: joint rotation and editor-only Effectors (AC-R181)

## User-facing workflow

1. Create a modern LayerRig on an artwork layer. Its Bones child automatically owns a drawable `Effectors` sublayer; this sublayer is **not** a final-output layer, even when visible and unlocked.
2. Select a joint. Its **Create Joint Effector** context action is listed first; the same action is available at the top of joint Properties. AniCraft uses a MovieClip `Locator` from the Library when available, otherwise a cross-shaped fallback.
3. Move or rotate the generated MovieClip: its position and rotation drive the linked joint. Or bind any compatible MovieClip from a different scene layer via the existing `bone.effector` operation; that external layer is *not* automatically excluded from output.
4. Drag the selected joint's rotation handle to turn all outgoing bones, or enter an explicit joint rotation through the command. Dragging the joint itself still moves its position. T-pose changes rest orientation; normal animation creates interpolated Bones Timeline pose values.
5. Verify the rig in an exported frame: **nothing from the `Effectors` sublayer** is included in the image, motion blur, FX, movie scripts or sound. The editing Stage alone shows these controllers over regular artwork.

These instructions describe R177–R181 *source behavior*, not a fully verified Windows build. The Motion Editor does **not yet** have a dedicated joint rotation curve track.

## Hierarchy

Modern rig creation (`bone.layer_chain`) automatically makes a drawable Normal child layer named `Effectors` directly under its Bones/Armature sublayer. This authoring layer is marked with the persistent boolean `editor_only=true` and remains an ordinary geometry layer for placing or animating MovieClip instances.

`editor_only` is independent of visibility: when enabled it draws as guide/path geometry **on top of artwork in the edit Stage**, while the movie evaluator omits it altogether. The final image, raster export, camera export, motion-blur shutter and the FX raster pipeline may not receive this layer. It cannot execute its clip scripts or contribute sound. The effect is a document invariant, not an export checkbox. The camera preview mode uses movie evaluation and therefore omits it.

Do not use `LayerKind::Guide` for this layer: the ordinary Normal layer can hold and animate actual MovieClip controllers. The special flag controls output inclusion. The row belongs to the Bones layer but can have regular editable keyframes.

## Create Joint Effector

Select a LayerRig joint, use the first **Create Joint Effector** action in its context menu or the button at the top of the joint's Properties panel. The `bone.create_joint_effector` command:

1. Locates or creates the rig's `Effectors` child layer (also works with older LayerRig files).
2. Uses a MovieClip library symbol named `Locator`, if one exists. If `Locator` is another symbol type it is copied as a MovieClip without editing the original. If absent, creates a reusable MovieClip with a 2-line cross.
3. Places the instance at the joint's authored current pose and names it `<bone>_<joint>_effector` (with a safe maximum name length).
4. Binds that instance's **position and rotation** to the joint, calibrating the existing authored rotation so binding itself does not cause a jump.

The **Effector clip** dropdown also ends with **Create New Joint Effector…**, which runs the same creation command. A joint with a generated working effector is not duplicated by repeating the action. The IDs, not names, carry the binding, so renaming bones, joints or clip instances does not detach them. `bone.effector` still accepts independently authored instances on *any* other scene layer; only this dedicated `Effectors` layer is automatically non-rendering.

## Attachment continuity and non-keyed instance names (R181)

An effector name is a stable **instance identity property**, never an animated keyframe channel. Changing a MovieClip instance's name from any keyframe changes the same named instance on all its keys; the transform, alpha, rotation, visibility/exposure, and joint posing remain independently animatable. Command `instance.set_name`, Properties, `element.rename`, the object API, and Find/Replace follow the same rule. Existing files that accidentally stored different instance names on different keyframes are normalized when opened: the first nonempty authored name wins. Storage retains the legacy `Element.name` field on each authored element for file compatibility, with one canonical value across keys.

To avoid controllers seeming to disconnect during playback, R181 evaluates the controller's angular target before IK position solving and lets the positional target refine the pose afterward. A controller whose own layer ends is sampled at its last authored frame as an input, even if that layer is otherwise Off in output; this does not make its pixels render. A single unpinned, unrestricted root may translate when rotations cannot reach an attached target. Competing effectors on the same root, pinned joints, and explicit slide limits prevent arbitrary root movement. These guarantees require real Windows GUI/animation testing; they are not yet accepted as verified runtime behavior.

## Joint rotation

`bone.rotate_joint` supports `angle` or `rotate_by` in degrees. In animation mode it keys a separate joint-owned rotation on the existing Bones Timeline pose; it composes with the existing individual bone-angle channels, rotating all outgoing branches together. Root-joint rotation uses a distinct root carrier channel and never overwrites the tip-joint rotation on a one-bone chain. Between keyed poses the new channel interpolates with the existing Timeline pose interpolation.

In T-pose it directly changes rest positions of the entire descendant subtree around the joint and updates authored rest-rotation metadata. It does not rewrite earlier Animation Timeline keys. Select a joint and drag its circular rotation handle; dragging the joint point itself continues to translate it.

The rig keeps independent names for bones and joint styles, saved with the document. `bone.rename_bone` and `bone.rename_joint` update the names without breaking effector bindings.

**Limitation:** These are keyed pose channels, not separately exposed editable curves in the Motion Editor. A dedicated joint-rotation curve lane is not part of AC-R177. The authored pose-key interpolation is available now, and the curve UI requires a separate integration with the existing Motion Editor.

## Validation and compatibility

Older files deserialize without `editor_only`, names, joint rest angles, effector rotation offsets or pose-turn channels; all default to their historical values. Legacy armatures are unchanged. The `editor_only` invariant is tested at document evaluation, and creation/binding/renaming are covered by an engine regression. Temporal and FX entry points explicitly filter `editor_only`.

R181 has source-level and archive checks, but a full successful Windows Cargo build and GUI acceptance of the effector motion/name behavior are not yet documented.

## Skeleton display and spring arcs (AC-R212 source candidate)

In the Bones/Armature **Layer Properties**, **Skeleton opacity** (0–100%)
changes the visibility of the entire on-stage bone overlay, including joints,
angle springs and diagnostic weight handles, without changing layer artwork,
frame keys or exported pixels. **Bone width** (50–300%, default 100%) controls
screen-space wedge thickness while retaining the same behavior as the Stage
zooms; hit testing follows the displayed wedge. Both are armature-layer
properties, stored with the document and accessible through the undoable
`bone.set_display_opacity` and `bone.set_display_width` commands. Old documents
default to 100% for both.

In the bone Properties panel, right-click either numeric **Limits** field and
select **Use current angle as minimum** or **Use current angle as maximum**.
The current posed bone angle in degrees is captured through `bone.set_limits`,
which also handles existing keyframes through the engine's ordinary constraint
path. Enabling rotation constraints preserves the current posed angle even if
it is outside the usual initial ±90° interval.

A joint's **Angle Spring** is drawn as a selectable arc rather than an icon.
Both ends lie on a circle centered at their common joint, at **one quarter
of the shorter of the two bones' posed lengths**. Neither the longer bone nor
additional springs at the joint may push the arc outward. The arc follows
zoom and bone pose. Its endpoint colors are the respective midpoint colors
of each bone's parent and child joints, interpolated smoothly along the arc
and attenuated by the skeleton opacity. This changes the Stage guide only;
rest angles, simulations and authored keys are unchanged.

**Verification status:** source-level candidate; Windows Rust compilation,
Stage appearance, mouse hit testing and saved-file round trips require local
verification before a developer handoff.

## AC-R220: choosing the authoring system

Preferences → Rigging → Bone system selects Legacy armature or LayerRig (new). The shared Bone and Bind tools switch behavior immediately; existing document rigs retain their representation and Selection can pose either. See [the preference contract](bone-system-preference.md) for the legacy controls, no-conversion policy and acceptance checklist.


## R248: copied rigs and controller relocation

The scene copy owns fresh document identities while preserving joint rest coordinates, keyed pose values, effectors and Native geometry links. It never replaces the source scene. New Native curves in an open symbol are created on its active layer so LayerRig can deform them. Existing direct-symbol Native objects remain readable. Copy a damaged legacy symbol again from its intact source if old references were lost; no destructive automatic repair is attempted.

Select one controller or other compatible object and choose Stage → Move to Layer from its context menu. The destination must be an editable local artwork row with compatible layer parenting, without a separate rig. The command transfers the complete authored object stream and remaps exposed Puppet addresses, adding keys as needed and merging only identical unanimated source keys. It refuses incompatible tween merges; source and destination remain untouched on failure. A relocated generated effector stays editor-only even on a normal row (v16); an existing ordinary movie clip used for IK stays visible in output.

Selectable controllers are composited in a separate transparent Stage overlay with their actual instance color, opacity, filters, and local phase placement. Their blend against the rest of the scene is limited by this overlay isolation.

## R267–R272 — deformation and instance-local Puppet overrides

The posed native CV array is applied with `with_control_positions` (Craft NURBS CN.016 API, corrected publication CN.017). Rest geometry/refinement and Delta Mush details are cached per worker; inactive Pushups are skipped, corner positions retained and degenerate tangent reconstruction skipped. See [current handoff](developer-handoff-r276.md) for the instance-local Bone/Joint/Pushup channels, stepped constraints and external effector replacement semantics. No new performance measurements or acceptance runs are available.

## R361–R362 — ordered positional IK and angular springs

The current positional pass sorts active targets by incoming chain depth (root first), after applying controller orientation inputs. It solves against displayed angles, blends by effector strength, and restricts subsequent movable chains using temporary solver-local bone locks. These are not authored joint pins and must not reset the solved pose to rest. Driven angles bypass repeated Sticky projection; angular links can still move free branches. Actual hard pins retain priority. Shared-root targets restrict the automatic root-slide fallback; root translation remains subject to authored limits. The evaluator considers up to 16 effector entries per rig. T-pose bypasses this effector pass.

The solver is bounded (96 iterations per positional target) and is not a global simultaneous optimizer. Unreachable or incompatible goals may retain residual error. The user reported a substantial improvement in R362 on the supplied scene; no numeric residual or new runtime test is recorded. Published joint channels can now be edited through the [unified Motion Editor](motion-editor.md); this is not a dedicated curve for every unexposed rig joint.

## R379–R391 — current LayerRig editing and IK

- In T-pose, bone context menu **Split** inserts a midpoint joint with averaged color, retaining the terminal joint and descendants. **Mirror** duplicates the selected subtree around an axis through its initial joint; pick the second point on Stage, Esc cancels. Internal springs and reflected Bind Regions are copied, effectors are not. Leading R/r and L/l are exchanged; other names receive unique suffixes.
- Drag the bone body with Selection or Bone in T-pose to rotate its rest subtree about the initial joint. Joint positions and linked effector positions rotate; bone lengths, Angle values and effector orientation are unchanged. This requires existing editable keys; linked effector keys must be unlocked.
- Outside T-pose, the context menu offers **Reset to T-pose** (subtree by default, Ctrl for local reset). T-pose On/Off itself is allowed even when the bone layer or its parent folder is locked (R391); other editing locks remain in force.
- IK processes effectors from root toward leaves. R379 reuses CCD transforms, evaluates clip target ancestry only and parallelizes independent candidate bends. R390 considers opposing bends for spring-bearing chains; within the 0.5-pixel target tolerance it scores spring stiffness, rest-angle deviation and pose change. A perfectly straight rest chain does not uniquely specify a bend side. This is a candidate solver, not a guarantee of global optimality.
- Asset Warp pins and optional contour constraints participate in LayerRig binding; see [Asset Warp](asset-warp.md).

## AC-R393 — choosing an IK solver

Double-click the Bones layer icon in Timeline and open **IK solver** in Layer Properties. The choice applies to the whole LayerRig layer, including its other keys. Existing documents and new layers start in **Classic**. The skinning method is independent of IK.

**Stable** solves active joint effectors in order of increasing depth. Once a target is processed, its ancestors stay fixed for later targets. Pin and Sticky settings are ignored during Stable evaluation and kept for Classic. A root controller can translate its root. An unreachable distal target cannot pull the root along to hide the error.

**Bend crossing** is the allowed deviation from a straight joint when reversing curvature. Start at 5° and reduce it for a stricter transition. The range is 0–30°. Zero requires passing through straight. A change from one nonzero sign to the other must stay inside the window on both frames. The solver also rejects crossing the folded seam. There is no fixed per-frame angular speed cap. The previous solved pose (or authored pose at a history boundary) supplies the reference for local bend sign and folded-seam guards throughout the search. Absolute bone rotation is not restricted by those guards.

The search tries paired pivots and smaller individual rotations. Limits are applied before scoring. For spring stiffness k in [0,1], the allowed relative departure from the rest angle is 180° × (1 − k). Excess strain present at the start can relax but cannot increase. Spring energy also affects ranking inside that range. Stable prioritizes a continuous pose over exact attachment. The search is local and can leave a visible gap.

History follows timeline time, including the containing clock of placed Puppet instances, with bounded in-memory pose checkpoints. Cold seeks can require replaying earlier frames. Gaps, changed rest geometry, incompatible skeletons and phase boundaries can restart history. A detached preview has no parent clock. Explicit root translations, cuts and changes of coordinate space are outside the angular guard.

Automation example: `bone.ik_solver` with `{"layer":12,"solver":"stable","crossing_deg":5}`. Use `"classic"` to switch back. The command is undoable. `bone.info` includes `solver` and `crossing_deg`.
