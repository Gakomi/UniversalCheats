-- UE4SS stand-ins; run the installed mod with stock Lua and its file mailbox.
local function name(s) return {ToString=function() return s end} end
local function class(label, property, kind)
    return {
        IsValid=function() return true end,
        GetFName=function() return name(label) end,
        GetFullName=function() return "Class /Script/Mock." .. label end,
        GetSuperStruct=function() return nil end,
        ForEachProperty=function(_, visit)
            visit({GetFName=function() return name(property) end,
                   GetClass=function() return class(kind) end})
        end
    }
end
local function object(label, number, property, kind, value)
    local type = class(label, property, kind)
    return {
        IsValid=type.IsValid, GetAddress=function() return number end,
        GetFullName=function() return label end, GetFName=type.GetFName,
        GetClass=function() return type end, [property]=value
    }
end
local objects = {
    GameInstance=object("GameInstance", 1, "金", "IntProperty", 3),
    Pawn=object("Pawn", 2, "alive", "BoolProperty", true),
    Inventory=object("Inventory", 3, "weight", "DoubleProperty", 1.5),
    WorldSettings=object("WorldSettings", 4, "TimeDilation", "FloatProperty", 1)
}
function FindFirstOf(class) return objects[class] end
function FindAllOf(class)
    if class == "Actor" then class = "Pawn" end
    return objects[class] and {objects[class]}
end
local callback
function LoopInGameThreadWithDelay(_, f) callback = f; return 1 end
function CancelDelayedAction(handle) assert(handle == 1); callback = nil end

dofile(arg[1])
local start, held, fighting = os.time(), 0, false
while callback do
    callback()
    -- Fight the locks on every pass. Resends alone could not keep up.
    local game, world = objects.GameInstance, objects.WorldSettings
    fighting = fighting or game["金"] == 99
    if fighting and held < 8 then
        held = game["金"] == 99 and world.TimeDilation == 3 and held + 1 or 0
        game["金"] = 1
        if held < 8 then world.TimeDilation = 1.5
        else assert(io.open(arg[2] .. ".held", "w")):close() end
    end
    assert(os.time() - start < 40)
    os.execute("sleep 0.04")
end
assert(objects.WorldSettings.TimeDilation == 1)
assert(io.open(arg[2], "w")):close()
