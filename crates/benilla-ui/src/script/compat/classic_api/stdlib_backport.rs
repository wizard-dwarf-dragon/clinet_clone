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
//! ## Scope: what `ClassicAPI.dll` backports
//!
//! The first members came back on corpus evidence (`select` 12 call sites, `string.match` 7,
//! `string.gmatch` 5, `math.fmod` 2, `math.modf`, `string.reverse` and `math.huge` one each, the
//! last a file-scope `-math.huge` that stopped `Cinematic/Core.lua` dead). The bar is now the
//! DLL's own surface rather than the installed addons: an addon written against ClassicAPI may
//! use any of it, and the client says ClassicAPI is loaded. So the rest of the DLL's stdlib half
//! is here too — `table.maxn`, the hyperbolics, `newproxy`, the whole `coroutine` library, the
//! bare `strmatch`/`gmatch`/`strrev`, and `collectgarbage`'s 5.1 string options.
//!
//! `table.maxn` scans keys and reads no remembered size, so it does not touch `lua50.rs`'s
//! `n`-based table library.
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
    ("table", "maxn"),
    ("math", "cosh"),
    ("math", "sinh"),
    ("math", "tanh"),
    ("_G", "newproxy"),
    // The library table itself: create, resume, running, status, wrap and yield.
    ("_G", "coroutine"),
];

/// The bare spellings ClassicAPI adds beside the library members, and `collectgarbage`'s 5.1
/// string options over the 5.0 collector `lua50.rs` installs: `"count"` is `gcinfo()`'s first
/// value, `"collect"` a full cycle answering 0, `"step"` answers true (a 5.0 cycle is never
/// partial, so `repeat until collectgarbage("step")` ends), and the four tuning words are
/// accepted and answer 0. Anything else is the stock call, so a number, a numeric string and the
/// stock raise all stay as they were.
const BARE_AND_GC: &str = r#"
    strmatch, gmatch, strrev = string.match, string.gmatch, string.reverse

    local stock, gcinfo, type = collectgarbage, gcinfo, type
    local accepted = { stop = true, restart = true, setpause = true, setstepmul = true }
    function collectgarbage(opt, arg)
        if type(opt) == "string" then
            if opt == "count" then return (gcinfo()) end
            if opt == "collect" then stock(0) return 0 end
            if opt == "step" then return true end
            if accepted[opt] then return 0 end
        end
        if opt == nil then return stock() end
        return stock(opt)
    end
"#;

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
    lua.load(BARE_AND_GC)
        .set_name("=[benilla classicapi stdlib]")
        .exec()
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

    /// The rest of the DLL's stdlib half: present, and behaving as Lua 5.1's.
    #[test]
    fn the_whole_backported_stdlib_answers() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<i64>(r#"return table.maxn({ [1] = "x", [9] = "y" })"#)
                .unwrap(),
            9
        );
        assert_eq!(s.eval::<i64>("return table.maxn({ a = 1 })").unwrap(), 0);
        assert!(s
            .eval::<bool>("return math.cosh(0) == 1 and math.sinh(0) == 0 and math.tanh(0) == 0")
            .unwrap());
        assert!(s
            .eval::<bool>(
                "return strmatch == string.match and gmatch == string.gmatch \
                 and strrev == string.reverse and strrev('abc') == 'cba'"
            )
            .unwrap());
        assert_eq!(
            s.eval::<String>(
                "local p = newproxy(true) getmetatable(p).__index = function() return 'm' end \
                 return type(p) .. p.x .. type(newproxy(p))"
            )
            .unwrap(),
            "userdatamuserdata"
        );
    }

    #[test]
    fn coroutines_run_yield_and_report_their_status() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<String>(
                r#"
                local out = {}
                local co = coroutine.create(function(a)
                    table.insert(out, a)
                    local b = coroutine.yield(a + 1)
                    table.insert(out, b)
                    table.insert(out, tostring(coroutine.running() ~= nil))
                    return "done"
                end)
                local _, y = coroutine.resume(co, 1)
                table.insert(out, y)
                table.insert(out, coroutine.status(co))
                local _, r = coroutine.resume(co, 7)
                table.insert(out, r)
                table.insert(out, coroutine.status(co))
                table.insert(out, tostring(coroutine.running()))
                local gen = coroutine.wrap(function() coroutine.yield("w") end)
                table.insert(out, gen())
                return table.concat(out, ",")
                "#
            )
            .unwrap(),
            "1,2,suspended,7,true,done,dead,nil,w"
        );
    }

    /// The load's instruction budget is a count hook; a loop that never ends inside a coroutine
    /// has to trip it like one outside.
    #[test]
    fn a_runaway_loop_inside_a_coroutine_still_trips_the_budget() {
        let s = UiScript::new().unwrap();
        s.set_instruction_budget(200_000);
        let (ok, msg) = s
            .eval::<(bool, String)>(
                "local co = coroutine.create(function() while true do end end) \
                 local ok, e = coroutine.resume(co) return ok, tostring(e)",
            )
            .unwrap_or_else(|e| (false, e.to_string()));
        assert!(!ok, "the loop must not run to completion");
        assert!(msg.contains("instruction budget"), "{msg}");
    }

    #[test]
    fn collectgarbage_takes_the_5_1_words_and_keeps_the_stock_number_form() {
        let s = UiScript::new().unwrap();
        // Whole kilobytes, as `gcinfo` reads them. The two reads are allowed one kilobyte apart:
        // the second call itself allocates, and the heap can cross a boundary between them.
        assert!(s
            .eval::<bool>(
                r#"local count = collectgarbage("count")
                   local info = gcinfo()
                   return count == math.floor(count) and math.abs(count - info) <= 1"#
            )
            .unwrap());
        assert_eq!(
            s.eval::<i64>(r#"return collectgarbage("collect")"#)
                .unwrap(),
            0
        );
        assert!(s.eval::<bool>(r#"return collectgarbage("step")"#).unwrap());
        for word in ["stop", "restart", "setpause", "setstepmul"] {
            assert_eq!(
                s.eval::<i64>(&format!(r#"return collectgarbage("{word}", 100)"#))
                    .unwrap(),
                0
            );
        }
        assert_eq!(s.arity("collectgarbage()").unwrap(), 0);
        assert_eq!(s.arity("collectgarbage(0)").unwrap(), 0);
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
