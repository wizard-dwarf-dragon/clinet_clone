// The water's scene snapshot: the main texture after the opaque world, copied texel for texel into
// `WaterSceneColor` (`benilla_water::scene_color`), whose format is its own, so the copy is exact.
// The main texture is the resolved, single-sampled one, so one `textureLoad` per pixel is the whole
// copy.

#import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput

@group(0) @binding(0) var main_tex: texture_2d<f32>;

@fragment
fn fs_snapshot(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    return textureLoad(main_tex, vec2<i32>(in.position.xy), 0);
}
