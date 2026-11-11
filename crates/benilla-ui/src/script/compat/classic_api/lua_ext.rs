//! ClassicAPI's `Lua` namespace: the names that are new to the VM rather than restored.
//!
//! The 5.1 standard-library members the DLL backports (`select`, `coroutine`, `string.match`,
//! `table.maxn`, …) are `stdlib_backport.rs`'s: `script/lua50.rs` takes them out for the 5.0
//! dialect and that module hands the DLL's set back. What is here adds a name 1.12 has in
//! neither library nor global: `table.count`, `table.wipe`, `table.removemulti`, `tInvert`, `Mixin`,
//! `CreateFromMixins`, `CreateAndInitFromMixin`. The string half (`strsplit`, `strjoin`,
//! `strreplace`, …) is `string_ext.rs`'s. (`wipe`/`trim` already exist as benilla globals for
//! TurtleWoW-FrameXML reasons — see `reference_surface.rs`'s exception list — so they are not
//! re-registered here.)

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

    // `table.count(t)` → `total, inRange, maxIndex`: every pair, how many of them sit on an
    // integer key in `1..total`, and the largest positive integer key (0 when there is none).
    // A diagnostic of how a table is populated, counted by walking it — 1.12's `getn` answers the
    // remembered array length, which is a different question.
    let table_lib: Table = g.get("table")?;
    table_lib.set(
        "count",
        lua.create_function(|_, t: Value| {
            let Value::Table(t) = t else {
                return Err(mlua::Error::runtime("Usage: table.count(table)"));
            };
            let mut keys = Vec::new();
            let mut total = 0i64;
            for pair in t.pairs::<Value, Value>() {
                let (k, _) = pair?;
                total += 1;
                match k {
                    Value::Integer(i) => keys.push(i),
                    Value::Number(n) if n.fract() == 0.0 && n.abs() < 9.0e15 => keys.push(n as i64),
                    _ => {}
                }
            }
            let in_range = keys.iter().filter(|k| (1..=total).contains(*k)).count() as i64;
            let max_index = keys.iter().copied().filter(|k| *k >= 1).max().unwrap_or(0);
            Ok((total, in_range, max_index))
        })?,
    )?;

    // `table.removemulti(t [, pos [, count]])` → the removed values, in order. `pos` defaults to
    // the last element and `count` to 1; an empty table answers nothing, and a range that is not
    // inside the table raises. Written over `getn`/`setn` so the remembered length the rest of
    // the table library reads moves with the elements.
    lua.load(
        r#"
        local getn, setn, floor, unpack, type, tonumber, error = table.getn, table.setn, math.floor, unpack, type, tonumber, error
        function table.removemulti(t, pos, count)
            if type(t) ~= "table" then
                error("bad argument #1 to `removemulti' (table expected)", 2)
            end
            local last = getn(t)
            pos = pos == nil and last or tonumber(pos)
            count = count == nil and 1 or tonumber(count)
            if not pos or not count then
                error("bad argument to `removemulti' (number expected)", 2)
            end
            if last == 0 then return end
            pos, count = floor(pos), floor(count)
            if pos <= 0 or count < 0 or pos > last or pos + count - 1 > last then
                error("parameters out of bounds", 0)
            end
            local removed = {}
            for i = 1, count do removed[i] = t[pos + i - 1] end
            for i = pos, last - count do t[i] = t[i + count] end
            for i = last - count + 1, last do t[i] = nil end
            setn(t, last - count)
            return unpack(removed, 1, count)
        end
        "#,
    )
    .set_name("benilla:table.removemulti")
    .exec()?;

    // `Mixin(object, ...)` → the same object, so `local o = Mixin({}, A, B)` reads naturally.
    g.set(
        "Mixin",
        lua.create_function(|_, (object, mixins): (Value, Variadic<Value>)| {
            let Value::Table(object) = object else {
                return Err(mlua::Error::runtime("Usage: Mixin(object, ...)"));
            };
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

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::raised;
    use crate::script::UiScript;

    #[test]
    fn table_count_answers_total_in_range_and_max_index() {
        let s = UiScript::new().unwrap();
        type Three = (i64, i64, i64);
        for (expr, want) in [
            ("{}", (0, 0, 0)),
            ("{ 10, 20, 30 }", (3, 3, 3)),
            ("{ a = 1, b = 2 }", (2, 0, 0)),
            ("{ [1] = 'x', foo = 'y' }", (2, 1, 1)),
            ("{ [100] = 'x' }", (1, 0, 100)),
            ("{ [-3] = 'x' }", (1, 0, 0)),
            ("{ 10, 20, x = 1, [10] = 5 }", (4, 2, 10)),
            ("{ [1.5] = 1, [-2] = 1, a = 1 }", (3, 0, 0)),
        ] {
            assert_eq!(
                s.eval::<Three>(&format!("return table.count({expr})"))
                    .unwrap(),
                want,
                "{expr}"
            );
        }
        assert_eq!(s.arity("table.count({})").unwrap(), 3);
        assert_eq!(raised(&s, "table.count(5)"), "Usage: table.count(table)");
    }

    #[test]
    fn table_removemulti_returns_the_run_and_closes_the_gap() {
        let s = UiScript::new().unwrap();
        s.run(
            r#"
            function J(...)
                local n = select('#', ...)
                local t = {}
                for i = 1, n do t[i] = tostring((select(i, ...))) end
                return n .. ":" .. table.concat(t, "|", 1, n)
            end
            A = { "a", "b", "c", "d", "e" }
            R1 = J(table.removemulti(A, 2, 3))
            B = { 1, 2, 3 }
            R2 = J(table.removemulti(B))
            R3 = J(table.removemulti(B, 1, 0))
            "#,
        )
        .unwrap();
        assert_eq!(s.eval::<String>("return R1").unwrap(), "3:b|c|d");
        assert_eq!(
            s.eval::<String>("return table.concat(A, ',') .. '/' .. table.getn(A)")
                .unwrap(),
            "a,e/2"
        );
        assert_eq!(s.eval::<String>("return R2").unwrap(), "1:3");
        assert_eq!(s.eval::<String>("return R3").unwrap(), "0:");
        assert_eq!(s.eval::<i64>("return table.getn(B)").unwrap(), 2);
        assert_eq!(s.arity("table.removemulti({})").unwrap(), 0);
        for call in [
            "table.removemulti({ 1, 2 }, 2, 2)",
            "table.removemulti({ 1, 2 }, 0)",
            "table.removemulti({ 1, 2 }, 3)",
        ] {
            assert_eq!(raised(&s, call), "parameters out of bounds", "{call}");
        }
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
    fn mixin_skips_what_is_not_a_table_and_refuses_a_non_table_object() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<i64>("local o = Mixin({}, nil, 5, { x = 3 }, 'y') return o.x")
                .unwrap(),
            3
        );
        assert_eq!(
            s.eval::<i64>("return CreateFromMixins(nil, { x = 4 }).x")
                .unwrap(),
            4
        );
        assert_eq!(raised(&s, "Mixin(nil, {})"), "Usage: Mixin(object, ...)");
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
        assert!(s
            .eval::<bool>("local t = {} return table.wipe(t) == t")
            .unwrap());
        assert_eq!(raised(&s, "table.wipe('x')"), "Usage: table.wipe(table)");
    }
}
