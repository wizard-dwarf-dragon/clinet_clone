//! ClassicAPI's `C_Spell`, spell-id-first over two sources.
//!
//! The three getters addons actually key tables on — name, rank subtext and icon — read the
//! player's own spellbook first (`FindSpellBookSlotByID`, this directory's `spellbook.rs`) and
//! fall back to the host's `Spell.dbc` reader, [`SpellProbe`](crate::script::SpellProbe), for
//! every other id. Book first because a book slot carries the live icon substitutions the player
//! is actually looking at (Attack shows the equipped weapon, `ui_spellbook.rs`); the probe
//! because the book holds the ~200 spells one character knows, and addons ask about arbitrary
//! ids at file scope — pfUI keys a predict table on `GetSpellTexture(774)` (Rejuvenation) and
//! `GetSpellName(139)` (Renew) in `api/unitframes.lua:42`, on every class, and `strlower(nil)`
//! would stop its load on anything but a druid-priest. A VM with no host attached (the UI-only
//! test harness) has no probe and answers from the book alone.
//!
//! Everything deeper than those three reads `Spell.dbc` through the host's probes: the by-name
//! column reader nampower's `GetSpellRec` uses (`spell_data.rs`), the mechanic/cost extras, and
//! the cast-time, radius and skill-line joins. `benilla-ui` stays DBC-free — each is a closure
//! the app installs — and a VM with none of them answers the documented "unknown spell" value
//! rather than a guess. `spell_ext.rs` holds the rest of the namespace; this file has the getters
//! with a history of call sites, the cast-info pair and the cast and cancel verbs.
//!
//! **Identifiers.** Every member takes upstream's *spell identifier* — an id, a `spell:` link or
//! a name out of the player's or pet's book — and answers nil or false for one that resolves to
//! nothing. None raises on a string: retail-style addons call `C_Spell.GetSpellInfo("Name")`
//! unguarded.
//!
//! The cast verbs queue on the lists the stock `CastSpellByName` fills and nothing else, so a
//! cast from here and one from a bar are the same send. There is no spell id attached to the
//! `casting` flag `SpellStopCasting` reads, so `CancelSpellByID` can stop *a* cast, never verify
//! *which* one.

use mlua::{Lua, MultiValue, Table, Value};

use super::spell_data as data;
use super::spellbook::find_slot;
use crate::script::spellbook::{book_slot, spell_display as display};
use crate::script::{Model, ScriptValue, SpellSlotView};

/// `UnitCastingInfo`/`UnitChannelInfo`'s returns for whatever `token` names, or a lone **nil** when
/// that unit has no live window of the asked-for kind.
///
/// One nil, not zero values: upstream answers nil (pfUI's `modules/turtle-wow.lua:242` says so in
/// as many words — "C_Spell.UnitCastingInfo returns nil"), and the difference is observable —
/// `type(f())` on a call that returned *nothing* raises "value expected" rather than reading
/// "nil".
///
/// The two shapes differ, and the difference is load-bearing — the one field between `isTradeskill`
/// and `spellID` that the cast form has and the channel form does not is `castID`, so `spellID`
/// lands at 9 for a cast and 8 for a channel. Both of this install's consumers destructure
/// positionally and both get it right, which is the cross-check:
///
/// ```text
/// nameplates.lua:83  name, _, texture, startMs, endMs, _, _, _, spellID = UnitCastingInfo(unit)
/// nameplates.lua:86  name, _, texture, startMs, endMs, _, _,    spellID = UnitChannelInfo(unit)
/// castbar.lua:155    name, _, tex, startMs, endMs, isTradeskill, _, _, spellID, _, delayMs
/// ```
///
/// Positions this client cannot back, left nil rather than filled with a plausible value — a cast
/// bar is read as truth, so a wrong field is worse than an absent one:
///
/// - **2 `text`.** Answered as `name`, which is what upstream answers for all but a channel. 1.12
///   carries no second per-cast display string on the wire; the one place the reference's own text
///   *does* differ from the spell's name is the stock channel bar's `CHANNELING` word
///   (`benilla-app`'s `ui_cast.rs`, `AttributesEx` bit 29), and that is an argument of
///   `SPELLCAST_CHANNEL_START` for the local player only, not a per-unit field. No consumer in the
///   corpus reads this position — both destructure it as `_`.
/// - **6 `isTradeskill`.** nil. 1.12 has no tradeskill column in `Spell.dbc` and no wire bit for
///   it; a modern client answers it from recipe data this client's `Spell.dbc` does not carry.
///   pfUI reads it to merge a queued craft stack into one long bar (`castbar.lua:57`), and nil
///   simply leaves each craft its own bar — a feature not drawn, not a bar drawn wrong.
/// - **7 `castID`.** nil. 1.12 has no per-cast identifier anywhere on the wire; the modern one
///   arrived with the `UNIT_SPELLCAST_*` GUID payloads.
/// - **8 `notInterruptible`** (cast) / **7** (channel). nil, which reads as false —
///   "interruptible", and in 1.12 every cast is: there is no uninterruptible-cast flag in the
///   client, in `Spell.dbc` or on the wire for one to be read off.
/// - **10**, between `spellID` and `delayMs` in the cast form. nil: upstream puts *something*
///   there (pfUI skips exactly one slot to reach `delayMs` at 11) and nothing in this tree or the
///   addon corpus says what, so it is left empty rather than guessed at.
fn cast_info(
    lua: &Lua,
    model: &Model,
    token: &str,
    want_channel: bool,
) -> mlua::Result<MultiValue> {
    let Some(cast) = model.unit_cast(token, want_channel) else {
        return Ok(MultiValue::from_vec(vec![Value::Nil]));
    };
    // Name and icon off the same `spell_display` every other `C_Spell` getter reads, so the bar's
    // label and a caller's own `GetSpellName(spellID)` are one string, not two that can drift. An
    // id with no display anywhere (no book slot, no probe) answers nothing at all rather than a
    // nameless window: every consumer's existence test is `if not name`, so a nil name has to mean
    // "no cast to draw" or it draws an unlabelled bar off a real window.
    let Some(display) = display(model, cast.spell_id) else {
        return Ok(MultiValue::from_vec(vec![Value::Nil]));
    };
    let name = Value::String(lua.create_string(&display.name)?);
    let icon = match display.icon {
        Some(p) => Value::String(lua.create_string(&p)?),
        None => Value::Nil,
    };
    // ms, not seconds: the corpus does `startMs / 1000` and compares `endMs > GetTime() * 1000`.
    let ms = |secs: f64| Value::Number(secs * 1000.0);
    let mut out = vec![
        name.clone(),
        // 2 `text`: the same string as `name` — see this function's note.
        name,
        icon,
        ms(cast.start),
        ms(cast.end),
        // 6 isTradeskill, then 7 castID (cast form) / notInterruptible (channel form).
        Value::Nil,
        Value::Nil,
    ];
    if !want_channel {
        // 8 notInterruptible, the field the channel form does not have.
        out.push(Value::Nil);
    }
    out.push(Value::Integer(i64::from(cast.spell_id)));
    if !want_channel {
        // 10 upstream's unidentified slot, then 11 delayMs.
        out.push(Value::Nil);
        out.push(Value::Integer(i64::from(cast.delay_ms)));
    }
    Ok(MultiValue::from_vec(out))
}

/// The seven schools in `Spell.dbc` order, in English: `GetSpellSchool`'s locale-independent name
/// and `GetSchoolString`'s fallback where `SPELL_SCHOOL<n>_CAP` is not loaded.
pub(super) const SCHOOL_NAMES: [&str; 7] = [
    "Physical", "Holy", "Fire", "Nature", "Frost", "Shadow", "Arcane",
];

/// `UnitPowerType`'s numbering as the tokens `GetSpellPowerCost` names a cost by.
const POWER_TOKENS: [&str; 5] = ["MANA", "RAGE", "FOCUS", "ENERGY", "HAPPINESS"];

/// nampower's `SpellModOp` numbers for the three modifiers the info getters fold in.
const MOD_RANGE: u8 = 5;
const MOD_RADIUS: u8 = 6;
const MOD_CAST_TIME: u8 = 10;
const MOD_COST: u8 = 14;

/// `GetSchoolString(schoolMask)`: the school a single-bit mask names, read from the client's own
/// `SPELL_SCHOOL<n>_CAP` strings so a localized client answers in its language. 1.12 has no
/// multi-school spells, so any other mask is upstream's documented `"Unknown"`.
fn school_string(lua: &Lua, mask: i64) -> String {
    let index = (0..7).find(|bit| mask == 1 << bit);
    let Some(index) = index else {
        return "Unknown".to_string();
    };
    lua.globals()
        .get::<Option<String>>(format!("SPELL_SCHOOL{index}_CAP"))
        .ok()
        .flatten()
        .unwrap_or_else(|| SCHOOL_NAMES[index].to_string())
}

/// What a spell costs the player: the power type, the amount, whether that amount is per second,
/// and the percent-of-base-resource column.
pub(super) struct Cost {
    pub(super) power_type: i64,
    pub(super) amount: i64,
    pub(super) funnel: bool,
    pub(super) percent: i64,
}

/// A spell's [`Cost`], or `None` for an id nothing can name.
///
/// The flat `ManaCost` column with the player's cost modifier applied (talents such as Frost
/// Channeling), in the unit the player reads: rage is stored in tenths, so Heroic Strike's 150 is
/// 15. A spell that drains power per second reports that rate instead and says so. The
/// reference's cost helper (`0x6e31b0`) also adds a per-level term and a percentage of base
/// power; neither is applied here, so a percentage-cost spell reports its flat column, 0.
pub(super) fn cost(model: &Model, spell_id: u32) -> Option<Cost> {
    let (power_type, flat) = match data::int(model, spell_id, "powerType") {
        Some(power_type) => (
            power_type,
            data::int(model, spell_id, "manaCost").unwrap_or(0),
        ),
        None => {
            let x = model.spell_mechanic_probe.as_ref()?(spell_id)?;
            (i64::from(x.power_type), i64::from(x.mana_cost))
        }
    };
    let per_second = data::int(model, spell_id, "manaPerSecond").unwrap_or(0);
    let funnel = per_second > 0;
    let raw = if funnel {
        per_second as f64
    } else {
        data::modified(model, spell_id, MOD_COST, flat as f64)
    };
    let shown = if power_type == 1 { raw / 10.0 } else { raw };
    Some(Cost {
        power_type,
        amount: shown.max(0.0).round() as i64,
        funnel,
        percent: data::int(model, spell_id, "manaCostPercentage").unwrap_or(0),
    })
}

/// The player's cast time for a spell in milliseconds: `SpellCastTimes.dbc` at the player's level
/// with the cast-time modifier applied. 0 for an instant, a passive, and wherever the host has no
/// cast-time table. Cast speed (haste) is not folded in.
pub(super) fn cast_time_ms(model: &Model, spell_id: u32) -> i64 {
    let base = data::detail(model, spell_id).map_or(0, |d| d.cast_time_ms);
    if base == 0 {
        return 0;
    }
    data::modified(model, spell_id, MOD_CAST_TIME, f64::from(base))
        .max(0.0)
        .round() as i64
}

/// The player's `(min, max)` range for a spell in yards, the maximum with the range modifier
/// applied. `(0, 0)` for a melee or self spell and wherever the host has no range table.
pub(super) fn range(model: &Model, spell_id: u32) -> (f64, f64) {
    let row = data::int(model, spell_id, "rangeIndex")
        .and_then(|i| u32::try_from(i).ok())
        .and_then(|i| model.spell_range_probe.as_ref()?(i));
    match row {
        Some((min, max, _)) if max > 0.0 => (
            f64::from(min),
            data::modified(model, spell_id, MOD_RANGE, f64::from(max)).max(0.0),
        ),
        Some((min, _, _)) => (f64::from(min), 0.0),
        None => (0.0, 0.0),
    }
}

/// A spell's `SpellRange.dbc` `(min, max)` in yards as the table holds them, with no modifier
/// applied: SuperWoW's `SpellInfo` pair, which describes the spell rather than the caster.
/// `None` where the host carries no spell detail or no range table.
pub(in crate::script) fn table_range(model: &Model, spell_id: u32) -> Option<(f64, f64)> {
    let index = u32::try_from(data::int(model, spell_id, "rangeIndex")?).ok()?;
    let (min, max, _) = model.spell_range_probe.as_ref()?(index)?;
    Some((f64::from(min), f64::from(max)))
}

/// `(base, modified)` AOE radius in yards — the largest radius any effect carries, bare and with
/// the player's radius modifier — or `None` for a spell with no radius.
pub(super) fn radius(model: &Model, spell_id: u32) -> Option<(f64, f64)> {
    let base = f64::from(data::detail(model, spell_id)?.radius);
    (base > 0.0).then(|| {
        (
            base,
            data::modified(model, spell_id, MOD_RADIUS, base).max(0.0),
        )
    })
}

/// Whether a spell is passive: `Attributes` bit 6 where the host's `Spell.dbc` answers, the book
/// slot's own flag otherwise. `None` for an id neither knows.
pub(super) fn passive(model: &Model, spell_id: u32) -> Option<bool> {
    if let Some(attributes) = data::int(model, spell_id, "attributes") {
        return Some(attributes & data::ATTR_PASSIVE != 0);
    }
    find_slot(model, spell_id)
        .and_then(|(slot, bank)| book_slot(model, slot, bank))
        .map(|s| s.passive)
}

/// `ResetsMeleeSwing`'s rule, the server's `IsMeleeAttackResetSpell`: the cast carries the
/// auto-attack interrupt bit and is not flagged to leave the combat timers alone (Slam). Read off
/// the row where the host has one, the lookup's own answer otherwise.
fn resets_melee_swing(model: &Model, spell_id: u32) -> bool {
    const INTERRUPT_AUTOATTACK: i64 = 0x08;
    const EX2_NO_RESET: i64 = 0x2_0000;
    match (
        data::int(model, spell_id, "interruptFlags"),
        data::int(model, spell_id, "attributesEx2"),
    ) {
        (Some(interrupt), Some(ex2)) => {
            interrupt & INTERRUPT_AUTOATTACK != 0 && ex2 & EX2_NO_RESET == 0
        }
        _ => display(model, spell_id).is_some_and(|d| d.resets_melee_swing),
    }
}

/// The ten facts both `GetSpellInfo` shapes carry, for one spell id.
struct Info {
    name: String,
    rank: String,
    icon: Option<String>,
    cost: i64,
    funnel: bool,
    power_type: i64,
    cast_time: i64,
    min_range: f64,
    max_range: f64,
    spell_id: u32,
}

/// [`Info`] for a spell, or `None` for an id nothing can name. `slot` is the book slot the caller
/// reached the spell through, whose name, rank and icon win: a slot carries the live icon the
/// player is looking at (Attack shows the equipped weapon).
fn info(model: &Model, spell_id: u32, slot: Option<&SpellSlotView>) -> Option<Info> {
    let (name, rank, icon) = match slot {
        Some(s) => (s.name.clone(), s.rank.clone(), s.texture.clone()),
        None => {
            let d = display(model, spell_id)?;
            (d.name, d.rank, d.icon)
        }
    };
    let cost = cost(model, spell_id);
    let (min_range, max_range) = range(model, spell_id);
    Some(Info {
        name,
        // Rankless is `""`, as 1.12's `GetSpellName` and SuperWoW's `SpellInfo` both answer.
        rank: rank.unwrap_or_default(),
        icon,
        cost: cost.as_ref().map_or(0, |c| c.amount),
        funnel: cost.as_ref().is_some_and(|c| c.funnel),
        power_type: cost.as_ref().map_or(0, |c| c.power_type),
        cast_time: if passive(model, spell_id) == Some(true) {
            0
        } else {
            cast_time_ms(model, spell_id)
        },
        min_range,
        max_range,
        spell_id,
    })
}

/// The spell a cast verb's first argument names, which must be one the player can cast: a
/// **number** is that exact spell and has to sit in the player's book, a **name** is
/// `CastSpellByName`'s resolver (highest rank, or the `(Rank N)` asked for, passives excluded).
fn castable(model: &Model, spell: &Value) -> Option<u32> {
    match spell {
        Value::Integer(_) | Value::Number(_) => {
            let id = data::ident(model, spell)?;
            model
                .spellbook
                .slots
                .iter()
                .any(|s| s.spell_id == id)
                .then_some(id)
        }
        Value::String(s) => {
            let text = s.to_str().ok()?;
            // `/cast !Name`'s marker, which `CastSpellNoToggle` accepts and drops.
            let name = text.strip_prefix('!').unwrap_or(&text);
            crate::script::resolve_spell_by_name(&model.spellbook, name).map(|slot| slot.spell_id)
        }
        _ => None,
    }
}

/// Queues `spell_id` at `unit` on the queues `CastSpellByName(name, unit)` fills: the mouseover
/// queue for `"mouseover"`, the GUID-directed one for any other live unit. `false`, and nothing
/// queued, for a token that names no live unit.
pub(super) fn queue_at_unit(model: &mut Model, spell_id: u32, unit: &str) -> bool {
    if unit.eq_ignore_ascii_case("mouseover") && model.mouseover_override.is_none() {
        model.mouseover_spell_casts.push(spell_id);
        return true;
    }
    match model.unit(unit).map(|u| u.guid).filter(|g| *g != 0) {
        Some(guid) => {
            model.unit_spell_casts.push((spell_id, guid));
            true
        }
        None => false,
    }
}

/// `CastSpellNoToggle(name | spellID [, unit])`: `CastSpellByName` that never switches an active
/// spell off, which is what `/cast !Name` asks for. `true` where the spell is on afterwards as far
/// as this client can tell — it was already on, or the cast was queued — `false` otherwise.
///
/// The two toggles are the ones upstream names: the live auto-repeat spell (Shoot, Auto Shot),
/// and an aura of the spell's own id on the player (a form, stance, aspect or seal). A request
/// for an auto-repeat spell while a *different* one repeats is refused rather than queued, so it
/// cannot break the running one.
fn cast_no_toggle(model: &mut Model, spell: &Value, unit: &Value) -> bool {
    let Some(spell_id) = castable(model, spell) else {
        return false;
    };
    let repeating = model.self_cast.auto_repeat_spell;
    if repeating == spell_id {
        return true;
    }
    if model
        .auras
        .get("player")
        .is_some_and(|list| list.iter().any(|a| a.helpful && a.spell_id == spell_id))
    {
        return true;
    }
    if repeating != 0 && display(model, spell_id).is_some_and(|d| d.auto_repeat) {
        return false;
    }
    match unit {
        Value::String(token) => match token.to_str() {
            Ok(token) => queue_at_unit(model, spell_id, &token),
            Err(_) => false,
        },
        _ => {
            model.spell_casts.push(spell_id);
            true
        }
    }
}

pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;

    // "Exists in Spell.dbc", not "is in my book" — that is `IsSpellKnown` below. A host-less VM
    // can only see the book, so there it answers the narrower question. `IsSpellDataCached` is
    // the same answer under the modern loader's name: every spell that exists is always loaded.
    for name in ["DoesSpellExist", "IsSpellDataCached"] {
        t.set(
            name,
            lua.create_function(|lua, ident: Value| {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                Ok(data::ident(&model, &ident).is_some_and(|id| data::exists(&model, id)))
            })?,
        )?;
    }

    // `RequestLoadSpellData(spellIdentifier)`: nothing to load — the data is local — so the
    // result event fires before the call returns, `(spellID, 1)` for a spell that exists and
    // `(spellID, nil)` for an id no spell owns. An identifier that names no id fires nothing.
    t.set(
        "RequestLoadSpellData",
        lua.create_function(|lua, ident: Value| {
            let found = {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                data::ident(&model, &ident).map(|id| (id, data::exists(&model, id)))
            };
            if let Some((id, exists)) = found {
                let success = if exists {
                    ScriptValue::Int(1)
                } else {
                    ScriptValue::Nil
                };
                crate::script::tick::fire_event_into(
                    lua,
                    "SPELL_DATA_LOAD_RESULT",
                    vec![ScriptValue::Int(i64::from(id)), success],
                );
            }
            Ok(())
        })?,
    )?;

    t.set(
        "GetSpellName",
        lua.create_function(|lua, ident: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(data::ident(&model, &ident)
                .and_then(|id| display(&model, id))
                .map(|d| d.name))
        })?,
    )?;

    t.set(
        "GetSpellTexture",
        lua.create_function(|lua, ident: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(data::ident(&model, &ident)
                .and_then(|id| display(&model, id))
                .and_then(|d| d.icon))
        })?,
    )?;

    // GetSpellSubtext(spellIdentifier): the rank line, the one piece of "subtext" this book
    // carries; nil for a rankless spell.
    t.set(
        "GetSpellSubtext",
        lua.create_function(|lua, ident: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(data::ident(&model, &ident)
                .and_then(|id| display(&model, id))
                .and_then(|d| d.rank)
                .filter(|r| !r.is_empty()))
        })?,
    )?;

    // GetSpellDispelType(spellID): `Spell.dbc`'s `Dispel` id — the dispel class an aura belongs
    // to — and **0** for a spell that has none and for an id nothing can name, as upstream
    // documents.
    //
    // The **raw id**, not `SpellDispelType.dbc`'s localized name: the caller maps it itself, and
    // pfUI's debuff library keys its own `dispelTypeMap` on the number (`libs/libdebuff.lua:379`),
    // so a name would make a localized realm answer something that table cannot match. Its guard
    // is `if dispelId and dispelId > 0`, which reads 0 as "none".
    //
    // The call site is hot and unguarded: `libdebuff` calls it once per debuff while walking aura
    // slots 33-48 for a unit, in combat, which is exactly when the debuff display matters.
    t.set(
        "GetSpellDispelType",
        lua.create_function(|lua, ident: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(data::ident(&model, &ident)
                .and_then(|id| display(&model, id))
                .map_or(0, |d| d.dispel))
        })?,
    )?;

    // GetSpellMechanicByID(spellID) → `(mechanicID, enUS name)`. The spell-level `Spell.dbc`
    // `Mechanic` column plus that row's `SpellMechanic.dbc` name.
    //
    // The three-way answer is the consumer's own spec, written in its comment
    // (`SuperCleveRoidMacros/ClassicAPI.lua:252-255`): **nothing at all** for an id no spell owns,
    // **0** for a real spell with no mechanic, and the id otherwise. It replaces a hand-kept
    // spellID → mechanic table, so a wrong 0 would quietly reclassify crowd control as ordinary
    // damage — which is why "unknown" and "none" must not collapse into one answer here.
    //
    // The name is the second return and is `nil` when `SpellMechanic.dbc` has no row for the id;
    // the id is what the consumer branches on.
    t.set(
        "GetSpellMechanicByID",
        lua.create_function(|lua, ident: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(x) =
                data::ident(&model, &ident).and_then(|id| model.spell_mechanic_probe.as_ref()?(id))
            else {
                return Ok(MultiValue::new());
            };
            Ok(MultiValue::from_vec(vec![
                Value::Integer(i64::from(x.mechanic)),
                x.mechanic_name
                    .and_then(|n| lua.create_string(&n).ok())
                    .map_or(Value::Nil, Value::String),
            ]))
        })?,
    )?;

    // GetSpellEffectMechanics(spellID) → `{m1, m2, m3}`, the per-effect `EffectMechanic[3]`
    // column, where `GetSpellMechanicByID` above reads only the spell-level `Mechanic` one.
    //
    // The two are not the same question and the consumer says why
    // (`SuperCleveRoidMacros/ClassicAPI.lua:259-263`): "vanilla stores some mechanics on an
    // effect instead — Rake's bleed is effect-level, so GetSpellMechanicByID returns 0 but this
    // returns {0,15,0}". A macro conditional that asks whether its target is bleeding gets the
    // wrong answer from the spell-level field alone.
    //
    // Same three-way answer as its sibling, for the same reason: **nothing** for an id no spell
    // owns, and a table of three numbers otherwise, with `0` in a slot meaning that effect
    // carries no mechanic. A table of zeros and no table at all must stay distinguishable.
    t.set(
        "GetSpellEffectMechanics",
        lua.create_function(|lua, ident: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(x) =
                data::ident(&model, &ident).and_then(|id| model.spell_mechanic_probe.as_ref()?(id))
            else {
                return Ok(Value::Nil);
            };
            let out = lua.create_table()?;
            for (i, m) in x.effect_mechanics.iter().enumerate() {
                out.set(i + 1, *m)?;
            }
            Ok(Value::Table(out))
        })?,
    )?;

    // GetSpellPowerCost(spellIdentifier) → an **array of cost rows**, not a number: the consumer
    // reads `costs[1].cost` (`SuperCleveRoidMacros/Core.lua:670-672`), so the shape is a list even
    // though 1.12 has exactly one cost per spell. **nil** for an id no spell owns and for a spell
    // that costs nothing, so `if costs then` is the whole "does it cost power" test.
    //
    // The row is upstream's `SpellPowerCostInfo`: the power type and its token, the cost the
    // player pays ([`cost`] has what that folds in and what it does not), `minCost` equal to it,
    // the percent-of-base column, and the three fields 1.12 has no source for at their fixed
    // values.
    t.set(
        "GetSpellPowerCost",
        lua.create_function(|lua, ident: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(c) = data::ident(&model, &ident).and_then(|id| cost(&model, id)) else {
                return Ok(Value::Nil);
            };
            if c.amount == 0 && c.percent == 0 {
                return Ok(Value::Nil);
            }
            let row = lua.create_table()?;
            row.set("type", c.power_type)?;
            row.set(
                "name",
                usize::try_from(c.power_type)
                    .ok()
                    .and_then(|i| POWER_TOKENS.get(i))
                    .copied(),
            )?;
            row.set("cost", c.amount)?;
            row.set("minCost", c.amount)?;
            row.set("costPercent", c.percent)?;
            row.set("costPerSec", 0)?;
            row.set("requiredAuraID", 0)?;
            row.set("hasRequiredAura", false)?;
            let out = lua.create_table()?;
            out.set(1, row)?;
            Ok(Value::Table(out))
        })?,
    )?;

    // GetSpellInfo(spellIdentifier) -> a table, upstream's ten keys: `name`, `iconID` (a texture
    // **path** — 1.12 has no file ids), `castTime`, `minRange`, `maxRange`, `spellID`, and the
    // four it adds beyond the modern shape, `rank`, `cost`, `isFunnel`, `powerType`. nil for an
    // identifier that names no spell. The positional bare global reads the same [`info`].
    t.set(
        "GetSpellInfo",
        lua.create_function(|lua, ident: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(i) = data::ident(&model, &ident).and_then(|id| info(&model, id, None)) else {
                return Ok(Value::Nil);
            };
            let out = lua.create_table()?;
            out.set("name", i.name)?;
            out.set("iconID", i.icon)?;
            out.set("castTime", i.cast_time)?;
            out.set("minRange", i.min_range)?;
            out.set("maxRange", i.max_range)?;
            out.set("spellID", i.spell_id)?;
            out.set("rank", i.rank)?;
            out.set("cost", i.cost)?;
            out.set("isFunnel", i.funnel)?;
            out.set("powerType", i.power_type)?;
            Ok(Value::Table(out))
        })?,
    )?;

    t.set(
        "IsSpellPassive",
        lua.create_function(|lua, ident: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(data::ident(&model, &ident).and_then(|id| passive(&model, id)) == Some(true))
        })?,
    )?;

    // GetSpellReagents(spellID) -> an array of { itemID, count } tables, the modern shape. Backed
    // by `Spell.dbc`'s `Reagent[8]`/`ReagentCount[8]` columns, which `benilla-formats` already
    // parses (`spells/display.rs`); `SpellLookup::reagents` drops the empty rows, so `[1]` is the
    // first real reagent rather than whichever column happened to be filled.
    //
    // Answers an **empty table** for a spell that needs no reagents, and **nil** for a spell id
    // nothing knows about — a caller's `if reagents and reagents[1]` (pfUI,
    // `modules/actionbar.lua:1553`) reads both correctly, and the two cases are genuinely
    // different: "this spell is free" is not "there is no such spell".
    t.set(
        "GetSpellReagents",
        lua.create_function(|lua, ident: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(d) = data::ident(&model, &ident).and_then(|id| display(&model, id)) else {
                return Ok(Value::Nil);
            };
            let out = lua.create_table()?;
            for (i, (item_id, count)) in d.reagents.iter().enumerate() {
                let row = lua.create_table()?;
                row.set("itemID", *item_id)?;
                row.set("count", *count)?;
                out.set(i + 1, row)?;
            }
            Ok(Value::Table(out))
        })?,
    )?;

    // IsSpellKnown(spellID [, isPet]): "has a spellbook button", the strict half of upstream's
    // split — `IsPlayerSpell` is the broad one. `isPet` asks the pet's book instead of the
    // player's, never both.
    t.set(
        "IsSpellKnown",
        lua.create_function(|lua, (ident, is_pet): (Value, Value)| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(id) = data::ident(&model, &ident) else {
                return Ok(false);
            };
            let pet = !matches!(is_pet, Value::Nil | Value::Boolean(false));
            let slots = if pet {
                &model.pet_book.slots
            } else {
                &model.spellbook.slots
            };
            Ok(slots.iter().any(|s| s.spell_id == id))
        })?,
    )?;

    t.set(
        "IsCurrentSpell",
        lua.create_function(|lua, ident: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(data::ident(&model, &ident)
                .and_then(|id| find_slot(&model, id))
                .and_then(|(slot, bank)| book_slot(&model, slot, bank))
                .is_some_and(|s| s.current))
        })?,
    )?;

    // GetSpellCooldown(spellIdentifier) -> one `SpellCooldownInfo` table, or nil for an identifier
    // that names no spell: `startTime` and `duration` in `GetTime()` seconds (both 0 when nothing
    // runs), `isEnabled`, `modRate` fixed at 1, and `isOnGCD`.
    //
    // The cooldown is the book slot's, the same one the stock slot-indexed `GetSpellCooldown`
    // reports, so a spell only the pet's book holds reports the pet's. `isOnGCD` is told from the
    // row: the running cooldown is no longer than the spell's `StartRecoveryTime` and is not the
    // spell's own (longer or absent) recovery.
    t.set(
        "GetSpellCooldown",
        lua.create_function(|lua, ident: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(id) = data::ident(&model, &ident).filter(|&id| data::exists(&model, id))
            else {
                return Ok(Value::Nil);
            };
            let now: f64 = lua.globals().get("__benilla_now").unwrap_or(0.0);
            let cooldown = find_slot(&model, id)
                .and_then(|(slot, bank)| book_slot(&model, slot, bank))
                .and_then(|s| s.cooldown);
            let (start, duration, enabled, running_ms) = match cooldown {
                Some((start_ms, duration_ms, enabled)) => {
                    let (start, duration) =
                        (start_ms as f64 / 1000.0, f64::from(duration_ms) / 1000.0);
                    if start + duration > now || !enabled {
                        (start, duration, enabled, i64::from(duration_ms))
                    } else {
                        (0.0, 0.0, true, 0)
                    }
                }
                None => (0.0, 0.0, true, 0),
            };
            let gcd = data::int(&model, id, "startRecoveryTime").unwrap_or(0);
            let own = data::int(&model, id, "recoveryTime")
                .unwrap_or(0)
                .max(data::int(&model, id, "categoryRecoveryTime").unwrap_or(0));
            let out = lua.create_table()?;
            out.set("startTime", start)?;
            out.set("duration", duration)?;
            out.set("isEnabled", enabled)?;
            out.set("modRate", 1)?;
            out.set(
                "isOnGCD",
                running_ms > 0 && running_ms <= gcd && (own == 0 || own > running_ms),
            )?;
            Ok(Value::Table(out))
        })?,
    )?;

    // IsSpellUsable(spellID|name|link) -> isUsable, insufficientPower, off the live per-spell map
    // `ui_action::state` pushes: the reference's own usable walk (`0x6e3d60`), the same answer the
    // action bar greys its buttons with. Upstream's own list of what makes a spell unusable is
    // "hasn't learned it, lacks mana or reagents, reactive conditions haven't been met" — not
    // cooldown, and the walk agrees ("a running cooldown never greys here",
    // `spell/usable.rs` leg 11), so `GetSpellCooldown` stays the question about cooldowns.
    //
    // For a reactive ability the walk is the only right answer: Overpower greys on the caster's
    // combo-point byte (leg 5, `PLAYER_FIELD_BYTES` byte 1 — the byte the server sets when the
    // proc banks), so it is usable only inside the proc window, where "known and off cooldown"
    // would show it nearly always.
    //
    // pfUI's reactive indicator is the caller and it passes a **name**:
    // `C_Spell.IsSpellUsable(icon.spellName)` (`modules/nampower.lua:130`, for Overpower, Revenge,
    // Execute, Riposte, Mongoose Bite and Counterattack). It hands the answer straight to
    // `SetShown`, so both returns stay booleans as upstream's are — a numeric 0 is truthy in Lua
    // and would show every icon forever.
    t.set(
        "IsSpellUsable",
        lua.create_function(|lua, ident: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(data::ident(&model, &ident)
                .and_then(|id| model.spell_usable.get(&id))
                .map_or((false, false), |u| (u.usable, u.out_of_power)))
        })?,
    )?;

    // UnitCastingInfo(unit) / UnitChannelInfo(unit), and the no-argument pair upstream lists
    // beside them (`docs/classic-api-functions.md`, the Spell section), which are the same two
    // asked about `"player"` — Classic's own legacy spelling of them. pfUI's `libdebuff.lua:887`
    // calls `C_Spell.ChannelInfo()` exactly that way, for the spell name alone.
    //
    // [`cast_info`] carries the whole contract: the two return shapes, the millisecond unit, and
    // every position this client leaves nil with the reason.
    for (name, channel) in [("UnitCastingInfo", false), ("UnitChannelInfo", true)] {
        t.set(
            name,
            lua.create_function(move |lua, unit: String| {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                cast_info(lua, &model, &unit, channel)
            })?,
        )?;
    }
    for (name, channel) in [("CastingInfo", false), ("ChannelInfo", true)] {
        t.set(
            name,
            lua.create_function(move |lua, ()| {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                cast_info(lua, &model, "player", channel)
            })?,
        )?;
    }

    t.set(
        "GetSchoolString",
        lua.create_function(|lua, mask: Value| {
            Ok(school_string(
                lua,
                data::number(&mask).map_or(0, |n| n as i64),
            ))
        })?,
    )?;

    // CanDualWield(): whether an off-hand weapon can be equipped, which is "has learned Dual
    // Wield" — the bit the item-requirement feed already carries for the off-hand slot test. Not
    // spell-specific at all, but ClassicAPI files it under `C_Spell`.
    t.set(
        "CanDualWield",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(model.player_req.can_dual_wield)
        })?,
    )?;

    // CastAtCursor(spellIDOrName): the spell is resolved as [`castable`] resolves it and queued
    // exactly as `CastSpellByName` queues it. `true` when a cast was queued, `false` for a spell
    // the book does not hold.
    //
    // The placement half is not built: a ground-target spell raises its reticle for the click
    // rather than landing under the cursor, so `true` here means "the cast was started".
    t.set(
        "CastAtCursor",
        lua.create_function(|lua, spell: Value| {
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            let Some(id) = castable(&model, &spell) else {
                return Ok(false);
            };
            model.spell_casts.push(id);
            Ok(true)
        })?,
    )?;

    // CastAtUnit(spellIDOrName, unit [, placeGroundSpell]): the cast goes at `unit` without
    // touching the selection, on the two queues `CastSpellByName(name, unit)` fills —
    // `"mouseover"` on SuperWoW's `"CLICK"` queue, any other live unit GUID-directed. `true` when
    // queued; `false` for a spell the book does not hold and for a unit that is not there.
    // `placeGroundSpell` is accepted and unread: nothing here drops a reticle at a unit's feet.
    t.set(
        "CastAtUnit",
        lua.create_function(|lua, (spell, unit): (Value, Option<String>)| {
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            let (Some(id), Some(unit)) = (castable(&model, &spell), unit) else {
                return Ok(false);
            };
            Ok(queue_at_unit(&mut model, id, &unit))
        })?,
    )?;

    // `CancelSpellByID(id)`: an aura of the player's by that id first, the cast in flight second.
    //
    // The call an addon actually makes is on a buff button: pfUI's buff bar cancels with
    // `C_Spell.CancelSpellByID(this.spellId)` on a right click (`modules/buff.lua:153`), where
    // the 1.12 buff bar it replaces calls `CancelPlayerBuff`.
    //
    // So the id is looked for among the player's own auras and cancelled through the same queue
    // `CancelPlayerBuff` and `CancelUnitBuff` use — one `u32` on `CMSG_CANCEL_AURA` — behind the
    // same `cancel_authorized` gate, so a buff the reference refuses to drop is still refused.
    // Only with no such aura does it fall through to stopping the cast.
    t.set(
        "CancelSpellByID",
        lua.create_function(|lua, spell_id: Value| {
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            let hit = data::ident(&model, &spell_id).and_then(|id| {
                model.auras.get("player").and_then(|list| {
                    list.iter()
                        .find(|a| a.spell_id == id && crate::script::aura::cancel_authorized(a))
                        .map(|a| a.spell_id)
                })
            });
            match hit {
                Some(id) => model.cancel_aura_requests.push(id),
                None => {
                    if model.casting {
                        model.spell_stop = true;
                    }
                }
            }
            Ok(())
        })?,
    )?;

    // `CancelSpellByName(name)`: the first of the player's **buffs** whose spell name matches,
    // case-insensitively and without rank parsing, cancelled on the same queue and behind the
    // same gate as `CancelSpellByID`. A name no buff carries does nothing.
    t.set(
        "CancelSpellByName",
        lua.create_function(|lua, name: Value| {
            let Value::String(name) = name else {
                return Ok(());
            };
            let Ok(name) = name.to_str() else {
                return Ok(());
            };
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            let hit = model.auras.get("player").and_then(|list| {
                list.iter()
                    .filter(|a| a.helpful)
                    .find(|a| {
                        let known = a
                            .name
                            .clone()
                            .or_else(|| display(&model, a.spell_id).map(|d| d.name));
                        known.is_some_and(|n| n.eq_ignore_ascii_case(&name))
                    })
                    .filter(|a| crate::script::aura::cancel_authorized(a))
                    .map(|a| a.spell_id)
            });
            if let Some(id) = hit {
                model.cancel_aura_requests.push(id);
            }
            Ok(())
        })?,
    )?;

    // The melee-timing predicates. 1.12 answers none of these about a *spell*:
    // `IsAttackAction`/`IsAutoRepeatAction` exist for an **action bar slot** only, so a spell the
    // player has not placed on a bar cannot be asked at all — the same gap `IsSpellUsable` and
    // `IsSpellInRange` fill, and the reason a condition engine wants them keyed by id.
    for (name, read) in [
        // `IsNextMeleeSpell(id)`: queued on the server's melee slot instead of cast — Heroic
        // Strike, Raptor Strike, Maul.
        ("IsNextMeleeSpell", 0u8),
        // `IsRangedAutoAttackSpell(id)`: the auto-repeat flag, which is Auto Shot and wand Shoot.
        ("IsRangedAutoAttackSpell", 1),
        // `ResetsMeleeSwing(id)`: casting it restarts the swing timer.
        ("ResetsMeleeSwing", 2),
    ] {
        t.set(
            name,
            lua.create_function(move |lua, ident: Value| {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                let Some(id) = data::ident(&model, &ident) else {
                    return Ok(false);
                };
                Ok(match read {
                    0 => display(&model, id).is_some_and(|d| d.on_next_swing),
                    1 => display(&model, id).is_some_and(|d| d.auto_repeat),
                    _ => resets_melee_swing(&model, id),
                })
            })?,
        )?;
    }

    // `IsAutoAttackSpell(id)`: the **melee** auto-attack, which in 1.12 is one specific spell
    // rather than an attribute — id 6603, "Attack", the same constant `ui_spellbook.rs` uses for
    // the auto-attack action slot. Not an attribute test, because no bit marks it: the ranged
    // half above has the auto-repeat flag, and the melee half is this id.
    t.set(
        "IsAutoAttackSpell",
        lua.create_function(|lua, ident: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(data::ident(&model, &ident) == Some(data::ATTACK))
        })?,
    )?;

    // `IsSpellInRange(id [, unit])`: the namespaced spelling of the global nampower publishes
    // (`compat/nampower.rs`), delegated so the range law has one owner.
    t.set(
        "IsSpellInRange",
        lua.create_function(|lua, args: mlua::MultiValue| {
            let f: mlua::Function = lua.globals().get("IsSpellInRange")?;
            f.call::<mlua::MultiValue>(args)
        })?,
    )?;

    Ok(t)
}

/// The bare globals upstream lists in the same section as `C_Spell` — its own heading in
/// `docs/classic-api-functions.md` reads "Spell (`C_Spell`, plus several bare globals)".
///
/// Where a bare name and a namespaced one are the same function, the global is **the very same
/// function value** the table holds, lifted out of it rather than written twice: a caller cannot
/// get one answer from `IsSpellKnown` and a different one from `C_Spell.IsSpellKnown`. The ones
/// written out here differ from their namespaced twin in shape or in the arguments they take.
pub(super) fn install_globals(lua: &Lua, t: &Table) -> mlua::Result<()> {
    let g = lua.globals();

    // `IsSpellKnown(spellID [, isPet])`: not a 1.12 name (`reference/1.12-globals.tsv` has no row
    // for it — 1.12 asks "do I know this" only by walking the book with
    // `GetSpellName(i, "spell")`). pfUI's `modules/bags.lua:703` calls it bare, keyed by spell id,
    // to decide which extract / disenchant button its bag frame may show.
    //
    // `CancelSpellByName` is bare in upstream's own heading; `CanDualWield` is a bare global
    // there too.
    for name in ["IsSpellKnown", "CancelSpellByName", "CanDualWield"] {
        g.set(name, t.get::<Value>(name)?)?;
    }
    // `UnitCastingInfo`/`UnitChannelInfo` as bare globals, which is how an addon written for a
    // later client calls them — `Cinematic/Camera.lua:632` and five siblings, six calls of each.
    // The **same function values** the table holds, so the whole contract (the two return shapes,
    // milliseconds, every position this client leaves nil and why) stays in `cast_info` alone.
    //
    // Upstream deliberately leaves these two names unset, so an addon's
    // `_G.UnitCastingInfo or <fallback>` keeps its combat-log scraper for remote units. Here the
    // model carries other units' casts off the wire, so the global is the better answer and the
    // fallback is not needed.
    //
    // Not exported bare: `CastingInfo`/`ChannelInfo`, the no-argument pair. They are `C_Spell`'s
    // legacy spelling here and nothing on this install calls them bare — pfUI reaches the one it
    // wants through the namespace (`libdebuff.lua:887`).
    for name in ["UnitCastingInfo", "UnitChannelInfo"] {
        g.set(name, t.get::<Value>(name)?)?;
    }

    // `GetSpellInfo` as a **bare global**: positional where `C_Spell.GetSpellInfo` answers with a
    // table, and with 1.12's `(slot, bookType)` overload beside the identifier forms — a caller
    // picks the spelling that matches the shape it destructures.
    //
    // **Ten returns**: `name, rank, icon, cost, isFunnel, powerType, castTime, minRange,
    // maxRange, spellID`. The consumer states that shape: SuperCleveRoidMacros walks its book
    // with `local spellName, spellRank, texture, _, _, _, _, _, _, spellId = GetSpellInfo(i,
    // bookType)` and its own comment says "returns the spellID as the 10th value… replacing
    // GetSpellName + GetSpellTexture" (`Extensions/Tooltip/Generic.lua:44-50`).
    //
    // The forms are told apart by [`data::legacy`]: a number with a string book type is a book
    // slot; otherwise the first argument is an id, a `spell:` link, or a name out of the player's
    // or pet's book (`"Name"` for the highest rank held, `"Name(Rank N)"` for that one). The name
    // match ignores case, a superset of upstream's exact match. An empty slot, an unknown id and
    // a name the books do not hold all answer a single nil, which is what the caller's
    // `if not spellName then` walk ends on.
    g.set(
        "GetSpellInfo",
        lua.create_function(|lua, (arg1, book): (Value, Value)| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let by_slot = matches!(
                (&arg1, &book),
                (Value::Integer(_) | Value::Number(_), Value::String(_))
            );
            let found = if by_slot {
                data::slot(&model, &arg1, &book).and_then(|s| info(&model, s.spell_id, Some(s)))
            } else {
                data::ident(&model, &arg1).and_then(|id| info(&model, id, None))
            };
            let Some(i) = found else {
                return Ok(MultiValue::from_vec(vec![Value::Nil]));
            };
            let text = |v: &str| lua.create_string(v).map(Value::String);
            Ok(MultiValue::from_vec(vec![
                text(&i.name)?,
                text(&i.rank)?,
                match &i.icon {
                    Some(path) => text(path)?,
                    None => Value::Nil,
                },
                Value::Integer(i.cost),
                Value::Boolean(i.funnel),
                Value::Integer(i.power_type),
                Value::Integer(i.cast_time),
                Value::Number(i.min_range),
                Value::Number(i.max_range),
                Value::Integer(i64::from(i.spell_id)),
            ]))
        })?,
    )?;

    // `IsPassiveSpell(spell)` / `IsPassiveSpell(slot, bookType)`: `true`/`false` for a spell that
    // exists, **nil** for one that does not — three answers, where `C_Spell.IsSpellPassive`
    // folds the last into false.
    g.set(
        "IsPassiveSpell",
        lua.create_function(|lua, (a, b): (Value, Value)| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(data::legacy(&model, &a, &b).and_then(|id| passive(&model, id)))
        })?,
    )?;

    // `CastSpellNoToggle(name | spellID [, unit [, placeGroundSpell]])` — [`cast_no_toggle`].
    g.set(
        "CastSpellNoToggle",
        lua.create_function(|lua, (spell, unit): (Value, Value)| {
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            Ok(cast_no_toggle(&mut model, &spell, &unit))
        })?,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::script::{SpellBookState, SpellSlotView, SpellTabView, UiScript};

    /// Right-clicking a buff has to take it off, which on this client it never did.
    ///
    /// pfUI's buff bar replaces 1.12's, and where the stock one calls `CancelPlayerBuff` its
    /// buttons call `C_Spell.CancelSpellByID(this.spellId)` (`modules/buff.lua:153`). That verb
    /// only stopped a cast in flight here, so with nothing being cast the right click did
    /// nothing at all — silently, since the verb exists and returns.
    #[test]
    fn cancel_spell_by_id_cancels_the_players_own_buff() {
        let mut s = UiScript::new().unwrap();
        let aura = |spell_id: u32, helpful: bool, cancelable: bool| crate::script::AuraState {
            spell_id,
            name: Some(format!("Spell {spell_id}")),
            icon: None,
            count: 1,
            debuff_type: None,
            duration: 0.0,
            expiration_time: 0.0,
            helpful,
            slot: if helpful { 0 } else { 32 },
            cancelable,
            until_cancelled: false,
            channeled: false,
            mount: false,
            shapeshift: false,
        };
        s.set_auras(
            "player",
            Some(vec![
                aura(6673, true, true),   // Battle Shout, droppable
                aura(1243, true, false),  // a buff the reference refuses to cancel
                aura(11196, false, true), // a debuff: not a buff, never cancelled this way
            ]),
        );

        s.run("C_Spell.CancelSpellByID(6673)").unwrap();
        assert_eq!(
            s.take_cancel_aura_requests(),
            vec![6673],
            "the player's own cancellable buff goes on the CMSG_CANCEL_AURA queue"
        );

        // The gate still holds: a buff the reference will not drop is still not dropped, and a
        // debuff is not a buff.
        s.run("C_Spell.CancelSpellByID(1243)").unwrap();
        s.run("C_Spell.CancelSpellByID(11196)").unwrap();
        assert!(
            s.take_cancel_aura_requests().is_empty(),
            "cancel_authorized still decides, exactly as CancelPlayerBuff leaves it"
        );

        // An id the player carries no aura for is still the cast-stopping path, not a no-op.
        s.run("C_Spell.CancelSpellByID(999999)").unwrap();
        assert!(s.take_cancel_aura_requests().is_empty());
    }

    /// `C_Spell.IsSpellUsable` answers the usable walk rather than "off cooldown", and takes the
    /// name pfUI's reactive indicator passes it (`modules/nampower.lua:130`). Overpower is the case
    /// that separates the two: the walk greys it outside its proc window, which is the whole point
    /// of a reactive indicator, while "off cooldown" showed it nearly always.
    #[test]
    fn is_spell_usable_reads_the_usable_walk_and_takes_a_name() {
        let mut s = UiScript::new().unwrap();
        let slot = |spell_id: u32, name: &str| SpellSlotView {
            spell_id,
            name: name.into(),
            rank: Some("Rank 1".into()),
            ..Default::default()
        };
        s.set_spellbook(SpellBookState {
            tabs: Vec::new(),
            slots: vec![slot(7384, "Overpower"), slot(6572, "Revenge")],
        });
        let u = |usable, out_of_power| crate::script::SpellUsable {
            usable,
            out_of_power,
            in_range: None,
        };
        // Outside the proc window, and on no cooldown at all.
        s.set_spell_usable(
            [(7384, u(false, false)), (6572, u(false, true))]
                .into_iter()
                .collect(),
        );
        assert!(!s
            .eval::<bool>("return C_Spell.IsSpellUsable(7384)")
            .unwrap());
        assert!(
            !s.eval::<bool>("return C_Spell.IsSpellUsable(\"Overpower\")")
                .unwrap(),
            "the caller passes a name, and it used to raise on one"
        );
        let pair: String = s
            .eval(
                "local a, b = C_Spell.IsSpellUsable(6572) \
                 return tostring(a) .. \"|\" .. tostring(b)",
            )
            .unwrap();
        assert_eq!(
            pair, "false|true",
            "both returns are booleans, which is what `SetShown` needs"
        );
        // The proc banks: the walk flips, with nothing about cooldowns changing.
        s.set_spell_usable([(7384, u(true, false))].into_iter().collect());
        assert!(s
            .eval::<bool>("return C_Spell.IsSpellUsable(\"Overpower\")")
            .unwrap());
        // A spell the book does not carry answers false rather than raising.
        assert!(!s
            .eval::<bool>("return C_Spell.IsSpellUsable(\"Mongoose Bite\")")
            .unwrap());
    }

    /// `GetSpellMechanicByID`'s three-way answer, which is the consumer's own spec: nothing for an
    /// `GetSpellEffectMechanics` reads the **per-effect** column, which is a different question
    /// from its spell-level sibling and the reason the consumer calls both: vanilla stores some
    /// mechanics on an effect instead, so a spell whose `Mechanic` is 0 can still carry one
    /// (`SuperCleveRoidMacros/ClassicAPI.lua:259-263` names Rake's bleed, `{0, 15, 0}`). An id no
    /// spell owns stays distinguishable from a spell whose three effects carry none.
    #[test]
    fn the_per_effect_mechanics_are_a_table_of_three_and_absent_for_an_unknown_spell() {
        let mut s = UiScript::new().unwrap();
        s.set_spell_mechanic_probe(Box::new(move |id| match id {
            // Rake: nothing at the spell level, a bleed on the second effect.
            1822 => Some(crate::script::SpellDbcExtras {
                mechanic: 0,
                mechanic_name: None,
                effect_mechanics: [0, 15, 0],
                mana_cost: 0,
                power_type: 0,
                duration_ms: 0,
                icon_id: 0,
            }),
            // A real spell with no mechanic anywhere.
            133 => Some(crate::script::SpellDbcExtras {
                mechanic: 0,
                mechanic_name: None,
                effect_mechanics: [0; 3],
                mana_cost: 0,
                power_type: 0,
                duration_ms: 0,
                icon_id: 0,
            }),
            _ => None,
        }));
        assert_eq!(
            s.eval::<Vec<u32>>("return C_Spell.GetSpellEffectMechanics(1822)")
                .unwrap(),
            vec![0, 15, 0],
            "the effect-level bleed the spell-level column does not carry"
        );
        assert_eq!(
            s.eval::<Vec<u32>>("return C_Spell.GetSpellEffectMechanics(133)")
                .unwrap(),
            vec![0, 0, 0],
            "a real spell with no mechanic is three zeros, not nothing"
        );
        assert!(
            s.eval::<Option<mlua::Table>>("return C_Spell.GetSpellEffectMechanics(999999)")
                .unwrap()
                .is_none(),
            "an id no spell owns answers nothing at all"
        );
        // And the spell-level getter still disagrees with it, which is the whole point.
        assert_eq!(
            s.eval::<i64>("local m = C_Spell.GetSpellMechanicByID(1822) return m")
                .unwrap(),
            0
        );
    }

    /// id no spell owns, `0` for a real spell with no mechanic, the id otherwise. It replaces a
    /// hand-kept spellID → mechanic table, so collapsing "unknown" into "none" would quietly
    /// reclassify crowd control as ordinary damage.
    #[test]
    fn the_spell_mechanic_lookup_tells_no_mechanic_apart_from_no_such_spell() {
        let mut s = UiScript::new().unwrap();
        let extras = |mechanic: u32, name: Option<&str>, cost: u32| crate::script::SpellDbcExtras {
            mechanic,
            mechanic_name: name.map(str::to_string),
            effect_mechanics: [0; 3],
            mana_cost: cost,
            power_type: 0,
            duration_ms: 0,
            icon_id: 0,
        };
        s.set_spell_mechanic_probe(Box::new(move |id| match id {
            // Polymorph: a mechanic with a name.
            118 => Some(extras(17, Some("polymorphed"), 60)),
            // Fireball: a real spell with no mechanic at all.
            133 => Some(extras(0, None, 30)),
            // A mechanic whose SpellMechanic.dbc row is missing: id, no name.
            999 => Some(extras(42, None, 0)),
            _ => None,
        }));

        assert_eq!(
            s.eval::<(i64, String)>("return C_Spell.GetSpellMechanicByID(118)")
                .unwrap(),
            (17, "polymorphed".to_string())
        );
        assert_eq!(
            s.eval::<i64>("return C_Spell.GetSpellMechanicByID(133)")
                .unwrap(),
            0,
            "a known spell with no mechanic is 0, which is a VALUE"
        );
        assert_eq!(
            s.arity("C_Spell.GetSpellMechanicByID(4242424)").unwrap(),
            0,
            "an unknown spell answers nothing at all, not 0"
        );
        assert_eq!(
            s.eval::<i64>("return C_Spell.GetSpellMechanicByID(999)")
                .unwrap(),
            42,
            "a nameless mechanic still reports its id"
        );
        // The consumer branches on the id, so the two must stay distinguishable in Lua.
        assert_eq!(
            s.eval::<String>(
                "local m = C_Spell.GetSpellMechanicByID(4242424)                  if m == nil then return \"unknown\" else return \"m=\" .. m end"
            )
            .unwrap(),
            "unknown"
        );
        // The cost rides the same probe and is a LIST, which is the shape its consumer indexes.
        assert_eq!(
            s.eval::<i64>(
                "local c = C_Spell.GetSpellPowerCost(118) return c and c[1] and c[1].cost"
            )
            .unwrap(),
            60
        );
        assert!(
            s.eval::<Option<mlua::Table>>("return C_Spell.GetSpellPowerCost(4242424)")
                .unwrap()
                .is_none(),
            "an unknown spell has no cost list at all"
        );
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }

    /// The bare global, in both forms. The book form is what SuperCleveRoidMacros walks
    /// (`Extensions/Tooltip/Generic.lua:50`) and its destructuring is transcribed verbatim here,
    /// because a positional shape is only correct relative to the code that reads it.
    #[test]
    fn the_bare_get_spell_info_answers_both_forms_in_the_consumers_shape() {
        let mut s = UiScript::new().unwrap();
        s.set_spellbook(book());

        // Book form: the consumer's own line.
        let (name, rank, tex, id) = s
            .eval::<(String, String, String, i64)>(
                "local n, r, t, _, _, _, _, _, _, i = GetSpellInfo(1, \"spell\")                  return n, r, t, i",
            )
            .unwrap();
        assert_eq!(name, "Fireball");
        assert_eq!(rank, "Rank 1");
        assert!(
            tex.contains("Spell_Fire_FlameBolt"),
            "the icon travels too: {tex}"
        );
        assert_eq!(id, 133, "the spellID is the TENTH return");

        // Id form: same four facts, no book type.
        assert_eq!(
            s.eval::<(String, String)>("local n, r = GetSpellInfo(133) return n, r")
                .unwrap(),
            ("Fireball".to_string(), "Rank 1".to_string())
        );

        // Ten returns in every form; with no host tables the cost, cast time and range are 0.
        assert_eq!(s.arity("GetSpellInfo(1, \"spell\")").unwrap(), 10);
        assert_eq!(
            s.eval::<(i64, bool, i64, i64, f64, f64)>(
                "local _, _, _, cost, funnel, power, cast, lo, hi = GetSpellInfo(133) \
                 return cost, funnel, power, cast, lo, hi"
            )
            .unwrap(),
            (0, false, 0, 0, 0.0, 0.0)
        );
        // By name and by link, the same spell.
        assert_eq!(
            s.eval::<(i64, i64)>(
                "local a = { GetSpellInfo('fireball') } \
                 local b = { GetSpellInfo('|cff71d5ff|Hspell:133|h[Fireball]|h|r') } \
                 return a[10], b[10]"
            )
            .unwrap(),
            (133, 133)
        );

        // Past the end of the book: a single nil, which ends the caller's walk.
        for call in [
            "GetSpellInfo(99, \"spell\")",
            "GetSpellInfo(4242424)",
            "GetSpellInfo('No Such Spell')",
        ] {
            assert_eq!(s.arity(call).unwrap(), 1, "{call}");
            assert!(s.eval::<bool>(&format!("return {call} == nil")).unwrap());
        }
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }

    fn book() -> SpellBookState {
        SpellBookState {
            tabs: vec![SpellTabView {
                name: "Fire".into(),
                texture: None,
                offset: 0,
                num_spells: 1,
            }],
            slots: vec![SpellSlotView {
                spell_id: 133,
                name: "Fireball".into(),
                rank: Some("Rank 1".into()),
                texture: Some("Interface\\Icons\\Spell_Fire_FlameBolt".into()),
                passive: false,
                ..Default::default()
            }],
        }
    }

    #[test]
    fn spell_id_wrappers_read_the_same_book_the_stock_verbs_do() {
        let mut s = UiScript::new().unwrap();
        s.set_spellbook(book());

        assert!(s
            .eval::<bool>("return C_Spell.DoesSpellExist(133)")
            .unwrap());
        assert!(!s
            .eval::<bool>("return C_Spell.DoesSpellExist(9999)")
            .unwrap());
        assert_eq!(
            s.eval::<String>("return C_Spell.GetSpellName(133)")
                .unwrap(),
            "Fireball"
        );
        assert_eq!(
            s.eval::<String>("return C_Spell.GetSpellInfo(133).name")
                .unwrap(),
            "Fireball"
        );
        assert_eq!(
            s.eval::<String>("return C_Spell.GetSpellSubtext(133)")
                .unwrap(),
            "Rank 1"
        );
        assert!(s.eval::<bool>("return C_Spell.IsSpellKnown(133)").unwrap());
        assert!(!s.eval::<bool>("return C_Spell.IsSpellKnown(9999)").unwrap());
    }

    /// The bare spelling is the *same function value* as the namespaced one, not a second body —
    /// that is what makes it impossible for the two to disagree, and it is the whole reason this
    /// is lifted out of the table instead of written again.
    #[test]
    fn the_bare_is_spell_known_is_the_very_function_c_spell_holds() {
        let mut s = UiScript::new().unwrap();
        s.set_spellbook(book());
        assert!(
            s.eval::<bool>("return IsSpellKnown == C_Spell.IsSpellKnown")
                .unwrap(),
            "one function, two names: a copy could drift, this cannot"
        );
        assert!(s.eval::<bool>("return IsSpellKnown(133)").unwrap());
        assert!(!s.eval::<bool>("return IsSpellKnown(9999)").unwrap());
    }

    /// The reason the probe exists: pfUI's `api/unitframes.lua:42` keys a predict table on
    /// `strlower(C_Spell.GetSpellTexture(774))` with `name = strlower(C_Spell.GetSpellName(774))`,
    /// pfUI's debuff library calls this once per debuff while walking aura slots 33-48
    /// (`libs/libdebuff.lua:379`), so it runs for every debuff on every scanned unit — the
    /// reason it is built rather than left to the "unbuilt predicates" row.
    #[test]
    fn dispel_type_answers_the_raw_dbc_id_and_nil_for_none() {
        let mut s = UiScript::new().unwrap();
        s.set_spell_probe(Box::new(|id| {
            let dispel = match id {
                11408 => 1, // Magic
                2818 => 4,  // Poison
                133 => 0,   // Fireball: a direct-damage spell, no dispel class
                _ => return None,
            };
            Some(crate::script::SpellLookup {
                on_next_swing: false,
                auto_repeat: false,
                resets_melee_swing: false,
                name: format!("Spell {id}"),
                rank: None,
                icon: None,
                reagents: Vec::new(),
                dispel,
                hidden_aura: false,
            })
        }));

        assert_eq!(
            s.eval::<Option<i64>>("return C_Spell.GetSpellDispelType(11408)")
                .unwrap(),
            Some(1)
        );
        assert_eq!(
            s.eval::<Option<i64>>("return C_Spell.GetSpellDispelType(2818)")
                .unwrap(),
            Some(4)
        );
        // 0 is the DBC's own "no dispel class", and what an id nothing can name answers too:
        // the call site's `if dispelId and dispelId > 0` reads both as none.
        assert_eq!(
            s.eval::<i64>("return C_Spell.GetSpellDispelType(133)")
                .unwrap(),
            0
        );
        assert_eq!(
            s.eval::<i64>("return C_Spell.GetSpellDispelType(999999)")
                .unwrap(),
            0
        );
        assert_eq!(
            s.eval::<i64>("return C_Spell.GetSpellDispelType()")
                .unwrap(),
            0
        );
    }

    /// at file scope, on every class. Rejuvenation is in no warrior's book, so without a
    /// `Spell.dbc` source both returns are nil and `strlower(nil)` stops pfUI's load.
    #[test]
    fn the_host_probe_answers_for_a_spell_the_character_never_learned() {
        let mut s = UiScript::new().unwrap();
        s.set_spellbook(book()); // a mage's book: 133 only, no 774
        s.set_spell_probe(Box::new(|id| {
            (id == 774).then(|| crate::script::SpellLookup {
                on_next_swing: false,
                auto_repeat: false,
                resets_melee_swing: false,
                name: "Rejuvenation".into(),
                rank: Some("Rank 1".into()),
                icon: Some("Interface\\Icons\\Spell_Nature_Rejuvenation".into()),
                reagents: Vec::new(),
                dispel: 0,
                hidden_aura: false,
            })
        }));

        assert_eq!(
            s.eval::<String>("return C_Spell.GetSpellName(774)")
                .unwrap(),
            "Rejuvenation"
        );
        assert_eq!(
            s.eval::<String>("return C_Spell.GetSpellTexture(774)")
                .unwrap(),
            "Interface\\Icons\\Spell_Nature_Rejuvenation"
        );
        assert_eq!(
            s.eval::<String>("return C_Spell.GetSpellSubtext(774)")
                .unwrap(),
            "Rank 1"
        );
        assert_eq!(
            s.eval::<(String, String, String)>(
                "local i = C_Spell.GetSpellInfo(774) return i.name, i.iconID, i.rank"
            )
            .unwrap(),
            (
                "Rejuvenation".to_string(),
                "Interface\\Icons\\Spell_Nature_Rejuvenation".to_string(),
                "Rank 1".to_string()
            )
        );
        assert!(s
            .eval::<bool>("return C_Spell.DoesSpellExist(774)")
            .unwrap());

        // pfUI's own line, verbatim in shape: it must not raise.
        assert_eq!(
            s.eval::<String>(
                r#"local t = {}
                   t[strlower(C_Spell.GetSpellTexture(774))] =
                     { name = strlower(C_Spell.GetSpellName(774)), predict = "Reju" }
                   return t[strlower("Interface\\Icons\\Spell_Nature_Rejuvenation")].name"#
            )
            .unwrap(),
            "rejuvenation"
        );

        // The probe widens; it does not override. A spell in the book keeps the book's answer,
        // which carries the live icon substitutions the probe's raw DBC icon does not.
        s.set_spell_probe(Box::new(|_| {
            Some(crate::script::SpellLookup {
                on_next_swing: false,
                auto_repeat: false,
                resets_melee_swing: false,
                name: "WRONG".into(),
                rank: None,
                icon: Some("Interface\\Icons\\WRONG".into()),
                reagents: Vec::new(),
                dispel: 0,
                hidden_aura: false,
            })
        }));
        assert_eq!(
            s.eval::<String>("return C_Spell.GetSpellName(133)")
                .unwrap(),
            "Fireball"
        );
        assert_eq!(
            s.eval::<String>("return C_Spell.GetSpellTexture(133)")
                .unwrap(),
            "Interface\\Icons\\Spell_Fire_FlameBolt"
        );
    }

    /// With no host there is no probe, and the getters narrow to the book — the shape every other
    /// test in this file and the UI-only harness rely on.
    #[test]
    fn with_no_probe_the_getters_see_only_the_book() {
        let mut s = UiScript::new().unwrap();
        s.set_spellbook(book());
        for call in [
            "GetSpellName",
            "GetSpellTexture",
            "GetSpellSubtext",
            "GetSpellInfo",
        ] {
            assert_eq!(
                s.eval::<String>(&format!("return type(C_Spell.{call}(774))"))
                    .unwrap(),
                "nil",
                "C_Spell.{call} must stay nil for an unlearned spell without a host"
            );
        }
        assert!(!s
            .eval::<bool>("return C_Spell.DoesSpellExist(774)")
            .unwrap());
    }

    #[test]
    fn cast_at_cursor_resolves_by_id_or_name_and_queues_the_spell_cast() {
        let mut s = UiScript::new().unwrap();
        s.set_spellbook(book());

        s.run("C_Spell.CastAtCursor(133)").unwrap();
        assert_eq!(s.take_spell_casts(), vec![133]);

        s.run(r#"C_Spell.CastAtCursor("Fireball")"#).unwrap();
        assert_eq!(s.take_spell_casts(), vec![133]);
    }

    #[test]
    fn cast_at_unit_queues_at_a_live_unit_and_says_whether_it_did() {
        let mut s = UiScript::new().unwrap();
        s.set_spellbook(book());

        assert!(s
            .eval::<bool>(r#"return C_Spell.CastAtUnit(133, "mouseover") == true"#)
            .unwrap());
        assert_eq!(s.take_mouseover_spell_casts(), vec![133]);

        // No such unit: nothing queued, and the answer says so.
        assert!(s
            .eval::<bool>(r#"return C_Spell.CastAtUnit(133, "target") == false"#)
            .unwrap());
        assert!(s.take_spell_casts().is_empty());
        assert!(s.take_unit_spell_casts().is_empty());

        s.set_unit(
            "target",
            Some(crate::script::UnitState {
                exists: true,
                guid: 0x4242,
                ..Default::default()
            }),
        );
        assert!(s
            .eval::<bool>(r#"return C_Spell.CastAtUnit("Fireball", "target", true) == true"#)
            .unwrap());
        assert_eq!(s.take_unit_spell_casts(), vec![(133, 0x4242)]);
        // A spell the book does not hold, and a missing unit argument.
        assert!(s
            .eval::<bool>(
                r#"return C_Spell.CastAtUnit(999, "target") == false
                      and C_Spell.CastAtUnit(133) == false
                      and C_Spell.CastAtCursor(999) == false
                      and C_Spell.CastAtCursor(133) == true"#
            )
            .unwrap());
        assert_eq!(s.take_spell_casts(), vec![133]);
        assert!(s.take_unit_spell_casts().is_empty());
    }

    #[test]
    fn school_string_covers_the_seven_schools_and_nothing_else() {
        let s = UiScript::new().unwrap();
        // 4, not `0x4`: 1.12's lexer has no hex literals, so a chunk of ours must not use one.
        for (mask, want) in [
            ("1", "Physical"),
            ("4", "Fire"),
            ("64", "Arcane"),
            ("0", "Unknown"),
            ("6", "Unknown"),
            ("128", "Unknown"),
            ("nil", "Unknown"),
        ] {
            assert_eq!(
                s.eval::<String>(&format!("return C_Spell.GetSchoolString({mask})"))
                    .unwrap(),
                want,
                "{mask}"
            );
        }
        // The client's own string wins where it has one.
        s.run("SPELL_SCHOOL2_CAP = 'Feuer'").unwrap();
        assert_eq!(
            s.eval::<String>("return C_Spell.GetSchoolString(4)")
                .unwrap(),
            "Feuer"
        );
    }

    /// Three cases that must read differently, because "this spell is free" is not "there is no
    /// such spell": a spell with reagents, a spell with none, and an id nothing knows.
    #[test]
    fn get_spell_reagents_distinguishes_having_none_from_not_existing() {
        let mut s = UiScript::new().unwrap();
        s.set_spell_probe(Box::new(|id| match id {
            // Slow Fall, whose real `Spell.dbc` row is (17056, 1) — the pair
            // `benilla-formats`'s own `catalog_tests.rs` pins.
            130 => Some(crate::script::SpellLookup {
                on_next_swing: false,
                auto_repeat: false,
                resets_melee_swing: false,
                name: "Slow Fall".into(),
                rank: None,
                icon: None,
                reagents: vec![(17056, 1)],
                dispel: 0,
                hidden_aura: false,
            }),
            // A real spell that costs nothing.
            133 => Some(crate::script::SpellLookup {
                on_next_swing: false,
                auto_repeat: false,
                resets_melee_swing: false,
                name: "Fireball".into(),
                rank: Some("Rank 1".into()),
                icon: None,
                reagents: Vec::new(),
                dispel: 0,
                hidden_aura: false,
            }),
            _ => None,
        }));

        // pfUI's exact read (`modules/actionbar.lua:1553`).
        assert_eq!(
            s.eval::<(u32, u32)>(
                "local r = C_Spell.GetSpellReagents(130) return r[1].itemID, r[1].count"
            )
            .unwrap(),
            (17056, 1)
        );
        // No reagents: a table, and `r[1]` is nil, so `if r and r[1]` takes the empty branch.
        assert_eq!(
            s.eval::<String>(
                "local r = C_Spell.GetSpellReagents(133) return type(r) .. \"/\" .. type(r[1])"
            )
            .unwrap(),
            "table/nil"
        );
        // Unknown id: nil, which is a different answer from an empty table.
        assert_eq!(
            s.eval::<String>("return type(C_Spell.GetSpellReagents(999999))")
                .unwrap(),
            "nil"
        );
    }

    /// The subtle one. A spellbook slot carries no reagent columns, so `spell_display`'s book arm
    /// must still take reagents from the probe — otherwise the spells a caller is *most* likely to
    /// ask about (the ones the player knows and has on a bar) are the ones that wrongly report
    /// needing nothing.
    #[test]
    fn a_known_spell_still_reports_its_reagents_rather_than_the_books_silence() {
        let mut s = UiScript::new().unwrap();
        s.set_spell_probe(Box::new(|id| {
            (id == 130).then(|| crate::script::SpellLookup {
                on_next_swing: false,
                auto_repeat: false,
                resets_melee_swing: false,
                name: "Slow Fall".into(),
                rank: None,
                icon: None,
                reagents: vec![(17056, 1)],
                dispel: 0,
                hidden_aura: false,
            })
        }));
        s.set_spellbook(crate::script::SpellBookState {
            slots: vec![crate::script::SpellSlotView {
                spell_id: 130,
                name: "Slow Fall".into(),
                rank: None,
                texture: Some("Interface\\Icons\\Spell_Magic_FeatherFall".into()),
                ..Default::default()
            }],
            ..Default::default()
        });

        // The book wins for display...
        assert_eq!(
            s.eval::<String>("return C_Spell.GetSpellName(130)")
                .unwrap(),
            "Slow Fall"
        );
        // ...but the reagents still come through.
        assert_eq!(
            s.eval::<u32>("return C_Spell.GetSpellReagents(130)[1].itemID")
                .unwrap(),
            17056,
            "the book arm must not shadow the probe's reagent list"
        );
    }
    /// The melee-timing trio and the two auto-attack tests. 1.12 answers none of these about a
    /// *spell* — `IsAttackAction`/`IsAutoRepeatAction` exist for an action-bar slot only — so a
    /// spell the player has not placed on a bar cannot be asked at all on the stock surface.
    #[test]
    fn the_melee_timing_predicates_read_the_named_attribute_answers() {
        use crate::script::SpellBookState;

        let mut s = UiScript::new().unwrap();
        // Heroic Strike: on next swing. Auto Shot: auto-repeat. Fireball: an ordinary cast that
        // resets the swing. The probe is what carries the attributes, so it answers all three.
        s.set_spell_probe(Box::new(|id| {
            let mut d = crate::script::SpellLookup {
                name: "x".into(),
                rank: None,
                icon: None,
                reagents: Vec::new(),
                dispel: 0,
                hidden_aura: false,
                on_next_swing: false,
                auto_repeat: false,
                resets_melee_swing: false,
            };
            match id {
                78 => {
                    d.name = "Heroic Strike".into();
                    d.on_next_swing = true;
                }
                75 => {
                    d.name = "Auto Shot".into();
                    d.auto_repeat = true;
                }
                133 => {
                    d.name = "Fireball".into();
                    d.resets_melee_swing = true;
                }
                6603 => d.name = "Attack".into(),
                _ => return None,
            }
            Some(d)
        }));
        s.set_spellbook(SpellBookState::default());

        assert!(s
            .eval::<bool>("return C_Spell.IsNextMeleeSpell(78) == true")
            .unwrap());
        assert!(s
            .eval::<bool>("return C_Spell.IsNextMeleeSpell(133) == false")
            .unwrap());
        assert!(s
            .eval::<bool>("return C_Spell.IsRangedAutoAttackSpell(75) == true")
            .unwrap());
        assert!(s
            .eval::<bool>("return C_Spell.IsRangedAutoAttackSpell(78) == false")
            .unwrap());
        assert!(
            s.eval::<bool>("return C_Spell.ResetsMeleeSwing(133) == true")
                .unwrap(),
            "a cast restarts the swing timer"
        );
        assert!(
            s.eval::<bool>("return C_Spell.ResetsMeleeSwing(78) == false")
                .unwrap(),
            "an on-next-swing ability rides the swing rather than restarting it"
        );
        // The melee auto-attack is an id, not an attribute: 6603, the same constant the
        // auto-attack action slot uses.
        assert!(s
            .eval::<bool>("return C_Spell.IsAutoAttackSpell(6603) == true")
            .unwrap());
        assert!(s
            .eval::<bool>("return C_Spell.IsAutoAttackSpell(75) == false")
            .unwrap());
        // An id no catalog holds answers false rather than nil: every reader treats these as
        // booleans, and `nil == false` is not true in Lua.
        assert!(s
            .eval::<bool>("return C_Spell.IsNextMeleeSpell(999999) == false")
            .unwrap());
        assert!(s
            .eval::<bool>("return C_Spell.IsNextMeleeSpell() == false")
            .unwrap());
    }

    /// Every `C_Spell` member takes an id, a name or a link, and none raises on a string.
    #[test]
    fn a_spell_identifier_is_an_id_a_name_or_a_link() {
        let mut s = UiScript::new().unwrap();
        s.set_spellbook(book());
        for ident in [
            "133",
            "'133'",
            "'Fireball'",
            "'fireball(Rank 1)'",
            "'|cff71d5ff|Hspell:133|h[Fireball]|h|r'",
            "'spell:133'",
        ] {
            assert_eq!(
                s.eval::<(String, String, bool, bool)>(&format!(
                    "return C_Spell.GetSpellName({ident}), C_Spell.GetSpellSubtext({ident}), \
                            C_Spell.DoesSpellExist({ident}), C_Spell.IsSpellKnown({ident})"
                ))
                .unwrap(),
                ("Fireball".to_string(), "Rank 1".to_string(), true, true),
                "{ident}"
            );
        }
        // A name the book does not hold, a rank it does not hold, and no argument at all.
        for ident in ["'Pyroblast'", "'Fireball(Rank 9)'", "", "{}", "0", "-1"] {
            assert!(
                s.eval::<bool>(&format!(
                    "return C_Spell.GetSpellName({ident}) == nil \
                        and C_Spell.GetSpellInfo({ident}) == nil \
                        and C_Spell.GetSpellCooldown({ident}) == nil \
                        and C_Spell.DoesSpellExist({ident}) == false \
                        and C_Spell.IsSpellPassive({ident}) == false \
                        and C_Spell.IsCurrentSpell({ident}) == false"
                ))
                .unwrap(),
                "{ident}"
            );
        }
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }

    /// Rage is stored in tenths: Heroic Strike's `ManaCost` of 150 is the 15 the player reads.
    #[test]
    fn the_cost_is_in_the_unit_the_player_reads_and_both_info_shapes_carry_it() {
        use crate::script::RecValue;
        let mut s = UiScript::new().unwrap();
        s.set_spell_probe(Box::new(|id| {
            let name = match id {
                78 => "Heroic Strike",
                116 => "Frostbolt",
                5740 => "Rain of Fire",
                _ => return None,
            };
            Some(crate::script::SpellLookup {
                name: name.into(),
                rank: Some("Rank 1".into()),
                ..Default::default()
            })
        }));
        s.set_spell_rec_probes(
            Box::new(|id, field| {
                Some(RecValue::Int(match (id, field) {
                    (78, "powerType") => 1,
                    (78, "manaCost") => 150,
                    (116, "powerType") => 0,
                    (116, "manaCost") => 25,
                    (116, "rangeIndex") => 4,
                    (5740, "powerType") => 0,
                    (5740, "manaPerSecond") => 37,
                    (5740, "manaCostPercentage") => 3,
                    _ => return None,
                }))
            }),
            Box::new(|_| None),
        );
        s.set_spell_range_probe(Box::new(|index| (index == 4).then_some((0.0, 30.0, 0))));
        s.set_spell_detail_probe(Box::new(|id, _| {
            (id == 116).then_some(crate::script::SpellDetail {
                cast_time_ms: 1500,
                radius: 0.0,
                skill_line: None,
            })
        }));
        // Frostbolt: -5 mana flat then 90 %, +10 % range, -0.5 s cast.
        s.set_spell_modifier_probe(Box::new(|id, op| match (id, op) {
            (116, 14) => Some((-5, 90)),
            (116, 5) => Some((0, 110)),
            (116, 10) => Some((-500, 100)),
            _ => None,
        }));

        assert_eq!(
            s.eval::<(i64, i64, i64, i64, String)>(
                "local c = C_Spell.GetSpellPowerCost(78)[1] \
                 return c.cost, c.minCost, c.type, table.getn(C_Spell.GetSpellPowerCost(78)), \
                        type(c.name)"
            )
            .unwrap(),
            (15, 15, 1, 1, "string".to_string())
        );
        assert_eq!(
            s.eval::<(i64, bool, i64)>(
                "local _, _, _, cost, funnel, power = GetSpellInfo(78) return cost, funnel, power"
            )
            .unwrap(),
            (15, false, 1)
        );
        let (cost, cast, lo, hi, rank, id) = s
            .eval::<(i64, i64, f64, f64, String, i64)>(
                "local i = C_Spell.GetSpellInfo(116) \
                 return i.cost, i.castTime, i.minRange, i.maxRange, i.rank, i.spellID",
            )
            .unwrap();
        assert_eq!(
            (cost, cast, lo, rank.as_str(), id),
            (18, 1000, 0.0, "Rank 1", 116)
        );
        assert!((hi - 33.0).abs() < 1e-6, "{hi}");
        // A channel that drains per second reports the rate and says it is one.
        assert_eq!(
            s.eval::<(i64, bool, i64)>(
                "local i = C_Spell.GetSpellInfo(5740) \
                 return i.cost, i.isFunnel, C_Spell.GetSpellPowerCost(5740)[1].costPercent"
            )
            .unwrap(),
            (37, true, 3)
        );
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }

    #[test]
    fn the_cooldown_is_one_table_in_seconds_and_knows_the_global_cooldown() {
        use crate::script::RecValue;
        let mut s = UiScript::new().unwrap();
        let mut state = book();
        state.slots[0].cooldown = Some((2000, 1500, true));
        s.set_spellbook(state);
        s.set_spell_rec_probes(
            Box::new(|id, field| match (id, field) {
                (133, "startRecoveryTime") => Some(RecValue::Int(1500)),
                (133, "recoveryTime") => Some(RecValue::Int(8000)),
                _ => None,
            }),
            Box::new(|_| None),
        );
        s.tick(2.5);
        assert_eq!(
            s.eval::<(f64, f64, bool, i64, bool, i64)>(
                "local c = C_Spell.GetSpellCooldown('Fireball') local n = 0 \
                 for _ in pairs(c) do n = n + 1 end \
                 return c.startTime, c.duration, c.isEnabled, c.modRate, c.isOnGCD, n"
            )
            .unwrap(),
            (2.0, 1.5, true, 1, true, 5)
        );
        // Past its end the slot's stale stamp reads as no cooldown.
        s.tick(2.0);
        assert_eq!(
            s.eval::<(f64, f64, bool, bool)>(
                "local c = C_Spell.GetSpellCooldown(133) \
                 return c.startTime, c.duration, c.isEnabled, c.isOnGCD"
            )
            .unwrap(),
            (0.0, 0.0, true, false)
        );
    }

    #[test]
    fn passive_and_known_have_their_documented_answers() {
        use crate::script::RecValue;
        let mut s = UiScript::new().unwrap();
        let mut state = book();
        state.slots.push(SpellSlotView {
            spell_id: 12345,
            name: "Ignite".into(),
            passive: true,
            ..Default::default()
        });
        state.tabs[0].num_spells = 2;
        s.set_spellbook(state);
        s.set_pet_book(crate::script::PetBookState {
            token: Some("PET".into()),
            slots: vec![SpellSlotView {
                spell_id: 17253,
                name: "Bite".into(),
                rank: Some("Rank 1".into()),
                ..Default::default()
            }],
        });
        // A spell out of no book, known only to the DBC.
        s.set_spell_rec_probes(
            Box::new(|id, field| match (id, field) {
                (20217, "attributes") => Some(RecValue::Int(0x40)),
                _ => None,
            }),
            Box::new(|_| None),
        );
        assert!(s
            .eval::<bool>(
                "return C_Spell.IsSpellPassive(12345) == true \
                    and C_Spell.IsSpellPassive('Ignite') == true \
                    and C_Spell.IsSpellPassive(133) == false \
                    and C_Spell.IsSpellPassive(20217) == true \
                    and C_Spell.IsSpellPassive(999) == false \
                    and IsPassiveSpell(12345) == true \
                    and IsPassiveSpell(2, 'spell') == true \
                    and IsPassiveSpell(1, 'spell') == false \
                    and IsPassiveSpell('Fireball') == false \
                    and IsPassiveSpell(999) == nil \
                    and IsPassiveSpell(9, 'spell') == nil"
            )
            .unwrap());
        // `isPet` picks the book; neither call looks in the other one.
        assert!(s
            .eval::<bool>(
                "return IsSpellKnown(17253) == false and IsSpellKnown(17253, true) == true \
                    and IsSpellKnown(133, true) == false and IsSpellKnown(133, false) == true \
                    and IsSpellKnown('Bite', true) == true and IsSpellKnown() == false"
            )
            .unwrap());
        assert!(s
            .eval::<bool>(
                "return CanDualWield == C_Spell.CanDualWield and CanDualWield() == false \
                    and CancelSpellByName == C_Spell.CancelSpellByName"
            )
            .unwrap());
        s.set_player_req_state(crate::script::PlayerReqState {
            can_dual_wield: true,
            ..Default::default()
        });
        assert!(s.eval::<bool>("return CanDualWield() == true").unwrap());
    }

    #[test]
    fn cancel_spell_by_name_drops_the_named_buff_behind_the_same_gate() {
        let mut s = UiScript::new().unwrap();
        let aura =
            |spell_id: u32, name: &str, helpful: bool, cancelable: bool| crate::script::AuraState {
                spell_id,
                name: Some(name.into()),
                helpful,
                slot: if helpful { 0 } else { 32 },
                cancelable,
                count: 1,
                ..Default::default()
            };
        s.set_auras(
            "player",
            Some(vec![
                aura(6673, "Battle Shout", true, true),
                aura(1243, "Power Word: Fortitude", true, false),
                aura(11196, "Recently Bandaged", false, true),
            ]),
        );
        s.run("CancelSpellByName('battle shout')").unwrap();
        assert_eq!(s.take_cancel_aura_requests(), vec![6673]);
        for call in [
            "CancelSpellByName('Power Word: Fortitude')",
            "CancelSpellByName('Recently Bandaged')",
            "CancelSpellByName('Battle Shout(Rank 1)')",
            "CancelSpellByName('Nothing')",
            "CancelSpellByName()",
            "CancelSpellByName(6673)",
        ] {
            s.run(call).unwrap();
            assert!(s.take_cancel_aura_requests().is_empty(), "{call}");
        }
    }

    #[test]
    fn cast_spell_no_toggle_leaves_an_active_spell_on() {
        let mut s = UiScript::new().unwrap();
        let mut state = book();
        for (id, name) in [
            (75, "Auto Shot"),
            (5019, "Shoot"),
            (13165, "Aspect of the Hawk"),
        ] {
            state.slots.push(SpellSlotView {
                spell_id: id,
                name: name.into(),
                ..Default::default()
            });
        }
        state.tabs[0].num_spells = 4;
        s.set_spellbook(state);
        s.set_spell_probe(Box::new(|id| {
            matches!(id, 75 | 5019).then(|| crate::script::SpellLookup {
                name: "x".into(),
                auto_repeat: true,
                ..Default::default()
            })
        }));

        // Nothing active: an ordinary cast, by name, by `!name` and by id.
        for call in [
            "CastSpellNoToggle('Auto Shot')",
            "CastSpellNoToggle('!Auto Shot')",
            "CastSpellNoToggle(75)",
        ] {
            assert!(s.eval::<bool>(&format!("return {call} == true")).unwrap());
            assert_eq!(s.take_spell_casts(), vec![75], "{call}");
        }
        // Already repeating: on, and nothing sent that would switch it off.
        s.set_self_cast(crate::script::SelfCast {
            auto_repeat_spell: 75,
            ..Default::default()
        });
        assert!(s
            .eval::<bool>("return CastSpellNoToggle('Auto Shot') == true")
            .unwrap());
        // A different auto-repeat spell would break the running one: refused.
        assert!(s
            .eval::<bool>("return CastSpellNoToggle('Shoot') == false")
            .unwrap());
        assert!(s.take_spell_casts().is_empty());
        // An aura of the spell's own id is the other toggle.
        s.set_auras(
            "player",
            Some(vec![crate::script::AuraState {
                spell_id: 13165,
                helpful: true,
                ..Default::default()
            }]),
        );
        assert!(s
            .eval::<bool>("return CastSpellNoToggle('Aspect of the Hawk') == true")
            .unwrap());
        assert!(s.take_spell_casts().is_empty());
        // Not in the book, and a unit that is not there.
        assert!(s
            .eval::<bool>(
                "return CastSpellNoToggle('Pyroblast') == false \
                    and CastSpellNoToggle(999) == false \
                    and CastSpellNoToggle('Fireball', 'target') == false"
            )
            .unwrap());
        assert!(s.take_spell_casts().is_empty());
        assert!(s.take_unit_spell_casts().is_empty());
    }

    #[test]
    fn request_load_spell_data_answers_with_its_event_before_returning() {
        let mut s = UiScript::new().unwrap();
        s.set_spellbook(book());
        s.run(
            "LOADED = {} local f = CreateFrame('Frame') \
             f:RegisterEvent('SPELL_DATA_LOAD_RESULT') \
             f:SetScript('OnEvent', function() \
                 table.insert(LOADED, arg1 .. '=' .. tostring(arg2)) end) \
             C_Spell.RequestLoadSpellData(133) \
             C_Spell.RequestLoadSpellData('Fireball') \
             C_Spell.RequestLoadSpellData(4242) \
             C_Spell.RequestLoadSpellData('No Such Spell') \
             DONE = table.concat(LOADED, ' ')",
        )
        .unwrap();
        assert_eq!(
            s.eval::<String>("return DONE").unwrap(),
            "133=1 133=1 4242=nil"
        );
        assert!(s
            .eval::<bool>(
                "return C_Spell.IsSpellDataCached(133) == true \
                    and C_Spell.IsSpellDataCached(4242) == false"
            )
            .unwrap());
    }
}
