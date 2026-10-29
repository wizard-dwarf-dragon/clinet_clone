//! `PixelUtil`, the modern client's pixel-snapping helper (`SharedXML/PixelUtil.lua`).
//!
//! Not in ClassicAPI's own `docs/API.md` as of the 2026-10-05 fetch
//! (`docs/classic-api-functions.md`), and not in 1.12's `_G` either — but
//! **AlternativeClassicActionBars calls it unguarded**, in a client it refuses to run on without
//! ClassicAPI (`Core.lua:1658` tests `C_Timer` and `Mixin` and disables itself):
//!
//! ```text
//! Bar.lua:89          return PixelUtil.GetNearestPixelSize(0, scale, 1)
//! DefaultBars.lua:398 screenTop + (1.5 * PixelUtil.GetNearestPixelSize(0, targetScale, 1))
//! DefaultBars.lua:645 return PixelUtil.GetNearestPixelSize(value or 0, UIParent:GetEffectiveScale())
//! DefaultBars.lua:735 local onePixel = PixelUtil.GetNearestPixelSize(0, UIParent:GetEffectiveScale(), 1)
//! ```
//!
//! An absent `PixelUtil` is an `attempt to index global 'PixelUtil' (a nil value)` on the bar
//! geometry path — the three unguarded `GetNearestPixelSize(0, scale, 1)` calls are all asking the
//! same question, "how wide is one screen pixel in UI units", which is what every pixel-perfect
//! border in that addon is drawn from. Its own `ElementEngine.lua:26-35` *does* guard
//! `PixelUtil.SetPoint`/`SetSize`, so those two travel with the one it needs rather than being
//! required; they are here because each has one reading, and leaving them out would mean the
//! addon's guarded path stays on the unsnapped fallback while its unguarded path snaps.
//!
//! Pure arithmetic over the arguments and one widget read, so it is a Lua chunk like
//! [`super::math_ext`] rather than a Rust binding — there is no client state behind it.
//!
//! **One deliberate deviation.** Upstream reads `region:GetEffectiveScale()`. On a 1.12 widget set
//! that method exists on frames and *not* on textures or font strings, and both of the setters
//! here are called with regions (`ElementEngine` passes whatever it is laying out). Upstream can
//! assume it because in the modern client every `Texture` is a `LayoutFrame`. So the scale read
//! falls back to the region's parent, then to `UIParent` — which is the same number in every case
//! that matters, since a texture's effective scale *is* its parent's.

use mlua::Lua;

/// The upstream bodies. `GetNearestPixelSize` is the one that has to be exact, because its answer
/// is a divisor and every other function here routes through it:
///
///   * it rounds the **scaled** size to a whole pixel, then divides back, so the result is a UI
///     unit count that lands on a pixel boundary at that scale;
///   * `minPixels` clamps the **magnitude** and keeps the input's sign, which is what makes
///     `GetNearestPixelSize(0, scale, 1)` answer `1 / scale` — one physical pixel — rather than
///     the 0 a naive `max(0, 1)`-free rounding would give. That call is ACAB's whole use of this
///     file, so a version that answers 0 there would read as "the addon loads and every border it
///     draws is invisible";
///   * a zero or absent scale answers the input unchanged instead of dividing by zero. A region
///     measured before its parent has one is a real state, not a caller error.
const CHUNK: &str = r#"
PixelUtil = PixelUtil or {}

function PixelUtil.GetNearestPixelSize(uiUnitSize, layoutScale, minPixels)
    uiUnitSize = uiUnitSize or 0
    if not layoutScale or layoutScale == 0 then
        return uiUnitSize
    end
    local numPixels = Round(uiUnitSize * layoutScale)
    if minPixels then
        local floor = math.abs(minPixels)
        if math.abs(numPixels) < floor then
            numPixels = floor
            if uiUnitSize < 0 then
                numPixels = -floor
            end
        end
    end
    return numPixels / layoutScale
end

-- The scale to snap against: the region's own if it answers one (a frame), else its parent's, else
-- UIParent's. A 1.12 texture has no `GetEffectiveScale`; its effective scale is its parent's.
local function snapScale(region)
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

function PixelUtil.GetPixelToUIUnitFactor()
    local scale = snapScale(UIParent)
    if scale == 0 then
        return 1
    end
    return 1 / scale
end

function PixelUtil.SetPoint(region, point, relativeTo, relativePoint, offsetX, offsetY,
                            minPixelsX, minPixelsY)
    local scale = snapScale(region)
    region:SetPoint(point, relativeTo, relativePoint,
        PixelUtil.GetNearestPixelSize(offsetX or 0, scale, minPixelsX),
        PixelUtil.GetNearestPixelSize(offsetY or 0, scale, minPixelsY))
end

function PixelUtil.SetSize(region, width, height, minPixelsX, minPixelsY)
    local scale = snapScale(region)
    region:SetSize(PixelUtil.GetNearestPixelSize(width, scale, minPixelsX),
        PixelUtil.GetNearestPixelSize(height, scale, minPixelsY))
end

function PixelUtil.SetWidth(region, width, minPixelsX)
    region:SetWidth(PixelUtil.GetNearestPixelSize(width, snapScale(region), minPixelsX))
end

function PixelUtil.SetHeight(region, height, minPixelsY)
    region:SetHeight(PixelUtil.GetNearestPixelSize(height, snapScale(region), minPixelsY))
end
"#;

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.load(CHUNK).set_name("classic_api/pixel_util").exec()
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    /// ACAB's own three unguarded calls, which all ask the same question: one screen pixel, in UI
    /// units, at this scale. A reading that answers 0 here (`Round(0 * scale)` with the clamp
    /// skipped because the input is 0) loads the addon and draws nothing.
    #[test]
    fn one_pixel_at_a_scale_is_the_question_the_action_bars_ask() {
        let s = UiScript::new().unwrap();
        for (scale, want) in [("1", 1.0), ("2", 0.5), ("0.8", 1.25)] {
            assert_eq!(
                s.eval::<f64>(&format!(
                    "return PixelUtil.GetNearestPixelSize(0, {scale}, 1)"
                ))
                .unwrap(),
                want,
                "one pixel at scale {scale}"
            );
        }
    }

    /// The rounding half, with no `minPixels`: a size is snapped to a whole pixel at that scale
    /// and handed back in UI units, and the sign survives.
    #[test]
    fn a_size_snaps_to_a_whole_pixel_and_keeps_its_sign() {
        let s = UiScript::new().unwrap();
        // 10.4 UI units at scale 1 is 10 pixels; at scale 0.5 it is 5.2 -> 5 pixels -> 10 units.
        assert_eq!(
            s.eval::<f64>("return PixelUtil.GetNearestPixelSize(10.4, 1)")
                .unwrap(),
            10.0
        );
        assert_eq!(
            s.eval::<f64>("return PixelUtil.GetNearestPixelSize(10.4, 0.5)")
                .unwrap(),
            10.0
        );
        assert_eq!(
            s.eval::<f64>("return PixelUtil.GetNearestPixelSize(-0.2, 1, 1)")
                .unwrap(),
            -1.0,
            "the clamp raises the magnitude and keeps the direction"
        );
        // No scale is no division, not a nan.
        assert_eq!(
            s.eval::<f64>("return PixelUtil.GetNearestPixelSize(7, 0)")
                .unwrap(),
            7.0
        );
    }

    /// The two setters ACAB guards, on a texture — the receiver a 1.12 widget set does not give
    /// `GetEffectiveScale` to, and the reason the scale read here has a fallback at all.
    #[test]
    fn the_setters_snap_a_region_that_cannot_report_its_own_scale() {
        let s = UiScript::new().unwrap();
        s.run(
            r#"UIParent = CreateFrame("Frame", "UIParent")
               UIParent:SetWidth(1024) UIParent:SetHeight(768)
               Holder = CreateFrame("Frame", "Holder", UIParent)
               Holder:SetAllPoints()
               Art = Holder:CreateTexture(nil, "ARTWORK")
               PixelUtil.SetSize(Art, 10.4, 10.4)
               PixelUtil.SetPoint(Art, "TOPLEFT", Holder, "TOPLEFT", 3.7, -3.7)"#,
        )
        .unwrap();
        assert!(
            s.eval::<bool>("return Art.GetEffectiveScale == nil")
                .unwrap(),
            "the premise: a 1.12 texture cannot be asked its scale, so upstream's own read raises"
        );
        assert_eq!(s.eval::<f64>("return Art:GetWidth()").unwrap(), 10.0);
        let (_, _, _, x, y) = s
            .eval::<(String, mlua::Value, String, f64, f64)>("return Art:GetPoint(1)")
            .unwrap();
        assert_eq!((x, y), (4.0, -4.0), "both offsets snapped to whole pixels");
    }
}
