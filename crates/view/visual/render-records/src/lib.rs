//! The renderer interface's records (docs/architecture/renderer-interface.md).
//!
//! What the game hands a renderer, as plain data: no Bevy, no wgpu, no handles into either. Every
//! record is `#[repr(C)]` with fixed-size fields, so a renderer written in C or C++ can read the
//! same bytes. The design and its diagram are in `DESIGN.md` next to this crate.
//!
//! Step M1 holds the frame's light: [`FrameLight`] (sun, sky, fog, shadow weights) and the
//! [`LightTable`] of point lights. Step M4a gives it the sun and the moon as [`SkySource`]s.
//! Step M3 adds a surface's material in general terms,
//! [`MaterialData`]. Later steps add the rest of the frame description.

mod material;
pub use material::{
    Blend, EmissionBloom, EmissionMask, EmissionWhen, FogColor, MaterialData, SecondLayer,
    UvSource, VertexColors, Wind,
};

/// One fog: a colour that fades in from `start` to `end` (yards from the eye).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Fog {
    /// Gamma-encoded colour (Light.dbc), until the physical atmosphere replaces it (step W1).
    pub color: [f32; 3],
    /// Where the fog starts; negative is allowed (a storm's near veil).
    pub start: f32,
    /// Where the fog is complete.
    pub end: f32,
}

/// What a [`SkySource`] is: light (or rain) from a direction at infinity, or from a point.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SourceKind {
    /// Parallel rays from `direction` (the sun and the moon in this client).
    #[default]
    Direction,
    /// Rays fanning out from a point (kept possible for our own games; nothing sends it yet).
    Point,
}

/// Anything that arrives from the sky: the sun, the moon (and later rain and snow).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SkySource {
    /// Unit vector from the world toward the source (world space).
    pub direction: [f32; 3],
    /// A direction at infinity, or a point.
    pub kind: SourceKind,
    /// How wide the source looks, in degrees (the sun about 0.5°): the softness of its shadows.
    pub angular_size: f32,
    /// The light it sends. Honest about M4a: the zone's Light.dbc direct colour, gamma-encoded,
    /// already faded by the Model's twilight ramp and the night dim; M4b makes it linear and
    /// physical.
    pub colour: [f32; 3],
    /// A scale on `colour` (1 in M4a; M4b's physical strength).
    pub strength: f32,
}

/// The light of one frame, shared by every surface.
///
/// Honest about today: the colours are the Light.dbc values in gamma encoding, already scaled by
/// the night dim. Step M4b replaces them with physical sun and moon light in linear units.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameLight {
    /// The sky's light (gamma, Light.dbc, until M4b).
    pub ambient: [f32; 3],
    /// The sun (step M4a: one sun that rises and sets).
    pub sun: SkySource,
    /// The moon, half a turn behind the sun.
    pub moon: SkySource,
    /// The direct light's specular colour (gamma, Light.dbc, until M4b).
    pub sun_specular: [f32; 3],
    /// The scene fog.
    pub fog: Fog,
    /// The fog of the room the camera stands in (LEFTOVERS row 21: goes with step W1).
    pub room_fog: Fog,
    /// Whether either fog is drawn.
    pub fog_enabled: bool,
    /// The view distance (yards).
    pub far_clip: f32,
    /// How far into the night the sky is, 0 = day, 1 = night.
    pub night: f32,
    /// The one directional shadow's weight, signed: `+w` the sun casts, `-w` the moon casts,
    /// `0` neither. The two never cast together.
    pub directional_shadow: f32,
    /// How far the directional shadow reaches (yards).
    pub shadow_distance: f32,
    /// The glow tier, 0 (off) to 2.
    pub glow_tier: u32,
}

/// A point light's `shadow_slot` when it casts no shadow.
pub const NO_SHADOW: u32 = u32::MAX;

/// One point light: a lamp, a torch, a fire, a spell's flash.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PointLight {
    /// World position.
    pub position: [f32; 3],
    /// Where the light is cut to zero (yards).
    pub reach: f32,
    /// Colour times intensity, every live gain, flicker and fade already applied.
    pub color: [f32; 3],
    /// Which shadow cube this light casts into, or [`NO_SHADOW`].
    pub shadow_slot: u32,
}

impl PointLight {
    /// The shadow slot, if this light casts one.
    pub fn shadow(&self) -> Option<u32> {
        (self.shadow_slot != NO_SHADOW).then_some(self.shadow_slot)
    }
}

/// Every point light of the frame, nearest the camera first. Read by the renderer and by the
/// effects that need the same lights (the fog lamps), so the two can never disagree.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LightTable {
    lights: Vec<PointLight>,
}

impl LightTable {
    /// A table holding `lights` in the given order.
    pub fn new(lights: Vec<PointLight>) -> Self {
        Self { lights }
    }

    /// The lights, in table order. At the C boundary this is a pointer and a length.
    pub fn as_slice(&self) -> &[PointLight] {
        &self.lights
    }

    /// How many lights the table holds.
    pub fn len(&self) -> usize {
        self.lights.len()
    }

    /// Whether the table is empty.
    pub fn is_empty(&self) -> bool {
        self.lights.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The records' sizes are part of the interface: a C++ renderer reads the same bytes.
    #[test]
    fn records_have_fixed_c_layouts() {
        assert_eq!(std::mem::size_of::<Fog>(), 20);
        assert_eq!(std::mem::size_of::<PointLight>(), 32);
        assert_eq!(std::mem::align_of::<FrameLight>(), 4);
    }

    #[test]
    fn a_light_without_a_cube_has_no_shadow() {
        let lit = PointLight {
            shadow_slot: 3,
            ..Default::default()
        };
        let unlit = PointLight {
            shadow_slot: NO_SHADOW,
            ..Default::default()
        };
        assert_eq!(lit.shadow(), Some(3));
        assert_eq!(unlit.shadow(), None);
    }
}
