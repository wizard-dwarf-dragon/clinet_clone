//! MODERN (lighting, docs/MODERNIZE_PROPOSAL.md Phase 1): the light levels of the linear lighting
//! recipe (`light_hook.wgsl`), [`MonkeyFrame`] row 20. The zone's Light.dbc colours stay the
//! source; these gains scale the sun and the sky after they are decoded to linear light, for
//! tuning while Phase 1 is built.

use bevy::prelude::*;

use super::MonkeyFrame;

/// The sun, sky and local-light gains (`modernSun`, `modernSky`, `modernPoint`, 0..2; 1 = as
/// tuned). The settings bridge
/// writes them.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct ModernLight {
    /// Scales the sun's linear colour.
    pub sun: f32,
    /// Scales the sky and ground-bounce light.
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

/// Writes row 20 of [`MonkeyFrame`] (chained right before the packer).
pub(super) fn update_modern(light: Res<ModernLight>, mut frame: ResMut<MonkeyFrame>) {
    let sun = light.sun.clamp(0.0, 2.0);
    let sky = light.sky.clamp(0.0, 2.0);
    let point = light.point.clamp(0.0, 2.0);
    if frame.modern_sun != sun || frame.modern_sky != sky || frame.modern_point != point {
        frame.modern_sun = sun;
        frame.modern_sky = sky;
        frame.modern_point = point;
    }
}
