//! `PixelUtil`, the later clients' pixel-snapping helper.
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
//! The Lua is `lua/pixel.lua`. One screen pixel is `768 / screen height` UI units at scale 1
//! (`GetPhysicalScreenSize`), divided by the region's effective scale; a texture, which stock
//! 1.12 gives no `GetEffectiveScale`, snaps against its parent's, then `UIParent`'s.

use mlua::Lua;

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.load(include_str!("lua/pixel.lua"))
        .set_name("benilla:classic_api/pixel.lua")
        .exec()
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

    /// The two setters ACAB guards, on a texture: the receiver stock 1.12 gives no
    /// `GetEffectiveScale`, which is why the scale read here has a fallback, and which
    /// `widgets.rs` answers with the owner's scale, the same number the fallback finds.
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
            s.eval::<bool>("return Art:GetEffectiveScale() == Holder:GetEffectiveScale()")
                .unwrap(),
            "a texture's effective scale is its owner's, by either route"
        );
        assert_eq!(s.eval::<f64>("return Art:GetWidth()").unwrap(), 10.0);
        let (_, _, _, x, y) = s
            .eval::<(String, mlua::Value, String, f64, f64)>("return Art:GetPoint(1)")
            .unwrap();
        assert_eq!((x, y), (4.0, -4.0), "both offsets snapped to whole pixels");
    }

    /// On a screen that is not 768 tall a pixel is not a UI unit: at 1080 lines one pixel is
    /// 768/1080 of a unit at scale 1. A status bar's value lands on a whole pixel of its fill.
    #[test]
    fn the_screen_height_sets_the_pixel_size() {
        let mut s = UiScript::new().unwrap();
        s.set_screen_size(1920.0, 1080.0);
        let one: f64 = s
            .eval("return PixelUtil.GetNearestPixelSize(0, 1, 1)")
            .unwrap();
        assert!((one - 768.0 / 1080.0).abs() < 1e-9, "{one}");
        assert_eq!(
            s.eval::<f64>("return PixelUtil.ConvertPixelsToUI(0, 1)")
                .unwrap(),
            0.0
        );
        s.set_screen_size(1024.0, 768.0);
        s.run(
            "Bar = CreateFrame('StatusBar', nil, UIParent) Bar:SetWidth(100) Bar:SetHeight(4) \
             Bar:SetPoint('CENTER', UIParent, 'CENTER') Bar:SetMinMaxValues(0, 3) \
             PixelUtil.SetStatusBarValue(Bar, 1)",
        )
        .unwrap();
        let value: f64 = s.eval("return Bar:GetValue()").unwrap();
        assert!((value - 0.99).abs() < 1e-6, "33 of 100 pixels: {value}");
    }
}
