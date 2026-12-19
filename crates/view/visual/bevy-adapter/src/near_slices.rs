//! Where the near map looks: which body is up, and the slices of the view its map is split into,
//! sharpest near the camera (docs/architecture/l3-sun-shadows.md, rules 1, 2 and 4).

use bevy::math::Vec3;
use render_records::{CameraView, SkySource};

/// How many slices the near map has.
pub(crate) const SLICES: usize = 4;
/// Texels along each side of one slice, at the highest quality. The pictures are this large at
/// every quality; a lower one draws into a corner of them.
pub(crate) const MOST_TEXELS: f32 = 2048.0;
/// Loaded ground and buildings lie within the view distance and this much more (yards).
const LOADED_PAST_VIEW: f32 = 600.0;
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

/// The slices for a camera and a body, each of `texels` texels a side.
pub(crate) fn fit(view: &CameraView, toward: Vec3, texels: f32) -> [Slice; SLICES] {
    let position = Vec3::from_array(view.position);
    let forward = Vec3::from_array(view.forward);
    let (near, far) = (view.near.max(0.01), view.view_distance.max(1.0));
    let edge = |i: usize| {
        let t = i as f32 / SLICES as f32;
        let even = near + (far - near) * t;
        let growing = near * (far / near).powf(t);
        even + (growing - even) * CUT
    };
    // How fast the view widens toward its corners, squared.
    let tall = (view.vertical_fov * 0.5).tan();
    let k = tall * tall * (1.0 + view.aspect * view.aspect);
    let (right, up) = toward.any_orthonormal_pair();
    std::array::from_fn(|i| {
        let (a, b) = (edge(i), edge(i + 1));
        // The smallest ball around this piece of the view. A ball keeps its size as the camera
        // turns.
        let (depth, radius) = if k >= (b - a) / (b + a) {
            (b, b * k.sqrt())
        } else {
            let depth = 0.5 * (a + b) * (1.0 + k);
            (depth, ((b - depth).powi(2) + b * b * k).sqrt())
        };
        let middle = position + forward * depth;
        let texel = 2.0 * radius / texels;
        // Across the light the slice moves by whole texels, so still shadows keep their edges.
        let place = |axis: Vec3| -axis.as_dvec3().dot(middle.as_dvec3());
        let whole = |axis: Vec3| {
            let t = f64::from(texel);
            axis.extend(((place(axis) / t).round() * t) as f32)
                .to_array()
        };
        Slice {
            rows: [
                whole(right),
                whole(up),
                toward.extend(place(toward) as f32).to_array(),
            ],
            radius,
            smallest: radius / texels,
            reach: 2.0 * far + LOADED_PAST_VIEW,
            texel,
        }
    })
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
            near: 0.1,
            view_distance: 350.0,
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
        let slices = fit(&v, Vec3::new(0.3, 0.8, 0.2).normalize(), 1024.0);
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
        let a = fit(&v, toward, 2048.0);
        v.position[0] += 0.37;
        let b = fit(&v, toward, 2048.0);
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
}
