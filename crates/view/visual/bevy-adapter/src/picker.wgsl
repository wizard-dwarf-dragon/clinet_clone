// The picker (docs/architecture/l3-sun-shadows.md): for every slice of the near map, which objects
// of the world table it needs, and which the camera sees
// (docs/architecture/sky-occlusion.md), written as a draw list the graphics card then follows by itself.
// The records match world_table.rs, near_slices.rs and picker.rs.

struct Instance {
    place_x: vec4<f32>,
    place_y: vec4<f32>,
    place_z: vec4<f32>,
    mesh: u32,
    material: u32,
    visible: u32,
    // 1 for a mover, as every posed object is: drawn each frame over a copy of the kept picture, never into it.
    mover: u32,
    foot: vec3<f32>,
    // A posed object's bones: their first row, how many (0: not posed), and how far they carry it.
    first_row: u32,
    bones: u32,
    reach: f32,
    belongs_to: u32,
    unused: u32,
}

struct Material {
    casts: u32, // 0 nothing, 1 the whole surface, 2 where its texture is not see-through
    texture: u32,
    sways: u32,
    two_sided: u32,
    color: vec3<f32>,
    unused: u32,
}

struct Mesh {
    low_x: f32, low_y: f32, low_z: f32,
    first_index: u32,
    high_x: f32, high_y: f32, high_z: f32,
    // 0 until the shape is on the graphics card.
    index_count: u32,
    base_vertex: i32,
    // Which pair of vertex and index memory it is in.
    block: u32,
    vertex_count: u32,
    unused: u32,
}

struct Slice {
    across: vec4<f32>,
    along: vec4<f32>,
    toward: vec4<f32>,
    radius: f32,
    smallest: f32,
    reach: f32,
    texel: f32,
}

// The close-up, then the view's four.
const SLICES: u32 = 5u;

struct Pick {
    instances: u32,
    // Two a block: its solid shapes, then its cutouts.
    parts: u32,
    // Room for draws in each slice.
    room: u32,
    // Which slices to pick still things for: bit i for slice i. The others keep their pictures.
    redraw: u32,
    // Which slices to pick movers for.
    movers: u32,
    // How far the wind carries a leaf at most (yd); 0, and leaves are still things.
    sway: f32,
    unused_0: u32,
    unused_1: u32,
    slices: array<Slice, SLICES>,
    // The sides of what the camera sees: a point is inside where each gives 0 or more.
    eye: array<vec4<f32>, 6>,
}

struct Draw {
    index_count: u32,
    instance_count: u32,
    first_index: u32,
    base_vertex: i32,
    first_instance: u32,
}

@group(0) @binding(0) var<uniform> pick: Pick;
@group(0) @binding(1) var<storage, read> instances: array<Instance>;
@group(0) @binding(2) var<storage, read> meshes: array<Mesh>;
@group(0) @binding(3) var<storage, read> materials: array<Material>;
// Where each part's draws start within a slice's room.
@group(0) @binding(4) var<storage, read> part_start: array<u32>;
@group(0) @binding(5) var<storage, read_write> draws: array<Draw>;
@group(0) @binding(6) var<storage, read_write> counts: array<atomic<u32>>;

// An object's box in the world: its middle and its three half sides.
struct Box {
    centre: vec4<f32>,
    x: vec3<f32>,
    y: vec3<f32>,
    z: vec3<f32>,
}

fn box_of(object: Instance, mesh: Mesh) -> Box {
    var low = vec3(mesh.low_x, mesh.low_y, mesh.low_z);
    var high = vec3(mesh.high_x, mesh.high_y, mesh.high_z);
    if object.bones > 0u {
        low = vec3(-object.reach);
        high = vec3(object.reach);
    }
    let middle = vec4(0.5 * (low + high), 1.0);
    let half_size = 0.5 * (high - low);
    return Box(
        vec4(
            dot(object.place_x, middle),
            dot(object.place_y, middle),
            dot(object.place_z, middle),
            1.0,
        ),
        half_size.x * vec3(object.place_x.x, object.place_y.x, object.place_z.x),
        half_size.y * vec3(object.place_x.y, object.place_y.y, object.place_z.y),
        half_size.z * vec3(object.place_x.z, object.place_y.z, object.place_z.z),
    );
}

// How far a box reaches from its middle along `way`.
fn box_reach(b: Box, way: vec3<f32>) -> f32 {
    return abs(dot(way, b.x)) + abs(dot(way, b.y)) + abs(dot(way, b.z));
}

// Puts object `row` at the end of its part of list `list`.
fn add(list: u32, row: u32, mesh: Mesh, casts: u32) {
    let part = 2u * mesh.block + casts - 1u;
    let n = atomicAdd(&counts[list * pick.parts + part], 1u);
    draws[list * pick.room + part_start[part] + n] =
        Draw(mesh.index_count, 1u, mesh.first_index, mesh.base_vertex, row);
}

// What the camera sees, still things and movers alike: the last list.
@compute @workgroup_size(64)
fn eye(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= pick.instances {
        return;
    }
    let object = instances[id.x];
    let material = materials[object.material];
    let mesh = meshes[object.mesh];
    if object.visible == 0u || material.casts == 0u || mesh.index_count == 0u {
        return;
    }
    let b = box_of(object, mesh);
    let sway = f32(material.sways) * pick.sway;
    for (var i = 0u; i < 6u; i += 1u) {
        let side = pick.eye[i];
        if dot(side, b.centre) + box_reach(b, side.xyz) + sway < 0.0 {
            return;
        }
    }
    add(2u * SLICES, id.x, mesh, material.casts);
}

// Two lists a slice: id.z 0 the still things, 1 the movers.
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let wanted = select(pick.redraw, pick.movers, id.z == 1u);
    if id.x >= pick.instances || ((wanted >> id.y) & 1u) == 0u {
        return;
    }
    let object = instances[id.x];
    let material = materials[object.material];
    let sway = f32(material.sways) * pick.sway;
    // What sways is a mover too.
    let mover = select(object.mover, 1u, sway > 0.0);
    if object.visible == 0u || material.casts == 0u || mover != id.z {
        return;
    }
    let mesh = meshes[object.mesh];
    if mesh.index_count == 0u {
        return;
    }
    let b = box_of(object, mesh);
    let slice = pick.slices[id.y];
    if dot(b.x, b.x) + dot(b.y, b.y) + dot(b.z, b.z) < slice.smallest * slice.smallest {
        return;
    }
    let at = vec3(
        dot(slice.across, b.centre),
        dot(slice.along, b.centre),
        dot(slice.toward, b.centre),
    );
    let reach = vec3(
        box_reach(b, slice.across.xyz),
        box_reach(b, slice.along.xyz),
        box_reach(b, slice.toward.xyz),
    ) + sway;
    // Out to the side, or wholly past the slice as the light travels. An object between the slice
    // and the body is kept, however far: its shadow falls into the slice.
    if abs(at.x) > slice.radius + reach.x || abs(at.y) > slice.radius + reach.y
        || at.z + reach.z < -slice.radius {
        return;
    }
    add(id.z * SLICES + id.y, id.x, mesh, material.casts);
}
