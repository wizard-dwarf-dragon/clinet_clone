//! `textures`: export colour textures as PNGs for an offline map generator: either the ones a
//! block of map tiles draws (terrain layers and the textures of every WMO placed there), or, with
//! `--all`, every lit surface texture in the chain (everything but UI art and minimap tiles; an
//! `Interface\` texture that a world model or building draws counts as a surface: the login
//! scenes' art doubles as world art, e.g. Elwynn's tall tree trunk).
//!
//! Each texture lands at its lowercase archive path with `.png` for `.blp`
//! (`tileset/elwynn/elwynngrassbase.png`), the layout `NormalMaps` uses, and `list.txt` names
//! every one as `kind<TAB>path`. The kind says whether the texture repeats across a surface:
//! `terrain` (ground layers) and `wmo` (building textures) do, `model` (skins, atlases) does not.

use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{bail, Context, Result};
use benilla_adt::ParsedAdt;
use benilla_formats::Chain;
use benilla_wmo::ParsedWmo;
use rayon::prelude::*;

/// Folders whose textures are never a lit surface: UI art and the minimap's tiles.
const NOT_SURFACES: &[&str] = &["interface/", "textures/minimap/"];

/// `X0-X1,Y0-Y1`, inclusive, into the tile coordinates it covers.
pub fn parse_tiles(spec: &str) -> Result<Vec<(u32, u32)>> {
    let range = |s: &str| -> Result<(u32, u32)> {
        let (a, b) = s.split_once('-').unwrap_or((s, s));
        Ok((a.trim().parse()?, b.trim().parse()?))
    };
    let Some((xs, ys)) = spec.split_once(',') else {
        bail!("--tiles takes X0-X1,Y0-Y1 (e.g. 30-36,40-43), got {spec}");
    };
    let ((x0, x1), (y0, y1)) = (range(xs)?, range(ys)?);
    if x0 > x1 || y0 > y1 || x1 > 63 || y1 > 63 {
        bail!("--tiles {spec}: ranges must run low-high within 0-63");
    }
    Ok((x0..=x1)
        .flat_map(|x| (y0..=y1).map(move |y| (x, y)))
        .collect())
}

/// The textures a block of tiles draws: lowercase forward-slash path -> kind.
pub fn tile_textures(
    chain: &Chain,
    map: &str,
    tiles: &[(u32, u32)],
) -> Result<BTreeMap<String, &'static str>> {
    let mut wanted = BTreeMap::new();
    let mut wmos = Vec::new();
    let mut found_tiles = 0;
    for &(x, y) in tiles {
        let name = format!("World\\Maps\\{map}\\{map}_{x}_{y}.adt");
        let Ok(bytes) = chain.read(&name) else {
            continue;
        };
        found_tiles += 1;
        let ParsedAdt::Root(adt) = benilla_adt::parse_adt(&mut Cursor::new(&bytes[..]))
            .with_context(|| format!("parsing {name}"))?;
        for t in &adt.textures {
            wanted.insert(key(t), "terrain");
        }
        wmos.extend(adt.wmos.iter().map(|w| w.replace('/', "\\")));
    }
    if found_tiles == 0 {
        bail!("no {map} tiles found in that range");
    }
    wmos.sort_unstable();
    wmos.dedup();
    add_wmo_textures(chain, &wmos, &mut wanted);
    println!("{found_tiles} tiles, {} WMOs", wmos.len());
    Ok(wanted)
}

/// Every lit surface texture in the chain: lowercase forward-slash path -> kind.
pub fn all_textures(chain: &Chain) -> Result<BTreeMap<String, &'static str>> {
    let files = chain.list().context("listing chain contents")?;
    let mut wanted = BTreeMap::new();
    let mut wmo_roots = Vec::new();
    let mut models = Vec::new();
    for f in &files {
        let k = key(&f.name);
        if k.ends_with(".m2") && !k.starts_with("interface/") {
            models.push(f.name.clone());
        }
        if k.ends_with(".blp") && !NOT_SURFACES.iter().any(|p| k.starts_with(p)) {
            let kind = if k.starts_with("tileset/") {
                "terrain"
            } else {
                "model"
            };
            wanted.insert(k, kind);
        } else if is_wmo_root(&k) {
            wmo_roots.push(f.name.clone());
        }
    }
    let mut wmo_named = BTreeMap::new();
    add_wmo_textures(chain, &wmo_roots, &mut wmo_named);
    for path in wmo_named.keys() {
        if let Some(kind) = wanted.get_mut(path) {
            if *kind == "model" {
                *kind = "wmo";
            }
        }
    }
    // UI-folder textures the world draws: a building's (`wmo`, they repeat) or a model's.
    let mut borrowed = 0;
    for path in wmo_named.keys().filter(|p| p.starts_with("interface/")) {
        if wanted.insert(path.clone(), "wmo").is_none() {
            borrowed += 1;
        }
    }
    for path in model_ui_textures(chain, &models) {
        if let std::collections::btree_map::Entry::Vacant(e) = wanted.entry(path) {
            e.insert("model");
            borrowed += 1;
        }
    }
    println!(
        "{} textures ({borrowed} from Interface\\ that the world draws), {} WMO roots, {} models",
        wanted.len(),
        wmo_roots.len(),
        models.len()
    );
    Ok(wanted)
}

/// The `Interface\` textures the `models` (M2s outside `Interface\`) name by file: the art the
/// login scenes share with the world. Unreadable models are skipped.
fn model_ui_textures(chain: &Chain, models: &[String]) -> std::collections::BTreeSet<String> {
    models
        .par_iter()
        .filter_map(|m| {
            let bytes = chain.read(m).ok()?;
            let format = benilla_m2::parse_m2(&mut Cursor::new(&bytes[..])).ok()?;
            let names: Vec<String> = format
                .model()
                .textures
                .iter()
                .map(|t| key(&t.filename.string.to_string_lossy()))
                .filter(|k| k.starts_with("interface/") && k.ends_with(".blp"))
                .collect();
            Some(names)
        })
        .flatten()
        .collect()
}

/// A WMO root, not one of its `_NNN.wmo` group files.
fn is_wmo_root(path: &str) -> bool {
    let Some(stem) = path.strip_suffix(".wmo") else {
        return false;
    };
    let tail = stem.rsplit('_').next().unwrap_or("");
    !(tail.len() == 3 && tail.bytes().all(|b| b.is_ascii_digit()))
}

/// Mark each texture the WMO roots name as `wmo`, unless it is already listed.
fn add_wmo_textures(chain: &Chain, wmos: &[String], wanted: &mut BTreeMap<String, &'static str>) {
    for wmo in wmos {
        let Ok(bytes) = chain.read(wmo) else {
            eprintln!("skipping {wmo}: not in the chain");
            continue;
        };
        match benilla_wmo::parse_wmo(&mut Cursor::new(&bytes[..])) {
            Ok(ParsedWmo::Root(root)) => {
                for t in root.textures.iter().filter(|t| !t.is_empty()) {
                    wanted.entry(key(t)).or_insert("wmo");
                }
            }
            Ok(_) => {}
            Err(e) => eprintln!("skipping {wmo}: {e}"),
        }
    }
}

/// Write each texture as a PNG under `out` (skipping ones already there) and `out/list.txt`.
pub fn export(chain: &Chain, wanted: &BTreeMap<String, &'static str>, out: &Path) -> Result<()> {
    let jobs: Vec<(&str, &str)> = wanted
        .iter()
        .filter_map(|(path, kind)| path.strip_suffix(".blp").map(|stem| (stem, *kind)))
        .collect();
    let (written, kept, failed) = (
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
    );
    let listed: Vec<String> = jobs
        .par_iter()
        .filter_map(|&(stem, kind)| {
            let png = out.join(format!("{stem}.png"));
            if png.is_file() {
                kept.fetch_add(1, Ordering::Relaxed);
                return Some(format!("{kind}\t{stem}.png\n"));
            }
            let done = chain
                .read(&format!("{stem}.blp").replace('/', "\\"))
                .and_then(|bytes| {
                    if let Some(dir) = png.parent() {
                        std::fs::create_dir_all(dir)?;
                    }
                    benilla_formats::blp_to_png(&bytes, &png)?;
                    Ok(())
                });
            match done {
                Ok(()) => {
                    let n = written.fetch_add(1, Ordering::Relaxed) + 1;
                    if n % 5000 == 0 {
                        println!("{n} written");
                    }
                    Some(format!("{kind}\t{stem}.png\n"))
                }
                Err(e) => {
                    eprintln!("skipping {stem}.blp: {e:#}");
                    failed.fetch_add(1, Ordering::Relaxed);
                    None
                }
            }
        })
        .collect();
    std::fs::write(out.join("list.txt"), listed.concat()).context("writing list.txt")?;
    println!(
        "{} written, {} already there, {} failed -> {}",
        written.into_inner(),
        kept.into_inner(),
        failed.into_inner(),
        out.display()
    );
    Ok(())
}

/// A texture name as `NormalMaps` spells it: lowercase, forward slashes, `.blp` appended when bare.
fn key(name: &str) -> String {
    let p = name.replace('\\', "/").to_ascii_lowercase();
    if p.rsplit('/').next().is_some_and(|f| f.contains('.')) {
        p
    } else {
        format!("{p}.blp")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wmo_roots_are_told_from_group_files() {
        assert!(is_wmo_root(
            "world/wmo/azeroth/buildings/goldshire/goldshire.wmo"
        ));
        assert!(!is_wmo_root(
            "world/wmo/azeroth/buildings/goldshire/goldshire_000.wmo"
        ));
        assert!(is_wmo_root(
            "world/wmo/dungeon/md_spidermine/md_spidermine.wmo"
        ));
        assert!(!is_wmo_root("world/wmo/a/b.blp"));
    }
}
