-- Text formatting of the later clients (numbers, money, percentages, gender tokens) and the
-- hyperlink helpers that build and take apart `|H...|h...|h` links.
--
-- Where a later client reads a localized format string these read the global of that name when
-- an interface defines it, and otherwise the enUS form written beside it.

local format, find, sub, gsub = string.format, string.find, string.sub, string.gsub

local function localized(name, fallback)
    local text = _G[name]
    if type(text) == "string" then
        return text
    end
    return fallback
end

-- `text` cut at each `delimiter` (a two-character separator such as "|n"), the separators
-- dropped.
function SplitTextIntoLines(text, delimiter)
    local lines = {}
    local start = 1
    local at = find(text, delimiter, start, true)
    while at do
        lines[#lines + 1] = sub(text, start, at - 1)
        start = at + #delimiter
        at = find(text, delimiter, start, true)
    end
    if start <= #text then
        lines[#lines + 1] = sub(text, start)
    end
    return lines
end

-- The text before the first "|n" and the text after it. Text with no line break is all header;
-- a break at either end leaves the rest as the header; a lone break is nothing.
function SplitTextIntoHeaderAndNonHeader(text)
    local at = find(text, "|n", 1, true)
    if not at then
        return text
    elseif #text == 2 then
        return nil
    elseif at == 1 then
        return sub(text, 3)
    elseif at == #text - 1 then
        return sub(text, 1, at - 1)
    end
    return sub(text, 1, at - 1), sub(text, at + 2)
end

-- "+5" or "-5".
function FormatValueWithSign(value)
    if value < 0 then
        return format(localized("SYMBOLIC_NEGATIVE_NUMBER", "-%s"), math.abs(value))
    end
    return format(localized("SYMBOLIC_POSITIVE_NUMBER", "+%s"), math.abs(value))
end

-- The number's digits in groups of three: 1234567 is "1,234,567".
function FormatLargeNumber(amount)
    local digits = tostring(amount)
    local separator = localized("LARGE_NUMBER_SEPERATOR", ",")
    local head = #digits % 3
    if head == 0 then
        head = 3
    end
    local out = sub(digits, 1, head)
    for start = head + 1, #digits, 3 do
        out = out .. separator .. sub(digits, start, start + 2)
    end
    return out
end

MoneyStringConstants = {
    SeparateThousands = true,
    DontSeparateThousands = false,
    CheckGoldThreshold = true,
    DontCheckGoldThreshold = false,
    ShowZeroAsGold = true,
    ShowZeroAsLowerDenomination = false,
}

-- The copper to show: none above the gold threshold when the caller asks for the check.
function FormatDisplayCopper(checkGoldThreshold, gold, silver, copper)
    if checkGoldThreshold and gold > Constants.MoneyFormattingConstants.GOLD_REWARD_THRESHOLD_TO_HIDE_COPPER then
        return 0
    end
    return copper
end

-- Money as coin counts with coin icons, gold first, each part only when it is not zero (an
-- amount of nothing shows a zero copper, or a zero gold when asked). `color`, a colour object,
-- colours the whole string.
function GetMoneyString(money, separateThousands, checkGoldThreshold, showZeroAsGold, color)
    local gold = math.floor(money / 10000)
    local silver = math.floor((money - gold * 10000) / 100)
    local copper = money % 100
    local function wrap(text)
        if color then
            return color:WrapTextInColorCode(text)
        end
        return text
    end
    local goldText = GetCoinTextureString(math.max(gold, 1) * 10000)
    goldText = gsub(goldText, "^%d+", separateThousands and FormatLargeNumber(gold) or tostring(gold), 1)
    if money == 0 and showZeroAsGold then
        return wrap(goldText)
    end
    copper = FormatDisplayCopper(checkGoldThreshold, gold, silver, copper)
    local parts = {}
    if gold > 0 then
        parts[#parts + 1] = goldText
    end
    if silver > 0 then
        parts[#parts + 1] = GetCoinTextureString(silver * 100)
    end
    if copper > 0 or #parts == 0 then
        parts[#parts + 1] = GetCoinTextureString(copper)
    end
    return wrap(table.concat(parts, " "))
end

-- A fraction as a percentage: 0.25 is "25%". Rounded to a whole percent when asked.
function FormatPercentage(fraction, roundToNearestInteger)
    local percent = fraction * 100
    if roundToNearestInteger then
        percent = Round(percent)
    end
    return format(localized("PERCENTAGE_STRING", "%s%%"), percent)
end

function FormatPercentageRounded(fraction)
    return FormatPercentage(fraction, true)
end

-- "3/5".
function FormatFraction(numerator, denominator)
    return format(localized("GENERIC_FRACTION_STRING", "%s/%s"), numerator, denominator)
end

-- `newText` with each number that differs from the number in the same place of `baseText`
-- coloured green when it grew and red when it shrank. Group and decimal marks are ignored when
-- the two are compared.
function GetHighlightedNumberDifferenceString(baseText, newText)
    local NUMBER = "([,%.%d]*%d+)"
    local out = {}
    local copied = 1
    local baseFrom, newFrom = 1, 1
    while true do
        local _, baseEnd, baseNumber = find(baseText, NUMBER, baseFrom)
        local newStart, newEnd, newNumber = find(newText, NUMBER, newFrom)
        if not (baseEnd and newStart) then
            break
        end
        out[#out + 1] = sub(newText, copied, newStart - 1)
        local shown = newNumber
        local was = tonumber((gsub(baseNumber, "[,%.]", "")))
        local now = tonumber((gsub(newNumber, "[,%.]", "")))
        if was and now and was ~= now then
            local code = now > was and "|cff19ff19" or "|cffff2020"
            shown = code .. newNumber .. "|r"
        end
        out[#out + 1] = shown
        copied = newEnd + 1
        baseFrom, newFrom = baseEnd + 1, newEnd + 1
    end
    out[#out + 1] = sub(newText, copied)
    return table.concat(out)
end

-- The unread-mail tooltip: the header and then one sender a line.
function FormatUnreadMailTooltip(tooltip, headerText, senders)
    local text = headerText
    for _, sender in ipairs(senders) do
        text = text .. "\n" .. sender
    end
    tooltip:SetText(text)
end

-- Picks the masculine or feminine form out of each `$Gmale:female;` token. `gender` follows
-- `UnitSex`: 2 is male and 3 is female.
function ReplaceGenderTokens(text, gender)
    if not find(text, "$", 1, true) then
        return text
    end
    return (gsub(text, "%$[Gg]([^:]+):([^;]+);", function(male, female)
        if gender == 3 then
            return female
        end
        return male
    end))
end

FormattingUtil = {}

-- A quantity followed by its 16-pixel icon, in a colour code (white when none is given).
function FormattingUtil.GetCostString(icon, quantity, colorCode, abbreviate)
    local markup = CreateTextureMarkup(icon, 64, 64, 16, 16, 0, 1, 0, 1)
    local amount
    if abbreviate then
        amount = AbbreviateNumbers(quantity)
    else
        amount = BreakUpLargeNumbers(quantity)
    end
    return format("%s%s %s|r", colorCode or "|cffffffff", amount, markup)
end

function FormattingUtil.GetItemCostString(itemID, quantity, colorCode, abbreviate)
    local icon = C_Item.GetItemIconByID(itemID)
    if icon then
        return FormattingUtil.GetCostString(icon, quantity, colorCode, abbreviate)
    end
    return ""
end

-- The digits padded with zeroes to `width` (7 by default), the padding in `zeroesColor`
-- (grey by default).
function FormattingUtil.AddLeadingZeroes(digits, width, zeroesColor)
    local text = tostring(digits)
    local missing = (width or 7) - #text
    if missing <= 0 then
        return digits
    end
    local padding = string.rep("0", missing)
    if zeroesColor then
        padding = zeroesColor:WrapTextInColorCode(padding)
    else
        padding = "|cff808080" .. padding .. "|r"
    end
    return padding .. text
end

-- ── links ──────────────────────────────────────────────────────────────────────────────────────

-- The link types this client's chat carries, by the name the later clients give them.
LinkTypes = {
    Action = "action",
    AddOn = "addon",
    Channel = "channel",
    Enchant = "enchant",
    GMChat = "GMChat",
    Item = "item",
    Player = "player",
    Quest = "quest",
    RaidTargetIcon = "icon",
    Spell = "spell",
    Talent = "talent",
    Unit = "unit",
    URLIndex = "urlIndex",
}

LinkUtil = {}

-- `|Htype:a:b|htext|h`. Without display text the link is `|Htype:a:b|h`.
function LinkUtil.FormatLink(linkType, displayText, ...)
    local fields = { "|H" .. linkType }
    for index = 1, select("#", ...) do
        fields[index + 1] = tostring((select(index, ...)))
    end
    local head = table.concat(fields, ":")
    if displayText then
        return head .. "|h" .. displayText .. "|h"
    end
    return head .. "|h"
end

-- "type:a:b" into "type" and "a:b" ("" when there are no options).
function LinkUtil.SplitLinkData(linkData)
    local colon = find(linkData, ":", 1, true)
    if not colon then
        return linkData, ""
    end
    return sub(linkData, 1, colon - 1), sub(linkData, colon + 1)
end

-- A whole link into its data and its display text.
function LinkUtil.SplitLink(link)
    return string.match(link, "^|H(.+)|h(.*)|h$")
end

function LinkUtil.SplitLinkOptions(options)
    return strsplit(":", options)
end

-- The first link in `text`, as its type, its options and its display text.
function LinkUtil.ExtractLink(text)
    return string.match(text, "|H([^:]*):([^|]*)|h(.*)|h")
end

-- The data of the first link in `text`, whole.
function LinkUtil.ExtractNydusLink(text)
    return string.match(text, "|H([^|]*)|h")
end

function LinkUtil.IsLinkType(link, linkType)
    local found = LinkUtil.ExtractLink(link)
    return found == linkType
end

-- Whether the text holds a link, then the text before it, the link data and the text after it.
function ExtractHyperlinkString(text)
    local before, data, after = string.match(text, "^(.*)|H(.+)|h(.*)$")
    return before ~= nil, before, data, after
end

function ExtractQuestRewardID(linkData)
    return string.match(linkData, "^questreward:(%d+)$")
end

-- The item id in an item link and the link's data with its `item:` prefix taken off.
function GetItemInfoFromHyperlink(link)
    local data, id = string.match(link, "|Hitem:((%d+).-)|h")
    if id then
        return tonumber(id), data
    end
end

function GetSpellInfoFromHyperlink(link)
    local id = string.match(link, "|Hspell:(%d+)")
    if id then
        return tonumber(id)
    end
end

-- The achievement id and whether it is complete; this client has no achievements to link, but
-- a link text still parses.
function GetAchievementInfoFromHyperlink(link)
    local linkType, options = LinkUtil.SplitLinkData(link)
    if linkType and string.find(linkType, "|Hachievement", 1, true) then
        local id, _, complete = strsplit(":", options)
        return tonumber(id), complete == "1"
    end
end

-- A player link; the chat-line fields are written only when one of them is given.
function GetPlayerLink(name, displayText, lineID, chatType, chatTarget)
    if lineID or chatType or chatTarget then
        return LinkUtil.FormatLink(LinkTypes.Player, displayText, name, lineID or 0, chatType or 0, chatTarget or "")
    end
    return LinkUtil.FormatLink(LinkTypes.Player, displayText, name)
end
