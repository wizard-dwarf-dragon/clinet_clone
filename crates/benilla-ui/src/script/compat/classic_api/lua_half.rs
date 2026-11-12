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
        "benilla:classic_api/tables.lua",
        include_str!("lua/tables.lua"),
    ),
    (
        "benilla:classic_api/strings.lua",
        include_str!("lua/strings.lua"),
    ),
    (
        "benilla:classic_api/textures.lua",
        include_str!("lua/textures.lua"),
    ),
    ("benilla:classic_api/time.lua", include_str!("lua/time.lua")),
    (
        "benilla:classic_api/functions.lua",
        include_str!("lua/functions.lua"),
    ),
    (
        "benilla:classic_api/constants.lua",
        include_str!("lua/constants.lua"),
    ),
    (
        "benilla:classic_api/player_util.lua",
        include_str!("lua/player_util.lua"),
    ),
    ("benilla:classic_api/data.lua", include_str!("lua/data.lua")),
    (
        "benilla:classic_api/geometry.lua",
        include_str!("lua/geometry.lua"),
    ),
    (
        "benilla:classic_api/formatting.lua",
        include_str!("lua/formatting.lua"),
    ),
    (
        "benilla:classic_api/frames.lua",
        include_str!("lua/frames.lua"),
    ),
    (
        "benilla:classic_api/continuables.lua",
        include_str!("lua/continuables.lua"),
    ),
    (
        "benilla:classic_api/vector2d.lua",
        include_str!("lua/vector2d.lua"),
    ),
    (
        "benilla:classic_api/container.lua",
        include_str!("lua/container.lua"),
    ),
    ("benilla:classic_api/item.lua", include_str!("lua/item.lua")),
    (
        "benilla:classic_api/print.lua",
        include_str!("lua/print.lua"),
    ),
    (
        "benilla:classic_api/stat_names.lua",
        include_str!("lua/stat_names.lua"),
    ),
    (
        "benilla:classic_api/interface_options.lua",
        include_str!("lua/interface_options.lua"),
    ),
    (
        "benilla:classic_api/itemutil.lua",
        include_str!("lua/itemutil.lua"),
    ),
    (
        "benilla:classic_api/cast_duration.lua",
        include_str!("lua/cast_duration.lua"),
    ),
    (
        "benilla:classic_api/class.lua",
        include_str!("lua/class.lua"),
    ),
    (
        "benilla:classic_api/group.lua",
        include_str!("lua/group.lua"),
    ),
    (
        "benilla:classic_api/state.lua",
        include_str!("lua/state.lua"),
    ),
    (
        "benilla:classic_api/player_info.lua",
        include_str!("lua/player_info.lua"),
    ),
    (
        "benilla:classic_api/unit_misc.lua",
        include_str!("lua/unit_misc.lua"),
    ),
    (
        "benilla:classic_api/action_bar.lua",
        include_str!("lua/action_bar.lua"),
    ),
    (
        "benilla:classic_api/input.lua",
        include_str!("lua/input.lua"),
    ),
    (
        "benilla:classic_api/social.lua",
        include_str!("lua/social.lua"),
    ),
    (
        "benilla:classic_api/quest.lua",
        include_str!("lua/quest.lua"),
    ),
    (
        "benilla:classic_api/autocomplete.lua",
        include_str!("lua/autocomplete.lua"),
    ),
    (
        "benilla:classic_api/numbers.lua",
        include_str!("lua/numbers.lua"),
    ),
    (
        "benilla:classic_api/duration.lua",
        include_str!("lua/duration.lua"),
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

    /// `InviteUnit`, `UninviteUnit` and `PromoteToLeader` end in the three stock by-name verbs:
    /// a token is turned into its unit's name, a plain name is passed or looked up in the group.
    #[test]
    fn the_group_verbs_send_through_the_stock_by_name_verbs() {
        let s = UiScript::new().unwrap();
        s.run(
            r#"sent = {}
               InviteByName = function(n) table.insert(sent, "invite " .. n) end
               UninviteByName = function(n) table.insert(sent, "uninvite " .. n) end
               PromoteByName = function(n) table.insert(sent, "promote " .. n) end
               local names = { player = "Loader", party1 = "Alice", party2 = "Albert" }
               UnitName = function(u)
                   local l = string.lower(u)
                   if l == "target" or names[l] then return names[l] end
                   error("Unknown unit name: " .. u)
               end
               GetNumPartyMembers = function() return 2 end
               GetNumRaidMembers = function() return 0 end
               function last() return sent[table.getn(sent)] end"#,
        )
        .unwrap();
        let last = |call: &str| -> (Option<String>, i64) {
            s.run(call).unwrap();
            s.eval("return last(), table.getn(sent)").unwrap()
        };
        assert_eq!(last(r#"InviteUnit("Bob")"#), (Some("invite Bob".into()), 1));
        // The player's own name, a non-string and nothing at all send nothing.
        assert_eq!(
            last(r#"InviteUnit("loader") InviteUnit(5) InviteUnit()"#).1,
            1
        );
        assert!(s
            .eval::<bool>(r#"return not pcall(InviteUnit, string.rep("x", 49))"#)
            .unwrap());
        assert_eq!(
            last(r#"UninviteUnit("party1")"#),
            (Some("uninvite Alice".into()), 2)
        );
        // An empty token and an empty string remove nobody.
        assert_eq!(last(r#"UninviteUnit("target") UninviteUnit("")"#).1, 2);
        assert_eq!(
            last(r#"UninviteUnit("Bob")"#),
            (Some("uninvite Bob".into()), 3)
        );
        assert_eq!(
            last(r#"PromoteToLeader("party2")"#),
            (Some("promote Albert".into()), 4)
        );
        assert_eq!(
            last(r#"PromoteToLeader("al")"#),
            (Some("promote Alice".into()), 5)
        );
        assert_eq!(
            last(r#"PromoteToLeader("ALBERT", true)"#),
            (Some("promote Albert".into()), 6)
        );
        assert_eq!(
            last(r#"PromoteToLeader("al", true) PromoteToLeader("zed")"#).1,
            6
        );
        assert!(s
            .eval::<bool>("return not pcall(PromoteToLeader, 5)")
            .unwrap());
        assert_eq!(s.arity(r#"InviteUnit("Bob")"#).unwrap(), 0);
    }

    #[test]
    fn fill_localized_class_list_adds_every_class_and_returns_the_table() {
        use crate::script::ClassInfo;
        let mut s = UiScript::new().unwrap();
        s.set_class_info(
            [(1, "Warrior", "WARRIOR"), (11, "Druid", "DRUID")]
                .into_iter()
                .map(|(id, name, file)| {
                    (
                        id,
                        ClassInfo {
                            name: name.into(),
                            class_file: file.into(),
                        },
                    )
                })
                .collect(),
        );
        assert!(s
            .eval::<bool>(
                r#"local t = { keep = 1 }
                   local r = FillLocalizedClassList(t, true)
                   return r == t and t.keep == 1 and t.WARRIOR == "Warrior" and t.DRUID == "Druid"
                      and not pcall(FillLocalizedClassList)"#
            )
            .unwrap());
    }

    /// The stance-bar index: the active button, one past the bar for a form with no button, and
    /// 0 under `requireForm` when the active button is no shapeshift form.
    #[test]
    fn get_shapeshift_form_is_the_active_stance_bar_index() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<(i64, i64)>("return GetShapeshiftForm(), GetShapeshiftForm(true)")
                .unwrap(),
            (0, 0)
        );
        s.run(
            r#"form, active = 17, 2
               GetShapeshiftFormID = function() return form end
               GetNumShapeshiftForms = function() return 3 end
               GetShapeshiftFormInfo = function(i) return "icon", "name", i == active and 1 or nil end"#,
        )
        .unwrap();
        assert_eq!(s.eval::<i64>("return GetShapeshiftForm()").unwrap(), 2);
        assert_eq!(
            s.eval::<i64>("active = 0 return GetShapeshiftForm()")
                .unwrap(),
            4
        );
        assert_eq!(
            s.eval::<(i64, i64, i64)>(
                "form = 0 local none = GetShapeshiftForm() active = 1 \
                 return none, GetShapeshiftForm(), GetShapeshiftForm(true)"
            )
            .unwrap(),
            (0, 1, 0)
        );
    }

    #[test]
    fn the_pet_attack_slot_and_the_stable_window_answer_booleans() {
        let mut s = UiScript::new().unwrap();
        assert!(s
            .eval::<bool>(
                r#"return IsPetAttackAction(1) == false and not pcall(IsPetAttackAction, "x")
                      and IsAtStableMaster() == false"#
            )
            .unwrap());
        s.run(
            r#"UnitExists = function(u) return u == "pet" and 1 or nil end
               GetPetActionInfo = function(i)
                   if i == 1 then return "PET_ACTION_ATTACK", "", "PET_ATTACK_TEXTURE", 1 end
                   return "Bite"
               end"#,
        )
        .unwrap();
        assert!(s
            .eval::<bool>(
                "return IsPetAttackAction(1) == true and IsPetAttackAction(2) == false \
                 and IsPetAttackAction(0) == false and IsPetAttackAction(11) == false"
            )
            .unwrap());
        s.fire_event("PET_STABLE_SHOW", vec![]);
        assert!(s.eval::<bool>("return IsAtStableMaster() == true").unwrap());
        s.fire_event("PET_STABLE_CLOSED", vec![]);
        assert!(s
            .eval::<bool>("return IsAtStableMaster() == false")
            .unwrap());
        assert!(s.take_errors().is_empty());
    }

    /// The mirror timers follow their events: a start fills the slot, the progress runs on the
    /// clock from there, a pause holds it, a stop and a world leave empty it.
    #[test]
    fn the_mirror_timers_are_kept_from_their_events() {
        use crate::script::ScriptValue as V;
        let mut s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<(String, i64, i64, i64, i64, String, i64)>("return GetMirrorTimerInfo(2)")
                .unwrap(),
            ("UNKNOWN".into(), 0, 0, 0, 0, String::new(), 0)
        );
        assert_eq!(s.arity("GetMirrorTimerInfo(2)").unwrap(), 7);
        assert_eq!(s.arity("GetMirrorTimerInfo(0)").unwrap(), 0);
        assert_eq!(s.arity("GetMirrorTimerInfo(4)").unwrap(), 0);
        assert!(s
            .eval::<bool>(
                r#"return GetMirrorTimerProgress("breath") == 0
                      and GetMirrorTimerProgress("nope") == nil"#
            )
            .unwrap());
        assert_eq!(s.arity(r#"GetMirrorTimerProgress("nope")"#).unwrap(), 1);

        s.run("now = 100 GetTime = function() return now end")
            .unwrap();
        let start = |s: &mut UiScript, kind: &str, value: i64, paused: i64| {
            s.fire_event(
                "MIRROR_TIMER_START",
                vec![
                    V::Str(kind.into()),
                    V::Int(value),
                    V::Int(60000),
                    V::Int(-1),
                    V::Int(paused),
                    V::Str("Breath".into()),
                ],
            );
        };
        start(&mut s, "BREATH", 60000, 0);
        assert_eq!(
            s.eval::<(String, i64, i64, i64, i64, String, i64)>("return GetMirrorTimerInfo(2)")
                .unwrap(),
            ("BREATH".into(), 60000, 60000, -1, 0, "Breath".into(), 0)
        );
        assert_eq!(
            s.eval::<f64>(r#"now = 102.5 return GetMirrorTimerProgress("Breath")"#)
                .unwrap(),
            57500.0
        );
        // A pause holds the bar where it stands, and a resume runs on from there.
        s.fire_event(
            "MIRROR_TIMER_PAUSE",
            vec![V::Str("BREATH".into()), V::Int(1)],
        );
        assert_eq!(
            s.eval::<(f64, i64)>(
                r#"now = 110 return GetMirrorTimerProgress("BREATH"), (select(5, GetMirrorTimerInfo(2)))"#
            )
            .unwrap(),
            (57500.0, 1)
        );
        s.fire_event(
            "MIRROR_TIMER_PAUSE",
            vec![V::Str("BREATH".into()), V::Int(0)],
        );
        assert_eq!(
            s.eval::<f64>(r#"now = 111 return GetMirrorTimerProgress("BREATH")"#)
                .unwrap(),
            56500.0
        );
        // A start that arrives paused reads its own value.
        start(&mut s, "BREATH", 30000, 1);
        assert_eq!(
            s.eval::<f64>(r#"now = 120 return GetMirrorTimerProgress("BREATH")"#)
                .unwrap(),
            30000.0
        );
        s.fire_event("MIRROR_TIMER_STOP", vec![V::Str("BREATH".into())]);
        assert_eq!(
            s.eval::<f64>(r#"return GetMirrorTimerProgress("BREATH")"#)
                .unwrap(),
            0.0
        );
        start(&mut s, "EXHAUSTION", 1000, 0);
        s.fire_event("PLAYER_LEAVING_WORLD", vec![]);
        assert_eq!(
            s.eval::<String>("return (GetMirrorTimerInfo(1))").unwrap(),
            "UNKNOWN"
        );
        assert!(s.take_errors().is_empty());
    }

    #[test]
    fn a_guid_string_is_classified_by_its_high_word() {
        let s = UiScript::new().unwrap();
        assert!(s
            .eval::<bool>(
                r#"local P = C_PlayerInfo
                   return P.GUIDIsPlayer("0x0000000000000005") == true
                      and P.GUIDIsPlayer("0x00000005") == true
                      and P.GUIDIsPlayer("0x0000000000000000") == false
                      and P.GUIDIsPlayer("garbage") == false
                      and P.GUIDIsPlayer(nil) == false and P.GUIDIsPlayer(5) == false
                      and P.GUIDIsCreature("0xF130001234000001") == true
                      and P.GUIDIsCreature("0xf130001234000001") == true
                      and P.GUIDIsCreature("0x0000000000000005") == false
                      and P.GUIDIsPet("0xF140001234000001") == true
                      and P.GUIDIsGameObject("0xF110001234000001") == true
                      and P.GUIDIsGameObject("0xF130001234000001") == false"#
            )
            .unwrap());
    }

    /// A location names its player by token or by GUID; each reader answers nil for a unit that
    /// is not there and for a location of another kind.
    #[test]
    fn the_player_location_readers_resolve_unit_and_guid_locations() {
        use crate::script::{ClassInfo, RaceInfo, UnitState};
        let mut s = UiScript::new().unwrap();
        s.set_class_info(
            [(
                8,
                ClassInfo {
                    name: "Mage".into(),
                    class_file: "MAGE".into(),
                },
            )]
            .into_iter()
            .collect(),
        );
        s.set_race_info(
            [(
                7,
                RaceInfo {
                    name: "Gnome".into(),
                    client_file_string: "Gnome".into(),
                    faction_group: None,
                },
            )]
            .into_iter()
            .collect(),
        );
        s.set_unit(
            "target",
            Some(UnitState {
                exists: true,
                is_player: true,
                guid: 0x0777,
                name: Some("Bob".into()),
                class: Some("Mage".into()),
                class_file: Some("MAGE".into()),
                race: Some("Gnome".into()),
                race_file: Some("Gnome".into()),
                sex: 3,
                ..Default::default()
            }),
        );
        for loc in [
            r#"{ unit = "target" }"#,
            r#"{ guid = "0x0000000000000777" }"#,
        ] {
            assert_eq!(
                s.eval::<(String, String, String, i64, i64, i64)>(&format!(
                    "local loc = {loc} local P = C_PlayerInfo \
                     local class, file, id = P.GetClass(loc) \
                     return P.GetName(loc), class, file, id, P.GetRace(loc), P.GetSex(loc)"
                ))
                .unwrap(),
                ("Bob".into(), "Mage".into(), "MAGE".into(), 8, 7, 3),
                "{loc}"
            );
        }
        assert!(s
            .eval::<bool>(
                r#"local P = C_PlayerInfo
                   local gone = { unit = "mouseover" }
                   return P.GetName(gone) == nil and P.GetClass(gone) == nil
                      and P.GetRace(gone) == nil and P.GetSex(gone) == nil
                      and P.GetName({ chatLineID = 4 }) == nil and P.GetName() == nil
                      and P.IsConnected() == true
                      and P.IsConnected({ chatLineID = 4 }) == nil
                      and P.IsConnected(gone) == false
                      and not pcall(P.GetName, { unit = "garbage" })"#
            )
            .unwrap());
    }

    #[test]
    fn unit_name_from_guid_reads_a_live_unit_then_the_remembered_names() {
        use crate::script::UnitState;
        let mut s = UiScript::new().unwrap();
        s.set_unit(
            "target",
            Some(UnitState {
                exists: true,
                is_player: true,
                guid: 0x0777,
                name: Some("Bob".into()),
                ..Default::default()
            }),
        );
        assert_eq!(
            s.eval::<(String, String)>(r#"return UnitNameFromGUID("0x0000000000000777")"#)
                .unwrap(),
            ("Bob".into(), String::new())
        );
        assert!(s
            .eval::<bool>(
                r#"C_PlayerCache.RememberPlayer("0x0000000000000999", "Carol", "MAGE")
                   local name, realm = UnitNameFromGUID("0x0000000000000999")
                   return name == "Carol" and realm == ""
                      and UnitNameFromGUID("0x0000000000000555") == nil
                      and UnitNameFromGUID("garbage") == nil
                      and not pcall(UnitNameFromGUID, 5)"#
            )
            .unwrap());
    }

    /// The selection ladder over mocked relations: creatures by reaction, players by who may
    /// attack whom, and the extended palette's party, friend and dead-creature rows.
    #[test]
    fn the_selection_type_follows_reaction_for_creatures_and_attackability_for_players() {
        let s = UiScript::new().unwrap();
        // No unit behind the token, and a string that is no token: the player colour.
        assert_eq!(
            s.eval::<(i64, i64, f64, f64, f64, f64)>(
                r#"return UnitSelectionType("garbage"), UnitSelectionType("target", true),
                          UnitSelectionColor("garbage")"#
            )
            .unwrap(),
            (4, 5, 0.0, 0.0, 1.0, 1.0)
        );
        assert!(s
            .eval::<bool>("return not pcall(UnitSelectionType, 1)")
            .unwrap());
        s.run(
            r#"local U = {
                   player   = { pc = 1, isplayer = 1, name = "Loader" },
                   hostile  = { react = 2, hp = 50 },
                   wary     = { react = 3, hp = 50 },
                   neutral  = { react = 4, hp = 50 },
                   friendly = { react = 5, hp = 50 },
                   corpse   = { react = 2, hp = 0 },
                   enemy    = { pc = 1, isplayer = 1, attacks = 1, attackable = 1 },
                   guarded  = { pc = 1, isplayer = 1, attacks = 1 },
                   dueller  = { pc = 1, isplayer = 1, attackable = 1 },
                   flagged  = { pc = 1, isplayer = 1, pvp = 1 },
                   mate     = { pc = 1, isplayer = 1, party = 1 },
                   matepvp  = { pc = 1, isplayer = 1, party = 1, pvp = 1 },
                   friend   = { pc = 1, isplayer = 1, name = "Carol" },
                   faraway  = { pc = 1, isplayer = 1, party = 1, hidden = 1 },
               }
               local function get(u, k)
                   local row = U[u]
                   if not row then error("Unknown unit name: " .. u) end
                   return row[k]
               end
               UnitIsPVP = function(u) return get(u, "pvp") end
               UnitIsVisible = function(u) return not get(u, "hidden") and 1 or nil end
               UnitIsUnit = function(a, b) return a == b and 1 or nil end
               UnitExists = function(u) return U[u] and 1 or nil end
               UnitInParty = function(u) return get(u, "party") end
               UnitIsPlayer = function(u) return get(u, "isplayer") end
               UnitName = function(u) return get(u, "name") end
               UnitPlayerControlled = function(u) return get(u, "pc") end
               UnitHealth = function(u) return get(u, "hp") or 100 end
               UnitReaction = function(u) return get(u, "react") end
               UnitCanAttack = function(a, b)
                   if b == "player" then return get(a, "attacks") end
                   return get(b, "attackable")
               end
               GetNumFriends = function() return 1 end
               GetFriendInfo = function() return "Carol" end"#,
        )
        .unwrap();
        for (unit, plain, extended) in [
            ("player", 4, 5),
            ("hostile", 0, 0),
            ("wary", 1, 1),
            ("neutral", 2, 2),
            ("friendly", 3, 3),
            ("corpse", 0, 9),
            ("enemy", 0, 0),
            ("guarded", 4, 5),
            ("dueller", 2, 2),
            ("flagged", 3, 3),
            ("mate", 4, 6),
            ("matepvp", 3, 7),
            ("friend", 4, 8),
            ("faraway", 4, 6),
        ] {
            assert_eq!(
                s.eval::<(i64, i64)>(&format!(
                    r#"return UnitSelectionType("{unit}"), UnitSelectionType("{unit}", true)"#
                ))
                .unwrap(),
                (plain, extended),
                "{unit}"
            );
        }
        assert_eq!(
            s.eval::<(f64, f64, f64, f64)>(r#"return UnitSelectionColor("friendly")"#)
                .unwrap(),
            (0.0, 1.0, 0.0, 1.0)
        );
    }

    #[test]
    fn raid_icon_eligibility_and_guild_membership_combine_the_stock_relations() {
        use crate::script::UnitState;
        let mut s = UiScript::new().unwrap();
        s.set_unit(
            "player",
            Some(UnitState {
                exists: true,
                is_player: true,
                guid: 0x0777,
                name: Some("Loader".into()),
                ..Default::default()
            }),
        );
        assert!(s
            .eval::<bool>(
                r#"return CanBeRaidTarget("player") == true and CanBeRaidTarget("target") == false
                      and not pcall(CanBeRaidTarget, 5)
                      and UnitIsInMyGuild("player") == nil and UnitIsInMyGuild("Bob") == nil
                      and UnitIsInMyGuild(5) == nil"#
            )
            .unwrap());
        s.run(
            r#"local guilds = { player = "Octo", target = "Octo", mouseover = "Other" }
               GetGuildInfo = function(u) return guilds[u] end
               UnitIsPlayer = function(u) return guilds[u] and 1 or nil end
               local names = { player = "Loader", target = "Bob", mouseover = "Eve", party1 = "Dan" }
               UnitName = function(u)
                   if names[u] then return names[u] end
                   if u == "pet" then return nil end
                   error("Unknown unit name: " .. u)
               end
               GetNumGuildMembers = function() return 2 end
               GetGuildRosterInfo = function(i) return i == 1 and "Dan" or "Zoe" end"#,
        )
        .unwrap();
        assert!(s
            .eval::<bool>(
                r#"return UnitIsInMyGuild("player") == 1 and UnitIsInMyGuild("target") == 1
                      and UnitIsInMyGuild("mouseover") == nil
                      and UnitIsInMyGuild("party1") == 1
                      and UnitIsInMyGuild("pet") == nil
                      and UnitIsInMyGuild("zoe") == 1 and UnitIsInMyGuild("Nobody") == nil"#
            )
            .unwrap());
    }

    /// Runs a block of Lua assertions; a failed `assert` is the test's failure, with its line.
    fn holds(s: &UiScript, body: &str) {
        s.run(body).unwrap();
    }

    #[test]
    fn action_bar_reads_follow_the_slot_kind() {
        use crate::script::action::{ACTION_KIND_ITEM, ACTION_KIND_MACRO, ACTION_KIND_SPELL};
        use crate::script::ActionSlot;

        let mut s = UiScript::new().unwrap();
        let slot = |kind, action| {
            Some(ActionSlot {
                kind,
                action,
                ..Default::default()
            })
        };
        s.set_action(1, slot(ACTION_KIND_SPELL, 100));
        s.set_action(7, slot(ACTION_KIND_ITEM, BANDAGE));
        s.set_action(8, slot(ACTION_KIND_ITEM, SWORD));
        s.set_action(9, slot(ACTION_KIND_MACRO, 1));
        s.set_action(40, slot(ACTION_KIND_SPELL, 100));
        s.set_item_template(
            BANDAGE,
            ItemTemplateView {
                name: "Linen Bandage".into(),
                stackable: 20,
                item_spells: vec![uses(746, 0)],
                ..Default::default()
            },
        );
        s.set_item_template(
            SWORD,
            ItemTemplateView {
                name: "Worn Shortsword".into(),
                stackable: 1,
                ..Default::default()
            },
        );
        s.set_macro_bound_spells([(1u32, 2687u32)].into_iter().collect());
        s.set_macro_bound_items([(1u32, BANDAGE)].into_iter().collect());
        holds(
            &s,
            r##"local function count(...) return select("#", ...) end
            assert(IsItemAction(7) == 1 and IsItemAction(1) == nil and IsItemAction(2) == nil)
            assert(IsItemAction(0) == nil and IsItemAction(121) == nil and count(IsItemAction(1)) == 1)
            local ok, err = pcall(IsItemAction, "x")
            assert(not ok and tostring(err) == "Usage: IsItemAction(slot)")
            assert(HasBonusActionBar() == nil and count(HasBonusActionBar()) == 1)
            assert(C_ActionBar.ShouldShowKeyring() == true)
            -- A stack of bandages stacks, a sword does not, and a macro answers for what it shows.
            assert(IsStackableAction(7) == 1 and C_ActionBar.IsStackableAction(7) == true)
            assert(IsStackableAction(8) == nil and C_ActionBar.IsStackableAction(8) == false)
            assert(IsStackableAction(9) == 1 and C_ActionBar.IsStackableAction(9) == true)
            assert(IsStackableAction(1) == nil and C_ActionBar.IsStackableAction(500) == false)
            assert(not pcall(IsStackableAction) and not pcall(C_ActionBar.IsStackableAction, "1"))
            -- GetSpell: the spell, the macro's shown spell, the item's use spell, else 0.
            assert(C_ActionBar.GetSpell(1) == 100 and C_ActionBar.GetSpell(7) == 746)
            assert(C_ActionBar.GetSpell(8) == 0 and C_ActionBar.GetSpell(2) == 0)
            assert(C_ActionBar.GetSpell(500) == 0 and not pcall(C_ActionBar.GetSpell))"##,
        );
    }

    #[test]
    fn spell_buttons_are_found_by_id_link_or_book_name_and_only_as_the_spell_itself() {
        use crate::script::action::{ACTION_KIND_MACRO, ACTION_KIND_SPELL};
        use crate::script::ActionSlot;

        let mut s = UiScript::new().unwrap();
        let slot = |kind, action| {
            Some(ActionSlot {
                kind,
                action,
                ..Default::default()
            })
        };
        s.set_action(1, slot(ACTION_KIND_SPELL, 100));
        s.set_action(9, slot(ACTION_KIND_MACRO, 1));
        s.set_action(40, slot(ACTION_KIND_SPELL, 100));
        s.set_macro_bound_spells([(1u32, 100u32)].into_iter().collect());
        holds(
            &s,
            r##"local function count(...) return select("#", ...) end
            -- The book: Charge rank 1 is spell 100, Bear Form is 5487, Growl is the pet's 2649.
            local book = { ["charge"] = 100, ["charge(rank 1)"] = 100, ["bear form"] = 5487,
                           ["growl"] = 2649 }
            local names = { [100] = "Charge", [5487] = "Bear Form", [2649] = "Growl" }
            GetSpellInfo = function(spell)
                local id = tonumber(spell) or book[string.lower(spell)]
                if not names[id] then return nil end
                return names[id], "", "tex", 0, 0, 0, 0, 0, 0, id
            end
            local t = C_ActionBar.FindSpellActionButtons(100)
            assert(table.getn(t) == 2 and t[1] == 1 and t[2] == 40)
            assert(count(C_ActionBar.FindSpellActionButtons(99999)) == 0)
            assert(count(C_ActionBar.FindSpellActionButtons(nil)) == 0)
            assert(C_ActionBar.FindSpellActionButtons(100, Enum.ActionBarSet.Gamepad) == nil)
            assert(C_ActionBar.FindSpellActionButtons(100, Enum.ActionBarSet.Mkb)[1] == 1)
            assert(C_ActionBar.FindSpellActionButtons(100, Enum.ActionBarSet.All)[2] == 40)
            assert(C_ActionBar.FindSpellActionButtons("Charge")[1] == 1)
            assert(C_ActionBar.FindSpellActionButtons("charge(rank 1)")[1] == 1)
            assert(C_ActionBar.FindSpellActionButtons("Charge(Rank 2)") == nil)
            assert(C_ActionBar.HasSpellActionButtons(100) == true)
            assert(C_ActionBar.HasSpellActionButtons(101) == false)
            assert(C_ActionBar.HasSpellActionButtons(100, 2) == false)
            -- The other two bars carry names: a form on the shapeshift bar, a spell on the pet's.
            assert(C_ActionBar.IsOnBarOrSpecialBar("Charge") == true)
            assert(C_ActionBar.IsOnBarOrSpecialBar(nil) == false)
            assert(C_ActionBar.IsOnBarOrSpecialBar(5487) == false)
            GetNumShapeshiftForms = function() return 1 end
            GetShapeshiftFormInfo = function() return "tex", "Bear Form", nil, 1 end
            assert(C_ActionBar.IsOnBarOrSpecialBar(5487) == true)
            assert(C_ActionBar.IsOnBarOrSpecialBar("Growl") == false)
            PetHasActionBar = function() return 1 end
            GetPetActionInfo = function(i)
                if i == 1 then return "PET_ACTION_ATTACK", nil, "tex", 1 end
                if i == 4 then return "Growl", "Rank 1", "tex" end
            end
            assert(C_ActionBar.IsOnBarOrSpecialBar("Growl") == true)
            assert(C_ActionBar.IsOnBarOrSpecialBar(2649, Enum.ActionBarSet.Gamepad) == true)
            -- #showtooltip is a line of its own; #show alone, or the word mid-line, is not it.
            local bodies = { "#showtooltip Charge\n/cast Charge", "/cast Charge\n# showtooltip",
                             "#show Charge\n/cast Charge", "/cast Charge\r\n  #ShowTooltip" }
            local expect = { true, false, false, true }
            for i = 1, 4 do
                GetMacroInfo = function() return "m", "tex", bodies[i] end
                assert(C_ActionBar.IsMacroActionWithShowTooltip(9) == expect[i], i)
            end
            assert(C_ActionBar.IsMacroActionWithShowTooltip(1) == false)
            assert(C_ActionBar.IsMacroActionWithShowTooltip(500) == false)"##,
        );
    }

    #[test]
    fn mouse_names_and_protected_calls() {
        let s = UiScript::new().unwrap();
        holds(
            &s,
            r##"local function count(...) return select("#", ...) end
            assert(GetMouseButtonName(1) == "LeftButton" and GetMouseButtonName(2) == "RightButton")
            assert(GetMouseButtonName(3) == "MiddleButton" and GetMouseButtonName(5) == "Button5")
            assert(GetMouseButtonName(9) == "UNKNOWN" and GetMouseButtonName(0) == "UNKNOWN")
            assert(GetMouseButtonName("Foo") == "Foo" and GetMouseButtonName(nil) == nil)
            assert(GetMouseButtonName({}) == nil)
            local foci = GetMouseFoci()
            assert(type(foci) == "table" and foci[1] == GetMouseFocus())
            local seen
            local old = geterrorhandler()
            seterrorhandler(function(e) seen = tostring(e) end)
            local o = { m = function(self, a, b) return self, a, b, nil end,
                        bad = function() error("boom", 0) end }
            local a, b, c = securecallmethod(o, "m", 1, 2)
            assert(count(securecallmethod(o, "m", 1, 2)) == 4 and a == o and b == 1 and c == 2)
            assert(count(securecallmethod(o, "bad")) == 0 and seen == "boom")
            seen = nil
            assert(count(securecallmethod(o, "missing")) == 0 and seen ~= nil)
            seen = nil
            assert(count(securecallmethod(5, "x")) == 0 and seen ~= nil)
            -- A method reached only through a metatable is not found.
            local mo = setmetatable({}, { __index = { m = function() return 1 end } })
            seen = nil
            assert(count(securecallmethod(mo, "m")) == 0 and seen ~= nil)
            local sum, calls = 0, 0
            seen = nil
            assert(count(secureexecuterange({ a = 1, b = 2, c = 3 }, function(k, v, extra)
                calls = calls + 1
                if k == "b" then error("mid", 0) end
                sum = sum + v + extra
            end, 10)) == 0)
            assert(calls == 3 and sum == 24 and seen == "mid")
            assert(count(secureexecuterange(nil, function() end)) == 0)
            seterrorhandler(old)"##,
        );
    }

    #[test]
    fn away_flags_friend_toggle_gossip_counts_and_header_sweeps() {
        let s = UiScript::new().unwrap();
        holds(
            &s,
            r##"local function count(...) return select("#", ...) end
            assert(IsChatAFK() == false and IsChatDND() == false)
            UnitIsAFK = function(u) return u == "player" and 1 or nil end
            assert(IsChatAFK() == true and IsChatDND() == false)
            assert(GetNumGossipOptions() == 0 and GetNumGossipAvailableQuests() == 0)
            assert(GetNumGossipActiveQuests() == 0 and count(GetNumGossipOptions()) == 1)

            local list = { "Sarahnity", "Bob" }
            local added, removed = {}, {}
            GetNumFriends = function() return table.getn(list) end
            GetFriendInfo = function(i) return list[i], 60, "Druid", "Stratholme", 1 end
            AddFriend = function(n) table.insert(added, n) end
            RemoveFriend = function(n) table.insert(removed, n) end
            assert(count(AddOrRemoveFriend("bob")) == 0)
            assert(removed[1] == "Bob" and table.getn(added) == 0)
            AddOrRemoveFriend("Carl", "tank")
            assert(added[1] == "Carl" and table.getn(removed) == 1)
            AddOrRemoveFriend(nil) AddOrRemoveFriend({}) AddOrRemoveFriend(7)
            assert(table.getn(added) == 1 and table.getn(removed) == 1)

            -- The real list is empty here: neither sweep raises.
            ExpandAllFactionHeaders() CollapseAllFactionHeaders()
            local rows = {
                { "Alliance", true, { "Stormwind", "Ironforge" } },
                { "Other", false, { "Ravenholdt" } },
            }
            local function flat()
                local out = {}
                for _, h in ipairs(rows) do
                    table.insert(out, { h[1], true, h[2], h })
                    if not h[2] then
                        for _, c in ipairs(h[3]) do table.insert(out, { c, false, false }) end
                    end
                end
                return out
            end
            GetNumFactions = function() return table.getn(flat()) end
            GetFactionInfo = function(i)
                local r = flat()[i]
                if not r then return end
                return r[1], "", 4, 0, 1, 0, nil, nil, r[2] and 1 or nil, r[3] and 1 or nil
            end
            ExpandFactionHeader = function(i) flat()[i][4][2] = false end
            CollapseFactionHeader = function(i) flat()[i][4][2] = true end
            ExpandAllFactionHeaders()
            assert(GetNumFactions() == 5 and not rows[1][2] and not rows[2][2])
            CollapseAllFactionHeaders()
            assert(GetNumFactions() == 2 and rows[1][2] and rows[2][2])
            assert(count(CollapseAllFactionHeaders()) == 0)"##,
        );
    }

    #[test]
    fn completion_text_is_the_objectives_paragraph_of_a_loaded_quest_row() {
        let s = UiScript::new().unwrap();
        holds(
            &s,
            r##"local function count(...) return select("#", ...) end
            assert(count(GetQuestLogCompletionText(1)) == 0 and count(GetQuestLogCompletionText()) == 0)
            -- Row 1 a header, row 2 quest 62 with its text, row 3 quest 63 without.
            local ids = { 0, 62, 63 }
            local selected = 0
            C_QuestLog.GetQuestIDForLogIndex = function(i) return ids[i] end
            C_QuestLog.GetQuestDetails = function(id)
                if id == 62 then return { objectives = "Explore the mine." } end
                if id == 63 then return { objectives = "" } end
            end
            GetQuestLogSelection = function() return selected end
            assert(GetQuestLogCompletionText(2) == "Explore the mine.")
            assert(count(GetQuestLogCompletionText(1)) == 0 and count(GetQuestLogCompletionText(3)) == 0)
            assert(count(GetQuestLogCompletionText(99)) == 0 and count(GetQuestLogCompletionText()) == 0)
            selected = 2
            assert(GetQuestLogCompletionText() == "Explore the mine.")"##,
        );
    }

    #[test]
    fn autocomplete_merges_the_lists_filters_by_flag_and_orders_by_recency_then_name() {
        use crate::script::ScriptValue;

        let mut s = UiScript::new().unwrap();
        holds(
            &s,
            r##"ALL = 0xFFFF
            assert(table.getn(C_AutoComplete.GetAutoCompleteResults("a", 10, 1, false, ALL, 0)) == 0)
            assert(C_AutoComplete.IsRecognizedName("Nobody", ALL, 0) == false)
            assert(select("#", C_AutoComplete.GetAutoCompletePresenceID("x")) == 1)
            assert(C_AutoComplete.GetAutoCompletePresenceID("x") == nil)
            assert(next(C_AutoComplete.GetAutoCompleteRealms()) == nil)
            local ok, err = pcall(C_AutoComplete.GetAutoCompleteResults, "a", 1, 1, false, nil, 0)
            assert(not ok and string.find(tostring(err), "^Usage: C_AutoComplete.GetAutoCompleteResults"))
            assert(not pcall(C_AutoComplete.IsRecognizedName, "a"))

            local friends = { { "Anna", 1 }, { "Bert", nil }, { "Loader", 1 } }
            local guild = { { "Anna", nil }, { "Andy", 1 }, { "Zed", nil } }
            GetNumFriends = function() return table.getn(friends) end
            GetFriendInfo = function(i) local f = friends[i] return f[1], 60, "Mage", "Zone", f[2] end
            IsInGuild = function() return 1 end
            GetNumGuildMembers = function() return table.getn(guild) end
            GetGuildRosterInfo = function(i)
                local m = guild[i]
                return m[1], "Rank", 1, 60, "Mage", "Zone", "", "", m[2]
            end
            GetNumPartyMembers = function() return 1 end
            GetNumRaidMembers = function() return 0 end
            UnitName = function(u) return u == "party1" and "Anton" or "Loader" end
            UnitIsConnected = function(u) return u == "party1" and 1 or nil end
            local switches = {}
            GetCVar = function(name) return switches[name] end
            function Switch(name, value) switches[name] = value end
            function Names(t)
                local out = ""
                for _, e in ipairs(t) do out = out .. e.name .. ":" .. e.priority .. " " end
                return out
            end"##,
        );
        // Two whisper partners this session: Amy, then Andy, who is therefore the more recent.
        let whisper = |text: &str, who: &str| {
            vec![
                ScriptValue::Str(text.to_string()),
                ScriptValue::Str(who.to_string()),
            ]
        };
        s.fire_event("CHAT_MSG_WHISPER", whisper("hi", "Amy"));
        s.fire_event("CHAT_MSG_WHISPER_INFORM", whisper("hello", "Andy"));
        holds(
            &s,
            r##"local F = Enum.AutoCompleteEntryFlag
            local Results = C_AutoComplete.GetAutoCompleteResults
            -- Recency first, then by name; the player's own name is never offered.
            local r = Results("an", 0, 2, false, ALL, 0)
            assert(Names(r) == "Andy:3 Anna:4 Anton:2 ", Names(r))
            assert(r[1].bnetID == 0)
            assert(Names(Results("a", 2, 1, false, ALL, 0)) == "Andy:3 Amy:1 ")
            Switch("autoCompleteResortNamesOnRecency", "0")
            assert(Names(Results("a", 0, 1, false, ALL, 0)) == "Amy:1 Andy:3 Anna:4 Anton:2 ")
            Switch("autoCompleteResortNamesOnRecency", "1")
            assert(Names(Results("", 0, 0, true, F.Friend, 0)) == "Anna:4 Bert:4 ")
            assert(Names(Results("", 0, 0, true, F.Online, 0)) == "Andy:3 Amy:1 Anna:4 Anton:2 ")
            assert(Names(Results("", 0, 0, true, ALL, F.InGuild)) == "Amy:1 Anton:2 Bert:4 ")
            -- A listed player who is offline carries no Online flag.
            assert(C_AutoComplete.IsRecognizedName("zed", F.Online, 0) == false)
            assert(C_AutoComplete.IsRecognizedName("ZED", F.InGuild, 0) == true)
            assert(C_AutoComplete.IsRecognizedName("Loader", ALL, 0) == false)
            Switch("autoCompleteUseContext", "0")
            assert(C_AutoComplete.IsRecognizedName("zed", F.Online, 0) == true)
            Switch("autoCompleteUseContext", "1")
            -- A name typed in full is dropped unless the caller allows it.
            assert(Names(Results("anna", 0, 4, false, ALL, 0)) == "")
            assert(Names(Results("anna", 0, 4, true, ALL, 0)) == "Anna:4 ")
            -- With the cursor inside the text, what follows it may sit anywhere later in the name.
            assert(Names(Results("ay", 0, 1, false, ALL, 0)) == "Andy:3 Amy:1 ")
            assert(Names(Results("ad", 0, 1, false, ALL, 0)) == "Andy:3 ")
            assert(Names(Results("ay", 0, 2, false, ALL, 0)) == "")
            Switch("autoCompleteWhenEditingFromCenter", "0")
            assert(Names(Results("ay", 0, 1, false, ALL, 0)) == "")"##,
        );
        assert!(s.take_errors().is_empty());
    }

    /// The number formatters against the documented examples: grouping and its CVar, the
    /// "natural" words, the two abbreviators with default and caller breakpoints, and the rule
    /// formatter's snapping, clamping, components and argument errors.
    #[test]
    fn number_formatting_matches_the_documented_examples() {
        let mut s = UiScript::new().unwrap();
        s.register_cvars([("breakUpLargeNumbers", "1")]);
        s.run(
            r##"local function eq(label, got, want)
            if got ~= want then error(label .. ": " .. tostring(got) .. " ~= " .. tostring(want), 0) end
          end
            local B, AN, AL = BreakUpLargeNumbers, AbbreviateNumbers, AbbreviateLargeNumbers
            eq("b1", B(1234567.891), "1,234,567"); eq("b2", B(-1234.5), "-1,234"); eq("b3", B(999.96), "1000.0")
            eq("b4", B(0.25), "0.3"); eq("b5", B(-5.55), "-5.6"); eq("b6", B(5.04), "5.0"); eq("b7", B(0), "0")
            eq("b8", B(1290000, true), "1.2 million"); eq("b9", B(12345678, true), "12.3 million")
            eq("b10", B(123456789, true), "123 million"); eq("b11", B(2000000, true), "2 million")
            eq("b12", B(1.5e13, true), "15 trillion"); eq("b13", B(0.5, true), "0"); eq("b14", B(-1234567, true), "-1,234,567")
            eq("b15", B(-0.2), "-0.2"); eq("b16", B("1000"), "1,000"); eq("b17", B(999), "999"); eq("b18", B(2.5e9, true), "2.5 billion")
            eq("bErr", select(2, pcall(B, "x")), "Usage: BreakUpLargeNumbers(largeNumber [, natural])")
            eq("a1", AN(1234), "1.2K"); eq("a2", AN(12345), "12K"); eq("a3", AN(1999999), "1.9M"); eq("a4", AN(999.9), "999.9")
            eq("a5", AN(-12345), "-12345"); eq("a6", AN(1.5e10), "15"); eq("a7", AN(1.5e12), "1.5")
            eq("a8", AN(12345, { locale = "zhCN" }), "1.2" .. FIRST_NUMBER_CAP_NO_SPACE)
            eq("a9", AN(1234, { breakpointData = { { breakpoint = 1000, abbreviation = "k!", significandDivisor = 100,
              fractionDivisor = 10, abbreviationIsGlobal = false } } }), "1.2k!")
            eq("a10", AN(5, { breakpointData = { { breakpoint = 1000, abbreviation = "k", significandDivisor = 1, fractionDivisor = 1 } } }), "5")
            eq("aErr1", select(2, pcall(AN, 5, { breakpointData = { 7 } })), "AbbreviateNumbers: breakpointData entry 1 is not a table")
            eq("aErr2", select(2, pcall(AN, 5, { breakpointData = { {} } })), "AbbreviateNumbers: breakpointData entry needs a number 'breakpoint'")
            eq("aErr3", select(2, pcall(AN, 5, { breakpointData = { { breakpoint = 1, significandDivisor = 1, fractionDivisor = 1 } } })),
              "AbbreviateNumbers: breakpointData entry needs a string 'abbreviation'")
            eq("aErr4", select(2, pcall(AN)), "Usage: AbbreviateNumbers(number [, options])")
            eq("l1", AL(123456), "123 K"); eq("l2", AL(12345678), "12345 K"); eq("l3", AL(123456789), "123 M")
            eq("l4", AL(1234.5), "1,234"); eq("l5", AL(-12345), "-12,345")
            eq("l6", AL(123456, { breakpointData = { { breakpoint = 100, abbreviation = "h", significandDivisor = 10,
              fractionDivisor = 10, abbreviationIsGlobal = false } } }), "1235h")
            eq("lErr", select(2, pcall(AL, {})), "Usage: AbbreviateLargeNumbers(number [, options])")
            local d = C_StringUtil.GetDefaultAbbreviationBreakpoints()
            eq("g1", table.getn(d), 8); eq("g2", d[8].breakpoint, 1000); eq("g3", d[8].abbreviation, "FIRST_NUMBER_CAP_NO_SPACE")
            eq("g4", d[8].significandDivisor, 100); eq("g5", d[8].fractionDivisor, 10); eq("g6", d[1].abbreviationIsGlobal, true)
            eq("g7", table.getn(C_StringUtil.GetDefaultAbbreviationBreakpoints("koKR")), 4)
            eq("g8", AN(54321, { breakpointData = d }), "54K")
          
            local Up = Enum.NumericRuleFormatRounding.Up
            local f = C_StringUtil.CreateNumericRuleFormatter()
            f:SetBreakpoints({
              { threshold = 0, step = 0.1, rounding = Up, format = "%.1f" },
              { threshold = 5, step = 1, rounding = Up, format = "%d" },
              { threshold = 60, format = "%dm", components = { { div = 60, step = 1, rounding = Up } } },
            })
            eq("f1", f:FormatNumber(3.24), "3.3"); eq("f2", f:FormatNumber(42.5), "43"); eq("f3", f:FormatNumber(125), "3m")
            eq("f4", f:FormatNumber(-1), "-1"); eq("f5", f:FormatNumber(59.5), "60")
            local g = f:GetBreakpoints()
            eq("f6", table.getn(g), 3); eq("f7", g[1].threshold, 60); eq("f8", g[1].step, 0); eq("f9", g[1].rounding, 0)
            eq("f10", g[1].components[1].div, 60); eq("f11", g[1].components[1].mod, 0); eq("f12", g[3].min, nil)
            eq("f13", table.getn(g[3].components), 0)
            local c = f:Copy()
            f:ClearBreakpoints()
            eq("f14", f:FormatNumber(9.99), "9.99"); eq("f15", c:FormatNumber(125), "3m")
            c:AddBreakpoint({ threshold = 60, format = "second" })           -- same threshold: first added wins
            eq("f16", c:FormatNumber(125), "3m")
            c:AddBreakpoint({ threshold = 3600, format = "%d:%02d", components = { { div = 3600, step = 1, rounding = 2 },
              { div = 60, mod = 60, step = 1, rounding = 2 } } })
            eq("f17", c:FormatNumber(3725), "1:02")
            c:AddBreakpoint({ threshold = -100, format = "%d", min = -10, max = -5 })
            eq("f18", c:FormatNumber(-50), "-10"); eq("f19", c:FormatNumber(-1), "-5")
            eq("fE1", select(2, pcall(c.AddBreakpoint, c, 5)), "bad argument #2 to '?' (Usage: self:AddBreakpoint(breakpoint))")
            eq("fE2", select(2, pcall(c.AddBreakpoint, c, { format = "x" })),
              "bad argument #3 to '?' (Current Field: [threshold], Usage: self:AddBreakpoint(breakpoint))")
            eq("fE3", select(2, pcall(c.AddBreakpoint, c, { threshold = 1 / 0, format = "x" })),
              "bad argument #3 to '?' (Current Field: [threshold], must be a finite number - Usage: self:AddBreakpoint(breakpoint))")
            eq("fE4", select(2, pcall(c.SetBreakpoints, c, { { threshold = 1, format = "a" }, { threshold = 2 } })),
              "bad argument #4 to '?' (Current Field: [format], Usage: self:SetBreakpoints(breakpoints))")
            eq("fE4 all-or-nothing", c:FormatNumber(125), "3m")
            eq("fE5", select(2, pcall(c.AddBreakpoint, c, { threshold = 1, format = "a", components = { { div = "x" } } })),
              "bad argument #5 to '?' (Current Field: [div], Usage: self:AddBreakpoint(breakpoint))")
            eq("fE6", select(2, pcall(c.FormatNumber, c)), "bad argument #2 to '?' (Usage: local formatted = self:FormatNumber(number))")
            eq("fE7", select(2, pcall(c.FormatNumber, c, "abc")),
              "bad argument #2 to '?' (must be a finite number - Usage: local formatted = self:FormatNumber(number))")
            eq("fE8", select(2, pcall(c.FormatNumber, {}, 1)), "bad argument #1 to '?' (Usage: local formatted = self:FormatNumber(number))")
            eq("fMeta", getmetatable(c), false)
            eq("fStr", string.sub(tostring(c), 1, 22), "NumericRuleFormatter: ")
          SetCVar("breakUpLargeNumbers", "0")
          eq("cvar off", B(1234567), "1234567"); eq("cvar off abbrev", AL(12345), "12345")
          SetCVar("breakUpLargeNumbers", "1")
          LARGE_NUMBER_SEPERATOR = "."
          eq("separator global", B(1234567), "1.234.567")"##,
        )
        .unwrap();
        assert!(s.take_errors().is_empty());
    }

    #[test]
    fn a_duration_object_reads_its_span_against_the_clock() {
        let mut s = UiScript::new().unwrap();
        // New: a zero span at 0, started and expired, 1 elapsed and 0 remaining.
        assert!(s
            .eval::<bool>(
                "local d = C_DurationUtil.CreateDuration() \
                 return d:IsZero() and d:HasStarted() and d:HasExpired() and not d:IsActive() \
                    and d:GetStartTime() == 0 and d:GetEndTime() == 0 and d:GetModRate() == 1 \
                    and d:GetElapsedPercent() == 1 and d:GetRemainingPercent() == 0 \
                    and d:GetClock() == nil and d:HasSecretValues() == false \
                    and d:GetClockTime() == GetTime() and type(d) == 'table' \
                    and getmetatable(d) == false"
            )
            .unwrap());
        s.tick(10.0);
        s.run("D = C_DurationUtil.CreateDuration() D:SetTimeFromStart(9, 4, 2)")
            .unwrap();
        // One second into four: real time has three left, base time one of two.
        assert_eq!(
            s.eval::<(f64, f64, f64, f64, f64, f64)>(
                "return D:GetRemainingDuration(), D:GetElapsedPercent(), \
                        D:GetRemainingDuration(Enum.DurationTimeModifier.BaseTime), \
                        D:GetTotalDuration(1), D:GetEndTime(1), D:GetEndTime()"
            )
            .unwrap(),
            (3.0, 0.25, 1.0, 2.0, 11.0, 13.0)
        );
        // Before the start nothing has elapsed; past the end everything has.
        assert_eq!(
            s.eval::<(f64, f64, bool, bool, f64)>(
                "local d = C_DurationUtil.CreateDuration() d:SetTimeFromEnd(25, 5) \
                 local e = D:Copy() e:SetTimeSpan(3, 1) \
                 return d:GetStartTime(), d:GetRemainingDuration(), d:HasStarted(), \
                        e:IsZero() and e:GetStartTime() == 3 and D:GetTotalDuration() == 4, \
                        d:GetElapsedDuration()"
            )
            .unwrap(),
            (20.0, 5.0, false, true, 0.0)
        );
        s.tick(5.0);
        assert!(s
            .eval::<bool>(
                "local c = C_DurationUtil.CreateDuration() c:Assign(D) \
                 local same = c:GetModRate() == 2 and c:GetElapsedDuration() == 4 \
                 D:Reset() \
                 return same and D:IsZero() and D:GetModRate() == 1 and c:HasExpired() \
                    and c:GetTotalDuration() == 4"
            )
            .unwrap());
        // A missing or wrong argument raises.
        for call in [
            "D:SetTimeFromStart(1)",
            "D:SetTimeFromStart(1, 2, 0)",
            "D:SetTimeFromEnd('a', 2)",
            "D:SetTimeSpan(1)",
            "D:Assign({})",
            "D:GetRemainingDuration(2)",
            "D.IsZero({})",
            "D:FormatRemainingDuration({})",
        ] {
            let err = s.run(call).unwrap_err().to_string();
            assert!(err.contains("Usage: "), "{call}: {err}");
        }
    }

    #[test]
    fn a_duration_prints_through_a_numeric_formatter_and_feeds_the_unit_getters() {
        let mut s = UiScript::new().unwrap();
        s.tick(10.0);
        assert_eq!(
            s.eval::<(String, String, String)>(
                "local f = C_StringUtil.CreateNumericRuleFormatter() \
                 f:AddBreakpoint({ threshold = 0, format = '%.1f' }) \
                 local d = C_DurationUtil.CreateDuration() d:SetTimeFromStart(9, 4, 2) \
                 return d:FormatRemainingDuration(f), d:FormatElapsedDuration(f), \
                        d:FormatTotalDuration(f, 1)"
            )
            .unwrap(),
            ("3.0".into(), "1.0".into(), "2.0".into())
        );
        s.run(
            "C_Spell.UnitCastingInfo = function(u) \
               if u == 'target' then return 'Fireball', '', 'tex', 9000, 12500 end \
             end",
        )
        .unwrap();
        assert_eq!(
            s.eval::<(f64, f64, bool)>(
                "local d = UnitCastingDuration('target') \
                 return d:GetTotalDuration(), d:GetRemainingDuration(), d:IsActive()"
            )
            .unwrap(),
            (3.5, 2.5, true)
        );
    }

    #[test]
    fn a_text_binding_writes_its_font_string_as_the_span_runs_down() {
        let mut s = UiScript::new().unwrap();
        s.tick(10.0);
        s.run(
            "F = C_StringUtil.CreateNumericRuleFormatter() \
             F:AddBreakpoint({ threshold = 0, format = '%.0f' }) \
             FS = CreateFrame('Frame'):CreateFontString() \
             WRITES = 0 \
             local set = FS.SetText \
             FS.SetText = function(self, text) WRITES = WRITES + 1 return set(self, text) end \
             D = C_DurationUtil.CreateDuration() D:SetTimeFromStart(10, 4) \
             B = C_DurationUtil.CreateDurationTextBinding()",
        )
        .unwrap();
        // New: disabled, nothing to print, nothing to write to.
        assert!(s
            .eval::<bool>(
                "return B:IsEnabled() == false and B:GetFormattedText() == '' \
                    and not B:CanFormatText() and not B:CanUpdateFontString() \
                    and B:GetUpdateInterval() == 0 and B:GetTimeModifier() == 0 \
                    and B:GetExpiredText() == nil and B:GetDuration() == nil \
                    and B:HasSecretValues() == false"
            )
            .unwrap());
        s.run("B:SetFontString(FS) B:SetDuration(D) B:SetFormatter(F) B:SetEnabled(true)")
            .unwrap();
        // Enabling writes at once; a frame that leaves the text unchanged writes nothing.
        assert_eq!(
            s.eval::<(String, i64, bool)>("return FS:GetText(), WRITES, B:GetDuration() == D")
                .unwrap(),
            ("4".into(), 1, true)
        );
        s.tick(0.1);
        assert_eq!(s.eval::<i64>("return WRITES").unwrap(), 1);
        s.tick(1.9);
        assert_eq!(
            s.eval::<(String, i64)>("return FS:GetText(), WRITES")
                .unwrap(),
            ("2".into(), 2)
        );
        // A template takes one component per "{}"; a spare "{}" prints nothing.
        s.run(
            "B:SetTextFormat('{} of {}s{}', { \
               { property = Enum.DurationTextBindingProperty.ElapsedDuration, formatter = F }, \
               { property = Enum.DurationTextBindingProperty.TotalDuration, formatter = F } }) \
             B:SetExpiredText('done') B:UpdateFontString()",
        )
        .unwrap();
        assert_eq!(s.eval::<String>("return FS:GetText()").unwrap(), "2 of 4s");
        // Past the end the expired text shows and the binding stays enabled.
        s.tick(5.0);
        assert_eq!(
            s.eval::<(String, bool)>("return FS:GetText(), B:IsEnabled()")
                .unwrap(),
            ("done".into(), true)
        );
        // A zero span shows its own text ahead of the expired one; a copy starts disabled.
        s.run("D:Reset() B:SetZeroDurationText('-') C = B:Copy()")
            .unwrap();
        s.tick(0.1);
        assert_eq!(
            s.eval::<(String, bool, String, bool)>(
                "return FS:GetText(), C:IsEnabled(), C:GetFormattedText(), C:GetFontString() == FS"
            )
            .unwrap(),
            ("-".into(), false, "-".into(), true)
        );
        // Disabled, it stops writing; defaults clear the configuration.
        s.run("B:Disable() D:SetTimeFromStart(GetTime(), 9) B:SetZeroDurationText(nil)")
            .unwrap();
        s.tick(1.0);
        assert_eq!(s.eval::<String>("return FS:GetText()").unwrap(), "-");
        s.run("B:Enable() B:SetToDefaults()").unwrap();
        assert!(s
            .eval::<bool>(
                "return not B:IsEnabled() and not B:CanFormatText() and B:GetFontString() == nil"
            )
            .unwrap());
        for call in [
            "B:SetFontString(CreateFrame('Frame'))",
            "B:SetDuration({})",
            "B:SetFormatter({})",
            "B:SetTextFormat('{}', { { property = 9, formatter = F } })",
            "B:SetUpdateInterval(-1)",
            "B:SetTimeModifier(nil)",
            "B:Assign(D)",
        ] {
            let err = s.run(call).unwrap_err().to_string();
            assert!(err.contains("Usage: "), "{call}: {err}");
        }
        assert!(s.take_errors().is_empty());
    }

    /// `print` joins its arguments' text with spaces into the chat frame, through whichever
    /// handler is in place; a handler that is no function raises at the setter.
    #[test]
    fn print_writes_through_the_print_handler_to_the_chat_frame() {
        let s = UiScript::new().unwrap();
        s.run(
            r##"
            lines = {}
            DEFAULT_CHAT_FRAME = { AddMessage = function(_, text) table.insert(lines, text) end }
            print("a", 1, nil, true)
            local before = getprinthandler()
            setprinthandler(function(...) table.insert(lines, "own:" .. select("#", ...)) end)
            print("x", "y")
            setprinthandler(before)
            print("back")
        "##,
        )
        .unwrap();
        assert_eq!(
            s.eval::<String>("return table.concat(lines, ',')").unwrap(),
            "a 1 nil true,own:2,back"
        );
        assert!(s.run("setprinthandler(5)").is_err());
    }

    /// The stat names `C_Item.GetItemStats` keys by are display names.
    #[test]
    fn the_stat_name_strings_name_the_stats() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<String>("return ITEM_MOD_STAMINA_SHORT .. '/' .. ITEM_MOD_SPELL_POWER_SHORT")
                .unwrap(),
            "Stamina/Spell Power"
        );
    }
}
