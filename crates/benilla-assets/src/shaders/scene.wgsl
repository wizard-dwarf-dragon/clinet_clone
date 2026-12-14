#define_import_path benilla::scene

// The scene's shared inputs, asked by name. Every surface and pass reaches the frame's light, the
// point-light table, the light shadows, the fog and the rain shelter through these functions and
// nothing else: no shader indexes a row or names a binding (`scene_layout.wgsl` holds both). When
// a renderer changes how an input is answered (sun cascades in L3, ray-traced visibility later),
// only this file changes. Design and diagrams: `crates/view/visual/benilla-render/DESIGN.md`.
//
// Units are today's: colours are Light.dbc's gamma values (step M4 makes the sun and moon
// physical, in linear units); positions and reaches are Bevy world space, yards.

#import benilla::scene_layout::{blob, shadow_atlas, shadow_sampler, shadow_table}
#import benilla::monkey_frame::MonkeyFrame
#import benilla::light_shadow
#import benilla::light_hook
#import benilla::wet_hook

// ---- The frame's settings -------------------------------------------------------------------

// The frame's live settings block (wind, wet, fog shaping, normal maps, relief, moon, the lighting
// gains): `monkey_frame.wgsl` names its rows.
fn settings() -> MonkeyFrame {
    return blob.frame.settings;
}

// ---- Sky and sun ----------------------------------------------------------------------------

// The sky's ambient colour (gamma).
fn ambient() -> vec3<f32> {
    return blob.frame.ambient.rgb;
}

// The sun's diffuse colour (gamma; already dimmed at night).
fn sun_color() -> vec3<f32> {
    return blob.frame.sun.rgb;
}

// The celestial specular colour (gamma): the tint of the sun and moon glints on water.
fn sun_specular() -> vec3<f32> {
    return blob.frame.sun_spec.rgb;
}

// The direction the sunlight TRAVELS, as packed (not normalised).
fn sun_travel() -> vec3<f32> {
    return blob.frame.sun_dir.xyz;
}

// The unit direction toward the sun.
fn to_sun() -> vec3<f32> {
    return -normalize(blob.frame.sun_dir.xyz);
}

// Whether the frame has a directional light at all (off in views without a sun).
fn sun_on() -> bool {
    return blob.frame.sun_dir.w > 0.5;
}

// The night fraction: 1 overnight, 0 by day (what drives the authored night glow).
fn night() -> f32 {
    return blob.frame.night.x;
}

// The glow tier's marker, `1 + tier` (1 = Off), as `emissive_hook` takes it. LEFTOVERS row 15:
// it becomes a named field in M4.
fn glow_marker() -> f32 {
    return blob.frame.sun.w;
}

// ---- The sun shadow -------------------------------------------------------------------------

// The directional shadow's weights. ONE signed lane carries both (`global_light::pack_shadow_lane`,
// keep the two ends in sync): `+w` is the sun's, `−w` the moon's, never both at once (the rig
// holds one body's map at a time).
fn sun_shadow_weight() -> f32 {
    return max(blob.frame.fog_params.z, 0.0);
}

fn moon_shadow_weight() -> f32 {
    return max(-blob.frame.fog_params.z, 0.0);
}

// How far (yd) the sun shadow reaches; it fades out over its last band.
fn shadow_reach() -> f32 {
    return blob.frame.room_fog_params.z;
}

// The farclip wall (yd): nothing past it is drawn. 0 = no wall.
fn far_clip() -> f32 {
    return blob.frame.fog_params.w;
}

// (Every accessor reads `blob.frame.<field>` in place: a `let` of the frame would copy the whole
// block, shelter grid and all, out of the buffer.)

// ---- Fog ------------------------------------------------------------------------------------

struct Fog {
    color: vec3<f32>, // gamma
    span: vec2<f32>,  // start, end (yd)
    on: bool,
}

// The scene's distance fog.
fn fog() -> Fog {
    return Fog(blob.frame.fog.rgb, blob.frame.fog_params.xy, blob.frame.fog.w > 0.5);
}

// The fog of the room the camera stands in (LEFTOVERS row 21: a camera-position switch that goes
// in step W1); the scene fog outdoors.
fn room_fog() -> Fog {
    return Fog(blob.frame.room_fog.rgb, blob.frame.room_fog_params.xy, blob.frame.room_fog.w > 0.5);
}

// The fog a surface takes: the room's for surfaces flagged as inside it, else the scene's.
fn fog_for(in_room: bool) -> Fog {
    if (in_room) {
        return room_fog();
    }
    return fog();
}

// ---- Water ----------------------------------------------------------------------------------

// The water's colour swatches (gamma, w = alpha): 0 river shallow, 1 river deep, 2 ocean shallow,
// 3 ocean deep. Not frame light; they move with water's inputs in step W3.
fn water_swatch(i: u32) -> vec4<f32> {
    return blob.frame.water[i];
}

// ---- Point lights ---------------------------------------------------------------------------

// How many point lights the table holds this frame, nearest the camera first.
fn point_count() -> u32 {
    return u32(blob.frame.point_count.x);
}

// Light `i`'s position (Bevy world space).
fn point_position(i: u32) -> vec3<f32> {
    return blob.frame.points[2u * i].xyz;
}

// Light `i`'s reach (yd): where its light ends.
fn point_reach(i: u32) -> f32 {
    return blob.frame.points[2u * i].w;
}

// Light `i`'s colour, every live gain, flicker and fade applied (gamma-coded; see
// `light_hook::point_color_linear`).
fn point_color(i: u32) -> vec3<f32> {
    return blob.frame.points[2u * i + 1u].rgb;
}

// THE visibility question: how much of light `i` reaches `P` (normal `N`). Its shadow cube answers
// today (the packer writes the cube's slot + 1 into the colour row's `.w`; 0 = the light casts no
// shadow, visibility 1); a shadow ray later. Shadows are full: no floor and no distance fade.
fn point_visibility(i: u32, P: vec3<f32>, N: vec3<f32>) -> f32 {
    let slot_plus = u32(blob.frame.points[2u * i + 1u].w + 0.5);
    if (slot_plus == 0u || slot_plus > shadow_table.count.x) {
        return 1.0;
    }
    return light_shadow::light_shadow(shadow_table.cubes[slot_plus - 1u], shadow_table.count, P, N,
        shadow_atlas, shadow_sampler);
}

// Every point light on one surface, per fragment (one light list, nothing picked): each a real
// light (`light_hook::point_light`: inverse square, Lambert + GGX, cut smoothly at its reach), times
// the `modernPoint` gain and its visibility. Linear radiance.
fn points(s: light_hook::Surface, P: vec3<f32>) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    let gain = blob.frame.settings.modern.w;
    if (gain <= 0.0) {
        return sum;
    }
    let count = u32(blob.frame.point_count.x);
    for (var i = 0u; i < count; i = i + 1u) {
        let pos_range = blob.frame.points[2u * i];
        let to_light = pos_range.xyz - P;
        let d2 = dot(to_light, to_light);
        if (d2 >= pos_range.w * pos_range.w) {
            continue;
        }
        let c = light_hook::point_color_linear(blob.frame.points[2u * i + 1u].rgb) * gain;
        var vis = 1.0;
        if (light_hook::point_lands(s.n, to_light, d2, pos_range.w, c) > light_hook::POINT_SKIP_EPS) {
            vis = point_visibility(i, P, s.n);
        }
        sum += light_hook::point_light(s, to_light, c, pos_range.w, vis);
    }
    return sum;
}

// ---- Rain shelter ---------------------------------------------------------------------------

// How open to the rain `P` is: 1 under the open sky, 0 under a roof, porch or bridge (the shelter
// grid). 1 whenever nothing is wet.
fn rain_open(P: vec3<f32>) -> f32 {
    var open = 1.0;
    if (blob.frame.settings.wet_a.y > 0.0) {
        let st = wet_hook::shelter_taps(P, blob.frame.shelter_hdr, blob.frame.shelter_cfg);
        if (st.live > 0.0) {
            open = 1.0 - wet_hook::shelter_amount(st, blob.frame.shelter[st.idx.x],
                blob.frame.shelter[st.idx.y], blob.frame.shelter[st.idx.z],
                blob.frame.shelter[st.idx.w], P.y, blob.frame.shelter_cfg);
        }
    }
    return open;
}
