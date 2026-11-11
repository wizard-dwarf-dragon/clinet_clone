-- Item names that reshape an answer `C_Item` and the stock inventory functions already give:
-- the 1/nil spellings of three boolean predicates, the worn-type and dual-wield questions, the
-- item range pair, pick-up-by-reference, and three item-ID companions of link getters.

local function flag(value)
    if value then
        return 1
    end
    return nil
end

-- The id inside an item reference that is not a name: a number, a numeric string, or any string
-- carrying `item:N` (a bare one or a whole link).
local function reference_id(item)
    if type(item) == "number" then
        return item
    end
    if type(item) ~= "string" then
        return nil
    end
    local _, _, digits = string.find(item, "item:(%d+)")
    return tonumber(digits or item)
end

-- The bracketed name of a link, lower-cased: the name as the player reads it, suffix included.
local function link_name(link)
    local _, _, name = string.find(link, "%[(.-)%]")
    return name and string.lower(name)
end

function IsConsumableItem(item)
    return flag(C_Item.IsConsumableItem(item))
end

function IsEquippableItem(item)
    return flag(C_Item.IsEquippableItem(item))
end

-- IsUsableItem(item) -> usable, noMana, each 1 or nil as `IsUsableAction` answers.
function IsUsableItem(item)
    local usable, noMana = C_Item.IsUsableItem(item)
    return flag(usable), flag(noMana)
end

CanDualWield = C_Spell.CanDualWield

local OFF_HAND_SLOT = 17
local WEAPON_CLASS = 2

-- IsDualWielding() -> boolean: able to, and the off hand holds a weapon. A shield or a held
-- item is not one, and an off-hand item whose data has not arrived reads as none.
function IsDualWielding()
    if not CanDualWield() then
        return false
    end
    local id = reference_id(GetInventoryItemLink("player", OFF_HAND_SLOT))
    if not id or not C_Item.IsItemDataCachedByID(id) then
        return false
    end
    local _, _, _, _, _, classID = C_Item.GetItemInfoInstant(id)
    return classID == WEAPON_CLASS
end

-- IsEquippedItemType(type) -> 1 or nil. `type` is matched without regard to case against each
-- unbroken worn item's equip location key, that key's display text, its class name and its
-- subclass name.
function IsEquippedItemType(wanted)
    if type(wanted) ~= "string" or wanted == "" then
        error('Usage: IsEquippedItemType("type")', 2)
    end
    wanted = string.lower(wanted)
    for slot = INVSLOT_FIRST_EQUIPPED, INVSLOT_LAST_EQUIPPED do
        local id = reference_id(GetInventoryItemLink("player", slot))
        if id and C_Item.IsItemDataCachedByID(id) and not GetInventoryItemBroken("player", slot) then
            local _, class, subclass, equipLoc = C_Item.GetItemInfoInstant(id)
            local shown = equipLoc and equipLoc ~= "" and getglobal(equipLoc)
            local names = { equipLoc, shown, class, subclass }
            for index = 1, 4 do
                local name = names[index]
                if type(name) == "string" and name ~= "" and string.lower(name) == wanted then
                    return 1
                end
            end
        end
    end
    return nil
end

-- The use spell of a cached item when that spell has a range of its own, else nil. Never loads:
-- an item whose data has not arrived has no range to speak of.
local function ranged_use_spell(item)
    local id = reference_id(item)
    if not id or not C_Item.IsItemDataCachedByID(id) then
        return nil
    end
    local _, spell = C_Item.GetItemSpell(id)
    local range = spell and GetSpellRecField(spell, "rangeIndex")
    if not range then
        return nil
    end
    local nearest, farthest = GetSpellRangeData(range)
    if (nearest or 0) > 0 or (farthest or 0) > 0 then
        return spell
    end
    return nil
end

function C_Item.ItemHasRange(item)
    return ranged_use_spell(item) ~= nil
end

function ItemHasRange(item)
    return flag(ranged_use_spell(item))
end

-- C_Item.IsItemInRange(item, unit) -> true, false, or nil where a range test does not apply.
-- The verdict is the use spell's own, so the two cannot disagree about one spell.
function C_Item.IsItemInRange(item, unit)
    local spell = ranged_use_spell(item)
    if not spell then
        return nil
    end
    local verdict = C_Spell.IsSpellInRange(spell, unit)
    if verdict == nil then
        return nil
    end
    return verdict == 1 or verdict == true
end

-- C_Item.PickupItem(itemInfo): puts the first match on the cursor, worn slots before bags, by
-- the same two calls a click on the slot makes. Nothing happens with a full cursor, no match,
-- or a match that is locked.
function C_Item.PickupItem(itemInfo)
    if CursorHasItem() then
        return
    end
    local id = reference_id(itemInfo)
    local name
    if not id then
        if type(itemInfo) ~= "string" or itemInfo == "" then
            return
        end
        name = string.lower(itemInfo)
    end
    local function matches(link)
        if not link then
            return false
        end
        if id then
            return reference_id(link) == id
        end
        return link_name(link) == name
    end
    for slot = INVSLOT_FIRST_EQUIPPED, INVSLOT_LAST_EQUIPPED do
        if matches(GetInventoryItemLink("player", slot)) then
            if not IsInventoryItemLocked(slot) then
                PickupInventoryItem(slot)
            end
            return
        end
    end
    for bag = 0, NUM_TOTAL_BAG_FRAMES do
        for slot = 1, GetContainerNumSlots(bag) or 0 do
            if matches(GetContainerItemLink(bag, slot)) then
                local _, _, locked = GetContainerItemInfo(bag, slot)
                if not locked then
                    PickupContainerItem(bag, slot)
                end
                return
            end
        end
    end
end

-- The item-ID companions of three link getters: the id the link carries, nil where there is no
-- link (an empty slot, an index out of range, a closed window).
function GetTradePlayerItemID(slot)
    return reference_id(GetTradePlayerItemLink(slot))
end

function GetTradeTargetItemID(slot)
    return reference_id(GetTradeTargetItemLink(slot))
end

function GetAuctionItemID(list, index)
    return reference_id(GetAuctionItemLink(list, index))
end
