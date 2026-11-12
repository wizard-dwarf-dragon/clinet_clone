-- `print`, which 1.12's base library does not have and ClassicAPI gives back: the arguments as
-- text, each through `tostring`, joined by single spaces, handed to the print handler. The
-- default handler adds the line to `DEFAULT_CHAT_FRAME`; `setprinthandler(func)` replaces it and
-- `getprinthandler()` answers the one in place. A handler that raises is reported through the
-- error handler and never raises into the caller.

local function chatHandler(...)
    local frame = DEFAULT_CHAT_FRAME
    if not frame then return end
    local parts = {}
    for i = 1, select("#", ...) do parts[i] = tostring((select(i, ...))) end
    frame:AddMessage(table.concat(parts, " "))
end

local handler = chatHandler

function setprinthandler(func)
    if type(func) ~= "function" then error("Usage: setprinthandler(func)", 2) end
    handler = func
end

function getprinthandler()
    return handler
end

function print(...)
    local ok, failure = pcall(handler, ...)
    if not ok then
        local report = geterrorhandler and geterrorhandler()
        if report then report(failure) end
    end
end
