//! The surfaces' own lookup, run on a real graphics card against an edge at a known distance: how
//! soft the edge comes out must be the body's width at that distance, whatever the quality and
//! whichever slice is read. Skipped where there is no graphics card.

use super::*;
use crate::near_slices;
use crate::near_slices::Quality;
use bevy::math::{Vec3, Vec4Swizzles};
use render_records::CameraView;
use wgpu::util::DeviceExt;

const HOOK: &str = include_str!("../../../../../benilla-assets/src/shaders/shadow_hook.wgsl");
const SCENE: &str = include_str!("../../../../../benilla-assets/src/shaders/scene.wgsl");
/// Points asked across the edge.
const POINTS: usize = 512;

/// What the depth pictures show: the ground at height 0, and a plate facing the body that stands
/// `away` from the ground at `spot` and ends on the line through it.
const PICTURE: &str = "
struct Edge { spot: vec3<f32>, away: f32, half: f32, layer: u32, texels: f32, unused: f32 }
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
    if (q.x < spot.x) { z = max(z, spot.z + edge.away); }
    return clamp((z + s.radius) / (s.radius + s.reach), 0.0, 1.0);
}";

const ASK: &str = "
@group(0) @binding(2) var near_map: texture_depth_2d_array;
@group(0) @binding(3) var shadow_sampler: sampler_comparison;
@group(0) @binding(4) var<storage, read_write> lit: array<f32>;
@compute @workgroup_size(1) fn ask(@builtin(global_invocation_id) id: vec3<u32>) {
    let s = near_slices.slices[0];
    // On the ground, `u` across the edge.
    let u = (f32(id.x) / f32(arrayLength(&lit) - 1u) * 2.0 - 1.0) * edge.half;
    let p = edge.spot + s.across.xyz * u - s.toward.xyz * (s.across.y * u / s.toward.y);
    var first = 0u;
    while (near_edge(near_slices.slices[first], near_place(near_slices.slices[first], p)) >= 1.0) {
        first += 1u;
    }
    lit[id.x] = near_lit(first, p, vec3<f32>(0.0, 1.0, 0.0));
}";

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Edge {
    spot: [f32; 3],
    away: f32,
    half: f32,
    layer: u32,
    texels: f32,
    unused: f32,
}

/// The lookup as the surfaces have it, with this test's own bindings.
fn lookup() -> String {
    let hook = HOOK.split_once('\n').expect("the import path").1;
    let from = SCENE.find("fn near_lit(").expect("the lookup");
    let to = from + SCENE[from..].find("\n}\n").expect("its end") + 3;
    format!("{hook}\n{}", SCENE[from..to].replace("shadow_hook::", ""))
}

/// How soft the edge comes out: the radius of the disc that would blur it so (yards).
fn softness(lit: &[f32], half: f32) -> f32 {
    let step = 2.0 * half / (lit.len() - 1) as f32;
    let (mut sum, mut mean, mut square) = (0.0, 0.0, 0.0);
    for (i, w) in lit.windows(2).enumerate() {
        let (u, d) = ((i as f32 + 0.5) * step - half, w[1] - w[0]);
        sum += d;
        mean += d * u;
        square += d * u * u;
    }
    assert!(
        (sum - 1.0).abs() < 0.01,
        "dark to lit across the edge: {sum}"
    );
    mean /= sum;
    // Seen from its side, a disc of radius r spreads r / 2 about its middle.
    2.0 * (square / sum - mean * mean).max(0.0).sqrt()
}

#[test]
fn an_edge_is_as_soft_as_the_body_is_wide_at_its_distance() {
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
    let hook = HOOK.split_once('\n').expect("the import path").1;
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
        mip_level_count: near_slices::LEVELS,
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
    let pyramid = Pyramid::new(&device);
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

    let sun = SkySource {
        direction: Vec3::new(0.5, 0.6, 0.4).normalize().to_array(),
        angular_size: 0.5,
        ..Default::default()
    };
    let toward = Vec3::from_array(sun.direction);
    let view = CameraView {
        position: [0.0, 6.0, 0.0],
        forward: [0.0, 0.0, -1.0],
        up: [0.0, 1.0, 0.0],
        vertical_fov: 0.9,
        aspect: 1.78,
        near: 0.1,
        view_distance: 350.0,
    };
    let mut wrong = Vec::new();
    for level in 0..3 {
        let quality = Quality::of(level);
        let slices = near_slices::fit(&view, toward, quality.texels);
        let shown = Shown::new(slices, view.position, Body::Sun, &sun, quality);
        let shown = buffer(bytemuck::bytes_of(&shown), wgpu::BufferUsages::STORAGE);
        for spot in [[1.0, 0.0, -9.0], [5.0, 0.0, -60.0]] {
            for away in [2.0f32, 15.0, 40.0, 90.0, 200.0, 350.0, 600.0] {
                let due = (sun.angular_size * 0.5).to_radians().tan() * away;
                let first = slices
                    .iter()
                    .find(|s| {
                        s.rows.iter().all(|r| {
                            let r = bevy::math::Vec4::from_array(*r);
                            (r.xyz().dot(Vec3::from_array(spot)) + r.w).abs() < s.radius * 0.9
                        })
                    })
                    .expect("a slice");
                let half = 2.5 * due + 6.0 * first.texel;
                let edge = |layer| Edge {
                    spot,
                    away,
                    half,
                    layer,
                    texels: quality.texels,
                    unused: 0.0,
                };
                let mut encoder = device.create_command_encoder(&Default::default());
                for layer in 0..SLICES as u32 {
                    let here = buffer(
                        bytemuck::bytes_of(&edge(layer)),
                        wgpu::BufferUsages::UNIFORM,
                    );
                    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: None,
                        layout: &draw.get_bind_group_layout(0),
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: here.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: shown.as_entire_binding(),
                            },
                        ],
                    });
                    let target = level_view(&map, layer, 0);
                    let used = quality.texels * (1.0 + near_slices::MARGIN);
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                            view: &target,
                            depth_ops: Some(wgpu::Operations {
                                load: wgpu::LoadOp::Clear(0.0),
                                store: wgpu::StoreOp::Store,
                            }),
                            stencil_ops: None,
                        }),
                        ..Default::default()
                    });
                    pass.set_viewport(0.0, 0.0, used, used, 0.0, 1.0);
                    pass.set_pipeline(&draw);
                    pass.set_bind_group(0, &group, &[]);
                    pass.draw(0..3, 0..1);
                    drop(pass);
                    pyramid.encode(&map, layer, used, &device, &mut encoder);
                }
                let here = buffer(bytemuck::bytes_of(&edge(0)), wgpu::BufferUsages::UNIFORM);
                let size = (POINTS * 4) as u64;
                let out = device.create_buffer(&wgpu::BufferDescriptor {
                    label: None,
                    size,
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
                    mapped_at_creation: false,
                });
                let back = device.create_buffer(&wgpu::BufferDescriptor {
                    label: None,
                    size,
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout: &run.get_bind_group_layout(0),
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: here.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: shown.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(&layers),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::Sampler(&compare),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: out.as_entire_binding(),
                        },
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
                let lit: Vec<f32> =
                    bytemuck::cast_slice(&back.slice(..).get_mapped_range()).to_vec();
                let got = softness(&lit, half);
                // The picture's own grain: a texel where the edge is finer, some of one elsewhere.
                let grain = first.texel * 1.5;
                let ok = (got - due).abs() <= 0.2 * due + grain;
                println!(
                    "level {level}, {:>3} yd out, edge {away:>3} yd away: due {due:.3}, got {got:.3}, texel {:.3}{}",
                    -spot[2], first.texel, if ok { "" } else { "  WRONG" }
                );
                if !ok {
                    wrong.push((level, spot, away, due, got));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}
