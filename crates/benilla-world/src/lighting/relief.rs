//! GFX (height blend): the surface-relief half of the normal-map lane, [`MonkeyFrame`] row 18.
//! `relief.x` is the terrain height-blend amount: how far the ground layers' heights (the alpha
//! of each layer's relief map in `DepthMaps`, carried in the terrain normal array's alpha) decide
//! which layer shows where two meet, so rock pokes through snow and mud fills the cracks first
//! instead of the two smearing into each other. `relief.y` is the hand-over's softness.
//! 0 = the stock splat blend exactly.
//!
//! GFX (parallax): `relief.z` is the parallax depth in yards (the deepest point of a relief map,
//! at full `parallax`, for a texture at the ground's scale; `parallax_hook.wgsl` scales it by each
//! texture's own size) of buildings and props, `relief_b.z` (row 19) the ground's own, deeper
//! one, `relief.w` the distance (yd) by which it has faded out. The depth rides in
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

/// GFX (parallax self-shadow / depth occlusion / interior relief): the surface shading dials
/// (0 = off; `parallaxShadows`, `parallaxOcclusion`, `interiorRelief`), row 19 of [`MonkeyFrame`].
/// The first two act only where parallax marches, so they do nothing with `parallax 0`; the
/// interior relief needs only the normal maps. The settings bridge writes them.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Default)]
pub struct ParallaxShade {
    /// How far the relief shades itself from the sun, 0..1.
    pub shadow: f32,
    /// How far the relief's depth darkens it, 0..1.
    pub occlusion: f32,
    /// GFX (interior relief): how far the normal maps tilt a room's fill light toward its
    /// fixture, 0..2 (the fill is directionless glow, the most of an interior's light, and
    /// without this the maps barely show indoors).
    pub interior: f32,
}

/// How deep (yd) the deepest point of a relief map sits below the surface at full `parallax`.
/// `$WOW_PARALLAX_DEPTH` overrides it for tuning. Chosen in game on the DeepBump maps: 0.6 tore
/// small props at their corners and waved the floors (Ironforge), 0.3 still smeared steep rock
/// (the Gates of Ironforge), 0.15 holds.
pub const PARALLAX_DEPTH: f32 = 0.15;

/// The ground's (terrain's) depth at full `parallax`, yd. `$WOW_PARALLAX_GROUND_DEPTH` overrides
/// it for tuning. Deeper than [`PARALLAX_DEPTH`]: what limits that (props tearing at their
/// corners, steep building rock smearing) is not on open ground, and the ground looked flat at
/// 0.15 (chosen in game on the DeepBump maps, Goldshire, 2026-12-08).
pub const PARALLAX_DEPTH_GROUND: f32 = 0.3;

/// Parallax is gone by this distance (yd) from the camera, faded in from 40 % of it: beyond, the
/// offset is under a pixel and only costs time.
pub const PARALLAX_FADE_END: f32 = 50.0;

fn parallax_depth() -> f32 {
    static DEPTH: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *DEPTH.get_or_init(|| depth_or("WOW_PARALLAX_DEPTH", PARALLAX_DEPTH))
}

fn parallax_depth_ground() -> f32 {
    static DEPTH: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *DEPTH.get_or_init(|| depth_or("WOW_PARALLAX_GROUND_DEPTH", PARALLAX_DEPTH_GROUND))
}

/// A depth (yd, at most 1) from the environment variable `var`, else `default`.
fn depth_or(var: &str, default: f32) -> f32 {
    std::env::var(var)
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
        .filter(|v| v.is_finite() && *v >= 0.0)
        .unwrap_or(default)
        .min(1.0)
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
    let interior = shade.interior.clamp(0.0, 2.0);
    if frame.parallax_shadow != shadow
        || frame.parallax_occlusion != occlusion
        || frame.interior_relief != interior
    {
        frame.parallax_shadow = shadow;
        frame.parallax_occlusion = occlusion;
        frame.interior_relief = interior;
    }
    let amount = blend.0.clamp(0.0, 1.0);
    let soft = softness();
    let dial = parallax.0.clamp(0.0, 2.0);
    let depth = dial * parallax_depth();
    let ground = dial * parallax_depth_ground();
    if frame.parallax_depth_ground != ground {
        frame.parallax_depth_ground = ground;
    }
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
