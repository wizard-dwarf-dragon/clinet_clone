// Builds one level of a near map slice's pyramid (near_map.rs, docs/architecture/l3-sun-shadows.md,
// section 9): each texel keeps the depth nearest the body of the 2 x 2 texels below it, so that one
// texel says whether anything in its square could stand in the way. Where the level below has an odd
// side, the last texel takes in the row or column left over.

@group(0) @binding(0) var below: texture_depth_2d;

@vertex
fn vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.5, 1.0);
}

@fragment
fn fragment(@builtin(position) at: vec4<f32>) -> @builtin(frag_depth) f32 {
    let here = vec2<i32>(at.xy);
    let last = vec2<i32>(textureDimensions(below)) - vec2<i32>(1);
    let low = 2 * here;
    let high = select(min(low + vec2<i32>(1), last), last, here == (last + vec2<i32>(1)) / 2 - vec2<i32>(1));
    // 1 is nearest the body.
    var nearest = 0.0;
    for (var y = low.y; y <= high.y; y += 1) {
        for (var x = low.x; x <= high.x; x += 1) {
            nearest = max(nearest, textureLoad(below, vec2<i32>(x, y), 0));
        }
    }
    return nearest;
}
