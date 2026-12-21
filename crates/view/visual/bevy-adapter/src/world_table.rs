//! The world table, the side the calls write: every mesh, material and instance the game has
//! registered, and which of them changed since the graphics card last heard
//! (docs/architecture/l3-sun-shadows.md).
//!
//! Plain bookkeeping with no engine in it: handles, who still uses what, and the changes.
//! [`super::picker`] takes the changes out once a frame and keeps the table on the graphics card.

use std::collections::BTreeSet;

use render_records::{
    Blend, CreateError, InstanceChange, InstanceData, InstanceHandle, MaterialData, MaterialHandle,
    MeshHandle,
};
use renderer::MeshData;

/// An instance's row on the graphics card. All zero is a row no object uses.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct InstanceRow {
    pub placement: [[f32; 4]; 3],
    pub mesh: u32,
    pub material: u32,
    pub visible: u32,
    /// 1 for a mover (set by the picker's table, `picker.rs`): drawn each frame on top of the kept picture.
    pub mover: u32,
}

/// What changed since the last time: each row's number and what it holds now.
#[derive(Default)]
pub(crate) struct Changes {
    pub meshes: Vec<(u32, Option<MeshData>)>,
    /// 1 where the material casts a shadow, else 0.
    pub materials: Vec<(u32, u32)>,
    pub instances: Vec<(u32, InstanceRow)>,
}

/// How many of each the game holds a live handle to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Held {
    pub meshes: u64,
    pub materials: u64,
    pub instances: u64,
}

struct Slot<T> {
    generation: u32,
    value: Option<T>,
    /// Instances that use it. A released value stays until the last of them goes.
    users: u32,
    released: bool,
}

struct Slots<T> {
    slots: Vec<Slot<T>>,
    free: Vec<u32>,
    changed: BTreeSet<u32>,
    held: u64,
}

impl<T> Default for Slots<T> {
    fn default() -> Self {
        Self {
            slots: Vec::new(),
            free: Vec::new(),
            changed: BTreeSet::new(),
            held: 0,
        }
    }
}

impl<T> Slots<T> {
    fn create(&mut self, value: T) -> (u32, u32) {
        let index = self.free.pop().unwrap_or_else(|| {
            self.slots.push(Slot {
                generation: 0,
                value: None,
                users: 0,
                released: false,
            });
            u32::try_from(self.slots.len() - 1).expect("the world table holds under 2^32 rows")
        });
        let slot = &mut self.slots[index as usize];
        slot.value = Some(value);
        slot.released = false;
        self.held += 1;
        self.changed.insert(index);
        (index, slot.generation)
    }

    /// The slot a live handle names.
    fn live(&mut self, index: u32, generation: u32) -> Option<&mut Slot<T>> {
        self.slots
            .get_mut(index as usize)
            .filter(|s| s.generation == generation && s.value.is_some() && !s.released)
    }

    /// Retires a live handle; `false` when it was not one. The value goes now, or with its last
    /// user.
    fn release(&mut self, index: u32, generation: u32) -> bool {
        let Some(slot) = self.live(index, generation) else {
            return false;
        };
        slot.generation = slot.generation.wrapping_add(1);
        slot.released = true;
        self.held -= 1;
        self.free_if_done(index);
        true
    }

    fn stop_using(&mut self, index: u32) {
        self.slots[index as usize].users -= 1;
        self.free_if_done(index);
    }

    fn free_if_done(&mut self, index: u32) {
        let slot = &mut self.slots[index as usize];
        if slot.released && slot.users == 0 {
            slot.value = None;
            self.free.push(index);
            self.changed.insert(index);
        }
    }

    fn take_changes<R>(&mut self, row: impl Fn(Option<&T>) -> R) -> Vec<(u32, R)> {
        std::mem::take(&mut self.changed)
            .into_iter()
            .map(|i| (i, row(self.slots[i as usize].value.as_ref())))
            .collect()
    }
}

/// Every mesh, material and instance the game has registered.
#[derive(Default)]
pub(crate) struct WorldTable {
    meshes: Slots<MeshData>,
    materials: Slots<MaterialData>,
    instances: Slots<(InstanceData, bool)>,
}

/// Whether an object is drawn into the near map: a solid one. Glows, glass and the sky's own
/// picture stop no light; a leaf or a fence cut out of its card joins with its texture (L3.3),
/// for without it the whole card would cast.
fn casts(m: &MaterialData) -> bool {
    m.blend == Blend::Opaque && !m.draw_at_infinity
}

impl WorldTable {
    pub fn create_mesh(&mut self, mesh: MeshData) -> Result<MeshHandle, CreateError> {
        if mesh.indices.as_ref().is_some_and(|r| r.is_empty()) {
            return Err(CreateError::EmptyMesh);
        }
        let (index, generation) = self.meshes.create(mesh);
        Ok(MeshHandle { index, generation })
    }

    pub fn create_material(
        &mut self,
        material: MaterialData,
    ) -> Result<MaterialHandle, CreateError> {
        let (index, generation) = self.materials.create(material);
        Ok(MaterialHandle { index, generation })
    }

    pub fn create_instance(
        &mut self,
        instance: InstanceData,
    ) -> Result<InstanceHandle, CreateError> {
        let (mesh, material) = (instance.mesh, instance.material);
        if self.meshes.live(mesh.index, mesh.generation).is_none() {
            return Err(CreateError::StaleMesh);
        }
        let Some(m) = self.materials.live(material.index, material.generation) else {
            return Err(CreateError::StaleMaterial);
        };
        m.users += 1;
        self.meshes.slots[mesh.index as usize].users += 1;
        let (index, generation) = self.instances.create((instance, true));
        Ok(InstanceHandle { index, generation })
    }

    pub fn update_instance(&mut self, handle: InstanceHandle, change: InstanceChange) {
        let Some(slot) = self.instances.live(handle.index, handle.generation) else {
            return;
        };
        let Some((data, visible)) = slot.value.as_mut() else {
            return;
        };
        let before = (*data, *visible);
        if change.changed & InstanceChange::PLACEMENT != 0 {
            data.placement = change.placement;
        }
        if change.changed & InstanceChange::VISIBLE != 0 {
            *visible = change.visible;
        }
        if before != (*data, *visible) {
            self.instances.changed.insert(handle.index);
        }
    }

    pub fn release_mesh(&mut self, handle: MeshHandle) {
        self.meshes.release(handle.index, handle.generation);
    }

    pub fn release_material(&mut self, handle: MaterialHandle) {
        self.materials.release(handle.index, handle.generation);
    }

    pub fn release_instance(&mut self, handle: InstanceHandle) {
        let used = self
            .instances
            .live(handle.index, handle.generation)
            .and_then(|s| s.value.as_ref())
            .map(|(d, _)| (d.mesh.index, d.material.index));
        if let Some((mesh, material)) = used {
            self.instances.release(handle.index, handle.generation);
            self.meshes.stop_using(mesh);
            self.materials.stop_using(material);
        }
    }

    pub fn held(&self) -> Held {
        Held {
            meshes: self.meshes.held,
            materials: self.materials.held,
            instances: self.instances.held,
        }
    }

    pub fn take_changes(&mut self) -> Changes {
        Changes {
            meshes: self.meshes.take_changes(|m| m.cloned()),
            materials: self
                .materials
                .take_changes(|m| u32::from(m.is_some_and(casts))),
            instances: self.instances.take_changes(|i| {
                i.map_or_else(InstanceRow::default, |(d, visible)| InstanceRow {
                    placement: d.placement.rows,
                    mesh: d.mesh.index,
                    material: d.material.index,
                    visible: u32::from(*visible),
                    mover: 0,
                })
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use render_records::{Bounds, Placement};

    fn mesh() -> MeshData {
        MeshData {
            shared: bevy::asset::Handle::default(),
            indices: Some(0..3),
            bounds: Bounds::default(),
        }
    }

    fn object(t: &mut WorldTable) -> (MeshHandle, MaterialHandle, InstanceHandle) {
        let mesh = t.create_mesh(mesh()).unwrap();
        let material = t.create_material(MaterialData::default()).unwrap();
        let instance = t
            .create_instance(InstanceData {
                mesh,
                material,
                placement: Placement::default(),
            })
            .unwrap();
        (mesh, material, instance)
    }

    #[test]
    fn a_released_number_comes_back_under_a_new_generation() {
        let mut t = WorldTable::default();
        let (_, _, a) = object(&mut t);
        t.release_instance(a);
        let (_, _, b) = object(&mut t);
        assert_eq!(a.index, b.index);
        assert_ne!(a.generation, b.generation);
        // The old handle touches nothing.
        t.take_changes();
        t.release_instance(a);
        t.update_instance(
            a,
            InstanceChange {
                changed: InstanceChange::VISIBLE,
                ..Default::default()
            },
        );
        assert_eq!(t.held().instances, 1);
        assert!(t.take_changes().instances.is_empty());
    }

    #[test]
    fn a_mesh_released_in_use_stays_until_its_last_instance_goes() {
        let mut t = WorldTable::default();
        let (m, _, i) = object(&mut t);
        t.take_changes();
        t.release_mesh(m);
        assert_eq!(t.held().meshes, 0, "the handle is dead at once");
        assert!(t.take_changes().meshes.is_empty(), "the mesh is not gone");
        assert_ne!(t.create_mesh(mesh()).unwrap().index, m.index);
        t.take_changes();
        t.release_instance(i);
        let gone = t.take_changes().meshes;
        assert_eq!(gone.len(), 1);
        assert!(gone[0].0 == m.index && gone[0].1.is_none());
    }

    #[test]
    fn a_create_that_cannot_work_says_why_and_creates_nothing() {
        let mut t = WorldTable::default();
        let (mesh_handle, material, i) = object(&mut t);
        let empty = MeshData {
            indices: Some(5..5),
            ..mesh()
        };
        assert_eq!(t.create_mesh(empty), Err(CreateError::EmptyMesh));
        t.release_instance(i);
        t.release_mesh(mesh_handle);
        let data = InstanceData {
            mesh: mesh_handle,
            material,
            placement: Placement::default(),
        };
        assert_eq!(t.create_instance(data), Err(CreateError::StaleMesh));
        assert_eq!(
            t.held(),
            Held {
                materials: 1,
                ..Held::default()
            }
        );
    }

    #[test]
    fn an_update_sends_only_what_really_changed() {
        let mut t = WorldTable::default();
        let (_, _, i) = object(&mut t);
        t.take_changes();
        let show = |visible| InstanceChange {
            changed: InstanceChange::VISIBLE,
            visible,
            ..Default::default()
        };
        t.update_instance(i, show(true));
        assert!(t.take_changes().instances.is_empty(), "already visible");
        t.update_instance(i, show(false));
        let rows = t.take_changes().instances;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].1.visible, 0);
    }

    #[test]
    fn solid_surfaces_cast_and_cards_and_glows_do_not() {
        let blend = |blend| MaterialData {
            blend,
            ..Default::default()
        };
        assert!(casts(&blend(Blend::Opaque)) && !casts(&blend(Blend::Cutout)));
        assert!(!casts(&blend(Blend::Additive)) && !casts(&blend(Blend::Blended)));
    }
}
