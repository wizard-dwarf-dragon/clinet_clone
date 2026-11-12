-- C_DurationUtil: duration objects and the text bindings that print them.
--
-- A duration object is a time span in GetTime() seconds: a start, a length and a mod rate. A
-- text binding owns a font string, a duration and a format, and rewrites the font string as the
-- span runs down, so an addon's cast bar or cooldown text needs no OnUpdate of its own.
--
-- Both kinds are empty tables behind a locked metatable; what they hold lives in weak-keyed
-- side tables, so a script can neither read nor forge the fields. (The reference hands out
-- userdata; `type()` is the one place the difference shows.) Numbers are printed by the
-- formatter C_StringUtil.CreateNumericRuleFormatter makes, through its own FormatNumber.
--
-- The Evaluate... methods, SetClock and the colour-curve methods are not provided.

C_DurationUtil = C_DurationUtil or {}

local INF = 1 / 0
local weak_keys = { __mode = "k" }

local function is_finite(x)
    return type(x) == "number" and x == x and x ~= INF and x ~= -INF
end

local function bad(position, usage)
    error("bad argument #" .. position .. " to '?' (Usage: " .. usage .. ")", 3)
end

-- A formatter names itself through tostring; nothing else carries that prefix.
local function is_formatter(value)
    local kind = type(value)
    if kind ~= "table" and kind ~= "userdata" then
        return false
    end
    local ok, text = pcall(tostring, value)
    return ok and type(text) == "string" and string.find(text, "^NumericRuleFormatter: ") ~= nil
end

-- DurationTimeModifier: absent reads as RealTime (0); BaseTime is 1; nothing else is one.
local function modifier_of(value)
    if value == nil then
        return 0
    end
    if value == 0 or value == 1 then
        return value
    end
end

---------------------------------------------------------------------------------------------
-- Duration objects

local spans = setmetatable({}, weak_keys)
local Duration = {}
local duration_meta = { __index = Duration, __metatable = false }
duration_meta.__tostring = function()
    return "LuaDurationObject"
end

local function new_duration(start, length, rate)
    local object = setmetatable({}, duration_meta)
    spans[object] = { start = start or 0, length = length or 0, rate = rate or 1 }
    return object
end

local function length_of(span, modifier)
    if modifier == 1 then
        return span.length / span.rate
    end
    return span.length
end

local function elapsed_of(span, modifier, now)
    local gone = now - span.start
    local whole = length_of(span, modifier)
    if gone <= 0 then
        return 0
    end
    if gone >= whole then
        return whole
    end
    return gone
end

-- One reading of a span, by DurationTextBindingProperty number.
local readers = {
    [0] = function(span, m, now)
        return length_of(span, m) - elapsed_of(span, m, now)
    end,
    [1] = function(span, m, now)
        local whole = length_of(span, m)
        if whole <= 0 then
            return 0
        end
        return (whole - elapsed_of(span, m, now)) / whole
    end,
    [2] = elapsed_of,
    [3] = function(span, m, now)
        local whole = length_of(span, m)
        if whole <= 0 then
            return 1
        end
        return elapsed_of(span, m, now) / whole
    end,
    [4] = length_of,
    [5] = function(span)
        return span.start
    end,
    [6] = function(span, m)
        return span.start + length_of(span, m)
    end,
}

local function reading(name, result, read)
    local usage = "local " .. result .. " = self:" .. name .. "([modifier])"
    Duration[name] = function(self, modifier)
        local span = spans[self]
        if not span then
            bad(1, usage)
        end
        local m = modifier_of(modifier)
        if not m then
            bad(2, usage)
        end
        return read(span, m, GetTime())
    end
end

reading("GetStartTime", "startTime", readers[5])
reading("GetEndTime", "endTime", readers[6])
reading("GetTotalDuration", "totalDuration", readers[4])
reading("GetElapsedDuration", "elapsedDuration", readers[2])
reading("GetRemainingDuration", "remainingDuration", readers[0])
reading("GetElapsedPercent", "elapsedPercent", readers[3])
reading("GetRemainingPercent", "remainingPercent", readers[1])
reading("HasStarted", "hasStarted", function(span, _, now)
    return now >= span.start
end)
reading("HasExpired", "hasExpired", function(span, m, now)
    return now >= span.start + length_of(span, m)
end)
reading("IsActive", "isActive", function(span, m, now)
    return now >= span.start and now < span.start + length_of(span, m)
end)

local function printing(name, property)
    local usage = "local text = self:" .. name .. "(formatter [, modifier])"
    Duration[name] = function(self, formatter, modifier)
        local span = spans[self]
        if not span then
            bad(1, usage)
        end
        if not is_formatter(formatter) then
            bad(2, usage)
        end
        local m = modifier_of(modifier)
        if not m then
            bad(3, usage)
        end
        return formatter:FormatNumber(readers[property](span, m, GetTime()))
    end
end

printing("FormatElapsedDuration", 2)
printing("FormatRemainingDuration", 0)
printing("FormatTotalDuration", 4)

local function own_span(self, usage)
    local span = spans[self]
    if not span then
        bad(1, usage)
    end
    return span
end

function Duration:IsZero()
    return own_span(self, "local isZero = self:IsZero()").length == 0
end

function Duration:GetModRate()
    return own_span(self, "local modRate = self:GetModRate()").rate
end

function Duration:GetClockTime()
    own_span(self, "local time = self:GetClockTime()")
    return GetTime()
end

function Duration:GetClock()
    own_span(self, "local clock = self:GetClock()")
    return nil
end

function Duration:HasSecretValues()
    own_span(self, "local hasSecretValues = self:HasSecretValues()")
    return false
end

-- The optional mod rate: 1 when absent, otherwise a finite number above zero.
local function rate_of(value)
    if value == nil then
        return 1
    end
    if is_finite(value) and value > 0 then
        return value
    end
end

local function store(span, start, length, rate)
    span.start = start
    span.length = length > 0 and length or 0
    span.rate = rate
end

function Duration:SetTimeFromStart(startTime, duration, modRate)
    local usage = "self:SetTimeFromStart(startTime, duration [, modRate])"
    local span = own_span(self, usage)
    if not is_finite(startTime) then
        bad(2, usage)
    end
    if not is_finite(duration) then
        bad(3, usage)
    end
    local rate = rate_of(modRate)
    if not rate then
        bad(4, usage)
    end
    store(span, startTime, duration, rate)
end

function Duration:SetTimeFromEnd(endTime, duration, modRate)
    local usage = "self:SetTimeFromEnd(endTime, duration [, modRate])"
    local span = own_span(self, usage)
    if not is_finite(endTime) then
        bad(2, usage)
    end
    if not is_finite(duration) then
        bad(3, usage)
    end
    local rate = rate_of(modRate)
    if not rate then
        bad(4, usage)
    end
    local length = duration > 0 and duration or 0
    store(span, endTime - length, length, rate)
end

function Duration:SetTimeSpan(startTime, endTime)
    local usage = "self:SetTimeSpan(startTime, endTime)"
    local span = own_span(self, usage)
    if not is_finite(startTime) then
        bad(2, usage)
    end
    if not is_finite(endTime) then
        bad(3, usage)
    end
    store(span, startTime, endTime - startTime, 1)
end

function Duration:Reset()
    store(own_span(self, "self:Reset()"), 0, 0, 1)
end

function Duration:SetToDefaults()
    store(own_span(self, "self:SetToDefaults()"), 0, 0, 1)
end

function Duration:Assign(other)
    local usage = "self:Assign(other)"
    local span = own_span(self, usage)
    local from = spans[other]
    if not from then
        bad(2, usage)
    end
    store(span, from.start, from.length, from.rate)
end

function Duration:Copy()
    local span = own_span(self, "local copy = self:Copy()")
    return new_duration(span.start, span.length, span.rate)
end

function C_DurationUtil.CreateDuration()
    return new_duration()
end

---------------------------------------------------------------------------------------------
-- Text bindings

local bindings = setmetatable({}, weak_keys)
local Binding = {}
local binding_meta = { __index = Binding, __metatable = false }
binding_meta.__tostring = function()
    return "DurationTextBinding"
end

-- The enabled bindings, in the order they were enabled. The list holds them strongly: an
-- enabled binding keeps writing after the script has dropped its last reference.
local running = {}
-- The hidden frame whose OnUpdate walks `running`; built on the first enable, because no
-- widget can be made while this file loads.
local ticker

local function blank(state)
    state.fontString, state.duration, state.formatter = nil, nil, nil
    state.pattern, state.parts = nil, {}
    state.expired, state.zero = nil, nil
    state.modifier, state.interval, state.written = 0, 0, -INF
end

local function has_format(state)
    return state.formatter ~= nil or state.pattern ~= nil
end

local function span_of(state)
    return state.duration and spans[state.duration]
end

local function read(state, property, now)
    local span = span_of(state)
    if not span then
        return 0
    end
    return readers[property](span, state.modifier, now)
end

-- The text the binding stands for at this moment. Raises what the formatter raises.
local function compose(state)
    if not has_format(state) then
        return ""
    end
    local now = GetTime()
    local span = span_of(state)
    if state.zero and (not span or span.length == 0) then
        return state.zero
    end
    if state.expired and (not span or now >= span.start + length_of(span, state.modifier)) then
        return state.expired
    end
    if state.formatter then
        return state.formatter:FormatNumber(read(state, 0, now))
    end
    -- Each "{}" takes the next component; one with no component left prints nothing.
    local pieces, taken, from = {}, 0, 1
    while true do
        local open = string.find(state.pattern, "{}", from, true)
        if not open then
            break
        end
        table.insert(pieces, string.sub(state.pattern, from, open - 1))
        taken = taken + 1
        local part = state.parts[taken]
        if part then
            table.insert(pieces, part.formatter:FormatNumber(read(state, part.property, now)))
        end
        from = open + 2
    end
    table.insert(pieces, string.sub(state.pattern, from))
    return table.concat(pieces)
end

-- Write the text into the font string, when there is one and the text differs from what it shows.
local function write(state)
    if not (has_format(state) and state.fontString) then
        return
    end
    state.written = GetTime()
    local ok, text = pcall(compose, state)
    if ok and state.fontString:GetText() ~= text then
        state.fontString:SetText(text)
    end
end

local function tick()
    local now = GetTime()
    -- A write can run script (a hooked SetText) that disables bindings, so the list is
    -- walked from a copy.
    local list = {}
    for i = 1, table.getn(running) do
        list[i] = running[i]
    end
    for i = 1, table.getn(list) do
        local state = list[i]
        if state.enabled and (state.interval <= 0 or now - state.written >= state.interval) then
            write(state)
        end
    end
end

local function enable(state, on)
    if on then
        if state.enabled then
            return
        end
        state.enabled = true
        table.insert(running, state)
        if not ticker then
            ticker = CreateFrame("Frame")
            ticker:SetScript("OnUpdate", tick)
        end
        ticker:Show()
        write(state)
        return
    end
    if not state.enabled then
        return
    end
    state.enabled = false
    for i = table.getn(running), 1, -1 do
        if running[i] == state then
            table.remove(running, i)
        end
    end
    if ticker and table.getn(running) == 0 then
        ticker:Hide()
    end
end

local function new_binding()
    local object = setmetatable({}, binding_meta)
    local state = { enabled = false }
    blank(state)
    bindings[object] = state
    return object, state
end

-- Everything but the enabled flag.
local function configure(to, from)
    if to == from then
        return
    end
    to.fontString, to.duration, to.formatter = from.fontString, from.duration, from.formatter
    to.pattern, to.parts = from.pattern, {}
    for i = 1, table.getn(from.parts) do
        to.parts[i] = { property = from.parts[i].property, formatter = from.parts[i].formatter }
    end
    to.expired, to.zero = from.expired, from.zero
    to.modifier, to.interval, to.written = from.modifier, from.interval, -INF
end

local function own(self, usage)
    local state = bindings[self]
    if not state then
        bad(1, usage)
    end
    return state
end

local function is_font_string(value)
    if type(value) ~= "table" then
        return false
    end
    local ok, kind = pcall(function()
        return value:GetObjectType()
    end)
    return ok and kind == "FontString"
end

local function is_text(value)
    return type(value) == "string" or type(value) == "number"
end

function Binding:SetFontString(fontString)
    local usage = "self:SetFontString(fontString)"
    local state = own(self, usage)
    if not is_font_string(fontString) then
        bad(2, usage)
    end
    state.fontString = fontString
end

function Binding:GetFontString()
    return own(self, "local fontString = self:GetFontString()").fontString
end

function Binding:SetDuration(duration)
    local usage = "self:SetDuration(duration)"
    local state = own(self, usage)
    if not spans[duration] then
        bad(2, usage)
    end
    state.duration = duration
end

function Binding:GetDuration()
    return own(self, "local duration = self:GetDuration()").duration
end

function Binding:SetFormatter(formatter)
    local usage = "self:SetFormatter(formatter)"
    local state = own(self, usage)
    if not is_formatter(formatter) then
        bad(2, usage)
    end
    state.formatter, state.pattern, state.parts = formatter, nil, {}
end

function Binding:SetTextFormat(formatString, components)
    local usage = "self:SetTextFormat(formatString, components)"
    local state = own(self, usage)
    if not is_text(formatString) then
        bad(2, usage)
    end
    if type(components) ~= "table" then
        bad(3, usage)
    end
    local parts = {}
    for i = 1, table.getn(components) do
        local entry = components[i]
        if type(entry) ~= "table" then
            bad(3, usage)
        end
        local property = entry.property
        if not (readers[property] and is_formatter(entry.formatter)) then
            bad(3, usage)
        end
        parts[i] = { property = property, formatter = entry.formatter }
    end
    state.formatter, state.pattern, state.parts = nil, tostring(formatString), parts
end

local function text_slot(setter, getter, field)
    local set_usage = "self:" .. setter .. "([text])"
    Binding[setter] = function(self, text)
        local state = own(self, set_usage)
        if text ~= nil and not is_text(text) then
            bad(2, set_usage)
        end
        state[field] = text ~= nil and tostring(text) or nil
    end
    local get_usage = "local text = self:" .. getter .. "()"
    Binding[getter] = function(self)
        return own(self, get_usage)[field]
    end
end

text_slot("SetExpiredText", "GetExpiredText", "expired")
text_slot("SetZeroDurationText", "GetZeroDurationText", "zero")

function Binding:SetUpdateInterval(seconds)
    local usage = "self:SetUpdateInterval(seconds)"
    local state = own(self, usage)
    if not (is_finite(seconds) and seconds >= 0) then
        bad(2, usage)
    end
    state.interval = seconds
end

function Binding:GetUpdateInterval()
    return own(self, "local seconds = self:GetUpdateInterval()").interval
end

function Binding:SetTimeModifier(modifier)
    local usage = "self:SetTimeModifier(modifier)"
    local state = own(self, usage)
    if modifier == nil or not modifier_of(modifier) then
        bad(2, usage)
    end
    state.modifier = modifier
end

function Binding:GetTimeModifier()
    return own(self, "local modifier = self:GetTimeModifier()").modifier
end

function Binding:SetEnabled(enabled)
    enable(own(self, "self:SetEnabled(enabled)"), enabled and true or false)
end

function Binding:Enable()
    enable(own(self, "self:Enable()"), true)
end

function Binding:Disable()
    enable(own(self, "self:Disable()"), false)
end

function Binding:IsEnabled()
    return own(self, "local enabled = self:IsEnabled()").enabled
end

function Binding:GetFormattedText()
    return compose(own(self, "local text = self:GetFormattedText()"))
end

function Binding:UpdateFontString()
    write(own(self, "self:UpdateFontString()"))
end

function Binding:CanFormatText()
    return has_format(own(self, "local canFormat = self:CanFormatText()"))
end

function Binding:CanUpdateFontString()
    local state = own(self, "local canUpdate = self:CanUpdateFontString()")
    return has_format(state) and state.fontString ~= nil
end

function Binding:Copy()
    local state = own(self, "local copy = self:Copy()")
    local copy, copied = new_binding()
    configure(copied, state)
    return copy
end

function Binding:Assign(other)
    local usage = "self:Assign(other)"
    local state = own(self, usage)
    local from = bindings[other]
    if not from then
        bad(2, usage)
    end
    configure(state, from)
end

function Binding:SetToDefaults()
    local state = own(self, "self:SetToDefaults()")
    enable(state, false)
    blank(state)
end

function Binding:HasSecretValues()
    own(self, "local hasSecretValues = self:HasSecretValues()")
    return false
end

function C_DurationUtil.CreateDurationTextBinding()
    local object = new_binding()
    return object
end
