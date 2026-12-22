-- UE4SS stand-ins; run the installed mod using real LuaSocket and Rust TCP.
local socket = require("socket.core")
PropertyTypes = {IntProperty=1, FloatProperty=2, BoolProperty=3}
local function name(s) return {ToString=function() return s end} end
local function object(label, number, property, kind, value)
    local class = {
        IsValid=function() return true end,
        GetFName=function() return name(label) end,
        GetSuperStruct=function() return nil end,
        ForEachProperty=function(_, visit)
            visit({GetFName=function() return name(property) end,
                   IsA=function(_, t) return t == kind end})
        end
    }
    return {
        IsValid=class.IsValid, GetAddress=function() return number end,
        GetFullName=function() return label end, GetFName=class.GetFName,
        GetClass=function() return class end, [property]=value
    }
end
local objects = {
    GameInstance=object("GameInstance", 1, "金", 1, 3),
    Character=object("Character", 2, "alive", 3, true),
    Inventory=object("Inventory", 3, "weight", 2, 1.5),
    WorldSettings=object("WorldSettings", 4, "TimeDilation", 2, 1)
}
function FindFirstOf(class) return objects[class] end
function FindAllOf(class) return {objects[class]} end
function ExecuteInGameThread(callback) callback() end
function LoopAsync(delay, callback)
    local start, held = socket.gettime(), 0
    while not callback() do
        -- Fight the locks on every pass. Resends alone could not keep up.
        local game, world = objects.GameInstance, objects.WorldSettings
        if held < 8 and game["金"] ~= 3 and game["金"] ~= 42 then
            held = game["金"] == 99 and world.TimeDilation == 3 and held + 1 or 0
            game["金"] = 1
            if held < 8 then world.TimeDilation = 1.5
            else assert(io.open(arg[2] .. ".held", "w")):close() end
        end
        assert(socket.gettime() - start < 10)
        socket.sleep(delay / 1000)
    end
end
dofile(arg[1])
assert(objects.WorldSettings.TimeDilation == 1)
assert(io.open(arg[2], "w")):close()
