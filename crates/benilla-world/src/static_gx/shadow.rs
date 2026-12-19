//! CPU collection of the RETAINED static world's leafy cards as shadow-caster triangles, for the
//! old shadow map (`benilla-app::world_shadow`). Everything solid is in the near map instead, drawn
//! from the world table (docs/architecture/l3-sun-shadows.md); the cards follow in step L3.3 and
//! this file goes with them.
//!
//! The retained pass recentres vertices per cell and bakes them into a `RENDER_WORLD`-only mesh
//! whose CPU data is gone after extract — so we go to the SOURCE the divert kept
//! ([`super::GxItem::geometry`] + [`super::GxItem::transform`]), exactly as `pick.rs` does, and
//! reconstruct world space directly: `transform.transform_point(wow_to_bevy(pos))`.

use benilla_assets::coords::wow_to_bevy;
use bevy::asset::AssetId;
use bevy::image::Image;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use formats::RenderSubmesh;

use super::{GxCell, GxItem, StaticGx};

/// One alpha-tested foliage caster group: every resident cutout batch that shares a single leaf
/// texture, merged into one world-space triangle list carrying UVs. The character-shadow system
/// drives one layer-31 caster entity + [`super::super`]-side `CutoutShadowCasterMaterial` per
/// bucket, so the shadow pass can sample this texture and discard transparent texels — casting a
/// leaf-SHAPED silhouette instead of the solid box a positions-only proxy throws.
pub struct CutoutBucket {
    /// The grouping key: the leaf sheet's asset id (stable across rebuilds, so the caller keys a
    /// persistent caster entity off it rather than churning one per rebuild).
    pub texture_id: AssetId<Image>,
    /// A live strong handle to the same leaf image the forward pass draws — put straight on the
    /// caster material so its sampler inherits the image's own clamp/repeat address mode.
    pub texture: Handle<Image>,
    /// World-space (Bevy) caster positions.
    pub positions: Vec<[f32; 3]>,
    /// Per-vertex UVs, parallel to [`Self::positions`] — what the prepass fragment samples.
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
}

/// Whether any of `item` can lie within `reach` of `center`: its build-time bound as a transformed
/// sphere, never its placement anchor. A city is ONE placement whose anchor is its origin, so an
/// anchor gate admits all of Stormwind (763k triangles) from the Trade District and none of it from
/// the Dwarven District, where its buildings then cast nothing. A batch with no bound falls back
/// to the anchor.
fn shadow_item_in_range(item: &GxItem, center: Vec3, reach: f32) -> bool {
    match item.local_aabb {
        Some(aabb) => super::torch_depth::bound_in_range(
            &item.transform,
            aabb.center.into(),
            aabb.half_extents.into(),
            center,
            reach,
        ),
        None => item.transform.translation.distance_squared(center) <= reach * reach,
    }
}

/// One caster batch a build reads: the source the divert kept, where it stands, and the leaf sheet
/// it is alpha-tested by.
struct ShadowSource {
    geometry: Arc<RenderSubmesh>,
    transform: Transform,
    leaf: (AssetId<Image>, Handle<Image>),
}

/// The casters within reach, snapshotted on the main thread and owned: the walk is a bound test
/// and an `Arc` clone per batch, so [`Self::build`] — the vertex work, milliseconds of it under thick trees — can
/// run on a task while the frame goes on.
pub struct ShadowSources {
    sources: Vec<ShadowSource>,
    /// What [`StaticGx::shadow_source_key`] answers for the same centre and reach.
    pub key: u64,
}

/// A batch's contribution to the order-independent source key. The vertex and index counts ride
/// with the address so an allocator handing a freed `Arc`'s address to a different model at the
/// same seat cannot pass for it.
fn source_key(geometry: &Arc<RenderSubmesh>, transform: &Transform) -> u64 {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    (Arc::as_ptr(geometry) as usize).hash(&mut hash);
    geometry.positions.len().hash(&mut hash);
    geometry.indices.len().hash(&mut hash);
    transform
        .to_matrix()
        .to_cols_array()
        .map(f32::to_bits)
        .hash(&mut hash);
    hash.finish()
}

/// Append one batch in world space. Whole triangles referencing out-of-range indices are dropped:
/// a truncated submesh must never rewire a later triangle into garbage.
fn append_batch(
    geometry: &RenderSubmesh,
    transform: &Transform,
    positions: &mut Vec<[f32; 3]>,
    indices: &mut Vec<u32>,
) {
    let base = positions.len() as u32;
    positions.extend(
        geometry
            .positions
            .iter()
            .map(|p| transform.transform_point(wow_to_bevy(*p)).to_array()),
    );
    let added = positions.len() as u32 - base;
    for tri in geometry.indices.as_chunks::<3>().0 {
        if tri.iter().all(|i| *i < added) {
            indices.extend(tri.iter().map(|i| base + *i));
        }
    }
}

impl StaticGx {
    /// The resident leafy batches that cast within `reach` of `center`, each with its sheet. One
    /// with no sheet, or whose UVs do not parallel its positions, casts nothing: better no shadow
    /// than a wrong solid box.
    fn shadow_items(
        &self,
        center: Vec3,
        reach: f32,
    ) -> impl Iterator<Item = (&GxItem, (AssetId<Image>, &Handle<Image>))> {
        self.cells
            .values()
            .chain(self.wmos.values())
            .chain(self.props.values())
            .flat_map(|cell: &GxCell| &cell.items)
            .filter(move |item| {
                item.cutout
                    && shadow_item_in_range(item, center, reach)
                    && item.geometry.uvs.len() == item.geometry.positions.len()
            })
            .filter_map(|item| Some((item, (item.texture?, item.texture_handle.as_ref()?))))
    }

    /// Snapshot the casters within `reach` of `center` (see [`ShadowSources`]).
    pub fn shadow_sources(&self, center: Vec3, reach: f32) -> ShadowSources {
        let mut key = 0u64;
        let sources = self
            .shadow_items(center, reach)
            .map(|(item, (sheet, handle))| {
                key = key.wrapping_add(source_key(&item.geometry, &item.transform));
                ShadowSource {
                    geometry: item.geometry.clone(),
                    transform: item.transform,
                    leaf: (sheet, handle.clone()),
                }
            })
            .collect();
        ShadowSources { sources, key }
    }

    /// The fingerprint of the caster set within `reach` of `center`: unmoved exactly while a
    /// rebuild there would produce the mesh it produced before. Order-independent, so `HashMap`
    /// iteration order is invisible. A tile landing at the streaming edge moves the residency
    /// generation every frame of its arrival and this not at all.
    pub fn shadow_source_key(&self, center: Vec3, reach: f32) -> u64 {
        self.shadow_items(center, reach)
            .fold(0u64, |key, (item, _)| {
                key.wrapping_add(source_key(&item.geometry, &item.transform))
            })
    }
}

impl ShadowSources {
    /// The vertex work: every batch into the [`CutoutBucket`] of its sheet. Grouping by texture is what lets a single draw carry
    /// one sheet: a zone's canopies draw from a handful of sheets, so this yields a handful of
    /// buckets. Reads nothing but the snapshot, so it runs on any thread.
    pub fn build(&self) -> Vec<CutoutBucket> {
        let mut order: Vec<AssetId<Image>> = Vec::new();
        let mut buckets: HashMap<AssetId<Image>, CutoutBucket> = HashMap::new();
        for source in &self.sources {
            let (texture_id, texture) = &source.leaf;
            let bucket = buckets.entry(*texture_id).or_insert_with(|| {
                order.push(*texture_id);
                CutoutBucket {
                    texture_id: *texture_id,
                    texture: texture.clone(),
                    positions: Vec::new(),
                    uvs: Vec::new(),
                    indices: Vec::new(),
                }
            });
            append_batch(
                &source.geometry,
                &source.transform,
                &mut bucket.positions,
                &mut bucket.indices,
            );
            bucket.uvs.extend_from_slice(&source.geometry.uvs);
        }
        // First-seen order: the casters a build yields do not depend on a hash.
        order.iter().filter_map(|id| buckets.remove(id)).collect()
    }

    /// Batches in the snapshot.
    pub fn len(&self) -> usize {
        self.sources.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sources.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::super::testkit::{batch, tri};
    use super::*;
    use formats::ModelBlend;

    fn leaf_tris(gx: &StaticGx, center: Vec3, reach: f32) -> usize {
        let buckets = gx.shadow_sources(center, reach).build();
        buckets.iter().map(|b| b.indices.len() / 3).sum()
    }

    fn sheet() -> Option<Handle<Image>> {
        Some(Assets::<Image>::default().add(Image::default()))
    }

    /// A city is one placement: the group a thousand yards from its origin casts where it stands,
    /// and the origin being near does not drag every other group in.
    #[test]
    fn a_batch_is_gated_by_its_bound_not_its_placement_anchor() {
        let mut gx = StaticGx::default();
        let g = tri([0.0; 3]);
        let mut far_group = batch(&g, Vec3::ZERO, sheet(), ModelBlend::AlphaTest);
        far_group.aabb = Some(renderer_feeder::RendererFeeder::aabb_from_min_max(
            Vec3::new(990.0, -10.0, -10.0),
            Vec3::new(1010.0, 10.0, 10.0),
        ));
        assert!(gx.divert(far_group));

        assert_eq!(
            leaf_tris(&gx, Vec3::new(1000.0, 0.0, 0.0), 50.0),
            1,
            "the group stands here, whatever its placement's origin"
        );
        assert_eq!(
            leaf_tris(&gx, Vec3::ZERO, 50.0),
            0,
            "the placement's origin is here, the group is not"
        );
    }

    /// No bound, no better answer than the anchor.
    #[test]
    fn a_batch_with_no_bound_is_gated_by_its_anchor() {
        let mut gx = StaticGx::default();
        let g = tri([0.0; 3]);
        assert!(gx.divert(batch(&g, Vec3::ZERO, sheet(), ModelBlend::AlphaTest)));
        assert_eq!(leaf_tris(&gx, Vec3::new(10.0, 0.0, 0.0), 50.0), 1);
        assert_eq!(leaf_tris(&gx, Vec3::new(100.0, 0.0, 0.0), 50.0), 0);
    }

    /// The lane rebuilds on this key, not on residency: a tile landing at the streaming edge moves
    /// the generation every frame of its arrival, and none of it is within the shadow's reach.
    #[test]
    fn the_source_key_moves_only_for_a_batch_within_reach() {
        let mut gx = StaticGx::default();
        let g = tri([0.0; 3]);
        assert!(gx.divert(batch(&g, Vec3::ZERO, sheet(), ModelBlend::AlphaTest)));
        let (center, reach) = (Vec3::ZERO, 50.0);
        let key = gx.shadow_source_key(center, reach);
        assert_eq!(
            key,
            gx.shadow_sources(center, reach).key,
            "one walk, one key"
        );
        let generation = gx.torch_residency_generation();

        assert!(gx.divert(batch(
            &g,
            Vec3::new(600.0, 0.0, 0.0),
            sheet(),
            ModelBlend::AlphaTest
        )));
        assert_ne!(gx.torch_residency_generation(), generation, "it arrived");
        assert_eq!(
            gx.shadow_source_key(center, reach),
            key,
            "…out of reach: the caster that stands is still the caster"
        );

        assert!(gx.divert(batch(
            &g,
            Vec3::new(20.0, 0.0, 0.0),
            sheet(),
            ModelBlend::AlphaTest
        )));
        assert_ne!(gx.shadow_source_key(center, reach), key, "within reach");
        assert_eq!(leaf_tris(&gx, center, reach), 2);
    }

    /// Solid scenery is the near map's, and a card that cannot be alpha-tested casts nothing.
    #[test]
    fn a_cutout_batch_casts_through_its_sheet_or_not_at_all() {
        let mut gx = StaticGx::default();
        let g = tri([0.0; 3]);
        assert!(gx.divert(batch(&g, Vec3::ZERO, None, ModelBlend::AlphaTest)));
        assert!(gx.divert(batch(&g, Vec3::ZERO, sheet(), ModelBlend::Opaque)));
        let bare = gx.shadow_sources(Vec3::ZERO, 50.0);
        assert!(bare.is_empty(), "a solid one, and one with no sheet");

        let mut images = Assets::<Image>::default();
        let sheet = images.add(Image::default());
        assert!(gx.divert(batch(
            &g,
            Vec3::new(1.0, 0.0, 0.0),
            Some(sheet.clone()),
            ModelBlend::AlphaTest
        )));
        let casters = gx.shadow_sources(Vec3::ZERO, 50.0).build();
        assert_eq!(casters.len(), 1);
        assert_eq!(casters[0].texture_id, sheet.id());
        assert_eq!(casters[0].indices.len(), 3);
        assert_eq!(casters[0].uvs.len(), casters[0].positions.len());
    }
}
