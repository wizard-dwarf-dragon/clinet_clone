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

use benilla_assets::{WaterQuality, WaterReflectionImage};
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
    /// The target size this frame's verdict asked for; `size_mirror_target` makes it so.
    pub size: UVec2,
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
/// Built around a finite far plane because the construction needs a frustum to contain, not
/// because anything is clipped at it: [`ObliqueMirror::oblique_row`] scales so that `z >= 0`
/// never bites, and culling keeps the ordinary far plane on its own
/// ([`ObliqueMirror::get_frustum_corners`]).
///
/// What spreads depth across the buffer is the mirrored eye's DISTANCE BELOW THE CLIP PLANE, not
/// a far plane. `z/w = 1 - a * d / depth`, and along one ray `d/depth` moves only by that offset —
/// so a frame taken 26 yd above a lake uses nearly the whole range, and one taken ankle-deep would
/// use almost none of it. [`MIN_EYE_HEIGHT`] is far too small to guard that on its own (0.05 yd);
/// what actually floors it is [`SURFACE_CLEARANCE`], which lifts the clip plane a yard and so puts
/// the mirrored eye at least that far under it however shallowly the player is wading.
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
        if trace_mirror() {
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| {
                let inv = forward.inverse();
                let corner = Vec4::new(
                    if self.plane.x < 0.0 { -1.0 } else { 1.0 },
                    if self.plane.y < 0.0 { -1.0 } else { 1.0 },
                    1.0,
                    1.0,
                );
                let q = inv * corner;
                info!(
                    "mirror proj: fov {:.3} aspect {:.3} near {} far {} plane {:?} C.Q'={:.5} \
                     row2={:?}",
                    self.fov_y,
                    self.aspect,
                    self.near,
                    self.far,
                    self.plane.to_array(),
                    self.plane.dot(q),
                    (forward.row(3) - oblique).to_array(),
                );
            });
        }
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

    /// Lengyel's replacement z row: the plane, scaled so that the clip volume still contains
    /// everything the ordinary frustum held.
    ///
    /// The scale is the whole of the construction and it is where the first build went wrong.
    /// Replacing the near plane with the water plane costs the FAR plane: `z >= 0` stops meaning
    /// "nearer than [`crate::view::CAM_FAR`]" and starts meaning `depth >= a * d`, a plane through
    /// the eye tilted by `a`. Lengyel's own scale sets `a` so that plane passes exactly through
    /// the frustum's far corner — and the sky dome is pinned just inside the far plane, so it
    /// straddles the boundary and gets sliced along its own tessellation. That is the radial
    /// starburst, measured: with the row removed the mirror came back correct, and
    /// `$WOW_MIRROR_TRACE` put `a` at 1.5621 against a frustum whose own supremum is 1/0.6488 =
    /// 1.5413.
    ///
    /// So scale by the SUPREMUM of `d / depth` over the frustum instead, which is the same
    /// quantity with the far plane's own term dropped — the corner taken at infinity rather than
    /// at [`crate::view::CAM_FAR`]. Nothing the frustum keeps is ever cut by `z >= 0` again; the
    /// far plane stops clipping entirely, which costs nothing, because culling still fits the
    /// ordinary frustum ([`Self::get_frustum_corners`]) and the depth spread along a ray comes
    /// from the eye's height over the water, not from a far plane (see [`Self::matrix`]).
    fn oblique_row(p: Mat4, plane: Vec4) -> Vec4 {
        let Some(sup) = Self::depth_ratio_sup(p, plane) else {
            // Degenerate: the plane keeps no part of the frustum. Leave the row alone rather than
            // divide by nothing and hand the rasterizer a matrix full of infinities;
            // [`reflect_plane`] refuses the frame on the same test, so this is belt and braces.
            return p.row(2);
        };
        plane * (OBLIQUE_FAR_MARGIN / sup)
    }

    /// `sup(d / depth)` over the frustum, with `d` the signed distance to `plane` — or `None`
    /// when the plane keeps nothing, which is a mirror aimed below its own water.
    ///
    /// `d / depth = cx*(x/depth) + cy*(y/depth) - cz + cw/depth`, maximised at the frustum corner
    /// the normal leans toward. `cw` is the eye's own signed distance to the plane and is always
    /// NEGATIVE here (the mirrored eye is under the water by construction; [`reflect_plane`]
    /// refuses otherwise), so dropping its term can only raise the supremum — which is the safe
    /// direction, and is what takes the corner to infinity.
    fn depth_ratio_sup(p: Mat4, plane: Vec4) -> Option<f32> {
        // The frustum's half-extents per unit depth, read back off the projection: row 0 holds
        // `cot(fov/2)/aspect` and row 1 `cot(fov/2)`.
        let half_w = 1.0 / p.row(0).x;
        let half_h = 1.0 / p.row(1).y;
        let sup = plane.x.abs() * half_w + plane.y.abs() * half_h - plane.z;
        (sup > 1e-4).then_some(sup)
    }
}

impl ObliqueMirror {
    /// Does the kept half-space reach the frustum at all?
    ///
    /// It does not when the mirror is aimed steeply DOWN — the real eye craned up past about 22°
    /// over this frustum — and then [`Self::oblique_row`]'s scale goes through zero and comes out
    /// negative, which inverts depth and renders the world inside out. A mirror aimed below its
    /// own water has nothing to show anyway: the frame it would reflect holds no water.
    fn keeps_anything(&self) -> bool {
        let p = Mat4::perspective_rh(self.fov_y, self.aspect, self.near, self.far);
        Self::depth_ratio_sup(p, self.plane).is_some()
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

/// The `waterQuality` tier the planar mirror lights up at.
///
/// Its own rung above High rather than part of it, because unlike the rest of `waterQuality` it
/// is not free: it is a SECOND SCENE DRAW, and this renderer is bound on the main thread. It
/// measures at +0.49 ms on a Lake Everstill frame (2.87 → 3.36 mean over 600 frames) and inside
/// the noise on the Stormwind canal, so it is a rung a player opts into, and the `Ultra` preset
/// is where it is opted into by name.
pub const MIRROR_TIER: u8 = 3;

/// How far ABOVE the water the clip plane is lifted, in yards.
///
/// Without it the surface lies exactly ON its own clip plane, and that is fatal rather than
/// merely untidy. The oblique row makes depth mean "distance above the plane", so a fragment at
/// `d = 0` reads `z/w = 1` — the nearest value reverse-Z has — and beats every other surface in
/// the frame. The mesh is wave-displaced, so its triangles straddle the plane instead of lying in
/// it: each one is clipped to a sliver that keeps the winning depth, and the mirror comes back a
/// fan of them radiating across the whole view. That is the starburst this lane carried for two
/// sessions, measured at last by dumping the mirror's own target (`$WOW_MIRROR_DUMP`) — with the
/// plane lifted, the same frame renders the sky, the far ridge and the near cliff correctly.
///
/// A yard, because the mesh rides up to 0.34 yd of swell above the heightfield
/// (`liquid::waves`) and the probed height answers for the surface under the EYE rather than
/// under each fragment, which `enhanced_water.wgsl` already puts at up to a yard. Over-lifting
/// costs a band of shoreline within a yard of the waterline, which a half-res rippled reflection
/// could not show anyway; under-lifting costs the entire frame.
const SURFACE_CLEARANCE: f32 = 1.0;

/// How much slack the oblique far plane keeps beyond the frustum it has to contain.
///
/// 1.0 is Lengyel's own scale and sits exactly ON the frustum's far corner, where float error
/// decides each vertex; the sky dome lives there. Two percent is enough to put the boundary
/// outside the frustum and costs two percent of the depth range, which this projection has in
/// abundance (see [`ObliqueMirror::oblique_row`]).
const OBLIQUE_FAR_MARGIN: f32 = 0.98;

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
        app.init_resource::<WaterReflectionImage>()
            .init_resource::<MirrorState>();
        app
            // [`crate::billboard::BillboardPlace`]: `PostUpdate`, after transform propagation and
            // before visibility is checked — the same seat `skybox::follow_camera` takes, and for
            // the same two reasons. It reads the world camera's `GlobalTransform` AFTER the frame
            // settled it rather than a frame late, and the mirror camera it places is culled this
            // frame rather than next.
            //
            // Not `Update`, which is where this lane sat while it was a dev lever and where it
            // could not be registered at all: `&mut Transform` on a camera is shared with every
            // system that moves anything, and merely declaring it put 59 undeclared orders into
            // `Update` and tripped the schedule ratchet. (The comment that stood here blamed
            // `ResMut<Assets<Image>>`; the ambiguity dump says otherwise — it was the transform,
            // and dropping the asset handle changed the count by zero.)
            .add_systems(
                PostUpdate,
                drive_mirror
                    .in_set(crate::billboard::BillboardPlace)
                    // Not merely an early return: the system must not RUN while the tier is off.
                    // Measured — with it running and returning on the first line, a Stormwind
                    // canal frame moved 0.75% of its pixels by up to 96/255 against the same
                    // build with the lane switched off, and the lake moved not at all. Nothing
                    // was drawn differently; holding `&mut Camera` and `&mut GlobalTransform`
                    // for a frame is enough to change which of the schedule's undeclared orders
                    // the executor picks, and the canal's clustered lamp light reads the
                    // difference. A setting someone has turned OFF does not get to move the
                    // frame, so the condition gates the whole system.
                    //
                    // `|| a camera still exists` so the frame the tier goes BACK to High still
                    // runs once, to despawn it.
                    .run_if(mirror_wanted)
                    // `UpdateFrusta` builds the frustum this camera culls against, and it READS
                    // the mirror camera, where the twenty-odd other pairs the ambiguity dump
                    // reports read other entities' `GlobalTransform` and can never see this one.
                    // Undeclared it would cull the reflection against LAST frame's pose, which on
                    // a moving camera pops at the edges of the mirror.
                    //
                    // `SimulationLightSystems::UpdateDirectionalLightCascades` reads it too — it
                    // fits the sun's cascades to every active camera — and is deliberately NOT
                    // declared. Measured: adding that one order moved 0.75% of a Stormwind canal
                    // frame by up to 96/255 WITH THE LANE SWITCHED OFF, because pulling the
                    // cascade fit later re-resolves undeclared orders the canal's clustered lamp
                    // light reads. A setting nobody turned on does not get to move the frame, and
                    // the thing bought by declaring it is a mirror whose shadow cascades are fitted
                    // to this frame's pose rather than the previous one — in a half-res reflection,
                    // read through a rippled normal, under an SSR march that paints over it.
                    .before(bevy::camera::visibility::VisibilitySystems::UpdateFrusta),
            );
    }
}

/// Spawn the mirror camera, the frame the tier first asks for one.
///
/// On demand, never dormant. An inactive camera is NOT free: it is still an entity with a
/// `Camera`, and every system that reaches for cameras without a `WorldCamera` filter starts
/// seeing two. Measured — leaving it spawned but inactive moved 10.1% of a lake frame with the
/// pass switched off, which is exactly the cost a setting someone turned OFF must not have. So
/// the entity's existence tracks the setting, and [`drive_mirror`] is the one system that runs
/// either way, early-returning in the frames there is no camera to place.
fn spawn_mirror_camera(commands: &mut Commands, target: &WaterReflectionImage) {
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
        Entity,
        &'static mut Camera,
        &'static mut GlobalTransform,
        &'static mut Projection,
    ),
    (With<WaterMirrorCamera>, Without<WorldCamera>),
>;

/// Size the reflection target to what this frame's verdict asked for.
///
/// A plain function rather than a system, called from `scene_depth`'s own `Last` pass, which
/// already holds the image assets and this frame's [`MirrorState`] — so the resize costs no new
/// system and no new undeclared order. `Last` is also where the sibling depth and colour copies
/// are sized, and for the same reason: camera sizes are final by then.
///
/// Reads through `get` FIRST and reaches for `get_mut` only when the size really moved: `get_mut`
/// marks the asset modified whether or not anything is written, and an image marked modified
/// every frame is re-created on the GPU every frame — which hands the camera one texture and the
/// water material another.
pub(super) fn size_mirror_target(
    state: &MirrorState,
    target: &WaterReflectionImage,
    images: &mut Assets<Image>,
) {
    if !state.active {
        return;
    }
    let stale = images.get(&target.0).is_none_or(|image| {
        image.texture_descriptor.size.width != state.size.x
            || image.texture_descriptor.size.height != state.size.y
    });
    if stale {
        if let Some(image) = images.get_mut(&target.0) {
            image.resize(state.size.to_extents());
        }
    }
}

/// Does [`drive_mirror`] have anything to do this frame? See its registration for why this is a
/// run condition and not a first line.
fn mirror_wanted(quality: Res<WaterQuality>, cameras: Query<(), With<WaterMirrorCamera>>) -> bool {
    quality.0 >= MIRROR_TIER || !cameras.is_empty()
}

/// Mirror the eye about the plane, or stand the pass down.
#[allow(clippy::too_many_arguments)]
fn drive_mirror(
    mut commands: Commands,
    quality: Res<WaterQuality>,
    target: Res<WaterReflectionImage>,
    point: WorldPoint,
    world_cam: Query<(&GlobalTransform, &Projection, &Camera), With<WorldCamera>>,
    mut mirror: MirrorQuery,
    mut state: ResMut<MirrorState>,
    mut live: Local<bool>,
) {
    // The setting, live: `waterQuality` is a dropdown a player can move mid-frame, so the camera
    // follows it here rather than at `Startup`. See [`spawn_mirror_camera`] for why it is the
    // ENTITY that tracks the setting and not a flag on a camera that always exists.
    let wanted = quality.0 >= MIRROR_TIER;
    let Ok((entity, mut cam, mut gt, mut proj)) = mirror.single_mut() else {
        if wanted {
            spawn_mirror_camera(&mut commands, &target);
        }
        return;
    };
    if !wanted {
        commands.entity(entity).despawn();
        *live = false;
        if state.active {
            *state = MirrorState::default();
        }
        return;
    }
    let verdict = reflect_plane(&point, &world_cam);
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
                    "mirror: OFF — waterQuality={} cams={} (no plane under the eye, or the eye \
                     is at or under it)",
                    quality.0,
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
    let next = MirrorState {
        active: true,
        plane: height,
        size,
    };
    if *state != next {
        *state = next;
    }
    // The GLOBAL transform only, never the local one. Propagation has already run this frame
    // (see [`WaterReflectPlugin::build`]), so the global write is the one that renders — the move
    // `skybox::follow_camera` makes — and leaving the local `Transform` untouched keeps it out of
    // the access this system declares. That is worth real care here: `&mut Transform` in
    // `PostUpdate` is shared with everything that places anything, and declaring it costs the
    // schedule ratchet a dozen undeclared orders for a component nothing else on THIS entity
    // reads. The camera has no children, so nothing propagates from the stale local.
    *gt = GlobalTransform::from(Transform::from_translation(eye).looking_at(look, Vec3::Y));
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
    point: &WorldPoint,
    world_cam: &Query<(&GlobalTransform, &Projection, &Camera), With<WorldCamera>>,
) -> Option<(Vec3, Vec3, Projection, f32, UVec2)> {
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
    // Lift the clip plane clear of the surface it was measured from: see [`SURFACE_CLEARANCE`].
    let view_plane = view_plane - Vec4::new(0.0, 0.0, 0.0, SURFACE_CLEARANCE * len);
    let mirror = ObliqueMirror {
        fov_y,
        aspect,
        near,
        far: crate::view::CAM_FAR,
        plane: view_plane / len,
    };
    if !mirror.keeps_anything() {
        return None;
    }
    let projection = Projection::custom(mirror);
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
