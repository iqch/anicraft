> **Historical diagnostics:** This page describes AC-FX-R21/R22 behavior and the then-current compositor implementation. It does not pin R173 to CORE-R18. For current dependency selection see [the library policy](iqch/current-compositor-dependency.md).

# AniCraft shutdown diagnostics (AC-FX-R21)

In Windows CMD, before starting AniCraft:

```cmd
set "ANICRAFT_FREEZE_LOG=%TEMP%\anicraft-freeze.log"
```

Launch the usual executable from the same CMD (not a separately opened Explorer window). Reproduce the problem, wait until the watchdog records several entries, then end the hung process if necessary. Send `%TEMP%\anicraft-freeze.log`. Use a new filename or delete the old log before a new experiment. The log appends progress markers, process/thread IDs and elapsed times; it does not record graph contents, image pixels or document paths. Logging is off unless the variable is set. Unset with `set "ANICRAFT_FREEZE_LOG="`.

Important pairs: `fx.stage.cache_miss`, `fx.embedded.runtime`, `ipc.source_raster`, `ipc.refresh_raster`, `ipc.poll_editor`, `shutdown.recovery`, `shutdown.editors`, `shutdown.editor.kill`, `shutdown.editor.reap`, `shutdown.stage_service`, `shutdown.render_worker.join`, `exit.callback.done`, `event_loop.returned`. A begin without end on the same thread locates a stalled operation; it is not by itself proof of the underlying cause. The watchdog also reports stalls during shutdown. Render-worker join remains intentional to protect GPU resources; no forced exit or abandoned renderer.

## AC-FX-R22 integration

Source-raster refresh is now a bounded, CPU-only background task. The GUI checks the snapshot stamp before publishing; shutting down drops its result receiver. The Stage renderer still joins, and an already active CORE-R18 call may finish before the join completes. See [parallel rendering](composecraft-parallel-rendering.md) for the distinction.
