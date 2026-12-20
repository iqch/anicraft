import json as _json
import sys as _sys
import types as _types
from _anicraft import _execute, _metadata
m = _types.ModuleType("anicraft")

class Menu:
	def __init__(self):
		return

def _unavailable(*args, **kwargs):
	raise RuntimeError("Desktop UI is unavailable in headless mode")

for _name in ('add_menu', 'get_menus', 'find_menu', 'qt_application', 'qt_callback', 'show_log', 'parent_external_window_to_main'):
	setattr(m, _name, _unavailable)
m.log = print
m.version = '0.2'
_sys.modules['anicraft'] = m
