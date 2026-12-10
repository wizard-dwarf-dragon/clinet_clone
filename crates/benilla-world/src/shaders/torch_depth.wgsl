// MODERN (lighting, step B2): the vertex-only depth pass for one light's cube face.
//
// Draws caster geometry straight from the GPU's own buffers — static_gx's recentred region
// meshes, the terrain cells, and the app's small rigid-part meshes — each with its own vertex
// layout (only the position is read). The draw's instance index picks its matrix: the face's
// reverse-Z `view_proj`, with a region's recentring origin folded in. No fragment stage: only
// depth is written (clear 0.0, GreaterEqual — reverse-Z). See `static_gx/torch_depth.rs` and
// `static_gx/torch_casters.rs`.

@group(0) @binding(0) var<storage, read> torch_mats: array<mat4x4<f32>>;

@vertex
fn vertex(
    @builtin(instance_index) instance: u32,
    @location(0) position: vec3<f32>,
) -> @builtin(position) vec4<f32> {
    return torch_mats[instance] * vec4<f32>(position, 1.0);
}
