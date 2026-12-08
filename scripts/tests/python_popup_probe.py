"""AniCraft R65+: nonblocking native popup proof of concept. Windows only."""
import ctypes
from ctypes import wintypes
from datetime import datetime
from pathlib import Path
import os
import sys
import anicraft
from _anicraft import _root_window_handle
from PySide6.QtCore import QTimer
from PySide6.QtGui import QCursor
from PySide6.QtWidgets import QMenu

if sys.platform != 'win32':
	raise RuntimeError('Windows only')

anicraft.qt_application()

_u32_popup = ctypes.WinDLL('user32', use_last_error=True)

def _popup_bind(name, restype, *argtypes):
	fn = getattr(_u32_popup, name)
	fn.argtypes = argtypes
	fn.restype = restype
	return fn

_popup_hwnd = wintypes.HWND
_popup_enum_type = ctypes.WINFUNCTYPE(wintypes.BOOL, _popup_hwnd, wintypes.LPARAM)
_popup_enum = _popup_bind('EnumWindows', wintypes.BOOL, _popup_enum_type, wintypes.LPARAM)
_popup_pid = _popup_bind('GetWindowThreadProcessId', wintypes.DWORD, _popup_hwnd, ctypes.POINTER(wintypes.DWORD))
_popup_owner = _popup_bind('GetWindow', _popup_hwnd, _popup_hwnd, wintypes.UINT)
_popup_visible = _popup_bind('IsWindowVisible', wintypes.BOOL, _popup_hwnd)
_popup_title = _popup_bind('GetWindowTextW', ctypes.c_int, _popup_hwnd, wintypes.LPWSTR, ctypes.c_int)
_popup_class = _popup_bind('GetClassNameW', ctypes.c_int, _popup_hwnd, wintypes.LPWSTR, ctypes.c_int)
_popup_rect = _popup_bind('GetWindowRect', wintypes.BOOL, _popup_hwnd, ctypes.POINTER(wintypes.RECT))
_popup_foreground = _popup_bind('GetForegroundWindow', _popup_hwnd)
_popup_hit = _popup_bind('WindowFromPoint', _popup_hwnd, wintypes.POINT)
_popup_cursor = _popup_bind('GetCursorPos', wintypes.BOOL, ctypes.POINTER(wintypes.POINT))
_popup_ancestor = _popup_bind('GetAncestor', _popup_hwnd, _popup_hwnd, wintypes.UINT)
_popup_getlong = _popup_bind('GetWindowLongPtrW' if ctypes.sizeof(ctypes.c_void_p) == 8 else 'GetWindowLongW', ctypes.c_ssize_t, _popup_hwnd, ctypes.c_int)
_popup_setlong = _popup_bind('SetWindowLongPtrW' if ctypes.sizeof(ctypes.c_void_p) == 8 else 'SetWindowLongW', ctypes.c_ssize_t, _popup_hwnd, ctypes.c_int, ctypes.c_ssize_t)

class _AniCraftPopupProbe:
	def __init__(self):
		self.root = int(_root_window_handle() or 0)
		if not self.root:
			raise RuntimeError('Cannot find AniCraft root HWND')
		self.menu = None
		self.timer = QTimer()
		self.timer.setSingleShot(True)
		self.timer.timeout.connect(self.show_menu)
		self.observe_timer = QTimer()
		self.observe_timer.setSingleShot(True)
		self.observe_timer.timeout.connect(self.observe)
		reports = Path(r'C:\Users\papoi\Documents\GitHub\anicraft\scripts\build\reports')
		reports.mkdir(parents=True, exist_ok=True)
		self.report = reports / ('popup-probe-' + datetime.now().strftime('%Y%m%d_%H%M%S_%f') + '.log')
		self.log('Native popup probe; root=%#x; pid=%d' % (self.root, os.getpid()))
		self.log('No existing window ownership/visibility is modified; only the probe popup gets an owner.')
		return

	def log(self, text):
		line = f'{datetime.now().isoformat(timespec="milliseconds")} {text}'
		with self.report.open('a', encoding='utf-8') as f:
			f.write(line + '\n')
		print(line)
		return

	def snapshot(self, tag):
		pos = wintypes.POINT()
		_popup_cursor(ctypes.byref(pos))
		hit = int(_popup_hit(pos) or 0)
		self.log(f'{tag}: cursor=({pos.x},{pos.y}) hit={hit:#x} hit_root={int(_popup_ancestor(hit, 2) or 0):#x} foreground={int(_popup_foreground() or 0):#x}')
		rows = []
		@_popup_enum_type
		def visit(hwnd, _):
			pid = wintypes.DWORD()
			thread = _popup_pid(hwnd, ctypes.byref(pid))
			if pid.value == os.getpid() and _popup_visible(hwnd):
				title, kind = ctypes.create_unicode_buffer(512), ctypes.create_unicode_buffer(256)
				_popup_title(hwnd, title, len(title))
				_popup_class(hwnd, kind, len(kind))
				r = wintypes.RECT()
				_popup_rect(hwnd, ctypes.byref(r))
				rows.append(f'  hwnd={int(hwnd):#x} owner={int(_popup_owner(hwnd, 4) or 0):#x} thread={thread} topmost={bool(_popup_getlong(hwnd, -20) & 8)} rect=({r.left},{r.top},{r.right},{r.bottom}) class={kind.value!r} title={title.value!r}')
			return True
		_popup_enum(visit, 0)
		for row in rows:
			self.log(row)
		return

	def start(self):
		self.close_menu()
		self.snapshot('BEFORE')
		self.log('Move the cursor to a place where the main window overlaps the console or a PySide tool. Popup opens there in 3 seconds.')
		self.timer.start(3000)
		return

	def show_menu(self):
		self.menu = QMenu()
		self.menu.setWindowTitle('AniCraft native popup probe')
		self.menu.addAction('Test selection').triggered.connect(lambda checked=False: self.log('ACTION selected'))
		self.menu.addAction('Disabled item').setEnabled(False)
		self.menu.addSeparator()
		sub = self.menu.addMenu('Submenu')
		sub.addAction('Nested action').triggered.connect(lambda checked=False: self.log('SUBMENU action selected'))
		self.menu.addAction('Close')
		self.menu.aboutToHide.connect(self.closed)
		hwnd = int(self.menu.winId())
		ctypes.set_last_error(0)
		prev = _popup_setlong(hwnd, -8, self.root)
		err = ctypes.get_last_error()
		if not prev and err:
			self.log(f'Could not assign root ownership to probe HWND: Win32 error {err}')
			self.close_menu()
			return
		self.log(f'Probe HWND before popup={hwnd:#x}, owner={int(_popup_owner(hwnd, 4) or 0):#x}')
		# Nonblocking: no QMenu.exec(), no QApplication.processEvents().
		self.menu.popup(QCursor.pos())
		self.observe_timer.start(150)
		return

	def observe(self):
		if self.menu is not None and self.menu.isVisible():
			hwnd = int(self.menu.effectiveWinId() or 0)
			self.log(f'Popup visible, HWND={hwnd:#x}, owner={int(_popup_owner(hwnd, 4) or 0):#x}')
			self.snapshot('DURING')
		else:
			self.log('Popup already closed or not shown')
		return

	def closed(self):
		self.log('Popup closed')
		self.snapshot('CLOSE')
		return

	def close_menu(self):
		self.timer.stop()
		self.observe_timer.stop()
		if self.menu is not None:
			menu, self.menu = self.menu, None
			menu.close()
			menu.deleteLater()
		return

try:
	_anicraft_popup_probe.close_menu()
except NameError:
	pass
_anicraft_popup_probe = _AniCraftPopupProbe()
_anicraft_popup_probe.start()
print('Report:', _anicraft_popup_probe.report)
print('Repeat: _anicraft_popup_probe.start() ; cleanup: _anicraft_popup_probe.close_menu()')
