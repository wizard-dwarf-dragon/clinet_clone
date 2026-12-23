//! Bounced light: all the light at a point that does not come straight from the sun, the moon or a lamp
//! (docs/architecture/bounced-light.md).
//!
//! Its rays ask the ray world. It fills the light grid, the light that passes places in the air around the
//! eye, on screen or not, and then finds the light on what the camera sees ([`seen`]).

use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::math::Vec3;
use bevy::prelude::*;
use bevy::render::extract_resource::ExtractResource;
use bevy::render::render_resource::Buffer;
use bevy::render::renderer::RenderDevice;
use render_records::PointLight;

use crate::eye;
use crate::picker::ray_world::{bind, buffer, grow, layout, RayWorld};

mod seen;

pub(crate) use seen::Look;
use seen::SeenPass;

/// Lamps in the light table that rays can ask: as many as the lists have bits.
const MOST_LAMPS: usize = 256;
/// Cells of the lamp lists, and their size in yards (`light_there.wgsl`).
const LISTS: [i32; 3] = [32, 12, 32];
const LIST_CELL: f32 = 4.0;
/// Places in the light grid (`light_grid.wgsl`).
const PLACES: u32 = 3 * 6912;
/// One place in this many asks again each frame.
const SHARE: u32 = 16;
/// While the light stays the same, a place holds about this many seconds of answers.
const HOLDS: f32 = 1.0;

/// What every surface reads the bounced light from: made once at start-up, written every frame.
#[derive(Resource, Clone, ExtractResource)]
pub struct BouncedLightSeen {
    /// The light on what the camera sees, and how far from the eye that is.
    pub light: Handle<Image>,
    /// How that light changes as a face turns.
    pub lean: Handle<Image>,
    /// The light grid, for what the camera's depth does not hold.
    pub grid: Buffer,
}

/// Makes them where there is a graphics card to keep them on, before any surface is built.
pub(crate) fn make(
    device: Option<Res<RenderDevice>>,
    images: Option<ResMut<Assets<Image>>>,
    mut commands: Commands,
) {
    let (Some(device), Some(mut images)) = (device, images) else {
        return;
    };
    let usage = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING;
    let mut picture = |label, format| {
        images.add(Image {
            data: None,
            texture_descriptor: eye::picture(label, format, usage),
            sampler: ImageSampler::nearest(),
            asset_usage: RenderAssetUsages::RENDER_WORLD,
            ..Default::default()
        })
    };
    commands.insert_resource(BouncedLightSeen {
        light: picture("bounced_light", seen::LIGHT),
        lean: picture("bounced_light_lean", seen::LEAN),
        grid: grid(device.wgpu_device()).into(),
    });
}

/// The light grid's memory, empty (`LightGrid` in `light_grid_rows.wgsl`).
fn grid(device: &wgpu::Device) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("light_grid"),
        size: u64::from(PLACES) * (64 + 16 + 256),
        usage: wgpu::BufferUsages::STORAGE,
        mapped_at_creation: false,
    })
}

/// The light of one frame, as the rays use it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Sources {
    /// The sky's own light, linear.
    pub sky: Vec3,
    /// The body that is up: the direction toward it, and its light.
    pub body: Option<(Vec3, Vec3)>,
    pub lamps: Vec<PointLight>,
}

/// `Now` in `light_there.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Now {
    eye: [f32; 3],
    frame: u32,
    sky: [f32; 3],
    lamps: u32,
    to_body: [f32; 3],
    blend: f32,
    body: [f32; 3],
    share: u32,
    lists_from: [i32; 3],
    unused: u32,
}

/// `Lamp` in `light_there.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Lamp {
    at: [f32; 3],
    reach: f32,
    light: [f32; 3],
    belongs_to: u32,
}

/// The programs, for one length of the list of textures.
struct Programs {
    textures: wgpu::BindGroupLayout,
    list_lamps: wgpu::ComputePipeline,
    fill_grid: wgpu::ComputePipeline,
    seen: Vec<wgpu::ComputePipeline>,
}

pub(crate) struct BouncedLight {
    layout: wgpu::BindGroupLayout,
    programs: Option<Programs>,
    now: wgpu::Buffer,
    lamps: Option<wgpu::Buffer>,
    lists: wgpu::Buffer,
    grid: wgpu::Buffer,
    seen: SeenPass,
    frame: u32,
}

/// Everything that finds the light where a ray lands, in front of a pass that sends rays.
pub(crate) fn rays_text(pass: &str) -> String {
    // What the game's shaders import has lines that say so, beginning with #.
    [
        include_str!("light_hook.wgsl"),
        include_str!("bounced_light/light_grid_rows.wgsl"),
        include_str!("picker/rays.wgsl"),
        include_str!("bounced_light/light_there.wgsl"),
        include_str!("bounced_light/light_grid.wgsl"),
        pass,
    ]
    .iter()
    .flat_map(|text| text.lines())
    .filter(|line| !line.starts_with('#'))
    .flat_map(|line| [line, "\n"])
    .collect()
}

impl BouncedLight {
    /// `grid` is the memory of the light grid, which the surfaces read too.
    pub fn new(device: &wgpu::Device, grid: wgpu::Buffer) -> Self {
        use wgpu::{BufferBindingType::Storage, BufferBindingType::Uniform, BufferUsages as Use};
        let made = |label, size, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        let cells = LISTS.iter().product::<i32>() as u64;
        let write = || buffer(Storage { read_only: false }, false);
        Self {
            layout: layout(
                device,
                "bounced_light",
                &[
                    buffer(Uniform, false),
                    buffer(Storage { read_only: true }, false),
                    write(),
                    write(),
                ],
            ),
            programs: None,
            now: made(
                "bounced_light_now",
                std::mem::size_of::<Now>() as u64,
                Use::UNIFORM | Use::COPY_DST,
            ),
            lamps: None,
            lists: made("lamp_lists", cells * 32, Use::STORAGE),
            grid,
            seen: SeenPass::new(device),
            frame: 0,
        }
    }

    /// How a pass finds the frame's light, the lamp lists and the grid (group 2).
    #[cfg(test)]
    pub fn layout(&self) -> &wgpu::BindGroupLayout {
        &self.layout
    }

    fn programs(
        &mut self,
        rays: &RayWorld,
        textures: &wgpu::BindGroupLayout,
        device: &wgpu::Device,
    ) -> &Programs {
        if self
            .programs
            .as_ref()
            .is_none_or(|p| p.textures != *textures)
        {
            let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("light_grid"),
                source: wgpu::ShaderSource::Wgsl(
                    rays_text(include_str!("bounced_light/grid_pass.wgsl")).into(),
                ),
            });
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("light_grid"),
                bind_group_layouts: &[rays.layout(), textures, &self.layout],
                push_constant_ranges: &[],
            });
            let program = |entry: &str| {
                device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some(entry),
                    layout: Some(&layout),
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    cache: None,
                })
            };
            self.programs = Some(Programs {
                textures: textures.clone(),
                list_lamps: program("list_lamps"),
                fill_grid: program("fill_grid"),
                seen: (self.seen).programs([rays.layout(), textures, &self.layout], device),
            });
        }
        self.programs.as_ref().expect("made above")
    }

    /// Finds the frame's share of bounced light: `passed` is the time since the last frame, in seconds.
    /// `world` is what [`RayWorld::encode`] gave, `textures` the list its leaves are cut to. Returns what
    /// a pass reads the light with. `look` is what the camera sees, whose light is found too.
    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &mut self,
        rays: &RayWorld,
        world: &wgpu::BindGroup,
        textures: (&wgpu::BindGroupLayout, &wgpu::BindGroup),
        eye: Vec3,
        sources: &Sources,
        passed: f32,
        look: Option<&Look>,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
    ) -> wgpu::BindGroup {
        self.frame = self.frame.wrapping_add(1);
        let lamps: Vec<Lamp> = (sources.lamps.iter().take(MOST_LAMPS))
            .map(|l| Lamp {
                at: l.position,
                reach: l.reach,
                light: l.color,
                belongs_to: l.belongs_to,
            })
            .collect();
        let (to_body, body) = sources.body.unwrap_or_default();
        let middle = (eye / LIST_CELL).floor().as_ivec3();
        let now = Now {
            eye: eye.to_array(),
            frame: self.frame,
            sky: sources.sky.to_array(),
            lamps: lamps.len() as u32,
            to_body: to_body.to_array(),
            blend: 1.0 - (-passed * SHARE as f32 / HOLDS).exp(),
            body: body.to_array(),
            share: SHARE,
            lists_from: std::array::from_fn(|i| middle[i] - LISTS[i] / 2),
            unused: 0,
        };
        queue.write_buffer(&self.now, 0, bytemuck::bytes_of(&now));
        let told = grow(
            &mut self.lamps,
            device,
            "bounced_light_lamps",
            (MOST_LAMPS * std::mem::size_of::<Lamp>()) as u64,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        );
        queue.write_buffer(&told, 0, bytemuck::cast_slice(&lamps));
        let own = bind(
            device,
            "bounced_light",
            &self.layout,
            [
                self.now.as_entire_binding(),
                told.as_entire_binding(),
                self.lists.as_entire_binding(),
                self.grid.as_entire_binding(),
            ],
        );
        let programs = self.programs(rays, textures.0, device);
        let cells = LISTS.iter().product::<i32>() as u32;
        for (program, groups) in [
            (&programs.list_lamps, cells.div_ceil(64)),
            (&programs.fill_grid, PLACES.div_ceil(SHARE)),
        ] {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("light_grid"),
                timestamp_writes: None,
            });
            pass.set_pipeline(program);
            pass.set_bind_group(0, world, &[]);
            pass.set_bind_group(1, textures.1, &[]);
            pass.set_bind_group(2, &own, &[]);
            pass.dispatch_workgroups(groups, 1, 1);
        }
        if let Some(look) = look {
            let groups = [world, textures.1, &own];
            let programs = self.programs.as_ref().map_or(&[][..], |p| &p.seen);
            (self.seen).encode(programs, groups, look, device, queue, encoder);
        }
        own
    }
}

#[cfg(test)]
mod tests;
