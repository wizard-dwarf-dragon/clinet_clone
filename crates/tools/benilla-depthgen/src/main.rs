//! `benilla-depthgen`: generate the `DepthMaps` folder beside `NormalMaps`.
//!
//! ```text
//! cargo run --release -p benilla-depthgen                 # find NormalMaps, write DepthMaps beside it
//! cargo run --release -p benilla-depthgen -- <NormalMaps> [<DepthMaps>] [--force]
//! ```
//!
//! With no folder given it looks where the game does: `$WOW_NORMALS`, then `NormalMaps` in or
//! beside the current folder, then beside or inside the repo's `WoW` folder.
//! A map is rebuilt only when its `_h.png` or `_n.png` is newer than its `_d.png`, or the format
//! version changed (`--force` rebuilds everything).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use benilla_depthgen::{
    fixes_for, parse_overrides, relief_map, Fix, Plane, FORMAT_VERSION, OVERRIDES, SLOPE_FULL,
};
use rayon::prelude::*;

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let force = args.iter().any(|a| a == "--force");
    args.retain(|a| a != "--force");

    let Some(normals) = args.first().map(PathBuf::from).or_else(find_normals) else {
        eprintln!("depthgen: no NormalMaps folder found; give it as the first argument");
        std::process::exit(2);
    };
    let normals = normals.canonicalize().unwrap_or(normals);
    let out = args.get(1).map(PathBuf::from).unwrap_or_else(|| {
        normals
            .parent()
            .map_or_else(|| PathBuf::from("DepthMaps"), |p| p.join("DepthMaps"))
    });
    if let Err(e) = std::fs::create_dir_all(&out) {
        eprintln!("depthgen: cannot create {}: {e}", out.display());
        std::process::exit(1);
    }
    let version_file = out.join("VERSION");
    let overrides = match parse_overrides(OVERRIDES) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("depthgen: {e}");
            std::process::exit(2);
        }
    };
    // The override list is part of the version: editing it rebuilds every map.
    let list_hash = OVERRIDES.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
    });
    let version = format!("{FORMAT_VERSION} slope_full={SLOPE_FULL} overrides={list_hash:016x}\n");
    let stale = std::fs::read_to_string(&version_file).ok().as_deref() != Some(version.as_str());
    let rebuild_all = force || stale;

    println!("depthgen: {} -> {}", normals.display(), out.display());
    let started = Instant::now();
    let mut jobs = Vec::new();
    walk(&normals, &normals, &mut jobs);
    println!("depthgen: {} normal maps", jobs.len());

    let written = AtomicUsize::new(0);
    let skipped = AtomicUsize::new(0);
    let no_height = AtomicUsize::new(0);
    let failed = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    jobs.par_iter().for_each(|rel_stem| {
        let n_path = normals.join(format!("{rel_stem}_n.png"));
        let h_path = normals.join(format!("{rel_stem}_h.png"));
        let d_path = out.join(format!("{rel_stem}_d.png"));
        let outcome = if !h_path.exists() {
            &no_height
        } else if !rebuild_all && up_to_date(&d_path, &[&n_path, &h_path]) {
            &skipped
        } else {
            match generate(&n_path, &h_path, &d_path, &fixes_for(&overrides, rel_stem)) {
                Ok(()) => &written,
                Err(e) => {
                    eprintln!("depthgen: {rel_stem}: {e}");
                    &failed
                }
            }
        };
        outcome.fetch_add(1, Ordering::Relaxed);
        let n = done.fetch_add(1, Ordering::Relaxed) + 1;
        if n.is_multiple_of(5000) {
            println!("depthgen: {n}/{}", jobs.len());
        }
    });

    let failed = failed.into_inner();
    if failed == 0 {
        let _ = std::fs::write(&version_file, &version);
    }
    println!(
        "depthgen: {} written, {} up to date, {} without a height map, {} failed, in {:.1}s",
        written.into_inner(),
        skipped.into_inner(),
        no_height.into_inner(),
        failed,
        started.elapsed().as_secs_f32()
    );
    if failed > 0 {
        std::process::exit(1);
    }
}

/// Where the game looks for the normal maps, without a game install to anchor on.
fn find_normals() -> Option<PathBuf> {
    let mut c: Vec<PathBuf> = Vec::new();
    if let Some(p) = std::env::var_os("WOW_NORMALS").filter(|p| !p.is_empty()) {
        c.push(p.into());
    }
    c.push("NormalMaps".into());
    c.push("../NormalMaps".into());
    c.push("WoW/../NormalMaps".into());
    c.push("WoW/NormalMaps".into());
    c.into_iter().find(|p| p.is_dir())
}

/// Every `<stem>_n.png` under `root`, as `stem` relative to it (with `/`).
fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            walk(root, &p, out);
        } else if let Some(rel) = p.strip_prefix(root).ok().and_then(|r| r.to_str()) {
            let rel = rel.replace('\\', "/");
            if let Some(stem) = rel.strip_suffix("_n.png") {
                out.push(stem.to_string());
            }
        }
    }
}

fn up_to_date(out: &Path, inputs: &[&Path]) -> bool {
    let Ok(t) = std::fs::metadata(out).and_then(|m| m.modified()) else {
        return false;
    };
    inputs.iter().all(|i| {
        std::fs::metadata(i)
            .and_then(|m| m.modified())
            .is_ok_and(|ti| ti <= t)
    })
}

fn generate(n_path: &Path, h_path: &Path, d_path: &Path, fixes: &[Fix]) -> Result<(), String> {
    let h = image::open(h_path)
        .map_err(|e| format!("{}: {e}", h_path.display()))?
        .to_luma8();
    let n = image::open(n_path)
        .map_err(|e| format!("{}: {e}", n_path.display()))?
        .to_rgb8();
    let (w, hgt) = h.dimensions();
    if w == 0 || hgt == 0 {
        return Err("empty height map".into());
    }
    let heights = Plane::new(
        w as usize,
        hgt as usize,
        h.pixels().map(|p| f32::from(p[0]) / 255.0).collect(),
    );
    let normals: Vec<[f32; 3]> = n
        .pixels()
        .map(|p| {
            let v = |c: u8| f32::from(c) / 127.5 - 1.0;
            let (x, y, z) = (v(p[0]), v(p[1]), v(p[2]));
            let l = (x * x + y * y + z * z).sqrt().max(1e-6);
            [x / l, y / l, z / l]
        })
        .collect();
    let bytes = relief_map(&heights, &normals, fixes);
    if let Some(dir) = d_path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    // Written to a temporary name and renamed, so an interrupted run never leaves a torn map.
    let tmp = d_path.with_extension("png.tmp");
    image::GrayAlphaImage::from_raw(w, hgt, bytes)
        .ok_or("relief map size")?
        .save_with_format(&tmp, image::ImageFormat::Png)
        .map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, d_path).map_err(|e| format!("{}: {e}", d_path.display()))
}
