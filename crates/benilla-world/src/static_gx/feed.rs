//! RENDERER FEEDER: the retained scenery's objects, registered through the rendering interface
//! (docs/architecture/l3-sun-shadows.md, step L3.1). Each baked batch is one object: its part of
//! the region's mesh, which stays where it already is on the graphics card.

use bevy::prelude::*;
use renderer_feeder::Object;

use super::render::GxCellDraw;
use super::torch_casters::piece_around;
use super::{FaderState, StaticGx};
use crate::things::{self, LampThings, LooseLamps, NewLooseLamps};
use crate::world_feed::{at, version_of, Region, SurfaceColors, WorldFed};

/// A region's objects; `None` while a texture of it has not loaded, and so its colour is not known.
fn objects(draw: &GxCellDraw, colors: &SurfaceColors) -> Option<Vec<Object>> {
    let pieces = draw.draws.iter().zip(&draw.casters).enumerate();
    pieces
        .map(|(i, (d, c))| {
            Some(Object {
                mesh: renderer::MeshData {
                    shared: draw.mesh.clone(),
                    indices: Some(d.index_range.clone()),
                    bounds: render_records::Bounds {
                        min: c.bounds.0.to_array(),
                        max: c.bounds.1.to_array(),
                    },
                    bones: None,
                },
                material: render_records::MaterialData {
                    average_color: colors.of(&c.material, c.texture)?,
                    ..c.material
                },
                cutout: c
                    .leaf
                    .clone()
                    .map(|shared| renderer::TextureData { shared }),
                placement: at(draw.origin),
                foot: c.transform.translation.to_array(),
                pose: Default::default(),
                belongs_to: things::of_scenery(&c.object, i),
            })
        })
        .collect()
}

/// The thing a lamp at `flame` stands in, among the pieces of `draw`.
fn thing_around(draw: &GxCellDraw, flame: Vec3) -> Option<u32> {
    let piece = piece_around(draw, flame)?;
    Some(things::of_scenery(&draw.casters[piece].object, piece))
}

/// Registers the regions that were baked or baked again, releases those that went, and hides the
/// objects that faded out with distance. One still fading is registered as it was: it is there.
/// A region waits for its textures; what it held before stays until then.
#[allow(clippy::too_many_arguments)]
pub(super) fn feed_scenery(
    gx: Res<StaticGx>,
    colors: SurfaceColors,
    lamps: LooseLamps,
    new_lamps: NewLooseLamps,
    mut lamp_things: ResMut<LampThings>,
    mut fed: ResMut<WorldFed>,
    mut rendering: ResMut<crate::Rendering>,
) {
    let WorldFed { feeder, fades, .. } = &mut *fed;
    let renderer = &mut **rendering;
    let world = &gx.world;
    feeder.retain(renderer, |region| match region {
        Region::Cell(k) => world.cells.contains_key(k),
        Region::Building(e) => world.wmos.contains_key(e),
        Region::Props(e) => world.props.contains_key(e),
        Region::Ground(_) | Region::FarGround(_) | Region::Model(_) => true,
    });
    fades.retain(|k, _| world.cells.contains_key(k));
    let lamp_things = &mut lamp_things.0;
    lamp_things.retain(|lamp, _| lamps.contains(*lamp));
    let mut find = |lamp: (Entity, &GlobalTransform), draw: &GxCellDraw| {
        if let Some(thing) = thing_around(draw, lamp.1.translation()) {
            lamp_things.insert(lamp.0, thing);
        }
    };
    let cells = world.cells.iter().map(|(k, d)| (Region::Cell(*k), d));
    let buildings = world.wmos.iter().map(|(e, d)| (Region::Building(*e), d));
    let props = world.props.iter().map(|(e, d)| (Region::Props(*e), d));
    // Props last: where a lamp stands in a prop and in a piece of the building, it is the prop's.
    for (region, draw) in buildings.chain(cells).chain(props) {
        let version = version_of(draw.mesh.id());
        if feeder.has(region, version) {
            new_lamps.iter().for_each(|lamp| find(lamp, draw));
            continue;
        }
        let Some(objects) = objects(draw, &colors) else {
            continue;
        };
        feeder.feed(renderer, region, version, objects);
        lamps.iter().for_each(|lamp| find(lamp, draw));
        if let Region::Cell(k) = region {
            fades.remove(&k);
        }
    }
    for (key, draw) in &world.cells {
        let Some(cell) = gx.cells.get(key) else {
            continue;
        };
        let told = feeder.has(Region::Cell(*key), version_of(draw.mesh.id()));
        if !told || fades.get(key) == Some(&cell.fade_rev) {
            continue;
        }
        fades.insert(*key, cell.fade_rev);
        let mut gone = vec![false; draw.draws.len()];
        for f in cell.faders.values() {
            if matches!(f.state, FaderState::Gone) {
                for &i in &f.items {
                    if let Some(g) = gone.get_mut(usize::from(i)) {
                        *g = true;
                    }
                }
            }
        }
        feeder.show(renderer, Region::Cell(*key), |i| !gone[i]);
    }
}

#[cfg(test)]
mod tests {
    use super::super::testkit::{batch_of, object, tri};
    use super::super::{bake, GxFadeSeed};
    use super::*;
    use bevy::asset::AssetPlugin;
    use formats::ModelBlend;

    /// What the interface counted: objects, meshes and materials now registered, and updates.
    fn held(meter: &renderer::Meter) -> [u64; 4] {
        let c = meter.counts();
        [
            c.create_instance - c.release_instance,
            c.create_mesh - c.release_mesh,
            c.create_material - c.release_material,
            c.update_instance,
        ]
    }

    #[test]
    fn scenery_is_registered_once_hidden_when_gone_and_released_when_it_unloads() {
        let (adapter, _) = bevy_adapter::new(
            bevy_adapter::Slot::new(Update, crate::Delivery::Sky),
            bevy_adapter::Slot::new(Update, crate::Delivery::Light),
        );
        let counted = renderer::Counting::new(adapter);
        let meter = counted.meter();
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Mesh>()
            .init_resource::<StaticGx>()
            .init_resource::<WorldFed>()
            .init_resource::<LampThings>()
            .insert_resource(crate::Rendering::new(counted))
            .add_systems(Update, (bake::flush_static_gx, feed_scenery).chain());
        let g = tri([0.0; 3]);
        {
            let mut gx = app.world_mut().resource_mut::<StaticGx>();
            for uid in 1..=3 {
                let o = object(uid);
                let mut b = batch_of(&o, &g, Vec3::splat(uid as f32), None, ModelBlend::Opaque);
                b.fade = (uid == 2).then(|| GxFadeSeed {
                    radius: 0.4,
                    local_center: Vec3::ZERO,
                    stat_mesh: Handle::default(),
                    aabb: None,
                    cutout: Handle::default(),
                    blend: Handle::default(),
                });
                assert!(gx.divert(b));
            }
            gx.flush_now();
        }
        app.update();
        assert_eq!(held(&meter), [3, 3, 1, 0], "one material between them");
        app.update();
        assert_eq!(meter.counts().create_instance, 3, "registered once");

        // It fades out, and comes back.
        for (state, updates) in [(FaderState::Gone, 1), (FaderState::Steady, 2)] {
            let mut gx = app.world_mut().resource_mut::<StaticGx>();
            let cell = gx.cells.get_mut(&(0, 0)).unwrap();
            cell.faders.get_mut(&2).unwrap().state = state;
            cell.fade_rev += 1;
            app.update();
            assert_eq!(held(&meter), [3, 3, 1, updates]);
        }

        app.world_mut().resource_mut::<StaticGx>().clear();
        app.update();
        assert_eq!(held(&meter), [0, 0, 0, 2], "all of it is released");
    }
}
