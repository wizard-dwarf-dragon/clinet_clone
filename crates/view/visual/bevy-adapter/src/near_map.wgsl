// Draws one slice of the near map (near_map.rs): the depth of every object the picker listed, as
// seen from the sun or the moon. The records match world_table.rs and near_slices.rs.

struct Instance {
    place_x: vec4<f32>,
    place_y: vec4<f32>,
    place_z: vec4<f32>,
    mesh: u32,
    material: u32,
    visible: u32,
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

@group(0) @binding(0) var<storage, read> instances: array<Instance>;
@group(0) @binding(1) var<storage, read> slices: array<Slice, 4>;
@group(0) @binding(2) var<uniform> number: vec4<u32>;

@vertex
fn vertex(
    @location(0) position: vec3<f32>,
    @builtin(instance_index) object: u32,
) -> @builtin(position) vec4<f32> {
    let p = vec4(position, 1.0);
    let place_x = instances[object].place_x;
    let place_y = instances[object].place_y;
    let place_z = instances[object].place_z;
    let world = vec4(dot(place_x, p), dot(place_y, p), dot(place_z, p), 1.0);
    let slice = slices[number.x];
    let at = vec3(dot(slice.across, world), dot(slice.along, world), dot(slice.toward, world));
    // 1 nearest the body. What stands beyond the reach is drawn at it, and still casts.
    let depth = min((at.z + slice.radius) / (slice.radius + slice.reach), 1.0);
    return vec4(at.xy / slice.radius, depth, 1.0);
}
