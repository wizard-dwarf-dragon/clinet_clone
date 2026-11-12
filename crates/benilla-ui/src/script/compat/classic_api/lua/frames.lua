-- Frame and region helpers of the later clients: `FrameUtil`, ancestry and rect readers, the
-- top-level-parent switch, anchors as objects with the grid and chain layouts built on them,
-- `RegionUtil`, and the tooltip line helpers.

local floor = math.floor

-- ── FrameUtil ──────────────────────────────────────────────────────────────────────────────────

FrameUtil = {}

-- Runs `func(frame, elapsed)` from the frame's `OnUpdate`, at most once per `seconds`.
-- Replaces the frame's `OnUpdate` script.
function FrameUtil.RegisterUpdateFunction(frame, seconds, func)
    frame.canUpdate = true
    local waited = 0
    frame:SetScript("OnUpdate", function(self, elapsed)
        if not self.canUpdate then
            return
        end
        waited = waited + (elapsed or arg1 or 0)
        if waited >= seconds then
            waited = 0
            func(frame, elapsed)
        end
    end)
end

function FrameUtil.UnregisterUpdateFunction(frame)
    frame.canUpdate = false
    frame:SetScript("OnUpdate", nil)
end

function FrameUtil.RegisterFrameForEvents(frame, events)
    for _, event in ipairs(events) do
        frame:RegisterEvent(event)
    end
end

function FrameUtil.UnregisterFrameForEvents(frame, events)
    for _, event in ipairs(events) do
        frame:UnregisterEvent(event)
    end
end

function FrameUtil.RegisterFrameForUnitEvents(frame, events, ...)
    for _, event in ipairs(events) do
        frame:RegisterUnitEvent(event, ...)
    end
end

-- The script names a mixin member may stand in for: a mixed-in `OnShow` becomes the frame's
-- `OnShow` script.
local SCRIPT_MEMBERS = {
    "OnEvent", "OnUpdate", "OnShow", "OnHide", "OnEnter", "OnLeave", "OnClick", "OnDoubleClick",
    "OnMouseDown", "OnMouseUp", "OnMouseWheel", "OnDragStart", "OnDragStop", "OnReceiveDrag",
    "OnSizeChanged", "OnValueChanged", "OnTextChanged", "OnEnterPressed", "OnEscapePressed",
    "OnEditFocusGained", "OnEditFocusLost", "OnKeyDown", "OnKeyUp", "OnChar", "OnAttributeChanged",
}

-- Mixes the tables into `frame`, sets its scripts from members named like scripts, then runs
-- its `OnLoad` member and, when the frame is visible, its `OnShow` member.
function FrameUtil.SpecializeFrameWithMixins(frame, ...)
    Mixin(frame, ...)
    FrameUtil.ReflectStandardScriptHandlers(frame)
end

function FrameUtil.ReflectStandardScriptHandlers(frame)
    for _, name in ipairs(SCRIPT_MEMBERS) do
        local handler = frame[name]
        if handler ~= nil and frame:HasScript(name) then
            frame:SetScript(name, handler)
        end
    end
    if frame.OnLoad then
        frame:OnLoad()
    end
    if frame.OnShow and frame:IsVisible() then
        frame:OnShow()
    end
end

-- Runs `load(frame)` once the saved variables are in. A frame registers once.
function FrameUtil.RegisterForVariablesLoaded(frame, load)
    if frame.savedVariablesEventRegistered then
        error("FrameUtil.RegisterForVariablesLoaded: this frame is already registered", 2)
    end
    frame.savedVariablesEventRegistered = true
    EventUtil.ContinueOnVariablesLoaded(function()
        load(frame)
    end)
end

-- The outermost ancestor below the screen: UIParent for an interface frame.
function FrameUtil.GetRootParent(frame)
    local parent = frame:GetParent()
    while parent do
        local above = parent:GetParent()
        if not above then
            break
        end
        parent = above
    end
    return parent
end

-- A frame of the type its template was declared with.
function FrameUtil.CreateFrame(name, parent, template)
    local info = template and C_XMLUtil.GetTemplateInfo(template)
    return CreateFrame(info and info.type or "Frame", name, parent, template)
end

-- Shrinks the frame's scale so it fits the top-level parent; never grows it.
function FrameUtil.UpdateScaleForFitSpecific(frame, width, height)
    frame:SetScale(1)
    local top = GetAppropriateTopLevelParent()
    local across = top:GetUnscaledWidth() / (width or frame:GetUnscaledWidth())
    local down = top:GetUnscaledHeight() / (height or frame:GetUnscaledHeight())
    if across < 1 or down < 1 then
        frame:SetScale(math.min(across, down))
    end
end

function FrameUtil.UpdateScaleForFit(frame, extraWidth, extraHeight)
    FrameUtil.UpdateScaleForFitSpecific(frame,
        frame:GetUnscaledWidth() + (extraWidth or 0),
        frame:GetUnscaledHeight() + (extraHeight or 0))
end

-- Reparents a frame and keeps the strata and level it was drawn at.
function FrameUtil.SetParentMaintainRenderLayering(frame, parent)
    local strata, level = frame:GetFrameStrata(), frame:GetFrameLevel()
    frame:SetParent(parent)
    frame:SetFrameStrata(strata)
    frame:SetFrameLevel(level)
end

-- Whether `ancestry` is `frame` or one of its ancestors.
function DoesAncestryInclude(ancestry, frame)
    if not ancestry then
        return false
    end
    local at = frame
    while at do
        if at == ancestry then
            return true
        end
        at = at:GetParent()
    end
    return false
end

function DoesAncestryIncludeAny(ancestry, frames)
    for _, frame in ipairs(frames) do
        if DoesAncestryInclude(ancestry, frame) then
            return true
        end
    end
    return false
end

-- The frame's screen rect divided by `scale`. A frame with no rect answers 1, 1, 1, 1 and true.
function GetUnscaledFrameRect(frame, scale)
    local left, bottom, width, height = frame:GetScaledRect()
    if left == nil then
        return 1, 1, 1, 1, true
    end
    return left / scale, bottom / scale, width / scale, height / scale
end

-- The frame's centre in screen units. A frame with no rect answers 0, 0 and true.
function GetScaledCenter(frame)
    local x, y = frame:GetCenter()
    local scale = frame:GetEffectiveScale()
    if not (x and y and scale) then
        return 0, 0, true
    end
    return x * scale, y * scale
end

-- Scales `frame` down to fit inside `parent` and centres it, when it does not fit already.
function FitToParent(parent, frame)
    local across = parent:GetUnscaledWidth() / frame:GetUnscaledWidth()
    local down = parent:GetUnscaledHeight() / frame:GetUnscaledHeight()
    if across < 1 or down < 1 then
        frame:SetScale(math.min(across, down))
        frame:SetPoint("CENTER", 0, 0)
    end
end

-- A frame that stands in for UIParent as the parent of top-level windows while it is shown.
-- Each change is announced on `EventRegistry` as "UI.AlternateTopLevelParentChanged".
local alternateTop

function SetAlternateTopLevelParent(parent)
    alternateTop = parent
    EventRegistry:TriggerEvent("UI.AlternateTopLevelParentChanged", parent)
end

function ClearAlternateTopLevelParent()
    alternateTop = nil
    EventRegistry:TriggerEvent("UI.AlternateTopLevelParentChanged")
end

function GetAppropriateTopLevelParent(excluded)
    if alternateTop and alternateTop:IsShown() and alternateTop ~= excluded then
        return alternateTop
    end
    return UIParent
end

function SetAppropriateTopLevelParent(frame)
    local parent = GetAppropriateTopLevelParent()
    if parent then
        frame:SetParent(parent)
    end
end

function GetAppropriateTooltip()
    return GameTooltip
end

function IsScrollingMessageFrame(object)
    return type(object) == "table" and object.IsObjectType ~= nil and object:IsObjectType("ScrollingMessageFrame")
end

-- ── anchors ────────────────────────────────────────────────────────────────────────────────────
-- An anchor as an object: point, relative region, relative point and offsets, applied to a
-- region with `SetPoint`. A missing point reads as TOPLEFT and a missing offset as 0.

AnchorMixin = {}

function AnchorMixin:Init(point, relativeTo, relativePoint, x, y)
    self:Set(point, relativeTo, relativePoint, x, y)
end

function AnchorMixin:Set(point, relativeTo, relativePoint, x, y)
    self.point, self.relativeTo, self.relativePoint, self.x, self.y = point, relativeTo, relativePoint, x, y
end

function AnchorMixin:SetRelativeTo(relativeTo)
    self.relativeTo = relativeTo
end

function AnchorMixin:SetOffsets(x, y)
    self.x, self.y = x, y
end

-- Copies a region's `pointIndex`th anchor.
function AnchorMixin:SetFromPoint(region, pointIndex)
    self:Set(region:GetPoint(pointIndex))
end

function AnchorMixin:Get()
    return self.point or "TOPLEFT", self.relativeTo, self.relativePoint or "TOPLEFT", self.x or 0, self.y or 0
end

function AnchorMixin:GetRelativeTo()
    return self.relativeTo
end

function AnchorMixin:SetPoint(region, clearAllPoints)
    if clearAllPoints then
        region:ClearAllPoints()
    end
    region:SetPoint(self:Get())
end

function AnchorMixin:SetPointWithExtraOffset(region, clearAllPoints, extraX, extraY)
    if clearAllPoints then
        region:ClearAllPoints()
    end
    local point, relativeTo, relativePoint, x, y = self:Get()
    region:SetPoint(point, relativeTo, relativePoint, x + extraX, y + extraY)
end

-- The relative point defaults to the point, the offsets to 0.
function CreateAnchor(point, relativeTo, relativePoint, x, y)
    return CreateAndInitFromMixin(AnchorMixin, point, relativeTo, relativePoint or point, x or 0, y or 0)
end

-- A grid: `stride` cells to a row (to a column when the direction is vertical), cells as big as
-- the first frame unless a spacing is given, `padding` between them.
GridLayoutMixin = {}

GridLayoutMixin.Direction = {
    TopLeftToBottomRight = { x = 1, y = -1, point = "TOPLEFT", relativePoint = "TOPRIGHT" },
    TopRightToBottomLeft = { x = -1, y = -1, point = "TOPRIGHT", relativePoint = "TOPLEFT" },
    BottomLeftToTopRight = { x = 1, y = 1, point = "BOTTOMLEFT", relativePoint = "BOTTOMRIGHT" },
    BottomRightToTopLeft = { x = -1, y = 1, point = "BOTTOMRIGHT", relativePoint = "BOTTOMLEFT" },
    TopLeftToBottomRightVertical = { x = 1, y = -1, isVertical = true, point = "TOPLEFT", relativePoint = "TOPRIGHT" },
    TopRightToBottomLeftVertical = { x = -1, y = -1, isVertical = true, point = "TOPRIGHT", relativePoint = "TOPLEFT" },
    BottomLeftToTopRightVertical = { x = 1, y = 1, isVertical = true, point = "BOTTOMLEFT", relativePoint = "BOTTOMRIGHT" },
    BottomRightToTopLeftVertical = { x = -1, y = 1, isVertical = true, point = "BOTTOMRIGHT", relativePoint = "BOTTOMLEFT" },
    LeftToRight = { x = 1, y = 0, point = "LEFT", relativePoint = "RIGHT" },
    RightToLeft = { x = -1, y = 0, point = "RIGHT", relativePoint = "LEFT" },
    TopToBottom = { x = 0, y = -1, isVertical = true, point = "TOP", relativePoint = "BOTTOM" },
    BottomToTop = { x = 0, y = 1, isVertical = true, point = "BOTTOM", relativePoint = "TOP" },
}

function GridLayoutMixin:Init(direction, stride, paddingX, paddingY, horizontalSpacing, verticalSpacing)
    self.direction = direction or GridLayoutMixin.Direction.TopLeftToBottomRight
    self.stride = stride or 1
    self.paddingX = paddingX or 0
    self.paddingY = paddingY or 0
    self.horizontalSpacing = horizontalSpacing
    self.verticalSpacing = verticalSpacing
end

-- `func(row, column)` answers an extra offset per cell.
function GridLayoutMixin:SetCustomOffsetFunction(func)
    self.customOffsetFunction = func
end

function GridLayoutMixin:GetCustomOffset(row, column)
    if self.customOffsetFunction then
        return self.customOffsetFunction(row, column)
    end
    return 0, 0
end

AnchorUtil = {}

function AnchorUtil.CreateAnchor(...)
    return CreateAndInitFromMixin(AnchorMixin, ...)
end

function AnchorUtil.CreateGridLayout(...)
    return CreateAndInitFromMixin(GridLayoutMixin, ...)
end

function AnchorUtil.CreateAnchorFromPoint(region, pointIndex)
    local anchor = AnchorUtil.CreateAnchor()
    anchor:SetFromPoint(region, pointIndex)
    return anchor
end

-- Places each frame in its grid cell, every cell measured from `initialAnchor`.
function AnchorUtil.GridLayout(frames, initialAnchor, layout)
    local first = frames[1]
    if not first then
        return
    end
    local width = layout.horizontalSpacing or first:GetUnscaledWidth()
    local height = layout.verticalSpacing or first:GetUnscaledHeight()
    local direction = layout.direction
    for index, frame in ipairs(frames) do
        local row = floor((index - 1) / layout.stride) + 1
        local column = (index - 1) % layout.stride + 1
        if direction.isVertical then
            row, column = column, row
        end
        local customX, customY = layout:GetCustomOffset(row, column)
        initialAnchor:SetPointWithExtraOffset(frame, true,
            (column - 1) * (width + layout.paddingX) * direction.x + customX,
            (row - 1) * (height + layout.paddingY) * direction.y + customY)
    end
end

-- Places the first frame at `initialAnchor` and each next one against the previous, on the
-- layout's direction (left to right when there is none).
function AnchorUtil.ChainLayout(frames, initialAnchor, layout, resetOffsets)
    local anchor = CreateAnchor(initialAnchor:Get())
    local direction = (layout and layout.direction) or GridLayoutMixin.Direction.LeftToRight
    for _, frame in ipairs(frames) do
        anchor:SetPoint(frame)
        local _, _, _, x, y = anchor:Get()
        if resetOffsets then
            x, y = 0, 0
        end
        if layout then
            x = layout.horizontalSpacing or x
            y = layout.verticalSpacing or y
        end
        anchor:Set(direction.point, frame, direction.relativePoint, x, y)
    end
end

-- A column: the first frame at `initialAnchor`, each next one under the previous, `padding`
-- apart.
function AnchorUtil.VerticalLayout(frames, initialAnchor, padding)
    local first = frames[1]
    if not first then
        return
    end
    initialAnchor:SetPoint(first, true)
    for index = 2, #frames do
        local frame = frames[index]
        frame:ClearAllPoints()
        frame:SetPoint("TOPLEFT", frames[index - 1], "BOTTOMLEFT", 0, -(padding or 0))
    end
end

-- Makes `count` frames with `factory(index)` and lays them out in the grid.
function AnchorUtil.GridLayoutFactoryByCount(factory, count, initialAnchor, layout)
    if count <= 0 then
        return
    end
    local frames = {}
    for index = 1, count do
        frames[index] = factory(index)
    end
    AnchorUtil.GridLayout(frames, initialAnchor, layout)
    return frames
end

-- Moves the region's anchor on `pointName` by the extra offsets.
function AnchorUtil.AdjustPointByName(region, pointName, extraX, extraY)
    for index = 1, region:GetNumPoints() do
        local point, relativeTo, relativePoint, x, y = region:GetPoint(index)
        if point == pointName then
            region:SetPoint(point, relativeTo, relativePoint, (x or 0) + extraX, (y or 0) + extraY)
            return
        end
    end
end

-- ── RegionUtil ─────────────────────────────────────────────────────────────────────────────────

RegionUtil = {}

function RegionUtil.IsDescendantOf(region, ancestor)
    if not region or not ancestor then
        return false
    end
    local at = region:GetParent()
    while at do
        if at == ancestor then
            return true
        end
        at = at:GetParent()
    end
    return false
end

function RegionUtil.IsDescendantOfOrSame(region, ancestor)
    if region and region == ancestor then
        return true
    end
    return RegionUtil.IsDescendantOf(region, ancestor)
end

function RegionUtil.IsAnyDescendantOfOrSame(regions, ancestor)
    for _, region in ipairs(regions) do
        if RegionUtil.IsDescendantOfOrSame(region, ancestor) then
            return true
        end
    end
    return false
end

-- Between the two centres; 0 when either has no position.
function RegionUtil.CalculateDistanceSqBetween(a, b)
    local ax, ay = a:GetCenter()
    local bx, by = b:GetCenter()
    if ax and bx then
        return CalculateDistanceSq(ax, ay, bx, by)
    end
    return 0
end

function RegionUtil.CalculateDistanceBetween(a, b)
    return math.sqrt(RegionUtil.CalculateDistanceSqBetween(a, b))
end

function RegionUtil.CalculateAngleBetween(a, b)
    local ax, ay = a:GetCenter()
    local bx, by = b:GetCenter()
    return CalculateAngleBetween(ax, ay, bx, by)
end

-- left, right, bottom, top.
function RegionUtil.GetSides(region)
    local left, bottom, width, height = region:GetRect()
    if not left then
        return nil
    end
    return left, left + width, bottom, bottom + height
end

-- A screen point in the region's own units from its bottom-left corner (top-left when
-- `invertY`). Nothing for a region with no position.
function RegionUtil.GetRegionPoint(region, x, y, invertY)
    local left, bottom, _, height = region:GetScaledRect()
    if not left then
        return
    end
    local scale = region:GetEffectiveScale()
    if invertY then
        return (x - left) / scale, (bottom + height - y) / scale
    end
    return (x - left) / scale, (y - bottom) / scale
end

function RegionUtil.GetRegionPointFromCursor(region, invertY)
    local x, y = GetCursorPosition()
    return RegionUtil.GetRegionPoint(region, x, y, invertY)
end

-- Every anchor of the region as an anchor object, and back.
function RegionUtil.GetPointsArray(region)
    local anchors = {}
    for index = 1, region:GetNumPoints() do
        anchors[index] = AnchorUtil.CreateAnchorFromPoint(region, index)
    end
    return anchors
end

function RegionUtil.ApplyRegionPoints(region, anchors)
    if not anchors or #anchors == 0 then
        return
    end
    region:ClearAllPoints()
    for _, anchor in ipairs(anchors) do
        anchor:SetPoint(region)
    end
end

-- left, right, top, bottom.
function RegionUtil.GetBounds(region)
    return region:GetLeft(), region:GetRight(), region:GetTop(), region:GetBottom()
end

-- `for index, region in enumerate_regions(frame)`.
function enumerate_regions(frame)
    return ipairs({ frame:GetRegions() })
end

-- ── tooltip lines ──────────────────────────────────────────────────────────────────────────────
-- Each takes the tooltip first. A colour is a colour object or any `{ r, g, b }` table; `wrap`
-- wraps long lines. The left offset of the later clients has no counterpart here and is ignored.

local function rgb(color, fallback)
    local c = color or fallback
    if c then
        return c.r, c.g, c.b
    end
    return 1, 1, 1
end

function GameTooltip_SetTitle(tooltip, text, color, wrap)
    local r, g, b = rgb(color, HIGHLIGHT_FONT_COLOR)
    tooltip:SetText(text, r, g, b, 1, wrap)
end

function GameTooltip_AddColoredLine(tooltip, text, color, wrap)
    local r, g, b = rgb(color)
    tooltip:AddLine(text, r, g, b, wrap)
end

function GameTooltip_AddNormalLine(tooltip, text, wrap)
    GameTooltip_AddColoredLine(tooltip, text, NORMAL_FONT_COLOR, wrap)
end

function GameTooltip_AddHighlightLine(tooltip, text, wrap)
    GameTooltip_AddColoredLine(tooltip, text, HIGHLIGHT_FONT_COLOR, wrap)
end

function GameTooltip_AddColoredDoubleLine(tooltip, leftText, rightText, leftColor, rightColor, wrap)
    local lr, lg, lb = rgb(leftColor)
    local rr, rg, rb = rgb(rightColor)
    tooltip:AddDoubleLine(leftText, rightText, lr, lg, lb, rr, rg, rb, wrap)
end

-- ── ScriptAnimationUtil ────────────────────────────────────────────────────────────────────────
-- Animations driven from a timer rather than an animation group: a region's first anchor,
-- alpha and scale are moved by a variation callback until the duration has run. A region runs
-- one at a time; each start answers a function that ends the animation early.

ScriptAnimationUtil = {}

function ScriptAnimationUtil.GetScriptAnimationLock(region)
    if region.scriptedAnimatedAnchorLock then
        return false
    end
    region.scriptedAnimatedAnchorLock = true
    return true
end

function ScriptAnimationUtil.ReleaseScriptAnimationLock(region)
    region.scriptedAnimatedAnchorLock = nil
end

function ScriptAnimationUtil.IsScriptAnimationLockActive(region)
    return region.scriptedAnimatedAnchorLock ~= nil
end

-- A variation callback that moves by the distances and changes alpha and scale by the given
-- amounts over the duration, along `easing` (straight when none).
function ScriptAnimationUtil.GenerateEasedVariationCallback(easing, distanceX, distanceY, alpha, scale)
    return function(elapsed, duration)
        local share = elapsed / duration
        if easing then
            share = easing(share)
        end
        return (distanceX or 0) * share, (distanceY or 0) * share, (alpha or 0) * share, (scale or 0) * share
    end
end

-- `variation(elapsed, duration)` answers offsets for x, y, alpha and scale from where the region
-- started. A region already animating is not animated again; `onFinish` runs at once instead.
function ScriptAnimationUtil.StartScriptAnimation(region, variation, duration, onFinish)
    if not ScriptAnimationUtil.GetScriptAnimationLock(region) then
        if onFinish then
            onFinish(region)
        end
        return nop
    end
    local point, relativeTo, relativePoint, x, y = region:GetPoint(1)
    local alpha, scale = region:GetAlpha(), region:GetScale()
    local function apply(dx, dy, dalpha, dscale)
        if point then
            region:SetPoint(point, relativeTo, relativePoint, (x or 0) + (dx or 0), (y or 0) + (dy or 0))
        end
        region:SetAlpha(alpha + (dalpha or 0))
        region:SetScale(scale + (dscale or 0))
    end
    local started = GetTime()
    apply(variation(0, duration))
    local ticker
    local function finish()
        if not ticker then
            return
        end
        ticker:Cancel()
        ticker = nil
        region.translationTicker = nil
        apply(variation(duration, duration))
        ScriptAnimationUtil.ReleaseScriptAnimationLock(region)
        if onFinish then
            onFinish(region)
        end
    end
    ticker = C_Timer.NewTicker(0.01, function()
        local elapsed = GetTime() - started
        if elapsed >= duration then
            finish()
        else
            apply(variation(elapsed, duration))
        end
    end)
    region.translationTicker = ticker
    return finish
end

-- `variation(region, elapsed, duration)` does whatever the step is, every `frequency` seconds.
function ScriptAnimationUtil.StartScriptAnimationGeneric(region, variation, duration, frequency, onFinish)
    if not ScriptAnimationUtil.GetScriptAnimationLock(region) then
        if onFinish then
            onFinish(region)
        end
        return nop
    end
    local started = GetTime()
    local ticker
    local function finish()
        if not ticker then
            return
        end
        ticker:Cancel()
        ticker = nil
        region.scriptAnimationTicker = nil
        variation(region, duration, duration)
        ScriptAnimationUtil.ReleaseScriptAnimationLock(region)
        if onFinish then
            onFinish(region)
        end
    end
    ticker = C_Timer.NewTicker(frequency or 0.01, function()
        local elapsed = GetTime() - started
        if elapsed >= duration then
            finish()
        else
            variation(region, elapsed, duration)
        end
    end)
    region.scriptAnimationTicker = ticker
    return finish
end

-- Fades the region to nothing over `duration`, then calls `onFinish(region)`.
function ScriptAnimationUtil.StartFadeAnimation(region, duration, onFinish, easing)
    local variation = ScriptAnimationUtil.GenerateEasedVariationCallback(easing, 0, 0, -region:GetAlpha(), 0)
    return ScriptAnimationUtil.StartScriptAnimation(region, variation, duration, function()
        region:SetAlpha(0)
        if onFinish then
            onFinish(region)
        end
    end)
end

-- Moves the region's first anchor through the offsets of `shake` (an array of `{ x, y }`), one
-- every `frequency` seconds, scaled by the UI shake strength setting, then puts it back. Answers
-- the function that stops it early.
function ScriptAnimationUtil.ShakeFrame(region, shake, maximumDuration, frequency)
    local strength = tonumber(GetCVar("ShakeStrengthUI")) or 1
    if strength <= 0 or shake[1] == nil or not ScriptAnimationUtil.GetScriptAnimationLock(region) then
        return nop
    end
    local point, relativeTo, relativePoint, x, y = region:GetPoint(1)
    local step = 1
    local stopAt = GetTime() + maximumDuration
    local ticker
    local function stop()
        if not ticker then
            return
        end
        ticker:Cancel()
        ticker = nil
        region.shakeTicker = nil
        if point then
            region:SetPoint(point, relativeTo, relativePoint, x, y)
        end
        ScriptAnimationUtil.ReleaseScriptAnimationLock(region)
    end
    ticker = C_Timer.NewTicker(frequency, function()
        local offset = shake[step]
        if point then
            region:SetPoint(point, relativeTo, relativePoint, (x or 0) + offset.x * strength, (y or 0) + offset.y * strength)
        end
        step = step + 1
        if step > #shake or GetTime() >= stopAt then
            stop()
        end
    end)
    region.shakeTicker = ticker
    return stop
end

-- A shake of random offsets up to `magnitude`, one per `frequency` seconds for `duration`.
function ScriptAnimationUtil.ShakeFrameRandom(region, magnitude, duration, frequency)
    if duration == 0 or frequency <= 0 or ScriptAnimationUtil.IsScriptAnimationLockActive(region) then
        return nop
    end
    local shake = {}
    for index = 1, math.ceil(duration / frequency) do
        shake[index] = {
            x = RandomFloatInRange(-magnitude, magnitude),
            y = RandomFloatInRange(-magnitude, magnitude),
        }
    end
    return ScriptAnimationUtil.ShakeFrame(region, shake, duration, frequency)
end

-- ── cooldown helpers ───────────────────────────────────────────────────────────────────────────

-- Starts the sweep when the cooldown is enabled and has a start and a length, and clears it
-- otherwise. `enable` is true or a non-zero number.
function CooldownFrame_Set(cooldown, start, duration, enable, forceShowDrawEdge, modRate)
    if enable and enable ~= 0 and start and start > 0 and duration and duration > 0 then
        cooldown:SetDrawEdge(forceShowDrawEdge)
        cooldown:SetCooldown(start, duration, modRate)
    else
        CooldownFrame_Clear(cooldown)
    end
end

function CooldownFrame_Clear(cooldown)
    cooldown:Clear()
end

-- Shows a share of the sweep and holds it there: 0.25 is a quarter gone.
function CooldownFrame_SetDisplayAsPercentage(cooldown, share)
    local length = 100
    cooldown:SetCooldown(GetTime() - length * share, length)
    cooldown:Pause()
end

-- ── cursor, interpolation, smoothed bars ───────────────────────────────────────────────────────

InputUtil = {}

-- The cursor in `parent`'s units.
function InputUtil.GetCursorPosition(parent)
    local x, y = GetCursorPosition()
    local scale = parent:GetEffectiveScale()
    return x / scale, y / scale
end

-- Puts `region`'s `point` on the cursor, against the top-level parent.
function InputUtil.AnchorRegionToCursor(region, point)
    local parent = GetAppropriateTopLevelParent()
    local x, y = InputUtil.GetCursorPosition(parent)
    local left = parent:GetLeft()
    if left then
        x = x - left
    end
    region:ClearAllPoints()
    region:SetPoint(point, parent, "BOTTOMLEFT", x, y)
end

InterpolatorUtil = {}

function InterpolatorUtil.InterpolateLinear(from, to, t)
    return from * (1 - t) + to * t
end

-- Fast at first and settling at the end, along a quarter sine.
function InterpolatorUtil.InterpolateEaseOut(from, to, t)
    local eased = math.sin(t * math.pi / 2)
    return from * (1 - eased) + to * eased
end

-- Moves a value from one number to another over `seconds`, handing each step to `setter` and
-- calling `finished` at the end. A new move replaces the one running.
InterpolatorMixin = {}

function InterpolatorMixin:Interpolate(from, to, seconds, setter, finished)
    if self.interpolateTo and ApproximatelyEqual(from, to) then
        return
    end
    self:Cancel()
    self.interpolateTo = to
    local length = math.max(0, seconds)
    local elapsed = 0
    local mover = self
    local function step()
        elapsed = elapsed + GetTickTime()
        local share = 1
        if length > 0 then
            share = Saturate(elapsed / length)
        end
        setter(mover.interpolateFunc(from, to, share))
        if share >= 1 then
            mover:Cancel()
            if finished then
                finished()
            end
            return false
        end
        return true
    end
    if step() then
        self.timer = C_Timer.NewTicker(0, step)
    end
end

function InterpolatorMixin:GetInterpolateTo()
    return self.interpolateTo
end

function InterpolatorMixin:Cancel()
    self.interpolateTo = nil
    if self.timer then
        self.timer:Cancel()
        self.timer = nil
    end
end

function CreateInterpolator(interpolate)
    local mover = CreateFromMixins(InterpolatorMixin)
    mover.interpolateFunc = interpolate or InterpolatorUtil.InterpolateEaseOut
    return mover
end

-- A status bar that slides to the value it is given rather than jumping, a quarter of the way
-- each sixtieth of a second. One timer runs while any bar is still moving.
local slidingBars = {}
local slideTicker

local function slideBars()
    for bar, target in pairs(slidingBars) do
        local low, high = bar:GetMinMaxValues()
        local goal = Clamp(target, low, high)
        local now = FrameDeltaLerp(bar:GetValue(), goal, 0.25)
        local span = high - low
        if span <= 0 or math.abs((now - goal) / span) < 0.00001 then
            slidingBars[bar] = nil
            bar:SetValue(goal)
        else
            bar:SetValue(now)
        end
    end
    if next(slidingBars) == nil and slideTicker then
        slideTicker:Cancel()
        slideTicker = nil
    end
end

SmoothStatusBarMixin = {}

-- Jumps to `value`, or to the value the bar was sliding to when none is given.
function SmoothStatusBarMixin:ResetSmoothedValue(value)
    local target = slidingBars[self]
    slidingBars[self] = nil
    if value or target then
        self:SetValue(value or target)
    end
end

function SmoothStatusBarMixin:SetSmoothedValue(value)
    slidingBars[self] = value
    if not slideTicker then
        slideTicker = C_Timer.NewTicker(0, slideBars)
    end
end

-- New bounds; a slide under way is scaled to the new maximum.
function SmoothStatusBarMixin:SetMinMaxSmoothedValue(low, high)
    self:SetMinMaxValues(low, high)
    local target = slidingBars[self]
    if target and high ~= 0 and self.lastSmoothedMax and self.lastSmoothedMax ~= 0 then
        slidingBars[self] = target * high / self.lastSmoothedMax
    end
    self.lastSmoothedMin = low
    self.lastSmoothedMax = high
end
