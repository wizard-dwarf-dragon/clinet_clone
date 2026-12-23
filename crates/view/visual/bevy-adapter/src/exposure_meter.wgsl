// The exposure meter: how bright the picture's light is, and what the end step multiplies it by
// (docs/architecture/picture-in-light.md). `count` sorts every fourth pixel by brightness into 256
// bins; `settle` turns the bins into one multiplier, smoothed over time. It only ever brightens.

struct Ask {
    // The most it may brighten, and how much of that is used.
    most: f32,
    strength: f32,
    // Seconds since the last frame, and 1 on a meter's first frame (it then starts at its answer).
    seconds: f32,
    first: f32,
}

@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> bins: array<atomic<u32>, 256>;
@group(0) @binding(2) var<uniform> ask: Ask;
// x: the multiplier.
@group(0) @binding(3) var<storage, read_write> metered: vec4<f32>;

// The brightness the bins span, log2 of luminance: from far below anything drawn to well past white.
const DARKEST: f32 = -12.0;
const SPAN: f32 = 16.0;

// The brightness aimed at: the log-average luminance of a daylight view over Elwynn, as this meter
// sees it. Aiming there leaves daylight alone and moves dark scenes only.
const AIM: f32 = 0.060;

var<workgroup> group_bins: array<atomic<u32>, 256>;

// Bin 0 takes what is darker than the span and is left out, so a mostly black picture (a letterbox)
// does not ask for the most there is.
fn bin_of(luminance: f32) -> u32 {
    if (luminance < exp2(DARKEST)) {
        return 0u;
    }
    return u32(saturate((log2(luminance) - DARKEST) / SPAN) * 254.0 + 1.0);
}

@compute @workgroup_size(16, 16, 1)
fn count(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(local_invocation_index) bin: u32,
) {
    atomicStore(&group_bins[bin], 0u);
    workgroupBarrier();
    let at = id.xy * 2u;
    if (all(at < textureDimensions(picture))) {
        let light = max(textureLoad(picture, vec2<i32>(at), 0).rgb, vec3<f32>(0.0));
        atomicAdd(&group_bins[bin_of(dot(light, vec3<f32>(0.2126, 0.7152, 0.0722)))], 1u);
    }
    workgroupBarrier();
    let n = atomicLoad(&group_bins[bin]);
    if (n > 0u) {
        atomicAdd(&bins[bin], n);
    }
}

var<workgroup> weighted: array<f32, 256>;
var<workgroup> counted: array<f32, 256>;

@compute @workgroup_size(256, 1, 1)
fn settle(@builtin(local_invocation_index) bin: u32) {
    let n = select(f32(atomicLoad(&bins[bin])), 0.0, bin == 0u);
    weighted[bin] = n * f32(bin);
    counted[bin] = n;
    workgroupBarrier();
    for (var stride = 128u; stride > 0u; stride = stride >> 1u) {
        if (bin < stride) {
            weighted[bin] += weighted[bin + stride];
            counted[bin] += counted[bin + stride];
        }
        workgroupBarrier();
    }
    if (bin == 0u) {
        var gain = 1.0;
        if (counted[0] > 0.0) {
            let mean = (weighted[0] / counted[0] - 1.0) / 254.0 * SPAN + DARKEST;
            gain = mix(1.0, clamp(AIM / exp2(mean), 1.0, max(ask.most, 1.0)), saturate(ask.strength));
        }
        // Smoothed in stops, so it brightens and darkens at the same pace (0.4 s to get most of the
        // way).
        if (ask.first < 0.5 && metered.x > 0.0) {
            gain = exp2(mix(log2(metered.x), log2(gain), 1.0 - exp(-max(ask.seconds, 0.0) / 0.4)));
        }
        metered = vec4<f32>(gain, 0.0, 0.0, 0.0);
    }
    workgroupBarrier();
    // Each thread empties its own bin for the next frame.
    atomicStore(&bins[bin], 0u);
}
