//! The world table on the graphics card, and the picker that reads it
//! (docs/architecture/l3-sun-shadows.md, step L3.1).
//!
//! Once a frame the changes to the table are taken out of the [`Inbox`] and sent to the graphics
//! card: only the rows that changed. For each slice of the near map the slice keeper finds no longer
//! true, the picker then goes through every row on the graphics card and writes the list of objects
//! that slice needs; those slices are drawn from the lists in the same breath (`near_map`).
//!
//! A shape is drawn from the memory it is already in, so objects are listed per block: one pair of
//! vertex and index memory. Each block has two parts, its solid shapes and its cutouts, which are
//! drawn by different programs.

use std::collections::{BTreeSet, HashMap};
use std::ops::Deref;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use bevy::mesh::Mesh;
use bevy::prelude::*;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::extract_resource::extract_resource;
use bevy::render::mesh::allocator::MeshAllocator;
use bevy::render::mesh::{RenderMesh, RenderMeshBufferInfo};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::Buffer;
use bevy::render::renderer::{RenderDevice, RenderQueue};
use bevy::render::texture::GpuImage;
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderSystems};
use render_records::{CameraView, FrameWeather, SkySource};
use renderer::{BonesData, CallCounts, MeshData, Meter, TextureData};

use crate::bounced_light::{BouncedLight, BouncedLightSeen, Look, Sources};
use crate::eye::{Eye, EyePictures};
use crate::near_map::{widest_sway, Lie, Lists, NearMap, NearMapPass, PartDraws, Sampled, Shown};
use crate::near_slices::{self, Body, Extent, Quality, Region, Slice, SliceKeeper, SLICES};
use crate::world_table::{Changes, Held, InstanceRow, MaterialRow, CUTOUT};
use crate::{Inbox, SceneLight};
use ray_world::RayWorld;

pub(crate) mod ray_world;

/// A mesh's row on the graphics card. No indices: nothing to draw (yet).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
struct MeshRow {
    low: [f32; 3],
    first_index: u32,
    high: [f32; 3],
    index_count: u32,
    base_vertex: i32,
    block: u32,
    vertex_count: u32,
    unused: u32,
}

/// What the picker is asked, in a frame that draws a slice again.
#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Pick {
    instances: u32,
    parts: u32,
    room: u32,
    /// Which slices to pick still things for: bit `i` for slice `i`.
    redraw: u32,
    /// Which slices to pick movers for.
    movers: u32,
    /// The farthest the wind carries a leaf (yards); 0 while leaves hang still.
    sway: f32,
    unused: [u32; 2],
    slices: [Slice; SLICES],
    /// The sides of what the camera sees.
    eye: [[f32; 4]; 6],
}

/// The list of what the camera sees, after the slices' (`picker.wgsl`).
pub(crate) const EYE_LIST: u32 = 2 * SLICES as u32;
/// Two lists a slice, the still things, then the movers; and the camera's.
pub(crate) const LISTS: u32 = EYE_LIST + 1;

/// One indexed draw, as the graphics card reads it from a draw list.
pub(crate) const DRAW_BYTES: u64 = 20;
/// Objects per group of the picker (`picker.wgsl`).
const GROUP: u32 = 64;
/// Changed rows this close together are sent as one piece.
const GAP: u32 = 16;

/// A pair of vertex and index memory, by the allocator's numbers.
type Block = (u32, u32);

/// Where a mesh's whole shape sits on the graphics card.
#[derive(Clone, Copy, Debug)]
struct Place {
    block: Block,
    base_vertex: u32,
    first_index: u32,
    index_count: u32,
    vertex_count: u32,
    lie: Lie,
}

/// A block in use: which memory, how its vertices lie, and a mesh that is in it, by which the
/// allocator finds it.
#[derive(Clone, Copy, Debug)]
struct InUse {
    block: Block,
    lie: Lie,
    mesh: AssetId<Mesh>,
}

/// Rows kept both here and on the graphics card.
struct Rows<T> {
    label: &'static str,
    rows: Vec<T>,
    changed: BTreeSet<u32>,
    buffer: Option<wgpu::Buffer>,
}

impl<T: bytemuck::Pod + Default + PartialEq> Rows<T> {
    fn new(label: &'static str) -> Self {
        Self {
            label,
            rows: Vec::new(),
            changed: BTreeSet::new(),
            buffer: None,
        }
    }

    fn set(&mut self, index: u32, row: T) {
        let i = index as usize;
        if i >= self.rows.len() {
            self.rows.resize(i + 1, T::default());
        }
        if self.rows[i] != row {
            self.rows[i] = row;
            self.changed.insert(index);
        }
    }

    /// Sends the changed rows, or all of them into a larger buffer when they outgrew theirs.
    fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> &wgpu::Buffer {
        let size = std::mem::size_of::<T>() as u64;
        let needed = (self.rows.len() as u64).max(1) * size;
        if self.buffer.as_ref().is_none_or(|b| b.size() < needed) {
            let buffer = self
                .buffer
                .insert(device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(self.label),
                    size: needed.next_power_of_two().max(1024).next_multiple_of(size),
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }));
            queue.write_buffer(buffer, 0, bytemuck::cast_slice(&self.rows));
            self.changed.clear();
            return buffer;
        }
        let buffer = self.buffer.as_ref().expect("made above");
        let send = |from: u32, to: u32| {
            let rows = &self.rows[from as usize..=to as usize];
            queue.write_buffer(buffer, u64::from(from) * size, bytemuck::cast_slice(rows));
        };
        let mut piece: Option<(u32, u32)> = None;
        for i in std::mem::take(&mut self.changed) {
            piece = Some(match piece {
                Some((from, to)) if i - to <= GAP => (from, i),
                Some((from, to)) => {
                    send(from, to);
                    (i, i)
                }
                None => (i, i),
            });
        }
        if let Some((from, to)) = piece {
            send(from, to);
        }
        buffer
    }
}

/// The world table on the graphics card.
struct Table {
    meshes: Rows<MeshRow>,
    materials: Rows<MaterialRow>,
    instances: Rows<InstanceRow>,
    /// Each part's first draw within a slice's room.
    part_starts: Rows<u32>,
    /// What the calls say of each material. Its row in `materials` casts nothing until its texture
    /// is on the graphics card.
    surfaces: Vec<MaterialRow>,
    /// The textures, by row, and whether each is on the graphics card.
    textures: Vec<Option<(TextureData, bool)>>,
    /// The shapes behind `meshes`.
    shapes: Vec<Option<MeshData>>,
    /// Meshes whose shape is not on the graphics card yet.
    waiting: BTreeSet<u32>,
    /// The blocks in use, by the number the rows carry; a hole is free to reuse.
    blocks: Vec<Option<InUse>>,
    /// The table changed, so the room for draws must be shared out again.
    stale: bool,
    /// Draws each slice has room for: every object that could be drawn.
    room: u32,
    /// The boxes of the objects added, moved or taken away since the slice keeper last asked.
    changed: Vec<Region>,
    /// The box around all that stands in the world. What moves by itself is not counted: past the
    /// box it still casts, as if it stood at its side.
    extent: Extent,
    /// Something came to the box's side or past it, or left from there, so it must be measured again.
    outgrown: bool,
    /// The movers, by row, with when each last moved (seconds on the adapter's clock).
    movers: HashMap<u32, f64>,
    /// The objects whose material sways, by row. While the wind blows they are movers too.
    swaying: BTreeSet<u32>,
    /// The posed objects, by row. They are always movers: their bones move with no call.
    posed: BTreeSet<u32>,
    /// The memory every posed object's bones are in.
    bones: Option<Buffer>,
    /// The farthest the wind carries a leaf now (yards); 0 while leaves hang still.
    sway: f32,
    /// The rows whose object changed, or whose shape arrived, since the ray world last asked.
    touched: BTreeSet<u32>,
}

/// A mover that has not moved for this long (seconds) is still again, and goes into the kept picture.
pub(crate) const STILL_AFTER: f64 = 1.0;

impl Default for Table {
    fn default() -> Self {
        Self {
            meshes: Rows::new("world_table_meshes"),
            materials: Rows::new("world_table_materials"),
            instances: Rows::new("world_table_instances"),
            part_starts: Rows::new("world_table_part_starts"),
            surfaces: Vec::new(),
            textures: Vec::new(),
            shapes: Vec::new(),
            waiting: BTreeSet::new(),
            blocks: Vec::new(),
            stale: false,
            room: 0,
            changed: Vec::new(),
            extent: Extent::NONE,
            outgrown: false,
            movers: HashMap::new(),
            swaying: BTreeSet::new(),
            posed: BTreeSet::new(),
            bones: None,
            sway: 0.0,
            touched: BTreeSet::new(),
        }
    }
}

impl Table {
    /// Takes in the frame's changes; `now` is the adapter's clock, in seconds.
    fn apply(&mut self, mut changes: Changes, now: f64) {
        self.stale |= !changes.meshes.is_empty()
            || !changes.materials.is_empty()
            || !changes.instances.is_empty();
        for (i, texture) in std::mem::take(&mut changes.textures) {
            put(&mut self.textures, i, texture.map(|t| (t, false)));
        }
        let touched: Vec<u32> = changes.instances.iter().map(|(i, _)| *i).collect();
        self.touched.extend(&touched);
        // An object whose place alone changed is a mover: it leaves the kept picture once, and is
        // then drawn on top of it each frame. A mover's changes touch no kept picture.
        let mut movers = BTreeSet::new();
        for (i, row) in &mut changes.instances {
            let old = self.instances.rows.get(*i as usize).copied();
            let was = self.movers.contains_key(i);
            if row.bones > 0 {
                // It leaves the kept picture once, where its row held something still before.
                if let Some(old) = old.filter(|o| o.mover == 0) {
                    self.note(&old);
                }
                self.movers.remove(i);
                self.posed.insert(*i);
                row.mover = 1;
                self.instances.set(*i, *row);
                movers.insert(*i);
                continue;
            }
            if self.posed.remove(i) {
                // It was in no kept picture; what takes its row starts anew.
                self.instances.set(*i, InstanceRow::default());
                if *row == InstanceRow::default() {
                    movers.insert(*i);
                }
                continue;
            }
            if *row == InstanceRow::default() {
                if was {
                    self.movers.remove(i);
                    self.instances.set(*i, *row);
                    movers.insert(*i);
                }
                continue;
            }
            let moved = old.is_some_and(|o| {
                o.placement != row.placement
                    && (o.mesh, o.material, o.visible) == (row.mesh, row.material, row.visible)
            });
            if !(was || moved) {
                continue;
            }
            if !was {
                if let Some(old) = old {
                    self.note(&old);
                }
            }
            if moved || !was {
                self.movers.insert(*i, now);
            }
            row.mover = 1;
            self.instances.set(*i, *row);
            movers.insert(*i);
        }
        changes.instances.retain(|(i, _)| !movers.contains(i));
        // Where something leaves or changes, while the rows still say what was drawn there.
        let meshes: BTreeSet<u32> = changes.meshes.iter().map(|(i, _)| *i).collect();
        let materials: BTreeSet<u32> = changes
            .materials
            .iter()
            .filter(|(i, row)| self.surfaces.get(*i as usize) != Some(row))
            .map(|(i, _)| *i)
            .collect();
        self.note_users(|row| meshes.contains(&row.mesh) || materials.contains(&row.material));
        for (i, row) in &changes.instances {
            if let Some(old) = self.instances.rows.get(*i as usize).copied() {
                if old != *row {
                    self.note(&old);
                }
            }
        }
        for (i, shape) in changes.meshes {
            // Until it is found on the graphics card, its row says there is nothing to draw.
            self.meshes.set(i, MeshRow::default());
            if shape.is_some() {
                self.waiting.insert(i);
            } else {
                self.waiting.remove(&i);
            }
            if let Some(b) = shape.as_ref().and_then(|s| s.bones.as_ref()) {
                self.bones = Some(b.shared.clone());
            }
            put(&mut self.shapes, i, shape);
        }
        for (i, row) in changes.materials {
            put(&mut self.surfaces, i, row);
            self.show_material(i);
        }
        for (i, row) in changes.instances {
            if self.instances.rows.get(i as usize) != Some(&row) {
                self.note(&row);
            }
            self.instances.set(i, row);
        }
        if !materials.is_empty() {
            let rows = self.instances.rows.iter().enumerate();
            let users = rows.filter(|(_, row)| materials.contains(&row.material));
            self.touched.extend(users.map(|(i, _)| i as u32));
        }
        // A material that now casts, or casts no more, changes what its users draw.
        self.note_users(|row| materials.contains(&row.material));
        for i in touched {
            let row = self.instances.rows.get(i as usize).copied();
            if row.is_some_and(|r| r != InstanceRow::default() && self.surface(&r).sways == 1) {
                self.swaying.insert(i);
            } else {
                self.swaying.remove(&i);
            }
        }
    }

    /// What the calls say of an object's material.
    fn surface(&self, row: &InstanceRow) -> MaterialRow {
        (self.surfaces.get(row.material as usize))
            .copied()
            .unwrap_or_default()
    }

    /// The objects that stop light now: each must be in the ray world, or be known not to be yet.
    fn stopping_light(&self) -> usize {
        (self.instances.rows.iter())
            .filter(|r| r.visible == 1 && self.surface(r).casts != 0)
            .count()
    }

    /// Whether the wind moves an object now, which makes it a mover.
    fn sways(&self, row: &InstanceRow) -> bool {
        self.sway > 0.0 && self.surface(row).sways == 1
    }

    /// Writes a material's row: it casts nothing while its texture is not on the graphics card.
    fn show_material(&mut self, i: u32) {
        let mut row = self.surfaces[i as usize];
        let texture = self.textures.get(row.texture as usize);
        let there = texture.is_some_and(|t| t.as_ref().is_some_and(|(_, there)| *there));
        if row.casts == CUTOUT && !there {
            row.casts = 0;
        }
        self.materials.set(i, row);
    }

    /// The wind rises or falls: `widest` is the farthest it carries a leaf now, in yards. When it
    /// starts to blow, what sways leaves the kept pictures; when it stops, it goes back into them.
    fn set_sway(&mut self, widest: f32) {
        let turned = (self.sway > 0.0) != (widest > 0.0);
        self.sway = widest;
        if turned {
            let found: Vec<Region> = (self.swaying.iter())
                .filter_map(|i| self.region(self.instances.rows.get(*i as usize)?))
                .collect();
            self.changed.extend(found);
        }
    }

    /// Looks for the textures not on the graphics card yet; `there` is asked by row and image. The
    /// cutouts of one that is found now draw.
    fn settle_textures(&mut self, there: impl Fn(u32, AssetId<Image>) -> bool) {
        let mut found = BTreeSet::new();
        for (i, texture) in self.textures.iter_mut().enumerate() {
            if let Some((data, ready @ false)) = texture {
                *ready = there(i as u32, data.shared.id());
                if *ready {
                    found.insert(i as u32);
                }
            }
        }
        if found.is_empty() {
            return;
        }
        let shown: BTreeSet<u32> = (self.surfaces.iter().enumerate())
            .filter(|(_, s)| s.casts == CUTOUT && found.contains(&s.texture))
            .map(|(i, _)| i as u32)
            .collect();
        for &i in &shown {
            self.show_material(i);
        }
        self.stale = true;
        self.note_users(|row| shown.contains(&row.material));
    }

    /// Movers that have been still for [`STILL_AFTER`] go into the kept picture.
    fn settle_movers(&mut self, now: f64) {
        let still: Vec<u32> = (self.movers.iter())
            .filter(|(_, at)| now - **at > STILL_AFTER)
            .map(|(i, _)| *i)
            .collect();
        for i in still {
            self.movers.remove(&i);
            let Some(mut row) = self.instances.rows.get(i as usize).copied() else {
                continue;
            };
            row.mover = 0;
            self.instances.set(i, row);
            self.note(&row);
        }
    }

    /// The slices a mover's shadow can fall into (bit `i` for slice `i`).
    fn mover_slices(&self, slices: &[Slice; SLICES]) -> u32 {
        let swaying = self.swaying.iter().filter(|_| self.sway > 0.0);
        let mut found = 0u32;
        for i in self.movers.keys().chain(&self.posed).chain(swaying) {
            if found == (1 << SLICES) - 1 {
                break;
            }
            let row = self.instances.rows.get(*i as usize);
            let Some(region) = row.and_then(|row| self.region(row)) else {
                continue;
            };
            for (s, slice) in slices.iter().enumerate() {
                if found & (1 << s) == 0 && region.touches(slice) {
                    found |= 1 << s;
                }
            }
        }
        found
    }

    /// Notes the box of an object that is drawn, as its row says. What sways or is
    /// posed is in no kept picture.
    fn note(&mut self, row: &InstanceRow) {
        if row.bones > 0 {
            return;
        }
        if let Some(region) = self.region(row) {
            self.outgrown |= !self.extent.holds(&region);
            if !self.sways(row) {
                self.changed.push(region);
            }
        }
    }

    /// Notes the box of every drawn object whose row `uses` names.
    fn note_users(&mut self, uses: impl Fn(&InstanceRow) -> bool) {
        let found: Vec<InstanceRow> = (self.instances.rows.iter())
            .filter(|row| uses(row))
            .copied()
            .collect();
        for row in &found {
            self.note(row);
        }
    }

    /// An object's box in the world, as `picker.wgsl` takes it; `None` when it is hidden or its shape
    /// is not on the graphics card, so it draws nothing.
    fn region(&self, row: &InstanceRow) -> Option<Region> {
        let mesh = self.meshes.rows.get(row.mesh as usize)?;
        if row.visible == 0 || mesh.index_count == 0 {
            return None;
        }
        let (low, high) = if row.bones > 0 {
            (Vec3::splat(-row.reach), Vec3::splat(row.reach))
        } else {
            (Vec3::from_array(mesh.low), Vec3::from_array(mesh.high))
        };
        let middle = (0.5 * (low + high)).extend(1.0);
        let half = 0.5 * (high - low);
        let rows = row.placement.map(Vec4::from_array);
        let column = |c: usize| Vec3::new(rows[0][c], rows[1][c], rows[2][c]);
        Some(Region {
            centre: Vec3::new(
                rows[0].dot(middle),
                rows[1].dot(middle),
                rows[2].dot(middle),
            ),
            sides: [half.x * column(0), half.y * column(1), half.z * column(2)],
            sway: if self.sways(row) { self.sway } else { 0.0 },
        })
    }

    /// The box around all that stands in the world, measured again only when it may have changed.
    fn extent(&mut self) -> Extent {
        if std::mem::take(&mut self.outgrown) {
            let standing = self.instances.rows.iter();
            self.extent = Extent::around(
                standing
                    .filter(|row| row.bones == 0 && row.mover == 0)
                    .filter_map(|row| self.region(row)),
            );
        }
        self.extent
    }

    /// The boxes noted since the last time.
    fn take_changed(&mut self) -> Vec<Region> {
        std::mem::take(&mut self.changed)
    }

    /// Looks for the waiting shapes on the graphics card, then shares out the room for draws.
    fn settle(&mut self, place: impl Fn(&MeshData) -> Option<Place>) {
        let mut found = Vec::new();
        for &i in &self.waiting {
            let Some(shape) = &self.shapes[i as usize] else {
                continue;
            };
            if let Some(p) = place(shape) {
                found.push((i, p));
            }
        }
        let shown: BTreeSet<u32> = found.iter().map(|(i, _)| *i).collect();
        for (i, p) in found {
            self.waiting.remove(&i);
            self.stale = true;
            let Some(shape) = self.shapes[i as usize].clone() else {
                continue;
            };
            let block = self.block_number(InUse {
                block: p.block,
                lie: p.lie,
                mesh: shape.shared.id(),
            });
            let part = shape.indices.clone().unwrap_or(0..p.index_count);
            self.meshes.set(
                i,
                MeshRow {
                    low: shape.bounds.min,
                    first_index: p.first_index + part.start,
                    high: shape.bounds.max,
                    index_count: part.end.min(p.index_count).saturating_sub(part.start),
                    base_vertex: p.base_vertex as i32,
                    block,
                    vertex_count: p.vertex_count,
                    unused: 0,
                },
            );
        }
        // Their objects now draw.
        if !shown.is_empty() {
            let rows = self.instances.rows.iter().enumerate();
            let users = rows.filter(|(_, row)| shown.contains(&row.mesh));
            self.touched.extend(users.map(|(i, _)| i as u32));
            self.note_users(|row| shown.contains(&row.mesh));
        }
        if std::mem::take(&mut self.stale) {
            self.share_room();
        }
    }

    fn block_number(&mut self, block: InUse) -> u32 {
        let at = self
            .blocks
            .iter()
            .position(|b| b.is_some_and(|b| b.block == block.block))
            .or_else(|| self.blocks.iter().position(Option::is_none))
            .unwrap_or_else(|| {
                self.blocks.push(None);
                self.blocks.len() - 1
            });
        self.blocks[at] = Some(block);
        at as u32
    }

    /// How many parts the blocks have: two each.
    fn parts(&self) -> u32 {
        2 * self.blocks.len() as u32
    }

    /// Gives each part room for every object in it, so a draw list can never overflow, and frees
    /// the blocks nothing is in.
    fn share_room(&mut self) {
        let mut used = vec![None; self.blocks.len()];
        for (m, shape) in self.meshes.rows.iter().zip(&self.shapes) {
            if let Some(shape) = shape.as_ref().filter(|_| m.index_count > 0) {
                used[m.block as usize] = Some(shape.shared.id());
            }
        }
        for (block, used) in self.blocks.iter_mut().zip(used) {
            // The mesh it was found by may be gone; one that is still there takes over.
            *block = block.zip(used).map(|(b, mesh)| InUse { mesh, ..b });
        }
        let mut objects = vec![0u32; self.parts() as usize];
        for row in &self.instances.rows {
            // A free row names mesh 0, so it may take room it will not use.
            let mesh = self.meshes.rows.get(row.mesh as usize);
            let casts = (self.materials.rows.get(row.material as usize)).map_or(0, |m| m.casts);
            if let Some(m) = mesh.filter(|m| m.index_count > 0 && casts > 0) {
                objects[(2 * m.block + casts - 1) as usize] += 1;
            }
        }
        self.room = 0;
        for (i, n) in objects.into_iter().enumerate() {
            self.part_starts.set(i as u32, self.room);
            self.room += n;
        }
    }

    /// The parts of each block in use, with their place in the draw lists, and whether all of them
    /// were found. `memory` finds the vertex and index memory a mesh is in.
    fn part_draws(
        &self,
        memory: impl Fn(AssetId<Mesh>) -> Option<(wgpu::Buffer, wgpu::Buffer)>,
    ) -> (Vec<PartDraws>, bool) {
        let starts = &self.part_starts.rows[..self.parts() as usize];
        let mut parts = Vec::new();
        let mut all = true;
        for (i, b) in self.blocks.iter().enumerate() {
            let Some(b) = b else { continue };
            let Some((vertices, indices)) = memory(b.mesh) else {
                all = false;
                continue;
            };
            for cutouts in [false, true] {
                // A card with no texture coordinates cannot be cut out: better no shadow than a box.
                if cutouts && b.lie.uv.is_none() {
                    continue;
                }
                let number = 2 * i + usize::from(cutouts);
                let first = starts[number];
                let end = starts.get(number + 1).copied().unwrap_or(self.room);
                parts.push(PartDraws {
                    number: number as u32,
                    cutouts,
                    lie: b.lie,
                    vertices: vertices.clone(),
                    indices: indices.clone(),
                    first,
                    room: end - first,
                });
            }
        }
        (parts, all)
    }
}

/// Puts `value` in row `i`, making room for it.
fn put<T: Default>(rows: &mut Vec<T>, i: u32, value: T) {
    let i = i as usize;
    if i >= rows.len() {
        rows.resize_with(i + 1, T::default);
    }
    rows[i] = value;
}

/// The picker's program and the lists it writes.
struct Picker {
    /// Picks for the slices.
    pipeline: wgpu::ComputePipeline,
    /// Picks for the camera.
    eye: wgpu::ComputePipeline,
    pick: wgpu::Buffer,
    draws: Option<wgpu::Buffer>,
    counts: Option<wgpu::Buffer>,
}

impl Picker {
    fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("world_table_picker"),
            source: wgpu::ShaderSource::Wgsl(include_str!("picker.wgsl").into()),
        });
        let program = |entry| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("world_table_picker"),
                layout: None,
                module: &shader,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        Self {
            pipeline: program("main"),
            eye: program("eye"),
            pick: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("world_table_pick"),
                size: std::mem::size_of::<Pick>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            draws: None,
            counts: None,
        }
    }

    /// Writes into `encoder` the work that fills the still list of each slice in `redraw` (bit `i`
    /// for slice `i`) and the movers list of each in `movers`, and the camera's list when it is asked
    /// for with the sides of what `eye` sees; with `fresh` the lists hold nothing else.
    /// `false` when there is nothing to pick from.
    #[allow(clippy::too_many_arguments)]
    fn encode(
        &mut self,
        table: &mut Table,
        slices: [Slice; SLICES],
        redraw: u32,
        movers: u32,
        eye: Option<[[f32; 4]; 6]>,
        fresh: bool,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
    ) -> bool {
        // The table is sent whether or not anything is picked, so changes never pile up.
        let instances = table.instances.rows.len() as u32;
        let parts = table.parts();
        let buffers = [
            table.instances.upload(device, queue).clone(),
            table.meshes.upload(device, queue).clone(),
            table.materials.upload(device, queue).clone(),
            table.part_starts.upload(device, queue).clone(),
        ];
        if table.room == 0 {
            return false;
        }
        if redraw == 0 && movers == 0 && eye.is_none() {
            return true;
        }
        let pick = Pick {
            instances,
            parts,
            room: table.room,
            redraw,
            movers,
            sway: table.sway,
            unused: [0; 2],
            slices,
            eye: eye.unwrap_or_default(),
        };
        queue.write_buffer(&self.pick, 0, bytemuck::bytes_of(&pick));
        let list = |held: &mut Option<wgpu::Buffer>, label, needed: u64| {
            if held.as_ref().is_none_or(|b| b.size() < needed) {
                *held = Some(device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(label),
                    size: needed.next_power_of_two().next_multiple_of(DRAW_BYTES),
                    usage: wgpu::BufferUsages::STORAGE
                        | wgpu::BufferUsages::INDIRECT
                        | wgpu::BufferUsages::COPY_DST
                        | wgpu::BufferUsages::COPY_SRC,
                    mapped_at_creation: false,
                }));
            }
            held.clone().expect("made above")
        };
        let room = u64::from(LISTS) * u64::from(table.room) * DRAW_BYTES;
        let draws = list(&mut self.draws, "world_table_draws", room);
        let kinds = u64::from(LISTS) * u64::from(parts) * 4;
        let counts = list(&mut self.counts, "world_table_draw_counts", kinds);
        let bound = [
            &self.pick,
            &buffers[0],
            &buffers[1],
            &buffers[2],
            &buffers[3],
            &draws,
            &counts,
        ];
        let entries: Vec<_> = bound
            .iter()
            .enumerate()
            .map(|(i, b)| wgpu::BindGroupEntry {
                binding: i as u32,
                resource: b.as_entire_binding(),
            })
            .collect();
        let group = |program: &wgpu::ComputePipeline| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("world_table_picker"),
                layout: &program.get_bind_group_layout(0),
                entries: &entries,
            })
        };
        encoder.clear_buffer(&counts, 0, None);
        if fresh {
            encoder.clear_buffer(&draws, 0, None);
        }
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("world_table_picker"),
            timestamp_writes: None,
        });
        if redraw != 0 || movers != 0 {
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &group(&self.pipeline), &[]);
            pass.dispatch_workgroups(instances.div_ceil(GROUP), SLICES as u32, 2);
        }
        if eye.is_some() {
            pass.set_pipeline(&self.eye);
            pass.set_bind_group(0, &group(&self.eye), &[]);
            pass.dispatch_workgroups(instances.div_ceil(GROUP), 1, 1);
        }
        true
    }

    /// The lists as last written, for the pass that follows them.
    fn lists<'a>(&'a self, table: &'a Table) -> Option<Lists<'a>> {
        Some(Lists {
            instances: table.instances.buffer.as_ref()?,
            materials: table.materials.buffer.as_ref()?,
            bones: table.bones.as_deref(),
            draws: self.draws.as_ref()?,
            counts: self.counts.as_ref()?,
            room: table.room,
            parts: table.parts(),
        })
    }
}

/// A copy of the draw counts on its way back, for the readout.
struct Readback {
    buffer: wgpu::Buffer,
    parts: usize,
    /// Its map was asked for, once the frame that fills it was sent.
    mapping: bool,
    arrived: Arc<AtomicBool>,
}

/// The adapter's half in Bevy's render world.
#[derive(Resource)]
pub(crate) struct GpuWorld {
    inbox: Inbox,
    meter: Option<Meter>,
    table: Table,
    picker: Option<Picker>,
    near_map: Option<NearMapPass>,
    /// `None` where the graphics card cannot trace rays.
    rays: Option<RayWorld>,
    bounced: Option<BouncedLight>,
    /// This frame's light, as the rays use it.
    sources: Sources,
    /// When the last frame's bounced light was found, on the adapter's clock.
    bounced_at: f64,
    /// The world as the camera sees it.
    eye_pictures: Option<EyePictures>,
    /// The camera, while it has a picture.
    looking: Option<Eye>,
    /// The graphics card cannot draw the near map, and it has been said.
    cannot: bool,
    /// There are more textures than the card can cut shapes to, and it has been said.
    too_many: bool,
    /// This frame's weather: the last submitted.
    weather: FrameWeather,
    /// The body the map is drawn from, and the direction toward it.
    body: Option<(Body, Vec3)>,
    /// Where the camera stands.
    eye: [f32; 3],
    /// What this frame's map is asked to show: the camera, the body and its light, the quality.
    wanted: Option<Wanted>,
    /// Which slices are still true from earlier frames.
    keeper: SliceKeeper,
    /// The picture the kept slices are in: another one holds none of them.
    picture: Option<wgpu::Texture>,
    /// The counts did not add up, and it has been said.
    told: bool,
    /// `WOW_WORLD_TABLE=1`: print the table and the picks every [`READOUT_FRAMES`].
    readout: bool,
    frame: u32,
    readback: Option<Readback>,
    /// The adapter's clock, for how long a mover has been still.
    clock: std::time::Instant,
}

/// The frame's near map work, handed to the render graph by [`NearMapNode`] in front of the
/// cameras, so the frame's GPU time includes it. Each piece goes by the name it is timed under.
#[derive(Resource, Default)]
struct NearMapWork(std::sync::Mutex<Vec<(&'static str, wgpu::CommandBuffer)>>);

/// The render graph's node for the near map: it runs before the cameras draw.
#[derive(Debug, Hash, PartialEq, Eq, Clone, bevy::render::render_graph::RenderLabel)]
pub struct NearMapLabel;

struct NearMapNode;

impl bevy::render::render_graph::Node for NearMapNode {
    fn run(
        &self,
        _graph: &mut bevy::render::render_graph::RenderGraphContext,
        context: &mut bevy::render::renderer::RenderContext,
        world: &World,
    ) -> Result<(), bevy::render::render_graph::NodeRunError> {
        let work = world
            .resource::<NearMapWork>()
            .0
            .lock()
            .map(|mut w| std::mem::take(&mut *w))
            .unwrap_or_default();
        // Records nothing unless the frame is being timed (`RenderDiagnosticsPlugin`).
        let timer = context.diagnostic_recorder();
        for (name, piece) in work {
            let span = timer.time_span(context.command_encoder(), name);
            context.add_command_buffer(piece);
            span.end(context.command_encoder());
        }
        Ok(())
    }
}

const READOUT_FRAMES: u32 = 120;

/// What a frame's map is asked to show.
struct Wanted {
    view: CameraView,
    body: Body,
    toward: Vec3,
    quality: Quality,
}

/// Adds the table and the picker to Bevy's render world; a program without one has no graphics
/// card to keep them on.
pub(crate) fn build(app: &mut App, inbox: Inbox, meter: Option<Meter>) {
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
        return;
    };
    render_app
        .insert_resource(GpuWorld {
            inbox,
            meter,
            table: Table::default(),
            picker: None,
            near_map: None,
            rays: None,
            bounced: None,
            sources: Sources::default(),
            bounced_at: 0.0,
            eye_pictures: None,
            looking: None,
            cannot: false,
            too_many: false,
            weather: FrameWeather::default(),
            body: None,
            eye: [0.0; 3],
            wanted: None,
            keeper: SliceKeeper::default(),
            picture: None,
            told: false,
            readout: std::env::var_os("WOW_WORLD_TABLE").is_some(),
            frame: 0,
            readback: None,
            clock: std::time::Instant::now(),
        })
        .add_systems(
            ExtractSchedule,
            (
                take_changes,
                extract_resource::<NearMap>,
                extract_resource::<BouncedLightSeen>,
            ),
        )
        .add_systems(bevy::render::RenderStartup, ready_for_rays)
        .add_systems(Render, pick.in_set(RenderSystems::PrepareResources));
    build_graph(app);
}

/// Puts the near map's node in front of the cameras. A plugin that orders its own nodes by it (the
/// GPU meter) does so at its `finish`, after ours. A render world without a graph draws no cameras,
/// and has nothing to put the near map before.
fn build_graph(app: &mut App) {
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
        return;
    };
    let world = render_app.world_mut();
    world.init_resource::<NearMapWork>();
    let Some(mut graph) = world.get_resource_mut::<bevy::render::render_graph::RenderGraph>()
    else {
        return;
    };
    graph.add_node(NearMapLabel, NearMapNode);
    graph.add_node_edge(NearMapLabel, bevy::render::graph::CameraDriverLabel);
}

/// Makes the ray world, and asks for the world's vertices to be kept where rays can read them. It runs
/// before the first of them is sent to the graphics card.
fn ready_for_rays(
    mut world: ResMut<GpuWorld>,
    mut allocator: ResMut<MeshAllocator>,
    device: Res<RenderDevice>,
) {
    world.rays = RayWorld::new(device.wgpu_device());
    if world.rays.is_some() {
        allocator.extra_buffer_usages |= RayWorld::memory_needs();
    }
}

/// What the interface's counts say the table holds.
fn expected(c: &CallCounts) -> Held {
    Held {
        meshes: c.create_mesh.wrapping_sub(c.release_mesh),
        textures: c.create_texture.wrapping_sub(c.release_texture),
        materials: c.create_material.wrapping_sub(c.release_material),
        instances: c.create_instance.wrapping_sub(c.release_instance),
    }
}

/// Takes the frame's calls out of the inbox. The game stands still while this runs, so the counts
/// at the interface and the table are of the same moment, and must agree.
fn take_changes(mut world: ResMut<GpuWorld>, scene: Extract<Res<SceneLight>>) {
    let w = &mut *world;
    let (changes, held, view, weather) = w.inbox.with(|p| {
        let changes = p.world.take_changes();
        (changes, p.world.held(), p.view.take(), p.weather.take())
    });
    w.weather = weather.unwrap_or(w.weather);
    // Before this frame's changes: the rays have taken in all that came before them.
    if w.readout && w.frame.is_multiple_of(READOUT_FRAMES) {
        if let Some(rays) = &w.rays {
            let (found, stopping) = (rays.standing(), w.table.stopping_light());
            let sum = found.there + found.waiting + found.far;
            info!(
                "ray world: {found:?}, {} with the {stopping} objects that stop light; {} triangles",
                if sum == stopping { "adds up" } else { "DOES NOT add up" },
                rays.triangles(),
            );
        }
    }
    w.table.set_sway(widest_sway(w.weather.wind.leaf_sway));
    let now = w.clock.elapsed().as_secs_f64();
    w.table.apply(changes, now);
    w.table.settle_movers(now);
    let light = &scene.frame;
    w.body =
        near_slices::body_up(&light.sun, &light.moon).map(|now| near_slices::steady(w.body, now));
    let sent = |s: &SkySource| Vec3::from_array(s.colour) * s.strength;
    w.sources = Sources {
        sky: Vec3::from_array(light.sky),
        body: near_slices::body_up(&light.sun, &light.moon).map(|(which, toward)| match which {
            Body::Sun => (toward, sent(&light.sun)),
            Body::Moon => (toward, sent(&light.moon)),
        }),
        lamps: scene.table.as_slice().to_vec(),
    };
    w.eye = view.as_ref().map_or(w.eye, |v| v.position);
    w.looking = view.and_then(Eye::of);
    w.wanted = view.zip(w.body).map(|(view, (body, toward))| Wanted {
        view,
        body,
        toward,
        quality: Quality::of(light.sun_shadows),
    });
    let Some(counted) = w.meter.as_ref().map(|m| expected(&m.counts())) else {
        return;
    };
    if counted != held && !w.told {
        w.told = true;
        error!("world table: the calls do not add up: {counted:?} at the interface, {held:?} held");
    }
    if w.readout && w.frame.is_multiple_of(READOUT_FRAMES) {
        info!(
            "world table: {held:?}, calls {}; {} mesh(es) waiting, {} block(s)",
            if counted == held {
                "add up"
            } else {
                "DO NOT add up"
            },
            w.table.waiting.len(),
            w.table.blocks.iter().flatten().count(),
        );
    }
}

/// How a mesh's vertices and indices lie in memory; `None` for one that is not indexed, or that is
/// said to have bones and has none.
fn lie(mesh: &RenderMesh, bones: Option<&BonesData>) -> Option<(Lie, u32)> {
    let RenderMeshBufferInfo::Indexed {
        count,
        index_format,
    } = mesh.buffer_info
    else {
        return None;
    };
    let layout = mesh.layout.0.layout();
    let at = mesh
        .layout
        .0
        .attribute_ids()
        .iter()
        .position(|id| *id == Mesh::ATTRIBUTE_POSITION.id)?;
    let offset_of = |id, format| {
        (mesh.layout.0.attribute_ids().iter())
            .position(|have| *have == id)
            .map(|at| layout.attributes[at])
            .filter(|a| a.format == format)
            .map(|a| a.offset)
    };
    let bones = match bones {
        Some(b) => Some((
            offset_of(b.joints, wgpu::VertexFormat::Uint16x4)?,
            offset_of(b.weights, wgpu::VertexFormat::Float32x4)?,
        )),
        None => None,
    };
    let lie = Lie {
        stride: layout.array_stride,
        position: layout.attributes[at].offset,
        uv: offset_of(Mesh::ATTRIBUTE_UV_0.id, wgpu::VertexFormat::Float32x2),
        bones,
        indices: index_format,
    };
    Some((lie, count))
}

/// Sends the changes to the graphics card, runs the picker and draws the near map.
fn pick(
    mut world: ResMut<GpuWorld>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    allocator: Res<MeshAllocator>,
    meshes: Res<RenderAssets<RenderMesh>>,
    images: Res<RenderAssets<GpuImage>>,
    // Required: without it no surface is drawn right, so a lost hand-over must not pass silently.
    map: Res<NearMap>,
    seen: Res<BouncedLightSeen>,
    work: Res<NearMapWork>,
) {
    let w = &mut *world;
    w.frame = w.frame.wrapping_add(1);
    // Last frame's copy of the counts was sent with the frame's graph: now it can be read.
    if let Some(r) = w.readback.as_mut().filter(|r| !r.mapping) {
        r.mapping = true;
        let arrived = r.arrived.clone();
        r.buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |done| {
                arrived.store(done.is_ok(), Ordering::Release);
            });
    }
    let gpu = device.wgpu_device();
    if w.near_map.is_none() && !w.cannot {
        w.near_map = NearMapPass::new(gpu, &queue);
        w.cannot = w.near_map.is_none();
        if w.cannot {
            error!("near map: this graphics card cannot draw it, so the sun and moon cast nothing");
        }
    }
    let most = w.near_map.as_ref().map_or(0, NearMapPass::texture_room);
    if !w.too_many && !w.cannot && w.table.textures.len() > most as usize {
        w.too_many = true;
        error!("near map: this graphics card takes {most} textures at once, so some leaves cast nothing");
    }
    w.table
        .settle_textures(|row, image| row < most && images.get(image).is_some());
    w.table.settle(|shape| {
        let id = shape.shared.id();
        let (lie, count) = lie(meshes.get(id)?, shape.bones.as_ref())?;
        let (Some(vertex), Some(index)) = allocator.mesh_slabs(&id) else {
            return None;
        };
        Some(Place {
            block: (vertex.0.get(), index.0.get()),
            base_vertex: allocator.mesh_vertex_slice(&id)?.range.start,
            first_index: allocator.mesh_index_slice(&id)?.range.start,
            index_count: count,
            vertex_count: allocator.mesh_vertex_slice(&id)?.range.len() as u32,
            lie,
        })
    });
    // Until this frame's map is drawn below, nothing is in shadow. The wind blows all the same.
    let wind = w.weather.wind;
    let nothing = Shown {
        eye: w.eye,
        wind: wind.into(),
        ..default()
    };
    let say = |shown: &Shown| queue.write_buffer(&map.slices, 0, bytemuck::bytes_of(shown));
    let changed = w.table.take_changed();
    let world = w.table.extent();
    let (Some(near_map), Some(picture)) = (w.near_map.as_mut(), images.get(&map.depth)) else {
        w.keeper.forget();
        say(&nothing);
        return;
    };
    let texture: &wgpu::Texture = &picture.texture;
    if w.picture.as_ref() != Some(texture) {
        w.picture = Some(texture.clone());
        w.keeper.forget();
    }
    let lit = images.get(&seen.light).zip(images.get(&seen.lean));
    let looking = w.looking.filter(|_| w.rays.is_some() && lit.is_some());
    // The slices to draw, those with movers on top, and what the shaders are told of them. With no body
    // up there are none.
    let (slices, redraw, movers, shown, texels) = if let Some(wanted) = &w.wanted {
        let quality = wanted.quality;
        let (slices, redraw) = w.keeper.keep(
            &wanted.view,
            wanted.body,
            wanted.toward,
            &world,
            quality.texels,
            &changed,
        );
        let movers = w.table.mover_slices(&slices);
        let shown = Shown {
            movers,
            ..Shown::new(slices, wanted.view.position, wanted.body, quality, wind)
        };
        (slices, redraw, movers, shown, quality.texels)
    } else {
        w.keeper.forget();
        (default(), 0, 0, nothing, 0.0)
    };
    let picker = w.picker.get_or_insert_with(|| Picker::new(gpu));
    let encoder_for =
        |label| gpu.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some(label) });
    let mut done = Vec::with_capacity(3);
    let mut encoder = encoder_for("world_table_picker");
    let fresh = near_map.follows_to_the_end();
    if !picker.encode(
        &mut w.table,
        slices,
        redraw,
        movers,
        looking.map(|eye| eye.sides()),
        fresh,
        gpu,
        &queue,
        &mut encoder,
    ) {
        if let Some(rays) = &mut w.rays {
            rays.let_go(&mut w.table);
        }
        w.keeper.forget();
        say(&nothing);
        return;
    }
    let ask = w.readout && w.readback.is_none() && w.frame.is_multiple_of(READOUT_FRAMES);
    let asked = ask
        .then(|| copy_counts(picker, w.table.parts(), gpu, &mut encoder))
        .flatten();
    done.push(("world_table_picker", encoder.finish()));
    let (parts, all_found) = w.table.part_draws(|mesh| {
        Some((
            allocator.mesh_vertex_slice(&mesh)?.buffer.deref().clone(),
            allocator.mesh_index_slice(&mesh)?.buffer.deref().clone(),
        ))
    });
    // A block whose memory was not found is not drawn: the slices drawn now are not true, so the
    // next frame draws them again.
    if !all_found {
        w.keeper.forget();
    }
    let textures: Vec<Option<Sampled>> = (w.table.textures.iter())
        .map(|t| {
            let image = images.get(t.as_ref()?.0.shared.id())?;
            Some((
                image.texture_view.deref().clone(),
                image.sampler.deref().clone(),
            ))
        })
        .collect();
    let mut bounced = false;
    if let Some(lists) = picker.lists(&w.table) {
        let mut encoder = encoder_for("near_map");
        let group = near_map.encode(
            &lists,
            &parts,
            textures,
            &map.slices,
            &picture.texture,
            redraw,
            movers,
            texels,
            gpu,
            &mut encoder,
        );
        done.push(("near_map", encoder.finish()));
        let pictures = &*(w.eye_pictures).get_or_insert_with(|| EyePictures::new(gpu));
        if let Some(eye) = &looking {
            let mut encoder = encoder_for("eye_depth");
            near_map.draw_eye(
                &lists,
                &parts,
                &group,
                pictures,
                eye.used().map(|n| n as f32),
                &mut encoder,
            );
            done.push(("eye_depth", encoder.finish()));
        }
        if let Some(rays) = &mut w.rays {
            let mut encoder = encoder_for("ray_world");
            let memory = |mesh: AssetId<Mesh>| {
                Some((
                    allocator.mesh_vertex_slice(&mesh)?.buffer.deref().clone(),
                    allocator.mesh_index_slice(&mesh)?.buffer.deref().clone(),
                ))
            };
            let eye = Vec3::from_array(w.eye);
            let world = rays.encode(&mut w.table, eye, memory, gpu, &queue, &mut encoder);
            done.push(("ray_world", encoder.finish()));
            if let (Some(world), Some(textures)) = (world, near_map.textures()) {
                let mut encoder = encoder_for("bounced_light");
                let at = w.clock.elapsed().as_secs_f64();
                let passed = (at - std::mem::replace(&mut w.bounced_at, at)) as f32;
                let look = looking.zip(lit).map(|(eye, (light, lean))| Look {
                    view: eye.view,
                    eye_depth: &pictures.depth_view,
                    eye_facing: &pictures.facing_view,
                    size: eye.used(),
                    light: &light.texture_view,
                    lean: &lean.texture_view,
                });
                let made = || BouncedLight::new(gpu, seen.grid.deref().clone());
                (w.bounced.get_or_insert_with(made)).encode(
                    rays,
                    &world,
                    textures,
                    eye,
                    &w.sources,
                    passed,
                    look.as_ref(),
                    gpu,
                    &queue,
                    &mut encoder,
                );
                done.push(("bounced_light", encoder.finish()));
                bounced = look.is_some();
            }
        }
    }
    say(&shown.seen_by(looking.as_ref(), bounced));
    if let Ok(mut work) = work.0.lock() {
        *work = done;
    }
    if let Some(r) = asked {
        w.readback = Some(r);
    }
    if let Some(r) = w.readback.take_if(|r| r.arrived.load(Ordering::Acquire)) {
        let picked: Vec<u32> = {
            let bytes = r.buffer.slice(..).get_mapped_range();
            let counts: &[u32] = bytemuck::cast_slice(&bytes);
            counts.chunks(r.parts).map(|s| s.iter().sum()).collect()
        };
        let (slices, eye) = picked.split_at((EYE_LIST as usize).min(picked.len()));
        let (still, movers) = slices.split_at(SLICES.min(slices.len()));
        info!(
            "world table: objects picked for each slice, near to far: {still:?}, movers {movers:?}; for the camera {eye:?}"
        );
    }
}

fn copy_counts(
    picker: &Picker,
    parts: u32,
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
) -> Option<Readback> {
    let size = u64::from(LISTS) * u64::from(parts) * 4;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("world_table_readout"),
        size,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    encoder.copy_buffer_to_buffer(picker.counts.as_ref()?, 0, &buffer, 0, size);
    Some(Readback {
        buffer,
        parts: parts as usize,
        mapping: false,
        arrived: Arc::default(),
    })
}

#[cfg(test)]
pub(crate) mod tests;
