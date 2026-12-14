//! GFX (auto-exposure): a screen-metered gain on the world view, so a dark room reads at its own
//! level instead of at the sun's.
//!
//! Measured need, on this client's own captures: the Elwynn vista sits at a gamma median of
//! 87.6/255 with 1.4% of its pixels under 32, the Goldshire inn at noon at 31.9 with 50.1% under
//! 32, and the inn kitchen at **12.8 with 94.5% under 32**. That last one is not a dim room, it is
//! a black screen — and the reference client has the same problem, because it has no metering
//! either. See `docs/upstream/GRAPHICS.md`.
//!
//! The shape is the textbook one (histogram, reduce, apply) with two deliberate departures, both
//! forced by what this renderer's pixels mean — see the encoding note at the top of
//! `exposure.wgsl`:
//!
//! - The gain has a **floor of 1.0**: it only ever brightens. Darkening a correct daylight
//!   exterior would move the one look this client is measured against, and the whole point is to
//!   leave that alone. The aim level is the exterior's own measured luminance, which is what makes
//!   the gain land at 1.0 outdoors without a special case.
//! - It has a **ceiling**, which is the tier. Without one the inn kitchen meters to roughly 24x
//!   and comes out as daylight, which erases the room rather than making it readable. 2x and 4x
//!   are "a dark room you can see in" and "a dark room you can read in"; neither is "a lit room".
//!
//! Placed ahead of the shafts, bloom and glow chain so everything downstream — above all FFXGlow's
//! blur, which is built from the scene — sees one consistently exposed image.

use crate::video::VideoConfig;
use benilla_world::view::WorldCamera;
use bevy::{
    core_pipeline::{core_3d::graph::Core3d, core_3d::graph::Node3d, FullscreenShader},
    ecs::query::QueryItem,
    prelude::*,
    render::{
        camera::ExtractedCamera,
        diagnostic::RecordDiagnostics,
        extract_component::{ExtractComponent, ExtractComponentPlugin},
        render_graph::{
            NodeRunError, RenderGraphContext, RenderGraphExt, RenderLabel, ViewNode, ViewNodeRunner,
        },
        render_resource::{binding_types::*, *},
        renderer::RenderContext,
        renderer::{RenderDevice, RenderQueue},
        view::ViewTarget,
        Render, RenderApp, RenderStartup, RenderSystems,
    },
};

pub(super) struct ExposurePlugin;

/// The two tiers' gain ceilings. Not a continuous CVar, because the ceiling IS the character of
/// the setting and two named looks are easier to choose between than a number: "a dark room you
/// can see in" and "a dark room you can read in".
const TIER_CEILING: [f32; 2] = [2.0, 4.0];

/// 256 bins of `u32`.
const HISTOGRAM_BYTES: u64 = 256 * 4;
/// One `vec4<f32>`, of which `x` is the live gain.
const STATE_BYTES: u64 = 16;
/// Two `vec4<f32>`: the lane and the sample count.
const PARAMS_BYTES: u64 = 32;

#[derive(Component, Clone, Copy, ExtractComponent)]
struct ExposureView {
    ceiling: f32,
    strength: f32,
}

impl Plugin for ExposurePlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(ExtractComponentPlugin::<ExposureView>::default())
            .add_systems(Last, update_views);
        if !app.is_plugin_added::<AssetPlugin>() {
            return;
        }
        let shader = app
            .world_mut()
            .resource_mut::<Assets<Shader>>()
            .add(Shader::from_wgsl(
                include_str!("exposure.wgsl"),
                "post/exposure.wgsl",
            ));
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .insert_resource(ExposureShader(shader))
            .add_systems(RenderStartup, init_pipeline)
            .add_systems(
                Render,
                prepare_buffers.in_set(RenderSystems::PrepareResources),
            )
            .add_render_graph_node::<ViewNodeRunner<ExposureNode>>(Core3d, ExposureLabel)
            // Ahead of everything in `post/` and of FFXGlow: the glow's blur chain is built from
            // the scene, so metering after it would light the room and leave its glow unexposed.
            .add_render_graph_edges(
                Core3d,
                (
                    Node3d::StartMainPassPostProcessing,
                    ExposureLabel,
                    super::bloom::BloomLabel,
                ),
            );
    }
}

/// The lane's own rows: `autoExposure` is the tier, `autoExposureStrength` blends from no gain to
/// the metered one.
fn update_views(
    mut commands: Commands,
    video: Res<VideoConfig>,
    cameras: Query<(Entity, &Camera, Option<&ExposureView>), With<WorldCamera>>,
) {
    let tier = video.auto_exposure.min(2);
    let next = (tier > 0).then(|| ExposureView {
        ceiling: TIER_CEILING[tier as usize - 1],
        strength: video.auto_exposure_strength.clamp(0.0, 1.0),
    });
    for (entity, camera, old) in &cameras {
        match next.filter(|_| camera.is_active) {
            Some(view) => {
                if old
                    .is_none_or(|old| old.ceiling != view.ceiling || old.strength != view.strength)
                {
                    commands.entity(entity).insert(view);
                }
            }
            None => {
                if old.is_some() {
                    commands.entity(entity).remove::<ExposureView>();
                }
            }
        }
    }
}

#[derive(Resource)]
struct ExposureShader(Handle<Shader>);

#[derive(Debug, Hash, PartialEq, Eq, Clone, RenderLabel)]
pub(super) struct ExposureLabel;

#[derive(Resource)]
struct ExposurePipelines {
    meter_layout: BindGroupLayoutDescriptor,
    apply_layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    histogram: CachedComputePipelineId,
    resolve: CachedComputePipelineId,
    apply: CachedRenderPipelineId,
}

fn init_pipeline(
    mut commands: Commands,
    render_device: Res<RenderDevice>,
    fullscreen: Res<FullscreenShader>,
    shader: Res<ExposureShader>,
    pipeline_cache: Res<PipelineCache>,
) {
    let meter_layout = BindGroupLayoutDescriptor::new(
        "post_exposure_meter_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (
                // `textureLoad`, so the sample type is unfilterable and no sampler is bound.
                texture_2d(TextureSampleType::Float { filterable: false }),
                storage_buffer_sized(false, std::num::NonZeroU64::new(HISTOGRAM_BYTES)),
                uniform_buffer_sized(false, std::num::NonZeroU64::new(PARAMS_BYTES)),
                storage_buffer_sized(false, std::num::NonZeroU64::new(STATE_BYTES)),
            ),
        ),
    );
    let apply_layout = BindGroupLayoutDescriptor::new(
        "post_exposure_apply_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                storage_buffer_read_only_sized(false, std::num::NonZeroU64::new(STATE_BYTES)),
            ),
        ),
    );
    let sampler = render_device.create_sampler(&SamplerDescriptor {
        min_filter: FilterMode::Linear,
        mag_filter: FilterMode::Linear,
        address_mode_u: AddressMode::ClampToEdge,
        address_mode_v: AddressMode::ClampToEdge,
        ..default()
    });
    let compute = |label: &'static str, entry: &'static str| ComputePipelineDescriptor {
        label: Some(label.into()),
        layout: vec![meter_layout.clone()],
        push_constant_ranges: vec![],
        shader: shader.0.clone(),
        shader_defs: vec![],
        entry_point: Some(entry.into()),
        // The histogram's shared bins are zeroed by hand before the first barrier, and the
        // reduction's two arrays are written by every thread before they are read.
        zero_initialize_workgroup_memory: false,
    };
    commands.insert_resource(ExposurePipelines {
        histogram: pipeline_cache
            .queue_compute_pipeline(compute("post_exposure_histogram", "cs_histogram")),
        resolve: pipeline_cache
            .queue_compute_pipeline(compute("post_exposure_resolve", "cs_resolve")),
        apply: pipeline_cache.queue_render_pipeline(RenderPipelineDescriptor {
            label: Some("post_exposure_apply".into()),
            layout: vec![apply_layout.clone()],
            vertex: fullscreen.to_vertex_state(),
            fragment: Some(FragmentState {
                shader: shader.0.clone(),
                shader_defs: vec![],
                entry_point: Some("fs_apply".into()),
                targets: vec![Some(ColorTargetState {
                    format: ViewTarget::TEXTURE_FORMAT_HDR,
                    blend: None,
                    write_mask: ColorWrites::ALL,
                })],
            }),
            ..default()
        }),
        meter_layout,
        apply_layout,
        sampler,
    });
}

#[derive(Component)]
struct ExposureBuffers {
    histogram: Buffer,
    state: Buffer,
    params: Buffer,
    /// Dispatch extent of the histogram pass: the viewport at stride 2, in 16x16 groups.
    groups: UVec2,
}

fn prepare_buffers(
    mut commands: Commands,
    render_device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    time: Res<Time>,
    views: Query<(
        Entity,
        &ExtractedCamera,
        &ExposureView,
        Option<&ExposureBuffers>,
    )>,
) {
    for (entity, camera, view, old) in &views {
        let Some(size) = camera.physical_viewport_size else {
            continue;
        };
        // Stride 2, then 16x16 per group, rounded up so the right and bottom edges are metered.
        let sampled = UVec2::new(size.x.div_ceil(2), size.y.div_ceil(2));
        let groups = UVec2::new(sampled.x.div_ceil(16).max(1), sampled.y.div_ceil(16).max(1));
        let fresh = old.is_none();
        let buffers = match old {
            Some(existing) if existing.groups == groups => None,
            _ => {
                let make = |label: &'static str, size: u64, usage: BufferUsages| {
                    render_device.create_buffer(&BufferDescriptor {
                        label: Some(label),
                        size,
                        usage,
                        mapped_at_creation: false,
                    })
                };
                Some(ExposureBuffers {
                    // `COPY_DST` so the histogram starts zeroed; the resolve pass clears it after.
                    histogram: make(
                        "post_exposure_histogram",
                        HISTOGRAM_BYTES,
                        BufferUsages::STORAGE | BufferUsages::COPY_DST,
                    ),
                    state: make(
                        "post_exposure_state",
                        STATE_BYTES,
                        BufferUsages::STORAGE | BufferUsages::COPY_DST,
                    ),
                    params: make(
                        "post_exposure_params",
                        PARAMS_BYTES,
                        BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                    ),
                    groups,
                })
            }
        };
        // A new or resized state buffer holds garbage, so the first frame on it SNAPS to the
        // metered gain rather than smoothing up from whatever was there. That is also what makes
        // an offline capture reproducible.
        let snap = buffers.is_some() || fresh;
        let target = buffers.as_ref().map_or_else(
            || old.expect("either a fresh buffer set or an existing one"),
            |b| b,
        );
        if snap {
            queue.write_buffer(&target.state, 0, bytemuck::cast_slice(&[0.0f32; 4]));
        }
        let params: [f32; 8] = [
            view.ceiling,
            view.strength,
            time.delta_secs(),
            f32::from(u8::from(snap)),
            (groups.x * 16 * groups.y * 16) as f32,
            0.0,
            0.0,
            0.0,
        ];
        queue.write_buffer(&target.params, 0, bytemuck::cast_slice(&params));
        if snap {
            queue.write_buffer(&target.histogram, 0, &[0u8; HISTOGRAM_BYTES as usize]);
        }
        if let Some(buffers) = buffers {
            commands.entity(entity).insert(buffers);
        }
    }
}

#[derive(Default)]
struct ExposureNode;

impl ViewNode for ExposureNode {
    type ViewQuery = (
        &'static ViewTarget,
        &'static ExposureView,
        &'static ExposureBuffers,
    );

    fn run<'w>(
        &self,
        _graph: &mut RenderGraphContext,
        render_context: &mut RenderContext<'w>,
        (target, _view, buffers): QueryItem<'w, '_, Self::ViewQuery>,
        world: &'w World,
    ) -> Result<(), NodeRunError> {
        let pipelines = world.resource::<ExposurePipelines>();
        let cache = world.resource::<PipelineCache>();
        let (Some(histogram), Some(resolve), Some(apply)) = (
            cache.get_compute_pipeline(pipelines.histogram),
            cache.get_compute_pipeline(pipelines.resolve),
            cache.get_render_pipeline(pipelines.apply),
        ) else {
            return Ok(());
        };
        let device = render_context.render_device().clone();
        let meter_bind = device.create_bind_group(
            "post_exposure_meter",
            &cache.get_bind_group_layout(&pipelines.meter_layout),
            &BindGroupEntries::sequential((
                target.main_texture_view(),
                buffers.histogram.as_entire_binding(),
                buffers.params.as_entire_binding(),
                buffers.state.as_entire_binding(),
            )),
        );
        let diagnostics = render_context.diagnostic_recorder();
        {
            let mut pass =
                render_context
                    .command_encoder()
                    .begin_compute_pass(&ComputePassDescriptor {
                        label: Some("post_exposure_meter"),
                        timestamp_writes: None,
                    });
            pass.set_bind_group(0, &meter_bind, &[]);
            pass.set_pipeline(histogram);
            pass.dispatch_workgroups(buffers.groups.x, buffers.groups.y, 1);
            // One group of 256, one thread per bin: the reduce, the smooth and the clear.
            pass.set_pipeline(resolve);
            pass.dispatch_workgroups(1, 1, 1);
        }
        let output = target.post_process_write();
        let apply_bind = device.create_bind_group(
            "post_exposure_apply",
            &cache.get_bind_group_layout(&pipelines.apply_layout),
            &BindGroupEntries::sequential((
                output.source,
                &pipelines.sampler,
                buffers.state.as_entire_binding(),
            )),
        );
        let mut pass = render_context
            .command_encoder()
            .begin_render_pass(&RenderPassDescriptor {
                label: Some("post_exposure_apply"),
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
        let span = diagnostics.pass_span(&mut pass, "post_exposure_apply");
        pass.set_pipeline(apply);
        pass.set_bind_group(0, &apply_bind, &[]);
        pass.draw(0..3, 0..1);
        span.end(&mut pass);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ceilings are the feature's character, so they are stated here rather than inferred: a
    /// tier that could reach the metered gain for a dark interior (about 24x, measured) would
    /// render the room as daylight and erase it.
    #[test]
    fn neither_tier_can_turn_a_dark_room_into_daylight() {
        assert_eq!(TIER_CEILING, [2.0, 4.0]);
        for ceiling in TIER_CEILING {
            assert!(ceiling > 1.0, "a tier that cannot brighten is not a tier");
            assert!(
                ceiling < 8.0,
                "the inn kitchen meters to about 24x; a ceiling near it stops being a room"
            );
        }
    }

    /// MODERN (lighting): the apply is a plain exposure on scene light. The old 1.12 rule (never
    /// past 1.0, because bloom read anything above it as emissive) is gone with that bloom: bloom
    /// now spreads a share of all light, and `post/tone` rolls the highlights off afterwards. So
    /// the pass must not clamp, compress or set aside anything above 1.0.
    #[test]
    fn the_apply_is_a_plain_exposure_on_scene_light() {
        let src = include_str!("exposure.wgsl");
        let apply = src.split_once("fn fs_apply(").unwrap().1;
        assert!(
            apply.contains("srgb_to_linear(max(texel.rgb, vec3<f32>(0.0))) * gain"),
            "fs_apply must decode and multiply"
        );
        assert!(
            !apply.contains("vec3<f32>(1.0))") && !apply.contains("let over"),
            "fs_apply must not clamp or split off the light above 1.0"
        );
    }

    /// Metering sees the whole scene, so the window reaches well above white (2^4 = 16x).
    #[test]
    fn metering_sees_light_above_white() {
        let src = include_str!("exposure.wgsl");
        assert!(src.contains("const MAX_LOG_LUM: f32 = 4.0;"));
    }

    /// The buffers are sized by the shader's own declarations, and a mismatch is a validation
    /// error at pipeline creation rather than anything a test would otherwise see.
    #[test]
    fn the_buffer_sizes_match_the_shaders_declarations() {
        assert_eq!(HISTOGRAM_BYTES, 256 * 4, "256 bins of u32");
        assert_eq!(STATE_BYTES, 16, "one vec4<f32>");
        assert_eq!(PARAMS_BYTES, 32, "two vec4<f32>");
        let src = include_str!("exposure.wgsl");
        assert!(src.contains("array<atomic<u32>, 256>"));
        assert!(src.contains("@workgroup_size(256, 1, 1)"));
        assert!(src.contains("@workgroup_size(16, 16, 1)"));
    }
}
