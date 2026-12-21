//! The WORLD shadow lane — a thin plug-in on top of [`super::shadow_core`], equal to and independent
//! of [`super::character_shadow`].
//!
//! It owns what the old map still holds of the WORLD: the per-frame ENTITY-resident environment, for
//! its posed game objects (doors, flags), which the near map takes with the characters. Everything
//! else, leafy cards included, is in the near map already (docs/architecture/l3-sun-shadows.md).
//! When `worldShadows` is on it declares demand to the shared rig and, while the rig is live, builds
//! that caster at `worldShadowRate`, using the rig's shared material + per-frame facts
//! ([`ShadowFrame`]).

use bevy::pbr::MeshMaterial3d;
use bevy::prelude::*;

use benilla_assets::materials::WowModelMaterial;
use benilla_world::billboard::BillboardCard;
use benilla_world::interact::PickMesh;
use benilla_world::model_render::{ModelPart, ShadowOccluder};
use benilla_world::rig_palette::{RigPalettes, RigPart, RigSkin};

use crate::shadow_core::{
    collect_entity_geometry, empty_shadow_mesh, restore_mesh_buffers, shadow_trace,
    spawn_solid_caster, take_mesh_buffers, RebuildRate, ShadowDemand, ShadowFrame, ShadowSet,
};
use crate::video::VideoConfig;

pub(crate) struct WorldShadowPlugin;

impl Plugin for WorldShadowPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WorldLane>()
            .add_systems(Last, update_world_shadows.in_set(ShadowSet::Lanes));
    }
}

/// The world lane's retained caster.
#[derive(Resource, Default)]
pub(crate) struct WorldLane {
    /// The per-frame ENTITY-resident environment caster (gameobjects, faded doodads, WMO props).
    env_caster: Option<Entity>,
    env_mesh: Option<Handle<Mesh>>,
    env_traced: (u32, u32, u32),
    /// MONKEY (sun shadow perf): the `worldShadowRate` cadence gate.
    env_rate: RebuildRate,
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
) {
    // Declare demand so the shared rig stays up while this lane is on (rig reads it next frame).
    demand.0 = demand.0 || video.world_shadows;
    // The lane is casting when the rig is live AND its cvar is on.
    let world_on = frame.active && video.world_shadows;

    if !world_on {
        teardown(&mut lane, &mut commands, &mut meshes);
        return;
    }
    let Some(material) = frame.material.clone() else {
        return;
    };

    // The per-frame ENTITY-resident environment caster (opaque doodads/gameobjects/WMO props).
    if lane.env_caster.is_none() {
        let mesh = meshes.add(empty_shadow_mesh());
        let entity = spawn_solid_caster(&mut commands, mesh.clone(), material);
        lane.env_caster = Some(entity);
        lane.env_mesh = Some(mesh);
        // A brand-new caster is an EMPTY mesh; make sure this frame fills it.
        lane.env_rate.reset();
    }
    // MONKEY (sun shadow perf): the `worldShadowRate` gate — the world lane's twin of the character
    // lane's. Skipping leaves the previous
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
}

/// Tear down the lane's caster.
fn teardown(lane: &mut WorldLane, commands: &mut Commands, meshes: &mut Assets<Mesh>) {
    if let Some(entity) = lane.env_caster.take() {
        commands.entity(entity).despawn();
    }
    if let Some(handle) = lane.env_mesh.take() {
        meshes.remove(handle.id());
    }
    // The mesh the gate was pacing is gone — re-arm so a re-enable builds on its first frame.
    lane.env_rate.reset();
}
