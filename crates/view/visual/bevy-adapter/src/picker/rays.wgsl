// Asks the ray world (ray_world.rs) what a ray meets. Put in front of every pass that sends rays. The
// records match world_table.rs, picker.rs and ray_world.rs.

struct Instance {
    place_x: vec4<f32>,
    place_y: vec4<f32>,
    place_z: vec4<f32>,
    mesh: u32,
    material: u32,
    visible: u32,
    mover: u32,
    foot: vec3<f32>,
    first_row: u32,
    bones: u32,
    reach: f32,
    // The thing it is a part of; 0 for none.
    belongs_to: u32,
    unused: u32,
}

struct Material {
    casts: u32, // 0 nothing, 1 the whole surface, 2 where its texture is not see-through
    texture: u32,
    sways: u32,
    two_sided: u32,
    // The share of light it sends back.
    color: vec3<f32>,
    unused: u32,
}

struct Mesh {
    low_x: f32, low_y: f32, low_z: f32,
    first_index: u32,
    high_x: f32, high_y: f32, high_z: f32,
    index_count: u32,
    base_vertex: i32,
    block: u32,
    vertex_count: u32,
    unused: u32,
}

struct Block {
    stride: u32,
    uv: u32,
    short: u32,
    unused: u32,
}

struct Words {
    at: array<u32>,
}

@group(0) @binding(0) var ray_world: acceleration_structure;
// Each piece: its object's row, and its first posed vertex.
@group(0) @binding(1) var<storage, read> pieces: array<vec2<u32>>;
@group(0) @binding(2) var<storage, read> instances: array<Instance>;
@group(0) @binding(3) var<storage, read> materials: array<Material>;
@group(0) @binding(4) var<storage, read> meshes: array<Mesh>;
@group(0) @binding(5) var<storage, read> blocks: array<Block>;
@group(0) @binding(6) var<storage, read> vertices: binding_array<Words>;
@group(0) @binding(7) var<storage, read> indices: binding_array<Words>;
@group(0) @binding(8) var<storage, read> posed: array<vec4<f32>>;
@group(1) @binding(0) var textures: binding_array<texture_2d<f32>>;
@group(1) @binding(1) var samplers: binding_array<sampler>;

const NONE: u32 = 0xffffffffu;
// The alpha under which a cutout is see-through, the picture's own (224 / 255).
const SEE_THROUGH: f32 = 0.8784314;
// As far as any ray goes (yards).
const FAR: f32 = 3000.0;
// A ray goes on past at most this many pieces that do not count.
const MOST_PASSED: u32 = 8u;

fn vertex_word(block: u32, i: u32) -> u32 {
    return vertices[block].at[i];
}

fn index_word(block: u32, i: u32) -> u32 {
    return indices[block].at[i];
}

// The three vertices of a triangle, counted in its block's memory without the mesh's own start.
fn corners(mesh: Mesh, triangle: u32) -> vec3<u32> {
    let first = mesh.first_index + 3u * triangle;
    var c: vec3<u32>;
    if blocks[mesh.block].short == 1u {
        for (var i = 0u; i < 3u; i++) {
            let at = first + i;
            c[i] = (index_word(mesh.block, at >> 1u) >> (16u * (at & 1u))) & 0xffffu;
        }
    } else {
        for (var i = 0u; i < 3u; i++) {
            c[i] = index_word(mesh.block, first + i);
        }
    }
    return c;
}

fn corner_place(mesh: Mesh, posed_from: u32, corner: u32) -> vec3<f32> {
    if posed_from != NONE {
        return posed[posed_from + corner].xyz;
    }
    let at = (u32(mesh.base_vertex) + corner) * blocks[mesh.block].stride;
    return vec3(
        bitcast<f32>(vertex_word(mesh.block, at)),
        bitcast<f32>(vertex_word(mesh.block, at + 1u)),
        bitcast<f32>(vertex_word(mesh.block, at + 2u)),
    );
}

fn corner_uv(mesh: Mesh, corner: u32) -> vec2<f32> {
    let block = blocks[mesh.block];
    let at = (u32(mesh.base_vertex) + corner) * block.stride + block.uv;
    return vec2(
        bitcast<f32>(vertex_word(mesh.block, at)),
        bitcast<f32>(vertex_word(mesh.block, at + 1u)),
    );
}

fn alpha_of(texture: u32, uv: vec2<f32>) -> f32 {
    return textureSampleLevel(textures[texture], samplers[texture], uv, 0.0).a;
}

// Whether a cutout is there, where a ray crosses its card.
fn is_leaf(piece: u32, triangle: u32, share: vec2<f32>) -> bool {
    let object = pieces[piece].x;
    if object == NONE {
        return false;
    }
    let material = materials[instances[object].material];
    let mesh = meshes[instances[object].mesh];
    if material.casts == 0u || blocks[mesh.block].uv == NONE {
        return false;
    }
    let c = corners(mesh, triangle);
    let uv = corner_uv(mesh, c.x) * (1.0 - share.x - share.y)
        + corner_uv(mesh, c.y) * share.x
        + corner_uv(mesh, c.z) * share.y;
    return alpha_of(material.texture, uv) >= SEE_THROUGH;
}

fn meet(start: vec3<f32>, way: vec3<f32>, near: f32, far: f32, flags: u32) -> RayIntersection {
    var ray: ray_query;
    rayQueryInitialize(&ray, ray_world, RayDesc(flags, 0xffu, near, far, start, way));
    while rayQueryProceed(&ray) {
        let c = rayQueryGetCandidateIntersection(&ray);
        if c.kind == RAY_QUERY_INTERSECTION_TRIANGLE
            && is_leaf(c.instance_custom_data + c.geometry_index, c.primitive_index, c.barycentrics) {
            rayQueryConfirmIntersection(&ray);
        }
    }
    return rayQueryGetCommittedIntersection(&ray);
}

fn object_met(met: RayIntersection) -> u32 {
    return pieces[met.instance_custom_data + met.geometry_index].x;
}

// Whether anything that counts stands within `far` of `from`. `passing` is a thing whose own body does
// not count, 0 for none.
fn blocked(start: vec3<f32>, way: vec3<f32>, far: f32, passing: u32) -> bool {
    var near = 0.0;
    var flags = RAY_FLAG_TERMINATE_ON_FIRST_HIT;
    for (var i = 0u; i < MOST_PASSED; i++) {
        let met = meet(start, way, near, far, flags);
        if met.kind == RAY_QUERY_INTERSECTION_NONE {
            return false;
        }
        let object = object_met(met);
        if object != NONE && (passing == 0u || instances[object].belongs_to != passing) {
            return true;
        }
        // Any piece did, and it does not count: now go through them one by one.
        if flags == RAY_FLAG_TERMINATE_ON_FIRST_HIT {
            flags = RAY_FLAG_NONE;
        } else {
            near = met.t * 1.0001 + 0.0005;
        }
    }
    return false;
}

struct Landing {
    // 0 nothing met, 1 the front of a surface, 2 its back.
    met: u32,
    away: f32,
    // Toward the side the ray came from.
    normal: vec3<f32>,
    // The share of light the surface sends back.
    color: vec3<f32>,
}

fn look(start: vec3<f32>, way: vec3<f32>, far: f32) -> Landing {
    var near = 0.0;
    for (var i = 0u; i < MOST_PASSED; i++) {
        let met = meet(start, way, near, far, RAY_FLAG_NONE);
        if met.kind == RAY_QUERY_INTERSECTION_NONE {
            return Landing();
        }
        let piece = pieces[met.instance_custom_data + met.geometry_index];
        if piece.x == NONE {
            near = met.t * 1.0001 + 0.0005;
            continue;
        }
        let instance = instances[piece.x];
        let mesh = meshes[instance.mesh];
        let material = materials[instance.material];
        let c = corners(mesh, met.primitive_index);
        let a = corner_place(mesh, piece.y, c.x);
        let u = corner_place(mesh, piece.y, c.y) - a;
        let v = corner_place(mesh, piece.y, c.z) - a;
        let turned_u = vec3(dot(instance.place_x.xyz, u), dot(instance.place_y.xyz, u), dot(instance.place_z.xyz, u));
        let turned_v = vec3(dot(instance.place_x.xyz, v), dot(instance.place_y.xyz, v), dot(instance.place_z.xyz, v));
        let normal = normalize(cross(turned_u, turned_v));
        let front = dot(normal, way) < 0.0;
        return Landing(
            select(2u, 1u, front || material.two_sided == 1u),
            met.t,
            select(-normal, normal, front),
            material.color,
        );
    }
    return Landing();
}
