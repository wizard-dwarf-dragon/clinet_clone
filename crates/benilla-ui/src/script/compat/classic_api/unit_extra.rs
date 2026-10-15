//! ClassicAPI's remaining `Unit` bare globals, the ones backed by data `UnitState` already
//! carries. Kept apart from `unit.rs` (the GUID pair) only because that file is about GUIDs and
//! these are not.
//!
//! Scope is what the installed addons actually call — `UnitClassBase` alone appears 33 times in
//! pfUI, where it stops the load at file scope. Functions needing data no feed supplies
//! (`UnitInRange`, `UnitInLineOfSight`, `GetUnitSpeed`, `UnitSpellHaste`, `UnitCreatedBySpell`)
//! are listed in `docs/ADDON_COMPAT.md` rather than guessed at: a wrong range or speed is worse
//! than an absent one, because a caller cannot tell it is wrong.

use mlua::Lua;

use crate::script::binding_abi::flag;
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

    // UnitSpellHaste(unit) → the unit's spell haste as a percentage.
    //
    // **0 is the answer, not a stub.** 1.12 has no haste stat: no `UNIT_FIELD` carries one, no
    // item grants one, and no spell modifies cast speed by a percentage — so every unit on this
    // realm genuinely has 0% spell haste, and that is what the real `ClassicAPI.dll` has to
    // report too, there being nothing in the client for it to read. Returning it is strictly
    // better than the absence this used to be: pfUI's player module calls it unguarded
    // (`modules/player.lua:87`) whenever its haste readout is switched on, so a nil global raised
    // once per 0.25s tick and took the whole "+N SP" line down with it.
    //
    // Listed in ClassicAPI's own surface (`docs/classic-api-functions.md`), which is why this is
    // built rather than declined on 1.12 grounds — the realm ships that DLL, and an addon written
    // against it is entitled to the function existing.
    g.set(
        "UnitSpellHaste",
        lua.create_function(|lua, token: Option<String>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            // Gated on the unit resolving at all, so an unknown token answers nil as every other
            // unit verb here does rather than claiming 0% for a unit that is not there.
            let Some(token) = token else { return Ok(None) };
            Ok(model.unit(&token).map(|_| 0.0f64))
        })?,
    )?;

    // UnitClassBase(unit) → the uppercase class token ("WARRIOR"), i.e. the second value stock
    // `UnitClass` already returns. Players only: a creature has no class row, and answering one
    // would make `UnitClassBase(unit)` a truthy class for every mob.
    g.set(
        "UnitClassBase",
        lua.create_function(|lua, token: Option<String>| {
            Ok(with_unit(lua, &token, |u| u.class_file.clone()).flatten())
        })?,
    )?;

    // UnitRaceBase(unit) → the race file token ("NightElf"), stock `UnitRace`'s second value.
    g.set(
        "UnitRaceBase",
        lua.create_function(|lua, token: Option<String>| {
            Ok(with_unit(lua, &token, |u| u.race_file.clone()).flatten())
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

    // UnitIsMinion(unit): a unit owned by someone — `UNIT_FIELD_SUMMONEDBY`/charmer/creator,
    // which `UnitState::owner` already resolves for the `"<token>owner"` grammar.
    g.set(
        "UnitIsMinion",
        lua.create_function(|lua, token: Option<String>| {
            Ok(flag(
                with_unit(lua, &token, |u| u.owner != 0).unwrap_or(false),
            ))
        })?,
    )?;

    // UnitIsFeignDeath(unit): `UNIT_DYNAMIC_FLAGS` bit 0x20, the hunter feign. Players only in
    // practice, but the flag is read raw rather than gated, as the reference's own tests are.
    g.set(
        "UnitIsFeignDeath",
        lua.create_function(|lua, token: Option<String>| {
            Ok(flag(
                with_unit(lua, &token, |u| u.dynamic_flags & 0x20 != 0).unwrap_or(false),
            ))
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
    // nil for a unit with no cached creature template, and for a player (who has no creature type
    // at all) — the same absence stock `UnitCreatureType` reports as nil.
    g.set(
        "UnitCreatureTypeID",
        lua.create_function(|lua, token: Option<String>| {
            Ok(with_unit(lua, &token, |u| u.creature_type_id).flatten())
        })?,
    )?;

    // UnitPower(unit[, powerType]) / UnitPowerMax(unit[, powerType]) → the later-client getters
    // stock 1.12 spells `UnitMana`/`UnitManaMax`. With no `powerType` they answer the unit's
    // *active* slot, exactly as the stock pair does. The optional second argument is the whole
    // reason the verb exists: it reads a slot the unit is not currently on, which is how pfUI draws
    // a shapeshifted druid's mana (`api/unitframes.lua:1601`'s own comment says so) while the
    // active slot is energy or rage.
    //
    // An out-of-range `powerType` answers 0, not nil: upstream's return is a number, and pfUI's
    // `UnitPower(unitstr, powerType) or 0` shows a caller treating it as one.
    g.set(
        "UnitPower",
        lua.create_function(|lua, (token, power_type): (Option<String>, Option<i64>)| {
            Ok(with_unit(lua, &token, |u| slot(power_type, u.power, &u.powers)).unwrap_or(0))
        })?,
    )?;
    g.set(
        "UnitPowerMax",
        lua.create_function(|lua, (token, power_type): (Option<String>, Option<i64>)| {
            Ok(with_unit(lua, &token, |u| {
                slot(power_type, u.max_power, &u.max_powers)
            })
            .unwrap_or(0))
        })?,
    )?;

    Ok(())
}

/// Pick the power slot a `UnitPower`-family call asked for: the active value when the argument is
/// absent, otherwise the indexed slot. A negative or past-the-end index reads 0 rather than
/// panicking or wrapping — `Enum.PowerType.None` is -1 and `HealthCost` is -2, so a caller really
/// can pass one.
fn slot(power_type: Option<i64>, active: u32, slots: &[u32; 5]) -> u32 {
    match power_type {
        None => active,
        Some(i) => usize::try_from(i)
            .ok()
            .and_then(|i| slots.get(i))
            .copied()
            .unwrap_or(0),
    }
}

#[cfg(test)]
mod tests {
    use crate::script::{UiScript, UnitState};

    #[test]
    fn class_and_race_base_answer_the_token_halves() {
        let mut s = UiScript::new().unwrap();
        s.set_unit(
            "target",
            Some(UnitState {
                exists: true,
                class: Some("Warrior".into()),
                class_file: Some("WARRIOR".into()),
                race: Some("Night Elf".into()),
                race_file: Some("NightElf".into()),
                ..Default::default()
            }),
        );
        assert_eq!(
            s.eval::<String>(r#"return UnitClassBase("target")"#)
                .unwrap(),
            "WARRIOR",
            "the uppercase token, not the localized name"
        );
        assert_eq!(
            s.eval::<String>(r#"return UnitRaceBase("target")"#)
                .unwrap(),
            "NightElf"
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
            s.eval::<Option<String>>(r#"return UnitClassBase("npc")"#)
                .unwrap(),
            None
        );
    }

    #[test]
    fn minion_and_feign_read_their_own_fields_as_one_or_nil() {
        let mut s = UiScript::new().unwrap();
        s.set_unit(
            "pet",
            Some(UnitState {
                exists: true,
                owner: 42,
                dynamic_flags: 0x20,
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
        assert_eq!(s.eval::<i64>(r#"return UnitIsMinion("pet")"#).unwrap(), 1);
        assert_eq!(
            s.eval::<i64>(r#"return UnitIsFeignDeath("pet")"#).unwrap(),
            1
        );
        assert_eq!(
            s.eval::<Option<i64>>(r#"return UnitIsMinion("target")"#)
                .unwrap(),
            None,
            "nil, not 0 — the 1.12 predicate shape"
        );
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
    /// a hypothetical. It must answer the number 0 — upstream's return is a number, and pfUI's own
    /// `UnitPower(unitstr, powerType) or 0` shows a caller assuming one.
    #[test]
    fn an_out_of_range_power_type_is_zero_not_nil_or_a_panic() {
        let mut s = UiScript::new().unwrap();
        s.set_unit("player", Some(shapeshifted_druid()));
        for bad in ["-1", "-2", "5", "99"] {
            assert_eq!(
                s.eval::<i64>(&format!(r#"return UnitPower("player", {bad})"#))
                    .unwrap(),
                0,
                "UnitPower(player, {bad})"
            );
        }
        // A token naming nothing is 0 too, for the same reason.
        assert_eq!(
            s.eval::<i64>(r#"return UnitPower("nobody", 0)"#).unwrap(),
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

    /// A unit with no cached creature template — and a player, who has no creature type at all —
    /// answers nil, the same absence stock `UnitCreatureType` reports.
    #[test]
    fn a_unit_with_no_creature_template_answers_nil_rather_than_zero() {
        let mut s = UiScript::new().unwrap();
        s.set_unit(
            "player",
            Some(UnitState {
                exists: true,
                is_player: true,
                ..Default::default()
            }),
        );
        assert_eq!(
            s.eval::<Option<i64>>(r#"return UnitCreatureTypeID("player")"#)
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

    /// A token naming nobody answers nil, as every other unit verb in this module does, rather
    /// than claiming 0% for a unit that is not there.
    #[test]
    fn spell_haste_is_nil_for_a_unit_that_does_not_resolve() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<Option<f64>>(r#"return UnitSpellHaste("nobody")"#)
                .unwrap(),
            None
        );
        assert_eq!(
            s.eval::<Option<f64>>("return UnitSpellHaste()").unwrap(),
            None
        );
    }
}
