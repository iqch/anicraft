# Cross-platform build and runtime review

The fork intends to preserve upstream native targets (Windows, macOS and Linux) and the existing non-Python builds, including web/WASM. The merged baseline and R74 embedded Python tests were verified on Windows only. This page gives candidate build instructions, not a claim of cross-platform certification. See [verification](verification.md).

## Build prerequisites

- Use the upstream Rust toolchain requirements (the current workspace declares Rust 1.95) and platform-native build prerequisites in [development.md](../development.md). On Linux the default sound feature requires ALSA development headers; the upstream GUI and other dependencies may require additional system packages.
- Cargo downloads the shared libraries from GitHub, including `iqch/craft-nurbs` and `iqch/craft-compositor`, and uses the committed `Cargo.lock`. No sibling ComposeCraft or VectorCraft checkout is required to compile the host. To build against the **latest** GitHub compositor `main` commit rather than the SHA already locked, first run `cargo update -p composecraft-runtime -p composition-core -p composition-engine` (or the self-locating Windows helper described in [current dependency policy](current-compositor-dependency.md)), inspect the new lock, then build with `--locked`. Do not use local path overrides for a review build.
- The optional `CRAFT_FONTS_DIR` and `CRAFT_I18N_DIR` build inputs follow upstream conventions. The native application and CLI do not require a Python installation unless the desktop `python` feature is enabled. PySide6 is optional even then.

From the fork checkout root, the ordinary build and test commands are identical on all three operating systems:

```sh
cargo build --release --locked -p anicraft -p anicraft-cli
cargo test --locked --workspace
```

The local Windows `scripts/build/build.cmd` workflow is not a prerequisite and is deliberately excluded from Git. These commands use Cargo's normal `target` directory, not that script's separate staging/cache layout. Existing upstream packaging and web build procedures remain separate.

## Optional embedded CPython 3.14

Use a regular GIL-enabled CPython 3.14 installation of the same architecture as the native executable. The embedded interpreter needs its development/link library, standard library, and (for custom Qt tools only) compatible PySide6. `PYO3_PYTHON` selects the actual interpreter for PyO3 at **build time**. `PYTHONHOME`, when needed, selects the CPython base installation at **runtime**; it does not select the library Cargo links. Do not set it to a virtual environment or a scripts directory. `ANICRAFT_PYTHON_HOME` belongs to the fork's local Windows build script; the application itself does not currently use it to discover Python.

### Windows (PowerShell)

Replace the example prefix with your installed CPython directory. Use a full installation with `libs/python314.lib`, the matching DLL and standard library. Start with a clean Cargo output directory free of stale Python DLLs or `python314._pth` files (do not delete an existing build simply to follow this example).

```powershell
$env:ANICRAFT_PYTHON_HOME = 'C:\Python314'
$env:PYO3_PYTHON = Join-Path $env:ANICRAFT_PYTHON_HOME 'python.exe'
$env:Path = "$env:ANICRAFT_PYTHON_HOME;$env:Path"
$env:PYTHONHOME = $env:ANICRAFT_PYTHON_HOME
& $env:PYO3_PYTHON --version
cargo build --release --locked -p anicraft --features python
.\target\release\anicraft.exe
```

### Linux and macOS (POSIX shell)

Select the intended installation (replace `python3.14` with the full interpreter path if necessary). On Linux it must expose an embeddable shared `libpython3.14` and its development files; on macOS use a compatible shared library or framework installation. Use the same CPU architecture for Rust and Python (e.g. arm64 on Apple silicon).

```sh
export PYO3_PYTHON="$(command -v python3.14)"
"$PYO3_PYTHON" --version
cargo build --release --locked -p anicraft --features python
./target/release/anicraft
```

The runtime dynamic loader must find the Python library selected when linking. With a nonstandard installation, configure the installation's normal library search path or runtime linking configuration. If CPython cannot find its standard library, set `PYTHONHOME` to the matching base installation before launch. Do not set global loader paths or PYTHONHOME unnecessarily. An installation directory alone does not make an executable portable to another machine or architecture. macOS universal binaries, signing/notarization, Linux AppImage/Flatpak and Windows installer bundling of the Python-enabled variant require separate packaging validation.

Install PySide6 only if you need custom Qt tools, using the same interpreter (`python -m pip install PySide6`, substituting the interpreter selected above). Open Python Console and run `import sys, anicraft; print(sys.version, sys.prefix, anicraft.object_api_version)` to verify the actual runtime. The current supported/tested interpreter is CPython 3.14; no other version is certified. Native window ownership (`parent_external_window_to_main`) is implemented on Windows only; it raises `NotImplementedError` elsewhere. Qt event handling on each platform needs a real GUI smoke test. See [Python embedding](python-embedding.md).

## External editor and plug-ins

`COMPOSECRAFT_EDITOR_EXE` names an executable file on the current operating system (on macOS, the actual executable inside a bundle when applicable). The variable name is historical; the host launches a process rather than requiring a `.exe` extension. It is needed only for external graph editing, not embedded execution of a stored graph. Install only compatible OFX plug-ins compiled for the platform and architecture. Their discovery, native loading and rendering require separate tests. The optional editor and PySide6 must not be prerequisites for standard desktop or CLI operation.

## Acceptance matrix (not yet executed on all targets)

For Windows, Linux and macOS, build and test the ordinary workspace, then build the Python-enabled desktop and run `cargo test --locked --workspace --features anicraft/python` with the matching interpreter configured. Check application startup, native file dialogs, render/FX and compositor exchange, Python console/object API and asynchronous callbacks, headless and live MCP, and optional Qt tools. Check a non-Python web build using the existing upstream procedure. Confirm the build/loader requirements and absence of local path dependencies in a clean checkout. Native integration tests are required in addition to compilation; headless CI cannot certify Qt window ownership or real GPU/OFX behavior.

The existing R74/R75 Python regression scripts and R76 MCP runner were prepared for the Windows development checkout. Some test roots and executable defaults need to be made portable before a clean-checkout three-OS CI matrix can run the entire suite. The MCP runner already accepts `--cli` for an explicit binary. No new CI workflow is claimed here. Changes to upstream CI or distribution should be reviewed separately.

The proposal deliberately keeps Python optional and requests maintainer agreement on the shared library and interpreter boundaries, including the upstream [AGENTS.md](../../AGENTS.md) preferences for Rust-only applications and Git dependencies from storytold. These are review topics, not claims that the fork has already satisfied all upstream contribution requirements.
