// The passes that fill the lamp lists and the light grid.

@compute @workgroup_size(64)
fn list_lamps(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = i32(id.x);
    if i >= LISTS.x * LISTS.y * LISTS.z {
        return;
    }
    let cell = vec3(i % LISTS.x, i / (LISTS.x * LISTS.z), (i / LISTS.x) % LISTS.z);
    let low = vec3<f32>(cell + now.lists_from) * LIST_CELL;
    var reached: array<u32, 8>;
    for (var l = 0u; l < now.lamps; l++) {
        let off = lamps[l].at - clamp(lamps[l].at, low, low + LIST_CELL);
        if dot(off, off) < lamps[l].reach * lamps[l].reach {
            reached[l >> 5u] |= 1u << (l & 31u);
        }
    }
    lamp_lists[i] = reached;
}

const RAYS: u32 = 48u;
// A place is inside something when more than this share of its rays meet the backs of surfaces. Just past the
// corner of a room it is an eighth.
const INSIDE: f32 = 0.08;
// How much of a place's doubt is left the next time it asks.
const DOUBT_LEFT: f32 = 0.85;
// What each ray brought back, and in w what it met (`Landing.met`).
var<workgroup> brought: array<vec4<f32>, 48>;
var<workgroup> seen: array<f32, 48>;

// The rays of a place, evenly all around, turned another way each time.
fn ray_way(ray: u32, turn: vec2<f32>) -> vec3<f32> {
    let y = 1.0 - 2.0 * fract((f32(ray) + 0.5) / f32(RAYS) + turn.y);
    let round = f32(ray) * 2.39996323 + turn.x * 2.0 * PI;
    let side = sqrt(max(0.0, 1.0 - y * y));
    return vec3(side * cos(round), y, side * sin(round));
}

@compute @workgroup_size(48)
fn fill_grid(@builtin(workgroup_id) id: vec3<u32>, @builtin(local_invocation_index) me: u32) {
    let row = id.x * now.share + now.frame % now.share;
    if row >= u32(BOXES * PLACES) {
        return;
    }
    let box = i32(row) / PLACES;
    let k = i32(row) % PLACES;
    let slot = vec3(k % BOX.x, k / (BOX.x * BOX.z), (k / BOX.x) % BOX.z);
    let first = first_cell(box, now.eye);
    let cell = first + wrapped(slot - first, BOX);
    let step = step_of(box);
    let home = place_of(box, cell);
    shake(row, now.frame);
    let turn = vec2(roll(), roll());
    shake(row * 64u + me, now.frame);
    let way = ray_way(me, turn);
    let landing = look(home, way, FAR);
    brought[me] = vec4(brings(home, way, landing), f32(landing.met));
    // A back says the place is on the wrong side of it: it sees less far than that.
    let sees = landing.away * select(1.0, 0.2, landing.met == 2u);
    seen[me] = min(select(FAR, sees, landing.met != 0u), 1.8 * step);
    workgroupBarrier();

    let is_new = any(bounced_grid.cells[row].xyz != cell) || bounced_grid.cells[row].w == 0;
    if me < 32u {
        for (var t = me; t < 64u; t += 32u) {
            let toward = unfolded((vec2(f32(t % 8u), f32(t / 8u)) + 0.5) / 4.0 - 1.0);
            var sum = vec2(0.0);
            var weight = 0.0;
            for (var r = 0u; r < RAYS; r++) {
                let w = pow(max(dot(toward, ray_way(r, turn)), 0.0), 40.0);
                sum += vec2(seen[r], seen[r] * seen[r]) * w;
                weight += w;
            }
            if weight > 1e-3 {
                let was = unpack2x16float(bounced_grid.sight[row][t]);
                bounced_grid.sight[row][t] = pack2x16float(mix(was, sum / weight, select(now.blend, 1.0, is_new)));
            } else if is_new {
                bounced_grid.sight[row][t] = pack2x16float(vec2(1.8, 3.24 * step) * step);
            }
        }
    }
    if me == 32u {
        var light: array<vec3<f32>, 4>;
        var backs = 0.0;
        var open_now = 0.0;
        for (var r = 0u; r < RAYS; r++) {
            let d = ray_way(r, turn);
            light[0] += brought[r].rgb / f32(RAYS);
            light[1] += brought[r].rgb * d.x / f32(RAYS);
            light[2] += brought[r].rgb * d.y / f32(RAYS);
            light[3] += brought[r].rgb * d.z / f32(RAYS);
            backs += f32(brought[r].w == 2.0);
            open_now += f32(brought[r].w == 0.0) / f32(RAYS);
        }
        let was = bounced_grid.light[row].light;
        let inflow_now = inflow(home);
        // What the sources say has changed, and what the rays say: a door that opens changes no source.
        let is_now = brightness(light[0]);
        let was_then = brightness(was[0].rgb);
        let differs = abs(is_now - was_then) / max(max(is_now, was_then), 1e-5);
        // The share of the sky hardly varies by chance, so it tells of a door sooner than the light does.
        let open_was = was[3].w;
        let opened = max(abs(open_now - open_was) - 0.03, 0.0) / max(max(open_now, open_was), 0.05);
        // The doubt outlives the change by some rounds: what the first of them brings has itself bounced off
        // places that had not heard yet.
        let changed = max(
            out_of_date(was[0].w, inflow_now),
            max(smoothstep(0.5, 1.0, differs), smoothstep(0.2, 0.6, opened)),
        );
        let left = was[1].w * DOUBT_LEFT;
        let doubt = max(changed, left);
        var take = max(now.blend, doubt);
        if is_new {
            take = 1.0;
        }
        for (var i = 0u; i < 4u; i++) {
            bounced_grid.light[row].light[i] = vec4(mix(was[i].rgb, light[i], take), 0.0);
        }
        bounced_grid.light[row].light[0].w = mix(was[0].w, inflow_now, take);
        // A new place's first answer leans on neighbours as new as itself, and on the wide boxes.
        bounced_grid.light[row].light[1].w = select(doubt, 1.0, is_new);
        let behind = mix(was[2].w, backs / f32(RAYS), select(0.2, 1.0, is_new));
        bounced_grid.light[row].light[2].w = behind;
        bounced_grid.light[row].light[3].w = mix(open_was, open_now, take);
        // While it is new, what it finds differs from round to round as its neighbours do. That is no change in
        // the world, and nothing that was found elsewhere is in doubt by it.
        let still_new = is_new || (bounced_grid.cells[row].w == 3 && left > 0.05);
        let open = select(1, 3, still_new);
        bounced_grid.cells[row] = vec4(cell, select(open, 2, behind > INSIDE));
    }
}
