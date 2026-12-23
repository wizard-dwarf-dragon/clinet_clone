//! MONKEY (post): HDR-excess bloom. This runs on the world view before FFXGlow clamps it;
//! the later UI camera therefore never enters either the extraction or halo combine.

use crate::video::VideoConfig;
use benilla_world::{ffx_glow::FfxGlowLabel, view::WorldCamera};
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
use bevy::render::render_resource::AddressMode;
use bevy::render::render_resource::BindGroup;
use bevy::render::render_resource::BindGroupLayoutDescriptor;
use bevy::render::render_resource::Buffer;
use bevy::render::render_resource::BufferDescriptor;
use bevy::render::render_resource::BufferUsages;
use bevy::render::render_resource::CachedRenderPipelineId;
use bevy::render::render_resource::ColorTargetState;
use bevy::render::render_resource::ColorWrites;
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
use bevy::render::render_resource::TextureDimension;
use bevy::render::render_resource::TextureSampleType;
use bevy::render::render_resource::TextureUsages;
use bevy::render::render_resource::TextureView;
use bevy::render::renderer::RenderContext;
use bevy::render::renderer::RenderDevice;
use bevy::render::renderer::RenderQueue;
use bevy::render::texture::CachedTexture;
use bevy::render::texture::TextureCache;
use bevy::render::view::ViewTarget;
use bevy::render::Render;
use bevy::render::RenderApp;
use bevy::render::RenderStartup;
use bevy::render::RenderSystems;
use bevy::shader::Shader;
use bevy::{ecs::query::QueryItem, prelude::*};
use wgpu::TextureDescriptor;

pub(super) struct BloomPlugin;

#[derive(Component, Clone, Copy, ExtractComponent)]
struct BloomView {
    tier: u32,
}

impl Plugin for BloomPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(ExtractComponentPlugin::<BloomView>::default())
            .add_systems(Last, update_views);
        if !app.is_plugin_added::<AssetPlugin>() {
            return;
        }
        let shader = app.world_mut().resource_mut::<Assets<Shader>>().add(
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::shader_from_wgsl(
                include_str!("bloom.wgsl"),
                "post/bloom.wgsl",
            ),
        );
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::sub_app_add_render_graph_edges(<active_renderer::ActiveRenderer as ::renderer::Renderer>::sub_app_add_render_graph_node::<_, ViewNodeRunner<BloomNode>>(&mut *render_app
            .insert_resource(BloomShader(shader))
            .add_systems(RenderStartup, init_pipeline)
            .add_systems(
                Render,
                prepare_textures.in_set(RenderSystems::PrepareResources),
            ), Core3d, BloomLabel), Core3d,
                (
                    Node3d::StartMainPassPostProcessing,
                    BloomLabel,
                    FfxGlowLabel,
                ),
            );
    }

    fn finish(&self, app: &mut App) {
        benilla_world::ffx_glow::order_before_end_step(app, BloomLabel);
    }
}

fn update_views(
    mut commands: Commands,
    video: Res<VideoConfig>,
    cameras: Query<(Entity, &Camera, Option<&BloomView>), With<WorldCamera>>,
) {
    let tier = u32::from(video.bloom.min(2));
    for (entity, camera, old) in &cameras {
        if tier == 0 || !camera.is_active {
            if old.is_some() {
                commands.entity(entity).remove::<BloomView>();
            }
        } else if old.is_none_or(|old| old.tier != tier) {
            commands.entity(entity).insert(BloomView { tier });
        }
    }
}

#[derive(Resource)]
struct BloomShader(Handle<Shader>);

#[derive(Debug, Hash, PartialEq, Eq, Clone, RenderLabel)]
pub(super) struct BloomLabel;

#[derive(Resource)]
struct BloomPipelines {
    layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    extract: CachedRenderPipelineId,
    blur_h: CachedRenderPipelineId,
    blur_v: CachedRenderPipelineId,
    combine: CachedRenderPipelineId,
}

fn init_pipeline(
    mut commands: Commands,
    render_device: Res<RenderDevice>,
    fullscreen: Res<FullscreenShader>,
    shader: Res<BloomShader>,
    pipeline_cache: Res<PipelineCache>,
) {
    let layout = <active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_layout_descriptor_new(
        "post_bloom_layout",
        &<active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_layout_entries_sequential(
            ShaderStages::FRAGMENT,
            (
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_2d(TextureSampleType::Float { filterable: true }),
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::sampler(SamplerBindingType::Filtering),
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_2d(TextureSampleType::Float { filterable: true }),
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::uniform_buffer_sized(false, std::num::NonZeroU64::new(16)),
            ),
        ),
    );
    let sampler =
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_device_create_sampler(
            &render_device,
            &SamplerDescriptor {
                min_filter: FilterMode::Linear,
                mag_filter: FilterMode::Linear,
                address_mode_u: AddressMode::ClampToEdge,
                address_mode_v: AddressMode::ClampToEdge,
                ..default()
            },
        );
    let pipeline = |label: &'static str, entry: &'static str| {
        RenderPipelineDescriptor {
        label: Some(label.into()),
        layout: vec![layout.clone()],
        vertex: <active_renderer::ActiveRenderer as ::renderer::Renderer>::fullscreen_shader_to_vertex_state(&fullscreen),
        fragment: Some(FragmentState {
            shader: shader.0.clone(),
            shader_defs: vec![],
            entry_point: Some(entry.into()),
            targets: vec![Some(ColorTargetState {
                format: ViewTarget::TEXTURE_FORMAT_HDR,
                blend: None,
                write_mask: ColorWrites::ALL,
            })],
        }),
        ..default()
    }
    };
    let extract =
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_queue_render_pipeline(&pipeline_cache, pipeline("post_bloom_extract", "fs_extract"));
    let blur_h = <active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_queue_render_pipeline(&pipeline_cache, pipeline("post_bloom_blur_h", "fs_blur_h"));
    let blur_v = <active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_queue_render_pipeline(&pipeline_cache, pipeline("post_bloom_blur_v", "fs_blur_v"));
    let combine =
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_queue_render_pipeline(&pipeline_cache, pipeline("post_bloom_combine", "fs_combine"));
    commands.insert_resource(BloomPipelines {
        layout,
        sampler,
        extract,
        blur_h,
        blur_v,
        combine,
    });
}

#[derive(Component)]
struct BloomTextures {
    a: CachedTexture,
    b: CachedTexture,
    uniform: Buffer,
    bind_ab: BindGroup,
    bind_ba: BindGroup,
    tier: u32,
}

fn prepare_textures(
    mut commands: Commands,
    mut cache: ResMut<TextureCache>,
    render_device: Res<RenderDevice>,
    pipeline_cache: Res<PipelineCache>,
    pipelines: Res<BloomPipelines>,
    views: Query<(Entity, &ExtractedCamera, &BloomView, Option<&BloomTextures>)>,
) {
    let layout = <active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_get_bind_group_layout(&pipeline_cache, &pipelines.layout);
    for (entity, camera, view, old) in &views {
        let Some(size) = camera.physical_viewport_size else {
            continue;
        };
        let divisor = if view.tier == 1 { 4 } else { 2 };
        let mut texture = |label: &'static str, width: u32, height: u32| {
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_cache_get(
                &mut cache,
                &render_device,
                TextureDescriptor {
                    label: Some(label),
                    size: Extent3d {
                        width: width.max(8),
                        height: height.max(8),
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: TextureDimension::D2,
                    format: ViewTarget::TEXTURE_FORMAT_HDR,
                    usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
            )
        };
        let a = texture("post_bloom_a", size.x / divisor, size.y / divisor);
        let b = texture("post_bloom_b", size.x / divisor, size.y / divisor);
        if old.is_some_and(|old| {
            old.tier == view.tier
                && <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_id(
                    &old.a.texture,
                ) == <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_id(
                    &a.texture,
                )
                && <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_id(
                    &old.b.texture,
                ) == <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_id(
                    &b.texture,
                )
        }) {
            continue;
        }
        let uniform =
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_device_create_buffer(
                &render_device,
                &BufferDescriptor {
                    label: Some("post_bloom_uniform"),
                    size: 16,
                    usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                },
            );
        let bind = |label, source: &TextureView, auxiliary: &TextureView| {
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_device_create_bind_group(&render_device, label,
                &layout,
                &<active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_entries_sequential((
                    source,
                    &pipelines.sampler,
                    auxiliary,
                    <active_renderer::ActiveRenderer as ::renderer::Renderer>::buffer_as_entire_binding(&uniform),
                )),
            )
        };
        let bind_ab = bind("post_bloom_a_to_b", &a.default_view, &a.default_view);
        let bind_ba = bind("post_bloom_b_to_a", &b.default_view, &b.default_view);
        commands.entity(entity).insert(BloomTextures {
            a,
            b,
            uniform,
            bind_ab,
            bind_ba,
            tier: view.tier,
        });
    }
}

#[derive(Default)]
struct BloomNode;

impl ViewNode for BloomNode {
    type ViewQuery = (
        &'static ViewTarget,
        &'static BloomView,
        &'static BloomTextures,
    );

    fn run<'w>(
        &self,
        _graph: &mut RenderGraphContext,
        render_context: &mut RenderContext<'w>,
        (target, view, textures): QueryItem<'w, '_, Self::ViewQuery>,
        world: &'w World,
    ) -> Result<(), NodeRunError> {
        let pipelines = world.resource::<BloomPipelines>();
        let cache = world.resource::<PipelineCache>();
        let (Some(extract), Some(blur_h), Some(blur_v), Some(combine)) = (
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_get_render_pipeline(cache, pipelines.extract),
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_get_render_pipeline(cache, pipelines.blur_h),
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_get_render_pipeline(cache, pipelines.blur_v),
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_get_render_pipeline(cache, pipelines.combine),
        ) else {
            return Ok(());
        };
        let gain = if view.tier == 1 { 0.55 } else { 0.78 };
        let params = [view.tier as f32, gain, 0.0, 0.0];
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::queue_write_buffer(
            world.resource::<RenderQueue>(),
            &textures.uniform,
            0,
            bytemuck::cast_slice(&params),
        );
        let device = <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_context_render_device(render_context).clone();
        let layout = <active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_get_bind_group_layout(cache, &pipelines.layout);
        let source = <active_renderer::ActiveRenderer as ::renderer::Renderer>::view_target_main_texture_view(target);
        let extract_bind = <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_device_create_bind_group(&device, "post_bloom_extract",
            &layout,
            &<active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_entries_sequential((
                source,
                &pipelines.sampler,
                &textures.b.default_view,
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::buffer_as_entire_binding(&textures.uniform),
            )),
        );
        let diagnostics = <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_context_diagnostic_recorder(render_context);
        for (label, pipeline, bind, destination) in [
            (
                "post_bloom_extract",
                extract,
                &extract_bind,
                &textures.a.default_view,
            ),
            (
                "post_bloom_blur_h",
                blur_h,
                &textures.bind_ab,
                &textures.b.default_view,
            ),
            (
                "post_bloom_blur_v",
                blur_v,
                &textures.bind_ba,
                &textures.a.default_view,
            ),
        ] {
            let mut pass =
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::command_encoder_begin_render_pass(<active_renderer::ActiveRenderer as ::renderer::Renderer>::render_context_command_encoder(&mut *render_context), &RenderPassDescriptor {
                        label: Some(label),
                        color_attachments: &[Some(RenderPassColorAttachment {
                            view: destination,
                            depth_slice: None,
                            resolve_target: None,
                            ops: Operations::default(),
                        })],
                        depth_stencil_attachment: None,
                        timestamp_writes: None,
                        occlusion_query_set: None,
                    });
            let span = <active_renderer::ActiveRenderer as ::renderer::Renderer>::record_diagnostics_pass_span_render_pass(&diagnostics, &mut pass, label);
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_pass_set_pipeline(
                &mut pass, pipeline,
            );
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_pass_set_bind_group(
                &mut pass,
                0,
                bind,
                &[],
            );
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_pass_draw(
                &mut pass,
                0..3,
                0..1,
            );
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::pass_span_guard_end_render_pass(span, &mut pass);
        }
        let output = <active_renderer::ActiveRenderer as ::renderer::Renderer>::view_target_post_process_write(target);
        let combine_bind = <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_device_create_bind_group(&device, "post_bloom_combine",
            &layout,
            &<active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_entries_sequential((
                output.source,
                &pipelines.sampler,
                &textures.a.default_view,
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::buffer_as_entire_binding(&textures.uniform),
            )),
        );
        let mut pass = <active_renderer::ActiveRenderer as ::renderer::Renderer>::command_encoder_begin_render_pass(<active_renderer::ActiveRenderer as ::renderer::Renderer>::render_context_command_encoder(&mut *render_context), &RenderPassDescriptor {
                label: Some("post_bloom_combine"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: output.destination,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Operations::default(),
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
        let span = <active_renderer::ActiveRenderer as ::renderer::Renderer>::record_diagnostics_pass_span_render_pass(&diagnostics, &mut pass, "post_bloom_combine");
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_pass_set_pipeline(
            &mut pass, combine,
        );
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_pass_set_bind_group(
            &mut pass,
            0,
            &combine_bind,
            &[],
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
