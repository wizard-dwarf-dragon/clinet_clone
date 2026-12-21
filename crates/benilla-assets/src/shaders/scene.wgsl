#define_import_path benilla::scene

// The scene's shared inputs, asked by name. Every surface and pass reaches the frame's light, the
// point-light table, the light shadows, the fog and the rain shelter through these functions and
// nothing else: no shader indexes a row or names a binding (`scene_layout.wgsl` holds both). When
// a renderer changes how an input is answered (sun cascades in L3, ray-traced visibility later),
// only this file changes. Design and diagrams: `crates/view/visual/render-records/DESIGN.md`.
//
// Units: the sky, the sun and the moon are linear light (step M4b: the Model's `Sky`); the fog,
// the water swatches and the point table are still Light.dbc's gamma values until their own steps.
// Positions and reaches are Bevy world space, yards.

#import benilla::scene_layout::{blob, shadow_atlas, shadow_sampler, shadow_table}
#import benilla::monkey_frame::MonkeyFrame
#import benilla::light_shadow
#import benilla::light_hook
#import benilla::wet_hook
#import benilla::wind_hook
#ifdef SUN_VISIBILITY
#import benilla::scene_layout::{near_map, near_slices}
#import benilla::shadow_hook
#ifdef OLD_MAP_IN_SCENE_GROUP
#import benilla::scene_layout::{old_lights, old_map}
#else
#import bevy_pbr::{shadows, mesh_view_bindings::lights}
#endif
#endif

// ---- The frame's settings -------------------------------------------------------------------

// The frame's live settings block (wet, fog shaping, normal maps, relief, the lighting
// gains): `monkey_frame.wgsl` names its rows.
fn settings() -> MonkeyFrame {
    return blob.frame.settings;
}

#ifdef SUN_VISIBILITY
// The frame's wind, from the adapter's one copy. In an off-world view (a portrait) nothing sways.
fn wind() -> wind_hook::Wind {
    var w = near_slices.wind;
    let outside = select(0.0, 1.0, blob.frame.world.x >= 0.5);
    w.grass_sway *= outside;
    w.leaf_sway *= outside;
    return w;
}
#endif

// ---- Sky, sun and moon ----------------------------------------------------------------------

// The sky's light (linear): what an open, sideways face receives from the whole sky.
fn sky() -> vec3<f32> {
    return blob.frame.sky.rgb;
}

// The sun as a light: the direction toward it and the light it sends (linear, after the air;
// 0 below the horizon).
fn sun() -> light_hook::Directional {
    return light_hook::Directional(to_sun(), blob.frame.sun.rgb);
}

// The moon as a light, the same kind as the sun. An off-world view without a moon packs it zero,
// which lights nothing.
fn moon() -> light_hook::Directional {
    return light_hook::Directional(-blob.frame.moon_dir.xyz, blob.frame.moon.rgb);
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

// Whether the sun is above the horizon. The sun and the moon ride half a turn apart, so while it
// is not, the moon is the body in the sky.
fn sun_up() -> bool {
    return to_sun().y > 0.0;
}

// Which body the shadow holds: the one above the horizon (the sun while it is up, else the moon;
// `global_light::shadow_body` on the CPU). The one shadow map is aimed at it.
fn shadow_body() -> light_hook::Directional {
    if (sun_up()) {
        return sun();
    }
    return moon();
}

// The direction the shadow body's light travels.
fn shadow_travel() -> vec3<f32> {
    return -shadow_body().to;
}

// The night fraction: 1 overnight, 0 by day (what drives the authored night glow).
fn night() -> f32 {
    return blob.frame.night.night;
}

// The `bloom` glow tier, 0 (Off), 1 or 2, as `emissive_hook` takes it.
fn glow_tier() -> f32 {
    return blob.frame.night.glow_tier;
}

// ---- Light this surface ---------------------------------------------------------------------

// The light a surface sends to the eye (linear): the receiver's surface, its visibilities and its
// local lights, handed with the scene's sun, moon and sky to the one law (`light_hook`).
fn light_surface(e: light_hook::Exterior) -> vec3<f32> {
    return light_hook::exterior_light(e, sun(), moon(), sky(), blob.frame.settings.modern);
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

// How far (yd) the old map reaches; its shadow fades out over the last band.
fn shadow_reach() -> f32 {
    return blob.frame.room_fog_params.z;
}

#ifdef SUN_VISIBILITY

// How much of the sun (`.x`) and of the moon (`.y`) reaches `p`: 1 all of it, 0 none. The one
// question every surface, the water, the fog and the light shafts ask. `n` is the surface's true
// normal (`face_normal`), not one smoothed or mapped for looks; zero for a point in the air.
//
// Two maps answer until step L3.3: the near map (ground, buildings, solid scenery) and the old one
// (characters, leafy cards, models drawn one by one). A point is lit by what passes both.
fn sun_visibility(p: vec3<f32>, n: vec3<f32>) -> vec2<f32> {
    return near_visibility(p, n) * old_visibility(p, p, n);
}

// The true normal of the triangle at a pixel, from how its position changes to the pixels beside it,
// on the side of the model's smoothed normal `n`. A triangle without area keeps `n`.
fn face_normal(dpx: vec3<f32>, dpy: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    let c = cross(dpx, dpy);
    let size = dot(c, c);
    if (size <= 1e-20) {
        return n;
    }
    let face = c / sqrt(size);
    return select(face, -face, dot(face, n) < 0.0);
}

// For a point in the air: how much of the body that is up reaches it.
fn air_visibility(p: vec3<f32>) -> f32 {
    // The body not in the map answers 0 (it gives no direct light), so the one that is up is the
    // larger.
    let both = sun_visibility(p, vec3<f32>(0.0));
    return max(both.x, both.y);
}

// The same for a skinned unit, which asks the old map once, at its place between the feet, nudged
// toward the body: that map holds a copy of the unit itself, which would shadow it in speckles.
// Goes with the old map (L3.3).
fn unit_sun_visibility(p: vec3<f32>, n: vec3<f32>, place: vec3<f32>) -> vec2<f32> {
    let at = place - 2.5 * shadow_travel();
    return near_visibility(p, n) * old_visibility(at, p, vec3<f32>(0.0, 1.0, 0.0));
}

// The layer that shows slice `i`: its kept picture, or, with movers in it, the copy they are drawn on.
fn near_layer(i: u32) -> i32 {
    return i32(i + shadow_hook::NEAR_SLICES * ((near_slices.movers >> i) & 1u));
}

// How much of the body reaches `p`, whose finest slice is `first`: 1 all of it, 0 none. An edge is as
// soft as the body is wide at the distance of what stands in the way, no more and no less
// (l3-sun-shadows.md, section 9). A wide edge is read from a coarser slice, one that holds the point
// and the whole disc around it.
fn near_lit(first: u32, p: vec3<f32>, n: vec3<f32>) -> f32 {
    let taps = near_slices.taps;
    if (dot(n, n) < 0.25) {
        return shadow_hook::near_air(near_slices.slices[first], near_layer(first), p, near_slices.used,
            near_map, shadow_sampler);
    }
    let cone = 0.5 * near_slices.width;
    var s = near_slices.slices[first];
    var face = shadow_hook::near_face(s, p, n);
    // First as wide as the disc could be at the far end of the map, then only as wide as it is at the
    // farthest thing found there.
    let widest = shadow_hook::near_in_the_way(s, near_layer(first), face, cone, cone * (s.reach + s.radius),
        near_map);
    var soft = 0.0;
    if (widest.y > 0.0) {
        let found = shadow_hook::near_in_the_way(s, near_layer(first), face, cone, cone * widest.z, near_map);
        soft = cone * found.x / max(found.y, 1.0);
    }
    // Nothing found: a thin thing between the cells is still met at the point itself.
    var i = first;
    loop {
        if (i == shadow_hook::NEAR_SLICES - 1u || soft <= shadow_hook::BLEND * near_slices.slices[i].texel) {
            break;
        }
        let next = near_slices.slices[i + 1u];
        if (shadow_hook::near_edge(next, shadow_hook::near_place(next, p)) + soft / next.radius >= 1.0) {
            break;
        }
        i += 1u;
    }
    if (i != first) {
        s = near_slices.slices[i];
        face = shadow_hook::near_face(s, p, n);
    }
    // A single texel is averaged with few samples where the surface does not stretch it.
    let small = soft <= s.texel && !shadow_hook::near_grazed(face);
    return shadow_hook::near_seen(s, near_layer(i), face, soft, select(taps, min(taps, 4u), small), near_map);
}

fn near_visibility(p: vec3<f32>, n: vec3<f32>) -> vec2<f32> {
    let body = near_slices.body;
    if (body == 0u || blob.frame.world.x < 0.5) {
        return vec2<f32>(1.0);
    }
    var lit = 1.0;
    // What the slice before left to this one.
    var share = 1.0;
    for (var i = 0u; i < shadow_hook::NEAR_SLICES; i += 1u) {
        let s = near_slices.slices[i];
        let edge = shadow_hook::near_edge(s, shadow_hook::near_place(s, p));
        if (edge >= 1.0) {
            continue;
        }
        let here = near_lit(i, p, n);
        let next = smoothstep(shadow_hook::HAND_OVER, 1.0, edge);
        lit -= (1.0 - here) * share * (1.0 - next);
        share *= next;
        if (next <= 0.0) {
            break;
        }
    }
    // The other body gives no direct light without its shadow (rule 1): it is at the horizon, its
    // disc partly up only while the map changes hands.
    return select(vec2<f32>(0.0, lit), vec2<f32>(lit, 0.0), body == 1u);
}

// The old map's answer at `at`, for a point seen at `p`: it fades out over the last yards of its
// reach and while the map changes hands between the bodies.
const OLD_EDGE_BAND: f32 = 14.0;

fn old_visibility(at: vec3<f32>, p: vec3<f32>, n: vec3<f32>) -> vec2<f32> {
    let weights = vec2<f32>(sun_shadow_weight(), moon_shadow_weight());
    let away = distance(p, near_slices.eye);
    if (weights.x + weights.y <= 0.0 || away >= shadow_reach()) {
        return vec2<f32>(1.0);
    }
    let fade = 1.0 - smoothstep(shadow_reach() - OLD_EDGE_BAND, shadow_reach(), away);
    return vec2<f32>(1.0) - (1.0 - old_lit(at, n)) * fade * weights;
}

// One light holds the old map (the shadow rig's), in one cascade.
#ifdef OLD_MAP_IN_SCENE_GROUP
fn old_lit(p: vec3<f32>, n: vec3<f32>) -> f32 {
    for (var i = 0u; i < old_lights.n_directional_lights; i += 1u) {
        let light = &old_lights.directional_lights[i];
        if (((*light).flags & 1u) == 0u) {
            continue;
        }
        let q = (*light).cascades[0].clip_from_world
            * vec4<f32>(p + (*light).direction_to_light * (*light).shadow_depth_bias, 1.0);
        let ndc = q.xyz / q.w;
        let uv = ndc.xy * vec2<f32>(0.5, -0.5) + 0.5;
        if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0)) || ndc.z < 0.0 || ndc.z > 1.0) {
            return 1.0;
        }
        return textureSampleCompareLevel(old_map, shadow_sampler, uv,
            i32((*light).depth_texture_base_index), ndc.z);
    }
    return 1.0;
}
#else
fn old_lit(p: vec3<f32>, n: vec3<f32>) -> f32 {
    for (var i = 0u; i < lights.n_directional_lights; i += 1u) {
        if ((lights.directional_lights[i].flags & 1u) != 0u) {
            return shadows::fetch_directional_shadow(i, vec4<f32>(p, 1.0), n, 0.0);
        }
    }
    return 1.0;
}
#endif

#endif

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
