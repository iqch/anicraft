"""Offline facade tests; only simulates the transport, not Rust validation/rendering."""
import copy
import json
from pathlib import Path
import sys
import types

rev = 1
params = {'id':2,'name':'Layer','kind':'normal','motion_blur':{'enabled':False,'shutter':1.0,'samples':8},'fx_stack':[{'instance_id':1,'package':'test.tint','enabled':False,'parameters':{'amount':0.5}},{'instance_id':2,'package':'anicraft.composecraft.graph','enabled':False,'parameters':{'script':{'graph':[]},'context':{'x':1}}}]}
node = {'group':False,'parameters':params,'children':[]}
scene = {'name':'Scene','index':0,'reference':None,'available':True,'read_only':False,'parameters':{'name':'Scene','duration_frames':0},'timeline':[node]}
packages = [{'package':'test.tint','name':'Tint','parameters':[{'name':'amount','type':'float','default':1.0,'options':[]},{'name':'color','type':'color','default':[1,1,1,1],'options':[]}]},{'package':'anicraft.composecraft.graph','name':'ComposeCraft','parameters':[{'name':'context','type':'json_object','default':{},'options':[]}]}]

def backend(op, raw):
	global rev
	p = json.loads(raw)
	if op == 'fx.catalog':
		return json.dumps({'packages':packages,'errors':[]})
	assert p['document'] == 1 and p['scene'] == 0
	if p['revision'] != rev:
		raise ReferenceError('stale')
	if op == 'scene.details':
		return json.dumps(scene['parameters'])
	if op == 'layer.details':
		return json.dumps(node)
	assert op == 'object.set_properties'
	changes = p['changes']
	if p['target'] == 'scene':
		assert p['layer'] is None
		scene['parameters'].update(changes)
	elif p['target'] == 'layer':
		params.update(changes)
	else:
		assert p['target'] == 'effect'
		effect = next(e for e in params['fx_stack'] if e['instance_id'] == p['fx'] and e['package'] == p['package'])
		if 'enabled' in changes:
			effect['enabled'] = changes['enabled']
		effect['parameters'].update(changes.get('parameters', {}))
	rev += 1
	return json.dumps({'revision':rev})

native = types.ModuleType('_anicraft')
native._object_api = backend
native._edit_menu = lambda *a:None
sys.modules['_anicraft'] = native
ns = {'_json':json,'m':types.SimpleNamespace(),'Menu':type('Menu',(),{})}
exec(compile((Path(__file__).resolve().parents[2] / 'src/python_objects.py').read_text(encoding='utf-8'),'python_objects.py','exec'),ns)
sc = ns['Scene'](copy.deepcopy(scene),binding=ns['_Binding'](1,rev))
layer = next(sc.iter_layers())
assert sc.name == 'Scene'
sc.set_properties(name='Renamed',duration_frames=100)
assert sc.name == 'Renamed' and sc.get_property('duration_frames') == 100
mb = layer.motion_blur
mb.set_properties(enabled=True,shutter=0.5)
assert mb.parameters == {'enabled':True,'shutter':0.5,'samples':8}
try:
	mb.set_property('missing',1)
except ValueError:
	pass
else:
	raise AssertionError('Unknown MB property accepted')
a,b = layer.effects
assert a.parameters == {'amount':0.5,'color':[1,1,1,1]}
a.set_properties(color=[0,0,0,1])
assert a.parameters['amount'] == 0.5
b.update_context(y=[1,2,3])
assert b.context == {'x':1,'y':[1,2,3]}
assert params['fx_stack'][1]['parameters']['script'] == {'graph':[]}
b.set_context({'z':2})
assert b.context == {'z':2} and a.parameters['color'] == [0,0,0,1]
a.set_enabled(True)
assert a.enabled and not b.enabled
assert layer.get_effect(2).id == 2
ro = ns['Scene'](dict(copy.deepcopy(scene),read_only=True))
for call in (lambda:ro.set_property('name','No'),lambda:next(ro.iter_layers()).motion_blur.set_property('enabled',False),lambda:next(ro.iter_layers()).effects[1].set_context({})):
	try:
		call()
	except PermissionError:
		pass
	else:
		raise AssertionError('Reference edit accepted')
rev += 1
for call in (lambda:sc.parameters,lambda:mb.parameters,lambda:a.parameters):
	try:
		call()
	except ReferenceError:
		pass
	else:
		raise AssertionError('Stale handle accepted')
print('PASS: scene / MB / FX facade contract (mock backend)')
