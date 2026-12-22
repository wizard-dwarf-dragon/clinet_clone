//! The rendering interface: the calls the game makes to have its world drawn.
//!
//! The game holds a [`Renderer`] and calls it; it never knows which engine is behind it. Each
//! engine has an adapter that implements [`Renderer`] by translating every call into that engine's
//! own work (the Adapter pattern): Bevy's adapter today (`bevy-adapter`), our own engine's later.
//! The calls carry the records of `render-records`, in general terms, with no engine and no game
//! words in them.
//!
//! [`Counting`] wraps any renderer, counts every call by kind, and passes it on unchanged, so a
//! program can see how many calls went through the interface without the game or the adapter
//! knowing.
//!
//! Besides the light, the interface declares every rendering call the game makes (decided
//! 2026-12-18, option A): each one with its full definition, the same parameters and the same
//! return type as the engine's own call. For now those definitions use Bevy's and wgpu's types, so
//! this crate depends on Bevy until our own types replace them. They are associated functions
//! (`where Self: Sized`), called on the active renderer's type: the game calls
//! `ActiveRenderer::render_device_create_buffer(&device, &desc)`, and the adapter makes Bevy's call.

use std::ops::Range;
use std::sync::{Arc, Mutex, PoisonError};

use render_records::{
    Bounds, CameraView, CreateError, FrameLight, FrameWeather, InstanceChange, InstanceData,
    InstanceHandle, LightTable, MaterialData, MaterialHandle, MeshHandle, SkySource, TextureHandle,
};

/// A mesh, by the place on the graphics card where its shape already is (decided 2026-12-18: the
/// memory is shared, not copied). It names Bevy's mesh until the scenery renderer itself moves
/// behind the interface; then the shape's own data takes its place.
#[derive(Clone, Debug)]
pub struct MeshData {
    /// The mesh that holds the shape. The renderer keeps it alive while it needs it.
    pub shared: bevy::asset::Handle<bevy::mesh::Mesh>,
    /// The part of the mesh's index list that is this shape; `None` is all of it.
    pub indices: Option<Range<u32>>,
    /// The box around the shape, in the mesh's own space. A posed instance's pose says how far it
    /// reaches instead.
    pub bounds: Bounds,
    /// What poses it; `None` for a shape without bones.
    pub bones: Option<BonesData>,
}

/// What a posed shape is posed by: the memory its instances' bones are in (shared, as [`MeshData`]
/// is; each instance's [`render_records::Pose`] says where in it), and which of the mesh's vertex
/// attributes name a point's four bones (16-bit whole numbers) and their weights.
#[derive(Clone, Debug)]
pub struct BonesData {
    /// The memory, in rows of four numbers.
    pub shared: bevy::render::render_resource::Buffer,
    /// The attribute that names the four bones.
    pub joints: bevy::mesh::MeshVertexAttributeId,
    /// The attribute that holds their weights.
    pub weights: bevy::mesh::MeshVertexAttributeId,
}

/// A texture, by the picture already on the graphics card (shared, as [`MeshData`] is). It names
/// Bevy's image until the textures' own loading moves behind the interface; then the picture's data
/// takes its place.
#[derive(Clone, Debug)]
pub struct TextureData {
    /// The image, which says itself how it repeats. The renderer keeps it alive while it needs it.
    pub shared: bevy::asset::Handle<bevy::image::Image>,
}

/// The rendering interface. Every engine's adapter implements it; the game calls only this.
///
/// The frame's light comes in two calls because it is known in two parts. The sky (its light, the
/// sun and the moon) is known early in the frame, and much of the frame depends on it: the
/// shadow's direction, the sky itself, the clouds, the water. The rest (fog, every point light) is
/// known only once the frame's lights are gathered, late in the frame. [`Renderer::submit_light`]
/// carries the same sky, sun and moon as the same frame's [`Renderer::submit_sky`]: the game
/// describes both from one sky. So an adapter whose engine wants the light once a frame may use
/// [`Renderer::submit_light`] alone.
pub trait Renderer {
    /// The sky's light for this frame, known early in the frame: the sky's own light (linear RGB),
    /// the sun and the moon. Everything drawn this frame that depends on the sky sees these.
    fn submit_sky(&mut self, sky: [f32; 3], sun: SkySource, moon: SkySource);

    /// The whole of this frame's light: the frame's light shared by every surface, and every point
    /// light, nearest the camera first. Its sky, sun and moon are those of this frame's
    /// [`Renderer::submit_sky`].
    fn submit_light(&mut self, light: FrameLight, lights: LightTable);

    /// The camera this frame's world is seen through. A frame with no world to see submits none.
    fn submit_view(&mut self, view: CameraView);

    /// This frame's weather: the wind everything that sways moves in. Until the next call the
    /// weather stays as it was.
    fn submit_weather(&mut self, weather: FrameWeather);

    /// Registers a mesh. It may be used at once; it is drawn once its shape is on the graphics
    /// card.
    fn create_mesh(&mut self, mesh: MeshData) -> Result<MeshHandle, CreateError>;

    /// Registers a texture. A surface cut to its shape is drawn once it is on the graphics card.
    fn create_texture(&mut self, texture: TextureData) -> Result<TextureHandle, CreateError>;

    /// Registers a material.
    fn create_material(&mut self, material: MaterialData) -> Result<MaterialHandle, CreateError>;

    /// Puts an object in the world, where it stays until it is released.
    fn create_instance(&mut self, instance: InstanceData) -> Result<InstanceHandle, CreateError>;

    /// Changes an object. A released handle changes nothing.
    fn update_instance(&mut self, instance: InstanceHandle, change: InstanceChange);

    /// Lets go of a mesh: its handle is dead at once, and the mesh itself goes when the last
    /// instance that uses it does.
    fn release_mesh(&mut self, mesh: MeshHandle);

    /// Lets go of a texture, as [`Renderer::release_mesh`] does of a mesh: the last material that
    /// uses it takes it along.
    fn release_texture(&mut self, texture: TextureHandle);

    /// Lets go of a material, as [`Renderer::release_mesh`] does of a mesh.
    fn release_material(&mut self, material: MaterialHandle);

    /// Takes an object out of the world.
    fn release_instance(&mut self, instance: InstanceHandle);

    // Every rendering call the game makes, with its full definition (option A: Bevy's and wgpu's
    // types for now). `this` is the value the call is made on.

    /// wgpu: `wgpu::api::adapter::Adapter::get_downlevel_capabilities`.
    fn adapter_get_downlevel_capabilities(this: &wgpu::Adapter) -> wgpu::DownlevelCapabilities
    where
        Self: Sized;

    /// wgpu: `wgpu::api::adapter::Adapter::get_texture_format_features`.
    fn adapter_get_texture_format_features(
        this: &wgpu::Adapter,
        format: wgpu::TextureFormat,
    ) -> wgpu::TextureFormatFeatures
    where
        Self: Sized;

    /// Bevy: `bevy_gizmos::App::AppGizmoBuilder::init_gizmo_group`.
    fn app_init_gizmo_group<
        S: ?Sized + bevy::gizmos::AppGizmoBuilder,
        Config: bevy::gizmos::config::GizmoConfigGroup,
    >(
        this: &mut S,
    ) -> &mut S
    where
        Self: Sized;

    /// wgpu: `wgpu_types::Backend::to_str`.
    ///
    /// Bevy's is a `const fn`; a trait's function cannot be `const` in Rust.
    fn backend_to_str(this: wgpu::Backend) -> &'static str
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::bind_group_entries::BindGroupEntries<'b, N>::sequential`.
    fn bind_group_entries_sequential<'b, const N: usize>(
        resources: impl bevy::render::render_resource::IntoBindingArray<'b, N>,
    ) -> bevy::render::render_resource::BindGroupEntries<'b, N>
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::bind_group_entries::BindGroupEntries<'b>::single`.
    fn bind_group_entries_single<'b>(
        resource: impl bevy::render::render_resource::IntoBinding<'b>,
    ) -> [wgpu::BindGroupEntry<'b>; 1]
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::bind_group_entries::BindGroupEntries<'b, N>::with_indices`.
    fn bind_group_entries_with_indices<'b, const N: usize>(
        indexed_resources: impl bevy::render::render_resource::IntoIndexedBindingArray<'b, N>,
    ) -> bevy::render::render_resource::BindGroupEntries<'b, N>
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::pipeline::BindGroupLayoutDescriptor::new`.
    fn bind_group_layout_descriptor_new(
        label: impl Into<std::borrow::Cow<'static, str>>,
        entries: &[wgpu::BindGroupLayoutEntry],
    ) -> bevy::render::render_resource::BindGroupLayoutDescriptor
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::bind_group_layout_entries::BindGroupLayoutEntries<N>::sequential`.
    fn bind_group_layout_entries_sequential<const N: usize>(
        default_visibility: wgpu::ShaderStages,
        entries_ext: impl bevy::render::render_resource::IntoBindGroupLayoutEntryBuilderArray<N>,
    ) -> bevy::render::render_resource::BindGroupLayoutEntries<N>
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::bind_group_layout_entries::BindGroupLayoutEntries<1>::single`.
    fn bind_group_layout_entries_single(
        visibility: wgpu::ShaderStages,
        resource: impl bevy::render::render_resource::IntoBindGroupLayoutEntryBuilder,
    ) -> [wgpu::BindGroupLayoutEntry; 1]
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::bind_group_layout_entries::BindGroupLayoutEntries<N>::with_indices`.
    fn bind_group_layout_entries_with_indices<const N: usize>(
        default_visibility: wgpu::ShaderStages,
        indexed_entries: impl bevy::render::render_resource::IntoIndexedBindGroupLayoutEntryBuilderArray<
            N,
        >,
    ) -> bevy::render::render_resource::BindGroupLayoutEntries<N>
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::bind_group_layout_entries::BindGroupLayoutEntryBuilder::visibility`.
    fn bind_group_layout_entry_builder_visibility(
        this: bevy::render::render_resource::BindGroupLayoutEntryBuilder,
        visibility: wgpu::ShaderStages,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_phase::BinnedRenderPhase<BPI>::is_empty`.
    fn binned_render_phase_is_empty<BPI>(
        this: &bevy::render::render_phase::BinnedRenderPhase<BPI>,
    ) -> bool
    where
        Self: Sized,
        BPI: bevy::render::render_phase::BinnedPhaseItem;

    /// Bevy: `bevy_render::render_phase::BinnedRenderPhase<BPI>::render`.
    fn binned_render_phase_render<'w, BPI>(
        this: &bevy::render::render_phase::BinnedRenderPhase<BPI>,
        render_pass: &mut bevy::render::render_phase::TrackedRenderPass<'w>,
        world: &'w bevy::ecs::world::World,
        view: bevy::ecs::entity::Entity,
    ) -> Result<(), bevy::render::render_phase::DrawError>
    where
        Self: Sized,
        BPI: bevy::render::render_phase::BinnedPhaseItem;

    /// wgpu: `wgpu::api::buffer::Buffer::as_entire_binding`.
    fn buffer_as_entire_binding<'this>(this: &'this wgpu::Buffer) -> wgpu::BindingResource<'this>
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::buffer::Buffer::id`.
    fn buffer_id(
        this: &bevy::render::render_resource::Buffer,
    ) -> bevy::render::render_resource::BufferId
    where
        Self: Sized;

    /// wgpu: `wgpu::api::buffer::Buffer::size`.
    fn buffer_size(this: &wgpu::Buffer) -> wgpu::BufferAddress
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::buffer::Buffer::slice`.
    fn buffer_slice<'this>(
        this: &'this bevy::render::render_resource::Buffer,
        bounds: impl core::ops::RangeBounds<wgpu::BufferAddress>,
    ) -> bevy::render::render_resource::BufferSlice<'this>
    where
        Self: Sized;

    /// wgpu: `wgpu::api::buffer::BufferSlice<'a>::get_mapped_range`.
    fn buffer_slice_get_mapped_range<'a>(this: &wgpu::BufferSlice<'a>) -> wgpu::BufferView
    where
        Self: Sized;

    /// wgpu: `wgpu::api::buffer::BufferSlice<'a>::map_async`.
    fn buffer_slice_map_async<'a>(
        this: &wgpu::BufferSlice<'a>,
        mode: wgpu::MapMode,
        callback: impl FnOnce(Result<(), wgpu::BufferAsyncError>) + wgpu::WasmNotSend + 'static,
    ) where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::buffer::Buffer::unmap`.
    fn buffer_unmap(this: &bevy::render::render_resource::Buffer)
    where
        Self: Sized;

    #[cfg(feature = "shader-check")]
    /// naga: `naga::valid::Capabilities::all`.
    ///
    /// Bevy's is a `const fn`; a trait's function cannot be `const` in Rust.
    fn capabilities_all() -> naga::valid::Capabilities
    where
        Self: Sized;

    /// Bevy: `bevy_light::cascade::CascadeShadowConfigBuilder::build`.
    fn cascade_shadow_config_builder_build(
        this: &bevy::light::CascadeShadowConfigBuilder,
    ) -> bevy::light::CascadeShadowConfig
    where
        Self: Sized;

    /// wgpu: `wgpu_types::ColorWrites::empty`.
    ///
    /// Bevy's is a `const fn`; a trait's function cannot be `const` in Rust.
    fn color_writes_empty() -> wgpu::ColorWrites
    where
        Self: Sized;

    /// wgpu: `wgpu::api::command_encoder::CommandEncoder::begin_compute_pass`.
    fn command_encoder_begin_compute_pass<'encoder>(
        this: &'encoder mut wgpu::CommandEncoder,
        desc: &wgpu::ComputePassDescriptor<'_>,
    ) -> wgpu::ComputePass<'encoder>
    where
        Self: Sized;

    /// wgpu: `wgpu::api::command_encoder::CommandEncoder::begin_render_pass`.
    fn command_encoder_begin_render_pass<'encoder>(
        this: &'encoder mut wgpu::CommandEncoder,
        desc: &wgpu::RenderPassDescriptor<'_>,
    ) -> wgpu::RenderPass<'encoder>
    where
        Self: Sized;

    /// wgpu: `wgpu::api::command_encoder::CommandEncoder::clear_buffer`.
    fn command_encoder_clear_buffer(
        this: &mut wgpu::CommandEncoder,
        buffer: &wgpu::Buffer,
        offset: wgpu::BufferAddress,
        size: Option<wgpu::BufferAddress>,
    ) where
        Self: Sized;

    /// wgpu: `wgpu::api::command_encoder::CommandEncoder::copy_buffer_to_buffer`.
    fn command_encoder_copy_buffer_to_buffer(
        this: &mut wgpu::CommandEncoder,
        source: &wgpu::Buffer,
        source_offset: wgpu::BufferAddress,
        destination: &wgpu::Buffer,
        destination_offset: wgpu::BufferAddress,
        copy_size: impl Into<Option<wgpu::BufferAddress>>,
    ) where
        Self: Sized;

    /// wgpu: `wgpu::api::command_encoder::CommandEncoder::copy_texture_to_buffer`.
    fn command_encoder_copy_texture_to_buffer(
        this: &mut wgpu::CommandEncoder,
        source: wgpu::TexelCopyTextureInfo<'_>,
        destination: wgpu::TexelCopyBufferInfo<'_>,
        copy_size: wgpu::Extent3d,
    ) where
        Self: Sized;

    /// wgpu: `wgpu::api::command_encoder::CommandEncoder::copy_texture_to_texture`.
    fn command_encoder_copy_texture_to_texture(
        this: &mut wgpu::CommandEncoder,
        source: wgpu::TexelCopyTextureInfo<'_>,
        destination: wgpu::TexelCopyTextureInfo<'_>,
        copy_size: wgpu::Extent3d,
    ) where
        Self: Sized;

    /// wgpu: `wgpu::api::command_encoder::CommandEncoder::finish`.
    fn command_encoder_finish(this: wgpu::CommandEncoder) -> wgpu::CommandBuffer
    where
        Self: Sized;

    /// wgpu: `wgpu::api::command_encoder::CommandEncoder::resolve_query_set`.
    fn command_encoder_resolve_query_set(
        this: &mut wgpu::CommandEncoder,
        query_set: &wgpu::QuerySet,
        query_range: core::ops::Range<u32>,
        destination: &wgpu::Buffer,
        destination_offset: wgpu::BufferAddress,
    ) where
        Self: Sized;

    #[cfg(feature = "shader-check")]
    /// naga_oil: `naga_oil::compose::Composer::add_composable_module`.
    #[allow(clippy::result_large_err, reason = "the library's own error type")]
    fn composer_add_composable_module<'this>(
        this: &'this mut naga_oil::compose::Composer,
        desc: naga_oil::compose::ComposableModuleDescriptor,
    ) -> Result<
        &'this naga_oil::compose::ComposableModuleDefinition,
        naga_oil::compose::ComposerError,
    >
    where
        Self: Sized;

    #[cfg(feature = "shader-check")]
    /// naga_oil: `naga_oil::compose::Composer::contains_module`.
    fn composer_contains_module(this: &naga_oil::compose::Composer, module_name: &str) -> bool
    where
        Self: Sized;

    #[cfg(feature = "shader-check")]
    /// naga_oil: `naga_oil::compose::Composer::make_naga_module`.
    #[allow(clippy::result_large_err, reason = "the library's own error type")]
    fn composer_make_naga_module(
        this: &mut naga_oil::compose::Composer,
        desc: naga_oil::compose::NagaModuleDescriptor,
    ) -> Result<naga::Module, naga_oil::compose::ComposerError>
    where
        Self: Sized;

    #[cfg(feature = "shader-check")]
    /// naga_oil: `naga_oil::compose::Composer::non_validating`.
    fn composer_non_validating() -> naga_oil::compose::Composer
    where
        Self: Sized;

    #[cfg(feature = "shader-check")]
    /// naga_oil: `naga_oil::compose::Composer::with_capabilities`.
    fn composer_with_capabilities(
        this: naga_oil::compose::Composer,
        capabilities: naga::valid::Capabilities,
    ) -> naga_oil::compose::Composer
    where
        Self: Sized;

    /// Bevy: `bevy_image::image::CompressedImageFormats::contains`.
    ///
    /// Bevy's is a `const fn`; a trait's function cannot be `const` in Rust.
    fn compressed_image_formats_contains(
        this: &bevy::image::CompressedImageFormats,
        other: bevy::image::CompressedImageFormats,
    ) -> bool
    where
        Self: Sized;

    /// wgpu: `wgpu::api::compute_pass::ComputePass<'_>::dispatch_workgroups`.
    fn compute_pass_dispatch_workgroups(this: &mut wgpu::ComputePass<'_>, x: u32, y: u32, z: u32)
    where
        Self: Sized;

    /// wgpu: `wgpu::api::compute_pass::ComputePass<'_>::set_bind_group`.
    fn compute_pass_set_bind_group<'a, BG>(
        this: &mut wgpu::ComputePass<'_>,
        index: u32,
        bind_group: BG,
        offsets: &[wgpu::DynamicOffset],
    ) where
        Self: Sized,
        Option<&'a wgpu::BindGroup>: From<BG>;

    /// wgpu: `wgpu::api::compute_pass::ComputePass<'_>::set_pipeline`.
    fn compute_pass_set_pipeline(
        this: &mut wgpu::ComputePass<'_>,
        pipeline: &wgpu::ComputePipeline,
    ) where
        Self: Sized;

    /// wgpu: `wgpu::api::device::Device::create_query_set`.
    fn device_create_query_set(
        this: &wgpu::Device,
        desc: &wgpu::QuerySetDescriptor<'_>,
    ) -> wgpu::QuerySet
    where
        Self: Sized;

    /// wgpu: `wgpu::api::device::Device::create_texture`.
    fn device_create_texture(
        this: &wgpu::Device,
        desc: &wgpu::TextureDescriptor<'_>,
    ) -> wgpu::Texture
    where
        Self: Sized;

    /// wgpu: `wgpu::api::device::Device::on_uncaptured_error`.
    fn device_on_uncaptured_error(
        this: &wgpu::Device,
        handler: std::sync::Arc<dyn wgpu::UncapturedErrorHandler>,
    ) where
        Self: Sized;

    /// wgpu: `wgpu_types::DownlevelFlags::all`.
    ///
    /// Bevy's is a `const fn`; a trait's function cannot be `const` in Rust.
    fn downlevel_flags_all() -> wgpu::DownlevelFlags
    where
        Self: Sized;

    /// wgpu: `wgpu_types::DownlevelFlags::contains`.
    ///
    /// Bevy's is a `const fn`; a trait's function cannot be `const` in Rust.
    fn downlevel_flags_contains(this: &wgpu::DownlevelFlags, other: wgpu::DownlevelFlags) -> bool
    where
        Self: Sized;

    /// wgpu: `wgpu_types::DownlevelFlags::empty`.
    ///
    /// Bevy's is a `const fn`; a trait's function cannot be `const` in Rust.
    fn downlevel_flags_empty() -> wgpu::DownlevelFlags
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_phase::draw::DrawFunctionsInternal<P>::id`.
    fn draw_functions_internal_id<P: bevy::render::render_phase::PhaseItem, T: 'static>(
        this: &bevy::render::render_phase::DrawFunctionsInternal<P>,
    ) -> bevy::render::render_phase::DrawFunctionId
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_phase::draw::DrawFunctions<P>::read`.
    fn draw_functions_read<'this, P: bevy::render::render_phase::PhaseItem>(
        this: &'this bevy::render::render_phase::DrawFunctions<P>,
    ) -> std::sync::RwLockReadGuard<'this, bevy::render::render_phase::DrawFunctionsInternal<P>>
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::uniform_buffer::DynamicUniformBuffer<T>::binding`.
    fn dynamic_uniform_buffer_binding<
        'this,
        T: bevy::render::render_resource::ShaderType
            + bevy::render::render_resource::encase::internal::WriteInto,
    >(
        this: &'this bevy::render::render_resource::DynamicUniformBuffer<T>,
    ) -> Option<wgpu::BindingResource<'this>>
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::uniform_buffer::DynamicUniformBuffer<T>::buffer`.
    fn dynamic_uniform_buffer_buffer<
        T: bevy::render::render_resource::ShaderType
            + bevy::render::render_resource::encase::internal::WriteInto,
    >(
        this: &bevy::render::render_resource::DynamicUniformBuffer<T>,
    ) -> Option<&bevy::render::render_resource::Buffer>
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::uniform_buffer::DynamicUniformBuffer<T>::clear`.
    fn dynamic_uniform_buffer_clear<
        T: bevy::render::render_resource::ShaderType
            + bevy::render::render_resource::encase::internal::WriteInto,
    >(
        this: &mut bevy::render::render_resource::DynamicUniformBuffer<T>,
    ) where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::uniform_buffer::DynamicUniformBuffer<T>::push`.
    fn dynamic_uniform_buffer_push<
        T: bevy::render::render_resource::ShaderType
            + bevy::render::render_resource::encase::internal::WriteInto,
    >(
        this: &mut bevy::render::render_resource::DynamicUniformBuffer<T>,
        value: &T,
    ) -> u32
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::uniform_buffer::DynamicUniformBuffer<T>::write_buffer`.
    fn dynamic_uniform_buffer_write_buffer<
        T: bevy::render::render_resource::ShaderType
            + bevy::render::render_resource::encase::internal::WriteInto,
    >(
        this: &mut bevy::render::render_resource::DynamicUniformBuffer<T>,
        device: &bevy::render::renderer::RenderDevice,
        queue: &bevy::render::renderer::RenderQueue,
    ) where
        Self: Sized;

    #[cfg(feature = "egui")]
    /// bevy_egui: `bevy_egui::EguiContext::get_mut`.
    fn egui_context_get_mut(this: &mut bevy_egui::EguiContext) -> &mut bevy_egui::egui::Context
    where
        Self: Sized;

    #[cfg(feature = "egui")]
    /// bevy_egui: `bevy_egui::EguiContexts<'_, '_>::ctx_mut`.
    fn egui_contexts_ctx_mut<'this>(
        this: &'this mut bevy_egui::EguiContexts<'_, '_>,
    ) -> Result<&'this mut bevy_egui::egui::Context, bevy::ecs::query::QuerySingleError>
    where
        Self: Sized;

    /// Bevy: `bevy_pbr::extended_material::ExtendedMaterial<B, E>::AsBindGroup::bind_group_layout_entries`.
    fn extended_material_bind_group_layout_entries<S: bevy::render::render_resource::AsBindGroup>(
        render_device: &bevy::render::renderer::RenderDevice,
        force_no_bindless: bool,
    ) -> Vec<wgpu::BindGroupLayoutEntry>
    where
        Self: Sized;

    /// Bevy: `bevy_pbr::extended_material::ExtendedMaterial<B, E>::Material::vertex_shader`.
    fn extended_material_vertex_shader<S: bevy::pbr::Material>() -> bevy::shader::ShaderRef
    where
        Self: Sized;

    /// Bevy: `bevy_render::view::ExtractedView::rangefinder3d`.
    fn extracted_view_rangefinder3d(
        this: &bevy::render::view::ExtractedView,
    ) -> bevy::render::render_phase::ViewRangefinder3d
    where
        Self: Sized;

    /// wgpu: `wgpu_types::features::Features::contains`.
    ///
    /// Bevy's is a `const fn`; a trait's function cannot be `const` in Rust.
    fn features_contains(this: wgpu::Features, other: wgpu::Features) -> bool
    where
        Self: Sized;

    /// Bevy: `bevy_camera::primitives::Frustum::from_clip_from_world`.
    fn frustum_from_clip_from_world(
        clip_from_world: &bevy::math::Mat4,
    ) -> bevy::camera::primitives::Frustum
    where
        Self: Sized;

    /// Bevy: `bevy_camera::primitives::Frustum::intersects_obb`.
    fn frustum_intersects_obb(
        this: &bevy::camera::primitives::Frustum,
        aabb: &bevy::camera::primitives::Aabb,
        world_from_local: &bevy::math::Affine3A,
        intersect_near: bool,
        intersect_far: bool,
    ) -> bool
    where
        Self: Sized;

    /// Bevy: `bevy_camera::primitives::Frustum::intersects_sphere`.
    fn frustum_intersects_sphere(
        this: &bevy::camera::primitives::Frustum,
        sphere: &bevy::camera::primitives::Sphere,
        intersect_far: bool,
    ) -> bool
    where
        Self: Sized;

    /// Bevy: `bevy_core_pipeline::fullscreen_vertex_shader::FullscreenShader::to_vertex_state`.
    fn fullscreen_shader_to_vertex_state(
        this: &bevy::core_pipeline::FullscreenShader,
    ) -> bevy::render::render_resource::VertexState
    where
        Self: Sized;

    #[cfg(feature = "shader-check")]
    /// naga_oil: `naga_oil::compose::get_preprocessor_data`.
    fn get_preprocessor_data(
        source: &str,
    ) -> (
        Option<String>,
        Vec<naga_oil::compose::ImportDefinition>,
        std::collections::HashMap<String, naga_oil::compose::ShaderDefValue>,
    )
    where
        Self: Sized;

    /// Bevy: `bevy_gizmos::config::GizmoConfigStore::config_mut`.
    fn gizmo_config_store_config_mut<T: bevy::gizmos::config::GizmoConfigGroup>(
        this: &mut bevy::gizmos::config::GizmoConfigStore,
    ) -> (&mut bevy::gizmos::config::GizmoConfig, &mut T)
    where
        Self: Sized;

    /// Bevy: `bevy_render::texture::gpu_image::GpuImage::size_2d`.
    fn gpu_image_size_2d(this: &bevy::render::texture::GpuImage) -> bevy::math::UVec2
    where
        Self: Sized;

    /// wgpu: `wgpu::api::instance::Instance::generate_report`.
    fn instance_generate_report(this: &wgpu::Instance) -> Option<wgpu::wgc::global::GlobalReport>
    where
        Self: Sized;

    /// Bevy: `<MainEntity as From<Entity>>::from`.
    fn main_entity_from_entity(
        value: bevy::ecs::entity::Entity,
    ) -> bevy::render::sync_world::MainEntity
    where
        Self: Sized;

    /// Bevy: `bevy_render::sync_world::MainEntity::id`.
    fn main_entity_id(this: &bevy::render::sync_world::MainEntity) -> bevy::ecs::entity::Entity
    where
        Self: Sized;

    /// Bevy: `bevy_render::mesh::allocator::MeshAllocator::mesh_index_slice`.
    fn mesh_allocator_mesh_index_slice<'this>(
        this: &'this bevy::render::mesh::allocator::MeshAllocator,
        mesh_id: &bevy::asset::AssetId<bevy::mesh::Mesh>,
    ) -> Option<bevy::render::mesh::allocator::MeshBufferSlice<'this>>
    where
        Self: Sized;

    /// Bevy: `bevy_render::mesh::allocator::MeshAllocator::mesh_vertex_slice`.
    fn mesh_allocator_mesh_vertex_slice<'this>(
        this: &'this bevy::render::mesh::allocator::MeshAllocator,
        mesh_id: &bevy::asset::AssetId<bevy::mesh::Mesh>,
    ) -> Option<bevy::render::mesh::allocator::MeshBufferSlice<'this>>
    where
        Self: Sized;

    /// Bevy: `bevy_pbr::render::mesh::MeshPipeline::get_view_layout`.
    fn mesh_pipeline_get_view_layout(
        this: &bevy::pbr::MeshPipeline,
        layout_key: bevy::pbr::MeshPipelineViewLayoutKey,
    ) -> &bevy::pbr::MeshPipelineViewLayout
    where
        Self: Sized;

    /// Bevy: `bevy_pbr::render::mesh::MeshPipelineKey::intersection`.
    ///
    /// Bevy's is a `const fn`; a trait's function cannot be `const` in Rust.
    fn mesh_pipeline_key_intersection(
        this: bevy::pbr::MeshPipelineKey,
        other: bevy::pbr::MeshPipelineKey,
    ) -> bevy::pbr::MeshPipelineKey
    where
        Self: Sized;

    /// Bevy: `bevy_pbr::render::mesh_view_bindings::MeshPipelineViewLayoutKey::bits`.
    ///
    /// Bevy's is a `const fn`; a trait's function cannot be `const` in Rust.
    fn mesh_pipeline_view_layout_key_bits(this: &bevy::pbr::MeshPipelineViewLayoutKey) -> u32
    where
        Self: Sized;

    /// Bevy: `bevy_pbr::render::mesh_view_bindings::MeshPipelineViewLayoutKey::empty`.
    ///
    /// Bevy's is a `const fn`; a trait's function cannot be `const` in Rust.
    fn mesh_pipeline_view_layout_key_empty() -> bevy::pbr::MeshPipelineViewLayoutKey
    where
        Self: Sized;

    /// Bevy: `<MeshPipelineViewLayoutKey as From<Msaa>>::from`.
    fn mesh_pipeline_view_layout_key_from_msaa(
        value: bevy::render::view::Msaa,
    ) -> bevy::pbr::MeshPipelineViewLayoutKey
    where
        Self: Sized;

    /// Bevy: `bevy_mesh::vertex::MeshVertexBufferLayout::attribute_ids`.
    fn mesh_vertex_buffer_layout_attribute_ids(
        this: &bevy::mesh::MeshVertexBufferLayout,
    ) -> &[bevy::mesh::MeshVertexAttributeId]
    where
        Self: Sized;

    /// Bevy: `bevy_mesh::vertex::MeshVertexBufferLayout::contains`.
    fn mesh_vertex_buffer_layout_contains(
        this: &bevy::mesh::MeshVertexBufferLayout,
        attribute_id: impl Into<bevy::mesh::MeshVertexAttributeId>,
    ) -> bool
    where
        Self: Sized;

    /// Bevy: `bevy_mesh::vertex::MeshVertexBufferLayout::get_layout`.
    fn mesh_vertex_buffer_layout_get_layout(
        this: &bevy::mesh::MeshVertexBufferLayout,
        attribute_descriptors: &[bevy::mesh::VertexAttributeDescriptor],
    ) -> Result<bevy::mesh::VertexBufferLayout, bevy::mesh::MissingVertexAttributeError>
    where
        Self: Sized;

    /// Bevy: `bevy_mesh::vertex::MeshVertexBufferLayout::layout`.
    fn mesh_vertex_buffer_layout_layout(
        this: &bevy::mesh::MeshVertexBufferLayout,
    ) -> &bevy::mesh::VertexBufferLayout
    where
        Self: Sized;

    /// Bevy: `bevy_render::view::Msaa::samples`.
    fn msaa_samples(this: &bevy::render::view::Msaa) -> u32
    where
        Self: Sized;

    /// Bevy: `bevy_camera::visibility::Mut<'a, ViewVisibility>::SetViewVisibility::set_visible`.
    fn mut_set_visible<S: ?Sized + bevy::camera::visibility::SetViewVisibility>(this: &mut S)
    where
        Self: Sized;

    /// Bevy: `bevy_render::diagnostic::PassSpanGuard::end (wgpu::ComputePass)`.
    ///
    /// Bevy's `Pass` bound is private to Bevy, so this call has one full definition per pass
    /// type Bevy implements it for (`wgpu::RenderPass`, `wgpu::ComputePass`,
    /// `TrackedRenderPass`).
    fn pass_span_guard_end_compute_pass<
        'p,
        R: bevy::render::diagnostic::RecordDiagnostics + ?Sized,
    >(
        this: bevy::render::diagnostic::PassSpanGuard<'_, R, wgpu::ComputePass<'p>>,
        pass: &mut wgpu::ComputePass<'p>,
    ) where
        Self: Sized;

    /// Bevy: `bevy_render::diagnostic::PassSpanGuard::end (wgpu::RenderPass)`.
    ///
    /// Bevy's `Pass` bound is private to Bevy, so this call has one full definition per pass
    /// type Bevy implements it for (`wgpu::RenderPass`, `wgpu::ComputePass`,
    /// `TrackedRenderPass`).
    fn pass_span_guard_end_render_pass<
        'p,
        R: bevy::render::diagnostic::RecordDiagnostics + ?Sized,
    >(
        this: bevy::render::diagnostic::PassSpanGuard<'_, R, wgpu::RenderPass<'p>>,
        pass: &mut wgpu::RenderPass<'p>,
    ) where
        Self: Sized;

    /// Bevy: `bevy_render::diagnostic::PassSpanGuard::end (bevy::render::render_phase::TrackedRenderPass)`.
    ///
    /// Bevy's `Pass` bound is private to Bevy, so this call has one full definition per pass
    /// type Bevy implements it for (`wgpu::RenderPass`, `wgpu::ComputePass`,
    /// `TrackedRenderPass`).
    fn pass_span_guard_end_tracked_render_pass<
        'p,
        R: bevy::render::diagnostic::RecordDiagnostics + ?Sized,
    >(
        this: bevy::render::diagnostic::PassSpanGuard<
            '_,
            R,
            bevy::render::render_phase::TrackedRenderPass<'p>,
        >,
        pass: &mut bevy::render::render_phase::TrackedRenderPass<'p>,
    ) where
        Self: Sized;

    /// Bevy: `bevy_render::render_phase::PhaseItem::batch_range`.
    fn phase_item_batch_range<S: bevy::render::render_phase::PhaseItem>(
        this: &S,
    ) -> &core::ops::Range<u32>
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::pipeline_cache::PipelineCache::get_bind_group_layout`.
    fn pipeline_cache_get_bind_group_layout(
        this: &bevy::render::render_resource::PipelineCache,
        bind_group_layout_descriptor: &bevy::render::render_resource::BindGroupLayoutDescriptor,
    ) -> bevy::render::render_resource::BindGroupLayout
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::pipeline_cache::PipelineCache::get_compute_pipeline`.
    fn pipeline_cache_get_compute_pipeline(
        this: &bevy::render::render_resource::PipelineCache,
        id: bevy::render::render_resource::CachedComputePipelineId,
    ) -> Option<&bevy::render::render_resource::ComputePipeline>
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::pipeline_cache::PipelineCache::get_render_pipeline`.
    fn pipeline_cache_get_render_pipeline(
        this: &bevy::render::render_resource::PipelineCache,
        id: bevy::render::render_resource::CachedRenderPipelineId,
    ) -> Option<&bevy::render::render_resource::RenderPipeline>
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::pipeline_cache::PipelineCache::get_render_pipeline_descriptor`.
    fn pipeline_cache_get_render_pipeline_descriptor(
        this: &bevy::render::render_resource::PipelineCache,
        id: bevy::render::render_resource::CachedRenderPipelineId,
    ) -> &bevy::render::render_resource::RenderPipelineDescriptor
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::pipeline_cache::PipelineCache::pipelines`.
    fn pipeline_cache_pipelines(
        this: &bevy::render::render_resource::PipelineCache,
    ) -> impl Iterator<Item = &bevy::render::render_resource::CachedPipeline>
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::pipeline_cache::PipelineCache::queue_compute_pipeline`.
    fn pipeline_cache_queue_compute_pipeline(
        this: &bevy::render::render_resource::PipelineCache,
        descriptor: bevy::render::render_resource::ComputePipelineDescriptor,
    ) -> bevy::render::render_resource::CachedComputePipelineId
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::pipeline_cache::PipelineCache::queue_render_pipeline`.
    fn pipeline_cache_queue_render_pipeline(
        this: &bevy::render::render_resource::PipelineCache,
        descriptor: bevy::render::render_resource::RenderPipelineDescriptor,
    ) -> bevy::render::render_resource::CachedRenderPipelineId
    where
        Self: Sized;

    /// wgpu: `wgpu_types::PollType<T>::wait_indefinitely`.
    ///
    /// Bevy's is a `const fn`; a trait's function cannot be `const` in Rust.
    fn poll_type_wait_indefinitely<T>() -> wgpu::wgt::PollType<T>
    where
        Self: Sized;

    /// wgpu: `wgpu::api::queue::Queue::get_timestamp_period`.
    fn queue_get_timestamp_period(this: &wgpu::Queue) -> f32
    where
        Self: Sized;

    /// wgpu: `wgpu::api::queue::Queue::submit`.
    fn queue_submit<I: IntoIterator<Item = wgpu::CommandBuffer>>(
        this: &wgpu::Queue,
        command_buffers: I,
    ) -> wgpu::SubmissionIndex
    where
        Self: Sized;

    /// wgpu: `wgpu::api::queue::Queue::write_buffer`.
    fn queue_write_buffer(
        this: &wgpu::Queue,
        buffer: &wgpu::Buffer,
        offset: wgpu::BufferAddress,
        data: &[u8],
    ) where
        Self: Sized;

    /// wgpu: `wgpu::api::queue::Queue::write_texture`.
    fn queue_write_texture(
        this: &wgpu::Queue,
        texture: wgpu::TexelCopyTextureInfo<'_>,
        data: &[u8],
        data_layout: wgpu::TexelCopyBufferLayout,
        size: wgpu::Extent3d,
    ) where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::buffer_vec::RawBufferVec<T>::buffer`.
    fn raw_buffer_vec_buffer<T: bytemuck::NoUninit>(
        this: &bevy::render::render_resource::RawBufferVec<T>,
    ) -> Option<&bevy::render::render_resource::Buffer>
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::buffer_vec::RawBufferVec<T>::clear`.
    fn raw_buffer_vec_clear<T: bytemuck::NoUninit>(
        this: &mut bevy::render::render_resource::RawBufferVec<T>,
    ) where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::buffer_vec::RawBufferVec<T>::is_empty`.
    fn raw_buffer_vec_is_empty<T: bytemuck::NoUninit>(
        this: &bevy::render::render_resource::RawBufferVec<T>,
    ) -> bool
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::buffer_vec::RawBufferVec<T>::len`.
    fn raw_buffer_vec_len<T: bytemuck::NoUninit>(
        this: &bevy::render::render_resource::RawBufferVec<T>,
    ) -> usize
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::buffer_vec::RawBufferVec<T>::new`.
    ///
    /// Bevy's is a `const fn`; a trait's function cannot be `const` in Rust.
    fn raw_buffer_vec_new<T: bytemuck::NoUninit>(
        buffer_usage: wgpu::BufferUsages,
    ) -> bevy::render::render_resource::RawBufferVec<T>
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::buffer_vec::RawBufferVec<T>::push`.
    fn raw_buffer_vec_push<T: bytemuck::NoUninit>(
        this: &mut bevy::render::render_resource::RawBufferVec<T>,
        value: T,
    ) -> usize
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::buffer_vec::RawBufferVec<T>::values_mut`.
    fn raw_buffer_vec_values_mut<T: bytemuck::NoUninit>(
        this: &mut bevy::render::render_resource::RawBufferVec<T>,
    ) -> &mut Vec<T>
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::buffer_vec::RawBufferVec<T>::write_buffer`.
    fn raw_buffer_vec_write_buffer<T: bytemuck::NoUninit>(
        this: &mut bevy::render::render_resource::RawBufferVec<T>,
        device: &bevy::render::renderer::RenderDevice,
        queue: &bevy::render::renderer::RenderQueue,
    ) where
        Self: Sized;

    /// Bevy: `bevy_render::diagnostic::RecordDiagnostics::pass_span (wgpu::ComputePass)`.
    ///
    /// Bevy's `Pass` bound is private to Bevy, so this call has one full definition per pass
    /// type Bevy implements it for (`wgpu::RenderPass`, `wgpu::ComputePass`,
    /// `TrackedRenderPass`).
    fn record_diagnostics_pass_span_compute_pass<
        'a,
        'p,
        S: bevy::render::diagnostic::RecordDiagnostics,
        N: Into<std::borrow::Cow<'static, str>>,
    >(
        this: &'a S,
        pass: &mut wgpu::ComputePass<'p>,
        name: N,
    ) -> bevy::render::diagnostic::PassSpanGuard<'a, S, wgpu::ComputePass<'p>>
    where
        Self: Sized;

    /// Bevy: `bevy_render::diagnostic::RecordDiagnostics::pass_span (wgpu::RenderPass)`.
    ///
    /// Bevy's `Pass` bound is private to Bevy, so this call has one full definition per pass
    /// type Bevy implements it for (`wgpu::RenderPass`, `wgpu::ComputePass`,
    /// `TrackedRenderPass`).
    fn record_diagnostics_pass_span_render_pass<
        'a,
        'p,
        S: bevy::render::diagnostic::RecordDiagnostics,
        N: Into<std::borrow::Cow<'static, str>>,
    >(
        this: &'a S,
        pass: &mut wgpu::RenderPass<'p>,
        name: N,
    ) -> bevy::render::diagnostic::PassSpanGuard<'a, S, wgpu::RenderPass<'p>>
    where
        Self: Sized;

    /// Bevy: `bevy_render::diagnostic::RecordDiagnostics::pass_span (bevy::render::render_phase::TrackedRenderPass)`.
    ///
    /// Bevy's `Pass` bound is private to Bevy, so this call has one full definition per pass
    /// type Bevy implements it for (`wgpu::RenderPass`, `wgpu::ComputePass`,
    /// `TrackedRenderPass`).
    fn record_diagnostics_pass_span_tracked_render_pass<
        'a,
        'p,
        S: bevy::render::diagnostic::RecordDiagnostics,
        N: Into<std::borrow::Cow<'static, str>>,
    >(
        this: &'a S,
        pass: &mut bevy::render::render_phase::TrackedRenderPass<'p>,
        name: N,
    ) -> bevy::render::diagnostic::PassSpanGuard<
        'a,
        S,
        bevy::render::render_phase::TrackedRenderPass<'p>,
    >
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_asset::RenderAssetBytesPerFrame::new`.
    fn render_asset_bytes_per_frame_new(
        max_bytes: usize,
    ) -> bevy::render::render_asset::RenderAssetBytesPerFrame
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_asset::RenderAssets<A>::get`.
    fn render_assets_get<A: bevy::render::render_asset::RenderAsset>(
        this: &bevy::render::render_asset::RenderAssets<A>,
        id: impl Into<bevy::asset::AssetId<A::SourceAsset>>,
    ) -> Option<&A>
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_asset::RenderAssets<A>::get_mut`.
    fn render_assets_get_mut<A: bevy::render::render_asset::RenderAsset>(
        this: &mut bevy::render::render_asset::RenderAssets<A>,
        id: impl Into<bevy::asset::AssetId<A::SourceAsset>>,
    ) -> Option<&mut A>
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_phase::RenderBin::entities`.
    fn render_bin_entities(
        this: &bevy::render::render_phase::RenderBin,
    ) -> &indexmap::IndexMap<
        bevy::render::sync_world::MainEntity,
        bevy::render::render_phase::InputUniformIndex,
        bevy::ecs::entity::EntityHash,
    >
    where
        Self: Sized;

    /// Bevy: `bevy_render::renderer::RenderContext<'w>::add_command_buffer_generation_task`.
    fn render_context_add_command_buffer_generation_task<'w>(
        this: &mut bevy::render::renderer::RenderContext<'w>,
        #[cfg(not(all(target_arch = "wasm32", target_feature = "atomics")))]
        task: impl FnOnce(bevy::render::renderer::RenderDevice) -> wgpu::CommandBuffer
            + 'w
            + Send,
        #[cfg(all(target_arch = "wasm32", target_feature = "atomics"))]
        task: impl FnOnce(bevy::render::renderer::RenderDevice) -> wgpu::CommandBuffer + 'w,
    ) where
        Self: Sized;

    /// Bevy: `bevy_render::renderer::RenderContext<'w>::begin_tracked_render_pass`.
    fn render_context_begin_tracked_render_pass<'w, 'a>(
        this: &'a mut bevy::render::renderer::RenderContext<'w>,
        descriptor: wgpu::RenderPassDescriptor<'_>,
    ) -> bevy::render::render_phase::TrackedRenderPass<'a>
    where
        Self: Sized;

    /// Bevy: `bevy_render::renderer::RenderContext<'w>::command_encoder`.
    fn render_context_command_encoder<'this, 'w>(
        this: &'this mut bevy::render::renderer::RenderContext<'w>,
    ) -> &'this mut wgpu::CommandEncoder
    where
        Self: Sized;

    /// Bevy: `bevy_render::renderer::RenderContext<'w>::diagnostic_recorder`.
    fn render_context_diagnostic_recorder<'w>(
        this: &bevy::render::renderer::RenderContext<'w>,
    ) -> impl bevy::render::diagnostic::RecordDiagnostics + use<Self>
    where
        Self: Sized;

    /// Bevy: `bevy_render::renderer::RenderContext<'w>::render_device`.
    fn render_context_render_device<'this, 'w>(
        this: &'this bevy::render::renderer::RenderContext<'w>,
    ) -> &'this bevy::render::renderer::RenderDevice
    where
        Self: Sized;

    /// Bevy: `bevy_render::renderer::render_device::RenderDevice::align_copy_bytes_per_row`.
    ///
    /// Bevy's is a `const fn`; a trait's function cannot be `const` in Rust.
    fn render_device_align_copy_bytes_per_row(row_bytes: usize) -> usize
    where
        Self: Sized;

    /// Bevy: `bevy_render::renderer::render_device::RenderDevice::create_bind_group`.
    fn render_device_create_bind_group<'a>(
        this: &bevy::render::renderer::RenderDevice,
        label: impl Into<wgpu::Label<'a>>,
        layout: &'a bevy::render::render_resource::BindGroupLayout,
        entries: &'a [wgpu::BindGroupEntry<'a>],
    ) -> bevy::render::render_resource::BindGroup
    where
        Self: Sized;

    /// Bevy: `bevy_render::renderer::render_device::RenderDevice::create_buffer`.
    fn render_device_create_buffer(
        this: &bevy::render::renderer::RenderDevice,
        desc: &wgpu::BufferDescriptor,
    ) -> bevy::render::render_resource::Buffer
    where
        Self: Sized;

    /// Bevy: `bevy_render::renderer::render_device::RenderDevice::create_buffer_with_data`.
    fn render_device_create_buffer_with_data(
        this: &bevy::render::renderer::RenderDevice,
        desc: &wgpu::util::BufferInitDescriptor,
    ) -> bevy::render::render_resource::Buffer
    where
        Self: Sized;

    /// Bevy: `bevy_render::renderer::render_device::RenderDevice::create_command_encoder`.
    fn render_device_create_command_encoder(
        this: &bevy::render::renderer::RenderDevice,
        desc: &wgpu::CommandEncoderDescriptor,
    ) -> wgpu::CommandEncoder
    where
        Self: Sized;

    /// Bevy: `bevy_render::renderer::render_device::RenderDevice::create_sampler`.
    fn render_device_create_sampler(
        this: &bevy::render::renderer::RenderDevice,
        desc: &wgpu::SamplerDescriptor,
    ) -> bevy::render::render_resource::Sampler
    where
        Self: Sized;

    /// Bevy: `bevy_render::renderer::render_device::RenderDevice::create_texture`.
    fn render_device_create_texture(
        this: &bevy::render::renderer::RenderDevice,
        desc: &wgpu::TextureDescriptor,
    ) -> bevy::render::render_resource::Texture
    where
        Self: Sized;

    /// Bevy: `bevy_render::renderer::render_device::RenderDevice::create_texture_with_data`.
    fn render_device_create_texture_with_data(
        this: &bevy::render::renderer::RenderDevice,
        render_queue: &bevy::render::renderer::RenderQueue,
        desc: &wgpu::TextureDescriptor,
        order: wgpu::util::TextureDataOrder,
        data: &[u8],
    ) -> bevy::render::render_resource::Texture
    where
        Self: Sized;

    /// Bevy: `bevy_render::renderer::render_device::RenderDevice::features`.
    fn render_device_features(this: &bevy::render::renderer::RenderDevice) -> wgpu::Features
    where
        Self: Sized;

    /// Bevy: `bevy_render::renderer::render_device::RenderDevice::limits`.
    fn render_device_limits(this: &bevy::render::renderer::RenderDevice) -> wgpu::Limits
    where
        Self: Sized;

    /// Bevy: `bevy_render::renderer::render_device::RenderDevice::poll`.
    fn render_device_poll(
        this: &bevy::render::renderer::RenderDevice,
        maintain: wgpu::PollType,
    ) -> Result<wgpu::PollStatus, wgpu::PollError>
    where
        Self: Sized;

    /// Bevy: `bevy_render::renderer::render_device::RenderDevice::wgpu_device`.
    fn render_device_wgpu_device(this: &bevy::render::renderer::RenderDevice) -> &wgpu::Device
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_graph::graph::RenderGraph::add_node`.
    fn render_graph_add_node<T>(
        this: &mut bevy::render::render_graph::RenderGraph,
        label: impl bevy::render::render_graph::RenderLabel,
        node: T,
    ) where
        Self: Sized,
        T: bevy::render::render_graph::Node;

    /// Bevy: `bevy_render::render_graph::graph::RenderGraph::add_node_edge`.
    fn render_graph_add_node_edge(
        this: &mut bevy::render::render_graph::RenderGraph,
        output_node: impl bevy::render::render_graph::RenderLabel,
        input_node: impl bevy::render::render_graph::RenderLabel,
    ) where
        Self: Sized;

    /// Bevy: `bevy_render::render_graph::context::RenderGraphContext<'a>::view_entity`.
    fn render_graph_context_view_entity<'a>(
        this: &bevy::render::render_graph::RenderGraphContext<'a>,
    ) -> bevy::ecs::entity::Entity
    where
        Self: Sized;

    /// wgpu: `wgpu::api::render_pass::RenderPass<'_>::draw`.
    fn render_pass_draw(
        this: &mut wgpu::RenderPass<'_>,
        vertices: core::ops::Range<u32>,
        instances: core::ops::Range<u32>,
    ) where
        Self: Sized;

    /// wgpu: `wgpu::api::render_pass::RenderPass<'_>::set_bind_group`.
    fn render_pass_set_bind_group<'a, BG>(
        this: &mut wgpu::RenderPass<'_>,
        index: u32,
        bind_group: BG,
        offsets: &[wgpu::DynamicOffset],
    ) where
        Self: Sized,
        Option<&'a wgpu::BindGroup>: From<BG>;

    /// wgpu: `wgpu::api::render_pass::RenderPass<'_>::set_pipeline`.
    fn render_pass_set_pipeline(this: &mut wgpu::RenderPass<'_>, pipeline: &wgpu::RenderPipeline)
    where
        Self: Sized;

    /// wgpu: `wgpu::api::render_pass::RenderPass<'_>::set_scissor_rect`.
    fn render_pass_set_scissor_rect(
        this: &mut wgpu::RenderPass<'_>,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    ) where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::bind_group_layout_entries::binding_types::sampler`.
    fn sampler(
        sampler_binding_type: wgpu::SamplerBindingType,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::texture::Sampler::id`.
    fn sampler_id(
        this: &bevy::render::render_resource::Sampler,
    ) -> bevy::render::render_resource::SamplerId
    where
        Self: Sized;

    /// Bevy: `bevy_render::view::window::screenshot::save_to_disk`.
    fn save_to_disk(
        path: impl AsRef<std::path::Path>,
    ) -> impl FnMut(bevy::ecs::observer::On<bevy::render::view::screenshot::ScreenshotCaptured>)
    where
        Self: Sized;

    /// Bevy: `bevy_render::view::window::screenshot::Screenshot::image`.
    fn screenshot_image(
        image: bevy::asset::Handle<bevy::image::Image>,
    ) -> bevy::render::view::screenshot::Screenshot
    where
        Self: Sized;

    /// Bevy: `bevy_render::view::window::screenshot::Screenshot::primary_window`.
    fn screenshot_primary_window() -> bevy::render::view::screenshot::Screenshot
    where
        Self: Sized;

    /// Bevy: `<ShaderDefVal as From<&str>>::from`.
    fn shader_def_val_from_str(value: &str) -> bevy::shader::ShaderDefVal
    where
        Self: Sized;

    /// Bevy: `bevy_shader::shader::Shader::from_wgsl`.
    fn shader_from_wgsl(
        source: impl Into<std::borrow::Cow<'static, str>>,
        path: impl Into<String>,
    ) -> bevy::shader::Shader
    where
        Self: Sized;

    /// wgpu: `wgpu_types::ShaderStages::contains`.
    ///
    /// Bevy's is a `const fn`; a trait's function cannot be `const` in Rust.
    fn shader_stages_contains(this: &wgpu::ShaderStages, other: wgpu::ShaderStages) -> bool
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_phase::SortedRenderPhase<I>::add`.
    fn sorted_render_phase_add<I>(
        this: &mut bevy::render::render_phase::SortedRenderPhase<I>,
        item: I,
    ) where
        Self: Sized,
        I: bevy::render::render_phase::SortedPhaseItem;

    /// Bevy: `bevy_render::render_phase::SortedRenderPhase<I>::render`.
    fn sorted_render_phase_render<'w, I>(
        this: &bevy::render::render_phase::SortedRenderPhase<I>,
        render_pass: &mut bevy::render::render_phase::TrackedRenderPass<'w>,
        world: &'w bevy::ecs::world::World,
        view: bevy::ecs::entity::Entity,
    ) -> Result<(), bevy::render::render_phase::DrawError>
    where
        Self: Sized,
        I: bevy::render::render_phase::SortedPhaseItem;

    /// Bevy: `bevy_render::render_resource::pipeline_specializer::SpecializedRenderPipelines<S>::specialize`.
    fn specialized_render_pipelines_specialize<
        S: bevy::render::render_resource::SpecializedRenderPipeline,
    >(
        this: &mut bevy::render::render_resource::SpecializedRenderPipelines<S>,
        cache: &bevy::render::render_resource::PipelineCache,
        pipeline_specializer: &S,
        key: S::Key,
    ) -> bevy::render::render_resource::CachedRenderPipelineId
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::bind_group_layout_entries::binding_types::storage_buffer_read_only_sized`.
    fn storage_buffer_read_only_sized(
        has_dynamic_offset: bool,
        min_binding_size: Option<core::num::NonZero<u64>>,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::bind_group_layout_entries::binding_types::storage_buffer_sized`.
    fn storage_buffer_sized(
        has_dynamic_offset: bool,
        min_binding_size: Option<core::num::NonZero<u64>>,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_phase::draw::SubApp::AddRenderCommand::add_render_command`.
    fn sub_app_add_render_command<
        S: ?Sized + bevy::render::render_phase::AddRenderCommand,
        P: bevy::render::render_phase::PhaseItem,
        C: bevy::render::render_phase::RenderCommand<P> + Send + Sync + 'static,
    >(
        this: &mut S,
    ) -> &mut S
    where
        Self: Sized,
        C::Param: bevy::ecs::system::ReadOnlySystemParam;

    /// Bevy: `bevy_render::render_graph::app::SubApp::RenderGraphExt::add_render_graph_edge`.
    fn sub_app_add_render_graph_edge<S: ?Sized + bevy::render::render_graph::RenderGraphExt>(
        this: &mut S,
        sub_graph: impl bevy::render::render_graph::RenderSubGraph,
        output_node: impl bevy::render::render_graph::RenderLabel,
        input_node: impl bevy::render::render_graph::RenderLabel,
    ) -> &mut S
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_graph::app::SubApp::RenderGraphExt::add_render_graph_edges`.
    fn sub_app_add_render_graph_edges<
        S: ?Sized + bevy::render::render_graph::RenderGraphExt,
        const N: usize,
    >(
        this: &mut S,
        sub_graph: impl bevy::render::render_graph::RenderSubGraph,
        edges: impl bevy::render::render_graph::IntoRenderNodeArray<N>,
    ) -> &mut S
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_graph::app::SubApp::RenderGraphExt::add_render_graph_node`.
    fn sub_app_add_render_graph_node<
        S: ?Sized + bevy::render::render_graph::RenderGraphExt,
        T: bevy::render::render_graph::Node + bevy::ecs::world::FromWorld,
    >(
        this: &mut S,
        sub_graph: impl bevy::render::render_graph::RenderSubGraph,
        node_label: impl bevy::render::render_graph::RenderLabel,
    ) -> &mut S
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::bind_group_layout_entries::binding_types::texture_2d`.
    fn texture_2d(
        sample_type: wgpu::TextureSampleType,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::bind_group_layout_entries::binding_types::texture_2d_array`.
    fn texture_2d_array(
        sample_type: wgpu::TextureSampleType,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::bind_group_layout_entries::binding_types::texture_3d`.
    fn texture_3d(
        sample_type: wgpu::TextureSampleType,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized;

    /// wgpu: `wgpu::api::texture::Texture::as_image_copy`.
    fn texture_as_image_copy<'this>(
        this: &'this wgpu::Texture,
    ) -> wgpu::TexelCopyTextureInfo<'this>
    where
        Self: Sized;

    /// Bevy: `bevy_render::texture::texture_cache::TextureCache::get`.
    fn texture_cache_get(
        this: &mut bevy::render::texture::TextureCache,
        render_device: &bevy::render::renderer::RenderDevice,
        descriptor: wgpu::TextureDescriptor<'static>,
    ) -> bevy::render::texture::CachedTexture
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::texture::Texture::create_view`.
    fn texture_create_view_texture(
        this: &bevy::render::render_resource::Texture,
        desc: &wgpu::TextureViewDescriptor,
    ) -> bevy::render::render_resource::TextureView
    where
        Self: Sized;

    /// wgpu: `wgpu::api::texture::Texture::create_view`.
    fn texture_create_view_wgpu(
        this: &wgpu::Texture,
        desc: &wgpu::TextureViewDescriptor<'_>,
    ) -> wgpu::TextureView
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::bind_group_layout_entries::binding_types::texture_cube`.
    fn texture_cube(
        sample_type: wgpu::TextureSampleType,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::bind_group_layout_entries::binding_types::texture_cube_array`.
    fn texture_cube_array(
        sample_type: wgpu::TextureSampleType,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::bind_group_layout_entries::binding_types::texture_depth_2d`.
    fn texture_depth_2d() -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::bind_group_layout_entries::binding_types::texture_depth_2d_multisampled`.
    fn texture_depth_2d_multisampled() -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized;

    /// wgpu: `wgpu::api::texture::Texture::format`.
    fn texture_format(this: &wgpu::Texture) -> wgpu::TextureFormat
    where
        Self: Sized;

    /// Bevy: `bevy_image::image::TextureFormat::BevyDefault::bevy_default`.
    fn texture_format_bevy_default<S: bevy::image::BevyDefault>() -> S
    where
        Self: Sized;

    /// wgpu: `wgpu_types::TextureFormat::block_copy_size`.
    fn texture_format_block_copy_size(
        this: &wgpu::TextureFormat,
        aspect: Option<wgpu::TextureAspect>,
    ) -> Option<u32>
    where
        Self: Sized;

    /// wgpu: `wgpu_types::TextureFormat::block_dimensions`.
    fn texture_format_block_dimensions(this: &wgpu::TextureFormat) -> (u32, u32)
    where
        Self: Sized;

    /// wgpu: `wgpu_types::TextureFormatFeatureFlags::sample_count_supported`.
    fn texture_format_feature_flags_sample_count_supported(
        this: &wgpu::TextureFormatFeatureFlags,
        count: u32,
    ) -> bool
    where
        Self: Sized;

    /// Bevy: `bevy_image::image::TextureFormat::TextureFormatPixelInfo::pixel_size`.
    fn texture_format_pixel_size<S: ?Sized + bevy::image::TextureFormatPixelInfo>(
        this: &S,
    ) -> Result<usize, bevy::image::TextureAccessError>
    where
        Self: Sized;

    /// wgpu: `wgpu::api::texture::Texture::height`.
    fn texture_height(this: &wgpu::Texture) -> u32
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::texture::Texture::id`.
    fn texture_id(
        this: &bevy::render::render_resource::Texture,
    ) -> bevy::render::render_resource::TextureId
    where
        Self: Sized;

    /// wgpu: `wgpu::api::texture::Texture::mip_level_count`.
    fn texture_mip_level_count(this: &wgpu::Texture) -> u32
    where
        Self: Sized;

    /// wgpu: `wgpu::api::texture::Texture::sample_count`.
    fn texture_sample_count(this: &wgpu::Texture) -> u32
    where
        Self: Sized;

    /// wgpu: `wgpu::api::texture::Texture::size`.
    fn texture_size(this: &wgpu::Texture) -> wgpu::Extent3d
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::bind_group_layout_entries::binding_types::texture_storage_2d`.
    fn texture_storage_2d(
        format: wgpu::TextureFormat,
        access: wgpu::StorageTextureAccess,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::bind_group_layout_entries::binding_types::texture_storage_2d_array`.
    fn texture_storage_2d_array(
        format: wgpu::TextureFormat,
        access: wgpu::StorageTextureAccess,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::bind_group_layout_entries::binding_types::texture_storage_3d`.
    fn texture_storage_3d(
        format: wgpu::TextureFormat,
        access: wgpu::StorageTextureAccess,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized;

    /// wgpu: `wgpu::api::texture::Texture::usage`.
    fn texture_usage(this: &wgpu::Texture) -> wgpu::TextureUsages
    where
        Self: Sized;

    /// wgpu: `wgpu_types::TextureUsages::bits`.
    ///
    /// Bevy's is a `const fn`; a trait's function cannot be `const` in Rust.
    fn texture_usages_bits(this: &wgpu::TextureUsages) -> u32
    where
        Self: Sized;

    /// wgpu: `wgpu_types::TextureUsages::contains`.
    ///
    /// Bevy's is a `const fn`; a trait's function cannot be `const` in Rust.
    fn texture_usages_contains(this: &wgpu::TextureUsages, other: wgpu::TextureUsages) -> bool
    where
        Self: Sized;

    /// Bevy: `<TextureUsages as From<Camera3dDepthTextureUsage>>::from`.
    fn texture_usages_from_camera3d_depth_texture_usage(
        value: bevy::camera::Camera3dDepthTextureUsage,
    ) -> wgpu::TextureUsages
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::texture::TextureView::id`.
    fn texture_view_id(
        this: &bevy::render::render_resource::TextureView,
    ) -> bevy::render::render_resource::TextureViewId
    where
        Self: Sized;

    /// wgpu: `wgpu::api::texture::Texture::width`.
    fn texture_width(this: &wgpu::Texture) -> u32
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_phase::draw_state::TrackedRenderPass<'a>::draw`.
    fn tracked_render_pass_draw<'a>(
        this: &mut bevy::render::render_phase::TrackedRenderPass<'a>,
        vertices: core::ops::Range<u32>,
        instances: core::ops::Range<u32>,
    ) where
        Self: Sized;

    /// Bevy: `bevy_render::render_phase::draw_state::TrackedRenderPass<'a>::draw_indexed`.
    fn tracked_render_pass_draw_indexed<'a>(
        this: &mut bevy::render::render_phase::TrackedRenderPass<'a>,
        indices: core::ops::Range<u32>,
        base_vertex: i32,
        instances: core::ops::Range<u32>,
    ) where
        Self: Sized;

    /// Bevy: `bevy_render::render_phase::draw_state::TrackedRenderPass<'a>::new`.
    fn tracked_render_pass_new<'a>(
        device: &bevy::render::renderer::RenderDevice,
        pass: wgpu::RenderPass<'a>,
    ) -> bevy::render::render_phase::TrackedRenderPass<'a>
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_phase::draw_state::TrackedRenderPass<'a>::set_bind_group`.
    fn tracked_render_pass_set_bind_group<'a>(
        this: &mut bevy::render::render_phase::TrackedRenderPass<'a>,
        index: usize,
        bind_group: &'a bevy::render::render_resource::BindGroup,
        dynamic_uniform_indices: &[u32],
    ) where
        Self: Sized;

    /// Bevy: `bevy_render::render_phase::draw_state::TrackedRenderPass<'a>::set_camera_viewport`.
    fn tracked_render_pass_set_camera_viewport<'a>(
        this: &mut bevy::render::render_phase::TrackedRenderPass<'a>,
        viewport: &bevy::camera::Viewport,
    ) where
        Self: Sized;

    /// Bevy: `bevy_render::render_phase::draw_state::TrackedRenderPass<'a>::set_index_buffer`.
    fn tracked_render_pass_set_index_buffer<'a>(
        this: &mut bevy::render::render_phase::TrackedRenderPass<'a>,
        buffer_slice: bevy::render::render_resource::BufferSlice<'a>,
        index_format: wgpu::IndexFormat,
    ) where
        Self: Sized;

    /// Bevy: `bevy_render::render_phase::draw_state::TrackedRenderPass<'a>::set_render_pipeline`.
    fn tracked_render_pass_set_render_pipeline<'a>(
        this: &mut bevy::render::render_phase::TrackedRenderPass<'a>,
        pipeline: &'a bevy::render::render_resource::RenderPipeline,
    ) where
        Self: Sized;

    /// Bevy: `bevy_render::render_phase::draw_state::TrackedRenderPass<'a>::set_scissor_rect`.
    fn tracked_render_pass_set_scissor_rect<'a>(
        this: &mut bevy::render::render_phase::TrackedRenderPass<'a>,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    ) where
        Self: Sized;

    /// Bevy: `bevy_render::render_phase::draw_state::TrackedRenderPass<'a>::set_vertex_buffer`.
    fn tracked_render_pass_set_vertex_buffer<'a>(
        this: &mut bevy::render::render_phase::TrackedRenderPass<'a>,
        slot_index: usize,
        buffer_slice: bevy::render::render_resource::BufferSlice<'a>,
    ) where
        Self: Sized;

    /// Bevy: `bevy_render::render_phase::draw_state::TrackedRenderPass<'a>::set_viewport`.
    fn tracked_render_pass_set_viewport<'a>(
        this: &mut bevy::render::render_phase::TrackedRenderPass<'a>,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        min_depth: f32,
        max_depth: f32,
    ) where
        Self: Sized;

    /// Bevy: `bevy_image::image::UVec2::ToExtents::to_extents`.
    fn u_vec2_to_extents<S: bevy::image::ToExtents>(this: S) -> wgpu::Extent3d
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::bind_group_layout_entries::binding_types::uniform_buffer`.
    fn uniform_buffer<T: bevy::render::render_resource::ShaderType>(
        has_dynamic_offset: bool,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::uniform_buffer::UniformBuffer<T>::binding`.
    fn uniform_buffer_binding<
        'this,
        T: bevy::render::render_resource::ShaderType
            + bevy::render::render_resource::encase::internal::WriteInto,
    >(
        this: &'this bevy::render::render_resource::UniformBuffer<T>,
    ) -> Option<wgpu::BindingResource<'this>>
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::uniform_buffer::UniformBuffer<T>::buffer`.
    fn uniform_buffer_buffer<
        T: bevy::render::render_resource::ShaderType
            + bevy::render::render_resource::encase::internal::WriteInto,
    >(
        this: &bevy::render::render_resource::UniformBuffer<T>,
    ) -> Option<&bevy::render::render_resource::Buffer>
    where
        Self: Sized;

    /// Bevy: `<UniformBuffer<T> as From<T>>::from`.
    fn uniform_buffer_from<T: bevy::render::render_resource::ShaderType>(
        value: T,
    ) -> bevy::render::render_resource::UniformBuffer<T>
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::uniform_buffer::UniformBuffer<T>::get`.
    fn uniform_buffer_get<
        T: bevy::render::render_resource::ShaderType
            + bevy::render::render_resource::encase::internal::WriteInto,
    >(
        this: &bevy::render::render_resource::UniformBuffer<T>,
    ) -> &T
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::uniform_buffer::UniformBuffer<T>::set`.
    fn uniform_buffer_set<
        T: bevy::render::render_resource::ShaderType
            + bevy::render::render_resource::encase::internal::WriteInto,
    >(
        this: &mut bevy::render::render_resource::UniformBuffer<T>,
        value: T,
    ) where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::bind_group_layout_entries::binding_types::uniform_buffer_sized`.
    fn uniform_buffer_sized(
        has_dynamic_offset: bool,
        min_binding_size: Option<core::num::NonZero<u64>>,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_resource::uniform_buffer::UniformBuffer<T>::write_buffer`.
    fn uniform_buffer_write_buffer<
        T: bevy::render::render_resource::ShaderType
            + bevy::render::render_resource::encase::internal::WriteInto,
    >(
        this: &mut bevy::render::render_resource::UniformBuffer<T>,
        device: &bevy::render::renderer::RenderDevice,
        queue: &bevy::render::renderer::RenderQueue,
    ) where
        Self: Sized;

    #[cfg(feature = "shader-check")]
    /// naga: `naga::arena::unique_arena::UniqueArena<T>::iter`.
    fn unique_arena_iter<T: Eq + core::hash::Hash>(
        this: &naga::UniqueArena<T>,
    ) -> impl DoubleEndedIterator<Item = (naga::Handle<T>, &T)> + ExactSizeIterator
    where
        Self: Sized;

    #[cfg(feature = "shader-check")]
    /// naga: `naga::valid::ValidationFlags::all`.
    ///
    /// Bevy's is a `const fn`; a trait's function cannot be `const` in Rust.
    fn validation_flags_all() -> naga::valid::ValidationFlags
    where
        Self: Sized;

    #[cfg(feature = "shader-check")]
    /// naga: `naga::valid::Validator::new`.
    fn validator_new(
        flags: naga::valid::ValidationFlags,
        capabilities: naga::valid::Capabilities,
    ) -> naga::valid::Validator
    where
        Self: Sized;

    #[cfg(feature = "shader-check")]
    /// naga: `naga::valid::Validator::validate`.
    #[allow(clippy::result_large_err, reason = "the library's own error type")]
    fn validator_validate(
        this: &mut naga::valid::Validator,
        module: &naga::Module,
    ) -> Result<naga::valid::ModuleInfo, naga::WithSpan<naga::valid::ValidationError>>
    where
        Self: Sized;

    /// Bevy: `bevy_mesh::vertex::VertexBufferLayout::from_vertex_formats`.
    fn vertex_buffer_layout_from_vertex_formats<T: IntoIterator<Item = wgpu::VertexFormat>>(
        step_mode: wgpu::VertexStepMode,
        vertex_formats: T,
    ) -> bevy::mesh::VertexBufferLayout
    where
        Self: Sized;

    /// Bevy: `bevy_render::view::ViewDepthTexture::get_attachment`.
    fn view_depth_texture_get_attachment<'this>(
        this: &'this bevy::render::view::ViewDepthTexture,
        store: wgpu::StoreOp,
    ) -> wgpu::RenderPassDepthStencilAttachment<'this>
    where
        Self: Sized;

    /// Bevy: `bevy_render::view::ViewDepthTexture::view`.
    fn view_depth_texture_view(
        this: &bevy::render::view::ViewDepthTexture,
    ) -> &bevy::render::render_resource::TextureView
    where
        Self: Sized;

    /// Bevy: `bevy_render::render_phase::rangefinder::ViewRangefinder3d::distance`.
    fn view_rangefinder3d_distance(
        this: &bevy::render::render_phase::ViewRangefinder3d,
        position: &bevy::math::Vec3,
    ) -> f32
    where
        Self: Sized;

    /// Bevy: `bevy_render::view::ViewTarget::get_color_attachment`.
    fn view_target_get_color_attachment<'this>(
        this: &'this bevy::render::view::ViewTarget,
    ) -> wgpu::RenderPassColorAttachment<'this>
    where
        Self: Sized;

    /// Bevy: `bevy_render::view::ViewTarget::main_texture`.
    fn view_target_main_texture(
        this: &bevy::render::view::ViewTarget,
    ) -> &bevy::render::render_resource::Texture
    where
        Self: Sized;

    /// Bevy: `bevy_render::view::ViewTarget::main_texture_format`.
    fn view_target_main_texture_format(
        this: &bevy::render::view::ViewTarget,
    ) -> wgpu::TextureFormat
    where
        Self: Sized;

    /// Bevy: `bevy_render::view::ViewTarget::main_texture_view`.
    fn view_target_main_texture_view(
        this: &bevy::render::view::ViewTarget,
    ) -> &bevy::render::render_resource::TextureView
    where
        Self: Sized;

    /// Bevy: `bevy_render::view::ViewTarget::out_texture_color_attachment`.
    fn view_target_out_texture_color_attachment<'this>(
        this: &'this bevy::render::view::ViewTarget,
        clear_color: Option<bevy::color::LinearRgba>,
    ) -> wgpu::RenderPassColorAttachment<'this>
    where
        Self: Sized;

    /// Bevy: `bevy_render::view::ViewTarget::out_texture_view_format`.
    fn view_target_out_texture_view_format(
        this: &bevy::render::view::ViewTarget,
    ) -> wgpu::TextureFormat
    where
        Self: Sized;

    /// Bevy: `bevy_render::view::ViewTarget::post_process_write`.
    fn view_target_post_process_write<'this>(
        this: &'this bevy::render::view::ViewTarget,
    ) -> bevy::render::view::PostProcessWrite<'this>
    where
        Self: Sized;

    /// Bevy: `bevy_camera::visibility::ViewVisibility::get`.
    fn view_visibility_get(this: bevy::camera::visibility::ViewVisibility) -> bool
    where
        Self: Sized;

    /// Bevy: `bevy_camera::visibility::VisibleEntities::len`.
    fn visible_entities_len(
        this: &bevy::camera::visibility::VisibleEntities,
        type_id: core::any::TypeId,
    ) -> usize
    where
        Self: Sized;
}

/// How many calls of each kind went through a [`Counting`] renderer since it was made. The numbers
/// wrap around past their largest value; compare them only for equality.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CallCounts {
    /// Calls to [`Renderer::submit_sky`].
    pub submit_sky: u64,
    /// Calls to [`Renderer::submit_light`].
    pub submit_light: u64,
    /// Calls to [`Renderer::submit_view`].
    pub submit_view: u64,
    /// Calls to [`Renderer::submit_weather`].
    pub submit_weather: u64,
    /// Calls to [`Renderer::create_mesh`].
    pub create_mesh: u64,
    /// Calls to [`Renderer::create_texture`].
    pub create_texture: u64,
    /// Calls to [`Renderer::create_material`].
    pub create_material: u64,
    /// Calls to [`Renderer::create_instance`].
    pub create_instance: u64,
    /// Calls to [`Renderer::update_instance`].
    pub update_instance: u64,
    /// Calls to [`Renderer::release_mesh`].
    pub release_mesh: u64,
    /// Calls to [`Renderer::release_texture`].
    pub release_texture: u64,
    /// Calls to [`Renderer::release_material`].
    pub release_material: u64,
    /// Calls to [`Renderer::release_instance`].
    pub release_instance: u64,
}

/// Reads a [`Counting`] renderer's counts from outside it, once the game holds the renderer.
#[derive(Clone, Debug, Default)]
pub struct Meter(Arc<Mutex<CallCounts>>);

impl Meter {
    /// The calls passed on so far, by kind.
    pub fn counts(&self) -> CallCounts {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A renderer that counts every call by kind and passes it to the renderer it wraps, unchanged.
///
/// DO NOT REMOVE: the counter is part of our design (the calls must add up). The adapter compares
/// the counts, through a [`Meter`], with what it holds.
pub struct Counting<R> {
    inner: R,
    meter: Meter,
}

impl<R: Renderer> Counting<R> {
    /// Wraps `inner`; every count starts at zero.
    pub fn new(inner: R) -> Self {
        Self {
            inner,
            meter: Meter::default(),
        }
    }

    /// A reader of the counts.
    pub fn meter(&self) -> Meter {
        self.meter.clone()
    }

    /// Counts one call of the kind `which` picks.
    fn count(&self, which: impl FnOnce(&mut CallCounts) -> &mut u64) {
        let mut counts = self.meter.0.lock().unwrap_or_else(PoisonError::into_inner);
        let n = which(&mut counts);
        *n = n.wrapping_add(1);
    }
}

impl<Inner: Renderer> Renderer for Counting<Inner> {
    fn submit_sky(&mut self, sky: [f32; 3], sun: SkySource, moon: SkySource) {
        self.count(|c| &mut c.submit_sky);
        self.inner.submit_sky(sky, sun, moon);
    }

    fn submit_light(&mut self, light: FrameLight, lights: LightTable) {
        self.count(|c| &mut c.submit_light);
        self.inner.submit_light(light, lights);
    }

    fn submit_view(&mut self, view: CameraView) {
        self.count(|c| &mut c.submit_view);
        self.inner.submit_view(view);
    }

    fn submit_weather(&mut self, weather: FrameWeather) {
        self.count(|c| &mut c.submit_weather);
        self.inner.submit_weather(weather);
    }

    fn create_mesh(&mut self, mesh: MeshData) -> Result<MeshHandle, CreateError> {
        self.count(|c| &mut c.create_mesh);
        self.inner.create_mesh(mesh)
    }

    fn create_texture(&mut self, texture: TextureData) -> Result<TextureHandle, CreateError> {
        self.count(|c| &mut c.create_texture);
        self.inner.create_texture(texture)
    }

    fn create_material(&mut self, material: MaterialData) -> Result<MaterialHandle, CreateError> {
        self.count(|c| &mut c.create_material);
        self.inner.create_material(material)
    }

    fn create_instance(&mut self, instance: InstanceData) -> Result<InstanceHandle, CreateError> {
        self.count(|c| &mut c.create_instance);
        self.inner.create_instance(instance)
    }

    fn update_instance(&mut self, instance: InstanceHandle, change: InstanceChange) {
        self.count(|c| &mut c.update_instance);
        self.inner.update_instance(instance, change);
    }

    fn release_mesh(&mut self, mesh: MeshHandle) {
        self.count(|c| &mut c.release_mesh);
        self.inner.release_mesh(mesh);
    }

    fn release_texture(&mut self, texture: TextureHandle) {
        self.count(|c| &mut c.release_texture);
        self.inner.release_texture(texture);
    }

    fn release_material(&mut self, material: MaterialHandle) {
        self.count(|c| &mut c.release_material);
        self.inner.release_material(material);
    }

    fn release_instance(&mut self, instance: InstanceHandle) {
        self.count(|c| &mut c.release_instance);
        self.inner.release_instance(instance);
    }

    // The rendering calls are associated functions: there is no value to count them on, so they
    // pass straight to the wrapped renderer's.

    fn adapter_get_downlevel_capabilities(this: &wgpu::Adapter) -> wgpu::DownlevelCapabilities
    where
        Self: Sized,
    {
        Inner::adapter_get_downlevel_capabilities(this)
    }

    fn adapter_get_texture_format_features(
        this: &wgpu::Adapter,
        format: wgpu::TextureFormat,
    ) -> wgpu::TextureFormatFeatures
    where
        Self: Sized,
    {
        Inner::adapter_get_texture_format_features(this, format)
    }

    fn app_init_gizmo_group<
        S: ?Sized + bevy::gizmos::AppGizmoBuilder,
        Config: bevy::gizmos::config::GizmoConfigGroup,
    >(
        this: &mut S,
    ) -> &mut S
    where
        Self: Sized,
    {
        Inner::app_init_gizmo_group::<S, Config>(this)
    }

    fn backend_to_str(this: wgpu::Backend) -> &'static str
    where
        Self: Sized,
    {
        Inner::backend_to_str(this)
    }

    fn bind_group_entries_sequential<'b, const N: usize>(
        resources: impl bevy::render::render_resource::IntoBindingArray<'b, N>,
    ) -> bevy::render::render_resource::BindGroupEntries<'b, N>
    where
        Self: Sized,
    {
        Inner::bind_group_entries_sequential::<N>(resources)
    }

    fn bind_group_entries_single<'b>(
        resource: impl bevy::render::render_resource::IntoBinding<'b>,
    ) -> [wgpu::BindGroupEntry<'b>; 1]
    where
        Self: Sized,
    {
        Inner::bind_group_entries_single(resource)
    }

    fn bind_group_entries_with_indices<'b, const N: usize>(
        indexed_resources: impl bevy::render::render_resource::IntoIndexedBindingArray<'b, N>,
    ) -> bevy::render::render_resource::BindGroupEntries<'b, N>
    where
        Self: Sized,
    {
        Inner::bind_group_entries_with_indices::<N>(indexed_resources)
    }

    fn bind_group_layout_descriptor_new(
        label: impl Into<std::borrow::Cow<'static, str>>,
        entries: &[wgpu::BindGroupLayoutEntry],
    ) -> bevy::render::render_resource::BindGroupLayoutDescriptor
    where
        Self: Sized,
    {
        Inner::bind_group_layout_descriptor_new(label, entries)
    }

    fn bind_group_layout_entries_sequential<const N: usize>(
        default_visibility: wgpu::ShaderStages,
        entries_ext: impl bevy::render::render_resource::IntoBindGroupLayoutEntryBuilderArray<N>,
    ) -> bevy::render::render_resource::BindGroupLayoutEntries<N>
    where
        Self: Sized,
    {
        Inner::bind_group_layout_entries_sequential::<N>(default_visibility, entries_ext)
    }

    fn bind_group_layout_entries_single(
        visibility: wgpu::ShaderStages,
        resource: impl bevy::render::render_resource::IntoBindGroupLayoutEntryBuilder,
    ) -> [wgpu::BindGroupLayoutEntry; 1]
    where
        Self: Sized,
    {
        Inner::bind_group_layout_entries_single(visibility, resource)
    }

    fn bind_group_layout_entries_with_indices<const N: usize>(
        default_visibility: wgpu::ShaderStages,
        indexed_entries: impl bevy::render::render_resource::IntoIndexedBindGroupLayoutEntryBuilderArray<
            N,
        >,
    ) -> bevy::render::render_resource::BindGroupLayoutEntries<N>
    where
        Self: Sized,
    {
        Inner::bind_group_layout_entries_with_indices::<N>(default_visibility, indexed_entries)
    }

    fn bind_group_layout_entry_builder_visibility(
        this: bevy::render::render_resource::BindGroupLayoutEntryBuilder,
        visibility: wgpu::ShaderStages,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized,
    {
        Inner::bind_group_layout_entry_builder_visibility(this, visibility)
    }

    fn binned_render_phase_is_empty<BPI>(
        this: &bevy::render::render_phase::BinnedRenderPhase<BPI>,
    ) -> bool
    where
        Self: Sized,
        BPI: bevy::render::render_phase::BinnedPhaseItem,
    {
        Inner::binned_render_phase_is_empty::<BPI>(this)
    }

    fn binned_render_phase_render<'w, BPI>(
        this: &bevy::render::render_phase::BinnedRenderPhase<BPI>,
        render_pass: &mut bevy::render::render_phase::TrackedRenderPass<'w>,
        world: &'w bevy::ecs::world::World,
        view: bevy::ecs::entity::Entity,
    ) -> Result<(), bevy::render::render_phase::DrawError>
    where
        Self: Sized,
        BPI: bevy::render::render_phase::BinnedPhaseItem,
    {
        Inner::binned_render_phase_render::<BPI>(this, render_pass, world, view)
    }

    fn buffer_as_entire_binding<'this>(this: &'this wgpu::Buffer) -> wgpu::BindingResource<'this>
    where
        Self: Sized,
    {
        Inner::buffer_as_entire_binding(this)
    }

    fn buffer_id(
        this: &bevy::render::render_resource::Buffer,
    ) -> bevy::render::render_resource::BufferId
    where
        Self: Sized,
    {
        Inner::buffer_id(this)
    }

    fn buffer_size(this: &wgpu::Buffer) -> wgpu::BufferAddress
    where
        Self: Sized,
    {
        Inner::buffer_size(this)
    }

    fn buffer_slice<'this>(
        this: &'this bevy::render::render_resource::Buffer,
        bounds: impl core::ops::RangeBounds<wgpu::BufferAddress>,
    ) -> bevy::render::render_resource::BufferSlice<'this>
    where
        Self: Sized,
    {
        Inner::buffer_slice(this, bounds)
    }

    fn buffer_slice_get_mapped_range<'a>(this: &wgpu::BufferSlice<'a>) -> wgpu::BufferView
    where
        Self: Sized,
    {
        Inner::buffer_slice_get_mapped_range(this)
    }

    fn buffer_slice_map_async<'a>(
        this: &wgpu::BufferSlice<'a>,
        mode: wgpu::MapMode,
        callback: impl FnOnce(Result<(), wgpu::BufferAsyncError>) + wgpu::WasmNotSend + 'static,
    ) where
        Self: Sized,
    {
        Inner::buffer_slice_map_async(this, mode, callback)
    }

    fn buffer_unmap(this: &bevy::render::render_resource::Buffer)
    where
        Self: Sized,
    {
        Inner::buffer_unmap(this)
    }

    #[cfg(feature = "shader-check")]
    fn capabilities_all() -> naga::valid::Capabilities
    where
        Self: Sized,
    {
        Inner::capabilities_all()
    }

    fn cascade_shadow_config_builder_build(
        this: &bevy::light::CascadeShadowConfigBuilder,
    ) -> bevy::light::CascadeShadowConfig
    where
        Self: Sized,
    {
        Inner::cascade_shadow_config_builder_build(this)
    }

    fn color_writes_empty() -> wgpu::ColorWrites
    where
        Self: Sized,
    {
        Inner::color_writes_empty()
    }

    fn command_encoder_begin_compute_pass<'encoder>(
        this: &'encoder mut wgpu::CommandEncoder,
        desc: &wgpu::ComputePassDescriptor<'_>,
    ) -> wgpu::ComputePass<'encoder>
    where
        Self: Sized,
    {
        Inner::command_encoder_begin_compute_pass(this, desc)
    }

    fn command_encoder_begin_render_pass<'encoder>(
        this: &'encoder mut wgpu::CommandEncoder,
        desc: &wgpu::RenderPassDescriptor<'_>,
    ) -> wgpu::RenderPass<'encoder>
    where
        Self: Sized,
    {
        Inner::command_encoder_begin_render_pass(this, desc)
    }

    fn command_encoder_clear_buffer(
        this: &mut wgpu::CommandEncoder,
        buffer: &wgpu::Buffer,
        offset: wgpu::BufferAddress,
        size: Option<wgpu::BufferAddress>,
    ) where
        Self: Sized,
    {
        Inner::command_encoder_clear_buffer(this, buffer, offset, size)
    }

    fn command_encoder_copy_buffer_to_buffer(
        this: &mut wgpu::CommandEncoder,
        source: &wgpu::Buffer,
        source_offset: wgpu::BufferAddress,
        destination: &wgpu::Buffer,
        destination_offset: wgpu::BufferAddress,
        copy_size: impl Into<Option<wgpu::BufferAddress>>,
    ) where
        Self: Sized,
    {
        Inner::command_encoder_copy_buffer_to_buffer(
            this,
            source,
            source_offset,
            destination,
            destination_offset,
            copy_size,
        )
    }

    fn command_encoder_copy_texture_to_buffer(
        this: &mut wgpu::CommandEncoder,
        source: wgpu::TexelCopyTextureInfo<'_>,
        destination: wgpu::TexelCopyBufferInfo<'_>,
        copy_size: wgpu::Extent3d,
    ) where
        Self: Sized,
    {
        Inner::command_encoder_copy_texture_to_buffer(this, source, destination, copy_size)
    }

    fn command_encoder_copy_texture_to_texture(
        this: &mut wgpu::CommandEncoder,
        source: wgpu::TexelCopyTextureInfo<'_>,
        destination: wgpu::TexelCopyTextureInfo<'_>,
        copy_size: wgpu::Extent3d,
    ) where
        Self: Sized,
    {
        Inner::command_encoder_copy_texture_to_texture(this, source, destination, copy_size)
    }

    fn command_encoder_finish(this: wgpu::CommandEncoder) -> wgpu::CommandBuffer
    where
        Self: Sized,
    {
        Inner::command_encoder_finish(this)
    }

    fn command_encoder_resolve_query_set(
        this: &mut wgpu::CommandEncoder,
        query_set: &wgpu::QuerySet,
        query_range: core::ops::Range<u32>,
        destination: &wgpu::Buffer,
        destination_offset: wgpu::BufferAddress,
    ) where
        Self: Sized,
    {
        Inner::command_encoder_resolve_query_set(
            this,
            query_set,
            query_range,
            destination,
            destination_offset,
        )
    }

    #[cfg(feature = "shader-check")]
    fn composer_add_composable_module<'this>(
        this: &'this mut naga_oil::compose::Composer,
        desc: naga_oil::compose::ComposableModuleDescriptor,
    ) -> Result<
        &'this naga_oil::compose::ComposableModuleDefinition,
        naga_oil::compose::ComposerError,
    >
    where
        Self: Sized,
    {
        Inner::composer_add_composable_module(this, desc)
    }

    #[cfg(feature = "shader-check")]
    fn composer_contains_module(this: &naga_oil::compose::Composer, module_name: &str) -> bool
    where
        Self: Sized,
    {
        Inner::composer_contains_module(this, module_name)
    }

    #[cfg(feature = "shader-check")]
    fn composer_make_naga_module(
        this: &mut naga_oil::compose::Composer,
        desc: naga_oil::compose::NagaModuleDescriptor,
    ) -> Result<naga::Module, naga_oil::compose::ComposerError>
    where
        Self: Sized,
    {
        Inner::composer_make_naga_module(this, desc)
    }

    #[cfg(feature = "shader-check")]
    fn composer_non_validating() -> naga_oil::compose::Composer
    where
        Self: Sized,
    {
        Inner::composer_non_validating()
    }

    #[cfg(feature = "shader-check")]
    fn composer_with_capabilities(
        this: naga_oil::compose::Composer,
        capabilities: naga::valid::Capabilities,
    ) -> naga_oil::compose::Composer
    where
        Self: Sized,
    {
        Inner::composer_with_capabilities(this, capabilities)
    }

    fn compressed_image_formats_contains(
        this: &bevy::image::CompressedImageFormats,
        other: bevy::image::CompressedImageFormats,
    ) -> bool
    where
        Self: Sized,
    {
        Inner::compressed_image_formats_contains(this, other)
    }

    fn compute_pass_dispatch_workgroups(this: &mut wgpu::ComputePass<'_>, x: u32, y: u32, z: u32)
    where
        Self: Sized,
    {
        Inner::compute_pass_dispatch_workgroups(this, x, y, z)
    }

    fn compute_pass_set_bind_group<'a, BG>(
        this: &mut wgpu::ComputePass<'_>,
        index: u32,
        bind_group: BG,
        offsets: &[wgpu::DynamicOffset],
    ) where
        Self: Sized,
        Option<&'a wgpu::BindGroup>: From<BG>,
    {
        Inner::compute_pass_set_bind_group::<BG>(this, index, bind_group, offsets)
    }

    fn compute_pass_set_pipeline(this: &mut wgpu::ComputePass<'_>, pipeline: &wgpu::ComputePipeline)
    where
        Self: Sized,
    {
        Inner::compute_pass_set_pipeline(this, pipeline)
    }

    fn device_create_query_set(
        this: &wgpu::Device,
        desc: &wgpu::QuerySetDescriptor<'_>,
    ) -> wgpu::QuerySet
    where
        Self: Sized,
    {
        Inner::device_create_query_set(this, desc)
    }

    fn device_create_texture(
        this: &wgpu::Device,
        desc: &wgpu::TextureDescriptor<'_>,
    ) -> wgpu::Texture
    where
        Self: Sized,
    {
        Inner::device_create_texture(this, desc)
    }

    fn device_on_uncaptured_error(
        this: &wgpu::Device,
        handler: std::sync::Arc<dyn wgpu::UncapturedErrorHandler>,
    ) where
        Self: Sized,
    {
        Inner::device_on_uncaptured_error(this, handler)
    }

    fn downlevel_flags_all() -> wgpu::DownlevelFlags
    where
        Self: Sized,
    {
        Inner::downlevel_flags_all()
    }

    fn downlevel_flags_contains(this: &wgpu::DownlevelFlags, other: wgpu::DownlevelFlags) -> bool
    where
        Self: Sized,
    {
        Inner::downlevel_flags_contains(this, other)
    }

    fn downlevel_flags_empty() -> wgpu::DownlevelFlags
    where
        Self: Sized,
    {
        Inner::downlevel_flags_empty()
    }

    fn draw_functions_internal_id<P: bevy::render::render_phase::PhaseItem, T: 'static>(
        this: &bevy::render::render_phase::DrawFunctionsInternal<P>,
    ) -> bevy::render::render_phase::DrawFunctionId
    where
        Self: Sized,
    {
        Inner::draw_functions_internal_id::<P, T>(this)
    }

    fn draw_functions_read<'this, P: bevy::render::render_phase::PhaseItem>(
        this: &'this bevy::render::render_phase::DrawFunctions<P>,
    ) -> std::sync::RwLockReadGuard<'this, bevy::render::render_phase::DrawFunctionsInternal<P>>
    where
        Self: Sized,
    {
        Inner::draw_functions_read::<P>(this)
    }

    fn dynamic_uniform_buffer_binding<
        'this,
        T: bevy::render::render_resource::ShaderType
            + bevy::render::render_resource::encase::internal::WriteInto,
    >(
        this: &'this bevy::render::render_resource::DynamicUniformBuffer<T>,
    ) -> Option<wgpu::BindingResource<'this>>
    where
        Self: Sized,
    {
        Inner::dynamic_uniform_buffer_binding::<T>(this)
    }

    fn dynamic_uniform_buffer_buffer<
        T: bevy::render::render_resource::ShaderType
            + bevy::render::render_resource::encase::internal::WriteInto,
    >(
        this: &bevy::render::render_resource::DynamicUniformBuffer<T>,
    ) -> Option<&bevy::render::render_resource::Buffer>
    where
        Self: Sized,
    {
        Inner::dynamic_uniform_buffer_buffer::<T>(this)
    }

    fn dynamic_uniform_buffer_clear<
        T: bevy::render::render_resource::ShaderType
            + bevy::render::render_resource::encase::internal::WriteInto,
    >(
        this: &mut bevy::render::render_resource::DynamicUniformBuffer<T>,
    ) where
        Self: Sized,
    {
        Inner::dynamic_uniform_buffer_clear::<T>(this)
    }

    fn dynamic_uniform_buffer_push<
        T: bevy::render::render_resource::ShaderType
            + bevy::render::render_resource::encase::internal::WriteInto,
    >(
        this: &mut bevy::render::render_resource::DynamicUniformBuffer<T>,
        value: &T,
    ) -> u32
    where
        Self: Sized,
    {
        Inner::dynamic_uniform_buffer_push::<T>(this, value)
    }

    fn dynamic_uniform_buffer_write_buffer<
        T: bevy::render::render_resource::ShaderType
            + bevy::render::render_resource::encase::internal::WriteInto,
    >(
        this: &mut bevy::render::render_resource::DynamicUniformBuffer<T>,
        device: &bevy::render::renderer::RenderDevice,
        queue: &bevy::render::renderer::RenderQueue,
    ) where
        Self: Sized,
    {
        Inner::dynamic_uniform_buffer_write_buffer::<T>(this, device, queue)
    }

    #[cfg(feature = "egui")]
    fn egui_context_get_mut(this: &mut bevy_egui::EguiContext) -> &mut bevy_egui::egui::Context
    where
        Self: Sized,
    {
        Inner::egui_context_get_mut(this)
    }

    #[cfg(feature = "egui")]
    fn egui_contexts_ctx_mut<'this>(
        this: &'this mut bevy_egui::EguiContexts<'_, '_>,
    ) -> Result<&'this mut bevy_egui::egui::Context, bevy::ecs::query::QuerySingleError>
    where
        Self: Sized,
    {
        Inner::egui_contexts_ctx_mut(this)
    }

    fn extended_material_bind_group_layout_entries<S: bevy::render::render_resource::AsBindGroup>(
        render_device: &bevy::render::renderer::RenderDevice,
        force_no_bindless: bool,
    ) -> Vec<wgpu::BindGroupLayoutEntry>
    where
        Self: Sized,
    {
        Inner::extended_material_bind_group_layout_entries::<S>(render_device, force_no_bindless)
    }

    fn extended_material_vertex_shader<S: bevy::pbr::Material>() -> bevy::shader::ShaderRef
    where
        Self: Sized,
    {
        Inner::extended_material_vertex_shader::<S>()
    }

    fn extracted_view_rangefinder3d(
        this: &bevy::render::view::ExtractedView,
    ) -> bevy::render::render_phase::ViewRangefinder3d
    where
        Self: Sized,
    {
        Inner::extracted_view_rangefinder3d(this)
    }

    fn features_contains(this: wgpu::Features, other: wgpu::Features) -> bool
    where
        Self: Sized,
    {
        Inner::features_contains(this, other)
    }

    fn frustum_from_clip_from_world(
        clip_from_world: &bevy::math::Mat4,
    ) -> bevy::camera::primitives::Frustum
    where
        Self: Sized,
    {
        Inner::frustum_from_clip_from_world(clip_from_world)
    }

    fn frustum_intersects_obb(
        this: &bevy::camera::primitives::Frustum,
        aabb: &bevy::camera::primitives::Aabb,
        world_from_local: &bevy::math::Affine3A,
        intersect_near: bool,
        intersect_far: bool,
    ) -> bool
    where
        Self: Sized,
    {
        Inner::frustum_intersects_obb(this, aabb, world_from_local, intersect_near, intersect_far)
    }

    fn frustum_intersects_sphere(
        this: &bevy::camera::primitives::Frustum,
        sphere: &bevy::camera::primitives::Sphere,
        intersect_far: bool,
    ) -> bool
    where
        Self: Sized,
    {
        Inner::frustum_intersects_sphere(this, sphere, intersect_far)
    }

    fn fullscreen_shader_to_vertex_state(
        this: &bevy::core_pipeline::FullscreenShader,
    ) -> bevy::render::render_resource::VertexState
    where
        Self: Sized,
    {
        Inner::fullscreen_shader_to_vertex_state(this)
    }

    #[cfg(feature = "shader-check")]
    fn get_preprocessor_data(
        source: &str,
    ) -> (
        Option<String>,
        Vec<naga_oil::compose::ImportDefinition>,
        std::collections::HashMap<String, naga_oil::compose::ShaderDefValue>,
    )
    where
        Self: Sized,
    {
        Inner::get_preprocessor_data(source)
    }

    fn gizmo_config_store_config_mut<T: bevy::gizmos::config::GizmoConfigGroup>(
        this: &mut bevy::gizmos::config::GizmoConfigStore,
    ) -> (&mut bevy::gizmos::config::GizmoConfig, &mut T)
    where
        Self: Sized,
    {
        Inner::gizmo_config_store_config_mut::<T>(this)
    }

    fn gpu_image_size_2d(this: &bevy::render::texture::GpuImage) -> bevy::math::UVec2
    where
        Self: Sized,
    {
        Inner::gpu_image_size_2d(this)
    }

    fn instance_generate_report(this: &wgpu::Instance) -> Option<wgpu::wgc::global::GlobalReport>
    where
        Self: Sized,
    {
        Inner::instance_generate_report(this)
    }

    fn main_entity_from_entity(
        value: bevy::ecs::entity::Entity,
    ) -> bevy::render::sync_world::MainEntity
    where
        Self: Sized,
    {
        Inner::main_entity_from_entity(value)
    }

    fn main_entity_id(this: &bevy::render::sync_world::MainEntity) -> bevy::ecs::entity::Entity
    where
        Self: Sized,
    {
        Inner::main_entity_id(this)
    }

    fn mesh_allocator_mesh_index_slice<'this>(
        this: &'this bevy::render::mesh::allocator::MeshAllocator,
        mesh_id: &bevy::asset::AssetId<bevy::mesh::Mesh>,
    ) -> Option<bevy::render::mesh::allocator::MeshBufferSlice<'this>>
    where
        Self: Sized,
    {
        Inner::mesh_allocator_mesh_index_slice(this, mesh_id)
    }

    fn mesh_allocator_mesh_vertex_slice<'this>(
        this: &'this bevy::render::mesh::allocator::MeshAllocator,
        mesh_id: &bevy::asset::AssetId<bevy::mesh::Mesh>,
    ) -> Option<bevy::render::mesh::allocator::MeshBufferSlice<'this>>
    where
        Self: Sized,
    {
        Inner::mesh_allocator_mesh_vertex_slice(this, mesh_id)
    }

    fn mesh_pipeline_get_view_layout(
        this: &bevy::pbr::MeshPipeline,
        layout_key: bevy::pbr::MeshPipelineViewLayoutKey,
    ) -> &bevy::pbr::MeshPipelineViewLayout
    where
        Self: Sized,
    {
        Inner::mesh_pipeline_get_view_layout(this, layout_key)
    }

    fn mesh_pipeline_key_intersection(
        this: bevy::pbr::MeshPipelineKey,
        other: bevy::pbr::MeshPipelineKey,
    ) -> bevy::pbr::MeshPipelineKey
    where
        Self: Sized,
    {
        Inner::mesh_pipeline_key_intersection(this, other)
    }

    fn mesh_pipeline_view_layout_key_bits(this: &bevy::pbr::MeshPipelineViewLayoutKey) -> u32
    where
        Self: Sized,
    {
        Inner::mesh_pipeline_view_layout_key_bits(this)
    }

    fn mesh_pipeline_view_layout_key_empty() -> bevy::pbr::MeshPipelineViewLayoutKey
    where
        Self: Sized,
    {
        Inner::mesh_pipeline_view_layout_key_empty()
    }

    fn mesh_pipeline_view_layout_key_from_msaa(
        value: bevy::render::view::Msaa,
    ) -> bevy::pbr::MeshPipelineViewLayoutKey
    where
        Self: Sized,
    {
        Inner::mesh_pipeline_view_layout_key_from_msaa(value)
    }

    fn mesh_vertex_buffer_layout_attribute_ids(
        this: &bevy::mesh::MeshVertexBufferLayout,
    ) -> &[bevy::mesh::MeshVertexAttributeId]
    where
        Self: Sized,
    {
        Inner::mesh_vertex_buffer_layout_attribute_ids(this)
    }

    fn mesh_vertex_buffer_layout_contains(
        this: &bevy::mesh::MeshVertexBufferLayout,
        attribute_id: impl Into<bevy::mesh::MeshVertexAttributeId>,
    ) -> bool
    where
        Self: Sized,
    {
        Inner::mesh_vertex_buffer_layout_contains(this, attribute_id)
    }

    fn mesh_vertex_buffer_layout_get_layout(
        this: &bevy::mesh::MeshVertexBufferLayout,
        attribute_descriptors: &[bevy::mesh::VertexAttributeDescriptor],
    ) -> Result<bevy::mesh::VertexBufferLayout, bevy::mesh::MissingVertexAttributeError>
    where
        Self: Sized,
    {
        Inner::mesh_vertex_buffer_layout_get_layout(this, attribute_descriptors)
    }

    fn mesh_vertex_buffer_layout_layout(
        this: &bevy::mesh::MeshVertexBufferLayout,
    ) -> &bevy::mesh::VertexBufferLayout
    where
        Self: Sized,
    {
        Inner::mesh_vertex_buffer_layout_layout(this)
    }

    fn msaa_samples(this: &bevy::render::view::Msaa) -> u32
    where
        Self: Sized,
    {
        Inner::msaa_samples(this)
    }

    fn mut_set_visible<S: ?Sized + bevy::camera::visibility::SetViewVisibility>(this: &mut S)
    where
        Self: Sized,
    {
        Inner::mut_set_visible::<S>(this)
    }

    fn pass_span_guard_end_compute_pass<
        'p,
        R: bevy::render::diagnostic::RecordDiagnostics + ?Sized,
    >(
        this: bevy::render::diagnostic::PassSpanGuard<'_, R, wgpu::ComputePass<'p>>,
        pass: &mut wgpu::ComputePass<'p>,
    ) where
        Self: Sized,
    {
        Inner::pass_span_guard_end_compute_pass::<R>(this, pass)
    }

    fn pass_span_guard_end_render_pass<
        'p,
        R: bevy::render::diagnostic::RecordDiagnostics + ?Sized,
    >(
        this: bevy::render::diagnostic::PassSpanGuard<'_, R, wgpu::RenderPass<'p>>,
        pass: &mut wgpu::RenderPass<'p>,
    ) where
        Self: Sized,
    {
        Inner::pass_span_guard_end_render_pass::<R>(this, pass)
    }

    fn pass_span_guard_end_tracked_render_pass<
        'p,
        R: bevy::render::diagnostic::RecordDiagnostics + ?Sized,
    >(
        this: bevy::render::diagnostic::PassSpanGuard<
            '_,
            R,
            bevy::render::render_phase::TrackedRenderPass<'p>,
        >,
        pass: &mut bevy::render::render_phase::TrackedRenderPass<'p>,
    ) where
        Self: Sized,
    {
        Inner::pass_span_guard_end_tracked_render_pass::<R>(this, pass)
    }

    fn phase_item_batch_range<S: bevy::render::render_phase::PhaseItem>(
        this: &S,
    ) -> &core::ops::Range<u32>
    where
        Self: Sized,
    {
        Inner::phase_item_batch_range::<S>(this)
    }

    fn pipeline_cache_get_bind_group_layout(
        this: &bevy::render::render_resource::PipelineCache,
        bind_group_layout_descriptor: &bevy::render::render_resource::BindGroupLayoutDescriptor,
    ) -> bevy::render::render_resource::BindGroupLayout
    where
        Self: Sized,
    {
        Inner::pipeline_cache_get_bind_group_layout(this, bind_group_layout_descriptor)
    }

    fn pipeline_cache_get_compute_pipeline(
        this: &bevy::render::render_resource::PipelineCache,
        id: bevy::render::render_resource::CachedComputePipelineId,
    ) -> Option<&bevy::render::render_resource::ComputePipeline>
    where
        Self: Sized,
    {
        Inner::pipeline_cache_get_compute_pipeline(this, id)
    }

    fn pipeline_cache_get_render_pipeline(
        this: &bevy::render::render_resource::PipelineCache,
        id: bevy::render::render_resource::CachedRenderPipelineId,
    ) -> Option<&bevy::render::render_resource::RenderPipeline>
    where
        Self: Sized,
    {
        Inner::pipeline_cache_get_render_pipeline(this, id)
    }

    fn pipeline_cache_get_render_pipeline_descriptor(
        this: &bevy::render::render_resource::PipelineCache,
        id: bevy::render::render_resource::CachedRenderPipelineId,
    ) -> &bevy::render::render_resource::RenderPipelineDescriptor
    where
        Self: Sized,
    {
        Inner::pipeline_cache_get_render_pipeline_descriptor(this, id)
    }

    fn pipeline_cache_pipelines(
        this: &bevy::render::render_resource::PipelineCache,
    ) -> impl Iterator<Item = &bevy::render::render_resource::CachedPipeline>
    where
        Self: Sized,
    {
        Inner::pipeline_cache_pipelines(this)
    }

    fn pipeline_cache_queue_compute_pipeline(
        this: &bevy::render::render_resource::PipelineCache,
        descriptor: bevy::render::render_resource::ComputePipelineDescriptor,
    ) -> bevy::render::render_resource::CachedComputePipelineId
    where
        Self: Sized,
    {
        Inner::pipeline_cache_queue_compute_pipeline(this, descriptor)
    }

    fn pipeline_cache_queue_render_pipeline(
        this: &bevy::render::render_resource::PipelineCache,
        descriptor: bevy::render::render_resource::RenderPipelineDescriptor,
    ) -> bevy::render::render_resource::CachedRenderPipelineId
    where
        Self: Sized,
    {
        Inner::pipeline_cache_queue_render_pipeline(this, descriptor)
    }

    fn poll_type_wait_indefinitely<T>() -> wgpu::wgt::PollType<T>
    where
        Self: Sized,
    {
        Inner::poll_type_wait_indefinitely::<T>()
    }

    fn queue_get_timestamp_period(this: &wgpu::Queue) -> f32
    where
        Self: Sized,
    {
        Inner::queue_get_timestamp_period(this)
    }

    fn queue_submit<I: IntoIterator<Item = wgpu::CommandBuffer>>(
        this: &wgpu::Queue,
        command_buffers: I,
    ) -> wgpu::SubmissionIndex
    where
        Self: Sized,
    {
        Inner::queue_submit::<I>(this, command_buffers)
    }

    fn queue_write_buffer(
        this: &wgpu::Queue,
        buffer: &wgpu::Buffer,
        offset: wgpu::BufferAddress,
        data: &[u8],
    ) where
        Self: Sized,
    {
        Inner::queue_write_buffer(this, buffer, offset, data)
    }

    fn queue_write_texture(
        this: &wgpu::Queue,
        texture: wgpu::TexelCopyTextureInfo<'_>,
        data: &[u8],
        data_layout: wgpu::TexelCopyBufferLayout,
        size: wgpu::Extent3d,
    ) where
        Self: Sized,
    {
        Inner::queue_write_texture(this, texture, data, data_layout, size)
    }

    fn raw_buffer_vec_buffer<T: bytemuck::NoUninit>(
        this: &bevy::render::render_resource::RawBufferVec<T>,
    ) -> Option<&bevy::render::render_resource::Buffer>
    where
        Self: Sized,
    {
        Inner::raw_buffer_vec_buffer::<T>(this)
    }

    fn raw_buffer_vec_clear<T: bytemuck::NoUninit>(
        this: &mut bevy::render::render_resource::RawBufferVec<T>,
    ) where
        Self: Sized,
    {
        Inner::raw_buffer_vec_clear::<T>(this)
    }

    fn raw_buffer_vec_is_empty<T: bytemuck::NoUninit>(
        this: &bevy::render::render_resource::RawBufferVec<T>,
    ) -> bool
    where
        Self: Sized,
    {
        Inner::raw_buffer_vec_is_empty::<T>(this)
    }

    fn raw_buffer_vec_len<T: bytemuck::NoUninit>(
        this: &bevy::render::render_resource::RawBufferVec<T>,
    ) -> usize
    where
        Self: Sized,
    {
        Inner::raw_buffer_vec_len::<T>(this)
    }

    fn raw_buffer_vec_new<T: bytemuck::NoUninit>(
        buffer_usage: wgpu::BufferUsages,
    ) -> bevy::render::render_resource::RawBufferVec<T>
    where
        Self: Sized,
    {
        Inner::raw_buffer_vec_new::<T>(buffer_usage)
    }

    fn raw_buffer_vec_push<T: bytemuck::NoUninit>(
        this: &mut bevy::render::render_resource::RawBufferVec<T>,
        value: T,
    ) -> usize
    where
        Self: Sized,
    {
        Inner::raw_buffer_vec_push::<T>(this, value)
    }

    fn raw_buffer_vec_values_mut<T: bytemuck::NoUninit>(
        this: &mut bevy::render::render_resource::RawBufferVec<T>,
    ) -> &mut Vec<T>
    where
        Self: Sized,
    {
        Inner::raw_buffer_vec_values_mut::<T>(this)
    }

    fn raw_buffer_vec_write_buffer<T: bytemuck::NoUninit>(
        this: &mut bevy::render::render_resource::RawBufferVec<T>,
        device: &bevy::render::renderer::RenderDevice,
        queue: &bevy::render::renderer::RenderQueue,
    ) where
        Self: Sized,
    {
        Inner::raw_buffer_vec_write_buffer::<T>(this, device, queue)
    }

    fn record_diagnostics_pass_span_compute_pass<
        'a,
        'p,
        S: bevy::render::diagnostic::RecordDiagnostics,
        N: Into<std::borrow::Cow<'static, str>>,
    >(
        this: &'a S,
        pass: &mut wgpu::ComputePass<'p>,
        name: N,
    ) -> bevy::render::diagnostic::PassSpanGuard<'a, S, wgpu::ComputePass<'p>>
    where
        Self: Sized,
    {
        Inner::record_diagnostics_pass_span_compute_pass::<S, N>(this, pass, name)
    }

    fn record_diagnostics_pass_span_render_pass<
        'a,
        'p,
        S: bevy::render::diagnostic::RecordDiagnostics,
        N: Into<std::borrow::Cow<'static, str>>,
    >(
        this: &'a S,
        pass: &mut wgpu::RenderPass<'p>,
        name: N,
    ) -> bevy::render::diagnostic::PassSpanGuard<'a, S, wgpu::RenderPass<'p>>
    where
        Self: Sized,
    {
        Inner::record_diagnostics_pass_span_render_pass::<S, N>(this, pass, name)
    }

    fn record_diagnostics_pass_span_tracked_render_pass<
        'a,
        'p,
        S: bevy::render::diagnostic::RecordDiagnostics,
        N: Into<std::borrow::Cow<'static, str>>,
    >(
        this: &'a S,
        pass: &mut bevy::render::render_phase::TrackedRenderPass<'p>,
        name: N,
    ) -> bevy::render::diagnostic::PassSpanGuard<
        'a,
        S,
        bevy::render::render_phase::TrackedRenderPass<'p>,
    >
    where
        Self: Sized,
    {
        Inner::record_diagnostics_pass_span_tracked_render_pass::<S, N>(this, pass, name)
    }

    fn render_asset_bytes_per_frame_new(
        max_bytes: usize,
    ) -> bevy::render::render_asset::RenderAssetBytesPerFrame
    where
        Self: Sized,
    {
        Inner::render_asset_bytes_per_frame_new(max_bytes)
    }

    fn render_assets_get<A: bevy::render::render_asset::RenderAsset>(
        this: &bevy::render::render_asset::RenderAssets<A>,
        id: impl Into<bevy::asset::AssetId<A::SourceAsset>>,
    ) -> Option<&A>
    where
        Self: Sized,
    {
        Inner::render_assets_get::<A>(this, id)
    }

    fn render_assets_get_mut<A: bevy::render::render_asset::RenderAsset>(
        this: &mut bevy::render::render_asset::RenderAssets<A>,
        id: impl Into<bevy::asset::AssetId<A::SourceAsset>>,
    ) -> Option<&mut A>
    where
        Self: Sized,
    {
        Inner::render_assets_get_mut::<A>(this, id)
    }

    fn render_bin_entities(
        this: &bevy::render::render_phase::RenderBin,
    ) -> &indexmap::IndexMap<
        bevy::render::sync_world::MainEntity,
        bevy::render::render_phase::InputUniformIndex,
        bevy::ecs::entity::EntityHash,
    >
    where
        Self: Sized,
    {
        Inner::render_bin_entities(this)
    }

    fn render_context_add_command_buffer_generation_task<'w>(
        this: &mut bevy::render::renderer::RenderContext<'w>,
        #[cfg(not(all(target_arch = "wasm32", target_feature = "atomics")))]
        task: impl FnOnce(bevy::render::renderer::RenderDevice) -> wgpu::CommandBuffer
            + 'w
            + Send,
        #[cfg(all(target_arch = "wasm32", target_feature = "atomics"))]
        task: impl FnOnce(bevy::render::renderer::RenderDevice) -> wgpu::CommandBuffer + 'w,
    ) where
        Self: Sized,
    {
        Inner::render_context_add_command_buffer_generation_task(
            this,
            #[cfg(not(all(target_arch = "wasm32", target_feature = "atomics")))]
            task,
            #[cfg(all(target_arch = "wasm32", target_feature = "atomics"))]
            task,
        )
    }

    fn render_context_begin_tracked_render_pass<'w, 'a>(
        this: &'a mut bevy::render::renderer::RenderContext<'w>,
        descriptor: wgpu::RenderPassDescriptor<'_>,
    ) -> bevy::render::render_phase::TrackedRenderPass<'a>
    where
        Self: Sized,
    {
        Inner::render_context_begin_tracked_render_pass(this, descriptor)
    }

    fn render_context_command_encoder<'this, 'w>(
        this: &'this mut bevy::render::renderer::RenderContext<'w>,
    ) -> &'this mut wgpu::CommandEncoder
    where
        Self: Sized,
    {
        Inner::render_context_command_encoder(this)
    }

    fn render_context_diagnostic_recorder<'w>(
        this: &bevy::render::renderer::RenderContext<'w>,
    ) -> impl bevy::render::diagnostic::RecordDiagnostics + use<Inner>
    where
        Self: Sized,
    {
        Inner::render_context_diagnostic_recorder(this)
    }

    fn render_context_render_device<'this, 'w>(
        this: &'this bevy::render::renderer::RenderContext<'w>,
    ) -> &'this bevy::render::renderer::RenderDevice
    where
        Self: Sized,
    {
        Inner::render_context_render_device(this)
    }

    fn render_device_align_copy_bytes_per_row(row_bytes: usize) -> usize
    where
        Self: Sized,
    {
        Inner::render_device_align_copy_bytes_per_row(row_bytes)
    }

    fn render_device_create_bind_group<'a>(
        this: &bevy::render::renderer::RenderDevice,
        label: impl Into<wgpu::Label<'a>>,
        layout: &'a bevy::render::render_resource::BindGroupLayout,
        entries: &'a [wgpu::BindGroupEntry<'a>],
    ) -> bevy::render::render_resource::BindGroup
    where
        Self: Sized,
    {
        Inner::render_device_create_bind_group(this, label, layout, entries)
    }

    fn render_device_create_buffer(
        this: &bevy::render::renderer::RenderDevice,
        desc: &wgpu::BufferDescriptor,
    ) -> bevy::render::render_resource::Buffer
    where
        Self: Sized,
    {
        Inner::render_device_create_buffer(this, desc)
    }

    fn render_device_create_buffer_with_data(
        this: &bevy::render::renderer::RenderDevice,
        desc: &wgpu::util::BufferInitDescriptor,
    ) -> bevy::render::render_resource::Buffer
    where
        Self: Sized,
    {
        Inner::render_device_create_buffer_with_data(this, desc)
    }

    fn render_device_create_command_encoder(
        this: &bevy::render::renderer::RenderDevice,
        desc: &wgpu::CommandEncoderDescriptor,
    ) -> wgpu::CommandEncoder
    where
        Self: Sized,
    {
        Inner::render_device_create_command_encoder(this, desc)
    }

    fn render_device_create_sampler(
        this: &bevy::render::renderer::RenderDevice,
        desc: &wgpu::SamplerDescriptor,
    ) -> bevy::render::render_resource::Sampler
    where
        Self: Sized,
    {
        Inner::render_device_create_sampler(this, desc)
    }

    fn render_device_create_texture(
        this: &bevy::render::renderer::RenderDevice,
        desc: &wgpu::TextureDescriptor,
    ) -> bevy::render::render_resource::Texture
    where
        Self: Sized,
    {
        Inner::render_device_create_texture(this, desc)
    }

    fn render_device_create_texture_with_data(
        this: &bevy::render::renderer::RenderDevice,
        render_queue: &bevy::render::renderer::RenderQueue,
        desc: &wgpu::TextureDescriptor,
        order: wgpu::util::TextureDataOrder,
        data: &[u8],
    ) -> bevy::render::render_resource::Texture
    where
        Self: Sized,
    {
        Inner::render_device_create_texture_with_data(this, render_queue, desc, order, data)
    }

    fn render_device_features(this: &bevy::render::renderer::RenderDevice) -> wgpu::Features
    where
        Self: Sized,
    {
        Inner::render_device_features(this)
    }

    fn render_device_limits(this: &bevy::render::renderer::RenderDevice) -> wgpu::Limits
    where
        Self: Sized,
    {
        Inner::render_device_limits(this)
    }

    fn render_device_poll(
        this: &bevy::render::renderer::RenderDevice,
        maintain: wgpu::PollType,
    ) -> Result<wgpu::PollStatus, wgpu::PollError>
    where
        Self: Sized,
    {
        Inner::render_device_poll(this, maintain)
    }

    fn render_device_wgpu_device(this: &bevy::render::renderer::RenderDevice) -> &wgpu::Device
    where
        Self: Sized,
    {
        Inner::render_device_wgpu_device(this)
    }

    fn render_graph_add_node<T>(
        this: &mut bevy::render::render_graph::RenderGraph,
        label: impl bevy::render::render_graph::RenderLabel,
        node: T,
    ) where
        Self: Sized,
        T: bevy::render::render_graph::Node,
    {
        Inner::render_graph_add_node::<T>(this, label, node)
    }

    fn render_graph_add_node_edge(
        this: &mut bevy::render::render_graph::RenderGraph,
        output_node: impl bevy::render::render_graph::RenderLabel,
        input_node: impl bevy::render::render_graph::RenderLabel,
    ) where
        Self: Sized,
    {
        Inner::render_graph_add_node_edge(this, output_node, input_node)
    }

    fn render_graph_context_view_entity<'a>(
        this: &bevy::render::render_graph::RenderGraphContext<'a>,
    ) -> bevy::ecs::entity::Entity
    where
        Self: Sized,
    {
        Inner::render_graph_context_view_entity(this)
    }

    fn render_pass_draw(
        this: &mut wgpu::RenderPass<'_>,
        vertices: core::ops::Range<u32>,
        instances: core::ops::Range<u32>,
    ) where
        Self: Sized,
    {
        Inner::render_pass_draw(this, vertices, instances)
    }

    fn render_pass_set_bind_group<'a, BG>(
        this: &mut wgpu::RenderPass<'_>,
        index: u32,
        bind_group: BG,
        offsets: &[wgpu::DynamicOffset],
    ) where
        Self: Sized,
        Option<&'a wgpu::BindGroup>: From<BG>,
    {
        Inner::render_pass_set_bind_group::<BG>(this, index, bind_group, offsets)
    }

    fn render_pass_set_pipeline(this: &mut wgpu::RenderPass<'_>, pipeline: &wgpu::RenderPipeline)
    where
        Self: Sized,
    {
        Inner::render_pass_set_pipeline(this, pipeline)
    }

    fn render_pass_set_scissor_rect(
        this: &mut wgpu::RenderPass<'_>,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    ) where
        Self: Sized,
    {
        Inner::render_pass_set_scissor_rect(this, x, y, width, height)
    }

    fn sampler(
        sampler_binding_type: wgpu::SamplerBindingType,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized,
    {
        Inner::sampler(sampler_binding_type)
    }

    fn sampler_id(
        this: &bevy::render::render_resource::Sampler,
    ) -> bevy::render::render_resource::SamplerId
    where
        Self: Sized,
    {
        Inner::sampler_id(this)
    }

    fn save_to_disk(
        path: impl AsRef<std::path::Path>,
    ) -> impl FnMut(bevy::ecs::observer::On<bevy::render::view::screenshot::ScreenshotCaptured>)
    where
        Self: Sized,
    {
        Inner::save_to_disk(path)
    }

    fn screenshot_image(
        image: bevy::asset::Handle<bevy::image::Image>,
    ) -> bevy::render::view::screenshot::Screenshot
    where
        Self: Sized,
    {
        Inner::screenshot_image(image)
    }

    fn screenshot_primary_window() -> bevy::render::view::screenshot::Screenshot
    where
        Self: Sized,
    {
        Inner::screenshot_primary_window()
    }

    fn shader_def_val_from_str(value: &str) -> bevy::shader::ShaderDefVal
    where
        Self: Sized,
    {
        Inner::shader_def_val_from_str(value)
    }

    fn shader_from_wgsl(
        source: impl Into<std::borrow::Cow<'static, str>>,
        path: impl Into<String>,
    ) -> bevy::shader::Shader
    where
        Self: Sized,
    {
        Inner::shader_from_wgsl(source, path)
    }

    fn shader_stages_contains(this: &wgpu::ShaderStages, other: wgpu::ShaderStages) -> bool
    where
        Self: Sized,
    {
        Inner::shader_stages_contains(this, other)
    }

    fn sorted_render_phase_add<I>(
        this: &mut bevy::render::render_phase::SortedRenderPhase<I>,
        item: I,
    ) where
        Self: Sized,
        I: bevy::render::render_phase::SortedPhaseItem,
    {
        Inner::sorted_render_phase_add::<I>(this, item)
    }

    fn sorted_render_phase_render<'w, I>(
        this: &bevy::render::render_phase::SortedRenderPhase<I>,
        render_pass: &mut bevy::render::render_phase::TrackedRenderPass<'w>,
        world: &'w bevy::ecs::world::World,
        view: bevy::ecs::entity::Entity,
    ) -> Result<(), bevy::render::render_phase::DrawError>
    where
        Self: Sized,
        I: bevy::render::render_phase::SortedPhaseItem,
    {
        Inner::sorted_render_phase_render::<I>(this, render_pass, world, view)
    }

    fn specialized_render_pipelines_specialize<
        S: bevy::render::render_resource::SpecializedRenderPipeline,
    >(
        this: &mut bevy::render::render_resource::SpecializedRenderPipelines<S>,
        cache: &bevy::render::render_resource::PipelineCache,
        pipeline_specializer: &S,
        key: S::Key,
    ) -> bevy::render::render_resource::CachedRenderPipelineId
    where
        Self: Sized,
    {
        Inner::specialized_render_pipelines_specialize::<S>(this, cache, pipeline_specializer, key)
    }

    fn storage_buffer_read_only_sized(
        has_dynamic_offset: bool,
        min_binding_size: Option<core::num::NonZero<u64>>,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized,
    {
        Inner::storage_buffer_read_only_sized(has_dynamic_offset, min_binding_size)
    }

    fn storage_buffer_sized(
        has_dynamic_offset: bool,
        min_binding_size: Option<core::num::NonZero<u64>>,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized,
    {
        Inner::storage_buffer_sized(has_dynamic_offset, min_binding_size)
    }

    fn sub_app_add_render_command<
        S: ?Sized + bevy::render::render_phase::AddRenderCommand,
        P: bevy::render::render_phase::PhaseItem,
        C: bevy::render::render_phase::RenderCommand<P> + Send + Sync + 'static,
    >(
        this: &mut S,
    ) -> &mut S
    where
        Self: Sized,
        C::Param: bevy::ecs::system::ReadOnlySystemParam,
    {
        Inner::sub_app_add_render_command::<S, P, C>(this)
    }

    fn sub_app_add_render_graph_edge<S: ?Sized + bevy::render::render_graph::RenderGraphExt>(
        this: &mut S,
        sub_graph: impl bevy::render::render_graph::RenderSubGraph,
        output_node: impl bevy::render::render_graph::RenderLabel,
        input_node: impl bevy::render::render_graph::RenderLabel,
    ) -> &mut S
    where
        Self: Sized,
    {
        Inner::sub_app_add_render_graph_edge::<S>(this, sub_graph, output_node, input_node)
    }

    fn sub_app_add_render_graph_edges<
        S: ?Sized + bevy::render::render_graph::RenderGraphExt,
        const N: usize,
    >(
        this: &mut S,
        sub_graph: impl bevy::render::render_graph::RenderSubGraph,
        edges: impl bevy::render::render_graph::IntoRenderNodeArray<N>,
    ) -> &mut S
    where
        Self: Sized,
    {
        Inner::sub_app_add_render_graph_edges::<S, N>(this, sub_graph, edges)
    }

    fn sub_app_add_render_graph_node<
        S: ?Sized + bevy::render::render_graph::RenderGraphExt,
        T: bevy::render::render_graph::Node + bevy::ecs::world::FromWorld,
    >(
        this: &mut S,
        sub_graph: impl bevy::render::render_graph::RenderSubGraph,
        node_label: impl bevy::render::render_graph::RenderLabel,
    ) -> &mut S
    where
        Self: Sized,
    {
        Inner::sub_app_add_render_graph_node::<S, T>(this, sub_graph, node_label)
    }

    fn texture_2d(
        sample_type: wgpu::TextureSampleType,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized,
    {
        Inner::texture_2d(sample_type)
    }

    fn texture_2d_array(
        sample_type: wgpu::TextureSampleType,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized,
    {
        Inner::texture_2d_array(sample_type)
    }

    fn texture_3d(
        sample_type: wgpu::TextureSampleType,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized,
    {
        Inner::texture_3d(sample_type)
    }

    fn texture_as_image_copy<'this>(this: &'this wgpu::Texture) -> wgpu::TexelCopyTextureInfo<'this>
    where
        Self: Sized,
    {
        Inner::texture_as_image_copy(this)
    }

    fn texture_cache_get(
        this: &mut bevy::render::texture::TextureCache,
        render_device: &bevy::render::renderer::RenderDevice,
        descriptor: wgpu::TextureDescriptor<'static>,
    ) -> bevy::render::texture::CachedTexture
    where
        Self: Sized,
    {
        Inner::texture_cache_get(this, render_device, descriptor)
    }

    fn texture_create_view_texture(
        this: &bevy::render::render_resource::Texture,
        desc: &wgpu::TextureViewDescriptor,
    ) -> bevy::render::render_resource::TextureView
    where
        Self: Sized,
    {
        Inner::texture_create_view_texture(this, desc)
    }

    fn texture_create_view_wgpu(
        this: &wgpu::Texture,
        desc: &wgpu::TextureViewDescriptor<'_>,
    ) -> wgpu::TextureView
    where
        Self: Sized,
    {
        Inner::texture_create_view_wgpu(this, desc)
    }

    fn texture_cube(
        sample_type: wgpu::TextureSampleType,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized,
    {
        Inner::texture_cube(sample_type)
    }

    fn texture_cube_array(
        sample_type: wgpu::TextureSampleType,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized,
    {
        Inner::texture_cube_array(sample_type)
    }

    fn texture_depth_2d() -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized,
    {
        Inner::texture_depth_2d()
    }

    fn texture_depth_2d_multisampled() -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized,
    {
        Inner::texture_depth_2d_multisampled()
    }

    fn texture_format(this: &wgpu::Texture) -> wgpu::TextureFormat
    where
        Self: Sized,
    {
        Inner::texture_format(this)
    }

    fn texture_format_bevy_default<S: bevy::image::BevyDefault>() -> S
    where
        Self: Sized,
    {
        Inner::texture_format_bevy_default::<S>()
    }

    fn texture_format_block_copy_size(
        this: &wgpu::TextureFormat,
        aspect: Option<wgpu::TextureAspect>,
    ) -> Option<u32>
    where
        Self: Sized,
    {
        Inner::texture_format_block_copy_size(this, aspect)
    }

    fn texture_format_block_dimensions(this: &wgpu::TextureFormat) -> (u32, u32)
    where
        Self: Sized,
    {
        Inner::texture_format_block_dimensions(this)
    }

    fn texture_format_feature_flags_sample_count_supported(
        this: &wgpu::TextureFormatFeatureFlags,
        count: u32,
    ) -> bool
    where
        Self: Sized,
    {
        Inner::texture_format_feature_flags_sample_count_supported(this, count)
    }

    fn texture_format_pixel_size<S: ?Sized + bevy::image::TextureFormatPixelInfo>(
        this: &S,
    ) -> Result<usize, bevy::image::TextureAccessError>
    where
        Self: Sized,
    {
        Inner::texture_format_pixel_size::<S>(this)
    }

    fn texture_height(this: &wgpu::Texture) -> u32
    where
        Self: Sized,
    {
        Inner::texture_height(this)
    }

    fn texture_id(
        this: &bevy::render::render_resource::Texture,
    ) -> bevy::render::render_resource::TextureId
    where
        Self: Sized,
    {
        Inner::texture_id(this)
    }

    fn texture_mip_level_count(this: &wgpu::Texture) -> u32
    where
        Self: Sized,
    {
        Inner::texture_mip_level_count(this)
    }

    fn texture_sample_count(this: &wgpu::Texture) -> u32
    where
        Self: Sized,
    {
        Inner::texture_sample_count(this)
    }

    fn texture_size(this: &wgpu::Texture) -> wgpu::Extent3d
    where
        Self: Sized,
    {
        Inner::texture_size(this)
    }

    fn texture_storage_2d(
        format: wgpu::TextureFormat,
        access: wgpu::StorageTextureAccess,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized,
    {
        Inner::texture_storage_2d(format, access)
    }

    fn texture_storage_2d_array(
        format: wgpu::TextureFormat,
        access: wgpu::StorageTextureAccess,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized,
    {
        Inner::texture_storage_2d_array(format, access)
    }

    fn texture_storage_3d(
        format: wgpu::TextureFormat,
        access: wgpu::StorageTextureAccess,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized,
    {
        Inner::texture_storage_3d(format, access)
    }

    fn texture_usage(this: &wgpu::Texture) -> wgpu::TextureUsages
    where
        Self: Sized,
    {
        Inner::texture_usage(this)
    }

    fn texture_usages_bits(this: &wgpu::TextureUsages) -> u32
    where
        Self: Sized,
    {
        Inner::texture_usages_bits(this)
    }

    fn texture_usages_contains(this: &wgpu::TextureUsages, other: wgpu::TextureUsages) -> bool
    where
        Self: Sized,
    {
        Inner::texture_usages_contains(this, other)
    }

    fn texture_usages_from_camera3d_depth_texture_usage(
        value: bevy::camera::Camera3dDepthTextureUsage,
    ) -> wgpu::TextureUsages
    where
        Self: Sized,
    {
        Inner::texture_usages_from_camera3d_depth_texture_usage(value)
    }

    fn texture_view_id(
        this: &bevy::render::render_resource::TextureView,
    ) -> bevy::render::render_resource::TextureViewId
    where
        Self: Sized,
    {
        Inner::texture_view_id(this)
    }

    fn texture_width(this: &wgpu::Texture) -> u32
    where
        Self: Sized,
    {
        Inner::texture_width(this)
    }

    fn tracked_render_pass_draw<'a>(
        this: &mut bevy::render::render_phase::TrackedRenderPass<'a>,
        vertices: core::ops::Range<u32>,
        instances: core::ops::Range<u32>,
    ) where
        Self: Sized,
    {
        Inner::tracked_render_pass_draw(this, vertices, instances)
    }

    fn tracked_render_pass_draw_indexed<'a>(
        this: &mut bevy::render::render_phase::TrackedRenderPass<'a>,
        indices: core::ops::Range<u32>,
        base_vertex: i32,
        instances: core::ops::Range<u32>,
    ) where
        Self: Sized,
    {
        Inner::tracked_render_pass_draw_indexed(this, indices, base_vertex, instances)
    }

    fn tracked_render_pass_new<'a>(
        device: &bevy::render::renderer::RenderDevice,
        pass: wgpu::RenderPass<'a>,
    ) -> bevy::render::render_phase::TrackedRenderPass<'a>
    where
        Self: Sized,
    {
        Inner::tracked_render_pass_new(device, pass)
    }

    fn tracked_render_pass_set_bind_group<'a>(
        this: &mut bevy::render::render_phase::TrackedRenderPass<'a>,
        index: usize,
        bind_group: &'a bevy::render::render_resource::BindGroup,
        dynamic_uniform_indices: &[u32],
    ) where
        Self: Sized,
    {
        Inner::tracked_render_pass_set_bind_group(this, index, bind_group, dynamic_uniform_indices)
    }

    fn tracked_render_pass_set_camera_viewport<'a>(
        this: &mut bevy::render::render_phase::TrackedRenderPass<'a>,
        viewport: &bevy::camera::Viewport,
    ) where
        Self: Sized,
    {
        Inner::tracked_render_pass_set_camera_viewport(this, viewport)
    }

    fn tracked_render_pass_set_index_buffer<'a>(
        this: &mut bevy::render::render_phase::TrackedRenderPass<'a>,
        buffer_slice: bevy::render::render_resource::BufferSlice<'a>,
        index_format: wgpu::IndexFormat,
    ) where
        Self: Sized,
    {
        Inner::tracked_render_pass_set_index_buffer(this, buffer_slice, index_format)
    }

    fn tracked_render_pass_set_render_pipeline<'a>(
        this: &mut bevy::render::render_phase::TrackedRenderPass<'a>,
        pipeline: &'a bevy::render::render_resource::RenderPipeline,
    ) where
        Self: Sized,
    {
        Inner::tracked_render_pass_set_render_pipeline(this, pipeline)
    }

    fn tracked_render_pass_set_scissor_rect<'a>(
        this: &mut bevy::render::render_phase::TrackedRenderPass<'a>,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    ) where
        Self: Sized,
    {
        Inner::tracked_render_pass_set_scissor_rect(this, x, y, width, height)
    }

    fn tracked_render_pass_set_vertex_buffer<'a>(
        this: &mut bevy::render::render_phase::TrackedRenderPass<'a>,
        slot_index: usize,
        buffer_slice: bevy::render::render_resource::BufferSlice<'a>,
    ) where
        Self: Sized,
    {
        Inner::tracked_render_pass_set_vertex_buffer(this, slot_index, buffer_slice)
    }

    fn tracked_render_pass_set_viewport<'a>(
        this: &mut bevy::render::render_phase::TrackedRenderPass<'a>,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        min_depth: f32,
        max_depth: f32,
    ) where
        Self: Sized,
    {
        Inner::tracked_render_pass_set_viewport(this, x, y, width, height, min_depth, max_depth)
    }

    fn u_vec2_to_extents<S: bevy::image::ToExtents>(this: S) -> wgpu::Extent3d
    where
        Self: Sized,
    {
        Inner::u_vec2_to_extents::<S>(this)
    }

    fn uniform_buffer<T: bevy::render::render_resource::ShaderType>(
        has_dynamic_offset: bool,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized,
    {
        Inner::uniform_buffer::<T>(has_dynamic_offset)
    }

    fn uniform_buffer_binding<
        'this,
        T: bevy::render::render_resource::ShaderType
            + bevy::render::render_resource::encase::internal::WriteInto,
    >(
        this: &'this bevy::render::render_resource::UniformBuffer<T>,
    ) -> Option<wgpu::BindingResource<'this>>
    where
        Self: Sized,
    {
        Inner::uniform_buffer_binding::<T>(this)
    }

    fn uniform_buffer_buffer<
        T: bevy::render::render_resource::ShaderType
            + bevy::render::render_resource::encase::internal::WriteInto,
    >(
        this: &bevy::render::render_resource::UniformBuffer<T>,
    ) -> Option<&bevy::render::render_resource::Buffer>
    where
        Self: Sized,
    {
        Inner::uniform_buffer_buffer::<T>(this)
    }

    fn uniform_buffer_from<T: bevy::render::render_resource::ShaderType>(
        value: T,
    ) -> bevy::render::render_resource::UniformBuffer<T>
    where
        Self: Sized,
    {
        Inner::uniform_buffer_from::<T>(value)
    }

    fn uniform_buffer_get<
        T: bevy::render::render_resource::ShaderType
            + bevy::render::render_resource::encase::internal::WriteInto,
    >(
        this: &bevy::render::render_resource::UniformBuffer<T>,
    ) -> &T
    where
        Self: Sized,
    {
        Inner::uniform_buffer_get::<T>(this)
    }

    fn uniform_buffer_set<
        T: bevy::render::render_resource::ShaderType
            + bevy::render::render_resource::encase::internal::WriteInto,
    >(
        this: &mut bevy::render::render_resource::UniformBuffer<T>,
        value: T,
    ) where
        Self: Sized,
    {
        Inner::uniform_buffer_set::<T>(this, value)
    }

    fn uniform_buffer_sized(
        has_dynamic_offset: bool,
        min_binding_size: Option<core::num::NonZero<u64>>,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized,
    {
        Inner::uniform_buffer_sized(has_dynamic_offset, min_binding_size)
    }

    fn uniform_buffer_write_buffer<
        T: bevy::render::render_resource::ShaderType
            + bevy::render::render_resource::encase::internal::WriteInto,
    >(
        this: &mut bevy::render::render_resource::UniformBuffer<T>,
        device: &bevy::render::renderer::RenderDevice,
        queue: &bevy::render::renderer::RenderQueue,
    ) where
        Self: Sized,
    {
        Inner::uniform_buffer_write_buffer::<T>(this, device, queue)
    }

    #[cfg(feature = "shader-check")]
    fn unique_arena_iter<T: Eq + core::hash::Hash>(
        this: &naga::UniqueArena<T>,
    ) -> impl DoubleEndedIterator<Item = (naga::Handle<T>, &T)> + ExactSizeIterator
    where
        Self: Sized,
    {
        Inner::unique_arena_iter::<T>(this)
    }

    #[cfg(feature = "shader-check")]
    fn validation_flags_all() -> naga::valid::ValidationFlags
    where
        Self: Sized,
    {
        Inner::validation_flags_all()
    }

    #[cfg(feature = "shader-check")]
    fn validator_new(
        flags: naga::valid::ValidationFlags,
        capabilities: naga::valid::Capabilities,
    ) -> naga::valid::Validator
    where
        Self: Sized,
    {
        Inner::validator_new(flags, capabilities)
    }

    #[cfg(feature = "shader-check")]
    fn validator_validate(
        this: &mut naga::valid::Validator,
        module: &naga::Module,
    ) -> Result<naga::valid::ModuleInfo, naga::WithSpan<naga::valid::ValidationError>>
    where
        Self: Sized,
    {
        Inner::validator_validate(this, module)
    }

    fn vertex_buffer_layout_from_vertex_formats<T: IntoIterator<Item = wgpu::VertexFormat>>(
        step_mode: wgpu::VertexStepMode,
        vertex_formats: T,
    ) -> bevy::mesh::VertexBufferLayout
    where
        Self: Sized,
    {
        Inner::vertex_buffer_layout_from_vertex_formats::<T>(step_mode, vertex_formats)
    }

    fn view_depth_texture_get_attachment<'this>(
        this: &'this bevy::render::view::ViewDepthTexture,
        store: wgpu::StoreOp,
    ) -> wgpu::RenderPassDepthStencilAttachment<'this>
    where
        Self: Sized,
    {
        Inner::view_depth_texture_get_attachment(this, store)
    }

    fn view_depth_texture_view(
        this: &bevy::render::view::ViewDepthTexture,
    ) -> &bevy::render::render_resource::TextureView
    where
        Self: Sized,
    {
        Inner::view_depth_texture_view(this)
    }

    fn view_rangefinder3d_distance(
        this: &bevy::render::render_phase::ViewRangefinder3d,
        position: &bevy::math::Vec3,
    ) -> f32
    where
        Self: Sized,
    {
        Inner::view_rangefinder3d_distance(this, position)
    }

    fn view_target_get_color_attachment<'this>(
        this: &'this bevy::render::view::ViewTarget,
    ) -> wgpu::RenderPassColorAttachment<'this>
    where
        Self: Sized,
    {
        Inner::view_target_get_color_attachment(this)
    }

    fn view_target_main_texture(
        this: &bevy::render::view::ViewTarget,
    ) -> &bevy::render::render_resource::Texture
    where
        Self: Sized,
    {
        Inner::view_target_main_texture(this)
    }

    fn view_target_main_texture_format(this: &bevy::render::view::ViewTarget) -> wgpu::TextureFormat
    where
        Self: Sized,
    {
        Inner::view_target_main_texture_format(this)
    }

    fn view_target_main_texture_view(
        this: &bevy::render::view::ViewTarget,
    ) -> &bevy::render::render_resource::TextureView
    where
        Self: Sized,
    {
        Inner::view_target_main_texture_view(this)
    }

    fn view_target_out_texture_color_attachment<'this>(
        this: &'this bevy::render::view::ViewTarget,
        clear_color: Option<bevy::color::LinearRgba>,
    ) -> wgpu::RenderPassColorAttachment<'this>
    where
        Self: Sized,
    {
        Inner::view_target_out_texture_color_attachment(this, clear_color)
    }

    fn view_target_out_texture_view_format(
        this: &bevy::render::view::ViewTarget,
    ) -> wgpu::TextureFormat
    where
        Self: Sized,
    {
        Inner::view_target_out_texture_view_format(this)
    }

    fn view_target_post_process_write<'this>(
        this: &'this bevy::render::view::ViewTarget,
    ) -> bevy::render::view::PostProcessWrite<'this>
    where
        Self: Sized,
    {
        Inner::view_target_post_process_write(this)
    }

    fn view_visibility_get(this: bevy::camera::visibility::ViewVisibility) -> bool
    where
        Self: Sized,
    {
        Inner::view_visibility_get(this)
    }

    fn visible_entities_len(
        this: &bevy::camera::visibility::VisibleEntities,
        type_id: core::any::TypeId,
    ) -> usize
    where
        Self: Sized,
    {
        Inner::visible_entities_len(this, type_id)
    }
}
