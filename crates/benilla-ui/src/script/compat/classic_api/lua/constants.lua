-- Constants of the later clients' FrameXML that name facts this client already has: the
-- equipment slot numbers, the class order, the faction numbering. `INVSLOT_FIRST_EQUIPPED`,
-- `INVSLOT_LAST_EQUIPPED`, the totem slots and `HEARTHSTONE_ITEM_ID` come from the Rust beside
-- this file.

-- The equipment slots, by the slot number `GetInventoryItemLink` and friends take.
INVSLOT_AMMO = 0
INVSLOT_HEAD = 1
INVSLOT_NECK = 2
INVSLOT_SHOULDER = 3
INVSLOT_BODY = 4
INVSLOT_CHEST = 5
INVSLOT_WAIST = 6
INVSLOT_LEGS = 7
INVSLOT_FEET = 8
INVSLOT_WRIST = 9
INVSLOT_HAND = 10
INVSLOT_FINGER1 = 11
INVSLOT_FINGER2 = 12
INVSLOT_TRINKET1 = 13
INVSLOT_TRINKET2 = 14
INVSLOT_BACK = 15
INVSLOT_MAINHAND = 16
INVSLOT_OFFHAND = 17
INVSLOT_RANGED = 18
INVSLOT_TABARD = 19

-- The paper doll's first and last slot.
EQUIPPED_FIRST = INVSLOT_HEAD
EQUIPPED_LAST = INVSLOT_TABARD

-- The slots whose item can be changed in combat.
INVSLOTS_EQUIPABLE_IN_COMBAT = {
    [INVSLOT_MAINHAND] = true,
    [INVSLOT_OFFHAND] = true,
    [INVSLOT_RANGED] = true,
}

-- Equipment sets: how many a player may save, and the values a set's slot list holds for a slot
-- left empty, a slot the set ignores, and an item the set names but the player no longer has.
MAX_EQUIPMENT_SETS_PER_PLAYER = 10
EQUIPMENT_SET_EMPTY_SLOT = 0
EQUIPMENT_SET_IGNORED_SLOT = 1
EQUIPMENT_SET_ITEM_MISSING = -1

-- The druid forms by their form id.
CAT_FORM = 1
BEAR_FORM = 5

-- The nine classes in the order class lists are drawn in.
CLASS_SORT_ORDER = {
    "WARRIOR", "PALADIN", "PRIEST", "SHAMAN", "DRUID", "ROGUE", "MAGE", "WARLOCK", "HUNTER",
}
MAX_CLASSES = #CLASS_SORT_ORDER

-- The two factions by number and by name.
PLAYER_FACTION_GROUP = { [0] = "Horde", [1] = "Alliance", Horde = 0, Alliance = 1 }

-- There are no glyphs to inscribe.
INSCRIPTION_AVAILABLE = false

-- What a list of names is joined with.
LIST_DELIMITER = ", "
