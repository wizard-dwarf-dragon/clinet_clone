-- Bare number helpers of the later clients, and the `MathUtil` constants beside them. Every
-- function is a pure function of its arguments except `GetTickTime` and `FrameDeltaLerp`, which
-- read the length of the frame being drawn.

local floor, ceil, abs, sqrt = math.floor, math.ceil, math.abs, math.sqrt

MathUtil = {
    Epsilon = 0.000001,
    ApproxZero = 0.000001,
    ApproxOne = 0.999999,
}

-- Halves go away from zero on both sides of it: 2.5 is 3 and -2.5 is -3.
function Round(value)
    if value >= 0 then
        return floor(value + 0.5)
    end
    return ceil(value - 0.5)
end

function Square(value)
    return value * value
end

function Negate(value)
    return -value
end

function NegateIf(value, condition)
    if condition then
        return -value
    end
    return value
end

function Sign(value)
    if value < 0 then
        return -1
    elseif value > 0 then
        return 1
    end
    return 0
end

-- The upper bound is tested first, so a range written backwards answers its second bound.
function Clamp(value, lower, upper)
    if value > upper then
        return upper
    end
    if value < lower then
        return lower
    end
    return value
end

function Saturate(value)
    return Clamp(value, 0, 1)
end

-- Weighted as two shares of the ends, so an amount of exactly 0 or 1 answers that end unchanged.
function Lerp(from, to, amount)
    return (1 - amount) * from + amount * to
end

-- Where `value` sits between two ends, as a fraction that is not held to 0..1. Two equal ends
-- make an empty span, which answers 0.
function PercentageBetween(value, from, to)
    local span = to - from
    if span == 0 then
        return 0
    end
    return (value - from) / span
end

function ClampedPercentageBetween(value, from, to)
    return Saturate(PercentageBetween(value, from, to))
end

-- `value` folded into 0..modulus, counting a negative value back from the top.
function ClampMod(value, modulus)
    return ((value % modulus) + modulus) % modulus
end

function ClampDegrees(degrees)
    return ClampMod(degrees, 360)
end

-- A 1-based index folded into 1..max: max + 1 is 1 again.
function Wrap(value, max)
    return (value - 1) % max + 1
end

function WithinRange(value, lower, upper)
    return value >= lower and value <= upper
end

function WithinRangeExclusive(value, lower, upper)
    return value > lower and value < upper
end

function ApproximatelyEqual(a, b, epsilon)
    return abs(a - b) < (epsilon or MathUtil.Epsilon)
end

function RandomFloatInRange(lower, upper)
    return Lerp(lower, upper, math.random())
end

-- Despite the name, `digits` counts places after the decimal point: 3.14159 to 2 is 3.14.
-- Callers in the wild rely on that reading.
function RoundToSignificantDigits(value, digits)
    local scale = 10 ^ digits
    return Round(value * scale) / scale
end

function RoundToNearestMultiple(value, multiple)
    return Round(value / multiple) * multiple
end

function CalculateDistanceSq(x1, y1, x2, y2)
    local dx, dy = x2 - x1, y2 - y1
    return dx * dx + dy * dy
end

function CalculateDistance(x1, y1, x2, y2)
    return sqrt(CalculateDistanceSq(x1, y1, x2, y2))
end

function CalculateAngleBetween(x1, y1, x2, y2)
    return math.atan2(y2 - y1, x2 - x1)
end

-- The seconds the frame being drawn took. The host writes `__benilla_tick` before any script
-- of the frame runs.
function GetTickTime()
    return __benilla_tick or 0
end

-- A lerp whose `amount` is a fraction per frame at sixty frames a second, stretched to the time
-- that passed so the motion covers the same ground at any frame rate.
function DeltaLerp(from, to, amount, elapsed)
    return Lerp(from, to, Saturate(amount * elapsed * 60))
end

function FrameDeltaLerp(from, to, amount)
    return DeltaLerp(from, to, amount, GetTickTime())
end

-- A counter: each call steps it first and answers the new count, so a counter started at 0
-- answers 1 on its first call.
function CreateCounter(start, step)
    local count = start or 0
    local stride = step or 1
    return function()
        count = count + stride
        return count
    end
end

-- A running total. `Add` and `Subtract` answer the total they leave.
AccumulatorMixin = {}

function AccumulatorMixin:Init(start)
    self.count = start or 0
end

function AccumulatorMixin:Reset(start)
    self.count = start or 0
end

function AccumulatorMixin:Add(value)
    self.count = self.count + value
    return self.count
end

function AccumulatorMixin:Subtract(value)
    self.count = self.count - value
    return self.count
end

function AccumulatorMixin:Count()
    return self.count
end

function CreateAccumulator(start)
    return CreateAndInitFromMixin(AccumulatorMixin, start)
end
