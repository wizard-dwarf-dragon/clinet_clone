//! The Model's `Sky`: one sun and one moon from the server's game time (step M4a; design in
//! `crates/view/visual/render-records/DESIGN.md`, "Step M4", and
//! `docs/architecture/sun-and-visibility.md`).
//!
//! Not to be confused with `crate::sky`, which draws the sky dome: this module only decides
//! where the sun and the moon are and what light each carries. It knows nothing about shaders,
//! shadow maps or the GPU, and nothing on the rendering side reads it: the renderer feeder
//! (`describe_sky` in `global_light`) turns it into the `FrameLight` records.
//!
//! **The path** ([`SkyPath`]): one great circle through east and west, tilted toward the south.
//! The sun rises in the east at sunrise, peaks [`SUN_PEAK_DEG`] above the southern horizon at the
//! middle of the day and sets in the west at sunset; below the horizon it runs on round the same
//! circle. Its height follows a sine curve. Sunrise and sunset are ONE pair of times for the whole
//! world: where the game's own visible-sun table crosses the horizon
//! ([`daynight::visible_sun_horizon_crossings`], about 06:10 and 20:30).
//!
//! **The moon** takes the same circle half a turn behind the sun (always full), peaking
//! [`MOON_PEAK_DEG`]: it rises exactly as the sun sets.
//!
//! **The light (M4a, temporary until M4b):** the zone's Light.dbc direct colour shines from the
//! sun while it is up and from the moon while it is up, each faded by the twilight ramp
//! ([`twilight`]) so the light never jumps when one sets and the other rises. Step M4b replaces
//! this with the air rule and the colours decided in the design (LEFTOVERS row 13).

use bevy::prelude::*;

use benilla_assets::coords::wow_to_bevy;

use super::{daynight, sun_shadow_strength, GameClock, WowLighting};

/// How high the sun climbs at the middle of the day, degrees above the southern horizon
/// (decided with the user, 2026-12-14).
pub const SUN_PEAK_DEG: f32 = 55.0;
/// How high the moon climbs at the middle of the night (decided with the user, 2026-12-14).
pub const MOON_PEAK_DEG: f32 = 45.0;
/// The sun's angular diameter seen from the ground, degrees (astronomical value).
pub const SUN_ANGULAR_SIZE_DEG: f32 = 0.53;
/// The moon's angular diameter seen from the ground, degrees (astronomical value).
pub const MOON_ANGULAR_SIZE_DEG: f32 = 0.52;

/// The one path the sun and the moon travel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkyPath {
    /// Game minute the sun crosses the eastern horizon.
    pub sunrise: f32,
    /// Game minute the sun crosses the western horizon.
    pub sunset: f32,
}

impl SkyPath {
    /// The path, with sunrise and sunset from the game's visible-sun table.
    pub fn from_game_data() -> Self {
        let (sunrise, sunset) = daynight::visible_sun_horizon_crossings();
        Self { sunrise, sunset }
    }

    /// How far round the circle the sun is at `minute`, radians: 0 at sunrise (east), π/2 at the
    /// middle of the day, π at sunset (west), on to 2π at the next sunrise. The day maps onto the
    /// upper half and the night onto the lower half, each at its own even pace.
    pub fn turn(&self, minute: f32) -> f32 {
        use std::f32::consts::PI;
        let day = self.sunset - self.sunrise;
        let night = 1440.0 - day;
        let since_rise = (minute - self.sunrise).rem_euclid(1440.0);
        if since_rise <= day {
            PI * since_rise / day
        } else {
            PI + PI * (since_rise - day) / night
        }
    }

    /// The direction toward a body `turn` radians round the circle whose top stands `peak_deg`
    /// above the southern horizon (Bevy space: +X east, +Y up, +Z south).
    pub fn direction(turn: f32, peak_deg: f32) -> Vec3 {
        let east = wow_to_bevy([0.0, -1.0, 0.0]);
        let south = wow_to_bevy([-1.0, 0.0, 0.0]);
        let up = Vec3::Y;
        let peak = peak_deg.to_radians();
        let top = up * peak.sin() + south * peak.cos();
        (east * turn.cos() + top * turn.sin()).normalize()
    }
}

/// One body in the sky.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SkyBody {
    /// Unit vector toward the body (Bevy space).
    pub direction: Vec3,
    /// How wide it looks, degrees.
    pub angular_size: f32,
    /// The light it carries (M4a: the zone's direct colour, gamma, faded by [`twilight`]).
    pub colour: [f32; 3],
}

/// The Model's sky: the sun and the moon at this frame's game time.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct Sky {
    pub sun: SkyBody,
    pub moon: SkyBody,
}

impl Default for Sky {
    /// Noon, with no light yet (the first resolve fills it).
    fn default() -> Self {
        Self::at(&SkyPath::from_game_data(), 720.0, [0.0; 3])
    }
}

/// How much of the zone's direct colour a body carries at `height` (the sine of its elevation):
/// 0 at and below the horizon, 1 from 12° up. M4a only: M4b's air rule replaces it.
pub fn twilight(height: f32) -> f32 {
    sun_shadow_strength(height)
}

impl Sky {
    /// The sun and the moon at `minute`, `direct` being the zone's direct colour.
    pub fn at(path: &SkyPath, minute: f32, direct: [f32; 3]) -> Self {
        let turn = path.turn(minute);
        let body = |turn: f32, peak: f32, size: f32| {
            let direction = SkyPath::direction(turn, peak);
            let w = twilight(direction.y);
            SkyBody {
                direction,
                angular_size: size,
                colour: direct.map(|c| c * w),
            }
        };
        Self {
            sun: body(turn, SUN_PEAK_DEG, SUN_ANGULAR_SIZE_DEG),
            moon: body(
                turn + std::f32::consts::PI,
                MOON_PEAK_DEG,
                MOON_ANGULAR_SIZE_DEG,
            ),
        }
    }
}

/// Moves the sun and the moon to this frame's game time (chained right after the light resolve,
/// which publishes the clock and the zone's colours).
pub(super) fn update_sky(clock: Res<GameClock>, zone: Res<WowLighting>, mut sky: ResMut<Sky>) {
    let next = Sky::at(&SkyPath::from_game_data(), clock.minute_f, zone.diffuse);
    if *sky != next {
        *sky = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path() -> SkyPath {
        SkyPath::from_game_data()
    }

    #[test]
    fn sunrise_and_sunset_come_from_the_visible_sun_table() {
        let p = path();
        // 06:10 and 20:30 within a minute.
        assert!((p.sunrise - 370.5).abs() < 1.0, "sunrise {}", p.sunrise);
        assert!((p.sunset - 1230.5).abs() < 1.0, "sunset {}", p.sunset);
    }

    #[test]
    fn the_sun_rises_east_peaks_south_and_sets_west() {
        let p = path();
        let rise = Sky::at(&p, p.sunrise, [1.0; 3]).sun.direction;
        assert!(
            rise.y.abs() < 1e-4 && rise.x > 0.999,
            "east at sunrise: {rise}"
        );
        let set = Sky::at(&p, p.sunset, [1.0; 3]).sun.direction;
        assert!(
            set.y.abs() < 1e-4 && set.x < -0.999,
            "west at sunset: {set}"
        );
        let mid = Sky::at(&p, 0.5 * (p.sunrise + p.sunset), [1.0; 3])
            .sun
            .direction;
        let elevation = mid.y.asin().to_degrees();
        assert!((elevation - SUN_PEAK_DEG).abs() < 0.01, "peak {elevation}");
        assert!(
            mid.z > 0.0 && mid.x.abs() < 1e-4,
            "due south at its peak: {mid}"
        );
    }

    #[test]
    fn the_moon_is_up_exactly_while_the_sun_is_down() {
        let p = path();
        for step in 0..1440 {
            let s = Sky::at(&p, step as f32, [1.0; 3]);
            let (sun, moon) = (s.sun.direction.y, s.moon.direction.y);
            assert!(
                sun * moon <= 1e-6,
                "minute {step}: sun {sun} moon {moon} both up"
            );
        }
        let midnight = 0.5 * (p.sunset + p.sunrise + 1440.0);
        let m = Sky::at(&p, midnight.rem_euclid(1440.0), [1.0; 3])
            .moon
            .direction;
        let elevation = m.y.asin().to_degrees();
        assert!(
            (elevation - MOON_PEAK_DEG).abs() < 0.01,
            "moon peak {elevation}"
        );
    }

    #[test]
    fn the_direct_light_fades_out_at_the_horizon_and_never_jumps() {
        let p = path();
        let at = |m: f32| Sky::at(&p, m, [1.0; 3]);
        // At the horizon crossing both are dark (to rounding: the height is ~1e-7, not 0).
        for body in [at(p.sunset).sun, at(p.sunset).moon] {
            assert!(body.colour.iter().all(|c| c.abs() < 1e-6), "{body:?}");
        }
        assert_eq!(at(720.0).sun.colour, [1.0; 3]);
        assert_eq!(at(720.0).moon.colour, [0.0; 3]);
        // A quarter-minute step never changes either body's light by more than a little.
        let mut prev = at(0.0);
        for step in 1..=(1440 * 4) {
            let next = at(step as f32 * 0.25);
            for (a, b) in [(prev.sun, next.sun), (prev.moon, next.moon)] {
                assert!((a.colour[0] - b.colour[0]).abs() < 0.02, "jump at {step}");
            }
            prev = next;
        }
    }
}
