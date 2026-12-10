# Reference Editor — sources, scenes and linked symbols (AC-R208–R210)

**Status:** source-implemented in the AC-R210 snapshot; compile and Windows interaction are **not yet verified** for this review. [Architecture of external links](external-references.md) · [Linked symbol IDs](referenced-symbols.md) · [Review checklist](developer-handoff-r211.md).

## Creating a reference

1. Choose **File → Create Reference…** (immediately after Open), or **Window → Reference Editor → + Create Reference…**.
2. Select the source `.anicraft` document in the operating-system picker.
3. The editor immediately calls the registered `reference.add` command, inserts the new source in the list, **selects it**, and opens its properties. No second Create confirmation is required.
4. **Import scenes** starts **enabled** for a new source (scene references also expose symbols). In the selected entry's properties, turn it off if only the symbol library is wanted.

Cancelling the file picker leaves the document and selection unchanged. When an automatically derived namespace would collide, the editor chooses a numbered alternative rather than overwriting the previous source.

## List and per-reference controls

The old dropdown is replaced by a permanent, scrollable list. The first row creates a reference; each following row shows its namespace, shortened path, and enabled/unloaded state. A tooltip and the properties editor show the **complete source path**, without truncating the saved value. Selecting a row reveals its existing settings below the list: enabled state, namespace/path, scene import mode and **Reload Reference**.

- **Unload / load:** the icon toggles the registered `reference.set_enabled` command. Links and host-side instances remain; an unavailable source can be loaded again without re-creating its declarations.
- **Delete:** a distinct row icon asks for confirmation and calls `reference.remove`. This removes the declaration but leaves affected linked instances/sequence entries unresolved so they can later be relinked.
- **Reload Reference:** refreshes the selected source. The earlier **Refresh All** / **Reload all** UI actions were removed. The headless `reference.refresh` command remains for automation compatibility.
- **Relink / rename:** select an item and edit namespace/path through the existing properties. Saving the host does not copy its referenced content into the local Library.

Removing or disabling a currently inspected referenced scene returns the editor to a safe local scene/empty view without modifying the external document.

## Linked symbols and referenced scenes

A linked symbol is a normal host-owned instance with stable local identity, transform and authored keys. Missing sources produce the existing pickable missing-symbol marker; replacement/relinking retains the host instance. For **linked scene-as-MovieClip** instances, the **selection box uses the entire source Stage rectangle**, while a mouse hit tests painted geometry across source layers and selects the host instance, not the referenced contents. The imported source scene remains read-only and can be inspected through the existing Stage/Timeline preview.

A derived **Extended Scene** is separate from a MovieClip: it inherits source layers with local visibility, FX and motion-blur overrides while preserving the original source data. [Extended scenes](scene-extension.md).

## Window layout (AC-R210)

The window opens near **720 × 440** logical points and uses a bounded maximum near **920 × 620** on large viewports, adapting downward on small screens. Manual resizing remains available within those limits. The list does not feed its current width back as a new minimum, and long paths cannot force runaway window expansion over successive egui frames.

## Windows verification (not yet performed for this review)

1. Create a reference from both File and the list; verify immediate creation and selection, with **Import scenes** checked and no intermediate form.
2. Cancel the native picker; verify no changes. Add two files with the same filename stem; verify unique namespaces.
3. Select, reload, unload, reload again, edit the path and confirm the current host document and links remain valid.
4. Delete after confirmation, then test unresolved/relinkable symbols; cancel deletion to confirm no change.
5. Place a linked scene MovieClip with painted content on two different source layers; verify click/drag selects the **host** instance, while Free Transform uses the **full source Stage**.
6. Leave Reference Editor open for many UI frames with long paths, scroll its list, resize manually, and repeat create/select; confirm its dimensions do not keep expanding.
7. Save/reopen a host with symbol-only and scene references; verify import flags, namespaces and paths persist as expected.

This page is a description of the code contract, not a report of completed acceptance tests.
