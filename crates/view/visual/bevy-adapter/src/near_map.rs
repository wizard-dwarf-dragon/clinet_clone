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
use render_records::{SkySource, WindState};

use crate::near_slices::{Body, Quality, Slice, LEVELS, MARGIN, PICTURE_TEXELS, SLICES};
use crate::picker::EYE_LIST;
use crate::sky_visibility::Eye;

pub(crate) const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// What a shader needs to ask the near map: made once at start-up and bound by every surface.
#[derive(Resource, Clone, ExtractResource)]
pub struct NearMap {
    /// The depth pictures, each with its pyramid as the smaller levels: layer `i` is slice `i`'s kept
    /// picture of the still things, layer `SLICES + i` a copy of it with the movers drawn on top.
    /// Greater is nearer the body; its sampler compares.
    pub depth: Handle<Image>,
    /// Where each slice is, which body it holds, and the frame's wind ([`Shown`]), rewritten in
    /// place every frame.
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
    /// The frame's wind: the one copy on the graphics card, for the leaves and grass in the picture
    /// and for the leaves' shadows.
    pub wind: Wind,
    /// From a place measured from the eye to the camera's picture (`sky_visibility.rs`).
    pub eye_clip: [[f32; 4]; 4],
    /// The part of the sky visibility's picture in use, in texels.
    pub sky_used: [f32; 2],
    /// 0: nobody asked how much of the sky is seen, and every point sees all of it.
    pub sky_asked: u32,
    pub unused: u32,
}

/// The wind as the shaders read it (`wind_hook.wgsl`'s `Wind`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Wind {
    direction: [f32; 2],
    prevailing: f32,
    gust: f32,
    travelled: f32,
    grass_sway: f32,
    leaf_sway: f32,
    unused: f32,
}

impl From<WindState> for Wind {
    fn from(w: WindState) -> Self {
        Self {
            direction: w.direction,
            prevailing: w.prevailing,
            gust: w.gust,
            travelled: w.travelled,
            grass_sway: w.grass_sway,
            leaf_sway: w.leaf_sway,
            unused: 0.0,
        }
    }
}

/// The farthest `wind_hook.wgsl`'s `tree_offset` moves a leaf (yards), in the hardest gust at the
/// tallest crown: every wave of it at its peak at once.
pub(crate) fn widest_sway(leaf_sway: f32) -> f32 {
    const CROWN: f32 = 1.3;
    const GUST: f32 = 1.25;
    const ROLL: f32 = 1.05;
    let along = 0.08 + 0.20 + 0.03;
    let level = Vec2::new(along, 0.08).length() * CROWN * GUST * ROLL * leaf_sway;
    // It dips as it leans.
    Vec2::new(level, 0.15 * level * level).length()
}

impl Shown {
    pub fn new(
        slices: [Slice; SLICES],
        eye: [f32; 3],
        body: Body,
        source: &SkySource,
        quality: Quality,
        wind: WindState,
    ) -> Self {
        Self {
            slices,
            eye,
            body: body as u32,
            width: 2.0 * (source.angular_size * 0.5).to_radians().tan(),
            used: quality.texels * (1.0 + MARGIN) / PICTURE_TEXELS,
            taps: quality.taps,
            movers: 0,
            wind: wind.into(),
            ..Default::default()
        }
    }

    /// The same, with where the camera's own picture is asked for it.
    pub fn seen_by(self, eye: Option<&Eye>) -> Self {
        let Some(eye) = eye else { return self };
        Self {
            eye_clip: eye.clip().to_cols_array_2d(),
            sky_used: eye.used(),
            sky_asked: 1,
            ..self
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
    /// Bytes from a vertex's start to its texture coordinate; a mesh without one casts no cutout.
    pub uv: Option<u64>,
    /// Bytes from a vertex's start to its four bones and to their weights, in a posed shape.
    pub bones: Option<(u64, u64)>,
    pub indices: wgpu::IndexFormat,
}

/// The solid shapes or the cutouts of one block, and their part of every draw list.
pub(crate) struct PartDraws {
    /// Which part: twice the block's number, one more for its cutouts.
    pub number: u32,
    pub cutouts: bool,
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
    pub materials: &'a wgpu::Buffer,
    /// The posed objects' bones; `None` while nothing is posed.
    pub bones: Option<&'a wgpu::Buffer>,
    pub draws: &'a wgpu::Buffer,
    pub counts: &'a wgpu::Buffer,
    /// Draws each slice has room for.
    pub room: u32,
    /// Parts each slice counts.
    pub parts: u32,
}

/// Where a list is drawn: a picture, the texels of it in use, and whether it is wiped first.
struct Target<'a> {
    view: &'a wgpu::TextureView,
    used: [f32; 2],
    clear: bool,
}

/// The program that draws the near map.
pub(crate) struct NearMapPass {
    shader: wgpu::ShaderModule,
    slice_layout: wgpu::BindGroupLayout,
    layout: wgpu::PipelineLayout,
    pipelines: HashMap<Lie, wgpu::RenderPipeline>,
    /// `None` where the card cannot choose among many textures while it follows a list.
    cutouts: Option<Cutouts>,
    /// Each slice's own number, as its draws read it.
    numbers: wgpu::Buffer,
    number_step: u32,
    /// Stands in for the bones while nothing is posed.
    no_bones: wgpu::Buffer,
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

    /// What it asks besides, to draw cutouts.
    #[cfg(test)]
    pub fn cutouts_need() -> wgpu::Features {
        Cutouts::needs()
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
                storage(3, false, 0),
                storage(4, false, 0),
            ],
        });
        let number_step = device.limits().min_uniform_buffer_offset_alignment.max(16);
        let numbers = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("near_map_slice_numbers"),
            // The last is the camera's.
            size: u64::from(number_step) * (SLICES as u64 + 1),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        for i in 0..=SLICES as u32 {
            let at = u64::from(i * number_step);
            queue.write_buffer(&numbers, at, bytemuck::bytes_of(&[i, 0, 0, 0]));
        }
        let cutouts = Cutouts::new(&slice_layout, device);
        // The parts of the text a card without texture arrays would refuse are left out with them.
        let own = include_str!("near_map.wgsl");
        let own = if cutouts.is_some() {
            own.to_owned()
        } else {
            without_cutouts(own)
        };
        Some(Self {
            shader: device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("near_map"),
                source: wgpu::ShaderSource::Wgsl(format!("{}\n{own}", sway_law()).into()),
            }),
            cutouts,
            layout: device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("near_map"),
                bind_group_layouts: &[&slice_layout],
                push_constant_ranges: &[],
            }),
            slice_layout,
            pipelines: HashMap::default(),
            numbers,
            number_step,
            no_bones: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("near_map_no_bones"),
                size: 16,
                usage: wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            }),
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

    /// How many textures cutouts can be cut to.
    pub fn texture_room(&self) -> u32 {
        self.cutouts.as_ref().map_or(0, |c| c.most)
    }

    /// Follows the lists to their end, as on a card that cannot read how long they are.
    #[cfg(test)]
    pub fn follow_to_the_end(&mut self) {
        self.counted = false;
    }

    /// Draws the still things of each slice of `picture` in `redraw` (bit `i` for slice `i`) into
    /// its kept picture, then its pyramid; then, for each slice in `movers`, copies the kept picture
    /// to the shown one, draws the movers on top and builds that pyramid. `textures` are the world
    /// table's, by row; `texels` is what a slice needs at this quality. Returns what the draws read,
    /// for [`Self::draw_eye`].
    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &mut self,
        lists: &Lists,
        parts: &[PartDraws],
        textures: Vec<Option<Sampled>>,
        slices: &wgpu::Buffer,
        picture: &wgpu::Texture,
        redraw: u32,
        movers: u32,
        texels: f32,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
    ) -> wgpu::BindGroup {
        if let Some(cutouts) = &mut self.cutouts {
            cutouts.bind(textures, &self.slice_layout, device);
        }
        for part in parts.iter().filter(|p| p.room > 0) {
            match &mut self.cutouts {
                Some(c) if part.cutouts => {
                    if !c.pipelines.contains_key(&part.lie) {
                        let made = pipeline(&self.shader, &c.layout, part.lie, true, device);
                        c.pipelines.insert(part.lie, made);
                    }
                }
                _ if part.cutouts => {}
                _ => {
                    if !self.pipelines.contains_key(&part.lie) {
                        let made = pipeline(&self.shader, &self.layout, part.lie, false, device);
                        self.pipelines.insert(part.lie, made);
                    }
                }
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
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: lists.materials.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: (lists.bones.unwrap_or(&self.no_bones)).as_entire_binding(),
                },
            ],
        });
        // A slice is drawn with its margin, at the same texel.
        let used = texels * (1.0 + MARGIN);
        for slice in (0..SLICES as u32).filter(|i| redraw & (1 << i) != 0) {
            let to = Target {
                view: &level_view(picture, slice, 0),
                used: [used, used],
                clear: true,
            };
            self.draw_list(lists, parts, &group, slice, slice, to, encoder);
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
            let to = Target {
                view: &level_view(picture, shown, 0),
                used: [used, used],
                clear: false,
            };
            self.draw_list(lists, parts, &group, slice, shown, to, encoder);
            self.pyramid.encode(picture, shown, used, device, encoder);
        }
        group
    }

    /// Draws the depth of what the camera sees into the first `used` texels of `view`; `group` is
    /// what [`Self::encode`] returned this frame.
    pub fn draw_eye(
        &self,
        lists: &Lists,
        parts: &[PartDraws],
        group: &wgpu::BindGroup,
        view: &wgpu::TextureView,
        used: [f32; 2],
        encoder: &mut wgpu::CommandEncoder,
    ) {
        let to = Target {
            view,
            used,
            clear: true,
        };
        self.draw_list(lists, parts, group, SLICES as u32, EYE_LIST, to, encoder);
    }

    /// Draws list `list` as seen from slice `number` (or, for the number after the slices', from the
    /// camera) into `to`. A slice has two lists: its still things, and `SLICES` on, its movers.
    #[allow(clippy::too_many_arguments)]
    fn draw_list(
        &self,
        lists: &Lists,
        parts: &[PartDraws],
        group: &wgpu::BindGroup,
        number: u32,
        list: u32,
        to: Target,
        encoder: &mut wgpu::CommandEncoder,
    ) {
        let load = if to.clear {
            wgpu::LoadOp::Clear(0.0)
        } else {
            wgpu::LoadOp::Load
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("near_map"),
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: to.view,
                depth_ops: Some(wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_viewport(0.0, 0.0, to.used[0], to.used[1], 0.0, 1.0);
        pass.set_bind_group(0, group, &[number * self.number_step]);
        // The solid shapes first: a card behind one is then not looked at.
        let solid = parts.iter().filter(|p| !p.cutouts);
        for block in solid.chain(parts.iter().filter(|p| p.cutouts)) {
            if block.room == 0 {
                continue;
            }
            if block.cutouts {
                let Some((cutouts, textures)) =
                    (self.cutouts.as_ref()).and_then(|c| Some((c, c.group.as_ref()?)))
                else {
                    continue;
                };
                pass.set_pipeline(&cutouts.pipelines[&block.lie]);
                pass.set_bind_group(1, textures, &[]);
            } else {
                pass.set_pipeline(&self.pipelines[&block.lie]);
            }
            pass.set_vertex_buffer(0, block.vertices.slice(..));
            pass.set_index_buffer(block.indices.slice(..), block.lie.indices);
            let first = u64::from(list * lists.room + block.first) * crate::picker::DRAW_BYTES;
            if self.counted {
                let count = u64::from(list * lists.parts + block.number) * 4;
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
}

/// The sway law's text for a shader compiled without Bevy's imports.
pub(crate) fn sway_law() -> &'static str {
    let text = include_str!("wind_hook.wgsl");
    text.split_once("#define_import_path benilla::wind_hook\n")
        .map_or(text, |(_credits, law)| law)
}

/// `near_map.wgsl` with nothing in it about cutouts.
fn without_cutouts(text: &str) -> String {
    let solid = text.split("struct Card {").next().unwrap_or(text);
    (solid.lines())
        .filter(|l| !l.starts_with("@group(1)"))
        .flat_map(|l| [l, "\n"])
        .collect()
}

/// The program that draws shapes lying in memory as `lie`: solid ones by their depth alone, cutouts
/// through their texture.
fn pipeline(
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    lie: Lie,
    cutouts: bool,
    device: &wgpu::Device,
) -> wgpu::RenderPipeline {
    let mut attributes = vec![wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x3,
        offset: lie.position,
        shader_location: 0,
    }];
    if let Some(offset) = lie.uv.filter(|_| cutouts) {
        attributes.push(wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x2,
            offset,
            shader_location: 1,
        });
    }
    if let Some((joints, weights)) = lie.bones {
        attributes.extend([
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Uint16x4,
                offset: joints,
                shader_location: 2,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: weights,
                shader_location: 3,
            },
        ]);
    }
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("near_map"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(match (cutouts, lie.bones.is_some()) {
                (false, false) => "vertex",
                (false, true) => "posed_vertex",
                (true, false) => "card_vertex",
                (true, true) => "posed_card_vertex",
            }),
            compilation_options: Default::default(),
            buffers: &[wgpu::VertexBufferLayout {
                array_stride: lie.stride,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &attributes,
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
        fragment: cutouts.then_some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("card_fragment"),
            compilation_options: Default::default(),
            targets: &[],
        }),
        multiview: None,
        cache: None,
    })
}

/// A texture on the graphics card, and the way it is read.
pub(crate) type Sampled = (wgpu::TextureView, wgpu::Sampler);

/// What the cutouts are drawn with: every texture of the world table in one list, so that one draw
/// command still draws every cutout of a block.
struct Cutouts {
    /// The most textures the card takes in one list.
    most: u32,
    /// How many the list has room for now; it grows with the world.
    room: u32,
    textures_layout: wgpu::BindGroupLayout,
    layout: wgpu::PipelineLayout,
    pipelines: HashMap<Lie, wgpu::RenderPipeline>,
    /// The textures in the list, by row, and the list.
    bound: Vec<Option<Sampled>>,
    group: Option<wgpu::BindGroup>,
    /// Stands in a row with no texture: see-through all over.
    blank: Sampled,
}

impl Cutouts {
    fn needs() -> wgpu::Features {
        wgpu::Features::TEXTURE_BINDING_ARRAY
            | wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING
    }

    fn new(slice_layout: &wgpu::BindGroupLayout, device: &wgpu::Device) -> Option<Self> {
        if !device.features().contains(Self::needs()) {
            return None;
        }
        let limits = device.limits();
        let most = (limits.max_binding_array_elements_per_shader_stage / 2)
            .min(limits.max_binding_array_sampler_elements_per_shader_stage);
        let room = most.min(256);
        if room == 0 {
            return None;
        }
        // Never written, so all zero: see-through.
        let blank = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("near_map_no_texture"),
            size: wgpu::Extent3d::default(),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let textures_layout = Self::textures_layout(room, device);
        Some(Self {
            most,
            room,
            layout: Self::pipeline_layout(slice_layout, &textures_layout, device),
            textures_layout,
            pipelines: HashMap::default(),
            bound: Vec::new(),
            group: None,
            blank: (
                blank.create_view(&Default::default()),
                device.create_sampler(&Default::default()),
            ),
        })
    }

    fn pipeline_layout(
        slice_layout: &wgpu::BindGroupLayout,
        textures_layout: &wgpu::BindGroupLayout,
        device: &wgpu::Device,
    ) -> wgpu::PipelineLayout {
        device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("near_map_cutouts"),
            bind_group_layouts: &[slice_layout, textures_layout],
            push_constant_ranges: &[],
        })
    }

    fn textures_layout(room: u32, device: &wgpu::Device) -> wgpu::BindGroupLayout {
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: std::num::NonZeroU32::new(room),
        };
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("near_map_textures"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(
                    1,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
            ],
        })
    }

    /// Puts `textures` in the list, when they are not the ones in it already.
    fn bind(
        &mut self,
        mut textures: Vec<Option<Sampled>>,
        slice_layout: &wgpu::BindGroupLayout,
        device: &wgpu::Device,
    ) {
        textures.truncate(self.most as usize);
        if self.group.is_some() && textures == self.bound {
            return;
        }
        let needed = textures.len() as u32;
        if needed > self.room {
            self.room = needed.next_power_of_two().min(self.most);
            self.textures_layout = Self::textures_layout(self.room, device);
            self.layout = Self::pipeline_layout(slice_layout, &self.textures_layout, device);
            self.pipelines.clear();
        }
        let row = |i: usize| (textures.get(i).and_then(Option::as_ref)).unwrap_or(&self.blank);
        let rows = 0..self.room as usize;
        let views: Vec<_> = rows.clone().map(|i| &row(i).0).collect();
        let samplers: Vec<_> = rows.map(|i| &row(i).1).collect();
        self.group = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("near_map_textures"),
            layout: &self.textures_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureViewArray(&views),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::SamplerArray(&samplers),
                },
            ],
        }));
        self.bound = textures;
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
