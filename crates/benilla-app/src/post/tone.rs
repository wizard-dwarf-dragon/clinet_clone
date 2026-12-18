//! MODERN (tone curve): the end of the frame's light (docs/MODERNIZE_PROPOSAL.md, Phase 1).
//!
//! The world target stores linear light in the sRGB encoding, extended above 1.0 (lit surfaces
//! are unclamped, `light_hook.wgsl`). This pass decodes to linear, sets the exposure that keeps
//! mid-grey at mid-grey, applies the tone curve and encodes back into 0..1 screen colour.
//!
//! Seat: after auto-exposure and bloom (both work on scene light) and before grading and FFXGlow,
//! which expect screen colour; FFXGlow clamps every read to 1.0 and hands the image to the
//! interface.
//!
//! Every active world camera runs it. cvar `toneCurve`: 0 ACES (fitted), 1 AgX.

use super::{bloom::BloomLabel, grading::GradeLabel};
use crate::video::VideoConfig;
use benilla_world::view::WorldCamera;
use bevy::core_pipeline::core_3d::graph::Core3d;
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

pub(super) struct TonePlugin;

/// The tone curves on offer, in `toneCurve` order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Curve {
    Aces,
    Agx,
}

impl Curve {
    fn from_cvar(v: u8) -> Self {
        if v == 1 {
            Curve::Agx
        } else {
            Curve::Aces
        }
    }

    /// The curve on a grey input, linear in and linear out (the shader's maths for r = g = b;
    /// AgX's inset and outset matrices keep grey grey to within 0.02 %).
    fn grey(self, x: f32) -> f32 {
        match self {
            Curve::Aces => {
                ((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14)).clamp(0.0, 1.0)
            }
            Curve::Agx => {
                const MIN_EV: f32 = -12.47393;
                const MAX_EV: f32 = 4.026069;
                let v = (x.max(1e-10).log2().clamp(MIN_EV, MAX_EV) - MIN_EV) / (MAX_EV - MIN_EV);
                let (v2, v4) = (v * v, v * v * v * v);
                let c = 15.5 * v4 * v2 - 40.14 * v4 * v + 31.96 * v4 - 6.868 * v2 * v
                    + 0.4298 * v2
                    + 0.1191 * v
                    - 0.00232;
                c.max(0.0).powf(2.2)
            }
        }
    }

    /// The exposure that maps linear mid-grey (0.18) to itself, so switching to Modern keeps a
    /// scene's middle tones where they were and the curve only reshapes shadows and highlights.
    fn mid_grey_exposure(self) -> f32 {
        const GREY: f32 = 0.18;
        let (mut lo, mut hi) = (0.05_f32, 20.0_f32);
        for _ in 0..60 {
            let mid = (lo * hi).sqrt();
            if self.grey(GREY * mid) < GREY {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        (lo * hi).sqrt()
    }
}

#[derive(Component, Clone, Copy, ExtractComponent)]
struct ToneView {
    curve: Curve,
}

impl Plugin for TonePlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(ExtractComponentPlugin::<ToneView>::default())
            .add_systems(Last, update_views);
        if !app.is_plugin_added::<AssetPlugin>() {
            return;
        }
        let shader = app.world_mut().resource_mut::<Assets<Shader>>().add(
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::shader_from_wgsl(
                include_str!("tone.wgsl"),
                "post/tone.wgsl",
            ),
        );
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::sub_app_add_render_graph_edges(<active_renderer::ActiveRenderer as ::renderer::Renderer>::sub_app_add_render_graph_node::<_, ViewNodeRunner<ToneNode>>(&mut *render_app
            .insert_resource(ToneShader(shader))
            .add_systems(RenderStartup, init_pipeline), Core3d, ToneLabel), Core3d, (BloomLabel, ToneLabel, GradeLabel));
    }
}

fn update_views(
    mut commands: Commands,
    video: Res<VideoConfig>,
    cameras: Query<(Entity, &Camera, Option<&ToneView>), With<WorldCamera>>,
) {
    let curve = Curve::from_cvar(video.tone_curve);
    for (entity, camera, old) in &cameras {
        if !camera.is_active {
            if old.is_some() {
                commands.entity(entity).remove::<ToneView>();
            }
        } else if old.is_none_or(|old| old.curve != curve) {
            commands.entity(entity).insert(ToneView { curve });
        }
    }
}

#[derive(Resource)]
struct ToneShader(Handle<Shader>);

#[derive(Debug, Hash, PartialEq, Eq, Clone, RenderLabel)]
struct ToneLabel;

#[derive(Resource)]
struct TonePipeline {
    layout: BindGroupLayoutDescriptor,
    uniform: Buffer,
    pipeline: CachedRenderPipelineId,
}

fn init_pipeline(
    mut commands: Commands,
    render_device: Res<bevy::render::renderer::RenderDevice>,
    fullscreen: Res<FullscreenShader>,
    shader: Res<ToneShader>,
    pipeline_cache: Res<PipelineCache>,
) {
    let layout = <active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_layout_descriptor_new(
        "post_tone_layout",
        &<active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_layout_entries_sequential(
            ShaderStages::FRAGMENT,
            (
                // One texel in, one out: read with `textureLoad`.
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_2d(TextureSampleType::Float { filterable: true }),
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::uniform_buffer_sized(false, std::num::NonZeroU64::new(16)),
            ),
        ),
    );
    let uniform =
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_device_create_buffer(
            &render_device,
            &BufferDescriptor {
                label: Some("post_tone_uniform"),
                size: 16,
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            },
        );
    let pipeline = <active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_queue_render_pipeline(&pipeline_cache, RenderPipelineDescriptor {
        label: Some("post_tone".into()),
        layout: vec![layout.clone()],
        vertex: <active_renderer::ActiveRenderer as ::renderer::Renderer>::fullscreen_shader_to_vertex_state(&fullscreen),
        fragment: Some(FragmentState {
            shader: shader.0.clone(),
            shader_defs: vec![],
            entry_point: Some("fs_tone".into()),
            targets: vec![Some(ColorTargetState {
                format: ViewTarget::TEXTURE_FORMAT_HDR,
                blend: None,
                write_mask: ColorWrites::ALL,
            })],
        }),
        ..default()
    });
    commands.insert_resource(TonePipeline {
        layout,
        uniform,
        pipeline,
    });
}

#[derive(Default)]
struct ToneNode;

impl ViewNode for ToneNode {
    type ViewQuery = (&'static ViewTarget, &'static ToneView);

    fn run<'w>(
        &self,
        _graph: &mut RenderGraphContext,
        render_context: &mut RenderContext<'w>,
        (target, view): QueryItem<'w, '_, Self::ViewQuery>,
        world: &'w World,
    ) -> Result<(), NodeRunError> {
        let pipelines = world.resource::<TonePipeline>();
        let cache = world.resource::<PipelineCache>();
        let Some(pipeline) = <active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_get_render_pipeline(cache, pipelines.pipeline) else {
            return Ok(());
        };
        let curve_id = match view.curve {
            Curve::Aces => 0.0,
            Curve::Agx => 1.0,
        };
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::queue_write_buffer(
            world.resource::<RenderQueue>(),
            &pipelines.uniform,
            0,
            bytemuck::cast_slice(&[view.curve.mid_grey_exposure(), curve_id, 0.0, 0.0]),
        );
        let output = <active_renderer::ActiveRenderer as ::renderer::Renderer>::view_target_post_process_write(target);
        let bind = <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_device_create_bind_group(<active_renderer::ActiveRenderer as ::renderer::Renderer>::render_context_render_device(render_context), "post_tone",
            &<active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_get_bind_group_layout(cache, &pipelines.layout),
            &<active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_entries_sequential((output.source, <active_renderer::ActiveRenderer as ::renderer::Renderer>::buffer_as_entire_binding(&pipelines.uniform))),
        );
        let diagnostics = <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_context_diagnostic_recorder(render_context);
        let mut pass = <active_renderer::ActiveRenderer as ::renderer::Renderer>::command_encoder_begin_render_pass(<active_renderer::ActiveRenderer as ::renderer::Renderer>::render_context_command_encoder(&mut *render_context), &RenderPassDescriptor {
                label: Some("post_tone"),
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
        let span = <active_renderer::ActiveRenderer as ::renderer::Renderer>::record_diagnostics_pass_span_render_pass(&diagnostics, &mut pass, "post_tone");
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

    /// Switching to Modern must keep the middle tones where they were: each curve's exposure
    /// sends linear mid-grey back to mid-grey.
    #[test]
    fn each_curve_keeps_mid_grey_at_mid_grey() {
        for curve in [Curve::Aces, Curve::Agx] {
            let k = curve.mid_grey_exposure();
            let out = curve.grey(0.18 * k);
            assert!((out - 0.18).abs() < 1e-4, "{curve:?}: k {k} gives {out}");
        }
    }

    /// The point of the pass: light brighter than white rolls off instead of clipping, and the
    /// curves never go backwards.
    #[test]
    fn the_curves_rise_and_roll_off_above_white() {
        for curve in [Curve::Aces, Curve::Agx] {
            let k = curve.mid_grey_exposure();
            let mut last = 0.0;
            for i in 1..=400 {
                let x = i as f32 * 0.02; // 0.02 .. 8.0 linear
                let y = curve.grey(x * k);
                assert!(y >= last - 1e-6, "{curve:?} falls at {x}");
                last = y;
            }
            assert!(
                curve.grey(k) < curve.grey(4.0 * k),
                "{curve:?} flat above white"
            );
            assert!(curve.grey(4.0 * k) <= 1.0);
        }
    }

    #[test]
    fn only_one_selects_agx() {
        assert_eq!(Curve::from_cvar(0), Curve::Aces);
        assert_eq!(Curve::from_cvar(1), Curve::Agx);
        assert_eq!(Curve::from_cvar(7), Curve::Aces);
    }
}
