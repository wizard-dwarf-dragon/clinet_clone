-- String helpers of the later clients: the `StringUtil` namespace and the bare readers that
-- turn typed text into an answer.

StringUtil = {}

function StringUtil.RemoveTrailingSpaces(text)
    return (string.gsub(text, "%s+$", ""))
end

-- What a "type DELETE to confirm" box compares: the two texts, case aside.
function ConfirmationStringMatches(userInput, expectedText)
    return string.upper(userInput) == string.upper(expectedText)
end

function ConfirmationEditBoxMatches(editBox, expectedText)
    return ConfirmationStringMatches(editBox:GetText(), expectedText)
end

-- Whether there is anything but blank space in the text. No text at all answers nil.
function UserInputNonEmpty(userInput)
    return userInput and string.find(userInput, "%S") ~= nil
end

function UserEditBoxNonEmpty(editBox)
    return UserInputNonEmpty(editBox:GetText())
end

function StringSplitIntoTable(separator, text)
    return { strsplit(separator, text) }
end

-- Whether `fragment` occurs in `text`, character for character: no pattern is read out of
-- either. The text must be a string; the fragment may be anything `string.find` accepts.
function StringContains(text, fragment)
    if type(text) ~= "string" then
        error("StringContains: the text to search is not a string", 2)
    end
    return string.find(text, fragment, 1, true) ~= nil
end

-- A yes/no out of typed text, as the old slash commands read it. The whole words off/on and
-- disabled/enabled count; otherwise the first character decides: 0, n and f are no, any other
-- digit, y and t are yes. Text that says neither answers `default`.
local wholeWords = { off = false, disabled = false, on = true, enabled = true }
local leadingChar = { ["0"] = false, n = false, f = false, y = true, t = true }

function StringToBoolean(text, default)
    local lowered = string.lower(text)
    local answer = wholeWords[lowered]
    if answer ~= nil then
        return answer
    end
    local first = string.sub(lowered, 1, 1)
    answer = leadingChar[first]
    if answer == nil and string.find(first, "^%d$") then
        answer = true
    end
    if answer == nil then
        return default
    end
    return answer
end

-- A yes/no out of any value. Nothing is no, a boolean is itself, a number is yes unless it is
-- zero and text goes through `StringToBoolean`. Any other kind answers `defaultReturn`; the
-- second argument is accepted and not read.
function ValueToBoolean(value, _, defaultReturn)
    local kind = type(value)
    if kind == "nil" then
        return false
    elseif kind == "boolean" then
        return value
    elseif kind == "number" then
        return value ~= 0
    elseif kind == "string" then
        return StringToBoolean(value, defaultReturn)
    end
    return defaultReturn
end
