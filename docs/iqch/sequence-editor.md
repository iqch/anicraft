# Sequence Editor: non-linear scene assembly

**Status:** first functional local/scene-reference preview and data editing slice, 2026-11-19.
**Scope:** a separate NLE window, not a replacement for AniCraft's main Timeline.

## Editing model

A `document.sequence` is saved independently of the document's ordinary sequential scene list.
The existing stage timeline, native file behavior and export remain unchanged unless the user
explicitly opens Sequence Editor.

Each `SequenceClip` contains:

| Field | Meaning |
|---|---|
| `id`, `name` | Unique clip ID within the document and display label |
| `source` | Local scene index or external `(namespace, scene name)` |
| `track` | Layering order: higher number draws above a lower one |
| `start`, `length` | Position and duration in output **frames** (zero-based) |
| `source_in`, `source_out` | Trim range in **source frames**, `[in, out)` |
| `speed` | Signed playback speed; `1.0` means ordinary real-time playback, negative values reverse |
| `retime` | Optional piecewise-linear source-time mapping keys |
| `opacity` | Clip-wide opacity, 0–1, composited as a group |

All active clips contribute at a given output frame. An overlap is not discarded, replaced,
or magically concatenated; the renderer composites both scenes in track order. An opacity of
0 hides a clip, while 1 draws normally.

### Frame conversion

Without retime keys, the source frame is calculated as:

```text
local_output = output_frame - clip.start
source = source_in + local_output * source_fps / output_fps * speed
```

For reverse playback (`speed < 0`), the mapping starts from `source_out - 1` and moves backward.
Output frames outside `[start, start + length)` or source times outside `[source_in, source_out)`
produce no artwork. This permits trimming without removing content from the source document.

With retime keys, adjacent points `(at, source_frame)` interpolate linearly. It supports normal
motion, acceleration by varying key spacing, reverse motion, and freeze (two keys having the
same source frame). Prior to the first and after the last retime key, the time stays fixed at
its closest key. Retiming is in the visual frame domain; fractional source frames currently
use floor to evaluate the existing scene timeline.

Example, as a JSON value for `sequence.clip_update`:

```json
{
  "id": 47,
  "retime": [
    {"at": 0, "source_frame": 0.0},
    {"at": 12, "source_frame": 24.0},
    {"at": 23, "source_frame": 24.0}
  ]
}
```

The clip plays the first 24 source frames over 12 output frames, then holds the same source
frame (provided `length >= 24` and the trim includes source frame 24).

## Engine commands

- `sequence.list`: returns persisted sequence data
- `sequence.rename`: changes the sequence title
- `sequence.clip_add`: inserts a local or namespaced source scene clip
- `sequence.clip_update`: changes clip name, track, position, trim, speed, opacity, and retime keys
- `sequence.clip_remove`: deletes a clip from the montage, not the source scene

These are normal undoable engine document operations (except the read-only `list`). Clip
validation checks that local scene indices or namespaced reference declarations exist, forbids
duplicate IDs and limits the number of clips/tracks/retime keys and total frame range.

## Current user interface

Choose **Window → Sequence Editor**. The separate window provides source reference declarations,
buttons to add local/external scene clips, horizontal tracks, drag-to-reposition, a trim and
playback-speed inspector, optional JSON time-warp keys, frame scrubbing, refresh and CPU stage
preview. External scenes appear only after their namespace has been linked under External Scenes.

The preview uses the source scene's own display list and camera, with host-stage resolution and
background. The host's current scene and main playhead are not mutated by sequence scrubbing.
Linked documents are cached and can be refreshed manually. A missing source produces a warning.

## Known limitations of this first slice

- The NLE is a window with direct trim/speed fields and track dragging; visual edge trimming,
  ripple/roll/slip edits, transitions and curve-editor retiming are not yet implemented.
- Sequence playback/export is not yet integrated with the standard movie/HTML/video exporters;
  the Sequence Editor preview is separate from the main timeline. No NLE audio mixing yet.
- Preview currently runs through CPU rendering; real-time GPU composition and smarter cache
  invalidation are follow-up tasks.
- Local scenes are addressed by index and external scenes by name. Reorder/rename resilience
  requires persistent scene IDs.
- External symbol-library declarations do not yet create symbol instances (see
  [external-references.md](external-references.md)).
- No Rust compiler/test runner was available in the artifact environment. Build and test
  verification are required before applying to a production branch.

## Verification plan

1. Verify old `.anicraft` files still deserialize with empty references and sequence.
2. Link a document under `shots` and add a referenced scene with its exact scene name.
3. Place two clips on tracks 0 and 1 with overlapping output frames; confirm both show.
4. Move a clip by dragging it; adjust trim, speed, and opacity using the inspector.
5. Set two retime points with descending source time, then equal source time (freeze).
6. Break the referenced file path, refresh, and verify a warning appears without data loss.
7. Run `cargo test -p anicraft-doc` and `cargo test -p anicraft-engine`.
8. Build with `scripts\build\build.cmd` and smoke-test the window and the standard Timeline.
