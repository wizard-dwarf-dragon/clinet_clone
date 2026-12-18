//! Bevy's 2D opaque pass, skipped when both its phases are empty, which on our cameras they always
//! are (UI quads are transparent, Bevy UI and egui draw in their own nodes). The first pass to
//! touch the view target clears it, so the transparent pass after it takes the clear.
//! Registered under Bevy's own label: `add_node` is a map insert, so it replaces the node and the
//! edges keyed by label carry over.

use bevy::core_pipeline::core_2d::graph::Core2d;
use bevy::core_pipeline::core_2d::graph::Node2d;
use bevy::core_pipeline::core_2d::AlphaMask2d;
use bevy::core_pipeline::core_2d::Opaque2d;
use bevy::ecs::query::QueryItem;
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::render_graph::NodeRunError;
use bevy::render::render_graph::RenderGraphContext;
use bevy::render::render_graph::ViewNode;
use bevy::render::render_graph::ViewNodeRunner;
use bevy::render::render_phase::ViewBinnedRenderPhases;
use bevy::render::render_resource::CommandEncoderDescriptor;
use bevy::render::render_resource::RenderPassDescriptor;
use bevy::render::render_resource::StoreOp;
use bevy::render::renderer::RenderContext;
use bevy::render::view::ExtractedView;
use bevy::render::view::ViewDepthTexture;
use bevy::render::view::ViewTarget;
use bevy::render::RenderApp;

#[derive(Default)]
struct SkipEmptyOpaque2dNode;

impl ViewNode for SkipEmptyOpaque2dNode {
    type ViewQuery = (
        &'static ExtractedCamera,
        &'static ExtractedView,
        &'static ViewTarget,
        &'static ViewDepthTexture,
    );

    fn run<'w>(
        &self,
        graph: &mut RenderGraphContext,
        render_context: &mut RenderContext<'w>,
        (camera, view, target, depth): QueryItem<'w, '_, Self::ViewQuery>,
        world: &'w World,
    ) -> Result<(), NodeRunError> {
        let (Some(opaque_phases), Some(alpha_mask_phases)) = (
            world.get_resource::<ViewBinnedRenderPhases<Opaque2d>>(),
            world.get_resource::<ViewBinnedRenderPhases<AlphaMask2d>>(),
        ) else {
            return Ok(());
        };
        let view_entity = <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_graph_context_view_entity(graph);
        let (Some(opaque_phase), Some(alpha_mask_phase)) = (
            opaque_phases.get(&view.retained_view_entity),
            alpha_mask_phases.get(&view.retained_view_entity),
        ) else {
            return Ok(());
        };
        // The one line Bevy's node lacks: the transparent pass that follows opens unconditionally
        // and takes the target's first-call clear.
        if <active_renderer::ActiveRenderer as ::renderer::Renderer>::binned_render_phase_is_empty(opaque_phase) && <active_renderer::ActiveRenderer as ::renderer::Renderer>::binned_render_phase_is_empty(alpha_mask_phase) {
            return Ok(());
        }

        let diagnostics = <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_context_diagnostic_recorder(render_context);
        let color_attachments = [Some(<active_renderer::ActiveRenderer as ::renderer::Renderer>::view_target_get_color_attachment(target))];
        let depth_stencil_attachment = Some(<active_renderer::ActiveRenderer as ::renderer::Renderer>::view_depth_texture_get_attachment(depth, StoreOp::Store));

        <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_context_add_command_buffer_generation_task(&mut *render_context, move |render_device| {
            let mut command_encoder =
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_device_create_command_encoder(&render_device, &CommandEncoderDescriptor {
                    label: Some("main_opaque_pass_2d_command_encoder"),
                });
            let render_pass = <active_renderer::ActiveRenderer as ::renderer::Renderer>::command_encoder_begin_render_pass(&mut command_encoder, &RenderPassDescriptor {
                label: Some("main_opaque_pass_2d"),
                color_attachments: &color_attachments,
                depth_stencil_attachment,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            let mut render_pass = <active_renderer::ActiveRenderer as ::renderer::Renderer>::tracked_render_pass_new(&render_device, render_pass);
            let pass_span = <active_renderer::ActiveRenderer as ::renderer::Renderer>::record_diagnostics_pass_span_tracked_render_pass(&diagnostics, &mut render_pass, "main_opaque_pass_2d");
            if let Some(viewport) = camera.viewport.as_ref() {
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::tracked_render_pass_set_camera_viewport(&mut render_pass, viewport);
            }
            if !<active_renderer::ActiveRenderer as ::renderer::Renderer>::binned_render_phase_is_empty(opaque_phase) {
                if let Err(err) = <active_renderer::ActiveRenderer as ::renderer::Renderer>::binned_render_phase_render(opaque_phase, &mut render_pass, world, view_entity) {
                    error!("Error encountered while rendering the 2d opaque phase {err:?}");
                }
            }
            if !<active_renderer::ActiveRenderer as ::renderer::Renderer>::binned_render_phase_is_empty(alpha_mask_phase) {
                if let Err(err) = <active_renderer::ActiveRenderer as ::renderer::Renderer>::binned_render_phase_render(alpha_mask_phase, &mut render_pass, world, view_entity) {
                    error!("Error encountered while rendering the 2d alpha mask phase {err:?}");
                }
            }
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::pass_span_guard_end_tracked_render_pass(pass_span, &mut render_pass);
            drop(render_pass);
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::command_encoder_finish(command_encoder)
        });
        Ok(())
    }
}

/// Replaces Bevy's 2D opaque node; must be added after `DefaultPlugins` registers the original
/// (by [`crate::ui_pass::PlayerUiPlugin`]).
pub(crate) struct SkipEmptyOpaque2dPlugin;

impl Plugin for SkipEmptyOpaque2dPlugin {
    fn build(&self, app: &mut App) {
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        <active_renderer::ActiveRenderer as ::renderer::Renderer>::sub_app_add_render_graph_node::<
            _,
            ViewNodeRunner<SkipEmptyOpaque2dNode>,
        >(&mut *render_app, Core2d, Node2d::MainOpaquePass);
    }
}
