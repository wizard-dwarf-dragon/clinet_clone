//! MODERN (lighting, step B2): a light's shadow cube draws the GPU's OWN copy of the world.
//!
//! Before B2 every shadowed light owned a caster mesh the main thread built by copying every
//! static_gx triangle and every ground triangle within 48 yd into a fresh `Mesh`, re-gathered and
//! re-uploaded whenever anything near it changed. That gather was the main-thread cost that kept
//! the number of shadowed lights small. The static world is already on the GPU — static_gx's baked
//! region meshes and the terrain cells' meshes — so a cube face now draws THOSE buffers directly:
//! the render world picks the regions (and the items inside a region) that lie in the light's
//! reach and in the face's quarter of space, and draws their index ranges with a matrix that folds
//! the region's recentring origin into the face's projection (in f64, so a region ~9,300 yd out
//! loses nothing). The app still gathers the few rigid model parts (game objects, fading doodads)
//! into a small per-light mesh, and the moving casters into the shared overlay mesh.
//!
//! Seams kept for ray tracing: the light list and `point_visibility` are untouched; this file only
//! changes where the depth pass gets its triangles.

use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::Arc;

use bevy::math::{DMat4, DVec3};
use bevy::mesh::Mesh;
use bevy::platform::collections::HashMap;
use bevy::prelude::Mesh3d;
use bevy::prelude::*;
use bevy::render::extract_resource::ExtractResource;
use bevy::render::mesh::allocator::MeshAllocator;
use bevy::render::mesh::RenderMesh;
use bevy::render::mesh::RenderMeshBufferInfo;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::BindGroupLayoutDescriptor;
use bevy::render::render_resource::CachedRenderPipelineId;
use bevy::render::render_resource::CompareFunction;
use bevy::render::render_resource::DepthBiasState;
use bevy::render::render_resource::DepthStencilState;
use bevy::render::render_resource::MultisampleState;
use bevy::render::render_resource::PipelineCache;
use bevy::render::render_resource::PrimitiveState;
use bevy::render::render_resource::RenderPipeline;
use bevy::render::render_resource::RenderPipelineDescriptor;
use bevy::render::render_resource::StencilState;
use bevy::render::render_resource::TextureFormat;
use bevy::render::render_resource::VertexAttribute;
use bevy::render::render_resource::VertexFormat;
use bevy::render::render_resource::VertexState;
use bevy::render::render_resource::VertexStepMode;
use bevy::shader::Shader;

use super::render::{GxCasterItem, GxCellDraw, GxWorld};
use super::torch_depth::{
    bound_in_range, torch_object_is_emitter, LightOwner, CUBE_FACES, TORCH_FACE_FOV, TORCH_RANGE,
};

/// The face basis `(look direction, up)`, in the order `static_gx.wgsl`'s `torch_face` picks:
/// 0 +X, 1 −X, 2 +Y, 3 −Y, 4 +Z, 5 −Z.
const CUBE_FACE_AXES: [(DVec3, DVec3); CUBE_FACES] = [
    (DVec3::X, DVec3::Y),
    (DVec3::NEG_X, DVec3::Y),
    (DVec3::Y, DVec3::NEG_Z),
    (DVec3::NEG_Y, DVec3::NEG_Z),
    (DVec3::Z, DVec3::Y),
    (DVec3::NEG_Z, DVec3::Y),
];

/// A reverse-Z perspective (near → 1, far → 0; wgpu clip, RH, looking down −Z), in f64.
fn reverse_z_perspective(fov_y: f64, aspect: f64, near: f64, far: f64) -> DMat4 {
    let f = 1.0 / (fov_y * 0.5).tan();
    DMat4::from_cols(
        bevy::math::DVec4::new(f / aspect, 0.0, 0.0, 0.0),
        bevy::math::DVec4::new(0.0, f, 0.0, 0.0),
        bevy::math::DVec4::new(0.0, 0.0, near / (far - near), -1.0),
        bevy::math::DVec4::new(0.0, 0.0, (far * near) / (far - near), 0.0),
    )
}

/// The six cube-face `view_proj`s of a light at `eye` (absolute Bevy world), in f64: a 90°(+ε)
/// reverse-Z perspective down each axis, near 0.1 yd, far [`TORCH_RANGE`].
pub(crate) fn cube_view_projs64(eye: DVec3) -> [DMat4; CUBE_FACES] {
    let proj = reverse_z_perspective(TORCH_FACE_FOV as f64, 1.0, 0.1, TORCH_RANGE as f64);
    CUBE_FACE_AXES.map(|(dir, up)| proj * DMat4::look_to_rh(eye, dir, up))
}

/// [`cube_view_projs64`] downcast to f32: the matrices the receivers' table carries and the
/// absolute-space casters (terrain, model parts) are drawn with.
pub fn cube_view_projs(eye: Vec3) -> [Mat4; CUBE_FACES] {
    cube_view_projs64(eye.as_dvec3()).map(|m| m.as_mat4())
}

/// MODERN (lighting, step B2): marks a terrain cell entity as a shadow caster for light cubes,
/// with its world bound (cells are meshed in absolute world space under an identity transform).
#[derive(Component, Clone)]
pub struct TorchTerrainCell {
    pub min: Vec3,
    pub max: Vec3,
    pub chunks: Vec<GroundChunk>,
}

/// One chunk of a terrain cell: its part of the cell's mesh, and what the renderer is told of it.
#[derive(Clone, Debug)]
pub struct GroundChunk {
    pub indices: Range<u32>,
    pub min: Vec3,
    pub max: Vec3,
    /// The share of light it sends back.
    pub average_color: [f32; 3],
}

/// The resident terrain cells as `(mesh, world min, world max)`, rebuilt in the main world only
/// when a cell arrives or leaves and extracted only then (an `Arc`, so the clone is a pointer).
#[derive(Resource, Clone, Default, ExtractResource)]
pub struct TorchTerrainCasters(pub Arc<Vec<(AssetId<Mesh>, Vec3, Vec3)>>);

/// A terrain cell that arrived or swapped its mesh.
type CellChanged = Or<(Added<TorchTerrainCell>, Changed<Mesh3d>)>;

/// Keep [`TorchTerrainCasters`] in step with the terrain cell entities.
pub(super) fn collect_terrain_casters(
    changed: Query<(), (With<TorchTerrainCell>, CellChanged)>,
    mut removed: RemovedComponents<TorchTerrainCell>,
    cells: Query<(&Mesh3d, &TorchTerrainCell)>,
    mut out: ResMut<TorchTerrainCasters>,
) {
    let removed_any = removed.read().count() > 0;
    if changed.is_empty() && !removed_any {
        return;
    }
    out.0 = Arc::new(
        cells
            .iter()
            .map(|(mesh, cell)| (mesh.id(), cell.min, cell.max))
            .collect(),
    );
}

/// The vertex layout a mesh's positions are read with: `(array_stride, position offset)`.
pub(super) type CasterLayout = (u64, u64);

/// The caster layout of an uploaded mesh, `None` if it has no positions or no index buffer.
pub(super) fn caster_layout(mesh: &RenderMesh) -> Option<CasterLayout> {
    let layout = &mesh.layout.0;
    let index = <active_renderer::ActiveRenderer as ::renderer::Renderer>::mesh_vertex_buffer_layout_attribute_ids(layout)
        .iter()
        .position(|id| *id == Mesh::ATTRIBUTE_POSITION.id)?;
    let attribute = <active_renderer::ActiveRenderer as ::renderer::Renderer>::mesh_vertex_buffer_layout_layout(layout).attributes.get(index)?;
    if attribute.format != VertexFormat::Float32x3 {
        return None;
    }
    matches!(mesh.buffer_info, RenderMeshBufferInfo::Indexed { .. })
        .then_some((<active_renderer::ActiveRenderer as ::renderer::Renderer>::mesh_vertex_buffer_layout_layout(layout).array_stride, attribute.offset))
}

/// One draw into one cube face: `mesh`'s index `ranges` (all of it when empty) with matrix `mat`
/// of the frame's matrix buffer (passed as the instance index).
pub(super) struct TorchDraw {
    pub mesh: AssetId<Mesh>,
    pub ranges: Vec<Range<u32>>,
    pub mat: u32,
}

/// The scene a cube draws from: the retained regions and (when the ground casts) the terrain cells.
pub(super) struct CasterScene<'a> {
    pub gx: Option<&'a GxWorld>,
    pub terrain: Option<&'a [(AssetId<Mesh>, Vec3, Vec3)]>,
}

/// Squared distance from `p` to the box `[lo, hi]` (zero inside).
fn box_d2(lo: Vec3, hi: Vec3, p: Vec3) -> f32 {
    (p.clamp(lo, hi) - p).length_squared()
}

/// A region's world bound as `(min, max)`.
fn region_box(draw: &GxCellDraw) -> (Vec3, Vec3) {
    let c = Vec3::from(draw.aabb.center) + draw.origin;
    let h = Vec3::from(draw.aabb.half_extents);
    (c - h, c + h)
}

impl CasterScene<'_> {
    fn regions(&self) -> impl Iterator<Item = &Arc<GxCellDraw>> {
        self.gx.into_iter().flat_map(GxWorld::regions)
    }

    /// Every mesh within `range` of `eye` a cube would draw: retained regions, then terrain cells.
    fn meshes_in_range(&self, eye: Vec3, range: f32) -> impl Iterator<Item = AssetId<Mesh>> + '_ {
        let r2 = range * range;
        let regions = self.regions().filter_map(move |d| {
            let (lo, hi) = region_box(d);
            (box_d2(lo, hi, eye) <= r2).then(|| d.mesh.id())
        });
        let terrain = self
            .terrain
            .into_iter()
            .flatten()
            .filter_map(move |(id, lo, hi)| (box_d2(*lo, *hi, eye) <= r2).then_some(*id));
        regions.chain(terrain)
    }

    /// The static fingerprint of a cube at `eye`: an order-independent sum over the meshes in
    /// range, each hashed with whether it is drawable yet, so a region that re-bakes (new mesh) or
    /// finishes uploading re-keys the cube. Returns `(key, every mesh drawable)`.
    pub fn static_key(
        &self,
        eye: Vec3,
        range: f32,
        mut usable: impl FnMut(AssetId<Mesh>) -> bool,
    ) -> (u64, bool) {
        let mut sum = 0u64;
        let mut all = true;
        for id in self.meshes_in_range(eye, range) {
            let ok = usable(id);
            all &= ok;
            let mut h = std::collections::hash_map::DefaultHasher::new();
            id.hash(&mut h);
            ok.hash(&mut h);
            sum = sum.wrapping_add(h.finish());
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        range.to_bits().hash(&mut h);
        self.terrain.is_some().hash(&mut h);
        (sum.wrapping_add(h.finish()), all)
    }

    /// The draws of one light's six static faces: every usable region item and terrain cell in
    /// `range` of `eye`, minus the light's own body (`owner`, or the containment fallback), each
    /// culled to the faces its bound reaches. Matrices go into `mats`; returns how many items were
    /// dropped as the light's own body (the `WOW_TORCH_TRACE` readout).
    pub fn face_draws(
        &self,
        eye: Vec3,
        range: f32,
        owner: Option<LightOwner>,
        mut usable: impl FnMut(AssetId<Mesh>) -> bool,
        mats: &mut Vec<Mat4>,
        out: &mut [Vec<TorchDraw>; CUBE_FACES],
    ) -> u32 {
        let eye64 = eye.as_dvec3();
        let vps = cube_view_projs64(eye64);
        let r2 = range * range;
        let mut excluded = 0;
        // Per region: the admitted items' `(index range, world centre, radius)`; reused.
        let mut admitted: Vec<(Range<u32>, Option<Sphere>)> = Vec::new();
        for draw in self.regions() {
            let (lo, hi) = region_box(draw);
            if box_d2(lo, hi, eye) > r2 || !usable(draw.mesh.id()) {
                continue;
            }
            admitted.clear();
            for (item, caster) in draw.draws.iter().zip(&draw.casters) {
                if !caster_in_range(caster, eye, range) {
                    continue;
                }
                if torch_object_is_emitter(
                    &caster.object,
                    &caster.transform,
                    caster.local_aabb.as_ref(),
                    eye,
                    owner,
                ) {
                    excluded += 1;
                    continue;
                }
                admitted.push((item.index_range.clone(), caster_sphere(caster)));
            }
            if admitted.is_empty() {
                continue;
            }
            for (face, draws) in out.iter_mut().enumerate() {
                let mut ranges: Vec<Range<u32>> = Vec::new();
                for (r, sphere) in &admitted {
                    if sphere.is_some_and(|(c, rad)| !sphere_in_face(face, c - eye, rad)) {
                        continue;
                    }
                    match ranges.last_mut() {
                        Some(last) if last.end == r.start => last.end = r.end,
                        _ => ranges.push(r.clone()),
                    }
                }
                if ranges.is_empty() {
                    continue;
                }
                let origin = DMat4::from_translation(draw.origin.as_dvec3());
                draws.push(TorchDraw {
                    mesh: draw.mesh.id(),
                    ranges,
                    mat: push_mat(mats, (vps[face] * origin).as_mat4()),
                });
            }
        }
        // The ground: whole cells, absolute coordinates, so the face matrix itself.
        let mut absolute: [Option<u32>; CUBE_FACES] = [None; CUBE_FACES];
        for (id, lo, hi) in self.terrain.into_iter().flatten() {
            if box_d2(*lo, *hi, eye) > r2 || !usable(*id) {
                continue;
            }
            let (c, rad) = ((*lo + *hi) * 0.5, (*hi - *lo).length() * 0.5);
            for (face, draws) in out.iter_mut().enumerate() {
                if !sphere_in_face(face, c - eye, rad) {
                    continue;
                }
                let mat =
                    *absolute[face].get_or_insert_with(|| push_mat(mats, vps[face].as_mat4()));
                draws.push(TorchDraw {
                    mesh: *id,
                    ranges: Vec::new(),
                    mat,
                });
            }
        }
        excluded
    }
}

/// A world-space bounding sphere `(centre, radius)`.
type Sphere = (Vec3, f32);

/// Append `m` to the frame's matrix list and return its index.
pub(super) fn push_mat(mats: &mut Vec<Mat4>, m: Mat4) -> u32 {
    mats.push(m);
    (mats.len() - 1) as u32
}

/// Whether an item can cast into a cube at `eye` reaching `range`: never a cutout; a bounded item
/// whose transformed bounding sphere reaches the cube's sphere; an unbounded one always.
fn caster_in_range(caster: &GxCasterItem, eye: Vec3, range: f32) -> bool {
    !caster.cutout
        && caster.local_aabb.is_none_or(|aabb| {
            bound_in_range(
                &caster.transform,
                aabb.center.into(),
                aabb.half_extents.into(),
                eye,
                range,
            )
        })
}

/// The piece of `draw` a lamp at `flame` stands in, by its place in it: the smallest whose own shape
/// holds the flame, if one does.
pub(super) fn piece_around(draw: &GxCellDraw, flame: Vec3) -> Option<usize> {
    let (low, high) = region_box(draw);
    if box_d2(low, high, flame) > 1.0 {
        return None;
    }
    let size = |c: &GxCasterItem| caster_sphere(c).map_or(f32::INFINITY, |(_, radius)| radius);
    (draw.casters.iter().enumerate())
        .filter(|(_, c)| {
            let (object, bound) = (&c.object, c.local_aabb.as_ref());
            torch_object_is_emitter(object, &c.transform, bound, flame, None)
        })
        .min_by(|(_, a), (_, b)| size(a).total_cmp(&size(b)))
        .map(|(i, _)| i)
}

/// An item's transformed bounding sphere `(world centre, radius)`, `None` when it has no bound.
fn caster_sphere(caster: &GxCasterItem) -> Option<(Vec3, f32)> {
    caster.local_aabb.map(|aabb| {
        (
            caster.transform.transform_point(aabb.center.into()),
            (Vec3::from(aabb.half_extents) * caster.transform.scale.abs()).length(),
        )
    })
}

/// Whether a sphere at `v` (relative to the light) of radius `r` can reach cube face `face`'s
/// pyramid: the four side planes through the light, with a margin for the face's 90°+ε field.
fn sphere_in_face(face: usize, v: Vec3, r: f32) -> bool {
    let axis = face / 2;
    let sign = if face.is_multiple_of(2) { 1.0 } else { -1.0 };
    let comp = |i: usize| v[i];
    let d = sign * comp(axis);
    let (a, b) = (comp((axis + 1) % 3), comp((axis + 2) % 3));
    let slack = r * std::f32::consts::SQRT_2 + 0.02 * v.length();
    d - a.abs() >= -slack && d - b.abs() >= -slack
}

/// The render world's depth pipelines, one per caster vertex layout (static_gx regions, terrain
/// cells and the app's position-only part meshes each interleave differently), queued on first
/// sight of a layout.
#[derive(Resource)]
pub(super) struct TorchPipelines {
    pub layout: BindGroupLayoutDescriptor,
    shader: Handle<Shader>,
    by_layout: HashMap<CasterLayout, CachedRenderPipelineId>,
    /// MODERN (lighting, step B2): the atlas square clear and the live-page copy.
    clear: CachedRenderPipelineId,
    copy: CachedRenderPipelineId,
    pub copy_layout: BindGroupLayoutDescriptor,
}

impl TorchPipelines {
    pub fn new(
        layout: BindGroupLayoutDescriptor,
        shader: Handle<Shader>,
        clear: CachedRenderPipelineId,
        copy: CachedRenderPipelineId,
        copy_layout: BindGroupLayoutDescriptor,
    ) -> Self {
        Self {
            layout,
            shader,
            by_layout: HashMap::default(),
            clear,
            copy,
            copy_layout,
        }
    }

    pub fn clear<'a>(&self, cache: &'a PipelineCache) -> Option<&'a RenderPipeline> {
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_get_render_pipeline(cache, self.clear)
    }

    pub fn copy<'a>(&self, cache: &'a PipelineCache) -> Option<&'a RenderPipeline> {
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_get_render_pipeline(cache, self.copy)
    }

    /// Both rect pipelines compiled: until then no square can be cleared, so nothing renders.
    pub fn rects_ready(&self, cache: &PipelineCache) -> bool {
        self.clear(cache).is_some() && self.copy(cache).is_some()
    }

    /// The pipeline for `key`, queued now if this layout is new (ready a few frames later).
    pub fn id(&mut self, key: CasterLayout, cache: &PipelineCache) -> CachedRenderPipelineId {
        let (layout, shader) = (self.layout.clone(), self.shader.clone());
        *self
            .by_layout
            .entry(key)
            .or_insert_with(|| <active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_queue_render_pipeline(cache, descriptor(layout, shader, key)))
    }

    /// The compiled pipeline for `key`, if it has been queued and is ready.
    pub fn get<'a>(
        &self,
        key: CasterLayout,
        cache: &'a PipelineCache,
    ) -> Option<&'a RenderPipeline> {
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_get_render_pipeline(cache, *self.by_layout.get(&key)?)
    }
}

fn descriptor(
    layout: BindGroupLayoutDescriptor,
    shader: Handle<Shader>,
    (stride, offset): CasterLayout,
) -> RenderPipelineDescriptor {
    RenderPipelineDescriptor {
        label: Some("torch_depth".into()),
        layout: vec![layout],
        vertex: VertexState {
            shader,
            shader_defs: vec![],
            entry_point: Some("vertex".into()),
            buffers: vec![bevy::mesh::VertexBufferLayout {
                array_stride: stride,
                step_mode: VertexStepMode::Vertex,
                attributes: vec![VertexAttribute {
                    format: VertexFormat::Float32x3,
                    offset,
                    shader_location: 0,
                }],
            }],
        },
        // Depth only — no fragment, no colour targets.
        fragment: None,
        primitive: PrimitiveState {
            // Cull none: mixed-winding WMO and doodad geometry.
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: Some(DepthStencilState {
            format: TextureFormat::Depth32Float,
            depth_write_enabled: true,
            depth_compare: CompareFunction::GreaterEqual,
            stencil: StencilState::default(),
            bias: DepthBiasState::default(),
        }),
        multisample: MultisampleState {
            count: 1,
            ..Default::default()
        },
        ..default()
    }
}

/// Whether `id` can be drawn into a cube this frame: uploaded, sliced by the allocator, indexed,
/// with positions, and its layout's pipeline compiled (queued here on first sight). An uploaded
/// mesh with no indices is drawable (it draws nothing).
pub(super) fn mesh_usable(
    id: AssetId<Mesh>,
    meshes: &RenderAssets<RenderMesh>,
    allocator: &MeshAllocator,
    pipes: &mut TorchPipelines,
    cache: &PipelineCache,
) -> bool {
    let Some(mesh) =
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_assets_get(meshes, id)
    else {
        return false;
    };
    if let RenderMeshBufferInfo::Indexed { count: 0, .. } = mesh.buffer_info {
        return true;
    }
    let Some(key) = caster_layout(mesh) else {
        return false;
    };
    pipes.id(key, cache);
    pipes.get(key, cache).is_some()
        && <active_renderer::ActiveRenderer as ::renderer::Renderer>::mesh_allocator_mesh_vertex_slice(allocator, &id).is_some()
        && <active_renderer::ActiveRenderer as ::renderer::Renderer>::mesh_allocator_mesh_index_slice(allocator, &id).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sphere_is_drawn_into_the_faces_it_reaches() {
        // Straight ahead on +X: face 0 only.
        let v = Vec3::new(10.0, 0.0, 0.0);
        let faces: Vec<usize> = (0..6).filter(|f| sphere_in_face(*f, v, 0.5)).collect();
        assert_eq!(faces, vec![0]);
        // On the +X/+Y diagonal: both faces.
        let v = Vec3::new(10.0, 10.0, 0.0);
        let faces: Vec<usize> = (0..6).filter(|f| sphere_in_face(*f, v, 0.5)).collect();
        assert_eq!(faces, vec![0, 2]);
        // A big sphere around the light reaches every face.
        assert!((0..6).all(|f| sphere_in_face(f, Vec3::ZERO, 2.0)));
    }

    #[test]
    fn the_face_matrices_match_the_absolute_ones_after_recentring() {
        // A region recentred at `origin` drawn with vp * T(origin) (composed in f64, used in
        // f32) lands where the exact f64 projection of the absolute vertex lands.
        let eye = Vec3::new(9300.0, 40.0, -8800.0);
        let origin = Vec3::new(9310.0, 35.0, -8790.0);
        let local = Vec3::new(-2.5, 4.0, 1.0);
        // The point lies in face 0 (+X); every face's projective map is still checked.
        for (f, vp) in cube_view_projs64(eye.as_dvec3()).iter().enumerate() {
            let composed = (*vp * DMat4::from_translation(origin.as_dvec3())).as_mat4();
            let a = composed * local.extend(1.0);
            // The exact answer, all in f64.
            let b = *vp * (origin.as_dvec3() + local.as_dvec3()).extend(1.0);
            let (a, b) = (a.truncate() / a.w, (b.truncate() / b.w).as_vec3());
            assert!((a - b).length() < 1e-4, "face {f}: {a} vs {b}");
        }
    }
}
