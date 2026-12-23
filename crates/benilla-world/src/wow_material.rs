//! The WoW loader's material description (step M3): an M2 or WMO batch's facts, translated into
//! a general [`MaterialData`] (`crates/view/visual/render-records/DESIGN.md`, "What each WoW fact
//! really means"). This is the one place WoW's material words (WMO, MOMT, MOBA, render flags)
//! become general terms; both draw paths take the result.

use formats::{FogPolicy, ModelBlend, WmoBatchClass};
use render_records::{
    Blend, EmissionBloom, EmissionMask, EmissionWhen, FogColor, MaterialData, UvSource,
    VertexColors, Wind,
};

/// One batch's WoW facts, as the M2 and WMO loaders read them.
#[derive(Clone, Copy, Debug)]
pub struct WowBatch<'a> {
    /// The base texture's asset path (`world/…/foo.blp`, sampler mode marked), if any.
    pub texture_path: Option<&'a str>,
    pub blend: ModelBlend,
    /// M2 blend modes 3 and 4 (glow cards); always on a [`ModelBlend::Blend`] batch.
    pub additive: bool,
    /// M2 render flag 0x01 / WMO UNLIT as the batch's drawer honours it.
    pub emissive: bool,
    pub two_sided: bool,
    pub fog_policy: FogPolicy,
    /// `texture_unit_lookup > 2`: a generated environment coordinate.
    pub env_map: bool,
    /// M2 render flag 0x10.
    pub no_depth_write: bool,
    /// M2 render flag 0x08.
    pub no_depth_test: bool,
    /// WMO group geometry (not an M2).
    pub wmo: bool,
    /// An interior WMO group, or an M2 prop only interior groups name.
    pub interior: bool,
    /// The WMO batch's MOBA section (INT / TRANS on an interior group).
    pub wmo_class: Option<WmoBatchClass>,
    /// MOMT SIDN, the night glow, gamma RGB bytes.
    pub sidn: Option<[u8; 3]>,
    /// MOMT WINDOW.
    pub window: bool,
    /// Authored batch index + 1 (0 = unordered).
    pub batch_order: u16,
    /// The UV animation's offset at its start.
    pub uv0: [f32; 2],
    /// The colour animation's tint at its start (white when none).
    pub tint0: [f32; 3],
    /// A WMO skybox batch.
    pub sky: bool,
    /// A classified tree or bush leaf batch.
    pub foliage_wind: bool,
}

impl Default for WowBatch<'_> {
    /// An opaque, lit, untextured M2 batch with no WoW extras.
    fn default() -> Self {
        Self {
            texture_path: None,
            blend: ModelBlend::Opaque,
            additive: false,
            emissive: false,
            two_sided: false,
            fog_policy: FogPolicy::Scene,
            env_map: false,
            no_depth_write: false,
            no_depth_test: false,
            wmo: false,
            interior: false,
            wmo_class: None,
            sidn: None,
            window: false,
            batch_order: 0,
            uv0: [0.0; 2],
            tint0: [1.0; 3],
            sky: false,
            foliage_wind: false,
        }
    }
}

impl<'a> WowBatch<'a> {
    /// An entity batch's facts ([`benilla_assets::ModelSubmesh`]); the caller sets what its lane
    /// changes (order, sky, wind). `uv` is the UV loop the material plays (its t = 0 offset seeds
    /// the record), `None` when the lane does not play it.
    pub fn of_model(
        sub: &benilla_assets::ModelSubmesh,
        texture_path: Option<&'a str>,
        uv: Option<&std::sync::Arc<formats::UvAnim>>,
    ) -> Self {
        Self {
            texture_path,
            blend: sub.blend,
            additive: sub.additive,
            emissive: sub.emissive,
            two_sided: sub.two_sided,
            fog_policy: sub.fog_policy,
            env_map: sub.env_map,
            no_depth_write: sub.no_depth_write,
            no_depth_test: sub.no_depth_test,
            wmo: sub.wmo_batch.is_some(),
            interior: sub.interior,
            wmo_class: sub.wmo_batch,
            sidn: sub.sidn,
            window: sub.window,
            batch_order: 0,
            uv0: uv.map_or([0.0; 2], |a| a.sample(0.0)),
            tint0: sub.rgb_anim.as_ref().map_or([1.0; 3], |a| a.sample(0.0)),
            sky: false,
            foliage_wind: false,
        }
    }
}

impl<'a> WowBatch<'a> {
    /// A decoded batch's facts ([`formats::RenderSubmesh`], the skybox lane's); the caller
    /// seeds the loops it plays and sets its order and lane.
    pub fn of_render(sub: &formats::RenderSubmesh, texture_path: Option<&'a str>) -> Self {
        Self {
            texture_path,
            blend: sub.blend,
            additive: sub.additive,
            emissive: sub.emissive,
            two_sided: sub.two_sided,
            fog_policy: sub.fog_policy,
            env_map: sub.env_map,
            no_depth_write: sub.no_depth_write,
            no_depth_test: sub.no_depth_test,
            wmo: sub.wmo_batch.is_some(),
            interior: sub.interior,
            wmo_class: sub.wmo_batch,
            sidn: sub.sidn,
            window: sub.window,
            ..Default::default()
        }
    }
}

/// A texture handle's asset path (`world/…/foo.blp`, its sampler mode marked when an axis
/// clamps), which the relief rule reads; `None` for a runtime image (a composited skin).
pub fn texture_path(texture: Option<&bevy::prelude::Handle<bevy::image::Image>>) -> Option<String> {
    texture
        .and_then(|t| t.path())
        .and_then(|p| p.path().to_str().map(str::to_owned))
}

/// `WOW_WMO_BIAS=0`: the authored coplanar layering bakes as zero (a debug switch).
pub(crate) fn wmo_bias_off() -> bool {
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OFF.get_or_init(|| matches!(std::env::var("WOW_WMO_BIAS").as_deref(), Ok("0")))
}

/// The batch in general terms.
pub fn describe(b: &WowBatch<'_>) -> MaterialData {
    let blend = match b.blend {
        _ if b.additive => Blend::Additive,
        ModelBlend::Opaque => Blend::Opaque,
        ModelBlend::AlphaTest => Blend::Cutout,
        ModelBlend::Blend => Blend::Blended,
        ModelBlend::Mod => Blend::Modulate,
        ModelBlend::Mod2x => Blend::Modulate2x,
    };
    // An M2 multiply batch is always unlit (the state setter's `{1,1,1,1,1,0,0}` table); a WMO's
    // UNLIT is already decided by its drawer in `emissive`.
    let unlit = b.emissive || (!b.wmo && matches!(blend, Blend::Modulate | Blend::Modulate2x));
    // MOBA: on an interior group the INT batches never glow, the TRANS ones by vertex alpha.
    let emission_mask = match (b.wmo && b.interior, b.wmo_class) {
        (true, Some(WmoBatchClass::Int)) => EmissionMask::None,
        (true, Some(WmoBatchClass::Trans)) => EmissionMask::VertexAlpha,
        _ => EmissionMask::Full,
    };
    MaterialData {
        // The feeder names it, once the renderer holds it.
        base_color_texture: render_records::TextureHandle::NONE,
        blend,
        two_sided: b.two_sided,
        depth_write: !b.no_depth_write,
        depth_test: !b.no_depth_test,
        unlit,
        // A WMO's MOCV is the artists' baked light: ignored (our no-baked rule).
        vertex_colors: if b.wmo {
            VertexColors::BakedLight
        } else {
            VertexColors::Tint
        },
        fog: match b.fog_policy {
            FogPolicy::Scene => FogColor::Scene,
            FogPolicy::Black => FogColor::Black,
            FogPolicy::White => FogColor::White,
            FogPolicy::Grey => FogColor::Grey,
            FogPolicy::Off => FogColor::Off,
        },
        uv_source: if b.env_map {
            UvSource::SphereReflection
        } else {
            UvSource::Mesh
        },
        uv_offset: b.uv0,
        color_tint: b.tint0,
        emission: b.sidn.map_or([0.0; 3], |c| c.map(|v| f32::from(v) / 255.0)),
        emission_when: EmissionWhen::AtNight,
        emission_mask,
        emission_bloom: if b.window {
            EmissionBloom::Window
        } else {
            EmissionBloom::Standard
        },
        second_layer: render_records::SecondLayer::None,
        relief: may_show_relief(b.texture_path, blend, b.env_map, b.emissive, b.sky),
        distance_fade: [0.0; 2],
        wind: if b.foliage_wind {
            Wind::Tree
        } else {
            Wind::None
        },
        sort_order: b.batch_order,
        // WMO only: M2 coplanar layers pass GreaterEqual at equal depth, and their order is the
        // transparent sort alone.
        coplanar_layer: if b.wmo && !wmo_bias_off() {
            b.batch_order
        } else {
            0
        },
        // The feeder works it out, once the texture has loaded.
        average_color: [1.0; 3],
        draw_at_infinity: b.sky,
        indoors: b.interior,
    }
}

/// GFX (parallax): whether a batch may march its relief when it has a normal map, by its
/// texture's asset path (its sampler mode marked when an axis clamps) and its draw state: opaque
/// and lit (no alpha key, whose edge must not move; no blend, additive, env-mapped or unlit batch;
/// no skybox), on a texture that repeats on both axes (a clamped picture would march off itself).
/// Never a creature, character, item or baked NPC texture: those are atlases, whose neighbouring
/// pictures bleed in under the march (they keep their normal maps).
pub(crate) fn may_show_relief(
    path: Option<&str>,
    blend: Blend,
    env_map: bool,
    emissive: bool,
    sky: bool,
) -> bool {
    let Some(path) = path else {
        return false;
    };
    let path = path.to_ascii_lowercase();
    let atlased = [
        "creature/",
        "character/",
        "item/",
        "textures/bakednpctextures/",
    ]
    .iter()
    .any(|dir| path.starts_with(dir));
    blend == Blend::Opaque
        && !env_map
        && !emissive
        && !sky
        && benilla_assets::sampler_mode_of(&path) == (true, true)
        && !atlased
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wmo_interior(class: WmoBatchClass) -> WowBatch<'static> {
        WowBatch {
            wmo: true,
            interior: true,
            wmo_class: Some(class),
            sidn: Some([10, 20, 255]),
            ..Default::default()
        }
    }

    #[test]
    fn a_wmo_surface_ignores_its_baked_vertex_light() {
        let m = describe(&WowBatch {
            wmo: true,
            ..Default::default()
        });
        assert_eq!(m.vertex_colors, VertexColors::BakedLight);
        assert_eq!(
            describe(&WowBatch::default()).vertex_colors,
            VertexColors::Tint
        );
    }

    #[test]
    fn the_window_glow_is_an_emission_at_night_masked_by_class() {
        let int = describe(&wmo_interior(WmoBatchClass::Int));
        let trans = describe(&wmo_interior(WmoBatchClass::Trans));
        assert_eq!(int.emission_mask, EmissionMask::None);
        assert_eq!(trans.emission_mask, EmissionMask::VertexAlpha);
        assert_eq!(trans.emission, [10.0 / 255.0, 20.0 / 255.0, 1.0]);
        assert_eq!(trans.emission_when, EmissionWhen::AtNight);
        // The classes only mask an interior group's glow.
        let ext = describe(&WowBatch {
            interior: false,
            ..wmo_interior(WmoBatchClass::Int)
        });
        assert_eq!(ext.emission_mask, EmissionMask::Full);
        // The bytes survive the round trip the static pass packs them back into.
        for v in 0..=255u8 {
            assert_eq!((f32::from(v) / 255.0 * 255.0).round() as u8, v);
        }
    }

    #[test]
    fn blends_and_the_multiply_unlit_rule() {
        let blend_of = |blend, additive| {
            describe(&WowBatch {
                blend,
                additive,
                ..Default::default()
            })
        };
        assert_eq!(blend_of(ModelBlend::Blend, true).blend, Blend::Additive);
        assert_eq!(blend_of(ModelBlend::Blend, false).blend, Blend::Blended);
        assert_eq!(blend_of(ModelBlend::AlphaTest, false).blend, Blend::Cutout);
        assert!(
            blend_of(ModelBlend::Mod2x, false).unlit,
            "an M2 multiply is unlit"
        );
        let wmo_mod = describe(&WowBatch {
            blend: ModelBlend::Mod,
            wmo: true,
            ..Default::default()
        });
        assert!(!wmo_mod.unlit, "a WMO multiply is lit unless UNLIT");
    }

    #[test]
    fn only_wmo_surfaces_layer_coplanar_batches() {
        let order = |wmo| {
            describe(&WowBatch {
                wmo,
                batch_order: 7,
                ..Default::default()
            })
        };
        assert_eq!(order(false).sort_order, 7);
        assert_eq!(order(false).coplanar_layer, 0);
        if !wmo_bias_off() {
            assert_eq!(order(true).coplanar_layer, 7);
        }
    }

    #[test]
    fn relief_only_on_solid_lit_repeating_non_atlas_surfaces() {
        let stone = Some("world/generic/stone.blp");
        assert!(may_show_relief(stone, Blend::Opaque, false, false, false));
        assert!(!may_show_relief(stone, Blend::Cutout, false, false, false));
        assert!(!may_show_relief(stone, Blend::Opaque, true, false, false));
        assert!(!may_show_relief(stone, Blend::Opaque, false, true, false));
        assert!(!may_show_relief(stone, Blend::Opaque, false, false, true));
        assert!(!may_show_relief(
            Some("creature/x/skin.blp"),
            Blend::Opaque,
            false,
            false,
            false
        ));
        assert!(!may_show_relief(None, Blend::Opaque, false, false, false));
    }
}
