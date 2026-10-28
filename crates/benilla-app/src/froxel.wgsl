// GFX (froxel volumetrics): the air in front of the camera solved once, in a view-space 3-D grid,
// so the distance haze can be told where it stands in shadow (see froxel.rs).
//
//   FROXEL_SOLVE      compute, one thread per screen COLUMN of froxels. It walks the column's
//                     slices front to back, asks the shadow cascade whether each one is in
//                     sunlight and sums what the lamps light it with, blends both into the
//                     reprojected history of the same froxel, and integrates them: the lamps into
//                     accumulated in-scatter, the sunlight into the share of the air in front of
//                     this column that the sun actually reaches.
//   FROXEL_COMPOSITE  fragment, full resolution. One trilinear read of the lamps' accumulated
//                     light at the pixel's own distance, added over the scene.
//
// The lit share is the volume's real product, and `volumetric_fog`'s haze reads it directly — the
// solve runs BEFORE that pass for exactly that reason. The lamps are the half that happens to be
// free once a volume exists. The sun's SHAFTS are not here: measured against the per-pixel march
// in `volumetric_light`, a volume loses, because one froxel column hands the same value to about
// a hundred pixels and a canopy's shadow is finer than any grid worth paying for.
//
// Why a column and not a three-dimensional dispatch, which is the usual shape: a froxel past the
// last shadow cascade has no evidence either way, and the honest answer is the mean of what the
// REST OF ITS COLUMN could see. A thread that owns the whole column can carry that; one froxel
// per invocation cannot. It also lets one pass both inject and integrate, so the history blend
// lands BEFORE the integral rather than a frame behind it.
//
// Identifiers carry no trailing digit (naga_oil).

struct Froxel {
    range: vec4<f32>,   // near (yd), far (yd), extinction per yard, unused
    lamps: vec4<f32>,   // count, night/weather strength, gain, history blend (this frame's weight)
    flags: vec4<f32>,   // 1 when a body casts, debug view, unused, unused
    grid: vec4<f32>,    // froxel counts, 1 when the history holds a usable frame
    jitter: vec4<f32>,  // the sample offset inside the froxel, unused
    prev_eye: vec4<f32>,
    prev_clip_from_world: mat4x4<f32>,
    lamp_positions: array<vec4<f32>, 32>,
    lamp_colors: array<vec4<f32>, 32>,
}

// Slice boundary (0..1) to distance along the view ray (yd), and back. Quadratic, the same law the
// shaft march spaces its samples by: dense near the eye, where the lamp cores are. The pair must
// stay exact inverses — the solve stores a froxel at the slice its boundaries say, and two other
// passes find it again from a pixel's distance alone.
fn slice_distance(near: f32, far: f32, w: f32) -> f32 {
    return near + (far - near) * w * w;
}
fn slice_of(near: f32, far: f32, t: f32) -> f32 {
    return sqrt(clamp((t - near) / max(far - near, 1e-4), 0.0, 1.0));
}

// The world-space ray through a screen uv.
fn ray_through(world_from_clip: mat4x4<f32>, eye: vec3<f32>, uv: vec2<f32>) -> vec3<f32> {
    let ndc = uv * vec2(2.0, -2.0) + vec2(-1.0, 1.0);
    // Any depth on the ray gives the same direction; a mid-range reverse-Z value is the one
    // furthest from both the near plane's precision and the infinite far plane.
    let q = world_from_clip * vec4<f32>(ndc, 0.5, 1.0);
    return normalize(q.xyz / q.w - eye);
}

// Distance (yd) along the view ray to the scene at `ndc_xy` with reverse-Z depth `z`; the sky
// (depth 0 on infinite reverse-Z) is `cap` away. The twin of `volumetric_light.wgsl`'s, so the
// lanes key off the same quantity.
fn ray_distance(world_from_clip: mat4x4<f32>, eye: vec3<f32>, ndc_xy: vec2<f32>, z: f32, cap: f32) -> f32 {
    if (z <= 0.0) {
        return cap;
    }
    let q = world_from_clip * vec4<f32>(ndc_xy, z, 1.0);
    return min(length(q.xyz / q.w - eye), cap);
}

// Henyey-Greenstein with a quarter isotropic, so a lamp seen side-on still glows a little, as real
// haze does. `volumetric_fog`'s own lamp lobe, moved to where the air actually is.
fn phase_hg(g: f32, cosine: f32) -> f32 {
    let denom = 1.0 + g * g - 2.0 * g * cosine;
    let hg = 0.07957747 * (1.0 - g * g) / (denom * sqrt(denom));
    return mix(hg, 0.07957747, 0.25);
}

#ifdef FROXEL_SOLVE

#import bevy_render::view::View
#import bevy_pbr::mesh_view_types::Lights

@group(0) @binding(0) var<uniform> fx: Froxel;
@group(0) @binding(1) var<uniform> view: View;
@group(0) @binding(2) var<uniform> lights: Lights;
@group(0) @binding(3) var shadows: texture_depth_2d_array;
@group(0) @binding(4) var shadow_sampler: sampler_comparison;
@group(0) @binding(5) var history_in: texture_3d<f32>;
@group(0) @binding(6) var history_sampler: sampler;
@group(0) @binding(7) var history_out: texture_storage_3d<rgba16float, write>;
@group(0) @binding(8) var solved: texture_storage_3d<rgba16float, write>;

// How many lamps one column carries. The CPU hands the table sorted by distance from the eye, so
// these are a column's nearest few; past them a lamp is both further away and behind the ones
// already summed. It is also register pressure, held by every thread for the whole march.
const COLUMN_LAMPS: u32 = 8u;
// The lamp's softened core, `volumetric_fog`'s `core_radius`: the same number, so a halo has the
// same shape whichever lane draws it.
const LAMP_CORE: f32 = 1.25;
// A safety net on one froxel's radiance, not a look control: a jittered sample landing inside a
// lamp's core would otherwise carry the whole halo by itself, and the history would hold that
// spike for a dozen frames. A lamp a yard away reaches about 50 of this.
const MAX_RADIANCE: f32 = 64.0;
// The R2 low-discrepancy sequence (Roberts 2018), the two-dimensional golden ratio: the cheapest
// way to walk a froxel's screen footprint down its own column without two consecutive slices
// landing near each other.
const R2: vec2<f32> = vec2<f32>(0.7548777, 0.56984029);

// 1 lit, 0 shadowed, -1 outside every cascade (unknown). `volumetric_light.wgsl`'s, verbatim: the
// cascade walk, the normal-less depth bias along the light, and the uv/ndc bounds test.
fn visibility(light_index: u32, p: vec3<f32>) -> f32 {
    let light = &lights.directional_lights[light_index];
    let view_distance = -(view.view_from_world * vec4(p, 1.0)).z;
    for (var cascade = 0u; cascade < (*light).num_cascades; cascade += 1u) {
        let shadow_cascade = &(*light).cascades[cascade];
        if (view_distance > (*shadow_cascade).far_bound) { continue; }
        let q = (*shadow_cascade).clip_from_world
            * vec4(p + (*light).direction_to_light * (*light).shadow_depth_bias, 1.0);
        let ndc = q.xyz / q.w;
        let uv = ndc.xy * vec2(0.5, -0.5) + 0.5;
        if (any(uv < vec2(0.0)) || any(uv > vec2(1.0)) || ndc.z < 0.0 || ndc.z > 1.0) { continue; }
        return textureSampleCompareLevel(shadows, shadow_sampler, uv,
            i32((*light).depth_texture_base_index + cascade), ndc.z);
    }
    return -1.0;
}

@compute @workgroup_size(8, 8, 1)
fn cs_solve(@builtin(global_invocation_id) id: vec3<u32>) {
    let grid = fx.grid.xyz;
    if (id.x >= u32(grid.x) || id.y >= u32(grid.y)) { return; }
    let slices = u32(grid.z);
    let near = fx.range.x;
    let far = fx.range.y;
    let sigma = fx.range.z;
    let eye = view.world_position;

    // What this column MEANS: its own centre. Every sample below is taken somewhere else inside
    // the froxel, which is the point — see `spread`.
    let column_uv = (vec2<f32>(id.xy) + 0.5) / grid.xy;
    let ray = ray_through(view.world_from_clip, eye, column_uv);

    // Column cull. Whether a lamp can reach this column at all is a per-column question, and the
    // test is the analytic halo's own: the ray's perpendicular distance against the lamp's reach.
    var near_lamps: array<u32, COLUMN_LAMPS>;
    var near_count = 0u;
    let lamp_count = u32(fx.lamps.x);
    for (var i = 0u; i < 32u; i += 1u) {
        if (i >= lamp_count || near_count >= COLUMN_LAMPS) { break; }
        let position_range = fx.lamp_positions[i];
        let to_lamp = position_range.xyz - eye;
        let along = dot(to_lamp, ray);
        let perpendicular = to_lamp - ray * along;
        if (dot(perpendicular, perpendicular) < position_range.w * position_range.w
            && along > -position_range.w) {
            near_lamps[near_count] = i;
            near_count += 1u;
        }
    }

    let body = fx.flags.x > 0.5;
    let blend = fx.lamps.w;
    let history_usable = fx.grid.w > 0.5;
    var known = 0.0;
    var known_count = 0.0;
    var accumulated = vec3<f32>(0.0);
    var transmittance = 1.0;
    // The share of the air in front of this column that the sun reaches, weighted by how much
    // each slice contributes to what the eye sees through it. This is the quantity no screen pass
    // can produce: the shaft march only ever ADDS the lit air, and nothing tells the distance haze
    // that the air it is tinting stands in a hill's shadow.
    var lit = 0.0;
    var lit_weight = 0.0;

    for (var k = 0u; k < 256u; k += 1u) {
        if (k >= slices) { break; }
        let w_near = f32(k) / grid.z;
        let w_mid = (f32(k) + 0.5) / grid.z;
        let w_far = f32(k + 1u) / grid.z;
        let t_near = slice_distance(near, far, w_near);
        let t_mid = slice_distance(near, far, w_mid);
        let t_far = slice_distance(near, far, w_far);

        // Where this slice measures the air: a DIFFERENT point of the froxel's screen footprint
        // for every slice, not one ray for the whole column. A column that samples a single ray
        // hands the same value to every pixel inside it, and that is what makes a volume band in
        // hard steps no amount of resolution removes — measured at 160x90, 320x180 and 534x300
        // alike. Spread down the column, the slices average the froxel's own footprint, which is
        // what the texel is supposed to mean.
        let spread = fract(fx.jitter.xy + 0.5 + R2 * f32(k)) - 0.5;
        let measured_uv = clamp(column_uv + spread / grid.xy, vec2<f32>(0.0), vec2<f32>(1.0));
        let measured_ray = ray_through(view.world_from_clip, eye, measured_uv);
        let measured = eye + measured_ray
            * slice_distance(near, far, clamp(w_mid + fx.jitter.z / grid.z, w_near, w_far));

        // Air nobody is shading is air in full sun: with no body casting there is nothing for the
        // haze to be in the shadow OF, and 1 leaves it exactly as it is drawn today.
        var seen = 1.0;
        if (body) {
            seen = -1.0;
            for (var light_index = 0u; light_index < lights.n_directional_lights; light_index += 1u) {
                // The shadow rig's light is the one with a live map (SHADOWS_ENABLED).
                if ((lights.directional_lights[light_index].flags & 1u) == 0u) { continue; }
                seen = visibility(light_index, measured);
                break;
            }
            if (seen >= 0.0) {
                known += seen;
                known_count += 1.0;
            } else {
                // Past the cascades: the mean of what this column could see. The volume reaches
                // as far as the HAZE does, which is further than any cascade, so this carries the
                // last third of most rays and a hard 0 or 1 there would draw a ring.
                seen = select(1.0, known / known_count, known_count > 0.0);
            }
        }

        var radiance = vec3<f32>(0.0);
        for (var j = 0u; j < COLUMN_LAMPS; j += 1u) {
            if (j >= near_count) { break; }
            let index = near_lamps[j];
            let position_range = fx.lamp_positions[index];
            let to_sample = measured - position_range.xyz;
            let reach = sqrt(dot(to_sample, to_sample));
            if (reach >= position_range.w) { continue; }
            // A smooth gate at the lamp's reach, so a fixture entering the column's cull does not
            // pop, and the same mild forward lobe the analytic halo evaluates once per ray — here
            // at the froxel's own position, which is the whole reason a lamp belongs in a volume.
            let edge = 1.0 - smoothstep(position_range.w * 0.72, position_range.w, reach);
            let lobe = phase_hg(0.2, dot(to_sample / max(reach, 1e-4), -measured_ray));
            radiance += max(fx.lamp_colors[index].rgb, vec3<f32>(0.0))
                * (edge * lobe * fx.lamps.y * fx.lamps.z
                   / (LAMP_CORE * LAMP_CORE + reach * reach));
        }
        radiance = min(radiance, vec3<f32>(MAX_RADIANCE));

        var current = vec4<f32>(radiance, seen);
        if (history_usable) {
            // This froxel's own centre, one frame ago. Outside the previous frustum, nearer than
            // the near plane or past the far one, there is nothing to reproject from and the
            // measurement stands alone.
            let centre = eye + ray * t_mid;
            let clip = fx.prev_clip_from_world * vec4<f32>(centre, 1.0);
            if (clip.w > 0.0) {
                let uv = (clip.xy / clip.w) * vec2(0.5, -0.5) + vec2(0.5, 0.5);
                let was = length(centre - fx.prev_eye.xyz);
                if (all(uv > vec2<f32>(0.0)) && all(uv < vec2<f32>(1.0))
                    && was > near && was < far) {
                    let old = textureSampleLevel(history_in, history_sampler,
                        vec3<f32>(uv, slice_of(near, far, was)), 0.0);
                    current = mix(old, current, blend);
                }
            }
        }
        textureStore(history_out, vec3<i32>(i32(id.x), i32(id.y), i32(k)), current);

        // The integral, in two halves. The sampler reads the texel at the slice's own CENTRE, so
        // that is where the accumulation has to be stored: one store at the far edge starts every
        // halo half a slice late, and at the near end the froxels are thinnest and the eye most
        // sensitive. The source term is `sigma·radiance`, so the analytic slice integral
        // `S·(1-T)/sigma` is just `radiance·(1-T)` and needs no guarded divide.
        var through = exp(-sigma * (t_mid - t_near));
        var share = transmittance * (1.0 - through);
        accumulated += share * current.rgb;
        lit += share * current.a;
        lit_weight += share;
        transmittance *= through;
        textureStore(solved, vec3<i32>(i32(id.x), i32(id.y), i32(k)),
            vec4<f32>(accumulated, lit / max(lit_weight, 1e-6)));
        through = exp(-sigma * (t_far - t_mid));
        share = transmittance * (1.0 - through);
        accumulated += share * current.rgb;
        lit += share * current.a;
        lit_weight += share;
        transmittance *= through;
    }
}

#endif

#ifdef FROXEL_COMPOSITE

#import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput
#import bevy_render::view::View

@group(0) @binding(0) var<uniform> fx: Froxel;
@group(0) @binding(1) var scene: texture_2d<f32>;
#ifdef MULTISAMPLED
@group(0) @binding(2) var depth: texture_depth_multisampled_2d;
#else
@group(0) @binding(2) var depth: texture_depth_2d;
#endif
@group(0) @binding(3) var volume: texture_3d<f32>;
@group(0) @binding(4) var volume_sampler: sampler;
@group(0) @binding(5) var<uniform> view: View;

@fragment
fn fs_composite(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let p = vec2<i32>(in.position.xy);
    let source = textureLoad(scene, p, 0);
    let dims = vec2<i32>(textureDimensions(depth));
    let z = textureLoad(depth, min(p, dims - vec2<i32>(1)), 0);
    let uv = (vec2<f32>(p) + 0.5) / vec2<f32>(dims);
    let ndc = uv * vec2(2.0, -2.0) + vec2(-1.0, 1.0);
    // The pixel's own distance decides which slice it reads, so a wall cuts the lamplight in front
    // of it exactly where it stands — no bilateral upsample, no depth tolerance, nothing to tune.
    let t = ray_distance(view.world_from_clip, view.world_position, ndc, z, fx.range.y);
    let read = textureSampleLevel(volume, volume_sampler,
        vec3<f32>(uv, slice_of(fx.range.x, fx.range.y, t)), 0.0);

    // Debug 2 is the lit share itself, which is the volume's real product; `volumetric_fog` reads
    // the same channel. Every debug view still passes through the glow, grade and dither chain
    // below this one, so read it for WHERE a term is and not for its magnitude.
    if (fx.flags.y > 1.5) {
        return vec4<f32>(vec3<f32>(read.a), source.a);
    }
    let light = max(read.rgb, vec3<f32>(0.0));
    if (fx.flags.y > 0.5) {
        return vec4<f32>(vec3<f32>(1.0) - exp(-light), source.a);
    }
    // The fog pass's soft screen curve: bright pixels saturate gently instead of clipping. The
    // volume's transmittance is deliberately not applied to the scene — the distance haze above
    // already does that job, in the reference's own artistic form, and doing it twice fogs every
    // frame twice. What the volume tells that haze instead is the lit share in `read.a`.
    let lifted = source.rgb + max(vec3<f32>(0.0), vec3<f32>(1.0) - source.rgb)
        * (vec3<f32>(1.0) - exp(-light));
    return vec4<f32>(lifted, source.a);
}

#endif
