// MONKEY (ao): depth-only screen-space ambient occlusion for the opaque scene.
// Three fullscreen stages, chosen by shader def:
//   STAGE_AO     half resolution: occlusion from a rotated spiral of depth taps (Alchemy-style
//                cosine term with a range falloff), plus view distance and a bright-pixel mask.
//   STAGE_BLUR   half resolution: 4x4 depth-aware box; the 4x4 Bayer rotation cancels inside it.
//   STAGE_APPLY  full resolution: joint-bilateral upsample, output multiplied into the scene.
// Stored texel: r = occlusion 0..1 (fade applied), g = view distance (SKY_DIST for sky),
// b = bright-pixel protection 0..1, a (MONKEY (followups)) = surface smoothness 0..1 after
// STAGE_AO (0 where both neighbours on an axis jump in depth), 1 - foliage mask after STAGE_BLUR.
//
// GFX (ssilvb): the `GI` def swaps the spiral for a VISIBILITY BITMASK and carries indirect
// COLOUR beside the occlusion, on a second attachment. Only `ao_slice_bitmask` differs; every
// other term here — the normal, the foliage spike, the distance fade, the bright-pixel
// protection, both filters — is shared, which is the whole reason the tier is a branch in this
// file rather than a lane of its own. See the block above `ao_slice_bitmask`.
#import bevy_render::view::View

struct Ao {
    // Radius in yards, darkening strength, sample count, cosine bias.
    params: vec4<f32>,
    // Distance fade start and end in yards, protection luma ramp start and end.
    fade: vec4<f32>,
    // x: debug view (0 off, 1 factor, 2 protection, 3 distance/50, 4 raw occlusion, 5 smoothness,
    // GFX (ssilvb) 6 = the indirect colour alone); y: gain; z: indirect strength; w: the
    // bitmask's assumed occluder thickness in yards (both z and w are GI-only).
    debug: vec4<f32>,
}

const SKY_DIST: f32 = 60000.0;
const PI: f32 = 3.14159265;

#ifdef STAGE_BLUR
@group(0) @binding(0) var raw: texture_2d<f32>;
#ifdef GI
@group(0) @binding(1) var raw_bounce: texture_2d<f32>;
#endif
#else
#ifdef MULTISAMPLED
@group(0) @binding(0) var depth: texture_depth_multisampled_2d;
#else
@group(0) @binding(0) var depth: texture_depth_2d;
#endif
// STAGE_AO: the resolved opaque scene colour. STAGE_APPLY: the blurred half-resolution AO.
@group(0) @binding(1) var source: texture_2d<f32>;
@group(0) @binding(2) var<uniform> view: View;
#endif
@group(0) @binding(3) var<uniform> ao: Ao;
#ifdef GI
#ifdef STAGE_APPLY
@group(0) @binding(4) var blurred_bounce: texture_2d<f32>;
#endif
#endif

#ifndef STAGE_BLUR
// Sample zero, as the water and fog passes read MSAA depth.
fn depth_at(p: vec2<i32>) -> f32 {
    let size = vec2<i32>(textureDimensions(depth));
    return textureLoad(depth, clamp(p, vec2<i32>(0), size - vec2<i32>(1)), 0);
}

fn view_at(p: vec2<i32>, z: f32) -> vec3<f32> {
    let uv = (vec2<f32>(p) + 0.5 - view.viewport.xy) / view.viewport.zw;
    let c = view.view_from_clip * vec4(uv * vec2(2.0, -2.0) + vec2(-1.0, 1.0), z, 1.0);
    return c.xyz / c.w;
}

// Reverse-Z with an infinite far plane: the cleared value 0 is the sky.
fn is_sky(z: f32) -> bool {
    return z <= 1e-7;
}
#endif

#ifdef STAGE_AO
fn bayer4(p: vec2<i32>) -> f32 {
    var m = array<u32, 16>(0u, 8u, 2u, 10u, 12u, 4u, 14u, 6u, 3u, 11u, 1u, 9u, 15u, 7u, 13u, 5u);
    let x = u32(p.x) & 3u;
    let y = u32(p.y) & 3u;
    return f32(m[y * 4u + x]);
}

// A neighbour for the normal; the sky counts as infinitely far so it is never chosen.
fn neighbour(p: vec2<i32>, centre: vec3<f32>) -> vec3<f32> {
    let z = depth_at(p);
    if (is_sky(z)) { return centre + vec3(0.0, 0.0, -1e4); }
    return view_at(p, z);
}

// What one half-res texel carries out of this stage: the packed quartet every later stage reads,
// and (GI only, zero otherwise) the indirect colour gathered at it.
struct AoResult {
    packed: vec4<f32>,
    bounce: vec3<f32>,
}

#ifdef GI
// ── GFX (ssilvb): the visibility bitmask ──────────────────────────────────────────────────────
//
// Classic SSAO sums a cosine term per tap, so two occluders covering the SAME direction are
// counted twice and a cluttered corner over-darkens. A bitmask counts DIRECTIONS instead: each
// slice through the view ray owns a 32-bit word whose bits are angular sectors of the receiver's
// hemisphere, and a tap sets the run of sectors it spans. Overlap is a no-op, because the bit was
// already set. Occlusion is then just the population count.
//
// And that is what makes the colour half nearly free. The bits a tap sets that were NOT already
// set are exactly the share of the hemisphere it is the nearest thing in — i.e. the fraction of
// the receiver's incoming light that this tap, and nothing else, is responsible for. So its own
// pixel colour, weighted by that fraction, IS the one-bounce indirect term. No second trace, no
// probes, no extra passes; the gather rides the loop that was already computing occlusion.
//
// Therrien et al., "Screen Space Indirect Lighting with Visibility Bitmask" (2023).
const SECTORS: u32 = 32u;
// Two slices and eight steps per direction = 32 taps, the same order as the spiral it replaces.
const GI_SLICES: u32 = 2u;
const GI_STEPS: u32 = 8u;

// OR the sector run [lo, hi] — both already normalised across the receiver's hemisphere — into
// the slice's word. A tap whose span rounds to nothing sets nothing, which is what keeps a flat
// floor from occluding itself: a coplanar neighbour lands ON the hemisphere boundary and its
// back face lands outside it, so `saturate` collapses both to the same end and the span is zero.
fn update_sectors(lo: f32, hi: f32, bits: u32) -> u32 {
    let start = min(u32(lo * f32(SECTORS)), SECTORS - 1u);
    let span = min(u32(ceil((hi - lo) * f32(SECTORS))), SECTORS);
    if (span == 0u) { return bits; }
    let run = 0xFFFFFFFFu >> (SECTORS - span);
    return bits | (run << start);
}

struct Gathered {
    occlusion: f32,
    bounce: vec3<f32>,
}

fn ao_slice_bitmask(
    f: vec2<i32>,
    size: vec2<i32>,
    p: vec3<f32>,
    n: vec3<f32>,
    r_px: f32,
    rot: f32,
    jitter: f32,
) -> Gathered {
    // View space has the eye at the origin, so the view ray is just the way back to it.
    let v_dir = normalize(-p);
    let thickness = ao.debug.w;
    var occ_sum = 0.0;
    var bounce = vec3<f32>(0.0);
    for (var s = 0u; s < GI_SLICES; s += 1u) {
        // Slices span half a turn; walking both directions covers the other half. The Bayer
        // rotation already used by the spiral decorrelates the slice angle between texels, and
        // the 4x4 blur below is what averages the pattern back out.
        let phi = (f32(s) + rot / 6.2831853) * (PI / f32(GI_SLICES));
        let omega = vec2<f32>(cos(phi), sin(phi));
        // The SAME direction in view space. Screen +y is view -y (`view_at` flips clip y), so a
        // slice that forgets the flip measures its taps against a mirrored normal and reports
        // roughly half occlusion everywhere — which is what a flat floor at 50% looked like.
        let dir3 = vec3<f32>(omega.x, -omega.y, 0.0);
        let axis = cross(dir3, v_dir);
        let axis_len2 = dot(axis, axis);
        if (axis_len2 < 1e-8) { continue; }
        let axis_n = axis * inverseSqrt(axis_len2);
        let ortho = normalize(dir3 - v_dir * dot(dir3, v_dir));
        // The receiver normal flattened into the slice plane, and its signed angle off the view
        // ray. The hemisphere this slice measures is the half turn centred on that angle.
        let proj_n = n - axis_n * dot(n, axis_n);
        let proj_len = length(proj_n);
        if (proj_len < 1e-5) { continue; }
        let n_angle = sign(dot(ortho, proj_n))
            * acos(clamp(dot(proj_n, v_dir) / proj_len, -1.0, 1.0));

        var bits = 0u;
        for (var side = 0u; side < 2u; side += 1u) {
            let sd = select(-1.0, 1.0, side == 0u);
            for (var k = 0u; k < GI_STEPS; k += 1u) {
                let t = (f32(k) + jitter) / f32(GI_STEPS);
                // Quadratic spacing: taps crowd the centre, where contact shadows live and where
                // a bounce is brightest, and thin out toward the radius.
                let q = f + vec2<i32>(round(omega * (sd * mix(2.0, r_px, t * t))));
                let zq = depth_at(q);
                if (is_sky(zq)) { continue; }
                let delta = view_at(q, zq) - p;
                let dd = dot(delta, delta);
                if (dd < 1e-6) { continue; }
                // The tap's front face, and the back face it would have if every occluder were
                // `thickness` deep. Without the second angle a thin rail would occlude the whole
                // wedge behind it rather than its own slab.
                let back = delta - v_dir * thickness;
                let horizons = acos(clamp(
                    vec2<f32>(dot(delta * inverseSqrt(dd), v_dir), dot(normalize(back), v_dir)),
                    vec2<f32>(-1.0),
                    vec2<f32>(1.0),
                ));
                // Signed into the slice (the tap is on side `sd` by construction), then measured
                // off the normal's own half turn and normalised to 0..1.
                let hn = saturate((sd * horizons - n_angle) / PI + 0.5);
                let before = bits;
                bits = update_sectors(min(hn.x, hn.y), max(hn.x, hn.y), bits);
                let gained = f32(countOneBits(bits & ~before)) / f32(SECTORS);
                if (gained > 0.0) {
                    // Gathered in LINEAR. The scene is stored in the reference's gamma
                    // convention (docs/upstream/GRAPHICS.md, "Post passes are gamma"), and adding gamma
                    // values overstates every mid tone — 0.5 gamma is 0.22 of the light, not
                    // half of it. `c*c` and the `sqrt` on the way out are the gamma-2.0
                    // approximation: cheap, monotone, and exact at both ends.
                    let c = clamp(
                        textureLoad(source, clamp(q, vec2<i32>(0), size - vec2<i32>(1)), 0).rgb,
                        vec3<f32>(0.0),
                        vec3<f32>(1.0),
                    );
                    bounce += c * c * gained;
                }
            }
        }
        occ_sum += f32(countOneBits(bits)) / f32(SECTORS);
    }
    let inv = 1.0 / f32(GI_SLICES);
    return Gathered(saturate(occ_sum * inv), sqrt(bounce * inv));
}
#endif

fn ao_compute(h: vec2<i32>) -> AoResult {
    let f = h * 2;
    let size = vec2<i32>(textureDimensions(source));
    // Protection from the brightest pixel of the 2x2 footprint: lit windows, flames, sunlit sand.
    var bright = 0.0;
    for (var j = 0; j < 4; j += 1) {
        let q = clamp(f + vec2(j & 1, j >> 1u), vec2<i32>(0), size - vec2<i32>(1));
        let c = textureLoad(source, q, 0).rgb;
        bright = max(bright, max(c.r, max(c.g, c.b)));
    }
    let protect = smoothstep(ao.fade.z, ao.fade.w, bright);
    let z = depth_at(f);
    if (is_sky(z)) { return AoResult(vec4(0.0, SKY_DIST, protect, 1.0), vec3<f32>(0.0)); }
    let p = view_at(f, z);
    let dist = -p.z;
    let fade = 1.0 - smoothstep(ao.fade.x, ao.fade.y, dist);
    let radius = ao.params.x;
    let proj = 0.5 * view.viewport.w * view.clip_from_view[1][1];
    let r_px = min(radius * proj / max(dist, 0.01), 0.12 * view.viewport.w);
    if (fade <= 0.0 || r_px < 2.0) { return AoResult(vec4(0.0, dist, protect, 1.0), vec3<f32>(0.0)); }

    // Normal from the flatter neighbour on each axis, so silhouettes do not bend it.
    let pr = neighbour(f + vec2(1, 0), p);
    let pl = neighbour(f - vec2(1, 0), p);
    let pd = neighbour(f + vec2(0, 1), p);
    let pu = neighbour(f - vec2(0, 1), p);
    let dx = select(p - pl, pr - p, abs(pr.z - p.z) < abs(p.z - pl.z));
    let dy = select(p - pu, pd - p, abs(pd.z - p.z) < abs(p.z - pu.z));
    // MONKEY (reviewfix-a): sky on both sides of an axis makes the two steps parallel (a 1-px pole
    // or rope against the sky); normalize(0) would be NaN and bloom would spread it. No AO there.
    let c = cross(dx, dy);
    let l2 = dot(c, c);
    if (l2 < 1e-12) { return AoResult(vec4(0.0, dist, protect, 1.0), vec3<f32>(0.0)); }
    var n = c * inverseSqrt(l2);
    if (dot(n, p) > 0.0) { n = -n; }
    // MONKEY (followups): cutout leaves scatter depth spikes through a canopy, and there the taps
    // are noise. The spike is the smaller of the two one-sided steps two pixels out, capped by the
    // second difference, which is ~0 on any plane (even at grazing angles) and on a silhouette
    // (one side continuous). Contact creases stay smooth, so contact shadows keep full strength.
    // The blur turns the spike DENSITY of its window into the foliage mask.
    let ax = neighbour(f + vec2(2, 0), p).z - p.z;
    let bx = p.z - neighbour(f - vec2(2, 0), p).z;
    let ay = neighbour(f + vec2(0, 2), p).z - p.z;
    let by = p.z - neighbour(f - vec2(0, 2), p).z;
    let spike = max(
        min(min(abs(ax), abs(bx)), abs(ax - bx)),
        min(min(abs(ay), abs(by)), abs(ay - by)),
    );
    let smooth_surface = 1.0 - smoothstep(0.01, 0.04, spike / dist);

    let rot = (bayer4(h) + 0.5) * (6.2831853 / 16.0);
    let jitter = (bayer4(h + vec2(2, 1)) + 0.5) / 16.0;
#ifdef GI
    let gathered = ao_slice_bitmask(f, size, p, n, r_px, rot, jitter);
    let occ = gathered.occlusion * fade;
    // The bounce is scaled BY THE OCCLUSION, which is the one thing that makes this lane sit
    // honestly on top of 1.12's lighting. The reference's ambient term already stands in for
    // indirect light everywhere, so a physically-measured bounce added on top double-counts it:
    // unscaled, it lifted a daylight exterior's median from 85.7 to 101.3 and washed the whole
    // frame. Scaled by `occ`, the lane puts back, in the occluder's own colour, only the share of
    // the ambient the occlusion just took away — an open field gets nothing because nothing was
    // removed there, and a corner gets the colour of the wall that is actually shading it.
    //
    // The bright-pixel mask holds it back too: that marks a texel which is its own light, a flame
    // or a lit window, and piling a bounce onto one is both wrong and invisible, since the
    // combine clamps at 1.0 a few passes later.
    let bounce = gathered.bounce * ao.debug.z * occ * (1.0 - protect);
#else
    let count = u32(ao.params.z);
    let r2 = radius * radius;
    // What clears the bias is stretched back to 0..1, so a raised bias drops shallow creases
    // without weakening a steep contact.
    let over_bias = 1.0 / max(1.0 - ao.params.w, 0.05);
    var sum = 0.0;
    for (var i = 0u; i < count; i += 1u) {
        let t = (f32(i) + jitter) / f32(count);
        let a = f32(i) * 2.3999632 + rot;
        // Linear radius: taps crowd the centre, where contact shadows live.
        let off = vec2(cos(a), sin(a)) * mix(2.0, r_px, t);
        let q = f + vec2<i32>(round(off));
        let zq = depth_at(q);
        if (is_sky(zq)) { continue; }
        let v = view_at(q, zq) - p;
        let vv = dot(v, v);
        let w = saturate(1.0 - vv / r2);
        sum += w * max(0.0, dot(v, n) * inverseSqrt(vv + 1e-6) - ao.params.w) * over_bias;
    }
    let occ = saturate(ao.debug.y * sum / f32(count)) * fade;
    let bounce = vec3<f32>(0.0);
#endif
    return AoResult(vec4(occ, dist, protect, smooth_surface), bounce);
}

#ifdef GI
struct AoTargets {
    @location(0) packed: vec4<f32>,
    @location(1) bounce: vec4<f32>,
}

@fragment
fn ao_main(@builtin(position) frag: vec4<f32>) -> AoTargets {
    let r = ao_compute(vec2<i32>(frag.xy));
    return AoTargets(r.packed, vec4<f32>(r.bounce, 1.0));
}
#else
@fragment
fn ao_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    return ao_compute(vec2<i32>(frag.xy)).packed;
}
#endif
#endif

#ifdef STAGE_BLUR
// The 4x4 depth-aware box, shared by both tiers. `GI` adds the indirect colour to the same
// weights — it is the same signal at the same resolution with the same discontinuities, so
// filtering it twice with two kernels would only make the two disagree at an edge.
struct BlurResult {
    packed: vec4<f32>,
    bounce: vec3<f32>,
}

fn blur_compute(h: vec2<i32>) -> BlurResult {
    let size = vec2<i32>(textureDimensions(raw));
    let c = textureLoad(raw, h, 0);
#ifdef GI
    let c_bounce = textureLoad(raw_bounce, h, 0).rgb;
#else
    let c_bounce = vec3<f32>(0.0);
#endif
    if (c.g >= SKY_DIST) { return BlurResult(c, c_bounce); }
    // MONKEY (followups): foliage = spike density over the window. There the depth test would
    // reject every leaf neighbour and keep the grain, so the tolerance widens and the leftover
    // occlusion is scaled down; a window of smooth surfaces keeps the tight edge and full AO.
    var spikes = 0.0;
    for (var y = -2; y <= 1; y += 1) {
        for (var x = -2; x <= 1; x += 1) {
            spikes += 1.0 - textureLoad(raw, clamp(h + vec2(x, y), vec2<i32>(0), size - vec2<i32>(1)), 0).a;
        }
    }
    let foliage = saturate(spikes / 16.0 * 4.0);
    let tolerance = (0.04 * c.g + 0.05) * (1.0 + 10.0 * foliage);
    var sum = 0.0;
    var bounce = vec3<f32>(0.0);
    var weight = 0.0;
    for (var y = -2; y <= 1; y += 1) {
        for (var x = -2; x <= 1; x += 1) {
            let q = clamp(h + vec2(x, y), vec2<i32>(0), size - vec2<i32>(1));
            let s = textureLoad(raw, q, 0);
            let w = saturate(1.0 - abs(s.g - c.g) / tolerance);
            sum += s.r * w;
#ifdef GI
            bounce += textureLoad(raw_bounce, q, 0).rgb * w;
#endif
            weight += w;
        }
    }
    // Two divides rather than one shared reciprocal: `a / b` and `a * (1.0 / b)` differ in the
    // last ulp, and this value is multiplied into the scene colour that the water lane's
    // depth-march then refines by bisection — where one ulp picks a different step and moves a
    // reflected pixel by 53/255. Tiers 1 and 2 have to come out bit for bit as they did.
    return BlurResult(
        vec4(sum / max(weight, 1e-4) * (1.0 - 0.4 * foliage), c.g, c.b, 1.0 - foliage),
        bounce / max(weight, 1e-4),
    );
}

#ifdef GI
struct BlurTargets {
    @location(0) packed: vec4<f32>,
    @location(1) bounce: vec4<f32>,
}

@fragment
fn blur_main(@builtin(position) frag: vec4<f32>) -> BlurTargets {
    let r = blur_compute(vec2<i32>(frag.xy));
    return BlurTargets(r.packed, vec4<f32>(r.bounce, 1.0));
}
#else
@fragment
fn blur_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    return blur_compute(vec2<i32>(frag.xy)).packed;
}
#endif
#endif

#ifdef STAGE_APPLY
@fragment
fn apply_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let p = vec2<i32>(frag.xy);
    let z = depth_at(p);
    let mode = u32(ao.debug.x);
    if (is_sky(z)) {
        // Sky is magenta in the diagnostic views, so "depth reads as sky" is visible. Outside
        // them the pass must be a no-op there, and the no-op depends on the blend: a multiply
        // leaves white, an add-and-scale leaves "add nothing, keep all of it".
#ifdef GI
        return select(vec4(0.0, 0.0, 0.0, 1.0), vec4(1.0, 0.0, 1.0, 1.0), mode >= 2u);
#else
        return select(vec4(1.0), vec4(1.0, 0.0, 1.0, 1.0), mode >= 2u);
#endif
    }
    let dist = -view_at(p, z).z;
    let size = vec2<i32>(textureDimensions(source));
    let hc = frag.xy * 0.5 - 0.5;
    let base = vec2<i32>(floor(hc));
    let t = hc - floor(hc);
    var occ = 0.0;
    var protect = 0.0;
    var smooth_surface = 0.0;
    var bounce = vec3<f32>(0.0);
    var weight = 0.0;
    for (var j = 0; j < 4; j += 1) {
        let o = vec2(j & 1, j >> 1u);
        let q = clamp(base + o, vec2<i32>(0), size - vec2<i32>(1));
        let s = textureLoad(source, q, 0);
        let b = mix(1.0 - t, t, vec2<f32>(o));
        let w = b.x * b.y / (0.02 + abs(s.g - dist) / dist) + 1e-5;
        occ += s.r * w;
        protect += s.b * w;
        smooth_surface += s.a * w;
#ifdef GI
        bounce += textureLoad(blurred_bounce, q, 0).rgb * w;
#endif
        weight += w;
    }
    occ /= weight;
    protect /= weight;
    if (mode == 2u) { return vec4(protect, protect, protect, 1.0); }
    // Red = positive view distance, green = negative (a sign error), both / 50 yd.
    if (mode == 3u) { return vec4(saturate(dist / 50.0), saturate(-dist / 50.0), 0.0, 1.0); }
    if (mode == 4u) { return vec4(1.0 - occ, 1.0 - occ, 1.0 - occ, 1.0); }
    // MONKEY (followups): 5 = foliage mask (black = treated as foliage).
    if (mode == 5u) { let m = smooth_surface / weight; return vec4(m, m, m, 1.0); }
    let k = 1.0 - ao.params.y * occ * (1.0 - protect);
#ifdef GI
    // GFX (ssilvb): 6 = the indirect colour alone, on black.
    if (mode == 6u) { return vec4(bounce / weight, 1.0); }
    // The lane's own blend is `src.rgb + dst * src.a`: the bounce is ADDED and the visibility
    // multiplies what is already there, in one pass with no copy of the scene and no dual-source
    // blending. That is the only reason this upgrade needed no new pass.
    return vec4(bounce / weight, k);
#else
    if (mode == 6u) { return vec4(0.0, 0.0, 0.0, 1.0); }
    return vec4(k, k, k, 1.0);
#endif
}
#endif
