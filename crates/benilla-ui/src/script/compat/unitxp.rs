//! UnitXP_SP3 (open source, e.g. <https://github.com/MarcelineVQ/UnitXP_SP3> — that repo's own
//! `README.md` is the command reference used here) compatibility: a single `UnitXP(command, ...)`
//! dispatcher. UnitXP_SP3 has no documented detection global; defining `UnitXP` at all is the
//! detection an addon's `if UnitXP then` probes for.
//!
//! Only `distanceBetween` is backed so far. `inSight` needs a real line-of-sight raycast this
//! client has no binding-layer access to yet; the `target` family (`nearestEnemy`, the mark-cycle
//! and distance-cycle targeting, `worldBoss`, `rangeCone`), `modernNameplateDistance` and `notify`
//! are unbuilt — each is its own small feature, not a one-line extension, tracked in
//! `docs/ADDON_COMPAT.md`.

use mlua::{Lua, Value, Variadic};

use crate::script::Model;

fn as_str(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => s.to_str().ok().map(|s| s.to_string()),
        _ => None,
    }
}

/// The squared distance `inspect.rs`'s per-token reach map already carries (`UnitReach::dist_sq`,
/// player-anchored, pushed every frame for whichever tokens currently resolve to a live unit).
fn player_anchored_dist_sq(lua: &Lua, token: &str) -> Option<f64> {
    let model = lua.app_data_ref::<Model>().expect("model app_data");
    let lower = token.to_ascii_lowercase();
    model.unit_reach.get(&lower).map(|r| r.dist_sq)
}

/// Euclidean distance between two world points.
fn dist(a: (f32, f32, f32), b: (f32, f32, f32)) -> f64 {
    let (dx, dy, dz) = (
        f64::from(a.0 - b.0),
        f64::from(a.1 - b.1),
        f64::from(a.2 - b.2),
    );
    (dx * dx + dy * dy + dz * dz).sqrt()
}

/// `UnitXP("distanceBetween", unit1, unit2)`: the README's generic two-unit shape. One side
/// `"player"` (case-insensitive) reuses `inspect.rs`'s already-pushed, player-anchored
/// `UnitReach::dist_sq` directly; otherwise both sides need `UnitState::position`
/// (`docs/ADDON_COMPAT.md`'s note on which tokens that's fed for — player/target/targettarget/
/// npc/mouseover so far, not party/raid/pet), nil if either is missing it.
fn distance_between(lua: &Lua, args: &[Value]) -> Option<f64> {
    let unit1 = args.first().and_then(as_str)?;
    let unit2 = args.get(1).and_then(as_str)?;
    if unit1.eq_ignore_ascii_case("player") {
        return player_anchored_dist_sq(lua, &unit2).map(f64::sqrt);
    }
    if unit2.eq_ignore_ascii_case("player") {
        return player_anchored_dist_sq(lua, &unit1).map(f64::sqrt);
    }
    let model = lua.app_data_ref::<Model>().expect("model app_data");
    let a = model.unit(&unit1).and_then(|u| u.position)?;
    let b = model.unit(&unit2).and_then(|u| u.position)?;
    Some(dist(a, b))
}

/// `UnitXP("target", <sub>)`: queue a selection ask for the app's own `SelectionRequest` drain
/// (`crates/benilla-app/src/target/click.rs`), the same queue `TargetUnit`/`TargetLastEnemy` use,
/// so a UnitXP target and a stock one commit through one path in call order. Answers `1` for a
/// sub-command that queued and nil for one not built, which is what the README's "returns TRUE if
/// successful" can honestly mean from here: whether the scan found anything is only known a frame
/// later, app-side.
///
/// Not built (`docs/ADDON_COMPAT.md`): `nextEnemyConsideringDistance`/`previousEnemyConsideringDistance`
/// and `nextEnemyInCycle`/`previousEnemyInCycle` (the 41-yd distance-banded cycles — the existing
/// tab-target history is keyed to its own two sides, and threading a third cycle through it is its
/// own piece of work), `worldBoss` (no classification data reaches here) and `rangeCone` (it tunes
/// the scan's own cone constant, which is not a Lua-settable knob today).
fn target_command(lua: &Lua, sub: Option<&str>) -> Value {
    use crate::script::SelectionRequest as R;
    let request = match sub {
        Some("nearestEnemy") => R::NearestEnemy,
        Some("nextMarkedEnemyInCycle") => R::MarkCycle { forward: true },
        Some("previousMarkedEnemyInCycle") => R::MarkCycle { forward: false },
        _ => return Value::Nil,
    };
    lua.app_data_mut::<Model>()
        .expect("model app_data")
        .selection_requests
        .push(request);
    Value::Integer(1)
}

/// The stock `UnitXP(unit)` (`script/unit/bindings.rs`'s former registration, folded in here): a
/// single-argument call the mod's command dispatcher doesn't recognise falls through to, exactly
/// as a detour over the original address would on a real install. `PLAYER_XP` is a private field,
/// so only `"player"`, compared whole and case-sensitively as the reference does, has a value;
/// any other token answers 0.
fn stock_unit_xp(lua: &Lua, token: &str) -> i64 {
    if token == "player" {
        i64::from(
            lua.app_data_ref::<Model>()
                .expect("model app_data")
                .player_xp,
        )
    } else {
        0
    }
}

/// VanillaUtils's inferred `vanilla1121_*` family (`docs/ADDON_COMPAT.md`: PE-export-table names,
/// unconfirmed as Lua-callable, unconfirmed exact command strings — this dispatch key is a
/// reasonable guess, not a confirmed one), the three that map onto `UnitState` fields this client
/// already fills for every token `distanceBetween` reaches: `inCombat` → `in_combat`, `getReaction`
/// → `reaction` (1..=7, 0 unresolved, `UnitReaction`'s own scale), `getUnitPosition` → `position`
/// (x, y, z, three values — not a single one). A missing/unresolved token answers nil (`inCombat`,
/// `getUnitPosition`) or 0 (`getReaction`, matching `UnitReaction`'s own unresolved answer).
fn vanilla1121(lua: &Lua, command: &str, args: &[Value]) -> Option<Value> {
    let token = args.first().and_then(as_str)?;
    let model = lua.app_data_ref::<Model>().expect("model app_data");
    let unit = model.unit(&token);
    match command {
        "inCombat" => Some(
            unit.map(|u| Value::Boolean(u.in_combat))
                .unwrap_or(Value::Nil),
        ),
        "getReaction" => Some(Value::Integer(i64::from(unit.map_or(0, |u| u.reaction)))),
        _ => None,
    }
}

pub(in crate::script) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.globals().set(
        "UnitXP",
        lua.create_function(|lua, args: Variadic<Value>| {
            let Some(command) = args.first().and_then(as_str) else {
                return Ok(Value::Integer(0));
            };
            if command == "getUnitPosition" {
                let position = args.get(1).and_then(as_str).and_then(|t| {
                    let model = lua.app_data_ref::<Model>().expect("model app_data");
                    model.unit(&t).and_then(|u| u.position)
                });
                return Ok(match position {
                    Some((x, y, z)) => {
                        Value::Table(lua.create_table_from([(1i64, x), (2, y), (3, z)])?)
                    }
                    None => Value::Nil,
                });
            }
            Ok(match command.as_str() {
                "distanceBetween" => {
                    distance_between(lua, &args[1..]).map_or(Value::Nil, Value::Number)
                }
                // `"target"` is ambiguous: stock 1.12's `UnitXP("target")` is the target unit's
                // XP, while UnitXP_SP3's is `UnitXP("target", <sub>)`. Disambiguated on the second
                // argument, so the stock one-argument getter keeps answering — the same way the
                // mod's own detour falls through to the original.
                "target" if args.len() >= 2 => {
                    target_command(lua, args.get(1).and_then(as_str).as_deref())
                }
                // `modernNameplateDistance(<bool>)`: the mod's nameplate occlusion. Its name says
                // distance, but its own checkbox is labelled "Proper Nameplates Occlusion"
                // (`UnitXP_SP3_Addon.xml:151`) and three sibling options are gated on it, so the
                // behaviour the name buys is line-of-sight culling, not reach — benilla's reach is
                // `NameplateRange`/`NP_NameplateDistance`, which already have their own rows.
                //
                // Stored as the `NameplateOcclusion` CVar rather than as its own state so it
                // persists, shows up in `/console`, and reaches the engine through the one
                // `CvarChanged` path every other nameplate knob uses (`vplates.rs`'s `on_cvar`).
                //
                // **Returns `true`, and that matters**: the addon tests `local test, result =
                // pcall(UnitXP, ...)` and warns "UnitXP_SP3.dll failed to execute" on a falsy
                // result (`UnitXP_SP3_Addon.lua:108-113`). The fall-through below answers an
                // integer, and 0 is truthy in Lua, so an unimplemented command here looked like a
                // working one — the toggle reported success and changed nothing.
                "modernNameplateDistance" => {
                    // The addon passes a real boolean; a number is accepted too, since the
                    // console and a hand-written macro both spell it that way.
                    let on = match args.get(1) {
                        Some(Value::Boolean(b)) => *b,
                        Some(Value::Integer(i)) => *i != 0,
                        Some(Value::Number(n)) => *n != 0.0,
                        Some(Value::String(t)) => {
                            !matches!(t.to_str().as_deref(), Ok("0") | Ok("") | Ok("false"))
                        }
                        _ => false,
                    };
                    let mut model = lua.app_data_mut::<Model>().expect("model app_data");
                    super::super::cvars::set_from_engine(
                        &mut model,
                        "NameplateOcclusion",
                        if on { "1".into() } else { "0".into() },
                    );
                    Value::Boolean(true)
                }
                _ => vanilla1121(lua, &command, &args[1..])
                    .unwrap_or_else(|| Value::Integer(stock_unit_xp(lua, &command))),
            })
        })?,
    )
}

#[cfg(test)]
mod tests {
    use crate::script::{UiScript, UnitReach};

    /// The occlusion toggle, as `UnitXP_SP3_Addon.lua:107-115` drives it. The **truthy return** is
    /// half the contract: that function warns "UnitXP_SP3.dll failed to execute" whenever the
    /// result is falsy, and the dispatcher's fall-through answers the integer 0 — truthy in Lua —
    /// so an unimplemented command is indistinguishable from a working one at the call site. This
    /// pins the return as well as the stored value.
    #[test]
    fn the_nameplate_occlusion_toggle_stores_the_cvar_and_reports_success() {
        let s = UiScript::new().unwrap();
        s.register_cvars([("NameplateOcclusion", "1")]);

        assert!(
            s.eval::<bool>(r#"return UnitXP("modernNameplateDistance", false)"#)
                .unwrap(),
            "the addon warns on a falsy result, whatever the command actually did"
        );
        assert_eq!(
            s.eval::<String>(r#"return GetCVar("NameplateOcclusion")"#)
                .unwrap(),
            "0"
        );

        assert!(s
            .eval::<bool>(r#"return UnitXP("modernNameplateDistance", true)"#)
            .unwrap());
        assert_eq!(
            s.eval::<String>(r#"return GetCVar("NameplateOcclusion")"#)
                .unwrap(),
            "1"
        );

        // A number or numeric string, which the console and a hand-written macro both produce.
        for (arg, want) in [("0", "0"), ("1", "1"), ("\"0\"", "0"), ("\"1\"", "1")] {
            s.run(&format!(r#"UnitXP("modernNameplateDistance", {arg})"#))
                .unwrap();
            assert_eq!(
                s.eval::<String>(r#"return GetCVar("NameplateOcclusion")"#)
                    .unwrap(),
                want,
                "argument {arg}"
            );
        }
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }

    use std::collections::HashMap;

    #[test]
    fn distance_between_is_backed_player_anchored() {
        let mut s = UiScript::new().unwrap();
        s.set_unit_reach(HashMap::from([(
            "target".to_string(),
            UnitReach {
                dist_sq: 25.0,
                inspectable: false,
            },
        )]));

        assert_eq!(
            s.eval::<f64>(r#"return UnitXP("distanceBetween", "player", "target")"#)
                .unwrap(),
            5.0,
            "player-anchored distance, either argument order"
        );
        assert_eq!(
            s.eval::<f64>(r#"return UnitXP("distanceBetween", "target", "player")"#)
                .unwrap(),
            5.0
        );
        assert_eq!(
            s.eval::<Option<f64>>(r#"return UnitXP("distanceBetween", "target", "pet")"#)
                .unwrap(),
            None,
            "neither side is \"player\", and neither has a position pushed"
        );
        assert_eq!(
            s.eval::<i64>(r#"return UnitXP("unknownCommand")"#).unwrap(),
            0,
            "an unrecognised command falls through to the stock UnitXP(unit) getter, 0 for any \
             non-\"player\" token"
        );
    }

    #[test]
    fn distance_between_falls_back_to_position_for_two_non_player_units() {
        use crate::script::UnitState;

        let mut s = UiScript::new().unwrap();
        s.set_unit(
            "target",
            Some(UnitState {
                exists: true,
                position: Some((0.0, 0.0, 0.0)),
                ..Default::default()
            }),
        );
        s.set_unit(
            "pet",
            Some(UnitState {
                exists: true,
                position: Some((3.0, 4.0, 0.0)),
                ..Default::default()
            }),
        );
        assert_eq!(
            s.eval::<f64>(r#"return UnitXP("distanceBetween", "target", "pet")"#)
                .unwrap(),
            5.0
        );
    }

    #[test]
    fn vanilla1121_in_combat_get_reaction_and_get_unit_position() {
        use crate::script::UnitState;

        let mut s = UiScript::new().unwrap();
        s.set_unit(
            "target",
            Some(UnitState {
                exists: true,
                in_combat: true,
                reaction: 4,
                position: Some((1.0, 2.0, 3.0)),
                ..Default::default()
            }),
        );

        assert!(s
            .eval::<bool>(r#"return UnitXP("inCombat", "target")"#)
            .unwrap());
        assert_eq!(
            s.eval::<Option<bool>>(r#"return UnitXP("inCombat", "pet")"#)
                .unwrap(),
            None,
            "no snapshot at all for \"pet\""
        );
        assert_eq!(
            s.eval::<i64>(r#"return UnitXP("getReaction", "target")"#)
                .unwrap(),
            4
        );
        assert_eq!(
            s.eval::<i64>(r#"return UnitXP("getReaction", "pet")"#)
                .unwrap(),
            0
        );
        assert_eq!(
            s.eval::<(f64, f64, f64)>(r#"return unpack(UnitXP("getUnitPosition", "target"))"#)
                .unwrap(),
            (1.0, 2.0, 3.0)
        );
        assert_eq!(
            s.eval::<Option<f64>>(r#"return UnitXP("getUnitPosition", "pet")"#)
                .unwrap(),
            None
        );
    }

    /// The `target` sub-commands queue onto the same selection queue the stock verbs use, and the
    /// one-argument `UnitXP("target")` still answers the stock XP getter rather than being eaten
    /// as a command — the ambiguity this dispatcher has to resolve on arity.
    #[test]
    fn target_subcommands_queue_a_selection_without_shadowing_the_stock_getter() {
        use crate::script::SelectionRequest as R;

        let mut s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<i64>(r#"return UnitXP("target", "nearestEnemy")"#)
                .unwrap(),
            1,
            "a queued sub-command answers 1"
        );
        s.run(r#"UnitXP("target", "nextMarkedEnemyInCycle")"#)
            .unwrap();
        s.run(r#"UnitXP("target", "previousMarkedEnemyInCycle")"#)
            .unwrap();
        assert_eq!(
            s.eval::<Option<i64>>(r#"return UnitXP("target", "notASubCommand")"#)
                .unwrap(),
            None,
            "an unbuilt sub-command is nil, not a queued no-op"
        );

        assert_eq!(
            s.take_selection_requests(),
            vec![
                R::NearestEnemy,
                R::MarkCycle { forward: true },
                R::MarkCycle { forward: false },
            ],
            "queued in call order, and the unbuilt one queued nothing"
        );

        // The stock one-argument getter: `UnitXP("target")` is the target's XP, 0 for a
        // non-`"player"` token, NOT the `target` command with a missing sub-command.
        assert_eq!(s.eval::<i64>(r#"return UnitXP("target")"#).unwrap(), 0);
        s.set_player_xp(4200, 6000);
        assert_eq!(s.eval::<i64>(r#"return UnitXP("player")"#).unwrap(), 4200);
        assert!(
            s.take_selection_requests().is_empty(),
            "neither one-argument read queued a selection"
        );
    }

    #[test]
    fn unitxp_itself_is_defined_which_is_the_only_documented_detection() {
        let s = UiScript::new().unwrap();
        assert_eq!(s.eval::<String>("return type(UnitXP)").unwrap(), "function");
    }
}
