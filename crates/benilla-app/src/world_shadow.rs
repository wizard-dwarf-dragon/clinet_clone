//! The WORLD shadow lane — a thin plug-in on top of [`super::shadow_core`], equal to and independent
//! of [`super::character_shadow`].
//!
//! It owns the shadows cast by the WORLD: the retained `static_gx` geometry (trees + buildings, cast
//! solid), the alpha-tested foliage (leaf canopies, one caster per leaf texture), and the per-frame
//! ENTITY-resident environment (gameobjects, distance-faded doodads, WMO props). When `worldShadows`
//! is on it declares demand to the shared rig and, while the rig is live, builds those casters using
//! the rig's shared material + per-frame facts ([`ShadowFrame`]). Remove this module + its plugin registration + the `worldShadows` cvar and the character
//! lane is untouched.
//!
//! Cadence: the static world doesn't move, so its solid + cutout casters rebuild only on camera
//! drift ([`STATIC_REBUILD_STEP`]) and when the casters within reach change; the
//! environment-entity caster (doodads fade in/out, gameobjects spawn) is collected at
//! `worldShadowRate`.
//!
//! A static rebuild is 350k triangles in a city: 5-9 ms of vertex work. While the view is settled
//! it runs on a task from a main-thread snapshot ([`StaticGx::shadow_sources`]) and lands a frame
//! or two later; under the loading cover and in a capture it runs inline, so a still is built from
//! the scene it shows.

use bevy::asset::AssetId;
use bevy::camera::visibility::NoFrustumCulling;
use bevy::camera::visibility::Visibility;
use bevy::image::Image;
use bevy::light::NotShadowReceiver;
use bevy::mesh::Indices;
use bevy::mesh::Mesh;
use bevy::pbr::Material;
use bevy::pbr::MaterialPipeline;
use bevy::pbr::MaterialPlugin;
use bevy::pbr::MeshMaterial3d;
use bevy::platform::collections::HashSet;
use bevy::prelude::Mesh3d;
use bevy::prelude::*;
use bevy::reflect::TypePath;
use bevy::render::render_resource::AsBindGroup;
use bevy::render::render_resource::RenderPipelineDescriptor;
use bevy::render::render_resource::SpecializedMeshPipelineError;
use bevy::shader::ShaderRef;
use bevy::tasks::futures_lite::future;
use bevy::tasks::{block_on, AsyncComputeTaskPool, Task};

use benilla_assets::materials::WowModelMaterial;
use benilla_world::billboard::BillboardCard;
use benilla_world::interact::PickMesh;
use benilla_world::model_render::{ModelPart, ShadowOccluder};
use benilla_world::rig_palette::{RigPalettes, RigPart, RigSkin};
use benilla_world::static_gx::{ShadowCasters, StaticGx};
use benilla_world::terrain_stream::ViewFocus;

use crate::shadow_core::{
    collect_entity_geometry, empty_cutout_mesh, empty_shadow_mesh, restore_mesh_buffers,
    shadow_trace, spawn_solid_caster, take_mesh_buffers, RebuildRate, ShadowCaster, ShadowDemand,
    ShadowFrame, ShadowSet, PLAYER_SHADOW_LAYER, STATIC_REBUILD_STEP,
};
use crate::video::VideoConfig;

pub(crate) struct WorldShadowPlugin;

impl Plugin for WorldShadowPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(MaterialPlugin::<CutoutShadowCasterMaterial>::default())
            // GFX (anisotropic): this material reuses the forward pass's own leaf handle, which is
            // a policy-governed texture, so its bind group has to be rebuilt when `trilinear` or
            // `anisotropic` moves — see `benilla_world::tex_filter_live::invalidate_materials`.
            // Without it the live refresh re-sampled the leaf sheet, the forward pass picked the
            // new sampler up and the shadow pass did not: a dapple of stale tree shadow on an
            // otherwise correct road, 6.7% of an Elwynn vista, measured.
            .add_systems(
                Last,
                benilla_world::tex_filter_live::invalidate_materials::<CutoutShadowCasterMaterial>,
            )
            .init_resource::<WorldLane>()
            // MONKEY (followups): refresh the static caster cache when streamed geometry arrives.
            // This used to live in the volumetric-fog plugin and so only ran with that cvar on.
            .add_systems(Last, refresh_streamed_shadows.before(ShadowSet::Lanes))
            .add_systems(Last, update_world_shadows.in_set(ShadowSet::Lanes));
        // The leaf sheet this material binds is one of the retained pass's pooled textures: bound
        // after the pool has taken it, the bind group holds the layer and not the upload beside it.
        // The world runs that step ahead of the model material's prepare, so this one follows the
        // model material's and is behind the pool with it.
        if let Some(render_app) = app.get_sub_app_mut(bevy::render::RenderApp) {
            use bevy::render::erased_render_asset::prepare_erased_assets;
            render_app.configure_sets(
                bevy::render::Render,
                AfterModelMaterial
                    .after(prepare_erased_assets::<MeshMaterial3d<WowModelMaterial>>)
                    .before(prepare_erased_assets::<MeshMaterial3d<CutoutShadowCasterMaterial>>),
            );
        }
    }
}

/// Holds nothing: a system's own set cannot be configured, and an empty set between two carries
/// the order from the one to the other.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
struct AfterModelMaterial;

/// How often a settled view asks whether a residency change touched its casters. A tile arriving
/// moves the generation on every frame of its arrival, and the question is a walk of every
/// resident batch; a tree that streams in within reach casts this much later at worst.
const RESIDENCY_CHECK_SECS: f32 = 0.25;

/// MONKEY (followups): the static caster rebuilds on 16 yd of camera drift, so a standing camera
/// never picks up trees and doodads that stream in later. Flag it whenever the retained scene's
/// residency changes, while world shadows are on (inert with them off); the lane
/// then asks whether any of the change was within reach ([`WorldLane::residency_dirty`]).
fn refresh_streamed_shadows(
    video: Res<VideoConfig>,
    gx: Option<Res<StaticGx>>,
    mut lane: ResMut<WorldLane>,
    mut seen: Local<Option<u64>>,
) {
    if !video.world_shadows {
        *seen = None;
        return;
    }
    let Some(gx) = gx else { return };
    let generation = gx.torch_residency_generation();
    if *seen != Some(generation) {
        lane.residency_dirty = true;
        *seen = Some(generation);
    }
}

// The calls Bevy's `AsBindGroup` derive writes are Bevy's own; only they may skip the rule.
#[allow(clippy::disallowed_methods)]
mod cutout_shadow_caster_material {
    use super::*;

    /// The alpha-tested twin of [`ShadowCasterMaterial`]: same invisible-in-forward proxy, but its
    /// prepass fragment samples a leaf sheet and discards transparent texels so cutout FOLIAGE casts a
    /// leaf-shaped silhouette instead of the solid box a positions-only proxy throws. One instance per
    /// distinct leaf texture. `AlphaMode::Mask` sets Bevy's `MAY_DISCARD` key and the EXPLICIT
    /// `prepass_fragment_shader` makes the otherwise depth-only directional-shadow pass run a fragment —
    /// the exact pair Bevy's prepass specializer requires to alpha-test in the shadow map.
    #[derive(Asset, AsBindGroup, TypePath, Debug, Clone)]
    // MONKEY (leftovers): crate-visible for the pipe_warm menagerie.
    pub(crate) struct CutoutShadowCasterMaterial {
        /// The leaf sheet, bound at material binding 0/1. Reusing the SAME image handle the forward pass
        /// draws makes the sampler inherit that image's clamp/repeat address mode, so the shadow
        /// silhouette matches the visible foliage (a cutout card's out-of-range UVs must clamp).
        #[texture(0)]
        #[sampler(1)]
        pub(crate) leaf: Handle<Image>,
    }
}
pub(crate) use cutout_shadow_caster_material::CutoutShadowCasterMaterial;

impl Material for CutoutShadowCasterMaterial {
    fn fragment_shader() -> ShaderRef {
        // Forward pass: still fully invisible — the shared proxy fragment discards every fragment.
        "embedded://benilla_app/shaders/shadow_caster.wgsl".into()
    }

    fn prepass_fragment_shader() -> ShaderRef {
        // EXPLICIT → the shadow pass runs this fragment for the MAY_DISCARD material and alpha-tests.
        "embedded://benilla_app/shaders/shadow_caster_cutout_prepass.wgsl".into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Mask(benilla_assets::materials::VANILLA_ALPHA_KEY_REF)
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &bevy::mesh::MeshVertexBufferLayoutRef,
        _key: bevy::pbr::MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        // Two-sided like the solid caster; applies to the shadow (prepass) pipeline too.
        descriptor.primitive.cull_mode = None;
        Ok(())
    }
}

/// One live alpha-tested foliage caster: its layer-31 entity, its per-texture mesh, and the material
/// carrying that one leaf sheet. Keyed by the leaf texture's `AssetId` so it persists across rebuilds.
struct CutoutCaster {
    entity: Entity,
    mesh: Handle<Mesh>,
    material: Handle<CutoutShadowCasterMaterial>,
}

/// The world lane's retained casters.
#[derive(Resource, Default)]
// MONKEY (volumetric fog, followups): the streamed-residency refresh invalidates the cache.
pub(crate) struct WorldLane {
    /// The cached static caster — the retained `static_gx` world (trees + buildings), rebuilt on drift.
    static_caster: Option<Entity>,
    static_mesh: Option<Handle<Mesh>>,
    static_rebuilt_at: Option<Vec3>,
    /// The reach and source key ([`StaticGx::shadow_source_key`]) the standing mesh was built at.
    static_reach: f32,
    static_key: u64,
    /// A rebuild on its way (see [`StaticBuild`]).
    static_build: Option<StaticBuild>,
    /// The retained scene's residency moved since the standing mesh was last compared with it.
    /// Most such moves are a tile landing at the streaming edge, far outside the shadow's reach,
    /// so the lane compares source keys rather than rebuilding on the flag.
    residency_dirty: bool,
    /// `Time::elapsed_secs` of the last such comparison ([`RESIDENCY_CHECK_SECS`]).
    residency_checked_at: f32,
    /// The alpha-tested foliage casters — one per distinct leaf texture.
    cutout: bevy::platform::collections::HashMap<AssetId<Image>, CutoutCaster>,
    /// The per-frame ENTITY-resident environment caster (gameobjects, faded doodads, WMO props).
    env_caster: Option<Entity>,
    env_mesh: Option<Handle<Mesh>>,
    env_traced: (u32, u32, u32),
    /// MONKEY (sun shadow perf): the `worldShadowRate` cadence gate on the ENVIRONMENT caster only.
    /// The static solid + cutout casters keep their own, much coarser cadence (16 yd camera drift).
    env_rate: RebuildRate,
}

/// A static-caster rebuild running off the main thread: where its sources were snapshotted, and
/// the casters it is building from them.
struct StaticBuild {
    at: Vec3,
    reach: f32,
    key: u64,
    task: Task<ShadowCasters>,
}

#[allow(clippy::too_many_arguments)]
#[allow(clippy::type_complexity)] // one Bevy system's full input set
fn update_world_shadows(
    video: Res<VideoConfig>,
    time: Res<Time>,
    mut demand: ResMut<ShadowDemand>,
    frame: Res<ShadowFrame>,
    mut lane: ResMut<WorldLane>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut cutout_materials: ResMut<Assets<CutoutShadowCasterMaterial>>,
    // The retained static world — `Option` because it exists only when the retained pass is armed.
    gx: Option<Res<StaticGx>>,
    parts: Query<
        (
            Entity,
            &PickMesh,
            &ModelPart,
            Option<&GlobalTransform>,
            Option<&RigPart>,
            &ShadowOccluder,
            Option<&MeshMaterial3d<WowModelMaterial>>,
        ),
        Without<BillboardCard>,
    >,
    rigs: Query<&RigSkin>,
    palettes: Res<RigPalettes>,
    focus: Res<ViewFocus>,
) {
    // Declare demand so the shared rig stays up while this lane is on (rig reads it next frame).
    demand.0 = demand.0 || video.world_shadows;
    // The lane is casting when the rig is live AND its cvar is on.
    let world_on = frame.active && video.world_shadows;

    if !world_on {
        teardown(&mut lane, &mut commands, &mut meshes, &mut cutout_materials);
        return;
    }
    let Some(material) = frame.material.clone() else {
        return;
    };

    // (1) The per-frame ENTITY-resident environment caster (opaque doodads/gameobjects/WMO props).
    if lane.env_caster.is_none() {
        let mesh = meshes.add(empty_shadow_mesh());
        let entity = spawn_solid_caster(&mut commands, mesh.clone(), material.clone());
        lane.env_caster = Some(entity);
        lane.env_mesh = Some(mesh);
        // A brand-new caster is an EMPTY mesh; make sure this frame fills it.
        lane.env_rate.reset();
    }
    // MONKEY (sun shadow perf): the `worldShadowRate` gate — the world lane's twin of the character
    // lane's. Only THIS caster is paced: the static solid + cutout casters below already rebuild on
    // 16 yd of camera drift and cost nothing on a standing frame. Skipping leaves the previous
    // environment proxy in place (the map is still rendered from it every frame), so the only
    // visible effect is a swinging lamp's or a fading doodad's shadow lagging by up to 1/rate s.
    //
    // Its own cvar rather than sharing `characterShadowRate`: this population barely moves, so it
    // tolerates a far lower rate than an animated crowd does, and a dial named for characters that
    // silently also governs the world is a trap for whoever reads this next.
    let env_due = lane
        .env_rate
        .due(time.elapsed_secs(), video.world_shadow_rate);
    if let Some(handle) = lane.env_mesh.clone().filter(|_| env_due) {
        if let Some(mesh) = meshes.get_mut(&handle) {
            let (mut positions, mut indices) = take_mesh_buffers(mesh);
            let (admitted, rejected) = collect_entity_geometry(
                &parts,
                &rigs,
                &palettes,
                false, // want_creatures (the character lane's job)
                true,  // want_environment
                frame.light_position,
                frame.entity_reach,
                frame.tall_reach,
                &mut positions,
                &mut indices,
                None,
            );
            let tris = (indices.len() / 3) as u32;
            restore_mesh_buffers(mesh, positions, indices);
            if shadow_trace() {
                let now = (tris, admitted, rejected);
                if lane.env_traced != now {
                    info!(
                        "shadow-trace: world-entity {} tris | env admitted {} / rejected {} (was {:?})",
                        tris, admitted, rejected, lane.env_traced
                    );
                    lane.env_traced = now;
                }
            }
        }
    }

    // (2) The cached static world (trees + buildings) + alpha-tested foliage — rebuilt on drift.
    let Some(gx) = gx.as_ref() else {
        return;
    };
    // Ensure the static SOLID caster.
    if lane.static_caster.is_none() {
        let mesh = meshes.add(empty_shadow_mesh());
        let entity = spawn_solid_caster(&mut commands, mesh.clone(), material);
        lane.static_caster = Some(entity);
        lane.static_mesh = Some(mesh);
        lane.static_rebuilt_at = None;
    }
    let paced = focus.paced();
    // A build that has finished lands; one overtaken by a loading cover is dropped, and the
    // inline build below answers for the scene as it now stands.
    if let Some(mut build) = lane.static_build.take() {
        if let Some(casters) = block_on(future::poll_once(&mut build.task)) {
            let facts = (build.at, build.reach, build.key);
            install_static(
                &mut lane,
                &mut commands,
                &mut meshes,
                &mut cutout_materials,
                casters,
                facts,
            );
        } else if paced {
            lane.static_build = Some(build);
            return;
        } else {
            // Whatever asked for it still wants it, and the gates below may not remember why.
            lane.static_rebuilt_at = None;
        }
    }
    let mut due = lane
        .static_rebuilt_at
        .is_none_or(|at| at.distance(frame.light_position) > STATIC_REBUILD_STEP);
    // Residency moved: did any of it move the casters this mesh was built from? A rebuild that is
    // due anyway leaves the flag standing, and the question is asked of the mesh it lands.
    let now = time.elapsed_secs();
    if !due
        && lane.residency_dirty
        && (!paced || (now - lane.residency_checked_at).abs() >= RESIDENCY_CHECK_SECS)
    {
        lane.residency_dirty = false;
        lane.residency_checked_at = now;
        due = lane
            .static_rebuilt_at
            .is_some_and(|at| gx.shadow_source_key(at, lane.static_reach) != lane.static_key);
    }
    if !due {
        return;
    }

    let sources = gx.shadow_sources(frame.light_position, frame.tall_reach);
    let facts = (frame.light_position, frame.tall_reach, sources.key);
    if paced {
        lane.static_build = Some(StaticBuild {
            at: facts.0,
            reach: facts.1,
            key: facts.2,
            task: AsyncComputeTaskPool::get().spawn(async move { sources.build() }),
        });
        return;
    }
    install_static(
        &mut lane,
        &mut commands,
        &mut meshes,
        &mut cutout_materials,
        sources.build(),
        facts,
    );
}

/// Put a built caster set on the lane's meshes: the solid list on the static caster, each leaf
/// bucket on the caster of its sheet (made here on first sight, despawned when its sheet leaves
/// the reach). `(at, reach, key)` are the snapshot's facts, which the drift and residency gates
/// then measure against.
fn install_static(
    lane: &mut WorldLane,
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    cutout_materials: &mut Assets<CutoutShadowCasterMaterial>,
    casters: ShadowCasters,
    (at, reach, key): (Vec3, f32, u64),
) {
    // Solid pass — the retained world's opaque geometry (minus the cutout foliage it skips).
    let tris = (casters.indices.len() / 3) as u32;
    if let Some(mesh) = lane
        .static_mesh
        .clone()
        .and_then(|handle| meshes.get_mut(&handle))
    {
        restore_mesh_buffers(mesh, casters.positions, casters.indices);
    }
    lane.static_rebuilt_at = Some(at);
    lane.static_reach = reach;
    lane.static_key = key;
    if shadow_trace() {
        info!(
            "shadow-trace: static rebuild — {} tris within {:.0}yd",
            tris, reach
        );
    }

    // Alpha-tested foliage pass — the cutout leaf cards, grouped one caster per leaf texture.
    let mut seen: HashSet<AssetId<Image>> = HashSet::new();
    let mut cutout_tris = 0u32;
    for bucket in casters.cutout {
        seen.insert(bucket.texture_id);
        cutout_tris += (bucket.indices.len() / 3) as u32;
        if !lane.cutout.contains_key(&bucket.texture_id) {
            let mesh = meshes.add(empty_cutout_mesh());
            let material = cutout_materials.add(CutoutShadowCasterMaterial {
                leaf: bucket.texture.clone(),
            });
            let entity = commands
                .spawn((
                    Mesh3d(mesh.clone()),
                    MeshMaterial3d(material.clone()),
                    Transform::IDENTITY,
                    Visibility::Visible,
                    renderer_feeder::RendererFeeder::render_layers_layer(PLAYER_SHADOW_LAYER),
                    NoFrustumCulling,
                    NotShadowReceiver,
                    ShadowCaster,
                ))
                .id();
            lane.cutout.insert(
                bucket.texture_id,
                CutoutCaster {
                    entity,
                    mesh,
                    material,
                },
            );
        }
        let mesh_handle = lane.cutout[&bucket.texture_id].mesh.clone();
        if let Some(mesh) = meshes.get_mut(&mesh_handle) {
            renderer_feeder::RendererFeeder::mesh_insert_attribute(
                &mut *mesh,
                Mesh::ATTRIBUTE_POSITION,
                bucket.positions,
            );
            renderer_feeder::RendererFeeder::mesh_insert_attribute(
                &mut *mesh,
                Mesh::ATTRIBUTE_UV_0,
                bucket.uvs,
            );
            renderer_feeder::RendererFeeder::mesh_insert_indices(
                &mut *mesh,
                Indices::U32(bucket.indices),
            );
        }
    }
    // Despawn casters whose leaf texture left the reach, so the set stays bounded across zones.
    let stale: Vec<AssetId<Image>> = lane
        .cutout
        .keys()
        .filter(|id| !seen.contains(*id))
        .copied()
        .collect();
    for id in stale {
        if let Some(caster) = lane.cutout.remove(&id) {
            commands.entity(caster.entity).despawn();
            meshes.remove(caster.mesh.id());
            cutout_materials.remove(caster.material.id());
        }
    }
    if shadow_trace() {
        info!(
            "shadow-trace: cutout rebuild — {} tris across {} leaf textures",
            cutout_tris,
            lane.cutout.len()
        );
    }
}

/// Tear down every world-lane caster (static solid, all foliage casters, the environment caster).
fn teardown(
    lane: &mut WorldLane,
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    cutout_materials: &mut Assets<CutoutShadowCasterMaterial>,
) {
    if let Some(entity) = lane.static_caster.take() {
        commands.entity(entity).despawn();
    }
    if let Some(handle) = lane.static_mesh.take() {
        meshes.remove(handle.id());
    }
    lane.static_rebuilt_at = None;
    lane.static_build = None;
    for (_texture, caster) in lane.cutout.drain() {
        commands.entity(caster.entity).despawn();
        meshes.remove(caster.mesh.id());
        cutout_materials.remove(caster.material.id());
    }
    if let Some(entity) = lane.env_caster.take() {
        commands.entity(entity).despawn();
    }
    if let Some(handle) = lane.env_mesh.take() {
        meshes.remove(handle.id());
    }
    // The mesh the gate was pacing is gone — re-arm so a re-enable builds on its first frame.
    lane.env_rate.reset();
}

// MONKEY (followups): the refresh must not depend on volumetric fog.
#[cfg(test)]
mod streamed_refresh_tests {
    use super::*;

    /// The lane alone, live, over an empty retained world.
    fn lane_app(paced: bool) -> App {
        AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::new);
        let mut app = App::new();
        let mut focus = ViewFocus::camera();
        focus.set_paced(paced);
        app.insert_resource(VideoConfig {
            world_shadows: true,
            ..Default::default()
        })
        .insert_resource(focus)
        .insert_resource(ShadowFrame {
            active: true,
            tall_reach: 200.0,
            material: Some(Handle::default()),
            ..Default::default()
        })
        .init_resource::<Time>()
        .init_resource::<ShadowDemand>()
        .init_resource::<StaticGx>()
        .init_resource::<RigPalettes>()
        .init_resource::<WorldLane>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<CutoutShadowCasterMaterial>>()
        .add_systems(Update, update_world_shadows);
        app
    }

    fn light_to(app: &mut App, x: f32) {
        app.world_mut().resource_mut::<ShadowFrame>().light_position = Vec3::new(x, 0.0, 0.0);
    }

    /// Run frames until the build in flight lands.
    fn land(app: &mut App) {
        for _ in 0..10_000 {
            app.world_mut().run_schedule(Update);
            if app.world().resource::<WorldLane>().static_build.is_none() {
                return;
            }
            std::thread::yield_now();
        }
        panic!("the build never landed");
    }

    fn built_at(app: &App) -> Option<Vec3> {
        app.world().resource::<WorldLane>().static_rebuilt_at
    }

    /// Under the cover (and in a capture) the mesh is the scene's on the frame that asked.
    #[test]
    fn an_unsettled_view_builds_its_static_caster_inline() {
        let mut app = lane_app(false);
        app.world_mut().run_schedule(Update);
        let lane = app.world().resource::<WorldLane>();
        assert!(lane.static_build.is_none());
        assert_eq!(lane.static_rebuilt_at, Some(Vec3::ZERO));
    }

    /// A settled view never pays the vertex work on its own frame: the build is a task, the old
    /// mesh stands until it lands, and nothing else starts meanwhile.
    #[test]
    fn a_settled_view_builds_its_static_caster_on_a_task() {
        let mut app = lane_app(true);
        app.world_mut().run_schedule(Update);
        assert!(app.world().resource::<WorldLane>().static_build.is_some());
        assert_eq!(built_at(&app), None, "nothing has landed yet");
        land(&mut app);
        assert_eq!(built_at(&app), Some(Vec3::ZERO));

        // Drift under the step asks for nothing; past it, for a build collected where it stands.
        light_to(&mut app, STATIC_REBUILD_STEP - 1.0);
        app.world_mut().run_schedule(Update);
        assert!(app.world().resource::<WorldLane>().static_build.is_none());
        light_to(&mut app, STATIC_REBUILD_STEP + 1.0);
        app.world_mut().run_schedule(Update);
        assert!(app.world().resource::<WorldLane>().static_build.is_some());
        land(&mut app);
        assert_eq!(
            built_at(&app),
            Some(Vec3::new(STATIC_REBUILD_STEP + 1.0, 0.0, 0.0))
        );
    }

    /// A residency change that moved none of this mesh's casters — a tile landing at the streaming
    /// edge — is answered by the key and costs no rebuild.
    #[test]
    fn a_residency_change_out_of_reach_rebuilds_nothing() {
        let mut app = lane_app(false);
        app.world_mut().run_schedule(Update);
        light_to(&mut app, 5.0);
        app.world_mut().resource_mut::<WorldLane>().residency_dirty = true;
        app.world_mut().run_schedule(Update);
        let lane = app.world().resource::<WorldLane>();
        assert!(!lane.residency_dirty, "asked and answered");
        assert_eq!(lane.static_rebuilt_at, Some(Vec3::ZERO), "the mesh stands");

        // …and one that did is a rebuild where the light now is.
        app.world_mut().resource_mut::<WorldLane>().static_key = 1;
        app.world_mut().resource_mut::<WorldLane>().residency_dirty = true;
        app.world_mut().run_schedule(Update);
        assert_eq!(built_at(&app), Some(Vec3::new(5.0, 0.0, 0.0)));
    }

    /// A loading cover overtaking a build in flight: the task is dropped and the inline build
    /// answers on that frame, whatever had asked for the dropped one.
    #[test]
    fn a_cover_drops_the_build_in_flight_and_builds_inline() {
        let mut app = lane_app(true);
        app.world_mut().run_schedule(Update);
        land(&mut app);
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        {
            let mut lane = app.world_mut().resource_mut::<WorldLane>();
            // A build that cannot finish while `tx` lives.
            lane.static_build = Some(StaticBuild {
                at: Vec3::ZERO,
                reach: 200.0,
                key: 0,
                task: AsyncComputeTaskPool::get().spawn(async move {
                    let _ = rx.recv();
                    StaticGx::default().shadow_sources(Vec3::ZERO, 1.0).build()
                }),
            });
        }
        light_to(&mut app, 3.0);
        app.world_mut().run_schedule(Update);
        assert!(
            app.world().resource::<WorldLane>().static_build.is_some(),
            "settled: it waits"
        );
        app.world_mut().resource_mut::<ViewFocus>().set_paced(false);
        app.world_mut().run_schedule(Update);
        let lane = app.world().resource::<WorldLane>();
        assert!(lane.static_build.is_none());
        assert_eq!(lane.static_rebuilt_at, Some(Vec3::new(3.0, 0.0, 0.0)));
        drop(tx);
    }

    #[test]
    fn shadow_cache_refresh_runs_without_volumetric_fog_and_is_quiet_when_unchanged() {
        let mut app = App::new();
        let video = VideoConfig {
            volumetric_fog: 0,
            world_shadows: false,
            ..Default::default()
        };
        app.insert_resource(video)
            .init_resource::<StaticGx>()
            .init_resource::<WorldLane>()
            .add_systems(Update, refresh_streamed_shadows);
        app.world_mut().clear_trackers();
        app.world_mut().run_schedule(Update);
        assert!(!app.world().resource_ref::<WorldLane>().is_changed());
        app.world_mut().resource_mut::<VideoConfig>().world_shadows = true;
        app.world_mut().run_schedule(Update);
        assert!(app.world().resource_ref::<WorldLane>().is_changed());
        app.world_mut().clear_trackers();
        app.world_mut().run_schedule(Update);
        assert!(!app.world().resource_ref::<WorldLane>().is_changed());
    }
}

#[cfg(test)]
mod prepare_order_tests {
    use super::*;

    #[derive(Resource, Default)]
    struct Ran(Vec<&'static str>);

    fn model_prepare(mut ran: ResMut<Ran>) {
        ran.0.push("model");
    }

    fn caster_prepare(mut ran: ResMut<Ran>) {
        ran.0.push("caster");
    }

    /// The caster material's prepare is ordered through a set no system is in. Left to themselves
    /// these two run caster first (take the `configure_sets` out and this fails), so the order
    /// asserted is the set's doing.
    #[test]
    fn a_set_with_no_system_in_it_orders_the_systems_either_side() {
        let mut world = World::new();
        world.init_resource::<Ran>();
        let mut schedule = Schedule::default();
        schedule.add_systems((model_prepare, caster_prepare));
        schedule.configure_sets(
            AfterModelMaterial
                .after(model_prepare)
                .before(caster_prepare),
        );
        schedule.run(&mut world);
        assert_eq!(world.resource::<Ran>().0, ["model", "caster"]);
    }
}
