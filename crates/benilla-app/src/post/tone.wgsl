// MODERN (tone curve): the end of the frame's light (docs/MODERNIZE_PROPOSAL.md).
//
// The world target stores linear light in the sRGB encoding, extended above 1.0. This pass
// decodes, exposes (mid-grey in = mid-grey out), applies the tone curve and encodes back to
// screen colour in 0..1, ahead of grading and of FFXGlow's clamp.

#import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput

@group(0) @binding(0) var scene: texture_2d<f32>;
struct Tone {
    // x = exposure (mid-grey in = mid-grey out), y = curve (0 ACES fitted, 1 AgX); zw unused.
    params: vec4<f32>,
}
@group(0) @binding(1) var<uniform> tone: Tone;

// The sRGB transfer, extended past 1.0 on the same power segment.
fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3<f32>(0.0));
    return select(pow((x + 0.055) / 1.055, vec3<f32>(2.4)), x / 12.92, x <= vec3<f32>(0.04045));
}

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let x = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    return select(1.055 * pow(x, vec3<f32>(1.0 / 2.4)) - 0.055, x * 12.92, x <= vec3<f32>(0.0031308));
}

// Krzysztof Narkowicz's fit of the ACES filmic curve.
fn aces(x: vec3<f32>) -> vec3<f32> {
    return clamp((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14), vec3<f32>(0.0), vec3<f32>(1.0));
}

// AgX (Troy Sobotka), in Benjamin Wrensch's minimal form: the inset matrix, a log2 encode over
// [-12.47, 4.03] EV, the default-contrast polynomial, the outset matrix, then back to linear.
const AGX_MIN_EV: f32 = -12.47393;
const AGX_MAX_EV: f32 = 4.026069;

fn agx_contrast(x: vec3<f32>) -> vec3<f32> {
    let x2 = x * x;
    let x4 = x2 * x2;
    return 15.5 * x4 * x2 - 40.14 * x4 * x + 31.96 * x4 - 6.868 * x2 * x + 0.4298 * x2
        + 0.1191 * x - 0.00232;
}

fn agx(c: vec3<f32>) -> vec3<f32> {
    let inset = mat3x3<f32>(
        0.842479062253094, 0.0423282422610123, 0.0423756549057051,
        0.0784335999999992, 0.878468636469772, 0.0784336,
        0.0792237451477643, 0.0791661274605434, 0.879142973793104,
    );
    let outset = mat3x3<f32>(
        1.19687900512017, -0.0528968517574562, -0.0529716355144438,
        -0.0980208811401368, 1.15190312990417, -0.0980434501171241,
        -0.0990297440797205, -0.0989611768448433, 1.15107367264116,
    );
    var v = inset * max(c, vec3<f32>(1e-10));
    v = clamp(log2(v), vec3<f32>(AGX_MIN_EV), vec3<f32>(AGX_MAX_EV));
    v = (v - AGX_MIN_EV) / (AGX_MAX_EV - AGX_MIN_EV);
    v = outset * agx_contrast(v);
    return pow(max(v, vec3<f32>(0.0)), vec3<f32>(2.2));
}

@fragment
fn fs_tone(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let texel = textureLoad(scene, vec2<i32>(in.position.xy), 0);
    let lin = srgb_to_linear(texel.rgb) * tone.params.x;
    var mapped: vec3<f32>;
    if (tone.params.y > 0.5) {
        mapped = agx(lin);
    } else {
        mapped = aces(lin);
    }
    return vec4<f32>(linear_to_srgb(mapped), texel.a);
}
