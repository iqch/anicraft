# Paste the ENTIRE file into the AniCraft Python editor. Run without a selection.
# Then follow the manual selection tests printed at the end. No document edits.
import sys
import anicraft


def _ac_console_demo(value):
	for i in range(3):
		if i % 2 == 0:
			print(f'Python block {i}: {value}')
	return


_ac_console_demo('✅ Привет, Python 🐍')
assert anicraft is sys.modules['anicraft']
print('Session:', anicraft.version)
print('Plain Unicode: Кириллица / Ελληνικά / 日本語 / ✅ ❌ ⚠ 🚀 🎉 🐍')
print('\x1b[31mRED\x1b[0m / \x1b[32mGREEN\x1b[0m / \x1b[94mBRIGHT BLUE\x1b[0m')
print('\x1b[48;5;25m\x1b[97m256-color background\x1b[0m')
print('\x1b[38;2;255;140;20mRGB foreground\x1b[0m / \x1b[48;2;30;100;160mRGB background\x1b[0m')
print('\x1b[1mIntensity\x1b[0m / \x1b[3mItalic\x1b[0m / \x1b[4mUnderline\x1b[0m / \x1b[7mReverse\x1b[0m / \x1b[9mStrike\x1b[0m')
print('\x1b[35mMagenta line 1\nMagenta line 2\x1b[0m')
sys.stdout.write('\x1b[3')
sys.stdout.write('6mSplit ANSI write\x1b[0m\n')
sys.stderr.write('stderr: default error tint\n')
print('OSC test: \x1b]0;Not a title change\x07text after OSC')

# Selection test: select ONLY the following line, then Run or Ctrl+Enter.
_ac_console_demo('SELECTED fragment only')
# This marker must not appear when only the preceding line is selected.
print('FULL SCRIPT marker')

print('PASS: full script completed')
print('Manual checks:')
print('1. Select only the _ac_console_demo("SELECTED fragment only") line; Run; no FULL SCRIPT marker should be added.')
print('2. Remove selection; Ctrl+Enter; full script should run, without clearing the editor.')
print('3. Select and copy several lines in the right pane; paste into a text editor: no ESC control bytes.')
print('4. Clear output; then run only _ac_console_demo(...) again: its function must still exist.')
print('5. Click the left editor, Ctrl+A, Ctrl+C, Ctrl+X, Ctrl+V; the code must be restored, not artwork.')
print('6. Ctrl+A, replace with a short script, Ctrl+Z, Ctrl+Y; undo/redo must affect only editor text.')
print('7. Click the right transcript, Ctrl+A, Ctrl+C; paste into Notepad. Ctrl+X/V must not change the transcript.')
print('8. Use the Python Console tab beside Timeline; drag out, Dock back, close/reopen. Text and Python state must survive.')
print('9. Repeat clipboard shortcuts both docked and floating. Check splitter and main window resize.')
print('10. Try a separate expression (2 + 2) and a deliberate raise ValueError("console test"); subsequent runs must still work.')
