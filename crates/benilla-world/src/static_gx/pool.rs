//! The retained pass's shared texture-array pool. A texture keeps one (class, layer) slot, deduped
//! across cells and regions, and its layer copy is encoded once. A full class opens a sibling
//! rather than growing, so no bind group goes stale. The pool resets only with the map.

use bevy::asset::AssetId;
use bevy::image::Image;
use bevy::platform::collections::HashMap;
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderDevice, RenderQueue};
use bevy::render::texture::GpuImage;

/// Pooled textures of one (size, format, mips) key in one fixed-capacity `texture_2d_array`.
struct GxPoolClass {
    size: Extent3d,
    format: TextureFormat,
    mips: u32,
    array: Texture,
    view: TextureView,
    capacity: u32,
    /// Layers assigned so far (≤ capacity).
    members: u32,
    /// Queued (source, layer) copies, encoded once by [`GxTexturePool::drain_pending`].
    pending: Vec<(Texture, u32)>,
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
    let (block_w, block_h) = key.1.block_dimensions();
    let block = u64::from(key.1.block_copy_size(None).unwrap_or(4));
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

/// The render-world pool: a texture id keeps its (class, layer) until the map clears.
#[derive(bevy::prelude::Resource, Default)]
pub(super) struct GxTexturePool {
    classes: Vec<GxPoolClass>,
    assigned: HashMap<AssetId<Image>, (u16, u16)>,
}

impl GxTexturePool {
    /// The pool slot for `id`, assigning one (and queueing its layer copy) on first sight.
    pub(super) fn assign(
        &mut self,
        id: AssetId<Image>,
        g: &GpuImage,
        render_device: &RenderDevice,
    ) -> (u16, u16) {
        if let Some(&slot) = self.assigned.get(&id) {
            return slot;
        }
        let sz = g.texture.size();
        let size = Extent3d {
            width: sz.width,
            height: sz.height,
            depth_or_array_layers: 1,
        };
        let key = (size, g.texture.format(), g.texture.mip_level_count());
        let ci = self.class_with_room(key, render_device);
        let class = &mut self.classes[ci];
        let layer = class.members;
        class.members += 1;
        class.pending.push((g.texture.clone(), layer));
        let slot = (
            u16::try_from(ci).expect("gx pool under u16 classes"),
            u16::try_from(layer).expect("layer under u16 (device limit is 2048)"),
        );
        self.assigned.insert(id, slot);
        slot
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
            .position(|c| (c.size, c.format, c.mips) == key)
        {
            return u16::try_from(ci).unwrap();
        }
        let ci = self.class_with_room(key, render_device);
        let class = &mut self.classes[ci];
        class.members = 1; // layer 0: white, written directly (no GpuImage source)
        render_queue.write_texture(
            class.array.as_image_copy(),
            &[255, 255, 255, 255],
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4),
                rows_per_image: None,
            },
            key.0,
        );
        u16::try_from(ci).unwrap()
    }

    /// The array view a bind group binds for `class`.
    pub(super) fn view(&self, class: u16) -> &TextureView {
        &self.classes[usize::from(class)].view
    }

    pub(super) fn is_empty(&self) -> bool {
        self.classes.is_empty()
    }

    /// A key's class with a free layer, opening a new sibling when every one is full.
    fn class_with_room(
        &mut self,
        key: (Extent3d, TextureFormat, u32),
        render_device: &RenderDevice,
    ) -> usize {
        let max_layers = render_device.limits().max_texture_array_layers;
        if let Some(ci) = self
            .classes
            .iter()
            .position(|c| (c.size, c.format, c.mips) == key && c.members < c.capacity)
        {
            return ci;
        }
        let largest = self
            .classes
            .iter()
            .filter(|c| (c.size, c.format, c.mips) == key)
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
        let array = render_device.create_texture(&TextureDescriptor {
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
            usage: TextureUsages::COPY_DST | TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = array.create_view(&TextureViewDescriptor {
            dimension: Some(TextureViewDimension::D2Array),
            ..Default::default()
        });
        self.classes.push(GxPoolClass {
            size: key.0,
            format: key.1,
            mips: key.2,
            array,
            view,
            capacity,
            members: 0,
            pending: Vec::new(),
        });
        self.classes.len() - 1
    }

    /// Encode and submit every queued layer copy, emptying the queue; submissions are ordered, so
    /// the copies land before the frame's render-graph submit.
    pub(super) fn drain_pending(
        &mut self,
        render_device: &RenderDevice,
        render_queue: &RenderQueue,
    ) {
        if self.classes.iter().all(|c| c.pending.is_empty()) {
            return;
        }
        let mut encoder = render_device.create_command_encoder(&CommandEncoderDescriptor {
            label: Some("static_gx_pool_copies"),
        });
        for class in &mut self.classes {
            for (src, layer) in class.pending.drain(..) {
                let (block_w, block_h) = class.format.block_dimensions();
                for mip in 0..class.mips.min(src.mip_level_count()) {
                    let mut dst = class.array.as_image_copy();
                    dst.mip_level = mip;
                    dst.origin.z = layer;
                    let mut s = src.as_image_copy();
                    s.mip_level = mip;
                    encoder.copy_texture_to_texture(
                        s,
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
        render_queue.submit([encoder.finish()]);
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
