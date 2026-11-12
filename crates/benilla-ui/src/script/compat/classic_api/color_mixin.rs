//! The colour object of the later clients: `ColorMixin`, `CreateColor` and the bare colour
//! helpers around them, the class-colour readers and `C_UIColor`. The Lua is `lua/color.lua`.
//!
//! 1.12 passes colours as loose `r, g, b` numbers, so none of this exists there. pfUI stores
//! `CreateColor(...)` objects for its class colours and totem slots and calls methods on them
//! (`pfUI.lua:100-108`, `modules/totems.lua`, `api/api.lua:262`).
//!
//! The hex order is `AARRGGBB`, matching 1.12's own `|c` escape and
//! `C_ColorUtil.GenerateTextColorCode` (`color_util.rs`), so a string from either side is
//! interchangeable; pfUI mixes both.

use mlua::{Lua, Table};

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.load(include_str!("lua/color.lua"))
        .set_name("benilla:classic_api/color.lua")
        .exec()
}

/// Build a `ColorMixin` object the way Lua would, for the `C_*` getters whose modern return *is* a
/// colour object rather than loose numbers (`C_UnitAuras.GetAuraDispelTypeColor`,
/// `C_ClassColor.GetClassColor`). Those are the calls that made this necessary: pfUI writes
/// `GetAuraDispelTypeColor(dtype):GetRGBA()` (`api/unitframes.lua:1778`), so a tuple return is not
/// merely less convenient, it raises.
///
/// `CreateColor` is read from globals at call time rather than held as a `Function`: this crate
/// keeps no persistent Lua function handles (the `LUAI_MAXCSTACK` discipline), and it also means the
/// install order inside this directory does not matter — `unit_auras` installs before
/// `color_mixin`, but neither *calls* the other until an addon does.
pub(super) fn color_object(lua: &Lua, r: f64, g: f64, b: f64, a: f64) -> mlua::Result<Table> {
    lua.globals()
        .get::<mlua::Function>("CreateColor")?
        .call((r, g, b, a))
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    #[test]
    fn create_color_round_trips_rgb_and_rgba() {
        let s = UiScript::new().unwrap();
        s.run("c = CreateColor(0.6, 0.6, 0.6, 1)").unwrap();
        assert_eq!(
            s.eval::<(f64, f64, f64)>("return c:GetRGB()").unwrap(),
            (0.6, 0.6, 0.6)
        );
        assert_eq!(
            s.eval::<(f64, f64, f64, f64)>("return c:GetRGBA()")
                .unwrap(),
            (0.6, 0.6, 0.6, 1.0)
        );
        // Three arguments means opaque, not transparent.
        s.run("d = CreateColor(.5, .2, .1)").unwrap();
        assert_eq!(
            s.eval::<f64>("local _,_,_,a = d:GetRGBA() return a")
                .unwrap(),
            1.0
        );
    }

    /// The escape must match 1.12's own `|cAARRGGBB` order, since pfUI mixes these strings with
    /// ones built by `C_ColorUtil`/FrameXML.
    #[test]
    fn hex_is_aarrggbb_and_the_markup_wraps_it() {
        let s = UiScript::new().unwrap();
        s.run("c = CreateColor(1, 0, 0, 1)").unwrap();
        assert_eq!(
            s.eval::<String>("return c:GenerateHexColor()").unwrap(),
            "ffff0000",
            "alpha first, then red — opaque pure red"
        );
        assert_eq!(
            s.eval::<String>("return c:GenerateHexColorMarkup()")
                .unwrap(),
            "|cffff0000"
        );
        assert_eq!(
            s.eval::<String>(r#"return c:WrapTextInColorCode("hi")"#)
                .unwrap(),
            "|cffff0000hi|r"
        );
    }

    #[test]
    fn pfui_uses_it_as_a_stored_object_with_a_colorstr_field() {
        // `pfUI.lua:100-101`'s exact shape.
        let s = UiScript::new().unwrap();
        s.run(
            "unknownColor = CreateColor(0.6, 0.6, 0.6, 1) \
             unknownColor.colorStr = unknownColor:GenerateHexColor()",
        )
        .unwrap();
        assert_eq!(
            s.eval::<String>("return unknownColor.colorStr").unwrap(),
            "ff999999"
        );
    }

    #[test]
    fn set_rgb_keeps_alpha_and_is_equal_to_compares_all_four() {
        let s = UiScript::new().unwrap();
        s.run("c = CreateColor(1, 1, 1, 0.5) c:SetRGB(0, 0, 0)")
            .unwrap();
        assert_eq!(
            s.eval::<f64>("local _,_,_,a = c:GetRGBA() return a")
                .unwrap(),
            0.5,
            "SetRGB must not silently reset alpha"
        );
        assert!(s
            .eval::<bool>("return CreateColor(1,0,0,1):IsEqualTo(CreateColor(1,0,0,1))")
            .unwrap());
        assert!(!s
            .eval::<bool>("return CreateColor(1,0,0,1):IsEqualTo(CreateColor(1,0,0,0.5))")
            .unwrap());
    }
}
