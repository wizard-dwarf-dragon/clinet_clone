//! The live half of the texture-filter policy: `trilinear` and `anisotropic` applied to textures
//! that are *already resident*, so the two settings move in the session instead of at the next
//! launch.
//!
//! The reference could not do this. Its sampler state lived inside each `TextureCreate` call
//! (`0x449ae0` reads the two globals and bakes the result into the texture object) and nothing
//! kept a list of live textures, which is why its own video options say "enabled upon restart".
//! Two things let us:
//!
//! 1. A governed sampler wears [`benilla_assets::POLICY_SAMPLER_LABEL`], written by the one
//!    constructor [`TexFilterSetting::descriptor`]. That is how this module tells a texture that
//!    takes the policy from one of the six `applyGlobal = 0` subsystems that keeps its own mode.
//! 2. Extraction of a `RENDER_WORLD`-only `Image` takes its *pixels* and leaves the asset behind
//!    (`bevy_render`'s `extract_render_asset` calls `take_gpu_data`, which `Option::take`s
//!    `image.data`). So every resident texture's own `ImageSamplerDescriptor` is still readable in
//!    the main world, for nothing, at any time — there is no ledger to keep and none to go stale.
//!
//! The work is then two halves that have to land in the same frame:
//!
//! - [`refresh_policy_samplers`] (render world, `ExtractSchedule`) replaces `GpuImage::sampler` on
//!   every governed texture. A `wgpu` sampler is immutable, so this is a fresh one per texture
//!   built from that texture's own descriptor with only the policy's two fields re-stamped.
//! - [`invalidate_policy_materials`] (main world) touches every material asset of the four types
//!   that bind a governed texture. A bind group captured the OLD sampler when it was built, and
//!   nothing in Bevy invalidates one because an image it names changed; a `get_mut` raises
//!   `AssetEvent::Modified`, which is what makes `prepare_materials` build it again.
//!
//! Both key off [`benilla_assets::tex_filter_revision`] with a remembered copy, so they fire on
//! the same revision in the same frame — and the render half runs in extract, which is before
//! every `Prepare`, so the rebuilt bind groups read the new samplers rather than racing them.
//!
//! What this costs is paid once per change, and it is why the Options row commits on Apply rather
//! than on the drag: one sampler per resident texture and one bind group per material. Nothing is
//! re-uploaded — the pixels never move — so it is allocation and descriptor work, not bandwidth.
//!
//! `static_gx` is not here. It builds its own bind groups from two samplers of its own
//! (`GxPipelines`), so it refreshes itself off the same revision
//! (`static_gx::render::refresh_gx_samplers`).
//!
//! One deliberate gap: `blp::point_sprite_image` (weather's point sprites) reads the policy's mip
//! filter at load without taking its anisotropy, and carries no label, so it is not refreshed. It
//! is an `applyGlobal = 0` subsystem in the reference — a hard-coded mode 4 — so what it keeps is
//! a filter it should arguably never have read, not one a change ought to move.
//! `exactly_the_reference_s_apply_global_lanes_are_governed` names it on that side of the split.

use benilla_assets::materials::{LiquidMaterial, TerrainMaterial, WdlMaterial, WowModelMaterial};
use benilla_assets::{governed_sampler, tex_filter, tex_filter_revision};
use bevy::asset::{Asset, AssetId};
use bevy::image::Image;
use bevy::prelude::*;

use bevy::render::render_asset::RenderAssets;
use bevy::render::renderer::RenderDevice;
use bevy::render::texture::GpuImage;
use bevy::render::Extract;
use bevy::render::ExtractSchedule;
use bevy::render::RenderApp;

/// Wires both halves. Added by [`crate::world_plugins::WorldPlugins`] after the four
/// `MaterialPlugin`s, since the main-world half writes their `Assets<M>`.
pub struct TexFilterLivePlugin;

impl Plugin for TexFilterLivePlugin {
    fn build(&self, app: &mut App) {
        // `Last`: after anything that could write the CVar this frame (the observer runs on the
        // write, the Options row's Apply is a UI frame), so the touch and the extract that follows
        // it are one frame apart from nothing.
        //
        // The four world-art types, which are every material in `benilla-assets` — ground, M2 and
        // WMO, the liquid sheets, the low-detail horizon. Lanes outside this crate register their
        // own beside their own `MaterialPlugin`.
        app.add_systems(
            Last,
            (
                invalidate_materials::<TerrainMaterial>,
                invalidate_materials::<WowModelMaterial>,
                invalidate_materials::<LiquidMaterial>,
                invalidate_materials::<WdlMaterial>,
            ),
        );
        // A headless app (`world-viewer`'s tests, the booth) has no render app; the main-world
        // half is harmless there and the render half simply never exists.
        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app.add_systems(ExtractSchedule, refresh_policy_samplers);
        }
    }
}

/// Whether a remembered revision has moved, seeding itself on the first call.
///
/// The seed is why nothing happens at boot: every texture resident at the first frame was sampled
/// at the policy the CVar load published, so there is nothing to re-stamp, and re-stamping anyway
/// would spend a bind-group rebuild of the whole world during the world load. The cost is that two
/// publishes before the first frame read as one — which needs a `SetCVar` from an addon in the
/// same startup as `config.toml`, and the textures that load after it take the new policy at load.
pub(crate) fn revision_moved(seen: &mut Option<u32>) -> bool {
    let now = tex_filter_revision();
    seen.replace(now).is_some_and(|was| was != now)
}

/// Re-sample every resident governed texture. See the module doc for why the descriptors are still
/// readable and why this sits in `ExtractSchedule`.
fn refresh_policy_samplers(
    images: Extract<Res<Assets<Image>>>,
    mut gpu_images: ResMut<RenderAssets<GpuImage>>,
    device: Res<RenderDevice>,
    mut seen: Local<Option<u32>>,
) {
    if !revision_moved(&mut seen) {
        return;
    }
    let filter = tex_filter();
    let mut restamped = 0usize;
    for (id, image) in images.iter() {
        let Some(desc) = governed_sampler(image) else {
            continue;
        };
        // Not yet prepared (loaded this frame): it will be built from the live policy anyway.
        let Some(gpu) =
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_assets_get_mut(
                &mut *gpu_images,
                id,
            )
        else {
            continue;
        };
        let mut desc = desc.clone();
        filter.restamp(&mut desc);
        gpu.sampler =
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::render_device_create_sampler(
                &device,
                &renderer_feeder::RendererFeeder::image_sampler_descriptor_as_wgpu(&desc),
            );
        restamped += 1;
    }
    info!(
        "tex filter: re-sampled {restamped} resident textures — mode {}, anisotropy {}",
        filter.mode(),
        filter.anisotropy_clamp()
    );
}

/// Raise `AssetEvent::Modified` on every asset of one material type when the policy moves, so its
/// bind group is built again against the samplers [`refresh_policy_samplers`] has just replaced.
///
/// **Register this for every material whose `AsBindGroup` names a policy-governed image**, in the
/// crate that owns it — `register_invalidation` does it for the four world-art types here, and
/// `benilla_app::world_shadow` for the cutout shadow caster, which deliberately reuses the forward
/// pass's own leaf handle.
///
/// An omission is silent in the worst way: the texture is re-sampled, so a *newly* built bind group
/// is right and the one already in the cache is wrong, which means part of the frame changes and
/// part does not. Finding one is a measurement, not an assertion — the boot-vs-late capture A/B in
/// `docs/upstream/GRAPHICS.md` is what caught the shadow caster, as a dapple of stale tree shadow on an
/// otherwise correct road.
pub fn invalidate_materials<A: Asset>(mut seen: Local<Option<u32>>, mut assets: ResMut<Assets<A>>) {
    if !revision_moved(&mut seen) {
        return;
    }
    // Collected first: `get_mut` borrows the collection, and the `Modified` event it raises is the
    // whole point of the call — nothing here reads or writes the material itself.
    let ids: Vec<AssetId<A>> = assets.ids().collect();
    for id in &ids {
        let _ = assets.get_mut(*id);
    }
    info!(
        "tex filter: {} {} bind groups queued for rebuild",
        ids.len(),
        // `ExtendedMaterial<StandardMaterial, LiquidExt>` ends in the extension's name and a
        // closing angle bracket; the bracket is what makes the log read "LiquidExt>".
        core::any::type_name::<A>()
            .trim_end_matches('>')
            .rsplit("::")
            .next()
            .unwrap_or("")
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The seed, which is the whole reason nothing re-samples the world during the world load:
    /// the first look at the revision only remembers it.
    #[test]
    fn a_remembered_revision_seeds_itself_before_it_ever_reports_a_move() {
        let mut seen = None;
        assert!(
            !revision_moved(&mut seen),
            "the first call seeds; acting on it would rebuild every bind group at boot"
        );
        assert!(
            !revision_moved(&mut seen),
            "and a revision that has not moved keeps reporting nothing"
        );
        benilla_assets::publish_tex_filter(benilla_assets::TexFilterSetting {
            trilinear: true,
            aniso: if tex_filter().aniso == 8 { 2 } else { 8 },
        });
        assert!(revision_moved(&mut seen), "a publish has to be seen once");
        assert!(!revision_moved(&mut seen), "and only once");
    }

    /// [`TexFilterLivePlugin`] names its four world-art material types by hand, and a fifth in
    /// `benilla-assets` would be a silent omission — the ground, or every model, keeping a stale
    /// sampler with nothing to say so. (A material in another crate is that crate's to register;
    /// this guards only the set that lives beside the lanes.)
    ///
    /// `benilla-assets`' `materials.rs` is the home of every material that draws world art, which
    /// is the same thing as every material that binds an image sampled under the policy (ground,
    /// M2 and WMO, the liquid sheets, the low-detail horizon). The other `ExtendedMaterial`s in
    /// the tree — sky, clouds, sun, stars — live in `benilla-world` beside their own lanes and
    /// carry their own samplers, so this scan is deliberately that one file.
    #[test]
    fn the_four_invalidated_types_are_every_world_art_material_there_is() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../benilla-assets/src/materials.rs");
        let src = std::fs::read_to_string(&path).expect("benilla-assets materials.rs is readable");
        let mut declared: Vec<&str> = src
            .lines()
            .filter_map(|l| l.trim().strip_prefix("pub type "))
            .filter(|l| l.contains("= ExtendedMaterial<"))
            .filter_map(|l| l.split_whitespace().next())
            .collect();
        declared.sort_unstable();

        let mut invalidated = vec![
            "TerrainMaterial",
            "WowModelMaterial",
            "LiquidMaterial",
            "WdlMaterial",
        ];
        invalidated.sort_unstable();
        assert_eq!(
            declared,
            invalidated,
            "a world-art material was added or renamed in {}: add it to \
             `invalidate_policy_materials` too, or its bind groups keep the old sampler when \
             `trilinear` or `anisotropic` moves",
            path.display()
        );
    }
}
