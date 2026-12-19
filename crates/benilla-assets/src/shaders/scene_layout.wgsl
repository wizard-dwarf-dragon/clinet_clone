#define_import_path benilla::scene_layout

// The scene inputs' GPU layout and bindings, declared ONCE. Only `scene.wgsl` (the frame's light)
// and `model_regions.wgsl` (the per-model regions that ride the same buffer) read these names;
// every other shader asks those two modules questions and never indexes a row or names a binding.
//
// The bindings live in the group the pipeline names with the shader def `SCENE_GROUP`: a Bevy
// material's own group (`MATERIAL_BIND_GROUP`), the static pass's group 2, the effect pass's
// group 1. Their numbers are the same everywhere (`benilla_assets::scene_inputs`):
//   88 the near map (sun and moon), 89 where its slices are,
//   90 the light blob, 91 the light-shadow atlas, 92 its comparison sampler, 93 its table.
// A pipeline binds only what its shaders use; the static pass and the surface materials bind all
// of them, the water and the passes in the air what the sun's shadow needs, the far terrain and the
// particle pass the blob alone.
//
// A pass without Bevy's view group binds the old shadow map here too (84, 85), under
// `OLD_MAP_IN_SCENE_GROUP`; both go with that map in step L3.3.
//
// The blob is packed by `lighting::global_light` (header + point rows, `pack_header_rows` /
// `pack_point_rows`, from `render_records::{FrameLight, LightTable}`), the `MonkeyFrame` block
// (`lighting/monkey_frame.rs`), the rain shelter grid (`weather/shelter.rs`) and the per-model
// regions (`rig_palette.rs` and its chain). Its byte layout is unchanged since M1: the Rust
// offsets (`LightStd430`, the region chain) read the same bytes.

#import benilla::monkey_frame::MonkeyFrame
#import benilla::light_shadow::TorchTable
#import benilla::shadow_hook::NearSlices
#ifdef OLD_MAP_IN_SCENE_GROUP
#import bevy_pbr::mesh_view_types::Lights
#endif

// The frame's light: rows 0-20, the point table, the frame settings and the rain shelter grid.
// Row 17, field by field.
struct NightRow {
    night: f32,     // the night fraction (1 overnight, 0 by day)
    glow_tier: f32, // the `bloom` glow tier: 0 Off, 1, 2 (FrameLight.glow_tier)
    _free_z: f32,
    _free_w: f32,
}

struct FrameRows {
    sky: vec4<f32>,          // 0  rgb the sky's light (linear); w unread
    sun: vec4<f32>,          // 1  rgb the sun's light (linear, after the air); w unread
    sun_dir: vec4<f32>,      // 2  xyz the sun's TRAVEL direction (to-sun = −xyz); w directional on
    world: vec4<f32>,        // 3  x 1 in the world, 0 in an off-world view (no near map there)
    fog: vec4<f32>,          // 4  rgb the scene fog (gamma); w fog on (> 0.5)
    fog_params: vec4<f32>,   // 5  x start yd, y end yd, z the signed +sun/−moon shadow weight, w farclip
    moon: vec4<f32>,         // 6  rgb the moon's light (linear, after the air); w unread
    moon_dir: vec4<f32>,     // 7  xyz the moon's TRAVEL direction (unit; to-moon = −xyz); w unread
    _reserved: array<vec4<f32>, 5>, // 8-12 free
    // 13-16: the water's colour swatches (river shallow, deep; ocean shallow, deep; w = alpha).
    // Not frame light: they ride here until step W3 moves water's inputs.
    water: array<vec4<f32>, 4>,
    night: NightRow,         // 17 the night fraction and the glow tier
    room_fog: vec4<f32>,     // 18 rgb the camera's room fog (gamma); w fog on (LEFTOVERS row 21)
    room_fog_params: vec4<f32>, // 19 x start yd, y end yd, z the sun shadow's reach yd; w free
    point_count: vec4<f32>,  // 20 x the live point lights
    // Two rows a light, nearest the camera first: `[pos.xyz, reach yd]`, `[rgb, shadow slot + 1]`.
    points: array<vec4<f32>, 512>,
    settings: MonkeyFrame,   // the frame's live settings (monkey_frame.wgsl)
    // The rain-occlusion grid: `[origin_x, origin_z, 1/cell, active]`, `[base_y, cells per side,
    // 0, 0]`, then one packed word a cell (wet_hook.wgsl).
    shelter_hdr: vec4<f32>,
    shelter_cfg: vec4<f32>,
    shelter: array<u32, 16384>,
}

// The per-model regions (sizes mirrored in rig_palette.rs, instance_tint.rs, mat_anim_table.rs,
// straddle.rs): model data that shares the buffer, not frame light (`model_regions.wgsl`).
struct ModelRegions {
    // Per rig slot: the base bone index into `palettes`.
    rig_table: array<u32, 2048>,
    // Per rig slot: the CM2 body tint packed `0xFFRRGGBB`; 0 is identity.
    rig_tint: array<u32, 2048>,
    // Per rig slot: the world origin its palette rows are measured from.
    rig_origin: array<vec4<f32>, 2048>,
    // The mat-anim rows, row 0 zero: a UV-scroll delta (xy), a tint delta (xyz), a texture
    // transform `[cos − 1, sin, sx − 1, sy − 1]` or a UI cell.
    matanim: array<vec4<f32>, 2048>,
    // Per rig slot, the straddle waterline: x its world height (Bevy Y), y the side the near copy
    // keeps (+1 above, −1 below, 0 not straddling).
    water_clip: array<vec2<f32>, 2048>,
}

// The whole buffer. Both parts are fixed-size and 16-aligned, so the nesting keeps every byte where
// the flat layout had it; the palettes, the one runtime-sized array, must close the outer struct.
struct LightBlob {
    frame: FrameRows,
    models: ModelRegions,
    // 3 rows per bone: `rig_from_joint × inverse_bindpose`, from the rig's own origin.
    palettes: array<vec4<f32>>,
}

@group(#{SCENE_GROUP}) @binding(90) var<storage, read> blob: LightBlob;
// The light-shadow atlas (Depth32, reverse-Z), its comparison sampler and its table.
@group(#{SCENE_GROUP}) @binding(88) var near_map: texture_depth_2d_array;
@group(#{SCENE_GROUP}) @binding(89) var<storage, read> near_slices: NearSlices;
#ifdef OLD_MAP_IN_SCENE_GROUP
@group(#{SCENE_GROUP}) @binding(84) var<uniform> old_lights: Lights;
@group(#{SCENE_GROUP}) @binding(85) var old_map: texture_depth_2d_array;
#endif
@group(#{SCENE_GROUP}) @binding(91) var shadow_atlas: texture_depth_2d_array;
@group(#{SCENE_GROUP}) @binding(92) var shadow_sampler: sampler_comparison;
@group(#{SCENE_GROUP}) @binding(93) var<storage, read> shadow_table: TorchTable;
