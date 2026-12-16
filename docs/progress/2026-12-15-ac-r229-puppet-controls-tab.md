# AC-R229 — contextual Puppet Controls tab

- Moved placed-Puppet value editors out of ordinary Properties into a contextual companion tab immediately after Properties. Existing JSON tabs, grouped editors, keys, Reset and direct-child filtering use the same value commands.
- The tab exists only for a single selected MovieClip in Puppet mode. Deselecting or leaving the mode restores normal Properties. Type, Phase and authoring exposure controls remain in Properties.
- The tab is view state only, follows Properties in docked/floating/collapsed layouts, and is not persisted or independently draggable. No document or API changes.
- Added a focused GUI regression for mode/selection transitions and a tab-order regression. Source and ZIP checks performed; Cargo and interactive acceptance not run in this environment.
