-- UE4SS mod. UE4SS embeds Lua 5.4 without exporting its C API, so no socket
-- library can be loaded. Messages are small files in this mod's ipc folder.
-- A game restarted by Steam loses the variable. The session file still has it.
local token = os.getenv("UNIVERSALCHEATS_SESSION")
if token == "" then token = nil end

local function readFile(path)
    local file = io.open(path, "rb")
    if not file then return end
    local text = file:read("a")
    file:close()
    return text
end

-- Lua opens files using the system code page. The relative paths still work
-- when the game's own path contains characters outside it.
local mod = "Mods/UniversalCheatsUEBridge/"
local source = debug.getinfo(1, "S").source:match("^@?(.*[/\\])[Ss]cripts[/\\]main%.lua$")
local ipc
for _, base in ipairs({source or mod, mod, "ue4ss/" .. mod, "UE4SS/" .. mod}) do
    local saved = readFile(base .. "ipc/session")
    if saved and #saved == 49 and saved:match("^/%x+$") and (token or saved) == saved then
        token, ipc = saved, base .. "ipc/"
        break
    end
end
if not ipc then
    print("UniversalCheats found no active session.\n")
    return
end

local function quote(s)
    return '"' .. tostring(s):gsub('[%z\1-\31\\"]', function(c)
        return ("\\u%04x"):format(c:byte())
    end) .. '"'
end

local function valid(obj)
    return obj and obj:IsValid()
end

-- Property classes are compared by name: PropertyTypes has no DoubleProperty,
-- which holds every Blueprint "float" in Unreal Engine 5.
local KINDS = {
    IntProperty="Int", Int64Property="Long", Int16Property="Short", Int8Property="SByte",
    UInt32Property="UInt", UInt16Property="UShort", ByteProperty="Byte",
    FloatProperty="Float", DoubleProperty="Double", BoolProperty="Bool",
}
local RANGES = {
    Int={-2147483648, 2147483647}, Long={math.mininteger, math.maxinteger},
    Short={-32768, 32767}, SByte={-128, 127}, UInt={0, 4294967295},
    UShort={0, 65535}, Byte={0, 255},
}
-- Classes searched by value. Assets and other engine objects are left out.
local SEARCHED = {"GameInstance", "Actor", "ActorComponent", "Subsystem", "SaveGame",
    "UserWidget", "AttributeSet"}
local MAX_OBJECTS, MAX_ROWS, MAX_FOUND, MAX_UNKNOWN, SHOWN = 128, 4096, 50000, 200000, 500
local BUDGET = 0.004 -- Seconds of search work per step

local extraClass
local slots, objects, serial = {}, {}, 0
local locks, tracks = {}, {}
local found, job = {}, nil
local view = ""
local original, applied, changedWorld
local speed
local message = ""

local function restore()
    if applied and valid(changedWorld) and (speed or changedWorld.TimeDilation == applied) then
        changedWorld.TimeDilation = speed and 1 or original
    end
    changedWorld, applied = nil, nil
end

-- Scalar properties of a class, its own first, then those it inherits.
-- Plain structs, such as gameplay attributes, are opened up to two levels.
local layouts = {}
local function layoutOf(class)
    local key = class:GetFullName()
    if layouts[key] then return layouts[key] end
    local list = {}
    local function add(struct, path, depth)
        local from = struct:GetFullName()
        local engine = from:find("/Script/Engine.", 1, true) or from:find("/Script/CoreUObject.", 1, true)
        if engine and depth > 0 then return end
        -- Every actor has these network and input settings.
        local actor = from:find("/Script/Engine.Actor$") ~= nil
        struct:ForEachProperty(function(prop)
            local name = prop:GetFName():ToString()
            local type = prop:GetClass():GetFName():ToString()
            local kind = KINDS[type]
            local full = {table.unpack(path)}
            full[#full+1] = name
            if kind then
                -- Engine switches would bury the values of the game.
                if not (engine and kind == "Bool") and (not actor or name == "CustomTimeDilation") then
                    list[#list+1] = {path=full, kind=kind, name=table.concat(full, "."), engine=engine, index=#list+1}
                end
            elseif type == "StructProperty" and depth < 2 and not engine then
                pcall(function() add(prop:GetStruct(), full, depth + 1) end)
            end
        end)
    end
    local base = class
    while valid(base) do
        add(base, {}, 0)
        base = base:GetSuperStruct()
    end
    layouts[key] = list
    return list
end

-- A slot is one property (`item`) of an object (`at`). A search can hold many
-- of them, so they share both and make their ID when it is needed.
local SLOT = {__index=function(slot, key)
    if key == "id" then return ("%06d:%04d"):format(slot.at.instance, slot.item.index) end
    local value = rawget(slot, "item")[key]
    if value == nil then value = rawget(slot, "at")[key] end
    return value
end}

local function read(slot)
    local value = slot.obj
    for _, name in ipairs(slot.path) do value = value[name] end
    return value
end

local function write(slot, value)
    local target = slot.obj
    for i = 1, #slot.path - 1 do target = target[slot.path[i]] end
    target[slot.path[#slot.path]] = value
end

-- Same number for the same object, so row IDs survive a rescan.
local function identify(obj, full)
    local entry = objects[full]
    if not entry or not valid(entry.obj) or entry.obj:GetAddress() ~= obj:GetAddress() then
        serial = serial + 1
        entry = {obj=obj, number=serial}
        objects[full] = entry
    end
    return entry.number
end

local function slotsOf(obj, group, visit)
    local full, class = obj:GetFullName(), obj:GetClass()
    local layout = layoutOf(class)
    if #layout == 0 then return end
    local at = {obj=obj, group=group, owner=obj:GetFName():ToString(), className=class:GetFName():ToString(),
        -- These outlive a level change.
        persistent=full:find("/Engine/Transient", 1, true) ~= nil}
    for _, item in ipairs(layout) do
        if visit(setmetatable({at=at, item=item}, SLOT)) then
            at.instance = at.instance or identify(obj, full)
        end
    end
end

-- The objects which usually hold a game's state.
local function globals()
    local list, controller = {}, nil
    local function add(obj)
        if valid(obj) then list[#list+1] = obj end
    end
    for _, class in ipairs({"GameInstance", "GameStateBase", "GameModeBase", "PlayerState"}) do
        add(FindFirstOf(class))
    end
    for _, obj in ipairs(FindAllOf("PlayerController") or {}) do
        if valid(obj) then
            local ok, player = pcall(function() return obj.Player end)
            local isLocal = ok and type(player) == "userdata" and valid(player)
            if isLocal or not controller then controller = obj end
            if isLocal then break end
        end
    end
    if controller then
        add(controller)
        for _, name in ipairs({"PlayerState", "Pawn"}) do
            local ok, obj = pcall(function() return controller[name] end)
            if ok and (type(obj) == "userdata" or type(obj) == "table") then add(obj) end
        end
    end
    return list
end

local function scan()
    local nextSlots, seen = {}, {}
    local count, limited = 0, false
    local function inspect(obj, group)
        if not valid(obj) then return end
        local key = group .. obj:GetFullName()
        if seen[key] then return end
        if count >= MAX_OBJECTS then limited = true; return end
        seen[key] = true
        count = count + 1
        slotsOf(obj, group, function(slot) nextSlots[#nextSlots+1] = slot; return true end)
    end
    if view == "" or view == "global" then
        for _, obj in ipairs(globals()) do inspect(obj, "global") end
    end
    if view == "" or view == "field" then
        local classes = {"PlayerController", "PlayerState", "Pawn"}
        if extraClass then table.insert(classes, 1, extraClass) end
        for _, class in ipairs(classes) do
            for _, obj in ipairs(FindAllOf(class) or {}) do
                inspect(obj, "field")
                if limited then break end
            end
        end
    end
    slots = {}
    for _, slot in ipairs(nextSlots) do slots[slot.group .. slot.id] = slot end
    if limited then message = "Showing the first 128 objects. Try a more specific class." end
end

-- Matches what a game displays: 100 finds 99.6 and 25.5 finds 25.52.
local function target(text)
    local number = assert(tonumber(text), "Enter a number")
    local decimals = text:match("%.(%d+)$")
    return number, 0.5 * 10 ^ -(decimals and #decimals or 0)
end

-- What a scan keeps: "any" value, an "exact" number or a change since the last
-- scan. Results remember their value in `last`. Flags count as 0 and 1.
local COMPARE = {
    any=function() return true end,
    increased=function(now, last) return now > last end,
    decreased=function(now, last) return now < last end,
    changed=function(now, last) return now ~= last end,
    unchanged=function(now, last) return now == last end,
}
local function goal(mode, text)
    local compare = COMPARE[mode]
    local number, tolerance
    if not compare then
        assert(mode == "exact", "Invalid command")
        number, tolerance = target(text)
    end
    return function(slot)
        if not compare and slot.kind == "Bool" or not valid(slot.obj) then return false end
        local ok, now = pcall(read, slot)
        if not ok then return false end
        if type(now) == "boolean" then now = now and 1 or 0 end
        if type(now) ~= "number" or now ~= now then return false end
        local last = rawget(slot, "last")
        slot.last = now
        if compare then return compare(now, last) end
        return RANGES[slot.kind] and now == number
            or not RANGES[slot.kind] and math.abs(now - number) <= tolerance
    end
end

local function search(text)
    local any = text == ""
    local hit, limit = goal(any and "any" or "exact", text), any and MAX_UNKNOWN or MAX_FOUND
    local list, seen = {}, {}
    for _, class in ipairs(SEARCHED) do
        for _, obj in ipairs(FindAllOf(class) or {}) do list[#list+1] = obj end
    end
    found = {}
    job = {list=list, at=0, kept={}, limit=limit, visit=function(obj, kept)
        if #kept >= limit or not valid(obj) then return end
        local full = obj:GetFullName()
        if seen[full] then return end
        seen[full] = true
        slotsOf(obj, "match", function(slot)
            -- Positions and timers of the engine change all the time.
            if #kept >= limit or any and slot.item.engine or not hit(slot) then return false end
            kept[#kept+1] = slot
            return true
        end)
    end}
end

local function filter(mode, text)
    assert(not job, "The previous scan is still running")
    local hit = goal(mode, text)
    job = {list=found, at=0, kept={}, limit=math.huge, visit=function(slot, kept)
        if hit(slot) then kept[#kept+1] = slot end
    end}
end

local function work()
    if not job then return end
    local start = os.clock()
    repeat
        job.at = job.at + 1
        local item = job.list[job.at]
        if item == nil then
            local full = #job.kept >= job.limit
            if full and job.limit == MAX_UNKNOWN then
                message = "Only the first 200000 values were recorded, so the right one may be missing."
            elseif full then
                message = "Too many matches. Change the value in game and scan again."
            end
            found, job = job.kept, nil
            return true
        end
        pcall(job.visit, item, job.kept)
    until os.clock() - start > BUDGET
end

local function parse(kind, value)
    if kind == "Bool" then
        assert(value == "true" or value == "false")
        return value == "true"
    end
    local n = assert(tonumber(value))
    local range = RANGES[kind]
    if range then
        n = assert(math.tointeger(n), "Enter a whole number")
        assert(n >= range[1] and n <= range[2], "Number out of range")
    else
        assert(kind == "Double" and math.abs(n) < math.huge
            or kind == "Float" and math.abs(n) <= 3.40282347e38, "Number out of range")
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
    local held = locks[action .. ":" .. id]
    local slot = slots[action .. id] or held and held.slot
    if action == "path" then slot = tracks[id] and tracks[id].slot end
    if not slot and action == "match" then
        for i = 1, math.min(#found, SHOWN) do
            if found[i].id == id then slot = found[i]; break end
        end
    end
    assert(slot and valid(slot.obj) and slot.kind == kind, "This value disappeared. Scan again.")
    return slot
end

-- Pinned values. Object names and numbers change with every start, so they are
-- found by names: [Object/]Class.Property. " [2]" at the end means the second
-- object of this class.
-- Times are counted in 40 ms steps. os.clock is not wall time on every platform.
local TICKS, SCAN, FRAME, BEAT = 0, 75, 9, 25
local nextBind, bindDelay, round = 0, SCAN, 0

local function bindSoon()
    nextBind, bindDelay, round = 0, SCAN, round + 1
end

local function track(path, group, id)
    local rest, index = path:match("^(.*) %[(%d+)%]$")
    local owner, plain = (rest or path):match("^(.*)/([^/]+)$")
    local class, name = (plain or rest or path):match("^([^%.]+)%.(.+)$")
    assert(class, "Enter a path such as BP_Hero_C.Health")
    local entry = {owner=owner, class=class, name=name:lower(), index=tonumber(index) or 1}
    tracks[path] = entry
    if id and id ~= "" then
        -- Pinned from a list: this very object, until it is gone.
        for _, list in ipairs({slots, found}) do
            local slot = list == slots and slots[group .. id]
            for i = 1, list == found and group == "match" and math.min(#found, SHOWN) or 0 do
                if found[i].id == id then slot = found[i]; break end
            end
            if slot then entry.slot = slot; return end
        end
    end
    bindSoon()
end

local function missing(entry)
    return not (entry.slot and valid(entry.slot.obj))
end

-- Listing the objects of a class is slow, so look for one class per step.
local function bind()
    if TICKS < nextBind then return end
    local open = false
    for _, entry in pairs(tracks) do
        if missing(entry) then
            open = true
            if entry.round ~= round then
                local objs = FindAllOf(entry.class) or {}
                for _, other in pairs(tracks) do
                    if other.class == entry.class and missing(other) then
                        other.round, other.slot = round, nil
                        local left = other.index
                        for _, obj in ipairs(objs) do
                            if left == 0 then break end
                            local owner = valid(obj) and obj:GetFName():ToString()
                            if owner and not owner:find("^Default__") and (other.owner or owner) == owner then
                                slotsOf(obj, "path", function(slot)
                                    if left == 0 or slot.name:lower() ~= other.name then return false end
                                    left = left - 1
                                    if left == 0 then other.slot = slot end
                                    return true
                                end)
                            end
                        end
                    end
                end
                return true
            end
        end
    end
    round = round + 1
    nextBind = TICKS + bindDelay
    bindDelay = open and math.min(bindDelay * 2, 1500) or SCAN
end

-- `held` is the stored value: the engine narrows floats to 32 bits.
local function hold()
    for _, lock in pairs(locks) do
        pcall(function()
            if lock.path then
                local slot = tracks[lock.path] and tracks[lock.path].slot
                if slot ~= lock.slot then lock.slot, lock.held = slot, nil end
                if not slot or slot.kind ~= lock.kind then return end
            end
            if not lock.slot then
                local world = FindFirstOf("WorldSettings")
                if valid(world) and (lock.held == nil or world.TimeDilation ~= lock.held) then
                    setScale(lock.value)
                    lock.held = applied
                end
            elseif valid(lock.slot.obj) then
                if lock.held == nil or read(lock.slot) ~= lock.held then
                    write(lock.slot, lock.value)
                    lock.held = read(lock.slot)
                end
            end
        end)
    end
end

-- Only accept the trainer's fixed scalar command format. No Lua evaluation.
local function apply(line)
    local factor = line:match('^%s*{%s*"cmd"%s*:%s*"set_speed"%s*,%s*"speed"%s*:%s*([%d%.]+)%s*}%s*$')
    if factor then
        factor = parseScale(factor)
        assert(factor >= 0.25, "Invalid speed")
        speed = factor
        if factor == 1 then
            setScale(1)
            speed, changedWorld, applied = nil, nil, nil
        end
        return
    end
    local op, rest = line:match('^{"op":"(%a+)",(.*)$')
    if op then line = "{" .. rest end
    local action, id, kind, value = line:match(
        '^{"type":"unity","action":"(%a+)","id":"([^"\\]*)","kind":"(%a*)","value":"([%w%.%+%-:]*)"}$')
    assert(action, "Invalid command")
    if op then
        local key = action .. ":" .. id
        if op == "unlock" then
            locks[key] = nil
        elseif action == "scale" then
            locks[key] = {value=parseScale(value)}
        elseif action == "path" then
            -- A saved lock can come before its object exists.
            if not tracks[id] then track(id) end
            locks[key] = {path=id, kind=kind, value=parse(kind, value)}
        else
            locks[key] = {slot=find(action, id, kind), value=parse(kind, value)}
        end
        return
    end
    if action == "view" then
        if view ~= id then view = id; scan() end
        return
    elseif action == "track" then
        -- Pinned rows are sent whichever tab is open.
        track(id, kind, value)
        return
    elseif action == "untrack" then
        tracks[id] = nil
        return
    end
    message = ""
    if action == "lookup" then
        assert(#id <= 128 and id:match("^[%w_\128-\255]+$"), "Enter a short class name")
        extraClass = id
        scan()
    elseif action == "scan" then
        scan()
    elseif action == "find" then
        search(value)
    elseif action == "filter" then
        filter(kind, value)
    elseif action == "clear" then
        found, job = {}, nil
    elseif action == "scale" then
        speed = nil
        setScale(parseScale(value))
    else
        local slot = find(action, id, kind)
        write(slot, parse(kind, value))
    end
end

-- The shortest text that reads back as the same value.
local function show(kind, value)
    if math.type(value) ~= "float" then return tostring(value) end
    if kind == "Float" then
        local text = ("%.7g"):format(value)
        return string.unpack("f", string.pack("f", tonumber(text))) == value and text or ("%.9g"):format(value)
    end
    local text = ("%.15g"):format(value)
    return tonumber(text) == value and text or ("%.17g"):format(value)
end

local function snapshot()
    local rows, sent, count = {}, {}, 0
    local function emit(slot, path)
        if not valid(slot.obj) then return end
        local group, id = path and "path" or slot.group, path or slot.id
        local key = group .. id
        if sent[key] or count >= MAX_ROWS or not valid(slot.obj) then return end
        local ok, value = pcall(read, slot)
        if not ok or type(value) ~= "boolean" and type(value) ~= "number" then return end
        sent[key] = true
        count = count + 1
        local last, previous = rawget(slot, "last"), "null"
        if group == "match" and last then
            if slot.kind == "Bool" then last = last == 1 end
            previous = quote(show(slot.kind, last))
        end
        rows[count] = ('{"id":%s,"group":%s,"owner":%s,"className":%s,"instance":%d,"name":%s,"kind":%s,"value":%s,"previous":%s}')
            :format(quote(id), quote(group), quote(slot.owner), quote(slot.className),
                slot.instance, quote(slot.name), quote(slot.kind), quote(show(slot.kind, value)), previous)
    end
    for path, entry in pairs(tracks) do
        if entry.slot then emit(entry.slot, path) end
    end
    for _, lock in pairs(locks) do
        if lock.slot and not lock.path then emit(lock.slot) end
    end
    if view == "" or view == "match" then
        for i = 1, math.min(#found, SHOWN) do emit(found[i]) end
    end
    if view ~= "match" then
        for _, slot in pairs(slots) do emit(slot) end
        if count >= MAX_ROWS then message = "Snapshot limited to 4096 properties." end
    end
    table.sort(rows)
    local world = FindFirstOf("WorldSettings")
    return ('{"type":"unreal","unreal":{"scale":%s,"rows":[%s],"message":%s,"matches":%d,"searching":%s}}')
        :format(valid(world) and world.TimeDilation or 1, table.concat(rows, ","), quote(message),
            #found, tostring(job ~= nil))
end

-- Never touch objects of a level which is being torn down.
local nextScan = 0
if RegisterLoadMapPreHook then
    pcall(RegisterLoadMapPreHook, function()
        for key, lock in pairs(locks) do
            if lock.path then lock.slot, lock.held = nil, nil
            elseif lock.slot and not lock.slot.persistent then locks[key] = nil end
        end
        for _, entry in pairs(tracks) do
            if entry.slot and not entry.slot.persistent then entry.slot = nil end
        end
        bindSoon()
        local kept = {}
        for _, slot in ipairs(found) do
            if slot.persistent then kept[#kept+1] = slot end
        end
        slots, objects, found, job, nextScan = {}, {}, kept, nil, 0
        changedWorld, applied = nil, nil
    end)
end

local pending, closed
local nextFrame, lastSent = 0, 0
local delivered = os.time()

-- One unread message at a time. False while the trainer has not taken it.
local function publish(text)
    local unread = io.open(ipc .. "game.msg", "rb")
    if unread then unread:close(); return false end
    local file = io.open(ipc .. "game.tmp", "wb")
    if not file then return false end
    file:write(token, "\n", text)
    file:close()
    if not os.rename(ipc .. "game.tmp", ipc .. "game.msg") then return false end
    lastSent, delivered = TICKS, os.time()
    return true
end

local function receive()
    local text = readFile(ipc .. "trainer.msg")
    if not text or not os.remove(ipc .. "trainer.msg") then return {} end
    local lines = {}
    for line in text:gmatch("[^\n]+") do lines[#lines+1] = line end
    if table.remove(lines, 1) ~= token then return {} end
    return lines
end

local function step()
    if closed then return true end
    TICKS = TICKS + 1
    -- The trainer removes the session file on disconnect. One that stopped
    -- reading has crashed: give up its locks.
    if TICKS % BEAT == 0 and readFile(ipc .. "session") ~= token
        or pending and not publish(pending) and os.time() - delivered > 15 then
        closed = true
        locks = {}
        restore()
        return true
    end
    if pending and lastSent == TICKS then pending = nil end
    local due = TICKS >= nextFrame
    local success, result = pcall(function()
        local problem
        -- Lock commands do not need an immediate snapshot. Edits do.
        for _, line in ipairs(receive()) do
            due = due or not line:find('^{"op"')
            local done, reason = pcall(apply, line)
            if not done then problem = tostring(reason):gsub("^.-main%.lua:%d+: ", "") end
        end
        if TICKS >= nextScan and view ~= "match" and view ~= "none" then
            nextScan = TICKS + SCAN
            scan()
        end
        if work() or bind() then due = true end
        message = problem or message
        hold()
        if speed then pcall(setScale, speed) end
        if due and not pending then
            nextFrame = TICKS + FRAME
            return snapshot()
        end
    end)
    if not success then
        message = tostring(result)
        result = '{"type":"error","message":' .. quote(message) .. '}'
    end
    if result then pending = result
    elseif not pending and TICKS - lastSent > BEAT then publish('{"type":"beat"}') end
    return false
end

-- Mixing LoopAsync with game-thread callbacks can corrupt the Lua state
-- (UE4SS issue 1493), so everything runs on the game thread if possible.
if LoopInGameThreadWithDelay then
    local handle
    handle = LoopInGameThreadWithDelay(40, function()
        if step() and CancelDelayedAction then CancelDelayedAction(handle) end
    end)
else
    local busy
    LoopAsync(40, function()
        if not busy and not closed then
            busy = true
            ExecuteInGameThread(function() pcall(step); busy = false end)
        end
        return closed
    end)
end
