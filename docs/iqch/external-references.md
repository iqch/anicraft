# External references: scene sources and symbol libraries

**Status:** initial infrastructure (2026-11-19), **not** a complete symbol-instancing feature.
**Baseline:** AniCraft 0.3.0, fork `iqch/anicraft`; source archive `ac.030.zip`.

## Purpose

Retain the identity of external `.anicraft` resources without copying entire source files into
another project. An external source is declared by its namespace and file path. The host
project stays editable independently of those files.

The reference declarations have **two independent namespaces**:

- `references.symbol_libraries`: external libraries of reusable symbols
- `references.scenes`: external documents whose named scenes can be used as sequence clips

The same namespace (e.g. `characters`) can exist in both categories. Inside one category a
namespace is unique. Names use ASCII identifiers and optional `::` segments, for example
`characters::leads`, not arbitrary file-system path fragments.

## Storage

Both maps are stored under `document.references` in `.anicraft`. For example:

```json
{
  "references": {
    "symbol_libraries": [
      {"namespace": "characters", "path": "assets/characters.anicraft"}
    ],
    "scenes": [
      {"namespace": "shots", "path": "shots/episode_01.anicraft"}
    ]
  }
}
```

Relative paths resolve against the **host document's directory**, not the process working
directory. Absolute paths are also accepted. Source content is *not* serialized into the host.
The host therefore survives a missing external file: the reference entry remains in place, and
the Sequence Editor shows a warning rather than deleting content.

`reference.add`, `reference.list` and `reference.remove` are undoable/document commands, except
`list` (read-only). `reference.add` with an existing namespace changes its file path in place.
Removing a scene reference used by a sequence clip is rejected.

## Source identity and namespace resolution

A referenced scene currently uses `(namespace, scene name)`. Namespaces identify a **file**;
scene names are looked up in that file. A source scene rename requires updating dependent clips.
The separate `symbol_libraries` scope is already saved and surfaced in the Sequence Editor but
**does not yet populate symbols in the host Library or resolve external symbol instances**.
That binding needs a stable source-symbol identity, nested symbol and bitmap dependency handling,
and a deliberate invalidation strategy; simple copying or ID reuse would cause collisions.

## Loading and safety

- The initial Sequence Editor resolves scene documents on demand through the engine's normal
  `.anicraft` parser. Loaded documents are cached per editor session; **Refresh sources** clears
  the cache.
- It evaluates the named source scene directly, never an embedded sequence from that file.
  Therefore scene references cannot recursively trigger a render of another sequence.
- Self-reference is blocked for the exact host path. Files with equivalent but nonidentical
  spellings still need canonical path checking in the final resolver.
- Missing or invalid files are reported as warnings attached to clips; they do not make the
  host project impossible to open.
- Relative-path resolution requires the host document to have been saved at least once.
- Do not permit plug-ins to change arbitrary file references: the command policy denies
  `reference.*` to plug-ins.

## Work still needed for complete symbol references

1. Persistent IDs for symbols and scenes across renames, reorders and upstream changes.
2. A read-only namespaced symbol browser in Library, with nested dependencies and thumbnails.
3. Symbol instances that refer to an external namespace + persistent source symbol ID, without
   conflicting with local `SymbolId` values.
4. File-change detection, offline/error states, lazy refresh and deterministic render snapshots.
5. Recursive dependency path checks and explicit user control over detach/make-local.

Until these are implemented, the symbol-library reference is a **link declaration**, not a
fully operational reference to placeable symbols.
