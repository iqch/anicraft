# Reference Manager and Missing-Symbol Relinking

Status: integration patch for AniCraft fork.

## Artists' workflow

1. Save the host `.anicraft` in a project folder.
2. Open **Window → Reference Manager**.
3. Add a **Symbol library** reference, specifying a namespace and an absolute or relative `.anicraft` path.
4. Click **Refresh all** to inspect source contents.
5. In **Place linked symbol on stage**, choose a source symbol and click **Place**. The normal Selection tool can move or transform it.
6. To change a source's location or namespace, select its row and edit the fields, then **Apply namespace and path**.
7. To reload modified artwork, click **Refresh all**. No local Library duplication is performed.

## Broken references

A missing source or symbol appears as a thin red dashed square, in the original instance transform. Double-click it with Selection to open the replacement dialog. The dialog presents symbols from the **host** library and the **linked** symbol libraries. Select the replacement; the authored keyframes and transforms stay on the host instance.

To repair multiple broken instances at once after moving a source, prefer updating the source path in the Reference Manager. If the namespace and names are unchanged, all instances will recover together.

## Scene references

Scene references have their own namespaces and are used by the Sequence Editor. They can be repointed or renamed in Reference Manager. Renaming a namespace updates its sequence clips. Removing a source does not delete the clips; they become unresolved until relinked.

## Verification checklist

- Two sources named `hero` (one symbols, one scenes) remain independent.
- A relative file path resolves relative to the host `.anicraft` location.
- Place a linked symbol, save, reopen: the source renders and the host local Library has no additional symbol copy.
- Rename the reference namespace and refresh: placement remains linked.
- Move the source away and refresh: a red dashed pickable square appears in its old transform.
- Double-click the square and replace it with a local symbol: position and keyframes remain.
- Replace it with a different linked symbol: the new target resolves on refresh.
- Save and reopen the file with missing references: link handles remain serialized and editable.
- Test a source library containing nested local symbols and bitmap fills.
- Test export rendering and reference refresh with CPU and GPU backends.
- Test Save As to a different folder: relative paths re-evaluate against the new folder.

Rust compile and tests have **not** yet been run in the preparation environment. Use the author's Windows workspace for validation.
