-- The icon list behind a macro icon picker. Index 1 is always the question mark; after it come
-- the extras the picker was made with (the icons of the player's spells and talents, or of the
-- items worn), and then the engine's spell and item buckets in the order the caller asked for.
-- A bucket holds bare upper-case stems ("ABILITY_KICK"); the list hands them out as full paths.

IconDataProviderIconType = { Spell = 1, Item = 2 }
IconDataProviderExtraType = { Spellbook = 1, Equipment = 2, None = 3 }

local ICON_FOLDER = "INTERFACE\\ICONS\\"
local QUESTION_MARK = ICON_FOLDER .. "INV_MISC_QUESTIONMARK"

-- The engine's buckets by icon type. They are read when the first full picker is made and let
-- go when the last one is released, so an idle interface does not hold thousands of names.
local buckets
local livePickers = 0

local function readBuckets()
    if buckets then
        return
    end
    local spells, items = {}, {}
    GetLooseMacroIcons(spells)
    GetMacroIcons(spells)
    GetLooseMacroItemIcons(items)
    GetMacroItemIcons(items)
    buckets = {
        [IconDataProviderIconType.Spell] = spells,
        [IconDataProviderIconType.Item] = items,
    }
end

-- Every icon type, lowest value first.
function IconDataProvider_GetAllIconTypes()
    local types = {}
    for _, value in pairs(IconDataProviderIconType) do
        types[#types + 1] = value
    end
    table.sort(types)
    return types
end

-- A texture path appended once, in the order first met.
local function collect(list, seen, texture)
    if texture and texture ~= "" and not seen[texture] then
        seen[texture] = true
        list[#list + 1] = texture
    end
end

local function spellbookIcons()
    local list, seen = {}, {}
    for tab = 1, GetNumSpellTabs() do
        local _, _, offset, count = GetSpellTabInfo(tab)
        for slot = offset + 1, offset + count do
            collect(list, seen, GetSpellTexture(slot, "spell"))
        end
    end
    for tab = 1, GetNumTalentTabs() do
        for talent = 1, GetNumTalents(tab) do
            local _, icon = GetTalentInfo(tab, talent)
            collect(list, seen, icon)
        end
    end
    return list
end

local function wornIcons()
    local list, seen = {}, {}
    for slot = INVSLOT_FIRST_EQUIPPED, INVSLOT_LAST_EQUIPPED do
        collect(list, seen, GetInventoryItemTexture("player", slot))
    end
    return list
end

local function wants(types, wanted)
    for _, value in pairs(types) do
        if value == wanted then
            return true
        end
    end
    return false
end

IconDataProviderMixin = {}

-- `extraType` picks the extras; `extraIconsOnly` skips the engine's buckets (and so does not
-- count as a live picker); `iconTypes` limits the buckets, every type when absent.
function IconDataProviderMixin:Init(extraType, extraIconsOnly, iconTypes)
    self.extraIconType = extraType
    self.requestedIconTypes = iconTypes or IconDataProvider_GetAllIconTypes()
    if extraType == IconDataProviderExtraType.Spellbook then
        self.extraIcons = spellbookIcons()
    elseif extraType == IconDataProviderExtraType.Equipment then
        self.extraIcons = wornIcons()
    else
        self.extraIcons = {}
    end
    if not extraIconsOnly then
        livePickers = livePickers + 1
        readBuckets()
    end
end

function IconDataProviderMixin:SetIconTypes(iconTypes)
    self.requestedIconTypes = iconTypes or IconDataProvider_GetAllIconTypes()
end

-- Spellbook extras show with the spell bucket, worn-item extras with the item bucket.
function IconDataProviderMixin:ShouldShowExtraIcons()
    local kind = self.extraIconType
    if kind == IconDataProviderExtraType.Spellbook then
        return wants(self.requestedIconTypes, IconDataProviderIconType.Spell)
    elseif kind == IconDataProviderExtraType.Equipment then
        return wants(self.requestedIconTypes, IconDataProviderIconType.Item)
    end
    return false
end

local function extrasShown(self)
    if self:ShouldShowExtraIcons() then
        return #self.extraIcons
    end
    return 0
end

function IconDataProviderMixin:GetNumIcons()
    local total = 1 + extrasShown(self)
    if buckets then
        for _, kind in pairs(self.requestedIconTypes) do
            total = total + #buckets[kind]
        end
    end
    return total
end

-- A bucket entry as the path a texture takes. A stem that is all digits is a file number and
-- is handed out as one.
local function bucketTexture(stem)
    return tonumber(stem) or (ICON_FOLDER .. stem)
end

function IconDataProviderMixin:GetIconByIndex(index)
    if index == 1 then
        return QUESTION_MARK
    end
    local position = index - 1
    local extras = extrasShown(self)
    if position <= extras then
        return self.extraIcons[position]
    end
    position = position - extras
    if not buckets then
        return nil
    end
    for _, kind in pairs(self.requestedIconTypes) do
        local bucket = buckets[kind]
        if position <= #bucket then
            return bucketTexture(bucket[position])
        end
        position = position - #bucket
    end
    return nil
end

-- What a macro stores: the path without the icon folder in front.
function IconDataProviderMixin:GetIconForSaving(index)
    local icon = self:GetIconByIndex(index)
    if type(icon) == "string" and string.sub(icon, 1, #ICON_FOLDER) == ICON_FOLDER then
        return string.sub(icon, #ICON_FOLDER + 1)
    end
    return icon
end

function IconDataProviderMixin:GetIndexOfIcon(icon)
    for index = 1, self:GetNumIcons() do
        if self:GetIconByIndex(index) == icon then
            return index
        end
    end
    return nil
end

function IconDataProviderMixin:Release()
    livePickers = livePickers - 1
    if livePickers <= 0 then
        livePickers = 0
        buckets = nil
    end
end
