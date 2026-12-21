//! The near map: the depth of the world as seen from the sun or the moon, one picture for each
//! slice, drawn from the picker's lists whenever the slice keeper finds a slice no longer true
//! (docs/architecture/l3-sun-shadows.md, step L3.2 and section 9).
//!
//! The processor sends one draw command for each slice and block of memory; which objects it draws,
//! and how many, the graphics card reads from the list it wrote itself. Each slice drawn then gets
//! its pyramid, in the picture's smaller levels. Shaders read the pictures and [`Shown`] through
//! `benilla::scene`'s `sun_visibility`.

use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageCompareFunction, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::render::extract_resource::ExtractResource;
use bevy::render::render_resource::Buffer;
use bevy::render::renderer::RenderDevice;
use render_records::SkySource;

use crate::near_slices::{Body, Quality, Slice, LEVELS, MARGIN, PICTURE_TEXELS, SLICES};

pub(crate) const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// What a shader needs to ask the near map: made once at start-up and bound by every surface.
#[derive(Resource, Clone, ExtractResource)]
pub struct NearMap {
    /// The depth pictures, each with its pyramid as the smaller levels: layer `i` is slice `i`'s kept
    /// picture of the still things, layer `SLICES + i` a copy of it with the movers drawn on top.
    /// Greater is nearer the body; its sampler compares.
    pub depth: Handle<Image>,
    /// Where each slice is and which body it holds ([`Shown`]), rewritten in place every frame.
    pub slices: Buffer,
}

/// What the shaders read beside the pictures (`shadow_hook.wgsl`'s `NearSlices`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Shown {
    pub slices: [Slice; SLICES],
    /// The camera's place.
    pub eye: [f32; 3],
    /// 0: no body is up, and nothing is in shadow. 1: the sun. 2: the moon.
    pub body: u32,
    /// How wide the body looks: the width of its disc at one yard.
    pub width: f32,
    /// Texels along a slice's side that are in use, as a share of the picture's.
    pub used: f32,
    /// Samples the edge filter takes.
    pub taps: u32,
    /// Bit `i`: slice `i` has movers drawn on top, in layer `SLICES + i`.
    pub movers: u32,
}

impl Shown {
    pub fn new(
        slices: [Slice; SLICES],
        eye: [f32; 3],
        body: Body,
        source: &SkySource,
        quality: Quality,
    ) -> Self {
        Self {
            slices,
            eye,
            body: body as u32,
            width: 2.0 * (source.angular_size * 0.5).to_radians().tan(),
            used: quality.texels * (1.0 + MARGIN) / PICTURE_TEXELS,
            taps: quality.taps,
            movers: 0,
        }
    }
}

/// Makes the near map where there is a graphics card to keep it on, before any surface is built.
pub(crate) fn make(
    device: Option<Res<RenderDevice>>,
    images: Option<ResMut<Assets<Image>>>,
    mut commands: Commands,
) {
    let (Some(device), Some(mut images)) = (device, images) else {
        return;
    };
    let edge = PICTURE_TEXELS as u32;
    commands.insert_resource(NearMap {
        depth: images.add(Image {
            data: None,
            texture_descriptor: wgpu::TextureDescriptor {
                label: Some("near_map"),
                size: wgpu::Extent3d {
                    width: edge,
                    height: edge,
                    depth_or_array_layers: 2 * SLICES as u32,
                },
                mip_level_count: LEVELS,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC
                    | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
            sampler: ImageSampler::Descriptor(ImageSamplerDescriptor {
                label: Some("near_map_compare".into()),
                mag_filter: ImageFilterMode::Linear,
                min_filter: ImageFilterMode::Linear,
                compare: Some(ImageCompareFunction::GreaterEqual),
                ..Default::default()
            }),
            asset_usage: RenderAssetUsages::RENDER_WORLD,
            ..Default::default()
        }),
        slices: device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("near_map_slices"),
            size: std::mem::size_of::<Shown>() as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }),
    });
}

/// How the vertices of a block lie in memory: a pipeline is made for each kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Lie {
    /// Bytes from one vertex to the next.
    pub stride: u64,
    /// Bytes from a vertex's start to its position.
    pub position: u64,
    pub indices: wgpu::IndexFormat,
}

/// One block's shapes and its part of every draw list.
pub(crate) struct BlockDraws {
    pub number: u32,
    pub lie: Lie,
    pub vertices: wgpu::Buffer,
    pub indices: wgpu::Buffer,
    /// Its first draw within a slice's room, and how many it has room for.
    pub first: u32,
    pub room: u32,
}

/// What the picker wrote, and how it is laid out.
pub(crate) struct Lists<'a> {
    pub instances: &'a wgpu::Buffer,
    pub draws: &'a wgpu::Buffer,
    pub counts: &'a wgpu::Buffer,
    /// Draws each slice has room for.
    pub room: u32,
    /// Blocks each slice counts.
    pub blocks: u32,
}

/// The program that draws the near map.
pub(crate) struct NearMapPass {
    shader: wgpu::ShaderModule,
    slice_layout: wgpu::BindGroupLayout,
    layout: wgpu::PipelineLayout,
    pipelines: HashMap<Lie, wgpu::RenderPipeline>,
    /// Each slice's own number, as its draws read it.
    numbers: wgpu::Buffer,
    number_step: u32,
    /// The card can read how many draws a list holds; without it the list is followed to its end,
    /// past entries that draw nothing.
    counted: bool,
    pyramid: Pyramid,
}

impl NearMapPass {
    /// What the pass asks of a graphics card.
    pub fn needs() -> wgpu::Features {
        wgpu::Features::INDIRECT_FIRST_INSTANCE
    }

    /// `None` where the graphics card cannot follow a list of objects.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Self> {
        if !device.features().contains(Self::needs()) {
            return None;
        }
        let storage = |binding, dynamic, size| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: if dynamic {
                    wgpu::BufferBindingType::Uniform
                } else {
                    wgpu::BufferBindingType::Storage { read_only: true }
                },
                has_dynamic_offset: dynamic,
                min_binding_size: std::num::NonZeroU64::new(size),
            },
            count: None,
        };
        let slice_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("near_map"),
            entries: &[
                storage(0, false, 0),
                storage(1, false, 0),
                storage(2, true, 16),
            ],
        });
        let number_step = device.limits().min_uniform_buffer_offset_alignment.max(16);
        let numbers = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("near_map_slice_numbers"),
            size: u64::from(number_step) * SLICES as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        for i in 0..SLICES as u32 {
            let at = u64::from(i * number_step);
            queue.write_buffer(&numbers, at, bytemuck::bytes_of(&[i, 0, 0, 0]));
        }
        Some(Self {
            shader: device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("near_map"),
                source: wgpu::ShaderSource::Wgsl(include_str!("near_map.wgsl").into()),
            }),
            layout: device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("near_map"),
                bind_group_layouts: &[&slice_layout],
                push_constant_ranges: &[],
            }),
            slice_layout,
            pipelines: HashMap::default(),
            numbers,
            number_step,
            counted: device
                .features()
                .contains(wgpu::Features::MULTI_DRAW_INDIRECT_COUNT),
            pyramid: Pyramid::new(device),
        })
    }

    /// Whether the lists must hold nothing past what the picker wrote.
    pub fn follows_to_the_end(&self) -> bool {
        !self.counted
    }

    /// Follows the lists to their end, as on a card that cannot read how long they are.
    #[cfg(test)]
    pub fn follow_to_the_end(&mut self) {
        self.counted = false;
    }

    /// Draws the still things of each slice of `picture` in `redraw` (bit `i` for slice `i`) into
    /// its kept picture, then its pyramid; then, for each slice in `movers`, copies the kept picture
    /// to the shown one, draws the movers on top and builds that pyramid. `texels` is what a slice
    /// needs at this quality.
    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &mut self,
        lists: &Lists,
        blocks: &[BlockDraws],
        slices: &wgpu::Buffer,
        picture: &wgpu::Texture,
        redraw: u32,
        movers: u32,
        texels: f32,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
    ) {
        for block in blocks {
            if !self.pipelines.contains_key(&block.lie) {
                let made = self.pipeline(block.lie, device);
                self.pipelines.insert(block.lie, made);
            }
        }
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("near_map"),
            layout: &self.slice_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: lists.instances.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: slices.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &self.numbers,
                        offset: 0,
                        size: std::num::NonZeroU64::new(16),
                    }),
                },
            ],
        });
        // A slice is drawn with its margin, at the same texel.
        let used = texels * (1.0 + MARGIN);
        for slice in (0..SLICES as u32).filter(|i| redraw & (1 << i) != 0) {
            self.draw_list(lists, blocks, &group, picture, slice, slice, used, encoder);
            self.pyramid.encode(picture, slice, used, device, encoder);
        }
        let side = picture.width();
        for slice in (0..SLICES as u32).filter(|i| movers & (1 << i) != 0) {
            let shown = SLICES as u32 + slice;
            let layer = |z| wgpu::TexelCopyTextureInfo {
                texture: picture,
                mip_level: 0,
                origin: wgpu::Origin3d { x: 0, y: 0, z },
                aspect: wgpu::TextureAspect::All,
            };
            let size = wgpu::Extent3d {
                width: side,
                height: side,
                depth_or_array_layers: 1,
            };
            encoder.copy_texture_to_texture(layer(slice), layer(shown), size);
            self.draw_list(lists, blocks, &group, picture, slice, shown, used, encoder);
            self.pyramid.encode(picture, shown, used, device, encoder);
        }
    }

    /// Draws list `list` (a slice's still things, or `SLICES` on, its movers) of `slice` into layer
    /// `layer` of `picture`: cleared first for the still things, on top for the movers.
    #[allow(clippy::too_many_arguments)]
    fn draw_list(
        &self,
        lists: &Lists,
        blocks: &[BlockDraws],
        group: &wgpu::BindGroup,
        picture: &wgpu::Texture,
        slice: u32,
        layer: u32,
        used: f32,
        encoder: &mut wgpu::CommandEncoder,
    ) {
        let list = layer;
        let load = if layer < SLICES as u32 {
            wgpu::LoadOp::Clear(0.0)
        } else {
            wgpu::LoadOp::Load
        };
        let view = level_view(picture, layer, 0);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("near_map"),
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &view,
                depth_ops: Some(wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_viewport(0.0, 0.0, used, used, 0.0, 1.0);
        pass.set_bind_group(0, group, &[slice * self.number_step]);
        for block in blocks.iter().filter(|b| b.room > 0) {
            pass.set_pipeline(&self.pipelines[&block.lie]);
            pass.set_vertex_buffer(0, block.vertices.slice(..));
            pass.set_index_buffer(block.indices.slice(..), block.lie.indices);
            let first = u64::from(list * lists.room + block.first) * crate::picker::DRAW_BYTES;
            if self.counted {
                let count = u64::from(list * lists.blocks + block.number) * 4;
                pass.multi_draw_indexed_indirect_count(
                    lists.draws,
                    first,
                    lists.counts,
                    count,
                    block.room,
                );
            } else {
                pass.multi_draw_indexed_indirect(lists.draws, first, block.room);
            }
        }
    }

    fn pipeline(&self, lie: Lie, device: &wgpu::Device) -> wgpu::RenderPipeline {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("near_map"),
            layout: Some(&self.layout),
            vertex: wgpu::VertexState {
                module: &self.shader,
                entry_point: Some("vertex"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: lie.stride,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &[wgpu::VertexAttribute {
                        format: wgpu::VertexFormat::Float32x3,
                        offset: lie.position,
                        shader_location: 0,
                    }],
                }],
            },
            // Both sides of a surface stop light: the ground and many walls have only one.
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: FORMAT,
                depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::Greater,
                stencil: Default::default(),
                // The true depth. What keeps a surface from shadowing itself is in the lookup, which
                // compares each texel with the surface there (shadow_hook.wgsl). Pushing the caster
                // back as well let light in under anything close to a surface that turns from the body.
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: Default::default(),
            fragment: None,
            multiview: None,
            cache: None,
        })
    }
}

/// One level of one slice's picture, as a picture of its own.
fn level_view(picture: &wgpu::Texture, slice: u32, level: u32) -> wgpu::TextureView {
    picture.create_view(&wgpu::TextureViewDescriptor {
        label: Some("near_map_slice"),
        dimension: Some(wgpu::TextureViewDimension::D2),
        base_mip_level: level,
        mip_level_count: Some(1),
        base_array_layer: slice,
        array_layer_count: Some(1),
        ..Default::default()
    })
}

/// The program that builds a slice's pyramid: each level the depth nearest the body of the 2 x 2
/// texels below it (`near_pyramid.wgsl`).
pub(crate) struct Pyramid {
    pipeline: wgpu::RenderPipeline,
}

impl Pyramid {
    pub fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("near_pyramid"),
            source: wgpu::ShaderSource::Wgsl(include_str!("near_pyramid.wgsl").into()),
        });
        Self {
            pipeline: device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("near_pyramid"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vertex"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: FORMAT,
                    depth_write_enabled: true,
                    depth_compare: wgpu::CompareFunction::Always,
                    stencil: Default::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fragment"),
                    compilation_options: Default::default(),
                    targets: &[],
                }),
                multiview: None,
                cache: None,
            }),
        }
    }

    /// Builds the pyramid of `slice` in `picture`, whose first `used` texels a side are drawn.
    pub fn encode(
        &self,
        picture: &wgpu::Texture,
        slice: u32,
        used: f32,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
    ) {
        for level in 1..picture.mip_level_count() {
            let below = level_view(picture, slice, level - 1);
            let here = level_view(picture, slice, level);
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("near_pyramid"),
                layout: &self.pipeline.get_bind_group_layout(0),
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&below),
                }],
            });
            let side = (picture.width() >> level).max(1);
            // The part drawn, and the texel that takes in what is left over below it.
            let drawn = ((used / (1u32 << level) as f32).ceil() as u32 + 1).min(side);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("near_pyramid"),
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &here,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_viewport(0.0, 0.0, drawn as f32, drawn as f32, 0.0, 1.0);
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

#[cfg(test)]
mod tests;
