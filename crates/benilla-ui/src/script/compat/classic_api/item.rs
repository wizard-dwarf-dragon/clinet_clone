//! ClassicAPI's `Item` namespace (`C_Item`), plus the bare globals its upstream docs list in the
//! same section. Modern WoW's id-first/table-returning shape over the same item state the stock
//! 1.12 verbs already read: `Model::item_templates` (the `ItemTemplateView` cache every item
//! tooltip renders through), `Model::containers` (bags) and `Model::inventory_slots` (equipment).
//! Return shapes are the upstream repo's own `docs/API.md`.
//!
//! **Two kinds of argument.** An item *reference* names a kind of item: an id, a string holding
//! `item:N` (bare or a full chat link), and for the entries that say so a name ([`item_ref`],
//! [`Want`]). An item *location* names one carried instance: `{bagID=, slotIndex=}`,
//! `{equipmentSlotIndex=}`, or the `"0x…"` guid string `GetItemGUID` hands out ([`item_loc`]).
//! `ItemLocation` objects (`item_location.rs`) are those same plain tables with methods on.
//!
//! **Cached or not.** A getter documented as loading on a miss goes through [`template`], which
//! records the ask the app turns into `CMSG_ITEM_QUERY`; one documented as reading the cache only
//! goes through [`cached`] and records nothing.
//!
//! Left out, each for a stated reason:
//! - **`GetItemStats`, `GetItemStatDelta`**: most of the documented keys (crit, hit, attack and
//!   spell power, regen) are decoded from the item's on-equip spell auras, and no spell effect
//!   data crosses into this crate. The record half alone would read as the whole answer.
//! - **`LockItem`, `LockItemByGUID`, `UnlockItem`, `UnlockAllItems`**: the lock is the app's
//!   pending-operation flag (`ContainerSlot::locked`), set when a move is sent and cleared by the
//!   server's answer. A script writing it would fight that owner. `IsLocked` reads it.
//! - **`UseAtCursor`, `UseAtUnit`**: item use aimed at a ground point or a unit is a send no
//!   stock path here makes with those arguments.
//! - **`IsCurrentItem`**: the item being cast is not in the model.
//! - **`IsConsumableItem`'s reagent leg**: a use spell that costs reagents is not recognised;
//!   ammo, thrown weapons and draining charges are.
//! - **`GetItemCount`'s reagent leg**: `includeUses` sums charges; it does not turn a use
//!   spell's reagents into a cast count.

use mlua::{IntoLua, Lua, MultiValue, Table, Value};

use super::container::{link_name, openable};
use crate::script::item_stats::{equip_loc_token, item_link};
use crate::script::{
    ContainerMove, ItemRawFields, ItemTemplateView, Model, ScriptValue, EQUIPMENT_BAG,
};

/// `INVSLOT_FIRST_EQUIPPED`/`INVSLOT_LAST_EQUIPPED`: the 1-based ends of the *equipment* band, as
/// this client's own slot numbering already fixes them — `char_stats.rs`'s `InventorySlots` is
/// documented "0 ammo, 1..=19 equipment, 20..=23 the equipped bags" and its `SLOT_INFO` is
/// `PaperDollItemFrame.dbc`'s own table, where `HeadSlot` is 1 and `TabardSlot` 19. So these are
/// read off the tree, not taken from a later client's headers.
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
/// The keyring's container id.
const KEYRING: i64 = -2;

/// An item *reference* as the upstream docs define it for the `*ByID` family: a numeric id, a
/// string holding `item:N` (a bare string or a full chat link), or a numeric string. Anything
/// unparseable is `None` rather than an error — the modern functions answer nil for a bad
/// reference where 1.12's `GetItemInfo` raises a usage error, and these are the modern ones.
pub(super) fn item_ref(v: &Value) -> Option<u32> {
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

/// An *itemInfo* argument: everything [`item_ref`] takes, plus an item's plain name, matched
/// without regard to case against the templates this session has seen.
pub(super) fn item_info_ref(model: &Model, v: &Value) -> Option<u32> {
    if let Some(id) = item_ref(v) {
        return Some(id);
    }
    let Value::String(s) = v else {
        return None;
    };
    let name = s.to_str().ok()?;
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    // The lowest id, so the answer does not depend on the map's order.
    model
        .item_templates
        .iter()
        .filter(|(_, t)| t.name.eq_ignore_ascii_case(name))
        .map(|(&id, _)| id)
        .min()
}

/// One carried item's place: a bag slot or a worn slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ItemLoc {
    Bag { bag: i64, slot: u32 },
    Equipment { slot: usize },
}

/// The guid spelling every entry here reads and writes: `0x` and sixteen upper-case hex digits.
pub(super) fn guid_string(guid: u64) -> String {
    format!("0x{guid:016X}")
}

/// A guid string back to its number; `None` for anything but `0x` + 1..=16 hex digits, and for
/// the zero guid, which names no item.
pub(super) fn parse_guid(s: &str) -> Option<u64> {
    let hex = s
        .trim()
        .strip_prefix("0x")
        .or_else(|| s.trim().strip_prefix("0X"))?;
    if hex.is_empty() || hex.len() > 16 {
        return None;
    }
    u64::from_str_radix(hex, 16).ok().filter(|g| *g != 0)
}

/// Where the item with this guid is carried: the 19 worn slots first, then the backpack and the
/// four worn bags, lowest bag and slot first. The bank is not walked.
fn locate_guid(model: &Model, guid: u64) -> Option<ItemLoc> {
    if guid == 0 {
        return None;
    }
    let worn = (INVSLOT_FIRST_EQUIPPED as usize..=INVSLOT_LAST_EQUIPPED as usize).find(|&slot| {
        model
            .inventory_slots
            .get(slot)
            .and_then(|s| s.as_ref())
            .is_some_and(|s| s.item_id != 0 && s.guid == guid)
    });
    if let Some(slot) = worn {
        return Some(ItemLoc::Equipment { slot });
    }
    CARRIED_BAGS.iter().find_map(|&bag| {
        let c = model.containers.get(&bag)?;
        c.slots
            .iter()
            .filter(|(_, s)| s.item_id != 0 && s.guid == guid)
            .map(|(&slot, _)| slot)
            .min()
            .map(|slot| ItemLoc::Bag { bag, slot })
    })
}

/// An item *location* argument: the two table shapes, or a guid string resolved to where that
/// item is right now.
fn item_loc(model: &Model, v: &Value) -> Option<ItemLoc> {
    match v {
        Value::Table(t) => {
            if let Ok(slot) = t.get::<usize>("equipmentSlotIndex") {
                if slot > 0 {
                    return Some(ItemLoc::Equipment { slot });
                }
            }
            let bag: i64 = t.get("bagID").ok()?;
            let slot: u32 = t.get("slotIndex").ok()?;
            Some(ItemLoc::Bag { bag, slot })
        }
        Value::String(s) => locate_guid(model, parse_guid(&s.to_str().ok()?)?),
        _ => None,
    }
}

/// The per-instance facts a location reads, the same whichever kind of slot holds the item.
struct Inst<'a> {
    item_id: u32,
    guid: u64,
    count: u32,
    link: Option<&'a str>,
    locked: bool,
    bound: bool,
    flags: u32,
    durability: Option<(u32, u32)>,
    raw: &'a ItemRawFields,
}

impl Inst<'_> {
    /// Durability 0 of a real maximum: the item is worn or carried but does nothing.
    fn broken(&self) -> bool {
        matches!(self.durability, Some((0, max)) if max > 0)
    }
}

/// The item at a location, `None` for an empty or unknown slot.
fn inst<'a>(model: &'a Model, loc: &ItemLoc) -> Option<Inst<'a>> {
    let found = match *loc {
        ItemLoc::Bag { bag, slot } => {
            let s = model.containers.get(&bag)?.slots.get(&slot)?;
            Inst {
                item_id: s.item_id,
                guid: s.guid,
                count: s.count,
                link: s.link.as_deref(),
                locked: s.locked,
                bound: s.already_bound,
                flags: s.flags,
                durability: s.durability,
                raw: &s.raw,
            }
        }
        // `inventory_slots` is indexed by the live API's own slot id (0 is ammo).
        ItemLoc::Equipment { slot } => {
            let s = model.inventory_slots.get(slot)?.as_ref()?;
            Inst {
                item_id: s.item_id,
                guid: s.guid,
                count: s.count,
                link: s.link.as_deref(),
                locked: s.locked,
                bound: s.already_bound,
                flags: s.flags,
                durability: s.durability,
                raw: &s.raw,
            }
        }
    };
    (found.item_id != 0).then_some(found)
}

/// The template id an item location argument resolves to.
pub(super) fn id_at(model: &Model, v: &Value) -> Option<u32> {
    inst(model, &item_loc(model, v)?).map(|i| i.item_id)
}

/// The name an instance shows: its link's bracketed text (random suffix included), else its
/// template's.
fn decorated_name<'a>(model: &'a Model, i: &Inst<'a>) -> Option<&'a str> {
    i.link.and_then(link_name).or_else(|| {
        model
            .item_templates
            .get(&i.item_id)
            .map(|t| t.name.as_str())
    })
}

/// What a by-name entry is looking for: an item id, or a decorated name in lower case. One
/// predicate for `IsEquippedItem`, `GetItemCount`, `UseItemByName` and `EquipItemByName`, so the
/// four cannot disagree about which item a string names.
enum Want {
    Id(u32),
    Name(String),
}

impl Want {
    fn parse(v: &Value) -> Option<Want> {
        if let Some(id) = item_ref(v) {
            return (id != 0).then_some(Want::Id(id));
        }
        let Value::String(s) = v else {
            return None;
        };
        let name = s.to_str().ok()?.trim().to_lowercase();
        (!name.is_empty()).then_some(Want::Name(name))
    }

    fn matches(&self, model: &Model, i: &Inst) -> bool {
        match self {
            Want::Id(id) => i.item_id == *id,
            Want::Name(name) => decorated_name(model, i).is_some_and(|n| n.to_lowercase() == *name),
        }
    }
}

/// Every occupied slot of `bag`, lowest slot first.
fn bag_locs(model: &Model, bag: i64) -> Vec<ItemLoc> {
    let Some(c) = model.containers.get(&bag) else {
        return Vec::new();
    };
    let mut slots: Vec<u32> = c
        .slots
        .iter()
        .filter(|(_, s)| s.item_id != 0)
        .map(|(&slot, _)| slot)
        .collect();
    slots.sort_unstable();
    slots
        .into_iter()
        .map(|slot| ItemLoc::Bag { bag, slot })
        .collect()
}

/// The first carried bag slot holding what `want` names.
fn find_in_bags(model: &Model, want: &Want) -> Option<ItemLoc> {
    CARRIED_BAGS
        .iter()
        .flat_map(|&bag| bag_locs(model, bag))
        .find(|loc| inst(model, loc).is_some_and(|i| want.matches(model, &i)))
}

/// What a macro line's item word resolved to ([`named_item`]).
pub(super) struct NamedItem {
    pub(super) loc: ItemLoc,
    pub(super) item_id: u32,
    /// Whether the item goes in an equipment slot, per its cached template; `false` while the
    /// template is not cached.
    pub(super) equippable: bool,
}

/// The item a macro line names by `item:N`, a link or a name: a worn one first, lowest slot
/// first, then the carried bags. A bare number is not an item here; the macro language reads
/// numbers as slots and spell ids before it asks.
pub(super) fn named_item(model: &Model, v: &Value) -> Option<NamedItem> {
    let Value::String(text) = v else {
        return None;
    };
    if text.to_str().ok()?.trim().parse::<f64>().is_ok() {
        return None;
    }
    let want = Want::parse(v)?;
    let loc = (INVSLOT_FIRST_EQUIPPED as usize..=INVSLOT_LAST_EQUIPPED as usize)
        .map(|slot| ItemLoc::Equipment { slot })
        .find(|loc| inst(model, loc).is_some_and(|i| want.matches(model, &i)))
        .or_else(|| find_in_bags(model, &want))?;
    let item_id = inst(model, &loc)?.item_id;
    let equippable = model
        .item_templates
        .get(&item_id)
        .is_some_and(|t| t.inventory_type != 0);
    Some(NamedItem {
        loc,
        item_id,
        equippable,
    })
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

/// The cached template and nothing else: a miss stays a miss, for the entries documented as
/// reading the cache without loading.
fn cached(lua: &Lua, item_id: u32) -> Option<ItemTemplateView> {
    lua.app_data_ref::<Model>()
        .expect("model app_data")
        .item_templates
        .get(&item_id)
        .cloned()
}

/// Template flag bits the upstream docs name, read off `ItemTemplateView::flags`.
const FLAG_CONJURED: u32 = 0x2;
const FLAG_OPENABLE: u32 = 0x4;
const FLAG_LOOTABLE: u32 = 0x10;
const FLAG_WRAPPER: u32 = 0x200;

/// Item classes and inventory types the predicates below name.
const CLASS_CONTAINER: u32 = 1;
const CLASS_PROJECTILE: u32 = 6;
const CLASS_QUIVER: u32 = 11;
const INVTYPE_THROWN: u32 = 25;
/// The on-use spell trigger.
const TRIGGER_USE: u32 = 0;

/// The `BagFamily` mask ClassicAPI reports for a template: bit `id - 1` of the template's own
/// family id, 0 for a bag that takes anything. A specialty bag whose template carries no family
/// is read off its class and subclass instead, which is how the era's quivers, ammo pouches and
/// profession bags are told apart.
pub(super) fn family_mask(v: &ItemTemplateView) -> u32 {
    if v.bag_family != 0 {
        return 1 << (v.bag_family - 1).min(31);
    }
    // `ItemBagFamily.dbc`: 1 arrows, 2 bullets, 3 soul shards, 6 herbs, 7 enchanting supplies,
    // 8 engineering supplies.
    let family = match (v.class, v.subclass) {
        (CLASS_QUIVER, 2) => 1,
        (CLASS_QUIVER, 3) => 2,
        (CLASS_CONTAINER, 1) => 3,
        (CLASS_CONTAINER, 2) => 6,
        (CLASS_CONTAINER, 3) => 7,
        (CLASS_CONTAINER, 4) => 8,
        _ => return 0,
    };
    1 << (family - 1)
}

/// The item's on-use spell id, 0 when it has none.
fn use_spell(v: &ItemTemplateView) -> u32 {
    v.item_spells
        .iter()
        .find(|s| s.trigger == TRIGGER_USE && s.spell_id != 0)
        .map(|s| s.spell_id)
        .or_else(|| {
            // A view built without the raw blocks still names its "Use:" line's spell.
            v.spell_triggers
                .iter()
                .find(|&&(trigger, spell, _)| trigger == TRIGGER_USE && spell != 0)
                .map(|&(_, spell, _)| spell)
        })
        .unwrap_or(0)
}

/// A template spell block that names the spell the item teaches rather than one it casts.
const TRIGGER_LEARN: u32 = 6;
/// `Spell.dbc` effect ids: "create item" and "learn spell".
const EFFECT_CREATE_ITEM: i64 = 24;
const EFFECT_LEARN_SPELL: i64 = 36;

/// One per-effect column of a spell's `Spell.dbc` row; empty with no host or no such row.
fn spell_effect_column(model: &Model, spell: u32, field: &str) -> Vec<i64> {
    match model
        .spell_rec_field_probe
        .as_ref()
        .and_then(|probe| probe(spell, field))
    {
        Some(crate::script::RecValue::Ints(v)) => v,
        _ => Vec::new(),
    }
}

/// The items a recipe's taught spell creates. A recipe names its spell one of two ways: a
/// "taught" block carrying it outright, or a use spell whose learn effect points at it.
fn recipe_products(model: &Model, view: &ItemTemplateView) -> Vec<u32> {
    let mut taught: Vec<u32> = Vec::new();
    for s in view.item_spells.iter().filter(|s| s.spell_id != 0) {
        if s.trigger == TRIGGER_LEARN {
            taught.push(s.spell_id);
        } else if s.trigger == TRIGGER_USE {
            let effects = spell_effect_column(model, s.spell_id, "effect");
            let targets = spell_effect_column(model, s.spell_id, "effectTriggerSpell");
            for (effect, target) in effects.iter().zip(&targets) {
                if *effect == EFFECT_LEARN_SPELL {
                    taught.extend(u32::try_from(*target).ok().filter(|&id| id != 0));
                }
            }
        }
    }
    let mut made = Vec::new();
    for spell in taught {
        let effects = spell_effect_column(model, spell, "effect");
        let items = spell_effect_column(model, spell, "effectItemType");
        for (effect, item) in effects.iter().zip(&items) {
            if *effect == EFFECT_CREATE_ITEM {
                made.extend(u32::try_from(*item).ok().filter(|&id| id != 0));
            }
        }
    }
    made
}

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
    t.set("displayInfoID", v.display_info_id)?;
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
    t.set("containerSlots", v.container_slots)?;
    t.set("bagFamily", family_mask(v))?;
    t.set("buyPrice", v.buy_price)?;
    t.set("sellPrice", v.sell_price)?;
    t.set("itemLevel", v.item_level)?;
    t.set("requiredLevel", v.required_level)?;
    t.set("requiredSkill", v.required_skill)?;
    t.set("requiredSkillRank", v.required_skill_rank)?;
    t.set("requiredSpell", v.required_spell)?;
    t.set("requiredHonorRank", v.required_honor_rank)?;
    t.set("requiredCityRank", v.required_city_rank)?;
    t.set("requiredFaction", v.required_rep_faction)?;
    t.set("requiredFactionRank", v.required_rep_rank)?;
    t.set("allowableClass", v.allowable_class)?;
    t.set("allowableRace", v.allowable_race)?;
    t.set("armor", v.armor)?;
    t.set("block", v.block)?;
    t.set("maxDurability", v.max_durability)?;

    // Sparse: a stat the item does not carry has no key.
    let stats = lua.create_table()?;
    for &(kind, value) in &v.stats {
        if value != 0 {
            stats.set(kind, value)?;
        }
    }
    t.set("stats", stats)?;
    for (key, value) in [
        "resistanceHoly",
        "resistanceFire",
        "resistanceNature",
        "resistanceFrost",
        "resistanceShadow",
        "resistanceArcane",
    ]
    .into_iter()
    .zip(v.resistances)
    {
        t.set(key, value)?;
    }

    // The five damage slots, whole: an unused one reads 0 rather than being absent.
    let (min, max, kind) = (
        lua.create_table()?,
        lua.create_table()?,
        lua.create_table()?,
    );
    for i in 0..5 {
        let (lo, hi, school) = v.damages.get(i).copied().unwrap_or((0.0, 0.0, 0));
        min.set(i + 1, lo)?;
        max.set(i + 1, hi)?;
        kind.set(i + 1, school)?;
    }
    t.set("damageMin", min)?;
    t.set("damageMax", max)?;
    t.set("damageType", kind)?;
    t.set("delay", v.delay_ms)?;
    t.set("ammoType", v.ammo_type)?;
    t.set("rangedModRange", v.ranged_mod_range)?;

    let spells = lua.create_table()?;
    for (i, s) in (1..).zip(v.item_spells.iter().filter(|s| s.spell_id != 0)) {
        let row = lua.create_table()?;
        row.set("id", s.spell_id)?;
        row.set("trigger", s.trigger)?;
        row.set("charges", s.charges)?;
        row.set("cooldown", s.cooldown_ms)?;
        row.set("category", s.category)?;
        row.set("categoryCooldown", s.category_cooldown_ms)?;
        spells.set(i, row)?;
    }
    t.set("spells", spells)?;
    let on_use = use_spell(v);
    if on_use != 0 {
        t.set("useSpellID", on_use)?;
    }

    t.set("lockID", v.lock_id)?;
    t.set("itemSet", v.item_set)?;
    t.set("pageText", v.page_text)?;
    t.set("pageMaterial", v.page_material)?;
    t.set("languageID", v.language_id)?;
    t.set("startQuest", v.start_quest)?;
    t.set("material", v.material)?;
    t.set("sheath", v.sheath)?;
    t.set("randomProperty", v.random_property)?;
    t.set("area", v.area)?;
    t.set("map", v.map)?;
    Ok(t)
}

/// How many of an item the player carries (worn and in the bags, the bank excluded): the stock
/// a spell's reagent cost is paid from.
pub(super) fn carried_count(model: &Model, item_id: u32) -> u32 {
    item_count(model, &Want::Id(item_id), false, false)
}

/// How many of what `want` names the player has: worn, the worn bags themselves, the backpack,
/// the bags' contents and the keyring, plus the bank on request. The id counted is the first
/// match's, so a name counts one kind of item. Broken items are not counted.
///
/// `include_uses` answers total charges instead, for an unstackable item that has them; the bank
/// never adds to that.
fn item_count(model: &Model, want: &Want, include_bank: bool, include_uses: bool) -> u32 {
    let mut locs: Vec<ItemLoc> = (1..model.inventory_slots.len())
        .map(|slot| ItemLoc::Equipment { slot })
        .collect();
    for bag in CARRIED_BAGS.into_iter().chain([KEYRING]) {
        locs.extend(bag_locs(model, bag));
    }
    let carried = locs.len();
    if include_bank {
        for bag in BANK_BAGS {
            locs.extend(bag_locs(model, bag));
        }
    }
    let held: Vec<(bool, Inst)> = locs
        .iter()
        .enumerate()
        .filter_map(|(at, loc)| inst(model, loc).map(|i| (at < carried, i)))
        .collect();
    let Some(id) = (match want {
        Want::Id(id) => Some(*id),
        Want::Name(_) => held
            .iter()
            .find(|(_, i)| want.matches(model, i))
            .map(|(_, i)| i.item_id),
    }) else {
        return 0;
    };
    let mine = || held.iter().filter(|(_, i)| i.item_id == id && !i.broken());
    let charged = include_uses
        && model
            .item_templates
            .get(&id)
            .is_some_and(|t| t.stackable <= 1 && !matches!(t.charges, 0 | -1));
    if !charged {
        return mine().map(|(_, i)| i.count.max(1)).sum();
    }
    let per_item = model
        .item_templates
        .get(&id)
        .map_or(1, |t| t.charges.unsigned_abs());
    mine()
        .filter(|(is_carried, _)| *is_carried)
        .map(|(_, i)| match i.raw.spell_charges.unsigned_abs() {
            // An instance whose charge field was never written still has its template's pool.
            0 => per_item,
            left => left,
        })
        .sum()
}

/// One load request: a cached id is answered by event at once, an uncached one is asked for and
/// remembered, so the template's arrival answers it (`Model::item_template_landed`).
fn request_load(lua: &Lua, id: u32) {
    let mut model = lua.app_data_mut::<Model>().expect("model app_data");
    if model.item_templates.contains_key(&id) {
        model.pending_events.push((
            "ITEM_DATA_LOAD_RESULT".into(),
            vec![ScriptValue::Int(i64::from(id)), ScriptValue::Int(1)],
        ));
    } else {
        model.item_stat_asks.insert(id);
        model.item_load_waits.insert(id);
    }
}

fn vals(items: impl IntoIterator<Item = Value>) -> mlua::Result<MultiValue> {
    Ok(MultiValue::from_vec(items.into_iter().collect()))
}

fn str_value(lua: &Lua, s: &str) -> mlua::Result<Value> {
    lua.create_string(s)?.into_lua(lua)
}

fn opt_str(lua: &Lua, s: Option<&str>) -> mlua::Result<Value> {
    match s {
        Some(s) => str_value(lua, s),
        None => Ok(Value::Nil),
    }
}

/// Whether a queued bag-slot use would be something other than a use: the app's drain sells the
/// stack at an open merchant, moves it at an open bank, and repairs it under the repair cursor.
/// A by-name verb asks for a use and nothing else, so it queues nothing while one of those holds.
fn bag_use_is_not_a_use(model: &Model) -> bool {
    model.merchant.is_some() || model.bank.is_some() || model.repair_mode
}

pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;

    // ── existence and identity ──────────────────────────────────────────────────────────────────
    // `DoesItemExistByID`: whether the argument names an item id at all. It says nothing about
    // the cache or the server, so any positive id is true.
    t.set(
        "DoesItemExistByID",
        lua.create_function(|_, v: Value| Ok(item_ref(&v).is_some_and(|id| id != 0)))?,
    )?;
    t.set(
        "DoesItemExist",
        lua.create_function(|lua, v: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(id_at(&model, &v).is_some())
        })?,
    )?;
    t.set(
        "GetItemID",
        lua.create_function(|lua, v: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(id_at(&model, &v))
        })?,
    )?;

    // ── guids ───────────────────────────────────────────────────────────────────────────────────
    // `GetItemGUID(location)` → the instance's guid string, nil for an empty slot.
    t.set(
        "GetItemGUID",
        lua.create_function(|lua, v: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(item_loc(&model, &v)
                .and_then(|loc| inst(&model, &loc))
                .filter(|i| i.guid != 0)
                .map(|i| guid_string(i.guid)))
        })?,
    )?;
    // `GetItemLocation(guid)` → a fresh location table for where that item is carried, nil when
    // it is not worn or in the carried bags.
    t.set(
        "GetItemLocation",
        lua.create_function(|lua, v: Value| {
            let found = {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                match &v {
                    Value::String(s) => s
                        .to_str()
                        .ok()
                        .and_then(|s| parse_guid(&s))
                        .and_then(|guid| locate_guid(&model, guid)),
                    _ => None,
                }
            };
            let Some(loc) = found else {
                return Ok(Value::Nil);
            };
            let out = lua.create_table()?;
            match loc {
                ItemLoc::Equipment { slot } => out.set("equipmentSlotIndex", slot)?,
                ItemLoc::Bag { bag, slot } => {
                    out.set("bagID", bag)?;
                    out.set("slotIndex", slot)?;
                }
            }
            Ok(Value::Table(out))
        })?,
    )?;
    t.set(
        "IsItemGUIDInInventory",
        lua.create_function(|lua, v: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(match &v {
                Value::String(s) => s
                    .to_str()
                    .ok()
                    .and_then(|s| parse_guid(&s))
                    .is_some_and(|guid| locate_guid(&model, guid).is_some()),
                _ => false,
            })
        })?,
    )?;

    // ── the kitchen-sink readers ────────────────────────────────────────────────────────────────
    // Both read the cache only: an uncached item is nil and stays unasked.
    t.set(
        "GetItemDataByID",
        lua.create_function(|lua, v: Value| {
            let Some(id) = item_ref(&v) else {
                return Ok(Value::Nil);
            };
            match cached(lua, id) {
                Some(view) => Ok(Value::Table(item_data_table(lua, id, &view)?)),
                None => Ok(Value::Nil),
            }
        })?,
    )?;
    t.set(
        "GetItemData",
        lua.create_function(|lua, v: Value| {
            let id = {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                id_at(&model, &v)
            };
            match id.and_then(|id| cached(lua, id).map(|view| (id, view))) {
                Some((id, view)) => Ok(Value::Table(item_data_table(lua, id, &view)?)),
                None => Ok(Value::Nil),
            }
        })?,
    )?;

    // `GetItemInfoInstant(item)` → always seven values: `itemID, type, subType, equipLoc, icon,
    // classID, subClassID`. The id is the argument's own; the other six are nil until the
    // template is cached, and reading them asks for nothing.
    t.set(
        "GetItemInfoInstant",
        lua.create_function(|lua, v: Value| {
            let id = item_ref(&v).filter(|id| *id != 0);
            let view = id.and_then(|id| cached(lua, id));
            let mut out = vec![id.map_or(Value::Nil, |id| Value::Integer(i64::from(id)))];
            match view {
                Some(view) => out.extend([
                    str_value(lua, view.item_type.as_deref().unwrap_or(""))?,
                    str_value(lua, view.item_sub_type.as_deref().unwrap_or(""))?,
                    str_value(lua, equip_loc_token(view.inventory_type))?,
                    opt_str(lua, view.icon.as_deref())?,
                    Value::Integer(i64::from(view.class)),
                    Value::Integer(i64::from(view.subclass)),
                ]),
                None => out.extend(std::iter::repeat_n(Value::Nil, 6)),
            }
            vals(out)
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
                    Ok($body)
                })?,
            )?;
        };
    }
    by_id!("GetItemNameByID", |v| Some(v.name.clone()));
    by_id!("GetItemQualityByID", |v| Some(v.quality));
    by_id!("GetItemMaxStackSizeByID", |v| Some(v.stackable));
    by_id!("GetItemSellPriceByID", |v| Some(v.sell_price));
    // An item in no set answers nil, not set 0.
    by_id!("GetItemSetIDByID", |v| (v.item_set != 0)
        .then_some(v.item_set));
    by_id!("GetItemInventoryTypeByID", |v| Some(v.inventory_type));
    by_id!("GetItemIconByID", |v| v.icon.clone());
    // `GetItemFamily(item)` → the `BagFamily` mask: 0 for a general item or bag.
    by_id!("GetItemFamily", |v| Some(family_mask(&v)));

    // The location-keyed siblings: resolve the slot, then read the same cache.
    macro_rules! by_loc {
        ($name:literal, |$view:ident| $body:expr) => {
            t.set(
                $name,
                lua.create_function(|lua, v: Value| {
                    let id = {
                        let model = lua.app_data_ref::<Model>().expect("model app_data");
                        id_at(&model, &v)
                    };
                    let Some(id) = id else { return Ok(None) };
                    let Some($view) = template(lua, id) else {
                        return Ok(None);
                    };
                    Ok($body)
                })?,
            )?;
        };
    }
    by_loc!("GetItemName", |v| Some(v.name.clone()));
    by_loc!("GetItemQuality", |v| Some(v.quality));
    by_loc!("GetItemMaxStackSize", |v| Some(v.stackable));
    by_loc!("GetItemSellPrice", |v| Some(v.sell_price));
    by_loc!("GetItemSetID", |v| (v.item_set != 0).then_some(v.item_set));
    by_loc!("GetItemInventoryType", |v| Some(v.inventory_type));
    by_loc!("GetItemIcon", |v| v.icon.clone());
    // `GetCurrentItemLevel(location)`: the template's item level; there is no per-instance
    // scaling, so "current" and "base" are one number.
    by_loc!("GetCurrentItemLevel", |v| Some(v.item_level));

    // `GetItemUniqueness(location)` → `(limitCategory, limitMax)`: the category is always 0 (the
    // era has none), the limit 0 for unlimited, 1 for "Unique", N for "Unique (N)". Nothing for
    // an empty slot or an uncached template.
    t.set(
        "GetItemUniqueness",
        lua.create_function(|lua, v: Value| {
            let id = {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                id_at(&model, &v)
            };
            match id.and_then(|id| cached(lua, id)) {
                Some(view) => vals([Value::Integer(0), Value::Integer(i64::from(view.max_count))]),
                None => Ok(MultiValue::new()),
            }
        })?,
    )?;
    // `GetItemUniquenessByID(item)` → `(isUnique, limitCategoryName, limitCategoryCount,
    // limitCategoryID)`: a boolean, nil, the limit when unique, nil. Nothing while uncached, and
    // that miss asks for the template.
    //
    // The first value is a boolean. pfUI's `modules/itemcount.lua:16` compares it `== 1`, which
    // is false for `true`; that guard does not fire against the DLL either.
    t.set(
        "GetItemUniquenessByID",
        lua.create_function(|lua, v: Value| {
            let Some(view) = item_ref(&v).and_then(|id| template(lua, id)) else {
                return Ok(MultiValue::new());
            };
            let unique = view.max_count > 0;
            vals([
                Value::Boolean(unique),
                Value::Nil,
                if unique {
                    Value::Integer(i64::from(view.max_count))
                } else {
                    Value::Nil
                },
                Value::Nil,
            ])
        })?,
    )?;

    // `GetItemLink(location)`: the instance's own link, the string `GetContainerItemLink` /
    // `GetInventoryItemLink` answer for that slot — enchant and random suffix included.
    t.set(
        "GetItemLink",
        lua.create_function(|lua, v: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(i) = item_loc(&model, &v).and_then(|loc| inst(&model, &loc)) else {
                return Ok(None);
            };
            Ok(i.link.map(str::to_string).or_else(|| {
                model
                    .item_templates
                    .get(&i.item_id)
                    .map(|t| item_link(i.item_id, &t.name, t.quality))
            }))
        })?,
    )?;

    // `GetStackCount(location)`: the live stack in that slot, 0 for an empty one.
    t.set(
        "GetStackCount",
        lua.create_function(|lua, v: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(item_loc(&model, &v)
                .and_then(|loc| inst(&model, &loc))
                .map_or(0, |i| i.count.max(1)))
        })?,
    )?;

    t.set(
        "GetItemCount",
        lua.create_function(
            |lua, (v, bank, uses): (Value, Option<bool>, Option<bool>)| {
                let Some(want) = Want::parse(&v) else {
                    return Ok(0u32);
                };
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                Ok(item_count(
                    &model,
                    &want,
                    bank.unwrap_or(false),
                    uses.unwrap_or(false),
                ))
            },
        )?,
    )?;

    // ── predicates ──────────────────────────────────────────────────────────────────────────────
    // `IsUsableItem(item)` → `(usable, noMana)`: "can I click this now", not "can I equip it".
    // Carried (worn or in the carried bags) and cached, or `false, false`. An item with no
    // on-use spell is then usable; one with a spell takes that spell's own usable verdict when
    // the feed holds one, and reads usable when it does not.
    t.set(
        "IsUsableItem",
        lua.create_function(|lua, v: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let verdict = (|| {
                let id = item_ref(&v).filter(|id| *id != 0)?;
                let view = model.item_templates.get(&id)?;
                let want = Want::Id(id);
                let worn = (0..model.inventory_slots.len())
                    .map(|slot| ItemLoc::Equipment { slot })
                    .any(|loc| inst(&model, &loc).is_some_and(|i| want.matches(&model, &i)));
                if !worn && find_in_bags(&model, &want).is_none() {
                    return None;
                }
                Some(match model.spell_usable.get(&use_spell(view)) {
                    Some(u) => (u.usable, u.out_of_power),
                    None => (true, false),
                })
            })();
            Ok(verdict.unwrap_or((false, false)))
        })?,
    )?;
    // `IsConsumableItem(item)`: used up by use. Ammo and thrown weapons, and anything whose
    // on-use spell has a charge pool that destroys the item when it empties. The item class is
    // not consulted. Reads the cache only.
    t.set(
        "IsConsumableItem",
        lua.create_function(|lua, v: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(view) = item_info_ref(&model, &v).and_then(|id| model.item_templates.get(&id))
            else {
                return Ok(false);
            };
            Ok(view.class == CLASS_PROJECTILE
                || view.inventory_type == INVTYPE_THROWN
                || view
                    .item_spells
                    .iter()
                    .any(|s| s.trigger == TRIGGER_USE && s.spell_id != 0 && s.charges < -1)
                || (view.item_spells.is_empty() && view.charges < -1))
        })?,
    )?;
    t.set(
        "IsEquippableItem",
        lua.create_function(|lua, v: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            // Anything with an inventory type has somewhere to go; 0 is "not equippable".
            Ok(item_info_ref(&model, &v)
                .and_then(|id| model.item_templates.get(&id))
                .is_some_and(|view| view.inventory_type != 0))
        })?,
    )?;
    // `IsItemOpenable(location)` → `(isOpenable, canOpen)`: a container-like item, and whether
    // it opens right now (a lockbox still locked is openable but cannot be opened). Both nil for
    // an empty slot or an uncached template.
    t.set(
        "IsItemOpenable",
        lua.create_function(|lua, v: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let answer = item_loc(&model, &v)
                .and_then(|loc| inst(&model, &loc))
                .and_then(|i| {
                    let view = model.item_templates.get(&i.item_id)?;
                    Some(openable(view.flags, view.lock_id, i.flags))
                });
            Ok(match answer {
                Some((is, can)) => (Some(is), Some(can)),
                None => (None, None),
            })
        })?,
    )?;
    // `IsEquippedItem(item)`: worn in one of the 19 doll slots, by id or by decorated name.
    t.set(
        "IsEquippedItem",
        lua.create_function(|lua, v: Value| {
            let Some(want) = Want::parse(&v) else {
                return Ok(false);
            };
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(
                (INVSLOT_FIRST_EQUIPPED as usize..=INVSLOT_LAST_EQUIPPED as usize)
                    .map(|slot| ItemLoc::Equipment { slot })
                    .any(|loc| inst(&model, &loc).is_some_and(|i| want.matches(&model, &i))),
            )
        })?,
    )?;
    t.set(
        "IsBound",
        lua.create_function(|lua, v: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(item_loc(&model, &v)
                .and_then(|loc| inst(&model, &loc))
                .is_some_and(|i| i.bound))
        })?,
    )?;
    // `IsLocked(location)`: the slot is mid-transaction — on the cursor, or part of a move the
    // server has not answered. Read-only; see this module's header on the writers.
    t.set(
        "IsLocked",
        lua.create_function(|lua, v: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(item_loc(&model, &v)
                .and_then(|loc| inst(&model, &loc))
                .is_some_and(|i| i.locked))
        })?,
    )?;
    // `IsItemDataCached*`: whether the template answer has landed, which is exactly what every
    // getter above gates on. It records no ask — a caller polling "is it here yet?" should not
    // itself trigger the query.
    for name in ["IsItemDataCachedByID", "IsItemDataCached"] {
        let by_location = name == "IsItemDataCached";
        t.set(
            name,
            lua.create_function(move |lua, v: Value| {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                let id = if by_location {
                    id_at(&model, &v)
                } else {
                    item_ref(&v)
                };
                Ok(id.is_some_and(|id| model.item_templates.contains_key(&id)))
            })?,
        )?;
    }

    // ── spell, enchant and slot-name lookups ────────────────────────────────────────────────────
    // `GetItemSpell(item)` → `(spellName, spellID)` of the on-use spell, nothing for an item
    // without one. The name is the spell's own (the host's `Spell.dbc` probe); a VM with no
    // host answers the tooltip's "Use:" text for it.
    t.set(
        "GetItemSpell",
        lua.create_function(|lua, v: Value| {
            let Some(view) = item_ref(&v).and_then(|id| template(lua, id)) else {
                return Ok(MultiValue::new());
            };
            let spell = use_spell(&view);
            if spell == 0 {
                return Ok(MultiValue::new());
            }
            let name = {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                model
                    .spell_probe
                    .as_ref()
                    .and_then(|p| p(spell))
                    .map(|row| row.name)
            }
            .or_else(|| {
                view.spell_triggers
                    .iter()
                    .find(|(_, id, _)| *id == spell)
                    .map(|(_, _, text)| text.clone())
            })
            .unwrap_or_default();
            vals([str_value(lua, &name)?, Value::Integer(i64::from(spell))])
        })?,
    )?;

    // `GetItemTempEnchantInfo(location)` → always four values: `hasEnchant, expirationMs,
    // charges, enchantID`; `false, 0, 0, 0` for an item with no temporary enchant or an empty
    // slot. The temporary enchant is the instance's second enchantment slot.
    t.set(
        "GetItemTempEnchantInfo",
        lua.create_function(|lua, v: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let found = item_loc(&model, &v)
                .and_then(|loc| inst(&model, &loc))
                .map(|i| i.raw)
                .filter(|raw| raw.enchant_ids[1] > 0);
            Ok(match found {
                Some(raw) => (
                    true,
                    raw.temp_enchant_remaining_ms.unwrap_or(0),
                    raw.temp_enchant_charges,
                    i64::from(raw.enchant_ids[1]),
                ),
                None => (false, 0, 0, 0),
            })
        })?,
    )?;

    // `GetItemInventorySlotKey(inventoryType)` / `GetItemInventorySlotInfo(inventoryType)`: an
    // `Enum.InventoryType` value (1..=28) to its `INVTYPE_*` key, and to the localized string
    // FrameXML keeps under that key. Nil for 0, an out-of-range value, and — for the info form —
    // a key `GlobalStrings` has no entry for.
    t.set(
        "GetItemInventorySlotKey",
        lua.create_function(|_, v: Value| Ok(inventory_type_key(&v)))?,
    )?;
    t.set(
        "GetItemInventorySlotInfo",
        lua.create_function(|lua, v: Value| {
            let Some(key) = inventory_type_key(&v) else {
                return Ok(None);
            };
            Ok(lua.globals().get::<Option<String>>(key).ok().flatten())
        })?,
    )?;

    // `C_Item.GetItemInfo(itemInfo)` → eighteen values, modern WoW's run: name, link, quality,
    // itemLevel, minLevel, type, subType, stackCount, equipLoc, texture, sellPrice, classID,
    // subclassID, bindType, expansionID (0), setID (nil for none), isCraftingReagent (false),
    // description (`""` for none). Nothing while the template is uncached, and that miss asks
    // for it — the same ask the stock global records, into the same cache.
    //
    // The link is the coloured, bracketed basic link, where the stock 1.12 global answers the
    // bare `item:` string; position 7 is the subType string here and the stack count there
    // (pfUI's `modules/bags.lua:457` reads the modern position).
    t.set(
        "GetItemInfo",
        lua.create_function(|lua, v: Value| {
            let Some((id, view)) = item_ref(&v).and_then(|id| Some((id, template(lua, id)?)))
            else {
                return Ok(MultiValue::new());
            };
            let int = |n: u32| Value::Integer(i64::from(n));
            vals([
                str_value(lua, &view.name)?,
                str_value(lua, &item_link(id, &view.name, view.quality))?,
                int(view.quality),
                int(view.item_level),
                int(view.required_level),
                str_value(lua, view.item_type.as_deref().unwrap_or(""))?,
                str_value(lua, view.item_sub_type.as_deref().unwrap_or(""))?,
                int(view.stackable),
                str_value(lua, equip_loc_token(view.inventory_type))?,
                opt_str(lua, view.icon.as_deref())?,
                int(view.sell_price),
                int(view.class),
                int(view.subclass),
                int(view.bonding),
                Value::Integer(0),
                if view.item_set != 0 {
                    int(view.item_set)
                } else {
                    Value::Nil
                },
                Value::Boolean(false),
                str_value(lua, &view.description)?,
            ])
        })?,
    )?;

    // ── actions, over the stock queues ──────────────────────────────────────────────────────────
    // `UseItemByName(item [, unit])`: find the item — a reference searches the carried bags, a
    // location names one slot — and queue exactly what a right-click on that bag slot queues.
    // Returns nothing. `unit` is accepted and not forwarded: the stock use path has no target
    // argument, and a use that needs one raises the targeting cursor as a click would. A worn
    // item is not reachable this way (the stock path for it is `UseInventoryItem`).
    t.set(
        "UseItemByName",
        lua.create_function(|lua, (v, _unit): (Value, Value)| {
            let found = {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                carried_target(&model, &v)
            };
            if let Some(ItemLoc::Bag { bag, slot }) = found {
                let mut model = lua.app_data_mut::<Model>().expect("model app_data");
                if !bag_use_is_not_a_use(&model) {
                    model.container_uses.push((bag, slot));
                }
            }
            Ok(())
        })?,
    )?;
    // `EquipItemByName(item [, dstSlot])`. Returns nothing.
    //
    // Without `dstSlot` the item is used from its bag slot, which for an equippable item is the
    // stock auto-equip. With one (1..=19) it is the paper doll's own move: the
    // `(bag, slot) -> (EQUIPMENT_BAG, dstSlot)` entry a drag onto that doll slot queues, so a
    // worn-slot location can be moved to another slot (ring to ring, main hand to off hand). A
    // worn-slot location with no `dstSlot` has nowhere to go and does nothing.
    t.set(
        "EquipItemByName",
        lua.create_function(|lua, (v, dst): (Value, Value)| {
            let dst = match inventory_slot_arg(&dst) {
                Some(slot)
                    if (INVSLOT_FIRST_EQUIPPED as usize..=INVSLOT_LAST_EQUIPPED as usize)
                        .contains(&slot) =>
                {
                    Some(slot as u32)
                }
                Some(_) => return Ok(()),
                None => None,
            };
            let found = {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                carried_target(&model, &v)
            };
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            match (found, dst) {
                (Some(ItemLoc::Bag { bag, slot }), None) => {
                    if !bag_use_is_not_a_use(&model) {
                        model.container_uses.push((bag, slot));
                    }
                }
                (Some(ItemLoc::Bag { bag, slot }), Some(dst_slot)) => {
                    model.container_moves.push(ContainerMove {
                        src_bag: bag,
                        src_slot: slot,
                        dst_bag: EQUIPMENT_BAG,
                        dst_slot,
                        count: None,
                    });
                }
                (Some(ItemLoc::Equipment { slot }), Some(dst_slot)) if slot as u32 != dst_slot => {
                    model.container_moves.push(ContainerMove {
                        src_bag: EQUIPMENT_BAG,
                        src_slot: slot as u32,
                        dst_bag: EQUIPMENT_BAG,
                        dst_slot,
                        count: None,
                    });
                }
                _ => {}
            }
            Ok(())
        })?,
    )?;

    // `RequestLoadItemDataByID(item)` → true for an argument that names an item id, false for
    // one that does not. `RequestLoadItemData(itemLocation)` is the same request for the item in
    // a slot: false for an empty one, a usage error for an argument that is no location at all.
    //
    // Either way `ITEM_DATA_LOAD_RESULT(itemID, 1)` answers: at once for a cached id, and from
    // `Model::item_template_landed` for one that had to be asked for.
    t.set(
        "RequestLoadItemDataByID",
        lua.create_function(|lua, v: Value| {
            Ok(match item_ref(&v).filter(|id| *id != 0) {
                Some(id) => {
                    request_load(lua, id);
                    true
                }
                None => false,
            })
        })?,
    )?;
    t.set(
        "RequestLoadItemData",
        lua.create_function(|lua, v: Value| {
            let id = {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                let Some(loc) = item_loc(&model, &v) else {
                    // A guid string that parses but names nothing carried is an empty location,
                    // not a malformed one.
                    let guid_shaped = matches!(&v, Value::String(s)
                        if s.to_str().is_ok_and(|s| parse_guid(&s).is_some()));
                    if guid_shaped {
                        return Ok(false);
                    }
                    return Err(mlua::Error::runtime(
                        "Usage: C_Item.RequestLoadItemData(itemLocation)",
                    ));
                };
                inst(&model, &loc).map(|i| i.item_id)
            };
            Ok(match id {
                Some(id) => {
                    request_load(lua, id);
                    true
                }
                None => false,
            })
        })?,
    )?;

    // `GetItemIDForItemInfo(itemInfo)` → the id an id, an `item:N` string or a link spells; no
    // values for a name or anything else. Pure parsing: the cache is neither read nor warmed.
    t.set(
        "GetItemIDForItemInfo",
        lua.create_function(|_, v: Value| {
            Ok(match item_ref(&v).filter(|id| *id != 0) {
                Some(id) => MultiValue::from_vec(vec![Value::Integer(i64::from(id))]),
                None => MultiValue::new(),
            })
        })?,
    )?;

    // `GetDetailedItemLevelInfo(item)` → the item level alone (no preview flag, no base level:
    // nothing scales an item here, so the modern second and third values have nothing to say);
    // no values while the template is uncached, which also asks for it.
    t.set(
        "GetDetailedItemLevelInfo",
        lua.create_function(|lua, v: Value| {
            let id = {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                item_info_ref(&model, &v)
            };
            Ok(match id.and_then(|id| template(lua, id)) {
                Some(view) => {
                    MultiValue::from_vec(vec![Value::Integer(i64::from(view.item_level))])
                }
                None => MultiValue::new(),
            })
        })?,
    )?;

    // `GetItemSetInfo(setID)` -> the `ItemSet.dbc` row as a table, nil for a set id nothing
    // carries: `{ setID, name, requiredSkill, requiredSkillRank, items = {...}, bonuses = {...} }`.
    // Each bonus is readable both ways a caller spells it: by name (`spellID`, `threshold`) and
    // positionally as `{ spellID, threshold }` (`SuperCleveRoidMacros/ClassicAPI.lua:171-174`) —
    // spell-then-count where the DBC stores count-then-spell.
    //
    // Through a host probe, like `C_Spell`'s: `ItemSet.dbc` is the app's catalog
    // (`ui_items::ItemSets`, which the item tooltip's set block already reads), and four hundred
    // rows of seventeen item columns is not a table to push across the seam for a verb nothing
    // calls at boot.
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
                pair.set("spellID", spell)?;
                pair.set("threshold", threshold)?;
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

/// An `Enum.InventoryType` argument's `INVTYPE_*` key; `None` for a non-number, 0, and anything
/// past the table.
fn inventory_type_key(v: &Value) -> Option<&'static str> {
    let ty = u32::try_from(inventory_slot_arg(v)?).ok()?;
    Some(equip_loc_token(ty)).filter(|key| !key.is_empty())
}

/// The slot a by-name action acts on: a location names its own slot (when something is in it),
/// a reference the first carried bag slot holding a match.
fn carried_target(model: &Model, v: &Value) -> Option<ItemLoc> {
    if let Some(loc) = item_loc(model, v) {
        return inst(model, &loc).map(|_| loc);
    }
    find_in_bags(model, &Want::parse(v)?)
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
        // `GetItemIcon(itemID)`, the bare spelling of `C_Item.GetItemIconByID`: one body.
        let icon: Value = c_item.get("GetItemIconByID")?;
        g.set("GetItemIcon", icon)?;
    }

    // `IsHelpfulItem(item)` / `IsHarmfulItem(item)` → 1/nil: whether the item's use spell aims
    // at a friend or at an enemy, by the rule `IsHelpfulSpell` / `IsHarmfulSpell` apply to that
    // spell. nil from both for an item with no use effect and for one the cache does not hold;
    // neither asks for a load.
    type Aim = fn(&Model, u32) -> bool;
    for (name, aim) in [
        ("IsHarmfulItem", super::spell_ext::harmful as Aim),
        ("IsHelpfulItem", super::spell_ext::helpful as Aim),
    ] {
        g.set(
            name,
            lua.create_function(move |lua, v: Value| {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                let spell = item_info_ref(&model, &v)
                    .and_then(|id| model.item_templates.get(&id))
                    .map_or(0, use_spell);
                Ok((spell != 0 && aim(&model, spell)).then_some(1))
            })?,
        )?;
    }

    // `IsDressableItem(item)` → 1/nil: the dressing room can show it. An item that goes in an
    // equipment slot, or a recipe whose taught spell makes one. Reads the cache only, for the
    // recipe's product as well.
    g.set(
        "IsDressableItem",
        lua.create_function(|lua, v: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(view) = item_info_ref(&model, &v).and_then(|id| model.item_templates.get(&id))
            else {
                return Ok(None);
            };
            let dressable = view.inventory_type != 0
                || recipe_products(&model, view).iter().any(|made| {
                    model
                        .item_templates
                        .get(made)
                        .is_some_and(|m| m.inventory_type != 0)
                });
            Ok(dressable.then_some(1))
        })?,
    )?;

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

#[cfg(test)]
mod tests {
    use crate::script::{
        ContainerSlot, ContainerState, InvSlotView, ItemSpellView, ItemTemplateView, UiScript,
    };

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

    #[test]
    fn item_count_sums_bags_and_worn_and_reads_charges_only_when_asked() {
        let mut s = with_sword_in_backpack();
        assert_eq!(s.eval::<i64>("return C_Item.GetItemCount(25)").unwrap(), 1);

        // A second stack of 3 in another bag.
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
        assert_eq!(
            s.eval::<i64>("return C_Item.GetItemCount(25, false, true)")
                .unwrap(),
            4,
            "an item with no charges counts the same either way"
        );
        assert_eq!(
            s.eval::<(i64, i64, i64)>(
                r#"return C_Item.GetItemCount("worn SHORTSWORD"),
                          C_Item.GetItemCount("item:25:0:0:0"),
                          C_Item.GetItemCount("Nothing I Own")"#
            )
            .unwrap(),
            (4, 4, 0),
            "a carried item's name, any case; a link; and a name nothing carried has"
        );
        assert_eq!(
            s.eval::<(i64, i64)>("return C_Item.GetItemCount(nil), C_Item.GetItemCount({})")
                .unwrap(),
            (0, 0)
        );

        // A charged, unstackable template: includeUses is the charges left, summed.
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
            10,
            "two instances of five charges each"
        );
    }

    #[test]
    fn item_count_walks_the_keyring_and_the_bank_and_skips_broken_items() {
        let mut s = with_sword_in_backpack();
        let one = |durability| {
            let mut slots = std::collections::HashMap::new();
            slots.insert(
                1,
                ContainerSlot {
                    item_id: SWORD,
                    count: 1,
                    durability,
                    ..Default::default()
                },
            );
            Some(ContainerState {
                name: None,
                num_slots: 4,
                slots,
            })
        };
        s.set_container(-2, one(None));
        s.set_container(5, one(None));
        s.set_container(2, one(Some((0, 20))));
        assert_eq!(
            s.eval::<(i64, i64)>("return C_Item.GetItemCount(25), C_Item.GetItemCount(25, true)")
                .unwrap(),
            (2, 3),
            "backpack + keyring; the bank bag only on request; the broken one never"
        );
    }

    #[test]
    fn inventory_slot_key_and_info_take_an_inventory_type() {
        let s = with_sword_in_backpack();
        assert_eq!(
            s.eval::<(String, String, String)>(
                "return C_Item.GetItemInventorySlotKey(1), C_Item.GetItemInventorySlotKey(16), \
                 C_Item.GetItemInventorySlotKey(28)"
            )
            .unwrap(),
            (
                "INVTYPE_HEAD".to_string(),
                "INVTYPE_CLOAK".to_string(),
                "INVTYPE_RELIC".to_string()
            ),
            "Enum.InventoryType values, not doll slots: 16 is the cloak"
        );
        assert_eq!(
            s.eval::<Vec<bool>>(
                r#"return { C_Item.GetItemInventorySlotKey(0) == nil,
                            C_Item.GetItemInventorySlotKey(29) == nil,
                            C_Item.GetItemInventorySlotKey("x") == nil,
                            C_Item.GetItemInventorySlotInfo(0) == nil }"#
            )
            .unwrap(),
            vec![true; 4]
        );
        // The info form is the localized global under that key.
        s.run(r#"INVTYPE_HEAD = "Head""#).unwrap();
        assert_eq!(
            s.eval::<String>("return C_Item.GetItemInventorySlotInfo(1)")
                .unwrap(),
            "Head"
        );
    }

    /// Position 7 is what addons lean on — pfUI reads a type string there (`modules/bags.lua:457`,
    /// tested at `:475`) where 1.12's own run has a stack count.
    #[test]
    fn c_item_get_item_info_answers_the_modern_eighteen() {
        let mut s = with_sword_in_backpack();
        let mut v = sword();
        v.item_level = 2;
        v.required_level = 1;
        v.bonding = 2;
        v.item_set = 41;
        v.description = "Sharp.".into();
        s.set_item_template(SWORD, v);
        assert_eq!(s.arity("C_Item.GetItemInfo(25)").unwrap(), 18);
        let (name, link, quality, ilvl, min) = s
            .eval::<(String, String, i64, i64, i64)>("return C_Item.GetItemInfo(25)")
            .unwrap();
        assert_eq!(
            (name.as_str(), quality, ilvl, min),
            ("Worn Shortsword", 1, 2, 1)
        );
        assert_eq!(link, "|cffffffff|Hitem:25:0:0:0|h[Worn Shortsword]|h|r");
        assert_eq!(
            s.eval::<(String, String, i64, String, String)>(
                "local _, _, _, _, _, ty, sub, n, loc, tex = C_Item.GetItemInfo(25) \
                 return ty, sub, n, loc, tex"
            )
            .unwrap(),
            (
                "Weapon".to_string(),
                "One-Handed Swords".to_string(),
                1,
                "INVTYPE_WEAPON".to_string(),
                "Interface\\Icons\\INV_Sword_04".to_string()
            )
        );
        assert_eq!(
            s.eval::<(i64, i64, i64, i64, i64, i64, bool, String)>(
                "local a = { C_Item.GetItemInfo(25) } \
                 return a[11], a[12], a[13], a[14], a[15], a[16], a[17], a[18]"
            )
            .unwrap(),
            (7, 2, 7, 2, 0, 41, false, "Sharp.".to_string()),
            "sellPrice, classID, subclassID, bindType, expansionID, setID, reagent, description"
        );
        // The chat link and the bare item string name the same item.
        assert_eq!(
            s.eval::<(String, String)>(
                r#"return (C_Item.GetItemInfo("item:25:0:0:0")),
                          (C_Item.GetItemInfo("|cffffffff|Hitem:25:0:0:0|h[Worn Shortsword]|h|r"))"#
            )
            .unwrap(),
            ("Worn Shortsword".to_string(), "Worn Shortsword".to_string())
        );

        // No set and no description: nil and the empty string, still eighteen values.
        s.set_item_template(SWORD, sword());
        assert_eq!(
            s.eval::<(bool, String, i64)>(
                "local a = { C_Item.GetItemInfo(25) } \
                 return a[16] == nil, a[18], select('#', C_Item.GetItemInfo(25))"
            )
            .unwrap(),
            (true, String::new(), 18)
        );

        // A reference nothing knows answers no values and asks for the template; a non-reference
        // answers no values rather than raising.
        assert_eq!(s.arity("C_Item.GetItemInfo(999999)").unwrap(), 0);
        assert!(s.take_item_stat_asks().contains(&999_999));
        assert_eq!(s.arity("C_Item.GetItemInfo({})").unwrap(), 0);
    }

    #[test]
    fn get_item_info_instant_is_seven_values_cached_or_not_and_never_asks() {
        let mut s = with_sword_in_backpack();
        assert_eq!(s.arity("C_Item.GetItemInfoInstant(25)").unwrap(), 7);
        assert_eq!(
            s.eval::<(i64, String, String, String, String, i64, i64)>(
                "return C_Item.GetItemInfoInstant(25)"
            )
            .unwrap(),
            (
                25,
                "Weapon".to_string(),
                "One-Handed Swords".to_string(),
                "INVTYPE_WEAPON".to_string(),
                "Interface\\Icons\\INV_Sword_04".to_string(),
                2,
                7
            )
        );
        assert_eq!(s.arity("C_Item.GetItemInfoInstant(4242)").unwrap(), 7);
        assert_eq!(
            s.eval::<(i64, bool, bool)>(
                "local id, ty, _, _, _, _, sub = C_Item.GetItemInfoInstant(4242) \
                 return id, ty == nil, sub == nil"
            )
            .unwrap(),
            (4242, true, true),
            "the id is the argument's own; the rest waits for the cache"
        );
        assert!(
            s.take_item_stat_asks().is_empty(),
            "an instant read starts no query"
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
    }

    /// The app's drain turns a queued bag-slot use into a sale at an open merchant; a by-name
    /// use must never be what sells an item.
    #[test]
    fn use_and_equip_by_name_queue_nothing_while_a_merchant_is_open() {
        let mut s = with_sword_in_backpack();
        s.set_merchant(Some(crate::script::merchant::MerchantState::default()));
        s.run(r#"C_Item.UseItemByName("worn shortsword") C_Item.EquipItemByName(25)"#)
            .unwrap();
        assert!(s.take_container_uses().is_empty());
        s.set_merchant(None);
        s.run(r#"C_Item.UseItemByName("worn shortsword")"#).unwrap();
        assert_eq!(s.take_container_uses(), vec![(0, 1)]);
    }

    #[test]
    fn use_and_equip_by_name_queue_the_stock_container_use_and_return_nothing() {
        let mut s = with_sword_in_backpack();
        assert_eq!(
            s.arity(r#"C_Item.UseItemByName("worn shortsword")"#)
                .unwrap(),
            0
        );
        assert_eq!(s.take_container_uses(), vec![(0, 1)]);

        assert_eq!(s.arity("C_Item.EquipItemByName(25)").unwrap(), 0);
        assert_eq!(s.take_container_uses(), vec![(0, 1)], "by id too");

        s.run("C_Item.UseItemByName({bagID = 0, slotIndex = 1})")
            .unwrap();
        assert_eq!(s.take_container_uses(), vec![(0, 1)], "and by location");

        for arg in [
            "\"Nothing I Own\"",
            "nil",
            "\"\"",
            "{bagID = 0, slotIndex = 9}",
        ] {
            assert_eq!(s.arity(&format!("C_Item.UseItemByName({arg})")).unwrap(), 0);
            assert_eq!(
                s.arity(&format!("C_Item.EquipItemByName({arg})")).unwrap(),
                0
            );
        }
        assert!(s.take_container_uses().is_empty(), "nothing to act on");
    }

    #[test]
    fn equip_with_a_destination_slot_is_the_paper_dolls_own_move() {
        let mut s = with_sword_in_backpack();
        s.run("C_Item.EquipItemByName(25, 17)").unwrap();
        assert!(s.take_container_uses().is_empty());
        let moves = s.take_container_moves();
        assert_eq!(moves.len(), 1);
        assert_eq!(
            (
                moves[0].src_bag,
                moves[0].src_slot,
                moves[0].dst_bag,
                moves[0].dst_slot,
                moves[0].count
            ),
            (0, 1, crate::script::EQUIPMENT_BAG, 17, None)
        );

        // A worn item moves between doll slots only when told where to.
        let mut worn: [Option<InvSlotView>; 24] = Default::default();
        worn[16] = Some(InvSlotView {
            item_id: SWORD,
            count: 1,
            ..Default::default()
        });
        s.set_inventory_slots(worn);
        s.run("C_Item.EquipItemByName({equipmentSlotIndex = 16})")
            .unwrap();
        assert!(s.take_container_moves().is_empty());
        s.run("C_Item.EquipItemByName({equipmentSlotIndex = 16}, 17)")
            .unwrap();
        let moves = s.take_container_moves();
        assert_eq!(
            (moves[0].src_bag, moves[0].src_slot, moves[0].dst_slot),
            (crate::script::EQUIPMENT_BAG, 16, 17)
        );
        // A slot outside the doll is refused whole.
        s.run("C_Item.EquipItemByName(25, 20)").unwrap();
        assert!(s.take_container_moves().is_empty() && s.take_container_uses().is_empty());
    }

    #[test]
    fn uniqueness_has_two_shapes_and_both_answer_nothing_uncached() {
        let mut s = with_sword_in_backpack();
        let mut three = sword();
        three.max_count = 3;
        s.set_item_template(2, three);

        assert_eq!(
            s.eval::<(bool, bool, i64, bool)>(
                "local a, b, c, d = C_Item.GetItemUniquenessByID(2) return a, b == nil, c, d == nil"
            )
            .unwrap(),
            (true, true, 3, true)
        );
        assert_eq!(s.arity("C_Item.GetItemUniquenessByID(2)").unwrap(), 4);
        assert_eq!(
            s.eval::<(bool, bool)>(
                "local a, _, c = C_Item.GetItemUniquenessByID(25) return a, c == nil"
            )
            .unwrap(),
            (false, true),
            "no limit: not unique, and no count"
        );
        assert_eq!(s.arity("C_Item.GetItemUniquenessByID(31337)").unwrap(), 0);
        assert!(s.take_item_stat_asks().contains(&31337));

        assert_eq!(
            s.eval::<(i64, i64)>("return C_Item.GetItemUniqueness({bagID = 0, slotIndex = 1})")
                .unwrap(),
            (0, 0),
            "the category is always 0; the limit is the template's"
        );
        assert_eq!(
            s.arity("C_Item.GetItemUniqueness({bagID = 0, slotIndex = 2})")
                .unwrap(),
            0
        );
    }

    #[test]
    fn a_guid_names_an_item_wherever_it_is_carried() {
        let mut s = UiScript::new().unwrap();
        s.set_item_template(SWORD, sword());
        let mut slots = std::collections::HashMap::new();
        slots.insert(
            3,
            ContainerSlot {
                item_id: SWORD,
                count: 1,
                guid: 0x4000_0000_0000_00AB,
                link: Some("|cffffffff|Hitem:25:0:77:0|h[Worn Shortsword of the Owl]|h|r".into()),
                locked: true,
                ..Default::default()
            },
        );
        s.set_container(
            2,
            Some(ContainerState {
                name: Some("Bag".into()),
                num_slots: 8,
                slots,
            }),
        );
        let mut worn: [Option<InvSlotView>; 24] = Default::default();
        worn[16] = Some(InvSlotView {
            item_id: SWORD,
            count: 1,
            guid: 0x4000_0000_0000_00CD,
            ..Default::default()
        });
        s.set_inventory_slots(worn);

        assert_eq!(
            s.eval::<(String, String)>(
                "return C_Item.GetItemGUID({bagID = 2, slotIndex = 3}), \
                        C_Item.GetItemGUID({equipmentSlotIndex = 16})"
            )
            .unwrap(),
            (
                "0x40000000000000AB".to_string(),
                "0x40000000000000CD".to_string()
            )
        );
        assert!(s
            .eval::<bool>("return C_Item.GetItemGUID({bagID = 2, slotIndex = 4}) == nil")
            .unwrap());
        assert_eq!(
            s.eval::<(i64, i64, i64)>(
                r#"local a = C_Item.GetItemLocation("0x40000000000000AB")
                   local b = C_Item.GetItemLocation("0x40000000000000CD")
                   return a.bagID, a.slotIndex, b.equipmentSlotIndex"#
            )
            .unwrap(),
            (2, 3, 16)
        );
        assert_eq!(
            s.eval::<Vec<bool>>(
                r#"return { C_Item.IsItemGUIDInInventory("0x40000000000000AB"),
                            C_Item.IsItemGUIDInInventory("0x40000000000000CD"),
                            C_Item.IsItemGUIDInInventory("0x0000000000000001"),
                            C_Item.IsItemGUIDInInventory("0x0000000000000000"),
                            C_Item.IsItemGUIDInInventory("nonsense"),
                            C_Item.IsItemGUIDInInventory(nil),
                            C_Item.GetItemLocation("0x0000000000000001") == nil }"#
            )
            .unwrap(),
            vec![true, true, false, false, false, false, true]
        );
        // The guid string is itself a location, and the readers take it.
        assert_eq!(
            s.eval::<(i64, String, bool, i64)>(
                r#"local g = "0x40000000000000AB"
                   return C_Item.GetItemID(g), C_Item.GetItemLink(g), C_Item.IsLocked(g),
                          C_Item.GetStackCount(g)"#
            )
            .unwrap(),
            (
                25,
                "|cffffffff|Hitem:25:0:77:0|h[Worn Shortsword of the Owl]|h|r".to_string(),
                true,
                1
            ),
            "the link is the instance's own, suffix included"
        );
        assert_eq!(
            s.eval::<(bool, bool)>(
                r#"return C_Item.IsEquippedItem("Worn Shortsword"),
                          C_Item.IsLocked({equipmentSlotIndex = 16})"#
            )
            .unwrap(),
            (true, false),
            "the worn copy carries the plain name"
        );
        assert_eq!(
            s.eval::<i64>(r#"return C_Item.GetItemCount("Worn Shortsword of the Owl")"#)
                .unwrap(),
            2,
            "a decorated name finds the item, and the count is for its id"
        );
    }

    #[test]
    fn empty_and_unknown_answers_have_their_documented_shapes() {
        let mut s = with_sword_in_backpack();
        assert_eq!(
            s.eval::<(i64, i64)>(
                "return C_Item.GetStackCount({bagID = 0, slotIndex = 9}), \
                        C_Item.GetStackCount({bagID = 0, slotIndex = 1})"
            )
            .unwrap(),
            (0, 1)
        );
        assert_eq!(
            s.eval::<Vec<bool>>(
                r#"return { C_Item.DoesItemExistByID(999999), C_Item.DoesItemExistByID("item:7"),
                            C_Item.DoesItemExistByID(0), C_Item.DoesItemExistByID("junk"),
                            C_Item.DoesItemExistByID(nil) }"#
            )
            .unwrap(),
            vec![true, true, false, false, false],
            "any positive id names an item, cached or not"
        );
        assert_eq!(
            s.eval::<(bool, bool, bool)>(
                "return C_Item.GetItemSetIDByID(25) == nil, \
                        C_Item.GetItemSetID({bagID = 0, slotIndex = 1}) == nil, \
                        C_Item.GetItemIconByID(25) ~= nil"
            )
            .unwrap(),
            (true, true, true),
            "an item in no set has no set id"
        );
        let mut bare = sword();
        bare.icon = None;
        bare.item_set = 9;
        s.set_item_template(SWORD, bare);
        assert_eq!(
            s.eval::<(bool, bool, i64)>(
                "return C_Item.GetItemIconByID(25) == nil, \
                        C_Item.GetItemIcon({bagID = 0, slotIndex = 1}) == nil, \
                        C_Item.GetItemSetIDByID(25)"
            )
            .unwrap(),
            (true, true, 9),
            "no icon is nil, never the empty string"
        );

        // RequestLoadItemDataByID: true for an id, false for junk; a cached id answers by event.
        s.run(
            r#"seen = {}
               local f = CreateFrame("Frame")
               f:RegisterEvent("ITEM_DATA_LOAD_RESULT")
               f:SetScript("OnEvent", function() table.insert(seen, arg1 .. ":" .. tostring(arg2)) end)"#,
        )
        .unwrap();
        assert_eq!(
            s.eval::<(bool, bool, bool, bool)>(
                r#"return C_Item.RequestLoadItemDataByID(25), C_Item.RequestLoadItemDataByID(4141),
                          C_Item.RequestLoadItemDataByID("junk"), C_Item.RequestLoadItemDataByID(nil)"#
            )
            .unwrap(),
            (true, true, false, false)
        );
        assert_eq!(s.take_item_stat_asks(), vec![4141]);
        s.tick(0.016);
        assert_eq!(
            s.eval::<String>("return table.concat(seen, ',')").unwrap(),
            "25:1"
        );
    }

    #[test]
    fn is_usable_item_is_a_pair_and_needs_the_item_carried() {
        let mut s = with_sword_in_backpack();
        s.set_item_template(77, sword());
        assert_eq!(
            s.eval::<(bool, bool)>("return C_Item.IsUsableItem(25)")
                .unwrap(),
            (true, false),
            "carried, and nothing says its spell cannot be cast"
        );
        assert_eq!(
            s.eval::<(bool, bool)>("return C_Item.IsUsableItem(77)")
                .unwrap(),
            (false, false),
            "cached but not carried"
        );
        assert_eq!(
            s.eval::<(bool, bool)>("return C_Item.IsUsableItem(4242)")
                .unwrap(),
            (false, false)
        );
        assert!(s.take_item_stat_asks().is_empty(), "and it loads nothing");
        s.set_spell_usable(
            [(
                1234,
                crate::script::SpellUsable {
                    usable: false,
                    out_of_power: true,
                    in_range: None,
                },
            )]
            .into_iter()
            .collect(),
        );
        assert_eq!(
            s.eval::<(bool, bool)>("return C_Item.IsUsableItem(25)")
                .unwrap(),
            (false, true),
            "the on-use spell's own verdict: only the power is missing"
        );
    }

    #[test]
    fn predicates_read_the_template_and_the_equipment_array() {
        let mut s = with_sword_in_backpack();
        assert!(
            s.eval::<bool>("return C_Item.IsEquippableItem(25)")
                .unwrap(),
            "inventory_type 13 is equippable"
        );
        assert!(
            s.eval::<bool>(r#"return C_Item.IsEquippableItem("Worn Shortsword")"#)
                .unwrap(),
            "by name too"
        );
        assert!(
            !s.eval::<bool>("return C_Item.IsConsumableItem(25)")
                .unwrap(),
            "a sword with a reusable effect is not used up"
        );
        assert_eq!(
            s.eval::<(bool, bool)>("return C_Item.IsItemOpenable({bagID = 0, slotIndex = 1})")
                .unwrap(),
            (true, true),
            "the loot flag, and no lock"
        );
        assert_eq!(
            s.eval::<(bool, bool)>(
                "local a, b = C_Item.IsItemOpenable({bagID = 0, slotIndex = 2}) \
                 return a == nil, b == nil"
            )
            .unwrap(),
            (true, true),
            "an empty slot is unknown, not unopenable"
        );
        assert!(
            !s.eval::<bool>("return C_Item.IsEquippedItem(25)").unwrap(),
            "it is in a bag, not worn"
        );

        // A lockbox: openable, but not while its lock is on.
        let mut boxed = sword();
        boxed.lock_id = 5;
        s.set_item_template(SWORD, boxed);
        assert_eq!(
            s.eval::<(bool, bool)>("return C_Item.IsItemOpenable({bagID = 0, slotIndex = 1})")
                .unwrap(),
            (true, false)
        );

        // Consumable is about being used up, not about the item class.
        let mut arrow = sword();
        arrow.class = 6;
        let mut knife = sword();
        knife.inventory_type = 25;
        let mut potion = sword();
        potion.class = 0;
        potion.item_spells = vec![ItemSpellView {
            spell_id: 439,
            trigger: 0,
            charges: -1,
            ..Default::default()
        }];
        let mut dynamite = sword();
        dynamite.class = 7;
        dynamite.item_spells = vec![ItemSpellView {
            spell_id: 4054,
            trigger: 0,
            charges: -5,
            ..Default::default()
        }];
        s.set_item_template(1, arrow);
        s.set_item_template(2, knife);
        s.set_item_template(3, potion);
        s.set_item_template(4, dynamite);
        assert_eq!(
            s.eval::<Vec<bool>>(
                "return { C_Item.IsConsumableItem(1), C_Item.IsConsumableItem(2), \
                          C_Item.IsConsumableItem(3), C_Item.IsConsumableItem(4), \
                          C_Item.IsConsumableItem(999) }"
            )
            .unwrap(),
            vec![true, true, false, true, false],
            "ammo, thrown, a use with no charge pool, a draining pool, and an uncached id"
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

        // An equip effect (trigger 1) and the second use form (trigger 5) are not it.
        for trigger in [1, 5] {
            let mut other = sword();
            other.spell_triggers = vec![(trigger, 4321, "Equip: Something".into())];
            s.set_item_template(SWORD, other);
            assert_eq!(
                s.arity("C_Item.GetItemSpell(25)").unwrap(),
                0,
                "trigger {trigger} is not the on-use spell"
            );
        }
    }

    #[test]
    fn an_items_aim_is_its_use_spells_aim_and_one_or_nil() {
        let mut s = with_sword_in_backpack();
        // The sword's use spell 1234 aims at an enemy (target 6); item 118's use spell 439 at
        // the caster (target 1).
        s.set_spell_rec_probes(
            Box::new(|id, field| match (id, field) {
                (1234, "effectImplicitTargetA") => {
                    Some(crate::script::RecValue::Ints(vec![6, 0, 0]))
                }
                (439, "effectImplicitTargetA") => {
                    Some(crate::script::RecValue::Ints(vec![1, 0, 0]))
                }
                _ => None,
            }),
            Box::new(|_| None),
        );
        let mut potion = sword();
        potion.name = "Minor Healing Potion".into();
        potion.spell_triggers = vec![(0, 439, "Use: Restores health.".into())];
        s.set_item_template(118, potion);
        // An equip effect only: no use spell to aim.
        let mut ring = sword();
        ring.name = "Ring".into();
        ring.spell_triggers = vec![(1, 439, "Equip: Something".into())];
        s.set_item_template(119, ring);
        assert!(s
            .eval::<bool>(
                r#"return IsHarmfulItem(25) == 1 and IsHelpfulItem(25) == nil
                    and IsHelpfulItem(118) == 1 and IsHarmfulItem(118) == nil
                    and IsHelpfulItem("Minor Healing Potion") == 1
                    and IsHelpfulItem("item:118:0:0:0") == 1
                    and IsHelpfulItem(119) == nil and IsHarmfulItem(119) == nil
                    and IsHelpfulItem(999) == nil and IsHarmfulItem(999) == nil
                    and IsHelpfulItem() == nil and select('#', IsHarmfulItem(999)) == 1"#
            )
            .unwrap());
    }

    #[test]
    fn the_bag_family_is_a_mask_and_legacy_bags_derive_it() {
        let mut s = with_sword_in_backpack();
        let bag = |class, subclass, bag_family| ItemTemplateView {
            name: "Bag".into(),
            class,
            subclass,
            bag_family,
            container_slots: 8,
            ..Default::default()
        };
        s.set_item_template(1, bag(1, 0, 0));
        s.set_item_template(2, bag(1, 0, 3));
        s.set_item_template(3, bag(1, 1, 0));
        s.set_item_template(4, bag(11, 2, 0));
        s.set_item_template(5, bag(11, 3, 0));
        s.set_item_template(6, bag(1, 2, 0));
        assert_eq!(
            s.eval::<Vec<i64>>(
                "return { C_Item.GetItemFamily(25), C_Item.GetItemFamily(1), \
                          C_Item.GetItemFamily(2), C_Item.GetItemFamily(3), \
                          C_Item.GetItemFamily(4), C_Item.GetItemFamily(5), \
                          C_Item.GetItemFamily(6) }"
            )
            .unwrap(),
            vec![0, 0, 4, 4, 1, 2, 32],
            "a plain item, a plain bag, family 3, then soul bag, quiver, ammo pouch, herb bag"
        );
        assert!(s
            .eval::<bool>("return C_Item.GetItemFamily(31337) == nil")
            .unwrap());
        assert!(s.take_item_stat_asks().contains(&31337));
    }

    #[test]
    fn the_temporary_enchant_is_four_values_with_or_without_one() {
        let mut s = with_sword_in_backpack();
        assert_eq!(
            s.eval::<(bool, i64, i64, i64)>(
                "return C_Item.GetItemTempEnchantInfo({bagID = 0, slotIndex = 1})"
            )
            .unwrap(),
            (false, 0, 0, 0)
        );
        assert_eq!(
            s.arity("C_Item.GetItemTempEnchantInfo({bagID = 0, slotIndex = 9})")
                .unwrap(),
            4
        );
        let mut worn: [Option<InvSlotView>; 24] = Default::default();
        let mut blade = InvSlotView {
            item_id: SWORD,
            count: 1,
            ..Default::default()
        };
        blade.raw.enchant_ids[1] = 40;
        blade.raw.temp_enchant_charges = 12;
        blade.raw.temp_enchant_remaining_ms = Some(90_000);
        worn[16] = Some(blade);
        s.set_inventory_slots(worn);
        assert_eq!(
            s.eval::<(bool, i64, i64, i64)>(
                "return C_Item.GetItemTempEnchantInfo({equipmentSlotIndex = 16})"
            )
            .unwrap(),
            (true, 90_000, 12, 40)
        );
    }

    #[test]
    fn get_item_data_carries_the_whole_documented_record() {
        let mut s = with_sword_in_backpack();
        let mut v = sword();
        v.item_level = 2;
        v.buy_price = 36;
        v.bag_family = 3;
        v.stats = vec![(7, 4), (3, 0)];
        v.resistances = [0, 5, 0, 0, 0, 0];
        v.damages = vec![(1.0, 3.0, 0)];
        v.delay_ms = 1900;
        v.item_spells = vec![
            ItemSpellView {
                spell_id: 9,
                trigger: 1,
                ..Default::default()
            },
            ItemSpellView {
                spell_id: 1234,
                trigger: 0,
                charges: -1,
                cooldown_ms: 60_000,
                category: 4,
                category_cooldown_ms: 1000,
            },
        ];
        s.set_item_template(SWORD, v);
        assert_eq!(
            s.eval::<(i64, i64, i64, i64, i64)>(
                "local d = C_Item.GetItemDataByID(25) \
                 return d.itemLevel, d.buyPrice, d.bagFamily, d.stats[7], d.resistanceFire"
            )
            .unwrap(),
            (2, 36, 4, 4, 5)
        );
        assert_eq!(
            s.eval::<(bool, i64, f64, f64, i64, i64)>(
                "local d = C_Item.GetItemDataByID(25) \
                 return d.stats[3] == nil, table.getn(d.damageMin), d.damageMin[1], \
                        d.damageMax[1], d.damageMax[5], d.delay"
            )
            .unwrap(),
            (true, 5, 1.0, 3.0, 0, 1900),
            "zero stats are absent; the damage arrays are always five long"
        );
        assert_eq!(
            s.eval::<(i64, i64, i64, i64, i64, i64)>(
                "local d = C_Item.GetItemDataByID(25) local sp = d.spells[2] \
                 return table.getn(d.spells), sp.id, sp.trigger, sp.cooldown, \
                        sp.categoryCooldown, d.useSpellID"
            )
            .unwrap(),
            (2, 1234, 0, 60_000, 1000, 1234)
        );
        // Neither form loads an uncached item.
        assert!(s
            .eval::<bool>("return C_Item.GetItemDataByID(999) == nil")
            .unwrap());
        assert!(s.take_item_stat_asks().is_empty());
    }

    #[test]
    fn a_location_load_request_answers_on_the_event_once_the_template_is_in() {
        let mut s = with_sword_in_backpack();
        s.run(
            "LOADS = {}
             local f = CreateFrame('Frame')
             f:RegisterEvent('ITEM_DATA_LOAD_RESULT')
             f:SetScript('OnEvent', function()
               table.insert(LOADS, arg1 .. ':' .. tostring(arg2))
             end)",
        )
        .unwrap();
        // Cached already: true, and the event on the next tick.
        assert!(s
            .eval::<bool>(
                "return C_Item.RequestLoadItemData(ItemLocation:CreateFromBagAndSlot(0, 1)) == true
                    and C_Item.RequestLoadItemData(ItemLocation:CreateFromBagAndSlot(0, 2)) == false"
            )
            .unwrap());
        s.tick(0.0);
        assert_eq!(
            s.eval::<String>("return table.concat(LOADS, ' ')").unwrap(),
            "25:1"
        );
        // Not a location at all is a usage error.
        assert!(s
            .eval::<String>(
                "local ok, err = pcall(C_Item.RequestLoadItemData, 25) return tostring(err)"
            )
            .unwrap()
            .contains("Usage: C_Item.RequestLoadItemData(itemLocation)"));

        // A slot whose template is in flight: asked for, and answered when it lands.
        let mut slots = std::collections::HashMap::new();
        slots.insert(
            1,
            ContainerSlot {
                item_id: 77,
                count: 1,
                ..Default::default()
            },
        );
        s.set_container(
            1,
            Some(ContainerState {
                name: Some("Bag".into()),
                num_slots: 6,
                slots,
            }),
        );
        assert!(s
            .eval::<bool>(
                "return C_Item.RequestLoadItemData(ItemLocation:CreateFromBagAndSlot(1, 1))"
            )
            .unwrap());
        assert!(s.take_item_stat_asks().contains(&77));
        s.tick(0.0);
        assert_eq!(
            s.eval::<String>("return table.concat(LOADS, ' ')").unwrap(),
            "25:1"
        );
        s.set_item_template(77, sword());
        s.tick(0.0);
        assert_eq!(
            s.eval::<String>("return table.concat(LOADS, ' ')").unwrap(),
            "25:1 77:1"
        );
    }

    #[test]
    fn the_id_and_level_readers_answer_a_value_or_nothing() {
        let mut s = with_sword_in_backpack();
        let mut levelled = sword();
        levelled.item_level = 37;
        s.set_item_template(SWORD, levelled);
        assert_eq!(
            s.eval::<(i64, i64, i64)>(
                r#"return C_Item.GetItemIDForItemInfo(25), C_Item.GetItemIDForItemInfo("item:25"),
                          C_Item.GetItemIDForItemInfo("|cffffffff|Hitem:25:0:0:0|h[X]|h|r")"#
            )
            .unwrap(),
            (25, 25, 25)
        );
        assert_eq!(
            s.arity(r#"C_Item.GetItemIDForItemInfo("no such")"#)
                .unwrap(),
            0
        );
        assert_eq!(s.arity("C_Item.GetItemIDForItemInfo(nil)").unwrap(), 0);
        assert_eq!(
            s.eval::<i64>("return C_Item.GetDetailedItemLevelInfo(25)")
                .unwrap(),
            37
        );
        assert_eq!(s.arity("C_Item.GetDetailedItemLevelInfo(25)").unwrap(), 1);
        // An uncached item answers nothing and is asked for.
        assert_eq!(s.arity("C_Item.GetDetailedItemLevelInfo(4242)").unwrap(), 0);
        assert!(s.take_item_stat_asks().contains(&4242));
        // The bare icon getter is the namespaced one.
        assert!(s
            .eval::<bool>("return GetItemIcon == C_Item.GetItemIconByID and GetItemIcon(25) ~= nil")
            .unwrap());
    }
}
