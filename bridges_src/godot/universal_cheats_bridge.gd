# UniversalCheats bridge for Godot 3 and 4, loaded as a temporary autoload.
#
# Lines ending in "#3" or "#4" exist in that major version only. The trainer
# removes the others and fills in the session token (src/bridges/godot.rs).
# Everything runs on the main thread in small slices, so nothing here blocks.
extends Node

const TOKEN = "@TOKEN@"
const PORT = 18492
const SECOND = 1000000
# Longest time spent on listing, searching or encoding per frame.
const BUDGET = 2500
const MAX_FIELDS = 4096
const MAX_FOUND = 50000
const SHOWN = 500
const MAX_TEXT = 256
# Indexed by typeof(). The first types have the same numbers in both versions.
const KINDS = ["", "Bool", "Long", "Double", "String"]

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

# A slot is [instance ID, property name]. Nodes are looked up again on every
# use, because the game may free them at any time.
var layouts = {}
var globals = []
var fields = []
var found = []
var pins = {}
var locks = {}
var view = ""
var filter = ""
var message = ""
var walk = null
var stale = false
var scene = 0
var quiet_until = 0
var snapshot = null
var next_snapshot = 0
var original_scale = null
var applied_scale = null


func _ready():
	pause_mode = PAUSE_MODE_PROCESS #3
	process_mode = PROCESS_MODE_ALWAYS #4
	# Run after the game's own nodes, so that locks have the last word.
	process_priority = 1000000
	give_up_at = _now() + 120 * SECOND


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
	var current = get_tree().current_scene
	var id = 0 if current == null else current.get_instance_id()
	if id != scene:
		# Leave a new scene alone while it is being set up.
		scene = id
		quiet_until = now + SECOND
		stale = true
	var deadline = _now() + BUDGET
	if walk == null and stale and now >= quiet_until and view == "field":
		stale = false
		_start_walk(null)
	while walk != null and _now() < deadline:
		_step_walk()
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
			_list_globals()
			scene = 0
			next_snapshot = 0
		return true
	if status != StreamPeerTCP.STATUS_CONNECTING:
		peer = null
		_release()
		if trusted:
			# Disconnected by the user, or a short interruption.
			trusted = false
			give_up_at = now + 10 * SECOND
	return false


# Undo the time scale and drop everything that belongs to a connection.
func _release():
	if original_scale != null and Engine.time_scale == applied_scale:
		Engine.time_scale = original_scale
	original_scale = null
	line.resize(0)
	outgoing.resize(0)
	sent = 0
	globals = []
	fields = []
	found = []
	pins = {}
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
	if typeof(cmd) != TYPE_DICTIONARY or cmd.get("type") != "unity":
		return
	var id = str(cmd.get("id", ""))
	var value = str(cmd.get("value", ""))
	var action = str(cmd.get("action", ""))
	if action == "view":
		view = id
		stale = true
		return
	if action == "pin":
		if value == "true":
			var split = id.find(" ")
			pins[id] = [id.substr(0, split), _slot(id.substr(split + 1, id.length()))]
		else:
			pins.erase(id)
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
		_list_globals()
		stale = true
	elif action == "class":
		filter = id.strip_edges()
		stale = true
	elif action == "find":
		found = []
		_start_walk(_goal(value))
	elif action == "filter":
		_start_walk(_goal(value))
		walk.kept = found
	elif action == "clear":
		found = []
		if walk != null and walk.goal != null:
			walk = null
	elif action == "scale":
		_set_scale(_parse("Double", value))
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
	locks[key] = {"group": group, "value": value, "stored": value,
		"slot": null if group == "scale" else _slot(id)}


func _hold():
	for item in locks.values():
		if item.group == "scale":
			if Engine.time_scale != item.value:
				_set_scale(item.value)
			continue
		var current = _read(item.slot)
		if typeof(current) != typeof(item.value) or current == item.value or current == item.stored:
			continue
		var node = instance_from_id(item.slot[0])
		node.set(item.slot[1], item.value)
		item.stored = node.get(item.slot[1])


# --- Values -------------------------------------------------------------------

func _slot(id):
	var split = id.find(":")
	return [int(id.substr(0, split)), id.substr(split + 1, id.length())]


# Names of the script variables which can hold a number, flag or text. Untyped
# variables are included, so check the type of each value.
func _layout(node):
	var script = node.get_script()
	if script == null:
		return []
	var key = script.get_instance_id()
	if not layouts.has(key):
		var names = []
		for property in node.get_property_list():
			if property.usage & PROPERTY_USAGE_SCRIPT_VARIABLE and property.type <= TYPE_STRING:
				names.append(property.name)
		layouts[key] = names
	return layouts[key]


func _node(id):
	var object = instance_from_id(id)
	if object is Node and not object.is_queued_for_deletion():
		return object
	return null


# Null unless the value is a scalar.
func _read(slot):
	var node = _node(slot[0])
	if node == null:
		return null
	var value = node.get(slot[1])
	return value if typeof(value) > 0 and typeof(value) < KINDS.size() else null


func _write(slot, value):
	var node = _node(slot[0])
	if node == null or not _layout(node).has(slot[1]) or typeof(node.get(slot[1])) != typeof(value):
		message = "This value disappeared or changed type. Scan again."
		return
	var before = node.get(slot[1])
	node.set(slot[1], value)
	if before != value and node.get(slot[1]) == before:
		message = "The game did not accept this value. It may be read-only."


func _class_of(node):
	var script = node.get_script()
	# A script inside a scene file has a path such as res://main.tscn::1.
	if script != null and script.resource_path != "" and script.resource_path.find("::") < 0:
		return script.resource_path.get_file().get_basename()
	return node.get_class()


func _list_globals():
	globals = []
	for node in get_tree().root.get_children():
		if node != self and ProjectSettings.has_setting("autoload/" + str(node.name)):
			for property in _layout(node):
				globals.append([node.get_instance_id(), property])


# --- Listing and searching ----------------------------------------------------

# Matches what a game displays: 100 finds 99.6 and 25.5 finds 25.52.
func _goal(text):
	var dot = text.find(".")
	var digits = 0 if dot < 0 else text.length() - dot - 1
	var number = float(text)
	var whole = null
	if dot < 0 and text.findn("e") < 0:
		whole = int(text)
	elif number == floor(number):
		whole = int(number)
	return {"number": number, "whole": whole, "tolerance": 0.5 * pow(10, -digits)}


func _hits(goal, value):
	if typeof(value) == 2:
		return goal.whole != null and value == goal.whole
	return typeof(value) == 3 and abs(value - goal.number) <= goal.tolerance


# Without a goal, list the fields that match the class filter.
func _start_walk(goal):
	var nodes = []
	for node in get_tree().root.get_children():
		if node != self:
			nodes.append(node.get_instance_id())
	# Taken from the end: begin with the current scene.
	if nodes.has(scene):
		nodes.erase(scene)
		nodes.append(scene)
	walk = {"goal": goal, "nodes": nodes, "kept": null, "at": 0, "out": []}


func _step_walk():
	if walk.kept != null:
		if walk.at < walk.kept.size():
			var slot = walk.kept[walk.at]
			walk.at += 1
			if _hits(walk.goal, _read(slot)):
				walk.out.append(slot)
			return
	elif walk.nodes.size() > 0:
		var node = _node(walk.nodes.pop_back())
		if node != null:
			for i in range(node.get_child_count() - 1, -1, -1):
				walk.nodes.append(node.get_child(i).get_instance_id())
			_visit(node)
		return
	if walk.goal == null:
		fields = walk.out
	else:
		found = walk.out
	walk = null
	next_snapshot = 0


func _visit(node):
	var names = _layout(node)
	if names.size() == 0:
		return
	if walk.goal == null and filter != "" and _class_of(node).findn(filter) < 0 \
			and str(node.name).findn(filter) < 0 and node.get_class().findn(filter) < 0:
		return
	var id = node.get_instance_id()
	for property in names:
		if walk.goal != null:
			if walk.out.size() < MAX_FOUND and _hits(walk.goal, node.get(property)):
				walk.out.append([id, property])
		elif walk.out.size() < MAX_FIELDS:
			walk.out.append([id, property])
		else:
			message = "Showing the first %d fields. Find a class or node by name." % MAX_FIELDS
			walk.nodes = []
			return


# --- Snapshots ----------------------------------------------------------------

func _start_snapshot(now):
	next_snapshot = now + 350000
	var parts = []
	# Watched and locked values are sent whichever tab is open.
	for pin in pins.values():
		parts.append([pin[0], [pin[1]], 1])
	for item in locks.values():
		if item.slot != null:
			parts.append([item.group, [item.slot], 1])
	if view == "" or view == "global":
		parts.append(["global", globals, globals.size()])
	if view == "field":
		parts.append(["field", fields, fields.size()])
	if view == "match":
		parts.append(["match", found, int(min(found.size(), SHOWN))])
	snapshot = {"parts": parts, "part": 0, "at": 0, "rows": [], "seen": {}}


func _step_snapshot():
	if snapshot.part >= snapshot.parts.size():
		var rows = PoolStringArray(snapshot.rows).join(",") #3
		var note = JSON.print(message) #3
		var rows = ",".join(PackedStringArray(snapshot.rows)) #4
		var note = JSON.stringify(message) #4
		_queue('{"type":"godot","godot":{"scale":%s,"matches":%d,"searching":%s,"message":%s,"rows":[%s]}}' % [
			_text(float(Engine.time_scale)), found.size(),
			"true" if walk != null and walk.goal != null else "false", note, rows])
		snapshot = null
		return
	var part = snapshot.parts[snapshot.part]
	if snapshot.at >= part[2]:
		snapshot.part += 1
		snapshot.at = 0
		return
	var slot = part[1][snapshot.at]
	snapshot.at += 1
	var value = _read(slot)
	var node = _node(slot[0])
	if value == null or typeof(value) == TYPE_STRING and not _printable(value):
		return
	var id = "%d:%s" % slot
	var key = part[0] + id
	if snapshot.seen.has(key):
		return
	snapshot.seen[key] = true
	var row = {"id": id, "group": part[0], "owner": str(node.name), "className": _class_of(node),
		"instance": slot[0], "name": str(slot[1]), "kind": KINDS[typeof(value)], "value": _text(value)}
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
