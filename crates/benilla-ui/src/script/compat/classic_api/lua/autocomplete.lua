-- C_AutoComplete: the player names a chat edit box offers to complete, gathered from the group,
-- the guild roster, the friends list and this session's whisper partners.
--
-- Players are merged by name, case aside, and case is folded for A-Z only: a name is all the
-- stock list verbs give for a player.
C_AutoComplete = {}

local FLAG_IN_GROUP, FLAG_IN_GUILD, FLAG_FRIEND, FLAG_INTERACTED, FLAG_ONLINE = 1, 2, 4, 16, 32

-- The three switches are console variables the host registers at 1; one that is not registered
-- reads as on.
local function CVarOn(name)
    local v = GetCVar(name)
    if v == nil then return true end
    return (tonumber(v) or 0) ~= 0
end

-- Whisper partners of this session, newest highest. [lowerName] = { name =, order = }
local interactions = {}
local lastOrder = 0

local watcher = CreateFrame("Frame")
watcher:RegisterEvent("CHAT_MSG_WHISPER")
watcher:RegisterEvent("CHAT_MSG_WHISPER_INFORM")
watcher:RegisterEvent("PLAYER_LOGOUT")
watcher:SetScript("OnEvent", function()
    if event == "PLAYER_LOGOUT" then
        interactions = {}
        lastOrder = 0
        return
    end
    local name = arg2
    if type(name) ~= "string" or name == "" then return end
    lastOrder = lastOrder + 1
    local key = string.lower(name)
    local known = interactions[key]
    if known then
        known.name = name
        known.order = lastOrder
    else
        interactions[key] = { name = name, order = lastOrder }
    end
end)

-- A string as its list of characters, lower-cased, a multi-byte sequence being one character.
local function Chars(s)
    local out = {}
    local n = 0
    local i = 1
    local len = string.len(s)
    while i <= len do
        local j = i + 1
        while j <= len do
            local b = string.byte(s, j)
            if b < 128 or b >= 192 then break end
            j = j + 1
        end
        n = n + 1
        out[n] = string.lower(string.sub(s, i, j - 1))
        i = j
    end
    return out, n
end

-- Collect every listed player whose name `match` accepts; merged per player.
local function Collect(match)
    local merged = {}
    local order = {}
    local own = UnitName("player")
    local selfKey = own and string.lower(own) or ""
    local function add(name, flag, listed, online, ord)
        if type(name) ~= "string" or name == "" then return end
        local key = string.lower(name)
        if key == selfKey or not match(name) then return end
        local e = merged[key]
        if e then
            e.flags = bit.bor(e.flags, flag)
            e.listed = e.listed or listed
            e.online = e.online or online
            if ord > e.order then e.order = ord end
        else
            merged[key] = { name = name, flags = flag, listed = listed, online = online, order = ord }
            table.insert(order, key)
        end
    end
    for i = 1, GetNumPartyMembers() do
        local unit = "party" .. i
        add(UnitName(unit), FLAG_IN_GROUP, true, UnitIsConnected(unit) and true or false, 0)
    end
    for i = 1, GetNumRaidMembers() do
        local name, _, _, _, _, _, _, online = GetRaidRosterInfo(i)
        add(name, FLAG_IN_GROUP, true, online and true or false, 0)
    end
    if IsInGuild() then
        for i = 1, GetNumGuildMembers(true) do
            local name, _, _, _, _, _, _, _, online = GetGuildRosterInfo(i)
            add(name, FLAG_IN_GUILD, true, online and true or false, 0)
        end
    end
    for i = 1, GetNumFriends() do
        local name, _, _, _, connected = GetFriendInfo(i)
        add(name, FLAG_FRIEND, true, connected and true or false, 0)
    end
    for _, it in pairs(interactions) do
        add(it.name, FLAG_INTERACTED, false, false, it.order)
    end
    local out = {}
    for _, key in ipairs(order) do
        table.insert(out, merged[key])
    end
    return out
end

local function Merge(found, include, exclude)
    local useContext = CVarOn("autoCompleteUseContext")
    local kept = {}
    for _, e in ipairs(found) do
        local on
        if e.listed then
            on = e.online
        else
            on = bit.band(e.flags, FLAG_INTERACTED) ~= 0
        end
        if on then
            e.flags = bit.bor(e.flags, FLAG_ONLINE)
        end
        if not useContext or (bit.band(e.flags, include) ~= 0 and bit.band(e.flags, exclude) == 0) then
            table.insert(kept, e)
        end
    end
    return kept
end

local function PriorityOf(flags)
    if bit.band(flags, FLAG_FRIEND) ~= 0 then return 4 end
    if bit.band(flags, FLAG_IN_GUILD) ~= 0 then return 3 end
    if bit.band(flags, FLAG_IN_GROUP) ~= 0 then return 2 end
    if bit.band(flags, FLAG_INTERACTED) ~= 0 then return 1 end
    return 0
end

local function SameRange(a, aFrom, b, bFrom, count)
    for k = 0, count - 1 do
        local x, y = a[aFrom + k], b[bFrom + k]
        if x ~= y then return false end
    end
    return true
end

local function Completes(typed, name)
    local nameChars, nameLen = Chars(name)
    if not typed.allowFullMatch and nameLen == typed.length
        and SameRange(typed.chars, 1, nameChars, 1, nameLen) then
        return false
    end
    if not typed.editFromCenter or typed.cursor == typed.length then
        return nameLen >= typed.length and SameRange(typed.chars, 1, nameChars, 1, typed.length)
    end
    if nameLen < typed.cursor or not SameRange(typed.chars, 1, nameChars, 1, typed.cursor) then
        return false
    end
    if nameLen < typed.length then return false end
    local tailLength = typed.length - typed.cursor
    for at = typed.cursor + 1, typed.cursor + (nameLen - typed.length) + 1 do
        if SameRange(typed.chars, typed.cursor + 1, nameChars, at, tailLength) then
            return true
        end
    end
    return false
end

local function IsNumberArg(v)
    return type(v) == "number" or (type(v) == "string" and tonumber(v) ~= nil)
end

-- A list of { name =, priority =, bnetID = 0 } for the players whose names complete `text`.
C_AutoComplete.GetAutoCompleteResults = function(text, numResults, cursorPosition, allowFullMatch, includeBitField, excludeBitField)
    if type(text) == "number" then text = tostring(text) end
    if type(text) ~= "string" or not IsNumberArg(numResults) or not IsNumberArg(cursorPosition)
        or not IsNumberArg(includeBitField) or not IsNumberArg(excludeBitField) then
        error("Usage: C_AutoComplete.GetAutoCompleteResults(name, numResults, cursorPosition, allowFullMatch, includeBitField, excludeBitField)", 0)
    end
    local typed = {}
    typed.chars, typed.length = Chars(text)
    local cursor = tonumber(cursorPosition)
    if cursor >= 1 and cursor <= typed.length then
        typed.cursor = math.floor(cursor)
    else
        typed.cursor = typed.length
    end
    typed.allowFullMatch = allowFullMatch and true or false
    typed.editFromCenter = CVarOn("autoCompleteWhenEditingFromCenter")
    numResults = math.floor(tonumber(numResults))

    local matches = Merge(Collect(function(name) return Completes(typed, name) end),
        math.floor(tonumber(includeBitField)), math.floor(tonumber(excludeBitField)))
    local recency = CVarOn("autoCompleteResortNamesOnRecency")
    table.sort(matches, function(a, b)
        if recency and a.order ~= b.order then
            return a.order > b.order
        end
        return string.lower(a.name) < string.lower(b.name)
    end)
    local out = {}
    for i, e in ipairs(matches) do
        if numResults > 0 and i > numResults then break end
        out[i] = { name = e.name, priority = PriorityOf(e.flags), bnetID = 0 }
    end
    return out
end

-- true when `name` is exactly (case aside) a listed player passing the include/exclude filter.
C_AutoComplete.IsRecognizedName = function(name, includeBitField, excludeBitField)
    if type(name) == "number" then name = tostring(name) end
    if type(name) ~= "string" or not IsNumberArg(includeBitField) or not IsNumberArg(excludeBitField) then
        error("Usage: C_AutoComplete.IsRecognizedName(name, includeBitField, excludeBitField)", 0)
    end
    local want = string.lower(name)
    local matches = Merge(Collect(function(n) return string.lower(n) == want end),
        math.floor(tonumber(includeBitField)), math.floor(tonumber(excludeBitField)))
    return table.getn(matches) > 0
end

-- There are no presence ids or connected realms on this client.
C_AutoComplete.GetAutoCompletePresenceID = function(name)
    return nil
end

C_AutoComplete.GetAutoCompleteRealms = function()
    return {}
end
