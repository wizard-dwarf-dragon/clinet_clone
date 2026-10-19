//! The compiled-chunk cache: `benilla-config/cache/lua/`, one file per chunk.
//!
//! A UI load's biggest removable cost is the Lua compile. Over the player's enabled addons — 1,471
//! files, 70 MiB — **parsing is 703 ms and loading the same chunks as 5.1 bytecode is 74 ms**.
//! Running them is the other half of the load and is not cacheable: the tables they build are what
//! an addon *is*. So this keeps the compile and nothing else.
//!
//! **Why it cannot go wrong quietly.** The key is a hash of the chunk's own bytes and its name, so
//! an edited file is a different entry and a stale one is simply never asked for. A file that is
//! asked for and is truncated, corrupt, or from another Lua build fails `lua_undump`'s header
//! check, and [`UiScript::run_chunk_cached`](benilla_ui::script::UiScript::run_chunk_cached) parses
//! the source instead — a bad entry costs the parse it meant to save, never a wrong chunk.
//!
//! The folder is disposable: deleting it costs one slow load. It is capped at [`CAP_BYTES`],
//! checked once per session, and emptied wholesale when it is over — a cache that needs an
//! eviction policy would need bookkeeping that costs more than it saves.

use bevy::prelude::info;
use std::hash::{BuildHasher, Hash, Hasher};
use std::path::PathBuf;

use benilla_ui::script::ChunkCache;

/// How much compiled Lua the folder may hold before a session empties it: the player's own set
/// dumps to about 85 MiB, so this is a few interface generations' worth.
pub const CAP_BYTES: u64 = 512 * 1024 * 1024;

/// The on-disk cache, or a no-op when there is no state folder (a capture run).
pub struct LuaChunkCache {
    dir: Option<PathBuf>,
}

impl LuaChunkCache {
    /// Open (and if it is over [`CAP_BYTES`], empty) the cache folder.
    pub fn open() -> LuaChunkCache {
        let Some(dir) = crate::local_state::lua_cache_dir() else {
            return LuaChunkCache { dir: None };
        };
        if let Ok(size) = folder_bytes(&dir) {
            if size > CAP_BYTES {
                info!(
                    "lua cache: {} MiB over the {} MiB cap — emptied",
                    size / (1024 * 1024),
                    CAP_BYTES / (1024 * 1024)
                );
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
        if std::fs::create_dir_all(&dir).is_err() {
            return LuaChunkCache { dir: None };
        }
        LuaChunkCache { dir: Some(dir) }
    }

    fn path(&self, key: &str) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join(format!("{key}.luac")))
    }
}

/// The folder's size, files only, one level deep: the cache writes no subdirectories.
fn folder_bytes(dir: &std::path::Path) -> std::io::Result<u64> {
    let mut total = 0;
    for entry in std::fs::read_dir(dir)? {
        total += entry?.metadata()?.len();
    }
    Ok(total)
}

impl ChunkCache for LuaChunkCache {
    /// The chunk's bytes and its name. The name is in the dump (it is what a traceback prints),
    /// so two files with the same text under different names are different entries.
    fn key(&self, source: &[u8], name: &str) -> String {
        // Fixed seeds, not `AHasher::default()`: that one is seeded per process, so every session
        // would hash the same file to a different name, find nothing, and rewrite the whole cache
        // — which is exactly what the first build of this did (4,776 entries, 477 MiB, and a
        // steady 1,592 misses a run). A cache key has to be a property of the bytes alone.
        let mut h = ahash::RandomState::with_seeds(
            0x6265_6e69_6c6c_6100,
            0x6c75_615f_6368_756e,
            0x6b5f_6361_6368_6531,
            0x0000_0000_0000_0001,
        )
        .build_hasher();
        source.hash(&mut h);
        name.hash(&mut h);
        format!("{:016x}", h.finish())
    }

    fn get(&self, key: &str) -> Option<Vec<u8>> {
        std::fs::read(self.path(key)?).ok()
    }

    fn put(&self, key: &str, bytecode: &[u8]) {
        let Some(path) = self.path(key) else {
            return;
        };
        // Written through a temp file in the same folder: a half-written entry that a crash left
        // behind would be read back whole by its hash name and only then fail its header check.
        let tmp = path.with_extension("tmp");
        if std::fs::write(&tmp, bytecode).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }

    fn forget(&self, key: &str) {
        if let Some(path) = self.path(key) {
            let _ = std::fs::remove_file(path);
        }
    }
}
