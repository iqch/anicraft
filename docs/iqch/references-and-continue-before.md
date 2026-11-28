# AniCraft fork — reference state, scene inspection, library and pre-visibility

## Source model

References preserve their `namespace`, `path`, list of symbols, folder paths and scenes, plus an `enabled` flag. `enabled` defaults to true when opening files written before this field existed. Disabled references are **not deleted** and do not rewrite the linked `SymbolId` handles or sequence clip source identities. A separate control, **Import scenes**, determines whether a reference provides scenes as well as symbols.

## Persistence and refresh

On opening a host `.anicraft`, enabled sources are scanned to update the metadata catalog. Unchanged catalogs do not dirty the document; a successful changed scan does, so the artist can save the updated symbol/scene lists. If a source is temporarily unavailable, its last-known catalog remains available for relinking. Relative paths resolve from the host document's directory.

## Visibility

Disabled: a linked instance still exists in the document, but is not drawn and is not offered as a missing reference. The disabled source stays in Reference Manager and its scenes stay in the scene dropdown. Missing/unresolvable while enabled: a linked instance is drawn as the existing thin red dashed square. Reenabling rescan/reload restores the same instance at the same transform.

Referenced scenes are inspected read-only on Stage and in Timeline. The two scene selectors share the same selection helper. A disabled scene shows an informational empty view rather than allowing edits to an external file.

## Before-first-keyframe timing

`Off` hides artwork outside its authored keyframe interval. `Hold` samples the boundary artwork and boundary symbol time. `Continue` samples the boundary artwork but keeps the parent clock. For MovieClips, before an instance's first frame, the child frame is calculated using signed modular arithmetic. The interactive Player must not instead return zero simply because its runtime instance state has not been created yet. These rules apply to the part of the scene that exists before the authored keyframe; a later scene takes over at the host scene boundary.

## Regression cases

- Old `.anicraft` files deserialize `enabled = true` and disabled files round-trip with `enabled = false`.
- Off then on preserves a linked symbol ID and source metadata, including if the source file is unavailable.
- First keyframe at a later frame; with Continue Before a MovieClip loops in reverse while scrubbing and in Player evaluation.
- An additional subsequent scene does not alter reverse-looped frames in the current scene.

## Current limitation

The reference loader remains single-level: it does not transitively resolve nested external reference dependencies in another referenced file. External authored scenes remain read-only; editing them is done in their source document.
