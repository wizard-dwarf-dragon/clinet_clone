//! Freed heap pages, handed back to the kernel.
//!
//! glibc keeps what a thread frees in that thread's arena, and an arena shrinks only off its top.
//! The loader threads decode a world's tiles and models through transient buffers, so after a load
//! about a gigabyte of freed pages stays resident behind live allocations (Stormwind, parked:
//! 3.4 GiB anonymous resident, 2.5 after one trim). `malloc_trim` walks every arena and returns
//! its whole free pages.
//!
//! The trim runs on its own thread: it takes each arena's lock in turn (15-45 ms across all of
//! them mid-ride), and only an allocation in the arena under the lock waits for it. Rides trimmed
//! every five seconds showed no long frame at a trim.

use bevy::prelude::*;

/// Seconds between trims while playing. A ride at 20 yd/s re-grows ~300 MiB of freed pages in
/// five seconds, and trimming at that rate costs 0.1-0.2 ms a frame in faults on the pages taken
/// straight back; a minute apart it is unmeasurable and a quiet stretch still gets its memory back.
const TRIM_EVERY: f32 = 60.0;

/// Registers the periodic trim; nothing where the allocator has no trim.
pub(crate) fn plugin(app: &mut App) {
    if cfg!(all(target_os = "linux", target_env = "gnu")) {
        app.add_systems(Last, release_periodically);
    }
}

/// `Last`: one trim every [`TRIM_EVERY`] seconds of real time.
fn release_periodically(time: Res<Time<Real>>, mut due: Local<f32>) {
    let now = time.elapsed_secs();
    if now < *due {
        return;
    }
    // The first frame only arms the clock: startup's garbage goes at the loading screen's clear.
    if *due > 0.0 {
        release_freed_pages();
    }
    *due = now + TRIM_EVERY;
}

/// Returns the allocator's free pages to the kernel, off the calling thread. A trim already in
/// flight absorbs the call.
pub(crate) fn release_freed_pages() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        use std::sync::atomic::{AtomicBool, Ordering};
        static TRIMMING: AtomicBool = AtomicBool::new(false);
        if TRIMMING.swap(true, Ordering::AcqRel) {
            return;
        }
        let spawned = std::thread::Builder::new()
            .name("heap-trim".into())
            .spawn(|| {
                // SAFETY: `malloc_trim` takes no pointer and is thread-safe: it works under each
                // arena's own lock.
                unsafe { libc::malloc_trim(0) };
                TRIMMING.store(false, Ordering::Release);
            });
        if spawned.is_err() {
            TRIMMING.store(false, Ordering::Release);
        }
    }
}
