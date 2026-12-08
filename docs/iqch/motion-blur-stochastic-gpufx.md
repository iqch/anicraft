# AniCraft: Layer Motion Blur / GPU FX starter — 2026-11-20

> **Historical implementation note (November 2026).** This page describes an earlier development slice, not the full R76 implementation or its current verification status. The limitations and test statements below apply to that slice. For current embedded composition, parameter bindings, Python/MCP access and validation evidence, see [Context and animation](composecraft-context.md), [Python object API](python-object-api.md), [agent object API](agent-object-api.md) and [verification](verification.md).

> GPU Stage custom FX execution was added later the same day. See [gpu-fx-runtime.md](gpu-fx-runtime.md).
> The original notes below describe the initial discovery-only slice and are preserved for reference.

## Scope

This patch introduces a deterministic stochastic temporal/subpixel sampler, a selectable
subpixel reconstruction filter, per-layer Motion Blur switches, host-only referenced-scene
Motion Blur overrides, preview-only MB/FX bypass buttons in the Timeline header, and the
initial WGSL GPU FX package discovery infrastructure.

### Sampling

- `sampling = grid` preserves regular temporal midpoint sampling and a regular spatial
  subpixel grid; `subpixel_x` and `subpixel_y` each range **1..4**.
- `sampling = stochastic` places reproducible jitter within temporal strata, and uses
  spatial subpixel positions per output pixel; X/Y independently range **1..15**.
- `filter = box | gaussian | catmull_rom | sinc` applies **only** to stochastic spatial
  reconstruction. Default `box`. Gaussian uses a truncated radius-2 kernel;
  Catmull–Rom is cubic radius-2; Sinc uses finite Lanczos-3 window, radius 3.
- Shutter weights remain the separate visibility spline, default `[(0,1),(1,1)]`.
- **No huge supersampled frame is allocated**. The renderer evaluates the same-size
  output tile at subpixel offsets; the result is accumulated at the output resolution.
- Reconstruction weights are normalized; negative-lobe filters are clamped to valid
  premultiplied-alpha output. Catmull–Rom / Sinc can produce ringing near sharp contrast.
- Stochastic jitter is deterministic for a given layer, frame and sample index.
- Performance: `15×15 × 32 temporal samples` can require thousands of CPU render passes
  per tile. Disable MB in Timeline for interactive preview; use high values for export.

### UI

- Layer Properties > Motion Blur: Enable, Shutter, Samples, Sampling, Subpixel X/Y.
  Stochastic adds Filter (Box/Gaussian/Catmull–Rom/Sinc).
- Each normal/armature layer row in the Timeline has an `MB` control. It changes the
  layer's saved `motion_blur.enabled` setting and is undoable as a layer property command.
- A referenced scene's Timeline row uses the same `MB` control, but saves the override
  in the **host** `.anicraft` at `(namespace, scene, layer id)`; the source file stays
  unchanged. The override is applied when preparing linked MovieClip scene content and
  when caching referenced scenes for the Sequence Editor.
- The Timeline header has `MB` and `FX`: click to force off/on **in Stage preview only**.
  Their state is not saved, and does not change exported frames or layer property values.
  `FX` disables the existing group filter stacks in GPU or CPU stage preview.
- Right-click `FX` for the discovered WGSL effect package catalogue.

### WGSL package discovery — initial wiring, not execution

1. AniCraft searches `assets/gpufx` relative to the working directory.
2. It also searches each semicolon-separated path in `ANICRAFTGPUFX_PATHS`.
3. In each folder (and its immediate subfolders) it reads `*.gpufx.json`, validating
   the id, shader name and parameters. A WGSL file must remain inside its package folder
   and be no larger than 1 MiB. At most 256 packages are discovered.
4. The manifest parameter schema supports `float`, `color` (RGBA values 0..1), `texture`
   and `enum` (options/default). See `assets/gpufx/tint.gpufx.json` and `tint.wgsl`.
5. Runtime GPU compilation, uniform binding, parameter-driven GUI editing/animation,
   layer FX stacks, hot reload and CPU fallbacks are **not yet wired**. This starter is a
   safe discovery/schema baseline, not a functional custom shader renderer.

Example Windows CMD:

    set "ANICRAFTGPUFX_PATHS=C:\MyShaders\AniCraft;D:\Shared\GPUEffects"

Example resources (for learning syntax and host integration; not bundled):

- https://github.com/webgpu/webgpu-samples
- https://webgpufundamentals.org/webgpu/lessons/webgpu-wgsl.html
- https://docs.rs/wgpu/latest/wgpu/struct.ShaderModuleDescriptor.html

### OpenFX (OFX), theoretical integration only

OpenFX is a C ABI for image effect plugins with host suites for images, parameters and
render callbacks. Future AniCraft support should be a separately versioned **sidecar
host** (native plugins cannot be safely loaded in-process under AniCraft's `forbid(unsafe_code)`
rule). Communicate via IPC and preferably shared-memory image tiles; negotiate pixel
formats, color/alpha premultiplication, view/time/shutter, borders, render scale, clips,
parameter animation and cancellation. Crash/timeout isolation is essential. A host can
expose only suites it supports; OFX plug-ins requiring unsupported GPU contexts or suites
must be rejected gracefully. OpenFX is BSD-3-Clause; each third-party plugin's license
must be checked separately. No OFX binary plugins are loaded in this patch.

- https://openeffects.org/
- https://openfx.readthedocs.io/en/main/Reference/ofxCoreAPI.html
- https://openfx.readthedocs.io/en/main/Reference/ofxStructure.html

### Current limitations / validation

- The compositor's current CPU Motion Blur path does not fully implement complex masks,
  nested layer-group compositing, or fractional evaluation of every kind of nested instance.
- Sequence scene caches now apply host reference Motion Blur switches, but the separate
  Sequence display-list renderer does not yet perform full temporal motion-blur compositing.
- WGSL catalog discovery does not execute shaders. The `FX` bypass works on built-in
  group filters, not on unimplemented custom shader pipelines.
- Rust/Cargo are not present in the packaging environment. Structural syntax checks
  passed; **local Cargo compile/tests and interactive GUI verification are required**.

Suggested checks in the repo root:

    cargo test -p anicraft-doc motion_blur
    cargo test -p anicraft-doc motion_blur_override
    cargo test -p anicraft-render stochastic_subpixel_filters
    cargo test -p anicraft-engine reference_motion_blur_override
    cargo check -p anicraft --features python
    scripts\build\build.cmd
