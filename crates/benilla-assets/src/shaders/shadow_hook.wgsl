#define_import_path benilla::shadow_hook

// The near map's records and its one lookup (docs/architecture/l3-sun-shadows.md, step L3.2): how
// much of the sun or the moon reaches a point, from the depth pictures the Bevy adapter keeps, each
// with its pyramid in its smaller levels (section 9). Surfaces never call this: they ask `scene::sun_visibility`, which holds the bindings.
//
// The records match the adapter's `near_slices.rs` (`Slice`) and `near_map.rs` (`Shown`).

#import benilla::wind_hook

// One slice: a box around a piece of the world, its third axis pointing at the body.
struct NearSlice {
    across: vec4<f32>, // world to slice; the slice's middle is at zero
    along: vec4<f32>,
    toward: vec4<f32>,
    radius: f32,       // half the box's side (yd)
    smallest: f32,
    reach: f32,        // how far toward the body the picture reaches (yd)
    texel: f32,        // one texel's side (yd)
}

// The close-up around the view's subject, then the view's four, near to far (section 11).
const NEAR_SLICES: u32 = 5u;

struct NearSlices {
    slices: array<NearSlice, NEAR_SLICES>,
    eye: vec3<f32>,
    body: u32,   // 0 none is up, 1 the sun, 2 the moon
    width: f32,  // the width of the body's disc at one yard
    used: f32,   // the share of each picture's side in use
    taps: u32,   // samples the edge filter takes
    movers: u32, // bit i: slice i has movers drawn on top, in layer NEAR_SLICES + i
    wind: wind_hook::Wind, // the frame's wind (`scene::wind()`)
    // How much of the sky is seen (`scene::sky_visibility`): from a place measured from the eye to the
    // camera's picture, the texels of the answer in use, and 0 when nobody asked.
    eye_clip: mat4x4<f32>,
    sky_used: vec2<f32>,
    sky_asked: u32,
    unused: u32,
}

// The last part of a slice, over which it hands over to the next.
const HAND_OVER: f32 = 0.92;
// How many texels a soft edge is averaged over in one slice before the next, coarser one takes over.
// It chooses the picture that is read, never how soft an edge is: that is the body's width and the
// distance alone.
const BLEND: f32 = 4.0;
// Cells of the pyramid read along each side when looking for what stands in the way.
const CELLS: i32 = 4;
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

// Sample `i` of `n` (a multiple of 4), spread evenly over a disc of radius 1: rings of four at even
// angles, each ring turned on from the last. Four at even angles spread the same in every direction,
// so an edge comes out as soft whichever way it runs; a lone spiral of a few seeds does not.
fn near_seed(i: u32, n: u32) -> vec2<f32> {
    let ring = f32(i / 4u);
    let r = sqrt((ring + 0.5) / f32(max(n / 4u, 1u)));
    let a = f32(i % 4u) * 1.5707964 + ring * 2.3999632;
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
        // Past the picture's end its last texel answers, for where that texel is.
        let c = clamp(vec2<i32>(low) + step, vec2<i32>(0), last);
        let z = textureLoad(map, c, layer, 0) * span - s.radius;
        let share = select(1.0 - f, f, step == vec2<i32>(1));
        if (z <= at.z + dot(plane, near_middle(s, vec2<f32>(c)) - at.xy)) {
            lit += share.x * share.y;
        }
    }
    return lit;
}

// How much of the body reaches a point in the air: asked once, as it has no surface to soften an
// edge on.
fn near_air(
    s: NearSlice,
    layer: i32,
    p: vec3<f32>,
    used: f32,
    map: texture_depth_2d_array,
    compare: sampler_comparison,
) -> f32 {
    let at = near_place(s, p);
    let uv = 0.5 * used * (vec2<f32>(1.0) + vec2<f32>(at.x, -at.y) / s.radius);
    return textureSampleCompareLevel(map, compare, uv, layer,
        (at.z + s.radius) / (s.radius + s.reach));
}

// A surface at a point, as one slice sees it.
struct NearFace {
    at: vec3<f32>,    // where it is asked
    plane: vec2<f32>, // how its depth changes across the slice, so that a texel beside the point is
                      // compared with the surface there
    last: vec2<i32>,  // the last texel in use
}

// `n` is the surface's true normal.
fn near_face(s: NearSlice, p: vec3<f32>, n: vec3<f32>) -> NearFace {
    // The normal in the slice's own axes, taken on the side the light is on.
    var m = vec3<f32>(dot(s.across.xyz, n), dot(s.along.xyz, n), dot(s.toward.xyz, n));
    let side = select(-1.0, 1.0, m.z >= 0.0);
    m = m * side;
    // Asked a little off the surface, so that it does not shadow itself. Each texel is compared with
    // the surface's depth at that texel, so a quarter of one is enough; a wider step lets light in
    // under what stands close. Only a surface too edge-on to follow needs more.
    let off = s.texel * mix(2.0, 0.25, smoothstep(GRAZING, 2.0 * GRAZING, m.z));
    var f: NearFace;
    f.at = near_place(s, p + n * (side * off));
    f.plane = -m.xy / max(m.z, GRAZING);
    f.last = vec2<i32>(i32(round(2.0 * s.radius / s.texel)) - 1);
    return f;
}

// Whether the light only grazes the surface: each texel is then stretched long across it.
fn near_grazed(f: NearFace) -> bool {
    return length(f.plane) > 0.5 / GRAZING;
}

// What covers part of the body as seen from the surface, within `look` (yd) of the point: the sum of
// the distances (yd), how many cells hold something, and the farthest. `cone` is half the body's width
// at one yard: a thing `away` covers part of the disc only if it stands within `cone * away` of the
// line to its middle. Read from the pyramid level whose CELLS x CELLS cells span the look, each cell
// the depth nearest the body in its square, compared with the highest the surface reaches there.
fn near_in_the_way(
    s: NearSlice,
    layer: i32,
    f: NearFace,
    cone: f32,
    look: f32,
    map: texture_depth_2d_array,
) -> vec3<f32> {
    let span = s.radius + s.reach;
    let top = i32(textureNumLevels(map)) - 1;
    let level = clamp(i32(ceil(log2(max(2.0 * look / (f32(CELLS - 1) * s.texel), 1.0)))), 0, top);
    let size = f32(1 << u32(level));
    let dims = vec2<i32>(textureDimensions(map, level));
    let side = vec2<f32>(textureDimensions(map, 0));
    let last = min((f.last + vec2<i32>(i32(size))) >> vec2<u32>(u32(level)), dims) - vec2<i32>(1);
    // The cells around the point reach at least 1.5 cells to each side, as far as the look.
    let start = vec2<i32>(floor(near_texel(s, f.at.xy) / size - 0.5 * f32(CELLS - 1)));
    var found = vec3<f32>(0.0);
    for (var i = 0; i < CELLS * CELLS; i += 1) {
        let c = clamp(start + vec2<i32>(i % CELLS, i / CELLS), vec2<i32>(0), last);
        // The texels a cell covers: the last of a level also holds what was left over below it.
        let low = vec2<f32>(c) * size;
        let high = select(low + size, side, c == dims - vec2<i32>(1));
        let half = 0.5 * (high - low) * s.texel;
        let d = near_middle(s, 0.5 * (low + high) - 0.5) - f.at.xy;
        let rise = dot(half, abs(f.plane));
        let away = textureLoad(map, c, layer, level) * span - s.radius - f.at.z - dot(f.plane, d) - rise;
        // The nearest the square comes to the line; what a texel holds may stand half of one nearer.
        let near = length(max(abs(d) - half, vec2<f32>(0.0)));
        if (away > 0.0 && near <= cone * away + 0.5 * s.texel) {
            found += vec3<f32>(away, 1.0, 0.0);
            found.z = max(found.z, away);
        }
    }
    return found;
}

// The share of the disc that is seen, `soft` (yd) its radius where it is cut off. The picture knows
// nothing finer than a texel, so that much is always averaged, or its texels would show as steps.
fn near_seen(
    s: NearSlice,
    layer: i32,
    f: NearFace,
    soft: f32,
    taps: u32,
    map: texture_depth_2d_array,
) -> f32 {
    let over = max(soft, s.texel);
    var lit = 0.0;
    for (var i = 0u; i < taps; i += 1u) {
        lit += near_four(s, layer, f.at, f.plane, f.at.xy + near_seed(i, taps) * over, f.last, map);
    }
    return lit / f32(taps);
}
