//! GFX (froxel volumetrics): the air in front of the camera, solved once in a 3-D grid.
//!
//! Tier 3 of `volumetricFog` ("Volume"). The haze below it is the reference client's: a zone
//! colour mixed in by distance, the same colour whether the air it tints stands in full sun or in
//! a mountain's shadow. The two lanes that DO know about shadow — `volumetric_light`'s shaft march
//! and `volumetric_fog`'s own lamp halos — can only ever ADD light; neither can tell the haze that
//! it is lying. That is what this lane is for.
//!
//! A view-space grid of froxels is marched one screen column per thread, front to back. Each
//! slice asks the shadow cascade whether its air is in sunlight and sums what the nearby lamps
//! light it with, blends both into the reprojected history of the same froxel, and integrates
//! them into two things:
//!
//! - **the lit share**, the fraction of the air in front of a pixel that the sun reaches, weighted
//!   by each slice's own contribution to what the eye sees through it. `volumetric_fog` reads it
//!   and darkens the haze colour toward [`SHADOW_FLOOR`] where the air is shadowed. Measured on an
//!   Elwynn overlook at noon, **74% of the frame has air the sun does not fully reach** — all of
//!   which the haze currently paints the same bright zone colour.
//! - **the lamps' in-scatter**, which is free once a volume exists: the phase lobe is evaluated at
//!   every point of the air instead of once per ray at its closest approach, the halo is
//!   attenuated by the medium it crosses, and it strengthens when the medium does, which the
//!   analytic halo cannot do because it integrates `1/r²` with no density in it at all.
//!
//! **The sun's SHAFTS are deliberately not here**, and that is a measurement, not an oversight.
//! Solving them in the volume and comparing against `volumetric_light`'s per-pixel march: the
//! volume loses at every grid this machine can afford. One froxel column hands the same value to
//! about a hundred pixels, and a tree canopy's shadow is far finer than that — at 160x90, 320x180
//! and 534x300 alike the shafts came out in hard horizontal steps where the march draws rays. So
//! the shafts stay on the march, the volume keeps the two jobs it is better at, and `docs/upstream/GRAPHICS.md`
//! records the sweep.
//!
//! Two smaller decisions worth their lines:
//! - The jitter moves where the air is **measured inside a froxel**, never which texel it is
//!   stored in, so the reprojection and both readers stay exactly on the grid and the history
//!   converges to the froxel's own mean instead of smearing across its neighbours. And the
//!   measurement moves **per slice**, not per column — see the shader; a column that samples one
//!   ray is what makes a volume band.
//! - The grid is a fixed froxel BUDGET, not a fixed divisor, so 1080p and 4K both solve about
//!   160x90x64 froxels and the cost and the volume's memory are the same on every monitor.
use crate::{
    shadow_core::{ShadowSet, ShadowSun},
    video::VideoConfig,
    volumetric_fog::{self, FogLabel, FogLamps, MAX_FOG_LAMPS},
    volumetric_light,
};
use benilla_world::{
    lighting::{ShadowHandover, WorldTime, WowLighting},
    view::WorldCamera,
    weather::WeatherState,
    wmo_portal::CameraInteriorClaim,
};
use bevy::camera::primitives::Frustum;
use bevy::core_pipeline::core_3d::graph::Core3d;
use bevy::core_pipeline::core_3d::graph::Node3d;
use bevy::core_pipeline::FullscreenShader;
use bevy::pbr::GpuLights;
use bevy::pbr::LightMeta;
use bevy::pbr::ViewLightsUniformOffset;
use bevy::pbr::ViewShadowBindings;
use bevy::pbr::MAX_CASCADES_PER_LIGHT;
use bevy::pbr::MAX_DIRECTIONAL_LIGHTS;
use bevy::render::camera::ExtractedCamera;
use bevy::render::extract_component::ExtractComponent;
use bevy::render::extract_component::ExtractComponentPlugin;
use bevy::render::render_graph::NodeRunError;
use bevy::render::render_graph::RenderGraphContext;
use bevy::render::render_graph::RenderLabel;
use bevy::render::render_graph::ViewNode;
use bevy::render::render_graph::ViewNodeRunner;
use bevy::render::render_resource::AddressMode;
use bevy::render::render_resource::BindGroupLayoutDescriptor;
use bevy::render::render_resource::CachedComputePipelineId;
use bevy::render::render_resource::CachedRenderPipelineId;
use bevy::render::render_resource::ColorTargetState;
use bevy::render::render_resource::ColorWrites;
use bevy::render::render_resource::CompareFunction;
use bevy::render::render_resource::ComputePassDescriptor;
use bevy::render::render_resource::ComputePipelineDescriptor;
use bevy::render::render_resource::Extent3d;
use bevy::render::render_resource::FilterMode;
use bevy::render::render_resource::FragmentState;
use bevy::render::render_resource::Operations;
use bevy::render::render_resource::PipelineCache;
use bevy::render::render_resource::RenderPassColorAttachment;
use bevy::render::render_resource::RenderPassDescriptor;
use bevy::render::render_resource::RenderPipelineDescriptor;
use bevy::render::render_resource::Sampler;
use bevy::render::render_resource::SamplerBindingType;
use bevy::render::render_resource::SamplerDescriptor;
use bevy::render::render_resource::ShaderStages;
use bevy::render::render_resource::ShaderType;
use bevy::render::render_resource::SpecializedRenderPipeline;
use bevy::render::render_resource::SpecializedRenderPipelines;
use bevy::render::render_resource::StorageTextureAccess;
use bevy::render::render_resource::TextureDimension;
use bevy::render::render_resource::TextureFormat;
use bevy::render::render_resource::TextureSampleType;
use bevy::render::render_resource::TextureUsages;
use bevy::render::render_resource::TextureView;
use bevy::render::render_resource::TextureViewDescriptor;
use bevy::render::render_resource::UniformBuffer;
use bevy::render::renderer::RenderContext;
use bevy::render::renderer::RenderDevice;
use bevy::render::renderer::RenderQueue;
use bevy::render::view::ExtractedView;
use bevy::render::view::Msaa;
use bevy::render::view::ViewDepthTexture;
use bevy::render::view::ViewTarget;
use bevy::render::view::ViewUniform;
use bevy::render::view::ViewUniformOffset;
use bevy::render::view::ViewUniforms;
use bevy::render::Render;
use bevy::render::RenderApp;
use bevy::render::RenderStartup;
use bevy::render::RenderSystems;
use bevy::shader::Shader;
use bevy::shader::ShaderDefVal;
use bevy::{ecs::query::QueryItem, prelude::*};
use wgpu::TextureDescriptor;

pub(crate) struct FroxelPlugin;

/// The `volumetricFog` rung this lane owns.
pub(crate) const FROXEL_TIER: u8 = 3;

/// How many froxels the screen plane is divided into, whatever the resolution: the step between
/// froxels is derived from this, not the other way round. 160x90 is one froxel per twelve pixels
/// at 1080p, and the same count — so the same cost and the same 22 MB of volume — at 4K.
const XY_BUDGET: u32 = 160 * 90;
/// Slices along the view ray, quadratically spaced over `near..far`.
const SLICES: u32 = 64;
/// The volume's near bound: the shaft march's own, inside which the near plane clips anyway.
const NEAR: f32 = volumetric_light::MARCH_START;
/// The volume's far bound (yd). Not the cascade's reach — the HAZE's, since the haze is what reads
/// the result, and `volumetric_fog::fog_path` stops integrating at 150. Past the last cascade the
/// column march has no shadow evidence and carries its own mean forward, which is the whole reason
/// this is a column march and not a froxel-per-invocation dispatch.
const FAR: f32 = 150.0;
/// How dark fully shadowed air leaves the haze colour. Fully LIT air is left at **exactly 1.0**,
/// which is the whole safety argument: at a floor of 1.0 this lane renders an Elwynn overlook
/// BYTE-IDENTICAL to the tier below it, so everything it changes is traceable to this one number.
/// Same shape of fit as the indirect-light lane's bounce being scaled by its own occlusion.
///
/// Measured on that overlook at noon against High: 0.72 moves 64.7% of the frame by up to 31/255,
/// 0.85 moves 57.5% by up to 17. Physics argues for far lower — sky-only illuminance is a quarter
/// of sun-plus-sky — but the haze colour here is an artist's value that already stands for average
/// air, and this is the largest look change of any graphics lane so far. 0.85 is half the
/// amplitude of what the author of the number first tried, deliberately.
const SHADOW_FLOOR: f32 = 0.85;

/// The floor for a given `volumetricFogShadow`: 1 is the shipped [`SHADOW_FLOOR`], 0 is exactly
/// 1.0 (the haze High draws, byte for byte), 2 is twice the shipped depth. The same 0..2 shape
/// every other look dial on that page uses, so "100% is the default" means the same thing here.
pub(crate) fn shadow_floor(strength: f32) -> f32 {
    (1.0 - (1.0 - SHADOW_FLOOR) * strength.clamp(0.0, 2.0)).clamp(0.0, 1.0)
}
/// The current frame's weight in the history. 0.12 is about an eight-frame window, which is the
/// jitter's own period: each offset in the sequence contributes about once per cycle.
const BLEND: f32 = 0.12;
/// Frames in the jitter sequence.
const JITTER_PERIOD: u32 = 8;
/// An eye that moved further than this in one frame did not move, it teleported (a zone-in, a
/// `.tele`, a cinematic cut), and nothing in the previous volume belongs to this one.
const HISTORY_CUT: f32 = 10.0;

/// The lamp gain. A froxel's in-scatter is `sigma · radiance`, but `volumetric_fog`'s analytic
/// halo integrates `1/r²` with no density in it at all — its night-and-weather ramp carries the
/// strength instead. Dividing by the clear-night extinction lands the two lanes at the same
/// brightness on a clear night, and lets a foggy one be brighter, which is both what a
/// participating medium does and what the Lamp Fog tooltip already promises.
fn lamp_gain() -> f32 {
    0.9 / volumetric_fog::density(0.0, 0.0, false)
}

/// What `volumetric_fog`'s uniform carries about this lane: the bounds its haze maps a distance
/// into, the floor it darkens toward, and whether there is a solved volume to read at all.
pub(crate) fn haze_terms(live: bool, floor: f32) -> Vec4 {
    Vec4::new(NEAR, FAR, floor, if live { 1.0 } else { 0.0 })
}

/// The 1x1x1 stand-in `volumetric_fog` binds when this lane is off. Its contents are never read —
/// the uniform's own flag decides that — but a bind group still needs something of the right
/// shape, and one pipeline beats two.
pub(crate) fn stub_volume(device: &RenderDevice) -> TextureView {
    volume(device, "froxel_stub", Extent3d::default())
}

/// The debug view the shader draws, from the knob. 3 and 4 are "the lamps alone" and "the sun
/// alone", which [`update_views`]'s two gates have already arranged by zeroing the other term, so
/// both of them want the in-scatter view.
fn shader_debug(knob: u8) -> u8 {
    match knob {
        0..=2 => knob,
        _ => 1,
    }
}

/// Session-only dev knobs, behind the same door as the other lanes' (`run_mode::dev_affordances`
/// and a capture): `WOW_FROXEL_DEBUG` (1 the lamps' in-scatter, 2 the lit share, 3 the lamps
/// alone, 4 the sun alone), `WOW_FROXEL_BLEND`, `WOW_FROXEL_DENSITY`, `WOW_FROXEL_FLOOR`.
#[derive(Resource, Clone, Copy)]
pub(crate) struct FroxelTune {
    debug: u8,
    blend: f32,
    density: f32,
    /// A capture's direct override of the floor the `volumetricFogShadow` dial otherwise sets.
    /// Read by `volumetric_fog`, which is the pass that applies it.
    pub(crate) floor: Option<f32>,
}

impl Default for FroxelTune {
    fn default() -> Self {
        Self {
            debug: 0,
            blend: BLEND,
            density: 1.0,
            floor: None,
        }
    }
}

impl FroxelTune {
    fn from_env() -> Self {
        let default = Self::default();
        if !(crate::run_mode::dev_affordances() && std::env::var_os("WOW_CAPTURE").is_some()) {
            return default;
        }
        let knob = |key: &str, fallback: f32| {
            std::env::var(key)
                .ok()
                .and_then(|v| v.parse::<f32>().ok())
                .filter(|v| v.is_finite())
                .unwrap_or(fallback)
        };
        Self {
            debug: knob("WOW_FROXEL_DEBUG", 0.0).clamp(0.0, 4.0) as u8,
            blend: knob("WOW_FROXEL_BLEND", default.blend).clamp(0.01, 1.0),
            density: knob("WOW_FROXEL_DENSITY", 1.0).clamp(0.0, 50.0),
            floor: std::env::var("WOW_FROXEL_FLOOR")
                .ok()
                .and_then(|v| v.parse::<f32>().ok())
                .filter(|v| v.is_finite())
                .map(|v| v.clamp(0.0, 1.0)),
        }
    }
}

/// The grid's own shape, shared with the render world because `prepare_resources` sizes the
/// volumes from it.
#[derive(Resource, Clone, Copy)]
struct FroxelGrid {
    budget: u32,
    slices: u32,
}

impl Default for FroxelGrid {
    fn default() -> Self {
        Self {
            budget: XY_BUDGET,
            slices: SLICES,
        }
    }
}

impl FroxelGrid {
    /// `WOW_FROXEL_XY` and `WOW_FROXEL_SLICES`, behind the same dev-capture door: the grid's shape
    /// is the one thing about this lane that cannot be judged from the code, so it is sweepable.
    fn from_env() -> Self {
        let default = Self::default();
        if !(crate::run_mode::dev_affordances() && std::env::var_os("WOW_CAPTURE").is_some()) {
            return default;
        }
        let knob = |key: &str, fallback: u32, hi: u32| {
            std::env::var(key)
                .ok()
                .and_then(|v| v.parse::<u32>().ok())
                .map_or(fallback, |v| v.clamp(16, hi))
        };
        Self {
            budget: knob("WOW_FROXEL_XY", default.budget, 1 << 20),
            slices: knob("WOW_FROXEL_SLICES", default.slices, 256),
        }
    }
}

/// Froxel counts for a viewport: one step for both axes, chosen so the plane holds about `budget`
/// froxels however many pixels it has.
fn grid_for(size: UVec2, grid: FroxelGrid) -> UVec3 {
    let pixels = (size.x.max(1) as f32) * (size.y.max(1) as f32);
    let step = ((pixels / grid.budget.max(1) as f32).sqrt().ceil() as u32).max(1);
    UVec3::new(
        size.x.div_ceil(step).max(1),
        size.y.div_ceil(step).max(1),
        grid.slices,
    )
}

/// The radical-inverse (Halton) sequence, the usual low-discrepancy pick for a jitter whose
/// consecutive frames must not fall near each other.
fn halton(mut index: u32, base: u32) -> f32 {
    let mut scale = 1.0;
    let mut result = 0.0;
    while index > 0 {
        scale /= base as f32;
        result += scale * (index % base) as f32;
        index /= base;
    }
    result
}

/// Where inside its froxel this frame measures the air, as a fraction of one froxel on each axis.
fn jitter_for(frame: u32) -> Vec3 {
    let index = frame % JITTER_PERIOD + 1;
    Vec3::new(halton(index, 2), halton(index, 3), halton(index, 5)) - Vec3::splat(0.5)
}

#[derive(Component, Clone, Copy, ExtractComponent, ShaderType)]
struct FroxelView {
    /// x = near (yd), y = far (yd), z = extinction per yard, w unused.
    range: Vec4,
    /// x = lamp count, y = the night/weather strength, z = [`lamp_gain`], w = the history blend.
    lamps: Vec4,
    /// x = 1 when a body casts at all, which is what makes the lit share meaningful; y = the
    /// debug view; zw unused.
    flags: Vec4,
    /// xyz = the froxel counts; w = 1 when the history holds a usable frame. Render world's.
    grid: Vec4,
    /// xyz = the sample offset inside the froxel. Render world's.
    jitter: Vec4,
    /// xyz = the previous frame's eye. Render world's.
    prev_eye: Vec4,
    /// The previous frame's `clip_from_world`. Render world's.
    prev_clip_from_world: Mat4,
    lamp_positions: [Vec4; MAX_FOG_LAMPS],
    lamp_colors: [Vec4; MAX_FOG_LAMPS],
}

impl Plugin for FroxelPlugin {
    fn build(&self, app: &mut App) {
        let tune = FroxelTune::from_env();
        app.insert_resource(tune)
            .add_plugins(ExtractComponentPlugin::<FroxelView>::default())
            .add_systems(
                Last,
                update_views.after(ShadowSet::Lanes).run_if(lane_wanted),
            );
        if !app.is_plugin_added::<AssetPlugin>() {
            return;
        }
        let shader = app.world_mut().resource_mut::<Assets<Shader>>().add(
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::shader_from_wgsl(
                include_str!("froxel.wgsl"),
                "froxel.wgsl",
            ),
        );
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::sub_app_add_render_graph_edges(<active_renderer::ActiveRenderer as ::renderer::Renderer>::sub_app_add_render_graph_node::<_, ViewNodeRunner<FroxelCompositeNode>>(<active_renderer::ActiveRenderer as ::renderer::Renderer>::sub_app_add_render_graph_node::<_, ViewNodeRunner<FroxelSolveNode>>(&mut *render_app
            .insert_resource(FroxelShader(shader))
            .insert_resource(FroxelGrid::from_env())
            .insert_resource(tune)
            .init_resource::<SpecializedRenderPipelines<FroxelPipeline>>()
            .add_systems(RenderStartup, init_pipeline)
            .add_systems(
                Render,
                (
                    prepare_pipelines.in_set(RenderSystems::Prepare),
                    (prepare_resources, retire_volumes)
                        .chain()
                        .in_set(RenderSystems::PrepareResources)
                        .in_set(FroxelPrepare),
                ),
            ), Core3d, FroxelSolveLabel), Core3d, FroxelLabel)
            // The solve runs BEFORE the haze, which is its reader. The lamp composite runs after
            // the shaft lane's seat: the two are different light and never each other's, but both
            // write the view target through `post_process_write`, so a chain is one order instead
            // of one the graph has to pick.
            , Core3d,
                (
                    Node3d::EndMainPass,
                    FroxelSolveLabel,
                    FogLabel,
                    crate::volumetric_light::VolLightLabel,
                    FroxelLabel,
                    Node3d::StartMainPassPostProcessing,
                ),
            );
    }
}

/// The lane's door. A system that runs and removes nothing is NOT free here — holding
/// `&mut Camera3d` for a frame changes which of the schedule's thousands of undeclared orders the
/// executor picks — so the lane asks before it reaches for the camera, and the condition itself
/// only reads. It was added chasing the last two bits of three tier 0-2 control frames and did
/// NOT fix them; `docs/upstream/GRAPHICS.md` says what did explain them. It stays because the rule it
/// follows is right whatever this particular frame was doing.
fn lane_wanted(
    video: Res<VideoConfig>,
    fog_override: Option<Res<volumetric_fog::FogOverride>>,
    seated: Query<(), With<FroxelView>>,
) -> bool {
    // Seated but no longer wanted still needs one more run, to take the component off again.
    !seated.is_empty() || live_tier(&video, fog_override.as_deref()) == FROXEL_TIER
}

/// The `volumetricFog` tier this lane answers to: the session override, else the setting.
fn live_tier(video: &VideoConfig, fog_override: Option<&volumetric_fog::FogOverride>) -> u8 {
    fog_override.map_or(video.volumetric_fog.min(FROXEL_TIER), |o| o.fog_tier(video))
}

#[allow(clippy::type_complexity)] // one Bevy system's full input set
fn update_views(
    mut commands: Commands,
    video: Res<VideoConfig>,
    fog_override: Option<Res<volumetric_fog::FogOverride>>,
    tune: Res<FroxelTune>,
    lighting: Res<WowLighting>,
    handover: Res<ShadowHandover>,
    clock: Res<WorldTime>,
    weather: Res<WeatherState>,
    interior: Res<CameraInteriorClaim>,
    scene_light: Res<bevy_adapter::SceneLight>,
    rendered: Option<Res<benilla_world::lighting::GameClock>>,
    suns: Query<&DirectionalLight, With<ShadowSun>>,
    mut cameras: Query<
        (
            Entity,
            &Camera,
            &mut Camera3d,
            Option<&GlobalTransform>,
            Option<&Frustum>,
        ),
        With<WorldCamera>,
    >,
) {
    let live = live_tier(&video, fog_override.as_deref()) == FROXEL_TIER;
    let rig_live = suns.iter().any(|sun| sun.shadows_enabled);
    let indoors = interior.0.is_some();
    // The lit share needs a body that actually casts, and the same hand-over policy the shaft lane
    // uses, so the two can never disagree about whether it is the sun's hour or the moon's. In a
    // room there is nothing for the sky's haze to stand in the shadow of.
    let body = live
        && rig_live
        && !indoors
        && tune.debug != 3
        && volumetric_light::light_body(&lighting, &scene_light, &handover).is_some();
    let weather_amount = weather
        .sky_density
        .max(weather.effect_density)
        .clamp(0.0, 1.0);
    let minute = crate::post::grading::rendered_minute(&clock, rendered.as_deref());
    // The lamp half keeps `lampFog`'s policy exactly, including its hard zero in daylight.
    let lamp_tier = fog_override
        .as_ref()
        .map_or(video.lamp_fog.min(2), |o| o.lamp_tier(&video));
    let lamp_strength = if !live || lamp_tier == 0 || tune.debug == 4 {
        0.0
    } else {
        volumetric_fog::lamp_haze_strength(scene_light.to_sun().y, weather_amount, indoors)
    };
    // The medium is the shaft lane's: the same dawn/weather law and the same zone scaling, so a
    // lamp's halo and a shaft's air agree about how thick the night is. Independent of the shaft
    // row's own tier — the haze is lit whether or not anyone is marching it.
    let sigma =
        volumetric_light::extinction(minute, weather_amount, lighting.fog_end()) * tune.density;
    for (entity, camera, mut camera3d, transform, frustum) in &mut cameras {
        let lamps = if lamp_strength > 0.0 && camera.is_active {
            volumetric_fog::select_fog_lamps(
                scene_light.table.as_slice(),
                transform.map_or(Vec3::ZERO, GlobalTransform::translation),
                frustum,
                volumetric_fog::lamp_limit(lamp_tier),
            )
        } else {
            FogLamps::default()
        };
        let body = body && camera.is_active;
        if !body && lamps.count == 0 {
            commands.entity(entity).remove::<FroxelView>();
            continue;
        }
        camera3d.depth_texture_usages.0 |=
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_usages_bits(
                &TextureUsages::TEXTURE_BINDING,
            );
        commands.entity(entity).insert(FroxelView {
            range: Vec4::new(NEAR, FAR, sigma, 0.0),
            lamps: Vec4::new(lamps.count as f32, lamp_strength, lamp_gain(), tune.blend),
            flags: Vec4::new(
                if body { 1.0 } else { 0.0 },
                f32::from(shader_debug(tune.debug)),
                0.0,
                0.0,
            ),
            grid: Vec4::ZERO,
            jitter: Vec4::ZERO,
            prev_eye: Vec4::ZERO,
            prev_clip_from_world: Mat4::ZERO,
            lamp_positions: lamps.positions,
            lamp_colors: lamps.colors,
        });
    }
}

#[derive(Resource)]
struct FroxelShader(Handle<Shader>);

#[derive(Debug, Hash, PartialEq, Eq, Clone, RenderLabel)]
struct FroxelSolveLabel;
#[derive(Debug, Hash, PartialEq, Eq, Clone, RenderLabel)]
struct FroxelLabel;

#[derive(Resource)]
struct FroxelPipeline {
    solve_layout: BindGroupLayoutDescriptor,
    /// `[single, multisampled]` depth.
    composite_layouts: [BindGroupLayoutDescriptor; 2],
    shader: Handle<Shader>,
    fullscreen: FullscreenShader,
    comparison: Sampler,
    linear: Sampler,
    solve: CachedComputePipelineId,
}

/// The composite's specialisation: the view target it writes and whether the depth it reads is
/// resolved. The solve stage has neither, so it is queued once at startup instead.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct FroxelKey {
    format: TextureFormat,
    multisampled: bool,
}

#[derive(Component)]
struct ViewFroxelPipeline(CachedRenderPipelineId);

fn light_defs() -> Vec<ShaderDefVal> {
    vec![
        ShaderDefVal::UInt(
            "MAX_DIRECTIONAL_LIGHTS".into(),
            MAX_DIRECTIONAL_LIGHTS as u32,
        ),
        ShaderDefVal::UInt(
            "MAX_CASCADES_PER_LIGHT".into(),
            MAX_CASCADES_PER_LIGHT as u32,
        ),
        ShaderDefVal::UInt("AVAILABLE_STORAGE_BUFFER_BINDINGS".into(), 0),
    ]
}

fn init_pipeline(
    mut commands: Commands,
    device: Res<RenderDevice>,
    shader: Res<FroxelShader>,
    fullscreen: Res<FullscreenShader>,
    cache: Res<PipelineCache>,
) {
    let solve_layout = <active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_layout_descriptor_new(
        "froxel_solve_layout",
        &<active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_layout_entries_sequential(
            ShaderStages::COMPUTE,
            (
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::uniform_buffer::<FroxelView>(false),
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::uniform_buffer::<ViewUniform>(true),
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::uniform_buffer::<GpuLights>(true),
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_2d_array(TextureSampleType::Depth),
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::sampler(SamplerBindingType::Comparison),
                // The previous frame's volume, read through a trilinear sampler at a reprojected
                // position that is never texel-aligned.
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_3d(TextureSampleType::Float { filterable: true }),
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::sampler(SamplerBindingType::Filtering),
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_storage_3d(TextureFormat::Rgba16Float, StorageTextureAccess::WriteOnly),
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_storage_3d(TextureFormat::Rgba16Float, StorageTextureAccess::WriteOnly),
            ),
        ),
    );
    let composite_layouts = [false, true].map(|multisampled| {
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_layout_descriptor_new(
            "froxel_composite_layout",
            &<active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_layout_entries_sequential(
                ShaderStages::FRAGMENT,
                (
                    <active_renderer::ActiveRenderer as ::renderer::Renderer>::uniform_buffer::<FroxelView>(false),
                    <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_2d(TextureSampleType::Float { filterable: false }),
                    if multisampled {
                        <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_depth_2d_multisampled()
                    } else {
                        <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_depth_2d()
                    },
                    <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_3d(TextureSampleType::Float { filterable: true }),
                    <active_renderer::ActiveRenderer as ::renderer::Renderer>::sampler(SamplerBindingType::Filtering),
                    <active_renderer::ActiveRenderer as ::renderer::Renderer>::uniform_buffer::<ViewUniform>(true),
                ),
            ),
        )
    });
    let mut defs = light_defs();
    defs.push("FROXEL_SOLVE".into());
    let solve = <active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_queue_compute_pipeline(&cache, ComputePipelineDescriptor {
        label: Some("froxel_solve".into()),
        layout: vec![solve_layout.clone()],
        push_constant_ranges: vec![],
        shader: shader.0.clone(),
        shader_defs: defs,
        entry_point: Some("cs_solve".into()),
        // No workgroup memory: every thread owns its own column and shares nothing.
        zero_initialize_workgroup_memory: false,
    });
    commands.insert_resource(FroxelPipeline {
        solve_layout,
        composite_layouts,
        shader: shader.0.clone(),
        fullscreen: fullscreen.clone(),
        comparison:
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_device_create_sampler(
                &device,
                &SamplerDescriptor {
                    compare: Some(CompareFunction::GreaterEqual),
                    min_filter: FilterMode::Linear,
                    mag_filter: FilterMode::Linear,
                    ..default()
                },
            ),
        linear:
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_device_create_sampler(
                &device,
                &SamplerDescriptor {
                    label: Some("froxel_volume_sampler"),
                    min_filter: FilterMode::Linear,
                    mag_filter: FilterMode::Linear,
                    address_mode_u: AddressMode::ClampToEdge,
                    address_mode_v: AddressMode::ClampToEdge,
                    address_mode_w: AddressMode::ClampToEdge,
                    ..default()
                },
            ),
        solve,
    });
}

impl SpecializedRenderPipeline for FroxelPipeline {
    type Key = FroxelKey;

    fn specialize(&self, key: Self::Key) -> RenderPipelineDescriptor {
        let mut defs = light_defs();
        defs.push("FROXEL_COMPOSITE".into());
        if key.multisampled {
            defs.push("MULTISAMPLED".into());
        }
        RenderPipelineDescriptor {
            label: Some("froxel_composite".into()),
            layout: vec![self.composite_layouts[key.multisampled as usize].clone()],
            vertex: <active_renderer::ActiveRenderer as ::renderer::Renderer>::fullscreen_shader_to_vertex_state(&self.fullscreen),
            fragment: Some(FragmentState {
                shader: self.shader.clone(),
                shader_defs: defs,
                entry_point: Some("fs_composite".into()),
                targets: vec![Some(ColorTargetState {
                    format: key.format,
                    blend: None,
                    write_mask: ColorWrites::ALL,
                })],
            }),
            ..default()
        }
    }
}

fn prepare_pipelines(
    mut commands: Commands,
    cache: Res<PipelineCache>,
    pipeline: Res<FroxelPipeline>,
    mut specialized: ResMut<SpecializedRenderPipelines<FroxelPipeline>>,
    views: Query<(Entity, &ViewTarget, &Msaa), With<FroxelView>>,
    all_views: Query<(&ViewTarget, &Msaa), With<Camera3d>>,
) {
    // Warm the composite on every 3-D view, tier on or off (the `pipe_warm` census contract): the
    // solve stage is queued at startup, so the row going live hits the cache, never a compile.
    let mut key = |target: &ViewTarget, msaa: &Msaa| {
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::specialized_render_pipelines_specialize(&mut *specialized, &cache,
            &pipeline,
            FroxelKey {
                format: <active_renderer::ActiveRenderer as ::renderer::Renderer>::view_target_main_texture_format(target),
                multisampled: <active_renderer::ActiveRenderer as ::renderer::Renderer>::msaa_samples(msaa) > 1,
            },
        )
    };
    for (target, msaa) in &all_views {
        key(target, msaa);
    }
    for (entity, target, msaa) in &views {
        let id = key(target, msaa);
        commands.entity(entity).insert(ViewFroxelPipeline(id));
    }
}

#[derive(Component)]
struct FroxelUniform(UniformBuffer<FroxelView>);

/// The three volumes and everything about them that only the render world knows: which history is
/// this frame's, how many frames have been written since they were made, and where the camera was
/// when the last one was.
#[derive(Component)]
pub(crate) struct FroxelVolumes {
    history: [TextureView; 2],
    solved: TextureView,
    size: Extent3d,
    frame: u32,
    /// Index into `history` written this frame; the other one is the reprojection source.
    current: usize,
    previous: Option<(Mat4, Vec3)>,
}

impl FroxelVolumes {
    /// The accumulated volume, whose alpha is the lit share `volumetric_fog`'s haze reads.
    pub(crate) fn solved(&self) -> &TextureView {
        &self.solved
    }

    /// Whether a completed solve stands in it. False for the frame the volumes are made in, and
    /// for the frame after a resize remakes them.
    pub(crate) fn ready(&self) -> bool {
        self.frame >= 1
    }
}

fn volume(device: &RenderDevice, label: &'static str, size: Extent3d) -> TextureView {
    <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_create_view_texture(
        &<active_renderer::ActiveRenderer as ::renderer::Renderer>::render_device_create_texture(
            device,
            &TextureDescriptor {
                label: Some(label),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D3,
                format: TextureFormat::Rgba16Float,
                usage: TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
        ),
        &TextureViewDescriptor::default(),
    )
}

/// The set `prepare_resources` runs in, so `volumetric_fog`'s own prepare can declare that it
/// reads this frame's answer rather than last frame's. A set, not the system itself: the system's
/// parameters are private to this module and naming it would make them public.
#[derive(SystemSet, Debug, Hash, PartialEq, Eq, Clone)]
pub(crate) struct FroxelPrepare;

#[allow(clippy::type_complexity)] // one Bevy system's full input set
fn prepare_resources(
    mut commands: Commands,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    grid: Res<FroxelGrid>,
    mut views: Query<(
        Entity,
        &ExtractedCamera,
        &ExtractedView,
        &FroxelView,
        Option<&mut FroxelUniform>,
        Option<&mut FroxelVolumes>,
    )>,
) {
    for (entity, camera, extracted, view, uniform, volumes) in &mut views {
        let Some(viewport) = camera.physical_viewport_size else {
            continue;
        };
        let counts = grid_for(viewport, *grid);
        let size = Extent3d {
            width: counts.x,
            height: counts.y,
            depth_or_array_layers: counts.z,
        };
        // Mirrors Bevy's own `ViewUniform` construction, so the matrix a frame stores as the
        // history's is the exact one the solve's froxel positions were built from.
        let eye = extracted.world_from_view.translation();
        let clip_from_world = extracted.clip_from_world.unwrap_or_else(|| {
            extracted.clip_from_view * extracted.world_from_view.to_matrix().inverse()
        });

        // The main world fills the lighting; these four are the frame's, and only the render world
        // has them.
        let mut patched = *view;
        patched.grid = counts.as_vec3().extend(0.0);
        patched.prev_clip_from_world = clip_from_world;
        patched.prev_eye = eye.extend(0.0);
        patched.jitter = jitter_for(0).extend(0.0);

        match volumes {
            // The volumes HOLD the history, so they are made once and kept; a fresh pair every
            // frame would leave nothing to reproject from. A resize is the one thing that
            // invalidates them, and it resets the frame counter with them.
            Some(mut volumes) if volumes.size == size => {
                volumes.current = (volumes.frame % 2) as usize;
                patched.jitter = jitter_for(volumes.frame).extend(0.0);
                if let Some((matrix, was)) = volumes.previous {
                    // An eye that moved further than this in one frame teleported, and nothing in
                    // the previous volume belongs to this one: the reprojection would be in
                    // bounds and wrong, which is the one failure a bounds test cannot catch.
                    if volumes.ready() && eye.distance(was) < HISTORY_CUT {
                        patched.grid.w = 1.0;
                        patched.prev_clip_from_world = matrix;
                        patched.prev_eye = was.extend(0.0);
                    }
                }
                volumes.previous = Some((clip_from_world, eye));
                volumes.frame = volumes.frame.wrapping_add(1);
            }
            _ => {
                commands.entity(entity).insert(FroxelVolumes {
                    history: [
                        volume(&device, "froxel_history_a", size),
                        volume(&device, "froxel_history_b", size),
                    ],
                    solved: volume(&device, "froxel_solved", size),
                    size,
                    frame: 0,
                    current: 0,
                    previous: None,
                });
            }
        }

        match uniform {
            Some(mut uniform) => {
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::uniform_buffer_set(
                    &mut uniform.0,
                    patched,
                );
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::uniform_buffer_write_buffer(&mut uniform.0, &device, &queue);
            }
            None => {
                let mut made =
                    <active_renderer::ActiveRenderer as ::renderer::Renderer>::uniform_buffer_from(
                        patched,
                    );
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::uniform_buffer_write_buffer(&mut made, &device, &queue);
                commands.entity(entity).insert(FroxelUniform(made));
            }
        }
    }
}

/// A view whose lane has gone quiet — no body casting and no lamp in range — keeps its volumes,
/// and `volumetric_fog` would go on reading the last solve in them. Dropping them says "no volume"
/// instead, which is also the right answer: with nothing shading the air, the haze is neutral.
/// It gives back the 22 MB too, which matters on the rung's own OFF setting.
fn retire_volumes(
    mut commands: Commands,
    stale: Query<Entity, (With<FroxelVolumes>, Without<FroxelView>)>,
) {
    for entity in &stale {
        commands.entity(entity).remove::<FroxelVolumes>();
    }
}

#[derive(Default)]
struct FroxelSolveNode;

impl ViewNode for FroxelSolveNode {
    type ViewQuery = (
        &'static ViewUniformOffset,
        &'static ViewLightsUniformOffset,
        &'static ViewShadowBindings,
        // Gates the pass: the uniform and the volumes outlive a disabled frame.
        &'static FroxelView,
        &'static FroxelUniform,
        &'static FroxelVolumes,
    );

    fn run<'w>(
        &self,
        _graph: &mut RenderGraphContext,
        context: &mut RenderContext<'w>,
        (view_offset, light_offset, shadows, _, uniform, volumes): QueryItem<
            'w,
            '_,
            Self::ViewQuery,
        >,
        world: &'w World,
    ) -> Result<(), NodeRunError> {
        let cache = world.resource::<PipelineCache>();
        let settings = world.resource::<FroxelPipeline>();
        let Some(solve) = <active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_get_compute_pipeline(cache, settings.solve) else {
            return Ok(());
        };
        let (Some(view), Some(lights), Some(params)) = (
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::dynamic_uniform_buffer_binding(&world.resource::<ViewUniforms>().uniforms),
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::dynamic_uniform_buffer_binding(&world.resource::<LightMeta>().view_gpu_lights),
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::uniform_buffer_binding(&uniform.0),
        ) else {
            return Ok(());
        };
        let current = volumes.current;
        let bind = <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_device_create_bind_group(<active_renderer::ActiveRenderer as ::renderer::Renderer>::render_context_render_device(context), "froxel_solve",
            &<active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_get_bind_group_layout(cache, &settings.solve_layout),
            &<active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_entries_sequential((
                params,
                view,
                lights,
                &shadows.directional_light_depth_texture_view,
                &settings.comparison,
                &volumes.history[1 - current],
                &settings.linear,
                &volumes.history[current],
                &volumes.solved,
            )),
        );
        let diagnostics = <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_context_diagnostic_recorder(context);
        let mut pass = <active_renderer::ActiveRenderer as ::renderer::Renderer>::command_encoder_begin_compute_pass(<active_renderer::ActiveRenderer as ::renderer::Renderer>::render_context_command_encoder(&mut *context), &ComputePassDescriptor {
                label: Some("froxel_solve"),
                timestamp_writes: None,
            });
        // A compute pass takes a span like a render pass does (`WriteTimestamp` is implemented for
        // both), and this is the lane's whole cost — without it the rung reads as free.
        let span = <active_renderer::ActiveRenderer as ::renderer::Renderer>::record_diagnostics_pass_span_compute_pass(&diagnostics, &mut pass, "froxel_solve");
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::compute_pass_set_pipeline(
            &mut pass, solve,
        );
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::compute_pass_set_bind_group(
            &mut pass,
            0,
            &bind,
            &[view_offset.offset, light_offset.offset],
        );
        // One thread per screen column of froxels; each walks every slice.
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::compute_pass_dispatch_workgroups(
            &mut pass,
            volumes.size.width.div_ceil(8),
            volumes.size.height.div_ceil(8),
            1,
        );
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::pass_span_guard_end_compute_pass(
            span, &mut pass,
        );
        Ok(())
    }
}

#[derive(Default)]
struct FroxelCompositeNode;

impl ViewNode for FroxelCompositeNode {
    type ViewQuery = (
        &'static ViewTarget,
        &'static ViewDepthTexture,
        &'static ViewUniformOffset,
        &'static FroxelView,
        &'static FroxelUniform,
        &'static FroxelVolumes,
        &'static ViewFroxelPipeline,
    );

    fn run<'w>(
        &self,
        _graph: &mut RenderGraphContext,
        context: &mut RenderContext<'w>,
        (target, depth, view_offset, froxel, uniform, volumes, pipeline_id): QueryItem<
            'w,
            '_,
            Self::ViewQuery,
        >,
        world: &'w World,
    ) -> Result<(), NodeRunError> {
        // The lamps are the only thing this pass draws. With none in range the volume's one
        // product is the lit share, which `volumetric_fog` has already read: nothing to composite.
        if froxel.lamps.x < 0.5 && froxel.flags.y < 0.5 {
            return Ok(());
        }
        let cache = world.resource::<PipelineCache>();
        let settings = world.resource::<FroxelPipeline>();
        let Some(composite) = <active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_get_render_pipeline(cache, pipeline_id.0) else {
            return Ok(());
        };
        if !<active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_usages_contains(
            &<active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_usage(
                &depth.texture,
            ),
            TextureUsages::TEXTURE_BINDING,
        ) {
            return Ok(());
        }
        let (Some(view), Some(params)) = (
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::dynamic_uniform_buffer_binding(&world.resource::<ViewUniforms>().uniforms),
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::uniform_buffer_binding(&uniform.0),
        ) else {
            return Ok(());
        };
        let multisampled =
            (<active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_sample_count(
                &depth.texture,
            ) > 1) as usize;
        let out = <active_renderer::ActiveRenderer as ::renderer::Renderer>::view_target_post_process_write(target);
        let bind = <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_device_create_bind_group(<active_renderer::ActiveRenderer as ::renderer::Renderer>::render_context_render_device(context), "froxel_composite",
            &<active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_get_bind_group_layout(cache, &settings.composite_layouts[multisampled]),
            &<active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_entries_sequential((
                params,
                out.source,
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::view_depth_texture_view(depth),
                &volumes.solved,
                &settings.linear,
                view,
            )),
        );
        let diagnostics = <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_context_diagnostic_recorder(context);
        let mut pass = <active_renderer::ActiveRenderer as ::renderer::Renderer>::command_encoder_begin_render_pass(<active_renderer::ActiveRenderer as ::renderer::Renderer>::render_context_command_encoder(&mut *context), &RenderPassDescriptor {
                label: Some("froxel_composite"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: out.destination,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Operations::default(),
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
        let span = <active_renderer::ActiveRenderer as ::renderer::Renderer>::record_diagnostics_pass_span_render_pass(&diagnostics, &mut pass, "froxel_composite");
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_pass_set_pipeline(
            &mut pass, composite,
        );
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_pass_set_bind_group(
            &mut pass,
            0,
            &bind,
            &[view_offset.offset],
        );
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_pass_draw(
            &mut pass,
            0..3,
            0..1,
        );
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::pass_span_guard_end_render_pass(
            span, &mut pass,
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The grid is a budget, not a divisor: every common resolution solves about the same number
    /// of froxels, which is what makes the cost and the volume's memory resolution-independent.
    #[test]
    fn the_froxel_count_barely_moves_across_resolutions() {
        let grid = FroxelGrid::default();
        for (w, h) in [
            (1280, 720),
            (1920, 1080),
            (2560, 1440),
            (3440, 1440),
            (3840, 2160),
            (1366, 768),
        ] {
            let counts = grid_for(UVec2::new(w, h), grid);
            let plane = counts.x * counts.y;
            assert_eq!(counts.z, SLICES);
            assert!(
                (XY_BUDGET / 2..=XY_BUDGET * 2).contains(&plane),
                "{w}x{h} solves {plane} froxels per slice, outside half-to-double {XY_BUDGET}"
            );
            // Both axes take the same step, so a froxel stays about as wide as it is tall.
            let aspect = (counts.x as f32 / counts.y as f32) / (w as f32 / h as f32);
            assert!(
                (aspect - 1.0).abs() < 0.05,
                "{w}x{h} froxels are not square"
            );
        }
        // A 1080p screen is the one this was tuned on: exactly one froxel per 12 pixels.
        assert_eq!(
            grid_for(UVec2::new(1920, 1080), grid),
            UVec3::new(160, 90, 64)
        );
    }

    /// The jitter has to cover the froxel without repeating inside the history's window, which is
    /// what turns one shadow sample per froxel into eight.
    #[test]
    fn the_jitter_sweeps_the_froxel_and_never_repeats_inside_its_period() {
        let mut seen = Vec::new();
        for frame in 0..JITTER_PERIOD {
            let j = jitter_for(frame);
            assert!(
                j.x > -0.5 && j.x < 0.5 && j.y > -0.5 && j.y < 0.5 && j.z > -0.5 && j.z < 0.5,
                "frame {frame} measures outside its own froxel: {j}"
            );
            for other in &seen {
                assert!(
                    j.distance(*other) > 0.05,
                    "frame {frame} measures where another frame of the period already did"
                );
            }
            seen.push(j);
        }
        assert_eq!(jitter_for(JITTER_PERIOD), jitter_for(0), "it is a cycle");
        // The sweep is centred enough that the mean is the froxel's own centre, not a corner.
        let mean: Vec3 = seen.iter().copied().sum::<Vec3>() / JITTER_PERIOD as f32;
        assert!(mean.length() < 0.1, "the sweep is biased: {mean}");
    }

    /// The lamp gain is the one number that makes this lane's halo land where the analytic one
    /// sits, and it is derived from the clear-night extinction rather than picked.
    #[test]
    fn the_lamp_gain_matches_the_analytic_halo_on_a_clear_night() {
        let clear = volumetric_fog::density(0.0, 0.0, false);
        assert_eq!(
            clear, 0.004,
            "the clear-night extinction this is calibrated on"
        );
        assert_eq!(lamp_gain(), 0.9 / clear);
        // A foggy night scatters more, so the same lamp is brighter — the medium's own behaviour,
        // not a second strength knob.
        assert!(volumetric_fog::density(0.0, 1.0, false) > clear * 2.0);
    }

    /// Fully lit air must leave the haze EXACTLY as it is drawn today: the daylight exterior is
    /// the one look this client is measured against, and this lane only ever darkens air that
    /// something is standing in front of.
    #[test]
    fn the_haze_terms_are_neutral_in_full_sun_and_inert_when_the_lane_is_off() {
        let live = haze_terms(true, shadow_floor(1.0));
        assert_eq!(live.w, 1.0);
        assert_eq!((live.x, live.y), (NEAR, FAR));
        assert!(live.z > 0.0 && live.z < 1.0, "a floor, not a switch");
        assert_eq!(haze_terms(false, shadow_floor(1.0)).w, 0.0);
        // `mix(floor, 1, lit)` at lit = 1 is exactly 1: no multiply, no drift.
        assert_eq!(live.z + (1.0 - live.z) * 1.0, 1.0);
        // The volume reaches as far as the haze integrates, or the haze would be modulated by air
        // nobody solved.
        assert_eq!(FAR, 150.0, "volumetric_fog::fog_path stops here too");
    }

    /// The dial's ends are the two promises its tooltip makes: 0 is the haze High draws and 1 is
    /// the shipped look, with 2 twice as deep and nothing past it.
    #[test]
    fn the_shadowed_air_dial_runs_from_untouched_to_twice_the_shipped_depth() {
        assert_eq!(shadow_floor(0.0), 1.0, "0 is High's own haze, exactly");
        assert_eq!(shadow_floor(1.0), SHADOW_FLOOR);
        assert!((shadow_floor(2.0) - (1.0 - 2.0 * (1.0 - SHADOW_FLOOR))).abs() < 1e-6);
        assert_eq!(shadow_floor(9.0), shadow_floor(2.0), "the clamp holds");
        assert!(shadow_floor(2.0) > 0.0, "a floor, never a black haze");
        let mut last = 1.1;
        for step in 0..=8 {
            let floor = shadow_floor(step as f32 * 0.25);
            assert!(floor < last, "the dial has to be monotone");
            last = floor;
        }
    }

    /// The two "one term alone" knobs are arranged CPU-side and both ask the shader for the same
    /// view; getting that wrong is what made the first lamps-only capture a flat white frame.
    #[test]
    fn the_isolating_debug_knobs_ask_for_the_in_scatter_view() {
        assert_eq!(
            (0..=4).map(shader_debug).collect::<Vec<_>>(),
            [0, 1, 2, 1, 1]
        );
    }

    /// The shader's bounds are mirrored in this file's dispatch and lamp table; a silent edit to
    /// either side would make the pass skip columns or read uninitialised lamps.
    #[test]
    fn the_shader_agrees_with_the_dispatch_and_the_lamp_table() {
        let src = include_str!("froxel.wgsl");
        assert!(src.contains("@workgroup_size(8, 8, 1)"));
        assert!(src.contains("const COLUMN_LAMPS: u32 = 8u;"));
        assert!(
            src.contains("array<vec4<f32>, 32>"),
            "the shader's lamp table must be MAX_FOG_LAMPS wide"
        );
        assert_eq!(MAX_FOG_LAMPS, 32);
    }
}
