//! **Whether any water on the screen can show the sky floor**, the reflection's answer where no
//! tier has a better one (`liquid.wgsl`'s `w_floor`): the floor's share of a pixel is
//! `(1 − w_p)(1 − w_m)`, the probe's and the mirrors' weights left over. Its sky cube
//! (`water_compute`'s first dispatch) and its occlusion (the depth pyramids, the plane pass, the
//! fragment's march) are worth building only where that share can be above zero.
//!
//! Each liquid surface is summarised once ([`SurfaceTiers`], made where its mesh is built:
//! `benilla_world::liquid::tiers`) as patches about a liquid cell wide:
//! the triangles the mirrors serve whole (every vertex's mirror weight 1, the facet flat enough
//! for full trust) apart from the others, with the probe spots those read and whether any has
//! neither tier. Each frame ([`drive_floor_readers`]) a patch of a visible surface leaves the floor
//! no share when it lies outside the world camera's frustum or under the eye, when its mirror water
//! lies within an elected plane's full-trust tolerance, or when every spot it reads has a captured
//! cube at full reach. A surface whose whole mirror water and every spot are served that way is
//! passed without a look at its patches, so a sea of chunks costs one test each. Anything else, a
//! surface not summarised yet or a debug view, counts as floor on screen; so does, under the
//! grading, any visible surface with water below the eye, since every fragment the eye is above
//! marches then (`floor_occlusion_wanted`), whatever its tiers. The grade itself no longer reads
//! the verdict (it pivots on world sources only); the glints' open sky (`wg_glint_open`) does.
//!
//! The answer, [`FloorOnScreen`], has two parts. `sky` builds the cube: every stylised fragment
//! reads it for the floor's share, occluded or not, a WMO interior pool's too. `occluded`, the same
//! water outside WMO interiors with the occlusion on, arms the pyramids' reduce chain and the plane
//! pass, and the render world writes it into the look's `quality.y` lane
//! (`reflect::upload_reflect`): on a frame it is off the fragment does not march either, so the
//! floor is never occluded from a pyramid this frame did not build.

use std::time::{Duration, Instant};

use benilla_assets::materials::LiquidMaterial;
use benilla_world::liquid::tiers::{LiquidTierGeometry, Patch, SurfaceTiers};
use benilla_world::liquid::{LiquidSurface, MIRROR2_LANES, PROBE_LANES, PROBE_SLOT_MAX};
use benilla_world::terrain_stream::ViewFocus;
use bevy::camera::primitives::Frustum;
use bevy::camera::visibility::ViewVisibility;
use bevy::math::Affine3A;
use bevy::pbr::MeshMaterial3d;
use bevy::prelude::*;
use bevy::render::extract_resource::ExtractResource;
use bevy::render::extract_resource::ExtractResourcePlugin;

use super::hiz::WaterHizConsumers;
use super::look::WaterLook;
use super::reflect::{WaterReflectData, PLANE_TOLERANCE};
use super::world_view::WaterScreenRect;
use crate::dev_state::DebugState;
use crate::view::WorldCamera;

/// A probe slot's reach, or the probe tier's gate, at least this counts as full: the floor's share
/// `(1 − w_p)·F` then stays under `liquid.wgsl`'s 1/1024 at any reflectance F up to 1.
const FULL: f32 = 1.0 - 1.0e-4;

/// Wall clock a paced frame gives [`summarise_surfaces`] (about 30 ns a triangle).
const SUMMARY_BUDGET: Duration = Duration::from_millis(1);

/// Summarise every WMO pool that has no summary yet, or whose placement moved, from the lanes
/// its root kept ([`LiquidTierGeometry`]). An ADT surface spawns with its summary, made on its
/// build task. After the water's rectangle, so after visibility and every `GlobalTransform`
/// writer it follows: a WMO pool's placement is its world one.
///
/// Paced (a settled view) the new surfaces are spread over frames, [`SUMMARY_BUDGET`] each: a
/// city's pools land together. A surface that waits counts as floor on screen. Unpaced, the
/// cover absorbs them all.
/// `RUST_LOG=benilla_water::floor_share=debug` logs each frame's count.
#[allow(clippy::type_complexity)]
fn summarise_surfaces(
    mut commands: Commands,
    surfaces: Query<
        (
            Entity,
            &LiquidTierGeometry,
            &GlobalTransform,
            Option<&SurfaceTiers>,
        ),
        (
            With<LiquidSurface>,
            Or<(Without<SurfaceTiers>, Changed<GlobalTransform>)>,
        ),
    >,
    focus: Option<Res<ViewFocus>>,
) {
    let deadline = focus
        .is_some_and(|f| f.paced())
        .then(|| Instant::now() + SUMMARY_BUDGET);
    let mut spent = false;
    let mut n = 0;
    for (entity, geometry, transform, summary) in &surfaces {
        if summary.is_some_and(|s| s.placed == *transform) {
            continue;
        }
        // Only a new surface waits: a moved one's filter does not ask again.
        if spent && summary.is_none() {
            continue;
        }
        commands.entity(entity).insert(geometry.0.tiers(transform));
        n += 1;
        spent = deadline.is_some_and(|d| Instant::now() >= d);
    }
    if n > 0 {
        debug!("water: summarised {n} liquid surfaces");
    }
}

/// Whether any water on the world view's screen this frame can show the sky floor, under the
/// stylised look; extracted.
#[derive(Resource, Clone, Copy, Default, PartialEq, Eq, Debug, ExtractResource)]
pub(crate) struct FloorOnScreen {
    /// Some water's floor share can be above zero: every stylised fragment over such water reads
    /// the sky floor's cube, occluded or not, a WMO interior pool's included.
    pub(crate) sky: bool,
    /// And the floor is occluded there: the occlusion on, the water not a WMO interior pool's
    /// (`floor_occlusion_wanted`). It arms the pyramids' reduce chain, the plane pass and the
    /// fragment's march.
    pub(crate) occluded: bool,
}

impl FloorOnScreen {
    /// From the look (`shown`: stylised, water on screen), the occlusion knob, whether a debug view
    /// wants the floor wherever water is, whether any visible water, and any visible water outside
    /// a WMO interior, leaves the floor a share or is graded from above.
    fn decide(shown: bool, occlusion: bool, forced: bool, any: bool, exterior: bool) -> Self {
        Self {
            sky: shown && (forced || any),
            occluded: shown && occlusion && (forced || exterior),
        }
    }
}

/// The reflection tiers this frame, as the block's lanes hold them: the elected mirror planes,
/// and the probe spots whose cubes are in at full reach.
#[derive(Debug)]
struct Tiers {
    /// Each active mirror's plane height.
    planes: [Option<f32>; 2],
    /// Whether the probe tier is live (`probe_cfg.x`) with no slot forced on every fragment.
    probe_live: bool,
    /// The spots a full cube serves, sorted.
    full_spots: Vec<u16>,
}

impl Tiers {
    fn from_lanes(data: &[f32]) -> Self {
        let plane = |at: usize| (data[at + 1] >= 1.0).then_some(data[at]);
        let slot = |k: usize| &data[PROBE_LANES.start + 16 * k..][..16];
        // A spot is full when a slot holds it at full reach and no slot holds it at less: the
        // shader's strength sums the taps' reach times share, so a spot short of full reach, or
        // with no cube, leaves the floor its share.
        let mut full = Vec::new();
        let mut short = Vec::new();
        for k in 0..PROBE_SLOT_MAX {
            let s = slot(k);
            let (reach, mix, id) = (s[3], s[7], s[12]);
            if id < 0.0 || reach <= 0.0 {
                continue;
            }
            let id = id.round() as u16;
            if reach >= FULL && mix > 0.0 {
                full.push(id);
            } else {
                short.push(id);
            }
        }
        full.retain(|id| !short.contains(id));
        full.sort_unstable();
        full.dedup();
        Self {
            planes: [plane(0), plane(MIRROR2_LANES.start)],
            probe_live: data[32] >= FULL && data[36] < 0.0,
            full_spots: full,
        }
    }

    /// Whether an elected plane serves mirror water from `lo` to `hi` at full trust.
    fn mirrored(&self, lo: f32, hi: f32) -> bool {
        self.planes
            .iter()
            .flatten()
            .any(|p| lo >= p - PLANE_TOLERANCE && hi <= p + PLANE_TOLERANCE)
    }

    /// Whether full cubes serve every spot of `spots`, none of it bare.
    fn probed(&self, spots: &[u16], bare: bool) -> bool {
        !bare
            && (spots.is_empty()
                || (self.probe_live
                    && spots
                        .iter()
                        .all(|s| self.full_spots.binary_search(s).is_ok())))
    }

    /// Whether these tiers leave the floor no share of a patch seen from `eye_y`; `in_view` says
    /// whether a world box meets the world camera's frustum, asked only of a patch the tiers do
    /// not serve.
    fn serve(&self, patch: &Patch, eye_y: f32, in_view: &impl Fn(Vec3, Vec3) -> bool) -> bool {
        let served = if patch.mirror {
            self.mirrored(patch.min.y, patch.max.y)
        } else {
            self.probed(&patch.spots, patch.bare)
        };
        served || eye_y <= patch.min.y || !in_view(patch.min, patch.max)
    }

    /// The first patch of `surface` these tiers leave the floor a share of, seen from `eye_y`:
    /// none, without a look at the patches, where the tiers serve the whole surface.
    fn floor_patch<'a>(
        &self,
        surface: &'a SurfaceTiers,
        eye_y: f32,
        in_view: &impl Fn(Vec3, Vec3) -> bool,
    ) -> Option<&'a Patch> {
        let whole = eye_y <= surface.low
            || (surface.mirror.is_none_or(|(lo, hi)| self.mirrored(lo, hi))
                && self.probed(&surface.spots, surface.bare));
        if whole {
            return None;
        }
        surface
            .patches
            .iter()
            .find(|p| !self.serve(p, eye_y, in_view))
    }
}

/// A visible surface the tiers leave the floor a share of, and the patch (`None` while the surface
/// has no summary).
type FloorAt<'a, T> = Option<(T, Option<&'a Patch>)>;

/// Of the visible water `surfaces` (each with its summary, `None` while it has none, and whether
/// it is a WMO interior pool), the first with a patch that can show the sky floor, seen from
/// `eye_y` under `tiers`, and the first such outside a WMO interior, each with that patch. Under
/// the grading (`graded`) every fragment the eye is above marches the floor (the glints' gate
/// reads its verdict), so any surface with water below the eye counts, with no patch named.
fn floor_surfaces<'a, T: Copy>(
    tiers: &Tiers,
    eye_y: f32,
    in_view: &impl Fn(Vec3, Vec3) -> bool,
    graded: bool,
    surfaces: impl Iterator<Item = (T, Option<&'a SurfaceTiers>, bool)>,
) -> (FloorAt<'a, T>, FloorAt<'a, T>) {
    let mut any = None;
    for (t, summary, interior) in surfaces {
        let found = match summary {
            None => (t, None),
            Some(summary) => match tiers.floor_patch(summary, eye_y, in_view) {
                Some(patch) => (t, Some(patch)),
                None if graded && eye_y > summary.low => (t, None),
                None => continue,
            },
        };
        any = any.or(Some(found));
        if !interior {
            return (any, Some(found));
        }
    }
    (any, None)
}

/// Which readers want the depth pyramids: the floor occlusion while the floor is on screen.
fn pyramid_readers(floor: bool) -> WaterHizConsumers {
    WaterHizConsumers(if floor {
        WaterHizConsumers::FLOOR_OCCLUSION
    } else {
        0
    })
}

/// Each frame, after the water's rectangle and the reflection block: whether any water on screen
/// can show the sky floor and whether it is occluded there ([`FloorOnScreen`]), and so which
/// readers want the depth pyramids ([`WaterHizConsumers`]). A debug view wants the floor wherever
/// water is on screen; the grading, whose pivot reads the floor's verdict and `rho_c` on every
/// fragment the eye is above, wherever visible water lies below the eye. `RUST_LOG=benilla_water::floor_share=debug` logs each change.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn drive_floor_readers(
    look: Res<WaterLook>,
    dev: Res<DebugState>,
    rect: Res<WaterScreenRect>,
    data: Res<WaterReflectData>,
    eye: Query<(&GlobalTransform, &Frustum), With<WorldCamera>>,
    surfaces: Query<
        (
            Entity,
            &ViewVisibility,
            Option<&SurfaceTiers>,
            &MeshMaterial3d<LiquidMaterial>,
        ),
        With<LiquidSurface>,
    >,
    materials: Res<Assets<LiquidMaterial>>,
    mut floor: ResMut<FloorOnScreen>,
    mut consumers: ResMut<WaterHizConsumers>,
) {
    let shown = rect.visible;
    // A debug view wants the floor wherever water is; the grading wherever the eye is above it.
    let forced = dev.water.view != 0;
    let graded = look.grade_strength > 0.0;
    let tiers = Tiers::from_lanes(&data.0);
    let (any, exterior) = (shown && !forced)
        .then(|| {
            let (eye, frustum) = eye.single().ok()?;
            let eye_y = eye.translation().y;
            let in_view = |min: Vec3, max: Vec3| {
                <active_renderer::ActiveRenderer as ::renderer::Renderer>::frustum_intersects_obb(
                    frustum,
                    &renderer_feeder::RendererFeeder::aabb_from_min_max(min, max),
                    &Affine3A::IDENTITY,
                    true,
                    true,
                )
            };
            // Magma and slime draw no reflection. A WMO interior pool reads the floor's cube
            // but its floor is never occluded (`floor_occlusion_wanted`).
            let water: Vec<_> = surfaces
                .iter()
                .filter_map(|(entity, seen, summary, material)| {
                    let m = materials.get(&material.0)?;
                    (<active_renderer::ActiveRenderer as ::renderer::Renderer>::view_visibility_get(
                        *seen,
                    ) && m.extension.kind.x <= 0.5)
                        .then_some((entity, summary, m.extension.path.x >= 1.5))
                })
                .collect();
            Some(floor_surfaces(
                &tiers,
                eye_y,
                &in_view,
                graded,
                water.iter().copied(),
            ))
        })
        .flatten()
        .unwrap_or_default();
    let on = FloorOnScreen::decide(
        shown,
        look.floor_occlusion,
        forced,
        any.is_some(),
        exterior.is_some(),
    );
    if floor.set_if_neq(on) {
        match exterior.or(any) {
            Some((entity, patch)) => {
                debug!("water: the sky floor {on:?} at {entity} {patch:?}, under {tiers:?}")
            }
            None => debug!("water: the sky floor {on:?}"),
        }
    }
    consumers.set_if_neq(pyramid_readers(on.occluded));
}

pub(super) fn register(app: &mut App) {
    app.init_resource::<FloorOnScreen>()
        .add_plugins(ExtractResourcePlugin::<FloorOnScreen>::default())
        .add_systems(
            PostUpdate,
            (
                summarise_surfaces.after(super::world_view::water_screen_rect),
                drive_floor_readers
                    .after(summarise_surfaces)
                    .after(super::reflect::drive_reflection),
            ),
        );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The lanes as `drive_reflection` writes them: a plane at 10 in the first mirror, the probe
    /// live, slot 0 holding spot 7 at full reach and slot 1 spot 9 still fading in.
    fn lanes() -> Vec<f32> {
        let mut d = vec![0.0; MIRROR2_LANES.end + 4];
        d[0] = 10.0;
        d[1] = 1.0;
        d[32] = 1.0;
        d[36] = -1.0;
        for k in 0..PROBE_SLOT_MAX {
            d[PROBE_LANES.start + 16 * k + 12] = -1.0;
        }
        let slot = |d: &mut Vec<f32>, k: usize, reach: f32, id: f32| {
            let s = PROBE_LANES.start + 16 * k;
            d[s + 3] = reach;
            d[s + 7] = 1.0;
            d[s + 12] = id;
        };
        slot(&mut d, 0, 1.0, 7.0);
        slot(&mut d, 1, 0.5, 9.0);
        d
    }

    /// A patch at heights `lo..hi`.
    fn patch(lo: f32, hi: f32, mirror: bool, spots: Vec<u16>, bare: bool) -> Patch {
        Patch {
            min: Vec3::new(0.0, lo, 0.0),
            max: Vec3::new(4.0, hi, 4.0),
            mirror,
            spots,
            bare,
        }
    }

    #[test]
    fn the_tiers_serve_what_their_lanes_cover() {
        let tiers = Tiers::from_lanes(&lanes());
        assert_eq!(tiers.planes, [Some(10.0), None]);
        assert_eq!(tiers.full_spots, vec![7]);
        let seen = |_: Vec3, _: Vec3| true;
        let serve = |p: &Patch| tiers.serve(p, 30.0, &seen);
        assert!(serve(&patch(9.5, 10.5, true, vec![], false)));
        assert!(
            serve(&patch(0.5, 1.0, true, vec![], false)),
            "within the tolerance"
        );
        assert!(!serve(&patch(-5.0, -1.0, true, vec![], false)), "past it");
        assert!(serve(&patch(3.0, 3.0, false, vec![7], false)));
        assert!(
            !serve(&patch(3.0, 3.0, false, vec![7, 9], false)),
            "9 is fading in"
        );
        assert!(
            !serve(&patch(3.0, 3.0, false, vec![4], false)),
            "no cube for 4"
        );
        let bare = patch(3.0, 3.0, false, vec![], true);
        assert!(!serve(&bare));
        assert!(tiers.serve(&bare, 2.0, &seen), "seen from under it");
        assert!(
            tiers.serve(&bare, 30.0, &|_, _| false),
            "outside the frustum"
        );
        // The probe off: its spots go unserved; a second, fading slot of a full spot spoils it.
        let mut off = lanes();
        off[32] = 0.0;
        assert!(!Tiers::from_lanes(&off).serve(
            &patch(3.0, 3.0, false, vec![7], false),
            30.0,
            &seen
        ));
        let mut twin = lanes();
        let s = PROBE_LANES.start + 16 * 2;
        twin[s + 3] = 0.3;
        twin[s + 7] = 1.0;
        twin[s + 12] = 7.0;
        assert!(Tiers::from_lanes(&twin).full_spots.is_empty());
    }

    /// One patch the tiers leave the floor a share of is enough, and a surface not summarised
    /// yet counts as one.
    #[test]
    fn one_patch_with_floor_is_floor_on_screen() {
        let tiers = Tiers::from_lanes(&lanes());
        let summary = |patches: Vec<Patch>| {
            let mut s = SurfaceTiers {
                low: f32::INFINITY,
                ..default()
            };
            for p in &patches {
                s.low = s.low.min(p.min.y);
                s.bare |= p.bare;
                s.spots.extend(&p.spots);
                if p.mirror {
                    let (lo, hi) = s.mirror.unwrap_or((f32::INFINITY, f32::NEG_INFINITY));
                    s.mirror = Some((lo.min(p.min.y), hi.max(p.max.y)));
                }
            }
            s.patches = patches;
            s
        };
        let served = summary(vec![patch(10.0, 10.0, true, vec![], false)]);
        let bare = summary(vec![
            patch(10.0, 10.0, true, vec![], false),
            patch(3.0, 3.0, false, vec![], true),
        ]);
        let seen = |_: Vec3, _: Vec3| true;
        let first = |s: Vec<Option<&SurfaceTiers>>| {
            let s = s.into_iter().enumerate().map(|(i, s)| (i, s, false));
            let (any, exterior) = floor_surfaces(&tiers, 30.0, &seen, false, s);
            assert_eq!(any.map(|(i, _)| i), exterior.map(|(i, _)| i));
            any.map(|(i, p)| (i, p.is_some()))
        };
        assert_eq!(first(vec![Some(&served), Some(&served)]), None);
        assert_eq!(first(vec![Some(&served), Some(&bare)]), Some((1, true)));
        assert_eq!(first(vec![Some(&served), None]), Some((1, false)));
        assert_eq!(first(vec![]), None);
        // A patch with no cube, outside the frustum: its surface, served whole by nothing, is
        // served patch by patch.
        let probe = summary(vec![
            patch(10.0, 10.0, true, vec![], false),
            patch(3.0, 3.0, false, vec![4], false),
        ]);
        assert!(tiers.floor_patch(&probe, 30.0, &seen).is_some());
        let away = |min: Vec3, _: Vec3| min.y > 5.0;
        assert_eq!(tiers.floor_patch(&probe, 30.0, &away), None);
    }

    /// A WMO interior pool reads the floor's cube but is never occluded: an interior with floor
    /// is sky without occlusion, and the walk goes on to an exterior one.
    #[test]
    fn an_interior_pool_is_sky_without_occlusion() {
        let tiers = Tiers::from_lanes(&lanes());
        let bare = SurfaceTiers {
            low: 3.0,
            spots: vec![],
            bare: true,
            patches: vec![patch(3.0, 3.0, false, vec![], true)],
            ..default()
        };
        let served = SurfaceTiers {
            low: 10.0,
            mirror: Some((10.0, 10.0)),
            patches: vec![patch(10.0, 10.0, true, vec![], false)],
            ..default()
        };
        let seen = |_: Vec3, _: Vec3| true;
        let walk = |s: Vec<(&SurfaceTiers, bool)>| {
            let s = s.into_iter().enumerate().map(|(i, (t, x))| (i, Some(t), x));
            let (any, exterior) = floor_surfaces(&tiers, 30.0, &seen, false, s);
            (any.map(|(i, _)| i), exterior.map(|(i, _)| i))
        };
        assert_eq!(walk(vec![(&served, false), (&bare, true)]), (Some(1), None));
        assert_eq!(
            walk(vec![(&bare, true), (&served, false), (&bare, false)]),
            (Some(0), Some(2))
        );
        assert_eq!(walk(vec![(&bare, true), (&served, true)]), (Some(0), None));
        assert_eq!(walk(vec![(&served, true)]), (None, None));
        // An interior-only frame: the cube is built, nothing is occluded.
        let interior = FloorOnScreen::decide(true, true, false, true, false);
        assert_eq!(
            interior,
            FloorOnScreen {
                sky: true,
                occluded: false,
            }
        );
    }

    /// Under the grading every fragment the eye is above reads the floor's verdict, so a surface
    /// the tiers serve whole still counts while its water lies below the eye, and only then; an
    /// interior pool counts for the cube alone.
    #[test]
    fn the_grading_wants_the_floor_where_the_eye_is_above_water() {
        let tiers = Tiers::from_lanes(&lanes());
        let served = SurfaceTiers {
            low: 10.0,
            mirror: Some((10.0, 10.0)),
            patches: vec![patch(10.0, 10.0, true, vec![], false)],
            ..default()
        };
        let seen = |_: Vec3, _: Vec3| true;
        let walk = |eye_y: f32, graded: bool, s: Vec<(&SurfaceTiers, bool)>| {
            let s = s.into_iter().enumerate().map(|(i, (t, x))| (i, Some(t), x));
            let (any, exterior) = floor_surfaces(&tiers, eye_y, &seen, graded, s);
            (any.map(|(i, _)| i), exterior.map(|(i, _)| i))
        };
        assert_eq!(walk(30.0, false, vec![(&served, false)]), (None, None));
        assert_eq!(walk(30.0, true, vec![(&served, false)]), (Some(0), Some(0)));
        assert_eq!(
            walk(5.0, true, vec![(&served, false)]),
            (None, None),
            "under it"
        );
        assert_eq!(
            walk(10.0, true, vec![(&served, false)]),
            (None, None),
            "level with it"
        );
        assert_eq!(
            walk(30.0, true, vec![(&served, true), (&served, false)]),
            (Some(0), Some(1))
        );
        assert_eq!(walk(30.0, true, vec![(&served, true)]), (Some(0), None));
    }

    /// The cube is the floor's whatever the occlusion knob says; the occlusion needs the knob, and
    /// neither runs without the stylised look and water on screen.
    #[test]
    fn the_sky_cube_does_not_wait_for_the_occlusion() {
        let on = |sky, occluded| FloorOnScreen { sky, occluded };
        // (shown, occlusion, forced, any, exterior)
        for (args, want) in [
            ((true, true, false, true, true), on(true, true)),
            ((true, false, false, true, true), on(true, false)),
            ((true, false, true, false, false), on(true, false)),
            ((true, true, true, false, false), on(true, true)),
            ((true, true, false, false, false), FloorOnScreen::default()),
            ((false, true, true, true, true), FloorOnScreen::default()),
        ] {
            let (shown, occlusion, forced, any, exterior) = args;
            assert_eq!(
                FloorOnScreen::decide(shown, occlusion, forced, any, exterior),
                want,
                "{args:?}"
            );
        }
    }

    /// The sky floor's occlusion walks the depth pyramids, so it asks for them while the floor is
    /// on screen; nothing else does.
    #[test]
    fn the_floor_on_screen_asks_for_the_pyramid() {
        assert_eq!(pyramid_readers(true).0, WaterHizConsumers::FLOOR_OCCLUSION);
        assert_eq!(pyramid_readers(false).0, 0);
    }
}
