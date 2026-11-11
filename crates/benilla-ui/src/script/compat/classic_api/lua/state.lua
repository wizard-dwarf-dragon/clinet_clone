-- Player state the stock verbs and events already carry: the stance-bar index, the pet bar's
-- attack slot, the stable window and the mirror timers.

-- GetShapeshiftForm([requireForm]) -> the stance-bar index of the active form, 0 for none. A
-- form that has no button on the bar answers one past the bar's last index. With requireForm, a
-- stance-bar spell that is no shapeshift form does not count.
function GetShapeshiftForm(requireForm)
    local formID = GetShapeshiftFormID() or 0
    if requireForm and formID == 0 then return 0 end
    local count = GetNumShapeshiftForms() or 0
    for index = count, 1, -1 do
        local _, _, active = GetShapeshiftFormInfo(index)
        if active then return index end
    end
    if formID > 0 then return count + 1 end
    return 0
end

-- IsPetAttackAction(index) -> whether that pet-bar slot holds the Attack command.
function IsPetAttackAction(index)
    if type(index) ~= "number" then error("Usage: IsPetAttackAction(index)", 2) end
    index = math.floor(index)
    if index < 1 or index > 10 or not UnitExists("pet") then return false end
    return GetPetActionInfo(index) == "PET_ACTION_ATTACK"
end

local watcher = CreateFrame("Frame")

-- IsAtStableMaster() -> true between the stable window's show and close events.
local at_stable = false
function IsAtStableMaster() return at_stable end

-- Mirror timers, one slot per kind, kept from the timer events: what MIRROR_TIMER_START said and
-- when it said it.
local KINDS = { "EXHAUSTION", "BREATH", "FEIGNDEATH" }
local SLOT = { EXHAUSTION = 1, BREATH = 2, FEIGNDEATH = 3 }
local timers = {}

local function slot_of(name)
    return type(name) == "string" and SLOT[string.upper(name)] or nil
end

local function label_of(slot)
    return getglobal(KINDS[slot] .. "_LABEL") or ""
end

-- GetMirrorTimerInfo(index) -> timer, value, maxValue, scale, paused, label, spellID; nothing for
-- an index outside 1..3. An empty slot is "UNKNOWN" and zeroes. spellID is 0: the start event
-- carries the spell's name as the label, not its id.
function GetMirrorTimerInfo(index)
    if type(index) ~= "number" then error("Usage: GetMirrorTimerInfo(index)", 2) end
    index = math.floor(index)
    if not KINDS[index] then return end
    local t = timers[index]
    if not t then return "UNKNOWN", 0, 0, 0, 0, label_of(index), 0 end
    return KINDS[index], t.value, t.max, t.scale, t.paused, t.label or label_of(index), 0
end

-- GetMirrorTimerProgress(timer) -> the timer's value now, in milliseconds: 0 for a timer that is
-- not running, the start value for a paused one, nil for a name that is no timer.
function GetMirrorTimerProgress(timer)
    if type(timer) ~= "string" then error('Usage: GetMirrorTimerProgress("timer")', 2) end
    local slot = slot_of(timer)
    if not slot then return nil end
    local t = timers[slot]
    if not t then return 0 end
    if t.paused ~= 0 then return t.value end
    return t.value + t.scale * (GetTime() - t.started) * 1000
end

watcher:RegisterEvent("PET_STABLE_SHOW")
watcher:RegisterEvent("PET_STABLE_CLOSED")
watcher:RegisterEvent("MIRROR_TIMER_START")
watcher:RegisterEvent("MIRROR_TIMER_PAUSE")
watcher:RegisterEvent("MIRROR_TIMER_STOP")
watcher:RegisterEvent("PLAYER_LEAVING_WORLD")
watcher:SetScript("OnEvent", function()
    if event == "PET_STABLE_SHOW" then
        at_stable = true
    elseif event == "PET_STABLE_CLOSED" then
        at_stable = false
    elseif event == "PLAYER_LEAVING_WORLD" then
        timers = {}
        at_stable = false
    else
        local slot = slot_of(arg1)
        if not slot then return end
        if event == "MIRROR_TIMER_START" then
            timers[slot] = {
                value = tonumber(arg2) or 0,
                max = tonumber(arg3) or 0,
                scale = tonumber(arg4) or 0,
                paused = (tonumber(arg5) or 0) ~= 0 and 1 or 0,
                label = arg6,
                started = GetTime(),
            }
        elseif event == "MIRROR_TIMER_STOP" then
            timers[slot] = nil
        elseif timers[slot] then
            -- A pause freezes the bar where it stands; a resume restarts the clock from there.
            local t = timers[slot]
            if t.paused == 0 then
                t.value = t.value + t.scale * (GetTime() - t.started) * 1000
            end
            t.paused = (tonumber(arg2) or 0) ~= 0 and 1 or 0
            t.started = GetTime()
        end
    end
end)
