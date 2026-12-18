//! Where the near map looks: which body is up, and the slices of the view its map is split into,
//! sharpest near the camera (docs/architecture/l3-sun-shadows.md, rules 1, 2 and 4).

use bevy::math::Vec3;
use render_records::{CameraView, SkySource};

/// How many slices the near map has.
pub(crate) const SLICES: usize = 4;
/// Texels along each side of one slice.
const SLICE_TEXELS: f32 = 2048.0;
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
    pub unused: [f32; 2],
}

/// The direction toward the body whose light the map holds: the higher of the two, while part of
/// its disc is above the horizon.
pub(crate) fn body_up(sun: &SkySource, moon: &SkySource) -> Option<Vec3> {
    let body = if sun.direction[1] >= moon.direction[1] {
        sun
    } else {
        moon
    };
    let lowest = -(body.angular_size * 0.5).to_radians().sin();
    (body.direction[1] > lowest)
        .then(|| Vec3::from_array(body.direction).try_normalize())
        .flatten()
}

/// The slices for a camera and a body.
pub(crate) fn fit(view: &CameraView, toward: Vec3) -> [Slice; SLICES] {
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
        let row = |axis: Vec3| axis.extend(-axis.dot(middle)).to_array();
        Slice {
            rows: [row(right), row(up), row(toward)],
            radius,
            smallest: radius / SLICE_TEXELS,
            unused: [0.0; 2],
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
        let up = |s: f32, m: f32| body_up(&source(s), &source(m)).map(|d| d.y);
        assert!(up(0.5, -0.5).unwrap() > 0.49);
        assert!(up(-0.5, 0.4).unwrap() > 0.39);
        assert!(up(-0.004, -0.2).is_some(), "the top of the disc shows");
        assert!(up(-0.005, -0.2).is_none(), "the disc is below");
        assert!(body_up(&SkySource::default(), &SkySource::default()).is_none());
    }

    #[test]
    fn every_point_of_the_view_is_inside_a_slice() {
        let v = view();
        let slices = fit(&v, Vec3::new(0.3, 0.8, 0.2).normalize());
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
}
