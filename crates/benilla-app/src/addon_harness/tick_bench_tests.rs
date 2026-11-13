//! What a frame of the **player's own** interface costs: the whole shipped FrameXML plus every
//! addon in `benilla-config/AddOns`, in one VM, with their real saved variables, ticked at a
//! crowded outdoor pull (a full party, 40 nameplates and each plate's target).
//!
//! This is the instrument the in-game profilers cannot be. pfUI's own `pfDebug` times with
//! `GetTime()`, which advances once a frame, so its time column reads 0 for every handler no
//! matter what it cost; all it can honestly report is `gcinfo()` deltas, i.e. Lua bytes. The
//! per-handler split here is wall time off `Instant`, through
//! [`UiScript::profile_handlers`](benilla_ui::script::UiScript::profile_handlers).
//!
//! ```text
//! WOW_DATA=~/Games/New-Octo/Data cargo test --release -p benilla-app --lib \
//!     -- --ignored --nocapture tick_bench
//! ```

use std::path::Path;
use std::time::Instant;

use benilla_ui::script::{PlateFeed, PlateGeometry, PlateState, UiScript, UnitState};
use benilla_ui::toc::Toc;

use super::{
    corpus, load_addon_files, load_dependencies, manifest_path, LoadedDep, ADDON_INSTRUCTION_BUDGET,
};

/// Plates a crowded pull shows; the nameplate CVar cap and `pfValidUnits`' own range.
/// `CleveRoids.GetSlamWindowPercent()` for grom's own numbers, as Lua prints it: the window an
/// **untalented** warrior gets, which is what this client used to hand every warrior.
///
/// `(mainhand - slamCast) / mainhand * 100` = `(2.70 - 2.50) / 2.70 * 100`. Both numbers are the
/// realm's, not vanilla's: Slam on OctoWoW is a 2.5 s cast — `Spell.dbc` 1464 (and 8820, 11604,
/// 11605) carries `CastingTimeIndex` 20, and `SpellCastTimes.dbc` row 20 is
/// `{base 2500, perLevel 0, minimum 2500}`, where vanilla's Slam is 1.5 s.
/// SuperCleveRoidMacros' own `DEFAULT_SLAM_CAST = 2.5 -- Turtle WoW` agrees independently.
///
/// **What took two wrong turns to find is that 2.5 is not the number a talented warrior's client
/// reports.** Improved Slam (`Spell.dbc` 12862 Rank 1, 12330 Rank 2) is aura 107 / misc 10 /
/// `basePoints` −251 and −501 with `dieSides` 1 — a flat −250 or −500 ms on spell-mod op `0xa`,
/// and `Spell_C::GetCastTime` applies op `0xa` *itself* (`6e33b7: push $0xa`), after the row's
/// minimum clamp and before returning to every caller, the spellbook tooltip's cast line included
/// (`52eb4d: call 0x6e3340`). This client read `SpellCastTimes.dbc` directly instead, so it
/// reported 2.5 s to a warrior whose real cast was 2.0 — see
/// [`crate::ui_action::Spells::cast_time_signed_ms`].
///
/// The consequence is the whole defect, and it is a size, not a sign: a 2.0 s cast on a 2.70 s
/// weapon leaves a **0.70 s** no-clip window ([`WINDOW_PCT_TALENTED`], 25.9% of the swing), a
/// 2.5 s cast leaves **0.20 s**. 0.20 s is narrower than human reaction time, so a player
/// pressing by hand overshoots it every single time, which is exactly the record: Heroic Strike
/// 477 times, Slam never once, on a macro that "works just fine on the normal client".
///
/// Both wrong turns are worth keeping written down, because each produced a green test:
/// one revision invented a `1.5 sec cast` fixture and measured a 44% window off a number nothing
/// shipped; the next corrected the fixture to the realm's 2.5 and concluded from it that the
/// arithmetic was the macro's own and not this client's fault. The fixture was right that time.
/// The conclusion was not — the feed behind it was wrong.
const WINDOW_PCT: &str = "7.4074074074074";

/// [`WINDOW_PCT`] with 2/2 Improved Slam applied — `(2.70 - 2.00) / 2.70 * 100`, the window the
/// reference client gives the same character on the same weapon.
const WINDOW_PCT_TALENTED: &str = "25.925925925926";

const PLATES: u32 = 40;

/// Frames per timed window.
const FRAMES: u32 = 240;

/// How many of the forty plates turn over at a time, and how often. Four every ten frames is a
/// sixth of a second between arrivals — brisk for a pull, and deliberately so: the question is
/// what one arrival costs, and a rate that makes them countable answers it.
const CHURN_WIDTH: u32 = 4;
const CHURN_EVERY: u32 = 10;

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

/// A unit that exists and carries a GUID, as every snapshot the app feeds does.
fn live(guid: u64, name: &str) -> UnitState {
    UnitState {
        exists: true,
        has_object: true,
        name: Some(name.to_string()),
        health: 2400,
        max_health: 3000,
        level: 60,
        power: 100,
        max_power: 100,
        guid,
        ..Default::default()
    }
}

const GEOMETRY: PlateGeometry = PlateGeometry {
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

/// `PLATES` plates with their units and each one's target, the feed `vplates.rs` builds per frame.
fn plate_feeds() -> Vec<PlateFeed> {
    (1..=PLATES)
        .map(|i| PlateFeed {
            state: PlateState {
                key: 0x3000 + u64::from(i),
                top_centre: (300.0 + f32::from(i as u16) * 7.0, 500.0),
                health: 2400.0,
                max_health: 3000.0,
                bar_colour: [1.0, 0.0, 0.0],
                name: format!("Defias Thug {i}"),
                level: Some(58),
                skull: false,
                level_colour: [1.0, 1.0, 1.0],
                raid_icon: None,
                alpha: 1.0,
                lit: false,
                hovered: false,
            },
            unit: live(0x3000 + u64::from(i), "Defias Thug"),
            unit_target: Some(live(0x1000, "Probefour")),
        })
        .collect()
}

/// A derivation count as a divisor.
#[allow(clippy::cast_precision_loss)]
fn per_derive(derives: u64) -> f64 {
    derives as f64
}

/// The same pull with the roster turning over, which is what a fight is: a mob dies, another
/// walks into range, the camera turns and four plates the engine had never seen appear at once.
///
/// This is the shape a fixed plate set cannot measure, and the one grom's combat sessions are made
/// of. A plate with a key the model has not minted before creates frames and regions, and
/// `Model::frame_id`/`region_id` call `touch_layout()` on every mint — "a new frame always opens
/// the layout gate" — which gives up naming and makes the next resolve derive the **whole** graph.
/// On his 80-addon interface that graph is ~42,000 regions.
///
/// `cohort` rotates the key space, so every `CHURN_EVERY` frames `CHURN_WIDTH` of the forty plates
/// are strangers. Everything else is held still: same geometry, same count, same screen positions,
/// so a difference against the static window is the churn and nothing else.
fn plate_feeds_churning(cohort: u32) -> Vec<PlateFeed> {
    let mut feeds = plate_feeds();
    for i in 0..CHURN_WIDTH.min(PLATES) {
        // A key no previous cohort used, so the model has to mint for it.
        let key = 0x4000 + u64::from(cohort) * u64::from(CHURN_WIDTH) + u64::from(i);
        let f = &mut feeds[i as usize];
        f.state.key = key;
        f.state.name = format!("Defias Recruit {key:x}");
        f.unit = live(key, "Defias Recruit");
    }
    feeds
}

/// Which of the app's unit tokens this frame's feed fills. `Grouped` is the crowded pull every
/// token answers for; `Solo` is one player alone with nothing targeted, which is most of a real
/// session and the shape a grouped feed cannot measure: a handler that asks about a token nobody
/// filled takes its absent branch, and a binding that raises on an absent token pays the whole
/// `_G` walk the `[raise]` block below measures.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Company {
    Grouped,
    Solo,
}

/// The stock tokens the app's own feed pushes every frame. `Solo` pushes `None` for every token
/// but `"player"`, which is what [`UiScript::set_unit`] does for a unit the app has no snapshot
/// of (`ui_unit.rs:1329`), rather than leaving last frame's behind.
fn feed_units(s: &mut UiScript, company: Company) {
    let filled = |u: UnitState| (company == Company::Grouped).then_some(u);
    s.set_unit("player", Some(live(0x1000, "Probefour")));
    s.set_unit("target", filled(live(0x3001, "Defias Thug")));
    s.set_unit("targettarget", filled(live(0x1000, "Probefour")));
    s.set_unit("pet", filled(live(0x1001, "Snarl")));
    s.set_unit("pettarget", filled(live(0x3001, "Defias Thug")));
    s.set_unit("mouseover", filled(live(0x3002, "Defias Thug")));
    for i in 1..=4u32 {
        s.set_unit(
            &format!("party{i}"),
            filled(live(0x2000 + u64::from(i), "Mate")),
        );
        s.set_unit(
            &format!("party{i}target"),
            filled(live(0x3000 + u64::from(i), "Defias Thug")),
        );
    }
}

/// The player's whole interface in one VM: the shipped FrameXML, then every addon under
/// `benilla-config/AddOns` in load order with its own `ADDON_LOADED` and its real saved
/// variables, then the session-start events — the live walk's shape (`ui_script::addons`'
/// `load_third_party`), minus the ECS.
fn load_the_players_ui(root: &Path) -> UiScript {
    let (names, installed, registry) = corpus(root);
    let mut script = UiScript::new().expect("VM");
    // Armed *before* the addons run, not just before the timed window: a `C_Timer` row's site
    // label is captured where it is armed, and every persistent ticker in this interface is armed
    // during load. A split armed after that names every row `?`. The live client arms the same way
    // — from the environment, inside `UiScript::new` — so this is the shape it measures under.
    script.profile_tick(true, 0.0);
    script.set_screen_size(1600.0, 900.0);
    // The real saved variables, account and character scope: pfUI's module enables, bar layout and
    // unit-frame roster all live there, so a default-config VM measures an interface nobody runs.
    script.register_addons(
        registry,
        Some(root.to_path_buf()),
        crate::local_state::addon_saved_account_dir(),
        crate::local_state::addon_saved_character_dir("C_Thun", "Gromgosh"),
    );
    super::seat_a_session(&mut script);
    let _ = crate::ui_script::load_default_ui(&script);
    feed_units(&mut script, Company::Grouped);

    // Where the Lua heap goes, stage by stage: a 5.1 collector's full cycle marks the whole live
    // set, so the heap's *size* is what a collection costs, whoever made the garbage that
    // triggered it. Reported sorted at the end of the walk.
    let heap = |s: &UiScript| {
        let lua = s.lua();
        lua.gc_collect().expect("settle");
        lua.gc_collect().expect("settle");
        lua.used_memory()
    };
    let after_framexml = heap(&script);
    println!(
        "[heap] shipped FrameXML + session: {:.1} MB",
        after_framexml as f64 / (1024.0 * 1024.0)
    );
    let mut per_addon: Vec<(String, f64)> = Vec::new();
    let mut last = after_framexml;

    let mut seen = std::collections::BTreeSet::new();
    for name in &names {
        let Some(toc) = manifest_path(root, name)
            .and_then(|p| std::fs::read(p).ok())
            .map(|b| Toc::parse(&benilla_ui::source::decode(&b)))
        else {
            continue;
        };
        if !seen.insert(name.to_ascii_lowercase()) {
            continue;
        }
        script.set_instruction_budget(ADDON_INSTRUCTION_BUDGET);
        let mut pulled: Vec<LoadedDep> = Vec::new();
        load_dependencies(&mut script, root, &toc, &installed, &mut seen, &mut pulled);
        let _ = load_addon_files(&mut script, root, name, &toc);
        script.load_addon_saved_variables(name);
        script.mark_addon_loaded(name);
        script.fire_event(
            "ADDON_LOADED",
            vec![benilla_ui::script::ScriptValue::Str(name.clone())],
        );
        let now = heap(&script);
        per_addon.push((name.clone(), (now as f64 - last as f64) / (1024.0 * 1024.0)));
        last = now;
    }
    script.set_instruction_budget(ADDON_INSTRUCTION_BUDGET);
    for event in ["VARIABLES_LOADED", "PLAYER_LOGIN", "PLAYER_ENTERING_WORLD"] {
        script.fire_event(event, Vec::new());
    }
    per_addon.push((
        "(session start)".into(),
        (heap(&script) as f64 - last as f64) / (1024.0 * 1024.0),
    ));
    per_addon.sort_by(|a, b| b.1.total_cmp(&a.1));
    for (name, mb) in per_addon.iter().take(10) {
        println!("[heap] {mb:8.1} MB  {name}");
    }
    script
}

/// A deterministic font engine: 6 units a character, as `ui_script::resolve_bench` uses.
fn answer_measures(s: &mut UiScript) -> usize {
    let reqs = s.fontstrings_needing_measure();
    let n = reqs.len();
    if n > 0 {
        let answers: Vec<(u32, f32, f32, u64)> = reqs
            .iter()
            .map(|r| {
                #[allow(clippy::cast_precision_loss)]
                let w = r.text.chars().count() as f32 * 6.0;
                match r.wrap_width {
                    Some(ww) if w > ww => (r.id, ww, 12.0 * (w / ww).ceil(), r.key),
                    _ => (r.id, w, 12.0, r.key),
                }
            })
            .collect();
        s.set_measured_text_unwrapped(&answers);
    }
    n
}

/// How many times each host asset probe was asked, and what that cost, since the last read.
#[derive(Default)]
struct ProbeTally {
    texture_calls: u64,
    texture_us: f64,
    size_calls: u64,
    size_us: f64,
    font_calls: u64,
    font_us: f64,
}

/// Install the three host asset probes the live client installs
/// (`ui_script::lifecycle::install_addon_asset_resolvers`), over the player's real patch chain and
/// AddOns folder, each wrapped in a counter.
///
/// Without them `SetTexture`'s path form and `SetFont` answer from `is_none_or`/`None` at no cost
/// and a zero-size region never asks for its art's texel size — so a bench with no probes measures
/// an interface whose every art verb is free, which is the one shape the live client never runs.
/// The chain walk is the part that cannot be inferred: `Chain::contains` asks every archive,
/// newest first, and three MPQ name hashes per archive, so a *miss* is the whole mount order —
/// which on an HD-pack install is dozens of archives, not the stock dozen.
fn install_live_asset_probes(
    script: &mut UiScript,
    data: &std::path::Path,
    root: &Path,
    tally: &'static std::sync::Mutex<ProbeTally>,
) {
    let chain = std::sync::Arc::new(std::sync::Mutex::new(
        benilla_formats::open_chain(data).expect("patch chain"),
    ));
    // `Chain` does not publish its mount list, so count what `mount_order` would pick up: every
    // archive in the folder is one more `contains` a miss has to ask.
    let archives = std::fs::read_dir(data)
        .map(|d| {
            d.flatten()
                .filter(|e| {
                    e.file_name()
                        .to_str()
                        .is_some_and(|n| n.to_ascii_lowercase().ends_with(".mpq"))
                })
                .count()
        })
        .unwrap_or(0);
    println!(
        "[probe] patch chain: {archives} archive(s) under {}",
        data.display()
    );
    let (tex_chain, tex_root) = (chain.clone(), root.to_path_buf());
    script.set_texture_probe(Box::new(move |path| {
        let t = Instant::now();
        let found = benilla_assets::sprite_candidates(path).iter().any(|c| {
            tex_chain.lock().unwrap().contains(c)
                || benilla_assets::loose_addon_file(&tex_root, c).is_some()
        });
        let mut tally = tally.lock().unwrap();
        tally.texture_calls += 1;
        tally.texture_us += t.elapsed().as_secs_f64() * 1e6;
        found
    }));
    // Memoised exactly as the live probe is, misses included.
    let (size_chain, size_root) = (chain.clone(), root.to_path_buf());
    let sizes: std::cell::RefCell<std::collections::HashMap<String, Option<(u32, u32)>>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
    script.set_texture_size_probe(Box::new(move |path| {
        let t = Instant::now();
        // Copied out before the branch, for the reason the font probe below gives.
        let cached = sizes.borrow().get(path).copied();
        let measured = if let Some(cached) = cached {
            cached
        } else {
            let m = benilla_assets::sprite_dimensions(&size_chain, Some(&size_root), path);
            sizes.borrow_mut().insert(path.to_string(), m);
            m
        };
        let mut tally = tally.lock().unwrap();
        tally.size_calls += 1;
        tally.size_us += t.elapsed().as_secs_f64() * 1e6;
        measured
    }));
    let (font_chain, font_root) = (chain, root.to_path_buf());
    let seen: std::cell::RefCell<std::collections::HashMap<String, bool>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
    script.set_font_probe(Box::new(move |path| {
        let t = Instant::now();
        // The lookup is copied out and the borrow dropped before the branch: a `Ref` held in
        // the `if let` scrutinee lives to the end of the whole statement, so the `borrow_mut`
        // below would panic on the first font the cache has not seen.
        let cached = seen.borrow().get(path).copied();
        let found = if let Some(cached) = cached {
            cached
        } else {
            let f = font_chain.lock().unwrap().contains(path)
                || benilla_assets::loose_addon_file(
                    &font_root,
                    &benilla_assets::normalize_path(path),
                )
                .is_some();
            seen.borrow_mut().insert(path.to_string(), f);
            f
        };
        let mut tally = tally.lock().unwrap();
        tally.font_calls += 1;
        tally.font_us += t.elapsed().as_secs_f64() * 1e6;
        found
    }));
}

#[test]
#[ignore = "bench — needs WOW_DATA and the player's AddOns; run explicitly with --release"]
fn tick_bench() {
    let data = benilla_formats::wow_data_or_skip!();
    let Some(root) = crate::ui_script::addons::root() else {
        eprintln!("tick_bench: no benilla-config/AddOns — nothing to measure");
        return;
    };
    let t = Instant::now();
    let mut s = load_the_players_ui(&root);
    println!("[tick] loaded the player's UI in {:.0} ms", ms(t));

    let plates = plate_feeds();
    // Settle: the first ticks arm handlers that have never run, and the birth of 40 plates is a
    // wide layout solve.
    for _ in 0..30 {
        feed_units(&mut s, Company::Grouped);
        s.sync_nameplates(GEOMETRY, &plates);
        s.tick(1.0 / 60.0);
        answer_measures(&mut s);
        s.resolve();
    }
    let errs = s.take_errors();
    if !errs.is_empty() {
        println!(
            "[tick] {} load/settle error(s); first: {}",
            errs.len(),
            errs[0]
        );
    }

    // ── The Lua heap, and the garbage a frame makes ─────────────────────────────────────────
    //
    // pfDebug reports only this axis, and the user's panel reported 129 collections having freed
    // 16,834 MB — i.e. ~130 MB of garbage per cycle. Both halves matter: a 5.1 collector with the
    // default 200% pause lets the heap reach twice its live set before a cycle completes, so the
    // live set sets the cycle's size and the per-frame churn sets its rate, and the mark/sweep
    // cost is paid in whatever Lua happens to be running.
    {
        let lua = s.lua();
        lua.gc_collect().expect("settle");
        lua.gc_collect().expect("settle");
        let live = lua.used_memory();
        lua.gc_stop();
        let before = lua.used_memory();
        for _ in 0..FRAMES {
            feed_units(&mut s, Company::Grouped);
            s.sync_nameplates(GEOMETRY, &plates);
            s.tick(1.0 / 60.0);
            answer_measures(&mut s);
            s.resolve();
        }
        let lua = s.lua();
        let churn = lua.used_memory().saturating_sub(before);
        lua.gc_restart();
        lua.gc_collect().expect("settle");
        println!(
            "[tick] lua heap live {:.1} MB · churn {:.1} kB/frame ({:.1} MB/s at 60 fps) · \
             {:.0} s between 200%-pause cycles",
            live as f64 / (1024.0 * 1024.0),
            churn as f64 / f64::from(FRAMES) / 1024.0,
            churn as f64 / f64::from(FRAMES) * 60.0 / (1024.0 * 1024.0),
            if churn == 0 {
                f64::INFINITY
            } else {
                live as f64 / (churn as f64 / f64::from(FRAMES) * 60.0)
            },
        );
    }

    // Three windows, each in the app's own per-frame order (`extract::tick_script`): feed, tick
    // the VM, answer measures, resolve. Grouped first, then the same interface solo — a real
    // session is mostly solo, and only the solo feed takes the absent-token branches — and then
    // solo again with the host asset probes the live client installs, which is the half of a UI
    // frame no previous window measured.
    let per = f64::from(FRAMES);
    static PROBES: std::sync::Mutex<ProbeTally> = std::sync::Mutex::new(ProbeTally {
        texture_calls: 0,
        texture_us: 0.0,
        size_calls: 0,
        size_us: 0.0,
        font_calls: 0,
        font_us: 0.0,
    });
    for (company, probes) in [
        (Company::Grouped, false),
        (Company::Solo, false),
        (Company::Solo, true),
    ] {
        let label = match (company, probes) {
            (Company::Grouped, _) => "grouped",
            (Company::Solo, false) => "solo",
            (Company::Solo, true) => "solo+probes",
        };
        if probes {
            install_live_asset_probes(&mut s, &data, &root, &PROBES);
        }
        // Re-settle: the first frames after the feed changes shape re-derive layout and arm
        // branches that have not run, and that birth belongs to neither window.
        for _ in 0..30 {
            feed_units(&mut s, company);
            s.sync_nameplates(GEOMETRY, &plates);
            s.tick(1.0 / 60.0);
            answer_measures(&mut s);
            s.resolve();
        }
        let _ = s.take_errors();
        // Re-arming clears the rows, so each window's profile is its own.
        s.profile_handlers(true, 0.0);
        // And the tick's own phase split, the other half of the same question: the handler rows
        // say what the bodies cost, these say what the engine around them cost
        // (`benilla_ui::script::tick_prof`).
        s.profile_tick(true, 0.0);
        let (mut feed_ms, mut tick_ms, mut resolve_ms, mut extract_ms) = (0.0, 0.0, 0.0, 0.0);
        let mut quads = 0usize;
        let whole = Instant::now();
        for _ in 0..FRAMES {
            let a = Instant::now();
            feed_units(&mut s, company);
            s.sync_nameplates(GEOMETRY, &plates);
            feed_ms += ms(a);
            let b = Instant::now();
            s.tick(1.0 / 60.0);
            tick_ms += ms(b);
            let c = Instant::now();
            answer_measures(&mut s);
            s.resolve();
            resolve_ms += ms(c);
            // The quad list the app rebuilds every frame (`ui_pass.rs`), the other half of a UI
            // frame.
            let d = Instant::now();
            quads = s.extract().len();
            extract_ms += ms(d);
        }
        println!(
            "[tick] {label} {FRAMES} frames: {:.3} ms/frame total — feed {:.3}  vm-tick {:.3}  \
             resolve {:.3} extract {:.3} ({quads} quads)",
            ms(whole) / per,
            feed_ms / per,
            tick_ms / per,
            resolve_ms / per,
            extract_ms / per,
        );
        let errs = s.take_errors();
        if !errs.is_empty() {
            println!(
                "[tick] {label} {} error(s) escaped the window; first: {}",
                errs.len(),
                errs[0]
            );
        }

        if probes {
            let t = PROBES.lock().unwrap();
            println!(
                "[probe] {label}: texture {:.2} calls/f {:.3} ms/f · size {:.2} calls/f \
                 {:.3} ms/f · font {:.2} calls/f {:.3} ms/f",
                t.texture_calls as f64 / per,
                t.texture_us / per / 1000.0,
                t.size_calls as f64 / per,
                t.size_us / per / 1000.0,
                t.font_calls as f64 / per,
                t.font_us / per / 1000.0,
            );
        }

        let split = s.tick_profile();
        let (peak_us, peak_phase) = s.tick_profile_peak();
        println!("[tick] {label} worst tick {peak_us:.1} us (mostly {peak_phase})");
        println!(
            "[tick] {label} tick split (us/tick): {}",
            split
                .iter()
                .map(|r| format!("{} {:.1}", r.phase, r.us_per_tick))
                .collect::<Vec<_>>()
                .join("  ")
        );
        println!(
            "[tick] {label} per tick: {}",
            s.tick_profile_counts()
                .iter()
                .map(|(l, n)| format!("{l} {n:.2}"))
                .collect::<Vec<_>>()
                .join("  ")
        );
        // The `timers` phase by callback site. A live session put 40,371 us of a 40,841 us tick
        // here with nothing to say which row that was; these are the rows that answer it, and
        // their absence in this window is itself the finding (`timer_bench`).
        for r in s.timer_profile().iter().take(8) {
            println!(
                "[tick] {label}   timer {:9.1} us/tick · {:6.2} fires/tick · {:6.2} armed · \
                 worst fire {:.1} us · {}",
                r.us_per_tick, r.fires_per_tick, r.rows_per_tick, r.peak_us, r.site,
            );
        }
        let rows = s.handler_profile();
        let total: f64 = rows.iter().map(|r| r.self_us).sum();
        println!(
            "[tick] {label} {} handlers, {:.3} ms/frame of handler self time",
            rows.len(),
            total / 1000.0 / per
        );
        println!("[tick]   self/f(us)  total/f(us)  calls/f   worst(us)  handler");
        for r in rows.iter().take(15) {
            println!(
                "[tick] {:11.1} {:12.1} {:8.2} {:11.1}  {}:{}",
                r.self_us / per,
                r.total_us / per,
                f64::from(r.calls) / per,
                r.worst_us,
                r.frame,
                r.script
            );
        }
        // A handler that stalls one frame in five hundred has a mean near zero and never reaches
        // the table above, so the worst single call is ranked on its own.
        let mut by_worst: Vec<&benilla_ui::script::HandlerRow> = rows.iter().collect();
        by_worst.sort_by(|a, b| b.worst_us.total_cmp(&a.worst_us));
        println!("[tick] {label} worst single call:");
        for r in by_worst.iter().take(8) {
            println!(
                "[tick] {:11.1} us once  (self {:.1} us over {} calls)  {}:{}",
                r.worst_us, r.self_us, r.calls, r.frame, r.script
            );
        }
    }

    // ── What a turning-over plate roster costs ──────────────────────────────────────────────
    //
    // The three windows above hold forty plates still, which is a settled interface — and that is
    // why they never reproduced the thing the player reports. A combat session's plates arrive and
    // leave, every arrival mints frame and region ids, every mint calls `Model::touch_layout()`,
    // and that gives up naming so the next resolve derives the whole graph instead of a named
    // subtree. The measured cost of one such derivation on the shipped UI alone is 2.84 ms
    // (`ui_script::resolve_bench`); this is the same question asked of the player's real graph,
    // which is an order of magnitude bigger.
    //
    // Static first and churning second, back to back, everything but the keys held equal: same
    // plate count, same geometry, same positions, same feed.
    {
        let mut row = |label: &str, churn: bool| {
            for _ in 0..30 {
                feed_units(&mut s, Company::Grouped);
                s.sync_nameplates(GEOMETRY, &plates);
                s.tick(1.0 / 60.0);
                answer_measures(&mut s);
                s.resolve();
            }
            let _ = s.take_errors();
            let (solves, derives) = (s.layout_solves(), s.layout_derivations());
            let (mut resolve_ms, mut tick_ms, mut worst_ms) = (0.0, 0.0, 0.0_f64);
            for frame in 0..FRAMES {
                feed_units(&mut s, Company::Grouped);
                if churn {
                    s.sync_nameplates(GEOMETRY, &plate_feeds_churning(frame / CHURN_EVERY));
                } else {
                    s.sync_nameplates(GEOMETRY, &plates);
                }
                let a = Instant::now();
                s.tick(1.0 / 60.0);
                tick_ms += ms(a);
                let b = Instant::now();
                answer_measures(&mut s);
                s.resolve();
                let this = ms(b);
                resolve_ms += this;
                worst_ms = worst_ms.max(this);
            }
            let derives = s.layout_derivations() - derives;
            println!(
                "[churn] {label:<8} resolve {:.3} ms/f (worst frame {worst_ms:.1} ms) · \
                 vm-tick {:.3} ms/f · {:.2} solves/f · {:.3} derivations/f \
                 ({derives} in {FRAMES} frames){}",
                resolve_ms / per,
                tick_ms / per,
                (s.layout_solves() - solves) as f64 / per,
                f64::from(u32::try_from(derives).unwrap_or(u32::MAX)) / per,
                if derives > 0 {
                    format!(" → {:.2} ms each", resolve_ms / per_derive(derives))
                } else {
                    String::new()
                },
            );
            for (site, n) in s.take_layout_derive_sites().iter().take(4) {
                println!("[churn] {label:<8}   {n:5} from {site}");
            }
        };
        row("static", false);
        row("churning", true);
        // Measured 2026-10-20 on the player's own 92-addon interface: **zero** derivations in both
        // windows, resolve 0.005 ms/f. So a plate roster that turns over is not what makes his
        // combat sessions derive the graph 1.8-61 times every five seconds — `sync_nameplates`
        // pools the plate frames, a new key rewrites an existing plate, and nothing is minted.
        // Kept because that negative is worth holding on to: with `a_hover_sweep_across_owners`,
        // `a_tooltip_content_change` and `a_region_moving_every_frame` in `resolve_bench` all
        // asserting zero, four of the obvious triggers are now ruled out offline, and the live
        // `[ui-phases]` site tally is what names the real one.
    }

    // ── What one `SetScale` a frame costs ───────────────────────────────────────────────────
    //
    // This is the one the live site tally named. `[ui-phases]`'s per-write-site breakdown put
    // **232 of 463** whole-graph derivations in grom's 2026-10-20 session at
    // `object/frame_state.rs:427` — the `touch_layout()` inside `SetScale` — and the four
    // costliest windows of the run were 36 to 64 of them each, nothing else.
    //
    // The caller is pfUI's action-button press animation
    // (`pfUI/modules/actionbar.lua:182`, `:207`, `:233`, `:259`): while a button's animation is
    // live its `OnUpdate` runs `this:SetScale(this:GetScale() + fade)` **every frame** for the
    // ~60 frames the alpha takes to reach zero. Every one of those calls changes the scale, so
    // every one gives up naming, so every one makes the next resolve derive all ~44,000 regions.
    // Pressing an ability is what starts it, which is why it is a combat problem.
    //
    // Two windows, identical but for the value written: `changing` moves the scale every frame,
    // `same` writes the value it already holds, so `set_scale`'s `changed` guard is false and no
    // layout write happens at all. The difference is the derivation and nothing else — same
    // frame, same graph, same binding, same call count.
    {
        s.run(
            "if not BenillaScaleProbe then \
               BenillaScaleProbe = CreateFrame(\"Frame\", \"BenillaScaleProbe\", UIParent) \
               BenillaScaleProbe:SetWidth(36) \
               BenillaScaleProbe:SetHeight(36) \
               BenillaScaleProbe:SetPoint(\"CENTER\", UIParent, \"CENTER\", 0, 0) \
               local t = BenillaScaleProbe:CreateTexture(nil, \"OVERLAY\") \
               t:SetAllPoints(BenillaScaleProbe) \
             end",
        )
        .expect("probe frame");
        let mut row = |label: &str, changing: bool| {
            // Settle: the probe's own mint has to be spent before the window, or it pays for it.
            for _ in 0..30 {
                feed_units(&mut s, Company::Grouped);
                s.sync_nameplates(GEOMETRY, &plates);
                s.tick(1.0 / 60.0);
                answer_measures(&mut s);
                s.resolve();
            }
            let _ = s.take_errors();
            let _ = s.take_layout_derive_sites();
            let derives = s.layout_derivations();
            let (mut resolve_ms, mut worst_ms) = (0.0, 0.0_f64);
            let mut measures = 0usize;
            for frame in 0..FRAMES {
                feed_units(&mut s, Company::Grouped);
                s.sync_nameplates(GEOMETRY, &plates);
                // pfUI's own step is `30/GetFramerate()*0.05`; a twenty-frame ramp keeps the
                // value in the range a button animation actually walks through.
                let scale = if changing {
                    1.0 + 0.01 * f64::from(frame % 20)
                } else {
                    1.0
                };
                s.run(&format!("BenillaScaleProbe:SetScale({scale})"))
                    .expect("set scale");
                s.tick(1.0 / 60.0);
                let b = Instant::now();
                measures += answer_measures(&mut s);
                s.resolve();
                let this = ms(b);
                resolve_ms += this;
                worst_ms = worst_ms.max(this);
            }
            let derives = s.layout_derivations() - derives;
            println!(
                "[scale] {label:<8} resolve {:.3} ms/f (worst frame {worst_ms:.1} ms) · \
                 {:.3} derivations/f ({derives} in {FRAMES} frames) · {:.0} measures/f{}",
                resolve_ms / per,
                f64::from(u32::try_from(derives).unwrap_or(u32::MAX)) / per,
                per_derive(u64::try_from(measures).unwrap_or(u64::MAX)) / per,
                if derives > 0 {
                    format!(" → {:.2} ms each", resolve_ms / per_derive(derives))
                } else {
                    String::new()
                },
            );
            for (site, n) in s.take_layout_derive_sites().iter().take(4) {
                println!("[scale] {label:<8}   {n:5} from {site}");
            }
        };
        row("same", false);
        row("changing", true);
        // Measured 2026-10-20 on the player's own 92-addon interface, 43,195 regions:
        //
        //   before   changing  resolve 0.601 ms/f (worst 1.2 ms) · 0.996 derivations/f (239/240)
        //   after    changing  resolve 0.005 ms/f (worst 0.0 ms) · 0.000 derivations/f (  0/240)
        //   control  same      resolve 0.005 ms/f (worst 0.0 ms) · 0.000 derivations/f (  0/240)
        //
        // 239 of 240 frames derived the whole graph, and the site tally named
        // `object/frame_state.rs:427` for every one of them. The fix was two narrowings at that
        // one site, both of which already existed for `SetParent`'s sake: name the subtree on the
        // layout ledger (`Model::touch_layout_subtree_scale`) instead of giving up, and name the
        // subtree's regions on the measure ledger instead of dropping it. The second mattered
        // more than the first here — a dropped measure ledger makes the next
        // `fontstrings_needing_measure` walk all 43,195 regions to issue zero requests, which is
        // why `measures/f` reads 0 in both rows while the cost was 120x apart.
        //
        // `changing` is now indistinguishable from `same`, which is the point: the window still
        // does the same 240 `SetScale` calls and still moves the rects, it just no longer pays
        // for the whole interface to do it.
    }

    // ── What one quest event costs the interface ────────────────────────────────────────────
    //
    // grom's 2026-10-21 session had `[sys-timing]` reporting `ui_quest::feed_quest` at **85.7 ms
    // for one run in 76**, fourteen separate times, in bursts of two to six consecutive seconds
    // while he turned quests in. Nothing in `feed_quest` is slow: it fires an event, and every
    // handler runs synchronously inside the span, so the system holding the stack gets the bill.
    // The same window's `[ui-handlers]` named `AceEvent30Frame:OnEvent · calls/f 0.00 · worst
    // 72522 us` — a library's shared frame, which is a true row that names no addon and no event.
    //
    // `WOW_UI_EVENTS` exists for exactly that: the cost of one *fire*, and which frame of the
    // fan-out took it. Here it is asked of the real interface, one event at a time from a settled
    // start, so each row is that event alone and not a cascade.
    {
        s.profile_events(true, 0.0);
        for _ in 0..30 {
            feed_units(&mut s, Company::Grouped);
            s.sync_nameplates(GEOMETRY, &plates);
            s.tick(1.0 / 60.0);
            answer_measures(&mut s);
            s.resolve();
        }
        let _ = s.take_errors();
        // Every event `ui_quest`, `ui_quest_log` and `ui_quest_share` fire, plus the two the
        // reference fires beside them on a turn-in, in the order a turn-in produces them.
        for event in [
            "WORLD_MAP_UPDATE",
            "GOSSIP_SHOW",
            "GOSSIP_CLOSED",
            "TRAINER_SHOW",
            "TRADE_SKILL_SHOW",
            "QUEST_DETAIL",
            "QUEST_PROGRESS",
            "QUEST_COMPLETE",
            "QUEST_FINISHED",
            "QUEST_ITEM_UPDATE",
            "QUEST_LOG_UPDATE",
            "QUEST_WATCH_UPDATE",
            "UNIT_QUEST_LOG_CHANGED",
            "QUEST_TURNED_IN",
            "BAG_UPDATE",
            "PLAYER_TARGET_CHANGED",
            "UNIT_HEALTH",
        ] {
            // Three fires, because a first fire is not a representative one: an addon's handler
            // may be building a table it then keeps, and a cost that never recurs is not what a
            // player feels. `us/fire` against `worst` separates the two.
            for _ in 0..3 {
                s.fire_event(event, Vec::new());
                // Settle: an event's handlers often defer their work to the next `OnUpdate`, and
                // that work is the event's whether or not it was charged to the fire.
                for _ in 0..3 {
                    s.tick(1.0 / 60.0);
                    answer_measures(&mut s);
                    s.resolve();
                }
            }
        }
        let _ = s.take_errors();
        let rows = s.event_profile();
        println!(
            "[events] one fire each, on the settled interface, costliest first ({} rows)",
            rows.len()
        );
        println!("[events]  us/fire    worst  calls  event / worst handler of the worst fire");
        for r in rows.iter().take(12) {
            println!(
                "[events] {:>8.0} {:>8.0} {:>6}  {:<24} {}",
                r.self_us / f64::from(r.fires.max(1)),
                r.worst_us,
                r.calls,
                r.event,
                r.worst_frame
                    .as_deref()
                    .map(|f| format!("{f} ({:.0} us)", r.worst_frame_us))
                    .unwrap_or_else(|| "-".into()),
            );
        }
        s.profile_events(false, 0.0);
        // Measured 2026-10-21 on grom's own 92-addon interface, three fires each:
        //
        //   us/fire    worst  event
        //      7539    22094  QUEST_DETAIL        <- HCQuest.lua:139 took 16,498 us of ONE fire
        //      1047     2759  QUEST_FINISHED
        //       834     1284  QUEST_LOG_UPDATE
        //       455      905  TRADE_SKILL_SHOW
        //       228      545  GOSSIP_SHOW
        //         -        -  WORLD_MAP_UPDATE, GOSSIP_CLOSED, TRAINER_SHOW: below the top rows
        //
        // **Read `us/fire` against `worst` before believing either.** QUEST_DETAIL's 22.1 ms is
        // one fire of three; the other two cost ~0.1 ms, so it is HCQuest building something once
        // and keeping it, not a cost a player pays per quest. With that read correctly, **no event
        // here costs more than ~1.5 ms recurring**.
        //
        // The five non-quest events are the ones grom's 2026-10-21 `[ui-events]` named live, at
        // 45-72 ms a fire and 12-38 ms for `WORLD_MAP_UPDATE`. They cost ~0.2-0.5 ms here, and the
        // gap is the point: this harness has no NPC in front of it, no gossip options, no trainer
        // list, no open world map and an empty quest log, so the handlers that spend the live
        // milliseconds find nothing to do and return. **This bench does not reproduce a
        // panel-show or map-repaint cost**, and it says so rather than offering a number that
        // looks like an answer. Fire these to catch a regression in what the dispatch itself
        // costs; read the live `[ui-events]` row for what the fan-out costs a player.
    }

    // ── What one addon bug costs a frame ────────────────────────────────────────────────────
    //
    // mlua's protected call installs a message handler that, for every stack level, searches the
    // global table and one level into every table in it for a name for the function (mlua-sys
    // `lua51/compat.rs:73-119`, `compat53_findfield`). Handler and `C_Timer` dispatch therefore go
    // through Lua's own `xpcall` instead (`benilla_ui::script::event::protected_call`); this block
    // is the number that bought.
    {
        let probe = r#"
            local n, deep, worst, worstn = 0, 0, "", 0
            for k, v in pairs(getfenv(0)) do
              n = n + 1
              if type(v) == "table" then
                local c = 0
                for _ in pairs(v) do c = c + 1 end
                deep = deep + c
                if c > worstn then worstn, worst = c, tostring(k) end
              end
            end
            return n .. " globals, " .. deep .. " keys one level in, biggest " .. worst
              .. " (" .. worstn .. ")"
        "#;
        match s.eval::<String>(probe) {
            Ok(v) => println!("[raise] what mlua's handler would walk: {v}"),
            Err(e) => println!("[raise] global-walk probe failed: {e}"),
        }

        // A frame born and shown before either window, with only its handler swapped, so the
        // birth's layout derivation is charged to neither.
        s.run(
            r#"
            RaiseProbe = CreateFrame("Frame", "RaiseProbe", UIParent)
            RaiseProbe:SetWidth(10) RaiseProbe:SetHeight(10)
            RaiseProbe:SetPoint("CENTER", 0, 0)
            RaiseProbe:SetScript("OnUpdate", function() local x = nil end)
            RaiseProbe:Show()
            "#,
        )
        .expect("handler fixture");
        const R: u32 = 200;
        for _ in 0..4 {
            feed_units(&mut s, Company::Grouped);
            s.tick(1.0 / 60.0);
            answer_measures(&mut s);
            s.resolve();
        }
        let t = Instant::now();
        for _ in 0..R {
            s.tick(1.0 / 60.0);
        }
        let quiet = ms(t) / f64::from(R);
        s.run("RaiseProbe:SetScript(\"OnUpdate\", function() local x = nil; x() end)")
            .expect("arm the raise");
        let t = Instant::now();
        for _ in 0..R {
            s.tick(1.0 / 60.0);
        }
        let raising = ms(t) / f64::from(R);
        let _ = s.take_errors();
        println!(
            "[raise] one raising OnUpdate costs {:.3} ms/frame ({raising:.3} raising, \
             {quiet:.3} the same handler without the raise)",
            raising - quiet
        );

        // ── The live-only shape: raises Lua swallows ─────────────────────────────────────────
        //
        // The window above measures a raise the host *sees*: the trampoline catches it, it lands
        // in `take_errors`, and `run.sh`'s error log carries one line a frame. That is the shape a
        // player notices. The shape a player cannot notice is an addon's own
        // `pcall(SomeBinding, bad)`: the raise never reaches the host, so no log line exists, and
        // the whole traceback is still built and paid for. pfUI alone has 25 such sites
        // (`pcall(UnitXP, …)`, `pcall(GetCVar, …)`, `pcall(UnitName, unit .. "target")`), several
        // of them inside an `OnUpdate`.
        //
        // Five a frame is the arithmetic that first made this block worth writing: a user's live
        // session spent 34 ms of a 42 ms frame inside `extract::tick_script` against this bench's
        // 0.44 ms, with a clean error log, and five raises at the pre-fork 6.95 ms is the whole
        // deficit. Whether that user's frames really held five is a question only a live session
        // answers (`WOW_UI_RAISES=<secs>`, `benilla_ui::script::raise_prof`); what this row
        // answers is what five would cost, which is the half a bench can own.
        s.run(
            r#"
            RaiseProbeTarget = CreateFrame("Frame")
            RaiseProbe:SetScript("OnUpdate", function()
              for _ = 1, 5 do pcall(UnitName, RaiseProbeTarget) end
            end)
            "#,
        )
        .expect("arm the swallowed raises");
        let t = Instant::now();
        for _ in 0..R {
            s.tick(1.0 / 60.0);
        }
        let swallowed = ms(t) / f64::from(R);
        let _ = s.take_errors();
        println!(
            "[raise] five `pcall`'d binding raises a frame cost {:.3} ms/frame \
             ({swallowed:.3} raising, {quiet:.3} quiet) — and log nothing",
            swallowed - quiet
        );
        s.run("RaiseProbe:SetScript(\"OnUpdate\", function() local x = nil end)")
            .expect("disarm the raise");

        // The control: `UiScript::run` still goes through mlua's own protected call, so this row
        // is what every path that has not been moved off it still pays for a raise.
        s.run("function __bench_raise() local x = nil; x() end function __bench_ok() end")
            .expect("fixtures");
        let t = Instant::now();
        for _ in 0..R {
            let _ = s.run("__bench_ok()");
        }
        let ok_us = ms(t) * 1000.0 / f64::from(R);
        let t = Instant::now();
        for _ in 0..R {
            let _ = s.run("__bench_raise()");
        }
        let raise_us = ms(t) * 1000.0 / f64::from(R);
        let t = Instant::now();
        let _ = s.run(&format!("for _ = 1, {R} do pcall(__bench_raise) end"));
        let lua_pcall_us = ms(t) * 1000.0 / f64::from(R);
        let _ = s.take_errors();
        println!(
            "[raise] through mlua: run ok {ok_us:.1} us · run raising {raise_us:.1} us · \
             lua pcall raising {lua_pcall_us:.1} us"
        );
        // The other site mlua builds that traceback at: a Rust binding returning `Err` (`mlua`
        // `state/util.rs`, `callback_error_ext`). Every `Usage:` and `Unknown unit name:` raise
        // goes through it, and no Lua-side trampoline can reach it — it is inside the
        // `lua_CFunction` mlua wraps each binding in. `third_party/mlua-sys` is where that cost
        // was removed, by deleting the globals-table search from the traceback's frame naming;
        // this row and the bare-VM control below are the before/after it is justified by
        // (6949.2 us → 2.8 us here, 83.2 us → 2.6 us bare).
        s.run("function __bench_usage() UnitName(CreateFrame(\"Frame\")) end")
            .expect("fixtures");
        let t = Instant::now();
        let _ = s.run(&format!("for _ = 1, {R} do pcall(__bench_usage) end"));
        println!(
            "[raise] a binding's own `Usage:` raise, caught by Lua: {:.1} us",
            ms(t) * 1000.0 / f64::from(R)
        );
        let _ = s.take_errors();

        // The control that named the cause: the identical raise in a bare VM, whose globals are
        // ours alone. Upstream `compat53_findfield` walked the global table and one level into
        // every table in it, once per stack level, so the cost was the *size* of `_G` — which the
        // addons set; a player's interface paid ~84× a bare VM's price for the same mistake, and a
        // `pcall` around it hid every bit of that from the error log. The two rows now agree
        // within a factor, which is what says the walk is gone;
        // `benilla_ui::script::tests::caught_raise_cost` is the test that fails if it returns.
        {
            let bare = UiScript::new().expect("VM");
            bare.run("function __bench_usage() UnitName(CreateFrame(\"Frame\")) end")
                .expect("fixtures");
            let n: i64 = bare
                .eval("local n = 0 for _ in pairs(getfenv(0)) do n = n + 1 end return n")
                .unwrap_or(-1);
            let t = Instant::now();
            let _ = bare.run(&format!("for _ = 1, {R} do pcall(__bench_usage) end"));
            println!(
                "[raise] the same raise in a bare VM ({n} globals): {:.1} us",
                ms(t) * 1000.0 / f64::from(R)
            );
        }

        let t = Instant::now();
        s.lua().gc_collect().expect("full gc");
        println!("[raise] one full gc_collect on this heap: {:.1} ms", ms(t));
    }
}

/// **The live-only shape, reproduced.** `tick_bench` above measured 0.38 ms a frame with
/// `timers` at 1.6 us while the user's own session spent **40,371 us of a 40,841 us tick** in that
/// one phase, and the reason the bench could not see it is seated three screens up: `seat_a_session`
/// pre-caches the Hearthstone's template (`addon_harness/mod.rs:1309`), so pfQuest's locale check
/// takes its *synchronous* arm (`database.lua:2238`) and the `ContinueOnItemLoad` poll — the only
/// `C_Timer` row in this interface that benilla itself arms — is never created at all.
///
/// A real login cannot take that arm: addons run before the server's bag push arrives, so
/// `database.lua:2242` arms the poll, the template lands a few frames later, and the poll resolves.
/// At which point `ticker:Cancel()` was silently dropped by the drain — a cancel taken from inside
/// a callback could not reach a row `mem::take` had moved out of `model.timers` — leaving a
/// **zero-interval** ticker armed with pfQuest's `BuildNameIndex` + `BuildStaticRejectSet` rebuild
/// as its body. Every tick. For the rest of the session.
///
/// So this drives exactly that sequence over the player's whole interface, with pfQuest's own
/// payload, and holds the phase to its fixed cost.
#[test]
#[ignore = "bench — needs WOW_DATA and the player's AddOns; run explicitly with --release"]
fn a_resolved_item_load_leaves_no_poll_running_on_the_players_whole_interface() {
    benilla_formats::wow_data_or_skip!();
    let Some(root) = crate::ui_script::addons::root() else {
        eprintln!("timer bench: no benilla-config/AddOns — nothing to measure");
        return;
    };
    let mut s = load_the_players_ui(&root);
    for _ in 0..30 {
        feed_units(&mut s, Company::Solo);
        s.tick(1.0 / 60.0);
        answer_measures(&mut s);
        s.resolve();
    }
    let _ = s.take_errors();
    assert!(
        s.eval::<bool>("return pfDatabase ~= nil and pfDatabase.BuildNameIndex ~= nil")
            .unwrap_or(false),
        "this bench measures pfQuest's own locale-check payload; without pfQuest loaded it \
         measures nothing"
    );

    // Linen Cloth: in the seated backpack, and the one bag entry `seat_a_session` deliberately
    // leaves *without* a template — so it stands in for the live Hearthstone at the moment
    // `database.lua` runs, which is the state the pre-cached 6948 cannot reproduce.
    const UNCACHED: u32 = 2589;
    s.run(
        r#"
        __poll_runs = 0
        local item = Item:CreateFromItemID(2589)
        item:ContinueOnItemLoad(function()
          __poll_runs = __poll_runs + 1
          -- pfQuest's `RunNameCheck` tail verbatim (`database.lua:2234-2235`): the payload the
          -- live session was running once a frame.
          pfDatabase:BuildNameIndex()
          pfDatabase:BuildStaticRejectSet()
        end)
        "#,
    )
    .expect("arm the poll");
    for _ in 0..3 {
        s.tick(1.0 / 60.0);
    }
    assert_eq!(
        s.eval::<i64>("return __poll_runs").unwrap(),
        0,
        "the item is not cached yet, so the poll has nothing to resolve"
    );

    // The bag push lands. One `[ui-tick]`-shaped window follows it, on a fresh split so the rows
    // are this window's alone.
    s.set_item_template(
        UNCACHED,
        benilla_ui::script::ItemTemplateView {
            name: "Linen Cloth".into(),
            ..Default::default()
        },
    );
    s.profile_tick(true, 0.0);
    for _ in 0..FRAMES {
        feed_units(&mut s, Company::Solo);
        s.tick(1.0 / 60.0);
        answer_measures(&mut s);
        s.resolve();
    }
    let _ = s.take_errors();
    let split = s.tick_profile();
    let timers_us = split
        .iter()
        .find(|r| r.phase == "timers")
        .expect("a timers row")
        .us_per_tick;
    println!(
        "[timers] {FRAMES} frames after the item arrived: timers {timers_us:.1} us/tick, \
         payload ran {} time(s)",
        s.eval::<i64>("return __poll_runs").unwrap(),
    );
    for r in s.timer_profile().iter().take(8) {
        println!(
            "[timers]   {:9.1} us/tick · {:6.2} fires/tick · {:6.2} armed · worst fire {:.1} us \
             · {}",
            r.us_per_tick, r.fires_per_tick, r.rows_per_tick, r.peak_us, r.site,
        );
    }
    assert_eq!(
        s.eval::<i64>("return __poll_runs").unwrap(),
        1,
        "one item load, one callback — not one a tick from here to the end of the session"
    );

    // And the steady state, on a fresh split: the window above still carries the one legitimate
    // 41 ms fire the addon asked for, amortised. This one has nothing left but the eight
    // persistent tickers, and it is the number a player feels.
    s.profile_tick(true, 0.0);
    for _ in 0..FRAMES {
        feed_units(&mut s, Company::Solo);
        s.tick(1.0 / 60.0);
        answer_measures(&mut s);
        s.resolve();
    }
    let _ = s.take_errors();
    let settled = s
        .tick_profile()
        .into_iter()
        .find(|r| r.phase == "timers")
        .expect("a timers row")
        .us_per_tick;
    println!("[timers] steady state, the load long since resolved: timers {settled:.1} us/tick");
    assert!(
        s.timer_profile()
            .iter()
            .all(|r| !r.site.contains("item_mixin")),
        "no poll row may outlive the load it was waiting for: {:?}",
        s.timer_profile()
    );
    // The eight persistent tickers this interface arms cost a few microseconds a tick between
    // them (`tick_bench`'s own rows). A thousand is slack for a slow machine and still two orders
    // off the leak, which put the single payload fire at tens of milliseconds *every* tick.
    assert!(
        timers_us < 1000.0,
        "the `timers` phase must be back to what the eight persistent tickers cost: \
         {timers_us:.1} us/tick"
    );
}

/// The unit grom's video holds the pointer on: an Ironforge Guard, whose plate is the four lines
/// his tooltip shows (name, level, faction, PvP). The line count is the rebuild's payload, so a
/// bare `live()` unit would price a plate nobody hovers.
fn the_hovered_guard() -> UnitState {
    UnitState {
        exists: true,
        has_object: true,
        name: Some("Ironforge Guard".to_string()),
        health: 5130,
        max_health: 5130,
        level: 55,
        guid: 0x3002,
        pvp: true,
        reaction: 5,
        faction_name: Some("Ironforge".to_string()),
        creature_type_name: Some("Humanoid".to_string()),
        ..Default::default()
    }
}

/// One frame of the player's interface with the pointer held on a unit, optionally rebuilding its
/// plate as the hover driver does when it decides the subject changed
/// (`ui_tooltip::drive_mouseover_tooltip`).
fn hover_frame(s: &mut UiScript, company: Company, plates: &[PlateFeed], rebuild: bool) -> usize {
    feed_units(s, company);
    // Held whatever the company: a solo player standing in a city still has a mouseover.
    s.set_unit("mouseover", Some(the_hovered_guard()));
    s.sync_nameplates(GEOMETRY, plates);
    if rebuild {
        s.clear_mouseover_override();
        s.world_tooltip_unit("mouseover");
    }
    s.tick(1.0 / 60.0);
    // The count is the answer to "does a rebuild re-measure its lines" — the one part of the
    // live cost this harness's 6-units-a-character stand-in cannot price itself.
    let measured = answer_measures(s);
    s.resolve();
    let _ = s.extract();
    measured
}

/// What it costs to hold a mouseover plate over a unit, built once, versus rebuilt every frame.
///
/// The rebuild is a hide/show pair plus `clear_content` and a full line walk, so every tooltip
/// hook in the interface — pfUI's skin, pfQuest's objective annotation, the two `OnShow` GUID
/// readers — runs again. The driver is written to do it once per subject (`tooltip_unit.rs:311`:
/// "a hide/show pair per new subject, not per frame"), and the whole question this prices is what
/// happens when that gate stops holding, which is what `ui_tooltip`'s `lines_view` carrying
/// the unit's position did to every NPC on a patrol.
///
/// Two shapes, because the guess was that they would differ: a crowded pull re-derives the layout
/// graph every frame anyway (four plates a frame are strangers), so a rebuild's own dirtying
/// looked like it would be partly already paid, where a player standing in a city has a settled
/// graph and would pay for the whole resolve. They did not differ — 6.63 ms/frame under forty
/// churning plates and 6.78 ms with none up, against whole-frame baselines of 1.84 and 0.85 — and
/// I read that as the cost being the plate's own line walk and the hooks hanging off it, flat,
/// rather than the graph it dirties.
///
/// **That reading was wrong, and `WOW_UI_VERBS` said so in one run.** The rebuilt frame's cost was
/// one row: `frame:GetLeft`, **3 calls a frame at 2188 us each — 6.56 of the 6.6 ms**, inside
/// `UIParent:OnUpdate`. `GetLeft` forces a resolve, and the resolve was a whole-graph derivation
/// because each of OctoPawn's two `OnShow` frame mints gave up naming the graph; the two shapes
/// agreed because *both* were paying the full derivation, not because neither was.
///
/// Fixed by appending a just-minted frame to the cached graph as a leaf
/// (`LayoutScope::append_frame_leaf`, with `layout_gate::minting_a_frame_appends_a_leaf_rather
/// _than_deriving_the_graph` for why that is sound). Now: **the rebuild costs -0.11 ms/frame
/// under forty plates and +0.14 ms with none up**, from 6.63 and 6.78, and the rebuilt windows
/// report no derivation sites at all. Whole-frame totals 1.60 and 0.91 ms.
///
/// The lesson for the next one of these: the two-shape comparison was a fair experiment that
/// happened to be blind to its own answer. A per-verb profile over the same window would have
/// named it immediately, and it is one env var.
///
/// The live asset probes are installed and report 0.001 ms/frame, and the plate re-measures no
/// text (0.1 requests a frame, the same held or rebuilt): neither the patch chain nor the font
/// engine is in this cost, so neither can explain the part of grom's 90-to-31 fps that the VM
/// does not account for. Whatever the rest is, it is app-side, outside this harness.
///
/// **What the derive tally and the frame count add** (both printed per window): a rebuild gives up
/// naming the layout graph exactly **once each**, always at `model.rs`'s `frame_id` — which is the
/// mint of a frame the model has not seen before, and the one write that genuinely cannot be named
/// precisely, since a new node has to join the cached graph. A held hover does not.
///
/// The frame is not ours. `OctoPawn` hangs an `OnShow` on `GameTooltip` and, on every show,
/// creates an anonymous `CreateFrame("Frame")` purely to own a one-shot `OnUpdate` delay — twice,
/// from `Scoring/ScoringCore.lua:540` and `UI/Paperdoll/Pdmo.lua:101`, which is the ordinary 1.12
/// way to write `C_Timer.After`. So **every** tooltip raise on his interface mints frames and
/// therefore re-derives, on the reference client too. The live frame count rises by far less than
/// the number created (137 against 480 here), so Lua reclaims most of them; it is a cost per
/// raise, not an unbounded leak.
///
/// Acted on: that lever — letting a brand-new leaf node join the graph without a full derive — is
/// what this bench's numbers above are now measuring the absence of.
#[test]
#[ignore = "bench — needs WOW_DATA and the player's AddOns; run explicitly with --release"]
fn a_mouseover_plate_rebuilt_every_frame() {
    let data = benilla_formats::wow_data_or_skip!();
    let Some(root) = crate::ui_script::addons::root() else {
        eprintln!("mouseover bench: no benilla-config/AddOns — nothing to measure");
        return;
    };
    let mut s = load_the_players_ui(&root);
    // The three host asset probes the live client installs, over the real patch chain: a rebuild
    // re-sets every line's font and the plate's backdrop, and without them those verbs are free,
    // which is the one shape the live client never runs.
    static PROBES: std::sync::Mutex<ProbeTally> = std::sync::Mutex::new(ProbeTally {
        texture_calls: 0,
        texture_us: 0.0,
        size_calls: 0,
        size_us: 0.0,
        font_calls: 0,
        font_us: 0.0,
    });
    install_live_asset_probes(&mut s, &data, &root, &PROBES);
    let _ = s.take_layout_derive_sites(); // the first take is what arms the tally
    let plates = plate_feeds();
    let per = f64::from(FRAMES);

    for (shape, company, feed) in [
        ("pull  (40 plates)", Company::Grouped, &plates[..]),
        ("city  (no plates)", Company::Solo, &[][..]),
    ] {
        let (mut held, mut churning) = (0.0, 0.0);
        for (label, rebuild, out) in [
            ("held   ", false, &mut held),
            ("rebuilt", true, &mut churning),
        ] {
            // Settle into this shape, and raise the plate outside the timing so the held window
            // measures a hover that is *held*, not one that was never raised.
            for _ in 0..30 {
                hover_frame(&mut s, company, feed, rebuild);
            }
            s.world_tooltip_unit("mouseover");
            let _ = s.take_errors();
            let before = {
                let p = PROBES.lock().unwrap();
                (
                    p.texture_calls,
                    p.size_calls,
                    p.font_calls,
                    p.texture_us + p.size_us + p.font_us,
                )
            };
            let mut measures = 0usize;
            let t = Instant::now();
            for _ in 0..FRAMES {
                measures += hover_frame(&mut s, company, feed, rebuild);
            }
            *out = ms(t) / per;
            let after = {
                let p = PROBES.lock().unwrap();
                (
                    p.texture_calls,
                    p.size_calls,
                    p.font_calls,
                    p.texture_us + p.size_us + p.font_us,
                )
            };
            #[allow(clippy::cast_precision_loss)]
            let measures_per = measures as f64 / per;
            println!(
                "[hover] {shape} {label}: {:.3} ms/frame — probes {:.1}+{:.1}+{:.1} calls/f \
                 {:.3} ms/f · {measures_per:.1} text measures/f",
                *out,
                (after.0 - before.0) as f64 / per,
                (after.1 - before.1) as f64 / per,
                (after.2 - before.2) as f64 / per,
                (after.3 - before.3) / per / 1000.0,
            );
            for (site, n) in s.take_layout_derive_sites().iter().take(5) {
                println!("[hover] {shape} {label}   {n:5} derives from {site}");
            }
            println!(
                "[hover] {shape} {label}   counts {:?}",
                s.tick_profile_counts()
                    .iter()
                    .filter(|(l, _)| *l == "frames" || *l == "regions")
                    .map(|(l, n)| format!("{l} {n:.0}"))
                    .collect::<Vec<_>>()
            );
            let errs = s.take_errors();
            if !errs.is_empty() {
                println!(
                    "[hover] {shape} {label} {} error(s); first: {}",
                    errs.len(),
                    errs[0]
                );
            }
        }
        println!(
            "[hover] {shape} the rebuild costs {:.3} ms/frame",
            churning - held
        );
    }
}

/// One frame with a cursor-seated GameObject plate up — a signpost — at `cursor`.
///
/// This is the live shape of `ui_tooltip::drive_mouseover_tooltip`'s GENERIC arm: the plate is
/// built once and then only re-seated, every frame, by `world_tooltip_move`. No unit mouseover is
/// fed, because a sign is picked when nothing else was.
fn sign_frame(s: &mut UiScript, company: Company, cursor: (f32, f32)) {
    feed_units(s, company);
    s.set_unit("mouseover", None);
    s.sync_nameplates(GEOMETRY, &[]);
    s.world_tooltip_move(cursor.0, cursor.1);
    s.tick(1.0 / 60.0);
    // The measures are answered as the live host answers them, or the plate stays zero-sized and
    // has no rect at all — which is a plate this bench would price far too cheaply.
    answer_measures(s);
    s.resolve();
    let _ = s.extract();
}

/// What a signpost's plate costs while the pointer sits on it, still versus drifting.
///
/// grom reports a frame drop on hovering signs specifically, and a sign is the one GameObject kind
/// whose plate follows the cursor: `GO_TYPE_GENERIC` with `floating_tooltip` set is the only arm of
/// the driver that calls [`UiScript::world_tooltip_move`] every frame
/// (`ui_tooltip::drive_mouseover_tooltip`, the `cursor_seated` leg). Every other hover — a unit, a
/// chest, a corpse — seats its plate once and returns.
///
/// Three windows, so the cost can be attributed rather than guessed at:
///   * **no plate** — the same interface with nothing hovered, the baseline.
///   * **still** — the plate up and the pointer not moving. `world_tooltip_move` compares before it
///     touches, so this window should cost the baseline; if it does not, the compare is broken.
///   * **drifting** — the pointer moving a pixel a frame, which is what a hand on a mouse does.
///     This is the window that prices the re-anchor, and the one that has to explain his report.
///
/// **It did.** Measured on grom's interface the drifting window cost **+8.6 ms a frame** over the
/// baseline while the still window cost +0.0: the re-anchor itself, not the plate. The cause was
/// `world_tooltip_move` reaching for the whole-graph `Model::touch_layout` on a move that changes
/// only two offsets; `tooltip_unit::seat_on_cursor` now names the frame, and the same window costs
/// +0.2 ms. Both numbers are from this bench with the fix reverted and applied.
///
/// The ratio is asserted rather than the absolute, so a loaded machine scales every window
/// together; and `GetLeft` is read at the end, because a "fix" that stopped the plate moving would
/// price identically and this test would otherwise applaud it.
#[test]
fn a_cursor_seated_sign_plate_prices_its_own_re_anchor() {
    let data = benilla_formats::wow_data_or_skip!();
    let Some(root) = crate::ui_script::addons::root() else {
        eprintln!("sign bench: no benilla-config/AddOns — nothing to measure");
        return;
    };
    let mut s = load_the_players_ui(&root);
    static PROBES: std::sync::Mutex<ProbeTally> = std::sync::Mutex::new(ProbeTally {
        texture_calls: 0,
        texture_us: 0.0,
        size_calls: 0,
        size_us: 0.0,
        font_calls: 0,
        font_us: 0.0,
    });
    install_live_asset_probes(&mut s, &data, &root, &PROBES);
    let _ = s.take_layout_derive_sites(); // the first take is what arms the tally
    let per = f64::from(FRAMES);
    let at = (400.0, 300.0);

    for (shape, company) in [("city ", Company::Solo), ("pull ", Company::Grouped)] {
        let (mut baseline, mut drifting) = (0.0, 0.0);
        for (label, plate, drift) in [
            ("no plate", false, false),
            ("still   ", true, false),
            ("drifting", true, true),
        ] {
            // Raise or drop the plate outside the timing: this prices holding one, not raising it.
            if plate {
                s.world_tooltip_gameobject("Stormwind", None, None, &[], Some(at));
            } else {
                s.world_tooltip_fade();
            }
            for _ in 0..30 {
                sign_frame(&mut s, company, at);
            }
            let _ = s.take_errors();
            let before = {
                let p = PROBES.lock().unwrap();
                (p.texture_calls, p.size_calls, p.font_calls)
            };
            let t = Instant::now();
            for frame in 0..FRAMES {
                let c = if drift {
                    #[allow(clippy::cast_precision_loss)]
                    let d = (frame % 40) as f32;
                    (at.0 + d, at.1 + d)
                } else {
                    at
                };
                sign_frame(&mut s, company, c);
            }
            let out = ms(t) / per;
            if !plate {
                baseline = out;
            }
            if drift {
                drifting = out;
            }
            let after = {
                let p = PROBES.lock().unwrap();
                (p.texture_calls, p.size_calls, p.font_calls)
            };
            #[allow(clippy::cast_precision_loss)]
            let probes = (
                (after.0 - before.0) as f64 / per,
                (after.1 - before.1) as f64 / per,
                (after.2 - before.2) as f64 / per,
            );
            println!(
                "[sign] {shape} {label}: {out:.3} ms/frame ({:+.3} vs no plate) — probes \
                 {:.1}+{:.1}+{:.1} calls/f",
                out - baseline,
                probes.0,
                probes.1,
                probes.2,
            );
            for (site, n) in s.take_layout_derive_sites().iter().take(4) {
                println!("[sign] {shape} {label}   {n:5} derives from {site}");
            }
            let errs = s.take_errors();
            if !errs.is_empty() {
                println!(
                    "[sign] {shape} {label} {} error(s); first: {}",
                    errs.len(),
                    errs[0]
                );
            }
        }
        // The plate still followed the pointer: the last drifting frame put it 39 px along, and a
        // `GetLeft` is the read that has to see it. Without this, a re-anchor that quietly stopped
        // working would read as the fastest window of the three.
        let left = s
            .eval::<f64>("return GameTooltip:GetLeft()")
            .expect("GameTooltip:GetLeft()");
        assert!(
            left > f64::from(at.0),
            "[sign] {shape}: the plate did not follow the pointer — GetLeft {left} is not past \
             the seat {}",
            at.0,
        );
        assert!(
            drifting <= baseline * 2.0 + 1.0,
            "[sign] {shape}: a drifting pointer costs {drifting:.3} ms/frame against a \
             {baseline:.3} ms baseline — the cursor re-anchor is deriving the whole layout graph \
             again (it did, at +8.9 ms/frame, until `tooltip_unit::seat_on_cursor`)",
        );
    }
}

/// **grom's whole macro line**, driven the way the game drives it, on his own interface:
///
/// ```text
/// #showtooltip
/// /cast [noslamclip, stance:1/3] Slam; [slamclip, stance:1/3] Heroic Strike; [stance:2] Shield Slam
/// ```
///
/// The sibling test below drives the *conditional*. This one drives the **path**, because the
/// conditional answering `true` in isolation is what let two sessions of chasing this go past the
/// real question — which is whether that answer survives the eight links between a key press and a
/// spell id on the wire:
///
/// `UseAction` on a macro slot → `ui_macro::run_macro` fires `EXECUTE_CHAT_LINE` per line
/// (`0x4f14e0`, reached only from `UseAction` at `0x4e6098`) → the stock `ChatFrame_OnEvent` arm
/// sends the line through its edit box (`ChatFrame.lua:1343`) → `ChatEdit_ParseText` finds
/// `SlashCmdList["CAST"]` → **CleveRoids' hook** → `GetParsedMsg` splits the three clauses →
/// `DoWithConditionals` walks the conditionals through `CleveRoids.Keywords` → `noslamclip` →
/// `ValidateNoSlamClip` → `CastSpellByName`.
///
/// Both arms are asserted, and the second is the one that makes the first mean anything: at the
/// top of a swing the line casts **Slam**, and 1.6 s into a 2.70 s swing — 59% elapsed, past the
/// 44% window — it casts **Heroic Strike**. A chain that always answered one or the other would
/// pass half of this.
#[test]
fn the_whole_slam_macro_line_picks_slam_early_and_heroic_strike_late() {
    let _data = benilla_formats::wow_data_or_skip!();
    let Some(root) = crate::ui_script::addons::root() else {
        eprintln!("slam-macro probe: no benilla-config/AddOns — nothing to ask");
        return;
    };
    let mut s = load_the_players_ui(&root);
    seat_a_warrior_mid_fight(&mut s, false);

    let ask = |s: &mut UiScript, chunk: &str| -> String {
        s.eval::<String>(&format!(
            "local ok, v = pcall(function() return {chunk} end) return tostring(v)"
        ))
        .unwrap_or_else(|e| format!("<{e}>"))
    };

    // The three inputs the window is computed from, each named so a regression says which moved.
    assert_eq!(
        ask(&mut s, "CleveRoids.GetCurrentShapeshiftIndex()"),
        "1",
        "Battle Stance, which is the `stance:1/3` half of every clause"
    );
    assert_eq!(
        ask(&mut s, "CleveRoids.GetSlamCastTime()"),
        "2.5",
        "the cast time came off the scanning tooltip, not the addon's 2.5 s fallback — against a \
         2.70 s swing the fallback leaves a 7% window instead of 44%, which in play reads as \
         `[noslamclip]` never being true at all"
    );

    // **Before the first swing of the session**, and this is the state a player meets when he
    // opens on a mob with this macro. `st_timerMax` is SP_SwingTimer's `ADDON_LOADED` latch, which
    // is whatever `UnitAttackSpeed` answered before `feed_char`'s first push — the
    // `VANILLA_SWING_MS` stand-in — and `st_timer` is still 0, so the whole swing reads as
    // elapsed:
    //
    //   maxSlamStart = 2.0 - 2.50 <= 0 -> window 0%, elapsed 100% -> `[noslamclip]` false ->
    //   Heroic Strike.
    //
    // That is correct of the numbers it has and wrong about the weapon, and it heals on the first
    // auto-attack that lands (below). It is also why the latch is worth a log line
    // (`char_stats::with_unit_stats`): if the sheet never arrives, this *is* the session.
    assert_eq!(ask(&mut s, "st_timerMax"), "2");
    assert_eq!(ask(&mut s, "CleveRoids.GetSwingPercentElapsed()"), "100");
    assert_eq!(ask(&mut s, "CleveRoids.GetSlamWindowPercent()"), "0");
    assert_eq!(
        ask(&mut s, "CleveRoids.ValidateNoSlamClip()"),
        "false",
        "with no swing timer running yet the macro picks Heroic Strike, and nothing is raised \
         about it"
    );

    const LINE: &str = "/cast [noslamclip, stance:1/3] Slam; [slamclip, stance:1/3] Heroic Strike;                         [stance:2] Shield Slam";
    /// Slam, Heroic Strike: the two ids this line can resolve to.
    const SLAM: u32 = 1464;
    const HEROIC_STRIKE: u32 = 78;

    // One auto-attack lands: `st_timer` is full, so none of the swing has elapsed.
    s.fire_event(
        "CHAT_MSG_COMBAT_SELF_HITS",
        vec![benilla_ui::script::ScriptValue::Str(
            "You hit Apprentice Training Dummy for 46.".into(),
        )],
    );
    assert_eq!(
        ask(&mut s, "st_timerMax"),
        "2.7",
        "the swing reached `SP_ST_OnEvent` with a parsable `arg1` and `ResetTimer` replaced the \
         load-time latch with the real weapon speed"
    );
    assert_eq!(ask(&mut s, "CleveRoids.GetSwingPercentElapsed()"), "0");
    assert_eq!(
        ask(&mut s, "CleveRoids.GetSlamWindowPercent()"),
        WINDOW_PCT,
        "(2.70 - 2.50) / 2.70, off the real weapon this time — 0.2 s of a 2.7 s swing"
    );
    let _ = s.take_spell_casts();
    s.fire_event(
        "EXECUTE_CHAT_LINE",
        vec![benilla_ui::script::ScriptValue::Str(LINE.into())],
    );
    assert_eq!(
        s.take_spell_casts(),
        vec![SLAM],
        "at the top of a swing the line has to reach Slam — if this is Heroic Strike, read \
         `GetSwingPercentElapsed` and `GetSlamWindowPercent` above before anything else"
    );

    // 1.6 s later the swing is 59% elapsed, far past the window: the second clause takes it.
    s.tick(1.6);
    assert_eq!(
        ask(&mut s, "CleveRoids.ValidateNoSlamClip()"),
        "false",
        "59% elapsed is past the 7.4% window, so casting Slam now would clip the auto-attack"
    );
    let _ = s.take_spell_casts();
    s.fire_event(
        "EXECUTE_CHAT_LINE",
        vec![benilla_ui::script::ScriptValue::Str(LINE.into())],
    );
    assert_eq!(
        s.take_spell_casts(),
        vec![HEROIC_STRIKE],
        "late in the swing the line has to fall through to Heroic Strike"
    );
}

/// The same line with an **off-hand weapon**, which takes a different road through
/// SP_SwingTimer and is the one shape that can strand the main-hand timer.
///
/// `CheckDamageSource` returns `"MAIN"` on its first line for a two-hander
/// (`SP_SwingTimer.lua:339`), so none of its damage arithmetic runs. Dual-wielding, it instead
/// weighs the hit against `UnitDamage`'s two ranges scaled by the target's armor — and
/// `UnitArmor("target")` answers 0 on any 1.12 client, ours included, because another unit's
/// resistances are not in the public descriptor (the addon says as much at
/// `SP_SwingTimer.lua:299`). So every hit reads `"UNKNOWN"`, and the fall-through is
/// `ClosestSwing == true or HeroicStrikeQueued()` — the first of which is a comparison against a
/// *function* and can never be true, and the second of which is true whenever a Heroic Strike is
/// queued, which this very macro leaves queued. `ResetTimer(true)` then refills the **off-hand**
/// timer and leaves `st_timer` running down to 0, where `GetSwingPercentElapsed` reads 100 and
/// `[noslamclip]` is false for good.
///
/// That loop is the addon's own and reproduces on any client; what this test pins is that we do
/// not *enter* it when the player is two-handed. `has_offhand` is the only input that decides
/// (`ui_char::combat_stats` reads the off-hand slot's template class, so a shield is not a
/// weapon), and `UnitAttackSpeed`'s second return is `nil` on it — which is the whole of
/// `isDualWield()`.
#[test]
fn the_slam_macro_line_holds_up_with_an_off_hand_weapon() {
    let _data = benilla_formats::wow_data_or_skip!();
    let Some(root) = crate::ui_script::addons::root() else {
        return;
    };
    let mut s = load_the_players_ui(&root);
    seat_a_warrior_mid_fight(&mut s, true);
    let ask = |s: &mut UiScript, chunk: &str| -> String {
        s.eval::<String>(&format!(
            "local ok, v = pcall(function() return {chunk} end) return tostring(v)"
        ))
        .unwrap_or_else(|e| format!("<{e}>"))
    };
    assert_eq!(
        ask(&mut s, "select(2, UnitAttackSpeed('player'))"),
        "1.8",
        "an off-hand weapon answers a second speed, and that *is* `isDualWield()`"
    );
    s.fire_event(
        "CHAT_MSG_COMBAT_SELF_HITS",
        vec![benilla_ui::script::ScriptValue::Str(
            "You hit Apprentice Training Dummy for 46.".into(),
        )],
    );
    assert_eq!(
        ask(&mut s, "st_timerMax"),
        "2.6",
        "the main-hand timer still armed: with nothing in an action slot to answer \
         `HeroicStrikeQueued()`, the UNKNOWN branch falls through to `ResetTimer(false)`"
    );
    let _ = s.take_spell_casts();
    s.fire_event(
        "EXECUTE_CHAT_LINE",
        vec![benilla_ui::script::ScriptValue::Str(
            "/cast [noslamclip, stance:1/3] Slam; [slamclip, stance:1/3] Heroic Strike".into(),
        )],
    );
    assert_eq!(s.take_spell_casts(), vec![1464]);
}

/// A warrior in Battle Stance with a target, Slam/Heroic Strike/Shield Slam known and tooltipped,
/// and his own 2.70 s main hand — what the live feeds push and `load_the_players_ui` does not.
/// `offhand` adds a 1.80 s off-hand weapon, which is what `isDualWield()` reads.
fn seat_a_warrior_mid_fight(s: &mut UiScript, offhand: bool) {
    s.set_player_combat_stats(Some(benilla_ui::script::UnitCombatStats {
        main_attack_time_ms: if offhand { 2600 } else { 2700 },
        offhand_attack_time_ms: 1800,
        has_offhand: offhand,
        min_damage: 41.0,
        max_damage: 51.0,
        min_offhand_damage: 20.0,
        max_offhand_damage: 30.0,
        ..Default::default()
    }));
    for (id, name, cast) in [
        (1464u32, "Slam", Some("2.5 sec cast".to_string())),
        (78, "Heroic Strike", None),
        (23922, "Shield Slam", None),
    ] {
        s.set_spell_tooltip(
            id,
            benilla_ui::script::SpellTooltipView {
                name: name.into(),
                rank: Some("Rank 1".into()),
                cost: Some("15 Rage".into()),
                range: Some("Melee Range".into()),
                cast_time: cast,
                description: "Strikes the opponent.".into(),
                ..Default::default()
            },
        );
    }
    s.set_spellbook(benilla_ui::script::SpellBookState {
        tabs: Vec::new(),
        slots: [
            (1464u32, "Slam"),
            (78, "Heroic Strike"),
            (23922, "Shield Slam"),
        ]
        .iter()
        .map(|(id, name)| benilla_ui::script::SpellSlotView {
            spell_id: *id,
            name: (*name).into(),
            ..Default::default()
        })
        .collect(),
    });
    // The three warrior stances, Battle active: `GetCurrentShapeshiftIndex` walks
    // `GetShapeshiftFormInfo` for the active one, and every clause of his macro gates on it.
    s.set_shapeshift_forms(
        [(2457u32, true), (71, false), (2458, false)]
            .iter()
            .map(|(id, active)| benilla_ui::script::ShapeshiftFormView {
                spell_id: *id,
                texture: Some(format!("Interface\\Icons\\Stance_{id}")),
                name: format!("Stance {id}"),
                active: *active,
                castable: true,
                cooldown: None,
            })
            .collect(),
    );
    s.fire_event("UPDATE_SHAPESHIFT_FORMS", vec![]);
    s.set_unit(
        "target",
        Some(UnitState {
            exists: true,
            has_object: true,
            name: Some("Apprentice Training Dummy".into()),
            health: 100,
            max_health: 100,
            level: 14,
            guid: 0x7001,
            ..Default::default()
        }),
    );
}

/// SuperCleveRoidMacros' `[noslamclip]` conditional, end to end, on grom's own interface.
///
/// He reports that `/cast [noslamclip, stance:1/3] Slam; [slamclip, stance:1/3] Heroic Strike`
/// never picks Slam. This drives the whole chain the conditional stands on, because every link in
/// it is a verb or a feed of ours and any one of them could be the cause:
///
///   * `UnitAttackSpeed("player")` — SP_SwingTimer's `GetWeaponSpeed`, and the `(number, nil)`
///     shape for a one-handed weapon that `isDualWield()` keys on.
///   * `CHAT_MSG_COMBAT_SELF_HITS` reaching a registered frame with `arg1` as the composed English
///     sentence. SP_SwingTimer resets its timer on nothing else; `ui_chat::frames::route` is the
///     one function that both tees a line to `WoWCombatLog.txt` and fires the event, so a line in
///     that file means this fire happened.
///   * The spellbook walk `GetSpellName(i, BOOKTYPE_SPELL)` finding Slam.
///   * `GameTooltip:SetSpell` on a **nil-parent scanning tooltip built from
///     `GameTooltipTemplate`**, whose `<name>TextLeft<i>` the addon reads with `getglobal` looking
///     for `"%d+%.?%d* sec cast"`. This is the one that decides the size of the window.
///   * The `<OnUpdate>` delta reaching `SP_ST_OnUpdate(arg1)` as seconds.
///
/// **All five answer correctly** once the sheet is pushed — see [`WINDOW_PCT`] for the window
/// they produce, for the two fixture-and-conclusion mistakes that made earlier revisions of this
/// test read as a clean bill of health while the macro was still picking Heroic Strike every
/// time, and for the cast-time feed that was the real cause. It is the first bullet's edge:
/// before the stats feed has pushed,
/// `UnitAttackSpeed("player")` answered `0`, and SP_SwingTimer's `ADDON_LOADED` arm latches that
/// into `st_timerMax` behind `if not st_timerMax` — where `0` is truthy, so the guard never
/// re-fires. The first write to that global in a session is therefore always the pre-push answer.
///
/// With `0` latched, `CleveRoids.GetSwingPercentElapsed()` answers `nil` (its own `attackSpeed > 0`
/// gate), `GetSlamWindowPercent()` answers 0, and `ValidateNoSlamClip()` takes its "requires
/// SP_SwingTimer" branch and returns false — so `[noslamclip]` is false and `[slamclip]` is true
/// for the session, which is exactly the "it still uses Heroic Strike, with no indication" grom
/// reported. His own `/script` probe is the record:
///
/// ```text
/// st=0 max=0 pct=nil win=0 idx=1
/// ```
///
/// Four readings of one cause: `max` is the latch, `pct` is the gate it fails, `win` is the
/// divide it poisons, and `idx` (Battle Stance) proves the `stance:1/3` half of the macro was
/// never the problem. I had called the latch faithful on the grounds that
/// `reference/1.12-shapes.tsv` has `UnitAttackSpeed` returning exactly 2 values and never none —
/// that is about the *arity*, and says nothing about a `0`, which is a swing speed no 1.12 client
/// can answer (the player's `UNIT_FIELD_BASEATTACKTIME` is in the create block the real client
/// has before `UI_Init`, and a unit with no weapon still carries the engine's 2000).
/// [`benilla_ui::script::VANILLA_SWING_MS`] is now that stand-in in
/// `UnitCombatStats::default()`, which is what the pre-push window reads.
#[test]
fn the_slam_clip_conditional_answers_on_the_players_own_interface() {
    let _data = benilla_formats::wow_data_or_skip!();
    let Some(root) = crate::ui_script::addons::root() else {
        eprintln!("slam-clip probe: no benilla-config/AddOns — nothing to ask");
        return;
    };
    let mut s = load_the_players_ui(&root);
    // What the live feeds push and this loader does not: his own sheet (2.70 s mainhand, no
    // offhand), Slam in the spellbook with its tooltip, and a target to be hitting.
    s.set_player_combat_stats(Some(benilla_ui::script::UnitCombatStats {
        main_attack_time_ms: 2700,
        has_offhand: false,
        min_damage: 41.0,
        max_damage: 51.0,
        ..Default::default()
    }));
    s.set_spell_tooltip(
        1464,
        benilla_ui::script::SpellTooltipView {
            name: "Slam".into(),
            rank: Some("Rank 1".into()),
            cost: Some("15 Rage".into()),
            range: Some("Melee Range".into()),
            cast_time: Some("2.5 sec cast".into()),
            description: "Slams the opponent.".into(),
            ..Default::default()
        },
    );
    s.set_spellbook(benilla_ui::script::SpellBookState {
        tabs: Vec::new(),
        slots: vec![benilla_ui::script::SpellSlotView {
            spell_id: 1464,
            name: "Slam".into(),
            ..Default::default()
        }],
    });
    s.set_unit(
        "target",
        Some(UnitState {
            exists: true,
            has_object: true,
            name: Some("Apprentice Training Dummy".into()),
            health: 100,
            max_health: 100,
            level: 14,
            guid: 0x7001,
            ..Default::default()
        }),
    );

    let ask = |s: &mut UiScript, chunk: &str| -> String {
        s.eval::<String>(&format!(
            "local ok, v = pcall(function() return {chunk} end) return tostring(v)"
        ))
        .unwrap_or_else(|e| format!("<{e}>"))
    };

    // The addon's own swing timer is registered for the event and answerable before any of it.
    assert_eq!(
        ask(
            &mut s,
            "SP_ST_Updater:IsEventRegistered('CHAT_MSG_COMBAT_SELF_HITS')"
        ),
        "true",
        "SP_SwingTimer's updater frame did not register the event it resets on"
    );
    assert_eq!(
        ask(&mut s, "(UnitAttackSpeed('player'))"),
        "2.7",
        "the sheet's mainhand speed, which is the swing the window is a fraction of"
    );
    assert_eq!(
        ask(&mut s, "select(2, UnitAttackSpeed('player'))"),
        "nil",
        "no offhand is `nil`, not 0 — `isDualWield()` is exactly this test"
    );
    // The scanning tooltip: a nil parent, the shipped template, and `getglobal` down the lines.
    assert_eq!(
        ask(&mut s, "CleveRoids.GetSlamCastTime()"),
        "2.5",
        "the cast time came off the scanning tooltip. On this realm it happens to equal the \
         addon's own 2.5 s fallback, so a scan that silently failed would read identically — what \
         this pins is that the `sec cast` line is reachable at all through a nil-parent \
         `GameTooltipTemplate`. [`WINDOW_PCT`] carries where the 2.5 comes from"
    );
    // The latch, before any swing. This loader runs the addon walk before the `set_*` calls
    // above, exactly as `load_ingame_ui_on_world_entry` runs it before any feed system — so this
    // assertion is the live pre-push window, and `"0"` here is the bug he played.
    assert_eq!(
        ask(&mut s, "st_timerMax"),
        "2",
        "SP_SwingTimer's ADDON_LOADED arm latches whatever `UnitAttackSpeed` answers before the          feed pushes, once and for the session — so that answer has to be a swing speed"
    );
    // ...and the conditional still answers, which is the point of the stand-in: a swing that is
    // not running reads as fully elapsed, so `[noslamclip]` is false out of combat, as it is in
    // the reference. What it must not do is answer `nil` and print "requires SP_SwingTimer".
    assert_eq!(
        ask(&mut s, "CleveRoids.GetSwingPercentElapsed()"),
        "100",
        "a drained swing timer is 100% elapsed, not an unanswerable `nil`"
    );
    assert_eq!(
        ask(&mut s, "CleveRoids.ValidateNoSlamClip()"),
        "false",
        "with no swing in flight the window is shut — false, by the window math rather than by          the addon's own \"this conditional needs a swing timer\" bail"
    );
    assert!(
        !ask(&mut s, "CleveRoids._slamClipErrorShown").starts_with('1'),
        "`ValidateNoSlamClip` took its no-swing-timer branch and told him in chat to go install          the addon he already has"
    );

    // One auto-attack lands, exactly as `ui_chat::frames::route` fires it.
    s.fire_event(
        "CHAT_MSG_COMBAT_SELF_HITS",
        vec![benilla_ui::script::ScriptValue::Str(
            "You hit Apprentice Training Dummy for 46.".into(),
        )],
    );
    assert_eq!(
        ask(&mut s, "st_timerMax"),
        "2.7",
        "the swing reached SP_ST_OnEvent with a parsable `arg1` and reset the timer"
    );
    assert_eq!(
        ask(&mut s, "CleveRoids.GetSwingPercentElapsed()"),
        "0",
        "at the top of a swing, none of it has elapsed"
    );
    assert_eq!(
        ask(&mut s, "CleveRoids.GetSlamWindowPercent()"),
        WINDOW_PCT,
        "(2.70 - 2.50) / 2.70 — the share of the swing in which Slam still beats the \
         auto-attack: 0.2 s of 2.7, off the untalented cast time seeded above"
    );
    assert_eq!(
        ask(&mut s, "CleveRoids.ValidateNoSlamClip()"),
        "true",
        "**the conditional itself**: at the top of a swing `[noslamclip]` is true, so the macro's \
         first clause is the one that should fire"
    );

    // And the same chain on the cast time a 2/2 Improved Slam warrior's client actually reports,
    // which is the half this client used to get wrong: the only input that moves is the `sec
    // cast` line, and it has to move the window from 0.2 s of the swing to 0.7 s.
    // `RefreshSlamCastTime` is the addon's own invalidator — its scan is cached for 2 s, and a
    // test that re-pushed the tooltip without it would measure the stale value and pass.
    s.set_spell_tooltip(
        1464,
        benilla_ui::script::SpellTooltipView {
            name: "Slam".into(),
            rank: Some("Rank 1".into()),
            cost: Some("15 Rage".into()),
            range: Some("Melee Range".into()),
            cast_time: Some("2 sec cast".into()),
            description: "Slams the opponent.".into(),
            ..Default::default()
        },
    );
    let _ = s.eval::<()>("CleveRoids.RefreshSlamCastTime()");
    assert_eq!(
        ask(&mut s, "CleveRoids.GetSlamCastTime()"),
        "2",
        "`\"2 sec cast\"` parses — the addon's own regex is `(%d+%.?%d*) sec cast`, so the \
         `%.3g` template's bare `2` has to match as readily as `2.5`"
    );
    assert_eq!(
        ask(&mut s, "CleveRoids.GetSlamWindowPercent()"),
        WINDOW_PCT_TALENTED,
        "(2.70 - 2.00) / 2.70 — 0.7 s of a 2.7 s swing. This is the number his client should \
         have been showing all along, and the only thing that changed to get it is the cast line"
    );

    // The `<OnUpdate>` delta: the timer has to run down in real seconds, or the window never
    // closes and `[slamclip]` never takes over.
    for _ in 0..6 {
        s.tick(1.0 / 60.0);
    }
    let left: f64 = s.eval("return st_timer").expect("st_timer");
    assert!(
        (left - (2.7 - 6.0 / 60.0)).abs() < 1e-3,
        "six frames of 1/60 s should leave {:.4} s on the swing, not {left:.4} — \
         `SP_ST_OnUpdate(arg1)` is not getting the frame's elapsed seconds",
        2.7 - 6.0 / 60.0,
    );
}

/// What hovering a bag slot costs on the player's interface: the first hover of an item, then the
/// same hover again. grom's 2026-11-13 session paid 34-51 ms on a first bag hover
/// (`pfBag0item6:OnEnter`) and 2-5 ms on every later one, inside `feed_ui_input` — a whole-frame
/// hitch, where the tooltip hooks of pfUI, PrettyOctoTooltip and the item-count module all run.
/// The real font engine measures, as live, so a tooltip line's width is the host's own.
///
/// **What it found.** The text measures were 0.1 ms. The first hover's cost was `frame:GetWidth`
/// at 0.5-2 ms a call, because the tooltip had just adopted XML-declared line cells by replacing
/// their anchors and giving up naming the graph (`tooltip/mod.rs`): 2-5 whole-graph derivations,
/// ~8 ms each on this interface, 25 of the 38 in his session. Re-pointed as `SetPoint` does,
/// the first hovers went 43 → 12 ms and 40 → 1.5 ms with no derivation, and `WOW_LAYOUT_VERIFY=1`
/// over this bench agrees with the full derivation. What is left of the first 12 ms is addon Lua
/// building its caches (100k `type` calls in one pass).
#[test]
#[ignore = "bench — needs WOW_DATA and the player's AddOns; run explicitly with --release"]
fn bag_hover_bench() {
    benilla_formats::wow_data_or_skip!();
    let Some(root) = crate::ui_script::addons::root() else {
        eprintln!("hover bench: no benilla-config/AddOns — nothing to measure");
        return;
    };
    let mut s = load_the_players_ui(&root);
    // The host measurer, timed: a first hover's size getters either measure (the font engine
    // rasterising a face it has not met) or resolve, and only this tally can tell them apart.
    struct Timed(crate::ui_text::AtlasMeasurer);
    impl benilla_ui::script::TextMeasure for Timed {
        fn measure(&mut self, req: &benilla_ui::script::MeasureRequest) -> (f32, f32, f32) {
            let t = Instant::now();
            let r = self.0.measure(req);
            MEASURE_NS.fetch_add(
                t.elapsed().as_nanos() as u64,
                std::sync::atomic::Ordering::Relaxed,
            );
            MEASURE_N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            r
        }
    }
    if let Some(engine) = crate::ui_text::test_engine(1.0) {
        s.set_text_measurer(Box::new(Timed(crate::ui_text::AtlasMeasurer::new(
            std::sync::Arc::new(std::sync::Mutex::new(engine)),
            1.0,
        ))));
    }
    let frame = |s: &mut UiScript| {
        feed_units(s, Company::Solo);
        s.tick(1.0 / 60.0);
        answer_measures(s);
        s.resolve();
        let _ = s.extract();
    };
    for _ in 0..30 {
        frame(&mut s);
    }
    let _ = s.run("ToggleBackpack()");
    for _ in 0..10 {
        frame(&mut s);
    }
    let _ = s.take_errors();
    let centre = |s: &UiScript, slot: u32| -> Option<(f32, f32)> {
        s.eval::<(Option<f32>, Option<f32>)>(&format!(
            "local b = getglobal('pfBag0item{slot}') or getglobal('ContainerFrame1Item{}')
             if not b or not b:IsVisible() then return nil, nil end
             local x, y = b:GetCenter(); local k = b:GetEffectiveScale()
             return x * k, y * k",
            17 - slot
        ))
        .ok()
        .and_then(|(x, y)| x.zip(y))
    };
    const PARK: (f32, f32) = (2.0, 2.0);
    s.profile_handlers(true, 0.0);
    let _ = s.take_layout_derive_sites();
    for slot in [1u32, 5, 2] {
        let Some((x, y)) = centre(&s, slot) else {
            println!("[hover] slot {slot}: no visible button");
            continue;
        };
        for pass in 0..4 {
            s.mouse_move(PARK.0, PARK.1);
            frame(&mut s);
            verb_reset();
            s.profile_handlers(true, 0.0);
            MEASURE_NS.store(0, std::sync::atomic::Ordering::Relaxed);
            MEASURE_N.store(0, std::sync::atomic::Ordering::Relaxed);
            let (solves0, derives0) = (s.layout_solves(), s.layout_derivations());
            let t = Instant::now();
            s.mouse_move(x, y);
            let enter = ms(t);
            println!(
                "[hover]   inside the enter: {} measures {:.2} ms · {} solves · {} derives",
                MEASURE_N.load(std::sync::atomic::Ordering::Relaxed),
                MEASURE_NS.load(std::sync::atomic::Ordering::Relaxed) as f64 / 1e6,
                s.layout_solves() - solves0,
                s.layout_derivations() - derives0,
            );
            let t = Instant::now();
            frame(&mut s);
            let after = ms(t);
            println!(
                "[hover] slot {slot} pass {pass}: enter {enter:.2} ms, next frame {after:.2} ms \
                 (tooltip shown {})",
                s.eval::<bool>(
                    "return GameTooltip:IsVisible() == 1 or GameTooltip:IsVisible() == true"
                )
                .unwrap_or(false)
            );
            if pass == 0 || pass == 3 {
                benilla_ui::script::verb_prof::log_report(&format!("slot {slot} pass {pass}"), 14);
                for r in s.handler_profile().iter().take(10) {
                    println!(
                        "[hover]   handler {:9.1} self {:9.1} total {:5} calls  {}:{}",
                        r.self_us, r.total_us, r.calls, r.frame, r.script
                    );
                }
                println!("[hover] derive sites: {:?}", s.take_layout_derive_sites());
            } else {
                let _ = s.take_layout_derive_sites();
            }
        }
    }
    let errs = s.take_errors();
    if let Some(e) = errs.first() {
        println!("[hover] {} error(s); first: {e}", errs.len());
    }
}

static MEASURE_NS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static MEASURE_N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn verb_reset() {
    benilla_ui::script::verb_prof::reset();
}

/// The chat editbox's `OnTextSet`: one call cost 67-81 ms twice in grom's 11-13 session. It is a
/// first `/w Name` — WIM builds that name's window inside the text set, and pfUI's skin re-styles
/// it on show. The window's `Show` raises it (it is toplevel), the raise resolves layout, and that
/// resolve followed a derivation in which the skin's cleared close-button textures had left the
/// roster: a node death, which solved every frame (20 of 35 ms). Now its readers alone. What is
/// left is two derivations, about 6 ms each (`one derive` prices one): the window's first id fetch
/// with its regions already built, and pfUI's `classicon:SetParent`.
#[test]
#[ignore = "bench — needs WOW_DATA and the player's AddOns; run explicitly with --release"]
fn chat_text_set_bench() {
    benilla_formats::wow_data_or_skip!();
    let Some(root) = crate::ui_script::addons::root() else {
        return;
    };
    let mut s = load_the_players_ui(&root);
    let frame = |s: &mut UiScript| {
        feed_units(s, Company::Solo);
        s.tick(1.0 / 60.0);
        answer_measures(s);
        s.resolve();
        let _ = s.extract();
    };
    for _ in 0..30 {
        frame(&mut s);
    }
    let _ = s.take_errors();
    for _ in 0..3 {
        let _ = s.run("local t = UIParent:CreateTexture(); t:SetParent(WorldFrame)");
        let d0 = s.layout_derivations();
        let t = Instant::now();
        s.resolve();
        println!(
            "[chat] one derive: {:.2} ms ({} derives)",
            ms(t),
            s.layout_derivations() - d0
        );
    }
    for (tag, lua) in [
        ("open", "ChatFrame_OpenChat('')"),
        ("set plain", "ChatFrameEditBox:SetText('hello')"),
        ("set /r", "ChatFrameEditBox:SetText('/r ')"),
        ("set /w", "ChatFrameEditBox:SetText('/w Bob ')"),
        ("set /w again", "ChatFrameEditBox:SetText('/w Bob ')"),
        ("parse 0", "ChatEdit_ParseText(ChatFrameEditBox, 0)"),
        ("set empty", "ChatFrameEditBox:SetText('')"),
        (
            "reply",
            "ChatEdit_SetLastTellTarget(ChatFrameEditBox, 'Bob'); ChatFrame_ReplyTell()",
        ),
    ] {
        for pass in 0..2 {
            frame(&mut s);
            verb_reset();
            s.profile_handlers(true, 0.0);
            let _ = s.take_layout_derive_sites();
            let (solves0, derives0) = (s.layout_solves(), s.layout_derivations());
            let t = Instant::now();
            let r = s.run(lua);
            let took = ms(t);
            println!(
                "[chat] {tag} pass {pass}: {took:.2} ms {:?} · {} solves · {} derives · sites {:?}",
                r.err(),
                s.layout_solves() - solves0,
                s.layout_derivations() - derives0,
                s.take_layout_derive_sites()
            );
            if took > 5.0 {
                benilla_ui::script::verb_prof::log_report(&format!("{tag} {pass}"), 12);
                for r in s.handler_profile().iter().take(6) {
                    println!(
                        "[chat]   handler {:9.1} self {:9.1} total {:5} calls  {}:{}",
                        r.self_us, r.total_us, r.calls, r.frame, r.script
                    );
                }
            }
        }
    }
    let errs = s.take_errors();
    println!("[chat] {} error(s); first: {:?}", errs.len(), errs.first());
}
