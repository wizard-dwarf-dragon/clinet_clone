// Where each vertex of a near character is in the pose it is drawn in (ray_world.rs), by the same law
// as near_map.wgsl's `posed`, in the character's own space.

struct Ask {
    block: u32,
    base_vertex: u32,
    vertices: u32,
    to: u32,
    first_row: u32,
    stride: u32,
    joints: u32,
    weights: u32,
}

struct Words {
    at: array<u32>,
}

@group(0) @binding(0) var<storage, read> vertices: binding_array<Words>;
@group(0) @binding(1) var<storage, read> bones: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> posed: array<vec4<f32>>;
@group(1) @binding(0) var<uniform> ask: Ask;

fn word(i: u32) -> u32 {
    return vertices[ask.block].at[i];
}

@compute @workgroup_size(64)
fn pose(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= ask.vertices {
        return;
    }
    let start = (ask.base_vertex + id.x) * ask.stride;
    let p = vec4(
        bitcast<f32>(word(start)),
        bitcast<f32>(word(start + 1u)),
        bitcast<f32>(word(start + 2u)),
        1.0,
    );
    let pair = vec2(word(start + ask.joints), word(start + ask.joints + 1u));
    let joints = vec4(pair.x & 0xffffu, pair.x >> 16u, pair.y & 0xffffu, pair.y >> 16u);
    var at = vec3(0.0);
    for (var i = 0u; i < 4u; i++) {
        let weight = bitcast<f32>(word(start + ask.weights + i));
        let row = ask.first_row + 3u * joints[i];
        at += weight * vec3(dot(bones[row], p), dot(bones[row + 1u], p), dot(bones[row + 2u], p));
    }
    posed[ask.to + id.x] = vec4(at, 1.0);
}
