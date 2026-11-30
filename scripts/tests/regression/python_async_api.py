"""Separate nonblocking integration test: queued callback + cooperative asyncio.
Run inside AniCraft and keep the application open until RESULT_ZIP appears.
No GUI windows are created, no document is edited, no nested event loop is used.
"""
import asyncio
import datetime
import json
import os
from pathlib import Path
import traceback
import zipfile
import anicraft


async def test_async_api():
	root = Path(r'C:\Users\papoi\Documents\GitHub\anicraft') / 'scripts' / 'build' / 'reports' / f'result-R74-async-{datetime.datetime.now():%Y%m%d_%H%M%S_%f}-{os.getpid()}'
	root.mkdir(parents=True,exist_ok=False)
	checks = []
	failure = None
	try:
		def check(ok,label):
			if not ok:
				raise AssertionError(label)
			checks.append(label)
			print('PASS: '+label)
			return
		await asyncio.sleep(0)
		check(len(anicraft.documents) == len(tuple(anicraft.documents)), 'Cooperative coroutine can read GUI-owned API')
		if anicraft.documents.active is not None:
			info = await anicraft.execute_async('doc.info',{})
			check(isinstance(info,dict), 'execute_async delegates to Engine')
		event = asyncio.Event()
		observed = []
		def callback(value, *, label):
			observed.append((value,label,len(anicraft.documents)))
			event.set()
			return
		queued = anicraft.qt_callback(callback)
		queued(17,label='queued')
		check(not observed,'qt_callback does not execute synchronously')
		await asyncio.wait_for(event.wait(),timeout=10)
		check(len(observed)==1 and observed[0][:2]==(17,'queued'),'Queued callback arguments and GUI access')
		async_event = asyncio.Event()
		async def callback_async():
			await asyncio.sleep(0)
			async_event.set()
			return
		anicraft.qt_callback(callback_async)()
		await asyncio.wait_for(async_event.wait(),timeout=10)
		check(async_event.is_set(),'Queued coroutine callback scheduled')
	except Exception:
		failure = traceback.format_exc()
		print(failure)
	finally:
		data = {'revision':'R74-async','status':'FAILED' if failure else 'PASSED','checks_passed':len(checks),'checks':checks,'failure':failure}
		(root / 'result.json').write_text(json.dumps(data,ensure_ascii=False,indent=2),encoding='utf-8')
		archive = root.with_suffix('.zip')
		with zipfile.ZipFile(archive,'w',compression=zipfile.ZIP_DEFLATED) as z:
			z.write(root/'result.json','result.json')
		print(f'R74_ASYNC_API_TESTS={data["status"]}; checks={len(checks)}')
		print(f'RESULT_ZIP={archive}')
	return


_anicraft_regression_async_task = anicraft.run(test_async_api())
