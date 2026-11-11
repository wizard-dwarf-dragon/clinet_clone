-- Number formatting: BreakUpLargeNumbers, AbbreviateNumbers, AbbreviateLargeNumbers,
-- C_StringUtil.GetDefaultAbbreviationBreakpoints, C_StringUtil.CreateNumericRuleFormatter and
-- Enum.NumericRuleFormatRounding.
--
-- Digit grouping follows the `breakUpLargeNumbers` CVar (0 switches it off). The separators and
-- unit words are global strings read at call time, so a locale or an addon that redefines one is
-- honoured; a name that holds no string contributes "". 1.12's GlobalStrings has none of these
-- names, so the enUS texts are defined here.

LARGE_NUMBER_SEPERATOR = LARGE_NUMBER_SEPERATOR or ","
DECIMAL_SEPERATOR = DECIMAL_SEPERATOR or "."
FIRST_NUMBER = FIRST_NUMBER or "thousand"
FIRST_NUMBER_CAP = FIRST_NUMBER_CAP or " K"
FIRST_NUMBER_CAP_NO_SPACE = FIRST_NUMBER_CAP_NO_SPACE or "K"
SECOND_NUMBER = SECOND_NUMBER or "million"
SECOND_NUMBER_CAP = SECOND_NUMBER_CAP or " M"
SECOND_NUMBER_CAP_NO_SPACE = SECOND_NUMBER_CAP_NO_SPACE or "M"
THIRD_NUMBER = THIRD_NUMBER or "billion"
FOURTH_NUMBER = FOURTH_NUMBER or "trillion"

local type, tonumber, tostring, error, rawget = type, tonumber, tostring, error, rawget
local floor, abs, format, getglobal = math.floor, math.abs, string.format, getglobal
local s_len, s_sub = string.len, string.sub
local fmod = math.fmod or math.mod
local GetCVar, GetLocale = GetCVar, GetLocale

local function isnum(v)
  local t = type(v)
  return (t == "number" or t == "string") and tonumber(v) ~= nil
end

local function gstr(name)
  local v = getglobal(name)
  if type(v) == "string" then return v end
  return ""
end

local function is_asian(locale) return locale == "koKR" or locale == "zhCN" or locale == "zhTW" end
local function client_asian() return is_asian(GetLocale()) end

local NUMBER_BP = {
  { 1e13, "FOURTH_NUMBER_CAP_NO_SPACE", 1e12, 1 }, { 1e12, "FOURTH_NUMBER_CAP_NO_SPACE", 1e11, 10 },
  { 1e10, "THIRD_NUMBER_CAP_NO_SPACE", 1e9, 1 },   { 1e9, "THIRD_NUMBER_CAP_NO_SPACE", 1e8, 10 },
  { 1e7, "SECOND_NUMBER_CAP_NO_SPACE", 1e6, 1 },   { 1e6, "SECOND_NUMBER_CAP_NO_SPACE", 1e5, 10 },
  { 1e4, "FIRST_NUMBER_CAP_NO_SPACE", 1e3, 1 },    { 1e3, "FIRST_NUMBER_CAP_NO_SPACE", 1e2, 10 },
}
local NUMBER_BP_ASIAN = {
  { 1e9, "SECOND_NUMBER_CAP_NO_SPACE", 1e8, 1 }, { 1e8, "SECOND_NUMBER_CAP_NO_SPACE", 1e7, 10 },
  { 1e5, "FIRST_NUMBER_CAP_NO_SPACE", 1e4, 1 },  { 1e4, "FIRST_NUMBER_CAP_NO_SPACE", 1e3, 10 },
}
local LARGE_BP = { { 1e8, "SECOND_NUMBER_CAP", 1e6, 1 }, { 1e5, "FIRST_NUMBER_CAP", 1e3, 1 } }
local LARGE_BP_ASIAN = {
  { 1e10, "SECOND_NUMBER_CAP", 1e8, 1 }, { 1e8, "SECOND_NUMBER_CAP", 1e6, 100 }, { 1e6, "FIRST_NUMBER_CAP", 1e4, 1 },
}
local SCALES = { { 1e12, "FOURTH_NUMBER" }, { 1e9, "THIRD_NUMBER" }, { 1e6, "SECOND_NUMBER" } }
local SCALES_ASIAN = { { 1e12, "FOURTH_NUMBER" }, { 1e8, "THIRD_NUMBER" }, { 1e4, "SECOND_NUMBER" } }

local function whole(w) return format("%.0f", w) end
local function luanumber(v) return format("%.14g", v) end

local function grouped(w)
  local digits = whole(w)
  if tonumber(GetCVar("breakUpLargeNumbers") or 1) == 0 then return digits end
  local sep = gstr("LARGE_NUMBER_SEPERATOR")
  local n = s_len(digits)
  local out = ""
  for i = 1, n do
    if i > 1 and (n - i + 1) % 3 == 0 then out = out .. sep end
    out = out .. s_sub(digits, i, i)
  end
  return out
end

local function signed_whole(v)
  local w = floor(abs(v))
  if v < 0 and w ~= 0 then return "-" .. grouped(w) end
  return grouped(w)
end

local function break_up(v, natural)
  if natural then
    local scales = client_asian() and SCALES_ASIAN or SCALES
    for i = 1, 3 do
      local s = scales[i]
      if v >= s[1] then
        local tenths = floor(v / (s[1] / 10))
        local w = floor(tenths / 10)
        local num = whole(w)
        local digit = tenths - w * 10
        if tenths < 1000 and digit ~= 0 then num = num .. gstr("DECIMAL_SEPERATOR") .. whole(digit) end
        return num .. " " .. gstr(s[2])
      end
    end
    return signed_whole(v)
  end
  local a = abs(v)
  if a >= 1000 or a == floor(a) then return signed_whole(v) end
  local tenths = floor(a * 10 + 0.5)
  local w = floor(tenths / 10)
  return (v < 0 and "-" or "") .. whole(w) .. gstr("DECIMAL_SEPERATOR") .. whole(tenths - w * 10)
end

local function abbreviate(v, sigDiv, fracDiv, label, roundWhole)
  local q = floor(v / sigDiv) / fracDiv
  if roundWhole then q = floor(q + 0.5) end
  return luanumber(q) .. label
end

-- returns asian, breakpointData (or nil)
local function read_options(options)
  local asian, data = client_asian(), nil
  if type(options) == "table" then
    if type(options.locale) == "string" then asian = is_asian(options.locale) end
    if type(options.breakpointData) == "table" then data = options.breakpointData end
  end
  return asian, data
end

local function field_number(entry, key, fn)
  local v = entry[key]
  if not isnum(v) then error(fn .. ": breakpointData entry needs a number '" .. key .. "'", 0) end
  return tonumber(v)
end

local function walk_data(data, v, roundWhole, fn)
  local i = 1
  while true do
    local entry = rawget(data, i)
    if entry == nil then return nil end
    if type(entry) ~= "table" then error(fn .. ": breakpointData entry " .. i .. " is not a table", 0) end
    if v >= field_number(entry, "breakpoint", fn) then
      local sigDiv = field_number(entry, "significandDivisor", fn)
      local fracDiv = field_number(entry, "fractionDivisor", fn)
      local abbreviation = entry.abbreviation
      if type(abbreviation) ~= "string" then
        error(fn .. ": breakpointData entry needs a string 'abbreviation'", 0)
      end
      local isGlobal = entry.abbreviationIsGlobal
      if isGlobal == nil or isGlobal then abbreviation = gstr(abbreviation) end
      return abbreviate(v, sigDiv, fracDiv, abbreviation, roundWhole)
    end
    i = i + 1
  end
end

local function walk_defaults(data, v, roundWhole)
  for i = 1, table.getn(data) do
    local b = data[i]
    if v >= b[1] then return abbreviate(v, b[3], b[4], gstr(b[2]), roundWhole) end
  end
  return nil
end

function BreakUpLargeNumbers(largeNumber, natural)
  if not isnum(largeNumber) then error("Usage: BreakUpLargeNumbers(largeNumber [, natural])", 0) end
  return break_up(tonumber(largeNumber), natural and true or false)
end

function AbbreviateNumbers(number, options)
  if not isnum(number) then error("Usage: AbbreviateNumbers(number [, options])", 0) end
  local v = tonumber(number)
  local asian, data = read_options(options)
  local s
  if data then s = walk_data(data, v, false, "AbbreviateNumbers")
  else s = walk_defaults(asian and NUMBER_BP_ASIAN or NUMBER_BP, v, false) end
  return s or luanumber(v)
end

function AbbreviateLargeNumbers(number, options)
  if not isnum(number) then error("Usage: AbbreviateLargeNumbers(number [, options])", 0) end
  local v = tonumber(number)
  local asian, data = read_options(options)
  local roundWhole = not asian
  local s
  if data then s = walk_data(data, v, roundWhole, "AbbreviateLargeNumbers")
  else s = walk_defaults(asian and LARGE_BP_ASIAN or LARGE_BP, v, roundWhole) end
  return s or break_up(v, false)
end

C_StringUtil = C_StringUtil or {}

function C_StringUtil.GetDefaultAbbreviationBreakpoints(locale)
  local asian
  if type(locale) == "string" then asian = is_asian(locale) else asian = client_asian() end
  local data = asian and NUMBER_BP_ASIAN or NUMBER_BP
  local out = {}
  for i = 1, table.getn(data) do
    local b = data[i]
    out[i] = {
      breakpoint = b[1], abbreviation = b[2], significandDivisor = b[3], fractionDivisor = b[4],
      abbreviationIsGlobal = true,
    }
  end
  return out
end

------------------------------------------------------------------------------------------------
-- NumericRuleFormatter
------------------------------------------------------------------------------------------------
Enum = Enum or {}
Enum.NumericRuleFormatRounding = { Nearest = 0, Up = 1, Down = 2 }

local HUGE = math.huge or 1 / 0
local function finite(v) return v == v and v ~= HUGE and v ~= -HUGE end

local function snap(x, step, rounding)
  if not (step > 0) then return x end
  local r = fmod(x, step)
  if r == 0 then return x end
  local inward = x - r
  local outward = r > 0 and inward + step or inward - step
  local up = r > 0 and outward or inward
  local down = r > 0 and inward or outward
  if rounding == 1 then return up end
  if rounding == 2 then return down end
  local goUp
  if r > 0 then goUp = 2 * r >= step else goUp = -2 * r <= step end
  return goUp and up or down
end

-- formatter object -> its breakpoint list (largest threshold first). Weak keys: the state dies with it.
local states = setmetatable({}, { __mode = "k" })

-- Field readers return ok, value, present
local function read_number(t, key)
  local v = t[key]
  if v == nil then return true, nil, false end
  if not isnum(v) then return false end
  return true, tonumber(v), true
end

local function read_rounding(t)
  local ok, v, present = read_number(t, "rounding")
  if not ok then return false end
  if not present then return true, 0 end
  if v ~= 0 and v ~= 1 and v ~= 2 then return false end
  return true, v
end

-- returns breakpoint or nil, depth, field, notFinite
local function read_breakpoint(t)
  if type(t) ~= "table" then return nil, 0 end
  local bp = { step = 0, rounding = 0, components = {} }
  local ok, v, present = read_number(t, "threshold")
  if not ok or not present then return nil, 1, "threshold" end
  if not finite(v) then return nil, 1, "threshold", true end
  bp.threshold = v
  ok, v, present = read_number(t, "step")
  if not ok then return nil, 1, "step" end
  if present then bp.step = v end
  ok, v = read_rounding(t)
  if not ok then return nil, 1, "rounding" end
  bp.rounding = v
  ok, v, present = read_number(t, "min")
  if not ok then return nil, 1, "min" end
  if present then bp.min = v end
  ok, v, present = read_number(t, "max")
  if not ok then return nil, 1, "max" end
  if present then bp.max = v end
  local f = t.format
  if type(f) ~= "string" and type(f) ~= "number" then return nil, 1, "format" end
  bp.format = tostring(f)
  local list = t.components
  if list ~= nil and type(list) ~= "table" then return nil, 1, "components" end
  if list then
    local i = 1
    while true do
      local c = rawget(list, i)
      if c == nil then break end
      if type(c) ~= "table" then return nil, 2 end
      local comp = { div = 0, mod = 0, step = 0, rounding = 0 }
      ok, v, present = read_number(c, "div")
      if not ok then return nil, 3, "div" end
      if present then comp.div = v end
      ok, v, present = read_number(c, "mod")
      if not ok then return nil, 3, "mod" end
      if present then comp.mod = v end
      ok, v, present = read_number(c, "step")
      if not ok then return nil, 3, "step" end
      if present then comp.step = v end
      ok, v = read_rounding(c)
      if not ok then return nil, 3, "rounding" end
      comp.rounding = v
      bp.components[i] = comp
      i = i + 1
    end
  end
  return bp
end

local function raise_read(arg, depth, field, notFinite, usage)
  local n = arg + depth
  if not field then
    error("bad argument #" .. n .. " to '?' (Usage: " .. usage .. ")", 0)
  elseif notFinite then
    error("bad argument #" .. n .. " to '?' (Current Field: [" .. field .. "], must be a finite number - Usage: " .. usage .. ")", 0)
  else
    error("bad argument #" .. n .. " to '?' (Current Field: [" .. field .. "], Usage: " .. usage .. ")", 0)
  end
end

local function self_state(self, usage)
  local st = states[self]
  if not st then error("bad argument #1 to '?' (Usage: " .. usage .. ")", 0) end
  return st
end

local function copy_bp(bp)
  local c = { threshold = bp.threshold, step = bp.step, rounding = bp.rounding, min = bp.min, max = bp.max,
              format = bp.format, components = {} }
  for i = 1, table.getn(bp.components) do
    local s = bp.components[i]
    c.components[i] = { div = s.div, mod = s.mod, step = s.step, rounding = s.rounding }
  end
  return c
end

local methods = {}
local new_formatter

function methods:AddBreakpoint(breakpoint)
  local usage = "self:AddBreakpoint(breakpoint)"
  local st = self_state(self, usage)
  local bp, depth, field, notFinite = read_breakpoint(breakpoint)
  if not bp then raise_read(2, depth, field, notFinite, usage) end
  local n = table.getn(st)
  local at = n + 1
  for i = 1, n do
    if st[i].threshold < bp.threshold then at = i; break end
  end
  table.insert(st, at, bp)
end

function methods:SetBreakpoints(breakpoints)
  local usage = "self:SetBreakpoints(breakpoints)"
  local st = self_state(self, usage)
  if type(breakpoints) ~= "table" then error("bad argument #2 to '?' (Usage: " .. usage .. ")", 0) end
  local list, i = {}, 1
  while true do
    local entry = rawget(breakpoints, i)
    if entry == nil then break end
    local bp, depth, field, notFinite = read_breakpoint(entry)
    if not bp then raise_read(3, depth, field, notFinite, usage) end
    list[i] = bp
    i = i + 1
  end
  -- stable sort, largest threshold first (insertion sort keeps equal thresholds in their given order)
  local n = i - 1
  for a = 2, n do
    local item = list[a]
    local b = a - 1
    while b >= 1 and list[b].threshold < item.threshold do
      list[b + 1] = list[b]
      b = b - 1
    end
    list[b + 1] = item
  end
  for k = table.getn(st), 1, -1 do table.remove(st, k) end
  for k = 1, n do table.insert(st, list[k]) end
end

function methods:ClearBreakpoints()
  local st = self_state(self, "self:ClearBreakpoints()")
  for k = table.getn(st), 1, -1 do table.remove(st, k) end
end

function methods:GetBreakpoints()
  local st = self_state(self, "local breakpoints = self:GetBreakpoints()")
  local out = {}
  for i = 1, table.getn(st) do out[i] = copy_bp(st[i]) end
  return out
end

function methods:Copy()
  local st = self_state(self, "local copy = self:Copy()")
  local copy = new_formatter()
  local cs = states[copy]
  for i = 1, table.getn(st) do cs[i] = copy_bp(st[i]) end
  if table.setn then table.setn(cs, table.getn(st)) end
  return copy
end

function methods:FormatNumber(number)
  local usage = "local formatted = self:FormatNumber(number)"
  local st = self_state(self, usage)
  if number == nil then error("bad argument #2 to '?' (Usage: " .. usage .. ")", 0) end
  local value = isnum(number) and tonumber(number) or nil
  if not value or not finite(value) then
    error("bad argument #2 to '?' (must be a finite number - Usage: " .. usage .. ")", 0)
  end
  local bp
  for i = 1, table.getn(st) do
    if value >= st[i].threshold then bp = st[i]; break end
  end
  if not bp then return tostring(value) end
  local v = snap(value, bp.step, bp.rounding)
  if bp.min and v < bp.min then v = bp.min end
  if bp.max and v > bp.max then v = bp.max end
  local comps = bp.components
  local n = table.getn(comps)
  local ok, text
  if n == 0 then
    ok, text = pcall(format, bp.format, v)
  else
    local args = {}
    for i = 1, n do
      local c = comps[i]
      local x = v
      if c.div > 0 then x = x / c.div end
      if c.mod > 0 then x = fmod(x, c.mod) end
      args[i] = snap(x, c.step, c.rounding)
    end
    ok, text = pcall(format, bp.format, unpack(args, 1, n))
  end
  if not ok then error("NumericFormatter:FormatNumber(): " .. tostring(text), 0) end
  return text
end

local formatter_meta = {
  __index = methods,
  __metatable = false,
  __newindex = function() error("attempt to index a NumericRuleFormatter value", 2) end,
}
formatter_meta.__tostring = function(self)
  return "NumericRuleFormatter: " .. (states[self] and states[self].id or "?")
end

local next_id = 0
-- The formatter is a userdata where `newproxy` exists, and an empty locked table otherwise (the
-- one visible difference is what type() answers).
function new_formatter()
  local obj
  if newproxy then
    obj = newproxy(true)
    local mt = getmetatable(obj)
    mt.__index = methods
    mt.__tostring = formatter_meta.__tostring
    mt.__metatable = false
  else
    obj = setmetatable({}, formatter_meta)
  end
  next_id = next_id + 1
  states[obj] = { id = format("%08X", next_id) }
  return obj
end

function C_StringUtil.CreateNumericRuleFormatter()
  return new_formatter()
end
