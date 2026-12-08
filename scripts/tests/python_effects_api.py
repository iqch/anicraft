"""Real embedded AniCraft R75 test. Only edits fresh fixture documents."""
import datetime
import hashlib
import json
import os
from pathlib import Path
import traceback
import zipfile
import anicraft


def test_effects_api():
	stamp = datetime.datetime.now().strftime('%Y%m%d_%H%M%S_%f')
	root = Path(r'C:\Users\papoi\Documents\GitHub\anicraft\scripts\build\reports') / f'result-R75-effects-{stamp}-{os.getpid()}'
	root.mkdir(parents=True, exist_ok=False)
	created = []
	passed = 0
	failure = None
	prior = None
	before = None

	def log(message):
		print(message)
		with (root / 'console.log').open('a', encoding='utf-8') as stream:
			stream.write(str(message) + '\n')
		return

	def check(condition, message):
		nonlocal passed
		if not condition:
			raise AssertionError(message)
		passed += 1
		log(f'PASS {passed:03d}: {message}')
		return

	def reject(classes, call, message):
		try:
			call()
		except classes:
			check(True, message)
		else:
			raise AssertionError(message + ': expected error')
		return

	def new():
		d = anicraft.documents.new(width=320, height=180)
		created.append(d)
		return d

	def handles(doc):
		scene = doc.scenes[0]
		layers = {layer.id:layer for layer in scene.iter_layers()}
		return scene, layers[folder_id], layers[lid]

	def alternate(p):
		kind, value = p['type'], p['default']
		if kind == 'float':
			return 0.5 if value != 0.5 else 0.25
		if kind == 'color':
			return [0.25, 0.5, 0.75, 1.0]
		if kind == 'texture':
			return 'test-placeholder.png'
		if kind == 'enum':
			return next((x for x in p['options'] if x != value), value)
		if kind == 'spline':
			return [[0.0,0.2],[0.5,0.6],[1.0,0.9]]
		raise AssertionError('Unsupported manifest parameter type: ' + kind)

	try:
		prior = anicraft.documents.active
		before = {d.id:(d.path,d.dirty) for d in anicraft.documents}
		check(anicraft.effects_api_version == '1.0', 'Effects API version')
		source = new()
		folder_id = anicraft.execute('layer.new_folder', {'name':'R75 Folder','wrap':False})['layer']
		lid = anicraft.execute('layer.new', {'name':'R75 Layer'})['layer']
		anicraft.execute('layer.move', {'layer':lid,'into':folder_id})
		path = root / 'source.anicraft'
		source.save(path)
		host = new()
		host.save(root / 'host.anicraft')
		scene, folder, layer = handles(source)
		check(isinstance(folder,anicraft.LayerGroup) and isinstance(layer,anicraft.Layer), 'Scene recursive layer enumeration')
		scene.set_properties(name='R75 Scene', description='Notes', duration_frames=100, guides=[{'axis':'vertical','at':42.0}])
		check(scene.name == 'R75 Scene' and scene.parameters['description'] == 'Notes' and scene.parameters['duration_frames'] == 100 and scene.parameters['guides'][0]['at'] == 42.0, 'Live scene parameters')
		old = scene.parameters
		reject(RuntimeError, lambda:scene.set_properties(name='Broken',duration_frames=100001), 'Invalid scene edit rejected')
		check(scene.parameters == old, 'Scene edit rollback')
		for item in (layer,folder):
			mb = item.motion_blur
			check(isinstance(mb,anicraft.MotionBlur), 'MotionBlur object: ' + item.name)
			mb.set_properties(enabled=True,shutter=0.5,samples=4,sampling='stochastic',filter='gaussian',subpixel_x=2,subpixel_y=3,curve=[{'phase':0.0,'visibility':0.25},{'phase':1.0,'visibility':1.0}])
			check(mb.parameters == {'enabled':True,'shutter':0.5,'samples':4,'sampling':'stochastic','filter':'gaussian','subpixel_x':2,'subpixel_y':3,'curve':[{'phase':0.0,'visibility':0.25},{'phase':1.0,'visibility':1.0}]}, 'All motion blur fields patch: ' + item.name)
			old = mb.parameters
			mb.set_property('shutter',0.75)
			check(mb.parameters == dict(old,shutter=0.75), 'Partial MB patch preserves other fields')
			reject(RuntimeError,lambda:mb.set_properties(samples=0,shutter=1.0),'Invalid MB rollback')
			check(mb.parameters == dict(old,shutter=0.75),'MB unchanged after rejection')
			mb.set_property('enabled',False)
		check(anicraft.documents.active == host and source.dirty and not host.dirty,'Inactive document edits restore active tab')
		catalog = anicraft.fx_catalog()
		(root / 'catalog.json').write_text(json.dumps(catalog,ensure_ascii=False,indent=2),encoding='utf-8')
		packages = [p for p in catalog['packages'] if p['package'] != 'anicraft.composecraft.graph']
		check(bool(packages),'Installed GPU FX manifests discovered')
		# Test every discovered package one at a time, avoiding the 32 FX limit.
		for index, package in enumerate(packages,1):
			layer.set_property('fx_stack',[{'instance_id':index,'package':package['package'],'enabled':False,'parameters':{}}])
			effect = layer.effects[0]
			check(isinstance(effect,anicraft.Effect) and effect.package == package['package'] and effect.schema == package,'FX schema: '+package['package'])
			defaults = {p['name']:p['default'] for p in package['parameters']}
			check(effect.parameters == defaults,'Manifest defaults: '+package['package'])
			changes = {p['name']:alternate(p) for p in package['parameters']}
			effect.set_parameters(changes)
			check(effect.parameters == changes,'All parameters roundtrip: '+package['package'])
			if changes:
				name = next(iter(changes))
				effect.set_property(name,defaults[name])
				check(effect.parameters == dict(changes,**{name:defaults[name]}),'Single parameter patch: '+package['package'])
			reject(ValueError,lambda:effect.set_property('__R75_unknown__',1),'Unknown manifest parameter rejected')
			if changes:
				previous = effect.parameters
				reject(ValueError,lambda:effect.set_parameter(next(iter(changes)),{'invalid':True}),'Wrong FX parameter type rejected')
				check(effect.parameters == previous,'Invalid FX edit leaves parameters unchanged')
			if index == 1:
				effect.set_enabled(True)
				check(effect.enabled,'Enable assigned effect')
				effect.set_enabled(False)
				check(not effect.enabled,'Disable assigned effect')
		cc = 'anicraft.composecraft.graph'
		stack = [{'instance_id':1,'package':cc,'enabled':False,'parameters':{'script':{'graph':[]},'context':{'strength':0.5}}},{'instance_id':2,'package':cc,'enabled':False,'parameters':{'context':{'strength':1.0}}}]
		folder.set_property('fx_stack',stack)
		first,second = folder.fx
		first.update_context(center=[0.5,1.25,2.0,3.0], labels=['a','б'], enabled=True)
		check(first.context['strength'] == 0.5 and first.context['center'][1] == 1.25 and first.context['labels'][1] == 'б' and first.context['enabled'] is True and second.context == {'strength':1.0},'Typed ComposeCraft Context patch, independent instances')
		check(folder.get_property('fx_stack')[0]['parameters']['script'] == {'graph':[]},'Script is preserved')
		old = folder.get_property('fx_stack')
		for invalid in ({'frame':1},{'time':2.5},[],None):
			reject((RuntimeError,ValueError),lambda:first.configure(enabled=True,parameters={'context':invalid}),'Invalid Context rejected')
			check(folder.get_property('fx_stack') == old,'Invalid edit leaves entire FX stack unchanged')
		reject(ValueError,lambda:first.set_property('script',{}),'Graph is not editable via Effect')
		first.set_context({'strength':0.75})
		check(first.context == {'strength':0.75},'Whole context replacement')
		source.activate()
		anicraft.execute('edit.undo',{})
		reject(ReferenceError,lambda:first.parameters,'Undo invalidates prior handle')
		_,folder,layer = handles(source)
		check(folder.fx[0].context['center'][1] == 1.25,'Undo restores context')
		anicraft.execute('edit.redo',{})
		_,folder,layer = handles(source)
		check(folder.fx[0].context == {'strength':0.75},'Redo restores context patch')
		source.save()
		hash_before = hashlib.sha256(path.read_bytes()).hexdigest()
		host.activate()
		anicraft.execute('reference.add',{'kind':'scenes','namespace':'R75','path':path.name})
		remote = next(s for s in host.scenes if s.read_only and s.available and s.name == 'R75 Scene')
		rfolder = next(l for l in remote.iter_layers() if l.id == folder_id)
		check(rfolder.fx[0].context == {'strength':0.75},'Referenced FX data readable')
		reject(PermissionError,lambda:remote.set_property('name','No'),'Referenced scene is read-only')
		reject(PermissionError,lambda:rfolder.motion_blur.set_property('enabled',True),'Referenced MB read-only')
		reject(PermissionError,lambda:rfolder.fx[0].set_context({}),'Referenced FX read-only')
		check(hashlib.sha256(path.read_bytes()).hexdigest() == hash_before,'Reference source not changed')
		host.save()
		source.close()
		reopened = anicraft.documents.open(path)
		created.append(reopened)
		scene,folder,layer = handles(reopened)
		check(scene.name == 'R75 Scene' and scene.get_property('duration_frames') == 100 and folder.fx[0].context == {'strength':0.75} and folder.motion_blur.get_property('shutter') == 0.75,'Scene / MB / FX survive save and reopen')
	except Exception:
		failure = traceback.format_exc()
		log(failure)
	finally:
		for doc in reversed(created):
			try:
				if doc in tuple(anicraft.documents) and not doc.dirty:
					doc.close()
			except Exception:
				failure = failure or 'Fixture cleanup failed'
				log(traceback.format_exc())
		try:
			if prior is not None and prior in tuple(anicraft.documents):
				prior.activate()
			if before is not None:
				remaining = {d.id:(d.path,d.dirty) for d in anicraft.documents}
				check(all(remaining.get(i) == x for i,x in before.items()),'Existing documents unchanged')
		except Exception:
			failure = failure or 'Session restoration failed'
			log(traceback.format_exc())
		result = {'revision':'R75','status':'FAILED' if failure else 'PASSED','checks_passed':passed,'failure':failure}
		(root / 'result.json').write_text(json.dumps(result,ensure_ascii=False,indent=2),encoding='utf-8')
		log(f'R75_EFFECTS_API_TESTS={result["status"]}; checks={passed}')
		archive = root.with_suffix('.zip')
		with zipfile.ZipFile(archive,'w',compression=zipfile.ZIP_DEFLATED) as z:
			for file in sorted(root.rglob('*')):
				if file.is_file():
					z.write(file,file.relative_to(root))
		print(f'RESULT_ZIP={archive}')
	return


test_effects_api()
