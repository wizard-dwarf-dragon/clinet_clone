//! GFX (normal maps): tangent-space normal maps from a loose folder (`$WOW_NORMALS`, else a
//! `NormalMaps` folder beside or inside the `WoW` folder, wherever the install is found: see
//! [`crate::map_folder`]), found by rewriting a diffuse texture's asset path:
//! `world/foo/bar@cc.blp` -> `world/foo/bar_n.png`. The folder is indexed once at startup, and a
//! handle is only made for a file that exists, since a never-loading image would stall a
//! material's bind group.
//!
//! The maps are 8-bit RGB PNGs with no mips. They load through their own loader
//! ([`NormalMapLoader`]), which builds a renormalised mip chain: unmipped, a map aliases to noise a
//! few yards out, and the static pass's texture pool keys its arrays on the mip count. Bevy picks
//! a loader by extension and `.png` is its own `ImageLoader`'s, so the asset path carries a `.nrm`
//! suffix that the `normals://` reader ([`NormalsReader`]) strips again.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

use bevy::asset::io::{
    AssetReader, AssetReaderError, AssetSourceBuilder, ErasedAssetReader, PathStream, Reader,
    VecReader,
};
use bevy::asset::{AssetLoader, LoadContext, RenderAssetUsages};
use bevy::image::Image;
use bevy::image::ImageSampler;
use bevy::prelude::*;

use bevy::render::render_resource::Extent3d;
use bevy::render::render_resource::TextureDimension;
use bevy::render::render_resource::TextureFormat;

use crate::map_folder;

/// lowercase relative path -> the path as it is on disk.
static INDEX: OnceLock<HashMap<String, String>> = OnceLock::new();
static ROOT: OnceLock<PathBuf> = OnceLock::new();
static SERVER: OnceLock<AssetServer> = OnceLock::new();
static HITS: AtomicUsize = AtomicUsize::new(0);
static MISSES: AtomicUsize = AtomicUsize::new(0);

/// The asset source, and the suffix that routes a map to [`NormalMapLoader`].
const SOURCE: &str = "normals";
const LOADER_EXT: &str = "nrm";

/// `$WOW_NORMAL_LOG=1`: print the first lookups, hits and misses, to check the path mapping.
fn log_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("WOW_NORMAL_LOG").is_ok_and(|v| v == "1"))
}

/// Register the `normals://` source and index the folder. Call before `AssetPlugin` builds.
pub fn register(app: &mut App, data_dir: &Path) {
    let Some(root) = map_folder::find("NormalMaps", "WOW_NORMALS", None, data_dir) else {
        eprintln!("normal maps: no NormalMaps folder (set WOW_NORMALS); feature idle");
        return;
    };
    let names = map_folder::index(&root, "_n.png");
    eprintln!(
        "normal maps: {} indexed under {}",
        names.len(),
        root.display()
    );
    let _ = INDEX.set(names);
    let _ = ROOT.set(root.clone());
    app.register_asset_source(
        SOURCE,
        AssetSourceBuilder::new(move || -> Box<dyn ErasedAssetReader> {
            Box::new(NormalsReader { root: root.clone() })
        }),
    );
    app.add_systems(Startup, |server: Res<AssetServer>| {
        let _ = SERVER.set(server.clone());
    });
}

/// Register [`NormalMapLoader`]; after `AssetPlugin`, like the other loaders.
pub fn register_loader(app: &mut App) {
    app.register_asset_loader(NormalMapLoader);
}

/// The `NormalMaps` folder in use, once [`register`] has found one.
pub(crate) fn root() -> Option<&'static Path> {
    ROOT.get().map(PathBuf::as_path)
}

/// The on-disk relative path of the normal map for a game texture path (`world/foo/bar.blp`, any
/// case, `\` or `/`, with or without a sampler marker), if the folder holds one.
pub fn lookup(texture_path: &str) -> Option<&'static str> {
    let index = INDEX.get()?;
    let stem = map_folder::stem_of(texture_path);
    let found = index.get(&format!("{stem}_n.png")).map(String::as_str);
    if found.is_some() {
        let n = HITS.fetch_add(1, Ordering::Relaxed);
        if log_on() && n < 15 {
            eprintln!("normal maps: hit {stem}_n.png");
        }
    } else {
        let n = MISSES.fetch_add(1, Ordering::Relaxed);
        if log_on() && n < 30 {
            eprintln!("normal maps: miss {stem}_n.png");
        }
    }
    found
}

/// The normal map for a diffuse texture handle, if its file exists. Non-sRGB, render-world only.
pub fn for_texture(texture: &Handle<Image>) -> Option<Handle<Image>> {
    let server = SERVER.get()?;
    // Composited textures (character skins) have no path, and no normal map.
    let path = texture.path()?;
    let real = lookup(path.path().to_str()?)?;
    Some(server.load(format!("{SOURCE}://{real}.{LOADER_EXT}")))
}

/// Read a normal map's PNG bytes straight off disk (the terrain packer, which builds its arrays
/// inside the ADT loader).
pub fn read_bytes(texture_path: &str) -> Option<Vec<u8>> {
    let real = lookup(texture_path)?;
    std::fs::read(ROOT.get()?.join(real)).ok()
}

/// The `normals://` reader: the folder, with the loader-routing suffix taken off the path.
struct NormalsReader {
    root: PathBuf,
}

impl AssetReader for NormalsReader {
    async fn read<'a>(&'a self, path: &'a Path) -> Result<impl Reader + 'a, AssetReaderError> {
        let not_found = || AssetReaderError::NotFound(path.to_path_buf());
        let raw = path.to_str().ok_or_else(not_found)?;
        let file = raw.strip_suffix(&format!(".{LOADER_EXT}")).unwrap_or(raw);
        let bytes = std::fs::read(self.root.join(file)).map_err(|_| not_found())?;
        Ok(VecReader::new(bytes))
    }

    async fn read_meta<'a>(&'a self, path: &'a Path) -> Result<impl Reader + 'a, AssetReaderError> {
        // No sidecar `.meta`; Bevy falls back to default meta on `NotFound`.
        Err::<VecReader, _>(AssetReaderError::NotFound(path.to_path_buf()))
    }

    async fn read_directory<'a>(
        &'a self,
        path: &'a Path,
    ) -> Result<Box<PathStream>, AssetReaderError> {
        Err(AssetReaderError::NotFound(path.to_path_buf()))
    }

    async fn is_directory<'a>(&'a self, _path: &'a Path) -> Result<bool, AssetReaderError> {
        Ok(false)
    }
}

/// Loads a `_n.png` (as `…_n.png.nrm`) into an Rgba8Unorm image with a full renormalised chain.
#[derive(Default, TypePath)]
pub struct NormalMapLoader;

impl AssetLoader for NormalMapLoader {
    type Asset = Image;
    type Settings = ();
    type Error = std::io::Error;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        ctx: &mut LoadContext<'_>,
    ) -> Result<Image, Self::Error> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        let (w, h, mut mips) = decode_chain(&bytes, None)
            .ok_or_else(|| std::io::Error::other("normal map: undecodable PNG"))?;
        // GFX (parallax): the relief map's depth rides in alpha (nothing else reads it), so the
        // static pass and models can march it without a second texture. 0 = no depth.
        let depth = ctx
            .path()
            .path()
            .to_str()
            .and_then(texture_stem)
            .and_then(crate::depth_maps::read_bytes)
            .and_then(|b| crate::depth_maps::decode_depth_chain(&b, w, h));
        put_alpha(&mut mips, depth.as_deref());
        Ok(chain_image(w, h, mips))
    }

    fn extensions(&self) -> &[&str] {
        &[LOADER_EXT]
    }
}

/// The game texture stem a `normals://` asset path names: `World/Foo/bar_n.png.nrm` ->
/// `World/Foo/bar` (the depth maps' index lowercases it).
fn texture_stem(asset_path: &str) -> Option<&str> {
    asset_path
        .strip_suffix(&format!(".{LOADER_EXT}"))
        .unwrap_or(asset_path)
        .strip_suffix("_n.png")
}

/// Write a depth chain into an RGBA chain's alpha, level by level (the layouts match); without
/// one, alpha is 0: no depth.
fn put_alpha(mips: &mut [Vec<u8>], depth: Option<&[Vec<u8>]>) {
    for (i, level) in mips.iter_mut().enumerate() {
        let d = depth
            .and_then(|d| d.get(i))
            .filter(|d| d.len() * 4 == level.len());
        for (j, px) in level.chunks_mut(4).enumerate() {
            px[3] = d.map_or(0, |d| d[j]);
        }
    }
}

/// An Rgba8Unorm image from a mip chain (level 0 first), for the render world only.
fn chain_image(w: u32, h: u32, mips: Vec<Vec<u8>>) -> Image {
    let levels = mips.len() as u32;
    let mut image = renderer_feeder::RendererFeeder::image_new_uninit(
        Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.data = Some(mips.concat());
    image.texture_descriptor.mip_level_count = levels;
    // The entity path samples it with the diffuse sampler and the static pass with its own, so
    // this one is never bound; the process policy keeps it consistent all the same.
    image.sampler =
        ImageSampler::Descriptor(crate::tex_filter::tex_filter().descriptor(true, true));
    image
}

/// Decode a normal-map PNG to RGBA8 and build its mip chain down to 1×1: each level averages the
/// 2×2 vectors under it and renormalises, so a mip is a direction, not a shortened one (which
/// would flatten the lighting at distance). `size`: resample level 0 to this square edge first
/// (nearest; the terrain array's fixed layer size). Alpha is 255 (the loader puts depth there).
pub fn decode_chain(bytes: &[u8], size: Option<u32>) -> Option<(u32, u32, Vec<Vec<u8>>)> {
    let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .ok()?
        .to_rgba8();
    let (mut w, mut h) = img.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let mut level: Vec<[f32; 3]> = img
        .pixels()
        .map(|p| {
            let v = |c: u8| f32::from(c) / 127.5 - 1.0;
            [v(p[0]), v(p[1]), v(p[2])]
        })
        .collect();
    if let Some(edge) = size {
        let mut out = Vec::with_capacity((edge * edge) as usize);
        for y in 0..edge {
            for x in 0..edge {
                let sx = (x * w / edge).min(w - 1);
                let sy = (y * h / edge).min(h - 1);
                out.push(level[(sy * w + sx) as usize]);
            }
        }
        level = out;
        w = edge;
        h = edge;
    }
    let (w0, h0) = (w, h);
    let mut mips = vec![encode(&level)];
    while w > 1 || h > 1 {
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let mut next = Vec::with_capacity((nw * nh) as usize);
        for y in 0..nh {
            for x in 0..nw {
                let mut s = [0.0f32; 3];
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let sx = (x * 2 + dx).min(w - 1);
                    let sy = (y * 2 + dy).min(h - 1);
                    let v = level[(sy * w + sx) as usize];
                    s = [s[0] + v[0], s[1] + v[1], s[2] + v[2]];
                }
                next.push(s);
            }
        }
        level = next;
        w = nw;
        h = nh;
        mips.push(encode(&level));
    }
    Some((w0, h0, mips))
}

/// Renormalise and pack vectors as RGBA8 (`[-1, 1]` -> `[0, 255]`), alpha 255. A zero vector (a
/// level averaged flat out) packs as straight up.
fn encode(level: &[[f32; 3]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(level.len() * 4);
    for v in level {
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        let n = if l > 1e-6 {
            [v[0] / l, v[1] / l, v[2] / l]
        } else {
            [0.0, 0.0, 1.0]
        };
        for c in n {
            out.push(((c * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8);
        }
        out.push(255);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 3]) -> Vec<u8> {
        let img = image::RgbImage::from_fn(w, h, |x, y| image::Rgb(f(x, y)));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn the_chain_reaches_one_texel_and_stays_unit_length() {
        // A checker of two opposite tilts: level 1 averages them to straight up.
        let bytes = png(8, 4, |x, y| {
            if (x + y) % 2 == 0 {
                [218, 128, 218]
            } else {
                [37, 128, 218]
            }
        });
        let (w, h, mips) = decode_chain(&bytes, None).unwrap();
        assert_eq!((w, h), (8, 4));
        assert_eq!(mips.len(), 4, "8x4, 4x2, 2x1, 1x1");
        assert_eq!(mips[3].len(), 4);
        let up = &mips[1][..4];
        assert!(
            up[0].abs_diff(128) <= 1 && up[2] == 255,
            "flat after averaging: {up:?}"
        );
        for px in mips[0].chunks(4) {
            let v: Vec<f32> = px[..3]
                .iter()
                .map(|c| f32::from(*c) / 127.5 - 1.0)
                .collect();
            let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            assert!((l - 1.0).abs() < 0.02, "{px:?} has length {l}");
        }
    }

    #[test]
    fn the_stem_comes_off_the_asset_path() {
        assert_eq!(
            texture_stem("World/Foo/Bar_n.png.nrm"),
            Some("World/Foo/Bar")
        );
        assert_eq!(texture_stem("World/Foo/Bar.png"), None);
    }

    #[test]
    fn depth_fills_alpha_and_no_depth_is_zero() {
        let mut mips = vec![vec![1u8; 16], vec![1u8; 4]];
        put_alpha(&mut mips, Some(&[vec![7, 8, 9, 10], vec![11]]));
        assert_eq!(mips[0], [1, 1, 1, 7, 1, 1, 1, 8, 1, 1, 1, 9, 1, 1, 1, 10]);
        assert_eq!(mips[1][3], 11);
        put_alpha(&mut mips, None);
        assert!(mips.iter().all(|l| l.chunks(4).all(|p| p[3] == 0)));
    }

    #[test]
    fn a_resampled_chain_is_the_requested_square() {
        let bytes = png(64, 32, |_, _| [128, 128, 255]);
        let (w, h, mips) = decode_chain(&bytes, Some(256)).unwrap();
        assert_eq!((w, h), (256, 256));
        assert_eq!(mips.len(), 9);
        assert_eq!(mips[0].len(), 256 * 256 * 4);
    }
}
