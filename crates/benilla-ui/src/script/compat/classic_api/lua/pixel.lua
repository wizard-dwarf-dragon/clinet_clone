-- Snapping sizes and offsets to whole screen pixels, so a one-pixel border stays one pixel at
-- any interface scale.
--
-- The interface is 768 units tall at scale 1, so one screen pixel is 768 / (screen height)
-- units at scale 1, and that divided by a region's effective scale at any other.

PixelUtil = {}

-- UI units per screen pixel at scale 1.
function PixelUtil.GetPixelToUIUnitFactor()
    local _, height = GetPhysicalScreenSize()
    if not height or height <= 0 then
        return 1
    end
    return 768 / height
end

-- `size` (UI units at `scale`) moved to the nearest whole number of screen pixels and answered
-- in UI units again. `minPixels` holds the result to at least that many pixels, in the
-- direction of the input's sign, so a size of 0 with a minimum of 1 is exactly one pixel. A
-- missing or zero scale answers the size as given.
function PixelUtil.GetNearestPixelSize(size, scale, minPixels)
    size = size or 0
    if size == 0 and (not minPixels or minPixels == 0) then
        return 0
    end
    if not scale or scale == 0 then
        return size
    end
    local factor = PixelUtil.GetPixelToUIUnitFactor()
    local pixels = Round(size * scale / factor)
    if minPixels then
        if size < 0 then
            if pixels > -minPixels then
                pixels = -minPixels
            end
        elseif pixels < minPixels then
            pixels = minPixels
        end
    end
    return pixels * factor / scale
end

function PixelUtil.ConvertPixelsToUI(pixels, scale)
    return PixelUtil.GetNearestPixelSize(pixels, scale)
end

-- The scale to snap a region against: its own, else its parent's, else UIParent's.
local function scaleOf(region)
    if region and region.GetEffectiveScale then
        return region:GetEffectiveScale()
    end
    local parent = region and region.GetParent and region:GetParent()
    if parent and parent.GetEffectiveScale then
        return parent:GetEffectiveScale()
    end
    if UIParent then
        return UIParent:GetEffectiveScale()
    end
    return 1
end

function PixelUtil.ConvertPixelsToUIForRegion(pixels, region)
    return PixelUtil.GetNearestPixelSize(pixels, scaleOf(region))
end

function PixelUtil.SetWidth(region, width, minPixels)
    region:SetWidth(PixelUtil.GetNearestPixelSize(width, scaleOf(region), minPixels))
end

function PixelUtil.SetHeight(region, height, minPixels)
    region:SetHeight(PixelUtil.GetNearestPixelSize(height, scaleOf(region), minPixels))
end

function PixelUtil.SetSize(region, width, height, minWidthPixels, minHeightPixels)
    PixelUtil.SetWidth(region, width, minWidthPixels)
    PixelUtil.SetHeight(region, height, minHeightPixels)
end

function PixelUtil.SetPoint(region, point, relativeTo, relativePoint, x, y, minXPixels, minYPixels)
    local scale = scaleOf(region)
    region:SetPoint(point, relativeTo, relativePoint,
        PixelUtil.GetNearestPixelSize(x or 0, scale, minXPixels),
        PixelUtil.GetNearestPixelSize(y or 0, scale, minYPixels))
end

-- A status bar's value moved to where its fill edge lands on a whole pixel. The two ends are
-- set exactly.
function PixelUtil.SetStatusBarValue(bar, value)
    local width = bar:GetUnscaledWidth()
    if not width or width <= 0 then
        bar:SetValue(value)
        return
    end
    local low, high = bar:GetMinMaxValues()
    local share = ClampedPercentageBetween(value, low, high)
    if share == 0 or share == 1 then
        bar:SetValue(value)
        return
    end
    local filled = PixelUtil.GetNearestPixelSize(width * share, bar:GetEffectiveScale())
    bar:SetValue(Lerp(low, high, filled / width))
end
