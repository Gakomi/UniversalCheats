-- UE4SS mod. Only the async loop touches the nonblocking LuaSocket stream.
local token = os.getenv("UNIVERSALCHEATS_SESSION")
if not token or #token ~= 49 or not token:match("^/%x+$") then return end
local ok, socket = pcall(require, "socket.core")
if not ok then
    print("UniversalCheats needs LuaSocket (socket.core) for this UE4SS Lua runtime.")
    return
end
local client = assert(socket.tcp())
client:settimeout(1)
assert(client:connect("127.0.0.1", 18492))
client:settimeout(0)

local function quote(s)
    return '"' .. tostring(s):gsub('[%z\1-\31\\"]', function(c)
        return ("\\u%04x"):format(c:byte())
    end) .. '"'
end

local function valid(obj)
    return obj and obj:IsValid()
end

local function kindOf(prop)
    if prop:IsA(PropertyTypes.IntProperty) then return "Int" end
    if prop:IsA(PropertyTypes.FloatProperty) then return "Float" end
    if prop:IsA(PropertyTypes.BoolProperty) then return "Bool" end
end

local extraClass
local slots, objects, serial = {}, {}, 0
local locks = {}
local original, applied, changedWorld
local message = ""

local function restore()
    if applied and valid(changedWorld) and changedWorld.TimeDilation == applied then
        changedWorld.TimeDilation = original
    end
    changedWorld, applied = nil, nil
end

local function scan()
    local nextObjects, nextSlots, seen = {}, {}, {}
    local count, limited = 0, false
    local function inspect(obj, group)
        if not valid(obj) then return end
        local full = obj:GetFullName()
        if seen[full] then return end
        seen[full] = true
        if count >= 128 then limited = true; return end
        count = count + 1
        local entry = objects[full]
        if not entry or not valid(entry.obj) or entry.obj:GetAddress() ~= obj:GetAddress() then
            serial = serial + 1
            entry = {obj=obj, number=serial}
        end
        nextObjects[full] = entry
        local class = obj:GetClass()
        local owner, className = obj:GetFName():ToString(), class:GetFName():ToString()
        local index = 0
        while valid(class) do
            class:ForEachProperty(function(prop)
                local kind = kindOf(prop)
                if not kind then return end
                local name = prop:GetFName():ToString()
                index = index + 1
                local id = entry.number .. ":" .. index
                nextSlots[id] = {obj=obj, group=group, kind=kind, name=name,
                    owner=owner, className=className, instance=entry.number}
            end)
            class = class:GetSuperStruct()
        end
    end
    inspect(FindFirstOf("GameInstance"), "global")
    local classes = {"PlayerController", "Character"}
    if extraClass then table.insert(classes, 1, extraClass) end
    for _, class in ipairs(classes) do
        for _, obj in ipairs(FindAllOf(class) or {}) do
            inspect(obj, "field")
            if limited then break end
        end
    end
    slots, objects = nextSlots, nextObjects
    if limited then message = "Showing the first 128 objects. Try a more specific class." end
end

local function parse(kind, value)
    if kind == "Bool" then
        assert(value == "true" or value == "false")
        return value == "true"
    end
    local n = assert(tonumber(value))
    if kind == "Int" then
        assert(math.tointeger(n) and n >= -2147483648 and n <= 2147483647)
    else
        assert(kind == "Float" and math.abs(n) <= 3.40282347e38)
    end
    return n
end

local function setScale(scale)
    local world = FindFirstOf("WorldSettings")
    assert(valid(world), "World unavailable")
    if not valid(changedWorld) or changedWorld:GetAddress() ~= world:GetAddress() then
        restore()
        changedWorld, original = world, world.TimeDilation
    end
    world.TimeDilation = scale
    applied = world.TimeDilation
end

local function parseScale(value)
    local scale = parse("Float", value)
    assert(scale >= 0.05 and scale <= 10, "Invalid speed")
    return scale
end

local function find(action, id, kind)
    local slot = slots[id]
    assert(slot and valid(slot.obj) and slot.kind == kind and slot.group == action, "Stale property")
    return slot
end

-- `held` is the stored value: the engine narrows floats to 32 bits.
local function hold()
    for _, lock in pairs(locks) do
        pcall(function()
            if not lock.slot then
                local world = FindFirstOf("WorldSettings")
                if valid(world) and (lock.held == nil or world.TimeDilation ~= lock.held) then
                    setScale(lock.value)
                    lock.held = applied
                end
            elseif valid(lock.slot.obj) then
                local obj, name = lock.slot.obj, lock.slot.name
                if lock.held == nil or obj[name] ~= lock.held then
                    obj[name] = lock.value
                    lock.held = obj[name]
                end
            end
        end)
    end
end

-- Only accept the trainer's fixed scalar command format. No Lua evaluation.
local function apply(line)
    local op, rest = line:match('^{"op":"(%a+)",(.*)$')
    if op then line = "{" .. rest end
    local action, id, kind, value = line:match(
        '^{"type":"unity","action":"(%a+)","id":"([^"\\]*)","kind":"(%a*)","value":"([%w%.%+%-]*)"}$')
    assert(action, "Invalid command")
    if op then
        local key = action .. ":" .. id
        if op == "unlock" then
            locks[key] = nil
        elseif action == "scale" then
            locks[key] = {value=parseScale(value)}
        else
            -- Keep the slot so the lock outlives a different class lookup.
            local held = locks[key]
            local slot = held and valid(held.slot.obj) and held.slot or find(action, id, kind)
            locks[key] = {slot=slot, value=parse(kind, value)}
        end
        return
    end
    message = ""
    if action == "lookup" then
        assert(#id <= 128 and id:match("^[%w_\128-\255]+$"), "Enter a short class name")
        extraClass = id ~= "Character" and id ~= "PlayerController" and id or nil
        scan()
    elseif action == "scan" then
        scan()
    elseif action == "scale" then
        setScale(parseScale(value))
    else
        local slot = find(action, id, kind)
        slot.obj[slot.name] = parse(kind, value)
    end
end

local function snapshot()
    local rows = {}
    local world = FindFirstOf("WorldSettings")
    local scale = valid(world) and world.TimeDilation or 1
    for id, slot in pairs(slots) do
        if #rows >= 4096 then message = "Snapshot limited to 4096 properties."; break end
        if valid(slot.obj) then
            local read, value = pcall(function() return slot.obj[slot.name] end)
            if read and (type(value) == "boolean" or type(value) == "number") then
                rows[#rows+1] = ('{"id":%s,"group":%s,"owner":%s,"className":%s,"instance":%d,"name":%s,"kind":%s,"value":%s}')
                    :format(quote(id), quote(slot.group), quote(slot.owner), quote(slot.className),
                        slot.instance, quote(slot.name), quote(slot.kind), quote(value))
            end
        end
    end
    table.sort(rows)
    return ('{"type":"unreal","unreal":{"scale":%s,"rows":[%s],"message":%s}}\n')
        :format(scale, table.concat(rows, ","), quote(message))
end

local pending, partial, busy, closed = token .. "\n", "", false, false
local nextScan, nextFrame = 0, 0
local function close()
    closed = true
    client:close()
    ExecuteInGameThread(function() locks = {}; restore() end)
    return true
end

LoopAsync(40, function()
    if busy then return false end
    if #pending > 0 then
        local sent, err, last = client:send(pending)
        if not sent and err ~= "timeout" then return close() end
        pending = pending:sub((sent or last) + 1)
        if #pending > 0 then return false end
    end
    local line, err, prefix = client:receive("*l", partial)
    if err and err ~= "timeout" then return close() end
    partial = prefix or ""
    if #partial > 2048 or (line and #line > 2048) then return close() end
    local now = socket.gettime()
    -- Lock commands do not need an immediate snapshot. Edits do.
    local due = now >= nextFrame or (line and not line:find('^{"op"'))
    if not due and not line and next(locks) == nil then return false end
    if due then nextFrame = now + 0.35 end
    busy = true
    ExecuteInGameThread(function()
        local success, result = pcall(function()
            if due and now >= nextScan then nextScan = now + 3; scan() end
            if line then apply(line) end
            hold()
            return due and snapshot() or ""
        end)
        if success then pending = result
        else
            message = tostring(result)
            pending = '{"type":"error","message":' .. quote(message) .. '}\n'
        end
        busy = false
    end)
    return closed
end)
