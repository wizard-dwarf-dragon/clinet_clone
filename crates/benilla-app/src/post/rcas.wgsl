// GFX (sharpening): RCAS, AMD FidelityFX's Robust Contrast-Adaptive Sharpening, taken on its own.
//
// RCAS is the second half of FSR 1.0 and the only half that needs none of the first: it does not
// resample, so it wants no motion vectors, no jitter and no history. One 5-tap cross per pixel:
//
//        b
//      d e f          out = (lobe·(b+d+f+h) + e) / (4·lobe + 1)
//        h
//
// What makes it "robust" is that `lobe` is not a constant. It is the widest negative lobe that
// cannot push `out` outside the ring's own range, solved per channel from the ring's min and max
// against a peak of 1.0, then taken as the most conservative of the three. A flat region gets no
// sharpening, a hard edge gets the most the signal can carry, and nothing rings, which is the
// failure every fixed unsharp mask has.

#import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput

@group(0) @binding(0) var scene: texture_2d<f32>;
struct Rcas {
    // x = the attenuation, FSR's own `con.x` (`exp2(-stops)`, 1.0 being its maximum); yzw unused.
    params: vec4<f32>,
}
@group(0) @binding(1) var<uniform> rcas: Rcas;

// FSR's `FSR_RCAS_LIMIT`, `0.25 - 1/16`: the widest lobe it will use at all. The resolve divides
// by `4·lobe + 1`, which at -0.25 is zero; the extra sixteenth is the guard band.
const RCAS_LIMIT: f32 = 0.1875;

// Every read saturates, as the FFXGlow combine's own scene read does one pass later
// (`sg = clamp(scene.rgb, 0, 1)`) — the float target does not clamp for us, and the ring's
// limiter is solved against a peak of 1.0, so a super-white tap would invert `hit_max`'s sign.
// Nothing is lost by clamping here: the glow's blur chain was built upstream of this pass, from
// the unclamped image, and is already in its own texture.
fn tap(p: vec2<i32>, size: vec2<i32>) -> vec3<f32> {
    let texel = textureLoad(scene, clamp(p, vec2<i32>(0), size - vec2<i32>(1)), 0);
    return clamp(texel.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
}

@fragment
fn fs_sharpen(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let p = vec2<i32>(in.position.xy);
    let size = vec2<i32>(textureDimensions(scene));
    // Scene alpha passes through untouched: the combine reads it for the create booth's
    // transparent clear, and a sharpened coverage value would fringe the cut-out.
    let centre = textureLoad(scene, clamp(p, vec2<i32>(0), size - vec2<i32>(1)), 0);
    let e = clamp(centre.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    let b = tap(p + vec2<i32>(0, -1), size);
    let d = tap(p + vec2<i32>(-1, 0), size);
    let f = tap(p + vec2<i32>(1, 0), size);
    let h = tap(p + vec2<i32>(0, 1), size);

    let mn = min(min(b, d), min(f, h));
    let mx = max(max(b, d), max(f, h));
    // The two limiters, each the lobe at which `out` would just reach an end of the range: the
    // dark side against 0 and the bright side against the peak of 1. Both divisors are guarded
    // rather than reciprocal-approximated — a black ring makes the first 0 and a white ring makes
    // the second 0, and either would be a NaN that bloom then spreads across the frame.
    let hit_min = mn / max(4.0 * mx, vec3<f32>(1e-5));
    let hit_max = (1.0 - mx) / min(4.0 * mn - 4.0, vec3<f32>(-1e-5));
    let per_channel = max(-hit_min, hit_max);
    // FSR's `AMax3`: the LEAST negative channel wins, so the one channel nearest to clipping
    // governs all three and the filter cannot pull a hue apart.
    let widest = max(per_channel.r, max(per_channel.g, per_channel.b));
    let lobe = max(-RCAS_LIMIT, min(widest, 0.0)) * rcas.params.x;
    // No denoise term (FSR's is optional): the deband dither this lane's grain would come from is
    // added downstream, in the combine's exit, so there is nothing here for it to amplify.
    return vec4<f32>((lobe * (b + d + f + h) + e) / (4.0 * lobe + 1.0), centre.a);
}
