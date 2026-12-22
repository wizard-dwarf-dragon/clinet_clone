//! RENDERER FEEDER: tells the renderer, through the rendering interface, what stands in the world
//! and where the camera is (docs/architecture/l3-sun-shadows.md, step L3.1). The scenery's half is
//! `static_gx/feed.rs`; the ground and the camera are here.

use std::hash::{Hash, Hasher};

use bevy::asset::AssetId;
use bevy::camera::Projection;
use bevy::mesh::Mesh;
use bevy::platform::collections::{HashMap, HashSet};
use bevy::prelude::*;
use renderer_feeder::{Object, WorldFeeder};

use crate::static_gx::TorchTerrainCell;
use crate::terrain_stream::ViewFocus;
use crate::view::{ViewDistance, WorldCamera};
use crate::wdl::WdlTile;
use benilla_assets::coords::bevy_to_wow;

/// A piece of the world that loads and goes as one.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Region {
    /// A cell of outdoor scenery.
    Cell((i32, i32)),
    /// A building.
    Building(Entity),
    /// The furnishings of a building.
    Props(Entity),
    /// A cell of the ground.
    Ground(Entity),
    /// A tile of the distant ground, coarse.
    FarGround(Entity),
    /// A model part drawn on its own.
    Model(Entity),
}

/// What the renderer has been told.
#[derive(Resource, Default)]
pub(crate) struct WorldFed {
    pub feeder: WorldFeeder<Region>,
    /// The state of each scenery cell's faded objects, as last told.
    pub fades: HashMap<(i32, i32), u32>,
    /// The tile each cell of the ground lies in.
    pub ground: HashMap<Entity, (u32, u32)>,
}

/// A mark that differs when a region's mesh does.
pub(crate) fn version_of(mesh: AssetId<Mesh>) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    mesh.hash(&mut h);
    h.finish()
}

/// Unturned and unscaled, at `origin`.
pub(crate) fn at(origin: Vec3) -> render_records::Placement {
    let mut place = render_records::Placement::default();
    for (row, v) in place.rows.iter_mut().zip(origin.to_array()) {
        row[3] = v;
    }
    place
}

type GroundChanged = Or<(Added<TorchTerrainCell>, Changed<Mesh3d>)>;

/// Registers the ground's cells as they arrive, and releases them as they go.
fn feed_ground(
    changed: Query<(Entity, &Mesh3d, &TorchTerrainCell), GroundChanged>,
    mut removed: RemovedComponents<TorchTerrainCell>,
    mut fed: ResMut<WorldFed>,
    mut rendering: ResMut<crate::Rendering>,
) {
    let renderer = &mut **rendering;
    for cell in removed.read() {
        fed.feeder.release(renderer, Region::Ground(cell));
        fed.ground.remove(&cell);
    }
    for (entity, mesh, cell) in &changed {
        let bounds = render_records::Bounds {
            min: cell.min.to_array(),
            max: cell.max.to_array(),
        };
        let version = version_of(mesh.id());
        let ground = ground_object(mesh, bounds);
        fed.feeder
            .feed(renderer, Region::Ground(entity), version, [ground]);
        let middle = bevy_to_wow(0.5 * (cell.min + cell.max));
        fed.ground
            .insert(entity, formats::world_to_tile(middle[0], middle[1]));
    }
}

/// A piece of ground, whose mesh is in world coordinates.
fn ground_object(mesh: &Mesh3d, bounds: render_records::Bounds) -> Object {
    Object {
        mesh: renderer::MeshData {
            shared: mesh.0.clone(),
            indices: None,
            bounds,
            bones: None,
        },
        material: render_records::MaterialData::default(),
        cutout: None,
        placement: render_records::Placement::default(),
        foot: [0.0; 3],
        pose: Default::default(),
    }
}

/// Registers the distant ground, a tile at a time, where no detailed ground is loaded: a hill in
/// both would cast two shadows that do not match (docs/architecture/l3-sun-shadows.md, section 12).
fn feed_far_ground(
    tiles: Query<(Entity, &Mesh3d, &WdlTile)>,
    mut removed: RemovedComponents<WdlTile>,
    mut fed: ResMut<WorldFed>,
    mut rendering: ResMut<crate::Rendering>,
) {
    let renderer = &mut **rendering;
    let fed = &mut *fed;
    for tile in removed.read() {
        fed.feeder.release(renderer, Region::FarGround(tile));
    }
    let detailed: HashSet<(u32, u32)> = fed.ground.values().copied().collect();
    for (entity, mesh, far) in &tiles {
        let region = Region::FarGround(entity);
        let version = version_of(mesh.id());
        if detailed.contains(&far.tile) {
            fed.feeder.release(renderer, region);
        } else if !fed.feeder.has(region, version) {
            fed.feeder
                .feed(renderer, region, version, [ground_object(mesh, far.bounds)]);
        }
    }
}

/// How far around the player's character the view is about it (yards): whoever stands that close is
/// seen as near as the player is.
const SUBJECT_REACH: f32 = 6.0;

/// Submits the world camera, and the character it follows. Where there is none (the login screen), there is no world to see.
fn describe_view(
    camera: Query<(&GlobalTransform, &Projection, &Camera), With<WorldCamera>>,
    distance: Res<ViewDistance>,
    focus: Option<Res<ViewFocus>>,
    mut rendering: ResMut<crate::Rendering>,
) {
    let Ok((at, Projection::Perspective(lens), picture)) = camera.single() else {
        return;
    };
    let subject = focus.and_then(|f| f.followed());
    rendering.submit_view(render_records::CameraView {
        position: at.translation().to_array(),
        forward: at.forward().to_array(),
        up: at.up().to_array(),
        vertical_fov: lens.fov,
        aspect: lens.aspect_ratio,
        picture: renderer_feeder::RendererFeeder::camera_physical_viewport_size(picture)
            .unwrap_or_default()
            .to_array(),
        near: lens.near,
        view_distance: distance.farclip,
        subject: subject.unwrap_or_default().to_array(),
        subject_reach: subject.map_or(0.0, |_| SUBJECT_REACH),
    });
}

/// Submits the frame's weather: the one wind.
fn describe_weather(wind: Res<crate::wind::WindField>, mut rendering: ResMut<crate::Rendering>) {
    rendering.submit_weather(render_records::FrameWeather {
        wind: render_records::WindState {
            direction: wind.sample.dir.to_array(),
            prevailing: wind.profile.heading_deg.to_radians(),
            gust: wind.sample.gust,
            travelled: wind.travelled,
            grass_sway: wind.grass_sway,
            leaf_sway: wind.leaf_sway,
        },
    });
}

/// The frame's calls about the world, in order: the ground, the scenery, the models drawn one by
/// one, then the camera and the weather. They follow the whole light's: the scenery is baked after the visibility
/// step, which waits for the sun's disc, which waits for the light.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum FeedWorld {
    Ground,
    Scenery,
    Models,
    View,
}

pub(crate) struct WorldFeedPlugin;

impl Plugin for WorldFeedPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(crate::model_render::feed::ModelFeedPlugin)
            .init_resource::<WorldFed>()
            .configure_sets(
                PostUpdate,
                (
                    FeedWorld::Ground,
                    FeedWorld::Scenery,
                    FeedWorld::Models,
                    FeedWorld::View,
                )
                    .chain()
                    .after(crate::lighting::LightPack),
            )
            .add_systems(
                PostUpdate,
                (
                    // A mesh whose data changed may move in memory, so its cell is fed again.
                    feed_ground
                        .in_set(FeedWorld::Ground)
                        .after(bevy::mesh::mark_3d_meshes_as_changed_if_their_assets_changed),
                    feed_far_ground.in_set(FeedWorld::Ground).after(feed_ground),
                    describe_weather
                        .in_set(FeedWorld::View)
                        .after(describe_view),
                    describe_view
                        .in_set(FeedWorld::View)
                        .after(bevy::transform::TransformSystems::Propagate)
                        .after(bevy::camera::CameraUpdateSystems),
                ),
            );
    }
}
