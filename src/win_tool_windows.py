"""Native tool-window operations on the owning GUI thread (Windows only)."""
import ctypes
from ctypes import wintypes
import os

_u32 = ctypes.WinDLL('user32', use_last_error=True)


def _bind(name, result, *args):
	fn = getattr(_u32, name)
	fn.argtypes = args
	fn.restype = result
	return fn


_is_window = _bind('IsWindow', wintypes.BOOL, wintypes.HWND)
_thread_pid = _bind('GetWindowThreadProcessId', wintypes.DWORD, wintypes.HWND, ctypes.POINTER(wintypes.DWORD))
_show_owned = _bind('ShowOwnedPopups', wintypes.BOOL, wintypes.HWND, wintypes.BOOL)


def _identity(hwnd):
	pid = wintypes.DWORD()
	thread = _thread_pid(hwnd, ctypes.byref(pid)) if hwnd else 0
	return thread, pid.value


def _local(hwnd):
	return bool(hwnd and _is_window(hwnd) and _identity(hwnd)[1] == os.getpid())


def show_tools(root, show):
	if _local(root) and not _show_owned(root, bool(show)):
		raise ctypes.WinError(ctypes.get_last_error())
	return

_enum_proc = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
_enum = _bind('EnumThreadWindows', wintypes.BOOL, wintypes.DWORD, _enum_proc, wintypes.LPARAM)
_caption = _bind('GetWindowTextW', ctypes.c_int, wintypes.HWND, wintypes.LPWSTR, ctypes.c_int)
_title = _bind('SetWindowTextW', wintypes.BOOL, wintypes.HWND, wintypes.LPCWSTR)
_owner = _bind('GetWindow', wintypes.HWND, wintypes.HWND, wintypes.UINT)
_set_owner = _bind('SetWindowLongPtrW' if ctypes.sizeof(ctypes.c_void_p) == 8 else 'SetWindowLongW', ctypes.c_ssize_t, wintypes.HWND, ctypes.c_int, ctypes.c_ssize_t)
_enable = _bind('EnableWindow', wintypes.BOOL, wintypes.HWND, wintypes.BOOL)
_enabled = _bind('IsWindowEnabled', wintypes.BOOL, wintypes.HWND)
_front = _bind('SetForegroundWindow', wintypes.BOOL, wintypes.HWND)
_mark = _bind('SetPropW', wintypes.BOOL, wintypes.HWND, wintypes.LPCWSTR, wintypes.HANDLE)
_prop = _bind('GetPropW', wintypes.HANDLE, wintypes.HWND, wintypes.LPCWSTR)
_remove = _bind('RemovePropW', wintypes.HANDLE, wintypes.HWND, wintypes.LPCWSTR)
_block = 'AniCraft.DisabledByDialog'
_active = None


def sync_windows(root, entries):
	global _active
	if not _local(root):
		return False
	thread = _identity(root)[0]
	handles = []
	@_enum_proc
	def visit(hwnd, unused):
		if hwnd != root:
			handles.append(hwnd)
		return True
	_enum(thread, visit, 0)
	found = {}
	buffer = ctypes.create_unicode_buffer(96)
	for hwnd in handles:
		if not _local(hwnd):
			continue
		_caption(hwnd, buffer, len(buffer))
		for token, title, modal in entries:
			if buffer.value != token and not _prop(hwnd, token):
				continue
			if _owner(hwnd, 4) != root:
				_set_owner(hwnd, -8, root)
			if _owner(hwnd, 4) == root and (_prop(hwnd, token) or _mark(hwnd, token, 1)):
				found[token] = hwnd
			if hwnd == found.get(token) and buffer.value != title:
				_title(hwnd, title)
			break
	target = next((found[token] for token, title, modal in reversed(entries) if modal and token in found), None)
	# Release only blocks we installed. Never enable a parent disabled by a file picker.
	for hwnd in [root, *handles]:
		if not _local(hwnd):
			continue
		blocked = target is not None and hwnd != target and (hwnd == root or _owner(hwnd, 4) == root)
		if blocked and _enabled(hwnd) and _mark(hwnd, _block, 1):
			_enable(hwnd, False)
		elif not blocked and _prop(hwnd, _block):
			_remove(hwnd, _block)
			_enable(hwnd, True)
	if target and target != _active:
		_front(target)
	_active = target
	return len(found) == len(entries)
