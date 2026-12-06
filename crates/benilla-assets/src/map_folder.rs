//! GFX (surface maps): the loose folders of per-texture maps that sit beside the game files
//! (`NormalMaps` with `foo_n.png`, `DepthMaps` with `foo_d.png`). Each mirrors the game's texture
//! paths in lower case plus a suffix. Both are found the same way, relative to where the game and
//! its install are (never a fixed path), and indexed once at startup so a map is only ever bound
//! where its file exists.
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Every place a map folder named `folder` may be, in order: `env` (the folder's override
/// variable) if set, where set and empty means none; else `preferred` (a folder the caller knows
/// belongs first, such as the one beside the normal maps in use), then `folder` and `../folder`
/// around each of the install search's folders (`bases`), then beside the `Data` dir in use.
pub(crate) fn candidates(
    folder: &str,
    env: Option<PathBuf>,
    preferred: Option<PathBuf>,
    bases: Vec<PathBuf>,
    data_dir: &Path,
) -> Vec<PathBuf> {
    if let Some(p) = env {
        // An explicit choice stands alone, so a wrong one is reported, not silently replaced.
        return if p.as_os_str().is_empty() {
            Vec::new()
        } else {
            vec![p]
        };
    }
    let mut out: Vec<PathBuf> = preferred.into_iter().collect();
    for base in bases {
        out.push(base.join(folder));
        out.push(base.join("..").join(folder));
    }
    // `..` and not `parent()`: through a linked `WoW` folder the OS resolves `..` where the link
    // points, which is where the maps sit beside the real install.
    out.push(data_dir.join("..").join(folder));
    out.push(data_dir.join("../..").join(folder));
    let mut seen = HashSet::new();
    out.retain(|p| seen.insert(p.clone()));
    out
}

/// The map folder to use, if any: the first of [`candidates`] that exists, canonical (a `..`
/// from a search rung reads badly in a log line; the canonical path is the real one).
pub(crate) fn find(
    folder: &str,
    env_var: &str,
    preferred: Option<PathBuf>,
    data_dir: &Path,
) -> Option<PathBuf> {
    let root = candidates(
        folder,
        std::env::var_os(env_var).map(PathBuf::from),
        preferred,
        benilla_formats::search_bases(),
        data_dir,
    )
    .into_iter()
    .find(|p| p.is_dir())?;
    Some(root.canonicalize().unwrap_or(root))
}

/// Every file under `root` whose name ends in `suffix` (lower case, such as `_n.png`), keyed by
/// its relative path in lower case with `/`, to the path as it is on disk.
pub(crate) fn index(root: &Path, suffix: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    walk(root, root, suffix, &mut out);
    out
}

fn walk(root: &Path, dir: &Path, suffix: &str, out: &mut HashMap<String, String>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(root, &p, suffix, out);
        } else if let Ok(rel) = p.strip_prefix(root) {
            let real = rel.to_string_lossy().replace('\\', "/");
            let key = real.to_ascii_lowercase();
            if key.ends_with(suffix) {
                out.insert(key, real);
            }
        }
    }
}

/// A game texture path as the indexes key it: lower case, `/`, no `.blp`, no sampler marker
/// (`World\Foo\Bar@cc.blp` -> `world/foo/bar`).
pub(crate) fn stem_of(texture_path: &str) -> String {
    let p = texture_path.replace('\\', "/").to_ascii_lowercase();
    let stem = p.strip_suffix(".blp").unwrap_or(&p);
    match stem.rsplit_once('@') {
        Some((base, "rc" | "cr" | "cc")) => base,
        _ => stem,
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_looked_for_around_every_base_then_beside_data_only() {
        let c = candidates(
            "NormalMaps",
            None,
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
        assert_eq!(
            c.last(),
            Some(&PathBuf::from("/srv/x/WoW/Data/../../NormalMaps"))
        );
        assert!(c
            .iter()
            .all(|p| p.starts_with("/g") || p.starts_with("/w") || p.starts_with("/srv/x")));
    }

    #[test]
    fn the_preferred_folder_is_tried_first() {
        let c = candidates(
            "DepthMaps",
            None,
            Some("/maps/DepthMaps".into()),
            vec!["/g".into()],
            Path::new("/d/Data"),
        );
        assert_eq!(c[0], PathBuf::from("/maps/DepthMaps"));
        assert_eq!(c[1], PathBuf::from("/g/DepthMaps"));
    }

    #[test]
    fn the_override_stands_alone_and_empty_means_none() {
        let only = candidates(
            "DepthMaps",
            Some("/mine".into()),
            Some("/maps/DepthMaps".into()),
            vec!["/g".into()],
            Path::new("/d/Data"),
        );
        assert_eq!(only, vec![PathBuf::from("/mine")]);
        let none = candidates(
            "DepthMaps",
            Some("".into()),
            None,
            vec!["/g".into()],
            Path::new("/d/Data"),
        );
        assert!(none.is_empty());
    }

    #[test]
    fn texture_paths_become_index_stems() {
        assert_eq!(stem_of(r"World\Foo\Bar@cc.blp"), "world/foo/bar");
        assert_eq!(stem_of("tileset/elwynn/grass.blp"), "tileset/elwynn/grass");
        assert_eq!(stem_of("a/b@xy"), "a/b@xy", "only sampler markers are cut");
    }

    #[test]
    fn the_index_keeps_only_the_suffix_and_the_real_case() {
        let dir = std::env::temp_dir().join(format!("map_folder_index_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("World/Sub")).unwrap();
        std::fs::write(dir.join("World/Sub/Stone_d.png"), b"").unwrap();
        std::fs::write(dir.join("World/Sub/stone_n.png"), b"").unwrap();
        let idx = index(&dir, "_d.png");
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(idx.len(), 1, "{idx:?}");
        assert_eq!(
            idx.get("world/sub/stone_d.png").map(String::as_str),
            Some("World/Sub/Stone_d.png")
        );
    }
}
