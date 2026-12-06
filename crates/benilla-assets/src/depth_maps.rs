//! GFX (relief): the finished relief maps from the `DepthMaps` folder, one `foo_d.png` per normal
//! map, made ahead of time by `benilla-depthgen`. Each is 8-bit grey + alpha:
//!
//! - **grey = parallax depth**, 0 at the surface's top, 255 at its deepest;
//! - **alpha = height-blend height**, centred on mid-grey with a common spread, ready to compare
//!   between two ground layers as it is.
//!
//! The game does no image processing on them beyond resampling and mips. The folder is found like
//! `NormalMaps` ([`crate::map_folder`]: `$WOW_DEPTHMAPS`, else beside the `NormalMaps` in use,
//! else the same places around the install) and indexed once at startup, so only maps whose file
//! exists are read. Without the folder, height blending and parallax have nothing to work with
//! and stay idle; the game is otherwise unchanged.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::map_folder;

/// lowercase relative path -> the path as it is on disk.
static INDEX: OnceLock<HashMap<String, String>> = OnceLock::new();
static ROOT: OnceLock<PathBuf> = OnceLock::new();

const FOLDER: &str = "DepthMaps";
/// `WOW_DEPTH` is the depth probe's; this one names the folder.
const ENV: &str = "WOW_DEPTHMAPS";
const SUFFIX: &str = "_d.png";

/// Find and index the folder. Call after [`crate::normal_maps::register`], so the folder beside
/// the normal maps in use is tried first.
pub fn register(data_dir: &Path) {
    let beside_normals = crate::normal_maps::root()
        .and_then(Path::parent)
        .map(|p| p.join(FOLDER));
    let Some(root) = map_folder::find(FOLDER, ENV, beside_normals, data_dir) else {
        eprintln!(
            "depth maps: no {FOLDER} folder (set {ENV}); terrain height blending and parallax idle"
        );
        return;
    };
    let names = map_folder::index(&root, SUFFIX);
    // `VERSION` records what built the folder, so a stale one shows in the log.
    let built_by = std::fs::read_to_string(root.join("VERSION"))
        .map_or_else(|_| "no VERSION file".to_string(), |v| v.trim().to_string());
    eprintln!(
        "depth maps: {} indexed under {} (format {built_by})",
        names.len(),
        root.display()
    );
    let _ = INDEX.set(names);
    let _ = ROOT.set(root);
}

/// Read the relief map's PNG bytes for a game texture path (`world/foo/bar.blp`, any case, `\` or
/// `/`, with or without a sampler marker), if the folder holds one.
pub fn read_bytes(texture_path: &str) -> Option<Vec<u8>> {
    let key = format!("{}{SUFFIX}", map_folder::stem_of(texture_path));
    let real = INDEX.get()?.get(&key)?;
    std::fs::read(ROOT.get()?.join(real)).ok()
}

/// A relief map resampled for the terrain's layer arrays: each channel as `size`² plus box-filtered
/// mips down to 1², one byte per texel.
#[derive(Clone, Debug, PartialEq)]
pub struct ReliefChain {
    /// GFX (parallax): the depth (grey), `0` at the surface's top, `255` at its deepest.
    pub depth: Vec<Vec<u8>>,
    /// GFX (height blend): the blend height (alpha), `0` low, `255` high.
    pub blend: Vec<Vec<u8>>,
}

/// Decode a relief map into a [`ReliefChain`] of `size`² (bilinear, so a 128² map does not step).
/// The values are used as they are: the generator already scaled and centred them.
pub fn decode_relief_chain(bytes: &[u8], size: u32) -> Option<ReliefChain> {
    let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .ok()?
        .to_luma_alpha8();
    if img.width() == 0 || img.height() == 0 || size == 0 {
        return None;
    }
    Some(ReliefChain {
        depth: channel_chain(&img, 0, size, size),
        blend: channel_chain(&img, 1, size, size),
    })
}

/// GFX (parallax): a relief map's depth (grey) for a normal map of `w`×`h`, with the SAME mip
/// layout as [`crate::normal_maps::decode_chain`] (each level `(w / 2).max(1)` × `(h / 2).max(1)`
/// down to 1×1), so it can ride in that chain's alpha. `None` for an undecodable file.
pub fn decode_depth_chain(bytes: &[u8], w: u32, h: u32) -> Option<Vec<Vec<u8>>> {
    let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .ok()?
        .to_luma_alpha8();
    if img.width() == 0 || img.height() == 0 || w == 0 || h == 0 {
        return None;
    }
    Some(channel_chain(&img, 0, w, h))
}

/// One channel of `img` resampled to `w`×`h` (bilinear, wrapping: the maps tile), then its
/// box-filtered mips, halving each edge (`(e / 2).max(1)`) down to 1×1.
fn channel_chain(img: &image::GrayAlphaImage, channel: usize, w: u32, h: u32) -> Vec<Vec<u8>> {
    let (iw, ih) = img.dimensions();
    let at = |x: u32, y: u32| f32::from(img.get_pixel(x % iw, y % ih)[channel]);
    let mut level: Vec<f32> = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            // Texel centres.
            let fx = ((x as f32 + 0.5) * iw as f32 / w as f32 - 0.5).rem_euclid(iw as f32);
            let fy = ((y as f32 + 0.5) * ih as f32 / h as f32 - 0.5).rem_euclid(ih as f32);
            let (x0, y0) = (fx.floor() as u32, fy.floor() as u32);
            let (tx, ty) = (fx.fract(), fy.fract());
            let top = at(x0, y0) * (1.0 - tx) + at(x0 + 1, y0) * tx;
            let bottom = at(x0, y0 + 1) * (1.0 - tx) + at(x0 + 1, y0 + 1) * tx;
            level.push(top * (1.0 - ty) + bottom * ty);
        }
    }
    let pack = |l: &[f32]| {
        l.iter()
            .map(|v| v.round().clamp(0.0, 255.0) as u8)
            .collect()
    };
    let mut mips: Vec<Vec<u8>> = vec![pack(&level)];
    let (mut cw, mut ch) = (w, h);
    while cw > 1 || ch > 1 {
        let (nw, nh) = ((cw / 2).max(1), (ch / 2).max(1));
        let mut next = Vec::with_capacity((nw * nh) as usize);
        for y in 0..nh {
            for x in 0..nw {
                let i = |dx: u32, dy: u32| {
                    let sx = (x * 2 + dx).min(cw - 1);
                    let sy = (y * 2 + dy).min(ch - 1);
                    level[(sy * cw + sx) as usize]
                };
                next.push((i(0, 0) + i(1, 0) + i(0, 1) + i(1, 1)) * 0.25);
            }
        }
        level = next;
        cw = nw;
        ch = nh;
        mips.push(pack(&level));
    }
    mips
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A grey + alpha PNG, as `benilla-depthgen` writes them.
    fn relief_png(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 2]) -> Vec<u8> {
        let img = image::GrayAlphaImage::from_fn(w, h, |x, y| image::LumaA(f(x, y)));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn both_chains_are_the_requested_square_down_to_one_texel() {
        let png = relief_png(4, 4, |x, _| {
            [if x < 2 { 255 } else { 0 }, if x < 2 { 0 } else { 255 }]
        });
        let chain = decode_relief_chain(&png, 8).expect("decodes");
        for mips in [&chain.depth, &chain.blend] {
            assert_eq!(mips.len(), 4, "8, 4, 2, 1");
            assert_eq!(mips[0].len(), 64);
            assert_eq!(mips[3].len(), 1);
            // The 1x1 is the two halves' average.
            assert!((120..=136).contains(&mips[3][0]), "{}", mips[3][0]);
        }
        // Left half deep and low, right half shallow and high.
        assert!(
            chain.depth[0][1] > 128 && chain.depth[0][5] < 128,
            "{:?}",
            &chain.depth[0][..8]
        );
        assert!(
            chain.blend[0][1] < 128 && chain.blend[0][5] > 128,
            "{:?}",
            &chain.blend[0][..8]
        );
    }

    /// Each channel is taken as the generator wrote it: not re-centred, and not mixed with the
    /// other.
    #[test]
    fn the_channels_are_kept_apart_and_unchanged() {
        let png = relief_png(16, 16, |_, _| [40, 200]);
        let chain = decode_relief_chain(&png, 16).unwrap();
        assert!(chain.depth.iter().flatten().all(|&v| v == 40));
        assert!(chain.blend.iter().flatten().all(|&v| v == 200));
    }

    /// A non-square normal map gets a depth chain of its own shape, level for level.
    #[test]
    fn a_depth_chain_follows_a_non_square_layout() {
        let png = relief_png(4, 4, |_, _| [90, 128]);
        let mips = decode_depth_chain(&png, 8, 2).expect("decodes");
        let sizes: Vec<usize> = mips.iter().map(Vec::len).collect();
        assert_eq!(sizes, vec![16, 4, 2, 1], "8x2, 4x1, 2x1, 1x1");
        assert!(mips.iter().flatten().all(|&v| v == 90));
    }

    #[test]
    fn a_broken_file_is_none() {
        assert!(decode_relief_chain(b"not a png", 8).is_none());
    }
}
