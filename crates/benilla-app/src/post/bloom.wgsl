// MONKEY (post): world-only bloom: extraction, dual-filter blur, and halo composite.
// MODERN (lighting): physically shaped, in linear light (the target stores it sRGB-encoded,
// extended above 1.0): a small share of EVERY pixel's light spreads, as in a lens, so the sun on
// armour blooms slightly and a fire strongly. Nothing is singled out by a threshold.

#import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput

@group(0) @binding(0) var source_tex: texture_2d<f32>;
@group(0) @binding(1) var linear_sampler: sampler;
@group(0) @binding(2) var auxiliary_tex: texture_2d<f32>;

struct BloomParams {
    tier: f32,
    gain: f32,
    unused: vec2<f32>,
};
@group(0) @binding(3) var<uniform> bloom: BloomParams;

fn tap(tex: texture_2d<f32>, uv: vec2<f32>, offset: vec2<f32>) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(tex));
    return textureSampleLevel(tex, linear_sampler, uv + offset / size, 0.0);
}

// The share of the scene's light the halo carries at gain 1.
const BLOOM_SHARE: f32 = 0.06;

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3<f32>(0.0));
    return select(pow((x + 0.055) / 1.055, vec3<f32>(2.4)), x / 12.92, x <= vec3<f32>(0.04045));
}

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3<f32>(0.0));
    return select(1.055 * pow(x, vec3<f32>(1.0 / 2.4)) - 0.055, x * 12.92, x <= vec3<f32>(0.0031308));
}

// One source tap in linear light.
fn tap_lin(uv: vec2<f32>, offset: vec2<f32>) -> vec3<f32> {
    return srgb_to_linear(tap(source_tex, uv, offset).rgb);
}

@fragment
fn fs_extract(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    // 13-tap downfilter: a broad, stable footprint when Low uses a quarter-size target.
    // MONKEY (fix-post): the footprint scales with the target divisor (Low = quarter size, so
    // 2x offsets), else 16 source pixels fed each output from a 5x5 area and thin sparks shimmered.
    let spread = select(1.0, 2.0, bloom.tier < 1.5);
    var c = tap_lin(in.uv, vec2(0.0)) * 0.20;
    c += tap_lin(in.uv, vec2( 1.0,  0.0) * spread) * 0.10;
    c += tap_lin(in.uv, vec2(-1.0,  0.0) * spread) * 0.10;
    c += tap_lin(in.uv, vec2( 0.0,  1.0) * spread) * 0.10;
    c += tap_lin(in.uv, vec2( 0.0, -1.0) * spread) * 0.10;
    c += tap_lin(in.uv, vec2( 1.0,  1.0) * spread) * 0.06;
    c += tap_lin(in.uv, vec2(-1.0,  1.0) * spread) * 0.06;
    c += tap_lin(in.uv, vec2( 1.0, -1.0) * spread) * 0.06;
    c += tap_lin(in.uv, vec2(-1.0, -1.0) * spread) * 0.06;
    c += tap_lin(in.uv, vec2( 2.0,  0.0) * spread) * 0.04;
    c += tap_lin(in.uv, vec2(-2.0,  0.0) * spread) * 0.04;
    c += tap_lin(in.uv, vec2( 0.0,  2.0) * spread) * 0.04;
    c += tap_lin(in.uv, vec2( 0.0, -2.0) * spread) * 0.04;
    // MONKEY (fix-post): cap so a +inf pixel cannot become an inf/inf NaN halo. Light above 1.0
    // is compressed (Frost-Nova/firework stacks reach far past it) without hard clipping.
    let lin = min(max(c, vec3(0.0)), vec3(256.0));
    let excess = max(lin - vec3(1.0), vec3(0.0));
    let capped = min(lin, vec3(1.0)) + vec3(16.0) * (vec3(1.0) - exp(-excess / vec3(16.0)));
    return vec4(capped, 1.0);
}

fn blur_axis(uv: vec2<f32>, axis: vec2<f32>) -> vec4<f32> {
    var c = tap(source_tex, uv, vec2(0.0)) * 0.227027;
    c += tap(source_tex, uv, axis * 1.384615) * 0.316216;
    c += tap(source_tex, uv, axis * -1.384615) * 0.316216;
    c += tap(source_tex, uv, axis * 3.230769) * 0.070270;
    c += tap(source_tex, uv, axis * -3.230769) * 0.070270;
    return c;
}

@fragment
fn fs_blur_h(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    return blur_axis(in.uv, vec2(1.0, 0.0));
}

@fragment
fn fs_blur_v(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    return blur_axis(in.uv, vec2(0.0, 1.0));
}

@fragment
fn fs_combine(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let scene = textureSample(source_tex, linear_sampler, in.uv);
    let halo = textureSample(auxiliary_tex, linear_sampler, in.uv).rgb;
    // Energy-conserving: the halo takes its share from the scene rather than adding light.
    let k = BLOOM_SHARE * bloom.gain;
    let lin = srgb_to_linear(scene.rgb) * (1.0 - k) + halo * k;
    return vec4(linear_to_srgb(lin), scene.a);
}
