# Referenced Scene overrides (AniCraft R185)

A referenced `.anicraft` document is **read-only**. The document containing the reference may store *instructions* for visibility, effects and motion blur. The original referenced document, its layer structure, FX parameters and FX ordering are not modified.

## Scope

- `reference.scene_visibility {namespace,scene,layer,visible}` — override the visibility of one referenced layer, including a folder. When a folder is hidden, its descendants are hidden by the existing Timeline hierarchy.
- `reference.scene_motion_blur {namespace,scene,layer,enabled}` — override motion blur on one layer without changing shutter, sample settings or curves.
- `reference.scene_blur {namespace,scene,enabled}` — **master bypass** for motion blur on the referenced scene; enabling it again only removes the bypass and respects individual source/host layer settings.
- `reference.scene_fx {namespace,scene,enabled}` — master FX gate for a referenced scene.
- `reference.scene_fx {namespace,scene,layer,enabled}` — FX gate for a single layer.
- `reference.scene_fx {namespace,scene,layer,instance,enabled}` — override the enabled state of one pre-existing FX instance. This is identified by the layer ID and the stable FX instance ID, not by stack index.

Scene and layer FX switches are **gates**: enabling an outer gate does not force FX that were disabled at their source or instance setting. Switching one FX instance on/off affects only that instance and never adds, deletes, replaces, reorders or edits an effect.

Overrides are looked up by namespace, source scene name and stable layer/FX IDs. Different namespaces referring to the same `.anicraft` file do not share overrides. Renaming a scene-reference namespace also updates its saved overrides.

## User interface

Open a referenced scene from the scene selector. The *source scene remains read-only*, but the host owns a separate editable set of overrides. Direct controls on the reference Timeline now include:

- **Eye**: override the visibility of an individual source layer.
- **MB**: toggle that layer's Motion Blur without changing shutter or sampling.
- **FX**: click to gate the complete FX stack for that layer; **right-click FX** to open the read-only-source FX override inspector for individual instances.
- **Reference overrides** in the header: scene-wide FX and Motion Blur switches and per-layer/per-instance checkboxes.
- **Reload source**: explicitly reopen the referenced file, including its latest FX stack. A reference inspector also checks the file's modification stamp periodically and reloads it on save.

The Layer FX window displays the same host-owned override panel while a reference is active. Editing the original effect graph, its parameters or stack order still requires opening the source file itself.

All changes are saved in the **host document**, can be undone, and are applied to a fresh in-memory copy of the referenced scene. Re-enabling restores the source geometry and FX configuration. The referenced file on disk is never overwritten.

## Render paths and current limitations

- Referenced scene inspector: embedded **ComposeCraft graph FX run against the full native-resolution Stage raster and are resampled only after composition**, matching the normal Stage's fixed-resolution FX path. CPU built-in FX and scene Motion Blur remain supported.
- If the normal Stage GPU is active, the inspector may render non-ComposeCraft FX through an independent cached GPU readback path. If that GPU path is unavailable, it falls back to CPU and displays a warning rather than silently claiming full WGSL parity. Embedded ComposeCraft FX intentionally continue through the fixed-resolution CPU path.
- Referenced scenes refresh their in-memory inspector image after a saved source-file modification; the **Reload source** control also updates transient linked-symbol proxies in the host.
- Sequence Editor CPU preview: each local/referenced clip is processed using its own scene FX and motion blur before composition; the cache invalidates when host overrides change.
- Linked MovieClip proxy: the saved overrides (including visibility and FX state) are applied to its transient referenced timeline. **However, playback of the proxy through the host Stage's flattened display list still does not execute nested scene Layer FX as independent passes.** This remains an unresolved rendering limitation; the patch does not claim otherwise.
- Custom GPU-only WGSL FX still require a usable GPU path. CPU fallback reports that it may omit these effects.
- R185 adds rendering-parity and host-only override regression tests, but they have not been executed in the packaging environment because Rust/Cargo are unavailable. Windows GUI acceptance remains necessary.

The core animation and source scene data are not migrated.
