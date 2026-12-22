//! The picker, run on a real graphics card and compared with the same question asked one object
//! at a time here. Skipped where there is no graphics card.

use super::*;
use crate::world_table::WorldTable;
use bevy::math::{Affine3A, Quat, Vec3};
use render_records::{
    Blend, Bounds, CameraView, InstanceChange, InstanceData, MaterialData, Wind, WindState,
};

pub(crate) fn gpu() -> Option<(wgpu::Device, wgpu::Queue)> {
    use bevy::tasks::block_on;
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
    let adapter = block_on(instance.request_adapter(&Default::default())).ok()?;
    // Binding arrays have no room under the default limits.
    let limits = adapter.limits();
    let wanted = NearMapPass::needs()
        | NearMapPass::cutouts_need()
        | wgpu::Features::MULTI_DRAW_INDIRECT_COUNT;
    block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_features: adapter.features() & wanted,
        required_limits: wgpu::Limits {
            max_binding_array_elements_per_shader_stage:
                limits.max_binding_array_elements_per_shader_stage,
            max_binding_array_sampler_elements_per_shader_stage:
                limits.max_binding_array_sampler_elements_per_shader_stage,
            ..Default::default()
        },
        ..Default::default()
    }))
    .ok()
}

/// Every slice drawn.
const ALL: u32 = (1 << SLICES) - 1;

const LIE: Lie = Lie {
    stride: 12,
    position: 0,
    uv: None,
    bones: None,
    indices: wgpu::IndexFormat::Uint32,
};

/// Numbers that look random and are the same every run.
struct Dice(u32);

impl Dice {
    fn roll(&mut self, low: f32, high: f32) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        low + (high - low) * ((self.0 >> 8) as f32 / (1u32 << 24) as f32)
    }
}

/// Whether the slice needs the object, worked out from the eight corners' reach.
fn needs(slice: &Slice, place: &Affine3A, low: Vec3, high: Vec3) -> bool {
    let corners: Vec<Vec3> = (0..8)
        .map(|i| {
            let pick = |bit: u32, a: f32, b: f32| if i & bit == 0 { a } else { b };
            let p = Vec3::new(
                pick(1, low.x, high.x),
                pick(2, low.y, high.y),
                pick(4, low.z, high.z),
            );
            place.transform_point3(p)
        })
        .collect();
    let along = |row: &[f32; 4]| {
        let d = corners
            .iter()
            .map(|c| Vec3::new(row[0], row[1], row[2]).dot(*c) + row[3]);
        d.fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(v), b.max(v)))
    };
    let (x, y, z) = (
        along(&slice.rows[0]),
        along(&slice.rows[1]),
        along(&slice.rows[2]),
    );
    let half = (high - low) * 0.5;
    let size = place.matrix3 * bevy::math::Mat3A::from_diagonal(half);
    let size = (size.x_axis.length_squared()
        + size.y_axis.length_squared()
        + size.z_axis.length_squared())
    .sqrt();
    let r = slice.radius;
    size >= slice.smallest && x.0 <= r && x.1 >= -r && y.0 <= r && y.1 >= -r && z.1 >= -r
}

#[test]
fn the_picker_lists_exactly_what_each_slice_needs() {
    let Some((device, queue)) = gpu() else {
        eprintln!("skipped: no graphics card");
        return;
    };
    let mut dice = Dice(7);
    let mut world = WorldTable::default();
    let solid = world.create_material(MaterialData::default()).unwrap();
    let glow = world
        .create_material(MaterialData {
            blend: Blend::Additive,
            ..Default::default()
        })
        .unwrap();
    // Each mesh is three indices of a shared shape; odd ones live in a second block.
    let mut shapes = bevy::asset::Assets::<Mesh>::default();
    let empty = || {
        Mesh::new(
            bevy::mesh::PrimitiveTopology::TriangleList,
            bevy::asset::RenderAssetUsages::RENDER_WORLD,
        )
    };
    let shared = [shapes.add(empty()), shapes.add(empty())];
    let mut objects = Vec::new();
    for n in 0..5000u32 {
        let low = Vec3::new(
            dice.roll(-4.0, 0.0),
            dice.roll(-4.0, 0.0),
            dice.roll(-4.0, 0.0),
        );
        let scale = if n % 5 == 0 { 0.01 } else { 1.0 };
        let (low, high) = (
            low * scale,
            (low + Vec3::splat(dice.roll(0.1, 9.0))) * scale,
        );
        let place = Affine3A::from_scale_rotation_translation(
            Vec3::splat(dice.roll(0.5, 2.0)),
            Quat::from_euler(
                bevy::math::EulerRot::XYZ,
                dice.roll(-3.0, 3.0),
                dice.roll(-3.0, 3.0),
                dice.roll(-3.0, 3.0),
            ),
            Vec3::new(
                9000.0 + dice.roll(-600.0, 600.0),
                dice.roll(-50.0, 150.0),
                dice.roll(-600.0, 600.0),
            ),
        );
        let mesh = world
            .create_mesh(MeshData {
                shared: shared[(n % 2) as usize].clone(),
                indices: Some(n * 3..n * 3 + 3),
                bounds: Bounds {
                    min: low.to_array(),
                    max: high.to_array(),
                },
                bones: None,
            })
            .unwrap();
        let m = bevy::math::Mat4::from(place).transpose();
        let handle = world
            .create_instance(InstanceData {
                mesh,
                material: if n % 7 == 0 { glow } else { solid },
                placement: render_records::Placement {
                    rows: [
                        m.x_axis.to_array(),
                        m.y_axis.to_array(),
                        m.z_axis.to_array(),
                    ],
                },
                foot: [0.0; 3],
                pose: Default::default(),
            })
            .unwrap();
        if n % 11 == 0 {
            world.update_instance(
                handle,
                InstanceChange {
                    changed: InstanceChange::VISIBLE,
                    visible: false,
                    ..Default::default()
                },
            );
        }
        objects.push((place, low, high, n % 7 != 0 && n % 11 != 0));
    }
    let view = CameraView {
        position: [9000.0, 10.0, 0.0],
        forward: [1.0, 0.0, 0.0],
        up: [0.0, 1.0, 0.0],
        vertical_fov: 0.9,
        aspect: 1.6,
        picture: [0, 0],
        near: 0.1,
        view_distance: 400.0,
        subject: [9004.0, 9.0, 0.0],
        subject_reach: 6.0,
    };
    let slices = near_slices::fit(
        &view,
        Vec3::new(0.4, 0.5, 0.3).normalize(),
        &near_slices::Extent::about(&view),
        2048.0,
    );

    let mut table = Table::default();
    table.apply(world.take_changes(), 0.0);
    let mut picker = Picker::new(&device);
    let mut encoder = device.create_command_encoder(&Default::default());
    assert!(!picker.encode(
        &mut table,
        slices,
        ALL,
        0,
        None,
        false,
        &device,
        &queue,
        &mut encoder
    ));
    let ids = shared.each_ref().map(Handle::id);
    table.settle(|shape| {
        let id = shape.shared.id();
        let second = id == ids[1];
        Some(Place {
            block: (u32::from(second), 0),
            base_vertex: 40,
            first_index: 1000,
            index_count: 15_000,
            lie: LIE,
        })
    });
    assert!(table.waiting.is_empty());
    assert!(picker.encode(
        &mut table,
        slices,
        ALL,
        0,
        None,
        false,
        &device,
        &queue,
        &mut encoder
    ));
    let read = |from: &wgpu::Buffer, encoder: &mut wgpu::CommandEncoder| {
        let to = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: from.size(),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        encoder.copy_buffer_to_buffer(from, 0, &to, 0, from.size());
        to
    };
    let counts = read(picker.counts.as_ref().unwrap(), &mut encoder);
    let draws = read(picker.draws.as_ref().unwrap(), &mut encoder);
    queue.submit([encoder.finish()]);
    for b in [&counts, &draws] {
        b.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
    }
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let counts: Vec<u32> = bytemuck::cast_slice(&counts.slice(..).get_mapped_range()).to_vec();
    let draws: Vec<[u32; 5]> = {
        let bytes = draws.slice(..).get_mapped_range();
        let words: &[u32] = bytemuck::cast_slice(&bytes);
        words.as_chunks::<5>().0.to_vec()
    };

    let mut last = 0;
    for (s, slice) in slices.iter().enumerate() {
        let mut picked = Vec::new();
        for block in 0..2usize {
            let from = s * table.room as usize + table.part_starts.rows[2 * block] as usize;
            for d in &draws[from..from + counts[s * 4 + 2 * block] as usize] {
                let n = d[4];
                assert_eq!(*d, [3, 1, 1000 + n * 3, 40, n], "the draw of object {n}");
                assert_eq!(table.meshes.rows[n as usize].block, block as u32);
                picked.push(n);
            }
        }
        picked.sort_unstable();
        let wanted: Vec<u32> = (0..objects.len() as u32)
            .filter(|n| {
                let (place, low, high, casts) = &objects[*n as usize];
                *casts && needs(slice, place, *low, *high)
            })
            .collect();
        // Objects on the very edge may fall either way by a rounding.
        let differ = picked.iter().filter(|n| !wanted.contains(n)).count()
            + wanted.iter().filter(|n| !picked.contains(n)).count();
        assert!(differ <= 2, "slice {s}: {differ} objects differ");
        assert!(wanted.len() > last, "each slice further out needs more");
        last = wanted.len();
    }
}

#[test]
fn a_shape_waits_until_it_is_on_the_graphics_card() {
    let mut world = WorldTable::default();
    let mesh = world
        .create_mesh(MeshData {
            shared: Handle::default(),
            indices: None,
            bounds: Bounds::default(),
            bones: None,
        })
        .unwrap();
    let material = world.create_material(MaterialData::default()).unwrap();
    let object = world
        .create_instance(InstanceData {
            mesh,
            material,
            placement: Default::default(),
            foot: [0.0; 3],
            pose: Default::default(),
        })
        .unwrap();
    let mut table = Table::default();
    table.apply(world.take_changes(), 0.0);
    table.settle(|_| None);
    assert_eq!((table.waiting.len(), table.room), (1, 0));
    let place = Place {
        block: (3, 4),
        base_vertex: 0,
        first_index: 0,
        index_count: 12,
        lie: LIE,
    };
    table.settle(|_| Some(place));
    assert_eq!((table.waiting.len(), table.room), (0, 1));
    assert_eq!(table.meshes.rows[0].index_count, 12, "all of the mesh");
    world.release_instance(object);
    world.release_mesh(mesh);
    table.apply(world.take_changes(), 0.0);
    table.settle(|_| None);
    assert_eq!(table.room, 0);
    assert!(table.blocks[0].is_none(), "an empty block is given back");
}

/// A wall hangs in the light over flat ground. Seen from the body, the wall's place in the picture
/// holds the wall's depth, the rest the ground's, whichever way the card follows the lists.
#[test]
fn the_near_map_holds_the_depth_nearest_the_body() {
    let Some((device, queue)) = gpu() else {
        eprintln!("skipped: no graphics card");
        return;
    };
    let view = CameraView {
        position: [9000.0, 5.0, -3000.0],
        forward: [1.0, 0.0, 0.0],
        up: [0.0, 1.0, 0.0],
        vertical_fov: 0.9,
        aspect: 1.6,
        picture: [0, 0],
        near: 0.1,
        view_distance: 300.0,
        // The first slice is the close-up around it.
        subject: [9000.0, 5.0, -3000.0],
        subject_reach: 10.0,
    };
    // With its margin, a slice fills the 512 texels of the picture.
    let texels = 512.0 / (1.0 + near_slices::MARGIN);
    let toward = Vec3::Y;
    let slices = near_slices::fit(&view, toward, &near_slices::Extent::about(&view), texels);
    // One square, a yard to each side of its middle.
    let square: [[f32; 3]; 4] = [
        [-1.0, 0.0, -1.0],
        [1.0, 0.0, -1.0],
        [1.0, 0.0, 1.0],
        [-1.0, 0.0, 1.0],
    ];
    let order: [u32; 6] = [0, 1, 2, 0, 2, 3];
    let hold = |bytes: &[u8], usage| {
        let b = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: bytes.len() as u64,
            usage: usage | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&b, 0, bytes);
        b
    };
    let vertices = hold(bytemuck::cast_slice(&square), wgpu::BufferUsages::VERTEX);
    let indices = hold(bytemuck::cast_slice(&order), wgpu::BufferUsages::INDEX);

    let mut world = WorldTable::default();
    let solid = world.create_material(MaterialData::default()).unwrap();
    let mesh = world
        .create_mesh(MeshData {
            shared: Handle::default(),
            indices: None,
            bounds: Bounds {
                min: [-1.0, 0.0, -1.0],
                max: [1.0, 0.0, 1.0],
            },
            bones: None,
        })
        .unwrap();
    let middle = Vec3::new(9006.0, 0.0, -3000.0);
    let mut small = None;
    for (size, height) in [(2000.0, 0.0), (2.0, 40.0)] {
        small = world
            .create_instance(InstanceData {
                mesh,
                material: solid,
                placement: render_records::Placement {
                    rows: [
                        [size, 0.0, 0.0, middle.x],
                        [0.0, 1.0, 0.0, height],
                        [0.0, 0.0, size, middle.z],
                    ],
                },
                foot: [0.0; 3],
                pose: Default::default(),
            })
            .ok();
    }
    let picture = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: 512,
            height: 512,
            depth_or_array_layers: 2 * SLICES as u32,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth32Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let mut pass = NearMapPass::new(&device, &queue).expect("the card follows lists");
    let shown = Shown {
        slices,
        ..Default::default()
    };
    let where_slices = hold(bytemuck::bytes_of(&shown), wgpu::BufferUsages::STORAGE);
    let mut table = Table::default();
    table.apply(world.take_changes(), 0.0);
    table.settle(|_| {
        Some(Place {
            block: (0, 0),
            base_vertex: 0,
            first_index: 0,
            index_count: 6,
            lie: LIE,
        })
    });
    let mut picker = Picker::new(&device);
    for to_the_end in [false, true] {
        if to_the_end {
            pass.follow_to_the_end();
        }
        let mut encoder = device.create_command_encoder(&Default::default());
        let fresh = pass.follows_to_the_end();
        assert!(picker.encode(
            &mut table,
            slices,
            ALL,
            0,
            None,
            fresh,
            &device,
            &queue,
            &mut encoder
        ));
        let (blocks, _) = table.part_draws(|_| Some((vertices.clone(), indices.clone())));
        let lists = picker.lists(&table).unwrap();
        pass.encode(
            &lists,
            &blocks,
            Vec::new(),
            &where_slices,
            &picture,
            ALL,
            0,
            texels,
            &device,
            &mut encoder,
        );
        let out = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 512 * 512 * 4,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            picture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &out,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(512 * 4),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d {
                width: 512,
                height: 512,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([encoder.finish()]);
        out.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let depths: Vec<f32> = bytemuck::cast_slice(&out.slice(..).get_mapped_range()).to_vec();
        let s = &slices[0];
        let height = |p: Vec3| {
            let on = |r: &[f32; 4]| Vec3::new(r[0], r[1], r[2]).dot(p) + r[3];
            let x = (on(&s.rows[0]) / s.radius * 0.5 + 0.5) * 512.0;
            let y = (0.5 - on(&s.rows[1]) / s.radius * 0.5) * 512.0;
            let depth = depths[y as usize * 512 + x as usize];
            // Back to yards above the ground.
            depth * (s.radius + s.reach) - s.radius - s.rows[2][3]
        };
        assert!((height(middle) - 40.0).abs() < 0.05, "{}", height(middle));
        let beside = middle + Vec3::new(3.0, 0.0, 0.0);
        assert!(height(beside).abs() < 0.05, "{}", height(beside));
    }

    // The small square moves: a mover now. The kept picture is drawn without it, and its slice's
    // shown picture is that picture with the mover on top.
    let small = small.expect("the small square");
    world.update_instance(
        small,
        InstanceChange {
            changed: InstanceChange::PLACEMENT,
            placement: render_records::Placement {
                rows: [
                    [2.0, 0.0, 0.0, middle.x],
                    [0.0, 1.0, 0.0, 30.0],
                    [0.0, 0.0, 2.0, middle.z],
                ],
            },
            ..Default::default()
        },
    );
    table.apply(world.take_changes(), 0.0);
    assert_eq!(table.movers.len(), 1, "one mover");
    assert_eq!(table.mover_slices(&slices) & 1, 1);
    let mut encoder = device.create_command_encoder(&Default::default());
    let fresh = pass.follows_to_the_end();
    assert!(picker.encode(
        &mut table,
        slices,
        1,
        1,
        None,
        fresh,
        &device,
        &queue,
        &mut encoder
    ));
    let (blocks, _) = table.part_draws(|_| Some((vertices.clone(), indices.clone())));
    let lists = picker.lists(&table).unwrap();
    pass.encode(
        &lists,
        &blocks,
        Vec::new(),
        &where_slices,
        &picture,
        1,
        1,
        texels,
        &device,
        &mut encoder,
    );
    let out = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 2 * 512 * 512 * 4,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    for (n, layer) in [0, SLICES as u32].into_iter().enumerate() {
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &picture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: 0,
                    z: layer,
                },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &out,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: n as u64 * 512 * 512 * 4,
                    bytes_per_row: Some(512 * 4),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d {
                width: 512,
                height: 512,
                depth_or_array_layers: 1,
            },
        );
    }
    queue.submit([encoder.finish()]);
    out.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let depths: Vec<f32> = bytemuck::cast_slice(&out.slice(..).get_mapped_range()).to_vec();
    let s = &slices[0];
    let height = |picture: usize, p: Vec3| {
        let on = |r: &[f32; 4]| Vec3::new(r[0], r[1], r[2]).dot(p) + r[3];
        let x = (on(&s.rows[0]) / s.radius * 0.5 + 0.5) * 512.0;
        let y = (0.5 - on(&s.rows[1]) / s.radius * 0.5) * 512.0;
        let depth = depths[picture * 512 * 512 + y as usize * 512 + x as usize];
        depth * (s.radius + s.reach) - s.radius - s.rows[2][3]
    };
    assert!(
        height(0, middle).abs() < 0.05,
        "kept: {}",
        height(0, middle)
    );
    assert!(
        (height(1, middle) - 30.0).abs() < 0.05,
        "shown: {}",
        height(1, middle)
    );
    let beside = middle + Vec3::new(3.0, 0.0, 0.0);
    assert!(
        height(1, beside).abs() < 0.05,
        "shown beside: {}",
        height(1, beside)
    );
}

/// A placement that only moves, as the interface's rows.
fn at(x: f32, y: f32, z: f32) -> render_records::Placement {
    render_records::Placement {
        rows: [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, z]],
    }
}

#[test]
fn the_table_notes_where_each_drawn_object_appears_hides_and_goes_and_keeps_movers_out() {
    let mut world = WorldTable::default();
    let material = world.create_material(MaterialData::default()).unwrap();
    let mut shapes = bevy::asset::Assets::<Mesh>::default();
    let shared = shapes.add(Mesh::new(
        bevy::mesh::PrimitiveTopology::TriangleList,
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
    ));
    let mesh = world
        .create_mesh(MeshData {
            shared,
            indices: None,
            bounds: Bounds {
                min: [-1.0, 0.0, -1.0],
                max: [1.0, 2.0, 1.0],
            },
            bones: None,
        })
        .unwrap();
    let object = world
        .create_instance(InstanceData {
            mesh,
            material,
            placement: at(10.0, 0.0, 0.0),
            foot: [0.0; 3],
            pose: Default::default(),
        })
        .unwrap();
    let mut table = Table::default();
    let centres = |table: &mut Table| -> Vec<[f32; 3]> {
        table
            .take_changed()
            .iter()
            .map(|r| r.centre.to_array())
            .collect()
    };
    table.apply(world.take_changes(), 0.0);
    // Its shape is not on the graphics card yet, so it draws nothing anywhere.
    assert!(centres(&mut table).is_empty());
    let place = Place {
        block: (0, 0),
        base_vertex: 0,
        first_index: 0,
        index_count: 3,
        lie: LIE,
    };
    table.settle(|_| Some(place));
    assert_eq!(centres(&mut table), [[10.0, 1.0, 0.0]], "it now draws");
    assert!(centres(&mut table).is_empty(), "taken once");

    // It moves: a mover now. It leaves the kept picture where it was, and nothing else is noted
    // while it is one.
    let moved = InstanceChange {
        changed: InstanceChange::PLACEMENT,
        placement: at(30.0, 0.0, 0.0),
        ..Default::default()
    };
    world.update_instance(object, moved);
    table.apply(world.take_changes(), 0.0);
    assert_eq!(
        centres(&mut table),
        [[10.0, 1.0, 0.0]],
        "it leaves where it was"
    );
    assert_eq!(table.instances.rows[0].mover, 1);
    let hidden = InstanceChange {
        changed: InstanceChange::VISIBLE,
        visible: false,
        ..Default::default()
    };
    let shown = InstanceChange {
        changed: InstanceChange::VISIBLE,
        visible: true,
        ..Default::default()
    };
    for (change, at_time) in [(hidden, 0.2), (shown, 0.3)] {
        world.update_instance(object, change);
        table.apply(world.take_changes(), at_time);
        assert!(
            centres(&mut table).is_empty(),
            "a mover touches no kept picture"
        );
    }
    table.settle_movers(0.9);
    assert!(centres(&mut table).is_empty(), "not still for long enough");
    table.settle_movers(1.4);
    assert_eq!(
        centres(&mut table),
        [[30.0, 1.0, 0.0]],
        "still again: kept where it is"
    );
    assert_eq!(table.instances.rows[0].mover, 0);

    world.update_instance(object, hidden);
    table.apply(world.take_changes(), 1.5);
    assert_eq!(
        centres(&mut table),
        [[30.0, 1.0, 0.0]],
        "hidden: where it was"
    );
    world.update_instance(object, shown);
    table.apply(world.take_changes(), 1.6);
    assert_eq!(centres(&mut table), [[30.0, 1.0, 0.0]], "shown again");

    // A mover that goes leaves nothing behind in the kept picture.
    world.update_instance(
        object,
        InstanceChange {
            placement: at(40.0, 0.0, 0.0),
            ..moved
        },
    );
    table.apply(world.take_changes(), 2.0);
    assert_eq!(
        centres(&mut table),
        [[30.0, 1.0, 0.0]],
        "it leaves where it was"
    );
    world.release_instance(object);
    table.apply(world.take_changes(), 2.1);
    assert!(centres(&mut table).is_empty(), "gone, as a mover");
    assert!(table.movers.is_empty());
}

/// A buffer holding `bytes`.
fn hold(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    bytes: &[u8],
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    let b = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: bytes.len() as u64,
        usage: usage | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&b, 0, bytes);
    b
}

/// What `b` holds, once the card is done with what was sent.
fn read_back(device: &wgpu::Device, b: &wgpu::Buffer) -> Vec<f32> {
    b.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    bytemuck::cast_slice(&b.slice(..).get_mapped_range()).to_vec()
}

/// A hard wind along the world's x, at the middle of its waves.
const GALE: WindState = WindState {
    direction: [1.0, 0.0],
    prevailing: 0.0,
    gust: 1.0,
    travelled: 700.0,
    grass_sway: 4.8,
    leaf_sway: 4.8,
};

/// A card hangs over flat ground, its left half see-through. In still air it is in the kept picture,
/// and only its right half casts. In the wind it is a mover: the kept picture is without it, and in
/// the shown one it has moved, by no more than the widest sway.
#[test]
fn a_cutout_casts_its_textures_shape_and_sways_with_the_wind() {
    let Some((device, queue)) = gpu() else {
        eprintln!("skipped: no graphics card");
        return;
    };
    let Some(mut pass) = NearMapPass::new(&device, &queue).filter(|p| p.texture_room() > 0) else {
        eprintln!("skipped: the card draws no cutouts");
        return;
    };
    let view = CameraView {
        position: [9000.0, 5.0, -3000.0],
        forward: [1.0, 0.0, 0.0],
        up: [0.0, 1.0, 0.0],
        vertical_fov: 0.9,
        aspect: 1.6,
        picture: [0, 0],
        near: 0.1,
        view_distance: 300.0,
        // The first slice is the close-up around it.
        subject: [9000.0, 5.0, -3000.0],
        subject_reach: 10.0,
    };
    let texels = 512.0 / (1.0 + near_slices::MARGIN);
    let slices = near_slices::fit(&view, Vec3::Y, &near_slices::Extent::about(&view), texels);
    let card: [[f32; 5]; 4] = [
        [-1.0, 0.0, -1.0, 0.0, 0.0],
        [1.0, 0.0, -1.0, 1.0, 0.0],
        [1.0, 0.0, 1.0, 1.0, 1.0],
        [-1.0, 0.0, 1.0, 0.0, 1.0],
    ];
    let order: [u32; 6] = [0, 1, 2, 0, 2, 3];
    let bytes = |b: &[u8], usage| hold(&device, &queue, b, usage);
    let vertices = bytes(bytemuck::cast_slice(&card), wgpu::BufferUsages::VERTEX);
    let indices = bytes(bytemuck::cast_slice(&order), wgpu::BufferUsages::INDEX);
    let leaf = device.create_texture(&wgpu::TextureDescriptor {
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
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        leaf.as_image_copy(),
        &[255, 255, 255, 0, 255, 255, 255, 255],
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(8),
            rows_per_image: None,
        },
        leaf.size(),
    );
    let sampled = (
        leaf.create_view(&Default::default()),
        device.create_sampler(&Default::default()),
    );

    let mut world = WorldTable::default();
    let texture = world
        .create_texture(TextureData {
            shared: Handle::default(),
        })
        .unwrap();
    let solid = world.create_material(MaterialData::default()).unwrap();
    let leaves = world
        .create_material(MaterialData {
            base_color_texture: texture,
            blend: Blend::Cutout,
            wind: Wind::Tree,
            ..Default::default()
        })
        .unwrap();
    let mesh = world
        .create_mesh(MeshData {
            shared: Handle::default(),
            indices: None,
            bounds: Bounds {
                min: [-1.0, 0.0, -1.0],
                max: [1.0, 0.0, 1.0],
            },
            bones: None,
        })
        .unwrap();
    let middle = Vec3::new(9006.0, 0.0, -3000.0);
    for (material, size, height) in [(solid, 2000.0, 0.0), (leaves, 2.0, 40.0)] {
        world
            .create_instance(InstanceData {
                mesh,
                material,
                placement: render_records::Placement {
                    rows: [
                        [size, 0.0, 0.0, middle.x],
                        [0.0, 1.0, 0.0, height],
                        [0.0, 0.0, size, middle.z],
                    ],
                },
                foot: middle.to_array(),
                pose: Default::default(),
            })
            .unwrap();
    }
    let mut table = Table::default();
    table.apply(world.take_changes(), 0.0);
    let place = Place {
        block: (0, 0),
        base_vertex: 0,
        first_index: 0,
        index_count: 6,
        lie: Lie {
            stride: 20,
            position: 0,
            uv: Some(12),
            bones: None,
            indices: wgpu::IndexFormat::Uint32,
        },
    };
    table.settle(|_| Some(place));
    assert_eq!(table.room, 1, "the card waits for its texture");
    table.take_changed();
    table.settle_textures(|_, _| true);
    table.settle(|_| None);
    assert_eq!(table.room, 2);
    assert_eq!(table.take_changed().len(), 1, "the card now draws");

    let size = wgpu::Extent3d {
        width: 512,
        height: 512,
        depth_or_array_layers: 2 * SLICES as u32,
    };
    let picture = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth32Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let mut picker = Picker::new(&device);
    let mut draw = |table: &mut Table, wind: WindState, movers: u32| {
        let shown = Shown {
            slices,
            eye: view.position,
            wind: wind.into(),
            ..Default::default()
        };
        let shown = bytes(bytemuck::bytes_of(&shown), wgpu::BufferUsages::STORAGE);
        let mut encoder = device.create_command_encoder(&Default::default());
        let fresh = pass.follows_to_the_end();
        assert!(picker.encode(
            table,
            slices,
            1,
            movers,
            None,
            fresh,
            &device,
            &queue,
            &mut encoder
        ));
        let (parts, all) = table.part_draws(|_| Some((vertices.clone(), indices.clone())));
        assert!(all && parts.len() == 2);
        pass.encode(
            &picker.lists(table).unwrap(),
            &parts,
            vec![Some(sampled.clone())],
            &shown,
            &picture,
            1,
            movers,
            texels,
            &device,
            &mut encoder,
        );
        let out = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 512 * 512 * 4 * 2 * SLICES as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            picture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &out,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(512 * 4),
                    rows_per_image: Some(512),
                },
            },
            size,
        );
        queue.submit([encoder.finish()]);
        read_back(&device, &out)
    };
    let s = slices[0];
    let height = |depths: &[f32], layer: usize, across: f32| {
        let p = middle + Vec3::new(across, 0.0, 0.3);
        let on = |r: &[f32; 4]| Vec3::new(r[0], r[1], r[2]).dot(p) + r[3];
        let x = (on(&s.rows[0]) / s.radius * 0.5 + 0.5) * 512.0;
        let y = (0.5 - on(&s.rows[1]) / s.radius * 0.5) * 512.0;
        let depth = depths[layer * 512 * 512 + y as usize * 512 + x as usize];
        depth * (s.radius + s.reach) - s.radius - s.rows[2][3]
    };
    // Still air: the right half of the card, and through the left half the ground.
    let still = draw(&mut table, WindState::default(), 0);
    assert!((height(&still, 0, 1.0) - 40.0).abs() < 0.05);
    assert!(height(&still, 0, -1.0).abs() < 0.05);

    // The wind rises: the card leaves the kept picture, and is a mover.
    let widest = widest_sway(GALE.leaf_sway);
    table.set_sway(widest);
    assert_eq!(table.take_changed().len(), 1, "it leaves the kept picture");
    assert_eq!(table.mover_slices(&slices) & 1, 1);
    let windy = draw(&mut table, GALE, 1);
    let shown = SLICES;
    // The card's right half reaches from 0 to 2 yards across: where it does now.
    let covered = |depths: &[f32], layer| -> Vec<f32> {
        (-600..=600)
            .map(|i| i as f32 * 0.01)
            .filter(|u| height(depths, layer, *u) > 10.0)
            .collect()
    };
    assert!(
        covered(&windy, 0).is_empty(),
        "the kept picture has no leaf"
    );
    let (was, now) = (covered(&still, 0), covered(&windy, shown));
    let moved = now[0] - was[0];
    assert!(moved.abs() > 0.1, "it sways: {moved}");
    assert!(moved.abs() <= widest, "{moved} within {widest}");

    // It drops again: the card goes back into the kept picture.
    table.set_sway(0.0);
    assert_eq!(table.take_changed().len(), 1);
    assert_eq!(table.mover_slices(&slices), 0);
}

/// The law itself, asked at many leaves, winds and times: none goes farther than the picker allows.
#[test]
fn no_leaf_goes_farther_than_the_widest_sway() {
    let Some((device, queue)) = gpu() else {
        eprintln!("skipped: no graphics card");
        return;
    };
    const ASKED: usize = 1 << 16;
    let ask = "
@group(0) @binding(0) var<storage, read_write> far: array<f32>;
@compute @workgroup_size(64) fn ask(@builtin(global_invocation_id) id: vec3<u32>) {
    let n = f32(id.x);
    let foot = vec3(9000.0 + n * 0.37, 20.0, -3000.0 + n * 0.61);
    let leaf = foot + vec3(sin(n) * 4.0, fract(n * 0.618) * 40.0, cos(n) * 4.0);
    let turn = n * 0.01;
    let wind = Wind(vec2(cos(turn), sin(turn)), 0.785, 1.0, fract(n * 0.7548) * 4096.0, 1.0, 1.0, 0.0);
    far[id.x] = length(tree_offset(leaf, foot, leaf, wind));
}";
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(format!("{}{ask}", crate::near_map::sway_law()).into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &module,
        entry_point: Some("ask"),
        compilation_options: Default::default(),
        cache: None,
    });
    let zero = vec![0u8; ASKED * 4];
    let far = hold(
        &device,
        &queue,
        &zero,
        wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
    );
    let out = hold(&device, &queue, &zero, wgpu::BufferUsages::MAP_READ);
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: far.as_entire_binding(),
        }],
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(ASKED as u32 / 64, 1, 1);
    }
    encoder.copy_buffer_to_buffer(&far, 0, &out, 0, far.size());
    queue.submit([encoder.finish()]);
    let most = read_back(&device, &out).into_iter().fold(0.0, f32::max);
    let widest = widest_sway(1.0);
    assert!(most <= widest, "{most} yd, allowed {widest}");
    assert!(
        most > 0.7 * widest,
        "the limit is close: {most} of {widest}"
    );
}

/// What the one lighting law (`light_hook.wgsl`) says to `ask`, a program run 64 times that writes a
/// row each time into `said`.
fn ask_the_law(device: &wgpu::Device, queue: &wgpu::Queue, ask: &str) -> Vec<f32> {
    const ASKED: usize = 64;
    const SAID: &str = "
@group(0) @binding(0) var<storage, read_write> said: array<vec4<f32>>;";
    let law = include_str!("../../../../../benilla-assets/src/shaders/light_hook.wgsl")
        .replace("#define_import_path benilla::light_hook", "");
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(format!("{law}{SAID}{ask}").into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &module,
        entry_point: Some("ask"),
        compilation_options: Default::default(),
        cache: None,
    });
    let zero = vec![0u8; ASKED * 16];
    let said = hold(
        device,
        queue,
        &zero,
        wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
    );
    let out = hold(device, queue, &zero, wgpu::BufferUsages::MAP_READ);
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: said.as_entire_binding(),
        }],
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(1, 1, 1);
    }
    encoder.copy_buffer_to_buffer(&said, 0, &out, 0, said.size());
    queue.submit([encoder.finish()]);
    read_back(device, &out)
}

/// What stands near a point dims the sky's light there, and no other: whatever share of the sky is
/// seen, the sun, the moon and a fire send as much as ever (docs/architecture/sky-occlusion.md).
#[test]
fn seeing_less_of_the_sky_dims_only_its_own_light() {
    let Some((device, queue)) = gpu() else {
        eprintln!("skipped: no graphics card");
        return;
    };
    let ask = "
@compute @workgroup_size(64) fn ask(@builtin(global_invocation_id) id: vec3<u32>) {
    let turn = f32(id.x) * 0.7;
    var e: Exterior;
    e.albedo_g = vec3(0.6, 0.5, 0.4);
    e.filter_g = vec3(1.0);
    e.n = normalize(vec3(0.8 * cos(turn), 0.6, 0.8 * sin(turn)));
    e.v = normalize(vec3(0.3, 0.8, 0.2));
    e.alpha = 0.4;
    e.cavity = 0.9;
    e.sun_vis = 0.7;
    e.moon_vis = 1.0;
    e.points_l = vec3(0.4, 0.15, 0.03);
    let sun = Directional(normalize(vec3(0.5, 0.7, 0.1)), vec3(0.9, 0.8, 0.6));
    let moon = Directional(normalize(vec3(-0.6, 0.4, 0.3)), vec3(0.1, 0.12, 0.2));
    let gains = vec4(1.0);
    let s = exterior_surface(e);
    let others = direct_light(s, sun.to, sun.colour, e.sun_vis)
        + direct_light(s, moon.to, moon.colour, e.moon_vis) + e.points_l;
    let share = f32(id.x) / 63.0;
    e.sky_vis = 0.0;
    let none = exterior_light(e, sun, moon, vec3(0.2, 0.25, 0.35), gains);
    e.sky_vis = 1.0;
    let all = exterior_light(e, sun, moon, vec3(0.2, 0.25, 0.35), gains);
    e.sky_vis = share;
    let some = exterior_light(e, sun, moon, vec3(0.2, 0.25, 0.35), gains);
    said[id.x] = vec4(length(none - others), length(some - mix(none, all, share)), length(all - none), 0.0);
}";
    for (i, h) in ask_the_law(&device, &queue, ask).chunks(4).enumerate() {
        assert!(h[0] < 1e-5, "{i}: the other lights changed by {}", h[0]);
        assert!(h[1] < 1e-5, "{i}: not by the share seen, off by {}", h[1]);
        assert!(h[2] > 0.01, "{i}: the sky sends light: {}", h[2]);
    }
}

/// Haze in front of a fire has the fire's own colour, however strong the fire: over black it is the
/// lamp's hue, and over a dark log it adds the same light (docs/architecture/fire-light.md).
#[test]
fn haze_keeps_the_hue_of_its_lamp_at_any_strength() {
    let Some((device, queue)) = gpu() else {
        eprintln!("skipped: no graphics card");
        return;
    };
    // The burning wood pile of the Kharanos inn, from a spark to far past any fire.
    let ask = "
@compute @workgroup_size(64) fn ask(@builtin(global_invocation_id) id: vec3<u32>) {
    let strength = exp2(f32(id.x) * 0.25 - 8.0);
    let light = point_intensity(vec3(1.0, 0.295, 0.04) * strength) * 0.01;
    let log = vec3(0.14, 0.13, 0.12);
    let over_black = srgb_to_linear(add_light(vec3(0.0), light));
    let over_log = srgb_to_linear(add_light(log, light)) - srgb_to_linear(log);
    said[id.x] = vec4(over_black.gb / over_black.r, length(over_log - light) / length(light), over_black.r);
}";
    let linear = |x: f32| ((x + 0.055) / 1.055).powf(2.4);
    let (green, blue) = (linear(0.295), 0.04 / 12.92);
    let mut before = 0.0;
    for (i, h) in ask_the_law(&device, &queue, ask).chunks(4).enumerate() {
        assert!((h[0] / green - 1.0).abs() < 0.01, "{i}: green {}", h[0]);
        assert!((h[1] / blue - 1.0).abs() < 0.02, "{i}: blue {}", h[1]);
        assert!(h[2] < 0.02, "{i}: over a log {}", h[2]);
        assert!(h[3] > before, "{i}: a stronger fire, brighter haze");
        before = h[3];
    }
}

/// A square hangs over flat ground, posed by a bone that carries it three yards aside. It is a mover
/// from the start: the kept picture never holds it, and the shown one has it where the bone puts it,
/// though the box of its unposed shape is somewhere else.
#[test]
fn a_posed_shape_casts_where_its_bones_put_it() {
    let Some((device, queue)) = gpu() else {
        eprintln!("skipped: no graphics card");
        return;
    };
    let Some(mut pass) = NearMapPass::new(&device, &queue) else {
        eprintln!("skipped: the card draws no near map");
        return;
    };
    let view = CameraView {
        position: [9000.0, 5.0, -3000.0],
        forward: [1.0, 0.0, 0.0],
        up: [0.0, 1.0, 0.0],
        vertical_fov: 0.9,
        aspect: 1.6,
        picture: [0, 0],
        near: 0.1,
        view_distance: 300.0,
        // The first slice is the close-up around it.
        subject: [9000.0, 5.0, -3000.0],
        subject_reach: 10.0,
    };
    let texels = 512.0 / (1.0 + near_slices::MARGIN);
    let slices = near_slices::fit(&view, Vec3::Y, &near_slices::Extent::about(&view), texels);
    let bytes = |b: &[u8], usage| hold(&device, &queue, b, usage);
    // A vertex: its place, its four bones and their weights. All of it goes with the second bone.
    #[repr(C)]
    #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
    struct Vertex([f32; 3], [u16; 4], [f32; 4]);
    let corner = |x, z| Vertex([x, 0.0, z], [1, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]);
    let square = [
        corner(-1.0, -1.0),
        corner(1.0, -1.0),
        corner(1.0, 1.0),
        corner(-1.0, 1.0),
    ];
    let order: [u32; 6] = [0, 1, 2, 0, 2, 3];
    let vertices = bytes(bytemuck::cast_slice(&square), wgpu::BufferUsages::VERTEX);
    let indices = bytes(bytemuck::cast_slice(&order), wgpu::BufferUsages::INDEX);
    // The pose begins at row 5: a bone that changes nothing, then one that carries aside.
    let still = [
        [1.0f32, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ];
    let mut rows = vec![[0.0f32; 4]; 5];
    rows.extend(still);
    rows.extend(still);
    rows[8][3] = 3.0;
    let memory = bytes(bytemuck::cast_slice(&rows), wgpu::BufferUsages::STORAGE);

    let mut world = WorldTable::default();
    let material = world.create_material(MaterialData::default()).unwrap();
    let mesh = world
        .create_mesh(MeshData {
            shared: Handle::default(),
            indices: None,
            bounds: Bounds {
                min: [-1.0, 0.0, -1.0],
                max: [1.0, 0.0, 1.0],
            },
            bones: Some(BonesData {
                shared: Buffer::from(memory),
                joints: Mesh::ATTRIBUTE_JOINT_INDEX.id,
                weights: Mesh::ATTRIBUTE_JOINT_WEIGHT.id,
            }),
        })
        .unwrap();
    let middle = Vec3::new(9006.0, 0.0, -3000.0);
    let mut put = |size: f32, height: f32, pose| {
        let mut placement = at(middle.x, height, middle.z);
        placement.rows[0][0] = size;
        placement.rows[2][2] = size;
        world
            .create_instance(InstanceData {
                mesh,
                material,
                placement,
                foot: [0.0; 3],
                pose,
            })
            .unwrap()
    };
    // The ground is the same shape, not posed.
    put(2000.0, 0.0, render_records::Pose::default());
    let posed = render_records::Pose {
        first_row: 5,
        bones: 2,
        reach: 5.0,
    };
    let object = put(1.0, 40.0, posed);

    let mut table = Table::default();
    table.apply(world.take_changes(), 0.0);
    let lie = Lie {
        stride: std::mem::size_of::<Vertex>() as u64,
        position: 0,
        uv: None,
        bones: Some((12, 20)),
        indices: wgpu::IndexFormat::Uint32,
    };
    table.settle(|_| {
        Some(Place {
            block: (0, 0),
            base_vertex: 0,
            first_index: 0,
            index_count: 6,
            lie,
        })
    });
    assert_eq!(table.take_changed().len(), 1, "only the ground is kept");
    assert_eq!(table.mover_slices(&slices) & 1, 1, "the posed one moves");
    table.settle_movers(100.0);
    assert!(table.take_changed().is_empty(), "and never comes to rest");

    let size = wgpu::Extent3d {
        width: 512,
        height: 512,
        depth_or_array_layers: 2 * SLICES as u32,
    };
    let picture = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth32Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let shown = Shown {
        slices,
        ..Default::default()
    };
    let shown = bytes(bytemuck::bytes_of(&shown), wgpu::BufferUsages::STORAGE);
    let mut picker = Picker::new(&device);
    let mut encoder = device.create_command_encoder(&Default::default());
    let fresh = pass.follows_to_the_end();
    assert!(picker.encode(
        &mut table,
        slices,
        1,
        1,
        None,
        fresh,
        &device,
        &queue,
        &mut encoder
    ));
    let (parts, _) = table.part_draws(|_| Some((vertices.clone(), indices.clone())));
    pass.encode(
        &picker.lists(&table).unwrap(),
        &parts,
        Vec::new(),
        &shown,
        &picture,
        1,
        1,
        texels,
        &device,
        &mut encoder,
    );
    let out = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 512 * 512 * 4 * 2 * SLICES as u64,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        picture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &out,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(512 * 4),
                rows_per_image: Some(512),
            },
        },
        size,
    );
    queue.submit([encoder.finish()]);
    let depths = read_back(&device, &out);
    let s = slices[0];
    let height = |layer: usize, across: f32| {
        let p = middle + Vec3::new(across, 0.0, 0.3);
        let on = |r: &[f32; 4]| Vec3::new(r[0], r[1], r[2]).dot(p) + r[3];
        let x = (on(&s.rows[0]) / s.radius * 0.5 + 0.5) * 512.0;
        let y = (0.5 - on(&s.rows[1]) / s.radius * 0.5) * 512.0;
        let depth = depths[layer * 512 * 512 + y as usize * 512 + x as usize];
        depth * (s.radius + s.reach) - s.radius - s.rows[2][3]
    };
    assert!(
        height(0, 3.0).abs() < 0.05,
        "the kept picture is without it"
    );
    assert!(
        (height(SLICES, 3.0) - 40.0).abs() < 0.05,
        "where its bone is"
    );
    assert!(height(SLICES, 0.0).abs() < 0.05, "not where it was made");

    // It goes, and its row is free: nothing is left to draw or to redraw.
    world.release_instance(object);
    table.apply(world.take_changes(), 101.0);
    assert!(table.take_changed().is_empty());
    assert_eq!(table.mover_slices(&slices), 0);
}

/// Half-precision number `h`, as the sky visibility's picture holds it.
fn from_half(h: u16) -> f32 {
    let (power, rest) = (i32::from(h >> 10 & 31), f32::from(h & 1023));
    match power {
        0 => rest * 2f32.powi(-24),
        _ => (1.0 + rest / 1024.0) * 2f32.powi(power - 15),
    }
}

/// A low wall stands on open ground. The camera's depth is as far as things are; the open ground sees
/// the whole sky; and in front of the wall the ground sees what is left of an even sky over a wall as
/// high as that, which is known exactly: half of one more than the cosine of the angle to its top. What is behind
/// the camera is not drawn.
#[test]
fn the_ground_sees_the_sky_a_wall_leaves_it() {
    let Some((device, queue)) = gpu() else {
        eprintln!("skipped: no graphics card");
        return;
    };
    let Some(mut pass) = NearMapPass::new(&device, &queue) else {
        eprintln!("skipped: the card cannot follow a list");
        return;
    };
    let sky = SkyVisibilityPass::new(&device);
    let eye_at = Vec3::new(9000.0, 6.0, -3000.0);
    let view = CameraView {
        position: eye_at.to_array(),
        forward: Vec3::new(1.0, -1.0, 0.0).normalize().to_array(),
        up: Vec3::new(1.0, 1.0, 0.0).normalize().to_array(),
        vertical_fov: 0.9,
        aspect: 1.6,
        picture: [1600, 1000],
        near: 0.1,
        view_distance: 300.0,
        subject: [0.0; 3],
        subject_reach: 0.0,
    };
    assert_eq!(Eye::of(view, 0), None, "level 0 asks nothing");
    let card: [[f32; 3]; 4] = [
        [-1.0, 0.0, -1.0],
        [1.0, 0.0, -1.0],
        [1.0, 0.0, 1.0],
        [-1.0, 0.0, 1.0],
    ];
    let order: [u32; 6] = [0, 1, 2, 0, 2, 3];
    let bytes = |b: &[u8], usage| hold(&device, &queue, b, usage);
    let vertices = bytes(bytemuck::cast_slice(&card), wgpu::BufferUsages::VERTEX);
    let indices = bytes(bytemuck::cast_slice(&order), wgpu::BufferUsages::INDEX);
    let mut world = WorldTable::default();
    let material = world.create_material(MaterialData::default()).unwrap();
    let mesh = world
        .create_mesh(MeshData {
            shared: Handle::default(),
            indices: None,
            bounds: Bounds {
                min: [-1.0, 0.0, -1.0],
                max: [1.0, 0.0, 1.0],
            },
            bones: None,
        })
        .unwrap();
    let wall = |x: f32| {
        [
            [0.0, 0.0, 0.0, x],
            [0.5, 0.0, 0.0, 0.5],
            [0.0, 0.0, 40.0, -3000.0],
        ]
    };
    let ground = [
        [200.0, 0.0, 0.0, 9000.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 200.0, -3000.0],
    ];
    for rows in [ground, wall(9006.0), wall(8950.0)] {
        world
            .create_instance(InstanceData {
                mesh,
                material,
                placement: render_records::Placement { rows },
                foot: [0.0; 3],
                pose: Default::default(),
            })
            .unwrap();
    }
    let mut table = Table::default();
    table.apply(world.take_changes(), 0.0);
    table.settle(|_| {
        Some(Place {
            block: (0, 0),
            base_vertex: 0,
            first_index: 0,
            index_count: 6,
            lie: LIE,
        })
    });
    let mut picker = Picker::new(&device);
    let near = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: 4,
            height: 4,
            depth_or_array_layers: 2 * SLICES as u32,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth32Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let size = wgpu::Extent3d {
        width: 2560,
        height: 1440,
        depth_or_array_layers: 1,
    };
    let answer = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rg16Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    // More looks around a point come closer to the exact answer.
    for (level, off) in [(1, 0.075), (2, 0.045)] {
        let eye = Eye::of(view, level).unwrap();
        assert_eq!(eye.used(), [800.0, 500.0]);
        let shown = Shown {
            eye: view.position,
            ..Default::default()
        }
        .seen_by(Some(&eye));
        let shown = bytes(bytemuck::bytes_of(&shown), wgpu::BufferUsages::STORAGE);
        let mut encoder = device.create_command_encoder(&Default::default());
        assert!(picker.encode(
            &mut table,
            Default::default(),
            0,
            0,
            Some(eye.sides()),
            true,
            &device,
            &queue,
            &mut encoder
        ));
        let (parts, _) = table.part_draws(|_| Some((vertices.clone(), indices.clone())));
        let lists = picker.lists(&table).unwrap();
        let group = pass.encode(
            &lists,
            &parts,
            Vec::new(),
            &shown,
            &near,
            0,
            0,
            4.0,
            &device,
            &mut encoder,
        );
        pass.draw_eye(
            &lists,
            &parts,
            &group,
            &sky.eye_depth,
            eye.used(),
            &mut encoder,
        );
        let to = answer.create_view(&Default::default());
        sky.encode(&eye, &to, &device, &queue, &mut encoder);
        let out = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 2560 * 1440 * 4,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            answer.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &out,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(2560 * 4),
                    rows_per_image: None,
                },
            },
            size,
        );
        let counted = copy_counts(&picker, table.parts(), &device, &mut encoder).unwrap();
        queue.submit([encoder.finish()]);
        let counts = read_back(&device, &counted.buffer);
        let seen: u32 = counts[(EYE_LIST * table.parts()) as usize..]
            .iter()
            .map(|c| c.to_bits())
            .sum();
        assert_eq!(seen, 2, "the wall behind the camera is not drawn");
        let found = read_back(&device, &out);
        // The share of the sky a place sees, and how far off the picture says it is.
        let at = |p: Vec3| {
            let q = eye.clip() * (p - eye_at).extend(1.0);
            let x = (q.x / q.w * 0.5 + 0.5) * 800.0;
            let y = (0.5 - q.y / q.w * 0.5) * 500.0;
            let texel = found[y as usize * 2560 + x as usize].to_bits();
            let far = from_half((texel >> 16) as u16);
            assert!((far - q.w).abs() < 0.03 * q.w, "{far} for {}", q.w);
            from_half(texel as u16)
        };
        for z in [-3003.0, -3000.0, -2998.5] {
            let open = at(Vec3::new(9002.5, 0.0, z));
            assert!(open > 0.995, "open ground at level {level}: {open}");
            for away in [0.15f32, 0.3, 0.5, 1.0, 2.0] {
                let here = at(Vec3::new(9006.0 - away, 0.0, z));
                let exact = 0.5 * (1.0 + away / away.hypot(1.0));
                assert!(
                    (here - exact).abs() < off,
                    "level {level}, {away} yd: {here}, not {exact}"
                );
            }
        }
    }
}
