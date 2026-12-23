# Desktop GUI and workflow refinements

> **Document reviewed:** 2026-12-08 (AC-R173 source label). **Status:** Fork-specific additions layered on top of upstream AniCraft 0.3.0; some workflow details describe earlier development stages.

This page groups smaller workflow changes that are important for integration but do not justify changing upstream feature design documents. Larger topics have dedicated pages.

## Configurable default stage color

`ANICRAFT_DEFAULT_STAGE_COLOR` sets the **initial stage/background color** for a new document, and is used when showing the new-document template thumbnails. Accepted values are `#RRGGBB`, `RRGGBB` and `0xRRGGBB` (case insensitive for `0x`). An invalid value or a missing variable falls back to white.

Example Windows CMD:

```bat
set ANICRAFT_DEFAULT_STAGE_COLOR=#202020
scripts\build\build.cmd
```

The environment variable is evaluated by the running AniCraft process when a new document/template is instantiated. It does **not** retroactively recolor every already-saved document.

## Remote/API Control

A compact control widget is available in the upper-right area of the desktop UI. It exposes the control/remoting status and whether the AniCraft endpoint is available. Our VectorCraft exchange workflow uses AniCraft's default port `7980` and VC's default port `7979`. The control surface is a deliberate UI affordance; it does not authorize arbitrary Python execution by remote peers.

When troubleshooting a VC→AC send, first check that the receiver control endpoint is enabled and that the source application is sending to the correct destination. Details of supported object modes are in [vectorcraft-exchange.md](vectorcraft-exchange.md).

## Movie Explorer action icons and note windows

- Scene/layer rows have compact **edit-description** buttons; hover text tells which scene/layer will be edited.
- Export/import actions in the Movie Explorer header open JSON dialogs, with bundled icon fallbacks and optional named asset icons.
- Independent note windows can remain open for multiple rows; text changes apply immediately to document data, with Undo handling.

See [scene-and-layer-descriptions.md](scene-and-layer-descriptions.md) for data and merge semantics.

## Docked Python Console

The embedded Python Console is a dockable panel. It can be placed alongside Timeline or elsewhere using normal dock mechanics. The console is a multi-tab script editor and read-only ANSI transcript, with selection execution, standard text shortcuts, one shared interpreter, and profile persistence every 25 seconds and before Run. Load/Save import/export independent scripts; external file paths are not retained. Previous/Next execution history has been removed. Unicode display depends on the available fonts; full color emoji and terminal emulation are not guaranteed. It was added without turning AniCraft into a Qt application: Qt remains an optional co-host for external tools.

See [python-embedding.md](python-embedding.md). The console floats exactly like Timeline; the general native floating-window/main-menu stacking issue remains open. Windows PySide ownership and modal behavior are documented separately in that page.

## Asset-based icon search

To keep custom/pipeline menu icons separate from built-in GUI assets, `ANICRAFT_ASSETS` supplies additional icon search roots. The same naming convention can decorate Python menu items and chosen compact controls. Supported icon files are PNG/SVG. The search is by **name**, not by unrestricted local paths.

In the development iteration, compact icons were added for dock panel categories: Actions, Movie Explorer, History, Library, Output, Properties, Swatches. These coexist with upstream's general dockable-panel and collapsed-dock machinery; do not rewrite upstream panel behavior as a fork-only feature.

## Layer Properties additions

The Layer Properties dialog includes distinct **Before first frame** / **After last frame** selectors with `Off`, `Hold`, `Continue` modes, plus the original layer controls. Changes are applied as one command/Undo step. Scene duration can independently extend the playback length. Detailed semantics are in [layer-boundaries-and-scene-duration.md](layer-boundaries-and-scene-duration.md).

## Build-time and release workflow

The locally maintained Windows Release process (`scripts/build/build.cmd`) is described as building the Python-enabled desktop, stamping build time and staging runtime files. Its exact job count and script behavior must be checked against the local script: it is **not included** in the supplied R172 source snapshot. The working fork was merged from a tested integration branch into the dated `stable_16112026` checkpoint and then into `main`.

- `target/_cargo_cache`: permanent Cargo target; `target/_cargo_build`: staged publication; `target/release`: published executable(s) and runtime files. Compilation does not remove the currently published application. A successful publication removes staging; if a file is busy or replacement fails, the staged build remains for retry and the transaction attempts rollback.
- `build.cmd publish` retries an already staged update without rebuilding. A normal invocation also attempts any pending publication first. `build.cmd resume` skips dependency update and clean and uses `--locked`; use it only when the lock already matches the intended sources. A normal build updates shared library dependencies and cleans local release crates, retaining the dependency cache.
- Reports go to `scripts/build/reports`. The desktop build does not update the CLI; use the separate CLI command in [verification.md](verification.md).
- `ANICRAFT_SHOW_REVISION=ON` shows the internal source revision in the start page, title and About; `ANICRAFT_REVISION=ON` remains a compatibility alias for older local launch scripts. When both variables are set, `ANICRAFT_SHOW_REVISION` takes precedence. The source revision is built from root [`REVISION`](../../REVISION) by `build.rs`; update that file for **every new AniCraft delta**, including non-Rust revisions. The current source label is **AC-R176**; it does not certify a successful build or a tested executable. The embedded Craft-Compositor revision is reported separately from its compiled runtime.

For agent automation, see [agent-object-api.md](agent-object-api.md).

Upstream is developing rapidly. Avoid interpreting a change in `.exe` size alone as breakage. Keep integration/verification work in a temporary branch, preserve a dated stable checkpoint, verify the desktop smoke test, and only then merge into `main`.

### Smoke test

1. Start desktop Release and create a document with a custom default stage color.
2. Check that templates show the same default color.
3. Open Layer Properties, toggle the before/after controls and Undo once.
4. Open the Movie Explorer, edit notes in two windows, export/import JSON.
5. Open the Python Console and test a pipeline menu with a custom icon.
6. Start a PySide6 tool window by callback and close it normally without hanging the app.
7. Enable remoting and send a selected VC object; inspect the result and error status.
8. Save/reopen `.anicraft`; check that notes, layer modes, scene duration, and VC source metadata persist.

## Non-goals

The changes here do not promise platform parity for Qt ownership, a cross-platform installer with an independently bundled Python standard library, a generic remote Python execution API, or preservation of every experimental upstream workflow. Those require separate release/CI verification.

## Render Diagnostics (R363–R364)

Open **Render Diagnostics** from the renderer/FX controls (formerly ComposeCraft FX Diagnostics). Capture Stage includes Stage entries; the report includes revision, errors, worker/batch/queue status and renderer information. **Copy all** copies status and log; **Copy renderer status** copies status only. Ctrl+C in the focused diagnostics text or detached window copies selected text, or the full report when no text is selected. Native clipboard writes report success or an error. Reset Renderer retains its explicit preview-reset role.

R363 releases mutable thread-local cache borrows before computing cache misses in native motion and skin smoothing. A caught renderer panic can fail a frame without terminating the application; the first RefCell panic per process additionally records location and a forced backtrace in the application log. This is not a guarantee that every renderer panic is eliminated.

## Shared section headers (R367–R370)

Collapsible headings in Properties and other panels using the shared section component use a 14-point heading font, bold when available, and a neutral `#999999` border, left strip and focus outline. Hover background remains theme-dependent. Disclosure and existing open/closed state are preserved.

See also [unified Motion Editor](motion-editor.md).

## R377–R382 — Timeline navigation and Stage performance

Scene selection and symbol breadcrumbs are above the Timeline toolbar, including the floating Timeline. The duplicate Scene selector and former Stage header controls (dimensions, Onion skin, Clip Stage and Zoom field/list) are removed from that location, not from the underlying functionality. With the pointer over Timeline, U ascends one level and Ctrl+U returns to the originating scene or root Library symbol; elsewhere Ctrl+U retains Preferences.

R380 prepares shared rig deformation data once per layer pose, expands the NURBS raster cache to 64 entries and a 64 MiB pixel-buffer budget, and batches small independent NURBS raster jobs (up to four) while preserving compositing order. Interactive background Stage work can cancel obsolete requests between layers and object groups; incomplete display lists are not published. Export is not cancelled by scrubbing.

Render Diagnostics reports cumulative process-wide skeleton, deformation, NURBS raster and layer FX timings and call counts, plus cache hits, misses and memory. Parallel task times may exceed elapsed frame time. No measured speedup or pixel-equivalence guarantee is asserted.
