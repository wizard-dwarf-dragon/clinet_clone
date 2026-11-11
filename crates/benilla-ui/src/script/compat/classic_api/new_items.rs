//! `C_NewItems`: modern WoW's "this item arrived since you last looked" marker, which draws the
//! glow on a freshly-looted bag slot.
//!
//! ## A floor, and a reversed decision
//!
//! `docs/ADDON_COMPAT.md` previously left this unbuilt, with a reason that was correct about
//! *function*: benilla never fires `BAG_NEW_ITEMS_UPDATED`, so pfUI's module would never refresh
//! its glows even with the namespace present, and `IsNewItem → false` is a positive claim that a
//! just-looted item is not new.
//!
//! What that reasoning did not weigh is the cost of the **absence**. `newitem.lua:16` indexes
//! `C_NewItems` from inside a bag-slot update that runs on hover, click and drag, so a nil
//! namespace does not merely skip the glow — it raises and takes the rest of that handler with it.
//! Measured in the addon harness the moment every addon started loading cleanly: **7 of 13 addons
//! went dead to the touch on this one name**, against 1 before. "No glow" and "no working bag
//! interaction" are not the same failure.
//!
//! So this is the same trade the `Totem` row records: an honest *no* beats losing everything
//! downstream of the question. `IsNewItem` answers **false** — correct for every item that is not
//! newly looted, which is almost all of them, and the only answer a client with no new-item
//! tracking has. It is still wrong for a slot that *was* just looted, and that is this row, not a
//! silence.
//!
//! The real feature needs benilla to track bag arrivals across a session and fire
//! `BAG_NEW_ITEMS_UPDATED` on the edge; `docs/ADDON_COMPAT.md` says what that would take. When it
//! lands, this file becomes a getter instead of a floor.

use mlua::{Lua, Table};

pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;

    // false, not nil: the caller's `if frame.hasItem and C_NewItems.IsNewItem(bag, slot) then`
    // reads either the same way, but upstream's return is a boolean and a nil would be the one
    // shape a `== false` comparison could tell apart.
    t.set(
        "IsNewItem",
        lua.create_function(|_, _: mlua::MultiValue| Ok(false))?,
    )?;

    // Both are "forget this marker". With nothing marked they are honest no-ops rather than
    // stubs — there is no state they could fail to clear.
    t.set(
        "RemoveNewItem",
        lua.create_function(|_, _: mlua::MultiValue| Ok(()))?,
    )?;
    t.set("ClearAll", lua.create_function(|_, ()| Ok(()))?)?;

    Ok(t)
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    /// pfUI's own line (`modules/newitem.lua:16`), reached from a bag-slot update that runs on
    /// hover, click and drag. The namespace being nil there raised and took the rest of the
    /// handler with it — 7 of 13 addons dead to the touch on this one name.
    #[test]
    fn the_bag_slot_update_runs_to_completion_instead_of_raising() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<String>(
                r#"local frame = { hasItem = true }
                   local glowed = false
                   if frame.hasItem and C_NewItems.IsNewItem(0, 1) then glowed = true end
                   C_NewItems.RemoveNewItem(0, 1)
                   C_NewItems.ClearAll()
                   return tostring(glowed) .. "/reached-the-end""#
            )
            .unwrap(),
            "false/reached-the-end",
            "no glow is the honest answer; raising is not"
        );
    }

    /// `false`, not nil — upstream's return is a boolean, and nil is the one shape a caller's
    /// `== false` could tell apart.
    #[test]
    fn is_new_item_answers_the_boolean_false_rather_than_nil() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<String>("return type(C_NewItems.IsNewItem(0, 1))")
                .unwrap(),
            "boolean"
        );
        assert!(s
            .eval::<bool>("return C_NewItems.IsNewItem(0, 1) == false")
            .unwrap());
        // Arguments that are not numbers are a `false` too, never a raise.
        assert!(s
            .eval::<bool>(r#"return C_NewItems.IsNewItem("x", 1) == false and C_NewItems.IsNewItem() == false"#)
            .unwrap());
    }
}
