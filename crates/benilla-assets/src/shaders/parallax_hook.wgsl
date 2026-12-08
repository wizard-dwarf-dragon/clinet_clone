#define_import_path benilla::parallax_hook

// GFX (parallax): parallax occlusion mapping, the ONE place it is computed (the `wet_hook.wgsl`
// pattern). The receivers (terrain, static_gx, wow_model) build a ray with `parallax_ray` from their
// screen-derivative frame and the MonkeyFrame's `relief` row (z = full depth in yd, 0 = off;
// w = the distance in yd it is gone by), then `parallax_march` it through a texture array's depth
// channel and sample everything at the UV it returns. Terrain keeps depth in its normal array's
// blue and marches its two heaviest layers; static_gx keeps it in the normal maps' alpha and marches
// one layer; wow_model marches its one normal map's alpha (the `_flat` variants). Identifiers
// carry no trailing digits (naga_oil's import mangling trips on them).

// The march's hard cap on steps (the loop bound); a ray asks for at most this many.
const PARALLAX_MAX_STEPS: i32 = 64;
// The fewest linear steps a march takes, however few texels its ray crosses: the depth axis needs
// a few even where the UV barely moves (looking straight on).
const PARALLAX_MIN_STEPS: f32 = 8.0;
// The refinement after the linear march: this many root-finding steps (Illinois-variant regula
// falsi, kept bracketed) between the last sample above the relief and the first below it.
const PARALLAX_REFINE_STEPS: i32 = 4;
// GFX (parallax self-shadow): the most steps the march toward the sun takes, and the fewest.
const PARALLAX_SHADOW_MAX_STEPS: i32 = 16;
const PARALLAX_SHADOW_MIN_STEPS: f32 = 4.0;
// How sharply a blocker darkens: its height above the sun ray (depth units, 0..1) times this,
// weighed down the farther along the ray it stands, is the shade (1 = full shade).
const PARALLAX_SHADOW_SOFTNESS: f32 = 8.0;
// GFX (depth occlusion): the darkening at full strength of a point this far below its surroundings.
const PARALLAX_OCCLUSION_MAX: f32 = 0.6;
// The surroundings: the depth map's mip with about this many texels across its longer side, read
// bilinearly (a 256 map averages blocks of 8 texels, a 1024 map blocks of 32: the same share of
// the picture, so a groove reads against the stones around it whatever the resolution).
const PARALLAX_OCCLUSION_GRID: f32 = 32.0;
// How far below its surroundings (depth units) a point reaches full darkening: 1 / this.
const PARALLAX_OCCLUSION_GAIN: f32 = 2.0;
// GFX (height blend): a layer's blend score is its splat weight plus this much of its height.
// Shared by the terrain's colour blend and its march, so the relief is the surface that is drawn.
const HEIGHT_BLEND_LIFT: f32 = 0.6;
// The ground's yards per texture repeat (a 33.33 yd chunk tiles its layers 8 times): the scale
// `relief.z` was chosen at. A texture spread smaller gets proportionally less depth (a small
// prop's stones sink less than the ground's), but never more: a low-resolution texture stretched
// over yards of stone (Ironforge's forges) smeared into streaks at extra depth.
const PARALLAX_REF_YD_PER_UV: f32 = 33.3333 / 8.0;

// The march's per-fragment set-up. `steps` is 0 when there is nothing to march (off, faded out,
// or a degenerate frame): the caller then keeps its UV.
struct ParallaxRay {
    // The UV drift from the surface down to full depth.
    shift: vec2<f32>,
    steps: f32,
    // The distance and grazing fade (0..1) the depth carries: self-shadow and occlusion take it
    // too, so they leave with the relief instead of popping where the march stops.
    fade: f32,
    // GFX (parallax self-shadow): the UV drift rising from full depth to the surface toward the
    // sun; `sun_on` is 0 where the face looks away from the sun (its lighting is dark already).
    sun: vec2<f32>,
    sun_on: f32,
}

// Where the view ray met the relief: the UV to sample, and how deep it is (0 top, 1 deepest).
struct ParallaxHit {
    uv: vec2<f32>,
    depth: f32,
}

// The ray for a fragment at `cam_off` (its offset from the camera, world orientation) with the
// screen derivatives `dpx`/`dpy` of that offset and `duvx`/`duvy` of its UV, on a surface of
// normal `n`. The UV gradients over the surface are solved exactly (`grad_u · dp = du`), so the
// depth is in yards whatever a texture's tiling. Depth fades with distance (from 40 % of
// `relief.w` to `relief.w`) and, by the receiver's `graze` (x: the view-surface cosine where it is
// gone, y: where it is whole), at grazing angles. `steps` is the receiver's cap, `max_steps` (at
// most `PARALLAX_MAX_STEPS`); the march picks the count under it from the texels the ray crosses.
// `l` is the unit direction toward the sun, for the self-shadow.
fn parallax_ray(
    cam_off: vec3<f32>,
    dpx: vec3<f32>,
    dpy: vec3<f32>,
    duvx: vec2<f32>,
    duvy: vec2<f32>,
    n: vec3<f32>,
    relief: vec4<f32>,
    graze: vec2<f32>,
    max_steps: f32,
    l: vec3<f32>,
) -> ParallaxRay {
    var r: ParallaxRay;
    r.shift = vec2<f32>(0.0);
    r.steps = 0.0;
    r.fade = 0.0;
    r.sun = vec2<f32>(0.0);
    r.sun_on = 0.0;
    let dist = length(cam_off);
    let v = -cam_off / max(dist, 1.0e-6); // to the eye
    let ndv = dot(n, v);
    let fade = (1.0 - smoothstep(relief.w * 0.4, relief.w, dist))
        * smoothstep(graze.x, graze.y, ndv);
    let dpy_perp = cross(dpy, n);
    let dpx_perp = cross(n, dpx);
    let det = dot(dpx, dpy_perp);
    if (relief.z <= 0.0 || fade <= 0.0 || abs(det) < 1.0e-30) {
        return r;
    }
    let grad_u = (dpy_perp * duvx.x + dpx_perp * duvy.x) / det;
    let grad_v = (dpy_perp * duvx.y + dpx_perp * duvy.y) / det;
    // Texture-relative depth: yards per UV from the gradients' lengths (UV per yard).
    let uv_per_yd = sqrt(length(grad_u) * length(grad_v));
    if (uv_per_yd <= 1.0e-12) {
        return r;
    }
    let scale = clamp((1.0 / uv_per_yd) / PARALLAX_REF_YD_PER_UV, 0.0, 1.0);
    // A point `d` yd deep along the ray lies `d / ndv` back along `v`.
    let full = relief.z * scale * fade;
    r.shift = -vec2<f32>(dot(grad_u, v), dot(grad_v, v)) * (full / ndv);
    r.steps = max(min(max_steps, f32(PARALLAX_MAX_STEPS)), PARALLAX_MIN_STEPS);
    r.fade = fade;
    // Rising `d` toward the sun travels `d / ndl` along `l`. A sun this low (cosine 0.05) would
    // slide the ray across the whole texture: such a face is nearly unlit anyway.
    let ndl = dot(n, l);
    if (ndl > 0.05) {
        r.sun = vec2<f32>(dot(grad_u, l), dot(grad_v, l)) * (full / ndl);
        r.sun_on = 1.0;
    }
    return r;
}

// The depth (0 top, 1 deepest) at `uv`, the channel picked by `mask`: layer `la`'s alone when
// `w.y` is 0, else layers `la` and `lb` mixed by their splat weights `w`. With `blend.x` > 0 (the
// terrain's `relief.x`, `blend.y` its softness) the mix is height-blended as the terrain's colour
// is (`HEIGHT_BLEND_LIFT`; the blend height is the texel's alpha), so the ray meets the layer that
// shows: rock poking through snow carries rock's relief. Only these two layers compete here, where
// the colour weighs all four. Explicit gradients, so it may run in the march's non-uniform loop.
fn parallax_depth(
    tex: texture_2d_array<f32>,
    samp: sampler,
    uv: vec2<f32>,
    la: i32,
    lb: i32,
    w: vec2<f32>,
    blend: vec2<f32>,
    mask: vec4<f32>,
    gx: vec2<f32>,
    gy: vec2<f32>,
) -> f32 {
    let ta = textureSampleGrad(tex, samp, uv, la, gx, gy);
    if (w.y <= 0.0) {
        return dot(ta, mask);
    }
    let tb = textureSampleGrad(tex, samp, uv, lb, gx, gy);
    var share = w.y / max(w.x + w.y, 1.0e-5);
    if (blend.x > 0.0) {
        let score = w + HEIGHT_BLEND_LIFT * vec2<f32>(ta.w, tb.w);
        let top = max(score.x, score.y) - max(blend.y, 0.005);
        let b = max(score - vec2<f32>(top), vec2<f32>(0.0)) * min(w * 20.0, vec2<f32>(1.0));
        let total = b.x + b.y;
        if (total > 1.0e-5) {
            share = mix(share, b.y / total, min(blend.x, 1.0));
        }
    }
    return mix(dot(ta, mask), dot(tb, mask), share);
}

// March `ray` from `uv` into the depth field and return the UV where it first meets the relief.
// The linear march takes one step per texel the ray crosses at the mip it samples (between
// `PARALLAX_MIN_STEPS` and the ray's cap), so a sharp texture seen at a slant does not skip thin
// ridges and a blurry one does not over-march. The crossing it brackets is then refined
// (`PARALLAX_REFINE_STEPS`), which removes the sliced look of deep relief at steep angles. `gx`/`gy`
// are the UNSHIFTED footprint's gradients, so mip selection does not jump at the relief's edges.
fn parallax_march(
    tex: texture_2d_array<f32>,
    samp: sampler,
    uv: vec2<f32>,
    la: i32,
    lb: i32,
    w: vec2<f32>,
    blend: vec2<f32>,
    mask: vec4<f32>,
    gx: vec2<f32>,
    gy: vec2<f32>,
    ray: ParallaxRay,
) -> ParallaxHit {
    var hit: ParallaxHit;
    hit.uv = uv;
    hit.depth = 0.0;
    if (ray.steps <= 0.0) {
        return hit;
    }
    let step_depth = 1.0 / parallax_linear_steps(ray, vec2<f32>(textureDimensions(tex).xy), gx, gy);
    // The ray at depth `t` reads `uv + ray.shift * t`.
    var depth = 0.0;
    var d = parallax_depth(tex, samp, uv, la, lb, w, blend, mask, gx, gy);
    var prev_d = d;
    // The ray reaches depth 1 by `steps`, where every texel is above it: the loop always ends there.
    for (var i = 0; i < PARALLAX_MAX_STEPS; i++) {
        if (depth >= d) {
            break;
        }
        prev_d = d;
        depth += step_depth;
        d = parallax_depth(tex, samp, uv + ray.shift * depth, la, lb, w, blend, mask, gx, gy);
    }
    if (depth <= 0.0) {
        return hit;
    }
    var b = parallax_bracket(depth, step_depth, prev_d, d);
    for (var k = 0; k < PARALLAX_REFINE_STEPS; k++) {
        let t = parallax_bracket_t(b);
        let ft = parallax_depth(tex, samp, uv + ray.shift * t, la, lb, w, blend, mask, gx, gy) - t;
        b = parallax_bracket_take(b, t, ft);
    }
    return parallax_hit_at(uv, ray, b);
}

// `parallax_march` for a single texture whose ALPHA is the depth (the model path's normal maps):
// the same linear march, refinement and step count, one fetch per sample.
fn parallax_march_flat(
    tex: texture_2d<f32>,
    samp: sampler,
    uv: vec2<f32>,
    gx: vec2<f32>,
    gy: vec2<f32>,
    ray: ParallaxRay,
) -> ParallaxHit {
    var hit: ParallaxHit;
    hit.uv = uv;
    hit.depth = 0.0;
    if (ray.steps <= 0.0) {
        return hit;
    }
    let step_depth = 1.0 / parallax_linear_steps(ray, vec2<f32>(textureDimensions(tex).xy), gx, gy);
    var depth = 0.0;
    var d = textureSampleGrad(tex, samp, uv, gx, gy).a;
    var prev_d = d;
    for (var i = 0; i < PARALLAX_MAX_STEPS; i++) {
        if (depth >= d) {
            break;
        }
        prev_d = d;
        depth += step_depth;
        d = textureSampleGrad(tex, samp, uv + ray.shift * depth, gx, gy).a;
    }
    if (depth <= 0.0) {
        return hit;
    }
    var b = parallax_bracket(depth, step_depth, prev_d, d);
    for (var k = 0; k < PARALLAX_REFINE_STEPS; k++) {
        let t = parallax_bracket_t(b);
        let ft = textureSampleGrad(tex, samp, uv + ray.shift * t, gx, gy).a - t;
        b = parallax_bracket_take(b, t, ft);
    }
    return parallax_hit_at(uv, ray, b);
}

// The linear march's step count: one per texel the ray's shift crosses, over the footprint's
// texels per pixel (the mip it reads), between `PARALLAX_MIN_STEPS` and the ray's cap. Not
// rounded: a whole-number count would jump between neighbouring pixels and band the relief.
fn parallax_linear_steps(ray: ParallaxRay, dims: vec2<f32>, gx: vec2<f32>, gy: vec2<f32>) -> f32 {
    let foot = parallax_footprint(dims, gx, gy);
    return clamp(length(ray.shift * dims) / foot, PARALLAX_MIN_STEPS, ray.steps);
}

// The refinement's bracket around the crossing. The gap (texel depth minus ray depth) is positive
// above the relief, at most 0 below it: `f_lo` at `lo` (the last step above), `f_hi` at `hi`.
// `side` remembers which end moved last (the Illinois halving).
struct ParallaxBracket {
    lo: f32,
    f_lo: f32,
    hi: f32,
    f_hi: f32,
    side: i32,
}

// The bracket a linear march ends with: it stopped at `depth` (texel `d`), one step past `prev_d`.
fn parallax_bracket(depth: f32, step_depth: f32, prev_d: f32, d: f32) -> ParallaxBracket {
    let lo = depth - step_depth;
    return ParallaxBracket(lo, prev_d - lo, depth, d - depth, 0);
}

// The regula-falsi point inside the bracket.
fn parallax_bracket_t(b: ParallaxBracket) -> f32 {
    return b.lo + (b.hi - b.lo) * b.f_lo / max(b.f_lo - b.f_hi, 1.0e-6);
}

// The bracket after sampling the gap `ft` at `t`: that end moves; the other end's gap halves when
// the same end moved twice in a row (Illinois), so the bracket keeps shrinking from both sides.
fn parallax_bracket_take(b: ParallaxBracket, t: f32, ft: f32) -> ParallaxBracket {
    var r = b;
    if (ft > 0.0) {
        r.lo = t;
        r.f_lo = ft;
        if (b.side == 1) {
            r.f_hi *= 0.5;
        }
        r.side = 1;
    } else {
        r.hi = t;
        r.f_hi = ft;
        if (b.side == -1) {
            r.f_lo *= 0.5;
        }
        r.side = -1;
    }
    return r;
}

// The hit at the refined bracket's final point.
fn parallax_hit_at(uv: vec2<f32>, ray: ParallaxRay, b: ParallaxBracket) -> ParallaxHit {
    let t = clamp(parallax_bracket_t(b), 0.0, 1.0);
    var hit: ParallaxHit;
    hit.uv = uv + ray.shift * t;
    hit.depth = t;
    return hit;
}

// The footprint's texels per pixel at the mip a fetch reads (the finer axis, as an anisotropic
// fetch resolves it), at least 1.
fn parallax_footprint(dims: vec2<f32>, gx: vec2<f32>, gy: vec2<f32>) -> f32 {
    return max(min(length(gx * dims), length(gy * dims)), 1.0);
}

// GFX (parallax self-shadow): how much sun reaches the hit (1 = all, 0 = none, at `strength` 1).
// From the hit, a ray rises toward the sun through the same depth field; wherever the relief
// stands above it, that blocker shades the hit, the more the higher it stands and the nearer it
// is (soft shadows, Tatarchuk 2006). One step per texel crossed, `PARALLAX_SHADOW_MIN_STEPS` to
// `PARALLAX_SHADOW_MAX_STEPS`. Returns 1 with the feature off, off the relief, or facing away from
// the sun.
fn parallax_self_shadow(
    tex: texture_2d_array<f32>,
    samp: sampler,
    hit: ParallaxHit,
    la: i32,
    lb: i32,
    w: vec2<f32>,
    blend: vec2<f32>,
    mask: vec4<f32>,
    gx: vec2<f32>,
    gy: vec2<f32>,
    ray: ParallaxRay,
    strength: f32,
) -> f32 {
    if (strength <= 0.0 || ray.sun_on <= 0.0 || hit.depth <= 1.0e-3) {
        return 1.0;
    }
    let rise = hit.depth / parallax_shadow_steps(ray, hit, vec2<f32>(textureDimensions(tex).xy), gx, gy);
    var shade = 0.0;
    for (var i = 1; i <= PARALLAX_SHADOW_MAX_STEPS; i++) {
        let up = rise * f32(i);
        if (up > hit.depth) {
            break;
        }
        let d = parallax_depth(tex, samp, hit.uv + ray.sun * up, la, lb, w, blend, mask, gx, gy);
        shade = max(shade, parallax_blocker(hit, up, d));
    }
    return 1.0 - clamp(shade, 0.0, 1.0) * strength * ray.fade;
}

// `parallax_self_shadow` for a single texture whose ALPHA is the depth (the model path).
fn parallax_self_shadow_flat(
    tex: texture_2d<f32>,
    samp: sampler,
    hit: ParallaxHit,
    gx: vec2<f32>,
    gy: vec2<f32>,
    ray: ParallaxRay,
    strength: f32,
) -> f32 {
    if (strength <= 0.0 || ray.sun_on <= 0.0 || hit.depth <= 1.0e-3) {
        return 1.0;
    }
    let rise = hit.depth / parallax_shadow_steps(ray, hit, vec2<f32>(textureDimensions(tex).xy), gx, gy);
    var shade = 0.0;
    for (var i = 1; i <= PARALLAX_SHADOW_MAX_STEPS; i++) {
        let up = rise * f32(i);
        if (up > hit.depth) {
            break;
        }
        let d = textureSampleGrad(tex, samp, hit.uv + ray.sun * up, gx, gy).a;
        shade = max(shade, parallax_blocker(hit, up, d));
    }
    return 1.0 - clamp(shade, 0.0, 1.0) * strength * ray.fade;
}

// The sun march's step count: one per texel crossed, `PARALLAX_SHADOW_MIN_STEPS` to
// `PARALLAX_SHADOW_MAX_STEPS`.
fn parallax_shadow_steps(ray: ParallaxRay, hit: ParallaxHit, dims: vec2<f32>, gx: vec2<f32>, gy: vec2<f32>) -> f32 {
    let crossed = length(ray.sun * hit.depth * dims) / parallax_footprint(dims, gx, gy);
    return clamp(crossed, PARALLAX_SHADOW_MIN_STEPS, f32(PARALLAX_SHADOW_MAX_STEPS));
}

// One sun-march sample's shade: the relief `d` standing above the ray, `up` along it from the
// hit, weighed down the farther it stands.
fn parallax_blocker(hit: ParallaxHit, up: f32, d: f32) -> f32 {
    let ray_depth = hit.depth - up;
    let near = 1.0 - up / hit.depth;
    return (ray_depth - d) * PARALLAX_SHADOW_SOFTNESS * near;
}

// GFX (interior relief): how much a directionless light (a room's fill glow) brightens or dims
// where the normal map tilts the surface toward or away from the fixture it comes from, `l` (unit,
// toward the fixture): 1 + `strength` × (N·l − N_flat·l), never below 0. A flat map (N = N_flat)
// is exactly 1, and the map's tilts average out to the flat surface, so the light's overall level
// stays and only the detail catches it. A difference, not a ratio: no blow-up on a surface that
// faces away from the fixture. `strength` 0 or a zero `l` (no fixture) is exactly 1.
fn relief_tilt(n: vec3<f32>, n_flat: vec3<f32>, l: vec3<f32>, strength: f32) -> f32 {
    return max(1.0 + strength * (dot(n, l) - dot(n_flat, l)), 0.0);
}

// GFX (depth occlusion): darken by how far the hit lies below its surroundings (1 = untouched),
// a cheap stand-in for the grooves' lost light. `local` is the surroundings' depth at the hit
// (`parallax_local_depth`): a broad low area (a lawn whose map sits deep everywhere) is level
// with its surroundings and keeps its light; only what sinks below its neighbours darkens.
// `strength` 0 is exactly 1.
fn parallax_occlusion(hit: ParallaxHit, ray: ParallaxRay, local: f32, strength: f32) -> f32 {
    let below = clamp((hit.depth - local) * PARALLAX_OCCLUSION_GAIN, 0.0, 1.0);
    return 1.0 - PARALLAX_OCCLUSION_MAX * strength * below * ray.fade;
}

// The gradients that make a fetch read the surroundings' mip (`PARALLAX_OCCLUSION_GRID`) of a
// texture of `dims`; x = the u gradient's length, y = the v gradient's.
fn parallax_local_grad(dims: vec2<f32>) -> vec2<f32> {
    let texels = max(max(dims.x, dims.y) / PARALLAX_OCCLUSION_GRID, 1.0);
    return texels / dims;
}

// The surroundings' depth at `uv` for `parallax_occlusion`, the layers mixed as the march mixes them.
fn parallax_local_depth(
    tex: texture_2d_array<f32>,
    samp: sampler,
    uv: vec2<f32>,
    la: i32,
    lb: i32,
    w: vec2<f32>,
    blend: vec2<f32>,
    mask: vec4<f32>,
) -> f32 {
    let g = parallax_local_grad(vec2<f32>(textureDimensions(tex).xy));
    return parallax_depth(
        tex, samp, uv, la, lb, w, blend, mask, vec2<f32>(g.x, 0.0), vec2<f32>(0.0, g.y),
    );
}

// `parallax_local_depth` for a single texture whose ALPHA is the depth (the model path).
fn parallax_local_depth_flat(tex: texture_2d<f32>, samp: sampler, uv: vec2<f32>) -> f32 {
    let g = parallax_local_grad(vec2<f32>(textureDimensions(tex).xy));
    return textureSampleGrad(tex, samp, uv, vec2<f32>(g.x, 0.0), vec2<f32>(0.0, g.y)).a;
}
