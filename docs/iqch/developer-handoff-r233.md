# Developer handoff — AC-R233

**Date:** 2026-12-15. **Status:** consolidated documentation and source candidate, not a verified release.

Reconstruct the review source from the supplied `anicraft.R218.zip` and apply the issued AC-R219 through AC-R233 deltas in order. R225 was documentation-only; R226 extends the R224 Puppet implementation. R227 extends the authored description model and Properties. Craft NURBS R10 and the companion compositor are unchanged. No live GitHub comparison or publication was performed.

Start with [UPSTREAM_PROPOSAL.md](../../UPSTREAM_PROPOSAL.md), [issue](upstream-issue.md) and [engineering index](README.md). Historical details and evidence are retained in [R211 handoff](developer-handoff-r211.md) and [verification](verification.md). The R211 evidence applies only to the cited earlier revisions.

## Current source inventory and acceptance matrix

| Area | Source/contract | Acceptance required |
|---|---|---|
| References / scenes | [References](references-editor.md), [Extended Scenes](scene-extension.md), [R218 speed](../progress/2026-12-10-ac-r218-movieclip-playing-speed.md) | Reload/unload, nested instances, base/derived overlays, local overrides, time/selection and source immutability. |
| Native NURBS | [Native geometry](native-nurbs-keyframes-and-bones.md), [R219 attachments](native-nurbs-attachments.md) | Curve import/edit/export, local/stage transforms, domain conflicts, phase/color, keyframes and deforming overlay parity. |
| Bones | [LayerRig](layer-rig-joint-effectors.md), [R220 switch](bone-system-preference.md) | Legacy shape/symbol/native authoring, manual Bind, modern chain creation, joint/pivot/IK, T-pose, constraints, effectors, skinning, coexistence, save/reopen and Undo/Redo. |
| Puppet MovieClip | [Puppet controls](puppet-controls.md), [development checkpoint](checkpoint-puppet-20261215_0512.md) | Named-frame readiness, phase-local declarations, independent instances, visibility, reset, undo, v11/v12 serialization, interpolation, grouped controls, contextual inspector visibility and direct-child selection, Stage/export parity, rigged and referenced cases; full recursive/property coverage pending. |
| Hydra | [USD/Hydra](../usd-hydra-object.md), [R215](../progress/2026-12-10-ac-r215-hydra-clipboard-xpu.md) | Source replacement, camera, frame update, dragging/FX, delegates and platform helper availability. |
| Render/cache/FX | [Context](composecraft-context.md), [R217](../progress/2026-12-10-ac-r217-stage-cache-tint-point.md) | Motion blur, FX, native geometry/point Tint, empty layers, cache invalidation/memory/static holds, preview/export parity and profiling. |
| Pipeline | [Python](python-object-api.md), [MCP](agent-object-api.md), [exchange](vectorcraft-exchange.md) | Native/Python command parity, live and headless lifecycle/security, exchange and startup scripts; Windows and non-Windows supported builds. |
| Sequence and metadata | [Sequence prototype](sequence-editor.md), [notes](scene-and-layer-descriptions.md), [frame/symbol descriptions](frame-and-symbol-descriptions.md) | Trim/retiming/references, v13/v14 metadata and Python source persistence and editor/automation and production usability; no finished editor claim. |
| Companion projects | [Status](companion-compositor-status.md) | Independent runtime/editor builds and tests; pinned integration SHA, dependency/license review. |

## Latest change

AC-R233 adds GUI-only, pre-commit validation of Puppet controls via `python:onChange`. Scalar and grouped edits, Reset, All controls and direct-child Stage transforms share the same callback contract. The named callback receives the Puppet instance, `PuppetParameter`, and `[old, new]`; False vetoes the proposed edit, True/None accepts. Script writes and animation are intentionally not validated. Exact-source approval is transient. The Python dispatcher passed a mocked-host test, but Cargo and Windows GUI acceptance are pending. See [protocol](puppet-json-layout.md#r233--interactive-python-validation).

AC-R232 shares desktop icon resource lookup between Puppet and Python menus. Puppet extensionless names select PNG only; explicit SVG and document-relative icons remain supported. Validate both standalone and button icons, configured asset-root priority and missing files. No new document format or animation behavior. See [shared icon resources](puppet-json-layout.md#r232--shared-icon-resources).

AC-R231 adds a separate persistent frame Python source field and editor, `python:run` for inline code and `python:call` for named builtin/module functions receiving the selected Puppet instance. Source is passive until explicitly approved dispatch; the module is available as `puppet.module`. Verify module isolation, reload, missing functions, clipboard, save/undo and host-frame animated edits. See [protocol](puppet-json-layout.md#r231--python-modules-and-calls). Python dispatch was exercised with a mocked host in CPython; Cargo and desktop GUI acceptance remain pending.

AC-R230 moves Phase selection to the contextual Puppet Controls tab and adds inline rows, spacing, hidden entries, HTML labels, local PNG/outline-SVG icons and explicit Python action buttons. First-use approval is scoped to exact code in an open-document session. No automatic execution from descriptions. See [protocol and acceptance](puppet-json-layout.md#r230--layout-and-actions).

AC-R229 moves the existing external-control editor into a contextual tab next to Properties. It appears only for a single selected Puppet MovieClip and returns to Properties when unavailable. JSON layout tabs, child filtering and the existing animation path are retained. See [Puppet controls](puppet-controls.md#r229--contextual-inspector-tab). Verify docking, selection/mode transitions and editing in the new tab. No format changes.

AC-R227 adds arbitrary description text to symbols and keyframes, including named Puppet phases, and exposes raw strings through the command registry and `puppet.inspect`. The native format is v13 when the new fields are nonempty. See [metadata contract and acceptance](frame-and-symbol-descriptions.md). AC-R228 introduces [phase-local JSON layouts](puppet-json-layout.md), using existing controls and no new file format. Acceptance: reproduce the documented example, verify phase changes, RGB alpha preservation, numeric limits, missing controls and native/raw clipboard events. Verify sparse Classic keys (both directions and Reset), F6 in Motion and Classic spans, and intermediate Stage/Properties agreement.

AC-R226 extends the R224 Puppet implementation with animated values, grouped editors and opt-in direct child selection. Format v12 is written for stored animation tracks or selectable targets; R225 remains a historical documentation checkpoint. No current Cargo, Windows GUI or export acceptance results are available. Run the ordinary workspace check/test/release workflow and the targeted checks in [Puppet controls](puppet-controls.md). Historical results do not certify R224–R233.

## Review boundaries

Separate reusable contracts, app UI, shared dependencies and experimental extensions into maintainable PRs with maintainer agreement. Keep historical progress records and distinguish source implementation, experimental design and runtime verification. Do not represent upstream's existing features as fork inventions. Exact differences from upstream and release acceptance are still required.
