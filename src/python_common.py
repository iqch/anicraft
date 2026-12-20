def execute(command, params=None):
	return _json.loads(_execute(command, _json.dumps(params if params is not None else {}, allow_nan=False)))

async def execute_async(command, params=None):
	return execute(command, params)

def get_metadata():
	return _json.loads(_metadata(None))

def set_metadata(value):
	return _json.loads(_metadata(_json.dumps(value, allow_nan=False)))

def update_metadata(values):
	data = get_metadata()
	if not isinstance(data, dict) or not isinstance(values, dict):
		raise TypeError('Metadata update requires dictionaries')
	data.update(values)
	return set_metadata(data)

def run_steps(name, steps, reset=False):
	steps = list(steps)
	labels = [label for label, callback in steps]
	if len(set(labels)) != len(labels):
		raise ValueError('Step names must be unique')
	data = get_metadata()
	checkpoints = data.setdefault('_scriptCheckpoints', {})
	state = checkpoints.get(name, {}) if not reset else {}
	if state and state.get('steps') != labels:
		raise ValueError('Step list changed; use reset=True')
	state = {'steps': labels, 'completed': state.get('completed', 0), 'status': 'running'}
	checkpoints[name] = state
	set_metadata(data)
	for index in range(state['completed'], len(steps)):
		try:
			steps[index][1]()
		except Exception as error:
			data = get_metadata()
			state.update(status='failed', error=str(error))
			data.setdefault('_scriptCheckpoints', {})[name] = state
			set_metadata(data)
			raise
		state.update(completed=index+1, status='running')
		data = get_metadata()
		data.setdefault('_scriptCheckpoints', {})[name] = state
		set_metadata(data)
	state['status'] = 'completed'
	data = get_metadata()
	data.setdefault('_scriptCheckpoints', {})[name] = state
	set_metadata(data)
	return state

