//! Paced tile furnishing: cell meshes are built from a landed tile's decoded chunks
//! ([`chunks_to_mesh`]) a bounded number per frame while live, nearest tile first, so crossing a
//! tile line never uploads a whole row in one frame. While the body is not live (entry, teleport)
//! the cap is off: the loading screen absorbs the burst and waits on furnished tiles.

use std::time::Instant;

use benilla_assets::{chunks_to_mesh, AdtTile, ChunkShading};
use bevy::mesh::Mesh;
use bevy::pbr::MeshMaterial3d;
use bevy::prelude::Mesh3d;
use bevy::prelude::*;

use super::TerrainStreamer;
use crate::static_gx::GroundChunk;

/// Chunks furnished per frame while live (four cells): a chunk's mesh costs ~70 µs from asset add
/// to upload, so ~4.5 ms a frame.
const CELL_SPAWN_CAP: usize = 64;

/// A tile's 16×16 chunks furnish as 4×4 cells of 4×4 chunks, one mesh and one draw each: every
/// per-chunk fact is baked per vertex and the material is the tile's. The 133⅓-yd cell matches
/// `static_gx` and the merge lanes.
const CELL_SPAN: usize = 4;
const CELLS_PER_TILE: usize = (16 / CELL_SPAN) * (16 / CELL_SPAN);
const CHUNKS_PER_CELL: usize = CELL_SPAN * CELL_SPAN;

/// Spawns the cell entities of unfurnished tiles, nearest the focus first, paced while live.
/// Chained after `stream_terrain` and before `spawn_loaded_placements`.
pub(super) fn furnish_tile_cells(
    mut commands: Commands,
    mut state: ResMut<TerrainStreamer>,
    tiles: Res<Assets<AdtTile>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut activity: ResMut<crate::terrain_stream::StreamActivity>,
    focus: Res<crate::terrain_stream::ViewFocus>,
) {
    let t0 = Instant::now();
    let live = focus.paced;
    // The cap was measured in chunks; a cell is sixteen of them.
    let cap = if live {
        CELL_SPAWN_CAP / CHUNKS_PER_CELL
    } else {
        usize::MAX
    };
    // `WOW_NO_TILE_CELLS=1`: tiles stream without cell entities, but still mark furnished so the
    // loading screen converges.
    let ablated = tile_cells_disabled();

    let focus = state.focus;
    let mut pending: Vec<(i32, (i32, i32))> = state
        .tiles
        .iter()
        .filter(|(_, t)| t.entity.is_some() && !t.furnished)
        .map(|(&(tx, ty), _)| ((tx - focus.0).abs().max((ty - focus.1).abs()), (tx, ty)))
        .collect();
    if pending.is_empty() {
        return;
    }
    pending.sort_unstable();

    let mut built = 0usize;
    'tiles: for (_, key) in pending {
        let Some(tile) = state.tiles.get_mut(&key) else {
            continue;
        };
        let (Some(root), Some(material)) = (tile.entity, tile.material.clone()) else {
            continue; // unreachable given the filter above, but never worth a panic
        };
        // Resident for the tile's life; missing only mid-shutdown, which leaves it unfurnished.
        let Some(adt) = tiles.get(&tile.handle) else {
            continue;
        };
        while tile.next_cell < CELLS_PER_TILE {
            if built >= cap {
                break 'tiles;
            }
            let cell = tile.next_cell;
            tile.next_cell += 1;
            if ablated {
                continue;
            }
            // The cell's chunks: MCIN order is row-major, index = row·16 + column.
            let (cy, cx) = (cell / (16 / CELL_SPAN), cell % (16 / CELL_SPAN));
            let parts: Vec<_> = (0..CELL_SPAN)
                .flat_map(|dy| {
                    (0..CELL_SPAN).map(move |dx| (cy * CELL_SPAN + dy) * 16 + cx * CELL_SPAN + dx)
                })
                .filter_map(|i| Some((adt.chunks.get(i)?, adt.shading.get(i)?)))
                .collect();
            // A hole-emptied cell yields no mesh and does not count.
            let Some(mesh) = chunks_to_mesh(&parts) else {
                continue;
            };
            // The Aabb is computed here: the mesh is `RENDER_WORLD`-only, so `calculate_bounds`
            // may find it already extracted, and the exterior cull fails open on a missing Aabb.
            let aabb = renderer_feeder::RendererFeeder::mesh_compute_aabb(&mesh);
            let handle = meshes.add(mesh);
            commands.entity(root).with_children(|cells| {
                let mut cell = cells.spawn((
                    Mesh3d(handle),
                    MeshMaterial3d(material.clone()),
                    Transform::IDENTITY, // cell meshes are in absolute world coords
                    // Exterior scene: from inside a WMO a cell draws only through a portal window
                    // (`0x683bf0`, fed only by the per-window walk `0x682fa0`).
                    crate::exterior_cull::ExteriorScene,
                ));
                if let Some(aabb) = aabb {
                    cell.insert(aabb);
                    // MODERN (lighting, step B2): light cubes draw this cell's mesh as a caster.
                    let (c, h) = (Vec3::from(aabb.center), Vec3::from(aabb.half_extents));
                    cell.insert(crate::static_gx::TorchTerrainCell {
                        min: c - h,
                        max: c + h,
                        chunks: chunks_of(&parts),
                    });
                }
            });
            built += 1;
        }
        // Its water too: a tile is resident with all of it up, so the cover and a capture wait.
        tile.furnished = tile.liquid_build.is_none();
    }
    activity.cells_spawned += built as u32;
    activity.furnish_ms += t0.elapsed().as_secs_f32() * 1000.0;
}

/// The chunks of a cell whose mesh [`chunks_to_mesh`] made of `parts`: one after another in it,
/// without those that are all hole.
fn chunks_of(parts: &[(&formats::ChunkMesh, &ChunkShading)]) -> Vec<GroundChunk> {
    let mut start = 0;
    (parts.iter())
        .filter(|(chunk, _)| chunk.indices.len() >= 3)
        .map(|(chunk, shading)| {
            let end = start + chunk.indices.len() as u32;
            let none = (Vec3::INFINITY, Vec3::NEG_INFINITY);
            let (min, max) = (chunk.positions.iter())
                .map(|p| benilla_assets::coords::wow_to_bevy(*p))
                .fold(none, |(low, high), p| (low.min(p), high.max(p)));
            let indices = start..end;
            start = end;
            GroundChunk {
                indices,
                min,
                max,
                average_color: shading.average_color,
            }
        })
        .collect()
}

/// `WOW_NO_TILE_CELLS=1` furnishes no cell entities (a dev measurement switch).
fn tile_cells_disabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("WOW_NO_TILE_CELLS").is_some())
}

/// A tile is `furnished` only once its cursor has walked every cell, never when its root exists.
#[cfg(test)]
mod tests {
    /// A fresh 5-tile row (5 × 256 chunks) must furnish within half a second at 60 Hz.
    #[test]
    fn a_fresh_row_furnishes_in_under_half_a_second() {
        let row_cells: usize = 5 * 256;
        let frames = row_cells.div_ceil(super::CELL_SPAWN_CAP);
        assert!(
            frames <= 30,
            "a 5-tile row must land within ~half a second at 60 Hz, got {frames} frames"
        );
    }

    /// A tile whose water is still building is not resident, however many cells are up: the
    /// loading cover and a capture count `furnished`, and would otherwise show a dry sea.
    #[test]
    fn a_tile_waits_for_its_liquid_build_to_be_furnished() {
        use crate::terrain_stream::{StreamActivity, TerrainStreamer, TileState, ViewFocus};
        use benilla_assets::AdtTile;
        use bevy::mesh::Mesh;
        use bevy::prelude::*;
        use bevy::tasks::{AsyncComputeTaskPool, TaskPool};

        let mut app = App::new();
        app.add_plugins(bevy::asset::AssetPlugin::default())
            .init_asset::<AdtTile>()
            .init_asset::<Mesh>()
            .init_resource::<StreamActivity>()
            .insert_resource(ViewFocus::camera())
            .add_systems(Update, super::furnish_tile_cells);
        let handle = app
            .world_mut()
            .resource_mut::<Assets<AdtTile>>()
            .add(AdtTile {
                shading: Vec::new(),
                layer_array: Handle::default(),
                alpha_array: Handle::default(),
                normal_array: Handle::default(),
                doodads: Vec::new(),
                wmos: Vec::new(),
                chunks: Default::default(),
                planar: None,
            });
        let root = app.world_mut().spawn_empty().id();
        let mut streamer = TerrainStreamer::default();
        streamer.tiles.insert(
            (32, 48),
            TileState {
                handle,
                entity: Some(root),
                material: Some(Handle::default()),
                next_cell: 0,
                furnished: false,
                placements: Vec::new(),
                liquid: Vec::new(),
                // A build that never answers.
                liquid_build: Some(crate::terrain_stream::LiquidStage::Building(
                    AsyncComputeTaskPool::get_or_init(TaskPool::new).spawn(std::future::pending()),
                )),
                wall: None,
                clutter: Vec::new(),
                welds: Vec::new(),
                merged: Vec::new(),
            },
        );
        app.insert_resource(streamer);
        let furnished =
            |app: &App| app.world().resource::<TerrainStreamer>().tiles[&(32, 48)].furnished;

        app.update();
        assert!(
            !furnished(&app),
            "every cell is walked, the water is not up"
        );
        app.world_mut()
            .resource_mut::<TerrainStreamer>()
            .tiles
            .get_mut(&(32, 48))
            .expect("the tile")
            .liquid_build = None;
        app.update();
        assert!(furnished(&app), "the build answered: the tile is resident");
    }
}
