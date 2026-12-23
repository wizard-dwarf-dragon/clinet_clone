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
//! **The light (step M4b)** is real light in linear units, decided here and nowhere else:
//! - *Above the air*, the sun is the light it added to the zone's sky light at noon (WoW's colours
//!   were made to be added together in gamma, so the linear light the sun added is
//!   `lin(ambient + direct) − lin(ambient)`), with noon's own air loss taken back out. The moon is
//!   read the same way from the zone's midnight light. One reading of the data, in the Model.
//! - *The air rule*: light through more air loses more blue than red. The air mass follows from
//!   the body's height alone ([`air_mass`], Kasten and Young), and each colour has its own loss
//!   (Beer–Lambert with clean air's Rayleigh depths, [`RAYLEIGH_DEPTH`]). Step W1 replaces it.
//! - *Setting*: the light that reaches the ground is the share of the disc still above the
//!   horizon ([`disc_share`]), so it ends over the minutes the disc takes to sink, by geometry.
//! - *The sky's own light* stays WoW's colour by time of day, made linear here, until W1.
//!
//! Design: `crates/view/visual/render-records/DESIGN.md`, "Step M4".

use bevy::prelude::*;

use benilla_assets::coords::wow_to_bevy;

use super::{daynight, GameClock, WowLighting, ZoneLightAt};

/// How high the sun climbs at the middle of the day, degrees above the southern horizon
/// (decided with the user, 2026-12-14).
pub const SUN_PEAK_DEG: f32 = 55.0;
/// How high the moon climbs at the middle of the night (decided with the user, 2026-12-14).
pub const MOON_PEAK_DEG: f32 = 45.0;
/// The sun's angular diameter seen from the ground, degrees (astronomical value).
pub const SUN_ANGULAR_SIZE_DEG: f32 = 0.53;
/// The moon's angular diameter seen from the ground, degrees (astronomical value).
pub const MOON_ANGULAR_SIZE_DEG: f32 = 0.52;

/// How much brighter eyes used to the dark see a light on the ground. The true number would turn
/// everything near a fire white, so this one is chosen by looking
/// (docs/architecture/fire-light.md).
pub const NIGHT_EYES: f32 = 3.0;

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
    /// How wide it looks, degrees: the light's size (when its disc has set), not the drawn disc's.
    pub angular_size: f32,
    /// The light it sends, linear, after the air (zero below the horizon).
    pub colour: [f32; 3],
}

/// The Model's sky: the sun, the moon and the sky's own light at this frame's game time.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct Sky {
    pub sun: SkyBody,
    pub moon: SkyBody,
    /// The sky's own light, linear: [`SKY_SHARE`] of the zone's ambient of this moment, until W1.
    pub sky_light: [f32; 3],
    /// How far the eyes are used to the dark: 0 in full sunlight, 1 once the sun is down, by the
    /// share of its light that is gone (docs/architecture/fire-light.md).
    pub dark_adapted: f32,
}

impl Default for Sky {
    /// Noon, with no light yet (the first resolve fills it).
    fn default() -> Self {
        Self::at(&SkyPath::from_game_data(), 720.0, &ZoneSky::default())
    }
}

/// What the [`Sky`] reads of the zone's light ([`WowLighting`]): its sky colour now, and its
/// light at noon and at midnight, all sRGB as Light.dbc authors them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ZoneSky {
    pub ambient_now: [f32; 3],
    pub noon: ZoneLightAt,
    pub midnight: ZoneLightAt,
}

impl ZoneSky {
    pub fn of(zone: &WowLighting) -> Self {
        Self {
            ambient_now: zone.ambient,
            noon: zone.noon,
            midnight: zone.midnight,
        }
    }
}

/// Clean air's Rayleigh optical depth at sea level, red / green / blue (680, 550 and 440 nm;
/// Hansen and Travis 1974, `0.008569 λ⁻⁴ (1 + 0.0113 λ⁻² + 0.00013 λ⁻⁴)`, λ in µm).
pub const RAYLEIGH_DEPTH: [f32; 3] = [0.0411, 0.0973, 0.2427];

/// The share of a zone's ambient light that is the sky's own. The game's one ambient colour stood for all
/// light that does not come straight from a lamp or the sun, so for bounced light too, which rays now
/// find (docs/architecture/bounced-light.md). How much of it was the sky is written nowhere, and what
/// clean air scatters gives another share in every zone: this one was chosen by eye in the game.
pub const SKY_SHARE: f32 = 0.25;

/// The game minutes the sun's and the moon's strength are read at: noon and midnight.
const NOON: f32 = 720.0;
const MIDNIGHT: f32 = 0.0;

/// The lowest height (degrees) the noon and midnight readings take their air loss back out at;
/// the path keeps both far above it (about 52° and 40°), this only guards the division.
const READING_MIN_ELEVATION_DEG: f32 = 2.0;

/// The sRGB transfer to linear, extended past 1.0 on its power segment (`light_hook.wgsl`'s
/// `srgb_to_linear`, the same curve the shaders use).
pub fn srgb_to_linear(c: [f32; 3]) -> [f32; 3] {
    c.map(|x| {
        let x = x.max(0.0);
        if x <= 0.04045 {
            x / 12.92
        } else {
            ((x + 0.055) / 1.055).powf(2.4)
        }
    })
}

/// [`srgb_to_linear`] the other way.
pub(super) fn linear_to_srgb(c: [f32; 3]) -> [f32; 3] {
    c.map(|x| {
        let x = x.max(0.0);
        if x <= 0.003_130_8 {
            x * 12.92
        } else {
            1.055 * x.powf(1.0 / 2.4) - 0.055
        }
    })
}

/// The linear light a direct colour adds to an ambient one, both sRGB as WoW authors them to be
/// added: `lin(ambient + direct) − lin(ambient)`, never negative.
pub fn added_light(ambient: [f32; 3], direct: [f32; 3]) -> [f32; 3] {
    let sum = srgb_to_linear(std::array::from_fn(|i| ambient[i] + direct[i]));
    let base = srgb_to_linear(ambient);
    std::array::from_fn(|i| (sum[i] - base[i]).max(0.0))
}

/// How much air light crosses from a body `elevation_deg` above the horizon, relative to
/// straight up (Kasten and Young 1989); the horizon value (about 38) below it.
pub fn air_mass(elevation_deg: f32) -> f32 {
    let h = elevation_deg.max(0.0);
    1.0 / (h.to_radians().sin() + 0.50572 * (h + 6.07995).powf(-1.6364))
}

/// The share of each colour that comes through the air from `elevation_deg` (Beer–Lambert).
pub fn air_transmittance(elevation_deg: f32) -> [f32; 3] {
    let m = air_mass(elevation_deg);
    RAYLEIGH_DEPTH.map(|tau| (-tau * m).exp())
}

/// The share of a disc `angular_size` degrees wide whose centre stands `elevation_deg` above the
/// horizon that is still above it: 1 when wholly up, 0 when wholly set.
pub fn disc_share(elevation_deg: f32, angular_size: f32) -> f32 {
    let d = (elevation_deg / (0.5 * angular_size).max(1e-6)).clamp(-1.0, 1.0);
    1.0 - ((d).acos() - d * (1.0 - d * d).sqrt()) / std::f32::consts::PI
}

fn elevation_deg(direction: Vec3) -> f32 {
    direction.y.clamp(-1.0, 1.0).asin().to_degrees()
}

/// A body's light above the air: `reading` (the zone's light at the reading time) with the air
/// loss of the body's height `at` that time taken back out.
fn above_the_air(reading: ZoneLightAt, at: Vec3) -> [f32; 3] {
    let added = added_light(reading.ambient, reading.diffuse);
    let t = air_transmittance(elevation_deg(at).max(READING_MIN_ELEVATION_DEG));
    std::array::from_fn(|i| added[i] / t[i])
}

/// The light a body above the air sends to the ground from `direction`: dimmed and reddened by
/// the air, and only the share of its disc above the horizon.
fn through_the_air(above: [f32; 3], direction: Vec3, angular_size: f32) -> [f32; 3] {
    let h = elevation_deg(direction);
    let share = disc_share(h, angular_size);
    if share <= 0.0 {
        return [0.0; 3];
    }
    let t = air_transmittance(h);
    std::array::from_fn(|i| above[i] * t[i] * share)
}

/// The sun's light toward `now` as a share of its light at the middle of the day, by eye.
fn sunlight_left(now: Vec3, noon: Vec3) -> f32 {
    let light = |to: Vec3| {
        let [r, g, b] = through_the_air([1.0; 3], to, SUN_ANGULAR_SIZE_DEG);
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    (light(now) / light(noon)).clamp(0.0, 1.0)
}

impl Sky {
    /// The sun, the moon and the sky light at `minute`, from the zone's light `zone`.
    pub fn at(path: &SkyPath, minute: f32, zone: &ZoneSky) -> Self {
        use std::f32::consts::PI;
        let sun_at = |m: f32| SkyPath::direction(path.turn(m), SUN_PEAK_DEG);
        let moon_at = |m: f32| SkyPath::direction(path.turn(m) + PI, MOON_PEAK_DEG);
        let body = |direction: Vec3, size: f32, above: [f32; 3]| SkyBody {
            direction,
            angular_size: size,
            colour: through_the_air(above, direction, size),
        };
        Self {
            sun: body(
                sun_at(minute),
                SUN_ANGULAR_SIZE_DEG,
                above_the_air(zone.noon, sun_at(NOON)),
            ),
            moon: body(
                moon_at(minute),
                MOON_ANGULAR_SIZE_DEG,
                above_the_air(zone.midnight, moon_at(MIDNIGHT)),
            ),
            sky_light: srgb_to_linear(zone.ambient_now).map(|c| c * SKY_SHARE),
            dark_adapted: 1.0 - sunlight_left(sun_at(minute), sun_at(NOON)),
        }
    }

    /// What the eyes make of a light on the ground beside its strength in full sunlight. The zone's
    /// midnight colours, so the moon and the night sky, are already as adapted eyes see them.
    pub fn eyes_give(&self) -> f32 {
        1.0 + (NIGHT_EYES - 1.0) * self.dark_adapted
    }
}

/// Moves the sun and the moon to this frame's game time (chained right after the light resolve,
/// which publishes the clock and the zone's colours).
pub(super) fn update_sky(clock: Res<GameClock>, zone: Res<WowLighting>, mut sky: ResMut<Sky>) {
    let next = Sky::at(
        &SkyPath::from_game_data(),
        clock.minute_f,
        &ZoneSky::of(&zone),
    );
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

    /// A zone with a warm day light and a cool, dim night one.
    fn zone() -> ZoneSky {
        ZoneSky {
            ambient_now: [0.4, 0.5, 0.6],
            noon: ZoneLightAt {
                ambient: [0.4, 0.5, 0.6],
                diffuse: [0.6, 0.55, 0.45],
            },
            midnight: ZoneLightAt {
                ambient: [0.1, 0.12, 0.2],
                diffuse: [0.15, 0.17, 0.25],
            },
        }
    }

    fn at(m: f32) -> Sky {
        Sky::at(&path(), m, &zone())
    }

    fn close(a: [f32; 3], b: [f32; 3], eps: f32) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() <= eps * b[i].abs().max(1e-6))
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
        let rise = at(p.sunrise).sun.direction;
        assert!(
            rise.y.abs() < 1e-4 && rise.x > 0.999,
            "east at sunrise: {rise}"
        );
        let set = at(p.sunset).sun.direction;
        assert!(
            set.y.abs() < 1e-4 && set.x < -0.999,
            "west at sunset: {set}"
        );
        let mid = at(0.5 * (p.sunrise + p.sunset)).sun.direction;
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
            let s = at(step as f32);
            let (sun, moon) = (s.sun.direction.y, s.moon.direction.y);
            assert!(
                sun * moon <= 1e-6,
                "minute {step}: sun {sun} moon {moon} both up"
            );
        }
        let midnight = 0.5 * (p.sunset + p.sunrise + 1440.0);
        let m = at(midnight.rem_euclid(1440.0)).moon.direction;
        let elevation = m.y.asin().to_degrees();
        assert!(
            (elevation - MOON_PEAK_DEG).abs() < 0.01,
            "moon peak {elevation}"
        );
    }

    #[test]
    fn at_noon_the_sun_adds_what_the_zone_light_added() {
        let z = zone();
        let want = added_light(z.noon.ambient, z.noon.diffuse);
        assert!(close(at(NOON).sun.colour, want, 1e-4), "{:?}", at(NOON).sun);
        let want = added_light(z.midnight.ambient, z.midnight.diffuse);
        assert!(
            close(at(MIDNIGHT).moon.colour, want, 1e-4),
            "{:?}",
            at(MIDNIGHT).moon
        );
        // And the sky's own light is its share of the zone's ambient, made linear.
        assert!(close(
            at(NOON).sky_light,
            srgb_to_linear(z.ambient_now).map(|c| c * SKY_SHARE),
            1e-6
        ));
    }

    #[test]
    fn the_air_dims_and_reddens_a_low_sun() {
        let p = path();
        // The sun is highest halfway between sunrise and sunset (minute 800.5), not at noon.
        let peak_minute = 0.5 * (p.sunrise + p.sunset);
        let peak = at(peak_minute).sun.colour;
        let mut prev = peak;
        // From its peak toward sunset the light only falls and only reddens (blue over red).
        let mut m = peak_minute + 10.0;
        while m < p.sunset - 1.0 {
            let c = at(m).sun.colour;
            assert!(
                c[2] / c[0] <= prev[2] / prev[0] + 1e-6,
                "bluer at {m}: {c:?} after {prev:?}"
            );
            assert!(
                c[0] <= prev[0] + 1e-6,
                "brighter at {m}: {c:?} after {prev:?}"
            );
            prev = c;
            m += 10.0;
        }
        assert!(
            prev[2] / prev[0] < 0.5 * peak[2] / peak[0],
            "a sunset is red: {prev:?}"
        );
    }

    #[test]
    fn a_body_set_below_the_horizon_sends_nothing() {
        let p = path();
        assert_eq!(at(p.sunset + 10.0).sun.colour, [0.0; 3]);
        assert_eq!(at(NOON).moon.colour, [0.0; 3]);
        assert_eq!(disc_share(0.0, 0.5), 0.5);
        assert_eq!(disc_share(1.0, 0.5), 1.0);
        assert_eq!(disc_share(-1.0, 0.5), 0.0);
    }

    #[test]
    fn eyes_grow_used_to_the_dark_as_the_sun_goes() {
        let give = |m: f32| at(m).eyes_give();
        assert!((give(NOON) - 1.0).abs() < 0.02, "{}", give(NOON));
        assert_eq!(give(MIDNIGHT), NIGHT_EYES);
        assert_eq!(give(path().sunset + 10.0), NIGHT_EYES);
        // From noon on it only grows, and it never jumps.
        let mut prev = give(NOON);
        for step in 1..=(720 * 4) {
            let next = give(NOON + step as f32 * 0.25);
            let grown = next - prev;
            assert!(
                (-0.02..0.05 * NIGHT_EYES).contains(&grown),
                "{grown} at {step}"
            );
            prev = next;
        }
    }

    #[test]
    fn the_light_never_jumps() {
        let noon = at(NOON).sun.colour[0];
        let midnight = at(MIDNIGHT).moon.colour[0];
        let mut prev = at(0.0);
        for step in 1..=(1440 * 4) {
            let next = at(step as f32 * 0.25);
            assert!(
                (prev.sun.colour[0] - next.sun.colour[0]).abs() < 0.05 * noon,
                "sun jumps at {step}"
            );
            assert!(
                (prev.moon.colour[0] - next.moon.colour[0]).abs() < 0.05 * midnight,
                "moon jumps at {step}"
            );
            prev = next;
        }
    }
}
