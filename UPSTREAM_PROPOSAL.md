# AniCraft: production workflow extensions and an upstream collaboration proposal

**Upstream discussion proposal — 2026-11-30**  
**Repositories:** [storytold/anicraft](https://github.com/storytold/anicraft) · [iqch/anicraft](https://github.com/iqch/anicraft)  
**Integration baseline:** AniCraft 0.3.0; subsequent development candidates through R76 (documentation update R77). R74 in-application regression evidence is retained; R75/R76 are later candidates awaiting their own integration reports.

**Review resources:** [Engineering documentation](docs/iqch/README.md) · [Verification status and reproduction](docs/iqch/verification.md) · [Python API](docs/iqch/python-object-api.md) · [Agent API / MCP](docs/iqch/agent-object-api.md) · [Compositor integration](docs/iqch/composecraft-context.md)

## 1. Why we are developing these extensions

AniCraft is a promising foundation for 2D animation. We are exploring how it can participate in a larger digital production workflow: reusable artwork and animation, independent scene files, non-linear assembly, compositing, and pipeline-specific tools. The aim is to let artists and technical teams work within AniCraft while connecting it to the rest of their production environment, rather than duplicating its animation engine or replacing its existing workflow.

Our fork is an experimental implementation of these ideas. We would like to discuss them with the upstream maintainers, understand their priorities and architectural requirements, and identify changes that might be useful to the wider AniCraft community. We are not asking maintainers to accept the entire fork as a single merge or adopt every external dependency. The development work is offered as a practical basis for discussion and review.

## 2. Main areas of work

| Area | Implemented or prepared in the fork | Production purpose |
|---|---|---|
| External references | Namespaced external symbol libraries and scene documents; persistent linked instances, refresh/relink, missing-source handling; read-only scene inspection in Stage and Timeline; host-side visibility and motion-blur overrides | Reuse assets and shots across documents without embedding all source content in each file |
| Sequence Editor | A separate non-linear scene assembly editor with local/referenced clips, tracks, overlaps, trimming, signed speed, retiming and opacity | Assemble and revise multi-shot animation without flattening each source scene |
| Animation timing | Per-layer before/after authored-range modes (Off, Hold, Continue); independent scene duration | Control exposure and nested animation outside authored frames without creating artwork in empty layers |
| Motion blur | Per-layer shutter, weighted exposure curve, temporal/subpixel sampling, deterministic stochastic sampling, reconstruction filters and preview bypass | Control temporal appearance and trade interactive speed against render quality |
| Effects and compositing | Ordered, reorderable and individually bypassable layer FX; WGSL packages with parameters; ComposeCraft graph editing and embedded execution via the shared compositor, including OpenFX hosting | Enable procedural image effects and reusable compositing graphs within animation projects |
| Artwork exchange | VectorCraft → AniCraft transfer of supported vector/raster content in update, copy and raw modes; stable symbol refresh and group-as-one-symbol behavior | Reuse externally authored artwork without unnecessarily destroying instance animation |
| Production metadata | Persistent scene/layer descriptions, Movie Explorer editors and JSON export/merge | Keep notes, hand-off information and machine-readable context with a project |
| Agent automation | Structured MCP object reads and addressed mutations, common Engine validation and history; separate headless and live sessions | Allow pipeline agents to inspect and edit authored documents without a separate document model or arbitrary Python execution |
| Python extensibility | Optional embedded CPython, an `anicraft` module, startup scripts, menu registration, PySide6/asyncio integration, a dockable script workspace and an object-oriented API spanning documents, layers, keyframes and artwork objects | Allow project-specific tools, document automation and integration with external production systems |

These are areas of fork development, not a claim that every underlying capability originated in this fork. Existing upstream functionality is reused where possible. A patch-by-patch comparison against the maintainers' chosen target revision is still needed to determine the exact contribution boundaries.

## 3. Python: the proposed integration surface

The original command/Engine architecture remains the underlying execution mechanism. The Python interface is intended to be a convenient, in-process layer over the same document and GUI state, not a competing document model or a replacement for the existing CLI/control interfaces.

R62 introduced the upper-level object API; R71 extended it to authored keyframes and artwork objects. R74 regression tests exercise both levels in the running Windows application. R75 extends local scene properties, layer/folder MotionBlur and per-instance Effect parameters (including ComposeCraft Context). R76 adds a shared GUI-thread object service and transport-independent Engine validation for Python and MCP; these later additions have not yet been confirmed by a real R75/R76 regression report.

```text
anicraft
├── documents: Documents
│   └── Document
│       ├── references: Reference[]
│       └── scenes: Scene[]
│           └── timeline: Layer / LayerGroup tree
│               ├── MotionBlur
│               ├── Effect[]
│               └── Keyframe
│                   └── Object (including nested children)
├── templates: Templates
│   └── Template
└── ui: UI
    ├── viewport: Viewport
    ├── timeline: Timeline
    └── menu: Menu
```

- Open documents are identified by process-local document handles rather than whichever tab happens to be active. The candidate supports opening/creating documents, saving, Save As, saving copies and saving/using templates.
- Scene enumeration includes direct scene references. External content is read-only; host overrides are distinct from source modification. Reference and Template entries and external artwork are snapshots. Local scene, layer, keyframe, object, MotionBlur and Effect handles support addressed edits with revision checks; after external edits or Undo/Redo, reacquire handles from the document.
- The UI objects expose viewport/timeline state; the menu registry supports application-specific commands. Full viewport and timeline manipulation is not yet provided.
- The revised console has a dockable two-pane editor/output design, multiple script tabs, import/export without retaining external file paths, profile autosave, code or selection execution in a persistent interpreter session, Python highlighting, ANSI-styled output, Unicode text and standard editing shortcuts. Complete terminal emulation, guaranteed color emoji rendering and code folding are not claimed.
- Python is optional at build time. The verified runtime target is Windows with CPython 3.14; the intended native targets remain Windows, macOS and Linux. PySide6 is optional for custom tools, not a replacement for AniCraft's native GUI. See [cross-platform build and runtime review](docs/iqch/cross-platform-build.md) for clean-checkout Cargo commands, interpreter selection and open portability checks.

**Current scope and release boundary:** the implemented lower-level API enumerates authored keyframes and nested artwork objects, reads their properties and changes supported fields through native undoable document transactions. It addresses inactive documents without changing the playhead and rejects stale or read-only handles. Arbitrary path geometry editing, rig internals, creation/deletion of keys and traversal of symbol definitions are not yet covered. The agreed minimum object-API milestone has passed its regression run; this is not full API or GUI certification.

### Structured agent automation (R76 candidate)

The existing authenticated MCP interface is extended with `anicraft_objects` (reads) and `anicraft_object_edit` (mutations). Both use structured operation names and JSON arguments. Live MCP and embedded Python share the application object service; headless MCP owns one Engine session. Authored reads, revision checks, property/FX validation and undo history are shared. Live requests can address inactive documents and restore the previous active tab. File-root checks, reference read-only rules and the existing live request queue remain in effect. Arbitrary Python execution, Python menu registration and new viewport/timeline setters are not exposed to agents. The interface is not a full sandbox for existing documents or external plug-ins. R75/R76 tests are supplied, but real MCP headless/live results remain pending.

The current model has layer/folder MB and FX, not a scene-level effect stack or exposure. The Python API can edit supported scene properties and individual FX parameters, but not the ComposeCraft graph itself.

## 4. Shared libraries and integration boundaries

The integrated source uses [craft-nurbs](https://github.com/iqch/craft-nurbs) for shared NURBS-related functionality and [craft-compositor](https://github.com/iqch/craft-compositor) for the common composition runtime. ComposeCraft is intended to edit a graph; AniCraft executes the saved graph in its own runtime. The architecture avoids requiring a full sibling application checkout merely to build the host. The external editor and compatible OFX plug-ins are required only for the corresponding workflows; plug-in compatibility is not universal.

A newer compositor contract (CORE-R22) provides per-effect typed Context, parameter bindings between nodes and to Context fields, and named animation splines (`AnimCurve`). `frame` is the integer local frame; `time` is its fractional frame coordinate, not seconds. The host owns timing, and editable Context fields are exchanged with ComposeCraft; each FX instance has its own dictionary. This allows procedural animation parameters to follow the host scene. ComposeCraft R12.62 adds curve editing and fractional preview. The R74 tests cover stored Context values, not real rendered binding/curve output; end-to-end integration remains a separate check.

The verified integration baseline pins `craft-nurbs` at `2ba2b47b9142288e6c73da89246b950a7553dc94` and `craft-compositor` at `b49de0728dc28f603b1bd3d70035d151e5f4c501` in Cargo.lock. Those are historical verified pins, not a guarantee about a subsequent dependency update.

We welcome review of whether these boundaries, dependency choices and the Python feature are acceptable to upstream. The upstream [AGENTS.md](AGENTS.md) prefers Rust-only applications and Git dependencies from storytold; the optional interpreter and our shared repositories are explicit topics for maintainer agreement, not assumed exceptions. We should verify license compatibility, distribution requirements (including Python, optional GUI tools and OFX), feature isolation, build reproducibility and cross-platform support before proposing distribution. The upstream project's existing licensing, attribution and governance must be respected.

## 5. Integration and verification status

The important distinction is between the **tested merged baseline** and **later development candidates**. We do not claim all work through R76 has passed the baseline's test suite. The newer in-application Python regression run is separate evidence.

| Scope | Evidence / status |
|---|---|
| Merged 0.3.0 source | Local integration completed; merge commit `1d15e3aec0cfb4a3aa17cc5c2f18afe8cf4ef25d`, tree `6b453a1092e98cf28d486135b0349260358eee4f`. No upstream acceptance is implied. |
| Baseline release tests | Windows, Python feature enabled, locked dependencies: 2,673 independent successful test executions plus one nested successful execution; zero failures, 21 ignored. Cargo exit code 0. |
| Baseline release artifacts | Desktop and CLI release builds completed with exit code 0; executable hashes recorded; CLI help smoke check and desktop startup reported. This is not full end-to-end GUI certification. |
| References, sequence, motion blur, FX, bridge and shared libraries | Present in the tested integrated source. The workspace suite ran successfully; individual interactive and plug-in scenarios still need a documented acceptance matrix. The earlier fork documentation records a Windows smoke test, not cross-platform coverage. |
| Python/Qt window integration | User confirmed that disabling the nested Qt native-event pump removed the reproduced resize freeze. Later ownership/modal-dialog changes improved dialogs in user testing. Native popup probe verified a submenu action, but the general floating-window/main-menu layering problem remains unresolved. |
| R62–R74 Python object API | 156/156 automated checks passed in the running Windows application on 30 November 2026: 151 synchronous regression checks and 5 asynchronous checks. No failed checks; no original documents changed or test tabs retained. See breakdown below. |
| R75 Scene/MB/Effect API | Source and dedicated tests prepared; facade mocks passed, real integration report pending. |
| R76 structured Agent API | Source and headless/live MCP tests prepared; shared Engine validation and live service, real build and regression evidence pending. |
| Context/Binding/AnimCurve | CORE-R20 build/tests reported successful; newer CORE-R22 and editor R12.62 require their own end-to-end validation. |
| R63–R71 console | Dockable multi-tab script workspace and editor/output UI implemented. User has exercised the console; the complete manual acceptance matrix (keyboard, ANSI output, autosave and restoration, docking and PySide) remains open. |
| Build/publish workflow | Staged replacement preserves the previous application during compilation and supports retrying publication. File-level simulated tests reported; a real failed build was observed. Full final Windows transaction validation remains open. |
| Other platforms / CI | No current evidence of a complete Linux, macOS or WASM validation or a final release CI run. |

### Reproducible baseline evidence

The original R55B report (28–29 November 2026) contains the full workspace test log, release build log, dependency state and hashes. It records these successful commands:

```sh
cargo test --workspace --release --features anicraft/python --locked --jobs 1 --timings --no-fail-fast -- --test-threads=1
cargo build --release -p anicraft -p anicraft-cli --features anicraft/python --locked --jobs 1 --timings
```

There were no compiler-warning lines in those two baseline logs. The test log contains 51 result summaries totaling 2,674 passes including the nested execution. The one-job setting was chosen for that machine's memory constraints, not proposed as an upstream build default. The baseline results do not establish the status of later source changes.

See the [engineering notes](docs/iqch/README.md) and [verification record](docs/iqch/verification.md) for implementation details and reproduction instructions. The original diagnostic reports are retained separately; sanitized excerpts can be supplied for review. Raw machine-specific logs are not included in this proposal.

### R74 in-application Python regression evidence

Executed 30 November 2026 using the embedded Python interpreter in the Windows desktop application, not a simulated backend.

| Suite | Passed | Coverage |
|---|---:|---|
| R62 upper-level API | 56/56 | Documents, templates, scenes, references, layer tree, UI/menu, compatibility |
| R71 lower-level API | 30/30 | Authored keyframes, nested objects, addressed edits, Undo/Redo, persistence, reference and stale-handle protection |
| R74 extended API | 64/64 | Save As safety, metadata and resumable steps, property validation, locks, motion blur settings, symbols/tweens, independent typed FX Context dictionaries and persistence |
| Session cleanup | 1/1 | Original documents unchanged; no retained test tabs |
| Async API | 5/5 | Cooperative coroutine, execute_async, queued Qt callback arguments and coroutine scheduling |
| **Total** | **156/156** | **PASSED** |

The aggregate report includes 151 checks; the separate asynchronous report adds five. The separately supplied extended report is byte-identical to the nested extended report and is not counted twice. The FX tests validate stored data and validation/Undo/Redo, not raster output. Manual console/PySide testing, real compositor rendering and exchange with the external editor remain separate acceptance tasks. The report labels identify the test suites; they are not a complete release provenance record.

Reproduction: run `scripts/tests/regression/run_python_api_regression.py` and then `scripts/tests/regression/python_async_api.py` in the embedded console. See [current regression instructions](docs/iqch/verification.md#reproduce-on-the-current-candidate) for setup and the separate test package if the scripts are not installed. The original aggregate and asynchronous reports are retained separately.

## 6. What we would like to discuss with maintainers

1. Which production workflow extensions align with AniCraft's direction, and which should remain in independent tools or optional integrations?
2. What public command, document and extension APIs should the Python and MCP interfaces share? Is an optional embedded interpreter acceptable, or would another extension mechanism be preferred?
3. What document-format compatibility rules should govern references, sequence data, timing settings and FX metadata?
4. What dependency and portability requirements apply to shared geometry/compositor libraries and optional OpenFX support?
5. How should dockable native windows and the main menu be coordinated within the existing GUI architecture? The current floating-window ordering limitation is a separate open issue.
6. What contribution breakdown, tests, documentation, review procedure and maintenance responsibilities would make these changes practical to evaluate?

We are prepared to adapt the design to maintainer feedback, separate changes into reviewable increments, and keep features that do not fit upstream in our fork or standalone libraries. No all-or-nothing merge is assumed.

## 7. Proposed preparation before public release

These tasks do not block initial contact with maintainers; they apply to the eventual selected release candidate.

- The implemented document-to-keyframe-to-object API has passed its minimum regression gate (156/156). Complete the R75/R76 regression runs (including headless and live MCP), manual console acceptance and retest the API on the final release candidate; document remaining API limitations and verify real compositor rendering/exchange separately.
- Record a clean final candidate revision and dependency lock; run the appropriate automated suite and targeted Windows end-to-end tests. Verify native builds with and without Python on Windows, macOS and Linux, preserve the non-Python web build, and make the regression runners portable. See the [acceptance matrix](docs/iqch/cross-platform-build.md#acceptance-matrix-not-yet-executed-on-all-targets).
- Reconcile fork-specific documentation with the selected upstream revision; prepare a precise contribution inventory and format-compatibility examples. Audit licensing, attribution, build prerequisites and packaging.
- Publish a clearly labeled fork release only after these gates are met and publication is authorized. Discuss an upstream contribution plan separately, according to maintainers' preferences.

The goal of this document is to open an engineering conversation, not to declare a production-ready release or request unconditional acceptance. We would appreciate feedback on the direction, the interfaces and the scope of a first contribution.
