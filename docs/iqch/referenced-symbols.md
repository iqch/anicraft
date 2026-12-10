# Referenced Symbol Instances — AniCraft 0.3.0 fork

Status: linked-symbol implementation candidate. GUI workflow updated through AC-R210; **must be compiled and tested in the target Windows checkout**. [Reference Editor](references-editor.md).

## Purpose

A local AniCraft document can refer to a named symbol in another `.anicraft` document without embedding the foreign symbol's timeline or image data in its saved file. Linked instances are editable stage objects: their position, transform, colour effects and tween keyframes belong to the host file.

The separate **symbol-library** and **scene** reference lists have independent namespace scopes. Namespaces can be repeated across the two kinds (`hero` can identify a symbol library and a scene file). A namespace is an ASCII identifier, optionally containing `::`-separated identifiers.

## File format

A host document serializes `references.symbol_libraries` as a list of `{namespace,path}` and `references.linked_symbols` as `{id,namespace,symbol}`. The `id` is a stable host-local `SymbolId` used by one or more symbol instances on the host's timelines.

The link is evaluated from the source file on load and refresh. Source symbol graphs and referenced bitmap data are put into **transient** `Document.resolved_symbols` and `Document.resolved_bitmaps`. These fields are not serialized. The host `.anicraft` does **not** embed the linked symbol as a local library item.

## Path resolution

- An absolute path is used as given.
- A relative path resolves against the folder containing the host `.anicraft` (not the executable working directory).
- Relative paths in unsaved host documents cannot be resolved; save the host or use an absolute path.
- **Save As** re-evaluates relative references against the new document location. Relink as necessary if source files did not move with the host.
- Refresh uses the **current file content**, not a historical snapshot. Source renames need a new choice of symbol.

For portability, keep assets under the project tree and refer to them with relative paths such as `assets/rig.anicraft` or `../shared/characters.anicraft`.

## Display and missing symbols

After opening a host or refreshing references, linked symbol timelines are evaluated by the normal document renderer. Nested *local* symbols and bitmap fills within the source library are remapped to transient IDs, preventing collisions with host IDs.

If a reference file or named source symbol is unavailable, **the host instance stays in place**. Its rendering becomes a 50×50-unit empty square with a thin red dashed border. The square has an almost-transparent fill exclusively for hit-testing, so a double-click anywhere inside it can be detected. The instance ID, transform and animation remain unchanged.

Double-click a missing marker using the **Selection** tool to open **Replace missing symbol**. Choose a local symbol from the host library or another available symbol from a linked library. Replacing a symbol preserves the instance's position, colour effects, blend/filters, timing and identity. Existing keyframes holding the same ElementId in that layer are updated as one operation.

## GUI

Open **Window → Reference Editor**. The editor lists symbol-library and scene references in a scrollable list, with per-source load/unload and delete actions. The first row creates a reference, or use **File → Create Reference…**; selecting a file creates and selects the reference immediately with scene import enabled by default. Select a row to edit namespace/path or reload only that source. You can inspect external symbol names and place those symbols onto the active stage layer. **Place** creates a persistent linked symbol handle and a normal symbol instance at the centre of the stage. Drag the placed object with the Selection tool as with any other symbol.

Removing a symbol source does not delete its existing instances; the markers remain until you relink or replace them. Removing a scene source leaves its sequence clips with a missing-source warning, so the clips can be relinked later.

## Engine commands

| Command | Relevant parameters | Purpose |
|---|---|---|
| `reference.list` | `{}` | Lists the two reference lists and linked symbol handles |
| `reference.add` | `{kind,namespace,path}` | Add source or update its path without changing namespace |
| `reference.rename` | `{kind,namespace,new_namespace}` | Rename source and update dependents (clips or linked handles) |
| `reference.update` | `{kind,namespace,new_namespace?,path}` | Atomically update namespace and path in one undo step |
| `reference.remove` | `{kind,namespace}` | Remove source declaration without dropping linked instances |
| `reference.catalog` | `{namespace}` | Query symbol names in a linked file |
| `reference.refresh` | `{}` | Reload in-memory source artwork and invalidate rendering without dirtying a saved file |
| `reference.symbol_place` | `{namespace,symbol,x?,y?}` | Add a linked instance in the active layer |
| `reference.symbol_replace` | `{layer,id,symbol_id}` or `{layer,id,namespace,symbol}` | Change one instance to a host-local or external symbol |

Example command payload (JSON):

```json
{"namespace":"characters","symbol":"Hero","x":320,"y":200}
```

## Resolution bounds and limitations

The loader follows only one referenced file at a time. **It does not recursively follow the referenced document's own external-library links**, preventing cycles such as `A → B → A`. Local nested symbols in the source library are handled; nested external references are not yet resolved and should be converted to local dependencies in the referenced file.

The current linked symbol uses the **source symbol name** as its durable identifier. Renaming it in the source breaks the link until reassigned. A future format could support globally stable symbol UUIDs.

Linked symbols cannot currently be edited in-place inside the host as local library assets. To change source artwork, edit its original `.anicraft` file, then refresh the reference.

No Rust compilation, GPU visual comparison, or automated CI run is asserted by this document.
