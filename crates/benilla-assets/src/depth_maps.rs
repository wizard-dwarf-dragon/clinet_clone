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

/// GFX (height blend): a relief map's height-blend channel (its alpha), as `size`² (bilinear, so a
/// 128² map does not step) plus box-filtered mips down to 1², one byte per texel, `0` low and
/// `255` high. The values are used as they are: the generator already centred them.
pub fn decode_blend_chain(bytes: &[u8], size: u32) -> Option<Vec<Vec<u8>>> {
    let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .ok()?
        .to_luma_alpha8();
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 || size == 0 {
        return None;
    }
    let at = |x: u32, y: u32| f32::from(img.get_pixel(x % w, y % h)[1]);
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
    fn a_blend_chain_is_the_requested_square_down_to_one_texel() {
        let png = relief_png(4, 4, |x, _| [0, if x < 2 { 0 } else { 255 }]);
        let mips = decode_blend_chain(&png, 8).expect("decodes");
        assert_eq!(mips.len(), 4, "8, 4, 2, 1");
        assert_eq!(mips[0].len(), 64);
        assert_eq!(mips[3].len(), 1);
        // Left half low, right half high, and the 1x1 their average.
        assert!(mips[0][1] < 128 && mips[0][5] > 128, "{:?}", &mips[0][..8]);
        assert!((120..=136).contains(&mips[3][0]), "{}", mips[3][0]);
    }

    /// The blend height is the alpha as the generator wrote it: not re-centred, and the depth in
    /// grey plays no part.
    #[test]
    fn the_blend_height_is_the_alpha_unchanged() {
        let png = relief_png(16, 16, |x, y| [((x * 16 + y) % 256) as u8, 200]);
        let mips = decode_blend_chain(&png, 16).unwrap();
        assert!(
            mips.iter().flatten().all(|&v| v == 200),
            "{:?}",
            &mips[0][..8]
        );
    }

    #[test]
    fn a_broken_file_is_none() {
        assert!(decode_blend_chain(b"not a png", 8).is_none());
    }
}
