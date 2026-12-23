#define_import_path benilla::light_grid
#import benilla::light_grid_rows::{PLACES, BOXES}
#import benilla::scene_layout::bounced_grid

// The light grid: places in the air around the eye, each holding the light that passes it, by direction, and
// how far it sees each way, so that a place behind a wall does not light this side of it. Three boxes,
// each three times as wide as the one inside it. A place keeps its row while the eye moves; what comes
// into a box takes the row of what left it. `eye` is where the camera is, which the boxes stand around.
// The game's shaders import this text; the ray passes have it put in front of theirs.

const BOX: vec3<i32> = vec3<i32>(24, 12, 24);
const FINEST: f32 = 1.5;
// Where in its cell a place stands. Off the round numbers floors are built at: a place exactly in a floor sees
// what is above it and what is below.
const STANDS: vec3<f32> = vec3<f32>(0.37, 0.41, 0.43);

fn step_of(box: i32) -> f32 {
    return FINEST * pow(3.0, f32(box));
}

fn place_of(box: i32, cell: vec3<i32>) -> vec3<f32> {
    return (vec3<f32>(cell) + STANDS) * step_of(box);
}

// `a` modulo `b`, never below zero: some cards get the remainder of a negative number wrong.
fn wrapped(a: vec3<i32>, b: vec3<i32>) -> vec3<i32> {
    return (a + b * 100000) % b;
}

fn first_cell(box: i32, eye: vec3<f32>) -> vec3<i32> {
    return vec3<i32>(floor(eye / step_of(box))) - BOX / 2 + 1;
}

fn row_of(box: i32, cell: vec3<i32>) -> u32 {
    let m = wrapped(cell, BOX);
    return u32(box * PLACES + (m.y * BOX.z + m.z) * BOX.x + m.x);
}

// A direction as a place in a square, and back.
fn folded(d: vec3<f32>) -> vec2<f32> {
    let q = d.xz / (abs(d.x) + abs(d.y) + abs(d.z));
    let s = select(vec2(-1.0), vec2(1.0), q >= vec2(0.0));
    return select((1.0 - abs(q.yx)) * s, q, d.y >= 0.0);
}

fn unfolded(e: vec2<f32>) -> vec3<f32> {
    let y = 1.0 - abs(e.x) - abs(e.y);
    let s = select(vec2(-1.0), vec2(1.0), e >= vec2(0.0));
    let q = select((1.0 - abs(e.yx)) * s, e, y >= 0.0);
    return normalize(vec3(q.x, y, q.y));
}

// The share of a place's light that gets as far as `r` in direction `d`, by what it saw that way.
fn gets_through(row: u32, d: vec3<f32>, r: f32) -> f32 {
    let q = clamp((folded(d) * 0.5 + 0.5) * 8.0 - 0.5, vec2(0.0), vec2(7.0));
    let i = vec2<u32>(q);
    let f = q - vec2<f32>(i);
    let j = min(i + 1u, vec2(7u));
    let seen = mix(
        mix(unpack2x16float(bounced_grid.sight[row][i.y * 8u + i.x]), unpack2x16float(bounced_grid.sight[row][i.y * 8u + j.x]), f.x),
        mix(unpack2x16float(bounced_grid.sight[row][j.y * 8u + i.x]), unpack2x16float(bounced_grid.sight[row][j.y * 8u + j.x]), f.x),
        f.y,
    );
    if r <= seen.x {
        return 1.0;
    }
    let spread = max(seen.y - seen.x * seen.x, 0.01);
    let past = r - seen.x;
    let k = spread / (spread + past * past);
    return k * k * k;
}

// The light on a face at `q` from the eight places around it in one box; w is how much they count.
fn from_box(box: i32, q: vec3<f32>, n: vec3<f32>) -> vec4<f32> {
    let step = step_of(box);
    let at = q + n * 0.25 * step;
    let within = at / step - STANDS;
    let base = vec3<i32>(floor(within));
    let f = within - vec3<f32>(base);
    var sum = vec4(0.0);
    for (var i = 0; i < 8; i++) {
        let corner = vec3(i & 1, (i >> 1u) & 1, (i >> 2u) & 1);
        let cell = base + corner;
        let row = row_of(box, cell);
        let held = bounced_grid.cells[row];
        if any(held.xyz != cell) || (held.w != 1 && held.w != 3) {
            continue;
        }
        let near = mix(1.0 - f, f, vec3<f32>(corner));
        let home = place_of(box, cell);
        let facing = (dot(normalize(home - q), n) + 1.0) * 0.5;
        let away = at - home;
        let r = length(away);
        var sure = (facing * facing + 0.05) * gets_through(row, away / max(r, 1e-4), r);
        // A place that hardly sees this side counts for next to nothing, and not at all beside one that does.
        if sure < 0.2 {
            sure *= sure * sure / 0.04;
        }
        let counts = (near.x * near.y * near.z + 1e-3) * max(sure, 1e-6);
        let l = bounced_grid.light[row].light;
        let arrives = l[0].rgb + 2.0 * (l[1].rgb * n.x + l[2].rgb * n.y + l[3].rgb * n.z);
        sum += vec4(max(arrives, vec3(0.0)), 1.0) * counts;
    }
    return sum;
}

// The light that has bounced, and the sky's, on a face at `q`: from the finest box that knows.
fn from_grid(q: vec3<f32>, n: vec3<f32>, eye: vec3<f32>) -> vec3<f32> {
    for (var box = 0; box < BOXES; box++) {
        let at = q / step_of(box) - vec3<f32>(first_cell(box, eye));
        if any(at < vec3(1.0)) || any(at > vec3<f32>(BOX - 2)) {
            continue;
        }
        let found = from_box(box, q, n);
        if found.w > 1e-8 {
            return found.rgb / found.w;
        }
    }
    return vec3(0.0);
}
