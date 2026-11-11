//! The part of ClassicAPI's surface written in Lua, over what the Rust modules beside this one
//! install: names that are arithmetic, formatting or a reshaping of an answer the VM already has.
//!
//! One file per topic under `lua/`, run in [`CHUNKS`] order after every Rust `install` of this
//! directory, so a file may read any `C_*` table at load. Nothing from FrameXML exists yet when
//! they run: a file reaches a FrameXML global only inside a function body.
//!
//! The files are written in the grammar the client's own FrameXML is (`arg`-free: varargs are
//! read with `...` and `select`, which the VM has), and each defines its names unconditionally.

use mlua::Lua;

/// `(chunk name, source)`, in load order. A later file may use an earlier file's names at load.
const CHUNKS: &[(&str, &str)] = &[
    (
        "benilla:classic_api/container.lua",
        include_str!("lua/container.lua"),
    ),
    ("benilla:classic_api/item.lua", include_str!("lua/item.lua")),
    (
        "benilla:classic_api/itemutil.lua",
        include_str!("lua/itemutil.lua"),
    ),
    (
        "benilla:classic_api/cast_duration.lua",
        include_str!("lua/cast_duration.lua"),
    ),
];

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    for (name, source) in CHUNKS {
        lua.load(*source).set_name(*name).exec()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::script::{
        ContainerSlot, ContainerState, InvSlotView, ItemSpellView, ItemTemplateView, RecValue,
        UiScript,
    };
    use std::collections::HashMap;

    const HELM: u32 = 12640;
    const SWORD: u32 = 25;
    const SHIELD: u32 = 2129;
    const BANDAGE: u32 = 1251;
    const STONE: u32 = 6948;
    const PLANS: u32 = 12716;

    fn item(name: &str, class: u32, inventory_type: u32, ty: &str, sub: &str) -> ItemTemplateView {
        ItemTemplateView {
            name: name.into(),
            quality: 1,
            class,
            inventory_type,
            item_type: Some(ty.into()),
            item_sub_type: Some(sub.into()),
            icon: Some(format!("Interface\\Icons\\{name}")),
            ..Default::default()
        }
    }

    fn uses(spell_id: u32, trigger: u32) -> ItemSpellView {
        ItemSpellView {
            spell_id,
            trigger,
            ..Default::default()
        }
    }

    /// The link the app's feed writes on a slot once the item's template has arrived.
    fn link(item_id: u32, name: &str) -> Option<String> {
        Some(format!("|cffffffff|Hitem:{item_id}:0:0:0|h[{name}]|h|r"))
    }

    fn worn(item_id: u32, name: &str) -> Option<InvSlotView> {
        Some(InvSlotView {
            item_id,
            count: 1,
            quality: 1,
            name: Some(name.into()),
            link: link(item_id, name),
            ..Default::default()
        })
    }

    /// A helm and a sword worn, a hearthstone and a bandage in the backpack's slots 1 and 5.
    fn seated() -> UiScript {
        let mut s = UiScript::new().unwrap();
        s.set_item_template(HELM, item("Lionheart Helm", 4, 1, "Armor", "Plate"));
        s.set_item_template(
            SWORD,
            item("Worn Shortsword", 2, 13, "Weapon", "One-Handed Swords"),
        );
        s.set_item_template(
            SHIELD,
            item("Large Round Shield", 4, 14, "Armor", "Shields"),
        );
        s.set_item_template(STONE, item("Hearthstone", 15, 0, "Miscellaneous", "Junk"));
        let mut bandage = item("Linen Bandage", 0, 0, "Consumable", "Consumable");
        bandage.item_spells = vec![uses(746, 0)];
        s.set_item_template(BANDAGE, bandage);
        let mut slots: crate::script::InventorySlots = Default::default();
        slots[1] = worn(HELM, "Lionheart Helm");
        slots[16] = worn(SWORD, "Worn Shortsword");
        s.set_inventory_slots(slots);
        let slot = |item_id, name| ContainerSlot {
            item_id,
            count: 1,
            link: link(item_id, name),
            ..Default::default()
        };
        s.set_container(
            0,
            Some(ContainerState {
                name: Some("Backpack".into()),
                num_slots: 16,
                slots: HashMap::from([
                    (1, slot(STONE, "Hearthstone")),
                    (5, slot(BANDAGE, "Linen Bandage")),
                ]),
            }),
        );
        // The keyring's size function is FrameXML's; a stand-in for the walks that reach it.
        s.run("function GetKeyRingSize() return 0 end").unwrap();
        s
    }

    #[test]
    fn the_container_names_alias_the_stock_functions_and_enumerate_the_bags() {
        let s = seated();
        assert!(s
            .eval::<bool>(
                "return C_Container.GetContainerNumSlots == GetContainerNumSlots
                    and C_Container.PickupContainerItem == PickupContainerItem
                    and C_Container.GetContainerNumSlots(Enum.BagIndex.Backpack) == 16"
            )
            .unwrap());
        assert_eq!(
            s.eval::<String>(
                "local b = Enum.BagIndex
                 return table.concat({b.Keyring, b.Bank, b.Backpack, b.Bag_1, b.Bag_4,
                                      b.BankBag_1, b.BankBag_6, NUM_TOTAL_BAG_FRAMES}, ',')"
            )
            .unwrap(),
            "-2,-1,0,1,4,5,10,4"
        );
        assert_eq!(
            s.eval::<(i64, i64)>("return ContainerFrame_GetContainerNumSlots(0)")
                .unwrap(),
            (16, 16)
        );
        s.run("function GetKeyRingSize() return 12 end").unwrap();
        assert_eq!(
            s.eval::<(i64, i64)>("return ContainerFrame_GetContainerNumSlots(-2)")
                .unwrap(),
            (12, 12)
        );
        assert_eq!(
            s.arity("ContainerFrame_GetContainerNumSlots(0)").unwrap(),
            2
        );
        assert!(s.eval::<bool>("return CursorHasMacro() == false").unwrap());
    }

    #[test]
    fn the_bare_predicates_answer_one_or_nil() {
        let s = seated();
        assert!(s
            .eval::<bool>(
                "return IsEquippableItem(12640) == 1 and IsEquippableItem(6948) == nil
                    and IsConsumableItem(6948) == nil
                    and C_Item.IsEquippableItem(12640) == true"
            )
            .unwrap());
        // Two values, each 1 or nil, whatever the namespaced form answered.
        assert_eq!(s.arity("IsUsableItem(6948)").unwrap(), 2);
        assert!(s
            .eval::<bool>(
                "local a, b = IsUsableItem(6948)
                 local c, d = C_Item.IsUsableItem(6948)
                 return (a == 1) == (c == true) and (b == 1) == (d == true)
                    and (a == 1 or a == nil) and (b == 1 or b == nil)"
            )
            .unwrap());
        assert!(s
            .eval::<bool>("return CanDualWield == C_Spell.CanDualWield")
            .unwrap());
    }

    #[test]
    fn a_worn_item_answers_for_its_slot_key_slot_text_class_and_subclass() {
        let mut s = seated();
        s.run(r#"INVTYPE_HEAD = "Head""#).unwrap();
        assert!(s
            .eval::<bool>(
                r#"return IsEquippedItemType("invtype_head") == 1
                    and IsEquippedItemType("HEAD") == 1
                    and IsEquippedItemType("Weapon") == 1
                    and IsEquippedItemType("plate") == 1
                    and IsEquippedItemType("Shields") == nil"#
            )
            .unwrap());
        for bad in ["IsEquippedItemType()", r#"IsEquippedItemType("")"#] {
            let err = s
                .eval::<String>(&format!(
                    "local ok, err = pcall(function() return {bad} end) return tostring(err)"
                ))
                .unwrap();
            assert!(
                err.contains(r#"Usage: IsEquippedItemType("type")"#),
                "{err}"
            );
        }
        // A broken item does not count.
        let mut slots: crate::script::InventorySlots = Default::default();
        slots[1] = Some(InvSlotView {
            durability: Some((0, 100)),
            ..worn(HELM, "Lionheart Helm").unwrap()
        });
        s.set_inventory_slots(slots);
        assert!(s
            .eval::<bool>(r#"return IsEquippedItemType("Plate") == nil"#)
            .unwrap());
    }

    #[test]
    fn dual_wielding_needs_the_skill_and_a_weapon_in_the_off_hand() {
        let mut s = seated();
        let hold = |s: &mut UiScript, id, name| {
            let mut slots: crate::script::InventorySlots = Default::default();
            slots[16] = worn(SWORD, "Worn Shortsword");
            slots[17] = worn(id, name);
            s.set_inventory_slots(slots);
        };
        hold(&mut s, SWORD, "Worn Shortsword");
        assert!(s.eval::<bool>("return IsDualWielding() == false").unwrap());
        // The skill is the learned Dual Wield spell, not the class.
        s.set_player_req_state(crate::script::PlayerReqState {
            can_dual_wield: true,
            ..Default::default()
        });
        assert!(s.eval::<bool>("return IsDualWielding() == true").unwrap());
        hold(&mut s, SHIELD, "Large Round Shield");
        assert!(s.eval::<bool>("return IsDualWielding() == false").unwrap());
    }

    #[test]
    fn an_item_has_the_range_of_its_use_spell() {
        let mut s = seated();
        s.set_spell_rec_probes(
            Box::new(|id, field| (id == 746 && field == "rangeIndex").then_some(RecValue::Int(3))),
            Box::new(|_| None),
        );
        s.set_spell_range_probe(Box::new(|index| (index == 3).then_some((0.0, 15.0, 0))));
        assert!(s
            .eval::<bool>(
                r#"return ItemHasRange(1251) == 1 and C_Item.ItemHasRange("item:1251") == true
                    and ItemHasRange(6948) == nil and C_Item.ItemHasRange(6948) == false
                    and C_Item.ItemHasRange(999999) == false
                    and C_Item.IsItemInRange(6948, "target") == nil
                    and C_Item.IsItemInRange("Linen Bandage", "target") == nil"#
            )
            .unwrap());
        // An uncached item is not asked for.
        assert!(s.take_item_stat_asks().is_empty());
        // The verdict is the spell's own, as a boolean.
        s.run(
            "function IsSpellInRange(spell, unit)
               if spell == 746 and unit == 'target' then return RANGE_ANSWER end
             end",
        )
        .unwrap();
        s.run("RANGE_ANSWER = 1").unwrap();
        assert!(s
            .eval::<bool>(r#"return C_Item.IsItemInRange(1251, "target") == true"#)
            .unwrap());
        s.run("RANGE_ANSWER = 0").unwrap();
        assert!(s
            .eval::<bool>(r#"return C_Item.IsItemInRange(1251, "target") == false"#)
            .unwrap());
        s.run("RANGE_ANSWER = nil").unwrap();
        assert!(s
            .eval::<bool>(r#"return C_Item.IsItemInRange(1251, "target") == nil"#)
            .unwrap());
    }

    #[test]
    fn pickup_item_takes_a_worn_match_before_a_bagged_one() {
        let s = seated();
        // Nothing to find, nothing to parse: the cursor stays empty.
        s.run(r#"C_Item.PickupItem(nil) C_Item.PickupItem("") C_Item.PickupItem(4)"#)
            .unwrap();
        assert!(s.eval::<bool>("return not CursorHasItem()").unwrap());
        assert_eq!(s.arity("C_Item.PickupItem(6948)").unwrap(), 0);
        assert!(s.eval::<bool>("return CursorHasItem()").unwrap());
        // A full cursor is left alone: a second call does not swap.
        s.run(r#"C_Item.PickupItem("lionheart helm")"#).unwrap();
        assert_eq!(
            s.eval::<String>("local kind, id = GetCursorInfo() return kind .. id")
                .unwrap(),
            "item6948"
        );
        s.run("ClearCursor()").unwrap();
        s.run(r#"C_Item.PickupItem("lionheart helm")"#).unwrap();
        assert_eq!(
            s.eval::<String>("local kind, id = GetCursorInfo() return kind .. id")
                .unwrap(),
            "item12640"
        );
    }

    #[test]
    fn a_recipe_is_dressable_when_what_it_teaches_makes_something_worn() {
        let mut s = seated();
        s.set_spell_rec_probes(
            Box::new(|id, field| match (id, field) {
                // An old-style recipe: its use spell's learn effect names the taught spell.
                (500, "effect") => Some(RecValue::Ints(vec![36, 0, 0])),
                (500, "effectTriggerSpell") => Some(RecValue::Ints(vec![501, 0, 0])),
                (501, "effect") => Some(RecValue::Ints(vec![24, 0, 0])),
                (501, "effectItemType") => Some(RecValue::Ints(vec![12640, 0, 0])),
                // One that makes a hearthstone.
                (601, "effect") => Some(RecValue::Ints(vec![24, 0, 0])),
                (601, "effectItemType") => Some(RecValue::Ints(vec![6948, 0, 0])),
                _ => None,
            }),
            Box::new(|_| None),
        );
        let mut plans = item("Plans: Lionheart Helm", 9, 0, "Recipe", "Blacksmithing");
        plans.item_spells = vec![uses(483, 0), uses(501, 6)];
        s.set_item_template(PLANS, plans);
        let mut old = item("Plans: Old Helm", 9, 0, "Recipe", "Blacksmithing");
        old.item_spells = vec![uses(500, 0)];
        s.set_item_template(PLANS + 1, old);
        let mut stone = item("Recipe: Hearthstone", 9, 0, "Recipe", "Alchemy");
        stone.item_spells = vec![uses(483, 0), uses(601, 6)];
        s.set_item_template(PLANS + 2, stone);
        assert!(s
            .eval::<bool>(
                r#"return IsDressableItem(12640) == 1 and IsDressableItem(6948) == nil
                    and IsDressableItem(12716) == 1 and IsDressableItem(12717) == 1
                    and IsDressableItem("Plans: Lionheart Helm") == 1
                    and IsDressableItem(12718) == nil and IsDressableItem(999999) == nil"#
            )
            .unwrap());
        assert!(s.take_item_stat_asks().is_empty());
    }

    #[test]
    fn the_id_companions_read_the_link_and_answer_nil_without_one() {
        let s = seated();
        assert!(s
            .eval::<bool>(
                r#"return GetTradePlayerItemID(1) == nil and GetTradeTargetItemID(1) == nil
                    and GetAuctionItemID("list", 1) == nil"#
            )
            .unwrap());
        s.run(
            r#"function GetTradePlayerItemLink(slot)
                 if slot == 2 then return "|cffffffff|Hitem:2589:0:0:0|h[Linen Cloth]|h|r" end
               end"#,
        )
        .unwrap();
        assert_eq!(
            s.eval::<i64>("return GetTradePlayerItemID(2)").unwrap(),
            2589
        );
    }

    #[test]
    fn item_util_walks_bags_then_worn_slots_and_stops_when_told() {
        let s = seated();
        assert_eq!(
            s.eval::<String>(
                "local seen = {}
                 local stopped = ItemUtil.IterateBagSlots(0, function(loc)
                   local bag, slot = loc:GetBagAndSlot()
                   table.insert(seen, slot)
                 end)
                 return table.concat(seen, ',') .. ' ' .. tostring(stopped)"
            )
            .unwrap(),
            "1,5 false"
        );
        assert!(s
            .eval::<bool>(
                "return ItemUtil.IterateBagSlots(0, function() return true end) == true
                    and ItemUtil.IterateBagSlots(3, function() return true end) == false
                    and ItemUtil.IteratePlayerInventory(function() return true end) == true
                    and ItemUtil.IteratePlayerInventory(function() end) == false"
            )
            .unwrap());
        assert_eq!(
            s.arity("ItemUtil.IterateInventorySlots(1, 19, function() end)")
                .unwrap(),
            0
        );
        assert_eq!(
            s.arity("ItemUtil.IteratePlayerInventoryAndEquipment(function() end)")
                .unwrap(),
            0
        );
        assert_eq!(
            s.eval::<String>(
                "local n, first, both = 0, 0, 0
                 ItemUtil.IterateInventorySlots(1, 19, function() n = n + 1 end)
                 ItemUtil.IterateInventorySlots(1, 19, function() first = first + 1 return true end)
                 ItemUtil.IteratePlayerInventoryAndEquipment(function() both = both + 1 end)
                 return n .. ',' .. first .. ',' .. both"
            )
            .unwrap(),
            "2,1,4"
        );
        assert_eq!(
            s.eval::<String>(
                "return table.concat(ItemUtil.FilterOwnedItems({1, 1251, 12640, 6948}), ',')"
            )
            .unwrap(),
            "1251,6948"
        );
    }

    #[test]
    fn item_util_answers_details_items_and_paper_doll_slots() {
        let s = seated();
        assert_eq!(s.arity("ItemUtil.GetItemDetails(6948, 3)").unwrap(), 5);
        assert!(s
            .eval::<bool>(
                r#"local name, texture, quantity, rarity, link = ItemUtil.GetItemDetails(6948, 3)
                   local _, want = C_Item.GetItemInfo(6948)
                   return name == "Hearthstone" and quantity == 3 and rarity == 1
                      and link == want and texture ~= nil
                      and ItemUtil.GetItemHyperlink(6948) == want"#
            )
            .unwrap());
        assert!(s
            .eval::<bool>(
                "local items = ItemUtil.TransformItemIDsToItems({6948, 1251})
                 local located = ItemUtil.TransformItemLocationsToItems({
                   ItemLocation:CreateFromBagAndSlot(0, 5) })
                 local same = ItemUtil.TransformItemLocationItemsToGUIDItems({
                   ItemLocation:CreateFromBagAndSlot(0, 1) })
                 return table.getn(items) == 2 and items[2]:GetItemID() == 1251
                    and located[1]:GetItemID() == 1251 and same[1]:GetItemID() == 6948
                    and table.getn(ItemUtil.TransformItemGUIDsToItems({})) == 0"
            )
            .unwrap());
        s.run(r#"HEADSLOT = "Head""#).unwrap();
        assert!(s
            .eval::<bool>(
                r#"local worn = ItemUtil.GetValidatedItemLocation(1)
                   return worn ~= nil and C_Item.GetItemID(worn) == 12640
                      and ItemUtil.GetValidatedItemLocation(5) == nil
                      and ItemUtil.GetValidatedItemLocation(nil) == nil
                      and ItemUtil.GetEquipSlotTexture(1) == C_Item.GetItemIcon(worn)
                      and ItemUtil.GetEquipSlotTexture(5)
                          == select(2, C_PaperDollInfo.GetInventorySlotInfoForInvSlot(5))
                      and ItemUtil.GetEquipSlotTexture(5) ~= nil
                      and ItemUtil.GetEmptyEquipSlotTooltip(1) == "Head"
                      and ItemUtil.GetEmptyEquipSlotTooltipForSlotName("HeadSlot") == "Head"
                      and ItemUtil.GetEmptyEquipSlotTooltip(nil) == nil"#
            )
            .unwrap());
        // A bag location is picked up; an equipment location is not.
        s.run("ItemUtil.PickupBagItem(ItemLocation:CreateFromEquipmentSlot(1))")
            .unwrap();
        assert!(s.eval::<bool>("return not CursorHasItem()").unwrap());
        s.run("ItemUtil.PickupBagItem(ItemLocation:CreateFromBagAndSlot(0, 1))")
            .unwrap();
        assert!(s.eval::<bool>("return CursorHasItem()").unwrap());
    }

    #[test]
    fn an_empty_slot_tooltip_names_the_slot_at_the_right_of_the_frame() {
        let s = seated();
        s.run(
            r#"HANDSSLOT, RELICSLOT = "Hands", "Relic"
               CALLS = {}
               local tip = {}
               function tip:SetInventoryItem(unit, slot) return slot == 1 end
               function tip:SetOwner(frame, anchor) table.insert(CALLS, "owner:" .. anchor) end
               function tip:SetText(text) table.insert(CALLS, "text:" .. text) end
               function tip:Show() table.insert(CALLS, "show") end
               TIP = tip
               ItemUtil.DisplayEquipSlotTooltip({}, tip, 1, true)
               ItemUtil.DisplayEquipSlotTooltip({}, tip, 10)"#,
        )
        .unwrap();
        assert_eq!(
            s.eval::<String>("return table.concat(CALLS, ' ')").unwrap(),
            "owner:ANCHOR_RIGHT text:Hands show"
        );
        assert!(s
            .eval::<bool>("return TIP.suppressAutomaticCompareItem == true")
            .unwrap());
    }

    #[test]
    fn a_cast_duration_spans_what_the_info_call_reports_and_is_nothing_while_idle() {
        let s = UiScript::new().unwrap();
        // Idle, and with no duration constructor installed: nothing either way.
        assert_eq!(
            s.eval::<(i64, i64)>(
                "return select('#', UnitCastingDuration('player')), \
                        select('#', UnitChannelDuration('player'))"
            )
            .unwrap(),
            (0, 0)
        );
        for call in ["UnitCastingDuration()", "UnitChannelDuration(5)"] {
            let err = s.run(call).unwrap_err().to_string();
            assert!(
                err.contains(&format!("Usage: {}(unit)", &call[..19])),
                "{err}"
            );
        }
        s.run(
            "C_DurationUtil = { CreateDuration = function() \
               return { SetTimeFromStart = function(self, a, b) self.a = a self.b = b end } \
             end } \
             C_Spell.UnitCastingInfo = function(u) \
               if u == 'target' then return 'Fireball', '', 'tex', 10000, 13500 end \
             end \
             C_Spell.UnitChannelInfo = function(u) \
               if u == 'target' then return 'Blizzard', '', 'tex', 2000, 10000 end \
               if u == 'focus' then return 'Blizzard', '', 'tex', nil, nil end \
             end",
        )
        .unwrap();
        assert_eq!(
            s.eval::<(f64, f64, f64, f64)>(
                "local c, h = UnitCastingDuration('target'), UnitChannelDuration('target') \
                 return c.a, c.b, h.a, h.b"
            )
            .unwrap(),
            (10.0, 3.5, 2.0, 8.0)
        );
        // A channel whose start was not seen has no times, so no span; each call is a new object.
        assert_eq!(
            s.eval::<(i64, i64, bool)>(
                "return select('#', UnitChannelDuration('focus')), \
                        select('#', UnitCastingDuration('player')), \
                        UnitCastingDuration('target') ~= UnitCastingDuration('target')"
            )
            .unwrap(),
            (0, 0, true)
        );
    }
}
