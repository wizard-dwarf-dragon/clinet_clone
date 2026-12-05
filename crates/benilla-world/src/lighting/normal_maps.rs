//! GFX (normal maps): the global half of the normal-map lane, [`MonkeyFrame`] row 17. Which
//! texture has a map is per material (`WowModelExt::normal_k.x`, the static pass's record); how
//! strongly they bend the normal, and where they fade out, is this one live row, so the cvar
//! moves every receiver without rebuilding a cached material.

use bevy::prelude::*;

use super::MonkeyFrame;

/// The normal-map dial (`normalMaps`, 0..2): the strength every receiver applies to a bound map.
/// 0 = off, the flat-normal render exactly. The settings bridge writes it.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct NormalMapStrength(pub f32);

impl Default for NormalMapStrength {
    /// Off until the settings bridge says otherwise.
    fn default() -> Self {
        Self(0.0)
    }
}

/// The maps are fully applied within this distance from the camera (yd)...
pub const NORMAL_FADE_START: f32 = 40.0;
/// ...and gone past this one: far detail is sub-pixel and only adds shimmer.
pub const NORMAL_FADE_END: f32 = 120.0;

/// `$WOW_NORMAL_K`: a session override of the strength (to exaggerate the effect while checking
/// it); `$WOW_NORMAL_FLIP=1` flips the green channel, for maps authored green-up.
fn env_overrides() -> (Option<f32>, f32) {
    static ENV: std::sync::OnceLock<(Option<f32>, f32)> = std::sync::OnceLock::new();
    *ENV.get_or_init(|| {
        let k = std::env::var("WOW_NORMAL_K")
            .ok()
            .and_then(|v| v.parse::<f32>().ok());
        let flip = std::env::var("WOW_NORMAL_FLIP").is_ok_and(|v| v == "1");
        (k, if flip { 1.0 } else { 0.0 })
    })
}

/// Writes row 17 of [`MonkeyFrame`] (chained right before the packer).
pub(super) fn update_normal_maps(gain: Res<NormalMapStrength>, mut frame: ResMut<MonkeyFrame>) {
    let (k_env, flip) = env_overrides();
    let strength = k_env.unwrap_or(gain.0).clamp(0.0, 4.0);
    let fade = [NORMAL_FADE_START, NORMAL_FADE_END];
    if frame.normal_strength != strength || frame.normal_fade != fade || frame.normal_flip != flip
    {
        frame.normal_strength = strength;
        frame.normal_fade = fade;
        frame.normal_flip = flip;
    }
}
