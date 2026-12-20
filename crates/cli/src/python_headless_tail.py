for _name in ('execute', 'execute_async', 'get_metadata', 'set_metadata', 'update_metadata', 'run_steps'):
	setattr(m, _name, globals()[_name])
