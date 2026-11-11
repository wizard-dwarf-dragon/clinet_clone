//! The rest of ClassicAPI's spell surface: the `C_Spell` members and bare globals that read
//! deeper into `Spell.dbc` than `spell.rs`'s getters, `CastSpellByID`, and the activation overlay.
//!
//! Everything here is a read of data the host already holds — the by-name `Spell.dbc` columns
//! (`spell_data.rs`), the cast-time/radius/skill-line joins, the player's known-spell set and the
//! usable walk — except `CastSpellByID`, which queues on the lists the stock `CastSpell` and
//! `CastSpellByName` fill.
//!
//! **Return shapes** follow upstream's document: the retail-named predicates answer `true`/`false`,
//! `IsUsableSpell` answers the 1.12 `1`/`nil` pair `IsUsableAction` does, and a getter asked about
//! an id no spell owns answers nil.
//!
//! **Activation overlay.** `IsSpellOverlayed` is true for a spell the action bar would light up.
//! Two sources feed the set, both already in the model: a *reactive* ability
//! (`AttributesEx4 & 0x200` — Overpower, Revenge, Execute, Riposte, Counterattack, Hammer of
//! Wrath) the usable walk currently passes, and Shadow Trance on the player, which lights Shadow
//! Bolt. Every rank in the book of a lit ability is lit. [`refresh_overlay`] diffs the set once a
//! tick and fires `SPELL_ACTIVATION_OVERLAY_GLOW_SHOW`/`_HIDE` per spell id. The screen-art half
//! (`SPELL_ACTIVATION_OVERLAY_SHOW`/`_HIDE`) is not fired: it carries a texture per proc that
//! 1.12's data does not hold.

use std::collections::BTreeSet;

use mlua::{Lua, MultiValue, Table, Value};

use super::spell::{self, SCHOOL_NAMES};
use super::spell_data as data;
use crate::script::spellbook::spell_display as display;
use crate::script::{Model, RecValue, ScriptValue};

/// The implicit targets that aim an effect at an enemy: the single-enemy, enemy-area, duel and
/// frontal-cone targets.
const HOSTILE_TARGETS: [i64; 9] = [6, 15, 16, 25, 28, 36, 47, 53, 54];
/// The implicit targets that aim an effect at the caster or an ally: self, pet, friend, party
/// and friendly-area targets, and the two placement targets totems use.
const FRIENDLY_TARGETS: [i64; 18] = [
    1, 5, 20, 21, 30, 31, 33, 34, 35, 37, 40, 45, 56, 57, 61, 68, 77, 80,
];
/// `AttributesEx4` bit 9: usable only in answer to a combat event.
const EX4_REACTIVE: i64 = 0x200;
/// Shadow Trance, the Nightfall proc, and the Shadow Bolt ranks it makes instant.
const SHADOW_TRANCE: u32 = 17941;
const SHADOW_BOLT: [u32; 10] = [686, 695, 705, 1088, 1106, 7641, 11659, 11660, 11661, 25307];
/// `SPELL_EFFECT_APPLY_AURA` and `SPELL_EFFECT_APPLY_AREA_AURA_PARTY`.
const EFFECT_APPLY_AURA: i64 = 6;
const EFFECT_AREA_AURA_PARTY: i64 = 35;
/// The single-ally implicit targets: a friend, a party member, a raid member.
const ALLY_TARGETS: [i64; 3] = [21, 35, 57];

/// A per-effect column as three numbers, whichever of the two array kinds the column is stored
/// as; `None` where the host has no row for the spell.
fn effect_column(model: &Model, spell_id: u32, field: &str) -> Option<[f64; 3]> {
    let cell = |v: &[f64]| [0, 1, 2].map(|i| v.get(i).copied().unwrap_or(0.0));
    match model.spell_rec_field_probe.as_ref()?(spell_id, field)? {
        RecValue::Ints(v) => Some(cell(&v.iter().map(|&n| n as f64).collect::<Vec<_>>())),
        RecValue::Nums(v) => Some(cell(&v)),
        _ => None,
    }
}

/// `"|cff71d5ff|Hspell:<id>:0|h[<name>]|h|r"`, the spell link's one form.
fn link(model: &Model, spell_id: u32) -> Option<String> {
    let name = display(model, spell_id)?.name;
    Some(format!("|cff71d5ff|Hspell:{spell_id}:0|h[{name}]|h|r"))
}

/// A spell's description with its `$` tokens resolved, through the host's expander. The token
/// grammar names `GlobalStrings` keys (the duration words); they are read raw off the globals
/// table so no addon metamethod runs under the model borrow.
pub(super) fn description(lua: &Lua, model: &Model, spell_id: u32) -> Option<String> {
    let text = |key: &str, holes: &[i64]| -> Option<String> {
        let template: String = lua.globals().raw_get::<Option<String>>(key).ok()??;
        let args: Vec<crate::strings::Arg> =
            holes.iter().map(|&n| crate::strings::Arg::D(n)).collect();
        Some(crate::strings::fill(&template, &args))
    };
    model.spell_description_probe.as_ref()?(spell_id, &text).filter(|s| !s.is_empty())
}

/// How many times the carried reagents cover the spell: the smallest `carried / required` over
/// its reagents, 0 for a spell that uses none or that nothing can name.
pub(super) fn cast_count(model: &Model, spell_id: u32) -> i64 {
    display(model, spell_id)
        .map(|d| d.reagents)
        .filter(|r| !r.is_empty())
        .and_then(|reagents| {
            reagents
                .iter()
                .filter(|(_, need)| *need > 0)
                .map(|&(item, need)| i64::from(super::item::carried_count(model, item) / need))
                .min()
        })
        .unwrap_or(0)
}

/// Whether either implicit target of any of the spell's effects is in `set`. False where the
/// host has no row.
fn aims_at(model: &Model, spell_id: u32, set: &[i64]) -> bool {
    ["effectImplicitTargetA", "effectImplicitTargetB"]
        .iter()
        .any(|field| {
            data::ints(model, spell_id, field)
                .iter()
                .any(|t| set.contains(t))
        })
}

/// Whether the spell aims at an enemy. Read off the effect targets rather than `AttributesEx`
/// bit 7, which real data leaves clear on most damage spells (Fireball among them).
pub(super) fn harmful(model: &Model, spell_id: u32) -> bool {
    aims_at(model, spell_id, &HOSTILE_TARGETS)
}

/// Whether the spell aims at the caster or an ally. Not the complement of [`harmful`]: a spell
/// with a hostile and a friendly effect is both, and one aimed at neither is neither.
pub(super) fn helpful(model: &Model, spell_id: u32) -> bool {
    aims_at(model, spell_id, &FRIENDLY_TARGETS)
}

/// `GetSpellBaseCooldown`'s rule: the longer of the spell's own and its category's recovery in
/// ms; 0 for a spell with only a global cooldown; `None` for one with neither, or no spell.
fn base_cooldown(model: &Model, spell_id: u32) -> Option<i64> {
    let own = data::int(model, spell_id, "recoveryTime")?;
    let category = data::int(model, spell_id, "categoryRecoveryTime").unwrap_or(0);
    let longest = own.max(category);
    if longest > 0 {
        return Some(longest);
    }
    (data::int(model, spell_id, "startRecoveryTime").unwrap_or(0) > 0).then_some(0)
}

/// `C_Spell.IsSelfBuff`'s rule: the spell has an effect, and every effect's two implicit targets
/// are "none" or "the caster".
fn self_buff(model: &Model, spell_id: u32) -> bool {
    let effects = data::ints(model, spell_id, "effect");
    let a = data::ints(model, spell_id, "effectImplicitTargetA");
    let b = data::ints(model, spell_id, "effectImplicitTargetB");
    let own = |v: &[i64], i: usize| matches!(v.get(i).copied().unwrap_or(0), 0 | 1);
    let mut any = false;
    for (i, &effect) in effects.iter().enumerate() {
        if effect == 0 {
            continue;
        }
        any = true;
        if !own(&a, i) || !own(&b, i) {
            return false;
        }
    }
    any
}

/// `GetSpellRequiredTargetLevel`'s rule, the server's downranking gate: a ranked, castable buff
/// above level 10 that lands an aura on an ally needs a target within ten levels of the spell.
/// 0 where the gate does not apply; `None` where the host has no row.
fn required_target_level(model: &Model, spell_id: u32) -> Option<i64> {
    let level = data::int(model, spell_id, "spellLevel")?;
    let ranked = display(model, spell_id)
        .is_some_and(|d| crate::script::spellbook::rank_number(d.rank.as_deref()) > 0);
    if level <= 10 || !ranked || spell::passive(model, spell_id) == Some(true) {
        return Some(0);
    }
    if harmful(model, spell_id) {
        return Some(0);
    }
    let effects = data::ints(model, spell_id, "effect");
    let targets = data::ints(model, spell_id, "effectImplicitTargetA");
    let auras_an_ally = effects.iter().enumerate().any(|(i, &effect)| {
        effect == EFFECT_AREA_AURA_PARTY
            || (effect == EFFECT_APPLY_AURA
                && targets.get(i).is_some_and(|t| ALLY_TARGETS.contains(t)))
    });
    Some(if auras_an_ally { level - 10 } else { 0 })
}

/// Whether a spell is cast at range: it has a maximum range, or it is delivered on the next
/// swing (`Attributes` `0x404`), which reaches as far as the weapon does.
fn has_range(model: &Model, spell_id: u32) -> bool {
    spell::range(model, spell_id).1 > 0.0
        || data::int(model, spell_id, "attributes").is_some_and(|a| a & 0x404 != 0)
}

/// The spell one of the three slot predicates is asked about, and whether it came out of the
/// pet's book. The forms are `(slot, bookType)` and `(name [, rank])`; `id_form` adds the lone
/// spell id `IsConsumableSpell` takes. `Ok(None)` is "no such spell", which answers nothing.
fn slot_predicate_spell(
    model: &Model,
    a: &Value,
    b: &Value,
    id_form: bool,
    usage: &str,
) -> mlua::Result<Option<(u32, bool)>> {
    match a {
        Value::Integer(_) | Value::Number(_) => {
            if id_form && !matches!(b, Value::String(_)) {
                return Ok(data::ident(model, a)
                    .filter(|&id| data::exists(model, id))
                    .map(|id| (id, false)));
            }
            Ok(data::slot(model, a, b).map(|s| (s.spell_id, data::is_pet_bank(b))))
        }
        Value::String(name) => {
            let name = name.to_str()?;
            let query = match b {
                Value::String(rank) => format!("{}({})", &*name, &*rank.to_str()?),
                _ => name.to_string(),
            };
            Ok(data::by_name(model, &query))
        }
        _ => Err(mlua::Error::runtime(format!("Usage: {usage}"))),
    }
}

/// The spell ids the overlay should light, from the model as it stands.
fn glowing(model: &Model) -> BTreeSet<u32> {
    let mut out = BTreeSet::new();
    let slots = &model.spellbook.slots;
    for s in slots {
        let ready = model
            .spell_usable
            .get(&s.spell_id)
            .is_some_and(|u| u.usable || u.out_of_power);
        if !ready || s.passive {
            continue;
        }
        if data::int(model, s.spell_id, "attributesEx4").is_some_and(|x| x & EX4_REACTIVE != 0) {
            out.extend(
                slots
                    .iter()
                    .filter(|o| o.name == s.name)
                    .map(|o| o.spell_id),
            );
        }
    }
    let tranced = model
        .auras
        .get("player")
        .is_some_and(|list| list.iter().any(|a| a.spell_id == SHADOW_TRANCE));
    if tranced {
        out.extend(
            slots
                .iter()
                .map(|s| s.spell_id)
                .filter(|id| SHADOW_BOLT.contains(id)),
        );
    }
    out
}

/// Publishes the overlay set: one `SPELL_ACTIVATION_OVERLAY_GLOW_HIDE` per spell that stopped
/// glowing, then one `_GLOW_SHOW` per spell that started. Called once a tick; with no usable
/// reactive spell and no proc it is one walk of the book and nothing fired.
pub(super) fn refresh_overlay(lua: &Lua) {
    let (hide, show): (Vec<u32>, Vec<u32>) = {
        let mut model = lua.app_data_mut::<Model>().expect("model app_data");
        if model.spell_usable.is_empty() && model.overlay_glow.is_empty() {
            return;
        }
        let next = glowing(&model);
        if next == model.overlay_glow {
            return;
        }
        let hide = model.overlay_glow.difference(&next).copied().collect();
        let show = next.difference(&model.overlay_glow).copied().collect();
        model.overlay_glow = next;
        (hide, show)
    };
    for id in hide {
        crate::script::tick::fire_event_into(
            lua,
            "SPELL_ACTIVATION_OVERLAY_GLOW_HIDE",
            vec![ScriptValue::Int(i64::from(id))],
        );
    }
    for id in show {
        crate::script::tick::fire_event_into(
            lua,
            "SPELL_ACTIVATION_OVERLAY_GLOW_SHOW",
            vec![ScriptValue::Int(i64::from(id))],
        );
    }
}

/// `C_SpellActivationOverlay`, and the bare `IsSpellOverlayed` that is the same function.
pub(super) fn install_overlay(lua: &Lua) -> mlua::Result<()> {
    let t = lua.create_table()?;
    let overlayed = lua.create_function(|lua, ident: Value| {
        let model = lua.app_data_ref::<Model>().expect("model app_data");
        Ok(data::ident(&model, &ident).is_some_and(|id| model.overlay_glow.contains(&id)))
    })?;
    t.set("IsSpellOverlayed", overlayed.clone())?;
    let g = lua.globals();
    g.set("IsSpellOverlayed", overlayed)?;
    g.set("C_SpellActivationOverlay", t)
}

/// Adds this file's members to `C_Spell` and registers its bare globals.
pub(super) fn install(lua: &Lua, t: &Table) -> mlua::Result<()> {
    let g = lua.globals();

    // `C_Spell.GetSpellLink(spellIdentifier)` -> the link, or nil.
    t.set(
        "GetSpellLink",
        lua.create_function(|lua, ident: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(data::ident(&model, &ident).and_then(|id| link(&model, id)))
        })?,
    )?;
    // `GetSpellLink(spell)` / `GetSpellLink(slot, bookType)` -> `link, spellID`, or one nil.
    g.set(
        "GetSpellLink",
        lua.create_function(|lua, (a, b): (Value, Value)| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let found = data::legacy(&model, &a, &b).and_then(|id| Some((link(&model, id)?, id)));
            Ok(match found {
                Some((link, id)) => MultiValue::from_vec(vec![
                    Value::String(lua.create_string(&link)?),
                    Value::Integer(i64::from(id)),
                ]),
                None => MultiValue::from_vec(vec![Value::Nil]),
            })
        })?,
    )?;

    // `C_Spell.GetSpellDescription(spellIdentifier)` -> the tooltip description with its tokens
    // resolved, or nil for no spell and for a spell that has none.
    t.set(
        "GetSpellDescription",
        lua.create_function(|lua, ident: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(data::ident(&model, &ident).and_then(|id| description(lua, &model, id)))
        })?,
    )?;
    // The same text. Retail varies it by the item the spell sits on; 1.12 has nothing to vary,
    // so the location is checked to be one and otherwise unused.
    t.set(
        "GetSpellDescriptionForItemLocation",
        lua.create_function(|lua, (ident, location): (Value, Value)| {
            if !matches!(location, Value::Table(_) | Value::String(_)) {
                return Err(mlua::Error::runtime(
                    "Usage: C_Spell.GetSpellDescriptionForItemLocation(spellIdentifier, itemLocation)",
                ));
            }
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(data::ident(&model, &ident).and_then(|id| description(lua, &model, id)))
        })?,
    )?;

    // `C_Spell.GetSpellEffectInfo(spellID)` -> an array of three tables, one per effect slot, an
    // unused slot all zeros; nil for an id no spell owns.
    t.set(
        "GetSpellEffectInfo",
        lua.create_function(|lua, ident: Value| {
            const FIELDS: [(&str, &str); 8] = [
                ("effect", "effect"),
                ("auraName", "effectApplyAuraName"),
                ("basePoints", "effectBasePoints"),
                ("baseDice", "effectBaseDice"),
                ("dieSides", "effectDieSides"),
                ("pointsPerLevel", "effectRealPointsPerLevel"),
                ("dicePerLevel", "effectDicePerLevel"),
                ("miscValue", "effectMiscValue"),
            ];
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(id) = data::ident(&model, &ident) else {
                return Ok(Value::Nil);
            };
            if effect_column(&model, id, "effect").is_none() {
                return Ok(Value::Nil);
            }
            let out = lua.create_table()?;
            let rows = [
                lua.create_table()?,
                lua.create_table()?,
                lua.create_table()?,
            ];
            for (key, field) in FIELDS {
                let column = effect_column(&model, id, field).unwrap_or([0.0; 3]);
                for (row, value) in rows.iter().zip(column) {
                    // A whole number stays an integer to Lua; the per-level terms are fractional.
                    if value.fract() == 0.0 {
                        row.set(key, value as i64)?;
                    } else {
                        row.set(key, value)?;
                    }
                }
            }
            for (i, row) in rows.into_iter().enumerate() {
                out.set(i + 1, row)?;
            }
            Ok(Value::Table(out))
        })?,
    )?;

    // `C_Spell.GetSpellRadius(spellIdentifier)` / `GetSpellRadius(spell | slot, bookType)` ->
    // `baseRadius, modifiedRadius` in yards, or nil for a spell with no area.
    let radius_values = |found: Option<(f64, f64)>| match found {
        Some((base, modified)) => {
            MultiValue::from_vec(vec![Value::Number(base), Value::Number(modified)])
        }
        None => MultiValue::from_vec(vec![Value::Nil]),
    };
    t.set(
        "GetSpellRadius",
        lua.create_function(move |lua, ident: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(radius_values(
                data::ident(&model, &ident).and_then(|id| spell::radius(&model, id)),
            ))
        })?,
    )?;
    g.set(
        "GetSpellRadius",
        lua.create_function(move |lua, (a, b): (Value, Value)| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(radius_values(
                data::legacy(&model, &a, &b).and_then(|id| spell::radius(&model, id)),
            ))
        })?,
    )?;

    // `C_Spell.GetSpellCastCount(spellIdentifier)` -> how many casts the carried reagents cover.
    t.set(
        "GetSpellCastCount",
        lua.create_function(|lua, ident: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(data::ident(&model, &ident).map_or(0, |id| cast_count(&model, id)))
        })?,
    )?;

    // `IsPlayerSpell(spellID)`: the player knows this exact id — everything the server has
    // taught, book button or not (talent passives, racials, recipes).
    g.set(
        "IsPlayerSpell",
        lua.create_function(|lua, ident: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(data::ident(&model, &ident).is_some_and(|id| {
                model.player_req.known_spells.contains(&id)
                    || model.spellbook.slots.iter().any(|s| s.spell_id == id)
            }))
        })?,
    )?;

    // `IsUsableSpell(spell)` / `IsUsableSpell(slot, bookType)` -> `usable, noMana` as 1/nil, the
    // pair `IsUsableAction` gives a bar slot holding the spell. Always two values.
    g.set(
        "IsUsableSpell",
        lua.create_function(|lua, (a, b): (Value, Value)| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let verdict = data::legacy(&model, &a, &b)
                .and_then(|id| model.spell_usable.get(&id).copied())
                .unwrap_or_default();
            let flag = |on: bool| if on { Value::Integer(1) } else { Value::Nil };
            Ok(MultiValue::from_vec(vec![
                flag(verdict.usable),
                flag(!verdict.usable && verdict.out_of_power),
            ]))
        })?,
    )?;

    // `GetSpellBaseCooldown(spellID)` -> ms, 0 for a spell with only a global cooldown, nil for
    // one with none at all or for no spell.
    g.set(
        "GetSpellBaseCooldown",
        lua.create_function(|lua, ident: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(data::ident(&model, &ident).and_then(|id| base_cooldown(&model, id)))
        })?,
    )?;

    // The three book-slot predicates 1.12 only has for action slots. Each answers true or false
    // for a spell it can find and nothing for one it cannot.
    //
    // - `IsAttackSpell`: the slot holds Attack.
    // - `IsAutoRepeatSpell`: the slot's spell is the one repeating right now. A pet's never is.
    // - `IsConsumableSpell`: the spell uses up a reagent.
    type Test = fn(&Model, u32, bool) -> bool;
    let predicates: [(&str, bool, Test); 3] = [
        ("IsAttackSpell", false, |_, id, pet| {
            !pet && id == data::ATTACK
        }),
        ("IsAutoRepeatSpell", false, |model, id, pet| {
            !pet && id == model.self_cast.auto_repeat_spell
        }),
        ("IsConsumableSpell", true, |model, id, _| {
            display(model, id).is_some_and(|d| !d.reagents.is_empty())
        }),
    ];
    for (name, id_form, test) in predicates {
        let usage = format!("{name}(slot, bookType) or {name}(name [, rank])");
        g.set(
            name,
            lua.create_function(move |lua, (a, b): (Value, Value)| {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                Ok(
                    match slot_predicate_spell(&model, &a, &b, id_form, &usage)? {
                        Some((id, pet)) => {
                            MultiValue::from_vec(vec![Value::Boolean(test(&model, id, pet))])
                        }
                        None => MultiValue::new(),
                    },
                )
            })?,
        )?;
    }

    // `C_Spell.GetSpellLossOfControlCooldown(spellIdentifier)` -> `startTime, duration` of the
    // control effect blocking the spell. This client tracks no such effect, so a spell that
    // exists answers the documented "nothing blocks it" pair; one that does not answers nil.
    t.set(
        "GetSpellLossOfControlCooldown",
        lua.create_function(|lua, ident: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(
                match data::ident(&model, &ident).filter(|&id| data::exists(&model, id)) {
                    Some(_) => MultiValue::from_vec(vec![Value::Integer(0), Value::Integer(0)]),
                    None => MultiValue::from_vec(vec![Value::Nil]),
                },
            )
        })?,
    )?;

    t.set(
        "IsSelfBuff",
        lua.create_function(|lua, ident: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(data::ident(&model, &ident).is_some_and(|id| self_buff(&model, id)))
        })?,
    )?;

    // `C_Spell.SpellHasRange(spellIdentifier)` / `SpellHasRange(spell | slot, bookType)`.
    t.set(
        "SpellHasRange",
        lua.create_function(|lua, ident: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(data::ident(&model, &ident).is_some_and(|id| has_range(&model, id)))
        })?,
    )?;
    g.set(
        "SpellHasRange",
        lua.create_function(|lua, (a, b): (Value, Value)| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(data::legacy(&model, &a, &b).is_some_and(|id| has_range(&model, id)))
        })?,
    )?;

    // Harmful is "an effect aims at an enemy", helpful "an effect aims at the caster or an
    // ally": two readings of the effect targets, so a spell may be both or neither. Both false
    // for no spell.
    type Aim = fn(&Model, u32) -> bool;
    for (bare, member, aim) in [
        ("IsHarmfulSpell", "IsSpellHarmful", harmful as Aim),
        ("IsHelpfulSpell", "IsSpellHelpful", helpful as Aim),
    ] {
        t.set(
            member,
            lua.create_function(move |lua, ident: Value| {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                Ok(data::ident(&model, &ident).is_some_and(|id| aim(&model, id)))
            })?,
        )?;
        g.set(
            bare,
            lua.create_function(move |lua, (a, b): (Value, Value)| {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                Ok(data::legacy(&model, &a, &b).is_some_and(|id| aim(&model, id)))
            })?,
        )?;
    }

    // `GetSpellSchool(spellID)` -> `schoolID, schoolName`: 1-based, and the English name whatever
    // the client's language. One nil for no spell.
    g.set(
        "GetSpellSchool",
        lua.create_function(|lua, ident: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let school = data::ident(&model, &ident)
                .and_then(|id| data::int(&model, id, "school"))
                .and_then(|s| usize::try_from(s).ok())
                .filter(|&s| s < SCHOOL_NAMES.len());
            Ok(match school {
                Some(s) => MultiValue::from_vec(vec![
                    Value::Integer(s as i64 + 1),
                    Value::String(lua.create_string(SCHOOL_NAMES[s])?),
                ]),
                None => MultiValue::from_vec(vec![Value::Nil]),
            })
        })?,
    )?;

    // `CastSpellByID(spellID [, target])` -> true once the cast is queued, nothing for a spell
    // neither book holds or a target that names no unit. A player spell queues where
    // `CastSpellByName` queues it; a pet spell queues where the pet book's `CastSpell` does, and
    // takes the pet's own target as that verb does.
    g.set(
        "CastSpellByID",
        lua.create_function(|lua, (id, target): (Value, Value)| {
            if !matches!(id, Value::Integer(_) | Value::Number(_)) {
                return Err(mlua::Error::runtime(
                    "Usage: CastSpellByID(spellID [, target])",
                ));
            }
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            let Some(id) = data::ident(&model, &id) else {
                return Ok(None);
            };
            let castable = |slots: &[crate::script::SpellSlotView]| {
                slots.iter().any(|s| s.spell_id == id && !s.passive)
            };
            if castable(&model.spellbook.slots) {
                let queued = match &target {
                    Value::String(token) => match token.to_str() {
                        Ok(token) => spell::queue_at_unit(&mut model, id, &token),
                        Err(_) => false,
                    },
                    _ => {
                        model.spell_casts.push(id);
                        true
                    }
                };
                return Ok(queued.then_some(true));
            }
            if castable(&model.pet_book.slots) {
                model.pet_spell_casts.push(id);
                return Ok(Some(true));
            }
            Ok(None)
        })?,
    )?;

    // `C_Spell.GetSpellLevelInfo(spellID)` -> `spellLevel, baseLevel, maxLevel`, or nil.
    t.set(
        "GetSpellLevelInfo",
        lua.create_function(|lua, ident: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let levels = data::ident(&model, &ident).and_then(|id| {
                Some([
                    data::int(&model, id, "spellLevel")?,
                    data::int(&model, id, "baseLevel")?,
                    data::int(&model, id, "maxLevel")?,
                ])
            });
            Ok(match levels {
                Some(levels) => MultiValue::from_iter(levels.map(Value::Integer)),
                None => MultiValue::from_vec(vec![Value::Nil]),
            })
        })?,
    )?;

    let required = lua.create_function(|lua, ident: Value| {
        let model = lua.app_data_ref::<Model>().expect("model app_data");
        Ok(data::ident(&model, &ident).and_then(|id| required_target_level(&model, id)))
    })?;
    t.set("GetSpellRequiredTargetLevel", required.clone())?;
    g.set("GetSpellRequiredTargetLevel", required)?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::script::{RecValue, SpellBookState, SpellLookup, SpellSlotView, UiScript};

    /// A book of four: Attack, Fireball rank 1 and 2, Overpower.
    fn book() -> SpellBookState {
        let slot = |spell_id: u32, name: &str, rank: Option<&str>| SpellSlotView {
            spell_id,
            name: name.into(),
            rank: rank.map(str::to_string),
            ..Default::default()
        };
        SpellBookState {
            tabs: Vec::new(),
            slots: vec![
                slot(6603, "Attack", None),
                slot(133, "Fireball", Some("Rank 1")),
                slot(143, "Fireball", Some("Rank 2")),
                slot(7384, "Overpower", Some("Rank 1")),
                slot(7887, "Overpower", Some("Rank 2")),
            ],
        }
    }

    /// A VM with [`book`] and a `Spell.dbc` stand-in for the rows the tests read.
    fn seeded() -> UiScript {
        let mut s = UiScript::new().unwrap();
        s.set_spellbook(book());
        let fields: crate::script::SpellRecFieldProbe = Box::new(|id, field| {
            let int = |v: i64| Some(RecValue::Int(v));
            let ints = |v: [i64; 3]| Some(RecValue::Ints(v.to_vec()));
            match (id, field) {
                // Fireball: fire, hostile, 8 s category-free cooldown stand-in, a GCD.
                (133 | 143, "school") => int(2),
                (133, "recoveryTime") => int(8000),
                (143, "recoveryTime") => int(0),
                (133 | 143, "categoryRecoveryTime") => int(0),
                (133 | 143, "startRecoveryTime") => int(1500),
                (133, "spellLevel") => int(1),
                (133, "baseLevel") => int(4),
                (133, "maxLevel") => int(5),
                (133, "effect") => ints([2, 6, 0]),
                (133, "effectApplyAuraName") => ints([0, 3, 0]),
                (133, "effectBasePoints") => ints([13, 1, 0]),
                (133 | 143, "effectImplicitTargetA") => ints([6, 6, 0]),
                (133, "effectRealPointsPerLevel") => Some(RecValue::Nums(vec![0.5, 0.0, 0.0])),
                // Overpower: reactive.
                (7384 | 7887, "attributesEx4") => int(0x200),
                // Divine Spirit rank 1: a level-30 buff on one ally.
                (14752, "spellLevel") => int(30),
                (14752, "attributesEx") => int(0),
                (14752, "attributes") => int(0),
                (14752, "effect") => ints([6, 0, 0]),
                (14752, "effectImplicitTargetA") => ints([21, 0, 0]),
                (14752, "effectImplicitTargetB") => ints([0, 0, 0]),
                // Frost Armor: a self buff with nothing else.
                (168, "effect") => ints([6, 6, 0]),
                (168, "effectImplicitTargetA") => ints([1, 1, 0]),
                (168, "effectImplicitTargetB") => ints([0, 0, 0]),
                (168, "attributesEx") => int(0),
                (168, "recoveryTime") => int(0),
                (168, "startRecoveryTime") => int(0),
                (168, "spellLevel") => int(1),
                _ => None,
            }
        });
        s.set_spell_rec_probes(fields, Box::new(|_| None));
        s.set_spell_probe(Box::new(|id| {
            let named = |name: &str, rank: Option<&str>| {
                Some(SpellLookup {
                    name: name.into(),
                    rank: rank.map(str::to_string),
                    ..Default::default()
                })
            };
            match id {
                14752 => named("Divine Spirit", Some("Rank 1")),
                168 => named("Frost Armor", Some("Rank 1")),
                23028 => Some(SpellLookup {
                    name: "Arcane Brilliance".into(),
                    reagents: vec![(17020, 1)],
                    ..Default::default()
                }),
                _ => None,
            }
        }));
        s
    }

    #[test]
    fn spell_links_carry_the_id_and_the_bare_form_returns_it_too() {
        let s = seeded();
        let link = "|cff71d5ff|Hspell:133:0|h[Fireball]|h|r";
        assert_eq!(
            s.eval::<String>("return C_Spell.GetSpellLink(133)")
                .unwrap(),
            link
        );
        // A name resolves to the highest rank held; a link to itself.
        assert_eq!(
            s.eval::<(String, i64)>(r#"return GetSpellLink("Fireball")"#)
                .unwrap(),
            ("|cff71d5ff|Hspell:143:0|h[Fireball]|h|r".to_string(), 143)
        );
        assert_eq!(
            s.eval::<(String, i64)>(r#"return GetSpellLink(2, "spell")"#)
                .unwrap(),
            (link.to_string(), 133)
        );
        assert_eq!(
            s.eval::<(i64, bool)>(
                "return select('#', GetSpellLink(99999)), GetSpellLink(99999) == nil"
            )
            .unwrap(),
            (1, true)
        );
        assert!(s
            .eval::<bool>(r#"return C_Spell.GetSpellLink("No Such Spell") == nil"#)
            .unwrap());
    }

    #[test]
    fn school_base_cooldown_and_levels_read_the_row() {
        let s = seeded();
        assert_eq!(
            s.eval::<(i64, String)>("return GetSpellSchool(133)")
                .unwrap(),
            (3, "Fire".to_string())
        );
        assert!(s
            .eval::<bool>("return GetSpellSchool(99999) == nil")
            .unwrap());
        assert_eq!(
            s.eval::<i64>("return GetSpellBaseCooldown(133)").unwrap(),
            8000
        );
        // Only a global cooldown is 0; neither is nil.
        assert_eq!(
            s.eval::<i64>("return GetSpellBaseCooldown(143)").unwrap(),
            0
        );
        assert!(s
            .eval::<bool>("return GetSpellBaseCooldown(168) == nil")
            .unwrap());
        assert!(s
            .eval::<bool>("return GetSpellBaseCooldown(99999) == nil")
            .unwrap());
        assert_eq!(
            s.eval::<(i64, i64, i64)>("return C_Spell.GetSpellLevelInfo(133)")
                .unwrap(),
            (1, 4, 5)
        );
        assert!(s
            .eval::<bool>("return C_Spell.GetSpellLevelInfo(99999) == nil")
            .unwrap());
    }

    #[test]
    fn effect_info_is_three_rows_with_unused_slots_zeroed() {
        let s = seeded();
        assert_eq!(
            s.eval::<(i64, i64, i64, i64, f64, i64, i64)>(
                "local fx = C_Spell.GetSpellEffectInfo(133) \
                 return table.getn(fx), fx[1].effect, fx[2].auraName, fx[1].basePoints, \
                        fx[1].pointsPerLevel, fx[3].effect, fx[3].miscValue"
            )
            .unwrap(),
            (3, 2, 3, 13, 0.5, 0, 0)
        );
        assert!(s
            .eval::<bool>("return C_Spell.GetSpellEffectInfo(99999) == nil")
            .unwrap());
    }

    #[test]
    fn harmful_and_helpful_read_the_effect_targets_and_are_both_false_for_no_spell() {
        let s = seeded();
        assert_eq!(
            s.eval::<(bool, bool, bool, bool)>(
                r#"return IsHarmfulSpell(133), IsHelpfulSpell(133),
                          IsHarmfulSpell(2, "spell"), C_Spell.IsSpellHarmful("Fireball")"#
            )
            .unwrap(),
            (true, false, true, true)
        );
        assert_eq!(
            s.eval::<(bool, bool)>("return IsHarmfulSpell(168), C_Spell.IsSpellHelpful(168)")
                .unwrap(),
            (false, true)
        );
        assert_eq!(
            s.eval::<(bool, bool)>("return IsHarmfulSpell(99999), IsHelpfulSpell(99999)")
                .unwrap(),
            (false, false)
        );
    }

    #[test]
    fn self_buff_and_required_target_level_follow_the_effect_targets() {
        let s = seeded();
        assert_eq!(
            s.eval::<(bool, bool, bool)>(
                "return C_Spell.IsSelfBuff(168), C_Spell.IsSelfBuff(133), \
                        C_Spell.IsSelfBuff(99999)"
            )
            .unwrap(),
            (true, false, false)
        );
        assert_eq!(
            s.eval::<(i64, i64, i64)>(
                "return GetSpellRequiredTargetLevel(14752), \
                        C_Spell.GetSpellRequiredTargetLevel(133), \
                        GetSpellRequiredTargetLevel(168)"
            )
            .unwrap(),
            (20, 0, 0)
        );
        assert!(s
            .eval::<bool>("return GetSpellRequiredTargetLevel(99999) == nil")
            .unwrap());
    }

    #[test]
    fn the_slot_predicates_answer_true_false_or_nothing_and_raise_on_a_table() {
        let s = seeded();
        assert_eq!(
            s.eval::<(bool, bool, bool, i64, i64)>(
                r#"return IsAttackSpell(1, "spell"), IsAttackSpell(2, "spell"),
                          IsAttackSpell("Attack"),
                          select('#', IsAttackSpell("Nope")),
                          select('#', IsAttackSpell(2000, "spell"))"#
            )
            .unwrap(),
            (true, false, true, 0, 0)
        );
        // A name with the rank as the second argument.
        assert!(!s
            .eval::<bool>(r#"return IsAutoRepeatSpell("Fireball", "Rank 1")"#)
            .unwrap());
        // A lone number is a spell id to `IsConsumableSpell`, and to it alone.
        assert_eq!(
            s.eval::<(bool, bool)>("return IsConsumableSpell(23028), IsConsumableSpell(133)")
                .unwrap(),
            (true, false)
        );
        let error = s.run("IsAttackSpell({})").unwrap_err().to_string();
        assert!(error.contains("Usage: IsAttackSpell"), "{error}");
    }

    #[test]
    fn is_usable_spell_is_always_two_values_of_one_or_nil() {
        let mut s = seeded();
        let mut usable = std::collections::HashMap::new();
        usable.insert(
            133,
            crate::script::SpellUsable {
                usable: true,
                ..Default::default()
            },
        );
        usable.insert(
            143,
            crate::script::SpellUsable {
                out_of_power: true,
                ..Default::default()
            },
        );
        s.set_spell_usable(usable);
        assert_eq!(
            s.eval::<(i64, Option<i64>, Option<i64>)>(
                "local a, b = IsUsableSpell(133) return select('#', IsUsableSpell(133)), a, b"
            )
            .unwrap(),
            (2, Some(1), None)
        );
        assert_eq!(
            s.eval::<(Option<i64>, Option<i64>)>(r#"return IsUsableSpell(3, "spell")"#)
                .unwrap(),
            (None, Some(1))
        );
        assert_eq!(
            s.eval::<(i64, Option<i64>, Option<i64>)>(
                "local a, b = IsUsableSpell(99999) return select('#', IsUsableSpell(99999)), a, b"
            )
            .unwrap(),
            (2, None, None)
        );
    }

    #[test]
    fn cast_spell_by_id_queues_the_exact_rank_and_answers_nothing_for_an_unknown_spell() {
        let mut s = seeded();
        assert!(s.eval::<bool>("return CastSpellByID(133)").unwrap());
        assert_eq!(s.take_spell_casts(), vec![133]);
        assert_eq!(
            s.eval::<i64>("return select('#', CastSpellByID(99999))")
                .unwrap(),
            1
        );
        assert!(s
            .eval::<bool>("return CastSpellByID(99999) == nil")
            .unwrap());
        // A target naming no unit queues nothing.
        assert!(s
            .eval::<bool>(r#"return CastSpellByID(133, "target") == nil"#)
            .unwrap());
        assert!(s.take_spell_casts().is_empty());
        assert!(s.take_unit_spell_casts().is_empty());
        let error = s
            .run(r#"CastSpellByID("Fireball")"#)
            .unwrap_err()
            .to_string();
        assert!(error.contains("Usage: CastSpellByID"), "{error}");
    }

    #[test]
    fn is_player_spell_reads_the_book_and_the_loss_of_control_pair_is_zero() {
        let s = seeded();
        assert_eq!(
            s.eval::<(bool, bool)>("return IsPlayerSpell(133), IsPlayerSpell(168)")
                .unwrap(),
            (true, false)
        );
        assert_eq!(
            s.eval::<(i64, i64)>("return C_Spell.GetSpellLossOfControlCooldown(133)")
                .unwrap(),
            (0, 0)
        );
        assert!(s
            .eval::<bool>("return C_Spell.GetSpellLossOfControlCooldown(99999) == nil")
            .unwrap());
        assert_eq!(
            s.eval::<(i64, i64)>(
                "return C_Spell.GetSpellCastCount(23028), C_Spell.GetSpellCastCount(133)"
            )
            .unwrap(),
            (0, 0)
        );
    }

    #[test]
    fn a_usable_reactive_spell_glows_at_every_rank_and_fires_the_two_events() {
        let mut s = seeded();
        s.run(
            "GLOW = {} local f = CreateFrame('Frame') \
             f:RegisterEvent('SPELL_ACTIVATION_OVERLAY_GLOW_SHOW') \
             f:RegisterEvent('SPELL_ACTIVATION_OVERLAY_GLOW_HIDE') \
             f:SetScript('OnEvent', function() \
                 table.insert(GLOW, event .. ':' .. arg1) end)",
        )
        .unwrap();
        assert!(!s.eval::<bool>("return IsSpellOverlayed(7384)").unwrap());
        let mut usable = std::collections::HashMap::new();
        usable.insert(
            7887,
            crate::script::SpellUsable {
                usable: true,
                ..Default::default()
            },
        );
        // A usable spell that is not reactive lights nothing.
        usable.insert(
            133,
            crate::script::SpellUsable {
                usable: true,
                ..Default::default()
            },
        );
        s.set_spell_usable(usable);
        s.tick(0.01);
        assert_eq!(
            s.eval::<(bool, bool, bool)>(
                "return IsSpellOverlayed(7384), \
                        C_SpellActivationOverlay.IsSpellOverlayed(7887), IsSpellOverlayed(133)"
            )
            .unwrap(),
            (true, true, false)
        );
        assert_eq!(
            s.eval::<String>("return table.concat(GLOW, ' ')").unwrap(),
            "SPELL_ACTIVATION_OVERLAY_GLOW_SHOW:7384 SPELL_ACTIVATION_OVERLAY_GLOW_SHOW:7887"
        );
        s.set_spell_usable(std::collections::HashMap::new());
        s.tick(0.01);
        assert!(!s.eval::<bool>("return IsSpellOverlayed(7384)").unwrap());
        assert_eq!(s.eval::<i64>("return table.getn(GLOW)").unwrap(), 4);
        assert!(s.take_errors().is_empty());
    }
}
