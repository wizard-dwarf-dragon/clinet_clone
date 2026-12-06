//! GFX (normal maps): tangent-space normal maps from a loose folder ([`find_root`]: `$WOW_NORMALS`,
//! else a `NormalMaps` folder beside or inside the `WoW` folder, wherever the install is found),
//! found by rewriting a diffuse texture's asset path:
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
use bevy::image::{Image, ImageSampler};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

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

fn walk(root: &Path, dir: &Path, out: &mut HashMap<String, String>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(root, &p, out);
        } else if let Ok(rel) = p.strip_prefix(root) {
            let real = rel.to_string_lossy().replace('\\', "/");
            if real.to_ascii_lowercase().ends_with("_n.png") {
                out.insert(real.to_ascii_lowercase(), real);
            }
        }
    }
}

/// Every place the `NormalMaps` folder may be, in order: `$WOW_NORMALS` if set (set and empty
/// means none), else `NormalMaps` and `../NormalMaps` around each of the install search's
/// folders ([`benilla_formats::search_bases`]), then beside the `Data` dir in use. All relative to
/// where the game and its install are: no fixed path.
fn candidates(env: Option<PathBuf>, bases: Vec<PathBuf>, data_dir: &Path) -> Vec<PathBuf> {
    if let Some(p) = env {
        // An explicit choice stands alone, so a wrong one is reported, not silently replaced.
        return if p.as_os_str().is_empty() {
            Vec::new()
        } else {
            vec![p]
        };
    }
    let mut out = Vec::new();
    for base in bases {
        out.push(base.join("NormalMaps"));
        out.push(base.join("../NormalMaps"));
    }
    // `..` and not `parent()`: through a linked `WoW` folder the OS resolves `..` where the link
    // points, which is where the maps sit beside the real install.
    out.push(data_dir.join("../NormalMaps"));
    out.push(data_dir.join("../../NormalMaps"));
    let mut seen = std::collections::HashSet::new();
    out.retain(|p| seen.insert(p.clone()));
    out
}

/// The `NormalMaps` folder to use, if any ([`candidates`], first that exists).
pub fn find_root(data_dir: &Path) -> Option<PathBuf> {
    candidates(
        std::env::var_os("WOW_NORMALS").map(PathBuf::from),
        benilla_formats::search_bases(),
        data_dir,
    )
    .into_iter()
    .find(|p| p.is_dir())
}

/// Register the `normals://` source and index the folder. Call before `AssetPlugin` builds.
pub fn register(app: &mut App, data_dir: &Path) {
    let Some(root) = find_root(data_dir) else {
        eprintln!("normal maps: no NormalMaps folder (set WOW_NORMALS); feature idle");
        return;
    };
    // `..` from a search rung reads badly in the log line; the canonical path is the real one.
    let root = root.canonicalize().unwrap_or(root);
    let mut names = HashMap::new();
    walk(&root, &root, &mut names);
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

/// The on-disk relative path of the normal map for a game texture path (`world/foo/bar.blp`, any
/// case, `\` or `/`, with or without a sampler marker), if the folder holds one.
pub fn lookup(texture_path: &str) -> Option<&'static str> {
    let index = INDEX.get()?;
    let stem = stem_of(texture_path);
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

/// A game texture path as the index keys it: lower case, `/`, no `.blp`, no sampler marker
/// (`World\Foo\Bar@cc.blp` -> `world/foo/bar`).
fn stem_of(texture_path: &str) -> String {
    let p = texture_path.replace('\\', "/").to_ascii_lowercase();
    let stem = p.strip_suffix(".blp").unwrap_or(&p);
    match stem.rsplit_once('@') {
        Some((base, "rc" | "cr" | "cc")) => base,
        _ => stem,
    }
    .to_string()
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

/// GFX (height blend): the raw PNG bytes of the height map beside a texture's normal map (the
/// same name with `_h.png` for `_n.png`), if both exist. Not counted as a lookup hit or miss.
pub fn read_height_bytes(texture_path: &str) -> Option<Vec<u8>> {
    let index = INDEX.get()?;
    let real = index.get(&format!("{}_n.png", stem_of(texture_path)))?;
    let cut = real.len().checked_sub("_n.png".len())?;
    std::fs::read(ROOT.get()?.join(format!("{}_h.png", &real[..cut]))).ok()
}

/// GFX (height blend): the spread (standard deviation, of 255) every height map is stretched to...
const HEIGHT_SPREAD: f32 = 40.0;
/// ...but by no more than this, so a near-flat map stays near-flat.
const HEIGHT_MAX_GAIN: f32 = 4.0;

/// GFX (height blend): a grey height map, normalised (centred on 128, a common spread), as `size`² (bilinear, so a 128² map does not step)
/// plus box-filtered mips down to 1², one byte per texel, `0` low and `255` high.
pub fn decode_height_chain(bytes: &[u8], size: u32) -> Option<Vec<Vec<u8>>> {
    let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .ok()?
        .to_luma8();
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 || size == 0 {
        return None;
    }
    let at = |x: u32, y: u32| f32::from(img.get_pixel(x % w, y % h)[0]);
    let mut level: Vec<f32> = Vec::with_capacity((size * size) as usize);
    for y in 0..size {
        for x in 0..size {
            // Texel centres, wrapping: the maps tile.
            let fx = ((x as f32 + 0.5) * w as f32 / size as f32 - 0.5).rem_euclid(w as f32);
            let fy = ((y as f32 + 0.5) * h as f32 / size as f32 - 0.5).rem_euclid(h as f32);
            let (x0, y0) = (fx.floor() as u32, fy.floor() as u32);
            let (tx, ty) = (fx.fract(), fy.fract());
            let top = at(x0, y0) * (1.0 - tx) + at(x0 + 1, y0) * tx;
            let bottom = at(x0, y0 + 1) * (1.0 - tx) + at(x0 + 1, y0 + 1) * tx;
            level.push(top * (1.0 - ty) + bottom * ty);
        }
    }
    // The maps are not on one scale (they read as brightness: solid snow is ~0.95 everywhere
    // with almost no detail, a cobble road ~0.37), so a raw comparison lets one texture swamp
    // the other and the edge follows the paint map in blobs. Each map is re-centred on mid-grey
    // and stretched to a common spread, so only its own bumps and dips decide the edge; the
    // gain is capped so a near-flat map does not turn its noise into relief.
    let n = level.len() as f32;
    let mean = level.iter().sum::<f32>() / n;
    let sd = (level.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / n).sqrt();
    let gain = (HEIGHT_SPREAD / sd.max(1e-3)).min(HEIGHT_MAX_GAIN);
    for v in &mut level {
        *v = 128.0 + (*v - mean) * gain;
    }
    let pack = |l: &[f32]| {
        l.iter()
            .map(|v| v.round().clamp(0.0, 255.0) as u8)
            .collect()
    };
    let mut mips: Vec<Vec<u8>> = vec![pack(&level)];
    let mut edge = size;
    while edge > 1 {
        let next_edge = edge / 2;
        let mut next = Vec::with_capacity((next_edge * next_edge) as usize);
        for y in 0..next_edge {
            for x in 0..next_edge {
                let i = |dx: u32, dy: u32| level[((y * 2 + dy) * edge + x * 2 + dx) as usize];
                next.push((i(0, 0) + i(1, 0) + i(0, 1) + i(1, 1)) * 0.25);
            }
        }
        level = next;
        edge = next_edge;
        mips.push(pack(&level));
    }
    Some(mips)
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
        _ctx: &mut LoadContext<'_>,
    ) -> Result<Image, Self::Error> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        let (w, h, mips) = decode_chain(&bytes, None)
            .ok_or_else(|| std::io::Error::other("normal map: undecodable PNG"))?;
        Ok(chain_image(w, h, mips))
    }

    fn extensions(&self) -> &[&str] {
        &[LOADER_EXT]
    }
}

/// An Rgba8Unorm image from a mip chain (level 0 first), for the render world only.
fn chain_image(w: u32, h: u32, mips: Vec<Vec<u8>>) -> Image {
    let levels = mips.len() as u32;
    let mut image = Image::new_uninit(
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
/// (nearest; the terrain array's fixed layer size). Alpha is 255.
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

    #[test]
    fn a_height_chain_is_the_requested_square_down_to_one_texel() {
        let mut png = Vec::new();
        let img =
            image::GrayImage::from_fn(4, 4, |x, _| image::Luma([if x < 2 { 0 } else { 255 }]));
        image::DynamicImage::ImageLuma8(img)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let mips = decode_height_chain(&png, 8).expect("decodes");
        assert_eq!(mips.len(), 4, "8, 4, 2, 1");
        assert_eq!(mips[0].len(), 64);
        assert_eq!(mips[3].len(), 1);
        // Left half low, right half high, and the 1x1 is mid-grey (normalised).
        assert!(mips[0][1] < 128 && mips[0][5] > 128, "{:?}", &mips[0][..8]);
        assert!((120..=136).contains(&mips[3][0]), "{}", mips[3][0]);
    }

    /// A bright, nearly flat map (solid snow) and a dark, bumpy one (a cobble road) both land
    /// on mid-grey, so neither swamps the other where they meet.
    #[test]
    fn height_maps_are_centred_so_no_texture_always_wins() {
        let png_of = |f: &dyn Fn(u32, u32) -> u8| {
            let mut png = Vec::new();
            let img = image::GrayImage::from_fn(16, 16, |x, y| image::Luma([f(x, y)]));
            image::DynamicImage::ImageLuma8(img)
                .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
                .unwrap();
            png
        };
        let snow = decode_height_chain(&png_of(&|x, _| 240 + (x % 2) as u8 * 3), 16).unwrap();
        let road = decode_height_chain(&png_of(&|x, y| 60 + ((x + y) % 4) as u8 * 15), 16).unwrap();
        let mean = |l: &[u8]| l.iter().map(|&v| f32::from(v)).sum::<f32>() / l.len() as f32;
        assert!(
            (mean(&snow[0]) - 128.0).abs() < 3.0,
            "snow {}",
            mean(&snow[0])
        );
        assert!(
            (mean(&road[0]) - 128.0).abs() < 3.0,
            "road {}",
            mean(&road[0])
        );
        let spread = |l: &[u8]| *l.iter().max().unwrap() - *l.iter().min().unwrap();
        assert!(
            spread(&snow[0]) < spread(&road[0]),
            "the flat map stays flatter"
        );
    }

    #[test]
    fn normal_maps_are_looked_for_around_every_base_then_beside_data_only() {
        let c = candidates(
            None,
            vec!["/g".into(), "/w".into()],
            Path::new("/srv/x/WoW/Data"),
        );
        assert_eq!(c[0], PathBuf::from("/g/NormalMaps"));
        assert_eq!(c[1], PathBuf::from("/g/../NormalMaps"));
        assert!(
            c.contains(&PathBuf::from("/srv/x/WoW/Data/../NormalMaps")),
            "{c:?}"
        );
        assert!(
            c.contains(&PathBuf::from("/srv/x/WoW/Data/../../NormalMaps")),
            "{c:?}"
        );
        assert_eq!(
            c.last(),
            Some(&PathBuf::from("/srv/x/WoW/Data/../../NormalMaps"))
        );
        assert!(c
            .iter()
            .all(|p| p.starts_with("/g") || p.starts_with("/w") || p.starts_with("/srv/x")));
    }

    #[test]
    fn wow_normals_stands_alone_and_empty_means_none() {
        let only = candidates(
            Some("/mine".into()),
            vec!["/g".into()],
            Path::new("/d/Data"),
        );
        assert_eq!(only, vec![PathBuf::from("/mine")]);
        assert!(candidates(Some("".into()), vec!["/g".into()], Path::new("/d/Data")).is_empty());
    }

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
    fn a_resampled_chain_is_the_requested_square() {
        let bytes = png(64, 32, |_, _| [128, 128, 255]);
        let (w, h, mips) = decode_chain(&bytes, Some(256)).unwrap();
        assert_eq!((w, h), (256, 256));
        assert_eq!(mips.len(), 9);
        assert_eq!(mips[0].len(), 256 * 256 * 4);
    }
}
