// GPU-skinned shadow caster: one per animated unit part. It carries the part's own skinned mesh and
// MeshTag and skins in the VERTEX stage from the shared light buffer's rig palette — the same rows
// `wow_model.wgsl` reads — so the character shadow lane spends no per-frame CPU skinning and uploads
// no merged mesh. The forward pass discards it (invisible to the camera); the prepass, which is the
// directional-light shadow pass, writes depth from the skinned position.
//
// The palette region offsets are pushed as shader defs by
// `shadow_core::SkinnedShadowCasterMaterial::specialize` from `benilla_world::rig_palette`, so this
// file needs no copy of the huge `WowLight` layout: it reads the tail as a flat `array<f32>`.
#import bevy_pbr::{
    mesh_functions,
    mesh_view_bindings::view,
    prepass_io::{VertexOutput},
    view_transformations::position_world_to_clip,
}

// Bevy's standard vertex locations (position @0) plus the owned-palette joints at 10/11, exactly
// the layout `SkinnedShadowCasterMaterial::specialize` binds.
struct CasterVertex {
    @builtin(instance_index) instance_index: u32,
    @location(0) position: vec3<f32>,
    @location(10) joint_indices: vec4<u32>,
    @location(11) joint_weights: vec4<f32>,
}

@group(#{MATERIAL_BIND_GROUP}) @binding(90) var<storage, read> rig_buf: array<f32>;

// Byte offsets of the slot-keyed regions, divided by 4 to index the flat f32 array.
const RIG_TABLE_F: u32 = #{WOW_RIG_TABLE_OFF} / 4u;
const RIG_ORIGIN_F: u32 = #{WOW_RIG_ORIGIN_OFF} / 4u;
const PALETTE_F: u32 = #{WOW_PALETTE_OFF} / 4u;

fn rig_slot(instance_index: u32) -> u32 {
    return (mesh_functions::get_tag(instance_index) >> 19u) & 0x7ffu;
}

// Palette row `row` (0..2) of bone `bone`, as the model shader's `palettes[3*bone + row]`.
fn palette_row(bone: u32, row: u32) -> vec4<f32> {
    let o = PALETTE_F + 4u * (3u * bone + row);
    return vec4<f32>(rig_buf[o], rig_buf[o + 1u], rig_buf[o + 2u], rig_buf[o + 3u]);
}

@vertex
fn vertex(v: CasterVertex) -> VertexOutput {
    var out: VertexOutput;
    let slot = rig_slot(v.instance_index);
    let base = u32(rig_buf[RIG_TABLE_F + slot]);
    let w = v.joint_weights;
    let b0 = base + v.joint_indices.x;
    let b1 = base + v.joint_indices.y;
    let b2 = base + v.joint_indices.z;
    let b3 = base + v.joint_indices.w;
    let r0 = w.x * palette_row(b0, 0u) + w.y * palette_row(b1, 0u)
        + w.z * palette_row(b2, 0u) + w.w * palette_row(b3, 0u);
    let r1 = w.x * palette_row(b0, 1u) + w.y * palette_row(b1, 1u)
        + w.z * palette_row(b2, 1u) + w.w * palette_row(b3, 1u);
    let r2 = w.x * palette_row(b0, 2u) + w.y * palette_row(b1, 2u)
        + w.z * palette_row(b2, 2u) + w.w * palette_row(b3, 2u);
    // r0/r1/r2 are the affine's rows; a WGSL matrix is column-major (as in `wow_skin_model`).
    let frame = mat4x4<f32>(
        vec4<f32>(r0.x, r1.x, r2.x, 0.0),
        vec4<f32>(r0.y, r1.y, r2.y, 0.0),
        vec4<f32>(r0.z, r1.z, r2.z, 0.0),
        vec4<f32>(r0.w, r1.w, r2.w, 1.0),
    );
    let origin = vec3<f32>(
        rig_buf[RIG_ORIGIN_F + 4u * slot],
        rig_buf[RIG_ORIGIN_F + 4u * slot + 1u],
        rig_buf[RIG_ORIGIN_F + 4u * slot + 2u],
    );
    // Camera-relative like `wow_model.wgsl`, so no f32 product mixes the ~9 k yd origin with a
    // local position.
    let p_cam = (frame * vec4<f32>(v.position, 1.0)).xyz + (origin - view.world_position);
    out.world_position = vec4<f32>(p_cam + view.world_position, 1.0);
    out.position = position_world_to_clip(out.world_position.xyz);
    return out;
}

// Invisible to the camera's forward pass; the shadow map renders through the prepass instead.
@fragment
fn fragment() -> @location(0) vec4<f32> {
    discard;
    return vec4<f32>(0.0);
}
