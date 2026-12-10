# USD / Hydra scene object in AniCraft (introduced R136; Stage refinements R201–R207)

The scene object is an ordinary **Graphic symbol** with a `Symbol.usd` metadata record.
It is a symbol-backed object with a **private cached RGBA image** used as its visible Stage content. Standard instance selection, move, rotate, scale, stacking, FX and existing symbol bone handling apply. The private image is reused and does **not** appear as a separately authored Library bitmap during ordinary Hydra updates. The object may retain cached pixels with the saved symbol for reopening without the renderer; **Break Apart** intentionally creates an ordinary raster-filled shape and a real Library bitmap.

## Workflow

1. Place the unmodified VectorCraft `hydra-render.exe` **next to the AniCraft executable**.
   Do not compile or embed it into AniCraft.
2. Configure the same Hydra/Houdini SDK installation as in VectorCraft, using
   `ANICRAFT_HYDRA_SDK` if it is not in the default installation location.
3. Set **`ANICRAFT_HYDRA_PLUGIN_PATH`**, a `;`-separated list of additional plugin paths
   on Windows. The old `VECTORCRAFT_HYDRA_PLUGIN_PATH` is not read by AniCraft.
4. In AniCraft, choose **Insert > USD Hydra Object**, select `.usd`, `.usda`,
   `.usdc`, or `.usdz`; the initial render runs in an external process.
5. Selecting a USD object opens the **USD Hydra** dock panel, with camera,
   scene tree visibility, renderer delegate settings, render resolution,
   and live-update controls. Source, camera and options are persisted with the symbol.
6. **Modify > Break Apart** changes the USD symbol instance into an ordinary raw
   shape with bitmap fill and an actual Library bitmap entry, stripping USD-specific behavior from the instance. The R206 source path also handles a resolved/linked Hydra symbol.

## Renderer selection and last-attempt log (AC-R214)

The **Renderer** field in the USD Hydra dock is a compact combo box. The list of available delegate IDs/labels is retained from the last successful discovery; a renderer that crashes does **not** clear it. This is a UI-session cache, not a guarantee that every listed native plug-in can load or render successfully after a Houdini SDK or plugin installation change. A later successful discovery replaces the list.

Every call to the external Hydra worker (Render, Reload, and metadata inspection) **recreates** the file **`anicraft-hydra-last.log` next to the AniCraft executable**. The file contains the operation, delegate ID, source, SDK path, native worker stdout/stderr, and final success or error status. Only the latest attempt is kept; previous contents are overwritten, not accumulated. The worker remains a reusable out-of-process helper; its transient `%TEMP%/anicraft-hydra-*` files can be removed independently. The durable log stays after a helper exit, timeout or cancellation, and is never intentionally removed by AniCraft.

The USD Hydra dock shows the current error/status text and has an expandable **Last Hydra attempt / error log** section with the path and a bounded preview. **Copy path** and **Copy log** facilitate troubleshooting. The file requires write permission in the executable directory; if that directory is read-only (for example, under Program Files), the UI reports the inability to create the required log instead of silently losing diagnostics. The log contains the USD source path and configuration details; handle it accordingly when sharing. The preview shows only the last 64 KiB of very large logs, while the on-disk file can hold more.

## Clipboard and RenderMan 28 XPU troubleshooting (AC-R215)

The **Copy path** / **Copy log** actions now write directly to the desktop operating-system clipboard and report whether the action succeeded. **Copy log** reads the *complete file*, not the 64-KiB tail visible in the dock. The clipboard copy is limited to 16 MiB to avoid accidentally allocating unbounded native output. Larger logs remain readable at the displayed path. The diagnostic hints identify likely causes but **do not** change DLL search order or install vendor software.

- **CPU vs XPU:** the regular RenderMan CPU Hydra delegate (`HdPrmanRendererPlugin`, when exposed by the installation) renders without XPU's CUDA/GPU path. If CPU rendering works, preserve that working setup; a failing `HdPrmanXpuGpuLoaderRendererPlugin` does not indicate a general RenderMan/Hydra failure. RenderMan XPU has separate CPU/GPU loaders; their prerequisites should not be conflated with the standard CPU renderer.
- **ONNX Runtime API error:** a loaded `onnxruntime.dll` reports an older API than the failing delegate requests. Identify the *actual loaded DLL and its version*, not just the Houdini SDK revision. A fresh `hydra-render.exe` by itself does not guarantee that the correct ORT DLL will load. Do not copy a random ORT DLL over an existing vendor DLL.
- **`CUDA 0.0` / `W12014` when initializing `HdPrmanXpuGpuLoaderRendererPlugin`:** the GPU delegate cannot use the detected NVIDIA CUDA device/driver. RenderMan 28's XPU GPU mode requires an appropriate supported GPU and a CUDA-12.8.1-capable driver; the product FAQ lists NVIDIA Windows driver 582.78 or newer. Check `nvidia-smi`, GPU model, and the official XPU specifications only if XPU GPU acceleration is desired. A working standard CPU renderer does not require a CUDA update. Test CPU/other delegates separately.
- **Houdini version:** the fallback default for an empty SDK field is Houdini **22.0.508**; `ANICRAFT_HYDRA_SDK` still takes precedence. `hdPrman` must be binary-compatible with the USD/Hydra libraries that the external helper actually loads.

AniCraft does not build or distribute the standalone `hydra-render.exe`. The copy packaged by VectorCraft must be rebuilt against the intended SDK in its own source project if it proves incompatible; that executable was **not** replaced in AC-R215. The displayed ORT and CUDA errors do not on their own prove an outdated helper.

The last-attempt file is written by the AniCraft supervisor rather than by an independently modified `hydra-render.exe`. It survives a **helper** crash because the supervisor drains the temporary worker output before tearing down that process. If AniCraft itself terminates unexpectedly, a final error record and any helper output not yet collected cannot be guaranteed. Rendering behavior, plugin search paths and helper protocol are unchanged in this revision.

## Engine automation

`usd.create {scene, spec?, x?, y?, displayWidth?}` creates a graphic symbol.
`usd.info {symbol?}` obtains its state.
`usd.set {symbol?, values}` updates Hydra parameters.
`usd.cache {symbol, signature, path}` installs a completed straight-RGBA8 frame
*only if the render signature still matches*. The cache command may only run in
an unrestricted trusted desktop session. No Hydra SDK is loaded in the engine.

## Important limitations

- Rendering uses the existing local `hydra-render.exe --serve` file protocol:
  atomic request/response JSON and `pixels.rgba` (straight RGBA8).
- The first valid rendered image is required for visible geometry; the symbol
  can exist before the helper finishes. Previous cached pixels remain visible
  while new settings render.
- The cached raster supports at most 8192 pixels per edge, and the Hydra request
  is also capped at 16,777,216 total pixels.
- Break Apart bakes the **last completed frame**, not an animation sequence.
- The USD source path is stored as provided (usually an absolute path).
- GPU runtime and plugin discovery depend on the user's existing Hydra installation.
- No Cargo/rustc is available in the preparation environment. This patch has **not**
  been compiled or run; the operator must build and verify on Windows.


## Stage drag and render-cache lifecycle (AC-R201/R203/R206/R207)

Movement of a USD instance should **reuse its existing private image and apply the ordinary instance affine**, rather than invoke a new Hydra render just because X/Y, rotation or scale changed. The Stage uses a GPU preview during a gesture and a clean backdrop excluding only the moving instance; this avoids showing the former location as a ghost. R207 retains both the current Stage picture and USD-free backdrop in the render-service cache, prevents stale composite tiles from being painted beneath the moving preview, and switches back after the new full composite is ready. The first cold-cache gesture may require one synchronous underlay calculation. Other layers, FX and alpha behavior are intended to be unchanged.

The R206 layer caching path may reuse independent flat-layer surfaces and eligible built-in effects. This is not equivalent to a blanket FX cache: external/stateful ComposeCraft graphs and complex mask/group paths have separate dependencies. [Engineering source and review matrix](iqch/developer-handoff-r211.md).

**Evidence:** R201–R207 source-level progress notes and added regression tests; no supplied final AC-R210 Windows build/interactive comparison. Test drag with overlapping opaque/transparent layers, FX, fast mouse-up, reload/replace of the USD source, multiple frame/zoom values and Break Apart of resolved instances before making a production claim.
