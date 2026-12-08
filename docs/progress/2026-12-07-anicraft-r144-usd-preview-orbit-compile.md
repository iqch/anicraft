# AniCraft R144 — USD preview camera orbit compile fix

- Correct the yaw update in `src/usd_hydra.rs::camera_preview`: access `spec.yaw`, not the nonexistent `spec.y` field. The formula now uses the current yaw plus horizontal pointer delta.
- Update `src/app.rs::SOURCE_REVISION` to `AC-R144` for `ANICRAFT_REVISION=ON`.
- No changes to USD persistence, Hydra worker protocol, camera keyframes, or panel layout.
- Input: release build log `build-R65-20261207_010243_555209-23200.log` (E0609 at `src/usd_hydra.rs:312`).
- Static check confirms the typo was replaced exactly once. Rust/Cargo build and GUI tests are not available in the packaging environment.
