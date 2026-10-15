//! ClassicAPI's `Lua` namespace, the additive half only.
//!
//! **Deliberately partial.** `script/lua50.rs` nils out the Lua 5.1 stdlib members 1.12's 5.0 lacks
//! (`select`, `coroutine`, `string.reverse`/`match`/`gmatch`, `table.maxn`, …) so a vanilla addon's
//! own `string.gmatch or string.gfind` feature test takes 1.12's real branch. Restoring any of them
//! here would be always-on and would break that test for every addon that never asked for
//! ClassicAPI — a 1.12-fidelity question for the whole corpus, not a ClassicAPI one, so it stays
//! the maintainer's call (`compat/classic_api/mod.rs`'s header, `docs/ADDON_COMPAT.md`).
//!
//! What is here is only what adds a name 1.12 has in neither library nor global, so nothing is
//! un-nilled and no feature test changes answer: `table.count`, `Mixin`, `CreateFromMixins`,
//! `strreplace`. (`strsplit`/`strjoin`/`trim`/`wipe` already exist as benilla globals for unrelated
//! TurtleWoW-FrameXML reasons — see `reference_surface.rs`'s exception list — so they are not
//! re-registered here.)
//!
//! `strrev` is **deliberately absent**, though ClassicAPI provides it: `tests/stdlib.rs`'s
//! `the_rest_of_the_bare_globals` pins it nil alongside `strmatch`/`gmatch`, for the same reason
//! `lua50.rs` nils the stdlib — a later-client name that answers here misleads an addon
//! feature-detecting the era. Adding it is the same maintainer call as the stdlib restore, not a
//! separate one.

use mlua::{Lua, Table, Value, Variadic};

/// Copy every key of each mixin onto `object`, in argument order, last writer winning — what
/// modern-style addon code composes objects with.
fn apply_mixins(object: &Table, mixins: Variadic<Value>) -> mlua::Result<()> {
    for m in mixins.iter() {
        if let Value::Table(m) = m {
            for pair in m.clone().pairs::<Value, Value>() {
                let (k, v) = pair?;
                object.set(k, v)?;
            }
        }
    }
    Ok(())
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    // `table.wipe` — the modern spelling of the bare `wipe` `script/stdlib.rs` already defines.
    //
    // Aliased, not reimplemented: it is literally the same function value, so the two names cannot
    // drift. That matters more than it looks, because `wipe`'s body is not a `pairs` clear — it
    // walks `tremove` down from `getn` to reset Lua 5.0's *remembered table size*, which a naive
    // copy would get wrong and a refilled list would then read holes out of. One body, two names.
    //
    // pfUI's nameplate module calls `table.wipe(plate.cache)` (`modules/nameplates.lua:1023`) on
    // every plate refresh: with the bare name only, that raised **2,859 times in one session** and
    // took the plate styling down with it — the module was running, it just could not finish.
    {
        let g = lua.globals();
        let wipe: mlua::Value = g.get("wipe")?;
        if !matches!(wipe, mlua::Value::Nil) {
            g.get::<mlua::Table>("table")?.set("wipe", wipe)?;
        }
    }

    // `tInvert(t)` → a new table mapping each value back to its key. A Blizzard utility 1.12 has
    // no counterpart for; pfUI inverts `LOCALIZED_CLASS_NAMES_MALE` to go from a localized class
    // name back to its token (`pfUI.lua:227`, reached by every `GetEnvironment` call).
    lua.globals().set(
        "tInvert",
        lua.create_function(|lua, t: Option<mlua::Table>| {
            let out = lua.create_table()?;
            if let Some(t) = t {
                for pair in t.pairs::<mlua::Value, mlua::Value>() {
                    let (k, v) = pair?;
                    out.set(v, k)?;
                }
            }
            Ok(out)
        })?,
    )?;

    let g = lua.globals();

    // `table.count(t)`: every entry, not just the array part — 1.12's `getn`/`#` answer the array
    // length, which is a different question and already available.
    let table_lib: Table = g.get("table")?;
    table_lib.set(
        "count",
        lua.create_function(|_, t: Table| {
            let mut n = 0i64;
            for pair in t.pairs::<Value, Value>() {
                pair?;
                n += 1;
            }
            Ok(n)
        })?,
    )?;

    // `Mixin(object, ...)` → the same object, so `local o = Mixin({}, A, B)` reads naturally.
    g.set(
        "Mixin",
        lua.create_function(|_, (object, mixins): (Table, Variadic<Value>)| {
            apply_mixins(&object, mixins)?;
            Ok(object)
        })?,
    )?;
    // `CreateFromMixins(...)` → a fresh table with the same application order.
    g.set(
        "CreateFromMixins",
        lua.create_function(|lua, mixins: Variadic<Value>| {
            let out = lua.create_table()?;
            apply_mixins(&out, mixins)?;
            Ok(out)
        })?,
    )?;

    // `CreateAndInitFromMixin(mixin, ...)` → `CreateFromMixins(mixin)` with `:Init(...)` run on
    // it, the one-liner modern addon code constructs a mixin instance with. Written as a chunk
    // over the two names above rather than as a closure, because the variadic has to reach `Init`
    // untouched and benilla-ui holds no persistent Lua `Function` handles.
    //
    // `unpack(arg)`, and **not** the modern `o:Init(...)`: this VM deletes `...`-as-a-value on
    // purpose, because the 1.12 client's own parser has no vararg arm in `simpleexp` (byte-read at
    // `0x6fd240`; the trail is in `third_party/lua-src`'s `lparser.c`) and raises "unexpected
    // symbol near `...'". The same hunk restores 5.0's implicit `arg` table, which the shipped
    // FrameXML reads. So `arg` is the only way to forward a variadic here, and the modern spelling
    // is a syntax error that takes the whole chunk — which is how this line got written twice.
    //
    // pfUI's icon picker is the installed caller: `CreateAndInitFromMixin(IconDataProviderMixin,
    // extraType)` (`api/ui-widgets.lua:1288`), and the addon harness ranked this name among its
    // missing globals.
    lua.load(
        "function CreateAndInitFromMixin(mixin, ...)              local o = CreateFromMixins(mixin)              o:Init(unpack(arg))              return o          end",
    )
    .set_name("benilla:CreateAndInitFromMixin")
    .exec()?;

    // `strreplace(s, find, replace)`: a plain substring replace, every occurrence. Not a pattern
    // replace — `gsub` is 1.12's own for that, and this one's `find` is taken literally, so a
    // caller passing `%.` or `(` gets those characters rather than a pattern.
    g.set(
        "strreplace",
        lua.create_function(|_, (s, find, replace): (String, String, String)| {
            // An empty needle would loop forever in `replace`'s own semantics; answer unchanged.
            Ok(if find.is_empty() {
                s
            } else {
                s.replace(&find, &replace)
            })
        })?,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    #[test]
    fn table_count_counts_every_entry_not_just_the_array_part() {
        let s = UiScript::new().unwrap();
        assert_eq!(s.eval::<i64>("return table.count({})").unwrap(), 0);
        assert_eq!(s.eval::<i64>("return table.count({ 1, 2, 3 })").unwrap(), 3);
        assert_eq!(
            s.eval::<i64>("return table.count({ a = 1, b = 2, 7 })")
                .unwrap(),
            3,
            "hash entries count too, which is the whole point over `getn`"
        );
    }

    #[test]
    fn mixin_applies_in_order_and_returns_the_same_object() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<i64>(
                "local o = {} \
                 local same = Mixin(o, { x = 1 }, { y = 2, x = 9 }) \
                 return (same == o and 1 or 0) + o.x + o.y",
            )
            .unwrap(),
            12,
            "same table back (1), last writer wins on x (9), y applied (2)"
        );
    }

    #[test]
    fn create_from_mixins_makes_a_new_table() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<i64>(
                "local a = { x = 5 } \
                 local o = CreateFromMixins(a) \
                 o.x = 6 \
                 return a.x",
            )
            .unwrap(),
            5,
            "the source is untouched, so it was a copy and not the same table"
        );
        // Methods ride along, which is what addon code composes for.
        assert_eq!(
            s.eval::<i64>(
                "local M = { Get = function(self) return self.v end } \
                 local o = CreateFromMixins(M) \
                 o.v = 42 \
                 return o:Get()",
            )
            .unwrap(),
            42
        );
    }

    #[test]
    fn strreplace_is_literal() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<String>(r#"return strreplace("a.b.c", ".", "-")"#)
                .unwrap(),
            "a-b-c",
            "the needle is literal, not a pattern (`.` would match everything as one)"
        );
        assert_eq!(
            s.eval::<String>(r#"return strreplace("abc", "", "x")"#)
                .unwrap(),
            "abc",
            "an empty needle changes nothing rather than looping"
        );
    }

    /// The nil-ing in `lua50.rs` is load-bearing for the rest of the corpus: this file must not
    /// have quietly restored any of it.
    #[test]
    fn the_lua50_dialect_is_still_intact() {
        let s = UiScript::new().unwrap();
        // `select` and `string.gmatch` are no longer on this list: they are restored by
        // `stdlib_backport.rs`, the maintainer decision this file's header defers to. What remains
        // is everything that decision deliberately left alone — the members no installed addon
        // calls, so the surface grew by five names rather than by a whole library.
        for expr in [
            "coroutine",
            "string.reverse",
            "table.maxn",
            // ClassicAPI provides this one, but nothing calls it; `tests/stdlib.rs` pins it too.
            "strrev",
        ] {
            assert!(
                s.eval::<bool>(&format!("return {expr} == nil")).unwrap(),
                "{expr} must stay nil — see this file's header"
            );
        }
    }

    /// pfUI's own call (`modules/nameplates.lua:1023`), which raised 2,859 times in one session and
    /// stopped the nameplate module mid-refresh. Identity is asserted, not just presence: the two
    /// names must be the **same function**, because `wipe`'s body resets Lua 5.0's remembered table
    /// size via a `tremove` walk, and a second copy that merely cleared keys would leave a refilled
    /// list reading holes.
    #[test]
    fn table_wipe_is_the_very_function_the_bare_name_holds() {
        let s = UiScript::new().unwrap();
        assert!(
            s.eval::<bool>("return table.wipe == wipe").unwrap(),
            "one body, two names — a copy could drift"
        );
        // And it really clears, including the remembered size a bare `pairs` clear would leave.
        assert_eq!(
            s.eval::<(i64, i64)>(
                "local t = {1, 2, 3} \
                 table.wipe(t) \
                 local n = 0 for _ in pairs(t) do n = n + 1 end \
                 return n, table.getn(t)"
            )
            .unwrap(),
            (0, 0),
            "both the keys and 5.0's remembered size must be reset"
        );
    }
}
