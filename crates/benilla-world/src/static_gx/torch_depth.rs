//! MONKEY (static torch cache): persistent six-face static maps for up to sixteen fixtures.
//! Bevy point-light clustering is disabled on the world view, so this dedicated depth lane
//! supplies both receivers. Static geometry renders only on promotion/residency/fixture changes;
//! nearest-N fixtures copy their six cached faces into a live bank and overlay moving entities.
//! With the defaults (12 resident, 4 dynamic), a steady frame records 24 copies, 24 entity draws
//! and zero static draws. At most two dirty fixtures rebuild per frame; physical slots survive
//! contribution ranking and cross-fades. See benilla_app::torch_shadow for eligibility and keys.
//!
//! **Phase 3A: the depth array is a shared `Image` ASSET**, not a render-world-owned texture. The
//! entity receiver (`wow_model.wgsl`, every unit/NPC/GameObject/interior prop) has no spare bind
//! group — a Bevy material draw sets groups 0/1/2 only — so its torch bindings ride the material's
//! own group as `Handle<Image>` + raw `Buffer` fields (`scene_shadow_atlas`/`scene_shadow_table`, `benilla_assets::scene_material!`),
//! and `AsBindGroup` resolves a `Handle<Image>` through `RenderAssets<GpuImage>`. So the image
//! ([`TorchDepthImage`]) is created ONCE at app startup in the main world (always — an absent image
//! would stall every model material's bind group and blank every model), extracted here, and BOTH
//! receivers read the same `GpuImage`: the depth node renders into per-layer views of its texture,
//! static_gx binds its D2Array view, the material binds the same view + the image's comparison
//! sampler. The table gets the same treatment ([`SharedTorchBuffer`]: one raw storage buffer,
//! rewritten in place every frame from [`TorchShadowViews`]), and every receiver binds that one
//! buffer as the scene inputs' light-shadow table (`benilla_assets::scene_inputs`, binding 93).
//!
//! Reverse-Z throughout (the whole engine is — `capture::depth_probe`): the depth pass clears to 0.0
//! (= far), keeps the nearest surface with `GreaterEqual`, and the comparison sampler is `GreaterEqual`
//! too. The per-fixture `view_proj` is a reverse-Z perspective built app-side in f64 (fixtures sit at
//! absolute Bevy world coordinates, ~9,300 out) and downcast to f32.

use std::hash::{Hash, Hasher};
use std::sync::Mutex;

use bevy::asset::RenderAssetUsages;
use bevy::core_pipeline::core_3d::graph::Core3d;
use bevy::core_pipeline::core_3d::graph::Node3d;
use bevy::ecs::query::QueryItem;
use bevy::ecs::system::SystemParam;
use bevy::image::Image;
use bevy::image::ImageCompareFunction;
use bevy::image::ImageFilterMode;
use bevy::image::ImageSampler;
use bevy::image::ImageSamplerDescriptor;
use bevy::mesh::Mesh;
use bevy::prelude::*;
use bevy::render::extract_resource::ExtractResource;
use bevy::render::extract_resource::ExtractResourcePlugin;
use bevy::render::mesh::allocator::MeshAllocator;
use bevy::render::mesh::RenderMesh;
use bevy::render::mesh::RenderMeshBufferInfo;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_graph::NodeRunError;
use bevy::render::render_graph::RenderGraphContext;
use bevy::render::render_graph::RenderLabel;
use bevy::render::render_graph::ViewNode;
use bevy::render::render_graph::ViewNodeRunner;
use bevy::render::render_resource::BindGroup;
use bevy::render::render_resource::BindingType;
use bevy::render::render_resource::Buffer;
use bevy::render::render_resource::BufferDescriptor;
use bevy::render::render_resource::BufferId;
use bevy::render::render_resource::BufferUsages;
use bevy::render::render_resource::CompareFunction;
use bevy::render::render_resource::DepthBiasState;
use bevy::render::render_resource::DepthStencilState;
use bevy::render::render_resource::Extent3d;
use bevy::render::render_resource::FilterMode;
use bevy::render::render_resource::FragmentState;
use bevy::render::render_resource::LoadOp;
use bevy::render::render_resource::MultisampleState;
use bevy::render::render_resource::Operations;
use bevy::render::render_resource::PipelineCache;
use bevy::render::render_resource::PrimitiveState;
use bevy::render::render_resource::RenderPassDepthStencilAttachment;
use bevy::render::render_resource::RenderPassDescriptor;
use bevy::render::render_resource::RenderPipelineDescriptor;
use bevy::render::render_resource::Sampler;
use bevy::render::render_resource::SamplerDescriptor;
use bevy::render::render_resource::ShaderStages;
use bevy::render::render_resource::StencilState;
use bevy::render::render_resource::StoreOp;
use bevy::render::render_resource::TextureAspect;
use bevy::render::render_resource::TextureDimension;
use bevy::render::render_resource::TextureFormat;
use bevy::render::render_resource::TextureId;
use bevy::render::render_resource::TextureSampleType;
use bevy::render::render_resource::TextureUsages;
use bevy::render::render_resource::TextureView;
use bevy::render::render_resource::TextureViewDescriptor;
use bevy::render::render_resource::TextureViewDimension;
use bevy::render::render_resource::VertexState;
use bevy::render::renderer::RenderContext;
use bevy::render::renderer::RenderDevice;
use bevy::render::renderer::RenderQueue;
use bevy::render::texture::GpuImage;
use bevy::render::Render;
use bevy::render::RenderApp;
use bevy::render::RenderStartup;
use bevy::render::RenderSystems;
use bevy::shader::Shader;
use bytemuck::Zeroable;
use wgpu::TextureDescriptor;

use super::render::StaticGxView;
use super::torch_atlas::{face_edge, Atlas, CubeAlloc, ATLAS_PAGE, FACE_MIN};
use super::torch_casters::{
    caster_layout, mesh_usable, push_mat, CasterScene, TorchDraw, TorchPipelines,
    TorchTerrainCasters,
};
// MONKEY (torch owner exclusion): the placement identity both caster lanes carry, and the
// subsystem tag that keeps a building's own batches apart from the props standing in it.
use crate::interact::WorldObject;
use crate::model_render::ModelKind;
use benilla_assets::materials::TorchBinds;
use bevy::math::Affine3A;

/// MODERN (lighting, step B2): the light-shadow ATLAS. One `Depth32` array of [`ATLAS_PAGE`]²
/// pages: [`ATLAS_STATIC_PAGES`] hold every shadowed light's six static faces (squares of 64..1024
/// texels, [`super::torch_atlas`]), the last is the LIVE page where the moving casters are overlaid
/// on copies of the nearest lights' faces. 5 × 64 MiB = 320 MiB while light shadows are on.
const ATLAS_STATIC_PAGES: u32 = 4;
const ATLAS_LAYERS: u32 = ATLAS_STATIC_PAGES + 1;
/// The live page's layer, and its face edge: live rank r's six faces are a 3×2 block of
/// [`LIVE_FACE`]² squares, two blocks per row (`light_shadow::torch_face_rect` mirrors this).
const LIVE_PAGE: u32 = ATLAS_STATIC_PAGES;
const LIVE_FACE: u32 = 512;
/// The array's edge while no light-shadow lane is switched on ([`TorchDepthWanted`]): every
/// material still binds it and nothing samples it, so it keeps its layers and gives up its texels.
const TORCH_IDLE_EDGE: u32 = 1;
/// How many lights can hold a shadow cube at once (the table's length in all three receivers).
pub(crate) const MAX_TORCH_MAPS: usize = 128;
/// A set of slots, one bit each.
pub type SlotMask = u128;
/// How many lights get a live (moving-caster) copy: 8 blocks of 3×2 × 512² fill the live page.
const MAX_TORCH_DYNAMIC: usize = 8;
/// MONKEY (moving fixture): how many slots may be FULLY DYNAMIC in one frame - re-rendered from
/// scratch every frame because their light is physically moving. The app lane picks them by score
/// and fast-fades the rest ([`benilla_app::torch_shadow`]); the same number bounds the moving
/// rebuild budget in [`torch_cache_plan`], separate from the settled lights' own.
pub(crate) const TORCH_MOVING_MAX: usize = 2;
/// How many settled lights may re-render their static faces per frame.
const STATIC_REBUILDS_PER_FRAME: usize = 4;
pub(crate) const CUBE_FACES: usize = 6;
/// MONKEY (torch caster reach): the cube's far plane and its caster gather radius (yd).
/// `interior_reach` caps a light's reach at 48 yd. Mirrored in `light_shadow::TORCH_FAR`.
pub const TORCH_RANGE: f32 = 48.0;
/// Each cube face's FOV: 90° plus a hair, so a direction exactly on a face border still lands
/// inside the face the shader picks for it, and an atlas tap clamped to the face's edge texel
/// still reads this face's own content. Mirrored in `light_shadow::TORCH_FACE_FOV`.
pub const TORCH_FACE_FOV: f32 = std::f32::consts::FRAC_PI_2 + 0.02;
/// MODERN (lighting, step B2): count (16 B) + 128 × [`TorchLightRec`] (48 B). `light_shadow.wgsl`'s
/// one `TorchTable` MUST agree with this.
pub(crate) const TORCH_TABLE_BYTES: u64 = 16 + 48 * MAX_TORCH_MAPS as u64;

/// MONKEY (torch owner exclusion): WHO a light belongs to — the identity a caster gather uses to
/// drop a fixture's OWN body out of the fixture's OWN shadow map.
///
/// The bug this answers. A synthetic fire light is placed AT THE FLAME, and a flame is *inside* the
/// thing that burns it: inside a lantern's glass housing, inside a campfire's ring of logs, at the
/// head of a wall torch. Nothing in this lane knew the two belonged together — the light is an ECS
/// entity, the mesh is either a retained [`super::GxItem`] or a model-part entity, and the
/// placement that spawned both is not carried on either side — so the fixture was the nearest
/// occluder on all six of its cube faces and blacked out its own pool. That is the moving bright
/// WEDGE on the ground under the inn's swinging lantern (the housing shadowing every direction but
/// one gap), the BLACK SQUARE under the wall torch by the crate, and the dark blotches under the
/// faire torches.
///
/// The first attempt approximated ownership by PROXIMITY (the retired `TORCH_EXT_SELF_EXCLUDE`:
/// drop an item whose whole bounding sphere lies within 2.5 yd of the flame). That covers a
/// campfire — a prop that is a ball around its own flame — and essentially nothing else: a lantern
/// hanging off a 4-yd post, or a torch on a tall bracket, has bounds that run all the way to the
/// ground and is never "wholly within 2.5 yd" of anything. So ownership is carried EXPLICITLY here,
/// and proximity is demoted to a bounded fallback ([`torch_bound_contains`]).
///
/// Two shapes, because lights reach the world by two routes:
///  * [`Self::Placement`] — a placed ADT doodad's or WMO prop's own M2 light
///    (`terrain_stream::spawn`'s `spawn_lights_for`). The key is the placement's
///    [`WorldObject`] identity, because that is the one identity BOTH caster lanes already carry:
///    the retained `GxItem` holds it as an `Arc`, and the entity path's parts hold a CLONE of it.
///    Compared by CONTENT (kind + placement uniqueId + label hash) for exactly that reason — an
///    `Arc` pointer would match the retained half and never the entity half.
///  * [`Self::Instance`] — an entity-hosted light (`entities::carried_light`): a GameObject
///    brazier, a placed campfire, an NPC's torch. Those hang under the host model's FRAME entity,
///    which no `WorldObject` is available at, so the frame IS the identity and a caster part is
///    "mine" iff it is a descendant of it.
///
/// Deliberately NOT written onto a WMO's authored MOLT fixtures. A MOLT light has no model of its
/// own, and its placement identity is the BUILDING's — tagging it would exclude every wall, floor
/// and pillar of the building from its own torch's map, i.e. delete the interior shadow lane.
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
pub enum LightOwner {
    Placement {
        kind: ModelKind,
        /// The placement uniqueId (`WorldObject::id`).
        id: u32,
        /// A hash of the model path, so two identical lanterns in one building are told apart from
        /// its barrels and its chairs (WMO props all share their BUILDING's uniqueId).
        label: u64,
    },
    Instance(Entity),
}

impl LightOwner {
    /// The placement key of `object` — the value both caster lanes are compared against.
    pub fn placement(object: &WorldObject) -> Self {
        Self::Placement {
            kind: object.kind,
            id: object.id,
            label: label_hash(&object.label),
        }
    }

    /// Does this owner name `object`? The two SCALAR lanes are tested first and the label hash only
    /// if they both match: this runs per candidate item inside a 48-yd gather, and hashing a model
    /// path for every barrel in a city would be real cost for an answer that is almost always "no".
    pub fn owns(&self, object: &WorldObject) -> bool {
        match *self {
            Self::Placement { kind, id, label } => {
                id == object.id && kind == object.kind && label == label_hash(&object.label)
            }
            Self::Instance(_) => false,
        }
    }

    /// The host model frame, for the entity lane's ancestry test — `None` for a placed light.
    pub fn instance(&self) -> Option<Entity> {
        match *self {
            Self::Instance(e) => Some(e),
            Self::Placement { .. } => None,
        }
    }
}

fn label_hash(label: &str) -> u64 {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    label.hash(&mut hash);
    hash.finish()
}

/// MONKEY (torch owner exclusion): how far OUTSIDE its own bounds a flame may sit and still count
/// as being inside the fixture (yd). A synthesised light is positioned from the model's flame
/// EMITTER, which routinely sits a finger's width proud of the housing it burns in; 0.3 yd closes
/// that gap without reaching anything the fixture merely stands next to.
const TORCH_SELF_PAD: f32 = 0.3;
/// MONKEY (torch owner exclusion): the containment fallback applies only to FIXTURE-SIZED items —
/// this is the cap on the transformed bounding-sphere radius (yd).
///
/// Unbounded containment would be a disaster, and specifically on the lane that works today: a WMO
/// group's wall batch is a ROOM-sized box, it trivially "contains" every candle in the room, and
/// excluding it would delete that room's shadows and leak the candle straight through its walls.
/// 6 yd covers a tall lamp post, a gallows-arm lantern bracket and a bonfire whole, and is an order
/// of magnitude under any wall, floor, building or terrain batch.
const TORCH_SELF_MAX_EXTENT: f32 = 6.0;
/// MONKEY (torch owner exclusion): the last resort, for items whose bounds are DEGENERATE (a candle
/// flame card, a zero-extent helper) where containment cannot decide anything. An item whose WHOLE
/// bounding sphere lies inside this of the flame is the flame's own body by construction. This is
/// the surviving half of the retired `TORCH_EXT_SELF_EXCLUDE`, shrunk from 2.5 yd to 0.6 so that it
/// can no longer swallow the crate, fence post or barrel standing beside the fire.
const TORCH_SELF_TINY: f32 = 0.6;

/// **The app→render publication** (`benilla_app::torch_shadow` writes it each frame, extracted
/// here): which lights hold a shadow cube (slots), where they cast from, how big their faces should
/// be, and the small rigid-part caster meshes. `count` is the sparse slot high-water mark (0 when
/// the lane is off). Holes have weight zero.
#[derive(Resource, Clone, ExtractResource)]
pub struct TorchShadowViews {
    pub count: u32,
    /// The slots that take the live (moving-caster) overlay; ready-filtered by the render plan.
    pub dynamic_mask: SlotMask,
    /// Assigned only in render preparation: the slots whose cube may be sampled this frame.
    pub ready_mask: SlotMask,
    /// MONKEY (torch caster selection): the live PCF tap-radius scale (`interiorShadowSoft`).
    pub soft: f32,
    /// MONKEY (moving fixture): which slots are MOVING this frame; they re-render every frame from
    /// their own rebuild budget in [`torch_cache_plan`].
    pub moving_mask: SlotMask,
    /// MODERN (lighting, step B): the light entity each slot belongs to. The light packer writes
    /// `slot + 1` into that light's colour row `.w`; the receivers' `point_visibility` reads it.
    pub fixtures: [Option<Entity>; MAX_TORCH_MAPS],
    /// `.xyz` = where the cube casts from (absolute Bevy), `.w` = the slot's cross-fade weight.
    pub positions: [Vec4; MAX_TORCH_MAPS],
    /// The slot's rigid model-part caster mesh (a fresh asset per revision); `None` = no request.
    pub caster_meshes: [Option<AssetId<Mesh>>; MAX_TORCH_MAPS],
    /// MONKEY (static torch cache): moving/skinned entities only, regenerated at the entity rate.
    pub entity_mesh: Option<AssetId<Mesh>>,
    /// MODERN (lighting, step B2): who each slot's light belongs to (its own body casts nothing).
    pub owners: [Option<LightOwner>; MAX_TORCH_MAPS],
    /// MODERN (lighting, step B2): each slot's caster radius (yd); 0 reads as [`TORCH_RANGE`].
    pub ranges: [f32; MAX_TORCH_MAPS],
    /// MODERN (lighting, step B2): each slot's wanted face edge in texels (the screen budget);
    /// the atlas may give less when full.
    pub sizes: [u16; MAX_TORCH_MAPS],
    /// MODERN (lighting, step B2): whether the ground casts into light cubes (`torchTerrainShadows`).
    pub terrain: bool,
}

impl TorchShadowViews {
    /// MODERN (lighting, step B): the shadow slot of light `entity`, if it holds one.
    pub fn slot_of(&self, entity: Entity) -> Option<usize> {
        let count = (self.count as usize).min(MAX_TORCH_MAPS);
        self.fixtures[..count]
            .iter()
            .position(|f| *f == Some(entity))
    }

    pub const MAX_TORCH_MAPS: usize = MAX_TORCH_MAPS;
    pub const MAX_TORCH_DYNAMIC: usize = MAX_TORCH_DYNAMIC;
    /// MODERN (lighting, step B): how far (yd²) a light may sit from the origin its cube was
    /// rendered at and still use that cube — the app's publish/withdraw rule and the render
    /// plan's keep-while-uploading rule, one number.
    pub const STALE_DRIFT_SQ: f32 = 0.01;
    pub const MAX_TORCH_MOVING: usize = TORCH_MOVING_MAX;

    /// The rank of `slot` among the set bits of `mask` below it (its live block).
    pub fn live_rank(mask: SlotMask, slot: usize) -> usize {
        debug_assert!(slot < MAX_TORCH_MAPS);
        (mask & ((1 << slot) - 1)).count_ones() as usize
    }
}

impl Default for TorchShadowViews {
    fn default() -> Self {
        Self {
            count: 0,
            dynamic_mask: 0,
            ready_mask: 0,
            soft: 1.0,
            moving_mask: 0,
            fixtures: [None; MAX_TORCH_MAPS],
            positions: [Vec4::ZERO; MAX_TORCH_MAPS],
            caster_meshes: [None; MAX_TORCH_MAPS],
            entity_mesh: None,
            owners: [None; MAX_TORCH_MAPS],
            ranges: [0.0; MAX_TORCH_MAPS],
            sizes: [0; MAX_TORCH_MAPS],
            terrain: false,
        }
    }
}

/// MONKEY (torch shadows Phase 3A): the ONE shared torch depth array — a `Depth32Float`
/// MONKEY (live bank rank): 512×512×144-layer `Image` asset (render, sample, copy-src/dst),
/// no CPU data) whose sampler descriptor carries `compare: Some(GreaterEqual)`, so its `GpuImage`
/// sampler is a real comparison sampler and its default view is a `D2Array` over all 144 layers
/// (wgpu's default view dimension for a multi-layer 2D texture). The HANDLE is created once at
/// startup by [`new_torch_shared`] (always — regardless of the interior-shadow cvars — because
/// every model material binds it; a missing image would stall every material's bind group),
/// inserted in the main world so material construction can clone the handle, and cloned into the
/// render world so the depth node and static_gx's scene-group prepare can look its `GpuImage` up. The
/// image under it is 1×1 a layer until a shadow lane is switched on ([`size_torch_depth`]).
#[derive(Resource, Clone, ExtractResource)]
pub struct TorchDepthImage(pub Handle<Image>);

/// Whether a torch-shadow lane is switched on at all: the cvars, not the moment. The app lane
/// writes it; [`size_torch_depth`] holds the array at [`TORCH_MAP_EDGE`] while it is set and at
/// [`TORCH_IDLE_EDGE`] while it is not, which is 144 MiB of VRAM on the rungs that never cast one.
#[derive(Resource, Default)]
pub struct TorchDepthWanted(pub bool);

/// MONKEY (torch shadows Phase 3A): the shared 16-fixture torch TABLE buffer — 6416 bytes of
/// [`TorchTable`] (`STORAGE | COPY_DST`), the entity receiver's `torch_table` at material
/// binding 93. Created once beside [`TorchDepthImage`], cloned into every model material, and
/// rewritten in place every frame by [`upload_torch_table`] (render world, `PrepareResources`) —
/// the exact pattern of the shared light buffer (`lighting::global_light::upload_light`).
#[derive(Resource, Clone, ExtractResource)]
pub struct SharedTorchBuffer(pub Buffer);

/// The main-world pair of torch resources as the ONE system param a material-building site adds
/// beside its `SharedLightBuffer` (several of those systems sit at Bevy's 16-param ceiling).
/// [`Self::binds`] is `None` until [`new_torch_shared`] has run — the same "retry, don't bake
/// against nothing" contract the light buffer gives those sites.
#[derive(SystemParam)]
pub struct TorchShared<'w> {
    image: Option<Res<'w, TorchDepthImage>>,
    table: Option<Res<'w, SharedTorchBuffer>>,
    near: Option<Res<'w, bevy_adapter::NearMap>>,
}

impl TorchShared<'_> {
    /// The receiver bindings to clone into a `WowModelExt`, or `None` before startup created them.
    pub fn binds(&self) -> Option<TorchBinds> {
        Some(TorchBinds {
            depth: self.image.as_ref()?.0.clone(),
            table: self.table.as_ref()?.0.clone(),
            near_map: self.near.as_ref()?.depth.clone(),
            near_slices: self.near.as_ref()?.slices.clone(),
        })
    }
}

/// Create the shared torch depth image + table buffer (main world, `Startup` — `RenderDevice` and
/// `Assets<Image>` are both live there). Called by the asset foundation next to the shared light
/// buffer so the pair exists before any material is built, whatever the cvars say. The image is
/// born idle; [`size_torch_depth`] grows it.
pub fn new_torch_shared(
    device: &RenderDevice,
    images: &mut Assets<Image>,
) -> (TorchDepthImage, SharedTorchBuffer) {
    let buffer =
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_device_create_buffer(
            device,
            &BufferDescriptor {
                label: Some("wow_shared_torch_table"),
                size: TORCH_TABLE_BYTES,
                usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            },
        );
    (
        TorchDepthImage(images.add(torch_image(TORCH_IDLE_EDGE))),
        SharedTorchBuffer(buffer),
    )
}

/// The shared depth array at `edge`² a layer.
fn torch_image(edge: u32) -> Image {
    Image {
        // A pure GPU render target: no CPU pixels, ever.
        data: None,
        texture_descriptor: TextureDescriptor {
            label: Some("torch_depth"),
            size: Extent3d {
                width: edge,
                height: edge,
                depth_or_array_layers: ATLAS_LAYERS,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::Depth32Float,
            // MONKEY (static torch cache): wgpu 27 transfer.rs permits partial ARRAY layers
            // for depth, provided x/y cover the entire mip. Banks are disjoint subresources.
            usage: TextureUsages::RENDER_ATTACHMENT
                | TextureUsages::TEXTURE_BINDING
                | TextureUsages::COPY_SRC
                | TextureUsages::COPY_DST,
            view_formats: &[],
        },
        // The receivers' `GreaterEqual` comparison sampler (reverse-Z: lit iff the fragment's own
        // depth ≥ the stored nearest depth). `ImageSamplerDescriptor::as_wgpu` carries `compare`
        // through, so `GpuImage::sampler` IS a comparison sampler — which the `AsBindGroup`
        // derive's `sampler_type = "comparison"` binding hands to the material.
        sampler: ImageSampler::Descriptor(ImageSamplerDescriptor {
            label: Some("torch_depth_cmp".into()),
            mag_filter: ImageFilterMode::Linear,
            min_filter: ImageFilterMode::Linear,
            compare: Some(ImageCompareFunction::GreaterEqual),
            ..Default::default()
        }),
        // `None` ⇒ wgpu's default view: the texture's format, all mips/layers, and — for a D2
        // texture with >1 layers — `D2Array`, exactly the `texture_depth_2d_array` both receivers
        // declare. (Spelled out rather than relied on silently: it is the one fact the whole
        // sharing scheme rests on.)
        texture_view_descriptor: None,
        asset_usage: RenderAssetUsages::RENDER_WORLD,
        ..Default::default()
    }
}

/// Resizes the shared array when [`TorchDepthWanted`] flips. Bevy rebuilds a material's bind
/// group when the material changes, not when an image it binds does, so every material holding
/// the handle is touched in the same frame; the retained pass and the depth node key on the
/// texture's identity and follow by themselves.
fn size_torch_depth(
    wanted: Res<TorchDepthWanted>,
    image: Option<Res<TorchDepthImage>>,
    mut full: Local<bool>,
    mut images: ResMut<Assets<Image>>,
    mut models: ResMut<Assets<benilla_assets::materials::WowModelMaterial>>,
    mut terrain: ResMut<Assets<benilla_assets::materials::TerrainMaterial>>,
) {
    let Some(image) = image else {
        return;
    };
    if wanted.0 == *full {
        return;
    }
    let edge = if wanted.0 {
        ATLAS_PAGE
    } else {
        TORCH_IDLE_EDGE
    };
    if images.insert(image.0.id(), torch_image(edge)).is_err() {
        return;
    }
    *full = wanted.0;
    for _ in models.iter_mut() {}
    for _ in terrain.iter_mut() {}
}

/// MODERN (lighting, step B2): one light's record in the receivers' table: its position and
/// cross-fade weight, then its atlas record — `a` = faces 0..3, `b.xy` = faces 4..5 (each
/// [`super::torch_atlas::FaceLoc::packed`]), `b.z` = face edge, `b.w` = live rank + 1 (0 = static).
/// Decoded by `light_shadow::torch_face_rect`.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct TorchLightRec {
    pos: [f32; 4],
    a: [u32; 4],
    b: [u32; 4],
}

/// MODERN (lighting, step B2): the light-shadow table every receiver reads
/// (`light_shadow.wgsl`'s `TorchTable`, a storage binding): count (x high-water slot count, y soft × 100, z the
/// live page, w reserved), then one [`TorchLightRec`] per slot. An unready slot has weight 0.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct TorchTable {
    count: [u32; 4],
    cubes: [TorchLightRec; MAX_TORCH_MAPS],
}

const _: () = assert!(std::mem::size_of::<TorchTable>() as u64 == TORCH_TABLE_BYTES);

/// `soft × 100`, never 0 (a zero radius is four copies of one texel).
fn pack_soft(soft: f32) -> u32 {
    let soft = if soft > 0.01 { soft } else { 1.0 };
    ((soft * 100.0).round() as i64).clamp(1, 0xffff) as u32
}

/// The frame's packed table, written by [`prepare_torch_depth`] (which owns the atlas) and read by
/// [`upload_torch_table`].
#[derive(Resource)]
pub(crate) struct TorchTablePacked(pub(crate) TorchTable);

impl Default for TorchTablePacked {
    fn default() -> Self {
        Self(TorchTable::zeroed())
    }
}

/// Render-world: rewrite the shared torch table in place every frame, before any draw reads it
/// (`RenderSystems::PrepareResources` — the same stage `upload_light` writes the light blob). One
/// upload per frame, independent of material count; every receiver (static_gx included) binds this
/// one buffer, so they can never disagree on a light.
fn upload_torch_table(
    queue: Res<RenderQueue>,
    buffer: Option<Res<SharedTorchBuffer>>,
    packed: Option<Res<TorchTablePacked>>,
    // MONKEY (torch lane perf): the last bytes actually uploaded, keyed by the buffer they went to
    // (so a recreated buffer can never inherit another one's "already current" verdict), plus the
    // trace counters for the second in progress.
    mut last: Local<Option<(BufferId, TorchTable)>>,
    mut trace: Local<TorchUploadTrace>,
) {
    let Some(buffer) = buffer else {
        return;
    };
    let table = packed.map_or_else(TorchTable::zeroed, |p| p.0);
    // MONKEY (torch lane perf): skip the upload when the packed bytes are identical to the ones
    // already in the buffer. A standing player in a lit room republishes the SAME 6416 bytes every
    // frame — the fixtures have not moved, the cross-fades have saturated at 1 and the projections
    // are rebuilt from unchanged positions — so this is a staging-belt allocation and a copy with
    // nothing to say. A `memcmp` of 6 KB is far cheaper than the copy it replaces, and the compare
    // is against what we WROTE, so it can never disagree with the buffer's real contents.
    let id = <active_renderer::ActiveRenderer as ::renderer::Renderer>::buffer_id(&buffer.0);
    let current = last
        .as_ref()
        .is_some_and(|(b, t)| *b == id && bytemuck::bytes_of(t) == bytemuck::bytes_of(&table));
    if !current {
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::queue_write_buffer(
            &queue,
            &buffer.0,
            0,
            bytemuck::bytes_of(&table),
        );
        *last = Some((id, table));
        trace.uploads += 1;
    }
    trace.frames += 1;
    trace.report();
}

/// MONKEY (torch lane perf): `WOW_TORCH_TRACE` accounting for [`upload_torch_table`] — the render
/// world's half of the lane's per-second perf line (the app's half is `torch-perf:` in
/// `benilla_app::torch_shadow`). `uploads` well below `frames` is the dedup working.
struct TorchUploadTrace {
    uploads: u32,
    frames: u32,
    since: std::time::Instant,
}

impl Default for TorchUploadTrace {
    fn default() -> Self {
        Self {
            uploads: 0,
            frames: 0,
            since: std::time::Instant::now(),
        }
    }
}

impl TorchUploadTrace {
    fn report(&mut self) {
        if self.since.elapsed().as_secs_f32() < 1.0 {
            return;
        }
        if std::env::var_os("WOW_TORCH_TRACE").is_some() {
            info!(
                "torch-perf: table uploads {}/{} frames",
                self.uploads, self.frames
            );
        }
        *self = Self::default();
    }
}

/// The persistent render-world state that does NOT depend on the image: the comparison sampler
/// static_gx's scene group binds (kept as its own `GreaterEqual` sampler; the materials bind the
/// image's, which is built from the same descriptor). Built once in [`RenderStartup`].
#[derive(Resource)]
pub(crate) struct TorchDepthTargets {
    sampler: Sampler,
}

impl TorchDepthTargets {
    /// The `GreaterEqual` comparison sampler static_gx's scene group binds.
    pub(crate) fn sampler(&self) -> &Sampler {
        &self.sampler
    }
}

/// The views over the shared atlas image, cached by the texture's id: one D2 render target per
/// page, and the static pages as one D2Array (the live copy's source — it must not include the
/// live page it renders into). Empty until the image is resident at full size.
#[derive(Resource, Default)]
struct TorchLayerViews {
    texture: Option<TextureId>,
    pages: Vec<TextureView>,
    static_pages: Option<TextureView>,
}

/// What a slot's six static faces were last rendered FROM: the app's part-mesh revision, the
/// render world's static fingerprint ([`CasterScene::static_key`]) and the wanted face edge.
type StaticRev = (AssetId<Mesh>, u64, u16);

/// One slot's place in the atlas: the cube it samples (with the revision and origin it was
/// rendered at), and the cube this frame's passes are rendering (committed once recorded).
#[derive(Clone, Copy, Default)]
struct SlotAtlas {
    rev: Option<StaticRev>,
    origin: Option<Vec3>,
    cube: Option<CubeAlloc>,
    pending: Option<(CubeAlloc, StaticRev, Vec3)>,
}

/// MODERN (lighting, step B2): the atlas allocator and every slot's cube. Behind a mutex because
/// the render node commits what it recorded (only a recorded pass certifies a cube); texture
/// recreation resets it all.
#[derive(Resource)]
struct TorchAtlasState(Mutex<AtlasInner>);

struct AtlasInner {
    atlas: Atlas,
    slots: Vec<SlotAtlas>,
}

impl AtlasInner {
    fn new() -> Self {
        Self {
            atlas: Atlas::new(ATLAS_STATIC_PAGES as u8),
            slots: vec![SlotAtlas::default(); MAX_TORCH_MAPS],
        }
    }

    /// Free slot `i`'s cube and forget it.
    fn release(&mut self, i: usize) {
        let slot = std::mem::take(&mut self.slots[i]);
        if let Some(cube) = slot.cube {
            self.atlas.free_cube(cube);
        }
        if let Some((cube, ..)) = slot.pending {
            if slot.cube != Some(cube) {
                self.atlas.free_cube(cube);
            }
        }
    }
}

impl Default for TorchAtlasState {
    fn default() -> Self {
        Self(Mutex::new(AtlasInner::new()))
    }
}

/// The published position of slot `i`: where its cube casts from.
fn origin_of(views: &TorchShadowViews, i: usize) -> Vec3 {
    views.positions[i].truncate()
}

/// How many frames a settled slot waits for every in-reach mesh to be drawable before it renders
/// with the ones that are (its key then still names the missing ones, so it renders again the
/// moment they land). Waiting keeps the old cube on screen — the walls it shadows stay shadowed —
/// while a re-baked region uploads; the cap keeps a mesh that never uploads from freezing a cube.
const STATIC_WAIT_FRAMES: u16 = 30;

/// The work for one square of a page, in order within the page's pass.
enum RectWork {
    /// Reset the square to far (0.0).
    Clear,
    /// Copy a static face into this live square (index into the frame's copy ops).
    Copy(u32),
    /// Draw casters into the square.
    Draws(Vec<TorchDraw>),
}

struct RectOp {
    x: u32,
    y: u32,
    edge: u32,
    work: RectWork,
}

/// MODERN (lighting, step B2): the frame's depth work, planned in `PrepareResources` and recorded
/// once by [`TorchDepthNode`]: one pass per touched page (static pages first, then the live page
/// that copies from them), the matrices every caster draw indexes by instance, the copy ops, and
/// the slots whose new cubes the passes certify.
#[derive(Resource, Default)]
struct TorchDepthDraw {
    pages: Vec<(u32, Vec<RectOp>)>,
    mats: Vec<Mat4>,
    mat_buf: Option<Buffer>,
    mat_bind: Option<BindGroup>,
    copies: Vec<[u32; 8]>,
    copy_buf: Option<Buffer>,
    copy_bind: Option<(BindGroup, TextureId)>,
    commits: Vec<usize>,
    /// The node runs per retained-pass view (the world camera, mirrors, probe faces); the plan is
    /// recorded by the first of them only.
    recorded: std::sync::atomic::AtomicBool,
}

impl TorchDepthDraw {
    fn page(&mut self, page: u32) -> &mut Vec<RectOp> {
        let i = match self.pages.iter().position(|(p, _)| *p == page) {
            Some(i) => i,
            None => {
                self.pages.push((page, Vec::new()));
                self.pages.len() - 1
            }
        };
        &mut self.pages[i].1
    }
}

fn init_torch_depth(
    mut commands: Commands,
    render_device: Res<RenderDevice>,
    pipeline_cache: Res<PipelineCache>,
    asset_server: Res<AssetServer>,
) {
    let sampler =
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_device_create_sampler(
            &render_device,
            &SamplerDescriptor {
                label: Some("torch_depth_cmp"),
                min_filter: FilterMode::Linear,
                mag_filter: FilterMode::Linear,
                compare: Some(CompareFunction::GreaterEqual),
                ..Default::default()
            },
        );
    // The caster draws: the frame's matrices, one per (face, recentring origin), by instance.
    let layout = <active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_layout_descriptor_new(
        "torch_depth_mats_layout",
        &<active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_layout_entries_sequential(
            ShaderStages::VERTEX,
            (<active_renderer::ActiveRenderer as ::renderer::Renderer>::storage_buffer_read_only_sized(false, None),),
        ),
    );
    // The live copy: its ops and the static pages it reads.
    let copy_layout = <active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_layout_descriptor_new(
        "torch_copy_layout",
        &<active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_layout_entries_sequential(
            ShaderStages::FRAGMENT,
            (
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::storage_buffer_read_only_sized(false, None),
                // A depth 2D array, read with `textureLoad` (no sampler).
                BindingType::Texture {
                    sample_type: TextureSampleType::Depth,
                    view_dimension: TextureViewDimension::D2Array,
                    multisampled: false,
                },
            ),
        ),
    );
    let shader: Handle<Shader> =
        asset_server.load("embedded://benilla_world/shaders/torch_depth.wgsl");
    let rect_shader: Handle<Shader> =
        asset_server.load("embedded://benilla_world/shaders/torch_blit.wgsl");
    let rect_pipeline = |label: &'static str, entry: &'static str, layout: Vec<_>| {
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_queue_render_pipeline(&pipeline_cache, RenderPipelineDescriptor {
            label: Some(label.into()),
            layout,
            vertex: VertexState {
                shader: rect_shader.clone(),
                shader_defs: vec![],
                entry_point: Some("vertex".into()),
                buffers: vec![],
            },
            fragment: Some(FragmentState {
                shader: rect_shader.clone(),
                shader_defs: vec![],
                entry_point: Some(entry.into()),
                targets: vec![],
            }),
            primitive: PrimitiveState::default(),
            depth_stencil: Some(DepthStencilState {
                format: TextureFormat::Depth32Float,
                depth_write_enabled: true,
                depth_compare: CompareFunction::Always,
                stencil: StencilState::default(),
                bias: DepthBiasState::default(),
            }),
            multisample: MultisampleState::default(),
            ..default()
        })
    };
    let clear = rect_pipeline("torch_rect_clear", "fragment_clear", vec![]);
    let copy = rect_pipeline(
        "torch_rect_copy",
        "fragment_copy",
        vec![copy_layout.clone()],
    );
    commands.insert_resource(TorchPipelines::new(
        layout,
        shader,
        clear,
        copy,
        copy_layout,
    ));
    commands.insert_resource(TorchDepthTargets { sampler });
}

/// The live square of rank `rank`'s face `face` (x, y); its edge is `min(edge, LIVE_FACE)`.
fn live_square(rank: usize, face: usize) -> (u32, u32) {
    let (r, f) = (rank as u32, face as u32);
    (
        (r % 2) * 3 * LIVE_FACE + (f % 3) * LIVE_FACE,
        (r / 2) * 2 * LIVE_FACE + (f / 3) * LIVE_FACE,
    )
}

/// Plan the frame's cube work: which slots are ready, which re-render (into which atlas squares,
/// from which GPU meshes), which copy into the live page and take the moving overlay; pack the
/// receivers' table; upload the matrices and copy ops.
#[allow(clippy::too_many_arguments)]
fn prepare_torch_depth(
    mut draw: ResMut<TorchDepthDraw>,
    pipes: Option<ResMut<TorchPipelines>>,
    mut views: Option<ResMut<TorchShadowViews>>,
    state: Res<TorchAtlasState>,
    mut packed: ResMut<TorchTablePacked>,
    meshes: Res<RenderAssets<RenderMesh>>,
    allocator: Res<MeshAllocator>,
    gx: Option<Res<super::render::GxWorld>>,
    terrain: Option<Res<TorchTerrainCasters>>,
    image: Option<Res<TorchDepthImage>>,
    images: Res<RenderAssets<GpuImage>>,
    mut layers: ResMut<TorchLayerViews>,
    pipeline_cache: Res<PipelineCache>,
    render_device: Res<RenderDevice>,
    render_queue: Res<RenderQueue>,
    mut waits: Local<Vec<u16>>,
) {
    let draw = &mut *draw;
    draw.pages.clear();
    draw.mats.clear();
    draw.copies.clear();
    draw.commits.clear();
    *draw.recorded.get_mut() = false;
    waits.resize(MAX_TORCH_MAPS, 0);
    let mut st = state.0.lock().unwrap();
    // A plan that was never recorded (no world view that frame) certified nothing: give its new
    // squares back.
    for i in 0..MAX_TORCH_MAPS {
        if let Some((cube, ..)) = st.slots[i].pending.take() {
            if st.slots[i].cube != Some(cube) {
                st.atlas.free_cube(cube);
            }
        }
    }
    let mut table = TorchTable::zeroed();
    table.count[2] = LIVE_PAGE;
    // MONKEY (static torch cache): fail closed until every prerequisite for this frame exists.
    if let Some(views) = views.as_mut() {
        views.ready_mask = 0;
        table.count[1] = pack_soft(views.soft);
    }
    // The views are made once per texture identity; a new texture starts an empty atlas.
    let gpu_image = image.as_ref().and_then(|h| {
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_assets_get(&images, &h.0)
    });
    match gpu_image {
        Some(gpu)
            if <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_width(
                &gpu.texture,
            ) == ATLAS_PAGE =>
        {
            if layers.texture
                != Some(
                    <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_id(
                        &gpu.texture,
                    ),
                )
            {
                *st = AtlasInner::new();
                let view = |base: u32, count: u32, dimension| {
                    <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_create_view_texture(&gpu.texture, &TextureViewDescriptor {
                        label: Some("torch_atlas_page"),
                        format: Some(TextureFormat::Depth32Float),
                        dimension: Some(dimension),
                        aspect: TextureAspect::DepthOnly,
                        base_mip_level: 0,
                        mip_level_count: Some(1),
                        base_array_layer: base,
                        array_layer_count: Some(count),
                        ..default()
                    })
                };
                layers.pages = (0..ATLAS_LAYERS)
                    .map(|i| view(i, 1, TextureViewDimension::D2))
                    .collect();
                layers.static_pages =
                    Some(view(0, ATLAS_STATIC_PAGES, TextureViewDimension::D2Array));
                layers.texture = Some(
                    <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_id(
                        &gpu.texture,
                    ),
                );
            }
        }
        // Idle, not resident, or a frame behind a resize: nothing to render into.
        _ => {
            if layers.texture.is_some() {
                *st = AtlasInner::new();
            }
            *layers = TorchLayerViews::default();
        }
    }
    let count = views
        .as_ref()
        .map_or(0, |v| (v.count as usize).min(MAX_TORCH_MAPS));
    // Release every slot that no longer asks for a cube.
    for i in 0..MAX_TORCH_MAPS {
        let asks = i < count && views.as_ref().is_some_and(|v| v.caster_meshes[i].is_some());
        if !asks && (st.slots[i].cube.is_some() || st.slots[i].rev.is_some()) {
            st.release(i);
        }
    }
    let Some(mut pipes) = pipes else {
        packed.0 = table;
        return;
    };
    if count == 0 || layers.texture.is_none() || !pipes.rects_ready(&pipeline_cache) {
        packed.0 = table;
        return;
    }
    let mut views = views.expect("count > 0 implies views present");
    let pipes = &mut *pipes;
    let mut usable = |id| mesh_usable(id, &meshes, &allocator, pipes, &pipeline_cache);
    let scene = CasterScene {
        gx: gx.as_deref(),
        terrain: terrain
            .as_deref()
            .filter(|_| views.terrain)
            .map(|t| t.0.as_slice()),
    };
    let range_of = |views: &TorchShadowViews, i: usize| {
        let r = views.ranges[i];
        if r > 0.0 {
            r
        } else {
            TORCH_RANGE
        }
    };
    // Every published slot's request (its static fingerprint and wanted edge), and whether its
    // statics may render now.
    let mut requested: Vec<Option<StaticRev>> = vec![None; count];
    let mut statics_ok: SlotMask = 0;
    for i in 0..count {
        let Some(mesh) = views.caster_meshes[i] else {
            waits[i] = 0;
            continue;
        };
        let (key, all) = scene.static_key(origin_of(&views, i), range_of(&views, i), &mut usable);
        let moving = views.moving_mask & (1 << i) != 0;
        waits[i] = if all { 0 } else { waits[i].saturating_add(1) };
        if all || moving || waits[i] >= STATIC_WAIT_FRAMES {
            statics_ok |= 1 << i;
        }
        let edge = face_edge(views.sizes[i]).max(FACE_MIN);
        requested[i] = Some((mesh, key, edge));
    }
    let cached: Vec<Option<StaticRev>> = (0..count)
        .map(|i| st.slots[i].rev.filter(|_| st.slots[i].cube.is_some()))
        .collect();
    let same_origin = (0..count).fold(0 as SlotMask, |mask, i| {
        if st.slots[i].origin.is_some_and(|o| {
            o.distance_squared(origin_of(&views, i)) <= TorchShadowViews::STALE_DRIFT_SQ
        }) {
            mask | (1 << i)
        } else {
            mask
        }
    });
    let (mut ready_mask, rebuild_mask, _) = torch_cache_plan(
        &cached,
        &requested,
        views.dynamic_mask,
        views.moving_mask,
        same_origin,
        |i, (mesh, ..)| statics_ok & (1 << i) != 0 && usable(mesh),
    );
    let trace_on = std::env::var_os("WOW_TORCH_TRACE").is_some();
    for slot in 0..count {
        let moving = views.moving_mask & (1 << slot) != 0;
        if rebuild_mask & (1 << slot) == 0 || !(moving || cached[slot] != requested[slot]) {
            continue;
        }
        let Some(rev) = requested[slot] else {
            continue;
        };
        // The squares to render into: the slot's own when the edge is unchanged (in place),
        // otherwise new ones (the old stay sampled until this frame's passes are recorded).
        let current = st.slots[slot].cube;
        let cube = match current {
            Some(c) if c.edge == rev.2 => Some(c),
            _ => st.atlas.alloc_cube(rev.2).or(current),
        };
        let Some(cube) = cube else {
            // The atlas is full and the slot has no cube: it stays unshadowed this frame.
            if cached[slot].is_none() {
                ready_mask &= !(1 << slot);
            }
            continue;
        };
        let origin = origin_of(&views, slot);
        let t0 = std::time::Instant::now();
        let mut faces: [Vec<TorchDraw>; CUBE_FACES] = Default::default();
        let excluded = scene.face_draws(
            origin,
            range_of(&views, slot),
            views.owners[slot],
            &mut usable,
            &mut draw.mats,
            &mut faces,
        );
        // The app's rigid model parts, in absolute coordinates.
        let absolute = super::torch_casters::cube_view_projs(origin);
        for (f, face) in faces.iter_mut().enumerate() {
            let mat = push_mat(&mut draw.mats, absolute[f]);
            face.push(TorchDraw {
                mesh: rev.0,
                ranges: Vec::new(),
                mat,
            });
        }
        if trace_on {
            let draws: usize = faces.iter().map(Vec::len).sum();
            info!(
                "torch-cache: slot {slot} static rebuilt at {}² from GPU meshes: {draws} draws, \
                 {excluded} own-body items, planned in {:.3} ms; atlas {:.0}% free",
                cube.edge,
                t0.elapsed().as_secs_f64() * 1e3,
                100.0 * st.atlas.free_texels() as f64
                    / (f64::from(ATLAS_STATIC_PAGES) * f64::from(ATLAS_PAGE).powi(2))
            );
        }
        let edge = u32::from(cube.edge);
        for (f, draws) in faces.into_iter().enumerate() {
            let at = cube.faces[f];
            let ops = draw.page(u32::from(at.page));
            let (x, y) = (u32::from(at.x), u32::from(at.y));
            ops.push(RectOp {
                x,
                y,
                edge,
                work: RectWork::Clear,
            });
            ops.push(RectOp {
                x,
                y,
                edge,
                work: RectWork::Draws(draws),
            });
        }
        st.slots[slot].pending = Some((cube, rev, origin));
        draw.commits.push(slot);
    }
    // MONKEY (live bank rank): the nearest ready slots take the live page, at most eight.
    let eligible = views.dynamic_mask & ready_mask;
    let mut dynamic: SlotMask = (0..count).fold(0, |mask, slot| {
        if eligible & (1 << slot) != 0
            && TorchShadowViews::live_rank(eligible, slot) < MAX_TORCH_DYNAMIC
        {
            mask | (1 << slot)
        } else {
            mask
        }
    });
    // If the overlay mesh is late, sample the static faces this frame, never a stale overlay.
    let entity_mesh = views.entity_mesh.filter(|id| usable(*id));
    if entity_mesh.is_none() {
        dynamic = 0;
    }
    // The cube each ready slot samples this frame: the one its passes render, else its own.
    let sampled =
        |st: &AtlasInner, i: usize| st.slots[i].pending.map(|(c, ..)| c).or(st.slots[i].cube);
    for slot in 0..count {
        if dynamic & (1 << slot) == 0 {
            continue;
        }
        let Some(cube) = sampled(&st, slot) else {
            dynamic &= !(1 << slot);
            continue;
        };
        let rank = TorchShadowViews::live_rank(dynamic, slot);
        let absolute = super::torch_casters::cube_view_projs(origin_of(&views, slot));
        let edge = u32::from(cube.edge).min(LIVE_FACE);
        for (f, at) in cube.faces.iter().enumerate() {
            let (x, y) = live_square(rank, f);
            draw.copies.push([
                x,
                y,
                edge,
                0,
                u32::from(at.x),
                u32::from(at.y),
                u32::from(cube.edge),
                u32::from(at.page),
            ]);
            let copy = (draw.copies.len() - 1) as u32;
            let mat = push_mat(&mut draw.mats, absolute[f]);
            let ops = draw.page(LIVE_PAGE);
            ops.push(RectOp {
                x,
                y,
                edge,
                work: RectWork::Copy(copy),
            });
            ops.push(RectOp {
                x,
                y,
                edge,
                work: RectWork::Draws(
                    entity_mesh
                        .map(|mesh| TorchDraw {
                            mesh,
                            ranges: Vec::new(),
                            mat,
                        })
                        .into_iter()
                        .collect(),
                ),
            });
        }
    }
    views.ready_mask = ready_mask;
    views.dynamic_mask = dynamic;
    // The static pages render before the live page copies from them.
    draw.pages.sort_by_key(|(page, _)| *page);
    // The receivers' table.
    table.count[0] = count as u32;
    for i in 0..count {
        let Some(cube) = sampled(&st, i).filter(|_| ready_mask & (1 << i) != 0) else {
            continue;
        };
        let packed_face = |f: usize| cube.faces[f].packed();
        let live = if dynamic & (1 << i) != 0 {
            TorchShadowViews::live_rank(dynamic, i) as u32 + 1
        } else {
            0
        };
        table.cubes[i] = TorchLightRec {
            pos: views.positions[i].to_array(),
            a: [
                packed_face(0),
                packed_face(1),
                packed_face(2),
                packed_face(3),
            ],
            b: [packed_face(4), packed_face(5), u32::from(cube.edge), live],
        };
    }
    packed.0 = table;
    drop(st);
    upload_frame_buffers(
        draw,
        pipes,
        &layers,
        &pipeline_cache,
        &render_device,
        &render_queue,
    );
}

/// Upload the frame's matrices and copy ops, (re)making their buffers and bind groups when they
/// grow (to the next power of two) or the atlas texture changes.
fn upload_frame_buffers(
    draw: &mut TorchDepthDraw,
    pipes: &TorchPipelines,
    layers: &TorchLayerViews,
    pipeline_cache: &PipelineCache,
    render_device: &RenderDevice,
    render_queue: &RenderQueue,
) {
    let grow = |buf: &Option<Buffer>, bytes: u64| {
        buf.as_ref().is_none_or(|b| {
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::buffer_size(b) < bytes
        })
    };
    let new_buffer = |label: &'static str, bytes: u64| {
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_device_create_buffer(
            render_device,
            &BufferDescriptor {
                label: Some(label),
                size: bytes.next_power_of_two().max(4096),
                usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            },
        )
    };
    if !draw.mats.is_empty() {
        let bytes = (draw.mats.len() * 64) as u64;
        if grow(&draw.mat_buf, bytes) {
            let buffer = new_buffer("torch_depth_mats", bytes);
            draw.mat_bind = Some(<active_renderer::ActiveRenderer as ::renderer::Renderer>::render_device_create_bind_group(render_device, "torch_depth_mats",
                &<active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_get_bind_group_layout(pipeline_cache, &pipes.layout),
                &<active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_entries_sequential((<active_renderer::ActiveRenderer as ::renderer::Renderer>::buffer_as_entire_binding(&buffer),)),
            ));
            draw.mat_buf = Some(buffer);
        }
        if let Some(buffer) = &draw.mat_buf {
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::queue_write_buffer(
                render_queue,
                buffer,
                0,
                bytemuck::cast_slice(&draw.mats),
            );
        }
    }
    if !draw.copies.is_empty() {
        let (Some(texture), Some(static_pages)) = (layers.texture, &layers.static_pages) else {
            return;
        };
        let bytes = (draw.copies.len() * 32) as u64;
        let regrow = grow(&draw.copy_buf, bytes);
        if regrow {
            draw.copy_buf = Some(new_buffer("torch_copy_ops", bytes));
        }
        if regrow || draw.copy_bind.as_ref().is_none_or(|(_, t)| *t != texture) {
            if let Some(buffer) = &draw.copy_buf {
                draw.copy_bind = Some((
                    <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_device_create_bind_group(render_device, "torch_copy",
                        &<active_renderer::ActiveRenderer as ::renderer::Renderer>::pipeline_cache_get_bind_group_layout(pipeline_cache, &pipes.copy_layout),
                        &<active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_entries_sequential((<active_renderer::ActiveRenderer as ::renderer::Renderer>::buffer_as_entire_binding(buffer), static_pages)),
                    ),
                    texture,
                ));
            }
        }
        if let Some(buffer) = &draw.copy_buf {
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::queue_write_buffer(
                render_queue,
                buffer,
                0,
                bytemuck::cast_slice(&draw.copies),
            );
        }
    }
}

#[derive(Debug, Hash, PartialEq, Eq, Clone, RenderLabel)]
struct TorchDepthLabel;

#[derive(Default)]
struct TorchDepthNode;

impl ViewNode for TorchDepthNode {
    // Run only for the retained pass's views — the same marker that pass gates on, so a
    // portrait-booth bake never renders torch depth. The plan is recorded once a frame.
    type ViewQuery = &'static StaticGxView;

    fn run<'w>(
        &self,
        _graph: &mut RenderGraphContext,
        render_context: &mut RenderContext<'w>,
        _view: QueryItem<'w, '_, Self::ViewQuery>,
        world: &'w World,
    ) -> Result<(), NodeRunError> {
        let Some(draw) = world.get_resource::<TorchDepthDraw>() else {
            return Ok(());
        };
        if draw.pages.is_empty()
            || draw
                .recorded
                .swap(true, std::sync::atomic::Ordering::Relaxed)
        {
            return Ok(());
        }
        let (Some(layers), Some(pipes)) = (
            world.get_resource::<TorchLayerViews>(),
            world.get_resource::<TorchPipelines>(),
        ) else {
            return Ok(());
        };
        let pipeline_cache = world.resource::<PipelineCache>();
        let (Some(clear), Some(copy)) = (pipes.clear(pipeline_cache), pipes.copy(pipeline_cache))
        else {
            return Ok(());
        };
        let meshes = world.resource::<RenderAssets<RenderMesh>>();
        let allocator = world.resource::<MeshAllocator>();
        for (page, ops) in &draw.pages {
            let Some(view) = layers.pages.get(*page as usize) else {
                continue;
            };
            let mut pass = <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_context_begin_tracked_render_pass(&mut *render_context, RenderPassDescriptor {
                label: Some("torch_atlas_page"),
                color_attachments: &[],
                depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
                    view,
                    depth_ops: Some(Operations {
                        load: LoadOp::Load,
                        store: StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            for op in ops {
                let e = op.edge as f32;
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::tracked_render_pass_set_viewport(&mut pass, op.x as f32, op.y as f32, e, e, 0.0, 1.0);
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::tracked_render_pass_set_scissor_rect(&mut pass, op.x, op.y, op.edge, op.edge);
                match &op.work {
                    RectWork::Clear => {
                        <active_renderer::ActiveRenderer as ::renderer::Renderer>::tracked_render_pass_set_render_pipeline(&mut pass, clear);
                        <active_renderer::ActiveRenderer as ::renderer::Renderer>::tracked_render_pass_draw(&mut pass, 0..3, 0..1);
                    }
                    RectWork::Copy(i) => {
                        let Some((bind, _)) = &draw.copy_bind else {
                            continue;
                        };
                        <active_renderer::ActiveRenderer as ::renderer::Renderer>::tracked_render_pass_set_render_pipeline(&mut pass, copy);
                        <active_renderer::ActiveRenderer as ::renderer::Renderer>::tracked_render_pass_set_bind_group(&mut pass, 0, bind, &[]);
                        <active_renderer::ActiveRenderer as ::renderer::Renderer>::tracked_render_pass_draw(&mut pass, 0..3, *i..*i + 1);
                    }
                    RectWork::Draws(draws) => {
                        let Some(bind) = &draw.mat_bind else {
                            continue;
                        };
                        <active_renderer::ActiveRenderer as ::renderer::Renderer>::tracked_render_pass_set_bind_group(&mut pass, 0, bind, &[]);
                        for d in draws {
                            draw_caster(&mut pass, d, meshes, allocator, pipes, pipeline_cache);
                        }
                    }
                }
            }
        }
        // The recorded passes certify their cubes; a replaced cube's squares go back.
        let mut st = world.resource::<TorchAtlasState>().0.lock().unwrap();
        for &slot in &draw.commits {
            let Some((cube, rev, origin)) = st.slots[slot].pending.take() else {
                continue;
            };
            if let Some(old) = st.slots[slot].cube.filter(|old| *old != cube) {
                st.atlas.free_cube(old);
            }
            st.slots[slot] = SlotAtlas {
                rev: Some(rev),
                origin: Some(origin),
                cube: Some(cube),
                pending: None,
            };
        }
        Ok(())
    }
}

/// Record one caster draw: its mesh's buffers, the pipeline for its vertex layout, and each index
/// range (all of the mesh when none are given) with the draw's matrix as the instance.
fn draw_caster<'a>(
    pass: &mut bevy::render::render_phase::TrackedRenderPass<'a>,
    d: &TorchDraw,
    meshes: &'a RenderAssets<RenderMesh>,
    allocator: &'a MeshAllocator,
    pipes: &TorchPipelines,
    pipeline_cache: &'a PipelineCache,
) {
    let Some(mesh) = <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_assets_get(
        meshes, d.mesh,
    ) else {
        return;
    };
    let RenderMeshBufferInfo::Indexed {
        index_format,
        count,
    } = mesh.buffer_info
    else {
        return;
    };
    if count == 0 {
        return;
    }
    let (Some(key), Some(v), Some(i)) = (
        caster_layout(mesh),
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::mesh_allocator_mesh_vertex_slice(
            allocator, &d.mesh,
        ),
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::mesh_allocator_mesh_index_slice(
            allocator, &d.mesh,
        ),
    ) else {
        return;
    };
    let Some(pipeline) = pipes.get(key, pipeline_cache) else {
        return;
    };
    <active_renderer::ActiveRenderer as ::renderer::Renderer>::tracked_render_pass_set_render_pipeline(&mut *pass, pipeline);
    <active_renderer::ActiveRenderer as ::renderer::Renderer>::tracked_render_pass_set_vertex_buffer(&mut *pass, 0, <active_renderer::ActiveRenderer as ::renderer::Renderer>::buffer_slice(v.buffer, ..));
    <active_renderer::ActiveRenderer as ::renderer::Renderer>::tracked_render_pass_set_index_buffer(
        &mut *pass,
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::buffer_slice(i.buffer, ..),
        index_format,
    );
    let base = i32::try_from(v.range.start).unwrap_or(0);
    let instance = d.mat..d.mat + 1;
    if d.ranges.is_empty() {
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::tracked_render_pass_draw_indexed(
            &mut *pass,
            i.range.clone(),
            base,
            instance,
        );
    } else {
        for r in &d.ranges {
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::tracked_render_pass_draw_indexed(&mut *pass, (i.range.start + r.start)..(i.range.start + r.end),
                base,
                instance.clone(),
            );
        }
    }
}
/// Wire the ALWAYS-ON half (MONKEY, Phase 3A): the extract plugins for the shared image + table
/// (so the render world can look up the `GpuImage` and write the buffer), and the per-frame table
/// upload. Registered by the asset foundation next to the shared light buffer — NOT gated on the
/// retained pass (`static_gx::enabled`), because every model material binds these whether or not
/// static_gx draws. With the depth node off the table reads count 0 and the image stays at its
/// zero-initialised (= reverse-Z far ⇒ unshadowed) contents, so entities simply receive no shadow.
pub(crate) fn register_shared(app: &mut App) {
    app.add_plugins((
        ExtractResourcePlugin::<TorchDepthImage>::default(),
        ExtractResourcePlugin::<SharedTorchBuffer>::default(),
    ))
    .init_resource::<TorchDepthWanted>()
    // `Last`, where the app lane publishes the flag: the resize is extracted the frame it is asked.
    .add_systems(
        Last,
        size_torch_depth.run_if(resource_changed::<TorchDepthWanted>),
    );
    if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
        render_app.add_systems(
            Render,
            upload_torch_table.in_set(RenderSystems::PrepareResources),
        );
    }
}

/// Wire the render half: the persistent targets (RenderStartup), the per-frame view bind groups, and
/// the depth node between the prepass and the main opaque pass.
pub(super) fn build(app: &mut App) {
    // MODERN (lighting, step B2): the terrain cells the cubes draw, kept and extracted on change.
    app.add_plugins(ExtractResourcePlugin::<TorchTerrainCasters>::default())
        .init_resource::<TorchTerrainCasters>()
        .add_systems(Last, super::torch_casters::collect_terrain_casters);
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
        return;
    };
    <active_renderer::ActiveRenderer as ::renderer::Renderer>::sub_app_add_render_graph_edges(
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::sub_app_add_render_graph_node::<
            _,
            ViewNodeRunner<TorchDepthNode>,
        >(
            &mut *render_app
                .init_resource::<TorchLayerViews>()
                .init_resource::<TorchAtlasState>()
                .init_resource::<TorchTablePacked>()
                .init_resource::<TorchDepthDraw>()
                .add_systems(RenderStartup, init_torch_depth)
                .add_systems(
                    Render,
                    // MONKEY (static torch cache): ready/dynamic masks must be final before BOTH
                    // the shared storage upload and static_gx's PrepareBindGroups uniform pack.
                    prepare_torch_depth
                        .in_set(RenderSystems::PrepareResources)
                        .before(upload_torch_table),
                ),
            Core3d,
            TorchDepthLabel,
        ),
        Core3d,
        // After all prepasses complete, before the main opaque pass — so the depth maps are
        // ready when `StaticGxNode` (between opaque and transparent) samples them.
        (
            Node3d::EndPrepasses,
            TorchDepthLabel,
            Node3d::MainOpaquePass,
        ),
    );
}

// MONKEY (static torch cache): planning does not commit residency. A missing upload cannot
// certify an empty map, and the two-rebuild budget also covers GPU texture recreation.
//
// MONKEY (moving fixture): `moving_mask`'s slots draw from a SEPARATE budget of
// [`TORCH_MOVING_MAX`], and they draw from it first. Two reasons it cannot be one shared budget:
// a moving slot asks for a rebuild EVERY frame (its mesh id changes every frame by construction),
// so sharing would let two moving fixtures own the budget forever and freeze every resident room's
// static map at whatever it last held; and a deferred moving rebuild is not a stale map but a
// wrong one — the table republishes its six projections from the live fixture position each frame
// while the depth still holds the old one, i.e. a shadow drawn from where the light no longer is.
fn torch_cache_plan<T: Copy + Eq>(
    cached: &[Option<T>],
    requested: &[Option<T>],
    dynamic_mask: SlotMask,
    moving_mask: SlotMask,
    same_origin: SlotMask,
    mut mesh_ready: impl FnMut(usize, T) -> bool,
) -> (SlotMask, SlotMask, SlotMask) {
    let (mut ready, mut rebuild): (SlotMask, SlotMask) = (0, 0);
    let mut budget = STATIC_REBUILDS_PER_FRAME;
    let mut moving_budget = TORCH_MOVING_MAX;
    for (i, requested) in requested.iter().take(MAX_TORCH_MAPS).enumerate() {
        let Some(id) = *requested else { continue };
        let moving = moving_mask & (1 << i) != 0;
        // MONKEY (moving fixture): a live slot MUTATES its caster mesh in place and keeps its asset
        // id (an asset added this frame would not be certified resident until the next one, and the
        // slot would lose its ready bit — a zero weight — on every frame its fixture moved). So the
        // usual "same id ⇒ the cached depth is still good" shortcut is exactly wrong here: the id
        // is the same and the CONTENTS are a frame old. A live slot always takes the rebuild path.
        if !moving && cached[i] == Some(id) {
            ready |= 1 << i;
            continue;
        }
        let lane = if moving {
            &mut moving_budget
        } else {
            &mut budget
        };
        if *lane > 0 && mesh_ready(i, id) {
            *lane -= 1;
            rebuild |= 1 << i;
            ready |= 1 << i;
        } else if !moving && cached[i].is_some() && same_origin & (1 << i) != 0 {
            // MODERN (lighting, step B): the new caster mesh is still uploading (or waits for the
            // budget), but this slot already holds a cube rendered from this very origin: keep it.
            // A frame-old caster set is a correct shadow; a zero weight is a light leak.
            ready |= 1 << i;
        }
    }
    // MONKEY (live bank rank): remove unready holes BEFORE ranking, exactly as table.count.z
    // does. Bound even malformed resource masks to eight cubes so no copy can escape the bank.
    let eligible = dynamic_mask & ready;
    let dynamic = (0..MAX_TORCH_MAPS).fold(0, |mask, slot| {
        if eligible & (1 << slot) != 0
            && TorchShadowViews::live_rank(eligible, slot) < MAX_TORCH_DYNAMIC
        {
            mask | (1 << slot)
        } else {
            mask
        }
    });
    (ready, rebuild, dynamic)
}

impl super::StaticGx {
    /// MONKEY (torch lane perf): a CHEAP stamp of "has the retained scene changed at all" —
    /// O(regions) — the gate the world-shadow lane re-gathers on.
    ///
    /// It folds each region's own `last_change` frame together with its population, which between
    /// them cover every way the source set of ANY fixture can move: an item is only ever pushed
    /// (`push_item` stamps `last_change`) or dropped (`release_owner` stamps it and changes the
    /// count), and a whole region arriving or being culled changes the fold because the region set
    /// itself is folded. Order-independent, so `HashMap` iteration order is invisible. A baker's
    /// in-place SORT of a region's items is deliberately not covered and does not need to be: the
    /// geometry key it guards is an order-independent sum too.
    ///
    /// This is a GATE, not a key: the world-shadow lane skips its gather while it is unchanged.
    pub fn torch_residency_generation(&self) -> u64 {
        let mut sum = 0u64;
        for cell in self
            .cells
            .values()
            .chain(self.wmos.values())
            .chain(self.props.values())
        {
            let mut hash = std::collections::hash_map::DefaultHasher::new();
            cell.last_change.hash(&mut hash);
            cell.items.len().hash(&mut hash);
            sum = sum.wrapping_add(hash.finish());
        }
        sum
    }
}

/// MONKEY (torch owner exclusion): EMITTER-OWNER EXCLUSION — is this item the fixture's own body?
///
/// Three tests, cheapest and most exact first. Only the first is IDENTITY; the other two are the
/// fallback for a light whose owner could not be plumbed (a server-placed GameObject fire, a light
/// whose placement tag has not landed yet) and for one whose own model is split across placements.
///
///  1. OWNERSHIP. `owner` names a placement and this item belongs to it — see [`LightOwner`]. This
///     is the case the lantern-on-a-post and the tall wall torch need: their bounds reach the
///     ground, so no proximity rule of any radius could have found them.
///  2. CONTAINMENT of the FLAME. The item's own bounds hold the light position (padded by
///     [`TORCH_SELF_PAD`]) and the item is FIXTURE-SIZED ([`TORCH_SELF_MAX_EXTENT`]). A lamp
///     housing contains its own flame; a crate a yard and a half away does not. The size cap is
///     load-bearing, not tidiness — see the constant.
///  3. The DEGENERATE case: the item's whole bounding sphere lies within [`TORCH_SELF_TINY`] of the
///     flame, i.e. it is a flame card or a helper sitting on top of the light and can cast nothing
///     but self-shadow. This is all that survives of the old 2.5-yd proximity rule.
///
/// An item with no bounds is never excluded by 2 or 3: the failure direction of a heuristic here
/// must be "keeps a caster", not "loses a wall".
pub(super) fn torch_object_is_emitter(
    object: &WorldObject,
    transform: &Transform,
    local_aabb: Option<&bevy::camera::primitives::Aabb>,
    center: Vec3,
    owner: Option<LightOwner>,
) -> bool {
    if owner.is_some_and(|o| o.owns(object)) {
        return true;
    }
    local_aabb.is_some_and(|aabb| {
        let (c, h) = (Vec3::from(aabb.center), Vec3::from(aabb.half_extents));
        torch_bound_contains(transform, c, h, center)
            || torch_bound_contained(transform, c, h, center, TORCH_SELF_TINY)
    })
}

/// MONKEY (torch owner exclusion): does this bound CONTAIN the flame? Tested in MODEL space (the
/// inverse transform), so a rotated lamp post is measured against its own box rather than against
/// the circumsphere a world-space test would have to use — the difference between "the lantern
/// housing" and "a 3-yd ball centred on the lantern" that would swallow the porch it hangs from.
/// The size cap is applied FIRST and on the cheap sphere radius, so the inverse is only ever paid
/// by the handful of fixture-sized items standing at a flame.
///
/// `pub` and taking an `Affine3A` because BOTH caster lanes need the identical rule and they hold
/// their pose in different shapes: the retained lane has a `Transform`, the entity lane a
/// `GlobalTransform`. Two copies of a heuristic that decides "does this cast" would drift.
pub fn torch_flame_inside_bounds(
    world_from_local: Affine3A,
    local_center: Vec3,
    half_extents: Vec3,
    light: Vec3,
) -> bool {
    let m = world_from_local.matrix3;
    // The basis columns' lengths ARE the scale, whatever rotation is folded in with them.
    let scale = Vec3::new(m.x_axis.length(), m.y_axis.length(), m.z_axis.length());
    if (half_extents * scale).length() > TORCH_SELF_MAX_EXTENT {
        return false;
    }
    let local = world_from_local.inverse().transform_point3(light);
    // A world-space pad has to be expressed in model units, hence the divide; the floor keeps a
    // degenerate (zero-scale) placement from producing an infinite pad that contains the world.
    let pad = Vec3::splat(TORCH_SELF_PAD) / scale.max(Vec3::splat(1e-4));
    (local - local_center).abs().cmple(half_extents + pad).all()
}

/// The retained lane's shape of [`torch_flame_inside_bounds`].
fn torch_bound_contains(
    transform: &Transform,
    local_center: Vec3,
    half_extents: Vec3,
    light: Vec3,
) -> bool {
    torch_flame_inside_bounds(
        transform.compute_affine(),
        local_center,
        half_extents,
        light,
    )
}

/// The proximity half of [`torch_object_is_emitter`], split out exactly as `bound_in_range`
/// is: the transformed bounding sphere lies WHOLLY inside `radius` of the fixture. `radius <= 0`
/// contains nothing.
fn torch_bound_contained(
    transform: &Transform,
    local_center: Vec3,
    half_extents: Vec3,
    center: Vec3,
    radius: f32,
) -> bool {
    if radius <= 0.0 {
        return false;
    }
    let origin = transform.transform_point(local_center);
    let r = (half_extents * transform.scale.abs()).length();
    origin.distance(center) + r <= radius
}

pub(super) fn bound_in_range(
    transform: &Transform,
    local_center: Vec3,
    half_extents: Vec3,
    center: Vec3,
    reach: f32,
) -> bool {
    let origin = transform.transform_point(local_center);
    let radius = (half_extents * transform.scale.abs()).length();
    origin.distance_squared(center) <= (reach + radius) * (reach + radius)
}

#[cfg(test)]
mod tests {
    use super::*;

    // MONKEY (static torch cache): unchanged owners do no work; replacement, streaming,
    // absent uploads, sparse holes and texture recreation cannot certify stale depth.
    #[test]
    fn cache_plan_reuses_and_limits_rebuilds() {
        let cached = [Some(10), Some(11), None, Some(13)];
        assert_eq!(
            torch_cache_plan(&cached, &cached, 0xf, 0, 0, |_, _| false),
            (0b1011, 0, 0b1011)
        );
        let requested = [Some(20), Some(11), Some(12), Some(23)];
        assert_eq!(
            torch_cache_plan(&cached, &requested, 0xf, 0, 0, |_, _| true),
            (0b1111, 0b1101, 0b1111)
        );
        assert_eq!(
            torch_cache_plan(&cached, &requested, 0xf, 0, 0, |_, id| id == 23),
            (0b1010, 0b1000, 0b1010)
        );
        assert_eq!(
            torch_cache_plan(&cached, &[None, Some(11)], 0xf, 0, 0, |_, _| true),
            (0b10, 0, 0b10)
        );
        // MODERN (lighting, step B2): the settled budget is `STATIC_REBUILDS_PER_FRAME` (4).
        let six = [Some(1), Some(2), Some(3), Some(4), Some(5), Some(6)];
        assert_eq!(
            torch_cache_plan(&[None; 6], &six, 0, 0, 0, |_, _| true),
            (0b1111, 0b1111, 0)
        );
    }

    // MODERN (lighting, step B): a settled slot whose new caster mesh is not resident yet keeps
    // the cube it already rendered from the same origin — never a zero-weight frame. A slot with
    // no cube, or a cube from another origin (a reassigned slot), still waits.
    #[test]
    fn a_settled_rebuild_keeps_its_old_cube_until_the_new_one_lands() {
        let cached = [Some(10), Some(11), None];
        let requested = [Some(20), Some(21), Some(22)];
        let (ready, rebuild, _) = torch_cache_plan(&cached, &requested, 0, 0, 0b111, |_, _| false);
        assert_eq!((ready, rebuild), (0b011, 0), "same origin: keep showing");
        let (ready, _, _) = torch_cache_plan(&cached, &requested, 0, 0, 0b010, |_, _| false);
        assert_eq!(ready, 0b010, "slot 0's cube is from another origin");
        let (ready, _, _) = torch_cache_plan(&cached, &requested, 0, 0b001, 0b011, |_, _| false);
        assert_eq!(ready, 0b010, "a moving slot never shows a stale map");
    }

    // MONKEY (moving fixture): a moving slot rebuilds out of its OWN budget, so two moving
    // fixtures cannot consume the resident slots' own - the failure that would freeze a room's
    // static shadows for as long as a pet walked around in it.
    #[test]
    fn moving_slots_rebuild_on_a_separate_budget() {
        let cached = [None; 6];
        let requested = [Some(1), Some(2), Some(3), Some(4), Some(5), Some(6)];
        // No moving slots: the settled ceiling (`STATIC_REBUILDS_PER_FRAME`, 4).
        assert_eq!(
            torch_cache_plan(&cached, &requested, 0, 0, 0, |_, _| true).1,
            0b001111
        );
        // Slots 0 and 1 moving: they take the moving budget and slots 2..5 still get the static one.
        assert_eq!(
            torch_cache_plan(&cached, &requested, 0, 0b000011, 0, |_, _| true).1,
            0b111111
        );
        // Three moving: the third waits (it fast-fades app-side rather than showing a wrong map).
        assert_eq!(
            torch_cache_plan(&cached, &requested, 0, 0b000111, 0, |_, _| true).1,
            0b111011
        );
    }

    #[test]
    fn count_y_packs_the_soft_scale() {
        for (soft, pct) in [(1.5f32, 150u32), (3.0, 300), (0.5, 50), (0.0, 100)] {
            assert_eq!(pack_soft(soft), pct, "soft {soft}");
        }
    }

    // MODERN (lighting, step B): a light finds its slot by entity, and only inside the live count.
    #[test]
    fn a_light_finds_its_own_slot() {
        let a = Entity::from_raw_u32(7).unwrap();
        let b = Entity::from_raw_u32(9).unwrap();
        let mut views = TorchShadowViews {
            count: 3,
            ..Default::default()
        };
        views.fixtures[2] = Some(a);
        views.fixtures[5] = Some(b);
        assert_eq!(views.slot_of(a), Some(2));
        assert_eq!(views.slot_of(b), None, "past the high-water mark");
    }

    #[test]
    fn live_bank_rank_matches_count_one_bits() {
        // MONKEY (live bank rank): independently enumerate lower set bits, including holes, the
        // last slot and eight sparse overlays; every live square must fit the live page.
        let top: SlotMask = 1 << (MAX_TORCH_MAPS - 1);
        for mask in [0, 1, top, top | 0x8085, 0xaaaa << 60, 0xff] {
            for slot in 0..MAX_TORCH_MAPS {
                let expected = (0..slot).filter(|bit| mask & (1 << bit) != 0).count();
                let rank = TorchShadowViews::live_rank(mask, slot);
                assert_eq!(rank, expected, "mask {mask:#x}, slot {slot}");
            }
        }
        for rank in 0..MAX_TORCH_DYNAMIC {
            for face in 0..CUBE_FACES {
                let (x, y) = live_square(rank, face);
                assert!(x + LIVE_FACE <= ATLAS_PAGE && y + LIVE_FACE <= ATLAS_PAGE);
            }
        }
        let cached = vec![Some(1); MAX_TORCH_MAPS];
        let (_, _, capped) = torch_cache_plan(&cached, &cached, SlotMask::MAX, 0, 0, |_, _| false);
        assert_eq!(capped, 0xff);
        let mut requested = cached.clone();
        requested[0] = None;
        let (_, _, dynamic) = torch_cache_plan(&cached, &requested, top | 1, 0, 0, |_, _| false);
        assert_eq!(dynamic, top, "an unready hole is not ranked");
        assert_eq!(TorchShadowViews::live_rank(dynamic, MAX_TORCH_MAPS - 1), 0);
    }

    #[test]
    fn torch_bounds_include_remote_building_batches() {
        let transform = Transform::from_xyz(200.0, 0.0, 0.0).with_scale(Vec3::splat(2.0));
        assert!(bound_in_range(
            &transform,
            Vec3::new(-100.0, 0.0, 0.0),
            Vec3::splat(10.0),
            Vec3::ZERO,
            48.0
        ));
        assert!(!bound_in_range(
            &transform,
            Vec3::ZERO,
            Vec3::splat(10.0),
            Vec3::ZERO,
            48.0
        ));
    }

    // MODERN (lighting, step B2): protect uniform/storage byte agreement with the receivers.
    #[test]
    fn torch_table_layout() {
        assert_eq!(std::mem::size_of::<TorchTable>(), 6160);
        assert_eq!(std::mem::offset_of!(TorchTable, cubes), 16);
        assert_eq!(std::mem::size_of::<TorchLightRec>(), 48);
        assert_eq!(std::mem::offset_of!(TorchLightRec, a), 16);
        assert_eq!(std::mem::offset_of!(TorchLightRec, b), 32);
        assert_eq!(MAX_TORCH_DYNAMIC, 8);
        // Live squares: rank ≤ 7, so `b.w` ≤ 8; static faces pack 7+7 bits plus the page.
        assert!(u64::from(ATLAS_PAGE / super::super::torch_atlas::ATLAS_UNIT) <= 128);
    }

    // MONKEY (outdoor torch shadows): EMITTER-OWNER EXCLUSION. A campfire's own logs must leave
    // its caster gather (they are the nearest occluder on all six faces and would black out the
    // fire's own pool); a crate beside it must not. The test is CONTAINMENT of the whole bounding
    // sphere, so "near the fire" is not enough to be excluded — which is what keeps a long wall or
    // a fence that merely passes the fire casting normally.
    #[test]
    fn only_the_fire_s_own_body_leaves_its_caster_gather() {
        let excluded = |x: f32, half: f32, radius: f32| {
            torch_bound_contained(
                &Transform::from_xyz(x, 0.0, 0.0),
                Vec3::ZERO,
                Vec3::splat(half),
                Vec3::ZERO,
                radius,
            )
        };
        // The campfire prop itself: centred on the flame, ~1 yd across.
        assert!(excluded(0.2, 0.5, 2.5));
        // A crate two yards off: its centre is inside 2.5, its sphere is not.
        assert!(!excluded(2.0, 0.6, 2.5));
        // A wall passing right by the fire: a huge sphere, never contained.
        assert!(!excluded(0.0, 30.0, 2.5));
        // The INTERIOR lane passes 0 and excludes nothing at all - its gather is untouched.
        assert!(!excluded(0.0, 0.1, 0.0));
        // Scale is applied to the extents, exactly as `bound_in_range` applies it.
        let scaled = Transform::from_xyz(0.0, 0.0, 0.0).with_scale(Vec3::splat(4.0));
        assert!(!torch_bound_contained(
            &scaled,
            Vec3::ZERO,
            Vec3::splat(0.5),
            Vec3::ZERO,
            2.5
        ));
    }

    // MONKEY (torch owner exclusion): the IDENTITY key. Both caster lanes have to agree on it while
    // holding the placement identity in two different shapes — the retained `GxItem` owns an `Arc`,
    // the entity path's parts own a CLONE — so the comparison must be by CONTENT, never by pointer.
    // And WMO props all share their building's uniqueId, which is why the model path is in the key:
    // without it a candelabra's light would drop every barrel and chair in the building.
    #[test]
    fn a_light_owner_names_one_placement_by_content() {
        let lantern = WorldObject {
            kind: ModelKind::Doodad,
            label: "world/generic/lantern01.m2".into(),
            id: 4242,
            detail: "emitters: 1".into(),
        };
        let owner = LightOwner::placement(&lantern);
        // The entity lane's CLONE of the same identity still matches (a pointer key would not).
        assert!(owner.owns(&lantern.clone()));
        // Same building, different prop model — a WMO prop shares its building's uniqueId.
        let barrel = WorldObject {
            label: "world/generic/barrel01.m2".into(),
            ..lantern.clone()
        };
        assert!(!owner.owns(&barrel));
        // Same model, different placement: the lantern down the street still casts.
        let other = WorldObject {
            id: 4243,
            ..lantern.clone()
        };
        assert!(!owner.owns(&other));
        // The BUILDING itself is a different subsystem, so a prop light can never delete its shell.
        let building = WorldObject {
            kind: ModelKind::Wmo,
            ..lantern.clone()
        };
        assert!(!owner.owns(&building));
        // An entity-hosted light names a frame, and never claims a placement by accident.
        assert!(!LightOwner::Instance(Entity::from_raw_u32(7).unwrap()).owns(&lantern));
        assert_eq!(owner.instance(), None);
    }

    // MONKEY (torch owner exclusion): the CONTAINMENT fallback, for a light whose owner could not
    // be plumbed. The housing that holds the flame is excluded; the crate beside it is not; and —
    // the rule that keeps the shipped interior lane intact — a room-sized batch is never excluded
    // however deep inside it the candle sits.
    #[test]
    fn only_a_fixture_sized_bound_may_contain_its_own_flame() {
        let at = |x: f32, y: f32| Transform::from_xyz(x, y, 0.0);
        // A lantern housing 3 yd up a post: the placement's box runs from the ground to the lamp,
        // so its CENTRE is 1.5 yd below the flame and no proximity rule of any radius finds it —
        // the exact case `TORCH_EXT_SELF_EXCLUDE = 2.5` could not exclude.
        let post = Vec3::new(0.0, 1.5, 0.0);
        let post_half = Vec3::new(0.4, 1.6, 0.4);
        let flame = Vec3::new(0.0, 3.0, 0.0);
        assert!(torch_bound_contains(&at(0.0, 0.0), post, post_half, flame));
        assert!(
            !torch_bound_contained(&at(0.0, 0.0), post, post_half, flame, TORCH_SELF_TINY),
            "the retired proximity rule never saw it"
        );
        // The crate 1.5 yd away keeps casting — that shadow is the whole point of the feature.
        assert!(!torch_bound_contains(
            &at(1.5, 0.3),
            Vec3::ZERO,
            Vec3::splat(0.5),
            flame
        ));
        // A room-sized wall batch holds the candle but is NOT fixture-sized: excluding it would
        // delete the room's shadows and leak the candle through its own walls.
        assert!(!torch_bound_contains(
            &at(0.0, 0.0),
            Vec3::ZERO,
            Vec3::splat(20.0),
            flame
        ));
        assert!(
            !torch_bound_contains(
                &at(0.0, 0.0),
                Vec3::ZERO,
                Vec3::splat(TORCH_SELF_MAX_EXTENT),
                flame
            ),
            "at the cap, still a building"
        );
        // The pad reaches a flame sitting just proud of its housing, and stops well short of the
        // next prop along.
        let head = Vec3::new(0.0, 0.0, 0.0);
        let head_half = Vec3::splat(0.25);
        assert!(torch_bound_contains(
            &at(0.0, 0.0),
            head,
            head_half,
            Vec3::new(0.0, 0.5, 0.0)
        ));
        assert!(!torch_bound_contains(
            &at(0.0, 0.0),
            head,
            head_half,
            Vec3::new(0.0, 0.9, 0.0)
        ));
        // Scale applies to the box AND to the pad (a world-space pad in model units).
        let big = Transform::from_xyz(0.0, 0.0, 0.0).with_scale(Vec3::splat(4.0));
        assert!(torch_bound_contains(
            &big,
            Vec3::ZERO,
            Vec3::splat(0.3),
            Vec3::new(0.0, 1.2, 0.0)
        ));
        assert!(
            !torch_bound_contains(&big, Vec3::ZERO, Vec3::splat(2.0), Vec3::ZERO),
            "scaled past the fixture cap"
        );
        // A rotated post is tested against its own box, not its circumsphere.
        let spun = Transform::from_xyz(0.0, 0.0, 0.0)
            .with_rotation(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2));
        assert!(torch_bound_contains(
            &spun,
            Vec3::new(0.0, 1.5, 2.0),
            post_half,
            Vec3::new(2.0, 3.0, 0.0)
        ));
        assert!(!torch_bound_contains(
            &spun,
            Vec3::new(0.0, 1.5, 2.0),
            post_half,
            flame
        ));
    }
}
