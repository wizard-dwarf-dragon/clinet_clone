// GPU skin palette (`WOW_GPU_SKIN=1`): one invocation per bone writes the rig's three rows
// (`rig_from_joint × inverse_bindpose`, the CPU path's `write_rig_worlds` arithmetic) straight
// into the shared light buffer's palette region. Inputs are the per-bone world matrices the CPU
// already composed (`rig_worlds`) and the rig's inverse bindposes, staged each frame for the
// dirty ranges only.

// One bone's upload: the world affine's three rows (columns of the matrix3, then the
// translation), then the inverse bindpose as a row-major 4x4. 7 vec4s a bone.
struct SkinUpload {
    world_row0: vec4<f32>,
    world_row1: vec4<f32>,
    world_row2: vec4<f32>,
    ibp0: vec4<f32>,
    ibp1: vec4<f32>,
    ibp2: vec4<f32>,
    ibp3: vec4<f32>,
}

struct SkinParams {
    // The dispatch's base bone index and bone count, and the palette region's first row word.
    base_bone: u32,
    bone_count: u32,
    palette_base_word: u32,
    _pad: u32,
}

@group(0) @binding(0) var<storage, read> uploads: array<SkinUpload>;
// The shared light buffer, bound as raw storage; `palette_base_word` is the palette region's
// offset in vec4 words.
@group(0) @binding(1) var<storage, read_write> palette: array<vec4<f32>>;
@group(0) @binding(2) var<uniform> params: SkinParams;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if (i >= params.bone_count) {
        return;
    }
    let u = uploads[params.base_bone + i];
    // world × ibp: the affine's three rows against the 4x4.
    let w0 = u.world_row0;
    let w1 = u.world_row1;
    let w2 = u.world_row2;
    let r0 = w0.x * u.ibp0 + w0.y * u.ibp1 + w0.z * u.ibp2 + w0.w * u.ibp3;
    let r1 = w1.x * u.ibp0 + w1.y * u.ibp1 + w1.z * u.ibp2 + w1.w * u.ibp3;
    let r2 = w2.x * u.ibp0 + w2.y * u.ibp1 + w2.z * u.ibp2 + w2.w * u.ibp3;
    // The CPU writes `rows[r] = [m3.x_axis.x, m3.y_axis.x, m3.z_axis.x, t.x]`, i.e. the matrix's
    // columns — the transpose of the above row-major multiply. Hand that transpose over here so
    // the GPU rows byte-match the CPU path.
    let base = params.palette_base_word + 3u * i;
    palette[base] = vec4<f32>(r0.x, r1.x, r2.x, r0.w);
    palette[base + 1u] = vec4<f32>(r0.y, r1.y, r2.y, r1.w);
    palette[base + 2u] = vec4<f32>(r0.z, r1.z, r2.z, r2.w);
}