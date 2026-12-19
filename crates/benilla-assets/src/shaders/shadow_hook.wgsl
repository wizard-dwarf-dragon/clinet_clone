#define_import_path benilla::shadow_hook

// The near map's records and its one lookup (docs/architecture/l3-sun-shadows.md, step L3.2): how
// much of the sun or the moon reaches a point, from the depth pictures the Bevy adapter draws
// every frame. Surfaces never call this: they ask `scene::sun_visibility`, which holds the bindings.
//
// The records match the adapter's `near_slices.rs` (`Slice`) and `near_map.rs` (`Shown`).

// One slice: a box around a piece of the view, its third axis pointing at the body.
struct NearSlice {
    across: vec4<f32>, // world to slice; the slice's middle is at zero
    along: vec4<f32>,
    toward: vec4<f32>,
    radius: f32,       // half the box's side (yd)
    smallest: f32,
    reach: f32,        // how far toward the body the picture reaches (yd)
    texel: f32,        // one texel's side (yd)
}

struct NearSlices {
    slices: array<NearSlice, 4>,
    eye: vec3<f32>,
    body: u32,   // 0 none is up, 1 the sun, 2 the moon
    width: f32,  // the width of the body's disc at one yard
    used: f32,   // the share of each picture's side in use
    taps: u32,   // samples the edge filter takes
    unused: u32,
}

const NEAR_SLICES: u32 = 4u;
// The last part of a slice, over which it hands over to the next.
const HAND_OVER: f32 = 0.92;
// The widest a soft edge is followed (texels to each side). A cost limit, not the softness: that
// comes from the body's width and the distance.
const WIDEST: f32 = 12.0;
// The least a surface may face the light (the cosine) and still be followed across the filter. Below
// it the light on the surface is too little to see an edge by.
const GRAZING: f32 = 0.05;

// A point's place in a slice: across, along, and toward the body (yd from its middle).
fn near_place(s: NearSlice, p: vec3<f32>) -> vec3<f32> {
    let q = vec4<f32>(p, 1.0);
    return vec3<f32>(dot(s.across, q), dot(s.along, q), dot(s.toward, q));
}

// How near the slice's edge a place is: 1 and over is outside.
fn near_edge(s: NearSlice, at: vec3<f32>) -> f32 {
    return max(max(abs(at.x), abs(at.y)), -at.z) / s.radius;
}

// Sample `i` of `n`, spread evenly over a disc of radius 1 (a sunflower's seeds).
fn near_seed(i: u32, n: u32) -> vec2<f32> {
    let r = sqrt((f32(i) + 0.5) / f32(n));
    let a = f32(i) * 2.3999632;
    return r * vec2<f32>(cos(a), sin(a));
}

// Where a texel's middle lies in the slice's plane (yd), and the way back.
fn near_middle(s: NearSlice, texel: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(texel.x + 0.5, -texel.y - 0.5) * s.texel + vec2<f32>(-s.radius, s.radius);
}

fn near_texel(s: NearSlice, q: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(q.x + s.radius, s.radius - q.y) / s.texel;
}

// How much of the light passes the four texels around `q` (the slice's plane, yd), blended by how near
// each is. Each is compared with the surface's own depth there, `plane` away from the point `at`.
fn near_four(
    s: NearSlice,
    layer: i32,
    at: vec3<f32>,
    plane: vec2<f32>,
    q: vec2<f32>,
    last: vec2<i32>,
    map: texture_depth_2d_array,
) -> f32 {
    let span = s.radius + s.reach;
    let t = near_texel(s, q) - 0.5;
    let low = floor(t);
    let f = t - low;
    var lit = 0.0;
    for (var i = 0; i < 4; i += 1) {
        let step = vec2<i32>(i & 1, i >> 1u);
        let c = low + vec2<f32>(step);
        let z = textureLoad(map, clamp(vec2<i32>(c), vec2<i32>(0), last), layer, 0) * span - s.radius;
        let share = select(1.0 - f, f, step == vec2<i32>(1));
        if (z <= at.z + dot(plane, near_middle(s, c) - at.xy)) {
            lit += share.x * share.y;
        }
    }
    return lit;
}

// How much of the body reaches `p` by one slice: 1 all of it, 0 none. `n` is the surface's true normal,
// or zero for a point in the air, which is asked once: it has no surface to soften an edge on.
fn near_lit(
    s: NearSlice,
    layer: i32,
    p: vec3<f32>,
    n: vec3<f32>,
    width: f32,
    used: f32,
    taps: u32,
    map: texture_depth_2d_array,
    compare: sampler_comparison,
) -> f32 {
    let span = s.radius + s.reach;
    if (dot(n, n) < 0.25) {
        let at = near_place(s, p);
        let uv = 0.5 * used * (vec2<f32>(1.0) + vec2<f32>(at.x, -at.y) / s.radius);
        return textureSampleCompareLevel(map, compare, uv, layer, (at.z + s.radius) / span);
    }
    // The surface in the slice's own axes, taken on the side the light is on.
    var m = vec3<f32>(dot(s.across.xyz, n), dot(s.along.xyz, n), dot(s.toward.xyz, n));
    let side = select(-1.0, 1.0, m.z >= 0.0);
    m = m * side;
    // Asked a little off the surface, so that it does not shadow itself. Each texel is compared with
    // the surface's depth at that texel, so a quarter of one is enough; a wider step lets light in
    // under what stands close. Only a surface too edge-on to follow needs more.
    let off = s.texel * mix(2.0, 0.25, smoothstep(GRAZING, 2.0 * GRAZING, m.z));
    let at = near_place(s, p + n * (side * off));
    // The surface's own depth away from the point asked, so a sample beside it is compared with
    // the surface there.
    let plane = -m.xy / max(m.z, GRAZING);
    let dims = vec2<f32>(textureDimensions(map));
    let last = vec2<i32>(dims * used) - vec2<i32>(1);

    // What stands in the way, and how far from the surface, on average.
    let search = WIDEST * s.texel;
    var distance = 0.0;
    var found = 0.0;
    for (var i = 0u; i < taps; i += 1u) {
        let d = near_seed(i, taps) * search;
        let c = clamp(vec2<i32>(near_texel(s, at.xy + d)), vec2<i32>(0), last);
        let z = textureLoad(map, c, layer, 0) * span - s.radius;
        let away = z - (at.z + dot(plane, near_middle(s, vec2<f32>(c)) - at.xy));
        if (away > 0.0) {
            distance += away;
            found += 1.0;
        }
    }
    if (found < 0.5) {
        // Nothing near: a thin thing between the samples is still met by the point itself.
        return near_four(s, layer, at, plane, at.xy, last, map);
    }
    // The soft edge: the body's disc as seen past what stands in the way.
    let soft = clamp(0.5 * width * distance / found, s.texel, search);
    var lit = 0.0;
    for (var i = 0u; i < taps; i += 1u) {
        let d = near_seed(i, taps) * soft;
        lit += near_four(s, layer, at, plane, at.xy + d, last, map);
    }
    return lit / f32(taps);
}
