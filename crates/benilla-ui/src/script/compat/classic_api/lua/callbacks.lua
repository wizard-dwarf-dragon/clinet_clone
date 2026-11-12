-- Named callbacks of the later clients: `CallbackRegistryMixin`, the shared `EventRegistry` that
-- turns frame events into callbacks, `EventUtil`'s one-shot continuations, and the container
-- that holds callback handles.
--
-- A registry keeps one callback per owner per event. A callback registered with extra
-- arguments is called as `func(owner, extra..., payload...)`, one without as
-- `func(owner, payload...)`. An owner left out is minted as a number, so numbers are not
-- accepted as owners from callers. Each callback runs protected: one that raises is reported
-- through the error handler and the rest still run.

-- Store indexes, as `GetCallbackTable` takes them.
local CLOSURE, FUNCTION = 1, 2

local nextOwner = 0
local function mintOwner()
    nextOwner = nextOwner + 1
    return nextOwner
end

-- The bound form of a callback registered with extra arguments.
local function bind(func, owner, ...)
    local count = select("#", ...)
    if count == 0 then
        return function(...)
            return func(owner, ...)
        end
    end
    local bound = { ... }
    return function(...)
        local args = { owner }
        for index = 1, count do
            args[index + 1] = bound[index]
        end
        local extra = select("#", ...)
        for index = 1, extra do
            args[count + 1 + index] = (select(index, ...))
        end
        return func(unpack(args, 1, count + 1 + extra))
    end
end

CallbackRegistryMixin = {}

function CallbackRegistryMixin:OnLoad()
    self.callbackTables = { [CLOSURE] = {}, [FUNCTION] = {} }
    -- How deep each event is being triggered right now, and the registrations that arrived while
    -- it was: they join the live stores when the outermost trigger finishes.
    self.executingEvents = {}
    self.deferredCallbacks = {}
end

function CallbackRegistryMixin:SetUndefinedEventsAllowed(allowed)
    self.isUndefinedEventAllowed = allowed
end

function CallbackRegistryMixin:GetCallbackTables()
    return self.callbackTables
end

function CallbackRegistryMixin:GetCallbackTable(callbackType)
    return self.callbackTables[callbackType]
end

function CallbackRegistryMixin:GetCallbacksByEvent(callbackType, event)
    return self.callbackTables[callbackType][event]
end

-- The store a registration for `event` goes into: the live one, or the waiting one while the
-- event is being triggered.
function CallbackRegistryMixin:GetMutableCallbacksByEvent(callbackType, event)
    if not self.executingEvents[event] then
        local live = self.callbackTables[callbackType]
        local callbacks = live[event]
        if not callbacks then
            callbacks = {}
            live[event] = callbacks
        end
        return callbacks
    end
    local waiting = self.deferredCallbacks[event]
    if not waiting then
        waiting = {}
        self.deferredCallbacks[event] = waiting
    end
    local callbacks = waiting[callbackType]
    if not callbacks then
        callbacks = {}
        waiting[callbackType] = callbacks
    end
    return callbacks
end

function CallbackRegistryMixin:HasRegistrantsForEvent(event)
    for _, store in pairs(self.callbackTables) do
        local callbacks = store[event]
        if callbacks and next(callbacks) ~= nil then
            return true
        end
    end
    return false
end

-- Makes sure both stores have a table for the event.
function CallbackRegistryMixin:SecureInsertEvent(event)
    for _, store in pairs(self.callbackTables) do
        if not store[event] then
            store[event] = {}
        end
    end
end

-- Answers the owner, minted when none was given.
function CallbackRegistryMixin:RegisterCallback(event, func, owner, ...)
    if type(event) ~= "string" then
        error("CallbackRegistryMixin:RegisterCallback: the event must be a string", 2)
    end
    if type(func) ~= "function" then
        error("CallbackRegistryMixin:RegisterCallback: the callback must be a function", 2)
    end
    if owner == nil then
        owner = mintOwner()
    elseif type(owner) == "number" then
        error("CallbackRegistryMixin:RegisterCallback: a number cannot be an owner", 2)
    end
    self:SecureInsertEvent(event)
    self:UnregisterCallback(event, owner)
    if select("#", ...) > 0 then
        self:GetMutableCallbacksByEvent(CLOSURE, event)[owner] = bind(func, owner, ...)
    else
        self:GetMutableCallbacksByEvent(FUNCTION, event)[owner] = func
    end
    return owner
end

-- As `RegisterCallback`, answering a handle whose `Unregister()` removes the callback again.
function CallbackRegistryMixin:RegisterCallbackWithHandle(event, func, owner, ...)
    local registry = self
    local key = self:RegisterCallback(event, func, owner, ...)
    return {
        Unregister = function()
            registry:UnregisterCallback(event, key)
        end,
    }
end

-- Moves the registrations that waited out a trigger of `event` into the live stores.
function CallbackRegistryMixin:ReconcileDeferredCallbacks(event)
    local waiting = self.deferredCallbacks[event]
    if not waiting then
        return
    end
    self.deferredCallbacks[event] = nil
    for callbackType, callbacks in pairs(waiting) do
        local store = self.callbackTables[callbackType]
        local live = store[event]
        if not live then
            live = {}
            store[event] = live
        end
        for key, callback in pairs(callbacks) do
            live[key] = callback
        end
    end
end

function CallbackRegistryMixin:TriggerEvent(event, ...)
    if type(event) ~= "string" then
        error("CallbackRegistryMixin:TriggerEvent: the event must be a string", 2)
    end
    if not self.isUndefinedEventAllowed and not (self.Event and self.Event[event]) then
        error(string.format("CallbackRegistryMixin:TriggerEvent: '%s' is not one of this registry's events", event), 2)
    end
    local depth = (self.executingEvents[event] or 0) + 1
    self.executingEvents[event] = depth

    local closures = self.callbackTables[CLOSURE][event]
    if closures then
        for _, closure in pairs(closures) do
            securecallfunction(closure, ...)
        end
    end
    local functions = self.callbackTables[FUNCTION][event]
    if functions then
        for owner, func in pairs(functions) do
            securecallfunction(func, owner, ...)
        end
    end

    if depth == 1 then
        self.executingEvents[event] = nil
        self:ReconcileDeferredCallbacks(event)
    end
end

function CallbackRegistryMixin:UnregisterCallback(event, owner)
    if type(event) ~= "string" then
        error("CallbackRegistryMixin:UnregisterCallback: the event must be a string", 2)
    end
    if owner == nil then
        error("CallbackRegistryMixin:UnregisterCallback: an owner is required", 2)
    end
    for _, store in pairs(self.callbackTables) do
        local callbacks = store[event]
        -- Only an owner that is there is cleared: writing a new key into a table a trigger is
        -- walking would disturb the walk.
        if callbacks and callbacks[owner] ~= nil then
            callbacks[owner] = nil
        end
    end
    local waiting = self.deferredCallbacks[event]
    if waiting then
        for _, callbacks in pairs(waiting) do
            callbacks[owner] = nil
        end
    end
end

-- Forgets every callback of every event.
function CallbackRegistryMixin:UnregisterEvents()
    for callbackType in pairs(self.callbackTables) do
        self.callbackTables[callbackType] = {}
    end
end

-- Forgets every callback of the events named as keys of `events`.
function CallbackRegistryMixin:UnregisterEventsByEventTable(events)
    if type(events) ~= "table" then
        error("CallbackRegistryMixin:UnregisterEventsByEventTable: a table of events is required", 2)
    end
    for _, store in pairs(self.callbackTables) do
        for event in pairs(events) do
            store[event] = nil
        end
    end
end

-- Declares the events a registry triggers, from an array of names, as `self.Event[name] = name`.
-- Declaring one twice is an error.
function CallbackRegistryMixin:GenerateCallbackEvents(names)
    if type(names) ~= "table" then
        error("CallbackRegistryMixin:GenerateCallbackEvents: an array of event names is required", 2)
    end
    self.Event = self.Event or {}
    for _, name in ipairs(names) do
        if self.Event[name] then
            error(string.format("CallbackRegistryMixin:GenerateCallbackEvents: '%s' is already declared", name), 2)
        end
        self.Event[name] = name
    end
end

-- Called with a dot: whether `frame` declares `event`.
function CallbackRegistryMixin.DoesFrameHaveEvent(frame, event)
    return frame.Event and frame.Event[event]
end

-- ── EventRegistry ──────────────────────────────────────────────────────────────────────────────
-- One registry for everybody, which also listens for frame events on request: each frame event
-- registered through it is counted, the listening frame registers the event on the first count
-- and drops it at zero, and every fire is triggered as a callback event of the same name with the
-- event's payload. An addon may make its own registry of this kind with
-- `CreateFromMixins(EventRegistry)` and `:OnLoad()`; everything it keeps is set in `OnLoad`.

EventRegistry = CreateFromMixins(CallbackRegistryMixin)

function EventRegistry:OnLoad()
    CallbackRegistryMixin.OnLoad(self)
    self:SetUndefinedEventsAllowed(true)
    self.eventCounts = {}
    local registry = self
    local listener = CreateFrame("Frame")
    listener:SetScript("OnEvent", function(_, frameEvent, ...)
        registry:TriggerEvent(frameEvent, ...)
    end)
    self.frameEventFrame = listener
end

function EventRegistry:RegisterFrameEvent(frameEvent)
    local count = (self.eventCounts[frameEvent] or 0) + 1
    self.eventCounts[frameEvent] = count
    if count == 1 then
        self.frameEventFrame:RegisterEvent(frameEvent)
    end
end

function EventRegistry:UnregisterFrameEvent(frameEvent)
    local count = self.eventCounts[frameEvent] or 0
    if count == 0 then
        return
    end
    count = count - 1
    self.eventCounts[frameEvent] = count
    if count == 0 then
        self.frameEventFrame:UnregisterEvent(frameEvent)
    end
end

function EventRegistry:RegisterFrameEventAndCallback(frameEvent, ...)
    self:RegisterFrameEvent(frameEvent)
    return self:RegisterCallback(frameEvent, ...)
end

-- The handle's `Unregister()` drops both the callback and its count on the frame event.
function EventRegistry:RegisterFrameEventAndCallbackWithHandle(frameEvent, ...)
    self:RegisterFrameEvent(frameEvent)
    local inner = self:RegisterCallbackWithHandle(frameEvent, ...)
    local registry = self
    return {
        Unregister = function()
            registry:UnregisterFrameEvent(frameEvent)
            inner:Unregister()
        end,
    }
end

function EventRegistry:UnregisterFrameEventAndCallback(frameEvent, owner)
    self:UnregisterFrameEvent(frameEvent)
    self:UnregisterCallback(frameEvent, owner)
end

-- "EVENT : count" lines for the events named, "?" for one never registered.
function EventRegistry:GetEventCounts(...)
    local lines = {}
    for index = 1, select("#", ...) do
        local frameEvent = (select(index, ...))
        lines[index] = string.format("%s : %s", tostring(frameEvent), tostring(self.eventCounts[frameEvent] or "?"))
    end
    return table.concat(lines, "\n")
end

EventRegistry:OnLoad()

-- ── EventUtil ──────────────────────────────────────────────────────────────────────────────────

EventUtil = {}

-- Calls `callback(payload...)` the first time `frameEvent` fires with a payload that starts with
-- the given values, then stops listening.
function EventUtil.RegisterOnceFrameEventAndCallback(frameEvent, callback, ...)
    local wanted = { ... }
    local wantedCount = select("#", ...)
    local handle
    handle = EventRegistry:RegisterFrameEventAndCallbackWithHandle(frameEvent, function(_, ...)
        for index = 1, wantedCount do
            if (select(index, ...)) ~= wanted[index] then
                return
            end
        end
        handle:Unregister()
        callback(...)
    end)
end

-- Runs `callback` now when the player is already logged in, else once `PLAYER_LOGIN` fires.
function EventUtil.ContinueOnPlayerLogin(callback)
    if IsLoggedIn() then
        callback()
    else
        EventUtil.RegisterOnceFrameEventAndCallback("PLAYER_LOGIN", callback)
    end
end

-- Runs `callback` now when the addon has loaded, else once its `ADDON_LOADED` fires. The name is
-- matched as the client matches addon names, case aside.
function EventUtil.ContinueOnAddOnLoaded(addonName, callback)
    if IsAddOnLoaded(addonName) then
        callback()
        return
    end
    local wanted = string.lower(addonName)
    local handle
    handle = EventRegistry:RegisterFrameEventAndCallbackWithHandle("ADDON_LOADED", function(_, name, ...)
        if type(name) == "string" and string.lower(name) == wanted then
            handle:Unregister()
            callback(name, ...)
        end
    end)
end

-- Saved variables are in once `VARIABLES_LOADED` has fired.
local variablesLoaded = false
local variablesWaiting = {}
local variablesTriggered = false

function EventUtil.AreVariablesLoaded()
    return variablesLoaded
end

function EventUtil.ContinueOnVariablesLoaded(callback)
    if variablesLoaded then
        callback()
    else
        table.insert(variablesWaiting, callback)
    end
end

-- Runs everything `ContinueOnVariablesLoaded` queued, once.
function EventUtil.TriggerOnVariablesLoaded()
    if variablesTriggered then
        return
    end
    variablesTriggered = true
    variablesLoaded = true
    local queued = variablesWaiting
    variablesWaiting = {}
    for _, callback in ipairs(queued) do
        securecallfunction(callback)
    end
end

-- Each event of the list must fire at least once before `callback` runs (once). The events must
-- be ones the client sends.
function EventUtil.ContinueAfterAllEvents(callback, ...)
    local waiting = {}
    local remaining = select("#", ...)
    local owner = {}
    for index = 1, remaining do
        local frameEvent = (select(index, ...))
        if not C_EventUtils.IsEventValid(frameEvent) then
            error(string.format("EventUtil.ContinueAfterAllEvents: unknown event \"%s\"", tostring(frameEvent)), 2)
        end
        waiting[frameEvent] = true
    end
    for frameEvent in pairs(waiting) do
        EventRegistry:RegisterFrameEventAndCallback(frameEvent, function()
            EventRegistry:UnregisterFrameEventAndCallback(frameEvent, owner)
            if waiting[frameEvent] then
                waiting[frameEvent] = nil
                if next(waiting) == nil then
                    callback()
                end
            end
        end, owner)
    end
end

-- A set of callback handles released together.
CallbackHandleContainerMixin = {}

function CallbackHandleContainerMixin:Init()
    self.handles = {}
end

function CallbackHandleContainerMixin:RegisterCallback(registry, event, callback, owner)
    self:AddHandle(registry:RegisterCallbackWithHandle(event, callback, owner))
end

function CallbackHandleContainerMixin:AddHandle(handle)
    table.insert(self.handles, handle)
end

function CallbackHandleContainerMixin:Unregister()
    for _, handle in ipairs(self.handles) do
        handle:Unregister()
    end
    self.handles = {}
end

function CallbackHandleContainerMixin:IsEmpty()
    return #self.handles == 0
end

function EventUtil.CreateCallbackHandleContainer()
    local container = CreateFromMixins(CallbackHandleContainerMixin)
    container:Init()
    return container
end

-- The listener that marks the variables loaded.
do
    local listener = CreateFrame("Frame")
    listener:RegisterEvent("VARIABLES_LOADED")
    listener:SetScript("OnEvent", function(self)
        self:UnregisterEvent("VARIABLES_LOADED")
        EventUtil.TriggerOnVariablesLoaded()
    end)
end
