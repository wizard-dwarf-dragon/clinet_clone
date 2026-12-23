//! The scene inputs on the GPU, as every pipeline binds them: the Rust half of
//! `shaders/scene_layout.wgsl`. One light blob (`lighting::global_light`, frame light + the
//! per-model regions), the light-shadow atlas, its comparison sampler and its table, at the same
//! binding numbers in whichever group a pipeline gives them. Shaders reach them only through
//! `benilla::scene` / `benilla::model_regions`; pipelines name the group with [`set_scene_group`].
//! Design: `crates/view/visual/render-records/DESIGN.md` ("Step M2").

use bevy::render::render_resource::BindGroupLayoutEntries;
use bevy::render::render_resource::RenderPipelineDescriptor;
use bevy::render::render_resource::SamplerBindingType;
use bevy::render::render_resource::ShaderStages;
use bevy::render::render_resource::TextureSampleType;
use bevy::shader::ShaderDefVal;

/// The shader def naming the group the scene inputs are bound in (`scene_layout.wgsl`).
pub const SCENE_GROUP_DEF: &str = "SCENE_GROUP";
/// The shader def that gives a pipeline `scene::sun_visibility` (`scene.wgsl`).
pub const SUN_VISIBILITY_DEF: &str = "SUN_VISIBILITY";
/// The light grid (`var<storage, read>`, fragment).
pub const SCENE_BOUNCED_GRID_BINDING: u32 = 85;
/// How the bounced light on what the camera sees changes as a face turns (`texture_2d`, fragment).
pub const SCENE_BOUNCED_LEAN_BINDING: u32 = 86;
/// The bounced light on what the camera sees (`texture_2d`, fragment).
pub const SCENE_BOUNCED_SEEN_BINDING: u32 = 87;
/// The near map (`texture_depth_2d_array`, fragment).
pub const SCENE_NEAR_MAP_BINDING: u32 = 88;
/// What the adapter tells every surface: where the near map's slices are, and the wind
/// (`var<storage, read>`, vertex + fragment).
pub const SCENE_NEAR_SLICES_BINDING: u32 = 89;
/// The light blob (`var<storage, read>`, vertex + fragment).
pub const SCENE_LIGHT_BINDING: u32 = 90;
/// The light-shadow atlas (`texture_depth_2d_array`, fragment).
pub const SCENE_SHADOW_ATLAS_BINDING: u32 = 91;
/// The comparison sampler of the atlas and the near map (fragment).
pub const SCENE_SHADOW_SAMPLER_BINDING: u32 = 92;
/// The light-shadow table (`var<storage, read>`, fragment).
pub const SCENE_SHADOW_TABLE_BINDING: u32 = 93;

/// Tell both stages of `descriptor` which bind group holds the scene inputs. Every pipeline whose
/// shaders import `benilla::scene` calls this once; a missing def fails the shader's composition.
pub fn set_scene_group(descriptor: &mut RenderPipelineDescriptor, group: u32) {
    descriptor.vertex.shader_defs.extend(sun_defs(group));
    if let Some(fragment) = descriptor.fragment.as_mut() {
        fragment.shader_defs.extend(sun_defs(group));
    }
}

/// The defs of a pipeline that asks `scene::sun_visibility`, with its scene inputs in `group`.
pub fn sun_defs(group: u32) -> [ShaderDefVal; 2] {
    [
        ShaderDefVal::UInt(SCENE_GROUP_DEF.into(), group),
        ShaderDefVal::Bool(SUN_VISIBILITY_DEF.into(), true),
    ]
}

/// [`set_scene_group`] for a Bevy material, whose scene inputs sit in its own group.
pub fn set_material_scene_group(descriptor: &mut RenderPipelineDescriptor) {
    set_scene_group(descriptor, bevy::pbr::MATERIAL_BIND_GROUP_INDEX as u32);
}

/// The scene group's layout for a hand-built pipeline (the static pass): all the inputs at their
/// numbers. The blob and the adapter's slices and wind are read by both stages (the vertex stage's
/// sway, waterlines and skins); the shadow atlas, sampler and table by the fragment stage only.
pub fn scene_layout_entries() -> BindGroupLayoutEntries<9> {
    <active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_layout_entries_with_indices(
        ShaderStages::FRAGMENT,
        (
            (
                SCENE_LIGHT_BINDING,
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_layout_entry_builder_visibility(<active_renderer::ActiveRenderer as ::renderer::Renderer>::storage_buffer_read_only_sized(false, None), ShaderStages::VERTEX_FRAGMENT),
            ),
            (
                SCENE_SHADOW_ATLAS_BINDING,
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_2d_array(TextureSampleType::Depth),
            ),
            (
                SCENE_SHADOW_SAMPLER_BINDING,
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::sampler(SamplerBindingType::Comparison),
            ),
            (
                SCENE_SHADOW_TABLE_BINDING,
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::storage_buffer_read_only_sized(false, None),
            ),
            (
                SCENE_NEAR_MAP_BINDING,
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_2d_array(TextureSampleType::Depth),
            ),
            (
                SCENE_NEAR_SLICES_BINDING,
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_layout_entry_builder_visibility(<active_renderer::ActiveRenderer as ::renderer::Renderer>::storage_buffer_read_only_sized(false, None), ShaderStages::VERTEX_FRAGMENT),
            ),
            (
                SCENE_BOUNCED_SEEN_BINDING,
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_2d(TextureSampleType::Float { filterable: true }),
            ),
            (
                SCENE_BOUNCED_LEAN_BINDING,
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_2d(TextureSampleType::Float { filterable: true }),
            ),
            (
                SCENE_BOUNCED_GRID_BINDING,
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::storage_buffer_read_only_sized(false, None),
            ),
        ),
    )
}

/// The scene group's layout for a pass in the air (the fog, the light shafts): what
/// `scene::sun_visibility` reads.
pub fn air_layout_entries() -> BindGroupLayoutEntries<4> {
    <active_renderer::ActiveRenderer as ::renderer::Renderer>::bind_group_layout_entries_with_indices(
        ShaderStages::FRAGMENT | ShaderStages::COMPUTE,
        (
            (
                SCENE_NEAR_MAP_BINDING,
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::texture_2d_array(TextureSampleType::Depth),
            ),
            (
                SCENE_NEAR_SLICES_BINDING,
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::storage_buffer_read_only_sized(false, None),
            ),
            (
                SCENE_LIGHT_BINDING,
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::storage_buffer_read_only_sized(false, None),
            ),
            (
                SCENE_SHADOW_SAMPLER_BINDING,
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::sampler(SamplerBindingType::Comparison),
            ),
        ),
    )
}

/// Declares a Bevy material extension with the scene inputs appended to its own fields, so every
/// material carries them under the same names and binding numbers (the `AsBindGroup` derive takes
/// literals only: these must equal the `SCENE_*_BINDING` constants above, which
/// `the_material_fields_use_the_scene_numbers` checks).
///
/// `scene_material! { light: <struct> }` adds the light blob alone (`scene_light`), for materials
/// whose shaders ask no shadow question (the far terrain); `scene_material! { sun: <struct> }` adds
/// what `scene::sun_visibility` reads as well (`scene_near_map`, `scene_near_slices`; the water);
/// `scene_material! { full: <struct> }` adds the light-shadow atlas, its comparison sampler and its table as well
/// (`scene_shadow_atlas`, `scene_shadow_table`), and the bounced light (`scene_bounced_seen`,
/// `scene_bounced_lean`, `scene_bounced_grid`). The images and the buffers are created
/// once at startup and always bound: a material built against a missing image never gets a bind
/// group, and every surface drawn with it blanks.
#[macro_export]
macro_rules! scene_material {
    (light: $(#[$meta:meta])* $vis:vis struct $name:ident { $($body:tt)* }) => {
        $(#[$meta])*
        $vis struct $name {
            $($body)*
            /// The scene light blob (`benilla::scene`), shared by every material and rewritten in
            /// place once a frame; both stages read it.
            #[storage(90, read_only, buffer, visibility(vertex, fragment))]
            pub scene_light: bevy::render::render_resource::Buffer,
        }
    };
    (sun: $(#[$meta:meta])* $vis:vis struct $name:ident { $($body:tt)* }) => {
        $(#[$meta])*
        $vis struct $name {
            $($body)*
            /// The scene light blob (`benilla::scene`), shared by every material and rewritten in
            /// place once a frame; both stages read it.
            #[storage(90, read_only, buffer, visibility(vertex, fragment))]
            pub scene_light: bevy::render::render_resource::Buffer,
            /// The near map: the depth of the world as seen from the sun or the moon, one layer a
            /// slice (the adapter draws it every frame).
            #[texture(88, dimension = "2d_array", sample_type = "depth", visibility(fragment))]
            #[sampler(92, sampler_type = "comparison", visibility(fragment))]
            pub scene_near_map: bevy::asset::Handle<bevy::image::Image>,
            /// Where the near map's slices are and the wind, rewritten in place every frame; both stages
            /// read it.
            #[storage(89, read_only, buffer, visibility(vertex, fragment))]
            pub scene_near_slices: bevy::render::render_resource::Buffer,
        }
    };
    (full: $(#[$meta:meta])* $vis:vis struct $name:ident { $($body:tt)* }) => {
        $(#[$meta])*
        $vis struct $name {
            $($body)*
            /// The scene light blob (`benilla::scene`), shared by every material and rewritten in
            /// place once a frame; both stages read it.
            #[storage(90, read_only, buffer, visibility(vertex, fragment))]
            pub scene_light: bevy::render::render_resource::Buffer,
            /// The light-shadow atlas (`Depth32Float`, reverse-Z) and its `GreaterEqual` comparison
            /// sampler, built from the image's own sampler descriptor.
            #[texture(91, dimension = "2d_array", sample_type = "depth", visibility(fragment))]
            #[sampler(92, sampler_type = "comparison", visibility(fragment))]
            pub scene_shadow_atlas: bevy::asset::Handle<bevy::image::Image>,
            /// The light-shadow table (`light_shadow.wgsl`'s `TorchTable`), rewritten in place once
            /// a frame.
            #[storage(93, read_only, buffer, visibility(fragment))]
            pub scene_shadow_table: bevy::render::render_resource::Buffer,
            /// The near map: the depth of the world as seen from the sun or the moon, one layer a
            /// slice (the adapter draws it every frame).
            #[texture(88, dimension = "2d_array", sample_type = "depth", visibility(fragment))]
            pub scene_near_map: bevy::asset::Handle<bevy::image::Image>,
            /// Where the near map's slices are and the wind, rewritten in place every frame; both stages
            /// read it.
            #[storage(89, read_only, buffer, visibility(vertex, fragment))]
            pub scene_near_slices: bevy::render::render_resource::Buffer,
            /// The bounced light on what the camera sees (the adapter finds it every frame).
            #[texture(87, visibility(fragment))]
            pub scene_bounced_seen: bevy::asset::Handle<bevy::image::Image>,
            /// How that light changes as a face turns.
            #[texture(86, visibility(fragment))]
            pub scene_bounced_lean: bevy::asset::Handle<bevy::image::Image>,
            /// The light grid, for what the camera's depth does not hold.
            #[storage(85, read_only, buffer, visibility(fragment))]
            pub scene_bounced_grid: bevy::render::render_resource::Buffer,
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The derive's literals in [`scene_material!`] are the shared numbers.
    #[test]
    fn the_material_fields_use_the_scene_numbers() {
        let src = include_str!("scene_inputs.rs");
        for attr in [
            format!("#[texture({SCENE_BOUNCED_SEEN_BINDING}, visibility(fragment))]"),
            format!("#[texture({SCENE_BOUNCED_LEAN_BINDING}, visibility(fragment))]"),
            format!("#[storage({SCENE_BOUNCED_GRID_BINDING}, read_only, buffer, visibility(fragment))]"),
            format!("#[texture({SCENE_NEAR_MAP_BINDING}, dimension = \"2d_array\""),
            format!("#[storage({SCENE_NEAR_SLICES_BINDING}, read_only, buffer, visibility(vertex, fragment))]"),
            format!("#[storage({SCENE_LIGHT_BINDING}, read_only, buffer, visibility(vertex, fragment))]"),
            format!("#[texture({SCENE_SHADOW_ATLAS_BINDING}, dimension = \"2d_array\""),
            format!("#[sampler({SCENE_SHADOW_SAMPLER_BINDING}, sampler_type = \"comparison\""),
            format!("#[storage({SCENE_SHADOW_TABLE_BINDING}, read_only, buffer, visibility(fragment))]"),
        ] {
            assert!(src.contains(&attr), "scene_material! lost `{attr}`");
        }
    }
}
