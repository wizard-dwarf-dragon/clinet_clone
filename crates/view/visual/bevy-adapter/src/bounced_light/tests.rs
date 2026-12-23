//! The light grid against what physics says it must be, on a real graphics card. Skipped where there is
//! none.

use bevy::math::{Mat3, Vec4};
use render_records::{CameraView, MaterialData, Placement};

use super::*;
use crate::picker::ray_world::tests::{Stage, MIDDLE};

const FRAME: f32 = 1.0 / 60.0;

/// A face asked for its light: where, and which way it looks.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Face {
    at: [f32; 4],
    normal: [f32; 4],
}

fn face(at: Vec3, normal: Vec3) -> Face {
    Face {
        at: (MIDDLE + at).extend(0.0).to_array(),
        normal: normal.extend(0.0).to_array(),
    }
}

/// The six sides of a box about the middle, each as its inward normal.
const SIDES: [Vec3; 6] = [
    Vec3::X,
    Vec3::NEG_X,
    Vec3::Y,
    Vec3::NEG_Y,
    Vec3::Z,
    Vec3::NEG_Z,
];

/// A square of `size` yards about `at`, looking along `normal`.
fn square(stage: &mut Stage, at: Vec3, normal: Vec3, size: f32, color: f32, belongs_to: u32) {
    let side = normal.any_orthonormal_vector();
    let turn = Mat3::from_cols(side, normal, side.cross(normal)) * (0.5 * size);
    let at = MIDDLE + at;
    let rows = std::array::from_fn(|i| Vec4::from((turn.row(i), at[i])).to_array());
    let material = MaterialData {
        average_color: [color; 3],
        ..Default::default()
    };
    // The first of the shape's two cards alone.
    stage.put_placed(Placement { rows }, Some(0..6), material, 0, belongs_to);
}

/// A closed room of `size` yards about `at`, its walls looking inward.
fn room(stage: &mut Stage, at: Vec3, size: f32, color: f32) {
    for normal in SIDES {
        square(stage, at - normal * 0.5 * size, normal, size, color, 0);
    }
}

fn lamp(at: Vec3, color: [f32; 3], belongs_to: u32) -> PointLight {
    PointLight {
        position: (MIDDLE + at).to_array(),
        reach: 60.0,
        color,
        belongs_to,
        ..Default::default()
    }
}

/// Lets `frames` pass, then asks each of `faces`. `what` says how, in terms of `q` and `n`.
fn ask(
    stage: &mut Stage,
    light: &mut BouncedLight,
    sources: &Sources,
    frames: u32,
    what: &str,
    faces: &[Face],
) -> Vec<Vec3> {
    for left in (0..frames).rev() {
        let (mut encoder, world) = stage.begin();
        let group = light.encode(
            &stage.rays,
            &world,
            stage.near_map.textures().unwrap(),
            MIDDLE,
            sources,
            FRAME,
            None,
            &stage.device,
            &stage.queue,
            &mut encoder,
        );
        if left > 0 {
            stage.queue.submit([encoder.finish()]);
            continue;
        }
        let text = rays_text(&format!(
            "
struct Face {{ at: vec4<f32>, normal: vec4<f32> }}
@group(3) @binding(0) var<storage, read> faces: array<Face>;
@group(3) @binding(1) var<storage, read_write> answers: array<vec4<f32>>;
@compute @workgroup_size(1) fn ask(@builtin(global_invocation_id) id: vec3<u32>) {{
    let n = faces[id.x].normal.xyz;
    let q = faces[id.x].at.xyz + n * OFF;
    shake(id.x, 7u);
    answers[id.x] = vec4({what}, 0.0);
}}"
        ));
        let more = Some((light.layout(), &group));
        let said: Vec<[f32; 4]> = stage.answers(encoder, &world, more, text, faces);
        return said.iter().map(|a| Vec3::new(a[0], a[1], a[2])).collect();
    }
    Vec::new()
}

/// All the lamps' light on a face, each asked: what one lamp by chance must come to.
const EVERY_LAMP: &str = "every_lamp(q, n)";
const WITH_EVERY_LAMP: &str = "
fn every_lamp(q: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    var sum = vec3(0.0);
    for (var i = 0u; i < now.lamps; i++) { if lamp_seen(i, q) { sum += lamp_on(i, q, n); } }
    return sum;
}
fn by_chance(q: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    var sum = vec3(0.0);
    for (var i = 0u; i < 4096u; i++) { sum += one_lamp(q, n) / 4096.0; }
    return sum;
}";

/// Faces evenly over the walls of a room of `size` yards about `at`.
fn walls(at: Vec3, size: f32) -> Vec<Face> {
    let mut faces = Vec::new();
    for normal in SIDES {
        let side = normal.any_orthonormal_vector();
        for i in 0..64 {
            let (u, v) = ((i % 8) as f32 + 0.5, (i / 8) as f32 + 0.5);
            let across = side * (u / 8.0 - 0.5) + side.cross(normal) * (v / 8.0 - 0.5);
            faces.push(face(at + size * (across - 0.5 * normal), normal));
        }
    }
    faces
}

fn mean(all: &[Vec3]) -> f32 {
    all.iter().map(|c| c.y).sum::<f32>() / all.len() as f32
}

fn stage() -> Option<(Stage, BouncedLight)> {
    let stage = Stage::new();
    if stage.is_none() {
        eprintln!("skipped: no graphics card that traces rays");
    }
    let stage = stage?;
    let light = BouncedLight::new(&stage.device, grid(&stage.device));
    Some((stage, light))
}

#[test]
fn a_closed_room_without_a_lamp_is_dark_and_outside_the_sky_shines() {
    let Some((mut stage, mut light)) = stage() else {
        return;
    };
    room(&mut stage, Vec3::ZERO, 8.0, 0.5);
    let sources = Sources {
        sky: Vec3::ONE,
        body: Some((Vec3::Y, Vec3::ONE)),
        ..Default::default()
    };
    let mut faces = walls(Vec3::ZERO, 8.0);
    faces.push(face(Vec3::new(0.0, 6.5, 0.0), Vec3::Y));
    let got = ask(
        &mut stage,
        &mut light,
        &sources,
        1280,
        "from_grid(q, n, now.eye)",
        &faces,
    );
    let (open, inside) = got.split_last().unwrap();
    let most = inside.iter().fold(0.0f32, |m, c| m.max(c.y));
    eprintln!("closed room: at most {most}, on average {}", mean(inside));
    assert!(most < 1e-3, "light in a closed room: {most}");
    // Nothing above it: the sky light and half as much again.
    assert!((open.y / 1.5 - 1.0).abs() < 0.1, "open to the sky: {open}");
}

#[test]
fn bounces_multiply_a_lamps_light_as_energy_says_they_must() {
    let Some((mut stage, mut light)) = stage() else {
        return;
    };
    let c = 0.5;
    room(&mut stage, Vec3::ZERO, 8.0, c);
    let sources = Sources {
        lamps: vec![lamp(Vec3::ZERO, [1.0; 3], 0)],
        ..Default::default()
    };
    let faces = walls(Vec3::ZERO, 8.0);
    let grid = ask(
        &mut stage,
        &mut light,
        &sources,
        480,
        "from_grid(q, n, now.eye)",
        &faces,
    );
    let direct = ask(
        &mut stage,
        &mut light,
        &sources,
        1,
        "one_lamp(q, n)",
        &faces,
    );
    // Of all light that lands, the share c goes on: c + c² + … = c / (1 - c) times the lamp's own.
    let share = mean(&grid) / mean(&direct) / (c / (1.0 - c));
    assert!(
        (share - 1.0).abs() < 0.1,
        "{share} of the light there must be"
    );
}

#[test]
fn one_lamp_by_chance_gives_what_all_of_them_give() {
    let Some((mut stage, mut light)) = stage() else {
        return;
    };
    room(&mut stage, Vec3::ZERO, 8.0, 0.5);
    // Something between some of them and the floor.
    square(&mut stage, Vec3::new(-2.0, -1.0, 0.0), Vec3::Y, 2.0, 0.5, 0);
    let lamps = (0..40).map(|i| {
        let turn = i as f32 * 2.4;
        let at = Vec3::new(3.0 * turn.cos(), (i % 7) as f32 - 3.0, 3.0 * turn.sin());
        let warm = [1.0, (i % 3) as f32 * 0.5, (i % 5) as f32 * 0.2];
        lamp(at, warm.map(|c| c * (1.0 + (i % 4) as f32)), 0)
    });
    let sources = Sources {
        lamps: lamps.collect(),
        ..Default::default()
    };
    let faces: Vec<Face> = walls(Vec3::ZERO, 8.0).into_iter().step_by(23).collect();
    let mut said = |what: &str| {
        let what =
            format!("{what}, 0.0);\n}}\n{WITH_EVERY_LAMP}\nfn unused_() {{ _ = vec4(vec3(0.0)");
        ask(&mut stage, &mut light, &sources, 1, &what, &faces)
    };
    let (chance, every) = (said("by_chance(q, n)"), said(EVERY_LAMP));
    for (one, all) in chance.iter().zip(&every) {
        let off = (*one - *all).abs().max_element() / all.max_element();
        assert!(off < 0.08, "by chance {one}, all {all}");
    }
}

#[test]
fn light_passes_a_lamps_own_body_and_no_wall() {
    let Some((mut stage, mut light)) = stage() else {
        return;
    };
    // Two rooms with one wall's room between them; the lamp hangs in a lantern in the first.
    let other = Vec3::X * 8.5;
    room(&mut stage, Vec3::ZERO, 8.0, 0.5);
    room(&mut stage, other, 8.0, 0.5);
    for normal in SIDES {
        square(&mut stage, normal * 0.3, normal, 0.6, 0.5, 9);
    }
    let lit = |belongs_to| Sources {
        lamps: vec![lamp(Vec3::ZERO, [1.0; 3], belongs_to)],
        ..Default::default()
    };
    let here: Vec<Face> = walls(Vec3::ZERO, 8.0).into_iter().step_by(7).collect();
    let there: Vec<Face> = walls(other, 8.0).into_iter().step_by(7).collect();
    let mut grid = |s: &Sources, f: &[Face]| {
        mean(&ask(
            &mut stage,
            &mut light,
            s,
            320,
            "from_grid(q, n, now.eye)",
            f,
        ))
    };
    let shut = grid(&lit(0), &here);
    let (own, next_door) = (grid(&lit(9), &here), grid(&lit(9), &there));
    assert!(
        shut < 0.02 * own,
        "past another thing's body: {shut}, {own}"
    );
    assert!(next_door < 0.01 * own, "through a wall: {next_door}, {own}");
}

#[test]
fn a_lamp_that_goes_out_takes_its_light_with_it() {
    let Some((mut stage, mut light)) = stage() else {
        return;
    };
    room(&mut stage, Vec3::ZERO, 8.0, 0.5);
    let of = |strength: f32| Sources {
        lamps: vec![lamp(Vec3::ZERO, [strength; 3], 0)],
        ..Default::default()
    };
    let faces = walls(Vec3::ZERO, 8.0);
    let mut after = |s: f32, frames| {
        mean(&ask(
            &mut stage,
            &mut light,
            &of(s),
            frames,
            "from_grid(q, n, now.eye)",
            &faces,
        ))
    };
    let lit = after(1.0, 480);
    // A flame's flicker moves it little, and not away from where it was.
    let flickers: Vec<f32> = (0..24)
        .map(|i| after(1.0 + 0.15 * (i as f32 * 1.7).sin(), 4) / lit)
        .collect();
    let (low, high) = (flickers.iter()).fold((9.0f32, 0.0f32), |(l, h), f| (l.min(*f), h.max(*f)));
    assert!(low > 0.88 && high < 1.12, "flicker: {low} to {high}");
    // Each place asks every 16 frames. The walls send on half of what lands on them, so of the light still
    // about, a round leaves at most half.
    let (soon, later) = (after(0.0, 16) / lit, after(0.0, 16) / lit);
    eprintln!("left 16 frames after a lamp goes out: {soon}, after 32: {later}");
    assert!(soon < 0.5 && later < 0.25, "still there: {soon}, {later}");
}

// ---- What the camera sees ----

const SEEN: [u32; 2] = [128, 72];

/// A camera in the world, and the depth and light of what it sees.
struct Watch {
    view: CameraView,
    depth: [wgpu::TextureView; 2],
    light: wgpu::Texture,
    lean: wgpu::Texture,
}

fn view(at: Vec3, forward: Vec3) -> CameraView {
    CameraView {
        position: (MIDDLE + at).to_array(),
        forward: forward.to_array(),
        up: Vec3::Y.to_array(),
        vertical_fov: 1.0,
        aspect: 16.0 / 9.0,
        picture: SEEN.map(|s| 2 * s),
        near: 0.1,
        view_distance: 500.0,
        ..Default::default()
    }
}

/// Where pixel `i` looks, for a program asked with the camera's place, forward and up, one after another.
const AIM: &str = "
@group(2) @binding(0) var<storage, read> camera: array<vec4<f32>>;
@group(2) @binding(1) var<storage, read_write> answers: array<vec4<f32>>;
@compute @workgroup_size(1) fn ask(@builtin(global_invocation_id) id: vec3<u32>) {
    for (var i = id.x * 16u; i < (id.x + 1u) * 16u; i++) {
        let f = camera[1].xyz; let u = camera[2].xyz; let high = camera[2].w;
        let q = ((vec2(f32(i % 128u), f32(i / 128u)) + 0.5) / vec2(128.0, 72.0) * 2.0 - 1.0) * vec2(high * 16.0 / 9.0, -high);
        let way = f + cross(f, u) * q.x + u * q.y;
        let l = look(camera[0].xyz, normalize(way), FAR);
        answers[i] = vec4(l.normal, select(0.0, 0.1 * length(way) / l.away, l.met != 0u));
    }
}";

/// The world's depth as `view` sees it, and which way each surface looks, drawn from what the rays say.
fn depth_of(stage: &mut Stage, view: &CameraView) -> [wgpu::TextureView; 2] {
    let (encoder, world) = stage.begin();
    let row = |v: [f32; 3], w: f32| [v[0], v[1], v[2], w];
    let high = (0.5 * view.vertical_fov).tan();
    let mut asked = vec![[0.0f32; 4]; 576];
    asked[0] = row(view.position, 0.0);
    asked[1] = row(view.forward, 0.0);
    asked[2] = row(view.up, high);
    let text = format!("{}{AIM}", include_str!("../picker/rays.wgsl"));
    let depths: Vec<[[f32; 4]; 16]> = stage.answers(encoder, &world, None, text, &asked);
    let device = &stage.device;
    let depths = wgpu::util::DeviceExt::create_buffer_init(
        device,
        &wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(&depths),
            usage: wgpu::BufferUsages::STORAGE,
        },
    );
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(
            "@group(0) @binding(0) var<storage, read> depths: array<vec4<f32>>;
struct There { @builtin(frag_depth) depth: f32, @location(0) facing: vec4<f32> }
@vertex fn vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}
@fragment fn fragment(@builtin(position) p: vec4<f32>) -> There {
    let there = depths[u32(p.y) * 128u + u32(p.x)];
    return There(there.w, vec4(there.xyz, 0.0));
}"
            .into(),
        ),
    });
    let format = wgpu::TextureFormat::Depth32Float;
    let program = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: None,
        layout: None,
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vertex"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: Default::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format,
            depth_write_enabled: true,
            depth_compare: wgpu::CompareFunction::Always,
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fragment"),
            compilation_options: Default::default(),
            targets: &[Some(crate::eye::FACING.into())],
        }),
        multiview: None,
        cache: None,
    });
    let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
    let [depth, facing] = [format, crate::eye::FACING]
        .map(|f| picture(device, f, usage).create_view(&Default::default()));
    let bound = [depths.as_entire_binding()];
    let group = bind(device, "depths", &program.get_bind_group_layout(0), bound);
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &facing,
                depth_slice: None,
                resolve_target: None,
                ops: Default::default(),
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_pipeline(&program);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }
    stage.queue.submit([encoder.finish()]);
    [depth, facing]
}

fn picture(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: SEEN[0],
            height: SEEN[1],
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    })
}

/// A number of 16 bits as the graphics card writes it.
fn half(bits: u16) -> f32 {
    let (sign, power, rest) = (bits >> 15, (bits >> 10) & 31, f32::from(bits & 1023));
    let size = if power == 0 {
        rest / 1024.0 * 2f32.powi(-14)
    } else {
        (1.0 + rest / 1024.0) * 2f32.powi(i32::from(power) - 15)
    };
    if sign == 1 {
        -size
    } else {
        size
    }
}

impl Watch {
    fn new(stage: &mut Stage, view: CameraView) -> Self {
        let usage = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC;
        Self {
            view,
            depth: depth_of(stage, &view),
            light: picture(&stage.device, seen::LIGHT, usage),
            lean: picture(&stage.device, seen::LEAN, usage),
        }
    }

    /// Turns the camera, or takes in that the world has changed.
    fn turn(&mut self, stage: &mut Stage, view: CameraView) {
        self.view = view;
        self.depth = depth_of(stage, &view);
    }

    /// Lets `frames` pass and returns the light on each pixel.
    fn after(
        &self,
        stage: &mut Stage,
        light: &mut BouncedLight,
        sources: &Sources,
        frames: u32,
    ) -> Vec<Vec3> {
        let [shown, lean] = [&self.light, &self.lean].map(|t| t.create_view(&Default::default()));
        let look = Look {
            view: self.view,
            eye_depth: &self.depth[0],
            eye_facing: &self.depth[1],
            size: SEEN,
            light: &shown,
            lean: &lean,
        };
        for _ in 0..frames {
            let (mut encoder, world) = stage.begin();
            light.encode(
                &stage.rays,
                &world,
                stage.near_map.textures().unwrap(),
                Vec3::from_array(self.view.position),
                sources,
                FRAME,
                Some(&look),
                &stage.device,
                &stage.queue,
                &mut encoder,
            );
            stage.queue.submit([encoder.finish()]);
        }
        let row = SEEN[0] * 8;
        let back = stage.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(row * SEEN[1]),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = stage.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            self.light.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &back,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            self.light.size(),
        );
        stage.queue.submit([encoder.finish()]);
        back.slice(..)
            .map_async(wgpu::MapMode::Read, |r| r.unwrap());
        (stage.device)
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        let bytes = back.slice(..).get_mapped_range();
        let texels: &[[u16; 4]] = bytemuck::cast_slice(&bytes);
        texels
            .iter()
            .map(|t| Vec3::new(half(t[0]), half(t[1]), half(t[2])))
            .collect()
    }
}

/// The right answer, slowly: many paths of many bounces, no grid and no smoothing.
const BY_PATHS: &str = "by_paths(q, n), 0.0);
}
fn by_paths(q0: vec3<f32>, n0: vec3<f32>) -> vec3<f32> {
    var sum = vec3(0.0);
    for (var k = 0u; k < 2048u; k++) {
        var q = q0; var n = n0; var left = vec3(1.0);
        for (var b = 0u; b < 10u; b++) {
            let y = 1.0 - 2.0 * roll(); let round = 2.0 * PI * roll(); let side = sqrt(max(0.0, 1.0 - y * y));
            let way = normalize(n * 1.0001 + vec3(side * cos(round), y, side * sin(round)));
            let l = look(q, way, FAR);
            if l.met == 0u { sum += left * sky_from(way, now.sky); break; }
            if l.met == 2u { break; }
            q = q + way * l.away + l.normal * OFF; n = l.normal; left *= l.color;
            sum += left * (body_on(q, n) + one_lamp(q, n));
        }
    }
    return sum / 2048.0;
}
fn unused_() { _ = vec4(vec3(0.0)";

/// A room open at the top, its lamp behind a board, and the camera at one side of it.
fn furnished(stage: &mut Stage) -> Sources {
    let (at, size) = (Vec3::ZERO, 8.0);
    for normal in SIDES.into_iter().filter(|n| *n != Vec3::NEG_Y) {
        square(stage, at - normal * 0.5 * size, normal, size, 0.5, 0);
    }
    for normal in [Vec3::X, Vec3::NEG_X] {
        let at = Vec3::new(1.0, -2.0, 0.0) + normal * 0.02;
        square(stage, at, normal, 4.0, 0.5, 0);
    }
    Sources {
        sky: Vec3::new(0.02, 0.03, 0.05),
        lamps: vec![lamp(Vec3::new(2.5, -2.0, 0.0), [1.0, 0.6, 0.3], 0)],
        ..Default::default()
    }
}

#[test]
fn the_light_the_camera_sees_is_what_many_exact_paths_bring() {
    let Some((mut stage, mut light)) = stage() else {
        return;
    };
    let sources = furnished(&mut stage);
    let from = view(
        Vec3::new(-3.5, 0.5, -3.0),
        Vec3::new(1.0, -0.2, 0.7).normalize(),
    );
    // A camera's up is at a right angle to its forward.
    let from = level(from);
    let watch = Watch::new(&mut stage, from);
    let shown = watch.after(&mut stage, &mut light, &sources, 400);
    // The faces some of the pixels show.
    let pixels: Vec<usize> = (0..60).map(|i| (i * 151 + 700) % shown.len()).collect();
    let faces: Vec<Option<Face>> = pixels.iter().map(|&i| seen_face(&from, i)).collect();
    let (mut shown_there, mut asked) = (Vec::new(), Vec::new());
    for (&i, f) in pixels.iter().zip(faces) {
        if let Some(f) = f {
            shown_there.push(shown[i]);
            asked.push(f);
        }
    }
    let exact = ask(&mut stage, &mut light, &sources, 1, BY_PATHS, &asked);
    let mut off = 0.0;
    for (s, e) in shown_there.iter().zip(&exact) {
        off += (s.y - e.y).abs() / exact.len() as f32;
    }
    let off = off / mean(&exact);
    let level = mean(&shown_there) / mean(&exact);
    eprintln!("against exact paths: off by {off} on average, as a whole {level} of it");
    assert!(off < 0.12 && (level - 1.0).abs() < 0.08, "{off}, {level}");
}

fn level(mut v: CameraView) -> CameraView {
    let forward = Vec3::from_array(v.forward);
    let right = forward.cross(Vec3::Y).normalize();
    v.up = right.cross(forward).to_array();
    v
}

/// What pixel `i` of the furnished room shows, worked out by hand: the inside of a box of 8 yards, unless
/// the board or the open top is in the way.
fn seen_face(v: &CameraView, i: usize) -> Option<Face> {
    let (f, u) = (Vec3::from_array(v.forward), Vec3::from_array(v.up));
    let high = (0.5 * v.vertical_fov).tan();
    let x = ((i % 128) as f32 + 0.5) / 128.0 * 2.0 - 1.0;
    let y = 1.0 - ((i / 128) as f32 + 0.5) / 72.0 * 2.0;
    let way = f + f.cross(u) * x * high * v.aspect + u * y * high;
    let eye = Vec3::from_array(v.position) - MIDDLE;
    let (away, normal) = (SIDES.iter())
        .filter(|n| way.dot(**n) < 0.0)
        .map(|n| ((eye.dot(*n) + 4.0) / -way.dot(*n), *n))
        .min_by(|a, b| a.0.total_cmp(&b.0))?;
    let at = eye + way * away;
    let board = eye + way * ((0.98 - eye.x) / way.x);
    let hidden = way.x > 0.0 && board.z.abs() < 2.1 && (-4.1..0.1).contains(&board.y);
    // Not at the very edges, which a pixel only part covers.
    let edge = at.abs().to_array().iter().filter(|a| **a > 3.8).count() > 1;
    (!hidden && !edge && normal != Vec3::NEG_Y).then(|| face(at, normal))
}

#[test]
fn seen_light_follows_a_lamp_a_door_and_a_turn_and_does_not_flicker() {
    let Some((mut stage, mut light)) = stage() else {
        return;
    };
    let mut sources = furnished(&mut stage);
    let from = level(view(
        Vec3::new(-3.5, 0.5, -3.0),
        Vec3::new(1.0, -0.2, 0.7).normalize(),
    ));
    let mut watch = Watch::new(&mut stage, from);
    let lit = watch.after(&mut stage, &mut light, &sources, 400);

    // Nothing changes: what is still seen to change is grain.
    let next = watch.after(&mut stage, &mut light, &sources, 1);
    let grain = grain(&lit, &next);
    // A flame's flicker costs the smoothing nothing.
    let bright = sources.lamps[0].color;
    let mut most = 0.0f32;
    let mut last = next;
    for i in 0..60 {
        let now = 1.0 + 0.12 * (i as f32 * 0.7).sin() + 0.05 * (i as f32 * 2.3).sin();
        sources.lamps[0].color = bright.map(|c| c * now);
        let next = watch.after(&mut stage, &mut light, &sources, 1);
        most = most.max(self::grain(&last, &next));
        last = next;
    }
    sources.lamps[0].color = bright;
    eprintln!(
        "grain from frame to frame: {grain} in a still light, {most} at most by a flickering flame"
    );
    assert!(grain < 0.02 && most < 0.04, "{grain}, {most}");

    // The camera turns: what comes into view is right at once, but for grain.
    let full = mean(&watch.after(&mut stage, &mut light, &sources, 200));
    for i in 1..=20 {
        let turn = bevy::math::Quat::from_rotation_y(i as f32 * 0.02);
        let to = level(view(
            Vec3::new(-3.5, 0.5, -3.0),
            turn * Vec3::new(1.0, -0.2, 0.7).normalize(),
        ));
        watch.turn(&mut stage, to);
        watch.after(&mut stage, &mut light, &sources, 1);
    }
    let moved = watch.after(&mut stage, &mut light, &sources, 1);
    let settled = watch.after(&mut stage, &mut light, &sources, 200);
    let trail = self::grain(&moved, &settled);
    eprintln!("after a turn, off by {trail}; full {full}");
    assert!(trail < 0.12, "{trail}");

    // The lamp goes out: the sky's little light is what stays.
    let lamps = std::mem::take(&mut sources.lamps);
    let whole = mean(&settled);
    let left: Vec<f32> = [8, 8, 16, 32]
        .map(|n| mean(&watch.after(&mut stage, &mut light, &sources, n)))
        .to_vec();
    let end = mean(&watch.after(&mut stage, &mut light, &sources, 400));
    let share = |l: f32| (l - end) / (whole - end);
    eprintln!(
        "left of a lamp's light 8, 16, 32, 64 frames after it goes out: {:?}",
        left.iter().map(|l| share(*l)).collect::<Vec<_>>()
    );
    assert!(share(left[1]) < 0.5 && share(left[2]) < 0.2 && share(left[3]) < 0.05);

    // A door: the open top is shut, which no source tells of.
    sources.lamps = lamps;
    sources.lamps.clear();
    sources.sky = Vec3::ONE;
    let open = mean(&watch.after(&mut stage, &mut light, &sources, 400));
    square(&mut stage, Vec3::Y * 4.0, Vec3::NEG_Y, 8.0, 0.5, 0);
    let left: Vec<f32> = [16, 16, 32, 32]
        .map(|n| mean(&watch.after(&mut stage, &mut light, &sources, n)) / open)
        .to_vec();
    eprintln!("left of the sky's light 16, 32, 64, 96 frames after a door shuts: {left:?}");
    assert!(left[1] < 0.5 && left[2] < 0.2 && left[3] < 0.1, "{left:?}");
}

/// How far two pictures are apart, on average, as a share of their brightness.
fn grain(a: &[Vec3], b: &[Vec3]) -> f32 {
    let off: f32 = a.iter().zip(b).map(|(a, b)| (a.y - b.y).abs()).sum();
    off / a.len() as f32 / mean(a)
}

/// How much each pixel's brightness wavers over `frames` in which nothing changes, as a share of the
/// mean: the mean pixel, one in a hundred, and the worst.
fn waver(
    watch: &Watch,
    stage: &mut Stage,
    light: &mut BouncedLight,
    sources: &Sources,
    frames: u32,
) -> [f32; 3] {
    let seen: Vec<Vec<Vec3>> = (0..frames)
        .map(|_| watch.after(stage, light, sources, 1))
        .collect();
    let whole = mean(&seen[0]);
    let each = (0..seen[0].len()).map(|i| {
        let all = seen.iter().map(|s| s[i].y);
        let middle = all.clone().sum::<f32>() / frames as f32;
        let square = all.map(|b| (b - middle).powi(2)).sum::<f32>() / frames as f32;
        square.sqrt() / whole
    });
    spread_of(each.collect())
}

fn spread_of(mut each: Vec<f32>) -> [f32; 3] {
    each.sort_by(f32::total_cmp);
    let n = each.len();
    [
        each.iter().sum::<f32>() / n as f32,
        each[n * 99 / 100],
        each[n - 1],
    ]
}

/// Along the edges where two faces meet too, where a pixel holds some of each.
#[test]
fn no_pixel_flickers_not_even_on_an_edge() {
    let Some((mut stage, mut light)) = stage() else {
        return;
    };
    let sources = furnished(&mut stage);
    let from = level(view(
        Vec3::new(-3.5, 0.5, -3.0),
        Vec3::new(1.0, -0.2, 0.7).normalize(),
    ));
    let watch = Watch::new(&mut stage, from);
    watch.after(&mut stage, &mut light, &sources, 400);
    let wavers = waver(&watch, &mut stage, &mut light, &sources, 40);
    eprintln!("a still light wavers by {wavers:?} (mean, 1 in 100, worst)");
    assert!(wavers[1] < 0.02 && wavers[2] < 0.05, "{wavers:?}");
}

/// Open ground with blocks standing on it, two lamps and a low sun, and a camera that walks: new places come
/// into the light grid all the while, and must not bring grain to the ground near them.
#[test]
fn walking_brings_no_grain_to_the_ground() {
    let Some((mut stage, mut light)) = stage() else {
        return;
    };
    square(&mut stage, Vec3::ZERO, Vec3::Y, 160.0, 0.5, 0);
    for i in 0..24 {
        let at = Vec3::new(
            (i % 6) as f32 * 9.0 - 14.0,
            1.5,
            (i / 6) as f32 * 9.0 - 14.0,
        );
        for normal in SIDES {
            square(&mut stage, at + normal * 1.5, normal, 3.0, 0.5, 0);
        }
    }
    let sources = Sources {
        sky: Vec3::new(0.05, 0.08, 0.12),
        body: Some((
            Vec3::new(0.7, 0.5, 0.3).normalize(),
            Vec3::new(0.5, 0.4, 0.3),
        )),
        lamps: vec![
            lamp(Vec3::new(9.0, 2.0, 9.0), [1.0, 0.6, 0.3], 0),
            lamp(Vec3::new(0.0, 1.0, -5.0), [1.0, 0.6, 0.3], 0),
        ],
    };
    let stand = |t: f32| {
        level(view(
            Vec3::new(-12.0 + t, 3.5, -10.3),
            Vec3::new(1.0, -0.25, 0.6).normalize(),
        ))
    };
    let mut watch = Watch::new(&mut stage, stand(0.0));
    watch.after(&mut stage, &mut light, &sources, 400);
    // A run is 7 yards a second.
    for i in 1..90 {
        watch.turn(&mut stage, stand(i as f32 * 7.0 / 60.0));
        watch.after(&mut stage, &mut light, &sources, 1);
    }
    watch.turn(&mut stage, stand(90.0 * 7.0 / 60.0));
    let running = watch.after(&mut stage, &mut light, &sources, 1);
    let settled = watch.after(&mut stage, &mut light, &sources, 400);
    let whole = mean(&settled);
    let off = |a: &[Vec3]| {
        spread_of(
            a.iter()
                .zip(&settled)
                .map(|(a, b)| (a.y - b.y).abs() / whole)
                .collect(),
        )
    };
    let run = off(&running);
    eprintln!("on the run, off by {run:?} (mean, 1 in 100, worst)");
    assert!(run[0] < 0.02 && run[1] < 0.1 && run[2] < 0.5, "{run:?}");
}
