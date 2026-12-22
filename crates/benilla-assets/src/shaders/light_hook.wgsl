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
// The sky's top-to-bottom gradient around the sky light: a face turned sideways gets the sky light
// exactly, an upward one (1 + this) of it, a downward one (1 − this) of it plus the lit ground's
// bounce. 0.3 measured too weak a shaded side in game with a plain sky/ground split (Ashenvale,
// 2026-12-10): the sun did all the shaping.
const SKY_GRADIENT: f32 = 0.5;
// The ground's albedo for the bounce: what a downward face sees of a ground the sun or moon lights.
const GROUND_BOUNCE: f32 = 0.2;

// The sRGB transfer, extended past 1.0 on its power segment, both ways.
fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3<f32>(0.0));
    return select(pow((x + 0.055) / 1.055, vec3<f32>(2.4)), x / 12.92, x <= vec3<f32>(0.04045));
}

fn linear_to_srgb_ext(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3<f32>(0.0));
    return select(1.055 * pow(x, vec3<f32>(1.0 / 2.4)) - 0.055, x * 12.92, x <= vec3<f32>(0.0031308));
}

// The light an emissive (unlit) surface sends to the eye, LINEAR: its authored colour itself
// (texel x tint, sRGB-encoded), with no scene light on it. The one seam for glowing surfaces:
// step E makes the brightest of them light their surroundings.
fn emitted(colour_g: vec3<f32>) -> vec3<f32> {
    return srgb_to_linear(colour_g);
}

// A body in the sky as a light: the unit direction toward it and the light it sends (linear,
// after the air; 0 while it is below the horizon). `scene::sun()` and `scene::moon()` answer it.
struct Directional {
    to: vec3<f32>,
    colour: vec3<f32>,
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

// The light from above (`up`) and from below (`down`) for a sky light `sky` (linear) over a ground
// that the sky's bodies light with `ground` (the light a flat, open ground receives from them).
struct SkyPair {
    up: vec3<f32>,
    down: vec3<f32>,
}

fn sky_pair(sky: vec3<f32>, ground: vec3<f32>) -> SkyPair {
    var p: SkyPair;
    p.up = sky * (1.0 + SKY_GRADIENT);
    p.down = sky * (1.0 - SKY_GRADIENT) + ground * GROUND_BOUNCE;
    return p;
}

// The light a body sends onto a flat, open ground: its light times its height's sine.
fn on_ground(b: Directional) -> vec3<f32> {
    return b.colour * max(b.to.y, 0.0);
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

// A fixture's table colour (an sRGB hue at peak 1, times its intensity and the dials) as linear
// light of the same hue. The intensity is a plain multiplier at every level: decoding a dimmed
// fixture as if its dimness were sRGB-encoded took `interiorGain 0.2` to 0.033 and left every
// ordinary room light (a lantern, a wall sconce) lighting almost nothing, while only the hottest
// (a forge brazier, packed above 1) kept its pool.
fn point_color_linear(c: vec3<f32>) -> vec3<f32> {
    let m = max(c.r, max(c.g, c.b));
    if (m <= 0.0) {
        return vec3<f32>(0.0);
    }
    return srgb_to_linear(c / m) * m;
}

// The same fixture as the air sees it: its intensity, linear. `C · POINT_GAIN / d²` is what a white
// facing surface sends back, so the light arriving there is π times that. Air of extinction `σ` a
// yard sends `σ · phase · point_intensity / d²` a yard toward the eye.
fn point_intensity(c: vec3<f32>) -> vec3<f32> {
    return PI * POINT_GAIN * point_color_linear(c);
}

// Light added in front of the picture (which stores the sRGB encoding): light to light, linear.
// How bright the sum looks is `post/tone`'s to say, for the haze and what is behind it together.
fn add_light(picture_g: vec3<f32>, light: vec3<f32>) -> vec3<f32> {
    return linear_to_srgb_ext(srgb_to_linear(picture_g) + light);
}

// The light a fixture delivers at squared distance `d2` (yd²), reach `range` (yd), before N·L:
// inverse square with a soft core, times a window that reaches exactly 0 at `range` with a zero
// slope there (Karis), so a light leaving the table never pops.
fn point_atten(d2: f32, range: f32) -> f32 {
    let q = d2 / max(range * range, 1e-4);
    let w = clamp(1.0 - q * q, 0.0, 1.0);
    return POINT_GAIN * w * w / (d2 + POINT_CORE_YD * POINT_CORE_YD);
}

// Below this much unshadowed light (linear, well under one 8-bit code even in a dark room) a
// receiver skips the light's visibility lookup: the shadow can only take away less than this.
const POINT_SKIP_EPS: f32 = 1e-4;

// How much of light `c` (linear, gains applied) lands on normal `n` from `to_light` (`d2` its
// squared length), before shadow: what decides whether its visibility is worth asking. 0 past
// the reach and on a surface facing away.
fn point_lands(n: vec3<f32>, to_light: vec3<f32>, d2: f32, range: f32, c: vec3<f32>) -> f32 {
    return point_atten(d2, range) * max(dot(n, to_light), 0.0) * inverseSqrt(max(d2, 1e-8))
        * max(c.r, max(c.g, c.b));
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

// The share of the sky an indoor surface sees until real sky occlusion exists (GI, step C): a
// room is lit by the sun where its shadow map lets it in, by every light in reach, and by this
// small constant fill standing in for the light that comes through its openings. One law
// indoors and out; this constant is the only thing "indoor" changes, and GI replaces it.
const INDOOR_SKY_VIS: f32 = 0.15;

// One surface as a receiver hands it over: its sRGB-encoded inputs (the zone lights are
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
    // Visibility of each body: how much of the sun and of the moon reaches the point (the shadow
    // map's answer for the body it holds, times the relief's own self-shadow where it is marched).
    sun_vis: f32,
    moon_vis: f32,
    // How much of the sky the point sees (1 = open sky). The GI seam: until the indirect pass
    // (step C) measures it whole, an authored indoor surface takes `INDOOR_SKY_VIS`, everything else 1,
    // times what stands near the point leaves of it (`scene::sky_visibility`).
    sky_vis: f32,
    // The local lights' radiance, LINEAR (the receiver sums `point_light` over its fixtures on
    // `exterior_surface(e)`); filtered like the sun and sky.
    points_l: vec3<f32>,
}

// The shading point of a surface, for the receiver's own local-light loop.
fn exterior_surface(e: Exterior) -> Surface {
    var s: Surface;
    s.albedo = srgb_to_linear(e.albedo_g);
    s.n = e.n;
    s.v = e.v;
    s.alpha = e.alpha;
    s.cavity = e.cavity;
    return s;
}

// The light a surface sends to the eye, LINEAR, indoors and out: THE one law. The sun and the
// moon are the same kind of light (`direct_light`, each with its own visibility), the sky is a
// hemisphere around the sky light with the ground's bounce of both bodies below it, and the local
// lights arrive already summed in `e.points_l`. Every input is linear. `gains` is the MonkeyFrame
// `modern` row: `x` scales both bodies, `y` the sky; `w` is the local lights', applied by
// `scene::points`. Receivers reach this through `scene::light_surface`.
fn exterior_light(
    e: Exterior,
    sun: Directional,
    moon: Directional,
    sky: vec3<f32>,
    gains: vec4<f32>,
) -> vec3<f32> {
    let s = exterior_surface(e);
    let sun_l = sun.colour * gains.x;
    let moon_l = moon.colour * gains.x;
    let pair = sky_pair(sky * gains.y, (on_ground(sun) + on_ground(moon)) * gains.x);
    let lin = direct_light(s, sun.to, sun_l, e.sun_vis)
        + direct_light(s, moon.to, moon_l, e.moon_vis)
        + sky_light(s, pair.up, pair.down) * e.sky_vis;
    return srgb_to_linear(e.filter_g) * (lin + e.points_l);
}
