//! The compiled-chunk cache's contract: a cached chunk behaves exactly as a parsed one, and a
//! cache that answers rubbish costs a parse rather than a wrong chunk.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::script::{ChunkCache, UiScript};

/// An in-memory cache that can also be told to lie, since the point of the fallback is what
/// happens when an entry is not what it claims.
#[derive(Default)]
struct Probe {
    rows: Mutex<HashMap<String, Vec<u8>>>,
    /// Hand this back instead of the stored entry, if set.
    poison: Mutex<Option<Vec<u8>>>,
    hits: Mutex<u32>,
    forgets: Mutex<u32>,
}

/// FNV-1a over the source, so this probe keys on the bytes like the real cache does: it is
/// installed process-wide for the whole test binary, and a key that collided would hand another
/// test's chunk the wrong code.
fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x1000_0000_01b3)
    })
}

impl ChunkCache for Probe {
    fn key(&self, source: &[u8], name: &str) -> String {
        format!("{name}:{:016x}", fnv(source))
    }
    fn get(&self, key: &str) -> Option<Vec<u8>> {
        if let Some(bad) = self.poison.lock().unwrap().clone() {
            return Some(bad);
        }
        let hit = self.rows.lock().unwrap().get(key).cloned();
        if hit.is_some() {
            *self.hits.lock().unwrap() += 1;
        }
        hit
    }
    fn put(&self, key: &str, bytecode: &[u8]) {
        self.rows
            .lock()
            .unwrap()
            .insert(key.to_string(), bytecode.to_vec());
    }
    fn forget(&self, _key: &str) {
        *self.forgets.lock().unwrap() += 1;
    }
}

/// One test, because the cache is installed process-wide and installed once: a second test could
/// not install its own, and would be reading this one's.
#[test]
fn a_cached_chunk_runs_the_same_code_keeps_its_line_numbers_and_survives_a_bad_entry() {
    let probe: &'static Probe = Box::leak(Box::new(Probe::default()));
    crate::script::install_chunk_cache(Box::new(ProbeRef(probe)));

    let s = UiScript::new().unwrap();
    let src = "CacheProbe = (CacheProbe or 0) + 1\n\
               function CacheProbeRaise()\n\
               \x20   error(\"from the cached chunk\")\n\
               end\n";

    // First run: a miss that fills the cache.
    s.run_chunk_named(src.as_bytes(), "@Interface\\AddOns\\Probe\\Probe.lua")
        .expect("the chunk runs");
    assert_eq!(s.eval::<i64>("return CacheProbe").unwrap(), 1);
    let after_first = *probe.hits.lock().unwrap();

    // Second run of the same bytes: served from the cache, and it does the same thing.
    s.run_chunk_named(src.as_bytes(), "@Interface\\AddOns\\Probe\\Probe.lua")
        .expect("the cached chunk runs");
    assert_eq!(s.eval::<i64>("return CacheProbe").unwrap(), 2);
    assert!(
        *probe.hits.lock().unwrap() > after_first,
        "the second run must come from the cache, or this test proves nothing"
    );

    // The traceback still names the file and the line: the dump keeps its debug info, because
    // `debugstack` is an addon-facing verb.
    let err = s.eval::<()>("CacheProbeRaise()").unwrap_err().to_string();
    assert!(
        err.contains("Probe.lua") && err.contains(":3:"),
        "a cached chunk must raise with its own file and line: {err}"
    );

    // An entry that is not loadable bytecode is not the player's problem: it is dropped and the
    // source is parsed instead.
    *probe.poison.lock().unwrap() = Some(b"\x1bLua this is not a dump".to_vec());
    s.run_chunk_named(src.as_bytes(), "@Interface\\AddOns\\Probe\\Probe.lua")
        .expect("a rubbish entry falls back to the source");
    assert_eq!(s.eval::<i64>("return CacheProbe").unwrap(), 3);
    assert!(
        *probe.forgets.lock().unwrap() >= 1,
        "and the entry the loader refused is dropped"
    );
}

/// A `'static` borrow of the probe, so the installed box and the test share one.
struct ProbeRef(&'static Probe);

impl ChunkCache for ProbeRef {
    fn key(&self, source: &[u8], name: &str) -> String {
        self.0.key(source, name)
    }
    fn get(&self, key: &str) -> Option<Vec<u8>> {
        self.0.get(key)
    }
    fn put(&self, key: &str, bytecode: &[u8]) {
        self.0.put(key, bytecode);
    }
    fn forget(&self, key: &str) {
        self.0.forget(key);
    }
}
