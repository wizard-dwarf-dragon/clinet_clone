//! Where the near map looks: which body is up, the close-up around the view's subject and the slices
//! of the view its map is split into, sharpest first, and which of them are still true from earlier
//! frames (docs/architecture/l3-sun-shadows.md, rules 1, 2 and 4, and sections 9 and 11).

use bevy::math::Vec3;
use render_records::{CameraView, SkySource};

/// How many slices the near map has: the close-up first, then the view's, near to far.
pub(crate) const SLICES: usize = 1 + VIEW_SLICES;
/// How many slices the view is cut into.
const VIEW_SLICES: usize = 4;
/// Texels along each side of the piece of the view one slice needs, at the highest quality.
pub(crate) const MOST_TEXELS: f32 = 2048.0;
/// How much larger than the view needs a kept slice is, on each side, as a share of what it needs:
/// the camera moves inside it before the slice must be drawn again. Its texel stays the same.
pub(crate) const MARGIN: f32 = 0.125;
/// Texels along each side of a picture: one slice with its margin at the highest quality. A lower
/// quality draws into a corner of it.
pub(crate) const PICTURE_TEXELS: f32 = MOST_TEXELS * (1.0 + MARGIN);
/// The picture's levels: itself, then its pyramid down to a single texel.
pub(crate) const LEVELS: u32 = (PICTURE_TEXELS as u32).ilog2() + 1;
/// How far the body moves before the map is turned to it (radians): about a minute of its path.
/// Turned every frame, the edges of still shadows would crawl.
const TURN: f32 = 8.0e-4;

/// Whose light the map holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(crate) enum Body {
    Sun = 1,
    Moon = 2,
}

/// What the map may cost (the setting `sunShadows`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Quality {
    /// Texels along each side of one slice.
    pub texels: f32,
    /// Samples the edge filter takes.
    pub taps: u32,
}

impl Quality {
    /// From the record's level, 0 the cheapest. There is no level without shadows.
    pub fn of(level: u32) -> Self {
        let (texels, taps) = match level {
            0 => (1024.0, 4),
            1 => (1536.0, 8),
            _ => (MOST_TEXELS, 16),
        };
        Self { texels, taps }
    }
}
/// How the view is cut: 0 is even slices, 1 is each slice the same times longer than the last.
const CUT: f32 = 0.85;

/// One slice: a box around a piece of the view, its third axis pointing at the body.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Slice {
    /// World to slice: two axes across the light, then the one toward the body. The slice's middle
    /// is at zero.
    pub rows: [[f32; 4]; 3],
    /// Half the box's side (yards).
    pub radius: f32,
    /// An object with a smaller radius than this is under a texel, and is not drawn (yards).
    pub smallest: f32,
    /// How far toward the body the depth picture reaches from the slice's middle (yards).
    pub reach: f32,
    /// One texel's side (yards).
    pub texel: f32,
}

impl Slice {
    /// Holds no point and nothing casts into it: the close-up of a view without a subject.
    const EMPTY: Self = Self {
        // Every place in the world is far to the side of it.
        rows: [[0.0, 0.0, 0.0, 1e9], [0.0; 4], [0.0; 4]],
        radius: 1e-3,
        smallest: 0.0,
        reach: 0.0,
        texel: 1e-3,
    };
}

/// The body whose light the map holds and the direction toward it: the higher of the two, while
/// part of its disc is above the horizon.
pub(crate) fn body_up(sun: &SkySource, moon: &SkySource) -> Option<(Body, Vec3)> {
    let (which, body) = if sun.direction[1] >= moon.direction[1] {
        (Body::Sun, sun)
    } else {
        (Body::Moon, moon)
    };
    let lowest = -(body.angular_size * 0.5).to_radians().sin();
    (body.direction[1] > lowest)
        .then(|| Vec3::from_array(body.direction).try_normalize())
        .flatten()
        .map(|toward| (which, toward))
}

/// The direction the map is drawn from: the one it has, until the body has moved on from it.
pub(crate) fn steady(held: Option<(Body, Vec3)>, now: (Body, Vec3)) -> (Body, Vec3) {
    match held {
        Some(h) if h.0 == now.0 && h.1.angle_between(now.1) < TURN => h,
        _ => now,
    }
}

/// The box around everything that stands in the world, the distant mountains with it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Extent {
    low: Vec3,
    high: Vec3,
}

impl Extent {
    /// Around nothing.
    pub const NONE: Self = Self {
        low: Vec3::INFINITY,
        high: Vec3::NEG_INFINITY,
    };

    /// A world four times as wide to each side of a camera as it sees, and as high.
    #[cfg(test)]
    pub fn about(view: &CameraView) -> Self {
        let (middle, half) = (Vec3::from_array(view.position), 4.0 * view.view_distance);
        Self {
            low: middle - half,
            high: middle + half,
        }
    }

    /// The box around all of `things`.
    pub fn around(things: impl Iterator<Item = Region>) -> Self {
        things.fold(Self::NONE, |all, thing| {
            let (low, high) = thing.ends();
            Self {
                low: all.low.min(low),
                high: all.high.max(high),
            }
        })
    }

    /// Whether `thing` lies inside and touches no side, so that it can come and go without the box
    /// changing.
    pub fn holds(&self, thing: &Region) -> bool {
        let (low, high) = thing.ends();
        low.cmpgt(self.low).all() && high.cmplt(self.high).all()
    }

    /// How far `toward` a body the farthest of it may stand from `from` (yards).
    fn reach(&self, from: Vec3, toward: Vec3) -> f32 {
        if self.low.x > self.high.x {
            return 0.0;
        }
        let farthest = Vec3::select(toward.cmpge(Vec3::ZERO), self.high, self.low);
        toward.dot(farthest - from).max(0.0)
    }
}

/// The piece of the world one slice must hold.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Need {
    /// The middle of the smallest ball around the piece.
    pub middle: Vec3,
    pub radius: f32,
    /// One texel's side (yards).
    pub texel: f32,
    /// How far toward the body the picture must reach from the middle (yards).
    pub reach: f32,
}

impl Need {
    /// The slice that holds it, with the margin, its third axis toward the body.
    pub fn slice(&self, toward: Vec3) -> Slice {
        let (right, up) = toward.any_orthonormal_pair();
        // Across the light the slice moves by whole texels, so still shadows keep their edges.
        let place = |axis: Vec3| -axis.as_dvec3().dot(self.middle.as_dvec3());
        let whole = |axis: Vec3| {
            let t = f64::from(self.texel);
            axis.extend(((place(axis) / t).round() * t) as f32)
                .to_array()
        };
        Slice {
            rows: [
                whole(right),
                whole(up),
                toward.extend(place(toward) as f32).to_array(),
            ],
            radius: self.radius * (1.0 + MARGIN),
            smallest: 0.5 * self.texel,
            // Longer than it needs, so that the body's slow move does not outrun it.
            reach: self.reach * (1.0 + MARGIN),
            texel: self.texel,
        }
    }
}

/// What each slice needs, for a camera, each of `texels` texels a side, to catch all of `world` that
/// stands `toward` the body. `None`: the view has no subject, so no close-up.
pub(crate) fn needs(
    view: &CameraView,
    toward: Vec3,
    world: &Extent,
    texels: f32,
) -> [Option<Need>; SLICES] {
    let position = Vec3::from_array(view.position);
    let forward = Vec3::from_array(view.forward);
    let (near, far) = (view.near.max(0.01), view.view_distance.max(1.0));
    let edge = |i: usize| {
        let t = i as f32 / VIEW_SLICES as f32;
        let even = near + (far - near) * t;
        let growing = near * (far / near).powf(t);
        even + (growing - even) * CUT
    };
    // How fast the view widens toward its corners, squared.
    let tall = (view.vertical_fov * 0.5).tan();
    let k = tall * tall * (1.0 + view.aspect * view.aspect);
    let need = |middle, radius| Need {
        middle,
        radius,
        texel: 2.0 * radius / texels,
        reach: world.reach(middle, toward),
    };
    std::array::from_fn(|i| {
        let Some(i) = i.checked_sub(1) else {
            let subject = Vec3::from_array(view.subject);
            return (view.subject_reach > 0.0).then(|| need(subject, view.subject_reach));
        };
        let (a, b) = (edge(i), edge(i + 1));
        // The smallest ball around this piece of the view. A ball keeps its size as the camera
        // turns.
        let (depth, radius) = if k >= (b - a) / (b + a) {
            (b, b * k.sqrt())
        } else {
            let depth = 0.5 * (a + b) * (1.0 + k);
            (depth, ((b - depth).powi(2) + b * b * k).sqrt())
        };
        Some(need(position + forward * depth, radius))
    })
}

/// The slices for a camera and a body, each needing `texels` texels a side.
#[cfg(test)]
pub(crate) fn fit(view: &CameraView, toward: Vec3, world: &Extent, texels: f32) -> [Slice; SLICES] {
    needs(view, toward, world, texels).map(|n| n.map_or(Slice::EMPTY, |n| n.slice(toward)))
}

/// A point's place in a slice: across, along and toward the body from its middle.
fn place(slice: &Slice, p: Vec3) -> Vec3 {
    Vec3::from_array(
        slice
            .rows
            .map(|r| Vec3::new(r[0], r[1], r[2]).dot(p) + r[3]),
    )
}

/// Whether a kept slice still holds what the view needs of it: the same texel, the needed ball
/// inside its box, and the farthest thing toward the body within its reach.
pub(crate) fn covers(slice: &Slice, need: &Need) -> bool {
    let (at, r) = (place(slice, need.middle), need.radius);
    (slice.texel - need.texel).abs() <= 1e-4 * need.texel
        && slice.reach >= at.z + need.reach
        && at.x.abs() + r <= slice.radius
        && at.y.abs() + r <= slice.radius
        && at.z - r >= -slice.radius
}

/// A box in the world that something was added to, moved in or taken from (`picker.wgsl` tests the
/// same box): its middle and its three half sides.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Region {
    pub centre: Vec3,
    pub sides: [Vec3; 3],
    /// How far beyond the box the wind can carry what is in it (yards).
    pub sway: f32,
}

impl Region {
    /// Its lowest and highest corner along the world's own axes.
    fn ends(&self) -> (Vec3, Vec3) {
        let half = self.sides.iter().map(|s| s.abs()).sum::<Vec3>() + self.sway;
        (self.centre - half, self.centre + half)
    }

    /// Whether what is in it shows in a slice's picture: beside the slice, or wholly past it as the
    /// light travels, it does not. Between the slice and the body it does, however far. A texel
    /// wider than `picker.wgsl`'s own test, so that rounding can only draw a slice again.
    pub fn touches(&self, slice: &Slice) -> bool {
        let at = place(slice, self.centre);
        let reach = Vec3::from_array(slice.rows.map(|r| {
            let axis = Vec3::new(r[0], r[1], r[2]);
            self.sides.iter().map(|s| axis.dot(*s).abs()).sum::<f32>() + self.sway
        }));
        let r = slice.radius + slice.texel;
        at.x.abs() <= r + reach.x && at.y.abs() <= r + reach.y && at.z + reach.z >= -r
    }
}

/// A slice as it was last drawn.
#[derive(Clone, Copy, Debug)]
struct Kept {
    slice: Slice,
    body: Body,
    toward: Vec3,
    texels: f32,
}

/// Which slices of the near map are still true, so that only the others are drawn again
/// (l3-sun-shadows.md, section 9).
#[derive(Default)]
pub(crate) struct SliceKeeper {
    kept: [Option<Kept>; SLICES],
}

impl SliceKeeper {
    /// The slices to show this frame, and which to draw again (bit `i` for slice `i`). A slice is
    /// drawn again when the view has left its box, something changed in it, the body or the quality
    /// changed, or the body moved on; that last only one slice a frame, as the slice it would replace
    /// is still true but for the body's slow move.
    pub fn keep(
        &mut self,
        view: &CameraView,
        body: Body,
        toward: Vec3,
        world: &Extent,
        texels: f32,
        changed: &[Region],
    ) -> ([Slice; SLICES], u32) {
        let now = needs(view, toward, world, texels);
        let mut redraw = 0;
        let mut turned = false;
        for (i, kept) in self.kept.iter_mut().enumerate() {
            let Some(need) = &now[i] else {
                *kept = None;
                continue;
            };
            let state = kept.as_ref().map(|k| {
                let true_still = k.body == body
                    && k.texels == texels
                    && covers(&k.slice, need)
                    && !changed.iter().any(|r| r.touches(&k.slice));
                (true_still, true_still && k.toward != toward)
            });
            match state {
                Some((true, false)) => continue,
                Some((true, true)) if turned => continue,
                Some((true, true)) => turned = true,
                _ => {}
            }
            *kept = Some(Kept {
                slice: need.slice(toward),
                body,
                toward,
                texels,
            });
            redraw |= 1 << i;
        }
        (
            self.kept.map(|k| k.map_or(Slice::EMPTY, |k| k.slice)),
            redraw,
        )
    }

    /// Nothing drawn is kept: the next frame draws every slice.
    pub fn forget(&mut self) {
        self.kept = [None; SLICES];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view() -> CameraView {
        CameraView {
            position: [100.0, 20.0, -50.0],
            forward: [0.0, 0.0, -1.0],
            up: [0.0, 1.0, 0.0],
            vertical_fov: 1.0,
            aspect: 16.0 / 9.0,
            picture: [0, 0],
            near: 0.1,
            view_distance: 350.0,
            subject: [102.0, 18.5, -54.0],
            subject_reach: 6.0,
        }
    }

    fn source(y: f32) -> SkySource {
        SkySource {
            direction: [(1.0 - y * y).sqrt(), y, 0.0],
            angular_size: 0.5,
            ..Default::default()
        }
    }

    #[test]
    fn the_map_follows_the_body_that_is_up_until_its_disc_is_gone() {
        let up = |s: f32, m: f32| body_up(&source(s), &source(m)).map(|(_, d)| d.y);
        assert!(up(0.5, -0.5).unwrap() > 0.49);
        assert!(up(-0.5, 0.4).unwrap() > 0.39);
        assert!(up(-0.004, -0.2).is_some(), "the top of the disc shows");
        assert!(up(-0.005, -0.2).is_none(), "the disc is below");
        assert!(body_up(&SkySource::default(), &SkySource::default()).is_none());
    }

    #[test]
    fn every_point_of_the_view_is_inside_a_slice() {
        let v = view();
        let slices = fit(
            &v,
            Vec3::new(0.3, 0.8, 0.2).normalize(),
            &Extent::about(&v),
            1024.0,
        );
        let tall = (v.vertical_fov * 0.5).tan();
        for step in 1..=200 {
            let depth = v.view_distance * step as f32 / 200.0;
            for (x, y) in [(0.0, 0.0), (1.0, 1.0), (-1.0, 1.0), (1.0, -1.0)] {
                let p = Vec3::from_array(v.position)
                    + Vec3::new(x * tall * v.aspect * depth, y * tall * depth, -depth);
                let inside = slices.iter().any(|s| {
                    s.rows.iter().all(|r| {
                        let q = Vec3::new(r[0], r[1], r[2]).dot(p) + r[3];
                        q.abs() <= s.radius * 1.001
                    })
                });
                assert!(inside, "{depth} yards out, corner ({x}, {y})");
            }
        }
        assert!(slices.windows(2).all(|w| w[0].radius < w[1].radius));
    }

    #[test]
    fn a_slice_moves_by_whole_texels_and_turns_only_when_the_body_has_moved() {
        let toward = Vec3::new(0.3, 0.8, 0.2).normalize();
        let mut v = view();
        let a = fit(&v, toward, &Extent::about(&v), 2048.0);
        v.position[0] += 0.37;
        let b = fit(&v, toward, &Extent::about(&v), 2048.0);
        for (a, b) in a.iter().zip(&b) {
            for i in 0..2 {
                let moved = (b.rows[i][3] - a.rows[i][3]) / a.texel;
                assert!((moved - moved.round()).abs() < 0.02, "moved {moved} texels");
            }
        }
        let sun = |angle: f32| (Body::Sun, Vec3::new(angle.sin(), angle.cos(), 0.0));
        let held = sun(0.5);
        assert_eq!(steady(Some(held), sun(0.5004)), held);
        assert_eq!(steady(Some(held), sun(0.51)), sun(0.51));
        let moon = (Body::Moon, held.1);
        assert_eq!(steady(Some(held), moon), moon);
    }

    const ALL: u32 = (1 << SLICES) - 1;

    #[test]
    fn a_still_view_draws_each_slice_once() {
        let (v, toward) = (view(), Vec3::new(0.3, 0.8, 0.2).normalize());
        let mut keeper = SliceKeeper::default();
        let (first, redraw) = keeper.keep(&v, Body::Sun, toward, &Extent::about(&v), 1024.0, &[]);
        assert_eq!(redraw, ALL);
        assert_eq!(first, fit(&v, toward, &Extent::about(&v), 1024.0));
        for _ in 0..3 {
            let (kept, redraw) =
                keeper.keep(&v, Body::Sun, toward, &Extent::about(&v), 1024.0, &[]);
            assert_eq!((kept, redraw), (first, 0));
        }
        keeper.forget();
        assert_eq!(
            keeper
                .keep(&v, Body::Sun, toward, &Extent::about(&v), 1024.0, &[])
                .1,
            ALL
        );
    }

    #[test]
    fn a_moving_view_draws_a_slice_again_only_when_it_leaves_its_box() {
        let toward = Vec3::new(0.3, 0.8, 0.2).normalize();
        let mut v = view();
        let mut keeper = SliceKeeper::default();
        keeper.keep(&v, Body::Sun, toward, &Extent::about(&v), 1024.0, &[]);
        let mut drawn = [0; SLICES];
        // A walk of 30 yards, a tenth of a yard a frame.
        for _ in 0..300 {
            v.position[2] -= 0.1;
            v.subject[2] -= 0.1;
            let (slices, redraw) =
                keeper.keep(&v, Body::Sun, toward, &Extent::about(&v), 1024.0, &[]);
            for (i, n) in drawn.iter_mut().enumerate() {
                *n += (redraw >> i) & 1;
            }
            // Whatever was kept still holds the view.
            for (s, need) in slices
                .iter()
                .zip(needs(&v, toward, &Extent::about(&v), 1024.0))
            {
                assert!(covers(s, &need.expect("a subject")));
            }
        }
        assert!(
            drawn[0] < 300,
            "the nearest slice is kept for some frames: {drawn:?}"
        );
        assert!(
            drawn.windows(2).all(|w| w[0] >= w[1]),
            "far slices last longer: {drawn:?}"
        );
        assert!(drawn[4] <= 2, "{drawn:?}");
    }

    #[test]
    fn the_close_up_is_the_sharpest_and_a_view_without_a_subject_has_none() {
        let toward = Vec3::new(0.3, 0.8, 0.2).normalize();
        let mut v = view();
        let subject = Vec3::from_array(v.subject);
        let close = fit(&v, toward, &Extent::about(&v), 1536.0)[0];
        assert!(close.texel < 0.3 / 36.0, "{} yards a texel", close.texel);
        // The whole of the ball around the subject is in it, whichever way the camera looks.
        for off in [Vec3::X, Vec3::Y, Vec3::Z, Vec3::NEG_X, Vec3::NEG_Y] {
            let at = place(&close, subject + off * v.subject_reach);
            assert!(at.abs().max_element() <= close.radius, "{at}");
        }
        let mut keeper = SliceKeeper::default();
        keeper.keep(&v, Body::Sun, toward, &Extent::about(&v), 1536.0, &[]);
        v.subject_reach = 0.0;
        let (slices, redraw) = keeper.keep(&v, Body::Sun, toward, &Extent::about(&v), 1536.0, &[]);
        assert_eq!((slices[0], redraw), (Slice::EMPTY, 0));
        let here = Region {
            centre: subject,
            sides: [Vec3::X * 0.1, Vec3::Y * 0.1, Vec3::Z * 0.1],
            sway: 0.0,
        };
        assert!(!here.touches(&slices[0]));
        // With a subject again, only the close-up is drawn.
        v.subject_reach = 6.0;
        assert_eq!(
            keeper
                .keep(&v, Body::Sun, toward, &Extent::about(&v), 1536.0, &[])
                .1,
            1
        );
    }

    #[test]
    fn a_change_draws_again_only_the_slices_it_shows_in() {
        let (v, toward) = (view(), Vec3::Y);
        let mut keeper = SliceKeeper::default();
        let (slices, _) = keeper.keep(&v, Body::Sun, toward, &Extent::about(&v), 1024.0, &[]);
        let shows = |r: &Region| -> u32 {
            (0..SLICES)
                .filter(|&i| r.touches(&slices[i]))
                .map(|i| 1 << i)
                .sum()
        };
        // A small box a few yards in front of the camera, at its height: in the two nearest slices.
        let near = Region {
            centre: Vec3::new(100.0, 20.0, -55.0),
            sides: [Vec3::X * 0.5, Vec3::Y * 0.5, Vec3::Z * 0.5],
            sway: 0.0,
        };
        let redraw = keeper
            .keep(&v, Body::Sun, toward, &Extent::about(&v), 1024.0, &[near])
            .1;
        assert_eq!(redraw, shows(&near));
        assert_eq!(redraw & 3, 3, "{redraw:b}");
        // One 250 yards out: not in the nearest.
        let far = Region {
            centre: Vec3::new(100.0, 20.0, -300.0),
            ..near
        };
        let redraw = keeper
            .keep(&v, Body::Sun, toward, &Extent::about(&v), 1024.0, &[far])
            .1;
        assert_eq!(redraw, shows(&far));
        assert!(redraw != 0 && redraw & 3 == 0, "{redraw:b}");
        // Far to the side of every slice: nothing.
        let away = Region {
            centre: Vec3::new(5000.0, 0.0, 0.0),
            ..near
        };
        assert_eq!(
            keeper
                .keep(&v, Body::Sun, toward, &Extent::about(&v), 1024.0, &[away])
                .1,
            0
        );
    }

    #[test]
    fn the_bodys_move_is_spread_one_slice_a_frame_and_a_new_body_or_quality_draws_all() {
        let v = view();
        let toward = Vec3::new(0.3, 0.8, 0.2).normalize();
        let mut keeper = SliceKeeper::default();
        keeper.keep(&v, Body::Sun, toward, &Extent::about(&v), 1024.0, &[]);
        let moved = Vec3::new(0.31, 0.8, 0.2).normalize();
        for i in 0..SLICES {
            assert_eq!(
                keeper
                    .keep(&v, Body::Sun, moved, &Extent::about(&v), 1024.0, &[])
                    .1,
                1 << i
            );
        }
        assert_eq!(
            keeper
                .keep(&v, Body::Sun, moved, &Extent::about(&v), 1024.0, &[])
                .1,
            0
        );
        assert_eq!(
            keeper
                .keep(&v, Body::Moon, moved, &Extent::about(&v), 1024.0, &[])
                .1,
            ALL
        );
        assert_eq!(
            keeper
                .keep(&v, Body::Moon, moved, &Extent::about(&v), 1536.0, &[])
                .1,
            ALL
        );
    }

    #[test]
    fn a_slice_reaches_the_farthest_mountain_and_no_further() {
        let v = view();
        let mountain = Region {
            centre: Vec3::new(2700.0, 300.0, -50.0),
            sides: [Vec3::X * 260.0, Vec3::Y * 200.0, Vec3::Z * 260.0],
            sway: 0.0,
        };
        let here = Region {
            centre: Vec3::new(100.0, 0.0, -50.0),
            sides: [Vec3::X * 600.0, Vec3::Y * 40.0, Vec3::Z * 600.0],
            sway: 0.0,
        };
        let both = Extent::around([here, mountain].into_iter());
        let low = Vec3::new(1.0, 0.15, 0.0).normalize();
        let top = mountain.centre + Vec3::Y * 200.0;
        for s in fit(&v, low, &both, 1024.0) {
            assert!(
                place(&s, top).z <= s.reach,
                "the mountain is past {}",
                s.reach
            );
        }
        // Without it, or with the body overhead, a slice is shorter.
        let alone = Extent::around(std::iter::once(here));
        let reach = |world: &Extent, toward| fit(&v, toward, world, 1024.0)[1].reach;
        assert!(reach(&alone, low) < 0.5 * reach(&both, low));
        assert!(reach(&both, Vec3::Y) < 0.5 * reach(&both, low));
        assert_eq!(reach(&Extent::NONE, low), 0.0);
        // Only what touches a side can change the box.
        assert!(!both.holds(&mountain));
        assert!(both.holds(&Region {
            centre: Vec3::new(200.0, 10.0, 0.0),
            sides: [Vec3::X, Vec3::Y, Vec3::Z],
            sway: 0.0,
        }));
    }
}
