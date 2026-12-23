//! The ray world: every shape of the world table that stops light, ready for rays
//! (docs/architecture/bounced-light.md).
//!
//! What stands still in one region shares one structure, with a piece for each object. A shape drawn
//! in many places has one structure, placed once for each. A character near the camera has its own,
//! made anew each frame from the pose it is drawn in. Leaves stop light in their still shape.
//!
//! `rays.wgsl` asks it. Each piece names its object's row, so a ray that lands finds the surface;
//! a piece whose object is hidden or gone names none, and rays pass it.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use bevy::asset::AssetId;
use bevy::mesh::Mesh;
use bevy::prelude::*;

use super::{Rows, Table};
use crate::world_table::{InstanceRow, SOLID};

/// Characters this near the camera (yards) stop light in the pose they are drawn in.
const BODY_REACH: f32 = 40.0;
/// The most of them; the nearest go first.
const MOST_BODIES: usize = 32;
/// Triangles of still things given a structure in one frame, so that crossing into a new region
/// costs little in any one. A larger region has a frame to itself.
const BUILD_TRIANGLES: u32 = 300_000;
/// Pairs of vertex and index memory the rays can read.
const MOST_BLOCKS: usize = 32;
/// No object: rays pass a piece that names it.
const NONE: u32 = u32::MAX;

/// Which structure an object is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Key {
    /// The parts of one mesh that stand in one place, by its bits.
    Region(AssetId<Mesh>, [[u32; 4]; 3]),
    /// A whole mesh, wherever it stands, and whether it is solid there: the same shape may be cut
    /// out elsewhere.
    Shape(AssetId<Mesh>, bool),
    /// The parts posed by one set of bones, by its first row.
    Body(u32),
}

/// A piece of a structure: where its triangles are, and whether they are cut out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Piece {
    /// The object's row; a whole mesh, used by many, has [`NONE`].
    row: u32,
    block: u32,
    base_vertex: i32,
    vertices: u32,
    first_index: u32,
    indices: u32,
    solid: bool,
}

/// What an object was when its structure was last looked at.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Seen {
    key: Key,
    visible: bool,
    piece: Piece,
}

#[derive(Default)]
struct Group {
    members: BTreeSet<u32>,
    built: Vec<Piece>,
    structure: Option<wgpu::Blas>,
    /// Its first piece in the list the rays read; for a whole mesh, its first object's.
    first: u32,
    triangles: u32,
}

/// What `pose.wgsl` is asked for one part of a body.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct PoseAsk {
    block: u32,
    base_vertex: u32,
    vertices: u32,
    /// Its first vertex among the posed ones.
    to: u32,
    first_row: u32,
    /// In words: from one vertex to the next, and to its bones and their weights.
    stride: u32,
    joints: u32,
    weights: u32,
}

/// How the vertices and indices of a block lie, for the rays: in words.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
struct BlockRow {
    stride: u32,
    uv: u32,
    /// 1 where an index is half a word.
    short: u32,
    unused: u32,
}

/// The vertex and index memory of a mesh.
pub(super) type Memory = (wgpu::Buffer, wgpu::Buffer);

pub(crate) struct RayWorld {
    seen: Vec<Option<Seen>>,
    groups: HashMap<Key, Group>,
    /// Structures whose members changed.
    dirty: HashSet<Key>,
    /// The list of pieces must be written again.
    relist: bool,
    /// The bodies in it now, by their first row, with their first posed vertex.
    bodies: BTreeMap<u32, u32>,
    /// Each piece: its object's row, and its first posed vertex or [`NONE`].
    pieces: Rows<[u32; 2]>,
    blocks: Rows<BlockRow>,
    all: Option<wgpu::Tlas>,
    /// Structures built last frame, to be made smaller.
    fresh: Vec<Key>,
    shrinking: Vec<Key>,
    pose: wgpu::ComputePipeline,
    asks: Option<wgpu::Buffer>,
    ask_step: u32,
    posed: Option<wgpu::Buffer>,
    nothing: wgpu::Buffer,
    layout: wgpu::BindGroupLayout,
}

/// How much is in the ray world, for the check that the calls add up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Standing {
    /// Objects that rays can meet.
    pub there: usize,
    /// Objects whose structure is not built yet.
    pub waiting: usize,
    /// Posed objects too far off to be in it.
    pub far: usize,
}

impl RayWorld {
    /// What it asks of a graphics card.
    pub fn needs() -> wgpu::Features {
        wgpu::Features::EXPERIMENTAL_RAY_QUERY
            | wgpu::Features::BUFFER_BINDING_ARRAY
            | wgpu::Features::STORAGE_RESOURCE_BINDING_ARRAY
            | wgpu::Features::TEXTURE_BINDING_ARRAY
            | wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING
    }

    /// What it asks of the memory that holds the world's vertices and indices.
    pub fn memory_needs() -> wgpu::BufferUsages {
        wgpu::BufferUsages::BLAS_INPUT | wgpu::BufferUsages::STORAGE
    }

    /// `None` where the graphics card cannot trace rays.
    pub fn new(device: &wgpu::Device) -> Option<Self> {
        if !device.features().contains(Self::needs()) {
            error!(
                "ray world: this graphics card cannot trace rays; it lacks {:?}",
                Self::needs() - device.features()
            );
            return None;
        }
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ray_world_pose"),
            source: wgpu::ShaderSource::Wgsl(include_str!("pose.wgsl").into()),
        });
        let ask_step = (device.limits().min_uniform_buffer_offset_alignment)
            .max(std::mem::size_of::<PoseAsk>() as u32);
        let pose_layout = layout(
            device,
            "ray_world_pose",
            &[
                many(),
                buffer(READ, false),
                buffer(wgpu::BufferBindingType::Storage { read_only: false }, false),
            ],
        );
        let ask_layout = layout(
            device,
            "ray_world_pose_ask",
            &[buffer(wgpu::BufferBindingType::Uniform, true)],
        );
        let pose = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("ray_world_pose"),
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("ray_world_pose"),
                    bind_group_layouts: &[&pose_layout, &ask_layout],
                    push_constant_ranges: &[],
                }),
            ),
            module: &shader,
            entry_point: Some("pose"),
            compilation_options: Default::default(),
            cache: None,
        });
        Some(Self {
            seen: Vec::new(),
            groups: HashMap::new(),
            dirty: HashSet::new(),
            relist: true,
            bodies: BTreeMap::new(),
            pieces: Rows::new("ray_world_pieces"),
            blocks: Rows::new("ray_world_blocks"),
            all: None,
            fresh: Vec::new(),
            shrinking: Vec::new(),
            pose,
            asks: None,
            ask_step,
            posed: None,
            nothing: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("ray_world_nothing"),
                size: 64,
                usage: wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            }),
            layout: layout(
                device,
                "ray_world",
                &[
                    (
                        wgpu::BindingType::AccelerationStructure {
                            vertex_return: false,
                        },
                        None,
                    ),
                    buffer(READ, false),
                    buffer(READ, false),
                    buffer(READ, false),
                    buffer(READ, false),
                    buffer(READ, false),
                    many(),
                    many(),
                    buffer(READ, false),
                ],
            ),
        })
    }

    /// How a shader that asks the ray world finds it (`rays.wgsl`, group 0).
    pub fn layout(&self) -> &wgpu::BindGroupLayout {
        &self.layout
    }

    /// Takes in what changed in the table: which structure each changed object is in.
    fn take_in(&mut self, table: &mut Table) {
        let touched = std::mem::take(&mut table.touched);
        for row in touched {
            let now = table
                .instances
                .rows
                .get(row as usize)
                .and_then(|i| look(table, row, i));
            let at = row as usize;
            if at >= self.seen.len() {
                self.seen.resize(at + 1, None);
            }
            let was = std::mem::replace(&mut self.seen[at], now);
            if was == now {
                continue;
            }
            self.relist = true;
            if let Some(was) = was.filter(|w| now.is_none_or(|n| n.key != w.key)) {
                if let Some(g) = self.groups.get_mut(&was.key) {
                    g.members.remove(&row);
                }
                self.dirty.insert(was.key);
            }
            if let Some(now) = now {
                self.groups.entry(now.key).or_default().members.insert(row);
                if was.is_none_or(|w| (w.key, w.piece) != (now.key, now.piece)) {
                    self.dirty.insert(now.key);
                }
            }
        }
    }

    /// Takes in a table with nothing left to draw: every structure no object is in goes, and its memory with it.
    pub(super) fn let_go(&mut self, table: &mut Table) {
        self.take_in(table);
        self.groups.retain(|_, g| !g.members.is_empty());
        self.dirty.retain(|key| self.groups.contains_key(key));
        self.relist = true;
    }

    /// The pieces a structure should have now; `None` while a shape is not on the graphics card.
    fn wanted(&self, key: Key) -> Option<Vec<Piece>> {
        let members = &self.groups.get(&key)?.members;
        let pieces = members.iter().filter_map(|&m| self.seen[m as usize]);
        let mut pieces: Vec<Piece> = pieces.map(|s| s.piece).collect();
        if let Key::Shape(..) = key {
            pieces.truncate(1);
        }
        (pieces.iter().all(|p| p.indices > 0)).then_some(pieces)
    }

    /// Which still structures to build now, nearest the camera first, up to [`BUILD_TRIANGLES`].
    fn choose(&mut self, table: &Table, eye: Vec3) -> Vec<(Key, Vec<Piece>)> {
        let mut found = Vec::new();
        for key in std::mem::take(&mut self.dirty) {
            let Some(group) = self.groups.get(&key) else {
                continue;
            };
            if group.members.is_empty() {
                self.groups.remove(&key);
                self.relist = true;
                continue;
            }
            // A body is made anew each frame it is in.
            if matches!(key, Key::Body(_)) {
                continue;
            }
            let Some(pieces) = self.wanted(key) else {
                self.dirty.insert(key);
                continue;
            };
            if group.structure.is_some() && pieces.iter().all(|p| group.built.contains(p)) {
                continue;
            }
            let first = group.members.first();
            let place = first.and_then(|&m| table.region(table.instances.rows.get(m as usize)?));
            let away = place.map_or(f32::INFINITY, |r| r.centre.distance(eye));
            found.push((away, key, pieces));
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut triangles, mut chosen) = (0, Vec::new());
        for (_, key, pieces) in found {
            let more: u32 = pieces.iter().map(|p| p.indices / 3).sum();
            if triangles > 0 && triangles + more > BUILD_TRIANGLES {
                self.dirty.insert(key);
                continue;
            }
            triangles += more;
            chosen.push((key, pieces));
        }
        chosen
    }

    /// The bodies near enough to be posed, each with its parts.
    fn near_bodies(&self, table: &Table, eye: Vec3) -> BTreeMap<u32, Vec<Piece>> {
        let mut near: Vec<(f32, u32)> = (self.groups.iter())
            .filter_map(|(key, group)| {
                let Key::Body(rows) = key else { return None };
                let row = table.instances.rows.get(*group.members.first()? as usize)?;
                let away = place_of(row).distance(eye);
                (away < BODY_REACH).then_some((away, *rows))
            })
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        near.truncate(MOST_BODIES);
        (near.into_iter())
            .filter_map(|(_, rows)| Some((rows, self.wanted(Key::Body(rows))?)))
            .collect()
    }

    /// Brings the ray world up to date with the table, in `encoder`, and returns what the rays read.
    /// `memory` finds the vertex and index memory a mesh is in. `None` while the world is empty, or
    /// its memory is not found.
    pub(super) fn encode(
        &mut self,
        table: &mut Table,
        eye: Vec3,
        memory: impl Fn(AssetId<Mesh>) -> Option<Memory>,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
    ) -> Option<wgpu::BindGroup> {
        self.take_in(table);
        self.shrink(queue);
        let mut buffers: Vec<Option<Memory>> = Vec::new();
        for (i, block) in table.blocks.iter().enumerate().take(MOST_BLOCKS) {
            let Some(b) = block else {
                buffers.push(None);
                continue;
            };
            buffers.push(Some(memory(b.mesh)?));
            self.blocks.set(
                i as u32,
                BlockRow {
                    stride: (b.lie.stride / 4) as u32,
                    uv: b.lie.uv.map_or(NONE, |at| (at / 4) as u32),
                    short: u32::from(b.lie.indices == wgpu::IndexFormat::Uint16),
                    unused: 0,
                },
            );
        }
        let chosen = self.choose(table, eye);
        let bodies = self.near_bodies(table, eye);
        self.pose(table, &bodies, &buffers, device, queue, encoder);
        self.build(&chosen, &bodies, &buffers, device, encoder);
        self.list();
        self.place(table, device, encoder)?;

        let blank = self.nothing.as_entire_buffer_binding();
        let slab = |pick: fn(&Memory) -> &wgpu::Buffer| -> Vec<_> {
            (0..MOST_BLOCKS)
                .map(|i| match buffers.get(i).and_then(Option::as_ref) {
                    Some(m) => pick(m).as_entire_buffer_binding(),
                    None => blank.clone(),
                })
                .collect()
        };
        let (vertices, indices) = (slab(|m| &m.0), slab(|m| &m.1));
        let pieces = self.pieces.upload(device, queue).clone();
        let blocks = self.blocks.upload(device, queue).clone();
        let bound = [
            self.all.as_ref()?.as_binding(),
            pieces.as_entire_binding(),
            table.instances.buffer.as_ref()?.as_entire_binding(),
            table.materials.buffer.as_ref()?.as_entire_binding(),
            table.meshes.buffer.as_ref()?.as_entire_binding(),
            blocks.as_entire_binding(),
            wgpu::BindingResource::BufferArray(&vertices),
            wgpu::BindingResource::BufferArray(&indices),
            (self.posed.as_ref().unwrap_or(&self.nothing)).as_entire_binding(),
        ];
        Some(bind(device, "ray_world", &self.layout, bound))
    }

    /// Still structures are packed tighter once they are built, which about halves their memory.
    fn shrink(&mut self, queue: &wgpu::Queue) {
        for key in std::mem::take(&mut self.fresh) {
            if let Some(s) = self.groups.get(&key).and_then(|g| g.structure.as_ref()) {
                s.prepare_compaction_async(|_| {});
                self.shrinking.push(key);
            }
        }
        let groups = &mut self.groups;
        self.shrinking.retain(|key| {
            let Some(s) = groups.get_mut(key).and_then(|g| g.structure.as_mut()) else {
                return false;
            };
            let ready = s.ready_for_compaction();
            if ready {
                *s = queue.compact_blas(s);
            }
            !ready
        });
    }

    /// Works out where every vertex of the near bodies is in the pose they are drawn in.
    fn pose(
        &mut self,
        table: &Table,
        bodies: &BTreeMap<u32, Vec<Piece>>,
        buffers: &[Option<Memory>],
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
    ) {
        let (mut asks, mut starts, mut to) = (Vec::new(), BTreeMap::new(), 0);
        for (&first_row, pieces) in bodies {
            starts.insert(first_row, to);
            for p in pieces {
                let lie = table.blocks[p.block as usize].map(|b| b.lie);
                if let Some((joints, weights, stride)) =
                    lie.and_then(|l| l.bones.map(|(j, w)| (j, w, l.stride)))
                {
                    asks.push(PoseAsk {
                        block: p.block,
                        base_vertex: p.base_vertex as u32,
                        vertices: p.vertices,
                        to,
                        first_row,
                        stride: (stride / 4) as u32,
                        joints: (joints / 4) as u32,
                        weights: (weights / 4) as u32,
                    });
                }
                to += p.vertices;
            }
        }
        if self.bodies != starts {
            let now: BTreeSet<u32> = starts.keys().copied().collect();
            for gone in self.bodies.keys().filter(|b| !now.contains(b)) {
                if let Some(g) = self.groups.get_mut(&Key::Body(*gone)) {
                    g.structure = None;
                }
            }
            self.bodies = starts;
            self.relist = true;
        }
        let Some(bones) = table.bones.as_ref().filter(|_| !asks.is_empty()) else {
            return;
        };
        let posed = grow(
            &mut self.posed,
            device,
            "ray_world_posed",
            u64::from(to) * 16,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::BLAS_INPUT,
        );
        let step = self.ask_step as usize;
        let mut bytes = vec![0u8; asks.len() * step];
        for (ask, to) in asks.iter().zip(bytes.chunks_mut(step)) {
            to[..std::mem::size_of::<PoseAsk>()].copy_from_slice(bytemuck::bytes_of(ask));
        }
        let held = grow(
            &mut self.asks,
            device,
            "ray_world_pose_asks",
            bytes.len() as u64,
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        queue.write_buffer(&held, 0, &bytes);
        let blank = self.nothing.as_entire_buffer_binding();
        let vertices: Vec<_> = (0..MOST_BLOCKS)
            .map(|i| match buffers.get(i).and_then(Option::as_ref) {
                Some(m) => m.0.as_entire_buffer_binding(),
                None => blank.clone(),
            })
            .collect();
        let group = bind(
            device,
            "ray_world_pose",
            &self.pose.get_bind_group_layout(0),
            [
                wgpu::BindingResource::BufferArray(&vertices),
                bones.as_entire_binding(),
                posed.as_entire_binding(),
            ],
        );
        // Apart from the rest: a list of buffers and one that moves cannot be bound together.
        let ask = bind(
            device,
            "ray_world_pose_ask",
            &self.pose.get_bind_group_layout(1),
            [wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: &held,
                offset: 0,
                size: std::num::NonZeroU64::new(std::mem::size_of::<PoseAsk>() as u64),
            })],
        );
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("ray_world_pose"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.pose);
        pass.set_bind_group(0, &group, &[]);
        for (i, part) in asks.iter().enumerate() {
            pass.set_bind_group(1, &ask, &[i as u32 * self.ask_step]);
            pass.dispatch_workgroups(part.vertices.div_ceil(64), 1, 1);
        }
    }

    /// Builds the structures of the still things chosen, and of the near bodies.
    fn build(
        &mut self,
        chosen: &[(Key, Vec<Piece>)],
        bodies: &BTreeMap<u32, Vec<Piece>>,
        buffers: &[Option<Memory>],
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
    ) {
        let posed: Vec<(Key, Vec<Piece>)> = (bodies.iter())
            .map(|(rows, pieces)| (Key::Body(*rows), pieces.clone()))
            .collect();
        let work: Vec<_> = (chosen.iter().chain(&posed))
            .map(|(key, pieces)| {
                let blocks = &self.blocks.rows;
                let sizes: Vec<_> = pieces.iter().map(|p| size_of_piece(p, blocks)).collect();
                (*key, pieces, sizes)
            })
            .collect();
        for (key, pieces, sizes) in &work {
            let body = matches!(key, Key::Body(_));
            let Some(group) = self.groups.get_mut(key) else {
                continue;
            };
            if body && group.structure.is_some() && group.built == **pieces {
                continue;
            }
            use wgpu::AccelerationStructureFlags as Flags;
            group.structure = Some(device.create_blas(
                &wgpu::CreateBlasDescriptor {
                    label: Some("ray_world"),
                    flags: if body {
                        Flags::PREFER_FAST_BUILD
                    } else {
                        Flags::PREFER_FAST_TRACE | Flags::ALLOW_COMPACTION
                    },
                    update_mode: wgpu::AccelerationStructureUpdateMode::Build,
                },
                wgpu::BlasGeometrySizeDescriptors::Triangles {
                    descriptors: sizes.clone(),
                },
            ));
            group.built = pieces.to_vec();
            group.triangles = pieces.iter().map(|p| p.indices / 3).sum();
            self.relist = true;
            if !body {
                self.fresh.push(*key);
                self.shrinking.retain(|k| k != key);
            }
        }
        let entries: Vec<_> = (work.iter())
            .filter_map(|(key, pieces, sizes)| {
                let mut to = match key {
                    Key::Body(rows) => self.bodies.get(rows).copied(),
                    _ => None,
                };
                let triangles = (pieces.iter().zip(sizes))
                    .map(|(p, size)| {
                        let (vertices, indices) = buffers[p.block as usize].as_ref()?;
                        let (vertex_buffer, first_vertex, vertex_stride) = match &mut to {
                            Some(to) => {
                                let first = *to;
                                *to += p.vertices;
                                (self.posed.as_ref()?, first, 16)
                            }
                            None => {
                                let stride = self.blocks.rows[p.block as usize].stride;
                                (vertices, p.base_vertex as u32, u64::from(stride) * 4)
                            }
                        };
                        Some(wgpu::BlasTriangleGeometry {
                            size,
                            vertex_buffer,
                            first_vertex,
                            vertex_stride,
                            index_buffer: Some(indices),
                            first_index: Some(p.first_index),
                            transform_buffer: None,
                            transform_buffer_offset: None,
                        })
                    })
                    .collect::<Option<Vec<_>>>()?;
                Some(wgpu::BlasBuildEntry {
                    blas: self.groups.get(key)?.structure.as_ref()?,
                    geometry: wgpu::BlasGeometries::TriangleGeometries(triangles),
                })
            })
            .collect();
        encoder.build_acceleration_structures(entries.iter(), []);
    }

    /// Whether rays can meet the object of a piece that was built.
    fn there(&self, key: Key, piece: &Piece) -> bool {
        (self.seen.get(piece.row as usize).copied().flatten())
            .is_some_and(|s| s.key == key && s.visible && s.piece == *piece)
    }

    /// Writes the list of pieces again, when it may have changed.
    fn list(&mut self) {
        if !std::mem::take(&mut self.relist) {
            return;
        }
        let mut list: Vec<[u32; 2]> = Vec::new();
        let mut firsts = Vec::new();
        for (key, group) in &self.groups {
            if group.structure.is_none() {
                continue;
            }
            firsts.push((*key, list.len() as u32));
            match key {
                Key::Shape(..) => list.extend(group.members.iter().map(|&m| [m, NONE])),
                Key::Region(..) => list.extend((group.built.iter()).map(|p| {
                    let row = if self.there(*key, p) { p.row } else { NONE };
                    [row, NONE]
                })),
                Key::Body(rows) => {
                    let mut to = self.bodies.get(rows).copied().unwrap_or(0);
                    for p in &group.built {
                        let row = if self.there(*key, p) { p.row } else { NONE };
                        list.push([row, to]);
                        to += p.vertices;
                    }
                }
            }
        }
        for (key, first) in firsts {
            if let Some(g) = self.groups.get_mut(&key) {
                g.first = first;
            }
        }
        for (i, row) in list.into_iter().enumerate() {
            self.pieces.set(i as u32, row);
        }
    }

    /// Puts every structure where its object stands.
    fn place(
        &mut self,
        table: &Table,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
    ) -> Option<()> {
        let mut placed = Vec::new();
        for (key, group) in &self.groups {
            let Some(structure) = &group.structure else {
                continue;
            };
            let mut put = |row: u32, number: u32| {
                if let Some(row) = table.instances.rows.get(row as usize) {
                    let at = bytemuck::cast(row.placement);
                    placed.push(wgpu::TlasInstance::new(structure, at, number, 0xff));
                }
            };
            if let Key::Shape(..) = key {
                for (i, &m) in group.members.iter().enumerate() {
                    if self.seen[m as usize].is_some_and(|s| s.visible) {
                        put(m, group.first + i as u32);
                    }
                }
            } else if let Some(p) = group.built.iter().find(|p| self.there(*key, p)) {
                put(p.row, group.first);
            }
        }
        let needed = placed.len().max(1) as u32;
        if self
            .all
            .as_ref()
            .is_none_or(|t| (t.get().len() as u32) < needed)
        {
            self.all = Some(device.create_tlas(&wgpu::CreateTlasDescriptor {
                label: Some("ray_world"),
                max_instances: needed.next_power_of_two().max(256),
                flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
                update_mode: wgpu::AccelerationStructureUpdateMode::Build,
            }));
        }
        let all = self.all.as_mut()?;
        let mut placed = placed.into_iter();
        for slot in all.get_mut_slice(0..all.get().len())? {
            *slot = placed.next();
        }
        encoder.build_acceleration_structures([], [&*all]);
        Some(())
    }

    /// What is in it, counted object by object.
    pub(super) fn standing(&self) -> Standing {
        let mut found = Standing::default();
        for (key, group) in &self.groups {
            let shown = |m: &&u32| self.seen[**m as usize].is_some_and(|s| s.visible);
            for &m in group.members.iter().filter(shown) {
                let Some(seen) = self.seen[m as usize] else {
                    continue;
                };
                let built = match key {
                    Key::Shape(..) => group.structure.is_some(),
                    _ => group.structure.is_some() && group.built.contains(&seen.piece),
                };
                if built {
                    found.there += 1;
                } else if matches!(key, Key::Body(_)) {
                    found.far += 1;
                } else {
                    found.waiting += 1;
                }
            }
        }
        found
    }

    /// Triangles in still structures and in bodies.
    pub(super) fn triangles(&self) -> u32 {
        let built = self.groups.values().filter(|g| g.structure.is_some());
        built.map(|g| g.triangles).sum()
    }
}

/// Where an object stands.
fn place_of(row: &InstanceRow) -> Vec3 {
    Vec3::from_array(row.placement.map(|r| r[3]))
}

/// The object in this row as the ray world sees it; `None` where it stops no light.
fn look(table: &Table, number: u32, row: &InstanceRow) -> Option<Seen> {
    let surface = table.surface(row);
    if *row == InstanceRow::default() || surface.casts == 0 {
        return None;
    }
    let shape = table.shapes.get(row.mesh as usize)?.as_ref()?;
    let mesh = table.meshes.rows.get(row.mesh as usize)?;
    let id = shape.shared.id();
    let key = if row.bones > 0 {
        Key::Body(row.first_row)
    } else if shape.indices.is_some() {
        Key::Region(id, row.placement.map(|r| r.map(f32::to_bits)))
    } else {
        Key::Shape(id, surface.casts == SOLID)
    };
    // A block past those the rays can read counts as a shape not on the card.
    let indices = if (mesh.block as usize) < MOST_BLOCKS {
        mesh.index_count
    } else {
        0
    };
    Some(Seen {
        key,
        visible: row.visible == 1,
        piece: Piece {
            row: if matches!(key, Key::Shape(..)) {
                NONE
            } else {
                number
            },
            block: mesh.block,
            base_vertex: mesh.base_vertex,
            vertices: mesh.vertex_count,
            first_index: mesh.first_index,
            indices,
            solid: surface.casts == SOLID,
        },
    })
}

fn size_of_piece(p: &Piece, blocks: &[BlockRow]) -> wgpu::BlasTriangleGeometrySizeDescriptor {
    wgpu::BlasTriangleGeometrySizeDescriptor {
        vertex_format: wgpu::VertexFormat::Float32x3,
        vertex_count: p.vertices,
        index_format: Some(if blocks[p.block as usize].short == 1 {
            wgpu::IndexFormat::Uint16
        } else {
            wgpu::IndexFormat::Uint32
        }),
        index_count: Some(p.indices),
        // A ray stops at a solid piece without asking; it asks a leaf's texture whether it is there.
        flags: if p.solid {
            wgpu::AccelerationStructureGeometryFlags::OPAQUE
        } else {
            wgpu::AccelerationStructureGeometryFlags::empty()
        },
    }
}

const READ: wgpu::BufferBindingType = wgpu::BufferBindingType::Storage { read_only: true };

pub(crate) type Entry = (wgpu::BindingType, Option<std::num::NonZeroU32>);

/// One buffer.
pub(crate) fn buffer(ty: wgpu::BufferBindingType, moving: bool) -> Entry {
    let ty = wgpu::BindingType::Buffer {
        ty,
        has_dynamic_offset: moving,
        min_binding_size: None,
    };
    (ty, None)
}

/// One buffer for each block.
fn many() -> Entry {
    let count = std::num::NonZeroU32::new(MOST_BLOCKS as u32);
    (buffer(READ, false).0, count)
}

/// A layout whose entries are bound in order, for compute.
pub(crate) fn layout(
    device: &wgpu::Device,
    label: &str,
    entries: &[Entry],
) -> wgpu::BindGroupLayout {
    let entries: Vec<_> = (entries.iter().enumerate())
        .map(|(i, (ty, count))| wgpu::BindGroupLayoutEntry {
            binding: i as u32,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: *ty,
            count: *count,
        })
        .collect();
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(label),
        entries: &entries,
    })
}

/// Binds `bound` in order.
pub(crate) fn bind<'a>(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::BindGroupLayout,
    bound: impl IntoIterator<Item = wgpu::BindingResource<'a>>,
) -> wgpu::BindGroup {
    let entries: Vec<_> = (bound.into_iter().enumerate())
        .map(|(i, resource)| wgpu::BindGroupEntry {
            binding: i as u32,
            resource,
        })
        .collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout,
        entries: &entries,
    })
}

/// The buffer held, made larger first when `size` does not fit; what was in it is then lost.
pub(crate) fn grow(
    held: &mut Option<wgpu::Buffer>,
    device: &wgpu::Device,
    label: &str,
    size: u64,
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    if held.as_ref().is_none_or(|b| b.size() < size) {
        *held = Some(device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: size.next_power_of_two().max(1024),
            usage,
            mapped_at_creation: false,
        }));
    }
    held.clone().expect("made above")
}

#[cfg(test)]
pub(crate) mod tests;
