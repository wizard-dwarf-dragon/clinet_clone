//! ClassicAPI's `LootHistory` namespace (`C_LootHistory`): the group-loot roll log, a 4.x window
//! upstream backports.
//!
//! **Registered, and answers an empty log.** pfUI builds the whole window
//! (`modules/loothistory.lua`) and drives it from three events —
//! `LOOT_HISTORY_FULL_UPDATE`, `LOOT_HISTORY_ROLL_CHANGED`, `LOOT_HISTORY_ROLL_COMPLETE`
//! (`:349-351`) — none of which this client fires, so its refresh never runs and the only member
//! reached today is `Clear()` from the window's own button (`:87`), unguarded. An empty log makes
//! that a no-op instead of `attempt to index global 'C_LootHistory' (a nil value)`.
//!
//! **What the real thing needs, which is not much and is not guessed at.** Both packets already
//! carry everything the three getters answer: `SMSG_LOOT_ROLL` has the roller, the item, the roll
//! number and the vote, and `SMSG_LOOT_ROLL_WON` has the winner and the winning roll
//! (`benilla-protocol`'s `loot.rs`), and `benilla-app`'s `ui_loot_roll.rs` already handles both.
//! So a log is: a bounded list of rolls, each accumulating one `(name, class, rollType, roll)` row
//! per roller as the announcements arrive, plus the three events fired on the same edges. The two
//! pieces that need care are the names and classes — a roller's guid has to resolve through the
//! name cache, which is ask-once and may answer a frame later — and the bound, since a long raid
//! would otherwise keep every roll of the night.
//!
//! It is not built because it is a window nobody is missing yet, and because the getters' tuple
//! order is the one thing here that *is* a guess: pfUI reads
//! `rollID, itemLink, numPlayers, isDone, winnerIdx` from `GetItem` and
//! `name, class, rollType, roll` from `GetPlayerInfo`, and those readings are the only evidence
//! for them. Building the log would make that guess load-bearing; answering an empty one does not.

use mlua::{Lua, MultiValue, Table};

pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;

    // The count every reader branches on first. `0`, not nil: pfUI does `for i = 1, num` with it.
    t.set("GetNumItems", lua.create_function(|_, ()| Ok(0i64))?)?;

    // Past the end of an empty log: no returns at all. pfUI's row painter reads the first value
    // as `rollID` and tests it (`if rollID and expanded[rollID]`), so nothing is the honest
    // answer and an invented zero would index its `expanded` table on a roll that never happened.
    for name in ["GetItem", "GetPlayerInfo"] {
        t.set(
            name,
            lua.create_function(|_, _args: MultiValue| Ok(MultiValue::new()))?,
        )?;
    }

    // The window's Clear button (`loothistory.lua:87`), the one member reached today. A no-op
    // that answers nothing: there is nothing to clear, and it must not raise.
    t.set("Clear", lua.create_function(|_, ()| Ok(()))?)?;

    Ok(t)
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    /// The window's own two reads, transcribed: the Clear button (`:87`) and the refresh's count
    /// (`:303`). Neither raises, and the count is a number the `for` loop can take.
    #[test]
    fn an_empty_log_answers_zero_and_clear_is_a_no_op() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<i64>("return C_LootHistory.GetNumItems()").unwrap(),
            0
        );
        s.run("C_LootHistory.Clear()").unwrap();
        assert_eq!(s.arity("C_LootHistory.Clear()").unwrap(), 0);
        assert_eq!(
            s.eval::<i64>(
                r#"local n = 0
                   for i = 1, C_LootHistory.GetNumItems() do n = n + 1 end
                   return n"#
            )
            .unwrap(),
            0,
            "the refresh walks nothing"
        );
        // And a row read past the end answers nothing, which pfUI's painter tests for.
        assert_eq!(s.arity("C_LootHistory.GetItem(1)").unwrap(), 0);
        assert_eq!(s.arity("C_LootHistory.GetPlayerInfo(1, 1)").unwrap(), 0);
        assert!(s.errors().is_empty(), "handler errors: {:?}", s.errors());
    }
}
