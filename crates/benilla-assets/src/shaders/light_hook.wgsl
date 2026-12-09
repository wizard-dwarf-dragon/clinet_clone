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

// The sky as a hemisphere: `sky` from above, `ground` from below, picked by the bumped normal for
// the diffuse and by the reflected ray for the specular (Phase 3 replaces this with the real
// surroundings). The crevice term shades both: a groove sees less sky, and reflects less of it.
fn sky_light(s: Surface, sky: vec3<f32>, ground: vec3<f32>) -> vec3<f32> {
    let n_v = max(dot(s.n, s.v), 1e-4);
    let diffuse = mix(ground, sky, 0.5 + 0.5 * s.n.y);
    let r = reflect(-s.v, s.n);
    let env = mix(ground, sky, smoothstep(-0.2, 0.2, r.y));
    let spec = env_brdf(DIELECTRIC_F0, n_v, s.alpha);
    // Specular occlusion follows the crevice term more steeply than the diffuse (Lagarde's
    // approximation, rough surfaces close to the diffuse term).
    let spec_occ = clamp(pow(n_v + s.cavity, exp2(-16.0 * s.alpha - 1.0)) - 1.0 + s.cavity, 0.0, 1.0);
    return s.cavity * s.albedo * (1.0 - spec) * diffuse + spec_occ * spec * env;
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
    // Extra light the old sum added (point lights, night glow, highlight), sRGB-encoded.
    extra_g: vec3<f32>,
}

// The light an exterior surface sends to the eye, LINEAR. The Light.dbc colours stay the source,
// calibrated so the two ends match the old recipe before the gains: a face turned from the sun
// gets the ambient, a sun-facing one the ambient plus the direct as the old sum had it, now
// unclamped. `l` points to the sun, `amb_g` / `sun_g` are the zone's ambient and direct colours
// (the direct already scaled by any per-object band), `gains` the MonkeyFrame `modern` row,
// `moon_dir` / `moon_g` the moon's direction and colour (`moon_g` 0 = no moon).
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
    var s: Surface;
    s.albedo = srgb_to_linear(e.albedo_g);
    s.n = e.n;
    s.v = e.v;
    s.alpha = e.alpha;
    s.cavity = e.cavity;
    let sky = sky_pair(sky_l, sun_l, l.y);
    var lin = direct_light(s, l, sun_l, e.sun_vis) + sky_light(s, sky.up, sky.down);
    lin = lin * e.night_vis;
    if (any(moon_g > vec3<f32>(0.0))) {
        let moon_l = max(srgb_to_linear(amb_g + moon_g) - amb_l, vec3<f32>(0.0));
        lin += direct_light(s, normalize(moon_dir), moon_l, e.moon_vis);
    }
    // The extra light, as the share the old sum gave it (step 4 makes the points real lights).
    let extra_l = max(srgb_to_linear(amb_g + e.extra_g) - amb_l, vec3<f32>(0.0));
    return srgb_to_linear(e.filter_g) * lin + s.albedo * extra_l;
}
