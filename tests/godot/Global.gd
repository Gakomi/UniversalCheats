extends Node

var gold = 42
var ratio = 0.25
var alive = true
var title = "勇者"
var bag = [1, 2]
# Frames in a row in which the bridge put both locked values back.
var held = 0
var edited = false


func _process(_delta):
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
