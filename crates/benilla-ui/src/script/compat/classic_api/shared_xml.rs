//! ClassicAPI's backport of Blizzard's `Blizzard_SharedXML` utility layer: the pure-Lua helpers
//! that carry no engine state and are simply *absent* from 1.12 — maths, time, tables, colours,
//! texture markup, strings, varargs and the print/error plumbing.
//!
//! **Why this exists as one chunk.** `ClassicAPI.dll` ships a whole `!!!ClassicAPI` addon in its
//! resource section (a gzip per folder, each a length header plus the concatenated files) and
//! extracts it into `Interface/AddOns` at load. benilla loads no DLL, so none of that addon is
//! there — but this client already *claims to be* ClassicAPI (`CLASSIC_API_VERSION`,
//! `INTERFACE_VERSION`, and pfUI gates its whole load on the first). A client that says it is
//! ClassicAPI and then answers nil for `CopyTable` is worse than one that says neither: the
//! feature test passes and the call raises.
//!
//! So the names below are the ones where that gap is **cheap and unambiguous** to close: every
//! one is a pure function of its arguments with exactly one possible reading, none of them needs
//! a host feed, and each is transcribed from the shipped addon's own source rather than from
//! memory. What is deliberately NOT here is the half that is a *subsystem* — the scroll boxes,
//! the menu system, the pools, the layout frames, the secure state drivers, the interface-options
//! panel. Those are hundreds of mixins over widget behaviour benilla models differently, and a
//! half-built one is worse than an absent one. `docs/ADDON_COMPAT.md` carries the list.
//!
//! **The grammar matters.** This VM keeps 1.12's Lua 5.0 grammar (`script/lua50.rs`): no `...` as
//! a value, no `select`, no `string.match`/`gmatch`. ClassicAPI's own shipped source is already
//! written that way — it is a vanilla addon — so these bodies are its, not a re-derivation, and
//! the implicit `arg` table is the vararg channel throughout.
//!
//! **`tostringall` is deliberately absent**, though ClassicAPI provides it, for the same reason
//! `lua_ext.rs` leaves `strrev` out and `tests/stdlib.rs` pins it nil: it is a 2.0 name an addon
//! can feature-detect the client era with, and un-nilling one of those is a 1.12-fidelity call for
//! the whole corpus rather than a ClassicAPI one.

use mlua::Lua;

/// The chunk, in the grammar this VM parses. Loaded once at install.
const SHARED_XML: &str = r#"
-- ── MathUtil ───────────────────────────────────────────────────────────────────────────────────
-- `Round`, `Clamp`, `Saturate`, `Lerp`, `PercentageBetween`, `ClampedPercentageBetween`, `Square`
-- and `Negate` already live in `compat/classic_api/math_ext.rs`; this is the rest of the file.
MathUtil = MathUtil or { Epsilon = .000001 }
MathUtil.ApproxZero = MathUtil.Epsilon
MathUtil.ApproxOne = 1.0 - MathUtil.Epsilon

function CreateCounter(initialCount, step)
    local count = initialCount or 0
    step = step or 1
    return function()
        count = count + step
        return count
    end
end

function ClampMod(value, mod)
    local m = value - math.floor(value / mod) * mod
    return m - math.floor(m / mod) * mod
end

function ClampDegrees(value)
    return ClampMod(value, 360)
end

function Wrap(value, max)
    return (value - 1) - math.floor((value - 1) / max) * max + 1
end

function NegateIf(value, condition)
    if condition then return -value end
    return value
end

-- 60 fps is upstream's own reference rate: `amount` is "fraction per frame at 60", so the factor
-- is scaled by how long this frame actually took.
local TARGET_FRAME_PER_SEC = 60.0
function DeltaLerp(startValue, endValue, amount, timeSec)
    return Lerp(startValue, endValue, Saturate(amount * timeSec * TARGET_FRAME_PER_SEC))
end

-- The host stamps `__benilla_tick` with the frame's own elapsed seconds at the top of every tick
-- (`script/tick.rs`); 1.12 publishes no such number at all, and `FrameDeltaLerp` is unusable
-- without one.
function GetTickTime()
    return __benilla_tick or 0
end

function FrameDeltaLerp(startValue, endValue, amount)
    return DeltaLerp(startValue, endValue, amount, GetTickTime())
end

function RandomFloatInRange(minValue, maxValue)
    return Lerp(minValue, maxValue, math.random())
end

function RoundToSignificantDigits(value, numDigits)
    local multiplier = 10 ^ numDigits
    return Round(value * multiplier) / multiplier
end

function RoundToNearestMultiple(value, multiplier)
    return Round(value / multiplier) * multiplier
end

function Sign(value)
    if value > 0 then return 1 end
    if value == 0 then return 0 end
    return -1
end

function WithinRange(value, min, max)
    return value >= min and value <= max
end

function WithinRangeExclusive(value, min, max)
    return value > min and value < max
end

function ApproximatelyEqual(v1, v2, epsilon)
    return math.abs(v1 - v2) < (epsilon or MathUtil.Epsilon)
end

function CalculateDistanceSq(x1, y1, x2, y2)
    local dx = x2 - x1
    local dy = y2 - y1
    return (dx * dx) + (dy * dy)
end

function CalculateDistance(x1, y1, x2, y2)
    return math.sqrt(CalculateDistanceSq(x1, y1, x2, y2))
end

function CalculateAngleBetween(x1, y1, x2, y2)
    return math.atan2(y2 - y1, x2 - x1)
end

AccumulatorMixin = {}
function AccumulatorMixin:Init(initialCount) self.count = initialCount or 0 end
function AccumulatorMixin:Add(count) self.count = self.count + count return self.count end
function AccumulatorMixin:Subtract(count) self.count = self.count - count return self.count end
function AccumulatorMixin:Count() return self.count end
function CreateAccumulator(initialCount)
    return CreateAndInitFromMixin(AccumulatorMixin, initialCount)
end

-- ── TimeUtil ───────────────────────────────────────────────────────────────────────────────────
SECONDS_PER_MIN = 60
SECONDS_PER_HOUR = 60 * SECONDS_PER_MIN
SECONDS_PER_DAY = 24 * SECONDS_PER_HOUR
SECONDS_PER_MONTH = 30 * SECONDS_PER_DAY
SECONDS_PER_YEAR = 12 * SECONDS_PER_MONTH
-- The two clock formats `SecondsToClock` prints through. 1.12 ships neither; these are the
-- shipped addon's own enUS values, and a localization that defines them first keeps its own.
HOURS_MINUTES_SECONDS = HOURS_MINUTES_SECONDS or "%.2d:%.2d:%.2d"
MINUTES_SECONDS = MINUTES_SECONDS or "%.2d:%.2d"

function SecondsToMinutes(seconds) return seconds / SECONDS_PER_MIN end
function MinutesToSeconds(minutes) return minutes * SECONDS_PER_MIN end

function ConvertSecondsToUnits(timestamp)
    timestamp = math.max(timestamp, 0)
    local days = math.floor(timestamp / SECONDS_PER_DAY)
    timestamp = timestamp - (days * SECONDS_PER_DAY)
    local hours = math.floor(timestamp / SECONDS_PER_HOUR)
    timestamp = timestamp - (hours * SECONDS_PER_HOUR)
    local minutes = math.floor(timestamp / SECONDS_PER_MIN)
    timestamp = timestamp - (minutes * SECONDS_PER_MIN)
    local seconds = math.floor(timestamp)
    return {
        days = days,
        hours = hours,
        minutes = minutes,
        seconds = seconds,
        milliseconds = timestamp - seconds,
    }
end

function SecondsToClock(seconds, displayZeroHours)
    local units = ConvertSecondsToUnits(seconds)
    if units.hours > 0 or displayZeroHours then
        return string.format(HOURS_MINUTES_SECONDS, units.hours, units.minutes, units.seconds)
    end
    return string.format(MINUTES_SECONDS, units.minutes, units.seconds)
end

-- ── TableUtil ──────────────────────────────────────────────────────────────────────────────────
function CopyTable(settings, shallow)
    local copy = {}
    for k, v in pairs(settings) do
        if type(v) == "table" and not shallow then
            copy[k] = CopyTable(v)
        else
            copy[k] = v
        end
    end
    return copy
end

function CopyTableSafe(settings, shallow)
    if not settings then return nil end
    return CopyTable(settings, shallow)
end

function MergeTable(destination, source)
    for k, v in pairs(source) do destination[k] = v end
end

function tIndexOf(tbl, item)
    for i, v in ipairs(tbl) do
        if item == v then return i end
    end
end

-- A varargs list with nils in it loses its length through a plain `{...}`; `SafePack` records it
-- and `SafeUnpack` reads it back. `arg.n` is 5.0's own count, which is why this pair works here
-- at all without `select`.
function SafePack(...)
    local tbl = {}
    local n = arg.n or 0
    for i = 1, n do tbl[i] = arg[i] end
    tbl.n = n
    return tbl
end

function SafeUnpack(tbl, startIndex)
    return unpack(tbl, startIndex or 1, tbl.n)
end

function SafeLength(tbl)
    if not tbl then return 0 end
    local operatorCount = table.getn(tbl)
    local safePackCount = tbl.n
    if safePackCount and safePackCount > operatorCount then return safePackCount end
    return operatorCount
end

-- ── ColorUtil / Color ──────────────────────────────────────────────────────────────────────────
COLOR_FORMAT_RGBA = "RRGGBBAA"
COLOR_FORMAT_RGB = "RRGGBB"
COLOR_FORMAT_ARGB = "AARRGGBB"

function ExtractColorValueFromHex(str, index)
    return tonumber(string.sub(str, index, index + 1), 16) / 255
end

function CreateColorFromHexString(hexColor)
    if string.len(hexColor) == string.len(COLOR_FORMAT_ARGB) then
        local a = ExtractColorValueFromHex(hexColor, 1)
        local r = ExtractColorValueFromHex(hexColor, 3)
        local g = ExtractColorValueFromHex(hexColor, 5)
        local b = ExtractColorValueFromHex(hexColor, 7)
        return CreateColor(r, g, b, a)
    end
    error("CreateColorFromHexString input must be hexadecimal digits in this format: " ..
        COLOR_FORMAT_ARGB .. ".", 2)
end

function CreateColorFromRGBAHexString(hexColor)
    if string.len(hexColor) == string.len(COLOR_FORMAT_RGBA) then
        local r = ExtractColorValueFromHex(hexColor, 1)
        local g = ExtractColorValueFromHex(hexColor, 3)
        local b = ExtractColorValueFromHex(hexColor, 5)
        local a = ExtractColorValueFromHex(hexColor, 7)
        return CreateColor(r, g, b, a)
    end
    error("CreateColorFromRGBAHexString input must be hexadecimal digits in this format: " ..
        COLOR_FORMAT_RGBA .. ".", 2)
end

function CreateColorFromRGBHexString(hexColor)
    if string.len(hexColor) == string.len(COLOR_FORMAT_RGB) then
        local r = ExtractColorValueFromHex(hexColor, 1)
        local g = ExtractColorValueFromHex(hexColor, 3)
        local b = ExtractColorValueFromHex(hexColor, 5)
        return CreateColor(r, g, b, 1)
    end
    error("CreateColorFromRGBHexString input must be hexadecimal digits in this format: " ..
        COLOR_FORMAT_RGB .. ".", 2)
end

function CreateColorFromBestRGBHexString(hexColor)
    if string.len(hexColor) == string.len(COLOR_FORMAT_RGBA) then
        return CreateColorFromRGBAHexString(hexColor)
    elseif string.len(hexColor) == string.len(COLOR_FORMAT_RGB) then
        return CreateColorFromRGBHexString(hexColor)
    end
    error("CreateColorFromBestRGBHexString input must be hexadecimal digits in either of these " ..
        "formats: " .. COLOR_FORMAT_RGBA .. " / " .. COLOR_FORMAT_RGB .. ".", 2)
end

function CreateColorFromBytes(r, g, b, a)
    return CreateColor(r / 255, g / 255, b / 255, a / 255)
end

function AreColorsEqual(left, right)
    if left and right then return left:IsEqualTo(right) end
    return left == right
end

function IsRGBAEqualToColor(r, g, b, a, color)
    return (color.r == r) and (color.g == g) and (color.b == b) and (color.a == a)
end

-- `RAID_CLASS_COLORS` is FrameXML's, not the engine's, so it is read through a guard: upstream
-- runs after the interface has loaded and can assume it, while this chunk installs with the VM.
-- The documented white fallback covers both an unknown token and a table that is not there yet.
--
-- Upstream also does something at load that is easy to miss and that its own readers depend on:
-- it mixes `ColorMixin` into every entry of that table and stamps each one's `colorStr`
-- (`ClassicAPI/Util/ColorUtil.lua`'s opening `do` block). Without it `GetClassColor`'s fourth
-- return — the `"ffc79c6e"` a caller concatenates into a colour code — is nil, and
-- `GetClassColorObj(...):WrapTextInColorCode(text)` has no method to call. Done lazily here
-- rather than at install for two reasons: the table does not exist yet when this chunk loads, and
-- an addon that assigns its own plain `RAID_CLASS_COLORS` at file scope would strip a one-time
-- pass anyway — which is exactly why upstream re-runs its own after every addon loads.
local function EnsureClassColors()
    local colors = RAID_CLASS_COLORS
    if not colors or not ColorMixin then return end
    for _, c in pairs(colors) do
        if type(c) == "table" then
            if not c.GenerateHexColor then
                Mixin(c, ColorMixin)
                c.a = c.a or 1
            end
            if not c.colorStr then c.colorStr = c:GenerateHexColor() end
        end
    end
end

function GetClassColor(classFilename)
    EnsureClassColors()
    local color = RAID_CLASS_COLORS and RAID_CLASS_COLORS[classFilename]
    if color then
        return color.r, color.g, color.b, color.colorStr
    end
    return 1, 1, 1, "ffffffff"
end

function GetClassColorObj(classFilename)
    EnsureClassColors()
    return RAID_CLASS_COLORS and RAID_CLASS_COLORS[classFilename]
end

function GetClassColoredTextForUnit(unit, text)
    local _, classFilename = UnitClass(unit)
    local color = GetClassColorObj(classFilename)
    if color then return color:WrapTextInColorCode(text) end
    return text
end

function RGBToColorCode(r, g, b)
    return string.format("|cff%02x%02x%02x", r * 255, g * 255, b * 255)
end

function RGBTableToColorCode(rgbTable)
    return RGBToColorCode(rgbTable.r, rgbTable.g, rgbTable.b)
end

function WrapTextInColorCode(text, colorHexString)
    return C_ColorUtil.WrapTextInColorCode(text, colorHexString)
end

function WrapTextInColor(text, color)
    return C_ColorUtil.WrapTextInColor(text, color)
end

-- ── TextureUtil ────────────────────────────────────────────────────────────────────────────────
TextureUtil = TextureUtil or {}
TextureKitConstants = TextureKitConstants or {
    SetVisibility = true,
    DoNotSetVisibility = false,
    UseAtlasSize = true,
    IgnoreAtlasSize = false,
    AddressModeClamp = 1,
    AddressModeWrap = 2,
    AddressModeAllowAssetToDetermine = 3,
}

function GetTexCoordsByGrid(xOffset, yOffset, textureWidth, textureHeight, gridWidth, gridHeight)
    local widthPerGrid = gridWidth / textureWidth
    local heightPerGrid = gridHeight / textureHeight
    return (xOffset - 1) * widthPerGrid, xOffset * widthPerGrid,
           (yOffset - 1) * heightPerGrid, yOffset * heightPerGrid
end

-- `left`/`right`/`top`/`bottom` are normalized [0..1] within the file; the markup's texel fields
-- are those multiplied back up by the file size.
function CreateTextureMarkup(file, fileWidth, fileHeight, width, height, left, right, top, bottom,
                             xOffset, yOffset)
    return string.format("|T%s:%d:%d:%d:%d:%d:%d:%d:%d:%d:%d|t",
        file, height, width, xOffset or 0, yOffset or 0, fileWidth, fileHeight,
        left * fileWidth, right * fileWidth, top * fileHeight, bottom * fileHeight)
end

function CreateSimpleTextureMarkup(file, width, height, xOffset, yOffset)
    return string.format("|T%s:%d:%d:%d:%d|t",
        file, height or width, width, xOffset or 0, yOffset or 0)
end

function CreateAtlasMarkup(atlasName, width, height, offsetX, offsetY)
    return string.format("|A:%s:%d:%d:%d:%d|a",
        atlasName, height or 0, width or 0, offsetX or 0, offsetY or 0)
end

-- ── StringUtil / TypeUtil ──────────────────────────────────────────────────────────────────────
StringUtil = StringUtil or {}

function ConfirmationStringMatches(userInput, expectedText)
    return strupper(userInput) == strupper(expectedText)
end

function ConfirmationEditBoxMatches(editBox, expectedText)
    return ConfirmationStringMatches(editBox:GetText(), expectedText)
end

function UserInputNonEmpty(userInput)
    return userInput and strtrim(userInput) ~= ""
end

function UserEditBoxNonEmpty(editBox)
    return UserInputNonEmpty(editBox:GetText())
end

function StringSplitIntoTable(sep, str)
    return { strsplit(sep, str) }
end

-- Plain, not a pattern: upstream passes `plain = true`, so a substring with magic characters in
-- it is matched literally.
function StringContains(str, substring)
    return string.find(str, substring, 1, true) ~= nil
end

function ValueToBoolean(valueToCheck, defaultValue, defaultReturn)
    if type(valueToCheck) == "nil" then
        return false
    elseif type(valueToCheck) == "boolean" then
        return valueToCheck
    elseif type(valueToCheck) == "number" then
        return valueToCheck ~= 0
    elseif type(valueToCheck) == "string" then
        return StringToBoolean(valueToCheck, defaultReturn)
    end
    return defaultReturn
end

function StringToBoolean(stringToCheck, defaultReturn)
    stringToCheck = string.lower(stringToCheck)
    local firstChar = string.sub(stringToCheck, 1, 1)
    if firstChar == "0" or firstChar == "n" or firstChar == "f"
        or stringToCheck == "off" or stringToCheck == "disabled" then
        return false
    elseif firstChar == "1" or firstChar == "2" or firstChar == "3" or firstChar == "4"
        or firstChar == "5" or firstChar == "6" or firstChar == "7" or firstChar == "8"
        or firstChar == "9" or firstChar == "y" or firstChar == "t"
        or stringToCheck == "on" or stringToCheck == "enabled" then
        return true
    end
    return defaultReturn
end

-- ── EnvironmentUtil ────────────────────────────────────────────────────────────────────────────
-- `nop` is the no-op every modern default handler is written as; `InGlue` answers whether this is
-- the login/character screen, which for a loaded interface is always false here.
function nop() end
function InGlue()
    return C_Glue and C_Glue.IsOnGlueScreen and C_Glue.IsOnGlueScreen()
end

-- ── ErrorUtil ──────────────────────────────────────────────────────────────────────────────────
-- 1.12 has no callstack-height control, so the two depth setters upstream brackets its handler
-- with are no-ops here; the handler call itself is the part with behaviour.
function GetCallstackHeight() return 0 end
function SetErrorCallstackHeight(height) end

function CallErrorHandler(...)
    local handler = geterrorhandler()
    if not handler then return end
    return handler(unpack(arg, 1, arg.n or 0))
end

function assertsafe(cond, msgStringOrFunction, ...)
    if not cond then
        local n = arg.n or 0
        local message = msgStringOrFunction or "non-fatal assertion failed"
        if type(msgStringOrFunction) == "string" and n > 0 then
            message = string.format(msgStringOrFunction, unpack(arg, 1, n))
        elseif type(msgStringOrFunction) == "function" then
            message = msgStringOrFunction(unpack(arg, 1, n))
        end
        local handler = geterrorhandler()
        if handler then handler(message) end
    end
    -- Parity with `assert`, which answers its own input.
    return cond
end

-- ── FunctionUtil ───────────────────────────────────────────────────────────────────────────────
-- `GenerateClosure(fn, a, b)` → a function that calls `fn(a, b, <its own args>)`. The two lists
-- are spliced by explicit count so a nil in either survives.
function GenerateClosure(fn, ...)
    local bound, bn = {}, arg.n or 0
    for i = 1, bn do bound[i] = arg[i] end
    return function(...)
        local all, cn = {}, arg.n or 0
        for i = 1, bn do all[i] = bound[i] end
        for i = 1, cn do all[bn + i] = arg[i] end
        return fn(unpack(all, 1, bn + cn))
    end
end

-- The same, except the returned function drops whatever it is called with.
function GenerateFlatClosure(fn, ...)
    local bound, bn = {}, arg.n or 0
    for i = 1, bn do bound[i] = arg[i] end
    return function()
        return fn(unpack(bound, 1, bn))
    end
end

function GetValueOrCallFunction(tbl, key, ...)
    if not tbl then return end
    local value = tbl[key]
    if type(value) == "function" then
        return value(unpack(arg, 1, arg.n or 0))
    end
    return value
end

function ExecuteFrameScript(frame, scriptName, ...)
    local script = frame:GetScript(scriptName)
    if script then
        local args, n = arg, arg.n or 0
        local function invoke()
            return script(frame, unpack(args, 1, n))
        end
        xpcall(invoke, CallErrorHandler)
    end
end

function CallMethodOnNearestAncestor(self, methodName, ...)
    local ancestor = self:GetParent()
    while ancestor and not ancestor[methodName] do
        ancestor = ancestor:GetParent()
    end
    if ancestor then
        return true, ancestor[methodName](ancestor, unpack(arg, 1, arg.n or 0))
    end
    return false
end
"#;

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.load(SHARED_XML)
        .set_name("benilla:ClassicAPI_SharedXML")
        .exec()
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    /// The vararg pair, which is the only part of this chunk with a trap in it: a plain `{...}`
    /// loses a nil in the middle, and `SafePack`/`SafeUnpack` exist precisely to keep it.
    #[test]
    fn safe_pack_keeps_a_nil_in_the_middle_of_a_varargs_list() {
        let s = UiScript::new().unwrap();
        let n: i64 = s.eval("local t = SafePack(1, nil, 3) return t.n").unwrap();
        assert_eq!(n, 3, "the count survives the hole");
        assert_eq!(
            s.eval::<i64>("local t = SafePack(1, nil, 3) return SafeLength(t)")
                .unwrap(),
            3
        );
        // Round-tripped: three values back out, the middle one still nil.
        let (a, b, c): (i64, Option<i64>, i64) = s
            .eval("local t = SafePack(1, nil, 3) return SafeUnpack(t)")
            .unwrap();
        assert_eq!((a, b, c), (1, None, 3));
    }

    /// `GenerateClosure` splices its bound arguments ahead of the call's own, by count, so a nil
    /// on either side keeps its place.
    #[test]
    fn generate_closure_splices_bound_args_before_the_call_args() {
        let s = UiScript::new().unwrap();
        let joined: String = s
            .eval(
                r#"
            local f = GenerateClosure(function(a, b, c, d)
                return tostring(a) .. "," .. tostring(b) .. "," .. tostring(c) .. "," .. tostring(d)
            end, "bound", nil)
            return f("call", 7)
        "#,
            )
            .unwrap();
        assert_eq!(joined, "bound,nil,call,7");
        // The flat one drops whatever it is called with.
        assert_eq!(
            s.eval::<String>(
                r#"
            local f = GenerateFlatClosure(function(a, b) return tostring(a) .. "/" .. tostring(b) end, "x")
            return f("ignored")
        "#
            )
            .unwrap(),
            "x/nil"
        );
    }

    /// `StringContains` is a **plain** find, not a pattern one: upstream passes `plain = true`,
    /// so a substring full of magic characters matches itself.
    #[test]
    fn string_contains_is_plain_not_a_pattern() {
        let s = UiScript::new().unwrap();
        assert!(s
            .eval::<bool>(r#"return StringContains("a+b", "a+b")"#)
            .unwrap());
        assert!(!s
            .eval::<bool>(r#"return StringContains("aab", "a+b")"#)
            .unwrap());
    }

    /// The markup builders and the grid helper, whose argument *order* is the thing to pin:
    /// the markup puts height before width.
    #[test]
    fn texture_markup_and_grid_coords() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<String>(r#"return CreateSimpleTextureMarkup("Interface\\Icons\\X", 16, 20)"#)
                .unwrap(),
            "|TInterface\\Icons\\X:20:16:0:0|t"
        );
        assert_eq!(
            s.eval::<String>(r#"return CreateAtlasMarkup("some-atlas", 8, 9)"#)
                .unwrap(),
            "|A:some-atlas:9:8:0:0|a"
        );
        // Cell (2,1) of a 4x4 grid over a 256-square sheet.
        let (l, r, t, b): (f64, f64, f64, f64) = s
            .eval("return GetTexCoordsByGrid(2, 1, 256, 256, 64, 64)")
            .unwrap();
        assert_eq!((l, r, t, b), (0.25, 0.5, 0.0, 0.25));
    }

    /// Maths and time, each one line and each with one reading — the few where a sign or a
    /// boundary could silently go the other way.
    #[test]
    fn the_math_and_time_helpers_answer_their_documented_values() {
        let s = UiScript::new().unwrap();
        assert_eq!(s.eval::<i64>("return Sign(-3)").unwrap(), -1);
        assert_eq!(s.eval::<i64>("return Sign(0)").unwrap(), 0);
        assert_eq!(s.eval::<f64>("return ClampDegrees(-90)").unwrap(), 270.0);
        assert_eq!(s.eval::<f64>("return Wrap(5, 4)").unwrap(), 1.0);
        assert_eq!(
            s.eval::<f64>("return RoundToNearestMultiple(85, 50)")
                .unwrap(),
            100.0
        );
        assert!(s
            .eval::<bool>("return WithinRange(5, 5, 7) and not WithinRangeExclusive(5, 5, 7)")
            .unwrap());
        assert_eq!(
            s.eval::<f64>("return CalculateDistance(0, 0, 3, 4)")
                .unwrap(),
            5.0
        );
        // Under an hour prints mm:ss; over it prints hh:mm:ss.
        assert_eq!(
            s.eval::<String>("return SecondsToClock(125)").unwrap(),
            "02:05"
        );
        assert_eq!(
            s.eval::<String>("return SecondsToClock(3725)").unwrap(),
            "01:02:05"
        );
    }

    /// A deep copy is deep by default and shallow on request; the shallow one shares its nested
    /// tables, which is the whole difference.
    #[test]
    fn copy_table_is_deep_unless_asked_otherwise() {
        let s = UiScript::new().unwrap();
        assert!(s
            .eval::<bool>(
                "local src = { inner = {} } \
                 return CopyTable(src).inner ~= src.inner \
                    and CopyTable(src, true).inner == src.inner"
            )
            .unwrap());
        assert_eq!(
            s.eval::<Option<bool>>("return CopyTableSafe(nil)").unwrap(),
            None
        );
    }

    /// `GetClassColor` answers the raid table's own numbers and falls back to white with a
    /// four-byte colour string, which is what its callers concatenate.
    #[test]
    fn get_class_color_falls_back_to_white() {
        let s = UiScript::new().unwrap();
        let (r, g, b, str_): (f64, f64, f64, String) =
            s.eval(r#"return GetClassColor("NOT_A_CLASS")"#).unwrap();
        assert_eq!((r, g, b, str_.as_str()), (1.0, 1.0, 1.0, "ffffffff"));
        // A known token reads the raid table, including its `colorStr`, which callers concatenate.
        // A PLAIN raid-colour table — no mixin, no `colorStr`, which is what FrameXML leaves —
        // is seeded on first read, as upstream seeds it at load. Both of those are things its
        // readers call straight away: the fourth return is concatenated into a colour code, and
        // `GetClassColorObj(...):WrapTextInColorCode(…)` needs the method.
        let known: (f64, f64, f64, String) = s
            .eval(
                r#"
            RAID_CLASS_COLORS = { WARRIOR = { r = .78, g = .61, b = .43 } }
            return GetClassColor("WARRIOR")
        "#,
            )
            .unwrap();
        assert_eq!(known.3, "ffc79c6e", "colorStr stamped from the numbers");
        assert!((known.0 - 0.78).abs() < 1e-6);
        assert_eq!(
            s.eval::<String>(r#"return GetClassColoredTextForUnit("player", "Bob")"#)
                .unwrap(),
            "Bob",
            "no unit snapshot: the text passes through unchanged, never raising"
        );
        assert_eq!(
            s.eval::<String>(r#"return GetClassColorObj("WARRIOR"):WrapTextInColorCode("x")"#)
                .unwrap(),
            "|cffc79c6ex|r"
        );
    }
}
