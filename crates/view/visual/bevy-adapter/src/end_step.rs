//! The end of a picture's light (docs/architecture/picture-in-light.md).
//!
//! Everything that draws the world stores light. For each camera that carries [`EndStep`], this turns
//! the finished picture's light into screen brightness, once and nowhere else: exposure, tone curve,
//! conversion (`end_step.wgsl`). In front of it, for a camera that also carries [`Metered`], the
//! exposure meter measures how bright the picture is (`exposure_meter.wgsl`).

use bevy::core_pipeline::core_3d::graph::{Core3d, Node3d};
use bevy::ecs::query::QueryItem;
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::render_graph::{
    NodeRunError, RenderGraph, RenderGraphContext, RenderGraphExt, RenderLabel, ViewNode,
    ViewNodeRunner,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue};
use bevy::render::sync_world::RenderEntity;
use bevy::render::view::ViewTarget;
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderStartup, RenderSystems};
use render_records::{Exposure, ToneCurve};
use wgpu::util::DeviceExt;

use crate::SceneLight;

/// A camera whose picture ends as screen brightness. One without it keeps its light: what the water
/// reflects, for one, is lit again where it is seen.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct EndStep;

/// A camera whose exposure follows how bright its picture is, by the record's [`Exposure`]. The
/// others show their light as it is.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct Metered;

/// The end step's place in a camera's frame. What adds light to the picture goes in front of it, what
/// works on screen brightness behind it; a plugin orders itself by it at its `finish`, after ours.
#[derive(Debug, Hash, PartialEq, Eq, Clone, RenderLabel)]
pub struct EndStepLabel;

/// Adds the end step to every camera's frame. A program without a graphics card has none.
pub(crate) fn build(app: &mut App) {
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
        return;
    };
    let graph = render_app.world().get_resource::<RenderGraph>();
    if graph.is_none_or(|g| g.get_sub_graph(Core3d).is_none()) {
        return;
    }
    render_app
        .init_resource::<Wanted>()
        .add_systems(RenderStartup, make_programs)
        .add_systems(ExtractSchedule, take_wanted)
        .add_systems(Render, prepare.in_set(RenderSystems::PrepareResources))
        .add_render_graph_node::<ViewNodeRunner<EndStepNode>>(Core3d, EndStepLabel)
        .add_render_graph_edges(
            Core3d,
            (
                Node3d::StartMainPassPostProcessing,
                EndStepLabel,
                Node3d::Tonemapping,
            ),
        );
}

fn make_programs(mut commands: Commands, device: Res<RenderDevice>) {
    commands.insert_resource(Programs::new(device.wgpu_device()));
}

/// What the frame's record asks of the end step.
#[derive(Resource, Clone, Copy, Default)]
struct Wanted {
    exposure: Exposure,
    curve: ToneCurve,
}

/// A camera in the render world that ends in screen brightness.
#[derive(Component)]
struct Ends {
    metered: bool,
}

/// The cameras whose picture ends in screen brightness.
type Ending = (With<Camera>, With<EndStep>);

fn take_wanted(
    mut commands: Commands,
    mut wanted: ResMut<Wanted>,
    scene: Extract<Res<SceneLight>>,
    cameras: Extract<Query<(RenderEntity, Has<Metered>), Ending>>,
) {
    *wanted = Wanted {
        exposure: scene.frame.exposure,
        curve: scene.frame.tone_curve,
    };
    for (camera, metered) in &cameras {
        commands.entity(camera).insert(Ends { metered });
    }
}

/// `end_step.wgsl`'s `Look`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Look {
    mid_grey: [f32; 2],
    curve: u32,
    /// 1: something else is drawn behind the picture, by its alpha.
    see_through: u32,
}

/// `exposure_meter.wgsl`'s `Ask`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Ask {
    most: f32,
    strength: f32,
    seconds: f32,
    first: f32,
}

#[derive(Resource)]
struct Programs {
    count: wgpu::ComputePipeline,
    settle: wgpu::ComputePipeline,
    meter_layout: wgpu::BindGroupLayout,
    end_step: wgpu::RenderPipeline,
    mid_grey: [f32; 2],
    /// The look of the world's camera, and of one the interface draws over something else.
    world_look: wgpu::Buffer,
    pane_look: wgpu::Buffer,
    /// The multiplier of a camera without a meter: 1.
    unmetered: wgpu::Buffer,
}

impl Programs {
    fn new(device: &wgpu::Device) -> Self {
        let shader = |label, text: &'static str| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(text.into()),
            })
        };
        let (meter, end) = (
            shader("exposure_meter", include_str!("exposure_meter.wgsl")),
            shader("end_step", include_str!("end_step.wgsl")),
        );
        // Both of the meter's steps are given the same four things.
        let given = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty,
            count: None,
        };
        let memory = |ty| wgpu::BindingType::Buffer {
            ty,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let kept = memory(wgpu::BufferBindingType::Storage { read_only: false });
        let meter_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("exposure_meter"),
            entries: &[
                given(
                    0,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                given(1, kept),
                given(2, memory(wgpu::BufferBindingType::Uniform)),
                given(3, kept),
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("exposure_meter"),
            bind_group_layouts: &[&meter_layout],
            push_constant_ranges: &[],
        });
        let step = |name: &'static str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(name),
                layout: Some(&layout),
                module: &meter,
                entry_point: Some(name),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let look = |label| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: std::mem::size_of::<Look>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        Self {
            count: step("count"),
            settle: step("settle"),
            meter_layout,
            end_step: device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("end_step"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &end,
                    entry_point: Some("vertex"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &end,
                    entry_point: Some("end_step"),
                    compilation_options: Default::default(),
                    targets: &[Some(ViewTarget::TEXTURE_FORMAT_HDR.into())],
                }),
                multiview: None,
                cache: None,
            }),
            mid_grey: [ToneCurve::Aces, ToneCurve::Agx].map(mid_grey_exposure),
            world_look: look("end_step_world_look"),
            pane_look: look("end_step_pane_look"),
            unmetered: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("end_step_unmetered"),
                contents: bytemuck::cast_slice(&[1.0_f32, 0.0, 0.0, 0.0]),
                usage: wgpu::BufferUsages::UNIFORM,
            }),
        }
    }
}

/// One camera's meter: its bins, its multiplier (kept from frame to frame) and what it is asked.
#[derive(Component)]
struct ViewMeter {
    bins: wgpu::Buffer,
    metered: wgpu::Buffer,
    ask: wgpu::Buffer,
}

impl ViewMeter {
    fn new(device: &wgpu::Device) -> Self {
        // New memory on the graphics card is zero, so the bins start empty.
        let memory = |label, size, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        use wgpu::BufferUsages as Use;
        Self {
            bins: memory("exposure_meter_bins", 256 * 4, Use::STORAGE),
            metered: memory("exposure_metered", 16, Use::STORAGE | Use::UNIFORM),
            ask: memory(
                "exposure_meter_ask",
                std::mem::size_of::<Ask>() as u64,
                Use::UNIFORM | Use::COPY_DST,
            ),
        }
    }
}

fn prepare(
    mut commands: Commands,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    time: Res<Time>,
    programs: Res<Programs>,
    wanted: Res<Wanted>,
    views: Query<(Entity, &Ends, Option<&ViewMeter>), With<ExtractedCamera>>,
) {
    let look = |see_through: u32| Look {
        mid_grey: programs.mid_grey,
        curve: match wanted.curve {
            ToneCurve::Aces => 0,
            ToneCurve::Agx => 1,
        },
        see_through,
    };
    // The world fills its picture; the interface draws the other pictures over what is behind them.
    for (buffer, look) in [
        (&programs.world_look, look(0)),
        (&programs.pane_look, look(1)),
    ] {
        queue.write_buffer(buffer, 0, bytemuck::bytes_of(&look));
    }
    let brightens = wanted.exposure.most > 1.0 && wanted.exposure.strength > 0.0;
    for (view, ends, old) in &views {
        if !(ends.metered && brightens) {
            if old.is_some() {
                commands.entity(view).remove::<ViewMeter>();
            }
            continue;
        }
        let ask = |first: bool| Ask {
            most: wanted.exposure.most,
            strength: wanted.exposure.strength,
            seconds: time.delta_secs(),
            first: f32::from(u8::from(first)),
        };
        if let Some(meter) = old {
            queue.write_buffer(&meter.ask, 0, bytemuck::bytes_of(&ask(false)));
        } else {
            let meter = ViewMeter::new(device.wgpu_device());
            queue.write_buffer(&meter.ask, 0, bytemuck::bytes_of(&ask(true)));
            commands.entity(view).insert(meter);
        }
    }
}

#[derive(Default)]
struct EndStepNode;

impl ViewNode for EndStepNode {
    type ViewQuery = (
        &'static ViewTarget,
        &'static Ends,
        Option<&'static ViewMeter>,
    );

    fn run<'w>(
        &self,
        _graph: &mut RenderGraphContext,
        context: &mut RenderContext<'w>,
        (target, ends, meter): QueryItem<'w, '_, Self::ViewQuery>,
        world: &'w World,
    ) -> Result<(), NodeRunError> {
        let programs = world.resource::<Programs>();
        let device = context.render_device().wgpu_device().clone();
        let timer = context.diagnostic_recorder();
        let given = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        if let Some(meter) = meter {
            let picture = target.main_texture_view();
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("exposure_meter"),
                layout: &programs.meter_layout,
                entries: &[
                    given(0, wgpu::BindingResource::TextureView(picture)),
                    given(1, meter.bins.as_entire_binding()),
                    given(2, meter.ask.as_entire_binding()),
                    given(3, meter.metered.as_entire_binding()),
                ],
            });
            // Every second pixel each way, in groups of 16.
            let size = target.main_texture().size();
            let encoder = context.command_encoder();
            let span = timer.time_span(encoder, "exposure_meter");
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("exposure_meter"),
                    timestamp_writes: None,
                });
                pass.set_bind_group(0, &group, &[]);
                pass.set_pipeline(&programs.count);
                pass.dispatch_workgroups(size.width.div_ceil(32), size.height.div_ceil(32), 1);
                pass.set_pipeline(&programs.settle);
                pass.dispatch_workgroups(1, 1, 1);
            }
            span.end(encoder);
        }
        let metered = meter.map_or(&programs.unmetered, |m| &m.metered);
        let look = if ends.metered {
            &programs.world_look
        } else {
            &programs.pane_look
        };
        let flip = target.post_process_write();
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("end_step"),
            layout: &programs.end_step.get_bind_group_layout(0),
            entries: &[
                given(0, wgpu::BindingResource::TextureView(flip.source)),
                given(1, look.as_entire_binding()),
                given(2, metered.as_entire_binding()),
            ],
        });
        let encoder = context.command_encoder();
        let span = timer.time_span(encoder, "end_step");
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("end_step"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: flip.destination,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations::default(),
                })],
                ..Default::default()
            });
            pass.set_pipeline(&programs.end_step);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }
        span.end(encoder);
        Ok(())
    }
}

/// `curve` on a grey light, linear in and out: `end_step.wgsl`'s maths where all three channels are
/// the same (AgX's two matrices keep grey grey to within 0.02 %).
fn on_grey(curve: ToneCurve, x: f32) -> f32 {
    match curve {
        ToneCurve::Aces => {
            ((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14)).clamp(0.0, 1.0)
        }
        ToneCurve::Agx => {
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

/// The exposure under which mid-grey (0.18) stays mid-grey, so a curve reshapes the shadows and the
/// highlights and leaves the middle where it is.
fn mid_grey_exposure(curve: ToneCurve) -> f32 {
    const GREY: f32 = 0.18;
    let (mut low, mut high) = (0.05_f32, 20.0_f32);
    for _ in 0..60 {
        let middle = (low * high).sqrt();
        if on_grey(curve, GREY * middle) < GREY {
            low = middle;
        } else {
            high = middle;
        }
    }
    (low * high).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    const CURVES: [ToneCurve; 2] = [ToneCurve::Aces, ToneCurve::Agx];

    #[test]
    fn each_curve_leaves_mid_grey_where_it_is() {
        for curve in CURVES {
            let out = on_grey(curve, 0.18 * mid_grey_exposure(curve));
            assert!((out - 0.18).abs() < 1e-4, "{curve:?} gives {out}");
        }
    }

    /// Light brighter than white rolls off instead of being cut, and no curve ever falls.
    #[test]
    fn the_curves_rise_and_roll_off_above_white() {
        for curve in CURVES {
            let k = mid_grey_exposure(curve);
            let mut last = 0.0;
            for i in 1..=400 {
                let y = on_grey(curve, i as f32 * 0.02 * k);
                assert!(y >= last - 1e-6, "{curve:?} falls at step {i}");
                last = y;
            }
            assert!(
                on_grey(curve, k) < on_grey(curve, 4.0 * k),
                "{curve:?} is flat above white"
            );
        }
    }

    /// The one place light becomes screen brightness is the end step's exit.
    #[test]
    fn the_end_step_converts_once_and_the_meter_never() {
        let end = include_str!("end_step.wgsl");
        assert_eq!(
            end.matches("return light_to_screen(").count(),
            2,
            "one per curve"
        );
        assert!(!include_str!("exposure_meter.wgsl").contains("2.4"));
    }

    /// A pixel a surface covers in part shows that share of what the whole surface shows; light that
    /// covers nothing (a glow) shows as it does anywhere; the world's picture is never see-through.
    #[test]
    fn a_part_covered_pixel_shows_its_share_of_the_surface() {
        let Some((device, queue)) = crate::picker::tests::gpu() else {
            eprintln!("skipped: no graphics card");
            return;
        };
        let programs = Programs::new(&device);
        let surface = [0.9_f32, 0.3, 0.05];
        let mut pixels = vec![[surface[0], surface[1], surface[2], 1.0]];
        let shares = [0.75_f32, 0.5, 0.25, 0.05];
        pixels.extend(shares.map(|a| [surface[0] * a, surface[1] * a, surface[2] * a, a]));
        pixels.extend([[0.4, 0.2, 0.1, 0.0], [0.4, 0.2, 0.1, 1.0], [0.0; 4]]);
        for curve in 0..2 {
            let see = |see_through| shown(&device, &queue, &programs, curve, see_through, &pixels);
            let pane = see(1);
            for (i, a) in shares.iter().enumerate() {
                for (is, whole) in pane[1 + i].iter().zip(pane[0]).take(3) {
                    let due = a * whole;
                    assert!(
                        (is - due).abs() < 2e-3,
                        "curve {curve}, {a} covered: {is}, not {due}"
                    );
                }
                assert!((pane[1 + i][3] - a).abs() < 1e-3);
            }
            assert_eq!(pane[5][..3], pane[6][..3], "a glow over nothing");
            assert!(
                pane[7].iter().all(|c| c.abs() < 2e-3),
                "nothing shows nothing"
            );
            // The world's alpha says nothing: the same light looks the same.
            let world = see(0);
            assert_eq!(world[5][..3], world[6][..3]);
            assert_eq!(world[6], pane[6]);
        }
    }

    /// What the end step shows for a row of pixels, on the graphics card.
    fn shown(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        programs: &Programs,
        curve: u32,
        see_through: u32,
        pixels: &[[f32; 4]],
    ) -> Vec<[f32; 4]> {
        let size = wgpu::Extent3d {
            width: pixels.len() as u32,
            height: 1,
            depth_or_array_layers: 1,
        };
        let picture = |format, usage| wgpu::TextureDescriptor {
            label: None,
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        };
        use wgpu::TextureUsages as Use;
        let light = device.create_texture_with_data(
            queue,
            &picture(wgpu::TextureFormat::Rgba32Float, Use::TEXTURE_BINDING),
            wgpu::util::TextureDataOrder::LayerMajor,
            bytemuck::cast_slice(pixels),
        );
        let screen = device.create_texture(&picture(
            ViewTarget::TEXTURE_FORMAT_HDR,
            Use::RENDER_ATTACHMENT | Use::COPY_SRC,
        ));
        queue.write_buffer(
            &programs.pane_look,
            0,
            bytemuck::bytes_of(&Look {
                mid_grey: programs.mid_grey,
                curve,
                see_through,
            }),
        );
        let (light, target) = (
            light.create_view(&Default::default()),
            screen.create_view(&Default::default()),
        );
        let given = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &programs.end_step.get_bind_group_layout(0),
            entries: &[
                given(0, wgpu::BindingResource::TextureView(&light)),
                given(1, programs.pane_look.as_entire_binding()),
                given(2, programs.unmetered.as_entire_binding()),
            ],
        });
        let read = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 256,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations::default(),
                })],
                ..Default::default()
            });
            pass.set_pipeline(&programs.end_step);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }
        encoder.copy_texture_to_buffer(
            screen.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &read,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(256),
                    rows_per_image: None,
                },
            },
            size,
        );
        queue.submit([encoder.finish()]);
        read.slice(..)
            .map_async(wgpu::MapMode::Read, |r| r.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        // The picture holds 16-bit floats, none of them negative here.
        let float = |b: u16| {
            let (power, part) = (i32::from(b >> 10), f32::from(b & 0x3ff) / 1024.0);
            if power == 0 {
                part * 2.0_f32.powi(-14)
            } else {
                (1.0 + part) * 2.0_f32.powi(power - 15)
            }
        };
        let bytes = read.slice(..).get_mapped_range();
        bytemuck::cast_slice::<u8, [u16; 4]>(&bytes)[..pixels.len()]
            .iter()
            .map(|p| p.map(float))
            .collect()
    }
}
