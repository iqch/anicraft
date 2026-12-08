"""R74 regression: validated property writes, isolated FX context, legacy API.
Run in the AniCraft console. Uses only newly created documents and report files.
"""
import copy
import datetime
import hashlib
import json
import os
from pathlib import Path
import traceback
import uuid
import zipfile
import anicraft

ROOT = Path(r'C:\Users\papoi\Documents\GitHub\anicraft')


def test_extended():
	root = ROOT / 'scripts' / 'build' / 'reports' / f'result-R74-extended-{datetime.datetime.now():%Y%m%d_%H%M%S_%f}-{os.getpid()}'
	root.mkdir(parents=True, exist_ok=False)
	checks = []
	failures = []
	prior = anicraft.documents.active
	created = []

	def log(msg):
		print(msg)
		with (root / 'console.log').open('a', encoding='utf-8') as f:
			f.write(str(msg) + '\n')
		return

	def check(condition, label):
		if not condition:
			raise AssertionError(label)
		checks.append(label)
		log(f'PASS {len(checks):02d}: {label}')
		return

	def reject(error, fn, label):
		try:
			fn()
		except error:
			check(True, label)
		else:
			raise AssertionError(f'{label}: missing {error}')
		return

	def new(name):
		d = anicraft.documents.new(width=160, height=120, fps=24)
		created.append(d)
		d.save(root / f'{name}.anicraft')
		return d

	def find(items, lid):
		for item in items:
			if item.id == lid:
				return item
			result = find(item.children, lid)
			if result is not None:
				return result
		return None

	def layer(doc, lid):
		return find(doc.scenes[0].timeline, lid)

	def documents():
		a = new('save-as-source')
		b = new('save-as-other')
		check(len(anicraft.documents) == len(tuple(anicraft.documents)), 'Document collection length')
		check(tuple(anicraft.documents[:]) == tuple(anicraft.documents), 'Document slice')
		check(anicraft.documents[-1] == tuple(anicraft.documents)[-1], 'Document negative index')
		check(hash(a) == hash(anicraft.documents.get(a.id)), 'Document identity/hash')
		old = Path(a.path)
		other = Path(b.path)
		before = hashlib.sha256(other.read_bytes()).hexdigest()
		reject(RuntimeError, lambda: a.save_as(other, overwrite=True), 'Save As cannot overwrite another open document')
		check(Path(a.path) == old and hashlib.sha256(other.read_bytes()).hexdigest() == before, 'Rejected save leaves both documents intact')
		reject(ValueError, lambda: a.save_copy(root / 'wrong.txt'), 'Invalid native extension refused')
		dest = root / 'save-as-new.anicraft'
		a.save_as(dest)
		check(Path(a.path) == dest and old.is_file() and dest.is_file(), 'Save As changes only addressed document path')
		check(anicraft.documents.active == b and not a.dirty, 'Inactive Save As restores active tab')
		copy_path = root / 'overwrite-copy.anicraft'
		a.save_copy(copy_path)
		a.save_copy(copy_path, overwrite=True)
		check(copy_path.is_file() and Path(a.path) == dest and not a.dirty, 'Explicit Save Copy overwrite')
		check(len(anicraft.templates) == len(tuple(anicraft.templates)), 'Template collection length')
		check(anicraft.templates.get(anicraft.templates[0].id).id == anicraft.templates[0].id, 'Template lookup and indexing')
		reject(KeyError, lambda: anicraft.templates.get('nonexistent-' + uuid.uuid4().hex), 'Unknown template rejected')
		reject(TypeError, lambda: anicraft.documents.new_from_template('not a Template'), 'Template type validation')
		return

	def legacy():
		doc = new('legacy')
		anicraft.set_metadata({'regression':{'text':'Привет','values':[1, 2.5, True]}})
		check(anicraft.get_metadata()['regression']['values'] == [1,2.5,True], 'Legacy metadata JSON roundtrip')
		anicraft.update_metadata({'more':42})
		check(anicraft.get_metadata()['more'] == 42 and 'regression' in anicraft.get_metadata(), 'Legacy metadata merge')
		calls = []
		flag = [False]

		def first():
			calls.append('first')
			return

		def second():
			if not flag[0]:
				raise ValueError('intentional checkpoint failure')
			calls.append('second')
			return

		steps = [('first',first), ('second',second)]
		reject(ValueError, lambda: anicraft.run_steps('regression',steps,reset=True), 'Legacy run_steps failure propagates')
		check(anicraft.get_metadata()['_scriptCheckpoints']['regression']['completed'] == 1, 'Checkpoint records completed step')
		flag[0] = True
		state = anicraft.run_steps('regression',steps)
		check(calls == ['first','second'] and state['status'] == 'completed', 'Checkpoint resumes without rerunning completed step')
		anicraft.run_steps('regression',steps)
		check(calls == ['first','second'], 'Completed checkpoint is idempotent')
		reject(ValueError, lambda: anicraft.run_steps('regression',[('first',first)]), 'Changed step list requires reset')
		doc.save()
		return

	def properties():
		d = new('properties')
		fid = anicraft.execute('layer.new_folder',{'name':'Folder','wrap':False})['layer']
		lid = anicraft.execute('layer.new',{'name':'Artwork'})['layer']
		anicraft.execute('layer.move',{'layer':lid,'into':fid})
		anicraft.execute('layer.select',{'layer':lid})
		anicraft.execute('draw.rect',{'x':10,'y':10,'w':30,'h':30,'object':True,'fill':'#336699','stroke':None})
		# Both handles must share one revision token.
		scene = d.scenes[0]
		items = scene.timeline
		folder, artwork = find(items,fid), find(items,lid)
		check(isinstance(folder,anicraft.LayerGroup) and any(x.id == lid for x in folder), 'Folder is iterable and contains drawing layer')
		artwork.set_parameters({'description':'Проверка','visible':False,'outline':True,'onion':True,'height':2,'opacity':0.375,'volume':0.25,'muted':True,'depth':3.5,'attached':False,'color':'#336699','pre_visibility':'hold','post_visibility':'continue'})
		p = artwork.get_parameters()
		check(p['description'] == 'Проверка' and p['visible'] is False and p['outline'] is True and p['onion'] is True, 'Layer flags and Unicode notes')
		check(p['height'] == 2 and p['opacity'] == 0.375 and p['volume'] == 0.25 and p['muted'] and p['depth'] == 3.5, 'Layer numeric fields')
		check(p['color'].lower().startswith('#336699') and p['pre_visibility'] == 'hold' and p['post_visibility'] == 'continue' and p['attached'] is False, 'Layer color, attachment and outside-frame modes')
		p['description'] = 'detached'
		check(artwork.get_property('description') == 'Проверка', 'Layer parameters detached')
		artwork.set_properties(visible=True,outline=False)
		motion = copy.deepcopy(artwork.get_property('motion_blur'))
		motion['enabled'] = True
		artwork.set_property('motion_blur',motion)
		check(artwork.get_property('motion_blur')['enabled'] is True, 'Motion blur roundtrip')
		motion['enabled'] = False
		artwork.set_property('motion_blur',motion)
		key = artwork.keyframes[0]
		obj = key.objects[0]
		check(obj.kind == 'shape' and obj.keyframe.start == key.start and key.layer.id == artwork.id, 'Parent links on authored objects')
		obj.set_property('stroke_color','#abcdef')
		obj.set_property('stroke_width',2.5)
		check(obj.get_property('stroke_color').lower().startswith('#abcdef') and obj.get_property('stroke_width') == 2.5, 'Shape stroke color and width')
		obj.set_property('stroke_color',None)
		check(obj.get_property('stroke_color') is None and obj.get_property('stroke_width') is None, 'Remove stroke')
		obj.set_property('fill_color',None)
		check(obj.get_property('fill_color') is None, 'Remove fill')
		obj.set_property('fill_color','#123456')
		before = obj.parameters
		reject(RuntimeError,lambda:obj.set_properties(name='bad',alpha=2.0), 'Object validation rejects entire patch')
		check(obj.parameters == before, 'Failed object patch unchanged')
		reject(RuntimeError,lambda:obj.set_property('id',0), 'Object identity immutable')
		reject(RuntimeError,lambda:key.set_property('duration',0), 'Zero key duration rejected')
		folder.set_property('locked',True)
		reject(RuntimeError,lambda:obj.set_property('name','blocked'), 'Locked ancestor prevents object edits')
		folder.set_property('locked',False)
		obj.set_property('name','Unlocked')
		check(obj.name == 'Unlocked', 'Unlock permits editing')
		d.save()
		return

	def tween_and_symbol():
		d = new('tween-symbol')
		lid = anicraft.execute('layer.new',{'name':'Symbol layer'})['layer']
		anicraft.execute('layer.select',{'layer':lid})
		anicraft.execute('draw.rect',{'x':10,'y':10,'w':30,'h':30,'object':True,'fill':'#336699','stroke':None})
		anicraft.execute('edit.select_all',{})
		anicraft.execute('modify.convert_to_symbol',{'name':'Regression symbol','kind':'graphic'})
		anicraft.execute('timeline.insert_keyframe',{'layer':lid,'frame':10})
		anicraft.execute('timeline.create_tween',{'layer':lid,'frame':0})
		anicraft.execute('timeline.goto',{'frame':4})
		check(anicraft.ui.timeline.frame == 4 and anicraft.ui.timeline.frame_count >= 11,'Timeline state tracks Engine playhead')
		artwork = layer(d,lid)
		key = artwork.keyframes[0]
		obj = next(x for x in key.objects if x.kind == 'symbol')
		check(obj.parameters['symbol'] is not None and not obj.children,'Symbol instance exposed without expanding library definition')
		obj.set_properties(loop_mode='SingleFrame',first_frame=0,pivot=None)
		check(obj.get_property('loop_mode') == 'SingleFrame' and obj.get_property('first_frame') == 0 and obj.get_property('pivot') is None,'Symbol loop and pivot properties')
		key.set_properties(tween_orient=True,tween_keep_area=True,tween_easing='Linear')
		p = key.parameters['tween']
		check(p['orient'] is True and p['keep_area'] is True and 'easing' in p,'Classic tween properties')
		reject(RuntimeError,lambda:key.set_property('duration',9),'Tween span resizing rejected by authored API')
		check(key.duration == 10 and anicraft.ui.timeline.frame == 4,'Authored edits do not move playhead or resize span')
		d.save()
		return

	def contexts():
		d = new('contexts')
		lid = anicraft.execute('layer.new',{'name':'Context tests'})['layer']
		artwork = layer(d,lid)
		a = {'integer':7,'floating':0.25,'text':'Кадр','enabled':True,'strings':['a','b'],'ints':[1,2,3,4],'center':[0.5,1.25,2.0,3.0]}
		b = {'strength':2.5,'enabled':False}
		# Disabled instances intentionally isolate serialization/validation from raster execution.
		stack = [{'instance_id':i,'package':'anicraft.composecraft.graph','enabled':False,'parameters':{'context':fields}} for i,fields in enumerate((a,b),1)]
		artwork.set_property('fx_stack',stack)
		def fields(item):
			return [x['parameters']['context'] for x in item.get_property('fx_stack')]
		check(fields(artwork) == [a,b], 'Two instances have independent typed Context dictionaries')
		p = artwork.get_property('fx_stack')
		p[0]['parameters']['context']['integer'] = 99
		check(fields(artwork) == [a,b], 'Returned FX dictionary detached')
		for bad in ([], None, {'frame':1}, {'time':1.0}, {'':1}, {'bad\nname':2}, {'huge':'x'*(1024*1024)}):
			invalid = copy.deepcopy(stack)
			invalid[0]['parameters']['context'] = bad
			reject(RuntimeError,lambda:artwork.set_property('fx_stack',invalid),'Invalid Context rejected: ' + (repr(bad)[:70]))
			check(fields(artwork) == [a,b], 'Rejected Context leaves both instances intact')
		invalid = copy.deepcopy(stack)
		invalid[1]['instance_id'] = invalid[0]['instance_id']
		reject(RuntimeError,lambda:artwork.set_property('fx_stack',invalid),'Duplicate FX instance IDs rejected')
		updated = copy.deepcopy(stack)
		updated[0]['parameters']['context'] = {'center':[4.0,5.0]}
		artwork.set_property('fx_stack',updated)
		check(fields(artwork) == [{'center':[4.0,5.0]},b], 'Replace removes old fields, second instance unaffected')
		anicraft.execute('edit.undo',{})
		check(fields(layer(d,lid)) == [a,b], 'Undo restores whole dictionary')
		anicraft.execute('edit.redo',{})
		check(fields(layer(d,lid)) == [{'center':[4.0,5.0]},b], 'Redo restores replacement')
		d.save()
		path = Path(d.path)
		d.close()
		r = anicraft.documents.open(path)
		created.append(r)
		check(fields(layer(r,lid)) == [{'center':[4.0,5.0]},b], 'Context save/reopen preserves per-instance values')
		return

	try:
		for case in (documents,legacy,properties,tween_and_symbol,contexts):
			log('CASE ' + case.__name__)
			try:
				case()
			except Exception:
				failures.append({'case':case.__name__,'error':traceback.format_exc()})
				log(failures[-1]['error'])
	finally:
		for d in reversed(created):
			try:
				if d in tuple(anicraft.documents):
					if d.dirty:
						log(f'TEST_DOCUMENT_RETAINED: {d.id} {d.name}')
					else:
						d.close()
			except Exception:
				failures.append({'case':'cleanup','error':traceback.format_exc()})
		try:
			if prior is not None and prior in tuple(anicraft.documents):
				prior.activate()
		except Exception:
			failures.append({'case':'restore','error':traceback.format_exc()})
		result = {'revision':'R74-extended','status':'FAILED' if failures else 'PASSED','checks_passed':len(checks),'checks':checks,'failures':failures}
		(root / 'result.json').write_text(json.dumps(result,ensure_ascii=False,indent=2),encoding='utf-8')
		log(f'R74_EXTENDED_API_TESTS={result["status"]}; checks={len(checks)}')
		archive = root.with_suffix('.zip')
		with zipfile.ZipFile(archive,'w',compression=zipfile.ZIP_DEFLATED) as z:
			for file in sorted(root.rglob('*')):
				if file.is_file():
					z.write(file,file.relative_to(root))
		print(f'RESULT_ZIP={archive}')
	return


test_extended()
