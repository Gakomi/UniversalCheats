-- UE4SS stand-ins; run the installed mod with stock Lua and its file mailbox.
-- They copy its traps: reading behind the end of a list makes the list longer,
-- ForEach breaks if its callback returns false, ForEachUObject cannot be stopped
-- and also has the templates of all classes, GetPropertyValue is only right for
-- objects, and numbers which are too large are cut off without an error.
local function name(s)
    return {type=function() return "FName" end, ToString=function() return s end}
end
local function yes() return true end

local addresses = 0
-- Fields are {name, property class, inner type}. `inner` is a struct or a class name.
local function class(label, super, fields, module)
    addresses = addresses + 1
    local self, address = {fields=fields or {}, super=super}, addresses
    self.IsValid, self.GetFName = yes, function() return name(label) end
    self.GetAddress = function() return address end
    self.GetFullName = function() return "Class /Script/" .. (module or "Mock") .. "." .. label end
    self.GetSuperStruct = function() return super end
    self.is = function(other) return label == other or super ~= nil and super.is(other) end
    local function property(field, kind, inner)
        return {
            GetFName=function() return name(field) end,
            GetClass=function() return {GetFName=function() return name(kind) end} end,
            GetStruct=function() return inner end,
            GetInner=function()
                if type(inner) == "string" then return property("Inner", inner) end
                return property("Inner", "StructProperty", inner)
            end,
        }
    end
    self.ForEachProperty = function(_, visit)
        for _, field in ipairs(self.fields) do visit(property(field[1], field[2], field[3])) end
    end
    return self
end

local all, sweeps = {}, 0
local function object(type, label, values, flags)
    addresses = addresses + 1
    local address = addresses
    values.IsValid, values.GetClass = yes, function() return type end
    values.GetAddress = function() return address end
    values.GetFullName = function() return label end
    values.GetFName = function() return name(label) end
    values.HasAnyFlags = function(_, wanted) return (flags or 0) & wanted ~= 0 end
    values.GetPropertyValue = function(self, key) return self[key] end
    values.SetPropertyValue = function(self, key, new) self[key] = new end
    all[#all+1] = values
    return values
end

-- A struct value. It answers for its type as well.
local function value(struct, fields)
    fields.type = function() return "UScriptStruct" end
    fields.GetPropertyValue = function() return {} end
    return setmetatable(fields, {__index=struct})
end

local grown = false
local function listOf(items)
    local function reach(i)
        if i < 1 then error("TArray index out of range.") end
        while #items < i do grown = true; items[#items+1] = 0 end
    end
    return setmetatable({}, {
        __len=function() return #items end,
        __index=function(_, i)
            if i == "drop" then return function() items[#items] = nil end end
            reach(i)
            return items[i]
        end,
        __newindex=function(_, i, new) reach(i); items[i] = new end,
    })
end
local function list(...) return listOf({...}) end

-- `entries` are {key, value}. `enum` is {property name, names of the numbers}.
local function map(entries, enum)
    local function param(entry, at)
        return {
            get=function()
                if at == 1 and enum then _G["Enum_" .. enum[1] .. "_Key"] = enum[2] end
                return entry[at]
            end,
            set=function(_, new)
                -- Whole numbers of this map have 32 bits.
                if math.type(new) == "integer" then new = string.unpack("i4", string.pack("I4", new & 0xffffffff)) end
                entry[at] = new
            end,
        }
    end
    local self = {}
    function self:ForEach(visit)
        for _, entry in ipairs(entries) do
            local stop = visit(param(entry, 1), param(entry, 2))
            assert(stop ~= false, "attempt to call a nil value")
            if stop then break end
        end
    end
    local places = {}
    local function plain(key) return type(key) == "table" and key.ToString() or key end
    for _, entry in ipairs(entries) do places[plain(entry[1])] = entry end
    function self:Find(key)
        return param(places[plain(key)] or error("Map key not found."), 2)
    end
    function self:drop() places[plain(table.remove(entries)[1])] = nil end
    return setmetatable(self, {__len=function() return #entries end})
end

-- A set finds an entry by its value, so changing one in place breaks it.
local function setOf(...)
    local items, self = {...}, {}
    local function find(item)
        for i, other in pairs(items) do if other == item then return i end end
    end
    function self:ForEach(visit)
        for i = 1, #items do
            if visit({get=function() return items[i] end, set=function() error("broken set") end}) then break end
        end
    end
    function self:Contains(item) return find(item) ~= nil end
    function self:Remove(item) self.free = find(item); items[self.free] = false end
    function self:Add(item)
        if not find(item) then items[self.free or #items+1] = item end
        self.free = nil
    end
    return setmetatable(self, {__len=function() return #items end})
end

local base = class("Object", nil, nil, "CoreUObject")
local function engine(label, super, fields) return class(label, super or base, fields, "Engine") end
local GameInstance, Actor, Component = engine("GameInstance"), engine("Actor"), engine("ActorComponent")
local Pawn, Subsystem = engine("Pawn", Actor), engine("Subsystem")
local WorldSettings = engine("WorldSettings", Actor)
local world = object(WorldSettings, "WorldSettings", {TimeDilation=1})

local held, finish = nil, function() end
if arg[3] == "containers" then
    local Amount = class("CurrencyInfo", class("CurrencyBase", nil, {{"Amount", "IntProperty"}}), {{"Id", "IntProperty"}})
    local Deep = class("Deep", nil, {{"Karma_5_0123456789ABCDEF0123456789ABCDEF", "IntProperty"}})
    local Wallet = class("Wallet", nil, {{"Inner", "StructProperty", Deep}, {"History", "ArrayProperty", "IntProperty"}})
    local Shop = class("Shop", nil, {{"Prices", "ArrayProperty", "IntProperty"}})
    local function amount(id, n) return value(Amount, {Id=id, Amount=n}) end
    local text = {type=function() return "FString" end, ToString=function() return "a/b.\"c\"" end}

    local Manager = class("DsWalletManager", base, {{"Karma", "IntProperty"}})
    local manager = object(Manager, "DsWalletManager_7", {Karma=720})
    local Instance = class("DsGameInstance", GameInstance, {
        {"CurrencyArray", "ArrayProperty", Amount}, {"Slots", "ArrayProperty", "IntProperty"},
        {"CurrencyMap", "MapProperty"}, {"Stock", "MapProperty"}, {"ByType", "MapProperty"},
        {"Texts", "MapProperty"}, {"Names", "MapProperty"}, {"Wallet", "StructProperty", Wallet},
        {"Manager", "ObjectProperty"}, {"Unlocked", "SetProperty"}, {"Offers", "ObjectProperty"},
        -- Only a search reads as much as this.
        {"Huge", "ArrayProperty", "IntProperty"}, {"Shops", "ArrayProperty", Shop}, {"Rates", "MapProperty"},
        {"Strings", "MapProperty"},
        {"Outer", "StructProperty", class("Outer", nil, {{"A", "StructProperty", class("A", nil,
            {{"B", "StructProperty", class("B", nil, {{"C", "StructProperty", Deep}})}})}})},
    })
    local deep = value(Deep, {["Karma_5_0123456789ABCDEF0123456789ABCDEF"]=720})
    local many = {}
    for i = 1, 300 do many[i] = i == 257 and 720 or i end
    local huge, shops, rates = {}, {}, {}
    for i = 1, 200000 do huge[i] = 5 end
    huge[199999] = 720
    local full, same = {}, {}
    for i = 1, 100 do full[i], same[i] = 5, i == 78 and 720 or 5 end
    for i = 1, 2000 do shops[i] = value(Shop, {Prices=listOf(i == 1501 and same or full)}) end
    for i = 1, 3000 do rates[i] = {name("Rate" .. i), i == 2500 and 720 or 5} end
    -- A table of texts, as games load them. Nothing in it can match.
    local strings, Line = {}, class("Line", nil, {{"Text", "StrProperty"}})
    for i = 1, 40000 do strings[i] = {i, value(Line, {})} end
    -- Only references lead to an asset before the end of a search, also in a circle.
    local Offers = class("DsOffers", engine("DataAsset"), {{"Price", "IntProperty"}, {"Next", "ObjectProperty"}})
    local offers = object(Offers, "DsOffers_1", {Price=720})
    offers.Next = object(class("DsNextOffers", Offers), "DsNextOffers_1", {Price=720, Next=offers})
    object(Offers, "Default__DsOffers", {Price=720}, 0x10)
    object(Offers, "DsOffers_Template", {Price=720}, 0x20)
    local deepest = {["Karma_5_0123456789ABCDEF0123456789ABCDEF"]=720}
    local instance = object(Instance, "DsGameInstance_1", {
        CurrencyArray=list(amount(1, 5), amount(2, 720)), Slots=list(table.unpack(many)),
        CurrencyMap=map{{name("Gold"), 5}, {name("Karma"), 720}},
        Stock=map{{7, amount(3, 720)}},
        ByType=map({{0, 5}, {1, 720}}, {"ByType", {["ECurrency::Gold"]=0, ["ECurrency::Karma"]=1}}),
        Texts=map{{text, 720.0}}, Names=map{{1, name("not a number")}},
        Wallet=value(Wallet, {Inner=deep, History=list()}), Manager=manager,
        Huge=listOf(huge), Shops=listOf(shops), Rates=map(rates), Outer={A={B={C=deepest}}},
        Unlocked=setOf(5, 720, 9), Offers=offers, Strings=map(strings),
    })
    object(class("DsHud", engine("UserWidget"), {{"Shown", "IntProperty"}}), "DsHud_1", {Shown=720})
    local Shared = engine("GameInstanceSubsystem", Subsystem)
    local karma = object(class("DsKarmaSubsystem", Shared, {{"Karma", "Int64Property"}}), "DsKarmaSubsystem_1", {Karma=720})
    -- Neither content nor lists of the engine are searched.
    local Texture = engine("Texture")
    object(class("DsTexture", Texture, {{"Karma", "IntProperty"}}), "DsTexture_1", {Karma=720})
    object(engine("EngineSubsystem", Shared, {{"Values", "ArrayProperty", "IntProperty"}}), "EngineSubsystem_1", {Values=list(720)})

    -- A large level. Its scan has to be quick.
    local fields, values = {}, {}
    for i = 1, 12 do fields[i], values["Value" .. i] = {"Value" .. i, "FloatProperty"}, 1.5 end
    local Filler = class("Filler", Component, fields)
    for i = 1, 20000 do
        object(Filler, "Filler_" .. i, setmetatable({}, {__index=values}))
    end

    local function each(change)
        local array, stock = instance.CurrencyArray, instance.Stock:Find(7):get()
        array[2].Amount = change(array[2].Amount)
        stock.Amount = change(stock.Amount)
        deep["Karma_5_0123456789ABCDEF0123456789ABCDEF"] = change(deep["Karma_5_0123456789ABCDEF0123456789ABCDEF"])
        for _, param in ipairs({instance.CurrencyMap:Find(name("Karma")), instance.ByType:Find(1), instance.Texts:Find(text)}) do
            param:set(change(param:get()))
        end
        manager.Karma, karma.Karma = change(manager.Karma), change(karma.Karma)
        local unlocked = {}
        instance.Unlocked:ForEach(function(item) unlocked[#unlocked+1] = item:get() end)
        assert(#unlocked == 3 and unlocked[1] == 5 and unlocked[3] == 9, "a set changed")
        instance.Unlocked:Remove(unlocked[2])
        instance.Unlocked:Add(change(unlocked[2]))
    end
    local passes = 0
    held = function()
        if passes == 8 then return end
        local good = true
        each(function(n) good = good and n == 99; return n end)
        if not good then passes = 0; return end
        passes = passes + 1
        if passes == 8 then
            -- Entries under a lock disappear.
            instance.CurrencyArray:drop()
            instance.CurrencyMap:drop()
            assert(io.open(arg[2] .. ".held", "w")):close()
        else
            each(function(n) return math.type(n) == "float" and 1.0 or 1 end)
        end
    end
    finish = function()
        assert(not grown, "a list became longer")
        assert(#instance.CurrencyArray == 1 and #instance.CurrencyMap == 1)
        assert(passes == 8, "locks did not hold")
        assert(sweeps > 0, "not every object was searched")
    end
else
    local instance = object(class("MockInstance", GameInstance, {{"金", "IntProperty"}}), "GameInstance", {["金"]=3})
    object(class("MockPawn", Pawn, {{"alive", "BoolProperty"}}), "Pawn", {alive=true})
    object(class("Inventory", base, {{"weight", "DoubleProperty"}}), "Inventory", {weight=1.5})
    local fighting, passes = false, 0
    held = function()
        -- Fight the locks on every pass. Resends alone could not keep up.
        fighting = fighting or instance["金"] == 99
        if fighting and passes < 8 then
            passes = instance["金"] == 99 and world.TimeDilation == 3 and passes + 1 or 0
            instance["金"] = 1
            if passes < 8 then world.TimeDilation = 1.5
            else assert(io.open(arg[2] .. ".held", "w")):close() end
        end
    end
end

function FindAllOf(label)
    local result = {}
    for _, obj in ipairs(all) do
        if obj:GetClass().is(label) then result[#result+1] = obj end
    end
    return result[1] and result
end
function FindFirstOf(label) return (FindAllOf(label) or {})[1] end
function ForEachUObject(visit)
    sweeps = sweeps + 1
    for i, obj in ipairs(all) do visit(obj, 0, i - 1) end
end

local loops = {}
function LoopInGameThreadWithDelay(delay, f) loops[#loops+1] = {delay=delay, run=f}; return #loops end
function CancelDelayedAction(handle) assert(loops[handle].run); loops[handle].run = nil end

dofile(arg[1])
local start, frame, slowest = os.time(), 0, 0
while loops[1].run do
    frame = frame + 1
    for i = 1, #loops do
        local loop = loops[i]
        if loop.run and frame % (loop.delay // 10 + 1) == 0 then
            local before = os.clock()
            loop.run()
            slowest = math.max(slowest, os.clock() - before)
            if i == 1 then held() end
        end
    end
    assert(os.time() - start < 40)
    os.execute("sleep 0.008")
end
finish()
io.stderr:write(("Longest pause of the game: %.0f ms\n"):format(slowest * 1000))
assert(world.TimeDilation == 1)
assert(io.open(arg[2], "w")):close()
