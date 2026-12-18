# Proposal: production-oriented AniCraft extensions and upstream collaboration

Hello AniCraft maintainers,

Thank you for building AniCraft. We have been working on a fork to explore how its 2D animation workflow could integrate into a broader production pipeline. Rather than develop a separate animation application, we have tried to build on AniCraft's existing document, Timeline, Stage and command infrastructure.

We would like to share the results and discuss whether some of these directions could be useful upstream. The work currently covers:

- **Reusable assets and scenes:** external symbol/scene references, a Reference Editor, linked Scene MovieClips with independent instance timing, and Extended Scenes with read-only inherited layers, editable local layers and local visibility/FX overrides.
- **Native NURBS artwork and character rigs:** editable rational curves, colored strokes, animated appearance, vertex properties and attachments (create/edit/delete Pasted and Debris, animate attachment domains and CVs in binding space, add Debris phases and extract current geometry); a joint-based LayerRig with constraints, IK, MovieClip effectors, geodesic/harmonic skinning and deformation tools. A Preferences dropdown retains the original armature and manual Bind workflow alongside the new LayerRig, using the same toolbar buttons without converting existing documents.
- **Puppet MovieClips:** named-phase authoring with host-timeline animation, grouped color/vector editors and opt-in selection of direct child MovieClips; the Library definition remains unchanged. Recursive exposure and universal property coverage are not implemented yet.
- **Rendering and effects:** per-layer motion blur, ordered effects, typed geometry/context exchange with a shared compositor, and source/layer caching intended to improve interactive editing.
- **Optional 3D and pipeline integration:** USD/Hydra-backed scene instances, VectorCraft artwork exchange, embedded Python tooling and structured MCP/object APIs built around the native Engine rather than a separate document model.
- **Scene assembly and production workflow:** an early Sequence Editor prototype, scene/layer timing controls and persistent production notes.

The fork also contains independent companion-library and compositor work. We do not expect upstream to adopt these dependencies or the entire feature set. Some features are experimental, some are source-level candidates awaiting full build and interactive acceptance, and the Sequence Editor is still a prototype. We have kept unimplemented ideas, such as general property bindings and recursive MovieClip control exposure, separate from the implemented feature inventory.

The current proposal is AC-R276, documenting AC-R275 runtime source. Craft NURBS CN.017 or later is required for the batch CV API; the host lock must resolve a compatible published commit. The links below are intended for use after the documentation delta is applied and the chosen branch is published; they do not assert that upstream or the fork already contains this package.

The documentation is here:

- [Fork](https://github.com/iqch/anicraft)
- [Detailed upstream proposal](https://github.com/iqch/anicraft/blob/main/UPSTREAM_PROPOSAL.md)
- [Engineering documentation](https://github.com/iqch/anicraft/tree/main/docs/iqch)
- [Shared NURBS library](https://github.com/iqch/craft-nurbs) and [shared compositor runtime](https://github.com/iqch/craft-compositor)

We would appreciate your feedback on a few questions:

1. Which of these directions fit your plans for AniCraft, and which should remain optional integrations or separate projects?
2. What document/serialization, rendering, dependency and portability boundaries would you prefer, especially for references, native curve objects and the rigging system?
3. What would be a sensible first, independently reviewable contribution? We would be happy to split the work, adapt it to your architecture and provide focused tests and documentation rather than propose one large merge.

This is a request for an engineering discussion, not a claim that the fork is production-ready or a request for unconditional acceptance. We respect the project's existing direction and would like to find a practical way to collaborate if there is interest.

Thank you for your time and for the work you have put into AniCraft.

Best regards,  
Egor


**AC-R224–R226 — Puppet controls:** named-frame authoring, instance-local animated overrides, grouped editors and opt-in direct child manipulation. See [Puppet controls](https://github.com/iqch/anicraft/blob/main/docs/iqch/puppet-controls.md) for readiness, supported properties and current limitations. Source candidate; build and UI acceptance pending.

**AC-R227 — authored descriptions:** multiline text or JSON on scenes, symbols and individual keyframes (including named Puppet phases), editable through Properties and the description commands. The Puppet inspection API exposes raw symbol/phase descriptions; R228 adds declarative Puppet layouts using the existing external controls. [Contract and limitations](https://github.com/iqch/anicraft/blob/main/docs/iqch/frame-and-symbol-descriptions.md).

**AC-R228 — JSON Puppet layout:** phase-specific tabs, named RGB/RGBA/float/vec2 widgets, numeric ranges, existing exposed-channel validation and Description clipboard handling; Classic Tween resolves sparse Puppet keys and F6 captures exposed controls. [Protocol and acceptance](https://github.com/iqch/anicraft/blob/main/docs/iqch/puppet-json-layout.md). No new native document format.

**AC-R229 — contextual Puppet Controls:** a separate tab next to Properties, shown only when a single placed MovieClip in Puppet mode is selected. JSON layouts and child-filtered controls live inside it. Leaving Puppet or clearing the selection returns to normal Properties. No document format or animation changes. [Usage and acceptance](https://github.com/iqch/anicraft/blob/main/docs/iqch/puppet-controls.md).

**AC-R230 — Puppet layout extensions:** Phase selection moves into Puppet Controls. Authored JSON supports inline rows (`no wrap`), `pre-space` / `post-space`, `hidden`, rich text labels, local PNG/outline-SVG icons and explicit Python action buttons. First execution of each exact Python source requires session approval; no code runs on loading or changing phases. [Protocol and acceptance](puppet-json-layout.md#r230--layout-and-actions). No document format or animation changes.

**AC-R231 — frame Python modules and Puppet calls:** `python:run` executes inline code; `python:call` resolves a named callable in Python builtins or the current named frame module and passes the live Puppet instance. Frame Properties provides a separate Python editor; modules are loaded lazily after explicit approval, exposed as `puppet.module`, and cached per instance and phase. Nonempty source uses native format v14. [Protocol and acceptance](puppet-json-layout.md#r231--python-modules-and-calls).

**AC-R232 — shared Puppet icon lookup:** Puppet `icon` entries and button icons reuse the named asset resolver shared with Python menus. Extensionless Puppet names mean PNG; explicit SVG remains supported. [Protocol and acceptance](puppet-json-layout.md#r232--shared-icon-resources). No document or animation changes.

**AC-R233 — interactive Puppet validation:** `python:onChange` calls a named builtin/frame-module function with `(puppet, parameter, [old, new])` before committing a user edit. `False` vetoes, `True` or `None` accepts; scripts and animation bypass it. Exact-source session approval is required. No document format changes. [Protocol and acceptance](puppet-json-layout.md#r233--interactive-python-validation).

**AC-R234 — Native NURBS Regions:** two closed editable contours, independent color/gradient/bitmap fill, animated blend spline and compatible geometry, scale-aware native rasterization, and current-key Break Apart into bitmap plus both source curves. [Implementation and acceptance](native-nurbs-regions.md). Rust/Windows acceptance pending.

**AC-R235–R239 — animated NURBS attachments and editing workflow:** create Pasted curves and live Debris from two selected native objects; open pasted contours replace a base interval, closed pasted contours attach without replacing it. Edit the shared domain, Position, signed Scale, and individual CV offsets in the base's parameter/tangent/normal frame; weight is continuous, Corner is stepped. Debris supports Phase, Normal offset, instance RGBA, explicit new phase coordinates and extraction as independent current-frame NURBS. Colored NURBS additionally supports pasted vertex RGBA (not a separate material). Remove Attachment removes the binding and its animation from all authored states, with Undo. Only enabled open pasted replacement intervals on the same base must be disjoint, including across the periodic seam; closed pasted contours and Debris may overlap. Existing key values are preserved when editing a different key; F6/Key Attachment/Key CV, composed-contour picking, Shift selection and Build/Edit gesture corrections use the existing engine and Timeline. [Workflow, commands and limits](native-nurbs-attachments.md).
