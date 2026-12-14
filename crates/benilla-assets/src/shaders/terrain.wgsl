// Terrain splat shader: a custom vertex and fragment stage on Bevy's StandardMaterial. Blends up to
// four tiled layers by a per-chunk alpha map, lit as the reference's fixed-function terrain:
//   diffuse  = clamp(ambient (row 1) + diffuse (row 0)·max(N·L, 0) + Σ point·att·N·L), evaluated
//     and clamped per vertex (GL T&L), Gouraud-interpolated, modulated 1× into the texture;
//   specular = clamp(row 9 · max(N·H, 0)^20) per vertex (local viewer), times the sheen mask (the
//     `_s` texture's per-texel alpha, blended like the colour), added after the modulate.
// Evaluated per pixel, or unmasked, the near-white row 9 would wash lit ground to cream.
//
// Bevy's `VertexOutput` has no slot for the interpolated specular, so the vertex transform and IO
// struct are our own and `main_pass_post_lighting_processing` is dropped; fog is in-shader.

#import bevy_pbr::{
    mesh_functions,
    forward_io::Vertex,
    view_transformations::position_world_to_clip,
    mesh_view_bindings::{lights, view},
    shadows,
}
// MONKEY (shadow hook): the realtime directional-shadow term (fetch + edge/night fade) lives here.
#import benilla::shadow_hook
// GFX (moonlight): the additive moon term.
#import benilla::moonlight_hook
// MONKEY (p0 fog hook): the one distance-fog law every receiver calls.
#import benilla::fog_hook
// MONKEY (wet): rain on surfaces (wet_hook.wgsl).
#import benilla::wet_hook
// GFX (parallax): the relief march (parallax_hook.wgsl).
#import benilla::parallax_hook
// MODERN (lighting): the shared linear light recipe.
#import benilla::light_hook
// M2: the scene's shared inputs (frame light, point lights and their shadows, fog, rain shelter).
#import benilla::scene

@group(#{MATERIAL_BIND_GROUP}) @binding(100) var layer_array: texture_2d_array<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(104) var alpha_array: texture_2d_array<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(105) var splat_samp: sampler;
// GFX (normal maps): the layers' green-down tangent-space normal maps, index for index with
// `layer_array` (flat where a layer has none), sampled with `splat_samp`.
@group(#{MATERIAL_BIND_GROUP}) @binding(111) var normal_array: texture_2d_array<f32>;


// Per-tile Vec4 uniforms packed into ONE buffer (binding 106) — the field order here MUST match the
// Rust `TerrainExtension` struct. Light + fog live in the shared global-light storage buffer (below);
// what's left is just the per-tile layer tiling factor.
//   params — x = layer tiling factor; yzw unused.
struct TerrainParams {
    params: vec4<f32>,
};
@group(#{MATERIAL_BIND_GROUP}) @binding(106) var<uniform> t: TerrainParams;

// The vertex→fragment payload: what the splat fragment needs. Same struct on both stages, so
// `@builtin(position)` is clip-position out / frag-coord in.
struct TerrainVsOut {
    // `@invariant`, because this lane is in the DEPTH PREPASS. Bevy's prepass computes the same
    // position in its own shader and the main pass then tests `GreaterEqual` against what it wrote;
    // two compilations of one expression are not otherwise obliged to agree to the last bit, and a
    // position one ULP short is a discarded fragment rather than a slightly wrong one. It cost
    // nothing measurable here and is the standard guard for a material that draws in both passes.
    @builtin(position) @invariant clip_position: vec4<f32>,
    @location(0) world_position: vec4<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) uv_b: vec2<f32>,
    @location(4) color: vec4<f32>,
    // The receiver normal, for the shadow lookups' slope-aware bias and the per-fragment light.
    @location(7) world_normal: vec3<f32>,
}

@vertex
fn vertex(in: Vertex) -> TerrainVsOut {
    var out: TerrainVsOut;
    let world_from_local = mesh_functions::get_world_from_local(in.instance_index);
    out.world_position =
        mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(in.position, 1.0));
    out.clip_position = position_world_to_clip(out.world_position.xyz);
    let world_normal = mesh_functions::mesh_normal_local_to_world(in.normal, in.instance_index);
    out.world_normal = world_normal;
    out.uv = in.uv;
    out.uv_b = in.uv_b;
    out.color = in.color;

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

// GFX (normal maps): a normal-array texel's tangent-space normal. The array keeps only x and y
// (`terrain::read_normal_layer`), so blue is free for the parallax depth: z is rebuilt, since a
// tangent-space normal points out of the surface. The flat texel (0.5, 0.5) is straight up.
fn nm_unpack(m: vec4<f32>) -> vec3<f32> {
    let xy = m.xy * 2.0 - 1.0;
    return vec3<f32>(xy, sqrt(max(1.0 - dot(xy, xy), 0.0)));
}

// GFX (parallax): parallax occlusion mapping for the ground (`benilla::parallax_hook`). Returns
// the layer UV where the view ray, entering the surface at `uv`, first meets the relief: the depth
// field sinks below the surface by up to `relief.z` yards (the ground's depth, `relief_b.z`), and every layer fetch then reads there,
// so grooves and gaps sink in, shift with the view, and the stones in front hide what lies behind
// them. Only the two layers with the most splat weight are marched (their depths, the normal
// array's blue, mixed by weight and height-blended as the colour is: two fetches a step, not four).
// What the ground's march hands back: the layer UV, the sun's share that reaches it (GFX parallax
// self-shadow; 1 = all) and the albedo's darkening (GFX depth occlusion; 1 = none).
struct TerrainRelief {
    uv: vec2<f32>,
    sun: f32,
    occ: f32,
}

fn terrain_parallax(
    uv: vec2<f32>,
    cam_off: vec3<f32>,
    dpx: vec3<f32>,
    dpy: vec3<f32>,
    duvx: vec2<f32>,
    duvy: vec2<f32>,
    n: vec3<f32>,
    w: vec4<f32>,
    li: vec4<i32>,
    relief: vec4<f32>,
) -> TerrainRelief {
    var out: TerrainRelief;
    out.uv = uv;
    out.sun = 1.0;
    out.occ = 1.0;
    // The ground keeps its grazing fade (gone below a cosine of 0.08, whole above 0.25) and 24
    // steps at most.
    let ray = parallax_hook::parallax_ray(
        cam_off, dpx, dpy, duvx, duvy, n, relief, vec2<f32>(0.08, 0.25), 24.0,
        scene::to_sun(),
    );
    if (ray.steps <= 0.0) {
        return out;
    }
    // The two heaviest layers.
    var ia = 0;
    for (var k = 1; k < 4; k++) {
        if (w[k] > w[ia]) {
            ia = k;
        }
    }
    var ib = select(0, 1, ia == 0);
    for (var k = 0; k < 4; k++) {
        if (k != ia && w[k] > w[ib]) {
            ib = k;
        }
    }
    let lw = vec2<f32>(w[ia], w[ib]);
    let mask = vec4<f32>(0.0, 0.0, 1.0, 0.0);
    let hit = parallax_hook::parallax_march(
        normal_array, splat_samp, uv, li[ia], li[ib], lw, relief.xy, mask, duvx, duvy, ray,
    );
    out.uv = hit.uv;
    let shade = scene::settings().relief_b;
    if (shade.x > 0.0) {
        out.sun = parallax_hook::parallax_self_shadow(
            normal_array, splat_samp, hit, li[ia], li[ib], lw, relief.xy, mask, duvx, duvy, ray,
            shade.x,
        );
    }
    if (shade.y > 0.0) {
        let local = parallax_hook::parallax_local_depth(
            normal_array, splat_samp, hit.uv, li[ia], li[ib], lw, relief.xy, mask,
        );
        out.occ = parallax_hook::parallax_occlusion(hit, ray, local, shade.y);
    }
    return out;
}

@fragment
fn fragment(in: TerrainVsOut) -> @location(0) vec4<f32> {
    // The far-clip wall: the reference clips the detailed world per pixel at its far plane
    // (`farclip`, about 777 yd). Discard beyond `fog_params.w` (0 disables) on planar eye-Z.
    if (scene::far_clip() > 0.0) {
        let clip_z = -(view.view_from_world * vec4<f32>(in.world_position.xyz, 1.0)).z;
        if (clip_z > scene::far_clip()) {
            discard;
        }
    }

    // Per-chunk array indices baked per vertex, COLOR the 4 layers and UV1.x the alpha; constant
    // across a chunk, so they interpolate back to the integer.
    let li = vec4<i32>(round(in.color));
    let ai = i32(round(in.uv_b.x));

    let tiled = in.uv * t.params.x;
    // The alpha and shadow maps (one untiled 64² grid per chunk) share the layers' repeat sampler,
    // so a linear footprint at a chunk edge would wrap to the far edge; a half-texel inset clamps.
    let auv = clamp(in.uv, vec2<f32>(0.5 / 64.0), vec2<f32>(1.0 - 0.5 / 64.0));
    let a = textureSample(alpha_array, splat_samp, auv, ai);
    // The four layers' splat weights (the colour mix below, written out as weights).
    var hw = vec4<f32>(
        (1.0 - a.r) * (1.0 - a.g) * (1.0 - a.b),
        a.r * (1.0 - a.g) * (1.0 - a.b),
        a.g * (1.0 - a.b),
        a.b,
    );

    // GFX (normal maps) / (parallax): the screen-derivative tangent frame's inputs, taken here in
    // uniform control flow (see `nm_cam_offset` for why the camera-relative position).
    let surf = scene::settings().surf;
    // GFX (parallax): the ground marches its own depth (`relief_b.z`, deeper than buildings and
    // props, which keep `relief.z`); the rest of the row is shared.
    let relief_row = scene::settings().relief;
    let relief = vec4<f32>(relief_row.xy, scene::settings().relief_b.z, relief_row.w);
    let cam_off = nm_cam_offset(in.clip_position);
    let dp1 = dpdx(cam_off);
    let dp2 = dpdy(cam_off);
    let duv1 = dpdx(tiled);
    let duv2 = dpdy(tiled);
    let n_geo = normalize(in.world_normal);

    // GFX (parallax): march the view ray into the ground's relief and sample every layer where it
    // lands. The ground's depth is exactly 0 with `parallax 0`: the layers are sampled as before, bit for
    // bit. With it on, every fetch is `textureSampleGrad` on the UNSHIFTED footprint (with the
    // render scale's mip bias folded in), so mip selection does not jump at the relief's edges.
    let par_on = relief.z > 0.0;
    var uv_l = tiled;
    var par_sun = 1.0;
    var par_occ = 1.0;
    if (par_on) {
        let tr = terrain_parallax(tiled, cam_off, dp1, dp2, duv1, duv2, n_geo, hw, li, relief);
        uv_l = tr.uv;
        par_sun = tr.sun;
        par_occ = tr.occ;
    }
    let gb = exp2(view.mip_bias);
    let gx = duv1 * gb;
    let gy = duv2 * gb;

    // `.a` is the `_s` texture's sheen mask, 0 without an `_s`. `view.mip_bias` undoes the coarser
    // mip a render scale below 1 picks; the alpha and shadow arrays have one mip, so only the
    // layers take it.
    var s0: vec4<f32>;
    var s1: vec4<f32>;
    var s2: vec4<f32>;
    var s3: vec4<f32>;
    if (par_on) {
        s0 = textureSampleGrad(layer_array, splat_samp, uv_l, li.x, gx, gy);
        s1 = textureSampleGrad(layer_array, splat_samp, uv_l, li.y, gx, gy);
        s2 = textureSampleGrad(layer_array, splat_samp, uv_l, li.z, gx, gy);
        s3 = textureSampleGrad(layer_array, splat_samp, uv_l, li.w, gx, gy);
    } else {
        s0 = textureSampleBias(layer_array, splat_samp, tiled, li.x, view.mip_bias);
        s1 = textureSampleBias(layer_array, splat_samp, tiled, li.y, view.mip_bias);
        s2 = textureSampleBias(layer_array, splat_samp, tiled, li.z, view.mip_bias);
        s3 = textureSampleBias(layer_array, splat_samp, tiled, li.w, view.mip_bias);
    }

    // GFX (normal maps) / (height blend): the four layers' normal-array texels (xy the normal, z
    // the parallax depth, w the blend height; see `nm_unpack`), sampled once for both lanes. The
    // conditions read the uniform light buffer, so the samples stay in uniform control flow.
    var m0 = vec4<f32>(0.5, 0.5, 0.0, 0.5);
    var m1 = m0;
    var m2 = m0;
    var m3 = m0;
    if (surf.x > 0.0 || relief.x > 0.0) {
        if (par_on) {
            m0 = textureSampleGrad(normal_array, splat_samp, uv_l, li.x, gx, gy);
            m1 = textureSampleGrad(normal_array, splat_samp, uv_l, li.y, gx, gy);
            m2 = textureSampleGrad(normal_array, splat_samp, uv_l, li.z, gx, gy);
            m3 = textureSampleGrad(normal_array, splat_samp, uv_l, li.w, gx, gy);
        } else {
            m0 = textureSampleBias(normal_array, splat_samp, tiled, li.x, view.mip_bias);
            m1 = textureSampleBias(normal_array, splat_samp, tiled, li.y, view.mip_bias);
            m2 = textureSampleBias(normal_array, splat_samp, tiled, li.z, view.mip_bias);
            m3 = textureSampleBias(normal_array, splat_samp, tiled, li.w, view.mip_bias);
        }
    }

    var color = s0.rgb;
    color = mix(color, s1.rgb, a.r);
    color = mix(color, s2.rgb, a.g);
    color = mix(color, s3.rgb, a.b);

    // The sheen mask, blended with the colour's splat weights (the fragment program's
    // `secondary · texture[0].w`).
    var specmask = s0.a;
    specmask = mix(specmask, s1.a, a.r);
    specmask = mix(specmask, s2.a, a.g);
    specmask = mix(specmask, s3.a, a.b);

    // GFX (height blend): the same four layers, but where two meet the HIGHER texel wins: each
    // layer's score is its splat weight plus 0.6 of its height (`HEIGHT_BLEND_LIFT`, which the
    // parallax march shares), and only layers within
    // `relief.y` (the softness) of the best score show, so rock pokes through snow and mud
    // fills the cracks first. 0.6 < 1 keeps a full-weight layer winning outright, so a layer
    // shows only inside its painted transition; a layer with no weight never shows. `relief.x`
    // fades from the stock blend to this one. 0 skips it: the stock splat, bit for bit.
    if (relief.x > 0.0) {
        let score = hw + parallax_hook::HEIGHT_BLEND_LIFT * vec4<f32>(m0.w, m1.w, m2.w, m3.w);
        let top = max(max(score.x, score.y), max(score.z, score.w)) - max(relief.y, 0.005);
        let b = max(score - vec4<f32>(top), vec4<f32>(0.0)) * min(hw * 20.0, vec4<f32>(1.0));
        let total = b.x + b.y + b.z + b.w;
        if (total > 1.0e-5) {
            hw = mix(hw, b / total, min(relief.x, 1.0));
        }
        color = s0.rgb * hw.x + s1.rgb * hw.y + s2.rgb * hw.z + s3.rgb * hw.w;
        specmask = s0.a * hw.x + s1.a * hw.y + s2.a * hw.z + s3.a * hw.w;
    }
    // MODERN (lighting): the ground is lit per fragment through the shared linear recipe
    // (`light_hook::exterior_light`): the sun through its shadow map and the relief's own
    // self-shadow, the sky with the depth occlusion as its crevice term, and every light in the
    // table with its own shadow. Nothing baked.
    let view_z = (view.view_from_world * in.world_position).z;
    let cam_dist = distance(in.world_position.xyz, view.world_position.xyz);
    // The sun's weight (`+`) and the moon's (`-`) share one signed lane (`shadow_hook`).
    let sun_shadow_strength = scene::sun_shadow_weight();
    let moon_shadow_strength = scene::moon_shadow_weight();
    let n_lit = normalize(in.world_normal);
    // `.x` the sun's visibility, `.y` the night sky's, `.z` the moonlight's.
    let shadow_terms = shadow_hook::realtime_shadow_moonlit(
        in.world_position,
        n_lit,
        view_z,
        cam_dist,
        scene::shadow_reach(),
        sun_shadow_strength,
        moon_shadow_strength,
        scene::settings().misc.w,
    );
    let world_shadow = shadow_terms.x;

    // GFX (normal maps): the shading normal and the GGX alpha. The ground's own `_s` sheen mask
    // marks its glossier layers: those start smoother; the normal maps widen the lobe. The four
    // layers' maps blend with the colour's own splat weights.
    var n_shade = n_lit;
    let rough_base = mix(light_hook::ROUGHNESS_BASE, 0.3, clamp(specmask, 0.0, 1.0));
    var rough_alpha = rough_base * rough_base;
    if (surf.x > 0.0) {
        var nt = nm_unpack(m0);
        nt = mix(nt, nm_unpack(m1), a.r);
        nt = mix(nt, nm_unpack(m2), a.g);
        nt = mix(nt, nm_unpack(m3), a.b);
        // GFX (height blend): the relief follows the layer that shows.
        if (relief.x > 0.0) {
            nt = nm_unpack(m0) * hw.x + nm_unpack(m1) * hw.y + nm_unpack(m2) * hw.z
                + nm_unpack(m3) * hw.w;
        }
        if (surf.w > 0.5) {
            nt.y = -nt.y;
        }
        let k = surf.x * (1.0 - smoothstep(surf.y, surf.z, cam_dist));
        if (k > 0.0) {
            let dp2perp = cross(dp2, n_lit);
            let dp1perp = cross(n_lit, dp1);
            let T = dp2perp * duv1.x + dp1perp * duv2.x;
            let B = dp2perp * duv1.y + dp1perp * duv2.y;
            let inv = inverseSqrt(max(max(dot(T, T), dot(B, B)), 1.0e-20));
            nt = normalize(vec3<f32>(nt.xy * k, max(nt.z, 0.05)));
            n_shade = normalize(T * inv * nt.x + B * inv * nt.y + n_lit * nt.z);
            // The roughness estimate: the same blend of the layers' maps two mips coarser.
            let gc = gb * 4.0;
            let c0 = textureSampleGrad(normal_array, splat_samp, uv_l, li.x, duv1 * gc, duv2 * gc);
            let c1 = textureSampleGrad(normal_array, splat_samp, uv_l, li.y, duv1 * gc, duv2 * gc);
            let c2 = textureSampleGrad(normal_array, splat_samp, uv_l, li.z, duv1 * gc, duv2 * gc);
            let c3 = textureSampleGrad(normal_array, splat_samp, uv_l, li.w, duv1 * gc, duv2 * gc);
            var nc = nm_unpack(c0);
            nc = mix(nc, nm_unpack(c1), a.r);
            nc = mix(nc, nm_unpack(c2), a.g);
            nc = mix(nc, nm_unpack(c3), a.b);
            if (relief.x > 0.0) {
                nc = nm_unpack(c0) * hw.x + nm_unpack(c1) * hw.y + nm_unpack(c2) * hw.z
                    + nm_unpack(c3) * hw.w;
            }
            if (surf.w > 0.5) {
                nc.y = -nc.y;
            }
            nc = normalize(vec3<f32>(nc.xy * k, max(nc.z, 0.05)));
            rough_alpha = light_hook::surface_alpha(rough_base, nt, nc);
        }
    }

    // MONKEY (rainshelter): nothing gets wet under a roof, porch or bridge (the shelter grid).
    let wet_open = scene::rain_open(in.world_position.xyz);
    // MONKEY (wet): rain-darkened ground + puddles (wet_hook.wgsl); a dry frame returns `color`.
    let wet = wet_hook::wet_puddles(wet_hook::wet_surface(color, n_lit, in.world_position.xyz,
        wet_open, scene::settings()), n_lit, in.world_position.xyz, wet_open, scene::settings());
    color = wet.albedo;

    var e: light_hook::Exterior;
    e.albedo_g = color;
    e.filter_g = vec3<f32>(1.0);
    e.n = n_shade;
    e.v = normalize(view.world_position.xyz - in.world_position.xyz);
    e.alpha = rough_alpha;
    e.cavity = par_occ;
    e.sun_vis = world_shadow * par_sun;
    e.sky_vis = 1.0;
    e.night_vis = shadow_terms.y;
    e.moon_vis = shadow_terms.z;
    e.extra_g = vec3<f32>(0.0);
    e.points_l = scene::points(light_hook::exterior_surface(e), in.world_position.xyz);
    let moon = scene::settings().moon;
    let lin = light_hook::exterior_light(
        e, scene::to_sun(), scene::ambient(),
        scene::sun_color(), scene::settings().modern, moon.xyz,
        moonlight_hook::MOON_TINT * max(moon.w, 0.0),
    );
    var tuned = light_hook::linear_to_srgb_ext(lin);
    // MONKEY (wet): the wet sheen, where the sun reaches.
    if (wet.boost > 0.0) {
        tuned = tuned + wet_hook::wet_sheen(wet.boost, n_lit,
            normalize(view.world_position - in.world_position.xyz),
            scene::to_sun(), scene::sun_color(),
            scene::fog().color, world_shadow);
    }


    // STEP 5: the scene fog (fog_hook.wgsl), after tone/curve (so the diagnostic knobs see the
    // unfogged lit pixel) and before the viz bypass + raw output.
    let fog = scene::fog();
    if (fog.on) {
        // MONKEY (p0 fog hook): the shared fog law (fog_hook.wgsl).
        tuned = fog_hook::apply_fog(tuned, fog.color, fog.span,
            in.world_position.xyz, view.world_position, true, scene::settings());
    }

    // Raw gamma out: the framebuffer holds gamma bytes and blends in gamma like the reference's;
    // the frame's one decode is the FFXGlow combine.
    return vec4<f32>(tuned, 1.0);
}
