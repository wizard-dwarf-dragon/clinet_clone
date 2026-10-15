//! ClassicAPI's `C_PlayerInfo`, the one member of it anything installed calls: `CanUseItem`.
//!
//! `CanUseItem(itemID)` is the "would the tooltip print this item's requirement lines in red"
//! gate, and that gate already exists here as exactly one function —
//! `item_stats::item_usable_by_id`, the port of the reference's `0x5ea930` whose answer the
//! merchant getters push as `isUsable`. It tests required level, class, race, weapon/armour
//! proficiency, required skill and rank, required spell, honor rank, city rank and reputation
//! standing: requirements only, never condition, so a broken zero-durability item still reads
//! usable. pfUI's own comment at the call site (`modules/unusable.lua:18-21`) describes that same
//! split and says it relies on it, so routing through the one gate is not merely convenient — a
//! second implementation that disagreed would red-tint bag slots whose tooltip is black.
//!
//! This is therefore the same function value `C_Item.IsUsableItem` answers from (`item.rs`), under
//! the name upstream puts it under too. Both spellings exist upstream and addons use both; giving
//! them one body means they cannot drift.
//!
//! The namespace's other nine (`GUIDIsPlayer`/`GUIDIsCreature`/`GUIDIsPet`/`GUIDIsGameObject`,
//! `GetName`, `GetClass`, `GetRace`, `GetSex`, `IsConnected`) are **not** built: nothing installed
//! calls one, and the five getters take a modern `PlayerLocation` object this client has no source
//! for — a `PlayerLocation` is built from a guid or a chat-lineID, and the facts behind it
//! (another player's class by guid, their connected state) are a name-cache this VM is not fed.
//! `docs/ADDON_COMPAT.md` carries that as a row rather than this file carrying a guess.

use mlua::{Lua, Table, Value};

use crate::script::item_stats::item_usable_by_id;
use crate::script::Model;

pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;

    // `CanUseItem(itemID)` → bool. An unparseable argument answers **false** rather than raising,
    // the rule every modern entry point in `item.rs` states: the modern functions answer for a bad
    // reference where 1.12's `GetItemInfo` raises a usage error, and these are the modern ones.
    //
    // False, not true, for a bad argument — the opposite of the gate's own "an unpushed state
    // declines to judge" default. The two differ on purpose: an unpushed *player* genuinely cannot
    // be judged, and claiming an item unusable would grey the whole bag at login; a *nonexistent
    // item id* is not a judgement call at all.
    t.set(
        "CanUseItem",
        lua.create_function(|lua, v: Value| {
            let id = match &v {
                Value::Integer(i) => u32::try_from(*i).ok(),
                Value::Number(n) => (*n >= 0.0).then_some(*n as u32),
                Value::String(s) => s.to_str().ok().and_then(|s| s.trim().parse().ok()),
                _ => None,
            };
            let Some(id) = id.filter(|id| *id != 0) else {
                return Ok(false);
            };
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(item_usable_by_id(&model, id))
        })?,
    )?;

    Ok(t)
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    /// The two spellings must answer together, because pfUI's bag tint reads one and its tooltip
    /// red lines come from the other.
    #[test]
    fn can_use_item_agrees_with_c_item_is_usable_item() {
        let s = UiScript::new().unwrap();
        // No template cached and no player requirement state pushed: the gate's "declines to
        // judge" leg, which both names must take identically.
        assert_eq!(
            s.eval::<(bool, bool)>(
                "return C_PlayerInfo.CanUseItem(6948), C_Item.IsUsableItem(6948)"
            )
            .unwrap(),
            (true, true)
        );
    }

    /// pfUI calls this with whatever `C_Container.GetContainerItemID` returned, so a nil or a
    /// non-number must not raise inside a bag-slot update that runs for every slot.
    #[test]
    fn a_bad_argument_is_false_and_never_a_raise() {
        let s = UiScript::new().unwrap();
        for expr in [
            "C_PlayerInfo.CanUseItem()",
            "C_PlayerInfo.CanUseItem(nil)",
            r#"C_PlayerInfo.CanUseItem("not an id")"#,
            "C_PlayerInfo.CanUseItem({})",
            "C_PlayerInfo.CanUseItem(0)",
            "C_PlayerInfo.CanUseItem(-5)",
        ] {
            assert!(
                !s.eval::<bool>(&format!("return {expr}")).unwrap(),
                "{expr} must be false"
            );
        }
    }

    /// pfUI's exact line (`modules/unusable.lua:23`), which is the shape that matters: the call is
    /// inside an `if ... and not ...` on a hook that fires per bag slot.
    #[test]
    fn pfuis_bag_slot_gate_runs() {
        let s = UiScript::new().unwrap();
        s.run(
            "tinted = 0 \
             local itemID = 6948 \
             if itemID and not C_PlayerInfo.CanUseItem(itemID) then tinted = 1 end",
        )
        .unwrap();
        assert_eq!(s.eval::<i64>("return tinted").unwrap(), 0);
    }
}
