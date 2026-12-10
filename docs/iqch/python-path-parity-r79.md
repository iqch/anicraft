> **Historical R79 Python path parity note.** Subsequent Python/console and API work through R172 may have changed details. Check the current implementation before using this checkpoint as a requirement.

# AniCraft R79 — Python module and resource path parity

`ANICRAFT_SCRIPTS_DIR` accepts ordered `;`-separated directories, with empty entries and repeated paths ignored. All existing roots are added to `sys.path` in that precedence order, then standard executable / working-directory fallback locations. **Every distinct `userSetup.py` executes once, in discovery order**; errors are reported and do not abort subsequent setup scripts.

For named Python menu icon resources, the application's `<home>/assets` (closest existing executable ancestor's `assets` folder, otherwise working-directory fallback) has **first priority**; only then are `ANICRAFT_ASSETS` semicolon-listed roots searched. Paths pointing to the same underlying directory are deduplicated.

This is a source-only delta against the user-provided AniCraft R78 snapshot. Cargo, embedded Python, and Windows GUI require local checks; no Git operations were performed.
