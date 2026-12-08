"""R76 regression via actual MCP stdio, no Python embedding or external packages."""
import argparse
import base64
import datetime
import hashlib
import json
import os
from pathlib import Path
import queue
import subprocess
import threading
import traceback
import zipfile

ROOT = Path(__file__).resolve().parents[3]
CC = 'anicraft.composecraft.graph'

class Rejected(Exception):
	pass

class Client:
	def __init__(self, argv, report):
		self.report = report
		self.seq = 0
		self.q = queue.Queue()
		self.stderr = (report / 'stderr.log').open('wb')
		try:
			self.p = subprocess.Popen(argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=self.stderr, cwd=ROOT)
		except BaseException:
			self.stderr.close()
			raise
		threading.Thread(target=self.reader, daemon=True).start()
		return

	def reader(self):
		try:
			for line in self.p.stdout:
				self.q.put(line)
		finally:
			self.q.put(None)
		return

	def record(self, direction, value):
		with (self.report / 'transcript.jsonl').open('a', encoding='utf-8') as f:
			f.write(json.dumps({'direction':direction,'message':value}, ensure_ascii=False)+'\n')
		return

	def request(self, method, params=None, notify=False):
		self.seq += 1
		msg = {'jsonrpc':'2.0','method':method,'params':params or {}}
		if not notify:
			msg['id'] = self.seq
		self.record('send',msg)
		self.p.stdin.write((json.dumps(msg, ensure_ascii=False)+'\n').encode('utf-8'))
		self.p.stdin.flush()
		if notify:
			return
		try:
			line = self.q.get(timeout=90)
		except queue.Empty as e:
			raise TimeoutError('MCP response timed out; writes are NEVER retried') from e
		if line is None:
			raise RuntimeError('MCP process exited; see stderr.log')
		response = json.loads(line)
		self.record('recv',response)
		if response.get('id') != self.seq:
			raise RuntimeError('Unexpected MCP response ID')
		if 'error' in response:
			raise Rejected(str(response['error']))
		return response['result']

	def tool(self, name, **args):
		result = self.request('tools/call',{'name':name,'arguments':args})
		text = result['content'][0]['text']
		if result.get('isError'):
			raise Rejected(text)
		return json.loads(text)

	def read(self, operation, **params):
		return self.tool('anicraft_objects',operation=operation,params=params)

	def edit(self, operation, **params):
		return self.tool('anicraft_object_edit',operation=operation,params=params)

	def close(self):
		try:
			self.p.stdin.close()
			try:
				self.p.wait(timeout=5)
			except subprocess.TimeoutExpired:
				self.p.terminate()
				try:
					self.p.wait(timeout=5)
				except subprocess.TimeoutExpired:
					self.p.kill()
					self.p.wait()
		finally:
			self.stderr.close()
		return


def run(args):
	stamp = datetime.datetime.now().strftime('%Y%m%d_%H%M%S_%f')
	report = ROOT / 'scripts/build/reports' / f'result-R76-mcp-{args.mode}-{stamp}-{os.getpid()}'
	work = report / 'work'
	work.mkdir(parents=True)
	outside = report / 'outside.anicraft'
	outside.write_bytes(b'R76 outside-root sentinel')
	(work/'texture.png').write_bytes(base64.b64decode('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAACklEQVR4nGNgAAIAAAUAAQ0KLbQAAAAASUVORK5CYII='))
	argv = [str(args.cli.resolve()),'mcp','--automation-read-root',str(work),'--automation-write-root',str(work)]
	if args.mode == 'live':
		argv += ['--bridge',str(args.bridge)]
	passed, skipped = [], []
	created = set()
	prior = None
	before = None
	client = None
	failure = None
	live = args.mode == 'live'

	def log(message):
		print(message,flush=True)
		with (report / 'console.log').open('a',encoding='utf-8') as f:
			f.write(str(message)+'\n')
		return

	def check(condition, message):
		if not condition:
			raise AssertionError(message)
		passed.append(message)
		log(f'PASS {len(passed):03d}: {message}')
		return

	def reject(call,message,expected=None):
		try:
			call()
		except Rejected as e:
			log(f'Expected rejection: {e}')
			if expected and expected not in str(e):
				raise AssertionError(f'Wrong rejection reason: {e}') from e
			check(True,message)
		else:
			raise AssertionError(message+': expected protocol/command rejection')
		return

	def skip(message):
		skipped.append(message)
		log('SKIP: '+message)
		return

	def info(doc):
		return client.read('document.info',document=doc)

	def contents(doc):
		return client.read('document.contents',document=doc)

	def addr(doc, **extra):
		return dict(document=doc,revision=info(doc)['revision'],scene=0,**extra)

	def patch(doc,target,changes,**extra):
		return client.edit('object.set_properties',**addr(doc,target=target,changes=changes,**extra))

	def layer(doc,lid,**extra):
		return client.read('layer.details',**addr(doc,layer=lid,**extra))

	def raw(doc,command,**params):
		rows = client.read('documents')
		if doc not in created or not any(r['id']==doc and r['active'] for r in rows):
			raise RuntimeError('Refusing unaddressed mutation outside active test document')
		return client.tool('anicraft_run',command=command,params=params)['result']

	def new(operation='documents.new',**params):
		d = client.edit(operation,**params)['id']
		if before is not None and d in before:
			raise RuntimeError('Test creation unexpectedly selected an original document')
		created.add(d)
		return d

	def stack(doc,lid):
		return layer(doc,lid)['parameters']['fx_stack']

	def fx(doc,lid,index,package,**changes):
		return patch(doc,'effect',changes,layer=lid,fx=index,package=package)

	def alternate(p):
		kind = p['type']
		if kind=='float':
			return 0.5 if p['default']!=0.5 else 0.25
		if kind=='color':
			return [0.25,0.5,0.75,1.0]
		if kind=='texture':
			return str(work/'texture.png')
		if kind=='enum':
			return next((v for v in p['options'] if v!=p['default']),p['default'])
		if kind=='spline':
			return [[0.0,0.2],[0.5,0.6],[1.0,0.9]]
		raise AssertionError('Unknown manifest type '+kind)

	try:
		client = Client(argv,report)
		init = client.request('initialize',{'protocolVersion':'2025-03-26','capabilities':{},'clientInfo':{'name':'R76 regression','version':'1'}})
		check(bool(init.get('protocolVersion')),'MCP initialize')
		client.request('notifications/initialized',notify=True)
		names = {t['name'] for t in client.request('tools/list')['tools']}
		check({'anicraft_objects','anicraft_object_edit','anicraft_run','anicraft_document','anicraft_commands','anicraft_run_script','anicraft_render'}<=names,'New and legacy tools discoverable')
		rows = client.read('documents')
		check(sum(bool(r['active']) for r in rows)==1,'Exactly one active document (live: open a saved document first)')
		if live:
			before = {r['id']:(r['path'],r['dirty'],r['revision']) for r in rows}
			prior = next(r['id'] for r in rows if r['active'])
			if not info(prior)['path']:
				raise RuntimeError('Live: open a saved document first, to avoid replacing the startup placeholder')
			check(client.read('ui')['active_document']==prior,'Live UI active identity')
		else:
			check(len(rows)==1,'Headless singleton')
			reject(lambda:client.read('ui'),'Headless UI unavailable')
		reject(lambda:client.read('documents.new'),'Read tool rejects mutation')
		reject(lambda:client.edit('documents'),'Write tool rejects read operation')
		reject(lambda:client.edit('documents.open',path=str(outside)),'Read root enforced','automation read root')
		source = new(width=320,height=180)
		check(info(source)['id']==source,'Stable document identity')
		folder = raw(source,'layer.new_folder',name='R76 Folder',wrap=False)['layer']
		lid = raw(source,'layer.new',name='R76 Artwork')['layer']
		raw(source,'layer.move',layer=lid,into=folder)
		raw(source,'layer.select',layer=lid)
		for x in (10,50):
			raw(source,'draw.rect',x=x,y=20,w=30,h=30,object=True,fill='#446688',stroke=None)
		raw(source,'edit.select_all')
		raw(source,'modify.group')
		raw(source,'timeline.insert_keyframe',layer=lid,frame=5)
		keys = layer(source,lid,keys=True)['keyframes']
		check([k['start'] for k in keys]==[0,5],'Authored keyframes in order')
		group = keys[1]['elements'][0]
		members = group['kind']['Group']['members']['layers']
		member_layer = next(l for l in members if any(k['elements'] for k in l['keyframes']))
		member_key = next(k for k in member_layer['keyframes'] if k['elements'])
		leaf = member_key['elements'][0]
		path = {'id':group['id'],'children':[{'layer':member_layer['id'],'start':member_key['start'],'id':leaf['id']}]}
		check(layer(source,lid,start=5,path=path)['id']==leaf['id'],'Nested object address')
		source_path = work/'source.anicraft'
		client.edit('document.save',document=source,path=str(source_path))
		check(source_path.is_file() and not info(source)['dirty'],'Save fixture')
		if live:
			host = new(width=320,height=180)
			client.edit('document.save',document=host,path=str(work/'host.anicraft'))
		else:
			host = None
		stale = addr(source,target='layer',layer=lid,changes={'name':'stale'})
		patch(source,'scene',{'name':'R76 Scene','description':'Notes','duration_frames':100})
		check(client.read('scene.details',**addr(source))['name']=='R76 Scene','Scene properties')
		reject(lambda:client.edit('object.set_properties',**stale),'Stale revision rejected')
		patch(source,'object',{'name':'R76 leaf','alpha':0.5,'fill_color':'#ff3300'},layer=lid,start=5,path=path)
		check(layer(source,lid,start=5,path=path)['name']=='R76 leaf','Nested object mutation')
		check(layer(source,lid,start=0,path=path)['name']!='R76 leaf','Other keyframe unchanged')
		patch(source,'keyframe',{'label':'R76 key','duration':2},layer=lid,start=5)
		check(layer(source,lid,start=5)['label']=='R76 key','Keyframe properties')
		patch(source,'layer',{'name':'Renamed','opacity':0.6},layer=lid)
		old=layer(source,lid)
		reject(lambda:patch(source,'layer',{'name':'Bad','opacity':2},layer=lid),'Invalid property rejected')
		check(layer(source,lid)==old,'Atomic rejection')
		patch(source,'layer',{'locked':True},layer=folder)
		reject(lambda:patch(source,'object',{'name':'Forbidden'},layer=lid,start=5,path=path),'Parent folder lock enforced')
		patch(source,'layer',{'locked':False},layer=folder)
		mb={'enabled':True,'shutter':0.5,'samples':4,'sampling':'stochastic','filter':'gaussian','subpixel_x':2,'subpixel_y':3,'curve':[{'phase':0.0,'visibility':0.25},{'phase':1.0,'visibility':1.0}]}
		for item in (folder,lid):
			patch(source,'layer',{'motion_blur':mb},layer=item)
			check(layer(source,item)['parameters']['motion_blur']==mb,'Motion Blur roundtrip '+str(item))
			reject(lambda:patch(source,'layer',{'motion_blur':dict(mb,samples=0)},layer=item),'Invalid Motion Blur rejected')
			patch(source,'layer',{'motion_blur':dict(mb,enabled=False)},layer=item)
		catalog=client.read('fx.catalog')
		packages=[p for p in catalog['packages'] if p['package']!=CC]
		check(any(p['package']==CC for p in catalog['packages']),'ComposeCraft FX schema')
		if not packages:
			skip('No WGSL manifests discovered')
		for i,p in enumerate(packages,1):
			package=p['package']
			patch(source,'layer',{'fx_stack':[{'instance_id':i,'package':package,'enabled':False,'parameters':{}}]},layer=lid)
			values={v['name']:alternate(v) for v in p['parameters']}
			fx(source,lid,i,package,parameters=values)
			check(stack(source,lid)[0].get('parameters',{})==values,'FX parameter roundtrip '+package)
			reject(lambda:fx(source,lid,i,package,parameters={'__R76_unknown__':1}),'Unknown FX parameter rejected '+package)
			if values:
				reject(lambda:fx(source,lid,i,package,parameters={next(iter(values)):{'bad':True}}),'Wrong FX parameter type rejected '+package)
			for v in p['parameters']:
				if v['type']=='texture':
					reject(lambda:fx(source,lid,i,package,parameters={v['name']:str(outside)}),'Texture root enforced','automation read root')
			check(stack(source,lid)[0].get('parameters',{})==values,'FX rollback '+package)
		patch(source,'layer',{'fx_stack':[{'instance_id':1,'package':CC,'enabled':False,'parameters':{'context':{'strength':0.5}}},{'instance_id':2,'package':CC,'enabled':False,'parameters':{'context':{'strength':1.0}}}]},layer=folder)
		context={'center':[0.5,1.25,2.0,3.0],'labels':['a','б'],'enabled':True,'strength':0.75}
		fx(source,folder,1,CC,parameters={'context':context})
		check(stack(source,folder)[0]['parameters']['context']==context and stack(source,folder)[1]['parameters']['context']=={'strength':1.0},'Typed Context and independent FX instances')
		for invalid in ({'frame':1},{'time':2.5},[],None):
			reject(lambda:fx(source,folder,1,CC,parameters={'context':invalid}),'Reserved/invalid Context rejected: '+repr(invalid))
		check(stack(source,folder)[0]['parameters']['context']==context,'Context rollback')
		reject(lambda:fx(source,folder,1,CC,parameters={'script':{}}),'Internal graph cannot be edited')
		bad=stack(source,folder)
		bad[0]['parameters']['script']={}
		reject(lambda:patch(source,'layer',{'fx_stack':bad},layer=folder),'Stack cannot bypass graph restriction')
		fx(source,folder,1,CC,parameters={'context':{'strength':0.25}})
		client.edit('document.undo',document=source,revision=info(source)['revision'])
		check(stack(source,folder)[0]['parameters']['context']==context,'Addressed Undo')
		client.edit('document.redo',document=source,revision=info(source)['revision'])
		check(stack(source,folder)[0]['parameters']['context']=={'strength':0.25},'Addressed Redo')
		client.edit('document.set_metadata',document=source,revision=info(source)['revision'],value={'R76':[1,'б',True]})
		check(client.read('document.metadata',document=source)['value']=={'R76':[1,'б',True]},'Metadata roundtrip')
		if live:
			check(client.read('ui')['active_document']==host and info(source)['dirty'] and not info(host)['dirty'],'Inactive edits and Undo/Redo preserve active tab')
			reject(lambda:client.edit('document.close',document=source),'Dirty tab close refused')
			client.edit('document.activate',document=source)
		# Raw engine route must enforce same validation, not just MCP wrapper.
		reject(lambda:raw(source,'object_api.set_properties',**addr(source,target='effect',layer=folder,fx=1,package=CC,changes={'parameters':{'context':{'frame':1}}})),'Legacy command uses FX validation')
		reject(lambda:raw(source,'object_api.set_properties',**addr(source,target='layer',layer=folder,changes={'fx_stack':bad})),'Legacy command cannot replace graph')
		reject(lambda:raw(source,'layer.fx.script.set',scene=0,layer=folder,fx=1,script={}), 'Legacy script replacement refused')
		copy_path=work/'copy.anicraft'
		prior_info=info(source)
		client.edit('document.save_copy',document=source,path=str(copy_path))
		check(copy_path.is_file() and info(source)==prior_info,'Save Copy preserves document state')
		reject(lambda:client.edit('document.save_copy',document=source,path=str(copy_path)),'Copy overwrite requires explicit permission')
		reject(lambda:client.edit('document.save_copy',document=source,path=str(outside),overwrite=True),'Write root enforced','automation write root')
		check(outside.read_bytes()==b'R76 outside-root sentinel','Outside sentinel unchanged')
		client.edit('document.save',document=source)
		hash_before=hashlib.sha256(source_path.read_bytes()).hexdigest()
		folder_path=work/'templates'
		folder_path.mkdir()
		template=client.edit('document.save_as_template',document=source,folder=str(folder_path),category='R76',name='Fixture')
		check(any(t['name']=='Fixture' for t in client.read('templates',folder=str(folder_path))['user']),'User template catalog')
		check(bool(client.read('templates')['builtin']),'Builtin template catalog')
		from_template=new('documents.new_from_template',path=template['path'])
		check(info(from_template)['path'] is None and contents(from_template)['scenes'][0]['name']=='R76 Scene','New document from template')
		client.edit('document.save',document=from_template,path=str(work/'from-template.anicraft'))
		if not live:
			reject(lambda:info(source),'Headless old document identity invalidated')
			host=new(width=320,height=180)
			client.edit('document.save',document=host,path=str(work/'host.anicraft'))
		else:
			client.edit('document.activate',document=host)
		raw(host,'reference.add',kind='scenes',namespace='R76',path=source_path.name)
		remote=next(s for s in contents(host)['scenes'] if s['read_only'] and s['name']=='R76 Scene')
		check(remote['available'] and remote['timeline'],'Reference snapshot includes authored data')
		reject(lambda:patch(host,'scene',{'name':'Forbidden'},reference=remote['reference']),'Reference write rejected')
		check(hashlib.sha256(source_path.read_bytes()).hexdigest()==hash_before,'Referenced file unchanged')
		client.edit('document.save',document=host)
		if live:
			client.edit('document.close',document=source)
			reject(lambda:info(source),'Closed tab identity invalidated')
		reopened=new('documents.open',path=str(source_path))
		check(reopened!=source and layer(reopened,lid,start=5,path=path)['name']=='R76 leaf','Reopen persisted nested object')
		check(stack(reopened,folder)[0]['parameters']['context']=={'strength':0.25},'Reopen persisted Context')
	except BaseException:
		failure=traceback.format_exc()
		log(failure)
	finally:
		if live and client is not None and before is not None and failure is None:
			try:
				for row in client.read('documents'):
					if row['id'] in created and not row['dirty']:
						client.edit('document.close',document=row['id'])
				if prior is not None:
					client.edit('document.activate',document=prior)
				after=client.read('documents')
				check({r['id']:(r['path'],r['dirty'],r['revision']) for r in after}==before,'Original session preserved; no test tabs remain')
			except BaseException:
				failure=traceback.format_exc()
				log(failure)
		if client is not None:
			try:
				client.close()
			except BaseException:
				failure=failure or traceback.format_exc()
		result={'revision':'R76','mode':args.mode,'status':'FAILED' if failure else 'PASSED_WITH_SKIPS' if skipped else 'PASSED','checks_passed':len(passed),'passed':passed,'skipped':skipped,'failure':failure}
		(report/'result.json').write_text(json.dumps(result,ensure_ascii=False,indent=2),encoding='utf-8')
		log(f'{result["status"]}: {len(passed)} checks; {len(skipped)} skipped')
		archive=report.with_suffix('.zip')
		with zipfile.ZipFile(archive,'w',zipfile.ZIP_DEFLATED) as z:
			for p in report.rglob('*'):
				if p.is_file():
					z.write(p,p.relative_to(report))
		print('RESULT_ZIP='+str(archive),flush=True)
	return int(failure is not None)


def main():
	parser=argparse.ArgumentParser(description=__doc__)
	parser.add_argument('--mode',choices=['headless','live'],default='headless')
	parser.add_argument('--bridge',type=int,default=9878)
	parser.add_argument('--cli',type=Path,default=ROOT/'target/_cargo_cache/release/anicraft-cli.exe')
	return run(parser.parse_args())

if __name__=='__main__':
	raise SystemExit(main())
