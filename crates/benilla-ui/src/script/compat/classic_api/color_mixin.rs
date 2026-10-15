//! `ColorMixin` and `CreateColor`: modern WoW's colour object. 1.12 passes colours as loose
//! `r, g, b` numbers, so none of this exists there — but it is pervasive in modern-style addon
//! code, and pfUI stores `CreateColor(...)` objects for its class colours and totem slots and then
//! calls methods on them (`pfUI.lua:100-108`, `modules/totems.lua`, `api/api.lua:262`).
//!
//! Scope is the five methods the installed addons actually call (`GetRGB`, `GetRGBA`,
//! `GenerateHexColor`, `GenerateHexColorMarkup`, `WrapTextInColorCode`), plus the setters and an
//! equality test that make the object coherent rather than a read-only shell. Upstream's mixin is
//! larger (`SetRGBA` variants keyed off other objects, `IsEqualTo` on alpha, blending helpers);
//! what is not here is listed in `docs/ADDON_COMPAT.md`.
//!
//! The hex order is `AARRGGBB`, matching 1.12's own `|c` escape and
//! `C_ColorUtil.GenerateTextColorCode` (`color_util.rs`) — so a string from either side is
//! interchangeable, which matters because pfUI mixes both.

use mlua::{Lua, Table};

/// Lua 5.0 (`script/lua50.rs`): `%02x` through `string.format`, and `math.floor` for the byte
/// conversion since there is no integer division.
const COLOR_MIXIN: &str = r#"
ColorMixin = {}

local function byte(v)
    if not v then return 255 end
    local n = math.floor(v * 255 + 0.5)
    if n < 0 then n = 0 elseif n > 255 then n = 255 end
    return n
end

function ColorMixin:OnLoad(r, g, b, a)
    self:SetRGBA(r, g, b, a)
end

function ColorMixin:SetRGBA(r, g, b, a)
    self.r = r
    self.g = g
    self.b = b
    -- Alpha defaults to opaque, as upstream's does: a colour made with three arguments is not
    -- transparent, it simply has no alpha opinion.
    self.a = a or 1
end

function ColorMixin:SetRGB(r, g, b)
    self:SetRGBA(r, g, b, self.a)
end

function ColorMixin:GetRGB()
    return self.r, self.g, self.b
end

function ColorMixin:GetRGBA()
    return self.r, self.g, self.b, self.a
end

-- `AARRGGBB`, the order 1.12's own `|c` escape uses.
function ColorMixin:GenerateHexColor()
    return string.format("%02x%02x%02x%02x", byte(self.a), byte(self.r), byte(self.g), byte(self.b))
end

function ColorMixin:GenerateHexColorMarkup()
    return "|c" .. self:GenerateHexColor()
end

function ColorMixin:WrapTextInColorCode(text)
    return self:GenerateHexColorMarkup() .. tostring(text) .. "|r"
end

function ColorMixin:IsEqualTo(other)
    if not other then return false end
    return self.r == other.r and self.g == other.g and self.b == other.b and self.a == other.a
end

function CreateColor(r, g, b, a)
    local c = Mixin({}, ColorMixin)
    c:OnLoad(r, g, b, a)
    return c
end
"#;

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.load(COLOR_MIXIN).set_name("benilla:ColorMixin").exec()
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
