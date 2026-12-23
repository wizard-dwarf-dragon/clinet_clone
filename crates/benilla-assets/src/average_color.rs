//! A surface's average colour: the share of red, green and blue light it sends back
//! (`MaterialData::average_color`), worked out once, when its texture loads.

use std::collections::HashMap;

use bevy::asset::{AssetEvent, AssetEventSystems, AssetId, Assets};
use bevy::image::Image;
use bevy::prelude::*;
use bevy::render::render_resource::{TextureDimension, TextureFormat};
use formats::{BlpMipChain, BlpTexels};

/// A picture this small, or the smallest one above it, stands for the whole texture.
const SMALL_EDGE: u32 = 16;
/// At most this many texels of it are read.
const MOST_TEXELS: usize = 1024;
/// A cutout keeps the texels with at least this much alpha.
const KEPT_ALPHA: u8 = 128;

/// One sRGB byte as linear light.
fn linear(byte: u8) -> f32 {
    let c = f32::from(byte) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// An sRGB colour as linear light.
pub(crate) fn linear_color(bytes: [u8; 3]) -> [f32; 3] {
    bytes.map(linear)
}

/// A texture's average colour, in linear light.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Average {
    /// Over all of it.
    whole: [f32; 3],
    /// Over what a cutout keeps of it.
    kept: [f32; 3],
}

/// The average of RGBA8 texels; `None` where there are none.
fn average_texels(rgba: &[u8]) -> Option<Average> {
    let texels = rgba.as_chunks::<4>().0;
    let step = texels.len().div_ceil(MOST_TEXELS).max(1);
    let over = |least: u8| {
        let (mut sum, mut count) = ([0.0f32; 3], 0u32);
        for [r, g, b, a] in texels.iter().step_by(step) {
            if *a >= least {
                for (s, c) in sum.iter_mut().zip([*r, *g, *b]) {
                    *s += linear(c);
                }
                count += 1;
            }
        }
        (count > 0).then(|| sum.map(|s| s / count as f32))
    };
    let whole = over(0)?;
    Some(Average {
        whole,
        kept: over(KEPT_ALPHA).unwrap_or(whole),
    })
}

/// The average colour of all of a texture, as stored.
pub(crate) fn average_of_chain(chain: &BlpMipChain) -> Option<[f32; 3]> {
    let small = |i: &usize| {
        let (w, h) = chain.mip_size(*i as u32);
        w.min(h) >= SMALL_EDGE
    };
    let level = (0..chain.mips.len()).rev().find(small).unwrap_or(0);
    let (w, h) = chain.mip_size(level as u32);
    let texels = formats::decode_texels(chain.texels, w, h, chain.mips.get(level)?);
    average_texels(&texels).map(|a| a.whole)
}

/// The average colour of an image that still holds its texels; `None` for one that does not (a
/// picture drawn on the graphics card), or that is not a plain flat colour texture.
fn average_of_image(image: &Image) -> Option<Average> {
    let d = &image.texture_descriptor;
    let texels = match d.format.remove_srgb_suffix() {
        TextureFormat::Bc1RgbaUnorm => BlpTexels::Bc1,
        TextureFormat::Bc2RgbaUnorm => BlpTexels::Bc2,
        TextureFormat::Bc3RgbaUnorm => BlpTexels::Bc3,
        TextureFormat::Rgba8Unorm => BlpTexels::Rgba8Unorm,
        _ => return None,
    };
    if d.dimension != TextureDimension::D2 || d.size.depth_or_array_layers != 1 {
        return None;
    }
    let data = image.data.as_ref()?;
    let (mut start, mut best) = (0, None);
    for level in 0..d.mip_level_count {
        let (w, h) = (
            (d.size.width >> level).max(1),
            (d.size.height >> level).max(1),
        );
        if level > 0 && w.min(h) < SMALL_EDGE {
            break;
        }
        let end = start + texels.level_bytes(w, h);
        best = Some((w, h, data.get(start..end)?));
        start = end;
    }
    let (w, h, bytes) = best?;
    average_texels(&formats::decode_texels(texels, w, h, bytes))
}

/// The average colour of every texture loaded.
#[derive(Resource, Default)]
pub struct AverageColors(HashMap<AssetId<Image>, Average>);

impl AverageColors {
    /// This texture's average colour, of only what is kept for a `cutout`; `None` until it has
    /// loaded.
    pub fn of(&self, texture: AssetId<Image>, cutout: bool) -> Option<[f32; 3]> {
        let a = self.0.get(&texture)?;
        Some(if cutout { a.kept } else { a.whole })
    }
}

/// Reads each texture that arrived, before its texels leave for the graphics card (at the frame's
/// extraction).
fn read_new_textures(
    mut events: MessageReader<AssetEvent<Image>>,
    images: Res<Assets<Image>>,
    mut colors: ResMut<AverageColors>,
) {
    for event in events.read() {
        match event {
            AssetEvent::Added { id } | AssetEvent::Modified { id } => {
                let Some(image) = images.get(*id) else {
                    continue;
                };
                match average_of_image(image) {
                    Some(c) => {
                        colors.0.insert(*id, c);
                    }
                    // Its texels are gone if only its sampler changed; what is known stays.
                    None => {
                        colors.0.entry(*id).or_insert(Average {
                            whole: [1.0; 3],
                            kept: [1.0; 3],
                        });
                    }
                }
            }
            AssetEvent::Removed { id } => {
                colors.0.remove(id);
            }
            _ => {}
        }
    }
}

/// Keeps [`AverageColors`].
pub(crate) struct AverageColorsPlugin;

impl Plugin for AverageColorsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<AverageColors>()
            .add_systems(PostUpdate, read_new_textures.after(AssetEventSystems));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_average_is_of_light_and_leaves_out_what_is_cut_away() {
        // Half black, half white sends back half the light, not the light of middle grey.
        let half = average_texels(&[0, 0, 0, 255, 255, 255, 255, 255])
            .unwrap()
            .whole;
        assert!(half.iter().all(|c| (c - 0.5).abs() < 1e-6), "{half:?}");
        let leaf = average_texels(&[255, 0, 0, 255, 0, 255, 0, 0]).unwrap();
        assert_eq!(leaf.kept, [1.0, 0.0, 0.0]);
        assert_eq!(leaf.whole, [0.5, 0.5, 0.0]);
        // A mask that would cut away all of it says nothing of its colour.
        assert_eq!(average_texels(&[255, 255, 255, 0]).unwrap().kept, [1.0; 3]);
        assert_eq!(average_texels(&[]), None);
    }

    #[test]
    fn a_texture_is_read_from_a_small_picture_of_itself() {
        // 64 x 64 in white, its smaller pictures in black: the 16 x 16 one is read.
        let sizes = [64u32, 32, 16, 8];
        let data: Vec<Vec<u8>> = (sizes.iter())
            .map(|&w| [u8::from(w == 64) * 255, 0, 0, 255].repeat((w * w) as usize))
            .collect();
        let chain = BlpMipChain {
            width: 64,
            height: 64,
            texels: BlpTexels::Rgba8Unorm,
            mips: data,
        };
        assert_eq!(average_of_chain(&chain), Some([0.0; 3]));
        let image = crate::blp::world_art_image(crate::for_upload(chain), (true, true));
        assert_eq!(average_of_image(&image).unwrap().whole, [0.0; 3]);
    }
}
