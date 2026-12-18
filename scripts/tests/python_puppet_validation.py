"""Offline test of the actual embedded Puppet Python dispatcher with a mocked native host.
Does not test the Rust GUI, timeline evaluation or command/undo implementation.
"""
import builtins
import copy
import json
from pathlib import Path
import sys
import types

width = {'target': {'element': {'layer': 1, 'id': 3}}, 'field': 'stroke_width'}
red = {'target': {'element': {'layer': 1, 'id': 3}}, 'field': {'fill_component': 0}}
green = {'target': {'element': {'layer': 1, 'id': 3}}, 'field': {'fill_component': 1}}
blue = {'target': {'element': {'layer': 1, 'id': 3}}, 'field': {'fill_component': 2}}
source = '''count = 0
seen = []

def validate(puppet, parameter, values):
	global count
	count += 1
	seen.append((puppet.id, parameter.name, parameter.address, parameter.type, parameter.controls, parameter.value, values))
	return values[1] <= 10

def validate_color(puppet, parameter, values):
	seen.append((parameter.value, values))
	return

def button(puppet):
	global count
	count += 100
	return

def scripted_edit(puppet, parameter, values):
	puppet.set_value(puppet.controls[1]['control'], 0.25)
	return True

def edit_pending(puppet, parameter, values):
	puppet.set_value(parameter.controls[0], 8.0)
	return True

def wrong_result(puppet, parameter, values):
	return 1

def fail(puppet, parameter, values):
	raise ValueError('test error')
'''
context = {'identity': {'document': 1, 'id': 4, 'symbol': 8, 'phase': 'ON', 'phase_frame': 0}, 'name': 'Instance', 'host_frame': 7, 'source': source, 'phase_description': '{"controls":[]}', 'symbol_description': '', 'child_target': None, 'controls': [
	{'control': width, 'name': 'Shape', 'property': 'Stroke width', 'default': 2.0, 'value': 4.0},
	{'control': red, 'name': 'Shape', 'property': 'Fill R', 'default': 1.0, 'value': 1.0},
	{'control': green, 'name': 'Shape', 'property': 'Fill G', 'default': 0.0, 'value': 0.0},
	{'control': blue, 'name': 'Shape', 'property': 'Fill B', 'default': 0.0, 'value': 0.0},
]}
writes = []


def set_values(identity, values):
	assert json.loads(identity) == context['identity']
	for edit in json.loads(values):
		writes.append(edit)
		row = next(row for row in context['controls'] if row['control'] == edit['control'])
		row['value'] = row['default'] if edit['value'] is None else edit['value']
	return '{}'


native = types.ModuleType('_anicraft')
native._object_api = lambda *args: '{}'
native._edit_menu = lambda *args: None
native._puppet_context = lambda: json.dumps(context)
native._puppet_set_values = set_values
sys.modules['_anicraft'] = native
ns = {'_json': json, '_sys': sys, '_types': types, 'm': types.SimpleNamespace(), 'Menu': type('Menu', (), {})}
path = Path(__file__).resolve().parents[2] / 'src/python_objects.py'
exec(compile(path.read_text(encoding='utf-8'), str(path), 'exec'), ns)
validate = ns['_validate_puppet_change']
assert not ns['_puppet_modules'], 'Loading the API must not execute the authored module'


def event(callback, controls, old, new):
	return {'callback': callback, 'parameter': {'name': 'Width' if len(controls) == 1 else 'Color', 'address': 'Layer1.#shape3.Stroke Width' if len(controls) == 1 else 'Layer1.#shape3.Tint Color', 'type': 'float' if len(controls) == 1 else 'rgb', 'controls': controls}, 'old': old, 'new': new}


def check(change, pending=None, expected=None):
	before = copy.deepcopy(context if expected is None else expected)
	before['pending_controls'] = change['parameter']['controls'] if pending is None else pending
	return validate(before['source'], json.dumps(before), json.dumps([change]))


assert check(event('validate', [width], 4.0, 6.0)) is True
module = next(iter(ns['_puppet_modules'].values()))[2]
assert module.seen[-1] == (4, 'Width', 'Layer1.#shape3.Stroke Width', 'float', [width], 4.0, [4.0, 6.0])
assert check(event('validate', [width], 4.0, 11.0)) is False
assert context['controls'][0]['value'] == 4.0 and not writes
assert check(event('validate_color', [red, green, blue], [1.0, 0.0, 0.0], [0.5, 0.4, 0.3])) is True
assert module.seen[-1] == ([1.0, 0.0, 0.0], [[1.0, 0.0, 0.0], [0.5, 0.4, 0.3]])
ns['_call_puppet']('button', source)
assert module.count == 102, 'Named buttons and validators must share the same module'
assert check(event('scripted_edit', [width], 4.0, 6.0)) is True
assert len(writes) == 1 and context['controls'][1]['value'] == 0.25
assert module.count == 102, 'Scripted writes must not invoke the GUI validator'
# A later veto rejects the entire proposed batch, without the dispatcher writing any values.
before = copy.deepcopy(context)
before['pending_controls'] = [width, red, green, blue]
proposal = [event('validate_color', [red, green, blue], [0.25, 0.0, 0.0], [0.5, 0.5, 0.5]), event('validate', [width], 4.0, 11.0)]
assert validate(source, json.dumps(before), json.dumps(proposal)) is False
assert len(writes) == 1 and context['controls'][0]['value'] == 4.0

for name, expected_error in [('wrong_result', TypeError), ('missing', AttributeError), ('fail', ValueError), ('validate()', ValueError), ('edit_pending', RuntimeError)]:
	try:
		check(event(name, [width], context['controls'][0]['value'], 6.0))
	except expected_error:
		pass
	else:
		raise AssertionError(f'{name}: expected {expected_error.__name__}')

# Builtins have priority over a frame module's functions, with the same argument contract.
builtin_calls = []

def builtin(puppet, parameter, values):
	builtin_calls.append((puppet.id, parameter.value, values))
	return

builtins.validate = builtin
try:
	assert check(event('validate', [width], 8.0, 9.0)) is True
	assert builtin_calls == [(4, 8.0, [8.0, 9.0])]
finally:
	del builtins.validate

# A stale phase/host frame/source cannot consume a previously approved proposal.
before = copy.deepcopy(context)
context['host_frame'] += 1
try:
	check(event('validate', [width], 8.0, 9.0), expected=before)
except RuntimeError:
	pass
else:
	raise AssertionError('Stale proposal accepted')

# The same authored phase on another instance uses another cached module.
context['identity']['id'] = 5
assert check(event('validate', [width], 8.0, 9.0)) is True
assert len(ns['_puppet_modules']) == 2
assert list(ns['_puppet_modules'].values())[-1][2].count == 1
context['source'] += '\ncount = 30\n'
assert check(event('validate', [width], 8.0, 9.0)) is True
assert list(ns['_puppet_modules'].values())[-1][2].count == 31
print('PASS: Puppet Python validation dispatcher (mocked host)')
