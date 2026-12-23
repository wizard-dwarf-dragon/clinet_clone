#define_import_path benilla::fog_hook

// MONKEY (p0 fog hook): the ONE place the distance fog is computed.
//
// Every receiver — terrain, wow_model, static_gx, liquid, wow_effect, wdl — calls in here instead
// of hand-rolling the fog law (the `shadow_hook.wgsl` pattern). Pure functions: the receivers bind
// the shared light buffer at different slots, so every value arrives as an argument and this file
// owns no bindings. CPU half: `lighting/fog_model.rs`. (Row 18 of the LEFTOVERS table: this whole
// haze is replaced by the physical atmosphere's aerial perspective in step W1.)
//
// One law for every span (the scene's, an interior WMO's, a particle's):
// - survival: radial distance, exponential from the span's start, fitted so 60 % survives at the
//   middle of the span, closed linearly over the last stretch (from max(start, 0.3·end)) so the fog
//   still ends where the zone authored it; optional height fog below `fog_a.y` (Bevy Y); `fog_a.w`
//   blends toward a radial linear ramp.
// - colour (the scene's fog only, and only its own colour, never the black/white/grey blend
//   policies): shifts to the end-fog colour `fog_c` by (d / end)³, then leans to the sun-fog colour
//   `fog_b` inside a cubic lobe around the sun (cosine threshold `fog_d.y`, direction octahedral in
//   `fog_d.zw`; strength already faded for night on the CPU). `fog_d.x` is the scene fog end, which
//   is how a span is known to be the scene's.
// - the WDL hull's own (0, 1) pair asks for the horizon: fully fogged, in the far colour.
// The sky dome and the volumetric haze call the same colour function (`fog_modern_colour`), so
// the fogged world, the far hull and the sky's horizon meet in one colour.

#import benilla::monkey_frame::MonkeyFrame

// A plain linear fade over `span` at depth `eye_z` (1 = none): a draw's own distance fade (rain
// streaks), not the scene fog.
fn fog_linear(eye_z: f32, span: vec2<f32>) -> f32 {
    let denom = max(span.y - span.x, 0.001);
    return clamp((span.y - eye_z) / denom, 0.0, 1.0);
}

// MONKEY (fog): exp survival at the span midpoint = 0.6, i.e. k·(end − start) = −2·ln 0.6.
const FOG_EXP_MID: f32 = 1.0216512;

// MONKEY (fog): the unit vector packed by `fog_model::oct_encode`.
fn fog_oct_decode(e: vec2<f32>) -> vec3<f32> {
    var v = vec3<f32>(e.x, 1.0 - abs(e.x) - abs(e.y), e.y);
    let t = max(-v.y, 0.0);
    v.x += select(t, -t, v.x >= 0.0);
    v.z += select(t, -t, v.z >= 0.0);
    return normalize(v);
}

// MONKEY (fog): the Modern fog colour seen along unit `dir` at radial distance `d` (yd), from the
// scene fog colour `base`: end-fog shift, then the sun lobe. `d` may be huge (the sky).
fn fog_modern_colour(
    base: vec3<f32>,
    dir: vec3<f32>,
    d: f32,
    sun_row: vec4<f32>,
    end_row: vec4<f32>,
    sel_row: vec4<f32>,
) -> vec3<f32> {
    var c = base;
    if (end_row.w > 0.0) {
        let t = clamp(d / end_row.w, 0.0, 1.0);
        c = mix(c, end_row.rgb, t * t * t);
    }
    if (sun_row.w > 0.0) {
        let sun = fog_oct_decode(sel_row.zw);
        let a = sel_row.y;
        let s = clamp((dot(dir, sun) - a) / max(1.0 - a, 0.001), 0.0, 1.0);
        c = mix(c, sun_row.rgb, sun_row.w * s * s * s);
    }
    return c;
}

// MONKEY (fog): the Modern survival (1 = no fog) at radial distance `d` for the pair `span`.
fn fog_modern_survival(span: vec2<f32>, d: f32, world_y: f32, height_row: vec4<f32>) -> f32 {
    let len = max(span.y - span.x, 0.001);
    let k = FOG_EXP_MID / len;
    let x = max(d - span.x, 0.0);
    var expo = exp(-k * x);
    if (height_row.x > 0.0) {
        // Extra density at and below the plane, fading out `1 / falloff` yd above it.
        let hf = clamp(1.0 - (world_y - height_row.y) * height_row.z, 0.0, 1.0);
        expo = mix(expo, exp(-k * (1.0 + height_row.x) * x), hf);
    }
    let fade_from = max(span.x, 0.3 * span.y);
    let end_fade = clamp((span.y - d) / max(span.y - fade_from, 0.001), 0.0, 1.0);
    let linear = clamp((span.y - d) / len, 0.0, 1.0);
    return mix(min(expo, end_fade), linear, clamp(height_row.w, 0.0, 1.0));
}

// The fog a surface stands in: rgb = the fog colour, w = how much of the surface survives (1 = no
// fog). `fog_rgb` is the colour the caller's policy picked; `scene_colour` is true when that is the
// scene's own fog colour (false for the forced black/white/grey policies of additive, Mod and Mod2x
// batches, which the fog may attenuate but must not recolour). `span` = (start, end) yd,
// `world_pos` / `camera_pos` in Bevy world space.
fn fog_sample(
    fog_rgb: vec3<f32>,
    span: vec2<f32>,
    world_pos: vec3<f32>,
    camera_pos: vec3<f32>,
    scene_colour: bool,
    mf: MonkeyFrame,
) -> vec4<f32> {
    let delta = world_pos - camera_pos;
    let d = length(delta);
    let dir = delta / max(d, 0.0001);
    if (span.x == 0.0 && span.y == 1.0) {
        // The WDL hull's own pair: the horizon, fully fogged in the far colour.
        return vec4<f32>(fog_modern_colour(fog_rgb, dir, d, mf.fog_b, mf.fog_c, mf.fog_d), 0.0);
    }
    var rgb = fog_rgb;
    // Only the scene's fog takes the end and sun colours; an interior WMO pair keeps its own.
    if (scene_colour && abs(span.y - mf.fog_d.x) <= 0.01) {
        rgb = fog_modern_colour(fog_rgb, dir, d, mf.fog_b, mf.fog_c, mf.fog_d);
    }
    return vec4<f32>(rgb, fog_modern_survival(span, d, world_pos.y, mf.fog_a));
}

// Fog the light `rgb` in place: `mix(fog's light, rgb, survival)`. Same arguments as `fog_sample`.
fn apply_fog(
    rgb: vec3<f32>,
    fog_rgb: vec3<f32>,
    span: vec2<f32>,
    world_pos: vec3<f32>,
    camera_pos: vec3<f32>,
    scene_colour: bool,
    mf: MonkeyFrame,
) -> vec3<f32> {
    let f = fog_sample(fog_rgb, span, world_pos, camera_pos, scene_colour, mf);
    return mix(f.rgb, rgb, f.w);
}

// Fog a layer that multiplies the picture (Mod, Mod2x): the fog takes its effect away, toward the
// colour `none` that changes nothing. Both are as painted, before `light_hook::filter_light`.
fn fade_filter(
    painted: vec3<f32>,
    none: vec3<f32>,
    span: vec2<f32>,
    world_pos: vec3<f32>,
    camera_pos: vec3<f32>,
    mf: MonkeyFrame,
) -> vec3<f32> {
    return apply_fog(painted, none, span, world_pos, camera_pos, false, mf);
}
