//! ClassicAPI's `EquipmentSet` namespace (`C_EquipmentSet`): the 4.3 gear manager's thirteen
//! members, backported by upstream onto a client that has no such subsystem at all.
//!
//! **Registered, and answers "there are no sets".** `CanUseEquipmentSets()` is `false`, which is
//! the one member every real caller asks first — pfUI's whole backported GearManagerDialog opens
//! with `if not C_EquipmentSet or not C_EquipmentSet.CanUseEquipmentSets() then return end`
//! (`modules/equipmentmanager.lua:5`), so the module stays dormant exactly as it is today. The
//! other twelve answer emptily rather than being absent, because the gate is one line in one
//! addon and the next caller to skip it would index a nil namespace.
//!
//! **Why not build it.** Equipment sets are *state*, not a reading: a named set per character, an
//! item location per slot, a per-set ignored-slot mask, all persisted across sessions, plus an
//! equip action that moves items out of bags into slots in an order that does not strand a
//! two-handed weapon against an off-hand. None of that exists on this client, 1.12's wire has no
//! concept of it, and every byte of it would be benilla's own invention — which is a feature to
//! decide on, not a compatibility gap to close. The row in `docs/ADDON_COMPAT.md` carries the
//! same note, and pfUI supplies the whole UI, so the day it is built the manager appears with it.
//!
//! The shapes below are upstream's: an id is a number, a set list is an array of ids, and
//! `GetEquipmentSetInfo` answers the four-value tuple `(name, icon, setID, isEquipped)`.

use mlua::{Lua, MultiValue, Table, Value};

pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;

    // The gate. `false`, not nil: a caller testing `not C_EquipmentSet.CanUseEquipmentSets()`
    // reads either the same way, but one that stores the answer and prints it wants a boolean.
    t.set(
        "CanUseEquipmentSets",
        lua.create_function(|_, ()| Ok(false))?,
    )?;

    // The readers. A set id nobody has answers nothing at all (no returns), which is upstream's
    // own shape for an unknown id and what distinguishes "no such set" from "a set with no name".
    for name in [
        "GetEquipmentSetID",
        "GetEquipmentSetInfo",
        "EquipmentSetContainsLockedItems",
        "GetIgnoredSlots",
    ] {
        t.set(
            name,
            lua.create_function(|_, _args: MultiValue| Ok(MultiValue::new()))?,
        )?;
    }

    // The id list: an **empty table**, not nothing. Every caller walks it (`for _, id in
    // ipairs(C_EquipmentSet.GetEquipmentSetIDs())`), and `ipairs(nil)` raises — the same lesson
    // `C_ChatBubbles` carries.
    t.set(
        "GetEquipmentSetIDs",
        lua.create_function(|lua, ()| lua.create_table())?,
    )?;

    // The writers. Each answers nothing, so a caller that checks the result sees failure rather
    // than believing a set was saved: a silent success here would make the manager draw a set
    // that does not exist and lose the player's gear choice the next time they clicked it.
    for name in [
        "CreateEquipmentSet",
        "DeleteEquipmentSet",
        "ModifyEquipmentSet",
        "SaveEquipmentSet",
        "UseEquipmentSet",
        "IgnoreSlotForSave",
        "ClearIgnoredSlotsForSave",
    ] {
        t.set(
            name,
            lua.create_function(|_, _args: MultiValue| Ok(Value::Nil))?,
        )?;
    }

    Ok(t)
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    /// pfUI's gate (`modules/equipmentmanager.lua:5`), transcribed: the module stays dormant, and
    /// it does so by *reading* the answer rather than by the namespace being absent.
    #[test]
    fn the_gate_is_false_so_the_backported_manager_stays_dormant() {
        let s = UiScript::new().unwrap();
        assert!(s
            .eval::<bool>(
                r#"if not C_EquipmentSet or not C_EquipmentSet.CanUseEquipmentSets() then
                       return true
                   end
                   return false"#
            )
            .unwrap());
        assert!(
            !s.eval::<bool>("return C_EquipmentSet.CanUseEquipmentSets()")
                .unwrap(),
            "false rather than nil: a caller that stores and prints the answer wants a boolean"
        );
        assert_eq!(
            s.eval::<String>("return type(C_EquipmentSet.CanUseEquipmentSets())")
                .unwrap(),
            "boolean"
        );
    }

    /// The twelve others answer emptily rather than raising — the point of registering at all,
    /// since the gate is one line in one addon and the next caller may skip it.
    #[test]
    fn every_other_member_answers_emptily_rather_than_raising() {
        let s = UiScript::new().unwrap();
        // The id list is walkable: `ipairs(nil)` is the raise this prevents.
        assert_eq!(
            s.eval::<i64>(
                r#"local n = 0
                   for _ in ipairs(C_EquipmentSet.GetEquipmentSetIDs()) do n = n + 1 end
                   return n"#
            )
            .unwrap(),
            0
        );
        // An unknown id answers no values at all, which is "no such set" rather than a blank one.
        assert_eq!(s.arity("C_EquipmentSet.GetEquipmentSetInfo(1)").unwrap(), 0);
        assert_eq!(
            s.arity(r#"C_EquipmentSet.GetEquipmentSetID("Tank")"#)
                .unwrap(),
            0
        );
        // And a write reports failure rather than a success that saved nothing.
        assert!(s
            .eval::<bool>(r#"return C_EquipmentSet.SaveEquipmentSet(1) == nil"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return C_EquipmentSet.UseEquipmentSet(1) == nil"#)
            .unwrap());
        assert!(s.errors().is_empty(), "handler errors: {:?}", s.errors());
    }
}
