//! UnitXP_SP3 (open source, <https://github.com/allfoxwy/UnitXP_SP3>) compatibility: a single
//! `UnitXP(command, ...)` dispatcher laid over the stock `UnitXP(unit)` getter, with the mod's
//! own gate — a call with **two or more** arguments whose first is a command word is the mod's,
//! and everything else reaches the stock getter. UnitXP_SP3 has no detection global; defining
//! `UnitXP` and answering `UnitXP("nop", "nop")` with `true` is what its readers probe for.
//!
//! Every command word of the 2026-08-15 build answers in the mod's own shape. What stands behind
//! each differs: targeting, the distance meters, line of sight, the back arc, timers, the weather
//! filter and the nameplate switches act on this client's own state; the camera and frame-rate
//! numbers are stored and reported for the app to read ([`UnitXpSettings`]) —
//! `docs/ADDON_COMPAT.md` says which of those the app honours.

use mlua::{Lua, MultiValue, Value, Variadic};

use crate::script::{Model, UiScript, UnitReach, UnitState};

/// One unit of the pool `UnitXP("target", …)` picks from (`Model::unitxp_scan`): a living unit
/// the player can attack, with the two measurements only the app can make.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UnitXpCandidate {
    /// The unit's ordinary snapshot, the one a token naming it would carry.
    pub unit: UnitState,
    /// Nothing solid stands between the player and the unit.
    pub in_sight: bool,
    /// The angle in radians between the camera's forward and the direction from the camera to
    /// the unit: 0 dead centre. `rangeCone` bounds it.
    pub view_angle: f32,
}

/// One `UnitXP("addCombatText", …)` line for the app's floating combat text.
#[derive(Clone, Debug, PartialEq)]
pub struct UnitXpCombatText {
    /// The mod's motion word: 0 upward (the default), 1 `"crit"`, 2 `"downward"`, 3 `"arc"`.
    pub motion: u8,
    pub text: String,
    /// `0xRRGGBB`, from the three 0..=1 colour arguments.
    pub color: u32,
}

/// The switches and numbers UnitXP_SP3 keeps besides the three targeting ones on the model, at
/// the mod's own defaults. The VM stores and reports them; the app reads the ones it acts on.
#[derive(Clone, Debug, PartialEq)]
pub struct UnitXpSettings {
    /// `target enableInCombatFilter`: while the player is in combat, only creatures that are in
    /// combat too are candidates.
    pub in_combat_filter: bool,
    /// `modernNameplateDistance` and `hideCritterNameplate`, which are the `NameplateOcclusion`
    /// and (inverted) `nameplateShowCritters` CVars wherever those are registered.
    pub modern_nameplate_distance: bool,
    pub hide_critter_nameplate: bool,
    pub prioritize_target_nameplate: bool,
    pub prioritize_marked_nameplate: bool,
    pub nameplate_combat_filter: bool,
    pub show_in_combat_nameplates_near_player: bool,
    pub camera_follow_target: bool,
    pub camera_organic_smooth: bool,
    pub camera_pin_height: bool,
    /// `hideEXPtext`: no floating line for experience gains.
    pub hide_exp_text: bool,
    /// `FPScap` and `backgroundFPScap`, 0 for uncapped.
    pub fps_cap: u32,
    pub background_fps_cap: u32,
    /// `cameraHeight`/`cameraVerticalDisplacement` (one number), `cameraHorizontalDisplacement`
    /// and `cameraPitch`, each already clamped to the mod's range.
    pub camera_height: f32,
    pub camera_horizontal: f32,
    pub camera_pitch: f32,
    /// `weatherAlwaysClear`: which of the three weather kinds are suppressed.
    pub no_rain: bool,
    pub no_snow: bool,
    pub no_sandstorm: bool,
    /// `combatTextSP3`: the mod's own floating text in place of the stock one, with its font
    /// size, nameplate height and font name.
    pub combat_text: bool,
    pub combat_text_font_size: u32,
    pub combat_text_nameplate_height: f32,
    pub combat_text_font: String,
    /// `screenshot("perfect")`: lossless PNG screenshots rather than JPEG.
    pub screenshot_png: bool,
}

impl Default for UnitXpSettings {
    fn default() -> Self {
        Self {
            in_combat_filter: true,
            modern_nameplate_distance: true,
            hide_critter_nameplate: true,
            prioritize_target_nameplate: true,
            prioritize_marked_nameplate: true,
            nameplate_combat_filter: false,
            show_in_combat_nameplates_near_player: true,
            camera_follow_target: false,
            camera_organic_smooth: true,
            camera_pin_height: false,
            hide_exp_text: false,
            fps_cap: 0,
            background_fps_cap: 0,
            camera_height: 0.0,
            camera_horizontal: 0.0,
            camera_pitch: 0.0,
            no_rain: false,
            no_snow: false,
            no_sandstorm: false,
            combat_text: false,
            combat_text_font_size: 36,
            combat_text_nameplate_height: 0.0,
            combat_text_font: String::new(),
            screenshot_png: false,
        }
    }
}

impl UiScript {
    /// Publish UnitXP_SP3's enemy candidate pool, replacing the last push.
    ///
    /// This is what makes `UnitXP("target", …)` synchronous, as the mod's is: its readers loop
    /// "step the cycle, read `"target"` back" within one Lua frame, which a queued-only selection
    /// cannot serve. See [`crate::script::Model::unitxp_scan`].
    pub fn set_unitxp_scan(&mut self, pool: Vec<UnitXpCandidate>) {
        let mut model = self.model_mut();
        model.unitxp_scan = pool;
        model.unitxp_scan_fed = true;
    }

    /// The UnitXP_SP3 settings if a script moved one since the last call.
    pub fn take_unitxp_settings(&mut self) -> Option<UnitXpSettings> {
        let mut model = self.model_mut();
        std::mem::take(&mut model.unitxp_dirty).then(|| model.unitxp.clone())
    }

    /// Say whether the app draws `UnitXP("addCombatText", …)` lines, which is the second value
    /// the mod's combat-text words report.
    pub fn set_unitxp_scene(&mut self, drawing: bool) {
        self.model_mut().unitxp_scene = drawing;
    }

    /// Drain the `UnitXP("addCombatText", …)` lines queued since the last call.
    pub fn take_unitxp_combat_text(&mut self) -> Vec<UnitXpCombatText> {
        std::mem::take(&mut self.model_mut().unitxp_combat_text)
    }

    /// The raw GUIDs scripts are asking unit verbs about with no token naming them, and whether
    /// one has named a `"mark<n>"` unit: what [`Self::set_guid_units`] should cover. An ask no
    /// script repeats for [`GUID_ASK_LIFE`] calls drops out.
    pub fn guid_asks(&mut self) -> (Vec<u64>, bool) {
        let mut model = self.model_mut();
        model.guid_ask_clock = model.guid_ask_clock.wrapping_add(1);
        let now = model.guid_ask_clock;
        let mut asks = model.guid_asks.borrow_mut();
        asks.retain(|_, at| now.wrapping_sub(*at) <= GUID_ASK_LIFE);
        (asks.keys().copied().collect(), model.marks_asked.get())
    }

    /// Publish the snapshots and reach of the units [`Self::guid_asks`] named (and the marked
    /// ones), replacing the last push. A GUID with no live object is simply absent.
    pub fn set_guid_units(
        &mut self,
        units: std::collections::HashMap<u64, UnitState>,
        reach: std::collections::HashMap<u64, UnitReach>,
    ) {
        let mut model = self.model_mut();
        model.guid_units = units;
        model.guid_reach = reach;
    }
}

/// How many [`UiScript::guid_asks`] calls (frames) an unrepeated raw-GUID ask stays published
/// for: long enough that an addon polling a unit a few times a second never loses it.
const GUID_ASK_LIFE: u32 = 600;

/// An argument as the mod's `lua_tostring` reads it: a string, or a number in its text form.
fn word(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) => s.to_str().ok().map(|s| s.to_string()),
        Value::Integer(i) => Some(i.to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// An argument as the mod's `lua_isnumber`/`lua_tonumber` pair reads it: a number, or a string
/// that converts to one.
fn number(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Integer(i) => Some(*i as f64),
        Value::Number(n) => Some(*n),
        Value::String(s) => s.to_str().ok()?.trim().parse().ok(),
        _ => None,
    }
}

fn one(v: Value) -> MultiValue {
    MultiValue::from_vec(vec![v])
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

/// The mod's five ways of turning two unit positions into a distance, `distanceBetween`'s
/// optional fourth argument.
#[derive(Clone, Copy, PartialEq)]
enum Meter {
    /// The default: centre distance less both combat reaches — what a ranged spell measures.
    Ranged,
    /// `"meleeAutoAttack"`: the planar distance less the swing reach, for two units within 6
    /// yards of height of each other.
    Melee,
    /// `"AoE"`: centre distance less the creature side's combat reach; a player contributes none.
    Aoe,
    /// `"chains"`: centre distance less both bounding radii.
    Chains,
    /// `"Gaussian"`: the plain centre distance.
    Gaussian,
}

impl Meter {
    fn named(name: Option<&str>) -> Self {
        match name {
            Some("meleeAutoAttack") => Self::Melee,
            Some("AoE") => Self::Aoe,
            Some("chains") => Self::Chains,
            Some("Gaussian") => Self::Gaussian,
            _ => Self::Ranged,
        }
    }

    /// The metered distance from the centre distance, the planar distance and the height gap
    /// between `a` and `b`. Never negative: two units inside each other's reach are at 0.
    fn apply(self, a: &UnitState, b: &UnitState, d3: f64, d2: f64, dz: f64) -> f64 {
        let (ra, rb) = (f64::from(a.combat_reach), f64::from(b.combat_reach));
        match self {
            Self::Ranged => (d3 - ra - rb).max(0.0),
            Self::Melee if dz.abs() < 6.0 => {
                (d2 - (ra.max(1.5) + rb.max(1.5) + 4.0 / 3.0).max(5.0)).max(0.0)
            }
            // A swing cannot span that much height, and the mod then answers the plain distance.
            Self::Melee | Self::Gaussian => d3,
            Self::Aoe => {
                let reach = if !b.is_player {
                    rb
                } else if !a.is_player {
                    ra
                } else {
                    0.0
                };
                (d3 - reach).max(0.0)
            }
            Self::Chains => {
                (d3 - f64::from(a.bounding_radius) - f64::from(b.bounding_radius)).max(0.0)
            }
        }
    }
}

/// Whether `token` names the player: the literal token, or any spelling that resolves to the
/// player's own GUID.
fn names_player(model: &Model, token: &str, unit: Option<&UnitState>) -> bool {
    token.eq_ignore_ascii_case("player")
        || unit
            .is_some_and(|u| u.guid != 0 && model.unit("player").is_some_and(|p| p.guid == u.guid))
}

/// Whether two tokens name one unit, which the mod answers specially for all three two-unit
/// words.
fn same_unit(a_token: &str, b_token: &str, a: Option<&UnitState>, b: Option<&UnitState>) -> bool {
    a_token.eq_ignore_ascii_case(b_token)
        || matches!((a, b), (Some(a), Some(b)) if a.guid != 0 && a.guid == b.guid)
}

/// The distance between two units under `meter`. Both positions when the snapshots carry them;
/// otherwise, with the player on one side, the reach the app measures for the other. `None` when
/// neither is to hand.
fn metered(
    model: &Model,
    (a_token, a): (&str, Option<&UnitState>),
    (b_token, b): (&str, Option<&UnitState>),
    meter: Meter,
) -> Option<f64> {
    let blank = UnitState::default();
    if let (Some(pa), Some(pb)) = (a.and_then(|u| u.position), b.and_then(|u| u.position)) {
        let (a, b) = (a.unwrap_or(&blank), b.unwrap_or(&blank));
        let planar = dist((pa.0, pa.1, 0.0), (pb.0, pb.1, 0.0));
        return Some(meter.apply(a, b, dist(pa, pb), planar, f64::from(pa.2 - pb.2)));
    }
    let other = if names_player(model, a_token, a) {
        b_token
    } else if names_player(model, b_token, b) {
        a_token
    } else {
        return None;
    };
    let d = model.reach(other)?.dist_sq.sqrt();
    // No positions, so no height gap to split out: the centre distance stands in for the planar.
    Some(meter.apply(a.unwrap_or(&blank), b.unwrap_or(&blank), d, d, 0.0))
}

/// `UnitXP("distanceBetween", unit1, unit2 [, meter])`: a number, or nil for a pair this client
/// cannot place.
fn distance_between(lua: &Lua, args: &[Value]) -> Value {
    let (Some(a_token), Some(b_token)) = (word(args.first()), word(args.get(1))) else {
        return Value::Nil;
    };
    let model = lua.app_data_ref::<Model>().expect("model app_data");
    let (a, b) = (model.unit(&a_token), model.unit(&b_token));
    if same_unit(&a_token, &b_token, a, b) {
        return if a.is_some() || names_player(&model, &a_token, a) {
            Value::Number(0.0)
        } else {
            Value::Nil
        };
    }
    let meter = Meter::named(word(args.get(2)).as_deref());
    metered(&model, (&a_token, a), (&b_token, b), meter).map_or(Value::Nil, Value::Number)
}

/// A player-anchored two-unit predicate: `read` is handed the other unit's [`UnitReach`] record
/// and whether the player was the **first** of the two arguments, which is what tells the two
/// `behind` directions apart. `same` is the answer for two spellings of one unit.
///
/// `Value::Nil` when neither side is the player or when the other side has no record this frame
/// — a unit out of range, or a token naming nothing. Nil rather than `false`: the macro
/// conditionals test `== true` and `~= true` separately, so "cannot say" has to be
/// distinguishable from "no", and a fabricated `false` would make `[noinsight]` fire on a unit
/// there is no trace for. What the app measures is a per-unit record against the player; neither
/// a ray between two mobs nor a mob's arc around another mob is computed anywhere.
fn player_anchored(
    lua: &Lua,
    pair: &[Value],
    same: Value,
    read: impl FnOnce(&UnitReach, bool) -> bool,
) -> Value {
    let (Some(a_token), Some(b_token)) = (word(pair.first()), word(pair.get(1))) else {
        return Value::Nil;
    };
    let model = lua.app_data_ref::<Model>().expect("model app_data");
    let (a, b) = (model.unit(&a_token), model.unit(&b_token));
    if same_unit(&a_token, &b_token, a, b) {
        return same;
    }
    let (other, player_first) = if names_player(&model, &a_token, a) {
        (b_token, true)
    } else if names_player(&model, &b_token, b) {
        (a_token, false)
    } else {
        return Value::Nil;
    };
    match model.reach(&other) {
        Some(r) => Value::Boolean(read(&r, player_first)),
        None => Value::Nil,
    }
}

/// A candidate with the two distances the cycles sort and bucket on.
struct Mob {
    guid: u64,
    health: u32,
    mark: u8,
    /// The `Ranged` meter from the player.
    distance: f64,
    /// The `Melee` meter from the player.
    melee: f64,
    in_sight: bool,
}

/// The unit after `current` in `list` ordered by `key` (reversed when `back`), wrapping to the
/// first; the first as well when `current` is not in the list. The mod's cycle step: a fixed
/// order over whoever is eligible this instant, so a cycle visits each unit once however the
/// units move between presses.
fn step<K: Ord>(current: u64, list: &mut [Mob], back: bool, key: impl Fn(&Mob) -> K) -> u64 {
    list.sort_by(|a, b| {
        let order = key(a).cmp(&key(b));
        if back {
            order.reverse()
        } else {
            order
        }
    });
    list.iter()
        .position(|m| m.guid == current)
        .and_then(|i| list.get(i + 1))
        .or(list.first())
        .map_or(0, |m| m.guid)
}

/// The nearest `limit` of `list`, the trim the banded cycle applies to its two outer bands.
fn nearest(mut list: Vec<Mob>, limit: usize) -> Vec<Mob> {
    if list.len() > limit {
        list.sort_by(|a, b| a.distance.total_cmp(&b.distance));
        list.truncate(limit);
    }
    list
}

/// `UnitXP("target", <sub> …)`, every mode of the mod, **resolved inside the call**.
///
/// The mod's selection is synchronous, and its readers depend on that: SuperCleveRoidMacros steps
/// a cycle and reads `UnitExists("target")` plus the new target's GUID back on the next line, in a
/// 50-iteration loop that walks the whole cycle inside one Lua frame
/// (`Core.lua:2884-2900`, `Conditionals.lua:9670-9685`). A queued-only selection answers a frame
/// late, so that loop reads the same unit on every pass and breaks out after one.
///
/// So the pick is made here, from the pool the app publishes each frame
/// ([`Model::unitxp_scan`]); `"target"` is overridden for the rest of the Lua frame and the
/// selection rides [`SelectionRequest::ByGuid`](crate::script::SelectionRequest) — the bargain
/// `TargetByName` strikes, and the one selection path every click and TAB already uses. The
/// "current target" each cycle steps from is `"target"` as the VM answers it, so a pick made a
/// line earlier is the one stepped from.
///
/// The pool is published only once a script has asked, so the **first ever** call in a session
/// finds it empty and answers `false`, the mod's answer for "nothing eligible".
///
/// A selection mode answers `true` on a pick and `false` otherwise; the tuning words answer
/// their value; an unknown word answers nil.
fn target_command(lua: &Lua, sub: &str, args: &[Value]) -> Value {
    let mut model = lua.app_data_mut::<Model>().expect("model app_data");
    // Latched here rather than at install: the app pays for the walk only on a client whose
    // addons actually use the scan.
    model.unitxp_scan_asked = true;

    match sub {
        "farRange" => {
            if let Some(v) = number(args.first()).filter(|v| *v > 25.0 && *v < 61.0) {
                model.unitxp_far_range = v as f32;
            }
            return Value::Number(f64::from(model.unitxp_far_range));
        }
        "rangeCone" => {
            if let Some(v) = number(args.first()).filter(|v| *v > 1.99) {
                model.unitxp_range_cone = v as f32;
            }
            return Value::Number(f64::from(model.unitxp_range_cone));
        }
        "disableInCombatFilter" | "enableInCombatFilter" => {
            let on = sub == "enableInCombatFilter";
            model.unitxp.in_combat_filter = on;
            return Value::Boolean(on);
        }
        _ => {}
    }

    /// What a mode asks of the pool beyond the filter every mode shares.
    #[derive(Clone, Copy, PartialEq)]
    enum Mode {
        Nearest,
        MostHp,
        WorldBoss,
        Cycle,
        Banded,
        Marked,
    }
    let (mode, back) = match sub {
        "nearestEnemy" => (Mode::Nearest, false),
        "mostHP" => (Mode::MostHp, false),
        "worldBoss" => (Mode::WorldBoss, false),
        "nextEnemyInCycle" => (Mode::Cycle, false),
        "previousEnemyInCycle" => (Mode::Cycle, true),
        "nextEnemyConsideringDistance" => (Mode::Banded, false),
        "previousEnemyConsideringDistance" => (Mode::Banded, true),
        "nextMarkedEnemyInCycle" => (Mode::Marked, false),
        "previousMarkedEnemyInCycle" => (Mode::Marked, true),
        _ => return Value::Nil,
    };

    // Until the app has published a pool there is no board to read the marks off, and the mark
    // cycle rides the app's own queue, which walks `GroupState::raid_targets` itself.
    if mode == Mode::Marked && !model.unitxp_scan_fed {
        model
            .selection_requests
            .push(crate::script::SelectionRequest::MarkCycle { forward: !back });
        return Value::Boolean(true);
    }

    let far = f64::from(model.unitxp_far_range);
    // 90°, as the mod fixes its field of view, narrowed by the cone divisor.
    let cone = std::f32::consts::FRAC_PI_2 / model.unitxp_range_cone;
    let filter = model.unitxp.in_combat_filter;
    let player = model.unit("player").cloned().unwrap_or_default();
    let current = model
        .unit("target")
        .filter(|u| u.exists)
        .map_or(0, |u| u.guid);

    // The filter every mode shares: a player, or a creature no player controls; alive; not a
    // critter unless it is fighting; inside the view cone; and, with the in-combat filter on and
    // the player fighting, a creature only if it is fighting too. Attackability is the pool's own
    // entry condition. Line of sight is asked by every mode but the two that name specific units
    // (world bosses and marks), and by the banded cycle per band.
    let needs_sight = matches!(mode, Mode::Nearest | Mode::MostHp | Mode::Cycle);
    let mut mobs: Vec<Mob> = model
        .unitxp_scan
        .iter()
        .filter(|c| {
            let u = &c.unit;
            (u.is_player || !u.player_controlled)
                && !u.dead
                && (u.in_combat || u.creature_type_id != Some(8))
                && c.view_angle <= cone
                && (!needs_sight || c.in_sight)
                && !(filter && !u.is_player && player.in_combat && !u.in_combat)
        })
        .map(|c| {
            let u = &c.unit;
            let measure = |meter: Meter| {
                match (player.position, u.position) {
                    (Some(a), Some(b)) => {
                        let planar = dist((a.0, a.1, 0.0), (b.0, b.1, 0.0));
                        meter.apply(&player, u, dist(a, b), planar, f64::from(a.2 - b.2))
                    }
                    // A unit that cannot be placed sorts last and sits in no band.
                    _ => f64::MAX,
                }
            };
            Mob {
                guid: u.guid,
                health: u.health,
                mark: u.raid_target,
                distance: measure(Meter::Ranged),
                melee: measure(Meter::Melee),
                in_sight: c.in_sight,
            }
        })
        .collect();

    // A cycle entered with no target is the nearest enemy inside the far range.
    let mode = match mode {
        Mode::Cycle | Mode::Banded if current == 0 => {
            mobs.retain(|m| m.in_sight && m.distance <= far);
            Mode::Nearest
        }
        m => m,
    };
    let by_distance = |list: &[Mob]| {
        list.iter()
            .min_by(|a, b| a.distance.total_cmp(&b.distance))
            .map(|m| m.guid)
    };
    let picked: Option<u64> = match mode {
        Mode::Nearest => by_distance(&mobs),
        Mode::MostHp => {
            mobs.retain(|m| m.distance <= far);
            // The first of equals, as a stable descending sort leaves it.
            mobs.iter().rev().max_by_key(|m| m.health).map(|m| m.guid)
        }
        Mode::WorldBoss => {
            // Rank 3 is `UnitClassification`'s `"worldboss"`.
            let bosses: std::collections::HashSet<u64> = model
                .unitxp_scan
                .iter()
                .filter(|c| c.unit.rank == 3)
                .map(|c| c.unit.guid)
                .collect();
            mobs.retain(|m| bosses.contains(&m.guid));
            if mobs.iter().any(|m| m.guid == current) {
                Some(step(current, &mut mobs, false, |m| m.guid))
            } else {
                by_distance(&mobs)
            }
        }
        Mode::Cycle => {
            mobs.retain(|m| m.distance <= far);
            (!mobs.is_empty()).then(|| step(current, &mut mobs, back, |m| m.guid))
        }
        Mode::Banded => {
            // Three bands, nearest first, and the cycle runs inside the first band that has
            // anyone: within 8 yards (in sight, or close enough to swing at regardless), within
            // 25 (the nearest three in sight) and within the far range (the nearest five).
            let (mut melee, mut charge, mut distant) = (Vec::new(), Vec::new(), Vec::new());
            for m in mobs {
                if m.distance <= 8.0 {
                    if m.in_sight || m.melee < 5.0 {
                        melee.push(m);
                    }
                } else if !m.in_sight {
                } else if m.distance <= 25.0 {
                    charge.push(m);
                } else if m.distance < far {
                    distant.push(m);
                }
            }
            let mut band = if !melee.is_empty() {
                melee
            } else if !charge.is_empty() {
                nearest(charge, 3)
            } else {
                nearest(distant, 5)
            };
            (!band.is_empty()).then(|| step(current, &mut band, back, |m| m.guid))
        }
        Mode::Marked => {
            // The order string: its first eight characters, the digits 1-8 among them, highest
            // priority first; with none, skull down to star. A mark the order leaves out is not
            // in the cycle at all.
            let mut order: Vec<u8> = word(args.first())
                .unwrap_or_default()
                .bytes()
                .take(8)
                .filter(|b| (b'1'..=b'8').contains(b))
                .map(|b| b - b'0')
                .collect();
            if order.is_empty() {
                order = (1..=8).rev().collect();
            }
            let place = |m: &Mob| order.iter().position(|o| *o == m.mark);
            mobs.retain(|m| place(m).is_some());
            (!mobs.is_empty()).then(|| step(current, &mut mobs, back, place))
        }
    };

    let Some(state) = picked
        .filter(|g| *g != 0)
        .and_then(|g| model.unitxp_scan.iter().find(|c| c.unit.guid == g))
        .map(|c| c.unit.clone())
    else {
        return Value::Boolean(false);
    };
    let guid = state.guid;
    model.target_override = Some(state);
    model
        .selection_requests
        .push(crate::script::SelectionRequest::ByGuid(guid));
    Value::Boolean(true)
}

/// The stock `UnitXP(unit)`: what every call the mod's dispatcher does not claim falls through
/// to, exactly as a detour over the original address does on a real install. `PLAYER_XP` is a
/// private field, so only `"player"`, compared whole and case-sensitively as the reference does,
/// has a value; any other token answers 0.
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
/// already fills: `inCombat` → `in_combat`, `getReaction` → `reaction` (1..=7, 0 unresolved,
/// `UnitReaction`'s own scale), `getUnitPosition` → `position` (one table of x, y, z). A
/// missing/unresolved token answers nil (`inCombat`, `getUnitPosition`) or 0 (`getReaction`,
/// matching `UnitReaction`'s own unresolved answer).
fn vanilla1121(lua: &Lua, command: &str, args: &[Value]) -> mlua::Result<Option<Value>> {
    let Some(token) = word(args.first()) else {
        return Ok(None);
    };
    let model = lua.app_data_ref::<Model>().expect("model app_data");
    let unit = model.unit(&token);
    Ok(match command {
        "inCombat" => Some(
            unit.map(|u| Value::Boolean(u.in_combat))
                .unwrap_or(Value::Nil),
        ),
        "getReaction" => Some(Value::Integer(i64::from(unit.map_or(0, |u| u.reaction)))),
        "getUnitPosition" => Some(match unit.and_then(|u| u.position) {
            Some((x, y, z)) => Value::Table(lua.create_table_from([(1i64, x), (2, y), (3, z)])?),
            None => Value::Nil,
        }),
        _ => None,
    })
}

/// The COFF `TimeDateStamp` of the UnitXP_SP3 build this port is measured against
/// (`UnitXP_SP3.dll`, 2026-08-15), answered by `UnitXP("version", "coffTimeDateStamp")`. Like
/// `GetNampowerVersion`'s number it is a claim about the *surface*, not about benilla: bump it
/// when the commands here are brought up to a newer build.
const UNITXP_BUILD_STAMP: i64 = 1_786_777_259;

/// `UnitXP("version", "additionalInformation")`. Free-form upstream; nothing parses it.
const UNITXP_BUILD_INFO: &str = "benilla native UnitXP_SP3 compatibility (surface of 2026-08-15)";

/// The eight Windows sound aliases `UnitXP("notify", "systemSound", name)` accepts.
const SYSTEM_SOUNDS: [&str; 8] = [
    "SystemAsterisk",
    "SystemDefault",
    "SystemExclamation",
    "SystemExit",
    "SystemHand",
    "SystemQuestion",
    "SystemStart",
    "SystemWelcome",
];

/// The mod's locale numbering for `UnitXP("gameLocale", …)`, by `GetLocale()`'s tag.
const LOCALES: [&str; 9] = [
    "enUS", "koKR", "frFR", "deDE", "zhCN", "zhTW", "esES", "esMX", "ruRU",
];

/// `UnitXP("timer", …)`: the mod's own callback scheduler, on the one timer queue this VM has
/// (`compat/classic_api/timer.rs`, drained by `UiScript::tick`). One queue, one drain, one place
/// for a scheduling bug to live.
///
/// `arm(delayMs, repeatMs, "callbackName")` answers the timer id, counted from 1, and the
/// callback is looked up **by name at fire time** and passed that id, which is the mod's contract
/// — a name re-pointed between the arm and the fire calls the new function, as it would there.
/// `repeatMs` 0 is a one-shot. `disarm(id)` answers whether it stopped a live timer, `size()`
/// counts the live ones. Anything else, a malformed `arm` included, is nil.
fn timer_command(lua: &Lua, args: &[Value]) -> mlua::Result<Value> {
    match word(args.first()).as_deref() {
        Some("arm") => {
            let (Some(delay), Some(repeat), Some(name)) =
                (number(args.get(1)), number(args.get(2)), word(args.get(3)))
            else {
                return Ok(Value::Nil);
            };
            let (delay, repeat) = (delay.max(0.0), repeat.max(0.0));
            let id = super::classic_api::timer::arm_named(
                lua,
                delay / 1000.0,
                (repeat > 0.0).then_some(repeat / 1000.0),
                &name,
            )?;
            Ok(Value::Integer(id as i64))
        }
        Some("disarm") => {
            let Some(id) = number(args.get(1)) else {
                return Ok(Value::Nil);
            };
            Ok(Value::Boolean(
                id >= 0.0 && super::classic_api::timer::cancel(lua, id as u64),
            ))
        }
        Some("size") => Ok(Value::Integer(super::classic_api::timer::live_count(lua))),
        _ => Ok(Value::Nil),
    }
}

/// One of the mod's plain switches: `"enable"` and `"disable"` set it, any other word only asks,
/// and all three answer the state.
fn toggle(lua: &Lua, sub: Option<&str>, field: impl Fn(&mut UnitXpSettings) -> &mut bool) -> Value {
    let mut model = lua.app_data_mut::<Model>().expect("model app_data");
    let set = match sub {
        Some("enable") => Some(true),
        Some("disable") => Some(false),
        _ => None,
    };
    if let Some(on) = set {
        if *field(&mut model.unitxp) != on {
            *field(&mut model.unitxp) = on;
            model.unitxp_dirty = true;
        }
    }
    Value::Boolean(*field(&mut model.unitxp))
}

/// A switch that is one of this client's own CVars wherever that CVar is registered, so it
/// persists, shows in `/console` and reaches the engine through the `CvarChanged` path its other
/// nameplate knobs use. `inverted` is for a CVar that means the opposite of the mod's word.
fn cvar_toggle(
    lua: &Lua,
    set: Option<bool>,
    cvar: &str,
    inverted: bool,
    field: impl Fn(&mut UnitXpSettings) -> &mut bool,
) -> bool {
    let mut model = lua.app_data_mut::<Model>().expect("model app_data");
    let key = cvar.to_ascii_lowercase();
    if let Some(on) = set {
        *field(&mut model.unitxp) = on;
        if model.cvars.contains_key(&key) {
            let value = if on != inverted { "1" } else { "0" };
            super::super::cvars::set_from_engine(&mut model, cvar, value.into());
        }
    }
    match model.cvars.get(&key) {
        Some(slot) => (slot.value.trim().parse::<f64>().unwrap_or(0.0) != 0.0) != inverted,
        None => *field(&mut model.unitxp),
    }
}

/// One of the mod's clamped numbers: `set` (already clamped) replaces it, and the call answers
/// the value either way.
fn setting<T: PartialEq + Copy>(
    lua: &Lua,
    set: Option<T>,
    field: impl Fn(&mut UnitXpSettings) -> &mut T,
) -> T {
    let mut model = lua.app_data_mut::<Model>().expect("model app_data");
    if let Some(v) = set {
        if *field(&mut model.unitxp) != v {
            *field(&mut model.unitxp) = v;
            model.unitxp_dirty = true;
        }
    }
    *field(&mut model.unitxp)
}

/// Whether the app draws the mod's floating text, the second value of the combat-text words.
fn scene(lua: &Lua) -> Value {
    Value::Boolean(
        lua.app_data_ref::<Model>()
            .expect("model app_data")
            .unitxp_scene,
    )
}

/// The dispatcher behind two-or-more-argument calls. `Ok(None)` is "not one of the mod's": the
/// caller answers with the stock getter, as the detour does.
fn command(lua: &Lua, cmd: &str, args: &[Value]) -> mlua::Result<Option<MultiValue>> {
    let sub = word(args.first());
    let sub = sub.as_deref();
    let set_number = |at: usize, lo: f64, hi: f64| {
        (sub == Some("set"))
            .then(|| number(args.get(at)))
            .flatten()
            .map(|n| n.clamp(lo, hi) as f32)
    };
    Ok(Some(match cmd {
        // The presence probe, and the one command whose only job is to answer. Two addons in
        // this corpus use it and read it differently: `SuperCleveRoidMacros/Init.lua:274` keeps
        // only `pcall`'s own `ok`, while AlternativeClassicActionBars' `HasUnitXPSP3`
        // (`Core.lua:1645-1648`) wants `ok and result == true`.
        "nop" => one(Value::Boolean(true)),
        // `addCombatText(motion, text, r, g, b)`: one floating line over the player in the mod's
        // own text layer. Short of all five it is not the mod's call.
        "addCombatText" => {
            if args.len() < 5 {
                return Ok(None);
            }
            let motion = match sub {
                Some("crit") => 1,
                Some("downward") => 2,
                Some("arc") => 3,
                _ => 0,
            };
            let channel =
                |at: usize| (number(args.get(at)).unwrap_or(0.0).clamp(0.0, 1.0) * 255.0) as u32;
            let line = UnitXpCombatText {
                motion,
                text: word(args.get(1)).unwrap_or_default(),
                color: (channel(2) << 16) | (channel(3) << 8) | channel(4),
            };
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            // Bounded, because nothing drains it in a VM with no app behind it.
            if model.unitxp_scene && model.unitxp_combat_text.len() < 256 {
                model.unitxp_combat_text.push(line);
            }
            one(Value::Boolean(model.unitxp_scene))
        }
        // The three two-unit words take both units or are not the mod's call at all — except
        // that here a short call answers nil rather than the stock getter's number: neither name
        // is a unit token, so the getter could only answer a meaningless `0`, which is **truthy
        // in Lua**, and a two-argument `inSight` would claim line of sight.
        "distanceBetween" | "inSight" | "behind" if args.len() < 2 => one(Value::Nil),
        "distanceBetween" => one(distance_between(lua, args)),
        // `inSight(a, b)` and `behind(a, b)` answer **booleans, not the 1.12 `1`/nil flag
        // shape**: the macro conditionals compare against `true` literally
        // (`UnitXP("inSight", "player", unit) == true`). A unit is in sight of itself.
        "inSight" => one(player_anchored(lua, args, Value::Boolean(true), |r, _| {
            r.in_sight
        })),
        // `behind(A, B)` asks whether **A stands in B's rear arc** — the order its own readers
        // document: `[behind]` is "Player is behind target" and passes
        // `("behind", "player", unit)` (`Conditionals.lua:7381`). Nothing is behind itself, and
        // the mod says so with nil.
        "behind" => {
            let threshold = lua
                .app_data_ref::<Model>()
                .expect("model app_data")
                .unitxp_behind_threshold;
            one(player_anchored(lua, args, Value::Nil, |r, player_first| {
                // The feed publishes the *angle* between the subject's facing and the direction
                // to the other unit; an angle under the threshold is in front, anything else
                // behind, so a larger threshold is a smaller back arc. π/2, the default, is the
                // rear hemisphere.
                let angle = if player_first {
                    // ("behind", "player", unit): the player is at the unit's back.
                    r.player_behind_angle
                } else {
                    // ("behind", unit, "player"): the unit is at the player's back.
                    r.unit_behind_angle
                };
                angle >= threshold
            }))
        }
        // `onEvent(name)`: the mod's own hook on four game events, which this client's event
        // dispatch already delivers; the answer is whether the name is one of the four.
        "onEvent" => one(match sub {
            Some(
                "PLAYER_ENTERING_WORLD"
                | "PLAYER_LEAVING_WORLD"
                | "PLAYER_REGEN_ENABLED"
                | "PLAYER_REGEN_DISABLED",
            ) => Value::Boolean(true),
            _ => Value::Nil,
        }),
        "target" => one(target_command(
            lua,
            sub.unwrap_or_default(),
            args.get(1..).unwrap_or(&[]),
        )),
        "timer" => one(timer_command(lua, args)?),
        // `notify("taskbarIcon")` and `notify("systemSound", alias)`: ask the host window for
        // attention. Both reach the one request the platform layer has — a window-manager
        // attention hint, which a focused window ignores, as the mod's flash and sound do —
        // because there is no portable "system sound" and a client that beeps through its own
        // mixer would be lying about which sound it played. A sound alias the mod does not know
        // is `false` and asks for nothing.
        "notify" => one(match sub {
            Some("taskbarIcon") => {
                lua.app_data_mut::<Model>()
                    .expect("model app_data")
                    .attention_requests
                    .push(false);
                Value::Boolean(true)
            }
            Some("systemSound") if args.len() >= 2 => {
                let known = word(args.get(1)).is_some_and(|n| SYSTEM_SOUNDS.contains(&n.as_str()));
                if known {
                    lua.app_data_mut::<Model>()
                        .expect("model app_data")
                        .attention_requests
                        .push(true);
                }
                Value::Boolean(known)
            }
            _ => Value::Nil,
        }),
        // `debug("breakpoint")`: the mod's step-by-step Lua debugger, which this client does not
        // have. **Answering nil rather than raising** is the whole contract here: the one call
        // site in this corpus is a commented-out line kept for hand-editing
        // (`pfUI-addonskinner/skins/Clique.lua:49`), and a raise from an uncommented one would
        // take the rest of that skin with it. Any other `debug` word is not the mod's.
        "debug" => {
            if sub != Some("breakpoint") {
                return Ok(None);
            }
            one(Value::Nil)
        }
        // `modernNameplateDistance`: the mod's nameplate occlusion. Its name says distance, but
        // its own checkbox is labelled "Proper Nameplates Occlusion"
        // (`UnitXP_SP3_Addon.xml:151`) and three sibling options are gated on it, so the
        // behaviour the name buys is line-of-sight culling — the `NameplateOcclusion` CVar.
        //
        // The mod's words are `"enable"`/`"disable"` and anything else a query, answering the
        // state. The realm's own settings addon instead passes a **boolean** (and a console or a
        // macro a number), tests `local test, result = pcall(UnitXP, …)` and warns
        // "UnitXP_SP3.dll failed to execute" on a falsy result (`UnitXP_SP3_Addon.lua:108-113`):
        // those spellings set the switch and answer `true`.
        "modernNameplateDistance" => {
            fn field(s: &mut UnitXpSettings) -> &mut bool {
                &mut s.modern_nameplate_distance
            }
            let legacy = match args.first() {
                Some(Value::Boolean(b)) => Some(*b),
                Some(Value::Integer(i)) => Some(*i != 0),
                Some(Value::Number(n)) => Some(*n != 0.0),
                Some(Value::String(t)) => match t.to_str().as_deref() {
                    Ok("0") | Ok("") | Ok("false") => Some(false),
                    Ok("1") | Ok("true") => Some(true),
                    _ => None,
                },
                _ => Some(false),
            };
            one(Value::Boolean(match legacy {
                Some(on) => {
                    cvar_toggle(lua, Some(on), "NameplateOcclusion", false, field);
                    true
                }
                None => {
                    let set = match sub {
                        Some("enable") => Some(true),
                        Some("disable") => Some(false),
                        _ => None,
                    };
                    cvar_toggle(lua, set, "NameplateOcclusion", false, field)
                }
            }))
        }
        // `hideCritterNameplate`: this client's `nameplateShowCritters`, read the other way up.
        "hideCritterNameplate" => {
            let set = match sub {
                Some("enable") => Some(true),
                Some("disable") => Some(false),
                _ => None,
            };
            one(Value::Boolean(cvar_toggle(
                lua,
                set,
                "nameplateShowCritters",
                true,
                |s| &mut s.hide_critter_nameplate,
            )))
        }
        "prioritizeTargetNameplate" => {
            one(toggle(lua, sub, |s| &mut s.prioritize_target_nameplate))
        }
        "prioritizeMarkedNameplate" => {
            one(toggle(lua, sub, |s| &mut s.prioritize_marked_nameplate))
        }
        "nameplateCombatFilter" => one(toggle(lua, sub, |s| &mut s.nameplate_combat_filter)),
        "showInCombatNameplatesNearPlayer" => one(toggle(lua, sub, |s| {
            &mut s.show_in_combat_nameplates_near_player
        })),
        "cameraFollowTarget" => one(toggle(lua, sub, |s| &mut s.camera_follow_target)),
        "cameraOrganicSmooth" => one(toggle(lua, sub, |s| &mut s.camera_organic_smooth)),
        "cameraPinHeight" => one(toggle(lua, sub, |s| &mut s.camera_pin_height)),
        "hideEXPtext" => one(toggle(lua, sub, |s| &mut s.hide_exp_text)),
        // `FPScap(n)`/`backgroundFPScap(n)`: whole frames a second, 0 for uncapped, 500 at most.
        // A non-number only asks.
        "FPScap" | "backgroundFPScap" => {
            let set = number(args.first()).map(|n| if n < 1.0 { 0 } else { n.min(500.0) as u32 });
            let v = if cmd == "FPScap" {
                setting(lua, set, |s| &mut s.fps_cap)
            } else {
                setting(lua, set, |s| &mut s.background_fps_cap)
            };
            one(Value::Integer(i64::from(v)))
        }
        // The camera numbers, each `("set", n)` to move and anything else to ask. The two
        // vertical words are one number under two names with two lower bounds.
        "cameraHeight" => one(Value::Number(f64::from(setting(
            lua,
            set_number(1, 0.0, 4.0),
            |s| &mut s.camera_height,
        )))),
        "cameraVerticalDisplacement" => one(Value::Number(f64::from(setting(
            lua,
            set_number(1, -1.0, 4.0),
            |s| &mut s.camera_height,
        )))),
        "cameraHorizontalDisplacement" => one(Value::Number(f64::from(setting(
            lua,
            set_number(1, -4.0, 4.0),
            |s| &mut s.camera_horizontal,
        )))),
        "cameraPitch" => one(Value::Number(f64::from(setting(
            lua,
            set_number(1, 0.0, 0.3),
            |s| &mut s.camera_pitch,
        )))),
        // `version(<what>)`. Both answers are a claim about which **surface** is present, not a
        // version of benilla — the same reasoning `GetNampowerVersion` carries. Another word is
        // not the mod's.
        "version" => match sub {
            Some("coffTimeDateStamp") => one(Value::Integer(UNITXP_BUILD_STAMP)),
            Some("additionalInformation") => {
                one(Value::String(lua.create_string(UNITXP_BUILD_INFO)?))
            }
            _ => return Ok(None),
        },
        // `weatherAlwaysClear`: `enable`/`disable` move all three weather kinds and answer the
        // word's own truth; the six `enableRain`-style words move one and answer whether that
        // kind now shows; anything else answers the three "shows" flags, rain, snow, sandstorm.
        "weatherAlwaysClear" => {
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            let before = (
                model.unitxp.no_rain,
                model.unitxp.no_snow,
                model.unitxp.no_sandstorm,
            );
            let s = &mut model.unitxp;
            let answer = match sub {
                Some("enable") | Some("disable") => {
                    let clear = sub == Some("enable");
                    (s.no_rain, s.no_snow, s.no_sandstorm) = (clear, clear, clear);
                    one(Value::Boolean(clear))
                }
                Some("enableRain") | Some("disableRain") => {
                    s.no_rain = sub == Some("disableRain");
                    one(Value::Boolean(!s.no_rain))
                }
                Some("enableSnow") | Some("disableSnow") => {
                    s.no_snow = sub == Some("disableSnow");
                    one(Value::Boolean(!s.no_snow))
                }
                Some("enableSandstorm") | Some("disableSandstorm") => {
                    s.no_sandstorm = sub == Some("disableSandstorm");
                    one(Value::Boolean(!s.no_sandstorm))
                }
                _ => MultiValue::from_vec(vec![
                    Value::Boolean(!s.no_rain),
                    Value::Boolean(!s.no_snow),
                    Value::Boolean(!s.no_sandstorm),
                ]),
            };
            if before != (s.no_rain, s.no_snow, s.no_sandstorm) {
                model.unitxp_dirty = true;
            }
            answer
        }
        // `combatTextSP3`: every recognised word answers its value and then whether the mod's
        // text layer is drawing; an unrecognised or malformed one answers a single nil.
        "combatTextSP3" => {
            let first = match sub {
                Some("enable") | Some("disable") => {
                    let on = sub == Some("enable");
                    Value::Boolean(setting(lua, Some(on), |s| &mut s.combat_text))
                }
                Some("setFontSize") => match number(args.get(1)) {
                    Some(n) => Value::Integer(i64::from(setting(
                        lua,
                        Some(n.clamp(10.0, 100.0) as u32),
                        |s| &mut s.combat_text_font_size,
                    ))),
                    None => return Ok(Some(one(Value::Nil))),
                },
                Some("setNameplateHeight") => match number(args.get(1)) {
                    Some(n) => Value::Number(f64::from(setting(
                        lua,
                        Some(n.clamp(0.0, 256.0) as f32),
                        |s| &mut s.combat_text_nameplate_height,
                    ))),
                    None => return Ok(Some(one(Value::Nil))),
                },
                Some("setFontName") => match word(args.get(1)) {
                    Some(name) => {
                        let mut model = lua.app_data_mut::<Model>().expect("model app_data");
                        if model.unitxp.combat_text_font != name {
                            model.unitxp.combat_text_font = name.clone();
                            model.unitxp_dirty = true;
                        }
                        Value::String(lua.create_string(&name)?)
                    }
                    None => return Ok(Some(one(Value::Nil))),
                },
                // Free-form upstream, a dump of its text layer's state.
                Some("debugText") => Value::String(lua.create_string(
                    "benilla native UnitXP_SP3 compatibility: the client's own combat text layer",
                )?),
                _ => return Ok(Some(one(Value::Nil))),
            };
            MultiValue::from_vec(vec![first, scene(lua)])
        }
        // `behindThreshold("set", v)`: the back-arc half-angle, the mod's own 0..=π clamp with
        // its π/2 default, answered either way. π/2 *is* the rear hemisphere, which is what this
        // realm's server already enforces for the abilities that care — so the unset value is
        // the behaviour `behind` has without it, and a set one is honoured because the feed
        // publishes the angle rather than a verdict (`UnitReach::player_behind_angle`).
        "behindThreshold" => {
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            if let Some(v) = set_number(1, 0.0, std::f64::consts::PI) {
                model.unitxp_behind_threshold = v;
            }
            one(Value::Number(f64::from(model.unitxp_behind_threshold)))
        }
        // `performanceProfile([, "reset"])`: the mod answers a free-form string describing what
        // its detours cost. Nothing parses it, so it stays a plain, honest sentence.
        "performanceProfile" => one(Value::String(lua.create_string(
            "benilla native UnitXP_SP3 compatibility: no detours, no injected profiler",
        )?)),
        // `gameLocale(…)`: the client locale as the mod numbers it.
        "gameLocale" => {
            let tag: Option<String> =
                match lua.globals().get::<Option<mlua::Function>>("GetLocale")? {
                    Some(f) => f.call(())?,
                    None => None,
                };
            let index = tag
                .and_then(|t| LOCALES.iter().position(|l| *l == t))
                .unwrap_or(0);
            one(Value::Integer(index as i64))
        }
        // `screenshot("perfect")` asks for lossless PNG screenshots and answers 1; any other
        // word goes back to JPEG and answers 0.
        "screenshot" => {
            let png = setting(lua, Some(sub == Some("perfect")), |s| &mut s.screenshot_png);
            one(Value::Integer(i64::from(png)))
        }
        _ => return Ok(vanilla1121(lua, cmd, args)?.map(one)),
    }))
}

pub(in crate::script) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.globals().set(
        "UnitXP",
        lua.create_function(|lua, args: Variadic<Value>| {
            let Some(first) = word(args.first()) else {
                return Ok(one(Value::Integer(0)));
            };
            // The mod's gate: only a call with a second argument is ever its own, which is what
            // keeps the stock one-argument `UnitXP("target")` the target's experience.
            if args.len() >= 2 {
                if let Some(answer) = command(lua, &first, &args[1..])? {
                    return Ok(answer);
                }
            }
            Ok(one(Value::Integer(stock_unit_xp(lua, &first))))
        })?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::script::SelectionRequest;
    use std::collections::HashMap;

    fn unit(guid: u64, x: f32) -> UnitState {
        UnitState {
            exists: true,
            guid,
            health: 100,
            max_health: 100,
            can_attack: true,
            position: Some((x, 0.0, 0.0)),
            ..Default::default()
        }
    }

    fn reach() -> UnitReach {
        UnitReach {
            dist_sq: 0.0,
            inspectable: false,
            in_sight: false,
            player_behind_angle: 0.0,
            unit_behind_angle: 0.0,
            facing: 0.0,
            speed: 0.0,
            run_speed: 0.0,
            swim_speed: 0.0,
        }
    }

    fn seen(unit: UnitState) -> UnitXpCandidate {
        UnitXpCandidate {
            unit,
            in_sight: true,
            view_angle: 0.0,
        }
    }

    fn script() -> UiScript {
        let mut s = UiScript::new().unwrap();
        s.set_unit(
            "player",
            Some(UnitState {
                is_player: true,
                ..unit(1, 0.0)
            }),
        );
        s
    }

    fn target_guid(s: &mut UiScript) -> Option<u64> {
        match s.take_selection_requests().last() {
            Some(SelectionRequest::ByGuid(g)) => Some(*g),
            _ => None,
        }
    }

    #[test]
    fn the_gate_is_two_arguments_and_everything_else_is_the_stock_getter() {
        let mut s = script();
        s.set_player_xp(1234, 5000);
        assert_eq!(s.eval::<i64>(r#"return UnitXP("player")"#).unwrap(), 1234);
        assert_eq!(s.eval::<i64>(r#"return UnitXP("target")"#).unwrap(), 0);
        // One argument is never the mod's, whatever the word.
        assert_eq!(s.eval::<i64>(r#"return UnitXP("nop")"#).unwrap(), 0);
        assert!(s
            .eval::<bool>(r#"return UnitXP("nop", "nop") == true"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return UnitXP("nop", 1) == true"#)
            .unwrap());
        // A word the mod does not have falls through as well.
        assert_eq!(
            s.eval::<i64>(r#"return UnitXP("unknownCommand", 1)"#)
                .unwrap(),
            0
        );
        assert_eq!(s.eval::<i64>(r#"return UnitXP()"#).unwrap(), 0);
    }

    #[test]
    fn target_answers_false_until_the_pool_is_published_and_latches_the_ask() {
        let s = script();
        assert!(!s.unitxp_scan_asked());
        assert!(s
            .eval::<bool>(r#"return UnitXP("target", "nearestEnemy") == false"#)
            .unwrap());
        assert!(s.unitxp_scan_asked());
        assert!(s
            .eval::<bool>(r#"return UnitXP("target", "noSuchMode") == nil"#)
            .unwrap());
    }

    #[test]
    fn nearest_most_hp_and_the_shared_filter() {
        let mut s = script();
        let mut big = unit(30, 30.0);
        big.health = 900;
        let mut dead = unit(31, 2.0);
        dead.dead = true;
        let mut critter = unit(32, 3.0);
        critter.creature_type_id = Some(8);
        let mut pet = unit(33, 4.0);
        pet.player_controlled = true;
        let hidden = UnitXpCandidate {
            in_sight: false,
            ..seen(unit(34, 5.0))
        };
        let aside = UnitXpCandidate {
            view_angle: 1.0,
            ..seen(unit(35, 6.0))
        };
        s.set_unitxp_scan(vec![
            seen(big),
            seen(dead),
            seen(critter),
            seen(pet),
            hidden,
            aside,
            seen(unit(20, 20.0)),
            seen(unit(50, 50.0)),
        ]);
        assert!(s
            .eval::<bool>(r#"return UnitXP("target", "nearestEnemy")"#)
            .unwrap());
        assert_eq!(target_guid(&mut s), Some(20));
        // The pick is readable on the next line.
        assert!(s
            .eval::<bool>(r#"return UnitExists("target") == 1"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return UnitXP("target", "mostHP")"#)
            .unwrap());
        assert_eq!(target_guid(&mut s), Some(30));
        // A wider cone divisor is a narrower cone; a narrower one lets the unit at 1 rad in.
        assert_eq!(
            s.eval::<f64>(r#"return UnitXP("target", "rangeCone")"#)
                .unwrap() as f32,
            2.2
        );
        assert_eq!(
            s.eval::<f64>(r#"return UnitXP("target", "rangeCone", 1.5)"#)
                .unwrap() as f32,
            2.2
        );
        assert_eq!(
            s.eval::<f64>(r#"return UnitXP("target", "rangeCone", 2)"#)
                .unwrap(),
            2.0
        );
    }

    #[test]
    fn the_in_combat_filter_drops_idle_creatures_while_the_player_fights() {
        let mut s = UiScript::new().unwrap();
        s.set_unit(
            "player",
            Some(UnitState {
                is_player: true,
                in_combat: true,
                ..unit(1, 0.0)
            }),
        );
        let mut fighting = unit(9, 30.0);
        fighting.in_combat = true;
        s.set_unitxp_scan(vec![seen(unit(5, 5.0)), seen(fighting)]);
        assert!(s
            .eval::<bool>(r#"return UnitXP("target", "nearestEnemy")"#)
            .unwrap());
        assert_eq!(target_guid(&mut s), Some(9));
        assert!(s
            .eval::<bool>(r#"return UnitXP("target", "disableInCombatFilter") == false"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return UnitXP("target", "nearestEnemy")"#)
            .unwrap());
        assert_eq!(target_guid(&mut s), Some(5));
        assert!(s
            .eval::<bool>(r#"return UnitXP("target", "enableInCombatFilter") == true"#)
            .unwrap());
    }

    #[test]
    fn the_cycle_walks_guid_order_inside_one_lua_frame() {
        let mut s = script();
        s.set_unitxp_scan(vec![
            seen(unit(12, 30.0)),
            seen(unit(10, 20.0)),
            seen(unit(11, 10.0)),
            seen(unit(13, 55.0)),
        ]);
        // No target: the nearest inside the far range. Then ascending GUIDs, wrapping, with the
        // unit beyond the far range never visited.
        let walked: String = s
            .eval(
                r#"local seen = {}
                   for i = 1, 5 do
                     assert(UnitXP("target", "nextEnemyInCycle") == true)
                     local _, guid = UnitExists("target")
                     table.insert(seen, guid)
                   end
                   return table.concat(seen, " ")"#,
            )
            .unwrap();
        assert_eq!(
            walked,
            "0x000000000000000B 0x000000000000000C 0x000000000000000A 0x000000000000000B 0x000000000000000C"
        );
        assert!(s
            .eval::<bool>(r#"return UnitXP("target", "previousEnemyInCycle")"#)
            .unwrap());
        assert_eq!(target_guid(&mut s), Some(11));
        // The far range moves only inside (25, 61).
        assert_eq!(
            s.eval::<f64>(r#"return UnitXP("target", "farRange")"#)
                .unwrap(),
            41.0
        );
        assert_eq!(
            s.eval::<f64>(r#"return UnitXP("target", "farRange", 20)"#)
                .unwrap(),
            41.0
        );
        assert_eq!(
            s.eval::<f64>(r#"return UnitXP("target", "farRange", 60)"#)
                .unwrap(),
            60.0
        );
    }

    #[test]
    fn the_banded_cycle_stays_in_the_nearest_band_that_has_anyone() {
        let mut s = script();
        s.set_unit("target", Some(unit(40, 4.0)));
        s.set_unitxp_scan(vec![
            seen(unit(40, 4.0)),
            seen(unit(41, 6.0)),
            seen(unit(42, 15.0)),
            seen(unit(43, 35.0)),
        ]);
        assert!(s
            .eval::<bool>(r#"return UnitXP("target", "nextEnemyConsideringDistance")"#)
            .unwrap());
        assert_eq!(target_guid(&mut s), Some(41));
        assert!(s
            .eval::<bool>(r#"return UnitXP("target", "nextEnemyConsideringDistance")"#)
            .unwrap());
        assert_eq!(target_guid(&mut s), Some(40));
        // With nobody close, the middle band's nearest three are the cycle.
        s.set_unitxp_scan(vec![
            seen(unit(42, 15.0)),
            seen(unit(44, 16.0)),
            seen(unit(45, 17.0)),
            seen(unit(46, 18.0)),
            seen(unit(43, 35.0)),
        ]);
        s.set_unit("target", Some(unit(45, 17.0)));
        s.tick(0.0);
        assert!(s
            .eval::<bool>(r#"return UnitXP("target", "previousEnemyConsideringDistance")"#)
            .unwrap());
        assert_eq!(target_guid(&mut s), Some(44));
    }

    #[test]
    fn the_mark_cycle_follows_the_order_string() {
        let mut s = script();
        // Before any pool it rides the app's own mark walk.
        assert!(s
            .eval::<bool>(r#"return UnitXP("target", "nextMarkedEnemyInCycle") == true"#)
            .unwrap());
        assert_eq!(
            s.take_selection_requests(),
            vec![SelectionRequest::MarkCycle { forward: true }]
        );
        let marked = |guid, mark| {
            let mut u = unit(guid, 10.0);
            u.raid_target = mark;
            // Marks are cycled through walls.
            UnitXpCandidate {
                in_sight: false,
                ..seen(u)
            }
        };
        s.set_unitxp_scan(vec![
            marked(60, 1),
            marked(61, 8),
            marked(62, 4),
            seen(unit(63, 5.0)),
        ]);
        // Skull first by default.
        assert!(s
            .eval::<bool>(r#"return UnitXP("target", "nextMarkedEnemyInCycle")"#)
            .unwrap());
        assert_eq!(target_guid(&mut s), Some(61));
        assert!(s
            .eval::<bool>(r#"return UnitXP("target", "nextMarkedEnemyInCycle")"#)
            .unwrap());
        assert_eq!(target_guid(&mut s), Some(62));
        // An order naming only star and triangle leaves the skull out.
        assert!(s
            .eval::<bool>(r#"return UnitXP("target", "nextMarkedEnemyInCycle", "14")"#)
            .unwrap());
        assert_eq!(target_guid(&mut s), Some(60));
        assert!(s
            .eval::<bool>(r#"return UnitXP("target", "previousMarkedEnemyInCycle", "14")"#)
            .unwrap());
        assert_eq!(target_guid(&mut s), Some(62));
        s.set_unitxp_scan(vec![seen(unit(63, 5.0))]);
        assert!(s
            .eval::<bool>(r#"return UnitXP("target", "nextMarkedEnemyInCycle") == false"#)
            .unwrap());
    }

    #[test]
    fn world_boss_takes_the_nearest_then_steps() {
        let mut s = script();
        let boss = |guid, x| {
            let mut u = unit(guid, x);
            u.rank = 3;
            UnitXpCandidate {
                in_sight: false,
                ..seen(u)
            }
        };
        s.set_unitxp_scan(vec![boss(70, 90.0), boss(71, 60.0), seen(unit(72, 5.0))]);
        assert!(s
            .eval::<bool>(r#"return UnitXP("target", "worldBoss")"#)
            .unwrap());
        assert_eq!(target_guid(&mut s), Some(71));
        assert!(s
            .eval::<bool>(r#"return UnitXP("target", "worldBoss")"#)
            .unwrap());
        assert_eq!(target_guid(&mut s), Some(70));
    }

    #[test]
    fn distance_between_meters() {
        let mut s = script();
        let mut mob = unit(2, 10.0);
        mob.combat_reach = 2.0;
        mob.bounding_radius = 0.5;
        s.set_unit("target", Some(mob));
        s.set_unit(
            "player",
            Some(UnitState {
                is_player: true,
                combat_reach: 1.5,
                bounding_radius: 0.25,
                ..unit(1, 0.0)
            }),
        );
        let d = |s: &mut UiScript, tail: &str| {
            s.eval::<f64>(&format!(
                r#"return UnitXP("distanceBetween", "player", "target"{tail})"#
            ))
            .unwrap()
        };
        assert_eq!(d(&mut s, ""), 6.5);
        assert_eq!(d(&mut s, r#", "ranged""#), 6.5);
        assert_eq!(d(&mut s, r#", "Gaussian""#), 10.0);
        assert_eq!(d(&mut s, r#", "AoE""#), 8.0);
        assert_eq!(d(&mut s, r#", "chains""#), 9.25);
        // 10 − max(5, 1.5 + 2 + 4/3).
        assert!((d(&mut s, r#", "meleeAutoAttack""#) - 5.0).abs() < 1e-6);
        assert_eq!(
            s.eval::<f64>(r#"return UnitXP("distanceBetween", "target", "target")"#)
                .unwrap(),
            0.0
        );
        assert!(s
            .eval::<bool>(r#"return UnitXP("distanceBetween", "player", "nobody") == nil"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return UnitXP("distanceBetween", "player") == nil"#)
            .unwrap());
    }

    #[test]
    fn distance_between_falls_back_to_the_measured_reach() {
        let mut s = UiScript::new().unwrap();
        s.set_unit(
            "target",
            Some(UnitState {
                exists: true,
                guid: 2,
                ..Default::default()
            }),
        );
        s.set_unit_reach(HashMap::from([(
            "target".to_string(),
            UnitReach {
                dist_sq: 100.0,
                ..reach()
            },
        )]));
        assert_eq!(
            s.eval::<f64>(r#"return UnitXP("distanceBetween", "player", "target")"#)
                .unwrap(),
            10.0
        );
        assert_eq!(
            s.eval::<f64>(r#"return UnitXP("distanceBetween", "target", "player")"#)
                .unwrap(),
            10.0
        );
    }

    #[test]
    fn insight_and_behind_are_booleans_or_nil() {
        let mut s = script();
        s.set_unit("target", Some(unit(2, 5.0)));
        s.set_unit_reach(HashMap::from([(
            "target".to_string(),
            UnitReach {
                dist_sq: 25.0,
                in_sight: true,
                player_behind_angle: 3.0,
                unit_behind_angle: 0.2,
                ..reach()
            },
        )]));
        assert!(s
            .eval::<bool>(r#"return UnitXP("inSight", "player", "target") == true"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return UnitXP("inSight", "target", "player") == true"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return UnitXP("inSight", "target", "target") == true"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return UnitXP("inSight", "player", "focus") == nil"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return UnitXP("inSight", "player") == nil"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return UnitXP("behind", "player", "target") == true"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return UnitXP("behind", "target", "player") == false"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return UnitXP("behind", "target", "target") == nil"#)
            .unwrap());
        // A back arc narrowed past the measured angle.
        assert_eq!(
            s.eval::<f64>(r#"return UnitXP("behindThreshold", "set", 9)"#)
                .unwrap() as f32,
            std::f32::consts::PI
        );
        assert!(s
            .eval::<bool>(r#"return UnitXP("behind", "player", "target") == false"#)
            .unwrap());
        assert!(
            (s.eval::<f64>(r#"return UnitXP("behindThreshold", "get")"#)
                .unwrap()
                - std::f64::consts::PI)
                .abs()
                < 1e-6
        );
    }

    #[test]
    fn timer_ids_count_from_one_and_disarm_reports() {
        let mut s = script();
        s.run(r#"fired = 0 function OnT(id) fired = fired + 1 last = id end"#)
            .unwrap();
        assert_eq!(
            s.eval::<i64>(r#"return UnitXP("timer", "arm", 100, 0, "OnT")"#)
                .unwrap(),
            1
        );
        assert_eq!(
            s.eval::<i64>(r#"return UnitXP("timer", "arm", "100", 50, "OnT")"#)
                .unwrap(),
            2
        );
        assert_eq!(
            s.eval::<i64>(r#"return UnitXP("timer", "size")"#).unwrap(),
            2
        );
        assert!(s
            .eval::<bool>(r#"return UnitXP("timer", "arm", 100, 0) == nil"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return UnitXP("timer", "arm", "x", 0, "OnT") == nil"#)
            .unwrap());
        s.tick(0.2);
        assert!(s.eval::<i64>("return fired").unwrap() >= 2);
        // The one-shot is spent; the repeater is live.
        assert!(s
            .eval::<bool>(r#"return UnitXP("timer", "disarm", 1) == false"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return UnitXP("timer", "disarm", 2) == true"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return UnitXP("timer", "disarm", 2) == false"#)
            .unwrap());
        assert_eq!(
            s.eval::<i64>(r#"return UnitXP("timer", "size")"#).unwrap(),
            0
        );
        assert!(s
            .eval::<bool>(r#"return UnitXP("timer", "nope") == nil"#)
            .unwrap());
    }

    #[test]
    fn notify_on_event_and_debug() {
        let mut s = script();
        assert!(s
            .eval::<bool>(r#"return UnitXP("notify", "taskbarIcon") == true"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return UnitXP("notify", "systemSound", "SystemHand") == true"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return UnitXP("notify", "systemSound", "Bell") == false"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return UnitXP("notify", "systemSound") == nil"#)
            .unwrap());
        assert_eq!(s.take_attention_requests(), vec![false, true]);
        assert!(s
            .eval::<bool>(r#"return UnitXP("onEvent", "PLAYER_REGEN_DISABLED") == true"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return UnitXP("onEvent", "UNIT_HEALTH") == nil"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return UnitXP("debug", "breakpoint") == nil"#)
            .unwrap());
    }

    #[test]
    fn switches_answer_their_state_and_flag_the_app() {
        let mut s = script();
        assert_eq!(s.take_unitxp_settings(), None);
        for (word, default) in [
            ("prioritizeTargetNameplate", true),
            ("prioritizeMarkedNameplate", true),
            ("nameplateCombatFilter", false),
            ("showInCombatNameplatesNearPlayer", true),
            ("cameraFollowTarget", false),
            ("cameraOrganicSmooth", true),
            ("cameraPinHeight", false),
            ("hideEXPtext", false),
            ("hideCritterNameplate", true),
        ] {
            let ask = |s: &mut UiScript, sub: &str| {
                s.eval::<bool>(&format!(r#"return UnitXP("{word}", "{sub}")"#))
                    .unwrap()
            };
            assert_eq!(ask(&mut s, "query"), default, "{word}");
            assert!(ask(&mut s, "enable"), "{word}");
            assert!(!ask(&mut s, "disable"), "{word}");
            assert!(!ask(&mut s, "query"), "{word}");
        }
        let now = s
            .take_unitxp_settings()
            .expect("a moved switch is reported");
        assert!(!now.camera_organic_smooth && !now.hide_exp_text);
        assert_eq!(s.take_unitxp_settings(), None);
    }

    #[test]
    fn the_nameplate_words_are_the_cvars_where_registered() {
        let s = script();
        s.register_cvars([("NameplateOcclusion", "0"), ("nameplateShowCritters", "1")]);
        // The realm addon's boolean spelling answers true whichever way it sets.
        assert!(s
            .eval::<bool>(r#"return UnitXP("modernNameplateDistance", true) == true"#)
            .unwrap());
        assert_eq!(
            s.eval::<String>(r#"return GetCVar("NameplateOcclusion")"#)
                .unwrap(),
            "1"
        );
        assert!(s
            .eval::<bool>(r#"return UnitXP("modernNameplateDistance", false) == true"#)
            .unwrap());
        assert_eq!(
            s.eval::<String>(r#"return GetCVar("NameplateOcclusion")"#)
                .unwrap(),
            "0"
        );
        // The mod's own words answer the state.
        assert!(s
            .eval::<bool>(r#"return UnitXP("modernNameplateDistance", "enable") == true"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return UnitXP("modernNameplateDistance", "disable") == false"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return UnitXP("modernNameplateDistance", "query") == false"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return UnitXP("hideCritterNameplate", "query") == false"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return UnitXP("hideCritterNameplate", "enable") == true"#)
            .unwrap());
        assert_eq!(
            s.eval::<String>(r#"return GetCVar("nameplateShowCritters")"#)
                .unwrap(),
            "0"
        );
    }

    #[test]
    fn clamped_numbers() {
        let mut s = script();
        assert_eq!(
            s.eval::<i64>(r#"return UnitXP("FPScap", 900)"#).unwrap(),
            500
        );
        assert_eq!(
            s.eval::<i64>(r#"return UnitXP("FPScap", "query")"#)
                .unwrap(),
            500
        );
        assert_eq!(
            s.eval::<i64>(r#"return UnitXP("backgroundFPScap", 0.5)"#)
                .unwrap(),
            0
        );
        assert_eq!(
            s.eval::<i64>(r#"return UnitXP("backgroundFPScap", 30)"#)
                .unwrap(),
            30
        );
        assert_eq!(
            s.eval::<f64>(r#"return UnitXP("cameraHeight", "set", 9)"#)
                .unwrap(),
            4.0
        );
        assert_eq!(
            s.eval::<f64>(r#"return UnitXP("cameraVerticalDisplacement", "get")"#)
                .unwrap(),
            4.0
        );
        assert_eq!(
            s.eval::<f64>(r#"return UnitXP("cameraVerticalDisplacement", "set", -3)"#)
                .unwrap(),
            -1.0
        );
        assert_eq!(
            s.eval::<f64>(r#"return UnitXP("cameraHorizontalDisplacement", "set", -9)"#)
                .unwrap(),
            -4.0
        );
        assert!(
            (s.eval::<f64>(r#"return UnitXP("cameraPitch", "set", 1)"#)
                .unwrap()
                - 0.3)
                .abs()
                < 1e-6
        );
        let now = s.take_unitxp_settings().unwrap();
        assert_eq!((now.fps_cap, now.background_fps_cap), (500, 30));
        assert_eq!(
            s.eval::<i64>(r#"return UnitXP("screenshot", "perfect")"#)
                .unwrap(),
            1
        );
        assert_eq!(
            s.eval::<i64>(r#"return UnitXP("screenshot", "jpeg")"#)
                .unwrap(),
            0
        );
        assert_eq!(
            s.eval::<i64>(r#"return UnitXP("gameLocale", "get")"#)
                .unwrap(),
            0
        );
    }

    #[test]
    fn weather_always_clear() {
        let mut s = script();
        assert!(s
            .eval::<bool>(
                r#"local a, b, c = UnitXP("weatherAlwaysClear", "query")
                   return a == true and b == true and c == true"#
            )
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return UnitXP("weatherAlwaysClear", "disableSnow") == false"#)
            .unwrap());
        assert!(s
            .eval::<bool>(
                r#"local a, b, c = UnitXP("weatherAlwaysClear", "query")
                   return a == true and b == false and c == true"#
            )
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return UnitXP("weatherAlwaysClear", "enable") == true"#)
            .unwrap());
        let now = s.take_unitxp_settings().unwrap();
        assert!(now.no_rain && now.no_snow && now.no_sandstorm);
        assert!(s
            .eval::<bool>(r#"return UnitXP("weatherAlwaysClear", "enableRain") == true"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return UnitXP("weatherAlwaysClear", "disable") == false"#)
            .unwrap());
    }

    #[test]
    fn combat_text_words() {
        let mut s = script();
        assert!(s
            .eval::<bool>(
                r#"local a, b = UnitXP("combatTextSP3", "setFontSize", 500)
                   return a == 100 and b == false"#
            )
            .unwrap());
        assert!(s
            .eval::<bool>(
                r#"local a, b = UnitXP("combatTextSP3", "enable")
                   return a == true and b == false"#
            )
            .unwrap());
        assert!(s
            .eval::<bool>(
                r#"local a, b = UnitXP("combatTextSP3", "setFontName", "Fonts\\FRIZQT__.TTF")
                   return a == "Fonts\\FRIZQT__.TTF" and b == false"#
            )
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return UnitXP("combatTextSP3", "setFontSize") == nil"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return UnitXP("combatTextSP3", "nope") == nil"#)
            .unwrap());
        // With no app drawing, a line is refused and says so.
        assert!(s
            .eval::<bool>(r#"return UnitXP("addCombatText", "crit", "hi", 1, 0, 0) == false"#)
            .unwrap());
        assert!(s.take_unitxp_combat_text().is_empty());
        s.set_unitxp_scene(true);
        assert!(s
            .eval::<bool>(r#"return UnitXP("addCombatText", "crit", "hi", 1, 0.5, 0) == true"#)
            .unwrap());
        assert_eq!(
            s.take_unitxp_combat_text(),
            vec![UnitXpCombatText {
                motion: 1,
                text: "hi".into(),
                color: 0xFF7F00,
            }]
        );
    }

    #[test]
    fn version_and_the_vanilla1121_extras() {
        let mut s = script();
        s.set_unit(
            "target",
            Some(UnitState {
                in_combat: true,
                reaction: 2,
                ..unit(2, 3.0)
            }),
        );
        assert_eq!(
            s.eval::<i64>(r#"return UnitXP("version", "coffTimeDateStamp")"#)
                .unwrap(),
            UNITXP_BUILD_STAMP
        );
        assert!(s
            .eval::<bool>(r#"return type(UnitXP("version", "additionalInformation")) == "string""#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return type(UnitXP("performanceProfile", "reset")) == "string""#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return UnitXP("inCombat", "target") == true"#)
            .unwrap());
        assert_eq!(
            s.eval::<i64>(r#"return UnitXP("getReaction", "target")"#)
                .unwrap(),
            2
        );
        assert_eq!(
            s.eval::<f64>(r#"return UnitXP("getUnitPosition", "target")[1]"#)
                .unwrap(),
            3.0
        );
    }

    #[test]
    fn raw_guid_asks_are_reported_and_answered() {
        let mut s = script();
        assert!(s
            .eval::<bool>(r#"return UnitExists("0x00000000000000AB") == nil"#)
            .unwrap());
        let (asks, marks) = s.guid_asks();
        assert_eq!(asks, vec![0xAB]);
        assert!(!marks);
        s.set_guid_units(
            HashMap::from([(
                0xAB,
                UnitState {
                    name: Some("Asked".into()),
                    ..unit(0xAB, 7.0)
                },
            )]),
            HashMap::from([(
                0xAB,
                UnitReach {
                    dist_sq: 49.0,
                    in_sight: true,
                    ..reach()
                },
            )]),
        );
        assert_eq!(
            s.eval::<String>(r#"return UnitName("0x00000000000000AB")"#)
                .unwrap(),
            "Asked"
        );
        assert_eq!(
            s.eval::<String>(r#"return UnitName("0x000000AB")"#)
                .unwrap(),
            "Asked"
        );
        assert!(s
            .eval::<bool>(r#"return UnitXP("inSight", "player", "0x000000AB") == true"#)
            .unwrap());
        assert_eq!(
            s.eval::<f64>(r#"return UnitXP("distanceBetween", "player", "0x000000AB")"#)
                .unwrap(),
            7.0
        );
        s.run(r#"UnitExists("mark8")"#).unwrap();
        assert!(s.guid_asks().1);
    }
}
