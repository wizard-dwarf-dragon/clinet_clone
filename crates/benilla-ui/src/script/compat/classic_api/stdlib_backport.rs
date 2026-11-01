//! **The resolution of this directory's standing open question**, decided by the maintainer: the
//! Lua 5.1 stdlib members ClassicAPI backports are restored here.
//!
//! `script/lua50.rs` removes the 5.1 members 1.12's Lua 5.0 lacks, faithfully and for a stated
//! reason — an addon's own era test (`string.gmatch or string.gfind`) should take the branch 1.12
//! gives it. `lua_ext.rs` and `string_methods.rs` both record that restoring any of them was
//! deliberately left as a maintainer call, because it is always-on and affects every addon in the
//! corpus, not just the ones that asked for ClassicAPI.
//!
//! That call has now been made, on evidence from a real play session: pfUI calls `string.match` in
//! `modules/marktracking.lua:300` to parse a raid-target token out of an event argument, and
//! `select` in `modules/totems.lua`. Those are not exotic paths — they raised eight times in one
//! session. On a real OctoWoW install they work, because ClassicAPI is loaded and backports them.
//! This build already sets `CLASSIC_API_VERSION`, so it already tells every addon ClassicAPI is
//! present; claiming that and then withholding the stdlib half would be the inconsistent position.
//! It is the same judgement `string_methods.rs` made for the string metatable, now applied to the
//! members themselves.
//!
//! ## Scope: measured, not wholesale
//!
//! Only what the installed addons actually call, counted across the whole corpus:
//!
//! | member | call sites |
//! |---|---|
//! | `select` | 12 |
//! | `string.match` | 7 |
//! | `string.gmatch` | 5 |
//! | `math.fmod` | 2 |
//! | `math.modf` | 1 |
//! | `string.reverse` | 1 |
//! | `math.huge` | 1 |
//!
//! `string.reverse` joined the list when SoftSpoken was installed — it is a ClassicAPI-dependent
//! addon, so it writes 5.1 and its one `string.reverse` site is a load-time call. `math.huge`
//! joined it when the two Addon_Ports addons were measured: `Cinematic/Core.lua:1103` is
//! `local lastMovingOff = -math.huge` at **file scope**, so the nil stopped the addon's main file
//! dead ("attempt to perform arithmetic on field `?`") and nothing after it ran. One site is the
//! bar this table sets, and a load-time one at that.
//!
//! Deliberately **not** restored, because nothing calls them: `strrev`,
//! `table.maxn`, the hyperbolics, and `coroutine`. Each stays nil, so the surface
//! grows by six names rather than by a whole library — and `table.maxn` in particular would
//! fight `lua50.rs`'s `n`-based table library, which is 5.0 semantics this client genuinely needs.
//!
//! ## What this costs, stated plainly
//!
//! An addon that writes `if string.gmatch then` to detect a modern client now takes the modern
//! branch. That is the exact trade `lua50.rs`'s comment warns about, and it is accepted: on this
//! server, with ClassicAPI loaded, the modern branch *is* the correct answer. A build wanting
//! strict 1.12 drops `compat/` — this module and the version globals go together.
//!
//! The restored functions are the **originals**, handed back from the registry where `lua50.rs`
//! stashed them before nil-ing (`lua50::REG_LUA51_PREFIX`). Nothing is reimplemented, so
//! `string.match`'s pattern engine is the real one rather than a second, subtly different copy.

use mlua::{Lua, Table, Value};

use crate::script::lua50::REG_LUA51_PREFIX;

/// `(library, member)` pairs to hand back. `"_G"` means a bare global.
const RESTORED: &[(&str, &str)] = &[
    ("_G", "select"),
    ("string", "match"),
    ("string", "gmatch"),
    ("math", "fmod"),
    ("math", "modf"),
    ("string", "reverse"),
    // Not a function: the stash is over `Value`, so a number restores the same way. The real
    // `ClassicAPI.dll` carries `huge` in its own stdlib name table beside `fmod`, `modf`,
    // `gmatch`, `match`, `select`, `maxn`, `cosh` and `reverse` (its string pool, the evidence
    // class `benilla-dll-contract-from-strings` names), so this is what the client it claims to
    // be actually has.
    ("math", "huge"),
];

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    for (lib, name) in RESTORED {
        // Absent from the registry means mlua itself did not have it; nothing to restore, and a
        // silent skip is right — this is a *restore* pass, not a polyfill.
        let Ok(f) = lua.named_registry_value::<Value>(&format!("{REG_LUA51_PREFIX}{lib}.{name}"))
        else {
            continue;
        };
        if matches!(f, Value::Nil) {
            continue;
        }
        if *lib == "_G" {
            g.set(*name, f)?;
        } else {
            g.get::<Table>(*lib)?.set(*name, f)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    /// pfUI's own line (`modules/marktracking.lua:300`), the one that raised eight times.
    #[test]
    fn string_match_parses_the_raid_target_token_pfui_reads() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<i64>(r#"return tonumber(string.match("mark3", "^mark(%d)"))"#)
                .unwrap(),
            3
        );
        assert_eq!(
            s.eval::<Option<String>>(r#"return string.match("target", "^mark(%d)")"#)
                .unwrap(),
            None,
            "a non-match is nil, so the caller's `and tonumber(...)` guard still works"
        );
    }

    /// `select` with both an index and `'#'`, the two forms addons use.
    #[test]
    fn select_counts_and_indexes_an_argument_list() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<i64>("return select('#', 'a', 'b', 'c')").unwrap(),
            3
        );
        assert_eq!(
            s.eval::<String>("return select(2, 'a', 'b', 'c')").unwrap(),
            "b"
        );
        // pfUI's shape: pick the 7th return of a call that answers fewer than that.
        assert_eq!(
            s.eval::<Option<String>>(
                "local function none() end return select('#', none()) == 0 and 'empty' or nil"
            )
            .unwrap()
            .as_deref(),
            Some("empty")
        );
    }

    #[test]
    fn gmatch_iterates_and_the_math_pair_answers() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<String>(
                r#"local out = "" for w in string.gmatch("a,b,c", "[^,]+") do out = out .. w end return out"#
            )
            .unwrap(),
            "abc"
        );
        assert_eq!(s.eval::<f64>("return math.fmod(7, 3)").unwrap(), 1.0);
        // `math.huge` is a number, not a function: the one site that needed it is file-scope
        // arithmetic (`Cinematic/Core.lua:1103`, `-math.huge`), so negating it is the test.
        assert!(s
            .eval::<bool>("return -math.huge < -1e308 and math.huge > 1e308")
            .unwrap());
        assert_eq!(
            s.eval::<(f64, f64)>("return math.modf(3.25)").unwrap(),
            (3.0, 0.25)
        );
    }

    /// The narrowness is the point: six names, not a whole library. `table.maxn` especially must
    /// stay gone — it fights `lua50.rs`'s `n`-based table library, which is 5.0 semantics this
    /// client relies on.
    #[test]
    fn nothing_beyond_the_measured_members_comes_back() {
        let s = UiScript::new().unwrap();
        for expr in ["strrev", "table.maxn", "math.cosh", "coroutine"] {
            assert_eq!(
                s.eval::<String>(&format!("return type({expr})")).unwrap(),
                "nil",
                "{expr} is not called by any installed addon and must stay absent"
            );
        }
    }

    /// The restored members must be the **real** 5.1 functions, not a reimplementation — a second
    /// pattern engine would differ in exactly the corner cases addons parse their own data with.
    #[test]
    fn match_is_the_genuine_pattern_engine_not_a_lookalike() {
        let s = UiScript::new().unwrap();
        // Captures, anchors, character classes, `%d+` greediness and position captures all behave
        // as the real engine does; a hand-rolled version typically gets at least one of these wrong.
        assert_eq!(
            s.eval::<(String, String)>(r#"return string.match("key=value", "(%w+)=(%w+)")"#)
                .unwrap(),
            ("key".into(), "value".into())
        );
        assert_eq!(
            s.eval::<i64>(r#"return string.match("abc123", "()%d")"#)
                .unwrap(),
            4,
            "a position capture, which only the real engine produces"
        );
        assert_eq!(
            s.eval::<String>(r#"return string.match("  padded  ", "^%s*(.-)%s*$")"#)
                .unwrap(),
            "padded",
            "the non-greedy `-` quantifier"
        );
    }
}
