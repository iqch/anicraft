# Referenced Library tree, scene chooser and Reference Manager (fork extension)

Applies to AniCraft 0.3.0 with the reference/sequence patches, November 2026.

## Library

Both **Symbol library** references and **Scenes + symbols** references contribute a read-only virtual Library tree. Each has a distinct source kind and namespace identity. The top-level italic folder is `namespace:`; its nested folders reproduce the source document's Library hierarchy, including empty folders. Symbols are shown as `namespace:symbolname` and remain linked to their original file. They do not become local Library items.

Double-clicking a referenced symbol places a linked instance at the stage center. Right-clicking the namespace folder, any nested folder, or a referenced symbol offers **Edit Reference…**, opening Reference Manager with that reference already selected. A symbol's menu also offers **Place referenced symbol on stage**. The virtual folders have no Rename, Delete, or Move commands; modifications to a source Library are made in its own `.anicraft` file.

The stored linked instance identifies the reference kind, namespace, symbol name, and *folder path*. Folder paths distinguish equal names under different folders; moving a symbol between source folders invalidates the previous link until the user chooses its replacement. If a source is missing, the last successful catalog remains visible and the placed instance displays the red dashed placeholder.

## Reference Manager

**Window → Reference Manager** has one combined dropdown for all sources. The clapperboard icon marks sources that provide scenes **and** symbols. Select a row to edit only that reference's namespace and path. **Apply namespace and path** is a single undoable change. **Reload Reference** rereads only the selected source; **Refresh All** scans all sources. A successful scan updates the saved symbol/scene/folder catalog and makes the host document dirty, so the update is saved with the host document.

**Add Reference…** opens a native `*.anicraft` file picker. Canceling it creates no reference. After choosing a file, select `Symbols only` or `Scenes + symbols`, adjust the suggested namespace and confirm creation. Relative paths are interpreted relative to the host `.anicraft` file, not the process working directory.

Deleting a reference does not delete or replace previously placed instances. A missing symbol may be replaced by double-clicking its red placeholder and selecting a local or other referenced symbol.

## Scene chooser

In the scene selector above the stage, local scenes appear as before. External scenes follow, grouped by reference namespace with a separator and labelled `namespace:scenename`. Clicking an external scene opens the Sequence Editor dock with that scene namespace and name preselected, ready to be added as a clip. Referenced source scenes are not edited in-place by the host document.

## Sequence Editor docking

Sequence Editor is a normal workspace panel beside Timeline, Motion Editor and Python Console in the bottom dock. It can be dragged, floated, closed, reopened from Window or saved to a custom workspace just like other dock panels. Saved workspaces that predate the addition receive Sequence Editor beside Timeline without replacing their active tab.

## Compatibility and tests

Additional catalog metadata is optional in the native file format and older `.anicraft` documents continue loading. A legacy reference without a cached catalog is scanned on first open; the host document becomes dirty so the catalog can be saved. Use **Reload Reference** to rescan subsequent source changes. The resolver's artwork cache is transient and is excluded from the saved document. The CPU stage and the normal movie export remain separate from the Sequence Editor's montage export selection.

Relevant checks:

```bat
cargo test -p anicraft-doc namespaces_are_independent
cargo test -p anicraft-engine reload_persists_source_folders_and_requires_save
cargo test -p anicraft-engine scene_reference_exposes_its_symbol_library
cargo test -p anicraft --lib
scripts\build\build.cmd
```

The executable and tests must be built on the developer machine; this patch has not been compiler-verified in the preparation environment.
