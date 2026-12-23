// Draws one slice of the near map (near_map.rs): the depth of every object the picker listed, as
// seen from the sun or the moon; or, in the same way, the world's depth as the camera sees it
// (eye.rs). The records match world_table.rs, near_slices.rs and near_map.rs.
// The one sway law (`wind_hook.wgsl`) is put in front of this text, and `Wind` is its record.

struct Instance {
    place_x: vec4<f32>,
    place_y: vec4<f32>,
    place_z: vec4<f32>,
    mesh: u32,
    material: u32,
    visible: u32,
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

struct Shown {
    slices: array<Slice, SLICES>,
    eye: vec3<f32>,
    body: u32,
    used: f32,
    movers: u32,
    seen_used: vec2<f32>,
    wind: Wind,
    // From a place measured from the eye to the camera's picture.
    eye_clip: mat4x4<f32>,
    bounced: u32,
}

@group(0) @binding(0) var<storage, read> instances: array<Instance>;
@group(0) @binding(1) var<storage, read> shown: Shown;
@group(0) @binding(2) var<uniform> number: vec4<u32>;

@group(0) @binding(3) var<storage, read> materials: array<Material>;
// Every posed object's bones, three rows each: the memory the picture's own models are posed from.
@group(0) @binding(4) var<storage, read> bones: array<vec4<f32>>;
// Every texture a cutout is cut to, with the way it repeats, by its row in the world table.
@group(1) @binding(0) var textures: binding_array<texture_2d<f32>>;
@group(1) @binding(1) var samplers: binding_array<sampler>;

// The alpha under which a cutout is see-through, the picture's own (224 / 255).
const SEE_THROUGH: f32 = 0.8784314;

// A point of an object's mesh, in the world.
fn in_world(object: u32, position: vec3<f32>) -> vec3<f32> {
    let p = vec4(position, 1.0);
    return vec3(
        dot(instances[object].place_x, p),
        dot(instances[object].place_y, p),
        dot(instances[object].place_z, p),
    );
}

// Row `i` of the matrix that bends a point which goes with `joints` by `weights`.
fn bent_row(object: u32, i: u32, joints: vec4<u32>, weights: vec4<f32>) -> vec4<f32> {
    let rows = instances[object].first_row + 3u * joints + i;
    return weights.x * bones[rows.x] + weights.y * bones[rows.y]
        + weights.z * bones[rows.z] + weights.w * bones[rows.w];
}

// A point of a posed object's mesh, in the world.
fn posed(object: u32, position: vec3<f32>, joints: vec4<u32>, weights: vec4<f32>) -> vec3<f32> {
    if instances[object].bones == 0u {
        return in_world(object, position);
    }
    let p = vec4(position, 1.0);
    return in_world(object, vec3(
        dot(bent_row(object, 0u, joints, weights), p),
        dot(bent_row(object, 1u, joints, weights), p),
        dot(bent_row(object, 2u, joints, weights), p),
    ));
}

// Where a point of the world falls in the slice's picture, or in the camera's, which is the number
// after the slices'.
fn in_slice(point: vec3<f32>) -> vec4<f32> {
    if number.x == SLICES {
        return shown.eye_clip * vec4(point - shown.eye, 1.0);
    }
    let world = vec4(point, 1.0);
    let slice = shown.slices[number.x];
    let at = vec3(dot(slice.across, world), dot(slice.along, world), dot(slice.toward, world));
    // 1 nearest the body. What stands beyond the reach is drawn at it, and still casts.
    let depth = min((at.z + slice.radius) / (slice.radius + slice.reach), 1.0);
    return vec4(at.xy / slice.radius, depth, 1.0);
}

@vertex
fn vertex(
    @location(0) position: vec3<f32>,
    @builtin(instance_index) object: u32,
) -> @builtin(position) vec4<f32> {
    return in_slice(in_world(object, position));
}

@vertex
fn posed_vertex(
    @location(0) position: vec3<f32>,
    @location(2) joints: vec4<u32>,
    @location(3) weights: vec4<f32>,
    @builtin(instance_index) object: u32,
) -> @builtin(position) vec4<f32> {
    return in_slice(posed(object, position, joints, weights));
}

// The same as the camera sees it, with where it is from the eye.
struct Seen {
    @builtin(position) at: vec4<f32>,
    @location(0) from_eye: vec3<f32>,
}

fn seen(point: vec3<f32>) -> Seen {
    return Seen(in_slice(point), point - shown.eye);
}

@vertex
fn eye_vertex(@location(0) position: vec3<f32>, @builtin(instance_index) object: u32) -> Seen {
    return seen(in_world(object, position));
}

@vertex
fn posed_eye_vertex(
    @location(0) position: vec3<f32>,
    @location(2) joints: vec4<u32>,
    @location(3) weights: vec4<f32>,
    @builtin(instance_index) object: u32,
) -> Seen {
    return seen(posed(object, position, joints, weights));
}

// Which way the triangle under a pixel looks, toward the eye: a triangle is flat, so this is exact.
fn facing(from_eye: vec3<f32>) -> vec4<f32> {
    let n = cross(dpdx(from_eye), dpdy(from_eye));
    let long = length(n);
    // Seen exactly along its edge: it looks at the eye as well as anywhere.
    let way = select(-normalize(from_eye), n / max(long, 1e-30), long > 1e-30);
    return vec4(select(way, -way, dot(way, from_eye) > 0.0), 0.0);
}

@fragment
fn eye_fragment(s: Seen) -> @location(0) vec4<f32> {
    return facing(s.from_eye);
}

struct Card {
    @builtin(position) at: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) texture: u32,
    @location(2) from_eye: vec3<f32>,
}

// A cutout: moved as the wind moves it in the picture, then cut to its texture's shape.
fn card(object: u32, at: vec3<f32>, uv: vec2<f32>) -> Card {
    let material = materials[instances[object].material];
    var point = at;
    if material.sways == 1u {
        point += tree_offset(point, instances[object].foot, shown.eye, shown.wind);
    }
    return Card(in_slice(point), uv, material.texture, point - shown.eye);
}

@vertex
fn card_vertex(
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @builtin(instance_index) object: u32,
) -> Card {
    return card(object, in_world(object, position), uv);
}

@vertex
fn posed_card_vertex(
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) joints: vec4<u32>,
    @location(3) weights: vec4<f32>,
    @builtin(instance_index) object: u32,
) -> Card {
    return card(object, posed(object, position, joints, weights), uv);
}

@fragment
fn card_fragment(card: Card) {
    if textureSample(textures[card.texture], samplers[card.texture], card.uv).a < SEE_THROUGH {
        discard;
    }
}

@fragment
fn eye_card_fragment(card: Card) -> @location(0) vec4<f32> {
    let way = facing(card.from_eye);
    if textureSample(textures[card.texture], samplers[card.texture], card.uv).a < SEE_THROUGH {
        discard;
    }
    return way;
}
