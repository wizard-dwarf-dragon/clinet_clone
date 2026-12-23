//! How strong the sun and moon, the sky and the lamps are, against the levels their own colours give: the
//! `modernSun`, `modernSky` and `modernPoint` dials. The renderer feeder puts them on the lights it
//! describes ([`super::global_light`]), so whatever uses a light uses it as strong.

use bevy::prelude::*;

/// 0..2 each; 1 = as tuned. The settings bridge writes them.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct ModernLight {
    /// Scales the sun's and the moon's light.
    pub sun: f32,
    /// Scales the sky's light.
    pub sky: f32,
    /// Scales the local lights (torches, fires, room fixtures).
    pub point: f32,
}

impl Default for ModernLight {
    fn default() -> Self {
        Self {
            sun: 1.0,
            sky: 1.0,
            point: 1.0,
        }
    }
}
