// How much of the sky each point of the picture sees (sky_visibility.rs,
// docs/architecture/sky-occlusion.md), from the depth of the world as the camera sees it. Two steps:
// `measure`, then `smooth_out`, which averages away the pattern the first one leaves.
//
// The directions a point could see the sky in are cut into slices through the line of sight, and each
// slice into 32 equal shares of the light an even sky would send the surface. What stands near the
// point marks the shares it covers, so two things in the same direction count once (Therrien et al.,
// "Screen Space Indirect Lighting with Visibility Bitmask", 2023). What is not marked is sky.

struct Ask {
    // Half the picture's width and height at one yard from the eye.
    lens: vec2<f32>,
    // The part of the pictures in use, in texels.
    used: vec2<f32>,
    near: f32,
    // How far from a point things are looked for (yd).
    radius: f32,
    // How deep a thing is taken to be behind the side the camera sees (yd).
    thickness: f32,
    slices: u32,
    steps: u32,
    unused_0: u32,
    unused_1: u32,
    unused_2: u32,
}

@group(0) @binding(0) var<uniform> ask: Ask;
@group(0) @binding(1) var depth: texture_depth_2d;
@group(0) @binding(2) var measured: texture_2d<f32>;

const PI: f32 = 3.14159265;
const SHARES: f32 = 32.0;
// The distance written where there is only sky (yd); the most the picture's format holds.
const NOTHING: f32 = 65000.0;
// What rises less than this over a surface (the sine) is the surface itself.
const FLAT: f32 = 0.03;
// The farthest things are looked for in the picture, as a share of its height.
const WIDEST: f32 = 0.5;

@vertex
fn vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}

fn inside(p: vec2<i32>) -> vec2<i32> {
    return clamp(p, vec2(0), vec2<i32>(ask.used) - 1);
}

// Where the thing seen in a texel is, from the eye: right, up, and toward the viewer (yd). `w` is 0
// where there is only sky.
fn seen(p: vec2<i32>) -> vec4<f32> {
    let q = inside(p);
    let d = textureLoad(depth, q, 0);
    if d <= 0.0 {
        return vec4(0.0);
    }
    let across = (vec2<f32>(q) + 0.5) / ask.used * vec2(2.0, -2.0) + vec2(-1.0, 1.0);
    return vec4(vec3(across * ask.lens, -1.0) * (ask.near / d), 1.0);
}

// The step from the point to its neighbour on the side where the surface goes on.
fn along(p: vec3<f32>, before: vec4<f32>, after: vec4<f32>) -> vec3<f32> {
    let back = select(vec3(0.0), p - before.xyz, before.w > 0.0);
    let on = select(vec3(0.0), after.xyz - p, after.w > 0.0);
    if before.w == 0.0 {
        return on;
    }
    if after.w == 0.0 {
        return back;
    }
    return select(back, on, abs(on.z) < abs(back.z));
}

// A 4 x 4 pattern of the numbers 0 to 15, each next to unlike ones.
fn pattern(p: vec2<i32>) -> f32 {
    let x = u32(p.x) & 3u;
    let y = u32(p.y) & 3u;
    let a = x ^ y;
    return f32(((a & 1u) << 3u) | ((y & 1u) << 2u) | (a & 2u) | (y >> 1u));
}

// The light an even sky sends a surface through one slice, from the line of sight (angle 0) round to
// `t`, where the surface faces `n`: the integral of cos(x - n) |sin x|.
fn light_to(t: f32, n: f32) -> f32 {
    let side = select(-1.0, 1.0, t >= 0.0);
    let a = abs(t);
    let m = side * n;
    return side * 0.25 * (cos(m) - cos(2.0 * a - m) + 2.0 * a * sin(m));
}

@fragment
fn measure(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let here = vec2<i32>(at.xy);
    let found = seen(here);
    if found.w == 0.0 {
        return vec4(1.0, NOTHING, 0.0, 0.0);
    }
    let p = found.xyz;
    let distance = -p.z;
    // Texels a yard covers there.
    let scale = 0.5 * ask.used.y / (ask.lens.y * distance);
    let reach = min(ask.radius * scale, WIDEST * ask.used.y);
    // Too far away for anything near the point to be told from it.
    let told = saturate(0.5 * reach - 1.0);
    if told <= 0.0 {
        return vec4(1.0, distance, 0.0, 0.0);
    }
    let dx = along(p, seen(here - vec2(1, 0)), seen(here + vec2(1, 0)));
    let dy = along(p, seen(here - vec2(0, 1)), seen(here + vec2(0, 1)));
    var normal = cross(dx, dy);
    let size = dot(normal, normal);
    if size < 1e-14 {
        return vec4(1.0, distance, 0.0, 0.0);
    }
    normal *= inverseSqrt(size);
    normal = select(normal, -normal, dot(normal, p) > 0.0);

    let to_eye = normalize(-p);
    let turn = (pattern(here) + 0.5) / 16.0;
    let start = (pattern(here + vec2(2, 1)) + 0.5) / 16.0;
    var open = 0.0;
    var all = 0.0;
    for (var s = 0u; s < ask.slices; s += 1u) {
        let angle = (f32(s) + turn) * PI / f32(ask.slices);
        let way = vec2(cos(angle), sin(angle));
        // The same way in space: the picture's rows run down.
        let level = vec3(way.x, -way.y, 0.0);
        let side = normalize(level - to_eye * dot(level, to_eye));
        let n = vec2(dot(normal, side), dot(normal, to_eye));
        let facing = atan2(n.x, n.y);
        let first = light_to(facing - 0.5 * PI, facing);
        let whole = light_to(facing + 0.5 * PI, facing) - first;
        let weight = length(n) * whole;
        if weight < 1e-5 {
            continue;
        }
        var marked = 0u;
        for (var i = 0u; i < 2u * ask.steps; i += 1u) {
            let t = (f32(i >> 1u) + start) / f32(ask.steps);
            // Closer together near the point, where most of what covers the sky is.
            let far = mix(1.0, reach, t * t) * select(-1.0, 1.0, (i & 1u) == 0u);
            let q = here + vec2<i32>(round(way * far));
            if any(q != inside(q)) {
                continue;
            }
            let thing = seen(q);
            let to = thing.xyz - p;
            let away = dot(to, to);
            if thing.w == 0.0 || away > ask.radius * ask.radius
                || dot(to, normal) <= FLAT * sqrt(away) {
                continue;
            }
            // From its near side to where its far side is taken to be.
            let x = dot(to, side);
            let y = dot(to, to_eye);
            let ends = clamp(
                vec2(atan2(x, y), atan2(x, y - ask.thickness)),
                vec2(facing - 0.5 * PI),
                vec2(facing + 0.5 * PI),
            );
            let a = (light_to(ends.x, facing) - first) / whole;
            let b = (light_to(ends.y, facing) - first) / whole;
            let from_share = u32(round(saturate(min(a, b)) * SHARES));
            let to_share = u32(round(saturate(max(a, b)) * SHARES));
            if to_share > from_share {
                marked |= (0xffffffffu >> (32u - (to_share - from_share))) << from_share;
            }
        }
        open += weight * (1.0 - f32(countOneBits(marked)) / SHARES);
        all += weight;
    }
    let sky = select(1.0, open / all, all > 0.0);
    return vec4(mix(1.0, sky, told), distance, 0.0, 0.0);
}

// The average over the pattern's 4 x 4 texels, of those on the same surface.
@fragment
fn smooth_out(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let here = vec2<i32>(at.xy);
    let own = textureLoad(measured, here, 0).rg;
    if own.g >= NOTHING {
        return vec4(own, 0.0, 0.0);
    }
    let near_enough = 0.04 * own.g + 0.05;
    var sum = 0.0;
    var weight = 0.0;
    for (var i = 0; i < 16; i += 1) {
        let other = textureLoad(measured, inside(here + vec2(i & 3, i >> 2u) - 2), 0).rg;
        let w = saturate(1.0 - abs(other.g - own.g) / near_enough);
        sum += w * other.r;
        weight += w;
    }
    // Its own texel is one of them.
    return vec4(sum / weight, own.g, 0.0, 0.0);
}
