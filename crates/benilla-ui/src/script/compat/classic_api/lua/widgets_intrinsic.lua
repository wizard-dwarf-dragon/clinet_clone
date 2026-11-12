-- Intrinsic scripts and the four frame types built on them.
--
-- A script of a frame has three parts that run in order: an intrinsic part first, the handler
-- `SetScript` owns, an intrinsic part last. A frame carries the two intrinsic parts only once
-- something gives it one: the engine's script slot then holds a dispatcher that runs the three,
-- and the frame's own `SetScript` / `GetScript` fields answer for the handler part. A frame that
-- was never given an intrinsic part runs none of this.
--
-- The chunk returns its installer. `W.types` is the table of composed frame types
-- `CreateFrame` consults for a type the engine does not know.
return function(W)
    local lower, type, pcall = string.lower, type, pcall
    local rawSet, rawGet = W.Frame.SetScript, W.Frame.GetScript
    local PRE, HANDLER, POST = 0, 1, 2

    -- frame -> { [lowercased script type] = { [0] = pre, [1] = handler, [2] = post } }
    local carried = setmetatable({}, { __mode = "k" })

    local function run(fn, ...)
        if fn then
            local ok, err = pcall(fn, ...)
            if not ok then W.report(err) end
        end
    end

    local function slot(frame, scriptType, create)
        local own = carried[frame]
        if not own then
            if not create then return nil end
            own = {}
            carried[frame] = own
        end
        local key = lower(scriptType)
        local parts = own[key]
        if not parts and create then
            parts = { [HANDLER] = rawGet(frame, scriptType) }
            own[key] = parts
            rawSet(frame, scriptType, function(...)
                run(parts[PRE], ...)
                run(parts[HANDLER], ...)
                run(parts[POST], ...)
            end)
        end
        return parts
    end

    local function setScript(self, scriptType, handler)
        local parts = type(scriptType) == "string" and slot(self, scriptType)
        if not parts or (handler ~= nil and type(handler) ~= "function") then
            return rawSet(self, scriptType, handler)
        end
        parts[HANDLER] = handler
    end

    local function getScript(self, scriptType, bindingType)
        local parts = type(scriptType) == "string" and slot(self, scriptType)
        if not parts then return rawGet(self, scriptType, bindingType) end
        if bindingType == nil then bindingType = HANDLER end
        return parts[bindingType]
    end

    -- Add `fn` to one intrinsic part of a script, after what that part already runs.
    local function bind(frame, scriptType, bindingType, fn)
        frame.SetScript, frame.GetScript = setScript, getScript
        local parts = slot(frame, scriptType, true)
        local earlier = parts[bindingType]
        if earlier then
            parts[bindingType] = function(...)
                run(earlier, ...)
                run(fn, ...)
            end
        else
            parts[bindingType] = fn
        end
    end
    W.bind = bind

    -- `HookScript(scriptType, hook, bindingType)` for the two intrinsic binding types.
    function W.intrinsicHook(frame, scriptType, hook, bindingType)
        bind(frame, scriptType, bindingType, hook)
    end

    -- ── EventFrame, EventButton, EventEditBox, EventScrollFrame ──────────────────────────────
    -- Each is its stock kind with the callback registry mixed in and an intrinsic part on some
    -- of its scripts that sends the script on as a callback event of the same name.

    local function registry(names)
        local mixin = { Event = {} }
        for k, v in pairs(CallbackRegistryMixin) do mixin[k] = v end
        for i = 1, table.getn(names) do mixin.Event[names[i]] = names[i] end
        return mixin
    end

    local function enabled(self)
        local on = self:IsEnabled()
        return on and on ~= 0
    end

    local function kit(self, id)
        if id and enabled(self) and PlaySound then PlaySound(id) end
    end

    local function eventType(name, kind, mixin, scripts)
        W.types[lower(name)] = {
            kind = kind,
            setup = function(frame)
                for k, v in pairs(mixin) do frame[k] = v end
                CallbackRegistryMixin.OnLoad(frame)
                frame:EnableMouse(true)
                for i = 1, table.getn(scripts) do
                    local entry = scripts[i]
                    bind(frame, entry[1], entry[2], entry[3])
                end
            end,
        }
    end

    EventFrameMixin = registry({ "OnHide", "OnShow", "OnSizeChanged" })
    eventType("EventFrame", "Frame", EventFrameMixin, {
        { "OnHide", POST, function(self) self:TriggerEvent("OnHide") end },
        { "OnShow", POST, function(self) self:TriggerEvent("OnShow") end },
        { "OnSizeChanged", POST, function(self, w, h) self:TriggerEvent("OnSizeChanged", w, h) end },
    })

    EventButtonMixin = registry({
        "OnMouseUp", "OnMouseDown", "OnClick", "OnEnter", "OnLeave", "OnSizeChanged",
    })
    -- A disabled button sends no press, click or enter; the release and the leave always go.
    -- The three sound fields are read off the button when its script runs.
    eventType("EventButton", "Button", EventButtonMixin, {
        { "OnMouseUp", POST, function(self, button, inside)
            self:TriggerEvent("OnMouseUp", button, inside)
            kit(self, self.mouseUpSoundKitID)
        end },
        { "OnMouseDown", POST, function(self, button)
            if enabled(self) then
                self:TriggerEvent("OnMouseDown", button)
                kit(self, self.mouseDownSoundKitID)
            end
        end },
        { "OnClick", POST, function(self, button, down)
            if enabled(self) then
                self:TriggerEvent("OnClick", button, down)
                kit(self, self.clickSoundKitID)
            end
        end },
        { "OnEnter", POST, function(self)
            if enabled(self) then self:TriggerEvent("OnEnter") end
        end },
        { "OnLeave", POST, function(self) self:TriggerEvent("OnLeave") end },
        { "OnSizeChanged", POST, function(self, w, h) self:TriggerEvent("OnSizeChanged", w, h) end },
    })

    EventScrollFrameMixin = registry({
        "OnHorizontalScroll", "OnVerticalScroll", "OnScrollRangeChanged", "OnMouseWheel",
        "OnSizeChanged",
    })
    eventType("EventScrollFrame", "ScrollFrame", EventScrollFrameMixin, {
        { "OnHorizontalScroll", PRE, function(self, offset)
            self:TriggerEvent("OnHorizontalScroll", offset)
        end },
        { "OnVerticalScroll", PRE, function(self, offset)
            self:TriggerEvent("OnVerticalScroll", offset)
        end },
        { "OnScrollRangeChanged", PRE, function(self, x, y)
            self:TriggerEvent("OnScrollRangeChanged", x, y)
        end },
        { "OnMouseWheel", PRE, function(self, delta) self:TriggerEvent("OnMouseWheel", delta) end },
        { "OnSizeChanged", POST, function(self, w, h) self:TriggerEvent("OnSizeChanged", w, h) end },
    })

    -- The edit box sends itself as the first value of each event. A press takes the focus, and a
    -- caret move is sent only while the box has it.
    local boxEvents = {
        "OnMouseDown", "OnMouseUp", "OnTabPressed", "OnTextChanged", "OnCursorChanged",
        "OnEscapePressed", "OnEnterPressed", "OnKeyDown", "OnEditFocusGained", "OnEditFocusLost",
    }
    EventEditBoxMixin = registry(boxEvents)
    local boxScripts = {}
    for i = 1, table.getn(boxEvents) do
        local name = boxEvents[i]
        local send
        if name == "OnMouseDown" then
            send = function(self)
                self:SetFocus()
                self:TriggerEvent(name, self)
            end
        elseif name == "OnCursorChanged" then
            send = function(self, x, y, w, h)
                if self:HasFocus() then self:TriggerEvent(name, self, x, y, w) end
            end
        elseif name == "OnEditFocusLost" then
            send = function(self)
                self:ClearHighlightText()
                self:TriggerEvent(name, self)
            end
        else
            send = function(self, a) self:TriggerEvent(name, self, a) end
        end
        boxScripts[i] = { name, PRE, send }
    end
    eventType("EventEditBox", "EditBox", EventEditBoxMixin, boxScripts)
end
