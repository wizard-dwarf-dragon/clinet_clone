//! ClassicAPI's `ClassColor` namespace. `C_ClassColor.GetClassColor` itself is Lua
//! (`lua/class.lua`): one colour object per class, shared by every caller, reading through to
//! FrameXML's own `RAID_CLASS_COLORS` row (`Fonts.xml`, off the player's patch chain) so this
//! crate carries no second copy of the nine colours that could drift from it. This file makes the
//! table that function lands in, and holds its tests.
//!
//! Before FrameXML loads (or in a bare VM) `RAID_CLASS_COLORS` is absent and the function answers
//! nil, which is also what an unknown class token answers.

use mlua::{Lua, Table};

pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    lua.create_table()
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    /// A bare VM has no FrameXML, so no `RAID_CLASS_COLORS`: every token answers nil rather than a
    /// fabricated colour.
    #[test]
    fn without_framexml_every_class_answers_nil() {
        let s = UiScript::new().unwrap();
        assert!(s
            .eval::<Option<mlua::Table>>(r#"return C_ClassColor.GetClassColor("WARRIOR")"#)
            .unwrap()
            .is_none());
    }

    #[test]
    fn a_published_row_is_read_through_with_its_mixin_formatters() {
        let s = UiScript::new().unwrap();
        // Stand in for FrameXML's own table, with the reference's real warrior tan.
        s.run("RAID_CLASS_COLORS = { WARRIOR = { r = 0.78, g = 0.61, b = 0.43 } }")
            .unwrap();

        let (r, g, b) = s
            .eval::<(f64, f64, f64)>(
                r#"local c = C_ClassColor.GetClassColor("WARRIOR") return c.r, c.g, c.b"#,
            )
            .unwrap();
        assert_eq!((r, g, b), (0.78, 0.61, 0.43));

        // The key is matched as `RAID_CLASS_COLORS` spells it, so another case is no class.
        assert!(s
            .eval::<bool>(
                r#"return C_ClassColor.GetClassColor("warrior") == nil
                      and C_ClassColor.GetClassColor("Warrior") == nil
                      and C_ClassColor.GetClassColor(1) == nil
                      and C_ClassColor.GetClassColor() == nil"#
            )
            .unwrap());

        assert_eq!(
            s.eval::<String>(
                r#"local c = C_ClassColor.GetClassColor("WARRIOR") return c:GenerateHexColor()"#
            )
            .unwrap(),
            "ffc79c6e",
            "0.78/0.61/0.43 as bytes, opaque"
        );
        assert_eq!(
            s.eval::<String>(
                r#"local c = C_ClassColor.GetClassColor("WARRIOR") return c:WrapTextInColorCode("Bob")"#
            )
            .unwrap(),
            "|cffc79c6eBob|r"
        );

        // A class with no row stays nil.
        assert!(s
            .eval::<bool>(r#"return C_ClassColor.GetClassColor("MAGE") == nil"#)
            .unwrap());
    }

    /// The whole reason this routes through `CreateColor`: the return has to be a real colour
    /// object, not a shell with two formatters bolted on. `:GetRGBA()` is the method the equivalent
    /// bug in `GetAuraDispelTypeColor` raised on.
    #[test]
    fn the_return_is_a_real_color_mixin_not_a_shell() {
        let s = UiScript::new().unwrap();
        s.run("RAID_CLASS_COLORS = { WARRIOR = { r = 0.78, g = 0.61, b = 0.43 } }")
            .unwrap();
        assert_eq!(
            s.eval::<(f64, f64, f64, f64)>(
                r#"return C_ClassColor.GetClassColor("WARRIOR"):GetRGBA()"#
            )
            .unwrap(),
            (0.78, 0.61, 0.43, 1.0),
            "FrameXML's rows carry no alpha; upstream's ColorMixin is opaque by default"
        );
        assert_eq!(
            s.eval::<String>(
                r#"return C_ClassColor.GetClassColor("WARRIOR"):GenerateHexColorMarkup()"#
            )
            .unwrap(),
            "|cffc79c6e"
        );
        // The methods live on the colour object: FrameXML's own row gains nothing.
        assert!(s
            .eval::<bool>(
                r#"local n = 0
                   for _ in pairs(RAID_CLASS_COLORS.WARRIOR) do n = n + 1 end
                   return n == 3"#
            )
            .unwrap());
    }

    /// Every caller gets the same object, and it follows a recolour of the class.
    #[test]
    fn one_shared_object_per_class_that_reads_the_live_row() {
        let s = UiScript::new().unwrap();
        s.run("RAID_CLASS_COLORS = { WARRIOR = { r = 0.78, g = 0.61, b = 0.43 } }")
            .unwrap();
        assert!(s
            .eval::<bool>(
                r#"local a = C_ClassColor.GetClassColor("WARRIOR")
                   local same = a == C_ClassColor.GetClassColor("WARRIOR")
                   RAID_CLASS_COLORS.WARRIOR.r = 0.5
                   return same and a.r == 0.5 and a:GetRGB() == 0.5"#
            )
            .unwrap());
        // A replaced row is a new colour, not the stale one.
        assert!(s
            .eval::<bool>(
                r#"RAID_CLASS_COLORS.WARRIOR = { r = 1, g = 0, b = 0 }
                   return C_ClassColor.GetClassColor("WARRIOR").g == 0"#
            )
            .unwrap());
    }
}
