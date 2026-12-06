//! GFX (height blend): the surface-relief half of the normal-map lane, [`MonkeyFrame`] row 18.
//! `relief.x` is the terrain height-blend amount: how far the ground layers' heights (the alpha
//! of each layer's relief map in `DepthMaps`, carried in the terrain normal array's alpha) decide
//! which layer shows where two meet, so rock pokes through snow and mud fills the cracks first
//! instead of the two smearing into each other. `relief.y` is the hand-over's softness;
//! `relief.z` and `relief.w` are reserved for parallax.
//! 0 = the stock splat blend exactly.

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

/// Writes row 18 of [`MonkeyFrame`] (chained right before the packer).
pub(super) fn update_relief(blend: Res<HeightBlend>, mut frame: ResMut<MonkeyFrame>) {
    let amount = blend.0.clamp(0.0, 1.0);
    let soft = softness();
    if frame.height_blend != amount || frame.height_blend_soft != soft {
        frame.height_blend = amount;
        frame.height_blend_soft = soft;
    }
}
