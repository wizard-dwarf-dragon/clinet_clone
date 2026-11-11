-- Unit facts that are a combination of relations the stock verbs already answer: the selection
-- circle's colour, raid-icon eligibility and guild membership.

-- A stock verb's first answer, nil where the verb raises on a string that is no token.
local function ask(verb, a, b)
    local ok, value = pcall(verb, a, b)
    if ok then return value end
    return nil
end

local function on_friends_list(name)
    if not name then return false end
    for i = 1, GetNumFriends() or 0 do
        if GetFriendInfo(i) == name then return true end
    end
    return false
end

-- The extended palette's companion colours: 6 or 7 for a party member by PvP flag, 8 for a
-- friend, nil for anybody else.
local function companion_type(unit, flagged)
    if ask(UnitInParty, unit) then return flagged and 7 or 6 end
    if ask(UnitIsPlayer, unit) and on_friends_list(ask(UnitName, unit)) then return 8 end
    return nil
end

-- Selection types by UnitReaction: hated and hostile red, unfriendly orange, neutral yellow,
-- friendly and above green.
local BY_REACTION = { 0, 0, 1, 2, 3, 3, 3, 3 }

local PALETTE = {
    [0] = { 1, 0, 0 },
    [1] = { 1, 128 / 255, 0 },
    [2] = { 1, 1, 0 },
    [3] = { 0, 1, 0 },
    [4] = { 0, 0, 1 },
    [5] = { 96 / 255, 96 / 255, 1 },
    [6] = { 170 / 255, 170 / 255, 1 },
    [7] = { 170 / 255, 1, 170 / 255 },
    [8] = { 83 / 255, 200 / 255, 1 },
    [9] = { 127 / 255, 127 / 255, 127 / 255 },
}

-- UnitSelectionType(unit [, useExtendedColors]) -> 0..9, an index into the palette above.
function UnitSelectionType(unit, useExtendedColors)
    if type(unit) ~= "string" then error('Usage: UnitSelectionType("unit")', 2) end
    local extended = useExtendedColors and true or false
    local flagged = ask(UnitIsPVP, unit) and true or false
    -- What a player nobody is at odds with reads as.
    local as_player = flagged and 3 or (extended and 5 or 4)
    local is_me = ask(UnitIsUnit, unit, "player")

    -- A unit out of sight is known from group data alone; so is a token with no unit behind it.
    if not is_me and not ask(UnitIsVisible, unit) then
        if extended and ask(UnitExists, unit) then
            return companion_type(unit, flagged) or as_player
        end
        return as_player
    end

    if not ask(UnitPlayerControlled, unit) then
        if extended and (ask(UnitHealth, unit) or 0) < 1 then return 9 end
        return BY_REACTION[ask(UnitReaction, unit, "player") or 4] or 2
    end

    local they_can = ask(UnitCanAttack, unit, "player")
    local i_can = ask(UnitCanAttack, "player", unit)
    if they_can and i_can then return 0 end
    if they_can then return extended and 5 or 4 end
    if i_can then return 2 end
    if extended and not is_me then
        return companion_type(unit, flagged) or as_player
    end
    return as_player
end

-- UnitSelectionColor(unit [, useExtendedColors]) -> r, g, b, a
function UnitSelectionColor(unit, useExtendedColors)
    if type(unit) ~= "string" then error('Usage: UnitSelectionColor("unit")', 2) end
    local color = PALETTE[UnitSelectionType(unit, useExtendedColors)]
    return color[1], color[2], color[3], 1
end

-- CanBeRaidTarget(unit) -> whether a raid icon may be put on the unit: the player, a group
-- member or a member's pet, any creature in sight, and a player the player can cooperate with.
function CanBeRaidTarget(unit)
    if type(unit) ~= "string" then error('Usage: CanBeRaidTarget("unit")', 2) end
    if not UnitExists(unit) then return false end
    if UnitIsUnit(unit, "player") then return true end
    if UnitPlayerOrPetInRaid(unit) or UnitPlayerOrPetInParty(unit) then return true end
    if not UnitIsVisible(unit) then return false end
    if not UnitIsPlayer(unit) then return true end
    return UnitCanCooperate("player", unit) and true or false
end

-- UnitIsInMyGuild(unitOrName) -> 1 | nil. A token is compared by guild name when the unit is a
-- player in sight; a member out of sight, and a plain name, are looked up in the roster.
function UnitIsInMyGuild(unitOrName)
    if type(unitOrName) ~= "string" then return nil end
    local mine = GetGuildInfo("player")
    if not mine then return nil end
    local name = unitOrName
    local is_token, unit_name = pcall(UnitName, unitOrName)
    if is_token then
        if not unit_name then return nil end
        local theirs = ask(UnitIsPlayer, unitOrName) and ask(GetGuildInfo, unitOrName)
        if theirs then return theirs == mine and 1 or nil end
        name = unit_name
    end
    local wanted = string.lower(name)
    for i = 1, GetNumGuildMembers(true) or 0 do
        local member = GetGuildRosterInfo(i)
        if member and string.lower(member) == wanted then return 1 end
    end
    return nil
end
