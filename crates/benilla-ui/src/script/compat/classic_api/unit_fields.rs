//! ClassicAPI's `Unit` globals that answer from a raw descriptor column, the creature template,
//! or the unit's place in the world — the readers `unit_extra.rs`'s resolved snapshot fields do
//! not cover.
//!
//! Three sources, and each function names its own:
//!
//! * [`UnitState::fields`], the descriptor block under nampower's column names, for the stand
//!   state, the possessed bit, the owner and the summoning spell;
//! * [`UnitState::creature_id`] and [`UnitState::creature_family_id`], off the creature template
//!   the name cache holds;
//! * [`UnitReach`], the per-token distance, sight line, facing and speeds the app measures each
//!   frame against the player.
//!
//! **`UnitPosition` is not here.** SuperWoW publishes that global as `x, y, z` and ClassicAPI as
//! `posY, posX, posZ, instanceID`; `compat/superwow.rs` owns the name, and the addons on this
//! realm that call it were written against that shape.

use mlua::Lua;

use crate::script::unit::{check_unit_token, guid_token, token_guid};
use crate::script::{Model, RecValue, UnitReach, UnitState};

/// One integer descriptor column, `None` when the snapshot carries no such column.
pub(super) fn int_field(u: &UnitState, name: &str) -> Option<i64> {
    u.fields.iter().find_map(|(n, v)| match v {
        RecValue::Int(i) if *n == name => Some(*i),
        _ => None,
    })
}

/// One float descriptor column.
pub(super) fn num_field(u: &UnitState, name: &str) -> Option<f64> {
    u.fields.iter().find_map(|(n, v)| match v {
        RecValue::Num(f) if *n == name => Some(*f),
        RecValue::Int(i) if *n == name => Some(*i as f64),
        _ => None,
    })
}

/// One GUID descriptor column, `None` when absent or zero.
fn guid_field(u: &UnitState, name: &str) -> Option<u64> {
    u.fields
        .iter()
        .find_map(|(n, v)| match v {
            RecValue::Str(s) if *n == name => token_guid(s),
            _ => None,
        })
        .filter(|g| *g != 0)
}

/// A player's GUID: non-zero with an empty high word, the one object family that has none.
fn is_player_guid(guid: u64) -> bool {
    guid != 0 && guid >> 48 == 0
}

/// Who owns this unit: the charmer first, then the creator, then whichever of the three owner
/// columns the snapshot resolved for its `"<token>owner"` grammar. 0 for an unowned unit.
fn owner_guid(u: &UnitState) -> u64 {
    guid_field(u, "charmedBy")
        .or_else(|| guid_field(u, "createdBy"))
        .unwrap_or(u.owner)
}

/// Read a unit token's snapshot, `None` for a token naming nothing live.
fn with_unit<T>(lua: &Lua, token: &Option<String>, f: impl FnOnce(&UnitState) -> T) -> Option<T> {
    let model = lua.app_data_ref::<Model>().expect("model app_data");
    token.as_deref().and_then(|t| model.unit(t)).map(f)
}

/// The reach measured for `token`: its own entry, or — for a GUID or any other spelling the app
/// does not measure under — the entry of whichever measured token names the same unit.
fn reach_of(model: &Model, token: &str) -> Option<UnitReach> {
    if let Some(r) = model.unit_reach.get(&token.to_ascii_lowercase()) {
        return Some(*r);
    }
    let guid = model.unit(token).map(|u| u.guid).filter(|g| *g != 0)?;
    model
        .unit_reach
        .iter()
        .find(|(t, _)| model.unit(t).is_some_and(|u| u.guid == guid))
        .map(|(_, r)| *r)
}

/// The squared distance from the player to `token`'s unit, `None` when either has no known place.
/// A measured token answers from its reach; anything else from the two snapshots' positions.
fn dist_sq(model: &Model, token: &str) -> Option<f64> {
    if let Some(r) = reach_of(model, token) {
        return Some(r.dist_sq);
    }
    let a = model.unit("player").and_then(|u| u.position)?;
    let b = model.unit(token).and_then(|u| u.position)?;
    let (dx, dy, dz) = (
        f64::from(a.0) - f64::from(b.0),
        f64::from(a.1) - f64::from(b.1),
        f64::from(a.2) - f64::from(b.2),
    );
    Some(dx * dx + dy * dy + dz * dz)
}

/// The reach of a 40-yard heal, before the two bounding radii are added.
const HEAL_RANGE: f64 = 40.0;

/// The token of the unit called `name`, for `UnitTokenFromName`: a group member first (party,
/// then raid, in roster order), else the nearest of the other units a token names. `name` matches
/// the start of a unit's name in any case, or the whole of it with `exact`.
///
/// The search covers the units this model holds a snapshot of, which is every token the app
/// feeds and not every object loaded around the player.
fn token_from_name(model: &Model, name: &str, exact: bool) -> Option<String> {
    let wanted = name.to_lowercase();
    if wanted.is_empty() {
        return None;
    }
    let named = |u: &UnitState| {
        u.exists
            && u.name.as_deref().is_some_and(|n| {
                let n = n.to_lowercase();
                if exact {
                    n == wanted
                } else {
                    n.starts_with(&wanted)
                }
            })
    };
    let group = (1..=4)
        .map(|i| format!("party{i}"))
        .chain((1..=40).map(|i| format!("raid{i}")));
    for token in group {
        if model.units_by_lower.get(&token).is_some_and(named) {
            return Some(token);
        }
    }
    model
        .units_by_lower
        .iter()
        .filter(|(_, u)| named(u))
        .map(|(token, _)| (dist_sq(model, token).unwrap_or(f64::INFINITY), token))
        // Nearest first; the token spelling breaks a tie so the answer does not follow map order.
        .min_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(b.1)))
        .map(|(_, token)| token.clone())
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();

    // UnitStandState(unit) → the low byte of `UNIT_FIELD_BYTES_1`: 0 standing, 1 sitting, 3
    // sleeping, 7 dead, 8 kneeling, the chair states between. 0 for a unit that does not resolve.
    g.set(
        "UnitStandState",
        lua.create_function(|lua, token: Option<String>| {
            Ok(with_unit(lua, &token, |u| int_field(u, "bytes1").unwrap_or(0) & 0xFF).unwrap_or(0))
        })?,
    )?;

    // UnitIsPossessed(unit): `UNIT_FIELD_FLAGS` bit 24, set by Mind Control and its kin. Narrower
    // than `UnitIsCharmed`, which any charm satisfies.
    g.set(
        "UnitIsPossessed",
        lua.create_function(|lua, token: Option<String>| {
            Ok(with_unit(lua, &token, |u| u.flags & 0x0100_0000 != 0).unwrap_or(false))
        })?,
    )?;

    // UnitIsMinion(unit): a pet, guardian, totem or charmed creature of a player. Owner-based,
    // because a summoned guardian carries an owner without the player-controlled flag; the flag
    // is the fallback for a snapshot whose owner column has not arrived.
    g.set(
        "UnitIsMinion",
        lua.create_function(|lua, token: Option<String>| {
            Ok(with_unit(lua, &token, |u| {
                !u.is_player && (is_player_guid(owner_guid(u)) || u.player_controlled)
            })
            .unwrap_or(false))
        })?,
    )?;

    // UnitIsPet(unit): the controllable subset of `UnitIsMinion` — a player's creature that has a
    // pet family. A guardian or a totem has an owner and no family; a wild beast has a family and
    // no owner.
    g.set(
        "UnitIsPet",
        lua.create_function(|lua, token: Option<String>| {
            Ok(with_unit(lua, &token, |u| {
                !u.is_player
                    && is_player_guid(owner_guid(u))
                    && u.creature_family_id.is_some_and(|f| f != 0)
            })
            .unwrap_or(false))
        })?,
    )?;

    // UnitIsOtherPlayersPet(unit): a minion whose owner is a player other than this one.
    g.set(
        "UnitIsOtherPlayersPet",
        lua.create_function(|lua, token: Option<String>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let me = model.unit("player").map_or(0, |u| u.guid);
            Ok(token
                .as_deref()
                .and_then(|t| model.unit(t))
                .is_some_and(|u| {
                    let owner = owner_guid(u);
                    !u.is_player && is_player_guid(owner) && owner != me
                }))
        })?,
    )?;

    // UnitOwnerGUID(unit) → the owner's GUID string, nil for an unowned unit.
    g.set(
        "UnitOwnerGUID",
        lua.create_function(|lua, token: Option<String>| {
            Ok(with_unit(lua, &token, owner_guid)
                .filter(|g| *g != 0)
                .map(guid_token))
        })?,
    )?;

    // UnitCreatedBySpell(unit) → `UNIT_CREATED_BY_SPELL`, the spell that summoned a pet, guardian
    // or totem; nil for a unit no spell made.
    g.set(
        "UnitCreatedBySpell",
        lua.create_function(|lua, token: Option<String>| {
            Ok(with_unit(lua, &token, |u| int_field(u, "createdBySpell"))
                .flatten()
                .filter(|id| *id != 0))
        })?,
    )?;

    // UnitHealthMissing(unit) → max health less health, floored at 0. The same two numbers
    // `UnitHealthMax`/`UnitHealth` answer, percentages included.
    g.set(
        "UnitHealthMissing",
        lua.create_function(|lua, token: Option<String>| {
            Ok(with_unit(lua, &token, |u| u.max_health.saturating_sub(u.health)).unwrap_or(0))
        })?,
    )?;

    // UnitCreatureID(unit) → the creature template entry, nil for a player and for a token with
    // no unit behind it. A string that is no unit token at all raises, as the stock unit verbs do.
    g.set(
        "UnitCreatureID",
        lua.create_function(|lua, token: Option<String>| {
            check_unit_token(&token)?;
            Ok(with_unit(lua, &token, |u| u.creature_id.filter(|_| !u.is_player)).flatten())
        })?,
    )?;

    // UnitCreatureFamilyID(unit) → the `CreatureFamily.dbc` row, nil for a unit with no family:
    // the number stock `UnitCreatureFamily` turns into a localized word.
    g.set(
        "UnitCreatureFamilyID",
        lua.create_function(|lua, token: Option<String>| {
            Ok(with_unit(lua, &token, |u| u.creature_family_id)
                .flatten()
                .filter(|f| *f != 0))
        })?,
    )?;

    // UnitInRange(unit) → inRange, checkedRange: within a 40-yard heal of the player, and whether
    // the distance could be measured at all. The threshold is 40 plus both bounding radii, the
    // spell-range rule, so a large target whose centre is past 40 still reads in range.
    //
    // The player itself is `false, false` by definition: the question is about another unit.
    g.set(
        "UnitInRange",
        lua.create_function(|lua, token: Option<String>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(token) = token.filter(|t| !t.eq_ignore_ascii_case("player")) else {
                return Ok((false, false));
            };
            let Some(d2) = dist_sq(&model, &token) else {
                return Ok((false, false));
            };
            let radius = |t: &str| {
                model
                    .unit(t)
                    .and_then(|u| num_field(u, "boundingRadius"))
                    .unwrap_or(0.0)
            };
            let limit = HEAL_RANGE + radius("player") + radius(&token);
            Ok((d2 <= limit * limit, true))
        })?,
    )?;

    // UnitDistanceSquared(unit) → distanceSquared, checkedPosition: centre to centre, in yards
    // squared. `0, false` when the unit has no known place; the player itself is `0, true`.
    g.set(
        "UnitDistanceSquared",
        lua.create_function(|lua, token: Option<String>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(match token.as_deref().and_then(|t| dist_sq(&model, t)) {
                Some(d2) => (d2, true),
                None => (0.0, false),
            })
        })?,
    )?;

    // UnitInLineOfSight(unit) → true with nothing solid between the player and the unit, false
    // when the world blocks the line, nil when there is no such unit to trace to. The trace is
    // the one UnitXP_SP3's `inSight` reads.
    g.set(
        "UnitInLineOfSight",
        lua.create_function(|lua, token: Option<String>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(token
                .as_deref()
                .and_then(|t| reach_of(&model, t))
                .map(|r| r.in_sight))
        })?,
    )?;

    // UnitFacing(unit) → the unit's heading in radians, 0 at north and counter-clockwise, in
    // `0..2π`; no value for a unit the app is not measuring. The player's is `GetPlayerFacing`'s
    // own number, so the two cannot disagree.
    g.set(
        "UnitFacing",
        lua.create_function(|lua, token: Option<String>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(token) = token else {
                return Ok(mlua::MultiValue::new());
            };
            let facing = if token.eq_ignore_ascii_case("player") {
                model
                    .unit("player")
                    .map(|_| f64::from(model.worldmap.player_facing))
            } else {
                reach_of(&model, &token).map(|r| f64::from(r.facing))
            };
            Ok(match facing {
                Some(f) => mlua::MultiValue::from_iter([mlua::Value::Number(
                    f.rem_euclid(std::f64::consts::TAU),
                )]),
                None => mlua::MultiValue::new(),
            })
        })?,
    )?;

    // UnitTokenFromName(name [, exactMatch]) → a token for the unit of that name, nil for no match
    // or an argument that is no name.
    g.set(
        "UnitTokenFromName",
        lua.create_function(|lua, (name, exact): (mlua::Value, Option<mlua::Value>)| {
            let mlua::Value::String(name) = name else {
                return Ok(None);
            };
            let Ok(name) = name.to_str() else {
                return Ok(None);
            };
            let exact = !matches!(
                exact,
                None | Some(mlua::Value::Nil) | Some(mlua::Value::Boolean(false))
            );
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(token_from_name(&model, &name, exact))
        })?,
    )?;

    // GetUnitSpeed(unit) → currentSpeed, runSpeed, flightSpeed, swimSpeed in yards a second. The
    // third is always 0: nothing flies on 1.12. Four zeros for a unit the app is not measuring.
    g.set(
        "GetUnitSpeed",
        lua.create_function(|lua, token: Option<String>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(r) = token.as_deref().and_then(|t| reach_of(&model, t)) else {
                return Ok((0.0, 0.0, 0.0, 0.0));
            };
            // The player's own speed is the one `self_movement` derives from its move flags; the
            // reach carries a relayed mover's.
            let me = model.unit("player").map_or(0, |u| u.guid);
            let own = token
                .as_deref()
                .and_then(|t| model.unit(t))
                .is_some_and(|u| u.guid == me);
            let current = if own {
                model.self_movement.speed
            } else {
                r.speed
            };
            Ok((
                f64::from(current),
                f64::from(r.run_speed),
                0.0,
                f64::from(r.swim_speed),
            ))
        })?,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use crate::script::{RecValue, UiScript, UnitReach, UnitState};

    const ME: u64 = 0x0000_0000_0000_0777;
    const OTHER: u64 = 0x0000_0000_0000_0888;

    fn reach(dist_sq: f64) -> UnitReach {
        UnitReach {
            dist_sq,
            inspectable: false,
            in_sight: true,
            player_behind_angle: 0.0,
            unit_behind_angle: 0.0,
            facing: 0.0,
            speed: 0.0,
            run_speed: 0.0,
            swim_speed: 0.0,
        }
    }

    fn player() -> UnitState {
        UnitState {
            exists: true,
            is_player: true,
            guid: ME,
            ..Default::default()
        }
    }

    #[test]
    fn stand_state_and_possessed_read_their_descriptor_bits() {
        let mut s = UiScript::new().unwrap();
        s.set_unit(
            "target",
            Some(UnitState {
                exists: true,
                flags: 0x0100_0000,
                // Shapeshift and visibility bytes set above the stand state, which must not leak.
                fields: vec![("bytes1", RecValue::Int(0x0205_0008))],
                ..Default::default()
            }),
        );
        assert_eq!(
            s.eval::<i64>(r#"return UnitStandState("target")"#).unwrap(),
            8
        );
        assert_eq!(
            s.eval::<i64>(r#"return UnitStandState("party3")"#).unwrap(),
            0,
            "an empty slot stands"
        );
        assert!(s
            .eval::<bool>(r#"return UnitIsPossessed("target") == true"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return UnitIsPossessed("party3") == false"#)
            .unwrap());
    }

    /// A hunter's pet, a shaman's totem and a wild boar: the three the owner predicates exist to
    /// tell apart.
    #[test]
    fn the_owner_predicates_tell_a_pet_from_a_guardian_from_a_wild_beast() {
        let mut s = UiScript::new().unwrap();
        s.set_unit("player", Some(player()));
        s.set_unit(
            "pet",
            Some(UnitState {
                exists: true,
                owner: ME,
                player_controlled: true,
                creature_family_id: Some(5),
                fields: vec![
                    ("createdBy", RecValue::Str(format!("0x{ME:016X}"))),
                    ("createdBySpell", RecValue::Int(883)),
                ],
                ..Default::default()
            }),
        );
        // Somebody else's totem: an owner, no family, no player-controlled flag.
        s.set_unit(
            "target",
            Some(UnitState {
                exists: true,
                owner: OTHER,
                fields: vec![("createdBySpell", RecValue::Int(3599))],
                ..Default::default()
            }),
        );
        s.set_unit(
            "mouseover",
            Some(UnitState {
                exists: true,
                creature_family_id: Some(5),
                ..Default::default()
            }),
        );
        let read = |s: &UiScript, f: &str, unit: &str| -> bool {
            s.eval::<bool>(&format!(r#"return {f}("{unit}") == true"#))
                .unwrap()
        };
        assert!(read(&s, "UnitIsMinion", "pet"));
        assert!(read(&s, "UnitIsPet", "pet"));
        assert!(!read(&s, "UnitIsOtherPlayersPet", "pet"));

        assert!(read(&s, "UnitIsMinion", "target"));
        assert!(!read(&s, "UnitIsPet", "target"), "a totem is no pet");
        assert!(read(&s, "UnitIsOtherPlayersPet", "target"));

        for f in ["UnitIsMinion", "UnitIsPet", "UnitIsOtherPlayersPet"] {
            assert!(!read(&s, f, "mouseover"), "{f} of a wild beast");
            assert!(!read(&s, f, "player"), "{f} of a player");
            assert!(
                s.eval::<bool>(&format!(r#"return {f}("nobody") == false"#))
                    .unwrap(),
                "{f} of a bad token is false, not nil and not an error"
            );
        }

        assert_eq!(
            s.eval::<String>(r#"return UnitOwnerGUID("pet")"#).unwrap(),
            "0x0000000000000777"
        );
        assert!(s
            .eval::<bool>(r#"return UnitOwnerGUID("pet") == UnitGUID("player")"#)
            .unwrap());
        assert_eq!(
            s.eval::<Option<String>>(r#"return UnitOwnerGUID("mouseover")"#)
                .unwrap(),
            None
        );
        assert_eq!(
            s.eval::<i64>(r#"return UnitCreatedBySpell("target")"#)
                .unwrap(),
            3599
        );
        assert_eq!(
            s.eval::<Option<i64>>(r#"return UnitCreatedBySpell("mouseover")"#)
                .unwrap(),
            None
        );
    }

    /// The charmer outranks the creator: a mind-controlled pet belongs to whoever holds it.
    #[test]
    fn a_charmed_unit_answers_its_charmer_as_owner() {
        let mut s = UiScript::new().unwrap();
        s.set_unit(
            "target",
            Some(UnitState {
                exists: true,
                fields: vec![
                    ("charmedBy", RecValue::Str(format!("0x{OTHER:016X}"))),
                    ("createdBy", RecValue::Str(format!("0x{ME:016X}"))),
                ],
                ..Default::default()
            }),
        );
        assert_eq!(
            s.eval::<String>(r#"return UnitOwnerGUID("target")"#)
                .unwrap(),
            "0x0000000000000888"
        );
    }

    #[test]
    fn health_missing_is_the_floored_difference() {
        let mut s = UiScript::new().unwrap();
        s.set_unit(
            "target",
            Some(UnitState {
                exists: true,
                health: 85,
                max_health: 100,
                ..Default::default()
            }),
        );
        s.set_unit(
            "mouseover",
            Some(UnitState {
                exists: true,
                health: 120,
                max_health: 100,
                ..Default::default()
            }),
        );
        assert_eq!(
            s.eval::<(i64, i64, i64)>(
                r#"return UnitHealthMissing("target"), UnitHealthMissing("mouseover"),
                          UnitHealthMissing("party2")"#
            )
            .unwrap(),
            (15, 0, 0)
        );
    }

    #[test]
    fn creature_id_and_family_come_off_the_template_and_a_garbage_token_raises() {
        let mut s = UiScript::new().unwrap();
        s.set_unit("player", Some(player()));
        s.set_unit(
            "target",
            Some(UnitState {
                exists: true,
                creature_id: Some(1842),
                creature_family_id: Some(1),
                ..Default::default()
            }),
        );
        assert_eq!(
            s.eval::<(i64, i64)>(
                r#"return UnitCreatureID("target"), UnitCreatureFamilyID("target")"#
            )
            .unwrap(),
            (1842, 1)
        );
        assert!(s
            .eval::<bool>(
                r#"return UnitCreatureID("player") == nil and UnitCreatureID("party1") == nil
                      and UnitCreatureFamilyID("player") == nil"#
            )
            .unwrap());
        assert!(s.run(r#"UnitCreatureID("not a unit")"#).is_err());
    }

    /// 44 yards centre to centre is out of a flat 40, and in once both bounding radii count.
    #[test]
    fn range_adds_both_bounding_radii_and_the_player_is_never_in_range_of_itself() {
        let mut s = UiScript::new().unwrap();
        s.set_unit("player", Some(player()));
        let big = |radius: f64| UnitState {
            exists: true,
            guid: 0xF130_0000_0000_0001,
            fields: vec![("boundingRadius", RecValue::Num(radius))],
            ..Default::default()
        };
        s.set_unit("target", Some(big(0.0)));
        s.set_unit_reach(HashMap::from([
            ("player".to_string(), reach(0.0)),
            ("target".to_string(), reach(44.0 * 44.0)),
        ]));
        assert!(s
            .eval::<bool>(r#"local a, b = UnitInRange("target") return a == false and b == true"#)
            .unwrap());
        s.set_unit("target", Some(big(5.0)));
        assert!(s
            .eval::<bool>(r#"local a, b = UnitInRange("target") return a == true and b == true"#)
            .unwrap());
        // The same unit named by its GUID answers from the same measurement.
        assert!(s
            .eval::<bool>(
                r#"local a, b = UnitInRange("0xF130000000000001") return a == true and b == true"#
            )
            .unwrap());
        for unmeasured in ["player", "party1"] {
            assert!(
                s.eval::<bool>(&format!(
                    r#"local a, b = UnitInRange("{unmeasured}") return a == false and b == false"#
                ))
                .unwrap(),
                "{unmeasured}"
            );
        }

        assert_eq!(
            s.eval::<(f64, bool)>(r#"return UnitDistanceSquared("target")"#)
                .unwrap(),
            (1936.0, true)
        );
        assert_eq!(
            s.eval::<(f64, bool)>(r#"return UnitDistanceSquared("player")"#)
                .unwrap(),
            (0.0, true)
        );
        assert_eq!(
            s.eval::<(f64, bool)>(r#"return UnitDistanceSquared("party1")"#)
                .unwrap(),
            (0.0, false)
        );
    }

    /// A GUID the app measures under no token still has a distance when both snapshots carry a
    /// position.
    #[test]
    fn distance_falls_back_to_the_two_positions() {
        let mut s = UiScript::new().unwrap();
        s.set_unit(
            "player",
            Some(UnitState {
                position: Some((0.0, 0.0, 0.0)),
                ..player()
            }),
        );
        s.set_unit(
            "npc",
            Some(UnitState {
                exists: true,
                position: Some((3.0, 4.0, 0.0)),
                ..Default::default()
            }),
        );
        assert_eq!(
            s.eval::<(f64, bool)>(r#"return UnitDistanceSquared("npc")"#)
                .unwrap(),
            (25.0, true)
        );
    }

    #[test]
    fn line_of_sight_facing_and_speed_read_the_measured_reach() {
        let mut s = UiScript::new().unwrap();
        s.set_unit("player", Some(player()));
        s.set_unit(
            "target",
            Some(UnitState {
                exists: true,
                ..Default::default()
            }),
        );
        s.set_unit_reach(HashMap::from([
            (
                "player".to_string(),
                UnitReach {
                    run_speed: 7.0,
                    swim_speed: 4.722,
                    ..reach(0.0)
                },
            ),
            (
                "target".to_string(),
                UnitReach {
                    in_sight: false,
                    facing: 3.11,
                    run_speed: 8.0,
                    ..reach(100.0)
                },
            ),
        ]));
        assert!(s
            .eval::<bool>(
                r#"return UnitInLineOfSight("target") == false
                      and UnitInLineOfSight("player") == true
                      and UnitInLineOfSight("party1") == nil"#
            )
            .unwrap());
        assert!((s.eval::<f64>(r#"return UnitFacing("target")"#).unwrap() - 3.11).abs() < 1e-5);
        assert_eq!(
            s.eval::<i64>(r##"return select("#", UnitFacing("party1"))"##)
                .unwrap(),
            0,
            "no value at all for a unit that is not there"
        );
        assert!(s
            .eval::<bool>(r#"return UnitFacing("player") == GetPlayerFacing()"#)
            .unwrap());
        s.set_self_movement(crate::script::SelfMovement {
            speed: 7.0,
            ..Default::default()
        });
        let (cur, run, fly, swim) = s
            .eval::<(f64, f64, f64, f64)>(r#"return GetUnitSpeed("player")"#)
            .unwrap();
        assert!((cur - 7.0).abs() < 1e-5 && (run - 7.0).abs() < 1e-5 && fly == 0.0);
        assert!((swim - 4.722).abs() < 1e-5);
        assert_eq!(
            s.eval::<(f64, f64, f64, f64)>(r#"return GetUnitSpeed("party1")"#)
                .unwrap(),
            (0.0, 0.0, 0.0, 0.0)
        );
    }

    /// A group member wins over a nearer stranger, a stranger is found by the start of the name
    /// unless the whole name is asked for, and the nearest of two strangers is the answer.
    #[test]
    fn a_name_resolves_to_a_token_group_first_then_nearest() {
        let mut s = UiScript::new().unwrap();
        let named = |name: &str, guid: u64| UnitState {
            exists: true,
            is_player: true,
            guid,
            name: Some(name.into()),
            ..Default::default()
        };
        s.set_unit("player", Some(named("Loader", ME)));
        s.set_unit("target", Some(named("Feralheart", OTHER)));
        s.set_unit("mouseover", Some(named("Ferris", OTHER + 1)));
        s.set_unit_reach(HashMap::from([
            ("target".to_string(), reach(900.0)),
            ("mouseover".to_string(), reach(100.0)),
        ]));
        {
            let token = |call: &str| -> Option<String> {
                s.eval(&format!("return UnitTokenFromName({call})"))
                    .unwrap()
            };
            assert_eq!(token(r#""fer""#).as_deref(), Some("mouseover"));
            assert_eq!(token(r#""FERAL""#).as_deref(), Some("target"));
            assert_eq!(token(r#""Feral", true"#), None);
            assert_eq!(token(r#""feralheart", true"#).as_deref(), Some("target"));
            assert_eq!(token(r#""Nobody""#), None);
            assert_eq!(token(r#""""#), None);
            assert_eq!(token("5"), None);
            assert_eq!(s.arity("UnitTokenFromName(nil)").unwrap(), 1);
        }
        s.set_unit("party2", Some(named("Fergus", OTHER + 2)));
        assert_eq!(
            s.eval::<String>(r#"return UnitTokenFromName("fer")"#)
                .unwrap(),
            "party2"
        );
    }
}
