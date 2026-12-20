<!-- AC-R327 — Shared phase module registry for automatic and interactive callbacks; eager preparation on GUI document revision; initialize replacement before editor Save; selected_puppet exposes the module. Separate live and sampled Puppet handles remain. -->

# Embedded Python 3.14, REPL, menus and PySide6

> **Original implementation note:** R76 (2026-11-30); reviewed for the R173 documentation refresh (2026-12-08). **Status:** Available in desktop builds compiled with the `python` feature; historical tests do not validate every subsequent change.  
> **Runtime distinction:** CPython is **3.14**; the legacy `anicraft.version` remains `0.2`; the object API advertises `anicraft.object_api_version == "1.0"`.

## Build and deployment

The Windows build entry point in our fork is:

```bat
scripts\build\build.cmd
```

The build uses `cargo build --release -p anicraft --features python --jobs 8`, with `ANICRAFT_PYTHON_HOME` pointing to the Python 3.14 installation (the development default was `C:\Python\3.14.6`). It arranges `python314.dll`, optionally `python3.dll`, a `python314._pth` import configuration and the `scripts` Python files beside the Release executable.

This build uses the existing Python standard library and installed packages from the configured installation; packaging a Python runtime file next to the executable does **not** mean the whole standard library and PySide6 are bundled into a portable standalone deployment.

The build stages output separately from the published executable; see [build and publication workflow](gui-and-workflow.md#build-time-and-release-workflow). It builds desktop only; rebuild the CLI separately for MCP tests.

For a custom Python installation set `ANICRAFT_PYTHON_HOME` before running the build. If using PySide6, install it in the **same Python 3.14** environment. Non-Python builds and the browser/WebAssembly app do not provide this embedded host.

## Startup and scripts

At application startup the host resolves a semicolon-separated list of directories from `ANICRAFT_SCRIPTS_DIR` in priority order (empty entries ignored, optional surrounding double quotes accepted). Working-directory and executable-relative `scripts` locations are fallbacks. **All existing script directories** are added to Python `sys.path` in that priority order. **Every distinct `userSetup.py` runs once in discovery order**, even across fallback roots. Directory aliases pointing to the same file are deduplicated; errors are logged and later setup scripts continue. All roots may also provide additional Python modules without startup scripts.

Startup scripts execute as trusted local Python, in process, with the user's permissions. They are not sandboxed. Do not execute arbitrary untrusted document content as Python. The startup script must not call `QApplication.exec()` or create a separate permanent GUI event loop.

## Main API

The supported facade, visible as `import anicraft`, includes:

| API | Description |
|---|---|
| `execute(command, params=None)` | Invoke an engine command by registered command ID; JSON-compatible result. |
| `execute_async(command, params=None)` | Async facade; currently delegates to the same underlying execution. |
| `get_metadata()` / `set_metadata(value)` / `update_metadata(values)` | Document user metadata; respect internal reserved keys. |
| `run_steps(name, steps, reset=False)` | Checkpointed sequence of named callbacks, stored under `_scriptCheckpoints`. |
| `add_menu(path, before='Help', ...)` / `find_menu(path)` / `get_menus()` | Register/find menus. |
| `Menu.add_item(...)`, `Menu.add_menu(...)`, `Menu.add_qmenu(...)` | Python menu callbacks, submenus and PySide6 QMenus. |
| `log(text)` / `show_log()` | Send text to and open the Python console/log. |
| `run(coroutine)` | Schedule work on the host's cooperative asyncio pump. |
| `qt_application()` / `qt_callback(callback)` | Initialize Qt and queue callbacks to a safe host UI tick. |
| `parent_external_window_to_main(winid)` | Attach a separate top-level PySide6 window as a native **Win32-owned** window. |
| `asset_icon_path(name)` | Resolve a named icon from configured asset roots. |

The [object API](python-object-api.md) exposes live document handles and revision-guarded local Scene, Layer/LayerGroup, Keyframe, Object, MotionBlur and Effect handles. Reference/Template enumeration and external artwork are snapshots; referenced artwork is read-only. Supported edits go through native undoable commands. The returned property dictionaries are detached copies. There is no generic raster exchange, object-change subscription or remote execute-arbitrary-Python endpoint. R76 shares authored operations and validation with the [structured MCP API](agent-object-api.md); the Python-only GUI callbacks and custom menu registry remain local.

### Example `scripts/userSetup.py`

```python
import anicraft

def show_document_info():
	anicraft.log(str(anicraft.get_metadata()))
	return

menu = anicraft.add_menu('Pipeline', before='Help', icon='vision')
menu.add_item('Show metadata', show_document_info, icon='vision')
```

Python indentations in this example are literal **tabs**. The `vision` icon is optional; if it cannot be found, the item still appears.

### Example of an engine command from the console

```python
import anicraft
anicraft.execute('scene.set_duration', {'frames': 120})
anicraft.execute('layer.set_properties', {'pre_visibility': 'off', 'post_visibility': 'continue'})
```

Use command IDs and params from the **current** AniCraft command registry. Engine calls require an active application session/callback; this is not an externally callable network interface.

## Python Console (script editor)

Open Python Console from the Window menu (or call `anicraft.show_log()`). It is a normal dockable panel, initially a tab beside Timeline. It can be dragged, floated, stacked, closed and docked again using the same mechanism as Timeline. Older layouts that forced the console into a standalone native window migrate it to the dock once; subsequently the saved user layout is respected. A floated console uses the same native window and stacking policy as other floating panels. No special Win32 owner is installed for the console. The same interpreter, API, GUI callback context, source and transcript remain active across layout changes; there is no second QApplication or native event pump.

- **Left:** multiline editor, Python-oriented syntax highlighting, undo/redo (Ctrl+Z, Ctrl+Y / Ctrl+Shift+Z), clipboard (Ctrl+C/X/V), Ctrl+A. Text shortcuts act on the focused pane, not on artwork or the timeline. Enter inserts a newline. The editor retains text on execution and when the window closes.
- **Run / Ctrl+Enter:** if the editor has a nonempty selection, execute exactly that selection; otherwise execute the complete buffer. Select complete syntactically valid statements or suites. No implicit dedenting or rewriting of selected code (other than line-ending normalization). The selected fragment is compiled as one unit, so functions, nested suites and multiple statements do not need an extra blank line. A single expression still displays its value via `sys.displayhook`. All runs share the existing Python globals, including the pre-imported `anicraft` module. The source is never cleared automatically.
- **Right:** scrollable, read-only, selectable transcript, Copy/Copy all, Select all, Clear output (Ctrl+L when the output has focus). Ctrl+C and Ctrl+A work in this read-only pane; Ctrl+X and Ctrl+V do not modify the transcript. Clearing only the transcript leaves variables and source untouched. Output and error streams are distinguished; the latest 2,000 rows and up to 512 KiB of raw transcript are displayed. Copied output is plain Unicode text without ANSI escapes.
- Drag the divider to resize the two independently scrollable panes. The split ratio is persisted with the workspace. The editor uses the existing theme and the output has a dark terminal background. The lightweight highlighter is not a parser or IDE; folding is not implemented.

The transcript accepts ANSI SGR foreground/background, 16/256-color and RGB escapes, intensity, italic, underline, strike, reverse and reset. Styles are retained across lines in each stream. ANSI non-styling CSI/OSC controls are consumed; this is a transcript, not a VT emulator (no cursor-addressed screen or live TUI). Bold is represented by brighter glyphs, and Unicode/emoji display depends on the installed egui fonts; common status glyphs receive colors, but multi-layer color emoji and emoji ZWJ rendering are not guaranteed. `sys.stdout.isatty()` remains false to avoid advertising an interactive terminal; libraries that suppress color when redirected can explicitly enable color (for example Rich `Console(force_terminal=True, force_interactive=False)`).

Execution is synchronous on the existing GUI callback thread, so long-running Python code can temporarily block the UI. No Python or Qt event loop is added. Existing `anicraft.run(coroutine)` and `qt_callback()` remain available for cooperative work. `ANICRAFT_REPL_SAFE_MODE=1` still disables the console UI for diagnostics without disabling the Python host.

Manual smoke test: paste `scripts/tests/python_console.py` into the editor, run it, then follow its printed selection/clipboard instructions. The script does not modify project documents. Rust tests for the selection mapping, syntax lexer, ANSI parser and dock layout are in `src/python_console.rs` and `src/dock.rs`.

## Qt / PySide6 integration

- `qt_application()` returns or creates the one `QApplication`; **never call `QApplication.exec()`** in `userSetup.py`.
- `qt_callback(fn)` creates a wrapper appropriate for Qt signals. The wrapper queues work for a safe AniCraft host tick. This avoids reentrancy and keeps engine operations in the host context.
- `add_qmenu()` permits actual Qt menus initiated from AniCraft menu actions.
- `parent_external_window_to_main(widget.winId())` associates an external top-level Qt window with AniCraft on Windows. This is native window ownership, **not** embedding a QWidget inside egui. The host checks existing native handles without creating them during close/hide, detaches only its own ownership, and skips redundant owner changes. A disappearing HWND during cleanup is normal.
- On Windows, when an internal modal/close guard or native file picker is open, the main window's owned external tools temporarily disappear via `ShowOwnedPopups`; they are restored when the last such dialog closes. Existing tool instances, editor text and Python globals stay alive. Ordinary explicit close/hide is still respected; OS-driven hide on owner minimization or a host modal must not detach the native owner. Native file pickers are parented to the root. External Qt tools must be attached with `parent_external_window_to_main` to participate; a Qt dialog inside such a tool should use its own QWidget parent.
- On Windows, winit owns native message dispatch. The nested Qt `processEvents(AllEvents, 1)` pass is disabled by default to avoid host freezes during main-window move/resize with external PySide6 windows. Posted events, deferred deletion, queued Python callbacks and asyncio remain enabled. `ANICRAFT_QT_NATIVE_EVENTS=0` explicitly keeps the safe default; `1`, `true`, `on`, or `yes` explicitly opt into the legacy native pass for diagnostics (may reproduce freezes). Do not enable nested event loops as a workaround. Non-Windows event handling is unchanged.

A safe UI pattern for a callback:

```python
import anicraft
from PySide6.QtWidgets import QPushButton

anicraft.qt_application()
button = QPushButton('Log from Qt')

def when_clicked():
	anicraft.log('Qt button clicked')
	return

button.clicked.connect(anicraft.qt_callback(when_clicked))
button.show()
anicraft.parent_external_window_to_main(button.winId())
```

For a long-lived window retain a Python reference, and give empty layout-only windows a nonzero initial size. On non-Windows platforms the native ownership helper currently raises `NotImplementedError`.

## Icons and environment

The application's `<home>/assets` directory is the **primary resource root** (`home` is found from the executable's nearest ancestor containing `assets`, with working-directory fallback). `ANICRAFT_ASSETS` adds an ordered semicolon-separated list of other resource roots **after** it. Each root may be an `icons` folder or contain an `icons/` child. `icon='vision'` checks for `vision.png` then `vision.svg`; names must not be arbitrary filesystem paths. The host also checks its standard local `assets` locations. Puppet controls share this root resolver from AC-R232, but default to PNG only for extensionless names (explicit SVG remains supported). See [Puppet icon resources](puppet-json-layout.md#r232--shared-icon-resources).

Menu entries may be styled using `icon`, `bold`, `italic`, `color`, `enabled`, `monochrome`, and `icon_color`. Named PNG/SVG icons, and short emoji/glyph labels, are supported where appropriate.

## Revision label

`ANICRAFT_SHOW_REVISION=ON` enables the internal source revision (from root `REVISION`) on the start page, main title and About. Otherwise it is hidden. The old `ANICRAFT_REVISION=ON` remains supported for existing local launch scripts, but the new flag takes precedence if both are present. The revision is embedded at compile time, so restart/rebuild after applying a source delta; it is not the Cargo package version or the Craft-Compositor runtime revision.

## Diagnostics and limits

- `ANICRAFT_DIAG_LOG` enables bounded, opt-in host start/new-document diagnostics. Do not leave temporary diagnostic instrumentation running without a need.
- If creating a new document hangs, test with Python/Qt startup work minimized before investigating scene rendering; older PySide6 startup calls caused freezes and were reworked.
- No claims of macOS/Linux native external Qt window ownership are made by this Windows implementation.
- User scripts are trusted executable code; review `userSetup.py` and imports before running them.

## Implementation anchors

`src/python.rs` contains the embedded facade, execution, menus/icons, Qt integration, startup and event pump. `src/python_console.rs` implements the two-pane editor and ANSI transcript. `scripts/build/build.cmd` is the Windows Release entry point. The Python facade is not a raw Rust memory binding: `src/python_objects.py` and `src/python_objects.rs` expose the object API via the GUI-thread `src/object_service.rs` and shared Engine operations. See [verification.md](verification.md) for current test results.

### Python Console workspace

The editor supports multiple script tabs (`+`, `×`), independent egui editor IDs and
scroll states, **Load script** (import) and **Save script** (export). The editor uses
a single non-wrapping toolbar: **Menu**, **Run**, **+**, then the horizontally
scrollable script tabs. The Menu contains Load/Save and Copy/Cut/Paste/Select all. Execution-history navigation has been removed; script tabs and TextEdit undo/redo replace it. Clipboard and Run shortcuts are unchanged. Every import
creates an independent application-owned script, retaining only the base filename
as its display name. No source or destination path is stored. Every export asks
for a destination and does not change the tab identity or name. Closing any
nonempty tab requires confirmation; closing the final tab creates
an empty script. All tabs share one interpreter and the transcript. Run and
Ctrl+Enter execute the selection or the complete active script, as before.
Tab inserts a literal `\t`; the Python-specific font family displays it at two
space widths without rewriting indentation or changing other editors' fonts.

The ordinary installed profile stores the workspace in
`%USERPROFILE%\.anicraft\python-console.json` on Windows and
`$HOME/.anicraft/python-console.json` on Unix. Portable and launcher-selected
isolated profiles use their own data folder instead. The JSON stores script
contents, optional display names, tab order, active ID and splitter (schema v2).
Existing schema v1 profiles are migrated on load: contents and IDs are preserved,
old external paths are reduced to display names, and the profile is rewritten
without file associations. No external file is read or written during migration.
Cursor/undo/scroll state is per tab within a process, not persisted across restarts.
Autosave is scheduled every 25 seconds when dirty (including when the console is
hidden), before Run, on tab creation/closure, on explicit file operations and
on normal application exit. A temporary sibling file is flushed and renamed;
invalid existing JSON or detected external changes are not silently overwritten.
If profile persistence fails before Run, execution is cancelled and an error
is shown. Save script remains available for manual recovery. Profile persistence
never writes to external .py files; an explicit export writes only the destination
chosen for that operation. File load accepts UTF-8 (with optional BOM),
normalizes line endings to LF, and does not execute the script. macOS uses
an inline path entry for these operations rather than nesting a blocking native
picker in the window event loop. A 128-tab / 128 MiB JSON safety limit applies;
loading a single external script is limited to 4 MiB.

`python_console_workspace.py` under `scripts/tests` checks pre-execution
persistence from inside the running application and prints a manual checklist.
The Rust workspace tests use temporary directories, not real profile data.

### Puppet property validators (R233)

The same phase module is reused for `python:call` and `python:onChange`. The latter receives the live `Puppet`, an `anicraft.PuppetParameter` and one `[old, new]` list, before the user edit is written. False rejects; True/None accepts. Python/API writes do not trigger these UI validators. See [protocol, approval and limits](puppet-json-layout.md#r233--interactive-python-validation).

## R266–R273 — Console and Description editing

The focused console uses a steady contrast caret and handles clipboard events and physical Ctrl+X/C/V shortcuts. Right-click provides Cut, Copy, Paste, Select all, line and cursor comment commands and Expand all. Ctrl+/ toggles `# ` after indentation on selected logical lines. Ctrl+wheel changes console editor/output font size by one point per step (8–48). Logical line numbers and indentation-based folding retain the full source for execution, saving and clipboard operations. Editing a folded view returns to the full source; multiline Python headers are not fully parsed. Properties and Movie Explorer Description fields use shared clipboard handling and context menus; read-only fields allow Copy.
