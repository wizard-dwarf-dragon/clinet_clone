//! ClassicAPI's `Container` namespace (`C_Container`): modern WoW's table/named-return shape over
//! the same bag state the stock 1.12 verbs expose (`crates/benilla-ui/src/script/container.rs`'s
//! `Model.containers`). Shapes are from the upstream repo's `docs/API.md`.
//!
//! Three things here are more than translation: the bag search (`SetItemSearch` and the
//! `isFiltered` field it drives), the three sort preferences, which are CVar rows so the host
//! persists them like any other setting, and the equipment-set lookups, which read
//! [`super::equipment_set`]'s store.
//!
//! Left out, and why:
//! * `SortBags`/`SortBankBags` do nothing. A sort is dozens of item moves the player did not
//!   make, sent in a burst; this client sends bag moves only for a gesture.
//! * `GetContainerItemRepairCost` answers 0 for every slot. The cost of a damaged item in a bag
//!   needs the durability-cost tables joined in the bag feed, which carries them for worn slots
//!   only.
//! * `AutoStoreItem` into the bank (`dstBag` -1) is refused; see the binding.
//! * `SetBagPortraitTexture`: the bag button's portrait is drawn by the stock frame code.

use mlua::{Lua, MultiValue, Table, Value};

use crate::script::cvars::write_cvar;
use crate::script::cvars::CvarSlot;
use crate::script::{BagAutoStore, ContainerMove, ContainerSlot, Model};

/// Vanilla's Hearthstone, a single well-known item id unchanged since 1.12 (not a value that
/// needs confirming against OctoWoW's own item data — it predates private servers). The corpus
/// confirms it independently of memory: `pfQuest/db/enUS/items.lua:5642` is `[6948] = "Hearthstone"`,
/// and it is the id pfQuest looks that row up by. Also published to Lua as the bare
/// `HEARTHSTONE_ITEM_ID` global — see [`install`].
const HEARTHSTONE_ITEM_ID: u32 = 6948;
/// The Hearthstone's own spell, which any item counts as a hearthstone for casting on use.
const HEARTHSTONE_SPELL_ID: u32 = 8690;

/// Template bit: right-click opens a loot window (a clam, a lockbox).
const ITEM_FLAG_LOOTABLE: u32 = 0x4;
/// Template bit: wrapping paper, or the gift it becomes.
const ITEM_FLAG_WRAPPER: u32 = 0x200;
/// Instance bits of `ITEM_FIELD_FLAGS`: the lock is off, and the item is a wrapped gift.
const ITEM_DYNFLAG_UNLOCKED: u32 = 0x4;
const ITEM_DYNFLAG_WRAPPED: u32 = 0x8;

const CARRIED_BAGS: [i64; 5] = [0, 1, 2, 3, 4];

fn slot_at(model: &Model, bag: i64, slot: u32) -> Option<&ContainerSlot> {
    model
        .containers
        .get(&bag)
        .and_then(|c| c.slots.get(&slot))
        .filter(|s| s.item_id != 0)
}

fn item_id_at(model: &Model, bag: i64, slot: u32) -> Option<u32> {
    slot_at(model, bag, slot).map(|s| s.item_id)
}

/// The first carried `(bag, slot)` whose item satisfies `want`, lowest bag and slot first so two
/// reads of one frame agree whatever the map's order.
fn find_carried(model: &Model, want: impl Fn(&ContainerSlot) -> bool) -> Option<(i64, u32)> {
    CARRIED_BAGS.iter().find_map(|&bag| {
        let c = model.containers.get(&bag)?;
        c.slots
            .iter()
            .filter(|(_, s)| s.item_id != 0 && want(s))
            .map(|(&slot, _)| slot)
            .min()
            .map(|slot| (bag, slot))
    })
}

/// Whether `s` is a hearthstone: the item itself, or anything whose on-use spell is its spell.
fn is_hearthstone(s: &ContainerSlot) -> bool {
    s.item_id == HEARTHSTONE_ITEM_ID || s.use_spell_id == HEARTHSTONE_SPELL_ID
}

/// A bag's free slots: every index up to `num_slots` the app has pushed no slot for, resolved or
/// still in flight. `None` for a bag that is not there.
fn free_slots(model: &Model, bag: i64) -> Option<Vec<u32>> {
    let c = model.containers.get(&bag)?;
    Some(
        (1..=c.num_slots)
            .filter(|slot| !c.slots.contains_key(slot))
            .collect(),
    )
}

/// `(isOpenable, canOpen)` for a template's flags and lock against one instance's flags: a
/// lootable item opens once its lock is off, a wrapped gift always opens, and unused wrapping
/// paper is not openable at all.
pub(super) fn openable(template_flags: u32, lock_id: u32, instance_flags: u32) -> (bool, bool) {
    if template_flags & ITEM_FLAG_WRAPPER != 0 && instance_flags & ITEM_DYNFLAG_WRAPPED != 0 {
        return (true, true);
    }
    let lootable = template_flags & ITEM_FLAG_LOOTABLE != 0;
    (
        lootable,
        lootable && (lock_id == 0 || instance_flags & ITEM_DYNFLAG_UNLOCKED != 0),
    )
}

/// The `[Name]` of a chat link: the per-instance name, random suffix included.
pub(super) fn link_name(link: &str) -> Option<&str> {
    let open = link.find("|h[")? + 3;
    let close = link[open..].find("]|h")? + open;
    Some(&link[open..close])
}

/// Weapon subclasses whose name the bag search does not match: the one- and two-handed axes,
/// maces and swords, polearms, staves, fist weapons, daggers and spears. Searching "sword"
/// then finds items *named* sword rather than every blade carried.
const UNSEARCHED_WEAPON_SUBCLASSES: [u32; 11] = [0, 1, 4, 5, 6, 7, 8, 10, 13, 15, 17];
const ITEM_CLASS_WEAPON: u32 = 2;
const INVTYPE_CLOAK: u32 = 16;

/// Whether the bag search `needle` (already lower-cased, not empty) matches the item in `s`:
/// a substring of the name of an equipment set holding this very item, of the item's name, of
/// its subclass name, or of its equip-slot name. An item whose template has not arrived
/// matches, so a search never hides something it cannot yet judge.
fn search_matches(lua: &Lua, model: &Model, s: &ContainerSlot, needle: &str) -> bool {
    let has = |text: &str| text.to_lowercase().contains(needle);
    if model
        .equipment_sets
        .names_holding(s.guid)
        .iter()
        .any(|name| has(name))
    {
        return true;
    }
    let Some(t) = model.item_templates.get(&s.item_id) else {
        return true;
    };
    if has(&t.name) || s.link.as_deref().and_then(link_name).is_some_and(has) {
        return true;
    }
    let subclass_searched = t.inventory_type != INVTYPE_CLOAK
        && !(t.class == ITEM_CLASS_WEAPON && UNSEARCHED_WEAPON_SUBCLASSES.contains(&t.subclass));
    if subclass_searched && t.item_sub_type.as_deref().is_some_and(has) {
        return true;
    }
    // The slot's name is the localized global named by its `INVTYPE_*` token.
    let token = crate::script::item_stats::equip_loc_token(t.inventory_type);
    !token.is_empty()
        && lua
            .globals()
            .raw_get::<Option<String>>(token)
            .ok()
            .flatten()
            .is_some_and(|name| has(&name))
}

/// The three sort preferences' CVar rows. A row is declared the first time its getter or setter
/// runs, exactly as `RegisterCVar` would declare it, so the host saves it with the rest.
const SORT_RIGHT_TO_LEFT: &str = "sortBagsRightToLeft";
const BACKPACK_AUTOSORT_DISABLED: &str = "backpackAutosortDisabled";
const BANK_AUTOSORT_DISABLED: &str = "bankAutosortDisabled";

fn ensure_pref(model: &mut Model, name: &str) {
    let key = name.to_ascii_lowercase();
    if model.cvars.contains_key(&key) {
        return;
    }
    let default = "0".to_string();
    let saved = model.cvars_saved_base.get(&key).cloned();
    model
        .cvar_registrations
        .push((name.to_string(), default.clone()));
    model.cvars.insert(
        key,
        CvarSlot {
            name: name.to_string(),
            value: saved.unwrap_or_else(|| default.clone()),
            default,
            latched: false,
            pending: None,
            temp_original: None,
        },
    );
}

fn pref(model: &mut Model, name: &str) -> bool {
    ensure_pref(model, name);
    model
        .cvars
        .get(&name.to_ascii_lowercase())
        .is_some_and(|slot| slot.value == "1")
}

fn set_pref(model: &mut Model, name: &str, on: bool) {
    ensure_pref(model, name);
    write_cvar(model, name, if on { "1" } else { "0" }.to_string(), None);
}

/// A Lua truth value as the setters read it: nil, false and 0 are off.
fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Nil) | Some(Value::Boolean(false)) => false,
        Some(Value::Integer(0)) => false,
        Some(Value::Number(n)) => *n != 0.0,
        Some(_) => true,
    }
}

/// `C_Container.GetItemCooldown(itemInfo)` and the bare `GetItemCooldown`: the cooldown of the
/// first carried or worn copy of the item, `(0, 0, 0)` for an item that is cold, not held, or
/// not an item at all.
fn item_cooldown(lua: &Lua, item: Value) -> mlua::Result<(f64, f64, i64)> {
    let now: f64 = lua.globals().get("__benilla_now").unwrap_or(0.0);
    let model = lua.app_data_ref::<Model>().expect("model app_data");
    let cold = (0.0, 0.0, 0);
    let Some(item_id) = super::item::item_info_ref(&model, &item) else {
        return Ok(cold);
    };
    if let Some(&(start, duration, enabled)) = find_carried(&model, |s| s.item_id == item_id)
        .and_then(|pos| model.container_cooldowns.get(&pos))
    {
        if start + duration > now || !enabled {
            return Ok((start, duration, i64::from(enabled)));
        }
    }
    let worn = model
        .inventory_slots
        .iter()
        .flatten()
        .filter(|s| s.item_id == item_id)
        .find_map(|s| s.cooldown);
    Ok(match worn {
        Some((start_ms, duration_ms, enabled)) => (
            start_ms as f64 / 1000.0,
            f64::from(duration_ms) / 1000.0,
            i64::from(enabled),
        ),
        None => cold,
    })
}

pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    // `HEARTHSTONE_ITEM_ID`: the bare global modern FrameXML declares beside
    // `C_Container.PlayerHasHearthstone`/`UseHearthstone` (the two verbs below), which is why it
    // installs here rather than in a constants file of its own. 1.12 has no such global —
    // `reference/1.12-globals.tsv` has no row for it — and the corpus assumes it exists:
    //
    //   * `pfQuest/database.lua:2217-2241` — **the reason this is not cosmetic.** The file's last
    //     block decides whether the server speaks the same locale as pfQuest's shipped databases
    //     by comparing the Hearthstone's live name against `pfDB["items"][loc][HEARTHSTONE_ITEM_ID]`,
    //     and `pfDatabase.localized = true` is set *inside* that comparison's `if`. With the global
    //     nil, `C_Item.IsItemDataCachedByID(nil)` is false, `Item:CreateFromItemID(nil)` makes an
    //     empty item whose `ContinueOnItemLoad` poll can never resolve, so `localized` stays nil
    //     for the session — and pfQuest's `OnUpdate` returns at `quest.lua:352` on every frame
    //     before it reaches `UpdateQuestlog` or `SearchQuests`. That is the whole addon's quest
    //     tracker, map pins and minimap icons, off, with nothing logged: reading `t[nil]` is legal
    //     in Lua and the never-firing callback raises nothing.
    //   * `pfUI/libs/libbagsort.lua:19` and `pfUI/modules/itemcount.lua:16` compare a bag slot's
    //     item id against it; a nil there is a silently-never-taken branch, not a raise.
    lua.globals()
        .set("HEARTHSTONE_ITEM_ID", HEARTHSTONE_ITEM_ID)?;

    let t = lua.create_table()?;

    t.set(
        "GetContainerItemID",
        lua.create_function(|lua, (bag, slot): (i64, u32)| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(item_id_at(&model, bag, slot).map(i64::from))
        })?,
    )?;

    t.set(
        "HasContainerItem",
        lua.create_function(|lua, (bag, slot): (i64, u32)| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(item_id_at(&model, bag, slot).is_some())
        })?,
    )?;

    // GetContainerItemInfo(bag, slot [, buf]) -> a table, nil for an empty slot.
    //
    // The fields the slot itself knows are always set. The five that come from the item's
    // template (`iconFileID`, `quality`, `hasLoot`, `hasNoValue`, `itemName`) are left out until
    // the template has arrived, so a reader can tell "not known yet" from "false". A caller's
    // `buf` is filled in place and handed back, with every field this call does not set cleared
    // so a reused table carries nothing over from the last slot. `quantity`, `itemLink` and
    // `noValue` are the same facts under the names later clients gave them.
    t.set(
        "GetContainerItemInfo",
        lua.create_function(|lua, (bag, slot, buf): (i64, u32, Option<Table>)| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(s) = slot_at(&model, bag, slot) else {
                return Ok(Value::Nil);
            };
            let info = match buf {
                Some(buf) => {
                    for key in [
                        "iconFileID",
                        "stackCount",
                        "isLocked",
                        "quality",
                        "isReadable",
                        "hasLoot",
                        "hyperlink",
                        "isFiltered",
                        "hasNoValue",
                        "itemID",
                        "isBound",
                        "itemName",
                        "quantity",
                        "itemLink",
                        "noValue",
                    ] {
                        buf.raw_set(key, Value::Nil)?;
                    }
                    buf
                }
                None => lua.create_table()?,
            };
            info.raw_set("itemID", s.item_id)?;
            info.raw_set("stackCount", s.count)?;
            info.raw_set("quantity", s.count)?;
            info.raw_set("isLocked", s.locked)?;
            info.raw_set("isReadable", s.readable)?;
            info.raw_set("isBound", s.already_bound)?;
            let filtered = !model.item_search.is_empty()
                && !search_matches(lua, &model, s, &model.item_search);
            info.raw_set("isFiltered", filtered)?;
            if let Some(link) = &s.link {
                info.raw_set("hyperlink", link.as_str())?;
                info.raw_set("itemLink", link.as_str())?;
            }
            if let Some(t) = model.item_templates.get(&s.item_id) {
                if let Some(texture) = s.texture.as_deref().filter(|t| !t.is_empty()) {
                    info.raw_set("iconFileID", texture)?;
                }
                info.raw_set("quality", s.quality.unwrap_or(t.quality))?;
                info.raw_set("hasLoot", t.flags & ITEM_FLAG_LOOTABLE != 0)?;
                info.raw_set("hasNoValue", t.sell_price == 0)?;
                info.raw_set("noValue", t.sell_price == 0)?;
                let name = s.link.as_deref().and_then(link_name).unwrap_or(&t.name);
                info.raw_set("itemName", name)?;
            }
            Ok(Value::Table(info))
        })?,
    )?;

    // SetItemSearch(text): the bag search. Stored lower-cased; `INVENTORY_SEARCH_UPDATE` fires
    // only when the stored text actually changed, and an empty string clears the search.
    t.set(
        "SetItemSearch",
        lua.create_function(|lua, text: Value| {
            let text = match &text {
                Value::String(s) => s.to_str().map(|s| s.to_lowercase()).unwrap_or_default(),
                Value::Integer(i) => i.to_string(),
                Value::Number(n) => n.to_string(),
                _ => String::new(),
            };
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            if model.item_search != text {
                model.item_search = text;
                model
                    .pending_events
                    .push(("INVENTORY_SEARCH_UPDATE".to_string(), Vec::new()));
            }
            Ok(())
        })?,
    )?;
    // IsContainerFiltered(bag): with a search active, whether nothing in the bag matches it —
    // which an empty bag, a bag that is not there and a closed bank all satisfy.
    t.set(
        "IsContainerFiltered",
        lua.create_function(|lua, bag: Option<i64>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            if model.item_search.is_empty() {
                return Ok(false);
            }
            let any_match = bag
                .and_then(|bag| model.containers.get(&bag))
                .is_some_and(|c| {
                    c.slots.values().any(|s| {
                        s.item_id != 0 && search_matches(lua, &model, s, &model.item_search)
                    })
                });
            Ok(!any_match)
        })?,
    )?;

    t.set("GetItemCooldown", lua.create_function(item_cooldown)?)?;
    lua.globals()
        .set("GetItemCooldown", lua.create_function(item_cooldown)?)?;

    // (current, maximum), or nothing at all for a slot whose item has no durability.
    t.set(
        "GetContainerItemDurability",
        lua.create_function(|lua, (bag, slot): (i64, u32)| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(
                match slot_at(&model, bag, slot).and_then(|s| s.durability) {
                    Some((cur, max)) => MultiValue::from_vec(vec![
                        Value::Integer(i64::from(cur)),
                        Value::Integer(i64::from(max)),
                    ]),
                    None => MultiValue::new(),
                },
            )
        })?,
    )?;

    // (freeSlots, bagFamily); a bag that is not there answers the single value 0.
    t.set(
        "GetContainerNumFreeSlots",
        lua.create_function(|lua, bag: i64| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(free) = free_slots(&model, bag) else {
                return Ok(MultiValue::from_vec(vec![Value::Integer(0)]));
            };
            let family = super::equipment_set::bag_family(&model, bag).unwrap_or(0);
            Ok(MultiValue::from_vec(vec![
                Value::Integer(free.len() as i64),
                Value::Integer(i64::from(family)),
            ]))
        })?,
    )?;

    // An array of free slot indices: `{}` for a full bag, nothing for a bag that is not there.
    t.set(
        "GetContainerFreeSlots",
        lua.create_function(|lua, bag: i64| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(match free_slots(&model, bag) {
                Some(free) => {
                    MultiValue::from_vec(vec![Value::Table(lua.create_sequence_from(free)?)])
                }
                None => MultiValue::new(),
            })
        })?,
    )?;

    // Free slots an arbitrary item could go in: the backpack and the worn bags of family 0. A
    // quiver's or a soul bag's free slots are not free for anything else.
    t.set(
        "CalculateTotalNumberOfFreeBagSlots",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(CARRIED_BAGS
                .iter()
                .filter(|&&bag| super::equipment_set::bag_family(&model, bag).unwrap_or(0) == 0)
                .filter_map(|&bag| free_slots(&model, bag))
                .map(|free| free.len())
                .sum::<usize>())
        })?,
    )?;

    // Always a table: {isQuestItem, questID, isActive}. `questID` is the quest the item starts
    // (absent for none) and `isActive` whether that quest is in the log. A quest item is one of
    // the Quest class or one that binds as a quest item.
    t.set(
        "GetContainerItemQuestInfo",
        lua.create_function(|lua, (bag, slot): (Option<i64>, Option<u32>)| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let info = lua.create_table()?;
            let template = bag
                .zip(slot)
                .and_then(|(bag, slot)| item_id_at(&model, bag, slot))
                .and_then(|id| model.item_templates.get(&id));
            let quest_id = template.map_or(0, |t| t.start_quest);
            info.raw_set(
                "isQuestItem",
                template.is_some_and(|t| t.class == 12 || t.bonding == 4),
            )?;
            if quest_id != 0 {
                info.raw_set("questID", quest_id)?;
            }
            info.raw_set(
                "isActive",
                quest_id != 0
                    && model
                        .quest_log
                        .entries
                        .iter()
                        .any(|e| !e.is_header && e.quest_id == quest_id),
            )?;
            Ok(info)
        })?,
    )?;

    // (inSet, setList): whether a saved equipment set holds this very item, and the sets' names
    // joined with the client's list delimiter. `false` alone for an item in no set.
    t.set(
        "GetContainerItemEquipmentSetInfo",
        lua.create_function(|lua, (bag, slot): (Option<i64>, Option<u32>)| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let names = bag
                .zip(slot)
                .and_then(|(bag, slot)| slot_at(&model, bag, slot))
                .map(|s| model.equipment_sets.names_holding(s.guid))
                .unwrap_or_default();
            if names.is_empty() {
                return Ok((false, Value::Nil));
            }
            let delimiter = lua
                .globals()
                .raw_get::<Option<String>>("PLAYER_LIST_DELIMITER")
                .ok()
                .flatten()
                .unwrap_or_else(|| ", ".to_string());
            Ok((
                true,
                Value::String(lua.create_string(names.join(&delimiter))?),
            ))
        })?,
    )?;

    // See the module header: 0 for every slot.
    t.set(
        "GetContainerItemRepairCost",
        lua.create_function(|_, _: MultiValue| Ok(0))?,
    )?;

    // GetContainerItemCharges(bag, slot) -> uses left in the whole stack: the stack count times
    // the uses each item still has. An item with a countdown charge pool (the instance's
    // `SPELL_CHARGES` runs negative) has that many uses; anything else has one. nil for an empty
    // slot only.
    //
    // pfUI's bag module compares this with `> 1` unguarded (`modules/bags.lua:452`), but only
    // inside `if count == 1`, so it never asks about an empty slot.
    t.set(
        "GetContainerItemCharges",
        lua.create_function(|lua, (bag, slot): (i64, u32)| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(slot_at(&model, bag, slot).map(|s| {
                let uses = if s.raw.spell_charges < 0 {
                    s.raw.spell_charges.unsigned_abs()
                } else {
                    s.charges.max(1)
                };
                i64::from(uses) * i64::from(s.count.max(1))
            }))
        })?,
    )?;

    // (isOpenable, canOpen); both nil for an empty slot or an item whose template is not in yet.
    t.set(
        "IsContainerItemOpenable",
        lua.create_function(|lua, (bag, slot): (i64, u32)| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(slot_at(&model, bag, slot)
                .and_then(|s| Some((s, model.item_templates.get(&s.item_id)?)))
                .map(|(s, t)| openable(t.flags, t.lock_id, s.flags))
                .unzip())
        })?,
    )?;

    // The id of the hearthstone carried, nil for none.
    t.set(
        "PlayerHasHearthstone",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(find_carried(&model, is_hearthstone)
                .and_then(|(bag, slot)| item_id_at(&model, bag, slot)))
        })?,
    )?;
    // The same right-click `UseContainerItem` queues, on the hearthstone's own slot.
    t.set(
        "UseHearthstone",
        lua.create_function(|lua, ()| {
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            let Some((bag, slot)) = find_carried(&model, is_hearthstone) else {
                return Ok(false);
            };
            model.container_uses.push((bag, slot));
            Ok(true)
        })?,
    )?;

    // SwapItems/MoveItem: queued exactly as `PickupContainerItem`'s own place-onto-another-slot
    // leg does (`script/container.rs`'s `queue_move`), just without needing the cursor round
    // trip; both answer whether the source actually held an item to move.
    t.set(
        "SwapItems",
        lua.create_function(
            |lua, (src_bag, src_slot, dst_bag, dst_slot): (i64, u32, i64, u32)| {
                let mut model = lua.app_data_mut::<Model>().expect("model app_data");
                if item_id_at(&model, src_bag, src_slot).is_none() {
                    return Ok(false);
                }
                model.container_moves.push(ContainerMove {
                    src_bag,
                    src_slot,
                    dst_bag,
                    dst_slot,
                    count: None,
                });
                Ok(true)
            },
        )?,
    )?;
    // A count outside 1..=255 is refused: the split packet carries it in one byte.
    t.set(
        "MoveItem",
        lua.create_function(
            |lua, (src_bag, src_slot, dst_bag, dst_slot, count): (i64, u32, i64, u32, i64)| {
                let mut model = lua.app_data_mut::<Model>().expect("model app_data");
                let Some(stack) = slot_at(&model, src_bag, src_slot).map(|s| s.count) else {
                    return Ok(false);
                };
                let Some(count) = u32::try_from(count).ok().filter(|c| (1..=255).contains(c))
                else {
                    return Ok(false);
                };
                model.container_moves.push(ContainerMove {
                    src_bag,
                    src_slot,
                    dst_bag,
                    dst_slot,
                    count: (count < stack).then_some(count),
                });
                Ok(true)
            },
        )?,
    )?;
    // AutoStoreItem(srcBag, srcSlot [, dstBag]) -> whether the request went out. Served:
    // carried -> the inventory (0) or one worn bag (1..=4), and bank -> the inventory (0), all
    // of which are the store `PutItemInBag`/`PutItemInBackpack` queue. A deposit (carried -> -1)
    // is refused: the server takes it as a different packet, which no stock gesture here sends.
    t.set(
        "AutoStoreItem",
        lua.create_function(
            |lua, (src_bag, src_slot, dst_bag): (i64, u32, Option<i64>)| {
                let mut model = lua.app_data_mut::<Model>().expect("model app_data");
                let dst_bag = dst_bag.unwrap_or(0);
                let from_carried = (0..=4).contains(&src_bag);
                let from_bank = src_bag == -1 || (5..=10).contains(&src_bag);
                let served = match dst_bag {
                    0 => from_carried || (from_bank && model.bank.is_some()),
                    1..=4 => from_carried,
                    _ => false,
                };
                if !served || item_id_at(&model, src_bag, src_slot).is_none() {
                    return Ok(false);
                }
                model.bag_autostores.push(BagAutoStore {
                    src_bag,
                    src_slot,
                    dst_bag,
                    count: None,
                });
                Ok(true)
            },
        )?,
    )?;

    // See the module header on why neither sorts.
    t.set("SortBags", lua.create_function(|_, ()| Ok(()))?)?;
    t.set("SortBankBags", lua.create_function(|_, ()| Ok(()))?)?;

    for (getter, setter, cvar) in [
        (
            "GetSortBagsRightToLeft",
            "SetSortBagsRightToLeft",
            SORT_RIGHT_TO_LEFT,
        ),
        (
            "GetBackpackAutosortDisabled",
            "SetBackpackAutosortDisabled",
            BACKPACK_AUTOSORT_DISABLED,
        ),
        (
            "GetBankAutosortDisabled",
            "SetBankAutosortDisabled",
            BANK_AUTOSORT_DISABLED,
        ),
    ] {
        t.set(
            getter,
            lua.create_function(move |lua, ()| {
                let mut model = lua.app_data_mut::<Model>().expect("model app_data");
                Ok(pref(&mut model, cvar))
            })?,
        )?;
        t.set(
            setter,
            lua.create_function(move |lua, args: MultiValue| {
                let mut model = lua.app_data_mut::<Model>().expect("model app_data");
                set_pref(&mut model, cvar, truthy(args.front()));
                Ok(())
            })?,
        )?;
    }

    Ok(t)
}

#[cfg(test)]
mod tests {
    use crate::script::{ContainerSlot, ContainerState, UiScript};

    fn backpack_with(slot: u32, item_id: u32, count: u32) -> ContainerState {
        let mut slots = std::collections::HashMap::new();
        slots.insert(
            slot,
            ContainerSlot {
                item_id,
                count,
                ..Default::default()
            },
        );
        ContainerState {
            name: Some("Backpack".into()),
            num_slots: 16,
            slots,
        }
    }

    #[test]
    fn basic_item_reads_wrap_the_stock_slot_data() {
        let mut s = UiScript::new().unwrap();
        s.set_container(0, Some(backpack_with(1, 117, 5)));

        assert_eq!(
            s.eval::<i64>("return C_Container.GetContainerItemID(0, 1)")
                .unwrap(),
            117
        );
        assert!(s
            .eval::<bool>("return C_Container.HasContainerItem(0, 1)")
            .unwrap());
        assert!(!s
            .eval::<bool>("return C_Container.HasContainerItem(0, 2)")
            .unwrap());
        assert_eq!(
            s.eval::<i64>("local info = C_Container.GetContainerItemInfo(0, 1) return info.itemID")
                .unwrap(),
            117
        );
        assert_eq!(
            s.eval::<i64>(
                "local info = C_Container.GetContainerItemInfo(0, 1) return info.quantity"
            )
            .unwrap(),
            5
        );
        assert!(s
            .eval::<bool>("return C_Container.GetContainerItemInfo(0, 2) == nil")
            .unwrap());
    }

    #[test]
    fn free_slots_exclude_every_known_key_resolved_or_not() {
        let mut s = UiScript::new().unwrap();
        let mut state = backpack_with(1, 117, 5);
        state.num_slots = 4;
        state.slots.insert(3, ContainerSlot::default()); // in-flight, still "known"
        s.set_container(0, Some(state));

        assert_eq!(
            s.eval::<i64>("return C_Container.GetContainerNumFreeSlots(0)")
                .unwrap(),
            2,
            "slots 2 and 4 only"
        );
        assert_eq!(
            s.eval::<Vec<i64>>("return C_Container.GetContainerFreeSlots(0)")
                .unwrap(),
            vec![2, 4]
        );
        // The second value is the bag's family, 0 for the backpack; a bag that is not there
        // answers one value and no free-slot table at all.
        assert_eq!(
            s.eval::<(i64, i64)>("return C_Container.GetContainerNumFreeSlots(0)")
                .unwrap(),
            (2, 0)
        );
        assert_eq!(
            s.arity("C_Container.GetContainerNumFreeSlots(3)").unwrap(),
            1
        );
        assert_eq!(
            s.eval::<i64>("return C_Container.GetContainerNumFreeSlots(3)")
                .unwrap(),
            0
        );
        assert_eq!(s.arity("C_Container.GetContainerFreeSlots(3)").unwrap(), 0);
    }

    /// A quiver's free slots are the quiver's: they are reported with its family and left out of
    /// the count of slots any item could take.
    #[test]
    fn a_special_bags_free_slots_carry_its_family_and_are_not_counted_as_general() {
        let mut s = UiScript::new().unwrap();
        let mut state = backpack_with(1, 117, 5);
        state.num_slots = 4;
        s.set_container(0, Some(state));
        let mut quiver = backpack_with(1, 2512, 200);
        quiver.num_slots = 6;
        s.set_container(1, Some(quiver));
        let mut slots: crate::script::InventorySlots = Default::default();
        slots[20] = Some(crate::script::InvSlotView {
            item_id: 2101,
            ..Default::default()
        });
        s.set_inventory_slots(slots);
        s.set_item_template(
            2101,
            crate::script::ItemTemplateView {
                name: "Light Quiver".into(),
                bag_family: 1,
                ..Default::default()
            },
        );
        assert_eq!(
            s.eval::<(i64, i64)>("return C_Container.GetContainerNumFreeSlots(1)")
                .unwrap(),
            (5, 1)
        );
        assert_eq!(
            s.eval::<i64>("return C_Container.CalculateTotalNumberOfFreeBagSlots()")
                .unwrap(),
            3,
            "the backpack's three; the quiver's five take arrows only"
        );
    }

    #[test]
    fn hearthstone_lookup_scans_the_carried_bags() {
        let mut s = UiScript::new().unwrap();
        assert!(s
            .eval::<bool>("return C_Container.PlayerHasHearthstone() == nil")
            .unwrap());
        s.set_container(2, Some(backpack_with(3, 6948, 1)));
        assert_eq!(
            s.eval::<Option<i64>>("return C_Container.PlayerHasHearthstone()")
                .unwrap(),
            Some(6948),
            "the id of the stone found, so a caller can name it"
        );
        assert!(s
            .eval::<bool>("return C_Container.UseHearthstone()")
            .unwrap());
        assert_eq!(s.take_container_uses(), vec![(2, 3)]);

        // An item that casts the Hearthstone's spell on use counts, under its own id.
        let mut other = backpack_with(2, 50_001, 1);
        other.slots.get_mut(&2).unwrap().use_spell_id = 8690;
        s.set_container(2, Some(other));
        assert_eq!(
            s.eval::<Option<i64>>("return C_Container.PlayerHasHearthstone()")
                .unwrap(),
            Some(50_001)
        );
    }

    #[test]
    fn swap_and_move_queue_container_moves() {
        let mut s = UiScript::new().unwrap();
        s.set_container(0, Some(backpack_with(1, 117, 5)));

        assert!(s
            .eval::<bool>("return C_Container.SwapItems(0, 1, 0, 2)")
            .unwrap());
        assert_eq!(
            s.take_container_moves(),
            vec![crate::script::ContainerMove {
                src_bag: 0,
                src_slot: 1,
                dst_bag: 0,
                dst_slot: 2,
                count: None,
            }]
        );

        assert!(
            !s.eval::<bool>("return C_Container.SwapItems(0, 9, 0, 2)")
                .unwrap(),
            "nothing in slot 9"
        );

        assert!(s
            .eval::<bool>("return C_Container.MoveItem(0, 1, 0, 2, 3)")
            .unwrap());
        assert_eq!(
            s.take_container_moves(),
            vec![crate::script::ContainerMove {
                src_bag: 0,
                src_slot: 1,
                dst_bag: 0,
                dst_slot: 2,
                count: Some(3),
            }],
            "partial, below the 5-stack"
        );

        for count in [0, 256] {
            assert!(
                !s.eval::<bool>(&format!("return C_Container.MoveItem(0, 1, 0, 2, {count})"))
                    .unwrap(),
                "a count outside 1..=255 is refused"
            );
        }
        assert!(s.take_container_moves().is_empty());

        assert!(s
            .eval::<bool>("return C_Container.MoveItem(0, 1, 0, 2, 5)")
            .unwrap());
        assert_eq!(
            s.take_container_moves(),
            vec![crate::script::ContainerMove {
                src_bag: 0,
                src_slot: 1,
                dst_bag: 0,
                dst_slot: 2,
                count: None,
            }],
            "the whole stack reads as a plain move, no split"
        );
    }

    #[test]
    fn autostore_queues_the_served_pairs_and_answers_whether_it_did() {
        let mut s = UiScript::new().unwrap();
        s.set_container(0, Some(backpack_with(1, 117, 5)));
        assert!(s
            .eval::<bool>("return C_Container.AutoStoreItem(0, 1)")
            .unwrap());
        assert!(
            !s.eval::<bool>("return C_Container.AutoStoreItem(0, 9)")
                .unwrap(),
            "an empty source"
        );
        assert!(
            !s.eval::<bool>("return C_Container.AutoStoreItem(0, 1, -1)")
                .unwrap(),
            "a deposit is not served"
        );
        assert!(
            !s.eval::<bool>("return C_Container.AutoStoreItem(0, 1, 7)")
                .unwrap(),
            "a bank bag is not a destination"
        );
        assert!(s
            .eval::<bool>("return C_Container.AutoStoreItem(0, 1, 2)")
            .unwrap());
        let store = |dst_bag| crate::script::BagAutoStore {
            src_bag: 0,
            src_slot: 1,
            dst_bag,
            count: None,
        };
        assert_eq!(s.take_bag_autostores(), vec![store(0), store(2)]);
    }

    #[test]
    fn sort_toggles_are_cvar_rows_the_host_persists() {
        let mut s = UiScript::new().unwrap();
        assert!(!s
            .eval::<bool>("return C_Container.GetSortBagsRightToLeft()")
            .unwrap());
        s.eval::<()>("C_Container.SetSortBagsRightToLeft(true)")
            .unwrap();
        assert!(s
            .eval::<bool>("return C_Container.GetSortBagsRightToLeft()")
            .unwrap());
        assert_eq!(
            s.eval::<String>(r#"return GetCVar("sortBagsRightToLeft")"#)
                .unwrap(),
            "1"
        );
        // 0 is "off" to a caller written against the 1/0 convention.
        s.eval::<()>("C_Container.SetSortBagsRightToLeft(0)")
            .unwrap();
        assert!(!s
            .eval::<bool>("return C_Container.GetSortBagsRightToLeft()")
            .unwrap());

        s.eval::<()>("C_Container.SetBackpackAutosortDisabled(true)")
            .unwrap();
        assert!(s
            .eval::<bool>("return C_Container.GetBackpackAutosortDisabled()")
            .unwrap());
        s.eval::<()>("C_Container.SetBankAutosortDisabled(true)")
            .unwrap();
        assert!(s
            .eval::<bool>("return C_Container.GetBankAutosortDisabled()")
            .unwrap());
        // Each row was declared to the host, which is what gets it saved.
        let declared: Vec<String> = s
            .model_mut()
            .cvar_registrations
            .iter()
            .map(|(name, _)| name.clone())
            .collect();
        for name in [
            "sortBagsRightToLeft",
            "backpackAutosortDisabled",
            "bankAutosortDisabled",
        ] {
            assert!(declared.iter().any(|d| d == name), "{name} not declared");
        }

        // No-ops that must not raise.
        s.eval::<()>("C_Container.SortBags() C_Container.SortBankBags()")
            .unwrap();
        assert!(s.take_container_moves().is_empty());
    }

    #[test]
    fn durability_quest_set_and_openable_reads_have_the_documented_shapes() {
        let mut s = UiScript::new().unwrap();
        let mut state = backpack_with(1, 117, 1);
        state.slots.get_mut(&1).unwrap().durability = Some((40, 100));
        state.slots.insert(
            2,
            ContainerSlot {
                item_id: 4632,
                count: 1,
                ..Default::default()
            },
        );
        state.slots.insert(
            3,
            ContainerSlot {
                item_id: 4632,
                count: 1,
                flags: 0x4,
                ..Default::default()
            },
        );
        s.set_container(0, Some(state));
        s.set_item_template(
            4632,
            crate::script::ItemTemplateView {
                name: "Ornate Bronze Lockbox".into(),
                flags: 0x4,
                lock_id: 5,
                class: 12,
                start_quest: 77,
                ..Default::default()
            },
        );

        assert_eq!(
            s.eval::<(i64, i64)>("return C_Container.GetContainerItemDurability(0, 1)")
                .unwrap(),
            (40, 100)
        );
        assert_eq!(
            s.arity("C_Container.GetContainerItemDurability(0, 2)")
                .unwrap(),
            0,
            "no durability is no values, not a pair of nils"
        );
        assert_eq!(
            s.eval::<String>(
                r#"local q = C_Container.GetContainerItemQuestInfo(0, 2)
                   local none = C_Container.GetContainerItemQuestInfo(0, 9)
                   return tostring(q.isQuestItem) .. tostring(q.questID) .. tostring(q.isActive)
                       .. tostring(none.isQuestItem) .. tostring(none.questID)
                       .. tostring(none.isActive)"#
            )
            .unwrap(),
            "true77falsefalsenilfalse"
        );
        assert_eq!(
            s.eval::<(bool, Option<String>)>(
                "return C_Container.GetContainerItemEquipmentSetInfo(0, 1)"
            )
            .unwrap(),
            (false, None)
        );
        assert_eq!(
            s.eval::<i64>("return C_Container.GetContainerItemRepairCost(0, 1)")
                .unwrap(),
            0
        );
        // A locked box is openable but cannot be opened; the same box with its lock off can.
        assert_eq!(
            s.eval::<(bool, bool)>("return C_Container.IsContainerItemOpenable(0, 2)")
                .unwrap(),
            (true, false)
        );
        assert_eq!(
            s.eval::<(bool, bool)>("return C_Container.IsContainerItemOpenable(0, 3)")
                .unwrap(),
            (true, true)
        );
        // An item with no template yet, and an empty slot, are "not known": two nils.
        for slot in [1, 9] {
            assert!(s
                .eval::<bool>(&format!(
                    "local a, b = C_Container.IsContainerItemOpenable(0, {slot}) \
                     return a == nil and b == nil"
                ))
                .unwrap());
        }
    }

    #[test]
    fn an_item_in_a_saved_set_names_its_sets() {
        let mut s = UiScript::new().unwrap();
        let mut slots: crate::script::InventorySlots = Default::default();
        slots[1] = Some(crate::script::InvSlotView {
            item_id: 100,
            guid: 0xA1,
            ..Default::default()
        });
        s.set_inventory_slots(slots);
        s.run(
            r#"C_EquipmentSet.CreateEquipmentSet("Tank")
               C_EquipmentSet.CreateEquipmentSet("Fire")"#,
        )
        .unwrap();
        let mut state = backpack_with(1, 100, 1);
        state.slots.get_mut(&1).unwrap().guid = 0xA1;
        s.set_container(0, Some(state));
        assert_eq!(
            s.eval::<(bool, String)>("return C_Container.GetContainerItemEquipmentSetInfo(0, 1)")
                .unwrap(),
            (true, "Tank, Fire".to_string())
        );
    }

    #[test]
    fn item_info_carries_template_fields_only_once_the_template_is_in() {
        let mut s = UiScript::new().unwrap();
        let mut state = backpack_with(1, 117, 5);
        {
            let slot = state.slots.get_mut(&1).unwrap();
            slot.texture = Some("Interface\\Icons\\INV_Misc_Food_14".into());
            slot.link = Some("|cffffffff|Hitem:117:0:0:0|h[Tough Jerky]|h|r".into());
        }
        s.set_container(0, Some(state));
        assert_eq!(
            s.eval::<String>(
                r#"local i = C_Container.GetContainerItemInfo(0, 1)
                   return i.itemID .. "," .. i.stackCount .. "," .. tostring(i.isLocked) .. ","
                       .. tostring(i.isFiltered) .. "," .. tostring(i.iconFileID) .. ","
                       .. tostring(i.hasNoValue) .. "," .. tostring(i.itemName)"#
            )
            .unwrap(),
            "117,5,false,false,nil,nil,nil"
        );
        s.set_item_template(
            117,
            crate::script::ItemTemplateView {
                name: "Tough Jerky".into(),
                quality: 1,
                sell_price: 1,
                ..Default::default()
            },
        );
        // A caller's own table is filled and handed back, with stale fields cleared.
        assert_eq!(
            s.eval::<String>(
                r#"local buf = { stale = 1, hasLoot = "old" }
                   local i = C_Container.GetContainerItemInfo(0, 1, buf)
                   assert(i == buf)
                   return i.itemName .. "," .. i.quality .. "," .. tostring(i.hasLoot) .. ","
                       .. tostring(i.hasNoValue) .. "," .. i.hyperlink .. "," .. i.stale"#
            )
            .unwrap(),
            "Tough Jerky,1,false,false,|cffffffff|Hitem:117:0:0:0|h[Tough Jerky]|h|r,1"
        );
        // An empty slot answers nil and leaves the caller's table alone.
        assert!(s
            .eval::<bool>(
                r#"local buf = { itemID = 5 }
                   return C_Container.GetContainerItemInfo(0, 2, buf) == nil and buf.itemID == 5"#
            )
            .unwrap());
    }

    #[test]
    fn the_bag_search_filters_by_name_and_fires_only_on_a_change() {
        let mut s = UiScript::new().unwrap();
        let mut state = backpack_with(1, 117, 5);
        state.slots.insert(
            2,
            ContainerSlot {
                item_id: 2589,
                count: 3,
                ..Default::default()
            },
        );
        // Slot 3's template never arrives: a search cannot judge it, so it is not hidden.
        state.slots.insert(
            3,
            ContainerSlot {
                item_id: 999,
                count: 1,
                ..Default::default()
            },
        );
        s.set_container(0, Some(state));
        s.set_container(1, Some(backpack_with(1, 117, 1)));
        for (id, name, sub) in [(117, "Tough Jerky", "Food"), (2589, "Linen Cloth", "Cloth")] {
            s.set_item_template(
                id,
                crate::script::ItemTemplateView {
                    name: name.into(),
                    item_sub_type: Some(sub.into()),
                    ..Default::default()
                },
            );
        }
        s.run(
            r#"searchEvents = 0
               local f = CreateFrame("Frame")
               f:RegisterEvent("INVENTORY_SEARCH_UPDATE")
               f:SetScript("OnEvent", function() searchEvents = searchEvents + 1 end)"#,
        )
        .unwrap();
        assert!(!s
            .eval::<bool>("return C_Container.IsContainerFiltered(0)")
            .unwrap());
        s.run(r#"C_Container.SetItemSearch("LINEN") C_Container.SetItemSearch("linen")"#)
            .unwrap();
        s.tick(0.1);
        assert_eq!(s.eval::<i64>("return searchEvents").unwrap(), 1);
        let filtered = |s: &UiScript, bag: i64, slot: u32| {
            s.eval::<bool>(&format!(
                "return C_Container.GetContainerItemInfo({bag}, {slot}).isFiltered"
            ))
            .unwrap()
        };
        assert!(filtered(&s, 0, 1));
        assert!(!filtered(&s, 0, 2));
        assert!(!filtered(&s, 0, 3));
        assert!(!s
            .eval::<bool>("return C_Container.IsContainerFiltered(0)")
            .unwrap());
        assert!(
            s.eval::<bool>("return C_Container.IsContainerFiltered(1)")
                .unwrap(),
            "nothing in bag 1 matches"
        );
        assert!(
            s.eval::<bool>("return C_Container.IsContainerFiltered(4)")
                .unwrap(),
            "a bag that is not there has nothing matching either"
        );
        // The subclass name matches too.
        s.run(r#"C_Container.SetItemSearch("food")"#).unwrap();
        assert!(!filtered(&s, 0, 1));
        assert!(filtered(&s, 0, 2));
        s.run(r#"C_Container.SetItemSearch("")"#).unwrap();
        s.tick(0.1);
        assert_eq!(s.eval::<i64>("return searchEvents").unwrap(), 3);
        assert!(!filtered(&s, 0, 1));
    }

    /// pfUI's bag module reads this one unguarded — `local charges = ...GetContainerItemCharges(
    /// bag, slot) if charges > 1 then` (`modules/bags.lua:451-452`) — but only inside
    /// `if count == 1`, so only ever for a slot that holds an item. The body below is that block.
    #[test]
    fn container_item_charges_is_the_stacks_uses_and_nil_only_for_an_empty_slot() {
        let mut s = UiScript::new().unwrap();
        let mut state = backpack_with(1, 117, 1);
        // A five-charge pool with two uses spent: the instance's countdown runs negative.
        state.slots.get_mut(&1).unwrap().raw.spell_charges = -3;
        state.slots.get_mut(&1).unwrap().charges = 3;
        // A plain stack: one use each.
        state.slots.insert(
            2,
            ContainerSlot {
                item_id: 118,
                count: 4,
                ..Default::default()
            },
        );
        s.set_container(0, Some(state));

        assert_eq!(
            s.eval::<i64>("return C_Container.GetContainerItemCharges(0, 1)")
                .unwrap(),
            3
        );
        assert_eq!(
            s.eval::<i64>("return C_Container.GetContainerItemCharges(0, 2)")
                .unwrap(),
            4
        );
        for call in [
            "C_Container.GetContainerItemCharges(0, 3)",
            "C_Container.GetContainerItemCharges(5, 1)",
        ] {
            assert!(s.eval::<bool>(&format!("return {call} == nil")).unwrap());
        }

        // `modules/bags.lua:446-455`, transcribed.
        s.run(
            r#"
            local bag, slot = 0, 1
            local count = 1
            if count == 1 then
              local charges = C_Container.GetContainerItemCharges(bag, slot)
              if charges > 1 then
                count = charges
              end
            end
            assert(count == 3, "pfUI shows the charge count in the stack corner")
        "#,
        )
        .expect("pfUI's charge block must not raise for an occupied slot");
    }

    #[test]
    fn item_cooldown_scans_carried_bags_by_item_id() {
        let mut s = UiScript::new().unwrap();
        s.tick(100.0);
        let mut state = backpack_with(1, 117, 1);
        state.slots.get_mut(&1).unwrap().cooldown = Some((96_000, 10_000, true));
        s.set_container(0, Some(state));

        assert!(s
            .eval::<bool>(
                "local st, d, e = C_Container.GetItemCooldown(117) return st == 96 and d == 10 and e == 1"
            )
            .unwrap());
        assert!(s
            .eval::<bool>(
                "local st, d, e = C_Container.GetItemCooldown(9999) return st == 0 and d == 0 and e == 0"
            )
            .unwrap());
        // The bare global is the same function, and a link names the item as well as an id does.
        assert!(s
            .eval::<bool>(
                r#"local st, d, e = GetItemCooldown("|cffffffff|Hitem:117:0:0:0|h[X]|h|r")
                   return st == 96 and d == 10 and e == 1"#
            )
            .unwrap());
    }

    /// **pfQuest's locale check, transcribed** (`database.lua:2215-2246`), the last block of the
    /// last file of its `<Include>` — and the single gate the whole addon runs behind:
    /// `quest.lua:352` is `if not pfDatabase.localized then return end`, the first statement of
    /// `pfQuest`'s `OnUpdate`, so until this block sets the flag there is no `UpdateQuestlog`, no
    /// `SearchQuests`, no queue drain, no map node and no tracker row.
    ///
    /// The flag is assigned *inside* `if name and name ~= "" and pfDB["items"][loc] and
    /// pfDB["items"][loc][HEARTHSTONE_ITEM_ID]`, which makes the global load-bearing twice over: as
    /// the argument that decides whether the cached branch is even taken, and as the *key* into
    /// pfQuest's own shipped locale table. So this fails against a nil global (the empty
    /// `Item:CreateFromItemID(nil)` whose poll can never resolve) and against a wrong id (the key
    /// misses and the `if` is never entered) alike — and neither failure raises, which is exactly
    /// why the symptom was an addon that drew nothing with a clean error log.
    #[test]
    fn pfquests_locale_check_sets_its_run_gate_from_the_hearthstone_the_bags_hold() {
        let mut s = UiScript::new().unwrap();
        s.set_container(0, Some(backpack_with(1, 6948, 1)));
        // The bag push is what makes the app query the template (`ui_items/feed.rs`'s
        // `items.template(entry, …)` per slot), so by the time an addon loads the answer is in the
        // store and `IsItemDataCachedByID` takes the synchronous branch — as it does here.
        s.set_item_template(
            6948,
            crate::script::ItemTemplateView {
                name: "Hearthstone".into(),
                quality: 1,
                ..Default::default()
            },
        );
        s.run(
            r#"
            -- pfQuest's own locale table, reduced to the row this check reads
            -- (`db/enUS/items.lua:5642`), and the two objects the block writes through
            local loc = GetLocale()
            pfDB = { items = { [loc] = { [6948] = "Hearthstone" } } }
            pfDatabase = {}
            function pfDatabase:BuildNameIndex() self.name_index_built = true end
            function pfDatabase:BuildStaticRejectSet() self.reject_set_built = true end

            local function RunNameCheck(name)
              if name and name ~= "" and pfDB["items"][loc] and pfDB["items"][loc][HEARTHSTONE_ITEM_ID] then
                if not strfind(name, pfDB["items"][loc][HEARTHSTONE_ITEM_ID], 1) then
                  -- the unlocalized-server arm: swaps the locale tables, not exercised here
                  pfDatabase.swapped = true
                end
                pfDatabase.localized = true
                pfDatabase:BuildNameIndex()
                pfDatabase:BuildStaticRejectSet()
              end
            end

            if C_Item.IsItemDataCachedByID(HEARTHSTONE_ITEM_ID) then
              RunNameCheck(C_Item.GetItemNameByID(HEARTHSTONE_ITEM_ID))
            else
              local item = Item:CreateFromItemID(HEARTHSTONE_ITEM_ID)
              item:ContinueOnItemLoad(function()
                RunNameCheck(item:GetItemName())
              end)
            end
        "#,
        )
        .expect("pfQuest's locale check must not raise");

        assert_eq!(
            s.eval::<Option<bool>>("return pfDatabase.localized")
                .unwrap(),
            Some(true),
            "the run gate every pfQuest feature sits behind (`quest.lua:352`) must be open"
        );
        assert_eq!(
            s.eval::<Option<bool>>("return pfDatabase.swapped").unwrap(),
            None,
            "an enUS server matching the enUS table must not take the locale-swap arm"
        );
        assert_eq!(
            s.eval::<Option<bool>>("return pfDatabase.name_index_built")
                .unwrap(),
            Some(true),
            "and the derived indexes the same block owns got rebuilt"
        );
    }
}
