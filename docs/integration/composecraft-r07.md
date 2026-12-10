> **Historical AC-FX integration note.** Versioned ComposeCraft requirements below apply only to the named 2026 development patch, **not** to the current AniCraft source. Today the host uses `iqch/craft-compositor/main` and `Cargo.lock`; see [current policy](../iqch/current-compositor-dependency.md).

# AniCraft ComposeCraft FX R07: Stage-local execution and fault isolation

When an enabled ComposeCraft FX runs, AniCraft renders only the transformed Stage intersection in the current CPU surface. No image bytes cross to the ComposeCraft editor process; that process updates only the JSON graph and node positions. If any CC node fails (including a native OFX plug-in), the entire FX instance acts as a no-op for that invocation: the input layer pixels remain intact and subsequent enabled FX continue processing. Native panics are caught at the embedded entry point and logged.

Errors remain available in Layer FX → ComposeCraft Diagnostics. Duplicate messages are coalesced and the queue is bounded. This change is not a workaround for structurally invalid graphs: a failed instance does not change the layer, and the diagnostic string identifies the FX and frame.

Build ComposeCraft first (R12.27 or newer) and then rebuild AniCraft to link in the new `composecraft-runtime`. Verify Stage content outside the stage bounds stays untouched, inside geometry changes under Invert, a missing local Reader or OFX failure leaves original geometry visible, and script-only editor sync continues working.

Rust Windows compilation pending.
