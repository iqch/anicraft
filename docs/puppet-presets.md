# Puppet presets (AC-R359)

In Puppet Controls, select a placed Puppet and click **Save Preset…**. The current host playhead supplies evaluated channel values, including animated overrides. All published channels in the active phase are exported independently of the visible layout or child selection.

The directory is the scene’s `presets_dir`, otherwise the `ANICRAFT_SCENE_PRESETS` environment variable. If neither is set, choose a directory; the choice is stored in the scene and saved with the document. Enter a preset key without the `.json` extension. The destination is `<directory>/<symbol>/<phase>/<preset>.json`. Existing files require explicit replacement. Invalid filesystem components are rejected rather than silently renamed.

The JSON root is an object mapping canonical Puppet channel addresses to values. Numeric and color-component channels are numbers, Boolean channels are JSON booleans, and enum channels are choice strings. No timeline edits are made by export. Choose a preset in the Presets dropdown to apply matching published channels using normal channel editing and Python validation. Missing channels remain unchanged; obsolete addresses are ignored. The list is refreshed when opened. Invalid matching values reject the preset.

Automation commands: `scene.set_presets_dir` takes `directory`; `file.save_puppet_preset` takes `directory`, `preset`, and optional `overwrite` (default false). The latter returns `exists: true` if confirmation is needed, otherwise `saved: true`, `path`, and `channels`. The directory and destination are subject to the engine filesystem access policy.

`file.list_puppet_presets` takes `directory`; `file.read_puppet_preset` takes `directory` and `preset`, returning numeric control edits for `element.set_puppet_values`. Both are read-only.
