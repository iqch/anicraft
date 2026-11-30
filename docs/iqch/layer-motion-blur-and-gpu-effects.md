# AniCraft: layer motion blur and GPU effect stack

> **Historical implementation note (November 2026).** This page describes an earlier development slice, not the full R76 implementation or its current verification status. The limitations and test statements below apply to that slice. For current embedded composition, parameter bindings, Python/MCP access and validation evidence, see [Context and animation](composecraft-context.md), [Python object API](python-object-api.md), [agent object API](agent-object-api.md) and [verification](verification.md).

**Status:** first CPU export implementation, not a finished GPU feature. Built for the iqch fork's AniCraft 0.3.0 document model. Source changes require a local Cargo build and runtime verification.

## Layer motion blur

`Layer.motion_blur` is serialized in `.anicraft`. Old documents default to **disabled**. A disabled layer with otherwise default settings omits the field when saved. Changing the setting through Layer Properties is one `layer.set_properties` undoable command.

| Setting | Default | Supported values | Meaning |
| --- | --- | --- | --- |
| `enabled` | `false` | boolean | No cost when disabled |
| `shutter` | `1.0` | 0..8 frames | Exposure centred on the current frame |
| `samples` | `8` | 2..32 | Temporal supersampling count |
| `curve` | `[(0,1),(1,1)]` | 2..16 phase/visibility points | Cubic, monotone-bounded shutter exposure profile |
| `subpixel_x` | `1` | 1..4 | Spatial supersampling X |
| `subpixel_y` | `1` | 1..4 | Spatial supersampling Y |

The curve's first and last phases are pinned to 0 and 1. Values are finite in [0,1], keys must be strictly increasing. The spline draws in Layer Properties; its points are numerically editable. Phase `u` maps to frame time `t + shutter * (u - 0.5)`. The weighted premultiplied samples are normalized by the total spline weight, so `[(0,1),(1,1)]` has uniform exposure.

Command payload (the same properties request used by the dialog):

```json
{
  "layer": 17,
  "motion_blur": {
    "enabled": true,
    "shutter": 0.75,
    "samples": 12,
    "subpixel_x": 2,
    "subpixel_y": 2,
    "curve": [
      {"phase": 0.0, "visibility": 0.0},
      {"phase": 0.5, "visibility": 1.0},
      {"phase": 1.0, "visibility": 0.0}
    ]
  }
}
```

### Initial render behavior

- The CPU single-frame renderer and **movie-source** PNG, PNG sequence, sprite sheet, GIF, APNG/WebP, and video encoders use temporal accumulation on enabled normal or armature layers.
- The effect samples subframe positions for root-layer classic and motion tweens. Nested symbol playback, motion camera, and spring dynamics remain **frame-quantized** in this first version.
- Temporal accumulation composites normal layers separately in bottom-to-top order. Advanced inter-layer blending/depth ordering and some cross-layer masks/filters can differ from the sharp full-scene renderer. Verify complex composite scenes against the sharp output.
- **Not yet wired:** GPU Stage live preview, Sequence Editor/sequence-source exports, structural SVG/HTML/Lottie exports, and external-scene overrides inside those outputs. Their existing paths still show unblurred artwork. Do not treat this as an end-to-end GPU motion blur implementation.
- Spatial oversampling increases intermediate render dimensions and is limited by the CPU renderer's `MAX_PIXELS`; a large source at `4×4` may be refused rather than exhaust memory. The user can lower spatial factors or export scale.
- There is no effect on the movie's sound. A shutter does not interpolate the presence of sound keyframes.

## GPU layer shader design (future work)

Render each layer into an off-screen premultiplied texture; apply an ordered effect stack (shader passes), then composite it through the same mask/blend semantics used by the CPU oracle. A GPU-only screen-space effect could use one pass; distortion may request halo/overdraw beyond the layer bounds. Use WGSL shaders and validate declarations, uniform types, texture access and device limits. Do not load untrusted native shader binaries.

Recommended effect node contract:

- `effect_id`, schema version, shader source reference and stable parameter IDs
- inputs: `layer_rgba`, optional `mask_rgba`, `time`, `stage_to_layer`, optional auxiliary textures
- parameter values: scalar/vector, color, enum, texture references; keyframable through existing timeline mechanisms
- explicit border expansion and color-space/blending contract
- CPU reference or documented GPU-only nondeterminism; cache key includes source scene, namespace, layer, time, effect params, shutter, and viewport sampling resolution
- fallback on GPU device loss without document mutation

Shutter sampling should operate **before** final inter-layer compositing, with per-layer isolated exposure buffers. The future GPU implementation should match the CPU oracle's premultiplied weighted accumulation and run for referenced scenes and non-linear montage as well as normal movie exports.

## Suggested Windows verification

1. `cargo test -p anicraft-doc motion_blur`
2. `cargo test -p anicraft-engine motion_blur_properties_roundtrip`
3. `cargo test -p anicraft-render motion_blur`
4. `scripts\\build\\build.cmd`
5. Create a motion-tween layer, set Shutter = 2, Samples = 12 and compare exported PNG at an intermediate frame with blur off and on.
6. Repeat with a reference-linked MovieClip, a masked layer and transparent APNG. Check that default documents render byte-identically with the option disabled.
