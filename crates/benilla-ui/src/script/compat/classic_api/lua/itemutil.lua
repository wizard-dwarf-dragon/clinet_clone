-- `ItemUtil`: walks over the player's bags and worn slots, array conversions to `Item` objects,
-- and the paper-doll slot helpers, all over `C_Item`, `ItemLocation` and `Item`.

ItemUtil = {}

-- GetItemDetails(itemLink, quantity) -> name, texture, quantity, rarity, link. `quantity` passes
-- through untouched; the other four are nil for an item not in the cache.
function ItemUtil.GetItemDetails(itemLink, quantity)
    local name, link, rarity, _, _, _, _, _, _, texture = C_Item.GetItemInfo(itemLink)
    return name, texture, quantity, rarity, link
end

function ItemUtil.GetItemHyperlink(itemID)
    local _, link = C_Item.GetItemInfo(itemID)
    return link
end

-- An equipment location has no bag and slot, and is left alone.
function ItemUtil.PickupBagItem(itemLocation)
    local bag, slot = itemLocation:GetBagAndSlot()
    if bag ~= nil and slot ~= nil then
        C_Container.PickupContainerItem(bag, slot)
    end
end

-- Calls `visit` with each location that holds an item, in order, until one call answers true.
local function walk(count, locate, visit)
    for index = 1, count do
        local location = locate(index)
        if C_Item.DoesItemExist(location) and visit(location) then
            return true
        end
    end
    return false
end

-- IterateBagSlots(bag, callback) -> whether the callback stopped the walk.
function ItemUtil.IterateBagSlots(bag, callback)
    local _, size = ContainerFrame_GetContainerNumSlots(bag)
    return walk(size or 0, function(slot)
        return ItemLocation:CreateFromBagAndSlot(bag, slot)
    end, callback)
end

-- IterateInventorySlots(firstSlot, lastSlot, callback): returns nothing.
function ItemUtil.IterateInventorySlots(firstSlot, lastSlot, callback)
    walk(lastSlot - firstSlot + 1, function(offset)
        return ItemLocation:CreateFromEquipmentSlot(firstSlot + offset - 1)
    end, callback)
end

-- IteratePlayerInventory(callback) -> whether the callback stopped the walk. The backpack, the
-- worn bags, then the keyring.
function ItemUtil.IteratePlayerInventory(callback)
    for bag = Enum.BagIndex.Backpack, NUM_TOTAL_BAG_FRAMES do
        if ItemUtil.IterateBagSlots(bag, callback) then
            return true
        end
    end
    return ItemUtil.IterateBagSlots(Enum.BagIndex.Keyring, callback)
end

-- IteratePlayerInventoryAndEquipment(callback): the same bags, then the worn slots unless the
-- callback already stopped. Returns nothing.
function ItemUtil.IteratePlayerInventoryAndEquipment(callback)
    if not ItemUtil.IteratePlayerInventory(callback) then
        ItemUtil.IterateInventorySlots(INVSLOT_FIRST_EQUIPPED, INVSLOT_LAST_EQUIPPED, callback)
    end
end

-- FilterOwnedItems(itemIDs) -> a new array of the ids found in the bags or the keyring, in the
-- order given. Worn items do not count.
function ItemUtil.FilterOwnedItems(itemIDs)
    local carried = {}
    ItemUtil.IteratePlayerInventory(function(location)
        local id = C_Item.GetItemID(location)
        if id then
            carried[id] = true
        end
    end)
    local owned = {}
    for _, id in ipairs(itemIDs) do
        if carried[id] then
            table.insert(owned, id)
        end
    end
    return owned
end

-- A new array holding `make(Item, entry)` for each entry of `list`.
local function to_items(list, make)
    local items = {}
    for index, entry in ipairs(list) do
        items[index] = make(Item, entry)
    end
    return items
end

function ItemUtil.TransformItemIDsToItems(itemIDs)
    return to_items(itemIDs, Item.CreateFromItemID)
end

function ItemUtil.TransformItemGUIDsToItems(itemGUIDs)
    return to_items(itemGUIDs, Item.CreateFromItemGUID)
end

function ItemUtil.TransformItemLocationsToItems(itemLocations)
    return to_items(itemLocations, Item.CreateFromItemLocation)
end

ItemUtil.TransformItemLocationItemsToGUIDItems = ItemUtil.TransformItemLocationsToItems

-- GetValidatedItemLocation(equipSlot) -> the slot's location while it holds an item, else nil.
function ItemUtil.GetValidatedItemLocation(equipSlot)
    if not equipSlot then
        return nil
    end
    local location = ItemLocation:CreateFromEquipmentSlot(equipSlot)
    if C_Item.DoesItemExist(location) then
        return location
    end
    return nil
end

-- GetEquipSlotTexture(equipSlot) -> the worn item's icon, or the empty slot's own art.
function ItemUtil.GetEquipSlotTexture(equipSlot)
    if not equipSlot then
        return nil
    end
    local location = ItemUtil.GetValidatedItemLocation(equipSlot)
    if location then
        return C_Item.GetItemIcon(location)
    end
    local _, texture = C_PaperDollInfo.GetInventorySlotInfoForInvSlot(equipSlot)
    return texture
end

-- "HeadSlot" -> the text of the global string HEADSLOT.
function ItemUtil.GetEmptyEquipSlotTooltipForSlotName(slotName)
    if not slotName then
        return nil
    end
    return getglobal(string.upper(slotName))
end

function ItemUtil.GetEmptyEquipSlotTooltip(equipSlot)
    if not equipSlot then
        return nil
    end
    local _, _, _, slotName = C_PaperDollInfo.GetInventorySlotInfoForInvSlot(equipSlot)
    return ItemUtil.GetEmptyEquipSlotTooltipForSlotName(slotName)
end

-- DisplayEquipSlotTooltip(frame, tooltip, equipSlot, suppressComparison, checkRelic): the worn
-- item on `tooltip`, or the slot's name at the right of `frame` when the slot is empty.
function ItemUtil.DisplayEquipSlotTooltip(frame, tooltip, equipSlot, suppressComparison, checkRelic)
    if suppressComparison then
        tooltip.suppressAutomaticCompareItem = true
    end
    if tooltip:SetInventoryItem("player", equipSlot) then
        return
    end
    tooltip:SetOwner(frame, "ANCHOR_RIGHT")
    if checkRelic and UnitHasRelicSlot("player") then
        tooltip:SetText(RELICSLOT)
    else
        tooltip:SetText(ItemUtil.GetEmptyEquipSlotTooltip(equipSlot))
    end
    tooltip:Show()
end
