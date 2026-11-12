-- ClassicAPI's frame templates that 1.12's FrameXML has none of, each built in Lua where
-- `CreateFrame` would apply a FrameXML template of the name (`object::REG_LUA_TEMPLATES`).
--
-- `InsetFrameTemplate` is a panel's darker content well. `WowClassicScrollBar` is a vertical
-- scroll bar on 1.12's own scroll bar art, and `WowTrimScrollBar` and `MinimalScrollBar`, two
-- later clients' bars whose art this client does not ship, are the same bar. The bar is the
-- scroll controller ClassicAPI's ScrollBox drives: it holds a scroll position, the share of the
-- content in view and the share one step moves, all as fractions of 0 to 1, and sends the
-- callback event `OnScroll` with the new position when the player moves it. Setting the position
-- from code moves the thumb and sends nothing, so two controllers can follow each other.
--
-- The chunk returns its installer. `W.templates` is the registry `CreateFrame` reads.
return function(W)
    local lower, min, max, abs = string.lower, math.min, math.max, math.abs

    local function define(name, frameType, width, height, build)
        W.templates[lower(name)] = {
            name = name, type = frameType, width = width, height = height, build = build,
        }
    end

    -- ── InsetFrameTemplate ───────────────────────────────────────────────────────────────────
    -- A black fill at half alpha over the whole frame, kept at its parent's frame level.
    define("InsetFrameTemplate", "Frame", 0, 0, function(frame)
        local parent = frame:GetParent()
        if parent then frame:SetFrameLevel(parent:GetFrameLevel()) end
        local name = frame:GetName()
        local bg = frame:CreateTexture(name and (name .. "Bg"), "BACKGROUND")
        bg:SetAllPoints(frame)
        bg:SetTexture(0, 0, 0, 0.5)
        frame.Bg = bg
    end)

    -- ── The scroll bar ───────────────────────────────────────────────────────────────────────

    local ART = "Interface\\Buttons\\UI-ScrollBar-"
    -- 1.12's scroll bar pieces are 16 units square, their art the middle half of each file.
    local PIECE = 16
    -- A held stepper repeats after this long, then every REPEAT seconds.
    local HOLD, REPEAT = 0.3, 0.05
    local EPSILON = 0.0001

    local function clamp(v)
        if v ~= v then return 0 end
        return max(0, min(1, v))
    end

    local Bar = {}

    function Bar.GetScrollPercentage(self) return self.scrollPercentage end
    function Bar.GetVisibleExtentPercentage(self) return self.visibleExtentPercentage end
    function Bar.GetPanExtentPercentage(self) return self.panExtentPercentage end
    function Bar.IsScrollAllowed(self) return self.allowScroll end
    function Bar.GetHideIfUnscrollable(self) return self.hideIfUnscrollable end
    function Bar.CanInterpolateScroll(self) return false end
    function Bar.SetInterpolateScroll(self) end
    function Bar.GetThumb(self) return self.Track.Thumb end
    function Bar.GetTrack(self) return self.Track end
    function Bar.GetBackStepper(self) return self.Back end
    function Bar.GetForwardStepper(self) return self.Forward end

    -- Content is scrollable while less than all of it is in view.
    function Bar.HasScrollableExtent(self)
        local visible = self.visibleExtentPercentage
        return visible > EPSILON and visible < 1 - EPSILON
    end

    -- Moves the thumb to the position and enables the steppers that can still move it.
    function Bar.Update(self)
        local scrollable = self:HasScrollableExtent()
        if self.hideIfUnscrollable then
            if scrollable then self:Show() else self:Hide() end
        end
        local track, thumb = self.Track, self.Track.Thumb
        local travel = max(0, (track:GetHeight() or 0) - PIECE)
        thumb:ClearAllPoints()
        thumb:SetPoint("TOP", track, "TOP", 0, -travel * self.scrollPercentage)
        if scrollable then thumb:Show() else thumb:Hide() end
        local live = scrollable and self.allowScroll
        if live and self.scrollPercentage > EPSILON then self.Back:Enable() else self.Back:Disable() end
        if live and self.scrollPercentage < 1 - EPSILON then
            self.Forward:Enable()
        else
            self.Forward:Disable()
        end
    end

    function Bar.SetScrollPercentage(self, percentage)
        self.scrollPercentage = clamp(tonumber(percentage) or 0)
        self:Update()
    end

    function Bar.SetVisibleExtentPercentage(self, percentage)
        self.visibleExtentPercentage = clamp(tonumber(percentage) or 0)
        self:Update()
    end

    function Bar.SetPanExtentPercentage(self, percentage)
        self.panExtentPercentage = clamp(tonumber(percentage) or 0)
    end

    function Bar.SetHideIfUnscrollable(self, hide)
        self.hideIfUnscrollable = hide and true or false
        self:Update()
    end

    function Bar.SetScrollAllowed(self, allowed)
        allowed = allowed and true or false
        if allowed == self.allowScroll then return end
        self.allowScroll = allowed
        self:Update()
        self:TriggerEvent("OnAllowScrollChanged", allowed)
    end

    -- A move the player made: the position, then `OnScroll` with it.
    local function scrollTo(self, percentage)
        if not self.allowScroll or not self:HasScrollableExtent() then return end
        local before = self.scrollPercentage
        self:SetScrollPercentage(percentage)
        if abs(self.scrollPercentage - before) > EPSILON then
            self:TriggerEvent("OnScroll", self.scrollPercentage)
        end
    end

    -- One step back (-1) or forward (1): the pan extent.
    function Bar.ScrollStepInDirection(self, direction)
        scrollTo(self, self.scrollPercentage + (tonumber(direction) or 0) * self.panExtentPercentage)
    end

    -- One page back (-1) or forward (1): what is in view.
    function Bar.ScrollPageInDirection(self, direction)
        scrollTo(self, self.scrollPercentage + (tonumber(direction) or 0) * self.visibleExtentPercentage)
    end

    function Bar.ScrollIncrease(self) self:ScrollStepInDirection(1) end
    function Bar.ScrollDecrease(self) self:ScrollStepInDirection(-1) end

    -- The cursor's height in `region`'s own units.
    local function cursorY(region)
        local _, y = GetCursorPosition()
        return (y or 0) / (region:GetEffectiveScale() or 1)
    end

    -- A stepper: steps once when pressed, then repeats while held.
    local function stepper(bar, direction, piece)
        local button = CreateFrame("Button", nil, bar)
        button:SetWidth(PIECE)
        button:SetHeight(PIECE)
        for _, state in ipairs({ "Up", "Down", "Disabled", "Highlight" }) do
            local texture = button:CreateTexture(nil, state == "Highlight" and "HIGHLIGHT" or "ARTWORK")
            texture:SetTexture(ART .. piece .. "-" .. state)
            texture:SetTexCoord(0.25, 0.75, 0.25, 0.75)
            texture:SetAllPoints(button)
            if state == "Up" then
                button:SetNormalTexture(texture)
            elseif state == "Down" then
                button:SetPushedTexture(texture)
            elseif state == "Disabled" then
                button:SetDisabledTexture(texture)
            else
                texture:SetBlendMode("ADD")
                button:SetHighlightTexture(texture)
            end
        end
        button.direction = direction
        -- The repeat runs only while the button is held, so an idle bar costs no frame time.
        local wait = 0
        local function repeatStep(_, elapsed)
            wait = wait - (tonumber(elapsed) or tonumber(arg1) or 0)
            if wait <= 0 then
                wait = REPEAT
                bar:ScrollStepInDirection(direction)
            end
        end
        button:SetScript("OnMouseDown", function()
            local enabled = button:IsEnabled()
            if not enabled or enabled == 0 then return end
            wait = HOLD
            button:SetScript("OnUpdate", repeatStep)
            bar:ScrollStepInDirection(direction)
        end)
        local function release() button:SetScript("OnUpdate", nil) end
        button:SetScript("OnMouseUp", release)
        button:SetScript("OnHide", release)
        return button
    end

    local function buildBar(frame)
        if not frame.TriggerEvent then
            for k, v in pairs(CallbackRegistryMixin) do frame[k] = v end
            CallbackRegistryMixin.OnLoad(frame)
        end
        local events = {}
        if frame.Event then
            for k, v in pairs(frame.Event) do events[k] = v end
        end
        events.OnScroll, events.OnAllowScrollChanged = "OnScroll", "OnAllowScrollChanged"
        frame.Event = events
        for name, method in pairs(Bar) do frame[name] = method end
        frame.scrollPercentage, frame.visibleExtentPercentage, frame.panExtentPercentage = 0, 0, 0.1
        frame.allowScroll, frame.hideIfUnscrollable = true, false
        frame:SetWidth(PIECE)
        frame:SetHeight(560)
        frame:EnableMouse(true)
        frame:EnableMouseWheel(true)

        local back = stepper(frame, -1, "ScrollUpButton")
        back:SetPoint("TOP", frame, "TOP", 0, 0)
        local forward = stepper(frame, 1, "ScrollDownButton")
        forward:SetPoint("BOTTOM", frame, "BOTTOM", 0, 0)
        frame.Back, frame.Forward = back, forward

        local track = CreateFrame("Frame", nil, frame)
        track:SetPoint("TOPLEFT", back, "BOTTOMLEFT", 0, 0)
        track:SetPoint("BOTTOMRIGHT", forward, "TOPRIGHT", 0, 0)
        track:EnableMouse(true)
        local fill = track:CreateTexture(nil, "BACKGROUND")
        fill:SetAllPoints(track)
        fill:SetTexture(0, 0, 0, 0.75)
        frame.Track = track

        local thumb = CreateFrame("Button", nil, track)
        thumb:SetWidth(PIECE)
        thumb:SetHeight(PIECE)
        thumb:EnableMouse(true)
        local knob = thumb:CreateTexture(nil, "ARTWORK")
        knob:SetTexture(ART .. "Knob")
        knob:SetTexCoord(0.25, 0.75, 0.25, 0.75)
        knob:SetAllPoints(thumb)
        thumb.thumbTexture = knob
        track.Thumb = thumb

        -- A press on the track pages toward the cursor; a press on the thumb drags it.
        track:SetScript("OnMouseDown", function()
            if cursorY(track) > (thumb:GetBottom() or 0) + PIECE / 2 then
                frame:ScrollPageInDirection(-1)
            else
                frame:ScrollPageInDirection(1)
            end
        end)
        -- The drag follows the cursor only while the thumb is held.
        local grabY, grabAt = 0, 0
        local function drag()
            local travel = (track:GetHeight() or 0) - PIECE
            if travel <= 0 then return end
            scrollTo(frame, grabAt + (grabY - cursorY(track)) / travel)
        end
        thumb:SetScript("OnMouseDown", function()
            grabY, grabAt = cursorY(track), frame.scrollPercentage
            thumb:SetScript("OnUpdate", drag)
        end)
        local function letGo() thumb:SetScript("OnUpdate", nil) end
        thumb:SetScript("OnMouseUp", letGo)
        thumb:SetScript("OnHide", letGo)
        track:SetScript("OnSizeChanged", function() frame:Update() end)
        frame:SetScript("OnMouseWheel", function(_, delta)
            frame:ScrollStepInDirection(-(tonumber(delta) or tonumber(arg1) or 0))
        end)
        frame:Update()
    end

    for _, name in ipairs({ "WowClassicScrollBar", "WowTrimScrollBar", "MinimalScrollBar" }) do
        define(name, "EventFrame", PIECE, 560, buildBar)
    end
end
