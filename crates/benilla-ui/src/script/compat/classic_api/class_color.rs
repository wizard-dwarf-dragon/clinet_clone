//! ClassicAPI's `ClassColor` namespace (`C_ClassColor.GetClassColor`).
//!
//! The nine 1.12 class colours live in FrameXML's own `RAID_CLASS_COLORS` (`Fonts.xml`), loaded off
//! the player's patch chain, not in this crate — so this reads that table at call time rather than
//! carrying a second copy that could drift from it. Before FrameXML loads (or in a bare VM) the
//! table is absent and this answers nil, which is also what an unknown class token answers.
//!
//! The modern return is a `ColorMixin`, and that is what this answers — built through the real
//! `CreateColor` (`color_mixin.rs`), so the full method surface is there. An earlier version
//! returned a read-through table carrying two handwritten formatters, which was enough for the
//! `:WrapTextInColorCode(name)` calls pfUI makes but would have raised on `:GetRGBA()` — the exact
//! bug `C_UnitAuras.GetAuraDispelTypeColor` was caught with. Building a fresh object also settles
//! the original objection to a mixin here: mutating it cannot reach FrameXML's shared row, because
//! the `r`/`g`/`b` are copies.

use mlua::{Lua, Table, Value};

/// `RAID_CLASS_COLORS[token]` as a table, if FrameXML has published it and the token names a row.
/// The token is compared as given, uppercase, as every `UnitClass` second return and every
/// `RAID_CLASS_COLORS` key already is.
fn class_row(lua: &Lua, token: &str) -> Option<Table> {
    let colors: Table = lua.globals().get("RAID_CLASS_COLORS").ok()?;
    colors
        .get::<Option<Table>>(token.to_ascii_uppercase())
        .ok()?
}

pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    t.set(
        "GetClassColor",
        lua.create_function(|lua, token: Option<String>| {
            let Some(row) = token.as_deref().and_then(|c| class_row(lua, c)) else {
                return Ok(Value::Nil);
            };
            let ch = |k: &str| row.get::<f64>(k).unwrap_or(0.0);
            // A fresh `ColorMixin`, so the whole object is real rather than a shell carrying two
            // handwritten formatters — and so mutating it cannot reach FrameXML's shared row, which
            // is what made a read-through table the wrong answer in the first place.
            let out = super::color_mixin::color_object(
                lua,
                ch("r"),
                ch("g"),
                ch("b"),
                // FrameXML's rows carry no `a`; upstream's ColorMixin is always opaque by default.
                row.get::<Option<f64>>("a").ok().flatten().unwrap_or(1.0),
            )?;
            Ok(Value::Table(out))
        })?,
    )?;
    Ok(t)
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

        // The token folds case, as `RAID_CLASS_COLORS` keys and `UnitClass` tokens are uppercase.
        assert!(s
            .eval::<bool>(r#"return C_ClassColor.GetClassColor("warrior") ~= nil"#)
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
        // Copies, not a view: mutating the object must not reach FrameXML's shared row.
        assert_eq!(
            s.eval::<f64>(
                r#"C_ClassColor.GetClassColor("WARRIOR"):SetRGB(0, 0, 0)
                   return RAID_CLASS_COLORS.WARRIOR.r"#
            )
            .unwrap(),
            0.78
        );
    }
}
