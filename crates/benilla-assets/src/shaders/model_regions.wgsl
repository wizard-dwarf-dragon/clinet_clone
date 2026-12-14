#define_import_path benilla::model_regions

// The per-model regions that ride the scene light buffer (`scene_layout.wgsl`'s `ModelRegions`
// and the bone palettes): model data, not frame light. Only the model shader reads them. They
// share the buffer for now; the split comes when models move behind the renderer interface.

#import benilla::scene_layout::blob

// Rig `slot`'s first bone row in the palettes.
fn rig_base(slot: u32) -> u32 {
    return blob.models.rig_table[slot];
}

// Palette row `i` (3 rows a bone: `rig_from_joint × inverse_bindpose`).
fn palette_row(i: u32) -> vec4<f32> {
    return blob.palettes[i];
}

// The world origin rig `slot`'s palette rows are measured from.
fn rig_origin(slot: u32) -> vec3<f32> {
    return blob.models.rig_origin[slot].xyz;
}

// Rig `slot`'s CM2 body tint, packed `0xFFRRGGBB`; 0 is identity.
fn rig_tint(slot: u32) -> u32 {
    return blob.models.rig_tint[slot];
}

// Mat-anim row `i` (row 0 is zero): a UV scroll, a tint delta, a texture transform or a UI cell.
fn mat_anim(i: u32) -> vec4<f32> {
    return blob.models.matanim[i];
}

// Rig `slot`'s straddle waterline: x its height (Bevy Y), y the side the near copy keeps.
fn water_clip(slot: u32) -> vec2<f32> {
    return blob.models.water_clip[slot];
}
