// The end step: the picture's light becomes screen brightness, here and nowhere else
// (docs/architecture/picture-in-light.md). Exposure, tone curve, conversion.

struct Look {
    // The exposure that leaves mid-grey where it is under each curve: x ACES, y AgX.
    mid_grey: vec2<f32>,
    // 0 ACES, 1 AgX.
    curve: u32,
    // 1: something else is drawn behind this picture, by its alpha (a character pane).
    see_through: u32,
}

@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var<uniform> look: Look;
// x: what the exposure meter multiplies the light by; 1 for a view without a meter.
@group(0) @binding(2) var<uniform> metered: vec4<f32>;

@vertex
fn vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
}

fn light_to_screen(c: vec3<f32>) -> vec3<f32> {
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

// Exposure, the tone curve and the conversion, for the light of one whole surface.
fn to_screen(light: vec3<f32>) -> vec3<f32> {
    let seen = light * metered.x;
    if (look.curve == 1u) {
        return light_to_screen(agx(seen * look.mid_grey.y));
    }
    return light_to_screen(aces(seen * look.mid_grey.x));
}

@fragment
fn end_step(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let texel = textureLoad(picture, vec2<i32>(at.xy), 0);
    let light = max(texel.rgb, vec3<f32>(0.0));
    if (look.see_through == 0u || texel.a >= 1.0) {
        return vec4<f32>(to_screen(light), texel.a);
    }
    // Where a pixel is covered only in part, `a` of it, it holds the surface's light times `a`, plus
    // any glow, which covers nothing. The curve is for the light itself, so it comes before the `a`.
    // The two are not kept apart: up to white is taken as the surface, what is brighter as the glow.
    let a = max(texel.a, 0.0);
    let brightest = max(light.r, max(light.g, light.b));
    let surface = light * min(1.0, a / max(brightest, 1e-6));
    let glow = light - surface;
    let covered = to_screen(surface / max(a, 1e-6) + glow);
    return vec4<f32>(mix(to_screen(glow), covered, a), texel.a);
}
