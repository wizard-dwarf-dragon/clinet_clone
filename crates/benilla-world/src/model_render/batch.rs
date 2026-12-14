//! [`M2BatchMaterials`]: the materials an authored render batch ([`ModelSubmesh`]) draws with,
//! read off the batch; a spawner picks only the light lane and the variants. A multiply batch
//! cannot feather through alpha, an authored-Blend batch is its own twin, and a batch that writes
//! no depth primes nothing.

use benilla_assets::materials::{TorchBinds, WowModelMaterial};
use benilla_assets::ModelSubmesh;
use benilla_formats::ModelBlend;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::render::render_resource::Buffer;

use super::{model_material, zfill_material, BatchLoops, MaterialCache};
use crate::lighting::SharedLightBuffer;
use crate::static_gx::TorchShared;
use crate::wow_material::WowBatch;

/// The engine's one `WowModelMaterial` dedup cache, swept by distance and cleared on a map change;
/// an evicted entry costs a rebuild, never a wrong material, as [`super::MatKey`] is complete.
#[derive(Resource, Default)]
pub struct ModelMaterials(pub(crate) MaterialCache);

/// The deduped handles one authored batch renders as; a lane spawns the ones it needs.
#[derive(Clone)]
pub struct BatchVariants {
    /// The steady material, indoors and out (the classifier's verdict rides the `MeshTag`).
    pub steady: Handle<WowModelMaterial>,
    /// The `AlphaMode::Blend` twin every feather rides; [`Self::steady`] if that already blends.
    pub fade_blend: Handle<WowModelMaterial>,
    /// The depth-prime twin (`0x707f7d`); `None` for a multiply batch or depth write/test off.
    pub zfill: Option<Handle<WowModelMaterial>>,
}

/// Where [`M2BatchMaterials::entity_variants`] registers a batch's texture transform: the
/// animated-material registry, the delta table and, when it has one, the owning instance.
pub struct EntityUvLane<'a> {
    pub reg: &'a mut crate::doodad_anim::UvAnimMaterials,
    pub table: &'a mut crate::mat_anim_table::MatAnimTable,
    /// `Some` when the materials belong to one instance (a GameObject whose sequence slots bake
    /// different loops); `None` is the shared material every instance of the batch draws through.
    pub instance: Option<Entity>,
}

/// One skybox batch's pair ([`M2BatchMaterials::skybox`]): the authored blend at full weight, and
/// the SRC_ALPHA twin the 4-second crossfade rides.
pub struct SkyboxBatch {
    /// Slot weight 1.0: the authored blend mode.
    pub steady: Handle<WowModelMaterial>,
    /// The blend-promotion twin for `0 < weight < 1` (`0x70c190`).
    pub fade_blend: Handle<WowModelMaterial>,
}

/// Builds the materials an authored render batch draws with. Every method that needs the shared
/// light buffer returns `None` until it exists; a spawner that runs earlier retries.
#[derive(SystemParam)]
pub struct M2BatchMaterials<'w> {
    cache: ResMut<'w, ModelMaterials>,
    materials: ResMut<'w, Assets<WowModelMaterial>>,
    light: Option<Res<'w, SharedLightBuffer>>,
    /// MONKEY (torch shadows Phase 3A): the shared torch bindings every built material takes —
    /// created in the same startup system as the light buffer, so the same "retry" contract.
    torch: TorchShared<'w>,
}

impl M2BatchMaterials<'_> {
    /// Is the shared light buffer (and the torch pair) resident? A spawner that has other work to
    /// skip asks first.
    pub fn ready(&self) -> bool {
        self.light.is_some() && self.torch.binds().is_some()
    }

    /// The material store this param holds: a second `ResMut<Assets<WowModelMaterial>>` beside it
    /// would be a Bevy system-param conflict.
    pub fn materials(&mut self) -> &mut Assets<WowModelMaterial> {
        &mut self.materials
    }

    /// One steady, sky-lit material for a batch drawn in the world. `order` is the authored batch
    /// index + 1 (`0` = unordered), the sort bias that keeps a model's coplanar layers in file
    /// order ([`super::BATCH_ORDER_SORT_EPS`]).
    pub fn steady(
        &mut self,
        sub: &ModelSubmesh,
        texture: Option<Handle<Image>>,
        order: u16,
    ) -> Option<Handle<WowModelMaterial>> {
        let light = self.light.as_ref()?.0.clone();
        let torch = self.torch.binds()?;
        Some(self.build(sub, texture, order, false, false, &light, &torch))
    }

    /// The pair for a batch of a WMO skybox ([`crate::skybox`]), an ordinary M2 but for its depth:
    /// it draws at the reverse-Z far value ([`crate::sky_order`]), never writes depth, and always
    /// tests it, overriding M2 flag `0x08`, which the reference uses only to order the sky inside
    /// its own depth slice `[0.975, 0.98]` (ported as [`super::skybox_sort_bias`]). The slot weight
    /// (`[CM2Model+0x180]`, from the interior crossfade `[0xce9bdc]`) scales every batch's alpha,
    /// and `0 < A < 1` promotes a batch to SRC_ALPHA blending (`0x70c190`): `fade_blend` is that
    /// twin, or `steady` when the batch already blends.
    ///
    /// MONKEY (skybox): `uv` and `tint` are the batch's texture-transform and colour loops, the
    /// material's seed and identity; [`crate::skybox_anim`] drives their rows.
    pub fn skybox(
        &mut self,
        sub: &benilla_formats::RenderSubmesh,
        texture: Option<Handle<Image>>,
        order: u16,
        uv: Option<&std::sync::Arc<benilla_formats::UvAnim>>,
        tint: Option<&std::sync::Arc<benilla_formats::RgbAnim>>,
    ) -> Option<SkyboxBatch> {
        let light = self.light.as_ref()?.0.clone();
        let torch = self.torch.binds()?;
        let path = crate::wow_material::texture_path(texture.as_ref());
        let material = crate::wow_material::describe(&WowBatch {
            // An M2, whichever building names it: no MOBA class, no SIDN.
            wmo: false,
            interior: false,
            wmo_class: None,
            sidn: None,
            window: false,
            // Never writes depth, and never skips the test.
            no_depth_write: true,
            no_depth_test: false,
            batch_order: order,
            // The sky lane, seeded by the loops it plays.
            sky: true,
            uv0: uv.map_or([0.0; 2], |a| a.sample(0.0)),
            tint0: tint.map_or([1.0; 3], |a| a.sample(0.0)),
            ..WowBatch::of_render(sub, path.as_deref())
        });
        let mut mk = |fade: bool| {
            model_material(
                &mut self.cache.0,
                &mut self.materials,
                texture.clone(),
                &material,
                fade,
                // MONKEY (skybox): the loops' `Arc`s, which the material key identifies them by.
                BatchLoops { uv, rgb: tint },
                &light,
                &torch,
                None, // one shared sky material — no per-sequence channel to key on
            )
        };
        let steady = mk(false);
        let fade_blend = if matches!(
            sub.blend,
            ModelBlend::Blend | ModelBlend::Mod | ModelBlend::Mod2x
        ) {
            steady.clone()
        } else {
            mk(true)
        };
        Some(SkyboxBatch { steady, fade_blend })
    }

    /// MONKEY (skybox): the flag `0x4` fog cone's material: an untextured, unlit, two-sided blend
    /// on the sky lane, its colour the vertex colour times the tint row the skybox lane writes.
    pub fn sky_fog_cone(&mut self, order: u16) -> Option<Handle<WowModelMaterial>> {
        let light = self.light.as_ref()?.0.clone();
        let torch = self.torch.binds()?;
        let material = crate::wow_material::describe(&WowBatch {
            blend: ModelBlend::Blend,
            two_sided: true,
            emissive: true,       // unlit
            no_depth_write: true, // never writes depth, and always tests it
            fog_policy: benilla_formats::FogPolicy::Off,
            batch_order: order,
            sky: true, // the sky lane
            ..Default::default()
        });
        Some(model_material(
            &mut self.cache.0,
            &mut self.materials,
            None,
            &material,
            false,
            BatchLoops::default(),
            &light,
            &torch,
            None,
        ))
    }

    /// One steady material lit by a render target's own light buffer (a portrait booth, the model
    /// pane, char-select), which [`super::MatKey::light`] keys apart from the world: the world's
    /// law under the scene's own lights. `play_uv` plays the UV animation (a glue scene's stage).
    /// `order` must be the batch index + 1: a glue scene's batches share one root, so equal biases
    /// flicker.
    pub fn off_world(
        &mut self,
        sub: &ModelSubmesh,
        texture: Option<Handle<Image>>,
        order: u16,
        light: &Buffer,
        play_uv: bool,
    ) -> Handle<WowModelMaterial> {
        // MONKEY (torch shadows Phase 3A): the torch pair is global (one image, one table for the
        // whole process), so an off-world lane takes it from the shared resources even though its
        // LIGHT is its own. Both are inserted by `assets::open_world_assets` at `Startup`, before
        // any booth or glue system can run, so this cannot fire in a real app; it is an `expect`
        // rather than an `Option` return because both callers build `BoothPart`s inside `.map()`
        // closures that want a handle, not a retry. (An off-world scene never lights by the
        // interior room lane, so the bindings are only ever read as "no torches".)
        let torch = self.torch.binds().expect(
            "TorchShared: the torch depth image + table are created at Startup \
             (assets::open_world_assets) before any off-world material is built",
        );
        self.build(sub, texture, order, false, play_uv, light, &torch)
    }

    /// The variant set of any entity part: the steady material, its blend twin and its depth-prime
    /// twin. Registers each variant's UV loop on `uv` in the same step; the depth-prime twin, drawn
    /// only mid-feather, is not registered.
    pub fn entity_variants(
        &mut self,
        sub: &ModelSubmesh,
        texture: Option<Handle<Image>>,
        order: u16,
        uv: &mut EntityUvLane<'_>,
    ) -> Option<BatchVariants> {
        let light = self.light.as_ref()?.0.clone();
        let torch = self.torch.binds()?;
        let steady = self.build(sub, texture.clone(), order, false, true, &light, &torch);
        // A multiply batch fades by the shader's identity lerp (the reference's preset-5 shape)
        // and a Blend batch already blends: both are their own twin. The rest twin from the
        // source blend, so the 224/255 cutout matches the colour pass.
        let own_twin = matches!(
            sub.blend,
            ModelBlend::Blend | ModelBlend::Mod | ModelBlend::Mod2x
        );
        let fade_blend = if own_twin {
            steady.clone()
        } else {
            self.build(sub, texture.clone(), order, true, true, &light, &torch)
        };
        // `register_entity_uv` is idempotent per material, so a collapsed twin costs nothing.
        let loops = crate::doodad_anim::UvLoops::of(sub);
        if loops.animates() {
            for id in [&steady, &fade_blend] {
                crate::doodad_anim::register_entity_uv(
                    uv.reg,
                    uv.table,
                    &mut self.materials,
                    id.id(),
                    &loops,
                    uv.instance,
                );
            }
        }
        Some(BatchVariants {
            steady,
            fade_blend,
            zfill: self.zfill_for(sub, texture, &light, &torch),
        })
    }

    /// The variant set for a character composite (a runtime body/hair atlas) with the caller's
    /// blend and sidedness; never a multiply batch, so every twin is real.
    pub fn char_variants(
        &mut self,
        texture: Handle<Image>,
        blend: ModelBlend,
        two_sided: bool,
    ) -> Option<BatchVariants> {
        let light = self.light.as_ref()?.0.clone();
        let torch = self.torch.binds()?;
        // A composite sheet: never a WMO batch nor an authored indoor surface (the classifier
        // tags the body), never unlit or additive, ordinary depth; opaque or alpha-cut, which
        // the byte table fogs to the scene; no env map (ArmorReflect reaches a character through
        // its held items' batches); one sheet, no batch order, no texture transform or tint loop.
        let path = crate::wow_material::texture_path(Some(&texture));
        let material = crate::wow_material::describe(&WowBatch {
            texture_path: path.as_deref(),
            blend,
            two_sided,
            ..Default::default()
        });
        let mut mk = |fade: bool| {
            model_material(
                &mut self.cache.0,
                &mut self.materials,
                Some(texture.clone()),
                &material,
                fade,
                BatchLoops::default(),
                &light,
                &torch,
                None, // a composite sheet carries no animated UV/tint channel at all
            )
        };
        Some(BatchVariants {
            steady: mk(false),
            fade_blend: mk(true),
            // Character parts always write depth, so every one twins; as in the colour twin, only
            // an alpha-key source alpha-tests (224/255) while fading.
            zfill: Some(zfill_material(
                &mut self.cache.0,
                &mut self.materials,
                Some(texture),
                two_sided,
                blend == ModelBlend::AlphaTest,
                &light,
                &torch,
            )),
        })
    }

    /// The cache, store and light buffer for the placed-instance spawner, whose indoor look is set
    /// once per placement.
    pub fn pieces(
        &mut self,
    ) -> Option<(
        &mut MaterialCache,
        &mut Assets<WowModelMaterial>,
        Buffer,
        TorchBinds,
    )> {
        let light = self.light.as_ref()?.0.clone();
        let torch = self.torch.binds()?;
        Some((&mut self.cache.0, &mut self.materials, light, torch))
    }

    /// The depth-prime twin; a multiply batch never feathers, so it primes nothing.
    fn zfill_for(
        &mut self,
        sub: &ModelSubmesh,
        texture: Option<Handle<Image>>,
        light: &Buffer,
        torch: &TorchBinds,
    ) -> Option<Handle<WowModelMaterial>> {
        if sub.no_depth_write || sub.no_depth_test {
            return None;
        }
        match sub.blend {
            ModelBlend::Mod | ModelBlend::Mod2x => None,
            b => Some(zfill_material(
                &mut self.cache.0,
                &mut self.materials,
                texture,
                sub.two_sided,
                b == ModelBlend::AlphaTest,
                light,
                torch,
            )),
        }
    }

    /// The builder call: all but the fade and UV-play choices come off the batch.
    #[allow(clippy::too_many_arguments)]
    fn build(
        &mut self,
        sub: &ModelSubmesh,
        texture: Option<Handle<Image>>,
        order: u16,
        fade: bool,
        play_uv: bool,
        light: &Buffer,
        torch: &TorchBinds,
    ) -> Handle<WowModelMaterial> {
        // A billboard card culls by the material's `0x04` flag, like any other batch; the
        // interior bit is the authored one (WMO groups only). The sky lane overrides the batch's
        // depth state, so only `Self::skybox` builds it.
        let uv = play_uv.then_some(sub.uv_anim.as_ref()).flatten();
        let path = crate::wow_material::texture_path(texture.as_ref());
        let material = crate::wow_material::describe(&WowBatch {
            batch_order: order,
            ..WowBatch::of_model(sub, path.as_deref(), uv)
        });
        model_material(
            &mut self.cache.0,
            &mut self.materials,
            texture,
            &material,
            fade,
            BatchLoops {
                uv,
                rgb: sub.rgb_anim.as_ref(),
            },
            light,
            torch,
            // The ENTITY lane's batches (units, GameObjects, held items): shared per batch, as
            // ever. The per-placement lane is the world streamer's alone (decision 1408) — every
            // affected model is a placed `World\…` prop, and an entity already resolves its
            // sequence through `MatAnim::host`.
            None,
        )
    }
}
