import json as _json
import json
import copy as _copy
import types
import builtins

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


class Puppet:
	def __init__(self, context):
		self.context = context
		self.name, self.phase, self.phase_frame = context['name'], context['phase'], context['phase_frame']
		self.changes = []
		return
	def _current(self):
		return self.context
	@property
	def controls(self):
		return self.context['controls']
	@property
	def channels(self):
		return PuppetChannels(self)
	@property
	def clips(self):
		return PuppetClips(self)
	def get_value(self, control):
		return next(_puppet_decode(r, r['value']) for r in self.controls if r['control'] == control)
	def set_value(self, control, value):
		for rows, field in ((self.controls, 'value'), (self.context['clips'], 'frame')):
			for row in rows:
				if row['control'] == control:
					value = _puppet_encode(row, value)
					if value is None:
						value = row.get('default', 0)
					row[field] = value
					self.changes.append({'control': control, 'value': value})
					return
		raise KeyError(control)
	def set_values(self, values):
		for item in values:
			self.set_value(item['control'], item['value'])
		return

def evaluate(source, context, events):
	puppet = Puppet(json.loads(context))
	module = types.ModuleType('puppet_evaluation')
	puppet.module = module
	module.puppet = puppet
	exec(compile(source, '<puppet evaluation>', 'exec'), module.__dict__)
	issues = []
	for event in json.loads(events):
		start = len(puppet.changes)
		try:
			parameter = PuppetParameter(puppet, event['parameter'])
			callback = getattr(builtins, event['callback'], None) or getattr(module, event['callback'])
			result = callback(puppet, parameter, [event['old'], event['value']])
			if result is False:
				raise ValueError('returned False')
			if result is not None and result is not True:
				raise TypeError('python:onChange must return False, True or None')
			json.dumps(puppet.changes[start:], allow_nan=False)
		except Exception as exc:
			issues.append(f"{event['callback']}: {type(exc).__name__}: {exc}")
			# Restore the last accepted values, including writes to child clips.
			accepted = puppet.changes[:start]
			puppet.context = json.loads(context)
			puppet.changes = []
			puppet.set_values(accepted)
	return json.dumps(dict(changes=puppet.changes, issues=issues), allow_nan=False)
