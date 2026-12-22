//! How much of the sky each point of the picture sees (docs/architecture/sky-occlusion.md).
//!
//! Before anything is lit, the world is drawn from the camera: depth only, at half the picture's
//! width and height, from the picker's own list for the eye. From that depth `sky_visibility.wgsl`
//! works out the share of the sky each point sees past what stands near it. Every surface reads the
//! answer through `benilla::scene`'s `sky_visibility`, and the lighting law dims the sky's light by
//! it, and no other light.

use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::math::{Mat4, Vec2, Vec3, Vec4};
use bevy::prelude::*;
use bevy::render::extract_resource::ExtractResource;
use bevy::render::renderer::RenderDevice;
use render_records::CameraView;

use crate::near_map::FORMAT as DEPTH;

/// The share of the sky seen, and how far from the eye it was asked (yards).
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg16Float;
/// Texels of the pictures: half of a 5120 x 2880 window. A larger one uses all of them.
const MOST: [u32; 2] = [2560, 1440];
/// How far from a point things are looked for (yards). What is farther off covers the sky too, and is
/// left to light bounces.
const RADIUS: f32 = 3.0;
/// How deep a thing is taken to be behind the side the camera sees (yards): the camera cannot tell.
const THICKNESS: f32 = 1.0;

/// How much of the sky each point of the picture sees: made once at start-up and bound by every
/// surface.
#[derive(Resource, Clone, ExtractResource)]
pub struct SkyVisibility(pub Handle<Image>);

/// Makes the picture where there is a graphics card to keep it on, before any surface is built.
pub(crate) fn make(
    device: Option<Res<RenderDevice>>,
    images: Option<ResMut<Assets<Image>>>,
    mut commands: Commands,
) {
    let (Some(_), Some(mut images)) = (device, images) else {
        return;
    };
    commands.insert_resource(SkyVisibility(images.add(Image {
        data: None,
        texture_descriptor: picture("sky_visibility", FORMAT),
        sampler: ImageSampler::nearest(),
        asset_usage: RenderAssetUsages::RENDER_WORLD,
        ..Default::default()
    })));
}

fn picture(label: &'static str, format: wgpu::TextureFormat) -> wgpu::TextureDescriptor<'static> {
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
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    }
}

/// What the camera sees this frame, and what looking at the sky from there may cost.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Eye {
    view: CameraView,
    slices: u32,
    steps: u32,
}

impl Eye {
    /// From the record's level: 0 asks nothing, and every point then sees the whole sky.
    pub fn of(view: CameraView, level: u32) -> Option<Self> {
        let (slices, steps) = match level {
            0 => return None,
            1 => (2, 8),
            _ => (2, 16),
        };
        (view.picture[0] > 1 && view.picture[1] > 1).then_some(Self {
            view,
            slices,
            steps,
        })
    }

    /// The part of the pictures in use, in texels.
    pub fn used(&self) -> [f32; 2] {
        std::array::from_fn(|i| self.view.picture[i].div_ceil(2).min(MOST[i]) as f32)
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

/// What `sky_visibility.wgsl` is asked.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Ask {
    lens: [f32; 2],
    used: [f32; 2],
    near: f32,
    radius: f32,
    thickness: f32,
    slices: u32,
    steps: u32,
    unused: [u32; 3],
}

/// The program that works out the sky's visibility, and the camera's depth it does it from.
pub(crate) struct SkyVisibilityPass {
    measure: wgpu::RenderPipeline,
    smooth_out: wgpu::RenderPipeline,
    ask: wgpu::Buffer,
    /// The world's depth as the camera sees it.
    pub eye_depth: wgpu::TextureView,
    measured: wgpu::TextureView,
}

impl SkyVisibilityPass {
    pub fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sky_visibility"),
            source: wgpu::ShaderSource::Wgsl(include_str!("sky_visibility.wgsl").into()),
        });
        let program = |step: &'static str| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(step),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vertex"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(step),
                    compilation_options: Default::default(),
                    targets: &[Some(FORMAT.into())],
                }),
                multiview: None,
                cache: None,
            })
        };
        let view = |label, format| {
            (device.create_texture(&picture(label, format))).create_view(&Default::default())
        };
        Self {
            measure: program("measure"),
            smooth_out: program("smooth_out"),
            ask: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("sky_visibility_ask"),
                size: std::mem::size_of::<Ask>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            eye_depth: view("eye_depth", DEPTH),
            measured: view("sky_visibility_measured", FORMAT),
        }
    }

    /// Works out what `eye` sees of the sky from the depth just drawn, into `answer`.
    pub fn encode(
        &self,
        eye: &Eye,
        answer: &wgpu::TextureView,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
    ) {
        let used = eye.used();
        let ask = Ask {
            lens: eye.lens().to_array(),
            used,
            near: eye.view.near,
            radius: RADIUS,
            thickness: THICKNESS,
            slices: eye.slices,
            steps: eye.steps,
            unused: [0; 3],
        };
        queue.write_buffer(&self.ask, 0, bytemuck::bytes_of(&ask));
        let steps = [
            (&self.measure, 1, &self.eye_depth, &self.measured),
            (&self.smooth_out, 2, &self.measured, answer),
        ];
        for (program, binding, from, to) in steps {
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("sky_visibility"),
                layout: &program.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.ask.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding,
                        resource: wgpu::BindingResource::TextureView(from),
                    },
                ],
            });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("sky_visibility"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: to,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_viewport(0.0, 0.0, used[0], used[1], 0.0, 1.0);
            pass.set_pipeline(program);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}
