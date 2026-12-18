//! The process texture-filter policy: `trilinear` and `anisotropic` resolved into one filter mode,
//! as the reference holds it in two globals.
//!
//! `TextureCreate` (`0x449d90`) hands `0x449ae0` an `applyGlobal` flag; when it is 1, the filter
//! bits 0-2 are overwritten from `[0x835250]` (static 3) and the aniso bits 9-13 from
//! `(mode == 5 ? [0x835254] : 1)`, globals set only from the CVar callbacks (`0x449ac0`,
//! `0x449ad0`). Terrain (`0x6c4c77`), WMO (the same wrapper `0x6c4c20`), M2 (`0x71da72`) and the
//! liquid sheets (`0x68abab`) pass 1. Six subsystems pass 0 and keep their own mode: weather
//! sprites (a hard-coded mode 4), the minimap, glue and loading screens, Lua texture widgets, the
//! sky and footprint decals (`0x699bd0`).
//!
//! Mode 3 is `GL_LINEAR_MIPMAP_NEAREST`, 4 `GL_LINEAR_MIPMAP_LINEAR`, 5 trilinear with anisotropy
//! N (applied at `0x59f170`). `trilinear` (`0x688608`, registered `"0"`) sets 4; `anisotropic`
//! (`0x6887d0`, registered `"1"`) above 1 sets 5 and outranks it.
//!
//! A fresh install renders at mode 4: `hwDetect` (`0x641260`, `0x639a60`) sets sixteen video CVars
//! from `VideoHardware.dbc`, and any current GPU takes the fallback scan (`0x641610`, its tier from
//! `0x58bc90`), whose rows 169 and 170 set `trilinear` 1 at both CPU tiers. `anisotropic` is not
//! one of the sixteen (`0xc7f2e4` is absent from `[0x639a60, 0x639b80)`), so anisotropy stays off.
//!
//! A process global because a sampler is baked into the [`Image`] at load, by an async loader
//! ([`crate::blp`]) and by systems ([`crate::world_assets`]) that share no resource.
//!
//! It is NOT latched. The reference's UI says "enabled upon restart" because its sampler state
//! lived inside each `TextureCreate` call and nothing kept a list of live textures; ours can be
//! re-stamped in place, so [`crate::tex_filter_live`] re-samples every resident governed texture
//! when the policy moves and the setting applies in the session. The one thing that makes that
//! possible is [`POLICY_SAMPLER_LABEL`]: a governed sampler wears it, so the refresh can tell a
//! texture that takes the policy from one of the six `applyGlobal = 0` subsystems that keeps its
//! own mode.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;

use bevy::image::Image;
use bevy::image::ImageAddressMode;
use bevy::image::ImageFilterMode;
use bevy::image::ImageSampler;
use bevy::image::ImageSamplerDescriptor;
use bevy::prelude::*;
use bevy::render::render_resource::FilterMode;

/// The reference's `anisotropic` range: its callback parses 1-16, then clamps to the device cap
/// (`0x689110`).
pub const ANISO_RANGE: std::ops::RangeInclusive<u32> = 1..=16;

/// The label every policy-governed sampler wears, and the whole basis on which the live refresh
/// decides what to re-sample.
///
/// The reference splits textures the same way, by the `applyGlobal` flag `TextureCreate`
/// (`0x449d90`) hands `0x449ae0`: terrain, WMO, M2 and the liquid sheets pass 1 and take the two
/// globals, and six subsystems pass 0 and keep a mode of their own (weather sprites, the minimap,
/// glue and loading screens, Lua texture widgets, the sky, footprint decals). A `1` here is this
/// label, written by [`TexFilterSetting::descriptor`]; a `0` is any other sampler, which the
/// refresh leaves alone. It reaches the GPU as the `wgpu` sampler's own label too, so a capture
/// names them.
pub const POLICY_SAMPLER_LABEL: &str = "wow_tex_policy";

/// `trilinear` and `anisotropic` resolved into the policy every sampler takes. Aniso outranks
/// trilinear in either callback order: `anisotropic >= 2` writes mode 5 (`0x68919f`), and
/// `trilinear` writes mode 4 (`0x688d0f`) only while the aniso bit is clear (`0x688d0d`).
#[derive(Resource, Clone, Copy, PartialEq, Eq, Debug)]
pub struct TexFilterSetting {
    /// `trilinear`: mode 4 when set and aniso is off.
    pub trilinear: bool,
    /// `anisotropic`: 1 is off; 2 and up is mode 5 at that level.
    pub aniso: u32,
}

impl Default for TexFilterSetting {
    /// A fresh install: `trilinear` on, as `hwDetect` sets it, and `anisotropic` off.
    /// `$WOW_TRILINEAR` and `$WOW_ANISO` override for the session only, like `$WOW_MSAA`, so an A/B
    /// never sticks in `config.toml`.
    fn default() -> Self {
        let env_flag = |k: &str| {
            std::env::var(k)
                .ok()
                .map(|v| !matches!(v.as_str(), "" | "0" | "off"))
        };
        Self {
            trilinear: env_flag("WOW_TRILINEAR").unwrap_or(true),
            aniso: std::env::var("WOW_ANISO")
                .ok()
                .and_then(|v| v.parse::<u32>().ok())
                .map_or(1, |v| v.clamp(*ANISO_RANGE.start(), *ANISO_RANGE.end())),
        }
    }
}

impl TexFilterSetting {
    /// The reference's filter mode (`[0x835250]`); the two CVars reach only 3, 4 and 5.
    pub fn mode(self) -> u8 {
        if self.aniso >= 2 {
            5
        } else if self.trilinear {
            4
        } else {
            3
        }
    }

    /// Mode 3 selects the nearer mip; 4 and 5 blend the two.
    pub fn mipmap_filter(self) -> ImageFilterMode {
        match self.mode() {
            3 => ImageFilterMode::Nearest,
            _ => ImageFilterMode::Linear,
        }
    }

    /// The same, for a lane that builds a raw wgpu `SamplerDescriptor`.
    pub fn gpu_mipmap_filter(self) -> FilterMode {
        match self.mode() {
            3 => FilterMode::Nearest,
            _ => FilterMode::Linear,
        }
    }

    /// The sampler an `applyGlobal = 1` subsystem takes: the texture's own authored address mode,
    /// linear magnification and minification, and this policy's mip filter and anisotropy. The one
    /// constructor for a governed sampler, so [`POLICY_SAMPLER_LABEL`] cannot be forgotten on a
    /// lane and silently opt that lane out of every later change.
    pub fn descriptor(self, repeat_u: bool, repeat_v: bool) -> ImageSamplerDescriptor {
        // The M2 texture record's own bits (`flags & 0x1/0x2`): a cutout card authors UVs past
        // `0..1` to clamp onto its transparent border, where repeat folds its opaque middle in.
        let mode = |repeat: bool| {
            if repeat {
                ImageAddressMode::Repeat
            } else {
                ImageAddressMode::ClampToEdge
            }
        };
        ImageSamplerDescriptor {
            label: Some(POLICY_SAMPLER_LABEL.to_owned()),
            address_mode_u: mode(repeat_u),
            address_mode_v: mode(repeat_v),
            mag_filter: ImageFilterMode::Linear,
            min_filter: ImageFilterMode::Linear,
            mipmap_filter: self.mipmap_filter(),
            anisotropy_clamp: self.anisotropy_clamp(),
            ..Default::default()
        }
    }

    /// Re-stamp the two fields a policy owns onto a descriptor that already exists, leaving every
    /// other field — the address mode above all — exactly as its lane authored it. The live
    /// refresh's one edit: it re-reads each resident texture's own descriptor and changes only
    /// this much, so a lane that wants a different wrap or lod clamp keeps it.
    pub fn restamp(self, desc: &mut ImageSamplerDescriptor) {
        desc.mipmap_filter = self.mipmap_filter();
        desc.anisotropy_clamp = self.anisotropy_clamp();
    }

    /// The policy as one non-zero word; bit 0 marks it published, so `0` can mean "nobody has".
    fn packed(self) -> u32 {
        let aniso = self.aniso.clamp(*ANISO_RANGE.start(), *ANISO_RANGE.end());
        1 | u32::from(self.trilinear) << 1 | aniso << 2
    }

    /// [`Self::packed`] read back; `None` for the unpublished `0`.
    fn unpack(word: u32) -> Option<Self> {
        (word & 1 != 0).then_some(Self {
            trilinear: word & 2 != 0,
            aniso: word >> 2,
        })
    }

    /// The max anisotropy, `(mode == 5 ? [0x835254] : 1)` (`0x449afc`). wgpu takes a clamp above 1
    /// only with every filter `Linear`, which mode 5 always has.
    pub fn anisotropy_clamp(self) -> u16 {
        if self.mode() == 5 {
            self.aniso.clamp(*ANISO_RANGE.start(), *ANISO_RANGE.end()) as u16
        } else {
            1
        }
    }
}

/// The live policy as one word, so every loader lane reads it per texture without a lock. `0` is
/// "nothing published yet", which is why [`TexFilterSetting::packed`] always sets bit 0.
static POLICY: AtomicU32 = AtomicU32::new(0);

/// Bumped by [`publish_tex_filter`] whenever the published value actually moves. The live refresh
/// keys off this rather than off change detection, so it does not matter which world, which
/// schedule or which observer did the publishing.
static REVISION: AtomicU32 = AtomicU32::new(0);

/// The unpublished fallback, resolved once: [`TexFilterSetting::default`] reads the environment,
/// and this is on the path of every texture load.
static UNPUBLISHED: OnceLock<TexFilterSetting> = OnceLock::new();

/// Publish the resolved policy, from the CVar load (`benilla_app::cvars::load_config`, the
/// `CvarLoad` set): after `config.toml` is folded in, before any system can request a texture.
///
/// Called again on every `trilinear` / `anisotropic` write (`benilla_app::video::on_cvar`), which
/// is what makes the setting live — see [`crate::tex_filter_live`].
pub fn publish_tex_filter(setting: TexFilterSetting) {
    let word = setting.packed();
    // `swap`, not a load-then-store: two writers would otherwise agree on the value and disagree
    // on whether it moved, and a lost bump is a refresh that never runs.
    if POLICY.swap(word, Ordering::Relaxed) != word {
        REVISION.fetch_add(1, Ordering::Relaxed);
    }
}

/// The policy every sampler takes; unpublished (the world viewer, a headless test), it is
/// [`TexFilterSetting::default`], a fresh install's value.
pub fn tex_filter() -> TexFilterSetting {
    TexFilterSetting::unpack(POLICY.load(Ordering::Relaxed))
        .unwrap_or_else(|| *UNPUBLISHED.get_or_init(TexFilterSetting::default))
}

/// This image's governed sampler descriptor, or `None` when it keeps a mode of its own.
///
/// The one place the `applyGlobal` split is decided at runtime, read by the live refresh
/// (`benilla_world::tex_filter_live`) over every resident `Image`. A descriptor built anywhere but
/// [`TexFilterSetting::descriptor`] is not governed, by construction: it has no label to match.
pub fn governed_sampler(image: &Image) -> Option<&ImageSamplerDescriptor> {
    match &image.sampler {
        ImageSampler::Descriptor(desc) if desc.label.as_deref() == Some(POLICY_SAMPLER_LABEL) => {
            Some(desc)
        }
        _ => None,
    }
}

/// How many times the published policy has moved. Compared against a remembered copy; never
/// interpreted, so the wrap at `u32::MAX` is only a missed refresh after four billion writes.
pub fn tex_filter_revision() -> u32 {
    REVISION.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `hwDetect`'s row-170 outcome, mode 4. `Default` is also the unpublished fallback; it reads
    /// the env, so a set lever skips the test.
    #[test]
    fn what_ships_is_trilinear_with_anisotropy_off() {
        if std::env::var_os("WOW_TRILINEAR").is_some() || std::env::var_os("WOW_ANISO").is_some() {
            return; // an A/B session owns the value; the levers are tested below on literals
        }
        let shipped = TexFilterSetting::default();
        assert!(
            shipped.trilinear,
            "hwDetect sets trilinear on rows 169 and 170"
        );
        assert_eq!(
            shipped.aniso, 1,
            "anisotropic is not one of hwDetect's sixteen"
        );
        assert_eq!(shipped.mode(), 4);
        assert_eq!(shipped.mipmap_filter(), ImageFilterMode::Linear);
        assert_eq!(shipped.anisotropy_clamp(), 1);
    }

    /// The registered strings alone, mode 3, reached when `config.toml` or `$WOW_TRILINEAR` says 0.
    #[test]
    fn the_registrars_own_string_is_still_mode_three() {
        let registrar = TexFilterSetting {
            trilinear: false,
            aniso: 1,
        };
        assert_eq!(registrar.mode(), 3);
        assert_eq!(registrar.mipmap_filter(), ImageFilterMode::Nearest);
        assert_eq!(registrar.gpu_mipmap_filter(), FilterMode::Nearest);
        assert_eq!(registrar.anisotropy_clamp(), 1);
    }

    #[test]
    fn trilinear_alone_is_mode_four() {
        let s = TexFilterSetting {
            trilinear: true,
            aniso: 1,
        };
        assert_eq!(s.mode(), 4);
        assert_eq!(s.mipmap_filter(), ImageFilterMode::Linear);
        assert_eq!(s.anisotropy_clamp(), 1);
    }

    #[test]
    fn aniso_outranks_trilinear_in_both_directions() {
        for trilinear in [false, true] {
            let s = TexFilterSetting {
                trilinear,
                aniso: 8,
            };
            assert_eq!(s.mode(), 5, "aniso 8 is mode 5 with trilinear={trilinear}");
            assert_eq!(s.mipmap_filter(), ImageFilterMode::Linear);
            assert_eq!(s.anisotropy_clamp(), 8);
        }
    }

    #[test]
    fn aniso_one_is_off() {
        let s = TexFilterSetting {
            trilinear: false,
            aniso: 1,
        };
        assert_eq!(s.mode(), 3);
    }

    /// The word every lane reads, both ways, over the whole declared range — and `0` reserved,
    /// since that is the only thing standing between an unpublished process and a policy that
    /// claims trilinear is off.
    #[test]
    fn the_packed_word_round_trips_and_zero_stays_unpublished() {
        assert_eq!(TexFilterSetting::unpack(0), None);
        for trilinear in [false, true] {
            for aniso in ANISO_RANGE {
                let s = TexFilterSetting { trilinear, aniso };
                let word = s.packed();
                assert_ne!(word, 0, "{s:?} packed to the unpublished sentinel");
                assert_eq!(TexFilterSetting::unpack(word), Some(s));
            }
        }
    }

    /// An out-of-range `aniso` cannot pack into a word that reads back as a different setting;
    /// the clamp is the reference's own (`0x689110`).
    #[test]
    fn packing_clamps_anisotropy_into_the_references_range() {
        for (asked, want) in [(0, 1), (17, 16), (u32::MAX, 16)] {
            let s = TexFilterSetting {
                trilinear: true,
                aniso: asked,
            };
            assert_eq!(
                TexFilterSetting::unpack(s.packed()).map(|p| p.aniso),
                Some(want),
                "aniso {asked}"
            );
        }
    }

    /// The governed sampler: the label is what the live refresh selects on, and the two policy
    /// fields are the only thing [`TexFilterSetting::restamp`] may move.
    #[test]
    fn a_governed_descriptor_wears_the_label_and_restamps_only_the_policy() {
        let off = TexFilterSetting {
            trilinear: true,
            aniso: 1,
        };
        let mut desc = off.descriptor(true, false);
        assert_eq!(desc.label.as_deref(), Some(POLICY_SAMPLER_LABEL));
        assert_eq!(desc.address_mode_u, ImageAddressMode::Repeat);
        assert_eq!(desc.address_mode_v, ImageAddressMode::ClampToEdge);
        assert_eq!(desc.anisotropy_clamp, 1);

        let on = TexFilterSetting {
            trilinear: true,
            aniso: 16,
        };
        on.restamp(&mut desc);
        assert_eq!(desc.anisotropy_clamp, 16);
        assert_eq!(desc.mipmap_filter, ImageFilterMode::Linear);
        // Everything else is the lane's, above all the wrap: a re-stamp that reset the address
        // mode would fold a cutout card's transparent border into its opaque middle.
        assert_eq!(desc.label.as_deref(), Some(POLICY_SAMPLER_LABEL));
        assert_eq!(desc.address_mode_u, ImageAddressMode::Repeat);
        assert_eq!(desc.address_mode_v, ImageAddressMode::ClampToEdge);
        // And a re-stamp is exactly what the constructor would have built.
        assert_eq!(desc, on.descriptor(true, false));
    }

    /// Publishing is live and idempotent — the two properties the refresh rests on. It moves
    /// process state, so it is one test rather than several, and it does not restore: no other
    /// test in this crate reads the published policy (the image lanes do, but no test asserts on
    /// what they produce).
    #[test]
    fn publishing_is_live_and_bumps_the_revision_only_on_a_real_move() {
        let a = TexFilterSetting {
            trilinear: true,
            aniso: 4,
        };
        publish_tex_filter(a);
        assert_eq!(tex_filter(), a, "a publish is readable at once");
        let after_first = tex_filter_revision();

        publish_tex_filter(a);
        assert_eq!(
            tex_filter_revision(),
            after_first,
            "re-publishing the same value must not ask for a refresh"
        );

        let b = TexFilterSetting {
            trilinear: false,
            aniso: 16,
        };
        publish_tex_filter(b);
        assert_eq!(
            tex_filter(),
            b,
            "a second publish wins — this is not a latch"
        );
        assert_ne!(
            tex_filter_revision(),
            after_first,
            "a move has to bump the revision, or nothing re-samples"
        );
    }

    /// The `applyGlobal` split, over the real lanes rather than over a claim about them: every
    /// image this crate builds, sorted by whether the live refresh will re-sample it.
    ///
    /// This is the test that catches the failure that would otherwise be silent — a lane that
    /// builds its sampler by hand and so wears no label, leaving the ground or every model holding
    /// a stale sampler with nothing to say so. It is also the statement of which textures the
    /// reference's own `0x449ae0` governs: terrain, WMO/M2, and the liquid sheets take the two
    /// globals; weather sprites, the minimap, glue, Lua widgets, the sky and decals do not.
    #[test]
    fn exactly_the_reference_s_apply_global_lanes_are_governed() {
        use crate::gpu_blp::{for_upload, UploadChain};
        use bevy::render::render_resource::TextureFormat;
        use formats::{BlpMipChain, BlpTexels};

        let chain = |w: u32, h: u32| BlpMipChain {
            width: w,
            height: h,
            texels: BlpTexels::Rgba8Unorm,
            mips: vec![vec![0u8; (w * h * 4) as usize]],
        };
        let upload = |w: u32, h: u32| -> UploadChain { for_upload(chain(w, h)) };
        let rgba = |w: u32, h: u32| vec![0u8; (w * h * 4) as usize];

        // Governed: the four lanes that pass `applyGlobal = 1`.
        let governed: Vec<(&str, Image)> = vec![
            (
                "blp loader world art",
                crate::blp::world_art_image(upload(8, 8), (true, false)),
            ),
            (
                "WorldAssets model texture",
                crate::repeat_texture_authored(upload(8, 8), (true, true)),
            ),
            (
                "terrain layer array",
                crate::terrain::layer_array_image(
                    4,
                    1,
                    crate::terrain::PackedLayers {
                        data: rgba(4, 4),
                        format: TextureFormat::Rgba8Unorm,
                        mip_count: 1,
                    },
                ),
            ),
            (
                "liquid frame array",
                crate::liquid_frame_array(vec![chain(4, 4)], false).0,
            ),
        ];
        for (what, image) in &governed {
            let desc = governed_sampler(image).unwrap_or_else(|| {
                panic!(
                    "{what}: builds its sampler outside `descriptor()`, so \
                                           the live refresh will never re-sample it"
                )
            });
            assert_eq!(desc.mag_filter, ImageFilterMode::Linear, "{what}");
        }

        // Its own mode: the `applyGlobal = 0` subsystems, which a filter change must not touch.
        let ungoverned: Vec<(&str, Image)> = vec![
            ("minimap tile", crate::blp::map_tile_image(4, 4, rgba(4, 4))),
            ("glue sprite", crate::blp::sprite_image(4, 4, rgba(4, 4))),
            ("effect sprite", crate::blp::effect_image(4, 4, rgba(4, 4))),
            (
                "weather point sprite",
                crate::blp::point_sprite_image(upload(4, 4)),
            ),
            ("Lua texture widget", crate::sprite_image(4, 4, rgba(4, 4))),
            ("unit portrait", crate::portrait_image(4, 4, rgba(4, 4))),
        ];
        for (what, image) in &ungoverned {
            assert!(
                governed_sampler(image).is_none(),
                "{what}: wears the policy label, so a filter change would re-sample a texture \
                 the reference leaves alone"
            );
        }
    }

    #[test]
    fn a_clamp_above_one_only_ever_rides_all_linear_filters() {
        for s in [
            TexFilterSetting {
                trilinear: false,
                aniso: 1,
            },
            TexFilterSetting {
                trilinear: true,
                aniso: 1,
            },
            TexFilterSetting {
                trilinear: true,
                aniso: 16,
            },
        ] {
            if s.anisotropy_clamp() > 1 {
                assert_eq!(s.mipmap_filter(), ImageFilterMode::Linear);
                assert_eq!(s.gpu_mipmap_filter(), FilterMode::Linear);
            }
        }
    }
}
