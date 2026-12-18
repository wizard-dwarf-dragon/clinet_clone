//! MONKEY (ao): depth-only screen-space ambient occlusion (soft contact shadows).
//!
//! No depth or normal prepass exists, and the static world draws in its own node, so Bevy's
//! SSAO cannot see it. This lane reads the main-pass depth after the opaque pass instead:
//! half-resolution occlusion from depth-reconstructed positions and normals, a 4x4 depth-aware
//! blur, then a joint-bilateral upsample MULTIPLIED into the main colour attachment (the MSAA
//! attachment when multisampled, so the resolve and every later pass see it). It runs before
//! the water depth/colour copy and before transparents, so water, particles and UI are
//! untouched and refraction sees the darkened bed. Sky, distant pixels and
//! bright pixels (lit windows, flames, sunlit sand) are protected; fade 45-90 yd (Low) / 60-120 yd (High).
//!
//! cvar `ambientOcclusion`: 0 Off (pass not scheduled, image unchanged), 1 Low, 2 High, and
//! GFX (ssilvb) **3 Indirect Light** — the same three passes with the spiral swapped for a
//! visibility bitmask that carries indirect COLOUR on a second attachment, so the lane stops
//! only darkening and starts bouncing light. Tiers 1 and 2 are untouched, down to the pipeline
//! key, which is what keeps them byte-identical.
//!
//! `WOW_AO=0|1|2|3` overrides it for the session; `WOW_AO_DEBUG=1..6` writes a diagnostic view
//! (factor, protection, distance, raw occlusion, foliage, indirect colour);
//! `WOW_AO_GAIN/RADIUS/BIAS/STRENGTH` tune it, and `WOW_AO_GI`/`WOW_AO_THICKNESS` the tier-3
//! pair.
use crate::video::VideoConfig;
use benilla_world::view::WorldCamera;
use bevy::core_pipeline::core_3d::graph::Core3d;
use bevy::core_pipeline::core_3d::graph::Node3d;
use bevy::core_pipeline::FullscreenShader;
use bevy::render::camera::ExtractedCamera;
use bevy::render::extract_component::ExtractComponent;
use bevy::render::extract_component::ExtractComponentPlugin;
use bevy::render::render_graph::NodeRunError;
use bevy::render::render_graph::RenderGraphContext;
use bevy::render::render_graph::RenderLabel;
use bevy::render::render_graph::ViewNode;
use bevy::render::render_graph::ViewNodeRunner;
use bevy::render::render_resource::BindGroup;
use bevy::render::render_resource::BindGroupLayoutDescriptor;
use bevy::render::render_resource::BlendComponent;
use bevy::render::render_resource::BlendFactor;
use bevy::render::render_resource::BlendOperation;
use bevy::render::render_resource::BlendState;
use bevy::render::render_resource::CachedRenderPipelineId;
use bevy::render::render_resource::ColorTargetState;
use bevy::render::render_resource::ColorWrites;
use bevy::render::render_resource::CommandEncoder;
use bevy::render::render_resource::FragmentState;
use bevy::render::render_resource::LoadOp;
use bevy::render::render_resource::MultisampleState;
use bevy::render::render_resource::Operations;
use bevy::render::render_resource::PipelineCache;
use bevy::render::render_resource::RenderPassColorAttachment;
use bevy::render::render_resource::RenderPassDescriptor;
use bevy::render::render_resource::RenderPipeline;
use bevy::render::render_resource::RenderPipelineDescriptor;
use bevy::render::render_resource::ShaderStages;
use bevy::render::render_resource::ShaderType;
use bevy::render::render_resource::SpecializedRenderPipeline;
use bevy::render::render_resource::SpecializedRenderPipelines;
use bevy::render::render_resource::StoreOp;
use bevy::render::render_resource::TextureDimension;
use bevy::render::render_resource::TextureFormat;
use bevy::render::render_resource::TextureSampleType;
use bevy::render::render_resource::TextureUsages;
use bevy::render::render_resource::TextureView;
use bevy::render::render_resource::UniformBuffer;
use bevy::render::renderer::RenderContext;
use bevy::render::renderer::RenderDevice;
use bevy::render::renderer::RenderQueue;
use bevy::render::texture::CachedTexture;
use bevy::render::texture::TextureCache;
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

pub(crate) struct AmbientOcclusionPlugin;

#[derive(Resource)]
struct AoOverride(Option<u8>);

/// Per-tier constants, uploaded as one small uniform.
#[derive(Component, Clone, Copy, PartialEq, Debug, ExtractComponent, ShaderType)]
struct AoView {
    /// Radius (yd), darkening strength, sample count, cosine bias.
    params: Vec4,
    /// Distance fade start and end (yd), bright-pixel protection ramp (gamma max channel).
    fade: Vec4,
    /// x = debug view (0 off, 1 AO factor, 2 protection, 3 distance/50, 4 raw occlusion,
    /// 5 surface smoothness, MONKEY (followups), 6 indirect colour, GFX (ssilvb)),
    /// y = occlusion gain, z = indirect strength, w = assumed occluder thickness in yards.
    /// The last two were the uniform's two spare floats, so tier 3 cost no layout change.
    debug: Vec4,
}

/// Dev tuning knob `WOW_AO_<name>=<f32>`, read once per name; `None` keeps the tier value.
fn tuning(name: &'static str) -> Option<f32> {
    static KNOBS: std::sync::Mutex<Vec<(&'static str, Option<f32>)>> =
        std::sync::Mutex::new(Vec::new());
    let mut knobs = KNOBS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((_, v)) = knobs.iter().find(|(n, _)| *n == name) {
        return *v;
    }
    let v = std::env::var(format!("WOW_AO_{name}"))
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
        .filter(|v| v.is_finite() && *v >= 0.0);
    knobs.push((name, v));
    v
}

impl AoView {
    fn tier(tier: u8) -> Self {
        // GFX (ssilvb): tier 3 reaches further than High because a bounce travels further than a
        // contact shadow — a wall lights the floor several yards out, where the crease it casts
        // is over in one. The bitmask's own sample count is a pair of shader consts, so
        // `samples` is read only by the spiral.
        let (radius, strength, samples) = match tier {
            3 => (3.0, 0.7, 12.0),
            2 => (1.5, 0.7, 12.0),
            _ => (1.2, 0.65, 6.0),
        };
        // Outdoor contacts (house bases, trunks) sit 30-60 yd out; Low stops sooner.
        let fade = if tier >= 2 {
            (60.0, 120.0)
        } else {
            (45.0, 90.0)
        };
        let radius = tuning("RADIUS").unwrap_or(radius);
        let strength = tuning("STRENGTH").unwrap_or(strength).min(1.0);
        // The cosine a tap must clear above the receiver's plane before it occludes: 0.2 is about
        // 12°. Depth-reconstructed normals are per triangle, so at 0.05 (3°) the shallow valley
        // between two terrain triangles darkened a strip along every such edge, a diamond grid
        // of dark lines on open ground (Dun Morogh snow). Contacts (a wall on the floor, a foot
        // on the ground) are far steeper, and the shader rescales what clears the bias back to
        // 0..1, so they keep their full strength.
        let bias = tuning("BIAS").unwrap_or(0.2).min(0.95);
        let gain = tuning("GAIN").unwrap_or(6.0);
        // The indirect term's own gain, and the depth the bitmask assumes an occluder has. A
        // thickness of zero would make every surface an infinitely deep wall and shadow the whole
        // wedge behind it; a yard is about a doorframe, and it is what the lane was tuned at.
        let gi = tuning("GI").unwrap_or(1.0);
        let thickness = tuning("THICKNESS").unwrap_or(1.0);
        Self {
            params: Vec4::new(radius, strength, samples, bias),
            fade: Vec4::new(fade.0, fade.1, 0.7, 0.95),
            debug: Vec4::new(debug_mode() as f32, gain, gi, thickness),
        }
    }
}

/// GFX (ssilvb): tier 3, as a marker rather than a field on [`AoView`] — that type is the
/// uniform's own layout, and the render world needs this where it picks pipelines and textures,
/// not where it reads floats.
#[derive(Component, Clone, Copy, ExtractComponent)]
struct AoGi;

/// The tier at which the bitmask and its indirect colour replace the spiral.
pub(crate) const GI_TIER: u8 = 3;

/// `WOW_AO_DEBUG=1..5`: write a diagnostic term instead of darkening the scene.
fn debug_mode() -> u8 {
    static MODE: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| {
        std::env::var("WOW_AO_DEBUG")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0)
            .min(6)
    })
}

fn debug_view() -> bool {
    debug_mode() != 0
}

impl Plugin for AmbientOcclusionPlugin {
    fn build(&self, app: &mut App) {
        let value = std::env::var("WOW_AO")
            .ok()
            .and_then(|v| v.parse::<u8>().ok())
            .filter(|v| *v <= GI_TIER);
        app.insert_resource(AoOverride(value))
            .add_plugins(ExtractComponentPlugin::<AoView>::default())
            .add_plugins(ExtractComponentPlugin::<AoGi>::default())
            .add_systems(Last, update_ao);
        // Keep headless policy tests independent of the renderer.
        if !app.is_plugin_added::<AssetPlugin>() {
            return;
        }
        // MONKEY (integration): the crate's shader convention — embedded by `shaders::plugin`.
        let shader = app
            .world()
            .resource::<AssetServer>()
            .load("embedded://benilla_app/shaders/ssao.wgsl");
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::sub_app_add_render_graph_edges(<active_renderer::ActiveRenderer as ::renderer::Renderer>::sub_app_add_render_graph_node::<_, ViewNodeRunner<AoNode>>(&mut *render_app
            .insert_resource(AoShader(shader))
            .init_resource::<SpecializedRenderPipelines<AoPipeline>>()
            .add_systems(RenderStartup, init_pipeline)
            .add_systems(
                Render,
                (
                    prepare_pipelines.in_set(RenderSystems::Prepare),
                    prepare_textures.in_set(RenderSystems::PrepareResources),
                    // MONKEY (reviewfix-a): one uniform per view, rewritten, not allocated per frame.
                    prepare_ao_uniforms.in_set(RenderSystems::PrepareResources),
                ),
            ), Core3d, AoLabel)
            // After every solid path (static_gx precedes MainOpaquePass), before the water copy.
            , Core3d, (Node3d::MainOpaquePass, AoLabel));
    }
}

/// The world cameras this lane seats itself on. A `type` alias because the query names five
/// things and clippy counts that as one too many.
type AoCameras<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Camera,
        &'static mut Camera3d,
        Option<&'static AoView>,
        Has<AoGi>,
    ),
    With<WorldCamera>,
>;

fn update_ao(
    mut commands: Commands,
    video: Res<VideoConfig>,
    override_value: Res<AoOverride>,
    mut cameras: AoCameras,
) {
    let tier = override_value
        .0
        .unwrap_or(video.ambient_occlusion)
        .min(GI_TIER);
    for (entity, camera, mut camera3d, current, had_gi) in &mut cameras {
        if tier == 0 || !camera.is_active {
            if current.is_some() {
                commands.entity(entity).remove::<AoView>();
            }
            if had_gi {
                commands.entity(entity).remove::<AoGi>();
            }
            continue;
        }
        let binding =
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_usages_bits(
                &TextureUsages::TEXTURE_BINDING,
            );
        if camera3d.depth_texture_usages.0 & binding == 0 {
            camera3d.depth_texture_usages.0 |= binding;
        }
        let want = AoView::tier(tier);
        if current != Some(&want) {
            commands.entity(entity).insert(want);
        }
        match (tier >= GI_TIER, had_gi) {
            (true, false) => {
                commands.entity(entity).insert(AoGi);
            }
            (false, true) => {
                commands.entity(entity).remove::<AoGi>();
            }
            _ => {}
        }
    }
}

#[derive(Resource)]
struct AoShader(Handle<Shader>);

#[derive(Resource)]
struct AoPipeline {
    /// Indexed by `multisampled`. GFX (ssilvb): the AO stage's INPUTS are the same at every
    /// tier — depth, the scene colour, the two uniforms — so only its output count changes, and
    /// one layout still serves both.
    ao_layouts: [BindGroupLayoutDescriptor; 2],
    /// Indexed by `gi`, which adds the half-res indirect colour at binding 1.
    blur_layouts: [BindGroupLayoutDescriptor; 2],
    /// Indexed by `[gi][multisampled]`; `gi` adds the blurred indirect colour at binding 4.
    apply_layouts: [[BindGroupLayoutDescriptor; 2]; 2],
    shader: Handle<Shader>,
    fullscreen: FullscreenShader,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Stage {
    Ao,
    Blur,
    Apply,
}

const AO_FORMAT: TextureFormat = TextureFormat::Rgba16Float;

fn init_pipeline(mut commands: Commands, shader: Res<AoShader>, fullscreen: Res<FullscreenShader>) {
    let plain = || {
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_2d(
            TextureSampleType::Float { filterable: false },
        )
    };
    let depth_entry = |multisampled: bool| {
        if multisampled {
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_depth_2d_multisampled(
            )
        } else {
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_depth_2d()
        }
    };
    let with_depth = |label: &'static str, multisampled: bool| {
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_layout_descriptor_new(
            label,
            &<active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_layout_entries_sequential(
                ShaderStages::FRAGMENT,
                (
                    depth_entry(multisampled),
                    plain(),
                    <active_renderer::ActiveRenderer as ::renderer::Renderer>::uniform_buffer::<ViewUniform>(true),
                    <active_renderer::ActiveRenderer as ::renderer::Renderer>::uniform_buffer::<AoView>(false),
                ),
            ),
        )
    };
    let blur_layout = <active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_layout_descriptor_new(
        "ssao_blur_layout",
        &<active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_layout_entries_with_indices(
            ShaderStages::FRAGMENT,
            ((0, plain()), (3, <active_renderer::ActiveRenderer as ::renderer::Renderer>::uniform_buffer::<AoView>(false))),
        ),
    );
    // GFX (ssilvb): the two GI layouts. The indirect colour rides binding 1 in the blur (where
    // the uniform already sat at 3, leaving the slot free) and binding 4 in the apply.
    let blur_gi_layout = <active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_layout_descriptor_new(
        "ssao_blur_gi_layout",
        &<active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_layout_entries_with_indices(
            ShaderStages::FRAGMENT,
            (
                (0, plain()),
                (1, plain()),
                (3, <active_renderer::ActiveRenderer as ::renderer::Renderer>::uniform_buffer::<AoView>(false)),
            ),
        ),
    );
    let apply_gi = |multisampled: bool| {
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_layout_descriptor_new(
            "ssao_apply_gi_layout",
            &<active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_layout_entries_sequential(
                ShaderStages::FRAGMENT,
                (
                    depth_entry(multisampled),
                    plain(),
                    <active_renderer::ActiveRenderer as ::renderer::Renderer>::uniform_buffer::<ViewUniform>(true),
                    <active_renderer::ActiveRenderer as ::renderer::Renderer>::uniform_buffer::<AoView>(false),
                    plain(),
                ),
            ),
        )
    };
    commands.insert_resource(AoPipeline {
        ao_layouts: [false, true].map(|ms| with_depth("ssao_layout", ms)),
        blur_layouts: [blur_layout, blur_gi_layout],
        apply_layouts: [
            [false, true].map(|ms| with_depth("ssao_apply_layout", ms)),
            [false, true].map(apply_gi),
        ],
        shader: shader.0.clone(),
        fullscreen: fullscreen.clone(),
    });
}

impl SpecializedRenderPipeline for AoPipeline {
    /// Stage, target format, main-pass sample count, debug view, GFX (ssilvb) indirect light.
    type Key = (Stage, TextureFormat, u32, bool, bool);
    fn specialize(
        &self,
        (stage, format, samples, debug, gi): Self::Key,
    ) -> RenderPipelineDescriptor {
        let multisampled = samples > 1;
        let mut defs: Vec<ShaderDefVal> = vec![match stage {
            Stage::Ao => "STAGE_AO",
            Stage::Blur => "STAGE_BLUR",
            Stage::Apply => "STAGE_APPLY",
        }
        .into()];
        if multisampled && stage != Stage::Blur {
            defs.push("MULTISAMPLED".into());
        }
        if gi {
            defs.push("GI".into());
        }
        let (label, entry, layout) = match (stage, gi) {
            (Stage::Ao, _) => (
                if gi { "ssao_gi" } else { "ssao" },
                "ao_main",
                self.ao_layouts[multisampled as usize].clone(),
            ),
            (Stage::Blur, _) => (
                if gi { "ssao_gi_blur" } else { "ssao_blur" },
                "blur_main",
                self.blur_layouts[gi as usize].clone(),
            ),
            (Stage::Apply, _) => (
                if gi { "ssao_gi_apply" } else { "ssao_apply" },
                "apply_main",
                self.apply_layouts[gi as usize][multisampled as usize].clone(),
            ),
        };
        // The apply stage multiplies into the scene (dst * src) and leaves alpha alone — or, with
        // indirect light, ADDS the bounce and multiplies by the visibility the same source alpha
        // carries: `src.rgb + dst * src.a`. That one blend state is why the colour half needed no
        // extra pass, no copy of the scene and no dual-source blending.
        let blend = (stage == Stage::Apply && !debug).then_some(BlendState {
            color: BlendComponent {
                src_factor: if gi {
                    BlendFactor::One
                } else {
                    BlendFactor::Dst
                },
                dst_factor: if gi {
                    BlendFactor::SrcAlpha
                } else {
                    BlendFactor::Zero
                },
                operation: BlendOperation::Add,
            },
            alpha: BlendComponent {
                src_factor: BlendFactor::Zero,
                dst_factor: BlendFactor::One,
                operation: BlendOperation::Add,
            },
        });
        // GFX (ssilvb): the half-res stages gain a second attachment for the indirect colour.
        let half_target = Some(ColorTargetState {
            format: AO_FORMAT,
            blend: None,
            write_mask: ColorWrites::ALL,
        });
        let targets = match (stage, gi) {
            (Stage::Apply, _) => vec![Some(ColorTargetState {
                format,
                blend,
                write_mask: ColorWrites::ALL,
            })],
            (_, true) => vec![half_target.clone(), half_target],
            (_, false) => vec![half_target],
        };
        RenderPipelineDescriptor {
            label: Some(label.into()),
            layout: vec![layout],
            vertex: <active_renderer::ActiveRenderer as ::renderer::Renderer>::fullscreen_shader_to_vertex_state(&self.fullscreen),
            fragment: Some(FragmentState {
                shader: self.shader.clone(),
                shader_defs: defs,
                entry_point: Some(entry.into()),
                targets,
            }),
            multisample: MultisampleState {
                count: if stage == Stage::Apply { samples } else { 1 },
                ..default()
            },
            ..default()
        }
    }
}

#[derive(Component)]
struct ViewAoPipelines([CachedRenderPipelineId; 3]);

fn prepare_pipelines(
    mut commands: Commands,
    cache: Res<PipelineCache>,
    pipeline: Res<AoPipeline>,
    mut specialized: ResMut<SpecializedRenderPipelines<AoPipeline>>,
    views: Query<(Entity, &ViewTarget, &Msaa, Has<AoGi>), With<AoView>>,
    all_views: Query<(&ViewTarget, &Msaa), With<Camera3d>>,
) {
    let debug = debug_view();
    // MONKEY (integration): warm every reachable key on every 3-D view, feature on or off, so the
    // compile happens under the entry cover and never live when the player turns the row on.
    // (Named in `pipe_warm/menagerie.rs`'s custom-lane census.) GFX (ssilvb): the `gi` half of
    // the key doubles the set, and it has to — switching Ambient Occlusion to Indirect Light in
    // the Options window is exactly the live compile this loop exists to prevent.
    for (target, msaa) in &all_views {
        for stage in [Stage::Ao, Stage::Blur, Stage::Apply] {
            for gi in [false, true] {
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::specialized_render_pipelines_specialize(&mut *specialized, &cache,
                    &pipeline,
                    (
                        stage,
                        <active_renderer::ActiveRenderer as ::renderer::Renderer>::view_target_main_texture_format(target),
                        <active_renderer::ActiveRenderer as ::renderer::Renderer>::msaa_samples(msaa),
                        debug,
                        gi,
                    ),
                );
            }
        }
    }
    for (entity, target, msaa, gi) in &views {
        let format = <active_renderer::ActiveRenderer as ::renderer::Renderer>::view_target_main_texture_format(target);
        let samples = <active_renderer::ActiveRenderer as ::renderer::Renderer>::msaa_samples(msaa);
        let ids = [Stage::Ao, Stage::Blur, Stage::Apply].map(|stage| {
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::specialized_render_pipelines_specialize(&mut *specialized, &cache, &pipeline, (stage, format, samples, debug, gi))
        });
        commands.entity(entity).insert(ViewAoPipelines(ids));
    }
}

#[derive(Component)]
struct AoTextures {
    raw: CachedTexture,
    blurred: CachedTexture,
    /// GFX (ssilvb): the indirect colour's own pair, allocated only at tier 3 — half of a
    /// half-res `Rgba16Float` frame each, which at 1600x900 is 2.9 MB a side.
    bounce: Option<[CachedTexture; 2]>,
}

fn prepare_textures(
    mut commands: Commands,
    mut cache: ResMut<TextureCache>,
    device: Res<RenderDevice>,
    views: Query<(Entity, &ExtractedCamera, Has<AoGi>), With<AoView>>,
) {
    for (entity, camera, gi) in &views {
        // The depth texture is sized to the physical target.
        let Some(size) = camera.physical_target_size else {
            continue;
        };
        let half = UVec2::new(size.x.div_ceil(2), size.y.div_ceil(2)).max(UVec2::ONE);
        let mut texture = |label: &'static str| {
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_cache_get(
                &mut cache,
                &device,
                TextureDescriptor {
                    label: Some(label),
                    size:
                        <active_renderer::ActiveRenderer as ::renderer::Renderer>::u_vec2_to_extents(
                            half,
                        ),
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: TextureDimension::D2,
                    format: AO_FORMAT,
                    usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
            )
        };
        let raw = texture("ssao_raw");
        let blurred = texture("ssao_blurred");
        let bounce = gi.then(|| [texture("ssao_gi_raw"), texture("ssao_gi_blurred")]);
        commands.entity(entity).insert(AoTextures {
            raw,
            blurred,
            bounce,
        });
    }
}

#[derive(Debug, Hash, PartialEq, Eq, Clone, RenderLabel)]
struct AoLabel;

/// MONKEY (reviewfix-a): the view's AO uniform, created once and rewritten in prepare.
#[derive(Component)]
struct AoUniform(UniformBuffer<AoView>);

fn prepare_ao_uniforms(
    mut commands: Commands,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut views: Query<(Entity, &AoView, Option<&mut AoUniform>)>,
) {
    for (entity, settings, uniform) in &mut views {
        match uniform {
            Some(mut uniform) => {
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::uniform_buffer_set(
                    &mut uniform.0,
                    *settings,
                );
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::uniform_buffer_write_buffer(&mut uniform.0, &device, &queue);
            }
            None => {
                let mut uniform =
                    <active_renderer::ActiveRenderer as ::renderer::Renderer>::uniform_buffer_from(
                        *settings,
                    );
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::uniform_buffer_write_buffer(&mut uniform, &device, &queue);
                commands.entity(entity).insert(AoUniform(uniform));
            }
        }
    }
}

#[derive(Default)]
struct AoNode;

impl ViewNode for AoNode {
    type ViewQuery = (
        &'static ViewTarget,
        &'static ViewDepthTexture,
        &'static ViewUniformOffset,
        &'static AoUniform,
        &'static ViewAoPipelines,
        &'static AoTextures,
    );
    fn run<'w>(
        &self,
        _graph: &mut RenderGraphContext,
        context: &mut RenderContext<'w>,
        (target, depth, view_offset, settings, ids, textures): QueryItem<'w, '_, Self::ViewQuery>,
        world: &'w World,
    ) -> Result<(), NodeRunError> {
        // GFX (ssilvb): the tier is read off the textures rather than the marker, so the pass and
        // the allocation can never disagree — a frame where one says GI and the other does not
        // would bind a layout against the wrong attachment count.
        let gi = textures.bounce.is_some();
        let cache = world.resource::<PipelineCache>();
        let (Some(ao), Some(blur), Some(apply)) = (
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_get_render_pipeline(cache, ids.0[0]),
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_get_render_pipeline(cache, ids.0[1]),
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_get_render_pipeline(cache, ids.0[2]),
        ) else {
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
        let Some(view) = <active_renderer::ActiveRenderer as ::renderer::Renderer>::dynamic_uniform_buffer_binding(&world.resource::<ViewUniforms>().uniforms) else {
            return Ok(());
        };
        let layouts = world.resource::<AoPipeline>();
        let ms = (<active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_sample_count(
            &depth.texture,
        ) > 1) as usize;
        let device = <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_context_render_device(context).clone();
        let params =
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::uniform_buffer_binding(
                &settings.0,
            )
            .unwrap();

        // `main_texture_view` is the single-sample texture the opaque pass resolved into. At tier
        // 3 it is read twice over: once for the bright-pixel mask, and once per newly-occluded
        // tap as the radiance that tap bounces.
        let ao_bind = <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_device_create_bind_group(&device, "ssao",
            &<active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_get_bind_group_layout(cache, &layouts.ao_layouts[ms]),
            &<active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_entries_sequential((
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::view_depth_texture_view(depth),
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::view_target_main_texture_view(target),
                view.clone(),
                params.clone(),
            )),
        );
        let blur_bind = match &textures.bounce {
            Some([raw_bounce, _]) => <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_device_create_bind_group(&device, "ssao_gi_blur",
                &<active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_get_bind_group_layout(cache, &layouts.blur_layouts[1]),
                &<active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_entries_with_indices((
                    (0, &textures.raw.default_view),
                    (1, &raw_bounce.default_view),
                    (3, params.clone()),
                )),
            ),
            None => <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_device_create_bind_group(&device, "ssao_blur",
                &<active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_get_bind_group_layout(cache, &layouts.blur_layouts[0]),
                &<active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_entries_with_indices((
                    (0, &textures.raw.default_view),
                    (3, params.clone()),
                )),
            ),
        };
        let apply_bind = match &textures.bounce {
            Some([_, blurred_bounce]) => <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_device_create_bind_group(&device, "ssao_gi_apply",
                &<active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_get_bind_group_layout(cache, &layouts.apply_layouts[1][ms]),
                &<active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_entries_sequential((
                    <active_renderer::ActiveRenderer as ::renderer::Renderer>::view_depth_texture_view(depth),
                    &textures.blurred.default_view,
                    view,
                    params,
                    &blurred_bounce.default_view,
                )),
            ),
            None => <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_device_create_bind_group(&device, "ssao_apply",
                &<active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_get_bind_group_layout(cache, &layouts.apply_layouts[0][ms]),
                &<active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_entries_sequential((
                    <active_renderer::ActiveRenderer as ::renderer::Renderer>::view_depth_texture_view(depth),
                    &textures.blurred.default_view,
                    view,
                    params,
                )),
            ),
        };
        let diagnostics = <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_context_diagnostic_recorder(context);
        let half_pass = |encoder: &mut CommandEncoder,
                         label: &'static str,
                         outs: &[&TextureView],
                         pipeline: &RenderPipeline,
                         bind: &BindGroup,
                         offsets: &[u32]| {
            // One attachment at tiers 1-2, two at tier 3 (the packed quartet and the bounce).
            let attachments: Vec<_> = outs
                .iter()
                .map(|out| {
                    Some(RenderPassColorAttachment {
                        view: out,
                        depth_slice: None,
                        resolve_target: None,
                        ops: Operations {
                            load: LoadOp::Clear(Default::default()),
                            store: StoreOp::Store,
                        },
                    })
                })
                .collect();
            let mut pass = <active_renderer::ActiveRenderer as ::renderer::Renderer>::command_encoder_begin_render_pass(&mut *encoder, &RenderPassDescriptor {
                label: Some(label),
                color_attachments: &attachments,
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            let span = <active_renderer::ActiveRenderer as ::renderer::Renderer>::record_diagnostics_pass_span_render_pass(&diagnostics, &mut pass, label);
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_pass_set_pipeline(
                &mut pass, pipeline,
            );
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_pass_set_bind_group(
                &mut pass, 0, bind, offsets,
            );
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_pass_draw(
                &mut pass,
                0..3,
                0..1,
            );
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::pass_span_guard_end_render_pass(span, &mut pass);
        };
        let encoder = <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_context_command_encoder(&mut *context);
        let (ao_outs, blur_outs): (Vec<&TextureView>, Vec<&TextureView>) = match &textures.bounce {
            Some([raw_bounce, blurred_bounce]) => (
                vec![&textures.raw.default_view, &raw_bounce.default_view],
                vec![&textures.blurred.default_view, &blurred_bounce.default_view],
            ),
            None => (
                vec![&textures.raw.default_view],
                vec![&textures.blurred.default_view],
            ),
        };
        half_pass(
            encoder,
            if gi { "ssao_gi" } else { "ssao" },
            &ao_outs,
            ao,
            &ao_bind,
            &[view_offset.offset],
        );
        half_pass(
            encoder,
            if gi { "ssao_gi_blur" } else { "ssao_blur" },
            &blur_outs,
            blur,
            &blur_bind,
            &[],
        );
        // The main attachment (MSAA + resolve when multisampled), so later passes load it darkened.
        let apply_label = if gi { "ssao_gi_apply" } else { "ssao_apply" };
        let mut pass = <active_renderer::ActiveRenderer as ::renderer::Renderer>::command_encoder_begin_render_pass(&mut *encoder, &RenderPassDescriptor {
            label: Some(apply_label),
            color_attachments: &[Some(<active_renderer::ActiveRenderer as ::renderer::Renderer>::view_target_get_color_attachment(target))],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        let span = <active_renderer::ActiveRenderer as ::renderer::Renderer>::record_diagnostics_pass_span_render_pass(&diagnostics, &mut pass, apply_label);
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_pass_set_pipeline(
            &mut pass, apply,
        );
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_pass_set_bind_group(
            &mut pass,
            0,
            &apply_bind,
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

    #[test]
    fn tiers_follow_the_cvar_override_and_camera_state() {
        let mut app = App::new();
        app.init_resource::<VideoConfig>()
            .insert_resource(AoOverride(None))
            .add_systems(Update, update_ao);
        let camera = app
            .world_mut()
            .spawn((WorldCamera, Camera::default(), Camera3d::default()))
            .id();
        let preview = app
            .world_mut()
            .spawn((Camera::default(), Camera3d::default()))
            .id();
        // The registered default is Off: no pass, image unchanged.
        app.update();
        assert!(app.world().get::<AoView>(camera).is_none());
        app.world_mut()
            .resource_mut::<VideoConfig>()
            .ambient_occlusion = 1;
        app.update();
        let low = *app.world().get::<AoView>(camera).unwrap();
        assert_eq!(low.params.z, 6.0);
        assert!(app.world().get::<AoView>(preview).is_none());
        let usage = app
            .world()
            .get::<Camera3d>(camera)
            .unwrap()
            .depth_texture_usages
            .0;
        assert!(
            usage
                & <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_usages_bits(
                    &TextureUsages::TEXTURE_BINDING
                )
                != 0
        );
        app.world_mut()
            .resource_mut::<VideoConfig>()
            .ambient_occlusion = 2;
        app.update();
        let high = *app.world().get::<AoView>(camera).unwrap();
        assert_eq!(high.params.z, 12.0);
        assert!(high.params.x > low.params.x);
        app.world_mut().get_mut::<Camera>(camera).unwrap().is_active = false;
        app.update();
        assert!(app.world().get::<AoView>(camera).is_none());
        app.world_mut().get_mut::<Camera>(camera).unwrap().is_active = true;
        app.world_mut().resource_mut::<AoOverride>().0 = Some(0);
        app.update();
        assert!(app.world().get::<AoView>(camera).is_none());
    }

    #[test]
    fn tiers_keep_the_fade_and_protection_ramps_ordered() {
        for tier in [1, 2] {
            let v = AoView::tier(tier);
            assert!(v.fade.x < v.fade.y, "distance fade runs outward");
            assert!(v.fade.z < v.fade.w, "protection ramps up with brightness");
            assert!(v.params.y > 0.0 && v.params.y < 1.0, "never a black halo");
            // A cosine bias of 12°: terrain triangle creases stay clean (no edge grid).
            assert!(
                v.params.w >= 0.15 && v.params.w < 1.0,
                "bias {}",
                v.params.w
            );
        }
    }
}
