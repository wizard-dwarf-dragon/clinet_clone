//! pepo's nampower v2 compatibility (`docs/ADDON_COMPAT.md`). The original research for this
//! project targeted **namreeb/nampower**, which has no Lua surface at all — its whole effect is one
//! cast-timing rule, already ported in `benilla-app`'s `spell/inflight.rs`. The OctoWoW bundle
//! actually ships **pepo's v2 fork**, which does have a Lua-facing API: a block of `NP_*` CVars
//! (registered in `benilla-app`'s `cvars.rs`) and the version getter here.
//!
//! Upstream moved: `pepopo978/nampower` now 404s, and `brues-code/nampower` — same author as the
//! ClassicAPI this bundle uses — is its live continuation and the source of every documented
//! default in the CVar block.

use mlua::{Lua, Value};

/// What `GetNampowerVersion()` reports, as `(major, minor, patch)`.
///
/// **What this number claims, and why it is this number** (the same reasoning
/// `classic_api/mod.rs`'s `CLASSIC_API_VERSION` comment sets out): it is not a version of
/// benilla's code, it is a claim about which nampower *surface* is present, and the installed
/// `NampowerSettings` addon branches on it.
///
/// That addon has exactly one version gate, `Nampower:HasMinimumVersion(2, 8, 6)`, and it guards
/// exactly one setting: `NP_NameplateDistance` (`settings.lua`, the `order = 110` range row).
/// `NP_NameplateDistance` is also the single nampower CVar wired to real behaviour here — every
/// other `NP_*` row is stored-only, because benilla has no spell-queueing system for them to tune.
///
/// **Set to `4.0.0` at the maintainer's explicit request.** The reasoning that previously argued
/// for `2.8.6` is kept below, because it is still the honest technical picture and whoever reads
/// this next should see the trade rather than just the number.
///
/// What the change does and does not do, measured against the installed `NampowerSettings`: that
/// addon has exactly **two** version gates and both are `HasMinimumVersion(2, 8, 6)`
/// (`settings.lua:39` and `:677`) — there is no gate above it. So `4.0.0` unlocks **no additional
/// panel rows** and hides none; the only behavioural difference from `2.8.6` is that the
/// "Pepo Nampower update available" chat notice at `settings.lua:40` stays silent either way,
/// since both satisfy the gate.
///
/// The cost is a claim, not a malfunction: `4.0.0` asserts the spell-queue and buffer machinery of
/// nampower's 4.x line, which this client does **not** implement — benilla has no spell-queueing
/// system, and every `NP_*` CVar except `NP_NameplateDistance` is stored-only for that reason (see
/// `docs/ADDON_COMPAT.md`). An addon that branches on `GetNampowerVersion() >= 4` expecting a queue
/// to tune will find its settings accepted and ignored. Nothing installed does that today.
///
/// The earlier reasoning, preserved: `2.8.6` was the lowest version that still showed the one
/// setting that genuinely works, and no higher — reporting less would hide the only live knob,
/// reporting more would claim machinery that is absent.
///
/// Re-read `HasMinimumVersion`'s call sites before changing this again: the number's whole job is
/// deciding which of that panel's rows a player can see.
const NAMPOWER_VERSION: (i64, i64, i64) = (4, 1, 3);

/// The player's book then the pet's, each numbered 1-based **within its own book**, which is how
/// `GetSpellName(index, bookType)` numbers them and therefore how a slot answered here can be
/// handed back to it. The order is the book's, so the last match on a name is its highest rank.
fn book_slots(
    model: &crate::script::Model,
) -> impl DoubleEndedIterator<
    Item = (
        usize,
        &'static str,
        &crate::script::spellbook::SpellSlotView,
    ),
> {
    let player = model
        .spellbook
        .slots
        .iter()
        .enumerate()
        .map(|(i, s)| (i + 1, "spell", s));
    let pet = model
        .pet_book
        .slots
        .iter()
        .enumerate()
        .map(|(i, s)| (i + 1, "pet", s));
    player.chain(pet)
}

/// nampower's `spellIdentifier`: a spell id, or a name resolved through the player's own book at
/// its highest known rank (the same rule [`GetSpellIdForName`] follows).
pub(super) fn spell_ident(model: &crate::script::Model, v: Option<&mlua::Value>) -> Option<u32> {
    match v? {
        mlua::Value::Integer(i) => u32::try_from(*i).ok(),
        mlua::Value::Number(n) => {
            let n = *n;
            (n >= 0.0 && n.fract() == 0.0).then_some(n as u32)
        }
        mlua::Value::String(s) => {
            let name = s.to_str().ok()?.to_string();
            // A numeric string is an id, as every other 1.12 getter reads one.
            if let Ok(id) = name.parse::<u32>() {
                return Some(id);
            }
            book_slots(model)
                .filter(|(_, _, slot)| slot.name == name)
                .map(|(_, _, slot)| slot.spell_id)
                .next_back()
        }
        _ => None,
    }
}

/// The top of the equipment band nampower reads, its own `1 and 19`: 1 Head … 19 Tabard, which is
/// also 1.12's `GetInventoryItemLink` numbering and this model's `inv_slot` index.
const EQUIPPED_SLOT_MAX: usize = 19;

/// The slot argument, raising nampower's own two messages: one for a non-number, one for a number
/// outside the band. A raise, not a nil, because that is what the DLL does — and a caller passing
/// 0 (the `slot - 1` bug in `NampowerAPI.lua`'s `IsItemInSlot`) should see it.
fn equipped_slot_arg(slot: &Option<Value>) -> mlua::Result<usize> {
    let n = match slot {
        Some(Value::Integer(i)) => *i as f64,
        Some(Value::Number(n)) => *n,
        Some(Value::String(s)) => s
            .to_str()
            .ok()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .ok_or_else(|| mlua::Error::runtime("Slot must be a number between 1 and 19"))?,
        _ => {
            return Err(mlua::Error::runtime(
                "Slot must be a number between 1 and 19",
            ))
        }
    };
    let slot = n as i64;
    if n.fract() != 0.0 || !(1..=EQUIPPED_SLOT_MAX as i64).contains(&slot) {
        return Err(mlua::Error::runtime("Slot must be between 1 and 19"));
    }
    Ok(slot as usize)
}

/// Which inventory the unit argument names. Only our own items and the open inspect record are
/// readable, which is nampower's own limit too ("Cannot inspect unit"); any token or GUID that
/// resolves to our own unit reads our own items, so `GetEquippedItem(UnitGUID("player"), 1)` and
/// `GetEquippedItem("target", 1)` while self-targeted both answer.
fn inv_token(model: &crate::script::Model, unit: Option<String>) -> String {
    let token = unit.unwrap_or_else(|| "player".to_string());
    if token.eq_ignore_ascii_case("player") {
        return token;
    }
    let guid_of = |t: &str| model.unit(t).map(|u| u.guid).filter(|&g| g != 0);
    match (guid_of(&token), guid_of("player")) {
        (Some(a), Some(b)) if a == b => "player".to_string(),
        _ => token,
    }
}

/// One equipped item as nampower reports it, its key names verbatim from the DLL's string pool.
///
/// `duration` is the one documented key left out: it is the descriptor's `ITEM_FIELD_DURATION` in
/// seconds, where what this model carries is the display countdown in ms
/// ([`crate::script::InvSlotView::duration_ms`]) — a different number under the same name, and
/// nothing installed reads it.
fn equipped_table(lua: &Lua, view: &crate::script::InvSlotView) -> mlua::Result<mlua::Table> {
    let t = lua.create_table()?;
    t.set("itemId", view.item_id)?;
    t.set("permanentEnchantId", view.raw.enchant_ids[0])?;
    t.set("tempEnchantId", view.raw.enchant_ids[1])?;
    t.set("randomPropertiesId", view.raw.random_properties_id)?;
    t.set("stackCount", view.count)?;
    t.set("spellChargesRemaining", view.raw.spell_charges)?;
    t.set("flags", view.flags)?;
    let (cur, max) = view.durability.unwrap_or((0, 0));
    t.set("durability", cur)?;
    t.set("maxDurability", max)?;
    t.set(
        "tempEnchantmentTimeLeftMs",
        view.raw.temp_enchant_remaining_ms.unwrap_or(0),
    )?;
    t.set("tempEnchantmentCharges", view.raw.temp_enchant_charges)?;
    Ok(t)
}

/// One [`crate::script::RecValue`] as Lua sees it: a number or a string, or a 1-based table
/// for an array column.
fn spell_rec_value(lua: &Lua, value: crate::script::RecValue) -> mlua::Result<Value> {
    use crate::script::RecValue as V;
    Ok(match value {
        V::Int(n) => Value::Integer(n),
        V::Num(n) => Value::Number(n),
        V::Str(s) => Value::String(lua.create_string(&s)?),
        V::Ints(v) => {
            let t = lua.create_table()?;
            for (i, n) in v.into_iter().enumerate() {
                t.set(i as i64 + 1, n)?;
            }
            Value::Table(t)
        }
        V::Nums(v) => {
            let t = lua.create_table()?;
            for (i, n) in v.into_iter().enumerate() {
                t.set(i as i64 + 1, n)?;
            }
            Value::Table(t)
        }
    })
}

/// Which equipped trinket slot `ident` names: `1`/`2` are the two slots themselves, any other
/// number is an item id, and a string is a case-insensitive name match. `None` for an argument
/// that names neither slot's contents.
///
/// One helper for both trinket verbs, the same way [`find_bag_slot`] serves the bag group: a
/// getter and an action that disagreed about which of two trinkets the argument meant would be
/// worse than either being absent.
fn trinket_slot_index(model: &crate::script::Model, ident: Option<&Value>) -> Option<usize> {
    let token = inv_token(model, None);
    let occupied = |slot: usize| {
        model
            .inv_slot(&token, slot)
            .filter(|v| v.item_id != 0)
            .map(|v| (slot, v))
    };
    match ident {
        Some(Value::Integer(1)) => occupied(TRINKET_SLOTS[0]).map(|(s, _)| s),
        Some(Value::Integer(2)) => occupied(TRINKET_SLOTS[1]).map(|(s, _)| s),
        Some(Value::Integer(n)) => {
            let id = u32::try_from(*n).ok()?;
            TRINKET_SLOTS
                .into_iter()
                .filter_map(occupied)
                .find(|(_, v)| v.item_id == id)
                .map(|(s, _)| s)
        }
        Some(Value::String(s)) => {
            let want = s.to_str().ok()?.to_lowercase();
            TRINKET_SLOTS
                .into_iter()
                .filter_map(occupied)
                .find(|(_, v)| v.name.as_deref().is_some_and(|n| n.to_lowercase() == want))
                .map(|(s, _)| s)
        }
        _ => None,
    }
}

/// [`trinket_slot_index`]'s slot resolved to its view.
fn trinket_slot(
    model: &crate::script::Model,
    ident: Option<&Value>,
) -> Option<crate::script::InvSlotView> {
    let slot = trinket_slot_index(model, ident)?;
    model.inv_slot(&inv_token(model, None), slot)
}

/// nampower's cooldown table: twenty keys, read off the DLL's own string pool in table order
/// (`0xa88d4`), shared by `GetSpellIdCooldown` and `GetItemIdCooldown` because upstream's addon
/// layer says so in as many words — `API.GetItemCooldownInfo` "returns same table structure as
/// `GetSpellCooldownInfo`" (`NampowerAPI.lua:2029`).
///
/// Every `*RemainingMs` is derived **here**, from `GetTime()` and the leg's own absolute start,
/// rather than pushed: a remainder is the one column that changes every frame, and pushing it
/// would churn the spellbook diff sixty times a second for no gain (the feed's own note says the
/// absolute start is what keeps a running cooldown out of that diff).
///
/// `isOnCooldown`/`cooldownRemainingMs` are the **folded** answer — the longest of the three,
/// which is the number the reference's `GetCooldownInfo 0x6e13e0` returns and the number a
/// cooldown swirl draws. A caller that wants to know *why* a spell is cold reads the legs.
///
/// `enable` is folded into the flags the other way round from the stock triple: a parked record
/// (`enabled == false`, the grey-while-held arm) is still **on cooldown** — it has its full
/// duration and no end — and upstream has no column for the distinction, so this reports it as on
/// rather than hiding it.
fn cooldown_table(
    lua: &Lua,
    legs: &crate::script::CooldownLegsView,
    now: f64,
    item: Option<(u32, Option<u32>)>,
) -> mlua::Result<mlua::Table> {
    let t = lua.create_table()?;
    // `(remaining_ms, start_s, duration_ms, is_on)` for one leg, all four derived from the same
    // triple so they cannot disagree about whether it is running.
    let leg = |l: Option<(i64, u32, bool)>| match l {
        Some((start_ms, duration_ms, _)) => {
            let start_s = start_ms as f64 / 1000.0;
            let remaining = ((start_s + f64::from(duration_ms) / 1000.0 - now) * 1000.0).max(0.0);
            (remaining.round(), start_s, duration_ms, 1i64)
        }
        None => (0.0, 0.0, 0, 0),
    };
    let individual = leg(legs.individual);
    let category = leg(legs.category);
    let gcd = leg(legs.gcd);
    let folded = individual.0.max(category.0).max(gcd.0);
    t.set("isOnCooldown", i64::from(folded > 0.0))?;
    t.set("cooldownRemainingMs", folded)?;
    for (prefix, (remaining, start_s, duration_ms, on), id) in [
        ("individual", individual, None),
        ("category", category, Some(("categoryId", legs.category_id))),
        (
            "gcdCategory",
            gcd,
            Some(("gcdCategoryId", legs.gcd_category_id)),
        ),
    ] {
        if let Some((key, value)) = id {
            t.set(key, value)?;
        }
        t.set(format!("{prefix}StartS"), start_s)?;
        t.set(format!("{prefix}DurationMs"), duration_ms)?;
        t.set(format!("{prefix}RemainingMs"), remaining)?;
        // `isOnIndividualCooldown`, `isOnCategoryCooldown`, `isOnGcdCategoryCooldown` — the DLL's
        // own capitalisation, which is why the first letter is upper-cased here rather than the
        // prefix being spelled twice.
        let mut cap = prefix.to_string();
        cap[..1].make_ascii_uppercase();
        t.set(format!("isOn{cap}Cooldown"), on)?;
    }
    // The three v2.23+ item columns, absent entirely for a spell query — upstream adds them only
    // on the item side, and an `itemId` of 0 on a spell's table would read as a real item.
    if let Some((item_id, use_spell)) = item {
        t.set("itemId", item_id)?;
        t.set("itemHasActiveSpell", i64::from(use_spell.is_some()))?;
        t.set("itemActiveSpellId", use_spell.unwrap_or(0))?;
    }
    Ok(t)
}

/// One bag slot as nampower's item row, **its own key names**, read off the DLL's string pool
/// (`0xa8a68`, the block that opens `itemId, permanentEnchantId, tempEnchantId,
/// randomPropertiesId, stackCount, duration, spellChargesRemaining, flags, durability,
/// maxDurability, tempEnchantmentTimeLeftMs, tempEnchantmentCharges` and carries `bagIndex`,
/// `slotIndex` for the bag variants). The same block [`equipped_table`] emits, which is the point:
/// `GetEquippedItem`, `GetBagItem` and `GetBagItems` hand back one shape, as upstream's three do.
///
/// Three columns are **absent rather than zeroed**: `permanentEnchantId`, `tempEnchantId` and
/// `randomPropertiesId`. This client resolves a bag slot's enchants to `SpellItemEnchantment`
/// *names* at the app boundary ([`crate::script::EnchantView`] carries no id) and keeps no random
/// -properties id for a container slot at all, where the equipped path keeps the raw descriptor
/// beside the view. A nil is what a Lua table lookup gives for a key that is not there, and the
/// consumers read `itemId` and `stackCount`; a zeroed enchant id would be a claim that the item
/// has none.
fn bag_slot_table(
    lua: &Lua,
    bag: i64,
    slot: u32,
    s: &crate::script::ContainerSlot,
) -> mlua::Result<mlua::Table> {
    let t = lua.create_table()?;
    t.set("bagIndex", bag)?;
    t.set("slotIndex", slot)?;
    t.set("itemId", s.item_id)?;
    t.set("stackCount", s.count)?;
    t.set("texture", s.texture.clone())?;
    t.set("flags", s.flags)?;
    let (cur, max) = s.durability.unwrap_or((0, 0));
    t.set("durability", cur)?;
    t.set("maxDurability", max)?;
    t.set("spellChargesRemaining", s.charges)?;
    // `duration` is `ITEM_FIELD_DURATION`, which the reference and the server both count in whole
    // seconds (`SMSG_ITEM_TIME_UPDATE`); this client keeps it in ms for its tooltip countdown.
    t.set("duration", s.duration_ms.unwrap_or(0) / 1000)?;
    let temp = s.enchants.iter().find(|e| e.slot == 1);
    t.set(
        "tempEnchantmentTimeLeftMs",
        temp.and_then(|e| e.remaining_ms).unwrap_or(0),
    )?;
    t.set("tempEnchantmentCharges", temp.map_or(0, |e| e.charges))?;
    Ok(t)
}

/// The item cache row for an id, asking for it exactly as `GetItemInfo` does when it is a miss, so
/// the call that follows the query's answer succeeds.
///
/// A miss **raises** `Item not found in DBCache`, the DLL's own message, rather than answering nil:
/// that string sits in its pool beside the `Usage:` lines, and the callers show it is what they
/// expect — BetterCharacterPanel wraps exactly these three getters in `pcall`
/// (`BetterCharacterPanel-lib.lua:177`, `:198`, `:252`) while calling `GetEquippedItem` bare, which
/// is only worth doing for a function that can raise.
/// The first bag slot holding `ident` — a number is an item id, a string a case-insensitive name
/// match — ascending bag then ascending slot, which is the order the reference's own auto-store
/// search walks (`0x4f8030`) and the order a player reads their bags in. Backs
/// `FindPlayerItemSlot`, `GetItemIdCooldown` and `UseItemIdOrName`, which must all agree about
/// *which* of two identical stacks they mean.
fn find_bag_slot(model: &crate::script::Model, ident: Option<&Value>) -> Option<(i64, u32)> {
    let wanted_id = match ident {
        Some(Value::Integer(n)) => u32::try_from(*n).ok(),
        Some(Value::Number(n)) => (*n >= 0.0).then_some(*n as u32),
        _ => None,
    };
    let wanted_name = match ident {
        Some(Value::String(s)) => Some(s.to_str().ok()?.to_lowercase()),
        _ => None,
    };
    if wanted_id.is_none_or(|id| id == 0) && wanted_name.is_none() {
        return None;
    }
    // 0 is the backpack, 1..=4 the equipped bags: `GetContainerItemInfo`'s own numbering.
    for bag in 0i64..=4 {
        let container = model.containers.get(&bag)?;
        let mut slots: Vec<u32> = container.slots.keys().copied().collect();
        slots.sort_unstable();
        for slot in slots {
            let Some(s) = container.slots.get(&slot).filter(|s| s.item_id != 0) else {
                continue;
            };
            let hit = match (&wanted_id, &wanted_name) {
                (Some(id), _) => s.item_id == *id,
                // The slot carries no name of its own; the cache row it points at does. An
                // uncached item cannot be matched by name, which is the same limit every
                // name-taking verb here has.
                (_, Some(name)) => model
                    .item_templates
                    .get(&s.item_id)
                    .is_some_and(|t| t.name.to_lowercase() == *name),
                _ => false,
            };
            if hit {
                return Some((bag, slot));
            }
        }
    }
    None
}

/// `INVSLOT_TRINKET1`/`INVSLOT_TRINKET2`, the two slots `GetTrinkets` reports.
const TRINKET_SLOTS: [usize; 2] = [13, 14];

fn item_record(lua: &Lua, item_id: Option<u32>) -> mlua::Result<crate::script::ItemTemplateView> {
    let found = item_id.filter(|&id| id != 0).and_then(|id| {
        let mut model = lua
            .app_data_mut::<crate::script::Model>()
            .expect("model app_data");
        let found = model.item_templates.get(&id).cloned();
        if found.is_none() {
            model.item_stat_asks.insert(id);
        }
        found
    });
    found.ok_or_else(|| mlua::Error::runtime("Item not found in DBCache"))
}

/// The cache row as nampower's `GetItemStats` table, its key names verbatim from the DLL's string
/// pool.
///
/// Keys the DLL has that this client has no number for, left absent rather than guessed:
/// `ammoType`, `rangedModRange`, `languageID`, `pageMaterial`, `material`, `sheatheType`, `area`,
/// `duration`, `bagFamily`, `bonusStat`, `bonusAmount`, the `resistances` array (held here as six
/// scalars whose index base in nampower's table is untraced) and the `spell*` block (five slots in
/// the wire record, flattened to one name in the DLL's pool). Nothing installed reads any of them;
/// a miss answers nil, which is what a caller's `pcall`/`and` guard already handles.
fn item_stats_table(lua: &Lua, v: &crate::script::ItemTemplateView) -> mlua::Result<mlua::Table> {
    let t = lua.create_table()?;
    t.set("displayName", v.name.clone())?;
    t.set("class", v.class)?;
    t.set("subclass", v.subclass)?;
    t.set("displayInfoID", v.display_info_id)?;
    t.set("quality", v.quality)?;
    t.set("flags", v.flags)?;
    t.set("buyPrice", v.buy_price)?;
    t.set("sellPrice", v.sell_price)?;
    t.set("inventoryType", v.inventory_type)?;
    t.set("allowableClass", v.allowable_class)?;
    t.set("allowableRace", v.allowable_race)?;
    t.set("itemLevel", v.item_level)?;
    t.set("requiredLevel", v.required_level)?;
    t.set("requiredSkill", v.required_skill)?;
    t.set("requiredSkillRank", v.required_skill_rank)?;
    t.set("requiredSpell", v.required_spell)?;
    t.set("requiredHonorRank", v.required_honor_rank)?;
    t.set("requiredCityRank", v.required_city_rank)?;
    t.set("requiredRep", v.required_rep_faction)?;
    t.set("requiredRepRank", v.required_rep_rank)?;
    t.set("maxCount", v.max_count)?;
    t.set("stackable", v.stackable)?;
    t.set("containerSlots", v.container_slots)?;
    t.set("delay", v.delay_ms)?;
    t.set("bonding", v.bonding)?;
    t.set("pageText", v.page_text)?;
    t.set("startQuestID", v.start_quest)?;
    t.set("lockID", v.lock_id)?;
    t.set("randomProperty", v.random_property)?;
    t.set("block", v.block)?;
    t.set("itemSet", v.item_set)?;
    t.set("maxDurability", v.max_durability)?;
    // The first damage pair, the one a weapon's speed and DPS are read with.
    let (min, max, kind) = v.damages.first().copied().unwrap_or((0.0, 0.0, 0));
    t.set("minDamage", min)?;
    t.set("maxDamage", max)?;
    t.set("damageType", kind)?;
    Ok(t)
}

pub(in crate::script) fn install(lua: &Lua) -> mlua::Result<()> {
    // GetNampowerVersion() → major, minor, patch. Three numbers, which is what
    // `NampowerSettings`' `HasMinimumVersion` destructures and compares component-wise.
    lua.globals().set(
        "GetNampowerVersion",
        lua.create_function(|_, ()| Ok(NAMPOWER_VERSION))?,
    )?;

    // GetUnitGUID(unit) → the guid as a string, or nil. nampower v3's spelling of the same
    // question ClassicAPI's `UnitGUID` answers, and deliberately the *same body* rather than a
    // second implementation: two verbs naming one fact must never disagree about it, and a GUID
    // from either has to round-trip through `UnitTokenFromGUID` and through SuperWoW's raw-GUID
    // unit tokens, which this plumbing already does.
    //
    // The consumer states the contract: SuperCleveRoidMacros' `CleveRoids.GetGUID`
    // (`Utility.lua:78-83`) comments it "via Nampower GetUnitGUID (v3.0+)" and documents
    // "Returns: normalized GUID string, or nil". Its absence was 11 raises in one session — that
    // helper is on the macro-resolution path, so every affected macro press raised.
    // `GetUnitData(unitToken, [copy])` -> the unit's whole descriptor as a table, or nil for a
    // unit this client holds no snapshot for.
    //
    // The scalar columns are the raw block `benilla-app`'s `ui_script/unit_rec.rs` fills, under
    // nampower's own names, read off its string pool in `UnitFields` order — and the indices are
    // *derived* from 1.12's block sizes, checked against the thirteen `FIELD_UNIT_*` constants
    // this tree already had (that module's own test).
    //
    // **`aura` and `auraApplications` come from the same place `GetUnitField` answers them
    // from**, which is the filtered per-unit aura list and not the raw slots. That is deliberate
    // in both directions: the two verbs must not disagree about which auras a unit has, and the
    // filter drops exactly the auras a tracker does not want (hidden-from-the-aura-bar and
    // tracking auras — see `GetUnitField`'s own fidelity note). An unfiltered second answer here
    // would be a different unit, by the same name.
    //
    // A column the wire has not sent is **absent**, which in a Lua table is nil: unstreamed and
    // zero are different facts, and `health = 0` for a unit whose health has not arrived is a
    // number a caller divides by. `copy` is accepted and ignored, as `GetSpellRec`'s is — every
    // table built here is already fresh.
    lua.globals().set(
        "GetUnitData",
        lua.create_function(|lua, (token, _copy): (Option<String>, Option<Value>)| {
            let (rows, auras) = {
                let model = lua
                    .app_data_ref::<crate::script::Model>()
                    .expect("model app_data");
                let Some(token) = token else {
                    return Ok(Value::Nil);
                };
                let Some(unit) = model.unit(&token) else {
                    return Ok(Value::Nil);
                };
                // The same token-then-GUID fold `GetUnitField` makes, so one call that works
                // there works here.
                let auras = model
                    .auras
                    .get(&token)
                    .or_else(|| {
                        (unit.guid != 0)
                            .then(|| model.token_for_guid(unit.guid))
                            .flatten()
                            .and_then(|t| model.auras.get(t))
                    })
                    .map(|list| {
                        list.iter()
                            .map(|a| (i64::from(a.slot) + 1, a.spell_id, a.count))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                (unit.fields.clone(), auras)
            };
            let t = lua.create_table()?;
            for (name, value) in rows {
                t.set(name, spell_rec_value(lua, value)?)?;
            }
            // Both aura tables are always present, empty for a unit carrying none: the reference
            // reads a descriptor block that exists for every streamed unit and is simply full of
            // zeros, so "no auras" is an empty answer and not a missing one — the same reasoning
            // `GetUnitField` carries, and the same raise it was fixed for.
            let (ids, apps) = (lua.create_table()?, lua.create_table()?);
            for (slot, spell_id, count) in auras {
                ids.set(slot, spell_id)?;
                // The wire's own encoding: the byte is `stacks - 1`, which pfUI reads back as
                // `+ 1`. Reporting `stacks` would show every debuff one stack too many.
                apps.set(slot, i64::from(count.saturating_sub(1)))?;
            }
            t.set("aura", ids)?;
            t.set("auraApplications", apps)?;
            Ok(Value::Table(t))
        })?,
    )?;

    // GetUnitField(unit, field) → a table keyed by **1-based aura slot**. nampower v3+'s window
    // onto the raw `UNIT_FIELD_AURA` block, and the reason it exists is that those slots are
    // STABLE: a 1.12 getter walks the compacted, filtered list, so every index shifts the moment
    // an earlier aura falls off, and a caller cannot key anything on it across frames. pfUI's
    // `libs/libdebuff.lua` is titled "GetUnitField Edition" for exactly that, and gates on
    // `if not GetUnitField then` with a manual-shifting fallback — so its absence was not a raise
    // there, it was silently the worse algorithm. DoiteAuras has no fallback and raised
    // (`Modules/DoitePlayerAuras.lua:97`).
    //
    // Two fields, which is what the two consumers read:
    //   "aura"             → slot → spell id
    //   "auraApplications" → slot → stacks MINUS ONE, the wire's own encoding
    //
    // The minus-one is not a quirk to paper over: the wire byte is `stacks - 1` (an occupied slot
    // always has at least one application), and pfUI reads it back as
    // `(auraApps[auraSlot] or 0) + 1` (`libdebuff.lua:378`). Returning `stacks` here would make
    // every debuff show one stack too many.
    //
    // **Slots are 1-based**, so debuffs are 33..48 — both consumers loop that range literally.
    // benilla's own `AuraState::slot` is the 0-based wire index, so this adds one.
    //
    // The unit is any token `Model::unit` resolves, a raw GUID string included, because pfUI calls
    // it with a guid (`GetDebuffSlotMap(guid)`) and DoiteAuras with `"player"`.
    //
    // **Fidelity note**: this reads the same per-unit aura list every other getter does, which has
    // already dropped auras flagged hidden-from-the-aura-bar and tracking auras
    // (`ui_aura.rs`'s `shown_in_aura_ui`). Those are precisely the ones a debuff tracker does not
    // want, and the slot keying is unaffected — a dropped aura reads nil at its slot rather than
    // shifting its neighbours, which is the property the verb is for.
    lua.globals().set(
        "GetUnitField",
        lua.create_function(|lua, (token, field): (Option<String>, Option<String>)| {
            let Some(field) = field else {
                return Ok(mlua::Value::Nil);
            };
            let applications = match field.as_str() {
                "aura" => false,
                "auraApplications" => true,
                // Every other name is a scalar descriptor column, answered from the raw block
                // `benilla-app`'s `ui_script/unit_rec.rs` fills — the same block `GetUnitData`
                // builds its whole table from, so the two cannot answer differently for one
                // name. A name that block does not carry is nil, which is both an unstreamed
                // column and a name upstream has that this client does not (that module's own
                // doc lists them).
                other => {
                    let model = lua
                        .app_data_ref::<crate::script::Model>()
                        .expect("model app_data");
                    let found = token.as_deref().and_then(|t| model.unit(t)).and_then(|u| {
                        u.fields
                            .iter()
                            .find(|(n, _)| *n == other)
                            .map(|(_, v)| v.clone())
                    });
                    return match found {
                        Some(value) => spell_rec_value(lua, value),
                        None => Ok(mlua::Value::Nil),
                    };
                }
            };
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            let Some(token) = token else {
                return Ok(mlua::Value::Nil);
            };
            // The aura map is keyed by token, so a raw GUID — which pfUI passes
            // (`GetDebuffSlotMap(guid)`) — is folded back to whichever token names that unit now.
            // Tried as a token FIRST, so the everyday `"player"`/`"target"` call costs no walk.
            let list = model.auras.get(&token).or_else(|| {
                model
                    .unit(&token)
                    .filter(|u| u.guid != 0)
                    .and_then(|u| model.token_for_guid(u.guid))
                    .and_then(|t| model.auras.get(t))
            });
            // **A unit this client knows always answers a TABLE**, empty when it carries no
            // auras — nil is reserved for a unit it does not know. The reference reads a
            // descriptor block that exists for every streamed unit and is simply full of zeros,
            // so "no auras" is an empty answer, not a missing one. The consumers depend on the
            // distinction in opposite directions: pfUI guards (`if not auras then return nil end`)
            // but DoiteAuras indexes straight into it (`auraSpellIds[i]`, and `auraStacks[i] + 1`
            // right after), so a nil for a buff-less player raised there — which it did, at
            // `DoitePlayerAuras.lua:109`, the moment the player stood with nothing on them.
            if list.is_none() && model.unit(&token).is_none() {
                return Ok(mlua::Value::Nil);
            }
            let out = lua.create_table()?;
            for a in list.map(Vec::as_slice).unwrap_or(&[]) {
                let slot = i64::from(a.slot) + 1;
                let value = if applications {
                    i64::from(a.count.saturating_sub(1))
                } else {
                    i64::from(a.spell_id)
                };
                out.set(slot, value)?;
            }
            Ok(mlua::Value::Table(out))
        })?,
    )?;

    // GetSpellRecField(spellID, field) → one column of nampower's `SpellRec`, its view of a
    // `Spell.dbc` row. **Partial by construction**, and the partiality is the honest part: this
    // client reaches a spell's name, rank and icon path and nothing else of that row, so the
    // columns it cannot answer are **nil rather than a plausible number**. DoiteAuras reads four —
    // `name`, `stackAmount`, `manaCost`, `spellIconID` — and guards the three that are not names
    // (`manaCost and manaCost > 0`; `maxStacks == 0`, which nil simply fails), so a nil there
    // costs it its max-stack display and nothing more. Inventing a 0 would be worse: `manaCost`
    // 0 reads as "free", and its Clearcasting rule turns on exactly that test.
    //
    // `spellIconID` is answered: `SpellDisplay::icon_id` carries the raw column beside the path
    // `GetSpellRec(spellId, [copy])` -> the whole `Spell.dbc` row as a table, and
    // `GetSpellRecField(spellId, fieldName, [copy])` -> one column of it.
    //
    // The key names are the DLL's own, read off its string pool in column order and mapped to
    // `SpellDisplay`'s fields in `benilla-app`'s `ui_script/spell_rec.rs` — which is also where
    // the fifteen columns this client does not parse are listed with the reason. `GetSpellRec` is
    // that same field list walked through that same per-field reader, so the two verbs cannot
    // answer differently for one name.
    //
    // **The array columns are a 1-based table of three**, which is measured rather than guessed:
    // `SuperCleveRoidMacros` walks `GetSpellRecField(spellID, "effectMechanic")` as
    // `for i = 1, 3 do local em = effectMechanics[i]` (`Utility.lua:7776-7794`) and does the same
    // with `effectApplyAuraName`. `totem`, `reagent` and `reagentCount` take the same shape, two
    // and eight long.
    //
    // What the corpus actually asks `GetSpellRecField` for, counted: `name` (4 sites), `school`
    // (3), `stackAmount` (2), `spellIconID` (2), then one each of `rank`, `rangeIndex`,
    // `mechanic`, `manaCost`, `effectMechanic`, `effectApplyAuraName`. Seven of those ten
    // answered **nil** before this — DoiteAuras caps its stack display on `stackAmount`
    // (`Modules/DoitePlayerAuras.lua:539`) and `SuperCleveRoidMacros` classifies a crowd-control
    // effect off the two arrays, so each nil was a feature quietly off rather than an error.
    //
    // `copy` is accepted and ignored: upstream's flag asks for a copy rather than a reference
    // into its own cache, and every table built here is already a fresh one.
    lua.globals().set(
        "GetSpellRec",
        lua.create_function(|lua, (spell_id, _copy): (Option<u32>, Option<Value>)| {
            let rows = {
                let model = lua
                    .app_data_ref::<crate::script::Model>()
                    .expect("model app_data");
                spell_id.filter(|&id| id != 0).and_then(|id| {
                    model
                        .spell_record_probe
                        .as_ref()
                        .and_then(|probe| probe(id))
                })
            };
            let Some(rows) = rows else {
                return Ok(Value::Nil);
            };
            let t = lua.create_table()?;
            for (name, value) in rows {
                t.set(name, spell_rec_value(lua, value)?)?;
            }
            Ok(Value::Table(t))
        })?,
    )?;
    lua.globals().set(
        "GetSpellRecField",
        lua.create_function(
            |lua, (spell_id, field, _copy): (Option<u32>, Option<String>, Option<Value>)| {
                let asked = field;
                let found = {
                    let model = lua
                        .app_data_ref::<crate::script::Model>()
                        .expect("model app_data");
                    spell_id
                        .filter(|&id| id != 0)
                        .zip(asked.as_deref())
                        .and_then(|(id, field)| {
                            model
                                .spell_rec_field_probe
                                .as_ref()
                                .and_then(|probe| probe(id, field))
                        })
                };
                if let Some(value) = found {
                    return spell_rec_value(lua, value);
                }
                // The three string columns keep the book fallback this verb had before the
                // `Spell.dbc` probe existed: a VM with a spellbook and no catalog (a capture, an
                // early boot) still answers a learnt spell's name and rank, which is what
                // `GetSpellNameAndRankForId` beside it does from the same `spell_display`. Every
                // other column is a DBC row and has nowhere else to come from.
                let Some(field) =
                    asked.filter(|f| matches!(f.as_str(), "name" | "nameSubtext" | "rank"))
                else {
                    return Ok(Value::Nil);
                };
                let model = lua
                    .app_data_ref::<crate::script::Model>()
                    .expect("model app_data");
                let Some(d) = spell_id
                    .filter(|&id| id != 0)
                    .and_then(|id| crate::script::spellbook::spell_display(&model, id))
                else {
                    return Ok(Value::Nil);
                };
                let text = if field == "name" {
                    d.name
                } else {
                    d.rank.unwrap_or_default()
                };
                Ok(Value::String(lua.create_string(&text)?))
            },
        )?,
    )?;

    // `GetSpellRangeData(rangeIndex)` -> `min, max, flags`, the `SpellRange.dbc` row's own three
    // columns in order. **A row index, not a spell id**, which is the DLL's own usage string
    // (`Usage: GetSpellRangeData(rangeIndex)`) — the caller gets the index from
    // `GetSpellRecField(spellId, "rangeIndex")`, the sibling two lines up.
    //
    // 1.12's Lua reaches a range only through `SpellRangeFunc`-formatted tooltip text, and
    // `C_Spell.IsSpellInRange` answers the *verdict* from the live usable map — so the two yard
    // numbers have no other path out of this client. `flags` bit 0 is the melee family, where
    // `GetMinMaxRange` takes the combat-reach sum instead of the authored pair, so a caller that
    // ignores it will read 0..5 for every melee ability.
    //
    // Three returns rather than a table: there are no field-name strings for this row anywhere in
    // the DLL's pool, where every table-returning verb's keys are in it — so a flat row is what
    // it answers. Nothing in grom's corpus calls this verb, which is also why the reading is
    // recorded here rather than argued for.
    lua.globals().set(
        "GetSpellRangeData",
        lua.create_function(|lua, index: Option<u32>| {
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            Ok(
                match index
                    .and_then(|i| model.spell_range_probe.as_ref().and_then(|probe| probe(i)))
                {
                    Some((min, max, flags)) => (
                        Some(f64::from(min)),
                        Some(f64::from(max)),
                        Some(i64::from(flags)),
                    ),
                    None => (None, None, None),
                },
            )
        })?,
    )?;

    // `SetLocalRaidTargetIndex(unitStr, raidTargetIndex)`: a mark only this client sees, where
    // `SetRaidTarget` asks the server to set one for the group.
    //
    // The same queue SuperWoW's own spelling goes through — `SetRaidTarget(unit, index, "local")`,
    // whose third argument is this flag (`script/party.rs`) — so the two names cannot disagree
    // about what a local mark is, and a 0 clears as it does there. Out of range is dropped rather
    // than clamped: the DLL's own message is
    // `SetLocalRaidTargetIndex: raidTargetIndex must be in range 0-8`, so upstream refuses too.
    lua.globals().set(
        "SetLocalRaidTargetIndex",
        lua.create_function(|lua, (unit, index): (Option<String>, Option<u8>)| {
            let (Some(unit), Some(index)) = (unit, index.filter(|&i| i <= 8)) else {
                return Ok(());
            };
            let set: mlua::Function = lua.globals().get("SetRaidTarget")?;
            set.call::<()>((unit, index, 1))
        })?,
    )?;

    // `GetQuestLogQuestIds()` -> the quest ids in the log, as a 1-based list.
    //
    // Header rows are left out: they are not quests, they carry id `0`
    // (`GetQuestIDForLogIndex`'s own documented answer for one), and a list with zeros in it is a
    // list a caller has to filter. So the list is ids and the indices are its own, **not** log
    // indices — `GetQuestIDForLogIndex(i)` is the verb that answers by log index, and it is right
    // next door. Nothing in grom's corpus calls this one, so the shape is recorded rather than
    // measured.
    lua.globals().set(
        "GetQuestLogQuestIds",
        lua.create_function(|lua, ()| {
            let ids: Vec<u32> = {
                let model = lua
                    .app_data_ref::<crate::script::Model>()
                    .expect("model app_data");
                model
                    .quest_log
                    .entries
                    .iter()
                    .map(|e| e.quest_id)
                    .filter(|&id| id != 0)
                    .collect()
            };
            let t = lua.create_table()?;
            for (i, id) in ids.into_iter().enumerate() {
                t.set(i as i64 + 1, id)?;
            }
            Ok(t)
        })?,
    )?;

    // `GetQuestDialogQuestId()` -> the quest id of the open quest giver's panel, or nil.
    //
    // The wire names the quest on all three panels (`SMSG_QUESTGIVER_QUEST_DETAILS`,
    // `_REQUEST_ITEMS`, `_OFFER_REWARD`) and 1.12's Lua names it nowhere — `GetTitleText` answers
    // the title, and a title is not a key, which is the whole reason an addon wanting to record
    // "the player accepted quest N" cannot do it on the stock surface. The **greeting** panel is a
    // list of quests and names none of them, so it answers nil rather than one of the rows.
    lua.globals().set(
        "GetQuestDialogQuestId",
        lua.create_function(|lua, ()| {
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            Ok(model
                .quest
                .as_ref()
                .map(|q| q.quest_id)
                .filter(|&id| id != 0))
        })?,
    )?;

    // `CombatLogFlush()`: upstream buffers its combat-log writes and this empties the buffer, so
    // what an addon is asking for is "my lines are on disk now".
    //
    // Here that postcondition holds at all times: `ui_chat/logging.rs` writes each line to an
    // unbuffered `std::fs::File` as the window shows it, so there is nothing held back to flush.
    // Defined rather than left absent because the capability really is present — a caller that
    // feature-detects this and then reads the file gets what it asked for — and a no-op that says
    // why is better than a missing global that makes `HasFeature` report the capability absent
    // when it is not.
    lua.globals()
        .set("CombatLogFlush", lua.create_function(|_, ()| Ok(()))?)?;

    // `GetSpellPower(school)` -> that school's flat spell-damage bonus, 1-based (1 physical,
    // 2 holy, 3 fire, 4 nature, 5 frost, 6 shadow, 7 arcane).
    //
    // **Delegated to `GetSpellBonusDamage`, which this client already answers**, rather than
    // reading the same descriptor pair a second time. They are one number under two mods' names —
    // `SuperCleveRoidMacros` says so itself ("Reads the same client field nampower's
    // `GetSpellPower` does", `ClassicAPI.lua:272`) — and delegating is the only way to guarantee
    // they cannot drift. Off-range answers 0 rather than raising, which is that verb's documented
    // shape and what pfUI's `GetSpellBonusDamage(i) or 0` already assumes.
    lua.globals().set(
        "GetSpellPower",
        lua.create_function(|lua, school: Option<i64>| {
            let bonus: mlua::Function = lua.globals().get("GetSpellBonusDamage")?;
            bonus.call::<i64>(school)
        })?,
    )?;

    // `GetRaidTargets()` -> the 8-slot raid-target board as `{ [mark] = guidToken }`, a mark with
    // nothing on it absent.
    //
    // **The board, not a scan of named units.** `GetRaidTargetIndex(unit)` answers the other
    // direction and can only report a mark on a unit some token already names; this is the
    // reference's own table, so a skull on a mob nobody has targeted is in it — which is most of
    // what marks are for.
    //
    // Absent rather than a zero GUID for an empty mark: a caller walks this with `pairs` or tests
    // `t[8]`, and `"0x0000000000000000"` is a string that passes both. The GUID spelling is the
    // one every other `compat/` verb writes, so a mark can be compared against a `UnitGUID`
    // return without converting.
    lua.globals().set(
        "GetRaidTargets",
        lua.create_function(|lua, ()| {
            let board = {
                let model = lua
                    .app_data_ref::<crate::script::Model>()
                    .expect("model app_data");
                model.party.raid_targets
            };
            let t = lua.create_table()?;
            for (i, guid) in board.into_iter().enumerate() {
                if guid != 0 {
                    t.set(i as i64 + 1, crate::script::guid_token(guid))?;
                }
            }
            Ok(t)
        })?,
    )?;

    // `LearnTalentRank(talentPage, talentIndex, rank)`: learn that talent up to `rank`.
    //
    // 1.12 has only `LearnTalent(tab, index)`, which learns the **next** rank — the server reads
    // the current one and adds one — so reaching a named rank means pressing it once per missing
    // rank. That is exactly what a player clicking the button does, and the server's own rules
    // (points available, prerequisites, the tier gate) apply to each press the same way.
    //
    // **The earlier reason for leaving this out was that the burst cannot be checked before it is
    // sent**, which is true and is not a reason to withhold it: the check that matters is the
    // server's, the client has never had another, and a refused press costs a red line. What this
    // *can* check locally is cheaper and worth doing — the talent's own current and maximum rank
    // are in the fed snapshot, so a call that asks for a rank already held queues nothing, and one
    // that asks past the maximum is clamped to it rather than sending presses the server will
    // refuse.
    //
    // No return value, as `LearnTalent` has none.
    lua.globals().set(
        "LearnTalentRank",
        lua.create_function(
            |lua, (page, index, rank): (Option<u32>, Option<u32>, Option<u32>)| {
                let (Some(page), Some(index), Some(rank)) = (page, index, rank) else {
                    return Ok(());
                };
                let mut model = lua
                    .app_data_mut::<crate::script::Model>()
                    .expect("model app_data");
                // The talent's own row, which is 1-based on both axes as `GetTalentInfo` is.
                let found = page
                    .checked_sub(1)
                    .and_then(|t| model.talents.talents.get(t as usize))
                    .and_then(|rows| index.checked_sub(1).and_then(|i| rows.get(i as usize)))
                    .map(|t| (t.rank, t.max_rank));
                let Some((have, max)) = found else {
                    return Ok(());
                };
                let want = rank.min(max);
                for _ in have..want {
                    model.talent_learns.push((page, index));
                }
                Ok(())
            },
        )?,
    )?;

    // `DisenchantAll(itemIdOrName | quality, [includeSoulbound])`: cast Disenchant on every
    // matching bag item, one after another.
    //
    // **The sequencer is `benilla-app`'s `spell/disenchant.rs`**, and the DLL specifies it
    // completely in its own strings — the quality keywords, every stop reason, and the three chat
    // lines, one of them as a Lua chunk. That module's header carries the lot.
    //
    // The argument is passed through as **text**, unparsed. Upstream's grammar is "a number is an
    // item id, `greens`/`blues`/`purples` are qualities and pipe-combine, anything else is a
    // name", and it is parsed once, app-side, where the bag walk that uses it lives.
    //
    // `includeSoulbound` is the second argument's own doc line, verbatim from the pool:
    // "optional number - pass 1 to include soulbound items (defaults to 0)". So `1` includes
    // them and anything else — including `true`, which a Lua caller might reach for — does not,
    // because the doc says *number*.
    //
    // No return value: upstream's is a slash command's worth of work, reported in chat.
    lua.globals().set(
        "DisenchantAll",
        lua.create_function(|lua, (filter, soulbound): (Option<Value>, Option<Value>)| {
            let filter = match filter {
                Some(Value::Integer(n)) => n.to_string(),
                Some(Value::Number(n)) => (n as i64).to_string(),
                Some(Value::String(s)) => s.to_str()?.to_string(),
                _ => return Ok(()),
            };
            let mut model = lua
                .app_data_mut::<crate::script::Model>()
                .expect("model app_data");
            model.disenchant_asks.push(crate::script::DisenchantAsk {
                filter,
                include_soulbound: matches!(soulbound, Some(Value::Integer(1)))
                    || matches!(soulbound, Some(Value::Number(n)) if n == 1.0),
            });
            Ok(())
        })?,
    )?;

    // ── nampower's explicit spell queue ───────────────────────────────────────────────────────
    //
    // `QueueSpellByName`, `QueueScript` and `ChannelStopCastingNextTick`. The slots, the window
    // and the pops are `benilla-app`'s `spell/queue.rs`, which also sets out the half of
    // upstream's queue that is **not** built: the one that intercepts every ordinary press. That
    // half changes how every key in the game feels and is governed by its own CVars, which stay
    // stored-only; this is the Lua surface, and a spell reaches a slot only because Lua asked.

    // `QueueSpellByName(name, [priority])`: remember a spell and send it when the client would
    // accept the press anyway.
    //
    // The **name** is carried through rather than resolved here: resolving one means the player's
    // book then the host's `Spell.dbc`, which is the same walk `CastSpellByName` already makes
    // app-side. Two resolvers could disagree about which rank "Fireball" means.
    //
    // `priority` is accepted and recorded. It orders *scripts* against each other; for a spell it
    // has nothing to order — the slot a spell lands in is decided by its own kind (on-swing,
    // non-GCD, normal), and there is one slot per kind, so there is never a choice to make between
    // two spells of the same kind. A second queue of one kind replaces the first, which is
    // upstream's own behaviour (its log line is `Replacing queued nonGcd spell X with Y`).
    lua.globals().set(
        "QueueSpellByName",
        lua.create_function(|lua, (name, priority): (Option<String>, Option<i64>)| {
            let Some(name) = name.filter(|n| !n.is_empty()) else {
                return Ok(());
            };
            let mut model = lua
                .app_data_mut::<crate::script::Model>()
                .expect("model app_data");
            model
                .queue_requests
                .push(crate::script::QueueRequest::Spell {
                    name,
                    priority: priority.unwrap_or(0),
                });
            Ok(())
        })?,
    )?;

    // `QueueScript("script", [priority])`: run a chunk once the queue has drained.
    //
    // `SuperCleveRoidMacros` uses it for exactly one thing — swapping a weapon after the cast in
    // flight finishes (`Core.lua:310-314`, `QueueScript('EquipItemByName("%s",%d)', 3)` with the
    // comment "Priority 3 = after queued spells") — so "after the queue" is the contract, and
    // ascending priority orders scripts among themselves.
    //
    // The chunk is a string of Lua, run at global scope by the app's drain, which is where the
    // queue's state lives. A syntax error is reported there, through the usual error path: this
    // verb cannot report it, because the chunk does not run until a later frame.
    lua.globals().set(
        "QueueScript",
        lua.create_function(|lua, (chunk, priority): (Option<String>, Option<i64>)| {
            let Some(chunk) = chunk.filter(|c| !c.is_empty()) else {
                return Ok(());
            };
            let mut model = lua
                .app_data_mut::<crate::script::Model>()
                .expect("model app_data");
            model
                .queue_requests
                .push(crate::script::QueueRequest::Script {
                    chunk,
                    priority: priority.unwrap_or(0),
                });
            Ok(())
        })?,
    )?;

    // `ChannelStopCastingNextTick()`: end the running channel on the **next** frame.
    //
    // Why a frame later matters, and why upstream spells the delay into the name: a macro that
    // stops its own channel and then casts something would, if the stop were immediate, send
    // `CMSG_CANCEL_CHANNELLING` and the next cast in one breath — and the server has not yet seen
    // the cancel when the cast arrives. One frame is enough ordering for the pair to land in
    // order, which is the whole trick.
    //
    // Counted rather than flagged so a double call is visible to the app as one request; it
    // cancels one channel either way.
    lua.globals().set(
        "ChannelStopCastingNextTick",
        lua.create_function(|lua, ()| {
            let mut model = lua
                .app_data_mut::<crate::script::Model>()
                .expect("model app_data");
            model.channel_stop_next_tick = model.channel_stop_next_tick.saturating_add(1);
            Ok(())
        })?,
    )?;

    // ── nampower's credential pair ────────────────────────────────────────────────────────────
    //
    // `EncryptPassword(password)` and `EncryptedServerLogin(username, encryptedPasswordBase64String)`.
    // Built on grom's explicit say-so; the scheme, and exactly what it does and does not protect,
    // is `benilla-app`'s `credential.rs`.
    //
    // **Both are registered by nampower under "Registering *Glue* Lua functions"** — the login
    // screen's VM — and this client has no glue Lua VM at all: login, character-select and
    // character-create are Rust, and the only glue files read are read as *data*
    // (`benilla-app`'s `autologin.rs` header sets that out at length). So there is no VM upstream
    // would have defined these in, and they are defined here, in the only one there is. That
    // changes what the second one can mean, and the deviation is stated at it rather than left to
    // be discovered.

    // `EncryptPassword(password)` -> the base64 blob, or nil.
    //
    // A pure function: it works the same wherever it is defined, so there is nothing to deviate
    // about. Two calls with one password answer **different** blobs (the nonce is fresh), which is
    // a property worth having — a stored blob does not leak "this is the same password as that
    // one" — and worth knowing, because a caller comparing two blobs for equality will be wrong.
    //
    // nil with no config home: there is nowhere to keep the key file, which is a hermetic capture
    // and not a state a player reaches.
    lua.globals().set(
        "EncryptPassword",
        lua.create_function(|lua, password: Option<String>| {
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            Ok(password.and_then(|p| {
                model
                    .password_encrypt_probe
                    .as_ref()
                    .and_then(|probe| probe(&p))
            }))
        })?,
    )?;

    // `EncryptedServerLogin(username, blob)`.
    //
    // **Upstream logs in; this remembers.** That is the deviation, and it is forced rather than
    // chosen: upstream's is a glue-screen verb that submits the login form, and in the only VM
    // this client has you are already in the world — there is no form, and "log in" is not a
    // thing that can happen. What the pair is *for* is a password kept on disk as a blob instead
    // of as itself, and the nearest thing this client can do with that is store the credential
    // for the next login, which is what `autologin.rs` drives.
    //
    // So: the username and the blob are queued, and `benilla-app`'s drain writes them into the
    // auto-login store — `enabled` on, the plaintext field **cleared**, the blob kept. The next
    // login screen refills from the blob through `AutoLogin::effective_password`.
    //
    // The blob is not validated here. It is validated at the drain, by decrypting it: a blob from
    // another machine or a tampered one is refused there with a line in the log, because that is
    // where the key is. Queueing it unconditionally keeps this side free of the key entirely.
    //
    // No return value, as upstream's has none: a login verb's answer is the screen's, and here
    // the answer is the next launch.
    lua.globals().set(
        "EncryptedServerLogin",
        lua.create_function(|lua, (user, blob): (Option<String>, Option<String>)| {
            let (Some(user), Some(blob)) = (user, blob) else {
                return Ok(());
            };
            let mut model = lua
                .app_data_mut::<crate::script::Model>()
                .expect("model app_data");
            model.credential_logins.push((user, blob));
            Ok(())
        })?,
    )?;

    // ── nampower's custom-file family ─────────────────────────────────────────────────────────
    //
    // Seven verbs that read, write and **execute** files: `WriteCustomFile`, `ReadCustomFile`,
    // `CustomFileExists`, `ImportFile`, `ExportFile`, `ExecuteCustomLuaFile`, `StartItemExport`.
    // Built on grom's explicit say-so, after a round where they were withheld and the reason
    // recorded — `docs/ADDON_COMPAT.md` carries both halves of that decision.
    //
    // **Every one of them goes through one fence, and the fence is app-side.**
    // `benilla-app`'s `local_state::custom_file_path` admits a single relative name whose every
    // component is an ordinary name, inside `benilla-config/CustomFiles/`, and refuses a leaf that
    // is already a symlink. nampower writes relative to the client's working directory — the
    // install root, which is read-only here — so a directory under the config folder is the
    // analogue, and a *subdirectory* rather than the config root because a verb that could create
    // `config.toml` or `autologin.toml` by name would let an addon rewrite the client's own
    // settings. That is a different power from "keep a file of your own", and it is not the one
    // being granted.
    //
    // A refused name is **nil**, not an error: the caller cannot tell a refused name from an
    // absent file, which is the right amount of information to hand back — the app logs which it
    // was.

    // `ReadCustomFile(filename)` and SuperWoW's own spelling `ImportFile(filename)`, which is the
    // same operation (upstream registers both; the usage strings differ only in the name). The
    // file's bytes as a Lua string, nil for a missing or refused one.
    //
    // Bytes, not validated UTF-8: a Lua string is a byte string, an addon may have written
    // anything, and `mlua`'s `create_string` takes bytes — so a file round-trips through
    // `ExportFile`/`ImportFile` whatever is in it.
    for name in ["ReadCustomFile", "ImportFile"] {
        lua.globals().set(
            name,
            lua.create_function(|lua, file: Option<String>| {
                let bytes = {
                    let model = lua
                        .app_data_ref::<crate::script::Model>()
                        .expect("model app_data");
                    file.and_then(|f| model.custom_files.as_ref().and_then(|a| (a.read)(&f)))
                };
                Ok(match bytes {
                    Some(b) => Value::String(lua.create_string(&b)?),
                    None => Value::Nil,
                })
            })?,
        )?;
    }

    // `WriteCustomFile(filename, content, [mode])` and `ExportFile(filename, text)`.
    //
    // `mode` is the one difference: `"a"` or `"append"` adds to the file, anything else (and
    // absent) replaces it. `ExportFile` has no mode argument in its own usage string, so it always
    // replaces — which is also what an export means.
    //
    // Both answer `1` on success and nil on failure, so a caller can tell a refused name from a
    // written file. Upstream's own return is undocumented; a verb that can fail and says nothing
    // is a verb whose caller cannot report the failure, and these can fail for a reason the
    // player can fix (a full disk, a name the fence refuses).
    for (name, forced) in [
        ("WriteCustomFile", None),
        ("ExportFile", Some(crate::script::CustomFileMode::Truncate)),
    ] {
        lua.globals().set(
            name,
            lua.create_function(
                move |lua,
                      (file, content, mode): (
                    Option<String>,
                    Option<mlua::String>,
                    Option<String>,
                )| {
                    let (Some(file), Some(content)) = (file, content) else {
                        return Ok(None::<i64>);
                    };
                    let mode = forced.unwrap_or_else(|| {
                        match mode.as_deref().map(str::to_ascii_lowercase).as_deref() {
                            Some("a" | "append") => crate::script::CustomFileMode::Append,
                            _ => crate::script::CustomFileMode::Truncate,
                        }
                    });
                    let model = lua
                        .app_data_ref::<crate::script::Model>()
                        .expect("model app_data");
                    let ok = model
                        .custom_files
                        .as_ref()
                        .is_some_and(|a| (a.write)(&file, &content.as_bytes(), mode));
                    Ok(ok.then_some(1i64))
                },
            )?,
        )?;
    }

    // `CustomFileExists(filename)` -> `1` or nil.
    //
    // `1`-or-nil rather than a Lua boolean, which is the shape every nampower predicate with a
    // documented return takes (`PlayerIsMoving`, `IsAuraHidden`) — upstream is not consistent
    // about this and both test truthy, so the house style here is the tie-breaker. A refused name
    // answers nil, same as an absent file: the caller is told "you cannot read this", which is
    // true either way.
    lua.globals().set(
        "CustomFileExists",
        lua.create_function(|lua, file: Option<String>| {
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            Ok(file
                .and_then(|f| model.custom_files.as_ref().map(|a| (a.exists)(&f)))
                .unwrap_or(false)
                .then_some(1i64))
        })?,
    )?;

    // `ExecuteCustomLuaFile(filename)`: load the file and run it as a chunk, in this VM, at global
    // scope — the same thing loading an addon file does.
    //
    // **The one verb in this family that is not just storage**, which is why its failure mode is
    // the loudest one available: a syntax error or a raise inside the chunk comes back as a Lua
    // error, so the caller's `pcall` sees it and an unguarded call reports it through the usual
    // error path. Returning nil instead would make a broken file indistinguishable from a missing
    // one, and this is the file where that distinction is worth the most.
    //
    // The chunk name is `@<filename>`, so a traceback points at the file the player wrote rather
    // than at a nameless chunk — the `@` prefix is Lua's own "this is a file name" marker.
    lua.globals().set(
        "ExecuteCustomLuaFile",
        lua.create_function(|lua, file: Option<String>| {
            let Some(file) = file else {
                return Ok(None::<i64>);
            };
            let bytes = {
                let model = lua
                    .app_data_ref::<crate::script::Model>()
                    .expect("model app_data");
                model.custom_files.as_ref().and_then(|a| (a.read)(&file))
            };
            let Some(bytes) = bytes else {
                return Ok(None);
            };
            lua.load(&bytes[..]).set_name(format!("@{file}")).exec()?;
            Ok(Some(1i64))
        })?,
    )?;

    // `StartItemExport()`: write what the item cache holds to `ItemExport.txt`, tab-separated,
    // one item per line with a header row.
    //
    // **A deviation worth stating.** Upstream's name says "start", and on the evidence of that
    // word it sweeps item ids off the server — this exports the rows the cache has already seen.
    // A sweep is a few thousand `CMSG_ITEM_QUERY_SINGLE`s at the realm, which is not something
    // this client should do because a Lua call asked it to; and the rows a player's own cache
    // holds are the ones their session actually touched, which is what an export is usually for.
    // So: no packets, no "start", and the file is written before the call returns. `1` on
    // success, nil if the file could not be written.
    lua.globals().set(
        "StartItemExport",
        lua.create_function(|lua, ()| {
            let mut out = String::from("itemId\tname\tquality\tclass\tsubclass\titemLevel\n");
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            let mut ids: Vec<u32> = model.item_templates.keys().copied().collect();
            ids.sort_unstable();
            for id in ids {
                let Some(t) = model.item_templates.get(&id) else {
                    continue;
                };
                // Tabs and newlines in a name would break the row shape; no 1.12 item has one,
                // and a realm that invents one gets a space rather than a broken file.
                let name: String = t
                    .name
                    .chars()
                    .map(|c| {
                        if c == '\t' || c == '\n' || c == '\r' {
                            ' '
                        } else {
                            c
                        }
                    })
                    .collect();
                out.push_str(&format!(
                    "{id}\t{name}\t{}\t{}\t{}\t{}\n",
                    t.quality, t.class, t.subclass, t.item_level
                ));
            }
            Ok(model
                .custom_files
                .as_ref()
                .is_some_and(|a| {
                    (a.write)(
                        "ItemExport.txt",
                        out.as_bytes(),
                        crate::script::CustomFileMode::Truncate,
                    )
                })
                .then_some(1i64))
        })?,
    )?;

    // `GetSpellNameAndRankForId(spellID)` -> name, rank. DoiteAuras' hardest-leaned-on nampower
    // call (18 sites): every aura it tracks by id resolves its label through this before falling
    // back to a 200-slot spellbook scan. Both values come off the same `Spell.dbc` display row
    // `GetSpellRecField` reads, so the two can never disagree. An id with no row answers nothing,
    // not an empty string, so the caller's `if name then` fallback still fires.
    lua.globals().set(
        "GetSpellNameAndRankForId",
        lua.create_function(|lua, spell_id: Option<u32>| {
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            let found = spell_id.and_then(|id| crate::script::spellbook::spell_display(&model, id));
            Ok(match found {
                Some(d) => (Some(d.name), Some(d.rank.unwrap_or_default())),
                None => (None, None),
            })
        })?,
    )?;

    // `GetSpellIdForName(name)` -> spellID, and `GetSpellSlotTypeIdForName(name)` -> slot,
    // bookType. The player's own book is the only name->id source this client has: `Spell.dbc` is
    // keyed by id, and a sweep of the whole table would answer with whichever rank happened to
    // sort first, for a spell the player may not even know. Both answer the **highest** rank
    // known, which is what naming a spell means everywhere else in this API — `CastSpellByName`
    // included.
    lua.globals().set(
        "GetSpellIdForName",
        lua.create_function(|lua, name: Option<String>| {
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            Ok(name.and_then(|name| {
                book_slots(&model)
                    .filter(|(_, _, s)| s.name == name)
                    .map(|(_, _, s)| s.spell_id)
                    .next_back()
            }))
        })?,
    )?;

    lua.globals().set(
        "GetSpellSlotTypeIdForName",
        lua.create_function(|lua, name: Option<String>| {
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            let hit = name.and_then(|name| {
                book_slots(&model)
                    .filter(|(_, _, s)| s.name == name)
                    .map(|(i, book, _)| (i, book))
                    .next_back()
            });
            // The caller's gate is `slot > 0 and (bookType == "spell" or bookType == "pet")`, so
            // a miss has to answer nothing rather than slot 0 in a named book.
            Ok(match hit {
                Some((i, book)) => (Some(i), Some(book)),
                None => (None, None),
            })
        })?,
    )?;

    // `IsPassiveSpell(index, bookType)` -> 1 or nil, indexed the way `GetSpellName` is rather
    // than by id (DoiteAuras passes the pair straight through from its book walk, and notes in
    // its own comment that it is unsure of the signature — this is the one it calls with). 1.12
    // has no such global of its own; the passive bit is `SPELL_ATTR_PASSIVE`, already carried on
    // every book slot for the grayed name the spellbook draws.
    lua.globals().set(
        "IsPassiveSpell",
        lua.create_function(|lua, (index, book): (Option<usize>, Option<String>)| {
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            let want = book.unwrap_or_else(|| "spell".to_string());
            let passive = index.is_some_and(|index| {
                book_slots(&model)
                    .any(|(i, b, s)| i == index && b.eq_ignore_ascii_case(&want) && s.passive)
            });
            Ok(passive.then_some(1u32))
        })?,
    )?;

    // `GetSpellDuration(spellID[, ignoreModifiers])` -> ms. Upstream: the channel length for a
    // channelled spell, the first aura effect's length otherwise; 0 for a spell with no duration,
    // nil for an id that is not a spell. The number is `SpellDuration.dbc`'s, through the same
    // reader that answers nampower's `SPELL_START_*` `arg7` ([`ui_cast_events::aura_duration_ms`]),
    // so the event and the query can never disagree.
    //
    // `ignoreModifiers` is accepted and ignored, which costs nothing here: it asks for the *base*
    // duration, and the base is all this client has — `spell/mods.rs` stores the server's
    // `SPELLMOD_DURATION` cells but has no reader for them, so neither arm folds a talent in.
    lua.globals().set(
        "GetSpellDuration",
        lua.create_function(
            |lua, (spell_id, _ignore_modifiers): (Option<u32>, Option<mlua::Value>)| {
                let model = lua
                    .app_data_ref::<crate::script::Model>()
                    .expect("model app_data");
                let Some(id) = spell_id else {
                    return Ok(None);
                };
                // `None` only for an id no spell owns, as upstream spells it: a real spell whose
                // length this client cannot state answers 0, which the caller reads as "no duration"
                // and falls back on. Collapsing the two would make every unknown id look permanent.
                Ok(model
                    .spell_mechanic_probe
                    .as_ref()
                    .and_then(|probe| probe(id))
                    .map(|d| d.duration_ms))
            },
        )?,
    )?;

    // `GetPlayerAuraDuration(auraSlot)` -> spellID, durationMs, expirationTimeMs.
    //
    // The slot is the **raw 0-based** one (0..31 buffs, 32..47 debuffs), as upstream documents it
    // and as `SuperCleveRoidMacros/NampowerAPI.lua:3327-3333` reads it. That is deliberately not
    // `GetUnitField`'s numbering, which is 1-based: the two are different APIs with different
    // conventions, and matching them to each other would break both callers.
    //
    // Milliseconds on both numbers, and the expiration is on `GetTime()`'s clock — the same pair
    // `UnitBuff`'s duration path carries, scaled.
    lua.globals().set(
        "GetPlayerAuraDuration",
        lua.create_function(|lua, slot: Option<u32>| {
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            let Some(slot) = slot else {
                return Ok((None, None, None));
            };
            // An empty slot answers nothing at all: the consumer counts occupied slots by walking
            // 0..47 and testing `spellId and spellId > 0`.
            let ms = |secs: f64| (secs * 1000.0).max(0.0) as u32;
            // `AuraState::slot` is stored 1-based, the numbering `GetUnitField` reports; this
            // verb's argument is the raw 0-based one, so the two differ by exactly this step.
            let found = slot.checked_add(1).and_then(|want| {
                model
                    .auras
                    .get("player")
                    .and_then(|list| list.iter().find(|a| u32::from(a.slot) == want))
            });
            Ok(match found {
                Some(a) => (
                    Some(a.spell_id),
                    Some(ms(a.duration)),
                    Some(ms(a.expiration_time)),
                ),
                None => (None, None, None),
            })
        })?,
    )?;

    // `IsSpellUsable(spellID|name)` -> usable, oom and `IsSpellInRange(spellID|name[, unit])`.
    //
    // Both read the live map `ui_action::state`'s feed pushes, which is the reference's own usable
    // walk (`0x6e3d60`) and range verdict (`0x4e56f0`) — the same computation the action bar greys
    // its buttons with, so a spell on a bar and the same spell asked for here cannot disagree.
    //
    // **Only the player's own book answers**, which is upstream's stated contract ("nil on error
    // (spell not in spellbook)"). A name resolves through the book as `GetSpellIdForName` does,
    // highest rank first.
    //
    // Why these two matter more than a missing-global warning: DoiteAuras' `_SafeSpellUsable`
    // returns `1, 0` — usable, not out of power — when `IsSpellUsable` is absent, so every
    // usability condition passed and an aura gated on one showed **always**. Answering with the
    // wrong *shape* lands in the same place, which is what the return comment below is about.
    lua.globals().set(
        "IsSpellUsable",
        lua.create_function(|lua, ident: Option<mlua::Value>| {
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            let Some(found) = spell_ident(&model, ident.as_ref()).and_then(|id| {
                model
                    .spell_usable
                    .get(&id)
                    .copied()
                    .map(|u| (u.usable, u.out_of_power))
            }) else {
                return Ok((None, None));
            };
            // **1/0, and never nil for a spell the book knows.** Its callers switch on the
            // number, and one refuses a nil outright: `SuperCleveRoidMacros/Core.lua:1035`
            // has a branch labelled "IsSpellUsable returned 0 = wrong stance/form, not enough
            // power type", reading the value straight out of `pcall(IsSpellUsable, …)`, and
            // DoiteAuras' `_SafeSpellUsable` accepts an answer only `if ok and u ~= nil`
            // (`DoiteConditions.lua:970`). Handed nil it walked its fallback chain to
            // "treat as usable so icon doesn't die forever" (`:1022`), so **every** Usable-mode
            // aura lit on cooldown alone, with stance, rage, range and reagents ignored. 0 is
            // truthy in Lua, which would matter if a caller tested the value for truth; no caller
            // in the corpus does so unguarded: `AlternativeClassicActionBars/Button.lua:1907`
            // writes `elseif usable and usable ~= 0 then`, which is a line nobody writes against
            // a function that answers 1/nil — it is the clearest statement of the convention in
            // the corpus, and the rest compare `== 1`.
            //
            // The second return was already 0/1 rather than `IsUsableAction`'s 1/nil, so this
            // makes the pair one convention instead of two.
            Ok((Some(u32::from(found.0)), Some(u32::from(found.1))))
        })?,
    )?;

    lua.globals().set(
        "IsSpellInRange",
        lua.create_function(
            |lua, (ident, unit): (Option<mlua::Value>, Option<String>)| {
                let model = lua
                    .app_data_ref::<crate::script::Model>()
                    .expect("model app_data");
                // The feed measures against the **current target**, as the action bar's own range
                // light does. A caller naming any other unit gets nil rather than the target's
                // answer wearing another unit's name — upstream defaults the argument to "target",
                // and that default is the case this can answer honestly.
                let asked = unit.unwrap_or_else(|| "target".to_string());
                if !model
                    .unit(&asked)
                    .zip(model.unit("target"))
                    .is_some_and(|(a, b)| a.guid != 0 && a.guid == b.guid)
                {
                    return Ok(None);
                }
                Ok(spell_ident(&model, ident.as_ref())
                    .and_then(|id| model.spell_usable.get(&id))
                    .and_then(|u| u.in_range)
                    .map(u32::from))
            },
        )?,
    )?;

    // `GetAmmo()` -> ammoItemID, totalCount. The equipped ammo slot is the doll's slot 0, whose
    // `count` the app already sums across the bags (quivers included) for the low-ammo alert, so
    // this is the same total the reference's own counter shows. Empty answers nothing, not 0 —
    // upstream's wrapper documents "(or nil, nil if unavailable)".
    lua.globals().set(
        "GetAmmo",
        lua.create_function(|lua, ()| {
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            Ok(match model.inventory_slots[0].as_ref() {
                Some(a) if a.item_id != 0 => (Some(a.item_id), Some(a.count)),
                _ => (None, None),
            })
        })?,
    )?;

    // `GetItemSpell(itemID)` -> spellName, spellRank: the item's **Use:** spell, which is what the
    // caller is really asking ("does this item do something when clicked"). Triggers 0 and 5 are
    // the two "Use:" spellings in the wire data; an equip or proc spell (1, 2) is deliberately not
    // answered, or DoiteAuras would read every stat trinket as an activatable.
    lua.globals().set(
        "GetItemSpell",
        lua.create_function(|lua, item_id: Option<u32>| {
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            let found = item_id
                .and_then(|id| model.item_templates.get(&id))
                .and_then(|v| {
                    v.spell_triggers
                        .iter()
                        .find(|&&(trigger, spell, _)| matches!(trigger, 0 | 5) && spell != 0)
                })
                .and_then(|&(_, spell, _)| crate::script::spellbook::spell_display(&model, spell));
            Ok(match found {
                Some(d) => (Some(d.name), Some(d.rank.unwrap_or_default())),
                None => (None, None),
            })
        })?,
    )?;

    // ── the item-cache and equipment getters (v2.14+/v2.18+) ────────────────────────────────
    //
    // Field names, slot numbering and messages here are read off the installed `nampower.dll`
    // itself, not inferred: its own usage strings say `GetEquippedItem(unitStr, slot)` and
    // **"Slot must be a number between 1 and 19"**, so the slot band is 1.12's own
    // `GetInventoryItemLink` numbering (1 Head … 19 Tabard) and `NampowerAPI.lua`'s `slot - 1` in
    // `IsItemInSlot` is that shim's bug, not the contract. The record's keys are the DLL's string
    // pool in order. "Item not found in DBCache" is its miss, which is this model's
    // `item_templates` — the same cache `GetItemInfo` reads, with the same ask-on-miss.
    lua.globals().set(
        "GetEquippedItem",
        lua.create_function(|lua, (unit, slot): (Option<String>, Option<Value>)| {
            let slot = equipped_slot_arg(&slot)?;
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            let token = inv_token(&model, unit);
            match model.inv_slot(&token, slot).filter(|v| v.item_id != 0) {
                Some(view) => Ok(Value::Table(equipped_table(lua, &view)?)),
                None => Ok(Value::Nil),
            }
        })?,
    )?;

    // `GetEquippedItems([unitStr])` -> a table keyed by the same 1..19 slots, empty slots absent.
    lua.globals().set(
        "GetEquippedItems",
        lua.create_function(|lua, unit: Option<String>| {
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            let token = inv_token(&model, unit);
            let out = lua.create_table()?;
            for slot in 1..=EQUIPPED_SLOT_MAX {
                if let Some(view) = model.inv_slot(&token, slot).filter(|v| v.item_id != 0) {
                    out.set(slot, equipped_table(lua, &view)?)?;
                }
            }
            Ok(out)
        })?,
    )?;

    // `GetItemLevel(itemId)` (v2.14+) -> the cache row's `ItemLevel`. No 1.12 binding answers it:
    // `GetItemInfo`'s fourth value is the *required* level, and later clients are the ones that
    // insert `itemLevel` there. BetterCharacterPanel's whole item-level column is this call.
    lua.globals().set(
        "GetItemLevel",
        lua.create_function(|lua, item_id: Option<u32>| Ok(item_record(lua, item_id)?.item_level))?,
    )?;

    // `GetItemStats(itemId, [copy])` -> the cache row as a table. `copy` is accepted and ignored:
    // it asks nampower not to hand back its reused table, and every call here builds a fresh one.
    lua.globals().set(
        "GetItemStats",
        lua.create_function(|lua, (item_id, _copy): (Option<u32>, Option<Value>)| {
            item_stats_table(lua, &item_record(lua, item_id)?)
        })?,
    )?;

    // `GetItemStatsField(itemId, fieldName, [copy])` -> one field of that table: nil for a name
    // this client has no number for (the omissions are listed on [`item_stats_table`]), and a
    // raise for an item the cache has never seen, as [`item_record`] explains.
    lua.globals().set(
        "GetItemStatsField",
        lua.create_function(
            |lua, (item_id, field, _copy): (Option<u32>, Option<String>, Option<Value>)| {
                let record = item_record(lua, item_id)?;
                let Some(field) = field else {
                    return Ok(Value::Nil);
                };
                item_stats_table(lua, &record)?.get::<Value>(field)
            },
        )?,
    )?;

    // `GetSpellIconTexture(spellIconID)` -> the icon's MPQ path. The pair's other half: a caller
    // reads `GetSpellRecField(id, "spellIconID")` and resolves it here, which is how an addon
    // draws an icon for a spell the player does not know (and so has no spellbook slot to read a
    // texture from). The argument is a `SpellIcon.dbc` row id, **not** a spell id.
    lua.globals().set(
        "GetSpellIconTexture",
        lua.create_function(|lua, icon_id: Option<u32>| {
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            Ok(icon_id
                .filter(|&id| id != 0)
                .and_then(|id| model.spell_icon_probe.as_ref().and_then(|probe| probe(id))))
        })?,
    )?;

    // `CancelPlayerAuraSpellId(spellId, [ignoreMissing])` and `CancelPlayerAuraSlot(auraSlot)`
    // (v2.35+): the two ways to drop one of the player's own auras without first finding its
    // 1-based buff index, which is what stock `CancelPlayerBuff` demands and what makes it awkward
    // from a macro. Both queue the spell id onto the same `CMSG_CANCEL_AURA` queue
    // `CancelPlayerBuff` and `CancelUnitBuff` use, so the three cannot disagree.
    //
    // `auraSlot` is the **raw 0-based** descriptor slot, as upstream states and as the buff and
    // debuff events report it — not the Lua index. `AuraState::slot` is that number.
    //
    // No return value on any path, as `CancelPlayerBuff` has none, and a missing aura is a silent
    // no-op whatever `ignoreMissing` says: the flag asks upstream not to complain, and there is
    // nothing here that would have complained. Accepted and ignored rather than refused, so a
    // caller passing it is not surprised.
    lua.globals().set(
        "CancelPlayerAuraSpellId",
        lua.create_function(
            |lua, (spell_id, _ignore_missing): (Option<u32>, Option<Value>)| {
                let Some(spell_id) = spell_id.filter(|&id| id != 0) else {
                    return Ok(());
                };
                let mut model = lua
                    .app_data_mut::<crate::script::Model>()
                    .expect("model app_data");
                if model
                    .auras
                    .get("player")
                    .is_some_and(|l| l.iter().any(|a| a.spell_id == spell_id && a.cancelable))
                {
                    model.cancel_aura_requests.push(spell_id);
                }
                Ok(())
            },
        )?,
    )?;

    lua.globals().set(
        "CancelPlayerAuraSlot",
        lua.create_function(|lua, aura_slot: Option<u32>| {
            let Some(aura_slot) = aura_slot else {
                return Ok(());
            };
            let mut model = lua
                .app_data_mut::<crate::script::Model>()
                .expect("model app_data");
            let found = model.auras.get("player").and_then(|l| {
                l.iter()
                    .find(|a| u32::from(a.slot) == aura_slot && a.cancelable)
                    .map(|a| a.spell_id)
            });
            if let Some(spell_id) = found {
                model.cancel_aura_requests.push(spell_id);
            }
            Ok(())
        })?,
    )?;

    // `CastSpellNoQueue(spellId, spellBook [, unit])` (v3.1+) and `CastSpellByNameNoQueue(name
    // [, unit])` (v2.0+): cast without entering nampower's spell queue.
    //
    // There is a queue to bypass now (`benilla-app`'s `spell/np_press.rs`), and these take the
    // ladder entry that skips it: a press from here is sent or refused on the spot, never held.
    // That is the whole reason upstream publishes the pair — a macro that has already decided
    // *when* to cast does not want the client deciding to cast later instead.
    //
    // Unlike stock `CastSpell`, the first argument is a **spell id**, not a book slot — upstream's
    // whole reason for the function. The id goes on the same queue `CastSpell` fills, so a cast
    // from here and one from a bar are the same send. `"mouseover"` routes to the mouseover queue
    // SuperWoW's `CastSpellByName(name, "CLICK")` already uses; any other token takes the
    // current-selection path, which is what our `CastSpellByName` does with a token today — no
    // new deviation, and `docs/ADDON_COMPAT.md` has the row.
    for name in ["CastSpellNoQueue", "CastSpellByNameNoQueue"] {
        let by_name = name == "CastSpellByNameNoQueue";
        lua.globals().set(
            name,
            lua.create_function(move |lua, (first, second, third): (Value, Value, Value)| {
                let mut model = lua
                    .app_data_mut::<crate::script::Model>()
                    .expect("model app_data");
                // `CastSpellByNameNoQueue(name, unit)` puts the unit second;
                // `CastSpellNoQueue(id, book, unit)` third.
                let unit = if by_name { &second } else { &third };
                let mouseover = matches!(unit, Value::String(s)
                    if s.to_str().ok().as_deref() == Some("mouseover"));
                // `spell_ident` is the number-or-name resolver every other verb in this file
                // uses, so a name here resolves exactly as `IsSpellUsable`'s does: through the
                // player's own book, highest rank first.
                let spell_id = spell_ident(&model, Some(&first));
                if let Some(spell_id) = spell_id.filter(|&id| id != 0) {
                    if mouseover {
                        // The mouseover path commits straight at the hovered unit without
                        // running the ladder at all, so there is no queue there to bypass.
                        model.mouseover_spell_casts.push(spell_id);
                    } else {
                        model.no_queue_spell_casts.push(spell_id);
                    }
                }
                Ok(())
            })?,
        )?;
    }

    // `UseItemIdOrName(itemIdOrName)` (v2.14+): use the first bag slot holding that item, through
    // the same queue `UseContainerItem` fills, so the cursor and repair-mode rules the stock verb
    // applies are not bypassed. Nothing carried is a silent no-op — the consumer's macro is
    // allowed to name an item the player does not have.
    lua.globals().set(
        "UseItemIdOrName",
        lua.create_function(|lua, ident: Option<Value>| {
            let found = {
                let model = lua
                    .app_data_ref::<crate::script::Model>()
                    .expect("model app_data");
                find_bag_slot(&model, ident.as_ref())
            };
            if let Some((bag, slot)) = found {
                let use_item: mlua::Function = lua.globals().get("UseContainerItem")?;
                use_item.call::<()>((bag, slot))?;
            }
            Ok(())
        })?,
    )?;

    // `FindPlayerItemSlot(itemIdOrName)` (v2.14+) -> `bag, slot`, or nil. Bag `0` is the backpack
    // and `1..4` the equipped bags, which is `GetContainerItemInfo`'s own numbering.
    //
    // Ascending bag then ascending slot, which is the order the reference's own auto-store search
    // walks (`0x4f8030`) and so the order a player reads their bags in: two stacks of the same
    // item answer the first, not an arbitrary one. A number argument is an item id; a string is
    // matched against the slot's name, case-insensitively, because the consumer passes whatever
    // the macro said and 1.12 item names are display strings.
    lua.globals().set(
        "FindPlayerItemSlot",
        lua.create_function(|lua, ident: Option<Value>| {
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            Ok(match find_bag_slot(&model, ident.as_ref()) {
                Some((bag, slot)) => (Some(bag), Some(slot)),
                None => (None, None),
            })
        })?,
    )?;

    // `GetBagItem(bagIndex, slot)` -> that slot as a table, nil for an empty or unknown one, in
    // [`bag_slot_table`]'s key names — which are the DLL's own, not a set derived from
    // `GetContainerItemInfo`'s returns. `GetItemStats(itemId)` beside it is the whole cache row,
    // so this deliberately does not re-derive template fields it would have to guess at.
    lua.globals().set(
        "GetBagItem",
        lua.create_function(|lua, (bag, slot): (Option<i64>, Option<u32>)| {
            let (Some(bag), Some(slot)) = (bag, slot) else {
                return Ok(Value::Nil);
            };
            let found = {
                let model = lua
                    .app_data_ref::<crate::script::Model>()
                    .expect("model app_data");
                model
                    .containers
                    .get(&bag)
                    .and_then(|c| c.slots.get(&slot))
                    .filter(|s| s.item_id != 0)
                    .cloned()
            };
            let Some(s) = found else {
                return Ok(Value::Nil);
            };
            Ok(Value::Table(bag_slot_table(lua, bag, slot, &s)?))
        })?,
    )?;

    // `GetBagItems()` -> every occupied bag slot at once, as `{ [bagIndex] = { [slot] = row } }`.
    // DoiteAuras asks for the whole picture seven times over and walks it exactly that way —
    // `bags[b]`, then `for bslot, itemInfo in pairs(bagData)`, reading `itemInfo.itemId` and
    // `itemInfo.stackCount` (`Modules/DoiteConditions.lua:1262-1300`,
    // `DoiteAuras.lua:952`/`:996`, `Modules/DoiteEdit.lua:5951`/`:7368`). It is also why that
    // addon can answer "do I have this item" without 100 `GetContainerItemInfo` calls per
    // condition evaluation.
    //
    // **Empty slots are absent, and an empty bag with them.** A nil value in a Lua table *is*
    // absence, and every consumer here iterates with `pairs` rather than counting to
    // `GetContainerNumSlots` — so a bag of nils would make `pairs` yield nothing useful and an
    // explicit `false` would make `itemInfo.itemId` raise. A bag the player does not have is
    // absent for the same reason.
    lua.globals().set(
        "GetBagItems",
        lua.create_function(|lua, ()| {
            let out = lua.create_table()?;
            let bags: Vec<(i64, Vec<(u32, crate::script::ContainerSlot)>)> = {
                let model = lua
                    .app_data_ref::<crate::script::Model>()
                    .expect("model app_data");
                (0i64..=4)
                    .filter_map(|bag| {
                        let c = model.containers.get(&bag)?;
                        let mut slots: Vec<(u32, crate::script::ContainerSlot)> = c
                            .slots
                            .iter()
                            .filter(|(_, s)| s.item_id != 0)
                            .map(|(slot, s)| (*slot, s.clone()))
                            .collect();
                        // Ascending slot, which costs nothing and makes a `pairs` walk's order
                        // reproducible for anything that logs or diffs it.
                        slots.sort_unstable_by_key(|(slot, _)| *slot);
                        (!slots.is_empty()).then_some((bag, slots))
                    })
                    .collect()
            };
            for (bag, slots) in bags {
                let t = lua.create_table()?;
                for (slot, s) in slots {
                    t.set(slot, bag_slot_table(lua, bag, slot, &s)?)?;
                }
                out.set(bag, t)?;
            }
            Ok(out)
        })?,
    )?;

    // `GetSpellIdCooldown(spellId)` and `GetItemIdCooldown(itemIdOrName)` (both v2.18+) -> one
    // [`cooldown_table`], never a triple.
    //
    // **The shape was wrong here, and the addon layer is what says so.**
    // `API.GetSpellCooldownInfo` and `API.GetItemCooldownInfo` *return these calls directly*
    // (`NampowerAPI.lua:1950`, `:2035`) and their callers index the result —
    // `cd.gcdCategoryRemainingMs` is the primary path of `API.GetGCDRemainingMs`, which the
    // `[gcd]` and `[nogcd]` macro conditionals divide by 1000. A `start, duration, enable`
    // triple makes that `(0.0).gcdCategoryRemainingMs`, which raises. The twenty key names are
    // the DLL's own; see `cooldown_table`.
    //
    // A spell outside the player's book, or an item not carried, answers a **cold table** rather
    // than nil: the wrappers' own no-native fallback builds `{ isOnCooldown = 0,
    // cooldownRemainingMs = 0 }`, so a table is the shape the consumer is written for, and an
    // absent record and a lapsed one are the same answer to the question asked.
    //
    // The reach is the player's book and the player's bags, which is narrower than upstream's —
    // it reads the client's whole `SpellHistory`, where this reads the per-slot legs the
    // spellbook and bag feeds already carry. For a spell the player has not learnt that is the
    // same answer either way (no record), and the one consumer here asks about a book spell by
    // construction: `API.GetGCDRemainingMs` probes with `GetSpellName(1, BOOKTYPE_SPELL)`.
    lua.globals().set(
        "GetSpellIdCooldown",
        lua.create_function(|lua, spell_id: Option<u32>| {
            let now: f64 = lua.globals().get("__benilla_now").unwrap_or(0.0);
            let legs = {
                let model = lua
                    .app_data_ref::<crate::script::Model>()
                    .expect("model app_data");
                spell_id
                    .filter(|&id| id != 0)
                    .and_then(|id| {
                        model
                            .spellbook
                            .slots
                            .iter()
                            .chain(model.pet_book.slots.iter())
                            .find(|s| s.spell_id == id)
                    })
                    .map(|s| s.cooldown_legs)
                    .unwrap_or_default()
            };
            Ok(Value::Table(cooldown_table(lua, &legs, now, None)?))
        })?,
    )?;
    lua.globals().set(
        "GetItemIdCooldown",
        lua.create_function(|lua, item_id: Option<Value>| {
            let now: f64 = lua.globals().get("__benilla_now").unwrap_or(0.0);
            let found = {
                let model = lua
                    .app_data_ref::<crate::script::Model>()
                    .expect("model app_data");
                find_bag_slot(&model, item_id.as_ref()).and_then(|(bag, slot)| {
                    model
                        .containers
                        .get(&bag)
                        .and_then(|c| c.slots.get(&slot))
                        .map(|s| (s.cooldown_legs, s.item_id, s.use_spell_id))
                })
            };
            let (legs, item, use_spell) = found.unwrap_or_default();
            Ok(Value::Table(cooldown_table(
                lua,
                &legs,
                now,
                Some((item, (use_spell != 0).then_some(use_spell))),
            )?))
        })?,
    )?;

    // `GetItemIconTexture(displayInfoId)`: the icon of an `ItemDisplayInfo` row, as an
    // extensionless `Interface\Icons\…` path. The exact sibling of `GetSpellIconTexture` above —
    // **both take a raw DBC row id, not the id of the thing that points at the row.**
    //
    // The argument is the `displayInfoID` an item's cache row carries, which a caller reaches with
    // `GetItemStatsField(itemId, "displayInfoID")`; the DLL's own usage string says so
    // (`Usage: GetItemIconTexture(displayInfoId)`), and `SuperCleveRoidMacros` keeps the two hops
    // apart in exactly that shape: `API.GetItemIconTexture(displayInfoId)` is a pass-through, and
    // the item-keyed convenience is a *different* wrapper above it,
    // `API.GetItemIconTextureByItemId(itemId)`, which looks the display id up first
    // (`NampowerAPI.lua:2648` and `:2665`).
    //
    // An id with no row is nil — a gap in the data, not an error in the call. Nothing is asked of
    // the item cache here at all, so there is no "Item not found in DBCache" raise and no stat ask
    // recorded: a display id is not an item id, and treating one as the other is how this verb
    // read until the DLL's usage strings were compared against it.
    lua.globals().set(
        "GetItemIconTexture",
        lua.create_function(|lua, display_id: Option<u32>| {
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            Ok(display_id
                .filter(|&id| id != 0)
                .and_then(|id| model.item_icon_probe.as_ref().and_then(|probe| probe(id))))
        })?,
    )?;

    // `GetTrinketCooldown(slot|itemIdOrName)` -> the same [`cooldown_table`] the two id-keyed
    // cooldown verbs answer, for whichever trinket the argument names.
    //
    // `1` and `2` are the trinket *slots*, which is what the usage string's `slot|itemIdOrName`
    // means and the numbering `GetTrinkets()` beside it keys its two rows on; anything else is an
    // item id or a name, matched against the two equipped slots. A number of 1 or 2 is therefore
    // a slot and never an item id — no real item has either id, so the overload is unambiguous in
    // practice as well as by the usage string.
    //
    // The legs come off the doll feed, which keys its query on the (use spell, item entry) pair
    // exactly as the bag feed does — so a trinket a player carries a second copy of in a bag reads
    // one cooldown through both verbs.
    lua.globals().set(
        "GetTrinketCooldown",
        lua.create_function(|lua, ident: Option<Value>| {
            let now: f64 = lua.globals().get("__benilla_now").unwrap_or(0.0);
            let found = {
                let model = lua
                    .app_data_ref::<crate::script::Model>()
                    .expect("model app_data");
                trinket_slot(&model, ident.as_ref())
            };
            let (legs, item, use_spell) = found.map_or_else(Default::default, |v| {
                (v.cooldown_legs, v.item_id, v.use_spell_id)
            });
            Ok(Value::Table(cooldown_table(
                lua,
                &legs,
                now,
                Some((item, (use_spell != 0).then_some(use_spell))),
            )?))
        })?,
    )?;

    // `UseTrinket(slot|itemIdOrName, [target])`: the same argument grammar, through the stock
    // `UseInventoryItem` so the send, the self-cast flag and the bind confirmation are the ones
    // every other item use goes through. `UseItemIdOrName` beside it is the bag-slot sibling.
    //
    // `target` is accepted and ignored, as `UseItemIdOrName`'s is: 1.12's `UseInventoryItem` takes
    // a self-cast flag and not a unit, and the cast's target is resolved from the spell's own
    // constraints at the send (`spell/cast_target.rs`). Refusing the argument would be worse —
    // the caller passes whatever the macro said.
    lua.globals().set(
        "UseTrinket",
        lua.create_function(|lua, (ident, _target): (Option<Value>, Option<Value>)| {
            let slot = {
                let model = lua
                    .app_data_ref::<crate::script::Model>()
                    .expect("model app_data");
                trinket_slot_index(&model, ident.as_ref())
            };
            if let Some(slot) = slot {
                let use_item: mlua::Function = lua.globals().get("UseInventoryItem")?;
                use_item.call::<()>(slot)?;
            }
            Ok(())
        })?,
    )?;

    // `GetTrinkets()` (v2.14+) -> the two trinket slots as a table keyed `1` and `2`, the same
    // row shape `GetEquippedItem` hands back, with an empty slot absent rather than nil-valued
    // (a nil value in a Lua table *is* absence, and `SuperCleveRoidMacros` walks it with `for i =
    // 1, 2 do if t[i] then`). Slots 13 and 14, the reference's `INVSLOT_TRINKET1`/`2`.
    lua.globals().set(
        "GetTrinkets",
        lua.create_function(|lua, ()| {
            let t = lua.create_table()?;
            {
                let model = lua
                    .app_data_ref::<crate::script::Model>()
                    .expect("model app_data");
                let token = inv_token(&model, None);
                for (i, slot) in [TRINKET_SLOTS[0], TRINKET_SLOTS[1]].into_iter().enumerate() {
                    if let Some(view) = model.inv_slot(&token, slot).filter(|v| v.item_id != 0) {
                        t.set(i as i64 + 1, equipped_table(lua, &view)?)?;
                    }
                }
            }
            Ok(t)
        })?,
    )?;

    // `GetSpellModifiers(spellId, modifierType)` -> `flat, percent, hasModifier`. The DLL's own
    // usage string enumerates all 26 modifier types it accepts — `0=DAMAGE, 1=DURATION,
    // 2=THREAT, 3=ATTACK_POWER, 4=CHARGES, 5=RANGE, 6=RADIUS, 7=CRITICAL_CHANCE, 8=ALL_EFFECTS,
    // 9=NOT_LOSE_CASTING_TIME, 10=CASTING_TIME, 11=COOLDOWN, 12=SPEED, 14=COST,
    // 15=CRIT_DAMAGE_BONUS, 16=RESIST_MISS_CHANCE, 17=JUMP_TARGETS, 18=CHANCE_OF_SUCCESS,
    // 19=ACTIVATION_TIME, 20=EFFECT_PAST_FIRST, 21=CASTING_TIME_OLD, 22=DOT, 23=HASTE,
    // 24=SPELL_BONUS_DAMAGE, 27=MULTIPLE_VALUE, 28=RESIST_DISPEL_CHANCE` — which is the same
    // `SpellModOp` space `benilla-app`'s `spell/mods.rs` stores all 29 of, and the same numbers
    // `SuperCleveRoidMacros` mirrors as `API.MODIFIER_*` constants (`NampowerAPI.lua:2491-2517`).
    //
    // `percent` is the **final multiplier**, not a delta: the consumer's own comment says so
    // ("Nampower returns percent as final multiplier (90 = 90% of original, not -10% change)",
    // `Utility.lua:6932`) and it multiplies by `percent / 100`. That is exactly the number the
    // reference's reader produces, which adds the `+100` once at `0x6e6bb4`.
    //
    // **`hasModifier` is the whole point of the third return.** `0, 0, 0` and "a modifier whose
    // sums happen to be zero" are different answers, and the consumer tests the flag before
    // touching either number (`if not hasModifier or (flat == 0 and percent == 0) then return
    // nil end`). Answering `0, 100, 0` for an unmodified spell would be the trap `spell/mods.rs`
    // names at its own reader: a bare pair zeroes — or here, *multiplies by zero* — every spell
    // no talent touches.
    //
    // 1.12 has no way to ask: the tables are written by `SMSG_SET_FLAT_SPELL_MODIFIER` and read
    // only inside the client's own cost and duration arithmetic, with no binding at all. The fold
    // runs in `spell/mods.rs`'s one reader through `Model::spell_modifier_probe`, so this cannot
    // disagree with the mana cost the action bar greys a button on.
    lua.globals().set(
        "GetSpellModifiers",
        lua.create_function(|lua, (spell_id, op): (Option<u32>, Option<u32>)| {
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            let found = spell_id
                .filter(|&id| id != 0)
                .zip(op.and_then(|o| u8::try_from(o).ok()))
                .and_then(|(id, op)| {
                    model
                        .spell_modifier_probe
                        .as_ref()
                        .and_then(|probe| probe(id, op))
                });
            Ok(match found {
                Some((flat, pct)) => (flat, pct, 1),
                None => (0, 0, 0),
            })
        })?,
    )?;

    // ── nampower's own cast state: `GetCurrentCastingInfo` and `GetCastInfo` ──────────────────
    //
    // The two most-called nampower functions in grom's corpus, and the pair every other cast
    // question there goes through: `SuperCleveRoidMacros`' `UpdateCastingState()` reads both and
    // nothing else (`Init.lua:80-118`), and its `[casting]`, `[channeling]`, `[onswing]`,
    // `[gcd]`/`[nogcd]` macro conditionals read what that function wrote.
    //
    // Both answer out of `model.self_cast`, pushed once per tick by `benilla-app`'s
    // `ui_self_cast.rs` from the reference's own cast globals — none of which is descriptor data,
    // and none of which 1.12's Lua can reach by any other route.

    // `GetCurrentCastingInfo()` -> `castId, visId, autoId, casting, channeling, onswing,
    // autoattack`. Seven returns, every one a **number**: the three ids are 0 when nothing is in
    // that slot and the four flags are 1 or 0, which is the shape every call site destructures
    // (`local castId, visId, autoId, casting, channeling, onswing, autoattack =
    // GetCurrentCastingInfo()`, `Init.lua:82`).
    //
    // Flags as 0 and not nil, which is the one place this family departs from the `1`-or-nil
    // house style of `PlayerIsMoving` above: the consumer tests `casting == 1` and
    // `onswing == 1`, so either spelling works for it — but it also *prints* and compares these,
    // and upstream returns a number per column because it is pushing the client's own words. Nil
    // would also make the trailing columns ambiguous, since a trailing nil in Lua is
    // indistinguishable from an absent return.
    //
    // `castId` is a **spell id** despite its name: the inflight slot `0xceca88`. Two independent
    // call sites read it as one (`Init.lua:89` assigns it to `CurrentSpell.castingSpellId`;
    // `Core.lua:5427-5433` hands it to `C_Spell.GetSpellName`). `GetCastInfo`'s table below
    // carries `castId` *and* `spellId` as separate columns, and there that first one really is a
    // counter — the same upstream name for two different numbers, which is why both are spelled
    // out here.
    lua.globals().set(
        "GetCurrentCastingInfo",
        lua.create_function(|lua, ()| {
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            let c = model.self_cast;
            Ok((
                i64::from(c.inflight_spell),
                i64::from(c.visual_spell),
                i64::from(c.auto_repeat_spell),
                i64::from(c.casting),
                i64::from(c.channeling),
                i64::from(c.on_swing),
                i64::from(c.auto_attack),
            ))
        })?,
    )?;

    // `GetCastInfo()` -> one table, or **nil** when no cast or channel is running. Its ten keys
    // are the DLL's own, read off the string pool in table order (`0xa8854`, see
    // `docs/ADDON_COMPAT.md`): `castId`, `spellId`, `guid`, `castType`, `castStartS`,
    // `castEndS`, `castRemainingMs`, `castDurationMs`, `gcdEndS`, `gcdRemainingMs`.
    //
    // **nil is the contract, not a shortfall.** `API.IsCasting()` is `GetCastInfo() ~= nil`
    // (`NampowerAPI.lua:1888`) and `API.GetGCDRemainingMs` falls through to
    // `GetSpellIdCooldown` when this answers nil, with its own comment saying why ("works after
    // instant casts"). So an instant's GCD is deliberately *not* reported here: there is no cast,
    // and inventing a cast-shaped table around a bare GCD would make `IsCasting()` true for a
    // second and a half after every instant.
    //
    // The timing columns come from the player's own cast window — the one
    // `C_Spell.UnitCastingInfo("player")` reads, folded by `ui_cast_events.rs` off the same
    // packets — and the identity and GCD columns from this tick's `self_cast`. The feed that
    // pushes the snapshot declares itself after the drain that folds the window, so the two
    // halves of this table always describe the same cast.
    //
    // `castType` is `3` while the window is a channel and the commit's own type otherwise;
    // `guid` is the cast's effective target as a GUID token, the zero token when it had none.
    lua.globals().set(
        "GetCastInfo",
        lua.create_function(|lua, ()| {
            let now: f64 = lua.globals().get("__benilla_now").unwrap_or(0.0);
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            // The cast first, then the channel: the two verbs behind these windows are disjoint,
            // so at most one of them answers.
            let Some(w) = model
                .unit_cast("player", false)
                .or_else(|| model.unit_cast("player", true))
            else {
                return Ok(Value::Nil);
            };
            let c = model.self_cast;
            let ms = |secs: f64| (secs * 1000.0).max(0.0).round();
            let t = lua.create_table()?;
            t.set("castId", i64::from(c.cast_id))?;
            t.set("spellId", i64::from(w.spell_id))?;
            t.set("guid", crate::script::guid_token(c.target_guid))?;
            t.set("castType", i64::from(c.cast_type))?;
            t.set("castStartS", w.start)?;
            t.set("castEndS", w.end)?;
            t.set("castRemainingMs", ms(w.end - now))?;
            // The window's own span, pushback included: upstream's `castDurationMs` is the cast's
            // length as it now stands, and `UnitCastingInfo`'s 11th return reports the pushback
            // separately for a caller that wants the undisturbed one.
            t.set("castDurationMs", ms(w.end - w.start))?;
            t.set("gcdEndS", c.gcd_end)?;
            t.set(
                "gcdRemainingMs",
                if c.gcd_end > 0.0 {
                    ms(c.gcd_end - now)
                } else {
                    0.0
                },
            )?;
            Ok(Value::Table(t))
        })?,
    )?;

    // `PlayerIsMoving()` / `PlayerIsRooted()` / `PlayerIsSwimming()` (v2.36+): `1` or **nil**, as
    // upstream's own doc lines say ("Returns 1 if player is moving, nil if stationary"), not a
    // boolean — `SuperCleveRoidMacros` branches on truthiness, but an addon printing the value
    // would see `1` on the reference and `true` here.
    //
    // All three read the one per-tick posture snapshot `model.self_movement` already carries
    // (`compat/classic_api/state.rs` feeds the same struct), so none of them costs a new feed.
    // `PlayerIsSwimming` is `IsSwimming`'s bit under nampower's name and return shape; both exist
    // because both mods publish their own, and an addon feature-detects whichever it was written
    // against.
    for (name, read) in [
        ("PlayerIsMoving", 0usize),
        ("PlayerIsRooted", 1),
        ("PlayerIsSwimming", 2),
    ] {
        lua.globals().set(
            name,
            lua.create_function(move |lua, ()| {
                let model = lua
                    .app_data_ref::<crate::script::Model>()
                    .expect("model app_data");
                let m = model.self_movement;
                let set = match read {
                    0 => m.moving,
                    1 => m.rooted,
                    _ => m.swimming,
                };
                Ok(set.then_some(1i64))
            })?,
        )?;
    }

    // `IsAuraHidden(spellId)` (v3.3+): `1` when that spell's aura is kept out of the Lua aura
    // functions, nil otherwise — upstream's own wording, and the same wording as the `luaSlot` of
    // `0` the buff/debuff events report for such an aura.
    //
    // Answered from `SpellLookup::hidden_aura`, which is `benilla-app`'s own
    // `ui_aura::shown_in_aura_ui` predicate inverted, so this cannot disagree with the aura lists
    // an addon reads beside it. An unknown spell id is **nil**, not `1`: "not hidden" is the
    // honest answer about an aura this client knows nothing about, and the aura lists treat a
    // catalog miss the same way — they show it.
    lua.globals().set(
        "IsAuraHidden",
        lua.create_function(|lua, spell_id: Option<u32>| {
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            Ok(spell_id
                .filter(|&id| id != 0)
                .and_then(|id| model.spell_probe.as_ref().and_then(|probe| probe(id)))
                .is_some_and(|d| d.hidden_aura)
                .then_some(1i64))
        })?,
    )?;

    lua.globals().set(
        "GetUnitGUID",
        lua.create_function(|lua, token: Option<String>| {
            let model = lua
                .app_data_ref::<crate::script::Model>()
                .expect("model app_data");
            Ok(token
                .as_deref()
                .and_then(|t| model.unit(t))
                .filter(|u| u.guid != 0)
                .map(|u| crate::script::unit::guid_token(u.guid)))
        })?,
    )
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    /// The two aura cancels reach the same `CMSG_CANCEL_AURA` queue `CancelPlayerBuff` does — one
    /// by spell id, one by the **raw 0-based** descriptor slot the buff events report — and both
    /// refuse an aura the client would not let the player cancel.
    #[test]
    fn the_aura_cancels_queue_the_same_send_as_cancelplayerbuff() {
        let mut s = UiScript::new().unwrap();
        let aura = |spell_id: u32, slot: u8, cancelable: bool| crate::script::AuraState {
            spell_id,
            slot,
            cancelable,
            helpful: true,
            count: 1,
            ..Default::default()
        };
        s.set_auras(
            "player",
            Some(vec![aura(100, 3, true), aura(200, 7, false)]),
        );

        s.run("CancelPlayerAuraSpellId(100)").unwrap();
        assert_eq!(s.take_cancel_aura_requests(), vec![100]);

        // Not cancelable, not carried, and nonsense ids are all silent no-ops.
        s.run("CancelPlayerAuraSpellId(200)").unwrap();
        s.run("CancelPlayerAuraSpellId(999)").unwrap();
        s.run("CancelPlayerAuraSpellId(0)").unwrap();
        s.run("CancelPlayerAuraSpellId()").unwrap();
        assert!(s.take_cancel_aura_requests().is_empty());

        // The slot is raw, not the Lua index: aura 100 sits at slot 3, index 1.
        s.run("CancelPlayerAuraSlot(3)").unwrap();
        assert_eq!(s.take_cancel_aura_requests(), vec![100]);
        s.run("CancelPlayerAuraSlot(1)").unwrap();
        s.run("CancelPlayerAuraSlot(7)").unwrap();
        assert!(
            s.take_cancel_aura_requests().is_empty(),
            "slot 1 holds nothing and slot 7's aura is not cancelable"
        );

        // `ignoreMissing` is accepted and changes nothing: there is nothing here to complain.
        s.run("CancelPlayerAuraSpellId(100, 1)").unwrap();
        assert_eq!(s.take_cancel_aura_requests(), vec![100]);
    }

    /// The `*NoQueue` pair takes a **spell id** where stock `CastSpell` takes a book slot — the
    /// whole reason upstream has them — and reaches the **no-queue** drain, so the app sends it
    /// through the ladder entry that skips nampower's press queue (`benilla-app`'s
    /// `spell/np_press.rs`). `"mouseover"` routes to the mouseover queue, which commits straight
    /// at the hovered unit and so has no queue to bypass in the first place.
    #[test]
    fn the_no_queue_casts_push_a_spell_id_onto_the_no_queue_drain() {
        let mut s = UiScript::new().unwrap();
        s.set_spellbook(crate::script::SpellBookState {
            tabs: Vec::new(),
            slots: vec![crate::script::SpellSlotView {
                spell_id: 133,
                name: "Fireball".into(),
                rank: Some("Rank 1".into()),
                ..Default::default()
            }],
        });

        s.run("CastSpellNoQueue(133, 1)").unwrap();
        assert_eq!(s.take_no_queue_spell_casts(), vec![133]);
        assert!(
            s.take_spell_casts().is_empty(),
            "and NOT the ordinary queue: a press the app would be free to hold is exactly what \
             this verb exists to avoid"
        );

        // An id the book does not carry: `spell_ident` answers for ids directly, as upstream's
        // "cast by spell ID" says, so this is a send and not a refusal.
        s.run("CastSpellNoQueue(4242, 1)").unwrap();
        assert_eq!(s.take_no_queue_spell_casts(), vec![4242]);

        s.run(r#"CastSpellByNameNoQueue("Fireball")"#).unwrap();
        assert_eq!(s.take_no_queue_spell_casts(), vec![133]);

        // The unit is third for the id form and second for the name form.
        s.run(r#"CastSpellNoQueue(133, 1, "mouseover")"#).unwrap();
        assert!(s.take_no_queue_spell_casts().is_empty());
        assert_eq!(s.take_mouseover_spell_casts(), vec![133]);
        s.run(r#"CastSpellByNameNoQueue("Fireball", "mouseover")"#)
            .unwrap();
        assert!(s.take_no_queue_spell_casts().is_empty());
        assert_eq!(s.take_mouseover_spell_casts(), vec![133]);

        // A name nothing answers for, and no argument at all, are silent.
        s.run(r#"CastSpellByNameNoQueue("Nothing At All")"#)
            .unwrap();
        s.run("CastSpellNoQueue()").unwrap();
        assert!(s.take_no_queue_spell_casts().is_empty());
    }

    /// The bag group — `FindPlayerItemSlot`, `GetBagItem`, `GetItemIdCooldown` — shares one
    /// lookup, so the three cannot disagree about *which* of two identical stacks they mean: the
    /// first, reading bags and slots ascending, as the reference's own auto-store search does.
    #[test]
    fn the_bag_group_finds_the_first_stack_and_agrees_about_which() {
        let mut s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<(Option<i64>, Option<u32>)>("return FindPlayerItemSlot(1234)")
                .unwrap(),
            (None, None),
            "no containers fed yet"
        );

        // Two stacks of 1234: backpack slot 5 and bag 2 slot 1. The backpack one must win.
        let slot = |item_id: u32, count: u32| crate::script::ContainerSlot {
            item_id,
            count,
            ..Default::default()
        };
        for (bag, slots) in [
            (0i64, vec![(5u32, slot(1234, 3)), (9, slot(555, 1))]),
            (1, vec![]),
            (2, vec![(1, slot(1234, 20))]),
            (3, vec![]),
            (4, vec![]),
        ] {
            s.set_container(
                bag,
                Some(crate::script::ContainerState {
                    name: None,
                    num_slots: 16,
                    slots: slots.into_iter().collect(),
                }),
            );
        }
        assert_eq!(
            s.eval::<(Option<i64>, Option<u32>)>("return FindPlayerItemSlot(1234)")
                .unwrap(),
            (Some(0), Some(5))
        );
        assert_eq!(
            s.eval::<(Option<i64>, Option<u32>)>("return FindPlayerItemSlot(555)")
                .unwrap(),
            (Some(0), Some(9))
        );
        assert_eq!(
            s.eval::<(Option<i64>, Option<u32>)>("return FindPlayerItemSlot(4242)")
                .unwrap(),
            (None, None),
            "not carried"
        );

        // `GetBagItem` reports the slot it was asked about, not the found one, under the DLL's
        // own key names — `stackCount` and `bagIndex`/`slotIndex`, never `count`/`bag`/`slot`.
        // Asserted by name because that is the whole contract: a caller reading `.stackCount`
        // off a row that spells it `count` gets nil and no error.
        assert_eq!(
            s.eval::<(u32, i64, u32)>(
                r#"local r = GetBagItem(2, 1) return r.stackCount, r.bagIndex, r.slotIndex"#
            )
            .unwrap(),
            (20, 2, 1)
        );
        assert_eq!(
            s.eval::<u32>(r#"return GetBagItem(0, 5).itemId"#).unwrap(),
            1234
        );
        assert!(
            s.eval::<Option<u32>>(r#"return GetBagItem(2, 1).count"#)
                .unwrap()
                .is_none(),
            "`count` is this client's own `GetContainerItemInfo` spelling, not nampower's — a \
             row carrying keys the real DLL has not got would let an addon written here break on \
             a real install"
        );
        assert!(s
            .eval::<Option<mlua::Value>>("return GetBagItem(0, 7)")
            .unwrap()
            .is_none_or(|v| v.is_nil()));

        // `GetBagItems()` is the same rows in one walk, keyed bag then slot, with empty slots and
        // empty bags **absent** — DoiteAuras iterates both levels with `pairs`.
        assert_eq!(
            s.eval::<(u32, u32, u32)>(
                "local b = GetBagItems() \
                 return b[0][5].itemId, b[0][9].itemId, b[2][1].stackCount"
            )
            .unwrap(),
            (1234, 555, 20)
        );
        assert_eq!(
            s.eval::<Vec<i64>>(
                "local out = {} for bag in pairs(GetBagItems()) do table.insert(out, bag) end \
                 table.sort(out) return out"
            )
            .unwrap(),
            vec![0, 2],
            "bags 1, 3 and 4 are empty, so they are not there at all"
        );
        assert_eq!(
            s.eval::<i64>("local n = 0 for _ in pairs(GetBagItems()[0]) do n = n + 1 end return n")
                .unwrap(),
            2,
            "two occupied slots in the backpack, and nothing for the other fourteen"
        );
        // DoiteAuras' own walk (`DoiteConditions.lua:1266-1300`), looking for item 555 by id.
        assert_eq!(
            s.eval::<(i64, i64, i64)>(
                r#"
                local bags, found, fb, fs = GetBagItems(), 0, -1, -1
                local b = 0
                while b <= 4 do
                  local bagData = bags[b]
                  if bagData then
                    for bslot, itemInfo in pairs(bagData) do
                      if itemInfo and itemInfo.itemId == 555 then
                        found = found + (tonumber(itemInfo.stackCount) or 1)
                        if fb < 0 then fb, fs = b, bslot end
                      end
                    end
                  end
                  b = b + 1
                end
                return found, fb, fs
                "#
            )
            .unwrap(),
            (1, 0, 9)
        );

        // A cold item answers a cold **table**, not nil and not a triple: the wrappers return
        // this call's result directly and their callers index it.
        for call in ["GetItemIdCooldown(1234)", "GetItemIdCooldown(4242)"] {
            assert_eq!(
                s.eval::<(i64, f64, f64)>(&format!(
                    "local c = {call} \
                     return c.isOnCooldown, c.cooldownRemainingMs, c.gcdCategoryRemainingMs"
                ))
                .unwrap(),
                (0, 0.0, 0.0),
                "{call} — not carried reads cold, as an absent slot does"
            );
        }
    }

    /// `GetItemIconTexture(displayInfoId)` reads an `ItemDisplayInfo` row id, **not** an item id:
    /// the DLL's own usage string says so, and the addon layer keeps the item-keyed hop in a
    /// separate wrapper of its own (`API.GetItemIconTextureByItemId`). An id with no row is nil.
    ///
    /// The literals matter: `7777` is a display id the probe answers for, and `123` is an item id
    /// whose display id is `7777`. Passing the *item* id must answer nothing — that is the whole
    /// bug this test pins, and it is why the item cache is populated here at all.
    #[test]
    fn get_item_icon_texture_reads_a_display_row_not_an_item() {
        let mut s = UiScript::new().unwrap();
        s.set_item_icon_probe(Box::new(|display_id| {
            (display_id == 7777).then(|| "Interface\\Icons\\INV_Sword_04".to_string())
        }));
        s.set_item_template(
            123,
            crate::script::ItemTemplateView {
                display_info_id: 7777,
                ..Default::default()
            },
        );

        assert_eq!(
            s.eval::<Option<String>>("return GetItemIconTexture(7777)")
                .unwrap(),
            Some("Interface\\Icons\\INV_Sword_04".to_string()),
            "the display row id is the argument"
        );
        // The item id that points *at* that row is not the argument, and asking with one answers
        // nothing rather than quietly resolving it: `GetItemIconTextureByItemId` is the caller's
        // own hop, and an item cache is not consulted here at all.
        for call in [
            "GetItemIconTexture(123)",
            "GetItemIconTexture(4242)",
            "GetItemIconTexture(0)",
            "GetItemIconTexture()",
        ] {
            assert_eq!(
                s.eval::<Option<String>>(&format!("return {call}")).unwrap(),
                None,
                "{call}"
            );
        }
    }

    /// `GetSpellIdCooldown` and `GetItemIdCooldown` answer a **table**, and the twenty keys are
    /// asserted by name through `SuperCleveRoidMacros`' own wrappers — which return these calls'
    /// results *directly* (`NampowerAPI.lua:1950`, `:2035`) and whose callers then index them.
    ///
    /// This is the round-trip that was broken: a `start, duration, enable` triple made
    /// `API.GetGCDRemainingMs`'s primary path `(0.0).gcdCategoryRemainingMs`, which raises.
    #[test]
    fn the_cooldown_tables_carry_three_legs_and_a_folded_answer() {
        let mut s = UiScript::new().unwrap();
        s.set_now(100.0);
        // `NampowerAPI.lua:1898-1921`'s GCD probe, reduced to its native path.
        s.run(
            r#"
            function GetGCDRemainingMs()
              local cd = GetSpellIdCooldown(_gcdProbeSpellId)
              if cd and cd.gcdCategoryRemainingMs and cd.gcdCategoryRemainingMs > 0 then
                return cd.gcdCategoryRemainingMs
              end
              return 0
            end
            _gcdProbeSpellId = 133
            "#,
        )
        .unwrap();

        // Nothing fed: a cold table, so the probe reads 0 rather than raising.
        assert_eq!(s.eval::<f64>("return GetGCDRemainingMs()").unwrap(), 0.0);
        assert_eq!(
            s.eval::<(i64, i64, i64, i64)>(
                "local c = GetSpellIdCooldown(133) \
                 return c.isOnCooldown, c.isOnIndividualCooldown, c.isOnCategoryCooldown, \
                 c.isOnGcdCategoryCooldown"
            )
            .unwrap(),
            (0, 0, 0, 0)
        );

        // Fireball: no cooldown of its own, the ordinary 1.5 s GCD under category 133, armed at
        // t=99.4 so 900 ms of it is left at t=100.
        s.set_spellbook(crate::script::SpellBookState {
            slots: vec![crate::script::SpellSlotView {
                spell_id: 133,
                name: "Fireball".into(),
                cooldown: Some((99_400, 1_500, true)),
                cooldown_legs: crate::script::CooldownLegsView {
                    individual: None,
                    category_id: 0,
                    category: None,
                    gcd_category_id: 133,
                    gcd: Some((99_400, 1_500, true)),
                },
                ..Default::default()
            }],
            ..Default::default()
        });
        assert_eq!(
            s.eval::<f64>("return GetGCDRemainingMs()").unwrap(),
            900.0,
            "the one live consumer's primary path, which it then divides by 1000"
        );
        assert_eq!(
            s.eval::<(i64, f64, i64, f64, f64, i64)>(
                "local c = GetSpellIdCooldown(133) \
                 return c.isOnCooldown, c.cooldownRemainingMs, c.gcdCategoryId, \
                 c.gcdCategoryStartS, c.gcdCategoryDurationMs, c.isOnGcdCategoryCooldown"
            )
            .unwrap(),
            (1, 900.0, 133, 99.4, 1_500.0, 1),
            "the folded answer is the longest leg; the GCD leg carries its own category id, a \
             start in GetTime SECONDS and a duration in MILLISECONDS, which is the mixed-unit \
             table upstream really hands back"
        );
        assert_eq!(
            s.eval::<(i64, f64)>(
                "local c = GetSpellIdCooldown(133) \
                 return c.isOnIndividualCooldown, c.individualRemainingMs"
            )
            .unwrap(),
            (0, 0.0),
            "Fireball has no cooldown of its own — the leg is cold, not a copy of the folded one"
        );
        // A spell query carries none of the three item columns: an itemId of 0 on a spell's
        // table would read as a real item.
        assert!(s
            .eval::<Option<i64>>("return GetSpellIdCooldown(133).itemId")
            .unwrap()
            .is_none());

        // Past the end, the remainders floor at 0 and the flags clear, off `GetTime()` alone —
        // the feed pushes absolute starts and nothing per frame.
        s.set_now(101.5);
        assert_eq!(
            s.eval::<(i64, f64)>(
                "local c = GetSpellIdCooldown(133) \
                 return c.isOnCooldown, c.gcdCategoryRemainingMs"
            )
            .unwrap(),
            (0, 0.0)
        );

        // An item: the same table plus the three v2.23+ columns.
        s.set_now(100.0);
        s.set_container(
            0,
            Some(crate::script::ContainerState {
                name: None,
                num_slots: 16,
                slots: [(
                    1u32,
                    crate::script::ContainerSlot {
                        item_id: 13_444,
                        count: 1,
                        use_spell_id: 11_392,
                        cooldown_legs: crate::script::CooldownLegsView {
                            individual: Some((98_000, 120_000, true)),
                            category_id: 4,
                            category: Some((98_000, 30_000, true)),
                            gcd_category_id: 0,
                            gcd: None,
                        },
                        ..Default::default()
                    },
                )]
                .into_iter()
                .collect(),
            }),
        );
        assert_eq!(
            s.eval::<(i64, f64, f64, f64, i64, i64, i64)>(
                "local c = GetItemIdCooldown(13444) \
                 return c.isOnCooldown, c.cooldownRemainingMs, c.individualRemainingMs, \
                 c.categoryRemainingMs, c.categoryId, c.itemId, c.itemActiveSpellId"
            )
            .unwrap(),
            (1, 118_000.0, 118_000.0, 28_000.0, 4, 13_444, 11_392),
            "the two legs are reported apart and the folded answer is the longer"
        );
        assert_eq!(
            s.eval::<i64>("return GetItemIdCooldown(13444).itemHasActiveSpell")
                .unwrap(),
            1
        );
        // By name as well as by id, through the same `find_bag_slot` every verb here shares.
        s.set_item_template(
            13_444,
            crate::script::ItemTemplateView {
                name: "Major Fire Protection Potion".into(),
                ..Default::default()
            },
        );
        assert_eq!(
            s.eval::<f64>(
                r#"return GetItemIdCooldown("major fire protection potion").individualRemainingMs"#
            )
            .unwrap(),
            118_000.0
        );
    }

    /// `GetSpellModifiers(spellId, modifierType)` through `SuperCleveRoidMacros`' own wrapper,
    /// which is the only reader of it here. The third return is the point: the wrapper tests it
    /// before touching either number, and the duration path multiplies by `percent / 100`, so an
    /// unmodified spell answering `0, 0, 1` would make every debuff's duration zero.
    #[test]
    fn get_spell_modifiers_answers_a_pair_and_a_has_modifier_flag() {
        let mut s = UiScript::new().unwrap();
        // `NampowerAPI.lua:2520-2532` and `Utility.lua:6913-6946`, transcribed.
        s.run(
            r#"
            function GetModifiers(spellId, modifierType)
              if not GetSpellModifiers then return 0, 0, false end
              if not spellId or spellId == 0 then return 0, 0, false end
              local flat, percent, ret = GetSpellModifiers(spellId, modifierType)
              return flat or 0, percent or 0, ret and ret ~= 0
            end
            function ModifiedDuration(spellId, baseDuration)
              local flat, percent, hasModifier = GetModifiers(spellId, 1)
              if not hasModifier or (flat == 0 and percent == 0) then return nil end
              local modified = baseDuration + (flat or 0)
              if percent and percent ~= 0 then modified = modified * (percent / 100) end
              return modified
            end
            "#,
        )
        .unwrap();

        // No probe at all: the honest nothing, which the wrapper turns into "leave the duration
        // alone" rather than into a zero.
        assert_eq!(
            s.eval::<(i64, i64, i64)>("return GetSpellModifiers(1120, 1)")
                .unwrap(),
            (0, 0, 0)
        );
        assert!(s
            .eval::<Option<f64>>("return ModifiedDuration(1120, 18)")
            .unwrap()
            .is_none());

        // Improved Corruption-shaped: Drain Soul's duration unchanged, Corruption's cast time
        // cut. Only (1120, op 1) and (172, op 10) answer, so the gate is visible.
        s.set_spell_modifier_probe(Box::new(|spell_id, op| match (spell_id, op) {
            (1120, 1) => Some((6, 100)),
            (172, 10) => Some((0, 60)),
            _ => None,
        }));
        assert_eq!(
            s.eval::<(i64, i64, i64)>("return GetSpellModifiers(1120, 1)")
                .unwrap(),
            (6, 100, 1)
        );
        assert_eq!(
            s.eval::<f64>("return ModifiedDuration(1120, 18)").unwrap(),
            24.0,
            "flat first, then the percentage — and 100 is the identity multiplier, not a doubling"
        );
        assert_eq!(
            s.eval::<(i64, i64, i64)>("return GetSpellModifiers(172, 10)")
                .unwrap(),
            (0, 60, 1),
            "percent is the final multiplier: 60 means 60% of the original"
        );
        // A spell the probe has nothing for, and an op it has nothing for, both read as no
        // modifier rather than as a zeroing one.
        for call in [
            "GetSpellModifiers(172, 1)",
            "GetSpellModifiers(1120, 10)",
            "GetSpellModifiers(0, 1)",
            "GetSpellModifiers()",
        ] {
            assert_eq!(
                s.eval::<(i64, i64, i64)>(&format!("return {call}"))
                    .unwrap(),
                (0, 0, 0),
                "{call}"
            );
        }
    }

    /// nampower's three posture reads and `IsAuraHidden`, in the shapes its own doc lines give:
    /// `1` or **nil**, never a boolean. `SuperCleveRoidMacros`'s `NampowerAPI.lua` gates each on
    /// `HasFeature`, which checks the version *and* `_G[name] ~= nil`, so a wrong return shape
    /// would not stop it calling — it would just make the value print as `true`.
    #[test]
    fn the_posture_reads_answer_one_or_nil_and_follow_the_feed() {
        let mut s = UiScript::new().unwrap();
        // Nothing fed yet: the one frame before the posture feed's first run.
        for call in ["PlayerIsMoving()", "PlayerIsRooted()", "PlayerIsSwimming()"] {
            assert_eq!(
                s.eval::<Option<i64>>(&format!("return {call}")).unwrap(),
                None,
                "{call} before the first feed"
            );
        }

        s.set_self_movement(crate::script::SelfMovement {
            swimming: true,
            rooted: true,
            moving: false,
            ..Default::default()
        });
        assert_eq!(
            s.eval::<Option<i64>>("return PlayerIsSwimming()").unwrap(),
            Some(1)
        );
        assert_eq!(
            s.eval::<Option<i64>>("return PlayerIsRooted()").unwrap(),
            Some(1)
        );
        assert_eq!(
            s.eval::<Option<i64>>("return PlayerIsMoving()").unwrap(),
            None
        );

        // `IsSwimming` is ClassicAPI's name for the same bit; both mods publish one, and an addon
        // feature-detects whichever it was written against, so they must agree.
        assert!(s.eval::<bool>("return IsSwimming()").unwrap());

        s.set_self_movement(crate::script::SelfMovement {
            moving: true,
            ..Default::default()
        });
        assert_eq!(
            s.eval::<Option<i64>>("return PlayerIsMoving()").unwrap(),
            Some(1)
        );
        assert_eq!(
            s.eval::<Option<i64>>("return PlayerIsRooted()").unwrap(),
            None
        );
    }

    /// `IsAuraHidden` answers for the same auras the buff and debuff lists omit, and **nil** for a
    /// spell this client knows nothing about — "not hidden" is the honest answer there, and it is
    /// what the aura lists do with a catalog miss as well.
    #[test]
    fn is_aura_hidden_follows_the_aura_lists_own_predicate() {
        let mut s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<Option<i64>>("return IsAuraHidden(123)").unwrap(),
            None,
            "no probe at all"
        );
        s.set_spell_probe(Box::new(|id| {
            Some(crate::script::SpellLookup {
                on_next_swing: false,
                auto_repeat: false,
                resets_melee_swing: false,
                name: format!("Spell {id}"),
                rank: None,
                icon: None,
                reagents: Vec::new(),
                dispel: 0,
                hidden_aura: id == 999,
            })
        }));
        assert_eq!(
            s.eval::<Option<i64>>("return IsAuraHidden(999)").unwrap(),
            Some(1)
        );
        assert_eq!(
            s.eval::<Option<i64>>("return IsAuraHidden(123)").unwrap(),
            None
        );
        assert_eq!(
            s.eval::<Option<i64>>("return IsAuraHidden(0)").unwrap(),
            None,
            "id 0 is not a spell"
        );
        assert_eq!(
            s.eval::<Option<i64>>("return IsAuraHidden()").unwrap(),
            None
        );
    }

    /// BetterCharacterPanel's four reads, in its own shapes
    /// (`BetterCharacterPanel-lib.lua:93`, `:177`, `:193`, `:252`): the enchant check, the item
    /// level, the quality colour and the two-hand test. All four were dead — `GetEquippedItem` was
    /// nil (8 raises in one session of his log) and the other two silently failed inside the
    /// addon's own `pcall`s, so the panel showed no level, no colour and no missing-enchant
    /// warning.
    #[test]
    fn the_character_panels_four_item_reads_all_answer() {
        let mut s = UiScript::new().unwrap();
        let mut inv: crate::script::InventorySlots = Default::default();
        // Slot 16 is MainHand in the band nampower names 1..19, which is also `BS.MainHand`.
        inv[16] = Some(crate::script::InvSlotView {
            item_id: 12784,
            name: Some("Arcanite Reaper".into()),
            quality: 4,
            durability: Some((105, 120)),
            raw: crate::script::ItemRawFields {
                // Crusader, in the permanent slot.
                enchant_ids: [1900, 0, 0, 0, 0, 0, 0],
                ..Default::default()
            },
            ..Default::default()
        });
        // Slot 1 is Head: equipped, and deliberately unenchanted.
        inv[1] = Some(crate::script::InvSlotView {
            item_id: 16966,
            name: Some("Lionheart Helm".into()),
            quality: 4,
            ..Default::default()
        });
        s.set_inventory_slots(inv);
        s.set_item_template(
            12784,
            crate::script::ItemTemplateView {
                name: "Arcanite Reaper".into(),
                quality: 4,
                item_level: 63,
                inventory_type: 17, // INVTYPE_2HWEAPON, the addon's own test
                delay_ms: 3800,
                ..Default::default()
            },
        );

        // 1. the enchant check: the id, whatever `SpellItemEnchantment` calls it.
        assert_eq!(
            s.eval::<i64>(r#"return GetEquippedItem("player", 16).permanentEnchantId"#)
                .unwrap(),
            1900
        );
        assert_eq!(
            s.eval::<i64>(r#"return GetEquippedItem("player", 1).permanentEnchantId"#)
                .unwrap(),
            0,
            "an unenchanted slot answers 0, which is what the addon's `~= 0` tests"
        );
        // 2. the item level, which no 1.12 binding carries.
        assert_eq!(
            s.eval::<i64>(
                r#"local i = GetEquippedItem("player", 16) return GetItemLevel(i.itemId)"#
            )
            .unwrap(),
            63
        );
        // 3. the quality colour and 4. the two-hand test, both through `GetItemStatsField`.
        assert_eq!(
            s.eval::<i64>(r#"return GetItemStatsField(12784, "quality")"#)
                .unwrap(),
            4
        );
        assert!(s
            .eval::<bool>(r#"return GetItemStatsField(12784, "inventoryType") == 17"#)
            .unwrap());
        // The durability pair the panel's own bar reads, and a field this client has no number
        // for: absent, not invented.
        assert_eq!(
            s.eval::<String>(
                r#"local i = GetEquippedItem("player", 16)
                   return i.durability .. "/" .. i.maxDurability"#
            )
            .unwrap(),
            "105/120"
        );
        assert!(s
            .eval::<bool>(r#"return GetEquippedItem("player", 16).duration == nil"#)
            .unwrap());
        // An empty slot is nil, not an empty table: every caller tests `if not itemInfo then`.
        assert!(s
            .eval::<bool>(r#"return GetEquippedItem("player", 5) == nil"#)
            .unwrap());
        // And the plural, keyed by the same slots.
        assert_eq!(
            s.eval::<i64>(
                r#"local n = 0
                   for _ in pairs(GetEquippedItems("player")) do n = n + 1 end
                   return n"#
            )
            .unwrap(),
            2
        );
        assert!(s.take_errors().is_empty());
    }

    /// An id the cache has never seen raises the DLL's own `Item not found in DBCache`, which is
    /// what BetterCharacterPanel's `pcall` around these three getters is for — and the ask the
    /// miss records is what makes the next call answer.
    #[test]
    fn an_uncached_item_raises_the_dlls_own_miss_and_asks_for_the_row() {
        let mut s = UiScript::new().unwrap();
        for call in [
            "GetItemLevel(99999)",
            "GetItemStats(99999)",
            r#"GetItemStatsField(99999, "quality")"#,
        ] {
            let err = s.run(&format!("return {call}")).unwrap_err().to_string();
            assert!(err.contains("Item not found in DBCache"), "{call}: {err}");
        }
        // The addon's own guard shape: a raise reaches it as `false`, never as a broken panel.
        assert!(s
            .eval::<bool>("local ok = pcall(GetItemLevel, 99999) return ok == false")
            .unwrap());
        // Each miss asked for the row, so the answer makes the next call work.
        assert!(
            s.take_item_stat_asks().contains(&99999),
            "a miss must ask the server for the template"
        );
        s.set_item_template(
            99999,
            crate::script::ItemTemplateView {
                item_level: 42,
                ..Default::default()
            },
        );
        assert_eq!(s.eval::<i64>("return GetItemLevel(99999)").unwrap(), 42);
    }

    /// The DLL's own band and its own two messages. `NampowerAPI.lua`'s `IsItemInSlot` passes
    /// `slot - 1`, so slot 1 arrives as 0 — that raise is the shim's bug surfacing, and hiding it
    /// behind a nil would make the off-by-one invisible.
    #[test]
    fn the_slot_band_is_the_dlls_own_one_to_nineteen() {
        let s = UiScript::new().unwrap();
        for (call, want) in [
            (
                r#"GetEquippedItem("player", 0)"#,
                "Slot must be between 1 and 19",
            ),
            (
                r#"GetEquippedItem("player", 20)"#,
                "Slot must be between 1 and 19",
            ),
            (
                r#"GetEquippedItem("player", "head")"#,
                "Slot must be a number between 1 and 19",
            ),
            (
                r#"GetEquippedItem("player")"#,
                "Slot must be a number between 1 and 19",
            ),
        ] {
            let err = s.run(&format!("return {call}")).unwrap_err().to_string();
            assert!(err.contains(want), "{call}: wanted {want:?}, got {err}");
        }
        // In the band, with nothing equipped: nil, no raise.
        assert!(s
            .eval::<bool>(r#"return GetEquippedItem("player", 19) == nil"#)
            .unwrap());
    }

    /// The length comes off the same reader `SPELL_START_*`'s `arg7` uses, and keeps upstream's
    /// three-way answer: nil for an id that is not a spell, 0 for a spell this client cannot
    /// state a length for, the milliseconds otherwise. Collapsing the first two would make every
    /// unknown id look permanent to a tracker.
    #[test]
    fn spell_duration_tells_no_duration_apart_from_no_such_spell() {
        let mut s = UiScript::new().unwrap();
        let extras = |duration_ms: u32| crate::script::SpellDbcExtras {
            mechanic: 0,
            mechanic_name: None,
            effect_mechanics: [0; 3],
            mana_cost: 0,
            power_type: 0,
            duration_ms,
            icon_id: 0,
        };
        s.set_spell_mechanic_probe(Box::new(move |id| match id {
            // Battle Shout: two minutes.
            6673 => Some(extras(120_000)),
            // A real spell whose length this client will not state (permanent, or level-scaled).
            2457 => Some(extras(0)),
            _ => None,
        }));
        assert_eq!(
            s.eval::<u32>("return GetSpellDuration(6673)").unwrap(),
            120_000
        );
        assert_eq!(s.eval::<u32>("return GetSpellDuration(2457)").unwrap(), 0);
        assert!(s
            .eval::<bool>("return GetSpellDuration(999999) == nil")
            .unwrap());
        // The second argument asks for the base duration, which is all this client holds; it is
        // accepted rather than refused so the caller's two-arg form does not raise.
        assert_eq!(
            s.eval::<u32>("return GetSpellDuration(6673, 1)").unwrap(),
            120_000
        );
    }

    /// The raw 0-based slot, which is **not** `GetUnitField`'s 1-based numbering: upstream
    /// documents 0..31 as buffs and 32..47 as debuffs, and the consumer walks exactly those
    /// ranges counting slots where the first return is a spell id.
    #[test]
    fn player_aura_duration_reads_the_raw_zero_based_slot() {
        let mut s = UiScript::new().unwrap();
        let aura = |spell_id: u32, slot: u8, duration: f64, expiration_time: f64| {
            crate::script::AuraState {
                spell_id,
                slot,
                duration,
                expiration_time,
                helpful: slot <= 32,
                count: 1,
                ..Default::default()
            }
        };
        // 1-based slot 1 is raw 0; 1-based 33 is raw 32, the first debuff.
        s.set_auras(
            "player",
            Some(vec![
                aura(6673, 1, 120.0, 1_500.0),
                aura(589, 33, 18.0, 1_400.0),
            ]),
        );

        let buff: String = s
            .eval(
                "local id, dur, exp = GetPlayerAuraDuration(0) \
                 return id .. \"|\" .. dur .. \"|\" .. exp",
            )
            .unwrap();
        assert_eq!(buff, "6673|120000|1500000", "milliseconds on both numbers");

        let debuff: u32 = s.eval("return GetPlayerAuraDuration(32)").unwrap();
        assert_eq!(debuff, 589, "raw 32 is the first debuff, 1-based 33");

        // An empty slot answers nothing, which is how the consumer counts occupied ones.
        assert!(s
            .eval::<bool>("return GetPlayerAuraDuration(5) == nil")
            .unwrap());
        assert!(s
            .eval::<bool>("return GetPlayerAuraDuration(47) == nil")
            .unwrap());
    }

    /// `IsSpellUsable` answers the feed's pair as two numbers, 1/0 either side, never booleans
    /// and never nil for a spell the book knows — `0` is the answer the DLL's own callers switch
    /// on, and a nil is one of them (DoiteAuras) walking a fallback chain that ends in "usable".
    /// A spell outside the player's own book answers nothing at all, which is upstream's stated
    /// contract and the signal the caller's fallback waits for.
    #[test]
    fn spell_usable_answers_the_live_pair_and_nil_outside_the_book() {
        let mut s = UiScript::new().unwrap();
        s.set_spellbook(book());
        let u = |usable, out_of_power| crate::script::SpellUsable {
            usable,
            out_of_power,
            in_range: None,
        };
        s.set_spell_usable(
            [(6673, u(true, false)), (20252, u(false, true))]
                .into_iter()
                .collect(),
        );

        let fine: String = s
            .eval("local a, b = IsSpellUsable(6673) return tostring(a) .. \"|\" .. tostring(b)")
            .unwrap();
        assert_eq!(fine, "1|0", "usable, and not for want of power");
        let oom: String = s
            .eval("local a, b = IsSpellUsable(20252) return tostring(a) .. \"|\" .. tostring(b)")
            .unwrap();
        assert_eq!(oom, "0|1", "unusable, and the power gate is why");
        // The gate both callers put the answer through, quoted: DoiteAuras' `_SafeSpellUsable`
        // keeps a verdict only `if ok and u ~= nil` (`DoiteConditions.lua:970`), and a nil sent
        // it down a chain ending at "treat as usable so icon doesn't die forever".
        assert!(
            s.eval::<bool>("local ok, u = pcall(IsSpellUsable, 20252) return ok and u ~= nil")
                .unwrap(),
            "the callers' own accept test refuses our answer for an unusable spell"
        );
        // A name resolves through the book, highest rank first — rank 2 of Battle Shout.
        assert!(s
            .eval::<bool>("return IsSpellUsable(\"Battle Shout\") == nil")
            .unwrap());
        // ...and an id the feed has never seen is nil on both returns.
        assert!(s
            .eval::<bool>("local a, b = IsSpellUsable(999999) return a == nil and b == nil")
            .unwrap());
    }

    /// The range feed measures against the current target, so naming any other unit answers nil
    /// rather than quoting the target's distance under someone else's name.
    #[test]
    fn spell_in_range_answers_only_for_the_unit_it_measured() {
        let mut s = UiScript::new().unwrap();
        s.set_spellbook(book());
        s.set_spell_usable(
            [(
                20252,
                crate::script::SpellUsable {
                    usable: true,
                    out_of_power: false,
                    in_range: Some(true),
                },
            )]
            .into_iter()
            .collect(),
        );
        let unit = |guid: u64| crate::script::UnitState {
            guid,
            ..Default::default()
        };
        s.set_unit("target", Some(unit(0x1234)));
        s.set_unit("focus", Some(unit(0x9999)));

        assert_eq!(
            s.eval::<u32>("return IsSpellInRange(20252, \"target\")")
                .unwrap(),
            1
        );
        // The default argument is "target", as upstream's wrapper defaults it.
        assert_eq!(s.eval::<u32>("return IsSpellInRange(20252)").unwrap(), 1);
        assert!(
            s.eval::<bool>("return IsSpellInRange(20252, \"focus\") == nil")
                .unwrap(),
            "a unit the feed did not measure is nil, not the target's answer"
        );
    }

    /// A two-rank book with a pet spell beside it, the shape the index helpers are asked about.
    fn book() -> crate::script::spellbook::SpellBookState {
        use crate::script::spellbook::{SpellBookState, SpellSlotView};
        let slot = |spell_id: u32, name: &str, rank: &str, passive: bool| SpellSlotView {
            spell_id,
            name: name.into(),
            rank: Some(rank.into()),
            passive,
            ..Default::default()
        };
        SpellBookState {
            tabs: Vec::new(),
            slots: vec![
                slot(6673, "Battle Shout", "Rank 1", false),
                slot(5242, "Battle Shout", "Rank 2", false),
                slot(20252, "Intercept", "Rank 1", false),
                slot(2457, "Battle Stance", "Passive", true),
            ],
        }
    }

    /// Name and rank off one id, the pair DoiteAuras labels every tracked aura with.
    #[test]
    fn a_spell_id_answers_its_name_and_rank_together() {
        let mut s = UiScript::new().unwrap();
        s.set_spellbook(book());
        let got: String = s
            .eval(
                "local n, r = GetSpellNameAndRankForId(5242) return tostring(n) .. \"|\" .. tostring(r)",
            )
            .unwrap();
        assert_eq!(got, "Battle Shout|Rank 2");
        // An id the player has no row for answers nothing, so the caller's fallback still runs.
        let miss: bool = s
            .eval("return GetSpellNameAndRankForId(999999) == nil")
            .unwrap();
        assert!(miss, "no row is nil, not an empty string");
    }

    /// Naming a spell means its highest known rank, as it does for `CastSpellByName`.
    #[test]
    fn a_name_resolves_to_the_highest_rank_the_player_knows() {
        let mut s = UiScript::new().unwrap();
        s.set_spellbook(book());
        assert_eq!(
            s.eval::<u32>("return GetSpellIdForName(\"Battle Shout\")")
                .unwrap(),
            5242,
            "rank 2, not the rank 1 that sits earlier in the book"
        );
        let slot: String = s
            .eval(
                "local i, b = GetSpellSlotTypeIdForName(\"Battle Shout\") \
                 return tostring(i) .. \"|\" .. tostring(b)",
            )
            .unwrap();
        assert_eq!(slot, "2|spell", "1-based within its own book, and named");
    }

    /// The caller's gate is `slot and slot > 0 and (bookType == "spell" or bookType == "pet")`,
    /// so an unknown name has to answer nothing rather than slot 0 in a named book.
    #[test]
    fn an_unknown_name_answers_nothing_rather_than_a_zero_slot() {
        let mut s = UiScript::new().unwrap();
        s.set_spellbook(book());
        let both_nil: bool = s
            .eval(
                "local i, b = GetSpellSlotTypeIdForName(\"Not A Spell\") \
                 return i == nil and b == nil",
            )
            .unwrap();
        assert!(both_nil);
        assert!(s
            .eval::<bool>("return GetSpellIdForName(\"Not A Spell\") == nil")
            .unwrap());
    }

    /// `IsPassiveSpell` is indexed like `GetSpellName`, not by id, and answers 1 or nil.
    #[test]
    fn passive_is_answered_by_book_index_not_by_id() {
        let mut s = UiScript::new().unwrap();
        s.set_spellbook(book());
        assert_eq!(
            s.eval::<u32>("return IsPassiveSpell(4, \"spell\")")
                .unwrap(),
            1
        );
        assert!(s
            .eval::<bool>("return IsPassiveSpell(1, \"spell\") == nil")
            .unwrap());
        // The book name is part of the key: slot 4 of the pet book is not slot 4 of the player's.
        assert!(s
            .eval::<bool>("return IsPassiveSpell(4, \"pet\") == nil")
            .unwrap());
        // Out of range is nil, never a panic on the index.
        assert!(s
            .eval::<bool>("return IsPassiveSpell(99, \"spell\") == nil")
            .unwrap());
    }

    /// `GetUnitField`, in the shape its two consumers read. pfUI's `GetDebuffSlotMap`
    /// (`libs/libdebuff.lua:353-380`) is transcribed here, because a slot-keyed table is only
    /// correct relative to the loop that walks it: debuffs at **1-based 33..48**, and the stack
    /// count recovered as `(auraApplications[slot] or 0) + 1`.
    #[test]
    fn get_unit_field_answers_stable_one_based_slots_in_the_consumers_shape() {
        let mut s = UiScript::new().unwrap();
        let aura = |spell_id: u32, slot: u8, count: u8| crate::script::AuraState {
            spell_id,
            name: Some(format!("Spell{spell_id}")),
            count,
            helpful: slot < 32,
            slot,
            ..Default::default()
        };
        // Two debuffs with a GAP between them, which is the property the verb exists for: slot 35
        // staying 35 when slot 34 is empty is what a 1.12 compacted getter cannot express.
        s.set_auras(
            "target",
            Some(vec![
                aura(1715, 32, 1),  // -> 1-based 33
                aura(11198, 34, 3), // -> 1-based 35, three stacks
                aura(1126, 0, 1),   // a buff, 1-based slot 1
            ]),
        );
        s.set_unit(
            "target",
            crate::script::UnitState {
                exists: true,
                guid: 0x0000_0000_dead_beef,
                ..Default::default()
            }
            .into(),
        );

        // pfUI's own loop.
        s.run(
            r#"
            function SlotMap(unit)
                local auras = GetUnitField(unit, "aura")
                if not auras then return "NO TABLE" end
                local apps = GetUnitField(unit, "auraApplications")
                local out = {}
                for slot = 33, 48 do
                    local spellId = auras[slot]
                    if spellId and spellId > 0 then
                        local stacks = (apps and apps[slot] or 0) + 1
                        table.insert(out, slot .. ":" .. spellId .. "x" .. stacks)
                    end
                end
                return table.concat(out, " ")
            end
        "#,
        )
        .unwrap();

        assert_eq!(
            s.eval::<String>(r#"return SlotMap("target")"#).unwrap(),
            "33:1715x1 35:11198x3",
            "1-based slots, the gap preserved, and stacks recovered through the +1"
        );
        // The buff half lives below 33 and is untouched by that loop.
        assert_eq!(
            s.eval::<i64>(r#"return GetUnitField("target", "aura")[1]"#)
                .unwrap(),
            1126
        );
        // pfUI passes a raw GUID, DoiteAuras passes "player": both must resolve.
        assert_eq!(
            s.eval::<String>(r#"return SlotMap(UnitGUID("target"))"#)
                .unwrap(),
            "33:1715x1 35:11198x3",
            "a raw guid folds back to the token the aura map is keyed by"
        );
        // An unknown field answers nothing, never an empty table — which a caller would read as
        // "this unit has no auras".
        assert!(s
            .eval::<Option<mlua::Table>>(r#"return GetUnitField("target", "nope")"#)
            .unwrap()
            .is_none());
        assert!(s
            .eval::<Option<mlua::Table>>(r#"return GetUnitField("focus", "aura")"#)
            .unwrap()
            .is_none());
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }

    /// A unit with **no auras at all** answers an empty table, never nil. DoiteAuras indexes the
    /// result straight away — `auraSpellIds[i]`, then `auraStacks[i] + 1` — with no guard
    /// (`Modules/DoitePlayerAuras.lua:96-110`), so a nil raised the instant the player stood with
    /// nothing on them. Its own loop is transcribed here, because that is the code the shape has
    /// to satisfy.
    #[test]
    fn a_unit_with_no_auras_answers_an_empty_table_not_nil() {
        let mut s = UiScript::new().unwrap();
        s.set_unit(
            "player",
            crate::script::UnitState {
                exists: true,
                guid: 0x0000_0000_0000_0001,
                ..Default::default()
            }
            .into(),
        );
        // Known unit, no auras pushed at all.
        s.run(
            r#"
            function Sweep()
                local ids = GetUnitField("player", "aura")
                local apps = GetUnitField("player", "auraApplications")
                local n = 0
                for i = 1, 32 do
                    local spellId = ids[i]
                    if spellId and spellId ~= 0 then n = n + apps[i] + 1 end
                end
                return n
            end
        "#,
        )
        .unwrap();
        assert_eq!(
            s.eval::<i64>("return Sweep()").unwrap(),
            0,
            "the consumer's own loop must survive a buff-less player"
        );

        // An empty list pushed explicitly is the same answer.
        s.set_auras("player", Some(vec![]));
        assert_eq!(s.eval::<i64>("return Sweep()").unwrap(), 0);

        // Still nil for a unit this client does not know — pfUI's `if not auras` leg.
        assert!(s
            .eval::<Option<mlua::Table>>(r#"return GetUnitField("party3", "aura")"#)
            .unwrap()
            .is_none());
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }

    /// `GetSpellRecField`: the columns this client has, and **nil for the ones it does not** —
    /// asserted, because a plausible zero is worse than nothing here (DoiteAuras' Clearcasting
    /// The three queue verbs and `DisenchantAll`: what reaches the app, which is this side's whole
    /// job. The slots, the window and the sequencer are pinned in `benilla-app`'s
    /// `spell/queue.rs` and `spell/disenchant.rs`.
    #[test]
    fn the_queue_verbs_and_disenchant_all_pass_their_asks_through() {
        use crate::script::QueueRequest as Q;

        let mut s = UiScript::new().unwrap();

        // `QueueSpellByName` carries the **name**, unresolved: resolving it means the player's
        // book, which is the app's walk, and two resolvers could disagree about which rank
        // "Fireball" means.
        s.eval::<()>(r#"QueueSpellByName("Fireball")"#).unwrap();
        s.eval::<()>(r#"QueueSpellByName("Fireball(Rank 3)", 7)"#)
            .unwrap();
        s.eval::<()>(r#"QueueScript('EquipItemByName("Thunderfury", 16)', 3)"#)
            .unwrap();
        // Empty and absent arguments queue nothing rather than an empty request.
        for call in [
            "QueueSpellByName()",
            r#"QueueSpellByName("")"#,
            "QueueScript()",
            r#"QueueScript("")"#,
        ] {
            s.eval::<()>(call).unwrap();
        }
        assert_eq!(
            s.take_queue_requests(),
            vec![
                Q::Spell {
                    name: "Fireball".into(),
                    priority: 0
                },
                Q::Spell {
                    name: "Fireball(Rank 3)".into(),
                    priority: 7
                },
                Q::Script {
                    chunk: r#"EquipItemByName("Thunderfury", 16)"#.into(),
                    priority: 3
                },
            ],
            "the rank suffix rides along untouched, and an absent priority is 0"
        );
        assert!(
            s.take_queue_requests().is_empty(),
            "taking empties the queue, so one call cannot be drained twice"
        );

        // `ChannelStopCastingNextTick` counts, so a double call is one request to the app.
        assert_eq!(s.take_channel_stops(), 0);
        s.eval::<()>("ChannelStopCastingNextTick()").unwrap();
        s.eval::<()>("ChannelStopCastingNextTick()").unwrap();
        assert_eq!(s.take_channel_stops(), 2);
        assert_eq!(s.take_channel_stops(), 0);

        // `DisenchantAll`: the filter as text, and `includeSoulbound` as upstream's own doc line
        // says — "pass **1**", a number.
        s.eval::<()>(r#"DisenchantAll("greens")"#).unwrap();
        s.eval::<()>("DisenchantAll(12345)").unwrap();
        s.eval::<()>(r#"DisenchantAll("blues|purples", 1)"#)
            .unwrap();
        s.eval::<()>(r#"DisenchantAll("greens", true)"#).unwrap();
        s.eval::<()>("DisenchantAll()").unwrap();
        let asks: Vec<(String, bool)> = s
            .take_disenchant_asks()
            .into_iter()
            .map(|a| (a.filter, a.include_soulbound))
            .collect();
        assert_eq!(
            asks,
            vec![
                ("greens".to_string(), false),
                ("12345".to_string(), false),
                ("blues|purples".to_string(), true),
                ("greens".to_string(), false),
            ],
            "a number argument becomes its own digits (the app parses the grammar once), and \
             `true` does NOT include soulbound — the doc line says pass 1, a number"
        );
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }

    /// `GetUnitData` and `GetUnitField`'s scalar half, over one fed block — asserted together,
    /// because the point of building them off one block is that they cannot disagree.
    #[test]
    fn the_unit_record_verbs_read_one_block_and_agree_name_by_name() {
        use crate::script::RecValue as V;

        let mut s = UiScript::new().unwrap();
        // No unit: both verbs are nil, and neither raises.
        assert!(s
            .eval::<Option<mlua::Value>>(r#"return GetUnitData("target")"#)
            .unwrap()
            .is_none_or(|v| v.is_nil()));
        assert!(s
            .eval::<Option<mlua::Value>>(r#"return GetUnitField("target", "health")"#)
            .unwrap()
            .is_none_or(|v| v.is_nil()));

        s.set_unit(
            "target",
            Some(crate::script::UnitState {
                exists: true,
                has_object: true,
                guid: 0xf130_0000_4500_002a,
                name: Some("Kobold Geomancer".into()),
                fields: vec![
                    ("health", V::Int(410)),
                    ("maxHealth", V::Int(410)),
                    ("level", V::Int(10)),
                    ("flags", V::Int(0x0000_0008)),
                    ("boundingRadius", V::Num(0.3)),
                    ("target", V::Str(crate::script::guid_token(0x2a))),
                    ("resistances", V::Ints(vec![30, 0, 0, 0, 0, 0, 0])),
                    ("powerCostMultiplier", V::Nums(vec![1.0; 7])),
                ],
                ..Default::default()
            }),
        );

        // Every shape, by name: an integer, a float, a GUID token, and two 1-based arrays.
        assert_eq!(
            s.eval::<(i64, i64, f64, String)>(
                r#"local d = GetUnitData("target")
                   return d.health, d.level, d.boundingRadius, d.target"#
            )
            .unwrap(),
            (410, 10, 0.3, crate::script::guid_token(0x2a))
        );
        assert_eq!(
            s.eval::<(i64, f64, i64)>(
                r#"local d = GetUnitData("target")
                   return d.resistances[1], d.powerCostMultiplier[3],
                   table.getn(d.resistances)"#
            )
            .unwrap(),
            (30, 1.0, 7),
            "an array column is a 1-based table of its own length"
        );

        // The two verbs agree for every scalar name the block carries. This is the property.
        assert!(
            s.eval::<bool>(
                r#"local d = GetUnitData("target")
                   for k, v in pairs(d) do
                     if type(v) ~= "table" and v ~= GetUnitField("target", k) then return false end
                   end
                   return true"#
            )
            .unwrap(),
            "GetUnitField must answer what GetUnitData's table holds, name by name"
        );

        // A name the block does not carry is nil from both — an unstreamed column and a name
        // upstream has that this client does not read the same way, which is the honest answer to
        // "I cannot tell you".
        for name in ["npcFlags", "status", "zoneId", "notAColumn"] {
            assert!(
                s.eval::<Option<mlua::Value>>(&format!(
                    r#"return GetUnitField("target", "{name}")"#
                ))
                .unwrap()
                .is_none_or(|v| v.is_nil()),
                "{name}"
            );
            assert!(
                s.eval::<Option<mlua::Value>>(&format!(r#"return GetUnitData("target").{name}"#))
                    .unwrap()
                    .is_none_or(|v| v.is_nil()),
                "{name} through the table"
            );
        }

        // The two aura tables are always present and empty for a unit carrying none — the
        // distinction DoiteAuras raised on, which it indexes straight into.
        assert_eq!(
            s.eval::<(i64, i64)>(
                r#"local d = GetUnitData("target")
                   local n, m = 0, 0
                   for _ in pairs(d.aura) do n = n + 1 end
                   for _ in pairs(d.auraApplications) do m = m + 1 end
                   return n, m"#
            )
            .unwrap(),
            (0, 0),
            "empty tables, not nil"
        );

        // With auras, both tables are keyed by 1-based slot and the stack count is the wire's
        // own `stacks - 1`, the same encoding `GetUnitField` reports.
        s.set_auras(
            "target",
            Some(vec![crate::script::AuraState {
                slot: 32,
                spell_id: 589,
                count: 3,
                ..Default::default()
            }]),
        );
        assert_eq!(
            s.eval::<(i64, i64)>(
                r#"local d = GetUnitData("target")
                   return d.aura[33], d.auraApplications[33]"#
            )
            .unwrap(),
            (589, 2),
            "slot 32 is Lua slot 33, and three stacks ride the wire as two"
        );
        assert_eq!(
            s.eval::<(i64, i64)>(
                r#"return GetUnitField("target", "aura")[33],
                   GetUnitField("target", "auraApplications")[33]"#
            )
            .unwrap(),
            (589, 2),
            "and the per-name verb answers the same two numbers"
        );
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }

    /// `GetSpellPower`, `GetRaidTargets` and `LearnTalentRank` — one delegation, one board read
    /// and one action that has to count.
    #[test]
    fn the_spell_power_alias_the_mark_board_and_the_talent_rank() {
        let mut s = UiScript::new().unwrap();

        // `GetSpellPower` IS `GetSpellBonusDamage`, which is the point: asserted as equality
        // across all seven schools and the off-range values, so the two cannot drift.
        s.set_player_combat_stats(Some(crate::script::UnitCombatStats {
            // [0] physical, then holy, fire, nature, frost, shadow, arcane.
            damage_bonus_pos: [12, 0, 90, 0, 45, 90, 90],
            damage_bonus_neg: [0, 0, -10, 0, 0, 0, 0],
            ..Default::default()
        }));
        for school in [0i64, 1, 2, 3, 4, 5, 6, 7, 8, -1] {
            assert_eq!(
                s.eval::<i64>(&format!("return GetSpellPower({school})"))
                    .unwrap(),
                s.eval::<i64>(&format!("return GetSpellBonusDamage({school})"))
                    .unwrap(),
                "school {school}: the two names must be one number"
            );
        }
        assert_eq!(
            s.eval::<i64>("return GetSpellPower(3)").unwrap(),
            80,
            "fire: the pos and neg fields summed, as `UnitDamage` sums them for physical"
        );
        assert_eq!(
            s.eval::<i64>("return GetSpellPower(8)").unwrap(),
            0,
            "off-range is 0, not a raise — pfUI's `or 0` never has to catch one"
        );

        // `GetRaidTargets`: the board, with an empty mark **absent** rather than a zero GUID.
        assert_eq!(
            s.eval::<i64>("local n = 0 for _ in pairs(GetRaidTargets()) do n = n + 1 end return n")
                .unwrap(),
            0,
            "no marks is an empty table, never nil"
        );
        let mut party = crate::script::PartyState::default();
        party.raid_targets[7] = 0xdead; // skull
        party.raid_targets[0] = 0xbeef; // star
        s.set_party(party);
        assert_eq!(
            s.eval::<(String, String)>("local t = GetRaidTargets() return t[8], t[1]")
                .unwrap(),
            (
                crate::script::guid_token(0xdead),
                crate::script::guid_token(0xbeef)
            ),
            "skull is mark 8 and star is mark 1, in the GUID spelling every compat verb writes"
        );
        assert!(
            s.eval::<Option<String>>("return GetRaidTargets()[4]")
                .unwrap()
                .is_none(),
            "an unmarked slot is absent — a zero GUID would be a string that passes `if t[4]`"
        );
        // And the board really is the board: a mark on a unit no token names is still in it,
        // which is what `GetRaidTargetIndex` cannot do.
        assert!(
            s.eval::<Option<i64>>(r#"return GetRaidTargetIndex("target")"#)
                .unwrap()
                .is_none(),
            "nothing is targeted, so the per-unit verb has nothing to say about 0xdead — which \
             is exactly why the board verb exists"
        );

        // `LearnTalentRank`: one press per missing rank, clamped to the maximum, nothing at all
        // for a rank already held.
        s.set_talents(crate::script::TalentUiState {
            tabs: vec![crate::script::TalentTabView::default()],
            talents: vec![vec![
                crate::script::TalentView {
                    rank: 2,
                    max_rank: 5,
                    ..Default::default()
                },
                crate::script::TalentView {
                    rank: 3,
                    max_rank: 3,
                    ..Default::default()
                },
            ]],
            points: (10, 0),
        });
        s.eval::<()>("LearnTalentRank(1, 1, 4)").unwrap();
        assert_eq!(
            s.take_talent_learns(),
            vec![(1, 1), (1, 1)],
            "rank 2 to rank 4 is two presses, because `LearnTalent` learns the NEXT rank"
        );
        s.eval::<()>("LearnTalentRank(1, 1, 99)").unwrap();
        assert_eq!(
            s.take_talent_learns().len(),
            3,
            "clamped to max_rank 5: three presses from rank 2, not ninety-seven"
        );
        for call in [
            "LearnTalentRank(1, 1, 2)", // already at rank 2
            "LearnTalentRank(1, 2, 3)", // already maxed
            "LearnTalentRank(1, 2, 1)", // asking for less than it has
            "LearnTalentRank(9, 1, 5)", // no such page
            "LearnTalentRank(1, 9, 5)", // no such talent
            "LearnTalentRank(0, 0, 5)", // 1-based on both axes
            "LearnTalentRank(1, 1)",    // no rank
            "LearnTalentRank()",
        ] {
            s.eval::<()>(call).unwrap();
            assert!(
                s.take_talent_learns().is_empty(),
                "{call} must queue nothing"
            );
        }
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }

    /// The custom-file family, through a handle that stands in for the app's fenced directory.
    ///
    /// The harness records every `(name, mode)` the verbs ask for, so what is asserted is **what
    /// reaches the fence** — the VM side's whole job is to pass a name through unchanged and
    /// report nil when the answer is nil. A test that wrote real files would be testing
    /// `std::fs`; the fence itself is pinned in `benilla-app`'s `local_state::custom_file_tests`,
    /// which is where the escapes live.
    #[test]
    fn the_custom_file_family_passes_names_through_and_reports_refusals_as_nil() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let mut s = UiScript::new().unwrap();

        // No handle at all — a hermetic capture, or a VM with no config home. Every verb is nil
        // and nothing raises.
        for call in [
            r#"ReadCustomFile("x")"#,
            r#"ImportFile("x")"#,
            r#"WriteCustomFile("x", "y")"#,
            r#"ExportFile("x", "y")"#,
            r#"CustomFileExists("x")"#,
            r#"ExecuteCustomLuaFile("x")"#,
            "StartItemExport()",
        ] {
            assert!(
                s.eval::<Option<mlua::Value>>(&format!("return {call}"))
                    .unwrap()
                    .is_none_or(|v| v.is_nil()),
                "{call} with no handle"
            );
        }

        // A handle holding one file, recording every ask.
        type Log = Rc<RefCell<Vec<String>>>;
        let log: Log = Rc::new(RefCell::new(Vec::new()));
        let files: Rc<RefCell<std::collections::HashMap<String, Vec<u8>>>> = Rc::new(RefCell::new(
            std::collections::HashMap::from([("have.txt".to_string(), b"hello".to_vec())]),
        ));
        {
            let (rl, rf) = (log.clone(), files.clone());
            let (wl, wf) = (log.clone(), files.clone());
            let (el, ef) = (log.clone(), files.clone());
            s.set_custom_files(crate::script::CustomFileAccess {
                read: Box::new(move |name| {
                    rl.borrow_mut().push(format!("read {name}"));
                    // `refused` stands in for a name the fence rejects.
                    (name != "refused")
                        .then(|| rf.borrow().get(name).cloned())
                        .flatten()
                }),
                write: Box::new(move |name, bytes, mode| {
                    wl.borrow_mut().push(format!("write {name} {mode:?}"));
                    if name == "refused" {
                        return false;
                    }
                    let mut map = wf.borrow_mut();
                    let slot = map.entry(name.to_string()).or_default();
                    if mode == crate::script::CustomFileMode::Truncate {
                        slot.clear();
                    }
                    slot.extend_from_slice(bytes);
                    true
                }),
                exists: Box::new(move |name| {
                    el.borrow_mut().push(format!("exists {name}"));
                    name != "refused" && ef.borrow().contains_key(name)
                }),
            });
        }

        // Read, both spellings, one operation.
        assert_eq!(
            s.eval::<String>(r#"return ReadCustomFile("have.txt")"#)
                .unwrap(),
            "hello"
        );
        assert_eq!(
            s.eval::<String>(r#"return ImportFile("have.txt")"#)
                .unwrap(),
            "hello",
            "SuperWoW's own name for the same read"
        );
        assert!(s
            .eval::<Option<String>>(r#"return ReadCustomFile("missing.txt")"#)
            .unwrap()
            .is_none());
        assert!(
            s.eval::<Option<String>>(r#"return ReadCustomFile("refused")"#)
                .unwrap()
                .is_none(),
            "a refused name is nil, indistinguishable from an absent file — which is the right \
             amount to tell the caller"
        );

        // Write: the default replaces, `"a"` appends, and `ExportFile` always replaces.
        assert_eq!(
            s.eval::<i64>(r#"return WriteCustomFile("note.txt", "one")"#)
                .unwrap(),
            1
        );
        s.eval::<i64>(r#"return WriteCustomFile("note.txt", "two", "a")"#)
            .unwrap();
        assert_eq!(
            s.eval::<String>(r#"return ReadCustomFile("note.txt")"#)
                .unwrap(),
            "onetwo",
            "append added rather than replaced"
        );
        s.eval::<i64>(r#"return ExportFile("note.txt", "three")"#)
            .unwrap();
        assert_eq!(
            s.eval::<String>(r#"return ReadCustomFile("note.txt")"#)
                .unwrap(),
            "three",
            "an export replaces — it has no mode argument"
        );
        assert!(
            s.eval::<Option<i64>>(r#"return WriteCustomFile("refused", "x")"#)
                .unwrap()
                .is_none(),
            "a refused write is nil, so the caller can report the failure"
        );

        // The modes that reached the fence, which is what this side is responsible for.
        assert_eq!(
            log.borrow()
                .iter()
                .filter(|l| l.starts_with("write note.txt"))
                .cloned()
                .collect::<Vec<_>>(),
            vec![
                "write note.txt Truncate".to_string(),
                "write note.txt Append".to_string(),
                "write note.txt Truncate".to_string(),
            ]
        );

        // Exists: 1 or nil, never a boolean, and never true for a refused name.
        assert_eq!(
            s.eval::<i64>(r#"return CustomFileExists("have.txt")"#)
                .unwrap(),
            1
        );
        assert!(s
            .eval::<bool>(r#"return CustomFileExists("have.txt") == 1"#)
            .unwrap());
        assert!(!s
            .eval::<bool>(r#"return CustomFileExists("have.txt") == true"#)
            .unwrap());
        for absent in ["missing.txt", "refused"] {
            assert!(
                s.eval::<Option<i64>>(&format!(r#"return CustomFileExists("{absent}")"#))
                    .unwrap()
                    .is_none(),
                "{absent}"
            );
        }

        // Binary round-trips: a Lua string is a byte string, and the read is bytes not UTF-8.
        s.eval::<i64>(r#"return ExportFile("bin", "\000\255\001")"#)
            .unwrap();
        assert_eq!(
            s.eval::<i64>(r#"return string.len(ReadCustomFile("bin"))"#)
                .unwrap(),
            3,
            "an embedded NUL survives, which a C-string round trip would cut at one byte"
        );
    }

    /// `ExecuteCustomLuaFile` is the one verb in the family that is not storage. A missing file is
    /// nil; a **broken** file raises, so the caller can tell the two apart — which is the
    /// distinction worth the most on the file a player edits by hand.
    #[test]
    fn executing_a_custom_lua_file_runs_it_and_a_broken_one_raises() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let mut s = UiScript::new().unwrap();
        let files: Rc<RefCell<std::collections::HashMap<String, Vec<u8>>>> =
            Rc::new(RefCell::new(std::collections::HashMap::from([
                ("good.lua".to_string(), b"RAN = (RAN or 0) + 1".to_vec()),
                ("broken.lua".to_string(), b"this is not lua".to_vec()),
                ("raises.lua".to_string(), b"error('boom')".to_vec()),
            ])));
        let rf = files.clone();
        s.set_custom_files(crate::script::CustomFileAccess {
            read: Box::new(move |name| rf.borrow().get(name).cloned()),
            write: Box::new(|_, _, _| true),
            exists: Box::new(|_| true),
        });

        assert_eq!(
            s.eval::<i64>(r#"return ExecuteCustomLuaFile("good.lua")"#)
                .unwrap(),
            1
        );
        assert_eq!(s.eval::<i64>("return RAN").unwrap(), 1, "at global scope");
        // Twice, because an addon re-running its own config file is the normal case.
        s.eval::<i64>(r#"return ExecuteCustomLuaFile("good.lua")"#)
            .unwrap();
        assert_eq!(s.eval::<i64>("return RAN").unwrap(), 2);

        assert!(
            s.eval::<Option<i64>>(r#"return ExecuteCustomLuaFile("absent.lua")"#)
                .unwrap()
                .is_none(),
            "a missing file is nil, not an error"
        );
        for broken in ["broken.lua", "raises.lua"] {
            assert!(
                s.eval::<Option<i64>>(&format!(r#"return ExecuteCustomLuaFile("{broken}")"#))
                    .is_err(),
                "{broken} must raise so a pcall sees it"
            );
        }
        // And the caller's own guard works, which is how an addon would really call it.
        assert_eq!(
            s.eval::<String>(
                r#"local ok = pcall(ExecuteCustomLuaFile, "raises.lua")
                   if ok then return "ran" else return "caught" end"#
            )
            .unwrap(),
            "caught"
        );
    }

    /// `StartItemExport` writes the cache it has, tab-separated with a header — and the deviation
    /// is in the name: upstream's "start" implies a server sweep, this exports what the session
    /// already saw. Asserted on the file's own text, because the shape is the contract.
    #[test]
    fn the_item_export_writes_the_cache_it_has_and_nothing_else() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let mut s = UiScript::new().unwrap();
        let written: Rc<RefCell<Vec<(String, String)>>> = Rc::new(RefCell::new(Vec::new()));
        let w = written.clone();
        s.set_custom_files(crate::script::CustomFileAccess {
            read: Box::new(|_| None),
            write: Box::new(move |name, bytes, _| {
                w.borrow_mut().push((
                    name.to_string(),
                    String::from_utf8_lossy(bytes).into_owned(),
                ));
                true
            }),
            exists: Box::new(|_| false),
        });

        // An empty cache still writes: a header and nothing else, which is a file a reader can
        // parse rather than an absent one they have to guess about.
        assert_eq!(s.eval::<i64>("return StartItemExport()").unwrap(), 1);
        assert_eq!(
            written.borrow()[0],
            (
                "ItemExport.txt".to_string(),
                "itemId\tname\tquality\tclass\tsubclass\titemLevel\n".to_string()
            )
        );

        // Two items, ascending by id whatever order they were cached in, and a name carrying a
        // tab is flattened rather than breaking the row.
        for (id, name, quality, level) in [
            (13_444u32, "Major Fire Protection Potion", 1u32, 55u32),
            (2_488, "Sword\tOf Tabs", 2, 20),
        ] {
            s.set_item_template(
                id,
                crate::script::ItemTemplateView {
                    name: name.into(),
                    quality,
                    item_level: level,
                    class: 4,
                    subclass: 1,
                    ..Default::default()
                },
            );
        }
        s.eval::<i64>("return StartItemExport()").unwrap();
        let text = written.borrow().last().unwrap().1.clone();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines,
            vec![
                "itemId\tname\tquality\tclass\tsubclass\titemLevel",
                "2488\tSword Of Tabs\t2\t4\t1\t20",
                "13444\tMajor Fire Protection Potion\t1\t4\t1\t55",
            ],
            "ascending id, and the tab in a name became a space"
        );
        assert!(
            lines.iter().all(|l| l.split('\t').count() == 6),
            "every row has exactly the header's column count"
        );
    }

    /// The five small registered verbs: the range row, the local mark, the two quest readers and
    /// the flush. Grouped in one test because each is a handful of lines and none has a consumer
    /// to transcribe — what is pinned is the shape, the unit and the "nothing to say" answer.
    #[test]
    fn the_range_row_the_local_mark_the_quest_ids_and_the_flush() {
        let mut s = UiScript::new().unwrap();

        // `GetSpellRangeData(rangeIndex)`: a ROW INDEX, which is the DLL's own usage string.
        assert_eq!(
            s.eval::<(Option<f64>, Option<f64>, Option<i64>)>("return GetSpellRangeData(4)")
                .unwrap(),
            (None, None, None),
            "no probe: nothing, not a 0..0 range every melee check would pass"
        );
        s.set_spell_range_probe(Box::new(|index| match index {
            4 => Some((0.0, 30.0, 0)),
            1 => Some((0.0, 5.0, 1)),
            _ => None,
        }));
        assert_eq!(
            s.eval::<(f64, f64, i64)>("return GetSpellRangeData(4)")
                .unwrap(),
            (0.0, 30.0, 0)
        );
        assert_eq!(
            s.eval::<(f64, f64, i64)>("return GetSpellRangeData(1)")
                .unwrap(),
            (0.0, 5.0, 1),
            "flags bit 0 is the melee family, where the engine uses the reach sum and not this \
             pair — a caller that ignores the bit reads 0..5 for every melee ability"
        );
        assert!(s
            .eval::<Option<f64>>("return GetSpellRangeData(9999)")
            .unwrap()
            .is_none());

        // `SetLocalRaidTargetIndex` goes through `SetRaidTarget`'s own local flag, so the two
        // spellings cannot disagree about what a local mark is. Asserted on the queue both write.
        s.eval::<()>(r#"SetLocalRaidTargetIndex("target", 8)"#)
            .unwrap();
        s.eval::<()>(r#"SetRaidTarget("focus", 3, 1)"#).unwrap();
        // Out of range is dropped, as upstream's own message says it refuses.
        s.eval::<()>(r#"SetLocalRaidTargetIndex("target", 9)"#)
            .unwrap();
        s.eval::<()>(r#"SetLocalRaidTargetIndex("target")"#)
            .unwrap();
        let queued: Vec<(String, u8, bool)> = s
            .take_party_requests()
            .into_iter()
            .filter_map(|r| match r {
                crate::script::PartyRequest::SetRaidTarget { unit, index, local } => {
                    Some((unit, index, local))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            queued,
            vec![
                ("target".to_string(), 8, true),
                ("focus".to_string(), 3, true),
            ],
            "the local flag is set, and the two out-of-range calls queued nothing"
        );

        // `GetQuestLogQuestIds()` is ids, headers left out, 1-based over its own list — not over
        // log indices, which is what `GetQuestIDForLogIndex` answers by.
        assert_eq!(
            s.eval::<i64>("return table.getn(GetQuestLogQuestIds())")
                .unwrap(),
            0,
            "an empty log is an empty table, never nil — the caller walks it"
        );
        s.set_quest_log(crate::script::QuestLogState {
            entries: vec![
                crate::script::QuestLogEntryView {
                    quest_id: 0,
                    title: "Elwynn Forest".into(),
                    is_header: true,
                    ..Default::default()
                },
                crate::script::QuestLogEntryView {
                    quest_id: 83,
                    title: "Wolves Across the Border".into(),
                    ..Default::default()
                },
                crate::script::QuestLogEntryView {
                    quest_id: 176,
                    title: "Cloth and Leather Armor".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        });
        assert_eq!(
            s.eval::<Vec<u32>>("return GetQuestLogQuestIds()").unwrap(),
            vec![83, 176],
            "the header's id 0 is not in the list"
        );
        assert_eq!(
            s.eval::<u32>("return GetQuestIDForLogIndex(2)").unwrap(),
            83,
            "and the by-index verb still counts the header, which is why both exist"
        );

        // `GetQuestDialogQuestId()`: nil with no giver open, nil on the greeting panel (which
        // names no one quest), the id on a detail panel.
        assert!(s
            .eval::<Option<u32>>("return GetQuestDialogQuestId()")
            .unwrap()
            .is_none());
        s.set_quest(Some(crate::script::QuestState {
            panel: crate::script::QuestPanel::Greeting,
            quest_id: 0,
            ..Default::default()
        }));
        assert!(
            s.eval::<Option<u32>>("return GetQuestDialogQuestId()")
                .unwrap()
                .is_none(),
            "the greeting panel is a list and names none of its rows"
        );
        s.set_quest(Some(crate::script::QuestState {
            panel: crate::script::QuestPanel::Detail,
            quest_id: 83,
            ..Default::default()
        }));
        assert_eq!(
            s.eval::<Option<u32>>("return GetQuestDialogQuestId()")
                .unwrap(),
            Some(83)
        );

        // `CombatLogFlush()` is a no-op that must still exist: the capability is present (the
        // writes are unbuffered), and a missing global makes `HasFeature` report it absent.
        assert!(s.run("CombatLogFlush()").is_ok());
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }

    /// The trinket pair and `GetInventoryItemCooldown`, which is the **stock** verb this feed was
    /// really for: it answered `(0, 0, 1)` unconditionally, so no worn trinket ever drew its
    /// cooldown swirl on the character pane.
    ///
    /// The three verbs are asserted together because they must agree: one trinket, one cooldown,
    /// whether it is asked for by slot, by id, by name, or through the stock paper-doll call.
    #[test]
    fn the_trinket_verbs_and_the_stock_doll_call_report_one_cooldown() {
        let mut s = UiScript::new().unwrap();
        s.set_now(100.0);
        let trinket = |item_id: u32, name: &str, legs: crate::script::CooldownLegsView| {
            crate::script::InvSlotView {
                item_id,
                name: Some(name.to_string()),
                use_spell_id: 11_392,
                cooldown: legs.individual,
                cooldown_legs: legs,
                ..Default::default()
            }
        };
        let legs = crate::script::CooldownLegsView {
            individual: Some((98_000, 120_000, true)),
            category_id: 0,
            category: None,
            gcd_category_id: 0,
            gcd: None,
        };
        let mut slots: crate::script::InventorySlots = Default::default();
        // 13 and 14 are `INVSLOT_TRINKET1`/`2`, which is how the doll feed numbers them.
        slots[13] = Some(trinket(13_444, "Hand of Justice", legs));
        slots[14] = Some(trinket(11_815, "Hand of Justice Too", Default::default()));
        s.set_inventory_slots(slots);

        // By slot, by id and by name, all three reaching the same row.
        for call in [
            "GetTrinketCooldown(1)",
            "GetTrinketCooldown(13444)",
            r#"GetTrinketCooldown("hand of justice")"#,
        ] {
            assert_eq!(
                s.eval::<(i64, f64, i64, i64)>(&format!(
                    "local c = {call} \
                     return c.isOnCooldown, c.individualRemainingMs, c.itemId, \
                     c.itemActiveSpellId"
                ))
                .unwrap(),
                (1, 118_000.0, 13_444, 11_392),
                "{call}"
            );
        }
        // Slot 2's trinket has no record: a cold table, not the other slot's numbers.
        assert_eq!(
            s.eval::<(i64, i64)>("local c = GetTrinketCooldown(2) return c.isOnCooldown, c.itemId")
                .unwrap(),
            (0, 11_815)
        );
        // An argument naming neither slot answers cold with no item at all.
        for call in [
            "GetTrinketCooldown(999999)",
            r#"GetTrinketCooldown("nope")"#,
        ] {
            assert_eq!(
                s.eval::<(i64, i64)>(&format!("local c = {call} return c.isOnCooldown, c.itemId"))
                    .unwrap(),
                (0, 0),
                "{call}"
            );
        }

        // The stock verb, off the same fed triple — seconds, not milliseconds, because that is
        // what `CooldownFrame_SetTimer` takes.
        assert_eq!(
            s.eval::<(f64, f64, i64)>(r#"return GetInventoryItemCooldown("player", 13)"#)
                .unwrap(),
            (98.0, 120.0, 1)
        );
        assert_eq!(
            s.eval::<(f64, f64, i64)>(r#"return GetInventoryItemCooldown("player", 14)"#)
                .unwrap(),
            (0.0, 0.0, 1),
            "a cold slot is still the triple, because the caller does arithmetic on it"
        );
        assert_eq!(
            s.eval::<(f64, f64, i64)>(r#"return GetInventoryItemCooldown("target", 13)"#)
                .unwrap(),
            (0.0, 0.0, 1),
            "another unit's cooldowns are not on the wire"
        );
        // `CooldownFrame_SetTimer`'s own arithmetic (`Cooldown.lua:3`), run against the verb:
        // this is the number the swirl is drawn from, and it was always 0 before the feed.
        assert_eq!(
            s.eval::<f64>(
                r#"local start, duration, enable = GetInventoryItemCooldown("player", 13)
                   if enable == 1 and duration > 0 then return (start + duration) - GetTime() end
                   return 0"#
            )
            .unwrap(),
            118.0
        );
    }

    /// `GetSpellRec` and `GetSpellRecField` over the `Spell.dbc` probe, including the seven
    /// names the corpus asks for that answered nil before it existed.
    ///
    /// Both verbs are asserted on the **same row** so they cannot be seen to disagree, and the
    /// array columns are read the way their one consumer reads them: `for i = 1, 3`.
    #[test]
    fn the_spell_record_verbs_answer_every_column_the_corpus_asks_for() {
        use crate::script::RecValue as V;
        let mut s = UiScript::new().unwrap();
        let row: Vec<(&'static str, V)> = vec![
            ("name", V::Str("Fireball".into())),
            ("rank", V::Str("Rank 1".into())),
            ("nameSubtext", V::Str("Rank 1".into())),
            ("school", V::Int(2)),
            ("mechanic", V::Int(0)),
            ("manaCost", V::Int(30)),
            ("rangeIndex", V::Int(4)),
            ("spellIconID", V::Int(135_812)),
            ("stackAmount", V::Int(0)),
            ("speed", V::Num(24.0)),
            ("effectMechanic", V::Ints(vec![0, 12, 0])),
            ("effectApplyAuraName", V::Ints(vec![3, 0, 0])),
            ("effectRealPointsPerLevel", V::Nums(vec![0.0, 1.5, 0.0])),
        ];
        let field_rows = row.clone();
        s.set_spell_rec_probes(
            Box::new(move |id, name| {
                (id == 133)
                    .then(|| {
                        field_rows
                            .iter()
                            .find(|(n, _)| *n == name)
                            .map(|(_, v)| v.clone())
                    })
                    .flatten()
            }),
            Box::new(move |id| (id == 133).then(|| row.clone())),
        );

        // The three names this verb already answered.
        assert_eq!(
            s.eval::<(String, String, i64)>(
                r#"return GetSpellRecField(133, "name"), GetSpellRecField(133, "rank"),
                   GetSpellRecField(133, "spellIconID")"#
            )
            .unwrap(),
            ("Fireball".to_string(), "Rank 1".to_string(), 135_812)
        );
        // And the seven that did not. `stackAmount` is 0 for a non-stacking spell, which is a
        // real answer the consumer normalises to 1 itself — nil would make it skip that step.
        assert_eq!(
            s.eval::<(i64, i64, i64, i64, f64)>(
                r#"return GetSpellRecField(133, "school"), GetSpellRecField(133, "manaCost"),
                   GetSpellRecField(133, "rangeIndex"), GetSpellRecField(133, "stackAmount"),
                   GetSpellRecField(133, "speed")"#
            )
            .unwrap(),
            (2, 30, 4, 0, 24.0)
        );
        // `SuperCleveRoidMacros/Utility.lua:7776-7794`, transcribed: the crowd-control classifier
        // that walks both arrays. It is the only reader of either, and it reads them 1-based.
        assert_eq!(
            s.eval::<i64>(
                r#"
                local effectMechanics = GetSpellRecField(133, "effectMechanic")
                if effectMechanics then
                  for i = 1, 3 do
                    local em = effectMechanics[i]
                    if em and em > 0 then return em end
                  end
                end
                return -1
                "#
            )
            .unwrap(),
            12,
            "effect 2's mechanic, found by walking the 1-based table"
        );
        assert_eq!(
            s.eval::<i64>(r#"return GetSpellRecField(133, "effectApplyAuraName")[1]"#)
                .unwrap(),
            3
        );
        assert_eq!(
            s.eval::<f64>(r#"return GetSpellRecField(133, "effectRealPointsPerLevel")[2]"#)
                .unwrap(),
            1.5,
            "a float column stays a float"
        );

        // `GetSpellRec` is the same row in one table, and the two verbs agree key by key.
        assert_eq!(
            s.eval::<(String, i64, i64, f64)>(
                r#"local r = GetSpellRec(133)
                   return r.name, r.school, r.effectMechanic[2], r.speed"#
            )
            .unwrap(),
            ("Fireball".to_string(), 2, 12, 24.0)
        );
        assert!(
            s.eval::<bool>(
                r#"local r = GetSpellRec(133)
                   for k, v in pairs(r) do
                     if type(v) ~= "table" and v ~= GetSpellRecField(133, k) then return false end
                   end
                   return true"#
            )
            .unwrap(),
            "every scalar key of GetSpellRec is what GetSpellRecField answers for that name"
        );

        // A name the mapping has no column for, and an id no spell owns, are both nil — never a
        // fabricated zero, which is what the consumer's `if m and m > 0` guard is written for.
        for call in [
            r#"GetSpellRecField(133, "notAColumn")"#,
            r#"GetSpellRecField(999999, "name")"#,
            r#"GetSpellRecField(133)"#,
            r#"GetSpellRecField()"#,
            "GetSpellRec(999999)",
            "GetSpellRec()",
        ] {
            assert!(
                s.eval::<Option<mlua::Value>>(&format!("return {call}"))
                    .unwrap()
                    .is_none_or(|v| v.is_nil()),
                "{call}"
            );
        }
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }

    /// With no `Spell.dbc` probe at all — a capture, or the boot VM before the catalog loads —
    /// the three string columns still answer off the spellbook, which is where this verb read
    /// before the probe existed. Every other column has nowhere else to come from.
    #[test]
    fn the_string_columns_keep_their_spellbook_fallback() {
        let mut s = UiScript::new().unwrap();
        s.set_spellbook(crate::script::SpellBookState {
            slots: vec![crate::script::SpellSlotView {
                spell_id: 133,
                name: "Fireball".into(),
                rank: Some("Rank 1".into()),
                ..Default::default()
            }],
            ..Default::default()
        });
        assert_eq!(
            s.eval::<(String, String, String)>(
                r#"return GetSpellRecField(133, "name"), GetSpellRecField(133, "rank"),
                   GetSpellRecField(133, "nameSubtext")"#
            )
            .unwrap(),
            (
                "Fireball".to_string(),
                "Rank 1".to_string(),
                "Rank 1".to_string()
            )
        );
        for absent in ["stackAmount", "manaCost", "spellIconID", "whatever"] {
            assert!(
                s.eval::<Option<i64>>(&format!(r#"return GetSpellRecField(133, "{absent}")"#))
                    .unwrap()
                    .is_none(),
                "{absent} must be nil, not a fabricated number"
            );
        }
        // DoiteAuras' own guard, run against the verb: it must survive the nil.
        assert_eq!(
            s.eval::<String>(
                r#"local m = GetSpellRecField(133, "manaCost")
                   if m and m > 0 then return "spent" else return "guarded" end"#
            )
            .unwrap(),
            "guarded"
        );
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }

    /// `GetUnitGUID` must answer exactly what `UnitGUID` does: they name one fact, and a GUID from
    /// either has to round-trip through `UnitTokenFromGUID`. Asserted as equality between the two
    /// rather than against a literal, so the pair cannot drift if the token format ever changes.
    #[test]
    fn get_unit_guid_is_the_same_answer_unit_guid_gives() {
        let mut s = UiScript::new().unwrap();
        s.set_unit(
            "target",
            crate::script::UnitState {
                exists: true,
                name: Some("Small Crag Boar".into()),
                guid: 0x0000_0000_dead_f00d,
                ..Default::default()
            }
            .into(),
        );
        assert_eq!(
            s.eval::<String>(r#"return GetUnitGUID("target")"#).unwrap(),
            s.eval::<String>(r#"return UnitGUID("target")"#).unwrap(),
            "two spellings, one fact"
        );
        assert_eq!(
            s.eval::<String>(r#"return UnitTokenFromGUID(GetUnitGUID("target"))"#)
                .unwrap(),
            "target",
            "and it round-trips, which is what callers key tables on"
        );
        // A token naming nothing is nil, not an error: the consumer does `if guid then`.
        assert!(s
            .eval::<Option<String>>(r#"return GetUnitGUID("focus")"#)
            .unwrap()
            .is_none());
        assert!(s
            .eval::<Option<String>>("return GetUnitGUID()")
            .unwrap()
            .is_none());
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }

    #[test]
    fn get_nampower_version_returns_three_numbers() {
        let s = UiScript::new().unwrap();
        // Asserted against the constant, not a literal: the *value* is a maintainer decision that
        // has changed once already (2.8.6 → 4.0.0) and may change again, so pinning the digits here
        // would make the test a second place to edit rather than a check on anything. What is worth
        // pinning is the shape — three numbers — and the floor below, which is the only thing the
        // installed addon's gate actually depends on.
        assert_eq!(
            s.eval::<(i64, i64, i64)>("return GetNampowerVersion()")
                .unwrap(),
            super::NAMPOWER_VERSION
        );
        assert_eq!(
            s.arity("GetNampowerVersion()").unwrap(),
            3,
            "HasMinimumVersion destructures exactly three"
        );
        // The floor that matters, independent of the chosen number: `NampowerSettings`' only gate
        // is `HasMinimumVersion(2, 8, 6)`, and dropping below it would hide
        // `NP_NameplateDistance` — the one nampower CVar wired to real behaviour here.
        assert!(
            super::NAMPOWER_VERSION >= (2, 8, 6),
            "whatever version is claimed, it must still clear the addon's 2.8.6 gate"
        );
    }

    /// The installed addon's own gate, reproduced: `HasMinimumVersion(2, 8, 6)` must pass, because
    /// it is what reveals `NP_NameplateDistance` — the one nampower CVar wired to real behaviour.
    #[test]
    fn the_addons_own_version_gate_passes_for_the_one_live_setting() {
        let s = UiScript::new().unwrap();
        let gate = r#"
            local function HasMinimumVersion(major, minor, patch)
                if GetNampowerVersion then
                    local iMajor, iMinor, iPatch = GetNampowerVersion()
                    if iMajor > major then return true
                    elseif iMajor == major and iMinor > minor then return true
                    elseif iMajor == major and iMinor == minor and iPatch >= patch then return true
                    end
                end
                return false
            end
            return HasMinimumVersion(2, 8, 6)
        "#;
        assert!(
            s.eval::<bool>(gate).unwrap(),
            "the NP_NameplateDistance gate must open — it is the only live nampower knob"
        );
    }
}
