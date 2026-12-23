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
use benilla_assets::AverageColors;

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

/// What the surfaces of the world send back of the light that falls on them.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct SurfaceColors<'w> {
    colors: Option<Res<'w, AverageColors>>,
    server: Option<Res<'w, AssetServer>>,
}

impl SurfaceColors<'_> {
    /// The share of light a surface with this record and texture sends back; `None` while its
    /// texture has not loaded (nothing is drawn of it until then).
    pub fn of(
        &self,
        record: &render_records::MaterialData,
        texture: Option<AssetId<Image>>,
    ) -> Option<[f32; 3]> {
        const WHITE: [f32; 3] = [1.0; 3];
        let cutout = record.blend == render_records::Blend::Cutout;
        let known = |t| self.colors.as_ref()?.of(t, cutout);
        let failed = |t| (self.server.as_ref()).is_some_and(|s| s.load_state(t).is_failed());
        let average = match texture {
            None => WHITE,
            Some(t) => known(t).or_else(|| failed(t).then_some(WHITE))?,
        };
        // The tint multiplies the painted colour, so its light is multiplied by the tint's.
        let tint = crate::lighting::srgb_to_linear(record.color_tint);
        Some([0, 1, 2].map(|i| (average[i] * tint[i]).min(1.0)))
    }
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
        let version = version_of(mesh.id());
        let chunks = cell.chunks.iter().map(|chunk| {
            let bounds = render_records::Bounds {
                min: chunk.min.to_array(),
                max: chunk.max.to_array(),
            };
            ground_object(
                mesh,
                Some(chunk.indices.clone()),
                bounds,
                chunk.average_color,
            )
        });
        fed.feeder
            .feed(renderer, Region::Ground(entity), version, chunks);
        let middle = bevy_to_wow(0.5 * (cell.min + cell.max));
        fed.ground
            .insert(entity, formats::world_to_tile(middle[0], middle[1]));
    }
}

/// A piece of ground, all or a part of a mesh in world coordinates.
fn ground_object(
    mesh: &Mesh3d,
    indices: Option<std::ops::Range<u32>>,
    bounds: render_records::Bounds,
    average_color: [f32; 3],
) -> Object {
    Object {
        mesh: renderer::MeshData {
            shared: mesh.0.clone(),
            indices,
            bounds,
            bones: None,
        },
        material: render_records::MaterialData {
            average_color,
            ..Default::default()
        },
        cutout: None,
        placement: render_records::Placement::default(),
        foot: [0.0; 3],
        pose: Default::default(),
        belongs_to: 0,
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
            let color = benilla_assets::unknown_ground_color();
            let ground = ground_object(mesh, None, far.bounds, color);
            fed.feeder.feed(renderer, region, version, [ground]);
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
            .init_resource::<crate::things::LampThings>()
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
