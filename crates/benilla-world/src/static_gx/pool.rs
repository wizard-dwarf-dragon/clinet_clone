//! The retained pass's shared texture-array pool. A texture keeps one (class, layer) slot, deduped
//! across cells and regions, and its layer copy is encoded once. A full class opens a sibling
//! rather than growing, so no bind group goes stale. The pool resets with the map, and between
//! resets a layer goes back to its class once nothing can sample it ([`GxTexturePool::sweep`]):
//! held to the map change, every ride out and back took the same textures' layers again. A class
//! left with no layer in use gives up its array: a ride out of Stormwind held 1137 MiB of arrays
//! for 141 MiB of textures.
//!
//! The layer is the texture's only copy. Once it is taken, the texture's own `GpuImage` is
//! re-pointed at it as a 2D view ([`GxTexturePool::assign`]), so the entity path's materials (a
//! fading placement, a declined batch, the shadow casters) sample the pool's memory and the
//! upload the layer was copied from is freed: Stormwind held every pooled texture twice.

use bevy::asset::AssetId;
use bevy::image::Image;
use bevy::platform::collections::{HashMap, HashSet};
use bevy::render::render_resource::CommandEncoderDescriptor;
use bevy::render::render_resource::Extent3d;
use bevy::render::render_resource::TexelCopyBufferLayout;
use bevy::render::render_resource::Texture;
use bevy::render::render_resource::TextureDimension;
use bevy::render::render_resource::TextureFormat;
use bevy::render::render_resource::TextureId;
use bevy::render::render_resource::TextureUsages;
use bevy::render::render_resource::TextureView;
use bevy::render::render_resource::TextureViewDescriptor;
use bevy::render::render_resource::TextureViewDimension;
use bevy::render::renderer::RenderDevice;
use bevy::render::renderer::RenderQueue;
use bevy::render::texture::GpuImage;
use std::sync::Mutex;
use wgpu::TextureDescriptor;

/// The textures the collector accepted since the last extract, each named once a map: the render
/// world gives them their layer the frame their `GpuImage` lands, ahead of the first material
/// that binds them, so no bind group ever holds the upload.
#[derive(Default)]
pub(super) struct GxPoolAnnounce {
    /// Drained by the extract through a shared borrow, hence the lock.
    fresh: Mutex<Vec<AssetId<Image>>>,
    named: HashSet<AssetId<Image>>,
}

impl GxPoolAnnounce {
    pub(super) fn name(&mut self, id: AssetId<Image>) {
        if self.named.insert(id) {
            self.fresh
                .get_mut()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(id);
        }
    }

    /// The map dropped: the next map names its textures afresh, into a fresh pool.
    pub(super) fn clear(&mut self) {
        self.named.clear();
        self.fresh
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }

    pub(super) fn take(&self) -> Vec<AssetId<Image>> {
        std::mem::take(
            &mut *self
                .fresh
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }
}

/// `WOW_GX_POOL_VIEWS=0`: a pooled texture keeps its own upload beside its layer, as before.
fn pool_views_disabled() -> bool {
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OFF.get_or_init(|| matches!(std::env::var("WOW_GX_POOL_VIEWS").as_deref(), Ok("0")))
}

/// Pooled textures of one (size, format, mips) key in one fixed-capacity `texture_2d_array`.
struct GxPoolClass {
    size: Extent3d,
    format: TextureFormat,
    mips: u32,
    array: Texture,
    view: TextureView,
    capacity: u32,
    /// Layers ever handed out (≤ capacity): the next one never used.
    members: u32,
    /// Layers handed back by [`GxTexturePool::sweep`], taken before a fresh one.
    free: Vec<u32>,
    /// Queued (source, source layer, layer) copies, encoded once by
    /// [`GxTexturePool::drain_pending`].
    pending: Vec<(Texture, u32, u32)>,
}

impl GxPoolClass {
    fn key(&self) -> (Extent3d, TextureFormat, u32) {
        (self.size, self.format, self.mips)
    }

    /// The array at capacity, in bytes.
    fn bytes(&self) -> u64 {
        layer_bytes(self.key()) * u64::from(self.capacity)
    }

    /// Whether no layer is in use or about to be written: nothing names the class then, a slot
    /// being held for as long as a texture or an assembled region does ([`sweep_slots`]).
    fn idle(&self) -> bool {
        self.free.len() == self.members as usize && self.pending.is_empty()
    }
}

/// A key's first capacity; each sibling opens at twice the largest, up to [`POOL_CLASS_BYTES`]
/// and the layer limit.
const POOL_BASE_CAPACITY: u32 = 8;

/// The most a sibling holds at capacity, unless the base capacity is already over it. An array is
/// resident whole from its first layer, so an open sibling's free layers are VRAM nothing reads:
/// at four times the largest and no ceiling, Stormwind held 892 MiB of arrays for 396 MiB of
/// textures, and a key's fifth sibling would have been 2048 layers (1.3 GiB of 1024² DXT1).
const POOL_CLASS_BYTES: u64 = 32 << 20;

/// One layer of `key` in bytes: whole blocks, ×4/3 with a mip chain.
fn layer_bytes(key: (Extent3d, TextureFormat, u32)) -> u64 {
    let (block_w, block_h) =
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_format_block_dimensions(
            &key.1,
        );
    let block = u64::from(
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_format_block_copy_size(
            &key.1, None,
        )
        .unwrap_or(4),
    );
    let base = u64::from(key.0.width.div_ceil(block_w))
        * u64::from(key.0.height.div_ceil(block_h))
        * block;
    if key.2 > 1 {
        base * 4 / 3
    } else {
        base
    }
}

/// The capacity a key's next sibling opens at, given its `largest` one so far.
fn sibling_capacity(largest: Option<u32>, layer_bytes: u64, max_layers: u32) -> u32 {
    let ceiling = u32::try_from(POOL_CLASS_BYTES / layer_bytes.max(1))
        .unwrap_or(u32::MAX)
        .max(POOL_BASE_CAPACITY);
    largest
        .map_or(POOL_BASE_CAPACITY, |c| c.saturating_mul(2))
        .min(ceiling)
        .min(max_layers)
}

/// Of a key's siblings as (number, layers in use, capacity), the fullest that has room; of two
/// as full, the lower number.
fn fullest_with_room(siblings: impl Iterator<Item = (usize, u32, u32)>) -> Option<usize> {
    siblings
        .filter(|&(_, used, capacity)| used < capacity)
        .max_by_key(|&(ci, used, _)| (used, std::cmp::Reverse(ci)))
        .map(|(ci, ..)| ci)
}

/// The render-world pool: a texture id keeps its (class, layer) until its texture and every
/// region drawing it are gone, or the map clears.
#[derive(bevy::prelude::Resource, Default)]
pub(super) struct GxTexturePool {
    /// By class number. `None` is a class that gave up its array ([`Self::sweep`]); the number
    /// goes to the next array opened.
    classes: Vec<Option<GxPoolClass>>,
    assigned: HashMap<AssetId<Image>, (u16, u16)>,
    /// Whether a texture's `GpuImage` is re-pointed at its layer; see [`Self::adopts`].
    adopts: bool,
    /// The array and layer a `GpuImage` was re-pointed at. It outlives [`Self::reset`]: a texture
    /// alive across a map change still views the old pool's array, and the new pool copies from
    /// that layer, not from layer 0.
    backed: HashMap<AssetId<Image>, (TextureId, u32)>,
    /// The pooled textures the last [`Self::sweep`] found gone.
    suspects: HashSet<AssetId<Image>>,
}

/// One pass of [`GxTexturePool::sweep`] over the slot table: the slots it hands back.
///
/// A slot goes when its texture has been gone for two passes running and no assembled region
/// draws from it. Two passes, because a `GpuImage` is briefly absent while a modified image waits
/// to be prepared again, and its materials go on sampling the layer meanwhile. The regions,
/// because a published region carries the layer number and no handle: it draws from the layer
/// until its cell bakes again, long after the tile that owned the texture has let go of it.
fn sweep_slots(
    assigned: &mut HashMap<AssetId<Image>, (u16, u16)>,
    suspects: &mut HashSet<AssetId<Image>>,
    alive: impl Fn(AssetId<Image>) -> bool,
    drawn: impl FnOnce() -> HashSet<(u16, u16)>,
) -> Vec<(AssetId<Image>, (u16, u16))> {
    let gone: Vec<AssetId<Image>> = assigned.keys().copied().filter(|id| !alive(*id)).collect();
    let mut freed = Vec::new();
    let mut still = HashSet::default();
    if gone.iter().any(|id| suspects.contains(id)) {
        let drawn = drawn();
        for id in gone {
            let slot = assigned[&id];
            if suspects.contains(&id) && !drawn.contains(&slot) {
                assigned.remove(&id);
                freed.push((id, slot));
            } else {
                still.insert(id);
            }
        }
    } else {
        still.extend(gone);
    }
    *suspects = still;
    freed
}

impl GxTexturePool {
    /// Whether textures are re-pointed at their layers. Off on the GL backend, where a 2D view of
    /// one layer of an array is not a thing a `sampler2D` can bind, and under
    /// `WOW_GX_POOL_VIEWS=0`.
    pub(super) fn set_adopts(&mut self, backend_views_layers: bool) {
        self.adopts = backend_views_layers && !pool_views_disabled();
    }

    pub(super) fn adopts(&self) -> bool {
        self.adopts
    }

    /// The map changed: every class goes. An array a live `GpuImage` still views lives on through
    /// that view until the texture is dropped or re-pooled.
    pub(super) fn reset(&mut self, alive: impl Fn(AssetId<Image>) -> bool) {
        self.classes.clear();
        self.assigned.clear();
        self.suspects.clear();
        self.backed.retain(|id, _| alive(*id));
        if super::gx_perf_enabled() {
            super::GX_VRAM.store(0, std::sync::atomic::Ordering::Relaxed);
            super::GX_POOL_LIVE.store(0, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// Hand back the layers of textures that are gone, for the next texture of their key, and
    /// drop the array of a class left with none in use. `alive` is whether a texture still has its
    /// `GpuImage`; `drawn` is every slot an assembled region draws from, asked for only when
    /// something might go. See [`sweep_slots`] for the rule.
    pub(super) fn sweep(
        &mut self,
        alive: impl Fn(AssetId<Image>) -> bool,
        drawn: impl FnOnce() -> HashSet<(u16, u16)>,
    ) {
        for (id, (ci, layer)) in sweep_slots(&mut self.assigned, &mut self.suspects, &alive, drawn)
        {
            self.backed.remove(&id);
            let class = self.class_mut(ci);
            class.free.push(u32::from(layer));
            let (idle, layer, array) = (class.idle(), layer_bytes(class.key()), class.bytes());
            if idle {
                self.classes[usize::from(ci)] = None;
            }
            if super::gx_perf_enabled() {
                super::GX_POOL_LIVE.fetch_sub(layer, std::sync::atomic::Ordering::Relaxed);
                if idle {
                    super::GX_VRAM.fetch_sub(array, std::sync::atomic::Ordering::Relaxed);
                }
            }
        }
        // A texture alive across a map change and never pooled again dies outside the table.
        let assigned = &self.assigned;
        self.backed
            .retain(|id, _| assigned.contains_key(id) || alive(*id));
    }

    /// The pool slot for `id`, assigning one (and queueing its layer copy) on first sight. The
    /// caller owes a [`Self::drain_pending`] before the frame draws: `g` views the layer from here
    /// on.
    pub(super) fn assign(
        &mut self,
        id: AssetId<Image>,
        g: &mut GpuImage,
        render_device: &RenderDevice,
    ) -> (u16, u16) {
        if let Some(&slot) = self.assigned.get(&id) {
            // Prepared again since (the asset was modified): the layer takes the new upload.
            if self.takes(g)
                && <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_id(&g.texture)
                    != <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_id(
                        &self.class(slot.0).array,
                    )
            {
                self.adopt(id, slot, g);
            }
            return slot;
        }
        let sz =
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_size(&g.texture);
        let size = Extent3d {
            width: sz.width,
            height: sz.height,
            depth_or_array_layers: 1,
        };
        let key = (
            size,
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_format(&g.texture),
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_mip_level_count(
                &g.texture,
            ),
        );
        let ci = self.class_with_room(key, render_device);
        let takes = self.takes(g);
        let class = self.class_mut(ci);
        let layer = class.free.pop().unwrap_or_else(|| {
            class.members += 1;
            class.members - 1
        });
        if super::gx_perf_enabled() {
            super::GX_POOL_LIVE.fetch_add(layer_bytes(key), std::sync::atomic::Ordering::Relaxed);
        }
        let slot = (
            ci,
            u16::try_from(layer).expect("layer under u16 (device limit is 2048)"),
        );
        self.assigned.insert(id, slot);
        if takes {
            self.adopt(id, slot, g);
        } else {
            self.class_mut(ci)
                .pending
                .push((g.texture.clone(), 0, layer));
        }
        slot
    }

    /// Whether `g` is re-pointed at its layer: a view with a format of its own is not the plain 2D
    /// view the layer can stand in for.
    fn takes(&self, g: &GpuImage) -> bool {
        self.adopts && g.texture_view_format.is_none()
    }

    /// Queue `g`'s texels into `slot` and re-point `g` at the layer, which drops the upload once
    /// the copy has run. `g` may already view a layer of an older pool's array.
    fn adopt(&mut self, id: AssetId<Image>, slot: (u16, u16), g: &mut GpuImage) {
        let layer = u32::from(slot.1);
        let source_layer = self
            .backed
            .get(&id)
            .filter(|(array, _)| {
                *array
                    == <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_id(
                        &g.texture,
                    )
            })
            .map_or(0, |&(_, layer)| layer);
        let class = self.class_mut(slot.0);
        class.pending.push((g.texture.clone(), source_layer, layer));
        g.texture_view =
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_create_view_texture(
                &class.array,
                &TextureViewDescriptor {
                    label: Some("static_gx_pool_layer"),
                    dimension: Some(TextureViewDimension::D2),
                    base_array_layer: layer,
                    array_layer_count: Some(1),
                    ..Default::default()
                },
            );
        g.texture = class.array.clone();
        let array =
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_id(&class.array);
        self.backed.insert(id, (array, layer));
    }

    /// The class a slot or an assembled region names: one with a layer in use, so it has its
    /// array.
    fn class(&self, ci: u16) -> &GxPoolClass {
        self.classes[usize::from(ci)]
            .as_ref()
            .expect("a class in use keeps its array")
    }

    fn class_mut(&mut self, ci: u16) -> &mut GxPoolClass {
        self.classes[usize::from(ci)]
            .as_mut()
            .expect("a class in use keeps its array")
    }

    /// The 1×1 white class untextured items bind: never sampled, but the bind group needs a view.
    pub(super) fn white(
        &mut self,
        render_device: &RenderDevice,
        render_queue: &RenderQueue,
    ) -> u16 {
        let key = (
            Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            TextureFormat::Rgba8UnormSrgb,
            1,
        );
        if let Some(ci) = self
            .classes
            .iter()
            .position(|c| c.as_ref().is_some_and(|c| c.key() == key))
        {
            return u16::try_from(ci).unwrap();
        }
        let ci = self.class_with_room(key, render_device);
        let class = self.class_mut(ci);
        class.members = 1; // layer 0: white, written directly (no GpuImage source)
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::queue_write_texture(
            render_queue,
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_as_image_copy(
                &class.array,
            ),
            &[255, 255, 255, 255],
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4),
                rows_per_image: None,
            },
            key.0,
        );
        ci
    }

    /// The array view a bind group binds for `class`.
    pub(super) fn view(&self, class: u16) -> &TextureView {
        &self.class(class).view
    }

    /// A key's class with a free layer, opening a new sibling when every one is full. Of several
    /// with room it is the one with the most layers in use, so a sibling that is emptying goes on
    /// emptying and gives up its array.
    fn class_with_room(
        &mut self,
        key: (Extent3d, TextureFormat, u32),
        render_device: &RenderDevice,
    ) -> u16 {
        let max_layers =
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_device_limits(
                render_device,
            )
            .max_texture_array_layers;
        let siblings = self.classes.iter().enumerate().filter_map(|(ci, c)| {
            let c = c.as_ref().filter(|c| c.key() == key)?;
            Some((ci, c.members - c.free.len() as u32, c.capacity))
        });
        if let Some(ci) = fullest_with_room(siblings) {
            return u16::try_from(ci).unwrap();
        }
        let largest = self
            .classes
            .iter()
            .flatten()
            .filter(|c| c.key() == key)
            .map(|c| c.capacity)
            .max();
        let per_layer = layer_bytes(key);
        let capacity = sibling_capacity(largest, per_layer, max_layers);
        // `GX_VRAM`: the array at capacity.
        if super::gx_perf_enabled() {
            super::GX_VRAM.fetch_add(
                per_layer * u64::from(capacity),
                std::sync::atomic::Ordering::Relaxed,
            );
        }
        let array =
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_device_create_texture(
                render_device,
                &TextureDescriptor {
                    label: Some("static_gx_pool_array"),
                    size: Extent3d {
                        width: key.0.width,
                        height: key.0.height,
                        depth_or_array_layers: capacity,
                    },
                    mip_level_count: key.2,
                    sample_count: 1,
                    dimension: TextureDimension::D2,
                    format: key.1,
                    // `COPY_SRC`: the next map's pool copies a surviving texture out of this array.
                    usage: TextureUsages::COPY_DST
                        | TextureUsages::COPY_SRC
                        | TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
            );
        let view =
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_create_view_texture(
                &array,
                &TextureViewDescriptor {
                    dimension: Some(TextureViewDimension::D2Array),
                    ..Default::default()
                },
            );
        let class = Some(GxPoolClass {
            size: key.0,
            format: key.1,
            mips: key.2,
            array,
            view,
            capacity,
            members: 0,
            free: Vec::new(),
            pending: Vec::new(),
        });
        // A number given up first: no slot and no assembled region still names it.
        let ci = match self.classes.iter().position(Option::is_none) {
            Some(ci) => {
                self.classes[ci] = class;
                ci
            }
            None => {
                self.classes.push(class);
                self.classes.len() - 1
            }
        };
        u16::try_from(ci).expect("gx pool under u16 classes")
    }

    /// Encode and submit every queued layer copy, emptying the queue; submissions are ordered, so
    /// the copies land before the frame's render-graph submit.
    pub(super) fn drain_pending(
        &mut self,
        render_device: &RenderDevice,
        render_queue: &RenderQueue,
    ) {
        if self.classes.iter().flatten().all(|c| c.pending.is_empty()) {
            return;
        }
        let mut encoder = <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_device_create_command_encoder(render_device, &CommandEncoderDescriptor {
            label: Some("static_gx_pool_copies"),
        });
        for class in self.classes.iter_mut().flatten() {
            for (src, source_layer, layer) in class.pending.drain(..) {
                let (block_w, block_h) = <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_format_block_dimensions(&class.format);
                for mip in 0..class.mips.min(<active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_mip_level_count(&src)) {
                    let mut dst = <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_as_image_copy(&class.array);
                    dst.mip_level = mip;
                    dst.origin.z = layer;
                    let mut s = <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_as_image_copy(&src);
                    s.mip_level = mip;
                    s.origin.z = source_layer;
                    <active_renderer::ActiveRenderer as ::renderer::Renderer>::command_encoder_copy_texture_to_texture(&mut encoder, s,
                        dst,
                        // Rounded up to whole blocks: wgpu-core's `validate_texture_copy_range`
                        // rejects a partial block even for a whole mip, and a BLP chain ends at
                        // 2x2, under one BC block. Uncompressed blocks are 1x1.
                        Extent3d {
                            width: (class.size.width >> mip).max(1).div_ceil(block_w) * block_w,
                            height: (class.size.height >> mip).max(1).div_ceil(block_h) * block_h,
                            depth_or_array_layers: 1,
                        },
                    );
                }
            }
        }
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::queue_submit(
            render_queue,
            [
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::command_encoder_finish(
                    encoder,
                ),
            ],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(edge: u32, format: TextureFormat, mips: u32) -> (Extent3d, TextureFormat, u32) {
        let size = Extent3d {
            width: edge,
            height: edge,
            depth_or_array_layers: 1,
        };
        (size, format, mips)
    }

    /// A layer is priced in whole blocks, and a chain adds a third.
    #[test]
    fn a_layer_is_priced_in_blocks() {
        assert_eq!(
            layer_bytes(key(1024, TextureFormat::Bc1RgbaUnorm, 10)),
            699_050
        );
        assert_eq!(
            layer_bytes(key(1024, TextureFormat::Bc3RgbaUnorm, 1)),
            1 << 20
        );
        assert_eq!(layer_bytes(key(1, TextureFormat::Rgba8UnormSrgb, 1)), 4);
        // A 2x2 mip is still one whole block.
        assert_eq!(layer_bytes(key(2, TextureFormat::Bc1RgbaUnorm, 1)), 8);
    }

    /// However many textures a key collects, no sibling holds more than the ceiling, so the free
    /// layers of its open one are bounded by it.
    #[test]
    fn no_sibling_outgrows_the_ceiling() {
        let per_layer = layer_bytes(key(1024, TextureFormat::Bc1RgbaUnorm, 10));
        let mut largest = None;
        let mut capacities = Vec::new();
        for _ in 0..8 {
            let c = sibling_capacity(largest, per_layer, 2048);
            assert!(u64::from(c) * per_layer <= POOL_CLASS_BYTES);
            largest = Some(largest.map_or(c, |l: u32| l.max(c)));
            capacities.push(c);
        }
        assert_eq!(capacities, [8, 16, 32, 48, 48, 48, 48, 48]);
    }

    fn id(n: u128) -> AssetId<Image> {
        AssetId::Uuid {
            uuid: bevy::asset::uuid::Uuid::from_u128(n),
        }
    }

    fn sweep_once(
        assigned: &mut HashMap<AssetId<Image>, (u16, u16)>,
        suspects: &mut HashSet<AssetId<Image>>,
        alive: &[AssetId<Image>],
        drawn: &[(u16, u16)],
    ) -> Vec<(u16, u16)> {
        sweep_slots(
            assigned,
            suspects,
            |id| alive.contains(&id),
            || drawn.iter().copied().collect(),
        )
        .into_iter()
        .map(|(_, slot)| slot)
        .collect()
    }

    /// A texture found gone once keeps its layer; found gone twice running, it gives it back, and
    /// only it does.
    #[test]
    fn a_layer_goes_on_the_second_pass_gone() {
        let mut assigned: HashMap<_, _> = [(id(1), (0, 0)), (id(2), (0, 1))].into_iter().collect();
        let mut suspects = HashSet::default();
        assert!(sweep_once(&mut assigned, &mut suspects, &[id(2)], &[]).is_empty());
        assert_eq!(assigned.len(), 2);
        assert_eq!(
            sweep_once(&mut assigned, &mut suspects, &[id(2)], &[]),
            [(0, 0)]
        );
        assert!(!assigned.contains_key(&id(1)));
        assert_eq!(assigned[&id(2)], (0, 1));
        assert!(suspects.is_empty());
    }

    /// A texture back between two passes was only being prepared again: the count starts over.
    #[test]
    fn a_texture_seen_again_is_no_longer_suspect() {
        let mut assigned: HashMap<_, _> = [(id(1), (0, 0))].into_iter().collect();
        let mut suspects = HashSet::default();
        assert!(sweep_once(&mut assigned, &mut suspects, &[], &[]).is_empty());
        assert!(sweep_once(&mut assigned, &mut suspects, &[id(1)], &[]).is_empty());
        assert!(suspects.is_empty());
        assert!(sweep_once(&mut assigned, &mut suspects, &[], &[]).is_empty());
        assert_eq!(assigned[&id(1)], (0, 0));
    }

    /// A region still draws from the layer of a texture long gone: the layer stays for as many
    /// passes as the region does, and goes on the first pass after.
    #[test]
    fn a_drawn_layer_outlives_its_texture() {
        let mut assigned: HashMap<_, _> = [(id(1), (3, 7)), (id(2), (3, 8))].into_iter().collect();
        let mut suspects = HashSet::default();
        assert!(sweep_once(&mut assigned, &mut suspects, &[], &[(3, 7)]).is_empty());
        assert_eq!(
            sweep_once(&mut assigned, &mut suspects, &[], &[(3, 7)]),
            [(3, 8)]
        );
        for _ in 0..3 {
            assert!(sweep_once(&mut assigned, &mut suspects, &[], &[(3, 7)]).is_empty());
            assert_eq!(assigned.get(&id(1)), Some(&(3, 7)));
        }
        // The cell baked again without it.
        assert_eq!(sweep_once(&mut assigned, &mut suspects, &[], &[]), [(3, 7)]);
        assert!(assigned.is_empty());
    }

    /// A new texture goes to the fullest sibling that can take it, so the emptiest is left to
    /// empty; a full one is passed over however full, and a tie goes to the lower number.
    #[test]
    fn the_fullest_sibling_with_room_takes_the_texture() {
        assert_eq!(
            fullest_with_room([(0, 8, 8), (3, 2, 16), (5, 30, 48)].into_iter()),
            Some(5)
        );
        assert_eq!(
            fullest_with_room([(4, 7, 16), (1, 7, 16)].into_iter()),
            Some(1)
        );
        assert_eq!(
            fullest_with_room([(0, 8, 8), (1, 16, 16)].into_iter()),
            None
        );
        assert_eq!(fullest_with_room(std::iter::empty()), None);
    }

    /// A small texture's siblings keep doubling up to the device's layer limit; a layer too big
    /// for the ceiling still gets the base capacity.
    #[test]
    fn the_ceiling_bends_to_the_base_and_the_layer_limit() {
        assert_eq!(sibling_capacity(Some(1024), 4, 2048), 2048);
        assert_eq!(sibling_capacity(Some(2048), 4, 2048), 2048);
        let huge = layer_bytes(key(4096, TextureFormat::Rgba8Unorm, 13));
        assert_eq!(sibling_capacity(None, huge, 2048), POOL_BASE_CAPACITY);
        assert_eq!(sibling_capacity(Some(8), huge, 2048), POOL_BASE_CAPACITY);
    }
}
