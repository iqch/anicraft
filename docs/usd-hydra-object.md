# USD / Hydra scene object in AniCraft (R136)

The scene object is an ordinary **Graphic symbol** with a `Symbol.usd` metadata record.
Its sole rendered child is a rectangular shape with a bitmap fill. Thus standard symbol
selection, move, rotate, scale, colour transforms, timeline frames, and existing symbol
bone handling apply to it. A rendered frame is saved as an ordinary PNG bitmap inside
the AniCraft document, allowing reopening without Hydra available.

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
   shape with bitmap fill, stripping its USD-specific behaviour from that instance.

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
