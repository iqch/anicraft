# Developer handoff — AC-R240 (R239 runtime source)

**Date:** 2026-12-16. **Status:** consolidated documentation and source candidate, not a verified release.

Reconstruct from the supplied `ac.R234.zip`, then apply AC-R235, R236, R237, R238 and R239 in order; R240 changes documentation and `REVISION` only. The separate `craft-nurbs.R10(1).zip` plus CN-R11 delta contains the Corner parameterization candidate; the supplied AniCraft lock still selects `9b6a12d1d05183bf3e414a7fd3fa5e785c9e7ca3`, not a verified CN.011 publication. No live GitHub comparison, lock update or publication performed.

Start with [UPSTREAM_PROPOSAL.md](../../UPSTREAM_PROPOSAL.md), [issue](upstream-issue.md) and [engineering index](README.md). Historical details and evidence are retained in [R211 handoff](developer-handoff-r211.md) and [verification](verification.md). The R211 evidence applies only to the cited earlier revisions.

## Current source inventory and acceptance matrix

| Area | Source/contract | Acceptance required |
|---|---|---|
| References / scenes | [References](references-editor.md), [Extended Scenes](scene-extension.md), [R218 speed](../progress/2026-12-10-ac-r218-movieclip-playing-speed.md) | Reload/unload, nested instances, base/derived overlays, local overrides, time/selection and source immutability. |
| Native NURBS | [Native geometry](native-nurbs-keyframes-and-bones.md), [R235–R239 attachments](native-nurbs-attachments.md), [R234 Regions](native-nurbs-regions.md) | Curve import/edit/export; attachment creation/removal and Undo; phase coordinate and extraction; CV position/weight/Corner, signed Scale, isolated keys, F6, seam and domain conflicts; Build/Edit clicks and Shift picking; rigged overlay parity; separate CN.011 pin and Corner/JSON regression. |
| Bones | [LayerRig](layer-rig-joint-effectors.md), [R220 switch](bone-system-preference.md) | Legacy shape/symbol/native authoring, manual Bind, modern chain creation, joint/pivot/IK, T-pose, constraints, effectors, skinning, coexistence, save/reopen and Undo/Redo. |
| Puppet MovieClip | [Puppet controls](puppet-controls.md), [development checkpoint](checkpoint-puppet-20261215_0512.md) | Named-frame readiness, phase-local declarations, independent instances, visibility, reset, undo, v11/v12 serialization, interpolation, grouped controls, contextual inspector visibility and direct-child selection, Stage/export parity, rigged and referenced cases; full recursive/property coverage pending. |
| Hydra | [USD/Hydra](../usd-hydra-object.md), [R215](../progress/2026-12-10-ac-r215-hydra-clipboard-xpu.md) | Source replacement, camera, frame update, dragging/FX, delegates and platform helper availability. |
| Render/cache/FX | [Context](composecraft-context.md), [R217](../progress/2026-12-10-ac-r217-stage-cache-tint-point.md) | Motion blur, FX, native geometry/point Tint, empty layers, cache invalidation/memory/static holds, preview/export parity and profiling. |
| Pipeline | [Python](python-object-api.md), [MCP](agent-object-api.md), [exchange](vectorcraft-exchange.md) | Native/Python command parity, live and headless lifecycle/security, exchange and startup scripts; Windows and non-Windows supported builds. |
| Sequence and metadata | [Sequence prototype](sequence-editor.md), [notes](scene-and-layer-descriptions.md), [frame/symbol descriptions](frame-and-symbol-descriptions.md) | Trim/retiming/references, v13/v14 metadata and Python source persistence and editor/automation and production usability; no finished editor claim. |
| Companion projects | [Status](companion-compositor-status.md) | Independent runtime/editor builds and tests; pinned integration SHA, dependency/license review. |

## Latest changes

AC-R240 updates the documentation only. AC-R235–R239 source changes are summarized below; earlier handoff details remain historical.

**AC-R235–R239 — animated NURBS attachments and editing workflow:** create Pasted curves and live Debris from two selected native objects; open pasted contours replace a base interval, closed pasted contours attach without replacing it. Edit the shared domain, Position, signed Scale, and individual CV offsets in the base's parameter/tangent/normal frame; weight is continuous, Corner is stepped. Debris supports Phase, Normal offset, instance RGBA, explicit new phase coordinates and extraction as independent current-frame NURBS. Colored NURBS additionally supports pasted vertex RGBA (not a separate material). Remove Attachment removes the binding and its animation from all authored states, with Undo. Only enabled open pasted replacement intervals on the same base must be disjoint, including across the periodic seam; closed pasted contours and Debris may overlap. Existing key values are preserved when editing a different key; F6/Key Attachment/Key CV, composed-contour picking, Shift selection and Build/Edit gesture corrections use the existing engine and Timeline. [Workflow, commands and limits](native-nurbs-attachments.md).

**Shared Corner parameterization (Craft NURBS CN.011):** stable public CV parameter landmarks and periodic seam across Corner changes, using the optional `parameter_map` in the shared native path. This changes the shared library, not AniCraft's key storage. The supplied AniCraft lockfile still resolves the previous Git SHA; update to a validated CN.011-or-later commit and rebuild before claiming the correction in the host. Legacy paths without a map retain their saved evaluation; old readers can discard newly mapped data. The library and host require separate acceptance.

**Acceptance:** reproduce the two-curve Selection workflow, negative/zero scales, endpoint diamonds, fractional phase insertion/duplicate rejection, extraction and re-use as a phase, intermediate CV/attachment values, first-key edit preserving second key, Undo/Redo, save/reopen, preview/export and rigged Stage parity. No complete R239 Rust/Windows acceptance supplied.

**AC-R234 Regions:** two closed editable contours, independent fill, animated blend spline and compatible geometry, current-key Break Apart; see [contract](native-nurbs-regions.md).


AC-R233 adds GUI-only, pre-commit validation of Puppet controls via `python:onChange`. Scalar and grouped edits, Reset, All controls and direct-child Stage transforms share the same callback contract. The named callback receives the Puppet instance, `PuppetParameter`, and `[old, new]`; False vetoes the proposed edit, True/None accepts. Script writes and animation are intentionally not validated. Exact-source approval is transient. The Python dispatcher passed a mocked-host test, but Cargo and Windows GUI acceptance are pending. See [protocol](puppet-json-layout.md#r233--interactive-python-validation).

AC-R232 shares desktop icon resource lookup between Puppet and Python menus. Puppet extensionless names select PNG only; explicit SVG and document-relative icons remain supported. Validate both standalone and button icons, configured asset-root priority and missing files. No new document format or animation behavior. See [shared icon resources](puppet-json-layout.md#r232--shared-icon-resources).

AC-R231 adds a separate persistent frame Python source field and editor, `python:run` for inline code and `python:call` for named builtin/module functions receiving the selected Puppet instance. Source is passive until explicitly approved dispatch; the module is available as `puppet.module`. Verify module isolation, reload, missing functions, clipboard, save/undo and host-frame animated edits. See [protocol](puppet-json-layout.md#r231--python-modules-and-calls). Python dispatch was exercised with a mocked host in CPython; Cargo and desktop GUI acceptance remain pending.

AC-R230 moves Phase selection to the contextual Puppet Controls tab and adds inline rows, spacing, hidden entries, HTML labels, local PNG/outline-SVG icons and explicit Python action buttons. First-use approval is scoped to exact code in an open-document session. No automatic execution from descriptions. See [protocol and acceptance](puppet-json-layout.md#r230--layout-and-actions).

AC-R229 moves the existing external-control editor into a contextual tab next to Properties. It appears only for a single selected Puppet MovieClip and returns to Properties when unavailable. JSON layout tabs, child filtering and the existing animation path are retained. See [Puppet controls](puppet-controls.md#r229--contextual-inspector-tab). Verify docking, selection/mode transitions and editing in the new tab. No format changes.

AC-R227 adds arbitrary description text to symbols and keyframes, including named Puppet phases, and exposes raw strings through the command registry and `puppet.inspect`. The native format is v13 when the new fields are nonempty. See [metadata contract and acceptance](frame-and-symbol-descriptions.md). AC-R228 introduces [phase-local JSON layouts](puppet-json-layout.md), using existing controls and no new file format. Acceptance: reproduce the documented example, verify phase changes, RGB alpha preservation, numeric limits, missing controls and native/raw clipboard events. Verify sparse Classic keys (both directions and Reset), F6 in Motion and Classic spans, and intermediate Stage/Properties agreement.

AC-R226 extends the R224 Puppet implementation with animated values, grouped editors and opt-in direct child selection. Format v12 is written for stored animation tracks or selectable targets; R225 remains a historical documentation checkpoint. No current Cargo, Windows GUI or export acceptance results are available. Run the ordinary workspace check/test/release workflow and the targeted checks in [Puppet controls](puppet-controls.md). Historical results do not certify R224–R233.

## Review boundaries

Separate reusable contracts, app UI, shared dependencies and experimental extensions into maintainable PRs with maintainer agreement. Keep historical progress records and distinguish source implementation, experimental design and runtime verification. Do not represent upstream's existing features as fork inventions. Exact differences from upstream and release acceptance are still required.
