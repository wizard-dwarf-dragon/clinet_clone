//! GFX (normal maps): tangent-space normal maps from a loose folder (`$WOW_NORMALS`, else
//! `NormalMaps` beside the WoW `Data` dir), found by rewriting a diffuse texture's asset path:
//! `world/foo/bar@cc.blp` -> `normals://world/foo/bar_n.png`. The folder is indexed once at
//! startup, and a handle is only made for a file that exists, since a never-loading image would
//! stall a material's bind group.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

use bevy::asset::io::AssetSourceBuilder;
use bevy::asset::RenderAssetUsages;
use bevy::image::{Image, ImageLoaderSettings};
use bevy::prelude::*;

/// lowercase relative path -> the path as it is on disk.
static INDEX: OnceLock<HashMap<String, String>> = OnceLock::new();
static SERVER: OnceLock<AssetServer> = OnceLock::new();
static HITS: AtomicUsize = AtomicUsize::new(0);
static MISSES: AtomicUsize = AtomicUsize::new(0);

/// `$WOW_NORMAL_LOG=1`: print the first lookups, hits and misses, to check the path mapping.
fn log_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("WOW_NORMAL_LOG").is_ok_and(|v| v == "1"))
}

fn walk(root: &Path, dir: &Path, out: &mut HashMap<String, String>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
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

/// Register the `normals://` source and index the folder. Call before `AssetPlugin` builds.
pub fn register(app: &mut App, data_dir: &Path) {
    let root: Option<PathBuf> = std::env::var_os("WOW_NORMALS")
        .map(PathBuf::from)
        .or_else(|| data_dir.parent().map(|p| p.join("NormalMaps")))
        .filter(|p| p.is_dir());
    let Some(root) = root else {
        eprintln!("normal maps: no NormalMaps folder (set WOW_NORMALS); feature idle");
        return;
    };
    let mut names = HashMap::new();
    walk(&root, &root, &mut names);
    eprintln!("normal maps: {} indexed under {}", names.len(), root.display());
    let _ = INDEX.set(names);
    app.register_asset_source(
        "normals",
        AssetSourceBuilder::platform_default(&root.to_string_lossy(), None),
    );
    app.add_systems(Startup, |server: Res<AssetServer>| {
        let _ = SERVER.set(server.clone());
    });
}

/// The normal map for a diffuse texture handle, if its file exists. Non-sRGB, render-world only.
pub fn for_texture(texture: &Handle<Image>) -> Option<Handle<Image>> {
    let index = INDEX.get()?;
    let server = SERVER.get()?;
    // Composited textures (character skins) have no path, and no normal map.
    let path = texture.path()?;
    let p = path.path().to_str()?.to_ascii_lowercase();
    let stem = p.strip_suffix(".blp")?;
    let stem = match stem.rsplit_once('@') {
        Some((base, tag)) if matches!(tag, "rc" | "cr" | "cc") => base,
        _ => stem,
    };
    let Some(real) = index.get(&format!("{stem}_n.png")) else {
        let n = MISSES.fetch_add(1, Ordering::Relaxed);
        if log_on() && n < 30 {
            eprintln!("normal maps: miss {stem}_n.png");
        }
        return None;
    };
    let n = HITS.fetch_add(1, Ordering::Relaxed);
    if log_on() && n < 15 {
        eprintln!("normal maps: hit {real}");
    }
    Some(server.load_with_settings(
        format!("normals://{real}"),
        |s: &mut ImageLoaderSettings| {
            s.is_srgb = false;
            s.asset_usage = RenderAssetUsages::RENDER_WORLD;
        },
    ))
}

/// Strength lane for the shader: `$WOW_NORMAL_K` (default 1.0). Exaggerate it to check the effect.
pub fn strength() -> f32 {
    static K: OnceLock<f32> = OnceLock::new();
    *K.get_or_init(|| {
        std::env::var("WOW_NORMAL_K")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(1.0)
    })
}

/// `$WOW_NORMAL_FLIP=1` flips the green channel (maps authored green-up).
pub fn flip() -> f32 {
    static F: OnceLock<f32> = OnceLock::new();
    *F.get_or_init(|| {
        if std::env::var("WOW_NORMAL_FLIP").map(|v| v == "1").unwrap_or(false) { 1.0 } else { 0.0 }
    })
}
