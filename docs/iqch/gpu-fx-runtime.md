# AniCraft GPU FX runtime — 2026-11-20

> **Historical implementation note (November 2026).** This page describes an earlier development slice, not the full R76 implementation or its current verification status. The limitations and test statements below apply to that slice. For current embedded composition, parameter bindings, Python/MCP access and validation evidence, see [Context and animation](composecraft-context.md), [Python object API](python-object-api.md), [agent object API](agent-object-api.md) and [verification](verification.md).

This is the **GPU Stage** execution slice. It connects `Layer.fx_stack` to offscreen layer
rendering, runs enabled WGSL passes in assignment order, and composites the final texture
back into the Stage tile. Every effect has the same pipeline and the same bypass rule;
there are no hard-coded Tint / Blur branches in the compositor.

## Install and use

1. Extract this release's changed source ZIP over the AniCraft repository root.
2. Build locally with `scripts\build\build.cmd` (or the project's own Cargo procedure).
3. Open a document, select a normal layer, click **FX** on its Timeline row.
4. Add a package in the floating **Layer FX** panel. Toggle its checkbox or reorder it.
5. Make sure the **FX** preview toggle and GPU Stage renderer are enabled.

User packages are found under `assets/gpufx`, next to the original source tree, and
from semicolon-separated paths in `ANICRAFTGPUFX_PATHS`. One subdirectory level is
searched. Restart AniCraft after changing WGSL or the manifest: pipelines are cached.

## Built-in packages

| Package | Parameters | Behaviour |
| --- | --- | --- |
| Blur | `width` | Gaussian filter, authored in Stage pixels |
| Tint | `tint` RGBA, `amount` | Mixes original premultiplied RGB with the selected tint |
| Curve Correct | `Red`, `Green`, `Blue`, `Alpha` | Clamped NURBS channel correction (degree 1–3) with shared RGB control mode |
| Shadow | `width`, `offset_x`, `offset_y`, `tint` | Blurred silhouette behind the source, offsets in Stage pixels |
| Environment Mapping | `width`, `mode`, `angle`, `source`, `profile` | Equirectangular reflection on an alpha-derived SDF bevel |

Environment Mapping uses the alpha contour, with `inset`/`outset` as separate
regions. The angle is the additional rotation around the Stage-plane normal in
`[-180, 180]` degrees. Browse for BMP, TIFF, EXR, PNG or JPEG, or select a
Bitmap Symbol via `bitmap:<numeric id>`. The profile's endpoints are pinned to
its default `(0,1)` and `(1,0)` values. Normal computation uses a smoothed SDF
and 2×2 feather sampling; the GPU field is an approximation and may differ
from the CPU reference.

The panel's clamped NURBS editor supports 2–16 control vertices. Degree 1/2/3
is chosen from the point count. After reaching degree 3, double-click performs
Boehm knot insertion; before that, insertion elevates the Bezier degree. Both
operations preserve the curve exactly (within floating-point precision) and
shift neighbouring control vertices rather than inserting a corner.

Layer names in the Timeline can be dragged to reorder; drop in the centre of a
folder row to move the layer into it. Folder FX and Motion Blur controls appear
on folder rows. Folder FX applies to a transparent composite of its children.

## WGSL ABI

A package is a `.gpufx.json` with `id`, `name`, `shader`, and an ordered `parameters`
array. Each parameter has `name`, `type`, and `default`; enums also have `options`.
Supported types: `float`, `color`, `enum`, `texture`, and `spline`.

A compute shader declares the following bind group:

- `@group(0) @binding(0)`: `texture_2d<f32>` source, **premultiplied RGBA8**.
- `@group(0) @binding(1)`: `texture_storage_2d<rgba8unorm,write>` destination.
- `@group(0) @binding(2)`: uniform parameter block.
- `@group(0) @binding(3)`: optional `texture_2d<f32>` additional source image.

Uniforms are laid out in **manifest order**. Every float, enum, color or texture
parameter occupies one `vec4<f32>` (16 bytes). Float and enum use `.x`, color uses
`.rgba`. A spline takes **22 vec4 slots**. Slot 0 stores the control-point
count in `.x` and degree in `.y`; slots 1–16 hold control-point `.xy`; slots
17–21 hold the clamped knot vector (20 floats, packed four per vec4). The
persistent JSON representation is either the legacy array of points, or
`{"points":[[x,y],...],"degree":3,"knots":[...]}`. Knot vectors are saved on
knot insertion so the curve's shape remains unchanged. The ABI change applies
to user WGSL packages with spline parameters: update any external shader that
previously expected 17 vec4 records. An enum passes its option index starting
at zero.

The host dispatches the shader's `main` compute entry point and uses the shader's
workgroup size. It may run an arbitrary count of passes per layer using two
ping-pong RGBA textures. Unknown packages are **not** silently substituted by a
built-in effect.

## Known limitations

- Only the built-in FX have CPU render/export implementations. Arbitrary user
  WGSL packages require a functional GPU Stage.
- Environment Mapping computes an approximate jump-flood SDF on GPU and an
  exact distance transform on CPU; they are not yet bitwise identical. The
  additional SDF smoothing improves normal continuity but visual parity with
  other 3D editors must be evaluated after building.
- Layer-name drag/drop supports reordering and folder nesting; automated
  scrolling of the layer list while dragging is not part of this slice.
- No local Rust build or runtime GPU validation was run for these sources.
