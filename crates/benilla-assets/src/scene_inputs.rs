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

/// The shader def naming the group the scene inputs are bound in (`scene_layout.wgsl`).
pub const SCENE_GROUP_DEF: &str = "SCENE_GROUP";
/// The light blob (`var<storage, read>`, vertex + fragment).
pub const SCENE_LIGHT_BINDING: u32 = 90;
/// The light-shadow atlas (`texture_depth_2d_array`, fragment).
pub const SCENE_SHADOW_ATLAS_BINDING: u32 = 91;
/// The atlas's comparison sampler (fragment).
pub const SCENE_SHADOW_SAMPLER_BINDING: u32 = 92;
/// The light-shadow table (`var<storage, read>`, fragment).
pub const SCENE_SHADOW_TABLE_BINDING: u32 = 93;

/// Tell both stages of `descriptor` which bind group holds the scene inputs. Every pipeline whose
/// shaders import `benilla::scene` calls this once; a missing def fails the shader's composition.
pub fn set_scene_group(descriptor: &mut RenderPipelineDescriptor, group: u32) {
    let def = || bevy::shader::ShaderDefVal::UInt(SCENE_GROUP_DEF.into(), group);
    descriptor.vertex.shader_defs.push(def());
    if let Some(fragment) = descriptor.fragment.as_mut() {
        fragment.shader_defs.push(def());
    }
}

/// [`set_scene_group`] for a Bevy material, whose scene inputs sit in its own group.
pub fn set_material_scene_group(descriptor: &mut RenderPipelineDescriptor) {
    set_scene_group(descriptor, bevy::pbr::MATERIAL_BIND_GROUP_INDEX as u32);
}

/// The scene group's layout for a hand-built pipeline (the static pass): all four inputs at their
/// numbers. The blob is read by both stages (the vertex stage's wind, waterlines and skins); the
/// shadow atlas, sampler and table by the fragment stage only.
pub fn scene_layout_entries() -> BindGroupLayoutEntries<4> {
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
        ),
    )
}

/// Declares a Bevy material extension with the scene inputs appended to its own fields, so every
/// material carries them under the same names and binding numbers (the `AsBindGroup` derive takes
/// literals only: these must equal the `SCENE_*_BINDING` constants above, which
/// `the_material_fields_use_the_scene_numbers` checks).
///
/// `scene_material! { light: <struct> }` adds the light blob alone (`scene_light`), for materials
/// whose shaders ask no shadow question (the far terrain, the water); `scene_material! { full:
/// <struct> }` adds the light-shadow atlas, its comparison sampler and its table as well
/// (`scene_shadow_atlas`, `scene_shadow_table`). The atlas image and the table buffer are created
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
            format!("#[storage({SCENE_LIGHT_BINDING}, read_only, buffer, visibility(vertex, fragment))]"),
            format!("#[texture({SCENE_SHADOW_ATLAS_BINDING}, dimension = \"2d_array\""),
            format!("#[sampler({SCENE_SHADOW_SAMPLER_BINDING}, sampler_type = \"comparison\""),
            format!("#[storage({SCENE_SHADOW_TABLE_BINDING}, read_only, buffer, visibility(fragment))]"),
        ] {
            assert!(src.contains(&attr), "scene_material! lost `{attr}`");
        }
    }
}
