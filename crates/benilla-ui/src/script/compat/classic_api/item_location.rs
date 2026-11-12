//! `ItemLocation` and `ItemLocationMixin`: modern WoW's "which slot holds this item" object, the
//! argument every location-keyed `C_Item` reader takes (`compat/classic_api/item.rs`).
//!
//! `item.rs` already accepts the **plain table** an addon builds by hand (`{bagID=, slotIndex=}` /
//! `{equipmentSlotIndex=}`) and its header says why: the mixin is pure Lua sugar over exactly
//! those two fields, so the table is the whole contract. What that header defers — "the mixin
//! itself belongs with `Mixin`/`CreateFromMixins` in the `Lua` namespace" — is this file. The
//! objects it hands out are those same plain tables with the mixin's methods copied on, so every
//! `C_Item` entry point reads them unchanged and nothing in `item.rs` had to learn about this.
//!
//! **Why it is worth a file of its own.** This was by far the largest single error source in a
//! real play session: pfQuest's quest-item watcher (`database.lua:207` and `:216`) walks every bag
//! slot of all five bags and all 19 equipment slots from an `OnUpdate`, so one missing global
//! produced **12,570** `attempt to index global 'ItemLocation'` lines. pfUI reaches for it from
//! three more places (`api/api.lua:502`, `modules/itemclick.lua:31`,
//! `skins/blizzard/mail.lua:44`). Every installed call site spells the constructors with a colon —
//! `ItemLocation:CreateFromBagAndSlot(bag, slot)` — which is also how Blizzard's own
//! `ItemLocation.lua` defines them, so they are defined with `:` here and consume that `self`.
//!
//! **Scope is what has backing, which here means every member.** The mixin is almost entirely
//! field bookkeeping — pure logic with nothing to get wrong — and its one stateful method,
//! `IsValid`, is `C_Item.DoesItemExist(self)`, already built next door.
//! `ItemLocation:ApplyLocationToTooltip` points a tooltip at the location with the stock 1.12
//! setters.
//!
//! A Lua chunk rather than Rust closures, like `color_mixin.rs` and `callback_registry.rs`: the
//! constructors hand out objects that hold methods, and this crate keeps no persistent Lua
//! `Function` handles (the `LUAI_MAXCSTACK` discipline in `script/mod.rs`'s header).

use mlua::Lua;

/// Lua 5.0 (`script/lua50.rs`): no `#`, no varargs in a chunk body. None is needed — every method
/// here takes a fixed argument list, and `CreateFromMixins` is `lua_ext.rs`'s own.
///
/// `GetBagAndSlot`/`GetEquipmentSlot` return **nothing** rather than nil-padding when the location
/// is of the other kind, and it matters to a caller writing
/// `local bag, slot = loc:GetBagAndSlot()` — two nils and no values are the same read, but
/// `if loc:GetBagAndSlot() then` differs from a hardcoded `return nil, nil` only in intent, so the
/// honest spelling is the one that says "this location has no bag and slot".
const ITEM_LOCATION: &str = r#"
ItemLocationMixin = {}

function ItemLocationMixin:Clear()
    self.bagID = nil
    self.slotIndex = nil
    self.equipmentSlotIndex = nil
end

-- The two setters are exclusive: a location is a bag slot or a worn slot, never both. Without the
-- clear, `SetEquipmentSlot` on a location that already held a bag slot would leave both sets of
-- fields populated, and `item.rs`'s `item_loc` reads `equipmentSlotIndex` first — so the stale bag
-- fields would be silently ignored on one path and read on another.
function ItemLocationMixin:SetBagAndSlot(bagID, slotIndex)
    self.bagID = bagID
    self.slotIndex = slotIndex
    self.equipmentSlotIndex = nil
end

function ItemLocationMixin:SetEquipmentSlot(equipmentSlotIndex)
    self.equipmentSlotIndex = equipmentSlotIndex
    self.bagID = nil
    self.slotIndex = nil
end

function ItemLocationMixin:IsBagAndSlot()
    return self.bagID ~= nil and self.slotIndex ~= nil
end

function ItemLocationMixin:IsEquipmentSlot()
    return self.equipmentSlotIndex ~= nil
end

function ItemLocationMixin:HasAnyLocation()
    return self:IsBagAndSlot() or self:IsEquipmentSlot()
end

function ItemLocationMixin:GetBagAndSlot()
    if self:IsBagAndSlot() then
        return self.bagID, self.slotIndex
    end
end

function ItemLocationMixin:GetEquipmentSlot()
    if self:IsEquipmentSlot() then
        return self.equipmentSlotIndex
    end
end

function ItemLocationMixin:IsEqualTo(other)
    if not other then return false end
    return self.bagID == other.bagID
        and self.slotIndex == other.slotIndex
        and self.equipmentSlotIndex == other.equipmentSlotIndex
end

-- A location is valid when something is actually there. `C_Item.DoesItemExist` is the one reader of the same bag/equipment state (`item.rs`), so this
-- cannot disagree with `GetItemName` on the very next line.
function ItemLocationMixin:IsValid()
    return C_Item.DoesItemExist(self)
end

-- Whether this location is that bag slot, or that worn slot. A location of the other kind is
-- neither.
function ItemLocationMixin:IsEqualToBagAndSlot(bagID, slotIndex)
    if not self:IsBagAndSlot() then return false end
    return self.bagID == bagID and self.slotIndex == slotIndex
end

function ItemLocationMixin:IsEqualToEquipmentSlot(equipmentSlotIndex)
    if not self:IsEquipmentSlot() then return false end
    return self.equipmentSlotIndex == equipmentSlotIndex
end

ItemLocation = {}

-- Shows the item at `location` on `tooltip`: a worn slot through `SetInventoryItem`, a bag slot
-- through `SetBagItem`. An empty location leaves the tooltip as it is.
function ItemLocation:ApplyLocationToTooltip(location, tooltip)
    if location:IsEquipmentSlot() then
        tooltip:SetInventoryItem("player", location.equipmentSlotIndex)
    elseif location:IsBagAndSlot() then
        tooltip:SetBagItem(location.bagID, location.slotIndex)
    end
end

function ItemLocation:CreateEmpty()
    return CreateFromMixins(ItemLocationMixin)
end

function ItemLocation:CreateFromBagAndSlot(bagID, slotIndex)
    local location = CreateFromMixins(ItemLocationMixin)
    location:SetBagAndSlot(bagID, slotIndex)
    return location
end

function ItemLocation:CreateFromEquipmentSlot(equipmentSlotIndex)
    local location = CreateFromMixins(ItemLocationMixin)
    location:SetEquipmentSlot(equipmentSlotIndex)
    return location
end
"#;

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.load(ITEM_LOCATION)
        .set_name("benilla:ItemLocation")
        .exec()
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    /// pfQuest's exact two lines (`database.lua:207`, `:216`), which produced 12,570 errors in one
    /// session. The point is that they *run* — an empty bag answers nil, not a raise.
    #[test]
    fn pfquests_bag_and_equipment_walk_runs_instead_of_raising() {
        let s = UiScript::new().unwrap();
        s.run(
            "names = 0 \
             for bag = 4, 0, -1 do \
               for slot = 1, GetContainerNumSlots(bag) do \
                 local itemName = C_Item.GetItemName(ItemLocation:CreateFromBagAndSlot(bag, slot)) \
                 if itemName then names = names + 1 end \
               end \
             end \
             for i = INVSLOT_FIRST_EQUIPPED, INVSLOT_LAST_EQUIPPED do \
               local itemName = C_Item.GetItemName(ItemLocation:CreateFromEquipmentSlot(i)) \
               if itemName then names = names + 1 end \
             end",
        )
        .unwrap();
        assert_eq!(
            s.eval::<i64>("return names").unwrap(),
            0,
            "no session is seeded here, so every slot is empty — the property under test is that \
             the walk completes at all"
        );
    }

    /// The object a constructor hands out must be exactly the table `item.rs`'s `item_loc` reads,
    /// because that reader is the whole contract between the two files. If the mixin ever stored
    /// its slot under a different key this breaks and `GetItemName` goes quietly nil.
    #[test]
    fn the_constructors_write_the_fields_c_item_reads() {
        let s = UiScript::new().unwrap();
        s.run(
            "bagloc = ItemLocation:CreateFromBagAndSlot(2, 7) \
               eqloc = ItemLocation:CreateFromEquipmentSlot(16)",
        )
        .unwrap();
        assert_eq!(s.eval::<i64>("return bagloc.bagID").unwrap(), 2);
        assert_eq!(s.eval::<i64>("return bagloc.slotIndex").unwrap(), 7);
        assert_eq!(
            s.eval::<Option<i64>>("return bagloc.equipmentSlotIndex")
                .unwrap(),
            None,
            "a bag location carries no equipment slot — `item_loc` tests that field first"
        );
        assert_eq!(
            s.eval::<i64>("return eqloc.equipmentSlotIndex").unwrap(),
            16
        );
        assert_eq!(s.eval::<Option<i64>>("return eqloc.bagID").unwrap(), None);
    }

    /// The backpack is bag **0**, so a truthiness test on `bagID` would classify it as "no bag".
    /// `IsBagAndSlot` must compare against nil, which is what pfQuest's `bag = 4, 0, -1` loop
    /// reaches on its last pass.
    #[test]
    fn bag_zero_is_a_bag_and_slot() {
        let s = UiScript::new().unwrap();
        assert!(s
            .eval::<bool>("return ItemLocation:CreateFromBagAndSlot(0, 1):IsBagAndSlot()")
            .unwrap());
        assert!(s
            .eval::<bool>("return ItemLocation:CreateFromBagAndSlot(0, 1):HasAnyLocation()")
            .unwrap());
    }

    #[test]
    fn the_two_kinds_are_exclusive_and_the_predicates_say_which() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<(bool, bool)>(
                "local l = ItemLocation:CreateFromBagAndSlot(1, 2) \
                 return l:IsBagAndSlot(), l:IsEquipmentSlot()"
            )
            .unwrap(),
            (true, false)
        );
        assert_eq!(
            s.eval::<(bool, bool)>(
                "local l = ItemLocation:CreateFromEquipmentSlot(5) \
                 return l:IsBagAndSlot(), l:IsEquipmentSlot()"
            )
            .unwrap(),
            (false, true)
        );
        // Re-pointing a location must not leave the other kind's fields behind.
        assert_eq!(
            s.eval::<(bool, bool)>(
                "local l = ItemLocation:CreateFromBagAndSlot(1, 2) \
                 l:SetEquipmentSlot(5) \
                 return l:IsBagAndSlot(), l:IsEquipmentSlot()"
            )
            .unwrap(),
            (false, true)
        );
    }

    #[test]
    fn the_getters_answer_only_for_their_own_kind() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<(i64, i64)>("return ItemLocation:CreateFromBagAndSlot(3, 11):GetBagAndSlot()")
                .unwrap(),
            (3, 11)
        );
        assert_eq!(
            s.eval::<i64>("return ItemLocation:CreateFromEquipmentSlot(2):GetEquipmentSlot()")
                .unwrap(),
            2
        );
        assert_eq!(
            s.eval::<Option<i64>>("return ItemLocation:CreateFromEquipmentSlot(2):GetBagAndSlot()")
                .unwrap(),
            None,
            "a worn slot has no bag and slot to report"
        );
        assert_eq!(
            s.eval::<Option<i64>>(
                "return ItemLocation:CreateFromBagAndSlot(3, 11):GetEquipmentSlot()"
            )
            .unwrap(),
            None
        );
    }

    #[test]
    fn clear_and_create_empty_hold_no_location() {
        let s = UiScript::new().unwrap();
        assert!(!s
            .eval::<bool>("return ItemLocation:CreateEmpty():HasAnyLocation()")
            .unwrap());
        assert!(!s
            .eval::<bool>(
                "local l = ItemLocation:CreateFromBagAndSlot(1, 2) \
                 l:Clear() \
                 return l:HasAnyLocation()"
            )
            .unwrap());
    }

    #[test]
    fn is_equal_to_compares_the_slot_not_the_table_identity() {
        let s = UiScript::new().unwrap();
        assert!(s
            .eval::<bool>(
                "return ItemLocation:CreateFromBagAndSlot(1, 2) \
                     :IsEqualTo(ItemLocation:CreateFromBagAndSlot(1, 2))"
            )
            .unwrap());
        assert!(!s
            .eval::<bool>(
                "return ItemLocation:CreateFromBagAndSlot(1, 2) \
                     :IsEqualTo(ItemLocation:CreateFromBagAndSlot(1, 3))"
            )
            .unwrap());
        assert!(!s
            .eval::<bool>(
                "return ItemLocation:CreateFromBagAndSlot(1, 2) \
                     :IsEqualTo(ItemLocation:CreateFromEquipmentSlot(1))"
            )
            .unwrap());
        assert!(!s
            .eval::<bool>("return ItemLocation:CreateFromBagAndSlot(1, 2):IsEqualTo(nil)")
            .unwrap());
    }

    /// `IsValid` is `C_Item.DoesItemExist`, so with nothing in the bags it is false — and it must
    /// be false rather than raise, since an addon calls it to decide whether to read on.
    #[test]
    fn is_valid_is_does_item_exist_over_the_same_state() {
        let s = UiScript::new().unwrap();
        assert!(!s
            .eval::<bool>("return ItemLocation:CreateFromBagAndSlot(0, 1):IsValid()")
            .unwrap());
        assert!(!s
            .eval::<bool>("return ItemLocation:CreateEmpty():IsValid()")
            .unwrap());
    }

    /// Each constructor returns a fresh object: pfQuest builds one per bag slot inside a loop, so
    /// a shared singleton would have every reader see the last slot written.
    #[test]
    fn each_constructor_call_returns_its_own_object() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<i64>(
                "local a = ItemLocation:CreateFromBagAndSlot(0, 1) \
                 local b = ItemLocation:CreateFromBagAndSlot(0, 2) \
                 return a.slotIndex",
            )
            .unwrap(),
            1,
            "the second call must not have rewritten the first object"
        );
    }
}
