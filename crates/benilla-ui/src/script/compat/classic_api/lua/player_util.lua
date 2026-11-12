-- The local player through `PlayerUtil`: class facts read at the call from `UnitClass` and
-- `UnitClassBase`, and the run speed as a percentage. `PlayerUtil.GetClassFile` is
-- `player_util.rs`'s.

-- Yards a second at normal run speed, the 100% of `PlayerUtil.GetCurrentSpeed`.
BASE_MOVEMENT_SPEED = 7

function PlayerUtil.GetClassName()
    local name = UnitClass("player")
    return name
end

function PlayerUtil.GetClassID()
    local _, classID = UnitClassBase("player")
    return classID
end

function PlayerUtil.GetClassInfo()
    return {
        classID = PlayerUtil.GetClassID(),
        classFile = PlayerUtil.GetClassFile(),
        className = PlayerUtil.GetClassName(),
    }
end

-- A new colour object in the class's colour; white before the class is known.
function PlayerUtil.GetClassColor()
    local r, g, b = GetClassColor(PlayerUtil.GetClassFile())
    return CreateColor(r, g, b)
end

function PlayerUtil.GetCurrentSpeed()
    return GetUnitSpeed("player") / BASE_MOVEMENT_SPEED * 100
end

-- A player's name and normalized realm, from their GUID.
function GetNameAndServerNameFromGUID(guid)
    local _, _, _, _, _, name, realm = GetPlayerInfoByGUID(guid)
    return name, realm
end
