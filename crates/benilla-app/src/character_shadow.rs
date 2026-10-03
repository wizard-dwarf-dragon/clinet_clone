//! The CHARACTER shadow lane — a thin plug-in on top of [`super::shadow_core`].
//!
//! It owns the per-unit caster for players, NPCs, creatures and mounts. When `characterShadows` is
//! on it declares demand to the shared rig ([`ShadowDemand`]); while the rig is live it keeps one
//! GPU-skinned caster per admitted creature part, drawn through [`SkinnedShadowCasterMaterial`].
//!
//! The caster carries the part's own skinned mesh and `MeshTag`, so it skins in the shadow pass's
//! VERTEX stage from the shared rig palette the forward model already uploads — no per-frame CPU
//! skinning, no merged mesh, no re-upload. Pose changes are free: only membership (spawn/despawn,
//! range, occluder) is reconciled here. It does not know [`super::world_shadow`] exists.

use bevy::ecs::entity::EntityHashSet;
use bevy::mesh::MeshTag;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;

use benilla_world::billboard::BillboardCard;
use benilla_world::lighting::SharedLightBuffer;
use benilla_world::model_render::{ModelPart, ShadowOccluder};
use benilla_world::rig_palette::RigPart;

use crate::shadow_core::{
    casts_realtime_shadow, shadow_trace, spawn_skinned_caster, ShadowDemand, ShadowFrame,
    ShadowSet, SkinnedShadowCasterMaterial,
};
use crate::video::VideoConfig;

pub(crate) struct CharacterShadowPlugin;

impl Plugin for CharacterShadowPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<CharacterLane>()
            .init_resource::<CharacterShadowReady>()
            .add_systems(Last, collect_character_shadows.in_set(ShadowSet::Lanes));
    }
}

/// MONKEY (moon shadows): roots/ancestors with a live caster in the LAST completed reconciliation.
/// Blobs consume this in PostUpdate, before this frame's Last pass: a newly spawned caster gets a
/// render frame before its oval yields.
#[derive(Resource, Default)]
pub(crate) struct CharacterShadowReady(pub EntityHashSet);

/// The character lane's retained casters: part entity → its shadow-caster entity.
#[derive(Resource, Default)]
struct CharacterLane {
    casters: HashMap<Entity, Entity>,
    material: Option<Handle<SkinnedShadowCasterMaterial>>,
    /// [`shadow_trace`]'s change detector: (admitted, rejected, casters).
    traced: (u32, u32, u32),
}

/// Drop every caster and the shared material handle.
fn teardown(commands: &mut Commands, lane: &mut CharacterLane) {
    for (_, caster) in lane.casters.drain() {
        commands.entity(caster).despawn();
    }
    lane.material = None;
}

#[allow(clippy::too_many_arguments)]
fn collect_character_shadows(
    video: Res<VideoConfig>,
    mut demand: ResMut<ShadowDemand>,
    frame: Res<ShadowFrame>,
    mut lane: ResMut<CharacterLane>,
    mut ready: ResMut<CharacterShadowReady>,
    parents: Query<&ChildOf>,
    mut commands: Commands,
    light: Option<Res<SharedLightBuffer>>,
    mut materials: ResMut<Assets<SkinnedShadowCasterMaterial>>,
    parts: Query<
        (
            Entity,
            &Mesh3d,
            &MeshTag,
            &ModelPart,
            &ShadowOccluder,
            Option<&GlobalTransform>,
            Option<&RigPart>,
        ),
        Without<BillboardCard>,
    >,
) {
    let on = video.character_shadows;
    // Declare demand so the shared rig stays up while this lane is on (the rig reads it next frame).
    demand.0 = demand.0 || on;

    // Rig down, lane off, or an off night → drop every caster so none keeps casting.
    if !(frame.active && on) || frame.suspended {
        ready.0.clear();
        teardown(&mut commands, &mut lane);
        return;
    }
    let Some(light) = light else {
        return; // the shared buffer is not up yet; the rig will still be live next frame
    };
    if lane.material.is_none() {
        lane.material = Some(materials.add(SkinnedShadowCasterMaterial {
            light_buf: light.0.clone(),
        }));
    }
    let material = lane
        .material
        .clone()
        .expect("the material was inserted just above");

    ready.0.clear();
    let mut wanted = EntityHashSet::default();
    let (reach, light_pos) = (frame.entity_reach, frame.light_position);
    let (mut admitted, mut rejected) = (0u32, 0u32);
    for (part, mesh, tag, model_part, occluder, global, rig_part) in &parts {
        if !casts_realtime_shadow(model_part.kind, model_part.blend, true, false) {
            continue;
        }
        // The camera-independent content gate (toggles, far clip, distance fade, material alpha).
        if !occluder.0 {
            rejected += 1;
            continue;
        }
        // GPU skinning needs the part's rig; a part with no palette would render in bind pose.
        if rig_part.is_none() {
            rejected += 1;
            continue;
        }
        let anchor = global.map(GlobalTransform::translation).unwrap_or(Vec3::ZERO);
        if anchor.distance_squared(light_pos) > reach * reach {
            continue;
        }
        admitted += 1;
        wanted.insert(part);
        ready.0.insert(part);
        // The unit root owns its blob; mounts and equipment can be nested below it.
        ready.0.extend(parents.iter_ancestors(part));
        if !lane.casters.contains_key(&part) {
            let caster =
                spawn_skinned_caster(&mut commands, mesh.0.clone(), material.clone(), tag.0);
            lane.casters.insert(part, caster);
        }
    }
    // A part that left the admit set (destroyed, out of range, occluder off) loses its caster.
    let stale: Vec<Entity> = lane
        .casters
        .keys()
        .copied()
        .filter(|part| !wanted.contains(part))
        .collect();
    for part in stale {
        if let Some(caster) = lane.casters.remove(&part) {
            commands.entity(caster).despawn();
        }
    }
    if shadow_trace() {
        let now = (admitted, rejected, lane.casters.len() as u32);
        if lane.traced != now {
            info!(
                "shadow-trace: character gpu {} casters | creatures admitted {} / rejected {} (was {:?})",
                lane.casters.len(),
                admitted,
                rejected,
                lane.traced
            );
            lane.traced = now;
        }
    }
}
