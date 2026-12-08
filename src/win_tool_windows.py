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
