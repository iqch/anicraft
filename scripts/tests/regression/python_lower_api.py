"""Run in AniCraft Python Console. Only creates/edits its own documents.
Writes RESULT_ZIP even on failure; never discards an unsaved test document.
"""
import datetime
import hashlib
import json
import os
from pathlib import Path
import traceback
import zipfile
import anicraft

ROOT = Path(r'C:\Users\papoi\Documents\GitHub\anicraft')


def test_lower_api():
	stamp = datetime.datetime.now().strftime('%Y%m%d_%H%M%S_%f')
	root = ROOT / 'scripts' / 'build' / 'reports' / f'result-R71-{stamp}-{os.getpid()}'
	root.mkdir(parents=True, exist_ok=False)
	created = []
	passed = 0
	failure = None
	prior = None

	def log(message):
		print(message)
		with (root / 'console.log').open('a', encoding='utf-8') as f:
			f.write(str(message) + '\n')
		return

	def check(condition, message):
		nonlocal passed
		if not condition:
			raise AssertionError(message)
		passed += 1
		log(f'PASS {passed:02d}: {message}')
		return

	def expect_error(cls, call, message):
		try:
			call()
		except cls:
			check(True, message)
		else:
			raise AssertionError(message + ': expected exception')
		return

	def layer_in(items, lid):
		for item in items:
			if item.id == lid:
				return item
			found = layer_in(item.children, lid)
			if found is not None:
				return found
		return None

	def layer_for(doc, lid, name='R71 Artwork'):
		return layer_in(next(s for s in doc.scenes if s.name == name and s.reference is None).timeline, lid)

	def new():
		doc = anicraft.documents.new(width=320, height=180)
		created.append(doc)
		return doc

	def rect(x):
		anicraft.execute('draw.rect', {'x':x,'y':20,'w':30,'h':30,'object':True,'fill':'#446688','stroke':None})
		return

	try:
		prior = anicraft.documents.active
		check(anicraft.lower_api_version == '1.0', 'Lower API version')
		source = new()
		anicraft.execute('scene.rename', {'name':'R71 Artwork'})
		folder_id = anicraft.execute('layer.new_folder', {'name':'R71 Folder','wrap':False})['layer']
		lid = anicraft.execute('layer.new', {'name':'R71 Layer'})['layer']
		anicraft.execute('layer.move', {'layer':lid,'into':folder_id})
		# Existing layer selection command: explicitly select the normal drawing layer.
		anicraft.execute('layer.select', {'layer':lid})
		rect(10)
		rect(50)
		anicraft.execute('edit.select_all', {})
		anicraft.execute('modify.group', {})
		rect(100)
		anicraft.execute('edit.select_all', {})
		anicraft.execute('modify.group', {})
		anicraft.execute('timeline.insert_keyframe', {'layer':lid,'frame':5})
		anicraft.execute('scene.new', {'name':'R71 Other Scene'})
		other_id = anicraft.execute('layer.new', {'name':'Other'})['layer']
		anicraft.execute('layer.select', {'layer':other_id})
		anicraft.execute('text.create', {'text':'R71 text','size':22,'x':10,'y':20})
		source_path = root / 'source.anicraft'
		source.save(source_path)
		host = new()
		host_path = root / 'host.anicraft'
		host.save(host_path)
		layer = layer_for(source,lid)
		check(layer is not None and isinstance(layer,anicraft.Layer), 'Inactive document / noncurrent scene layer handle')
		keys = layer.keyframes
		check([k.start for k in keys] == [0,5] and all(isinstance(k,anicraft.Keyframe) for k in keys), 'All authored keyframes in order')
		check(keys[0].duration == 5 and layer.keyframe_at(3).start == 0 and layer.keyframe_at(99) is None, 'Zero-based key span lookup')
		check(len(keys[0].objects) == 1 and keys[0].objects[0].kind == 'group', 'Top-level group')
		objs = tuple(keys[1].iter_objects())
		check(len(objs) == 5 and sum(o.kind == 'shape' for o in objs) == 3, 'Recursive nested object traversal')
		check(all(isinstance(o,anicraft.Object) for o in objs), 'Object class')
		check(len(tuple(layer.iter_objects())) == 10 and len(layer.objects_at(5)) == 1, 'Layer object enumeration by frame')
		leaf = next(o for o in objs if o.kind == 'shape')
		old_name = leaf.name
		old_matrix = leaf.parameters['transform']['m'][:]
		matrix = old_matrix[:]
		matrix[4] += 17
		leaf.set_properties(name='R71 leaf', transform={'m':matrix}, alpha=0.5, fill_color='#ff3300')
		check(leaf.name == 'R71 leaf' and leaf.parameters['transform']['m'] == matrix and abs(leaf.get_property('alpha')-0.5)<1e-5, 'Live nested object edit')
		check(leaf.get_property('fill_color').startswith('#ff3300'), 'Shape solid fill')
		check(all(o.name != 'R71 leaf' for o in keys[0].iter_objects()), 'Same ID on another keyframe is not changed')
		check(anicraft.documents.active == host and source.dirty and not host.dirty, 'Inactive edit restores host tab and dirties only source')
		keys[1].set_properties(label='R71 key',duration=2)
		check(keys[1].duration == 2 and keys[1].get_property('label') == 'R71 key', 'Keyframe label and duration')
		layer.set_properties(name='Renamed Layer', opacity=0.6)
		check(layer.name == 'Renamed Layer' and abs(layer.get_property('opacity')-0.6)<1e-5, 'Live layer property edit')
		layer.set_property('locked',True)
		expect_error(RuntimeError,lambda:leaf.set_property('name','Locked'), 'Locked layer rejects object edit')
		layer.set_property('locked',False)
		before = layer.parameters
		expect_error(RuntimeError,lambda:layer.set_properties(name='Bad',opacity=2), 'Invalid patch rejected atomically')
		check(layer.parameters == before, 'Failed edit rolls back every property')
		expect_error(RuntimeError,lambda:keys[0].set_property('duration',6), 'Overlapping keyframes rejected')
		check(keys[0].duration == 5, 'Failed key edit leaves span unchanged')
		text_layer = layer_for(source,other_id,'R71 Other Scene')
		text = next(o for o in text_layer.iter_objects() if o.kind == 'text')
		text.set_property('text_properties',{'text':'R71 changed','size':26})
		check(text.get_property('text') == 'R71 changed' and text.parameters['kind_data']['size'] == 26, 'Text properties relayout through native text command')
		expect_error(ReferenceError,lambda:leaf.parameters, 'Independent stale handle cannot silently edit a replacement')
		source.activate()
		anicraft.execute('edit.undo',{})
		text = next(o for o in layer_for(source,other_id,'R71 Other Scene').iter_objects() if o.kind == 'text')
		check(text.get_property('text') == 'R71 text', 'Undo restores addressed text')
		anicraft.execute('edit.redo',{})
		text = next(o for o in layer_for(source,other_id,'R71 Other Scene').iter_objects() if o.kind == 'text')
		check(text.get_property('text') == 'R71 changed', 'Redo restores text edit')
		source.save()
		original = hashlib.sha256(source_path.read_bytes()).hexdigest()
		host.activate()
		anicraft.execute('reference.add',{'kind':'scenes','namespace':'R71','path':source_path.name})
		remote = next(s for s in host.scenes if s.read_only and s.name == 'R71 Artwork')
		rl = layer_in(remote.timeline,lid)
		rk = rl.keyframes[1]
		ro = next(o for o in rk.iter_objects() if o.name == 'R71 leaf')
		check(rl.read_only and rk.read_only and ro.read_only, 'Reference layer/key/object are read-only')
		check(ro.get_property('fill_color').startswith('#ff3300'), 'Reference contains persisted nested edit')
		expect_error(PermissionError,lambda:ro.set_property('name','Forbidden'), 'Reference object mutation refused')
		expect_error(PermissionError,lambda:rk.set_property('label','Forbidden'), 'Reference key mutation refused')
		check(hashlib.sha256(source_path.read_bytes()).hexdigest() == original, 'Reference source file unchanged')
		host.save()
		source.close()
		reopened = anicraft.documents.open(source_path)
		created.append(reopened)
		check(any(o.name == 'R71 leaf' for o in layer_for(reopened,lid).keyframes[1].iter_objects()), 'Reopened saved file contains object edit')
		expect_error(ReferenceError,lambda:text.parameters,'Closed document invalidates lower handle')
		log('Inspect the two scenes in source.anicraft if desired; fixtures remain in the report.')
	except Exception:
		failure = traceback.format_exc()
		log(failure)
	finally:
		for doc in reversed(created):
			try:
				if doc in tuple(anicraft.documents) and not doc.dirty:
					doc.close()
			except Exception:
				log(traceback.format_exc())
				failure = failure or 'Cleanup failed'
		try:
			if prior is not None and prior in tuple(anicraft.documents):
				prior.activate()
		except Exception:
			log(traceback.format_exc())
			failure = failure or 'Could not restore prior tab'
		result = {'revision':'R71','checks_passed':passed,'status':'FAILED' if failure else 'PASSED','failure':failure}
		(root / 'result.json').write_text(json.dumps(result,ensure_ascii=False,indent=2),encoding='utf-8')
		log(f'R71_LOWER_API_TESTS={result["status"]}; checks={passed}')
		archive = root.with_suffix('.zip')
		with zipfile.ZipFile(archive,'w',compression=zipfile.ZIP_DEFLATED) as z:
			for file in sorted(root.rglob('*')):
				if file.is_file():
					z.write(file,file.relative_to(root))
		print(f'RESULT_ZIP={archive}')
	return


test_lower_api()
