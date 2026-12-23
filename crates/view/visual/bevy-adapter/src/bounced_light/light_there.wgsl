// The light that arrives at a point of a surface where a ray lands: from the sun or moon, from the lamps,
// and what has bounced before, from the light grid (docs/architecture/bounced-light.md). It stands behind
// `rays.wgsl` and the one lighting law. The records match bounced_light.rs.

struct Now {
    eye: vec3<f32>,
    frame: u32,
    // The sky's light, linear.
    sky: vec3<f32>,
    lamps: u32,
    // The body that is up, sun or moon: the direction toward it, and its light, 0 when neither is.
    to_body: vec3<f32>,
    // How much of a place's new answer goes into what it holds, while the light stays the same.
    blend: f32,
    body: vec3<f32>,
    // One place in this many asks again each frame.
    share: u32,
    // The first cell of the lamp lists.
    lists_from: vec3<i32>,
    unused: u32,
}

struct Lamp {
    at: vec3<f32>,
    reach: f32,
    // Linear.
    light: vec3<f32>,
    // The thing it is part of, whose own body does not block it; 0 for none.
    belongs_to: u32,
}

@group(2) @binding(0) var<uniform> now: Now;
@group(2) @binding(1) var<storage, read> lamps: array<Lamp>;
// For each cell of the box around the eye, one bit for each lamp that reaches into it.
@group(2) @binding(2) var<storage, read_write> lamp_lists: array<array<u32, 8>>;

@group(2) @binding(3) var<storage, read_write> bounced_grid: LightGrid;

const LISTS: vec3<i32> = vec3<i32>(32, 12, 32);
const LIST_CELL: f32 = 4.0;
// A ray leaves a surface this far off it (yards), so as not to meet the surface itself.
const OFF: f32 = 0.02;
// A ray to a lamp stops this short of it (yards): a flame sits in a bowl or on a wick.
const LAMP_ROOM: f32 = 0.15;

var<private> dice: u32;

fn roll() -> f32 {
    dice = dice * 747796405u + 2891336453u;
    let w = ((dice >> ((dice >> 28u) + 4u)) ^ dice) * 277803737u;
    return f32(((w >> 22u) ^ w) >> 8u) / 16777216.0;
}

fn shake(a: u32, b: u32) {
    dice = (a * 1973u) ^ (b * 9277u + 26699u);
    _ = roll();
    _ = roll();
}

fn brightness(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn lamp_color(i: u32) -> vec3<f32> {
    return point_color_linear(lamps[i].light);
}

// What a lamp sends onto a face at `q`, before anything in its way.
fn lamp_on(i: u32, q: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    let to = lamps[i].at - q;
    let d2 = dot(to, to);
    let lands = max(dot(n, to), 0.0) * inverseSqrt(max(d2, 1e-8));
    if d2 >= lamps[i].reach * lamps[i].reach || lands == 0.0 {
        return vec3(0.0);
    }
    return lamp_color(i) * (point_atten(d2, lamps[i].reach) * lands);
}

fn lamp_seen(i: u32, q: vec3<f32>) -> bool {
    let to = lamps[i].at - q;
    let away = length(to);
    return !blocked(q, to / max(away, 1e-4), max(away - LAMP_ROOM, 0.0), lamps[i].belongs_to);
}

// The lamps that may reach a place, 32 of them at a time.
fn lamps_near(q: vec3<f32>, group: u32) -> u32 {
    let cell = vec3<i32>(floor(q / LIST_CELL)) - now.lists_from;
    if any(cell < vec3(0)) || any(cell >= LISTS) {
        let left = i32(now.lamps) - i32(group * 32u);
        return select((1u << u32(clamp(left, 0, 31))) - 1u, 0xffffffffu, left >= 32);
    }
    return lamp_lists[(cell.y * LISTS.z + cell.z) * LISTS.x + cell.x][group];
}

// All the lamps' light on a face, for the price of one ray: one lamp is picked by chance, in proportion
// to what it would give here, and what it gives is divided by its chance.
fn one_lamp(q: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    var total = 0.0;
    var picked = 0u;
    var light = vec3(0.0);
    var r = roll();
    for (var group = 0u; group * 32u < now.lamps; group++) {
        var left = lamps_near(q, group);
        while left != 0u {
            let i = group * 32u + firstTrailingBit(left);
            left &= left - 1u;
            let c = lamp_on(i, q, n);
            let weight = brightness(c);
            if weight <= 1e-5 {
                continue;
            }
            total += weight;
            let chance = weight / total;
            if r < chance {
                picked = i;
                light = c / weight;
                r = r / chance;
            } else {
                r = (r - chance) / (1.0 - chance);
            }
        }
    }
    if total <= 0.0 || !lamp_seen(picked, q) {
        return vec3(0.0);
    }
    return light * total;
}

fn body_on(q: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    let lands = dot(n, now.to_body);
    if lands <= 0.0 || all(now.body == vec3(0.0)) || blocked(q, now.to_body, FAR, 0u) {
        return vec3(0.0);
    }
    return now.body * lands;
}

// How bright everything that sends light here is, with nothing in its way: when it changes, what was
// found before no longer holds.
fn inflow(q: vec3<f32>) -> f32 {
    var sum = brightness(now.sky) + brightness(now.body);
    for (var group = 0u; group * 32u < now.lamps; group++) {
        var left = lamps_near(q, group);
        while left != 0u {
            let i = group * 32u + firstTrailingBit(left);
            left &= left - 1u;
            let to = lamps[i].at - q;
            sum += brightness(lamp_color(i)) * point_atten(dot(to, to), lamps[i].reach);
        }
    }
    return sum;
}

// How much of what is held to give up, 0 to 1, now that `was` has become `is`. A flame flickers by less than
// the first number, and costs nothing; past the second, what is held says nothing about what is.
fn out_of_date(was: f32, is: f32) -> f32 {
    return smoothstep(0.2, 0.6, abs(is - was) / max(max(is, was), 1e-5));
}

// The light a ray brings back from where it lands.
fn brings(start: vec3<f32>, way: vec3<f32>, l: Landing) -> vec3<f32> {
    if l.met == 0u {
        return sky_from(way, now.sky);
    }
    if l.met == 2u {
        return vec3(0.0);
    }
    let q = start + way * l.away + l.normal * OFF;
    return l.color * (body_on(q, l.normal) + one_lamp(q, l.normal) + from_grid(q, l.normal, now.eye));
}
