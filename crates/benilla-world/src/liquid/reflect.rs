//! GFX (planar water): the mirror pass — a second camera on the far side of the water plane,
//! rendering the world into [`WaterReflectionImage`] for `enhanced_water.wgsl` to read where its
//! screen-space march comes back empty.
//!
//! **Why this exists on top of SSR.** The High tier already reflects the scenery, by marching the
//! reflected ray against the scene depth. That march can only find what is ON SCREEN: it gives up
//! the moment the ray leaves the viewport (`probe.z < 0.5`) and fades out toward the top edge,
//! which is precisely where a lake viewed at a shallow angle wants its far bank, its trees and its
//! buildings. A mirrored camera has no such horizon — it renders the world the reflected ray would
//! actually hit, whether or not the eye can see it.
//!
//! **What it costs, and the shape that follows from it.** Everything else in `docs/GRAPHICS.md`
//! spends GPU, which this renderer has spare. This spends a **second scene draw**, which is main
//! thread — the one budget that is full. So the pass is built to be refused cheaply and often:
//!
//! - it runs only while some water is actually in front of the eye, and stops the frame it is not;
//! - it renders at **half the viewport on each axis** (a quarter of the pixels), because a
//!   reflection is read through a rippled normal across a surface the eye never sees square-on;
//! - it is **off by default** and ladders in at Ultra alone, because unlike `waterQuality` it is
//!   not free.
//!
//! **The plane.** One camera means one plane, and a frame can hold a lake and a canal at different
//! heights. The pass aims at the surface under the eye ([`Subject::Eye`]) and publishes that height
//! in `WaterUniform::mirror.y`; a surface whose own sheet sits elsewhere sees the mismatch and
//! keeps the sky, rather than wearing a mirror rendered for someone else's water.
//!
//! **What it does not carry yet.** `static_gx`'s merged static geometry draws through a view marked
//! `StaticGxView`, which is inserted on every `WorldCamera` — and 116 systems filter on that
//! marker, so making the mirror one would hand `prepare_static_gx` a second view it was never
//! written for. The mirror therefore shows what the ordinary material path draws (terrain, the
//! low-detail horizon, liquid-less world models) and not the merged static props and WMO batches.
//! Closing that is multi-view support in `static_gx`, costed in `docs/GRAPHICS.md` rather than
//! guessed at here.

use benilla_assets::{WaterReflection, WaterReflectionImage};
use bevy::camera::RenderTarget;
use bevy::image::ToExtents;
use bevy::math::Vec3A;
use bevy::prelude::*;
use bevy::render::view::Hdr;

use crate::view::WorldCamera;
use crate::world_point::{Subject, WorldPoint};

/// What the mirror pass did this frame, for the surfaces to read. Published here and consumed in
/// `scene_depth`'s uniform refresh, so the shader can tell a mirror rendered for ITS plane from one
/// rendered for a different body in the same frame.
#[derive(Resource, Default, Clone, Copy, PartialEq)]
pub struct MirrorState {
    /// The target holds a view for [`Self::plane`].
    pub active: bool,
    /// The world height the mirror was rendered about (WoW z, which is Bevy y).
    pub plane: f32,
}

/// The mirror camera. Deliberately NOT a [`WorldCamera`]: that marker carries `StaticGxView` and a
/// hundred-odd single-view assumptions with it (see the module doc).
#[derive(Component)]
pub struct WaterMirrorCamera;

/// The mirror's projection: an ordinary perspective whose NEAR PLANE has been replaced by the
/// water plane itself (Eric Lengyel, "Oblique View Frustum Depth Projection and Clipping").
///
/// Without this the pass is worthless and the first build proved it: the mirrored eye sits as far
/// BELOW the surface as the real eye sits above it — 26 yd down on Lake Everstill — which puts it
/// inside the lake bed, so the mirror came back full of sand and a shipwreck instead of sky and
/// the far bank. Clipping at the surface throws away everything between the mirrored eye and the
/// water, which is exactly the submerged half nobody can see reflected.
///
/// Built around a FINITE far plane, which the infinite perspective Bevy ships does not have. The
/// oblique row makes depth an affine function of the distance to the clip plane, so with an
/// infinite far every distant fragment collapses onto one depth and the mirror z-fights with
/// itself; Lengyel's scaling preserves the far plane, and a far plane is needed for it to preserve.
#[derive(Debug, Clone)]
struct ObliqueMirror {
    fov_y: f32,
    aspect: f32,
    near: f32,
    far: f32,
    /// The water plane in the mirrored camera's VIEW space, `dot(plane, v) >= 0` on the kept side.
    plane: Vec4,
}

impl ObliqueMirror {
    /// Reverse-Z, as every other view in this client is: `z/w` is 1 at the near plane and 0 at the
    /// far one, which is what the `GreaterEqual` depth compare expects.
    fn matrix(&self) -> Mat4 {
        // The ordinary (non-reversed) finite perspective, which is the space Lengyel's
        // construction is written in.
        let forward = Mat4::perspective_rh(self.fov_y, self.aspect, self.near, self.far);
        let oblique = Self::oblique_row(forward, self.plane);
        // Reverse it: `z_rev = w - z`, one row subtraction, which turns the preserved far plane
        // into 0 and the oblique near plane into w.
        let mut m = forward;
        let z = m.row(3) - oblique;
        m.x_axis.z = z.x;
        m.y_axis.z = z.y;
        m.z_axis.z = z.z;
        m.w_axis.z = z.w;
        m
    }

    /// Lengyel's replacement z row: the plane, scaled so the projection's own far plane survives.
    fn oblique_row(p: Mat4, plane: Vec4) -> Vec4 {
        let inv = p.inverse();
        // The frustum corner furthest in the direction of the plane normal, in clip space.
        let corner = Vec4::new(
            if plane.x < 0.0 { -1.0 } else { 1.0 },
            if plane.y < 0.0 { -1.0 } else { 1.0 },
            1.0,
            1.0,
        );
        let q = inv * corner;
        let denom = plane.dot(q);
        if denom.abs() < 1e-6 {
            // Degenerate (the plane passes through the corner): leave the row alone rather than
            // divide by nothing and hand the rasterizer a matrix full of infinities.
            return p.row(2);
        }
        plane * (1.0 / denom)
    }
}

impl bevy::camera::CameraProjection for ObliqueMirror {
    fn get_clip_from_view(&self) -> Mat4 {
        self.matrix()
    }

    fn get_clip_from_view_for_sub(&self, _sub_view: &bevy::camera::SubCameraView) -> Mat4 {
        // The mirror never renders a sub-view; it owns its whole target.
        self.matrix()
    }

    fn update(&mut self, width: f32, height: f32) {
        if height > 0.0 {
            self.aspect = width / height;
        }
    }

    fn far(&self) -> f32 {
        self.far
    }

    fn get_frustum_corners(&self, z_near: f32, z_far: f32) -> [Vec3A; 8] {
        // The UNCLIPPED frustum, deliberately: these corners drive culling and shadow fitting, and
        // the oblique near plane only ever removes geometry the clip would remove anyway. A
        // corner set narrowed to the oblique volume would cull what the plane keeps.
        let tan_half = (self.fov_y * 0.5).tan();
        let corner = |z: f32| {
            let h = tan_half * z.abs();
            let w = h * self.aspect;
            [
                Vec3A::new(w, -h, z),
                Vec3A::new(w, h, z),
                Vec3A::new(-w, h, z),
                Vec3A::new(-w, -h, z),
            ]
        };
        let n = corner(z_near);
        let f = corner(z_far);
        [n[0], n[1], n[2], n[3], f[0], f[1], f[2], f[3]]
    }
}

/// `WOW_MIRROR_TRACE=1`, read once.
fn trace_mirror() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("WOW_MIRROR_TRACE").is_some())
}

/// How far above the plane the eye must sit before the mirror is worth rendering. Below it the eye
/// is at or under the surface, where a planar reflection is meaningless and the mirrored camera
/// would be inside the world.
const MIN_EYE_HEIGHT: f32 = 0.05;

/// The viewport divisor; see the module doc for why a reflection can afford it.
const REFLECT_DIVISOR: u32 = 2;

pub(crate) struct WaterReflectPlugin;

impl Plugin for WaterReflectPlugin {
    fn build(&self, app: &mut App) {
        // The TARGET and the state exist either way: every water material binds the image, and an
        // unbound texture would stall the bind group of every surface in the world.
        app.init_resource::<WaterReflection>()
            .init_resource::<WaterReflectionImage>()
            .init_resource::<MirrorState>();
        // Off: register NOTHING, the same posture `static_gx::enabled` takes. A dormant system is
        // not free here — `drive_mirror` declares `ResMut<Assets<Image>>`, which half the app
        // touches, and simply registering it added 59 undeclared orders to `Update` and tripped
        // the schedule ratchet. An experimental lane does not get to spend that.
        if !app.world().resource::<WaterReflection>().0 {
            return;
        }
        app.add_systems(Startup, spawn_mirror_camera)
            // After the submersion verdict, which is what tells us the eye is above the water at
            // all, and before the materials are written for the frame.
            .add_systems(Update, drive_mirror.after(super::SubmersionVerdict));
    }
}

fn spawn_mirror_camera(
    mut commands: Commands,
    target: Res<WaterReflectionImage>,
    enabled: Res<WaterReflection>,
) {
    // Nothing at all when the lane is off. An inactive camera is not free: it is still an entity
    // with a `Camera`, and every system that reaches for cameras WITHOUT a `WorldCamera` filter
    // would start seeing two. Measured — spawning it dormant moved 10.1% of a lake frame with the
    // pass switched off, which is exactly the kind of cost a disabled lane must not have.
    if !enabled.0 {
        return;
    }
    commands.spawn((
        WaterMirrorCamera,
        Camera3d::default(),
        Camera {
            // Before the world camera's 0, so the target holds this frame's mirror by the time the
            // water surface samples it.
            order: -1,
            is_active: false,
            ..default()
        },
        // `RenderTarget` is its own component in this Bevy, as `world_backdrop` spawns it.
        RenderTarget::Image(target.0.clone().into()),
        // The same lane the world camera draws in: linear `Rgba16Float`, no tonemapper, so what
        // lands in the mirror is in the same clamped-gamma convention every other pass speaks.
        Hdr,
        bevy::core_pipeline::tonemapping::Tonemapping::None,
        Transform::default(),
    ));
}

/// The mirror camera's own writable view of itself, named so the system signature stays readable.
type MirrorQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Camera,
        &'static mut Transform,
        &'static mut Projection,
    ),
    (With<WaterMirrorCamera>, Without<WorldCamera>),
>;

/// Mirror the eye about the plane, or stand the pass down.
#[allow(clippy::too_many_arguments)]
fn drive_mirror(
    enabled: Res<WaterReflection>,
    target: Res<WaterReflectionImage>,
    mut images: ResMut<Assets<Image>>,
    point: WorldPoint,
    world_cam: Query<(&GlobalTransform, &Projection, &Camera), With<WorldCamera>>,
    mut mirror: MirrorQuery,
    mut state: ResMut<MirrorState>,
    mut live: Local<bool>,
) {
    let Ok((mut cam, mut xf, mut proj)) = mirror.single_mut() else {
        return;
    };
    let verdict = reflect_plane(&enabled, &point, &world_cam);
    // `WOW_MIRROR_TRACE=1`: one line whenever the verdict changes. The pass has six ways to stand
    // down and from the outside they all look the same — a lake with no reflection in it.
    if trace_mirror() {
        let now = verdict.is_some();
        if *live != now {
            match &verdict {
                Some((eye, _, _, h, size)) => info!(
                    "mirror: ON — plane z {h:.2}, eye {:.1},{:.1},{:.1}, target {}x{}",
                    eye.x, eye.y, eye.z, size.x, size.y
                ),
                None => info!(
                    "mirror: OFF — enabled={} cams={} (no plane under the eye, or the eye is \
                     at or under it)",
                    enabled.0,
                    world_cam.iter().count()
                ),
            }
        }
    }
    let Some((eye, look, projection, height, size)) = verdict else {
        if *live {
            cam.is_active = false;
            *live = false;
        }
        if state.active {
            *state = MirrorState::default();
        }
        return;
    };
    // The target follows the viewport; a resize mid-session must not leave a stale mirror.
    //
    // Read through `get` FIRST and reach for `get_mut` only when the size really moved: `get_mut`
    // marks the asset modified whether or not anything is written, and an image marked modified
    // every frame is re-created on the GPU every frame — which hands the camera one texture and
    // the water material another.
    let stale = images.get(&target.0).is_none_or(|image| {
        image.texture_descriptor.size.width != size.x
            || image.texture_descriptor.size.height != size.y
    });
    if stale {
        if let Some(image) = images.get_mut(&target.0) {
            image.resize(size.to_extents());
        }
    }
    let next = MirrorState {
        active: true,
        plane: height,
    };
    if *state != next {
        *state = next;
    }
    *xf = Transform::from_translation(eye).looking_at(look, Vec3::Y);
    *proj = projection;
    if !*live {
        cam.is_active = true;
        *live = true;
    }
}

/// The frame's verdict: where to stand the mirror, or `None` to stand it down.
///
/// Split out so the mirror law is testable without a camera, a target or a render app.
fn reflect_plane(
    enabled: &WaterReflection,
    point: &WorldPoint,
    world_cam: &Query<(&GlobalTransform, &Projection, &Camera), With<WorldCamera>>,
) -> Option<(Vec3, Vec3, Projection, f32, UVec2)> {
    if !enabled.0 {
        return None;
    }
    let (gt, proj, cam) = world_cam.iter().next()?;
    if !cam.is_active {
        return None;
    }
    let size = cam.physical_viewport_size()?;
    let eye = gt.translation();
    // The surface under the eye, in the eye's own room, through the same query every other
    // consumer uses — so the mirror agrees with what the player is standing in.
    let wow = benilla_assets::coords::bevy_to_wow(eye);
    let height = point.water_surface_at(Subject::Eye, wow)?;
    // WoW z IS Bevy y (`coords::wow_to_bevy` maps `[x, y, z]` to `(-y, z, -x)`), so the surface
    // height needs no conversion — only the XY the query is asked at does.
    let plane_y = height;
    if eye.y - plane_y < MIN_EYE_HEIGHT {
        // At or under the surface: nothing to mirror, and the mirrored eye would be in the world.
        return None;
    }
    // The mirror: the eye reflected through the plane, looking at the reflected target point. A
    // plane reflection is its own inverse, so reflecting both the eye and a point along the view
    // ray gives the mirrored view direction for free, with no matrix surgery.
    let mirror_point = |p: Vec3| Vec3::new(p.x, 2.0 * plane_y - p.y, p.z);
    let forward = gt.forward();
    let mirror_eye = mirror_point(eye);
    let mirror_look = mirror_point(eye + *forward * 100.0);
    // The mirror's own view matrix, so the plane can be expressed in ITS view space — which is
    // the space Lengyel's construction needs it in.
    let view_from_world = Transform::from_translation(mirror_eye)
        .looking_at(mirror_look, Vec3::Y)
        .to_matrix()
        .inverse();
    // The water plane, pointing UP in world space, so the kept half-space is everything above the
    // water — which from under it is everything the mirror is for.
    let world_plane = Vec4::new(0.0, 1.0, 0.0, -plane_y);
    // A plane transforms by the inverse-transpose of the matrix taking points the other way.
    let view_plane = view_from_world.inverse().transpose() * world_plane;
    let len = view_plane.truncate().length();
    if len < 1e-6 {
        return None;
    }
    let (fov_y, aspect, near) = match proj {
        Projection::Perspective(p) => (p.fov, p.aspect_ratio, p.near),
        // The world view is always perspective; anything else is not a view a mirror makes sense
        // for, and guessing a projection for it would be worse than declining.
        _ => return None,
    };
    let projection = Projection::custom(ObliqueMirror {
        fov_y,
        aspect,
        near,
        far: crate::view::CAM_FAR,
        plane: view_plane / len,
    });
    Some((
        mirror_eye,
        mirror_look,
        projection,
        height,
        UVec2::new(
            (size.x / REFLECT_DIVISOR).max(8),
            (size.y / REFLECT_DIVISOR).max(8),
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reflecting a point through the plane twice is the identity, which is the property the
    /// whole mirror rests on: it is why reflecting the eye AND a point down the view ray yields
    /// the mirrored direction without touching the projection.
    #[test]
    fn mirroring_through_the_plane_is_its_own_inverse() {
        let plane_y = 12.5f32;
        let mirror = |p: Vec3| Vec3::new(p.x, 2.0 * plane_y - p.y, p.z);
        for p in [
            Vec3::new(3.0, 40.0, -7.0),
            Vec3::new(-100.0, 12.5, 0.0),
            Vec3::new(0.0, -5.0, 2.0),
        ] {
            let there = mirror(p);
            assert!((mirror(there) - p).length() < 1e-4, "{p:?} -> {there:?}");
            // A point ON the plane is its own mirror.
            if (p.y - plane_y).abs() < 1e-6 {
                assert!((there - p).length() < 1e-4);
            }
            // The mirrored point is the same distance the other side.
            assert!(((there.y - plane_y) + (p.y - plane_y)).abs() < 1e-4);
        }
    }

    /// The eye's height above the plane decides whether the pass runs at all, and the boundary is
    /// the one place a planar reflection stops meaning anything.
    #[test]
    fn the_pass_stands_down_at_and_under_the_surface() {
        let plane_y = 10.0f32;
        for (eye_y, want) in [
            (10.5, true),
            (10.0 + MIN_EYE_HEIGHT, true),
            (10.0, false),
            (9.0, false),
        ] {
            assert_eq!(
                eye_y - plane_y >= MIN_EYE_HEIGHT,
                want,
                "eye at {eye_y} over a plane at {plane_y}"
            );
        }
    }
}
