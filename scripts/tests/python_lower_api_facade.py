"""Offline facade contract test; does not exercise Rust or GUI."""
import copy
import json
from pathlib import Path
import sys
import types

rev = 7
leaf = {'id': 9, 'name': 'Leaf', 'kind': {'Shape': {'fill': None, 'stroke': None}}, 'color': {'alpha': 1.0}}
key = {'start': 0, 'duration': 5, 'label': '', 'elements': [leaf]}
node = {'name': 'Layer', 'group': False, 'parameters': {'id': 2, 'name': 'Layer', 'kind': 'normal'}, 'keyframes': [key], 'children': []}

def backend(op, raw):
	global rev
	p = json.loads(raw)
	assert p['document'] == 1 and p['scene'] == 0 and p['layer'] == 2
	if p['revision'] != rev:
		raise ReferenceError('stale')
	if op == 'layer.details':
		return json.dumps(leaf if 'path' in p else key if 'start' in p else node)
	assert op == 'object.set_properties'
	target = {'layer':node['parameters'], 'keyframe':key, 'object':leaf}[p['target']]
	target.update(p['changes'])
	rev += 1
	return json.dumps({'revision':rev})

native = types.ModuleType('_anicraft')
native._object_api = backend
native._edit_menu = lambda *a: None
sys.modules['_anicraft'] = native
ns = {'_json':json, 'm':types.SimpleNamespace(), 'Menu':type('Menu', (), {})}
exec(compile((Path(__file__).resolve().parents[2] / 'src/python_objects.py').read_text(encoding='utf-8'), 'python_objects.py', 'exec'), ns)
binding = ns['_Binding'](1, rev)
l = ns['_layer'](copy.deepcopy(node), binding=binding, scene=0)
k = l.keyframes[0]
o = k.objects[0]
assert l.name == 'Layer'
assert l.keyframe_at(4).start == 0
assert l.keyframe_at(5) is None
assert l.get_objects()[0].id == 9
assert [x.id for x in l.iter_objects()] == [9]
l.set_property('name', 'New layer')
assert l.name == 'New layer'
k.set_property('label', 'Pose')
assert k.parameters['label'] == 'Pose'
o.set_properties(name='New leaf')
assert o.name == 'New leaf'
assert binding.revision == 10
p = o.parameters
p['name'] = 'Detached'
assert o.name == 'New leaf'
ro = ns['_layer'](copy.deepcopy(node), read_only=True)
assert ro.keyframes[0].objects[0].name == 'New leaf'
try:
	ro.keyframes[0].objects[0].set_property('name', 'No')
except PermissionError:
	pass
else:
	raise AssertionError('Reference write accepted')
rev += 1
try:
	_ = o.parameters
except ReferenceError:
	pass
else:
	raise AssertionError('Stale read accepted')
print('PASS: lower API facade contract (mock backend)')
