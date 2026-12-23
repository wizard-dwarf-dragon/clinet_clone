//! **The sky floor's cube**: the sky the stylised water reflects where no tier has a better
//! answer, as a 64² cube with a prefiltered mip chain (`shaders/sky_lut.wgsl`), bound to every
//! liquid material at 119 and read by `liquid.wgsl`'s `sky_floor` along the flat reflected ray,
//! blurred only by the roughness the surface no longer resolves and by no more than half the ray's
//! elevation.
//!
//! Mip 0 is the dome along each texel's direction by the sky pass's own law (the dome rows of the
//! reflection block, its single writer's), with the drawn cloud layer over it as the sky pass
//! blends it ([`SkyCloudLayer`]), decoded to linear light and unlit: the sky in the water is the sky
//! above it. Each mip below widens the one above by a Gaussian, so mip k holds the sky blurred to
//! `SKY_LUT_TEXEL0·2^k` radians.
//!
//! Rebuilt by [`super::water_compute`]'s pass on every frame the stylised water is on screen,
//! before the occlusion: the dome and the clouds change with the clock and the weather, and the
//! whole chain costs a few thousand texels.

use bevy::asset::RenderAssetUsages;
use bevy::image::Image;
use bevy::prelude::*;
use bevy::render::extract_resource::ExtractResource;
use bevy::render::extract_resource::ExtractResourcePlugin;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::AddressMode;
use bevy::render::render_resource::BindGroup;
use bevy::render::render_resource::BindGroupLayoutDescriptor;
use bevy::render::render_resource::BufferId;
use bevy::render::render_resource::CachedComputePipelineId;
use bevy::render::render_resource::ComputePass;
use bevy::render::render_resource::ComputePipelineDescriptor;
use bevy::render::render_resource::Extent3d;
use bevy::render::render_resource::FilterMode;
use bevy::render::render_resource::PipelineCache;
use bevy::render::render_resource::Sampler;
use bevy::render::render_resource::SamplerBindingType;
use bevy::render::render_resource::SamplerDescriptor;
use bevy::render::render_resource::ShaderStages;
use bevy::render::render_resource::StorageTextureAccess;
use bevy::render::render_resource::TextureDimension;
use bevy::render::render_resource::TextureFormat;
use bevy::render::render_resource::TextureId;
use bevy::render::render_resource::TextureSampleType;
use bevy::render::render_resource::TextureUsages;
use bevy::render::render_resource::TextureView;
use bevy::render::render_resource::TextureViewDescriptor;
use bevy::render::render_resource::TextureViewDimension;
use bevy::render::render_resource::TextureViewId;
use bevy::render::render_resource::UniformBuffer;
use bevy::render::renderer::RenderDevice;
use bevy::render::renderer::RenderQueue;
use bevy::render::texture::GpuImage;
use bevy::render::Render;
use bevy::render::RenderApp;
use bevy::render::RenderSystems;
use bevy::shader::ShaderDefVal;

use benilla_world::clouds::SkyCloudLayer;
use benilla_world::liquid::DOME_LANES;

use super::reflect::WaterReflectBuffer;
use super::water_compute::ComputeFrame;

/// The cube's face size at mip 0, texels.
const LUT_SIZE: u32 = 64;
/// Its mips: 64² down to 2².
const LUT_MIPS: u32 = 6;

/// The sky floor's cube, made once at startup; extracted.
#[derive(Resource, Clone, ExtractResource)]
pub(crate) struct SkyLut {
    pub(crate) image: Handle<Image>,
}

/// The cube: `Rgba16Float` linear light, 64² by six faces with six mips, written by the compute
/// pass and sampled as a cube. Created without data, which wgpu zero-initialises: black until the
/// first rebuild.
fn lut_image() -> Image {
    let mut image = renderer_feeder::RendererFeeder::image_new_uninit(
        Extent3d {
            width: LUT_SIZE,
            height: LUT_SIZE,
            depth_or_array_layers: 6,
        },
        TextureDimension::D2,
        TextureFormat::Rgba16Float,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.texture_descriptor.mip_level_count = LUT_MIPS;
    image.texture_descriptor.usage =
        TextureUsages::TEXTURE_BINDING | TextureUsages::STORAGE_BINDING;
    image.texture_view_descriptor = Some(TextureViewDescriptor {
        label: Some("sky_lut_cube"),
        dimension: Some(TextureViewDimension::Cube),
        ..default()
    });
    image
}

/// The pipelines: the base mip from the dome and the clouds, and each mip from the one above.
#[derive(Resource)]
struct LutPipelines {
    base_layout: BindGroupLayoutDescriptor,
    prefilter_layout: BindGroupLayoutDescriptor,
    base: CachedComputePipelineId,
    prefilter: CachedComputePipelineId,
    /// Linear and clamped, for the cloud tile as the cloud dome samples it and for the mips.
    sampler: Sampler,
}

fn init_lut_pipelines(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
) {
    let base_layout = <active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_layout_descriptor_new(
        "sky_lut_base_layout",
        &<active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_layout_entries_with_indices(
            ShaderStages::COMPUTE,
            (
                (0, <active_renderer::ActiveRenderer as ::renderer::Renderer>::storage_buffer_read_only_sized(false, None)),
                (1, <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_2d(TextureSampleType::Float { filterable: true })),
                (2, <active_renderer::ActiveRenderer as ::renderer::Renderer>::sampler(SamplerBindingType::Filtering)),
                (
                    3,
                    <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_storage_2d_array(
                        TextureFormat::Rgba16Float,
                        StorageTextureAccess::WriteOnly,
                    ),
                ),
                (6, <active_renderer::ActiveRenderer as ::renderer::Renderer>::uniform_buffer::<Vec4>(false)),
            ),
        ),
    );
    let prefilter_layout = <active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_layout_descriptor_new(
        "sky_lut_prefilter_layout",
        &<active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_layout_entries_with_indices(
            ShaderStages::COMPUTE,
            (
                (
                    3,
                    <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_storage_2d_array(
                        TextureFormat::Rgba16Float,
                        StorageTextureAccess::WriteOnly,
                    ),
                ),
                (
                    4,
                    <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_cube(TextureSampleType::Float { filterable: true }),
                ),
                (5, <active_renderer::ActiveRenderer as ::renderer::Renderer>::sampler(SamplerBindingType::Filtering)),
            ),
        ),
    );
    let shader = asset_server.load("embedded://benilla_water/shaders/sky_lut.wgsl");
    let defs = vec![ShaderDefVal::UInt(
        "DOME_ROW".into(),
        (DOME_LANES.start / 4) as u32,
    )];
    let pipeline = |layout: &BindGroupLayoutDescriptor, entry: &'static str| {
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_queue_compute_pipeline(&cache, ComputePipelineDescriptor {
            label: Some(format!("sky_{entry}").into()),
            layout: vec![layout.clone()],
            shader: shader.clone(),
            shader_defs: defs.clone(),
            entry_point: Some(entry.into()),
            ..default()
        })
    };
    let base = pipeline(&base_layout, "lut_base");
    let prefilter = pipeline(&prefilter_layout, "lut_prefilter");
    let sampler =
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_device_create_sampler(
            &device,
            &SamplerDescriptor {
                label: Some("sky_lut_sampler"),
                address_mode_u: AddressMode::ClampToEdge,
                address_mode_v: AddressMode::ClampToEdge,
                address_mode_w: AddressMode::ClampToEdge,
                mag_filter: FilterMode::Linear,
                min_filter: FilterMode::Linear,
                ..default()
            },
        );
    commands.insert_resource(LutPipelines {
        base_layout,
        prefilter_layout,
        base,
        prefilter,
        sampler,
    });
}

/// Render world: the cube's per-mip views and the bind groups that read and write them, built for
/// the textures and buffers they bind and kept until one changes.
#[derive(Resource, Default)]
struct LutBindings {
    /// The cube texture the views and the prefilter groups were made for.
    texture: Option<TextureId>,
    /// Per mip, its six faces as a storage array.
    storage: Vec<TextureView>,
    /// Per mip k ≥ 1, the group reading mip k − 1 as a cube and writing mip k.
    prefilter: Vec<BindGroup>,
    /// What the base group binds: the block, the cloud tile's view and the parameters.
    base_key: Option<(BufferId, TextureViewId, TextureViewId, BufferId)>,
    base: Option<BindGroup>,
    /// `x` the cloud layer drawn (1) or hidden (0).
    params: UniformBuffer<Vec4>,
    /// The chain runs this frame: the look armed, water on screen, every group built.
    ready: bool,
}

/// Render world, after the compute pass's gate ([`ComputeFrame::lut`]): write the cloud switch and
/// (re)build the views and groups only where a texture or buffer they bind changed.
#[allow(clippy::too_many_arguments)]
fn prepare_sky_lut(
    frame: Res<ComputeFrame>,
    lut: Option<Res<SkyLut>>,
    clouds: Option<Res<SkyCloudLayer>>,
    lanes: Option<Res<WaterReflectBuffer>>,
    pipes: Option<Res<LutPipelines>>,
    cache: Res<PipelineCache>,
    images: Res<RenderAssets<GpuImage>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut b: ResMut<LutBindings>,
) {
    b.ready = false;
    let (true, Some(lut), Some(clouds), Some(lanes), Some(pipes)) =
        (frame.lut, lut, clouds, lanes, pipes)
    else {
        return;
    };
    let (Some(cube), Some(cloud)) = (
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_assets_get(
            &images, &lut.image,
        ),
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_assets_get(
            &images,
            &clouds.image,
        ),
    ) else {
        return;
    };
    if b.texture
        != Some(
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_id(&cube.texture),
        )
    {
        b.storage = (0..LUT_MIPS)
            .map(|mip| {
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_create_view_texture(&cube.texture, &TextureViewDescriptor {
                    label: Some("sky_lut_mip"),
                    dimension: Some(TextureViewDimension::D2Array),
                    base_mip_level: mip,
                    mip_level_count: Some(1),
                    base_array_layer: 0,
                    array_layer_count: Some(6),
                    ..default()
                })
            })
            .collect();
        let layout = <active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_get_bind_group_layout(&cache, &pipes.prefilter_layout);
        b.prefilter = (1..LUT_MIPS)
            .map(|mip| {
                let above = <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_create_view_texture(&cube.texture, &TextureViewDescriptor {
                    label: Some("sky_lut_above"),
                    dimension: Some(TextureViewDimension::Cube),
                    base_mip_level: mip - 1,
                    mip_level_count: Some(1),
                    base_array_layer: 0,
                    array_layer_count: Some(6),
                    ..default()
                });
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_device_create_bind_group(&device, "sky_lut_prefilter_bind",
                    &layout,
                    &<active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_entries_with_indices((
                        (3, &b.storage[mip as usize]),
                        (4, &above),
                        (5, &pipes.sampler),
                    )),
                )
            })
            .collect();
        debug!("sky_lut: {} mip views and the prefilter groups", LUT_MIPS);
        b.texture = Some(
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_id(&cube.texture),
        );
        b.base_key = None;
    }
    let visible = Vec4::new(f32::from(u8::from(clouds.visible)), 0.0, 0.0, 0.0);
    if <active_renderer::ActiveRenderer as ::renderer::Renderer>::uniform_buffer_get(&b.params)
        != &visible
        || <active_renderer::ActiveRenderer as ::renderer::Renderer>::uniform_buffer_buffer(
            &b.params,
        )
        .is_none()
    {
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::uniform_buffer_set(
            &mut b.params,
            visible,
        );
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::uniform_buffer_write_buffer(
            &mut b.params,
            &device,
            &queue,
        );
    }
    let (Some(params), Some(params_binding)) = (
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::uniform_buffer_buffer(&b.params),
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::uniform_buffer_binding(
            &b.params,
        ),
    ) else {
        return;
    };
    let key = (
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::buffer_id(&lanes.0),
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_view_id(
            &cloud.texture_view,
        ),
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_view_id(&b.storage[0]),
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::buffer_id(params),
    );
    if b.base_key != Some(key) {
        b.base = Some(<active_renderer::ActiveRenderer as ::renderer::Renderer>::render_device_create_bind_group(&device, "sky_lut_base_bind",
            &<active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_get_bind_group_layout(&cache, &pipes.base_layout),
            &<active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_entries_with_indices((
                (0, <active_renderer::ActiveRenderer as ::renderer::Renderer>::buffer_as_entire_binding(&lanes.0)),
                (1, &cloud.texture_view),
                (2, &pipes.sampler),
                (3, &b.storage[0]),
                (6, params_binding),
            )),
        ));
        debug!("sky_lut: the base bind group for {key:?}");
        b.base_key = Some(key);
    }
    b.ready = true;
}

/// Record the chain into the water's compute pass: mip 0, then each mip from the one above.
pub(crate) fn dispatch_lut(pass: &mut ComputePass, world: &World) -> bool {
    let (Some(pipes), Some(cache), Some(b)) = (
        world.get_resource::<LutPipelines>(),
        world.get_resource::<PipelineCache>(),
        world.get_resource::<LutBindings>(),
    ) else {
        return false;
    };
    let (true, Some(base), Some(base_pipeline), Some(prefilter_pipeline)) = (
        b.ready,
        b.base.as_ref(),
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_get_compute_pipeline(cache, pipes.base),
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_get_compute_pipeline(cache, pipes.prefilter),
    ) else {
        return false;
    };
    <active_renderer::ActiveRenderer as ::renderer::Renderer>::compute_pass_set_pipeline(
        &mut *pass,
        base_pipeline,
    );
    <active_renderer::ActiveRenderer as ::renderer::Renderer>::compute_pass_set_bind_group(
        &mut *pass,
        0,
        base,
        &[],
    );
    <active_renderer::ActiveRenderer as ::renderer::Renderer>::compute_pass_dispatch_workgroups(
        &mut *pass,
        LUT_SIZE.div_ceil(8),
        LUT_SIZE.div_ceil(8),
        6,
    );
    <active_renderer::ActiveRenderer as ::renderer::Renderer>::compute_pass_set_pipeline(
        &mut *pass,
        prefilter_pipeline,
    );
    for (mip, group) in (1..LUT_MIPS).zip(&b.prefilter) {
        let size = LUT_SIZE >> mip;
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::compute_pass_set_bind_group(
            &mut *pass,
            0,
            group,
            &[],
        );
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::compute_pass_dispatch_workgroups(
            &mut *pass,
            size.div_ceil(8),
            size.div_ceil(8),
            6,
        );
    }
    true
}

pub(super) fn register(app: &mut App) {
    let image = app
        .world_mut()
        .resource_mut::<Assets<Image>>()
        .add(lut_image());
    app.insert_resource(SkyLut { image }).add_plugins((
        ExtractResourcePlugin::<SkyLut>::default(),
        ExtractResourcePlugin::<SkyCloudLayer>::default(),
    ));
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
        return;
    };
    render_app
        .init_resource::<LutBindings>()
        .add_systems(bevy::render::RenderStartup, init_lut_pipelines)
        .add_systems(
            Render,
            prepare_sky_lut.in_set(RenderSystems::PrepareBindGroups),
        );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The cube's mips reach 2², the prefilter's widest Gaussian (`σ_5 = 1 rad`).
    #[test]
    fn the_cube_reaches_two_texels() {
        assert_eq!(LUT_SIZE >> (LUT_MIPS - 1), 2);
    }

    /// The dome's rows the cube reads are the block's.
    #[test]
    fn the_dome_row_is_the_blocks() {
        assert_eq!(DOME_LANES.start % 4, 0);
        assert_eq!(DOME_LANES.len(), 28);
    }

    /// The cube turns painted colours into light exactly as every surface does.
    #[test]
    fn the_cube_and_the_world_share_one_transfer() {
        let law =
            "select(pow((x + 0.055) / 1.055, vec3<f32>(2.4)), x / 12.92, x <= vec3<f32>(0.04045))";
        assert!(include_str!("shaders/sky_lut.wgsl").contains(law));
        assert!(include_str!("../../view/visual/bevy-adapter/src/light_hook.wgsl").contains(law));
    }
}
