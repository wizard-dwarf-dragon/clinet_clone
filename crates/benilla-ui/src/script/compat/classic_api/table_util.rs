//! `TableUtil.Execute`: call a function once per value of a table.
//!
//! **Not a ClassicAPI function.** `docs/classic-api-functions.md` has no `TableUtil` anywhere, and
//! neither does 1.12 — `TableUtil` is Blizzard's own FrameXML helper table
//! (`Blizzard_SharedXMLBase/TableUtil.lua`, 58 functions), and this install's pfQuest reaches for
//! one of them at **file scope**:
//!
//! ```lua
//! -- pfQuest/map.lua:21
//! TableUtil.Execute(minimapbreakers, function(addonName)
//!   EventUtil.ContinueOnAddOnLoaded(addonName, function() nodename = "GatherNoteCompatFake" end)
//! end)
//! ```
//!
//! That is line 21 of a 2000-line file, so indexing a nil `TableUtil` does not merely skip the
//! Gatherer-compat rename — it aborts `map.lua` and `pfMap` is never defined. Everything
//! downstream then fails on a nil global instead: `pfQuest/quest.lua:616` (`pfQuest.ResetAll`, the
//! config panel's reset button) and `pfQuest-octo/patchtable.lua:137`, whose *load* dies on it.
//! The addon harness ranked `pfMap` as one of only two first-load-errors in the whole corpus, and
//! it is this. One function closes all of it.
//!
//! **The body is upstream's, fetched not remembered** (Gethe/wow-ui-source `live`,
//! `Interface/AddOns/Blizzard_SharedXMLBase/TableUtil.lua`):
//!
//! ```lua
//! function TableUtil.Execute(tbl, op)
//!     for k, v in pairs(tbl) do
//!         op(v);
//!     end
//! end
//! ```
//!
//! Two details that a reimplementation from the call site alone would get wrong, and that the one
//! installed caller cannot distinguish — which is exactly why the source was read: it walks
//! `pairs`, not `ipairs` (so a keyed table is covered, not just an array), and the callback
//! receives the **value only**, never the key. An `ipairs` version silently skips a hash entry; a
//! `(key, value)` version hands a caller its index where it expects its element.
//!
//! Only `Execute` is installed. The other 57 are not: nothing in the corpus calls one, several
//! (`CopyTable`, `tInvert`, `tFilter`, `tContains`) collide with names addons and the stock chain
//! already define for themselves, and `docs/ADDON_COMPAT.md` carries the row rather than this file
//! growing a library nobody asked for. `TableUtil.ExecuteUntil` — the "stop at the first truthy
//! result" sibling — was read at the same time and deliberately left out on that rule.

use mlua::Lua;

/// Lua 5.0 (`script/lua50.rs`), which `pairs` and a two-name `for ... in` are both native to.
const TABLE_UTIL: &str = r#"
TableUtil = {}

function TableUtil.Execute(tbl, op)
    for k, v in pairs(tbl) do
        op(v)
    end
end
"#;

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.load(TABLE_UTIL).set_name("benilla:TableUtil").exec()
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    /// pfQuest's own shape: an array of addon names, a closure taking one argument.
    #[test]
    fn it_calls_the_function_once_per_value() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<String>(
                r#"
                local seen = ""
                TableUtil.Execute({ "ElvUI_MinimapButtons", "MBB" }, function(name)
                    seen = seen .. name .. ";"
                end)
                return seen
                "#
            )
            .unwrap(),
            "ElvUI_MinimapButtons;MBB;"
        );
    }

    /// `pairs`, not `ipairs`: a keyed table must be walked too. The one installed caller passes an
    /// array and so cannot tell these apart, which is why this is pinned against upstream's body
    /// rather than against the call site.
    #[test]
    fn it_walks_pairs_so_a_keyed_table_is_covered() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<i64>(
                "local total = 0 \
                 TableUtil.Execute({ a = 1, b = 2, 4 }, function(v) total = total + v end) \
                 return total"
            )
            .unwrap(),
            7,
            "an `ipairs` walk would see only the 4"
        );
    }

    /// The callback takes the **value**, never the key. A `(key, value)` call would hand pfQuest
    /// an array index where it expects an addon name, and `ContinueOnAddOnLoaded(1, …)` fails
    /// silently rather than loudly.
    #[test]
    fn the_callback_receives_the_value_and_no_key() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<String>(
                r#"
                local got = ""
                TableUtil.Execute({ "only" }, function(a, b)
                    got = tostring(a) .. "/" .. tostring(b)
                end)
                return got
                "#
            )
            .unwrap(),
            "only/nil"
        );
    }

    #[test]
    fn an_empty_table_calls_nothing() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<i64>("local n = 0 TableUtil.Execute({}, function() n = n + 1 end) return n")
                .unwrap(),
            0
        );
    }
}
