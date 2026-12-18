//! The picker, run on a real graphics card and compared with the same question asked one object
//! at a time here. Skipped where there is no graphics card.

use super::*;
use crate::world_table::WorldTable;
use bevy::math::{Affine3A, Quat, Vec3};
use render_records::{Blend, Bounds, CameraView, InstanceChange, InstanceData, MaterialData};

fn gpu() -> Option<(wgpu::Device, wgpu::Queue)> {
    use bevy::tasks::block_on;
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
    let adapter = block_on(instance.request_adapter(&Default::default())).ok()?;
    block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()
}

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
        near: 0.1,
        view_distance: 400.0,
    };
    let slices = near_slices::fit(&view, Vec3::new(0.4, 0.5, 0.3).normalize());

    let mut table = Table::default();
    table.apply(world.take_changes());
    let mut picker = Picker::new(&device);
    let mut encoder = device.create_command_encoder(&Default::default());
    assert!(!picker.encode(&mut table, slices, &device, &queue, &mut encoder));
    let ids = shared.each_ref().map(Handle::id);
    table.settle(|id| {
        let second = id == ids[1];
        Some(Place {
            block: (u32::from(second), 0),
            base_vertex: 40,
            first_index: 1000,
            index_count: 15_000,
        })
    });
    assert!(table.waiting.is_empty());
    assert!(picker.encode(&mut table, slices, &device, &queue, &mut encoder));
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
            let from = s * table.room as usize + table.block_starts.rows[block] as usize;
            for d in &draws[from..from + counts[s * 2 + block] as usize] {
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
        })
        .unwrap();
    let material = world.create_material(MaterialData::default()).unwrap();
    let object = world
        .create_instance(InstanceData {
            mesh,
            material,
            placement: Default::default(),
        })
        .unwrap();
    let mut table = Table::default();
    table.apply(world.take_changes());
    table.settle(|_| None);
    assert_eq!((table.waiting.len(), table.room), (1, 0));
    let place = Place {
        block: (3, 4),
        base_vertex: 0,
        first_index: 0,
        index_count: 12,
    };
    table.settle(|_| Some(place));
    assert_eq!((table.waiting.len(), table.room), (0, 1));
    assert_eq!(table.meshes.rows[0].index_count, 12, "all of the mesh");
    world.release_instance(object);
    world.release_mesh(mesh);
    table.apply(world.take_changes());
    table.settle(|_| None);
    assert_eq!(table.room, 0);
    assert!(table.blocks[0].is_none(), "an empty block is given back");
}
