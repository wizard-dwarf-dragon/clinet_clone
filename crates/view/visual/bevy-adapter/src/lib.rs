//! The Bevy adapter: implements the rendering interface ([`renderer::Renderer`]) by translating
//! each call into Bevy's own work.
//!
//! Bevy's rendering code reads Bevy resources, so the adapter's translation of a light call is to
//! deliver the records into its resource [`SceneLight`], which that code reads. A call made by the
//! game is taken by [`BevyAdapter`] and put in the [`Inbox`]; the adapter's plugin schedules its
//! two delivery steps, which take the calls out and write [`SceneLight`]
//! (renderer-interface.md, section 3d).
//!
//! The calls that describe the world's objects go into the adapter's world table
//! (`world_table`), which the [`Inbox`] holds beside the light. Bevy's render world takes the
//! changes out once a frame and keeps the table on the graphics card, where the picker chooses what
//! each slice of the sun's shadow map needs (`picker`, `near_slices`) and the map is drawn from its
//! lists (`near_map`; docs/architecture/l3-sun-shadows.md). Shaders read it through [`NearMap`], and
//! with it the frame's wind, which moves plants by the one sway law (`wind_hook.wgsl`).
//!
//! The world's picture holds light until the adapter's end step (`end_step`): exposure, tone curve and
//! the one conversion to screen brightness (docs/architecture/picture-in-light.md).
//!
//! The adapter cannot know where in the game's frame its calls are made, so program start-up
//! hands it one [`Slot`] per delivery step: the place in the frame, after the call is made and
//! before anything reads the delivered light, where the step runs. Make the pair with [`new`]: the
//! adapter goes to the game behind the interface, the plugin into the Bevy app.

// The adapter makes Bevy's own rendering calls; clippy.toml forbids them everywhere except here and
// in the renderer feeder.
#![allow(clippy::disallowed_methods)]

use std::sync::{Arc, Mutex, PoisonError};

use bevy::ecs::intern::Interned;
use bevy::ecs::schedule::{ScheduleLabel, SystemSet};
use bevy::prelude::*;
use render_records::{
    CameraView, CreateError, FrameLight, FrameWeather, InstanceChange, InstanceData,
    InstanceHandle, LightTable, MaterialData, MaterialHandle, MeshHandle, SkySource, TextureHandle,
};
use renderer::{MeshData, Meter, Renderer, TextureData};

mod bounced_light;
mod end_step;
mod eye;
mod near_map;
mod near_slices;
mod picker;
mod world_table;

pub use bounced_light::BouncedLightSeen;
pub use end_step::{EndStep, EndStepLabel, Metered};
pub use near_map::NearMap;
pub use picker::NearMapLabel;

/// The frame's light as the adapter delivered it: what Bevy's rendering code reads (the light
/// packer, the fog effects, the sky, the clouds, the water).
#[derive(Resource, Default)]
pub struct SceneLight {
    /// Sun, sky, fog and the directional shadow's weight.
    pub frame: FrameLight,
    /// Every point light, nearest the camera first.
    pub table: LightTable,
}

impl SceneLight {
    /// The delivered sun's direction, toward the sun.
    pub fn to_sun(&self) -> Vec3 {
        Vec3::from_array(self.frame.sun.direction)
    }

    /// Whether the delivered sun sends any light: part of its disc is above the horizon. Its
    /// shadow is in the near map exactly then, unless the moon is higher.
    pub fn sun_shines(&self) -> bool {
        let sun = &self.frame.sun;
        sun.strength > 0.0 && sun.colour.iter().any(|c| *c > 0.0)
    }

    /// The delivered moon's direction, toward the moon.
    pub fn to_moon(&self) -> Vec3 {
        Vec3::from_array(self.frame.moon.direction)
    }

    /// The travel direction of the body above the horizon (the sun by day, the moon by night):
    /// the body the one shadow map holds, and the light the water body still lights by until W3.
    /// The CPU twin of `scene::shadow_travel()`.
    pub fn shadow_travel(&self) -> Vec3 {
        let f = &self.frame;
        let body = if f.sun.direction[1] > 0.0 {
            &f.sun
        } else {
            &f.moon
        };
        -Vec3::from_array(body.direction)
    }
}

/// The calls taken by the adapter and not yet delivered into Bevy's world.
#[derive(Default)]
struct Pending {
    sky: Option<([f32; 3], SkySource, SkySource)>,
    light: Option<(FrameLight, LightTable)>,
    view: Option<CameraView>,
    weather: Option<FrameWeather>,
    world: world_table::WorldTable,
}

/// What the adapter and its delivery steps share: the calls taken, not yet delivered.
#[derive(Resource, Clone, Default)]
struct Inbox(Arc<Mutex<Pending>>);

impl Inbox {
    fn with<T>(&self, f: impl FnOnce(&mut Pending) -> T) -> T {
        f(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// The adapter the game calls, behind the interface.
pub struct BevyAdapter {
    inbox: Inbox,
}

/// A place in the frame where a delivery step runs: a schedule, and a system set in it that the
/// game orders after the call it delivers and before every reader of what it delivers.
#[derive(Clone, Copy, Debug)]
pub struct Slot {
    /// The schedule the step runs in.
    pub schedule: Interned<dyn ScheduleLabel>,
    /// The set the step runs in.
    pub set: Interned<dyn SystemSet>,
}

impl From<(Interned<dyn ScheduleLabel>, Interned<dyn SystemSet>)> for Slot {
    fn from((schedule, set): (Interned<dyn ScheduleLabel>, Interned<dyn SystemSet>)) -> Self {
        Self { schedule, set }
    }
}

impl Slot {
    /// The place `set` holds in `schedule`.
    pub fn new(schedule: impl ScheduleLabel, set: impl SystemSet) -> Self {
        Self {
            schedule: schedule.intern(),
            set: set.intern(),
        }
    }
}

/// Adds the adapter's side to a Bevy app: the [`Inbox`], [`SceneLight`], the two delivery steps,
/// each in the slot it was given, and the world table on the graphics card.
pub struct BevyAdapterPlugin {
    inbox: Inbox,
    sky: Slot,
    light: Slot,
    meter: Option<Meter>,
}

impl BevyAdapterPlugin {
    /// Checks every frame that the calls add up: what `meter` counted at the interface is what the
    /// world table holds. A difference is logged as an error.
    pub fn checked_by(mut self, meter: Meter) -> Self {
        self.meter = Some(meter);
        self
    }
}

/// The adapter and its plugin, sharing one inbox. `sky` is where the delivery of
/// [`Renderer::submit_sky`] runs, `light` where the delivery of [`Renderer::submit_light`] runs.
pub fn new(sky: Slot, light: Slot) -> (BevyAdapter, BevyAdapterPlugin) {
    let inbox = Inbox::default();
    (
        BevyAdapter {
            inbox: inbox.clone(),
        },
        BevyAdapterPlugin {
            inbox,
            sky,
            light,
            meter: None,
        },
    )
}

impl Plugin for BevyAdapterPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(self.inbox.clone())
            .init_resource::<SceneLight>()
            // No light of Bevy's own casts (the near map answers): its shadow picture stays one texel.
            .insert_resource(bevy::light::DirectionalLightShadowMap { size: 1 })
            .add_systems(PreStartup, (near_map::make, bounced_light::make))
            .add_systems(self.sky.schedule, deliver_sky.in_set(self.sky.set))
            .add_systems(self.light.schedule, deliver_light.in_set(self.light.set));
    }

    /// Bevy's render world exists only once its render plugin is built, and a program may add that
    /// one after ours; by `finish` every plugin is built.
    fn finish(&self, app: &mut App) {
        // A program without shaders draws nothing that sways, and lights nothing.
        if app.world().contains_resource::<Assets<Shader>>() {
            bevy::shader::load_shader_library!(app, "wind_hook.wgsl");
            bevy::shader::load_shader_library!(app, "light_hook.wgsl");
            bevy::shader::load_shader_library!(app, "bounced_light/light_grid_rows.wgsl");
            bevy::shader::load_shader_library!(app, "bounced_light/light_grid.wgsl");
        }
        picker::build(app, self.inbox.clone(), self.meter.clone());
        end_step::build(app);
    }
}

impl Renderer for BevyAdapter {
    fn submit_sky(&mut self, sky: [f32; 3], sun: SkySource, moon: SkySource) {
        self.inbox.with(|p| p.sky = Some((sky, sun, moon)));
    }

    fn submit_light(&mut self, light: FrameLight, lights: LightTable) {
        self.inbox.with(|p| p.light = Some((light, lights)));
    }

    fn submit_view(&mut self, view: CameraView) {
        self.inbox.with(|p| p.view = Some(view));
    }

    fn submit_weather(&mut self, weather: FrameWeather) {
        self.inbox.with(|p| p.weather = Some(weather));
    }

    fn create_mesh(&mut self, mesh: MeshData) -> Result<MeshHandle, CreateError> {
        self.inbox.with(|p| p.world.create_mesh(mesh))
    }

    fn create_texture(&mut self, texture: TextureData) -> Result<TextureHandle, CreateError> {
        self.inbox.with(|p| p.world.create_texture(texture))
    }

    fn create_material(&mut self, material: MaterialData) -> Result<MaterialHandle, CreateError> {
        self.inbox.with(|p| p.world.create_material(material))
    }

    fn create_instance(&mut self, instance: InstanceData) -> Result<InstanceHandle, CreateError> {
        self.inbox.with(|p| p.world.create_instance(instance))
    }

    fn update_instance(&mut self, instance: InstanceHandle, change: InstanceChange) {
        self.inbox
            .with(|p| p.world.update_instance(instance, change));
    }

    fn release_mesh(&mut self, mesh: MeshHandle) {
        self.inbox.with(|p| p.world.release_mesh(mesh));
    }

    fn release_texture(&mut self, texture: TextureHandle) {
        self.inbox.with(|p| p.world.release_texture(texture));
    }

    fn release_material(&mut self, material: MaterialHandle) {
        self.inbox.with(|p| p.world.release_material(material));
    }

    fn release_instance(&mut self, instance: InstanceHandle) {
        self.inbox.with(|p| p.world.release_instance(instance));
    }

    // Every rendering call the game makes: each one makes Bevy's (or wgpu's) own call.

    fn adapter_get_downlevel_capabilities(this: &wgpu::Adapter) -> wgpu::DownlevelCapabilities
    where
        Self: Sized,
    {
        wgpu::Adapter::get_downlevel_capabilities(this)
    }

    fn adapter_get_texture_format_features(
        this: &wgpu::Adapter,
        format: wgpu::TextureFormat,
    ) -> wgpu::TextureFormatFeatures
    where
        Self: Sized,
    {
        wgpu::Adapter::get_texture_format_features(this, format)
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
        <S as bevy::gizmos::AppGizmoBuilder>::init_gizmo_group::<Config>(this)
    }

    fn backend_to_str(this: wgpu::Backend) -> &'static str
    where
        Self: Sized,
    {
        wgpu::Backend::to_str(this)
    }

    fn bind_group_entries_sequential<'b, const N: usize>(
        resources: impl bevy::render::render_resource::IntoBindingArray<'b, N>,
    ) -> bevy::render::render_resource::BindGroupEntries<'b, N>
    where
        Self: Sized,
    {
        bevy::render::render_resource::BindGroupEntries::sequential(resources)
    }

    fn bind_group_entries_single<'b>(
        resource: impl bevy::render::render_resource::IntoBinding<'b>,
    ) -> [wgpu::BindGroupEntry<'b>; 1]
    where
        Self: Sized,
    {
        bevy::render::render_resource::BindGroupEntries::single(resource)
    }

    fn bind_group_entries_with_indices<'b, const N: usize>(
        indexed_resources: impl bevy::render::render_resource::IntoIndexedBindingArray<'b, N>,
    ) -> bevy::render::render_resource::BindGroupEntries<'b, N>
    where
        Self: Sized,
    {
        bevy::render::render_resource::BindGroupEntries::with_indices(indexed_resources)
    }

    fn bind_group_layout_descriptor_new(
        label: impl Into<std::borrow::Cow<'static, str>>,
        entries: &[wgpu::BindGroupLayoutEntry],
    ) -> bevy::render::render_resource::BindGroupLayoutDescriptor
    where
        Self: Sized,
    {
        bevy::render::render_resource::BindGroupLayoutDescriptor::new(label, entries)
    }

    fn bind_group_layout_entries_sequential<const N: usize>(
        default_visibility: wgpu::ShaderStages,
        entries_ext: impl bevy::render::render_resource::IntoBindGroupLayoutEntryBuilderArray<N>,
    ) -> bevy::render::render_resource::BindGroupLayoutEntries<N>
    where
        Self: Sized,
    {
        bevy::render::render_resource::BindGroupLayoutEntries::sequential(
            default_visibility,
            entries_ext,
        )
    }

    fn bind_group_layout_entries_single(
        visibility: wgpu::ShaderStages,
        resource: impl bevy::render::render_resource::IntoBindGroupLayoutEntryBuilder,
    ) -> [wgpu::BindGroupLayoutEntry; 1]
    where
        Self: Sized,
    {
        bevy::render::render_resource::BindGroupLayoutEntries::single(visibility, resource)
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
        bevy::render::render_resource::BindGroupLayoutEntries::with_indices(
            default_visibility,
            indexed_entries,
        )
    }

    fn bind_group_layout_entry_builder_visibility(
        this: bevy::render::render_resource::BindGroupLayoutEntryBuilder,
        visibility: wgpu::ShaderStages,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized,
    {
        bevy::render::render_resource::BindGroupLayoutEntryBuilder::visibility(this, visibility)
    }

    fn binned_render_phase_is_empty<BPI>(
        this: &bevy::render::render_phase::BinnedRenderPhase<BPI>,
    ) -> bool
    where
        Self: Sized,
        BPI: bevy::render::render_phase::BinnedPhaseItem,
    {
        bevy::render::render_phase::BinnedRenderPhase::is_empty(this)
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
        bevy::render::render_phase::BinnedRenderPhase::render(this, render_pass, world, view)
    }

    fn buffer_as_entire_binding<'this>(this: &'this wgpu::Buffer) -> wgpu::BindingResource<'this>
    where
        Self: Sized,
    {
        wgpu::Buffer::as_entire_binding(this)
    }

    fn buffer_id(
        this: &bevy::render::render_resource::Buffer,
    ) -> bevy::render::render_resource::BufferId
    where
        Self: Sized,
    {
        bevy::render::render_resource::Buffer::id(this)
    }

    fn buffer_size(this: &wgpu::Buffer) -> wgpu::BufferAddress
    where
        Self: Sized,
    {
        wgpu::Buffer::size(this)
    }

    fn buffer_slice<'this>(
        this: &'this bevy::render::render_resource::Buffer,
        bounds: impl core::ops::RangeBounds<wgpu::BufferAddress>,
    ) -> bevy::render::render_resource::BufferSlice<'this>
    where
        Self: Sized,
    {
        bevy::render::render_resource::Buffer::slice(this, bounds)
    }

    fn buffer_slice_get_mapped_range<'a>(this: &wgpu::BufferSlice<'a>) -> wgpu::BufferView
    where
        Self: Sized,
    {
        wgpu::BufferSlice::get_mapped_range(this)
    }

    fn buffer_slice_map_async<'a>(
        this: &wgpu::BufferSlice<'a>,
        mode: wgpu::MapMode,
        callback: impl FnOnce(Result<(), wgpu::BufferAsyncError>) + wgpu::WasmNotSend + 'static,
    ) where
        Self: Sized,
    {
        wgpu::BufferSlice::map_async(this, mode, callback)
    }

    fn buffer_unmap(this: &bevy::render::render_resource::Buffer)
    where
        Self: Sized,
    {
        bevy::render::render_resource::Buffer::unmap(this)
    }

    #[cfg(feature = "shader-check")]
    fn capabilities_all() -> naga::valid::Capabilities
    where
        Self: Sized,
    {
        naga::valid::Capabilities::all()
    }

    fn cascade_shadow_config_builder_build(
        this: &bevy::light::CascadeShadowConfigBuilder,
    ) -> bevy::light::CascadeShadowConfig
    where
        Self: Sized,
    {
        bevy::light::CascadeShadowConfigBuilder::build(this)
    }

    fn color_writes_empty() -> wgpu::ColorWrites
    where
        Self: Sized,
    {
        wgpu::ColorWrites::empty()
    }

    fn command_encoder_begin_compute_pass<'encoder>(
        this: &'encoder mut wgpu::CommandEncoder,
        desc: &wgpu::ComputePassDescriptor<'_>,
    ) -> wgpu::ComputePass<'encoder>
    where
        Self: Sized,
    {
        wgpu::CommandEncoder::begin_compute_pass(this, desc)
    }

    fn command_encoder_begin_render_pass<'encoder>(
        this: &'encoder mut wgpu::CommandEncoder,
        desc: &wgpu::RenderPassDescriptor<'_>,
    ) -> wgpu::RenderPass<'encoder>
    where
        Self: Sized,
    {
        wgpu::CommandEncoder::begin_render_pass(this, desc)
    }

    fn command_encoder_clear_buffer(
        this: &mut wgpu::CommandEncoder,
        buffer: &wgpu::Buffer,
        offset: wgpu::BufferAddress,
        size: Option<wgpu::BufferAddress>,
    ) where
        Self: Sized,
    {
        wgpu::CommandEncoder::clear_buffer(this, buffer, offset, size)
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
        wgpu::CommandEncoder::copy_buffer_to_buffer(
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
        wgpu::CommandEncoder::copy_texture_to_buffer(this, source, destination, copy_size)
    }

    fn command_encoder_copy_texture_to_texture(
        this: &mut wgpu::CommandEncoder,
        source: wgpu::TexelCopyTextureInfo<'_>,
        destination: wgpu::TexelCopyTextureInfo<'_>,
        copy_size: wgpu::Extent3d,
    ) where
        Self: Sized,
    {
        wgpu::CommandEncoder::copy_texture_to_texture(this, source, destination, copy_size)
    }

    fn command_encoder_finish(this: wgpu::CommandEncoder) -> wgpu::CommandBuffer
    where
        Self: Sized,
    {
        wgpu::CommandEncoder::finish(this)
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
        wgpu::CommandEncoder::resolve_query_set(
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
        naga_oil::compose::Composer::add_composable_module(this, desc)
    }

    #[cfg(feature = "shader-check")]
    fn composer_contains_module(this: &naga_oil::compose::Composer, module_name: &str) -> bool
    where
        Self: Sized,
    {
        naga_oil::compose::Composer::contains_module(this, module_name)
    }

    #[cfg(feature = "shader-check")]
    fn composer_make_naga_module(
        this: &mut naga_oil::compose::Composer,
        desc: naga_oil::compose::NagaModuleDescriptor,
    ) -> Result<naga::Module, naga_oil::compose::ComposerError>
    where
        Self: Sized,
    {
        naga_oil::compose::Composer::make_naga_module(this, desc)
    }

    #[cfg(feature = "shader-check")]
    fn composer_non_validating() -> naga_oil::compose::Composer
    where
        Self: Sized,
    {
        naga_oil::compose::Composer::non_validating()
    }

    #[cfg(feature = "shader-check")]
    fn composer_with_capabilities(
        this: naga_oil::compose::Composer,
        capabilities: naga::valid::Capabilities,
    ) -> naga_oil::compose::Composer
    where
        Self: Sized,
    {
        naga_oil::compose::Composer::with_capabilities(this, capabilities)
    }

    fn compressed_image_formats_contains(
        this: &bevy::image::CompressedImageFormats,
        other: bevy::image::CompressedImageFormats,
    ) -> bool
    where
        Self: Sized,
    {
        bevy::image::CompressedImageFormats::contains(this, other)
    }

    fn compute_pass_dispatch_workgroups(this: &mut wgpu::ComputePass<'_>, x: u32, y: u32, z: u32)
    where
        Self: Sized,
    {
        wgpu::ComputePass::dispatch_workgroups(this, x, y, z)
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
        wgpu::ComputePass::set_bind_group::<BG>(this, index, bind_group, offsets)
    }

    fn compute_pass_set_pipeline(this: &mut wgpu::ComputePass<'_>, pipeline: &wgpu::ComputePipeline)
    where
        Self: Sized,
    {
        wgpu::ComputePass::set_pipeline(this, pipeline)
    }

    fn device_create_query_set(
        this: &wgpu::Device,
        desc: &wgpu::QuerySetDescriptor<'_>,
    ) -> wgpu::QuerySet
    where
        Self: Sized,
    {
        wgpu::Device::create_query_set(this, desc)
    }

    fn device_create_texture(
        this: &wgpu::Device,
        desc: &wgpu::TextureDescriptor<'_>,
    ) -> wgpu::Texture
    where
        Self: Sized,
    {
        wgpu::Device::create_texture(this, desc)
    }

    fn device_on_uncaptured_error(
        this: &wgpu::Device,
        handler: std::sync::Arc<dyn wgpu::UncapturedErrorHandler>,
    ) where
        Self: Sized,
    {
        wgpu::Device::on_uncaptured_error(this, handler)
    }

    fn downlevel_flags_all() -> wgpu::DownlevelFlags
    where
        Self: Sized,
    {
        wgpu::DownlevelFlags::all()
    }

    fn downlevel_flags_contains(this: &wgpu::DownlevelFlags, other: wgpu::DownlevelFlags) -> bool
    where
        Self: Sized,
    {
        wgpu::DownlevelFlags::contains(this, other)
    }

    fn downlevel_flags_empty() -> wgpu::DownlevelFlags
    where
        Self: Sized,
    {
        wgpu::DownlevelFlags::empty()
    }

    fn draw_functions_internal_id<P: bevy::render::render_phase::PhaseItem, T: 'static>(
        this: &bevy::render::render_phase::DrawFunctionsInternal<P>,
    ) -> bevy::render::render_phase::DrawFunctionId
    where
        Self: Sized,
    {
        bevy::render::render_phase::DrawFunctionsInternal::id::<T>(this)
    }

    fn draw_functions_read<'this, P: bevy::render::render_phase::PhaseItem>(
        this: &'this bevy::render::render_phase::DrawFunctions<P>,
    ) -> std::sync::RwLockReadGuard<'this, bevy::render::render_phase::DrawFunctionsInternal<P>>
    where
        Self: Sized,
    {
        bevy::render::render_phase::DrawFunctions::read(this)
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
        bevy::render::render_resource::DynamicUniformBuffer::binding(this)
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
        bevy::render::render_resource::DynamicUniformBuffer::buffer(this)
    }

    fn dynamic_uniform_buffer_clear<
        T: bevy::render::render_resource::ShaderType
            + bevy::render::render_resource::encase::internal::WriteInto,
    >(
        this: &mut bevy::render::render_resource::DynamicUniformBuffer<T>,
    ) where
        Self: Sized,
    {
        bevy::render::render_resource::DynamicUniformBuffer::clear(this)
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
        bevy::render::render_resource::DynamicUniformBuffer::push(this, value)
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
        bevy::render::render_resource::DynamicUniformBuffer::write_buffer(this, device, queue)
    }

    #[cfg(feature = "egui")]
    fn egui_context_get_mut(this: &mut bevy_egui::EguiContext) -> &mut bevy_egui::egui::Context
    where
        Self: Sized,
    {
        bevy_egui::EguiContext::get_mut(this)
    }

    #[cfg(feature = "egui")]
    fn egui_contexts_ctx_mut<'this>(
        this: &'this mut bevy_egui::EguiContexts<'_, '_>,
    ) -> Result<&'this mut bevy_egui::egui::Context, bevy::ecs::query::QuerySingleError>
    where
        Self: Sized,
    {
        bevy_egui::EguiContexts::ctx_mut(this)
    }

    fn extended_material_bind_group_layout_entries<S: bevy::render::render_resource::AsBindGroup>(
        render_device: &bevy::render::renderer::RenderDevice,
        force_no_bindless: bool,
    ) -> Vec<wgpu::BindGroupLayoutEntry>
    where
        Self: Sized,
    {
        <S as bevy::render::render_resource::AsBindGroup>::bind_group_layout_entries(
            render_device,
            force_no_bindless,
        )
    }

    fn extended_material_vertex_shader<S: bevy::pbr::Material>() -> bevy::shader::ShaderRef
    where
        Self: Sized,
    {
        <S as bevy::pbr::Material>::vertex_shader()
    }

    fn extracted_view_rangefinder3d(
        this: &bevy::render::view::ExtractedView,
    ) -> bevy::render::render_phase::ViewRangefinder3d
    where
        Self: Sized,
    {
        bevy::render::view::ExtractedView::rangefinder3d(this)
    }

    fn features_contains(this: wgpu::Features, other: wgpu::Features) -> bool
    where
        Self: Sized,
    {
        wgpu::Features::contains(this, other)
    }

    fn frustum_from_clip_from_world(
        clip_from_world: &bevy::math::Mat4,
    ) -> bevy::camera::primitives::Frustum
    where
        Self: Sized,
    {
        bevy::camera::primitives::Frustum::from_clip_from_world(clip_from_world)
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
        bevy::camera::primitives::Frustum::intersects_obb(
            this,
            aabb,
            world_from_local,
            intersect_near,
            intersect_far,
        )
    }

    fn frustum_intersects_sphere(
        this: &bevy::camera::primitives::Frustum,
        sphere: &bevy::camera::primitives::Sphere,
        intersect_far: bool,
    ) -> bool
    where
        Self: Sized,
    {
        bevy::camera::primitives::Frustum::intersects_sphere(this, sphere, intersect_far)
    }

    fn fullscreen_shader_to_vertex_state(
        this: &bevy::core_pipeline::FullscreenShader,
    ) -> bevy::render::render_resource::VertexState
    where
        Self: Sized,
    {
        bevy::core_pipeline::FullscreenShader::to_vertex_state(this)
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
        naga_oil::compose::get_preprocessor_data(source)
    }

    fn gizmo_config_store_config_mut<T: bevy::gizmos::config::GizmoConfigGroup>(
        this: &mut bevy::gizmos::config::GizmoConfigStore,
    ) -> (&mut bevy::gizmos::config::GizmoConfig, &mut T)
    where
        Self: Sized,
    {
        bevy::gizmos::config::GizmoConfigStore::config_mut::<T>(this)
    }

    fn gpu_image_size_2d(this: &bevy::render::texture::GpuImage) -> bevy::math::UVec2
    where
        Self: Sized,
    {
        bevy::render::texture::GpuImage::size_2d(this)
    }

    fn instance_generate_report(this: &wgpu::Instance) -> Option<wgpu::wgc::global::GlobalReport>
    where
        Self: Sized,
    {
        wgpu::Instance::generate_report(this)
    }

    fn main_entity_from_entity(
        value: bevy::ecs::entity::Entity,
    ) -> bevy::render::sync_world::MainEntity
    where
        Self: Sized,
    {
        <bevy::render::sync_world::MainEntity as From<bevy::ecs::entity::Entity>>::from(value)
    }

    fn main_entity_id(this: &bevy::render::sync_world::MainEntity) -> bevy::ecs::entity::Entity
    where
        Self: Sized,
    {
        bevy::render::sync_world::MainEntity::id(this)
    }

    fn mesh_allocator_mesh_index_slice<'this>(
        this: &'this bevy::render::mesh::allocator::MeshAllocator,
        mesh_id: &bevy::asset::AssetId<bevy::mesh::Mesh>,
    ) -> Option<bevy::render::mesh::allocator::MeshBufferSlice<'this>>
    where
        Self: Sized,
    {
        bevy::render::mesh::allocator::MeshAllocator::mesh_index_slice(this, mesh_id)
    }

    fn mesh_allocator_mesh_vertex_slice<'this>(
        this: &'this bevy::render::mesh::allocator::MeshAllocator,
        mesh_id: &bevy::asset::AssetId<bevy::mesh::Mesh>,
    ) -> Option<bevy::render::mesh::allocator::MeshBufferSlice<'this>>
    where
        Self: Sized,
    {
        bevy::render::mesh::allocator::MeshAllocator::mesh_vertex_slice(this, mesh_id)
    }

    fn mesh_pipeline_get_view_layout(
        this: &bevy::pbr::MeshPipeline,
        layout_key: bevy::pbr::MeshPipelineViewLayoutKey,
    ) -> &bevy::pbr::MeshPipelineViewLayout
    where
        Self: Sized,
    {
        bevy::pbr::MeshPipeline::get_view_layout(this, layout_key)
    }

    fn mesh_pipeline_key_intersection(
        this: bevy::pbr::MeshPipelineKey,
        other: bevy::pbr::MeshPipelineKey,
    ) -> bevy::pbr::MeshPipelineKey
    where
        Self: Sized,
    {
        bevy::pbr::MeshPipelineKey::intersection(this, other)
    }

    fn mesh_pipeline_view_layout_key_bits(this: &bevy::pbr::MeshPipelineViewLayoutKey) -> u32
    where
        Self: Sized,
    {
        bevy::pbr::MeshPipelineViewLayoutKey::bits(this)
    }

    fn mesh_pipeline_view_layout_key_empty() -> bevy::pbr::MeshPipelineViewLayoutKey
    where
        Self: Sized,
    {
        bevy::pbr::MeshPipelineViewLayoutKey::empty()
    }

    fn mesh_pipeline_view_layout_key_from_msaa(
        value: bevy::render::view::Msaa,
    ) -> bevy::pbr::MeshPipelineViewLayoutKey
    where
        Self: Sized,
    {
        <bevy::pbr::MeshPipelineViewLayoutKey as From<bevy::render::view::Msaa>>::from(value)
    }

    fn mesh_vertex_buffer_layout_attribute_ids(
        this: &bevy::mesh::MeshVertexBufferLayout,
    ) -> &[bevy::mesh::MeshVertexAttributeId]
    where
        Self: Sized,
    {
        bevy::mesh::MeshVertexBufferLayout::attribute_ids(this)
    }

    fn mesh_vertex_buffer_layout_contains(
        this: &bevy::mesh::MeshVertexBufferLayout,
        attribute_id: impl Into<bevy::mesh::MeshVertexAttributeId>,
    ) -> bool
    where
        Self: Sized,
    {
        bevy::mesh::MeshVertexBufferLayout::contains(this, attribute_id)
    }

    fn mesh_vertex_buffer_layout_get_layout(
        this: &bevy::mesh::MeshVertexBufferLayout,
        attribute_descriptors: &[bevy::mesh::VertexAttributeDescriptor],
    ) -> Result<bevy::mesh::VertexBufferLayout, bevy::mesh::MissingVertexAttributeError>
    where
        Self: Sized,
    {
        bevy::mesh::MeshVertexBufferLayout::get_layout(this, attribute_descriptors)
    }

    fn mesh_vertex_buffer_layout_layout(
        this: &bevy::mesh::MeshVertexBufferLayout,
    ) -> &bevy::mesh::VertexBufferLayout
    where
        Self: Sized,
    {
        bevy::mesh::MeshVertexBufferLayout::layout(this)
    }

    fn msaa_samples(this: &bevy::render::view::Msaa) -> u32
    where
        Self: Sized,
    {
        bevy::render::view::Msaa::samples(this)
    }

    fn mut_set_visible<S: ?Sized + bevy::camera::visibility::SetViewVisibility>(this: &mut S)
    where
        Self: Sized,
    {
        <S as bevy::camera::visibility::SetViewVisibility>::set_visible(this)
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
        this.end(pass)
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
        this.end(pass)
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
        this.end(pass)
    }

    fn phase_item_batch_range<S: bevy::render::render_phase::PhaseItem>(
        this: &S,
    ) -> &core::ops::Range<u32>
    where
        Self: Sized,
    {
        <S as bevy::render::render_phase::PhaseItem>::batch_range(this)
    }

    fn pipeline_cache_get_bind_group_layout(
        this: &bevy::render::render_resource::PipelineCache,
        bind_group_layout_descriptor: &bevy::render::render_resource::BindGroupLayoutDescriptor,
    ) -> bevy::render::render_resource::BindGroupLayout
    where
        Self: Sized,
    {
        bevy::render::render_resource::PipelineCache::get_bind_group_layout(
            this,
            bind_group_layout_descriptor,
        )
    }

    fn pipeline_cache_get_compute_pipeline(
        this: &bevy::render::render_resource::PipelineCache,
        id: bevy::render::render_resource::CachedComputePipelineId,
    ) -> Option<&bevy::render::render_resource::ComputePipeline>
    where
        Self: Sized,
    {
        bevy::render::render_resource::PipelineCache::get_compute_pipeline(this, id)
    }

    fn pipeline_cache_get_render_pipeline(
        this: &bevy::render::render_resource::PipelineCache,
        id: bevy::render::render_resource::CachedRenderPipelineId,
    ) -> Option<&bevy::render::render_resource::RenderPipeline>
    where
        Self: Sized,
    {
        bevy::render::render_resource::PipelineCache::get_render_pipeline(this, id)
    }

    fn pipeline_cache_get_render_pipeline_descriptor(
        this: &bevy::render::render_resource::PipelineCache,
        id: bevy::render::render_resource::CachedRenderPipelineId,
    ) -> &bevy::render::render_resource::RenderPipelineDescriptor
    where
        Self: Sized,
    {
        bevy::render::render_resource::PipelineCache::get_render_pipeline_descriptor(this, id)
    }

    fn pipeline_cache_pipelines(
        this: &bevy::render::render_resource::PipelineCache,
    ) -> impl Iterator<Item = &bevy::render::render_resource::CachedPipeline>
    where
        Self: Sized,
    {
        bevy::render::render_resource::PipelineCache::pipelines(this)
    }

    fn pipeline_cache_queue_compute_pipeline(
        this: &bevy::render::render_resource::PipelineCache,
        descriptor: bevy::render::render_resource::ComputePipelineDescriptor,
    ) -> bevy::render::render_resource::CachedComputePipelineId
    where
        Self: Sized,
    {
        bevy::render::render_resource::PipelineCache::queue_compute_pipeline(this, descriptor)
    }

    fn pipeline_cache_queue_render_pipeline(
        this: &bevy::render::render_resource::PipelineCache,
        descriptor: bevy::render::render_resource::RenderPipelineDescriptor,
    ) -> bevy::render::render_resource::CachedRenderPipelineId
    where
        Self: Sized,
    {
        bevy::render::render_resource::PipelineCache::queue_render_pipeline(this, descriptor)
    }

    fn poll_type_wait_indefinitely<T>() -> wgpu::wgt::PollType<T>
    where
        Self: Sized,
    {
        wgpu::wgt::PollType::wait_indefinitely()
    }

    fn queue_get_timestamp_period(this: &wgpu::Queue) -> f32
    where
        Self: Sized,
    {
        wgpu::Queue::get_timestamp_period(this)
    }

    fn queue_submit<I: IntoIterator<Item = wgpu::CommandBuffer>>(
        this: &wgpu::Queue,
        command_buffers: I,
    ) -> wgpu::SubmissionIndex
    where
        Self: Sized,
    {
        wgpu::Queue::submit::<I>(this, command_buffers)
    }

    fn queue_write_buffer(
        this: &wgpu::Queue,
        buffer: &wgpu::Buffer,
        offset: wgpu::BufferAddress,
        data: &[u8],
    ) where
        Self: Sized,
    {
        wgpu::Queue::write_buffer(this, buffer, offset, data)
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
        wgpu::Queue::write_texture(this, texture, data, data_layout, size)
    }

    fn raw_buffer_vec_buffer<T: bytemuck::NoUninit>(
        this: &bevy::render::render_resource::RawBufferVec<T>,
    ) -> Option<&bevy::render::render_resource::Buffer>
    where
        Self: Sized,
    {
        bevy::render::render_resource::RawBufferVec::buffer(this)
    }

    fn raw_buffer_vec_clear<T: bytemuck::NoUninit>(
        this: &mut bevy::render::render_resource::RawBufferVec<T>,
    ) where
        Self: Sized,
    {
        bevy::render::render_resource::RawBufferVec::clear(this)
    }

    fn raw_buffer_vec_is_empty<T: bytemuck::NoUninit>(
        this: &bevy::render::render_resource::RawBufferVec<T>,
    ) -> bool
    where
        Self: Sized,
    {
        bevy::render::render_resource::RawBufferVec::is_empty(this)
    }

    fn raw_buffer_vec_len<T: bytemuck::NoUninit>(
        this: &bevy::render::render_resource::RawBufferVec<T>,
    ) -> usize
    where
        Self: Sized,
    {
        bevy::render::render_resource::RawBufferVec::len(this)
    }

    fn raw_buffer_vec_new<T: bytemuck::NoUninit>(
        buffer_usage: wgpu::BufferUsages,
    ) -> bevy::render::render_resource::RawBufferVec<T>
    where
        Self: Sized,
    {
        bevy::render::render_resource::RawBufferVec::new(buffer_usage)
    }

    fn raw_buffer_vec_push<T: bytemuck::NoUninit>(
        this: &mut bevy::render::render_resource::RawBufferVec<T>,
        value: T,
    ) -> usize
    where
        Self: Sized,
    {
        bevy::render::render_resource::RawBufferVec::push(this, value)
    }

    fn raw_buffer_vec_values_mut<T: bytemuck::NoUninit>(
        this: &mut bevy::render::render_resource::RawBufferVec<T>,
    ) -> &mut Vec<T>
    where
        Self: Sized,
    {
        bevy::render::render_resource::RawBufferVec::values_mut(this)
    }

    fn raw_buffer_vec_write_buffer<T: bytemuck::NoUninit>(
        this: &mut bevy::render::render_resource::RawBufferVec<T>,
        device: &bevy::render::renderer::RenderDevice,
        queue: &bevy::render::renderer::RenderQueue,
    ) where
        Self: Sized,
    {
        bevy::render::render_resource::RawBufferVec::write_buffer(this, device, queue)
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
        <S as bevy::render::diagnostic::RecordDiagnostics>::pass_span(this, pass, name)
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
        <S as bevy::render::diagnostic::RecordDiagnostics>::pass_span(this, pass, name)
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
        <S as bevy::render::diagnostic::RecordDiagnostics>::pass_span(this, pass, name)
    }

    fn render_asset_bytes_per_frame_new(
        max_bytes: usize,
    ) -> bevy::render::render_asset::RenderAssetBytesPerFrame
    where
        Self: Sized,
    {
        bevy::render::render_asset::RenderAssetBytesPerFrame::new(max_bytes)
    }

    fn render_assets_get<A: bevy::render::render_asset::RenderAsset>(
        this: &bevy::render::render_asset::RenderAssets<A>,
        id: impl Into<bevy::asset::AssetId<A::SourceAsset>>,
    ) -> Option<&A>
    where
        Self: Sized,
    {
        bevy::render::render_asset::RenderAssets::get(this, id)
    }

    fn render_assets_get_mut<A: bevy::render::render_asset::RenderAsset>(
        this: &mut bevy::render::render_asset::RenderAssets<A>,
        id: impl Into<bevy::asset::AssetId<A::SourceAsset>>,
    ) -> Option<&mut A>
    where
        Self: Sized,
    {
        bevy::render::render_asset::RenderAssets::get_mut(this, id)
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
        bevy::render::render_phase::RenderBin::entities(this)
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
        bevy::render::renderer::RenderContext::add_command_buffer_generation_task(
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
        bevy::render::renderer::RenderContext::begin_tracked_render_pass(this, descriptor)
    }

    fn render_context_command_encoder<'this, 'w>(
        this: &'this mut bevy::render::renderer::RenderContext<'w>,
    ) -> &'this mut wgpu::CommandEncoder
    where
        Self: Sized,
    {
        bevy::render::renderer::RenderContext::command_encoder(this)
    }

    fn render_context_diagnostic_recorder<'w>(
        this: &bevy::render::renderer::RenderContext<'w>,
    ) -> impl bevy::render::diagnostic::RecordDiagnostics + use<>
    where
        Self: Sized,
    {
        bevy::render::renderer::RenderContext::diagnostic_recorder(this)
    }

    fn render_context_render_device<'this, 'w>(
        this: &'this bevy::render::renderer::RenderContext<'w>,
    ) -> &'this bevy::render::renderer::RenderDevice
    where
        Self: Sized,
    {
        bevy::render::renderer::RenderContext::render_device(this)
    }

    fn render_device_align_copy_bytes_per_row(row_bytes: usize) -> usize
    where
        Self: Sized,
    {
        bevy::render::renderer::RenderDevice::align_copy_bytes_per_row(row_bytes)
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
        bevy::render::renderer::RenderDevice::create_bind_group(this, label, layout, entries)
    }

    fn render_device_create_buffer(
        this: &bevy::render::renderer::RenderDevice,
        desc: &wgpu::BufferDescriptor,
    ) -> bevy::render::render_resource::Buffer
    where
        Self: Sized,
    {
        bevy::render::renderer::RenderDevice::create_buffer(this, desc)
    }

    fn render_device_create_buffer_with_data(
        this: &bevy::render::renderer::RenderDevice,
        desc: &wgpu::util::BufferInitDescriptor,
    ) -> bevy::render::render_resource::Buffer
    where
        Self: Sized,
    {
        bevy::render::renderer::RenderDevice::create_buffer_with_data(this, desc)
    }

    fn render_device_create_command_encoder(
        this: &bevy::render::renderer::RenderDevice,
        desc: &wgpu::CommandEncoderDescriptor,
    ) -> wgpu::CommandEncoder
    where
        Self: Sized,
    {
        bevy::render::renderer::RenderDevice::create_command_encoder(this, desc)
    }

    fn render_device_create_sampler(
        this: &bevy::render::renderer::RenderDevice,
        desc: &wgpu::SamplerDescriptor,
    ) -> bevy::render::render_resource::Sampler
    where
        Self: Sized,
    {
        bevy::render::renderer::RenderDevice::create_sampler(this, desc)
    }

    fn render_device_create_texture(
        this: &bevy::render::renderer::RenderDevice,
        desc: &wgpu::TextureDescriptor,
    ) -> bevy::render::render_resource::Texture
    where
        Self: Sized,
    {
        bevy::render::renderer::RenderDevice::create_texture(this, desc)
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
        bevy::render::renderer::RenderDevice::create_texture_with_data(
            this,
            render_queue,
            desc,
            order,
            data,
        )
    }

    fn render_device_features(this: &bevy::render::renderer::RenderDevice) -> wgpu::Features
    where
        Self: Sized,
    {
        bevy::render::renderer::RenderDevice::features(this)
    }

    fn render_device_limits(this: &bevy::render::renderer::RenderDevice) -> wgpu::Limits
    where
        Self: Sized,
    {
        bevy::render::renderer::RenderDevice::limits(this)
    }

    fn render_device_poll(
        this: &bevy::render::renderer::RenderDevice,
        maintain: wgpu::PollType,
    ) -> Result<wgpu::PollStatus, wgpu::PollError>
    where
        Self: Sized,
    {
        bevy::render::renderer::RenderDevice::poll(this, maintain)
    }

    fn render_device_wgpu_device(this: &bevy::render::renderer::RenderDevice) -> &wgpu::Device
    where
        Self: Sized,
    {
        bevy::render::renderer::RenderDevice::wgpu_device(this)
    }

    fn render_graph_add_node<T>(
        this: &mut bevy::render::render_graph::RenderGraph,
        label: impl bevy::render::render_graph::RenderLabel,
        node: T,
    ) where
        Self: Sized,
        T: bevy::render::render_graph::Node,
    {
        bevy::render::render_graph::RenderGraph::add_node::<T>(this, label, node)
    }

    fn render_graph_add_node_edge(
        this: &mut bevy::render::render_graph::RenderGraph,
        output_node: impl bevy::render::render_graph::RenderLabel,
        input_node: impl bevy::render::render_graph::RenderLabel,
    ) where
        Self: Sized,
    {
        bevy::render::render_graph::RenderGraph::add_node_edge(this, output_node, input_node)
    }

    fn render_graph_context_view_entity<'a>(
        this: &bevy::render::render_graph::RenderGraphContext<'a>,
    ) -> bevy::ecs::entity::Entity
    where
        Self: Sized,
    {
        bevy::render::render_graph::RenderGraphContext::view_entity(this)
    }

    fn render_pass_draw(
        this: &mut wgpu::RenderPass<'_>,
        vertices: core::ops::Range<u32>,
        instances: core::ops::Range<u32>,
    ) where
        Self: Sized,
    {
        wgpu::RenderPass::draw(this, vertices, instances)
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
        wgpu::RenderPass::set_bind_group::<BG>(this, index, bind_group, offsets)
    }

    fn render_pass_set_pipeline(this: &mut wgpu::RenderPass<'_>, pipeline: &wgpu::RenderPipeline)
    where
        Self: Sized,
    {
        wgpu::RenderPass::set_pipeline(this, pipeline)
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
        wgpu::RenderPass::set_scissor_rect(this, x, y, width, height)
    }

    fn sampler(
        sampler_binding_type: wgpu::SamplerBindingType,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized,
    {
        bevy::render::render_resource::binding_types::sampler(sampler_binding_type)
    }

    fn sampler_id(
        this: &bevy::render::render_resource::Sampler,
    ) -> bevy::render::render_resource::SamplerId
    where
        Self: Sized,
    {
        bevy::render::render_resource::Sampler::id(this)
    }

    fn save_to_disk(
        path: impl AsRef<std::path::Path>,
    ) -> impl FnMut(bevy::ecs::observer::On<bevy::render::view::screenshot::ScreenshotCaptured>)
    where
        Self: Sized,
    {
        bevy::render::view::screenshot::save_to_disk(path)
    }

    fn screenshot_image(
        image: bevy::asset::Handle<bevy::image::Image>,
    ) -> bevy::render::view::screenshot::Screenshot
    where
        Self: Sized,
    {
        bevy::render::view::screenshot::Screenshot::image(image)
    }

    fn screenshot_primary_window() -> bevy::render::view::screenshot::Screenshot
    where
        Self: Sized,
    {
        bevy::render::view::screenshot::Screenshot::primary_window()
    }

    fn shader_def_val_from_str<'a>(value: &'a str) -> bevy::shader::ShaderDefVal
    where
        Self: Sized,
    {
        <bevy::shader::ShaderDefVal as From<&'a str>>::from(value)
    }

    fn shader_from_wgsl(
        source: impl Into<std::borrow::Cow<'static, str>>,
        path: impl Into<String>,
    ) -> bevy::shader::Shader
    where
        Self: Sized,
    {
        bevy::shader::Shader::from_wgsl(source, path)
    }

    fn shader_stages_contains(this: &wgpu::ShaderStages, other: wgpu::ShaderStages) -> bool
    where
        Self: Sized,
    {
        wgpu::ShaderStages::contains(this, other)
    }

    fn sorted_render_phase_add<I>(
        this: &mut bevy::render::render_phase::SortedRenderPhase<I>,
        item: I,
    ) where
        Self: Sized,
        I: bevy::render::render_phase::SortedPhaseItem,
    {
        bevy::render::render_phase::SortedRenderPhase::add(this, item)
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
        bevy::render::render_phase::SortedRenderPhase::render(this, render_pass, world, view)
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
        bevy::render::render_resource::SpecializedRenderPipelines::specialize(
            this,
            cache,
            pipeline_specializer,
            key,
        )
    }

    fn storage_buffer_read_only_sized(
        has_dynamic_offset: bool,
        min_binding_size: Option<core::num::NonZero<u64>>,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized,
    {
        bevy::render::render_resource::binding_types::storage_buffer_read_only_sized(
            has_dynamic_offset,
            min_binding_size,
        )
    }

    fn storage_buffer_sized(
        has_dynamic_offset: bool,
        min_binding_size: Option<core::num::NonZero<u64>>,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized,
    {
        bevy::render::render_resource::binding_types::storage_buffer_sized(
            has_dynamic_offset,
            min_binding_size,
        )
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
        <S as bevy::render::render_phase::AddRenderCommand>::add_render_command::<P, C>(this)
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
        <S as bevy::render::render_graph::RenderGraphExt>::add_render_graph_edge(
            this,
            sub_graph,
            output_node,
            input_node,
        )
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
        <S as bevy::render::render_graph::RenderGraphExt>::add_render_graph_edges::<N>(
            this, sub_graph, edges,
        )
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
        <S as bevy::render::render_graph::RenderGraphExt>::add_render_graph_node::<T>(
            this, sub_graph, node_label,
        )
    }

    fn texture_2d(
        sample_type: wgpu::TextureSampleType,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized,
    {
        bevy::render::render_resource::binding_types::texture_2d(sample_type)
    }

    fn texture_2d_array(
        sample_type: wgpu::TextureSampleType,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized,
    {
        bevy::render::render_resource::binding_types::texture_2d_array(sample_type)
    }

    fn texture_3d(
        sample_type: wgpu::TextureSampleType,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized,
    {
        bevy::render::render_resource::binding_types::texture_3d(sample_type)
    }

    fn texture_as_image_copy<'this>(this: &'this wgpu::Texture) -> wgpu::TexelCopyTextureInfo<'this>
    where
        Self: Sized,
    {
        wgpu::Texture::as_image_copy(this)
    }

    fn texture_cache_get(
        this: &mut bevy::render::texture::TextureCache,
        render_device: &bevy::render::renderer::RenderDevice,
        descriptor: wgpu::TextureDescriptor<'static>,
    ) -> bevy::render::texture::CachedTexture
    where
        Self: Sized,
    {
        bevy::render::texture::TextureCache::get(this, render_device, descriptor)
    }

    fn texture_create_view_texture(
        this: &bevy::render::render_resource::Texture,
        desc: &wgpu::TextureViewDescriptor,
    ) -> bevy::render::render_resource::TextureView
    where
        Self: Sized,
    {
        bevy::render::render_resource::Texture::create_view(this, desc)
    }

    fn texture_create_view_wgpu(
        this: &wgpu::Texture,
        desc: &wgpu::TextureViewDescriptor<'_>,
    ) -> wgpu::TextureView
    where
        Self: Sized,
    {
        wgpu::Texture::create_view(this, desc)
    }

    fn texture_cube(
        sample_type: wgpu::TextureSampleType,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized,
    {
        bevy::render::render_resource::binding_types::texture_cube(sample_type)
    }

    fn texture_cube_array(
        sample_type: wgpu::TextureSampleType,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized,
    {
        bevy::render::render_resource::binding_types::texture_cube_array(sample_type)
    }

    fn texture_depth_2d() -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized,
    {
        bevy::render::render_resource::binding_types::texture_depth_2d()
    }

    fn texture_depth_2d_multisampled() -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized,
    {
        bevy::render::render_resource::binding_types::texture_depth_2d_multisampled()
    }

    fn texture_format(this: &wgpu::Texture) -> wgpu::TextureFormat
    where
        Self: Sized,
    {
        wgpu::Texture::format(this)
    }

    fn texture_format_bevy_default<S: bevy::image::BevyDefault>() -> S
    where
        Self: Sized,
    {
        <S as bevy::image::BevyDefault>::bevy_default()
    }

    fn texture_format_block_copy_size(
        this: &wgpu::TextureFormat,
        aspect: Option<wgpu::TextureAspect>,
    ) -> Option<u32>
    where
        Self: Sized,
    {
        wgpu::TextureFormat::block_copy_size(this, aspect)
    }

    fn texture_format_block_dimensions(this: &wgpu::TextureFormat) -> (u32, u32)
    where
        Self: Sized,
    {
        wgpu::TextureFormat::block_dimensions(this)
    }

    fn texture_format_feature_flags_sample_count_supported(
        this: &wgpu::TextureFormatFeatureFlags,
        count: u32,
    ) -> bool
    where
        Self: Sized,
    {
        wgpu::TextureFormatFeatureFlags::sample_count_supported(this, count)
    }

    fn texture_format_pixel_size<S: ?Sized + bevy::image::TextureFormatPixelInfo>(
        this: &S,
    ) -> Result<usize, bevy::image::TextureAccessError>
    where
        Self: Sized,
    {
        <S as bevy::image::TextureFormatPixelInfo>::pixel_size(this)
    }

    fn texture_height(this: &wgpu::Texture) -> u32
    where
        Self: Sized,
    {
        wgpu::Texture::height(this)
    }

    fn texture_id(
        this: &bevy::render::render_resource::Texture,
    ) -> bevy::render::render_resource::TextureId
    where
        Self: Sized,
    {
        bevy::render::render_resource::Texture::id(this)
    }

    fn texture_mip_level_count(this: &wgpu::Texture) -> u32
    where
        Self: Sized,
    {
        wgpu::Texture::mip_level_count(this)
    }

    fn texture_sample_count(this: &wgpu::Texture) -> u32
    where
        Self: Sized,
    {
        wgpu::Texture::sample_count(this)
    }

    fn texture_size(this: &wgpu::Texture) -> wgpu::Extent3d
    where
        Self: Sized,
    {
        wgpu::Texture::size(this)
    }

    fn texture_storage_2d(
        format: wgpu::TextureFormat,
        access: wgpu::StorageTextureAccess,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized,
    {
        bevy::render::render_resource::binding_types::texture_storage_2d(format, access)
    }

    fn texture_storage_2d_array(
        format: wgpu::TextureFormat,
        access: wgpu::StorageTextureAccess,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized,
    {
        bevy::render::render_resource::binding_types::texture_storage_2d_array(format, access)
    }

    fn texture_storage_3d(
        format: wgpu::TextureFormat,
        access: wgpu::StorageTextureAccess,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized,
    {
        bevy::render::render_resource::binding_types::texture_storage_3d(format, access)
    }

    fn texture_usage(this: &wgpu::Texture) -> wgpu::TextureUsages
    where
        Self: Sized,
    {
        wgpu::Texture::usage(this)
    }

    fn texture_usages_bits(this: &wgpu::TextureUsages) -> u32
    where
        Self: Sized,
    {
        wgpu::TextureUsages::bits(this)
    }

    fn texture_usages_contains(this: &wgpu::TextureUsages, other: wgpu::TextureUsages) -> bool
    where
        Self: Sized,
    {
        wgpu::TextureUsages::contains(this, other)
    }

    fn texture_usages_from_camera3d_depth_texture_usage(
        value: bevy::camera::Camera3dDepthTextureUsage,
    ) -> wgpu::TextureUsages
    where
        Self: Sized,
    {
        <wgpu::TextureUsages as From<bevy::camera::Camera3dDepthTextureUsage>>::from(value)
    }

    fn texture_view_id(
        this: &bevy::render::render_resource::TextureView,
    ) -> bevy::render::render_resource::TextureViewId
    where
        Self: Sized,
    {
        bevy::render::render_resource::TextureView::id(this)
    }

    fn texture_width(this: &wgpu::Texture) -> u32
    where
        Self: Sized,
    {
        wgpu::Texture::width(this)
    }

    fn tracked_render_pass_draw<'a>(
        this: &mut bevy::render::render_phase::TrackedRenderPass<'a>,
        vertices: core::ops::Range<u32>,
        instances: core::ops::Range<u32>,
    ) where
        Self: Sized,
    {
        bevy::render::render_phase::TrackedRenderPass::draw(this, vertices, instances)
    }

    fn tracked_render_pass_draw_indexed<'a>(
        this: &mut bevy::render::render_phase::TrackedRenderPass<'a>,
        indices: core::ops::Range<u32>,
        base_vertex: i32,
        instances: core::ops::Range<u32>,
    ) where
        Self: Sized,
    {
        bevy::render::render_phase::TrackedRenderPass::draw_indexed(
            this,
            indices,
            base_vertex,
            instances,
        )
    }

    fn tracked_render_pass_new<'a>(
        device: &bevy::render::renderer::RenderDevice,
        pass: wgpu::RenderPass<'a>,
    ) -> bevy::render::render_phase::TrackedRenderPass<'a>
    where
        Self: Sized,
    {
        bevy::render::render_phase::TrackedRenderPass::new(device, pass)
    }

    fn tracked_render_pass_set_bind_group<'a>(
        this: &mut bevy::render::render_phase::TrackedRenderPass<'a>,
        index: usize,
        bind_group: &'a bevy::render::render_resource::BindGroup,
        dynamic_uniform_indices: &[u32],
    ) where
        Self: Sized,
    {
        bevy::render::render_phase::TrackedRenderPass::set_bind_group(
            this,
            index,
            bind_group,
            dynamic_uniform_indices,
        )
    }

    fn tracked_render_pass_set_camera_viewport<'a>(
        this: &mut bevy::render::render_phase::TrackedRenderPass<'a>,
        viewport: &bevy::camera::Viewport,
    ) where
        Self: Sized,
    {
        bevy::render::render_phase::TrackedRenderPass::set_camera_viewport(this, viewport)
    }

    fn tracked_render_pass_set_index_buffer<'a>(
        this: &mut bevy::render::render_phase::TrackedRenderPass<'a>,
        buffer_slice: bevy::render::render_resource::BufferSlice<'a>,
        index_format: wgpu::IndexFormat,
    ) where
        Self: Sized,
    {
        bevy::render::render_phase::TrackedRenderPass::set_index_buffer(
            this,
            buffer_slice,
            index_format,
        )
    }

    fn tracked_render_pass_set_render_pipeline<'a>(
        this: &mut bevy::render::render_phase::TrackedRenderPass<'a>,
        pipeline: &'a bevy::render::render_resource::RenderPipeline,
    ) where
        Self: Sized,
    {
        bevy::render::render_phase::TrackedRenderPass::set_render_pipeline(this, pipeline)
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
        bevy::render::render_phase::TrackedRenderPass::set_scissor_rect(this, x, y, width, height)
    }

    fn tracked_render_pass_set_vertex_buffer<'a>(
        this: &mut bevy::render::render_phase::TrackedRenderPass<'a>,
        slot_index: usize,
        buffer_slice: bevy::render::render_resource::BufferSlice<'a>,
    ) where
        Self: Sized,
    {
        bevy::render::render_phase::TrackedRenderPass::set_vertex_buffer(
            this,
            slot_index,
            buffer_slice,
        )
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
        bevy::render::render_phase::TrackedRenderPass::set_viewport(
            this, x, y, width, height, min_depth, max_depth,
        )
    }

    fn u_vec2_to_extents<S: bevy::image::ToExtents>(this: S) -> wgpu::Extent3d
    where
        Self: Sized,
    {
        <S as bevy::image::ToExtents>::to_extents(this)
    }

    fn uniform_buffer<T: bevy::render::render_resource::ShaderType>(
        has_dynamic_offset: bool,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized,
    {
        bevy::render::render_resource::binding_types::uniform_buffer::<T>(has_dynamic_offset)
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
        bevy::render::render_resource::UniformBuffer::binding(this)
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
        bevy::render::render_resource::UniformBuffer::buffer(this)
    }

    fn uniform_buffer_from<T: bevy::render::render_resource::ShaderType>(
        value: T,
    ) -> bevy::render::render_resource::UniformBuffer<T>
    where
        Self: Sized,
    {
        <bevy::render::render_resource::UniformBuffer<T> as From<T>>::from(value)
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
        bevy::render::render_resource::UniformBuffer::get(this)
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
        bevy::render::render_resource::UniformBuffer::set(this, value)
    }

    fn uniform_buffer_sized(
        has_dynamic_offset: bool,
        min_binding_size: Option<core::num::NonZero<u64>>,
    ) -> bevy::render::render_resource::BindGroupLayoutEntryBuilder
    where
        Self: Sized,
    {
        bevy::render::render_resource::binding_types::uniform_buffer_sized(
            has_dynamic_offset,
            min_binding_size,
        )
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
        bevy::render::render_resource::UniformBuffer::write_buffer(this, device, queue)
    }

    #[cfg(feature = "shader-check")]
    fn unique_arena_iter<T: Eq + core::hash::Hash>(
        this: &naga::UniqueArena<T>,
    ) -> impl DoubleEndedIterator<Item = (naga::Handle<T>, &T)> + ExactSizeIterator
    where
        Self: Sized,
    {
        naga::UniqueArena::iter(this)
    }

    #[cfg(feature = "shader-check")]
    fn validation_flags_all() -> naga::valid::ValidationFlags
    where
        Self: Sized,
    {
        naga::valid::ValidationFlags::all()
    }

    #[cfg(feature = "shader-check")]
    fn validator_new(
        flags: naga::valid::ValidationFlags,
        capabilities: naga::valid::Capabilities,
    ) -> naga::valid::Validator
    where
        Self: Sized,
    {
        naga::valid::Validator::new(flags, capabilities)
    }

    #[cfg(feature = "shader-check")]
    fn validator_validate(
        this: &mut naga::valid::Validator,
        module: &naga::Module,
    ) -> Result<naga::valid::ModuleInfo, naga::WithSpan<naga::valid::ValidationError>>
    where
        Self: Sized,
    {
        naga::valid::Validator::validate(this, module)
    }

    fn vertex_buffer_layout_from_vertex_formats<T: IntoIterator<Item = wgpu::VertexFormat>>(
        step_mode: wgpu::VertexStepMode,
        vertex_formats: T,
    ) -> bevy::mesh::VertexBufferLayout
    where
        Self: Sized,
    {
        bevy::mesh::VertexBufferLayout::from_vertex_formats::<T>(step_mode, vertex_formats)
    }

    fn view_depth_texture_get_attachment<'this>(
        this: &'this bevy::render::view::ViewDepthTexture,
        store: wgpu::StoreOp,
    ) -> wgpu::RenderPassDepthStencilAttachment<'this>
    where
        Self: Sized,
    {
        bevy::render::view::ViewDepthTexture::get_attachment(this, store)
    }

    fn view_depth_texture_view(
        this: &bevy::render::view::ViewDepthTexture,
    ) -> &bevy::render::render_resource::TextureView
    where
        Self: Sized,
    {
        bevy::render::view::ViewDepthTexture::view(this)
    }

    fn view_rangefinder3d_distance(
        this: &bevy::render::render_phase::ViewRangefinder3d,
        position: &bevy::math::Vec3,
    ) -> f32
    where
        Self: Sized,
    {
        bevy::render::render_phase::ViewRangefinder3d::distance(this, position)
    }

    fn view_target_get_color_attachment<'this>(
        this: &'this bevy::render::view::ViewTarget,
    ) -> wgpu::RenderPassColorAttachment<'this>
    where
        Self: Sized,
    {
        bevy::render::view::ViewTarget::get_color_attachment(this)
    }

    fn view_target_main_texture(
        this: &bevy::render::view::ViewTarget,
    ) -> &bevy::render::render_resource::Texture
    where
        Self: Sized,
    {
        bevy::render::view::ViewTarget::main_texture(this)
    }

    fn view_target_main_texture_format(this: &bevy::render::view::ViewTarget) -> wgpu::TextureFormat
    where
        Self: Sized,
    {
        bevy::render::view::ViewTarget::main_texture_format(this)
    }

    fn view_target_main_texture_view(
        this: &bevy::render::view::ViewTarget,
    ) -> &bevy::render::render_resource::TextureView
    where
        Self: Sized,
    {
        bevy::render::view::ViewTarget::main_texture_view(this)
    }

    fn view_target_out_texture_color_attachment<'this>(
        this: &'this bevy::render::view::ViewTarget,
        clear_color: Option<bevy::color::LinearRgba>,
    ) -> wgpu::RenderPassColorAttachment<'this>
    where
        Self: Sized,
    {
        bevy::render::view::ViewTarget::out_texture_color_attachment(this, clear_color)
    }

    fn view_target_out_texture_view_format(
        this: &bevy::render::view::ViewTarget,
    ) -> wgpu::TextureFormat
    where
        Self: Sized,
    {
        bevy::render::view::ViewTarget::out_texture_view_format(this)
    }

    fn view_target_post_process_write<'this>(
        this: &'this bevy::render::view::ViewTarget,
    ) -> bevy::render::view::PostProcessWrite<'this>
    where
        Self: Sized,
    {
        bevy::render::view::ViewTarget::post_process_write(this)
    }

    fn view_visibility_get(this: bevy::camera::visibility::ViewVisibility) -> bool
    where
        Self: Sized,
    {
        bevy::camera::visibility::ViewVisibility::get(this)
    }

    fn visible_entities_len(
        this: &bevy::camera::visibility::VisibleEntities,
        type_id: core::any::TypeId,
    ) -> usize
    where
        Self: Sized,
    {
        bevy::camera::visibility::VisibleEntities::len(this, type_id)
    }
}

/// Delivers the sky submitted this frame into [`SceneLight`]. Writes only what changed, so a
/// reader that watches for changes sees one only when the sky moved.
fn deliver_sky(inbox: Res<Inbox>, mut scene: ResMut<SceneLight>) {
    let Some((sky, sun, moon)) = inbox.with(|p| p.sky.take()) else {
        return;
    };
    let f = &scene.frame;
    if f.sun != sun || f.moon != moon || f.sky != sky {
        let f = &mut scene.frame;
        f.sun = sun;
        f.moon = moon;
        f.sky = sky;
    }
}

/// Delivers the light submitted this frame into [`SceneLight`]. Writes only what changed.
fn deliver_light(inbox: Res<Inbox>, mut scene: ResMut<SceneLight>) {
    let Some((frame, table)) = inbox.with(|p| p.light.take()) else {
        return;
    };
    if scene.frame != frame {
        scene.frame = frame;
    }
    if scene.table != table {
        scene.table = table;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use render_records::PointLight;

    #[derive(SystemSet, Clone, Copy, PartialEq, Eq, Hash, Debug)]
    enum Place {
        Sky,
        Light,
    }

    fn app() -> (App, BevyAdapter) {
        let (adapter, plugin) = new(
            Slot::new(Update, Place::Sky),
            Slot::new(Update, Place::Light),
        );
        let mut app = App::new();
        app.configure_sets(Update, Place::Sky.before(Place::Light))
            .add_plugins(plugin);
        (app, adapter)
    }

    #[test]
    fn a_submitted_light_is_delivered_into_the_scene_light_unchanged() {
        let (mut app, mut adapter) = app();
        let sun = SkySource {
            direction: [0.0, 1.0, 0.0],
            strength: 2.0,
            ..SkySource::default()
        };
        let light = FrameLight {
            sun,
            far_clip: 777.0,
            ..FrameLight::default()
        };
        let table = LightTable::new(vec![PointLight {
            reach: 9.0,
            ..PointLight::default()
        }]);
        adapter.submit_light(light, table.clone());
        app.update();
        let scene = app.world().resource::<SceneLight>();
        assert_eq!(scene.frame, light);
        assert_eq!(scene.table, table);
        assert_eq!(scene.to_sun(), Vec3::Y);
    }

    #[test]
    fn the_sky_is_delivered_alone_and_leaves_the_rest_of_the_frame() {
        let (mut app, mut adapter) = app();
        let before = FrameLight {
            far_clip: 123.0,
            ..FrameLight::default()
        };
        adapter.submit_light(before, LightTable::default());
        app.update();
        let moon = SkySource {
            direction: [0.0, -1.0, 0.0],
            ..SkySource::default()
        };
        adapter.submit_sky([0.5; 3], SkySource::default(), moon);
        app.update();
        let scene = app.world().resource::<SceneLight>();
        assert_eq!(scene.frame.sky, [0.5; 3]);
        assert_eq!(scene.frame.moon, moon);
        assert_eq!(scene.frame.far_clip, 123.0);
    }

    /// The game adds the adapter before Bevy's render plugin, the world viewer after it.
    #[test]
    fn the_world_table_is_connected_when_the_render_world_comes_after_the_adapter() {
        let (mut app, _adapter) = app();
        app.insert_sub_app(bevy::render::RenderApp, SubApp::new());
        app.finish();
        assert!(app
            .sub_app(bevy::render::RenderApp)
            .world()
            .contains_resource::<picker::GpuWorld>());
    }

    #[test]
    fn with_nothing_submitted_nothing_changes() {
        let (mut app, _adapter) = app();
        app.update();
        let tick = app.world().resource_ref::<SceneLight>().last_changed();
        app.update();
        assert_eq!(
            app.world().resource_ref::<SceneLight>().last_changed(),
            tick
        );
    }

    /// [`renderer::Counting`] counts each kind and passes every call on, unchanged, to the
    /// renderer it wraps.
    #[test]
    fn counting_counts_each_kind_and_passes_every_call_on_unchanged() {
        let (mut app, adapter) = app();
        let inbox = adapter.inbox.clone();
        let mut r = renderer::Counting::new(adapter);
        let meter = r.meter();
        let light = FrameLight {
            far_clip: 500.0,
            ..FrameLight::default()
        };
        r.submit_sky([0.1, 0.2, 0.3], SkySource::default(), SkySource::default());
        r.submit_light(light, LightTable::default());
        r.submit_light(light, LightTable::default());
        let mesh = r
            .create_mesh(MeshData {
                shared: Handle::default(),
                indices: None,
                bounds: Default::default(),
                bones: None,
            })
            .unwrap();
        let material = r.create_material(MaterialData::default()).unwrap();
        let instance = InstanceData {
            mesh,
            material,
            placement: Default::default(),
            foot: [0.0; 3],
            pose: Default::default(),
            belongs_to: 0,
        };
        let first = r.create_instance(instance).unwrap();
        r.create_instance(instance).unwrap();
        r.release_instance(first);
        assert_eq!(
            meter.counts(),
            renderer::CallCounts {
                submit_sky: 1,
                submit_light: 2,
                create_mesh: 1,
                create_material: 1,
                create_instance: 2,
                release_instance: 1,
                ..Default::default()
            }
        );
        assert_eq!(
            inbox.with(|p| p.world.held().instances),
            1,
            "the calls add up"
        );
        app.update();
        assert_eq!(app.world().resource::<SceneLight>().frame, light);
    }
}
