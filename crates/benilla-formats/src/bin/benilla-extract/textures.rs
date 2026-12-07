//! `textures`: export the colour textures a block of map tiles draws, terrain layers and the
//! textures of every WMO placed there, as PNGs for an offline map generator.
//!
//! Each texture lands at its lowercase archive path with `.png` for `.blp`
//! (`tileset/elwynn/elwynngrassbase.png`), the layout `NormalMaps` uses, and `list.txt` names
//! every one as `kind<TAB>path`, the kind `terrain` or `wmo`.

use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::Path;

use anyhow::{bail, Context, Result};
use benilla_adt::ParsedAdt;
use benilla_formats::Chain;
use benilla_wmo::ParsedWmo;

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

pub fn textures(chain: &mut Chain, map: &str, tiles: &[(u32, u32)], out: &Path) -> Result<()> {
    // Lowercase forward-slash path -> kind; terrain wins when a texture is both.
    let mut wanted: BTreeMap<String, &str> = BTreeMap::new();
    let mut wmos: BTreeMap<String, ()> = BTreeMap::new();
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
        for w in &adt.wmos {
            wmos.insert(w.replace('/', "\\"), ());
        }
    }
    if found_tiles == 0 {
        bail!("no {map} tiles found in that range");
    }
    for wmo in wmos.keys() {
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

    let mut list = String::new();
    let (mut written, mut missing) = (0, 0);
    for (path, kind) in &wanted {
        let Some(stem) = path.strip_suffix(".blp") else {
            continue;
        };
        let bytes = match chain.read(&path.replace('/', "\\")) {
            Ok(b) => b,
            Err(_) => {
                missing += 1;
                continue;
            }
        };
        let png = out.join(format!("{stem}.png"));
        if let Some(dir) = png.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        benilla_formats::blp_to_png(&bytes, &png).with_context(|| format!("decoding {path}"))?;
        list.push_str(&format!("{kind}\t{stem}.png\n"));
        written += 1;
    }
    std::fs::write(out.join("list.txt"), list).context("writing list.txt")?;
    println!(
        "{written} textures from {found_tiles} tiles and {} WMOs -> {} ({missing} named but absent)",
        wmos.len(),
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
