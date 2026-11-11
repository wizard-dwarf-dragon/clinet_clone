-- The action-bar names that are a reading of what the stock action verbs already answer:
-- IsItemAction, HasBonusActionBar, IsStackableAction, and the C_ActionBar entries beside the two
-- the Rust half installs (action.rs creates the table).

local MAX_SLOTS = 120

local function Flag(on)
    if on then return 1 end
    return nil
end

-- A slot argument as a whole number inside the action table, else nil.
local function Slot(slot)
    slot = math.floor(slot)
    if slot < 1 or slot > MAX_SLOTS then return nil end
    return slot
end

-- 1 when the slot holds an item, else nil.
function IsItemAction(slot)
    if type(slot) ~= "number" then
        error("Usage: IsItemAction(slot)", 0)
    end
    slot = Slot(slot)
    if not slot then return nil end
    local kind = GetActionInfo(slot)
    return Flag(kind == "item")
end

-- 1 while a stance or form has swapped the main bar for its own page.
function HasBonusActionBar()
    return Flag((GetBonusBarOffset() or 0) ~= 0)
end

-- The item a slot stands for: its own, or the one its macro's button shows.
local function SlotItem(slot)
    local kind, id = GetActionInfo(slot)
    if kind == "item" then
        return id
    end
    if kind == "macro" then
        local _, link = GetMacroItem(id)
        if type(link) == "string" then
            local _, _, itemID = string.find(link, "item:(%d+)")
            return tonumber(itemID)
        end
    end
    return nil
end

local function Stackable(slot)
    slot = Slot(slot)
    local item = slot and SlotItem(slot)
    if not item then return false end
    local size = C_Item.GetItemMaxStackSizeByID(item)
    return type(size) == "number" and size > 1
end

function IsStackableAction(slot)
    if type(slot) ~= "number" then
        error("Usage: IsStackableAction(slot)", 0)
    end
    return Flag(Stackable(slot))
end

C_ActionBar.IsStackableAction = function(slot)
    if type(slot) ~= "number" then
        error("Usage: C_ActionBar.IsStackableAction(actionID)", 0)
    end
    return Stackable(slot)
end

-- The key ring is a fixed part of this client's bag bar.
C_ActionBar.ShouldShowKeyring = function()
    return true
end

-- The spell a slot casts: its own, the one its macro's button shows, or its item's use spell.
-- 0 for anything else, and for an item whose template has not arrived.
C_ActionBar.GetSpell = function(slot)
    if type(slot) ~= "number" then
        error("Usage: C_ActionBar.GetSpell(actionID)", 0)
    end
    slot = Slot(slot)
    if not slot then return 0 end
    local kind, id = GetActionInfo(slot)
    local spell
    if kind == "spell" then
        spell = id
    elseif kind == "macro" then
        local _, _, shown = GetMacroSpell(id)
        spell = shown
    elseif kind == "item" then
        local _, used = C_Item.GetItemSpell(id)
        spell = used
    end
    if type(spell) == "number" then return spell end
    return 0
end

-- Whether any line of a macro body is the `#showtooltip` directive (`#show` alone is not).
local function HasShowTooltip(body)
    if type(body) ~= "string" then return false end
    for line in string.gfind(body, "[^\r\n]+") do
        local _, _, word = string.find(line, "^%s*(#%a+)")
        if word and string.lower(word) == "#showtooltip" then
            return true
        end
    end
    return false
end

C_ActionBar.IsMacroActionWithShowTooltip = function(slot)
    if type(slot) ~= "number" then
        error("Usage: C_ActionBar.IsMacroActionWithShowTooltip(actionID)", 0)
    end
    slot = Slot(slot)
    if not slot then return false end
    local kind, id = GetActionInfo(slot)
    if kind ~= "macro" then return false end
    local _, _, body = GetMacroInfo(id)
    return HasShowTooltip(body)
end

-- A spell argument as `id, name`: an id is itself; a link or a spellbook name is whatever
-- GetSpellInfo resolves it to (a bare name being the highest rank held). nil when it names
-- nothing.
local function ResolveSpell(spell)
    local id = tonumber(spell)
    if id then
        if id <= 0 then return nil end
        id = math.floor(id)
        return id, (GetSpellInfo(id))
    end
    if type(spell) ~= "string" or spell == "" then return nil end
    local name, _, _, _, _, _, _, _, _, found = GetSpellInfo(spell)
    if type(found) ~= "number" then return nil end
    return found, name
end

-- Every slot is in the mouse-and-keyboard set; no slot is in the gamepad one.
local function SearchesSlots(set)
    if set == nil then return true end
    return bit.band(tonumber(set) or 0, 1) ~= 0
end

-- The slots holding exactly this spell. A macro or item that casts it does not count.
local function Find(id, set)
    local out = {}
    if not id or not SearchesSlots(set) then return out end
    for slot = 1, MAX_SLOTS do
        local kind, held = GetActionInfo(slot)
        if kind == "spell" and held == id then
            table.insert(out, slot)
        end
    end
    return out
end

C_ActionBar.FindSpellActionButtons = function(spell, set)
    local out = Find(ResolveSpell(spell), set)
    if table.getn(out) == 0 then return end
    return out
end

C_ActionBar.HasSpellActionButtons = function(spell, set)
    return table.getn(Find(ResolveSpell(spell), set)) > 0
end

-- The shapeshift and pet bars name their buttons rather than number them, so a spell is on one
-- when a button there carries its name.
local function OnSpecialBar(name)
    if type(name) ~= "string" then return false end
    name = string.lower(name)
    for i = 1, GetNumShapeshiftForms() do
        local _, form = GetShapeshiftFormInfo(i)
        if type(form) == "string" and string.lower(form) == name then
            return true
        end
    end
    if PetHasActionBar() then
        for i = 1, 10 do
            local action, _, _, isToken = GetPetActionInfo(i)
            if not isToken and type(action) == "string" and string.lower(action) == name then
                return true
            end
        end
    end
    return false
end

C_ActionBar.IsOnBarOrSpecialBar = function(spell, set)
    local id, name = ResolveSpell(spell)
    if not id then return false end
    return table.getn(Find(id, set)) > 0 or OnSpecialBar(name)
end
