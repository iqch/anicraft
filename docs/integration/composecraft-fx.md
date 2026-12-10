> **Historical integration log:** AC-FX-R01–R16 instructions in this page refer to earlier ComposeCraft application releases and a former sibling path checkout. **They are not current R173 build prerequisites.** Current native packages are downloaded from `iqch/craft-compositor/main` and resolved via AniCraft `Cargo.lock`. For current dependency instructions see [current compositor policy](../iqch/current-compositor-dependency.md). External ComposeCraft is optional for editing graphs.

# ComposeCraft composition as an AniCraft layer / folder FX (AC-FX-R09)

## Concept

AniCraft owns each effect instance in a layer's ordered `fx_stack`, with package ID
`anicraft.composecraft.graph`. The value `parameters.script` embeds a complete,
portable ComposeCraft JSON script. Layer/folder composite pixels stay **inside
AniCraft**, in premultiplied RGBA32F memory. `composecraft-runtime` runs the
same `composition-engine` and `composition-node-registry` (including the normal
native OpenFX host) that ComposeCraft uses.

The embedded integration has one reserved input Reader named `AC_LAYER` and
one reserved output Writer named `AC_RESULT`. The Writer is the script render
output. A Viewer may exist as an editing aid, and other file-based Reader nodes
are permitted independently of `AC_LAYER` (ComposeCraft R12.28 and later).
References to other AniCraft layers are not automatically provided as inputs.
The embedded engine overrides the working canvas and frame on each call;
there is no implicit color-space conversion.

## Native development / build (current R173 source)

The **native runtime** is built from GitHub `https://github.com/iqch/craft-compositor`, branch `main`, through the three direct workspace dependencies `composecraft-runtime`, `composition-core` and `composition-engine`. There is no requirement to clone ComposeCraft beside AniCraft or to install a numbered editor release. To obtain the latest available GitHub commit, refresh `Cargo.lock` **before** building; see [current dependency policy](../iqch/current-compositor-dependency.md). `cargo build --locked` alone will not advance the lockfile.

The GUI editor is **separate and optional**, required only to open and modify graphs externally. Its compatibility with the shared library must be integration-tested against the actual installed editor. The native OFX host loads locally installed compatible plug-ins in AniCraft's process. WebAssembly embedding of this native runtime is outside the original implementation scope.

Set `COMPOSECRAFT_EDITOR_EXE` to the complete path of the executable produced by
the ComposeCraft GUI build, for example:

```
COMPOSECRAFT_EDITOR_EXE=C:\Users\papoi\Documents\GitHub\composecraft\target\release\composecraft.exe
```

Open Layer FX, select an ordinary local layer or folder, select **Add ComposeCraft
FX**, then **Edit graph…**. Each FX instance starts one dedicated ComposeCraft
process. Several distinct FX instances can have editors open concurrently; a
second click on the same FX does not start a duplicate. The editor title contains
scene, layer and instance. Saving an AniCraft document persists the graph with
that FX. The session file is temporary; it is not the authoritative document.

## Per-editor Control port (AC-R104)

For every ComposeCraft editor launched by AniCraft, the host selects a separate
available loopback TCP port. It sets **`COMPOSECRAFT_CONTROL_PORT`** to that
port in the child process environment only, without changing AniCraft's own
environment or any other ComposeCraft instance. `ANICRAFT_CONTROL_PORT` remains
reserved for AniCraft's own Control API.

ComposeCraft reads `COMPOSECRAFT_CONTROL_PORT` at GUI startup and enables the
loopback Control listener exactly as for `--control PORT`, without requiring
an extra CLI argument or wrapper. A numeric `--control-port PORT` or
`--control PORT` explicitly overrides the environment port; `--no-control`
disables the listener. Without a port in the environment or command line,
`--control` by itself opens a normal GUI without remoting.

The port is an ephemeral per-process connection parameter, not saved in the
AniCraft document or the ComposeCraft effect script. If the selected port
becomes unavailable between allocation and binding, ComposeCraft reports a
bind error and keeps its GUI open; it does not fall back to a shared port.

## Sync and document updates

The ComposeCraft GUI starts with `--anicraft-effect-file SESSION.json`,
`--anicraft-effect-raster SESSION.png`, and `--anicraft-effect-title TITLE`.
AniCraft exports the current input to the selected FX as a PNG **before**
launching the remote editor, so its Viewer can display it immediately.
Pressing `V` in the remote editor or clicking Viewer **Refresh** writes a
request file; AniCraft refreshes the same PNG from its latest Stage state and
ComposeCraft reloads it into the Viewer. Onscreen controls remain interactive
over that image. The image and refresh request are temporary local session files,
not serialized into the AniCraft document. The editor writes a complete script
snapshot through an atomic file rename when graph/settings change.
AniCraft checks the file periodically (100 ms), validates the boundaries, and
applies the new script via `layer.fx.script.set` (undoable, correct scene/layer/FX).
Pure layout edits do not trigger a render, but are flushed when the editor closes.
That final snapshot is read before the session file is removed. If the editor
crashes, the last valid snapshot remains in the AniCraft document.

AniCraft's CPU compositor handles both layer and folder FX, including raster
export. Stage falls back from its GPU rasterizer to the CPU pipeline when any
ComposeCraft FX is enabled; the renderer reports errors rather than silently
ignoring the effect. In the interactive Stage preview (AC-FX-R12 and later), ComposeCraft FX execute
once at the document's native Stage resolution, independent of the Stage's zoom,
pan and screen-tile size. The finished premultiplied raster is cached for that
document state/frame and only resampled for screen presentation. The FX graph
never receives a screen tile as its working canvas, so Crop/Pan/Merge and OFX
coordinate parameters cannot restart at a tile edge. The CPU export path
continues to render at its explicitly requested output resolution; an export
scale other than 1.0 can intentionally produce a different number of raster
pixels, without being affected by Stage zoom.
The remote Viewer displays the input to the edited FX, including earlier effects
on that layer but excluding the edited FX itself and any following effects.
Crop parameters are passed back through the script and the embedded runtime
returns Crop raster metadata. AniCraft masks pixels outside the Crop rectangle
to transparent, without changing the Stage dimensions. Recheck the AniCraft
Stage and export after each Crop adjustment.

## R09 validation (Windows)

1. Build ComposeCraft R12.29, then AniCraft AC-FX-R09 with both checkouts side-by-side.
2. Assign a composition FX to a layer and verify the initial `AC_LAYER → AC_RESULT` passthrough.
3. Open the editor and confirm the input raster appears in the Viewer **immediately**.
4. Change the source artwork on Stage, press `V` in ComposeCraft, and verify the
   image updates without reopening the remote editor.
5. Select Crop: the two unlabeled draggable corners must appear over the raster.
   Drag one across the other in both axes, then verify normalized origin/size
   in the Inspector and transparent pixels outside Crop on the AniCraft Stage.
6. Change an upstream effect, refresh the input raster and confirm the new input.
   Change only graph layout, close/reopen the editor, and confirm persistence.
7. Test a second FX and folder independently, save/reopen, and export an image.
8. Exercise OFX failure handling and inspect Diagnostics; verify unfiltered
   pixels are preserved on error rather than causing a blank Stage.

The source patch has been inspected statically, but **must be compiled and tested
in the native Windows toolchain** before it can be considered verified.

## AC-FX-R02 Stage error isolation

When the embedded graph fails during interactive Stage rendering (including a
motion-blur sampling pass), AniCraft preserves the editable scene by drawing the
unfiltered display list instead of discarding the entire rendered tile. The FX
failure is reported in the Stage status bar and as the CPU fallback reason in
the Layer FX panel. This is a **preview-only safety behavior**, not a substitute
for fixing the failing graph: image/video exports still report the original
composition error, and never silently export an unfiltered result.

With a newly assigned ComposeCraft FX, the default `AC_LAYER → AC_RESULT` graph
must act as an identity effect: keyed shapes must look unchanged. Tests cover
both the default passthrough and a failed graph with existing keyframed artwork.

## AC-FX-R03: diagnostics in AniCraft

Layer FX now has **ComposeCraft Diagnostics**. It opens a separate non-modal
window with a bounded in-memory journal (300 latest records), **Copy all**,
**Clear**, and **Capture Stage**. It does not require a running ComposeCraft editor
and does not send any image data over remoting.

For each rendered Stage picture revision and frame, AniCraft records the first
completed tile result: scene/frame, picture key, enabled FX names/instance IDs,
CPU/GPU path, tile dimensions, duration, and sampled premultiplied RGBA8
occupancy. When a CPU ComposeCraft graph throws, the original error is recorded
along with the fallback description. The Stage stays editable by displaying
unfiltered art, while image/video export continues to fail explicitly. The
same journal also records normal Stage renders with `FX=[none/bypassed]` so
missing geometry is diagnosable even without an assigned ComposeCraft FX.
For native GPU textures no RGBA8 CPU sample is available, so `sampled_rgba8=0`
means *not sampled*, not that the picture has zero alpha.

Actions to reproduce an empty Stage: open **Layer FX → ComposeCraft Diagnostics**,
press **Clear**, make a visible change to the scene or change the frame,
then use **Copy all** to send the diagnostic. If an effect is assigned, include
both the Stage line and any editor sync/error lines. To stop collecting Stage
results while keeping past records, turn off **Capture Stage**. Only the last
300 entries are retained and the history is not serialized into `.anicraft`.

## AC-FX-R04: build compatibility

AniCraft pins `egui` 0.36.2, which supports `egui::Id::new` but does not
provide ComposeCraft's fork-only `egui::Id::unique`. The Diagnostics window
uses a fixed `egui::Id::new` identifier for stable non-modal window state.
The unused Library `Path` import and an unreferenced local movie-clip helper
were also removed to clear the two reported Rust compiler warnings. No
rendering, file-format, OFX, or remoting contract has changed.

## AC-FX-R08: rotated Stage isolation

The embedded engine runs inside the transformed Stage's bounding rectangle. When the Stage is rotated or otherwise non-axis-aligned, pixels in the bounding rectangle but outside the Stage are replaced with transparent premultiplied RGBA before entering the graph. Without this step, a spatial FX such as a blur could pull pasteboard artwork across the Stage boundary. The final output mask still prevents any write outside Stage. The Stage transform and tile gutter are accounted for independently; file Readers remain separate image sources and are not masked by this change.

A new CPU regression tests a 45-degree Stage, checks the exact source pixels sent to the embedded graph, and checks that the graph updates only on-Stage pixels. Execute `cargo test -p anicraft-render composecraft_rotated_stage_masks_source_pixels_outside_the_stage` after applying the patch and rebuilding the ComposeCraft runtime. This code has only been statically checked in the authoring environment; native Windows build and live OFX testing are pending.


## AC-FX-R09: immediate source transfer, V refresh and Crop propagation

AniCraft renders a source snapshot for the selected layer/folder FX before
starting its ComposeCraft editor. That snapshot excludes the current and
subsequent effects but retains preceding effects on the target layer. Other
independent layers are hidden for this source rendering pass.

The raster is passed by a temporary PNG alongside the graph's JSON session
file. The editor loads it into Viewer at startup and can request subsequent
refreshes using `V` (or **Refresh**). Selected-node onscreen controls are
drawn over the displayed input raster. Crop presents two interchangeable
corner handles; crossing them normalizes origin and dimensions.

For the embedded render, ComposeCraft returns Crop bounds as metadata in
addition to the unchanged-size RGBA surface. AniCraft applies the bounds
as alpha clipping to its output; it does not resize the Stage or its
document geometry. ComposeCraft R12.29 and AniCraft R09 have only been
checked statically here; native compilation and integrated GUI tests are
pending.

## AC-FX-R11: remote destination rectangle

During remote FX editing the host prepares the same source PNG as in AC-FX-R10, now accompanied by `SESSION.bounds.json`: `{"canvas":[width,height],"bounds":[left,top,right,bottom]}`. The half-open bounds come from visible, nontransparent pixels in the input to the currently edited FX after earlier layer effects, including descendants but excluding unrelated layers. The coordinates use the full input PNG canvas; a completely transparent source produces `[0,0,0,0]`. These boundaries are an editing guide and do not modify the embedded rendering extent or clip pixels. Pressing V/Refresh updates both files; the host removes both on editor termination.

Install ComposeCraft R12.34 with this revision for the 1px dashed destination contour and refreshed AC_LAYER thumbnails. The older dashed Crop-output border is suppressed when layer bounds are present. Compile AniCraft after applying the source patch, because the boundary export is implemented on the host side.

## AC-FX-R14 / CC R12.35 — Output-format adaptation

When the selected `AC_RESULT` graph branch has an intrinsic raster smaller or larger than the AniCraft Stage (for example an OFX effect on a 768×768 Read merged into a 1280×720 Stage), the embedded runtime uses the Writer's Fill output adaptation. A temporary Fit node is inserted into the prepared execution graph; it is not saved into the artist's JSON script. Source Reader/OFX nodes retain their own raster dimensions and Crop metadata is transformed to the destination pixel-space. This prevents `invalid region` errors when AniCraft presents an entire fixed-resolution Stage. Rebuild AniCraft against ComposeCraft R12.35 or later.


## AC-FX-R15 / ComposeCraft R12.36 — layer-space geometry without output stretching

The source PNG represents the full Stage-space surface of the selected layer at 1:1. The companion bounds JSON now carries `canvas`, `layer_bounds`, and `content_bounds`: `layer_bounds` is `[0,0,width,height]` independent of opacity; `content_bounds` measures nontransparent pixels. For backward compatibility the legacy `bounds` field mirrors `layer_bounds`. The dashed outline in the remote Viewer shows `layer_bounds`, not the alpha envelope.

The embedded `AC_RESULT` writer receives the Stage-sized output from a temporary Unscaled adapter. Coordinates from its upstream branch are copied pixel-for-pixel; pixels outside an upstream result's dimensions become transparent. Non-square results do not undergo different X/Y scaling. The authored graph remains unchanged. An explicit Fit node is required when scaling or centring is desired; Merge uses the selected input A/B as its format source, with the natural consequences for the available pixel extent. This supersedes the Fill adaptation introduced in R14 / ComposeCraft R12.35.


## AC-FX-R16 — color-space boundary

AniCraft CPU surfaces contain sRGB-encoded premultiplied RGB; ComposeCraft expects linear-light premultiplied RGB. The host unpremultiplies, decodes sRGB and premultiplies again before invoking the runtime. It reverses that operation on the output. Alpha is never gamma-corrected. Existing file Reader decoding, FX order, Crop and fixed Stage coordinates remain unchanged. The PNG transferred to the editor is already sRGB; the normal CC Reader decodes it once. Because that transfer is RGBA8, small rounding differences remain possible relative to the in-memory float path. Existing graphs may look different because their input is now correctly linear. Windows compilation and visual verification are pending.
