-- Function plumbing: closures over bound arguments, optional calls and script dispatch.

function nop() end

-- This client runs one Lua state for the login screens and the world, and addons load into
-- the world.
function InGlue()
    return false
end

-- `fn` with leading arguments fixed. The closure passes them first and its own arguments
-- after. A bound nil counts: it holds its position.
function GenerateClosure(fn, ...)
    local count = select("#", ...)
    if count == 0 then
        return function(...)
            return fn(...)
        end
    elseif count == 1 then
        local a = ...
        return function(...)
            return fn(a, ...)
        end
    elseif count == 2 then
        local a, b = ...
        return function(...)
            return fn(a, b, ...)
        end
    elseif count == 3 then
        local a, b, c = ...
        return function(...)
            return fn(a, b, c, ...)
        end
    end
    local bound = { ... }
    return function(...)
        local extra = select("#", ...)
        local all = {}
        for index = 1, count do
            all[index] = bound[index]
        end
        for index = 1, extra do
            all[count + index] = (select(index, ...))
        end
        return fn(unpack(all, 1, count + extra))
    end
end

-- As `GenerateClosure`, but the closure passes the bound arguments and nothing else.
function GenerateFlatClosure(fn, ...)
    local count = select("#", ...)
    local bound = { ... }
    return function()
        return fn(unpack(bound, 1, count))
    end
end

-- A field that may hold a value or a function producing one.
function GetValueOrCallFunction(source, key, ...)
    if not source then
        return nil
    end
    local value = source[key]
    if type(value) == "function" then
        return value(...)
    end
    return value
end

-- Runs a frame's script handler by name, as the client would: the frame is `this` for the
-- length of the call and the first argument. A handler that raises is reported through the
-- error handler and does not stop the caller. Answers nothing.
function ExecuteFrameScript(frame, scriptName, ...)
    local handler = frame:GetScript(scriptName)
    if not handler then
        return
    end
    local count = select("#", ...)
    local args = { ... }
    local outer = this
    this = frame
    xpcall(function()
        handler(frame, unpack(args, 1, count))
    end, CallErrorHandler)
    this = outer
end

-- Calls `methodName` on the closest parent that has it. Answers true and what the method
-- answered, or false when no parent has it.
function CallMethodOnNearestAncestor(region, methodName, ...)
    local ancestor = region:GetParent()
    while ancestor and not ancestor[methodName] do
        ancestor = ancestor:GetParent()
    end
    if not ancestor then
        return false
    end
    return true, ancestor[methodName](ancestor, ...)
end

-- One iterator over several: each `starters[i]()` answers an iterator triple, and the walk
-- moves to the next triple when the current one runs dry. Each step answers what the
-- underlying iterator answered.
local function chainIterators(starters)
    local which = 0
    local step, state, control
    local function advance()
        while true do
            if step then
                local key, value = step(state, control)
                if key ~= nil then
                    control = key
                    return key, value
                end
                step = nil
            end
            which = which + 1
            local starter = starters[which]
            if not starter then
                return nil
            end
            step, state, control = starter()
        end
    end
    return advance
end

-- Walks the active objects of each pool in turn.
function IteratePools(...)
    local starters = {}
    for index = 1, select("#", ...) do
        local pool = (select(index, ...))
        starters[index] = function()
            return pool:EnumerateActive()
        end
    end
    return chainIterators(starters)
end

-- Walks each table in turn with `iterate` (`pairs`, `ipairs` or any function of that shape).
function IterateTables(iterate, ...)
    local starters = {}
    for index = 1, select("#", ...) do
        local source = (select(index, ...))
        starters[index] = function()
            return iterate(source)
        end
    end
    return chainIterators(starters)
end

FunctionUtil = {}

-- Calls `object[methodName](object, ...)` when the method is there and answers what it
-- answered; nil when it is not.
function FunctionUtil.SafeInvokeMethod(object, methodName, ...)
    local method = object[methodName]
    if method then
        return method(object, ...)
    end
    return nil
end

-- File names whose frames are reported at their caller's line by a source-location reader,
-- case aside. This client keeps no source locations for frames, so the list is only recorded.
local sourceLocationExcludes = {}

function AddSourceLocationExclude(fileName)
    if type(fileName) ~= "string" then
        error("Usage: AddSourceLocationExclude(fileName)", 2)
    end
    sourceLocationExcludes[string.lower(fileName)] = true
end
