//! The sky dome, the gradient backdrop. The reference draws the sky first each frame as an unlit,
//! vertex-coloured dome without depth writes: a camera-centred cap of 1 apex and 5 rings × 24
//! segments, recentred by `−cos(45°)` so the rim sits at eye level (builder `0x6d0d10`, colours
//! `0x6d0f50`). The five `Light.dbc` `SkyColor` stops (LightIntBand rows 2 to 6) sit one per ring
//! at 90°, 16.8°, 9.8°, 3.7° and 1.8° of elevation, the horizon and below are the fog colour
//! (row 7), and colour is linear in elevation between rings.
//!
//! Here a world-aligned sphere around the camera interpolates the stops per fragment by view
//! elevation, at the far plane ([`crate::sky_order`]), so world geometry always paints over it.

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::Visibility;
use bevy::camera::Projection;
use bevy::mesh::Indices;
use bevy::mesh::Mesh;
use bevy::mesh::MeshVertexBufferLayoutRef;
use bevy::mesh::PrimitiveTopology;
use bevy::pbr::ExtendedMaterial;
use bevy::pbr::MaterialExtension;
use bevy::pbr::MaterialExtensionKey;
use bevy::pbr::MaterialExtensionPipeline;
use bevy::pbr::MaterialPlugin;
use bevy::pbr::MeshMaterial3d;
use bevy::prelude::Mesh3d;
use bevy::prelude::StandardMaterial;
use bevy::prelude::*;
use bevy::render::render_resource::AsBindGroup;
use bevy::render::render_resource::Buffer;
use bevy::render::render_resource::RenderPipelineDescriptor;
use bevy::render::render_resource::SpecializedMeshPipelineError;
use bevy::shader::ShaderRef;

use crate::dev_state::DebugState;
use crate::lighting::WowLighting;
use crate::view::WorldCamera;
use benilla_assets::AssetSet;

/// The unlit gradient sky; the `StandardMaterial` shell only supplies `unlit` and no culling.
pub type SkyMaterial = ExtendedMaterial<StandardMaterial, SkyExt>;

// The calls Bevy's `AsBindGroup` derive writes are Bevy's own; only they may skip the rule.
#[allow(clippy::disallowed_methods)]
mod sky_ext {
    use super::*;

    /// The five sky stops, zenith to horizon, and the fog colour on one binding (100); `sky.wgsl`'s
    /// struct must match this field order.
    #[derive(Asset, AsBindGroup, Clone, TypePath)]
    pub struct SkyExt {
        /// `SkyColor0`: zenith (90°).
        #[uniform(100)]
        pub(crate) sky0: Vec4,
        /// `SkyColor1`: 16.8°.
        #[uniform(100)]
        pub(crate) sky1: Vec4,
        /// `SkyColor2`: 9.8°.
        #[uniform(100)]
        pub(crate) sky2: Vec4,
        /// `SkyColor3`: 3.7°.
        #[uniform(100)]
        pub(crate) sky3: Vec4,
        /// `SkyColor4`: 1.8°, the last sky ring.
        #[uniform(100)]
        pub(crate) sky4: Vec4,
        /// Fog colour (LightIntBand row 7): the horizon (0°) and below.
        #[uniform(100)]
        pub(crate) fog: Vec4,
        /// Dawn/dusk azimuthal warp (`0x6d0f50`): `x` the strength `S` (`WowLighting.sky_warp`, 0 for
        /// none), `y` the sun azimuth `atan2(sun.z, sun.x)` in radians, `zw` reserved.
        #[uniform(100)]
        pub(crate) warp: Vec4,
        /// MONKEY (sky): `x`, `y` reserved (0; the clock is [`Self::clock`]), `z` the night-sky alpha,
        /// `w` the sun-glow strength.
        #[uniform(100)]
        pub(crate) fx: Vec4,
        /// MONKEY (sky): camera to the visible sun (`xyz`).
        #[uniform(100)]
        pub(crate) sun: Vec4,
        /// MONKEY (sky): the glow colour, gamma (`rgb`).
        #[uniform(100)]
        pub(crate) glow: Vec4,
        /// MONKEY (fog): MonkeyFrame fog rows B-D so the dome horizon uses the world's far colour.
        #[uniform(100)]
        pub(crate) mf_fog_b: Vec4,
        #[uniform(100)]
        pub(crate) mf_fog_c: Vec4,
        #[uniform(100)]
        pub(crate) mf_fog_d: Vec4,
        /// MONKEY (polish): the shared sky clock ([`crate::sky_fx::SkyClockBuffer`]), outside the
        /// uniform so the clock never rewrites the material.
        #[storage(101, read_only, buffer)]
        pub(crate) clock: Buffer,
    }
}
pub use sky_ext::SkyExt;

impl MaterialExtension for SkyExt {
    /// The shared sky vertex stage, which pins depth to the far plane ([`crate::sky_order`]).
    fn vertex_shader() -> ShaderRef {
        crate::sky_order::SKY_VERTEX_SHADER.into()
    }

    fn fragment_shader() -> ShaderRef {
        "embedded://benilla_world/shaders/sky.wgsl".into()
    }

    /// No depth write, as every sky element inherits from `CSky::Render` (`0x6d4940`); the depth
    /// test stays on. The glare quads are then occluded by world geometry only, never the dome.
    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if let Some(depth) = descriptor.depth_stencil.as_mut() {
            depth.depth_write_enabled = false;
        }
        crate::sky_order::sky_pipeline_state(descriptor);
        Ok(())
    }
}

/// Marker for the sky-dome entity.
#[derive(Component)]
struct Sky;

/// The sky dome: spawned at startup, pinned to the camera and fed the `Light.dbc` colours each
/// frame.
pub(crate) struct SkyPlugin;

impl Plugin for SkyPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(MaterialPlugin::<SkyMaterial>::default())
            .add_systems(Startup, setup_sky.after(AssetSet::Open))
            .add_systems(
                Update,
                (
                    // Reads the resolved atmosphere: unordered, it would paint last frame's
                    // palette, the underwater one on a surfacing frame.
                    // MONKEY (fix-sky): after the cloud tile, so the glow reads this frame's cover.
                    update_sky_colors
                        .in_set(crate::lighting::LightingConsumeSet)
                        .after(crate::clouds::CloudTick),
                    // The skybox and submersion gates must read their settled resolves.
                    apply_sky_visibility
                        .after(crate::skybox::SkyboxResolve)
                        .after(crate::liquid::SubmersionVerdict),
                ),
            )
            // After propagation (`BillboardPlace`), from the camera's same-frame pose.
            .add_systems(
                PostUpdate,
                follow_camera.in_set(crate::billboard::BillboardPlace),
            );
    }
}

fn col(c: [f32; 3]) -> Vec4 {
    Vec4::new(c[0], c[1], c[2], 1.0)
}

/// A unit UV sphere (Y-up); the gradient is per fragment, so a modest tessellation suffices.
fn dome_mesh() -> Mesh {
    const STACKS: usize = 24;
    const SECTORS: usize = 48;
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut uvs = Vec::new();
    for i in 0..=STACKS {
        let v = i as f32 / STACKS as f32;
        let phi = v * std::f32::consts::PI; // 0 (zenith) .. π (nadir)
        let (sp, cp) = phi.sin_cos();
        for j in 0..=SECTORS {
            let u = j as f32 / SECTORS as f32;
            let theta = u * std::f32::consts::TAU;
            let (st, ct) = theta.sin_cos();
            let p = [sp * ct, cp, sp * st]; // y = cos(phi): +1 zenith, −1 nadir
            positions.push(p);
            normals.push([-p[0], -p[1], -p[2]]); // inward (unused: unlit)
            uvs.push([u, v]);
        }
    }
    let mut indices: Vec<u32> = Vec::new();
    let stride = SECTORS + 1;
    for i in 0..STACKS {
        for j in 0..SECTORS {
            let a = (i * stride + j) as u32;
            let b = a + 1;
            let c = a + stride as u32;
            let d = c + 1;
            indices.extend_from_slice(&[a, b, c, b, d, c]);
        }
    }
    let mut mesh = renderer_feeder::RendererFeeder::mesh_new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    renderer_feeder::RendererFeeder::mesh_insert_attribute(
        &mut mesh,
        Mesh::ATTRIBUTE_POSITION,
        positions,
    );
    renderer_feeder::RendererFeeder::mesh_insert_attribute(
        &mut mesh,
        Mesh::ATTRIBUTE_NORMAL,
        normals,
    );
    renderer_feeder::RendererFeeder::mesh_insert_attribute(&mut mesh, Mesh::ATTRIBUTE_UV_0, uvs);
    renderer_feeder::RendererFeeder::mesh_insert_indices(&mut mesh, Indices::U32(indices));
    mesh
}

fn setup_sky(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<SkyMaterial>>,
    clock: Option<Res<crate::sky_fx::SkyClockBuffer>>,
) {
    let Some(clock) = clock else {
        return;
    };
    let mesh = meshes.add(dome_mesh());
    // Seeded with the neutral-day fallback; `update_sky_colors` overwrites from Light.dbc each frame.
    let material = materials.add(SkyMaterial {
        base: StandardMaterial {
            unlit: true,
            cull_mode: None, // viewed from inside the dome
            ..default()
        },
        extension: SkyExt {
            sky0: col([0.30, 0.50, 0.85]),
            sky1: col([0.35, 0.58, 0.88]),
            sky2: col([0.55, 0.72, 0.92]),
            sky3: col([0.68, 0.80, 0.93]),
            sky4: col([0.78, 0.86, 0.95]),
            fog: col([0.55, 0.72, 0.92]),
            warp: Vec4::ZERO, // update_sky_colors fills S + sun azimuth each frame
            // MONKEY (sky): filled by update_sky_colors each frame.
            fx: Vec4::ZERO,
            sun: Vec4::Y,
            glow: Vec4::ZERO,
            // MONKEY (fog): filled by update_sky_colors each frame.
            mf_fog_b: Vec4::ZERO,
            mf_fog_c: Vec4::ZERO,
            mf_fog_d: Vec4::ZERO,
            clock: clock.0.clone(),
        },
    });
    commands.spawn((
        Mesh3d(mesh),
        MeshMaterial3d(material),
        Transform::default(),
        Sky,
    ));
}

/// Pin the dome to the camera, world-aligned, just inside the far plane; the radius only keeps it
/// unclipped, since occlusion is `sky_vertex.wgsl`'s far-depth pin.
#[allow(clippy::type_complexity)]
fn follow_camera(
    cam: Query<(&GlobalTransform, &Projection), With<WorldCamera>>,
    mut dome: Query<(&mut Transform, &mut GlobalTransform), (With<Sky>, Without<WorldCamera>)>,
) {
    let Some((cam_gt, proj)) = cam.iter().next() else {
        return;
    };
    let Ok((mut tf, mut gt)) = dome.single_mut() else {
        return;
    };
    let far = match proj {
        Projection::Perspective(p) => p.far,
        _ => 3000.0,
    };
    tf.translation = cam_gt.translation();
    tf.rotation = Quat::IDENTITY;
    tf.scale = Vec3::splat(far * 0.9);
    // Propagation already ran this frame, so the direct global write is what renders.
    *gt = GlobalTransform::from(*tf);
}

/// Hide the dome for the debug toggle, under a WMO skybox (its MOSB model replaces the gradient)
/// and while submerged: the reference's submerged test (`0x6812a4`) skips `CSky::Render`
/// (`0x6d4940`) whole. The skybox gate is its weight: below 0.99 the dome still draws under the
/// crossfading skybox ([`crate::skybox::SkyboxWeight`]).
fn apply_sky_visibility(
    debug: Res<DebugState>,
    skybox: Res<crate::skybox::SkyboxWeight>,
    underwater: Res<crate::liquid::Underwater>,
    mut dome: Query<&mut Visibility, With<Sky>>,
) {
    let Ok(mut vis) = dome.single_mut() else {
        return;
    };
    let want =
        if debug.lighting.disable_sky_dome || skybox.replaces_celestial() || underwater.0.any() {
            Visibility::Hidden
        } else {
            Visibility::Visible
        };
    if *vis != want {
        *vis = want;
    }
}

/// The dome's seven uniform rows (`sky0..sky4`, `fog`, `warp`): the dome material's, and the water
/// march's for its sky hits, which agree with the dome only on the same bytes.
/// `to_sun` is the delivered direction toward the sun (`SceneLight::to_sun`).
pub fn dome_uniforms(light: &WowLighting, to_sun: Vec3) -> [Vec4; 7] {
    // Quantized to bytes: Light.dbc stops are byte colours.
    let sky = light.sky.map(|c| col(benilla_assets::quant255(c)));
    let f = benilla_assets::quant255(light.fog_color);
    // `fog.w` is unused by the shader.
    let fog = Vec4::new(f[0], f[1], f[2], 0.0);
    // Dawn/dusk warp: strength S and the sun's azimuth `atan2(z, x)`, quantized to 1/4096; S = 0
    // (midday, or a `highlightSky` 0 zone) leaves the gradient untouched.
    let s = to_sun;
    let sun_az = s.z.atan2(s.x);
    let warp = Vec4::new(
        benilla_assets::quantize(light.sky_warp, 4096.0),
        benilla_assets::quantize(sun_az, 4096.0),
        0.0,
        0.0,
    );
    [sky[0], sky[1], sky[2], sky[3], sky[4], fog, warp]
}

/// Push the time-of-day sky stops and fog colour (`WowLighting`) into the dome material.
#[allow(clippy::too_many_arguments)]
fn update_sky_colors(
    light: Res<WowLighting>,
    scene: Res<bevy_adapter::SceneLight>,
    // MONKEY (sky): the cloud cover over the sun.
    clouds: Res<crate::clouds::CloudCoverage>,
    // MONKEY (fog): the fog rows for the shared horizon colour.
    monkey: Res<crate::lighting::MonkeyFrame>,
    dome: Query<&MeshMaterial3d<SkyMaterial>, With<Sky>>,
    mut materials: ResMut<Assets<SkyMaterial>>,
) {
    let Ok(handle) = dome.single() else {
        return;
    };
    // Write-gated, since a `get_mut` alone re-uploads the material. The seven dome rows come from
    // `dome_uniforms`, the one function the water march also reads them through: the march asks
    // the dome for the sky along a reflected ray, and that is only the sky on screen if both run
    // the same law on the same bytes.
    let [sky0, sky1, sky2, sky3, sky4, fog, warp] = dome_uniforms(&light, scene.to_sun());
    let sky = [sky0, sky1, sky2, sky3, sky4];
    // MONKEY (sky): the glow and night-sky inputs.
    let (fx, sun_v, glow) = sky_fx_inputs(&light, scene.to_sun(), &clouds);
    // MONKEY (fog): rows B-D as packed for the light buffer; clock lanes are not read here.
    let rows = monkey.pack(0.0, 0.0);
    let mf_fog = [
        Vec4::from_array(rows[1]),
        Vec4::from_array(rows[2]),
        Vec4::from_array(rows[3]),
    ];
    benilla_assets::write_gated(
        &mut materials,
        &handle.0,
        |m| {
            m.extension.fx != fx
                || m.extension.sun != sun_v
                || m.extension.glow != glow
                || m.extension.mf_fog_b != mf_fog[0]
                || m.extension.mf_fog_c != mf_fog[1]
                || m.extension.mf_fog_d != mf_fog[2]
                || m.extension.sky0 != sky[0]
                || m.extension.sky1 != sky[1]
                || m.extension.sky2 != sky[2]
                || m.extension.sky3 != sky[3]
                || m.extension.sky4 != sky[4]
                || m.extension.fog != fog
                || m.extension.warp != warp
        },
        |m| {
            m.extension.sky0 = sky[0];
            m.extension.sky1 = sky[1];
            m.extension.sky2 = sky[2];
            m.extension.sky3 = sky[3];
            m.extension.sky4 = sky[4];
            m.extension.fog = fog;
            m.extension.warp = warp;
            m.extension.fx = fx;
            m.extension.sun = sun_v;
            m.extension.glow = glow;
            m.extension.mf_fog_b = mf_fog[0];
            m.extension.mf_fog_c = mf_fog[1];
            m.extension.mf_fog_d = mf_fog[2];
        },
    );
}

/// MONKEY (sky): the dome's glow and night-sky uniforms, `(fx, sun, glow)`.
fn sky_fx_inputs(
    light: &WowLighting,
    to_sun: Vec3,
    clouds: &crate::clouds::CloudCoverage,
) -> (Vec4, Vec4, Vec4) {
    let sun = to_sun.normalize_or(Vec3::Y);
    // The cover at the glare point, the same sample the flare's occlusion reads.
    let cover = clouds.coverage(sun * 12.0);
    let strength = crate::sky_fx::glow_strength(sun.y, cover, light.storm_bcc);
    // Warm toward the sun colour, grounded in the fog colour so dusk glows orange, noon pale.
    let tint = Vec3::from(light.celestial_tint);
    let fog = Vec3::from(light.fog_color);
    let glow = fog.lerp(tint, 0.6);
    // The night sky follows the star curve, thinned by storm weather.
    let night = (light.star_alpha * (1.0 - light.storm_bcc)).clamp(0.0, 1.0);
    // Quantized like every other lane here, so an idle frame writes nothing.
    let q = |v: f32| benilla_assets::quantize(v, 4096.0);
    (
        Vec4::new(0.0, 0.0, q(night), q(strength)),
        Vec4::new(q(sun.x), q(sun.y), q(sun.z), 0.0),
        Vec4::new(q(glow.x), q(glow.y), q(glow.z), 0.0),
    )
}

#[cfg(test)]
mod tests {
    /// The text between the dome-law markers of one shader.
    fn dome_law(wgsl: &str) -> &str {
        let begin = wgsl
            .find("// ---- dome law: begin")
            .expect("the dome-law begin marker");
        let end = wgsl[begin..]
            .find("// ---- dome law: end")
            .map(|e| begin + e)
            .expect("the dome-law end marker");
        &wgsl[begin..end]
    }

    /// **The water's sky hits and the dome must be one law.** The march asks `dome_color` for the
    /// sky along a reflected ray instead of reading the colour buffer, and that is only the sky on
    /// screen if both shaders run the same function on the same bytes (`dome_uniforms`). The
    /// function is duplicated rather than imported — no WGSL in this tree shares code across crates,
    /// and the one attempt to (the model prepass twin) broke the model lane — so this is what keeps
    /// the copies from drifting: edit one, and this fails until the other matches.
    #[test]
    fn the_dome_law_is_shared_verbatim() {
        let sky = include_str!("shaders/sky.wgsl");
        let liquid = include_str!("../../benilla-assets/src/shaders/liquid.wgsl");
        let lut = include_str!("../../benilla-water/src/shaders/sky_lut.wgsl");
        assert_eq!(
            dome_law(sky),
            dome_law(liquid),
            "sky.wgsl and liquid.wgsl carry different dome laws — copy the edited one across"
        );
        assert_eq!(
            dome_law(sky),
            dome_law(lut),
            "sky.wgsl and sky_lut.wgsl carry different dome laws — copy the edited one across"
        );
        assert!(dome_law(sky).contains("fn dome_color(c: DomeColors, dir: vec3<f32>)"));
    }
}
