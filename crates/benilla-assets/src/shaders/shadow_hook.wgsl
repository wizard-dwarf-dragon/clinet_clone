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

// MONKEY (moon shadows): ONE map fetch, the piece both weights share. Split out of
// `realtime_shadow` so `realtime_shadow_terms` can weight the SAME sample twice instead of
// sampling twice — the fetch is a 9-tap Gaussian PCF and the whole feature's cost budget is "no new
// passes, no new textures, and nothing a second time".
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
// - `night`        the sun-height strength (0 at night .. 1 by day) — the NIGHT fade.
//
// Both fades lighten the result toward 1.0 (no shadow). The caller passes `shadow_range`/`night`
// from its own light buffer (the receivers declare that buffer three incompatible ways, so the hook
// takes the scalars as arguments rather than reading it).
fn realtime_shadow(
    sample_pos: vec4<f32>,
    normal: vec3<f32>,
    view_z: f32,
    cam_dist: f32,
    shadow_range: f32,
    night: f32,
) -> f32 {
    let shadow = shadow_fetch(sample_pos, normal, view_z);
    let edge_fade = smoothstep(shadow_range - SHADOW_EDGE_BAND, shadow_range, cam_dist);
    return 1.0 - (1.0 - shadow) * night * (1.0 - edge_fade);
}

// MONKEY (moon shadows): BOTH directional weights over ONE fetch — `.x` the SUN arm (exactly what
// `realtime_shadow` above returns, character for character), `.y` the MOON arm.
//
// The three receivers call this instead of `realtime_shadow` because they apply the two arms to
// DIFFERENT terms, and must do so from the same sample:
//   · the SUN arm keeps its existing home in each receiver (terrain's `character_shadow_term`, the
//     model's and static_gx's `ambient + (lit − ambient) × shadow_term`), untouched;
//   · the MOON arm scales the exterior NIGHT law — see each receiver's own note for which term and
//     why point lights, torches and spell lights are outside it.
//
// Both arms are written as the ONE original expression rather than factored through a shared
// `occ = (1 − shadow)·(1 − edge_fade)`: float multiply is not associative, and `.x` must be the
// same BITS as before this function existed. At `moon == 0.0` — every daylight frame, every frame
// with `moonShadowStrength 0`, and the ≈20:30-22:17 window with the sun down and the moon not yet
// up — `.y` is exactly `1.0` whatever the map holds, and every receiver's moon branch is guarded on
// exactly that, so it is not entered and the render is the pre-feature one.
fn realtime_shadow_terms(
    sample_pos: vec4<f32>,
    normal: vec3<f32>,
    view_z: f32,
    cam_dist: f32,
    shadow_range: f32,
    night: f32,
    moon: f32,
) -> vec2<f32> {
    // MONKEY (moon shadows): neither body casts during hand-over or feature-off night. Skip
    // the map entirely, including PCF; the old night cost must not grow with an inert moon.
    if (night <= 0.0 && moon <= 0.0) {
        return vec2<f32>(1.0);
    }
    let shadow = shadow_fetch(sample_pos, normal, view_z);
    let edge_fade = smoothstep(shadow_range - SHADOW_EDGE_BAND, shadow_range, cam_dist);
    return vec2<f32>(
        1.0 - (1.0 - shadow) * night * (1.0 - edge_fade),
        1.0 - (1.0 - shadow) * moon * (1.0 - edge_fade),
    );
}

// GFX (moonlight): `realtime_shadow_terms` plus `.z` = the MOONLIGHT visibility — how much of the
// additive moon term (`benilla::moonlight_hook`) reaches this fragment. Unlike `.y` (which darkens
// the stock night SKY by `moonShadowStrength`), `.z` shadows the moon's OWN light fully, faded by
// the rig's hand-over ramp `moon_conf` (MonkeyFrame `misc.w`) and the cascade edge. `.z` is 1.0
// whenever the map does not hold the moon (`moon <= 0` or `moon_conf <= 0`): an unshadowed moon
// term rather than the sun's map applied to the moon. `.x`/`.y` are exactly `realtime_shadow_terms`.
fn realtime_shadow_moonlit(
    sample_pos: vec4<f32>,
    normal: vec3<f32>,
    view_z: f32,
    cam_dist: f32,
    shadow_range: f32,
    night: f32,
    moon: f32,
    moon_conf: f32,
) -> vec3<f32> {
    if (night <= 0.0 && moon <= 0.0) {
        return vec3<f32>(1.0);
    }
    let shadow = shadow_fetch(sample_pos, normal, view_z);
    let edge_fade = smoothstep(shadow_range - SHADOW_EDGE_BAND, shadow_range, cam_dist);
    var lit = 1.0;
    if (moon > 0.0 && moon_conf > 0.0) {
        lit = 1.0 - (1.0 - shadow) * clamp(moon_conf, 0.0, 1.0) * (1.0 - edge_fade);
    }
    return vec3<f32>(
        1.0 - (1.0 - shadow) * night * (1.0 - edge_fade),
        1.0 - (1.0 - shadow) * moon * (1.0 - edge_fade),
        lit,
    );
}
