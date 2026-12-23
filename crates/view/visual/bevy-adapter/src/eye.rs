//! The camera, as the adapter's own passes look through it: before anything is lit, the world's depth is
//! drawn from it, at half the picture's width and height, from the picker's list for the eye, and with it which
//! way each surface looks. The bounced light is found on what they show (`bounced_light.rs`).

use bevy::math::{Mat4, Vec2, Vec3, Vec4};
use render_records::CameraView;

use crate::near_map::FORMAT as DEPTH;

/// Texels of the pictures: half of a 5120 x 2880 window. A larger one uses all of them.
const MOST: [u32; 2] = [2560, 1440];

/// A picture as large as the camera's may get.
pub(crate) fn picture(
    label: &'static str,
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> wgpu::TextureDescriptor<'static> {
    wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: MOST[0],
            height: MOST[1],
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    }
}

/// Which way a surface looks: its triangle's own direction, toward the eye.
pub(crate) const FACING: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// The world as the camera sees it: how far off each thing is, and which way it looks.
pub(crate) struct EyePictures {
    pub depth_view: wgpu::TextureView,
    pub facing_view: wgpu::TextureView,
}

impl EyePictures {
    pub fn new(device: &wgpu::Device) -> Self {
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC;
        let depth = device.create_texture(&picture("eye_depth", DEPTH, usage));
        let facing = device.create_texture(&picture("eye_facing", FACING, usage));
        Self {
            depth_view: depth.create_view(&Default::default()),
            facing_view: facing.create_view(&Default::default()),
        }
    }
}

/// What the camera sees this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Eye {
    pub view: CameraView,
}

impl Eye {
    /// `None` while there is no picture to speak of.
    pub fn of(view: CameraView) -> Option<Self> {
        (view.picture[0] > 1 && view.picture[1] > 1).then_some(Self { view })
    }

    /// The part of the pictures in use, in texels.
    pub fn used(&self) -> [u32; 2] {
        std::array::from_fn(|i| self.view.picture[i].div_ceil(2).min(MOST[i]))
    }

    /// Half the picture's width and height at one yard.
    fn lens(&self) -> Vec2 {
        let up = (0.5 * self.view.vertical_fov).tan();
        Vec2::new(up * self.view.aspect, up)
    }

    /// From a place measured from the eye to the camera's picture, as the camera itself draws it. Measured
    /// from the eye, because far from the world's middle a place in the world is only known to a millimetre.
    pub fn clip(&self) -> Mat4 {
        let v = &self.view;
        Mat4::perspective_infinite_reverse_rh(v.vertical_fov, v.aspect, v.near)
            * Mat4::look_to_rh(
                Vec3::ZERO,
                Vec3::from_array(v.forward),
                Vec3::from_array(v.up),
            )
    }

    /// The six sides of what the camera sees; a point is inside where each gives 0 or more.
    pub fn sides(&self) -> [[f32; 4]; 6] {
        let v = &self.view;
        let (at, forward, up) = (
            Vec3::from_array(v.position),
            Vec3::from_array(v.forward),
            Vec3::from_array(v.up),
        );
        let right = forward.cross(up);
        let lens = self.lens();
        let side = |inward: Vec3, more: f32| -> [f32; 4] {
            Vec4::from((inward, more - inward.dot(at))).to_array()
        };
        [
            side((forward * lens.x + right).normalize(), 0.0),
            side((forward * lens.x - right).normalize(), 0.0),
            side((forward * lens.y + up).normalize(), 0.0),
            side((forward * lens.y - up).normalize(), 0.0),
            side(forward, -v.near),
            side(-forward, v.view_distance),
        ]
    }
}
