// The bounced light on what the camera sees, at half the picture's width and height
// (docs/architecture/bounced-light.md): one ray a pixel, then smoothing over past frames and near pixels.
// The records match bounced_light/seen.rs.

struct Camera {
    at: vec3<f32>,
    // Half the picture's width and height at one yard.
    wide: f32,
    right: vec3<f32>,
    high: f32,
    up: vec3<f32>,
    near: f32,
    forward: vec3<f32>,
    unused: f32,
}

struct Seen {
    camera: Camera,
    // The last frame's.
    before: Camera,
    size: vec2<u32>,
    // 0 or 1, turning each frame: which rows are this frame's.
    turn: u32,
    // The past frames that count, at most; 0 when none may.
    frames: f32,
}

@group(3) @binding(0) var<uniform> seen_by: Seen;
@group(3) @binding(1) var eye_depth: texture_depth_2d;
// Which way the triangle seen at a pixel looks.
@group(3) @binding(7) var eye_facing: texture_2d<f32>;
// Each pixel's distance along the view, 0 for the sky, and its surface's normal: this frame's and the last's.
@group(3) @binding(2) var<storage, read_write> surfaces: array<vec2<u32>>;
// Rows of `Light`: 0 this frame's rays; 1 and 2 kept, this frame's and the last's by turns; 3 and 4 smoothed.
@group(3) @binding(3) var<storage, read_write> lights: array<vec4<u32>>;
// Beside the kept rows: the mean square of the brightness, and the inflow the light was found under.
@group(3) @binding(4) var<storage, read_write> kept_beside: array<vec2<f32>>;
@group(3) @binding(5) var light_picture: texture_storage_2d<rgba16float, write>;
@group(3) @binding(6) var lean_picture: texture_storage_2d<rgba8snorm, write>;

// What the light grid knows of a place counts for as many frames of its own.
const FIRST: f32 = 4.0;
// The row the smoothing ends in.
const SMOOTH: u32 = 3u;

struct Light {
    // What a white face turned as the surface is sends back.
    color: vec3<f32>,
    // How that changes as a face turns: a face turned to n' gets color · (1 + lean · n'). It lies along the
    // pixel's own face, which so gets the color itself.
    lean: vec3<f32>,
    // How far off its brightness still may be.
    spread: f32,
    // How many frames it is made of.
    frames: f32,
}

struct Spot {
    at: vec3<f32>,
    // Along the view; 0 where there is none.
    depth: f32,
    normal: vec3<f32>,
}

fn pixels() -> u32 {
    return seen_by.size.x * seen_by.size.y;
}

fn light_at(row: u32, i: u32) -> Light {
    let v = lights[row * pixels() + i];
    let a = unpack2x16float(v.x);
    let b = unpack2x16float(v.y);
    let c = unpack2x16float(v.z);
    let d = unpack2x16float(v.w);
    return Light(vec3(a, b.x), vec3(b.y, c), d.x, d.y);
}

fn hold(row: u32, i: u32, l: Light) {
    lights[row * pixels() + i] = vec4(
        pack2x16float(l.color.xy),
        pack2x16float(vec2(l.color.z, l.lean.x)),
        pack2x16float(l.lean.yz),
        pack2x16float(vec2(l.spread, l.frames)),
    );
}

fn kept_row() -> u32 {
    return 1u + seen_by.turn;
}

fn kept_before() -> u32 {
    return 2u - seen_by.turn;
}

// Where the middle of a pixel looks: to the right and up, in half pictures at one yard.
fn aim(c: Camera, pixel: vec2<f32>) -> vec3<f32> {
    let q = ((pixel + 0.5) / vec2<f32>(seen_by.size) * 2.0 - 1.0) * vec2(c.wide, -c.high);
    return c.forward + c.right * q.x + c.up * q.y;
}

fn surface(c: Camera, turn: u32, pixel: vec2<u32>) -> Spot {
    let v = surfaces[turn * pixels() + pixel.y * seen_by.size.x + pixel.x];
    let depth = bitcast<f32>(v.x);
    if depth == 0.0 {
        return Spot();
    }
    return Spot(c.at + aim(c, vec2<f32>(pixel)) * depth, depth, unfolded(unpack2x16snorm(v.y)));
}

@compute @workgroup_size(8, 8)
fn find_surfaces(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= seen_by.size) {
        return;
    }
    let i = seen_by.turn * pixels() + id.y * seen_by.size.x + id.x;
    let d = textureLoad(eye_depth, id.xy, 0);
    let normal = textureLoad(eye_facing, id.xy, 0).xyz;
    // Nothing is there: the sky.
    if d == 0.0 || all(normal == vec3(0.0)) {
        surfaces[i] = vec2(0u);
        return;
    }
    surfaces[i] = vec2(bitcast<u32>(seen_by.camera.near / d), pack2x16snorm(folded(normalize(normal))));
}

// A way off a face, more often near the way it looks: what the ray brings back then counts as it is.
fn off_face(n: vec3<f32>, u: vec2<f32>) -> vec3<f32> {
    let z = 1.0 - 2.0 * u.x;
    let round = 2.0 * PI * u.y;
    let side = sqrt(max(0.0, 1.0 - z * z));
    return normalize(n * 1.0001 + vec3(side * cos(round), side * sin(round), z));
}

// Just off a seen surface: the depth it was found from is the coarser the farther it is.
fn just_off(s: Spot) -> vec3<f32> {
    return s.at + s.normal * (0.01 + 0.0005 * s.depth);
}

@compute @workgroup_size(8, 8)
fn bounce(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= seen_by.size) {
        return;
    }
    let i = id.y * seen_by.size.x + id.x;
    let s = surface(seen_by.camera, seen_by.turn, id.xy);
    if s.depth == 0.0 {
        hold(0u, i, Light());
        return;
    }
    shake(i, now.frame);
    // Evenly spread over time at a pixel, and unlike its neighbours'.
    let spot = vec2<f32>(id.xy);
    let weave = vec2(0.06711056, 0.00583715);
    let own = fract(52.9829189 * fract(vec2(dot(spot, weave), dot(spot.yx + 37.0, weave))));
    let u = fract(own + f32(now.frame % 4096u) * vec2(0.7548776662, 0.5698402910));
    let way = off_face(s.normal, u);
    let start = just_off(s);
    let light = brings(start, way, look(start, way, FAR));
    // Along the face only; 8/3 makes the mean of such rays the true slope, for light that changes evenly.
    let lean = (way - s.normal * dot(way, s.normal)) * (8.0 / 3.0);
    hold(0u, i, Light(light, lean, 0.0, 1.0));
}

// How much the grid around a place has heard of a change. A place that is only new says nothing of one.
fn doubt_near(q: vec3<f32>) -> f32 {
    for (var box = 0; box < BOXES; box++) {
        let cell = vec3<i32>(round(q / step_of(box) - STANDS));
        let row = row_of(box, cell);
        if all(bounced_grid.cells[row].xyz == cell) && bounced_grid.cells[row].w == 1 {
            return bounced_grid.light[row].light[1].w;
        }
    }
    return 0.0;
}

@compute @workgroup_size(8, 8)
fn keep(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= seen_by.size) {
        return;
    }
    let size = seen_by.size;
    let i = id.y * size.x + id.x;
    let beside = seen_by.turn * pixels() + i;
    let s = surface(seen_by.camera, seen_by.turn, id.xy);
    if s.depth == 0.0 {
        hold(kept_row(), i, Light());
        kept_beside[beside] = vec2(0.0);
        return;
    }
    // Where this place was in the last frame's picture, and what was kept there of the same surface.
    let c = seen_by.before;
    let v = s.at - c.at;
    let depth = dot(v, c.forward);
    var was = Light();
    var was_beside = vec2(0.0);
    var weight = 0.0;
    if depth > c.near && seen_by.frames > 0.0 {
        let q = vec2(dot(v, c.right) / c.wide, -dot(v, c.up) / c.high) / depth;
        let at = (q * 0.5 + 0.5) * vec2<f32>(size) - 0.5;
        let base = floor(at);
        let f = at - base;
        for (var k = 0; k < 4; k++) {
            let corner = vec2(k & 1, k >> 1u);
            let p = vec2<i32>(base) + corner;
            if any(p < vec2(0)) || any(p >= vec2<i32>(size)) {
                continue;
            }
            let o = surface(c, 1u - seen_by.turn, vec2<u32>(p));
            if o.depth == 0.0 || dot(o.normal, s.normal) < 0.9
                || abs(dot(o.at - s.at, s.normal)) > 0.01 * s.depth + 0.02 {
                continue;
            }
            let near = mix(1.0 - f, f, vec2<f32>(corner));
            let w = near.x * near.y + 1e-4;
            let j = u32(p.y) * size.x + u32(p.x);
            let l = light_at(kept_before(), j);
            was.color += l.color * w;
            was.lean += l.lean * w;
            was.frames += l.frames * w;
            was_beside += kept_beside[(1u - seen_by.turn) * pixels() + j] * w;
            weight += w;
        }
    }
    if weight > 0.01 {
        was.color /= weight;
        was.lean /= weight;
        was.frames /= weight;
        was_beside /= weight;
    }
    let inflow_now = inflow(s.at);
    if weight <= 0.01 || was.frames < 1.0 {
        // Seen for the first time: it starts from what the light grid knows of it, not from one ray.
        let known = from_grid(just_off(s), s.normal, now.eye);
        let bright = brightness(known);
        was = Light(known, vec3(0.0), 0.0, FIRST);
        was_beside = vec2(bright * bright, inflow_now);
    }

    var fresh = light_at(0u, i);
    // One ray that finds a lamp close by does not flash: it counts for no more than some times what is known.
    if was.frames > 3.0 {
        let most = 12.0 * brightness(was.color) + 0.05;
        fresh.color *= min(1.0, most / max(brightness(fresh.color), 1e-6));
    }
    // What was kept counts for as many frames as it still holds true.
    var frames = min(was.frames, seen_by.frames);
    if frames > 0.0 {
        let doubt = max(out_of_date(was_beside.y, inflow_now), doubt_near(s.at));
        // In doubt by d, the new ray is to count for d of the whole.
        frames = min(frames, (1.0 - doubt) / max(doubt, 1e-3));
    }
    frames = min(frames + 1.0, seen_by.frames);
    let part = 1.0 / max(frames, 1.0);
    let bright = brightness(fresh.color);
    let color = mix(was.color, fresh.color, part);
    let whole = brightness(color);
    // The lean is a mean over the light, so brighter rays count for more.
    let lean = mix(was.lean, fresh.lean, clamp(part * bright / max(whole, 1e-6), 0.0, 1.0));
    let square = mix(was_beside.x, bright * bright, part);
    hold(
        kept_row(),
        i,
        Light(color, lean, sqrt(max(square - whole * whole, 0.0) / max(frames, 1.0)), max(frames, 1.0)),
    );
    kept_beside[beside] = vec2(square, mix(was_beside.y, inflow_now, part));
}

// The smoothing, three times over, each with its pixels twice as far apart.
@compute @workgroup_size(8, 8)
fn smooth_near(@builtin(global_invocation_id) id: vec3<u32>) {
    smooth_over(id, 1, kept_row(), SMOOTH);
}

@compute @workgroup_size(8, 8)
fn smooth_wider(@builtin(global_invocation_id) id: vec3<u32>) {
    smooth_over(id, 2, SMOOTH, 4u);
}

@compute @workgroup_size(8, 8)
fn smooth_widest(@builtin(global_invocation_id) id: vec3<u32>) {
    smooth_over(id, 4, 4u, SMOOTH);
}

// Over near pixels of the same surface whose light is alike, as far as chance allows: from one row to
// another, with `step` pixels between those it takes.
fn smooth_over(id: vec3<u32>, step: i32, row: u32, to: u32) {
    if any(id.xy >= seen_by.size) {
        return;
    }
    let size = vec2<i32>(seen_by.size);
    let i = id.y * seen_by.size.x + id.x;
    let mine = light_at(row, i);
    let s = surface(seen_by.camera, seen_by.turn, id.xy);
    if s.depth == 0.0 {
        hold(to, i, mine);
        return;
    }
    var chance = 0.0;
    for (var k = 0; k < 9; k++) {
        let p = clamp(vec2<i32>(id.xy) + vec2(k % 3 - 1, k / 3 - 1), vec2(0), size - 1);
        let spread = light_at(row, u32(p.y * size.x + p.x)).spread;
        chance += spread * spread / 9.0;
    }
    let bright = brightness(mine.color);
    var alike = sqrt(chance) * 4.0 + 1e-4;
    // Too few frames to know how much is chance.
    if mine.frames < 6.0 {
        alike += 2.0 * bright + 0.02;
    }
    let pixel_wide = s.depth * 2.0 * seen_by.camera.high / f32(size.y);
    let falls = array<f32, 3>(0.375, 0.25, 0.0625);
    var weight = falls[0] * falls[0];
    var color = mine.color * weight;
    var lean = mine.lean * weight;
    var left = mine.spread * mine.spread * weight * weight;
    for (var y = -2; y <= 2; y++) {
        for (var x = -2; x <= 2; x++) {
            let p = vec2<i32>(id.xy) + vec2(x, y) * step;
            if (x == 0 && y == 0) || any(p < vec2(0)) || any(p >= size) {
                continue;
            }
            let o = surface(seen_by.camera, seen_by.turn, vec2<u32>(p));
            if o.depth == 0.0 {
                continue;
            }
            let l = light_at(row, u32(p.y * size.x + p.x));
            let off = abs(dot(o.at - s.at, s.normal)) / (pixel_wide * f32(step) + 0.01);
            let turned = pow(max(dot(s.normal, o.normal), 0.0), 32.0);
            let w = falls[abs(x)] * falls[abs(y)] * turned
                * exp(-off - abs(brightness(l.color) - bright) / alike);
            color += l.color * w;
            lean += l.lean * w;
            left += l.spread * l.spread * w * w;
            weight += w;
        }
    }
    hold(to, i, Light(color / weight, lean / weight, sqrt(left) / weight, mine.frames));
}

@compute @workgroup_size(8, 8)
fn show(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= seen_by.size) {
        return;
    }
    let l = light_at(SMOOTH, id.y * seen_by.size.x + id.x);
    let s = surface(seen_by.camera, seen_by.turn, id.xy);
    // How far from the eye, for the surfaces to know their own light by; 0 for the sky.
    let away = select(0.0, distance(s.at, seen_by.camera.at), s.depth > 0.0);
    textureStore(light_picture, id.xy, vec4(l.color, away));
    // What the pixels around it brought may lean out of its own face. 8/3 at most, by how it is made.
    let lean = l.lean - s.normal * dot(l.lean, s.normal);
    textureStore(lean_picture, id.xy, vec4(lean * (3.0 / 8.0), 0.0));
}
