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
    UInt32Property="UInt", UInt16Property="UShort", ByteProperty="Byte", UInt64Property="Long",
    FloatProperty="Float", DoubleProperty="Double", BoolProperty="Bool",
}
local RANGES = {
    Int={-2147483648, 2147483647}, Long={math.mininteger, math.maxinteger},
    Short={-32768, 32767}, SByte={-128, 127}, UInt={0, 4294967295},
    UShort={0, 65535}, Byte={0, 255},
}
-- Classes searched by value, in the order of their results. The game's own plain
-- objects, such as managers, come after them and those of LATE at the end.
local SEARCHED = {"GameInstance", "Subsystem", "UserWidget", "AttributeSet", "SaveGame",
    "PlayerState", "PlayerController", "GameStateBase", "Pawn", "Actor", "ActorComponent"}
local LATE = {"DataAsset", "Widget", "AnimInstance"}
local TEMPLATE = 0x30 -- RF_ClassDefaultObject and RF_ArchetypeObject
-- References are followed this far from the objects of the player.
local STEPS = 3
-- The lists of the tabs stop at MAX_ROWS. A search looks at everything, records
-- up to MAX_FOUND matches and sends the first SHOWN.
local MAX_OBJECTS, MAX_ROWS, MAX_FOUND, SHOWN = 128, 4096, 200000, 2000
-- Structs are opened this many levels deep. The tabs leave out the last two and
-- read this much of one list, one map and all lists and maps of an object.
local DEPTH, LIST, MAP, ROOM = 5, 256, 1024, 4096
local LARGE = 256 -- Maps with more entries are read by key in a search
local BUDGET = 0.016 -- Seconds of search work per frame
local GONE = "This entry no longer exists. Scan again."

local function set(text)
    local names = {}
    for name in text:gmatch("%S+") do names[name] = true end
    return names
end

-- Types, assets and other content. They hold no progress, only slow a scan down.
local CONTENT = set[[
    Field Package Texture MaterialInterface MaterialExpression MaterialFunctionInterface SoundBase
    SoundNode StreamableRenderAsset StaticMesh SkeletalMesh SkinnedAsset AnimationAsset AnimNotify
    AnimNotifyState WidgetTree DataTable CurveBase World Level BTNode BlueprintFunctionLibrary]]
-- Modules of the engine and its plugins, as name or start of a name. Only
-- their plain numbers are read, not their lists, maps and structs.
local ENGINE = set[[
    AIModule ActorSequence AdvancedWidgets AssetRegistry AssetTags CableComponent CinematicCamera
    Constraints ContextualAnimation ControlRig CoreOnline CoreUObject CustomMeshComponent DataRegistry
    DeveloperSettings Engine EngineCameras EngineMessages EngineSettings EnhancedInput EyeTracker
    FieldNotification FieldSystemEngine Foliage FullBodyIK GameFeatures GameplayCameras GameplayTags
    GameplayTasks HeadMountedDisplay ISMPool InputCore InteractiveToolsFramework LevelSequence MRMesh
    MeshDescription ModularGameplay MotionWarping MoviePlayer NavCorridor NavigationSystem NetCore
    Overlay PacketHandler Paper2D PhysicsCore PoseSearch ProceduralMeshComponent PropertyPath Renderer
    Serialization SignificanceManager SmartObjectsModule SoundFields Synthesis TemplateSequence
    TimeManagement TraceUtilities UMG VectorVM Water WaveTable]]
local FAMILIES = {"ACL", "Android", "Anim", "Apple", "Audio", "Chaos", "Clothing", "Compute", "Dataflow",
    "Datasmith", "Geometry", "Hair", "Image", "ImgMedia", "Interchange", "Iris", "Json", "Landscape",
    "LiveLink", "Material", "Media", "Metasound", "MovieRender", "MovieScene", "NNE", "Niagara",
    "OnlineSubsystem", "Optimus", "RigLogic", "RigVM", "Skeletal", "Slate", "StateTree", "Streamline",
    "TypedElement"}
local function fromEngine(full)
    local module = full:match("/Script/([%w_]+)")
    if not module then return false end
    if ENGINE[module] == nil then
        ENGINE[module] = false
        for _, start in ipairs(FAMILIES) do
            if module:sub(1, #start) == start then ENGINE[module] = true; break end
        end
    end
    return ENGINE[module]
end

local extraClass
local slots, listed, objects, serial = {}, {}, {}, 0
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

-- Blueprint structs add a number and an ID to the names of their fields.
local function plain(name)
    return (name:gsub("_%d+_(%x+)", function(id) return #id == 32 and "" or nil end))
end

-- What to read of a class or struct: its own properties first, then those it
-- inherits. An item is a value, or a `box`: a list or a map. Structs are opened
-- in place, so their items share the same `from`.
local layouts = {}
local structOf

local function addStruct(list, struct, from, left)
    local full = struct:GetFullName()
    local engine = fromEngine(full)
    if engine and left < DEPTH then return end
    -- Every actor and component has these network and input settings.
    local common = full:find("/Script/Engine.Actor$") or full:find("/Script/Engine.ActorComponent$")
    struct:ForEachProperty(function(prop)
        local key = prop:GetFName():ToString()
        local type = prop:GetClass():GetFName():ToString()
        local item = {from=from, key=key, kind=KINDS[type], engine=engine, left=left - 1,
            name=(from and from.name .. "." or "") .. plain(key), order=("%04d"):format(#list + 1)}
        if item.kind then
            -- Engine switches would bury the values of the game.
            if not (engine and item.kind == "Bool") and (not common or key == "CustomTimeDilation") then
                list[#list+1] = item
            end
        elseif engine then
            return
        elseif type == "StructProperty" and left > 0 then
            pcall(function()
                local inner = prop:GetStruct()
                repeat
                    addStruct(list, inner, item, left - 1)
                    inner = inner:GetSuperStruct()
                until not valid(inner)
            end)
        elseif type == "ArrayProperty" then
            pcall(function()
                local inner = prop:GetInner()
                local of = inner:GetClass():GetFName():ToString()
                item.box, item.element = "list", KINDS[of]
                if of == "StructProperty" and left > 0 then item.fields = structOf(inner:GetStruct(), left - 1) end
                if item.element or item.fields and #item.fields > 0 then list[#list+1] = item end
            end)
        elseif type == "MapProperty" or type == "SetProperty" then
            -- UE4SS does not tell the types of a map or set. Its values do.
            item.box = type == "MapProperty" and "map" or "set"
            list[#list+1] = item
        elseif type == "ObjectProperty" and list.links then
            list.links[#list.links+1] = key
        end
    end)
end

function structOf(struct, left)
    local key = struct:GetFullName() .. left
    local list = layouts[key]
    if not list then
        list = {}
        layouts[key] = list
        repeat
            addStruct(list, struct, nil, left)
            struct = struct:GetSuperStruct()
        until not valid(struct)
    end
    return list
end

-- `links` are its references to other objects. `own` marks a class of the game.
local function layoutOf(class)
    local full = class:GetFullName()
    local layout = layouts[full]
    if layout then return layout end
    layout = {links={}, bases={}, own=not fromEngine(full)}
    layouts[full] = layout
    while valid(class) do
        layout.bases[class:GetFName():ToString()] = true
        pcall(addStruct, layout, class, nil, DEPTH)
        class = class:GetSuperStruct()
    end
    for name in pairs(layout.bases) do layout.content = layout.content or CONTENT[name] end
    for _, name in ipairs(LATE) do layout.content = layout.content or layout.bases[name] end
    return layout
end

-- A node is an item of one place in memory: below a list or map it says which
-- entry. `up` is the entry an item was found in. Objects of a class share nodes.
local function childOf(node, item)
    node.kids = node.kids or {}
    local child = node.kids[item]
    if not child then
        child = {from=item.from and childOf(node, item.from) or node, key=item.key, kind=item.kind, box=item.box,
            name=node.name .. "." .. item.name, order=node.order .. "." .. item.order}
        node.kids[item] = child
    end
    return child
end

local function nodeOf(item, up)
    if not up then return item end
    local box = nodeOf(up.item, up.up)
    box.kids = box.kids or {}
    local node = box.kids[up.key]
    if not node then
        node = {from=box, kind=up.kind}
        if box.box == "list" then
            node.index, node.name = up.key, box.name .. "[" .. up.key .. "]"
            node.order = ("%s[%04d]"):format(box.order, up.key)
        else
            box.count = (box.count or 0) + 1
            node.label, node.raw, node.name = up.key, up.raw, box.name .. up.key
            node.order = ("%s[%05d]"):format(box.order, box.count)
        end
        box.kids[up.key] = node
    end
    return item and childOf(node, item) or node
end

-- How a map key is shown, and the key itself if `Find` takes it. The entries of
-- a set are numbered, as they have no other name.
local function labelOf(key, box, at)
    if box.box == "set" then return "{" .. at - 1 .. "}" end
    local enum = "Enum_" .. box.key .. "_Key"
    _G[enum] = nil
    local raw = key:get()
    local what = type(raw)
    if what == "number" then
        -- Reading an enum makes UE4SS list its names in a global.
        local names = _G[enum]
        if type(names) == "table" then
            if not box.enum then
                box.enum, box.names = {}, 0
                for name, value in pairs(names) do
                    box.enum[value], box.names = name:match("([^:]+)$"), box.names + 1
                end
            end
            if box.enum[raw] then return '["' .. box.enum[raw] .. '"]', raw end
        end
        return "[" .. tostring(raw) .. "]", raw
    elseif what == "boolean" then
        return "[" .. tostring(raw) .. "]"
    end
    what = raw:type()
    if what == "FName" then return '["' .. raw:ToString() .. '"]', raw end
    local text
    if what == "FString" then
        text = raw:ToString()
        return '["' .. text .. '"]', text
    elseif what == "UScriptStruct" then text = raw.TagName:ToString() -- Gameplay tags
    else text = raw:GetFName():ToString() end
    return '["' .. text .. '"]'
end

-- What to read of the current object: `room` is the number of entries left, and
-- `lowest` the last level of structs. A search has `defer(item, up, first)` to go
-- on with a long list or map in another frame.
local limits = {room=0, lowest=0}
local started = 0 -- When the work of this frame began
local function late() return os.clock() - started > BUDGET end

-- Whether a map or set can hold numbers, and if they are inside structs.
local function holds(value, box)
    local what = type(value)
    local struct = what ~= "number" and what ~= "boolean"
    return not struct or box.left >= 0 and value:type() == "UScriptStruct", struct
end

-- Up to `limit` entries of a map or set, and the number of the next one if there is
-- one. The callback of `ForEach` must return true or nothing: UE4SS breaks on false.
local function entriesOf(map, box, first, limit)
    local list, at, more = {}, 0, nil
    if limit < 1 or #map == 0 then return list end
    map:ForEach(function(key, value)
        at = at + 1
        if at < first then return end
        if #list >= limit then more = at; return true end
        value = (value or key):get()
        local useful, struct = holds(value, box)
        if not useful then return true end
        local known, label, raw = pcall(labelOf, key, box, at)
        if not known then return true end
        list[#list+1] = {label=label, raw=raw, value=value, struct=struct, at=at}
        -- Every read of an enum lists all its names again.
        if box.names then limit = math.min(limit, 1 + 20000 // box.names) end
    end)
    return list, more
end

-- All keys of a map, if they are plain numbers or text. `ForEach` always starts at
-- the first entry, so going on with a large map that way takes ever longer.
local function keysOf(map, box)
    local keys = {}
    map:ForEach(function(key, value)
        if not keys[1] then
            if not holds(value:get(), box) then return true end
            -- Every read of an enum lists all its names again.
            if not pcall(labelOf, key, box) or box.names then keys = nil; return true end
        end
        local raw = key:get()
        if type(raw) ~= "number" then
            local what = type(raw) ~= "boolean" and raw:type()
            raw = what == "FString" and raw:ToString() or what == "FName" and raw or nil
        end
        if raw == nil then keys = nil; return true end
        keys[#keys+1] = raw
    end)
    return keys
end

local function kindOf(value)
    return type(value) == "boolean" and "Bool" or math.type(value) == "integer" and "Long" or "Double"
end

local function get(from, key) return from[key] end
-- Only for objects: a property can have the name of a UE4SS function. For structs
-- UE4SS answers with something else.
local function property(obj, key) return obj:GetPropertyValue(key) end

local function inside(base, from)
    if not from then return base end
    return inside(base, from.from)[from.key]
end

-- Calls visit(kind, value, item, up) for all values of an object or struct.
local walk
local function walkBox(box, item, visit, up, first)
    local here, defer = {item=item, up=up}, limits.defer
    local fields
    local function open(value, struct, label, raw)
        here.key, here.raw, here.kind = label, raw, nil
        if struct then
            -- All entries have the same type.
            fields = fields or structOf(value, item.left)
            walk(value, fields, visit, here)
        else
            here.kind = kindOf(value)
            visit(here.kind, value, nil, here)
        end
        return struct and #fields == 0
    end
    local keys = type(first) == "table" and first
        or not first and defer and item.box == "map" and #box > LARGE and keysOf(box, item)
    if keys then
        for i = keys.at or 1, #keys do
            if i > (keys.at or 1) and i % 8 == 0 and late() then keys.at = i; return defer(item, up, keys) end
            local raw = keys[i]
            local known, value = pcall(function() return box:Find(raw):get() end)
            if known then
                local text = type(raw) == "number" and tostring(raw)
                    or '"' .. (type(raw) == "string" and raw or raw:ToString()) .. '"'
                local _, struct = holds(value, item)
                if open(value, struct, "[" .. text .. "]", raw) then return end
            end
        end
        return
    end
    first = first or 1
    if item.box == "list" then
        for i = first, defer and #box or math.min(#box, LIST, limits.room) do
            if defer and i > first and (item.fields or i % 16 == 0) and late() then return defer(item, up, i) end
            limits.room = limits.room - 1
            here.key, here.kind = i - 1, item.element
            if item.element then visit(item.element, box[i], nil, here)
            else walk(box[i], item.fields, visit, here) end
        end
        return
    end
    local entries, more = entriesOf(box, item, first, math.min(MAP, limits.room))
    for i, entry in ipairs(entries) do
        if defer and i > 1 and late() then return defer(item, up, entry.at) end
        limits.room = limits.room - 1
        if open(entry.value, entry.struct, entry.label, entry.raw) then return end
    end
    if more and defer then defer(item, up, more) end
end

function walk(base, list, visit, up)
    local from, ok, holder = nil, true, base
    local take = up and get or property
    for _, item in ipairs(list) do
        if item.from ~= from then
            from = item.from
            ok, holder = pcall(inside, base, from)
            take = (from or up) and get or property
        end
        if ok and item.left >= limits.lowest then
            local known, value = pcall(take, holder, item.key)
            if not known then value = nil end
            if item.kind and value ~= nil then visit(item.kind, value, item, up)
            elseif value and limits.room > 0 then pcall(walkBox, value, item, visit, up) end
        end
    end
end

-- Structs, lists and maps which were already opened, so that values next to
-- each other are quick to read. Only valid while the game waits for this mod.
local memo

local function entryOf(map, node)
    if node.raw ~= nil then return map:Find(node.raw) end
    local known, at = memo and memo[map], 0
    if not known then
        known = {}
        map:ForEach(function(key, value)
            at = at + 1
            local label = labelOf(key, node.from, at)
            known[label] = value or key
            if not memo and label == node.label then return true end
        end)
        if memo then
            memo[map] = known
            -- Opening a large map must not use up the frame before anything is read.
            if not memo.opened then memo.opened, started = true, os.clock() end
        end
    end
    return assert(known[node.label], GONE)
end

local function fetch(obj, node)
    if not node then return obj end
    local known = memo and memo[obj]
    if known and known[node] then return known[node] end
    local base, value = fetch(obj, node.from), nil
    if node.index then
        -- Reading behind the end would make the game's list longer.
        assert(node.index < #base, GONE)
        value = base[node.index + 1]
    elseif node.label then
        value = entryOf(base, node):get()
    else
        value = (node.from and get or property)(base, node.key)
    end
    if memo and not node.kind then
        memo[obj] = known or {}
        memo[obj][node] = value
    end
    return value
end

-- A slot is one value (`item`) of an object (`at`). A search can hold many of
-- them, so they share both and make their ID when it is needed.
local SLOT = {__index=function(slot, key)
    if key == "id" then return ("%06d:%s"):format(slot.at.instance, slot.item.order) end
    local value = rawget(slot, "item")[key]
    if value == nil then value = rawget(slot, "at")[key] end
    return value
end}

local function read(slot) return fetch(slot.obj, slot.item) end

local function write(slot, value)
    local node = slot.item
    local base = fetch(slot.obj, node.from)
    if node.index then
        assert(node.index < #base, GONE)
        base[node.index + 1] = value
    elseif node.label then
        local entry = entryOf(base, node)
        local last = entry:get()
        local store = function(number) entry:set(number) end
        if node.from.box == "set" then
            if last == value then return end
            assert(not base:Contains(value), "The set already holds this value")
            -- A set finds its entries by their value. The new one takes the free place.
            store = function(number)
                base:Remove(entryOf(base, node):get())
                base:Add(number)
            end
        end
        store(value)
        -- The size of its type is unknown, but shows when the number is cut off.
        if math.type(last) == "integer" and read(slot) ~= value then
            store(last)
            error("Number out of range")
        end
    elseif node.from then
        base[node.key] = value
    else
        base:SetPropertyValue(node.key, value)
    end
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

local function describe(obj, class, group)
    local full = obj:GetFullName()
    return {obj=obj, group=group, owner=obj:GetFName():ToString(), className=class:GetFName():ToString(),
        instance=identify(obj, full),
        -- These outlive a level change.
        persistent=full:find("/Engine/Transient", 1, true) ~= nil}
end

-- Flags count as 0 and 1. Nothing for values which are not numbers.
local function numeric(value)
    if type(value) == "boolean" then return value and 1 or 0 end
    if type(value) == "number" and value == value then return value end
end

-- Where an item was found, for later. The original changes while its list is read.
local function copyOf(up)
    return up and {item=up.item, up=copyOf(up.up), key=up.key, raw=up.raw, kind=up.kind}
end

-- Adds the values of an object for which keep(kind, number, engine) is true.
-- With later(resume), it reads whole lists and maps, in as many frames as needed.
local function slotsOf(obj, group, keep, list, later)
    local class = obj:GetClass()
    local layout = layoutOf(class)
    if #layout == 0 then return end
    local at
    local function visit(kind, value, item, up)
        local number = numeric(value)
        if number and keep(kind, number, item and item.engine) then
            at = at or describe(obj, class, group)
            list[#list+1] = setmetatable({at=at, item=nodeOf(item, up), last=number}, SLOT)
        end
    end
    limits = {room=ROOM, lowest=DEPTH - 4}
    if later then
        local whole = {room=math.huge, lowest=-1}
        function whole.defer(item, up, first)
            local path = copyOf(up)
            later(function()
                if not valid(obj) then return end
                limits = whole
                walkBox(fetch(obj, nodeOf(item, path)), item, visit, path, first)
            end)
        end
        limits = whole
    end
    walk(obj, layout, visit)
end

-- The objects which usually hold a game's state.
local function globals()
    local list, known, controller = {}, {}, nil
    local function add(obj)
        if not valid(obj) or #list > MAX_OBJECTS then return end
        local address = obj:GetAddress()
        if not known[address] then
            known[address] = true
            list[#list+1] = obj
        end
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
    -- The engine's own subsystems hold no state of the game.
    for _, class in ipairs({"GameInstanceSubsystem", "LocalPlayerSubsystem", "WorldSubsystem"}) do
        for _, obj in ipairs(FindAllOf(class) or {}) do
            if valid(obj) and layoutOf(obj:GetClass()).own then add(obj) end
        end
    end
    -- Many games keep their state in managers and components of these objects.
    local first = 1
    for _ = 1, 2 do
        local last = #list
        for i = first, last do
            for _, link in ipairs(layoutOf(list[i]:GetClass()).links) do
                pcall(function()
                    local obj = property(list[i], link)
                    if not valid(obj) then return end
                    local layout = layoutOf(obj:GetClass())
                    if layout.own and not layout.content and not layout.bases.Actor then add(obj) end
                end)
            end
        end
        first = last + 1
    end
    return list
end

local function scan()
    local list, seen = {}, {}
    local count, limited = 0, false
    local function fits() return #list < MAX_ROWS end
    local function inspect(obj, group)
        if not valid(obj) then return end
        local key = group .. obj:GetFullName()
        if seen[key] then return end
        if count >= MAX_OBJECTS then limited = true; return end
        seen[key] = true
        count = count + 1
        -- One object which cannot be read must not hide the others.
        pcall(slotsOf, obj, group, fits, list)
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
    slots, listed = {}, list
    for _, slot in ipairs(list) do slots[slot.group .. slot.id] = slot end
    if limited then message = "Showing the first 128 objects. Try a more specific class." end
end

-- Matches what a game displays: 100 finds 99.6 and 25.5 finds 25.52.
local function target(text)
    local number = assert(tonumber(text), "Enter a number")
    local decimals = text:match("%.(%d+)$")
    return number, 0.5 * 10 ^ -(decimals and #decimals or 0)
end

-- What a scan keeps: "any" value, an "exact" number or a change since the last
-- scan. Results remember their value in `last`.
local COMPARE = {
    any=function() return true end,
    increased=function(_, now, last) return now > last end,
    decreased=function(_, now, last) return now < last end,
    changed=function(_, now, last) return now ~= last end,
    unchanged=function(_, now, last) return now == last end,
}
local function goal(mode, text)
    if COMPARE[mode] then return COMPARE[mode] end
    assert(mode == "exact", "Invalid command")
    local number, tolerance = target(text)
    return function(kind, now)
        if kind == "Bool" then return false end
        return RANGES[kind] and now == number or not RANGES[kind] and math.abs(now - number) <= tolerance
    end
end

-- Where the results of a class belong, or false if it holds no progress: types,
-- assets and everything else that is part of the engine.
local function rankOf(class)
    local bases, own, content = {}, not fromEngine(class:GetFullName()), nil
    while valid(class) do
        local name = class:GetFName():ToString()
        bases[name], content = true, content or CONTENT[name]
        class = class:GetSuperStruct()
    end
    for rank, name in ipairs(SEARCHED) do
        if bases[name] then return rank end
    end
    if not own or content then return false end
    for _, name in ipairs(LATE) do
        if bases[name] then return #SEARCHED + 2 end
    end
    return #SEARCHED + 1
end

-- A job has a queue of batches: calls visit(item) for all their items. A batch can
-- add items to the ones after it.
local function search(text)
    local any = text == ""
    local hit, queue, kept = goal(any and "any" or "exact", text), {}, {}
    local seen, ranks = {}, {}
    local function later(items, visit) queue[#queue+1] = {items=items, visit=visit} end
    -- Right after the current batch, so that the results stay in order.
    local function soon(resume) table.insert(queue, job.batch + 1, {items={resume}, visit=resume}) end
    local function keep(kind, number, engine)
        -- Positions and timers of the engine change all the time.
        return #kept < MAX_FOUND and not (any and engine) and hit(kind, number)
    end
    local function wanted(obj)
        if not valid(obj) then return end
        local class = obj:GetClass()
        local address = class:GetAddress()
        if ranks[address] == nil then ranks[address] = rankOf(class) end
        return ranks[address] and not obj:HasAnyFlags(TEMPLATE) and ranks[address]
    end
    -- True for an object which was not read before.
    local function inspect(obj)
        if #kept >= MAX_FOUND or not valid(obj) then return end
        local address = obj:GetAddress()
        if seen[address] then return end
        seen[address] = true
        pcall(slotsOf, obj, "match", keep, kept, soon)
        return true
    end

    -- The state of the player comes first: these objects and what they refer to.
    local near = {globals()}
    for step = 1, STEPS + 1 do
        near[step+1] = {}
        later(near[step], function(obj)
            if not inspect(obj) or step > STEPS then return end
            for _, link in ipairs(layoutOf(obj:GetClass()).links) do
                pcall(function()
                    local other = property(obj, link)
                    if wanted(other) then table.insert(near[step+1], other) end
                end)
            end
        end)
    end

    -- Then everything else. UE4SS neither stops nor resumes this loop, so it only
    -- collects the objects and the frames after it do the work.
    local all, ranked = {}, {}
    later({true}, function()
        -- Cleaning up after the last search must not make this frame even longer.
        collectgarbage("stop")
        local done = pcall(ForEachUObject, function(obj) all[#all+1] = obj end)
        collectgarbage("restart")
        if not done then message = "Not every object could be searched. Scan again." end
    end)
    later(all, function(obj)
        local rank = wanted(obj)
        if rank then table.insert(ranked[rank], obj) end
    end)
    for rank = 1, #SEARCHED + 2 do
        ranked[rank] = {}
        later(ranked[rank], inspect)
    end
    found, job = {}, {queue=queue, batch=1, at=0, kept=kept, any=any}
end

local function filter(mode, text)
    assert(not job, "The previous scan is still running")
    local hit, kept = goal(mode, text), {}
    job = {batch=1, at=0, kept=kept, queue={{items=found, visit=function(slot)
        if not valid(slot.obj) then return end
        local number, last = numeric(read(slot)), slot.last
        if number and hit(slot.kind, number, last) then
            slot.last = number
            kept[#kept+1] = slot
        end
    end}}}
end

-- True when a scan is done.
local function work()
    if not job then return end
    started, memo = os.clock(), {}
    repeat
        local batch = job.queue[job.batch]
        if not batch then
            -- A filter keeps no more than the search before it has found.
            if #job.kept >= MAX_FOUND and job.any ~= nil then
                message = job.any and "Only the first 200000 values were recorded, so the right one may be missing."
                    or "Stopped after 200000 matches. Change the value in game and scan again."
            end
            found, job, memo = job.kept, nil, nil
            return true
        end
        job.at = job.at + 1
        local item = batch.items[job.at]
        if item == nil then
            job.queue[job.batch] = false
            job.batch, job.at = job.batch + 1, 0
        else
            pcall(batch.visit, item)
        end
    until late()
    memo = nil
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

-- The results which the trainer knows, by ID.
local shown = {}
local function matchOf(id)
    if shown.list ~= found then
        shown = {list=found}
        for i = 1, math.min(#found, SHOWN) do shown[found[i].id] = found[i] end
    end
    return shown[id]
end

local function find(action, id, kind)
    local held = locks[action .. ":" .. id]
    local slot = slots[action .. id] or held and held.slot
    if action == "path" then slot = tracks[id] and tracks[id].slot end
    if not slot and action == "match" then slot = matchOf(id) end
    assert(slot and valid(slot.obj) and slot.kind == kind, "This value disappeared. Scan again.")
    return slot
end

-- Pinned values. Object names and numbers change with every start, so they are
-- found by names: [Object/]Class.Property, where a property can be followed by an
-- entry: Items[0].Count or Currency["Gold"]. " [2]" at the end means the second
-- object of this class.
-- Times are counted in 40 ms steps. os.clock is not wall time on every platform.
local TICKS, SCAN, BEAT = 0, 75, 25
local nextBind, bindDelay, round = 0, SCAN, 0

local function bindSoon()
    nextBind, bindDelay, round = 0, SCAN, round + 1
end

local function track(path, group, id)
    local rest, index = path:match("^(.*) %[(%d+)%]$")
    -- A map key can contain dots and slashes.
    local class, name = (rest or path):match("^([^%.]+)%.(.+)$")
    assert(class, "Enter a path such as BP_Hero_C.Health")
    local owner, short = class:match("^(.*)/([^/]+)$")
    local entry = {owner=owner, class=short or class, name=plain(name):lower(), index=tonumber(index) or 1}
    tracks[path] = entry
    if id and id ~= "" then
        -- Pinned from a list: this very object, until it is gone.
        entry.slot = slots[group .. id] or group == "match" and matchOf(id) or nil
        if entry.slot then return end
    end
    bindSoon()
end

-- The node of a value by its lowercase name.
local function seek(base, list, name, up)
    for _, item in ipairs(list) do
        local own = item.name:lower()
        if item.kind then
            if own == name then return nodeOf(item, up) end
        elseif name:sub(1, #own + 1) == own .. (item.box == "set" and "{" or "[") then
            local tail, here = name:sub(#own + 1), {item=item, up=up}
            local box = inside(base, item.from)[item.key]
            local value, fields, rest
            if item.box == "list" then
                local index, after = tail:match("^%[(%d+)%](.*)$")
                index = tonumber(index)
                if index and index < #box then
                    here.key, here.kind, rest = index, item.element, after
                    value, fields = box[index + 1], item.fields
                end
            else
                local entries, more = nil, 1
                repeat
                    entries, more = entriesOf(box, item, more, MAP)
                    for _, entry in ipairs(entries) do
                        if tail:sub(1, #entry.label) == entry.label:lower() then
                            here.key, here.raw, rest = entry.label, entry.raw, tail:sub(#entry.label + 1)
                            value = entry.value
                            if entry.struct then fields = structOf(value, item.left) else here.kind = kindOf(value) end
                            break
                        end
                    end
                until here.key or not more
            end
            if rest == "" and here.kind then return nodeOf(nil, here) end
            if fields and rest:sub(1, 1) == "." then
                local node = seek(value, fields, rest:sub(2), here)
                if node then return node end
            end
        end
    end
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
                                local class = obj:GetClass()
                                local ok, node = pcall(seek, obj, layoutOf(class), other.name)
                                if ok and node then
                                    left = left - 1
                                    if left == 0 then
                                        other.slot = setmetatable({at=describe(obj, class, "path"), item=node}, SLOT)
                                    end
                                end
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

-- The text of a JSON string, or nothing if it ends too early.
local ESCAPES = {b="\b", f="\f", n="\n", r="\r", t="\t"}
local function unquote(text)
    if (text:gsub("\\.", "")):find('["\\]') then return end
    return (text:gsub("\\(.)(%x?%x?%x?%x?)", function(c, hex)
        if c == "u" and #hex == 4 then return utf8.char(tonumber(hex, 16)) end
        return (ESCAPES[c] or c) .. hex
    end))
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
    local mode, number = line:match(
        '^%s*{%s*"cmd"%s*:%s*"value_scan"%s*,%s*"mode"%s*:%s*"([%l_]+)"%s*,%s*"value"%s*:%s*"([%w%.%+%-]*)"%s*}%s*$')
    if mode then
        message = ""
        if mode == "clear" then found, job = {}, nil
        elseif mode == "unknown" then search("")
        elseif mode == "exact_value" then
            assert(number ~= "", "Enter a number")
            search(number)
        else filter(mode, number) end
        return
    end
    local op, rest = line:match('^{"op":"(%a+)",(.*)$')
    if op then line = "{" .. rest end
    local action, id, kind, value = line:match(
        '^{"type":"unity","action":"(%a+)","id":"(.*)","kind":"(%a*)","value":"([%w%.%+%-:]*)"}$')
    id = action and unquote(id)
    assert(id, "Invalid command")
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
    elseif action == "scale" then
        speed = nil
        setScale(parseScale(value))
    else
        local slot = find(action, id, kind)
        write(slot, parse(kind, value))
    end
end

-- The shortest text that reads back as the same value.
local function narrow(value) return (string.unpack("f", string.pack("f", value))) end
local function show(kind, value)
    if math.type(value) ~= "float" then return tostring(value) end
    if kind ~= "Float" then
        local text = ("%.15g"):format(value)
        if tonumber(text) == value then return text end
        -- Maps do not tell whether they hold floats, but 0.10000000149 is one.
        if narrow(value) ~= value then return ("%.17g"):format(value) end
    end
    local text = ("%.7g"):format(value)
    return narrow(tonumber(text)) == value and text or ("%.9g"):format(value)
end

-- A long list takes a few milliseconds of a frame, so it is sent less often.
local FRAME, LONG = 9, 500
local interval = FRAME
local function snapshot()
    local rows, sent, count = {}, {}, 0
    memo = {}
    local function emit(slot, path)
        if count >= MAX_ROWS or not valid(slot.obj) then return end
        -- Only the value of a row changes. Thousands of rows need to be quick.
        local key, head = rawget(slot, "key"), rawget(slot, "head")
        if path or not key then
            local group, id = path and "path" or slot.group, path or slot.id
            key = group .. id
            head = ('{"id":%s,"group":%s,"owner":%s,"className":%s,"instance":%d,"name":%s,"kind":%s,"value":"')
                :format(quote(id), quote(group), quote(slot.owner), quote(slot.className),
                    slot.instance, quote(slot.name), quote(slot.kind))
            if not path then slot.key, slot.head = key, head end
        end
        if sent[key] then return end
        local ok, value = pcall(read, slot)
        if not ok or type(value) ~= "boolean" and type(value) ~= "number" then return end
        sent[key] = true
        count = count + 1
        local last, previous = rawget(slot, "last"), "null"
        if not path and slot.group == "match" and last then
            if slot.kind == "Bool" then last = last == 1 end
            previous = '"' .. show(slot.kind, last) .. '"'
        end
        rows[count] = head .. show(slot.kind, value) .. '","previous":' .. previous .. "}"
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
        for _, slot in ipairs(listed) do emit(slot) end
        if count >= MAX_ROWS then message = "Snapshot limited to 4096 properties." end
    end
    memo = nil
    interval = count > LONG and 3 * FRAME or FRAME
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
        slots, listed, objects, found, job, nextScan = {}, {}, {}, kept, nil, 0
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

-- A scan is worked on in every frame, if this UE4SS can do that.
local hurry, finished
local function rush()
    if hurry or not job or not LoopInGameThreadWithDelay or not CancelDelayedAction then return end
    hurry = LoopInGameThreadWithDelay(1, function()
        if job and not closed then finished = work() or finished end
        if hurry and (not job or closed) then
            CancelDelayedAction(hurry)
            hurry = nil
        end
    end)
end

local function step()
    if closed then return true end
    TICKS, memo = TICKS + 1, nil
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
        rush()
        if not hurry then finished = work() or finished end
        if bind() or finished then due, finished = true, nil end
        message = problem or message
        hold()
        if speed then pcall(setScale, speed) end
        if due and not pending then
            local result = snapshot()
            nextFrame = TICKS + interval
            return result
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
