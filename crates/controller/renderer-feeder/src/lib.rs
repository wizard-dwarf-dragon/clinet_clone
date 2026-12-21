//! The renderer feeder: every call the game makes to describe its scene to the renderer, each one
//! with its full definition (decided 2026-12-18, option A).
//!
//! What exists (meshes, images, materials), where it is (cameras, projections, bounds), what is
//! visible (render layers, visibility), and the debug panel's drawing calls (egui). Each function
//! has the same parameters and return type as the engine's own call, and makes that call: for now
//! the feeder calls Bevy directly, with Bevy's types. `this` is the value the call is made on.
//!
//! The world's objects already go through the rendering interface: [`WorldFeeder`] registers them
//! and remembers their handles.

// The feeder makes Bevy's own scene calls; clippy.toml forbids them everywhere except here and in
// the Bevy adapter.
#![allow(clippy::disallowed_methods)]

mod world;
pub use world::{mark_of, Object, WorldFeeder};

/// The renderer feeder. The game makes its scene-describing calls through it, never on Bevy's
/// types directly.
pub struct RendererFeeder;

impl RendererFeeder {
    /// Bevy: `bevy_camera::primitives::Aabb::enclosing`.
    pub fn aabb_enclosing<T: core::borrow::Borrow<bevy::math::Vec3>>(
        iter: impl IntoIterator<Item = T>,
    ) -> Option<bevy::camera::primitives::Aabb> {
        bevy::camera::primitives::Aabb::enclosing::<T>(iter)
    }

    /// Bevy: `bevy_camera::primitives::Aabb::from_min_max`.
    pub fn aabb_from_min_max(
        minimum: bevy::math::Vec3,
        maximum: bevy::math::Vec3,
    ) -> bevy::camera::primitives::Aabb {
        bevy::camera::primitives::Aabb::from_min_max(minimum, maximum)
    }

    /// Bevy: `bevy_camera::primitives::Aabb::max`.
    pub fn aabb_max(this: &bevy::camera::primitives::Aabb) -> bevy::math::Vec3A {
        bevy::camera::primitives::Aabb::max(this)
    }

    /// Bevy: `bevy_camera::primitives::Aabb::min`.
    pub fn aabb_min(this: &bevy::camera::primitives::Aabb) -> bevy::math::Vec3A {
        bevy::camera::primitives::Aabb::min(this)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::containers::area::Area::anchor`.
    pub fn area_anchor(
        this: bevy_egui::egui::Area,
        align: bevy_egui::egui::Align2,
        offset: impl Into<bevy_egui::egui::Vec2>,
    ) -> bevy_egui::egui::Area {
        bevy_egui::egui::Area::anchor(this, align, offset)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::containers::area::Area::fixed_pos`.
    pub fn area_fixed_pos(
        this: bevy_egui::egui::Area,
        fixed_pos: impl Into<bevy_egui::egui::Pos2>,
    ) -> bevy_egui::egui::Area {
        bevy_egui::egui::Area::fixed_pos(this, fixed_pos)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::containers::area::Area::new`.
    pub fn area_new(id: bevy_egui::egui::Id) -> bevy_egui::egui::Area {
        bevy_egui::egui::Area::new(id)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::containers::area::Area::show`.
    pub fn area_show<R>(
        this: bevy_egui::egui::Area,
        ctx: &bevy_egui::egui::Context,
        add_contents: impl FnOnce(&mut bevy_egui::egui::Ui) -> R,
    ) -> bevy_egui::egui::InnerResponse<R> {
        bevy_egui::egui::Area::show::<R>(this, ctx, add_contents)
    }

    /// Bevy: `bevy_camera::camera::Camera::clip_from_view`.
    pub fn camera_clip_from_view(this: &bevy::camera::Camera) -> bevy::math::Mat4 {
        bevy::camera::Camera::clip_from_view(this)
    }

    /// Bevy: `bevy_camera::camera::Camera::logical_viewport_size`.
    pub fn camera_logical_viewport_size(this: &bevy::camera::Camera) -> Option<bevy::math::Vec2> {
        bevy::camera::Camera::logical_viewport_size(this)
    }

    /// Bevy: `bevy_camera::camera::Camera::physical_target_size`.
    pub fn camera_physical_target_size(this: &bevy::camera::Camera) -> Option<bevy::math::UVec2> {
        bevy::camera::Camera::physical_target_size(this)
    }

    /// Bevy: `bevy_camera::camera::Camera::physical_viewport_size`.
    pub fn camera_physical_viewport_size(this: &bevy::camera::Camera) -> Option<bevy::math::UVec2> {
        bevy::camera::Camera::physical_viewport_size(this)
    }

    /// Bevy: `bevy_camera::projection::CameraProjection::get_clip_from_view`.
    pub fn camera_projection_get_clip_from_view<S: ?Sized + bevy::camera::CameraProjection>(
        this: &S,
    ) -> bevy::math::Mat4 {
        <S as bevy::camera::CameraProjection>::get_clip_from_view(this)
    }

    /// Bevy: `bevy_camera::camera::Camera::viewport_to_world`.
    pub fn camera_viewport_to_world(
        this: &bevy::camera::Camera,
        camera_transform: &bevy::transform::components::GlobalTransform,
        viewport_position: bevy::math::Vec2,
    ) -> Result<bevy::math::Ray3d, bevy::camera::ViewportConversionError> {
        bevy::camera::Camera::viewport_to_world(this, camera_transform, viewport_position)
    }

    /// Bevy: `bevy_camera::camera::Camera::world_to_viewport`.
    pub fn camera_world_to_viewport(
        this: &bevy::camera::Camera,
        camera_transform: &bevy::transform::components::GlobalTransform,
        world_position: bevy::math::Vec3,
    ) -> Result<bevy::math::Vec2, bevy::camera::ViewportConversionError> {
        bevy::camera::Camera::world_to_viewport(this, camera_transform, world_position)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::containers::collapsing_header::CollapsingHeader::default_open`.
    pub fn collapsing_header_default_open(
        this: bevy_egui::egui::CollapsingHeader,
        open: bool,
    ) -> bevy_egui::egui::CollapsingHeader {
        bevy_egui::egui::CollapsingHeader::default_open(this, open)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::containers::collapsing_header::CollapsingHeader::new`.
    pub fn collapsing_header_new(
        text: impl Into<bevy_egui::egui::WidgetText>,
    ) -> bevy_egui::egui::CollapsingHeader {
        bevy_egui::egui::CollapsingHeader::new(text)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::containers::collapsing_header::CollapsingHeader::show`.
    pub fn collapsing_header_show<R>(
        this: bevy_egui::egui::CollapsingHeader,
        ui: &mut bevy_egui::egui::Ui,
        add_body: impl FnOnce(&mut bevy_egui::egui::Ui) -> R,
    ) -> bevy_egui::egui::CollapsingResponse<R> {
        bevy_egui::egui::CollapsingHeader::show::<R>(this, ui, add_body)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::containers::combo_box::ComboBox::from_id_salt`.
    pub fn combo_box_from_id_salt(id_salt: impl std::hash::Hash) -> bevy_egui::egui::ComboBox {
        bevy_egui::egui::ComboBox::from_id_salt(id_salt)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::containers::combo_box::ComboBox::from_label`.
    pub fn combo_box_from_label(
        label: impl Into<bevy_egui::egui::WidgetText>,
    ) -> bevy_egui::egui::ComboBox {
        bevy_egui::egui::ComboBox::from_label(label)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::containers::combo_box::ComboBox::selected_text`.
    pub fn combo_box_selected_text(
        this: bevy_egui::egui::ComboBox,
        selected_text: impl Into<bevy_egui::egui::WidgetText>,
    ) -> bevy_egui::egui::ComboBox {
        bevy_egui::egui::ComboBox::selected_text(this, selected_text)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::containers::combo_box::ComboBox::show_ui`.
    pub fn combo_box_show_ui<R>(
        this: bevy_egui::egui::ComboBox,
        ui: &mut bevy_egui::egui::Ui,
        menu_contents: impl FnOnce(&mut bevy_egui::egui::Ui) -> R,
    ) -> bevy_egui::egui::InnerResponse<Option<R>> {
        bevy_egui::egui::ComboBox::show_ui::<R>(this, ui, menu_contents)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::context::Context::content_rect`.
    pub fn context_content_rect(this: &bevy_egui::egui::Context) -> bevy_egui::egui::Rect {
        bevy_egui::egui::Context::content_rect(this)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::context::Context::copy_text`.
    pub fn context_copy_text(this: &bevy_egui::egui::Context, text: String) {
        bevy_egui::egui::Context::copy_text(this, text)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::context::Context::is_pointer_over_area`.
    pub fn context_is_pointer_over_area(this: &bevy_egui::egui::Context) -> bool {
        bevy_egui::egui::Context::is_pointer_over_area(this)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::context::Context::pointer_latest_pos`.
    pub fn context_pointer_latest_pos(
        this: &bevy_egui::egui::Context,
    ) -> Option<bevy_egui::egui::Pos2> {
        bevy_egui::egui::Context::pointer_latest_pos(this)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::context::Context::run`.
    pub fn context_run(
        this: &bevy_egui::egui::Context,
        new_input: bevy_egui::egui::RawInput,
        run_ui: impl FnMut(&bevy_egui::egui::Context),
    ) -> bevy_egui::egui::FullOutput {
        bevy_egui::egui::Context::run(this, new_input, run_ui)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::context::Context::wants_pointer_input`.
    pub fn context_wants_pointer_input(this: &bevy_egui::egui::Context) -> bool {
        bevy_egui::egui::Context::wants_pointer_input(this)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::widgets::drag_value::DragValue<'a>::custom_formatter`.
    pub fn drag_value_custom_formatter<'a>(
        this: bevy_egui::egui::DragValue<'a>,
        formatter: impl 'a + Fn(f64, core::ops::RangeInclusive<usize>) -> String,
    ) -> bevy_egui::egui::DragValue<'a> {
        bevy_egui::egui::DragValue::custom_formatter(this, formatter)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::widgets::drag_value::DragValue<'a>::custom_parser`.
    pub fn drag_value_custom_parser<'a>(
        this: bevy_egui::egui::DragValue<'a>,
        parser: impl 'a + Fn(&str) -> Option<f64>,
    ) -> bevy_egui::egui::DragValue<'a> {
        bevy_egui::egui::DragValue::custom_parser(this, parser)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::widgets::drag_value::DragValue<'a>::new`.
    pub fn drag_value_new<'a, Num: bevy_egui::egui::emath::Numeric>(
        value: &'a mut Num,
    ) -> bevy_egui::egui::DragValue<'a> {
        bevy_egui::egui::DragValue::new::<Num>(value)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::widgets::drag_value::DragValue<'a>::range`.
    pub fn drag_value_range<'a, Num: bevy_egui::egui::emath::Numeric>(
        this: bevy_egui::egui::DragValue<'a>,
        range: core::ops::RangeInclusive<Num>,
    ) -> bevy_egui::egui::DragValue<'a> {
        bevy_egui::egui::DragValue::range::<Num>(this, range)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::widgets::drag_value::DragValue<'a>::speed`.
    pub fn drag_value_speed<'a>(
        this: bevy_egui::egui::DragValue<'a>,
        speed: impl Into<f64>,
    ) -> bevy_egui::egui::DragValue<'a> {
        bevy_egui::egui::DragValue::speed(this, speed)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::containers::frame::Frame::corner_radius`.
    pub fn frame_corner_radius(
        this: bevy_egui::egui::Frame,
        corner_radius: impl Into<bevy_egui::egui::CornerRadius>,
    ) -> bevy_egui::egui::Frame {
        bevy_egui::egui::Frame::corner_radius(this, corner_radius)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::containers::frame::Frame::fill`.
    pub fn frame_fill(
        this: bevy_egui::egui::Frame,
        fill: bevy_egui::egui::Color32,
    ) -> bevy_egui::egui::Frame {
        bevy_egui::egui::Frame::fill(this, fill)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::containers::frame::Frame::inner_margin`.
    pub fn frame_inner_margin(
        this: bevy_egui::egui::Frame,
        inner_margin: impl Into<bevy_egui::egui::Margin>,
    ) -> bevy_egui::egui::Frame {
        bevy_egui::egui::Frame::inner_margin(this, inner_margin)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::containers::frame::Frame::show`.
    pub fn frame_show<R>(
        this: bevy_egui::egui::Frame,
        ui: &mut bevy_egui::egui::Ui,
        add_contents: impl FnOnce(&mut bevy_egui::egui::Ui) -> R,
    ) -> bevy_egui::egui::InnerResponse<R> {
        bevy_egui::egui::Frame::show::<R>(this, ui, add_contents)
    }

    /// Bevy: `bevy_gizmos::circles::GizmoBuffer<Config, Clear>::circle`.
    pub fn gizmo_buffer_circle<'this, Config, Clear>(
        this: &'this mut bevy::gizmos::gizmos::GizmoBuffer<Config, Clear>,
        isometry: impl Into<bevy::math::Isometry3d>,
        radius: f32,
        color: impl Into<bevy::color::Color>,
    ) -> bevy::gizmos::circles::EllipseBuilder<'this, Config, Clear>
    where
        Config: bevy::gizmos::config::GizmoConfigGroup,
        Clear: 'static + Send + Sync,
    {
        bevy::gizmos::gizmos::GizmoBuffer::circle(this, isometry, radius, color)
    }

    /// Bevy: `bevy_gizmos::gizmos::GizmoBuffer<Config, Clear>::line`.
    pub fn gizmo_buffer_line<Config, Clear>(
        this: &mut bevy::gizmos::gizmos::GizmoBuffer<Config, Clear>,
        start: bevy::math::Vec3,
        end: bevy::math::Vec3,
        color: impl Into<bevy::color::Color>,
    ) where
        Config: bevy::gizmos::config::GizmoConfigGroup,
        Clear: 'static + Send + Sync,
    {
        bevy::gizmos::gizmos::GizmoBuffer::line(this, start, end, color)
    }

    /// Bevy: `bevy_gizmos::gizmos::GizmoBuffer<Config, Clear>::linestrip`.
    pub fn gizmo_buffer_linestrip<Config, Clear>(
        this: &mut bevy::gizmos::gizmos::GizmoBuffer<Config, Clear>,
        positions: impl IntoIterator<Item = bevy::math::Vec3>,
        color: impl Into<bevy::color::Color>,
    ) where
        Config: bevy::gizmos::config::GizmoConfigGroup,
        Clear: 'static + Send + Sync,
    {
        bevy::gizmos::gizmos::GizmoBuffer::linestrip(this, positions, color)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::id::Id::new`.
    pub fn id_new(source: impl std::hash::Hash) -> bevy_egui::egui::Id {
        bevy_egui::egui::Id::new(source)
    }

    /// Bevy: `bevy_image::image::Image::height`.
    pub fn image_height(this: &bevy::image::Image) -> u32 {
        bevy::image::Image::height(this)
    }

    /// Bevy: `bevy_image::image::Image::new`.
    pub fn image_new(
        size: wgpu::Extent3d,
        dimension: wgpu::TextureDimension,
        data: Vec<u8>,
        format: wgpu::TextureFormat,
        asset_usage: bevy::asset::RenderAssetUsages,
    ) -> bevy::image::Image {
        bevy::image::Image::new(size, dimension, data, format, asset_usage)
    }

    /// Bevy: `bevy_image::image::Image::new_fill`.
    pub fn image_new_fill(
        size: wgpu::Extent3d,
        dimension: wgpu::TextureDimension,
        pixel: &[u8],
        format: wgpu::TextureFormat,
        asset_usage: bevy::asset::RenderAssetUsages,
    ) -> bevy::image::Image {
        bevy::image::Image::new_fill(size, dimension, pixel, format, asset_usage)
    }

    /// Bevy: `bevy_image::image::Image::new_target_texture`.
    pub fn image_new_target_texture(
        width: u32,
        height: u32,
        format: wgpu::TextureFormat,
        view_format: Option<wgpu::TextureFormat>,
    ) -> bevy::image::Image {
        bevy::image::Image::new_target_texture(width, height, format, view_format)
    }

    /// Bevy: `bevy_image::image::Image::new_uninit`.
    pub fn image_new_uninit(
        size: wgpu::Extent3d,
        dimension: wgpu::TextureDimension,
        format: wgpu::TextureFormat,
        asset_usage: bevy::asset::RenderAssetUsages,
    ) -> bevy::image::Image {
        bevy::image::Image::new_uninit(size, dimension, format, asset_usage)
    }

    /// Bevy: `bevy_image::image::Image::resize`.
    pub fn image_resize(this: &mut bevy::image::Image, size: wgpu::Extent3d) {
        bevy::image::Image::resize(this, size)
    }

    /// Bevy: `bevy_image::image::ImageSamplerDescriptor::as_wgpu`.
    pub fn image_sampler_descriptor_as_wgpu(
        this: &bevy::image::ImageSamplerDescriptor,
    ) -> wgpu::wgt::SamplerDescriptor<Option<&str>> {
        bevy::image::ImageSamplerDescriptor::as_wgpu(this)
    }

    /// Bevy: `bevy_image::image::Image::size_f32`.
    pub fn image_size_f32(this: &bevy::image::Image) -> bevy::math::Vec2 {
        bevy::image::Image::size_f32(this)
    }

    /// Bevy: `bevy_image::image_texture_conversion::Image::try_into_dynamic`.
    pub fn image_try_into_dynamic(
        this: bevy::image::Image,
    ) -> Result<image::DynamicImage, bevy::image::IntoDynamicImageError> {
        bevy::image::Image::try_into_dynamic(this)
    }

    /// Bevy: `bevy_image::image::Image::width`.
    pub fn image_width(this: &bevy::image::Image) -> u32 {
        bevy::image::Image::width(this)
    }

    /// Bevy: `bevy_camera::visibility::InheritedVisibility::get`.
    pub fn inherited_visibility_get(this: bevy::camera::visibility::InheritedVisibility) -> bool {
        bevy::camera::visibility::InheritedVisibility::get(this)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::widgets::label::Label::new`.
    pub fn label_new(text: impl Into<bevy_egui::egui::WidgetText>) -> bevy_egui::egui::Label {
        bevy_egui::egui::Label::new(text)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::widgets::label::Label::sense`.
    pub fn label_sense(
        this: bevy_egui::egui::Label,
        sense: bevy_egui::egui::Sense,
    ) -> bevy_egui::egui::Label {
        bevy_egui::egui::Label::sense(this, sense)
    }

    #[cfg(feature = "egui")]
    /// egui: `epaint::margin::Margin::symmetric`.
    pub const fn margin_symmetric(x: i8, y: i8) -> bevy_egui::egui::Margin {
        bevy_egui::egui::Margin::symmetric(x, y)
    }

    /// Bevy: `bevy_mesh::mesh::Mesh::attribute`.
    pub fn mesh_attribute(
        this: &bevy::mesh::Mesh,
        id: impl Into<bevy::mesh::MeshVertexAttributeId>,
    ) -> Option<&bevy::mesh::VertexAttributeValues> {
        bevy::mesh::Mesh::attribute(this, id)
    }

    /// Bevy: `bevy_mesh::mesh::Mesh::attribute_mut`.
    pub fn mesh_attribute_mut(
        this: &mut bevy::mesh::Mesh,
        id: impl Into<bevy::mesh::MeshVertexAttributeId>,
    ) -> Option<&mut bevy::mesh::VertexAttributeValues> {
        bevy::mesh::Mesh::attribute_mut(this, id)
    }

    /// Bevy: `bevy_mesh::mesh::Mesh::attributes`.
    pub fn mesh_attributes(
        this: &bevy::mesh::Mesh,
    ) -> impl Iterator<
        Item = (
            &bevy::mesh::MeshVertexAttribute,
            &bevy::mesh::VertexAttributeValues,
        ),
    > {
        bevy::mesh::Mesh::attributes(this)
    }

    /// Bevy: `bevy_camera::primitives::Mesh::MeshAabb::compute_aabb`.
    pub fn mesh_compute_aabb<S: ?Sized + bevy::camera::primitives::MeshAabb>(
        this: &S,
    ) -> Option<bevy::camera::primitives::Aabb> {
        <S as bevy::camera::primitives::MeshAabb>::compute_aabb(this)
    }

    /// Bevy: `bevy_mesh::mesh::Mesh::compute_normals`.
    pub fn mesh_compute_normals(this: &mut bevy::mesh::Mesh) {
        bevy::mesh::Mesh::compute_normals(this)
    }

    /// Bevy: `bevy_mesh::mesh::Mesh::contains_attribute`.
    pub fn mesh_contains_attribute(
        this: &bevy::mesh::Mesh,
        id: impl Into<bevy::mesh::MeshVertexAttributeId>,
    ) -> bool {
        bevy::mesh::Mesh::contains_attribute(this, id)
    }

    /// Bevy: `bevy_mesh::mesh::Mesh::count_vertices`.
    pub fn mesh_count_vertices(this: &bevy::mesh::Mesh) -> usize {
        bevy::mesh::Mesh::count_vertices(this)
    }

    /// Bevy: `<Mesh as From<Cuboid>>::from`.
    pub fn mesh_from_cuboid(value: bevy::math::primitives::Cuboid) -> bevy::mesh::Mesh {
        <bevy::mesh::Mesh as From<bevy::math::primitives::Cuboid>>::from(value)
    }

    /// Bevy: `bevy_mesh::mesh::Mesh::indices`.
    pub fn mesh_indices(this: &bevy::mesh::Mesh) -> Option<&bevy::mesh::Indices> {
        bevy::mesh::Mesh::indices(this)
    }

    /// Bevy: `bevy_mesh::mesh::Mesh::insert_attribute`.
    pub fn mesh_insert_attribute(
        this: &mut bevy::mesh::Mesh,
        attribute: bevy::mesh::MeshVertexAttribute,
        values: impl Into<bevy::mesh::VertexAttributeValues>,
    ) {
        bevy::mesh::Mesh::insert_attribute(this, attribute, values)
    }

    /// Bevy: `bevy_mesh::mesh::Mesh::insert_indices`.
    pub fn mesh_insert_indices(this: &mut bevy::mesh::Mesh, indices: bevy::mesh::Indices) {
        bevy::mesh::Mesh::insert_indices(this, indices)
    }

    /// Bevy: `bevy_mesh::mesh::Mesh::new`.
    pub fn mesh_new(
        primitive_topology: wgpu::PrimitiveTopology,
        asset_usage: bevy::asset::RenderAssetUsages,
    ) -> bevy::mesh::Mesh {
        bevy::mesh::Mesh::new(primitive_topology, asset_usage)
    }

    /// Bevy: `bevy_mesh::mesh::Mesh::remove_attribute`.
    pub fn mesh_remove_attribute(
        this: &mut bevy::mesh::Mesh,
        attribute: impl Into<bevy::mesh::MeshVertexAttributeId>,
    ) -> Option<bevy::mesh::VertexAttributeValues> {
        bevy::mesh::Mesh::remove_attribute(this, attribute)
    }

    /// Bevy: `bevy_mesh::mesh::Mesh::remove_indices`.
    pub fn mesh_remove_indices(this: &mut bevy::mesh::Mesh) -> Option<bevy::mesh::Indices> {
        bevy::mesh::Mesh::remove_indices(this)
    }

    /// Bevy: `bevy_mesh::vertex::MeshVertexAttribute::at_shader_location`.
    pub const fn mesh_vertex_attribute_at_shader_location(
        this: &bevy::mesh::MeshVertexAttribute,
        shader_location: u32,
    ) -> bevy::mesh::VertexAttributeDescriptor {
        bevy::mesh::MeshVertexAttribute::at_shader_location(this, shader_location)
    }

    /// Bevy: `bevy_mesh::vertex::MeshVertexAttribute::new`.
    pub const fn mesh_vertex_attribute_new(
        name: &'static str,
        id: u64,
        format: wgpu::VertexFormat,
    ) -> bevy::mesh::MeshVertexAttribute {
        bevy::mesh::MeshVertexAttribute::new(name, id, format)
    }

    /// Bevy: `bevy_camera::projection::OrthographicProjection::default_2d`.
    pub fn orthographic_projection_default_2d() -> bevy::camera::OrthographicProjection {
        bevy::camera::OrthographicProjection::default_2d()
    }

    /// Bevy: `bevy_camera::projection::OrthographicProjection::default_3d`.
    pub fn orthographic_projection_default_3d() -> bevy::camera::OrthographicProjection {
        bevy::camera::OrthographicProjection::default_3d()
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::painter::Painter::rect_filled`.
    pub fn painter_rect_filled(
        this: &bevy_egui::egui::Painter,
        rect: bevy_egui::egui::Rect,
        corner_radius: impl Into<bevy_egui::egui::CornerRadius>,
        fill_color: impl Into<bevy_egui::egui::Color32>,
    ) -> bevy_egui::egui::layers::ShapeIdx {
        bevy_egui::egui::Painter::rect_filled(this, rect, corner_radius, fill_color)
    }

    /// Bevy: `bevy_mesh::primitives::dim3::plane::Plane3d::Meshable::mesh`.
    pub fn plane3d_mesh<S: ?Sized + bevy::mesh::Meshable>(this: &S) -> S::Output {
        <S as bevy::mesh::Meshable>::mesh(this)
    }

    /// Bevy: `bevy_mesh::primitives::dim3::plane::PlaneMeshBuilder::MeshBuilder::build`.
    pub fn plane_mesh_builder_build<S: ?Sized + bevy::mesh::MeshBuilder>(
        this: &S,
    ) -> bevy::mesh::Mesh {
        <S as bevy::mesh::MeshBuilder>::build(this)
    }

    /// Bevy: `bevy_mesh::primitives::dim3::plane::PlaneMeshBuilder::size`.
    pub fn plane_mesh_builder_size(
        this: bevy::mesh::primitives::PlaneMeshBuilder,
        width: f32,
        height: f32,
    ) -> bevy::mesh::primitives::PlaneMeshBuilder {
        bevy::mesh::primitives::PlaneMeshBuilder::size(this, width, height)
    }

    /// Bevy: `bevy_camera::projection::Projection::custom`.
    pub fn projection_custom<P>(projection: P) -> bevy::camera::Projection
    where
        P: bevy::camera::CameraProjection + core::fmt::Debug + Send + Sync + Clone + 'static,
    {
        bevy::camera::Projection::custom::<P>(projection)
    }

    /// Bevy: `<Projection as From<PerspectiveProjection>>::from`.
    pub fn projection_from_perspective_projection(
        value: bevy::camera::PerspectiveProjection,
    ) -> bevy::camera::Projection {
        <bevy::camera::Projection as From<bevy::camera::PerspectiveProjection>>::from(value)
    }

    #[cfg(feature = "egui")]
    /// egui: `emath::rect::Rect::height`.
    pub fn rect_height(this: &bevy_egui::egui::Rect) -> f32 {
        bevy_egui::egui::Rect::height(this)
    }

    /// Bevy: `bevy_camera::visibility::render_layers::RenderLayers::from_layers`.
    pub fn render_layers_from_layers(
        layers: &[bevy::camera::visibility::Layer],
    ) -> bevy::camera::visibility::RenderLayers {
        bevy::camera::visibility::RenderLayers::from_layers(layers)
    }

    /// Bevy: `bevy_camera::visibility::render_layers::RenderLayers::intersects`.
    pub fn render_layers_intersects(
        this: &bevy::camera::visibility::RenderLayers,
        other: &bevy::camera::visibility::RenderLayers,
    ) -> bool {
        bevy::camera::visibility::RenderLayers::intersects(this, other)
    }

    /// Bevy: `bevy_camera::visibility::render_layers::RenderLayers::layer`.
    pub const fn render_layers_layer(
        n: bevy::camera::visibility::Layer,
    ) -> bevy::camera::visibility::RenderLayers {
        bevy::camera::visibility::RenderLayers::layer(n)
    }

    /// Bevy: `bevy_camera::visibility::render_layers::RenderLayers::none`.
    pub const fn render_layers_none() -> bevy::camera::visibility::RenderLayers {
        bevy::camera::visibility::RenderLayers::none()
    }

    /// Bevy: `bevy_camera::visibility::render_layers::RenderLayers::with`.
    pub fn render_layers_with(
        this: bevy::camera::visibility::RenderLayers,
        layer: bevy::camera::visibility::Layer,
    ) -> bevy::camera::visibility::RenderLayers {
        bevy::camera::visibility::RenderLayers::with(this, layer)
    }

    /// Bevy: `bevy_camera::visibility::render_layers::RenderLayers::without`.
    pub fn render_layers_without(
        this: bevy::camera::visibility::RenderLayers,
        layer: bevy::camera::visibility::Layer,
    ) -> bevy::camera::visibility::RenderLayers {
        bevy::camera::visibility::RenderLayers::without(this, layer)
    }

    /// Bevy: `bevy_camera::camera::RenderTarget::normalize`.
    pub fn render_target_normalize(
        this: &bevy::camera::RenderTarget,
        primary_window: Option<bevy::ecs::entity::Entity>,
    ) -> Option<bevy::camera::NormalizedRenderTarget> {
        bevy::camera::RenderTarget::normalize(this, primary_window)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::response::Response::changed`.
    pub fn response_changed(this: &bevy_egui::egui::Response) -> bool {
        bevy_egui::egui::Response::changed(this)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::response::Response::clicked`.
    pub fn response_clicked(this: &bevy_egui::egui::Response) -> bool {
        bevy_egui::egui::Response::clicked(this)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::response::Response::hovered`.
    pub fn response_hovered(this: &bevy_egui::egui::Response) -> bool {
        bevy_egui::egui::Response::hovered(this)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::response::Response::interact`.
    pub fn response_interact(
        this: &bevy_egui::egui::Response,
        sense: bevy_egui::egui::Sense,
    ) -> bevy_egui::egui::Response {
        bevy_egui::egui::Response::interact(this, sense)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::response::Response::on_hover_text`.
    pub fn response_on_hover_text(
        this: bevy_egui::egui::Response,
        text: impl Into<bevy_egui::egui::WidgetText>,
    ) -> bevy_egui::egui::Response {
        bevy_egui::egui::Response::on_hover_text(this, text)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::widget_text::RichText::color`.
    pub fn rich_text_color(
        this: bevy_egui::egui::RichText,
        color: impl Into<bevy_egui::egui::Color32>,
    ) -> bevy_egui::egui::RichText {
        bevy_egui::egui::RichText::color(this, color)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::widget_text::RichText::monospace`.
    pub fn rich_text_monospace(this: bevy_egui::egui::RichText) -> bevy_egui::egui::RichText {
        bevy_egui::egui::RichText::monospace(this)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::widget_text::RichText::new`.
    pub fn rich_text_new(text: impl Into<String>) -> bevy_egui::egui::RichText {
        bevy_egui::egui::RichText::new(text)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::widget_text::RichText::small`.
    pub fn rich_text_small(this: bevy_egui::egui::RichText) -> bevy_egui::egui::RichText {
        bevy_egui::egui::RichText::small(this)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::widget_text::RichText::weak`.
    pub fn rich_text_weak(this: bevy_egui::egui::RichText) -> bevy_egui::egui::RichText {
        bevy_egui::egui::RichText::weak(this)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::containers::scroll_area::ScrollArea::auto_shrink`.
    pub fn scroll_area_auto_shrink(
        this: bevy_egui::egui::ScrollArea,
        auto_shrink: impl Into<bevy_egui::egui::Vec2b>,
    ) -> bevy_egui::egui::ScrollArea {
        bevy_egui::egui::ScrollArea::auto_shrink(this, auto_shrink)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::containers::scroll_area::ScrollArea::horizontal`.
    pub fn scroll_area_horizontal() -> bevy_egui::egui::ScrollArea {
        bevy_egui::egui::ScrollArea::horizontal()
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::containers::scroll_area::ScrollArea::id_salt`.
    pub fn scroll_area_id_salt(
        this: bevy_egui::egui::ScrollArea,
        id_salt: impl std::hash::Hash,
    ) -> bevy_egui::egui::ScrollArea {
        bevy_egui::egui::ScrollArea::id_salt(this, id_salt)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::containers::scroll_area::ScrollArea::max_height`.
    pub fn scroll_area_max_height(
        this: bevy_egui::egui::ScrollArea,
        max_height: f32,
    ) -> bevy_egui::egui::ScrollArea {
        bevy_egui::egui::ScrollArea::max_height(this, max_height)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::containers::scroll_area::ScrollArea::show`.
    pub fn scroll_area_show<R>(
        this: bevy_egui::egui::ScrollArea,
        ui: &mut bevy_egui::egui::Ui,
        add_contents: impl FnOnce(&mut bevy_egui::egui::Ui) -> R,
    ) -> bevy_egui::egui::scroll_area::ScrollAreaOutput<R> {
        bevy_egui::egui::ScrollArea::show::<R>(this, ui, add_contents)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::containers::scroll_area::ScrollArea::vertical`.
    pub fn scroll_area_vertical() -> bevy_egui::egui::ScrollArea {
        bevy_egui::egui::ScrollArea::vertical()
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::sense::Sense::click`.
    pub fn sense_click() -> bevy_egui::egui::Sense {
        bevy_egui::egui::Sense::click()
    }

    /// Bevy: `<SkinnedMeshInverseBindposes as From<Vec<Mat4>>>::from`.
    pub fn skinned_mesh_inverse_bindposes_from_vec(
        value: Vec<bevy::math::Mat4>,
    ) -> bevy::mesh::skinning::SkinnedMeshInverseBindposes {
        <bevy::mesh::skinning::SkinnedMeshInverseBindposes as From<Vec<bevy::math::Mat4>>>::from(
            value,
        )
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::widgets::slider::Slider<'a>::custom_formatter`.
    pub fn slider_custom_formatter<'a>(
        this: bevy_egui::egui::Slider<'a>,
        formatter: impl 'a + Fn(f64, core::ops::RangeInclusive<usize>) -> String,
    ) -> bevy_egui::egui::Slider<'a> {
        bevy_egui::egui::Slider::custom_formatter(this, formatter)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::widgets::slider::Slider<'a>::fixed_decimals`.
    pub fn slider_fixed_decimals<'a>(
        this: bevy_egui::egui::Slider<'a>,
        num_decimals: usize,
    ) -> bevy_egui::egui::Slider<'a> {
        bevy_egui::egui::Slider::fixed_decimals(this, num_decimals)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::widgets::slider::Slider<'a>::integer`.
    pub fn slider_integer<'a>(this: bevy_egui::egui::Slider<'a>) -> bevy_egui::egui::Slider<'a> {
        bevy_egui::egui::Slider::integer(this)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::widgets::slider::Slider<'a>::logarithmic`.
    pub fn slider_logarithmic<'a>(
        this: bevy_egui::egui::Slider<'a>,
        logarithmic: bool,
    ) -> bevy_egui::egui::Slider<'a> {
        bevy_egui::egui::Slider::logarithmic(this, logarithmic)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::widgets::slider::Slider<'a>::new`.
    pub fn slider_new<'a, Num: bevy_egui::egui::emath::Numeric>(
        value: &'a mut Num,
        range: core::ops::RangeInclusive<Num>,
    ) -> bevy_egui::egui::Slider<'a> {
        bevy_egui::egui::Slider::new::<Num>(value, range)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::widgets::slider::Slider<'a>::text`.
    pub fn slider_text<'a>(
        this: bevy_egui::egui::Slider<'a>,
        text: impl Into<bevy_egui::egui::WidgetText>,
    ) -> bevy_egui::egui::Slider<'a> {
        bevy_egui::egui::Slider::text(this, text)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::ui::Ui::add`.
    pub fn ui_add(
        this: &mut bevy_egui::egui::Ui,
        widget: impl bevy_egui::egui::Widget,
    ) -> bevy_egui::egui::Response {
        bevy_egui::egui::Ui::add(this, widget)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::ui::Ui::add_enabled_ui`.
    pub fn ui_add_enabled_ui<R>(
        this: &mut bevy_egui::egui::Ui,
        enabled: bool,
        add_contents: impl FnOnce(&mut bevy_egui::egui::Ui) -> R,
    ) -> bevy_egui::egui::InnerResponse<R> {
        bevy_egui::egui::Ui::add_enabled_ui::<R>(this, enabled, add_contents)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::ui::Ui::add_space`.
    pub fn ui_add_space(this: &mut bevy_egui::egui::Ui, amount: f32) {
        bevy_egui::egui::Ui::add_space(this, amount)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::ui::Ui::button`.
    pub fn ui_button<'a>(
        this: &mut bevy_egui::egui::Ui,
        atoms: impl bevy_egui::egui::IntoAtoms<'a>,
    ) -> bevy_egui::egui::Response {
        bevy_egui::egui::Ui::button(this, atoms)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::ui::Ui::checkbox`.
    pub fn ui_checkbox<'a>(
        this: &mut bevy_egui::egui::Ui,
        checked: &'a mut bool,
        atoms: impl bevy_egui::egui::IntoAtoms<'a>,
    ) -> bevy_egui::egui::Response {
        bevy_egui::egui::Ui::checkbox(this, checked, atoms)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::ui::Ui::colored_label`.
    pub fn ui_colored_label(
        this: &mut bevy_egui::egui::Ui,
        color: impl Into<bevy_egui::egui::Color32>,
        text: impl Into<bevy_egui::egui::RichText>,
    ) -> bevy_egui::egui::Response {
        bevy_egui::egui::Ui::colored_label(this, color, text)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::ui::Ui::ctx`.
    pub fn ui_ctx(this: &bevy_egui::egui::Ui) -> &bevy_egui::egui::Context {
        bevy_egui::egui::Ui::ctx(this)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::ui::Ui::horizontal`.
    pub fn ui_horizontal<R>(
        this: &mut bevy_egui::egui::Ui,
        add_contents: impl FnOnce(&mut bevy_egui::egui::Ui) -> R,
    ) -> bevy_egui::egui::InnerResponse<R> {
        bevy_egui::egui::Ui::horizontal::<R>(this, add_contents)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::ui::Ui::label`.
    pub fn ui_label(
        this: &mut bevy_egui::egui::Ui,
        text: impl Into<bevy_egui::egui::WidgetText>,
    ) -> bevy_egui::egui::Response {
        bevy_egui::egui::Ui::label(this, text)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::ui::Ui::painter`.
    pub fn ui_painter(this: &bevy_egui::egui::Ui) -> &bevy_egui::egui::Painter {
        bevy_egui::egui::Ui::painter(this)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::ui::Ui::push_id`.
    pub fn ui_push_id<R>(
        this: &mut bevy_egui::egui::Ui,
        id_salt: impl core::hash::Hash,
        add_contents: impl FnOnce(&mut bevy_egui::egui::Ui) -> R,
    ) -> bevy_egui::egui::InnerResponse<R> {
        bevy_egui::egui::Ui::push_id::<R>(this, id_salt, add_contents)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::ui::Ui::selectable_label`.
    pub fn ui_selectable_label<'a>(
        this: &mut bevy_egui::egui::Ui,
        checked: bool,
        text: impl bevy_egui::egui::IntoAtoms<'a>,
    ) -> bevy_egui::egui::Response {
        bevy_egui::egui::Ui::selectable_label(this, checked, text)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::ui::Ui::selectable_value`.
    pub fn ui_selectable_value<'a, Value: PartialEq>(
        this: &mut bevy_egui::egui::Ui,
        current_value: &mut Value,
        selected_value: Value,
        text: impl bevy_egui::egui::IntoAtoms<'a>,
    ) -> bevy_egui::egui::Response {
        bevy_egui::egui::Ui::selectable_value::<Value>(this, current_value, selected_value, text)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::ui::Ui::separator`.
    pub fn ui_separator(this: &mut bevy_egui::egui::Ui) -> bevy_egui::egui::Response {
        bevy_egui::egui::Ui::separator(this)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::ui::Ui::set_height`.
    pub fn ui_set_height(this: &mut bevy_egui::egui::Ui, height: f32) {
        bevy_egui::egui::Ui::set_height(this, height)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::ui::Ui::set_width`.
    pub fn ui_set_width(this: &mut bevy_egui::egui::Ui, width: f32) {
        bevy_egui::egui::Ui::set_width(this, width)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::ui::Ui::small_button`.
    pub fn ui_small_button(
        this: &mut bevy_egui::egui::Ui,
        text: impl Into<bevy_egui::egui::WidgetText>,
    ) -> bevy_egui::egui::Response {
        bevy_egui::egui::Ui::small_button(this, text)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::ui::Ui::strong`.
    pub fn ui_strong(
        this: &mut bevy_egui::egui::Ui,
        text: impl Into<bevy_egui::egui::RichText>,
    ) -> bevy_egui::egui::Response {
        bevy_egui::egui::Ui::strong(this, text)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::ui::Ui::style_mut`.
    pub fn ui_style_mut(this: &mut bevy_egui::egui::Ui) -> &mut bevy_egui::egui::Style {
        bevy_egui::egui::Ui::style_mut(this)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::ui::Ui::text_edit_singleline`.
    pub fn ui_text_edit_singleline<S: bevy_egui::egui::widgets::text_edit::TextBuffer>(
        this: &mut bevy_egui::egui::Ui,
        text: &mut S,
    ) -> bevy_egui::egui::Response {
        bevy_egui::egui::Ui::text_edit_singleline::<S>(this, text)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::ui::Ui::visuals_mut`.
    pub fn ui_visuals_mut(this: &mut bevy_egui::egui::Ui) -> &mut bevy_egui::egui::Visuals {
        bevy_egui::egui::Ui::visuals_mut(this)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::ui::Ui::weak`.
    pub fn ui_weak(
        this: &mut bevy_egui::egui::Ui,
        text: impl Into<bevy_egui::egui::RichText>,
    ) -> bevy_egui::egui::Response {
        bevy_egui::egui::Ui::weak(this, text)
    }

    #[cfg(feature = "egui")]
    /// egui: `emath::vec2::vec2`.
    pub const fn vec2(x: f32, y: f32) -> bevy_egui::egui::Vec2 {
        bevy_egui::egui::vec2(x, y)
    }

    /// Bevy: `bevy_mesh::vertex::VertexAttributeValues::as_float3`.
    pub fn vertex_attribute_values_as_float3(
        this: &bevy::mesh::VertexAttributeValues,
    ) -> Option<&[[f32; 3]]> {
        bevy::mesh::VertexAttributeValues::as_float3(this)
    }

    /// Bevy: `bevy_mesh::vertex::VertexAttributeValues::len`.
    pub fn vertex_attribute_values_len(this: &bevy::mesh::VertexAttributeValues) -> usize {
        bevy::mesh::VertexAttributeValues::len(this)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::containers::window::Window<'open>::anchor`.
    pub fn window_anchor<'open>(
        this: bevy_egui::egui::Window<'open>,
        align: bevy_egui::egui::Align2,
        offset: impl Into<bevy_egui::egui::Vec2>,
    ) -> bevy_egui::egui::Window<'open> {
        bevy_egui::egui::Window::anchor(this, align, offset)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::containers::window::Window<'open>::collapsible`.
    pub fn window_collapsible<'open>(
        this: bevy_egui::egui::Window<'open>,
        collapsible: bool,
    ) -> bevy_egui::egui::Window<'open> {
        bevy_egui::egui::Window::collapsible(this, collapsible)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::containers::window::Window<'open>::frame`.
    pub fn window_frame<'open>(
        this: bevy_egui::egui::Window<'open>,
        frame: bevy_egui::egui::Frame,
    ) -> bevy_egui::egui::Window<'open> {
        bevy_egui::egui::Window::frame(this, frame)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::containers::window::Window<'open>::movable`.
    pub fn window_movable<'open>(
        this: bevy_egui::egui::Window<'open>,
        movable: bool,
    ) -> bevy_egui::egui::Window<'open> {
        bevy_egui::egui::Window::movable(this, movable)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::containers::window::Window<'open>::new`.
    pub fn window_new<'open>(
        title: impl Into<bevy_egui::egui::WidgetText>,
    ) -> bevy_egui::egui::Window<'open> {
        bevy_egui::egui::Window::new(title)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::containers::window::Window<'open>::resizable`.
    pub fn window_resizable<'open>(
        this: bevy_egui::egui::Window<'open>,
        resizable: impl Into<bevy_egui::egui::Vec2b>,
    ) -> bevy_egui::egui::Window<'open> {
        bevy_egui::egui::Window::resizable(this, resizable)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::containers::window::Window<'_>::show`.
    pub fn window_show<R>(
        this: bevy_egui::egui::Window<'_>,
        ctx: &bevy_egui::egui::Context,
        add_contents: impl FnOnce(&mut bevy_egui::egui::Ui) -> R,
    ) -> Option<bevy_egui::egui::InnerResponse<Option<R>>> {
        bevy_egui::egui::Window::show::<R>(this, ctx, add_contents)
    }

    #[cfg(feature = "egui")]
    /// egui: `egui::containers::window::Window<'open>::title_bar`.
    pub fn window_title_bar<'open>(
        this: bevy_egui::egui::Window<'open>,
        title_bar: bool,
    ) -> bevy_egui::egui::Window<'open> {
        bevy_egui::egui::Window::title_bar(this, title_bar)
    }
}
