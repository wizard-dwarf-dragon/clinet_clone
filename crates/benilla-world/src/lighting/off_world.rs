//! The off-world light-buffer registry: the ONE list of light buffers outside the world frame
//! (portrait studio, body pane, glue scene, UI model pool) and which shared regions each takes.
//!
//! An off-world view binds its own `wow_light`-layout buffer ([`super::LightBlob`]) in place of
//! the world's [`super::SharedLightBuffer`]. Some regions of that layout are filled by the world's
//! uploads, not by the view: the skin palettes, the per-instance tint, the mat-anim rows and the
//! world's surface/law rows. A view registers here once, naming the regions it takes; every
//! region upload reads this registry. Diagram: `off_world.md` next to this file.

use std::collections::BTreeMap;

use bevy::prelude::*;
use bevy::render::extract_resource::ExtractResource;
use bevy::render::render_resource::Buffer;

/// A region of the `wow_light` layout that the world's uploads write into off-world buffers too.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OffWorldRegion {
    /// The skin palettes, the rig slot table and the rig origins (`rig_palette`). Only the rows of
    /// rigs marked mirrored reach off-world buffers.
    RigPalette,
    /// The per-instance body tint by rig slot (`instance_tint`); a zeroed region is "no tint".
    InstanceTint,
    /// The texture-animation delta rows (`mat_anim_table`); a zeroed region is the seed pose.
    MatAnim,
    /// The world's MonkeyFrame rows 15..=18: normal maps, relief and the law's gains.
    SceneLaw,
}

impl OffWorldRegion {
    const fn bit(self) -> u8 {
        1 << self as u8
    }
}

/// A set of [`OffWorldRegion`]s.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct OffWorldRegions(u8);

impl OffWorldRegions {
    pub const fn of(regions: &[OffWorldRegion]) -> Self {
        let mut bits = 0;
        let mut i = 0;
        while i < regions.len() {
            bits |= regions[i].bit();
            i += 1;
        }
        Self(bits)
    }

    pub const fn contains(self, region: OffWorldRegion) -> bool {
        self.0 & region.bit() != 0
    }
}

/// A registered buffer's identity: the same GPU buffer re-registered is not a change.
trait SameBuffer {
    fn same(&self, other: &Self) -> bool;
}

impl SameBuffer for Buffer {
    fn same(&self, other: &Self) -> bool {
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::buffer_id(self)
            == <active_renderer::ActiveRenderer as ::renderer::Renderer>::buffer_id(other)
    }
}

/// The views by key, in key order, and a generation that moves only on a real change (a new key,
/// another buffer, other regions). Generic so the rules are testable without a GPU.
#[derive(Clone)]
struct Views<B> {
    views: BTreeMap<&'static str, (B, OffWorldRegions)>,
    generation: u64,
}

impl<B> Default for Views<B> {
    fn default() -> Self {
        Self {
            views: BTreeMap::new(),
            generation: 0,
        }
    }
}

impl<B: SameBuffer + Clone> Views<B> {
    fn register(&mut self, key: &'static str, buffer: &B, regions: OffWorldRegions) {
        if let Some((b, r)) = self.views.get(key) {
            if b.same(buffer) && *r == regions {
                return;
            }
        }
        self.views.insert(key, (buffer.clone(), regions));
        self.generation += 1;
    }

    fn buffers(&self, region: OffWorldRegion) -> impl Iterator<Item = &B> {
        self.views
            .values()
            .filter(move |(_, r)| r.contains(region))
            .map(|(b, _)| b)
    }
}

/// The off-world light buffers, by key, with the regions each takes from the world's uploads.
/// Register once per buffer; the uploads re-send whole regions when the registry changes, so a
/// view that joins late, or replaces its buffer, is filled at once.
#[derive(Resource, Clone, Default, ExtractResource)]
pub struct OffWorldLightBuffers(Views<Buffer>);

impl OffWorldLightBuffers {
    /// Register (or update) `key`'s buffer and regions. Re-registering the same buffer and
    /// regions changes nothing.
    pub fn register(&mut self, key: &'static str, buffer: &Buffer, regions: OffWorldRegions) {
        self.0.register(key, buffer, regions);
    }

    /// Every registered buffer that takes `region`, in key order.
    pub fn buffers(&self, region: OffWorldRegion) -> impl Iterator<Item = &Buffer> {
        self.0.buffers(region)
    }

    /// Moves on every change to the registry; uploads fold it into their change gates.
    pub fn generation(&self) -> u64 {
        self.0.generation
    }
}

pub(super) fn plugin(app: &mut App) {
    app.init_resource::<OffWorldLightBuffers>().add_plugins(
        bevy::render::extract_resource::ExtractResourcePlugin::<OffWorldLightBuffers>::default(),
    );
}

#[cfg(test)]
mod tests {
    use super::OffWorldRegion::*;
    use super::*;

    /// A stand-in buffer: same id = same buffer.
    #[derive(Clone, Debug, PartialEq)]
    struct Fake(u32);
    impl SameBuffer for Fake {
        fn same(&self, other: &Self) -> bool {
            self == other
        }
    }

    const PORTRAIT: OffWorldRegions = OffWorldRegions::of(&[RigPalette, SceneLaw]);
    const GLUE: OffWorldRegions =
        OffWorldRegions::of(&[RigPalette, InstanceTint, MatAnim, SceneLaw]);

    #[test]
    fn a_region_set_holds_exactly_what_it_names() {
        assert!(PORTRAIT.contains(RigPalette) && PORTRAIT.contains(SceneLaw));
        assert!(!PORTRAIT.contains(InstanceTint) && !PORTRAIT.contains(MatAnim));
        for r in [RigPalette, InstanceTint, MatAnim, SceneLaw] {
            assert!(GLUE.contains(r), "{r:?}");
        }
        assert_eq!(OffWorldRegions::default(), OffWorldRegions::of(&[]));
    }

    #[test]
    fn each_upload_sees_only_the_views_that_take_its_region() {
        let mut v = Views::default();
        v.register("portrait", &Fake(1), PORTRAIT);
        v.register("glue_scene", &Fake(2), GLUE);
        let ids = |r| v.buffers(r).map(|b| b.0).collect::<Vec<_>>();
        assert_eq!(
            ids(RigPalette),
            vec![2, 1],
            "key order: glue_scene, portrait"
        );
        assert_eq!(ids(SceneLaw), vec![2, 1]);
        assert_eq!(ids(InstanceTint), vec![2]);
        assert_eq!(ids(MatAnim), vec![2]);
    }

    #[test]
    fn the_generation_moves_only_on_a_real_change() {
        let mut v = Views::default();
        v.register("glue_scene", &Fake(2), GLUE);
        assert_eq!(v.generation, 1);
        v.register("glue_scene", &Fake(2), GLUE);
        assert_eq!(
            v.generation, 1,
            "the same buffer and regions again: no change"
        );
        v.register("glue_scene", &Fake(3), GLUE);
        assert_eq!(v.generation, 2, "a replaced buffer must refill");
        v.register("glue_scene", &Fake(3), PORTRAIT);
        assert_eq!(v.generation, 3, "other regions must refill");
        assert_eq!(v.buffers(MatAnim).count(), 0);
    }
}
