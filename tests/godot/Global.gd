extends Node

var gold = 42
var ratio = 0.25
var alive = true
var title = "勇者"
var bag = [1, 2]
var stats = {"vit": 12, "deep": {"list": [7, {"rare": 31337}]}, 5: 2.5, "人": "春"}
var item = preload("res://Item.gd").new()
var owned = {}
var packed = PoolIntArray([3, 4]) #3
var packed = PackedInt32Array([3, 4]) #4
var fixed = FIXED #4
const FIXED = {"never": 5} #4
var table = []
# Frames in a row in which the bridge put both locked values back.
var held = 0
var edited = false


func _ready():
	# Values which contain themselves, and one which appears later.
	stats["self"] = stats
	item.bonus["item"] = item
	bag.append(bag)
	owned[item] = 6
	stats[&"named"] = 8 #4
	for i in range(3000):
		table.append({"price": i + 100000})
	yield(get_tree().create_timer(2), "timeout") #3
	await get_tree().create_timer(2).timeout #4
	stats["late"] = 77


func _process(_delta):
	if stats["vit"] == 55:
		stats["vit"] = 1
	# Fight the locks every frame. Resends alone could not keep up.
	if gold == 99:
		held = held + 1 if Engine.time_scale == 3 else 0
		gold = 1
		Engine.time_scale = 0.5 if held < 20 else 3.0
	if Engine.time_scale == 2:
		edited = true
	# Leaving means that the bridge restored the speed after disconnecting.
	if edited and Engine.time_scale == 1:
		get_tree().quit()
