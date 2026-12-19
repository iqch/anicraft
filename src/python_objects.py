# Loaded after the legacy bootstrap in the embedded interpreter. No external import path.
from _anicraft import _object_api, _edit_menu
import copy as _copy


def _object_call(operation, **params):
	return _json.loads(_object_api(operation, _json.dumps(params, allow_nan=False)))


class _Snapshot:
	def __init__(self, data):
		self._data = data
		return

	@property
	def name(self):
		return self._data['name']

	@property
	def parameters(self):
		return _copy.deepcopy(self._data.get('parameters'))

	def get_parameters(self):
		return self.parameters


class _Binding:
	"""One enumeration shares a revision token; unrelated edits invalidate it."""
	def __init__(self, document, revision):
		self.document = document
		self.revision = revision
		return

	def read(self, scene, layer, keys=False, **address):
		return _object_call('layer.details', document=self.document, revision=self.revision, scene=scene, layer=layer, keys=keys, **address)

	def write(self, scene, layer, target, changes, **address):
		result = _object_call('object.set_properties', document=self.document, revision=self.revision, scene=scene, layer=layer, target=target, changes=changes, **address)
		self.revision = result['revision']
		return


class _Properties:
	def get_parameters(self):
		return self.parameters

	def get_property(self, name):
		return self.parameters[name]

	def set_property(self, name, value):
		self.set_properties(**{name:value})
		return

	def set_parameters(self, values):
		self.set_properties(**values)
		return


def fx_catalog():
	"""Return installed package schemas and discovery errors, without loading shaders."""
	return _object_call('fx.catalog')


class MotionBlur(_Properties):
	def __init__(self, layer):
		self._layer = layer
		return

	@property
	def read_only(self):
		return self._layer.read_only

	@property
	def parameters(self):
		return self._layer.get_property('motion_blur')

	@property
	def enabled(self):
		return self.parameters['enabled']

	def set_properties(self, **changes):
		if self.read_only:
			raise PermissionError('Referenced motion blur is read-only')
		params = self.parameters
		unknown = changes.keys() - params.keys()
		if unknown:
			raise ValueError(f'Unknown motion blur properties: {sorted(unknown)}')
		params.update(changes)
		self._layer.set_property('motion_blur', params)
		return


class Effect(_Properties):
	"""An assigned FX instance. Parameters are values, not an editable compositor graph."""
	def __init__(self, layer, data):
		self._layer = layer
		self._id = data['instance_id']
		self._package = data['package']
		return

	@property
	def id(self):
		return self._id

	@property
	def package(self):
		return self._package

	@property
	def read_only(self):
		return self._layer.read_only

	def _entry(self):
		for entry in self._layer.get_property('fx_stack'):
			if entry['instance_id'] == self.id and entry['package'] == self.package:
				return entry
		raise ReferenceError('FX instance no longer exists')

	@property
	def schema(self):
		return next((item for item in fx_catalog()['packages'] if item['package'] == self.package), None)

	@property
	def parameters(self):
		entry = self._entry()
		schema = self.schema
		values = {p['name']:p['default'] for p in schema['parameters']} if schema is not None else {}
		values.update(entry.get('parameters', {}))
		if self.package == 'anicraft.composecraft.graph':
			values = {'context':values.get('context', {})}
		return _copy.deepcopy(values)

	@property
	def enabled(self):
		return self._entry().get('enabled', True)

	def configure(self, *, enabled=None, parameters=None):
		if self.read_only:
			raise PermissionError('Referenced FX are read-only')
		self._entry()
		changes = {}
		if enabled is not None:
			if type(enabled) is not bool:
				raise TypeError('enabled must be bool')
			changes['enabled'] = enabled
		if parameters is not None:
			if not isinstance(parameters, dict):
				raise TypeError('parameters must be a dictionary')
			changes['parameters'] = parameters
		if changes:
			self._layer._write('effect', changes, fx=self.id, package=self.package)
		return

	@property
	def context(self):
		if self.package != 'anicraft.composecraft.graph':
			raise AttributeError('Context is available on ComposeCraft FX only')
		return self.get_property('context')

	def set_context(self, values):
		if self.package != 'anicraft.composecraft.graph':
			raise AttributeError('Context is available on ComposeCraft FX only')
		self.set_property('context', values)
		return

	def update_context(self, **fields):
		values = self.context
		values.update(fields)
		self.set_context(values)
		return

	def set_enabled(self, enabled):
		self.configure(enabled=enabled)
		return

	def get_parameter(self, name):
		return self.get_property(name)

	def set_parameter(self, name, value):
		self.set_property(name, value)
		return

	def set_properties(self, **changes):
		self.configure(parameters=changes)
		return


class Layer(_Snapshot, _Properties):
	def __init__(self, data, read_only=False, binding=None, scene=None):
		super().__init__(data)
		self._read_only = bool(read_only)
		self._binding = binding
		self._scene = scene
		return

	def _details(self, keys=False):
		if self._binding is None:
			return self._data
		return self._binding.read(self._scene, self.id, keys)

	@property
	def parameters(self):
		return _copy.deepcopy(self._details()['parameters'])

	@property
	def name(self):
		return self.parameters['name']

	@property
	def id(self):
		return self._data['parameters']['id']

	@property
	def kind(self):
		return self._data['parameters']['kind']

	@property
	def children(self):
		if self._binding is not None:
			self._details()  # validate before walking the saved tree
		return tuple(_layer(item, self.read_only, self._binding, self._scene) for item in self._data['children'])

	@property
	def read_only(self):
		return self._read_only

	def _write(self, target, changes, **address):
		if self.read_only or self._binding is None:
			raise PermissionError('Referenced or detached data are read-only')
		self._binding.write(self._scene, self.id, target, changes, **address)
		return

	def set_properties(self, **changes):
		self._write('layer', changes)
		return

	@property
	def motion_blur(self):
		return MotionBlur(self)

	@property
	def effects(self):
		return tuple(Effect(self, entry) for entry in self.get_property('fx_stack'))

	@property
	def fx(self):
		return self.effects

	def get_effect(self, instance_id):
		for effect in self.effects:
			if effect.id == instance_id:
				return effect
		raise KeyError(instance_id)

	@property
	def keyframes(self):
		return tuple(Keyframe(self, item) for item in self._details(True).get('keyframes', ()))

	def get_keyframes(self):
		return self.keyframes

	def keyframe_at(self, frame):
		if type(frame) is not int or frame < 0:
			raise ValueError('Frame must be a nonnegative zero-based integer')
		for key in self.keyframes:
			if key.start <= frame < key.start + key.duration:
				return key
		return None

	@property
	def objects(self):
		return tuple(obj for key in self.keyframes for obj in key.objects)

	def get_objects(self):
		return self.objects

	def objects_at(self, frame):
		key = self.keyframe_at(frame)
		return () if key is None else key.objects

	def iter_objects(self, recursive=True):
		for key in self.keyframes:
			yield from key.iter_objects(recursive=recursive)
		return


class LayerGroup(Layer):
	def __iter__(self):
		return iter(self.children)


def _layer(data, read_only=False, binding=None, scene=None):
	return (LayerGroup if data['group'] else Layer)(data, read_only, binding, scene)


class Keyframe(_Properties):
	def __init__(self, layer, data):
		self._layer = layer
		self._data = data
		self._start = data['start']
		return

	def _current(self):
		if self._layer._binding is None:
			return self._data
		return self._layer._binding.read(self._layer._scene, self._layer.id, start=self.start)

	@property
	def layer(self):
		return self._layer

	@property
	def start(self):
		return self._start

	@property
	def duration(self):
		return self.parameters['duration']

	@property
	def read_only(self):
		return self.layer.read_only

	@property
	def parameters(self):
		data = self._current()
		out = {k:v for k,v in data.items() if k != 'elements'}
		for name in ('motion','sound','script'):
			out.setdefault(name, None)
		out.setdefault('python_source', '')
		out.setdefault('hints', [])
		return _copy.deepcopy(out)

	@property
	def objects(self):
		return tuple(Object(self, {'id':item['id'], 'children':[]}, item) for item in self._current().get('elements', ()))

	def get_objects(self):
		return self.objects

	def iter_objects(self, recursive=True):
		for obj in self.objects:
			yield obj
			if recursive:
				yield from obj.iter_objects()
		return

	def set_properties(self, **changes):
		self.layer._write('keyframe', changes, start=self.start)
		return


def _kind(data):
	value = data['kind']
	if isinstance(value, str):
		return value, {}
	return next(iter(value.items()))


def _rgba_hex(value):
	if value is None:
		return None
	return '#' + ''.join(f'{max(0, min(255, int(float(value.get(k, 1.0))*255+0.5))):02x}' for k in ('r','g','b','a'))


class Object(_Properties):
	def __init__(self, keyframe, path, data):
		self._keyframe = keyframe
		self._path = _copy.deepcopy(path)
		self._data = data
		return

	def _current(self):
		if self.keyframe.layer._binding is None:
			return self._data
		layer = self.keyframe.layer
		return layer._binding.read(layer._scene, layer.id, start=self.keyframe.start, path=self._path)

	@property
	def id(self):
		return self._data['id']

	@property
	def puppet(self):
		context = _json.loads(_puppet_context())
		identity = context['identity']
		if getattr(self, '_puppet_identity', None) != identity:
			raise ReferenceError('Reacquire the single selected Puppet clip from anicraft.ui.selection')
		return Puppet(context)

	@property
	def keyframe(self):
		return self._keyframe

	@property
	def read_only(self):
		return self.keyframe.read_only

	@property
	def name(self):
		return self.parameters['name']

	@property
	def kind(self):
		return _kind(self._current())[0].lower()

	@property
	def parameters(self):
		data = self._current()
		kind, values = _kind(data)
		out = {k:v for k,v in data.items() if k != 'kind'}
		out['kind'] = kind.lower()
		out['kind_data'] = {k:v for k,v in values.items() if k != 'members'}
		out['alpha'] = data.get('color', {}).get('alpha', 1.0)
		if kind == 'Shape':
			fill = values.get('fill')
			stroke = values.get('stroke')
			out['fill_color'] = _rgba_hex(fill.get('Solid')) if isinstance(fill, dict) else None
			out['stroke_color'] = _rgba_hex(stroke['color']) if stroke else None
			out['stroke_width'] = stroke['width'] if stroke else None
		elif kind == 'Symbol':
			out.update({k:values.get(k) for k in ('symbol','loop_mode','first_frame','playback','pivot')})
		elif kind == 'Text':
			out['text'] = values['text']
		return _copy.deepcopy(out)

	@property
	def children(self):
		kind, values = _kind(self._current())
		if kind != 'Group':
			return ()
		out = []
		# Same back-to-front order as group_members; retain every authored key if present.
		for layer in reversed(values['members']['layers']):
			for key in layer['keyframes']:
				for item in key['elements']:
					path = _copy.deepcopy(self._path)
					path['children'].append({'layer':layer['id'], 'start':key['start'], 'id':item['id']})
					out.append(Object(self.keyframe, path, item))
		return tuple(out)

	def iter_objects(self, recursive=True):
		for item in self.children:
			yield item
			if recursive:
				yield from item.iter_objects()
		return

	def set_properties(self, **changes):
		self.keyframe.layer._write('object', changes, start=self.keyframe.start, path=self._path)
		return


class Scene(_Snapshot, _Properties):
	def __init__(self, data, reference=None, binding=None):
		super().__init__(data)
		self._reference = reference
		self._binding = binding
		return

	@property
	def parameters(self):
		if self._binding is None:
			return super().parameters
		return _object_call('scene.details', document=self._binding.document, revision=self._binding.revision, scene=self.index)

	@property
	def name(self):
		if not self.available:
			return self._data['name']
		return self.parameters['name']

	def set_properties(self, **changes):
		if self.read_only or self._binding is None:
			raise PermissionError('Referenced or detached scenes are read-only')
		self._binding.write(self.index, None, 'scene', changes)
		return

	def iter_layers(self, recursive=True):
		def visit(items):
			for layer in items:
				yield layer
				if recursive:
					yield from visit(layer.children)
			return
		yield from visit(self.timeline)
		return

	@property
	def index(self):
		return self._data['index']

	@property
	def available(self):
		return self._data['available']

	@property
	def read_only(self):
		return self._data['read_only']

	@property
	def reference(self):
		return self._reference

	@property
	def timeline(self):
		if not self.available:
			raise RuntimeError(self.reference.error if self.reference is not None else 'Scene is unavailable')
		return tuple(_layer(item, self.read_only, self._binding, self.index) for item in self._data['timeline'])

	def get_timeline(self):
		return self.timeline


class Reference(_Snapshot):
	@property
	def name(self):
		return self.namespace

	@property
	def namespace(self):
		return self._data['namespace']

	@property
	def kind(self):
		return self._data['kind']

	@property
	def path(self):
		return self._data['path']

	@property
	def enabled(self):
		return self._data['enabled']

	@property
	def available(self):
		return self._data['available']

	@property
	def error(self):
		return self._data.get('error')

	@property
	def scenes(self):
		return tuple(Scene(item, self) for item in self._data.get('scenes', ()))


class Document:
	def __init__(self, document_id):
		self._id = int(document_id)
		return

	@property
	def id(self):
		return self._id

	@property
	def parameters(self):
		return _object_call('document.info', document=self.id)

	def get_parameters(self):
		return self.parameters

	@property
	def name(self):
		return self.parameters['name']

	@property
	def path(self):
		return self.parameters['path']

	@property
	def dirty(self):
		return self.parameters['dirty']

	@property
	def active(self):
		return self.parameters['active']

	@property
	def scenes(self):
		data = _object_call('document.contents', document=self.id)
		refs = {(item['kind'], item['namespace']):Reference(item) for item in data['references']}
		binding = _Binding(self.id, data['revision'])
		return tuple(Scene(item, refs[(item['reference']['kind'], item['reference']['namespace'])], None) if item['reference'] is not None else Scene(item, binding=binding) for item in data['scenes'])

	@property
	def references(self):
		return tuple(Reference(item) for item in _object_call('document.contents', document=self.id)['references'])

	def save(self, path=None, *, overwrite=False):
		return _object_call('document.save', document=self.id, path=None if path is None else _os.fsdecode(path), overwrite=bool(overwrite))['saved']

	def save_as(self, path, *, overwrite=False):
		return self.save(path, overwrite=overwrite)

	def save_copy(self, path, *, overwrite=False):
		return _object_call('document.save_copy', document=self.id, path=_os.fsdecode(path), overwrite=bool(overwrite))['saved']

	def save_as_template(self, name, category='My Templates', *, overwrite=False):
		return Template(_object_call('document.save_as_template', document=self.id, name=name, category=category, overwrite=bool(overwrite)))

	def activate(self):
		_object_call('document.activate', document=self.id)
		return

	def close(self):
		# Deliberately does not discard dirty documents.
		_object_call('document.close', document=self.id)
		return

	def __eq__(self, other):
		return isinstance(other, Document) and self.id == other.id

	def __hash__(self):
		return hash(self.id)


class Documents:
	def __iter__(self):
		return iter(tuple(Document(item['id']) for item in _object_call('documents')))

	def __len__(self):
		return len(_object_call('documents'))

	def __getitem__(self, index):
		return tuple(self)[index]

	@property
	def active(self):
		id = _object_call('ui')['active_document']
		return None if id is None else Document(id)

	def get(self, document_id):
		doc = Document(document_id)
		doc.get_parameters()  # validate the live ID
		return doc

	def new(self, *, width=None, height=None, fps=None):
		params = {k:v for k,v in (('width',width),('height',height),('fps',fps)) if v is not None}
		return Document(_object_call('documents.new', **params)['id'])

	def open(self, path):
		return Document(_object_call('documents.open', path=_os.path.abspath(_os.fsdecode(path)))['id'])

	def new_from_template(self, template):
		if not isinstance(template, Template):
			raise TypeError('Expected an anicraft.Template object')
		params = {'template':template.id} if template.kind == 'builtin' else {'path':template.path}
		return Document(_object_call('documents.new_from_template', **params)['id'])


class Template(_Snapshot):
	@property
	def id(self):
		return self._data['id']

	@property
	def kind(self):
		return self._data['kind']

	@property
	def category(self):
		return self._data['category']

	@property
	def path(self):
		return self._data['path']

	@property
	def parameters(self):
		return _copy.deepcopy(self._data)

	def new_document(self):
		return m.documents.new_from_template(self)


class Templates:
	def __iter__(self):
		data = _object_call('templates')
		return iter(tuple(Template(item) for item in data['builtin'] + data['user']))

	def __len__(self):
		data = _object_call('templates')
		return len(data['builtin']) + len(data['user'])

	def __getitem__(self, index):
		return tuple(self)[index]

	def get(self, template_id):
		for template in self:
			if template.id == template_id:
				return template
		raise KeyError(template_id)


class Viewport:
	@property
	def parameters(self):
		return _object_call('ui')['viewport']

	def get_parameters(self):
		return self.parameters

	@property
	def zoom(self):
		return self.parameters['zoom']

	@property
	def pan(self):
		return tuple(self.parameters['pan'])


class Timeline:
	@property
	def parameters(self):
		return _object_call('ui')['timeline']

	def get_parameters(self):
		return self.parameters

	@property
	def frame(self):
		return self.parameters['frame']

	@property
	def frame_count(self):
		return self.parameters['frame_count']


class _MenuRegistry(Menu):
	# The existing Menu class is preserved for handles returned by old add_menu().
	def __init__(self):
		self.path = []
		return

	def add_menu(self, path, **options):
		parts = _path(path)
		for count in range(1, len(parts)):
			_register_menu(parts[:count], str(options.get('before', 'Help')))
		return add_menu(parts, **options)

	def add(self, path, callback, **options):
		parts = _path(path)
		if len(parts) < 2:
			raise ValueError('A menu item needs a menu path and a label')
		return self.add_menu(parts[:-1]).add_item(parts[-1], callback, **options)

	def add_separator(self, path, label='__separator__'):
		parts = _path(path)
		self.add_menu(parts)
		_add_item(parts, str(label), lambda: None, _json.dumps({'separator':True}))
		return

	def remove(self, path):
		parts = _path(path)
		if len(parts) < 2:
			raise ValueError('Use remove_menu for a menu path')
		return _edit_menu('remove_item', parts[:-1], parts[-1], False)

	def remove_menu(self, path):
		return _edit_menu('remove_menu', _path(path), '', False)

	def set_enabled(self, path, enabled):
		parts = _path(path)
		if len(parts) < 2:
			raise ValueError('A menu item needs a menu path and a label')
		return _edit_menu('enabled', parts[:-1], parts[-1], bool(enabled))

	def get_menus(self):
		return tuple(get_menus())

	def find(self, path):
		return find_menu(path)


class UI:
	def __init__(self):
		self.viewport = Viewport()
		self.timeline = Timeline()
		self.menu = _MenuRegistry()
		return

	@property
	def active_document(self):
		return m.documents.active

	@property
	def selection(self):
		"""Selected authored objects in selection order; empty tuple when none."""
		out = []
		bindings = {}
		for row in _object_call('ui.selection'):
			binding = None
			if row['live']:
				identity = (row['document'], row['revision'])
				if identity not in bindings:
					bindings[identity] = _Binding(*identity)
				binding = bindings[identity]
			layer = _layer(row['layer'], not row['live'], binding, row['scene'])
			key = Keyframe(layer, row['key'])
			item = row['element']
			out.append(Object(key, {'id':item['id'], 'children':[]}, item))
		if len(out) == 1:
			try:
				context = _json.loads(_puppet_context())
				if context['identity']['id'] == out[0].id:
					out[0]._puppet_identity = context['identity']
			except RuntimeError:
				pass
		return tuple(out)

	def activate_document(self, document):
		if not isinstance(document, Document):
			raise TypeError('Expected an anicraft.Document object')
		document.activate()
		return


for _type in (Documents, Document, Templates, Template, Reference, Scene, Layer, LayerGroup, Keyframe, Object, UI, Viewport, Timeline, MotionBlur, Effect):
	_type.__module__ = 'anicraft'
	setattr(m, _type.__name__, _type)
m.documents = Documents()
m.templates = Templates()
m.ui = UI()
m.object_api_version = '1.0'

m.lower_api_version = '1.0'

m.fx_catalog = fx_catalog
m.effects_api_version = "1.0"


# Frame modules are lazy: only explicitly approved interactive callbacks load them.
from _anicraft import _puppet_context, _puppet_set_values
import builtins as _puppet_builtins
from collections import OrderedDict as _PuppetCache

_puppet_modules = _PuppetCache()
_puppet_module_serial = 0


class Puppet:
	"""A live handle to the selected instance and its current phase, not the Library definition."""
	def __init__(self, context):
		self._identity = _copy.deepcopy(context['identity'])
		self.module = None
		return

	def _current(self):
		context = _json.loads(_puppet_context())
		if context['identity'] != self._identity:
			raise ReferenceError('Puppet is no longer the selected instance and phase')
		return context

	@property
	def id(self):
		return self._identity['id']

	@property
	def symbol_id(self):
		return self._identity['symbol']

	@property
	def document(self):
		return Document(self._identity['document'])

	@property
	def name(self):
		return self._current()['name']

	@property
	def phase(self):
		return self._identity['phase']

	@property
	def phase_frame(self):
		return self._identity['phase_frame']

	@property
	def frame(self):
		return self._current()['host_frame']

	@property
	def controls(self):
		return self._current()['controls']

	@property
	def channels(self):
		return PuppetChannels(self)

	@property
	def clips(self):
		return PuppetClips(self)

	def get_value(self, control):
		for row in self.controls:
			if row['control'] == control:
				return _puppet_decode(row, row['value'])
		raise KeyError(control)

	def set_values(self, values):
		rows = self.controls
		encoded = [dict(item, value=_puppet_encode(next((r for r in rows if r['control'] == item['control']), {}), item['value'])) for item in values]
		_puppet_set_values(_json.dumps(self._identity), _json.dumps(encoded, allow_nan=False))
		return

	def set_value(self, control, value):
		self.set_values([{'control':control, 'value':value}])
		return


class PuppetClip:
	def __init__(self, puppet, row):
		self._puppet = puppet
		self._control = row['control']
		return

	def _current(self):
		for row in self._puppet._current()['clips']:
			if row['control'] == self._control:
				return row
		raise ReferenceError('Child MovieClip unavailable')

	@property
	def name(self):
		return self._current()['name']

	@property
	def frame(self):
		return self._current()['frame']

	@frame.setter
	def frame(self, value):
		if isinstance(value, bool) or not isinstance(value, (int, float)) or not 0 <= value < self._current()['frames']:
			raise ValueError('Child frame out of range')
		self._puppet.set_value(self._control, int(value))
		return

	@property
	def phase(self):
		row = self._current()
		return next((p['name'] for p in row['phases'] if p['frame'] == row['frame']), None)

	@phase.setter
	def phase(self, name):
		matches = [p['frame'] for p in self._current()['phases'] if p['name'] == name]
		if len(matches) != 1:
			raise KeyError(name)
		self.frame = matches[0]
		return


class PuppetClips(tuple):
	def __new__(cls, puppet):
		return super().__new__(cls, (PuppetClip(puppet, row) for row in puppet._current()['clips']))

	def __getitem__(self, key):
		if isinstance(key, str):
			matches = [clip for clip in self if clip.name == key]
			if len(matches) != 1:
				raise KeyError(key)
			return matches[0]
		return super().__getitem__(key)


def _puppet_decode(row, value):
	if row.get('channel_type') == 'enum':
		return dict(row.get('choices', ())).get(value)
	if row.get('channel_type') == 'bool':
		return bool(value)
	return value


def _puppet_encode(row, value):
	if value is None:
		return None
	if row.get('channel_type') == 'enum':
		for code, text in row.get('choices', ()):
			if isinstance(value, str) and value == text:
				return code
		raise ValueError('Unknown enum value')
	if row.get('channel_type') == 'bool':
		if not isinstance(value, bool):
			raise TypeError('Expected bool')
		return int(value)
	return value


class PuppetChannel:
	def __init__(self, puppet, row):
		self._puppet = puppet
		self._control = _copy.deepcopy(row['control'])
		return

	def _row(self):
		for row in self._puppet.controls:
			if row['control'] == self._control:
				return row
		raise ReferenceError('Puppet channel is no longer exposed')

	@property
	def id(self):
		return _json.dumps(self._control, sort_keys=True, separators=(',', ':'))

	@property
	def address(self):
		return self._row()['address']

	@property
	def name(self):
		return self._row()['property']

	@property
	def target(self):
		return self._row()['name']

	@property
	def type(self):
		return self._row().get('channel_type', 'number')

	@property
	def default(self):
		return _puppet_decode(self._row(), self._row()['default'])

	@property
	def choices(self):
		return dict(self._row().get('choices', ()))

	@property
	def values(self):
		return tuple(text for _, text in self._row().get('choices', ())) if self.type == 'enum' else ()

	@property
	def animated(self):
		return self._row()['animated']

	@property
	def value(self):
		return _puppet_decode(self._row(), self._row()['value'])

	@value.setter
	def value(self, value):
		self._puppet.set_value(self._control, value)
		return


class PuppetColorChannel:
	def __init__(self, components):
		self._components = tuple(components)
		return

	@property
	def address(self):
		return self._components[0].address.rsplit('.', 1)[0]

	@property
	def type(self):
		return 'color'

	@property
	def default(self):
		return tuple(c.default for c in self._components)

	@property
	def value(self):
		return tuple(c.value for c in self._components)

	@value.setter
	def value(self, value):
		values = [None] * 4 if value is None else list(value)
		if len(values) != 4:
			raise ValueError('Expected RGBA')
		self._components[0]._puppet.set_values([{'control': c._control, 'value': v} for c, v in zip(self._components, values)])
		return


class PuppetChannels(tuple):
	def __new__(cls, puppet):
		return super().__new__(cls, (PuppetChannel(puppet, row) for row in puppet.controls))

	def __getitem__(self, key):
		if not isinstance(key, str):
			return super().__getitem__(key)
		try:
			control = _json.loads(key) if key.lstrip().startswith('{') else None
		except ValueError:
			control = None
		matches = [c for c in self if control == c._control or key in (c.id, c.address, c._row().get("legacy_address"), c.name, c.target + ' / ' + c.name)]
		if not matches and key.startswith("#"):
			components = [c for c in self if c.type == "color_component" and c.address.rsplit(".", 1)[0] == key]
			if len(components) == 4:
				return PuppetColorChannel(components)
		if len(matches) != 1:
			raise KeyError(key if not matches else 'Ambiguous Puppet channel: ' + key)
		return matches[0]


def _discard_puppet_module(module):
	if _sys.modules.get(module.__name__) is module:
		_sys.modules.pop(module.__name__, None)
	return


def _puppet_callback(name, approved_source):
	global _puppet_module_serial
	if not isinstance(name, str) or not name.isidentifier():
		raise ValueError('Puppet callback requires a function name')
	context = _json.loads(_puppet_context())
	source = context['source']
	if source != approved_source:
		raise RuntimeError('Frame module source changed; approve the new code first')
	key = _json.dumps(context['identity'], sort_keys=True)
	cached = _puppet_modules.get(key)
	if cached is not None and cached[0] != source:
		_discard_puppet_module(cached[2])
		del _puppet_modules[key]
		cached = None
	if cached is None:
		_puppet_module_serial += 1
		module_name = f'_anicraft_puppet_frame_{_puppet_module_serial}'
		module = _types.ModuleType(module_name)
		module.__file__ = f'<Puppet {context["identity"]["symbol"]} phase {context["identity"]["phase"]}>'
		puppet = Puppet(context)
		puppet.module = module
		module.puppet = puppet
		module.anicraft = m
		_sys.modules[module_name] = module
		try:
			exec(compile(source, module.__file__, 'exec'), module.__dict__)
		except BaseException:
			_discard_puppet_module(module)
			raise
		_puppet_modules[key] = (source, puppet, module)
		while len(_puppet_modules) > 64:
			_, (_, _, expired) = _puppet_modules.popitem(last=False)
			_discard_puppet_module(expired)
	else:
		_, puppet, module = cached
		_puppet_modules.move_to_end(key)
	# A module initializer may have changed the active document/selection/phase.
	if puppet._current()['source'] != approved_source:
		raise RuntimeError('Puppet phase module changed during initialization')
	missing = object()
	callback = getattr(_puppet_builtins, name, missing)
	if callback is missing:
		callback = getattr(module, name, missing)
	if callback is missing:
		raise AttributeError(f'Puppet function {name!r} was not found in builtins or frame module')
	if not callable(callback):
		raise TypeError(f'Puppet function {name!r} is not callable')
	return puppet, callback


def _call_puppet(name, approved_source):
	puppet, callback = _puppet_callback(name, approved_source)
	callback(puppet)
	return


class PuppetParameter:
	"""A live property descriptor. Components use the native Puppet control units."""
	def __init__(self, puppet, descriptor):
		self._puppet = puppet
		self._descriptor = _copy.deepcopy(descriptor)
		return

	@property
	def name(self):
		return self._descriptor['name']

	@property
	def address(self):
		return self._descriptor['address']

	@property
	def type(self):
		return self._descriptor['type']

	@property
	def controls(self):
		return _copy.deepcopy(self._descriptor['controls'])

	@property
	def value(self):
		if not self.controls:
			return _copy.deepcopy(self._descriptor.get("value"))
		values = [self._puppet.get_value(control) for control in self.controls]
		return values[0] if len(values) == 1 else values


def _validate_puppet_change(source, expected_json, events_json):
	"""Validate a proposed GUI edit before the engine writes it; not called by set_values."""
	expected = _json.loads(expected_json)
	events = _json.loads(events_json)
	def ensure_current():
		current = _json.loads(_puppet_context())
		if any(current[k] != expected[k] for k in ('identity', 'host_frame', 'source', 'phase_description', 'symbol_description', 'child_target')):
			raise RuntimeError('Puppet context changed during validation')
		# A callback may edit other properties deliberately, but must not replace a pending input.
		for control in expected['pending_controls']:
			before = next((row for row in expected['controls'] if row['control'] == control), None)
			after = next((row for row in current['controls'] if row['control'] == control), None)
			if before != after:
				raise RuntimeError('Pending Puppet property changed during validation')
		return
	for event in events:
		ensure_current()
		puppet, callback = _puppet_callback(event['callback'], source)
		ensure_current()
		parameter = PuppetParameter(puppet, event['parameter'])
		result = callback(puppet, parameter, [event['old'], event['new']])
		if result is False:
			return False
		if result is not None and result is not True:
			raise TypeError('python:onChange must return False, True or None')
		ensure_current()
	return True


PuppetParameter.__module__ = 'anicraft'
m.PuppetParameter = PuppetParameter
m._validate_puppet_change = _validate_puppet_change
Puppet.__module__ = 'anicraft'
m.Puppet = Puppet
m._call_puppet = _call_puppet

for _type in (PuppetChannel, PuppetChannels, PuppetClip, PuppetClips):
	_type.__module__ = "anicraft"
	setattr(m, _type.__name__, _type)
