-- The colour object of the later clients, its constructors, and the helpers that turn a colour
-- into the `|cAARRGGBB` escape and back.

local format, sub, len = string.format, string.sub, string.len

-- A channel as its byte: the nearest whole number of 255ths, held to 0..255. A missing channel
-- reads as full.
local function channel(value)
    if not value then
        return 255
    end
    local scaled = math.floor(value * 255 + 0.5)
    if scaled < 0 then
        return 0
    elseif scaled > 255 then
        return 255
    end
    return scaled
end

ColorMixin = {}

function ColorMixin:OnLoad(r, g, b, a)
    self:SetRGBA(r, g, b, a)
end

-- A colour made without an alpha is opaque.
function ColorMixin:SetRGBA(r, g, b, a)
    self.r, self.g, self.b, self.a = r, g, b, a or 1
end

-- The alpha the colour already has stays.
function ColorMixin:SetRGB(r, g, b)
    self:SetRGBA(r, g, b, self.a)
end

function ColorMixin:GetRGB()
    return self.r, self.g, self.b
end

function ColorMixin:GetRGBA()
    return self.r, self.g, self.b, self.a
end

function ColorMixin:GetRGBAsBytes()
    return channel(self.r), channel(self.g), channel(self.b)
end

function ColorMixin:GetRGBAAsBytes()
    return channel(self.r), channel(self.g), channel(self.b), channel(self.a)
end

-- Hue in degrees, then saturation and lightness as fractions, then the alpha.
function ColorMixin:GetHSL()
    local h, s, v = C_ColorUtil.ConvertRGBToHSV(self.r, self.g, self.b)
    local hue, saturation, lightness = C_ColorUtil.ConvertHSVToHSL(h, s, v)
    return hue, saturation, lightness, self.a or 1
end

function ColorMixin:IsRGBEqualTo(other)
    return other ~= nil and self.r == other.r and self.g == other.g and self.b == other.b
end

function ColorMixin:IsEqualTo(other)
    return self:IsRGBEqualTo(other) and self.a == other.a
end

-- Eight hex digits in the order a `|c` escape reads them: alpha, red, green, blue.
function ColorMixin:GenerateHexColor()
    return format("%02x%02x%02x%02x", channel(self.a), channel(self.r), channel(self.g), channel(self.b))
end

function ColorMixin:GenerateHexColorNoAlpha()
    return format("%02x%02x%02x", channel(self.r), channel(self.g), channel(self.b))
end

function ColorMixin:GenerateHexColorMarkup()
    return "|c" .. self:GenerateHexColor()
end

function ColorMixin:WrapTextInColorCode(text)
    return self:GenerateHexColorMarkup() .. tostring(text) .. "|r"
end

ColorMixin.WrapTextInColorTableCode = ColorMixin.WrapTextInColorCode

function CreateColor(r, g, b, a)
    local color = CreateFromMixins(ColorMixin)
    color:OnLoad(r, g, b, a)
    return color
end

function CreateColorFromBytes(r, g, b, a)
    return CreateColor(r / 255, g / 255, b / 255, a and a / 255 or nil)
end

-- Hex strings. A format names the channel each pair of digits holds, so the pair of one channel
-- starts at twice the channel's position, less one.
COLOR_FORMAT_RGBA = "RRGGBBAA"
COLOR_FORMAT_RGB = "RRGGBB"
COLOR_FORMAT_ARGB = "AARRGGBB"

-- The pair of digits starting at `index`, as a fraction of 255.
function ExtractColorValueFromHex(hex, index)
    return tonumber(sub(hex, index, index + 1), 16) / 255
end

local function fromHex(hex, wanted, red, green, blue, alpha)
    if type(hex) ~= "string" or len(hex) ~= wanted then
        error(format("a %d-digit hex colour was expected, got %s", wanted, tostring(hex)), 3)
    end
    return CreateColor(
        ExtractColorValueFromHex(hex, red),
        ExtractColorValueFromHex(hex, green),
        ExtractColorValueFromHex(hex, blue),
        alpha and ExtractColorValueFromHex(hex, alpha) or 1
    )
end

function CreateColorFromHexString(hex)
    return fromHex(hex, 8, 3, 5, 7, 1)
end

function CreateColorFromRGBAHexString(hex)
    return fromHex(hex, 8, 1, 3, 5, 7)
end

function CreateColorFromRGBHexString(hex)
    return fromHex(hex, 6, 1, 3, 5)
end

-- Six digits are red, green, blue; eight carry an alpha after them. Anything else is nil.
function CreateColorFromBestRGBHexString(hex)
    local digits = type(hex) == "string" and len(hex)
    if digits == 8 then
        return CreateColorFromRGBAHexString(hex)
    elseif digits == 6 then
        return CreateColorFromRGBHexString(hex)
    end
end

function AreColorsEqual(left, right)
    if left and right then
        return left:IsEqualTo(right)
    end
    return left == right
end

function IsRGBAEqualToColor(r, g, b, a, color)
    return r == color.r and g == color.g and b == color.b and a == color.a
end

function RGBToColorCode(r, g, b)
    return format("|cff%02x%02x%02x", channel(r), channel(g), channel(b))
end

function RGBTableToColorCode(color)
    return RGBToColorCode(color.r, color.g, color.b)
end

-- The bare spellings of `C_ColorUtil`'s two wrappers, which do the work.
function WrapTextInColorCode(text, hex)
    return C_ColorUtil.WrapTextInColorCode(text, hex)
end

function WrapTextInColor(text, color)
    return C_ColorUtil.WrapTextInColor(text, color)
end

-- Class colours. `RAID_CLASS_COLORS` is FrameXML's table of plain `{ r, g, b }` rows, which does
-- not exist while this file loads. The first read through one of the functions below gives every
-- row its `colorStr` and, through a metatable, the colour methods, so `pairs` over a row still
-- answers the fields FrameXML wrote. A row that already has either is left as found.
local seededTable
local colorMethods = { __index = ColorMixin }

local function classColors()
    local colors = RAID_CLASS_COLORS
    if colors and colors ~= seededTable then
        for _, color in pairs(colors) do
            if type(color) == "table" then
                if color.GetRGB == nil and getmetatable(color) == nil then
                    setmetatable(color, colorMethods)
                end
                if color.colorStr == nil then
                    color.colorStr = ColorMixin.GenerateHexColor(color)
                end
            end
        end
        seededTable = colors
    end
    return colors
end

function GetClassColorObj(classFile)
    local colors = classColors()
    return colors and colors[classFile]
end

-- r, g, b and the eight hex digits. A class with no row is white.
function GetClassColor(classFile)
    local color = GetClassColorObj(classFile)
    if color then
        return color.r, color.g, color.b, color.colorStr
    end
    return 1, 1, 1, "ffffffff"
end

-- `text` in the colour of the unit's class, or as it came when the unit has no class to read.
function GetClassColoredTextForUnit(unit, text)
    local _, classFile = UnitClass(unit)
    local color = classFile and GetClassColorObj(classFile)
    if color then
        return color:WrapTextInColorCode(text)
    end
    return text
end

-- The colours a script can name, as `{ baseTag = "X_COLOR", color = <colour> }` rows. The list
-- holds what this client can source: FrameXML's own font colours as they stand at the call, the
-- item quality colours, and the few whose value is their name.
local fontColors = {
    "NORMAL_FONT_COLOR", "HIGHLIGHT_FONT_COLOR", "RED_FONT_COLOR", "GREEN_FONT_COLOR",
    "GRAY_FONT_COLOR", "YELLOW_FONT_COLOR", "LIGHTYELLOW_FONT_COLOR", "ORANGE_FONT_COLOR",
    "PASSIVE_SPELL_FONT_COLOR",
}

local qualityTags = {
    [0] = "ITEM_POOR_COLOR", "ITEM_STANDARD_COLOR", "ITEM_GOOD_COLOR", "ITEM_SUPERIOR_COLOR",
    "ITEM_EPIC_COLOR", "ITEM_LEGENDARY_COLOR", "ITEM_ARTIFACT_COLOR",
}

local namedColors = {
    { "WHITE_FONT_COLOR", 1, 1, 1 },
    { "BLACK_FONT_COLOR", 0, 0, 0 },
    { "PURE_RED_COLOR", 1, 0, 0 },
    { "PURE_GREEN_COLOR", 0, 1, 0 },
    { "PURE_BLUE_COLOR", 0, 0, 1 },
    { "ACHIEVEMENT_COLOR", 1, 1, 0 },
}

C_UIColor = {}

function C_UIColor.GetColors()
    local out = {}
    for _, tag in ipairs(fontColors) do
        local color = _G[tag]
        if type(color) == "table" and color.r then
            table.insert(out, { baseTag = tag, color = CreateColor(color.r, color.g, color.b, color.a) })
        end
    end
    for quality = 0, 6 do
        local r, g, b = GetItemQualityColor(quality)
        if r then
            table.insert(out, { baseTag = qualityTags[quality], color = CreateColor(r, g, b) })
        end
    end
    for _, row in ipairs(namedColors) do
        table.insert(out, { baseTag = row[1], color = CreateColor(row[2], row[3], row[4]) })
    end
    return out
end

-- Each colour that is not one of FrameXML's own names becomes a global, with its escape beside
-- it under `<name>_CODE`.
for _, entry in ipairs(C_UIColor.GetColors()) do
    local tag = entry.baseTag
    if _G[tag] == nil then
        _G[tag] = entry.color
        _G[tag .. "_CODE"] = entry.color:GenerateHexColorMarkup()
    end
end
