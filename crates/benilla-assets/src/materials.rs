//! The render materials: the four `ExtendedMaterial`s the world is drawn with (terrain splat,
//! M2/WMO model, WDL far band, liquid surface) and the WGSL each one binds.
//!
//! The WGSL is embedded (`embedded://benilla_assets/shaders/…`), not served: a relative path would
//! resolve against the host binary's `AssetPlugin::file_path` and render nothing elsewhere.

use bevy::image::Image;
use bevy::mesh::Mesh;
use bevy::mesh::MeshVertexBufferLayoutRef;
use bevy::pbr::ExtendedMaterial;
use bevy::pbr::MaterialExtension;
use bevy::pbr::MaterialExtensionKey;
use bevy::pbr::MaterialExtensionPipeline;
use bevy::pbr::MeshPipelineKey;
use bevy::prelude::StandardMaterial;
use bevy::prelude::*;
use bevy::render::render_resource::AsBindGroup;
use bevy::render::render_resource::BindGroupLayoutEntry;
use bevy::render::render_resource::BindingType;
use bevy::render::render_resource::BlendComponent;
use bevy::render::render_resource::BlendFactor;
use bevy::render::render_resource::BlendOperation;
use bevy::render::render_resource::BlendState;
use bevy::render::render_resource::Buffer;
use bevy::render::render_resource::BufferBindingType;
use bevy::render::render_resource::CompareFunction;
use bevy::render::render_resource::DownlevelFlags;
use bevy::render::render_resource::RenderPipelineDescriptor;
use bevy::render::render_resource::ShaderStages;
use bevy::render::render_resource::SpecializedMeshPipelineError;
use bevy::render::render_resource::StorageTextureAccess;
use bevy::render::render_resource::WgpuLimits;
use bevy::shader::load_shader_library;
use bevy::shader::Shader;
use bevy::shader::ShaderRef;
use render_records::MaterialData;

/// Compile the WGSL files into the binary and register them under
/// `embedded://benilla_assets/shaders/…`. Call **after** Bevy's `AssetPlugin` (it fills the
/// registry that plugin creates); [`crate::register_asset_loaders`] already does.
pub fn register_shaders(app: &mut App) {
    // The `load_shader_library!` calls below allocate a `Handle<Shader>`, which bevy refuses
    // ("the asset type has not been initialized") unless something has initialised the type. The
    // render plugins do; an app that wants only the loaders has none, and on 0.18 that turned the
    // six end-to-end pipeline tests red at once — a dependency's doing, invisible to the
    // no-install gate because all six are data-gated and skip there.
    //
    // Guarded, because `init_asset` *inserts* `Assets<Shader>`: calling it where the render
    // plugins already ran would drop every shader they had loaded.
    if !app.world().contains_resource::<Assets<Shader>>() {
        app.init_asset::<Shader>();
    }
    bevy::asset::embedded_asset!(app, "shaders/terrain.wgsl");
    bevy::asset::embedded_asset!(app, "shaders/wow_model.wgsl");
    bevy::asset::embedded_asset!(app, "shaders/wdl.wgsl");
    bevy::asset::embedded_asset!(app, "shaders/liquid.wgsl");
    // MONKEY (shadow hook): register the importable shadow-contribution library `benilla::shadow_hook`
    // (loaded eagerly so `#import benilla::shadow_hook` resolves in terrain/model/static_gx). This is
    // the ONE place the realtime directional-shadow term lives; the receivers just call into it.
    load_shader_library!(app, "shaders/shadow_hook.wgsl");
    // M2: the scene inputs, declared once. `benilla::scene` is what every shader asks (the frame's
    // light, point lights and their shadows, fog, rain shelter); `benilla::model_regions` the
    // per-model rows on the same buffer; `benilla::scene_layout` holds the layout and bindings
    // both read; `benilla::light_shadow` samples the light-shadow cubes.
    load_shader_library!(app, "shaders/light_shadow.wgsl");
    load_shader_library!(app, "shaders/scene_layout.wgsl");
    load_shader_library!(app, "shaders/scene.wgsl");
    load_shader_library!(app, "shaders/model_regions.wgsl");
    // M3: `benilla::surface_bits`, generated from the adapter's one bit table.
    crate::surface_bits::register(app);
    // MONKEY (p0 MonkeyFrame): `benilla::monkey_frame`, the frame settings block `scene_layout`
    // declares after the point table.
    load_shader_library!(app, "shaders/monkey_frame.wgsl");
    // MONKEY (p0 fog hook): `benilla::fog_hook`, the one distance-fog law all seven receivers call.
    load_shader_library!(app, "shaders/fog_hook.wgsl");
    // MONKEY (post): shared opt-in HDR multipliers; tier 0 is an exact identity.
    load_shader_library!(app, "shaders/emissive_hook.wgsl");
    // MONKEY (wet): `benilla::wet_hook`, the rain-on-surfaces look terrain/model/static_gx call.
    load_shader_library!(app, "shaders/wet_hook.wgsl");
    // GFX (parallax): `benilla::parallax_hook`, the relief march terrain, static_gx and wow_model call.
    load_shader_library!(app, "shaders/parallax_hook.wgsl");
    // MODERN (lighting): `benilla::light_hook`, the linear light recipe the receivers share.
    // MONKEY (enhanced water): the optional water module, `benilla::enhanced_water` (docs/upstream/WATER.md).
}

/// The WDL far-band shader's source, for the tests that live beside the renderer (`wdl.rs`).
pub const WDL_WGSL: &str = include_str!("shaders/wdl.wgsl");

/// Alpha-test reference for blend mode 1 (`Blend_AlphaKey`): 224 in the reference's
/// per-blend-mode table at `0x85ad20`, `{0, 224, 1, 1, 1, 1, 1, 0, 0, 0, 0}`. Must stay in sync
/// with `VANILLA_ALPHA_KEY` in `shaders/wow_model.wgsl`.
pub const VANILLA_ALPHA_KEY_REF: f32 = 224.0 / 255.0;

/// `StandardMaterial` plus the per-tile layer-blend extension.
pub type TerrainMaterial = ExtendedMaterial<StandardMaterial, TerrainExtension>;

/// World models (doodads, WMOs, creatures, GameObjects) lit in gamma space like terrain, not by
/// PBR; `StandardMaterial` carries only the texture, alpha mode and culling.
pub type WowModelMaterial = ExtendedMaterial<StandardMaterial, WowModelExt>;

/// Pipeline-specialization key for [`WowModelExt`]: the depth and blend states Bevy's `AlphaMode`
/// cannot express, read from the surface bits ([`crate::surface_bits`]). `fade` is the fade twin
/// and `clutter` ground cover; both fade opacity with depth-write on, as the reference does.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct WowModelKey {
    fade: bool,
    clutter: bool,
    /// Additive glow card.
    additive: bool,
    no_depth_write: bool,
    no_depth_test: bool,
    /// The multiply blends.
    modulate: bool,
    modulate2x: bool,
    /// The depth-prime twin (`model_render::zfill_material`).
    zfill: bool,
    /// Far side of the water plane.
    far_side: bool,
    /// Drawn at infinity (a WMO skybox), a key axis because only this model's depth is pinned.
    sky_depth: bool,
    /// MONKEY (skybox): a second texture layer, the `WOW_STAGE1` shader def.
    stage1: bool,
    // The coplanar layer is deliberately not a key axis (a pipeline per batch index stalls a
    // city's first sight): the file-order layering (`0x6b4f10`/`0x6b5190`) rides `surface.w`.
}

impl From<&WowModelExt> for WowModelKey {
    fn from(e: &WowModelExt) -> Self {
        use crate::surface_bits as sb;
        let has = |bit| e.surface.x & bit != 0;
        Self {
            fade: has(sb::FADE_TWIN),
            clutter: has(sb::GROUND_COVER),
            additive: has(sb::ADDITIVE),
            no_depth_write: has(sb::NO_DEPTH_WRITE),
            no_depth_test: has(sb::NO_DEPTH_TEST),
            modulate: has(sb::MODULATE),
            modulate2x: has(sb::MODULATE_2X),
            zfill: has(sb::ZFILL),
            far_side: has(sb::FAR_SIDE),
            sky_depth: has(sb::AT_INFINITY),
            stage1: e.surface.z != 0,
        }
    }
}

/// The Bevy adapter's own drawing choices for one model material: never in the records.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ModelDraw {
    /// The fade blend twin every fade rides.
    pub fade_twin: bool,
    /// The fade twin of a cutout source keeps the cutout on its unfaded alpha.
    pub twin_cutout: bool,
    /// The depth-prime twin.
    pub zfill: bool,
    /// Pin the output alpha to 1 (a guard for Metal, where an opaque draw has bound a blending
    /// pipeline with an extra camera).
    pub opaque_guard: bool,
    /// A normal map is bound.
    pub normal_map: bool,
}

impl WowModelExt {
    /// The adapter's translation of a material record into the model shader's `surface` word: the
    /// bits (shared and model-only, plus the private ones in `draw`), the fog colour, the second
    /// layer and the coplanar layer. The relief marches only with a bound normal map.
    pub fn surface_of(m: &MaterialData, draw: ModelDraw) -> UVec4 {
        use crate::surface_bits as sb;
        let bits = sb::shared_bits(m)
            | sb::model_bits(m)
            | (u32::from(draw.opaque_guard) * sb::OPAQUE_GUARD)
            | (u32::from(draw.fade_twin) * sb::FADE_TWIN)
            | (u32::from(draw.twin_cutout) * sb::TWIN_CUTOUT)
            | (u32::from(draw.zfill) * sb::ZFILL)
            | (u32::from(draw.normal_map) * sb::NORMAL_MAP)
            | (u32::from(draw.normal_map && m.relief) * sb::RELIEF);
        UVec4::new(
            bits,
            m.fog as u32,
            m.second_layer as u32,
            u32::from(m.coplanar_layer),
        )
    }

    /// A model material's uniforms from its record: [`Self::surface_of`] and the record's plain
    /// values. Animation rows start at 0 (identity) until a sampler registers the material.
    pub fn lanes_of(m: &MaterialData, draw: ModelDraw) -> ModelLanes {
        let [r, g, b] = m.color_tint;
        let [er, eg, eb] = m.emission;
        ModelLanes {
            surface: Self::surface_of(m, draw),
            distance_fade: Vec4::new(m.distance_fade[0], m.distance_fade[1], 0.0, 0.0),
            uv_offset: Vec4::new(m.uv_offset[0], m.uv_offset[1], 0.0, 0.0),
            color_tint: Vec4::new(r, g, b, 0.0),
            emission: Vec4::new(er, eg, eb, 0.0),
        }
    }
}

/// The record-derived uniforms of a [`WowModelExt`] ([`WowModelExt::lanes_of`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModelLanes {
    pub surface: UVec4,
    pub distance_fade: Vec4,
    pub uv_offset: Vec4,
    pub color_tint: Vec4,
    pub emission: Vec4,
}

// The calls Bevy's `AsBindGroup` derive writes are Bevy's own; only they may skip the rule.
#[allow(clippy::disallowed_methods)]
mod wow_model_ext {
    use super::*;

    crate::scene_material! { full:
    /// The model material's extension: the Bevy adapter's translation of a general `MaterialData`
    /// (render-records, step M3). Every uniform packs into binding 100, one buffer entry, to stay
    /// under Metal's 16-buffer vertex-stage cap (Bevy 0.18 ignores `visibility` on uniforms);
    /// `ModelParams` in `wow_model.wgsl` must match the field order.
    #[derive(Asset, AsBindGroup, Clone, TypePath)]
    #[bind_group_data(WowModelKey)]
    pub struct WowModelExt {
        /// `x` = the surface bits ([`crate::surface_bits`]), `y` = the fog colour
        /// ([`render_records::FogColor`] as a number), `z` = the second layer
        /// ([`render_records::SecondLayer`] as a number), `w` = the coplanar layer.
        #[uniform(100)]
        pub surface: UVec4,
        /// `xy` = the distance fade's plateau end and zero (yd); ground cover only.
        #[uniform(100)]
        pub distance_fade: Vec4,
        /// `xy` = the texture offset at t = 0, the seed the UV-scroll row is added to.
        #[uniform(100)]
        pub uv_offset: Vec4,
        /// `rgb` = the colour tint at t = 0, the seed the tint row is added to.
        #[uniform(100)]
        pub color_tint: Vec4,
        /// `rgb` = the night glow (gamma, /255).
        #[uniform(100)]
        pub emission: Vec4,
        /// Rows of the shared light buffer's `matanim` region, `0` = identity: `x` = UV scroll, `y` =
        /// tint, `z` = the texture-transform affine, `w` = the UI tile's cell clip.
        #[uniform(100)]
        pub anim_rows: UVec4,
        /// MONKEY (skybox): the second layer's `matanim` rows: `x` = translation, `y` = affine.
        #[uniform(100)]
        pub second_layer_rows: UVec4,
        /// GFX (normal maps): the tangent-space normal map (green-down PNG), sampled with the base
        /// colour sampler; `None` = the fallback image and no `NORMAL_MAP` bit, so the shader skips it.
        #[texture(96)]
        pub normal_texture: Option<Handle<Image>>,
        /// MONKEY (skybox): the second layer's texture; `None` (the fallback image) unless `surface.z > 0`.
        #[texture(94)]
        #[sampler(95)]
        pub stage1_texture: Option<Handle<Image>>,
        /// The general record this material translates, kept so the renderer feeder can describe
        /// the surface to the rendering interface (docs/architecture/l3-sun-shadows.md, L3.3).
        /// Not bound: no shader reads it.
        pub record: render_records::MaterialData,
    }
    }
}
pub use wow_model_ext::WowModelExt;

/// MONKEY (torch shadows Phase 3A): the two torch-receiver bindings every [`WowModelExt`] shares —
/// threaded into the material builders beside the shared light `Buffer`, and stored on
/// `WorldAssets` the same way. Both come from the client's startup resources
/// (`benilla_world::static_gx::{TorchDepthImage, SharedTorchBuffer}`); this crate only clones them
/// into materials, which is why it takes the raw handle + buffer and not those resources (the same
/// severing `WorldAssets::open` does for the light buffer, decision 1164).
#[derive(Clone)]
pub struct TorchBinds {
    /// The shared torch depth array image (→ `scene_shadow_atlas`).
    pub depth: Handle<Image>,
    /// The shared light-shadow table buffer (→ `scene_shadow_table`).
    pub table: Buffer,
    /// The sun's and moon's near map (→ `scene_near_map`).
    pub near_map: Handle<Image>,
    /// Where its slices are (→ `scene_near_slices`).
    pub near_slices: Buffer,
    /// The bounced light on what the camera sees (→ `scene_bounced_seen`).
    pub bounced_seen: Handle<Image>,
    /// How it changes as a face turns (→ `scene_bounced_lean`).
    pub bounced_lean: Handle<Image>,
    /// The light grid (→ `scene_bounced_grid`).
    pub bounced_grid: Buffer,
}

impl MaterialExtension for WowModelExt {
    /// Out of the depth prepass: `specialize` rebuilds the vertex layout around attributes Bevy's
    /// prepass shader does not declare.
    fn enable_prepass() -> bool {
        false
    }

    /// Bevy's mesh vertex plus the point-light term, per vertex like the reference's FFP.
    fn vertex_shader() -> ShaderRef {
        "embedded://benilla_assets/shaders/wow_model.wgsl".into()
    }

    fn fragment_shader() -> ShaderRef {
        "embedded://benilla_assets/shaders/wow_model.wgsl".into()
    }

    /// The reference writes depth for every M2 batch, transparent ones too, and tests `LEQUAL`,
    /// unless render flag 0x10 (no write) or 0x08 (no test) clears it (`0x70c190`).
    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        crate::scene_inputs::set_material_scene_group(descriptor);
        // `WOW_RIG_SKIN` skins from the shared buffer's palette. The base layout lacks our joint
        // attributes: rebuild it with Bevy's conditionals (mesh.rs, locations 0-5) plus 10/11.
        if <active_renderer::ActiveRenderer as ::renderer::Renderer>::mesh_vertex_buffer_layout_contains(&layout.0, crate::ATTRIBUTE_WOW_JOINT_INDEX) {
            descriptor.vertex.shader_defs.push("WOW_RIG_SKIN".into());
            // The FRAGMENT stage keys on the same def: a skinned unit takes the whole-unit
            // ground-point shadow sample (one fetch at its rig origin) instead of the
            // per-fragment fetch, which would read the unit's own caster copy as an occluder.
            if let Some(fragment) = descriptor.fragment.as_mut() {
                fragment.shader_defs.push("WOW_RIG_SKIN".into());
            }
            let mut attrs = Vec::with_capacity(7);
            for (attr, loc) in [
                (Mesh::ATTRIBUTE_POSITION, 0),
                (Mesh::ATTRIBUTE_NORMAL, 1),
                (Mesh::ATTRIBUTE_UV_0, 2),
                (Mesh::ATTRIBUTE_UV_1, 3),
                (Mesh::ATTRIBUTE_TANGENT, 4),
                (Mesh::ATTRIBUTE_COLOR, 5),
            ] {
                if <active_renderer::ActiveRenderer as ::renderer::Renderer>::mesh_vertex_buffer_layout_contains(&layout.0, attr) {
                    attrs.push(renderer_feeder::RendererFeeder::mesh_vertex_attribute_at_shader_location(&attr, loc));
                }
            }
            attrs.push(renderer_feeder::RendererFeeder::mesh_vertex_attribute_at_shader_location(&crate::ATTRIBUTE_WOW_JOINT_INDEX, 10));
            attrs.push(renderer_feeder::RendererFeeder::mesh_vertex_attribute_at_shader_location(&crate::ATTRIBUTE_WOW_JOINT_WEIGHT, 11));
            descriptor.vertex.buffers = vec![<active_renderer::ActiveRenderer as ::renderer::Renderer>::mesh_vertex_buffer_layout_get_layout(&layout.0, &attrs)?];
        }
        // A merged blob computes the doodad fade per vertex from its fade sphere; same rebuild,
        // and merged blobs never skin.
        if <active_renderer::ActiveRenderer as ::renderer::Renderer>::mesh_vertex_buffer_layout_contains(&layout.0, crate::ATTRIBUTE_WOW_FADE_SPHERE) {
            descriptor.vertex.shader_defs.push("WOW_MERGED_FADE".into());
            if let Some(fragment) = descriptor.fragment.as_mut() {
                fragment.shader_defs.push("WOW_MERGED_FADE".into());
            }
            let mut attrs = Vec::with_capacity(6);
            for (attr, loc) in [
                (Mesh::ATTRIBUTE_POSITION, 0),
                (Mesh::ATTRIBUTE_NORMAL, 1),
                (Mesh::ATTRIBUTE_UV_0, 2),
                (Mesh::ATTRIBUTE_UV_1, 3),
                (Mesh::ATTRIBUTE_TANGENT, 4),
                (Mesh::ATTRIBUTE_COLOR, 5),
            ] {
                if <active_renderer::ActiveRenderer as ::renderer::Renderer>::mesh_vertex_buffer_layout_contains(&layout.0, attr) {
                    attrs.push(renderer_feeder::RendererFeeder::mesh_vertex_attribute_at_shader_location(&attr, loc));
                }
            }
            attrs.push(renderer_feeder::RendererFeeder::mesh_vertex_attribute_at_shader_location(&crate::ATTRIBUTE_WOW_FADE_SPHERE, 12));
            descriptor.vertex.buffers = vec![<active_renderer::ActiveRenderer as ::renderer::Renderer>::mesh_vertex_buffer_layout_get_layout(&layout.0, &attrs)?];
        }
        if let Some(ds) = descriptor.depth_stencil.as_mut() {
            ds.depth_write_enabled = !key.bind_group_data.no_depth_write;
            if key.bind_group_data.no_depth_test {
                ds.depth_compare = CompareFunction::Always;
            }
        }
        // A sort bias is not a raster bias: the base `StandardMaterial::specialize` also packs it
        // into `depth_stencil.bias.constant`, where the far side's −4e4 would clip coplanar layers.
        if key.bind_group_data.far_side {
            if let Some(ds) = descriptor.depth_stencil.as_mut() {
                ds.bias.constant = 0;
            }
        }
        // MONKEY (skybox): the second texture stage compiles only where a batch has one.
        if key.bind_group_data.stage1 {
            descriptor.vertex.shader_defs.push("WOW_STAGE1".into());
            if let Some(fragment) = descriptor.fragment.as_mut() {
                fragment.shader_defs.push("WOW_STAGE1".into());
            }
        }
        // The skybox pins clip z to 0, reverse-Z far, in the vertex stage; its bias is sort-only.
        if key.bind_group_data.sky_depth {
            descriptor.vertex.shader_defs.push("WOW_SKY_DEPTH".into());
            if let Some(fragment) = descriptor.fragment.as_mut() {
                fragment.shader_defs.push("WOW_SKY_DEPTH".into());
            }
            if let Some(ds) = descriptor.depth_stencil.as_mut() {
                ds.bias.constant = 0;
            }
        }
        if key.bind_group_data.fade && !key.bind_group_data.sky_depth {
            // A fading model's near cards occlude its far ones; the sky never writes depth.
            if let Some(ds) = descriptor.depth_stencil.as_mut() {
                ds.depth_write_enabled = true;
            }
        }
        if key.bind_group_data.clutter {
            // Clutter blends in the alpha-mask pass, as the reference does, so the ~70 yd ramp
            // fades opacity; the shader keeps the 128/255 discard.
            if let Some(target) = descriptor
                .fragment
                .as_mut()
                .and_then(|f| f.targets.get_mut(0))
                .and_then(|t| t.as_mut())
            {
                target.blend = Some(BlendState::ALPHA_BLENDING);
            }
        }
        if key.bind_group_data.additive {
            // A pure (ONE, ONE) add: the shader has already weighted the light by alpha, so a
            // `SrcAlpha` factor or `AlphaMode::Add` would weight it twice.
            if let Some(target) = descriptor
                .fragment
                .as_mut()
                .and_then(|f| f.targets.get_mut(0))
                .and_then(|t| t.as_mut())
            {
                target.blend = Some(BlendState {
                    color: BlendComponent {
                        src_factor: BlendFactor::One,
                        dst_factor: BlendFactor::One,
                        operation: BlendOperation::Add,
                    },
                    alpha: BlendComponent {
                        src_factor: BlendFactor::Zero,
                        dst_factor: BlendFactor::One,
                        operation: BlendOperation::Add,
                    },
                });
            }
        }
        if key.bind_group_data.zfill {
            // The reference's `M2UseZFill` pre-pass (`0x707f7d`-`0x708072`): depth only, so a
            // translucent model shows one blended layer. The colour is computed and masked, not
            // skipped by an early return, which naga's MSL backend miscompiles.
            if let Some(frag) = descriptor.fragment.as_mut() {
                if let Some(target) = frag.targets.get_mut(0).and_then(|t| t.as_mut()) {
                    target.blend = None;
                    target.write_mask = <active_renderer::ActiveRenderer as ::renderer::Renderer>::color_writes_empty();
                }
            }
            if let Some(ds) = descriptor.depth_stencil.as_mut() {
                ds.depth_write_enabled = true;
            }
        }
        // The waterline clip (`benilla_world::straddle`) keys on the blend pass: no new pipelines.
        if <active_renderer::ActiveRenderer as ::renderer::Renderer>::mesh_pipeline_key_intersection(
            key.mesh_key,
            MeshPipelineKey::BLEND_RESERVED_BITS,
        ) == MeshPipelineKey::BLEND_ALPHA
        {
            if let Some(fragment) = descriptor.fragment.as_mut() {
                fragment.shader_defs.push("WOW_WATER_CLIP".into());
            }
        }
        let key = &key.bind_group_data;
        if key.modulate || key.modulate2x {
            // `0x70c190`: Mod (M2 mode 5, WMO 4) is `DST_COLOR/ZERO`, Mod2x (M2 6, WMO 5)
            // `DST_COLOR/SRC_COLOR`; `light_hook::filter_light` turns the reference's byte math into it.
            if let Some(target) = descriptor
                .fragment
                .as_mut()
                .and_then(|f| f.targets.get_mut(0))
                .and_then(|t| t.as_mut())
            {
                target.blend = Some(BlendState {
                    color: BlendComponent {
                        src_factor: BlendFactor::Dst,
                        dst_factor: if key.modulate2x {
                            BlendFactor::Src
                        } else {
                            BlendFactor::Zero
                        },
                        operation: BlendOperation::Add,
                    },
                    alpha: BlendComponent {
                        src_factor: BlendFactor::Zero,
                        dst_factor: BlendFactor::One,
                        operation: BlendOperation::Add,
                    },
                });
            }
        }
        Ok(())
    }
}

/// Distant low-detail terrain (WDL), the horizon hills beyond the streamed tiles: opaque white
/// geometry under the scene fog colour at the hull pass's own start 0 and end 1.0.
pub type WdlMaterial = ExtendedMaterial<StandardMaterial, WdlExt>;

crate::scene_material! { light:
/// WDL has no per-material input: its whole colour is the scene fog, off the shared global light.
#[derive(Asset, AsBindGroup, Clone, TypePath)]
pub struct WdlExt {
}
}

impl MaterialExtension for WdlExt {
    /// **Out of the depth prepass**, for the reason the model lane is out of it: a pass that cannot
    /// reproduce this material's discards writes depth for fragments the main pass throws away.
    ///
    /// The WDL hull is the coarse horizon, and its fragment stage cuts everything NEARER than
    /// `farclip − 33` so the fine terrain owns the near field. Bevy's stock prepass has no such cut,
    /// so an armed prepass wrote the whole hull's depth — including the near part that never draws.
    /// The coarse surface sits above the fine one wherever the ground is flat, which is exactly the
    /// river valleys and lake beds, so the detailed terrain there failed `GreaterEqual` against a
    /// horizon that was not drawn either, and the sky came through the hole. That is the
    /// "terrain vanishes wherever a river or lake runs over it" this whole prepass has been off for.
    ///
    /// Opting out costs the water nothing: it measures its column against the real terrain, and the
    /// coarse hull only exists past the far-clip wall where there is no water to measure.
    fn enable_prepass() -> bool {
        false
    }

    fn vertex_shader() -> ShaderRef {
        "embedded://benilla_assets/shaders/wdl.wgsl".into()
    }
    fn fragment_shader() -> ShaderRef {
        "embedded://benilla_assets/shaders/wdl.wgsl".into()
    }

    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        crate::scene_inputs::set_material_scene_group(descriptor);
        Ok(())
    }
}

/// Liquid surfaces (`liquid.wgsl`): water (ADT MCLQ, WMO exterior and interior pools) and magma and
/// slime.
pub type LiquidMaterial = ExtendedMaterial<StandardMaterial, LiquidExt>;

/// The liquid pipeline key: what a material's own lanes say its pipeline must compile, read from the
/// lanes the shader branches on, so the key and the branch never disagree. Magma and slime are
/// [`Self::FULLBRIGHT`]; every other key is water.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub struct LiquidKey(u16);

impl LiquidKey {
    /// `kind.x > 0.5`: magma and slime, whose sheet is the body.
    pub const FULLBRIGHT: u16 = 1 << 1;
    /// `WATER_VIEW`, the debug views: `path.w` bit 0.
    pub const VIEW: u16 = 1 << 2;
    /// The quality tier's two bits (`path.w` bits 1-2): 0 Low, 1 Medium, 2 High, each pushing
    /// its own `WATER_TIER_*` def ([`Self::TIER_DEFS`]).
    pub const TIER_SHIFT: u16 = 3;
    /// The highlight excess stored for the glow (`path.w` bit 5): a pipeline of its own, for which
    /// [`Self::frag_defs`] pushes `WATER_GLOW_STORE` while the preview's `glow` runs.
    pub const GLOW: u16 = 1 << 7;
    /// Per-channel transmittance through dual-source blending (`path.w` bit 6): a pipeline of its
    /// own, for which [`Self::frag_defs`] pushes no def.
    pub const DUAL_SOURCE: u16 = 1 << 8;
    /// The authored sheet as painted detail (`path.w` bit 7): a pipeline of its own, for which
    /// [`Self::frag_defs`] pushes no def.
    pub const PAINTED: u16 = 1 << 9;
    /// `path.w` holds the key's cap bits shifted down by this.
    pub const CAPS_SHIFT: u16 = 2;
    /// The def each tier compiles under, by [`Self::tier`].
    pub const TIER_DEFS: [&'static str; 3] =
        ["WATER_TIER_LOW", "WATER_TIER_MEDIUM", "WATER_TIER_HIGH"];
    /// The key bits `path.w` may set: bits 2..=9 but the spare bits 5 and 6 (`path.w` bits 3 and 4;
    /// bit 3 was the screen-space march's, deleted by the owner's ruling: no screen-space
    /// reflection at all).
    pub const CAPS_MASK: u16 = 0x39C;

    /// The key of a material with these `kind` and `path` lanes. Magma and slime return
    /// [`Self::FULLBRIGHT`] before any other lane is read.
    pub fn from_lanes(kind: Vec4, path: Vec4) -> Self {
        if kind.x > 0.5 {
            return Self(Self::FULLBRIGHT);
        }
        let caps = (path.w.max(0.0) as u32 as u16) << Self::CAPS_SHIFT;
        Self(caps & Self::CAPS_MASK)
    }

    /// Water, not magma or slime: the only pipelines a water def reaches.
    pub fn composite(self) -> bool {
        !self.has(Self::FULLBRIGHT)
    }

    /// Whether the key carries `bit`.
    pub fn has(self, bit: u16) -> bool {
        self.0 & bit != 0
    }

    /// The quality tier, 0 Low, 1 Medium, 2 High; tier bits reading 3 (a stale or hand-edited
    /// `path.w`) are High, so the tier is always a valid index.
    pub fn tier(self) -> u8 {
        (((self.0 >> Self::TIER_SHIFT) & 3) as u8).min(2)
    }

    /// The `path.w` lane a water material carries for this key, so [`Self::from_lanes`] reads it
    /// back. Magma and slime take their key from `kind.x` alone.
    pub fn path_w(self) -> f32 {
        f32::from((self.0 & Self::CAPS_MASK) >> Self::CAPS_SHIFT)
    }

    /// The keys a player reaches without a debug switch: magma and slime, and water at each tier, carrying [`Self::GLOW`] from Medium up when `glow`,
    /// [`Self::DUAL_SOURCE`] when `dual` and [`Self::PAINTED`] when `painted`. The pipeline warm
    /// pass compiles these; [`Self::VIEW`] is a debug variant, compiled on first use.
    pub fn shipped(glow: bool, dual: bool, painted: bool) -> impl Iterator<Item = LiquidKey> {
        let water = (0..3u16).map(move |tier| {
            let mut k = tier << Self::TIER_SHIFT;
            if glow && tier >= 1 {
                k |= Self::GLOW;
            }
            if dual {
                k |= Self::DUAL_SOURCE;
            }
            if painted {
                k |= Self::PAINTED;
            }
            LiquidKey(k)
        });
        std::iter::once(LiquidKey(Self::FULLBRIGHT)).chain(water)
    }

    /// The fragment-stage defs [`LiquidExt::specialize`] pushes for this key: on water, the water
    /// region, the complete depth and the tier, the bed's refraction from Medium up,
    /// and each variant the key carries.
    pub fn frag_defs(self) -> Vec<&'static str> {
        let mut defs = Vec::new();
        if !self.composite() {
            return defs;
        }
        defs.extend([
            "WATER_STYLISED",
            "WATER_SCENE_DEPTH",
            Self::TIER_DEFS[usize::from(self.tier())],
        ]);
        if self.tier() >= 1 {
            defs.push("WATER_REFRACT");
        }
        if self.has(Self::VIEW) {
            defs.push("WATER_VIEW");
        }
        // The water preview (`crate::preview`), on every water pipeline while any of
        // its features runs; the features branch on the reflection block's mask row.
        if crate::preview::any() {
            defs.push("WATER_PREVIEW");
            // Its glow store, on the glow variant alone.
            if self.has(Self::GLOW) && crate::preview::on(crate::preview::GLOW) {
                defs.push("WATER_GLOW_STORE");
            }
        }
        defs
    }

    /// Whether the pipeline blends premultiplied (`One, OneMinusSrcAlpha`): water's linear
    /// composite hands the blender `C − β·snapshot` with `1 − β` in alpha, so `dst' = src + β·dst`.
    pub fn premultiplied(self) -> bool {
        self.composite()
    }
}

impl From<&LiquidExt> for LiquidKey {
    fn from(e: &LiquidExt) -> Self {
        Self::from_lanes(e.kind, e.path)
    }
}

/// The bindings one shader stage of a pipeline sees, by the kinds `wgpu::Limits` caps per stage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StageCount {
    pub sampled_textures: u32,
    pub samplers: u32,
    pub storage_buffers: u32,
    pub storage_textures: u32,
    pub uniform_buffers: u32,
    /// Of the storage buffers and textures, those the stage may write.
    pub writable_storage: u32,
}

impl StageCount {
    /// Count the entries visible to `stage`, over every bind group of a pipeline; a binding array
    /// counts each of its elements.
    pub fn of<'a>(
        stage: ShaderStages,
        entries: impl IntoIterator<Item = &'a BindGroupLayoutEntry>,
    ) -> Self {
        let mut c = Self::default();
        for e in entries {
            if !<active_renderer::ActiveRenderer as ::renderer::Renderer>::shader_stages_contains(
                &e.visibility,
                stage,
            ) {
                continue;
            }
            let n = e.count.map_or(1, |n| n.get());
            match e.ty {
                BindingType::Texture { .. } => c.sampled_textures += n,
                BindingType::Sampler(_) => c.samplers += n,
                BindingType::StorageTexture { access, .. } => {
                    c.storage_textures += n;
                    if access != StorageTextureAccess::ReadOnly {
                        c.writable_storage += n;
                    }
                }
                BindingType::Buffer {
                    ty: BufferBindingType::Storage { read_only },
                    ..
                } => {
                    c.storage_buffers += n;
                    if !read_only {
                        c.writable_storage += n;
                    }
                }
                BindingType::Buffer {
                    ty: BufferBindingType::Uniform,
                    ..
                } => c.uniform_buffers += n,
                _ => {}
            }
        }
        c
    }

    /// One line per limit this count exceeds on a device with `limits` and `downlevel`; empty
    /// when the stage fits. A fragment stage that writes storage also needs
    /// `FRAGMENT_WRITABLE_STORAGE`.
    pub fn overruns(
        &self,
        stage: ShaderStages,
        limits: &WgpuLimits,
        downlevel: DownlevelFlags,
    ) -> Vec<String> {
        let rows = [
            (
                "max_sampled_textures_per_shader_stage",
                self.sampled_textures,
                limits.max_sampled_textures_per_shader_stage,
            ),
            (
                "max_samplers_per_shader_stage",
                self.samplers,
                limits.max_samplers_per_shader_stage,
            ),
            (
                "max_storage_buffers_per_shader_stage",
                self.storage_buffers,
                limits.max_storage_buffers_per_shader_stage,
            ),
            (
                "max_storage_textures_per_shader_stage",
                self.storage_textures,
                limits.max_storage_textures_per_shader_stage,
            ),
            (
                "max_uniform_buffers_per_shader_stage",
                self.uniform_buffers,
                limits.max_uniform_buffers_per_shader_stage,
            ),
        ];
        let mut out: Vec<String> = rows
            .into_iter()
            .filter(|&(_, count, limit)| count > limit)
            .map(|(name, count, limit)| format!("{count} against {name} {limit}"))
            .collect();
        if <active_renderer::ActiveRenderer as ::renderer::Renderer>::shader_stages_contains(
            &stage,
            ShaderStages::FRAGMENT,
        ) && self.writable_storage > 0
            && !<active_renderer::ActiveRenderer as ::renderer::Renderer>::downlevel_flags_contains(
                &downlevel,
                DownlevelFlags::FRAGMENT_WRITABLE_STORAGE,
            )
        {
            out.push(format!(
                "{} writable storage bindings without FRAGMENT_WRITABLE_STORAGE",
                self.writable_storage
            ));
        }
        out
    }
}

// The calls Bevy's `AsBindGroup` derive writes are Bevy's own; only they may skip the rule.
#[allow(clippy::disallowed_methods)]
mod liquid_ext {
    use super::*;

    crate::scene_material! { sun:
    /// Liquid inputs: the animated frames and the per-material lanes; all light comes off the shared
    /// global light. The `Vec4` uniforms pack into binding 102, in the WGSL struct's field order.
    #[derive(Asset, AsBindGroup, Clone, TypePath)]
    #[bind_group_data(LiquidKey)]
    pub struct LiquidExt {
        /// The kind's animated frames (`lake_a`/`fast_a`/`ocean_h`), stacked as `2d_array` layers
        /// (`Rgba8Unorm`, repeat-sampled). RGB near-black; alpha = the ripple/wave → transparency.
        #[texture(100, dimension = "2d_array", visibility(fragment))]
        #[sampler(101, visibility(fragment))]
        pub frames: Handle<Image>,
        /// The stylised look's generated ripple map (`benilla_world::liquid::ripple`): R/G a tiling
        /// slope field, B its height. The vertex stage reads its height for the surface height.
        #[texture(103, visibility(vertex, fragment))]
        #[sampler(104, visibility(vertex, fragment))]
        pub ripples: Handle<Image>,
        /// The first planar mirror's capture (`benilla_world::liquid::reflect`), alpha as coverage.
        #[texture(105, visibility(fragment))]
        #[sampler(106, visibility(fragment))]
        pub reflection: Handle<Image>,
        /// The second planar mirror's capture, for a second water height in view; read through the
        /// first one's sampler.
        #[texture(110, visibility(fragment))]
        pub reflection2: Handle<Image>,
        /// The stylised look's live wave field (`benilla_world::liquid::ripple_sim`): R/G slope, B its
        /// height, A foam; the vertex stage reads the height for the surface height.
        #[texture(108, visibility(vertex, fragment))]
        #[sampler(109, visibility(vertex, fragment))]
        pub wake: Handle<Image>,
        /// The opaque scene before transparents, in 10 bits (`benilla_water::scene_color`): the colour
        /// behind the water, the refracted bed, the floor march's occluder and the reflection's hit.
        #[texture(111, visibility(fragment))]
        #[sampler(112, visibility(fragment))]
        pub scene_color: Handle<Image>,
        /// The cubemap reflection probes (`benilla_world::liquid::probe`), one cube per array slice.
        #[texture(113, dimension = "cube_array", visibility(fragment))]
        #[sampler(114, visibility(fragment))]
        pub probe: Handle<Image>,
        /// The march's nearest-depth pyramid (`benilla_world::liquid::hiz`), read by `textureLoad`.
        #[texture(115, sample_type = "float", filterable = false, visibility(fragment))]
        pub hiz: Handle<Image>,
        /// The farthest-depth twin of [`Self::hiz`], which lets the march pass behind a tile.
        #[texture(117, sample_type = "float", filterable = false, visibility(fragment))]
        pub hiz_far: Handle<Image>,
        /// The opaque world's linear depth behind each pixel (`benilla_water`'s `hiz`), view Z in yards,
        /// 0 where nothing was drawn: what the stylised lane measures its water column against. Written
        /// inside the water's screen rectangle alone; a texel outside it holds what an earlier frame
        /// wrote there, or 0 where none has since the image was made (at boot or a resize). Read by
        /// `textureLoad`, and only under `WATER_SCENE_DEPTH`.
        #[texture(116, sample_type = "float", filterable = false, visibility(fragment))]
        pub scene_depth: Handle<Image>,
        /// The sky floor's occlusion over the mirror planes (`benilla_water`'s `water_compute`), a
        /// quarter of the view's resolution: the open sky, the body's sky and sun visibility, and
        /// whether the march reached a verdict. Read bilinearly through [`Self::scene_color`]'s sampler.
        #[texture(120, visibility(fragment))]
        pub water_occl: Handle<Image>,
        /// The sky floor (`benilla_water`'s `sky_lut`): the dome and its clouds, linear and unlit, a
        /// 64² cube whose mips are blurred for rougher water. Read through [`Self::scene_color`]'s
        /// sampler.
        #[texture(119, dimension = "cube", visibility(fragment))]
        pub sky_lut: Handle<Image>,
        /// The occluder's radiance times the shut share of the sky, linear, and `rho_c` in alpha; the
        /// size of [`Self::water_occl`].
        #[texture(121, visibility(fragment))]
        pub floor_occ: Handle<Image>,
        /// The first planar mirror's roughness chain (`benilla_water`'s mirror chain): the capture at
        /// half its size through five levels, premultiplied by coverage, for the preview's rough
        /// reflections. Read through [`Self::reflection`]'s sampler; a 1x1 placeholder reads as none.
        #[texture(123, visibility(fragment))]
        pub reflection_chain: Handle<Image>,
        /// The second planar mirror's chain, as [`Self::reflection_chain`].
        #[texture(124, visibility(fragment))]
        pub reflection_chain2: Handle<Image>,
        /// The reflection's per-frame parameters (`benilla_world::liquid::reflect`), a buffer so the
        /// per-frame write does not rebuild every liquid material's bind group. The vertex stage reads
        /// the preview's rows for the surface height.
        #[storage(107, read_only, buffer, visibility(vertex, fragment))]
        pub reflect_buf: Buffer,
        /// The preview glow's accumulator (`WATER_GLOW_STORE`): the water's highlight excess per
        /// quarter-resolution texel, 16.16 fixed point, which FFXGlow's water downsample reads.
        #[storage(118, buffer, visibility(fragment))]
        pub glow_acc: Buffer,
        /// Which lanes of the shared light this surface reads:
        /// - `x` = fullbright (magma, slime): the sheet is the opaque body.
        /// - `y` = ocean: rows 15/16 (`Light.dbc` IntBand 14/15), else rows 13/14 (IntBand 16/17).
        /// - `z` = a WMO interior group's liquid, fogged with the interior block (rows 18/19): the
        ///   reference gates its fog (`0x6b6323`-`0x6b6342`) on the same `[0xca7f00]` as the group's
        ///   geometry (`0x6b51d9`/`0x6b51ea`).
        /// - `w` = the sun-sheen shininess (`lighting::WATER_SHININESS`).
        #[uniform(102)]
        pub kind: Vec4,
        /// `x` = the renderer (`liquid::surface::LiquidPath`): `0` ADT MCLQ, `1` WMO exterior, `2` WMO
        /// interior.
        /// `y` reserved (0). `z` = magma rather than slime. `w` = the water pipeline's variant bits
        /// (`benilla_world::liquid::WaterPipelineCaps::bits`, [`LiquidKey`]).
        #[uniform(102)]
        pub path: Vec4,
        /// `x` = the frame sheet's mean alpha, `y` = frame count, `z` = scroll flag, `w` = clock enable.
        #[uniform(102)]
        pub anim: Vec4,
        /// `rgb` multiplies the magma/slime body before fog; `w` is the palette's green ratio floor
        /// (0 = none), and a NEGATIVE `w` says the frame array is one still sheet of the surface's
        /// own, flowed in the shader (Ironforge's pools, in the forge pour's texture). White on
        /// everything 1.12 draws its own way — see `benilla_world::liquid::surface::MagmaTone`, the
        /// one deliberate departure from the shipped palette.
        #[uniform(102)]
        pub tint: Vec4,
    }
    }
}
pub use liquid_ext::LiquidExt;

/// A liquid vertex's **offset to the nearest point on the waterline**, in world XZ yards
/// (`benilla_world::liquid::surface`).
///
/// It replaces carrying the shore DISTANCE and interpolating that, and the difference is the whole
/// point. Distance to a curve is not a linear function — it has a V-shaped crease along the curve
/// itself — so interpolating it across a triangle cuts that crease's corner, and where the crease
/// falls inside a triangle the reconstructed zero lands in the wrong place by up to half a vertex
/// spacing. With a foam band a fifth of a yard wide drawn from vertices half a yard apart, that is
/// most of a band, and it is why the line jogged, thinned and doubled as the camera moved along it.
///
/// The offset has no crease: `nearest − position` is smooth wherever the nearest point is, and both
/// terms interpolate linearly, so the interpolated offset is exactly the offset of the interpolated
/// point. Taking its LENGTH in the fragment shader puts the non-linearity where it belongs, after
/// interpolation, and the band comes out the same width everywhere at any mesh density.
///
/// Own attribute id and shader location 10, for the same reason the rig's attributes have theirs —
/// Bevy's builtin set ends at 7 and a mesh must not accidentally look like one of its lanes.
pub const ATTRIBUTE_WOW_SHORE_OFFSET: bevy::mesh::MeshVertexAttribute =
    renderer_feeder::RendererFeeder::mesh_vertex_attribute_new(
        "Wow_ShoreOffset",
        988_540_921,
        bevy::render::render_resource::VertexFormat::Float32x2,
    );

/// The water surface's **smooth normal**, mesh-local: each lattice corner's normal from its
/// neighbours' heights, blended bilinearly to the vertex — so the reflection direction bends
/// smoothly across a sloping stream instead of stepping at every triangle edge.
///
/// Own attribute id and shader location 11, beside [`ATTRIBUTE_WOW_SHORE_OFFSET`].
pub const ATTRIBUTE_WOW_SURFACE_NORMAL: bevy::mesh::MeshVertexAttribute =
    renderer_feeder::RendererFeeder::mesh_vertex_attribute_new(
        "Wow_SurfaceNormal",
        988_540_922,
        bevy::render::render_resource::VertexFormat::Float32x3,
    );

/// Per vertex, the water's two reflection tiers (`formats::PlanarMap`): `x` how far the
/// planar mirrors serve it, 0 on probe water ramping to 1 over a few cells; `y`, `z` the two probe
/// spots it reads, lower id first (65535: none); `w` the second spot's share at the vertex
/// (`WaterClasses::mix_at`), so it runs on smoothly across the cells reading one pair. The spot ids
/// are constant across a cell, so interpolation leaves them whole. Read by the stylised lane only;
/// `(1, 65535, 65535, 0)` on a mesh without it.
///
/// Own attribute id and shader location 12, beside [`ATTRIBUTE_WOW_SURFACE_NORMAL`].
pub const ATTRIBUTE_WOW_PLANAR: bevy::mesh::MeshVertexAttribute =
    renderer_feeder::RendererFeeder::mesh_vertex_attribute_new(
        "Wow_Planar",
        988_540_923,
        bevy::render::render_resource::VertexFormat::Float32x4,
    );

/// Per vertex, the water's **current**, mesh-local XZ yards a second: downstream, zero on still
/// water (`formats::WaterClasses::flow`). The stylised lane carries its ripple along it; zero
/// on a mesh without it.
///
/// Own attribute id and shader location 13, beside [`ATTRIBUTE_WOW_PLANAR`].
pub const ATTRIBUTE_WOW_FLOW: bevy::mesh::MeshVertexAttribute =
    renderer_feeder::RendererFeeder::mesh_vertex_attribute_new(
        "Wow_Flow",
        988_540_924,
        bevy::render::render_resource::VertexFormat::Float32x2,
    );

impl MaterialExtension for LiquidExt {
    fn vertex_shader() -> ShaderRef {
        ShaderRef::Path(crate::dev_shaders::shader_path(
            "embedded://benilla_assets/shaders/liquid.wgsl",
        ))
    }
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Path(crate::dev_shaders::shader_path(
            "embedded://benilla_assets/shaders/liquid.wgsl",
        ))
    }

    /// Admits [`ATTRIBUTE_WOW_SHORE_OFFSET`], [`ATTRIBUTE_WOW_SURFACE_NORMAL`],
    /// [`ATTRIBUTE_WOW_PLANAR`] and [`ATTRIBUTE_WOW_FLOW`] into the vertex layout, each behind its
    /// shader def, since Bevy builds the layout from its own attributes only.
    ///
    /// `sky_order::WATER_BIAS` (−2e4) is a sort rung, kept out of the rasterizer: as a depth-bias
    /// constant it would move the waterline, by an amount that doubles at every float exponent
    /// boundary, so neighbouring triangles' shorelines would disagree.
    ///
    /// The [`LiquidKey`] defs go to the fragment stage before the attribute check returns, so a
    /// mesh without our attributes takes them all the same, and so does stylised water's
    /// premultiplied blend ([`LiquidKey::premultiplied`]); sort, phase and depth state stay
    /// `AlphaMode::Blend`'s.
    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        crate::scene_inputs::set_material_scene_group(descriptor);
        // Clear the depth bias that StandardMaterial would have added
        if let Some(ds) = descriptor.depth_stencil.as_mut() {
            ds.bias.constant = 0;
        }
        // The vertex stage takes the lane's defs too: the Improved Water's surface height
        // (`pv_surface_height`) displaces the vertex under `WATER_PREVIEW`.
        descriptor
            .vertex
            .shader_defs
            .extend(key.bind_group_data.frag_defs().into_iter().map(Into::into));
        if let Some(f) = descriptor.fragment.as_mut() {
            f.shader_defs
                .extend(key.bind_group_data.frag_defs().into_iter().map(Into::into));
            if key.bind_group_data.premultiplied() {
                for target in f.targets.iter_mut().flatten() {
                    target.blend = Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING);
                }
            }
        }

        // Our own attributes, where the mesh carries them, each behind its shader def.
        let ours = [
            (ATTRIBUTE_WOW_SHORE_OFFSET, 10, "LIQUID_SHORE_OFFSET"),
            (ATTRIBUTE_WOW_SURFACE_NORMAL, 11, "LIQUID_SURFACE_NORMAL"),
            (ATTRIBUTE_WOW_PLANAR, 12, "LIQUID_PLANAR"),
            (ATTRIBUTE_WOW_FLOW, 13, "LIQUID_FLOW"),
        ];
        if !ours.iter().any(|(a, _, _)| <active_renderer::ActiveRenderer as ::renderer::Renderer>::mesh_vertex_buffer_layout_contains(&layout.0, *a)) {
            return Ok(());
        }
        let mut attrs = Vec::with_capacity(8);
        for (attr, loc) in [
            (Mesh::ATTRIBUTE_POSITION, 0),
            (Mesh::ATTRIBUTE_NORMAL, 1),
            (Mesh::ATTRIBUTE_UV_0, 2),
            (Mesh::ATTRIBUTE_UV_1, 3),
            (Mesh::ATTRIBUTE_TANGENT, 4),
            (Mesh::ATTRIBUTE_COLOR, 5),
        ] {
            if <active_renderer::ActiveRenderer as ::renderer::Renderer>::mesh_vertex_buffer_layout_contains(&layout.0, attr) {
                attrs.push(renderer_feeder::RendererFeeder::mesh_vertex_attribute_at_shader_location(&attr, loc));
            }
        }
        for (attr, loc, def) in ours {
            if !<active_renderer::ActiveRenderer as ::renderer::Renderer>::mesh_vertex_buffer_layout_contains(&layout.0, attr) {
                continue;
            }
            attrs.push(
                renderer_feeder::RendererFeeder::mesh_vertex_attribute_at_shader_location(
                    &attr, loc,
                ),
            );
            descriptor.vertex.shader_defs.push(def.into());
            if let Some(f) = descriptor.fragment.as_mut() {
                f.shader_defs.push(def.into());
            }
        }
        descriptor.vertex.buffers = vec![<active_renderer::ActiveRenderer as ::renderer::Renderer>::mesh_vertex_buffer_layout_get_layout(&layout.0, &attrs)?];
        Ok(())
    }
}

// The calls Bevy's `AsBindGroup` derive writes are Bevy's own; only they may skip the rule.
#[allow(clippy::disallowed_methods)]
mod terrain_extension {
    use super::*;

    crate::scene_material! { full:
    /// Per-tile terrain splat, one material per ADT tile: each merged-mesh vertex carries its chunk's
    /// four layer indices (`COLOR`) and alpha layer (`UV1.x`), so a tile is one draw.
    ///
    /// One repeating sampler (105) serves every array, to stay under Metal's 16 fragment samplers;
    /// `terrain.wgsl` insets the alpha UVs by half a texel so they do not wrap at a chunk edge.
    #[derive(Asset, AsBindGroup, Clone, TypePath)]
    pub struct TerrainExtension {
        #[texture(100, dimension = "2d_array", visibility(fragment))]
        #[sampler(105, visibility(fragment))]
        pub layer_array: Handle<Image>,
        #[texture(104, dimension = "2d_array", visibility(fragment))]
        pub alpha_array: Handle<Image>,
        /// GFX (normal maps): the layers' normal maps, index for index with `layer_array`, sampled with
        /// the layers' own sampler (binding 105; no new sampler).
        #[texture(111, dimension = "2d_array", visibility(fragment))]
        pub normal_array: Handle<Image>,

        // Binding 106's uniforms, in the field order of the WGSL `TerrainParams`.
        /// `x` = texture tiling factor (repeats per chunk); other lanes unused.
        #[uniform(106)]
        pub params: Vec4,
    }
    }
}
pub use terrain_extension::TerrainExtension;

impl MaterialExtension for TerrainExtension {
    // The sun specular is per vertex (the reference's light flush `0x59c820`).
    fn vertex_shader() -> ShaderRef {
        "embedded://benilla_assets/shaders/terrain.wgsl".into()
    }
    fn fragment_shader() -> ShaderRef {
        "embedded://benilla_assets/shaders/terrain.wgsl".into()
    }

    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        crate::scene_inputs::set_material_scene_group(descriptor);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    /// M2: the scene inputs are declared ONCE (`scene_layout.wgsl`) and every receiver asks
    /// `benilla::scene` / `benilla::model_regions`. A receiver that declares its own light struct,
    /// shadow table or scene binding again is a second copy of the layout that can drift, and a
    /// drift is not a build error: it is a bind-group failure (a blank ground) or a silently wrong
    /// row at runtime.
    #[test]
    fn every_receiver_reads_the_one_scene_layout() {
        use crate::scene_inputs::*;
        let layout = include_str!("shaders/scene_layout.wgsl");
        for (binding, decl) in [
            (SCENE_LIGHT_BINDING, "var<storage, read> blob: LightBlob;"),
            (
                SCENE_SHADOW_ATLAS_BINDING,
                "var shadow_atlas: texture_depth_2d_array;",
            ),
            (
                SCENE_SHADOW_SAMPLER_BINDING,
                "var shadow_sampler: sampler_comparison;",
            ),
            (
                SCENE_SHADOW_TABLE_BINDING,
                "var<storage, read> shadow_table: TorchTable;",
            ),
            (
                SCENE_BOUNCED_SEEN_BINDING,
                "var bounced_seen: texture_2d<f32>;",
            ),
            (
                SCENE_BOUNCED_LEAN_BINDING,
                "var bounced_lean: texture_2d<f32>;",
            ),
            (
                SCENE_BOUNCED_GRID_BINDING,
                "var<storage, read> bounced_grid: LightGrid;",
            ),
            (
                SCENE_NEAR_MAP_BINDING,
                "var near_map: texture_depth_2d_array;",
            ),
            (
                SCENE_NEAR_SLICES_BINDING,
                "var<storage, read> near_slices: NearSlices;",
            ),
        ] {
            let line = format!("@group(#{{{SCENE_GROUP_DEF}}}) @binding({binding}) {decl}");
            assert!(layout.contains(&line), "scene_layout.wgsl lost `{line}`");
        }
        for (name, src) in [
            ("terrain", include_str!("shaders/terrain.wgsl")),
            ("wow_model", include_str!("shaders/wow_model.wgsl")),
            ("wdl", include_str!("shaders/wdl.wgsl")),
            ("liquid", include_str!("shaders/liquid.wgsl")),
            (
                "static_gx",
                include_str!("../../benilla-world/src/shaders/static_gx.wgsl"),
            ),
            (
                "wow_effect",
                include_str!("../../benilla-world/src/shaders/wow_effect.wgsl"),
            ),
        ] {
            for copy in [
                "struct WowLight",
                "struct TorchTable",
                "struct TorchLight",
                "wow_light",
                "near_slices",
                "@binding(85)",
                "@binding(86)",
                "@binding(87)",
                "@binding(88)",
                "@binding(89)",
                "@binding(90)",
                "@binding(91)",
                "@binding(92)",
                "@binding(93)",
            ] {
                assert!(
                    !src.contains(copy),
                    "{name}.wgsl declares `{copy}` itself: ask benilla::scene instead"
                );
            }
            assert!(
                src.contains("#import benilla::scene"),
                "{name}.wgsl no longer imports benilla::scene"
            );
        }
    }

    /// The sky depth law, for the one sky element that draws on the MODEL lane: the WMO skybox
    /// ([`WowModelKey::sky_depth`]). Every other sky shader is checked the same way, together, in
    /// `benilla_world::sky_order::the_sky_depth_is_pinned_at_the_vertex_and_nowhere_else` — this
    /// half lives here because the shader does. Without it a skybox silently goes back to being
    /// occluded by its own 94-yard shell radius instead of by world geometry (the regression
    /// decision 0588 fixed) — or, the other way, a `frag_depth` write comes back and every
    /// doodad, creature and wall in the frame loses its early-Z with it (decision 2016).
    #[test]
    fn the_sky_lane_pins_the_far_depth_at_the_vertex() {
        let src = include_str!("shaders/wow_model.wgsl");
        // The pin, matched behind its ifdef: ungated, every model draw sits at the far plane.
        let pin = src
            .find("#ifdef WOW_SKY_DEPTH")
            .expect("the sky-depth branch is gone");
        let branch = &src[pin..src[pin..].find("#endif").map_or(src.len(), |e| pin + e)];
        assert!(
            branch.contains("out.position.z = 0.0;"),
            "the model lane's sky branch no longer pins the far depth at the vertex — a WMO \
             skybox's shell radius is deciding occlusion again (benilla_world::sky_order, \"The \
             depth law\")"
        );
        assert!(
            !src.contains("@builtin(frag_depth)"),
            "the model lane writes a fragment depth again — the sky pin is the vertex stage's, \
             and a fragment write costs every draw on this lane its early-Z"
        );
    }

    /// The WGSL carries the reference's swatch row arithmetic, and a Rust mirror of it reproduces
    /// the row fill `0x68a830` on `Light.dbc` id 4, map 0, t = 1440, ocean `LightIntBand` 14 to 15.
    #[test]
    fn liquid_swatch_reproduces_the_reference_row_ramp() {
        let src = include_str!("shaders/liquid.wgsl");
        // The row accumulator `c0 + floor(i*(c1 - c0)/64)`, not a lerp to the deep endpoint.
        assert!(
            src.contains("let row = c0 + floor(i * (c1 - c0) / 64.0);"),
            "the swatch stopped building its rows the way `0x68a830` does: a plain lerp to the \
             deep endpoint runs a 64th of a ramp that does not exist"
        );
        // The ocean-only tail: floor(0.9*byte) on the last row, alpha forced opaque.
        assert!(
            src.contains("if ocean && i >= 63.0 {")
                && src.contains("vec4<f32>(floor(row.rgb * 0.9), 255.0)"),
            "the ocean's last-row darkening is gone — ~80% of the world's ocean vertices sample \
             that row, so this is the open sea's colour"
        );
        // Linear sampling across the two rows V falls between, at texel `V*64 - 0.5`.
        assert!(
            src.contains("let t = clamp(v * 64.0 - 0.5, 0.0, 63.0);"),
            "the swatch stopped sampling as an 8x64 LINEAR/CLAMP texture — the ocean darkening \
             would step instead of ramping across the final 1/64 of V"
        );

        /// `row(i)` for one channel, `swatch_row`'s byte arithmetic.
        fn row(c0: i32, c1: i32, i: i32) -> i32 {
            c0 + (i * (c1 - c0)).div_euclid(64)
        }
        /// The ocean tail's colour half.
        fn tail(b: i32) -> i32 {
            (f64::from(b) * 0.9).floor() as i32
        }

        // Ocean shallow (sub-14) 0x00457b63 and deep (sub-15) 0x000b2228, as R/G/B.
        let (shallow, deep) = ([69, 123, 99], [11, 34, 40]);
        let at = |i| [0, 1, 2].map(|k| row(shallow[k], deep[k], i));

        // Row 63 is one short of the endpoint on G: the ramp never arrives.
        assert_eq!(at(63), [11, 35, 40], "row 63 before the ocean tail");
        assert_ne!(
            at(63)[1],
            deep[1],
            "the ramp must NOT reach the deep endpoint"
        );
        assert_eq!(
            at(62),
            [12, 36, 41],
            "row 62, the other half of the last blend"
        );
        assert_eq!(
            at(63).map(tail),
            [9, 31, 36],
            "row 63 after the ocean tail (HSV V *= 0.9, which is floor(0.9*byte) per channel)"
        );
        // The tail and the shortfall are deep-end only.
        assert_eq!(at(0), shallow, "row 0 is the shallow endpoint verbatim");
    }

    /// The liquid key reads the lanes the shader branches on: magma and slime are fullbright
    /// whatever their other lanes say, and water carries its `path.w` bits.
    #[test]
    fn the_liquid_key_follows_the_lanes() {
        use super::LiquidKey;
        use bevy::math::Vec4;
        let key = |fullbright: f32, caps: f32| {
            LiquidKey::from_lanes(
                Vec4::new(fullbright, 0.0, 0.0, 6.0),
                Vec4::new(0.0, 0.0, 0.0, caps),
            )
        };
        for caps in [0.0, 1.0, 255.0] {
            let k = key(1.0, caps);
            assert!(k.has(LiquidKey::FULLBRIGHT));
            assert!(!k.has(LiquidKey::VIEW) && !k.composite());
            assert!(
                k.frag_defs().is_empty(),
                "magma and slime take no water def, or a def's code drops their draw"
            );
        }
        let plain = key(0.0, 0.0);
        assert_eq!(plain, LiquidKey::default());
        assert!(plain.composite() && !plain.has(LiquidKey::VIEW));
        // The preview (`crate::preview`, on unless `WOW_PREVIEW=0`) rides every water pipeline.
        let mut want = vec!["WATER_STYLISED", "WATER_SCENE_DEPTH", "WATER_TIER_LOW"];
        if crate::preview::any() {
            want.push("WATER_PREVIEW");
        }
        assert_eq!(plain.frag_defs(), want);
        let view = key(0.0, 1.0);
        assert!(view.composite() && view.has(LiquidKey::VIEW));
        assert!(view.frag_defs().contains(&"WATER_VIEW"));
        // The spare bit the screen-space march held (`path.w` bit 3) reads as none.
        assert_eq!(key(0.0, 8.0), plain);
        // Water blends premultiplied with every variant; magma and slime do not.
        assert!(plain.premultiplied() && view.premultiplied());
        assert!(
            !key(1.0, 0.0).premultiplied(),
            "magma and slime keep the alpha blend"
        );
        // A negative lane reads as no bits, and the spare bit as none.
        assert_eq!(key(0.0, -3.0), plain);
        assert_eq!(key(0.0, 16.0), plain);
        // The tier's two bits, each tier its one def; a stale 3 reads as High.
        for (bits, tier) in [(0.0, 0), (2.0, 1), (4.0, 2), (6.0, 2)] {
            let k = key(0.0, bits);
            assert_eq!(k.tier(), tier, "path.w {bits}");
            let defs = k.frag_defs();
            let tiers: Vec<&&str> = defs
                .iter()
                .filter(|d| d.starts_with("WATER_TIER_"))
                .collect();
            assert_eq!(
                tiers,
                [&LiquidKey::TIER_DEFS[usize::from(tier)]],
                "path.w {bits}"
            );
            assert_eq!(
                defs.contains(&"WATER_REFRACT"),
                tier >= 1,
                "the bed refracts from Medium up, path.w {bits}"
            );
            assert!(
                key(1.0, bits).frag_defs().is_empty(),
                "magma and slime take no tier"
            );
        }
    }

    /// The warm set: four keys for every argument set (magma and slime, water at each tier), the
    /// glow bit from Medium up, the other two wherever asked, no debug bit, and each one read back
    /// from the lane [`LiquidKey::path_w`] writes.
    #[test]
    fn the_shipped_keys_are_every_lane_at_every_tier() {
        use super::LiquidKey as K;
        use bevy::math::Vec4;
        let mut union = std::collections::HashSet::new();
        for set in 0..8 {
            let (glow, dual, painted) = (set & 1 != 0, set & 2 != 0, set & 4 != 0);
            let keys: Vec<K> = K::shipped(glow, dual, painted).collect();
            assert_eq!(keys.len(), 4, "{set:03b}");
            assert!(keys[0].has(K::FULLBRIGHT) && !keys[0].composite());
            for (tier, k) in (0u8..).zip(&keys[1..]) {
                assert!(k.composite(), "{k:?}");
                assert_eq!(k.tier(), tier);
                assert_eq!(k.has(K::GLOW), glow && tier >= 1, "{k:?}");
                assert_eq!(k.has(K::DUAL_SOURCE), dual, "{k:?}");
                assert_eq!(k.has(K::PAINTED), painted, "{k:?}");
                assert!(k.premultiplied(), "{k:?}");
                assert!(!k.has(K::VIEW));
            }
            for k in &keys {
                let kind = Vec4::new(f32::from(k.has(K::FULLBRIGHT)), 0.0, 0.0, 6.0);
                assert_eq!(
                    K::from_lanes(kind, Vec4::new(0.0, 0.0, 0.0, k.path_w())),
                    *k
                );
            }
            union.extend(keys);
        }
        // Magma and slime, and 4 + 8 + 8 water keys (Low has no glow).
        assert_eq!(union.len(), 21);
    }

    /// The per-stage count reads visibility, binding arrays and write access, and names each
    /// limit it exceeds.
    #[test]
    fn a_stage_count_names_every_limit_it_exceeds() {
        use super::{StageCount, WgpuLimits};
        use bevy::render::render_resource::BindGroupLayoutEntry;
        use bevy::render::render_resource::BindingType;
        use bevy::render::render_resource::BufferBindingType;
        use bevy::render::render_resource::SamplerBindingType;
        use bevy::render::render_resource::ShaderStages;
        use bevy::render::render_resource::TextureSampleType;
        use bevy::render::render_resource::TextureViewDimension;
        let entry = |visibility, ty, count: Option<u32>| BindGroupLayoutEntry {
            binding: 0,
            visibility,
            ty,
            count: count.and_then(std::num::NonZeroU32::new),
        };
        let texture = BindingType::Texture {
            sample_type: TextureSampleType::Float { filterable: true },
            view_dimension: TextureViewDimension::D2,
            multisampled: false,
        };
        let storage = |read_only| BindingType::Buffer {
            ty: BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let entries = [
            entry(ShaderStages::FRAGMENT, texture, None),
            entry(ShaderStages::FRAGMENT, texture, Some(4)),
            entry(ShaderStages::VERTEX, texture, None),
            entry(
                ShaderStages::FRAGMENT,
                BindingType::Sampler(SamplerBindingType::Filtering),
                None,
            ),
            entry(ShaderStages::VERTEX_FRAGMENT, storage(true), None),
            entry(ShaderStages::FRAGMENT, storage(false), None),
        ];
        let frag = StageCount::of(ShaderStages::FRAGMENT, &entries);
        assert_eq!(
            frag,
            StageCount {
                sampled_textures: 5,
                samplers: 1,
                storage_buffers: 2,
                writable_storage: 1,
                ..StageCount::default()
            }
        );
        let vert = StageCount::of(ShaderStages::VERTEX, &entries);
        assert_eq!((vert.sampled_textures, vert.storage_buffers), (1, 1));
        let roomy = WgpuLimits::default();
        let all = <active_renderer::ActiveRenderer as ::renderer::Renderer>::downlevel_flags_all();
        assert!(frag
            .overruns(ShaderStages::FRAGMENT, &roomy, all)
            .is_empty());
        let tight = WgpuLimits {
            max_sampled_textures_per_shader_stage: 4,
            ..WgpuLimits::default()
        };
        let lines = frag.overruns(
            ShaderStages::FRAGMENT,
            &tight,
            <active_renderer::ActiveRenderer as ::renderer::Renderer>::downlevel_flags_empty(),
        );
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[0].contains("max_sampled_textures_per_shader_stage 4"));
        assert!(lines[1].contains("FRAGMENT_WRITABLE_STORAGE"));
        // A vertex stage's write needs no fragment flag.
        assert!(vert
            .overruns(
                ShaderStages::VERTEX,
                &roomy,
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::downlevel_flags_empty()
            )
            .is_empty());
    }

    /// `liquid.wgsl` with `#ifdef`/`#ifndef`/`#else`/`#endif` resolved against `defs`: the text a
    /// pipeline with those defs compiles.
    fn liquid_under(defs: &[&str]) -> String {
        let src = include_str!("shaders/liquid.wgsl");
        let mut live = vec![true];
        let mut out = String::new();
        for line in src.lines() {
            let t = line.trim_start();
            if let Some(def) = t.strip_prefix("#ifdef ") {
                let on = *live.last().unwrap() && defs.contains(&def.trim());
                live.push(on);
            } else if let Some(def) = t.strip_prefix("#ifndef ") {
                let on = *live.last().unwrap() && !defs.contains(&def.trim());
                live.push(on);
            } else if t.starts_with("#else") {
                let on = live.pop().unwrap();
                let outer = *live.last().unwrap();
                live.push(outer && !on);
            } else if t.starts_with("#endif") {
                live.pop();
            } else if *live.last().unwrap() {
                out.push_str(line);
                out.push('\n');
            }
        }
        assert_eq!(live.len(), 1, "liquid.wgsl's #ifdef/#endif do not balance");
        out
    }

    /// The names the `WATER_STYLISED` region declares at module scope (`fn`, `struct`, `const`,
    /// `var`, `alias`), the region's own list rather than a hand-picked one.
    fn stylised_region_names() -> Vec<String> {
        let src = include_str!("shaders/liquid.wgsl");
        let (mut names, mut depth, mut inside) = (Vec::new(), 0usize, false);
        for line in src.lines() {
            let t = line.trim_start();
            if t.starts_with("#ifdef") || t.starts_with("#ifndef") {
                depth += 1;
                if t.trim() == "#ifdef WATER_STYLISED" && depth == 1 {
                    inside = true;
                }
            } else if t.starts_with("#endif") {
                depth -= 1;
                if depth == 0 {
                    inside = false;
                }
            } else if inside && !line.starts_with(char::is_whitespace) {
                let decl = ["fn ", "struct ", "const ", "var ", "alias "]
                    .iter()
                    .find_map(|kw| line.strip_prefix(kw))
                    .or_else(|| {
                        line.strip_prefix("var<")
                            .and_then(|r| r.split_once("> "))
                            .map(|(_, r)| r)
                    });
                if let Some(rest) = decl {
                    let name: String = rest
                        .chars()
                        .take_while(|c| c.is_alphanumeric() || *c == '_')
                        .collect();
                    if !name.is_empty() {
                        names.push(name);
                    }
                }
            }
        }
        names
    }

    /// The text of `liquid.wgsl`'s function whose declaration starts with `head`, to its closing
    /// brace at column 0.
    fn liquid_function(head: &str) -> &'static str {
        let src = include_str!("shaders/liquid.wgsl");
        let at = src
            .find(head)
            .unwrap_or_else(|| panic!("liquid.wgsl lost `{head}`"));
        let rest = &src[at..];
        &rest[..rest.find("\n}\n").expect("a closing brace at column 0")]
    }

    /// Every identifier in `text` outside its `//` comments (the shader has no block comments).
    fn identifiers(text: &str) -> std::collections::HashSet<&str> {
        text.lines()
            .map(|l| l.split_once("//").map_or(l, |(code, _)| code))
            .flat_map(|code| code.split(|c: char| !(c.is_alphanumeric() || c == '_')))
            .filter(|w| !w.is_empty())
            .collect()
    }

    /// The magma/slime pipeline compiles none of the water region: a name declared there that it
    /// used would fail its shader and drop every draw it makes. The water pipelines with every def
    /// compile all of it, and no liquid pipeline reads the depth prepass.
    #[test]
    fn only_the_stylised_pipelines_compile_the_stylised_region() {
        use super::LiquidKey;
        use bevy::math::Vec4;
        let region = stylised_region_names();
        for name in ["stylised_water", "SceneBehind", "sample_probe"] {
            assert!(region.iter().any(|n| n == name), "the region lost `{name}`");
        }
        let magma = LiquidKey::from_lanes(Vec4::X, Vec4::new(0.0, 0.0, 1.0, 1.0));
        {
            let key = magma;
            let text = liquid_under(&key.frag_defs());
            let seen = identifiers(&text);
            let leaked: Vec<&String> = region
                .iter()
                .filter(|n| seen.contains(n.as_str()))
                .collect();
            assert!(leaked.is_empty(), "{key:?} compiles {leaked:?}");
            assert!(
                text.contains("fn stylised_lava("),
                "{key:?} lost the magma grade"
            );
        }
        // The debug views (`path.w` bit 0) carry `WATER_VIEW`, the region's guard whose names only
        // they declare, and `WATER_DUAL_SOURCE`
        // the composite's second output. Every def means the preview's too: `WATER_PREVIEW`, its
        // glow store (`WATER_GLOW_STORE`) and the mirrors' distance chain (`WATER_MIRROR_DIST`). The floor march law's tier branches declare module-scope
        // names too (`FLOOR_MARCH_LEVEL`, `FLOOR_MARCH_STEPS`), the same ones in every branch, so
        // this key's tier declares them all.
        let water = LiquidKey::from_lanes(Vec4::ZERO, Vec4::new(0.0, 0.0, 0.0, 1.0));
        let mut defs = water.frag_defs();
        for def in [
            "WATER_DUAL_SOURCE",
            "WATER_PREVIEW",
            "WATER_GLOW_STORE",
            "WATER_MIRROR_DIST",
        ] {
            if !defs.contains(&def) {
                defs.push(def);
            }
        }
        let text = liquid_under(&defs);
        let seen = identifiers(&text);
        let missing: Vec<&String> = region
            .iter()
            .filter(|n| !seen.contains(n.as_str()))
            .collect();
        assert!(missing.is_empty(), "{water:?} lacks {missing:?}");
        assert!(
            !include_str!("shaders/liquid.wgsl").contains("DEPTH_PREPASS"),
            "a liquid pipeline reads the depth prepass again: the world camera carries none \
             (`benilla_water::depth`), and the water measures its column against the linear \
             depth"
        );
    }

    /// **The stylised lane is lit by its own light, never the terrain's.** The body and foam take
    /// the sky's irradiance and the lighting sun's under its shadow map (`body_irradiance`, from
    /// `benilla_water::body`'s rows); the terrain's `clamp(ambient + diffuse·N·L)` would light
    /// water under a canopy or a deck as if it stood in the open. Neither the stylised branch of
    /// `fragment` nor the functions it lights with name a `lit` or read the terrain's ambient or
    /// diffuse row.
    #[test]
    fn the_stylised_lane_reads_no_terrain_light() {
        let function = liquid_function;
        let frag = function("fn fragment(");
        let branch = &frag[frag
            .find("#ifdef WATER_STYLISED")
            .expect("the stylised branch of fragment")..];
        let branch = &branch[..branch.find("#endif").unwrap()];
        for (name, text) in [
            ("stylised_water", function("fn stylised_water(")),
            ("water_body_light", function("fn water_body_light(")),
            ("body_irradiance", function("fn body_irradiance(")),
            ("open_illuminant", function("fn open_illuminant(")),
            ("the stylised branch of fragment", branch),
        ] {
            let seen = identifiers(text);
            for banned in ["lit", "light_ambient", "light_diffuse"] {
                assert!(!seen.contains(banned), "{name} reads `{banned}`");
            }
        }
        assert!(
            function("fn water_body_light(").contains("body_irradiance("),
            "the body's light is no longer the irradiance"
        );
    }

    /// **Each term of the water is fogged once** (REF-8). The world the mirror reflects is fogged
    /// as its camera drew it; nothing in the stylised region fogs the layer as a whole or calls the
    /// reference's `apply_fog`; both of the probe's returns and the floor's occluder are re-based
    /// to the mirror's fog; the body (what it scatters and what it absorbs, one opaque share), the
    /// glints, foam and the reflected sky (the floor's, the probe's and the mirror's dome) take
    /// the surface's. `fog_law` is `apply_fog`'s
    /// arithmetic, so the two lanes fog by one law.
    #[test]
    fn the_stylised_lane_fogs_each_term_once() {
        let src = include_str!("shaders/liquid.wgsl");
        let law = liquid_function("fn fog_law(");
        let apply = liquid_function("fn apply_fog(");
        // Every receiver's fog goes through `fog_hook.wgsl`, so "one law" is checked as "both go
        // through the hook" rather than as two copies of the same arithmetic.
        assert!(
            law.contains("fog_hook::fog_modern_survival("),
            "fog_law must take the shared survival law, not a copy of it"
        );
        assert!(
            apply.contains("fog_hook::apply_fog("),
            "apply_fog must take the shared fog, not a copy of it"
        );
        // The same colour, span and WMO room gate as `apply_fog`.
        let fog = liquid_function("fn water_fog(");
        // Both ask `scene::fog_for` with the same room gate, so they take one colour and span.
        let gate = "let fog = scene::fog_for(w.kind.z > 0.5 && room_fog != 0u);";
        assert!(
            apply.contains(gate) && fog.contains(gate),
            "water_fog's room gate differs from apply_fog's"
        );
        let start = src.find("#ifdef WATER_STYLISED\n").expect("the region");
        let end = src
            .find("#endif // WATER_STYLISED")
            .expect("the region's end");
        let region = identifiers(&src[start..end]);
        for banned in ["apply_fog", "layer_fog"] {
            assert!(
                !region.contains(banned),
                "the stylised region names `{banned}`"
            );
        }
        let probe = liquid_function("fn sample_probe(");
        assert_eq!(
            probe.matches("return ").count(),
            2,
            "sample_probe's returns"
        );
        assert_eq!(
            probe.matches("return probe_refog(").count(),
            2,
            "a probe return skips the re-fog"
        );
        let water = liquid_function("fn stylised_water(");
        assert!(
            water.contains("floor_tone(occ, probe_rgb, probe_k, world_pos, to_view)"),
            "the floor's occluder does not take its world tone"
        );
        assert!(
            water.contains(
                "* (gw * pow(MOON_SPEC_WEIGHT, WATER_GAMMA) * water_reflect.moon.w))\n        \
                 * fog.f;"
            ),
            "the glints are not fogged at the surface"
        );
        assert!(
            water.contains(
                "var refl_out = refl_g;\n    if (!eye_above) {\n        \
                 refl_out = fog_diffuse(refl_g, fog.f, fog.light);\n    }"
            ),
            "the reflection is fogged at the surface from above too"
        );
        assert!(
            water.contains("fog_diffuse(water_dec(FOAM_COLOR) * light.foam, fog.f, fog.light)"),
            "foam is not fogged at the surface"
        );
        assert!(
            water.contains("body_fog(light.in_scatter, vec3<f32>(body.w_in), body.t_bed, fog),"),
            "the body is not fogged at the surface as one opaque share"
        );
        for (line, what) in [
            (
                "let sky_seen = fog_diffuse(sky, fog.f, fog.light);",
                "the floor's sky",
            ),
            ("var floor_l = occ.v * sky_seen;", "the floor's open share"),
            ("mirror_fog(mirror, sky, fog)", "the mirror's dome"),
        ] {
            assert!(water.contains(line), "{what} is not fogged at the surface");
        }
        let shares = liquid_function("fn probe_fog_shares(");
        assert!(
            shares.contains("if (d_geom > 9000.0) {\n        return vec2<f32>(1.0, fog_law(p, view.world_position.xyz, span));"),
            "the probe's sky is not fogged at the surface"
        );
    }
}
