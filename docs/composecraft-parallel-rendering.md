> **Historical AC-FX-R22 / CORE-R18 integration note (November 2026).** The implementation and measurements below describe that development slice; they are not a requirement to use CORE-R18 today. The current build takes `craft-compositor/main` with an explicitly refreshed `Cargo.lock`. See [current dependency policy](iqch/current-compositor-dependency.md). Scheduler internals must be rechecked against the actual resolved Git commit before asserting them for R173.

# AniCraft embedded compositor: CORE-R18 integration (AC-FX-R22)

Status: consumer integration candidate, based on `ac.034.zip` / AC-FX-R21 and the published craft-compositor CORE-R18 source delta. The project lead reports that CORE-R18 built, passed tests and was pushed to origin. This does not establish that AC-FX-R22 has compiled or passed its tests. No change to the shared library, document format, effect JSON, external editor protocol or GPU effects is included in this delta.

## Dependency and execution contract

- `composecraft-runtime`, `composition-core`, and the newly direct, native-only `composition-engine` dependency resolve from the same `https://github.com/iqch/craft-compositor` Git source on `main`. The new dependency is only for the public ROI scheduler diagnostics; AniCraft does not implement a second compositor executor.
- At the time of this R22 integration, the lockfile needed an explicit update. For R173, refresh against the current `craft-compositor/main` and verify all compositor packages resolve to one commit in AniCraft. ComposeCraft the editor is not a second native dependency constraint.

```cmd
cargo update -p composecraft-runtime -p composition-core -p composition-engine
scripts\build\build.cmd
```

The actual core revision is printed in the AniCraft window title and startup diagnostics. No sibling ComposeCraft checkout is needed.

- `render_with_metadata` in CORE-R18 delegates to `render_branch` / `PacketExecutor::render_raster_frame`, which splits supported native raster branches into global-coordinate ROI bands on the process-wide pool. Its embedded layer executor creates `RenderSettings::for_output`, whose defaults are four workers per invocation and 16 rows per band. The physical pool is limited by available CPUs and 32. The embedded runtime does **not** currently expose the per-call worker limit, stripe height, host budget injection or an external cancellation callback. Do not claim that editing `render.workers` in an embedded script or the separate ComposeCraft application's settings.json changes this limit.
- Each FX stack remains ordered. AniCraft's input masking and sRGB premultiplied-to-linear conversion are combined in a row-parallel pass, followed by the synchronous compositor call. Once it returns, host Rayon runs the reverse conversion and crop-aware copy in independent rows. Alpha, canvas size, global crop coordinates, pasteboard and stage clipping are unchanged. This is a phase separation, not a hard process-wide budget across the host's Rayon pool and the compositor pool.
- OFX native serialization, conservative branches (e.g. Container) and NURBS inner-thread policy remain the responsibility of CORE-R18. No new craft-nurbs revision is required by this consumer delta.

## Stage and playback

Auto mode submits visible embedded-FX pictures to the existing background RenderService even when the preceding frame was cheap; ordinary cheap edits retain immediate rendering. Explicit Immediate mode remains available (and can block). Temporal preview keeps its existing asynchronous rule. The fixed-resolution, native-stage FX cache and premultiplied presentation are preserved: panning, zooming and tile boundaries cannot change the graph's raster coordinate system. Presentation itself is row-parallel.

Pending visible requests replace old ones, and are never mixed with prefetch in one worker batch. An embedded-FX batch contains at most four presentation tiles of the same native-stage picture (one tile if a front or onion is present); no second document state or frame is dequeued in that batch. New urgent requests are considered before the next group. Normal non-FX batches keep the existing up-to-32 job Rayon path. A cached visible request also clears obsolete pending urgent work. Look-ahead is suppressed while visible FX tiles are missing, and limited to one future frame when playing an embedded-FX picture. Old results remain keyed by immutable state/frame/view; they are not uploaded under a newer key. Existing old textures may appear as placeholders until the new view is ready.

Cancellation at this boundary is cooperative: pending jobs are replaced; shutdown prevents unstarted jobs and discards results returned after the stop flag. A CORE-R18 call already in progress is not preempted by AniCraft. The Stage render worker still joins during shutdown, protecting its GPU resources. Neither a forced process exit nor a guarantee of interrupting a native OFX plugin is introduced. The supplied freeze log contains a completed R21 shutdown, not proof that all hangs have been eliminated.

## Movie export

Sprite sheets, PNG sequences, ffmpeg video, GIF, APNG and animated WebP share the ordered frame mapping policy. If the authored movie has any visible, enabled ComposeCraft FX, the outer frame coordinator uses serial iteration; each embedded graph then obtains its parallelism from CORE-R18. This conservative movie-wide selection avoids dozens of simultaneous full-frame graphs and nested host frame fan-out. Ordinary movies without embedded FX retain frame-level Rayon parallelism. Existing export batching, encoding order, progress/cancellation boundaries and separate Sequence Editor export paths are preserved. APNG/WebP compression still uses its own existing Rayon phase after rendering. The total CPU budget is not yet injected from a host scheduler; independent Stage, export and source-refresh requests may overlap on the shared ROI pool. Folder stochastic motion blur retains its previous per-sample implementation and may be expensive with child FX.

## External editor source refresh

The initial editor launch still generates the initial raster synchronously. Subsequent `.request` refreshes use a single CPU-only background task across all active editors. Markers coalesce per editor; the worker owns an immutable Document snapshot and returns PNG, float RGBA and bounds in memory. Only the UI thread publishes the three existing session files, after confirming the same session filename, document path, document state and local frame. If state/frame changes, the result is dropped and a new snapshot is requested for the matching editor. During continuously changing playback a refresh may be delayed until the snapshot remains current. Initial launch and final file publication can still block briefly. Existing path/scene/layer/instance editor identity is unchanged.

Shutdown first drops the receiver, so a completed CPU refresh cannot write into a closed session. The worker does not own GPU or child-process handles and is not joined; an already executing CPU or native-plugin call can finish or be ended by process termination. The Stage worker and existing child-process cleanup keep their R21 lifetime rules.

## Diagnostics and verification

The existing ComposeCraft FX Diagnostics window and Copy all output expose pool capacity, active jobs, process-lifetime peak, reserved result count and estimated reserved pixel bytes. A peak is not a frame-specific utilization measurement, and reserved pixel bytes are not total RSS. Expect greater than one active/peak worker only for sufficiently large compatible graphs on multi-core hardware; do not infer universal speedup for all nodes.

Regression candidates added in this delta:
- `composecraft_roi_bands_keep_color_alpha_and_global_crop`: 11 x 53 raster, nonconstant rows, varying alpha, crop spanning default band boundaries, verifies scheduler used.
- `fx_queue_yields_to_latest_urgent_work_before_prefetch`, `ordinary_queue_still_batches_and_does_not_take_prefetch_with_urgent`: grouping, priority and ordinary scheduling.
- `movie_with_embedded_fx_coordinates_frames_on_calling_thread`: ordered results, coordinator thread and disabled-FX policy.
- `refresh_stamp_rejects_old_frame_revision_and_replaced_session`: stale refresh protection.

Run native checks and existing color, crop, tile-origin, motion-blur and export tests, then benchmark a compatible graph at Stage native resolution with FX enabled/disabled. Check Auto mode editing, playback/frame replacement, zoom/pan, external editor refresh after changing a frame, export and closing while an FX graph is active. Keep the existing `ANICRAFT_FREEZE_LOG` diagnostics if a hang recurs. Runtime API compatibility was inspected against the supplied CORE-R18 files; compilation, actual concurrency measurements, performance gains and Windows shutdown behaviour still require the consumer build and tests.

## AC-MERGE-R10: native presentation and error contract

The Stage presentation filter preserves the support of the flattened native raster: a screen sample whose native pixel cell is fully transparent is transparent; bilinear premultiplied interpolation remains inside that support. This prevents zoom from resurrecting alpha outside an isolated hard Crop. It is a preview sampling rule, not a per-layer crop mask: where another layer covers the boundary, interpolation of the flattened image may still mix adjacent colours. Transparent artwork edges may also appear sharper than before; visual validation is required. Export sampling is unchanged.

Embedded runtime errors are reported and propagated as `RenderError::Composition`. The Stage service uses its existing direct unfiltered display-list fallback (at the requested zoom), rather than presenting a native raster with missing FX. This preserves editable geometry; all effects can be absent in that fallback frame. Export returns an error rather than silently omitting the failing effect. The CPU and WGSL Tint formula remains `weight = amount * tint.a`, with unchanged source alpha. Regression tests check both alpha and RGB.

R10 is a candidate until native targeted tests and visual checks pass. The previously successful R09 lockfile stays unchanged during this check.
