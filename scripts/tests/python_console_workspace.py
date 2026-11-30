"""R70 manual integration test, run in an ordinary installed AniCraft.
Paste the complete file into a NEW script tab and execute without selection.
Only reads the console profile; does not edit documents or files.
"""
import json
import os
from pathlib import Path


def test_console_workspace():
	marker = 'AC_R70_CONSOLE_WORKSPACE_TEST_20261130'
	profile = Path(os.environ.get('USERPROFILE', str(Path.home()))) / '.anicraft' / 'python-console.json'
	assert profile.is_file(), f'Profile does not exist: {profile}. For a portable or isolated build use its data folder.'
	state = json.loads(profile.read_text(encoding='utf-8'))
	assert state['version'] == 2, state['version']
	tabs = state['tabs']
	assert tabs, 'No scripts in the profile'
	assert all('path' not in tab and 'modified' not in tab for tab in tabs), 'External file association in profile'
	assert len({tab['id'] for tab in tabs}) == len(tabs), 'Duplicate tab ids'
	active = next(tab for tab in tabs if tab['id'] == state['active'])
	assert marker in active['source'], 'The active script was not autosaved before Run'
	assert 0 < state['split'] < 1, state['split']
	print(f'R70 PASS: {len(tabs)} tabs, active={active["id"]}, pre-run autosave OK')
	print(f'Profile: {profile}')
	print('Manual integration checks:')
	print('1. Add a second tab, type print("second tab"), Run, switch back. Original script must remain.')
	print('2. Save the second script to a NEW temporary .py file. Load that file twice: each import must create a separate tab.')
	print('3. Edit an imported script. Wait 30 seconds: only profile JSON changes, never the original or exported .py file. Save again: a new destination dialog must appear.')
	print('4. Run a selected line; check that the entire editor source was autosaved, not just the selection.')
	print('5. Close the console panel, restart AniCraft, reopen console: all scripts, active tab and splitter should return. No external file association may return.')
	print('6. Check Ctrl+A/C/X/V/Z/Y, selection, independent cursor/undo and scroll positions in each tab.')
	print('7. Enter a literal Tab: its visual width should equal two spaces, the character must remain a tab in the saved file.')
	print('8. Scroll a long script: the text moves; the editor frame, tab strip and toolbar remain fixed.')
	print('9. Close any nonempty tab: Cancel preserves it; Discard deletes it from the workspace. Close the last tab: a new empty one appears.')
	print('10. Test docked and floating console; keep using the same Python session within the current process.')
	print('11. Check the single toolbar row: Menu, Run, +, script tabs. Resize the pane and open many tabs: scroll the tabs horizontally without wrapping the toolbar.')
	print('12. Test Menu > Copy/Cut/Paste/Select all, then Run a selection. Verify Load/Save still import/export without external associations.')
	return


test_console_workspace()
