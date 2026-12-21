// Ported from WarcraftXL (https://github.com/WarcraftXL) by iThorgrim — module
// wxl-experimental-wind, grass/GrassWind.hpp and grass/GrassWind.cpp.
#define_import_path benilla::wind_hook

// The one sway law (docs/architecture/l3-sun-shadows.md, section 10, "The wind"): how far the wind
// moves a point of a plant. The picture's shaders import it, through `scene::wind()`; the near map's
// pass (`near_map.wgsl`) has it put in front of its own text, so nothing here may be imported.

// The frame's wind, as the adapter wrote it (`near_map.rs`, `Wind`).
struct Wind {
    direction: vec2<f32>, // where it blows to now, the world's x and z (unit)
    prevailing: f32,      // its usual heading (rad)
    gust: f32,            // 0 a lull, 1 a peak
    travelled: f32,       // yards the air has moved, wrapped at WIND_WRAP
    grass_sway: f32,      // a scale on grass's natural swing, 0 none
    leaf_sway: f32,       // a scale on leaves' natural swing, 0 none
    unused: f32,
}

const WIND_TAU: f32 = 6.28318530718;
// MONKEY (fix-wind): `travelled` is the integrated wind travel in yards, wrapped at 4096 by the
// game (`WindState::WRAP`). Each wave rate is a whole number of cycles per wrap, so the wrap is
// seamless; the phase advances at k * speed, never k * speed * age.
const WIND_WRAP: f32 = 4096.0;

// The phase (radians) of a wave doing `cycles` whole cycles per wrap of travel.
fn wind_travel_phase(travel: f32, cycles: f32) -> f32 {
    return fract(cycles * (travel / WIND_WRAP)) * WIND_TAU;
}

// The fixed profile heading: the waves' spatial term uses it, so the veer (which only turns the
// bend direction) never rotates the phase field about the world origin.
fn wind_base_dir(wind: Wind) -> vec2<f32> {
    return vec2<f32>(cos(wind.prevailing), sin(wind.prevailing));
}

// MONKEY (fix-wind): gusts rolling across a field: a 55 yd band travelling downwind (68 cycles
// per wrap, about 8 yd/s at the base speed) that swells the sway to 1.2x and lulls it to 0.55x.
fn wind_gust_roll(wind: Wind, xz: vec2<f32>) -> f32 {
    let band = sin(dot(wind_base_dir(wind), xz) * (WIND_TAU / 55.0)
        - wind_travel_phase(wind.travelled, 68.0));
    return mix(0.55, 1.2, 0.5 + 0.5 * band);
}

fn wind_cross_dir(dir: vec2<f32>) -> vec2<f32> {
    // WarcraftXL's secondary wave is 35 degrees off the primary.
    return vec2<f32>(
        dir.x * 0.819152 - dir.y * 0.573576,
        dir.x * 0.573576 + dir.y * 0.819152,
    );
}

// How freely a blade moves at this height: planted at its foot, free at its tip.
fn grass_weight(bend_height: f32) -> f32 {
    let anchored = clamp((bend_height - 0.30) / 0.70, 0.0, 1.0);
    return anchored * anchored;
}

// MONKEY (wind): WarcraftXL's two travelling waves, gust response, downwind lean, per-tuft
// phase/variance and distance fade. `bend_height` is authored from local mesh height, never
// texture V. How far the blade leans over the ground; `grass_bend` makes it an offset.
fn grass_sway(
    world: vec3<f32>,
    bend_height: f32,
    tuft_phase: f32,
    camera: vec3<f32>,
    wind: Wind,
) -> vec2<f32> {
    let weight = grass_weight(bend_height);
    if (weight <= 0.0 || wind.grass_sway <= 0.0) {
        return vec2<f32>(0.0);
    }

    let dir_primary = normalize(wind.direction + vec2<f32>(1.0e-6, 0.0));
    let dir_secondary = wind_cross_dir(dir_primary);
    let base_primary = wind_base_dir(wind);
    let base_secondary = wind_cross_dir(base_primary);
    let wave_primary = WIND_TAU / 18.0;
    let wave_secondary = WIND_TAU / 6.5;
    // MONKEY (fix-wind): visible tuning. At the 9 yd/s base speed the primary wave runs a 2.5 s
    // period (182 cycles per wrap) and the cross flutter 1.1 s (410); both speed up with gusts.
    let phase_primary = wave_primary * dot(base_primary, world.xz)
        - wind_travel_phase(wind.travelled, 182.0) + tuft_phase;
    let phase_secondary = wave_secondary * dot(base_secondary, world.xz)
        - wind_travel_phase(wind.travelled, 410.0) + tuft_phase * 1.7;
    let gust = 1.0 + 0.5 * (wind.gust - 0.5) * 2.0;
    let variance = mix(0.7, 1.3, fract(sin(tuft_phase * 12.9898) * 43758.5453));
    let distance_fade = 1.0 / (1.0 + distance(camera, world) * 0.015);
    return (
        dir_primary * 0.18 * (sin(phase_primary) + 0.35)
        + dir_secondary * 0.06 * sin(phase_secondary)
    ) * gust * variance * wind_gust_roll(wind, world.xz) * weight * distance_fade
        * wind.grass_sway;
}

// MONKEY (fix-wind): a bent tip dips, so a blade reads as bending rather than stretching.
fn grass_bend(xz: vec2<f32>) -> vec3<f32> {
    return vec3<f32>(xz.x, -min(0.6 * dot(xz, xz), 0.25), xz.y);
}

// MONKEY (wind): our tree/bush design (WarcraftXL has no tree wind). Only leaf-card batches call
// this: a low-frequency crown sway, small leaf flutter, stable anchor phase and distance fade.
fn tree_offset(
    world: vec3<f32>,
    anchor: vec3<f32>,
    camera: vec3<f32>,
    wind: Wind,
) -> vec3<f32> {
    if (wind.leaf_sway <= 0.0) {
        return vec3<f32>(0.0);
    }
    let h = max(world.y - anchor.y, 0.0);
    // A one-yard bush still needs a crown; tree leaf cards generally begin above this range and
    // therefore reach full weight, while the first 0.15 yd remains a planted base.
    let crown = smoothstep(0.15, 1.5, h);
    // MONKEY (fix-wind): a taller crown swings further (lever arm): 0.43x at 1.5 yd, 1x at 6 yd,
    // capped at 1.3x from 8.5 yd, so a bush nods while a canopy sways.
    let weight = crown * crown * clamp(0.25 + h * 0.12, 0.25, 1.3);
    let dir = normalize(wind.direction + vec2<f32>(1.0e-6, 0.0));
    let cross = vec2<f32>(-dir.y, dir.x);
    let base = wind_base_dir(wind);
    let base_cross = vec2<f32>(-base.y, base.x);
    let phase = fract(sin(dot(anchor.xz, vec2<f32>(0.173, 0.317))) * 43758.5453) * WIND_TAU;
    // MONKEY (fix-wind): visible tuning. At the 9 yd/s base speed: a 4 s crown sway (114 cycles
    // per wrap), a 5.5 s side wave (82) and a 0.8 s leaf flutter (569).
    let slow = sin(dot(base, world.xz) * (WIND_TAU / 34.0)
        - wind_travel_phase(wind.travelled, 114.0) + phase);
    let side = sin(dot(base_cross, world.xz) * (WIND_TAU / 21.0)
        - wind_travel_phase(wind.travelled, 82.0) + phase * 1.7);
    let flutter = sin(wind_travel_phase(wind.travelled, 569.0)
        + dot(world.xz, vec2<f32>(1.7, 2.1)) + phase * 2.0);
    let gust = 0.75 + wind.gust * 0.5;
    let fade = 1.0 / (1.0 + distance(camera, world) * 0.006);
    let xz = (
        dir * (0.08 + slow * 0.20)
        + cross * side * 0.08
        + dir * flutter * 0.03
    ) * weight * gust * mix(0.75, 1.05, (wind_gust_roll(wind, anchor.xz) - 0.55) / 0.65)
        * fade * wind.leaf_sway;
    return vec3<f32>(xz.x, -0.15 * dot(xz, xz), xz.y);
}
