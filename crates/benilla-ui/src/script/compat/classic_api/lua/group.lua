-- The modern group verbs, over 1.12's InviteByName, UninviteByName and PromoteByName: the same
-- three requests the stock unit menus send.

-- The name behind a string the unit verbs accept as a token, and whether they accept it at all.
-- UnitName raises on a string that is no token, which is the test.
local function token_name(text)
    local ok, name = pcall(UnitName, text)
    return ok, ok and name or nil
end

-- InviteUnit(name): a player's name, never a token. Inviting yourself shows the stock error and
-- sends nothing.
function InviteUnit(name)
    if type(name) ~= "string" then return end
    if string.len(name) > 48 then error("Name too long", 2) end
    local me = UnitName("player")
    if me and string.lower(me) == string.lower(name) then
        if UIErrorsFrame and ERR_INVITE_SELF then
            UIErrorsFrame:AddMessage(ERR_INVITE_SELF, 1.0, 0.1, 0.1, 1.0)
        end
        return
    end
    InviteByName(name)
end

-- UninviteUnit(name): a unit token removes that unit, any other string is a member's name.
function UninviteUnit(name)
    if type(name) ~= "string" or name == "" then return end
    local is_token, unit_name = token_name(name)
    if not is_token then
        UninviteByName(name)
    elseif unit_name then
        UninviteByName(unit_name)
    end
end

-- The group member `text` names: a full name in any case first, else, unless `exact`, the first
-- member whose name starts with it.
local function find_member(text, exact)
    local wanted = string.lower(text)
    local prefix, count
    local kind = "raid"
    count = GetNumRaidMembers() or 0
    if count == 0 then
        kind = "party"
        count = GetNumPartyMembers() or 0
    end
    for i = 1, count do
        local name = UnitName(kind .. i)
        if name then
            local lower = string.lower(name)
            if lower == wanted then return name end
            if not prefix and string.sub(lower, 1, string.len(wanted)) == wanted then
                prefix = name
            end
        end
    end
    if not exact then return prefix end
end

-- PromoteToLeader(name [, exactNameMatch]): a unit token promotes that unit, any other string is
-- looked up among the group's members.
function PromoteToLeader(name, exactNameMatch)
    if type(name) ~= "string" then error("Usage: PromoteToLeader(name)", 2) end
    local is_token, unit_name = token_name(name)
    if not is_token then
        unit_name = find_member(name, exactNameMatch)
    end
    if unit_name then PromoteByName(unit_name) end
end
