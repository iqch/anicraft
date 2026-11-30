"""Run inside AniCraft's Python Console, not with external python.exe.
Creates and closes only its own test documents. Writes a RESULT_ZIP on success or failure.
"""
import datetime
import hashlib
import json
import os
from pathlib import Path
import threading
import traceback
import uuid
import zipfile
import anicraft

ROOT = Path(r'C:\Users\papoi\Documents\GitHub\anicraft')


def run_object_api_tests():
	stamp = datetime.datetime.now().strftime('%Y%m%d_%H%M%S_%f')
	root = ROOT / 'scripts' / 'build' / 'reports' / f'result-R62-{stamp}-{os.getpid()}'
	root.mkdir(parents=True, exist_ok=False)
	fixtures = root / 'fixtures'
	fixtures.mkdir()
	log_path = root / 'console.log'
	created = []
	prior = None
	template = None
	menu_name = 'R62-Test-' + uuid.uuid4().hex[:12]
	category = menu_name
	passed = 0
	failure = None

	def log(message):
		print(message)
		with log_path.open('a', encoding='utf-8') as file:
			file.write(str(message) + '\n')
		return

	def check(condition, message):
		nonlocal passed
		if not condition:
			raise AssertionError(message)
		passed += 1
		log(f'PASS {passed:02d}: {message}')
		return

	def expect_error(cls, callback, message):
		try:
			callback()
		except cls:
			check(True, message)
		else:
			raise AssertionError(message + ': expected exception')
		return

	def new(**kwargs):
		doc = anicraft.documents.new(**kwargs)
		created.append(doc)
		return doc

	def open_document(path):
		doc = anicraft.documents.open(path)
		if doc not in created:
			created.append(doc)
		return doc

	def find_layer(items, layer_id):
		for item in items:
			if item.id == layer_id:
				return item
			found = find_layer(item.children, layer_id)
			if found is not None:
				return found
		return None

	try:
		log('R62 embedded object API smoke test')
		check(anicraft.object_api_version == '1.0', 'Object API version')
		check(isinstance(anicraft.documents, anicraft.Documents), 'Documents singleton')
		check(isinstance(anicraft.templates, anicraft.Templates), 'Templates singleton')
		check(isinstance(anicraft.ui, anicraft.UI), 'UI singleton')
		check(isinstance(anicraft.ui.viewport, anicraft.Viewport), 'Viewport object')
		check(isinstance(anicraft.ui.timeline, anicraft.Timeline), 'Timeline object')
		check(isinstance(anicraft.ui.menu, anicraft.Menu), 'Menu object')
		prior = anicraft.documents.active
		before = {d.id for d in anicraft.documents}
		source = new(width=320, height=180, fps=24)
		check(source.id not in before, 'New document has its own identity')
		check(source.parameters['stage']['width'] == 320, 'Document stage parameters')
		anicraft.execute('scene.rename', {'name':'R62 Source'})
		folder_id = anicraft.execute('layer.new_folder', {'name':'R62 Folder'})['layer']
		child_id = anicraft.execute('layer.new', {'name':'R62 Child'})['layer']
		anicraft.execute('layer.move', {'layer':child_id, 'into':folder_id})
		local = source.scenes[0]
		folder = find_layer(local.timeline, folder_id)
		check(isinstance(folder, anicraft.LayerGroup), 'Folder exposed as LayerGroup')
		check(any(x.id == child_id for x in folder.children), 'Folder retains child in timeline hierarchy')
		check(isinstance(find_layer(local.timeline, child_id), anicraft.Layer), 'Leaf exposed as Layer')
		check(local.name == 'R62 Source' and local.reference is None and not local.read_only, 'Local scene identity')
		check(local.parameters['frame_count'] >= 1, 'Scene parameters')
		params = local.parameters
		params['name'] = 'Modified detached dictionary'
		check(local.name == 'R62 Source', 'Changing returned parameters cannot change the model')
		source_path = fixtures / 'source.anicraft'
		source.save(source_path)
		check(source_path.is_file() and not source.dirty, 'Document.save(path)')
		expect_error(RuntimeError, lambda: source.save_copy(source_path, overwrite=True), 'Cannot overwrite an open document with save_copy')

		host = new(width=640, height=360)
		host_path = fixtures / 'host.anicraft'
		host.save(host_path)
		check(source in tuple(anicraft.documents) and host in tuple(anicraft.documents), 'All open documents are iterable')
		check(anicraft.documents.get(source.id) == source and not source.active, 'Parked document accessible by ID')
		check(anicraft.ui.active_document == host, 'UI active document')
		check(source.parameters['stage']['width'] == 320 and host.parameters['stage']['width'] == 640, 'Document handles never alias active tab')
		# Modify source, then save it while host is active.
		source.activate()
		anicraft.set_metadata({'R62_test':True})
		host.activate()
		check(source.dirty, 'Legacy metadata edit targets the active document')
		source.save()
		check(not source.dirty and anicraft.documents.active == host, 'Save inactive document and restore active tab')
		original = hashlib.sha256(source_path.read_bytes()).hexdigest()
		anicraft.execute('reference.add', {'kind':'scenes','namespace':'R62','path':source_path.name})
		anicraft.execute('reference.add', {'kind':'symbols','namespace':'R62','path':source_path.name})
		gone = fixtures / 'offline.anicraft'
		gone.write_bytes(source_path.read_bytes())
		anicraft.execute('reference.add', {'kind':'scenes','namespace':'Offline','path':gone.name})
		gone.unlink()
		refs = {(r.kind, r.namespace):r for r in host.references}
		check(len(refs) == 3 and all(isinstance(r, anicraft.Reference) for r in refs.values()), 'References retain both namespace scopes')
		check(refs['scenes','R62'].available and refs['symbols','R62'].available, 'Relative references resolve against host document')
		check(not refs['scenes','Offline'].available and refs['scenes','Offline'].error, 'Offline reference remains visible')
		check(any(s.name == 'R62 Source' and not s.available for s in refs['scenes','Offline'].scenes), 'Offline scene retains catalog identity')
		expect_error(RuntimeError, lambda: refs['scenes','Offline'].scenes[0].timeline, 'Offline timeline fails explicitly rather than returning fake layers')
		remote = next(s for s in host.scenes if s.reference is not None and s.reference.namespace == 'R62')
		check(remote.read_only and remote.available and remote.reference.kind == 'scenes', 'Document.scenes includes referenced scenes')
		check(find_layer(remote.timeline, child_id).read_only, 'Referenced layer is read-only')
		check(remote.reference.scenes[0].name == remote.name, 'Scene.reference exposes its scene collection')
		anicraft.execute('reference.scene_visibility', {'namespace':'R62','scene':'R62 Source','layer':child_id,'visible':False})
		updated = next(s for s in host.scenes if s.reference is not None and s.reference.namespace == 'R62')
		check(find_layer(updated.timeline, child_id).parameters['visible'] is False, 'Host visibility override included in referenced timeline')
		check(find_layer(remote.timeline, child_id).parameters['visible'] is True, 'Previously read Scene remains a snapshot')
		anicraft.execute('reference.set_enabled', {'kind':'scenes','namespace':'R62','enabled':False})
		check(any(s.reference is not None and s.reference.namespace == 'R62' and not s.reference.enabled for s in host.scenes), 'Disabled scene reference remains enumerable')
		anicraft.execute('reference.set_enabled', {'kind':'scenes','namespace':'R62','enabled':True})
		check(hashlib.sha256(source_path.read_bytes()).hexdigest() == original, 'Read-only reference operations did not modify source file')

		copies = fixtures / 'copies'
		copies.mkdir()
		copy_path = copies / 'host-copy.anicraft'
		dirty_before = host.dirty
		host.save_copy(copy_path)
		check(copy_path.is_file() and Path(host.path) == host_path and host.dirty == dirty_before, 'Save Copy keeps original path and dirty state')
		expect_error(RuntimeError, lambda: host.save_copy(copy_path), 'Save Copy requires explicit overwrite')
		copy_doc = open_document(copy_path)
		check(copy_doc != host and Path(copy_doc.path) == copy_path, 'Open creates a separate document')
		check(any(r.namespace == 'R62' and r.kind == 'scenes' and r.available for r in copy_doc.references), 'Relocated copy keeps its reference destination')
		check(anicraft.documents.open(copy_path) == copy_doc, 'Opening same file selects existing document')
		copy_doc.save()
		copy_doc.close()
		expect_error(ReferenceError, lambda: copy_doc.parameters, 'Closed document handle raises ReferenceError')

		builtin = next(t for t in anicraft.templates if t.kind == 'builtin')
		check(isinstance(builtin, anicraft.Template), 'Built-in template collection')
		builtin_doc = builtin.new_document()
		created.append(builtin_doc)
		check(builtin_doc.path is None, 'New document from built-in template is untitled')
		builtin_doc.save(fixtures / 'builtin.anicraft')
		builtin_doc.close()
		# Save the parked source as a uniquely named user template, not in a personal category.
		previous = anicraft.documents.active
		template = source.save_as_template('Object API', category)
		check(template.kind == 'user' and Path(template.path).is_file(), 'Save document as user template')
		check(anicraft.documents.active == previous and Path(source.path) == source_path and not source.dirty, 'Saving template does not modify original document or active tab')
		check(any(t.id == template.id for t in anicraft.templates), 'New user template is enumerable')
		user_doc = anicraft.documents.new_from_template(template)
		created.append(user_doc)
		check(user_doc.path is None and user_doc.scenes[0].name == 'R62 Source', 'Open user template as new document')
		user_doc.save(fixtures / 'from-template.anicraft')
		user_doc.close()

		host.activate()
		check(isinstance(anicraft.ui.viewport.zoom, (int,float)) and len(anicraft.ui.viewport.pan) == 2, 'Viewport state')
		check(anicraft.ui.timeline.frame >= 0 and anicraft.ui.timeline.frame_count >= 1, 'Timeline state')
		menu = anicraft.ui.menu
		menu.add_menu(menu_name + '/Nested')
		menu.add(menu_name + '/Nested/Command', lambda: None)
		menu.add_separator(menu_name + '/Nested')
		check(menu.find(menu_name + '/Nested') is not None, 'Menu and nested command registration')
		check(menu.set_enabled(menu_name + '/Nested/Command', False) == 1, 'Menu item state')
		check(menu.remove(menu_name + '/Nested/Command') == 1, 'Remove menu item')
		check(menu.remove_menu(menu_name) > 0 and menu.find(menu_name + '/Nested') is None, 'Remove custom menu subtree')
		old_menu = anicraft.add_menu(menu_name)
		old_menu.add_item('Legacy', lambda: None)
		check(menu.find(menu_name) is not None, 'Legacy menu registrations visible in new Menu object')
		menu.remove_menu(menu_name)
		thread_errors = []
		def worker():
			try:
				len(anicraft.documents)
			except Exception as exc:
				thread_errors.append(exc)
			return
		thread = threading.Thread(target=worker)
		thread.start()
		thread.join(5)
		check(not thread.is_alive() and len(thread_errors) == 1 and isinstance(thread_errors[0], RuntimeError), 'Worker-thread access rejected without deadlock')
		expect_error(RuntimeError, host.close, 'Dirty document cannot be closed by API without saving')
		host.save()
		log('All functional checks completed; closing only test documents.')
	except Exception:
		failure = traceback.format_exc()
		log(failure)
	finally:
		# Do not discard any unsaved state, even after a failed assertion.
		try:
			if hasattr(anicraft, 'ui'):
				anicraft.ui.menu.remove_menu(menu_name)
			live = {d.id for d in anicraft.documents}
			for doc in reversed(created):
				if doc.id in live:
					if doc.dirty:
						log(f'TEST_DOCUMENT_RETAINED: {doc.id} {doc.name} (dirty)')
					else:
						doc.close()
			if prior is not None and prior.id in {d.id for d in anicraft.documents}:
				prior.activate()
			if template is not None:
				path = Path(template.path)
				# Only remove the unique test template returned by this invocation.
				if path.parent.name != category or path.name != 'Object API.anicraft':
					raise RuntimeError(f'Unexpected test template path: {path}')
				path.unlink(missing_ok=True)
				path.with_suffix('.png').unlink(missing_ok=True)
				if not any(path.parent.iterdir()):
					path.parent.rmdir()
		except Exception:
			cleanup = traceback.format_exc()
			log(cleanup)
			failure = failure or cleanup
		result = {'revision':'R62','checks_passed':passed,'status':'FAILED' if failure else 'PASSED','failure':failure}
		(root / 'result.json').write_text(json.dumps(result, ensure_ascii=False, indent=2), encoding='utf-8')
		log(f'R62_OBJECT_API_TESTS={result["status"]}; checks={passed}')
		archive = root.with_suffix('.zip')
		try:
			with zipfile.ZipFile(archive, 'w', compression=zipfile.ZIP_DEFLATED) as z:
				for file in sorted(root.rglob('*')):
					if file.is_file():
						z.write(file, file.relative_to(root))
			print(f'RESULT_ZIP={archive}')
		except Exception:
			log(traceback.format_exc())
			print(f'RESULT_DIR={root}')
			print('RESULT_ZIP=')
	return


run_object_api_tests()
