//! What every placement of a WMO root shares and none of them changes — its liquid surfaces and
//! the openings its daylight fixtures stand in — built once per root, off the main thread.
//!
//! Both are functions of the model alone, and both were paid on the main thread by each placement
//! in the frame it spawned: 1-13 ms of opening selection for a building with rooms (the Stormwind
//! barracks 12.7, a ruined temple 11.7, the Goldshire inn 5.5 — twice, there being two of it) and
//! 1.5-15 ms of liquid meshes for a wet one (a mushroom cave's three pools 5.7). A placement now
//! waits for its root's [`WmoPrebuilt`] the way it waits for its forms, and every placement of a
//! root draws the same pool meshes; while the view is not paced (the loading cover, a capture)
//! nothing waits and the build runs where it always did.

use std::collections::HashMap;
use std::sync::Arc;

use benilla_assets::WmoModel;
use benilla_formats::{
    LiquidMesh, PortalGraph, RenderSubmesh, WmoBatchClass, WmoGroupInfo, WmoPortalInfo,
    WmoPortalRef,
};
use bevy::prelude::*;
use bevy::tasks::{block_on, futures_lite::future, AsyncComputeTaskPool, Task};

use crate::lighting::{BleedSeed, DaylightSeed};
use crate::liquid::{build_wmo_liquids, WmoLiquidBuild, WmoLiquids};

/// One WMO root's placement-independent spawn inputs.
pub(crate) struct WmoPrebuilt {
    /// The root's liquid surfaces, a mesh per wet group.
    pub(super) liquids: WmoLiquids,
    /// The exterior-facing openings that take a daylight fixture.
    pub(super) day: Vec<DaylightSeed>,
    /// The interior doorways that take a bleed fixture.
    pub(super) bleed: Vec<BleedSeed>,
}

/// A [`WmoPrebuilt`] as its build leaves it, the meshes not yet in the asset store.
struct Built {
    liquids: WmoLiquidBuild,
    day: Vec<DaylightSeed>,
    bleed: Vec<BleedSeed>,
}

impl Built {
    fn land(self, meshes: &mut Assets<Mesh>) -> Arc<WmoPrebuilt> {
        Arc::new(WmoPrebuilt {
            liquids: self.liquids.land(meshes),
            day: self.day,
            bleed: self.bleed,
        })
    }
}

/// The [`WmoPrebuilt`] of every loaded WMO root a placement has asked for.
#[derive(Resource, Default)]
pub(crate) struct WmoPrebuilds {
    by_model: HashMap<AssetId<WmoModel>, Stage>,
    /// The `daylightWindowSplit` the kept openings were selected under.
    window_split: bool,
}

enum Stage {
    Building(Task<Built>),
    Ready(Arc<WmoPrebuilt>),
}

impl WmoPrebuilds {
    /// Drop what no longer stands: every root's build when `daylightWindowSplit` has moved (a
    /// change applies to WMOs spawned afterwards), and the builds of unloaded roots.
    pub(super) fn sweep(&mut self, wmos: &Assets<WmoModel>) {
        let window_split = crate::lighting::window_split();
        if self.window_split != window_split {
            self.window_split = window_split;
            self.by_model.clear();
        }
        self.by_model.retain(|id, _| wmos.contains(*id));
    }

    /// `model`'s prebuilt half, or `None` while it builds. Never `None` unless `paced`.
    pub(super) fn require(
        &mut self,
        id: AssetId<WmoModel>,
        model: &WmoModel,
        paced: bool,
        meshes: &mut Assets<Mesh>,
    ) -> Option<Arc<WmoPrebuilt>> {
        let stage = self.by_model.entry(id).or_insert_with(|| {
            if paced {
                let inputs = Inputs::of(model);
                Stage::Building(AsyncComputeTaskPool::get().spawn(async move { inputs.build() }))
            } else {
                Stage::Ready(
                    prebuild(
                        &model.group_liquids,
                        &model.material_diff_color,
                        &model.group_bounds,
                        PortalGraph {
                            vertices: &model.portal_vertices,
                            infos: &model.portal_infos,
                            refs: &model.portal_refs,
                            slices: &super::fx::portal_slices(model),
                        },
                        model
                            .submeshes
                            .iter()
                            .zip(model.submesh_group.iter())
                            .map(|(s, g)| (*g, s.wmo_batch, &*s.geometry)),
                    )
                    .land(meshes),
                )
            }
        });
        if let Stage::Building(task) = stage {
            let built = if paced {
                block_on(future::poll_once(task))?
            } else {
                block_on(task)
            };
            *stage = Stage::Ready(built.land(meshes));
        }
        match stage {
            Stage::Ready(built) => Some(built.clone()),
            Stage::Building(_) => None,
        }
    }
}

/// The parts of a [`WmoModel`] a [`prebuild`] reads, owned so a task can take them. The render
/// geometry is shared with the asset; the rest is small.
struct Inputs {
    group_liquids: Vec<Option<LiquidMesh>>,
    material_diff_color: Vec<[f32; 3]>,
    groups: Vec<WmoGroupInfo>,
    portal_vertices: Vec<[f32; 3]>,
    portal_infos: Vec<WmoPortalInfo>,
    portal_refs: Vec<WmoPortalRef>,
    slices: Vec<(u16, u16)>,
    batches: Vec<(u16, Option<WmoBatchClass>, Arc<RenderSubmesh>)>,
}

impl Inputs {
    fn of(model: &WmoModel) -> Self {
        Self {
            group_liquids: model.group_liquids.clone(),
            material_diff_color: model.material_diff_color.clone(),
            groups: model.group_bounds.clone(),
            portal_vertices: model.portal_vertices.clone(),
            portal_infos: model.portal_infos.clone(),
            portal_refs: model.portal_refs.clone(),
            slices: super::fx::portal_slices(model),
            batches: model
                .submeshes
                .iter()
                .zip(model.submesh_group.iter())
                .map(|(s, g)| (*g, s.wmo_batch, s.geometry.clone()))
                .collect(),
        }
    }

    fn build(&self) -> Built {
        prebuild(
            &self.group_liquids,
            &self.material_diff_color,
            &self.groups,
            PortalGraph {
                vertices: &self.portal_vertices,
                infos: &self.portal_infos,
                refs: &self.portal_refs,
                slices: &self.slices,
            },
            self.batches.iter().map(|(g, class, s)| (*g, *class, &**s)),
        )
    }
}

/// Build one root's [`WmoPrebuilt`], short of the asset store. `batches` is every render batch of
/// the root as its group, its MOBA class and its geometry.
fn prebuild<'a>(
    group_liquids: &[Option<LiquidMesh>],
    material_diff_color: &[[f32; 3]],
    groups: &[WmoGroupInfo],
    portals: PortalGraph<'_>,
    batches: impl Iterator<Item = (u16, Option<WmoBatchClass>, &'a RenderSubmesh)>,
) -> Built {
    // MONKEY (portal bleed): one selection call for both lanes -- the exterior-facing openings that
    // get the SUN and the interior<->interior doorways that get the ROOM NEXT DOOR -- ranked by area
    // against each other, so the eight slots go to this building's biggest openings whichever kind
    // they are. The APERTURE seed's input is every render batch as `(group, EXT-class?, points)`.
    let (day, bleed) = crate::lighting::placement_openings(
        groups,
        portals,
        batches.map(|(g, class, s)| {
            (
                g,
                matches!(class, Some(WmoBatchClass::Ext)),
                &s.positions[..],
            )
        }),
    );
    Built {
        liquids: build_wmo_liquids(
            group_liquids,
            // Interior (`MOGI & 0x48 == 0`): the pool takes the room's fog.
            |gi| groups.get(gi).is_some_and(|g| g.interior),
            material_diff_color,
        ),
        day,
        bleed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use benilla_formats::LiquidKind;
    use bevy::tasks::TaskPool;

    /// A root with one wet group: a 2x2 sheet of still water.
    fn a_wet_root() -> WmoModel {
        WmoModel {
            group_liquids: vec![
                None,
                Some(LiquidMesh {
                    grid: [2, 2],
                    wet: vec![true],
                    shared: vec![false],
                    positions: vec![
                        [0.0, 0.0, 5.0],
                        [8.0, 0.0, 5.0],
                        [0.0, 8.0, 5.0],
                        [8.0, 8.0, 5.0],
                    ],
                    uvs: vec![[0.0, 0.0]; 4],
                    depths: vec![1.0; 4],
                    indices: vec![0, 1, 2, 1, 3, 2],
                    sound_nibble: 0,
                    material_id: None,
                    kind: LiquidKind::Still,
                }),
            ],
            ..Default::default()
        }
    }

    /// Unpaced, a root's prebuilt half answers in the call that first asks: a capture and the
    /// loading cover spawn a building in the frame they always did.
    #[test]
    fn an_unpaced_view_never_waits_for_a_prebuild() {
        let mut wmos = Assets::<WmoModel>::default();
        let mut meshes = Assets::<Mesh>::default();
        let handle = wmos.add(a_wet_root());
        let mut prebuilds = WmoPrebuilds::default();
        let model = wmos.get(&handle).expect("just added");
        let built = prebuilds
            .require(handle.id(), model, false, &mut meshes)
            .expect("unpaced: built where it stands");
        assert_eq!(
            meshes.len(),
            1,
            "the wet group's mesh, and none for the dry one"
        );
        let again = prebuilds
            .require(handle.id(), model, false, &mut meshes)
            .expect("kept");
        assert!(Arc::ptr_eq(&built, &again), "one build per root");
        assert_eq!(meshes.len(), 1, "a second placement adds no mesh");
    }

    /// Paced, the build is a task the placement waits on, and it lands as the same one build;
    /// a view that stops being paced mid-build takes it there and then.
    #[test]
    fn a_paced_view_waits_and_an_unpaced_one_takes_the_build_in_flight() {
        AsyncComputeTaskPool::get_or_init(TaskPool::new);
        let mut wmos = Assets::<WmoModel>::default();
        let mut meshes = Assets::<Mesh>::default();
        let handle = wmos.add(a_wet_root());
        let mut prebuilds = WmoPrebuilds::default();
        let model = wmos.get(&handle).expect("just added");
        // The first paced call can only start the task or find it already done; either way no
        // mesh is added before the build lands.
        let first = prebuilds.require(handle.id(), model, true, &mut meshes);
        assert_eq!(meshes.len(), usize::from(first.is_some()));
        let landed = prebuilds
            .require(handle.id(), model, false, &mut meshes)
            .expect("unpaced: the task is waited out");
        assert_eq!(meshes.len(), 1);
        if let Some(first) = first {
            assert!(Arc::ptr_eq(&first, &landed));
        }
    }

    /// A root that unloads takes its build with it, and a moved `daylightWindowSplit` every
    /// build: the openings kept were selected under the old one.
    #[test]
    fn a_sweep_drops_the_builds_of_unloaded_roots() {
        let mut wmos = Assets::<WmoModel>::default();
        let mut meshes = Assets::<Mesh>::default();
        let handle = wmos.add(a_wet_root());
        let mut prebuilds = WmoPrebuilds::default();
        prebuilds.sweep(&wmos);
        let model = wmos.get(&handle).expect("just added");
        prebuilds.require(handle.id(), model, false, &mut meshes);
        prebuilds.sweep(&wmos);
        assert_eq!(prebuilds.by_model.len(), 1, "a loaded root keeps its build");
        prebuilds.window_split = !prebuilds.window_split;
        prebuilds.sweep(&wmos);
        assert!(prebuilds.by_model.is_empty(), "the split moved");
        prebuilds.require(handle.id(), model, false, &mut meshes);
        wmos.remove(&handle);
        prebuilds.sweep(&wmos);
        assert!(prebuilds.by_model.is_empty(), "the root is gone");
    }
}
