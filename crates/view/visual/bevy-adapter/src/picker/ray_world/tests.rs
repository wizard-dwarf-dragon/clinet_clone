//! The ray world, built and asked on a real graphics card. Skipped where there is none.

use super::*;
use crate::near_map::{Lie, NearMapPass};
use crate::picker::tests::gpu;
use crate::picker::Place;
use crate::world_table::WorldTable;
use render_records::{
    Blend, Bounds, InstanceChange, InstanceData, InstanceHandle, MaterialData, Placement, Pose,
};
use renderer::{BonesData, MeshData, TextureData};
use wgpu::util::DeviceExt;

/// Far from the world's middle, as the game's places are.
pub(crate) const MIDDLE: Vec3 = Vec3::new(9000.0, 100.0, -3000.0);
/// Position, texture coordinate, four bones, their weights.
const LIE: Lie = Lie {
    stride: 44,
    position: 0,
    uv: Some(12),
    bones: Some((20, 28)),
    indices: wgpu::IndexFormat::Uint16,
};

/// What one ray is asked, and what it answers.
#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Ray {
    from: [f32; 3],
    far: f32,
    way: [f32; 3],
    passing: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Answer {
    met: u32,
    away: f32,
    blocked: u32,
    unused: u32,
    normal: [f32; 4],
    color: [f32; 4],
}

const ASK: &str = "
struct Ray { start: vec3<f32>, far: f32, way: vec3<f32>, passing: u32 }
struct Answer { met: u32, away: f32, blocked: u32, unused: u32, normal: vec4<f32>, color: vec4<f32> }
@group(2) @binding(0) var<storage, read> rays: array<Ray>;
@group(2) @binding(1) var<storage, read_write> answers: array<Answer>;
@compute @workgroup_size(1) fn ask(@builtin(global_invocation_id) id: vec3<u32>) {
    let r = rays[id.x];
    let l = look(r.start, r.way, r.far);
    answers[id.x] = Answer(l.met, l.away, u32(blocked(r.start, r.way, r.far, r.passing)), 0u,
        vec4(l.normal, 0.0), vec4(l.color, 0.0));
}";

/// A little world: a square card facing up, used for everything, in one block of memory.
pub(crate) struct Stage {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    world: WorldTable,
    table: Table,
    pub rays: RayWorld,
    pub near_map: NearMapPass,
    memory: Memory,
    bones: wgpu::Buffer,
    shape: Handle<Mesh>,
    leaf: crate::near_map::Sampled,
}

impl Stage {
    pub fn new() -> Option<Self> {
        let (device, queue) = gpu()?;
        let rays = RayWorld::new(&device)?;
        // Two such cards, one after the other: from -1 to 1 along x and z, the first at
        // height 0, the second a quarter of a yard up; that one goes half with bone 1.
        let mut vertices: Vec<u8> = Vec::new();
        for second in [false, true] {
            for (x, z) in [(-1.0f32, -1.0f32), (-1.0, 1.0), (1.0, 1.0), (1.0, -1.0)] {
                vertices.extend(bytemuck::bytes_of(&[x, if second { 0.25 } else { 0.0 }, z]));
                vertices.extend(bytemuck::bytes_of(&[0.5 * (x + 1.0), 0.5 * (z + 1.0)]));
                vertices.extend(bytemuck::bytes_of(&[0u16, 1, 0, 0]));
                let half = if second { 0.5 } else { 0.0 };
                vertices.extend(bytemuck::bytes_of(&[1.0 - half, half, 0.0, 0.0f32]));
            }
        }
        // Three indices of nothing first, so that a wrong start shows.
        let indices: [u16; 16] = [7, 7, 7, 0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7, 0];
        let made = |contents: &[u8], usage| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents,
                usage: usage | RayWorld::memory_needs(),
            })
        };
        let memory = (
            made(&vertices, wgpu::BufferUsages::VERTEX),
            made(bytemuck::cast_slice(&indices), wgpu::BufferUsages::INDEX),
        );
        // Bone 0 stays; bone 1 lifts by 4 yards.
        let one: [[f32; 4]; 6] = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 4.0],
            [0.0, 0.0, 1.0, 0.0],
        ];
        let bones = made(bytemuck::cast_slice(&one), wgpu::BufferUsages::COPY_DST);
        // The half of the leaf at low x is see-through.
        let picture = device.create_texture_with_data(
            &queue,
            &wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width: 2,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &[255, 255, 255, 0, 255, 255, 255, 255],
        );
        Some(Self {
            near_map: NearMapPass::new(&device, &queue)?,
            leaf: (
                picture.create_view(&Default::default()),
                device.create_sampler(&Default::default()),
            ),
            shape: bevy::asset::Assets::<Mesh>::default().add(Mesh::new(
                bevy::mesh::PrimitiveTopology::TriangleList,
                bevy::asset::RenderAssetUsages::RENDER_WORLD,
            )),
            device,
            queue,
            world: WorldTable::default(),
            table: Table::default(),
            rays,
            memory,
            bones,
        })
    }

    /// Puts a card in the world, `size` times as large, at `at` from the middle. `indices` is its part
    /// of the shape, or `None` for all of it.
    fn put(
        &mut self,
        at: Vec3,
        size: f32,
        indices: Option<std::ops::Range<u32>>,
        material: MaterialData,
        bones: u32,
        belongs_to: u32,
    ) -> InstanceHandle {
        self.put_placed(placed(at, size), indices, material, bones, belongs_to)
    }

    /// The same, placed anyhow.
    pub fn put_placed(
        &mut self,
        placement: Placement,
        indices: Option<std::ops::Range<u32>>,
        material: MaterialData,
        bones: u32,
        belongs_to: u32,
    ) -> InstanceHandle {
        let material = if material.blend == Blend::Cutout {
            let texture = TextureData {
                shared: Handle::default(),
            };
            MaterialData {
                base_color_texture: self.world.create_texture(texture).unwrap(),
                ..material
            }
        } else {
            material
        };
        let material = self.world.create_material(material).unwrap();
        let mesh = MeshData {
            shared: self.shape.clone(),
            indices,
            bounds: Bounds {
                min: [-1.0, 0.0, -1.0],
                max: [1.0, 0.0, 1.0],
            },
            bones: (bones > 0).then(|| BonesData {
                shared: self.bones.clone().into(),
                joints: Mesh::ATTRIBUTE_POSITION.id,
                weights: Mesh::ATTRIBUTE_POSITION.id,
            }),
        };
        let mesh = self.world.create_mesh(mesh).unwrap();
        let instance = InstanceData {
            mesh,
            material,
            placement,
            foot: [0.0; 3],
            pose: Pose {
                first_row: 0,
                bones,
                reach: 9.0,
            },
            belongs_to,
        };
        self.world.create_instance(instance).unwrap()
    }

    /// One frame's start: the ray world with what changed taken in, and what the rays read it with.
    pub fn begin(&mut self) -> (wgpu::CommandEncoder, wgpu::BindGroup) {
        self.table.apply(self.world.take_changes(), 0.0);
        self.table.settle_textures(|_, _| true);
        self.table.settle(|_| {
            Some(Place {
                block: (1, 1),
                base_vertex: 0,
                first_index: 3,
                index_count: 12,
                vertex_count: 8,
                lie: LIE,
            })
        });
        let (device, queue) = (&self.device, &self.queue);
        self.table.instances.upload(device, queue);
        self.table.materials.upload(device, queue);
        self.table.meshes.upload(device, queue);
        self.near_map
            .bind_textures(vec![Some(self.leaf.clone())], device);
        let mut encoder = device.create_command_encoder(&Default::default());
        let world = (self.rays)
            .encode(
                &mut self.table,
                MIDDLE,
                |_| Some(self.memory.clone()),
                device,
                queue,
                &mut encoder,
            )
            .expect("the world has something in it");
        (encoder, world)
    }

    /// Runs `ask`, a program behind `text`, once for each of `asked`, which it finds in the last group with
    /// a place for its answers. The groups before that one are the world's, the textures', and `more`.
    pub fn answers<Q: bytemuck::Pod, A: bytemuck::Pod>(
        &self,
        mut encoder: wgpu::CommandEncoder,
        world: &wgpu::BindGroup,
        more: Option<(&wgpu::BindGroupLayout, &wgpu::BindGroup)>,
        text: String,
        asked: &[Q],
    ) -> Vec<A> {
        let (device, queue) = (&self.device, &self.queue);
        let (textures_layout, textures) = self.near_map.textures().unwrap();
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(text.into()),
        });
        let own = layout(
            device,
            "ask",
            &[
                buffer(READ, false),
                buffer(wgpu::BufferBindingType::Storage { read_only: false }, false),
            ],
        );
        let mut layouts = vec![self.rays.layout(), textures_layout];
        layouts.extend(more.map(|m| m.0));
        layouts.push(&own);
        let program = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: None,
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: None,
                    bind_group_layouts: &layouts,
                    push_constant_ranges: &[],
                }),
            ),
            module: &shader,
            entry_point: Some("ask"),
            compilation_options: Default::default(),
            cache: None,
        });
        let sent = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(asked),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let size = (asked.len() * std::mem::size_of::<A>()) as u64;
        let room = |usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        use wgpu::BufferUsages as Use;
        let answered = room(Use::STORAGE | Use::COPY_SRC);
        let back = room(Use::COPY_DST | Use::MAP_READ);
        let bound = [sent.as_entire_binding(), answered.as_entire_binding()];
        let own = bind(device, "ask", &own, bound);
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&program);
            let groups = [world, textures].into_iter().chain(more.map(|m| m.1));
            for (i, group) in groups.chain([&own]).enumerate() {
                pass.set_bind_group(i as u32, group, &[]);
            }
            pass.dispatch_workgroups(asked.len() as u32, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&answered, 0, &back, 0, size);
        queue.submit([encoder.finish()]);
        back.slice(..)
            .map_async(wgpu::MapMode::Read, |r| r.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let got = bytemuck::cast_slice(&back.slice(..).get_mapped_range()).to_vec();
        got
    }

    /// One frame: takes in what changed, then sends the rays.
    fn ask(&mut self, rays: &[Ray]) -> Vec<Answer> {
        let (encoder, world) = self.begin();
        let text = format!("{}{ASK}", include_str!("../rays.wgsl"));
        self.answers(encoder, &world, None, text, rays)
    }
}

fn placed(at: Vec3, size: f32) -> Placement {
    let at = MIDDLE + at;
    Placement {
        rows: [
            [size, 0.0, 0.0, at.x],
            [0.0, size, 0.0, at.y],
            [0.0, 0.0, size, at.z],
        ],
    }
}

/// A ray straight down from 10 yards above `at`, or up from 10 below it.
fn ray(at: Vec3, down: bool, passing: u32) -> Ray {
    let way = if down { Vec3::NEG_Y } else { Vec3::Y };
    Ray {
        from: (MIDDLE + at - 10.0 * way).to_array(),
        far: 100.0,
        way: way.to_array(),
        passing,
    }
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.02
}

const RED: [f32; 3] = [0.75, 0.25, 0.125];

#[test]
fn rays_meet_what_stands_there_and_pass_what_does_not() {
    let Some(mut stage) = Stage::new() else {
        eprintln!("skipped: no graphics card that traces rays");
        return;
    };
    let plain = MaterialData::default();
    let red = MaterialData {
        average_color: RED,
        ..plain
    };
    let both = MaterialData {
        two_sided: true,
        ..plain
    };
    let leaf = MaterialData {
        blend: Blend::Cutout,
        ..plain
    };
    let glow = MaterialData {
        blend: Blend::Additive,
        ..plain
    };
    // A region: two parts of one mesh, one of them hidden later. Both cards lie in one place.
    let ground = stage.put(Vec3::ZERO, 2.0, Some(0..6), red, 0, 0);
    // Whole shapes: one that moves, one drawn from both sides, a leaf, a glow, a lamp's body.
    let mover = stage.put(Vec3::X * 20.0, 1.0, None, plain, 0, 0);
    stage.put(Vec3::X * 40.0, 1.0, None, both, 0, 0);
    stage.put(Vec3::X * 60.0, 1.0, None, leaf, 0, 0);
    stage.put(Vec3::X * 80.0, 1.0, None, glow, 0, 0);
    stage.put(Vec3::X * 100.0, 1.0, None, plain, 0, 77);
    stage.put(Vec3::X * 100.0 - Vec3::Y, 1.0, None, plain, 0, 77);
    // A body whose second card its bones lift by half of 4 yards.
    stage.put(Vec3::Z * 20.0, 1.0, None, plain, 2, 0);

    // A little off the middle: that is an edge between two triangles.
    let off = Vec3::new(0.3, 0.0, 0.1);
    let at = |x: f32| Vec3::X * x + off;
    let asked = [
        ray(at(0.0), true, 0),
        ray(at(0.0), false, 0),
        ray(at(20.0), true, 0),
        ray(at(25.0), true, 0),
        ray(at(40.0), false, 0),
        ray(at(60.0), true, 0),
        ray(at(60.0) - 0.8 * Vec3::X, true, 0),
        ray(at(80.0), true, 0),
        ray(at(100.0), true, 0),
        ray(at(100.0), true, 77),
        ray(Vec3::Z * 20.0 + off, true, 0),
    ];
    let got = stage.ask(&asked);
    let met: Vec<u32> = got.iter().map(|a| a.met).collect();
    assert_eq!(met, [1, 2, 1, 0, 1, 1, 0, 0, 1, 1, 1], "{got:#?}");
    let blocked: Vec<u32> = got.iter().map(|a| a.blocked).collect();
    // A lamp's light passes the lamp's own body, and only its own.
    assert_eq!(blocked, [1, 1, 1, 0, 1, 1, 0, 0, 1, 0, 1]);
    assert!(near(got[0].away, 10.0) && near(got[0].normal[1], 1.0));
    assert_eq!(got[0].color[..3], RED);
    assert!(
        near(got[4].normal[1], -1.0),
        "toward where the ray came from"
    );
    assert!(near(got[10].away, 7.75), "in its pose: {}", got[10].away);
    let standing = stage.rays.standing();
    assert_eq!((standing.there, standing.waiting, standing.far), (7, 0, 0));

    // The next frame: the mover has gone 5 yards on, and part of the region is hidden.
    stage.world.update_instance(
        mover,
        InstanceChange {
            changed: InstanceChange::PLACEMENT,
            placement: placed(Vec3::X * 25.0, 1.0),
            ..Default::default()
        },
    );
    let show = |visible| InstanceChange {
        changed: InstanceChange::VISIBLE,
        visible,
        ..Default::default()
    };
    stage.world.update_instance(ground, show(false));
    let got = stage.ask(&asked);
    let met: Vec<u32> = got.iter().map(|a| a.met).collect();
    assert_eq!(met, [0, 0, 0, 1, 1, 1, 0, 0, 1, 1, 1]);

    // Shown again beside a second part, while the structures are packed tighter.
    stage.world.update_instance(ground, show(true));
    let second = stage.put(Vec3::ZERO, 2.0, Some(6..12), red, 0, 0);
    stage.ask(&asked);
    stage.world.update_instance(ground, show(false));
    let got = stage.ask(&asked);
    // From below the hidden part comes first, and does not count.
    assert_eq!(
        (got[1].met, got[1].blocked),
        (2, 1),
        "the second part is there"
    );
    assert!(near(got[1].away, 10.5), "{}", got[1].away);
    stage.world.release_instance(second);
    let got = stage.ask(&asked);
    assert_eq!((got[1].met, got[1].blocked), (0, 0), "it is gone at once");
}

/// As when a player leaves the world, and comes back.
#[test]
fn an_emptied_world_leaves_nothing_behind_and_fills_again() {
    let Some(mut stage) = Stage::new() else {
        eprintln!("skipped: no graphics card that traces rays");
        return;
    };
    let plain = MaterialData::default();
    let part = stage.put(Vec3::ZERO, 2.0, Some(0..6), plain, 0, 0);
    let whole = stage.put(Vec3::X * 20.0, 1.0, None, plain, 0, 0);
    let down = [ray(Vec3::new(0.3, 0.0, 0.1), true, 0)];
    assert_eq!(stage.ask(&down)[0].met, 1);

    stage.world.release_instance(part);
    stage.world.release_instance(whole);
    stage.table.apply(stage.world.take_changes(), 0.0);
    stage.rays.let_go(&mut stage.table);
    let left = stage.rays.standing();
    assert_eq!((left.there, left.waiting, left.far), (0, 0, 0));
    assert_eq!(stage.rays.triangles(), 0, "and its memory is given back");

    stage.put(Vec3::ZERO, 2.0, Some(0..6), plain, 0, 0);
    assert_eq!(stage.ask(&down)[0].met, 1);
}
