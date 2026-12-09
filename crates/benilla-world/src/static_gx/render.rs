//! The render-world half of the retained pass: extraction of the published set, per-region GPU
//! assembly against the shared texture pool, the pipelines, and the draw node before the main
//! opaque pass. Texture dims and formats exist only here (BLP images are `RENDER_WORLD`-only), so
//! a region draws once every member's `GpuImage` is resident.

use bevy::camera::primitives::Aabb;
use bevy::core_pipeline::oit::OrderIndependentTransparencySettingsOffset;
use bevy::ecs::query::QueryItem;
use bevy::image::Image;
use bevy::mesh::VertexBufferLayout;
use bevy::pbr::{
    MeshPipeline, MeshPipelineViewLayoutKey, MeshViewBindGroup, ViewEnvironmentMapUniformOffset,
    ViewFogUniformOffset, ViewLightProbesUniformOffset, ViewLightsUniformOffset,
    ViewScreenSpaceReflectionsUniformOffset,
};
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::extract_component::{ExtractComponent, ExtractComponentPlugin};
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::mesh::allocator::MeshAllocator;
use bevy::render::mesh::RenderMesh;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_graph::{
    NodeRunError, RenderGraphContext, RenderGraphExt, RenderLabel, ViewNode, ViewNodeRunner,
};
use bevy::render::render_phase::TrackedRenderPass;
use bevy::render::render_resource::binding_types::{
    sampler, storage_buffer_read_only_sized, texture_2d_array, uniform_buffer_sized,
};
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue};
use bevy::render::texture::GpuImage;
use bevy::render::view::{Msaa, ViewDepthTexture, ViewTarget, ViewUniformOffset};
use bevy::render::{Render, RenderSystems};
use bevy::shader::ShaderDefVal;
use std::ops::Range;

use bevy::core_pipeline::core_3d::graph::{Core3d, Node3d};
use bevy::core_pipeline::core_3d::CORE_3D_DEPTH_FORMAT;

/// One baked item's draw facts, in bake order: the vertex word's low bits index its record.
#[derive(Clone)]
pub(crate) struct GxItemDraw {
    pub index_range: Range<u32>,
    pub texture: Option<AssetId<Image>>,
    /// GFX (normal maps): the texture's normal map, if it has one (record `x` bits 16..32).
    pub normal: Option<AssetId<Image>>,
    pub cutout: bool,
    pub two_sided: bool,
    #[allow(dead_code)] // bake-side bookkeeping; the node draws by index range alone
    pub vertex_range: Range<u32>,
    /// The selection key (a WMO group or a prop referrer set); `None` on cell items.
    pub group: Option<u16>,
    /// The authored batch order (the coplanar-MOBA clip-z nudge; 0 on cell items).
    pub order: u16,
    /// The MOMT SIDN night-glow colour (gamma bytes; zero on cell items).
    pub sidn: [u8; 3],
    /// The interior prop's SH-probe slot, record column w bits 1..=13; 0 elsewhere.
    pub slot: u16,
    /// MONKEY (ext-class night law): this is an EXTERIOR-class WMO batch at BUILDING scale — the
    /// record table's bit 27 (see [`RECORD_EXT_NIGHT_BIT`]). False on cells, props and interior
    /// batches.
    pub ext_night: bool,
    /// MONKEY (enclosed day floor): this is an INTERIOR-class WMO batch whose group sits inside a
    /// building-scale shell — the record table's bit 28 (see [`RECORD_ENCLOSED_BIT`]). False on
    /// cells, props, exterior batches, and every group of a dungeon (which authors no shell).
    pub enclosed: bool,
}

/// One baked cell or region, published by the main-world flush.
#[derive(Clone)]
pub(crate) struct GxCellDraw {
    pub mesh: Handle<Mesh>,
    /// The recentring origin: shader world = vertex + origin.
    pub origin: Vec3,
    /// Mesh-local bound (recentred); world bound = origin + this.
    pub aabb: Aabb,
    pub draws: Vec<GxItemDraw>,
    /// The exile kill bitmap, bit i dropping item i; all-zero on regions.
    pub killed: Vec<u64>,
    /// Bumped on every bitmap change; the render side re-syncs the kill column on a new one.
    pub killed_rev: u32,
    /// Mesh-local bounds per selection key (group or referrer set) for the cull; empty on cells.
    pub groups: Vec<(u16, Aabb)>,
    /// A prop region's distinct referrer sets, indexed like `groups`.
    pub sets: Vec<std::sync::Arc<[u16]>>,
}

/// Marks the views the retained pass draws into: the world camera, the water's mirrors and the
/// probe's faces, so no portrait-booth view gets world cells. The mirrors and faces draw the world
/// camera's cull list (the probe cull widens it around the capture point).
#[derive(Component, Clone, Copy, Default, ExtractComponent)]
pub(crate) struct StaticGxView;

/// The views that take the retained pass, before they are marked: the world camera, the water's
/// mirrors and the probe's faces.
type UnmarkedPassViews<'w, 's> = Query<
    'w,
    's,
    Entity,
    (
        Or<(
            With<crate::view::WorldCamera>,
            With<crate::liquid::ReflectionCamera>,
            With<crate::liquid::ProbeFace>,
        )>,
        Without<StaticGxView>,
    ),
>;

/// Mark the views that take the pass, again whenever one respawns.
fn mark_world_camera(mut commands: Commands, cam: UnmarkedPassViews) {
    for e in &cam {
        commands.entity(e).insert(StaticGxView);
    }
}

/// One entry of the doodad-phase draw list: ADT-doodad cells and WMO-prop regions are one phase
/// in the 1.12 order (the M2 scene, after the WMOs), so they sort near-first together.
#[derive(Clone, PartialEq)]
pub(crate) enum GxDoodadVis {
    Cell((i32, i32)),
    Prop(Entity, GxSel),
}

/// One region's verdicts this frame, indexed by group (WMO) or referrer set (props).
#[derive(Clone, Default, PartialEq)]
pub(crate) struct GxSel {
    /// Drawn this frame: PVS ∧ frustum ∧ farclip ∧ the exterior window gate.
    pub drawn: Vec<bool>,
    /// On the interior fog lane: the client's per-group `[0xca7f00]`, from the portal flood
    /// ([`crate::wmo_portal::GroupPvs::interior_fog`]).
    pub fog: Vec<bool>,
}

/// The published half the render world clones each frame. Regions sit behind `Arc`, so the clones
/// are refcount bumps and the kill scan, the one writer, copies a region on write.
#[derive(Clone, Default, Resource, ExtractResource)]
pub(crate) struct GxWorld {
    pub cells: HashMap<(i32, i32), std::sync::Arc<GxCellDraw>>,
    /// This frame's doodad-phase draw list, near-first across cells and prop regions.
    pub visible: Vec<GxDoodadVis>,
    pub wmos: HashMap<Entity, std::sync::Arc<GxCellDraw>>,
    /// The prop regions, keyed like `wmos` but apart, so a prop arrival never re-bakes a building.
    pub props: HashMap<Entity, std::sync::Arc<GxCellDraw>>,
    /// This frame's per-group admission per WMO region; the node draws only admitted runs.
    pub visible_wmos: Vec<(Entity, GxSel)>,
}

use super::pool::GxTexturePool;

/// The render-world step that gives named textures their pool layer. A material that binds one
/// of the world's textures prepares after it, so its bind group holds the layer: the model
/// material by the order set here, and whatever else binds one by following the model material.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
struct GxPoolAdopt;

/// Named textures whose `GpuImage` has not landed, each with the frames it has waited.
#[derive(Resource, Default)]
struct GxPoolWaiting {
    ids: HashMap<bevy::asset::AssetId<Image>, u16>,
    /// The collector's [`super::StaticGx::clear`] count as last extracted.
    epoch: u32,
    /// The count moved: the pool and the assembled regions go before anything else is assigned.
    reset: bool,
}

/// A named texture whose upload has not shown in this many frames never will (a failed load); a
/// late one still takes its layer when its region assembles.
const POOL_WAIT_FRAMES: u16 = 4096;

/// How often [`adopt_pool_textures`] looks for layers to hand back.
const POOL_SWEEP_FRAMES: u32 = 128;

/// Gather the textures named since the last frame: by the model loaders as they ask for one
/// ([`benilla_assets::WorldTextureNotes`]), which is ahead of its upload, and by the collector as
/// it accepts one, which catches whatever the loaders' note missed.
fn extract_pool_announce(
    gx: bevy::render::Extract<Option<Res<super::StaticGx>>>,
    notes: bevy::render::Extract<Option<Res<benilla_assets::WorldTextureNotes>>>,
    mut waiting: ResMut<GxPoolWaiting>,
) {
    let noted = notes.as_ref().map(|n| n.take()).unwrap_or_default();
    let Some(gx) = gx.as_ref() else {
        return;
    };
    if gx.epoch != waiting.epoch {
        waiting.epoch = gx.epoch;
        waiting.reset = true;
    }
    for id in gx.announce.take().into_iter().chain(noted) {
        waiting.ids.entry(id).or_insert(0);
    }
}

/// Give each named texture its layer the frame its `GpuImage` lands, and re-point the `GpuImage`
/// at it ([`GxTexturePool::assign`]), ahead of the materials that bind it.
fn adopt_pool_textures(
    mut waiting: ResMut<GxPoolWaiting>,
    mut pool: ResMut<GxTexturePool>,
    mut cache: ResMut<GxGpuCache>,
    mut images: ResMut<RenderAssets<GpuImage>>,
    adapter: Res<bevy::render::renderer::RenderAdapterInfo>,
    render_device: Res<RenderDevice>,
    render_queue: Res<RenderQueue>,
    mut graded: Local<bool>,
    mut frame: Local<u32>,
) {
    if !*graded {
        *graded = true;
        // By name: the crate does not link wgpu's own enum.
        pool.set_adopts(matches!(
            adapter.backend.to_str(),
            "vulkan" | "metal" | "dx12"
        ));
    }
    if waiting.reset {
        waiting.reset = false;
        pool.reset(|id| images.get(id).is_some());
        cache.cells.clear();
        cache.wmos.clear();
        cache.props.clear();
    }
    *frame = frame.wrapping_add(1);
    if frame.is_multiple_of(POOL_SWEEP_FRAMES) {
        // Before this frame's textures take a layer, so one handed back is theirs to take.
        pool.sweep(
            |id| images.get(id).is_some(),
            || {
                let regions = cache.cells.values();
                let regions = regions.chain(cache.wmos.values());
                let regions = regions.chain(cache.props.values());
                regions.flat_map(|gpu| gpu.layers.iter().copied()).collect()
            },
        );
    }
    if waiting.ids.is_empty() {
        return;
    }
    if !pool.adopts() {
        waiting.ids.clear();
        return;
    }
    let images = images.bypass_change_detection();
    waiting.ids.retain(|id, age| {
        let Some(g) = images.get_mut(*id) else {
            *age += 1;
            return *age < POOL_WAIT_FRAMES;
        };
        pool.assign(*id, g, &render_device);
        false
    });
    // Now, not with the regions: a material prepared this frame samples the layer.
    pool.drain_pending(&render_device, &render_queue);
}

/// Record column w, bit 14: the item's interior fog lane, read by `static_gx.wgsl`. Bit 0 is the
/// kill bit and bits 1..=13 the probe slot.
const RECORD_FOG_BIT: u32 = 1 << 14;

/// MONKEY (room gate): record column `w` bits 15..=26 — the item's ROOM KEY, `group + 1` so that
/// **0 means "this item names no room"** and the shader's gate lets every fixture through (a
/// terrain-cell item; a WMO prop whose referrer set is not exactly one group). Bit 14 is the fog
/// lane, so 15 is the first free bit, and 12 bits covers every shipped WMO (the largest,
/// Stratholme, has 92 groups). **Keep in sync with `static_gx.wgsl`'s `RECORD_ROOM_SHIFT` /
/// `RECORD_ROOM_MASK`.**
const RECORD_ROOM_SHIFT: u32 = 15;
const RECORD_ROOM_MASK: u32 = 0xfff;

/// MONKEY (ext-class night law): record column `w`, bit 27 — this batch's group is EXTERIOR-class
/// but at BUILDING scale (an inn's shell, a basement stairwell), so after dark `static_gx.wgsl`
/// blends it off the sky-lit exterior law and onto the interior room law. The room key occupies
/// bits 15..=26, so 27 is the first free bit. **Keep in sync with `static_gx.wgsl`'s
/// `RECORD_EXT_NIGHT`.**
const RECORD_EXT_NIGHT_BIT: u32 = 1 << 27;

/// MONKEY (enclosed day floor): record column `w`, bit 28 — this batch's group is an INTERIOR room
/// inside a building-scale exterior shell, so by day `static_gx.wgsl` gives its room law a
/// sun-driven ambient floor (the daylight a doorway lets in, for the doorways this renderer cannot
/// locate). Bit 27 is the night law, so 28 is the first free bit; bits 29..=31 remain free.
/// **Keep in sync with `static_gx.wgsl`'s `RECORD_ENCLOSED`.**
const RECORD_ENCLOSED_BIT: u32 = 1 << 28;

/// The room key for one baked item: `group + 1` for a WMO surface batch, and for a PROP batch whose
/// referrer set names exactly one group (a prop in one room — the common case); 0 for a terrain
/// cell, and for a multi-room prop, which stays ungated because a single key cannot express it.
fn room_key(item: &GxItemDraw, sets: &[std::sync::Arc<[u16]>]) -> u32 {
    let Some(sel) = item.group else {
        return 0; // a cell item: no building, no room
    };
    let group = if sets.is_empty() {
        sel // a WMO region's selection grain IS the group
    } else {
        match sets.get(usize::from(sel)).map(|s| &s[..]) {
            Some([g]) => *g,
            _ => return 0, // unnamed or multi-room prop
        }
    };
    (u32::from(group) + 1).min(RECORD_ROOM_MASK) << RECORD_ROOM_SHIFT
}

/// One coalesced draw run: adjacent live bake items sharing (bind-group slot, pipeline
/// bucket, group). Killed items are SKIPPED at build time (B3): a run never carries an exiled
/// or gone item, so a far cell of fully-faded faders submits no vertex work at all (the WGSL
/// kill-bit collapse stays as the belt for the same frame's record table).
struct GxRun {
    /// Index into the region's `bind_groups`, not a pool class.
    slot: usize,
    cutout: bool,
    two_sided: bool,
    index_range: Range<u32>,
    /// The run's selection key; `None` for a cell run, which always draws.
    group: Option<u16>,
}

/// A region's assembled GPU state, cached until its bake (mesh handle) changes.
struct GxCellGpu {
    mesh: AssetId<Mesh>,
    /// One bind group per (albedo class, normal-map class) pair the region's items touch.
    bind_groups: Vec<((u16, u16), BindGroup)>,
    record_table: Buffer,
    /// Held alive for the bind groups that reference it, and re-bound by
    /// [`refresh_gx_samplers`] when the texture filter moves.
    cell_uniform: Buffer,
    /// Per item, its index into `bind_groups`, kept for kill-driven run rebuilds.
    item_slot: Vec<u16>,
    /// Each pool (class, layer) the region draws from, once: what keeps a layer from going back
    /// to its class ([`GxTexturePool::sweep`]) while this region is assembled.
    layers: Vec<(u16, u16)>,
    runs: Vec<GxRun>,
    /// CPU copy of the record table, which the kill and fog syncs rewrite and re-upload.
    records: Vec<[u32; 4]>,
    killed_applied: u32,
    /// The [`GxSel::fog`] the records were last written from; empty until the first sync.
    fog_applied: Vec<bool>,
    /// GFX (normal maps): items assembled without their normal map because its upload had not
    /// landed; the region re-assembles a few times ([`NORMAL_RETRY_FRAMES`]) to pick them up.
    normals_missing: bool,
    /// How many of those re-assemblies this region has had ([`NORMAL_RETRIES`] at most, so a map
    /// that failed to load costs a bounded number of rebuilds, never a blank building).
    normal_retries: u8,
}

/// GFX (normal maps): how often a region missing a normal map re-assembles...
const NORMAL_RETRY_FRAMES: u32 = 30;
/// ...and how many times, about 10 s at 60 Hz.
const NORMAL_RETRIES: u8 = 20;

/// GFX (normal maps): record `x` keeps the albedo layer in its low 16 bits and `normal layer + 1`
/// (0 = none) in its high 16. **Keep in sync with `static_gx.wgsl`'s `RECORD_LAYER_MASK`.**
const RECORD_NORMAL_SHIFT: u32 = 16;

#[derive(Resource, Default)]
struct GxGpuCache {
    cells: HashMap<(i32, i32), GxCellGpu>,
    wmos: HashMap<Entity, GxCellGpu>,
    props: HashMap<Entity, GxCellGpu>,
}

/// What a view decides about a pipeline: its sample count and its main texture's format. The world
/// camera multisamples at `gxMultisample`; the mirrors and probe faces never do
/// ([`crate::liquid::mirror_view_shape`]), so with MSAA on the pass draws under two keys a frame.
type GxPipeKey = (u32, TextureFormat);

/// The key of the view a pass draws into: the sample count its colour and depth attachments carry
/// and the format of its colour target (`ViewTarget::main_texture_format`).
fn pipe_key(msaa: &Msaa, format: TextureFormat) -> GxPipeKey {
    (msaa.samples(), format)
}

/// The pipeline set a view draws with: its own key's, and none until that key is served.
fn view_set<'a, Id>(
    sets: &'a HashMap<GxPipeKey, GxPipelineSet<Id>>,
    msaa: &Msaa,
    format: TextureFormat,
) -> Option<&'a GxPipelineSet<Id>> {
    sets.get(&pipe_key(msaa, format))
}

/// The pass's pipelines for one view key.
struct GxPipelineSet<Id = CachedRenderPipelineId> {
    /// Keyed `(cutout, two_sided)`.
    colour: HashMap<(bool, bool), Id>,
    /// The same four, depth-only, for the depth prepass — see [`StaticGxPrepassNode`]. Separate
    /// rather than a flag on the above because they differ in the two things a pipeline cannot
    /// branch on: no colour target, and a fragment that only discards.
    depth: HashMap<(bool, bool), Id>,
}

#[derive(Resource)]
struct GxPipelines {
    view_layout: BindGroupLayoutDescriptor,
    cell_layout: BindGroupLayoutDescriptor,
    light_layout: BindGroupLayoutDescriptor,
    /// MONKEY (torch shadows Phase 1): group 3 — the torch depth array + comparison sampler + the
    /// ≤16-entry `TorchTable` uniform. Present on every static_gx pipeline (`TORCH_SHADOWS` def).
    torch_layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    sampler_clamp: Sampler,
    /// One set per view key the pass has drawn into — the world camera's, and the water's mirror
    /// and probe faces, which carry their own sample count and colour format. A pipeline
    /// specialised for one of those is not valid for another, and a set stays once served: a
    /// probe face renders only while a capture runs, and rebuilding its eight shaders every time
    /// it woke would stutter the frame that woke it.
    ///
    /// MONKEY (sun shadow perf): the live `shadowFilter` is a shader DEF, so it cannot join the
    /// key without multiplying every view's set. It sits beside the map instead and a flip clears
    /// the lot — the posture it already had: once per CHANGE, not per frame, and a cvar A/B costs
    /// a shader build while a rendered frame costs nothing.
    sets: HashMap<GxPipeKey, GxPipelineSet>,
    gaussian: Option<bool>,
}

fn init_pipelines(
    mut commands: Commands,
    mesh_pipeline: Res<MeshPipeline>,
    render_device: Res<RenderDevice>,
) {
    // Use Bevy's real mesh-view layout for the retained pass. Besides the view and light records,
    // this carries the directional shadow textures and comparison samplers produced for the
    // world camera. The old two-binding layout could render the city, but it had no legal way for
    // `static_gx.wgsl` to receive the shadow map.
    let view_layout = mesh_pipeline
        .get_view_layout(MeshPipelineViewLayoutKey::empty())
        .main_layout
        .clone();
    // The pass's own extra (group 2): the shared light storage.
    // MONKEY (room gate): binding 1 is the per-fixture ROOM CLAIM table — which WMO groups each
    // packed interior fixture may light. Its own buffer, never a `WowLight` extension: that struct
    // is mirrored by three shaders plus the portrait booth and a resize there vanishes every
    // building in the world.
    let light_layout = BindGroupLayoutDescriptor::new(
        "static_gx_light_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::VERTEX_FRAGMENT,
            (
                storage_buffer_read_only_sized(false, None),
                storage_buffer_read_only_sized(false, None),
            ),
        ),
    );
    let cell_layout = BindGroupLayoutDescriptor::new(
        "static_gx_cell_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::VERTEX_FRAGMENT,
            (
                // origin (xyz) + pad
                uniform_buffer_sized(false, Some(std::num::NonZero::new(16).unwrap())),
                // the per-item record table
                storage_buffer_read_only_sized(false, None),
                texture_2d_array(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                sampler(SamplerBindingType::Filtering),
                // GFX (normal maps): the normal-map class's array (the white class when none),
                // sampled with the repeat sampler above: no new sampler.
                texture_2d_array(TextureSampleType::Float { filterable: true }),
            ),
        ),
    );
    // TWO samplers per array — repeat and clamp, both matching the BLP loader's model albedo
    // sampler exactly. Parity with `blp.rs` was always the rule here; what changed is that
    // `blp.rs` no longer picks the numbers. The mip filter and the anisotropy are the process
    // filter policy's (`benilla_assets::tex_filter`), which the reference forces onto every
    // texture it creates from `[0x835250]`/`[0x835254]` — so this lane stays in step by asking
    // the same question rather than by copying the same literals. The shader selects by the
    // vertex word's wrap bits: a shared array cannot carry per-layer address modes. The rare
    // MIXED-wrap batch (repeat one axis, clamp the other) keeps the repeat sampler plus the
    // shader's half-texel inset clamp on its clamped axis — an approximation confined to that
    // class (decision 0763's silhouette concern, honoured per axis).
    // MONKEY (torch shadows Phase 1): group 3 — the interior torch depth map (a Depth32Float
    // 2D-array sampled through a `GreaterEqual` comparison sampler) + the ≤16-entry `TorchTable`
    // uniform (count/positions/view_projs). Fragment-only; declared behind the shader's
    // `TORCH_SHADOWS` def, which the specialization below always sets for this pipeline family.
    let torch_layout = BindGroupLayoutDescriptor::new(
        "static_gx_torch_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                // A depth 2D-array (= WGSL `texture_depth_2d_array`): no dedicated helper, so a
                // `texture_2d_array` with the Depth sample type.
                texture_2d_array(TextureSampleType::Depth),
                sampler(SamplerBindingType::Comparison),
                // MONKEY (static torch cache): count@0 (16), positions[16]@16 (256),
                // view_projs[96]@272 (6144) = 6416 bytes. Both shader copies and the shared
                // material storage buffer use these same bytes; a drift hides every building.
                uniform_buffer_sized(
                    false,
                    Some(
                        std::num::NonZero::new(super::torch_depth::TORCH_TABLE_BYTES)
                            .expect("TORCH_TABLE_BYTES is non-zero"),
                    ),
                ),
            ),
        ),
    );
    let make = |label: &'static str, mode: AddressMode| gx_sampler(&render_device, label, mode);
    // MONKEY (room gate): the claim table's persistent GPU buffer, written every frame by
    // `prepare_room_claims`. Created here (RenderStartup) rather than beside the shared light
    // buffer so the whole binding — layout, buffer, upload — lives with its one reader.
    commands.insert_resource(GxRoomClaims(render_device.create_buffer(
        &BufferDescriptor {
            label: Some("static_gx_room_claims"),
            size: crate::lighting::room_claim_bytes(),
            usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        },
    )));
    commands.insert_resource(GxPipelines {
        view_layout,
        cell_layout,
        light_layout,
        torch_layout,
        sampler: make(GX_SAMPLER_REPEAT, AddressMode::Repeat),
        sampler_clamp: make(GX_SAMPLER_CLAMP, AddressMode::ClampToEdge),
        sets: HashMap::default(),
        gaussian: None,
    });
}

/// A pass view's pipeline-key inputs.
type GxViewKey = (&'static Msaa, &'static ViewTarget, &'static StaticGxView);

/// The bake's interleaved vertex layout, in the attribute-id order Bevy interleaves by: position,
/// normal, uv, colour, then the word and anchor (988_101, 988_102). Keep in sync with `bake_cell`
/// and `static_gx.wgsl`.
fn vertex_layout() -> VertexBufferLayout {
    VertexBufferLayout {
        array_stride: 64,
        step_mode: VertexStepMode::Vertex,
        attributes: vec![
            VertexAttribute {
                format: VertexFormat::Float32x3,
                offset: 0,
                shader_location: 0,
            },
            VertexAttribute {
                format: VertexFormat::Float32x3,
                offset: 12,
                shader_location: 1,
            },
            VertexAttribute {
                format: VertexFormat::Float32x2,
                offset: 24,
                shader_location: 2,
            },
            VertexAttribute {
                format: VertexFormat::Float32x4,
                offset: 32,
                shader_location: 5,
            },
            VertexAttribute {
                format: VertexFormat::Uint32,
                offset: 48,
                shader_location: 3,
            },
            VertexAttribute {
                format: VertexFormat::Float32x3,
                offset: 52,
                shader_location: 4,
            },
        ],
    }
}

const GX_SAMPLER_REPEAT: &str = "static_gx_repeat";
const GX_SAMPLER_CLAMP: &str = "static_gx_clamp";

/// One of static_gx's two samplers at the live texture-filter policy. static_gx does not sample
/// a `GpuImage` — it copies art into its own pool arrays — so it carries its own pair rather than
/// wearing [`benilla_assets::POLICY_SAMPLER_LABEL`], and refreshes them itself below.
fn gx_sampler(render_device: &RenderDevice, label: &'static str, mode: AddressMode) -> Sampler {
    let filter = benilla_assets::tex_filter();
    render_device.create_sampler(&SamplerDescriptor {
        label: Some(label),
        min_filter: FilterMode::Linear,
        mag_filter: FilterMode::Linear,
        mipmap_filter: filter.gpu_mipmap_filter(),
        address_mode_u: mode,
        address_mode_v: mode,
        anisotropy_clamp: filter.anisotropy_clamp(),
        ..Default::default()
    })
}

/// Re-sample static_gx when `trilinear` or `anisotropic` moves: a fresh pair of samplers, and
/// every cached region's bind groups built again around them.
///
/// Rebuilt, not dropped. Clearing [`GxGpuCache`] would be one line, but a region with no GPU state
/// does not draw — every building in view would blink out and then trickle back under the bake
/// budget. Everything a cell bind group needs is already on the cached region (its uniform, its
/// record table) or in the pool (the class view), so this is five bindings per group and no bake,
/// no upload and no re-assembly of anything.
fn refresh_gx_samplers(
    pipes: &mut GxPipelines,
    cache: &mut GxGpuCache,
    pool: &GxTexturePool,
    pipeline_cache: &PipelineCache,
    render_device: &RenderDevice,
) {
    pipes.sampler = gx_sampler(render_device, GX_SAMPLER_REPEAT, AddressMode::Repeat);
    pipes.sampler_clamp = gx_sampler(render_device, GX_SAMPLER_CLAMP, AddressMode::ClampToEdge);
    let cell_layout = pipeline_cache.get_bind_group_layout(&pipes.cell_layout);
    let mut rebuilt = 0usize;
    for gpu in cache
        .cells
        .values_mut()
        .chain(cache.wmos.values_mut())
        .chain(cache.props.values_mut())
    {
        let GxCellGpu {
            bind_groups,
            record_table,
            cell_uniform,
            ..
        } = gpu;
        for ((class, normal_class), bind_group) in bind_groups.iter_mut() {
            *bind_group = render_device.create_bind_group(
                "static_gx_cell",
                &cell_layout,
                &BindGroupEntries::sequential((
                    cell_uniform.as_entire_binding(),
                    record_table.as_entire_binding(),
                    pool.view(*class),
                    &pipes.sampler,
                    &pipes.sampler_clamp,
                    pool.view(*normal_class),
                )),
            );
            rebuilt += 1;
        }
    }
    info!("static_gx: {rebuilt} cell bind groups re-sampled at the new texture filter");
}

/// Specialize the four pipelines for the world view, and assemble visible regions' GPU state.
fn prepare_static_gx(
    gx: Res<GxWorld>,
    mut cache: ResMut<GxGpuCache>,
    mut pool: ResMut<GxTexturePool>,
    mut pipes: ResMut<GxPipelines>,
    pipeline_cache: Res<PipelineCache>,
    render_device: Res<RenderDevice>,
    render_queue: Res<RenderQueue>,
    asset_server: Res<AssetServer>,
    mesh_pipeline: Res<MeshPipeline>,
    mut images: ResMut<RenderAssets<GpuImage>>,
    views: Query<GxViewKey>,
    // MONKEY (sun shadow perf): the live `shadowFilter`, extracted from the main world. `Option`
    // because `ExtractResourcePlugin` only publishes it while the lighting plugin is in the app
    // (a bare static_gx harness has no lighting) — absent reads as the shipped Gaussian.
    shadow_filter: Option<Res<crate::lighting::ShadowFilterGaussian>>,
    // The texture-filter revision this system last saw; `Local` for the same reason
    // `specialized_for` is a field — once per CHANGE, not per frame.
    mut filter_seen: Local<Option<u32>>,
    // GFX (normal maps): the frame count the normal-map retries pace on.
    mut frame: Local<u32>,
) {
    *frame = frame.wrapping_add(1);
    let shadow_gaussian = shadow_filter.is_none_or(|f| f.0);
    let _t = super::gx_perf_guard(3);
    // Ahead of the no-view return: a policy change while nothing is drawn still has to land, or
    // it would be dropped and the next change would be the only one that counted.
    if crate::tex_filter_live::revision_moved(&mut filter_seen) {
        refresh_gx_samplers(
            &mut pipes,
            &mut cache,
            &pool,
            &pipeline_cache,
            &render_device,
        );
    }
    // A shader-def change invalidates every view's set at once; the def is not in the key.
    if pipes.gaussian != Some(shadow_gaussian) {
        pipes.sets.clear();
        pipes.gaussian = Some(shadow_gaussian);
    }
    // Every view the pass draws into, not just the world camera's.
    let unserved: Vec<(GxPipeKey, Msaa)> = views
        .iter()
        .map(|(msaa, target, _)| (pipe_key(msaa, target.main_texture_format()), *msaa))
        .filter(|(key, _)| !pipes.sets.contains_key(key))
        .collect();
    if !unserved.is_empty() {
        let shader: Handle<Shader> =
            asset_server.load("embedded://benilla_world/shaders/static_gx.wgsl");
        for (key, msaa) in unserved {
            let (samples, format) = key;
            pipes.view_layout = mesh_pipeline
                .get_view_layout(MeshPipelineViewLayoutKey::from(msaa))
                .main_layout
                .clone();
            let mut set = GxPipelineSet {
                colour: HashMap::default(),
                depth: HashMap::default(),
            };
            for cutout in [false, true] {
                for two_sided in [false, true] {
                    let mut defs = vec![];
                    // The retained pipeline is custom, so it must opt into the same PCF branch the
                    // world camera's `ShadowFilteringMethod` gives every Bevy-material receiver;
                    // otherwise `shadows::fetch_directional_shadow` falls back to a constant 1.0.
                    // MONKEY (sun shadow perf): that method is the live `shadowFilter` cvar, so the
                    // def follows it — the ground and the buildings on it must filter alike.
                    defs.push(ShaderDefVal::from(if shadow_gaussian {
                        "SHADOW_FILTER_METHOD_GAUSSIAN"
                    } else {
                        "SHADOW_FILTER_METHOD_HARDWARE_2X2"
                    }));
                    // MONKEY (torch shadows Phase 1): arm the shader's group-3 torch-map code. Set
                    // on EVERY static_gx pipeline so the group-3 bindings (always bound by the
                    // node) match.
                    defs.push(ShaderDefVal::from("TORCH_SHADOWS"));
                    if cutout {
                        defs.push(ShaderDefVal::from("GX_CUTOUT"));
                    }
                    // The depth-only twin is the same vertex stage with no colour target and a
                    // fragment that only discards, which is what the prepass the water's Hi-Z
                    // march reads needs; it cannot be a flag on the colour pipeline, because a
                    // pipeline branches on neither of those.
                    for depth_only in [false, true] {
                        let id = pipeline_cache.queue_render_pipeline(RenderPipelineDescriptor {
                            label: Some(
                                format!(
                                    "static_gx c{} t{}{} {}x {:?}",
                                    u8::from(cutout),
                                    u8::from(two_sided),
                                    if depth_only { " depth" } else { "" },
                                    samples,
                                    format
                                )
                                .into(),
                            ),
                            layout: vec![
                                pipes.view_layout.clone(),
                                pipes.cell_layout.clone(),
                                pipes.light_layout.clone(),
                                pipes.torch_layout.clone(),
                            ],
                            vertex: VertexState {
                                shader: shader.clone(),
                                shader_defs: defs.clone(),
                                entry_point: Some("vertex".into()),
                                buffers: vec![vertex_layout()],
                            },
                            fragment: Some(FragmentState {
                                shader: shader.clone(),
                                shader_defs: defs.clone(),
                                // PERF (depth prepass): the depth twin runs the discards-only
                                // `fragment_prepass`, not the whole lit `fragment` with its
                                // colour thrown away (which made the prepass cost ~3 ms).
                                entry_point: Some(
                                    if depth_only {
                                        "fragment_prepass"
                                    } else {
                                        "fragment"
                                    }
                                    .into(),
                                ),
                                targets: if depth_only {
                                    vec![]
                                } else {
                                    vec![Some(ColorTargetState {
                                        format,
                                        blend: None,
                                        write_mask: ColorWrites::ALL,
                                    })]
                                },
                            }),
                            primitive: PrimitiveState {
                                cull_mode: (!two_sided).then_some(Face::Back),
                                ..Default::default()
                            },
                            depth_stencil: Some(DepthStencilState {
                                format: CORE_3D_DEPTH_FORMAT,
                                depth_write_enabled: true,
                                depth_compare: CompareFunction::GreaterEqual,
                                stencil: StencilState::default(),
                                bias: DepthBiasState::default(),
                            }),
                            multisample: MultisampleState {
                                count: samples,
                                ..Default::default()
                            },
                            ..default()
                        });
                        if depth_only {
                            set.depth.insert((cutout, two_sided), id);
                        } else {
                            set.colour.insert((cutout, two_sided), id);
                        }
                    }
                }
            }
            pipes.sets.insert(key, set);
        }
    }

    // Nothing published: nothing to assemble. The pool stays (`adopt_pool_textures` resets it with
    // the map): textures named ahead of the first bake already live in it.
    if gx.cells.is_empty() && gx.wmos.is_empty() && gx.props.is_empty() {
        cache.cells.clear();
        cache.wmos.clear();
        cache.props.clear();
        return;
    }

    // Drop cache entries whose region vanished or re-baked.
    cache
        .cells
        .retain(|c, gpu| gx.cells.get(c).is_some_and(|d| d.mesh.id() == gpu.mesh));
    cache
        .wmos
        .retain(|e, gpu| gx.wmos.get(e).is_some_and(|d| d.mesh.id() == gpu.mesh));
    cache
        .props
        .retain(|e, gpu| gx.props.get(e).is_some_and(|d| d.mesh.id() == gpu.mesh));

    // GFX (normal maps): regions assembled before a normal map landed go round again, a bounded
    // number of times; the retry count rides across the rebuild.
    let (mut retry_cells, mut retry_wmos, mut retry_props) = (Vec::new(), Vec::new(), Vec::new());
    if frame.is_multiple_of(NORMAL_RETRY_FRAMES) {
        evict_for_normals(&mut cache.cells, &mut retry_cells);
        evict_for_normals(&mut cache.wmos, &mut retry_wmos);
        evict_for_normals(&mut cache.props, &mut retry_props);
    }

    for vis in &gx.visible {
        match vis {
            GxDoodadVis::Cell(cell) => {
                if cache.cells.contains_key(cell) {
                    continue;
                }
                let Some(draw) = gx.cells.get(cell) else {
                    continue;
                };
                if let Some(gpu) = assemble_region(
                    draw,
                    0, // a terrain cell belongs to no building (MONKEY, room gate)
                    &mut pool,
                    &pipes,
                    &pipeline_cache,
                    &render_device,
                    &render_queue,
                    images.bypass_change_detection(),
                ) {
                    cache.cells.insert(*cell, gpu);
                }
            }
            GxDoodadVis::Prop(entity, _) => {
                if cache.props.contains_key(entity) {
                    continue;
                }
                let Some(draw) = gx.props.get(entity) else {
                    continue;
                };
                if let Some(gpu) = assemble_region(
                    draw,
                    entity.index().index(),
                    &mut pool,
                    &pipes,
                    &pipeline_cache,
                    &render_device,
                    &render_queue,
                    images.bypass_change_detection(),
                ) {
                    cache.props.insert(*entity, gpu);
                }
            }
        }
    }
    for (entity, _) in &gx.visible_wmos {
        if cache.wmos.contains_key(entity) {
            continue;
        }
        let Some(draw) = gx.wmos.get(entity) else {
            continue;
        };
        if let Some(gpu) = assemble_region(
            draw,
            entity.index().index(),
            &mut pool,
            &pipes,
            &pipeline_cache,
            &render_device,
            &render_queue,
            images.bypass_change_detection(),
        ) {
            cache.wmos.insert(*entity, gpu);
        }
    }
    restore_retries(&mut cache.cells, retry_cells);
    restore_retries(&mut cache.wmos, retry_wmos);
    restore_retries(&mut cache.props, retry_props);
    pool.drain_pending(&render_device, &render_queue);

    // The kill-bit sync: on a new bitmap revision, rewrite the kill column, re-upload and rebuild
    // the runs. A cell that changed out of view syncs on re-entry.
    for vis in &gx.visible {
        let GxDoodadVis::Cell(cell) = vis else {
            continue; // prop regions carry no faders
        };
        let (Some(gpu), Some(draw)) = (cache.cells.get_mut(cell), gx.cells.get(cell)) else {
            continue;
        };
        if gpu.killed_applied == draw.killed_rev {
            continue;
        }
        for (i, rec) in gpu.records.iter_mut().enumerate() {
            // Column w carries the probe slot (B4) and the room key (MONKEY, room gate) in the
            // high bits — rewrite only bit 0.
            rec[3] = (rec[3] & !1) | kill_bit(&draw.killed, i);
        }
        render_queue.write_buffer(&gpu.record_table, 0, bytemuck::cast_slice(&gpu.records));
        gpu.runs = build_runs(&draw.draws, &gpu.item_slot, &draw.killed);
        gpu.killed_applied = draw.killed_rev;
    }

    // The interior-fog sync: the client's per-group `[0xca7f00]` picks a WMO group's and its
    // props' fog triple per frame; rewritten only when the verdict moves, runs untouched.
    let sync_fog = |gpu: &mut GxCellGpu, draw: &GxCellDraw, sel: &GxSel| {
        if gpu.fog_applied == sel.fog {
            return;
        }
        for (rec, item) in gpu.records.iter_mut().zip(&draw.draws) {
            let on = item
                .group
                .is_some_and(|g| sel.fog.get(usize::from(g)).copied().unwrap_or(false));
            rec[3] = (rec[3] & !RECORD_FOG_BIT) | (u32::from(on) * RECORD_FOG_BIT);
        }
        render_queue.write_buffer(&gpu.record_table, 0, bytemuck::cast_slice(&gpu.records));
        gpu.fog_applied.clone_from(&sel.fog);
    };
    for (entity, sel) in &gx.visible_wmos {
        if let (Some(gpu), Some(draw)) = (cache.wmos.get_mut(entity), gx.wmos.get(entity)) {
            sync_fog(gpu, draw, sel);
        }
    }
    for vis in &gx.visible {
        let GxDoodadVis::Prop(entity, sel) = vis else {
            continue; // cell items are never on the interior lane
        };
        if let (Some(gpu), Some(draw)) = (cache.props.get_mut(entity), gx.props.get(entity)) {
            sync_fog(gpu, draw, sel);
        }
    }
}

/// Assemble one region's GPU state against the shared pool; `None`, and undrawn this frame, while
/// any member texture is not resident (slots already assigned stay assigned).
fn assemble_region(
    draw: &GxCellDraw,
    // MONKEY (room gate): this region's WMO placement instance (entity index), or 0 for a terrain
    // cell — half of the surface room key the interior lane gates on.
    room_instance: u32,
    pool: &mut GxTexturePool,
    pipes: &GxPipelines,
    pipeline_cache: &PipelineCache,
    render_device: &RenderDevice,
    render_queue: &RenderQueue,
    images: &mut RenderAssets<GpuImage>,
) -> Option<GxCellGpu> {
    // Resolve every item to a pool (class, layer) — deduped globally by texture id (many
    // items share one texture: Stormwind's region carries 3,042 items over a few hundred
    // distinct BLPs, and neighbouring cells repeat most of them; per-item layers blew the
    // D2-array limit the moment a city root baked, and per-CELL arrays paid the driver churn
    // 1431 measured). Untextured items ride the white class (never sampled — TEXTURED clear).
    // MONKEY (room gate): whether this region can carry a room key at all (see the cell uniform
    // below for the 2^24 bound and why both halves of the key must fail open together).
    let gated = room_instance > 0 && room_instance < (1 << 24);
    let mut white: Option<u16> = None;
    let mut item_class_layer: Vec<(u16, u16)> = Vec::with_capacity(draw.draws.len());
    for item in &draw.draws {
        item_class_layer.push(match item.texture {
            Some(tex) => pool.assign(tex, images.get_mut(tex)?, render_device),
            None => {
                let w = *white.get_or_insert_with(|| pool.white(render_device, render_queue));
                (w, 0)
            }
        });
    }
    // GFX (normal maps): each item's normal-map (class, layer), `None` without one. Unlike the
    // albedo, a map whose upload has not landed does not hold the region back: it draws flat and
    // re-assembles later (`normals_missing`), so a map that never loads cannot blank a building.
    let mut normals_missing = false;
    let mut item_normal: Vec<Option<(u16, u16)>> = Vec::with_capacity(draw.draws.len());
    for item in &draw.draws {
        item_normal.push(match item.normal.filter(|_| item.texture.is_some()) {
            Some(n) => match images.get_mut(n) {
                Some(g) => Some(pool.assign(n, g, render_device)),
                None => {
                    normals_missing = true;
                    None
                }
            },
            None => None,
        });
    }
    let flat_class = *white.get_or_insert_with(|| pool.white(render_device, render_queue));
    // The per-item record table, indexed by the word's low bits: [layer, batch-order nudge, SIDN,
    // flags]. Flags: bit 0 the kill bit, re-synced by revision (hence COPY_DST); bits 1..=13 the
    // probe slot, 13 bits being `MAX_PROP_PROBES` exactly.
    let records: Vec<[u32; 4]> = draw
        .draws
        .iter()
        .enumerate()
        .map(|(i, item)| {
            [
                u32::from(item_class_layer[i].1)
                    | item_normal[i].map_or(0, |(_, l)| (u32::from(l) + 1) << RECORD_NORMAL_SHIFT),
                u32::from(item.order),
                u32::from(item.sidn[0])
                    | (u32::from(item.sidn[1]) << 8)
                    | (u32::from(item.sidn[2]) << 16),
                kill_bit(&draw.killed, i)
                    | (u32::from(item.slot) << 1)
                    | if gated { room_key(item, &draw.sets) } else { 0 }
                    // MONKEY (ext-class night law): unconditional on `gated` — the night law is a
                    // property of the GROUP's authored class and box, not of whether this region
                    // could carry a room key. An ungated region's ext-class group still must not
                    // read as night sky; its `interior_room_light` simply falls open, exactly as an
                    // ungated interior group's already does.
                    | if item.ext_night { RECORD_EXT_NIGHT_BIT } else { 0 }
                    // MONKEY (enclosed day floor): unconditional on `gated` for the same reason —
                    // "is this group a room in a building" is a fact about the authored group
                    // table, not about whether this region could carry a room key.
                    | if item.enclosed { RECORD_ENCLOSED_BIT } else { 0 },
            ]
        })
        .collect();
    let record_table = render_device.create_buffer_with_data(&BufferInitDescriptor {
        label: Some("static_gx_records"),
        contents: bytemuck::cast_slice(&records),
        usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
    });
    // MONKEY (room gate): the uniform's fourth lane was a hard 0.0 pad and now carries this
    // REGION's building identity — the WMO placement instance's entity index — so the declared
    // 16-byte size (and every bind-group layout built against it) does not move. Per REGION rather
    // than per item, because a region is exactly one placement; that is what keeps the per-item key
    // down to the group alone.
    //
    // As a NUMBER, not as bits: an entity index is a small integer and `f32::from_bits(12345)` is a
    // DENORMAL, which a driver flushing denormals to zero would collapse to 0 — every building
    // sharing identity 0, and every gate then a coin toss. An f32 holds every integer below 2^24
    // exactly, which no live entity index approaches, so `as f32` / `u32()` is lossless. At or above
    // that bound (and for a terrain cell, index 0) the region is packed UNGATED on BOTH lanes —
    // identity AND per-item key — because half a key would fail CLOSED and black the building out.
    let room_instance = if gated { room_instance } else { 0 };
    let cell_uniform = render_device.create_buffer_with_data(&BufferInitDescriptor {
        label: Some("static_gx_cell"),
        contents: bytemuck::cast_slice(&[
            draw.origin.x,
            draw.origin.y,
            draw.origin.z,
            room_instance as f32,
        ]),
        usage: BufferUsages::UNIFORM,
    });
    // One bind group per distinct pool class the region touches.
    let cell_layout = pipeline_cache.get_bind_group_layout(&pipes.cell_layout);
    let mut bind_groups: Vec<((u16, u16), BindGroup)> = Vec::new();
    let mut item_slot: Vec<u16> = Vec::with_capacity(draw.draws.len());
    for (i, &(class, _)) in item_class_layer.iter().enumerate() {
        let key = (class, item_normal[i].map_or(flat_class, |(c, _)| c));
        let slot = match bind_groups.iter().position(|(k, _)| *k == key) {
            Some(s) => s,
            None => {
                let bg = render_device.create_bind_group(
                    "static_gx_cell",
                    &cell_layout,
                    &BindGroupEntries::sequential((
                        cell_uniform.as_entire_binding(),
                        record_table.as_entire_binding(),
                        pool.view(key.0),
                        &pipes.sampler,
                        &pipes.sampler_clamp,
                        pool.view(key.1),
                    )),
                );
                bind_groups.push((key, bg));
                bind_groups.len() - 1
            }
        };
        item_slot.push(u16::try_from(slot).expect("gx region under u16 slots"));
    }
    let runs = build_runs(&draw.draws, &item_slot, &draw.killed);
    let mut layers = item_class_layer;
    layers.extend(item_normal.iter().flatten().copied());
    layers.sort_unstable();
    layers.dedup();
    Some(GxCellGpu {
        mesh: draw.mesh.id(),
        bind_groups,
        record_table,
        cell_uniform,
        item_slot,
        layers,
        runs,
        records,
        killed_applied: draw.killed_rev,
        // Empty, so the first fog sync always writes.
        fog_applied: Vec::new(),
        normals_missing,
        normal_retries: 0,
    })
}

/// GFX (normal maps): take out the regions still missing a normal map and under their retry
/// budget, so this frame re-assembles them; `out` keeps each one's next retry count.
fn evict_for_normals<K: Copy + Eq + std::hash::Hash>(
    map: &mut HashMap<K, GxCellGpu>,
    out: &mut Vec<(K, u8)>,
) {
    map.retain(|k, gpu| {
        if gpu.normals_missing && gpu.normal_retries < NORMAL_RETRIES {
            out.push((*k, gpu.normal_retries + 1));
            false
        } else {
            true
        }
    });
}

/// GFX (normal maps): carry the retry counts onto the re-assembled regions.
fn restore_retries<K: Copy + Eq + std::hash::Hash>(
    map: &mut HashMap<K, GxCellGpu>,
    retries: Vec<(K, u8)>,
) {
    for (k, n) in retries {
        if let Some(gpu) = map.get_mut(&k) {
            gpu.normal_retries = n;
        }
    }
}

/// Coalesce adjacent live items sharing (slot, bucket, group) into draw runs; a killed item is
/// skipped, so a fully gone cell submits nothing.
fn build_runs(draws: &[GxItemDraw], item_slot: &[u16], killed: &[u64]) -> Vec<GxRun> {
    let mut runs: Vec<GxRun> = Vec::new();
    for (i, item) in draws.iter().enumerate() {
        if kill_bit(killed, i) != 0 {
            continue;
        }
        let slot = usize::from(item_slot[i]);
        match runs.last_mut() {
            Some(r)
                if r.slot == slot
                    && r.cutout == item.cutout
                    && r.two_sided == item.two_sided
                    && r.group == item.group
                    && r.index_range.end == item.index_range.start =>
            {
                r.index_range.end = item.index_range.end;
            }
            _ => runs.push(GxRun {
                slot,
                cutout: item.cutout,
                two_sided: item.two_sided,
                index_range: item.index_range.clone(),
                group: item.group,
            }),
        }
    }
    runs
}

/// Record-table column 3: item `i`'s exile kill bit from the published bitmap.
fn kill_bit(killed: &[u64], i: usize) -> u32 {
    u32::from(
        killed
            .get(i / 64)
            .is_some_and(|w| w & (1u64 << (i % 64)) != 0),
    )
}

/// The retained pass's extra bind group (group 2): the shared light buffer — the SAME
/// `wow_shared_light` storage every material binds (1429: identical lighting by construction) —
/// Group 0 is Bevy's standard mesh-view bind group, which supplies the view matrices,
/// directional-light records, and shadow textures.
#[derive(Resource)]
struct GxLightBind(BindGroup);

/// MONKEY (room gate): the persistent room-claim storage buffer (group 2, binding 1). Written whole
/// every frame from the extracted [`crate::lighting::RoomClaimTable`] — 32 KB since MONKEY (soft
/// portal claims) widened the record from 8 to 32 words (the per-claim fade), one `write_buffer`,
/// and the table is rebuilt from scratch by the packer anyway, so there is nothing cheaper to
/// diff against. Persistent so the per-region bind groups that reference it never need rebuilding.
#[derive(Resource)]
struct GxRoomClaims(Buffer);

fn prepare_room_claims(
    queue: Res<RenderQueue>,
    buffer: Option<Res<GxRoomClaims>>,
    claims: Option<Res<crate::lighting::RoomClaimTable>>,
    // MONKEY (torch lane perf): the words last actually uploaded, keyed by the buffer they went to.
    mut last: Local<Option<(BufferId, Vec<u32>)>>,
) {
    let (Some(buffer), Some(claims)) = (buffer, claims) else {
        return;
    };
    // MONKEY (torch lane perf): skip the write when the table is bit-identical to what is already
    // in the buffer. The packer does rebuild it from scratch every frame, but the RESULT is
    // unchanged for as long as the player stands in one room with the same fixtures claiming it —
    // which is most of the time indoors. A 32 KB `memcmp` costs a fraction of the 32 KB staging
    // copy it saves, and the comparison is against what we WROTE, so it cannot disagree with the
    // buffer's real contents.
    let id = buffer.0.id();
    if last
        .as_ref()
        .is_some_and(|(b, w)| *b == id && w[..] == claims.0[..])
    {
        return;
    }
    queue.write_buffer(&buffer.0, 0, bytemuck::cast_slice(&claims.0[..]));
    // Reuse the cache's allocation where there is one — this runs on a frame where the claims
    // genuinely changed, and a fresh 32 KB `Vec` per such frame would be churn for nothing.
    if let Some((b, w)) = last.as_mut() {
        if *b == id {
            w.copy_from_slice(&claims.0[..]);
            return;
        }
    }
    *last = Some((id, claims.0.to_vec()));
}

fn prepare_view_bind(
    mut commands: Commands,
    pipes: Res<GxPipelines>,
    pipeline_cache: Res<PipelineCache>,
    render_device: Res<RenderDevice>,
    light: Option<Res<crate::lighting::SharedLightBuffer>>,
    claims: Option<Res<GxRoomClaims>>,
) {
    let (Some(light), Some(claims)) = (light, claims) else {
        return;
    };
    let layout = pipeline_cache.get_bind_group_layout(&pipes.light_layout);
    commands.insert_resource(GxLightBind(render_device.create_bind_group(
        "static_gx_light",
        &layout,
        &BindGroupEntries::sequential((light.0.as_entire_binding(), claims.0.as_entire_binding())),
    )));
}

/// The retained pass's group-3 bind group (MONKEY, torch shadows Phase 1): the interior torch depth
/// array (Phase 3A: the shared [`super::torch_depth::TorchDepthImage`]'s `GpuImage` D2Array view —
/// the same texture the entity receiver binds through its material) + static_gx's own comparison
/// sampler (from [`super::torch_depth::TorchDepthTargets`]) and the `TorchTable` uniform packed from
/// the extracted [`super::torch_depth::TorchShadowViews`] by the shared
/// [`super::torch_depth::TorchTableUniform::pack`]. ALWAYS built (with `count = 0` and a zero table
/// when the lane is off or absent) so the pipeline's group 3 is never left unbound — except while the
/// shared image is not yet resident, when static_gx skips the frame (the node early-outs on a
/// missing `GxTorchBind`).
/// MONKEY (torch lane perf): the bind group is CACHED with the exact table bytes and the depth
/// texture it was built over. Both used to be rebuilt from scratch every frame — a fresh 6416-byte
/// uniform buffer plus a fresh `BindGroup` object, for contents that are identical on every frame
/// the player stands still. Nothing else about the group can change while those two match: the
/// sampler and the layout are `RenderStartup` singletons, and the texture id covers the one case
/// where the shared image is ever re-prepared.
#[derive(Resource)]
struct GxTorchBind {
    group: BindGroup,
    table: super::torch_depth::TorchTableUniform,
    texture: TextureId,
}

fn prepare_torch_bind(
    mut commands: Commands,
    pipes: Res<GxPipelines>,
    pipeline_cache: Res<PipelineCache>,
    render_device: Res<RenderDevice>,
    targets: Option<Res<super::torch_depth::TorchDepthTargets>>,
    views: Option<Res<super::torch_depth::TorchShadowViews>>,
    image: Option<Res<super::torch_depth::TorchDepthImage>>,
    images: Res<RenderAssets<GpuImage>>,
    cached: Option<ResMut<GxTorchBind>>,
) {
    // The sampler/pipeline are created in RenderStartup; the shared image is prepared by the
    // render-asset pass (before this set). Without either, group 3 has nothing to bind this frame.
    let Some(targets) = targets else {
        return;
    };
    let Some(gpu_image) = image.as_ref().and_then(|h| images.get(&h.0)) else {
        return;
    };
    let table = super::torch_depth::TorchTableUniform::pack(views.as_deref());
    let texture = gpu_image.texture.id();
    // The compare is on the BYTES, not on the source resource's change tick: `TorchShadowViews` is
    // republished every frame by the app lane whether or not anything in it moved, so a change
    // detector here would never fire negative.
    if let Some(mut cached) = cached {
        if cached.texture == texture
            && bytemuck::bytes_of(&cached.table) == bytemuck::bytes_of(&table)
        {
            return;
        }
        // Rebuild in place — one `Res` write instead of a deferred `insert_resource` per frame.
        *cached = GxTorchBind {
            group: build_torch_bind(
                &pipes,
                &pipeline_cache,
                &render_device,
                gpu_image,
                targets.sampler(),
                &table,
            ),
            table,
            texture,
        };
        return;
    }
    commands.insert_resource(GxTorchBind {
        group: build_torch_bind(
            &pipes,
            &pipeline_cache,
            &render_device,
            gpu_image,
            targets.sampler(),
            &table,
        ),
        table,
        texture,
    });
}

/// The group-3 bind group itself (see [`GxTorchBind`]) — the uniform buffer is created here because
/// its contents ARE the cache key, so a new buffer is only ever made on a frame the table moved.
fn build_torch_bind(
    pipes: &GxPipelines,
    pipeline_cache: &PipelineCache,
    render_device: &RenderDevice,
    gpu_image: &GpuImage,
    sampler: &Sampler,
    table: &super::torch_depth::TorchTableUniform,
) -> BindGroup {
    let buffer = render_device.create_buffer_with_data(&BufferInitDescriptor {
        label: Some("static_gx_torch_table"),
        contents: bytemuck::bytes_of(table),
        usage: BufferUsages::UNIFORM,
    });
    let layout = pipeline_cache.get_bind_group_layout(&pipes.torch_layout);
    render_device.create_bind_group(
        "static_gx_torch",
        &layout,
        &BindGroupEntries::sequential((
            // MONKEY (live bank rank): the image's default D2Array view spans all 144 layers:
            // 96 STATIC faces addressed by matrices plus 48 LIVE copies addressed by the
            // ascending set-bit rank in `count.z`. (wgpu's default view for a
            // multi-layer 2D texture; `torch_depth.rs` spells out the guarantee).
            &gpu_image.texture_view,
            sampler,
            buffer.as_entire_binding(),
        )),
    )
}

#[derive(Debug, Hash, PartialEq, Eq, Clone, RenderLabel)]
struct StaticGxLabel;

/// The frame's draw list: WMO regions first, then the doodad phase — the real client's own drain
/// order (1429), and the buildings are the frame's best early-z occluders for the doodads behind
/// them. Shared by the colour pass and the depth prepass so both draw the same set.
fn resolve_static_gx<'w>(
    gx: &'w GxWorld,
    cache: &'w GxGpuCache,
) -> Vec<(&'w GxCellGpu, &'w GxCellDraw, Option<&'w GxSel>)> {
    let mut resolved: Vec<(&GxCellGpu, &GxCellDraw, Option<&GxSel>)> = Vec::new();
    for (entity, sel) in &gx.visible_wmos {
        if let (Some(gpu), Some(draw)) = (cache.wmos.get(entity), gx.wmos.get(entity)) {
            resolved.push((gpu, draw, Some(sel)));
        }
    }
    for vis in &gx.visible {
        match vis {
            GxDoodadVis::Cell(cell) => {
                if let (Some(gpu), Some(draw)) = (cache.cells.get(cell), gx.cells.get(cell)) {
                    resolved.push((gpu, draw, None));
                }
            }
            GxDoodadVis::Prop(entity, sel) => {
                if let (Some(gpu), Some(draw)) = (cache.props.get(entity), gx.props.get(entity)) {
                    resolved.push((gpu, draw, Some(sel)));
                }
            }
        }
    }
    resolved
}

/// Issue the retained draws into an already-open pass.
///
/// Shared by the colour pass and the depth prepass so the two cannot drift: same resolution, same
/// order, same runs, same vertex stage — only the pipeline map differs. The prepass must write the
/// depth the colour pass then tests `GreaterEqual` against, and the surest way to guarantee that is
/// for there to be one description of what gets drawn.
fn record_static_gx<'w>(
    pass: &mut TrackedRenderPass<'w>,
    resolved: &[(&'w GxCellGpu, &'w GxCellDraw, Option<&'w GxSel>)],
    meshes: &'w RenderAssets<RenderMesh>,
    allocator: &'w MeshAllocator,
    light_bind: &'w GxLightBind,
    torch_bind: &'w GxTorchBind,
    ready: &HashMap<(bool, bool), &'w RenderPipeline>,
) {
    for (gpu, draw, sel) in resolved {
        let Some(mesh) = meshes.get(draw.mesh.id()) else {
            continue;
        };
        let (Some(vslice), Some(islice)) = (
            allocator.mesh_vertex_slice(&draw.mesh.id()),
            allocator.mesh_index_slice(&draw.mesh.id()),
        ) else {
            continue;
        };
        let index_format = match &mesh.buffer_info {
            bevy::render::mesh::RenderMeshBufferInfo::Indexed { index_format, .. } => *index_format,
            bevy::render::mesh::RenderMeshBufferInfo::NonIndexed => continue,
        };
        pass.set_vertex_buffer(0, vslice.buffer.slice(..));
        pass.set_index_buffer(islice.buffer.slice(..), index_format);
        for run in &gpu.runs {
            // The PVS range selection (1429's collapse): a WMO run draws iff its group's
            // admission bit is set this frame; a cell run always draws.
            if let (Some(sel), Some(group)) = (sel, run.group) {
                if !sel.drawn.get(usize::from(group)).copied().unwrap_or(false) {
                    continue;
                }
            }
            pass.set_render_pipeline(ready[&(run.cutout, run.two_sided)]);
            pass.set_bind_group(1, &gpu.bind_groups[run.slot].1, &[]);
            pass.set_bind_group(2, &light_bind.0, &[]);
            pass.set_bind_group(3, &torch_bind.group, &[]);
            pass.draw_indexed(
                (islice.range.start + run.index_range.start)
                    ..(islice.range.start + run.index_range.end),
                i32::try_from(vslice.range.start).unwrap_or(0),
                0..1,
            );
        }
    }
}

/// Whether the static world's depth prepass runs: the `gxPrepass` CVar ([`set_gx_prepass`]),
/// seeded from `$WOW_GX_PREPASS=0` (off) at startup, on otherwise.
///
/// PERF (depth prepass): the pass no longer waits for a Bevy prepass on the camera (none attaches
/// one). Run on its own, it lays down the static world's depth first, so the colour pass's
/// expensive fragment (normal maps, parallax, the interior light loop) runs only on the surface
/// that is nearest at each pixel instead of on every hall behind it. The picture is the same: the
/// colour pass draws the same items in the same order against `GreaterEqual`, and the depth it
/// meets is the depth it would have written itself (one vertex stage, [`record_static_gx`]).
static GX_PREPASS: std::sync::OnceLock<std::sync::atomic::AtomicBool> = std::sync::OnceLock::new();

fn gx_prepass_flag() -> &'static std::sync::atomic::AtomicBool {
    GX_PREPASS.get_or_init(|| {
        std::sync::atomic::AtomicBool::new(std::env::var("WOW_GX_PREPASS").as_deref() != Ok("0"))
    })
}

fn gx_prepass_on() -> bool {
    gx_prepass_flag().load(std::sync::atomic::Ordering::Relaxed)
}

/// Turn the static world's depth prepass on or off from the next frame (the `gxPrepass` CVar).
pub fn set_gx_prepass(on: bool) {
    gx_prepass_flag().store(on, std::sync::atomic::Ordering::Relaxed);
}

/// The static world's **depth prepass** — the same geometry as [`StaticGxNode`], depth only.
///
/// This lane draws from retained buffers in a custom node rather than through bevy_pbr (decision
/// 1429), which means it was in no depth prepass at all: opting a *material* into the prepass, as
/// `WowModelExt` now does, reaches the entity path and not this one. Everything that reads the
/// opaque scene's depth was therefore missing the static world — the trees and buildings — and the
/// one that noticed was the stylised water's screen-space reflection march, which could not reflect
/// a tree because no tree was in the depth it traces.
///
/// It writes into the same `ViewDepthTexture` Bevy's own prepass writes and the main pass then
/// tests against, so the ordering is the whole contract: after the prepass, before the main pass.
/// The depth it writes is the depth [`StaticGxNode`] would write, because both go through
/// [`record_static_gx`] over the same vertex stage — the colour pass's `GreaterEqual` then sees
/// equality rather than a disagreement.
#[derive(Debug, Hash, PartialEq, Eq, Clone, RenderLabel)]
struct StaticGxPrepassLabel;

#[derive(Default)]
struct StaticGxPrepassNode;

impl ViewNode for StaticGxPrepassNode {
    type ViewQuery = (
        &'static ViewDepthTexture,
        &'static ViewUniformOffset,
        &'static ViewLightsUniformOffset,
        &'static ViewFogUniformOffset,
        &'static ViewLightProbesUniformOffset,
        &'static ViewScreenSpaceReflectionsUniformOffset,
        &'static ViewEnvironmentMapUniformOffset,
        Option<&'static OrderIndependentTransparencySettingsOffset>,
        &'static MeshViewBindGroup,
        &'static StaticGxView,
        &'static Msaa,
        &'static ViewTarget,
    );

    fn run<'w>(
        &self,
        _graph: &mut RenderGraphContext,
        render_context: &mut RenderContext<'w>,
        (
            depth,
            view_offset,
            view_lights,
            view_fog,
            view_light_probes,
            view_ssr,
            view_environment_map,
            maybe_oit,
            view_bind,
            _marker,
            msaa,
            target,
        ): QueryItem<'w, '_, Self::ViewQuery>,
        world: &'w World,
    ) -> Result<(), NodeRunError> {
        if !gx_prepass_on() {
            return Ok(());
        }
        let gx = world.resource::<GxWorld>();
        if gx.visible.is_empty() && gx.visible_wmos.is_empty() {
            return Ok(());
        }
        let cache = world.resource::<GxGpuCache>();
        let pipes = world.resource::<GxPipelines>();
        let pipeline_cache = world.resource::<PipelineCache>();
        let (Some(light_bind), Some(torch_bind)) = (
            world.get_resource::<GxLightBind>(),
            world.get_resource::<GxTorchBind>(),
        ) else {
            return Ok(());
        };
        let meshes = world.resource::<RenderAssets<RenderMesh>>();
        let allocator = world.resource::<MeshAllocator>();
        let resolved = resolve_static_gx(gx, cache);
        if resolved.is_empty() {
            return Ok(());
        }
        let Some(set) = view_set(&pipes.sets, msaa, target.main_texture_format()) else {
            return Ok(());
        };
        // All-or-none, exactly as the colour pass requires it: a half-compiled set would write a
        // partial silhouette into the depth every other consumer trusts.
        let mut ready: HashMap<(bool, bool), &RenderPipeline> = HashMap::default();
        for (k, id) in &set.depth {
            match pipeline_cache.get_render_pipeline(*id) {
                Some(p) => {
                    ready.insert(*k, p);
                }
                None => return Ok(()),
            }
        }
        // `render/static_gx_prepass/elapsed_gpu`: the perf journal's `gpu_other`, beside Bevy's
        // `early_prepass`.
        let diagnostics = render_context.diagnostic_recorder();
        // The first user of the view depth this frame, so this clears it (`get_attachment` clears
        // on first use, loads after); the colour pass and Bevy's passes then load what it wrote.
        let mut pass = render_context.begin_tracked_render_pass(RenderPassDescriptor {
            label: Some("static_gx_prepass"),
            color_attachments: &[],
            depth_stencil_attachment: Some(depth.get_attachment(StoreOp::Store)),
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        let span = diagnostics.pass_span(&mut pass, "static_gx_prepass");
        let mut view_offsets = vec![
            view_offset.offset,
            view_lights.offset,
            view_fog.offset,
            **view_light_probes,
            **view_ssr,
            **view_environment_map,
        ];
        if let Some(oit) = maybe_oit {
            view_offsets.push(oit.offset);
        }
        pass.set_bind_group(0, &view_bind.main, &view_offsets);
        record_static_gx(
            &mut pass, &resolved, meshes, allocator, light_bind, torch_bind, &ready,
        );
        span.end(&mut pass);
        Ok(())
    }
}

#[derive(Default)]
struct StaticGxNode;

impl ViewNode for StaticGxNode {
    type ViewQuery = (
        &'static ViewTarget,
        &'static ViewDepthTexture,
        &'static ViewUniformOffset,
        &'static ViewLightsUniformOffset,
        &'static ViewFogUniformOffset,
        &'static ViewLightProbesUniformOffset,
        &'static ViewScreenSpaceReflectionsUniformOffset,
        &'static ViewEnvironmentMapUniformOffset,
        Option<&'static OrderIndependentTransparencySettingsOffset>,
        &'static MeshViewBindGroup,
        // The world camera only — a booth bake must never receive world cells (see the marker).
        &'static StaticGxView,
        &'static Msaa,
    );

    fn run<'w>(
        &self,
        _graph: &mut RenderGraphContext,
        render_context: &mut RenderContext<'w>,
        (
            target,
            depth,
            view_offset,
            view_lights,
            view_fog,
            view_light_probes,
            view_ssr,
            view_environment_map,
            maybe_oit,
            view_bind,
            _marker,
            msaa,
        ): QueryItem<'w, '_, Self::ViewQuery>,
        world: &'w World,
    ) -> Result<(), NodeRunError> {
        let _t = super::gx_perf_guard(4);
        let gx = world.resource::<GxWorld>();
        if gx.visible.is_empty() && gx.visible_wmos.is_empty() {
            return Ok(());
        }
        let cache = world.resource::<GxGpuCache>();
        let pipes = world.resource::<GxPipelines>();
        let pipeline_cache = world.resource::<PipelineCache>();
        let Some(light_bind) = world.get_resource::<GxLightBind>() else {
            return Ok(());
        };
        // MONKEY (torch shadows Phase 1): group 3 is part of every static_gx pipeline now, so it
        // must be bound before any draw. `prepare_torch_bind` always builds it (count 0 when the
        // lane is off); a missing one means the depth targets weren't ready — skip the frame.
        let Some(torch_bind) = world.get_resource::<GxTorchBind>() else {
            return Ok(());
        };
        let meshes = world.resource::<RenderAssets<RenderMesh>>();
        let allocator = world.resource::<MeshAllocator>();
        // WMO regions first, then the doodad phase near-first, the 1.12 client's WMO-then-doodad
        // drain order. Cells draw whole; a region draws only its admitted runs.
        let resolved = resolve_static_gx(gx, cache);
        if resolved.is_empty() {
            return Ok(());
        }
        // The set of this view's own key: the world camera may multisample, its mirrors never do.
        let Some(set) = view_set(&pipes.sets, msaa, target.main_texture_format()) else {
            return Ok(());
        };
        // All four pipelines or none: a region drawing only its opaque half would flash its
        // cutout content off for a frame.
        let mut ready: HashMap<(bool, bool), &RenderPipeline> = HashMap::default();
        for (k, id) in &set.colour {
            match pipeline_cache.get_render_pipeline(*id) {
                Some(p) => {
                    ready.insert(*k, p);
                }
                None => return Ok(()),
            }
        }
        let depth_attachment = depth.get_attachment(StoreOp::Store);
        let color_attachment = target.get_color_attachment();
        // `render/static_gx/elapsed_gpu` on Vulkan and DX12: the perf journal's `gpu_static`.
        let diagnostics = render_context.diagnostic_recorder();
        let mut pass = render_context.begin_tracked_render_pass(RenderPassDescriptor {
            label: Some("static_gx"),
            color_attachments: &[Some(color_attachment)],
            depth_stencil_attachment: Some(depth_attachment),
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        let span = diagnostics.pass_span(&mut pass, "static_gx");
        let mut view_offsets = vec![
            view_offset.offset,
            view_lights.offset,
            view_fog.offset,
            **view_light_probes,
            **view_ssr,
            **view_environment_map,
        ];
        if let Some(oit) = maybe_oit {
            view_offsets.push(oit.offset);
        }
        pass.set_bind_group(0, &view_bind.main, &view_offsets);
        for (gpu, draw, sel) in &resolved {
            let Some(mesh) = meshes.get(draw.mesh.id()) else {
                continue;
            };
            let (Some(vslice), Some(islice)) = (
                allocator.mesh_vertex_slice(&draw.mesh.id()),
                allocator.mesh_index_slice(&draw.mesh.id()),
            ) else {
                continue;
            };
            let index_format = match &mesh.buffer_info {
                bevy::render::mesh::RenderMeshBufferInfo::Indexed { index_format, .. } => {
                    *index_format
                }
                bevy::render::mesh::RenderMeshBufferInfo::NonIndexed => continue,
            };
            pass.set_vertex_buffer(0, vslice.buffer.slice(..));
            pass.set_index_buffer(islice.buffer.slice(..), index_format);
            for run in &gpu.runs {
                // A region's run draws only if its selection key is admitted; a cell run always.
                if let (Some(sel), Some(group)) = (sel, run.group) {
                    if !sel.drawn.get(usize::from(group)).copied().unwrap_or(false) {
                        continue;
                    }
                }
                pass.set_render_pipeline(ready[&(run.cutout, run.two_sided)]);
                pass.set_bind_group(1, &gpu.bind_groups[run.slot].1, &[]);
                pass.set_bind_group(2, &light_bind.0, &[]);
                pass.set_bind_group(3, &torch_bind.group, &[]);
                pass.draw_indexed(
                    (islice.range.start + run.index_range.start)
                        ..(islice.range.start + run.index_range.end),
                    i32::try_from(vslice.range.start).unwrap_or(0),
                    0..1,
                );
            }
        }
        span.end(&mut pass);
        Ok(())
    }
}

/// Wire the render half (called by the plugin only when armed).
pub(super) fn build(app: &mut App) {
    // The shader registers in `crate::shaders`: `embedded_asset!` prefixes by the calling file.
    // `publish_gx_world` mirrors `StaticGx`'s published half into this resource for extraction.
    app.add_plugins((
        ExtractResourcePlugin::<GxWorld>::default(),
        ExtractComponentPlugin::<StaticGxView>::default(),
    ));
    app.init_resource::<GxWorld>();
    app.add_systems(Update, mark_world_camera);
    // MONKEY (torch shadows Phase 1): the depth-map targets + node (its own RenderStartup + graph
    // wiring). Built before we borrow the render app below — the two borrows are sequential.
    super::torch_depth::build(app);
    let Some(render_app) = app.get_sub_app_mut(bevy::render::RenderApp) else {
        return;
    };
    render_app
        .init_resource::<GxGpuCache>()
        .init_resource::<GxTexturePool>()
        .init_resource::<GxPoolWaiting>()
        .add_systems(bevy::render::RenderStartup, init_pipelines)
        .add_systems(ExtractSchedule, extract_pool_announce)
        .configure_sets(
            Render,
            GxPoolAdopt
                .in_set(RenderSystems::PrepareAssets)
                .after(bevy::render::render_asset::prepare_assets::<GpuImage>)
                .before(
                    bevy::render::erased_render_asset::prepare_erased_assets::<
                        MeshMaterial3d<benilla_assets::materials::WowModelMaterial>,
                    >,
                ),
        )
        .add_systems(
            Render,
            (
                adopt_pool_textures.in_set(GxPoolAdopt),
                prepare_static_gx.in_set(RenderSystems::PrepareResources),
                // MONKEY (room gate): before the bind groups, beside the shared light's upload.
                prepare_room_claims.in_set(RenderSystems::PrepareResources),
                prepare_view_bind.in_set(RenderSystems::PrepareBindGroups),
                prepare_torch_bind.in_set(RenderSystems::PrepareBindGroups),
            ),
        )
        .add_render_graph_node::<ViewNodeRunner<StaticGxPrepassNode>>(Core3d, StaticGxPrepassLabel)
        .add_render_graph_node::<ViewNodeRunner<StaticGxNode>>(Core3d, StaticGxLabel)
        // Before bevy's opaque pass, as early-z occluders for terrain. This pass takes the depth
        // and colour clear (attachments clear on first use); with nothing visible it returns
        // untouched and the opaque pass clears.
        .add_render_graph_edges(
            Core3d,
            (Node3d::StartMainPass, StaticGxLabel, Node3d::MainOpaquePass),
        )
        .add_render_graph_edges(
            Core3d,
            // **Before** Bevy's prepass, not after, and the reason is a copy. That node writes
            // depth into the view's depth texture and then, as its last act, copies it into the
            // separate texture `prepass_depth` samples. Anything drawn after it lands in the view
            // depth — correctly, for the main pass — and is invisible to every shader reading the
            // prepass, which is the entire point of this node. Running first puts the static world
            // in before the copy is taken; the depth attachment clears on its first use of the
            // frame and loads thereafter, so Bevy's prepass adds to this rather than wiping it.
            (StaticGxPrepassLabel, Node3d::EarlyPrepass),
        );
}

/// Copy the collector's published half into the extractable resource.
pub(super) fn publish_gx_world(gx: Res<super::StaticGx>, mut out: ResMut<GxWorld>) {
    let _t = super::gx_perf_guard(2);
    // Write only what changed: a write through `ResMut` marks the resource changed, which costs a
    // full clone at extract. The maps hold `Arc`s, so identity is pointer identity.
    fn same_arcs<K: std::hash::Hash + Eq>(
        a: &HashMap<K, std::sync::Arc<GxCellDraw>>,
        b: &HashMap<K, std::sync::Arc<GxCellDraw>>,
    ) -> bool {
        a.len() == b.len()
            && a.iter()
                .all(|(k, v)| b.get(k).is_some_and(|w| std::sync::Arc::ptr_eq(v, w)))
    }
    let w = &gx.world;
    if !same_arcs(&out.cells, &w.cells) {
        out.cells.clone_from(&w.cells);
    }
    if out.visible != w.visible {
        out.visible.clone_from(&w.visible);
    }
    if !same_arcs(&out.wmos, &w.wmos) {
        out.wmos.clone_from(&w.wmos);
    }
    if !same_arcs(&out.props, &w.props) {
        out.props.clone_from(&w.props);
    }
    if out.visible_wmos != w.visible_wmos {
        out.visible_wmos.clone_from(&w.visible_wmos);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(index_range: Range<u32>, cutout: bool) -> GxItemDraw {
        GxItemDraw {
            index_range,
            texture: None,
            normal: None,
            cutout,
            two_sided: false,
            vertex_range: 0..0,
            group: None,
            order: 0,
            sidn: [0; 3],
            slot: 0,
            ext_night: false,
            enclosed: false,
        }
    }

    #[test]
    fn runs_fuse_live_items_and_split_at_kills() {
        let draws = vec![
            item(0..3, false),
            item(3..6, false),
            item(6..9, false),
            item(9..12, true), // bucket change
            item(12..15, true),
        ];
        let slots = vec![0, 0, 0, 0, 1]; // the last item binds another pool class
        let runs = build_runs(&draws, &slots, &[]);
        assert_eq!(runs.len(), 3, "opaque span fused; cutout split by slot");
        assert_eq!(runs[0].index_range, 0..9);
        assert_eq!(runs[1].index_range, 9..12);
        assert!(runs[1].cutout);
        assert_eq!(runs[2].slot, 1);
        // Kill the middle opaque item: the fused run splits around it.
        let runs = build_runs(&draws, &slots, &[0b010u64]);
        assert_eq!(runs.len(), 4);
        assert_eq!(runs[0].index_range, 0..3);
        assert_eq!(runs[1].index_range, 6..9);
        // Kill everything: nothing is submitted.
        assert!(build_runs(&draws, &slots, &[0b11111u64]).is_empty());
    }
}
