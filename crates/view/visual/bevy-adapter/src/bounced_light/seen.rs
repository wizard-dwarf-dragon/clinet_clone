//! The bounced light on what the camera sees: the bounce and the smoothing (`seen_pass.wgsl`), at half the
//! picture's width and height.

use bevy::math::Vec3;
use render_records::CameraView;

use super::{bind, buffer, layout, rays_text};

/// The past frames that count, at most.
const FRAMES: f32 = 32.0;

/// The bounced light as the surfaces read it.
pub(crate) const LIGHT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Its main direction.
pub(crate) const LEAN: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Snorm;

/// `Camera` in `seen_pass.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
struct Camera {
    at: [f32; 3],
    wide: f32,
    right: [f32; 3],
    high: f32,
    up: [f32; 3],
    near: f32,
    forward: [f32; 3],
    unused: f32,
}

impl Camera {
    fn of(v: &CameraView) -> Self {
        let high = (0.5 * v.vertical_fov).tan();
        let right = Vec3::from_array(v.forward).cross(Vec3::from_array(v.up));
        Self {
            at: v.position,
            wide: high * v.aspect,
            right: right.to_array(),
            high,
            up: v.up,
            near: v.near,
            forward: v.forward,
            unused: 0.0,
        }
    }
}

/// `Seen` in `seen_pass.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Seen {
    camera: Camera,
    before: Camera,
    size: [u32; 2],
    turn: u32,
    frames: f32,
}

/// What the camera sees this frame, and where its light goes.
pub(crate) struct Look<'a> {
    pub view: CameraView,
    /// The world's depth as the camera sees it, in the first `size` texels.
    pub eye_depth: &'a wgpu::TextureView,
    /// Which way each surface in it looks.
    pub eye_facing: &'a wgpu::TextureView,
    pub size: [u32; 2],
    /// The pictures of [`LIGHT`] and [`LEAN`].
    pub light: &'a wgpu::TextureView,
    pub lean: &'a wgpu::TextureView,
}

/// What is kept from frame to frame, for one size of the picture.
struct Kept {
    size: [u32; 2],
    camera: Camera,
    turn: u32,
    surfaces: wgpu::Buffer,
    lights: wgpu::Buffer,
    beside: wgpu::Buffer,
}

impl Kept {
    fn new(size: [u32; 2], camera: Camera, device: &wgpu::Device) -> Self {
        let pixels = u64::from(size[0]) * u64::from(size[1]);
        let made = |label, bytes| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: pixels * bytes,
                usage: wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            })
        };
        Self {
            size,
            camera,
            turn: 0,
            surfaces: made("bounced_light_surfaces", 2 * 8),
            lights: made("bounced_light_rows", 5 * 16),
            beside: made("bounced_light_beside", 2 * 8),
        }
    }
}

pub(super) struct SeenPass {
    layout: wgpu::BindGroupLayout,
    asked: wgpu::Buffer,
    kept: Option<Kept>,
}

impl SeenPass {
    pub fn new(device: &wgpu::Device) -> Self {
        use wgpu::{BindingType, BufferBindingType as Buffer, TextureViewDimension};
        let written = |format| {
            let ty = BindingType::StorageTexture {
                access: wgpu::StorageTextureAccess::WriteOnly,
                format,
                view_dimension: TextureViewDimension::D2,
            };
            (ty, None)
        };
        let write = || buffer(Buffer::Storage { read_only: false }, false);
        let depth = BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Depth,
            view_dimension: TextureViewDimension::D2,
            multisampled: false,
        };
        let facing = BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: false },
            view_dimension: TextureViewDimension::D2,
            multisampled: false,
        };
        Self {
            layout: layout(
                device,
                "bounced_light_seen",
                &[
                    buffer(Buffer::Uniform, false),
                    (depth, None),
                    write(),
                    write(),
                    write(),
                    written(LIGHT),
                    written(LEAN),
                    (facing, None),
                ],
            ),
            asked: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("bounced_light_seen"),
                size: std::mem::size_of::<Seen>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            kept: None,
        }
    }

    /// The passes in the order they run, behind the layouts of the first three groups.
    pub fn programs(
        &self,
        before: [&wgpu::BindGroupLayout; 3],
        device: &wgpu::Device,
    ) -> Vec<wgpu::ComputePipeline> {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("bounced_light_seen"),
            source: wgpu::ShaderSource::Wgsl(rays_text(include_str!("seen_pass.wgsl")).into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bounced_light_seen"),
            bind_group_layouts: &[before[0], before[1], before[2], &self.layout],
            push_constant_ranges: &[],
        });
        [
            "find_surfaces",
            "bounce",
            "keep",
            "smooth_near",
            "smooth_wider",
            "smooth_widest",
            "show",
        ]
        .iter()
        .map(|entry| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&layout),
                module: &shader,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        })
        .collect()
    }

    /// Finds the light on what `look` sees; `groups` are the first three.
    pub fn encode(
        &mut self,
        programs: &[wgpu::ComputePipeline],
        groups: [&wgpu::BindGroup; 3],
        look: &Look,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
    ) {
        let camera = Camera::of(&look.view);
        let held = self.kept.as_ref().is_some_and(|k| k.size == look.size);
        if !held {
            self.kept = Some(Kept::new(look.size, camera, device));
        }
        let Some(kept) = &mut self.kept else { return };
        kept.turn = 1 - kept.turn;
        let seen = Seen {
            camera,
            before: std::mem::replace(&mut kept.camera, camera),
            size: look.size,
            turn: kept.turn,
            frames: FRAMES,
        };
        queue.write_buffer(&self.asked, 0, bytemuck::bytes_of(&seen));
        let own = bind(
            device,
            "bounced_light_seen",
            &self.layout,
            [
                self.asked.as_entire_binding(),
                wgpu::BindingResource::TextureView(look.eye_depth),
                kept.surfaces.as_entire_binding(),
                kept.lights.as_entire_binding(),
                kept.beside.as_entire_binding(),
                wgpu::BindingResource::TextureView(look.light),
                wgpu::BindingResource::TextureView(look.lean),
                wgpu::BindingResource::TextureView(look.eye_facing),
            ],
        );
        for program in programs {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("bounced_light"),
                timestamp_writes: None,
            });
            pass.set_pipeline(program);
            for (i, group) in groups.into_iter().chain([&own]).enumerate() {
                pass.set_bind_group(i as u32, group, &[]);
            }
            pass.dispatch_workgroups(look.size[0].div_ceil(8), look.size[1].div_ceil(8), 1);
        }
    }
}
