//! ClassicAPI's `Item` namespace (`C_Item`), plus the bare globals its upstream docs list in the
//! same section. Modern WoW's id-first/table-returning shape over the same item state the stock
//! 1.12 verbs already read: `Model::item_templates` (the `ItemTemplateView` cache every item
//! tooltip renders through), `Model::containers` (bags) and `Model::inventory_slots` (equipment).
//! Signatures are from the upstream repo's own `docs/API.md` (fetched 2026-10-05), not memory.
//!
//! **`ItemLocation` is supported as the plain table addons actually build**: `{bagID=, slotIndex=}`
//! or `{equipmentSlotIndex=}`. Modern WoW wraps those in an `ItemLocation` mixin with
//! `CreateFromBagAndSlot`/`CreateFromEquipmentSlot` constructors, but the mixin is a pure Lua
//! convenience over exactly those two fields and every `C_Item` entry point only ever reads them —
//! so accepting the table is the whole contract, and an addon that builds one by hand (the common
//! case on a backported client, where the mixin may not exist) works unchanged. The mixin itself is
//! not provided here: it belongs with `Mixin`/`CreateFromMixins` in the `Lua` namespace, and
//! inventing a half of it would be worse than leaving it absent.
//!
//! Not built, each for a stated reason rather than a guess (`docs/ADDON_COMPAT.md` carries the
//! same list):
//! - **`GetItemGUID`, `GetItemLocation`, `IsItemGUIDInInventory`, `LockItemByGUID`,
//!   `SetItemByGUID`-adjacent reads**: 1.12's item *instances* have a server guid, but nothing in
//!   this crate's model keys items by it — `ContainerSlot`/`InvSlotView` carry the template id and
//!   the instance's own fields, never the guid. The modern `"Item-Server-…"` guid string has no
//!   source here at all.
//! - **`GetCurrentItemLevel`, `GetDetailedItemLevelInfo`, `GetAverageItemLevel`**: item level is
//!   not in `SMSG_ITEM_QUERY_SINGLE_RESPONSE` and so not in `ItemTemplateView`. 1.12 has no item
//!   level concept exposed to the client at all; the stat budget it would be derived from is
//!   server-side.
//! - **`GetItemStatDelta`, `GetItemStats`**: `ItemTemplateView::stats` is the raw
//!   `(ItemModType, value)` wire list, but the modern shape is keyed by `ITEM_MOD_*_SHORT` *string*
//!   names which are `GlobalStrings`/DBC-resolved app-side, not here. Returning the raw numeric
//!   keys under a modern function name would read as the modern shape and silently mismatch.
//! - **`GetItemUniqueness`, `GetItemSetInfo`, `GetItemSellPrice` by location**: the set and
//!   sell-price facts *are* available and are exposed under their own `*ByID` entries.
//!   (`GetItemUniquenessByID` **is** built now, beside the other `by_id!` verbs — the pair-shape
//!   objection recorded here did not survive contact with the one real caller; see its comment.)
//! - **`LockItem`/`UnlockItem`/`UnlockAllItems`/`IsLocked`**: `ContainerSlot::locked` is a *pending
//!   operation* flag the app writes, not a lock an addon may set — writing it from Lua would fight
//!   the real owner of that bit.
//! - **`UseAtCursor`, `UseAtUnit`, `PickupItem`, `RequestLoadItemData*`**: each is an action or a
//!   cache warm whose honest implementation is a queue the app drains, and the app drains no such
//!   queue today. `UseItemByName` and `EquipItemByName` ARE built, because the stock
//!   `UseContainerItem`/equip paths they wrap already have their queues.

use mlua::{Function, IntoLua, Lua, MultiValue, Table, Value};

use crate::script::item_stats::{equip_loc_token, item_link, item_usable_by_id};
use crate::script::{ItemTemplateView, Model};

/// `INVSLOT_FIRST_EQUIPPED`/`INVSLOT_LAST_EQUIPPED`: the 1-based ends of the *equipment* band, as
/// this client's own slot numbering already fixes them — `char_stats.rs`'s `InventorySlots` is
/// documented "0 ammo, 1..=19 equipment, 20..=23 the equipped bags" and its `SLOT_INFO` is
/// `PaperDollItemFrame.dbc`'s own table, where `HeadSlot` is 1 and `TabardSlot` 19. The same 19
/// are what [`inventory_slot_token`] below already enumerates. So these are read off the tree, not
/// taken from a later client's headers.
///
/// Neither name is 1.12's: `reference/1.12-globals.tsv` has no `INVSLOT_*` row at all, because
/// 1.12's own UI spells every slot as `GetInventorySlotInfo("HeadSlot")` instead.
const INVSLOT_FIRST_EQUIPPED: i64 = 1;
const INVSLOT_LAST_EQUIPPED: i64 = 19;

/// A live-API inventory slot argument. A non-number answers nothing rather than raising, the rule
/// [`item_ref`] states for every modern entry point in this file.
fn inventory_slot_arg(v: &Value) -> Option<usize> {
    match v {
        Value::Integer(i) => usize::try_from(*i).ok(),
        Value::Number(n) => (*n >= 0.0).then_some(*n as usize),
        _ => None,
    }
}

/// Every bag an addon means by "my bags": the backpack and the four worn bags. The bank's own
/// containers (-1 and 5..=10) are only walked when a caller asks for them.
const CARRIED_BAGS: [i64; 5] = [0, 1, 2, 3, 4];
/// The bank container and the six purchasable bank bags, as `Model::bank`'s own doc names them.
const BANK_BAGS: [i64; 7] = [-1, 5, 6, 7, 8, 9, 10];

/// An item *reference* as the upstream docs define it for the `*ByID` family: a numeric id, a
/// string holding `item:N` (a bare string or a full chat link), or a numeric string. Anything
/// unparseable is `None` rather than an error — the modern functions answer nil for a bad
/// reference where 1.12's `GetItemInfo` raises a usage error, and these are the modern ones.
fn item_ref(v: &Value) -> Option<u32> {
    match v {
        Value::Integer(i) => u32::try_from(*i).ok(),
        Value::Number(n) => (*n >= 0.0).then_some(*n as u32),
        Value::String(s) => {
            let s = s.to_str().ok()?;
            let s = s.trim();
            if let Ok(n) = s.parse::<u32>() {
                return Some(n);
            }
            // `item:N` anywhere in the string: a bare `"item:25"` and a full
            // `|cff…|Hitem:25:0:0:0|h[Name]|h|r` link both land here.
            let at = s.to_ascii_lowercase().find("item:")? + "item:".len();
            let rest = &s[at..];
            let end = rest
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(rest.len());
            rest[..end].parse().ok()
        }
        _ => None,
    }
}

/// An `ItemLocation` table: `{bagID=, slotIndex=}` for a bag slot, `{equipmentSlotIndex=}` for a
/// worn one. See this module's header on why the plain table is the whole contract.
enum ItemLoc {
    Bag { bag: i64, slot: u32 },
    Equipment { slot: usize },
}

fn item_loc(v: &Value) -> Option<ItemLoc> {
    let t = match v {
        Value::Table(t) => t,
        _ => return None,
    };
    if let Ok(slot) = t.get::<usize>("equipmentSlotIndex") {
        if slot > 0 {
            return Some(ItemLoc::Equipment { slot });
        }
    }
    let bag: i64 = t.get("bagID").ok()?;
    let slot: u32 = t.get("slotIndex").ok()?;
    Some(ItemLoc::Bag { bag, slot })
}

/// The template id an `ItemLocation` resolves to, 0/absent reading as `None`.
fn id_at_loc(model: &Model, loc: &ItemLoc) -> Option<u32> {
    let id = match loc {
        ItemLoc::Bag { bag, slot } => model
            .containers
            .get(bag)
            .and_then(|c| c.slots.get(slot))
            .map(|s| s.item_id)?,
        // `inventory_slots` is indexed by the live API's own slot id (0 is ammo).
        ItemLoc::Equipment { slot } => model
            .inventory_slots
            .get(*slot)
            .and_then(|s| s.as_ref())
            .map(|s| s.item_id)?,
    };
    (id != 0).then_some(id)
}

/// The cached template for an item reference, or `None` while the query is still in flight. A miss
/// records the ask the app turns into `CMSG_ITEM_QUERY`, exactly as the stock `GetItemInfo` does —
/// so a modern caller warms the same cache rather than a parallel one.
fn template(lua: &Lua, item_id: u32) -> Option<ItemTemplateView> {
    let mut model = lua.app_data_mut::<Model>().expect("model app_data");
    match model.item_templates.get(&item_id) {
        Some(v) => Some(v.clone()),
        None => {
            if item_id != 0 {
                model.item_stat_asks.insert(item_id);
            }
            None
        }
    }
}

/// Template flag bits the upstream docs name, read off `ItemTemplateView::flags`.
const FLAG_CONJURED: u32 = 0x2;
const FLAG_OPENABLE: u32 = 0x4;
const FLAG_LOOTABLE: u32 = 0x10;
const FLAG_WRAPPER: u32 = 0x200;

/// `GetItemData`'s kitchen-sink table, the upstream's own key set. Shared by the `ByID` and
/// location entries so the two can never drift.
fn item_data_table(lua: &Lua, item_id: u32, v: &ItemTemplateView) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    t.set("itemID", item_id)?;
    t.set("name", v.name.as_str())?;
    if !v.description.is_empty() {
        t.set("description", v.description.as_str())?;
    }
    if let Some(icon) = &v.icon {
        t.set("icon", icon.as_str())?;
    }
    t.set("quality", v.quality)?;
    t.set("classID", v.class)?;
    t.set("subclassID", v.subclass)?;
    if let Some(n) = &v.item_type {
        t.set("className", n.as_str())?;
    }
    if let Some(n) = &v.item_sub_type {
        t.set("subclassName", n.as_str())?;
    }
    t.set("inventoryType", v.inventory_type)?;
    t.set("equipLoc", equip_loc_token(v.inventory_type))?;
    t.set("bindType", v.bonding)?;
    t.set("flags", v.flags)?;
    t.set("isConjured", v.flags & FLAG_CONJURED != 0)?;
    t.set("isOpenable", v.flags & FLAG_OPENABLE != 0)?;
    t.set("isLootable", v.flags & FLAG_LOOTABLE != 0)?;
    t.set("isWrapper", v.flags & FLAG_WRAPPER != 0)?;
    t.set("maxStackSize", v.stackable)?;
    t.set("maxCount", v.max_count)?;
    t.set("sellPrice", v.sell_price)?;
    t.set("requiredLevel", v.required_level)?;
    t.set("itemSet", v.item_set)?;
    t.set("startQuest", v.start_quest)?;
    t.set("containerSlots", v.container_slots)?;
    t.set("maxDurability", v.max_durability)?;
    t.set("armor", v.armor)?;
    t.set("delay", v.delay_ms)?;
    Ok(t)
}

/// How many of `item_id` are carried, with the bank and charge multiplication the upstream's
/// `GetItemCount` flags select.
fn item_count(model: &Model, item_id: u32, include_bank: bool, include_uses: bool) -> u32 {
    let bags: Vec<i64> = if include_bank {
        CARRIED_BAGS
            .iter()
            .chain(BANK_BAGS.iter())
            .copied()
            .collect()
    } else {
        CARRIED_BAGS.to_vec()
    };
    let in_bags: u32 = bags
        .iter()
        .filter_map(|bag| model.containers.get(bag))
        .flat_map(|c| c.slots.values())
        .filter(|s| s.item_id == item_id)
        .map(|s| s.count.max(1))
        .sum();
    // Equipped copies count too: the stock `GetItemCount` counts what you have, and a worn item
    // is had. The equipment array is sparse, so a `None` slot contributes nothing.
    let worn: u32 = model
        .inventory_slots
        .iter()
        .flatten()
        .filter(|s| s.item_id == item_id)
        .count() as u32;
    let total = in_bags + worn;
    if !include_uses {
        return total;
    }
    // `includeUses` multiplies by charges per item. `ItemTemplateView::charges` is the template's
    // signed charge count (negative means "consumed on last use"), so its magnitude is the per-item
    // count; a template with none, or not yet cached, multiplies by 1.
    let per = model
        .item_templates
        .get(&item_id)
        .map(|v| v.charges.unsigned_abs().max(1))
        .unwrap_or(1);
    total * per
}

pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;

    // ── existence and identity ──────────────────────────────────────────────────────────────────
    t.set(
        "DoesItemExistByID",
        lua.create_function(|lua, v: Value| {
            let Some(id) = item_ref(&v) else {
                return Ok(false);
            };
            Ok(lua
                .app_data_ref::<Model>()
                .expect("model app_data")
                .item_templates
                .contains_key(&id))
        })?,
    )?;
    t.set(
        "DoesItemExist",
        lua.create_function(|lua, v: Value| {
            let Some(loc) = item_loc(&v) else {
                return Ok(false);
            };
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(id_at_loc(&model, &loc).is_some())
        })?,
    )?;
    t.set(
        "GetItemID",
        lua.create_function(|lua, v: Value| {
            let Some(loc) = item_loc(&v) else {
                return Ok(None);
            };
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(id_at_loc(&model, &loc))
        })?,
    )?;

    // ── the kitchen-sink readers ────────────────────────────────────────────────────────────────
    t.set(
        "GetItemDataByID",
        lua.create_function(|lua, v: Value| {
            let Some(id) = item_ref(&v) else {
                return Ok(Value::Nil);
            };
            match template(lua, id) {
                Some(view) => Ok(Value::Table(item_data_table(lua, id, &view)?)),
                None => Ok(Value::Nil),
            }
        })?,
    )?;
    t.set(
        "GetItemData",
        lua.create_function(|lua, v: Value| {
            let id = {
                let Some(loc) = item_loc(&v) else {
                    return Ok(Value::Nil);
                };
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                id_at_loc(&model, &loc)
            };
            let Some(id) = id else {
                return Ok(Value::Nil);
            };
            match template(lua, id) {
                Some(view) => Ok(Value::Table(item_data_table(lua, id, &view)?)),
                None => Ok(Value::Nil),
            }
        })?,
    )?;

    // `GetItemInfoInstant(item)`: the fields knowable without the server's answer in modern WoW.
    // Here every field comes from the same cache, so this differs from `GetItemDataByID` only in
    // its (smaller, positional) return shape — not in when it can answer.
    t.set(
        "GetItemInfoInstant",
        lua.create_function(|lua, v: Value| {
            let Some(id) = item_ref(&v) else {
                return Ok(MultiValue::new());
            };
            let Some(view) = template(lua, id) else {
                return Ok(MultiValue::new());
            };
            Ok(MultiValue::from_vec(vec![
                Value::Integer(i64::from(id)),
                lua.create_string(view.item_type.clone().unwrap_or_default())?
                    .into_lua(lua)?,
                lua.create_string(view.item_sub_type.clone().unwrap_or_default())?
                    .into_lua(lua)?,
                lua.create_string(equip_loc_token(view.inventory_type))?
                    .into_lua(lua)?,
                lua.create_string(view.icon.clone().unwrap_or_default())?
                    .into_lua(lua)?,
                Value::Integer(i64::from(view.class)),
                Value::Integer(i64::from(view.subclass)),
            ]))
        })?,
    )?;

    // ── per-field getters, all off the one cache ────────────────────────────────────────────────
    macro_rules! by_id {
        ($name:literal, |$view:ident| $body:expr) => {
            t.set(
                $name,
                lua.create_function(|lua, v: Value| {
                    let Some(id) = item_ref(&v) else {
                        return Ok(None);
                    };
                    let Some($view) = template(lua, id) else {
                        return Ok(None);
                    };
                    Ok(Some($body))
                })?,
            )?;
        };
    }
    by_id!("GetItemNameByID", |v| v.name.clone());
    by_id!("GetItemQualityByID", |v| v.quality);
    by_id!("GetItemMaxStackSizeByID", |v| v.stackable);
    by_id!("GetItemSellPriceByID", |v| v.sell_price);
    by_id!("GetItemSetIDByID", |v| v.item_set);
    by_id!("GetItemInventoryTypeByID", |v| v.inventory_type);
    by_id!("GetItemIconByID", |v| v.icon.clone().unwrap_or_default());
    by_id!("GetItemFamily", |v| v.container_slots);

    // GetItemUniquenessByID(itemID) → the item's **unique limit**: 1 for "Unique", N for
    // "Unique (N)", 0 for no limit. That is `max_count`, whose own doc comment reads "1 prints
    // Unique, N > 1 Unique (N); not the stack size" — the fact was never the problem.
    //
    // **Built now over a recorded objection.** This file's header declined it because retail's
    // shape is a `(limitCategory, limitCount)` pair, 1.12 has no limit categories, and upstream's
    // `docs/API.md` truncates before the Item section so reading it settles nothing. What settles
    // it is the one real caller: `pfUI/modules/itemcount.lua:16` is
    // `... or C_Item.GetItemUniquenessByID(id) == 1 then return end` — the *first* return compared
    // against 1 to mean "unique, so draw no count". A limit *category* compared against 1 would be
    // meaningless there; the limit *count* is exactly right and answers every case: unique → 1
    // (skip), unlimited → 0, "Unique (3)" → 3 (draw, since three may be held).
    //
    // One value, not a pair: inventing a category id for a game with no categories is the part
    // that would actually be wrong. Declining cost 27 raises per session on plain mouseover —
    // the same trade the `Totem` and `C_NewItems` rows record.
    by_id!("GetItemUniquenessByID", |v| v.max_count);

    // The location-keyed siblings: resolve the slot, then read the same cache.
    macro_rules! by_loc {
        ($name:literal, |$view:ident| $body:expr) => {
            t.set(
                $name,
                lua.create_function(|lua, v: Value| {
                    let id = {
                        let Some(loc) = item_loc(&v) else {
                            return Ok(None);
                        };
                        let model = lua.app_data_ref::<Model>().expect("model app_data");
                        id_at_loc(&model, &loc)
                    };
                    let Some(id) = id else { return Ok(None) };
                    let Some($view) = template(lua, id) else {
                        return Ok(None);
                    };
                    Ok(Some($body))
                })?,
            )?;
        };
    }
    by_loc!("GetItemName", |v| v.name.clone());
    by_loc!("GetItemQuality", |v| v.quality);
    by_loc!("GetItemMaxStackSize", |v| v.stackable);
    by_loc!("GetItemSellPrice", |v| v.sell_price);
    by_loc!("GetItemSetID", |v| v.item_set);
    by_loc!("GetItemInventoryType", |v| v.inventory_type);
    by_loc!("GetItemIcon", |v| v.icon.clone().unwrap_or_default());

    // `GetItemLink(itemLocation)`: the `|Hitem:…|h[Name]|h` link, built the same way every stock
    // link is (`item_stats::item_link`), so quality colouring matches everywhere.
    t.set(
        "GetItemLink",
        lua.create_function(|lua, v: Value| {
            let id = {
                let Some(loc) = item_loc(&v) else {
                    return Ok(None);
                };
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                id_at_loc(&model, &loc)
            };
            let Some(id) = id else { return Ok(None) };
            Ok(template(lua, id).map(|v| item_link(id, &v.name, v.quality)))
        })?,
    )?;

    // `GetStackCount(itemLocation)`: the live stack in that slot, not the template's maximum.
    t.set(
        "GetStackCount",
        lua.create_function(|lua, v: Value| {
            let Some(loc) = item_loc(&v) else {
                return Ok(None);
            };
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(match loc {
                ItemLoc::Bag { bag, slot } => model
                    .containers
                    .get(&bag)
                    .and_then(|c| c.slots.get(&slot))
                    .filter(|s| s.item_id != 0)
                    .map(|s| s.count),
                ItemLoc::Equipment { slot } => model
                    .inventory_slots
                    .get(slot)
                    .and_then(|s| s.as_ref())
                    .filter(|s| s.item_id != 0)
                    .map(|s| s.count),
            })
        })?,
    )?;

    t.set(
        "GetItemCount",
        lua.create_function(
            |lua, (v, bank, uses): (Value, Option<bool>, Option<bool>)| {
                let Some(id) = item_ref(&v) else {
                    return Ok(0u32);
                };
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                Ok(item_count(
                    &model,
                    id,
                    bank.unwrap_or(false),
                    uses.unwrap_or(false),
                ))
            },
        )?,
    )?;

    // ── predicates ──────────────────────────────────────────────────────────────────────────────
    // `IsUsableItem`/`IsConsumableItem`/`IsEquippableItem` read the same requirement gate the
    // stock merchant and tooltip red lines use (`item_stats::item_usable_by_id`), so a caller
    // never disagrees with what the tooltip just showed.
    t.set(
        "IsUsableItem",
        lua.create_function(|lua, v: Value| {
            let Some(id) = item_ref(&v) else {
                return Ok(false);
            };
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(item_usable_by_id(&model, id))
        })?,
    )?;
    t.set(
        "IsConsumableItem",
        lua.create_function(|lua, v: Value| {
            let Some(id) = item_ref(&v) else {
                return Ok(false);
            };
            // Item class 0 is Consumable in 1.12's `ItemClass.dbc`.
            Ok(template(lua, id).is_some_and(|v| v.class == 0))
        })?,
    )?;
    t.set(
        "IsEquippableItem",
        lua.create_function(|lua, v: Value| {
            let Some(id) = item_ref(&v) else {
                return Ok(false);
            };
            // Anything with an inventory type has somewhere to go; 0 is "not equippable".
            Ok(template(lua, id).is_some_and(|v| v.inventory_type != 0))
        })?,
    )?;
    t.set(
        "IsItemOpenable",
        lua.create_function(|lua, v: Value| {
            let Some(loc) = item_loc(&v) else {
                return Ok(false);
            };
            let id = {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                id_at_loc(&model, &loc)
            };
            let Some(id) = id else { return Ok(false) };
            // The upstream names flag bit `0x4` for this; `lock_id` is the other half (a lockbox
            // needs opening *and* has a lock), so either one marks it openable.
            Ok(template(lua, id).is_some_and(|v| v.flags & FLAG_OPENABLE != 0 || v.lock_id != 0))
        })?,
    )?;
    t.set(
        "IsEquippedItem",
        lua.create_function(|lua, v: Value| {
            let Some(id) = item_ref(&v) else {
                return Ok(false);
            };
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(model
                .inventory_slots
                .iter()
                .flatten()
                .any(|s| s.item_id == id))
        })?,
    )?;
    t.set(
        "IsBound",
        lua.create_function(|lua, v: Value| {
            let Some(loc) = item_loc(&v) else {
                return Ok(false);
            };
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(match loc {
                ItemLoc::Bag { bag, slot } => model
                    .containers
                    .get(&bag)
                    .and_then(|c| c.slots.get(&slot))
                    .is_some_and(|s| s.already_bound),
                ItemLoc::Equipment { slot } => model
                    .inventory_slots
                    .get(slot)
                    .and_then(|s| s.as_ref())
                    .is_some_and(|s| s.already_bound),
            })
        })?,
    )?;
    // `IsItemDataCached*`: whether the template answer has landed, which is exactly what every
    // getter above gates on. Unlike them it records no ask — a caller polling "is it here yet?"
    // should not itself trigger the query.
    for name in ["IsItemDataCachedByID", "IsItemDataCached"] {
        let by_location = name == "IsItemDataCached";
        t.set(
            name,
            lua.create_function(move |lua, v: Value| {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                let id = if by_location {
                    item_loc(&v).and_then(|loc| id_at_loc(&model, &loc))
                } else {
                    item_ref(&v)
                };
                Ok(id.is_some_and(|id| model.item_templates.contains_key(&id)))
            })?,
        )?;
    }

    // ── spell and slot-name lookups ─────────────────────────────────────────────────────────────
    // `GetItemSpell(item)`: the first "Use:" trigger's `(spellName, spellID)`. Triggers 0 and 5
    // are the on-use kinds (`ItemTemplateView::spell_triggers`'s own doc); an equip or
    // chance-on-hit effect is not what this getter means.
    t.set(
        "GetItemSpell",
        lua.create_function(|lua, v: Value| {
            let Some(id) = item_ref(&v) else {
                return Ok(MultiValue::new());
            };
            let Some(view) = template(lua, id) else {
                return Ok(MultiValue::new());
            };
            let found = view
                .spell_triggers
                .iter()
                .find(|&&(trigger, spell, _)| matches!(trigger, 0 | 5) && spell != 0);
            Ok(match found {
                Some((_, spell, text)) => MultiValue::from_vec(vec![
                    lua.create_string(text.as_str())?.into_lua(lua)?,
                    Value::Integer(i64::from(*spell)),
                ]),
                None => MultiValue::new(),
            })
        })?,
    )?;

    // `GetItemInventorySlotInfo(inventorySlot)` / `GetItemInventorySlotKey`: the 1-based equipment
    // slot's display name and its `INVSLOT_*`-style key. Built from the same
    // `InventoryType`→token table the stock `GetItemInfo` answers `itemEquipLoc` from, so the two
    // agree; the localized display name is the token minus its prefix, since the localized strings
    // live in FrameXML's `GlobalStrings` rather than in this crate.
    t.set(
        "GetItemInventorySlotKey",
        lua.create_function(|_, slot: u32| Ok(inventory_slot_token(slot).map(str::to_string)))?,
    )?;
    t.set(
        "GetItemInventorySlotInfo",
        lua.create_function(|lua, slot: u32| {
            let Some(token) = inventory_slot_token(slot) else {
                return Ok(None);
            };
            // FrameXML's own localized string when it has loaded, else the token's readable tail.
            let localized: Option<String> = lua.globals().get(token).ok();
            Ok(Some(localized.unwrap_or_else(|| {
                let tail = token.strip_prefix("INVTYPE_").unwrap_or(token);
                let mut c = tail.chars();
                match c.next() {
                    Some(f) => f
                        .to_uppercase()
                        .chain(c.flat_map(char::to_lowercase))
                        .collect(),
                    None => String::new(),
                }
            })))
        })?,
    )?;

    // `C_Item.GetItemInfo(item)`: **delegating**, not a second reader. It calls the stock 1.12
    // global (`script/item_stats.rs`), which owns the template cache *and* the `CMSG_ITEM_QUERY`
    // warm an uncached id records — so a modern caller feeds the one shared cache, and a hook over
    // the stock global is honoured here too (same discipline as `C_AddOns`, `addons.rs`).
    //
    // The shape is modern WoW's, by exactly the transform `item_stats.rs`'s own comment names:
    // "later clients insert `itemLevel` at 4". Returns 1..3 pass through, position 4 is **nil**,
    // and stock's 4..9 land at 5..10.
    //
    // Position 4 is nil rather than a number because item level is not in
    // `SMSG_ITEM_QUERY_SINGLE_RESPONSE` and 1.12 exposes no such concept at all — the same reason
    // `GetCurrentItemLevel` is unbuilt (header above). A fabricated `0` would read as a level-0
    // item; nil reads as "this client does not know it", which a caller can tell apart.
    //
    // Modern positions, not 1.12's, because a *live call site against the real DLL* pins them:
    // pfUI's `modules/bags.lua:457` reads `local _, _, q, _, _, _, itype` and tests
    // `itype == "Quest"` at :475. Position 7 is the subType *string* in the modern run and the
    // stack *count* in 1.12's, so forwarding 1.12's nine verbatim would have left that test
    // silently never firing. Same evidentiary standard as the `ColorMixin` row in
    // `docs/ADDON_COMPAT.md`, where pfUI's own line pinned an object return over a tuple.
    //
    // Stops at 10. Modern's 11th onward (sellPrice, classID, subclassID, bindType, …) are facts
    // this client does hold, but nothing available here pins their *order*, and every one is
    // already answerable under its own `*ByID` entry above — so they are left off rather than
    // placed by memory.
    t.set(
        "GetItemInfo",
        lua.create_function(|lua, v: Value| {
            if !matches!(v, Value::Integer(_) | Value::Number(_) | Value::String(_)) {
                return Ok(MultiValue::new());
            }
            let stock: Function = lua.globals().get("GetItemInfo")?;
            let mut vals: Vec<Value> = stock.call::<MultiValue>(v)?.into_iter().collect();
            // An uncached template answers no values at all, and so does this: the ask is
            // recorded by the call above, and a run of nils is not the same signal.
            if vals.is_empty() {
                return Ok(MultiValue::new());
            }
            vals.insert(3, Value::Nil);
            Ok(MultiValue::from_vec(vals))
        })?,
    )?;

    // ── actions, over the stock queues ──────────────────────────────────────────────────────────
    // `UseItemByName`/`EquipItemByName`: find the item in the carried bags by id or name, then
    // queue exactly what the stock use/equip path queues. A `dstSlot` is not honoured — the stock
    // equip queue has no destination field, so passing one would be silently ignored; it is
    // accepted and documented as ignored rather than changing the queue's shape here.
    t.set(
        "UseItemByName",
        lua.create_function(|lua, (v, _unit): (Value, Option<String>)| {
            let found = {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                find_carried(&model, &v)
            };
            let Some((bag, slot)) = found else {
                return Ok(false);
            };
            lua.app_data_mut::<Model>()
                .expect("model app_data")
                .container_uses
                .push((bag, slot));
            Ok(true)
        })?,
    )?;
    t.set(
        "EquipItemByName",
        lua.create_function(|lua, (v, _dst): (Value, Option<u32>)| {
            let found = {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                find_carried(&model, &v)
            };
            let Some((bag, slot)) = found else {
                return Ok(false);
            };
            // The same "use it" queue: in 1.12 using an equippable item from a bag equips it,
            // which is what the stock right-click path does too.
            lua.app_data_mut::<Model>()
                .expect("model app_data")
                .container_uses
                .push((bag, slot));
            Ok(true)
        })?,
    )?;

    // `GetCurrentItemLevel(ItemLocation)` -> the item's level. 1.12 keeps it on the template
    // (`ItemTemplateView::item_level`) and answers it nowhere in Lua at all: the tooltip prints
    // it and `GetItemInfo` does not return it, so an addon comparing two pieces of gear has no
    // number to compare. `nil` for an empty location or an uncached template, which is the same
    // answer `IsItemDataCached` reports for it — never 0, which reads as a real item level.
    t.set(
        "GetCurrentItemLevel",
        lua.create_function(|lua, v: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(item_loc(&v)
                .and_then(|loc| id_at_loc(&model, &loc))
                .and_then(|id| model.item_templates.get(&id))
                .map(|t| i64::from(t.item_level)))
        })?,
    )?;

    // `RequestLoadItemDataByID(id)`: start the server round trip for an item nothing has read
    // yet. The ask-once queue `ItemMixin:ContinueOnItemLoad` already drives
    // (`Model::item_stat_asks`, drained by `ui_items/feed.rs`), so a caller that asks and then
    // polls `IsItemDataCachedByID` gets the modern contract out of the machinery that exists.
    // Nothing is queued for an id already cached, which is what makes it safe to call per frame.
    t.set(
        "RequestLoadItemDataByID",
        lua.create_function(|lua, v: Value| {
            let Some(id) = item_ref(&v).filter(|id| *id != 0) else {
                return Ok(());
            };
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            if !model.item_templates.contains_key(&id) {
                model.item_stat_asks.insert(id);
            }
            Ok(())
        })?,
    )?;

    // `GetItemSetInfo(setID)` -> the `ItemSet.dbc` row as a table, nil for a set id nothing
    // carries. The shape is the caller's own documentation (`SuperCleveRoidMacros/
    // ClassicAPI.lua:171-174`): `{ setID, name, requiredSkill, requiredSkillRank, items = {...},
    // bonuses = { { spellID, threshold }, ... } }` — note that the bonus pair is spell-then-count
    // where the DBC stores count-then-spell, so the order here is the reader's and not the file's.
    //
    // Through a host probe, like `C_Spell`'s: `ItemSet.dbc` is the app's catalog
    // (`ui_items::ItemSets`, which the item tooltip's set block already reads), and four hundred
    // rows of seventeen item columns is not a table to push across the seam for a verb nothing
    // calls at boot. 1.12 answers none of this in Lua — the tooltip prints the set block C-side
    // and `GetItemInfo` reports no set at all, so an addon cannot tell which pieces complete one.
    t.set(
        "GetItemSetInfo",
        lua.create_function(|lua, set_id: Option<u32>| {
            let found = {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                let probe = model.item_set_probe.as_ref();
                set_id
                    .filter(|id| *id != 0)
                    .and_then(|id| probe.and_then(|p| p(id)).map(|set| (id, set)))
            };
            let Some((id, set)) = found else {
                return Ok(Value::Nil);
            };
            let out = lua.create_table()?;
            out.set("setID", id)?;
            out.set("name", set.name)?;
            out.set("requiredSkill", set.required_skill)?;
            out.set("requiredSkillRank", set.required_skill_rank)?;
            let items = lua.create_table()?;
            for (i, item) in (1..).zip(set.items) {
                items.set(i, item)?;
            }
            out.set("items", items)?;
            let bonuses = lua.create_table()?;
            for (i, (spell, threshold)) in (1..).zip(set.bonuses) {
                let pair = lua.create_table()?;
                pair.set(1, spell)?;
                pair.set(2, threshold)?;
                bonuses.set(i, pair)?;
            }
            out.set("bonuses", bonuses)?;
            Ok(Value::Table(out))
        })?,
    )?;

    // `GetWeaponEnchantInfo()`: the namespaced spelling of 1.12's own global
    // (`script/weapon_enchant.rs`), delegated whole — six values, two triples, main hand then
    // off hand.
    t.set(
        "GetWeaponEnchantInfo",
        lua.create_function(|lua, ()| {
            let f: mlua::Function = lua.globals().get("GetWeaponEnchantInfo")?;
            f.call::<mlua::MultiValue>(())
        })?,
    )?;

    Ok(t)
}

/// The **bare globals** the upstream docs list in this same `Item` section. They are not `C_Item`
/// members: `docs/classic-api-functions.md` spells the namespaced ones out in full
/// (`C_Macro.CreateMacro`, `C_Sound.PlaySound`) and leaves these unqualified, and every installed
/// call site calls them bare.
pub(super) fn install_globals(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();

    // The equipped-slot range, as plain numbers. pfUI loops it four times at module scope
    // (`modules/panel.lua:414` and `:445`, `modules/itemcount.lua:7`), and a nil `for` bound is
    // not a soft failure — it aborts the whole enclosing block with "'for' initial value must be
    // a number", which is how this pair turned up as a live session's *first* error.
    //
    // The rest of the `INVSLOT_*` family (the per-slot `INVSLOT_HEAD`…`INVSLOT_TABARD`) is
    // deliberately left out: nothing installed asks for one, and 1.12 already answers the same
    // fact by name through `GetInventorySlotInfo("HeadSlot")`, so there is no gap to close. These
    // two are the exception precisely because the *range* has no 1.12 spelling at all.
    g.set("INVSLOT_FIRST_EQUIPPED", INVSLOT_FIRST_EQUIPPED)?;
    g.set("INVSLOT_LAST_EQUIPPED", INVSLOT_LAST_EQUIPPED)?;

    // `IsEquippedItem(itemID|itemName|itemLink)` as a **bare** global, which is how 2.0 spells
    // the question `C_Item.IsEquippedItem` answers above. Aliased to that same function value
    // rather than reimplemented, so the two names cannot come to disagree about one bag.
    //
    // 1.12 has no spelling for it at all — the nearest is walking `GetInventoryItemLink` over
    // nineteen slots — and addons call the bare name unguarded.
    //
    // Read back off the global `C_Item` the namespace install already published, so this runs
    // after it (`classic_api/mod.rs`'s ordered call list) and there is exactly one body.
    {
        let c_item: Table = g.get("C_Item")?;
        let f: Value = c_item.get("IsEquippedItem")?;
        g.set("IsEquippedItem", f)?;
    }

    // `GetInventoryItemDurability(slot)` → `(current, maximum)`. 1.12 has the whole
    // `GetInventoryItem*` family but not this one (`reference/1.12-globals.tsv` lists Broken,
    // Cooldown, Count, Link, Quality and Texture, and stops) — it answers the *predicate*
    // `GetInventoryItemBroken` and never the numbers behind it.
    //
    // No unit argument, unlike its six stock siblings: the modern function takes a slot alone and
    // means the player, and pfUI calls it with one argument throughout. So it reads the same
    // `Model::inv_slot("player", …)` route every stock `GetInventoryItem*` getter uses — the
    // `InvSlotView::durability` pair the app already feeds from `ITEM_FIELD_DURABILITY` /
    // `ITEM_FIELD_MAXDURABILITY` (`ui_char.rs`'s `slot_view`), which the item tooltip's
    // "Durability X / Y" line and the paper doll's red tint already render. Nothing new is fed.
    //
    // Three answers, each distinct on purpose:
    // - an empty slot (or a slot id nothing holds): **no values**, which `if cur and max then`
    //   branches on and is what every pfUI call site actually tests;
    // - an item with durability: the live pair;
    // - an item *without* durability (a ring, a tabard): `(0, 0)`, upstream's answer. The feed
    //   stores that case as `None` (`slot_view` filters `max > 0`), so it is unfolded here
    //   rather than passed through as "empty slot" — a worn ring is not an empty finger.
    g.set(
        "GetInventoryItemDurability",
        lua.create_function(|lua, slot: Value| {
            let Some(slot) = inventory_slot_arg(&slot) else {
                return Ok(MultiValue::new());
            };
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(v) = model.inv_slot("player", slot).filter(|v| v.item_id != 0) else {
                return Ok(MultiValue::new());
            };
            let (cur, max) = v.durability.unwrap_or((0, 0));
            Ok(MultiValue::from_vec(vec![
                Value::Integer(i64::from(cur)),
                Value::Integer(i64::from(max)),
            ]))
        })?,
    )?;

    // `GetInventoryItemRepairCost(invSlot)` → one number, the copper a repair of that equipped
    // item costs right now.
    //
    // **1.12 computes this client-side and always has.** `GameTooltip:SetInventoryItem(unit, slot)`
    // returns `(hasItem, hasCooldown, repairCost)` as its third value (`0x532ee0`), and stock
    // `PaperDollFrame.lua` prints the "Repair Cost" line off it whenever `InRepairMode()` — the
    // number comes out of `DurabilityCosts.dbc` × `DurabilityQuality.dbc` in the client's own
    // `0x4faf30`, with no packet behind it. What 1.12 lacks is only a *slot-keyed getter*: the
    // figure is reachable in 1.12 only by driving a tooltip, which a panel widget cannot do.
    //
    // Upstream is the same one helper behind three names — `GetInventoryItemRepairCost`,
    // `C_Container.GetContainerItemRepairCost` and the engine's `RepairAllCost` (`0x4fbd60`) all
    // call it (ClassicAPI `src/item/RepairCost.cpp`: "Matches the third return value of
    // `GameTooltip:SetInventoryItem`"). Here that helper is `ui_merchant::item_repair_cost`,
    // already the merchant window's own, fed per equipped slot into `InvSlotView::repair_cost`.
    //
    // `0` is a *meaningful* answer, not a stub, and upstream says so in as many words: the helper
    // answers 0 for a null item, an item with no durability concept, and a fully repaired one, and
    // the wrapper forwards it "because the caller asked 'what's the repair cost' and 0 is a
    // meaningful answer". So an empty slot is 0 here, unlike `GetInventoryItemDurability` above
    // which answers *nothing* for one — the two differ on purpose, because their callers do:
    // durability's consumers branch on `if cur and max then` to find out whether a slot holds
    // anything, where a cost's consumers sum it (`pfUI/modules/panel.lua:417` adds up
    // `(GetInventoryItemRepairCost(id) or 0)` across the band for its durability tooltip).
    //
    // Discount: the fed number already carries the open merchant's price discount (`0x4faf8a`) and
    // the full list price with no merchant open — `ui_char.rs`'s `feed_char` has the reasoning and
    // what a player at a discounting vendor sees.
    g.set(
        "GetInventoryItemRepairCost",
        lua.create_function(|lua, slot: Value| {
            // A non-number raises, as upstream's own binding does rather than answering 0 for a
            // caller that passed the wrong thing; a slot below 1 (the ammo slot, or a negative)
            // answers 0 without an error, also upstream's.
            let Some(slot) = inventory_slot_arg(&slot) else {
                return Err(mlua::Error::runtime(
                    "Usage: GetInventoryItemRepairCost(invSlot)",
                ));
            };
            if slot < INVSLOT_FIRST_EQUIPPED as usize {
                return Ok(0i64);
            }
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(i64::from(
                model.inv_slot("player", slot).map_or(0, |v| v.repair_cost),
            ))
        })?,
    )?;

    Ok(())
}

/// The 1-based equipment slot's `INVTYPE_*` token, for the two slot-info getters. The live API's
/// 19 slots map onto the inventory types the stock `equip_loc_token` already names; slots with no
/// single type (the bag slots past 19) answer `None`.
fn inventory_slot_token(slot: u32) -> Option<&'static str> {
    // INVSLOT_HEAD..INVSLOT_TABARD in live order, as their `InventoryType` equivalents.
    const BY_SLOT: [u32; 19] = [
        1,  // Head
        2,  // Neck
        3,  // Shoulder
        4,  // Shirt (BODY)
        5,  // Chest
        6,  // Waist
        7,  // Legs
        8,  // Feet
        9,  // Wrist
        10, // Hands
        11, // Finger 1
        11, // Finger 2
        12, // Trinket 1
        12, // Trinket 2
        16, // Back (CLOAK)
        13, // Main hand (WEAPON)
        14, // Off hand (SHIELD)
        15, // Ranged
        19, // Tabard
    ];
    let ty = *BY_SLOT.get(usize::try_from(slot).ok()?.checked_sub(1)?)?;
    Some(equip_loc_token(ty)).filter(|t| !t.is_empty())
}

/// The first carried `(bag, slot)` holding the item an argument names, by id or by exact name.
/// Bags only, as the upstream's `EquipItemByName` documents ("a reference searches your bags").
fn find_carried(model: &Model, v: &Value) -> Option<(i64, u32)> {
    let by_id = item_ref(v);
    let by_name = match v {
        Value::String(s) => s.to_str().ok().map(|s| s.trim().to_ascii_lowercase()),
        _ => None,
    };
    CARRIED_BAGS.iter().find_map(|&bag| {
        let c = model.containers.get(&bag)?;
        c.slots
            .iter()
            .find(|(_, s)| {
                if s.item_id == 0 {
                    return false;
                }
                if Some(s.item_id) == by_id {
                    return true;
                }
                match (&by_name, model.item_templates.get(&s.item_id)) {
                    (Some(want), Some(v)) => v.name.to_ascii_lowercase() == *want,
                    _ => false,
                }
            })
            .map(|(&slot, _)| (bag, slot))
    })
}

#[cfg(test)]
mod tests {
    use crate::script::{ContainerSlot, ContainerState, ItemTemplateView, UiScript};

    const SWORD: u32 = 25;

    fn sword() -> ItemTemplateView {
        ItemTemplateView {
            name: "Worn Shortsword".into(),
            quality: 1,
            class: 2,
            subclass: 7,
            inventory_type: 13, // WEAPON (main hand)
            item_type: Some("Weapon".into()),
            item_sub_type: Some("One-Handed Swords".into()),
            icon: Some("Interface\\Icons\\INV_Sword_04".into()),
            stackable: 1,
            max_count: 0,
            sell_price: 7,
            flags: 0x4, // openable bit, so the predicate below has something to read
            spell_triggers: vec![(0, 1234, "Use: Something".into())],
            ..Default::default()
        }
    }

    fn with_sword_in_backpack() -> UiScript {
        let mut s = UiScript::new().unwrap();
        s.set_item_template(SWORD, sword());
        let mut slots = std::collections::HashMap::new();
        slots.insert(
            1,
            ContainerSlot {
                item_id: SWORD,
                count: 1,
                already_bound: true,
                ..Default::default()
            },
        );
        s.set_container(
            0,
            Some(ContainerState {
                name: Some("Backpack".into()),
                num_slots: 16,
                slots,
            }),
        );
        s
    }

    #[test]
    fn an_item_reference_parses_an_id_a_numeric_string_and_a_link() {
        let s = with_sword_in_backpack();
        for arg in [
            "25",
            r#""25""#,
            r#""item:25""#,
            r#""|cffffffff|Hitem:25:0:0:0|h[Worn Shortsword]|h|r""#,
        ] {
            assert_eq!(
                s.eval::<String>(&format!("return C_Item.GetItemNameByID({arg})"))
                    .unwrap(),
                "Worn Shortsword",
                "reference form {arg} should resolve"
            );
        }
        assert_eq!(
            s.eval::<Option<String>>(r#"return C_Item.GetItemNameByID("not an item")"#)
                .unwrap(),
            None,
            "an unparseable reference answers nil rather than raising"
        );
    }

    #[test]
    fn item_location_resolves_a_bag_slot_through_the_stock_container_state() {
        let s = with_sword_in_backpack();
        assert_eq!(
            s.eval::<i64>("return C_Item.GetItemID({bagID = 0, slotIndex = 1})")
                .unwrap(),
            i64::from(SWORD)
        );
        assert_eq!(
            s.eval::<String>("return C_Item.GetItemName({bagID = 0, slotIndex = 1})")
                .unwrap(),
            "Worn Shortsword"
        );
        assert!(s
            .eval::<bool>("return C_Item.DoesItemExist({bagID = 0, slotIndex = 1})")
            .unwrap());
        assert!(
            !s.eval::<bool>("return C_Item.DoesItemExist({bagID = 0, slotIndex = 2})")
                .unwrap(),
            "an empty slot does not exist"
        );
        assert_eq!(
            s.eval::<i64>("return C_Item.GetStackCount({bagID = 0, slotIndex = 1})")
                .unwrap(),
            1
        );
        assert!(
            s.eval::<bool>("return C_Item.IsBound({bagID = 0, slotIndex = 1})")
                .unwrap(),
            "the slot's own already_bound bit"
        );
        assert!(
            s.eval::<bool>("return C_Item.GetItemID({}) == nil")
                .unwrap(),
            "a table that is neither shape resolves to nothing"
        );
    }

    #[test]
    fn get_item_data_carries_the_upstreams_key_set_including_the_flag_bools() {
        let s = with_sword_in_backpack();
        assert_eq!(
            s.eval::<String>("return C_Item.GetItemDataByID(25).subclassName")
                .unwrap(),
            "One-Handed Swords"
        );
        assert_eq!(
            s.eval::<String>("return C_Item.GetItemDataByID(25).equipLoc")
                .unwrap(),
            "INVTYPE_WEAPON",
            "equipLoc comes from the same InventoryType table GetItemInfo answers from"
        );
        assert_eq!(
            s.eval::<i64>("return C_Item.GetItemDataByID(25).sellPrice")
                .unwrap(),
            7
        );
        assert!(
            s.eval::<bool>("return C_Item.GetItemDataByID(25).isOpenable")
                .unwrap(),
            "flag bit 0x4"
        );
        assert!(
            !s.eval::<bool>("return C_Item.GetItemDataByID(25).isConjured")
                .unwrap(),
            "flag bit 0x2 is clear"
        );
        // The location-keyed sibling answers the same table for the same item.
        assert_eq!(
            s.eval::<String>("return C_Item.GetItemData({bagID = 0, slotIndex = 1}).name")
                .unwrap(),
            "Worn Shortsword"
        );
        assert!(
            s.eval::<bool>("return C_Item.GetItemDataByID(999) == nil")
                .unwrap(),
            "an uncached id answers nil"
        );
    }

    #[test]
    fn an_uncached_read_records_the_same_ask_the_stock_getter_does() {
        let mut s = UiScript::new().unwrap();
        assert!(s
            .eval::<bool>("return C_Item.GetItemNameByID(777) == nil")
            .unwrap());
        assert!(
            s.take_item_stat_asks().contains(&777),
            "the miss queued the CMSG_ITEM_QUERY ask, warming the one shared cache"
        );
        // The cached-ness probe must NOT record an ask: polling is not asking.
        assert!(!s
            .eval::<bool>("return C_Item.IsItemDataCachedByID(888)")
            .unwrap());
        assert!(
            s.take_item_stat_asks().is_empty(),
            "IsItemDataCachedByID polls without triggering a query"
        );
    }

    #[test]
    fn item_count_sums_bags_and_worn_and_multiplies_charges_only_when_asked() {
        let mut s = with_sword_in_backpack();
        assert_eq!(s.eval::<i64>("return C_Item.GetItemCount(25)").unwrap(), 1);

        // A second stack of 3 in another bag, and a charged template.
        let mut slots = std::collections::HashMap::new();
        slots.insert(
            2,
            ContainerSlot {
                item_id: SWORD,
                count: 3,
                ..Default::default()
            },
        );
        s.set_container(
            1,
            Some(ContainerState {
                name: Some("Bag".into()),
                num_slots: 8,
                slots,
            }),
        );
        assert_eq!(
            s.eval::<i64>("return C_Item.GetItemCount(25)").unwrap(),
            4,
            "1 + 3 across two bags"
        );

        let mut charged = sword();
        charged.charges = -5;
        s.set_item_template(SWORD, charged);
        assert_eq!(
            s.eval::<i64>("return C_Item.GetItemCount(25)").unwrap(),
            4,
            "charges are ignored by default"
        );
        assert_eq!(
            s.eval::<i64>("return C_Item.GetItemCount(25, false, true)")
                .unwrap(),
            20,
            "includeUses multiplies by |charges|"
        );
    }

    #[test]
    fn predicates_read_the_template_and_the_equipment_array() {
        let s = with_sword_in_backpack();
        assert!(
            s.eval::<bool>("return C_Item.IsEquippableItem(25)")
                .unwrap(),
            "inventory_type 13 is equippable"
        );
        assert!(
            !s.eval::<bool>("return C_Item.IsConsumableItem(25)")
                .unwrap(),
            "class 2 is Weapon, not Consumable"
        );
        assert!(
            s.eval::<bool>("return C_Item.IsItemOpenable({bagID = 0, slotIndex = 1})")
                .unwrap(),
            "the openable flag bit"
        );
        assert!(
            !s.eval::<bool>("return C_Item.IsEquippedItem(25)").unwrap(),
            "it is in a bag, not worn"
        );
    }

    #[test]
    fn get_item_spell_finds_the_on_use_trigger_only() {
        let mut s = with_sword_in_backpack();
        assert_eq!(
            s.eval::<(String, i64)>("return C_Item.GetItemSpell(25)")
                .unwrap(),
            ("Use: Something".to_string(), 1234)
        );

        // An equip-only effect (trigger 1) is not an on-use spell.
        let mut equip_only = sword();
        equip_only.spell_triggers = vec![(1, 4321, "Equip: Something".into())];
        s.set_item_template(SWORD, equip_only);
        assert!(
            s.eval::<bool>("return C_Item.GetItemSpell(25) == nil")
                .unwrap(),
            "trigger 1 is an equip effect, not what GetItemSpell means"
        );
    }

    #[test]
    fn inventory_slot_info_names_the_live_slots_and_refuses_the_rest() {
        let s = with_sword_in_backpack();
        assert_eq!(
            s.eval::<String>("return C_Item.GetItemInventorySlotKey(1)")
                .unwrap(),
            "INVTYPE_HEAD"
        );
        assert_eq!(
            s.eval::<String>("return C_Item.GetItemInventorySlotKey(16)")
                .unwrap(),
            "INVTYPE_WEAPON",
            "slot 16 is the main hand"
        );
        // With no FrameXML loaded the display name falls back to the token's readable tail.
        assert_eq!(
            s.eval::<String>("return C_Item.GetItemInventorySlotInfo(1)")
                .unwrap(),
            "Head"
        );
        assert!(
            s.eval::<bool>("return C_Item.GetItemInventorySlotKey(99) == nil")
                .unwrap(),
            "past the 19 live slots"
        );
    }

    /// The namespaced getter is the modern *shape* over the stock global's *answer*: returns 1..3
    /// pass through, position 4 is the item level this client cannot know, and everything stock
    /// answers shifts one place down. Position 7 is what pins it — pfUI reads a type string there
    /// (`modules/bags.lua:457`, tested at `:475`) where 1.12's own run has a stack count.
    #[test]
    fn c_item_get_item_info_shifts_the_stock_run_down_past_a_nil_item_level() {
        let s = with_sword_in_backpack();
        let stock = s
            .eval::<mlua::Variadic<mlua::Value>>("return GetItemInfo(25)")
            .unwrap();
        assert_eq!(stock.len(), 9, "1.12's own nine");

        assert_eq!(
            s.arity("C_Item.GetItemInfo(25)").unwrap(),
            10,
            "the modern run is one longer, and stops at the texture"
        );
        let (name, link, quality) = s
            .eval::<(String, String, i64)>("return C_Item.GetItemInfo(25)")
            .unwrap();
        assert_eq!((name.as_str(), quality), ("Worn Shortsword", 1));
        assert!(link.contains("item:25"), "stock's link, verbatim: {link}");
        assert!(
            s.eval::<bool>("local _, _, _, ilvl = C_Item.GetItemInfo(25) return ilvl == nil")
                .unwrap(),
            "item level is nil, not 0: 1.12 does not carry one and a 0 would read as a real level"
        );
        assert_eq!(
            s.eval::<(i64, String, String)>(
                "local _, _, _, _, lvl, ty, sub = C_Item.GetItemInfo(25) return lvl, ty, sub"
            )
            .unwrap(),
            (0, "Weapon".to_string(), "One-Handed Swords".to_string()),
            "5 required level, 6 type, 7 SUBTYPE — the position pfUI tests for \"Quest\""
        );
        assert_eq!(
            s.eval::<(i64, String)>(
                "local _, _, _, _, _, _, _, n, loc = C_Item.GetItemInfo(25) return n, loc"
            )
            .unwrap(),
            (1, "INVTYPE_WEAPON".to_string()),
            "8 stack count, 9 equip location"
        );

        // A reference nothing knows answers no values, as the stock global does — and a
        // non-reference answers no values rather than raising, this file's own modern rule.
        assert_eq!(s.arity("C_Item.GetItemInfo(999999)").unwrap(), 0);
        assert_eq!(s.arity("C_Item.GetItemInfo({})").unwrap(), 0);
    }

    /// The equipped band's ends, read off this client's own slot numbering. pfUI uses them as
    /// `for` bounds at module scope, where a nil is not a soft failure.
    /// The equipment array is indexed by the live API's slot id, ammo at 0: a location for the
    /// head slot must read the helm, not the slot beside it.
    #[test]
    fn an_equipment_location_reads_the_slot_the_stock_getter_reads() {
        let mut s = UiScript::new().unwrap();
        let mut slots: crate::script::InventorySlots = Default::default();
        slots[1] = Some(crate::script::InvSlotView {
            item_id: 12640,
            count: 1,
            ..Default::default()
        });
        s.set_inventory_slots(slots);
        assert_eq!(
            s.eval::<Option<i64>>("return C_Item.GetItemID({ equipmentSlotIndex = 1 })")
                .unwrap(),
            Some(12640)
        );
        assert_eq!(
            s.eval::<Option<i64>>("return C_Item.GetItemID({ equipmentSlotIndex = 2 })")
                .unwrap(),
            None
        );
        assert_eq!(
            s.eval::<Option<i64>>("return C_Item.GetStackCount({ equipmentSlotIndex = 1 })")
                .unwrap(),
            Some(1)
        );
    }

    #[test]
    fn the_equipped_slot_range_constants_span_head_through_tabard() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<(i64, i64)>("return INVSLOT_FIRST_EQUIPPED, INVSLOT_LAST_EQUIPPED")
                .unwrap(),
            (1, 19)
        );
        // The ends must be the band `GetInventorySlotInfo` names, not the ammo slot below it or
        // the equipped bags above it.
        assert_eq!(
            s.eval::<String>("return C_Item.GetItemInventorySlotKey(INVSLOT_FIRST_EQUIPPED)")
                .unwrap(),
            "INVTYPE_HEAD"
        );
        assert_eq!(
            s.eval::<String>("return C_Item.GetItemInventorySlotKey(INVSLOT_LAST_EQUIPPED)")
                .unwrap(),
            "INVTYPE_TABARD"
        );
        assert!(
            s.eval::<bool>(
                "return C_Item.GetItemInventorySlotKey(INVSLOT_LAST_EQUIPPED + 1) == nil"
            )
            .unwrap(),
            "one past the band is a bag slot, which has no single inventory type"
        );
    }

    /// `GetInventoryItemDurability(slot)` tells three cases apart, because its callers do:
    /// nothing for an empty slot, the live pair for a damageable item, and `(0, 0)` for a worn
    /// item that has no durability at all.
    #[test]
    fn get_inventory_item_durability_separates_an_empty_slot_from_an_indestructible_one() {
        let mut s = UiScript::new().unwrap();
        assert_eq!(
            s.arity("GetInventoryItemDurability(1)").unwrap(),
            0,
            "an empty slot answers no values, which `if cur and max then` branches on"
        );

        let mut slots: crate::script::InventorySlots = Default::default();
        // Head: a damaged helm.
        slots[1] = Some(crate::script::InvSlotView {
            item_id: SWORD,
            durability: Some((38, 55)),
            ..Default::default()
        });
        // Neck: an amulet, which has no durability — the feed stores that as `None`.
        slots[2] = Some(crate::script::InvSlotView {
            item_id: 1234,
            durability: None,
            ..Default::default()
        });
        s.set_inventory_slots(slots);

        assert_eq!(
            s.eval::<(i64, i64)>("return GetInventoryItemDurability(1)")
                .unwrap(),
            (38, 55)
        );
        assert_eq!(
            s.eval::<(i64, i64)>("return GetInventoryItemDurability(2)")
                .unwrap(),
            (0, 0),
            "a worn amulet is not an empty neck: zeroes, not absence"
        );
        assert_eq!(
            s.arity("GetInventoryItemDurability(3)").unwrap(),
            0,
            "still-empty shoulders"
        );
        // It takes a slot alone, with no unit argument, and a non-number is not a slot.
        assert_eq!(
            s.arity(r#"GetInventoryItemDurability("player")"#).unwrap(),
            0
        );
        assert_eq!(s.arity("GetInventoryItemDurability()").unwrap(), 0);
    }

    /// `GetInventoryItemRepairCost(slot)` answers one number and never nothing, which is the
    /// opposite of its durability sibling above and is the shape its callers need: pfUI's
    /// durability panel *sums* it across the whole equipment band, so an absent value would make
    /// `totalRep + nil` raise where `0` reads as "this slot costs nothing to repair".
    #[test]
    fn get_inventory_item_repair_cost_answers_one_number_for_every_slot_in_the_band() {
        let mut s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<i64>("return GetInventoryItemRepairCost(1)")
                .unwrap(),
            0,
            "an empty slot costs nothing, and says so as a number"
        );

        let mut slots: crate::script::InventorySlots = Default::default();
        // Head: a damaged helm the app priced at 1s 23c through `0x4faf30`.
        slots[1] = Some(crate::script::InvSlotView {
            item_id: SWORD,
            durability: Some((38, 55)),
            repair_cost: 123,
            ..Default::default()
        });
        // Neck: an amulet — worn, no durability, nothing to repair.
        slots[2] = Some(crate::script::InvSlotView {
            item_id: 1234,
            ..Default::default()
        });
        s.set_inventory_slots(slots);

        assert_eq!(
            s.eval::<i64>("return GetInventoryItemRepairCost(1)")
                .unwrap(),
            123
        );
        assert_eq!(
            s.eval::<i64>("return GetInventoryItemRepairCost(2)")
                .unwrap(),
            0,
            "an amulet carries no durability, so no cost"
        );
        // The ammo slot is below the band and answers 0 without an error, as upstream's
        // `slot1Based < 1` leg does.
        assert_eq!(
            s.eval::<i64>("return GetInventoryItemRepairCost(0)")
                .unwrap(),
            0
        );

        // pfUI's own loop, verbatim in shape: the band summed with `or 0`. It must come out 123
        // and must not raise on any slot in the band.
        assert_eq!(
            s.eval::<i64>(
                "local t = 0                  for id = INVSLOT_FIRST_EQUIPPED, INVSLOT_LAST_EQUIPPED do                    t = t + (GetInventoryItemRepairCost(id) or 0)                  end                  return t",
            )
            .unwrap(),
            123,
            "pfUI/modules/panel.lua:414-417's sum over the band"
        );

        // A non-number is a usage error, as upstream's binding raises rather than quoting 0 for a
        // caller that passed the wrong thing.
        assert!(s
            .eval::<i64>(r#"return GetInventoryItemRepairCost("player")"#)
            .is_err());
        assert!(s
            .eval::<i64>("return GetInventoryItemRepairCost()")
            .is_err());
    }

    #[test]
    fn use_and_equip_by_name_queue_the_stock_container_use() {
        let mut s = with_sword_in_backpack();
        assert!(s
            .eval::<bool>(r#"return C_Item.UseItemByName("Worn Shortsword")"#)
            .unwrap());
        assert_eq!(s.take_container_uses(), vec![(0, 1)]);

        assert!(s.eval::<bool>("return C_Item.EquipItemByName(25)").unwrap());
        assert_eq!(s.take_container_uses(), vec![(0, 1)], "by id too");

        assert!(
            !s.eval::<bool>(r#"return C_Item.UseItemByName("Nothing I Own")"#)
                .unwrap(),
            "not carried"
        );
        assert!(s.take_container_uses().is_empty());
    }

    /// pfUI's own guard (`modules/itemcount.lua:16`), the comparison that decides whether a bag
    /// slot draws a count. Every case it can meet, since the whole signature question was settled
    /// from this one call site.
    #[test]
    fn the_unique_limit_answers_pfuis_equals_one_guard_for_every_kind_of_item() {
        let mut s = UiScript::new().unwrap();
        let mut unique = sword();
        unique.max_count = 1;
        let mut three = sword();
        three.max_count = 3;
        let mut plain = sword();
        plain.max_count = 0;
        s.set_item_template(1, unique);
        s.set_item_template(2, three);
        s.set_item_template(3, plain);

        // `== 1` is true only for a genuinely unique item, which is the one case pfUI skips.
        assert_eq!(
            s.eval::<Vec<bool>>(
                "return { C_Item.GetItemUniquenessByID(1) == 1, \
                          C_Item.GetItemUniquenessByID(2) == 1, \
                          C_Item.GetItemUniquenessByID(3) == 1 }"
            )
            .unwrap(),
            vec![true, false, false],
            "unique skips the count; Unique (3) and unlimited both draw it"
        );
        // And the numbers themselves are the limit, not a category id.
        assert_eq!(
            s.eval::<(i64, i64, i64)>(
                "return C_Item.GetItemUniquenessByID(1), \
                        C_Item.GetItemUniquenessByID(2), \
                        C_Item.GetItemUniquenessByID(3)"
            )
            .unwrap(),
            (1, 3, 0)
        );
    }
    /// `GetItemSetInfo` over a probe, in the shape its one caller documents
    /// (`SuperCleveRoidMacros/ClassicAPI.lua:171-174`) — including the bonus pair being
    /// `{ spellID, threshold }`, which is the reverse of the DBC's own column order.
    #[test]
    fn the_item_set_table_is_the_shape_its_caller_documents() {
        let mut s = UiScript::new().unwrap();
        s.set_item_set_probe(Box::new(|id| {
            (id == 181).then(|| crate::script::ItemSetLookup {
                name: "Lightforge Armor".into(),
                items: vec![16729, 16730, 16731],
                // Already swapped by the host: spell then count.
                bonuses: vec![(13664, 3), (13665, 5)],
                required_skill: 0,
                required_skill_rank: 0,
            })
        }));
        assert!(s
            .eval::<bool>(
                r#"local set = C_Item.GetItemSetInfo(181)
                   return set.setID == 181
                      and set.name == "Lightforge Armor"
                      and table.getn(set.items) == 3 and set.items[1] == 16729
                      and table.getn(set.bonuses) == 2
                      and set.bonuses[1][1] == 13664 and set.bonuses[1][2] == 3
                      and set.bonuses[2][2] == 5
                      and set.requiredSkill == 0"#
            )
            .unwrap());
        assert!(
            s.eval::<bool>("return C_Item.GetItemSetInfo(999) == nil")
                .unwrap(),
            "a set id nothing carries is nil, not an empty set"
        );
        assert!(s
            .eval::<bool>("return C_Item.GetItemSetInfo() == nil")
            .unwrap());
    }
}
