"""Manual Windows integration test; run in AniCraft Python Console, not standalone Python."""
import sys
import ctypes
from ctypes import wintypes
import anicraft
from _anicraft import _root_window_handle, _host_modal_active
from PySide6.QtWidgets import QWidget, QVBoxLayout, QLabel, QPushButton

if sys.platform != 'win32':
	raise RuntimeError('This test requires Windows')

_window_order_u32 = ctypes.WinDLL('user32', use_last_error=True)
_window_order_u32.GetWindow.argtypes = (wintypes.HWND, wintypes.UINT)
_window_order_u32.GetWindow.restype = wintypes.HWND
_window_order_u32.IsWindowVisible.argtypes = (wintypes.HWND,)
_window_order_u32.IsWindowVisible.restype = wintypes.BOOL
_window_order_u32.GetWindowTextW.argtypes = (wintypes.HWND, wintypes.LPWSTR, ctypes.c_int)
_window_order_u32.GetClassNameW.argtypes = (wintypes.HWND, wintypes.LPWSTR, ctypes.c_int)
_window_order_u32.GetWindowThreadProcessId.argtypes = (wintypes.HWND, ctypes.POINTER(wintypes.DWORD))
_window_order_u32.GetWindowThreadProcessId.restype = wintypes.DWORD
_window_order_enum = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
_window_order_u32.EnumWindows.argtypes = (_window_order_enum, wintypes.LPARAM)
_window_order_u32.EnumWindows.restype = wintypes.BOOL


def window_order_snapshot():
	root = _root_window_handle()
	assert root, 'Missing root HWND'
	root_class = ctypes.create_unicode_buffer(256)
	_window_order_u32.GetClassNameW(root, root_class, 256)
	root_pid = wintypes.DWORD()
	root_thread = _window_order_u32.GetWindowThreadProcessId(root, ctypes.byref(root_pid))
	print(f'root={root:#x} host_modal={_host_modal_active()}')
	@_window_order_enum
	def visit(hwnd, _):
		pid = wintypes.DWORD()
		thread = _window_order_u32.GetWindowThreadProcessId(hwnd, ctypes.byref(pid))
		if pid.value == root_pid.value and thread == root_thread:
			title = ctypes.create_unicode_buffer(512)
			kind = ctypes.create_unicode_buffer(256)
			_window_order_u32.GetWindowTextW(hwnd, title, 512)
			_window_order_u32.GetClassNameW(hwnd, kind, 256)
			if title.value and (kind.value == root_class.value or title.value.startswith('R64 test')):
				owner = int(_window_order_u32.GetWindow(hwnd, 4) or 0)
				visible = bool(_window_order_u32.IsWindowVisible(hwnd))
				print(f'{title.value}: hwnd={int(hwnd):#x} owner={owner:#x} visible={visible}')
		return True
	_window_order_u32.EnumWindows(visit, 0)
	return


def window_order_make(title):
	tool = QWidget()
	tool.setWindowTitle(title)
	layout = QVBoxLayout(tool)
	layout.addWidget(QLabel('R64: owned tool, should not obscure AniCraft modals'))
	button = QPushButton('Print window snapshot')
	button.clicked.connect(anicraft.qt_callback(window_order_snapshot))
	layout.addWidget(button)
	tool.resize(380, 130)
	tool.show()
	anicraft.parent_external_window_to_main(tool.winId())
	return tool


anicraft.qt_application()
# Preserve references and dispose of previous test tools if the script is rerun.
for _tool in globals().get('_window_order_tools', []):
	try:
		_tool.close()
		_tool.deleteLater()
	except RuntimeError:
		pass
_window_order_tools = [window_order_make('R64 test visible'), window_order_make('R64 test hidden')]
_window_order_tools[1].hide()
assert int(_window_order_u32.GetWindow(int(_window_order_tools[0].winId()), 4) or 0) == _root_window_handle(), 'PySide ownership not attached'
window_order_snapshot()
print('1. Click the main window: the visible PySide test tool remains owned; the console uses normal Timeline docking.')
print('2. Switch to another application, return; minimize/restore AniCraft.')
print('3. Open Document Settings, then cancel; open File > Open and cancel.')
print('   During each dialog the tools must not cover it; afterwards only the visible tool returns.')
print('4. Run window_order_snapshot() again; the visible PySide tool must keep its owner and HWND. A floated console is not specially owned.')
print('5. Close the visible tool and repeat Open/Cancel; no tool must resurrect.')
print('6. Reopen console, verify buffer and interpreter state, and resize the main window with a test tool open.')
print('Cleanup: close the test tools manually or run [tool.close() for tool in _window_order_tools].')
