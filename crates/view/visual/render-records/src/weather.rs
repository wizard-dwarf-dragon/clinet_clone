//! The frame's weather, as the game describes it (docs/architecture/l3-sun-shadows.md, section 10,
//! "The wind"). It holds the wind; rain and wetness join with the steps that need them.

/// What the weather does this frame.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameWeather {
    /// The wind.
    pub wind: WindState,
}

/// The wind of one frame: one wind over the whole world.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WindState {
    /// Where it blows to now, level: the world's x and z (unit length).
    pub direction: [f32; 2],
    /// Its usual direction, as an angle from the world's x toward z (radians). `direction` veers
    /// about it; waves run along it, so a veer never turns them about the world's origin.
    pub prevailing: f32,
    /// How hard it gusts, 0 in a lull to 1 at a peak.
    pub gust: f32,
    /// How far the air has moved (yards), wrapped at [`WindState::WRAP`].
    pub travelled: f32,
    /// How far grass swings, as a scale on its natural swing; 0 = it stands still.
    pub grass_sway: f32,
    /// How far leaves swing, as a scale on their natural swing; 0 = they hang still.
    pub leaf_sway: f32,
}

impl WindState {
    /// Where `travelled` starts again (yards). Whatever moves with the wind repeats a whole number
    /// of times in it, so the start is not seen.
    pub const WRAP: f32 = 4096.0;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_have_fixed_c_layouts() {
        assert_eq!(std::mem::size_of::<WindState>(), 28);
        assert_eq!(std::mem::size_of::<FrameWeather>(), 28);
    }
}
