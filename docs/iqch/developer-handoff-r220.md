# Developer handoff — AC-R220

**Date:** 2026-12-15. **Status:** final proposal text and source candidate, not a verified release.

Reconstruct the review source by applying `ac-R219-20261213_1509.zip` to `anicraft.R218.zip`, then the AC-R220 root-relative delta. Craft NURBS R10 was supplied separately; no library changes are required by this delta. The upstream baseline/merge boundaries must be agreed with maintainers before making PRs. No live GitHub comparison or publication was performed.

Start with [UPSTREAM_PROPOSAL.md](../../UPSTREAM_PROPOSAL.md), [issue](upstream-issue.md) and [engineering index](README.md). Historical details and evidence are retained in [R211 handoff](developer-handoff-r211.md) and [verification](verification.md). The R211 evidence applies only to the cited earlier revisions.

## Current source inventory and acceptance matrix

| Area | Source/contract | Acceptance required |
|---|---|---|
| References / scenes | [References](references-editor.md), [Extended Scenes](scene-extension.md), [R218 speed](../progress/2026-12-10-ac-r218-movieclip-playing-speed.md) | Reload/unload, nested instances, base/derived overlays, local overrides, time/selection and source immutability. |
| Native NURBS | [Native geometry](native-nurbs-keyframes-and-bones.md), [R219 attachments](native-nurbs-attachments.md) | Curve import/edit/export, local/stage transforms, domain conflicts, phase/color, keyframes and deforming overlay parity. |
| Bones | [LayerRig](layer-rig-joint-effectors.md), [R220 switch](bone-system-preference.md) | Legacy shape/symbol/native authoring, manual Bind, modern chain creation, joint/pivot/IK, T-pose, constraints, effectors, skinning, coexistence, save/reopen and Undo/Redo. |
| Hydra | [USD/Hydra](../usd-hydra-object.md), [R215](../progress/2026-12-10-ac-r215-hydra-clipboard-xpu.md) | Source replacement, camera, frame update, dragging/FX, delegates and platform helper availability. |
| Render/cache/FX | [Context](composecraft-context.md), [R217](../progress/2026-12-10-ac-r217-stage-cache-tint-point.md) | Motion blur, FX, native geometry/point Tint, empty layers, cache invalidation/memory/static holds, preview/export parity and profiling. |
| Pipeline | [Python](python-object-api.md), [MCP](agent-object-api.md), [exchange](vectorcraft-exchange.md) | Native/Python command parity, live and headless lifecycle/security, exchange and startup scripts; Windows and non-Windows supported builds. |
| Sequence and metadata | [Sequence prototype](sequence-editor.md), [notes](scene-and-layer-descriptions.md) | Trim/retiming/references, persistence and production usability; no finished editor claim. |
| Companion projects | [Status](companion-compositor-status.md) | Independent runtime/editor builds and tests; pinned integration SHA, dependency/license review. |

## Latest change

AC-R220 changes the GUI routing of the shared Bone and Bind tools plus documentation. It does not introduce new engine commands, file-format fields or dependencies. Root REVISION is AC-R220 and `build.rs` embeds the revision. Run the ordinary workspace check/test/release workflow, then the targeted GUI checks in [bone-system-preference.md](bone-system-preference.md). Rust toolchain and Windows GUI were unavailable in this preparation environment. New regression tests are present but unexecuted. No release, Git push, or issue submission is claimed.

## Review boundaries

Separate reusable contracts, app UI, shared dependencies and experimental extensions into maintainable PRs with maintainer agreement. Keep historical progress records and distinguish source implementation, experimental design and runtime verification. Do not represent upstream's existing features as fork inventions. Exact differences from upstream and release acceptance are still required.
