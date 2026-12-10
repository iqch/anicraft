# AC-R204 — Linked scene MovieClip and Hydra View controls

- Sanitize reference namespace and scene names for linked MovieClip instance identifiers: replace colons with underscores; add a numeric suffix for same-frame duplicates. Keep binding namespace/scene data intact.
- Set linked scene clip bounds to the original source stage rectangle, independently of visible artwork and frame contents. Use these bounds in document, selection, outline, and numerical Size controls.
- Keep X/Y, scale, rotation and size commands on the normal editable instance transform. Regression coverage checks transform edits and serialization.
- Show Hydra renderer choices horizontally beside the Renderer label in View (horizontal scrolling when needed); show resolution W/H there; no raw plugin-ID field in the UI.

No new build scripts. Source-only/static consistency verification; Rust compilation and Windows interaction not run here.
