#define_import_path benilla::shadow_hook

// MONKEY (shadow extension hook): the ONE place the realtime directional-shadow term is computed.
//
// benilla's receivers — `terrain.wgsl`, `wow_model.wgsl`, `static_gx.wgsl` — call `realtime_shadow`
// instead of each hand-rolling the fetch + fades. Adding or changing the realtime shadow now touches
// THIS file only; the three receiver shaders (the ones that blanked the terrain when edited by hand)
// stay untouched. How each receiver applies the factor is lighting composition, not shadow
// sampling, so it belongs to the receiver.
//
// It is a no-op whenever no shadow sun exists: the only Bevy `DirectionalLight` benilla ever spawns
// is the shadow rig's (`benilla_app::shadow_core`), so `lights.n_directional_lights == 0` exactly
// when shadows are off, and the loop below never runs. No shader-def toggle is needed.

#import bevy_pbr::{
    shadows,
    mesh_view_bindings::lights,
}

// The realtime shadow lightens over the last SHADOW_EDGE_BAND yards of the cascade's max distance so
// it fades in rather than popping at the resolve boundary.
const SHADOW_EDGE_BAND: f32 = 14.0;

// ONE map fetch, the piece both bodies' weights share: the fetch is a 9-tap Gaussian PCF, so the
// sun's and the moon's terms weight the SAME sample rather than sampling twice.
fn shadow_fetch(sample_pos: vec4<f32>, normal: vec3<f32>, view_z: f32) -> f32 {
    var shadow = 1.0;
    if (lights.n_directional_lights > 0u) {
        for (var light_id = 0u; light_id < lights.n_directional_lights; light_id = light_id + 1u) {
            if ((lights.directional_lights[light_id].flags & 1u) != 0u) {
                shadow = shadows::fetch_directional_shadow(light_id, sample_pos, normal, view_z);
                break;
            }
        }
    }
    return shadow;
}

// The realtime directional-shadow factor at `sample_pos`: 1.0 = lit, 0.0 = fully shadowed.
//
// - `sample_pos`   world-space point to sample the shadow map at — a per-fragment position, or a
//                  unit's nudged rig anchor (the caller chooses; that is the rig-skin decision).
// - `normal`       receiver normal, for the slope-aware depth bias.
// - `view_z`       view-space z, for cascade selection.
// - `cam_dist`     distance from the camera to the receiver fragment, for the EDGE fade.
// - `shadow_range` the cascade's max distance (the `shadowDistance` slider) — where the edge fade ends.
// - `weight`       the weight of the body the map holds (0 .. 1): the hand-over ramp.
//
// Both fades lighten the result toward 1.0 (no shadow). The caller passes `shadow_range`/`weight`
// from its own light buffer (the receivers declare that buffer three incompatible ways, so the hook
// takes the scalars as arguments rather than reading it).
fn realtime_shadow(
    sample_pos: vec4<f32>,
    normal: vec3<f32>,
    view_z: f32,
    cam_dist: f32,
    shadow_range: f32,
    weight: f32,
) -> f32 {
    let shadow = shadow_fetch(sample_pos, normal, view_z);
    let edge_fade = smoothstep(shadow_range - SHADOW_EDGE_BAND, shadow_range, cam_dist);
    return 1.0 - (1.0 - shadow) * weight * (1.0 - edge_fade);
}

// The realtime visibility of each body over ONE fetch: `.x` the sun's, `.y` the moon's, each
// 1.0 = lit, 0.0 = fully shadowed. The map holds one body at a time (`scene::shadow_body`), so at
// most one of the two weights is non-zero and the other body's visibility is 1 here (the map does
// not hold it). The arguments are `realtime_shadow`'s, with the moon's weight beside the sun's.
// With both weights zero (by day before the rig settles, across the hand-over) the map is not read.
fn realtime_shadow_bodies(
    sample_pos: vec4<f32>,
    normal: vec3<f32>,
    view_z: f32,
    cam_dist: f32,
    shadow_range: f32,
    sun: f32,
    moon: f32,
) -> vec2<f32> {
    if (sun <= 0.0 && moon <= 0.0) {
        return vec2<f32>(1.0);
    }
    let shadow = shadow_fetch(sample_pos, normal, view_z);
    let edge_fade = smoothstep(shadow_range - SHADOW_EDGE_BAND, shadow_range, cam_dist);
    return vec2<f32>(
        1.0 - (1.0 - shadow) * sun * (1.0 - edge_fade),
        1.0 - (1.0 - shadow) * moon * (1.0 - edge_fade),
    );
}
