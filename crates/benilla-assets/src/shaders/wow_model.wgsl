// The model pass for M2, WMO and ground-clutter meshes. Every lit batch takes the one linear law
// (`light_hook::exterior_light`): the sun with its shadow map, the sky hemisphere, every light in
// the table per pixel (`scene_points`), each with its own shadow; unlit batches emit
// (`light_hook::emitted`). Fog and the framebuffer are still gamma (the HDR frame comes in step H).
// Ported from WarcraftXL (https://github.com/WarcraftXL) by iThorgrim — module
// wxl-experimental-wind, grass/GrassWind.cpp (grass vertex displacement seam).

#import bevy_pbr::{
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::alpha_discard,
    pbr_bindings,
    forward_io::VertexOutput,
    mesh_view_bindings::{lights, view},
    shadows,
    mesh_functions,
}
// MONKEY (shadow hook): the realtime directional-shadow term (fetch + edge/night fade) lives here.
#import benilla::shadow_hook
// GFX (moonlight): the additive moon term.
#import benilla::moonlight_hook
// MONKEY (p0 MonkeyFrame): the programme block's struct, mirrored after the point table.
#import benilla::monkey_frame
// MONKEY (wet): rain on surfaces (wet_hook.wgsl).
#import benilla::wet_hook
// MONKEY (p0 fog hook): the one distance-fog law every receiver calls.
#import benilla::fog_hook
// MONKEY (post): shared tier-gated HDR emission; Off is an exact identity.
#import benilla::emissive_hook
// MONKEY (wind): WarcraftXL-derived grass motion and the matching tree fade-twin motion.
#import benilla::wind_hook
// GFX (parallax): the relief march (parallax_hook.wgsl), shared with terrain and static_gx.
#import benilla::parallax_hook
// MODERN (lighting): the shared linear light recipe.
#import benilla::light_hook

// bevy_pbr 0.18.1's `forward_io::FragmentOutput`. No depth output: a fragment depth write costs
// the pipeline early-Z, so the sky lane pins its depth in the vertex stage.
struct WowFragOut {
    @location(0) color: vec4<f32>,
}

// Per-material uniforms at binding 100, in `WowModelExt`'s field order (materials.rs).
//   clutter_fade: x = plateau-end view depth (yd, 0.75·far), y = ramp-zero view depth (the ~70 yd
//     detail-doodad horizon `[0x867958]`), z = the batch marker bits, w = clutter
//   model_flags: x = WMO, y = fade blend twin, z = an authored indoor surface (a WMO interior
//     group or an interior MODD prop), w = unlit (M2 UNLIT 0x01 or Mod/Mod2x, or WMO UNLIT on an
//     exterior-group batch)
struct ModelParams {
    clutter_fade: vec4<f32>,
    model_flags: vec4<f32>,
    // x reserved, y = the WMO batch order, zw = the UV-scroll seed.
    sun_scale: vec4<f32>,
    // xyz = the animated M2Color tint (identity when static); w = the WMO interior batch class
    // (0 exterior, 1 INT, 2 TRANS), which weights the SIDN glow.
    tint: vec4<f32>,
    // WMO glass, 0 on M2: xyz = the MOMT SIDN (0x10) emissive (gamma /255), w reserved.
    sidn: vec4<f32>,
    // Rows of `wow_light.matanim`, 0 = identity: x = UV scroll, y = tint, z = texture-transform
    // affine, w = the UI tile's cell clip.
    anim_slots: vec4<f32>,
    // MONKEY (skybox): stage 1 of a two-texture batch: x = 0 none / 1 Mod / 2 Mod2x, z/w = the
    // matanim rows of its translation and affine.
    stage1: vec4<f32>,
    // GFX (normal maps): x = a normal map is bound; strength and fade are `monkey.surf`.
    // GFX (parallax): y = the batch marches its normal map's alpha (`model_render::marches`).
    normal_k: vec4<f32>,
};
@group(#{MATERIAL_BIND_GROUP}) @binding(100) var<uniform> m: ModelParams;
// MONKEY (skybox): stage 1's texture, the fallback image off `WOW_STAGE1`.
@group(#{MATERIAL_BIND_GROUP}) @binding(94) var stage1_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(95) var stage1_sampler: sampler;
// GFX (normal maps): green-down tangent-space normal map, sampled with the base colour sampler.
@group(#{MATERIAL_BIND_GROUP}) @binding(96) var normal_texture: texture_2d<f32>;

// The shared global light (lighting::global_light): ONE storage buffer every material reads,
// updated once a frame in place. Shared with terrain.wgsl, static_gx.wgsl and the rest, which bind
// the same buffer by its prefix.
struct WowLight {
    light_ambient: vec4<f32>, // rgb ambient; w = Mod2x scale
    light_diffuse: vec4<f32>, // rgb sun diffuse; w = clamp-light flag (>0.5 ⇒ saturate)
    light_sun: vec4<f32>,     // xyz sun travel dir (to-light = −xyz); w = directional enable
    light_spec: vec4<f32>,    // terrain's specular (w = its shininess); unread here
    fog_color: vec4<f32>,     // rgb row-7 fog (gamma); w = enable (>0.5)
    fog_params: vec4<f32>,    // x=start y=end z=signed +sun / -moon shadow weight w=farclip wall
    // Rows 6-12: reserved (the retired 1.12 SH sun lobe; M compacts the layout).
    _reserved_6_12: array<vec4<f32>, 7>,
    _water: array<vec4<f32>, 4>, // rows 13-16: the liquid swatches, unread here
    // x = the SIDN night fraction (1 overnight, 0 by day); yzw reserved.
    grade: vec4<f32>,
    // Rows 18-19: the interior fog, the 4 s camera-in-WMO MFOG crossfade (the scene fog outdoors).
    wmo_fog_color: vec4<f32>,    // rgb interior fog (gamma); w = enable (mirrors fog_color.w)
    wmo_fog_params: vec4<f32>,   // x = start yd; y = end yd; zw = free lanes (retired A/B dials)
    // The dynamic point-light table (decision 0278), packed by `global_light::build_light_data`:
    // row 20 `.x` = live entry count; then TWO rows per light — `[pos.xyz, range]`, `[rgb, lane]`.
    // Rides this buffer (not bevy's clusterables) because the view layout exposes those to the
    // fragment stage only, and the Gouraud term is evaluated in the VERTEX stage.
    //
    // MODERN (lighting, step A): ONE light list, no lanes. `[pos.xyz, reach]`: the reach in yards
    // where the light's window reaches 0 (an authored MOLT attenuation end scaled by
    // `interiorAttenScale`, else the source's own range). `[rgb, 0]`: the colour row's `.w` is
    // unused.
    point_count: vec4<f32>,
    points: array<vec4<f32>, 512>,
    // MONKEY (p0 MonkeyFrame): the programme block after the point table (monkey_frame.wgsl).
    monkey: monkey_frame::MonkeyFrame,
    // MONKEY (rainshelter): the rain-occlusion grid (`weather/shelter.rs`): `[origin_x, origin_z,
    // 1/cell, active]`, `[base_y, cells per side, 0, 0]`, then one packed word a cell (wet_hook.wgsl).
    shelter_hdr: vec4<f32>,
    shelter_cfg: vec4<f32>,
    shelter: array<u32, 16384>,
    // Per rig slot (sizes mirrored in rig_palette.rs): the base bone index into `palettes`, whose
    // 3 rows per bone are `rig_from_joint × inverse_bindpose` from the rig's own origin.
    rig_table: array<u32, 2048>,
    // Per rig slot: the CM2 body tint (`model+0x184/188/18c`) packed `0xFFRRGGBB` like the
    // reference's node value (`0x60d840`: `param | 0xff000000`); 0 is identity.
    rig_tint: array<u32, 2048>,
    // Per rig slot: the world origin its palette rows are measured from.
    rig_origin: array<vec4<f32>, 2048>,
    // The mat-anim rows (size mirrored in mat_anim_table.rs), row 0 zero: a UV-scroll delta (xy),
    // a tint delta (xyz), a texture-transform affine `[cos − 1, sin, sx − 1, sy − 1]` or a UI cell.
    matanim: array<vec4<f32>, 2048>,
    // Per rig slot, the straddle waterline (size mirrored in straddle.rs): x = its world height
    // (Bevy Y), y = the side the near copy keeps (+1 above, −1 below, 0 not straddling).
    water_clip: array<vec2<f32>, 2048>,
    palettes: array<vec4<f32>>,
};
@group(#{MATERIAL_BIND_GROUP}) @binding(90) var<storage, read> wow_light: WowLight;

// The light-shadow atlas and its table (`shadow_hook::TorchTable`) on this material's own group
// (`WowModelExt` bindings 91/92/93): the same atlas static_gx's group 3 samples. Always bound.
@group(#{MATERIAL_BIND_GROUP}) @binding(91) var torch_depth: texture_depth_2d_array;
@group(#{MATERIAL_BIND_GROUP}) @binding(92) var torch_samp: sampler_comparison;
@group(#{MATERIAL_BIND_GROUP}) @binding(93) var<storage, read> torch_table: shadow_hook::TorchTable;

// MODERN (lighting, step B): how much of light `i` (its index in `wow_light.points`) reaches `P`:
// its own shadow cube, found through the slot + 1 the packer wrote into its colour row's `.w`
// (0 = none, visibility 1); a shadow ray later.
fn point_visibility(i: u32, P: vec3<f32>, N: vec3<f32>) -> f32 {
    let slot_plus = u32(wow_light.points[2u * i + 1u].w + 0.5);
    if (slot_plus == 0u || slot_plus > torch_table.count.x) {
        return 1.0;
    }
    return shadow_hook::light_shadow(torch_table.cubes[slot_plus - 1u], torch_table.count, P, N,
        torch_depth, torch_samp);
}

// Vanilla M2 cutout alpha-test reference (224/255 on ≤ WotLK) — kept in sync with
// `debug_panel::VANILLA_ALPHA_KEY_REF`. Used to re-apply the hard cutout on the distance-fade blend
// twin so its silhouette matches the steady cutout exactly.
const VANILLA_ALPHA_KEY: f32 = 0.8784314;

// The detail-doodad pass's stage-0 `D3DSAMP_MIPMAPLODBIAS = +0.25` (`0x6813f4`).
const DETAIL_DOODAD_LOD_BIAS: f32 = 0.25;

// Bevy's `VertexOutput` (same fields, locations and defs; no tangents, morphs or visibility
// ranges) plus our interpolants; the fragment rebuilds a `VertexOutput` from it.
struct WowVsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) world_position: vec4<f32>,
    @location(1) world_normal: vec3<f32>,
#ifdef VERTEX_UVS_A
    @location(2) uv: vec2<f32>,
#endif
#ifdef VERTEX_UVS_B
    @location(3) uv_b: vec2<f32>,
#endif
#ifdef VERTEX_COLORS
    @location(5) color: vec4<f32>,
#endif
#ifdef VERTEX_OUTPUT_INSTANCE_INDEX
    @location(6) @interpolate(flat) instance_index: u32,
#endif
#ifdef WOW_MERGED_FADE
    // A merged blob's per-placement fade alpha, constant over the placement.
    @location(9) merged_fade: f32,
#endif
}

// Zero-normal-safe normalize: the M2 corpus authors `(0,0,0)` vertex normals (decision 1268:
// `Creature\QuirajProphet` on 28 of its sleeve batch's 40 vertices, `Creature\TitanFemale` on 82),
// where a plain `normalize()` gives NaN and the batch draws black. The zero vector instead lights
// as a direction-free surface (every N·L term is 0, the sky keeps its flat share). Guarded around
// the same `normalize`, so every non-degenerate normal keeps its bits.
fn wow_normalize(v: vec3<f32>) -> vec3<f32> {
    let l2 = dot(v, v);
    return select(vec3<f32>(0.0), normalize(v), l2 > 1e-12);
}

// MODERN (lighting, step A): every light in the table on one fragment, MIRRORED from
// static_gx.wgsl's `scene_points` (keep in sync until M's shared bindings): one light list, no
// lanes, no pick, each light a real one with its visibility.
fn scene_points(s: light_hook::Surface, P: vec3<f32>) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    let gain = wow_light.monkey.modern.w;
    if (gain <= 0.0) {
        return sum;
    }
    let count = u32(wow_light.point_count.x);
    for (var i = 0u; i < count; i = i + 1u) {
        let pos_range = wow_light.points[2u * i];
        let to_light = pos_range.xyz - P;
        let d2 = dot(to_light, to_light);
        if (d2 >= pos_range.w * pos_range.w) {
            continue;
        }
        let c = light_hook::point_color_linear(wow_light.points[2u * i + 1u].rgb) * gain;
        var vis = 1.0;
        if (light_hook::point_lands(s.n, to_light, d2, pos_range.w, c) > light_hook::POINT_SKIP_EPS) {
            vis = point_visibility(i, P, s.n);
        }
        sum += light_hook::point_light(s, to_light, c, pos_range.w, vis);
    }
    return sum;
}

// The vertex input — bevy 0.18's `forward_io::Vertex` fields at bevy's shader locations (the
// VERTEX_* defs come from the base mesh-pipeline specialize, driven by what the mesh authors;
// tangents / morphs never — no model mesh has them), PLUS the owned-palette joint attributes at
// locations 10/11 under WOW_RIG_SKIN (`WowModelExt::specialize` sets the def and appends the
// attributes to the buffer layout when the mesh carries `ATTRIBUTE_WOW_JOINT_INDEX` — decision
// 0720; Bevy's `forward_io::Vertex` only declares joints under its own SKINNED path, which no
// benilla mesh triggers anymore).
#ifdef WOW_MERGED_FADE
// The doodad fade curve (`0x683f80`, in sync with `model_fade::doodad_fade_alpha`): alpha =
// 1 − (d − start)/range, d = horizontal distance − radius, over a size-bucketed band.
fn merged_fade_alpha(radius: f32, horiz_dist: f32) -> f32 {
    if (radius > 7.0) {
        return 1.0;
    }
    var start = 150.0;
    var range = 50.0;
    if (radius <= 0.5) {
        start = 40.0;
        range = 10.0;
    } else if (radius <= 2.5) {
        start = 100.0;
        range = 25.0;
    }
    let d = horiz_dist - radius;
    return clamp(1.0 - (d - start) / range, 0.0, 1.0);
}
#endif

// Bevy 0.18's `forward_io::Vertex` at Bevy's locations, plus the palette joints at 10/11 (appended
// by `WowModelExt::specialize` for a mesh with `ATTRIBUTE_WOW_JOINT_INDEX`) and the merged-blob
// fade sphere at 12.
struct WowVertex {
    @builtin(instance_index) instance_index: u32,
#ifdef VERTEX_POSITIONS
    @location(0) position: vec3<f32>,
#endif
#ifdef VERTEX_NORMALS
    @location(1) normal: vec3<f32>,
#endif
#ifdef VERTEX_UVS_A
    @location(2) uv: vec2<f32>,
#endif
#ifdef VERTEX_UVS_B
    @location(3) uv_b: vec2<f32>,
#endif
#ifdef VERTEX_COLORS
    @location(5) color: vec4<f32>,
#endif
#ifdef WOW_RIG_SKIN
    @location(10) joint_indices: vec4<u32>,
    @location(11) joint_weights: vec4<f32>,
#endif
#ifdef WOW_MERGED_FADE
    // The placement fade sphere: xyz = world centre, w = fade radius.
    @location(12) fade_sphere: vec4<f32>,
#endif
}

#ifdef WOW_RIG_SKIN
fn wow_rig_slot(instance_index: u32) -> u32 {
    return (mesh_functions::get_tag(instance_index) >> 19u) & 0x7ffu;
}

// Blends the four weighted bones' palette rows into `rig_from_local`, which replaces the mesh's
// world matrix like Bevy's `skin_model`; its translation is relative to `rig_origin[slot]`.
fn wow_skin_model(instance_index: u32, indices: vec4<u32>, weights: vec4<f32>) -> mat4x4<f32> {
    let base = wow_light.rig_table[wow_rig_slot(instance_index)];
    let b0 = 3u * (base + indices.x);
    let b1 = 3u * (base + indices.y);
    let b2 = 3u * (base + indices.z);
    let b3 = 3u * (base + indices.w);
    let r0 = weights.x * wow_light.palettes[b0]
        + weights.y * wow_light.palettes[b1]
        + weights.z * wow_light.palettes[b2]
        + weights.w * wow_light.palettes[b3];
    let r1 = weights.x * wow_light.palettes[b0 + 1u]
        + weights.y * wow_light.palettes[b1 + 1u]
        + weights.z * wow_light.palettes[b2 + 1u]
        + weights.w * wow_light.palettes[b3 + 1u];
    let r2 = weights.x * wow_light.palettes[b0 + 2u]
        + weights.y * wow_light.palettes[b1 + 2u]
        + weights.z * wow_light.palettes[b2 + 2u]
        + weights.w * wow_light.palettes[b3 + 2u];
    // r0/r1/r2 are the affine's rows; a WGSL matrix is column-major.
    return mat4x4<f32>(
        vec4<f32>(r0.x, r1.x, r2.x, 0.0),
        vec4<f32>(r0.y, r1.y, r2.y, 0.0),
        vec4<f32>(r0.z, r1.z, r2.z, 0.0),
        vec4<f32>(r0.w, r1.w, r2.w, 1.0),
    );
}

// bevy_pbr::skinning's inverse-transpose via the adjugate, verbatim.
fn inverse_transpose_3x3m(in: mat3x3<f32>) -> mat3x3<f32> {
    let x = cross(in[1], in[2]);
    let y = cross(in[2], in[0]);
    let z = cross(in[0], in[1]);
    let det = dot(in[2], z);
    return mat3x3<f32>(x / det, y / det, z / det);
}

fn wow_skin_normals(frame_from_local: mat4x4<f32>, normal: vec3<f32>) -> vec3<f32> {
    return wow_normalize(
        inverse_transpose_3x3m(mat3x3<f32>(
            frame_from_local[0].xyz,
            frame_from_local[1].xyz,
            frame_from_local[2].xyz
        )) * normal
    );
}
#endif

// Bevy 0.18's `mesh.wgsl` vertex stage plus our skinning. A `MaterialExtension`
// replaces the whole stage, so this must track Bevy's on upgrades.
@vertex
fn vertex(vertex: WowVertex) -> WowVsOut {
    var out: WowVsOut;

    let mesh_world_from_local = mesh_functions::get_world_from_local(vertex.instance_index);
    // Precision: `frame_from_local` holds the orientation and a small translation, `frame_origin`
    // the ~9 k yd world position, so no f32 product mixes the two (an f32 ULP at 9 k is ~1 mm).
#ifdef WOW_RIG_SKIN
    var frame_from_local = wow_skin_model(
        vertex.instance_index,
        vertex.joint_indices,
        vertex.joint_weights
    );
    let frame_origin = wow_light.rig_origin[wow_rig_slot(vertex.instance_index)].xyz;
#else
    var frame_from_local = mesh_world_from_local;
    let frame_origin = mesh_world_from_local[3].xyz;
    frame_from_local[3] = vec4<f32>(0.0, 0.0, 0.0, 1.0);
#endif

#ifdef VERTEX_NORMALS
#ifdef WOW_RIG_SKIN
    out.world_normal = wow_skin_normals(frame_from_local, vertex.normal);
#else
    out.world_normal = mesh_functions::mesh_normal_local_to_world(
        vertex.normal,
        vertex.instance_index
    );
#endif
#endif

#ifdef VERTEX_POSITIONS
    // Precision: camera-relative to clip space; `clip_from_world × p_world` cancels
    // catastrophically with camera and geometry near 9 k yd. `world_position` is absolute again:
    // lighting and fog need no such precision.
    var p_cam = (frame_from_local * vec4<f32>(vertex.position, 1.0)).xyz
        + (frame_origin - view.world_position);
    // MONKEY (wind): clutter UV_B is `(height-from-base, per-tuft phase)` authored by clutter.rs;
    // UV_0 and vertex colour alpha retain their texture/cutout meanings.
#ifdef VERTEX_UVS_B
    if (m.clutter_fade.w > 0.5) {
        let world = p_cam + view.world_position;
        p_cam += wind_hook::grass_offset(
            world, vertex.uv_b.x, vertex.uv_b.y, view.world_position, wow_light.monkey
        );
    }
#endif
    // MONKEY (wind): a retained tree inside its fade band renders here with the same anchor/field
    // maths, to avoid a pop. MONKEY (fix-wind): the leaf-batch marker is material bit 14
    // (`model_render::FOLIAGE_WIND_MARKER`), never a MeshTag bit (bit 18 aliases the lane weight
    // and the interior probe slot, so doorway units and interior props swayed).
    if ((u32(m.clutter_fade.z) & 16384u) != 0u && m.clutter_fade.w <= 0.5) {
        let world = p_cam + view.world_position;
        p_cam += wind_hook::tree_offset(
            world, frame_origin, view.world_position, wow_light.monkey
        );
    }
    out.world_position = vec4<f32>(p_cam + view.world_position, 1.0);
    let view_rot = mat3x3<f32>(
        view.view_from_world[0].xyz,
        view.view_from_world[1].xyz,
        view.view_from_world[2].xyz,
    );
    out.position = view.clip_from_view * vec4<f32>(view_rot * p_cam, 1.0);
    // WMO batch order (`sun_scale.y`, 0 off WMO): the reference layers coplanar batches by MOBA
    // draw order under depth-write + LEQUAL; Bevy reorders draws, so a later batch must win the
    // reverse-Z GreaterEqual test. Scaling clip z by (1 + n·2⁻²³) raises z/w by n ULPs. Uniform
    // data, not a `DepthBiasState`, which would make every batch index its own pipeline.
    out.position.z *= 1.0 + m.sun_scale.y * 1.1920929e-7;
#ifdef WOW_SKY_DEPTH
    // The WMO-skybox lane (`clutter_fade.z` bit 13): clip z = 0 is reverse-Z infinitely far, so
    // the world always draws over the sky shell (`benilla_world::sky_order`).
    out.position.z = 0.0;
#endif
#ifdef WOW_MERGED_FADE
    // A fully faded placement leaves the clip volume, so its triangles never rasterize.
    let fade_d = distance(view.world_position.xz, vertex.fade_sphere.xz);
    out.merged_fade = merged_fade_alpha(vertex.fade_sphere.w, fade_d);
    if (out.merged_fade <= 0.0) {
        out.position = vec4<f32>(0.0, 0.0, 2.0, 1.0);
    }
#endif
#endif

#ifdef VERTEX_UVS_A
    out.uv = vertex.uv;
    // Env-mapped batches (`clutter_fade.z` bit 12; `texture_unit_lookup[texCoordSet] > 2` at
    // `0x70b8bd`) generate their texcoord per vertex as `Model2.bls` does: in view space
    // R = normalize(P − 2(P·N)N), uv = R.xy·0.5 + 0.5 (`0x70b8d0`). The reference view basis
    // (`0x5c3e70`) and Bevy's −Z-forward one differ only in z, so R.xy needs no fixup.
#ifdef VERTEX_POSITIONS
#ifdef VERTEX_NORMALS
    if ((u32(m.clutter_fade.z) & 4096u) != 0u) {
        let p_view = view_rot * p_cam;
        let n_view = normalize(view_rot * out.world_normal);
        let refl = normalize(p_view - 2.0 * dot(p_view, n_view) * n_view);
        out.uv = refl.xy * 0.5 + vec2<f32>(0.5, 0.5);
    }
#endif
#endif
#endif
#ifdef VERTEX_UVS_B
    out.uv_b = vertex.uv_b;
#endif

#ifdef VERTEX_COLORS
    out.color = vertex.color;
#endif

#ifdef VERTEX_OUTPUT_INSTANCE_INDEX
    out.instance_index = vertex.instance_index;
#endif

    return out;
}

// GFX (normal maps): the fragment's offset from the camera, in world orientation, rebuilt from
// its screen position and depth. The tangent frame takes its derivatives from this, not from
// `world_position`: world coordinates run to thousands of yards, where f32 steps ~0.0005 yd, and
// up close neighbouring pixels are about that far apart, so the absolute position's derivatives
// were rounding noise and the frame flickered per pixel (a stipple over every normal-mapped
// surface). Near the camera this offset is small, so it is precise exactly where it matters.
fn nm_cam_offset(frag: vec4<f32>) -> vec3<f32> {
    let uv = (frag.xy - view.viewport.xy) / view.viewport.zw;
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let p = view.view_from_clip * vec4<f32>(ndc, frag.z, 1.0);
    return (view.world_from_view * vec4<f32>(p.xyz / p.w, 0.0)).xyz;
}

@fragment
fn fragment(in: WowVsOut, @builtin(front_facing) is_front: bool) -> WowFragOut {
    // The UI model tile's cell clip: the reference gives each `<Model>` pane its widget rect as the
    // viewport; our panes share an atlas, so the tile passes its cell as a mat-anim row
    // (`anim_slots.w`, `[min.x, min.y, max.x, max.y]` in atlas texels) and this is the scissor.
    if (m.anim_slots.w > 0.5) {
        let r = wow_light.matanim[u32(m.anim_slots.w)];
        if (in.position.x < r.x || in.position.y < r.y
            || in.position.x > r.z || in.position.y > r.w) {
            discard;
        }
    }
    // The far-clip wall: discard past `farclip` (`fog_params.w`, 0 = off) by planar eye depth, as
    // terrain.wgsl does.
    if (wow_light.fog_params.w > 0.0) {
        let clip_z = -(view.view_from_world * vec4<f32>(in.world_position.xyz, 1.0)).z;
        if (clip_z > wow_light.fog_params.w) {
            discard;
        }
    }
#ifdef WOW_WATER_CLIP
    // The straddle split: a translucent model crossing its water plane draws on each side of the
    // water pass (the far copy has `clutter_fade.z` bit 11) and each copy keeps its half, the
    // reference's `M2UseClipPlanes` plane at the waterline. In sync with `straddle::keeps`.
    let water_clip = wow_light.water_clip[(mesh_functions::get_tag(in.instance_index) >> 19u) & 0x7ffu];
    if (water_clip.y != 0.0) {
        let far_copy = (u32(m.clutter_fade.z) & 2048u) != 0u;
        let keep_side = select(water_clip.y, -water_clip.y, far_copy);
        if (keep_side * (in.world_position.y - water_clip.x) < 0.0) {
            discard;
        }
    }
#endif
    // Rebuild Bevy's `VertexOutput` with the M2 texture transform (in sync with
    // `tex_anim::uv_transform`): uv' = R((uv + t − p) ⊙ s) + p, p = (½, ½), t = `sun_scale.zw`
    // plus its mat-anim delta, R and s from the affine row `[cos − 1, sin, sx − 1, sy − 1]`.
    var vo: VertexOutput;
    vo.position = in.position;
    vo.world_position = in.world_position;
    vo.world_normal = in.world_normal;
#ifdef VERTEX_UVS_A
    // An env-mapped coordinate takes no UV animation: the reference excludes an env stage from
    // `textureTransform`.
    if ((u32(m.clutter_fade.z) & 4096u) != 0u) {
        vo.uv = in.uv;
    } else {
        let uv_t = in.uv + m.sun_scale.zw + wow_light.matanim[u32(m.anim_slots.x)].xy;
        let affine = wow_light.matanim[u32(m.anim_slots.z)];
        let d = (uv_t - vec2<f32>(0.5, 0.5)) * vec2<f32>(1.0 + affine.z, 1.0 + affine.w);
        let c = 1.0 + affine.x;
        vo.uv = vec2<f32>(0.5 + d.x * c - d.y * affine.y, 0.5 + d.x * affine.y + d.y * c);
    }
#endif
#ifdef VERTEX_UVS_B
    vo.uv_b = in.uv_b;
#endif
#ifdef VERTEX_COLORS
    vo.color = in.color;
#endif
#ifdef VERTEX_OUTPUT_INSTANCE_INDEX
    vo.instance_index = in.instance_index;
#endif
    var pbr_input = pbr_input_from_standard_material(vo, is_front);
    var base_color = pbr_input.material.base_color;
    // GFX (parallax): march the view ray into the batch's relief (its normal map's alpha, the
    // DepthMaps depth) and re-sample the colour where it lands, as static_gx does for the same
    // scenery once it settles there (fading placements, the batches it declines, game objects).
    // The CPU marks only batches that can (`normal_k.y`: an opaque, lit, repeating world texture
    // with a map; never creatures, characters or items, whose skins are atlases). `par_on` is
    // uniform (a material flag and the frame's depth), so the colour and the normal map take
    // explicit gradients of the UNSHIFTED footprint inside it and keep Bevy's implicit sample
    // outside it: `parallax 0` and every unmarked batch draw exactly as before.
    let par_on = m.normal_k.y > 0.5 && wow_light.monkey.relief.z > 0.0;
    // The UV the normal map reads; the sun share and the crevice term (1 = none).
    var uv_n = vec2<f32>(0.0);
    var par_sun = 1.0;
    var par_occ = 1.0;
#ifdef VERTEX_UVS_A
    uv_n = vo.uv;
    if (par_on) {
        let cam_off = nm_cam_offset(in.position);
        let dpx = dpdx(cam_off);
        let dpy = dpdy(cam_off);
        let duvx = dpdx(vo.uv);
        let duvy = dpdy(vo.uv);
        let gb = exp2(view.mip_bias);
        let gx = duvx * gb;
        let gy = duvy * gb;
        // The FRONT-facing normal (Bevy negates it on back faces); the ray follows the triangle's
        // real plane, flipped to its side, for the reason static_gx gives (averaged corners).
        let n_geo = wow_normalize(select(-pbr_input.world_normal, pbr_input.world_normal, is_front));
        let fc = cross(dpx, dpy);
        var n_face = n_geo;
        if (dot(fc, fc) > 1.0e-20) {
            n_face = normalize(fc);
            if (dot(n_face, n_geo) < 0.0) {
                n_face = -n_face;
            }
        }
        let ray = parallax_hook::parallax_ray(
            cam_off, dpx, dpy, duvx, duvy, n_face, wow_light.monkey.relief,
            vec2<f32>(0.02, 0.05), 48.0, -normalize(wow_light.light_sun.xyz),
        );
        let hit = parallax_hook::parallax_march_flat(
            normal_texture, pbr_bindings::base_color_sampler, vo.uv, gx, gy, ray,
        );
        uv_n = hit.uv;
        // Bevy's fold, at the hit: vertex colour × material colour × texel.
        let texel = textureSampleGrad(
            pbr_bindings::base_color_texture, pbr_bindings::base_color_sampler, hit.uv, gx, gy,
        );
#ifdef VERTEX_COLORS
        base_color = vo.color * pbr_bindings::material.base_color * texel;
        // A WMO's output alpha is the texel's alone (see below).
        if (m.model_flags.x > 0.5) {
            base_color.a = texel.a;
        }
#else
        base_color = pbr_bindings::material.base_color * texel;
#endif
        pbr_input.material.base_color = base_color;
        // The sun march runs outdoors only, and leaves with the sun at night like the realtime
        // shadow it joins.
        let shade = wow_light.monkey.relief_b;
        if (shade.x > 0.0 && m.model_flags.z < 0.5) {
            let ps = parallax_hook::parallax_self_shadow_flat(
                normal_texture, pbr_bindings::base_color_sampler, hit, gx, gy, ray, shade.x,
            );
            par_sun = mix(1.0, ps, shadow_hook::sun_shadow_w(wow_light.fog_params.z));
        }
        if (shade.y > 0.0) {
            let local = parallax_hook::parallax_local_depth_flat(
                normal_texture, pbr_bindings::base_color_sampler, hit.uv,
            );
            par_occ = parallax_hook::parallax_occlusion(hit, ray, local, shade.y);
        }
    }
#endif
    // WMO MOCV alpha is lighting data (the TRANS lerp, the INT glow mask), and the reference's WMO
    // output alpha is tex.a alone. Bevy folds the vertex alpha into base_color, so re-sample the
    // texel alpha: dividing the fold back out loses everything where MOCV.a ≈ 0.
#ifdef VERTEX_COLORS
    if (m.model_flags.x > 0.5 && !par_on) {
#ifdef VERTEX_UVS_A
        base_color.a = textureSampleBias(
            pbr_bindings::base_color_texture,
            pbr_bindings::base_color_sampler,
            vo.uv,
            // The colour's LOD: `pbr_input_from_standard_material` applies `view.mip_bias`, and
            // coverage from another mip erodes out of step with the art.
            view.mip_bias,
        ).a;
#else
        base_color.a = 1.0;
#endif
    }
#endif
    // The detail-doodad LOD bias (`0x6813f4`): on the atlases whose alpha pyramid is binary below
    // mip 0 it keeps every fragment below full alpha, so the fade erodes per pixel, not per leaf.
    // wgpu has no sampler LOD bias and the sampler is shared with unbiased batches, so it goes on
    // this sample. Clutter's tint is white and it has no vertex colour (`* vo.color` is for
    // batches that do).
    if (m.clutter_fade.w > 0.5) {
#ifdef VERTEX_UVS_A
        var biased = textureSampleBias(
            pbr_bindings::base_color_texture,
            pbr_bindings::base_color_sampler,
            vo.uv,
            view.mip_bias + DETAIL_DOODAD_LOD_BIAS,
        );
#ifdef VERTEX_COLORS
        biased = biased * vo.color;
#endif
        base_color = biased;
#endif
    }
    // The clutter distance fade, the reference's stage-1 ramp: u = (z_eye − 52.5)/17.5 by a
    // camera-space texgen (`0x6b2b80`), so the boundary is a view plane, not a sphere; the ramp is
    // a bilinear read of the 64-texel table `4·(63 − col)` (`0x6b2320`). It multiplies the alpha
    // the cutout tests (ALPHAREF `detailDoodadAlpha` = 128).
    if (m.clutter_fade.w > 0.5) {
        let z_eye = -(view.view_from_world * vec4<f32>(in.world_position.xyz, 1.0)).z;
        let u = (z_eye - m.clutter_fade.x) / max(m.clutter_fade.y - m.clutter_fade.x, 0.001);
        let ramp = clamp((254.0 - 256.0 * u) / 255.0, 0.0, 252.0 / 255.0);
        base_color.a = base_color.a * ramp;
    }

    // MONKEY (skybox): stage 1 multiplies in on UV set B, moved by its own texture transform
    // (the stage-0 law above): colour ×1 (Mod) or ×2 (Mod2x), alpha ×1.
#ifdef WOW_STAGE1
#ifdef VERTEX_UVS_B
    {
        let t1 = wow_light.matanim[u32(m.stage1.z)];
        let a1 = wow_light.matanim[u32(m.stage1.w)];
        let d1 = (in.uv_b + t1.xy - vec2<f32>(0.5, 0.5)) * vec2<f32>(1.0 + a1.z, 1.0 + a1.w);
        let c1 = 1.0 + a1.x;
        let uv1 = vec2<f32>(0.5 + d1.x * c1 - d1.y * a1.y, 0.5 + d1.x * a1.y + d1.y * c1);
        let s1 = textureSampleBias(stage1_texture, stage1_sampler, uv1, view.mip_bias);
        let k1 = select(1.0, 2.0, m.stage1.x > 1.5);
        base_color = vec4<f32>(base_color.rgb * s1.rgb * k1, base_color.a * s1.a);
    }
#endif
#endif
    // The MeshTag (mesh_tag.rs): bit 31 = highlight, bit 30 = interior fog; payload bits 0-5 = the
    // fade alpha (a zero payload is untagged, opaque), 14 = indoors, 15-18 = its crossfade weight,
    // 19-29 = the rig slot.
    let raw_tag = mesh_functions::get_tag(in.instance_index);
    let highlighted = (raw_tag & 0x80000000u) != 0u;
    let interior_fogged = (raw_tag & 0x40000000u) != 0u;
    let fade_tag = raw_tag & 0x3fffffffu;
    let alpha6 = f32(fade_tag & 0x3fu) / 63.0;
    var obj_fade = select(alpha6, 1.0, fade_tag == 0u);
#ifdef WOW_MERGED_FADE
    // A merged blob's per-vertex fade composes where the tag fade does, so it feathers the same.
    obj_fade = obj_fade * in.merged_fade;
#endif
    // The body tint (an aura colouring the whole model), by rig slot, 0 = identity: the material
    // ambient+diffuse colour (gx SetState(1), GL_COLOR_MATERIAL), so it multiplies the light sum
    // inside the clamp, never the emission.
    let tint_word = wow_light.rig_tint[(fade_tag >> 19u) & 0x7ffu];
    let inst_tint = select(
        vec3<f32>(
            f32((tint_word >> 16u) & 0xffu),
            f32((tint_word >> 8u) & 0xffu),
            f32(tint_word & 0xffu),
        ) * (1.0 / 255.0),
        vec3<f32>(1.0),
        tint_word == 0u,
    );
    // The blend twin re-applies its source's cutout: the reference scales ALPHAREF with the fade,
    // so the cutoff stays tex.a < 224/255 on the unfaded alpha. Only for a source batch that
    // alpha-tests (bit 10): ALPHAREF keys on the stored blend mode.
    if ((u32(m.clutter_fade.z) & 1024u) != 0u && base_color.a < VANILLA_ALPHA_KEY) {
        discard;
    }
    // The depth-prime twin (`M2UseZFill`) masks colour writes, so only the discards above shape its
    // depth. No early return: naga's MSL backend miscompiles the dead tail ("redefinition of
    // '_tmp'").
    let faded_alpha = base_color.a * obj_fade;
    // An unlit batch emits (`light_hook::emitted`); every other batch takes the linear law.
    let is_emissive = m.model_flags.w > 0.5;
    let base = alpha_discard(pbr_input.material, base_color);

    // --- Lighting --------------------------------------------------------------------------------
    let is_clutter = m.clutter_fade.w > 0.5;
    let L = -normalize(wow_light.light_sun.xyz);
    // `wow_normalize`: an authored zero normal reaches here on the unskinned lane.
    let n_unbent = wow_normalize(pbr_input.world_normal);
    var n_m2 = n_unbent;
    // MODERN (lighting): the GGX alpha (a smooth map's is the base roughness²) and the crevice
    // term (the march's depth occlusion, or the depth map read in place below).
    var rough_alpha = light_hook::ROUGHNESS_BASE * light_hook::ROUGHNESS_BASE;
    var cavity = par_occ;
#ifdef VERTEX_UVS_A
    // `surf.x` = 0 (the `normalMaps` cvar off) skips it entirely.
    let surf = wow_light.monkey.surf;
    if (m.normal_k.x > 0.5 && surf.x > 0.0) {
        // GFX (normal maps): perturb the FRONT-facing normal (Bevy negates it on back faces), with a
        // tangent frame from screen derivatives, since no mesh carries tangents.
        let n_front = select(-n_m2, n_m2, is_front);
        let cam_off = nm_cam_offset(in.position);
        let dp1 = dpdx(cam_off);
        let dp2 = dpdy(cam_off);
        let duv1 = dpdx(vo.uv);
        let duv2 = dpdy(vo.uv);
        let dp2perp = cross(dp2, n_front);
        let dp1perp = cross(n_front, dp1);
        let T = dp2perp * duv1.x + dp1perp * duv2.x;
        let B = dp2perp * duv1.y + dp1perp * duv2.y;
        let inv = inverseSqrt(max(max(dot(T, T), dot(B, B)), 1.0e-20));
        // GFX (parallax): read at the hit with the unshifted footprint's gradients when marching.
        var ntex: vec4<f32>;
        if (par_on) {
            let gb = exp2(view.mip_bias);
            ntex = textureSampleGrad(normal_texture, pbr_bindings::base_color_sampler, uv_n, duv1 * gb, duv2 * gb);
        } else {
            ntex = textureSampleBias(normal_texture, pbr_bindings::base_color_sampler, vo.uv, view.mip_bias);
        }
        var nt = ntex.xyz * 2.0 - 1.0;
        if (surf.w > 0.5) { nt.y = -nt.y; }
        let dist = distance(in.world_position.xyz, view.world_position.xyz);
        let k = select(surf.x, 0.0, is_clutter || is_emissive)
            * (1.0 - smoothstep(surf.y, surf.z, dist));
        nt = normalize(vec3<f32>(nt.xy * k, max(nt.z, 0.05)));
        let pert = normalize(T * inv * nt.x + B * inv * nt.y + n_front * nt.z);
        n_m2 = select(-pert, pert, is_front);
        if (!is_emissive) {
            // The roughness estimate: the same map two mips coarser. Where the normal turns
            // within a few texels the highlight spreads; a smooth map keeps the base lobe.
            var ctex: vec4<f32>;
            if (par_on) {
                let gb = exp2(view.mip_bias) * 4.0;
                ctex = textureSampleGrad(normal_texture, pbr_bindings::base_color_sampler, uv_n, duv1 * gb, duv2 * gb);
            } else {
                ctex = textureSampleBias(normal_texture, pbr_bindings::base_color_sampler, vo.uv, view.mip_bias + 2.0);
            }
            var nc = ctex.xyz * 2.0 - 1.0;
            if (surf.w > 0.5) { nc.y = -nc.y; }
            nc = normalize(vec3<f32>(nc.xy * k, max(nc.z, 0.05)));
            rough_alpha = light_hook::surface_alpha(light_hook::ROUGHNESS_BASE, nt, nc);
            // The crevice term where nothing marched (gear, unmarked batches): the depth in the
            // map's alpha against its surroundings, as the march's occlusion reads it. Alpha 0
            // (no depth map) is level everywhere: open.
            let occ = wow_light.monkey.relief_b.y;
            if (!par_on && occ > 0.0) {
                let local = parallax_hook::parallax_local_depth_flat(
                    normal_texture, pbr_bindings::base_color_sampler, vo.uv,
                );
                let fade = 1.0 - smoothstep(surf.y, surf.z, dist);
                let below = clamp((ntex.a - local) * parallax_hook::PARALLAX_OCCLUSION_GAIN, 0.0, 1.0);
                cavity = 1.0 - parallax_hook::PARALLAX_OCCLUSION_MAX * occ * below * fade;
            }
        }
    }
#endif
    // Bevy negates `world_normal` on back faces of double-sided materials (foliage, every WMO
    // face); a face is lit on its own side, so undo it.
    let n_lit = select(-n_m2, n_m2, is_front);
    let is_wmo = m.model_flags.x > 0.5;
    let is_interior = m.model_flags.z > 0.5;
    // MONKEY (shadow hook): the realtime terms of the one sun/moon map
    // (`shadow_hook::realtime_shadow_moonlit`): x the sun's visibility, y the night sky's, z the
    // moonlight's; 1 (inert) by day for the moon, with the feature off, and past the map.
    var player_shadow = 1.0;
    var player_moon = 1.0;
    var player_moon_lit = 1.0;
    let view_z = (view.view_from_world * in.world_position).z;
    let shadow_cam_dist = distance(in.world_position.xyz, view.world_position.xyz);
    let sun_lane_w = shadow_hook::sun_shadow_w(wow_light.fog_params.z);
    let moon_lane_w = shadow_hook::moon_shadow_w(wow_light.fog_params.z);
#ifdef WOW_RIG_SKIN
    // A skinned UNIT samples the map ONCE at its rig origin (between the feet), nudged 2.5 units
    // TOWARD the sun, and dims uniformly: the caster proxy holds a CPU-skinned copy of this very
    // body, so a per-fragment sample reads its own limbs as occluders (self-shadow speckle). Goes
    // with the GPU sun cascades (LEFTOVERS row 6, L3).
    if (wow_light.light_sun.w > 0.5) {
        let sun_ray = normalize(wow_light.light_sun.xyz);
        let anchor = vec4<f32>(
            wow_light.rig_origin[(fade_tag >> 19u) & 0x7ffu].xyz - 2.5 * sun_ray,
            1.0,
        );
        let terms_rig = shadow_hook::realtime_shadow_moonlit(
            anchor,
            vec3<f32>(0.0, 1.0, 0.0),
            view_z,
            shadow_cam_dist,
            wow_light.wmo_fog_params.z,
            sun_lane_w,
            moon_lane_w,
            wow_light.monkey.misc.w,
        );
        // GFX (parallax self-shadow): the relief's own shade joins the realtime one (×1 when off).
        player_shadow = terms_rig.x * par_sun;
        player_moon = terms_rig.y;
        player_moon_lit = terms_rig.z;
    }
#else
    let terms_frag = shadow_hook::realtime_shadow_moonlit(
        in.world_position,
        wow_normalize(in.world_normal),
        view_z,
        shadow_cam_dist,
        wow_light.wmo_fog_params.z,
        sun_lane_w,
        moon_lane_w,
        wow_light.monkey.misc.w,
    );
    // GFX (parallax self-shadow): the relief's own shade joins the realtime one (×1 when off).
    player_shadow = terms_frag.x * par_sun;
    player_moon = terms_frag.y;
    player_moon_lit = terms_frag.z;
#endif

    // `m.tint` plus its mat-anim delta is the animated M2Color tint.
    let anim_tint = m.tint.rgb + wow_light.matanim[u32(m.anim_slots.y)].xyz;
    let albedo = base.rgb * anim_tint;
    // The hover/target highlight (tag bit 31): the scene's ambient added as extra light, lit or
    // unlit. Sampled live: a unit's tag has no slot to hold a colour, and the ambient moves slowly.
    let highlight = select(vec3<f32>(0.0), wow_light.light_ambient.rgb, highlighted);
    var rgb: vec3<f32>;
    if (is_emissive) {
        // An unlit batch emits: its texel times its colour (the body tint; on an M2 also the
        // M2Color riding the vertex colour), no scene light, plus the hover highlight.
        var emit_g = albedo * inst_tint;
        if (!is_wmo) {
#ifdef VERTEX_COLORS
            // The constant M2Color rides the vertex colour, which Bevy folded into `base`.
            let unlit_c = in.color.rgb * anim_tint;
            let unlit_tex = base.rgb / max(in.color.rgb, vec3<f32>(1.0 / 255.0));
#else
            let unlit_c = anim_tint;
            let unlit_tex = base.rgb;
#endif
            emit_g = unlit_tex * (unlit_c * inst_tint + highlight);
        }
        rgb = light_hook::linear_to_srgb_ext(light_hook::emitted(emit_g));
    } else {
        // The surface colour and the light's filter: an M2's body tint. A WMO's MOCV (divided
        // back out of Bevy's fold) is the artists' baked light on every group and is not used.
        var albedo_g = albedo;
        var filter_g = inst_tint;
        // The SIDN night glow (WMO glass): the emissive × the night fraction, weighted on an
        // interior group's TRANS batch by its MOCV alpha and absent on its INT batch.
        var sidn_w = 1.0;
#ifdef VERTEX_COLORS
        if (is_wmo) {
            albedo_g = base.rgb / max(in.color.rgb, vec3<f32>(1.0 / 255.0)) * m.tint.rgb;
            filter_g = vec3<f32>(1.0);
            if (is_interior && m.tint.w > 1.5) {
                sidn_w = in.color.a;
            }
        }
#endif
        if (is_interior && is_wmo && m.tint.w > 0.5 && m.tint.w < 1.5) {
            sidn_w = 0.0;
        }
        let sidn_e = m.sidn.rgb * (wow_light.grade.x * sidn_w);
        // How indoors this fragment is: 1 for an authored indoor surface (an interior WMO group,
        // an interior MODD prop); for an entity the classifier's verdict, tag bit 14 with the
        // crossfade weight it ramps over ~half a second as the anchor crosses a portal (bits
        // 15..=18). Only the sky's share reads it (`INDOOR_SKY_VIS`, until GI, LEFTOVERS row 9).
        var indoor_w = select(0.0, 1.0, is_interior);
        if (!is_interior && (fade_tag & 0x4000u) != 0u) {
            indoor_w = f32((fade_tag >> 15u) & 0xfu) / 15.0;
        }
        var e: light_hook::Exterior;
        e.albedo_g = albedo_g;
        e.filter_g = filter_g;
        e.n = n_lit;
        e.v = normalize(view.world_position.xyz - in.world_position.xyz);
        e.alpha = rough_alpha;
        e.cavity = cavity;
        e.sun_vis = player_shadow;
        e.sky_vis = mix(1.0, light_hook::INDOOR_SKY_VIS, indoor_w);
        e.night_vis = player_moon;
        e.moon_vis = player_moon_lit;
        e.extra_g = sidn_e + highlight;
        e.points_l = scene_points(light_hook::exterior_surface(e), in.world_position.xyz);
        let moon = wow_light.monkey.moon;
        let lin = light_hook::exterior_light(
            e, L, wow_light.light_ambient.rgb, wow_light.light_diffuse.rgb,
            wow_light.monkey.modern, moon.xyz,
            moonlight_hook::MOON_TINT * max(moon.w, 0.0),
        );
        rgb = light_hook::linear_to_srgb_ext(lin);
    }
    // An M2 Mod or Mod2x batch draws the bare texel: the reference zeroes its tint·M2Color term and
    // forces the primary colour to the blend identity (`0x70c507`/`0x70c5b8`), so neither the
    // animated M2Color nor the body tint reaches it. Its alpha still does, through the lerp below.
    let is_mod = (u32(m.clutter_fade.z) & 128u) != 0u;
    let is_mod2x = (u32(m.clutter_fade.z) & 256u) != 0u;
    if ((is_mod || is_mod2x) && !is_wmo) {
        rgb = base.rgb;
    }

    // MONKEY (wet): rain on sky-exposed WMO/M2 surfaces (wet_hook.wgsl); interior, unlit,
    // Mod/Mod2x, additive and dry = untouched.
    let wet_dry = is_interior || interior_fogged || is_emissive || is_mod || is_mod2x
        || (u32(m.clutter_fade.z) & 4u) != 0u;
    // MONKEY (rainshelter): nothing gets wet under a roof, porch or bridge (the shelter grid).
    var wet_open = 1.0;
    if (wow_light.monkey.wet_a.y > 0.0) {
        let wet_st = wet_hook::shelter_taps(in.world_position.xyz, wow_light.shelter_hdr,
            wow_light.shelter_cfg);
        if (wet_st.live > 0.0) {
            wet_open = 1.0 - wet_hook::shelter_amount(wet_st, wow_light.shelter[wet_st.idx.x],
                wow_light.shelter[wet_st.idx.y], wow_light.shelter[wet_st.idx.z],
                wow_light.shelter[wet_st.idx.w], in.world_position.y, wow_light.shelter_cfg);
        }
    }
    let wet = wet_hook::wet_surface(rgb, n_lit, in.world_position.xyz,
        select(1.0, 0.0, wet_dry) * wet_open, wow_light.monkey);
    rgb = wet.albedo;
    if (wet.boost > 0.0) {
        // MODERN (lighting): unclamped, so a lit surface keeps its light above 1.0.
        rgb = rgb + wet_hook::wet_sheen(wet.boost, n_lit, normalize(view.world_position - in.world_position.xyz),
            L, wow_light.light_diffuse.rgb, wow_light.fog_color.rgb, player_shadow);
    }

    // Linear fog by planar eye depth, as in terrain.wgsl. Per-batch colour policy (`clutter_fade.z`
    // bits 4-6, the M2 state setter `0x70baf0`): 0 scene, 1 black (additive), 2 white (Mod),
    // 3 grey (Mod2x), 4 unfogged (render flag 0x02). Tag bit 30, not the static `model_flags.z`,
    // selects the interior triple: WMO content by the per-group `[0xca7f00]` gate on the pushes
    // `0x6b5190`/`0x6b62e0`, an entity M2 by its node's classification (`0x71c110`, `[node+0xc]`).
    var fog_color = wow_light.fog_color;
    var fog_span = wow_light.fog_params.xy;
    if (interior_fogged) {
        fog_color = wow_light.wmo_fog_color;
        fog_span = wow_light.wmo_fog_params.xy;
    }
    let fog_policy = (u32(m.clutter_fade.z) >> 4u) & 7u;
    if (fog_color.w > 0.5 && fog_policy != 4u) {
        var fog_rgb = fog_color.xyz;
        if (fog_policy == 1u) { fog_rgb = vec3<f32>(0.0); }
        else if (fog_policy == 2u) { fog_rgb = vec3<f32>(1.0); }
        else if (fog_policy == 3u) { fog_rgb = vec3<f32>(0.50196078); }
        // MONKEY (p0 fog hook): the shared fog law (fog_hook.wgsl).
        rgb = fog_hook::apply_fog(rgb, fog_rgb, fog_span, in.world_position.xyz,
            view.world_position, fog_policy == 0u, wow_light.monkey);
    }


    var out: WowFragOut;
    // Output alpha is tex × fade. Opaque intent (`clutter_fade.z` bit 3) pins it to 1: a no-op
    // under correct pipeline state, and a guard for macOS/Metal with an extra camera, where an
    // opaque draw can bind a blending pipeline and show the BLP's garbage alpha.
    let opaque_intent = (u32(m.clutter_fade.z) & 8u) != 0u;
    // Additive (`clutter_fade.z` bit 2, the bit `specialize` keys the (ONE, ONE) blend on): the
    // alpha weight folds into the colour here, in gamma, as the reference weights its source.
    let is_additive = (u32(m.clutter_fade.z) & 4u) != 0u;
    var out_rgb = rgb;
    if (is_additive) {
        out_rgb = out_rgb * faded_alpha;
        // MONKEY (post): additive M2 cards become HDR before their framebuffer blend stacks them.
        out_rgb = emissive_hook::emissive_boost(
            out_rgb, emissive_hook::EMISSIVE_M2_ADD, wow_light.light_diffuse.w, 1.0);
    }
    // Mod (bit 7) and Mod2x (bit 8) read no source alpha, so the fade rides the colour as in the
    // reference: texenv preset 5, `mix(prev.rgb, tex.rgb, prev.a)`, with the primary colour forced
    // to the blend identity (white, or 0.5 grey for Mod2x) and prev.a the instance alpha. The fog
    // above commutes with this because its white and grey are that identity.
    if (is_mod || is_mod2x) {
        let identity = select(vec3<f32>(1.0), vec3<f32>(0.5), is_mod2x);
        out_rgb = mix(identity, out_rgb, obj_fade);
    }
    // Raw gamma out: blending happens in gamma like the reference's byte framebuffer; the frame
    // decodes once, in the FFXGlow combine.
    out.color = vec4<f32>(out_rgb, select(faded_alpha, 1.0, opaque_intent));
    return out;
}
