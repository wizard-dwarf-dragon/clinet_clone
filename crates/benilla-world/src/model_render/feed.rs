//! RENDERER FEEDER: the models drawn one by one (game objects, doors, props, scenery faded in or
//! out by distance), registered through the rendering interface (docs/architecture/
//! l3-sun-shadows.md, step L3.3). Each part is one object: its mesh where it already is on the
//! graphics card, the record its material was made from, and its place.
//!
//! A posed part (a character, its mount and its gear, a door, an animated prop) names its bones where
//! the picture's own models are posed from. Camera-facing cards cast no shadow (decided 2026-12-21)
//! and are not registered.

use std::hash::{Hash, Hasher};

use bevy::camera::primitives::Aabb;
use bevy::platform::collections::{HashMap, HashSet};
use bevy::prelude::*;
use renderer_feeder::Object;

use benilla_assets::materials::WowModelMaterial;

use super::{ModelPart, ShadowOccluder};
use crate::billboard::BillboardCard;
use crate::doodad_anim::SkinnedTwin;
use crate::interact::{PickMesh, WorldObject};
use crate::lighting::SharedLightBuffer;
use crate::rig_palette::{RigPalettes, RigPart, RigSkin};
use crate::world_feed::{at as stands_at, Region, SurfaceColors, WorldFed};

/// The parts registered: in the world, with a place, and not a card.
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
        Option<&'static RigPart>,
        Option<&'static SkinnedTwin>,
        Option<&'static PickMesh>,
        Option<&'static WorldObject>,
    ),
    Without<BillboardCard>,
>;

/// The parts registered, and those still waiting for their material or their box.
#[derive(Resource, Default)]
pub(crate) struct ModelsFed {
    fed: HashSet<Entity>,
    waiting: HashSet<Entity>,
    /// The posed ones among `fed`: the rig each is posed by, and the ball around its unposed shape.
    posed: HashMap<Entity, (Entity, (Vec3, f32))>,
}

/// The rig that poses this part now. A lazily posed one is drawn unposed until its rig wakes, and
/// then changes its mesh.
fn posed_by(mesh: &Mesh3d, part: Option<&RigPart>, twin: Option<&SkinnedTwin>) -> Option<Entity> {
    part.filter(|_| twin.is_none_or(|t| mesh.0 == t.skinned))
        .map(|p| p.0)
}

/// The box around a part's unposed shape.
fn bounds_of(shape: &PickMesh) -> render_records::Bounds {
    let none = (Vec3::INFINITY, Vec3::NEG_INFINITY);
    let (low, high) = (shape.0.positions.iter())
        .map(|p| benilla_assets::coords::wow_to_bevy(*p))
        .fold(none, |(low, high), p| (low.min(p), high.max(p)));
    render_records::Bounds {
        min: low.to_array(),
        max: high.to_array(),
    }
}

/// A rig's present pose, and where it stands with it.
fn pose_of(
    rig: &RigSkin,
    palettes: &RigPalettes,
    ball: (Vec3, f32),
) -> Option<(Vec3, render_records::Pose)> {
    let (first_row, bones) = rig.shared_rows();
    // With room to move in, so that the renderer need not hear of every breath.
    let reach = (1.25 * palettes.reach(rig.slot, ball)).ceil();
    let pose = render_records::Pose {
        first_row,
        bones,
        reach,
    };
    Some((palettes.slot_origin(rig.slot)?, pose))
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
    (colors, parents): (SurfaceColors, Query<&ChildOf>),
    rigs: Query<&RigSkin>,
    palettes: Res<RigPalettes>,
    memory: Option<Res<SharedLightBuffer>>,
    mut models: ResMut<ModelsFed>,
    mut fed: ResMut<WorldFed>,
    mut rendering: ResMut<crate::Rendering>,
) {
    let renderer = &mut **rendering;
    let feeder = &mut fed.feeder;
    let ModelsFed {
        fed,
        waiting,
        posed,
    } = &mut *models;
    // Gone, or no longer a part this step registers.
    fed.retain(|&e| {
        let keep = parts.contains(e);
        if !keep {
            feeder.release(renderer, Region::Model(e));
            posed.remove(&e);
        }
        keep
    });
    waiting.retain(|&e| parts.contains(e));
    waiting.extend(changed.iter().filter(|&e| parts.contains(e)));
    waiting.retain(|&e| {
        let Ok((_, mesh, material, at, occluder, bounds, part, twin, shape, object)) = parts.get(e)
        else {
            return false;
        };
        let Some(record) = materials.get(&material.0) else {
            return true;
        };
        let by = posed_by(mesh, part, twin);
        let bounds = match (by, shape, bounds) {
            // What bounds a posed part on screen is where it is drawn, not its own shape.
            (Some(_), Some(shape), _) => bounds_of(shape),
            (None, _, Some(bounds)) => render_records::Bounds {
                min: renderer_feeder::RendererFeeder::aabb_min(bounds).to_array(),
                max: renderer_feeder::RendererFeeder::aabb_max(bounds).to_array(),
            },
            _ => return true,
        };
        let (low, high) = (Vec3::from(bounds.min), Vec3::from(bounds.max));
        let ball = (0.5 * (low + high), 0.5 * low.distance(high));
        let (mut placement, mut foot) = (placement(at), at.translation());
        let (mut pose, mut bones) = (render_records::Pose::default(), None);
        if let Some(by) = by {
            let now = (rigs.get(by).ok()).and_then(|rig| pose_of(rig, &palettes, ball));
            let (Some((origin, now)), Some(memory)) = (now, &memory) else {
                return true;
            };
            (placement, foot, pose) = (stands_at(origin), origin, now);
            bones = Some(renderer::BonesData {
                shared: memory.0.clone(),
                joints: benilla_assets::ATTRIBUTE_WOW_JOINT_INDEX.id,
                weights: benilla_assets::ATTRIBUTE_WOW_JOINT_WEIGHT.id,
            });
        }
        let cutout = (record.base.base_color_texture.as_ref())
            .filter(|_| record.extension.record.blend == render_records::Blend::Cutout);
        let texture = record.base.base_color_texture.as_ref().map(Handle::id);
        let record = &record.extension.record;
        let Some(average_color) = colors.of(record, texture) else {
            return true;
        };
        let record = &render_records::MaterialData {
            average_color,
            ..*record
        };
        let version = version_of(mesh, record, cutout);
        if !feeder.has(Region::Model(e), version) {
            let object = Object {
                mesh: renderer::MeshData {
                    shared: mesh.0.clone(),
                    indices: None,
                    bounds,
                    bones,
                },
                material: *record,
                cutout: cutout
                    .cloned()
                    .map(|shared| renderer::TextureData { shared }),
                placement,
                foot: foot.to_array(),
                pose,
                belongs_to: crate::things::of_model(e, object, &parents),
            };
            feeder.feed(renderer, Region::Model(e), version, [object]);
            feeder.show(renderer, Region::Model(e), |_| occluder.0);
            fed.insert(e);
            match by {
                Some(by) => posed.insert(e, (by, ball)),
                None => posed.remove(&e),
            };
        }
        false
    });
    for (&e, &(by, ball)) in &*posed {
        let rig = rigs.get(by).ok();
        if let Some((origin, pose)) = rig.and_then(|rig| pose_of(rig, &palettes, ball)) {
            let place = stands_at(origin);
            feeder.pose(renderer, Region::Model(e), place, origin.to_array(), pose);
        }
    }
    let unposed = |e: &Entity| fed.contains(e) && !posed.contains_key(e);
    for e in moved.iter().filter(unposed) {
        if let Ok((_, _, _, at, ..)) = parts.get(e) {
            let place = (placement(at), at.translation().to_array());
            feeder.place(renderer, Region::Model(e), |_| place);
        }
    }
    for e in shown.iter().filter(|e| fed.contains(e)) {
        if let Ok((_, _, _, _, occluder, ..)) = parts.get(e) {
            feeder.show(renderer, Region::Model(e), |_| occluder.0);
        }
    }
}

pub(crate) struct ModelFeedPlugin;

impl Plugin for ModelFeedPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ModelsFed>().add_systems(
            PostUpdate,
            // Every place is final once visibility is checked: cards and particle models are placed
            // before it. The poses have their own last writer.
            feed_models
                .in_set(crate::world_feed::FeedWorld::Models)
                .after(crate::rig_palette::RigsPosed)
                .after(bevy::camera::visibility::VisibilitySystems::CalculateBounds)
                .after(bevy::camera::visibility::VisibilitySystems::CheckVisibility),
        );
    }
}
