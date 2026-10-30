//! **A deliberate fidelity deviation, resolving the open question in this directory's `mod.rs`.**
//!
//! `script/lua50.rs` removes the string type's metatable, faithfully: 1.12's Lua 5.0 has none
//! (`luaT_gettmbyobj 0x6f7bd0` finds metamethods only on tables and userdata), so `("x"):upper()`
//! raises there. ClassicAPI backports the 5.1 convention, and real addons written against it use
//! method-call syntax on strings freely — pfUI's media-path resolver is `value:find("img:")`
//! (`pfUI.lua:73`), which is the first thing that runs when any texture path is looked up.
//!
//! So this restores **only the metatable**, i.e. only `str:method()` as sugar for
//! `string.method(str)`. It deliberately does **not** un-nil anything `lua50.rs` removed:
//! `string.gmatch`, `string.match` and `string.reverse` stay absent, so an addon's
//! `string.gmatch or string.gfind` era-detection still takes 1.12's branch — the exact test
//! `lua50.rs`'s comment exists to protect. `("x"):gmatch()` remains an error, because `gmatch`
//! itself is still nil; the sugar cannot conjure a function that is not there.
//!
//! Why this is acceptable here and was not before: this build sets `CLASSIC_API_VERSION`
//! (`mod.rs`), so it already tells every addon ClassicAPI is present — and ClassicAPI's own
//! surface includes this. Claiming ClassicAPI while refusing its most basic convention would be
//! the inconsistent position. A build that wanted strict 1.12 would drop the version global and
//! this module together.
//!
//! A test in `script/tests/stdlib.rs` pins the narrowness: the sugar works, the removed members
//! stay removed.

use mlua::Lua;

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    // `{ __index = string }` is exactly what 5.1's `luaopen_string` installs: a lookup of
    // `str:foo` falls through to the `string` table, so the sugar exposes precisely the functions
    // that table already has — no more.
    let meta = lua.create_table()?;
    meta.set("__index", lua.globals().get::<mlua::Table>("string")?)?;
    lua.set_type_metatable::<mlua::String>(Some(meta));
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    #[test]
    fn method_syntax_works_for_functions_the_string_table_has() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<String>(r#"return ("abc"):upper()"#).unwrap(),
            "ABC"
        );
        // pfUI's own line (`pfUI.lua:73`), the one that made this necessary.
        assert_eq!(
            s.eval::<i64>(r#"local v = "img:logo" return v:find("img:")"#)
                .unwrap(),
            1
        );
        assert_eq!(
            s.eval::<String>(r#"return ("a-b"):gsub("-", "+")"#)
                .unwrap(),
            "a+b"
        );
    }

    /// The narrowness is the whole point: the sugar grants method syntax over whatever the `string`
    /// table *has*, and must not conjure what is not there.
    ///
    /// `gmatch` and `match` used to be on this list; `stdlib_backport.rs` restores them now, by a
    /// recorded maintainer decision. `reverse` is the member that decision deliberately left out
    /// The sugar **forwards** to the `string` table; it does not invent members.
    ///
    /// The probe used to be `string.reverse`, a real 5.1 addition nothing restored — until
    /// SoftSpoken arrived and `stdlib_backport.rs` restored it. All three of 5.1's string
    /// additions over 5.0 (`match`, `gmatch`, `reverse`) are now handed back, so the property
    /// has to be proved against a name no Lua ever had: if the metatable were synthesising
    /// methods rather than indexing the table, this would answer a function.
    #[test]
    fn the_sugar_does_not_resurrect_a_member_the_string_table_lacks() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<String>("return type(string.neverWasAMember)")
                .unwrap(),
            "nil",
            "the premise: the table does not have it"
        );
        assert!(
            s.eval::<bool>(r#"return ("x").neverWasAMember == nil"#)
                .unwrap(),
            "and neither does the sugar — `__index` is the `string` table itself"
        );
        // …while a member the table *does* have reaches through it.
        assert_eq!(
            s.eval::<String>(r#"return ("abc"):upper()"#).unwrap(),
            "ABC"
        );
    }
}
