extends Node

var hp = 4711
var speed = 1.5
var limited = 5 setget set_limited #3
var limited = 5: #4
	set(value): #4
		limited = min(value, 10) #4


func set_limited(value): #3
	limited = min(value, 10) #3
