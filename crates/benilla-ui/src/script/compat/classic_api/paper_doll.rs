//! ClassicAPI's paper-doll readers: `GetAverageItemLevel`, the item-data wake-ups
//! (`ITEM_DATA_LOAD_RESULT`, `PLAYER_AVG_ITEM_LEVEL_READY`) and the `C_PaperDollInfo` pair,
//! `GetInventorySlotInfoForInvSlot` and `GetTemporaryEnchantmentInfo`.
//!
//! # The average
//!
//! Two numbers. *Equipped* is what is worn: the levels in the seventeen counted slots (every
//! doll slot but shirt and tabard) over 17, or over 16 when the main hand holds a two-hander,
//! which leaves no off hand to count. *Overall* is the best the character owns and can use, from
//! the doll, the bags and whatever of the bank the model holds: the best item per kind of slot,
//! the best two for rings and trinkets, and the better of two weapon plans — main hand plus off
//! hand over 17, or one two-hander over 16. An off hand is a shield or a held item, and for a
//! dual wielder also a one-hander or an off-hand weapon; one item fills one slot.
//!
//! An item whose template has not landed cannot be judged, so a call that meets one asks for it
//! and answers the last complete pair (`0, 0` before any); `PLAYER_AVG_ITEM_LEVEL_READY` fires
//! when the last of those templates lands.
//!
//! Left out: the event's "an item never loaded" firing. The model has no timeout to hang it on,
//! and the next call asks again either way.

use std::collections::HashSet;

use mlua::{Lua, MultiValue, Table, Value};

use crate::script::char_stats::SLOT_INFO;
use crate::script::item_stats::item_usable;
use crate::script::{ItemTemplateView, Model};

/// `GetAverageItemLevel`'s memory between calls.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AverageItemLevel {
    /// The last pair computed with every template in hand.
    last: (f64, f64),
    /// The ids an incomplete call asked for and is still waiting on.
    waits: HashSet<u32>,
}

impl Model {
    /// An item template arrived: answer whoever was waiting on it.
    pub(in crate::script) fn item_template_landed(&mut self, item_id: u32) {
        if self.item_load_waits.remove(&item_id) {
            self.pending_events.push((
                "ITEM_DATA_LOAD_RESULT".into(),
                vec![
                    crate::script::ScriptValue::Int(i64::from(item_id)),
                    crate::script::ScriptValue::Int(1),
                ],
            ));
        }
        if self.avg_item_level.waits.remove(&item_id) && self.avg_item_level.waits.is_empty() {
            self.pending_events
                .push(("PLAYER_AVG_ITEM_LEVEL_READY".into(), Vec::new()));
        }
    }
}

const INVTYPE_CHEST: u32 = 5;
const INVTYPE_FINGER: u32 = 11;
const INVTYPE_TRINKET: u32 = 12;
const INVTYPE_WEAPON: u32 = 13;
const INVTYPE_SHIELD: u32 = 14;
const INVTYPE_RANGED: u32 = 15;
const INVTYPE_2HWEAPON: u32 = 17;
const INVTYPE_ROBE: u32 = 20;
const INVTYPE_WEAPONMAINHAND: u32 = 21;
const INVTYPE_WEAPONOFFHAND: u32 = 22;
const INVTYPE_HOLDABLE: u32 = 23;
const INVTYPE_THROWN: u32 = 25;
const INVTYPE_RANGEDRIGHT: u32 = 26;
const INVTYPE_RELIC: u32 = 28;

const SLOT_SHIRT: usize = 4;
const SLOT_MAIN_HAND: usize = 16;
const SLOT_TABARD: usize = 19;

/// The doll's counted slots with both hands filled, and with one two-hander.
const SLOTS_ONE_HAND: f64 = 17.0;
const SLOTS_TWO_HAND: f64 = 16.0;

/// The single-slot kinds an inventory type fills, folded to one key per kind: a robe is a chest
/// piece and the three ranged types share the ranged slot. `None` for the kinds counted
/// separately (rings, trinkets, weapons) and for what never counts (shirt, tabard, bag, quiver,
/// ammo, not equippable).
fn single_kind(inventory_type: u32) -> Option<u32> {
    match inventory_type {
        1..=3 | 5..=10 | 16 => Some(inventory_type),
        INVTYPE_ROBE => Some(INVTYPE_CHEST),
        INVTYPE_RANGED | INVTYPE_THROWN | INVTYPE_RANGEDRIGHT | INVTYPE_RELIC => {
            Some(INVTYPE_RANGED)
        }
        _ => None,
    }
}

/// The two highest values of a list, 0 for a missing one.
fn top_two(levels: &[u32]) -> (u32, u32) {
    let mut best = (0, 0);
    for &l in levels {
        if l > best.0 {
            best = (l, best.0);
        } else if l > best.1 {
            best.1 = l;
        }
    }
    best
}

/// The overall average of a pile of usable equippable templates.
fn best_owned(owned: &[&ItemTemplateView], dual_wield: bool) -> f64 {
    let mut singles: std::collections::HashMap<u32, u32> = std::collections::HashMap::new();
    let (mut rings, mut trinkets, mut one_handers) = (Vec::new(), Vec::new(), Vec::new());
    let (mut main_only, mut off_only, mut two_hand) = (0u32, 0u32, 0u32);
    for v in owned {
        let level = v.item_level;
        match v.inventory_type {
            INVTYPE_FINGER => rings.push(level),
            INVTYPE_TRINKET => trinkets.push(level),
            INVTYPE_WEAPON => one_handers.push(level),
            INVTYPE_WEAPONMAINHAND => main_only = main_only.max(level),
            INVTYPE_SHIELD | INVTYPE_HOLDABLE => off_only = off_only.max(level),
            INVTYPE_WEAPONOFFHAND if dual_wield => off_only = off_only.max(level),
            INVTYPE_2HWEAPON => two_hand = two_hand.max(level),
            ty => {
                if let Some(kind) = single_kind(ty) {
                    let best = singles.entry(kind).or_insert(0);
                    *best = (*best).max(level);
                }
            }
        }
    }
    let (ring_a, ring_b) = top_two(&rings);
    let (trinket_a, trinket_b) = top_two(&trinkets);
    let base = singles.values().sum::<u32>() + ring_a + ring_b + trinket_a + trinket_b;

    // The best pair of hands. A one-hander goes in either hand only for a dual wielder; the
    // second-best one-hander is the off hand when the best one is the main.
    let (one_a, one_b) = top_two(&one_handers);
    let hands = if dual_wield {
        (one_a + one_b)
            .max(one_a + off_only)
            .max(main_only + one_a)
            .max(main_only + off_only)
    } else {
        one_a.max(main_only) + off_only
    };
    let one_hand = f64::from(base + hands) / SLOTS_ONE_HAND;
    // The two-hand plan exists only with a two-hander to hold: without one it would drop a slot
    // from the divisor and raise the average of a character holding nothing.
    if two_hand == 0 {
        return one_hand;
    }
    one_hand.max(f64::from(base + two_hand) / SLOTS_TWO_HAND)
}

/// Every item id the average looks at: `(id, worn slot)` for the doll, `(id, None)` for the bags
/// and the bank.
fn owned_ids(model: &Model) -> Vec<(u32, Option<usize>)> {
    let mut ids: Vec<(u32, Option<usize>)> = (1..=SLOT_TABARD)
        .filter_map(|slot| {
            let s = model.inventory_slots.get(slot)?.as_ref()?;
            (s.item_id != 0).then_some((s.item_id, Some(slot)))
        })
        .collect();
    // The backpack and bags (0..=4), the bank (-1) and its bags (5..=10); never the keyring.
    for bag in -1..=10 {
        if let Some(c) = model.containers.get(&bag) {
            ids.extend(
                c.slots
                    .values()
                    .filter(|s| s.item_id != 0)
                    .map(|s| (s.item_id, None)),
            );
        }
    }
    ids
}

/// The pair, or the ids whose templates it could not be computed without.
fn average(model: &Model) -> Result<(f64, f64), Vec<u32>> {
    let ids = owned_ids(model);
    let missing: Vec<u32> = ids
        .iter()
        .map(|(id, _)| *id)
        .filter(|id| !model.item_templates.contains_key(id))
        .collect();
    if !missing.is_empty() {
        return Err(missing);
    }
    let req = &model.player_req;
    let knows = |id: u32| req.known_spells.contains(&id);

    let mut worn_sum = 0u32;
    let mut two_hander_worn = false;
    let mut owned = Vec::new();
    for (id, slot) in &ids {
        let Some(v) = model.item_templates.get(id) else {
            continue;
        };
        if let Some(slot) = *slot {
            if slot != SLOT_SHIRT && slot != SLOT_TABARD {
                worn_sum += v.item_level;
            }
            if slot == SLOT_MAIN_HAND && v.inventory_type == INVTYPE_2HWEAPON {
                two_hander_worn = true;
            }
        }
        if item_usable(v, req, knows) {
            owned.push(v);
        }
    }
    let equipped = f64::from(worn_sum)
        / if two_hander_worn {
            SLOTS_TWO_HAND
        } else {
            SLOTS_ONE_HAND
        };
    Ok((best_owned(&owned, req.can_dual_wield), equipped))
}

/// `C_PaperDollInfo`.
pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;

    // `GetInventorySlotInfoForInvSlot(invSlot)` → `invSlot, slotTexture, checkRelic, slotName`:
    // `GetInventorySlotInfo` run backwards, off the same `PaperDollItemFrame.dbc` rows, with the
    // name it started from as a fourth value. `checkRelic` is a boolean here where the stock
    // function answers 1 or nil. No values for a number no row carries.
    t.set(
        "GetInventorySlotInfoForInvSlot",
        lua.create_function(|lua, slot: Value| {
            let slot = match slot {
                Value::Integer(i) => i,
                Value::Number(n) if n.fract() == 0.0 => n as i64,
                Value::Number(_) => return Ok(MultiValue::new()),
                _ => {
                    return Err(mlua::Error::runtime(
                        "Usage: C_PaperDollInfo.GetInventorySlotInfoForInvSlot(invSlotValue)",
                    ))
                }
            };
            let Some((name, id, art)) = SLOT_INFO.iter().find(|(_, id, _)| *id == slot) else {
                return Ok(MultiValue::new());
            };
            Ok(MultiValue::from_vec(vec![
                Value::Integer(*id),
                Value::String(
                    lua.create_string(format!(
                        "interface\\paperdoll\\UI-PaperDoll-Slot-{art}.blp"
                    ))?,
                ),
                Value::Boolean(*id == 18),
                Value::String(lua.create_string(name)?),
            ]))
        })?,
    )?;

    // `GetTemporaryEnchantmentInfo(slot)` → `{ enchantID, remainingTimeMs, chargesRemaining,
    // hasExpirationTime }` for a worn item's temporary enchant (the instance's second enchantment
    // slot); no values for a slot outside 1..=19, an empty one, or an item without one.
    t.set(
        "GetTemporaryEnchantmentInfo",
        lua.create_function(|lua, slot: Value| {
            let slot = match slot {
                Value::Integer(i) => i,
                Value::Number(n) => n as i64,
                _ => {
                    return Err(mlua::Error::runtime(
                        "Usage: C_PaperDollInfo.GetTemporaryEnchantmentInfo(slot)",
                    ))
                }
            };
            let found = {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                usize::try_from(slot)
                    .ok()
                    .filter(|s| (1..=SLOT_TABARD).contains(s))
                    .and_then(|s| model.inventory_slots.get(s)?.as_ref().cloned())
                    .filter(|s| s.item_id != 0 && s.raw.enchant_ids[1] > 0)
                    .map(|s| s.raw)
            };
            let Some(raw) = found else {
                return Ok(MultiValue::new());
            };
            let out = lua.create_table()?;
            out.set("enchantID", raw.enchant_ids[1])?;
            out.set(
                "remainingTimeMs",
                raw.temp_enchant_remaining_ms.unwrap_or(0),
            )?;
            out.set("chargesRemaining", raw.temp_enchant_charges)?;
            out.set(
                "hasExpirationTime",
                raw.temp_enchant_remaining_ms.is_some_and(|ms| ms > 0),
            )?;
            Ok(MultiValue::from_vec(vec![Value::Table(out)]))
        })?,
    )?;

    Ok(t)
}

pub(super) fn install_globals(lua: &Lua) -> mlua::Result<()> {
    // `GetAverageItemLevel()` → `avgItemLevel, avgItemLevelEquipped`; the module header has the
    // arithmetic and what an unloaded template does.
    lua.globals().set(
        "GetAverageItemLevel",
        lua.create_function(|lua, ()| {
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            match average(&model) {
                Ok(pair) => {
                    model.avg_item_level.last = pair;
                    model.avg_item_level.waits.clear();
                    Ok(pair)
                }
                Err(missing) => {
                    for id in missing {
                        model.item_stat_asks.insert(id);
                        model.avg_item_level.waits.insert(id);
                    }
                    Ok(model.avg_item_level.last)
                }
            }
        })?,
    )
}

#[cfg(test)]
mod tests {
    use crate::script::{
        ContainerSlot, ContainerState, InvSlotView, ItemRawFields, ItemTemplateView,
        PlayerReqState, UiScript,
    };
    use std::collections::HashMap;

    fn gear(inventory_type: u32, item_level: u32) -> ItemTemplateView {
        ItemTemplateView {
            name: format!("Gear {inventory_type}/{item_level}"),
            inventory_type,
            item_level,
            allowable_class: -1,
            allowable_race: -1,
            ..Default::default()
        }
    }

    fn worn(item_id: u32) -> Option<InvSlotView> {
        Some(InvSlotView {
            item_id,
            count: 1,
            ..Default::default()
        })
    }

    fn backpack(ids: &[u32]) -> ContainerState {
        ContainerState {
            name: Some("Backpack".into()),
            num_slots: 16,
            slots: ids
                .iter()
                .enumerate()
                .map(|(i, &item_id)| {
                    (
                        i as u32 + 1,
                        ContainerSlot {
                            item_id,
                            count: 1,
                            ..Default::default()
                        },
                    )
                })
                .collect::<HashMap<_, _>>(),
        }
    }

    #[test]
    fn the_equipped_average_divides_by_the_hands_in_use() {
        let mut s = UiScript::new().unwrap();
        s.set_item_template(1, gear(1, 34));
        s.set_item_template(2, gear(13, 17));
        s.set_item_template(3, gear(17, 32));
        s.set_item_template(4, gear(4, 60)); // a shirt never counts
        let mut slots: crate::script::InventorySlots = Default::default();
        slots[1] = worn(1);
        slots[4] = worn(4);
        slots[16] = worn(2);
        s.set_inventory_slots(slots.clone());
        let (all, equipped) = s
            .eval::<(f64, f64)>("return GetAverageItemLevel()")
            .unwrap();
        assert_eq!(equipped, 51.0 / 17.0);
        assert_eq!(all, 51.0 / 17.0);
        assert_eq!(s.arity("GetAverageItemLevel()").unwrap(), 2);

        // A two-hander in the main hand leaves sixteen slots.
        slots[16] = worn(3);
        s.set_inventory_slots(slots);
        let (all, equipped) = s
            .eval::<(f64, f64)>("return GetAverageItemLevel()")
            .unwrap();
        assert_eq!(equipped, 66.0 / 16.0);
        assert_eq!(all, 66.0 / 16.0);
    }

    #[test]
    fn the_overall_average_takes_the_best_owned_and_usable_per_slot() {
        let mut s = UiScript::new().unwrap();
        s.set_player_req_state(PlayerReqState {
            level: 30,
            class_id: 1,
            race_id: 1,
            ..Default::default()
        });
        s.set_item_template(1, gear(1, 20));
        s.set_item_template(2, gear(1, 40)); // a better helm in the bag
        s.set_item_template(3, gear(11, 30));
        s.set_item_template(4, gear(11, 25));
        s.set_item_template(5, gear(11, 10)); // a third ring: only two fingers
        s.set_item_template(6, gear(13, 30));
        s.set_item_template(7, gear(13, 28)); // a second one-hander: no dual wield, so unused
        s.set_item_template(8, gear(14, 12));
        s.set_item_template(
            9,
            ItemTemplateView {
                required_level: 60, // red in its tooltip: not counted
                ..gear(5, 90)
            },
        );
        s.set_item_template(10, gear(18, 55)); // a bag never counts
        let mut slots: crate::script::InventorySlots = Default::default();
        slots[1] = worn(1);
        s.set_inventory_slots(slots);
        s.set_container(0, Some(backpack(&[2, 3, 4, 5, 6, 7, 8, 9, 10])));
        let (all, equipped) = s
            .eval::<(f64, f64)>("return GetAverageItemLevel()")
            .unwrap();
        assert_eq!(equipped, 20.0 / 17.0);
        // helm 40 + rings 30 + 25 + main hand 30 + shield 12.
        assert_eq!(all, 137.0 / 17.0);

        // A dual wielder holds the second one-hander instead of the shield.
        s.set_player_req_state(PlayerReqState {
            level: 30,
            class_id: 1,
            race_id: 1,
            can_dual_wield: true,
            ..Default::default()
        });
        let all = s.eval::<f64>("return (GetAverageItemLevel())").unwrap();
        assert_eq!(all, 153.0 / 17.0);
    }

    #[test]
    fn an_unloaded_item_holds_the_last_answer_and_wakes_the_caller() {
        let mut s = UiScript::new().unwrap();
        s.run(
            r#"ready = 0
               local f = CreateFrame("Frame")
               f:RegisterEvent("PLAYER_AVG_ITEM_LEVEL_READY")
               f:SetScript("OnEvent", function() ready = ready + 1 end)"#,
        )
        .unwrap();
        let mut slots: crate::script::InventorySlots = Default::default();
        slots[1] = worn(1);
        s.set_inventory_slots(slots);
        assert_eq!(
            s.eval::<(f64, f64)>("return GetAverageItemLevel()")
                .unwrap(),
            (0.0, 0.0)
        );
        assert!(s.take_item_stat_asks().contains(&1));
        s.set_item_template(1, gear(1, 34));
        s.tick(0.01);
        assert_eq!(s.eval::<i64>("return ready").unwrap(), 1);
        assert_eq!(
            s.eval::<f64>("return (GetAverageItemLevel())").unwrap(),
            34.0 / 17.0
        );
    }

    #[test]
    fn a_slot_number_answers_its_paper_doll_row() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<(i64, String, bool, String)>(
                "return C_PaperDollInfo.GetInventorySlotInfoForInvSlot(18)"
            )
            .unwrap(),
            (
                18,
                "interface\\paperdoll\\UI-PaperDoll-Slot-Ranged.blp".to_string(),
                true,
                "RangedSlot".to_string()
            )
        );
        // The same texture the forward function names, and a real `false` for any other slot.
        assert!(s
            .eval::<bool>(
                r#"local id, tex, relic, name = C_PaperDollInfo.GetInventorySlotInfoForInvSlot(1)
                   local fid, ftex = GetInventorySlotInfo(name)
                   return id == fid and tex == ftex and relic == false and name == "HeadSlot""#
            )
            .unwrap());
        assert_eq!(
            s.arity("C_PaperDollInfo.GetInventorySlotInfoForInvSlot(40)")
                .unwrap(),
            0
        );
        assert!(s
            .eval::<String>(
                "local ok, err = pcall(C_PaperDollInfo.GetInventorySlotInfoForInvSlot, 'HeadSlot')
                 return tostring(err)"
            )
            .unwrap()
            .contains("Usage: C_PaperDollInfo.GetInventorySlotInfoForInvSlot(invSlotValue)"));
    }

    #[test]
    fn the_temporary_enchant_table_reads_the_worn_instance() {
        let mut s = UiScript::new().unwrap();
        let mut slots: crate::script::InventorySlots = Default::default();
        slots[16] = Some(InvSlotView {
            item_id: 25,
            count: 1,
            raw: ItemRawFields {
                enchant_ids: [0, 40, 0, 0, 0, 0, 0],
                temp_enchant_charges: 3,
                temp_enchant_remaining_ms: Some(90_000),
                ..Default::default()
            },
            ..Default::default()
        });
        slots[17] = worn(26);
        s.set_inventory_slots(slots);
        assert_eq!(
            s.eval::<(i64, i64, i64, bool)>(
                "local t = C_PaperDollInfo.GetTemporaryEnchantmentInfo(16)
                 return t.enchantID, t.remainingTimeMs, t.chargesRemaining, t.hasExpirationTime"
            )
            .unwrap(),
            (40, 90_000, 3, true)
        );
        // No temporary enchant, an empty slot and a slot off the doll: no values.
        for slot in ["17", "5", "0", "20"] {
            assert_eq!(
                s.arity(&format!(
                    "C_PaperDollInfo.GetTemporaryEnchantmentInfo({slot})"
                ))
                .unwrap(),
                0,
                "slot {slot}"
            );
        }
        assert!(s
            .eval::<String>(
                "local ok, err = pcall(C_PaperDollInfo.GetTemporaryEnchantmentInfo, 'x')
                 return tostring(err)"
            )
            .unwrap()
            .contains("Usage: C_PaperDollInfo.GetTemporaryEnchantmentInfo(slot)"));
    }
}
