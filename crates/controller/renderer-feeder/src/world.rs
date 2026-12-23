//! The feeder's handle cache for the world's objects (docs/architecture/l3-sun-shadows.md, step
//! L3.1): which of them the renderer was told about, and under which handles.
//!
//! The game loads and drops its world in regions: many objects whose shapes share one mesh. The
//! feeder registers a region's objects when it appears and releases them when it goes. It decides
//! nothing about what is seen.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use bevy::asset::AssetId;
use bevy::image::Image;
use bevy::log::warn;
use render_records::{
    CreateError, InstanceChange, InstanceData, InstanceHandle, MaterialData, MaterialHandle,
    MeshHandle, Placement, Pose, TextureHandle,
};
use renderer::{MeshData, Renderer, TextureData};

/// One object of a region.
pub struct Object {
    /// Its shape.
    pub mesh: MeshData,
    /// Its surface; the feeder names its texture in it.
    pub material: MaterialData,
    /// The texture that cuts it out, when it is a cutout.
    pub cutout: Option<TextureData>,
    /// Where it stands.
    pub placement: Placement,
    /// The point it sways about in the wind, in the world.
    pub foot: [f32; 3],
    /// How its shape is bent.
    pub pose: Pose,
    /// The thing it is a part of; 0 for none.
    pub belongs_to: u32,
}

struct Fed {
    /// The caller's mark of what was fed, to tell a region that was rebuilt.
    version: u64,
    /// In the region's order; `None` where the renderer refused the object.
    objects: Vec<Option<FedObject>>,
}

struct FedObject {
    mesh: MeshHandle,
    /// Its place in [`WorldFeeder::materials`].
    material: usize,
    instance: InstanceHandle,
    visible: bool,
    /// Where a posed object was last said to stand, and its bones to be.
    posed: (Placement, Pose),
}

struct FedMaterial {
    data: MaterialData,
    handle: MaterialHandle,
    /// The texture it names, by [`WorldFeeder::textures`]' key.
    texture: Option<AssetId<Image>>,
    users: u32,
}

struct FedTexture {
    handle: TextureHandle,
    users: u32,
}

/// What the renderer was told of the world, by region. `K` names a region.
pub struct WorldFeeder<K> {
    regions: HashMap<K, Fed>,
    /// Each distinct material is registered once, while an object uses it; a hole is free.
    materials: Vec<Option<FedMaterial>>,
    /// The holes in `materials`.
    free: Vec<usize>,
    /// Where to look for a material, by [`mark_of`].
    by_mark: HashMap<u64, Vec<usize>>,
    /// Each texture is registered once, while a material uses it.
    textures: HashMap<AssetId<Image>, FedTexture>,
}

/// A number equal for equal materials. Every field is named, so a new one cannot be left out.
pub fn mark_of(m: &MaterialData) -> u64 {
    let MaterialData {
        base_color_texture,
        blend,
        two_sided,
        depth_write,
        depth_test,
        unlit,
        vertex_colors,
        fog,
        uv_source,
        uv_offset,
        color_tint,
        emission,
        emission_when,
        emission_mask,
        emission_bloom,
        second_layer,
        relief,
        distance_fade,
        wind,
        sort_order,
        coplanar_layer,
        average_color,
        draw_at_infinity,
        indoors,
    } = m;
    let mut h = DefaultHasher::new();
    base_color_texture.hash(&mut h);
    (blend, two_sided, depth_write, depth_test, unlit).hash(&mut h);
    (vertex_colors, fog, uv_source, second_layer, relief, wind).hash(&mut h);
    (emission_when, emission_mask, emission_bloom).hash(&mut h);
    (sort_order, coplanar_layer, draw_at_infinity, indoors).hash(&mut h);
    let numbers = uv_offset.iter().chain(color_tint).chain(emission);
    for n in numbers.chain(distance_fade).chain(average_color) {
        // 0 and -0 are equal, so they must share a mark.
        (n + 0.0).to_bits().hash(&mut h);
    }
    h.finish()
}

impl<K> Default for WorldFeeder<K> {
    fn default() -> Self {
        Self {
            regions: HashMap::new(),
            materials: Vec::new(),
            free: Vec::new(),
            by_mark: HashMap::new(),
            textures: HashMap::new(),
        }
    }
}

impl<K: Hash + Eq + Copy> WorldFeeder<K> {
    /// Whether `region` was fed at this `version`.
    pub fn has(&self, region: K, version: u64) -> bool {
        self.regions
            .get(&region)
            .is_some_and(|r| r.version == version)
    }

    /// Registers a region's objects, in place of what it held before.
    pub fn feed(
        &mut self,
        renderer: &mut dyn Renderer,
        region: K,
        version: u64,
        objects: impl IntoIterator<Item = Object>,
    ) {
        self.release(renderer, region);
        let mut refused = None;
        let objects = objects
            .into_iter()
            .map(|o| match self.create(renderer, o) {
                Ok(fed) => Some(fed),
                // Nothing to draw is nothing to say.
                Err(CreateError::EmptyMesh) => None,
                Err(e) => {
                    refused = Some(e);
                    None
                }
            })
            .collect();
        if let Some(e) = refused {
            warn!("renderer feeder: the renderer refused an object: {e:?}");
        }
        self.regions.insert(region, Fed { version, objects });
    }

    /// Shows or hides each object of a region: `visible` is asked by the object's place in it.
    pub fn show(
        &mut self,
        renderer: &mut dyn Renderer,
        region: K,
        visible: impl Fn(usize) -> bool,
    ) {
        let Some(fed) = self.regions.get_mut(&region) else {
            return;
        };
        for (i, object) in fed.objects.iter_mut().enumerate() {
            let Some(object) = object else { continue };
            let now = visible(i);
            if object.visible != now {
                object.visible = now;
                renderer.update_instance(
                    object.instance,
                    InstanceChange {
                        changed: InstanceChange::VISIBLE,
                        visible: now,
                        ..Default::default()
                    },
                );
            }
        }
    }

    /// Moves each object of a region: `placement` is asked by the object's place in it, for where it
    /// stands and the point it sways about.
    pub fn place(
        &mut self,
        renderer: &mut dyn Renderer,
        region: K,
        placement: impl Fn(usize) -> (Placement, [f32; 3]),
    ) {
        let Some(fed) = self.regions.get_mut(&region) else {
            return;
        };
        for (i, object) in fed.objects.iter_mut().enumerate() {
            let Some(object) = object else { continue };
            let (placement, foot) = placement(i);
            renderer.update_instance(
                object.instance,
                InstanceChange {
                    changed: InstanceChange::PLACEMENT,
                    placement,
                    foot,
                    ..Default::default()
                },
            );
        }
    }

    /// Poses each object of a region: its bones, and where it stands with them. An object already told
    /// so is told nothing: what its bones hold may change with no call.
    pub fn pose(
        &mut self,
        renderer: &mut dyn Renderer,
        region: K,
        placement: Placement,
        foot: [f32; 3],
        pose: Pose,
    ) {
        let Some(fed) = self.regions.get_mut(&region) else {
            return;
        };
        for object in fed.objects.iter_mut().flatten() {
            if object.posed == (placement, pose) {
                continue;
            }
            object.posed = (placement, pose);
            renderer.update_instance(
                object.instance,
                InstanceChange {
                    changed: InstanceChange::PLACEMENT | InstanceChange::POSE,
                    placement,
                    foot,
                    pose,
                    ..Default::default()
                },
            );
        }
    }

    /// Releases a region's objects.
    pub fn release(&mut self, renderer: &mut dyn Renderer, region: K) {
        let Some(fed) = self.regions.remove(&region) else {
            return;
        };
        for object in fed.objects.into_iter().flatten() {
            renderer.release_instance(object.instance);
            renderer.release_mesh(object.mesh);
            self.let_go(renderer, object.material);
        }
    }

    /// Releases every region `keep` does not name.
    pub fn retain(&mut self, renderer: &mut dyn Renderer, keep: impl Fn(&K) -> bool) {
        let gone: Vec<K> = self.regions.keys().filter(|k| !keep(k)).copied().collect();
        for region in gone {
            self.release(renderer, region);
        }
    }

    fn create(
        &mut self,
        renderer: &mut dyn Renderer,
        object: Object,
    ) -> Result<FedObject, CreateError> {
        let mesh = renderer.create_mesh(object.mesh)?;
        let material = match self.material(renderer, object.material, object.cutout) {
            Ok(m) => m,
            Err(e) => {
                renderer.release_mesh(mesh);
                return Err(e);
            }
        };
        let made = self.materials[material].as_ref().map(|m| m.handle);
        let instance = made.ok_or(CreateError::StaleMaterial).and_then(|handle| {
            renderer.create_instance(InstanceData {
                mesh,
                material: handle,
                placement: object.placement,
                foot: object.foot,
                pose: object.pose,
                belongs_to: object.belongs_to,
            })
        });
        match instance {
            Ok(instance) => Ok(FedObject {
                mesh,
                material,
                instance,
                visible: true,
                posed: (object.placement, object.pose),
            }),
            Err(e) => {
                renderer.release_mesh(mesh);
                self.let_go(renderer, material);
                Err(e)
            }
        }
    }

    /// The place of this material, registered now if nothing uses it yet; one more user.
    fn material(
        &mut self,
        renderer: &mut dyn Renderer,
        mut data: MaterialData,
        texture: Option<TextureData>,
    ) -> Result<usize, CreateError> {
        // Held while the material is looked for, so an equal one is found by its texture's handle.
        let key = texture.as_ref().map(|t| t.shared.id());
        if let Some(texture) = texture {
            data.base_color_texture = self.texture(renderer, texture)?;
        }
        let mark = mark_of(&data);
        for &i in self.by_mark.get(&mark).into_iter().flatten() {
            if let Some(m) = self.materials[i].as_mut().filter(|m| m.data == data) {
                m.users += 1;
                self.let_texture_go(renderer, key);
                return Ok(i);
            }
        }
        let handle = match renderer.create_material(data) {
            Ok(handle) => handle,
            Err(e) => {
                self.let_texture_go(renderer, key);
                return Err(e);
            }
        };
        let made = Some(FedMaterial {
            data,
            handle,
            texture: key,
            users: 1,
        });
        let at = match self.free.pop() {
            Some(i) => {
                self.materials[i] = made;
                i
            }
            None => {
                self.materials.push(made);
                self.materials.len() - 1
            }
        };
        self.by_mark.entry(mark).or_default().push(at);
        Ok(at)
    }

    fn let_go(&mut self, renderer: &mut dyn Renderer, material: usize) {
        let Some(m) = &mut self.materials[material] else {
            return;
        };
        m.users -= 1;
        if m.users > 0 {
            return;
        }
        renderer.release_material(m.handle);
        let (mark, texture) = (mark_of(&m.data), m.texture);
        if let Some(places) = self.by_mark.get_mut(&mark) {
            places.retain(|&i| i != material);
            if places.is_empty() {
                self.by_mark.remove(&mark);
            }
        }
        self.materials[material] = None;
        self.free.push(material);
        self.let_texture_go(renderer, texture);
    }

    /// The handle of this texture, registered now if no material uses it yet; one more user.
    fn texture(
        &mut self,
        renderer: &mut dyn Renderer,
        texture: TextureData,
    ) -> Result<TextureHandle, CreateError> {
        let key = texture.shared.id();
        if let Some(t) = self.textures.get_mut(&key) {
            t.users += 1;
            return Ok(t.handle);
        }
        let handle = renderer.create_texture(texture)?;
        self.textures.insert(key, FedTexture { handle, users: 1 });
        Ok(handle)
    }

    fn let_texture_go(&mut self, renderer: &mut dyn Renderer, texture: Option<AssetId<Image>>) {
        let Some(key) = texture else { return };
        let Some(t) = self.textures.get_mut(&key) else {
            return;
        };
        t.users -= 1;
        if t.users == 0 {
            renderer.release_texture(t.handle);
            self.textures.remove(&key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_materials_share_a_mark_and_different_ones_do_not() {
        let plain = MaterialData::default();
        let minus_zero = MaterialData {
            uv_offset: [-0.0; 2],
            ..plain
        };
        assert_eq!(plain, minus_zero);
        assert_eq!(mark_of(&plain), mark_of(&minus_zero));
        let layered = MaterialData {
            coplanar_layer: 1,
            ..plain
        };
        assert_ne!(mark_of(&plain), mark_of(&layered));
    }
}
