#define_import_path benilla::emissive_hook

// MONKEY (post): how much brighter than painted lit windows and magma glow while bloom is on.
// `glow_tier` is the frame's `bloom` tier (`scene::glow_tier()`): 0 Off, 1, 2. The colours here are as
// painted; the caller turns the result into light.
fn tier(glow_tier: f32) -> f32 {
    return clamp(round(glow_tier), 0.0, 2.0);
}

// A lit window's glow.
fn window_glow(painted: vec3<f32>, glow_tier: f32) -> vec3<f32> {
    let t = tier(glow_tier);
    return painted * select(1.0, mix(1.70, 2.35, step(1.5, t)), t > 0.5);
}

// Magma's: only what is painted brighter than 0.6 is raised, so the dark crust keeps its look.
fn magma_glow(painted: vec3<f32>, glow_tier: f32) -> vec3<f32> {
    let t = tier(glow_tier);
    let gain = select(1.0, mix(1.80, 2.60, step(1.5, t)), t > 0.5);
    let over = max(painted - vec3<f32>(0.6), vec3<f32>(0.0));
    return painted + over * ((gain - 1.0) / 0.4);
}

// Distant magma keeps part of its emissive body instead of converging completely to fog.
fn magma_fog_resist(glow_tier: f32) -> f32 {
    let t = tier(glow_tier);
    return select(0.0, mix(0.32, 0.48, step(1.5, t)), t > 0.5);
}
