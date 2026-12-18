//! The in-window egui debug panel, floated top-right over the full-screen world and toggled by
//! [`DEV_CHORD`]+`D`. It edits [`DebugState`]; apply systems elsewhere turn that into world
//! changes. [`EguiPointerOver`] is owned by `ui_script` and only written here, so gameplay never
//! names a dev-owned type. egui runs in manual-context mode on its own overlay camera.

use bevy::camera::Camera;
use bevy::camera::CameraOutputMode;
use bevy::camera::ClearColorConfig;
use bevy::prelude::Camera2d;
use bevy::prelude::*;
use bevy::render::render_resource::BlendState;
use bevy_egui::egui;
use bevy_egui::EguiContext;
use bevy_egui::EguiContextSettings;
use bevy_egui::EguiContexts;
use bevy_egui::EguiFullOutput;
use bevy_egui::EguiGlobalSettings;
use bevy_egui::EguiInput;
use bevy_egui::EguiPlugin;
use bevy_egui::EguiPostUpdateSet;
use bevy_egui::EguiPreUpdateSet;
use bevy_egui::EguiPrimaryContextPass;
use bevy_egui::PrimaryEguiContext;

use benilla_assets::LockRecover;
use benilla_world::lighting::{ClockSource, GameClock, WowLighting};
use benilla_world::model_render::{ModelKind, ModelPart};
use benilla_world::modkeys::{dev_chord, DEV_CHORD};

/// The egui half of the pointer arbitration: written here, owned by `ui_script`.
use crate::ui_script::EguiPointerOver;

mod inspect;
mod journal;
mod lighting_controls;

/// The dev state this panel edits; the engine owns and inits it.
use benilla_world::dev_state::DebugState;
use benilla_world::model_render::{blend_index, kind_index};

/// The World section: identity, map, zone and position, and the `.go xyz` copy.
mod world;
use world::{world_section, WorldReadout};

/// The dev overlays' shared backing, near-solid so the text contrast does not depend on the scene.
pub(crate) const OVERLAY_FILL: egui::Color32 = egui::Color32::from_black_alpha(224);
/// Primary overlay text, set as `override_text_color`; an explicit `.color(...)` still wins.
pub(crate) const OVERLAY_TEXT: egui::Color32 = egui::Color32::from_gray(235);
/// De-emphasised overlay text: ids, distances, hints.
pub(crate) const OVERLAY_TEXT_DIM: egui::Color32 = egui::Color32::from_gray(180);

/// Overlay text for the compact fixed-size surfaces: [`OVERLAY_TEXT`], no wrapping, which also
/// stops a fresh auto-sized container breaking a label across lines on its first frame.
pub(crate) fn overlay_text(ui: &mut egui::Ui) {
    let style = renderer_feeder::RendererFeeder::ui_style_mut(&mut *ui);
    style.visuals.override_text_color = Some(OVERLAY_TEXT);
    style.wrap_mode = Some(egui::TextWrapMode::Extend);
}

/// Strip Tab from egui's input: it is bound to `TargetNearestEnemy`, and egui would take it as
/// focus navigation and grab the keyboard. Bevy's `ButtonInput<KeyCode>` still sees it.
fn strip_egui_tab_focus(mut inputs: Query<&mut EguiInput>) {
    for mut input in &mut inputs {
        input.events.retain(|e| {
            !matches!(
                e,
                egui::Event::Key {
                    key: egui::Key::Tab,
                    ..
                }
            )
        });
    }
}

fn track_pointer_over_ui(mut contexts: EguiContexts, mut over: ResMut<EguiPointerOver>) -> Result {
    let ctx = <active_renderer::ActiveRenderer as ::renderer::Renderer>::egui_contexts_ctx_mut(
        &mut contexts,
    )?;
    over.0 = renderer_feeder::RendererFeeder::context_is_pointer_over_area(ctx)
        || renderer_feeder::RendererFeeder::context_wants_pointer_input(ctx);
    Ok(())
}

/// The panel's display order for [`ModelKind`].
const MODEL_KINDS: [ModelKind; 4] = [
    ModelKind::Doodad,
    ModelKind::Wmo,
    ModelKind::Creature,
    ModelKind::GameObject,
];

fn kind_label(kind: ModelKind) -> &'static str {
    match kind {
        ModelKind::Doodad => "Doodads (trees/props)",
        ModelKind::Wmo => "WMOs (buildings)",
        ModelKind::Creature => "Creatures (NPCs)",
        ModelKind::GameObject => "GameObjects",
    }
}

const BLEND_LABELS: [&str; 5] = [
    "Opaque (trunk / walls)",
    "AlphaTest (leaf / cutout)",
    "Blend (transparent)",
    "Mod (multiply)",
    "Mod2x (2x multiply / sheen)",
];

/// Minute-of-day (`0..1440`) as `HH:MM`.
fn hhmm(minute: u32) -> String {
    format!("{:02}:{:02}", minute / 60 % 24, minute % 60)
}

fn source_label(s: ClockSource) -> &'static str {
    match s {
        ClockSource::Server => "server clock",
        ClockSource::Manual => "manual scrub",
        ClockSource::Fallback => "noon (not connected)",
    }
}

pub(crate) use inspect::MouseoverTarget;

/// Adds the egui plugin, the panel UI, the inspector and the cast journal.
pub struct DebugPanelPlugin;

impl Plugin for DebugPanelPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(EguiPlugin::default());
        // Manual context mode, egui hosted on its own overlay camera: disable auto-creation right
        // after adding the plugin, before its startup system runs.
        {
            let mut egui = app.world_mut().resource_mut::<EguiGlobalSettings>();
            egui.auto_create_primary_context = false;
            // The player hides the OS cursor and draws `Point.blp`, so egui must not drive it.
            egui.enable_cursor_icon_updates = false;
        }

        // The inspector, its mouseover pick and the cast journal. `DebugState`, `InspectMode` and
        // `EguiPointerOver` are inited by their owners.
        app.init_resource::<MouseoverTarget>()
            .init_resource::<journal::CastJournal>()
            // After `UiInput`: `update_mouseover` reads `PointerOverUi`, whose player-UI half it
            // writes, and must see this frame's hover.
            .add_systems(
                Update,
                (inspect::toggle_inspect, inspect::update_mouseover)
                    .chain()
                    .after(crate::ui_script::UiInput),
            )
            // Always recording; messages persist two frames, so no ordering is needed.
            .add_systems(Update, journal::record_casts)
            .add_systems(
                EguiPrimaryContextPass,
                (inspect::inspect_ui, journal::journal_ui),
            )
            .add_systems(Startup, spawn_egui_camera)
            // Between bevy_egui filling `EguiInput` and the pass consuming it, the seam bevy_egui
            // documents for input edits.
            .add_systems(
                PreUpdate,
                strip_egui_tab_focus
                    .after(EguiPreUpdateSet::ProcessInput)
                    .before(EguiPreUpdateSet::BeginPass),
            )
            .add_systems(
                EguiPrimaryContextPass,
                (debug_panel_ui, track_pointer_over_ui),
            )
            // No ordering against `UiInput`: a dev chord cannot be typed text.
            .add_systems(Update, (toggle_panel, gate_egui_lane).chain())
            // A gated frame still owes bevy_egui a prepared empty output, between the end pass it
            // skipped and the output consumer that still runs.
            .add_systems(
                PostUpdate,
                feed_gated_egui_output
                    .after(EguiPostUpdateSet::EndPass)
                    .before(EguiPostUpdateSet::ProcessOutput),
            );
    }
}

/// Feed each gated context an empty output: `run_manually` is not "off", and bevy_egui's
/// `process_output_system` logs an ERROR every frame a context has none. The first feed is a real
/// `Context::run`, because tessellating a context that never began a pass panics `No fonts loaded`.
fn feed_gated_egui_output(
    mut contexts: Query<(&mut EguiContext, &mut EguiFullOutput, &EguiContextSettings)>,
    // The empty pass's output minus its one-time texture delta, fed on every later gated frame
    // instead of running a real pass.
    mut cached: Local<Option<egui::FullOutput>>,
) {
    for (mut ctx, mut full_output, settings) in &mut contexts {
        if settings.run_manually && full_output.0.is_none() {
            full_output.0 = Some(match &*cached {
                Some(out) => out.clone(),
                None => {
                    // `get_mut`: `get` needs bevy_egui's `immutable_ctx` feature. The font
                    // texture delta must reach the GPU exactly once, so the cache drops it.
                    let out = renderer_feeder::RendererFeeder::context_run(<active_renderer::ActiveRenderer as ::renderer::Renderer>::egui_context_get_mut(&mut ctx), egui::RawInput::default(), |_| {});
                    let mut keep = out.clone();
                    keep.textures_delta = Default::default();
                    keep.shapes.clear();
                    *cached = Some(keep);
                    out
                }
            });
        }
    }
}

/// The full-window overlay camera hosting the primary egui context, order 2: above the player-UI
/// pass (order 1) and the world camera (order 0), so dev overlays always sit on top.
fn spawn_egui_camera(mut commands: Commands) {
    commands.spawn((
        PrimaryEguiContext, // `#[require(EguiContext)]` ⇒ this camera carries EguiContext
        // Named for [`crate::preflight`]'s MSAA check, which reports cameras by name.
        Name::new("egui dev-overlay camera"),
        Camera2d,
        // Set explicitly: `Camera` requires `Msaa`, default `Sample4`, and Bevy keys the 2D depth
        // texture on the target alone, so this must match the player-UI camera's `Msaa::Off` or a
        // pass fails validation. egui feathers its own edges anyway.
        bevy::render::view::Msaa::Off,
        renderer_feeder::RendererFeeder::render_layers_none(),
        Camera {
            order: 2,
            // An overlay composites only its own pixels: egui paints a cleared transparent canvas
            // in premultiplied colour, so the blit over the swapchain blends premultiplied
            // (`SrcAlpha` would weight it twice). Loading the shared main texture instead would
            // re-present the player-UI camera's un-decoded frame. It never touches the world
            // image, so writeback is off.
            output_mode: CameraOutputMode::Write {
                blend_state: Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                clear_color: ClearColorConfig::None,
            },
            clear_color: ClearColorConfig::Custom(Color::NONE),
            msaa_writeback: bevy::camera::MsaaWriteback::Off,
            ..default()
        },
    ));
}

/// Demand-gate the egui lane: with the panel closed and inspect off, the primary context goes
/// `run_manually` (bevy_egui skips its pass) and the overlay camera sleeps, so a hidden dev surface
/// costs nothing. `EguiPointerOver` clears on the way down: its writer runs inside the gated pass.
fn gate_egui_lane(
    debug: Res<DebugState>,
    inspect: Res<crate::ui_script::InspectMode>,
    mut cams: Query<(&mut Camera, &mut EguiContextSettings), With<PrimaryEguiContext>>,
    mut over: ResMut<EguiPointerOver>,
) {
    let open = debug.open || inspect.enabled;
    for (mut cam, mut settings) in &mut cams {
        if cam.is_active != open {
            cam.is_active = open;
            if !open && over.0 {
                over.0 = false;
            }
        }
        if settings.run_manually == open {
            settings.run_manually = !open;
        }
    }
}

fn toggle_panel(keys: Res<ButtonInput<KeyCode>>, mut debug: ResMut<DebugState>) {
    // The dev chord + `D`: a bare key would squat on a bindable game key.
    if dev_chord(&keys, KeyCode::KeyD) {
        debug.open = !debug.open;
    }
}

/// Draw the panel as an overlay on the right over the full-screen world.
fn debug_panel_ui(
    mut contexts: EguiContexts,
    stamp: Res<benilla_world::build_id::BuildId>,
    mut debug: ResMut<DebugState>,
    clock: Res<GameClock>,
    // The zone's light and the delivered frame light (for the sun's direction).
    (lighting, scene): (Res<WowLighting>, Res<bevy_adapter::SceneLight>),
    parts: Query<&ModelPart>,
    anim_hosts: Query<&benilla_world::doodad_anim::DoodadAnimHost>,
    mat_anims: Query<&benilla_world::doodad_anim::MatAnim>,
    uv_mats: Res<benilla_world::doodad_anim::UvAnimMaterials>,
    mut sound_cfg: ResMut<crate::sound::SoundConfig>,
    mut cull_probe: ResMut<benilla_world::wmo_portal::WmoCullProbe>,
    net_status: Res<crate::net::NetStatus>,
    ping: Res<crate::net::PingShared>,
    dropped: Res<crate::net::DroppedOpcodes>,
    mut weather_state: Option<ResMut<benilla_world::weather::WeatherState>>,
    (mut world, video, mut script): (
        WorldReadout,
        Res<crate::video::VideoConfig>,
        Option<NonSendMut<benilla_ui::script::UiScript>>,
    ),
) -> Result {
    if !debug.open {
        return Ok(());
    }

    // Live counts per layer/type.
    let mut kind_counts = [0u32; 4];
    let mut blend_counts = [0u32; 5];
    for p in &parts {
        kind_counts[kind_index(p.kind)] += 1;
        blend_counts[blend_index(p.blend)] += 1;
    }

    let ctx = <active_renderer::ActiveRenderer as ::renderer::Renderer>::egui_contexts_ctx_mut(
        &mut contexts,
    )?;
    // Full height, rather than auto-sized to the open sections.
    let panel_h = (renderer_feeder::RendererFeeder::rect_height(
        &renderer_feeder::RendererFeeder::context_content_rect(ctx),
    ) - 32.0)
        .max(120.0);
    renderer_feeder::RendererFeeder::window_show(
        renderer_feeder::RendererFeeder::window_frame(
            renderer_feeder::RendererFeeder::window_anchor(
                renderer_feeder::RendererFeeder::window_movable(
                    renderer_feeder::RendererFeeder::window_collapsible(
                        renderer_feeder::RendererFeeder::window_resizable(
                            renderer_feeder::RendererFeeder::window_title_bar(
                                renderer_feeder::RendererFeeder::window_new("benilla_debug"),
                                false,
                            ),
                            false,
                        ),
                        false,
                    ),
                    false,
                ),
                egui::Align2::RIGHT_TOP,
                renderer_feeder::RendererFeeder::vec2(-8.0, 8.0),
            ),
            renderer_feeder::RendererFeeder::frame_inner_margin(
                renderer_feeder::RendererFeeder::frame_corner_radius(
                    renderer_feeder::RendererFeeder::frame_fill(egui::Frame::NONE, OVERLAY_FILL),
                    5.0,
                ),
                renderer_feeder::RendererFeeder::margin_symmetric(10, 8),
            ),
        ),
        ctx,
        |ui| {
            // Brighten like the overlays but keep wrapping, so labels reflow rather than clip.
            renderer_feeder::RendererFeeder::ui_visuals_mut(&mut *ui).override_text_color =
                Some(OVERLAY_TEXT);
            renderer_feeder::RendererFeeder::ui_set_width(&mut *ui, 280.0); // fixed width, no resize handle
            renderer_feeder::RendererFeeder::ui_set_height(&mut *ui, panel_h); // fill the height; sections scroll within it

            renderer_feeder::RendererFeeder::scroll_area_show(
                renderer_feeder::RendererFeeder::scroll_area_max_height(
                    renderer_feeder::RendererFeeder::scroll_area_auto_shrink(
                        renderer_feeder::RendererFeeder::scroll_area_vertical(),
                        [false, false],
                    ), // Room for the pinned footer: three lines, as a wider font wraps the hotkey map.
                    panel_h - 56.0,
                ),
                ui,
                |ui| {
                    // Disjoint borrows of the sections so each can drive its own widgets.
                    let DebugState {
                        models: m,
                        lighting: l,
                        sound: s,
                        weather: w,
                        water: wa,
                        ..
                    } = &mut *debug;
                    renderer_feeder::RendererFeeder::collapsing_header_show(
                        renderer_feeder::RendererFeeder::collapsing_header_default_open(
                            renderer_feeder::RendererFeeder::collapsing_header_new("World"),
                            true,
                        ),
                        ui,
                        |ui| world_section(ui, &mut world),
                    );

                    renderer_feeder::RendererFeeder::collapsing_header_show(
                        renderer_feeder::RendererFeeder::collapsing_header_default_open(
                            renderer_feeder::RendererFeeder::collapsing_header_new("Models"),
                            false,
                        ),
                        ui,
                        |ui| {
                            renderer_feeder::RendererFeeder::ui_strong(
                                &mut *ui,
                                "Layer (blend mode)",
                            );
                            for i in 0..BLEND_LABELS.len() {
                                renderer_feeder::RendererFeeder::ui_checkbox(
                                    &mut *ui,
                                    &mut m.blend_visible[i],
                                    format!("{}  ·  {}", BLEND_LABELS[i], blend_counts[i]),
                                );
                            }

                            renderer_feeder::RendererFeeder::ui_add_space(&mut *ui, 6.0);
                            renderer_feeder::RendererFeeder::ui_strong(&mut *ui, "Type");
                            for k in MODEL_KINDS {
                                renderer_feeder::RendererFeeder::ui_checkbox(
                                    &mut *ui,
                                    &mut m.kind_visible[kind_index(k)],
                                    format!("{}  ·  {}", kind_label(k), kind_counts[kind_index(k)]),
                                );
                            }
                            // Doodad animation cost: anim hosts, ticking ones (hidden ones pause),
                            // material-alpha samplers and UV-scrolling materials.
                            let ticking = anim_hosts.iter().filter(|h| h.active).count();
                            // Samplers at 0 are batches the reference culls (`A <= 0`,
                            // `0x707b3a`-`0x707b5c`), such as a voidwalker's death-only geometry;
                            // `dim` counts batches drawn below full strength.
                            let (mut hidden, mut dim) = (0usize, 0usize);
                            for m in &mat_anims {
                                if m.current <= 0.0 {
                                    hidden += 1;
                                } else if m.current < 1.0 {
                                    dim += 1;
                                }
                            }
                            renderer_feeder::RendererFeeder::ui_label(
                                &mut *ui,
                                format!(
                                    "animated doodads  ·  {} ({} ticking)  ·  {} material \
                                 ({hidden} culled, {dim} dimmed)  ·  {} uv",
                                    anim_hosts.iter().count(),
                                    ticking,
                                    mat_anims.iter().count(),
                                    uv_mats.0.len(),
                                ),
                            );

                            renderer_feeder::RendererFeeder::ui_add_space(&mut *ui, 6.0);
                            // WMO portal cull A/B: off, every building group always draws.
                            renderer_feeder::RendererFeeder::ui_checkbox(
                                &mut *ui,
                                &mut m.portal_cull,
                                "WMO portal visibility cull",
                            );
                            // Dumps the seed and per-portal verdicts to a file.
                            if renderer_feeder::RendererFeeder::response_clicked(
                                &renderer_feeder::RendererFeeder::ui_button(
                                    &mut *ui,
                                    "dump WMO cull trace",
                                ),
                            ) {
                                // Into the diagnostics folder; the world crate has no
                                // `local_state`, and a hermetic run has no folder at all.
                                match crate::local_state::diagnostics_dir() {
                                    Some(dir) => {
                                        cull_probe.dump_to = Some(dir.join("wmo-cull-trace.txt"));
                                    }
                                    None => bevy::log::warn!(
                                        "wmo cull trace: no benilla-config folder to write into \
                                         (hermetic run) — set WOW_CULLDUMP=<path> to name one"
                                    ),
                                }
                            }
                        },
                    );

                    renderer_feeder::RendererFeeder::collapsing_header_show(
                        renderer_feeder::RendererFeeder::collapsing_header_default_open(
                            renderer_feeder::RendererFeeder::collapsing_header_new("Lighting"),
                            false,
                        ),
                        ui,
                        |ui| {
                            // Time of day drives the Light.dbc colours and the sun's arc.
                            renderer_feeder::RendererFeeder::ui_strong(
                                &mut *ui,
                                format!(
                                    "Time of day: {}  ({})",
                                    hhmm(clock.minute),
                                    source_label(clock.source),
                                ),
                            );
                            renderer_feeder::RendererFeeder::ui_checkbox(
                                &mut *ui,
                                &mut l.follow_server_time,
                                "follow server clock",
                            );
                            renderer_feeder::RendererFeeder::ui_add_enabled_ui(
                                &mut *ui,
                                !l.follow_server_time,
                                |ui| {
                                    renderer_feeder::RendererFeeder::ui_horizontal(
                                        &mut *ui,
                                        |ui| {
                                            renderer_feeder::RendererFeeder::ui_add(&mut *ui, renderer_feeder::RendererFeeder::slider_custom_formatter(renderer_feeder::RendererFeeder::slider_text(renderer_feeder::RendererFeeder::slider_new(&mut l.manual_minute, 0..=1439), "scrub time"), |n, _| hhmm(n as u32)),
                                    );
                                            // Exact entry: drag by one minute, or type a minute or `HH:MM`.
                                            renderer_feeder::RendererFeeder::ui_add(&mut *ui, renderer_feeder::RendererFeeder::drag_value_custom_parser(renderer_feeder::RendererFeeder::drag_value_custom_formatter(renderer_feeder::RendererFeeder::drag_value_speed(renderer_feeder::RendererFeeder::drag_value_range(renderer_feeder::RendererFeeder::drag_value_new(&mut l.manual_minute), 0..=1439), 1.0), |n, _| hhmm(n as u32)), |s| {
                                                let s = s.trim();
                                                if let Some((h, m)) = s.split_once(':') {
                                                    let h: u32 = h.trim().parse().ok()?;
                                                    let m: u32 = m.trim().parse().ok()?;
                                                    Some(((h % 24) * 60 + (m % 60)) as f64)
                                                } else {
                                                    s.parse::<f64>().ok()
                                                }
                                            }),
                                    );
                                        },
                                    );
                                },
                            );

                            renderer_feeder::RendererFeeder::ui_add_space(&mut *ui, 6.0);
                            renderer_feeder::RendererFeeder::ui_strong(
                                &mut *ui,
                                "Resolved (Light.dbc, this time)",
                            );
                            // 0..255 bytes, for eyedropping against the reference, and a swatch.
                            let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as i32;
                            let swatch = |ui: &mut egui::Ui, name: &str, c: [f32; 3]| {
                                let (r, g, b) = (byte(c[0]), byte(c[1]), byte(c[2]));
                                let col = egui::Color32::from_rgb(r as u8, g as u8, b as u8);
                                // The label is tinted the resolved colour, as its own swatch.
                                renderer_feeder::RendererFeeder::ui_colored_label(
                                    &mut *ui,
                                    col,
                                    format!("{name}  [{r}, {g}, {b}]"),
                                );
                            };
                            swatch(ui, "ambient (row 1)", lighting.ambient);
                            swatch(ui, "diffuse (row 0)", lighting.diffuse);
                            swatch(ui, "specular (row 9)", lighting.spec);
                            // The fog colour (row 7) is also `ClearColor` behind the dome.
                            swatch(ui, "fog / backdrop (row 7)", lighting.fog_color);
                            let d = scene.to_sun();
                            renderer_feeder::RendererFeeder::ui_label(
                                &mut *ui,
                                renderer_feeder::RendererFeeder::rich_text_weak(
                                    renderer_feeder::RendererFeeder::rich_text_new(format!(
                                        "to sun  ({:+.2}, {:+.2}, {:+.2})",
                                        d.x, d.y, d.z
                                    )),
                                ),
                            );
                            renderer_feeder::RendererFeeder::ui_add_space(&mut *ui, 8.0);
                            renderer_feeder::RendererFeeder::ui_checkbox(
                                &mut *ui,
                                &mut l.disable_fog,
                                "disable distance fog",
                            );
                            renderer_feeder::RendererFeeder::ui_checkbox(
                                &mut *ui,
                                &mut l.disable_sky_dome,
                                "disable sky dome",
                            );
                        },
                    );

                    renderer_feeder::RendererFeeder::collapsing_header_show(
                        renderer_feeder::RendererFeeder::collapsing_header_default_open(
                            renderer_feeder::RendererFeeder::collapsing_header_new(
                                "Lighting & shadows",
                            ),
                            false,
                        ),
                        ui,
                        |ui| {
                            lighting_controls::section(ui, &video, script.as_deref_mut());
                        },
                    );

                    renderer_feeder::RendererFeeder::collapsing_header_show(
                        renderer_feeder::RendererFeeder::collapsing_header_default_open(
                            renderer_feeder::RendererFeeder::collapsing_header_new("Weather"),
                            false,
                        ),
                        ui,
                        |ui| {
                            // The two ramped channels.
                            if let Some(ws) = weather_state.as_ref() {
                                renderer_feeder::RendererFeeder::ui_strong(
                                    &mut *ui,
                                    format!(
                                        "{:?}  ·  effect {:.2}  ·  sky {:.2}  ·  storm blend {:.2}",
                                        ws.effect_kind,
                                        ws.effect_density,
                                        ws.sky_density,
                                        benilla_world::weather::storm_blend(ws.sky_density),
                                    ),
                                );
                            }
                            // The `weatherDensity` CVar (Weather Intensity 0-3), scaling spawn
                            // gain through the `0x67b870` quality table.
                            if let Some(ws) = weather_state.as_mut() {
                                let mut wd = ws.weather_density;
                                renderer_feeder::RendererFeeder::ui_horizontal(&mut *ui, |ui| {
                                    renderer_feeder::RendererFeeder::ui_label(
                                        &mut *ui,
                                        "weather intensity",
                                    );
                                    for v in 0..=3u8 {
                                        renderer_feeder::RendererFeeder::ui_selectable_value(
                                            &mut *ui,
                                            &mut wd,
                                            v,
                                            format!("{v}"),
                                        );
                                    }
                                });
                                if wd != ws.weather_density {
                                    ws.weather_density = wd;
                                }
                            }
                            // The override drives the same apply path as the wire.
                            let before = (w.force, w.kind, w.grade.to_bits(), w.instant);
                            renderer_feeder::RendererFeeder::ui_checkbox(
                                &mut *ui,
                                &mut w.force,
                                "override server weather",
                            );
                            renderer_feeder::RendererFeeder::ui_add_enabled_ui(
                                &mut *ui,
                                w.force,
                                |ui| {
                                    renderer_feeder::RendererFeeder::ui_horizontal(
                                        &mut *ui,
                                        |ui| {
                                            for (v, name) in
                                                [(0, "fine"), (1, "rain"), (2, "snow"), (3, "sand")]
                                            {
                                                renderer_feeder::RendererFeeder::ui_selectable_value(&mut *ui, &mut w.kind, v, name);
                                            }
                                        },
                                    );
                                    renderer_feeder::RendererFeeder::ui_add(
                                        &mut *ui,
                                        renderer_feeder::RendererFeeder::slider_text(
                                            renderer_feeder::RendererFeeder::slider_new(
                                                &mut w.grade,
                                                0.0..=1.0,
                                            ),
                                            "grade",
                                        ),
                                    );
                                    renderer_feeder::RendererFeeder::ui_checkbox(
                                        &mut *ui,
                                        &mut w.instant,
                                        "instant (skip the ramp)",
                                    );
                                },
                            );
                            if before != (w.force, w.kind, w.grade.to_bits(), w.instant) {
                                w.dirty = true;
                            }
                        },
                    );

                    renderer_feeder::RendererFeeder::collapsing_header_show(
                        renderer_feeder::RendererFeeder::collapsing_header_default_open(
                            renderer_feeder::RendererFeeder::collapsing_header_new("Sound"),
                            false,
                        ),
                        ui,
                        |ui| {
                            renderer_feeder::RendererFeeder::ui_checkbox(
                                &mut *ui,
                                &mut sound_cfg.enabled,
                                "enabled",
                            );
                            renderer_feeder::RendererFeeder::ui_checkbox(
                                &mut *ui,
                                &mut sound_cfg.muted,
                                format!("muted ({DEV_CHORD}+M)"),
                            );
                            renderer_feeder::RendererFeeder::ui_add(
                                &mut *ui,
                                renderer_feeder::RendererFeeder::slider_text(
                                    renderer_feeder::RendererFeeder::slider_new(
                                        &mut sound_cfg.master,
                                        0.0..=1.0,
                                    ),
                                    "master",
                                ),
                            );
                            renderer_feeder::RendererFeeder::ui_add(
                                &mut *ui,
                                renderer_feeder::RendererFeeder::slider_text(
                                    renderer_feeder::RendererFeeder::slider_new(
                                        &mut sound_cfg.sfx,
                                        0.0..=1.0,
                                    ),
                                    "sfx",
                                ),
                            );
                            renderer_feeder::RendererFeeder::ui_add(
                                &mut *ui,
                                renderer_feeder::RendererFeeder::slider_text(
                                    renderer_feeder::RendererFeeder::slider_new(
                                        &mut sound_cfg.music,
                                        0.0..=1.0,
                                    ),
                                    "music",
                                ),
                            );
                            renderer_feeder::RendererFeeder::ui_add(
                                &mut *ui,
                                renderer_feeder::RendererFeeder::slider_text(
                                    renderer_feeder::RendererFeeder::slider_new(
                                        &mut sound_cfg.ambience,
                                        0.0..=1.0,
                                    ),
                                    "ambience",
                                ),
                            );
                            renderer_feeder::RendererFeeder::ui_checkbox(
                                &mut *ui,
                                &mut sound_cfg.limiter,
                                "output limiter",
                            );
                            renderer_feeder::RendererFeeder::ui_separator(&mut *ui);
                            renderer_feeder::RendererFeeder::ui_label(
                                &mut *ui,
                                "kit probe: a SoundEntries id or name",
                            );
                            renderer_feeder::RendererFeeder::ui_text_edit_singleline(
                                &mut *ui,
                                &mut s.kit_query,
                            );
                            renderer_feeder::RendererFeeder::ui_add(
                                &mut *ui,
                                renderer_feeder::RendererFeeder::slider_text(
                                    renderer_feeder::RendererFeeder::slider_new(
                                        &mut s.play_copies,
                                        1..=16,
                                    ),
                                    "copies, one frame",
                                ),
                            );
                            if renderer_feeder::RendererFeeder::response_clicked(
                                &renderer_feeder::RendererFeeder::ui_button(&mut *ui, "Play kit"),
                            ) {
                                s.play_kit = true;
                            }
                        },
                    );

                    // Connection state and every opcode the codec ignored or failed to parse.
                    renderer_feeder::RendererFeeder::collapsing_header_show(
                        renderer_feeder::RendererFeeder::collapsing_header_default_open(
                            renderer_feeder::RendererFeeder::collapsing_header_new("Net"),
                            false,
                        ),
                        ui,
                        |ui| {
                            // The last sample, not the meter's ring average.
                            let last_rtt = ping.0.lock_recover().last_rtt_ms;
                            renderer_feeder::RendererFeeder::ui_label(
                                &mut *ui,
                                if net_status.connected {
                                    match last_rtt {
                                        Some(ms) => format!("connected · {ms} ms ping"),
                                        None => "connected".to_string(),
                                    }
                                } else {
                                    format!(
                                        "disconnected — {}",
                                        net_status
                                            .last_reason
                                            .as_deref()
                                            .unwrap_or("never connected")
                                    )
                                },
                            );
                            renderer_feeder::RendererFeeder::ui_add_space(&mut *ui, 4.0);
                            renderer_feeder::RendererFeeder::ui_strong(
                                &mut *ui,
                                "dropped packets (opcode · count)",
                            );
                            if dropped.0.is_empty() {
                                renderer_feeder::RendererFeeder::ui_label(
                                    &mut *ui,
                                    "none — every received opcode parsed",
                                );
                            } else {
                                let mut rows: Vec<_> = dropped.0.iter().collect();
                                rows.sort_by_key(|(_, t)| {
                                    std::cmp::Reverse(t.unknown + t.unparseable)
                                });
                                for (op, t) in rows {
                                    let name =
                                        benilla_protocol::messages::opcode_name(*op).unwrap_or("?");
                                    let mut line =
                                        format!("{op:#06x} {name} · {}", t.unknown + t.unparseable);
                                    if t.unparseable > 0 {
                                        line.push_str(&format!(
                                            "  ({} parse-errored)",
                                            t.unparseable
                                        ));
                                    }
                                    renderer_feeder::RendererFeeder::ui_label(&mut *ui, line);
                                }
                            }
                        },
                    );
                    // The step-up probe's last blocked-frame report, live, so a run can be seen
                    // to fire at the intended spot.
                    renderer_feeder::RendererFeeder::collapsing_header_show(
                        renderer_feeder::RendererFeeder::collapsing_header_default_open(
                            renderer_feeder::RendererFeeder::collapsing_header_new("Step-up"),
                            false,
                        ),
                        ui,
                        |ui| {
                            let (report, at) = crate::player::step_probe::latest();
                            if report.is_empty() {
                                renderer_feeder::RendererFeeder::ui_label(&mut *ui, renderer_feeder::RendererFeeder::rich_text_color(renderer_feeder::RendererFeeder::rich_text_new(
                                        "no blocked walk frame yet — walk square into the thing \
                                         that will not step up",
                                    ), OVERLAY_TEXT_DIM),
                                );
                                return;
                            }
                            renderer_feeder::RendererFeeder::ui_label(
                                &mut *ui,
                                renderer_feeder::RendererFeeder::rich_text_color(
                                    renderer_feeder::RendererFeeder::rich_text_small(
                                        renderer_feeder::RendererFeeder::rich_text_new(format!(
                                            "last fired t={at:.1}s"
                                        )),
                                    ),
                                    OVERLAY_TEXT_DIM,
                                ),
                            );
                            renderer_feeder::RendererFeeder::scroll_area_show(
                                renderer_feeder::RendererFeeder::scroll_area_id_salt(
                                    renderer_feeder::RendererFeeder::scroll_area_horizontal(),
                                    "stepup_report",
                                ),
                                ui,
                                |ui| {
                                    for line in report {
                                        renderer_feeder::RendererFeeder::ui_label(
                                            &mut *ui,
                                            renderer_feeder::RendererFeeder::rich_text_monospace(
                                                renderer_feeder::RendererFeeder::rich_text_small(
                                                    renderer_feeder::RendererFeeder::rich_text_new(
                                                        line,
                                                    ),
                                                ),
                                            ),
                                        );
                                    }
                                },
                            );
                        },
                    );
                    // The water tier's own instruments. Both draw the cubemap reflection probes,
                    // which are otherwise invisible: they are placed on a world-anchored lattice,
                    // captured one at a time and retired as the player moves, with nothing on screen
                    // saying so — which made "is there a probe near me?" and "did walking here throw
                    // half of them away?" questions only a trace log could answer.
                    renderer_feeder::RendererFeeder::collapsing_header_show(
                        renderer_feeder::RendererFeeder::collapsing_header_default_open(
                            renderer_feeder::RendererFeeder::collapsing_header_new("Water"),
                            false,
                        ),
                        ui,
                        |ui| {
                            renderer_feeder::RendererFeeder::ui_label(
                                &mut *ui,
                                renderer_feeder::RendererFeeder::rich_text_color(
                                    renderer_feeder::RendererFeeder::rich_text_small(
                                        renderer_feeder::RendererFeeder::rich_text_new(
                                            "reflection probes — green: the water is reading it; \
                                     grey: placed, no cube yet",
                                        ),
                                    ),
                                    OVERLAY_TEXT_DIM,
                                ),
                            );
                            renderer_feeder::RendererFeeder::ui_checkbox(
                                &mut *ui,
                                &mut wa.probe_minimap,
                                "probes on the minimap",
                            );
                            renderer_feeder::RendererFeeder::ui_checkbox(
                                &mut *ui,
                                &mut wa.probe_world,
                                "probes in the world",
                            );
                            renderer_feeder::RendererFeeder::ui_checkbox(
                                &mut *ui,
                                &mut wa.probe_off,
                                "probe off",
                            );
                            renderer_feeder::RendererFeeder::ui_checkbox(
                                &mut *ui,
                                &mut wa.surface2,
                                "dispersive wave surface (off: old ripples)",
                            );
                            renderer_feeder::RendererFeeder::response_on_hover_text(
                                renderer_feeder::RendererFeeder::ui_checkbox(
                                    &mut *ui,
                                    &mut wa.soft_shore,
                                    "soft shoreline",
                                ),
                                "the water fades in over its first third of a yard of depth, \
                                 the wet bed and wet line with it (off: the hard cut)",
                            );
                            renderer_feeder::RendererFeeder::response_on_hover_text(
                                renderer_feeder::RendererFeeder::ui_checkbox(
                                    &mut *ui,
                                    &mut wa.lively,
                                    "lively reflection",
                                ),
                                "the reflection's strength per wave, toward the eye or away, \
                                 averaged smoothly at distance (off: one level under the gloss)",
                            );
                            renderer_feeder::RendererFeeder::response_on_hover_text(
                                renderer_feeder::RendererFeeder::ui_checkbox(
                                    &mut *ui,
                                    &mut wa.surface_height,
                                    "surface height",
                                ),
                                "the surface rises and falls with the long waves and the wake \
                                 near the eye, on a finer grid there (off: a flat sheet)",
                            );
                            renderer_feeder::RendererFeeder::response_on_hover_text(renderer_feeder::RendererFeeder::ui_checkbox(&mut *ui, &mut wa.reflect_waves, "waves in the reflection"), "the reflected picture follows the resolved waves, near \
                                     water breaks it into moving patches (off: the long waves only)",
                                );
                            renderer_feeder::RendererFeeder::response_on_hover_text(
                                renderer_feeder::RendererFeeder::ui_checkbox(
                                    &mut *ui,
                                    &mut wa.sky_waves,
                                    "sky across the waves",
                                ),
                                "each wave reflects the sky along its own ray: tilted to the \
                                 horizon brighter, tilted up deeper (off: one flat sky)",
                            );
                            renderer_feeder::RendererFeeder::response_on_hover_text(
                                renderer_feeder::RendererFeeder::ui_checkbox(
                                    &mut *ui,
                                    &mut wa.crest_shade,
                                    "crest shading",
                                ),
                                "crests a little lighter, troughs a little darker, under the \
                                 light the water is lit by (off: none)",
                            );
                            renderer_feeder::RendererFeeder::response_on_hover_text(
                                renderer_feeder::RendererFeeder::ui_add(
                                    &mut *ui,
                                    renderer_feeder::RendererFeeder::slider_text(
                                        renderer_feeder::RendererFeeder::slider_fixed_decimals(
                                            renderer_feeder::RendererFeeder::slider_new(
                                                &mut wa.transparency,
                                                0.0..=2.0,
                                            ),
                                            2,
                                        ),
                                        "water transparency",
                                    ),
                                ),
                                "0 the first Improved body, 1 the default, 2 the clearest: \
                                 the clarity and the authored bed floor together",
                            );
                            renderer_feeder::RendererFeeder::response_on_hover_text(
                                renderer_feeder::RendererFeeder::ui_add(
                                    &mut *ui,
                                    renderer_feeder::RendererFeeder::slider_text(
                                        renderer_feeder::RendererFeeder::slider_fixed_decimals(
                                            renderer_feeder::RendererFeeder::slider_logarithmic(
                                                renderer_feeder::RendererFeeder::slider_new(
                                                    &mut wa.depth_falloff,
                                                    0.25..=4.0,
                                                ),
                                                true,
                                            ),
                                            2,
                                        ),
                                        "depth falloff",
                                    ),
                                ),
                                "how fast the water closes with depth: 1 the default, \
                                 below 1 the bed stays visible deeper",
                            );
                            renderer_feeder::RendererFeeder::response_on_hover_text(
                                renderer_feeder::RendererFeeder::ui_add(
                                    &mut *ui,
                                    renderer_feeder::RendererFeeder::slider_text(
                                        renderer_feeder::RendererFeeder::slider_fixed_decimals(
                                            renderer_feeder::RendererFeeder::slider_new(
                                                &mut wa.saturation,
                                                0.0..=2.0,
                                            ),
                                            2,
                                        ),
                                        "water saturation",
                                    ),
                                ),
                                "the body colour: 0 grey, 1 the default, 2 rich",
                            );
                            renderer_feeder::RendererFeeder::response_on_hover_text(
                                renderer_feeder::RendererFeeder::ui_add(
                                    &mut *ui,
                                    renderer_feeder::RendererFeeder::slider_text(
                                        renderer_feeder::RendererFeeder::slider_fixed_decimals(
                                            renderer_feeder::RendererFeeder::slider_new(
                                                &mut wa.brightness,
                                                0.5..=1.5,
                                            ),
                                            2,
                                        ),
                                        "water brightness",
                                    ),
                                ),
                                "the body colour's brightness, hue kept",
                            );
                            renderer_feeder::RendererFeeder::response_on_hover_text(
                                renderer_feeder::RendererFeeder::ui_add(
                                    &mut *ui,
                                    renderer_feeder::RendererFeeder::slider_text(
                                        renderer_feeder::RendererFeeder::slider_fixed_decimals(
                                            renderer_feeder::RendererFeeder::slider_new(
                                                &mut wa.caustics,
                                                0.0..=3.0,
                                            ),
                                            2,
                                        ),
                                        "caustics intensity",
                                    ),
                                ),
                                "the caustic net above and below water: 0 off, 1 the default",
                            );
                            // The debug views: a pipeline variant, compiled on first use.
                            use benilla_world::dev_state::WATER_VIEWS;
                            renderer_feeder::RendererFeeder::combo_box_show_ui(
                                renderer_feeder::RendererFeeder::combo_box_selected_text(
                                    renderer_feeder::RendererFeeder::combo_box_from_label(
                                        "debug view",
                                    ),
                                    WATER_VIEWS
                                        .get(usize::from(wa.view))
                                        .copied()
                                        .unwrap_or("?"),
                                ),
                                ui,
                                |ui| {
                                    for (id, name) in (0u8..).zip(WATER_VIEWS) {
                                        renderer_feeder::RendererFeeder::ui_selectable_value(
                                            &mut *ui,
                                            &mut wa.view,
                                            id,
                                            name,
                                        );
                                    }
                                },
                            );
                        },
                    );
                },
            );

            // The pinned footer: the dev-surface hotkey map.
            renderer_feeder::RendererFeeder::ui_separator(&mut *ui);
            renderer_feeder::RendererFeeder::ui_label(
                &mut *ui,
                renderer_feeder::RendererFeeder::rich_text_color(
                    renderer_feeder::RendererFeeder::rich_text_small(
                        renderer_feeder::RendererFeeder::rich_text_new(format!(
                            "{DEV_CHORD}:  D panel · P perf · I inspect · M mute · F free-fly"
                        )),
                    ),
                    OVERLAY_TEXT_DIM,
                ),
            );
            // The build; a click copies the full sha.
            let build = renderer_feeder::RendererFeeder::ui_add(
                &mut *ui,
                renderer_feeder::RendererFeeder::label_sense(
                    renderer_feeder::RendererFeeder::label_new(
                        renderer_feeder::RendererFeeder::rich_text_color(
                            renderer_feeder::RendererFeeder::rich_text_small(
                                renderer_feeder::RendererFeeder::rich_text_new(format!(
                                    "build {}",
                                    stamp.summary()
                                )),
                            ),
                            OVERLAY_TEXT_DIM,
                        ),
                    ),
                    renderer_feeder::RendererFeeder::sense_click(),
                ),
            );
            if !stamp.sha.is_empty()
                && renderer_feeder::RendererFeeder::response_clicked(
                    &renderer_feeder::RendererFeeder::response_on_hover_text(
                        build,
                        format!("{}\n(click to copy)", stamp.sha),
                    ),
                )
            {
                renderer_feeder::RendererFeeder::context_copy_text(
                    renderer_feeder::RendererFeeder::ui_ctx(ui),
                    stamp.sha.to_string(),
                );
            }
        },
    );
    Ok(())
}
