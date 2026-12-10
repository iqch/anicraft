# Native compositor source: current policy and migration history

> **Current R173 policy:** AniCraft takes `composecraft-runtime`, `composition-core` and `composition-engine` from [`iqch/craft-compositor` branch `main`](https://github.com/iqch/craft-compositor). Refresh `Cargo.lock` to obtain the latest upstream commit and then verify the resolved SHA. There is no dependency on a named CORE release, a ComposeCraft application release, a sibling application checkout or a fixed historical SHA. See [current dependency policy](iqch/current-compositor-dependency.md).
>
> **Archive below:** Each AC-FX section is a dated migration record, **not a current prerequisite or build procedure**. Claims about missing lockfiles and unverified builds apply to those old deltas, not automatically to R173.

# AC-FX-R22 — 2026-11-28

CORE-R18 is the new reported-tested shared engine baseline. Native `anicraft-render` adds a direct `composition-engine` dependency for scheduler statistics from the same Git source. Update all three workspace dependencies in Cargo.lock before building, and verify the resolved commit matches ComposeCraft. See [parallel rendering](composecraft-parallel-rendering.md). The lockfile is intentionally not included in the delta because the published SHA was not provided. Consumer compilation remains pending.

# AC-FX-R20 — 2026-11-26

Reissue the complete consumer manifest set (root, render and engine) together so installing the Git-source delta cannot leave direct dependencies on the retired ComposeCraft crate paths. All shared compositor dependencies inherit the root workspace declarations; native and test target scopes remain unchanged. No changes to rendering or the standalone engine. Cargo.lock is intentionally left for Cargo to resolve on the consumer machine.

# AC-FX-R19 — 2026-11-26

AniCraft resolves `composition-core` and `composecraft-runtime` from the public https://github.com/iqch/craft-compositor Git repository, branch `main`, just like ComposeCraft R12.48. The independently tested engine baseline is CORE-R06. No sibling ComposeCraft or craft-compositor checkout is required for ordinary builds. Cargo records the resolved Git SHA in Cargo.lock; verify that it matches ComposeCraft and commit the updated lockfile. Upgrade the shared Git source in both applications together, or use the engine's bind-consumers.py with a verified SHA. Cargo-deny permits this Git source and the existing craft-nurbs source. Rendering, remote protocol, and target-specific dependency declarations are unchanged. Git HEAD, application compilation and packaging checks were not verified in the patch-authoring environment.

# AC-FX-R18 — 2026-11-26

AniCraft now links the same independent craft-compositor engine as ComposeCraft. No path into the ComposeCraft application repository remains in Cargo manifests. Rendering code and remote protocol are unchanged. Initial path source is the sibling craft-compositor checkout; bind both consumers to the same Git commit using the engine migration script. Cargo must resolve and update the lockfile at the first build. Rust compilation and license verification pending.

