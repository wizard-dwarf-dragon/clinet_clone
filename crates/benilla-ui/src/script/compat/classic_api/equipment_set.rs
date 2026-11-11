//! ClassicAPI's `EquipmentSet` namespace (`C_EquipmentSet`): named sets of worn gear, saved per
//! character and put back on with one call. Shapes are from the upstream repo's `docs/API.md`.
//!
//! **A set remembers items, not kinds of item.** Each of the 19 equipment slots holds the *guid*
//! of the item worn when the set was saved (`InvSlotView::guid`), the marker "ignored", or
//! "empty". Everything a reader answers is that guid looked up again in the doll and the bags, so
//! a second copy of the same item is not the set's item and a rearranged bag changes nothing.
//!
//! **Equipping is the paper doll's own move.** `UseEquipmentSet` queues one [`ContainerMove`] per
//! slot that has to change, onto the same `Model::container_moves` queue a drag from a bag onto a
//! doll slot fills (`cursor/doll.rs`), with the same `(bag, slot) -> (EQUIPMENT_BAG, slot)` shape.
//! The app's drain cannot tell the two apart, so the soulbind confirmation, the pending-op locks
//! and the server's own refusals all apply as they do to a drag. The moves are planned against a
//! copy of the doll and bags that is updated after each one, because every move is a swap and the
//! second one must be aimed at where the first left things.
//!
//! **Persistence is text the host keeps.** [`EquipmentSets::render`] and [`EquipmentSets::parse`]
//! are the whole format; the host reads the character's file into [`UiScript::load_equipment_sets`]
//! and writes back what [`UiScript::take_equipment_sets_dirty`] hands it. A VM with no host (a
//! test, the glue screen) simply keeps its sets for the session.
//!
//! Left out: `PickupEquipmentSet` and the equipment-set action button (the action bar has no such
//! button type), and the three `ERR_EQUIPMENT_MANAGER_*` error-frame lines (1.12's
//! `GlobalStrings` has no such strings). A swap is "in progress" for the frame that queued it and
//! for as long as a doll slot it touched is still locked by its pending move.

use mlua::{Lua, MultiValue, Table, Value};

use crate::script::{ContainerMove, CursorPayload, Model, ScriptValue, UiScript, EQUIPMENT_BAG};

/// The equipment band, `HeadSlot`..`TabardSlot`, in the live API's own 1-based slot ids.
const SLOTS: usize = 19;
const MAIN_HAND: usize = 16;
const OFF_HAND: usize = 17;
const RANGED: usize = 18;

/// The icon a set made without one carries.
const DEFAULT_ICON: &str = "INV_Misc_QuestionMark";

/// `GetItemLocations`' packed code, as later clients' `EquipmentManager_UnpackLocation` reads it.
const LOC_PLAYER: i64 = 0x0010_0000;
const LOC_BAGS: i64 = 0x0020_0000;
const LOC_BANK: i64 = 0x0040_0000;
/// The main bank's 24 slots sit at inventory slots 40..=63 (`BankButtonIDToInvSlotID`).
const BANK_INV_BASE: i64 = 39;

const CARRIED_BAGS: [i64; 5] = [0, 1, 2, 3, 4];
const BANK_BAGS: [i64; 7] = [-1, 5, 6, 7, 8, 9, 10];

/// What a set saved for one equipment slot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SetSlot {
    /// Nothing was worn there: equipping the set takes the slot's item off.
    #[default]
    Empty,
    /// The slot was flagged with `IgnoreSlotForSave`: equipping the set leaves it alone.
    Ignored,
    /// The item worn there. `item_id` rides along so the set can still name an item that has
    /// since been sold or banked; `None` only for a file line that carried no id.
    Item { guid: u64, item_id: Option<u32> },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EquipmentSet {
    pub id: u32,
    pub name: String,
    pub icon: String,
    /// Index 0 is `HeadSlot` (slot id 1).
    pub slots: [SetSlot; SLOTS],
}

/// The character's sets, in the order they were made, plus the session-only save mask.
#[derive(Debug, Default)]
pub(crate) struct EquipmentSets {
    pub sets: Vec<EquipmentSet>,
    /// The highest id ever handed out, so a deleted set's id is never given to a new one.
    last_id: u32,
    /// `IgnoreSlotForSave`'s flags, index 0 for slot id 1.
    ignore_for_save: [bool; SLOTS],
    /// A change the host has not written out yet.
    dirty: bool,
    /// Whether the host has handed this VM the character's file.
    loaded: bool,
    /// The `GetTime` stamp of the last `UseEquipmentSet` that queued a move, and the doll slots
    /// it touched.
    swap: Option<(f64, Vec<usize>)>,
}

impl EquipmentSets {
    fn find(&self, id: u32) -> Option<&EquipmentSet> {
        self.sets.iter().find(|s| s.id == id)
    }

    /// The names of every set holding the item `guid`, in storage order.
    pub(crate) fn names_holding(&self, guid: u64) -> Vec<&str> {
        if guid == 0 {
            return Vec::new();
        }
        self.sets
            .iter()
            .filter(|s| {
                s.slots
                    .iter()
                    .any(|slot| matches!(slot, SetSlot::Item { guid: g, .. } if *g == guid))
            })
            .map(|s| s.name.as_str())
            .collect()
    }

    /// The file's text: a header, then per set its id, name, icon and one line per slot that is
    /// not empty.
    pub(crate) fn render(&self) -> String {
        let mut out = String::from("# ClassicAPI Equipment Sets v1\n");
        for set in &self.sets {
            out.push_str(&format!(
                "set {}\n  name={}\n  icon={}\n",
                set.id, set.name, set.icon
            ));
            for (i, slot) in set.slots.iter().enumerate() {
                match slot {
                    SetSlot::Empty => {}
                    SetSlot::Ignored => out.push_str(&format!("  slot {} ignored\n", i + 1)),
                    SetSlot::Item { guid, item_id } => {
                        out.push_str(&format!("  slot {} guid=0x{guid:016X}", i + 1));
                        if let Some(id) = item_id {
                            out.push_str(&format!(" item={id}"));
                        }
                        out.push('\n');
                    }
                }
            }
        }
        out
    }

    /// The sets a file's text describes. A line that does not parse is skipped and a set with no
    /// name is dropped, so a damaged file costs the damaged part only.
    pub(crate) fn parse(text: &str) -> Vec<EquipmentSet> {
        let mut sets: Vec<EquipmentSet> = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(id) = line.strip_prefix("set ") {
                if let Ok(id) = id.trim().parse::<u32>() {
                    sets.push(EquipmentSet {
                        id,
                        name: String::new(),
                        icon: DEFAULT_ICON.to_string(),
                        slots: [SetSlot::Empty; SLOTS],
                    });
                }
                continue;
            }
            let Some(set) = sets.last_mut() else {
                continue;
            };
            if let Some(name) = line.strip_prefix("name=") {
                set.name = name.to_string();
            } else if let Some(icon) = line.strip_prefix("icon=") {
                if !icon.is_empty() {
                    set.icon = icon.to_string();
                }
            } else if let Some(rest) = line.strip_prefix("slot ") {
                let mut words = rest.split_whitespace();
                let Some(index) = words
                    .next()
                    .and_then(|w| w.parse::<usize>().ok())
                    .filter(|i| (1..=SLOTS).contains(i))
                else {
                    continue;
                };
                let (mut guid, mut item_id, mut ignored) = (None, None, false);
                for word in words {
                    if word == "ignored" {
                        ignored = true;
                    } else if let Some(hex) = word.strip_prefix("guid=") {
                        let hex = hex.trim_start_matches("0x").trim_start_matches("0X");
                        guid = u64::from_str_radix(hex, 16).ok();
                    } else if let Some(id) = word.strip_prefix("item=") {
                        item_id = id.parse::<u32>().ok();
                    }
                }
                set.slots[index - 1] = match (ignored, guid) {
                    (true, _) => SetSlot::Ignored,
                    (false, Some(guid)) if guid != 0 => SetSlot::Item { guid, item_id },
                    _ => SetSlot::Empty,
                };
            }
        }
        sets.retain(|s| !s.name.is_empty());
        // Two sets cannot share an id or a name: the first of each wins.
        let mut kept: Vec<EquipmentSet> = Vec::new();
        for set in sets {
            if !kept.iter().any(|k| k.id == set.id || k.name == set.name) {
                kept.push(set);
            }
        }
        kept
    }
}

impl UiScript {
    /// Hand this VM the character's saved sets (the text [`Self::take_equipment_sets_dirty`]
    /// produced), replacing whatever it held. Marks the store loaded and clean.
    pub fn load_equipment_sets(&mut self, text: &str) {
        let mut model = self.model_mut();
        let sets = EquipmentSets::parse(text);
        let store = &mut model.equipment_sets;
        store.last_id = sets.iter().map(|s| s.id).max().unwrap_or(0);
        store.sets = sets;
        store.loaded = true;
        store.dirty = false;
    }

    /// Whether [`Self::load_equipment_sets`] has run in this VM; a fresh VM answers false, which
    /// is the host's cue to push the file again.
    pub fn equipment_sets_loaded(&self) -> bool {
        self.model_ref().equipment_sets.loaded
    }

    /// The sets as file text if a set was made, saved, renamed or deleted since the last call.
    pub fn take_equipment_sets_dirty(&mut self) -> Option<String> {
        let mut model = self.model_mut();
        let store = &mut model.equipment_sets;
        std::mem::take(&mut store.dirty).then(|| store.render())
    }
}

/// Where a set's item is right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Found {
    Worn(usize),
    Bag(i64, u32),
}

/// The guid worn in doll slot `slot` (1..=19), 0 for an empty slot.
fn worn_guid(model: &Model, slot: usize) -> u64 {
    model
        .inventory_slots
        .get(slot)
        .and_then(|s| s.as_ref())
        .map_or(0, |s| s.guid)
}

/// The bags a set item may be found in: the carried five, and the bank's while its window is
/// open (the only time the bank's containers are known at all).
fn searchable_bags(model: &Model) -> Vec<i64> {
    let mut bags = CARRIED_BAGS.to_vec();
    if model.bank.is_some() {
        bags.extend(BANK_BAGS);
    }
    bags
}

fn locate(model: &Model, guid: u64) -> Option<Found> {
    if guid == 0 {
        return None;
    }
    if let Some(slot) = (1..=SLOTS).find(|&s| worn_guid(model, s) == guid) {
        return Some(Found::Worn(slot));
    }
    searchable_bags(model).into_iter().find_map(|bag| {
        let c = model.containers.get(&bag)?;
        // The lowest slot, so two reads of one frame agree whatever the map's order.
        c.slots
            .iter()
            .filter(|(_, s)| s.guid == guid)
            .map(|(&slot, _)| slot)
            .min()
            .map(|slot| Found::Bag(bag, slot))
    })
}

fn location_code(found: Found) -> i64 {
    match found {
        Found::Worn(slot) => LOC_PLAYER | slot as i64,
        Found::Bag(-1, slot) => LOC_BANK | (BANK_INV_BASE + i64::from(slot)),
        Found::Bag(bag, slot) if bag >= 5 => {
            LOC_BANK | LOC_BAGS | ((bag - 4) << 8) | i64::from(slot)
        }
        Found::Bag(bag, slot) => LOC_PLAYER | LOC_BAGS | (bag << 8) | i64::from(slot),
    }
}

/// The doll as a set would save it, honouring the save mask.
fn snapshot(model: &Model) -> [SetSlot; SLOTS] {
    std::array::from_fn(|i| {
        if model.equipment_sets.ignore_for_save[i] {
            return SetSlot::Ignored;
        }
        match model.inventory_slots.get(i + 1).and_then(|s| s.as_ref()) {
            Some(s) if s.guid != 0 => SetSlot::Item {
                guid: s.guid,
                item_id: (s.item_id != 0).then_some(s.item_id),
            },
            _ => SetSlot::Empty,
        }
    })
}

/// A set name as the API takes it: `|` dropped, and a line break or 32+ characters refused with
/// the documented error. `Ok(None)` is the empty name, which fails quietly.
fn set_name(v: &Value) -> mlua::Result<Option<String>> {
    let bad = || mlua::Error::RuntimeError("Invalid string for setName".to_string());
    let raw = match v {
        Value::String(s) => s.to_str().map_err(|_| bad())?.to_string(),
        Value::Integer(i) => i.to_string(),
        Value::Number(n) => n.to_string(),
        _ => return Ok(None),
    };
    let name: String = raw.chars().filter(|&c| c != '|').collect();
    if name.contains(['\n', '\r']) || name.chars().count() >= 32 {
        return Err(bad());
    }
    Ok((!name.is_empty()).then_some(name))
}

fn set_id(v: Option<&Value>) -> Option<u32> {
    match v? {
        Value::Integer(i) => u32::try_from(*i).ok(),
        Value::Number(n) if *n >= 0.0 && n.fract() == 0.0 => Some(*n as u32),
        _ => None,
    }
}

fn icon_arg(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) => s
            .to_str()
            .ok()
            .map(|s| s.to_string())
            .filter(|s| !s.is_empty()),
        _ => None,
    }
}

/// A 1-based equipment slot argument as an index into the 19-wide arrays.
fn slot_index(v: Option<&Value>) -> Option<usize> {
    let n = match v? {
        Value::Integer(i) => usize::try_from(*i).ok()?,
        Value::Number(n) if *n >= 1.0 => *n as usize,
        _ => return None,
    };
    (1..=SLOTS).contains(&n).then(|| n - 1)
}

fn changed(model: &mut Model, persist: bool) {
    if persist {
        model.equipment_sets.dirty = true;
    }
    model
        .pending_events
        .push(("EQUIPMENT_SETS_CHANGED".to_string(), Vec::new()));
}

/// Whether a swap is still under way: the frame that queued it, and after that for as long as a
/// doll slot it touched carries a pending-move lock.
fn swap_in_progress(model: &mut Model, now: f64) -> bool {
    let Some((at, slots)) = model.equipment_sets.swap.clone() else {
        return false;
    };
    let busy = at == now
        || slots.iter().any(|&s| {
            model
                .inventory_slots
                .get(s)
                .and_then(|v| v.as_ref())
                .is_some_and(|v| v.locked)
        });
    if !busy {
        model.equipment_sets.swap = None;
    }
    busy
}

/// The moves that put `set` on, planned against a working copy of the doll and bags.
///
/// Returns the moves, the doll slots they touch, and whether every slot that had to be emptied
/// found a free bag slot.
fn plan_swap(model: &Model, set: &EquipmentSet) -> (Vec<ContainerMove>, Vec<usize>, bool) {
    let in_combat = model.unit("player").is_some_and(|u| u.in_combat);
    let mut worn: [u64; SLOTS + 1] = std::array::from_fn(|s| worn_guid(model, s));
    // guid by bag position, and the free positions of the general-purpose carried bags, lowest
    // bag and slot first.
    let mut bags: std::collections::HashMap<(i64, u32), u64> = std::collections::HashMap::new();
    for bag in searchable_bags(model) {
        if let Some(c) = model.containers.get(&bag) {
            for (&slot, s) in &c.slots {
                bags.insert((bag, slot), s.guid);
            }
        }
    }
    let mut free: Vec<(i64, u32)> = Vec::new();
    for bag in CARRIED_BAGS {
        if bag != 0 && bag_family(model, bag) != Some(0) {
            continue;
        }
        if let Some(c) = model.containers.get(&bag) {
            free.extend(
                (1..=c.num_slots)
                    .filter(|slot| !c.slots.contains_key(slot))
                    .map(|slot| (bag, slot)),
            );
        }
    }

    // An off hand the set wants bare comes off before the main hand goes on: a two-hander
    // arriving first would have the server clear the off hand itself, and the move planned for
    // it would then be aimed at nothing.
    let mut order: Vec<usize> = (1..=SLOTS).collect();
    if set.slots[OFF_HAND - 1] == SetSlot::Empty {
        order.swap(MAIN_HAND - 1, OFF_HAND - 1);
    }

    let (mut moves, mut touched, mut all_stored) = (Vec::new(), Vec::new(), true);
    for slot in order {
        if in_combat && !matches!(slot, MAIN_HAND | OFF_HAND | RANGED) {
            continue;
        }
        match set.slots[slot - 1] {
            SetSlot::Ignored => {}
            SetSlot::Item { guid, .. } => {
                if worn[slot] == guid {
                    continue;
                }
                if let Some(other) = (1..=SLOTS).find(|&s| worn[s] == guid) {
                    moves.push(ContainerMove {
                        src_bag: EQUIPMENT_BAG,
                        src_slot: other as u32,
                        dst_bag: EQUIPMENT_BAG,
                        dst_slot: slot as u32,
                        count: None,
                    });
                    worn.swap(slot, other);
                    touched.extend([slot, other]);
                } else if let Some((&(bag, bag_slot), _)) = bags
                    .iter()
                    .filter(|(_, g)| **g == guid)
                    .min_by_key(|(pos, _)| **pos)
                {
                    moves.push(ContainerMove {
                        src_bag: bag,
                        src_slot: bag_slot,
                        dst_bag: EQUIPMENT_BAG,
                        dst_slot: slot as u32,
                        count: None,
                    });
                    // A swap: what was worn lands where the set's item came from.
                    let displaced = std::mem::replace(&mut worn[slot], guid);
                    if displaced == 0 {
                        bags.remove(&(bag, bag_slot));
                    } else {
                        bags.insert((bag, bag_slot), displaced);
                    }
                    touched.push(slot);
                }
                // An item found nowhere is skipped: the slot keeps what it has.
            }
            SetSlot::Empty => {
                if worn[slot] == 0 {
                    continue;
                }
                if free.is_empty() {
                    all_stored = false;
                    continue;
                }
                let (bag, bag_slot) = free.remove(0);
                moves.push(ContainerMove {
                    src_bag: EQUIPMENT_BAG,
                    src_slot: slot as u32,
                    dst_bag: bag,
                    dst_slot: bag_slot,
                    count: None,
                });
                bags.insert((bag, bag_slot), std::mem::take(&mut worn[slot]));
                touched.push(slot);
            }
        }
    }
    (moves, touched, all_stored)
}

/// A worn bag's `BagFamily` mask (0 takes anything), `None` when the bag or its template is
/// unknown.
pub(super) fn bag_family(model: &Model, bag: i64) -> Option<u32> {
    let item_id = match bag {
        0 | -1 => return model.containers.contains_key(&bag).then_some(0),
        1..=4 => model
            .inventory_slots
            .get(19 + bag as usize)
            .and_then(|s| s.as_ref())
            .map(|s| s.item_id)?,
        5..=10 => model
            .bank_bag_slots
            .get((bag - 5) as usize)
            .and_then(|s| s.as_ref())
            .map(|s| s.item_id)?,
        _ => return None,
    };
    model
        .item_templates
        .get(&item_id)
        .map(super::item::family_mask)
}

pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;

    t.set(
        "CanUseEquipmentSets",
        lua.create_function(|lua, ()| {
            let now: f64 = lua.globals().get("__benilla_now").unwrap_or(0.0);
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            Ok(!swap_in_progress(&mut model, now))
        })?,
    )?;

    t.set(
        "GetNumEquipmentSets",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(model.equipment_sets.sets.len())
        })?,
    )?;

    // Always a table: every caller walks it with `ipairs`.
    t.set(
        "GetEquipmentSetIDs",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            lua.create_sequence_from(model.equipment_sets.sets.iter().map(|s| s.id))
        })?,
    )?;

    // Exact match: case-sensitive, untrimmed.
    t.set(
        "GetEquipmentSetID",
        lua.create_function(|lua, name: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Value::String(name) = name else {
                return Ok(None);
            };
            let Ok(name) = name.to_str() else {
                return Ok(None);
            };
            Ok(model
                .equipment_sets
                .sets
                .iter()
                .find(|s| s.name == *name)
                .map(|s| s.id))
        })?,
    )?;

    // name, icon, setID, isEquipped, numItems, numEquipped, numInInventory, numMissing,
    // numIgnored; nothing at all for an id no set has.
    t.set(
        "GetEquipmentSetInfo",
        lua.create_function(|lua, args: MultiValue| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(set) = set_id(args.front()).and_then(|id| model.equipment_sets.find(id))
            else {
                return Ok(MultiValue::new());
            };
            let (mut equipped, mut carried, mut missing, mut ignored) = (0, 0, 0, 0);
            let mut is_equipped = true;
            for (i, slot) in set.slots.iter().enumerate() {
                match *slot {
                    SetSlot::Ignored => ignored += 1,
                    SetSlot::Empty => is_equipped &= worn_guid(&model, i + 1) == 0,
                    SetSlot::Item { guid, .. } => {
                        is_equipped &= worn_guid(&model, i + 1) == guid;
                        match locate(&model, guid) {
                            Some(Found::Worn(_)) => equipped += 1,
                            Some(Found::Bag(..)) => carried += 1,
                            None => missing += 1,
                        }
                    }
                }
            }
            Ok(MultiValue::from_vec(vec![
                Value::String(lua.create_string(&set.name)?),
                Value::String(lua.create_string(&set.icon)?),
                Value::Integer(i64::from(set.id)),
                Value::Boolean(is_equipped),
                Value::Integer(equipped + carried + missing),
                Value::Integer(equipped),
                Value::Integer(carried),
                Value::Integer(missing),
                Value::Integer(ignored),
            ]))
        })?,
    )?;

    t.set(
        "GetIgnoredSlots",
        lua.create_function(|lua, args: MultiValue| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(set) = set_id(args.front()).and_then(|id| model.equipment_sets.find(id))
            else {
                return Ok(Value::Nil);
            };
            let ignored = set
                .slots
                .iter()
                .enumerate()
                .filter(|(_, s)| **s == SetSlot::Ignored)
                .map(|(i, _)| i + 1);
            Ok(Value::Table(lua.create_sequence_from(ignored)?))
        })?,
    )?;

    // {[slot] = 0 empty | 1 ignored | itemID | -1 unknown}, all 19 slots.
    t.set(
        "GetItemIDs",
        lua.create_function(|lua, args: MultiValue| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(set) = set_id(args.front()).and_then(|id| model.equipment_sets.find(id))
            else {
                return Ok(Value::Nil);
            };
            let out = lua.create_table()?;
            for (i, slot) in set.slots.iter().enumerate() {
                let value = match *slot {
                    SetSlot::Empty => 0,
                    SetSlot::Ignored => 1,
                    SetSlot::Item { item_id, .. } => item_id.map_or(-1, i64::from),
                };
                out.raw_set(i + 1, value)?;
            }
            Ok(Value::Table(out))
        })?,
    )?;

    // {[slot] = 0 empty | 1 ignored | -1 missing | packed location}, all 19 slots.
    t.set(
        "GetItemLocations",
        lua.create_function(|lua, args: MultiValue| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(set) = set_id(args.front()).and_then(|id| model.equipment_sets.find(id))
            else {
                return Ok(Value::Nil);
            };
            let out = lua.create_table()?;
            for (i, slot) in set.slots.iter().enumerate() {
                let value = match *slot {
                    SetSlot::Empty => 0,
                    SetSlot::Ignored => 1,
                    SetSlot::Item { guid, .. } => locate(&model, guid).map_or(-1, location_code),
                };
                out.raw_set(i + 1, value)?;
            }
            Ok(Value::Table(out))
        })?,
    )?;

    t.set(
        "CreateEquipmentSet",
        lua.create_function(|lua, args: MultiValue| {
            let Some(name) = args.front().map(set_name).transpose()?.flatten() else {
                return Ok(MultiValue::new());
            };
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            if model.equipment_sets.sets.iter().any(|s| s.name == name) {
                return Ok(MultiValue::new());
            }
            let slots = snapshot(&model);
            let store = &mut model.equipment_sets;
            store.last_id += 1;
            let id = store.last_id;
            store.sets.push(EquipmentSet {
                id,
                name,
                icon: icon_arg(args.get(1)).unwrap_or_else(|| DEFAULT_ICON.to_string()),
                slots,
            });
            changed(&mut model, true);
            Ok(MultiValue::from_vec(vec![Value::Integer(i64::from(id))]))
        })?,
    )?;

    t.set(
        "SaveEquipmentSet",
        lua.create_function(|lua, args: MultiValue| {
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            let slots = snapshot(&model);
            let Some(set) = set_id(args.front())
                .and_then(|id| model.equipment_sets.sets.iter_mut().find(|s| s.id == id))
            else {
                return Ok(());
            };
            set.slots = slots;
            if let Some(icon) = icon_arg(args.get(1)) {
                set.icon = icon;
            }
            changed(&mut model, true);
            Ok(())
        })?,
    )?;

    t.set(
        "ModifyEquipmentSet",
        lua.create_function(|lua, args: MultiValue| {
            let Some(name) = args.get(1).map(set_name).transpose()?.flatten() else {
                return Ok(());
            };
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            let Some(id) = set_id(args.front()) else {
                return Ok(());
            };
            let store = &mut model.equipment_sets;
            if store.sets.iter().any(|s| s.name == name && s.id != id) {
                return Ok(());
            }
            let Some(set) = store.sets.iter_mut().find(|s| s.id == id) else {
                return Ok(());
            };
            set.name = name;
            changed(&mut model, true);
            Ok(())
        })?,
    )?;

    t.set(
        "DeleteEquipmentSet",
        lua.create_function(|lua, args: MultiValue| {
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            let Some(id) = set_id(args.front()) else {
                return Ok(());
            };
            let store = &mut model.equipment_sets;
            let before = store.sets.len();
            store.sets.retain(|s| s.id != id);
            if store.sets.len() != before {
                changed(&mut model, true);
            }
            Ok(())
        })?,
    )?;

    // The save mask: session state, read by the next Create/Save and never written to the file.
    for (name, value) in [("IgnoreSlotForSave", true), ("UnignoreSlotForSave", false)] {
        t.set(
            name,
            lua.create_function(move |lua, args: MultiValue| {
                let mut model = lua.app_data_mut::<Model>().expect("model app_data");
                if let Some(i) = slot_index(args.front()) {
                    model.equipment_sets.ignore_for_save[i] = value;
                    changed(&mut model, false);
                }
                Ok(())
            })?,
        )?;
    }
    t.set(
        "IsSlotIgnoredForSave",
        lua.create_function(|lua, args: MultiValue| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(slot_index(args.front()).is_some_and(|i| model.equipment_sets.ignore_for_save[i]))
        })?,
    )?;
    t.set(
        "ClearIgnoredSlotsForSave",
        lua.create_function(|lua, ()| {
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            model.equipment_sets.ignore_for_save = [false; SLOTS];
            changed(&mut model, false);
            Ok(())
        })?,
    )?;

    // True while an item of the set has a pickup or a move in flight.
    t.set(
        "EquipmentSetContainsLockedItems",
        lua.create_function(|lua, args: MultiValue| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(set) = set_id(args.front()).and_then(|id| model.equipment_sets.find(id))
            else {
                return Ok(false);
            };
            Ok(set.slots.iter().any(|slot| {
                let SetSlot::Item { guid, .. } = *slot else {
                    return false;
                };
                match locate(&model, guid) {
                    Some(Found::Worn(s)) => model
                        .inventory_slots
                        .get(s)
                        .and_then(|v| v.as_ref())
                        .is_some_and(|v| v.locked),
                    Some(Found::Bag(bag, s)) => model
                        .containers
                        .get(&bag)
                        .and_then(|c| c.slots.get(&s))
                        .is_some_and(|v| v.locked),
                    None => false,
                }
            }))
        })?,
    )?;

    // UseEquipmentSet(setID) -> true when the swap started. The outcome follows on the next
    // frame as `EQUIPMENT_SWAP_FINISHED(success, setID)`, after `EQUIPMENT_SWAP_PENDING(setID)`.
    t.set(
        "UseEquipmentSet",
        lua.create_function(|lua, args: MultiValue| {
            let now: f64 = lua.globals().get("__benilla_now").unwrap_or(0.0);
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            let Some(id) = set_id(args.front()) else {
                return Ok(false);
            };
            let Some(set) = model.equipment_sets.find(id).cloned() else {
                return Ok(false);
            };
            if swap_in_progress(&mut model, now)
                || matches!(model.cursor, Some(CursorPayload::Item(_)))
            {
                return Ok(false);
            }
            let (moves, touched, all_stored) = plan_swap(&model, &set);
            if !moves.is_empty() {
                model.equipment_sets.swap = Some((now, touched));
            }
            model.container_moves.extend(moves);
            let id_value = ScriptValue::Int(i64::from(id));
            model
                .pending_events
                .push(("EQUIPMENT_SWAP_PENDING".to_string(), vec![id_value.clone()]));
            model.pending_events.push((
                "EQUIPMENT_SWAP_FINISHED".to_string(),
                vec![
                    if all_stored {
                        ScriptValue::Int(1)
                    } else {
                        ScriptValue::Nil
                    },
                    id_value,
                ],
            ));
            Ok(true)
        })?,
    )?;

    Ok(t)
}

/// Whether an item of `inventory_type` goes in doll slot `slot` (1..=19). A two-hander is a
/// main-hand item only, and the main-hand and off-hand weapon types keep to their own hand.
fn fits_slot(inventory_type: u32, slot: usize) -> bool {
    match slot {
        1..=4 | 6..=10 => inventory_type as usize == slot,
        5 => matches!(inventory_type, 5 | 20),
        11 | 12 => inventory_type == 11,
        13 | 14 => inventory_type == 12,
        15 => inventory_type == 16,
        MAIN_HAND => matches!(inventory_type, 13 | 17 | 21),
        OFF_HAND => matches!(inventory_type, 13 | 14 | 22 | 23),
        RANGED => matches!(inventory_type, 15 | 25 | 26),
        19 => inventory_type == 19,
        _ => false,
    }
}

/// The bare global of the same family as `GetItemLocations`: it speaks the packed location code.
pub(super) fn install_globals(lua: &Lua) -> mlua::Result<()> {
    // `GetInventoryItemsForSlot(slot, returnTable [, transmogrify])` fills `returnTable` with
    // `[packed location] = itemLink` for every worn item and every item in the backpack and the
    // four bags that fits doll slot `slot`, and returns that same table. The bank is not walked
    // and the third argument changes nothing. An item whose template has not landed is skipped:
    // its inventory type is not known.
    lua.globals().set(
        "GetInventoryItemsForSlot",
        lua.create_function(|lua, args: MultiValue| {
            let usage = || {
                mlua::Error::runtime(
                    "Usage: GetInventoryItemsForSlot(slot, returnTable [, transmog])",
                )
            };
            let slot = slot_index(args.front()).map(|i| i + 1).ok_or_else(usage)?;
            let Some(Value::Table(out)) = args.get(1) else {
                return Err(usage());
            };
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let fits = |item_id: u32| {
                model
                    .item_templates
                    .get(&item_id)
                    .is_some_and(|v| fits_slot(v.inventory_type, slot))
            };
            for worn in 1..=SLOTS {
                let Some(s) = model.inventory_slots.get(worn).and_then(|s| s.as_ref()) else {
                    continue;
                };
                if let Some(link) = s.link.as_deref().filter(|_| fits(s.item_id)) {
                    out.raw_set(location_code(Found::Worn(worn)), link)?;
                }
            }
            for bag in CARRIED_BAGS {
                let Some(c) = model.containers.get(&bag) else {
                    continue;
                };
                for (&at, s) in &c.slots {
                    if let Some(link) = s.link.as_deref().filter(|_| fits(s.item_id)) {
                        out.raw_set(location_code(Found::Bag(bag, at)), link)?;
                    }
                }
            }
            Ok(out.clone())
        })?,
    )
}

#[cfg(test)]
mod tests {
    use super::{EquipmentSets, SetSlot};
    use crate::script::{
        ContainerMove, ContainerSlot, ContainerState, InvSlotView, InventorySlots, UiScript,
        EQUIPMENT_BAG,
    };

    fn worn(item_id: u32, guid: u64) -> Option<InvSlotView> {
        Some(InvSlotView {
            item_id,
            guid,
            ..Default::default()
        })
    }

    fn bag(num_slots: u32, items: &[(u32, u32, u64)]) -> ContainerState {
        ContainerState {
            name: Some("Backpack".into()),
            num_slots,
            slots: items
                .iter()
                .map(|&(slot, item_id, guid)| {
                    (
                        slot,
                        ContainerSlot {
                            item_id,
                            guid,
                            count: 1,
                            ..Default::default()
                        },
                    )
                })
                .collect(),
        }
    }

    /// A helm (slot 1), a two-hander (16) and nothing else.
    fn doll() -> InventorySlots {
        let mut slots: InventorySlots = Default::default();
        slots[1] = worn(100, 0xA1);
        slots[16] = worn(200, 0xA2);
        slots
    }

    #[test]
    fn a_fresh_character_has_no_sets_and_may_make_them() {
        let s = UiScript::new().unwrap();
        assert!(s
            .eval::<bool>("return C_EquipmentSet.CanUseEquipmentSets()")
            .unwrap());
        assert_eq!(
            s.eval::<i64>("return C_EquipmentSet.GetNumEquipmentSets()")
                .unwrap(),
            0
        );
        assert_eq!(
            s.eval::<i64>("return #C_EquipmentSet.GetEquipmentSetIDs()")
                .unwrap(),
            0
        );
        // An unknown id answers no values at all, which is "no such set" rather than a blank one.
        assert_eq!(s.arity("C_EquipmentSet.GetEquipmentSetInfo(1)").unwrap(), 0);
        assert!(s
            .eval::<bool>(r#"return C_EquipmentSet.GetEquipmentSetID("Tank") == nil"#)
            .unwrap());
        assert!(!s
            .eval::<bool>("return C_EquipmentSet.UseEquipmentSet(1)")
            .unwrap());
        assert!(s.errors().is_empty(), "handler errors: {:?}", s.errors());
    }

    #[test]
    fn create_snapshots_the_doll_by_guid_and_reports_nine_values() {
        let mut s = UiScript::new().unwrap();
        s.set_inventory_slots(doll());
        assert_eq!(
            s.eval::<i64>(r#"return C_EquipmentSet.CreateEquipmentSet("Tank", "INV_Shield_06")"#)
                .unwrap(),
            1
        );
        assert_eq!(
            s.eval::<String>(
                r#"local n, icon, id, eq, items, worn, inv, missing, ignored =
                       C_EquipmentSet.GetEquipmentSetInfo(1)
                   return table.concat({n, icon, id, tostring(eq), items, worn, inv, missing,
                                        ignored}, ",")"#
            )
            .unwrap(),
            "Tank,INV_Shield_06,1,true,2,2,0,0,0"
        );
        assert_eq!(s.arity("C_EquipmentSet.GetEquipmentSetInfo(1)").unwrap(), 9);
        assert_eq!(
            s.eval::<String>(
                r#"local ids = C_EquipmentSet.GetItemIDs(1)
                   return ids[1] .. "," .. ids[2] .. "," .. ids[16] .. "," .. table.getn(ids)"#
            )
            .unwrap(),
            "100,0,200,19"
        );
        // Worn slots pack as PLAYER | slot; a slot saved empty is 0.
        assert_eq!(
            s.eval::<String>(
                r#"local loc = C_EquipmentSet.GetItemLocations(1)
                   return loc[1] .. "," .. loc[2] .. "," .. loc[16]"#
            )
            .unwrap(),
            format!("{},0,{}", 0x100001, 0x100010)
        );
        // A name in use, and an empty one, both answer nothing; a default icon fills in.
        assert_eq!(
            s.arity(r#"C_EquipmentSet.CreateEquipmentSet("Tank")"#)
                .unwrap(),
            0
        );
        assert_eq!(
            s.arity(r#"C_EquipmentSet.CreateEquipmentSet("")"#).unwrap(),
            0
        );
        assert_eq!(
            s.eval::<String>(
                r#"local id = C_EquipmentSet.CreateEquipmentSet("He|al")
                   local name, icon = C_EquipmentSet.GetEquipmentSetInfo(id)
                   return id .. name .. icon"#
            )
            .unwrap(),
            "2HealINV_Misc_QuestionMark"
        );
        assert!(s
            .eval::<bool>(
                r#"local ok, err = pcall(C_EquipmentSet.CreateEquipmentSet,
                                         string.rep("x", 32))
                   return not ok and string.find(tostring(err), "Invalid string for setName") ~= nil"#
            )
            .unwrap());
    }

    #[test]
    fn the_save_mask_marks_slots_ignored_and_ids_are_never_reused() {
        let mut s = UiScript::new().unwrap();
        s.set_inventory_slots(doll());
        s.run(
            r#"C_EquipmentSet.IgnoreSlotForSave(1)
               assert(C_EquipmentSet.IsSlotIgnoredForSave(1) == true)
               assert(C_EquipmentSet.IsSlotIgnoredForSave(2) == false)
               local id = C_EquipmentSet.CreateEquipmentSet("A")
               local ignored = C_EquipmentSet.GetIgnoredSlots(id)
               assert(table.getn(ignored) == 1 and ignored[1] == 1)
               assert(C_EquipmentSet.GetItemIDs(id)[1] == 1)
               local _, _, _, _, items, _, _, _, numIgnored = C_EquipmentSet.GetEquipmentSetInfo(id)
               assert(items == 1 and numIgnored == 1)
               C_EquipmentSet.ClearIgnoredSlotsForSave()
               assert(C_EquipmentSet.IsSlotIgnoredForSave(1) == false)
               C_EquipmentSet.ModifyEquipmentSet(id, "B")
               assert(C_EquipmentSet.GetEquipmentSetID("B") == id)
               assert(C_EquipmentSet.GetEquipmentSetID("A") == nil)
               C_EquipmentSet.DeleteEquipmentSet(id)
               assert(C_EquipmentSet.GetNumEquipmentSets() == 0)
               assert(C_EquipmentSet.CreateEquipmentSet("C") == id + 1)"#,
        )
        .unwrap();
    }

    #[test]
    fn using_a_set_queues_the_paper_dolls_own_moves() {
        let mut s = UiScript::new().unwrap();
        s.set_inventory_slots(doll());
        s.run(r#"C_EquipmentSet.CreateEquipmentSet("TwoHand")"#)
            .unwrap();
        // The helm goes to the backpack, a different helm and a sword-and-board are worn, and
        // the two-hander sits in bag 1.
        let mut slots: InventorySlots = Default::default();
        slots[1] = worn(101, 0xB1);
        slots[16] = worn(201, 0xB2);
        slots[17] = worn(202, 0xB3);
        slots[5] = worn(300, 0xB4);
        s.set_inventory_slots(slots);
        s.set_container(0, Some(bag(4, &[(1, 100, 0xA1)])));
        s.set_container(1, Some(bag(4, &[(2, 200, 0xA2)])));
        s.take_container_moves();

        assert_eq!(
            s.eval::<String>(
                r#"local _, _, _, eq, items, worn, inv, missing = C_EquipmentSet.GetEquipmentSetInfo(1)
                   return tostring(eq) .. items .. worn .. inv .. missing"#
            )
            .unwrap(),
            "false2020"
        );
        assert_eq!(
            s.eval::<i64>("return C_EquipmentSet.GetItemLocations(1)[16]")
                .unwrap(),
            0x300102,
            "PLAYER | BAGS | bag 1 | slot 2"
        );
        assert!(s
            .eval::<bool>("return C_EquipmentSet.UseEquipmentSet(1)")
            .unwrap());
        let mv = |src_bag, src_slot, dst_bag, dst_slot| ContainerMove {
            src_bag,
            src_slot,
            dst_bag,
            dst_slot,
            count: None,
        };
        assert_eq!(
            s.take_container_moves(),
            vec![
                // The set's helm swaps with the worn one.
                mv(0, 1, EQUIPMENT_BAG, 1),
                // The chest the set saved as empty comes off into the first free backpack slot.
                mv(EQUIPMENT_BAG, 5, 0, 2),
                // The off hand comes off before the two-hander goes on.
                mv(EQUIPMENT_BAG, 17, 0, 3),
                mv(1, 2, EQUIPMENT_BAG, 16),
            ]
        );
        assert!(
            !s.eval::<bool>("return C_EquipmentSet.CanUseEquipmentSets()")
                .unwrap(),
            "a swap is in progress for the frame that queued it"
        );
        assert!(!s
            .eval::<bool>("return C_EquipmentSet.UseEquipmentSet(1)")
            .unwrap());
        // The outcome arrives as events on the next frame, never inside the call.
        s.run(
            r#"swapLog = {}
               local f = CreateFrame("Frame")
               f:RegisterEvent("EQUIPMENT_SWAP_PENDING")
               f:RegisterEvent("EQUIPMENT_SWAP_FINISHED")
               f:SetScript("OnEvent", function()
                   table.insert(swapLog, event .. ":" .. tostring(arg1) .. ":" .. tostring(arg2))
               end)"#,
        )
        .unwrap();
        s.tick(0.1);
        assert_eq!(
            s.eval::<String>(r#"return table.concat(swapLog, " ")"#)
                .unwrap(),
            "EQUIPMENT_SWAP_PENDING:1:nil EQUIPMENT_SWAP_FINISHED:1:1"
        );
        assert!(s
            .eval::<bool>("return C_EquipmentSet.CanUseEquipmentSets()")
            .unwrap());
    }

    #[test]
    fn a_missing_item_is_skipped_and_full_bags_report_failure() {
        let mut s = UiScript::new().unwrap();
        s.set_inventory_slots(doll());
        s.run(r#"C_EquipmentSet.CreateEquipmentSet("Bare")"#)
            .unwrap();
        // The helm is gone altogether; a chest is worn that the set wants off, with no room.
        let mut slots: InventorySlots = Default::default();
        slots[16] = worn(200, 0xA2);
        slots[5] = worn(300, 0xB4);
        s.set_inventory_slots(slots);
        s.set_container(0, Some(bag(1, &[(1, 999, 0xC1)])));
        s.take_container_moves();
        assert_eq!(
            s.eval::<i64>("return C_EquipmentSet.GetItemLocations(1)[1]")
                .unwrap(),
            -1
        );
        assert!(s
            .eval::<bool>("return C_EquipmentSet.UseEquipmentSet(1)")
            .unwrap());
        assert!(s.take_container_moves().is_empty());
        s.run(
            r#"local f = CreateFrame("Frame")
               f:RegisterEvent("EQUIPMENT_SWAP_FINISHED")
               f:SetScript("OnEvent", function() swapOk = arg1 swapSet = arg2 swapSeen = true end)"#,
        )
        .unwrap();
        s.tick(0.1);
        assert!(s
            .eval::<bool>("return swapSeen == true and swapOk == nil and swapSet == 1")
            .unwrap());
    }

    #[test]
    fn a_held_item_refuses_the_swap_and_combat_moves_weapons_only() {
        let mut s = UiScript::new().unwrap();
        s.set_inventory_slots(doll());
        s.run(r#"C_EquipmentSet.CreateEquipmentSet("Set")"#)
            .unwrap();
        let mut slots: InventorySlots = Default::default();
        slots[1] = worn(101, 0xB1);
        slots[16] = worn(201, 0xB2);
        s.set_inventory_slots(slots);
        s.set_container(0, Some(bag(4, &[(1, 100, 0xA1), (2, 200, 0xA2)])));
        s.run("PickupContainerItem(0, 1)").unwrap();
        assert!(!s
            .eval::<bool>("return C_EquipmentSet.UseEquipmentSet(1)")
            .unwrap());
        s.run("ClearCursor()").unwrap();
        s.take_container_moves();

        s.set_unit(
            "player",
            Some(crate::script::UnitState {
                in_combat: true,
                ..Default::default()
            }),
        );
        assert!(s
            .eval::<bool>("return C_EquipmentSet.UseEquipmentSet(1)")
            .unwrap());
        assert_eq!(
            s.take_container_moves(),
            vec![ContainerMove {
                src_bag: 0,
                src_slot: 2,
                dst_bag: EQUIPMENT_BAG,
                dst_slot: 16,
                count: None,
            }],
            "the helm waits for the fight to end"
        );
    }

    #[test]
    fn the_file_text_round_trips_and_a_damaged_line_costs_only_itself() {
        let mut s = UiScript::new().unwrap();
        assert!(!s.equipment_sets_loaded());
        s.set_inventory_slots(doll());
        s.run(
            r#"C_EquipmentSet.IgnoreSlotForSave(19)
               C_EquipmentSet.CreateEquipmentSet("Tank", "INV_Shield_06")"#,
        )
        .unwrap();
        let text = s.take_equipment_sets_dirty().expect("a create dirties");
        assert_eq!(
            text,
            "# ClassicAPI Equipment Sets v1\nset 1\n  name=Tank\n  icon=INV_Shield_06\n  \
             slot 1 guid=0x00000000000000A1 item=100\n  slot 16 guid=0x00000000000000A2 item=200\n  \
             slot 19 ignored\n"
        );
        assert!(s.take_equipment_sets_dirty().is_none(), "drained");

        let mut fresh = UiScript::new().unwrap();
        fresh.load_equipment_sets(&format!(
            "{text}set 7\n  name=Heal\n  slot 99 guid=0x1\n  slot 2 guid=zz\n  slot 3 guid=0x10\n"
        ));
        assert!(fresh.equipment_sets_loaded());
        assert!(fresh.take_equipment_sets_dirty().is_none());
        assert_eq!(
            fresh
                .eval::<String>(
                    r#"local ids = C_EquipmentSet.GetEquipmentSetIDs()
                       local heal = C_EquipmentSet.GetItemIDs(7)
                       return ids[1] .. "," .. ids[2] .. "," .. heal[2] .. "," .. heal[3]"#
                )
                .unwrap(),
            "1,7,0,-1"
        );
        // Ids continue past the highest the file held.
        assert_eq!(
            fresh
                .eval::<i64>(r#"return C_EquipmentSet.CreateEquipmentSet("New")"#)
                .unwrap(),
            8
        );
        let parsed = EquipmentSets::parse(&text);
        assert_eq!(parsed[0].slots[18], SetSlot::Ignored);
        assert_eq!(
            parsed[0].slots[0],
            SetSlot::Item {
                guid: 0xA1,
                item_id: Some(100)
            }
        );
    }

    #[test]
    fn inventory_items_for_slot_fills_the_callers_table_by_packed_location() {
        use crate::script::ItemTemplateView;
        let mut s = UiScript::new().unwrap();
        let template = |inventory_type: u32| ItemTemplateView {
            name: "Thing".into(),
            inventory_type,
            ..Default::default()
        };
        s.set_item_template(100, template(1)); // helm
        s.set_item_template(200, template(17)); // two-hander
        s.set_item_template(300, template(13)); // one-hander
        s.set_item_template(400, template(14)); // shield
        let link = |id: u32| Some(format!("|cffffffff|Hitem:{id}:0:0:0|h[Thing]|h|r"));
        let mut slots = doll();
        for slot in slots.iter_mut().flatten() {
            slot.link = link(slot.item_id);
        }
        s.set_inventory_slots(slots);
        let mut pack = bag(16, &[(2, 300, 0xB1), (3, 400, 0xB2), (4, 100, 0xB3)]);
        for slot in pack.slots.values_mut() {
            slot.link = link(slot.item_id);
        }
        s.set_container(0, Some(pack));

        // Main hand: the worn two-hander and the bagged one-hander, not the shield.
        assert_eq!(
            s.eval::<(bool, i64, bool, bool, bool)>(
                r#"local t = {}
                   local r = GetInventoryItemsForSlot(16, t)
                   local n = 0
                   for _ in pairs(t) do n = n + 1 end
                   return r == t, n,
                          string.find(t[0x100000 + 16], "item:200", 1, true) ~= nil,
                          string.find(t[0x300000 + 2], "item:300", 1, true) ~= nil,
                          t[0x300000 + 3] == nil"#
            )
            .unwrap(),
            (true, 2, true, true, true)
        );
        // Off hand: the one-hander and the shield; the two-hander stays in the main hand.
        assert_eq!(
            s.eval::<i64>(
                "local n = 0
                 for _ in pairs(GetInventoryItemsForSlot(17, {}, true)) do n = n + 1 end
                 return n"
            )
            .unwrap(),
            2
        );
        for bad in ["0, {}", "20, {}", "16", "16, 5", "'x', {}"] {
            assert!(
                s.eval::<String>(&format!(
                    "local ok, err = pcall(GetInventoryItemsForSlot, {bad}) return tostring(err)"
                ))
                .unwrap()
                .contains("Usage: GetInventoryItemsForSlot(slot, returnTable [, transmog])"),
                "{bad}"
            );
        }
    }
}
