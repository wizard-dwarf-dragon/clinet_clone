-- Mouse-button naming, the motion-focus list, and the two protected-call helpers that sit
-- beside the stock securecall.

local MOUSE_BUTTON_NAMES = { "LeftButton", "RightButton", "MiddleButton", "Button4", "Button5" }

-- A button id as the name OnClick hands its handler; an id that is no button is "UNKNOWN". A
-- string that is not a number answers itself, anything else nil.
function GetMouseButtonName(button)
    local kind = type(button)
    if kind == "string" then
        local id = tonumber(button)
        if not id then return button end
        button = id
    elseif kind ~= "number" then
        return nil
    end
    return MOUSE_BUTTON_NAMES[button] or "UNKNOWN"
end

-- The frames receiving mouse motion at the cursor, top first. Motion is not passed on to the
-- frames behind, so the list is the one focus frame or empty.
function GetMouseFoci()
    local list = {}
    local focus = GetMouseFocus()
    if focus then
        list[1] = focus
    end
    return list
end

local function Report(err)
    local handler = geterrorhandler()
    if type(handler) == "function" then
        pcall(handler, err)
    end
end

local function Finish(ok, ...)
    if not ok then
        Report((...))
        return
    end
    return ...
end

-- object[method](object, ...) with the metatable ignored for the lookup, protected: an error,
-- a non-table object or a missing method goes to the error handler and nothing returns.
function securecallmethod(object, method, ...)
    local func
    if type(object) == "table" then
        func = rawget(object, method)
    end
    return Finish(pcall(func, object, ...))
end

-- func(key, value, ...) for each entry, each call protected so one error does not stop the rest.
function secureexecuterange(tbl, func, ...)
    if type(tbl) ~= "table" then
        return
    end
    local key, value = next(tbl)
    while key ~= nil do
        local ok, err = pcall(func, key, value, ...)
        if not ok then
            Report(err)
        end
        key, value = next(tbl, key)
    end
end

-- The labels the key-binding screen shows for the two focus rows; the stock string table has
-- none, and an unnamed row shows its raw command.
BINDING_NAME_FOCUSTARGET = "Focus Target"
BINDING_NAME_TARGETFOCUS = "Target Focus"
