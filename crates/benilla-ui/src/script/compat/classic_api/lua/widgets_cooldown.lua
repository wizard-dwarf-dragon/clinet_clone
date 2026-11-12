-- The Cooldown frame type: a Frame that counts one cooldown down, shows its time left as a
-- shade and as numbers, runs `OnCooldownDone` when it ends and hides itself after the flash.
--
-- What is drawn: the shade is one solid-colour texture that covers the share of the frame still
-- to go, from the bottom edge up, in place of the radial sweep; the edge line and the flash are
-- not drawn, so their flags, colours, textures and the start angle are kept and read back only.
-- The countdown numbers are a real font string.
--
-- A cooldown that is running has a child frame with an `OnUpdate`; one that is idle, paused or
-- hidden has none, so a cooldown costs nothing until it is started.
--
-- The chunk returns its installer; see `widgets_intrinsic.lua` for `W.types`.
return function(W)
    local type, tonumber, floor, ceil, format = type, tonumber, math.floor, math.ceil, string.format
    local frameType, frameIsType = W.Frame.GetObjectType, W.Frame.IsObjectType

    -- The CVar that turns the numbers on is registered when the first cooldown is made, so a
    -- session without one registers nothing.
    local registered = false

    local state = setmetatable({}, { __mode = "k" })

    local function label(self)
        return (self.GetName and self:GetName()) or "<unnamed>"
    end

    local function num(v)
        local t = type(v)
        if t == "number" then return v end
        if t == "string" then return tonumber(v) end
    end

    local function flag(v)
        return (v and v ~= 0) and true or false
    end

    -- The `countdownForCooldowns` CVar, read at most once a second for all cooldowns together.
    local numbersOn, numbersReadAt = false, nil
    local function numbersWanted(now)
        if not numbersReadAt or now - numbersReadAt >= 1 or now < numbersReadAt then
            local ok, value = pcall(GetCVar, "countdownForCooldowns")
            numbersOn = ok and tonumber(value) == 1
            numbersReadAt = now
        end
        return numbersOn
    end

    -- The phase at `now`, with nothing changed: "sweep", "flash" or nil for a cooldown that is
    -- over or was never started.
    local function phaseAt(s, now)
        if not s.start then return nil end
        local finish = s.start + s.duration
        if not s.done and now < finish then return "sweep" end
        if s.drawBling and now < finish + s.modRate then return "flash" end
        return nil
    end

    local function clock(s)
        return s.paused and s.pausedAt or GetTime()
    end

    local function countdownText(s, left)
        if s.formatter then
            local ok, text = pcall(s.formatter.FormatNumber, s.formatter, left)
            return ok and text or ""
        end
        if left < s.millisecondsThreshold then
            return format("%.1f", ceil(left * 10) / 10)
        end
        local seconds = ceil(left)
        if seconds < 60 then return format("%d", seconds) end
        if seconds < 3600 then
            if seconds < s.abbrevThreshold then
                return format("%d:%02d", floor(seconds / 60), seconds - floor(seconds / 60) * 60)
            end
            return format("%dm", ceil(seconds / 60))
        end
        if seconds < 86400 then return format("%dh", ceil(seconds / 3600)) end
        return format("%dd", ceil(seconds / 86400))
    end

    local function countdownString(self, s)
        if not s.text then
            local text = self:CreateFontString(nil, "OVERLAY")
            text:SetFont("Fonts\\FRIZQT__.TTF", 16, "OUTLINE")
            text:SetPoint("CENTER", self, "CENTER", 0, 0)
            s.text = text
        end
        return s.text
    end

    -- Put the shade and the numbers where `now` has them. Both are written only when what they
    -- show changes: the shade by whole units of height, the numbers by their text.
    local function draw(self, s, now, phase)
        local share = 0
        if phase == "sweep" then
            local gone = (now - s.start) / s.duration
            if gone < 0 then gone = 0 elseif gone > 1 then gone = 1 end
            share = s.reverse and gone or 1 - gone
        elseif phase == "flash" and s.reverse then
            share = 1
        end
        local height = s.drawSwipe and floor(share * (self:GetHeight() or 0) + 0.5) or 0
        if height ~= s.shadeHeight then
            s.shadeHeight = height
            local shade = s.shade
            if height > 0 then
                if not shade then
                    shade = self:CreateTexture(nil, "ARTWORK")
                    shade:SetPoint("BOTTOMLEFT", self, "BOTTOMLEFT", 0, 0)
                    shade:SetPoint("BOTTOMRIGHT", self, "BOTTOMRIGHT", 0, 0)
                    local c = s.swipeColor
                    shade:SetTexture(c[1], c[2], c[3], c[4])
                    s.shade = shade
                end
                shade:SetHeight(height)
                shade:Show()
            elseif shade then
                shade:Hide()
            end
        end

        local text = ""
        if phase == "sweep" and not s.hideNumbers and s.duration * 1000 > s.minimumDuration
            and numbersWanted(GetTime()) then
            text = countdownText(s, s.start + s.duration - now)
        end
        if text ~= s.shownText then
            s.shownText = text
            if text ~= "" or s.text then countdownString(self, s):SetText(text) end
        end
    end

    local function rest(s)
        if s.driving then
            s.driving = false
            s.driver:SetScript("OnUpdate", nil)
        end
    end

    -- One step of a running cooldown: the end of the sweep runs the script once, and the end of
    -- the flash hides the frame.
    local function step(self, s)
        local now = clock(s)
        if s.start and not s.done and now >= s.start + s.duration then
            s.done = true
            W.fire(self, "OnCooldownDone")
            if state[self] ~= s or not s.start then return end
        end
        local phase = phaseAt(s, now)
        draw(self, s, now, phase)
        if not phase then
            rest(s)
            self:Hide()
        end
    end

    local function drive(self, s)
        if s.paused then
            rest(s)
            return
        end
        if s.driving then return end
        if not s.driver then
            s.driver = CreateFrame("Frame", nil, self)
            s.tick = function() step(self, s) end
        end
        s.driving = true
        s.driver:SetScript("OnUpdate", s.tick)
    end

    local function begin(self, s, start, duration, modRate)
        if duration <= 0 then
            s.start, s.duration, s.done = nil, 0, true
            rest(s)
            draw(self, s, 0, nil)
            self:Hide()
            return
        end
        s.start, s.duration, s.done = start, duration, false
        s.modRate = (modRate and modRate > 0) and modRate or 1
        s.edgeLive = s.drawEdge
        if s.paused then s.pausedAt = GetTime() end
        self:Show()
        draw(self, s, clock(s), phaseAt(s, clock(s)))
        drive(self, s)
    end

    local C = {}

    function C.GetObjectType() return "Cooldown" end
    function C.IsObjectType(self, name)
        if type(name) == "string" and string.lower(name) == "cooldown" then return 1 end
        return frameIsType(self, name)
    end

    function C.SetCooldown(self, start, duration, modRate)
        start, duration = num(start), num(duration)
        if not start or not duration then
            error("Usage: " .. label(self) .. ":SetCooldown(start, duration[, modRate])", 2)
        end
        begin(self, state[self], start, duration, num(modRate))
    end

    function C.SetCooldownDuration(self, duration, modRate)
        duration = num(duration)
        if not duration then
            error("Usage: " .. label(self) .. ":SetCooldownDuration(duration[, modRate])", 2)
        end
        begin(self, state[self], GetTime(), duration, num(modRate))
    end

    function C.SetCooldownFromExpirationTime(self, expirationTime, duration, modRate)
        expirationTime, duration = num(expirationTime), num(duration)
        if not expirationTime or not duration then
            error("Usage: " .. label(self)
                .. ":SetCooldownFromExpirationTime(expirationTime, duration[, modRate])", 2)
        end
        begin(self, state[self], expirationTime - duration, duration, num(modRate))
    end

    function C.Clear(self)
        local s = state[self]
        s.start, s.duration, s.done = nil, 0, true
        rest(s)
        draw(self, s, 0, nil)
        self:Hide()
    end

    function C.GetCooldownTimes(self)
        local s = state[self]
        if not s.start then return 0, 0 end
        if phaseAt(s, clock(s)) == "sweep" then
            return s.start * 1000, s.duration * 1000
        end
        return (s.start + s.duration) * 1000, 1000 * s.modRate
    end

    function C.GetCooldownDuration(self)
        local _, duration = self:GetCooldownTimes()
        return duration
    end

    function C.GetCooldownDisplayDuration(self)
        local _, duration = self:GetCooldownTimes()
        return duration / state[self].modRate
    end

    function C.SetPaused(self, paused)
        local s = state[self]
        paused = flag(paused)
        if paused == s.paused then return end
        if paused then
            s.paused, s.pausedAt = true, GetTime()
            rest(s)
        else
            -- The time spent paused is time the cooldown did not run.
            if s.start then s.start = s.start + (GetTime() - s.pausedAt) end
            s.paused, s.pausedAt = false, nil
            if s.start and phaseAt(s, GetTime()) then drive(self, s) end
        end
    end
    function C.Pause(self) self:SetPaused(true) end
    function C.Resume(self) self:SetPaused(false) end
    function C.IsPaused(self) return state[self].paused end

    local function pair(name, field)
        C["Set" .. name] = function(self, value)
            state[self][field] = flag(value)
        end
        C["Get" .. name] = function(self) return state[self][field] end
    end
    pair("Reverse", "reverse")
    pair("DrawEdge", "drawEdge")
    pair("DrawSwipe", "drawSwipe")
    pair("DrawBling", "drawBling")
    pair("HideCountdownNumbers", "hideNumbers")

    local function number(name, field, argument)
        C["Set" .. name] = function(self, value)
            value = num(value)
            if not value then
                error("Usage: " .. label(self) .. ":Set" .. name .. "(" .. argument .. ")", 2)
            end
            state[self][field] = value
        end
        C["Get" .. name] = function(self) return state[self][field] end
    end
    number("Rotation", "rotation", "radians")
    number("CountdownAbbrevThreshold", "abbrevThreshold", "seconds")
    number("CountdownMillisecondsThreshold", "millisecondsThreshold", "seconds")
    number("MinimumCountdownDuration", "minimumDuration", "milliseconds")

    local function colour(self, method, into, r, g, b, a)
        r, g, b = num(r), num(g), num(b)
        if not r or not g or not b then
            error("Usage: " .. label(self) .. ":" .. method .. "(r, g, b [, a])", 3)
        end
        into[1], into[2], into[3], into[4] = r, g, b, num(a) or 1
    end

    local function repaint(s)
        if s.shade then
            local c = s.swipeColor
            s.shade:SetTexture(c[1], c[2], c[3], c[4])
        end
    end

    function C.SetSwipeColor(self, r, g, b, a)
        local s = state[self]
        colour(self, "SetSwipeColor", s.swipeColor, r, g, b, a)
        repaint(s)
    end
    function C.SetEdgeColor(self, r, g, b, a)
        colour(self, "SetEdgeColor", state[self].edgeColor, r, g, b, a)
    end

    local function texture(method, fileField, colourField, after)
        C[method] = function(self, file, r, g, b, a)
            local s = state[self]
            if type(file) ~= "string" then
                error("Usage: " .. label(self) .. ":" .. method .. "(\"texture\" [, r, g, b, a])", 2)
            end
            s[fileField] = file
            if r ~= nil or g ~= nil or b ~= nil then
                colour(self, method, s[colourField], r, g, b, a)
            end
            if after then after(s) end
        end
    end
    texture("SetSwipeTexture", "swipeTexture", "swipeColor", repaint)
    texture("SetEdgeTexture", "edgeTexture", "edgeColor")
    texture("SetBlingTexture", "blingTexture", "blingColor")

    function C.GetCountdownFontString(self)
        return countdownString(self, state[self])
    end

    function C.SetCountdownFormatter(self, formatter)
        local s = state[self]
        if formatter ~= nil and not (pcall(function() return formatter.FormatNumber end)
            and formatter.FormatNumber) then
            error("Usage: " .. label(self) .. ":SetCountdownFormatter([formatter])", 2)
        end
        s.formatter = formatter
        s.shownText = nil
    end
    function C.GetCountdownFormatter(self) return state[self].formatter end

    W.types.cooldown = {
        kind = "Frame",
        setup = function(frame)
            if not registered then
                registered = true
                RegisterCVar("countdownForCooldowns", "0")
            end
            -- A new cooldown is one whose sweep is already over: shown, it lasts out its flash.
            local s = {
                start = GetTime(), duration = 0, done = true, modRate = 1,
                paused = false, reverse = false, drawEdge = false, drawSwipe = true,
                drawBling = true, hideNumbers = false, rotation = 0,
                abbrevThreshold = 120, millisecondsThreshold = 0, minimumDuration = 2000,
                swipeColor = { 0, 0, 0, 0.63 }, edgeColor = { 1, 1, 1, 1 },
                blingColor = { 0.3, 0.6, 1, 1 },
                shadeHeight = 0, shownText = "",
            }
            state[frame] = s
            for name, method in pairs(C) do frame[name] = method end
            drive(frame, s)
        end,
        templates = {
            cooldownframetemplate = function(frame)
                local parent = frame:GetParent()
                if parent then frame:SetAllPoints(parent) end
                frame:Hide()
            end,
        },
    }
end
