# AC-R214 — Hydra delegate picker / failure diagnostics

## User report

Mixed Karma/Arnold/RenderMan Hydra delegates are discovered, but not all execute successfully; native failures reset the list of renderers. The horizontal row is too long. The operator requests a combo box and a single permanently readable last-iteration log beside the AniCraft executable, overwritten at the start of each attempt, not appended between attempts.

## Implementation

- Renderer discovery is copied from the native response into a dedicated `Runtime.renderer_choices` cache; errors, incomplete metadata and selection transitions do not erase it. The picker uses `egui::ComboBox`; rendering still relies on the unchanged serialized delegate ID and registered `usd.set` / `usd.key.set` engine commands.
- `run_worker` creates/truncates `<exe-dir>/anicraft-hydra-last.log` on each call. It writes operation, delegate and environment context immediately, mirrors only new output from the persistent helper's temporary `worker.log` during the request, and drains its tail before dropping the helper after an error. A final outcome line is written and the file is closed. Helper failures do not delete this durable log.
- The USD Hydra panel offers a bounded log preview and copy operations, while continuing to display the normal error/status message. The log is a local diagnostic, not a document resource.

## Manual acceptance tests on Windows

1. Start with multiple registered delegates and render with a working one. Confirm the combo lists each and a log appears beside `AniCraft.exe` with successful outcome.
2. Render with a deliberately failing delegate. Confirm the list remains intact, the selected delegate remains selected, the panel reports the error and the log contains the helper's diagnostic output and error.
3. Render again, including through an already running helper. Confirm the previous output and error have been truncated and only the new request remains.
4. Cause helper process exit, timeout and cancellation independently, and inspect the log after each event. Check that worker temporary cleanup does not remove it.
5. Select a different USD object and switch tabs; confirm the last known delegate choices remain. Verify loading the same project from disk and using another renderer does not change its saved schema.
6. Verify diagnostic behavior in an unwritable executable directory; a clear error must appear instead of silent failure.

## Verification status

Source text and changed-file alignment reviewed. Two regressions added (delegate retention and log truncation). Windows Cargo/GUI/native delegate tests **not run** in this environment. Helper binary not modified.
