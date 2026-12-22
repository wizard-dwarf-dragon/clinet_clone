//! Deterministic capture mode: with `$WOW_CAPTURE=<scenario>` the app boots server-less, pins the
//! game clock and the camera to a named viewpoint, waits for the rendered image to stop changing,
//! writes one PNG of the primary window to `$WOW_CAPTURE_OUT` and exits. `scripts/visual.sh`
//! drives it and `image-compare` diffs the shots against baselines.
//!
//! Captures are rendered game art: they live under the gitignored `target/visual/`.
//!
//! Two mechanisms make a capture reproducible:
//! 1. The shutter waits for the image itself to stop changing ([`STABLE_FRAMES`], [`FrameWatch`]),
//!    compared byte for byte off the framebuffer, so streaming, pipeline warm-up and late loads
//!    are all waited out.
//! 2. The game clock is frozen ([`CAPTURE_FRAME_DT`], [`hold_clock`]) while the scene builds, then
//!    released for exactly [`age_frames`] fixed steps, so the shot's sim age is the same on any
//!    machine.
//!
//! Neither fixes the residual flake: a few scenarios land in one of two stable states, because
//! draw order among coplanar equal-depth batches follows spawn order, which follows thread-pool
//! load completion. It is a renderer defect the harness reports; waiting longer cannot gate it
//! away. `creature-indoor-front` is one: two runs of one build differ at MAE 4.518, confined to
//! the subject's brightness, so a 4.518 there is the flake, not the change under test. Each golden
//! water scene's own two-state patches are in the first comment of its region file,
//! `scripts/water_regions/<scene>.toml`.
//!
//! ## Bursts
//! `$WOW_CAPTURE_BURST=<n>` writes `n` shots after the age instead of one, `<stem>-000.png`,
//! `<stem>-001.png`, … beside `$WOW_CAPTURE_OUT`, spaced `$WOW_CAPTURE_BURST_EVERY` fixed steps
//! apart ([`BURST_EVERY`]). The clock is held while each shot is saved and released for exactly
//! that many steps between two, so shot `i` stands `i·every` steps after shot 0 on any machine:
//! at [`age_frames`] `+ i·every` steps on a scene, and `i·every` steps past the fixture's own age on
//! a fixture viewer (`fxview`, `waterfx`). The log gives each shot's clock (a fixture's own age),
//! and the capture fails unless every shot's file is written: a run first removes the files an
//! earlier capture to the same path left ([`clear_old_shots`]). A single shot has no time in it; a
//! rate is measured across a burst.
//!
//! A scene's burst writes `<stem>.poses.csv` beside its shots, each shot's camera eye and look-at
//! in raw WoW coords. `$WOW_CAPTURE_PAN=<yaw>[,<pitch>]`, or a scene's own pan
//! ([`scenarios::scene_pan`]), sweeps the view that many degrees either side of the scene's over
//! the burst ([`pan_pose`]), the eye fixed. A dive scene ([`scenarios::scene_dive`]) stands its eye
//! on the water surface found under it in the loaded liquid, and its burst sweeps the eye's height
//! over that surface ([`shot_pose`]).
//!
//! ## Running one capture by hand
//! Run through Cargo, never a bare `target/debug/modernclient`, which may be stale:
//! ```text
//! WOW_CAPTURE=ui-unitframes \
//!     WOW_CAPTURE_OUT=/tmp/shot.png cargo run -q -p launcher
//! ```
//! `WOW_DATA` is needed only for an install the client does not find on its own
//! (`formats::wow_data`). A `ui-*` scenario opts the player UI in by declaring a `ui:`
//! fixture ([`scenarios::ui_opted_in`]); `WOW_CAPTURE_UI=1` paints the UI over a world scenario,
//! whose baselines are UI-free by default. `WOW_CAPTURE=list` prints the scenario names.

use std::path::Path;
use std::time::{Duration, Instant};

use bevy::camera::visibility::ViewVisibility;
use bevy::prelude::*;
use bevy::render::view::screenshot::Capturing;
use bevy::render::view::screenshot::ScreenshotCaptured;
use bevy::time::TimeUpdateStrategy;

use benilla_assets::coords::wow_to_bevy;

use crate::perf::PerfHud;
use benilla_world::dev_state::DebugState;
use benilla_world::schedule::WorldStage;
use benilla_world::terrain_stream::WorldLoadProgress;
use benilla_world::view::WorldCamera;

mod depth_probe;
mod fixtures;
mod live_shot;
mod phase_probe;
mod pick_probe;
mod probe_auction;
mod probe_bank;
mod probe_bg;
mod probe_bg_queue;
mod probe_binder;
mod probe_book;
mod probe_castcancel;
mod probe_charcreate;
mod probe_charter;
mod probe_chest;
mod probe_clam;
mod probe_crossing;
pub(crate) mod probe_env;
mod probe_gm_ticket;
mod probe_goquest;
mod probe_guard_poi;
mod probe_mail;
mod probe_melee;
mod probe_model_camera;
mod probe_partner;
mod probe_rig;
mod probe_service;
mod probe_stone;
mod probe_taxi;
mod probe_vendor_swap;
mod probes;
mod realm_list;
mod scenarios;
use crate::run_mode::CaptureMode;
pub(crate) use depth_probe::DepthProbePlugin;
use fixtures::{seed_perf_crowd, seed_ui_fixture, seed_wind_player};
pub(crate) use live_shot::LiveShotPlugin;
pub(crate) use phase_probe::PhaseProbePlugin;
pub(crate) use pick_probe::PickProbePlugin;
pub(crate) use probe_auction::ProbeAuctionPlugin;
pub(crate) use probe_bank::ProbeBankPlugin;
pub(crate) use probe_bg::ProbeBgPlugin;
pub(crate) use probe_bg_queue::ProbeBgQueuePlugin;
pub(crate) use probe_binder::ProbeBinderPlugin;
pub(crate) use probe_book::ProbeBookPlugin;
pub(crate) use probe_castcancel::ProbeCastCancelPlugin;
pub(crate) use probe_charcreate::ProbeCharCreatePlugin;
pub(crate) use probe_charter::ProbeCharterPlugin;
pub(crate) use probe_chest::ProbeChestPlugin;
pub(crate) use probe_clam::ProbeClamPlugin;
pub(crate) use probe_crossing::ProbeCrossingPlugin;
pub(crate) use probe_gm_ticket::ProbeGmTicketPlugin;
pub(crate) use probe_goquest::ProbeGoQuestPlugin;
pub(crate) use probe_guard_poi::ProbeGuardPoiPlugin;
pub(crate) use probe_mail::ProbeMailPlugin;
pub(crate) use probe_melee::ProbeMeleePlugin;
pub(crate) use probe_model_camera::ProbeModelCameraPlugin;
pub(crate) use probe_partner::ProbePartnerPlugin;
pub(crate) use probe_rig::ProbeRigPlugin;
pub(crate) use probe_service::ProbeServicePlugin;
pub(crate) use probe_stone::ProbeStonePlugin;
pub(crate) use probe_taxi::ProbeTaxiPlugin;
pub(crate) use probe_vendor_swap::ProbeVendorSwapPlugin;
pub(crate) use probes::{
    fx_draw_census_plugin, DressCensusPlugin, EntityCensusPlugin, GroundCensusPlugin,
    JitterMeterPlugin, LiftCensusPlugin, LiveFpsPlugin, NodeProbePlugin, ParticleCensusPlugin,
    ProbeChatPlugin, ProbeClock, ProbeDragPlugin, ProbeExitPlugin, ProbeFocusPlugin,
    ProbeHoverPlugin, ProbeKeyPlugin, ProbeLuaPlugin, ProbeResizePlugin, RevealAuditPlugin,
    SchedCensusPlugin, StallPlugin, TrailCensusPlugin, UnitVisualsPlugin,
};
pub(crate) use scenarios::ui_opted_in;
use scenarios::GlueScreen;
use scenarios::{Scenario, SubjectKind, UiFixture, GLUE_SCENARIOS, GROUND_EYE, SCENARIOS};

pub(crate) mod fxview;
// The scripted aim, swim-pitch and camera-rig drivers order themselves before `player::control`:
// an instrument may name the gameplay system it drives, gameplay never names the instrument.
mod probe_cam;
mod probe_look;
mod probe_pitch;
pub(crate) mod waterfx;

pub(crate) use probe_cam::ProbeCamPlugin;
pub(crate) use probe_look::ProbeLookPlugin;
pub(crate) use probe_pitch::ProbePitchPlugin;

/// The screen a capture starts on, the dev arm of [`crate::run_mode::start_state`]: a glue capture
/// boots onto its screen, any other capture straight in-world, no capture the login screen.
///
/// One of three readers of `$WOW_CAPTURE`, with `run_mode` and `dev_state::deterministic_run`,
/// one per layer and sharing no symbol: keep them in step.
pub(crate) fn start_state() -> crate::char_select::ClientState {
    match glue_screen() {
        Some(GlueScreen::CharCreate) => crate::char_select::ClientState::CharCreate,
        Some(GlueScreen::Login | GlueScreen::RealmList) => crate::char_select::ClientState::Login,
        None if crate::run_mode::scenario_active() => crate::char_select::ClientState::InWorld,
        None => crate::char_select::ClientState::Login,
    }
}

/// The glue screen `$WOW_CAPTURE` names, if any; read before the plugins build, since it decides
/// the start screen.
fn glue_screen() -> Option<GlueScreen> {
    let name = std::env::var("WOW_CAPTURE").ok()?;
    GLUE_SCENARIOS
        .iter()
        .find(|g| g.name == name)
        .map(|g| g.screen)
}

/// The `fxview` effect viewer: spawn one effect or missile model through the game's own
/// `attach_effect_visuals`, let it run `WOW_FX_AGE` seconds and shoot it from a chosen angle. Not a
/// golden scenario: its output depends on the knobs.
///
/// ```text
/// WOW_CAPTURE=fxview WOW_FX_MODEL='Spells\DemonArmor_Impact_Head.mdx' \
///   WOW_FX_AGE=1.2 WOW_FX_AZ=60 WOW_FX_EL=15 WOW_CAPTURE_OUT=/tmp/fx.png cargo run -q -p launcher
/// ```
///
/// Three lanes: the effect pool (`WOW_FX_MODEL`), a unit (`WOW_FX_DISPLAY`, the component set a
/// streamed creature gets) and a GameObject (`WOW_FX_GO`, whose sequence `crate::go_anim`'s state
/// machine picks, `0x5f3cb0`). A missing `GAMEOBJECT_STATE` reads as 0, ACTIVE, which on a model
/// with no `Opened` sequence resolves elsewhere.
///
/// Knobs, defaults in parentheses: `WOW_FX_AGE` s after attach (1.0), `WOW_FX_AZ`/`WOW_FX_EL`
/// orbit degrees (0/10), `WOW_FX_DIST` yd (5), `WOW_FX_FLY` yd/s along the facing (0),
/// `WOW_FX_YAW` degrees (0), `WOW_FX_TURN` deg/s after spawn (0), `WOW_FX_GROUND=1` seats it on
/// the terrain for ground decals, `WOW_FX_HOLD=1` keeps it past one sequence pass,
/// `WOW_FX_MINUTE` the clock (720).
#[derive(Resource)]
pub(crate) struct FxViewRequest {
    pub(crate) model_path: String,
    /// `WOW_FX_DISPLAY`: spawn the subject as a unit with this `CreatureDisplayInfo` id, the A/B
    /// that says whether a defect is the model's or the unit path's; `WOW_FX_MODEL` is optional.
    pub(crate) display: Option<u32>,
    /// `WOW_FX_GO`: spawn the subject as a GameObject with this `GameObjectDisplayInfo` id, the
    /// lane a placed trap renders through.
    pub(crate) go: Option<u32>,
    /// `WOW_FX_GO_STATE`: the descriptor's `GAMEOBJECT_STATE`, default 1 READY, the state vmangos
    /// creates a spell-cast trap in (`SpellEffects.cpp:5655`); 0 shows what an omitted field reads.
    pub(crate) go_state: u32,
    /// `WOW_FX_GO_TYPE`: the `GAMEOBJECT_TYPE_ID`, default 6 TRAP; decides whether
    /// [`crate::go_anim::go_animates`] runs the state machine at all.
    pub(crate) go_type: u32,
    /// `WOW_FX_SCALE`: the unit lane's wire scale.
    pub(crate) scale: f32,
    pub(crate) age: f32,
    pub(crate) az_deg: f32,
    pub(crate) el_deg: f32,
    pub(crate) dist: f32,
    pub(crate) fly: f32,
    pub(crate) yaw_deg: f32,
    pub(crate) turn: f32,
    pub(crate) ground: bool,
    pub(crate) hold: bool,
    /// `WOW_FX_AT=x,y,z`: a raw WoW point in place of [`FXVIEW_POS`], `WOW_MAP` the map. Ground
    /// decals depend on the surface: footprints need `TerrainType.Flags & 1` (snow, sand).
    pub(crate) at: Option<[f32; 3]>,
    /// `WOW_FX_UP`: yards above the resolved seat, for a model authored below its anchor (Arcane
    /// Intellect's star cluster starts 1.6 yd under it) whose opening the terrain would swallow.
    pub(crate) up: f32,
}

/// The fixture's live state, written by `fxview::drive_fx_view` and `drive_capture`.
#[derive(Resource, Default)]
pub(crate) struct FxViewState {
    /// Set once the scene has settled; the fixture spawns only then, so its age is the one asked.
    pub(crate) armed: bool,
    pub(crate) root: Option<Entity>,
    /// `time.elapsed()` when the visuals attached: the age clock's zero. Exact, so a shot's clock
    /// past it ([`shot_clock`]) is the same on every run; the age checks compare
    /// `attached_at.as_secs_f32()`, the `elapsed_secs()` of that frame.
    pub(crate) attached_at: Option<Duration>,
    /// The root was reaped after one sequence pass, as the game reaps a discrete kit;
    /// `WOW_FX_HOLD=1` disables the reap.
    pub(crate) expired: bool,
}

/// Where the fxview effect spawns: mid-air over the Northshire slope, inside the ground
/// scenario's streamed tiles.
pub(crate) const FXVIEW_POS: [f32; 3] = [-8960.0, -145.0, 90.0];

/// How far the `vista` fixture seats its eye above the given position (yd): a standing human's
/// camera pivot, so a `.go xyz` off the debug panel frames what a player there saw.
const VISTA_EYE_HEIGHT: f32 = 2.0;

/// Print the baseline scenario names, one per line, for `WOW_CAPTURE=list`; `scripts/visual.sh`
/// reads its sweep from this. On-demand fixtures are not listed, except that
/// `WOW_CAPTURE_LIST=water` prints the golden water scenes `scripts/water-shots.sh` sweeps.
pub(crate) fn print_scenario_names() {
    if std::env::var("WOW_CAPTURE_LIST").as_deref() == Ok("water") {
        for name in scenarios::water_scene_names() {
            println!("{name}");
        }
        return;
    }
    for s in SCENARIOS {
        println!("{}", s.name);
    }
}

/// `WOW_CVAR_LATE=<name>=<value>[;…]`: CVars written **after** the scene has settled, then the
/// image re-settled around them.
///
/// `$WOW_CVAR` is the boot form, folded in before the first texture loads. This is the other half,
/// and the only way to measure a setting that claims to apply *in the session*: a lever that is
/// live and one that is latched produce the same boot image, so a boot-time A/B cannot tell them
/// apart. Written here, the world is already built and its textures already resident, so the shot
/// shows what a player dragging the slider would get — and `late == boot` is the whole proof that
/// the live path reaches every texture the loader does.
fn late_cvar_script() -> Option<String> {
    std::env::var("WOW_CVAR_LATE")
        .ok()
        .filter(|s| !s.trim().is_empty())
}

/// Consecutive byte-identical framebuffer readbacks that mean the scene is built: anything still
/// arriving changes the image or does not affect the shot. `$WOW_CAPTURE_STABLE` overrides it.
const STABLE_FRAMES: u32 = 30;

/// The golden water scenes' settle ([`scenarios::water_scene_names`]): they stream in slowly, and
/// [`STABLE_FRAMES`] pass on the one-colour clear frame before the world arrives.
const WATER_STABLE_FRAMES: u32 = 300;

/// The stable run `scene` waits for: `$WOW_CAPTURE_STABLE`, else its own settle.
fn stable_frames(scene: &str) -> u32 {
    std::env::var("WOW_CAPTURE_STABLE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| {
            if scenarios::water_scene_names().any(|n| n == scene) {
                WATER_STABLE_FRAMES
            } else {
                STABLE_FRAMES
            }
        })
}

/// Held frames a scene may take to build before its stable run, so a scene that never settles (a
/// live UI animation) shoots anyway, with a warning that the shot is not reproducible.
const BUILD_CAP_FRAMES: u32 = 1800;

/// The cap on the held build: [`BUILD_CAP_FRAMES`] plus the stable run the shutter waits for, so a
/// longer `$WOW_CAPTURE_STABLE` does not eat into the frames the scene has to build, plus
/// `flat_credit`, the stable runs a golden water scene spent on its clear colour
/// ([`CaptureCtx::flat_credit`]), which are no part of the build.
fn build_cap_frames(scene: &str, flat_credit: u32) -> u32 {
    BUILD_CAP_FRAMES + stable_frames(scene) + flat_credit
}

/// The cap credit after another stable run of `run` frames on the clear colour, at most
/// [`BUILD_CAP_FRAMES`].
fn credit_clear_run(credit: u32, run: u32) -> u32 {
    (credit + run).min(BUILD_CAP_FRAMES)
}

/// How long a world scene's settle waits on its load ([`world_is_loading`]) before it settles on
/// the image alone, as every scene did.
const WORLD_WAIT: Duration = Duration::from_secs(60);

/// A world scene's load is still running: its settle has not begun. The settle and its caps count
/// frames and the load runs on the wall clock, so a window drawing 450 frames a second (focused,
/// unsynced: the owner's settings) spent a 30-frame settle, and a golden water scene's whole cap,
/// on the clear colour before the first tile landed, and a vista shot whatever had arrived.
/// `complete` is `WorldLoadProgress::complete`, `None` with no world plugin.
fn world_is_loading(world_scene: bool, complete: Option<bool>, waited: Duration) -> bool {
    world_scene && complete == Some(false) && waited < WORLD_WAIT
}

/// What a build that has settled, or reached its cap, does with its last frame ([`settle_verdict`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Settle {
    /// Go on to the shot: the frame shows something, or it is a fixture viewer's, whose subject
    /// arms only after the settle.
    Shoot,
    /// A golden water scene still shows its clear colour: the run is credited to the cap
    /// ([`credit_clear_run`]) and the build goes on.
    BuildOn,
    /// One colour on a scene that does not wait for its world: the shot goes on, logged FLAT.
    Flat,
    /// A golden water scene reached its cap on its clear colour: logged FLAT, exit nonzero.
    Failed,
}

/// The verdict on a settled or capped build's last frame: `flat`, every pixel one colour; `waits`,
/// a golden water scene, which builds on until its world is in (its map can show the clear colour
/// for longer than the whole settle: the Kalimdor scenes do); `capped`, the build reached
/// [`build_cap_frames`]; `fixture`, a fixture viewer (`fxview`, `waterfx`).
fn settle_verdict(flat: bool, waits: bool, capped: bool, fixture: bool) -> Settle {
    if !flat {
        Settle::Shoot
    } else if waits && !capped {
        Settle::BuildOn
    } else if fixture {
        Settle::Shoot
    } else if waits {
        Settle::Failed
    } else {
        Settle::Flat
    }
}

/// Wall-clock ceiling on a capture run, past which it exits with an error. The other bounds count
/// frames, and macOS can stop granting drawables to a window it is not compositing (about 1 s per
/// `-[CAMetalLayer nextDrawable]`), which stretches the frame caps to half an hour.
const DEADLINE_SECS: u64 = 300;

/// The effective ceiling: `$WOW_CAPTURE_DEADLINE=<secs>`, `0` to disable.
fn capture_deadline() -> Option<Duration> {
    let secs = std::env::var("WOW_CAPTURE_DEADLINE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(DEADLINE_SECS);
    (secs > 0).then(|| Duration::from_secs(secs))
}

/// Steps of [`CAPTURE_FRAME_DT`] the sims run once the scene is built: the shot's sim age. 150 is
/// 2.5 s, past the 2 s spawn fade (`model_fade::APPEAR_FADE_SECS`) and a flame pool's particle
/// lifetime. `$WOW_CAPTURE_AGE` overrides it for a scene that fills slowly (snow wants ~660).
const AGE_FRAMES: u32 = 150;

/// The golden water scenes' age ([`scenarios::water_scene_names`]): the water probe takes its
/// first cubes 2 s into the age and a slot at a time after that, so a 2.5 s shot races them; at
/// 1000 steps (16.7 s) every cube is in and the shot repeats byte for byte outside the scene's
/// two-state patches (its region file's first comment, `scripts/water_regions/<scene>.toml`).
const WATER_AGE_FRAMES: u32 = 1000;

/// The age `scene` runs: `$WOW_CAPTURE_AGE`, else its own.
fn age_frames(scene: &str) -> u32 {
    std::env::var("WOW_CAPTURE_AGE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| {
            if scenarios::water_scene_names().any(|n| n == scene) {
                WATER_AGE_FRAMES
            } else {
                AGE_FRAMES
            }
        })
}

/// The frozen clock's step, 1/60 s per capture frame, so everything integrated in seconds reaches
/// the shutter in the same state every run. On a live clock two runs of one build differ by up to
/// MAE 0.009, as much as a real render change.
const CAPTURE_FRAME_DT: Duration = Duration::from_nanos(16_666_667);

/// Fixed clock steps between two burst shots, 1/30 s: `$WOW_CAPTURE_BURST_EVERY` overrides it.
const BURST_EVERY: u32 = 2;

/// `$WOW_CAPTURE_BURST`: shots written after the age, 0 for the one shot at `$WOW_CAPTURE_OUT`.
fn burst_shots() -> u32 {
    std::env::var("WOW_CAPTURE_BURST")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0)
}

/// `$WOW_CAPTURE_BURST_EVERY`, at least one step, since the clock runs at least one between shots.
fn burst_every() -> u32 {
    std::env::var("WOW_CAPTURE_BURST_EVERY")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(BURST_EVERY)
        .max(1)
}

/// A burst's pan, `[yaw, pitch]` degrees either side of the view: `$WOW_CAPTURE_PAN=<yaw>[,<pitch>]`,
/// else the scene's own ([`scenarios::scene_pan`]).
fn burst_pan(scene: &str) -> Option<[f32; 2]> {
    std::env::var("WOW_CAPTURE_PAN")
        .ok()
        .and_then(|v| {
            let c: Vec<f32> = v.split(',').filter_map(|p| p.trim().parse().ok()).collect();
            match c.as_slice() {
                [yaw] => Some([*yaw, 0.0]),
                [yaw, pitch] => Some([*yaw, *pitch]),
                _ => None,
            }
        })
        .or_else(|| scenarios::scene_pan(scene))
}

/// Burst shot `shot` of `shots` on a pan: the look-at point turned about the fixed eye, its
/// heading and elevation swept linearly from `−pan` to `+pan` degrees over the burst, at the same
/// distance. Raw WoW coords (Z up, headings counter-clockwise from +X). Without a pan, or for a
/// single shot, the scene's own `look`.
fn pan_pose(
    eye: [f32; 3],
    look: [f32; 3],
    pan: Option<[f32; 2]>,
    shot: u32,
    shots: u32,
) -> [f32; 3] {
    let Some([yaw, pitch]) = pan.filter(|_| shots > 1) else {
        return look;
    };
    let s = 2.0 * shot as f32 / (shots - 1) as f32 - 1.0;
    let d = Vec3::from(look) - Vec3::from(eye);
    let len = d.length();
    let heading = d.y.atan2(d.x) + (s * yaw).to_radians();
    let elev = (d.z / len).clamp(-1.0, 1.0).asin() + (s * pitch).to_radians();
    let dir = Vec3::new(
        elev.cos() * heading.cos(),
        elev.cos() * heading.sin(),
        elev.sin(),
    );
    (Vec3::from(eye) + dir * len).to_array()
}

/// Burst shot `shot` of `shots`: the camera's eye and look-at, raw WoW coords. A dive scene's eye
/// stands its [`scenarios::scene_dive`] height over the water `surface` under it, swept linearly
/// from the first to the last over a burst, and the look-at moves with it, so the view keeps its
/// direction; until the surface is found, the scene's own eye. Then the pan ([`pan_pose`]).
fn shot_pose(
    scenario: &Scenario,
    pan: Option<[f32; 2]>,
    dive: Option<[f32; 2]>,
    surface: Option<f32>,
    shot: u32,
    shots: u32,
) -> ([f32; 3], [f32; 3]) {
    let (mut eye, mut look) = (scenario.eye, scenario.look);
    if let (Some([first, last]), Some(z)) = (dive, surface) {
        let s = if shots > 1 {
            shot as f32 / (shots - 1) as f32
        } else {
            0.0
        };
        let dz = z + first + (last - first) * s - eye[2];
        eye[2] += dz;
        look[2] += dz;
    }
    (eye, pan_pose(eye, look, pan, shot, shots))
}

/// A dive scene's water surface: the loaded liquid's height under its eye
/// ([`benilla_world::world_point::WorldPoint::water_surface_at`]), read each frame until a surface answers, then kept. Logged
/// once, so the capture's log says where the eye stood.
fn find_dive_surface(mut ctx: ResMut<CaptureCtx>, world: benilla_world::world_point::WorldPoint) {
    let (Some(scenario), Some([first, last]), None) = (ctx.scenario, ctx.dive, ctx.surface) else {
        return;
    };
    let Some(z) = world.water_surface_at(benilla_world::world_point::Subject::Eye, scenario.eye)
    else {
        return;
    };
    info!(
        "capture: {}: the water surface at ({:.1}, {:.1}) is z {z:.3}; the eye stands {first:+} \
         to {last:+} yd over it",
        scenario.name, scenario.eye[0], scenario.eye[1],
    );
    ctx.surface = Some(z);
}

/// `<stem>.poses.csv` beside a burst's shots: `shot,ex,ey,ez,lx,ly,lz`, each shot's camera eye and
/// look-at in raw WoW coords, which the pan rows of `scripts/water_metrics.py` reproject through.
fn write_poses(ctx: &CaptureCtx, scenario: &Scenario) -> std::io::Result<()> {
    let mut csv = String::from("shot,ex,ey,ez,lx,ly,lz\n");
    for shot in 0..ctx.burst {
        let (e, l) = shot_pose(scenario, ctx.pan, ctx.dive, ctx.surface, shot, ctx.burst);
        csv.push_str(&format!(
            "{shot},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3}\n",
            e[0], e[1], e[2], l[0], l[1], l[2]
        ));
    }
    std::fs::write(Path::new(&ctx.out).with_extension("poses.csv"), csv)
}

/// Whether `name` is a burst shot of `stem`: `<stem>-NNN.<ext>`, three digits or more.
fn is_burst_shot(name: &str, stem: &str, ext: &str) -> bool {
    name.strip_prefix(stem)
        .and_then(|r| r.strip_prefix('-'))
        .and_then(|r| r.strip_suffix(ext))
        .and_then(|r| r.strip_suffix('.'))
        .is_some_and(|n| n.len() >= 3 && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Remove what an earlier capture to `out` left, so the exit's check that every shot was written
/// and a reader of the series see this run's files alone: the shot at `out`, or for a burst every
/// `<stem>-NNN` shot beside it, however long that burst was, and its poses. A still leaves a burst
/// of the same stem in place, and a burst a still.
fn clear_old_shots(out: &str, burst: u32) -> std::io::Result<()> {
    let gone = |p: &Path| match std::fs::remove_file(p) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    };
    let path = Path::new(out);
    if burst == 0 {
        return gone(path);
    }
    gone(&path.with_extension("poses.csv"))?;
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let ext = path
        .extension()
        .unwrap_or(std::ffi::OsStr::new("png"))
        .to_string_lossy();
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        if entry
            .file_name()
            .to_str()
            .is_some_and(|n| is_burst_shot(n, &stem, &ext))
        {
            gone(&entry.path())?;
        }
    }
    Ok(())
}

/// A shot's clock for the log: a fixture's age, the virtual clock past the moment its visuals
/// attached, which is the same on every run; else the virtual clock, which the frozen build makes
/// the scene's age.
fn shot_clock(game_time: &Time, fx: Option<&FxViewState>) -> f64 {
    let now = game_time.elapsed();
    fx.and_then(|s| s.attached_at)
        .map_or(now, |t0| now.saturating_sub(t0))
        .as_secs_f64()
}

/// Burst shot `shot`'s file: `<stem>-NNN.<ext>` beside `out`.
fn burst_path(out: &str, shot: u32) -> String {
    let path = Path::new(out);
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let ext = path
        .extension()
        .unwrap_or(std::ffi::OsStr::new("png"))
        .to_string_lossy();
    path.with_file_name(format!("{stem}-{shot:03}.{ext}"))
        .to_string_lossy()
        .into_owned()
}

/// Cap on frames waiting for the screenshot save, so a capture never hangs.
const SAVE_TIMEOUT_FRAMES: u32 = 120;
/// A couple of grace frames after the save completes before exiting, so the file is flushed.
const EXIT_GRACE_FRAMES: u32 = 3;

/// Frames the perf probe discards after uncapping vsync (present-mode switch + pipeline settle).
const PROBE_WARMUP_FRAMES: u32 = 60;

/// Marks a stability readback, so [`Phase::Saving`]'s wait cannot mistake it for the shot.
#[derive(Component)]
struct StabilityShot;

/// The image-stability tracker. Compares whole bytes, not a hash: a `memcmp` is free next to the
/// readback and needs no collision argument.
#[derive(Resource, Default)]
struct FrameWatch {
    prev: Option<Vec<u8>>,
    stable: u32,
    /// A readback is outstanding; only one at a time, so `stable` counts distinct frames.
    in_flight: bool,
}

/// Observer for a stability readback: compare against the previous frame, count, and free the slot.
fn watch_frame(shot: On<ScreenshotCaptured>, mut watch: ResMut<FrameWatch>) {
    watch.in_flight = false;
    let Some(bytes) = shot.image.data.as_ref() else {
        return; // no payload (a zero-sized target): no evidence
    };
    watch.stable = if watch.prev.as_deref() == Some(bytes.as_slice()) {
        watch.stable + 1
    } else {
        0
    };
    watch.prev = Some(bytes.clone());
}

/// Capture lifecycle. Advances one step per frame in [`drive_capture`].
#[derive(Clone, Copy)]
enum Phase {
    /// Clock held; waiting for the image to stop changing ([`STABLE_FRAMES`]).
    Building(u32),
    /// Clock released: running exactly [`age_frames`] steps of [`CAPTURE_FRAME_DT`].
    Aging(u32),
    /// Fixture viewers only: fixture armed, waiting for it to attach and reach its age.
    FxAging,
    /// Perf probe (`$WOW_FPS_PROBE`): vsync off, discarding warm-up frames.
    ProbeWarmup(u32),
    /// Perf probe: sampling frame times, then print and exit.
    Probing(u32),
    /// Screenshot requested; waiting for the async save's `Capturing` marker to appear and clear.
    Saving { frames: u32, seen: bool },
    /// Burst only: clock released between two shots, running [`CaptureCtx::burst_every`] steps.
    Stepping(u32),
    /// Save done; a few grace frames, then `AppExit`.
    Done(u32),
}

#[derive(Resource)]
struct CaptureCtx {
    /// The in-world viewpoint; `None` for a glue-screen capture, which has no world.
    scenario: Option<Scenario>,
    /// The scenario's name, for the output path and the probe line.
    name: &'static str,
    out: String,
    /// [`burst_shots`]: shots after the age, 0 for the one shot at `out`.
    burst: u32,
    /// [`burst_every`]: fixed clock steps between two burst shots.
    burst_every: u32,
    /// [`burst_pan`] on a burst, else `None`.
    pan: Option<[f32; 2]>,
    /// [`scenarios::scene_dive`]: the eye's height over the water surface, first and last shot.
    dive: Option<[f32; 2]>,
    /// A dive scene's water surface under its eye, WoW Z, once [`find_dive_surface`] finds it.
    surface: Option<f32>,
    /// A golden water scene's settle met a one-colour frame and built on (logged once).
    waited_flat: bool,
    /// The frames of the stable runs a golden water scene spent on its clear colour, which extend
    /// its build cap ([`build_cap_frames`]), up to [`BUILD_CAP_FRAMES`] of them.
    flat_credit: u32,
    /// The burst shot being taken, `0..burst`.
    shot: u32,
    phase: Phase,
    /// The UI fixture is seeded ([`seed_ui_fixture`]).
    ui_seeded: bool,
    /// `$WOW_FPS_PROBE`: sample this many frames, vsync off, and print frame-time stats and scene
    /// counts instead of screenshotting; 0 is a normal capture.
    probe_frames: u32,
    /// The frozen clock ([`CAPTURE_FRAME_DT`]) is in force. A screenshot run keeps it to the end; a
    /// perf probe builds and ages frozen like a capture, so it measures a scene of the same age on
    /// any machine, then drops it because its measurement is the real frame cost.
    frozen_clock: bool,
    /// `$WOW_RESIZE` is applied (once, at first settle).
    resized: bool,
    /// `$WOW_CVAR_LATE` is applied (once, at first settle).
    late_cvars: bool,
    /// [`quality_switches`]: the tiers still to switch to, one per settle, in order.
    quality_switches: Vec<benilla_world::liquid::WaterQuality>,
    probe_samples: Vec<f32>,
    /// The `$WOW_GPU_MS=1` meter's GPU milliseconds over the window; empty when it is off.
    gpu_samples: Vec<f32>,
    /// Process CPU seconds at the first sample, the baseline for the probe line's `cpu_ms`.
    probe_cpu_start: Option<f64>,
    /// [`probe_travel`]: when the probe's camera set off, at its first sample.
    travel_from: Option<Instant>,
    /// [`vista_via`]: how many of its stops the camera has left, and when it left the last.
    via_left: (usize, Option<Instant>),
    /// Wall-clock start of the run ([`capture_deadline`]). A real [`Instant`]: under the frozen
    /// clock `Time<Real>` is itself manual and would only count frames.
    started: Instant,
    deadline: Option<Duration>,
    /// Frames [`drive_capture`] has run, the denominator of the deadline message's rate.
    frames: u32,
    /// The deadline already fired; `AppExit` is written and no phase advances again.
    bailed: bool,
}

impl CaptureCtx {
    /// Where the shot being taken goes: `out`, or the burst shot's [`burst_path`].
    fn shot_path(&self) -> String {
        if self.burst == 0 {
            self.out.clone()
        } else {
            burst_path(&self.out, self.shot)
        }
    }

    /// Every file the capture writes, in shot order: `out`, or each burst shot's [`burst_path`].
    fn shot_paths(&self) -> Vec<String> {
        if self.burst == 0 {
            vec![self.out.clone()]
        } else {
            (0..self.burst).map(|i| burst_path(&self.out, i)).collect()
        }
    }
}

/// `$WOW_RESIZE=WxH`: resize the window (logical px) once the image first settles, then settle
/// again before shooting.
fn resize_request() -> Option<(u32, u32)> {
    let v = std::env::var("WOW_RESIZE").ok()?;
    let (w, h) = v.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?))
}

/// `$WOW_WATER_QUALITY_SWITCH=<tier>[,<tier>…]`: each time the image settles, set `waterQuality`
/// to the next tier (a number or a name, [`benilla_world::liquid::WaterQuality::parse`]) as
/// `/console waterQuality` would, then settle again; the shot is taken at the last. The boot tier
/// is `$WOW_WATER_QUALITY`'s.
fn quality_switches() -> Vec<benilla_world::liquid::WaterQuality> {
    std::env::var("WOW_WATER_QUALITY_SWITCH")
        .map(|v| {
            v.split(',')
                .filter_map(benilla_world::liquid::WaterQuality::parse)
                .collect()
        })
        .unwrap_or_default()
}

/// The present mode a perf probe uncaps to, shared with the live probe.
///
/// `AutoNoVsync` by default: on macOS/Metal explicit `Immediate` rails near 16.6 ms and takes
/// 1.0-1.5 s drawable stalls, while `AutoNoVsync` uncaps when the window server grants it; when
/// it does not, `cpu_ms` on the probe line is the metric. `WOW_PROBE_UNCAP=immediate` selects
/// `Immediate`. `WOW_PROBE_UNCAP=vsync` keeps vsync for a sitting whose legs never rail; the vsync
/// wait costs process CPU unevenly, so read it only against a same-mode baseline.
pub(crate) fn probe_uncap_mode() -> bevy::window::PresentMode {
    match std::env::var("WOW_PROBE_UNCAP").as_deref() {
        Ok("immediate") => bevy::window::PresentMode::Immediate,
        Ok("vsync") => bevy::window::PresentMode::AutoVsync,
        _ => bevy::window::PresentMode::AutoNoVsync,
    }
}

pub(crate) struct CapturePlugin;

impl Plugin for CapturePlugin {
    fn build(&self, app: &mut App) {
        // The `waterfx` dummy moves before the foam emitter reads its motion.
        app.add_systems(
            Update,
            (waterfx::spawn, waterfx::drive)
                .chain()
                .before(benilla_world::water_fx::WaterFoamSet)
                .in_set(benilla_world::schedule::WorldStage::Present),
        );
        // The `fxview` driver creates the subject's display-cache entry, so it runs before the
        // frame's display build, after the net stage.
        app.add_systems(
            Update,
            fxview::drive_fx_view
                .in_set(crate::entities::EntityVisualsSet)
                .before(crate::entities::DisplayBuildSet)
                .after(benilla_world::schedule::WorldStage::Net),
        );
        let name = std::env::var("WOW_CAPTURE").unwrap_or_default();
        // A glue capture has no map, viewpoint or fixture; only the shutter is shared.
        let glue = GLUE_SCENARIOS.iter().find(|g| g.name == name).copied();
        if let Some(g) = glue {
            // The preview pick rides `WOW_CHARCREATE_PICK`, and a pick already in the environment
            // wins, so one scenario photographs every race's stage.
            if let Some((race, sex, class)) = g.pick {
                if std::env::var_os("WOW_CHARCREATE_PICK").is_none() {
                    std::env::set_var("WOW_CHARCREATE_PICK", format!("{race},{sex},{class}"));
                }
            }
        }
        // `fxview`, `waterfx`, `vista` and `name-close` are built from knobs, not the tables, and
        // are never in the golden sweep.
        let scenario: Option<Scenario> = if glue.is_some() {
            None
        } else {
            Some(if name == "fxview" {
                let at = std::env::var("WOW_FX_AT").ok().and_then(|v| {
                    let c: Vec<f32> = v.split(',').filter_map(|p| p.trim().parse().ok()).collect();
                    (c.len() == 3).then(|| [c[0], c[1], c[2]])
                });
                let display: Option<u32> = std::env::var("WOW_FX_DISPLAY")
                    .ok()
                    .and_then(|v| v.trim().parse().ok());
                let go: Option<u32> = std::env::var("WOW_FX_GO")
                    .ok()
                    .and_then(|v| v.trim().parse().ok());
                let model_path = match (std::env::var("WOW_FX_MODEL"), display.or(go)) {
                    (Ok(p), _) => p,
                    (Err(_), Some(_)) => String::new(), // the id lanes name their own model
                    (Err(_), None) => {
                        eprintln!(
                            "WOW_CAPTURE=fxview needs WOW_FX_MODEL=<internal .mdx/.m2 path>, \
                         WOW_FX_DISPLAY=<CreatureDisplayInfo id> or \
                         WOW_FX_GO=<GameObjectDisplayInfo id>"
                        );
                        std::process::exit(2);
                    }
                };
                let knob = |k: &str, d: f32| {
                    std::env::var(k)
                        .ok()
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(d)
                };
                app.insert_resource(FxViewRequest {
                    model_path,
                    display,
                    go,
                    go_state: knob("WOW_FX_GO_STATE", 1.0) as u32,
                    go_type: knob("WOW_FX_GO_TYPE", 6.0) as u32,
                    scale: knob("WOW_FX_SCALE", 1.0),
                    age: knob("WOW_FX_AGE", 1.0),
                    az_deg: knob("WOW_FX_AZ", 0.0),
                    el_deg: knob("WOW_FX_EL", 10.0),
                    dist: knob("WOW_FX_DIST", 5.0),
                    fly: knob("WOW_FX_FLY", 0.0),
                    yaw_deg: knob("WOW_FX_YAW", 0.0),
                    turn: knob("WOW_FX_TURN", 0.0),
                    ground: knob("WOW_FX_GROUND", 0.0) > 0.5,
                    hold: knob("WOW_FX_HOLD", 0.0) > 0.5,
                    up: knob("WOW_FX_UP", 0.0),
                    at,
                })
                .init_resource::<FxViewState>();
                Scenario {
                    name: "fxview",
                    map: None,
                    eye: GROUND_EYE, // overridden per frame by the orbit in `pin_scene`
                    look: at.unwrap_or(FXVIEW_POS),
                    minute: knob("WOW_FX_MINUTE", 720.0) as u32,
                    ui: None,
                }
            } else if name == "waterfx" {
                // The water-foam viewer: a wading unit over a synthetic lattice, or in real
                // liquid with `WOW_WFX_AT`, on a fixed orbit. Knobs: `WOW_WFX_MODE`
                // (ring|wake|turn), `_SPEED` yd/s, `_HEAD` deg, `_AGE` s, `_DEPTH` yd, and the
                // camera's `_AZ`/`_EL`/`_DIST`.
                let knob = |k: &str, d: f32| {
                    std::env::var(k)
                        .ok()
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(d)
                };
                let mode = match std::env::var("WOW_WFX_MODE").as_deref() {
                    Ok("wake") => waterfx::WfxMode::Wake,
                    Ok("turn") => waterfx::WfxMode::Turn,
                    _ => waterfx::WfxMode::Ring,
                };
                // Rig centre, raw WoW coords: a synthetic surface over the Northshire ground by
                // default; `WOW_WFX_AT` puts it in the real liquid there, `z` its surface.
                let at = std::env::var("WOW_WFX_AT").ok().and_then(|v| {
                    let c: Vec<f32> = v.split(',').filter_map(|p| p.trim().parse().ok()).collect();
                    (c.len() == 3).then(|| [c[0], c[1], c[2]])
                });
                let live = at.is_some();
                let center = at.unwrap_or([-8961.0_f32, -145.0, 95.0]);
                let az = knob("WOW_WFX_AZ", 180.0).to_radians();
                let el = knob("WOW_WFX_EL", 35.0).to_radians();
                let dist = knob("WOW_WFX_DIST", 14.0);
                let eye = [
                    center[0] + dist * el.cos() * az.cos(),
                    center[1] + dist * el.cos() * az.sin(),
                    center[2] + dist * el.sin(),
                ];
                app.insert_resource(waterfx::WaterFxView {
                    mode,
                    speed: knob("WOW_WFX_SPEED", 4.0),
                    heading: knob("WOW_WFX_HEAD", 0.0).to_radians(),
                    age: knob("WOW_WFX_AGE", 1.5),
                    center,
                    depth: knob("WOW_WFX_DEPTH", 0.5),
                    live,
                })
                .init_resource::<FxViewState>();
                Scenario {
                    name: "waterfx",
                    // `WOW_MAP` picks the map for a live rig.
                    map: None,
                    eye,
                    look: center,
                    minute: 720,
                    ui: None,
                }
            } else if name == "vista" {
                // The arbitrary-viewpoint instrument: any position, heading and clock, e.g.
                //
                //   WOW_CAPTURE=vista WOW_VISTA_AT=-5841.9,-3802.4,-59.7 WOW_VISTA_FACE=24 \
                //     WOW_VISTA_MIN=1052 WOW_FARCLIP=320 cargo run -q -p launcher
                //
                // `WOW_VISTA_AT` is the player's feet (the eye sits `VISTA_EYE_HEIGHT` above),
                // `WOW_VISTA_FACE` the debug panel's facing in degrees (0 = +X, counter-clockwise),
                // `WOW_VISTA_PITCH` degrees up (0), `WOW_VISTA_MIN` the game minute (720).
                // `WOW_VISTA_VIA` settles elsewhere on the map first ([`vista_via`]).
                // `WOW_FARCLIP` matches a player's far-clip slider.
                let knob = |k: &str, d: f32| {
                    std::env::var(k)
                        .ok()
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(d)
                };
                let Some(at) = std::env::var("WOW_VISTA_AT").ok().and_then(|v| {
                    let c: Vec<f32> = v.split(',').filter_map(|p| p.trim().parse().ok()).collect();
                    (c.len() == 3).then(|| [c[0], c[1], c[2]])
                }) else {
                    eprintln!("WOW_CAPTURE=vista needs WOW_VISTA_AT=<x,y,z> (raw WoW coords)");
                    std::process::exit(2);
                };
                let face = knob("WOW_VISTA_FACE", 0.0).to_radians();
                let pitch = knob("WOW_VISTA_PITCH", 0.0).to_radians();
                let eye = [at[0], at[1], at[2] + VISTA_EYE_HEIGHT];
                // A look point far enough out that the framing is the heading, not the distance.
                let d = 500.0_f32;
                Scenario {
                    name: "vista",
                    // `WOW_MAP` picks the map (a `Map.dbc` id).
                    map: None,
                    eye,
                    look: [
                        eye[0] + d * pitch.cos() * face.cos(),
                        eye[1] + d * pitch.cos() * face.sin(),
                        eye[2] + d * pitch.sin(),
                    ],
                    minute: knob("WOW_VISTA_MIN", 720.0) as u32,
                    ui: None,
                }
            } else if name == "name-close" {
                // The magnified overhead-name instrument ([`scenarios::NAME_CLOSE_AT`]).
                let knob = |k: &str, d: f32| {
                    std::env::var(k)
                        .ok()
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(d)
                };
                let at = scenarios::NAME_CLOSE_AT;
                // The camera orbits and aims at the name, `WOW_NAME_H` above the unit's feet.
                let name_at = [at[0], at[1], at[2] + knob("WOW_NAME_H", 1.4)];
                let (dist, az, el) = (
                    knob("WOW_NAME_DIST", 4.0),
                    knob("WOW_NAME_AZ", 124.0).to_radians(),
                    knob("WOW_NAME_EL", 8.0).to_radians(),
                );
                Scenario {
                    name: "name-close",
                    map: Some(scenarios::MAP_AZEROTH),
                    eye: [
                        name_at[0] + dist * el.cos() * az.cos(),
                        name_at[1] + dist * el.cos() * az.sin(),
                        name_at[2] + dist * el.sin(),
                    ],
                    look: name_at,
                    minute: 720,
                    ui: Some(UiFixture::NameWater),
                }
            } else if let Some(&s) = SCENARIOS
                .iter()
                .chain(scenarios::ON_DEMAND.iter())
                .find(|s| s.name == name)
            {
                s
            } else {
                let glue_known: Vec<_> = GLUE_SCENARIOS.iter().map(|g| g.name).collect();
                let known: Vec<_> = SCENARIOS
                    .iter()
                    .chain(scenarios::ON_DEMAND.iter())
                    .map(|s| s.name)
                    .collect();
                eprintln!(
                "WOW_CAPTURE={name:?} is not a known scenario; choose one of: {known:?}, {glue_known:?} (or fxview, waterfx, name-close)"
            );
                std::process::exit(2);
            })
        };
        // Seed the map before `world_map::load_world_map` reads `WOW_MAP` at `Startup`, the one
        // place `CurrentMap` is set server-less; a `map: None` instrument leaves the knob alone.
        if let Some(m) = scenario.as_ref().and_then(|s| s.map) {
            std::env::set_var("WOW_MAP", m.to_string());
        }
        // A scene's forced weather rides `WOW_WEATHER`, which the weather tick reads once; a
        // script already in the environment wins.
        if let Some(w) = scenario
            .as_ref()
            .and_then(|s| scenarios::scene_weather(s.name))
        {
            if std::env::var_os("WOW_WEATHER").is_none() {
                std::env::set_var("WOW_WEATHER", w);
            }
        }
        let shot_name = scenario.map(|s| s.name).or(glue.map(|g| g.name)).unwrap();
        let out = std::env::var("WOW_CAPTURE_OUT")
            .unwrap_or_else(|_| format!("target/visual/{shot_name}.png"));
        if let Some(parent) = Path::new(&out).parent() {
            if let Err(e) = std::fs::create_dir_all(parent) {
                eprintln!(
                    "capture: cannot create output dir {}: {e}",
                    parent.display()
                );
                std::process::exit(2);
            }
        }
        let probe_frames = std::env::var("WOW_FPS_PROBE")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        // A perf probe writes no image, so it leaves the files at `out` alone.
        if probe_frames == 0 {
            if let Err(e) = clear_old_shots(&out, burst_shots()) {
                eprintln!("capture: cannot remove an earlier capture's shots at {out}: {e}");
                std::process::exit(2);
            }
        }
        // The frozen clock for every run; a probe switches back to `Automatic` before its first
        // sample, or it would measure a constant 16.67 ms ([`CaptureCtx::frozen_clock`]).
        app.insert_resource(TimeUpdateStrategy::ManualDuration(CAPTURE_FRAME_DT))
            .add_systems(Startup, hold_clock);
        // MONKEY (perf): a probe window opens unfocused, and `WinitSettings::game()` runs an
        // unfocused window at reactive 1/60 s — every probe read 16.7 ms whatever the scene cost.
        if probe_frames > 0 {
            app.insert_resource(bevy::winit::WinitSettings {
                focused_mode: bevy::winit::UpdateMode::Continuous,
                unfocused_mode: bevy::winit::UpdateMode::Continuous,
            });
        }
        app.insert_resource(CaptureMode)
            .init_resource::<FrameWatch>()
            .insert_resource(CaptureCtx {
                scenario,
                name: shot_name,
                out,
                burst: burst_shots(),
                burst_every: burst_every(),
                pan: burst_pan(shot_name).filter(|_| burst_shots() > 1),
                dive: scenario.and_then(|s| scenarios::scene_dive(s.name)),
                surface: None,
                waited_flat: false,
                flat_credit: 0,
                shot: 0,
                phase: Phase::Building(0),
                ui_seeded: false,
                probe_frames,
                frozen_clock: true,
                resized: false,
                late_cvars: false,
                quality_switches: quality_switches(),
                probe_samples: Vec::new(),
                gpu_samples: Vec::new(),
                probe_cpu_start: None,
                travel_from: None,
                via_left: (0, None),
                started: Instant::now(),
                deadline: capture_deadline(),
                frames: 0,
                bailed: false,
            })
            // A dive scene's eye stands on the surface its probe finds,
            // so the probe runs ahead of the pin.
            .add_systems(
                Update,
                (find_dive_surface, pin_scene)
                    .chain()
                    .in_set(WorldStage::Present),
            )
            .add_systems(Update, seed_wind_player)
            .add_systems(
                Update,
                follow_subject
                    .after(crate::player::world_focus::publish_view_focus)
                    .before(WorldStage::Stream),
            )
            // MONKEY (perf): the probe crowd (`WOW_PERF_CROWD`).
            .add_systems(Update, seed_perf_crowd)
            // Before `UnitFeed`: the seed stands in for wire data live play delivers on earlier
            // frames, so the same frame's feeds and the one-shot `MERCHANT_SHOW` paint must see it.
            .add_systems(Update, seed_ui_fixture.before(crate::ui_unit::UnitFeed))
            .add_systems(Update, realm_list::seed_realm_list)
            .add_systems(Last, drive_capture);
        // Registered only for a travelling probe: a system that returns on its first line still
        // moves a frame.
        if probe_frames > 0 && probe_travel().is_some() {
            app.add_systems(
                Update,
                pace_travel
                    .after(crate::player::world_focus::publish_view_focus)
                    .after(follow_subject)
                    .before(WorldStage::Stream),
            );
        }
    }
}

/// Each frame, force the capture conditions: pinned time of day, no perf HUD, the fixed camera.
/// Runs in `WorldStage::Present`, after terrain streaming reads the camera.
fn pin_scene(
    ctx: Res<CaptureCtx>,
    mut debug: ResMut<DebugState>,
    mut perf: ResMut<PerfHud>,
    fx_req: Option<Res<FxViewRequest>>,
    fx_state: Option<Res<FxViewState>>,
    mut player: ResMut<crate::player::Player>,
    roots: Query<&Transform, Without<WorldCamera>>,
    mut cam: Query<&mut Transform, With<WorldCamera>>,
) {
    perf.visible = false;
    // A glue screen has no world, clock or camera to pin.
    let Some(scenario) = ctx.scenario else {
        return;
    };
    debug.lighting.follow_server_time = false;
    debug.lighting.manual_minute = scenario.minute;

    // `WOW_MM_PROBE=x,y,z` (raw WoW coords) places an active player there, so the interior
    // minimap renders server-less, with the camera above so the WMO streams in around it.
    let probe = std::env::var("WOW_MM_PROBE").ok().and_then(|s| {
        let v: Vec<f32> = s.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        (v.len() == 3).then(|| [v[0], v[1], v[2]])
    });
    if let Some(p) = probe {
        player.pos = wow_to_bevy(p);
        player.active = true;
        player.detached = false;
        // Off to the side: straight down degenerates `looking_at` with Y up.
        let eye = wow_to_bevy([p[0] - 25.0, p[1] - 25.0, p[2] + 40.0]);
        for mut t in &mut cam {
            *t = Transform::from_translation(eye).looking_at(wow_to_bevy(p), Vec3::Y);
        }
        return;
    }

    let (eye, look) = match (&fx_req, &fx_state) {
        // fxview: orbit the fixture's live root (a missile moves), aimed one yard up, where the
        // effect models author their bodies.
        (Some(req), Some(state)) => {
            let root_pos = state
                .root
                .and_then(|r| roots.get(r).ok())
                .map(|t| t.translation)
                .unwrap_or_else(|| wow_to_bevy(FXVIEW_POS));
            let look = root_pos + Vec3::Y;
            let orbit = Quat::from_rotation_y(req.az_deg.to_radians())
                * Quat::from_rotation_x(-req.el_deg.to_radians());
            (look + orbit * (Vec3::Z * req.dist), look)
        }
        _ => {
            let (eye, look) = shot_pose(
                &scenario,
                ctx.pan,
                ctx.dive,
                ctx.surface,
                ctx.shot,
                ctx.burst,
            );
            let by = travel_offset(eye, look, ctx.travel_from);
            let via = via_offset(scenario.eye, ctx.via_left.0);
            let eye = [eye[0] + via[0], eye[1] + via[1], eye[2] + via[2]];
            let look = [look[0] + via[0], look[1] + via[1], look[2] + via[2]];
            (
                wow_to_bevy([eye[0] + by[0], eye[1] + by[1], eye[2]]),
                wow_to_bevy([look[0] + by[0], look[1] + by[1], look[2]]),
            )
        }
    };
    for mut t in &mut cam {
        *t = Transform::from_translation(eye).looking_at(look, Vec3::Y);
    }
}

/// `WOW_VISTA_VIA=<x,y,z>[;<x,y,z>...]`: a vista settles at these feet first, each stop in turn,
/// then moves to its own pose on the same map and shoots. After the first it stands [`VIA_HOLD`]
/// at every place before settling. The shot is then of a world that streamed in over another's
/// leavings (its released tiles, its swept art, the retained pass's recycled texture layers),
/// which a fresh boot at the pose never shows; it has to match the fresh boot's. Two stops, so
/// the first's leavings are gone before the pose loads over them.
fn vista_via() -> &'static [[f32; 3]] {
    static VIA: std::sync::OnceLock<Vec<[f32; 3]>> = std::sync::OnceLock::new();
    VIA.get_or_init(|| {
        let v = std::env::var("WOW_VISTA_VIA").unwrap_or_default();
        v.split(';')
            .filter_map(|stop| {
                let c: Vec<f32> = stop
                    .split(',')
                    .filter_map(|p| p.trim().parse().ok())
                    .collect();
                (c.len() == 3).then(|| [c[0], c[1], c[2]])
            })
            .collect()
    })
}

/// How long a [`vista_via`] shot stands at a place it moved to before it may settle there: past
/// the spatial cache's 30 s dwell floor, so what the last place loaded has been dropped, and the
/// sweeps that follow a drop.
const VIA_HOLD: Duration = Duration::from_secs(45);

/// The eye's offset while a [`vista_via`] shot has left `left` of its stops.
fn via_offset(eye: [f32; 3], left: usize) -> [f32; 3] {
    match vista_via().get(left) {
        Some(via) => [
            via[0] - eye[0],
            via[1] - eye[1],
            via[2] + VISTA_EYE_HEIGHT - eye[2],
        ],
        None => [0.0; 3],
    }
}

/// `WOW_PROBE_TRAVEL=<yd/s>`: a perf probe's camera travels along its heading at this speed while
/// it samples, level, with the stream paced as a settled player's is. A parked probe prices a
/// frame; this one prices arriving tiles, which is where a played session's long frames are (a
/// run is 7 yd/s, a mount 11.2 or 14). Off without the probe.
fn probe_travel() -> Option<f32> {
    static SPEED: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    *SPEED.get_or_init(|| {
        std::env::var("WOW_PROBE_TRAVEL")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|s| s.is_finite() && *s != 0.0)
    })
}

/// How far a travelling probe has come from its scene's pose, WoW X and Y: wall-clock seconds
/// since `from` at [`probe_travel`], along the eye's level heading. Zero for a parked probe, and
/// for a view straight down, which has no heading.
fn travel_offset(eye: [f32; 3], look: [f32; 3], from: Option<Instant>) -> [f32; 2] {
    let (Some(speed), Some(from)) = (probe_travel(), from) else {
        return [0.0; 2];
    };
    let heading = Vec2::new(look[0] - eye[0], look[1] - eye[1]).normalize_or_zero();
    (heading * speed * from.elapsed().as_secs_f32()).to_array()
}

/// A scene that shows one unit is about it, as play is about the player's character: the world's
/// focus is on it.
fn follow_subject(
    units: Query<(&crate::net::Guid, &Transform)>,
    mut focus: ResMut<benilla_world::terrain_stream::ViewFocus>,
) {
    let shown = [fixtures::WOLF_GUID, fxview::FXVIEW_UNIT_GUID];
    if let Some((_, at)) = units.iter().find(|(guid, _)| shown.contains(&guid.0)) {
        *focus = benilla_world::terrain_stream::ViewFocus::body(
            benilla_assets::coords::bevy_to_wow(at.translation),
            focus.paced(),
        );
    }
}

/// A travelling probe's stream is paced: a capture has no avatar, so its focus is the camera's
/// and unpaced, which spawns a whole arriving tile in one frame as an entry under the cover does.
fn pace_travel(ctx: Res<CaptureCtx>, mut focus: ResMut<benilla_world::terrain_stream::ViewFocus>) {
    if ctx.travel_from.is_some() {
        focus.set_paced(true);
    }
}

/// Hold the game clock at zero until the image stops changing; [`drive_capture`] releases it.
///
/// Tiles spawn under a wall-clock budget, so without the hold an emitter would age from whichever
/// frame its tile arrived on; held, every emitter has run exactly [`age_frames`] steps at the
/// shutter. Streaming and the save are frame-driven and run on regardless.
fn hold_clock(mut clock: ResMut<Time<Virtual>>) {
    clock.pause();
}

/// The scene-population queries the `FPS_PROBE` line prints, bundled because `drive_capture` sits
/// at Bevy's 16-parameter ceiling.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct ProbeCensus<'w, 's> {
    particles: Query<'w, 's, &'static benilla_world::particles::ParticleEmitter>,
    parts: Query<'w, 's, &'static ViewVisibility, With<benilla_world::model_render::ModelPart>>,
    entities: Query<'w, 's, ()>,
    /// A travelling probe sets off from a finished load ([`travel_may_start`]).
    progress: Option<Res<'w, benilla_world::terrain_stream::WorldLoadProgress>>,
    /// The frame's split by schedule, in a run that journals: a long frame names where it went.
    split: Option<Res<'w, crate::perf::FrameSplit>>,
}

/// A travelling probe's warm-up cap: frames to wait on the load's own tail before setting off
/// regardless, so a scene that never reads complete still measures.
const TRAVEL_SETTLE_CAP: u32 = 6000;

/// Whether a travelling probe may set off after `warmed` warm-up frames: the load has to be
/// complete, since the image settles before the far rings do and their arrival would be charged
/// to the journey. A parked probe never waits.
fn travel_may_start(
    progress: Option<&benilla_world::terrain_stream::WorldLoadProgress>,
    warmed: u32,
) -> bool {
    probe_travel().is_none()
        || warmed >= TRAVEL_SETTLE_CAP
        || progress.is_some_and(|p| p.complete && p.presentable())
}

/// A travelling probe names each frame at or past this, as it happens: the per-system report's
/// `worst` column is a second wide, and a line between two of its windows says which.
const TRAVEL_LONG_MS: f32 = 20.0;

/// Drive the capture lifecycle: settle, age, screenshot or probe, exit.
/// The driver's last two parameters, bundled: Bevy caps a system at sixteen and `drive_capture`
/// is at the cap. Nothing deeper than that — they are simply the two it reaches for last.
#[derive(bevy::ecs::system::SystemParam)]
struct LateCapture<'w> {
    /// `$WOW_CVAR_LATE`, written at first settle: see [`late_cvar_script`].
    cvars: ResMut<'w, crate::cvars::Cvars>,
    /// `$WOW_CAPTURE_EVAL`'s subject: `None` on a capture that seats no interface. Here rather
    /// than on the system, which is at Bevy's parameter ceiling.
    script: Option<NonSendMut<'w, benilla_ui::script::UiScript>>,
}

/// Run a chunk in the capture's own VM and log what it answers, as `capture <label>:` lines.
///
/// Two slots, because a capture has exactly two moments worth reaching:
///
///  * **`$WOW_CAPTURE_SETUP`**, at the first aging frame — early enough to change a setting, open
///    something or create a frame, and still have the scene settle around it before the shutter.
///  * **`$WOW_CAPTURE_EVAL`**, at the shutter — the settled state, so a number and the pixels it
///    explains come from the same frame. Reads only: a frame created here is one frame too late
///    to be in the image.
///
/// A capture is the only harness that has both a renderer and a player's interface, and it had no
/// way to be *asked* anything — every question about what a shot shows had to be answered by
/// looking at the picture. A chunk here is read at the one instant the image is taken, so a number
/// and the pixels it explains come from the same frame. `\n` in the answer is split across lines,
/// so a probe can return a block.
fn capture_lua(var: &str, label: &str, script: Option<NonSendMut<benilla_ui::script::UiScript>>) {
    let Ok(chunk) = std::env::var(var) else {
        return;
    };
    if chunk.is_empty() {
        return;
    }
    let Some(script) = script else {
        warn!("capture {label}: no interface in this capture, nothing to ask");
        return;
    };
    // A value ending in `.lua` is a **path**, read as the chunk. A probe worth writing is usually
    // longer than a shell argument survives: quoting Lua inside `env VAR=...` is where a
    // measurement turns into a syntax error, and a syntax error in a probe reads exactly like the
    // thing being measured not being there. Anything else is the chunk itself, which is every
    // caller this had before.
    let chunk = if chunk.ends_with(".lua") {
        match std::fs::read_to_string(&chunk) {
            Ok(text) => text,
            Err(e) => {
                warn!("capture {label}: {chunk}: {e}");
                return;
            }
        }
    } else {
        chunk
    };
    match script.eval::<String>(&chunk) {
        Ok(out) => {
            for line in out.lines() {
                info!("capture {label}: {line}");
            }
        }
        Err(e) => warn!("capture {label}: raised: {e}"),
    }
}

fn drive_capture(
    mut ctx: ResMut<CaptureCtx>,
    mut watch: ResMut<FrameWatch>,
    // Excludes stability readbacks, or one in flight could satisfy the real shot's wait.
    capturing: Query<(), (With<Capturing>, Without<StabilityShot>)>,
    mut commands: Commands,
    mut exit: MessageWriter<AppExit>,
    // `ResMut` to re-anchor the clock at the probe's release (`Phase::Aging`).
    mut time: ResMut<Time<bevy::time::Real>>,
    mut windows: Query<&mut Window, With<bevy::window::PrimaryWindow>>,
    census: ProbeCensus,
    fx_req: Option<Res<FxViewRequest>>,
    wfx_req: Option<Res<waterfx::WaterFxView>>,
    mut fx_state: Option<ResMut<FxViewState>>,
    // The harness's one virtual-clock read, allowlisted in
    // `probes::probe_schedules_read_the_wall_clock`: the fixture's age is measured on the clock the
    // effect animates on. Everything schedule-shaped reads [`probes::ProbeClock`].
    game_time: Res<Time>,
    mut clock: ResMut<Time<Virtual>>,
    // Switched to `Automatic` at the probe's release (`Phase::Aging`).
    mut time_strategy: ResMut<TimeUpdateStrategy>,
    // `None` on a glue-screen capture, which builds no composite lane.
    backdrop: Option<Res<crate::world_backdrop::WorldBackdrop>>,
    // Nested, not two more elements: a system takes at most 16 parameters and this one is full.
    // `$WOW_GPU_MS=1`'s whole-frame GPU clock is `None` when the meter is off, because nothing
    // registers then; see [`CaptureCtx::gpu_samples`] for why a vista probe needs it at all.
    (mut late, gpu): (LateCapture, Option<Res<crate::perf::GpuMsShared>>),
) {
    // The wall-clock ceiling covers every phase: a fixture may never attach, a readback may never
    // land ([`capture_deadline`]).
    if ctx.bailed {
        return;
    }
    ctx.frames += 1;
    if let Some(limit) = ctx.deadline {
        let elapsed = ctx.started.elapsed();
        if elapsed > limit {
            ctx.bailed = true;
            error!(
                "capture: DEADLINE — {} ran {:.0}s without finishing ({} frames, {:.1} fps). \
                 The harness bounds itself in frames, so this is what a machine that stopped \
                 granting frames looks like; at 1 fps the frame caps are half an hour. No \
                 image written. ($WOW_CAPTURE_DEADLINE=<secs>, 0 disables.)",
                ctx.name,
                elapsed.as_secs_f32(),
                ctx.frames,
                ctx.frames as f32 / elapsed.as_secs_f32(),
            );
            exit.write(AppExit::error());
            return;
        }
    }
    let fixture_age = fx_req
        .as_ref()
        .map(|r| r.age)
        .or(wfx_req.as_ref().map(|r| r.age));
    ctx.phase = match ctx.phase {
        Phase::Building(n) => {
            // One readback at a time, requested only here, marked so `Saving` cannot mistake it.
            if !watch.in_flight {
                watch.in_flight = true;
                commands
                    .spawn((<active_renderer::ActiveRenderer as ::renderer::Renderer>::screenshot_primary_window(), StabilityShot))
                    .observe(watch_frame);
            }
            // A world still loading holds the settle at its first frame, and so does a
            // `WOW_VISTA_VIA` shot's stand at its pose.
            let n = if world_is_loading(
                ctx.scenario.is_some() && fixture_age.is_none(),
                census.progress.as_deref().map(|p| p.complete),
                ctx.via_left.1.unwrap_or(ctx.started).elapsed(),
            ) || ctx.via_left.1.is_some_and(|left| left.elapsed() < VIA_HOLD)
            {
                watch.stable = 0;
                0
            } else {
                n
            };
            let stable = stable_frames(ctx.name);
            let capped = n + 1 >= build_cap_frames(ctx.name, ctx.flat_credit);
            if capped {
                warn!(
                    "capture: the image never settled in {} frames ({} stable); the shot is not \
                     reproducible",
                    n + 1,
                    watch.stable,
                );
            }
            // Stability does not prove content: a lane that renders nothing is stable too, and so
            // is the clear colour a world scene shows before it streams in. Color channels only,
            // since alpha is opaque even on a black frame.
            if watch.stable >= stable || capped {
                if let Some((first, rest)) = watch
                    .prev
                    .as_deref()
                    .and_then(|px| px.as_chunks::<4>().0.split_first())
                {
                    let flat = rest.iter().all(|p| p[..3] == first[..3]);
                    let waits = scenarios::water_scene_names().any(|s| s == ctx.name);
                    let verdict = settle_verdict(flat, waits, capped, fixture_age.is_some());
                    if verdict == Settle::BuildOn {
                        if !ctx.waited_flat {
                            ctx.waited_flat = true;
                            info!(
                                "capture: {} stable frames of one colour {:?}; the world is not \
                                 in yet, building on",
                                watch.stable,
                                &first[..3],
                            );
                        }
                        // The clear colour is no part of the build: its run extends the cap.
                        ctx.flat_credit = credit_clear_run(ctx.flat_credit, watch.stable);
                        watch.stable = 0;
                    } else if matches!(verdict, Settle::Flat | Settle::Failed) {
                        error!(
                            "capture: settled image is FLAT — every pixel is {:?} in the \
                             readback's channel order; the scene rendered nothing",
                            &first[..3],
                        );
                        if verdict == Settle::Failed {
                            error!(
                                "capture: FAILED — {} never left its clear colour; exiting \
                                 nonzero",
                                ctx.name
                            );
                            ctx.bailed = true;
                            exit.write(AppExit::error());
                            return;
                        }
                    }
                }
            }
            if watch.stable < stable && !capped {
                Phase::Building(n + 1)
            } else if ctx.via_left.0 < vista_via().len() {
                ctx.via_left = (ctx.via_left.0 + 1, Some(Instant::now()));
                watch.stable = 0;
                info!(
                    "capture: settled at WOW_VISTA_VIA stop {} after {} frames; moving on, \
                     holding {}s",
                    ctx.via_left.0,
                    n + 1,
                    VIA_HOLD.as_secs()
                );
                Phase::Building(0)
            } else if let Some((rw, rh)) = resize_request().filter(|_| !ctx.resized) {
                // `$WOW_RESIZE`: resize after the UI was built and measured at the boot size, the
                // fullscreen-toggle flow a fresh boot at the target size cannot exercise.
                ctx.resized = true;
                if let Ok(mut w) = windows.single_mut() {
                    w.resolution.set(rw as f32, rh as f32);
                }
                watch.stable = 0;
                info!("capture: resized to {rw}x{rh}, re-settling");
                Phase::Building(0)
            } else if let (false, Some(script)) = (ctx.late_cvars, late_cvar_script()) {
                ctx.late_cvars = true;
                for step in script.split(';').map(str::trim).filter(|s| !s.is_empty()) {
                    match step.split_once('=') {
                        Some((name, value)) => {
                            let (name, value) = (name.trim(), value.trim());
                            let outcome = late.cvars.set(name, value);
                            info!("capture: WOW_CVAR_LATE set {name} = {value} ({outcome:?})");
                        }
                        None => warn!("capture: WOW_CVAR_LATE step {step:?} is not <name>=<value>"),
                    }
                }
                watch.stable = 0;
                info!("capture: late CVars written, re-settling");
                Phase::Building(0)
            } else if !ctx.quality_switches.is_empty() {
                // `$WOW_WATER_QUALITY_SWITCH`: through the CVar, so the switch takes the player's
                // path from the observer to the materials' pipeline key.
                let tier = ctx.quality_switches.remove(0);
                // Through `LateCapture`'s own handle: one system may borrow `Cvars` once, and
                // `$WOW_CVAR_LATE` already holds it.
                late.cvars.set("waterQuality", tier.cvar());
                watch.stable = 0;
                info!(
                    "capture: waterQuality {} ({tier:?}), re-settling",
                    tier.cvar()
                );
                Phase::Building(0)
            } else if fixture_age.is_some() {
                if let Some(state) = fx_state.as_deref_mut() {
                    state.armed = true; // the fixture spawns now, its age clock clean
                }
                Phase::FxAging
            } else {
                // Clock released: the sims run exactly `age_frames()` steps, probe or capture.
                info!(
                    "capture: image settled after {} frames, aging {}",
                    n + 1,
                    age_frames(ctx.name)
                );
                Phase::Aging(0)
            }
        }
        Phase::FxAging => {
            let aged = match (fixture_age, &fx_state) {
                (Some(age), Some(state)) => state
                    .attached_at
                    .is_some_and(|t0| game_time.elapsed_secs() - t0.as_secs_f32() >= age),
                _ => true,
            };
            if aged {
                let path = ctx.shot_path();
                commands
                    .spawn(<active_renderer::ActiveRenderer as ::renderer::Renderer>::screenshot_primary_window())
                    .observe(<active_renderer::ActiveRenderer as ::renderer::Renderer>::save_to_disk(path.clone()));
                if ctx.burst > 0 {
                    info!(
                        "capture: effect aged, burst of {} shots {} steps apart; shot 0 at {:.6} \
                         s, writing {path}",
                        ctx.burst,
                        ctx.burst_every,
                        shot_clock(&game_time, fx_state.as_deref()),
                    );
                } else {
                    info!("capture: effect aged, writing {path}");
                }
                Phase::Saving {
                    frames: 0,
                    seen: false,
                }
            } else {
                Phase::FxAging
            }
        }
        Phase::Aging(n) => {
            if n == 0 {
                capture_lua("WOW_CAPTURE_SETUP", "setup", late.script.take());
            }
            // No restart on late arrivals: the image already stopped changing before release.
            if n + 1 < age_frames(ctx.name) {
                Phase::Aging(n + 1)
            } else if ctx.probe_frames > 0 {
                // Hand the clock back to real time before the first sample, or `Probing` would
                // read the manual [`CAPTURE_FRAME_DT`] and report a flawless 16.67 ms.
                ctx.frozen_clock = false;
                *time_strategy = TimeUpdateStrategy::Automatic;
                // Re-anchor `Time<Real>` to now: the manual strategy left `last_update` behind by
                // the frozen phase's wall time (~8 s), which the first automatic tick would bill
                // as one hitch and a quarter-second sim step. Called from `Last`, so the delta it
                // writes is overwritten by the next `time_system` before anything reads it.
                time.update_with_instant(Instant::now());
                // Uncap presentation to measure frame cost; `$WOW_PROBE_VSYNC=1` keeps vsync and
                // measures the present ceiling itself.
                let keep_vsync = std::env::var("WOW_PROBE_VSYNC").as_deref() == Ok("1");
                if !keep_vsync {
                    if let Ok(mut w) = windows.single_mut() {
                        w.present_mode = probe_uncap_mode();
                    }
                }
                // An instrumented run opens unfocused (`benilla_world::bgwin`), and bevy's default
                // `WinitSettings::game()` updates an unfocused window at 60 Hz whatever the present
                // mode: the probe runs the loop continuously, so the frame rate is the frame cost.
                commands.insert_resource(bevy::winit::WinitSettings::continuous());
                info!(
                    "probe: scene aged {} frames; vsync {}, warming {PROBE_WARMUP_FRAMES} frames",
                    age_frames(ctx.name),
                    if keep_vsync { "KEPT ON" } else { "off" }
                );
                Phase::ProbeWarmup(0)
            } else {
                capture_lua("WOW_CAPTURE_EVAL", "eval", late.script.take());
                // A dive's eye stands on its surface: without one the shot shows the wrong place.
                if ctx.dive.is_some() && ctx.surface.is_none() {
                    error!(
                        "capture: FAILED — {} found no water surface under its eye; no image \
                         written",
                        ctx.name
                    );
                    ctx.bailed = true;
                    exit.write(AppExit::error());
                    return;
                }
                let path = ctx.shot_path();
                commands
                    .spawn(<active_renderer::ActiveRenderer as ::renderer::Renderer>::screenshot_primary_window())
                    .observe(<active_renderer::ActiveRenderer as ::renderer::Renderer>::save_to_disk(path.clone()));
                if ctx.burst > 0 {
                    if let Some(scenario) = ctx.scenario {
                        if let Err(e) = write_poses(&ctx, &scenario) {
                            error!(
                                "capture: cannot write the burst's poses beside {}: {e}",
                                ctx.out
                            );
                        }
                    }
                    let pan = ctx.pan.map_or(String::new(), |[yaw, pitch]| {
                        format!(", panning ±{yaw}° heading and ±{pitch}° elevation")
                    });
                    info!(
                        "capture: scene aged, burst of {} shots {} steps apart{pan}; shot 0 at \
                         {:.6} s, writing {path}",
                        ctx.burst,
                        ctx.burst_every,
                        game_time.elapsed_secs_f64(),
                    );
                } else {
                    info!("capture: scene aged, writing {path}");
                }
                Phase::Saving {
                    frames: 0,
                    seen: false,
                }
            }
        }
        Phase::Stepping(n) => {
            if n + 1 < ctx.burst_every {
                Phase::Stepping(n + 1)
            } else {
                let path = ctx.shot_path();
                commands
                    .spawn(<active_renderer::ActiveRenderer as ::renderer::Renderer>::screenshot_primary_window())
                    .observe(<active_renderer::ActiveRenderer as ::renderer::Renderer>::save_to_disk(path.clone()));
                info!(
                    "capture: burst shot {} at {:.6} s, writing {path}",
                    ctx.shot,
                    shot_clock(&game_time, fx_state.as_deref()),
                );
                Phase::Saving {
                    frames: 0,
                    seen: false,
                }
            }
        }
        Phase::ProbeWarmup(n) => {
            if n + 1 >= PROBE_WARMUP_FRAMES && travel_may_start(census.progress.as_deref(), n) {
                ctx.probe_cpu_start = crate::perf::process_cpu_secs();
                if let Some(speed) = probe_travel() {
                    ctx.travel_from = Some(Instant::now());
                    eprintln!(
                        "FPS_PROBE_TRAVEL start speed={speed} warmed={n} complete={}",
                        census.progress.as_deref().is_some_and(|p| p.complete)
                    );
                }
                Phase::Probing(0)
            } else {
                Phase::ProbeWarmup(n + 1)
            }
        }
        Phase::Probing(n) => {
            let ms = time.delta_secs() * 1000.0;
            ctx.probe_samples.push(ms);
            if let Some(from) = ctx.travel_from.filter(|_| ms >= TRAVEL_LONG_MS) {
                eprintln!(
                    "FPS_PROBE_LONG frame={n} ms={ms:.1} at={:.2}s entities={} {}",
                    from.elapsed().as_secs_f32(),
                    census.entities.iter().len(),
                    census
                        .split
                        .as_ref()
                        .and_then(|s| s.worst_recent())
                        .unwrap_or_default()
                );
            }
            // The meter reads zero until its first delta lands; a zero is "not yet" and is dropped.
            if let Some(gpu) = gpu.as_ref() {
                let ns = gpu.0.load(std::sync::atomic::Ordering::Relaxed);
                if ns > 0 {
                    ctx.gpu_samples.push(ns as f32 / 1.0e6);
                }
            }
            // `==`, not `>=`: `AppExit` takes a frame or two to drain, and `>=` would print twice.
            if n + 1 == ctx.probe_frames {
                let mut v = ctx.probe_samples.clone();
                v.sort_by(f32::total_cmp);
                let at = |q: f32| v[(((v.len() - 1) as f32) * q).round() as usize];
                let mean = v.iter().sum::<f32>() / v.len() as f32;
                let (emitters, active, live) = census
                    .particles
                    .iter()
                    .fold((0usize, 0usize, 0usize), |(e, a, l), p| {
                        (e + 1, a + usize::from(p.live() > 0), l + p.live())
                    });
                let px = windows
                    .single()
                    .map(|w| (w.physical_width(), w.physical_height()))
                    .unwrap_or((0, 0));
                // The world's render size, which need not match the window `px`: a supersample
                // would otherwise be priced as a native frame.
                let world_px = backdrop.map_or(String::new(), |b| {
                    let s = b.render_size();
                    format!(" world_px={}x{}", s.x, s.y)
                });
                // Submeshes, how many survived the cull, and the entity count.
                let (submeshes, drawn) = census.parts.iter().fold((0usize, 0usize), |(n, d), v| {
                    (n + 1, d + usize::from(<active_renderer::ActiveRenderer as ::renderer::Renderer>::view_visibility_get(*v)))
                });
                let entity_count = census.entities.iter().len();
                // CPU per frame across every thread, the load-robust metric.
                let cpu = match (ctx.probe_cpu_start, crate::perf::process_cpu_secs()) {
                    (Some(t0), Some(t1)) => {
                        let per_frame_ms = (t1 - t0) * 1000.0 / v.len() as f64;
                        format!(
                            " cpu_ms={per_frame_ms:.2} cpu_pct={:.0}",
                            per_frame_ms / mean as f64 * 100.0
                        )
                    }
                    _ => String::new(),
                };
                // The present mode measured under, so a silently railed uncap is diagnosable.
                let present = windows
                    .single()
                    .map(|w| format!(" present={:?}", w.present_mode))
                    .unwrap_or_default();
                // The GPU meter's percentiles over the window (`$WOW_GPU_MS=1`), empty when it is off.
                let gpu_line = if ctx.gpu_samples.is_empty() {
                    String::new()
                } else {
                    let mut g = ctx.gpu_samples.clone();
                    g.sort_by(f32::total_cmp);
                    let gat = |q: f32| g[(((g.len() - 1) as f32) * q).round() as usize];
                    let gmean = g.iter().sum::<f32>() / g.len() as f32;
                    format!(
                        " gpu_n={} gpu_mean={gmean:.2} gpu_p50={:.2} gpu_p95={:.2} gpu_p99={:.2} gpu_max={:.2}",
                        g.len(),
                        gat(0.50),
                        gat(0.95),
                        gat(0.99),
                        g[g.len() - 1],
                    )
                };
                // One greppable line on stdout, clear of log filtering.
                println!(
                    "FPS_PROBE scenario={} frames={} mean_ms={mean:.2} p50_ms={:.2} p95_ms={:.2} p99_ms={:.2} max_ms={:.2} fps={:.1} emitters={emitters} active={active} particles={live} submeshes={submeshes} drawn={drawn} entities={entity_count} px={}x{}{world_px}{cpu}{present}{gpu_line}",
                    ctx.name,
                    v.len(),
                    at(0.50),
                    at(0.95),
                    at(0.99),
                    v[v.len() - 1],
                    1000.0 / mean,
                    px.0,
                    px.1,
                );
                exit.write(AppExit::Success);
            }
            Phase::Probing(n + 1)
        }
        Phase::Saving { frames, seen } => {
            let busy = !capturing.is_empty();
            let seen = seen || busy;
            if (seen && !busy) || frames + 1 >= SAVE_TIMEOUT_FRAMES {
                if ctx.shot + 1 < ctx.burst {
                    ctx.shot += 1;
                    Phase::Stepping(0)
                } else {
                    Phase::Done(0)
                }
            } else {
                Phase::Saving {
                    frames: frames + 1,
                    seen,
                }
            }
        }
        Phase::Done(n) => {
            if n + 1 >= EXIT_GRACE_FRAMES {
                // Exit on what is on disk: a save that timed out without a file is a failed
                // capture, so `scripts/visual.sh`'s `set -e` stops the sweep at it. A burst needs
                // every shot, since a gap would shift every rate read across the series.
                let missing: Vec<String> = ctx
                    .shot_paths()
                    .into_iter()
                    .filter(|p| !Path::new(p).is_file())
                    .collect();
                if missing.is_empty() {
                    info!("capture: saved {}, exiting", ctx.shot_path());
                    exit.write(AppExit::Success);
                } else {
                    error!(
                        "capture: FAILED — no file at {} after the save window; exiting nonzero",
                        missing.join(", ")
                    );
                    exit.write(AppExit::error());
                }
                Phase::Done(n)
            } else {
                Phase::Done(n + 1)
            }
        }
    };
    // The clock runs only once the image has stopped changing ([`hold_clock`]): held while
    // building and while saving, running while aging and between burst shots.
    if ctx.frozen_clock {
        let held = match ctx.phase {
            Phase::Building(_) => true,
            // Pipelined rendering may serve the screenshot a frame or two after the request; a
            // running clock would move every particle pool by a step in that gap.
            Phase::Saving { .. } | Phase::Done(_) => true,
            _ => false,
        };
        match (held, clock.is_paused()) {
            (false, true) => clock.unpause(),
            (true, false) => clock.pause(),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{world_is_loading, WORLD_WAIT};
    use std::time::Duration;

    /// A world scene holds its settle for a load in progress and for nothing else: a finished
    /// load, a glue screen or fixture viewer, a run with no world plugin, and a load that has
    /// outlived the wait all settle on the image, as they always did.
    #[test]
    fn only_a_world_scene_mid_load_holds_its_settle() {
        let early = Duration::from_secs(2);
        assert!(world_is_loading(true, Some(false), early));
        assert!(!world_is_loading(true, Some(true), early));
        assert!(!world_is_loading(false, Some(false), early));
        assert!(!world_is_loading(true, None, early));
        assert!(!world_is_loading(true, Some(false), WORLD_WAIT));
    }
}
