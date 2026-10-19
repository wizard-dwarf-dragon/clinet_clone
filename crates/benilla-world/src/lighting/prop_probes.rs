//! The interior-prop light-probe table: one 7-row SH probe per lit interior MODD prop, folded at
//! spawn ([`super::sh::prop_probe_coeffs`] over the MODD colour, the fixed-axis lobe and the
//! group's MOLR lights) and uploaded behind the shared light blob. The prop's `MeshTag` payload
//! carries its slot, which the [`PropProbeSlot`] hook frees on despawn.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bevy::ecs::lifecycle::HookContext;
use bevy::ecs::world::DeferredWorld;
use bevy::math::Vec4;
use bevy::prelude::*;
use bevy::render::extract_resource::ExtractResource;

/// Capacity of the probe table, mirrored by `wow_model.wgsl`'s `prop_probes` array (keep in sync):
/// a city WMO streams in thousands of lit interior props at once.
pub const MAX_PROP_PROBES: usize = 8192;

/// The step [`ProbeKey`] rounds a coefficient onto, so probes that agree to within it share one
/// slot. `WOW_PROBE_KEY_STEP=<f>` overrides it for a measurement.
///
/// Chosen by measurement, in Ironforge at grom's login spot. Keying on exact bits, as this did
/// before, shares only between props no MOLR light reaches *and* whose baked MODD colour matches
/// exactly — 3,883 distinct probes from one standing position, 5,543 at a far clip of 777, and the
/// table saturated during his world load. The distinctness is the per-prop baked colour, not the
/// prop's position: quantizing the *position* the probe folds at, even onto a 16 yd grid, removed
/// only 4.5% of the slots, while this step removes 35%.
///
/// The cost is that a sharing prop reads the first claimer's rows instead of its own, so its light
/// is wrong by at most one step. Measured against a render of a lit Ironforge storeroom: the whole
/// probe lane is worth ≤ 14/255 on 7.6% of the frame (`WOW_PROBE_CAP=0` against the full table),
/// and every step from 1/128 up to a deliberately absurd 1.0 — which collapses the scene to 13
/// probes — renders **byte-identical** to exact keying. 1/32 is well inside that, and leaves the
/// table ~1.5× further from saturation.
const PROBE_KEY_STEP: f32 = 1.0 / 32.0;

/// A probe's rows, quantized to [`PROBE_KEY_STEP`]: probes that agree to within one step share a
/// slot, which keeps the **first claimer's exact rows** — the quantization decides who shares, it
/// never reaches the light the shader reads.
#[derive(Clone, PartialEq, Eq, Hash)]
struct ProbeKey([[i32; 4]; 7]);

impl ProbeKey {
    fn of(coeffs: &[Vec4; 7]) -> Self {
        let inv = 1.0 / probe_key_step();
        Self(coeffs.map(|v| v.to_array().map(|c| (c * inv).round() as i32)))
    }
}

/// The table's usable height. `WOW_PROBE_CAP=<n>` shrinks it, which is the only way to see what
/// overflow costs on screen without walking a city until it saturates: `WOW_PROBE_CAP=0` renders
/// every interior prop on the fallback law.
fn probe_cap() -> usize {
    static C: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *C.get_or_init(|| {
        std::env::var("WOW_PROBE_CAP")
            .ok()
            .and_then(|v| v.parse().ok())
            .filter(|&n| n <= MAX_PROP_PROBES)
            .unwrap_or(MAX_PROP_PROBES)
    })
}

/// [`PROBE_KEY_STEP`], overridable for a measurement.
fn probe_key_step() -> f32 {
    static S: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *S.get_or_init(|| {
        std::env::var("WOW_PROBE_KEY_STEP")
            .ok()
            .and_then(|v| v.parse().ok())
            .filter(|s: &f32| *s > 0.0)
            .unwrap_or(PROBE_KEY_STEP)
    })
}

/// The main-world slot table: a slab whose freed slots recycle first, with identical probes sharing
/// a refcounted slot (without it a login scene's prop WMOs overflow the table). The rows sit behind
/// an `Arc`: the render extract is a pointer bump, and `make_mut` copies when a change races it.
#[derive(Resource)]
pub struct PropProbes {
    rows: Arc<Vec<[[f32; 4]; 7]>>,
    free: Vec<u16>,
    high: usize,
    /// Probe bits to live slot, for as long as the slot's refcount lasts.
    by_key: HashMap<ProbeKey, u16>,
    /// Per slot `(refcount, key)`, `None` when free; a `None` key marks an owned, unshared slot.
    slots: Vec<Option<(u32, Option<ProbeKey>)>>,
    /// Bumped on every write; the render-world upload watches it.
    generation: u64,
    /// Peak distinct occupancy, logged by the spawner on overflow.
    peak: usize,
    /// Slots written since the last publish, `[lo, hi)`: the upload writes only this span.
    dirty: Option<(usize, usize)>,
    /// The distinct probes refused while the table was full, so the overflow report can say how
    /// far past capacity the demand actually ran. That number is the whole question when the table
    /// saturates: a small overflow is answered by sharing harder, a large one only by more slots.
    overflow: HashSet<ProbeKey>,
}

impl Default for PropProbes {
    fn default() -> Self {
        Self {
            rows: Arc::new(vec![[[0.0; 4]; 7]; MAX_PROP_PROBES]),
            free: Vec::new(),
            high: 0,
            by_key: HashMap::new(),
            slots: vec![None; MAX_PROP_PROBES],
            generation: 0,
            peak: 0,
            dirty: None,
            overflow: HashSet::new(),
        }
    }
}

impl PropProbes {
    /// Claims a slot, sharing a live identical probe's; `None` when the table is full of distinct
    /// probes, and the caller then lights the prop as exterior.
    pub fn alloc(&mut self, coeffs: [Vec4; 7]) -> Option<u16> {
        let key = ProbeKey::of(&coeffs);
        if let Some(&slot) = self.by_key.get(&key) {
            if let Some(Some((refs, _))) = self.slots.get_mut(slot as usize) {
                *refs += 1;
                return Some(slot);
            }
        }
        let Some(slot) = self.take_free_slot() else {
            self.overflow.insert(key);
            return None;
        };
        Arc::make_mut(&mut self.rows)[slot as usize] = coeffs.map(|v| v.to_array());
        self.by_key.insert(key.clone(), slot);
        self.slots[slot as usize] = Some((1, Some(key)));
        self.touch(slot);
        self.peak = self.peak.max(self.high - self.free.len());
        Some(slot)
    }

    /// Claims an owned slot for a moving entity's probe, never shared, since two units in one room
    /// ramp independently; the holder rewrites it with [`Self::update_owned`].
    pub(crate) fn alloc_owned(&mut self, coeffs: [Vec4; 7]) -> Option<u16> {
        let slot = self.take_free_slot()?;
        Arc::make_mut(&mut self.rows)[slot as usize] = coeffs.map(|v| v.to_array());
        self.slots[slot as usize] = Some((1, None));
        self.touch(slot);
        self.peak = self.peak.max(self.high - self.free.len());
        Some(slot)
    }

    /// Rewrites an owned slot in place. A shared or free slot is refused with a warning: a holder
    /// pointing at one is stale, and a silent no-op would leave it black.
    pub(crate) fn update_owned(&mut self, slot: u16, coeffs: [Vec4; 7]) {
        if !matches!(self.slots.get(slot as usize), Some(Some((_, None)))) {
            warn_once!("update_owned({slot}) on a non-owned slot — the holder's slot is stale");
            return;
        }
        Arc::make_mut(&mut self.rows)[slot as usize] = coeffs.map(|v| v.to_array());
        self.touch(slot);
    }

    fn touch(&mut self, slot: u16) {
        let s = slot as usize;
        self.dirty = Some(match self.dirty {
            Some((lo, hi)) => (lo.min(s), hi.max(s + 1)),
            None => (s, s + 1),
        });
        self.generation += 1;
    }

    fn take_free_slot(&mut self) -> Option<u16> {
        match self.free.pop() {
            Some(s) => Some(s),
            None if self.high < probe_cap() => {
                self.high += 1;
                Some((self.high - 1) as u16)
            }
            None => None,
        }
    }

    /// Live and peak distinct occupancy.
    pub fn occupancy(&self) -> (usize, usize) {
        (self.high - self.free.len(), self.peak)
    }

    /// How many distinct probes have been refused for want of a slot: the demand past capacity.
    pub fn overflow(&self) -> usize {
        self.overflow.len()
    }

    /// Drops one reference, freeing at zero; besides the [`PropProbeSlot`] hook, the interior
    /// classifier calls it for a slot whose anchor was despawned before its component landed.
    pub(crate) fn release(&mut self, slot: u16) {
        let Some(entry) = self.slots.get_mut(slot as usize) else {
            return;
        };
        let Some((refs, _)) = entry else {
            return;
        };
        *refs -= 1;
        if *refs > 0 {
            return;
        }
        let Some((_, key)) = entry.take() else {
            return;
        };
        if let Some(key) = key {
            self.by_key.remove(&key);
        }
        // Zeroed, so a stale `MeshTag` in a frame of despawn skew reads black.
        Arc::make_mut(&mut self.rows)[slot as usize] = [[0.0; 4]; 7];
        self.touch(slot);
        self.free.push(slot);
    }
}

/// The render-world mirror of the probe table, an `Arc` bump per frame.
#[derive(Resource, Clone, ExtractResource)]
pub(crate) struct PropProbeExtract {
    rows: Arc<Vec<[[f32; 4]; 7]>>,
    high: usize,
    generation: u64,
    /// The rows this generation changed, `[lo, hi)`; `None` means everything up to `high`.
    dirty: Option<(usize, usize)>,
}

impl Default for PropProbeExtract {
    fn default() -> Self {
        Self {
            rows: Arc::new(Vec::new()),
            high: 0,
            // Not `PropProbes`' initial 0, so the first publish sends even an empty table.
            generation: u64::MAX,
            dirty: None,
        }
    }
}

/// Main world, after the spawners: publishes the table for extraction when it changed.
pub(super) fn publish_prop_probes(
    mut probes: ResMut<PropProbes>,
    mut out: ResMut<PropProbeExtract>,
) {
    if out.generation != probes.generation {
        // After a skipped generation the whole allocated span goes, not just the last change.
        let consecutive = out.generation.wrapping_add(1) == probes.generation
            || out
                .dirty
                .is_some_and(|_| out.generation != u64::MAX && probes.generation > out.generation);
        let dirty = probes.dirty.take();
        out.dirty = if consecutive { dirty } else { None };
        out.rows = Arc::clone(&probes.rows);
        out.high = probes.high;
        out.generation = probes.generation;
    }
}

/// Byte offset of the probe region in the shared light buffer, after the per-frame blob and
/// MONKEY (rainshelter) the rain-shelter grid region.
pub fn prop_probe_region_offset() -> u64 {
    super::global_light::per_frame_blob_bytes() + crate::weather::shelter::REGION_BYTES
}

/// Render world, in `PrepareResources`: writes the probe region when the table changed; the
/// per-frame upload writes only the prefix, so the region persists between changes.
pub(super) fn upload_prop_probes(
    queue: Res<bevy::render::renderer::RenderQueue>,
    buffer: Option<Res<super::SharedLightBuffer>>,
    data: Option<Res<PropProbeExtract>>,
    mut last: Local<Option<u64>>,
) {
    let (Some(buffer), Some(data)) = (buffer, data) else {
        return;
    };
    if *last == Some(data.generation) {
        return;
    }
    // Only the changed span when this follows the last upload; the whole allocated span on the
    // first upload and after an unseen generation, so the GPU never keeps a rewritten row.
    let high = data.high.min(data.rows.len());
    let (lo, hi) = match (data.dirty, *last) {
        (Some((lo, hi)), Some(seen)) if seen.wrapping_add(1) == data.generation => {
            (lo.min(high), hi.min(high))
        }
        _ => (0, high),
    };
    *last = Some(data.generation);
    let rows = &data.rows[lo..hi];
    if !rows.is_empty() {
        queue.write_buffer(
            &buffer.0,
            prop_probe_region_offset() + (lo * std::mem::size_of::<[[f32; 4]; 7]>()) as u64,
            bytemuck::cast_slice(rows),
        );
    }
}

/// On one entity per lit interior prop; its hook returns the slot to the table. `on_replace`, not
/// `on_remove`: an insert over a live slot must free the old one, and `on_remove` never fires on
/// an overwrite.
#[derive(Component)]
#[component(on_replace = free_prop_probe_slot)]
pub struct PropProbeSlot(pub u16);

fn free_prop_probe_slot(mut world: DeferredWorld, ctx: HookContext) {
    let slot = world
        .get::<PropProbeSlot>(ctx.entity)
        .map(|s| s.0)
        .expect("on_replace runs with the outgoing component still present");
    world.resource_mut::<PropProbes>().release(slot);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The step decides who shares; it never reaches the rows the shader reads. A prop that
    /// joins another's slot takes the **first claimer's exact** light, not a rounded one — which
    /// is why quantizing the key is safe where quantizing the fold's inputs would not be.
    #[test]
    fn probes_within_one_step_share_the_first_claimers_exact_rows() {
        let mut t = PropProbes::default();
        let exact = [Vec4::splat(0.5); 7];
        let near = [Vec4::splat(0.5 + PROBE_KEY_STEP / 4.0); 7];
        let a = t.alloc(exact).unwrap();
        let b = t.alloc(near).unwrap();
        assert_eq!(a, b, "a probe within a step of a live one shares its slot");
        assert_eq!(
            t.rows[a as usize],
            exact.map(|v| v.to_array()),
            "the slot keeps the first claimer's exact rows, not the rounded key"
        );

        // A step away is a different probe, and gets its own slot.
        let far = [Vec4::splat(0.5 + PROBE_KEY_STEP * 2.0); 7];
        assert_ne!(t.alloc(far).unwrap(), a);
    }

    /// The overflow count is the whole question when the table saturates: a small one is answered
    /// by sharing harder, a large one only by more slots. It counts *distinct* refusals, so a room
    /// asking for the same probe a hundred times does not read as a hundred missing slots.
    #[test]
    fn a_full_table_counts_the_distinct_probes_it_refused() {
        let mut t = PropProbes::default();
        // Fill it: each probe is more than a step from the last, so none share.
        for i in 0..MAX_PROP_PROBES {
            let v = (i as f32) * PROBE_KEY_STEP * 2.0;
            assert!(t.alloc([Vec4::splat(v); 7]).is_some(), "slot {i}");
        }
        assert_eq!(t.overflow(), 0, "a table that fits refuses nothing");

        let past = |k: usize| [Vec4::splat((MAX_PROP_PROBES + k) as f32 * PROBE_KEY_STEP * 2.0); 7];
        assert!(t.alloc(past(1)).is_none(), "the table is full");
        assert!(t.alloc(past(1)).is_none());
        assert_eq!(t.overflow(), 1, "the same refused probe counts once");
        assert!(t.alloc(past(2)).is_none());
        assert_eq!(t.overflow(), 2, "a second distinct probe is a second count");
    }

    #[test]
    fn identical_probes_share_one_slot_and_refcount() {
        let mut t = PropProbes::default();
        let c = [Vec4::splat(0.5); 7];
        let a = t.alloc(c).unwrap();
        let b = t.alloc(c).unwrap();
        assert_eq!(a, b); // identical content shares one slot
        let other = t.alloc([Vec4::splat(0.25); 7]).unwrap();
        assert_ne!(a, other);
        // The first release keeps the shared slot alive; the second frees it.
        t.release(a);
        assert_ne!(t.rows[a as usize], [[0.0; 4]; 7]);
        t.release(b);
        assert_eq!(t.rows[a as usize], [[0.0; 4]; 7]); // freed reads black, not stale light
        let c2 = t.alloc(c).unwrap(); // the freed slot recycles
        assert_eq!(c2, a);
        assert_eq!(t.high, 2);
    }

    #[test]
    fn overwriting_a_probe_slot_frees_the_old_one() {
        let mut w = World::new();
        let mut t = PropProbes::default();
        let a = t.alloc([Vec4::splat(0.5); 7]).unwrap();
        let b = t.alloc([Vec4::splat(0.25); 7]).unwrap();
        w.insert_resource(t);
        let e = w.spawn(PropProbeSlot(a)).id();
        w.entity_mut(e).insert(PropProbeSlot(b));
        let t = w.resource::<PropProbes>();
        assert_eq!(
            t.rows[a as usize], [[0.0; 4]; 7],
            "the overwritten slot is freed"
        );
        assert_ne!(t.rows[b as usize], [[0.0; 4]; 7], "the new slot is live");
        w.entity_mut(e).despawn();
        let t = w.resource::<PropProbes>();
        assert_eq!(t.rows[b as usize], [[0.0; 4]; 7], "despawn still frees");
    }

    #[test]
    fn owned_slots_never_dedup_and_update_in_place() {
        let mut t = PropProbes::default();
        let c = [Vec4::splat(0.5); 7];
        let a = t.alloc_owned(c).unwrap();
        let b = t.alloc_owned(c).unwrap();
        assert_ne!(a, b); // identical content still gets its own slot
        let g0 = t.generation;
        t.update_owned(a, [Vec4::splat(0.7); 7]);
        assert_eq!(t.rows[a as usize], [[0.7; 4]; 7]);
        assert!(t.generation > g0, "in-place update must republish");
        // A shared slot ignores `update_owned`.
        let d = t.alloc(c).unwrap();
        let before = t.rows[d as usize];
        t.update_owned(d, [Vec4::splat(0.9); 7]);
        assert_eq!(t.rows[d as usize], before);
        // An owned slot frees through the same release, zeroes, and recycles.
        t.release(a);
        assert_eq!(t.rows[a as usize], [[0.0; 4]; 7]);
        assert_eq!(t.alloc_owned(c).unwrap(), a);
    }

    #[test]
    fn alloc_fails_gracefully_at_capacity() {
        let mut t = PropProbes::default();
        for i in 0..MAX_PROP_PROBES {
            let unique = [Vec4::splat(i as f32 + 1.0); 7];
            assert!(t.alloc(unique).is_some());
        }
        assert!(t.alloc([Vec4::splat(-1.0); 7]).is_none());
        // A duplicate of a live probe still succeeds at capacity, costing no slot.
        assert!(t.alloc([Vec4::splat(1.0); 7]).is_some());
    }

    #[test]
    fn extracted_rows_are_copy_on_write() {
        let mut t = PropProbes::default();
        let a = t.alloc([Vec4::splat(0.5); 7]).unwrap();
        let extracted = Arc::clone(&t.rows);
        t.release(a);
        assert_eq!(extracted[a as usize], [[0.5; 4]; 7]); // the render copy is untouched
        assert_eq!(t.rows[a as usize], [[0.0; 4]; 7]);
    }
}
