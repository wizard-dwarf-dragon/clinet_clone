//! MONKEY (dynamic interiors): the app-side half of the fixture-lit WMO interior lane — a
//! plug-and-play bridge from the `interiorLight` / `interiorAmbient` / `interiorFill` cvars
//! ([`VideoConfig`]) to benilla-world's [`DynamicInteriors`] resource,
//! which `global_light` packs for `static_gx.wgsl`'s `interior_room_light` (WMO interior surfaces
//! AND interior props light from the room's live fixtures instead of the MOCV bake / the baked prop
//! probe). Independent of the shadow lanes: removing this plugin leaves the resource at its
//! shipped defaults; `interiorLight 0` restores the faithful baked interior path.
//!
//! The knobs are LIVE — `/script SetCVar("interiorFill", 0.1)` in chat retunes the room without
//! a rebuild, which is how the defaults were found.
//!
//! MONKEY (fire GO lights): the same bridge also carries `fireLightGain` →
//! [`benilla_world::lighting::FireLightGain`]. Same shape, same guard, same liveness requirement —
//! and `fireLightGain 0` is the kill switch for the synthesised-fire lane the way `interiorLight 0`
//! is for this one.
//!
//! MONKEY (spellLightGain): and `spellLightGain` → [`benilla_world::lighting::SpellLightGain`],
//! the third of the same shape.
//!
//! Water quality, lava glow and the detail of the sun's shadows use the same guarded bridge.
use benilla_world::lighting::{
    AmbientOcclusion, DynamicInteriors, EmissiveTier, FireLightGain, LavaLightGain, PictureLook,
    SpellLightGain, SunShadows,
};
use bevy::prelude::*;
use render_records::{Exposure, ToneCurve};

use crate::video::VideoConfig;

pub(crate) struct DynamicInteriorPlugin;

impl Plugin for DynamicInteriorPlugin {
    fn build(&self, app: &mut App) {
        // The dials feed this frame's light: published before the light resolve reads them.
        app.add_systems(
            Update,
            bridge.before(benilla_world::lighting::LightingResolveSet),
        );
    }
}

/// Publish the cvars to benilla-world when they change. Guarded so the resource's change ticks
/// stay quiet on idle frames.
///
/// MONKEY (fire GO lights): `fireLightGain` rides along here rather than in a module of its own —
/// it is the same shape (a live video cvar → a benilla-world resource the light packer reads) and
/// the same one-line guard, and a second plugin to carry one `f32` is not worth its wiring.
fn bridge(
    video: Res<VideoConfig>,
    mut out: ResMut<DynamicInteriors>,
    mut fire: ResMut<FireLightGain>,
    // MONKEY (spellLightGain): the spell lane's own gain rides the same bridge as the fire gain,
    // for the same reasons — same shape (a live video cvar → a benilla-world resource the packer
    // reads), same one-line guard, and a third plugin to carry a second `f32` is not worth its
    // wiring. Kept a SEPARATE resource rather than a field on `DynamicInteriors` because it is not
    // an interior knob at all: a fireball down a street takes it exactly as one down a corridor
    // does, and `FireLightGain` beside it already stands as the precedent for that.
    mut spell: ResMut<SpellLightGain>,
    // What the sun's and moon's shadows may cost, for the light the game sends.
    mut sun_shadows: ResMut<SunShadows>,
    mut ambient_occlusion: ResMut<AmbientOcclusion>,
    // How the picture's light ends up on the screen.
    mut look: ResMut<PictureLook>,
    // How much the water spends, live: the water plugin reads it every frame and rebuilds
    // nothing until it moves.
    mut water: ResMut<benilla_world::liquid::WaterQuality>,
    mut lava: ResMut<LavaLightGain>,
    // MONKEY (post): bloom also arms the HDR source hooks through the shared light blob.
    mut emissive: ResMut<EmissiveTier>,
    // GFX (normal maps): the normal-map strength (Option: absent in headless tests).
    normal_maps: Option<ResMut<benilla_world::lighting::NormalMapStrength>>,
    // GFX (height blend): the terrain height-blend dial (Option: absent in headless tests).
    height_blend: Option<ResMut<benilla_world::lighting::HeightBlend>>,
    // GFX (parallax): the terrain parallax dial (Option: absent in headless tests).
    parallax: Option<ResMut<benilla_world::lighting::Parallax>>,
    // GFX (parallax self-shadow / depth occlusion): their dials (Option: absent in headless tests).
    parallax_shade: Option<ResMut<benilla_world::lighting::ParallaxShade>>,
    // MODERN (lighting): the sun and sky gains (Option: absent in headless tests).
    modern: Option<ResMut<benilla_world::lighting::ModernLight>>,
) {
    if let Some(mut normal_maps) = normal_maps {
        if normal_maps.0 != video.normal_maps {
            normal_maps.0 = video.normal_maps;
        }
    }
    if let Some(mut height_blend) = height_blend {
        if height_blend.0 != video.height_blend {
            height_blend.0 = video.height_blend;
        }
    }
    if let Some(mut parallax) = parallax {
        if parallax.0 != video.parallax {
            parallax.0 = video.parallax;
        }
    }
    if let Some(mut shade) = parallax_shade {
        let want = benilla_world::lighting::ParallaxShade {
            shadow: video.parallax_shadows,
            occlusion: video.parallax_occlusion,
        };
        if *shade != want {
            *shade = want;
        }
    }
    if let Some(mut modern) = modern {
        let want = benilla_world::lighting::ModernLight {
            sun: video.modern_sun,
            sky: video.modern_sky,
            point: video.modern_point,
        };
        if *modern != want {
            *modern = want;
        }
    }
    let tier = benilla_world::liquid::WaterQuality::from_cvar(f32::from(video.water_quality));
    if *water != tier {
        *water = tier;
    }
    if lava.0 != video.lava_light_gain {
        lava.0 = video.lava_light_gain;
    }
    if emissive.0 != video.bloom {
        emissive.0 = video.bloom;
    }
    if fire.0 != video.fire_light_gain {
        fire.0 = video.fire_light_gain;
    }
    if spell.0 != video.spell_light_gain {
        spell.0 = video.spell_light_gain;
    }
    sun_shadows.set_if_neq(SunShadows(video.sun_shadows));
    ambient_occlusion.set_if_neq(AmbientOcclusion(u32::from(video.ambient_occlusion)));
    look.set_if_neq(picture_look(&video));
    let want = DynamicInteriors {
        // MONKEY (interior attenuation): the authored-window scale — the light packer folds it
        // into every authored light's packed reach, so `SetCVar("interiorAttenScale", 2)` widens
        // every pool on the very next frame.
        atten_scale: video.interior_atten_scale,
        // MONKEY (flame flicker): consumed entirely on the CPU in `build_light_data`, so
        // `SetCVar("fireFlicker", 0)` freezes every flame on the very next frame.
        flicker: video.fire_flicker,
    };
    if *out != want {
        *out = want;
    }
}

/// The most each `autoExposure` tier brightens a dark picture, off first: "a dark room you can see in"
/// and "a dark room you can read in".
const BRIGHTENS_AT_MOST: [f32; 3] = [1.0, 2.0, 4.0];

fn picture_look(video: &VideoConfig) -> PictureLook {
    PictureLook {
        exposure: Exposure {
            most: BRIGHTENS_AT_MOST[usize::from(video.auto_exposure.min(2))],
            strength: video.auto_exposure_strength.clamp(0.0, 1.0),
        },
        tone_curve: if video.tone_curve == 1 {
            ToneCurve::Agx
        } else {
            ToneCurve::Aces
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tier that could reach what the meter asks for in a dark inn (about 24 times) would show the
    /// room as daylight.
    #[test]
    fn exposure_settings_brighten_a_dark_room_and_never_turn_it_into_day() {
        assert_eq!(BRIGHTENS_AT_MOST[0], 1.0, "off does not brighten");
        assert!(BRIGHTENS_AT_MOST[1..]
            .iter()
            .all(|m| (1.5..8.0).contains(m)));
        for (tier, curve, want) in [
            (0, 0, ToneCurve::Aces),
            (2, 1, ToneCurve::Agx),
            (9, 7, ToneCurve::Aces),
        ] {
            let look = picture_look(&VideoConfig {
                auto_exposure: tier,
                tone_curve: curve,
                ..VideoConfig::default()
            });
            assert_eq!(
                look.exposure.most,
                BRIGHTENS_AT_MOST[usize::from(tier.min(2))]
            );
            assert_eq!(look.tone_curve, want);
        }
    }

    #[test]
    fn water_and_lava_bridge_publishes_changes_without_dirtying_idle_frames() {
        let mut app = App::new();
        app.init_resource::<VideoConfig>()
            .init_resource::<DynamicInteriors>()
            .init_resource::<FireLightGain>()
            .init_resource::<SpellLightGain>()
            .init_resource::<LavaLightGain>()
            .init_resource::<EmissiveTier>()
            .init_resource::<SunShadows>()
            .init_resource::<AmbientOcclusion>()
            .init_resource::<PictureLook>()
            // The water knob the bridge drives; the liquid plugin owns it in a real app.
            .init_resource::<benilla_world::liquid::WaterQuality>()
            .add_plugins(DynamicInteriorPlugin);
        use benilla_world::liquid::WaterQuality;
        // Before the first bridge run the tier is the liquid plugin's own default, not the
        // video row's: the two meet on the update below.
        assert_eq!(
            *app.world().resource::<WaterQuality>(),
            WaterQuality::default()
        );
        assert_eq!(
            app.world().resource::<LavaLightGain>().0,
            VideoConfig::default().lava_light_gain
        );
        app.update();
        for (water, lava) in [(0u8, 0.0), (2, 3.25), (1, 1.0)] {
            {
                let mut video = app.world_mut().resource_mut::<VideoConfig>();
                video.water_quality = water;
                video.lava_light_gain = lava;
                video.sun_shadows = u32::from(water);
                video.ambient_occlusion = water;
            }
            app.world_mut().run_schedule(Update);
            assert_eq!(
                *app.world().resource::<WaterQuality>(),
                WaterQuality::from_cvar(f32::from(water))
            );
            assert_eq!(app.world().resource::<LavaLightGain>().0, lava);
            assert_eq!(
                *app.world().resource::<SunShadows>(),
                SunShadows(u32::from(water))
            );
            assert_eq!(
                *app.world().resource::<AmbientOcclusion>(),
                AmbientOcclusion(u32::from(water))
            );
            app.world_mut().clear_trackers();
            app.world_mut().run_schedule(Update);
            assert!(!app.world().resource_ref::<WaterQuality>().is_changed());
            assert!(!app.world().resource_ref::<LavaLightGain>().is_changed());
            assert!(!app.world().resource_ref::<SunShadows>().is_changed());
            assert!(!app.world().resource_ref::<AmbientOcclusion>().is_changed());
            assert!(!app.world().resource_ref::<PictureLook>().is_changed());
        }
    }
}
