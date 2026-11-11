//! ClassicAPI's remaining `Unit` bare globals, the ones backed by data `UnitState` already
//! carries. Kept apart from `unit.rs` (the GUID pair) only because that file is about GUIDs and
//! these are not.
//!
//! These are the resolved-snapshot readers — `UnitClassBase` alone appears 33 times in pfUI,
//! where it stops the load at file scope. The ones that read a raw descriptor column, a distance
//! or a creature template are in `unit_fields.rs`.

use mlua::Lua;

use super::unit_fields::{int_field, num_field};
use crate::script::Model;

/// Read one field off a unit token's snapshot, `None` for a token naming nothing live.
fn with_unit<T>(
    lua: &Lua,
    token: &Option<String>,
    f: impl FnOnce(&crate::script::UnitState) -> T,
) -> Option<T> {
    let model = lua.app_data_ref::<Model>().expect("model app_data");
    token.as_deref().and_then(|t| model.unit(t)).map(f)
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();

    // UnitSpellHaste(unit) → the unit's spell haste as a percentage, off `UNIT_MOD_CAST_SPEED`:
    // the cast-time multiplier is 1.0 unhasted, so the percentage is `(1 / multiplier - 1) * 100`.
    //
    // 0 for a unit that does not resolve and for one whose column is absent or not positive —
    // the unhasted answer, which on 1.12 is nearly every unit: no item grants haste, and only a
    // handful of auras (Curse of Tongues, Mind-numbing Poison) move the multiplier at all.
    //
    // pfUI's player module calls it unguarded into a `string.format("%.1f%%")`
    // (`modules/player.lua:87`), so the answer is always a number.
    g.set(
        "UnitSpellHaste",
        lua.create_function(|lua, token: Option<String>| {
            let speed = with_unit(lua, &token, |u| num_field(u, "modCastSpeed")).flatten();
            Ok(match speed {
                Some(m) if m > 0.0 => (1.0 / m - 1.0) * 100.0,
                _ => 0.0,
            })
        })?,
    )?;

    // UnitClassBase(unit) → classFile, classID: the uppercase class token ("WARRIOR"), stock
    // `UnitClass`'s second value, and the `ChrClasses.dbc` row. Players only: a creature has no
    // class row, and answering one would make `UnitClassBase(unit)` a truthy class for every mob.
    // Two nils for a unit with no class; a missing argument raises, as `UnitClass` does.
    g.set(
        "UnitClassBase",
        lua.create_function(|lua, token: Option<String>| {
            if token.is_none() {
                return Err(mlua::Error::runtime(r#"Usage: UnitClassBase("unit")"#));
            }
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(u) = token.as_deref().and_then(|t| model.unit(t)) else {
                return Ok((None, None));
            };
            let Some(file) = u.class_file.clone() else {
                return Ok((None, None));
            };
            // The class byte of `UNIT_FIELD_BYTES_0` when the raw block is there; a snapshot
            // built without one (an out-of-range roster member) finds the row by its token.
            let id = int_field(u, "bytes0")
                .map(|b| (b >> 8) & 0xFF)
                .filter(|id| *id != 0)
                .or_else(|| {
                    model
                        .class_info
                        .iter()
                        .find(|(_, c)| c.class_file.eq_ignore_ascii_case(&file))
                        .map(|(id, _)| i64::from(*id))
                });
            Ok((Some(file), id))
        })?,
    )?;

    // UnitRaceBase(unit) → raceFile, raceID: the race file token ("NightElf"), stock `UnitRace`'s
    // second value, and the `ChrRaces.dbc` row. Two nils for a unit with no race.
    g.set(
        "UnitRaceBase",
        lua.create_function(|lua, token: Option<String>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(u) = token.as_deref().and_then(|t| model.unit(t)) else {
                return Ok((None, None));
            };
            let Some(file) = u.race_file.clone() else {
                return Ok((None, None));
            };
            let id = int_field(u, "bytes0")
                .map(|b| b & 0xFF)
                .filter(|id| *id != 0)
                .or_else(|| {
                    model
                        .race_info
                        .iter()
                        .find(|(_, r)| r.client_file_string.eq_ignore_ascii_case(&file))
                        .map(|(id, _)| i64::from(*id))
                });
            Ok((Some(file), id))
        })?,
    )?;

    // UnitSubName(unit) → a creature's `<Subname>` title, nil for a player. The same string the
    // overhead name and tooltip already draw.
    g.set(
        "UnitSubName",
        lua.create_function(|lua, token: Option<String>| {
            Ok(with_unit(lua, &token, |u| u.subtitle.clone()).flatten())
        })?,
    )?;

    // UnitIsFeignDeath(unit): `UNIT_DYNAMIC_FLAGS` bit 0x20, the hunter feign. Players only in
    // practice, but the flag is read raw rather than gated, as the reference's own tests are.
    // A boolean; false for a token naming nothing.
    g.set(
        "UnitIsFeignDeath",
        lua.create_function(|lua, token: Option<String>| {
            Ok(with_unit(lua, &token, |u| u.dynamic_flags & 0x20 != 0).unwrap_or(false))
        })?,
    )?;

    // UnitCreatureTypeID(unit) → the creature type as a **number** (`SMSG_CREATURE_QUERY_RESPONSE`'s
    // `CreatureType`), where stock 1.12's `UnitCreatureType` answers the localized word. Both come
    // from the same cached template; the number is carried separately rather than reverse-looked-up
    // from the word, which would be wrong on any non-enUS realm.
    //
    // **The argument is usually a GUID here, not a token.** pfUI's nameplate module calls
    // `UnitCreatureTypeID(plate.cachedGuid)` (`modules/nameplates.lua:295`), which `Model::unit`
    // resolves through the SuperWoW raw-GUID arm — so a token works too and neither needs a special
    // case. Its comment is `-- nil retries next call`, so a nil answer is retried **every frame per
    // plate**: with the verb missing that was 1,014 raises in one session, and each one aborted the
    // plate's styling partway, which is what made styled nameplates come out misaligned rather than
    // simply unstyled.
    //
    // nil for a unit with no cached creature template. A player is 7, Humanoid: every playable
    // race is one, which is what the reference's own type resolver answers for a player.
    g.set(
        "UnitCreatureTypeID",
        lua.create_function(|lua, token: Option<String>| {
            Ok(with_unit(lua, &token, |u| {
                if u.is_player {
                    Some(HUMANOID)
                } else {
                    u.creature_type_id
                }
            })
            .flatten())
        })?,
    )?;

    // UnitPower(unit[, powerType[, unmodified]]) / UnitPowerMax(…) → the later-client getters
    // stock 1.12 spells `UnitMana`/`UnitManaMax`. With no `powerType` they answer the unit's
    // *active* slot, exactly as the stock pair does. The optional second argument is the whole
    // reason the verb exists: it reads a slot the unit is not currently on, which is how pfUI draws
    // a shapeshifted druid's mana (`api/unitframes.lua:1601`'s own comment says so) while the
    // active slot is energy or rage.
    //
    // Always a number: 0 for a unit that does not resolve, which pfUI's
    // `UnitPower(unitstr, powerType) or 0` shows a caller assuming.
    //
    // UnitPowerMissing(…) is the pair's difference, floored at 0.
    for (name, which) in [
        ("UnitPower", Which::Current),
        ("UnitPowerMax", Which::Max),
        ("UnitPowerMissing", Which::Missing),
    ] {
        g.set(
            name,
            lua.create_function(
                move |lua, (token, power_type, raw): (Option<String>, mlua::Value, mlua::Value)| {
                    let power_type = match power_type {
                        mlua::Value::Integer(i) => Some(i),
                        mlua::Value::Number(n) => Some(n as i64),
                        _ => None,
                    };
                    let raw = !matches!(raw, mlua::Value::Nil | mlua::Value::Boolean(false));
                    Ok(with_unit(lua, &token, |u| {
                        let (cur, max) = power_pair(u, power_type, raw);
                        match which {
                            Which::Current => cur,
                            Which::Max => max,
                            Which::Missing => max.saturating_sub(cur),
                        }
                    })
                    .unwrap_or(0))
                },
            )?,
        )?;
    }

    Ok(())
}

/// `CreatureType.dbc` row 7, the type of every playable race.
const HUMANOID: u32 = 7;

/// Which of the three `UnitPower`-family answers a binding gives.
#[derive(Clone, Copy)]
enum Which {
    Current,
    Max,
    Missing,
}

/// What divides a raw power column into the number Lua shows: rage is stored tenfold, happiness
/// a thousandfold (`0x86f978`, the table `UnitMana` divides by).
const POWER_DIVISOR: [u32; 5] = [1, 10, 1, 1, 1000];

/// The `(current, max)` a `UnitPower`-family call asked for.
///
/// The slot is `power_type` when it names one of the five descriptor slots; `5` and `6` (runes,
/// runic power) are real enum values with no slot and read 0; anything else — absent, negative
/// (`Enum.PowerType.None` is -1, `HealthCost` -2) or past the enum — is the unit's primary power.
///
/// `raw` skips the display divisor: the descriptor's own column when the snapshot carries the raw
/// block, otherwise the shown value scaled back up.
fn power_pair(u: &crate::script::UnitState, power_type: Option<i64>, raw: bool) -> (u32, u32) {
    let slot = match power_type {
        Some(i @ 0..=4) => i as usize,
        Some(5 | 6) => return (0, 0),
        _ => usize::from(u.power_type),
    };
    let primary = slot == usize::from(u.power_type);
    let shown = |active: u32, slots: &[u32; 5]| -> u32 {
        // The active slot is carried apart from the five, so a snapshot that fills only it still
        // answers its own primary.
        match slots.get(slot) {
            Some(v) if !primary || *v != 0 => *v,
            _ if primary => active,
            _ => 0,
        }
    };
    let (cur, max) = (shown(u.power, &u.powers), shown(u.max_power, &u.max_powers));
    if !raw {
        return (cur, max);
    }
    let divisor = POWER_DIVISOR.get(slot).copied().unwrap_or(1);
    let column = |prefix: &str, shown: u32| -> u32 {
        int_field(u, &format!("{prefix}{}", slot + 1))
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or_else(|| shown.saturating_mul(divisor))
    };
    (column("power", cur), column("maxPower", max))
}

#[cfg(test)]
mod tests {
    use crate::script::{UiScript, UnitState};

    #[test]
    fn class_and_race_base_answer_the_token_and_the_row_id() {
        use crate::script::RecValue;

        let mut s = UiScript::new().unwrap();
        s.set_unit(
            "target",
            Some(UnitState {
                exists: true,
                class: Some("Warrior".into()),
                class_file: Some("WARRIOR".into()),
                race: Some("Night Elf".into()),
                race_file: Some("NightElf".into()),
                // Race 4 (Night Elf), class 1 (Warrior), the two low bytes.
                fields: vec![("bytes0", RecValue::Int(0x0104))],
                ..Default::default()
            }),
        );
        assert_eq!(
            s.eval::<(String, i64)>(r#"return UnitClassBase("target")"#)
                .unwrap(),
            ("WARRIOR".to_string(), 1),
            "the uppercase token, not the localized name, then the class row"
        );
        assert_eq!(
            s.eval::<(String, i64)>(r#"return UnitRaceBase("target")"#)
                .unwrap(),
            ("NightElf".to_string(), 4)
        );
        // A creature carries no class row; answering one would make every mob truthy.
        s.set_unit(
            "npc",
            Some(UnitState {
                exists: true,
                ..Default::default()
            }),
        );
        assert_eq!(
            s.eval::<i64>(r##"return select("#", UnitClassBase("npc"))"##)
                .unwrap(),
            2,
            "two nils, not one and not none"
        );
        assert!(s
            .eval::<bool>(
                r#"local a, b = UnitClassBase("npc")
                   local c, d = UnitRaceBase("nobody")
                   return a == nil and b == nil and c == nil and d == nil"#
            )
            .unwrap());
        assert!(
            s.run("UnitClassBase()").is_err(),
            "a missing unit raises, as UnitClass does"
        );
    }

    /// A snapshot with no raw descriptor block — a roster member out of range — still names its
    /// row, through the fed `ChrClasses`/`ChrRaces` tokens.
    #[test]
    fn the_row_id_falls_back_to_the_fed_class_and_race_tables() {
        use crate::script::{ClassInfo, RaceInfo};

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
                    faction_group: Some("Alliance".into()),
                },
            )]
            .into_iter()
            .collect(),
        );
        s.set_unit(
            "party1",
            Some(UnitState {
                exists: true,
                class_file: Some("MAGE".into()),
                race_file: Some("Gnome".into()),
                ..Default::default()
            }),
        );
        assert_eq!(
            s.eval::<(String, i64)>(r#"return UnitClassBase("party1")"#)
                .unwrap(),
            ("MAGE".to_string(), 8)
        );
        assert_eq!(
            s.eval::<(String, i64)>(r#"return UnitRaceBase("party1")"#)
                .unwrap(),
            ("Gnome".to_string(), 7)
        );
    }

    #[test]
    fn feign_death_is_a_boolean_and_false_for_nobody() {
        let mut s = UiScript::new().unwrap();
        s.set_unit(
            "target",
            Some(UnitState {
                exists: true,
                dynamic_flags: 0x20,
                ..Default::default()
            }),
        );
        assert!(s
            .eval::<bool>(r#"return UnitIsFeignDeath("target") == true"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return UnitIsFeignDeath("nobody") == false"#)
            .unwrap());
    }

    /// A cat-form druid: energy is the active slot, mana is still sitting in slot 0. The state every
    /// `UnitPower` test below reads, because it is the case the two-argument form exists for.
    fn shapeshifted_druid() -> UnitState {
        UnitState {
            exists: true,
            power_type: 3,
            power: 60,
            max_power: 100,
            powers: [1200, 0, 0, 60, 0],
            max_powers: [3000, 0, 0, 100, 0],
            ..Default::default()
        }
    }

    /// With no second argument the pair must agree with the stock `UnitMana`/`UnitManaMax` — same
    /// unit, same numbers, whichever slot happens to be active.
    #[test]
    fn with_no_power_type_it_answers_the_active_slot_like_unit_mana_does() {
        let mut s = UiScript::new().unwrap();
        s.set_unit("player", Some(shapeshifted_druid()));
        assert_eq!(
            s.eval::<(i64, i64)>(r#"return UnitPower("player"), UnitMana("player")"#)
                .unwrap(),
            (60, 60)
        );
        assert_eq!(
            s.eval::<(i64, i64)>(r#"return UnitPowerMax("player"), UnitManaMax("player")"#)
                .unwrap(),
            (100, 100)
        );
    }

    /// The reason the two-argument form exists, and pfUI's actual call: read the mana slot while
    /// the druid is in a form that is not on mana.
    #[test]
    fn a_power_type_argument_reads_a_slot_the_unit_is_not_on() {
        let mut s = UiScript::new().unwrap();
        s.set_unit("player", Some(shapeshifted_druid()));
        assert_eq!(
            s.eval::<(i64, i64)>(
                r#"return UnitPower("player", Enum.PowerType.Mana),
                          UnitPowerMax("player", Enum.PowerType.Mana)"#
            )
            .unwrap(),
            (1200, 3000),
            "the mana slot, not the active energy one — pfUI's druid bar depends on exactly this"
        );
        assert_eq!(
            s.eval::<i64>(r#"return UnitPower("player", Enum.PowerType.Energy)"#)
                .unwrap(),
            60,
            "and asking for the active slot by number agrees with asking for nothing"
        );
    }

    /// `Enum.PowerType.None` is -1 and `HealthCost` is -2, so a negative index is a real call, not
    /// a hypothetical: it means "the primary power", as does any value past the enum. Only 5 and
    /// 6, the two enum values with no descriptor slot, read 0.
    #[test]
    fn a_power_type_outside_the_five_slots_is_the_primary_or_zero_never_nil() {
        let mut s = UiScript::new().unwrap();
        s.set_unit("player", Some(shapeshifted_druid()));
        for primary in ["-1", "-2", "99", "nil"] {
            assert_eq!(
                s.eval::<i64>(&format!(r#"return UnitPower("player", {primary})"#))
                    .unwrap(),
                60,
                "UnitPower(player, {primary})"
            );
        }
        for slotless in ["5", "6"] {
            assert_eq!(
                s.eval::<i64>(&format!(r#"return UnitPower("player", {slotless})"#))
                    .unwrap(),
                0,
                "UnitPower(player, {slotless})"
            );
        }
        // A token naming nothing is 0, a number a caller can do arithmetic on.
        assert_eq!(
            s.eval::<i64>(r#"return UnitPower("nobody", 0)"#).unwrap(),
            0
        );
    }

    /// The third argument skips the display divisor: rage is stored tenfold. The deficit is taken
    /// between the two shown values, so 1000/55 raw is 100 - 5 = 95, not (1000 - 55) / 10.
    #[test]
    fn unmodified_reads_the_raw_column_and_missing_is_the_shown_difference() {
        use crate::script::RecValue;

        let mut s = UiScript::new().unwrap();
        s.set_unit(
            "player",
            Some(UnitState {
                exists: true,
                power_type: 1,
                power: 5,
                max_power: 100,
                powers: [0, 5, 0, 0, 0],
                max_powers: [0, 100, 0, 0, 0],
                fields: vec![
                    ("power2", RecValue::Int(55)),
                    ("maxPower2", RecValue::Int(1000)),
                ],
                ..Default::default()
            }),
        );
        assert_eq!(
            s.eval::<(i64, i64)>(
                r#"return UnitPower("player", 1, true), UnitPowerMax("player", 1, true)"#
            )
            .unwrap(),
            (55, 1000)
        );
        assert_eq!(
            s.eval::<(i64, i64, i64)>(
                r#"return UnitPowerMissing("player"), UnitPowerMissing("player", 1),
                          UnitPowerMissing("player", 1, true)"#
            )
            .unwrap(),
            (95, 95, 945)
        );
        assert_eq!(
            s.eval::<i64>(r#"return UnitPowerMissing("nobody")"#)
                .unwrap(),
            0
        );
    }

    /// pfUI's nameplate call shape: a **GUID**, not a token (`modules/nameplates.lua:295`), which
    /// reaches the unit through the same SuperWoW raw-GUID arm every other compat verb uses.
    #[test]
    fn unit_creature_type_id_answers_by_guid_as_the_nameplate_module_asks() {
        let mut s = UiScript::new().unwrap();
        s.set_unit(
            "target",
            Some(UnitState {
                exists: true,
                guid: 0xdead_beef,
                creature_type_name: Some("Beast".into()),
                creature_type_id: Some(1),
                ..Default::default()
            }),
        );
        assert_eq!(
            s.eval::<i64>(r#"return UnitCreatureTypeID("target")"#)
                .unwrap(),
            1
        );
        assert_eq!(
            s.eval::<i64>(r#"return UnitCreatureTypeID("00000000deadbeef")"#)
                .unwrap(),
            1,
            "the GUID form is the one pfUI actually uses"
        );
        // The word and the number describe the same unit and are carried independently, so a
        // localized realm cannot make them disagree.
        assert_eq!(
            s.eval::<String>(r#"return UnitCreatureType("target")"#)
                .unwrap(),
            "Beast"
        );
    }

    /// A unit with no cached creature template answers nil, the same absence stock
    /// `UnitCreatureType` reports; a player is a Humanoid.
    #[test]
    fn a_unit_with_no_creature_template_answers_nil_and_a_player_is_humanoid() {
        let mut s = UiScript::new().unwrap();
        s.set_unit(
            "player",
            Some(UnitState {
                exists: true,
                is_player: true,
                ..Default::default()
            }),
        );
        s.set_unit(
            "target",
            Some(UnitState {
                exists: true,
                ..Default::default()
            }),
        );
        assert_eq!(
            s.eval::<i64>(r#"return UnitCreatureTypeID("player")"#)
                .unwrap(),
            7
        );
        assert_eq!(
            s.eval::<Option<i64>>(r#"return UnitCreatureTypeID("target")"#)
                .unwrap(),
            None,
            "zero would read as a real creature type"
        );
        assert_eq!(
            s.eval::<Option<i64>>(r#"return UnitCreatureTypeID("nobody")"#)
                .unwrap(),
            None
        );
    }

    /// pfUI's player module, `modules/player.lua:87`, transcribed: it calls this unguarded into
    /// a `string.format("%.1f%%")`, so the value has to be a number for the line to render at
    /// all — and 0 is the true figure, 1.12 having no haste stat anywhere.
    #[test]
    fn spell_haste_is_zero_for_a_unit_that_resolves() {
        let mut s = UiScript::new().unwrap();
        s.set_unit("player", Some(crate::script::UnitState::default()));
        assert_eq!(
            s.eval::<f64>(r#"return UnitSpellHaste("player")"#).unwrap(),
            0.0
        );
        assert_eq!(
            s.eval::<String>(r#"return string.format("%.1f%%", UnitSpellHaste("player"))"#)
                .unwrap(),
            "0.0%",
            "the call site formats it straight into its readout"
        );
    }

    /// The percentage is the inverse of the cast-time multiplier: half the cast time is 100%
    /// haste, a slowing curse is negative, and a unit that does not resolve is unhasted.
    #[test]
    fn spell_haste_inverts_the_cast_speed_multiplier() {
        use crate::script::RecValue;

        let mut s = UiScript::new().unwrap();
        let unit = |m: f64| UnitState {
            exists: true,
            fields: vec![("modCastSpeed", RecValue::Num(m))],
            ..Default::default()
        };
        s.set_unit("player", Some(unit(0.5)));
        s.set_unit("target", Some(unit(1.6)));
        assert!(
            (s.eval::<f64>(r#"return UnitSpellHaste("player")"#).unwrap() - 100.0).abs() < 1e-9
        );
        assert!((s.eval::<f64>(r#"return UnitSpellHaste("target")"#).unwrap() + 37.5).abs() < 1e-9);
        assert_eq!(
            s.eval::<f64>(r#"return UnitSpellHaste("nobody")"#).unwrap(),
            0.0
        );
        assert_eq!(s.eval::<f64>("return UnitSpellHaste()").unwrap(), 0.0);
    }
}
