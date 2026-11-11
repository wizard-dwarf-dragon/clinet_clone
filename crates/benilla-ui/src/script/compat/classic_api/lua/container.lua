-- Container names that are a renaming or a constant: the `C_Container` spellings of two stock
-- functions, the bag-index enum, and the two helpers a modern bag frame loops with.

-- The same function values under both names, so the pair cannot disagree about one bag.
C_Container.GetContainerNumSlots = GetContainerNumSlots
C_Container.PickupContainerItem = PickupContainerItem

-- The container ids every container function takes. `Keyring` and `Bank` carry the values
-- FrameXML publishes as KEYRING_CONTAINER and BANK_CONTAINER.
Enum.BagIndex = {
    Keyring = -2,
    Bank = -1,
    Backpack = 0,
    Bag_1 = 1,
    Bag_2 = 2,
    Bag_3 = 3,
    Bag_4 = 4,
    BankBag_1 = 5,
    BankBag_2 = 6,
    BankBag_3 = 7,
    BankBag_4 = 8,
    BankBag_5 = 9,
    BankBag_6 = 10,
}

-- The worn bags: `Enum.BagIndex.Backpack` to this is the backpack and all of them.
NUM_TOTAL_BAG_FRAMES = 4

-- ContainerFrame_GetContainerNumSlots(bagID) -> maxNumSlots, currentNumSlots. This client has no
-- bag that is partly unlocked, so the two are one number; the keyring's is its own size function.
function ContainerFrame_GetContainerNumSlots(bagID)
    local size
    if bagID == Enum.BagIndex.Keyring then
        size = GetKeyRingSize()
    else
        size = GetContainerNumSlots(bagID)
    end
    return size, size
end

-- CursorHasMacro() -> boolean.
function CursorHasMacro()
    local kind = GetCursorInfo()
    return kind == "macro"
end
