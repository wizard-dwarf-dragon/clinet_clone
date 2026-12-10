//! What every placement of a WMO root shares and none of them changes — its liquid surfaces —
//! built once per root, off the main thread.
//!
//! A function of the model alone, once paid on the main thread by each placement in the frame it
//! spawned: 1.5-15 ms of liquid meshes for a wet one (a mushroom cave's three pools 5.7). A
//! placement now waits for its root's [`WmoPrebuilt`] the way it waits for its forms, and every
//! placement of a root draws the same pool meshes; while the view is not paced (the loading cover,
//! a capture) nothing waits and the build runs where it always did. (MODERN lighting, step A: the
//! daylight and doorway-bleed openings it also selected are gone with those fixtures.)

use std::collections::HashMap;
use std::sync::Arc;

use benilla_assets::WmoModel;
use benilla_formats::LiquidMesh;
use bevy::prelude::*;
use bevy::tasks::{block_on, futures_lite::future, AsyncComputeTaskPool, Task};

use crate::liquid::{build_wmo_liquids, WmoLiquidBuild, WmoLiquids};

/// One WMO root's placement-independent spawn inputs.
pub(crate) struct WmoPrebuilt {
    /// The root's liquid surfaces, a mesh per wet group.
    pub(super) liquids: WmoLiquids,
}

/// A [`WmoPrebuilt`] as its build leaves it, the meshes not yet in the asset store.
struct Built {
    liquids: WmoLiquidBuild,
}

impl Built {
    fn land(self, meshes: &mut Assets<Mesh>) -> Arc<WmoPrebuilt> {
        Arc::new(WmoPrebuilt {
            liquids: self.liquids.land(meshes),
        })
    }
}

/// The [`WmoPrebuilt`] of every loaded WMO root a placement has asked for.
#[derive(Resource, Default)]
pub(crate) struct WmoPrebuilds {
    by_model: HashMap<AssetId<WmoModel>, Stage>,
}

enum Stage {
    Building(Task<Built>),
    Ready(Arc<WmoPrebuilt>),
}

impl WmoPrebuilds {
    /// Drop the builds of unloaded roots.
    pub(super) fn sweep(&mut self, wmos: &Assets<WmoModel>) {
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

/// The parts of a [`WmoModel`] a [`prebuild`] reads, owned so a task can take them.
struct Inputs {
    group_liquids: Vec<Option<LiquidMesh>>,
    material_diff_color: Vec<[f32; 3]>,
    groups: Vec<benilla_formats::WmoGroupInfo>,
}

impl Inputs {
    fn of(model: &WmoModel) -> Self {
        Self {
            group_liquids: model.group_liquids.clone(),
            material_diff_color: model.material_diff_color.clone(),
            groups: model.group_bounds.clone(),
        }
    }

    fn build(&self) -> Built {
        prebuild(&self.group_liquids, &self.material_diff_color, &self.groups)
    }
}

/// Build one root's [`WmoPrebuilt`], short of the asset store.
fn prebuild(
    group_liquids: &[Option<LiquidMesh>],
    material_diff_color: &[[f32; 3]],
    groups: &[benilla_formats::WmoGroupInfo],
) -> Built {
    Built {
        liquids: build_wmo_liquids(
            group_liquids,
            // Interior (`MOGI & 0x48 == 0`): the pool takes the room's fog.
            |gi| groups.get(gi).is_some_and(|g| g.interior),
            material_diff_color,
        ),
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

    /// A root that unloads takes its build with it.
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
        wmos.remove(&handle);
        prebuilds.sweep(&wmos);
        assert!(prebuilds.by_model.is_empty(), "the root is gone");
    }
}
