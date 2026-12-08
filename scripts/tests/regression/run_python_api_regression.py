"""Execute in AniCraft Python Console, no selection, not external Python.
Runs the three synchronous integration suites and archives their results.
"""
import datetime
import json
import os
from pathlib import Path
import traceback
import zipfile
import anicraft

ROOT = Path(r'C:\Users\papoi\Documents\GitHub\anicraft')


def run_regression(project=ROOT, scripts=None):
	project = Path(project)
	scripts = Path(scripts) if scripts is not None else project / 'scripts' / 'tests' / 'regression'
	reports = project / 'scripts' / 'build' / 'reports'
	root = reports / f'result-R74-python-api-{datetime.datetime.now():%Y%m%d_%H%M%S_%f}-{os.getpid()}'
	root.mkdir(parents=True,exist_ok=False)
	cases = ('python_object_api.py','python_lower_api.py','python_api_extended.py')
	results = []
	try:
		original = {d.id: (d.path,d.dirty) for d in anicraft.documents}
		prior = anicraft.documents.active
	except Exception:
		original = {}
		prior = None
		results.append({'suite':'preflight','status':'FAILED','error':traceback.format_exc()})
	for name in cases if not results else ():
		print('\n=== ' + name + ' ===')
		output = []
		entry = {'suite':name,'status':'FAILED','checks_passed':0}
		try:
			def capture(*args, **kwargs):
				print(*args, **kwargs)
				output.append(kwargs.get('sep',' ').join(map(str,args)))
				return
			path = scripts / name
			namespace = {'__name__':'__main__','__file__':str(path),'print':capture}
			exec(compile(path.read_text(encoding='utf-8-sig'),str(path),'exec'),namespace)
			markers = [line.removeprefix('RESULT_ZIP=') for line in output if line.startswith('RESULT_ZIP=') and line != 'RESULT_ZIP=']
			if len(markers) != 1:
				raise RuntimeError(f'Expected one RESULT_ZIP from {name}, received {markers}')
			child = Path(markers[0]).resolve()
			if child.parent != reports.resolve() or not child.is_file():
				raise RuntimeError(f'Unexpected/missing report: {child}')
			with zipfile.ZipFile(child) as z:
				if z.testzip() is not None:
					raise RuntimeError(f'Corrupt report: {child}')
				data = json.loads(z.read('result.json'))
			entry.update(status=data['status'],checks_passed=data['checks_passed'],child_report=str(child),details=data)
			if entry['status'] not in ('PASSED','FAILED'):
				raise RuntimeError('Unexpected child status')
			# Keep the original report and include its complete bytes in the aggregate.
			(root / child.name).write_bytes(child.read_bytes())
		except Exception:
			entry.update(status='FAILED',error=traceback.format_exc())
			print(entry['error'])
		finally:
			(root / (Path(name).stem + '.log')).write_text('\n'.join(output)+'\n',encoding='utf-8')
			results.append(entry)
			print(f'{name}: {entry["status"]}, checks={entry["checks_passed"]}')
	try:
		current = {d.id: (d.path,d.dirty) for d in anicraft.documents}
		changed = [key for key,val in original.items() if current.get(key) != val]
		retained = [key for key in current if key not in original]
		if prior is not None and prior.id in current:
			prior.activate()
		results.append({'suite':'session_cleanup','status':'FAILED' if changed or retained else 'PASSED','checks_passed':int(not changed and not retained),'changed_original_ids':changed,'retained_test_ids':retained})
	except Exception:
		results.append({'suite':'session_cleanup','status':'FAILED','error':traceback.format_exc()})
	status = 'PASSED' if len(results)==len(cases)+1 and all(x['status']=='PASSED' for x in results) else 'FAILED'
	summary = {'revision':'R74','status':status,'checks_passed':sum(x.get('checks_passed',0) for x in results),'suites':results,'not_run':['asynchronous host callbacks','manual console and PySide GUI','compositor renderer and exchange UI']}
	(root / 'result.json').write_text(json.dumps(summary,ensure_ascii=False,indent=2),encoding='utf-8')
	archive = root.with_suffix('.zip')
	try:
		with zipfile.ZipFile(archive,'w',compression=zipfile.ZIP_DEFLATED) as z:
			for file in sorted(root.iterdir()):
				if file.is_file():
					z.write(file,file.name)
		print(f'R74_PYTHON_API_REGRESSION={status}; checks={summary["checks_passed"]}')
		print(f'RESULT_ZIP={archive}')
	except Exception:
		print(traceback.format_exc())
		print(f'RESULT_DIR={root}')
		print('RESULT_ZIP=')
	return


run_regression()
