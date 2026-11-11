-- C_PlayerInfo's GUID tests and PlayerLocation readers, and UnitNameFromGUID.
--
-- A player location here is a table carrying `unit` (a token) or `guid` (a GUID string), the two
-- kinds a 1.12 client can resolve. A GUID string is itself a token every unit verb accepts, so
-- both kinds read through the stock verbs.

-- The four upper-case hex digits of a GUID string's high word; nil for anything that is not a
-- non-zero GUID. The short spelling ("0x" and eight digits) is a GUID whose high half is zero.
local function high_word(guid)
    if type(guid) ~= "string" then return nil end
    local _, _, hex = string.find(guid, "^0[xX](%x+)$")
    if not hex then return nil end
    if string.len(hex) == 8 then
        hex = "00000000" .. hex
    elseif string.len(hex) ~= 16 then
        return nil
    end
    if hex == "0000000000000000" then return nil end
    return string.upper(string.sub(hex, 1, 4))
end

function C_PlayerInfo.GUIDIsPlayer(guid) return high_word(guid) == "0000" end
function C_PlayerInfo.GUIDIsCreature(guid) return high_word(guid) == "F130" end
function C_PlayerInfo.GUIDIsPet(guid) return high_word(guid) == "F140" end
function C_PlayerInfo.GUIDIsGameObject(guid) return high_word(guid) == "F110" end

-- The token a location names, nil for a location of a kind this client cannot resolve. A
-- malformed `unit` is handed on as it is, so the verb that reads it raises as it would directly.
local function location_token(location)
    if type(location) ~= "table" then return nil end
    if type(location.unit) == "string" and location.unit ~= "" then return location.unit end
    if high_word(location.guid) then return location.guid end
    return nil
end

-- The token of a location whose unit is present.
local function present(location)
    local token = location_token(location)
    if token and UnitExists(token) then return token end
    return nil
end

function C_PlayerInfo.GetName(location)
    local token = present(location)
    if not token then return nil end
    return (UnitName(token))
end

-- GetClass(location) -> className, classFile, classID
function C_PlayerInfo.GetClass(location)
    local token = present(location)
    if not token then return nil end
    local className, classFile = UnitClass(token)
    if not classFile then return nil end
    for classID = 1, 32 do
        local info = C_CreatureInfo.GetClassInfo(classID)
        if info and info.classFile == classFile then
            return info.className, classFile, classID
        end
    end
    return className, classFile, nil
end

-- GetRace(location) -> raceID, the id C_CreatureInfo.GetRaceInfo takes.
function C_PlayerInfo.GetRace(location)
    local token = present(location)
    if not token then return nil end
    local _, raceFile = UnitRace(token)
    if not raceFile then return nil end
    for raceID = 1, 32 do
        local info = C_CreatureInfo.GetRaceInfo(raceID)
        if info and info.clientFileString == raceFile then return raceID end
    end
    return nil
end

-- GetSex(location) -> 1 neutral, 2 male, 3 female
function C_PlayerInfo.GetSex(location)
    local token = present(location)
    if not token then return nil end
    return UnitSex(token)
end

-- IsConnected([location]) -> boolean; no location is the player. A unit that is present is
-- online, and one that is not is asked of the group roster.
function C_PlayerInfo.IsConnected(location)
    if location == nil then return true end
    local token = location_token(location)
    if not token then return nil end
    if UnitExists(token) and UnitIsVisible(token) then return true end
    return UnitIsConnected(token) and true or false
end

-- UnitNameFromGUID(guid) -> name, realm | nil. A unit in sight first, then the names this
-- session has seen. realm is "" on a client whose names carry none.
function UnitNameFromGUID(guid)
    if type(guid) ~= "string" then error('Usage: UnitNameFromGUID("guid")', 2) end
    if not high_word(guid) then return nil end
    local name = UnitName(guid)
    if not name or name == "" then
        local _, _, _, _, _, cached = GetPlayerInfoByGUID(guid)
        name = cached
    end
    if not name or name == "" then return nil end
    return name, ""
end
