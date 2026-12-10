# AniCraft fork — developer review and handoff (AC-R211 docs / AC-R210 runtime)

**Prepared:** 2026-12-10 · **Audience:** upstream AniCraft maintainers, reviewers, integrators and technical artists.  
**Primary proposal:** [UPSTREAM_PROPOSAL.md](../../UPSTREAM_PROPOSAL.md) · **Verification:** [verification.md](verification.md) · **Fork index:** [README.md](README.md).

## Review scope and evidence

The reproducible *source baseline available to this review* is the complete `ac.R205.zip` tree followed by the root-relative ZIP changes **R206, R207, R208, R209, R210**, in that order. The resulting runtime source is **AC-R210**. **AC-R211** is documentation and a revision stamp only; there is no claim of a compiled or published R211 binary. Earlier features are represented by the R205 snapshot and its dated progress/design records; they have **not** all been re-tested here.

| Evidence class | What it means | What it does not mean |
|---|---|---|
| Historical verified | Earlier merged Windows baseline build/test and R74 Python 156/156 in-app regression reports | Acceptance of today's Scene, rig, Hydra, caching or Reference Editor source |
| Current source candidate | Engine/GUI implementation present in provided R205–R210 code, documented regression test cases | Rust tests run, passing Windows GUI, pixel equivalence, platform portability or performance measurement |
| Proposed / not implemented | MovieClip exposed parameters, generalized property relationships/Python expressions | Any current command, format support or shipping date |

The code's actual command registry and serialized model take precedence over these notes. No current GitHub upstream HEAD, fork release tag or third-party binary was fetched to claim provenance here. The direct Craft Compositor lock SHA is recorded in [dependency policy](current-compositor-dependency.md).

## Main production extensions

| Workstream | Purpose | Start review in | Status |
|---|---|---|---|
| Namespaced external scene/symbol references | Reusable sources with host-owned instances and missing-link handling | [Reference Editor](references-editor.md), [linked symbols](referenced-symbols.md) | Source candidate |
| Linked scene MovieClip / Extended Scene | One transformed shot instance versus local derived scene with inherited, read-only source layers and local overlays | [Scene extension](scene-extension.md), [R205](../progress/2026-12-09-ac-r205-linked-movieclip-selection-and-hydra-layout.md) | Source candidate |
| Native NURBS and Debris | Native editable curves, keyed CV state, output/FX routing and bind-only refined geometry | [NURBS implementation](native-nurbs-keyframes-and-bones.md) | Source candidate |
| Modern LayerRig | Joints, IK continuity, pinned/sticky, effector MovieClips, geodesic/harmonic skinning | [Joint/effectors](layer-rig-joint-effectors.md) | Source candidate |
| USD/Hydra symbols | Independent optional 3D renderer, private RGBA pixels, Stage transforms, explicit bitmap Break Apart | [USD/Hydra](../usd-hydra-object.md) | Source candidate |
| FX and timing | Layer/folder FX, motion blur, typed Context, optional ComposeCraft editor and shared compositor | [Compositor context](composecraft-context.md), [library policy](current-compositor-dependency.md) | Mixed historical + later source candidates |
| Python / MCP | GUI scripting, addressed Engine operations, direct native GUI MCP endpoint | [Python API](python-object-api.md), [MCP](../control-protocol.md) | Historical tests for older API; current live transport unverified |
| Sequence Editor | Multi-clip assembly, signed-speed/overlap early prototype | [Sequence editor](sequence-editor.md) | Prototype; no release acceptance |

## Linked scene and Stage rendering

Source files: `crates/engine/src/cmds_references.rs`, `crates/engine/src/render_service.rs`, `crates/render/src/lib.rs`, `src/stage.rs`, `crates/engine/src/cmds_draw.rs`; source progress records R203–R207.

**Identity and selection.** A linked scene-as-MovieClip is one **host-owned** symbol instance, not a selected child from its source. Its Free Transform box is built from the **complete source Stage** rectangle mapped through the instance affine. A painted-geometry mouse hit visits source layers, and the drag changes only the local instance. Extended Scenes instead merge read-only inherited layers with editable local overlays and persist override metadata, not a copy of the base geometry.

**Source image.** R206 implements a private native-resolution linked-source image cache keyed by source identity, scene/frame and dependent state. Moving a host instance should not re-render unmodified source FX. Individual eligible flat-layer and built-in FX surfaces may also be reused across unrelated host edits; independent preparation uses bounded Rayon parallelism, and the final alpha composite remains ordered. Mask/group and external or stateful FX paths are deliberately conservative. Repeated cache hits and actual speedups require profiling on a current Windows build.

**Hydra drag.** Hydra supplies private cached RGBA pixels used by the same instance-transform pipeline. R207 retains both the current Stage set and a **clean backdrop omitting the moved Hydra instance**, avoiding stale old-position tiles. When moving stops, the backdrop and transformed GPU preview persist until the complete new composite is ready. A cold first drag can pay a one-time underlay cost. **Break Apart** intentionally materializes a normal raster-filled shape and Library bitmap, including resolved Hydra sources (R206). Never interpret ordinary Hydra updates as creation of new public Library bitmaps.

**Source boundaries.** The source `.anicraft` is not edited by host selection or inherited-layer overrides; its scene-linked frame image is transient. A true Extended Scene may require format version 10 (see its contract). External references are not recursively expanded across arbitrary foreign documents. Different per-instance local time offsets and unsupported GPU-only FX need explicit parity tests before broad claims.

## Reference Editor (AC-R208–R210)

- **Entry:** File → Create Reference… (immediately after Open), or the top item in Window → Reference Editor.
- **Creation:** pick `.anicraft` → one `reference.add` → new entry auto-selected; **Import scenes is enabled** by default. Cancel is a no-op and duplicate-derived namespaces are made unique.
- **List:** source namespace/path/status in fixed-size scrolling rows; selecting a source reveals its properties. Each row has enable/unload and confirmed remove; Reload Reference is individual, without a global Refresh All control.
- **Layout:** bounded default/max dimensions and finite path captions to avoid automatic growth over successive egui frames; tooltip/property field exposes full path.

A complete post-R210 Windows GUI acceptance run is **not** in the supplied evidence. See [detailed procedure](references-editor.md#windows-verification-not-yet-performed-for-this-review).

## Proposed reviewer sequence

1. **Build identity:** establish exact source Git SHA and `Cargo.lock` revisions; build the runtime source with the intended Python feature matrix. Record binary hash, compiler version, results and warnings.
2. **Link correctness:** test reference creation, duplicate namespaces, rename, source missing/disabled, save/reopen, import-scene defaults and Linked Scene MovieClip host selection across all source layers.
3. **Visual parity:** compare local scene, linked-scene instance and Extended Scene at native resolution on CPU and Stage/GPU. Include NURBS, masks, built-in FX, ComposeCraft FX, time offsets and Motion Blur.
4. **Cache and memory:** edit one source object or layer and measure whether independent images remain cached; verify no visual difference from cold rebuild, bounded cache memory and no stale FX/ROI contamination. Test Hydra drag first frame, fast move/release, source replacement and Break Apart.
5. **Automation and portability:** run Python API regression on the current build, direct authenticated GUI MCP Streamable HTTP, headless CLI, import/export and supported platforms; distinguish old `--bridge` regression from the direct-server test.
6. **Contribution boundaries:** choose small reviewable PR groups (references/model, scene extension, source render/cache, Hydra integration, LayerRig/NURBS, optional Python/FX). For each, preserve upstream format compatibility, licensing, attribution and tests. Do not assume the whole fork should be merged.

Full check-by-check matrix and test commands are in [verification.md](verification.md); no check in this list is claimed complete just because it appears here.

## Current review risks and explicit non-goals

- **No current Windows acceptance claim:** ZIP integrity and structural Rust checks reported in R206–R210 progress notes are not compilation, functional acceptance or benchmarks.
- **No live dependency HEAD claim:** `branch = "main"` and a lock SHA name a snapshot, not a current remote revision; resolve and test deliberately.
- **Potential compatibility boundaries:** Extended Scene version 10, linked reference semantics, source Layer FX parity, optional Hydra helper and Python/Qt lifecycle merit independent reviewer decisions.
- **Transport clarity:** AniCraft GUI direct MCP is the current app-to-app design; historical R76 CLI bridge notes must not be treated as current live protocol verification.
- **Deliberately pending:** production-ready Sequence Editor, MovieClip exposed parameter declarations, general cross-object property binding/Python expression execution, universal GPU FX parity and all-platform Hydra support.

**External presentation:** Send the [proposal](../../UPSTREAM_PROPOSAL.md) first, with this document, the [verification matrix](verification.md) and current source tree. It is a well-scoped *engineering discussion package*, **not a certified release or a claim of upstream acceptance**.
