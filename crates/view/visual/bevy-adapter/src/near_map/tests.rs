//! The surfaces' own lookup, run on a real graphics card against an edge at a known distance: the
//! edge comes out equally sharp however far away what casts it stands, and nothing standing farther up
//! the light changes it. Skipped where there is no graphics card.

use super::*;
use crate::near_slices;
use crate::near_slices::Quality;
use bevy::math::{Vec3, Vec4Swizzles};
use render_records::{CameraView, SkySource};
use wgpu::util::DeviceExt;

const HOOK: &str = include_str!("../../../../../benilla-assets/src/shaders/shadow_hook.wgsl");
const SCENE: &str = include_str!("../../../../../benilla-assets/src/shaders/scene.wgsl");
/// Points asked across the edge.
const POINTS: usize = 512;
/// How far to each side of the edge they reach, in texels.
const HALF: f32 = 6.0;
/// The farthest from the edge a point may be partly lit, in texels: the samples and the blend of each
/// reach 1.21, and the picture puts the edge within half a texel of its place.
const REACH: f32 = 1.75;
/// The most a point may be off the light the four samples let through.
const OFF: f32 = 0.03;
/// Where the farther thing begins, in texels from the edge on its lit side: past every texel the
/// points within [`NEAR`] read.
const GAP: f32 = 5.0;
const NEAR: f32 = 2.75;

/// What the depth pictures show: the ground at height 0, and a plate facing the body that stands
/// `away` from the ground at `spot` and ends on the line through it, on the `side` (1 or -1) it is.
/// It is a band 12 yards wide, so a picture read in the wrong place does not find it. With `farther`
/// above 0 a second plate stands that much farther up the light, `gap` past the first one's edge.
const PICTURE: &str = "
const BAND: f32 = 6.0;
struct Edge {
    spot: vec3<f32>, away: f32, half: f32, layer: u32, side: f32, farther: f32, gap: f32,
}
@group(0) @binding(0) var<uniform> edge: Edge;
@group(0) @binding(1) var<storage, read> shown: NearSlices;
@vertex fn vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.5, 1.0);
}
@fragment fn fragment(@builtin(position) at: vec4<f32>) -> @builtin(frag_depth) f32 {
    let s = shown.slices[edge.layer];
    let q = near_middle(s, floor(at.xy));
    // The point of the slice's own plane, then along the light to the ground.
    let w = s.across.xyz * (q.x - s.across.w) + s.along.xyz * (q.y - s.along.w)
        - s.toward.xyz * s.toward.w;
    var z = -w.y / s.toward.y;
    let spot = near_place(s, edge.spot);
    let past = edge.side * (q.x - spot.x);
    if (abs(q.y - spot.y) < BAND) {
        if (past < 0.0) { z = max(z, spot.z + edge.away); }
        if (edge.farther > 0.0 && past > edge.gap) { z = max(z, spot.z + edge.away + edge.farther); }
    }
    return clamp((z + s.radius) / (s.radius + s.reach), 0.0, 1.0);
}";

const ASK: &str = "
@group(0) @binding(2) var near_map: texture_depth_2d_array;
@group(0) @binding(3) var shadow_sampler: sampler_comparison;
@group(0) @binding(4) var<storage, read_write> lit: array<f32>;
@compute @workgroup_size(1) fn ask(@builtin(global_invocation_id) id: vec3<u32>) {
    // On the ground, `u` across the edge; every slice lies the same way across the light.
    let s = near_slices.slices[edge.layer];
    let u = (f32(id.x) / f32(arrayLength(&lit) - 1u) * 2.0 - 1.0) * edge.half;
    let p = edge.spot + s.across.xyz * u - s.toward.xyz * (s.across.y * u / s.toward.y);
    lit[id.x] = near_lit(edge.layer, p, vec3<f32>(0.0, 1.0, 0.0));
}";

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Edge {
    spot: [f32; 3],
    away: f32,
    half: f32,
    layer: u32,
    side: f32,
    farther: f32,
    gap: f32,
    unused: [f32; 3],
}

/// How much of the light a point `u` texels past an edge gets, the edge lying along the picture's grid:
/// one of the four samples stands 0.71 texels nearer it, one as much farther, two beside the point, and
/// each blends over one texel.
fn due(u: f32) -> f32 {
    let r = std::f32::consts::FRAC_1_SQRT_2;
    let one = |off: f32| (u + off + 0.5).clamp(0.0, 1.0);
    0.25 * (one(-r) + 2.0 * one(0.0) + one(r))
}

/// The lookup as the surfaces have it, with this test's own bindings.
fn lookup() -> String {
    let hook: String = (HOOK.lines())
        .filter(|l| !l.starts_with('#'))
        .flat_map(|l| [l, "\n"])
        .collect();
    let hook = format!("{}\n{}", sway_law(), hook.replace("wind_hook::", ""));
    let function = |name: &str| {
        let from = SCENE.find(&format!("fn {name}(")).expect("the lookup");
        let to = from + SCENE[from..].find("\n}\n").expect("its end") + 3;
        SCENE[from..to].replace("shadow_hook::", "")
    };
    format!(
        "{hook}\n{}\n{}",
        function("near_layer"),
        function("near_lit")
    )
}

#[test]
fn an_edge_is_as_sharp_whatever_stands_in_the_light() {
    let Some((device, queue)) = crate::picker::tests::gpu() else {
        eprintln!("skipped: no graphics card");
        return;
    };
    let module = |label, code: String| {
        device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(label),
            source: wgpu::ShaderSource::Wgsl(code.into()),
        })
    };
    let lookup = lookup();
    let hook: String = (HOOK.lines())
        .filter(|l| !l.starts_with('#'))
        .flat_map(|l| [l, "\n"])
        .collect();
    let hook = format!("{}\n{}", sway_law(), hook.replace("wind_hook::", ""));
    let picture = module("picture", format!("{hook}\n{PICTURE}"));
    let bindings = PICTURE
        .split_once("@vertex")
        .expect("the bindings")
        .0
        .replace("shown", "near_slices");
    let ask = module("ask", format!("{bindings}\n{ASK}\n{lookup}"));
    let draw = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: None,
        layout: None,
        vertex: wgpu::VertexState {
            module: &picture,
            entry_point: None,
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: Default::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: FORMAT,
            depth_write_enabled: true,
            depth_compare: wgpu::CompareFunction::Always,
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &picture,
            entry_point: None,
            compilation_options: Default::default(),
            targets: &[],
        }),
        multiview: None,
        cache: None,
    });
    let run = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &ask,
        entry_point: None,
        compilation_options: Default::default(),
        cache: None,
    });
    let map = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: near_slices::PICTURE_TEXELS as u32,
            height: near_slices::PICTURE_TEXELS as u32,
            depth_or_array_layers: SLICES as u32,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let layers = map.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    });
    let compare = device.create_sampler(&wgpu::SamplerDescriptor {
        compare: Some(wgpu::CompareFunction::GreaterEqual),
        ..Default::default()
    });
    let buffer = |bytes: &[u8], usage| {
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytes,
            usage,
        })
    };

    // A slanted sun and a wide lens; then our default lens (45 degrees) under a sun nearly overhead,
    // where the near slices are small and the far ones leave out the ground close to the camera.
    let cases = [
        (
            Vec3::new(0.5, 0.6, 0.4),
            0.9,
            6.0,
            [[1.0, 0.0, -9.0], [5.0, 0.0, -60.0], [3.0, 0.0, -60.0]],
        ),
        (
            Vec3::new(0.05, 1.0, 0.03),
            std::f32::consts::FRAC_PI_4,
            2.0,
            [[0.5, 0.0, -3.0], [1.0, 0.0, -10.0], [2.0, 0.0, -25.0]],
        ),
    ];
    let mut wrong = Vec::new();
    for (toward, lens, height, spots) in cases {
        let sun = SkySource {
            direction: toward.normalize().to_array(),
            angular_size: 0.5,
            ..Default::default()
        };
        let toward = Vec3::from_array(sun.direction);
        let view = CameraView {
            position: [0.0, height, 0.0],
            forward: [0.0, 0.0, -1.0],
            up: [0.0, 1.0, 0.0],
            vertical_fov: lens,
            aspect: 1.78,
            near: 0.1,
            view_distance: 350.0,
            ..Default::default()
        };
        for level in 0..3 {
            let quality = Quality::of(level);
            // By the view's own slices, then in the close-up around the nearest spot.
            let close = (spots[0], 6.0);
            let asked = spots.map(|s| (s, 0.0)).into_iter().chain([close]);
            for (spot, subject_reach) in asked {
                let view = CameraView {
                    subject: spot,
                    subject_reach,
                    ..view
                };
                let slices = near_slices::fit(
                    &view,
                    toward,
                    &near_slices::Extent::about(&view),
                    quality.texels,
                );
                let shown = Shown::new(
                    slices,
                    view.position,
                    Body::Sun,
                    quality,
                    WindState::default(),
                );
                let shown = buffer(bytemuck::bytes_of(&shown), wgpu::BufferUsages::STORAGE);
                let (layer, first) = (slices.iter().enumerate())
                    .find(|(_, s)| {
                        s.rows.iter().all(|r| {
                            let r = bevy::math::Vec4::from_array(*r);
                            (r.xyz().dot(Vec3::from_array(spot)) + r.w).abs() < s.radius * 0.9
                        })
                    })
                    .expect("a slice");
                let used = quality.texels * (1.0 + near_slices::MARGIN);
                // How much of the light each point gets, with the plates as `edge` has them.
                let ask = |side: f32, away: f32, farther: f32| -> Vec<f32> {
                    let edge = buffer(
                        bytemuck::bytes_of(&Edge {
                            spot,
                            away,
                            half: HALF * first.texel,
                            layer: layer as u32,
                            side,
                            farther,
                            gap: GAP * first.texel,
                            unused: [0.0; 3],
                        }),
                        wgpu::BufferUsages::UNIFORM,
                    );
                    let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
                    let mut encoder = device.create_command_encoder(&Default::default());
                    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: None,
                        layout: &draw.get_bind_group_layout(0),
                        entries: &[
                            entry(0, edge.as_entire_binding()),
                            entry(1, shown.as_entire_binding()),
                        ],
                    });
                    {
                        let target = layer_view(&map, layer as u32);
                        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                            depth_stencil_attachment: Some(
                                wgpu::RenderPassDepthStencilAttachment {
                                    view: &target,
                                    depth_ops: Some(wgpu::Operations {
                                        load: wgpu::LoadOp::Clear(0.0),
                                        store: wgpu::StoreOp::Store,
                                    }),
                                    stencil_ops: None,
                                },
                            ),
                            ..Default::default()
                        });
                        pass.set_viewport(0.0, 0.0, used, used, 0.0, 1.0);
                        pass.set_pipeline(&draw);
                        pass.set_bind_group(0, &group, &[]);
                        pass.draw(0..3, 0..1);
                    }
                    let size = (POINTS * 4) as u64;
                    let made = |usage| {
                        device.create_buffer(&wgpu::BufferDescriptor {
                            label: None,
                            size,
                            usage,
                            mapped_at_creation: false,
                        })
                    };
                    let out = made(wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
                    let back = made(wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
                    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: None,
                        layout: &run.get_bind_group_layout(0),
                        entries: &[
                            entry(0, edge.as_entire_binding()),
                            entry(1, shown.as_entire_binding()),
                            entry(2, wgpu::BindingResource::TextureView(&layers)),
                            entry(3, wgpu::BindingResource::Sampler(&compare)),
                            entry(4, out.as_entire_binding()),
                        ],
                    });
                    {
                        let mut pass = encoder.begin_compute_pass(&Default::default());
                        pass.set_pipeline(&run);
                        pass.set_bind_group(0, &group, &[]);
                        pass.dispatch_workgroups(POINTS as u32, 1, 1);
                    }
                    encoder.copy_buffer_to_buffer(&out, 0, &back, 0, size);
                    queue.submit([encoder.finish()]);
                    back.slice(..)
                        .map_async(wgpu::MapMode::Read, |r| r.unwrap());
                    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
                    let lit = bytemuck::cast_slice(&back.slice(..).get_mapped_range()).to_vec();
                    lit
                };
                // Where each point is, in texels from the edge.
                let across = |i: usize| (i as f32 / (POINTS - 1) as f32 * 2.0 - 1.0) * HALF;
                for side in [1.0f32, -1.0] {
                    let near = ask(side, 2.0, 0.0);
                    for away in [2.0f32, 15.0, 90.0, 350.0] {
                        let lit = ask(side, away, 0.0);
                        // Past the edge's reach a point is wholly in shadow or wholly lit.
                        let blurred = (lit.iter().enumerate())
                            .filter(|(i, l)| {
                                let u = side * across(*i);
                                let due = if u < 0.0 { 0.0 } else { 1.0 };
                                u.abs() > REACH && (**l - due).abs() > 1e-3
                            })
                            .count();
                        let off = |with: &[f32], within: f32| {
                            (lit.iter().zip(with).enumerate())
                                .filter(|(i, _)| across(*i).abs() <= within)
                                .map(|(_, (a, b))| (a - b).abs())
                                .fold(0.0f32, f32::max)
                        };
                        // The picture's edge is where as much is lit as if it were a clean cut there;
                        // about it, each point gets what the four samples make of it.
                        let step = 2.0 * HALF / (POINTS - 1) as f32;
                        let edge = HALF - lit.iter().sum::<f32>() * step + 0.5 * step;
                        let shape = (lit.iter().enumerate())
                            .map(|(i, l)| (l - due(side * across(i) - edge)).abs())
                            .fold(0.0f32, f32::max);
                        let by_distance = off(&near, HALF);
                        let by_another = off(&ask(side, away, 100.0), NEAR);
                        if blurred > 0 || shape > OFF || by_distance > 1e-3 || by_another > 1e-3 {
                            wrong.push(format!(
                                "lens {lens:.2}, level {level}, {spot:?} in slice {layer}, side {side}, \
                                 {away} yd away: {blurred} points blurred, {shape:.3} off the samples, off by {by_distance:.3} for its \
                                 distance, by {by_another:.3} for a thing farther up the light"
                            ));
                        }
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
