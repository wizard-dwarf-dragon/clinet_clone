//! The Model's `Eyes`: the colour of light the viewer's eyes are used to
//! (docs/architecture/eyes-colour.md).
//!
//! In lamplight eyes get used to its orange, and a pale wall still looks pale. This works out the
//! light that reaches the viewer: the lamps and fires by their colour, the sun, the moon and the sky
//! as white, so daylight never counts as a colour. It only says what is true; how much of the colour
//! is taken out of the picture is the renderer's to decide.

use bevy::prelude::*;

use super::{
    srgb_to_linear, FireLightGain, Sky, SpellFxLight, SyntheticFireLight, WorldPointLight,
};

/// How long eyes take to get most of the way (63 %) to a new colour, seconds.
const GET_USED_SECS: f32 = 2.5;

/// The law's numbers for a lamp's light and for the sky's share in a room (`light_hook.wgsl`:
/// `POINT_GAIN`, `POINT_CORE_YD`, `INDOOR_SKY_VIS`), so lamp and sky weigh here as they do on a wall.
const LAMP_GAIN: f32 = 2.5;
const LAMP_CORE_YD: f32 = 0.5;
const ROOM_SKY: f32 = 0.15;

/// The colour of light the viewer's eyes are used to.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct Eyes {
    /// Linear, as bright as white; `[1, 1, 1]` is white: no colour.
    pub used_to: [f32; 3],
    /// Whether they have looked at the world yet: the first look starts at its colour.
    open: bool,
}

impl Default for Eyes {
    fn default() -> Self {
        Self {
            used_to: [1.0; 3],
            open: false,
        }
    }
}

fn brightness([r, g, b]: [f32; 3]) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// The light of one lamp, `intensity` strong and `d2` square yards away, cut at `reach`.
fn lamp_light(colour: [f32; 3], intensity: f32, d2: f32, reach: f32) -> [f32; 3] {
    let peak = colour.into_iter().fold(0.0, f32::max);
    if peak <= 0.0 {
        return [0.0; 3];
    }
    let q = d2 / (reach * reach).max(1e-4);
    let window = (1.0 - q * q).clamp(0.0, 1.0);
    let arrives = LAMP_GAIN * window * window / (d2 + LAMP_CORE_YD * LAMP_CORE_YD);
    srgb_to_linear(colour.map(|c| c / peak)).map(|c| c * peak * intensity * arrives)
}

/// The colour of `lamps`' light beside `white` light of that brightness, as bright as white.
fn colour_of(lamps: [f32; 3], white: f32) -> [f32; 3] {
    let all = lamps.map(|c| c + white.max(0.0));
    let bright = brightness(all);
    if bright <= 1e-6 {
        return [1.0; 3];
    }
    all.map(|c| c / bright)
}

impl Eyes {
    /// Lets the eyes look at light of colour `seen` for `secs`.
    fn look(&mut self, seen: [f32; 3], secs: f32) {
        let share = if self.open {
            1.0 - (-secs.max(0.0) / GET_USED_SECS).exp()
        } else {
            1.0
        };
        self.open = true;
        for (now, seen) in self.used_to.iter_mut().zip(seen) {
            *now += (seen - *now) * share;
        }
    }
}

/// Looks at the light that reaches the world camera. A spell's flash is over before eyes get used to
/// it, and a flame's flicker evens out, so neither counts. Without a world the eyes see white.
#[allow(clippy::type_complexity)]
pub(super) fn update_eyes(
    camera: Query<&GlobalTransform, With<crate::view::WorldCamera>>,
    lamps: Query<
        (
            &WorldPointLight,
            &GlobalTransform,
            Has<SyntheticFireLight>,
            Option<&super::LightReach>,
        ),
        Without<SpellFxLight>,
    >,
    sky: Res<Sky>,
    room: Res<crate::wmo_portal::CameraInteriorClaim>,
    fire_gain: Res<FireLightGain>,
    dials: Res<super::DynamicInteriors>,
    time: Res<Time>,
    mut eyes: ResMut<Eyes>,
) {
    let Ok(at) = camera.single().map(GlobalTransform::translation) else {
        eyes.set_if_neq(Eyes::default());
        return;
    };
    let give = sky.eyes_give();
    let mut lamplight = [0.0f32; 3];
    for (lamp, place, made, reach) in &lamps {
        let reach = super::global_light::live_reach(lamp, reach, dials.atten_scale);
        let d2 = place.translation().distance_squared(at);
        if d2 >= reach * reach {
            continue;
        }
        let gain = if made { fire_gain.0.max(0.0) } else { 1.0 };
        let intensity = lamp.intensity / (4.0 * std::f32::consts::PI) * gain * give;
        for (sum, c) in lamplight
            .iter_mut()
            .zip(lamp_light(lamp.color, intensity, d2, reach))
        {
            *sum += c;
        }
    }
    // Neither the sun nor the moon counts in a room, and little of the sky. The room may be last
    // frame's: eyes are far slower than that.
    let white = if room.0.is_some() {
        ROOM_SKY * brightness(sky.sky_light)
    } else {
        brightness(sky.sky_light) + brightness(sky.sun.colour) + brightness(sky.moon.colour)
    };
    eyes.look(colour_of(lamplight, white), time.delta_secs());
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANDLE: [f32; 3] = [1.0, 0.466, 0.156];

    #[test]
    fn eyes_in_daylight_see_white_and_by_a_candle_its_colour() {
        let candle = lamp_light(CANDLE, 1.8, 4.0, 48.0);
        assert_eq!(colour_of([0.0; 3], 0.0), [1.0; 3], "in the dark");
        assert_eq!(colour_of([0.0; 3], 0.8), [1.0; 3], "no lamp near");
        let [r, _, b] = colour_of(candle, 0.0);
        assert!(r / b > 20.0, "alone it is all there is: {r} {b}");
        let night = colour_of(candle, 0.05);
        let day = colour_of(candle, 5.0);
        assert!(night[0] / night[1] > 2.0, "{night:?}");
        assert!(day[0] / day[1] < 1.2, "{day:?}");
        for colour in [night, day] {
            assert!((brightness(colour) - 1.0).abs() < 1e-5);
        }
    }

    /// The first look starts at its colour, a later one follows, the same whatever the frame rate.
    #[test]
    fn eyes_get_used_to_a_colour_over_seconds() {
        let mut eyes = Eyes::default();
        eyes.look([1.0; 3], 0.0);
        let warm = [2.0, 0.8, 0.1];
        let (mut fast, mut slow) = (eyes, eyes);
        (0..120).for_each(|_| fast.look(warm, 1.0 / 120.0));
        (0..30).for_each(|_| slow.look(warm, 1.0 / 30.0));
        assert!((fast.used_to[0] - slow.used_to[0]).abs() < 1e-3);
        assert!(fast.used_to[0] > 1.2 && fast.used_to[0] < 1.6);
        (0..600).for_each(|_| slow.look(warm, 1.0 / 30.0));
        assert!((slow.used_to[2] - warm[2]).abs() < 1e-2);
        let mut opened = Eyes::default();
        opened.look(warm, 0.0);
        for (now, warm) in opened.used_to.into_iter().zip(warm) {
            assert!((now - warm).abs() < 1e-6);
        }
    }

    #[test]
    fn a_lamp_weighs_here_as_the_law_weighs_it_on_a_wall() {
        let law = include_str!("../../../benilla-assets/src/shaders/light_hook.wgsl");
        for (name, ours) in [
            ("POINT_GAIN", LAMP_GAIN),
            ("POINT_CORE_YD", LAMP_CORE_YD),
            ("INDOOR_SKY_VIS", ROOM_SKY),
        ] {
            let line = format!("const {name}: f32 = ");
            let value = law.split(&line).nth(1).and_then(|t| t.split(';').next());
            assert_eq!(value.and_then(|v| v.parse().ok()), Some(ours), "{name}");
        }
    }
}
