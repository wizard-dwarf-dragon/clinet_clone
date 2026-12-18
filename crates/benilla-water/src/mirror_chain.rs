//! The planar mirrors' **roughness chains** for the preview's rough reflections (`rough`,
//! `benilla_assets::preview`): each capture downsampled at half its size through five levels, so
//! the water reads a prefiltered blur where its surface no longer resolves the ripple
//! (`liquid.wgsl`'s `planar_read_rough`). One compute pass on the world view, after the captures
//! (camera orders −1 and −2) and before the water draws; `shaders/mirror_chain.wgsl`.

use bevy::asset::RenderAssetUsages;
use bevy::core_pipeline::core_3d::graph::Core3d;
use bevy::core_pipeline::core_3d::graph::Node3d;
use bevy::image::Image;
use bevy::prelude::*;
use bevy::render::extract_resource::ExtractResource;
use bevy::render::extract_resource::ExtractResourcePlugin;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_graph::Node;
use bevy::render::render_graph::NodeRunError;
use bevy::render::render_graph::RenderGraphContext;
use bevy::render::render_graph::RenderLabel;
use bevy::render::render_resource::AddressMode;
use bevy::render::render_resource::BindGroupLayoutDescriptor;
use bevy::render::render_resource::CachedComputePipelineId;
use bevy::render::render_resource::ComputePassDescriptor;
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
use bevy::render::render_resource::TextureSampleType;
use bevy::render::render_resource::TextureUsages;
use bevy::render::render_resource::TextureViewDescriptor;
use bevy::render::renderer::RenderContext;
use bevy::render::renderer::RenderDevice;
use bevy::render::texture::GpuImage;
use bevy::render::RenderApp;
use bevy::render::RenderStartup;

use benilla_assets::preview as lever;
use benilla_world::liquid::MIRROR2_LANES;

use super::reflect::{WaterReflect, WaterReflectData};
use super::water_compute::WaterComputeLabel;
use super::world_view::WaterWorldView;

/// The chain's levels at most.
const CHAIN_LEVELS: u32 = 5;

/// A chain for a capture of `cap` texels: half its size (at least one texel), up to
/// [`CHAIN_LEVELS`] levels, written by the pass and read by the water; no CPU data.
pub(crate) fn chain_image(cap: UVec2) -> Image {
    let size = (cap / 2).max(UVec2::ONE);
    let mut image = renderer_feeder::RendererFeeder::image_new_fill(
        Extent3d {
            width: size.x,
            height: size.y,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0; 8],
        TextureFormat::Rgba16Float,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.texture_descriptor.mip_level_count = CHAIN_LEVELS.min(size.min_element().ilog2() + 1);
    image.texture_descriptor.usage =
        TextureUsages::TEXTURE_BINDING | TextureUsages::STORAGE_BINDING;
    image.data = None;
    image
}

/// This frame's chains: the captures, their chains and which mirror is live; extracted.
#[derive(Resource, Clone, Default, ExtractResource)]
struct MirrorChainFrame {
    cap: [Handle<Image>; 2],
    chain: [Handle<Image>; 2],
    on: [bool; 2],
}

/// Publish the chains for the frame: a mirror's chain is built while `rough` runs and that
/// mirror's strength lane is on.
fn drive_mirror_chain(
    reflect: Option<Res<WaterReflect>>,
    data: Option<Res<WaterReflectData>>,
    mut frame: ResMut<MirrorChainFrame>,
) {
    let (Some(reflect), Some(data)) = (reflect, data) else {
        return;
    };
    let armed = lever::on(lever::ROUGH);
    frame.cap = [reflect.image.clone(), reflect.image2.clone()];
    frame.chain = [reflect.chain.clone(), reflect.chain2.clone()];
    frame.on = [
        armed && data.0[1] > 0.0,
        armed && data.0[MIRROR2_LANES.start + 1] > 0.0,
    ];
}

/// The pass's pipeline, layout and sampler.
#[derive(Resource)]
struct ChainPipeline {
    layout: BindGroupLayoutDescriptor,
    pipeline: CachedComputePipelineId,
    sampler: Sampler,
}

fn init_chain_pipeline(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
) {
    let layout = <active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_layout_descriptor_new(
        "water_mirror_chain_layout",
        &<active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_layout_entries_sequential(
            ShaderStages::COMPUTE,
            (
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_2d(TextureSampleType::Float { filterable: true }),
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::sampler(SamplerBindingType::Filtering),
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_storage_2d(TextureFormat::Rgba16Float, StorageTextureAccess::WriteOnly),
            ),
        ),
    );
    let shader = asset_server.load(benilla_assets::dev_shaders::shader_path(
        "embedded://benilla_water/shaders/mirror_chain.wgsl",
    ));
    let pipeline = <active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_queue_compute_pipeline(&cache, ComputePipelineDescriptor {
        label: Some("water_mirror_chain".into()),
        layout: vec![layout.clone()],
        shader,
        entry_point: Some("mirror_chain".into()),
        ..default()
    });
    let sampler =
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_device_create_sampler(
            &device,
            &SamplerDescriptor {
                label: Some("water_mirror_chain_samp"),
                address_mode_u: AddressMode::ClampToEdge,
                address_mode_v: AddressMode::ClampToEdge,
                mag_filter: FilterMode::Linear,
                min_filter: FilterMode::Linear,
                ..default()
            },
        );
    commands.insert_resource(ChainPipeline {
        layout,
        pipeline,
        sampler,
    });
}

#[derive(Debug, Hash, PartialEq, Eq, Clone, RenderLabel)]
struct MirrorChainLabel;

#[derive(Default)]
struct MirrorChainNode;

impl Node for MirrorChainNode {
    fn run(
        &self,
        graph: &mut RenderGraphContext,
        render_context: &mut RenderContext,
        world: &World,
    ) -> Result<(), NodeRunError> {
        // Only for the world view: Core3d runs for the mirrors and the probe's faces too.
        if world.get::<WaterWorldView>(<active_renderer::ActiveRenderer as ::renderer::Renderer>::render_graph_context_view_entity(graph)).is_none() {
            return Ok(());
        }
        let (Some(frame), Some(pipe), Some(cache), Some(images)) = (
            world.get_resource::<MirrorChainFrame>(),
            world.get_resource::<ChainPipeline>(),
            world.get_resource::<PipelineCache>(),
            world.get_resource::<RenderAssets<GpuImage>>(),
        ) else {
            return Ok(());
        };
        if !frame.on.iter().any(|on| *on) {
            return Ok(());
        }
        let Some(pipeline) = <active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_get_compute_pipeline(cache, pipe.pipeline) else {
            return Ok(());
        };
        let layout = <active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_get_bind_group_layout(cache, &pipe.layout);
        let device = <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_context_render_device(render_context).clone();
        // Every level's views and bind group first: the pass borrows the encoder.
        let mut work = Vec::new();
        for i in 0..2 {
            if !frame.on[i] {
                continue;
            }
            let (Some(cap), Some(chain)) = (
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_assets_get(
                    images,
                    &frame.cap[i],
                ),
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_assets_get(
                    images,
                    &frame.chain[i],
                ),
            ) else {
                continue;
            };
            let want =
                (<active_renderer::ActiveRenderer as ::renderer::Renderer>::gpu_image_size_2d(cap)
                    / 2)
                .max(UVec2::ONE);
            if <active_renderer::ActiveRenderer as ::renderer::Renderer>::gpu_image_size_2d(chain)
                != want
            {
                continue; // a resize in flight: the water falls back to the sharp read
            }
            let levels =
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_mip_level_count(
                    &chain.texture,
                );
            for level in 0..levels {
                let view = |mip: u32| {
                    <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_create_view_texture(&chain.texture, &TextureViewDescriptor {
                        label: Some("water_mirror_chain_level"),
                        base_mip_level: mip,
                        mip_level_count: Some(1),
                        ..default()
                    })
                };
                let src = if level == 0 {
                    cap.texture_view.clone()
                } else {
                    view(level - 1)
                };
                let dst = view(level);
                let group = <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_device_create_bind_group(&device, "water_mirror_chain_bind",
                    &layout,
                    &<active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_entries_sequential((&src, &pipe.sampler, &dst)),
                );
                let size = (want >> level).max(UVec2::ONE);
                work.push((group, size.x.div_ceil(8), size.y.div_ceil(8)));
            }
        }
        let mut pass =
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::command_encoder_begin_compute_pass(<active_renderer::ActiveRenderer as ::renderer::Renderer>::render_context_command_encoder(&mut *render_context), &ComputePassDescriptor {
                    label: Some("water_mirror_chain"),
                    timestamp_writes: None,
                });
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::compute_pass_set_pipeline(
            &mut pass, pipeline,
        );
        for (group, x, y) in &work {
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::compute_pass_set_bind_group(
                &mut pass,
                0,
                group,
                &[],
            );
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::compute_pass_dispatch_workgroups(&mut pass, *x, *y, 1);
        }
        Ok(())
    }
}

pub(super) fn register(app: &mut App) {
    app.init_resource::<MirrorChainFrame>()
        .add_plugins(ExtractResourcePlugin::<MirrorChainFrame>::default());
    if lever::on(lever::ROUGH) {
        app.add_systems(
            PostUpdate,
            drive_mirror_chain.after(super::reflect::drive_reflection),
        );
    }
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
        return;
    };
    <active_renderer::ActiveRenderer as ::renderer::Renderer>::sub_app_add_render_graph_edges(<active_renderer::ActiveRenderer as ::renderer::Renderer>::sub_app_add_render_graph_edges(<active_renderer::ActiveRenderer as ::renderer::Renderer>::sub_app_add_render_graph_node::<_, MirrorChainNode>(&mut *render_app
        .add_systems(RenderStartup, init_chain_pipeline), Core3d, MirrorChainLabel), Core3d, (WaterComputeLabel, MirrorChainLabel)), Core3d, (MirrorChainLabel, Node3d::MainTransparentPass));
}
