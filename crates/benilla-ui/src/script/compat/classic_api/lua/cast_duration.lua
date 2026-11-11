-- UnitCastingDuration(unit) and UnitChannelDuration(unit): the span of a unit's cast or channel
-- as a duration object.
--
-- The span is the start and end C_Spell.UnitCastingInfo / C_Spell.UnitChannelInfo report, in
-- seconds, so the object and the info call cannot disagree about one cast. Each call builds a
-- new object; it keeps the span it was given and does not follow pushback.
--
-- The object comes from C_DurationUtil.CreateDuration, looked up at call time. With no such
-- constructor installed there is no object to hand back and both answer nothing, as they do for
-- a unit that is not casting.

local function span(info, unit)
    local name, _, _, startMs, endMs = info(unit)
    if not name or not startMs or not endMs then
        return
    end
    local make = C_DurationUtil and C_DurationUtil.CreateDuration
    if not make then
        return
    end
    local duration = make()
    duration:SetTimeFromStart(startMs / 1000, (endMs - startMs) / 1000)
    return duration
end

function UnitCastingDuration(unit)
    if type(unit) ~= "string" then
        error("Usage: UnitCastingDuration(unit)", 2)
    end
    return span(C_Spell.UnitCastingInfo, unit)
end

function UnitChannelDuration(unit)
    if type(unit) ~= "string" then
        error("Usage: UnitChannelDuration(unit)", 2)
    end
    return span(C_Spell.UnitChannelInfo, unit)
end
