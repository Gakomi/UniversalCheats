# UniversalCheats bridge for Godot 3 and 4, loaded as a temporary autoload.
#
# Lines ending in "#3" or "#4" exist in that major version only. The trainer
# removes the others and fills in the session token (src/bridges/godot.rs).
# Everything runs on the main thread in small slices, so nothing here blocks.
extends Node

const TOKEN = "@TOKEN@"
const PORT = 18492
const SECOND = 1000000
# Seconds to look for the trainer, at first and after a disconnect.
const PATIENCE = @PATIENCE@
const REJOIN = @REJOIN@
# Longest time spent on listing, searching or encoding per frame.
const BUDGET = 2500
const MAX_FIELDS = 4096
# Values listed per script variable, so that a large table leaves room for others.
const MAX_LISTED = 512
# A variable and up to four levels inside it.
const MAX_DEPTH = 5
# Collections which contain themselves many times must not keep a search busy.
const MAX_VISITED = 20000000
const MAX_FOUND = 50000
# Without a number to look for, every value is kept.
const MAX_UNKNOWN = 200000
const SHOWN = 500
const MAX_TEXT = 256
# Indexed by typeof(). The first types have the same numbers in both versions.
const KINDS = ["", "Bool", "Long", "Double", "String"]
# Packed arrays are copied when read. Raw bytes are left out.
const PACKED = [TYPE_INT_ARRAY, TYPE_REAL_ARRAY, TYPE_STRING_ARRAY] #3
const PACKED = [TYPE_PACKED_INT32_ARRAY, TYPE_PACKED_INT64_ARRAY, TYPE_PACKED_FLOAT32_ARRAY, TYPE_PACKED_FLOAT64_ARRAY, TYPE_PACKED_STRING_ARRAY] #4

var peer = null
var greeted = false
# The trainer answered on this connection, so the token is right.
var trusted = false
var retry_at = 0
var give_up_at = 0
var line = PoolByteArray() #3
var outgoing = PoolByteArray() #3
var line = PackedByteArray() #4
var outgoing = PackedByteArray() #4
var sent = 0

# A slot is [instance ID of a node, path]. The path begins with a script
# variable, followed by dictionary keys, list indexes and object properties.
# It is followed again on every use, because the game may free or replace
# anything on the way. "_describe" adds the row ID and the name to a slot.
var layouts = {}
var globals = []
var fields = []
var undo_scan = null
var found = []
# The value each result had at the last scan.
var previous = []
# Pinned values by path, such as Global.stats["vit"]. Instance IDs change with
# every start, so they are found by the name of the node or its script. " [2]"
# at the end means the second node which fits.
var tracks = {}
var binder = null
var next_bind = 0
var locks = {}
var view = ""
var filter = ""
var message = ""
var walk = null
var stale = false
var next_globals = 0
var scene = 0
var quiet_until = 0
var snapshot = null
var next_snapshot = 0
var original_scale = null
var applied_scale = null
var speed = null


func _ready():
	pause_mode = PAUSE_MODE_PROCESS #3
	process_mode = PROCESS_MODE_ALWAYS #4
	# Run after the game's own nodes, so that locks have the last word.
	process_priority = 1000000
	give_up_at = _now() + PATIENCE * SECOND


func _exit_tree():
	_release()


func _now():
	return OS.get_ticks_usec() #3
	return Time.get_ticks_usec() #4


func _process(_delta):
	var now = _now()
	if not _link(now):
		return
	_receive()
	_hold()
	if speed != null and Engine.time_scale != speed:
		Engine.time_scale = speed
	var current = get_tree().current_scene
	var id = 0 if current == null else current.get_instance_id()
	if id != scene:
		# Leave a new scene alone while it is being set up.
		scene = id
		quiet_until = now + SECOND
		stale = true
	var deadline = _now() + BUDGET
	if walk == null and view == "field" and stale and now >= quiet_until:
		stale = false
		_start_walk("field", null)
	elif walk == null and (view == "" or view == "global") and (stale or now >= next_globals):
		# Many games fill their collections later, such as when loading a save.
		stale = false
		next_globals = now + 3 * SECOND
		_start_walk("global", null)
	while walk != null and _now() < deadline:
		_step_walk()
	if binder == null and now >= next_bind and now >= quiet_until:
		next_bind = now + 3 * SECOND
		_start_binder()
	while binder != null and _now() < deadline:
		_step_binder()
	if snapshot == null and now >= next_snapshot and sent >= outgoing.size():
		_start_snapshot(now)
	while snapshot != null and _now() < deadline:
		_step_snapshot()
	_send()


# --- Connection ---------------------------------------------------------------

func _link(now):
	if peer == null:
		if now >= give_up_at:
			queue_free()
		elif now >= retry_at:
			retry_at = now + SECOND
			greeted = false
			peer = StreamPeerTCP.new()
			if peer.connect_to_host("127.0.0.1", PORT) != OK:
				peer = null
		return false
	peer.poll() #4
	var status = peer.get_status()
	if status == StreamPeerTCP.STATUS_CONNECTED:
		if not greeted:
			greeted = true
			_queue(TOKEN)
			scene = 0
			next_globals = 0
			next_snapshot = 0
		return true
	if status != StreamPeerTCP.STATUS_CONNECTING:
		peer = null
		_release()
		if trusted:
			# Disconnected by the user, or a short interruption.
			trusted = false
			give_up_at = now + REJOIN * SECOND
	return false


# Undo the time scale and drop everything that belongs to a connection.
func _release():
	if speed != null:
		Engine.time_scale = 1.0
		speed = null
	elif original_scale != null and Engine.time_scale == applied_scale:
		Engine.time_scale = original_scale
	original_scale = null
	line.resize(0)
	outgoing.resize(0)
	sent = 0
	globals = []
	fields = []
	undo_scan = null
	found = []
	previous = []
	tracks = {}
	binder = null
	next_bind = 0
	locks = {}
	view = ""
	filter = ""
	message = ""
	walk = null
	snapshot = null


func _queue(text):
	outgoing.append_array((text + "\n").to_utf8()) #3
	outgoing.append_array((text + "\n").to_utf8_buffer()) #4


func _send():
	if sent >= outgoing.size():
		return
	var end = int(min(sent + 262144, outgoing.size()))
	var result = peer.put_partial_data(outgoing.subarray(sent, end - 1)) #3
	var result = peer.put_partial_data(outgoing.slice(sent, end)) #4
	if result[0] == OK:
		sent += result[1]
	if sent >= outgoing.size():
		outgoing.resize(0)
		sent = 0


func _receive():
	var count = int(min(peer.get_available_bytes(), 16384))
	if count <= 0:
		return
	var result = peer.get_partial_data(count)
	if result[0] != OK:
		return
	for byte in result[1]:
		if byte == 10:
			trusted = true
			_command(line.get_string_from_utf8())
			line.resize(0)
			next_snapshot = 0
		elif line.size() < 65536:
			line.append(byte)


# --- Commands -----------------------------------------------------------------

func _command(text):
	var cmd = parse_json(text) #3
	var cmd = JSON.parse_string(text) #4
	if typeof(cmd) != TYPE_DICTIONARY:
		return
	if cmd.get("cmd") == "set_speed":
		var factor = float(cmd.get("speed", 0))
		if factor >= 0.25 and factor <= 10:
			message = ""
			next_snapshot = 0
			original_scale = null
			Engine.time_scale = factor
			speed = null if factor == 1.0 else factor
		return
	if cmd.get("type") != "unity":
		return
	var id = str(cmd.get("id", ""))
	var value = str(cmd.get("value", ""))
	var action = str(cmd.get("action", ""))
	if action == "view":
		view = id
		stale = true
		return
	if action == "track":
		_track(id)
		if value != "" and tracks.has(id):
			# Pinned from a list: this very node, until it is gone.
			tracks[id].slot = _slot(value)
		return
	if action == "untrack":
		tracks.erase(id)
		return
	if cmd.has("op"):
		var key = action + "\n" + id
		if cmd.get("op") == "lock":
			_lock(key, action, id, _parse(cmd.get("kind"), value))
		else:
			locks.erase(key)
		return
	message = ""
	if action == "scan":
		stale = true
	elif action == "class":
		filter = id.strip_edges()
		stale = true
	elif action == "find":
		undo_scan = null
		found = []
		previous = []
		_start_walk("match", _goal("any" if value == "" else "exact", value))
	elif action == "filter":
		if walk != null and walk.goal != null:
			message = "The previous scan is still running"
			return
		_start_walk("match", _goal(str(cmd.get("kind")), value))
		walk.kept = found
	elif action == "back":
		if undo_scan != null and (walk == null or walk.goal == null):
			found = undo_scan[0]
			previous = undo_scan[1]
			undo_scan = null
	elif action == "clear":
		undo_scan = null
		found = []
		previous = []
		if walk != null and walk.goal != null:
			walk = null
	elif action == "scale":
		speed = null
		_set_scale(_parse("Double", value))
	elif action == "path":
		_write(tracks[id].slot if tracks.has(id) else null, _parse(cmd.get("kind"), value))
	else:
		_write(_slot(id), _parse(cmd.get("kind"), value))


func _parse(kind, text):
	if kind == "Long":
		return int(text)
	if kind == "Double" or kind == "Float":
		return float(text)
	if kind == "Bool":
		return text.to_lower() == "true"
	return text


func _set_scale(value):
	if value < 0.05 or value > 10:
		message = "Expected 0.05-10"
		return
	if original_scale == null:
		original_scale = Engine.time_scale
	Engine.time_scale = value
	applied_scale = Engine.time_scale


func _lock(key, group, id, value):
	# "stored" is what the game kept of our value, in case it limits it.
	locks[key] = {"group": group, "id": id, "value": value, "stored": value,
		"slot": null if group == "scale" or group == "path" else _slot(id)}
	# A saved lock can come before its node exists.
	if group == "path" and not tracks.has(id):
		_track(id)


func _hold():
	for item in locks.values():
		if item.group == "scale":
			if Engine.time_scale != item.value:
				_set_scale(item.value)
			continue
		var slot = item.slot
		if item.group == "path":
			slot = tracks[item.id].slot if tracks.has(item.id) else null
		var current = _read(slot)
		if typeof(current) != typeof(item.value) or current == item.value or current == item.stored:
			continue
		_assign(slot, item.value)
		item.stored = _read(slot)


# --- Values -------------------------------------------------------------------

# JSON keeps neither integers nor StringNames, so each key names its type.
func _slot(id):
	var split = id.find(":")
	var keys = parse_json(id.substr(split + 1, id.length())) #3
	var keys = JSON.parse_string(id.substr(split + 1, id.length())) #4
	var path = []
	if typeof(keys) == TYPE_ARRAY:
		for key in keys:
			var type = str(key).left(1)
			var rest = str(key).substr(1, str(key).length())
			if type == "i":
				path.append(int(rest))
			elif type == "o":
				path.append(instance_from_id(int(rest)))
			elif type == "n": #4
				path.append(StringName(rest)) #4
			else:
				path.append(rest)
	return [int(id.substr(0, split)), path]


# Adds the row ID and the name, such as party[0].stats["vit"].
func _describe(slot):
	var keys = []
	var name = ""
	var holder = _node(slot[0])
	for key in slot[1]:
		name += _suffix(holder, key)
		holder = _child(holder, key)
		if typeof(key) == TYPE_INT:
			keys.append("i%d" % key)
		elif typeof(key) == TYPE_OBJECT:
			keys.append("o%d" % key.get_instance_id())
		elif typeof(key) == TYPE_STRING_NAME: #4
			keys.append("n" + str(key)) #4
		else:
			keys.append("s" + key)
	var path = JSON.print(keys) #3
	var path = JSON.stringify(keys) #4
	slot.append("%d:%s" % [slot[0], path])
	slot.append(name.substr(1, name.length()))


func _suffix(holder, key):
	if typeof(holder) == TYPE_OBJECT:
		return "." + str(key)
	if typeof(key) == TYPE_INT:
		return "[" + str(key) + "]"
	if typeof(key) == TYPE_OBJECT:
		return "[" + _class_of(key) + "]"
	return "[\"" + str(key) + "\"]"


# Dictionary keys that can be sent to the trainer and found again.
func _usable(key):
	if typeof(key) == TYPE_OBJECT:
		return key is Reference #3
		return key is RefCounted #4
	if typeof(key) == TYPE_STRING_NAME: #4
		return _printable(str(key)) #4
	return typeof(key) == TYPE_INT or typeof(key) == TYPE_STRING and _printable(key)


# Names of the script variables which can hold a number, flag, text or further
# values. Untyped variables are included, so check the type of each value.
func _layout(object):
	var script = object.get_script()
	if script == null:
		return []
	var key = script.get_instance_id()
	if not layouts.has(key):
		var names = []
		for property in object.get_property_list():
			if property.usage & PROPERTY_USAGE_SCRIPT_VARIABLE and (property.type <= TYPE_STRING \
					or property.type == TYPE_OBJECT or _is_collection(property.type)):
				names.append(property.name)
		layouts[key] = names
	return layouts[key]


func _is_collection(type):
	return type == TYPE_DICTIONARY or type == TYPE_ARRAY or PACKED.has(type)


func _node(id):
	var object = instance_from_id(id)
	if object is Node and not object.is_queued_for_deletion():
		return object
	return null


# Null if there is no such value.
func _child(holder, key):
	var type = typeof(holder)
	if type == TYPE_OBJECT:
		return holder.get(key) if is_instance_valid(holder) and typeof(key) == TYPE_STRING else null
	if type == TYPE_DICTIONARY:
		return holder.get(key)
	if type == TYPE_ARRAY or PACKED.has(type):
		return holder[key] if typeof(key) == TYPE_INT and key < holder.size() else null
	return null


# Null unless the value is a scalar.
func _read(slot):
	if slot == null:
		return null
	var value = _node(slot[0])
	if value == null:
		return null
	for key in slot[1]:
		value = _child(value, key)
	return value if typeof(value) > 0 and typeof(value) < KINDS.size() else null


# Only for slots that "_read" has just found.
func _assign(slot, value):
	var path = slot[1]
	var last = path.size() - 1
	var holders = [_node(slot[0])]
	for i in range(last):
		holders.append(_child(holders[i], path[i]))
	var holder = holders[last]
	if not PACKED.has(typeof(holder)):
		_put(holder, path[last], value)
		return
	holder[path[last]] = value
	_put(holders[last - 1], path[last - 1], holder)


func _put(holder, key, value):
	if typeof(holder) == TYPE_OBJECT:
		holder.set(key, value)
	elif not holder.is_read_only(): #4
	else: #3
		holder[key] = value


func _write(slot, value):
	var before = _read(slot)
	if before == null or typeof(before) != typeof(value) or not _layout(_node(slot[0])).has(slot[1][0]):
		message = "This value disappeared or changed type. Scan again."
		return
	_assign(slot, value)
	var after = _read(slot)
	if before != value and typeof(after) == typeof(before) and after == before:
		message = "The game did not accept this value. It may be read-only."


func _class_of(object):
	var script = object.get_script()
	# A script inside a scene file has a path such as res://main.tscn::1.
	if script != null and script.resource_path != "" and script.resource_path.find("::") < 0:
		return script.resource_path.get_file().get_basename()
	return object.get_class()


# --- Listing and searching ----------------------------------------------------

# What a scan keeps. A number matches what a game displays: 100 finds 99.6 and
# 25.5 finds 25.52.
func _goal(mode, text):
	var dot = text.find(".")
	var digits = 0 if dot < 0 else text.length() - dot - 1
	var number = float(text)
	var whole = null
	if dot < 0 and text.findn("e") < 0:
		whole = int(text)
	elif number == floor(number):
		whole = int(number)
	return {"mode": mode, "number": number, "whole": whole, "tolerance": 0.5 * pow(10, -digits)}


# "last" is the value at the last scan. Only numbers and flags are searched.
func _hits(goal, value, last):
	var type = typeof(value)
	if type < 1 or type > 3 or value != value:
		return false
	if goal.mode == "any":
		return true
	if goal.mode == "exact":
		if type == 2:
			return goal.whole != null and value == goal.whole
		return type == 3 and abs(value - goal.number) <= goal.tolerance
	if typeof(last) != type:
		return false
	if goal.mode == "increased":
		return float(value) > float(last) if type == 1 else value > last
	if goal.mode == "decreased":
		return float(value) < float(last) if type == 1 else value < last
	return (value == last) == (goal.mode == "unchanged")


# Without a goal, list the values that match the filter.
func _start_walk(kind, goal):
	# "queue" has the collections and objects still to visit, "holder" the
	# current one. "seen" has the objects, which may refer to each other.
	walk = {"kind": kind, "goal": goal, "nodes": [], "kept": null, "at": 0, "out": [], "values": [],
		"queue": [], "next": 0, "current": null, "keys": null, "count": 0, "visited": 0, "seen": {}}
	for node in get_tree().root.get_children():
		if node == self:
			continue
		if kind != "global":
			walk.nodes.append(node.get_instance_id())
		elif ProjectSettings.has_setting("autoload/" + str(node.name)):
			_enqueue_node(node)
	# Taken from the end: begin with the current scene.
	if walk.nodes.has(scene):
		walk.nodes.erase(scene)
		walk.nodes.append(scene)


func _step_walk():
	if walk.kept != null:
		if walk.at < walk.kept.size():
			var slot = walk.kept[walk.at]
			var now = _read(slot)
			if _hits(walk.goal, now, previous[walk.at]):
				walk.out.append(slot)
				walk.values.append(now)
			walk.at += 1
			return
	elif walk.current != null:
		_visit()
		return
	elif walk.next < walk.queue.size():
		# Breadth first lists the plain variables before the contents of tables.
		# Searches begin with the newest entry to keep the queue short.
		if walk.goal == null:
			_enter(walk.queue[walk.next])
			walk.next += 1
		else:
			_enter(walk.queue.pop_back())
		return
	elif walk.nodes.size() > 0:
		walk.queue = []
		walk.next = 0
		var node = _node(walk.nodes.pop_back())
		if node != null:
			for i in range(node.get_child_count() - 1, -1, -1):
				walk.nodes.append(node.get_child(i).get_instance_id())
			_enqueue_node(node)
		return
	if walk.kind == "global":
		globals = walk.out
	elif walk.kind == "field":
		fields = walk.out
	else:
		if walk.kept != null:
			undo_scan = [found, previous]
		found = walk.out
		previous = walk.values
	walk = null
	next_snapshot = 0


# An entry is [node ID, path, holder, outer entry, name, matches the filter,
# values listed from this variable]. The name is only kept for a filter.
func _enqueue_node(node):
	if _layout(node).size() == 0:
		return
	var matches = filter == "" or _class_of(node).findn(filter) >= 0 \
			or str(node.name).findn(filter) >= 0 or node.get_class().findn(filter) >= 0
	walk.queue.append([node.get_instance_id(), [], node, null, str(node.name), matches, null])


func _enter(entry):
	var holder = entry[2]
	walk.at = 0
	walk.keys = null
	if typeof(holder) == TYPE_OBJECT:
		if not is_instance_valid(holder):
			return
		walk.keys = _layout(holder)
	elif typeof(holder) == TYPE_DICTIONARY:
		walk.keys = holder.keys()
	walk.count = holder.size() if walk.keys == null else walk.keys.size()
	if entry[6] != null and walk.goal == null and filter == "":
		walk.count = int(min(walk.count, MAX_LISTED))
	walk.current = entry


# Look at some of the values in the current holder.
func _visit():
	var entry = walk.current
	var holder = entry[2]
	var list = walk.keys == null
	var goal = walk.goal
	var at = walk.at
	var end = int(min(at + 64, walk.count))
	var done = end == walk.count
	if typeof(holder) == TYPE_OBJECT and not is_instance_valid(holder):
		done = true
		end = at
	walk.visited += end - at
	while at < end:
		if list and at >= holder.size():
			done = true
			break
		var key = at if list else walk.keys[at]
		var value = holder[at] if list else holder.get(key)
		at += 1
		var type = typeof(value)
		if type == 0:
			continue
		if type < 5:
			if goal == null:
				if not _list(entry, key):
					done = true
					break
			elif _hits(goal, value, null) and (list or _usable(key)):
				var limit = MAX_UNKNOWN if goal.mode == "any" else MAX_FOUND
				if walk.out.size() >= limit:
					message = "Stopped after %d values, so the right one may be missing." % limit
					_end_walk()
					return
				walk.out.append([entry[0], entry[1] + [key]])
				walk.values.append(value)
		elif entry[1].size() + 1 < MAX_DEPTH and (type == TYPE_OBJECT or _is_collection(type)) \
				and (list or _usable(key)):
			_enqueue(entry, key, value)
	walk.at = at
	if done:
		walk.current = null
	if walk.visited > MAX_VISITED:
		message = "Stopped after %d values." % MAX_VISITED
		_end_walk()


func _end_walk():
	walk.nodes = []
	walk.queue = []
	walk.current = null


func _enqueue(entry, key, value):
	if typeof(value) == TYPE_OBJECT:
		# Nodes in the tree have their own rows.
		if not is_instance_valid(value) or value.get_script() == null \
				or value is Node and value.is_inside_tree():
			return
		# A filter may leave out the first node that uses an object.
		var id = "%d:%d" % [entry[0] if walk.goal == null else 0, value.get_instance_id()]
		if walk.seen.has(id):
			return
		walk.seen[id] = true
	else:
		var outer = entry
		while outer != null:
			# Comparing arrays that contain themselves would crash Godot 3.
			if typeof(value) == TYPE_DICTIONARY and typeof(outer[2]) == TYPE_DICTIONARY and value == outer[2]: #3
			if is_same(value, outer[2]): #4
				return
			outer = outer[3]
	var name = "" if filter == "" else entry[4] + _suffix(entry[2], key)
	walk.queue.append([entry[0], entry[1] + [key], value, entry, name, entry[5],
		[0] if entry[6] == null else entry[6]])


# False if nothing more can be listed from the current holder.
func _list(entry, key):
	if filter != "" and not entry[5] and (entry[4] + _suffix(entry[2], key)).findn(filter) < 0:
		return true
	if walk.keys != null and not _usable(key):
		return true
	if entry[6] != null:
		if entry[6][0] >= MAX_LISTED and filter == "":
			return false
		entry[6][0] += 1
	if walk.out.size() >= MAX_FIELDS:
		message = "Showing the first %d values. Find a name to narrow them." % MAX_FIELDS
		_end_walk()
		return false
	walk.out.append([entry[0], entry[1] + [key]])
	return true


# --- Pinned values ------------------------------------------------------------

func _track(path):
	var rest = path
	var index = 1
	var at = path.rfind(" [")
	if at > 0:
		var number = path.substr(at + 2, path.length() - at - 3)
		if path == path.substr(0, at) + " [" + str(int(number)) + "]":
			rest = path.substr(0, at)
			index = int(number)
	var dot = rest.find(".")
	if dot < 1:
		message = "Enter a path such as Global.gold"
		return
	tracks[path] = {"node": rest.substr(0, dot), "rest": rest.substr(dot, rest.length()),
		"index": index, "left": 0, "slot": null}
	next_bind = 0


func _start_binder():
	var todo = []
	for track in tracks.values():
		if _read(track.slot) == null:
			track.left = track.index
			todo.append(track)
	if todo.size() > 0:
		binder = {"nodes": [get_tree().root.get_instance_id()], "todo": todo}


func _step_binder():
	if binder.nodes.size() == 0 or binder.todo.size() == 0:
		binder = null
		next_snapshot = 0
		return
	var node = _node(binder.nodes.pop_back())
	if node == null or node == self:
		return
	for i in range(node.get_child_count() - 1, -1, -1):
		binder.nodes.append(node.get_child(i).get_instance_id())
	for track in binder.todo.duplicate():
		if str(node.name) != track.node and _class_of(node) != track.node:
			continue
		var path = _follow(node, track.rest)
		if path == null:
			continue
		track.left -= 1
		if track.left == 0:
			track.slot = [node.get_instance_id(), path]
			binder.todo.erase(track)


# Turns text such as .stats["vit"] into keys. Null if there is no such value.
func _follow(holder, text):
	var path = []
	while text != "":
		var keys = []
		if typeof(holder) == TYPE_OBJECT:
			keys = _layout(holder)
		elif typeof(holder) == TYPE_DICTIONARY:
			keys = holder.keys()
		elif _is_collection(typeof(holder)):
			keys = [int(text.substr(1, text.length()))]
		var known = false
		for key in keys:
			if not _usable(key):
				continue
			var part = _suffix(holder, key)
			var rest = text.substr(part.length(), text.length())
			if text.begins_with(part) and (rest == "" or rest.begins_with(".") or rest.begins_with("[")):
				holder = _child(holder, key)
				path.append(key)
				text = rest
				known = true
				break
		if not known or holder == null:
			return null
	return path


# --- Snapshots ----------------------------------------------------------------

func _start_snapshot(now):
	next_snapshot = now + 350000
	var parts = []
	# Pinned and locked values are sent whichever tab is open.
	for path in tracks:
		if tracks[path].slot != null:
			parts.append(["path", [tracks[path].slot], 1, path])
	if view == "" or view == "global":
		parts.append(["global", globals, globals.size()])
	if view == "field":
		parts.append(["field", fields, fields.size()])
	if view == "match":
		parts.append(["match", found, int(min(found.size(), SHOWN)), null, previous])
	for item in locks.values():
		if item.slot != null:
			parts.append([item.group, [item.slot], 1])
	snapshot = {"parts": parts, "part": 0, "at": 0, "rows": [], "seen": {}, "owners": {}}


func _step_snapshot():
	if snapshot.part >= snapshot.parts.size():
		var rows = PoolStringArray(snapshot.rows).join(",") #3
		var note = JSON.print(message) #3
		var rows = ",".join(PackedStringArray(snapshot.rows)) #4
		var note = JSON.stringify(message) #4
		_queue('{"type":"godot","godot":{"scale":%s,"matches":%d,"can_back":%s,"searching":%s,"message":%s,"rows":[%s]}}' % [
			_text(float(Engine.time_scale)), found.size(), "true" if undo_scan != null else "false",
			"true" if walk != null and walk.goal != null else "false", note, rows])
		snapshot = null
		return
	var part = snapshot.parts[snapshot.part]
	if snapshot.at >= part[2]:
		snapshot.part += 1
		snapshot.at = 0
		return
	var slot = part[1][snapshot.at]
	var last = part[4][snapshot.at] if part.size() > 4 else null
	snapshot.at += 1
	var value = _read(slot)
	if value == null or typeof(value) == TYPE_STRING and not _printable(value):
		return
	if slot.size() == 2:
		_describe(slot)
	var id = part[3] if part.size() == 4 else slot[2]
	var key = part[0] + id
	if snapshot.seen.has(key):
		return
	snapshot.seen[key] = true
	if not snapshot.owners.has(slot[0]):
		var node = _node(slot[0])
		snapshot.owners[slot[0]] = [str(node.name), _class_of(node)]
	var owner_names = snapshot.owners[slot[0]]
	var row = {"id": id, "group": part[0], "owner": owner_names[0], "className": owner_names[1],
		"instance": slot[0], "name": slot[3], "kind": KINDS[typeof(value)], "value": _text(value),
		"previous": null if last == null else _text(last)}
	snapshot.rows.append(JSON.print(row)) #3
	snapshot.rows.append(JSON.stringify(row)) #4


# Godot does not escape every control character, which would break the message.
func _printable(text):
	if text.length() > MAX_TEXT:
		return false
	for byte in text.to_utf8(): #3
	for byte in text.to_utf8_buffer(): #4
		if byte < 32 and byte != 9 and byte != 10 and byte != 13:
			return false
	return true


# str() keeps only six digits in Godot 3.
func _text(value):
	if typeof(value) == TYPE_BOOL:
		return "true" if value else "false"
	if typeof(value) != 3 or abs(value) >= 1e15 or value != 0 and not abs(value) >= 1e-4:
		return str(value)
	return ("%.10f" % value).rstrip("0").rstrip(".")
