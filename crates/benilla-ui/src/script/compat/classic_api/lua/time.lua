-- Durations in seconds: the unit constants, the split into days/hours/minutes/seconds and the
-- clock text built from it.

SECONDS_PER_MIN = 60
SECONDS_PER_HOUR = 3600
SECONDS_PER_DAY = 86400
SECONDS_PER_MONTH = 2592000
SECONDS_PER_YEAR = 31104000

-- The two clock layouts. A locale file that set either before this one keeps its own.
if HOURS_MINUTES_SECONDS == nil then
    HOURS_MINUTES_SECONDS = "%.2d:%.2d:%.2d"
end
if MINUTES_SECONDS == nil then
    MINUTES_SECONDS = "%.2d:%.2d"
end

function SecondsToMinutes(seconds)
    return seconds / 60
end

function MinutesToSeconds(minutes)
    return minutes * 60
end

-- A duration as whole days, hours, minutes and seconds, with the fraction of a second left
-- over under `milliseconds`. A negative duration reads as zero.
function ConvertSecondsToUnits(duration)
    local left = duration
    if left < 0 then
        left = 0
    end
    local units = {}
    units.days = math.floor(left / 86400)
    left = left - units.days * 86400
    units.hours = math.floor(left / 3600)
    left = left - units.hours * 3600
    units.minutes = math.floor(left / 60)
    left = left - units.minutes * 60
    units.seconds = math.floor(left)
    units.milliseconds = left - units.seconds
    return units
end

-- "mm:ss", or "hh:mm:ss" once there is an hour to show or the caller asks for the hours
-- anyway. The clock shows the hours past the last whole day, as the later clients' does.
function SecondsToClock(seconds, displayZeroHours)
    local units = ConvertSecondsToUnits(seconds)
    if units.hours > 0 or displayZeroHours then
        return string.format(HOURS_MINUTES_SECONDS, units.hours, units.minutes, units.seconds)
    end
    return string.format(MINUTES_SECONDS, units.minutes, units.seconds)
end
