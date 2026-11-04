//! `strtrim` and `string.trim`, which 1.12 has and this client deliberately did not.
//!
//! `script/stdlib.rs` lists `strtrim` under "NOT here", with the reason: 1.12 has no such global,
//! no modified-1.12 UI ships a caller, and "an addon reaching for one of these is reaching for a
//! later client's API, and it should find what it would find there: nothing." That reasoning is
//! about the **1.12** surface and it still holds there, which is why this is in `compat/` instead
//! — on the client those addons are written for, the name is present.
//!
//! The evidence is a live defect rather than a survey. OpenMapClassic's `Map/Pins.lua:57` is
//! `text = strtrim(text)` on the path that stores a dropped map pin, so with the global nil
//! *every pin drop raised and no pin was ever saved* — grom, 2026-11-04: *"still can't drop a pin
//! like intended."* The rest of the corpus, bare calls only (a library that defines its own under
//! its namespace does not count):
//!
//! | caller | sites |
//! |---|---|
//! | `OpenMapClassic/Libs/AceConfig-3.0/AceConfigCmd-3.0` | 5, via `string.trim` |
//! | `OpenMapClassic/Map/Pins.lua`, `Map/Paint.lua` | 2 |
//! | `pfUI/api/ui-widgets.lua:1472` | 1, every keystroke in a search box |
//!
//! Both spellings, because `AceConfigCmd-3.0.lua:31` takes the member (`local … strtrim =
//! string.trim`) while everything else calls the global. The member also gives `("x"):trim()` for
//! free through [`super::string_methods`]'s metatable, which is how Ace3 reaches it in later
//! versions.
//!
//! The two-argument form is Blizzard's: `strtrim(s, chars)` strips any character of `chars` from
//! both ends, and with no `chars` it strips whitespace. `script/stdlib.rs`'s own TurtleWoW `trim`
//! is the one-argument shape and is left exactly as it is — this does not touch it.

use mlua::Lua;

/// Written in Lua rather than Rust so the pattern engine is the client's own: a Rust
/// `trim_matches` would be a second, subtly different implementation of the same thing, and
/// `%s` here must mean what every other pattern in the VM means by it.
const STRING_TRIM: &str = r#"
function strtrim(s, chars)
    if s == nil then return nil end
    s = tostring(s)
    if chars == nil or chars == "" then
        -- The shape every corpus caller writes by hand when it defines its own.
        return (gsub(s, "^%s*(.-)%s*$", "%1"))
    end
    -- A character class built from the argument, with every non-alphanumeric escaped so a
    -- trimmed "]" or "%" is a character and not pattern syntax.
    local set = "[" .. gsub(chars, "(%W)", "%%%1") .. "]"
    s = gsub(s, "^" .. set .. "*", "")
    return (gsub(s, set .. "*$", ""))
end

-- The member form, which is the same function: `strtrim(s)` already takes the string first, so
-- `("x "):trim()` and `string.trim("x ")` and `strtrim("x ")` are one call.
string.trim = strtrim
"#;

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.load(STRING_TRIM)
        .set_name("classic_api/string_trim")
        .exec()
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    /// OpenMapClassic's own line, the one that ate every dropped pin.
    #[test]
    fn strtrim_strips_whitespace_from_both_ends() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<String>(r#"return strtrim("  a pin note  ")"#)
                .unwrap(),
            "a pin note"
        );
        assert_eq!(s.eval::<String>(r#"return strtrim("")"#).unwrap(), "");
        assert_eq!(s.eval::<String>(r#"return strtrim("   ")"#).unwrap(), "");
        // Inner whitespace is not touched, which is what makes it a trim and not a squeeze.
        assert_eq!(
            s.eval::<String>(r#"return strtrim(" a  b ")"#).unwrap(),
            "a  b"
        );
    }

    /// The `chars` form, and that a pattern character in it is a character.
    #[test]
    fn the_second_argument_names_the_characters_to_strip() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<String>(r#"return strtrim("xxhelloxx", "x")"#)
                .unwrap(),
            "hello"
        );
        assert_eq!(
            s.eval::<String>(r#"return strtrim("%%hi%%", "%")"#)
                .unwrap(),
            "hi"
        );
        assert_eq!(
            s.eval::<String>(r#"return strtrim("]]hi]]", "]")"#)
                .unwrap(),
            "hi"
        );
    }

    /// Both spellings are the one function, which is what `AceConfigCmd-3.0.lua:31` needs when it
    /// binds `local strtrim = string.trim` and then calls it with the string first.
    #[test]
    fn the_global_the_member_and_the_method_are_one_call() {
        let s = UiScript::new().unwrap();
        assert!(s.eval::<bool>("return string.trim == strtrim").unwrap());
        assert_eq!(s.eval::<String>(r#"return ("  m  "):trim()"#).unwrap(), "m");
    }
}
