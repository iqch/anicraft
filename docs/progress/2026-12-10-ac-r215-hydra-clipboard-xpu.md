# AC-R215 — USD Hydra log clipboard and RenderMan 28 XPU diagnostics

## Evidence and root-cause assessment

The submitted `anicraft-hydra-last.log` excerpt shows the `HdPrmanXpuGpuLoaderRendererPlugin` refusing initialization after (1) ONNX Runtime 1.17.1 only advertising API versions 1–17 while the delegate requests API 20, and (2) an NVIDIA CUDA driver/device warning reporting CUDA 0.0 when the plug-in requires CUDA 12.8+. Both are native runtime/dependency errors; neither conclusively diagnoses an outdated `hydra-render.exe`. The user subsequently confirmed that the regular RenderMan CPU delegate successfully renders. This confines the observed failure to the selected XPU GPU loader (and its native dependencies), not RenderMan rendering in general. CUDA/NVIDIA driver upgrades are not prerequisites for the already working CPU path. The helper source and Windows binary are external to the supplied AniCraft source tree, so no helper rebuild can be verified or distributed here.

## Code changes

- Copy path/log through `arboard::Clipboard::set_text()` on the desktop, report OS errors and visible success. Previously both buttons used only `egui::Context::copy_text()`; in the reported setup a click produced no usable clipboard change.
- Copy the complete log bounded at 16 MiB; the visible panel remains a 64 KiB tail. Retain the latest-attempt log for debugging.
- Show independent hints for ORT API and CUDA device/driver messages, without mutating plug-in selection; explicitly distinguish the failed XPU GPU loader from the working standard CPU delegate.
- Set default SDK path fallback to Houdini 22.0.508; existing configured SDK remains authoritative.

## Validation and acceptance

Source diff and ZIP integrity checked. Rust unit tests added for full-log copy, failure propagation, and XPU hint selection. Cargo/rustc and the Windows GUI/helper are not present here: no successful build, real clipboard test, DLL resolution test or XPU render can be asserted.

On Windows: build AC-R215, click Copy log, paste into Notepad, confirm the whole log is present (including opening header). Click Copy path and paste. Test failure reporting if clipboard is blocked. Confirm no list loss after delegate error. Verify actual ORT DLL resolution for the failing XPU delegate, and use `nvidia-smi` only when XPU GPU is required. Preserve the working CPU delegate as the baseline; compare it separately with Arnold/Karma and RenderMan XPU GPU. If SDK 22.0.508 still fails to load, rebuild the standalone helper from its VectorCraft source against that SDK as a separate step.
