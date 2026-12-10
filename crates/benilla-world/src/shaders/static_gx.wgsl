// The retained static-world pass: the static world (ADT doodads, WMO groups, interior M2 props)
// drawn from retained buffers, with per-vertex flag words and a per-item record in place of
// materials. `StaticGx::divert` admits opaque and alpha-tested batches with no env map and no depth
// flags. Every lit item takes the one lighting law (`light_hook`), per fragment, over every light.

#import bevy_pbr::{
    mesh_view_bindings::{lights, view},
    shadows,
}
// MONKEY (shadow hook): the realtime directional-shadow term (fetch + edge/night fade) lives here.
#import benilla::shadow_hook
// GFX (moonlight): the additive moon term.
#import benilla::moonlight_hook
// MONKEY (p0 MonkeyFrame): the programme block's struct, mirrored after the point table.
#import benilla::monkey_frame
// MONKEY (p0 fog hook): the one distance-fog law every receiver calls.
#import benilla::fog_hook
// MONKEY (post): shared tier-gated HDR emission; Off is an exact identity.
#import benilla::emissive_hook
// MONKEY (wind): shared foliage vertex displacement; tree shadows intentionally stay static.
#import benilla::wind_hook
// MONKEY (wet): rain on surfaces (wet_hook.wgsl).
#import benilla::wet_hook
// GFX (parallax): the relief march (parallax_hook.wgsl).
#import benilla::parallax_hook
// MODERN (lighting): the shared linear light recipe.
#import benilla::light_hook

// Group 0 is Bevy's standard mesh-view bind group (view matrices, directional-light records and
// the shadow textures the retained pass reads).

// Prefix of lighting::global_light's buffer; field order in sync with it and wow_model.wgsl.
struct WowLight {
    light_ambient: vec4<f32>,
    light_diffuse: vec4<f32>,
    light_sun: vec4<f32>,
    light_spec: vec4<f32>,
    fog_color: vec4<f32>,
    fog_params: vec4<f32>,
    sh_c10_r: vec4<f32>,
    sh_c10_g: vec4<f32>,
    sh_c10_b: vec4<f32>,
    sh_c13_r: vec4<f32>,
    sh_c13_g: vec4<f32>,
    sh_c13_b: vec4<f32>,
    sh_c16: vec4<f32>,
    _water: array<vec4<f32>, 4>,
    grade: vec4<f32>,
    wmo_fog_color: vec4<f32>,
    wmo_fog_params: vec4<f32>,
    // One light list (step A): each light is TWO rows — `[pos.xyz, reach yd]`, `[rgb, 0]`. No
    // lanes: every light may light every surface in reach. wow_model.wgsl owns the full note.
    point_count: vec4<f32>,
    points: array<vec4<f32>, 512>,
    // MONKEY (p0 MonkeyFrame): the programme block after the point table (monkey_frame.wgsl).
    monkey: monkey_frame::MonkeyFrame,
    // MONKEY (rainshelter): the rain-occlusion grid (`weather/shelter.rs`): `[origin_x, origin_z,
    // 1/cell, active]`, `[base_y, cells per side, 0, 0]`, then one packed word a cell (wet_hook.wgsl).
    shelter_hdr: vec4<f32>,
    shelter_cfg: vec4<f32>,
    shelter: array<u32, 16384>,
    // lighting::prop_probes: 8192 slots of 7 rows; the buffer's later regions are not mirrored.
    prop_probes: array<vec4<f32>, 57344>,
}
@group(2) @binding(0) var<storage, read> wow_light: WowLight;
// Per-cell state (static_gx/render.rs `cell_layout`).
struct GxCell {
    // xyz = the bake's recentring origin (0974): world = vertex + origin.
    // MONKEY (room gate): `.w` is this REGION's identity — the WMO placement instance's entity
    // index, `bitcast` out of the float lane (the uniform's declared size is 16 bytes and must not
    // move; the lane was a hard 0.0 pad). 0 on terrain cells, which name no building.
    origin: vec4<f32>,
}
@group(1) @binding(0) var<uniform> cell: GxCell;
// The per-item records, indexed by the vertex word's low 16 bits: x the texture-array layer, y
// the WMO batch order (0 on cells), z the MOMT SIDN colour r|g<<8|b<<16 in gamma bytes, w flags:
// bit 0 exile kill, bits 1..=13 the interior-prop probe slot, bit 14 interior fog (`[0xca7f00]`).
@group(1) @binding(1) var<storage, read> recs: array<vec4<u32>>;
@group(1) @binding(2) var tex_array: texture_2d_array<f32>;
// Repeat and clamp model-albedo samplers: trilinear, aniso 8, the same as the entity path's.
@group(1) @binding(3) var samp_repeat: sampler;
@group(1) @binding(4) var samp_clamp: sampler;
// GFX (normal maps): the item's normal-map pool class (green-down tangent space), sampled with
// `samp_repeat`; the white class when the item has none, and then never read (record `x` high
// half 0).
@group(1) @binding(5) var normal_array: texture_2d_array<f32>;
// Record `x`: the albedo layer in the low 16 bits, `normal layer + 1` (0 = none) in the high 16.
// **Keep in sync with `static_gx/render.rs`'s `RECORD_NORMAL_SHIFT`.**
const RECORD_LAYER_MASK: u32 = 65535u;
const RECORD_NORMAL_SHIFT: u32 = 16u;

// Vertex word bits; keep in sync with static_gx/mod.rs WORD_*.
const WORD_WRAP_X: u32 = 65536u;    // 1 << 16
const WORD_WRAP_Y: u32 = 131072u;   // 1 << 17
const WORD_UNLIT: u32 = 262144u;    // 1 << 18
const WORD_FOG_OFF: u32 = 524288u;  // 1 << 19
const WORD_TEXTURED: u32 = 2097152u;  // 1 << 21
// The WMO lane: the entity path's per-material facts as bits.
const WORD_WMO: u32 = 4194304u;        // 1 << 22: model_flags.x, a WMO surface
const WORD_INTERIOR: u32 = 8388608u;   // 1 << 23: model_flags.z, an interior group
// The interior batch classes, read only by the SIDN glow's weight.
const WORD_CLASS_INT: u32 = 16777216u; // 1 << 24: tint.w == 1, an INT batch
const WORD_CLASS_TRANS: u32 = 33554432u; // 1 << 25: tint.w == 2, a TRANS batch
const WORD_WINDOW: u32 = 67108864u;    // 1 << 26: sidn.w, the WINDOW midpoint light
const WORD_HAS_VC: u32 = 134217728u;   // 1 << 27: the batch authors vertex colours
// INTERIOR without WMO is an interior M2 prop (interior fog, the indoor sky share).
// MONKEY (wind): alpha-tested leaf batch of a classified static tree/bush model.
const WORD_FOLIAGE_WIND: u32 = 536870912u; // 1 << 29

// Vanilla cutout ref (224/255) — wow_model.wgsl's VANILLA_ALPHA_KEY.
const VANILLA_ALPHA_KEY: f32 = 0.8784314;

// Group 3: the light-shadow atlas and its table (`shadow_hook::TorchTable`), bound under
// TORCH_SHADOWS, which the static_gx pipeline always sets.
#ifdef TORCH_SHADOWS
@group(3) @binding(0) var torch_depth: texture_depth_2d_array;
@group(3) @binding(1) var torch_samp: sampler_comparison;
@group(3) @binding(2) var<uniform> torch_table: shadow_hook::TorchTable;
#endif

fn wow_normalize(v: vec3<f32>) -> vec3<f32> {
    let l2 = dot(v, v);
    return select(vec3<f32>(0.0), normalize(v), l2 > 1e-12);
}

// MODERN (lighting, step B): THE visibility question — how much of light `i` (its index in
// `wow_light.points`) reaches `P`. The packer writes each light's shadow slot + 1 into its colour
// row's `.w` (0 = no map); a shadow cube answers today (1 where the light has none), a shadow ray
// later. Shadows are full: no strength floor and no distance fade.
fn point_visibility(i: u32, P: vec3<f32>, N: vec3<f32>) -> f32 {
#ifdef TORCH_SHADOWS
    let slot_plus = u32(wow_light.points[2u * i + 1u].w + 0.5);
    if (slot_plus == 0u || slot_plus > torch_table.count.x) {
        return 1.0;
    }
    return shadow_hook::light_shadow(torch_table.cubes[slot_plus - 1u], torch_table.count, P, N,
        torch_depth, torch_samp);
#else
    return 1.0;
#endif
}

// MODERN (lighting): every light in the table on one surface, per fragment (one light list,
// nothing picked per vertex): `light_hook::point_light` times the `modernPoint` gain and its
// visibility. Linear radiance.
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

// ---- the pass ----

struct GxVertex {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) word: u32,
    @location(4) anchor: vec3<f32>,
    // MOCV or the baked constant tint; white where the batch authors none (WORD_HAS_VC).
    @location(5) color: vec4<f32>,
}

struct GxVsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) world_position: vec4<f32>,
    @location(1) world_normal: vec3<f32>,
    // CENTROID, and this is load-bearing under MSAA. A partially covered pixel is shaded ONCE, at
    // the pixel centre — and at a geometry edge that centre can lie OUTSIDE the triangle, so a
    // centre-interpolated varying is EXTRAPOLATED past its vertices. For a UV into this lane's
    // shared pool that lands on unrelated texels, and the fragment comes back a saturated colour
    // that exists nowhere near it: single bright pixels strung along every seam, which is what
    // `gxMultisample 8` used to paint across interior walls. Centroid moves the sample point back
    // inside the covered area, so the UV is interpolated and never extrapolated.
    //
    // Measured on `daylight-if-forge`: six such pixels at 8x — (255,255,255), (37,35,255),
    // (204,26,33) against a (26,32,45) background — and none with this. The entity path does not
    // show it, which is why the fix is here and not in `wow_model.wgsl`.
    @location(2) @interpolate(perspective, centroid) uv: vec2<f32>,
    @location(3) @interpolate(flat) word: u32,
    @location(4) @interpolate(perspective, centroid) color: vec4<f32>,
}

@vertex
fn vertex(v: GxVertex) -> GxVsOut {
    var out: GxVsOut;
    // Exile kill bit (record w bit 0): every vertex of the item collapses to one point, so its
    // triangles are zero-area and rasterize nothing; triangles never span items.
    if ((recs[v.word & 0xffffu].w & 1u) != 0u) {
        out.position = vec4<f32>(0.0, 0.0, 2.0, 1.0);
        out.world_position = vec4<f32>(0.0);
        out.world_normal = vec3<f32>(0.0, 1.0, 0.0);
        out.uv = vec2<f32>(0.0);
        out.word = v.word;
        out.color = vec4<f32>(1.0);
        return out;
    }
    // Camera-relative for f32 precision: the recentred vertex plus (cell origin - camera).
    var p_cam = v.position + (cell.origin.xyz - view.world_position);
    var world = v.position + cell.origin.xyz;
    // MONKEY (wind): placement anchor is already baked per vertex. Only classified leaf-card
    // batches carry the bit; animated doodads were rejected before this retained path.
    if ((v.word & WORD_FOLIAGE_WIND) != 0u) {
        let offset = wind_hook::tree_offset(world, v.anchor, view.world_position, wow_light.monkey);
        world += offset;
        p_cam += offset;
    }
    out.world_position = vec4<f32>(world, 1.0);
    let view_rot = mat3x3<f32>(
        view.view_from_world[0].xyz,
        view.view_from_world[1].xyz,
        view.view_from_world[2].xyz,
    );
    out.position = view.clip_from_view * vec4<f32>(view_rot * p_cam, 1.0);
    // Authored MOBA batch order (record y, 0 on cells): a later coplanar batch wins reverse-Z
    // GreaterEqual in any draw order, because the draw sort does not keep authored order.
    out.position.z *= 1.0 + f32(recs[v.word & 0xffffu].y) * 1.1920929e-7;
    out.world_normal = v.normal;
    out.uv = v.uv;
    out.word = v.word;
    out.color = v.color;
    return out;
}

// **The depth-prepass half of this lane** — the same two discards as `fragment` above, and
// nothing else.
//
// The static world (never-fade doodads and WMO geometry — the trees and buildings) leaves
// bevy_pbr entirely and draws from retained buffers in this pass, so it was in no depth prepass
// at all. That made it invisible to everything reading the opaque scene's depth: the stylised
// water's column, its soft edge, and — the reason this exists — its screen-space reflection
// march, which could not reflect a single tree because no tree was in the depth it traces.
//
// **Both discards are load-bearing and neither is optional.** A prepass that wrote depth where
// the main pass discards is not a smaller version of this lane, it is a wrong one, and this
// project has already paid for that lesson once: `wdl.wgsl` cuts everything nearer than the
// far-clip wall, Bevy's stock prepass did not, and the coarse horizon's depth punched holes
// through every river valley in the world (`WdlExt::enable_prepass`). The farclip wall here is
// the same shape of cut, and the cutout is what keeps leaf cards and grass blades from writing
// depth as if they were solid.
//
// No colour target — only `DepthPrepass` is ever attached on this camera — so this returns
// nothing and exists purely for its `discard`s.
@fragment
fn fragment_prepass(in: GxVsOut) {
    // The hard farclip wall, verbatim from `fragment`.
    let eye_z = -(view.view_from_world * vec4<f32>(in.world_position.xyz, 1.0)).z;
    if (wow_light.fog_params.w > 0.0 && eye_z > wow_light.fog_params.w) {
        discard;
    }
#ifdef GX_CUTOUT
    // The cutout needs the texel's alpha and only its alpha, so this is the sample in `fragment`
    // with the colour work left out: the same layer, the same sampler choice, the same bias, and
    // like there every sample runs unconditionally before the textured flag selects (implicit
    // derivatives need uniform control flow; `word` is a per-primitive fragment input).
    let textured = (in.word & WORD_TEXTURED) != 0u;
    let wrap_x = (in.word & WORD_WRAP_X) != 0u;
    let wrap_y = (in.word & WORD_WRAP_Y) != 0u;
    let layer = select(0, i32(recs[in.word & 0xffffu].x & RECORD_LAYER_MASK), textured);
    let dims = vec2<f32>(textureDimensions(tex_array).xy);
    let inset = 0.5 / dims;
    var uv_mixed = in.uv;
    if (!wrap_x) {
        uv_mixed.x = clamp(uv_mixed.x, inset.x, 1.0 - inset.x);
    }
    if (!wrap_y) {
        uv_mixed.y = clamp(uv_mixed.y, inset.y, 1.0 - inset.y);
    }
    // PERF (depth prepass): and the same FETCH as `fragment`: with parallax on, `fragment`
    // samples every texel with `textureSampleGrad` on the render-scale-biased footprint (the cutout
    // never shifts, so its uv is `in.uv`); with it off, `textureSampleBias`. Mirroring the branch
    // keeps the key's edge on exactly the texel the colour pass keys, so the prepass never writes
    // depth on a pixel the colour pass then discards (a one-pixel hole to the clear colour).
    let duvx = dpdx(in.uv);
    let duvy = dpdy(in.uv);
    let gb = exp2(view.mip_bias);
    let gx = duvx * gb;
    let gy = duvy * gb;
    var a_repeat: f32;
    var a_clamp: f32;
    var a_mixed: f32;
    if (wow_light.monkey.relief.z > 0.0) {
        a_repeat = textureSampleGrad(tex_array, samp_repeat, in.uv, layer, gx, gy).a;
        a_clamp = textureSampleGrad(tex_array, samp_clamp, in.uv, layer, gx, gy).a;
        a_mixed = textureSampleGrad(tex_array, samp_repeat, uv_mixed, layer, gx, gy).a;
    } else {
        a_repeat = textureSampleBias(tex_array, samp_repeat, in.uv, layer, view.mip_bias).a;
        a_clamp = textureSampleBias(tex_array, samp_clamp, in.uv, layer, view.mip_bias).a;
        a_mixed = textureSampleBias(tex_array, samp_repeat, uv_mixed, layer, view.mip_bias).a;
    }
    var a = 1.0;
    if (textured) {
        if (wrap_x && wrap_y) {
            a = a_repeat;
        } else if (!wrap_x && !wrap_y) {
            a = a_clamp;
        } else {
            a = a_mixed;
        }
    }
    if (a < VANILLA_ALPHA_KEY) {
        discard;
    }
#endif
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

// GFX (normal maps): `n` bent by the item's normal map (`monkey.surf`: x strength, y/z fade
// start/end yd, w green flip), with a tangent frame from screen derivatives since the baked mesh
// carries no tangents; `n` unchanged when the cvar is off, the item has no map, or past the fade.
// The sample runs whenever the cvar is on, like the albedo's: implicit derivatives need uniform
// control flow, and the per-item choice is a select after it. `uv` is the parallax-shifted UV
// (`in.uv` without parallax); `dpx`/`dpy`/`duvx`/`duvy` are the fragment's hoisted derivatives
// of its camera offset and of `in.uv`. With parallax on (`relief.z > 0`) the map is read with
// explicit gradients of the UNSHIFTED footprint, like the albedo.
// MODERN (lighting): it also hands back the GGX alpha estimated from the map (the fine normal
// against the same map two mips coarser; a smooth or absent map keeps the base roughness) and,
// where `cavity_on` (no march supplied one), the crevice term from the depth in the map's alpha
// against its surroundings, as the march's occlusion reads it (1 = open).
struct GxNormal {
    n: vec3<f32>,
    alpha: f32,
    cavity: f32,
}

fn gx_normal_mapped(
    in: GxVsOut,
    n: vec3<f32>,
    uv: vec2<f32>,
    dpx: vec3<f32>,
    dpy: vec3<f32>,
    duvx: vec2<f32>,
    duvy: vec2<f32>,
    cavity_on: bool,
) -> GxNormal {
    var out: GxNormal;
    out.n = n;
    out.alpha = light_hook::ROUGHNESS_BASE * light_hook::ROUGHNESS_BASE;
    out.cavity = 1.0;
    let surf = wow_light.monkey.surf;
    if (surf.x <= 0.0) {
        return out;
    }
    let n_slot = recs[in.word & 0xffffu].x >> RECORD_NORMAL_SHIFT;
    let n_layer = i32(max(n_slot, 1u) - 1u);
    var m: vec4<f32>;
    if (wow_light.monkey.relief.z > 0.0) {
        let gb = exp2(view.mip_bias);
        m = textureSampleGrad(normal_array, samp_repeat, uv, n_layer, duvx * gb, duvy * gb);
    } else {
        m = textureSampleBias(normal_array, samp_repeat, uv, n_layer, view.mip_bias);
    }
    var nt = m.xyz * 2.0 - 1.0;
    let dist = distance(in.world_position.xyz, view.world_position.xyz);
    let k = surf.x * (1.0 - smoothstep(surf.y, surf.z, dist));
    let on = n_slot != 0u && (in.word & WORD_TEXTURED) != 0u && (in.word & WORD_UNLIT) == 0u;
    if (!on || k <= 0.0 || dot(n, n) < 0.5) {
        return out;
    }
    if (surf.w > 0.5) {
        nt.y = -nt.y;
    }
    let dpy_perp = cross(dpy, n);
    let dpx_perp = cross(n, dpx);
    let T = dpy_perp * duvx.x + dpx_perp * duvy.x;
    let B = dpy_perp * duvx.y + dpx_perp * duvy.y;
    let inv = inverseSqrt(max(max(dot(T, T), dot(B, B)), 1.0e-20));
    nt = normalize(vec3<f32>(nt.xy * k, max(nt.z, 0.05)));
    out.n = normalize(T * inv * nt.x + B * inv * nt.y + n * nt.z);
    let gc = exp2(view.mip_bias) * 4.0;
    var nc = textureSampleGrad(normal_array, samp_repeat, uv, n_layer, duvx * gc, duvy * gc).xyz * 2.0 - 1.0;
    if (surf.w > 0.5) {
        nc.y = -nc.y;
    }
    nc = normalize(vec3<f32>(nc.xy * k, max(nc.z, 0.05)));
    out.alpha = light_hook::surface_alpha(light_hook::ROUGHNESS_BASE, nt, nc);
    let occ = wow_light.monkey.relief_b.y;
    if (cavity_on && occ > 0.0) {
        let local = parallax_hook::parallax_local_depth(
            normal_array, samp_repeat, uv, n_layer, n_layer, vec2<f32>(1.0, 0.0),
            vec2<f32>(0.0), vec4<f32>(0.0, 0.0, 0.0, 1.0),
        );
        let fade = 1.0 - smoothstep(surf.y, surf.z, dist);
        let below = clamp((m.a - local) * parallax_hook::PARALLAX_OCCLUSION_GAIN, 0.0, 1.0);
        out.cavity = 1.0 - parallax_hook::PARALLAX_OCCLUSION_MAX * occ * below * fade;
    }
    return out;
}

// MODERN (lighting): the shading point of an item: sRGB `albedo_g`, bumped normal `n`, GGX
// `alpha`, crevice term `cavity`.
fn gx_surface(albedo_g: vec3<f32>, in: GxVsOut, n: vec3<f32>, alpha: f32, cavity: f32) -> light_hook::Surface {
    var s: light_hook::Surface;
    s.albedo = light_hook::srgb_to_linear(albedo_g);
    s.n = n;
    s.v = normalize(view.world_position.xyz - in.world_position.xyz);
    s.alpha = alpha;
    s.cavity = cavity;
    return s;
}

// MODERN (lighting): a lit item through the one law (`light_hook::exterior_light`), returned
// sRGB-encoded (extended above 1.0) for the world target. `extra_g` is added light (the SIDN glow).
fn gx_lit(
    albedo_g: vec3<f32>,
    in: GxVsOut,
    n: vec3<f32>,
    alpha: f32,
    cavity: f32,
    sun_vis: f32,
    night_vis: f32,
    moon_vis: f32,
    extra_g: vec3<f32>,
) -> vec3<f32> {
    var e: light_hook::Exterior;
    e.albedo_g = albedo_g;
    e.filter_g = vec3<f32>(1.0);
    e.n = n;
    e.v = normalize(view.world_position.xyz - in.world_position.xyz);
    e.alpha = alpha;
    e.cavity = cavity;
    e.sun_vis = sun_vis;
    e.sky_vis = select(1.0, light_hook::INDOOR_SKY_VIS, (in.word & WORD_INTERIOR) != 0u);
    e.night_vis = night_vis;
    e.moon_vis = moon_vis;
    e.extra_g = extra_g;
    e.points_l = scene_points(light_hook::exterior_surface(e), in.world_position.xyz);
    let moon = wow_light.monkey.moon;
    return light_hook::linear_to_srgb_ext(light_hook::exterior_light(
        e, -normalize(wow_light.light_sun.xyz), wow_light.light_ambient.rgb,
        wow_light.light_diffuse.rgb, wow_light.monkey.modern, moon.xyz,
        moonlight_hook::MOON_TINT * max(moon.w, 0.0),
    ));
}

@fragment
fn fragment(in: GxVsOut) -> @location(0) vec4<f32> {
    // The hard farclip wall: per-pixel planar eye-Z, the same plane as the entity path.
    let eye_z = -(view.view_from_world * vec4<f32>(in.world_position.xyz, 1.0)).z;
    if (wow_light.fog_params.w > 0.0 && eye_z > wow_light.fog_params.w) {
        discard;
    }
    // GFX (normal maps) / (parallax): the screen-derivative frame's inputs, taken here in uniform
    // control flow (see `nm_cam_offset` for why the camera-relative position).
    let cam_off = nm_cam_offset(in.position);
    let dpx = dpdx(cam_off);
    let dpy = dpdy(cam_off);
    let duvx = dpdx(in.uv);
    let duvy = dpdy(in.uv);
    // Both faces light from the submitted normal (no GL_LIGHT_MODEL_TWO_SIDE in the reference);
    // this pipeline never negates back faces, so it has no front-face select like wow_model.wgsl.
    let n_geo = wow_normalize(in.world_normal);
    let wrap_x = (in.word & WORD_WRAP_X) != 0u;
    let wrap_y = (in.word & WORD_WRAP_Y) != 0u;

    // GFX (parallax): march the view ray into the item's relief (its normal map's alpha, the
    // DepthMaps depth; 0 where it has none) and sample the albedo and normal map where it lands.
    // Only lit, textured items with a normal map that repeat on both axes (a clamped or atlased
    // texture would march off its own picture), and never the alpha-keyed cutout pass (leaves,
    // fences: the key's edge must not move). `relief.z` is exactly 0 with `parallax 0`: every
    // fetch is then the old `textureSampleBias`, bit for bit. With it on, every fetch is
    // `textureSampleGrad` on the UNSHIFTED footprint (render-scale bias folded in), so mip
    // selection does not jump at the relief's edges.
    let par_on = wow_light.monkey.relief.z > 0.0;
    let gb = exp2(view.mip_bias);
    let gx = duvx * gb;
    let gy = duvy * gb;
    var uv_p = in.uv;
    // GFX (parallax self-shadow): the sun's share that reaches the hit (1 = all); GFX (depth
    // occlusion): the albedo's darkening (1 = none). Exactly 1 unless parallax marched.
    var par_sun = 1.0;
    var par_occ = 1.0;
    // MODERN (lighting): whether the march supplied the crevice term (`par_occ`).
    var marched = false;
#ifndef GX_CUTOUT
    let rec_x = recs[in.word & 0xffffu].x;
    let n_slot = rec_x >> RECORD_NORMAL_SHIFT;
    let marchable = n_slot != 0u && (in.word & WORD_TEXTURED) != 0u
        && (in.word & WORD_UNLIT) == 0u && wrap_x && wrap_y && dot(n_geo, n_geo) >= 0.5;
    if (par_on && marchable) {
        // The ray follows the triangle's real plane, from the screen derivatives above, not the
        // model's normal: many WMO blocks average their vertex normals across 90° corners, so
        // near an edge `n_geo` leans up to 45° off the face, the march misjudges the viewing
        // angle, and the texture smeared across flat faces (Ironforge's forges and ledges).
        // Lighting keeps `n_geo`. Flipped to the model normal's side; a degenerate triangle
        // keeps `n_geo`.
        let fc = cross(dpx, dpy);
        var n_face = n_geo;
        if (dot(fc, fc) > 1.0e-20) {
            n_face = normalize(fc);
            if (dot(n_face, n_geo) < 0.0) {
                n_face = -n_face;
            }
        }
        // Relief stays whole down to shallow angles, where parallax shows best: only the last
        // few degrees before looking exactly along the face (cosine 0.05 to 0.02, where the
        // slide grows without bound) fade it. Up to 48 steps there: a ray along the surface
        // crosses the most texture.
        let ray = parallax_hook::parallax_ray(
            cam_off, dpx, dpy, duvx, duvy, n_face, wow_light.monkey.relief,
            vec2<f32>(0.02, 0.05), 48.0, -normalize(wow_light.light_sun.xyz),
        );
        let n_layer = i32(n_slot - 1u);
        let hit = parallax_hook::parallax_march(
            normal_array, samp_repeat, in.uv, n_layer, n_layer, vec2<f32>(1.0, 0.0),
            vec2<f32>(0.0), vec4<f32>(0.0, 0.0, 0.0, 1.0), gx, gy, ray,
        );
        uv_p = hit.uv;
        marched = true;
        // The sun-facing march runs wherever the sun can land (indoors too, through an opening),
        // and its shade leaves with the sun at night as the realtime shadow does.
        let shade = wow_light.monkey.relief_b;
        if (shade.x > 0.0) {
            let ps = parallax_hook::parallax_self_shadow(
                normal_array, samp_repeat, hit, n_layer, n_layer, vec2<f32>(1.0, 0.0),
                vec2<f32>(0.0), vec4<f32>(0.0, 0.0, 0.0, 1.0), gx, gy, ray, shade.x,
            );
            par_sun = mix(1.0, ps, shadow_hook::sun_shadow_w(wow_light.fog_params.z));
        }
        if (shade.y > 0.0) {
            let local = parallax_hook::parallax_local_depth(
                normal_array, samp_repeat, hit.uv, n_layer, n_layer, vec2<f32>(1.0, 0.0),
                vec2<f32>(0.0), vec4<f32>(0.0, 0.0, 0.0, 1.0),
            );
            par_occ = parallax_hook::parallax_occlusion(hit, ray, local, shade.y);
        }
    }
#endif

    // The sampler follows the wrap flags; a mixed batch clamps its clamped axis a half texel in.
    // Every sample runs unconditionally: implicit derivatives need uniform control flow.
    var base = vec4<f32>(1.0);
    if ((in.word & WORD_TEXTURED) != 0u) {
        let layer = i32(recs[in.word & 0xffffu].x & RECORD_LAYER_MASK);
        let dims = vec2<f32>(textureDimensions(tex_array).xy);
        let inset = 0.5 / dims;
        var uv_mixed = uv_p;
        if (!wrap_x) {
            uv_mixed.x = clamp(uv_mixed.x, inset.x, 1.0 - inset.x);
        }
        if (!wrap_y) {
            uv_mixed.y = clamp(uv_mixed.y, inset.y, 1.0 - inset.y);
        }
        // The render-scale LOD bias: bevy's material path applies it for free, this lane by hand.
        var c_repeat: vec4<f32>;
        var c_clamp: vec4<f32>;
        var c_mixed: vec4<f32>;
        if (par_on) {
            c_repeat = textureSampleGrad(tex_array, samp_repeat, uv_p, layer, gx, gy);
            c_clamp = textureSampleGrad(tex_array, samp_clamp, uv_p, layer, gx, gy);
            c_mixed = textureSampleGrad(tex_array, samp_repeat, uv_mixed, layer, gx, gy);
        } else {
            c_repeat = textureSampleBias(tex_array, samp_repeat, in.uv, layer, view.mip_bias);
            c_clamp = textureSampleBias(tex_array, samp_clamp, in.uv, layer, view.mip_bias);
            c_mixed = textureSampleBias(tex_array, samp_repeat, uv_mixed, layer, view.mip_bias);
        }
        if (wrap_x && wrap_y) {
            base = c_repeat;
        } else if (!wrap_x && !wrap_y) {
            base = c_clamp;
        } else {
            base = c_mixed;
        }
    }
#ifdef GX_CUTOUT
    if (base.a < VANILLA_ALPHA_KEY) {
        discard;
    }
#endif
    // GFX (normal maps): the shading normal, bent by the item's normal map. The shadow lookups
    // below keep `n_geo` for their surface offset, so a map never moves a shadow's edge.
    let gn = gx_normal_mapped(in, n_geo, uv_p, dpx, dpy, duvx, duvy, !marched);
    let n_lit = gn.n;
    let cavity = select(gn.cavity, par_occ, marched);
    let L = -normalize(wow_light.light_sun.xyz);
    // A colour-less batch takes a constant 1.0, not interpolated white: interpolating a constant
    // attribute gives 1.0±ε, and base × 0.99999994 rounds about half the pixels one byte down.
    let has_vc = (in.word & WORD_HAS_VC) != 0u;
    let vc = select(vec4<f32>(1.0), in.color, has_vc);
    let folded = select(base.rgb, base.rgb * vc.rgb, has_vc);
    // The sun's shadow on every lit surface, indoors too: the roof decides whether the sun reaches
    // a room, through its windows and doors where it does. The moon rides the same fetch.
    var world_shadow = 1.0;
    // An unlit batch emits its own colour (`light_hook::emitted`); a lit one is lit below.
    var rgb = light_hook::linear_to_srgb_ext(light_hook::emitted(folded));
    if ((in.word & WORD_UNLIT) == 0u) {
        let view_z = (view.view_from_world * in.world_position).z;
        let cam_dist = distance(in.world_position.xyz, view.world_position.xyz);
        let terms = shadow_hook::realtime_shadow_moonlit(
            in.world_position,
            n_geo,
            view_z,
            cam_dist,
            wow_light.wmo_fog_params.z,
            shadow_hook::sun_shadow_w(wow_light.fog_params.z),
            shadow_hook::moon_shadow_w(wow_light.fog_params.z),
            wow_light.monkey.misc.w,
        );
        // GFX (parallax self-shadow): the relief's own shade joins the realtime one (×1 when off).
        world_shadow = terms.x * par_sun;
        var albedo = folded;
        var sidn_e = vec3<f32>(0.0);
        if ((in.word & WORD_WMO) != 0u) {
            // MOCV is the artists' baked light, so a WMO surface's colour is its texture alone
            // (the entity path's algebra: (tex×vc)/max(vc, 1/255) is not tex in floats; keep it).
            albedo = folded / max(vc.rgb, vec3<f32>(1.0 / 255.0));
            // SIDN night glow (MOMT 0x10): the authored emissive × the live night fraction, added
            // light; none on an interior INT batch, weighted by MOCV alpha on a TRANS one.
            let rec = recs[in.word & 0xffffu];
            let sidn_rgb = vec3<f32>(
                f32(rec.z & 0xffu),
                f32((rec.z >> 8u) & 0xffu),
                f32((rec.z >> 16u) & 0xffu),
            ) / 255.0;
            var sidn_w = 1.0;
            if ((in.word & WORD_INTERIOR) != 0u) {
                if ((in.word & WORD_CLASS_TRANS) != 0u) {
                    sidn_w = vc.a;
                } else if ((in.word & WORD_CLASS_INT) != 0u) {
                    sidn_w = 0.0;
                }
            }
            sidn_e = sidn_rgb * (wow_light.grade.x * sidn_w);
            // The bloom window gain lifts only this light term, before fog.
            if ((in.word & WORD_WINDOW) != 0u) {
                sidn_e = emissive_hook::emissive_boost(
                    sidn_e, emissive_hook::EMISSIVE_WMO_WINDOW, wow_light.light_diffuse.w, 1.0);
            }
        }
        rgb = gx_lit(albedo, in, n_lit, gn.alpha, cavity, world_shadow, terms.y, terms.z, sidn_e);
    }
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
    // MONKEY (wet): rain on sky-exposed surfaces (wet_hook.wgsl); interior, unlit and dry = untouched.
    let wet = wet_hook::wet_surface(rgb, n_lit, in.world_position.xyz,
        // MONKEY (fix-wet): lit WMO windows (WORD_WINDOW) are not darkened by rain either.
        select(1.0, 0.0, (in.word & (WORD_INTERIOR | WORD_UNLIT | WORD_WINDOW)) != 0u) * wet_open,
        wow_light.monkey);
    rgb = wet.albedo;
    if (wet.boost > 0.0) {
        // MODERN (lighting): unclamped, so a lit surface keeps its light above 1.0.
        rgb = rgb + wet_hook::wet_sheen(wet.boost, n_lit, normalize(view.world_position - in.world_position.xyz),
            L, wow_light.light_diffuse.rgb, wow_light.fog_color.rgb, world_shadow);
    }
    // The scene fog (fog_hook.wgsl); other fog modes belong to blends never admitted here. The interior triple
    // keys on the per-frame record bit, not `WORD_INTERIOR`: the client sets it per group under
    // `[0xca7f00]` (`0x6b5190` for surfaces, `0x6b62e0` for the group's doodads).
    var fog_color = wow_light.fog_color;
    var fog_span = wow_light.fog_params.xy;
    if ((recs[in.word & 0xffffu].w & 16384u) != 0u) {
        fog_color = wow_light.wmo_fog_color;
        fog_span = wow_light.wmo_fog_params.xy;
    }
    if (fog_color.w > 0.5 && (in.word & WORD_FOG_OFF) == 0u) {
        rgb = fog_hook::apply_fog(rgb, fog_color.xyz, fog_span, in.world_position.xyz,
            view.world_position, true, wow_light.monkey);
    }
    // MONKEY (post): SIDN/window light crosses 1.0 only at night and when bloom is armed; the
    // gain is applied to `sidn_e` above (MONKEY fix-post).
    // Gamma-space output; alpha pinned 1.0, every draw here is opaque.
    return vec4<f32>(rgb, 1.0);
}
