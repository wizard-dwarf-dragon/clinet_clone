// GFX (auto-exposure): a screen-metered gain, so a dark room reads at its own level instead of at
// the sun's.
//
// Three passes. `cs_histogram` bins the scene's log2 luminance; `cs_resolve` turns that into one
// smoothed exposure; `fs_apply` multiplies the scene by it. The first two are compute over a
// 256-bin histogram (Alex Tardif's shape: one shared bin per thread of a 16x16 group, then one
// atomic add per bin into the global buffer, then a single group reduces it).
//
// THE ENCODING, which is the whole reason this is not the textbook version: the world is drawn in
// the reference's own convention — GAMMA values nominally in 0..1, which `ffx_glow.wgsl`'s combine
// clamps to 1.0 and hands to the present encode. The float target exists so the glow has headroom,
// not because the scene is scene-referred. So metering decodes to linear before taking a
// logarithm (a log-average of gamma bytes is not a photographic average of anything), and the
// apply pass decodes, multiplies and re-encodes, leaving the convention exactly as it found it.

#import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput

struct ExposureParams {
    // x = ceiling on the gain (the tier), y = strength (blend from 1.0 toward the metered gain),
    // z = seconds since the last frame, w = 1 on the first frame after the state buffer appears
    // (snap instead of smoothing, so a capture is reproducible and a zone-in does not fade up).
    lane: vec4<f32>,
    // x = pixels the histogram sampled, yzw unused.
    count: vec4<f32>,
}

struct ExposureState {
    // x = the live gain, read by `fs_apply` and smoothed toward the target here; yzw unused, and
    // kept so the buffer is a round 16 bytes.
    value: vec4<f32>,
}

const BINS: u32 = 256u;
// The metered window, log2 of LINEAR luminance. -12 is far below anything the reference's art
// reaches and +1 is above white, so neither end ever clips a real scene into the guard bins.
const MIN_LOG_LUM: f32 = -12.0;
const MAX_LOG_LUM: f32 = 1.0;
const LOG_LUM_RANGE: f32 = MAX_LOG_LUM - MIN_LOG_LUM;

// The level the gain aims at: the log-average linear luminance of a correct daylight exterior,
// measured on the Elwynn vista this feature was built against (`docs/GRAPHICS.md`). Aiming here is
// what makes the gain land at 1.0 outdoors, so daylight is left exactly as the reference draws it
// and only the dark scenes move.
//
// It is calibrated on the scene THIS PASS SEES, which is not the scene the screenshot shows: the
// FFXGlow combine downstream adds `w·blur²` and clamps, so the finished frame is brighter than
// what is metered here. The vista's finished image log-averages to 0.0931 and the pass's own input
// to 0.060 — a factor of about 1.5 — and calibrating against the former is the first thing that
// went wrong here, aiming the lane 1.5x high and brightening a daylight exterior it was built to
// leave alone. Re-derive it the same way: capture the vista at two tiers, and if both move the
// image by the same amount the gain is below the ceiling and IS the ratio.
const TARGET_LUM: f32 = 0.060;

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let lo = c * 12.92;
    let hi = 1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return select(hi, lo, c <= vec3<f32>(0.0031308));
}

fn luminance(linear_rgb: vec3<f32>) -> f32 {
    return dot(linear_rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// ── Pass 1: the histogram ────────────────────────────────────────────────────────────────────
@group(0) @binding(0) var scene: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> histogram: array<atomic<u32>, 256>;
@group(0) @binding(2) var<uniform> params: ExposureParams;
@group(0) @binding(3) var<storage, read_write> state: ExposureState;

var<workgroup> local_bins: array<atomic<u32>, 256>;

/// Bin 0 is the black guard: everything at or under the window's floor lands there and is excluded
/// from the average, so a letterboxed or mostly-black frame cannot drag the gain to its ceiling.
fn bin_of(lum: f32) -> u32 {
    if lum < exp2(MIN_LOG_LUM) {
        return 0u;
    }
    let t = saturate((log2(lum) - MIN_LOG_LUM) / LOG_LUM_RANGE);
    return u32(t * 254.0 + 1.0);
}

@compute @workgroup_size(16, 16, 1)
fn cs_histogram(
    @builtin(global_invocation_id) gid: vec3<u32>,
    @builtin(local_invocation_index) lid: u32,
) {
    atomicStore(&local_bins[lid], 0u);
    workgroupBarrier();

    // Stride 2 on each axis: a quarter of the pixels, which is far more than a 256-bin histogram
    // needs and a quarter of the bandwidth.
    let size = textureDimensions(scene);
    let coord = gid.xy * 2u;
    if coord.x < size.x && coord.y < size.y {
        let gamma = textureLoad(scene, vec2<i32>(coord), 0).rgb;
        // Clamped as the combine clamps it: a super-white left over for the glow is not part of
        // the picture a player sees, and metering it would darken the room under a lamp flare.
        let lin = srgb_to_linear(clamp(gamma, vec3<f32>(0.0), vec3<f32>(1.0)));
        atomicAdd(&local_bins[bin_of(luminance(lin))], 1u);
    }

    workgroupBarrier();
    let n = atomicLoad(&local_bins[lid]);
    if n > 0u {
        atomicAdd(&histogram[lid], n);
    }
}

// ── Pass 2: the reduce ───────────────────────────────────────────────────────────────────────
var<workgroup> weighted: array<f32, 256>;
var<workgroup> counted: array<f32, 256>;

@compute @workgroup_size(256, 1, 1)
fn cs_resolve(@builtin(local_invocation_index) lid: u32) {
    let n = f32(atomicLoad(&histogram[lid]));
    // Bin 0 is the black guard and carries no level, so it weighs nothing and counts for nothing.
    let live = select(n, 0.0, lid == 0u);
    weighted[lid] = live * f32(lid);
    counted[lid] = live;
    workgroupBarrier();

    // A plain binary reduction over the 256 bins.
    var stride = 128u;
    loop {
        if stride == 0u { break; }
        if lid < stride {
            weighted[lid] += weighted[lid + stride];
            counted[lid] += counted[lid + stride];
        }
        workgroupBarrier();
        stride = stride >> 1u;
    }

    if lid == 0u {
        var gain = 1.0;
        if counted[0] > 0.0 {
            // The mean bin back to a luminance. `- 1.0` undoes `bin_of`'s guard offset.
            let mean_bin = weighted[0] / counted[0];
            let log_lum = (mean_bin - 1.0) / 254.0 * LOG_LUM_RANGE + MIN_LOG_LUM;
            let avg_lum = exp2(log_lum);
            // Only ever brighten. Darkening a correct daylight exterior would move the one look
            // this client is measured against, and no amount of metering is worth that.
            gain = clamp(TARGET_LUM / max(avg_lum, 1e-6), 1.0, max(params.lane.x, 1.0));
            gain = mix(1.0, gain, saturate(params.lane.y));
        }
        // Smoothed in the LOG domain, where a stop is a stop in both directions; a linear lerp
        // would brighten fast and darken slowly for no reason anyone chose.
        let previous = state.value.x;
        if params.lane.w > 0.5 || previous <= 0.0 {
            state.value = vec4<f32>(gain, 0.0, 0.0, 0.0);
        } else {
            // tau = 0.4 s: about six time constants inside the 2.5 s a capture ages for, so an
            // offline shot is the converged value and not a point on a ramp.
            let alpha = 1.0 - exp(-max(params.lane.z, 0.0) / 0.4);
            state.value = vec4<f32>(exp2(mix(log2(previous), log2(gain), alpha)), 0.0, 0.0, 0.0);
        }
    }

    // Cleared here rather than by a separate clear pass: every thread owns exactly one bin, and
    // the next frame's histogram must start empty.
    workgroupBarrier();
    atomicStore(&histogram[lid], 0u);
}

// ── Pass 3: the apply ────────────────────────────────────────────────────────────────────────
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var src_samp: sampler;
@group(0) @binding(2) var<storage, read> gain_state: ExposureState;

@fragment
fn fs_apply(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let texel = textureSample(src, src_samp, in.uv);
    let gain = max(gain_state.value.x, 1.0);
    let lin = srgb_to_linear(clamp(texel.rgb, vec3<f32>(0.0), vec3<f32>(1.0)));

    // Extended Reinhard with its white point AT the gain. Three properties, and every one of them
    // is load-bearing:
    //
    //   * at gain 1 it is the exact identity — `e(1+e)/(1+e) = e` — so a daylight exterior comes
    //     out bit for bit as it went in;
    //   * it maps the white point to white at every gain (`f(gain) == 1`), so it NEVER produces a
    //     value above 1.0;
    //   * it is monotonic, so highlights roll off toward white instead of flattening onto it.
    //
    // The second one is why this is a curve and not a multiply. Everything downstream reads a
    // value above 1.0 as "emissive": `post/bloom.wgsl`'s extract is literally `max(c - 1, 0)`, and
    // FFXGlow squares its blur. A plain gain pushes every ordinary bright surface — a lamp
    // surround, gold trim, a window frame — across that line, so the bloom grows haloes on things
    // that were never emissive, and because the gain drifts with the scene the set of them keeps
    // changing and the haloes FLASH. Measured on the Goldshire inn at the 4x tier: pixels at or
    // above 250/255 went from 0.001% of the frame to 1.549%, while the exterior stayed at 0.338%
    // — which is exactly the "bright flashing edges, interiors only" this replaced.
    let e = lin * gain;
    let toned = e * (vec3<f32>(1.0) + e / vec3<f32>(gain * gain)) / (vec3<f32>(1.0) + e);

    // The HDR headroom passes through UNSCALED. It belongs to whatever was genuinely emissive —
    // it is the bloom's input and the glow's — and how bright the room is has no bearing on it.
    let over = max(texel.rgb - vec3<f32>(1.0), vec3<f32>(0.0));
    return vec4<f32>(linear_to_srgb(toned) + over, texel.a);
}
