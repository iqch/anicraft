# Authored descriptions — AC-R227

Scenes and layers already had persistent notes. R227 adds `Symbol.description` and `Keyframe.description` using the same UTF-8 string representation. Storage is passive metadata, not an Action or a property override. R230 interprets explicit Puppet button actions only upon user interaction and approval. No JSON schema is imposed; plain prose, multiline text, complete JSON and incomplete JSON are all preserved verbatim. Empty descriptions are omitted from the native file. The edit command accepts up to 8 MiB of UTF-8 text per description.

## Authoring

- Scene: open the scene, clear the artwork selection, and expand **Description** in the Scene section of Properties. The Movie Explorer scene/layer editors still work.
- MovieClip, Graphic, Button or other library symbol: open the symbol for editing, clear the artwork selection, and expand **Description** in its Symbol section. This belongs to the definition, not a placed instance. Symbol duplication copies the description.
- Frame: select a keyframe on a scene or symbol timeline and expand **Description** in Frame Properties. For Puppet select the named key on the designated phase layer. Label, Actions and Puppet declarations are separate fields. A held frame addresses its covering authored key; it does not create a key. Descriptions are not interpolated. A newly inserted F6/F7 key starts with an empty description; moving/copying authored spans carries their metadata. Join Motion refuses a join that would drop the second key's description.
- Edits go through the ordinary undoable command registry. Inherited frames and external symbol definitions are read-only in the local document. Edit the source document to change them. Direct editors inside unconverted drawing groups are not added in this iteration.

## Automation

`description.get` returns `{ "text": "..." }`. `description.set` takes the same target and a `text` string. Use **either** `scene` (zero-based scene index) **or** `symbol` (library symbol ID). Optional `layer` is a layer ID; optional `frame` requires `layer` and identifies the exact zero-based **keyframe start**. Example addresses:

```json
{"scene": 0}
{"scene": 0, "layer": 42, "frame": 0}
{"symbol": 100}
{"symbol": 100, "layer": 101, "frame": 2}
```

The numbers are illustrative, not real document IDs. The existing `description.export` / `description.merge` hierarchy exchange remains scene/layer-only (version 1); new metadata is saved in the `.anicraft` document. `puppet.inspect` now returns `symbol_description` and `phase_description` as raw strings; the latter is read from the designated label layer. Existing controls and readiness rules are unchanged. R227 stores descriptions only. R228 adds opt-in declarative layout interpretation of the phase or symbol description in Puppet Controls. See [the JSON layout protocol](puppet-json-layout.md). Arbitrary text is still preserved without rewriting.

## Native format and acceptance

Documents with a nonempty symbol/keyframe description use envelope v13 so earlier readers cannot silently discard it. R226 and older documents load with empty defaults. A document with no new fields continues to use the previous minimum required version. Tests cover command access, raw Unicode/multiline content, phase independence, Undo/Redo, round-trip and symbol duplication. Test sources added; Rust toolchain and Windows GUI were not available to execute them. Manually verify scene/symbol/frame editing, save/reopen, copy/move of spans, switching phases and the actual editor focus/Undo behaviour.

R228: the Description editor owns clipboard focus and normalizes raw and native Ctrl/Cmd+C/X/V events, independently of the Python feature. Read-only metadata can be selected and copied.

R231 adds a separate `Keyframe.python_source`, not part of Description or Actions. Nonempty Python source requires v14. See [frame Python and Puppet callbacks](puppet-json-layout.md#r231--python-modules-and-calls).
