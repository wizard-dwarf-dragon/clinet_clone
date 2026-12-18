//! GFX (sharpening): contrast-adaptive sharpening on the world view, after FFXGlow has built its
//! blur and before the backdrop combine reads the view's finished texture.
//!
//! The seat is the whole design. `renderScale` already decouples the world's resolution from the
//! window (`world_backdrop`), and the world's last reader is the FFXGlow combine drawn inside the
//! UI camera's main pass — which binds `world_target.main_texture_view()` at node-run time, per
//! frame, exactly so a `post_process_write` upstream of it lands. So a pass here reaches the image
//! a player sees and reaches nothing else: the interface is drawn afterwards at native resolution
//! into a different target, and sharpening text is the one thing this must never do.
//!
//! It runs AFTER [`FfxGlowLabel`] on purpose. That node builds the ¼-res blur chain the glow and
//! the underwater haze read, and a sharpened bloom source is how an unsharp mask turns a bright
//! window into a ringed halo. Everything the blur needs is sampled before this pass runs; the
//! combine then reads the sharpened colour as its `scene` term.
//!
//! cvar `sharpening`: 0 Off (no component, so the node never runs), 1 Low, 2 Medium, 3 High.

use crate::video::VideoConfig;
use benilla_world::{ffx_glow::FfxGlowLabel, view::WorldCamera};
use bevy::core_pipeline::core_3d::graph::Core3d;
use bevy::core_pipeline::core_3d::graph::Node3d;
use bevy::core_pipeline::FullscreenShader;
use bevy::render::extract_component::ExtractComponent;
use bevy::render::extract_component::ExtractComponentPlugin;
use bevy::render::render_graph::NodeRunError;
use bevy::render::render_graph::RenderGraphContext;
use bevy::render::render_graph::RenderLabel;
use bevy::render::render_graph::ViewNode;
use bevy::render::render_graph::ViewNodeRunner;
use bevy::render::render_resource::BindGroupLayoutDescriptor;
use bevy::render::render_resource::Buffer;
use bevy::render::render_resource::BufferDescriptor;
use bevy::render::render_resource::BufferUsages;
use bevy::render::render_resource::CachedRenderPipelineId;
use bevy::render::render_resource::ColorTargetState;
use bevy::render::render_resource::ColorWrites;
use bevy::render::render_resource::FragmentState;
use bevy::render::render_resource::Operations;
use bevy::render::render_resource::PipelineCache;
use bevy::render::render_resource::RenderPassColorAttachment;
use bevy::render::render_resource::RenderPassDescriptor;
use bevy::render::render_resource::RenderPipelineDescriptor;
use bevy::render::render_resource::ShaderStages;
use bevy::render::render_resource::TextureSampleType;
use bevy::render::renderer::RenderContext;
use bevy::render::renderer::RenderQueue;
use bevy::render::view::ViewTarget;
use bevy::render::RenderApp;
use bevy::render::RenderStartup;
use bevy::shader::Shader;
use bevy::{ecs::query::QueryItem, prelude::*};

pub(super) struct SharpenPlugin;

#[derive(Component, Clone, Copy, ExtractComponent)]
struct SharpenView {
    tier: u8,
}

/// FSR's attenuation (`con.x`) per tier. Its own scale is in stops below maximum, so these are
/// `exp2(-2)`, `exp2(-1)` and `exp2(-1/3)`: Low is a hint, Medium is the one to live on, High is
/// as far as RCAS goes before its own limiter is the only thing holding the image together.
///
/// Nothing above `exp2(0)` = 1.0 exists to offer — the limiter, not the strength, is the ceiling.
const ATTENUATION: [f32; 3] = [0.25, 0.5, 0.7937];

impl Plugin for SharpenPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(ExtractComponentPlugin::<SharpenView>::default())
            .add_systems(Last, update_views);
        if !app.is_plugin_added::<AssetPlugin>() {
            return;
        }
        let shader = app.world_mut().resource_mut::<Assets<Shader>>().add(
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::shader_from_wgsl(
                include_str!("rcas.wgsl"),
                "post/rcas.wgsl",
            ),
        );
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::sub_app_add_render_graph_edges(<active_renderer::ActiveRenderer as ::renderer::Renderer>::sub_app_add_render_graph_node::<_, ViewNodeRunner<SharpenNode>>(&mut *render_app
            .insert_resource(SharpenShader(shader))
            .add_systems(RenderStartup, init_pipeline), Core3d, SharpenLabel)
            // After the glow's filter passes, before anything Bevy still has to do with the
            // target; the backdrop combine reads whatever is main by then.
            , Core3d, (FfxGlowLabel, SharpenLabel, Node3d::Bloom));
    }
}

fn update_views(
    mut commands: Commands,
    video: Res<VideoConfig>,
    cameras: Query<(Entity, &Camera, Option<&SharpenView>), With<WorldCamera>>,
) {
    let tier = video.sharpening.min(ATTENUATION.len() as u8);
    for (entity, camera, old) in &cameras {
        if tier == 0 || !camera.is_active {
            if old.is_some() {
                commands.entity(entity).remove::<SharpenView>();
            }
        } else if old.is_none_or(|old| old.tier != tier) {
            commands.entity(entity).insert(SharpenView { tier });
        }
    }
}

#[derive(Resource)]
struct SharpenShader(Handle<Shader>);

#[derive(Debug, Hash, PartialEq, Eq, Clone, RenderLabel)]
struct SharpenLabel;

#[derive(Resource)]
struct SharpenPipeline {
    layout: BindGroupLayoutDescriptor,
    uniform: Buffer,
    pipeline: CachedRenderPipelineId,
}

fn init_pipeline(
    mut commands: Commands,
    render_device: Res<bevy::render::renderer::RenderDevice>,
    fullscreen: Res<FullscreenShader>,
    shader: Res<SharpenShader>,
    pipeline_cache: Res<PipelineCache>,
) {
    let layout = <active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_layout_descriptor_new(
        "post_sharpen_layout",
        &<active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_layout_entries_sequential(
            ShaderStages::FRAGMENT,
            (
                // Point-sampled through `textureLoad`: the cross is exactly one texel wide, and a
                // filtered read would blend the neighbour it is supposed to be measured against.
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_2d(TextureSampleType::Float { filterable: true }),
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::uniform_buffer_sized(false, std::num::NonZeroU64::new(16)),
            ),
        ),
    );
    let uniform =
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_device_create_buffer(
            &render_device,
            &BufferDescriptor {
                label: Some("post_sharpen_uniform"),
                size: 16,
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            },
        );
    let pipeline = <active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_queue_render_pipeline(&pipeline_cache, RenderPipelineDescriptor {
        label: Some("post_sharpen".into()),
        layout: vec![layout.clone()],
        vertex: <active_renderer::ActiveRenderer as ::renderer::Renderer>::fullscreen_shader_to_vertex_state(&fullscreen),
        fragment: Some(FragmentState {
            shader: shader.0.clone(),
            shader_defs: vec![],
            entry_point: Some("fs_sharpen".into()),
            targets: vec![Some(ColorTargetState {
                format: ViewTarget::TEXTURE_FORMAT_HDR,
                blend: None,
                write_mask: ColorWrites::ALL,
            })],
        }),
        ..default()
    });
    commands.insert_resource(SharpenPipeline {
        layout,
        uniform,
        pipeline,
    });
}

#[derive(Default)]
struct SharpenNode;

impl ViewNode for SharpenNode {
    type ViewQuery = (&'static ViewTarget, &'static SharpenView);

    fn run<'w>(
        &self,
        _graph: &mut RenderGraphContext,
        render_context: &mut RenderContext<'w>,
        (target, view): QueryItem<'w, '_, Self::ViewQuery>,
        world: &'w World,
    ) -> Result<(), NodeRunError> {
        let pipelines = world.resource::<SharpenPipeline>();
        let cache = world.resource::<PipelineCache>();
        // Still compiling: this frame goes through unsharpened rather than not at all.
        let Some(pipeline) = <active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_get_render_pipeline(cache, pipelines.pipeline) else {
            return Ok(());
        };
        let attenuation = ATTENUATION[usize::from(view.tier - 1).min(ATTENUATION.len() - 1)];
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::queue_write_buffer(
            world.resource::<RenderQueue>(),
            &pipelines.uniform,
            0,
            bytemuck::cast_slice(&[attenuation, 0.0, 0.0, 0.0]),
        );
        let output = <active_renderer::ActiveRenderer as ::renderer::Renderer>::view_target_post_process_write(target);
        let bind = <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_device_create_bind_group(<active_renderer::ActiveRenderer as ::renderer::Renderer>::render_context_render_device(render_context), "post_sharpen",
            &<active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_get_bind_group_layout(cache, &pipelines.layout),
            &<active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_entries_sequential((output.source, <active_renderer::ActiveRenderer as ::renderer::Renderer>::buffer_as_entire_binding(&pipelines.uniform))),
        );
        let diagnostics = <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_context_diagnostic_recorder(render_context);
        let mut pass = <active_renderer::ActiveRenderer as ::renderer::Renderer>::command_encoder_begin_render_pass(<active_renderer::ActiveRenderer as ::renderer::Renderer>::render_context_command_encoder(&mut *render_context), &RenderPassDescriptor {
                label: Some("post_sharpen"),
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
        let span = <active_renderer::ActiveRenderer as ::renderer::Renderer>::record_diagnostics_pass_span_render_pass(&diagnostics, &mut pass, "post_sharpen");
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_pass_set_pipeline(
            &mut pass, pipeline,
        );
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_pass_set_bind_group(
            &mut pass,
            0,
            &bind,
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The CVar's own clamp is 0..3 and the table has three rows, so every reachable tier indexes
    /// it — the lane's one arithmetic relationship between a registered bound and a `const` array.
    #[test]
    fn every_reachable_tier_indexes_the_attenuation_table() {
        for tier in 1..=ATTENUATION.len() as u8 {
            assert!(ATTENUATION[usize::from(tier - 1)] > 0.0);
        }
        assert_eq!(ATTENUATION.len(), 3, "Low, Medium, High");
    }

    /// FSR's scale is stops below maximum, and `exp2(0)` = 1.0 is that maximum. A tier past it
    /// would not sharpen harder — the ring limiter is the ceiling — it would only be a lie.
    #[test]
    fn the_attenuations_rise_and_stay_inside_fsrs_own_scale() {
        let mut last = 0.0;
        for a in ATTENUATION {
            assert!(a > last, "{a} does not rise above {last}");
            assert!(a <= 1.0, "{a} is past FSR's own maximum");
            last = a;
        }
    }
}
