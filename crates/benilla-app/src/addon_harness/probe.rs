//! The read-back probe: load one addon as the survey does, drive the session start, then run
//! the caller's Lua, cursor moves and ticks against the VM left standing.
//!
//! The registry and installed set are built from the whole folder, as the survey builds them:
//! against a registry of one, AceAddon and AceLibrary find no dependencies. It reads the state
//! after `PLAYER_ENTERING_WORLD` and the ticks, before the render and use probes touch the VM.
//! An eval can mutate the VM, so a probe is a debugger; the survey is the measurement.

use std::collections::BTreeSet;
use std::path::Path;

use benilla_ui::script::UiScript;
use benilla_ui::toc::Toc;

/// One addon, loaded and asked.
#[derive(Debug, Clone, Default)]
pub struct ProbeOutcome {
    pub name: String,
    /// Load-time failures, verbatim, as [`super::AddonReport::errors`] carries them.
    pub load_errors: Vec<String>,
    /// What its handlers raised while the session start was driven.
    pub session_errors: Vec<String>,
    /// `(chunk, answer)` per step in order; an answer is `= <value>` or `ERROR: <message>`, and a
    /// raise does not stop the steps after it.
    pub answers: Vec<(String, String)>,
}

/// Wrap a chunk in `pcall` + `tostring` so a raise comes back as a value; only the first result
/// is returned, so the wrapper needs nothing beyond Lua 5.0.
fn wrapped(chunk: &str) -> String {
    format!(
        "local __ok, __v = pcall(function() {chunk} end)\n\
         if __ok then return \"= \" .. tostring(__v) else return \"ERROR: \" .. tostring(__v) end"
    )
}

/// One step of a probe run. Much addon state is hover-driven, so moves interleave with reads.
#[derive(Debug, Clone)]
pub enum Step {
    /// Lua to evaluate against the VM as it stands.
    Eval(String),
    /// Move the cursor to `(x, y)` in UI units (y-up from the bottom-left), firing the real
    /// `OnLeave`/`OnEnter` pair as [`UiScript::mouse_move`] does for the app.
    Mouse(f32, f32),
    /// Press and release a mouse button at `(x, y)`, through the hit-test the app uses.
    ///
    /// Calling a frame's `OnClick` by hand answers "does this handler raise"; it cannot answer
    /// "does a click reach this frame", which is a different question and the one that matters
    /// for a map whose whole surface is one button. Drives [`UiScript::mouse_button`] down then
    /// up, so capture, `OnMouseDown`/`OnMouseUp` and the click dispatch all run as they do live.
    Click(f32, f32, String),
    /// Press at `(x1, y1)`, move to `(x2, y2)` in steps, release. A pan is the interaction a
    /// stitched map lives on and it cannot be driven by `OnClick`: the drag is a press, a run of
    /// moves while captured, and a release, and only the moves carry the delta.
    Drag(f32, f32, f32, f32),
    /// Turn the wheel at `(x, y)`, through the same hit-test. A canvas addon takes the wheel on
    /// whichever frame is topmost under the cursor, so asking a controller to zoom is not the
    /// same as turning the wheel over it.
    Wheel(f32, f32, f32),
    /// Advance one `OnUpdate` frame of `secs`; the answer is what the tick raised, or `no errors`.
    Tick(f32),
    /// Fire a global event into the VM, as the app's own feeds do. The answer is what the
    /// handlers raised, plus how many of them answered by reselecting the world map — which
    /// turns "did this event reach the addon that acts on it" into something a probe can see
    /// without the app, the server or a player walking across a border.
    Fire(String),
    /// Seat `n` live nameplates on the `WorldFrame`, as `vplates.rs` does every frame, and report
    /// how many of them a plate addon has taken over.
    ///
    /// A nameplate addon is the one kind the rest of this harness cannot see working: it finds
    /// its subject by walking `WorldFrame:GetChildren()` for a `Button` whose first region carries
    /// `Interface\Tooltips\Nameplate-Border` (pfUI's own 1.12 path and UnitPlates' both), and
    /// with no plates seated that walk finds nothing, the addon does nothing, and the survey
    /// reports a clean load with an empty screen. The count of taken-over plates is the whole
    /// answer: 0 against a non-zero seat is the addon failing to recognise ours.
    Plates(u32),
}

/// The census [`Step::Plates`] reads back: how many plates are on the `WorldFrame`, and how many
/// of those an addon has hung something on.
///
/// A plate is counted as a `Button` child of the `WorldFrame`, which is what the reference's
/// `CGNamePlateFrame` is and the only kind of Button that is ever parented there — not by its
/// border texture, because taking a plate over usually means blanking that texture (UnitPlates'
/// `borderRegion:SetTexture(nil)`), and a census that stopped counting the plates an addon had
/// adopted would read as a failure at exactly the moment of success.
///
/// "Decorated" is a second child: the engine gives a plate exactly one (its health bar), so
/// anything past that is an addon's, and every `WorldFrame`-scanning plate addon works by
/// parenting its own frame to the plate it adopts.
const PLATE_CENSUS: &str = r#"
local found, taken = 0, 0
local kids = {WorldFrame:GetChildren()}
for i = 1, table.getn(kids) do
    local f = kids[i]
    if f and f.GetObjectType and f:GetObjectType() == "Button" then
        found = found + 1
        if f:GetNumChildren() > 1 then
            taken = taken + 1
        end
    end
end
return found, taken
"#;

/// The plate geometry the app feeds, in FrameXML units: `vplates.rs`'s own numbers at a 1.0 UI
/// scale. Only the shape matters to an addon, not the exact sizes.
const PLATE_GEOMETRY: benilla_ui::script::PlateGeometry = benilla_ui::script::PlateGeometry {
    width: 110.0,
    height: 36.0,
    bar_off_x: 4.0,
    bar_off_y: 4.0,
    bar_width: 102.0,
    bar_height: 10.0,
    level_off_x: 4.0,
    level_off_y: 4.0,
    skull_size: 14.0,
    raid_size: 20.0,
    name_height: 10.0,
    level_height: 9.0,
    shadow_offset: 1.0,
};

/// `n` plates spread across the screen with a unit each, the per-frame feed `vplates.rs` builds.
fn plate_feeds(n: u32) -> Vec<benilla_ui::script::PlateFeed> {
    (1..=n)
        .map(|i| {
            let key = 0x3000 + u64::from(i);
            benilla_ui::script::PlateFeed {
                state: benilla_ui::script::PlateState {
                    key,
                    top_centre: (
                        200.0 + f32::from(u16::try_from(i).unwrap_or(1)) * 60.0,
                        500.0,
                    ),
                    health: 2400.0,
                    max_health: 3000.0,
                    bar_colour: [1.0, 0.0, 0.0],
                    name: format!("Probe Target {i}"),
                    level: Some(58),
                    skull: false,
                    level_colour: [1.0, 1.0, 1.0],
                    raid_icon: None,
                    alpha: 1.0,
                    lit: false,
                    hovered: false,
                },
                unit: benilla_ui::script::UnitState {
                    exists: true,
                    has_object: true,
                    name: Some(format!("Probe Target {i}")),
                    health: 2400,
                    max_health: 3000,
                    level: 58,
                    guid: key,
                    ..Default::default()
                },
                unit_target: None,
            }
        })
        .collect()
}

/// Load `name` out of `root` the way the survey does, drive the session start, then run each
/// [`Step`] against the VM that is left; `None` when the folder has no manifest.
pub fn probe(root: &Path, name: &str, steps: &[Step]) -> Option<ProbeOutcome> {
    let toc_path = super::manifest_path(root, name)?;
    // Decoded: a cp1252 manifest read as UTF-8 parses as an empty toc and a false clean pass.
    let toc = Toc::parse(&benilla_ui::source::decode(
        &std::fs::read(&toc_path).unwrap_or_default(),
    ));

    let (_, installed, registry) = super::corpus(root);

    let mut script = match UiScript::new() {
        Ok(s) => s,
        Err(e) => {
            return Some(ProbeOutcome {
                name: name.to_string(),
                load_errors: vec![format!("VM: {e}")],
                ..Default::default()
            })
        }
    };
    script.set_instruction_budget(super::ADDON_INSTRUCTION_BUDGET);
    script.set_screen_size(1024.0, 768.0);
    // No saved-variable roots, so a probe never touches a player's saved variables; the AddOns
    // root is passed as the survey passes it, so `LoadAddOn` resolves.
    script.register_addons(registry, Some(root.to_path_buf()), None, None);
    super::seat_a_session(&mut script);
    let _ = crate::ui_script::load_default_ui(&script);

    let mut dep_order: Vec<super::LoadedDep> = Vec::new();
    super::load_dependencies(
        &mut script,
        root,
        &toc,
        &installed,
        &mut BTreeSet::new(),
        &mut dep_order,
    );

    let load_errors = super::load_addon_files(&mut script, root, name, &toc).errors;
    // The registry must agree with the VM, or `IsAddOnLoaded` answers for another session; the
    // dependency chain stamped itself as it loaded.
    script.mark_addon_loaded(name);
    let session_errors = super::drive_session_start(&mut script, name, &installed);

    let answers = run_steps(&mut script, steps);

    Some(ProbeOutcome {
        name: name.to_string(),
        load_errors,
        session_errors,
        answers,
    })
}

/// The whole folder in one VM, as a client loads it, then asked — with the named character's own
/// saved variables, because an interaction between two addons is what a single-addon probe cannot
/// see and a player's config is half of what decides it.
pub fn probe_all(
    root: &Path,
    saved: Option<(&str, &str)>,
    screen: (f32, f32),
    steps: &[Step],
) -> ProbeOutcome {
    let (account, character) = match saved {
        Some((realm, char_name)) => (
            crate::local_state::addon_saved_account_dir(),
            crate::local_state::addon_saved_character_dir(realm, char_name),
        ),
        None => (None, None),
    };
    let Some(mut walk) = super::together::walk_folder(root, account, character, screen) else {
        return ProbeOutcome {
            name: "the whole folder".into(),
            load_errors: vec!["VM: could not be created".into()],
            ..Default::default()
        };
    };
    // One row per folder that failed to load, named, so a probe reports what the survey would.
    let load_errors: Vec<String> = walk
        .load_errors
        .iter()
        .flat_map(|(folder, errs)| errs.iter().map(move |e| format!("{folder}: {e}")))
        .collect();
    let answers = run_steps(&mut walk.script, steps);
    ProbeOutcome {
        name: format!("the whole folder ({} addons)", walk.names.len()),
        load_errors,
        // The walk fires the session start itself, so its raises are already in the VM's log.
        session_errors: walk.script.errors(),
        answers,
    }
}

/// Run each [`Step`] against a VM that is already loaded and seated.
fn run_steps(script: &mut UiScript, steps: &[Step]) -> Vec<(String, String)> {
    steps
        .iter()
        .map(|step| match step {
            Step::Eval(chunk) => {
                let answer = script
                    .eval::<String>(&wrapped(chunk))
                    // Only a syntax error in the chunk reaches here; `pcall` caught any raise.
                    .unwrap_or_else(|e| format!("SYNTAX: {e}"));
                (chunk.clone(), answer)
            }
            Step::Tick(secs) => {
                let before = script.errors().len();
                script.tick(*secs);
                let raised: Vec<String> = script.errors().into_iter().skip(before).collect();
                (
                    format!("--tick {secs}"),
                    if raised.is_empty() {
                        "= no errors".to_string()
                    } else {
                        format!("= RAISED: {}", raised.join(" | "))
                    },
                )
            }
            Step::Fire(event) => {
                let before = script.errors().len();
                let asked = script.world_map_resolver_calls();
                let reach = script.fire_event_reach(event, vec![]);
                let raised: Vec<String> = script.errors().into_iter().skip(before).collect();
                let asks = script.world_map_resolver_calls() - asked;
                let what = if raised.is_empty() {
                    "no errors".to_string()
                } else {
                    format!("RAISED: {}", raised.join(" | "))
                };
                (
                    format!("--fire {event}"),
                    format!(
                        "= {what} \u{b7} reached {}/{} registered handler(s){} \u{b7} \
                         SetMapToCurrentZone called {asks}\u{d7}",
                        reach.reached,
                        reach.registered,
                        match &reach.cut_at {
                            Some(name) => format!(" \u{2014} cut short at {name}"),
                            None => String::new(),
                        }
                    ),
                )
            }
            Step::Plates(n) => {
                let before = script.errors().len();
                let feeds = plate_feeds(*n);
                // Three passes: the first mints the plates, and an addon's own `OnUpdate` scan is
                // throttled (UnitPlates checks every 50 ms), so one tick is not enough for it to
                // have looked. Each pass re-pushes, as the app's per-frame feed does.
                for _ in 0..3 {
                    script.sync_nameplates(PLATE_GEOMETRY, &feeds);
                    script.tick(1.0 / 20.0);
                    script.resolve();
                }
                let raised: Vec<String> = script.errors().into_iter().skip(before).collect();
                let (found, taken) = script.eval::<(i64, i64)>(PLATE_CENSUS).unwrap_or((-1, -1));
                (
                    format!("--plates {n}"),
                    format!(
                        "= {} \u{b7} {found}/{n} plate(s) on the WorldFrame, {taken} of them \
                         decorated by an addon",
                        if raised.is_empty() {
                            "no errors".to_string()
                        } else {
                            format!("RAISED: {}", raised.join(" | "))
                        },
                    ),
                )
            }
            Step::Click(x, y, button) => {
                script.resolve();
                script.mouse_move(*x, *y);
                let hit = script
                    .hit_test_name(*x, *y)
                    .unwrap_or_else(|| "<nothing>".into());
                let down = script.mouse_button(*x, *y, button, true);
                let up = script.mouse_button(*x, *y, button, false);
                let raised = script.take_errors();
                (
                    format!("--click {x},{y},{button}"),
                    if raised.is_empty() {
                        format!("= {button} on {hit} (down {down}, up {up})")
                    } else {
                        format!("= {button} on {hit} RAISED: {}", raised.join(" | "))
                    },
                )
            }
            Step::Drag(x1, y1, x2, y2) => {
                script.resolve();
                script.mouse_move(*x1, *y1);
                script.mouse_button(*x1, *y1, "LeftButton", true);
                // Several moves, not one: a handler that integrates per-move deltas sees nothing
                // from a single jump, and that is how a canvas pans.
                const STEPS: u32 = 8;
                for i in 1..=STEPS {
                    let t = i as f32 / STEPS as f32;
                    script.mouse_move(x1 + (x2 - x1) * t, y1 + (y2 - y1) * t);
                    // A frame per move, not just a move: a canvas pans from its `OnUpdate`,
                    // which reads the live cursor. Without the tick the cursor arrives at the
                    // far end having passed through nothing, and the drag reads as a no-op.
                    script.tick(1.0 / 60.0);
                }
                script.mouse_button(*x2, *y2, "LeftButton", false);
                let raised = script.take_errors();
                (
                    format!("--drag {x1},{y1}->{x2},{y2}"),
                    if raised.is_empty() {
                        "= dragged".to_string()
                    } else {
                        format!("= dragged RAISED: {}", raised.join(" | "))
                    },
                )
            }
            Step::Wheel(x, y, delta) => {
                script.resolve();
                script.mouse_move(*x, *y);
                let took = script.mouse_wheel(*x, *y, *delta);
                let raised = script.take_errors();
                (
                    format!("--wheel {x},{y},{delta}"),
                    if raised.is_empty() {
                        format!("= taken={took}")
                    } else {
                        format!("= taken={took} RAISED: {}", raised.join(" | "))
                    },
                )
            }
            Step::Mouse(x, y) => {
                // Resolve first: the hit-test reads resolved rects, which a new or moved frame
                // lacks until then.
                script.resolve();
                script.mouse_move(*x, *y);
                let focus = script
                    .hit_test_name(*x, *y)
                    .unwrap_or_else(|| "<nothing>".into());
                (format!("--mouse {x},{y}"), format!("= over {focus}"))
            }
        })
        .collect()
}
