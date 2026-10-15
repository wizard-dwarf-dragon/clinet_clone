//! ClassicAPI's `Totem` namespace, as far as this client can honestly go: the slot constants and a
//! `GetTotemInfo` that answers **"no totem"**.
//!
//! ## This deliberately reverses an earlier decision, on new information
//!
//! `compat/classic_api/misc.rs`'s header lists `Totem` as not built, with a correct reason: "no
//! totem state exists in the model at all — 1.12's own totem bar is unbuilt, so there is nothing to
//! wrap." Nothing about that has changed. What changed is knowing what the absence *costs*.
//!
//! pfUI's `modules/totems.lua` indexes a table with the four slot constants **at line 3**, module
//! scope. With them nil that is `table index is nil`, and `pfUI.lua:391` runs its module loop with
//! **no `pcall`** — so the raise aborts the loop and every module registered after `totems`, plus
//! the entire skins pass that follows, never loads. One unbuilt namespace was costing most of the
//! addon's UI.
//!
//! So the trade is not "a stub versus nothing", it is "an honest *no* versus most of pfUI". Taking
//! the honest no:
//!
//! - `GetTotemInfo(slot)` returns **no values**. That is the right answer for every non-shaman and
//!   for a shaman with nothing down, it is the only answer this client has data for, and all three
//!   of pfUI's call sites already guard it (`if not spellID`, `if spellID and spellID > 0`,
//!   `if start and start > 0 and icon and icon ~= ""`), so the bar simply stays empty.
//! - It is still **wrong** for a shaman with totems out, and that is not hidden: it is the row in
//!   `docs/ADDON_COMPAT.md`, and it resolves the moment benilla tracks totems — at which point this
//!   file becomes a real getter rather than a floor.
//!
//! ## What is not built
//!
//! `GetTotemTimeLeft`, `GetTotemDuration`, `TargetTotem`, `DestroyTotem`. Nothing in the installed
//! set reaches them at load time — pfUI calls `TargetTotem` only from a right-click handler on a bar
//! that is always empty here, so it is unreachable rather than broken.
//!
//! ## The constants
//!
//! `MAX_TOTEMS` and the four slots are **inferred**: they are the standard Blizzard values, but this
//! build has no ClassicAPI source to check them against. The blast radius is bounded and worth
//! stating — `GetTotemInfo` always answers "no totem", so the only thing the slot numbers decide is
//! which of four colours an empty bar slot would have taken. `MAX_TOTEMS` is the one that matters,
//! and it is the loop bound 4 that every totem UI since 2.0 has used.

use mlua::Lua;

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();

    // The shaman elements in their standard constant order. See the header on why these are marked
    // inferred and why the risk is bounded.
    g.set("EARTH_TOTEM_SLOT", 1)?;
    g.set("FIRE_TOTEM_SLOT", 2)?;
    g.set("WATER_TOTEM_SLOT", 3)?;
    g.set("AIR_TOTEM_SLOT", 4)?;
    g.set("MAX_TOTEMS", 4)?;

    // No values, not nils: `select(7, GetTotemInfo(id))` and
    // `local _, _, start, duration, icon = GetTotemInfo(i)` both read the same as upstream's
    // "nothing in that slot", and a caller's `if start and ...` takes the empty branch.
    g.set(
        "GetTotemInfo",
        lua.create_function(|_, _slot: Option<i64>| Ok(mlua::Variadic::<mlua::Value>::new()))?,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    /// pfUI's line 3, the one that aborted its whole module loop: a table constructor keyed by the
    /// four slot constants. A nil among them is `table index is nil`.
    #[test]
    fn the_slot_constants_can_key_a_table_without_raising() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<i64>(
                "local t = { \
                   [FIRE_TOTEM_SLOT] = 1, [EARTH_TOTEM_SLOT] = 2, \
                   [WATER_TOTEM_SLOT] = 3, [AIR_TOTEM_SLOT] = 4, \
                 } \
                 local n = 0 for _ in pairs(t) do n = n + 1 end return n"
            )
            .unwrap(),
            4,
            "four distinct non-nil keys — distinctness matters as much as presence"
        );
        assert_eq!(s.eval::<i64>("return MAX_TOTEMS").unwrap(), 4);
    }

    /// The honest no: no values, so every one of pfUI's three guards takes its empty branch rather
    /// than raising.
    #[test]
    fn get_totem_info_answers_nothing_and_every_pfui_guard_survives_it() {
        let s = UiScript::new().unwrap();
        // Counted without `select`, which `lua50.rs` keeps nil for 1.12 fidelity: a plain
        // destructure of the first return is nil exactly when nothing came back.
        assert_eq!(
            s.eval::<String>("local a, b, c = GetTotemInfo(1) return type(a)..type(b)..type(c)")
                .unwrap(),
            "nilnilnil",
            "no values, so every destructured name is nil"
        );
        // `RefreshList`'s loop, verbatim in shape: it must complete and show nothing.
        assert_eq!(
            s.eval::<i64>(
                "local count = 0 \
                 for i = 1, MAX_TOTEMS do \
                   local _, _, start, duration, icon = GetTotemInfo(i) \
                   if start and start > 0 and icon and icon ~= \"\" then count = count + 1 end \
                 end \
                 return count"
            )
            .unwrap(),
            0,
            "the loop runs to completion and finds no totems"
        );
    }
}
