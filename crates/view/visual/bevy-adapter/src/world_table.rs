//! The world table, the side the calls write: every mesh, material and instance the game has
//! registered, and which of them changed since the graphics card last heard
//! (docs/architecture/l3-sun-shadows.md).
//!
//! Plain bookkeeping with no engine in it: handles, who still uses what, and the changes.
//! [`super::picker`] takes the changes out once a frame and keeps the table on the graphics card.

use std::collections::BTreeSet;

use render_records::{
    Blend, CreateError, InstanceChange, InstanceData, InstanceHandle, MaterialData, MaterialHandle,
    MeshHandle, TextureHandle, Wind,
};
use renderer::{MeshData, TextureData};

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
    /// The point it sways about in the wind, in the world.
    pub foot: [f32; 3],
    /// Its bones' first row in their memory.
    pub first_row: u32,
    /// How many bones it has; 0 when it is not posed.
    pub bones: u32,
    /// How far a posed shape reaches from the object's place (yards).
    pub reach: f32,
    /// The thing it is a part of; 0 for none.
    pub belongs_to: u32,
    pub unused: u32,
}

/// A material's row: all the near map and the rays need of it. All zero casts nothing.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct MaterialRow {
    /// [`SOLID`], [`CUTOUT`], or 0 where it casts no shadow.
    pub casts: u32,
    /// The texture a cutout is cut to, by its row.
    pub texture: u32,
    /// 1 where it sways in the wind, as leaves do.
    pub sways: u32,
    /// 1 where its back is drawn as its front is.
    pub two_sided: u32,
    /// The share of red, green and blue light it sends back.
    pub color: [f32; 3],
    pub unused: u32,
}

/// [`MaterialRow::casts`]: the whole surface stops light.
pub(crate) const SOLID: u32 = 1;
/// [`MaterialRow::casts`]: the surface stops light where its texture is not see-through.
pub(crate) const CUTOUT: u32 = 2;

/// What changed since the last time: each row's number and what it holds now.
#[derive(Default)]
pub(crate) struct Changes {
    pub meshes: Vec<(u32, Option<MeshData>)>,
    pub textures: Vec<(u32, Option<TextureData>)>,
    pub materials: Vec<(u32, MaterialRow)>,
    pub instances: Vec<(u32, InstanceRow)>,
}

/// How many of each the game holds a live handle to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Held {
    pub meshes: u64,
    pub textures: u64,
    pub materials: u64,
    pub instances: u64,
}

struct Slot<T> {
    generation: u32,
    value: Option<T>,
    /// What uses it: instances, or for a texture materials. A released value stays until the last of them goes.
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

    /// Retires a live handle; one that was not changes nothing. The value goes now, and is returned,
    /// or with its last user.
    fn release(&mut self, index: u32, generation: u32) -> Option<T> {
        let slot = self.live(index, generation)?;
        slot.generation = slot.generation.wrapping_add(1);
        slot.released = true;
        self.held -= 1;
        self.free_if_done(index)
    }

    /// One user fewer; the value, when that frees it.
    fn stop_using(&mut self, index: u32) -> Option<T> {
        self.slots[index as usize].users -= 1;
        self.free_if_done(index)
    }

    fn free_if_done(&mut self, index: u32) -> Option<T> {
        let slot = &mut self.slots[index as usize];
        if slot.released && slot.users == 0 {
            self.free.push(index);
            self.changed.insert(index);
            return slot.value.take();
        }
        None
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
    textures: Slots<TextureData>,
    materials: Slots<MaterialData>,
    instances: Slots<(InstanceData, bool)>,
}

/// How a surface is drawn into the near map. Glows, glass and the sky's own picture stop no light. A
/// leaf or a fence is cut out of its card by its texture; without one it casts nothing, for the whole
/// card would.
fn row(m: &MaterialData) -> MaterialRow {
    let casts = match m.blend {
        _ if m.draw_at_infinity => 0,
        Blend::Opaque => SOLID,
        Blend::Cutout if m.base_color_texture != TextureHandle::NONE => CUTOUT,
        _ => 0,
    };
    MaterialRow {
        casts,
        texture: if casts == CUTOUT {
            m.base_color_texture.index
        } else {
            0
        },
        // Only leaves sway in their shadows: they are cutouts, all of them.
        sways: u32::from(casts == CUTOUT && m.wind == Wind::Tree),
        two_sided: u32::from(m.two_sided),
        color: m.average_color,
        unused: 0,
    }
}

impl WorldTable {
    pub fn create_mesh(&mut self, mesh: MeshData) -> Result<MeshHandle, CreateError> {
        if mesh.indices.as_ref().is_some_and(|r| r.is_empty()) {
            return Err(CreateError::EmptyMesh);
        }
        let (index, generation) = self.meshes.create(mesh);
        Ok(MeshHandle { index, generation })
    }

    pub fn create_texture(&mut self, texture: TextureData) -> Result<TextureHandle, CreateError> {
        let (index, generation) = self.textures.create(texture);
        Ok(TextureHandle { index, generation })
    }

    pub fn create_material(
        &mut self,
        material: MaterialData,
    ) -> Result<MaterialHandle, CreateError> {
        let texture = material.base_color_texture;
        if texture != TextureHandle::NONE {
            let Some(t) = self.textures.live(texture.index, texture.generation) else {
                return Err(CreateError::StaleTexture);
            };
            t.users += 1;
        }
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
            data.foot = change.foot;
        }
        if change.changed & InstanceChange::POSE != 0 {
            data.pose = change.pose;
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

    pub fn release_texture(&mut self, handle: TextureHandle) {
        self.textures.release(handle.index, handle.generation);
    }

    pub fn release_material(&mut self, handle: MaterialHandle) {
        let gone = self.materials.release(handle.index, handle.generation);
        self.let_texture_go(gone);
    }

    /// A material that is gone uses its texture no more.
    fn let_texture_go(&mut self, gone: Option<MaterialData>) {
        let texture = gone.map_or(TextureHandle::NONE, |m| m.base_color_texture);
        if texture != TextureHandle::NONE {
            self.textures.stop_using(texture.index);
        }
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
            let gone = self.materials.stop_using(material);
            self.let_texture_go(gone);
        }
    }

    pub fn held(&self) -> Held {
        Held {
            meshes: self.meshes.held,
            textures: self.textures.held,
            materials: self.materials.held,
            instances: self.instances.held,
        }
    }

    pub fn take_changes(&mut self) -> Changes {
        Changes {
            meshes: self.meshes.take_changes(|m| m.cloned()),
            textures: self.textures.take_changes(|t| t.cloned()),
            materials: self
                .materials
                .take_changes(|m| m.map_or_else(MaterialRow::default, row)),
            instances: self.instances.take_changes(|i| {
                i.map_or_else(InstanceRow::default, |(d, visible)| InstanceRow {
                    placement: d.placement.rows,
                    mesh: d.mesh.index,
                    material: d.material.index,
                    visible: u32::from(*visible),
                    mover: 0,
                    foot: d.foot,
                    first_row: d.pose.first_row,
                    bones: d.pose.bones,
                    reach: d.pose.reach,
                    belongs_to: d.belongs_to,
                    unused: 0,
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
            bones: None,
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
                foot: [0.0; 3],
                pose: Default::default(),
                belongs_to: 0,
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
            foot: [0.0; 3],
            pose: Default::default(),
            belongs_to: 0,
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
    fn solid_surfaces_cast_whole_and_cards_by_their_texture() {
        let mut t = WorldTable::default();
        let texture = t
            .create_texture(TextureData {
                shared: bevy::asset::Handle::default(),
            })
            .unwrap();
        let of = |blend, base_color_texture| {
            row(&MaterialData {
                blend,
                base_color_texture,
                wind: Wind::Tree,
                ..Default::default()
            })
        };
        let none = TextureHandle::NONE;
        assert_eq!(of(Blend::Opaque, none).casts, SOLID);
        let card = of(Blend::Cutout, texture);
        assert_eq!((card.casts, card.texture, card.sways), (CUTOUT, 0, 1));
        assert_eq!(of(Blend::Cutout, none).casts, 0);
        assert_eq!(of(Blend::Additive, texture).casts, 0);
        assert_eq!(of(Blend::Blended, texture).casts, 0);
    }

    #[test]
    fn a_texture_released_in_use_stays_until_its_last_material_goes() {
        let mut t = WorldTable::default();
        let texture = t
            .create_texture(TextureData {
                shared: bevy::asset::Handle::default(),
            })
            .unwrap();
        let data = MaterialData {
            blend: Blend::Cutout,
            base_color_texture: texture,
            ..Default::default()
        };
        let material = t.create_material(data).unwrap();
        let mesh = t.create_mesh(mesh()).unwrap();
        let instance = t
            .create_instance(InstanceData {
                mesh,
                material,
                placement: Placement::default(),
                foot: [0.0; 3],
                pose: Default::default(),
                belongs_to: 0,
            })
            .unwrap();
        t.take_changes();
        t.release_texture(texture);
        assert_eq!(t.held().textures, 0, "the handle is dead at once");
        assert_eq!(t.create_material(data), Err(CreateError::StaleTexture));
        t.release_material(material);
        assert!(t.take_changes().textures.is_empty(), "still in use");
        t.release_instance(instance);
        let gone = t.take_changes().textures;
        assert!(gone.len() == 1 && gone[0].1.is_none());
    }
}
