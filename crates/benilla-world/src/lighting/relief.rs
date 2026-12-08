//! GFX (height blend): the surface-relief half of the normal-map lane, [`MonkeyFrame`] row 18.
//! `relief.x` is the terrain height-blend amount: how far the ground layers' heights (the alpha
//! of each layer's relief map in `DepthMaps`, carried in the terrain normal array's alpha) decide
//! which layer shows where two meet, so rock pokes through snow and mud fills the cracks first
//! instead of the two smearing into each other. `relief.y` is the hand-over's softness.
//! 0 = the stock splat blend exactly.
//!
//! GFX (parallax): `relief.z` is the parallax depth in yards (the deepest point of a relief map,
//! at full `parallax`, for a texture at the ground's scale; `parallax_hook.wgsl` scales it by each
//! texture's own size), `relief.w` the distance (yd) by which it has faded out. The depth rides in
//! the terrain normal array's blue channel and in the normal maps' alpha (static_gx). 0 =
//! everything sampled exactly as before the feature.

use bevy::prelude::*;

use super::MonkeyFrame;

/// The height-blend dial (`heightBlend`, 0..1). 0 = off. The settings bridge writes it.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Default)]
pub struct HeightBlend(pub f32);

/// How soft the hand-over between two layers is, in height units (0..1): the width of the band
/// where both show. `$WOW_HEIGHT_BLEND_SOFT` overrides it for tuning.
pub const HEIGHT_BLEND_SOFTNESS: f32 = 0.15;

fn softness() -> f32 {
    static SOFT: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *SOFT.get_or_init(|| {
        std::env::var("WOW_HEIGHT_BLEND_SOFT")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(HEIGHT_BLEND_SOFTNESS)
            .clamp(0.005, 1.0)
    })
}

/// The parallax dial (`parallax`, 0..2; 1 = [`PARALLAX_DEPTH`]). 0 = off. The settings bridge
/// writes it.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Default)]
pub struct Parallax(pub f32);

/// GFX (parallax self-shadow / depth occlusion): the two shading dials, each 0..1 (0 = off;
/// `parallaxShadows`, `parallaxOcclusion`). Row 19 of [`MonkeyFrame`]. They act only where
/// parallax marches, so they do nothing with `parallax 0`. The settings bridge writes them.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Default)]
pub struct ParallaxShade {
    /// How far the relief shades itself from the sun.
    pub shadow: f32,
    /// How far the relief's depth darkens it.
    pub occlusion: f32,
}

/// How deep (yd) the deepest point of a relief map sits below the surface at full `parallax`.
/// `$WOW_PARALLAX_DEPTH` overrides it for tuning. Chosen in game on the DeepBump maps: 0.6 tore
/// small props at their corners and waved the floors (Ironforge), 0.3 still smeared steep rock
/// (the Gates of Ironforge), 0.15 holds.
pub const PARALLAX_DEPTH: f32 = 0.15;

/// Parallax is gone by this distance (yd) from the camera, faded in from 40 % of it: beyond, the
/// offset is under a pixel and only costs time.
pub const PARALLAX_FADE_END: f32 = 50.0;

fn parallax_depth() -> f32 {
    static DEPTH: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *DEPTH.get_or_init(|| {
        std::env::var("WOW_PARALLAX_DEPTH")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v >= 0.0)
            .unwrap_or(PARALLAX_DEPTH)
            .min(1.0)
    })
}

/// Writes row 18 of [`MonkeyFrame`] (chained right before the packer).
pub(super) fn update_relief(
    blend: Res<HeightBlend>,
    parallax: Res<Parallax>,
    shade: Res<ParallaxShade>,
    mut frame: ResMut<MonkeyFrame>,
) {
    let shadow = shade.shadow.clamp(0.0, 1.0);
    let occlusion = shade.occlusion.clamp(0.0, 1.0);
    if frame.parallax_shadow != shadow || frame.parallax_occlusion != occlusion {
        frame.parallax_shadow = shadow;
        frame.parallax_occlusion = occlusion;
    }
    let amount = blend.0.clamp(0.0, 1.0);
    let soft = softness();
    let depth = parallax.0.clamp(0.0, 2.0) * parallax_depth();
    if frame.height_blend != amount
        || frame.height_blend_soft != soft
        || frame.parallax_depth != depth
        || frame.parallax_fade != PARALLAX_FADE_END
    {
        frame.height_blend = amount;
        frame.height_blend_soft = soft;
        frame.parallax_depth = depth;
        frame.parallax_fade = PARALLAX_FADE_END;
    }
}
