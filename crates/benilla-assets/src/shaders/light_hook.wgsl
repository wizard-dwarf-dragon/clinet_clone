#define_import_path benilla::light_hook

// MODERN (lighting, docs/MODERNIZE_PROPOSAL.md Phase 1): the one light recipe terrain, static_gx
// and wow_model share, so the three cannot drift apart. Physically based: linear light, Lambert
// diffuse plus GGX specular for the sun, a sky/ground hemisphere for the sky, both on the BUMPED
// normal, with the depth maps' crevice term on the indirect light and the normal maps' own
// variation widening the highlight.
//
// Units: a light's colour C is the radiance a white, sun-facing Lambert surface sends back, so
// diffuse is `albedo · C · N·L` and the GGX lobe carries the matching π. Everything here is
// linear; the receivers decode their sRGB inputs with `srgb_to_linear` and hand their result to
// the frame with `linear_to_srgb_ext` (the world target still stores the sRGB encoding while the
// other writers are converted; `post/tone` decodes it, exposes and applies the tone curve).

const PI: f32 = 3.14159265;
// Reflectance at normal incidence of a non-metal (stone, wood, cloth, skin): 4 %. Metals wait for
// Phase 2's material maps.
const DIELECTRIC_F0: f32 = 0.04;
// The perceptual roughness of a surface whose normal map is smooth across the footprint, until
// Phase 2's roughness maps: most of the world is stone, wood, earth and cloth.
const ROUGHNESS_BASE: f32 = 0.6;
// How far the normal map's variation (the fine normal against a coarser mip) widens the lobe:
// GGX alpha² grows by this times (1 − cos θ), θ the angle between the two (Toksvig's widening,
// measured from the mip pair because the loader renormalises every mip).
const ROUGHNESS_FROM_MAP: f32 = 4.0;
// The sky's top-to-bottom gradient around the zone's ambient: a face turned sideways gets the
// ambient exactly (the old recipe's level), an upward one (1 + this) of it, a downward one
// (1 − this) of it plus the sunlit ground's bounce. 0.3 measured too weak a shaded side in game
// with a plain sky/ground split (Ashenvale, 2026-12-10): the sun did all the shaping.
const SKY_GRADIENT: f32 = 0.5;
// The ground's albedo for the sun's bounce: what a downward face sees of a sunlit ground.
const GROUND_SUN_BOUNCE: f32 = 0.2;

// The sRGB transfer, extended past 1.0 on its power segment, both ways.
fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3<f32>(0.0));
    return select(pow((x + 0.055) / 1.055, vec3<f32>(2.4)), x / 12.92, x <= vec3<f32>(0.04045));
}

fn linear_to_srgb_ext(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3<f32>(0.0));
    return select(1.055 * pow(x, vec3<f32>(1.0 / 2.4)) - 0.055, x * 12.92, x <= vec3<f32>(0.0031308));
}

// One shaded point.
struct Surface {
    // Linear albedo.
    albedo: vec3<f32>,
    // The bumped, unit world normal, and the unit direction to the eye.
    n: vec3<f32>,
    v: vec3<f32>,
    // GGX alpha (roughness²), from `surface_alpha`.
    alpha: f32,
    // Crevice term, 0..1 (1 = open): how much of the sky a point down in the relief still sees.
    cavity: f32,
}

// GGX alpha from the base perceptual roughness and the normal map's variation: `fine` and
// `coarse` are the tangent-space normals at the pixel's mip and a coarser one (equal = a smooth
// map, alpha = base²).
fn surface_alpha(base: f32, fine: vec3<f32>, coarse: vec3<f32>) -> f32 {
    let a = base * base;
    let spread = 1.0 - clamp(dot(fine, coarse), 0.0, 1.0);
    return sqrt(min(a * a + ROUGHNESS_FROM_MAP * spread, 1.0));
}

fn fresnel_schlick(f0: f32, cos_t: f32) -> f32 {
    let m = 1.0 - clamp(cos_t, 0.0, 1.0);
    let m2 = m * m;
    return f0 + (1.0 - f0) * m2 * m2 * m;
}

// The GGX normal distribution.
fn ggx_d(n_h: f32, alpha: f32) -> f32 {
    let a2 = alpha * alpha;
    let d = n_h * n_h * (a2 - 1.0) + 1.0;
    return a2 / (PI * d * d);
}

// Smith's height-correlated visibility (the masking-shadowing term over 4·N·L·N·V).
fn smith_v(n_l: f32, n_v: f32, alpha: f32) -> f32 {
    let a2 = alpha * alpha;
    let gv = n_l * sqrt(n_v * n_v * (1.0 - a2) + a2);
    let gl = n_v * sqrt(n_l * n_l * (1.0 - a2) + a2);
    return 0.5 / max(gv + gl, 1e-5);
}

// A directional light of colour `c` from unit direction `l` (toward the light), `shadow` its
// visibility 0..1: Lambert diffuse (what the specular reflects is not also diffused) plus GGX.
fn direct_light(s: Surface, l: vec3<f32>, c: vec3<f32>, shadow: f32) -> vec3<f32> {
    let n_l = dot(s.n, l);
    if (n_l <= 0.0 || shadow <= 0.0) {
        return vec3<f32>(0.0);
    }
    let n_v = max(dot(s.n, s.v), 1e-4);
    let h = normalize(l + s.v);
    let f = fresnel_schlick(DIELECTRIC_F0, dot(s.v, h));
    let spec = PI * ggx_d(max(dot(s.n, h), 0.0), s.alpha) * smith_v(n_l, n_v, s.alpha) * f;
    return c * (n_l * shadow) * (s.albedo * (1.0 - f) + vec3<f32>(spec));
}

// The light from above (`up`) and from below (`down`) for a zone ambient `ambient` (linear) and
// a sun of colour `sun` at height `sun_up` (the sine above the horizon).
struct SkyPair {
    up: vec3<f32>,
    down: vec3<f32>,
}

fn sky_pair(ambient: vec3<f32>, sun: vec3<f32>, sun_up: f32) -> SkyPair {
    var p: SkyPair;
    p.up = ambient * (1.0 + SKY_GRADIENT);
    p.down = ambient * (1.0 - SKY_GRADIENT) + sun * (GROUND_SUN_BOUNCE * max(sun_up, 0.0));
    return p;
}

// Karis's analytic fit of the split-sum environment BRDF (scale, bias on F0).
fn env_brdf(f0: f32, n_v: f32, alpha: f32) -> f32 {
    let r = sqrt(alpha);
    let c0 = vec4<f32>(-1.0, -0.0275, -0.572, 0.022);
    let c1 = vec4<f32>(1.0, 0.0425, 1.04, -0.04);
    let t = r * c0 + c1;
    let a004 = min(t.x * t.x, exp2(-9.28 * n_v)) * t.x + t.y;
    let ab = vec2<f32>(-1.04, 1.04) * a004 + t.zw;
    return f0 * ab.x + ab.y;
}

// Light from two opposite sides of a direction: `toward` from where `axis` (unit) points, `away`
// from the opposite side, picked by the bumped normal for the diffuse and by the reflected ray
// for the specular. The crevice term shades both: a groove sees less of it, and reflects less.
fn hemi_light(s: Surface, axis: vec3<f32>, toward: vec3<f32>, away: vec3<f32>) -> vec3<f32> {
    let n_v = max(dot(s.n, s.v), 1e-4);
    let diffuse = mix(away, toward, 0.5 + 0.5 * dot(s.n, axis));
    let r = reflect(-s.v, s.n);
    let env = mix(away, toward, smoothstep(-0.2, 0.2, dot(r, axis)));
    let spec = env_brdf(DIELECTRIC_F0, n_v, s.alpha);
    // Specular occlusion follows the crevice term more steeply than the diffuse (Lagarde's
    // approximation, rough surfaces close to the diffuse term).
    let spec_occ = clamp(pow(n_v + s.cavity, exp2(-16.0 * s.alpha - 1.0)) - 1.0 + s.cavity, 0.0, 1.0);
    return s.cavity * s.albedo * (1.0 - spec) * diffuse + spec_occ * spec * env;
}

// The sky as a hemisphere: `sky` from above, `ground` from below (Phase 3 replaces this with the
// real surroundings).
fn sky_light(s: Surface, sky: vec3<f32>, ground: vec3<f32>) -> vec3<f32> {
    return hemi_light(s, vec3<f32>(0.0, 1.0, 0.0), sky, ground);
}

// ---- Local lights (torches, fires, lamps, room fixtures) ----
//
// Inverse-square light with a soft core and a smooth cut at the fixture's reach. The point table
// carries each fixture's colour as the old recipe used it: sRGB-encoded, times an intensity that
// can push a channel past 1. `point_color_linear` decodes the hue and keeps the intensity.
//
// Calibration: the old recipe added `colour / (0.7 d + 0.03 d²)` in gamma, 1.37 x the colour at
// 1 yd, which is about 2.0 x in linear light. POINT_GAIN / (1 + POINT_CORE_YD²) = 2.0 keeps that
// level at 1 yd, so a torch's pool is as bright at its heart as before and falls off as real
// light does past it (further reaching than the old curve, which in linear light died by ~5 yd).
const POINT_CORE_YD: f32 = 0.5;
const POINT_GAIN: f32 = 2.5;

// A fixture's table colour (sRGB, scaled by its intensity) as linear light of the same hue.
fn point_color_linear(c: vec3<f32>) -> vec3<f32> {
    let m = max(1.0, max(c.r, max(c.g, c.b)));
    return srgb_to_linear(c / m) * m;
}

// The light a fixture delivers at squared distance `d2` (yd²), reach `range` (yd), before N·L:
// inverse square with a soft core, times a window that reaches exactly 0 at `range` with a zero
// slope there (Karis), so a light leaving the table never pops.
fn point_atten(d2: f32, range: f32) -> f32 {
    let q = d2 / max(range * range, 1e-4);
    let w = clamp(1.0 - q * q, 0.0, 1.0);
    return POINT_GAIN * w * w / (d2 + POINT_CORE_YD * POINT_CORE_YD);
}

// One local light on a surface: `to_light` from the point to the fixture, `c` its linear colour
// (`point_color_linear` x any gain), `range` its reach, `shadow` its visibility 0..1. Diffuse and
// GGX shine on the bumped normal, as the sun's.
fn point_light(s: Surface, to_light: vec3<f32>, c: vec3<f32>, range: f32, shadow: f32) -> vec3<f32> {
    let d2 = dot(to_light, to_light);
    let atten = point_atten(d2, range);
    if (atten <= 0.0) {
        return vec3<f32>(0.0);
    }
    return direct_light(s, to_light * inverseSqrt(max(d2, 1e-8)), c * atten, shadow);
}

// One exterior surface as a receiver hands it over: its sRGB-encoded inputs (the zone lights are
// authored that way) and its own terms.
struct Exterior {
    // The surface colour and the light's filter (a WMO's MOCV, an M2's body tint; 1 = none).
    albedo_g: vec3<f32>,
    filter_g: vec3<f32>,
    // Unit world normal (bumped) and unit direction to the eye.
    n: vec3<f32>,
    v: vec3<f32>,
    // GGX alpha and the crevice term (`surface_alpha`; 1 = open).
    alpha: f32,
    cavity: f32,
    // Visibility of the sun (realtime shadow × parallax self-shadow), of the night sky (the moon
    // shadow lane, 1 by day) and of the moon itself.
    sun_vis: f32,
    night_vis: f32,
    moon_vis: f32,
    // Extra light the old sum added (night glow, highlight), sRGB-encoded.
    extra_g: vec3<f32>,
    // The local lights' radiance, LINEAR (the receiver sums `point_light` over its fixtures on
    // `exterior_surface(e)`); filtered like the sun and sky.
    points_l: vec3<f32>,
}

// The shading point of an exterior surface, for the receiver's own local-light loop.
fn exterior_surface(e: Exterior) -> Surface {
    var s: Surface;
    s.albedo = srgb_to_linear(e.albedo_g);
    s.n = e.n;
    s.v = e.v;
    s.alpha = e.alpha;
    s.cavity = e.cavity;
    return s;
}

// The light an exterior surface sends to the eye, LINEAR. The Light.dbc colours stay the source,
// calibrated so the two ends match the old recipe before the gains: a face turned from the sun
// gets the ambient, a sun-facing one the ambient plus the direct as the old sum had it, now
// unclamped. `l` points to the sun, `amb_g` / `sun_g` are the zone's ambient and direct colours
// (the direct already scaled by any per-object band), `gains` the MonkeyFrame `modern` row,
// `moon_dir` / `moon_g` the moon's direction and colour (`moon_g` 0 = no moon). The local lights
// arrive already summed in `e.points_l`; `gains.w` is theirs, applied by the receiver.
fn exterior_light(
    e: Exterior,
    l: vec3<f32>,
    amb_g: vec3<f32>,
    sun_g: vec3<f32>,
    gains: vec4<f32>,
    moon_dir: vec3<f32>,
    moon_g: vec3<f32>,
) -> vec3<f32> {
    let amb_l = srgb_to_linear(amb_g);
    let sun_l = max(srgb_to_linear(amb_g + sun_g) - amb_l, vec3<f32>(0.0)) * gains.x;
    let sky_l = amb_l * gains.y;
    let s = exterior_surface(e);
    let sky = sky_pair(sky_l, sun_l, l.y);
    var lin = direct_light(s, l, sun_l, e.sun_vis) + sky_light(s, sky.up, sky.down);
    lin = lin * e.night_vis;
    if (any(moon_g > vec3<f32>(0.0))) {
        let moon_l = max(srgb_to_linear(amb_g + moon_g) - amb_l, vec3<f32>(0.0));
        lin += direct_light(s, normalize(moon_dir), moon_l, e.moon_vis);
    }
    // The extra light, as the share the old sum gave it.
    let extra_l = max(srgb_to_linear(amb_g + e.extra_g) - amb_l, vec3<f32>(0.0));
    return srgb_to_linear(e.filter_g) * (lin + e.points_l) + s.albedo * extra_l;
}

// ---- Room light (interiors) ----
//
// A room is lit by its fixtures (`point_light` each, cast-shadowed) and by their bounce, the
// fill: light the walls and floor send back, so it comes mostly FROM the fixtures' side. The
// bounce is a hemisphere around the direction to the fixtures, so the normal map shapes it as
// the sky shapes an outdoor surface: a bump facing the lamp catches more of the bounce, one
// facing away less. Under it all a directionless floor (the room's ambient, the daylight that
// comes through doorways, a share of the authored bake).
//
// The fill and the floors are authored as the old room lane's light budget (`interiorAmbient`,
// `interiorFill`, the day and bake floors): sRGB-encoded amounts the old lane multiplied by its
// exposure (2.5 by default) and rolled off with `1 - exp(-x)`. `room_budget_linear` turns one
// into linear light: decoded at the old default exposure, so dim corners (where the rolloff was
// straight) keep their level; with no rolloff, light keeps adding up where it used to flatten,
// and the tone curve rolls it off at the end like everything else.
const ROOM_BUDGET_SCALE: f32 = 2.5;
// The bounce's side-to-side gradient: a face turned to the fixtures gets (1 + this) of the
// fill, one turned away (1 − this), sideways the fill exactly. As the sky's.
const ROOM_FILL_GRADIENT: f32 = 0.5;

fn room_budget_linear(b: vec3<f32>) -> vec3<f32> {
    return srgb_to_linear(b * ROOM_BUDGET_SCALE);
}

// The bounce and the floor on a surface: `fill` the bounce (linear), `dir` the averaged
// direction to the fixtures it comes from (unit when they agree, shorter where they pull apart,
// zero when there are none: then the bounce is even), `floor_l` the directionless floor (linear).
fn room_indirect(s: Surface, fill: vec3<f32>, dir: vec3<f32>, floor_l: vec3<f32>) -> vec3<f32> {
    let len = length(dir);
    let g = ROOM_FILL_GRADIENT * min(len, 1.0);
    let axis = select(s.n, dir / max(len, 1e-6), len > 1e-6);
    return hemi_light(s, axis, fill * (1.0 + g) + floor_l, fill * (1.0 - g) + floor_l);
}
