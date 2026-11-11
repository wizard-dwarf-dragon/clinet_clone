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

/// `UnitXP("target", <sub>)`, every mode the mod documents, **resolved inside the call**.
///
/// The mod's selection is synchronous, and its readers depend on that: SuperCleveRoidMacros steps
/// a cycle and reads `UnitExists("target")` plus the new target's GUID back on the next line, in a
/// 50-iteration loop that walks the whole cycle inside one Lua frame
/// (`Core.lua:2884-2900`, `Conditionals.lua:9670-9685`). A queued-only selection answers a frame
/// late, so that loop reads the same unit on every pass and breaks out after one — the scan looks
/// like it found a single enemy however many are standing there.
///
/// So the pick is made here, from the pool the app publishes each frame
/// ([`Model::unitxp_scan`]), `"target"` is overridden for the rest of the Lua frame and the
/// selection rides [`SelectionRequest::ByGuid`] — exactly the bargain `TargetByName` already
/// strikes, and the GUID answered and the GUID committed are the same by construction.
///
/// The pool is the TAB scan's own enemy candidates, best first (on-screen tier, then
/// off-centre + distance with the fighting-me bonus), so "nearest" means here what it means for
/// `TargetNearestEnemy`. It is published only once a script has asked, so the **first ever** call
/// in a session finds it empty and answers nil; every later one is served. That is the same
/// first-ask miss `by_name_asked` takes, and these commands are called in loops.
///
/// Answers `true` on a pick and nil otherwise, which is what the README's "returns TRUE if
/// successful" means and what its readers test (`if found and UnitExists("target")`).
fn target_command(lua: &Lua, sub: Option<&str>, arg: Option<&Value>) -> Value {
    let mut model = lua.app_data_mut::<Model>().expect("model app_data");
    // Latched here rather than at install: the app pays for the walk only on a client whose
    // addons actually use the scan.
    model.unitxp_scan_asked = true;
    let Some(sub) = sub else { return Value::Nil };

    // The two tuning sub-commands. `farRange` is the distance-banded cycle's outer band and is
    // honoured below; `rangeCone` narrows the candidate cone, which lives app-side in the scan's
    // own frustum pull and is not a Lua-settable knob here — stored and reported, not wired
    // (`docs/ADDON_COMPAT.md`). `disableInCombatFilter` drops a rule benilla's scan never had.
    match sub {
        "farRange" => {
            if let Some(v) = arg.and_then(num) {
                // The mod's own clamp: 26..=60, default 41.
                model.unitxp_far_range = v.clamp(26.0, 60.0);
            }
            return Value::Boolean(true);
        }
        "rangeCone" => {
            if let Some(v) = arg.and_then(num) {
                model.unitxp_range_cone = v.max(2.0);
            }
            return Value::Boolean(true);
        }
        "disableInCombatFilter" => return Value::Boolean(true),
        _ => {}
    }

    // The mark cycle keeps the app's own queue: its board is `GroupState::raid_targets`, which
    // covers every streamed marked unit rather than only the attackable ones within the scan's
    // 41 yd, and nothing in the corpus reads `"target"` back from it in the same frame.
    if let Some(forward) = match sub {
        "nextMarkedEnemyInCycle" => Some(true),
        "previousMarkedEnemyInCycle" => Some(false),
        _ => None,
    } {
        model
            .selection_requests
            .push(crate::script::SelectionRequest::MarkCycle { forward });
        return Value::Boolean(true);
    }

    let pool = &model.unitxp_scan;
    if pool.is_empty() {
        return Value::Nil;
    }
    let far = model.unitxp_far_range;
    // Distance from the player, for the banded cycle. The pool carries positions; the player's
    // own comes from the token map, as `distanceBetween` reads it.
    let me = model.unit("player").and_then(|u| u.position);
    let distance = |u: &crate::script::UnitState| match (me, u.position) {
        (Some(a), Some(b)) => dist(a, b),
        _ => f64::MAX,
    };

    // Each arm answers an *order* over the pool plus whether it is a cycle; a non-cycle mode
    // simply takes its first entry.
    let (order, cycles): (Vec<usize>, bool) = match sub {
        // The best candidate, which is `TargetNearestEnemy`'s own pick.
        "nearestEnemy" => ((0..pool.len()).collect(), false),
        // Most current health, ties broken by the pool's own order.
        "mostHP" => {
            let mut idx: Vec<usize> = (0..pool.len()).collect();
            idx.sort_by(|&a, &b| pool[b].health.cmp(&pool[a].health).then(a.cmp(&b)));
            (idx, false)
        }
        // Rank 3 is `UnitClassification`'s `"worldboss"`. A cycle, as the mod documents.
        "worldBoss" => (
            (0..pool.len()).filter(|&i| pool[i].rank == 3).collect(),
            true,
        ),
        "nextEnemyInCycle" | "previousEnemyInCycle" => ((0..pool.len()).collect(), true),
        // "prioritizing the 0-8, 8-25 and 25-farRange buckets": band first, then the pool's own
        // order inside the band.
        "nextEnemyConsideringDistance" | "previousEnemyConsideringDistance" => {
            let band = |u: &crate::script::UnitState| {
                let d = distance(u);
                if d <= 8.0 {
                    0
                } else if d <= 25.0 {
                    1
                } else if d <= f64::from(far) {
                    2
                } else {
                    3
                }
            };
            let mut idx: Vec<usize> = (0..pool.len()).filter(|&i| band(&pool[i]) < 3).collect();
            idx.sort_by_key(|&i| (band(&pool[i]), i));
            (idx, true)
        }
        _ => return Value::Nil,
    };
    if order.is_empty() {
        return Value::Nil;
    }
    let back = sub.starts_with("previous");
    let picked = if cycles {
        // Step from the cursor the last step left, not from the selection: inside a same-frame
        // loop the selection is still a frame behind. A cursor whose unit has left the order
        // restarts the cycle, as the mod's does.
        let at = model
            .unitxp_cycle
            .and_then(|g| order.iter().position(|&i| pool[i].guid == g));
        let n = order.len();
        order[match (at, back) {
            (Some(i), false) => (i + 1) % n,
            (Some(i), true) => (i + n - 1) % n,
            (None, false) => 0,
            (None, true) => n - 1,
        }]
    } else {
        order[0]
    };

    let state = pool[picked].clone();
    let guid = state.guid;
    model.unitxp_cycle = Some(guid);
    model.target_override = Some(state);
    model
        .selection_requests
        .push(crate::script::SelectionRequest::ByGuid(guid));
    Value::Boolean(true)
}

/// A number from a Lua value the mod would accept: its own settings come through as numbers, a
/// hand-typed macro as a string.
fn num(v: &Value) -> Option<f32> {
    match v {
        Value::Integer(i) => Some(*i as f32),
        Value::Number(n) => Some(*n as f32),
        Value::String(s) => s.to_str().ok()?.trim().parse().ok(),
        _ => None,
    }
}

/// A player-anchored two-unit predicate: `read` is handed the other unit's [`UnitReach`] record
/// and whether `"player"` was the **first** of the two arguments, which is what tells the two
/// `behind` directions apart.
///
/// `Value::Nil` when neither side is `"player"`, when both are, or when the other side has no
/// record this frame — a unit out of range, or a token naming nothing. Nil rather than `false`:
/// both readers test `== true` and `~= true` separately, so "cannot say" has to be distinguishable
/// from "no", and a fabricated `false` would make `[noinsight]` fire on a unit we simply have no
/// trace for.
fn player_anchored(
    lua: &Lua,
    pair: &[Value],
    read: impl FnOnce(&crate::script::UnitReach, bool) -> bool,
) -> Value {
    let (Some(a), Some(b)) = (pair.first().and_then(as_str), pair.get(1).and_then(as_str)) else {
        return Value::Nil;
    };
    let is_player = |t: &str| t.eq_ignore_ascii_case("player");
    let (other, player_first) = match (is_player(&a), is_player(&b)) {
        (true, false) => (b, true),
        (false, true) => (a, false),
        // Both sides the player, or neither: nothing to measure against.
        _ => return Value::Nil,
    };
    let model = lua.app_data_ref::<Model>().expect("model app_data");
    match model.unit_reach.get(&other.to_ascii_lowercase()) {
        Some(r) => Value::Boolean(read(r, player_first)),
        None => Value::Nil,
    }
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

/// The COFF `TimeDateStamp` of the UnitXP_SP3 build this port is measured against
/// (`UnitXP_SP3.dll`, 2026-08-15), answered by `UnitXP("version", "coffTimeDateStamp")`. Like
/// `GetNampowerVersion`'s number it is a claim about the *surface*, not about benilla: bump it
/// when the commands here are brought up to a newer build.
const UNITXP_BUILD_STAMP: i64 = 1_786_777_259;

/// `UnitXP("version", "additionalInformation")`. Free-form upstream; nothing parses it.
const UNITXP_BUILD_INFO: &str = "benilla native UnitXP_SP3 compatibility (surface of 2026-08-15)";

/// `UnitXP("timer", …)`: the mod's own callback scheduler, on the one timer queue this VM has
/// (`compat/classic_api/timer.rs`, drained by `UiScript::tick`). One queue, one drain, one place
/// for a scheduling bug to live.
///
/// `arm(delayMs, repeatMs, "callbackName")` answers the timer id, and the callback is looked up
/// **by name at fire time** and passed that id, which is the mod's contract — a name re-pointed
/// between the arm and the fire calls the new function, as it would there. `repeatMs` 0 is a
/// one-shot. `disarm(id)` stops one, `size()` counts the live ones.
fn timer_command(lua: &Lua, args: &[Value]) -> mlua::Result<Value> {
    match args.first().and_then(as_str).as_deref() {
        Some("arm") => {
            let delay = args.get(1).and_then(num).unwrap_or(0.0).max(0.0);
            let repeat = args.get(2).and_then(num).unwrap_or(0.0).max(0.0);
            let Some(name) = args.get(3).and_then(as_str) else {
                return Ok(Value::Nil);
            };
            let id = super::classic_api::timer::arm_named(
                lua,
                f64::from(delay) / 1000.0,
                (repeat > 0.0).then(|| f64::from(repeat) / 1000.0),
                &name,
            )?;
            Ok(Value::Integer(id as i64))
        }
        Some("disarm") => {
            let Some(id) = args.get(1).and_then(num) else {
                return Ok(Value::Nil);
            };
            super::classic_api::timer::cancel(lua, id as u64);
            Ok(Value::Boolean(true))
        }
        Some("size") => Ok(Value::Integer(super::classic_api::timer::live_count(lua))),
        _ => Ok(Value::Nil),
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
                // The presence probe, and the one command whose only job is to answer. Two
                // addons in this corpus use it and they read it differently:
                // `SuperCleveRoidMacros/Init.lua:274` keeps only `pcall`'s own `ok`, while
                // AlternativeClassicActionBars' `HasUnitXPSP3` (`Core.lua:1645-1648`) wants
                // `ok and result == true` — so a mod that answers anything else reads as absent
                // there, and ACAB prints "UnitXP_SP3 not found - some features may not work"
                // over a client that has the whole family. `"nop"` is no unit token, so the
                // fall-through could only hand it the stock getter's 0, and that is the wrong
                // answer twice over: wrong value, and truthy in Lua, so it passes the loose
                // reading and fails the strict one. A real install answers the boolean.
                "nop" => Value::Boolean(true),
                "distanceBetween" => {
                    distance_between(lua, &args[1..]).map_or(Value::Nil, Value::Number)
                }
                // `inSight(a, b)` and `behind(a, b)`, both **player-anchored**: one side has to
                // be `"player"`, because what the app feeds is a per-token record measured
                // against the player ([`UnitReach`]) and neither a ray between two mobs nor a
                // mob's arc around another mob is computed anywhere. Every call site in grom's
                // corpus is player-anchored — `SuperCleveRoidMacros/Conditionals.lua` passes
                // `("player", unit)` or `(unit, "player")` at all eighteen of them — and a pair
                // this cannot answer is **nil**, which both of its readers test for by name
                // (`== true` / `~= true`), rather than a fabricated `false`.
                //
                // **Booleans, not the 1.12 `1`/nil flag shape.** The conditionals compare against
                // `true` literally (`UnitXP("inSight", "player", unit) == true`), so a `1` here
                // would read as "not in sight" at every site — the exact silent wrong answer the
                // fall-through was already giving them, since an unrecognised command answers the
                // stock XP getter's `0` and `0 == true` is false. That is what made `[insight]`
                // and `[behind]` never fire and `[noinsight]`/`[nobehind]` always fire: the addon
                // decides the whole family is present with `pcall(UnitXP, "nop", "nop")`
                // (`Init.lua:274`), which succeeds here because the fall-through does not raise.
                // Matched on the **name alone**, not on the argument count: these two are
                // recognised commands, so a call that cannot be answered has to say so rather
                // than fall through to the stock XP getter. That fall-through is right for an
                // unrecognised *command* — the mod's detour reaches the original — and wrong here,
                // because neither name is a unit token, so the getter can only answer a
                // meaningless `0`, which is **truthy in Lua**: a two-argument `inSight` would have
                // claimed line of sight. (`"target"` below keeps its arity guard, where the
                // collision with the stock one-argument getter is real and deliberate.)
                "inSight" => player_anchored(lua, args.get(1..3).unwrap_or(&[]), |r, _| r.in_sight),
                // `behind(A, B)` asks whether **A stands in B's rear arc** — the order its own
                // readers document: `[behind]` is "Player is behind target" and passes
                // `("behind", "player", unit)` (`Conditionals.lua:7381`).
                "behind" => {
                    let threshold = lua
                        .app_data_ref::<Model>()
                        .expect("model app_data")
                        .unitxp_behind_threshold;
                    player_anchored(lua, args.get(1..3).unwrap_or(&[]), |r, player_first| {
                        // The feed publishes the *angle* between the subject's facing and the
                        // direction to the other unit; behind is an angle wider than the
                        // threshold, so a larger threshold is a smaller back arc, as the mod
                        // documents. π/2, the default, is the rear hemisphere.
                        let angle = if player_first {
                            // ("behind", "player", unit): the player is at the unit's back.
                            r.player_behind_angle
                        } else {
                            // ("behind", unit, "player"): the unit is at the player's back.
                            r.unit_behind_angle
                        };
                        angle > threshold
                    })
                }
                // `"target"` is ambiguous: stock 1.12's `UnitXP("target")` is the target unit's
                // XP, while UnitXP_SP3's is `UnitXP("target", <sub>)`. Disambiguated on the second
                // argument, so the stock one-argument getter keeps answering — the same way the
                // mod's own detour falls through to the original.
                "target" if args.len() >= 2 => {
                    target_command(lua, args.get(1).and_then(as_str).as_deref(), args.get(2))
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
                // `behindThreshold("set", v)`: the back-arc half-angle, the mod's own 0..=π
                // clamp with its π/2 default. π/2 *is* the rear hemisphere, which is what this
                // realm's server already enforces for the abilities that care — so the unset
                // value is the behaviour [`behind`] always had, and a set one is honoured
                // because the feed now publishes the angle rather than a precomputed verdict
                // (`UnitReach::player_behind_angle`).
                "behindThreshold" => {
                    if args.get(1).and_then(as_str).as_deref() == Some("set") {
                        if let Some(v) = args.get(2).and_then(num) {
                            lua.app_data_mut::<Model>()
                                .expect("model app_data")
                                .unitxp_behind_threshold = v.clamp(0.0, std::f32::consts::PI);
                        }
                    }
                    Value::Boolean(true)
                }
                "timer" => timer_command(lua, &args[1..])?,
                // `notify("taskbarIcon"|"systemSound")`: ask the host window for attention. Both
                // spellings reach the one request the platform layer has — a window-manager
                // attention hint — because there is no portable "system sound" and a client that
                // beeps through its own mixer would be lying about which sound it played
                // (`docs/ADDON_COMPAT.md`). Queued for the app, like every other out-of-VM ask.
                "notify" => {
                    let sound = args.get(1).and_then(as_str).as_deref() == Some("systemSound");
                    lua.app_data_mut::<Model>()
                        .expect("model app_data")
                        .attention_requests
                        .push(sound);
                    Value::Boolean(true)
                }
                // `version(<what>)`. Both answers are a claim about which **surface** is present,
                // not a version of benilla — the same reasoning `GetNampowerVersion` carries. The
                // stamp is the COFF `TimeDateStamp` of the UnitXP_SP3 build this port was measured
                // against, so an addon that compares it against a known release sees the release
                // whose commands these are.
                "version" => match args.get(1).and_then(as_str).as_deref() {
                    Some("coffTimeDateStamp") => Value::Integer(UNITXP_BUILD_STAMP),
                    Some("additionalInformation") => {
                        Value::String(lua.create_string(UNITXP_BUILD_INFO)?)
                    }
                    _ => Value::Nil,
                },
                // `performanceProfile("get")`: the mod answers a free-form string describing what
                // it is costing. benilla has real numbers for this — the UI tick's own split — but
                // nothing parses this string, so it stays a plain, honest sentence.
                "performanceProfile" => Value::String(lua.create_string(
                    "benilla native UnitXP_SP3 compatibility: no detours, no injected profiler",
                )?),
                // `debug("breakpoint")`: the mod's step-by-step Lua debugger, which this client
                // does not have. **Answering nil rather than raising** is the whole contract here:
                // the one call site in this corpus is a commented-out line kept for hand-editing
                // (`pfUI-addonskinner/skins/Clique.lua:49`), and a raise from an uncommented one
                // would take the rest of that skin with it.
                "debug" => Value::Nil,
                _ => vanilla1121(lua, &command, &args[1..])
                    .unwrap_or_else(|| Value::Integer(stock_unit_xp(lua, &command))),
            })
        })?,
    )
}

#[cfg(test)]
mod tests {
    use crate::script::{UiScript, UnitReach};

    /// `inSight` and `behind`, **in the shapes `SuperCleveRoidMacros/Conditionals.lua` reads
    /// them** — which is the whole point of this pair, because that file is grom's macro
    /// conditional evaluator and four conditionals hang off these two commands: `[insight]`,
    /// `[noinsight]`, `[behind]`, `[nobehind]`, each with a count mode as well.
    ///
    /// Every one of them compares against `true` **literally** (`== true`, `~= true`), so the
    /// answer has to be a boolean and not 1.12's `1`/nil flag: a `1` reads as "no" at every site.
    /// Before this, the two commands fell through to the stock `UnitXP(unit)` getter and answered
    /// the integer 0, so `[insight]` and `[behind]` could never fire while `[noinsight]` and
    /// `[nobehind]` always did — and the addon had no way to tell, because it decides the family
    /// is present with `pcall(UnitXP, "nop", "nop")` (`Init.lua:274`), which succeeds.
    /// The presence probe, in both shapes the corpus reads it: `pcall`'s own `ok`
    /// (`SuperCleveRoidMacros/Init.lua:274`) and `ok and result == true`
    /// (AlternativeClassicActionBars' `HasUnitXPSP3`, `Core.lua:1645-1648`). The second is the one
    /// that caught this: the fall-through answered the stock XP getter's `0`, which passes the
    /// first reading and fails the second, so ACAB reported UnitXP_SP3 absent on a client that
    /// answers the whole family.
    ///
    /// The stock one-argument getter is untouched beside it — that collision is the reason this
    /// dispatcher has a fall-through at all.
    #[test]
    fn the_presence_probe_answers_the_boolean_both_readers_accept() {
        let s = UiScript::new().unwrap();
        assert!(
            s.eval::<bool>(r#"local ok, v = pcall(UnitXP, "nop", "nop") return ok and v == true"#)
                .unwrap(),
            "`UnitXP(\"nop\", \"nop\")` has to be `true`, not merely non-raising"
        );
        assert_eq!(
            s.eval::<i64>(r#"return UnitXP("player")"#).unwrap(),
            0,
            "and the stock getter still answers its own shape"
        );
    }

    #[test]
    fn insight_and_behind_answer_the_booleans_the_macro_conditionals_compare_against() {
        let mut s = UiScript::new().unwrap();
        s.set_unit_reach(std::collections::HashMap::from([
            (
                "target".to_string(),
                UnitReach {
                    dist_sq: 25.0,
                    inspectable: false,
                    in_sight: true,
                    player_behind_angle: std::f32::consts::PI,
                    unit_behind_angle: 0.0,
                    facing: 0.0,
                    speed: 0.0,
                    run_speed: 0.0,
                    swim_speed: 0.0,
                },
            ),
            (
                "mouseover".to_string(),
                UnitReach {
                    dist_sq: 400.0,
                    inspectable: false,
                    in_sight: false,
                    player_behind_angle: 0.0,
                    unit_behind_angle: std::f32::consts::PI,
                    facing: 0.0,
                    speed: 0.0,
                    run_speed: 0.0,
                    swim_speed: 0.0,
                },
            ),
        ]));

        // `[insight]` / `[noinsight]`, transcribed (`Conditionals.lua:7482`, `:7503`).
        assert!(s
            .eval::<bool>(r#"return UnitXP("inSight", "player", "target") == true"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return UnitXP("inSight", "player", "mouseover") ~= true"#)
            .unwrap());
        assert_eq!(
            s.eval::<Option<bool>>(r#"return UnitXP("inSight", "player", "mouseover")"#)
                .unwrap(),
            Some(false),
            "a boolean, not the 1.12 flag shape: `== true` is what reads it"
        );

        // `[behind]`, "Player is behind target" (`:7381`), and its mirror (`:5326`), which is the
        // other argument order and the other unit's arc.
        assert!(s
            .eval::<bool>(r#"return UnitXP("behind", "player", "target") == true"#)
            .unwrap());
        assert_eq!(
            s.eval::<Option<bool>>(r#"return UnitXP("behind", "target", "player")"#)
                .unwrap(),
            Some(false),
            "the order is `A is behind B`: the player is at the target's back, not the other way"
        );
        assert_eq!(
            s.eval::<Option<bool>>(r#"return UnitXP("behind", "mouseover", "player")"#)
                .unwrap(),
            Some(true),
            "and the mouseover is at the player's back, which is the mirrored field"
        );

        // A pair this cannot measure is nil, not a fabricated `false`: both readers test the two
        // directions separately, so `[noinsight]` must not fire on a unit we have no record for.
        for call in [
            r#"UnitXP("inSight", "player", "party3")"#,
            r#"UnitXP("behind", "player", "party3")"#,
            r#"UnitXP("inSight", "target", "mouseover")"#,
            r#"UnitXP("behind", "player", "player")"#,
            r#"UnitXP("inSight", "player")"#,
        ] {
            assert_eq!(
                s.eval::<Option<bool>>(&format!("return {call}")).unwrap(),
                None,
                "{call} is nil"
            );
        }
        assert!(s.errors().is_empty(), "handler errors: {:?}", s.errors());
    }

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
                in_sight: true,
                player_behind_angle: 0.0,
                unit_behind_angle: 0.0,
                dist_sq: 25.0,
                inspectable: false,
                facing: 0.0,
                speed: 0.0,
                run_speed: 0.0,
                swim_speed: 0.0,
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

    /// The `target` sub-commands pick **inside the call** from the pool the app publishes, and
    /// the one-argument `UnitXP("target")` still answers the stock XP getter rather than being
    /// eaten as a command — the ambiguity this dispatcher has to resolve on arity.
    ///
    /// The same-frame read is the whole point: SuperCleveRoidMacros steps a cycle and reads
    /// `UnitExists("target")` and the new GUID back on the next line, fifty times in one Lua
    /// frame. A queued-only selection answers a frame late, so that loop would read one unit
    /// however many are standing there.
    #[test]
    fn target_subcommands_pick_from_the_pool_inside_the_call() {
        use crate::script::{SelectionRequest as R, UnitState};

        let mut s = UiScript::new().unwrap();
        // The first ever ask finds no pool — it is what latches the app's walk — and says so.
        assert_eq!(
            s.eval::<Option<bool>>(r#"return UnitXP("target", "nearestEnemy")"#)
                .unwrap(),
            None,
            "nothing published yet"
        );
        assert!(s.unitxp_scan_asked(), "the ask latched the app's feed");
        assert!(s.take_selection_requests().is_empty());

        let mob = |guid: u64, name: &str, health: u32, rank: u32, z: f32| UnitState {
            exists: true,
            guid,
            name: Some(name.into()),
            health,
            rank,
            position: Some((0.0, 0.0, z)),
            ..Default::default()
        };
        s.set_unit(
            "player",
            Some(UnitState {
                exists: true,
                position: Some((0.0, 0.0, 0.0)),
                ..Default::default()
            }),
        );
        // Best first, as the app publishes it: the boar is the scan's own pick.
        s.set_unitxp_scan(vec![
            mob(0x11, "Boar", 50, 0, 3.0),
            mob(0x22, "Bear", 400, 0, 30.0),
            mob(0x33, "Hakkar", 200, 3, 12.0),
        ]);

        assert!(
            s.eval::<bool>(r#"return UnitXP("target", "nearestEnemy")"#)
                .unwrap(),
            "a pick answers true"
        );
        assert_eq!(
            s.eval::<String>(r#"return UnitName("target")"#).unwrap(),
            "Boar",
            "`\"target\"` answers the picked unit in the SAME Lua frame"
        );
        assert_eq!(s.take_selection_requests(), vec![R::ByGuid(0x11)]);

        // Most current health, whatever its place in the scan's own order.
        s.run(r#"UnitXP("target", "mostHP")"#).unwrap();
        assert_eq!(
            s.eval::<String>(r#"return UnitName("target")"#).unwrap(),
            "Bear"
        );
        // Rank 3 is `UnitClassification`'s "worldboss".
        s.run(r#"UnitXP("target", "worldBoss")"#).unwrap();
        assert_eq!(
            s.eval::<String>(r#"return UnitName("target")"#).unwrap(),
            "Hakkar"
        );
        assert_eq!(
            s.take_selection_requests(),
            vec![R::ByGuid(0x22), R::ByGuid(0x33)]
        );

        // The cycle steps from where the last step left it, not from the selection — which inside
        // a loop like this is still a frame behind.
        let step = |s: &mut UiScript, sub: &str| {
            s.run(&format!(r#"UnitXP("target", "{sub}")"#)).unwrap();
            s.eval::<String>("return UnitName(\"target\")").unwrap()
        };
        // Entering the cycle from the world-boss cursor: the next in pool order wraps to the boar.
        assert_eq!(step(&mut s, "nextEnemyInCycle"), "Boar");
        assert_eq!(step(&mut s, "nextEnemyInCycle"), "Bear");
        assert_eq!(step(&mut s, "nextEnemyInCycle"), "Hakkar");
        assert_eq!(step(&mut s, "nextEnemyInCycle"), "Boar", "wraps");
        assert_eq!(step(&mut s, "previousEnemyInCycle"), "Hakkar");

        // The banded cycle prefers 0-8 yd, then 8-25, then 25-farRange: boar (3), Hakkar (12),
        // bear (30) — a different order from the scan's own.
        s.run(r#"UnitXP("target", "nearestEnemy")"#).unwrap(); // reset the cursor to the boar
        assert_eq!(step(&mut s, "nextEnemyConsideringDistance"), "Hakkar");
        assert_eq!(step(&mut s, "nextEnemyConsideringDistance"), "Bear");
        // ...and `farRange` can push the far one out of the cycle entirely.
        s.run(r#"UnitXP("target", "farRange", 26)"#).unwrap();
        s.run(r#"UnitXP("target", "nearestEnemy")"#).unwrap();
        assert_eq!(step(&mut s, "nextEnemyConsideringDistance"), "Hakkar");
        assert_eq!(
            step(&mut s, "nextEnemyConsideringDistance"),
            "Boar",
            "the 30 yd bear is past the 26 yd farRange, so the cycle is two long"
        );

        // The mark cycle keeps the app queue: its board is the raid-target board, not this pool.
        s.take_selection_requests();
        s.run(r#"UnitXP("target", "nextMarkedEnemyInCycle")"#)
            .unwrap();
        assert_eq!(
            s.take_selection_requests(),
            vec![R::MarkCycle { forward: true }]
        );
        assert_eq!(
            s.eval::<Option<bool>>(r#"return UnitXP("target", "notASubCommand")"#)
                .unwrap(),
            None,
            "an unbuilt sub-command is nil, not a silent no-op that claims success"
        );
        assert!(s.take_selection_requests().is_empty());
    }

    /// The stock one-argument getter still answers through the same dispatcher.
    #[test]
    fn the_one_argument_getter_is_not_eaten_as_a_command() {
        let mut s = UiScript::new().unwrap();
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
