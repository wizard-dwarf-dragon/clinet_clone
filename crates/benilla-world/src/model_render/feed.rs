//! RENDERER FEEDER: the models drawn one by one (game objects, doors, props, scenery faded in or
//! out by distance), registered through the rendering interface (docs/architecture/
//! l3-sun-shadows.md, step L3.3). Each part is one object: its mesh where it already is on the
//! graphics card, the record its material was made from, and its place.
//!
//! Characters and other posed parts arrive with their poses (L3.3, part 3); camera-facing cards
//! cast no shadow (the user, 2026-12-21) and are not registered.

use std::hash::{Hash, Hasher};

use bevy::camera::primitives::Aabb;
use bevy::platform::collections::HashSet;
use bevy::prelude::*;
use renderer_feeder::Object;

use benilla_assets::materials::WowModelMaterial;

use super::{ModelKind, ModelPart, ShadowOccluder};
use crate::billboard::BillboardCard;
use crate::rig_palette::RigPart;
use crate::world_feed::{Region, WorldFed};

/// The parts this step registers: in the world, with a place, not posed and not a card.
type Parts<'w, 's> = Query<
    'w,
    's,
    (
        &'static ModelPart,
        &'static Mesh3d,
        &'static MeshMaterial3d<WowModelMaterial>,
        &'static GlobalTransform,
        &'static ShadowOccluder,
        Option<&'static Aabb>,
    ),
    (Without<BillboardCard>, Without<RigPart>),
>;

/// The parts registered, and those still waiting for their material or their box.
#[derive(Resource, Default)]
pub(crate) struct ModelsFed {
    fed: HashSet<Entity>,
    waiting: HashSet<Entity>,
}

/// Its place, as the interface carries it.
fn placement(at: &GlobalTransform) -> render_records::Placement {
    let m = at.affine().matrix3;
    let t = at.translation();
    render_records::Placement {
        rows: [
            [m.x_axis.x, m.y_axis.x, m.z_axis.x, t.x],
            [m.x_axis.y, m.y_axis.y, m.z_axis.y, t.y],
            [m.x_axis.z, m.y_axis.z, m.z_axis.z, t.z],
        ],
    }
}

/// A mark that differs when the part's mesh, its material's record or its cutout's texture does.
fn version_of(
    mesh: &Mesh3d,
    record: &render_records::MaterialData,
    cutout: Option<&Handle<Image>>,
) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    mesh.id().hash(&mut h);
    renderer_feeder::mark_of(record).hash(&mut h);
    cutout.map(Handle::id).hash(&mut h);
    h.finish()
}

type PartChanged = Or<(
    Added<ModelPart>,
    Changed<Mesh3d>,
    Changed<MeshMaterial3d<WowModelMaterial>>,
    Changed<Aabb>,
)>;

/// Registers the parts as they arrive or change shape or surface, moves them as they move, shows
/// and hides them as they come and go from the world, and releases them when they go.
#[allow(clippy::too_many_arguments)]
fn feed_models(
    parts: Parts,
    changed: Query<Entity, (PartChanged, With<ModelPart>)>,
    moved: Query<Entity, (Changed<GlobalTransform>, With<ModelPart>)>,
    shown: Query<Entity, (Changed<ShadowOccluder>, With<ModelPart>)>,
    materials: Res<Assets<WowModelMaterial>>,
    mut models: ResMut<ModelsFed>,
    mut fed: ResMut<WorldFed>,
    mut rendering: ResMut<crate::Rendering>,
) {
    let renderer = &mut **rendering;
    let feeder = &mut fed.feeder;
    let ModelsFed { fed, waiting } = &mut *models;
    // Gone, or no longer a part this step registers.
    fed.retain(|&e| {
        let keep = parts.contains(e);
        if !keep {
            feeder.release(renderer, Region::Model(e));
        }
        keep
    });
    waiting.retain(|&e| parts.contains(e));
    waiting.extend(changed.iter().filter(|&e| parts.contains(e)));
    waiting.retain(|&e| {
        let Ok((part, mesh, material, at, occluder, bounds)) = parts.get(e) else {
            return false;
        };
        // Characters arrive with their poses (part 3).
        if part.kind == ModelKind::Creature {
            if fed.remove(&e) {
                feeder.release(renderer, Region::Model(e));
            }
            return false;
        }
        let (Some(record), Some(bounds)) = (materials.get(&material.0), bounds) else {
            return true;
        };
        let cutout = (record.base.base_color_texture.as_ref())
            .filter(|_| record.extension.record.blend == render_records::Blend::Cutout);
        let record = &record.extension.record;
        let version = version_of(mesh, record, cutout);
        if !feeder.has(Region::Model(e), version) {
            let low = renderer_feeder::RendererFeeder::aabb_min(bounds);
            let high = renderer_feeder::RendererFeeder::aabb_max(bounds);
            let object = Object {
                mesh: renderer::MeshData {
                    shared: mesh.0.clone(),
                    indices: None,
                    bounds: render_records::Bounds {
                        min: low.to_array(),
                        max: high.to_array(),
                    },
                },
                material: *record,
                cutout: cutout
                    .cloned()
                    .map(|shared| renderer::TextureData { shared }),
                placement: placement(at),
                foot: at.translation().to_array(),
            };
            feeder.feed(renderer, Region::Model(e), version, [object]);
            feeder.show(renderer, Region::Model(e), |_| occluder.0);
            fed.insert(e);
        }
        false
    });
    for e in moved.iter().filter(|e| fed.contains(e)) {
        if let Ok((.., at, _, _)) = parts.get(e) {
            let place = (placement(at), at.translation().to_array());
            feeder.place(renderer, Region::Model(e), |_| place);
        }
    }
    for e in shown.iter().filter(|e| fed.contains(e)) {
        if let Ok((.., occluder, _)) = parts.get(e) {
            feeder.show(renderer, Region::Model(e), |_| occluder.0);
        }
    }
}

pub(crate) struct ModelFeedPlugin;

impl Plugin for ModelFeedPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ModelsFed>().add_systems(
            PostUpdate,
            // Every place is final once visibility is checked: rigs, cards and particle models are
            // all placed before it.
            feed_models
                .in_set(crate::world_feed::FeedWorld::Models)
                .after(bevy::camera::visibility::VisibilitySystems::CalculateBounds)
                .after(bevy::camera::visibility::VisibilitySystems::CheckVisibility),
        );
    }
}
