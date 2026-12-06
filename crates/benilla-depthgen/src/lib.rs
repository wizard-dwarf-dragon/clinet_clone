//! `benilla-depthgen`: the offline half of parallax mapping. It turns each texture's height map
//! (`foo_h.png`) and normal map (`foo_n.png`) from the `NormalMaps` folder into one finished
//! relief map, `foo_d.png`, in a `DepthMaps` folder beside it. The game only loads these files;
//! every bit of processing happens here, ahead of time.
//!
//! A relief map is 8-bit grey + alpha, the source's size:
//!
//! - **grey = parallax depth**, 0 at the surface's top, 255 at its deepest. The heights are read
//!   as brightness (painted stains read as holes, solid snow as a flat plateau), so they are
//!   de-lit (a wide blur subtracted, so painted shading stops being slope), normalised on their
//!   2nd..98th percentile, shaped (the stones' form kept, their surface grain mostly dropped,
//!   and a curve that lifts the tops to the surface while the gaps keep their full depth), and
//!   scaled by how bumpy the normal map says the surface really is ([`relief_scale`]): cobbles
//!   get their full depth, flat snow almost none.
//! - **alpha = height-blend height**, the raw height centred on mid-grey with a common spread
//!   ([`blend_height`]), what terrain height blending compares where two ground layers meet.
//!
//! The normal maps were generated from the height maps (their slope matches the heights'
//! gradient at 0.91..0.96 correlation), so this depth agrees with the lighting relief.
//!
//! Every map tiles, so every filter wraps at the edges.

/// The curated per-texture corrections (`overrides.txt`), built in.
pub const OVERRIDES: &str = include_str!("../overrides.txt");

/// A correction for one texture's depth.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fix {
    /// Flip the depth: the gaps were painted lighter than the stones.
    Invert,
    /// Multiply the depth (`off` is 0).
    Scale(f32),
}

/// The parsed override list: `(stem or prefix, is_prefix, fix)`, in file order.
pub fn parse_overrides(text: &str) -> Result<Vec<(String, bool, Fix)>, String> {
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let (Some(stem), Some(what), None) = (parts.next(), parts.next(), parts.next()) else {
            return Err(format!("overrides line {}: want `<stem> <fix>`", i + 1));
        };
        let fix = match what {
            "invert" => Fix::Invert,
            "off" => Fix::Scale(0.0),
            w => match w.strip_prefix("scale=").and_then(|v| v.parse::<f32>().ok()) {
                Some(v) if (0.0..=1.0).contains(&v) => Fix::Scale(v),
                _ => return Err(format!("overrides line {}: unknown fix `{w}`", i + 1)),
            },
        };
        let stem = stem.to_ascii_lowercase();
        match stem.strip_suffix('*') {
            Some(prefix) => out.push((prefix.to_string(), true, fix)),
            None => out.push((stem, false, fix)),
        }
    }
    Ok(out)
}

/// The fixes for a texture stem (relative to `NormalMaps`, any case), in list order.
pub fn fixes_for(list: &[(String, bool, Fix)], stem: &str) -> Vec<Fix> {
    let stem = stem.to_ascii_lowercase();
    list.iter()
        .filter(|(s, prefix, _)| {
            if *prefix {
                stem.starts_with(s.as_str())
            } else {
                stem == *s
            }
        })
        .map(|(_, _, f)| *f)
        .collect()
}

/// Bumped whenever the output for the same input would change; written to `DepthMaps/VERSION`
/// and logged by the game, so a stale folder is visible.
pub const FORMAT_VERSION: u32 = 2;

/// Mean normal-map slope (|n.xy| / n.z) at which a surface gets its full depth. A cobble road
/// measures ~0.38, cracked rock ~0.58, brick 0.2..0.33, rippled snow ~0.03, solid snow ~0.01.
pub const SLOPE_FULL: f32 = 0.35;

/// The de-light blur's half-width as a fraction of the map's larger side (a box of ~1/8 across).
const DELIGHT_RADIUS: f32 = 1.0 / 16.0;

/// The shape blur's half-width as a fraction of the map's larger side (2 texels on a 256² map):
/// about a gap's width, so stones keep their form and lose the grain painted on them.
const SHAPE_RADIUS: f32 = 1.0 / 128.0;

/// How much of the grain (detail finer than the shape blur) stays in the depth. Parallax turns
/// grain into spikes: a stone's painted texture is not its relief.
const GRAIN: f32 = 0.3;

/// The depth is `(1 - height)^TOP_CURVE`: the gaps (height 0) keep their full depth while stone
/// tops rise toward the surface and flatten, so the view slides over them and sinks into the gaps.
const TOP_CURVE: f32 = 2.0;

/// The height-blend channel's spread (standard deviation, of 255) and its gain cap, as the game's
/// load-time normalisation had them: the look the user approved.
const BLEND_SPREAD: f32 = 40.0;
const BLEND_MAX_GAIN: f32 = 4.0;

/// A single-channel float image that tiles.
#[derive(Clone, Debug, PartialEq)]
pub struct Plane {
    pub width: usize,
    pub height: usize,
    pub data: Vec<f32>,
}

impl Plane {
    pub fn new(width: usize, height: usize, data: Vec<f32>) -> Self {
        assert_eq!(data.len(), width * height, "plane size");
        Self {
            width,
            height,
            data,
        }
    }

    fn at(&self, x: isize, y: isize) -> f32 {
        let xi = x.rem_euclid(self.width as isize) as usize;
        let yi = y.rem_euclid(self.height as isize) as usize;
        self.data[yi * self.width + xi]
    }
}

/// One pass of a wrapping box blur, horizontal then vertical, half-width `r` texels.
fn box_blur(p: &Plane, r: usize) -> Plane {
    if r == 0 {
        return p.clone();
    }
    let (w, h) = (p.width, p.height);
    let n = (2 * r + 1) as f32;
    let mut tmp = vec![0.0f32; w * h];
    for y in 0..h {
        let mut acc: f32 = (-(r as isize)..=r as isize)
            .map(|dx| p.at(dx, y as isize))
            .sum();
        for x in 0..w {
            tmp[y * w + x] = acc / n;
            acc += p.at(x as isize + r as isize + 1, y as isize)
                - p.at(x as isize - r as isize, y as isize);
        }
    }
    let t = Plane::new(w, h, tmp);
    let mut out = vec![0.0f32; w * h];
    for x in 0..w {
        let mut acc: f32 = (-(r as isize)..=r as isize)
            .map(|dy| t.at(x as isize, dy))
            .sum();
        for y in 0..h {
            out[y * w + x] = acc / n;
            acc += t.at(x as isize, y as isize + r as isize + 1)
                - t.at(x as isize, y as isize - r as isize);
        }
    }
    Plane::new(w, h, out)
}

/// Three box passes: close to a Gaussian, linear in the map size.
fn wide_blur(p: &Plane, r: usize) -> Plane {
    box_blur(&box_blur(&box_blur(p, r), r), r)
}

/// The value at fraction `q` (0..1) of the sorted data.
fn percentile(data: &[f32], q: f32) -> f32 {
    let mut v = data.to_vec();
    v.sort_by(|a, b| a.total_cmp(b));
    let i = ((v.len() - 1) as f32 * q).round() as usize;
    v[i.min(v.len() - 1)]
}

/// How deep a surface should go, 0..1, from its normal map's mean slope ([`SLOPE_FULL`] = 1).
/// `normals` holds unit tangent-space vectors.
pub fn relief_scale(normals: &[[f32; 3]]) -> f32 {
    if normals.is_empty() {
        return 0.0;
    }
    let mean = normals
        .iter()
        .map(|n| (n[0] * n[0] + n[1] * n[1]).sqrt() / n[2].max(0.05))
        .sum::<f32>()
        / normals.len() as f32;
    (mean / SLOPE_FULL).clamp(0.0, 1.0)
}

/// Parallax depth, 0..1 (0 = top), from a height map (0..1, bright = high) and the relief scale.
/// `invert` flips which side is up (see [`Fix::Invert`]).
pub fn parallax_depth(heights: &Plane, scale: f32, invert: bool) -> Plane {
    let r = ((heights.width.max(heights.height) as f32 * DELIGHT_RADIUS).round() as usize).max(1);
    // 1. De-light: painted shading is wide, relief is local.
    let base = wide_blur(heights, r);
    let detail: Vec<f32> = heights
        .data
        .iter()
        .zip(&base.data)
        .map(|(h, b)| h - b)
        .collect();
    // 2. Normalise on the 2nd..98th percentile.
    let lo = percentile(&detail, 0.02);
    let hi = percentile(&detail, 0.98);
    let span = hi - lo;
    let norm: Vec<f32> = if span > 1e-6 {
        detail
            .iter()
            .map(|d| ((d - lo) / span).clamp(0.0, 1.0))
            .collect()
    } else {
        vec![1.0; detail.len()]
    };
    // 3. Shape: the stones' form, with only a little of the grain on them; then smooth one
    //    texel (no shimmer) and normalise again, so the gaps reach full depth.
    let norm = Plane::new(heights.width, heights.height, norm);
    let rs = ((heights.width.max(heights.height) as f32 * SHAPE_RADIUS).round() as usize).max(1);
    let form = wide_blur(&norm, rs);
    let shaped: Vec<f32> = norm
        .data
        .iter()
        .zip(&form.data)
        .map(|(n, f)| f + GRAIN * (n - f))
        .collect();
    let smooth = box_blur(&Plane::new(heights.width, heights.height, shaped), 1);
    let lo = percentile(&smooth.data, 0.02);
    let hi = percentile(&smooth.data, 0.98);
    let span = hi - lo;
    // A map with no relief left has no depth, whichever side is up.
    if span <= 1e-6 {
        return Plane::new(heights.width, heights.height, vec![0.0; heights.data.len()]);
    }
    // 4. Depth below the top: tops lifted by the curve, scaled by how bumpy the surface is.
    let s = scale.clamp(0.0, 1.0);
    let depth = smooth
        .data
        .iter()
        .map(|v| {
            let h = ((v - lo) / span).clamp(0.0, 1.0);
            let below = if invert { h } else { 1.0 - h };
            below.powf(TOP_CURVE) * s
        })
        .collect();
    Plane::new(heights.width, heights.height, depth)
}

/// Height-blend height, 0..255, the raw height centred on 128 with a common spread (gain capped,
/// so a near-flat map stays near-flat): only a map's own bumps decide where it shows through.
pub fn blend_height(heights: &Plane) -> Vec<u8> {
    let n = heights.data.len() as f32;
    let raw: Vec<f32> = heights.data.iter().map(|h| h * 255.0).collect();
    let mean = raw.iter().sum::<f32>() / n;
    let sd = (raw.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / n).sqrt();
    let gain = (BLEND_SPREAD / sd.max(1e-3)).min(BLEND_MAX_GAIN);
    raw.iter()
        .map(|v| (128.0 + (v - mean) * gain).round().clamp(0.0, 255.0) as u8)
        .collect()
}

/// The finished relief map as grey + alpha bytes (`[depth, blend]` per texel), with this
/// texture's [`Fix`]es applied.
pub fn relief_map(heights: &Plane, normals: &[[f32; 3]], fixes: &[Fix]) -> Vec<u8> {
    let invert = fixes.contains(&Fix::Invert);
    let scale = fixes.iter().fold(relief_scale(normals), |s, f| match f {
        Fix::Scale(k) => s * k,
        Fix::Invert => s,
    });
    let depth = parallax_depth(heights, scale, invert);
    let blend = blend_height(heights);
    depth
        .data
        .iter()
        .zip(blend)
        .flat_map(|(d, b)| [(d * 255.0).round().clamp(0.0, 255.0) as u8, b])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plane(w: usize, h: usize, f: impl Fn(usize, usize) -> f32) -> Plane {
        Plane::new(w, h, (0..w * h).map(|i| f(i % w, i / w)).collect())
    }

    #[test]
    fn a_flat_map_has_no_depth() {
        let d = parallax_depth(&plane(32, 32, |_, _| 0.7), 1.0, false);
        assert!(d.data.iter().all(|v| v.abs() < 1e-5), "{:?}", &d.data[..4]);
    }

    #[test]
    fn a_bump_is_shallow_and_the_ground_around_it_deep() {
        // A grid of raised squares (stones) on low mortar.
        let h = plane(
            64,
            64,
            |x, y| if x % 16 < 12 && y % 16 < 12 { 0.8 } else { 0.2 },
        );
        let d = parallax_depth(&h, 1.0, false);
        let stone = d.data[6 * 64 + 6];
        let mortar = d.data[14 * 64 + 14];
        assert!(stone < 0.2 && mortar > 0.8, "stone {stone} mortar {mortar}");
    }

    /// Grain painted on a stone's top is mostly dropped: the top stays near the surface, the
    /// gaps stay deep.
    #[test]
    fn grain_on_the_stones_is_damped() {
        let h = plane(128, 128, |x, y| {
            let stone = x % 32 < 26 && y % 32 < 26;
            let grain = if (x + y) % 2 == 0 { 0.12 } else { -0.12 };
            if stone {
                0.7 + grain
            } else {
                0.1
            }
        });
        let d = parallax_depth(&h, 1.0, false);
        let top: Vec<f32> = (8..18)
            .flat_map(|y| (8..18).map(move |x| (x, y)))
            .map(|(x, y)| d.data[y * 128 + x])
            .collect();
        let mean = top.iter().sum::<f32>() / top.len() as f32;
        let spread = top.iter().fold(0.0f32, |m, v| m.max((v - mean).abs()));
        let gap = d.data[29 * 128 + 29];
        assert!(mean < 0.1, "the top is near the surface: {mean}");
        assert!(spread < 0.05, "the grain is damped: {spread}");
        assert!(gap > 0.8, "the gap stays deep: {gap}");
    }

    #[test]
    fn painted_shading_is_not_slope() {
        // The same stones, with the right half painted darker: de-lit, both halves match.
        let stones = |x: usize, y: usize| if x % 16 < 12 && y % 16 < 12 { 0.3 } else { 0.0 };
        let h = plane(128, 128, |x, y| {
            stones(x, y) + if x < 64 { 0.6 } else { 0.2 }
        });
        let d = parallax_depth(&h, 1.0, false);
        let left = d.data[38 * 128 + 38];
        let right = d.data[38 * 128 + 102];
        assert!(
            (left - right).abs() < 0.25,
            "left stone {left} right stone {right}"
        );
    }

    #[test]
    fn the_scale_follows_the_normal_maps_slope() {
        let flat = vec![[0.0, 0.0, 1.0]; 16];
        let steep = vec![[0.6, 0.0, 0.8]; 16]; // slope 0.75
        assert_eq!(relief_scale(&flat), 0.0);
        assert_eq!(relief_scale(&steep), 1.0);
        let mild = vec![[0.1, 0.0, 0.995]; 16]; // ~0.1
        let s = relief_scale(&mild);
        assert!(s > 0.2 && s < 0.4, "{s}");
    }

    #[test]
    fn blend_heights_are_centred() {
        let bright = blend_height(&plane(16, 16, |x, _| 0.94 + (x % 2) as f32 * 0.01));
        let dark = blend_height(&plane(16, 16, |x, y| 0.2 + ((x + y) % 4) as f32 * 0.06));
        let mean = |v: &[u8]| v.iter().map(|&b| f32::from(b)).sum::<f32>() / v.len() as f32;
        assert!((mean(&bright) - 128.0).abs() < 3.0);
        assert!((mean(&dark) - 128.0).abs() < 3.0);
    }

    #[test]
    fn the_relief_map_is_grey_plus_alpha_per_texel() {
        let h = plane(8, 8, |x, _| x as f32 / 8.0);
        let out = relief_map(&h, &vec![[0.3, 0.0, 0.95]; 64], &[]);
        assert_eq!(out.len(), 8 * 8 * 2);
    }

    #[test]
    fn invert_flips_stones_and_gaps() {
        let h = plane(
            64,
            64,
            |x, y| if x % 16 < 12 && y % 16 < 12 { 0.8 } else { 0.2 },
        );
        let d = parallax_depth(&h, 1.0, true);
        assert!(d.data[6 * 64 + 6] > 0.8 && d.data[14 * 64 + 14] < 0.2);
    }

    #[test]
    fn the_built_in_override_list_parses_and_matches_variants() {
        let list = parse_overrides(OVERRIDES).expect("overrides.txt parses");
        assert!(!list.is_empty());
        assert_eq!(
            fixes_for(&list, "tileset/ironforge/IronforgeSnow04Rock_s"),
            vec![Fix::Invert]
        );
        assert!(fixes_for(&list, "tileset/ironforge/ironforgerock06road2").is_empty());
        assert!(parse_overrides("a/b frobnicate").is_err());
        assert_eq!(parse_overrides("x off").unwrap()[0].2, Fix::Scale(0.0));
    }
}
