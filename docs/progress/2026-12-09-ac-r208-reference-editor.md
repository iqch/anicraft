# AniCraft AC-R208 — Reference Editor list and File menu creation

Date: 2026-12-09 (Europe/Chisinau).
Base: AC-R207 (R205 snapshot + R206 and R207 deltas).

## Reference controls

- `File > Create Reference…` is placed immediately after `Open…`. Selecting it opens the Reference Editor and starts its native `.anicraft` source picker after the File menu closes. A cancelled file picker does not change the document.
- The `Reference Manager` window and the Window menu item are now called `Reference Editor`; the same naming is used in the missing-source scene guidance and the relink dialog.
- Replace the reference dropdown with a permanent scrollable list. The first row is `+ Create Reference…`, followed by current symbol-library and scene references showing the namespace, path, and unloaded state. Selecting a row shows the existing settings beneath the list (enabled, namespace/path, import scenes, per-reference reload).
- Each reference row has an unload/load icon and a delete icon. Unload calls the existing undoable `reference.set_enabled` command: it keeps the source declaration, linked SymbolIds, clip connections, and stored catalog. Reloading an unloaded reference re-enables its source and updates the active referenced scene viewer when applicable.
- Delete asks for confirmation, then calls the existing `reference.remove` command. Linked instances remain as missing-source placeholders. When deleting an active referenced scene source, the editor returns to the local scene.
- Removed `Refresh All` and `Reload all` actions from reference-management/relink UI. The individual `Reload Reference` action remains. The `reference.refresh` headless API command remains for backward compatibility.
- Distinguish symbol-only and scene source namespaces when updating the active referenced scene preview.

## Files

- `REVISION`: `AC-R208`.
- `src/menus.rs`: File and Window menu labels/actions.
- `src/references_editor.rs`: persistent reference list, creation picker, source actions, deletion confirmation, current-scene synchronization.
- `src/reference_scene_view.rs`: disabled-source guidance.
- `docs/progress/2026-12-09-ac-r208-reference-editor.md`: this checkpoint fragment.

No changes to the engine document model, serialization, external-source loading contract, or Craft Compositor.

## Verification

- Checked Rust punctuation nesting with a Rust token lexer and checked new engine command calls against the R207 command registry.
- Checked that the source contains exactly the expected revised UI labels and the `AC-R208` revision marker.
- Checked ZIP file list and CRC.
- No Cargo/rustc or Windows GUI in the provided environment; compilation and interactive behavior remain unverified.

## Windows acceptance

1. File > Open > Create Reference…; pick a `.anicraft` source, select Symbols only or Scenes + symbols, create it.
2. Open Window > Reference Editor; ensure a scrollable list of all references appears with `Create Reference…` at the top.
3. Select different items and inspect their existing namespace, path, import and enabled options.
4. Unload a referenced scene used by a MovieClip; verify it remains in the list and can be reloaded without losing its instance connections.
5. Delete a reference after confirmation; verify linked objects remain but report missing source until relinked. Confirm cancel deletes nothing.
6. Confirm there is no Refresh All button and that the per-reference Reload Reference remains.
