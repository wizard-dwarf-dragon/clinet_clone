//! Lua 5.0's remembered table size, and the table library that reads it.
//!
//! `luaL_setn` (`0x6f4ea0`) writes `t.n` only when a non-negative numeric `t.n` exists, else it
//! stores the size in a weak-keyed registry table (`getsizes` `0x6f4fc0`, slot 2) no walk can see.
//! `luaL_getn` (`0x6f5050`) reads `t.n`, then that table, then counts `rawgeti` from 1 to the
//! first nil. `luaL_getn` serves `table.getn`, `insert`, `remove`, `concat`, `sort`, `foreachi`
//! and base `unpack`; `luaL_setn` serves `table.setn`, `insert` and `remove`: the library is
//! `n`-based end to end, where 5.1's is `#`-based.
//!
//! The side store must stay invisible: a stray `n` key breaks mixin walks such as `AceOO-2.0`'s,
//! which error on any field the target already has.
//!
//! ## The one place 5.0's remembered size and 5.1's `#` collide
//!
//! 5.0 has no `#` operator, so in the reference nothing can grow a table behind the library's
//! back and a remembered size is always the truth. A later-era addon appends with `t[#t + 1] = v`,
//! which is a raw set this layer never sees — so after `remove` has stored a size of 0, the next
//! `#` append writes slot 1 and `remove` reads 0, refuses, and the caller spins:
//!
//! ```lua
//! while turnStarts[1] and now - turnStarts[1] > WINDOW do table.remove(turnStarts, 1) end
//! ```
//!
//! That is `Cinematic/Camera.lua:2597`, and it froze the client twice on 2026-11-02 — 15 s of Lua
//! in every frame, for the whole session. The same mismatch silently *loses* data the other way:
//! `insert` after a `#` append writes over the appended slot instead of after it.
//!
//! So a size this library **derived** is treated as a cache: it is the truth only while the table
//! still looks the way the `insert`/`remove` that wrote it left it — nothing in `t[n + 1]`, and
//! something in `t[n]`. Otherwise the count wins. A size an addon **declared** with `table.setn`
//! is still honoured exactly as 5.0 honours it — that is the whole point of `setn(t, 0)` as a
//! logical wipe (`AceLibrary`, Mik's capture tables), and it is also why the two cases cannot
//! share one slot. An explicit numeric `t.n` field is a declaration too, and stays untouched.
//!
//! ## The other half: a table emptied behind the library's back
//!
//! The same mismatch runs the other way, and it is the more common one. Ace2 decides which Lua it
//! is on by compiling a *grammar* probe:
//!
//! ```lua
//! local lua51 = loadstring("return function(...) return ... end") and true or false
//! local table_setn = lua51 and function() end or table.setn
//! ```
//!
//! That is `Dewdrop-2.0:22` and `Tablet-2.0`'s head, and it is sound on either real client: 5.0
//! cannot compile `function(...)` so it keeps calling `setn`, and a real 5.1 answers `getn` from
//! `#`, where a cleared table is 0 either way. This client is the one combination neither library
//! was written for — the realm's parser takes 5.1's grammar while its table library is still
//! 5.0's `n` — so the probe says 5.1, `table_setn` becomes a no-op, and the only reset of the
//! remembered size is gone.
//!
//! `Dewdrop:FeedAceOptionsTable` recycles one `values` table across calls: it clears it with
//! `for k in pairs(values) do values[k] = nil end`, which this layer never sees, then reads
//! `table.getn(values)` and gets the size the last call's inserts left. On the second menu it
//! walks that stale count with `table.remove`, descends `options.args[nil]`, and returns having
//! added no lines: **every dropdown after the first in a session opens as an empty box.** It is
//! not one addon — the folder this was found in has seven copies of that head across BigWigs,
//! AuldLangSyne, SuperAPI, NampowerSettings and shootyepgp, and whichever wins AceLibrary's
//! arbitration serves all of them.
//!
//! Treating a derived size as stale once `t[n]` is gone fixes all seven without touching a
//! library, and refuses to guess for the holed case: a table whose *last* slot is still there
//! keeps its remembered size, hole or no hole, exactly as 5.0 would.

use mlua::{Function, Lua, MultiValue, Table, Value};

/// The side store's registry name; 5.0 uses slot 2, and either way no addon can reach it.
const SIZES: &str = "benilla.lua50.sizes";

/// Beside it, which of those sizes an addon **declared** with `table.setn` rather than this
/// library deriving it from an `insert` or a `remove`. Only a derived one is a cache; see the
/// module doc.
const DECLARED: &str = "benilla.lua50.sizes.declared";

/// The remembered size, and whether the addon declared it. Cloned into each closure below, as the
/// one table was before: two weak-keyed tables, neither reachable from Lua.
#[derive(Clone)]
struct Sizes {
    store: Table,
    declared: Table,
}

impl Sizes {
    /// `luaL_getn` (`0x6f5050`); its count to the first nil is not the `#` border on a holed
    /// table. A size this library derived is dropped once the table has grown past it or lost the
    /// slot it ended on; see the module doc for both.
    fn get(&self, t: &Table) -> mlua::Result<i64> {
        if let Some(n) = as_size(&t.raw_get::<Value>("n")?) {
            return Ok(n);
        }
        if let Some(n) = as_size(&self.store.raw_get::<Value>(t.clone())?) {
            let declared = matches!(
                self.declared.raw_get::<Value>(t.clone())?,
                Value::Boolean(true)
            );
            let grown = !matches!(t.raw_get::<Value>(n + 1)?, Value::Nil);
            // Shrunk behind our back: only the last remembered slot is checked, so a hole in the
            // middle still keeps the size, which is what 5.0 does.
            let shrunk = n >= 1 && matches!(t.raw_get::<Value>(n)?, Value::Nil);
            if declared || (!grown && !shrunk) {
                return Ok(n);
            }
        }
        let mut i = 1i64;
        while !matches!(t.raw_get::<Value>(i)?, Value::Nil) {
            i += 1;
        }
        Ok(i - 1)
    }

    /// `luaL_setn` (`0x6f4ea0`): into `t.n` when the table has one, else the side store. `insert`
    /// and `remove` call this, so the size they write is derived and the declaration is spent.
    fn set(&self, t: &Table, n: i64) -> mlua::Result<()> {
        self.declared.raw_set(t.clone(), Value::Nil)?;
        self.write(t, n)
    }

    /// The same write from `table.setn`: the addon is stating the size, so it is honoured even
    /// where the table says otherwise.
    fn declare(&self, t: &Table, n: i64) -> mlua::Result<()> {
        self.declared.raw_set(t.clone(), true)?;
        self.write(t, n)
    }

    fn write(&self, t: &Table, n: i64) -> mlua::Result<()> {
        if as_size(&t.raw_get::<Value>("n")?).is_some() {
            t.raw_set("n", n)
        } else {
            self.store.raw_set(t.clone(), n)
        }
    }
}

/// `checkint` (`0x6f4f80`): a stored size counts only if numeric and non-negative. The reference
/// also takes a numeric string through `lua_tonumber`; this does not.
fn as_size(v: &Value) -> Option<i64> {
    match v {
        Value::Integer(i) => (*i >= 0).then_some(*i),
        #[allow(clippy::cast_possible_truncation)]
        Value::Number(n) => {
            let i = *n as i64;
            (i >= 0).then_some(i)
        }
        _ => None,
    }
}

/// The most elements one `insert`/`remove`/`unpack` may shift or push. Deviation: 5.0 has no
/// bound, but a remembered size is whatever an addon wrote, and a Rust loop over two billion slots
/// is beyond the VM's instruction budget: a hung client.
const MAX_SHIFT: i64 = 1_000_000;

/// Install the `n`-based table library over mlua's 5.1 one. `concat` and `sort` wrap the C bodies
/// for their error messages and algorithm (Rust's `sort_by` panics on an inconsistent comparator).
pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    // Weak keys, as 5.0's `getsizes` builds it: a table nobody else holds stays collectable.
    let weak = |lua: &Lua| -> mlua::Result<Table> {
        let t = lua.create_table()?;
        let meta = lua.create_table()?;
        meta.set("__mode", "k")?;
        t.set_metatable(Some(meta))?;
        Ok(t)
    };
    let sizes = Sizes {
        store: weak(lua)?,
        declared: weak(lua)?,
    };
    // Held by the registry for the VM's life; each closure below captures its own clone.
    lua.set_named_registry_value(SIZES, sizes.store.clone())?;
    lua.set_named_registry_value(DECLARED, sizes.declared.clone())?;

    let t: Table = g.get("table")?;

    let getn_sizes = sizes.clone();
    t.set(
        "getn",
        lua.create_function(move |_, t: Table| getn_sizes.get(&t))?,
    )?;
    // `table.setn` (`0x7fb670`): no results.
    let setn_sizes = sizes.clone();
    t.set(
        "setn",
        lua.create_function(move |_, (t, n): (Table, i64)| setn_sizes.declare(&t, n))?,
    )?;

    // `table.insert` (`0x7fb6a0`): `n = getn(t) + 1`, raised to a later position; `setn` first,
    // then shift up from `n` down to `pos`, then store.
    let insert_sizes = sizes.clone();
    t.set(
        "insert",
        lua.create_function(move |_, args: MultiValue| {
            let argc = args.len();
            let mut it = args.into_iter();
            let Some(Value::Table(t)) = it.next() else {
                return Err(mlua::Error::runtime(
                    "bad argument #1 to 'insert' (table expected)",
                ));
            };
            let mut n = insert_sizes.get(&t)? + 1;
            // The 2-vs-3 argument split is `lua_gettop`, so an explicit trailing nil counts:
            // `insert(t, 4, nil)` writes nil at 4, it does not append the 4.
            let (pos, v) = if argc <= 2 {
                (n, it.next().unwrap_or(Value::Nil))
            } else {
                let pos = match it.next() {
                    Some(Value::Integer(i)) => i,
                    #[allow(clippy::cast_possible_truncation)]
                    Some(Value::Number(x)) => x as i64,
                    _ => {
                        return Err(mlua::Error::runtime(
                            "bad argument #2 to 'insert' (number expected)",
                        ))
                    }
                };
                if pos > n {
                    n = pos;
                }
                (pos, it.next().unwrap_or(Value::Nil))
            };
            if n.saturating_sub(pos) > MAX_SHIFT {
                return Err(mlua::Error::runtime("table too big to insert into"));
            }
            insert_sizes.set(&t, n)?;
            while n > pos {
                let above: Value = t.raw_get(n - 1)?;
                t.raw_set(n, above)?;
                n -= 1;
            }
            t.raw_set(pos, v)
        })?,
    )?;

    // `table.remove` (`0x7fb750`): at a size of 0 or less, no value and no change; else
    // `setn(n - 1)`, take `t[pos]`, close the gap, nil the tail.
    let remove_sizes = sizes.clone();
    t.set(
        "remove",
        lua.create_function(move |_, (t, pos): (Table, Option<i64>)| {
            let n = remove_sizes.get(&t)?;
            let pos = pos.unwrap_or(n);
            if n <= 0 {
                return Ok(MultiValue::new());
            }
            if n.saturating_sub(pos) > MAX_SHIFT {
                return Err(mlua::Error::runtime("table too big to remove from"));
            }
            remove_sizes.set(&t, n - 1)?;
            let taken: Value = t.raw_get(pos)?;
            for i in pos..n {
                let next: Value = t.raw_get(i + 1)?;
                t.raw_set(i, next)?;
            }
            t.raw_set(n, Value::Nil)?;
            Ok(MultiValue::from_vec(vec![taken]))
        })?,
    )?;

    // `table.foreachi` (`0x7fb4e0`): `1..getn`, returning the first non-nil result.
    let foreachi_sizes = sizes.clone();
    t.set(
        "foreachi",
        lua.create_function(move |_, (t, f): (Table, Function)| {
            let n = foreachi_sizes.get(&t)?;
            for i in 1..=n {
                let v: Value = t.raw_get(i)?;
                let r: Value = f.call((i, v))?;
                if !matches!(r, Value::Nil) {
                    return Ok(MultiValue::from_vec(vec![r]));
                }
            }
            Ok(MultiValue::new())
        })?,
    )?;

    // `table.concat` (`0x7fb860`): `j` defaults to getn; the rest is 5.1's body.
    let concat_sizes = sizes.clone();
    let concat: Function = t.get("concat")?;
    t.set(
        "concat",
        lua.create_function(
            move |_, (t, sep, i, j): (Table, Option<String>, Option<i64>, Option<i64>)| {
                let j = match j {
                    Some(j) => j,
                    None => concat_sizes.get(&t)?,
                };
                concat.call::<Value>((t, sep.unwrap_or_default(), i.unwrap_or(1), j))
            },
        )?,
    )?;

    // `table.sort` (`0x7fb900`) sorts `1..getn`, 5.1's `1..#t`: a shorter remembered size lifts
    // the tail out around the C sort. Deviation: a longer one sorts only the border, where 5.0
    // compares nils and raises: it departs from an error path, not from a mechanism.
    let sort_sizes = sizes.clone();
    let sort: Function = t.get("sort")?;
    t.set(
        "sort",
        lua.create_function(move |_, (t, cmp): (Table, Option<Function>)| {
            let n = sort_sizes.get(&t)?;
            let border = i64::try_from(t.raw_len()).unwrap_or(i64::MAX);
            if n >= border {
                return sort.call::<()>((t, cmp));
            }
            let tail: Vec<Value> = ((n + 1)..=border)
                .map(|i| t.raw_get::<Value>(i))
                .collect::<mlua::Result<_>>()?;
            for i in (n + 1)..=border {
                t.raw_set(i, Value::Nil)?;
            }
            let sorted = sort.call::<()>((t.clone(), cmp));
            for (k, v) in tail.into_iter().enumerate() {
                t.raw_set(n + 1 + i64::try_from(k).unwrap_or(0), v)?;
            }
            sorted
        })?,
    )?;

    // Base `unpack` (`0x703080`): `1..getn(t)` by `rawgeti`. Deviation: the reference ignores
    // every argument after the table; `i`/`j` stay because the positional-`format` shim passes
    // a range to carry embedded nils.
    g.set(
        "unpack",
        lua.create_function(move |_, (t, i, j): (Table, Option<i64>, Option<i64>)| {
            let i = i.unwrap_or(1);
            let j = match j {
                Some(j) => j,
                None => sizes.get(&t)?,
            };
            // The reference's `luaL_checkstack(n, "table too big to unpack")`, at `MAX_SHIFT`.
            if j.saturating_sub(i) >= MAX_SHIFT {
                return Err(mlua::Error::runtime("too many results to unpack"));
            }
            let mut out = Vec::new();
            for k in i..=j {
                out.push(t.raw_get::<Value>(k)?);
            }
            Ok(MultiValue::from_vec(out))
        })?,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    /// The shape that froze the client: `remove` drains a table to a remembered 0, a later-era
    /// addon appends with `#`, and `remove` is asked again. `Cinematic/Camera.lua:2597` is this
    /// loop, and it spent 15 s of every frame in it for a whole session.
    #[test]
    fn a_hash_append_after_a_drain_is_removable_again() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<i64>(
                r#"
                local t, spins = {}, 0
                for round = 1, 3 do
                    t[#t + 1] = round
                    while t[1] and spins < 50 do table.remove(t, 1) spins = spins + 1 end
                end
                return spins
                "#
            )
            .unwrap(),
            3,
            "one removal per round; 50 is the cap, and the cap means the drain never ends"
        );
    }

    /// The same mismatch the other way, which loses data instead of hanging: `insert` must land
    /// after a slot the `#` append wrote, not on top of it.
    #[test]
    fn insert_after_a_hash_append_does_not_overwrite_it() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<String>(
                r#"
                local t = {}
                table.insert(t, "a")
                t[#t + 1] = "b"
                table.insert(t, "c")
                return table.concat(t, ",")
                "#
            )
            .unwrap(),
            "a,b,c",
            "a derived size that the table has outgrown is stale, so insert must count instead"
        );
    }

    /// And the declaration it must not break: `setn(t, 0)` is 5.0's logical wipe, honoured even
    /// though every slot it covers is still full. Only a size this library *derived* is a cache.
    #[test]
    fn an_explicit_setn_still_wins_over_the_tables_own_contents() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<i64>("local t = {1,2,3} table.setn(t, 0) return table.getn(t)")
                .unwrap(),
            0,
            "the addon declared 0 with slots 1..3 full; that is the whole point of setn"
        );
        assert_eq!(
            s.eval::<i64>("local t = {1,2,3} table.setn(t, 0) table.insert(t, 9) return t[1]")
                .unwrap(),
            9,
            "5.0's insert writes getn+1, which after setn(t, 0) is index 1"
        );
        assert_eq!(
            s.eval::<i64>("local t = {1,2,3} table.setn(t, 7) return table.getn(t)")
                .unwrap(),
            7,
            "a declaration past the end is honoured too"
        );
    }

    /// Dewdrop-2.0's recycled `values` table: insert, clear with `pairs`, read the size again.
    /// On this client `table_setn` is the no-op branch, so nothing resets the remembered size and
    /// the stale count is what made every dropdown after the first open empty.
    #[test]
    fn a_derived_size_is_stale_once_the_table_has_been_emptied() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<i64>(
                r#"
                local values = {}
                table.insert(values, "a")
                table.insert(values, "b")
                table.insert(values, "c")
                for k in pairs(values) do values[k] = nil end
                return table.getn(values)
                "#
            )
            .unwrap(),
            0,
            "every slot the remembered 3 covered is gone, so the count is 0"
        );
        // And the loop that count feeds: Dewdrop drains `values` with `remove` before deciding
        // whether it is looking at a group, and a stale drain hands it `options.args[nil]`.
        assert_eq!(
            s.eval::<i64>(
                r#"
                local t = {}
                table.insert(t, "a")
                for k in pairs(t) do t[k] = nil end
                local drained = 0
                while table.getn(t) > 0 do
                    table.remove(t)
                    drained = drained + 1
                    if drained > 8 then break end
                end
                return drained
                "#
            )
            .unwrap(),
            0,
            "an emptied table must not hand out removes that answer nil"
        );
    }

    /// The line the shrink check is drawn on: a hole in the middle leaves the size alone, because
    /// 5.0 leaves it alone and an addon may well be about to fill the hole back in.
    #[test]
    fn a_hole_in_the_middle_keeps_the_remembered_size() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<i64>(
                "local t = {} for i = 1, 5 do table.insert(t, i) end \
                 t[2] = nil return table.getn(t)"
            )
            .unwrap(),
            5,
            "slot 5 is still there, so the remembered 5 still describes the table"
        );
        assert_eq!(
            s.eval::<i64>(
                "local t = {} for i = 1, 5 do table.insert(t, i) end \
                 t[2] = nil table.insert(t, 9) return t[6]"
            )
            .unwrap(),
            9,
            "and insert still appends after it rather than filling the hole"
        );
    }

    /// A declaration survives the clear: `setn` is the addon stating the size, and this is the
    /// shape `AceLibrary` relies on.
    #[test]
    fn a_declared_size_survives_an_emptied_table() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<i64>(
                r#"
                local t = { "a", "b", "c" }
                table.setn(t, 3)
                for k in pairs(t) do t[k] = nil end
                return table.getn(t)
                "#
            )
            .unwrap(),
            3,
            "the addon declared 3; only a derived size is a cache"
        );
    }

    /// Mik's Scrolling Battle Text 4.43's capture tables: wipe, `setn(t, 0)`, then insert.
    #[test]
    fn a_wipe_then_setn_zero_then_insert_is_countable_again() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<i64>(
                r#"
                local t = { "stale", "stale" }
                for k in pairs(t) do t[k] = nil end
                table.setn(t, 0)
                table.insert(t, "Kobold Vermin")
                table.insert(t, "12")
                return table.getn(t)
                "#
            )
            .unwrap(),
            2,
            "insert must update the remembered size, or getn answers the wiped 0 forever"
        );
    }

    #[test]
    fn the_remembered_size_round_trips_and_never_appears_as_a_key() {
        let s = UiScript::new().unwrap();
        assert_eq!(s.eval::<i64>("return table.getn({1,2,3})").unwrap(), 3);
        assert_eq!(
            s.eval::<i64>("local t = {1,2,3} table.setn(t, 7) return table.getn(t)")
                .unwrap(),
            7
        );
        assert_eq!(
            s.eval::<i64>(
                "local t = {1,2,3} table.setn(t, 0) \
                 local c = 0 for k in pairs(t) do c = c + 1 end return c"
            )
            .unwrap(),
            3,
            "a remembered size must not appear as a key"
        );
        // A table with a numeric `n` keeps using it: 5.0's first branch, which `arg.n` relies on.
        assert_eq!(
            s.eval::<i64>("local t = {1,2,3, n=3} table.setn(t, 7) return t.n")
                .unwrap(),
            7
        );
        // A negative `n` fails `checkint` and selects the side store (`0x6f4ee4`'s `jl`).
        assert_eq!(
            s.eval::<i64>("local t = {1,2, n=-1} table.setn(t, 5) return table.getn(t) + t.n")
                .unwrap(),
            4
        );
    }

    #[test]
    fn the_fallback_count_stops_at_the_first_hole() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<i64>("local t = {} t[1] = 'a' t[3] = 'c' return table.getn(t)")
                .unwrap(),
            1
        );
        assert_eq!(s.eval::<i64>("return table.getn({})").unwrap(), 0);
    }

    #[test]
    fn insert_and_remove_maintain_the_size_the_way_the_reference_does() {
        let s = UiScript::new().unwrap();
        // A position past the remembered size grows it (`if (pos > n) n = pos`).
        assert_eq!(
            s.eval::<String>(
                "local t = {} table.insert(t, 3, 'c') \
                 return table.getn(t) .. ':' .. tostring(t[3])"
            )
            .unwrap(),
            "3:c"
        );
        assert_eq!(
            s.eval::<String>(
                "local t = {'a','c'} table.insert(t, 2, 'b') \
                 return table.concat(t, '') .. ':' .. table.getn(t)"
            )
            .unwrap(),
            "abc:3"
        );
        assert_eq!(
            s.eval::<String>(
                "local t = {'a','b','c'} local got = table.remove(t, 1) \
                 return got .. table.concat(t, '') .. ':' .. table.getn(t)"
            )
            .unwrap(),
            "abc:2"
        );
        // At size 0, no value and no change (`if (n <= 0) return 0`).
        assert_eq!(
            s.eval::<i64>(
                "local t = {1,2,3} table.setn(t, 0) \
                 local got = table.remove(t) \
                 if got ~= nil then return -1 end return table.getn(t) + t[1]"
            )
            .unwrap(),
            1
        );
    }

    #[test]
    fn concat_sort_foreachi_and_unpack_all_read_the_remembered_size() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<String>("local t = {'a','b','c'} table.setn(t, 2) return table.concat(t, '')")
                .unwrap(),
            "ab"
        );
        assert_eq!(
            s.eval::<String>(
                "local t = {'c','a','z','y'} table.setn(t, 2) table.sort(t) \
                 return table.concat(t, '', 1, 4)"
            )
            .unwrap(),
            "aczy"
        );
        assert_eq!(
            s.eval::<String>(
                "local t = {'a','b','c'} table.setn(t, 2) local out = '' \
                 table.foreachi(t, function(i, v) out = out .. v end) return out"
            )
            .unwrap(),
            "ab"
        );
        assert_eq!(
            s.eval::<String>(
                "local t = {'a','b','c'} table.setn(t, 2) \
                 local x, y, z = unpack(t) return tostring(x) .. tostring(y) .. tostring(z)"
            )
            .unwrap(),
            "abnil"
        );
        assert_eq!(
            s.eval::<String>(
                "local t = {} t[1] = 'a' t[3] = 'c' \
                 local x, y, z = unpack(t, 1, 3) \
                 return tostring(x) .. tostring(y) .. tostring(z)"
            )
            .unwrap(),
            "anilc"
        );
        assert_eq!(
            s.eval::<String>("return table.concat({'a','b','c'}, '')")
                .unwrap(),
            "abc"
        );
        assert_eq!(
            s.eval::<String>("local t = {'c','b','a'} table.sort(t) return table.concat(t, '')")
                .unwrap(),
            "abc"
        );
    }

    /// `getn`, `tinsert` and `tremove`, bound by the stdlib layer after this one, are these bodies.
    #[test]
    fn the_bare_aliases_bind_the_5_0_bodies() {
        let s = UiScript::new().unwrap();
        assert!(s.eval::<bool>("return getn == table.getn").unwrap());
        assert!(s.eval::<bool>("return tinsert == table.insert").unwrap());
        assert!(s.eval::<bool>("return tremove == table.remove").unwrap());
        assert_eq!(
            s.eval::<i64>("local t = {1,2,3} table.setn(t, 0) tinsert(t, 9) return t[1]")
                .unwrap(),
            9
        );
    }
}
