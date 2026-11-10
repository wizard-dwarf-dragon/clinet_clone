//! The frame-cost meters the pill reads: a rolling window each of wall frame time and process
//! CPU per frame.
//! While synced, wall frame time measures the display's present grant, not our cost, so the CPU
//! series is the pill's headline and `wall` only feeds the dim fps and the hitch log.

use std::collections::VecDeque;

use bevy::prelude::*;
use bevy::time::Real;

use super::clock::{main_thread_cpu_secs, process_cpu_secs};

/// Recent frames kept for the pill's windowed means (~5 s at 60 fps, ~2.5 s at 120).
pub(super) const SAMPLE_WINDOW: usize = 300;

/// Frame duration above which a frame is logged as a hitch, far above any present interval.
const HITCH_LOG_MS: f32 = 250.0;

/// A rolling window of one cost series, in milliseconds, capped at its own length.
#[derive(Clone)]
pub(super) struct Series {
    samples: VecDeque<f32>,
    cap: usize,
}

impl Series {
    fn new(cap: usize) -> Self {
        Self {
            samples: VecDeque::with_capacity(cap),
            cap,
        }
    }

    fn push(&mut self, ms: f32) {
        if self.samples.len() == self.cap {
            self.samples.pop_front();
        }
        self.samples.push_back(ms);
    }

    pub(super) fn len(&self) -> usize {
        self.samples.len()
    }

    /// Windowed mean; `None` on an empty window tells "no data" from "zero cost".
    pub(super) fn mean(&self) -> Option<f32> {
        (!self.samples.is_empty())
            .then(|| self.samples.iter().sum::<f32>() / self.samples.len() as f32)
    }

    /// The worst sample in the window; `None` on an empty one. A mean hides the shape of a
    /// stutter — 60 good frames and one 200 ms frame average out to something that reads fine.
    pub(super) fn worst(&self) -> Option<f32> {
        self.samples.iter().copied().reduce(f32::max)
    }
}

/// The per-frame cost meters; `Clone` is for the HUD's 4 Hz snapshot.
#[derive(Resource, Clone)]
pub(super) struct FrameStats {
    /// Wall frame interval: the present grant while synced, our cost only when uncapped.
    pub(super) wall: Series,
    /// Process CPU per frame, user+system across every thread (`getrusage`).
    pub(super) cpu: Series,
    prev_cpu_secs: Option<f64>,
    /// The main thread's CPU per frame, sampled pinned to that thread.
    pub(super) main: Series,
    prev_main_secs: Option<f64>,
}

impl Default for FrameStats {
    fn default() -> Self {
        Self {
            wall: Series::new(SAMPLE_WINDOW),
            cpu: Series::new(SAMPLE_WINDOW),
            main: Series::new(SAMPLE_WINDOW),
            prev_cpu_secs: None,
            prev_main_secs: None,
        }
    }
}

impl FrameStats {
    /// Windowed mean frames per second; it cannot see cost, so the pill draws it dim.
    pub(super) fn fps(&self) -> f32 {
        match self.wall.mean() {
            Some(mean) if mean > 0.0 => 1000.0 / mean,
            _ => 0.0,
        }
    }

    /// Feed `(wall_ms, cpu_ms)` frames without the clocks, for tests; returns the clock it left
    /// off at.
    #[cfg(test)]
    pub(super) fn feed_frames(&mut self, frames: &[(f32, f32)], start_t: f32, dt: f32) -> f32 {
        let mut t = start_t;
        for &(wall, cpu) in frames {
            self.wall.push(wall);
            self.cpu.push(cpu);
            // A fixed main-thread share, so a test can tell the two series apart.
            self.main.push(cpu * 0.5);
            t += dt;
        }
        t
    }
}

/// Sample both meters for this frame.
pub(super) fn sample_frame_time(
    // Pinned to the main thread: `main_thread_cpu_secs` reads the calling thread's clock.
    _pin: bevy::ecs::system::NonSendMarker,
    time: Res<Time<Real>>,
    mut stats: ResMut<FrameStats>,
    split: Option<Res<super::journal_split::FrameSplit>>,
) {
    let wall_ms = time.delta_secs() * 1000.0;
    stats.wall.push(wall_ms);

    let cpu = process_cpu_secs();
    if let (Some(prev), Some(n)) = (stats.prev_cpu_secs, cpu) {
        stats.cpu.push(((n - prev) * 1000.0) as f32);
    }
    stats.prev_cpu_secs = cpu;
    let main = main_thread_cpu_secs();
    if let (Some(prev), Some(n)) = (stats.prev_main_secs, main) {
        stats.main.push(((n - prev) * 1000.0) as f32);
    }
    stats.prev_main_secs = main;

    // The first frame's delta is the startup gap, not a hitch.
    if wall_ms > HITCH_LOG_MS && stats.wall.len() > 1 {
        // A run that journals names the schedule it was spent in; the same line without.
        match split.and_then(|s| s.worst_recent()) {
            Some(split) => {
                warn!("frame hitch: {wall_ms:.0} ms (main thread blocked this long): {split}")
            }
            None => warn!("frame hitch: {wall_ms:.0} ms (main thread blocked this long)"),
        }
    }
}

/// `WOW_FLASH_TRACE=1`: a frame-cost line a second, for a stutter that is the whole client.
///
/// The hitch warning above only fires past 250 ms, so a client running at 25 fps instead of 150
/// says nothing at all — and "the entire client stutters" is exactly that shape. This prints the
/// three meters together, which is the part that distinguishes causes: `wall` far above `cpu` is
/// waiting on the GPU or the present, `main` close to `wall` is the main thread doing the work,
/// and a `worst` far above the mean is a few bad frames rather than a uniformly slow second.
pub(super) fn trace_frame_cost(
    stats: Res<FrameStats>,
    time: Res<Time<Real>>,
    // `WOW_GPU_MS=1`'s whole-frame GPU duration, absent unless that meter is armed too.
    gpu: Option<Res<super::gpu::GpuMsShared>>,
    mut window_start: Local<Option<f32>>,
    mut armed: Local<Option<bool>>,
    // The worst frame *in this second*, which the windowed `worst` below cannot show: that one
    // spans 300 samples, so a single bad frame haunts five seconds of reports and there is no
    // telling a fresh lurch from an old one.
    mut spike: Local<f32>,
) {
    if !*armed.get_or_insert_with(|| std::env::var_os("WOW_FLASH_TRACE").is_some()) {
        return;
    }
    *spike = spike.max(time.delta_secs() * 1000.0);
    let now = time.elapsed_secs();
    let start = *window_start.get_or_insert(now);
    if now - start < 1.0 {
        return;
    }
    *window_start = Some(now);
    let this_second = std::mem::take(&mut *spike);
    let ms = |s: &Series| s.mean().unwrap_or(0.0);
    // The GPU half, when `WOW_GPU_MS=1` armed it. This is the comparison that matters with vsync
    // off: the CPU can queue frames faster than the GPU drains them, so `wall` reads a healthy
    // 60 fps while the picture on screen is seconds behind and input feels disconnected. A `gpu`
    // far above `wall` is that, and nothing in the CPU meters can show it.
    let gpu_ms = gpu
        .map(|g| g.0.load(std::sync::atomic::Ordering::Relaxed) as f64 / 1.0e6)
        .filter(|&ms| ms > 0.0);
    let gpu_part = match gpu_ms {
        Some(ms) => format!(", gpu {ms:.1} ms"),
        None => String::new(),
    };
    info!(
        "flash: frame cost — {:.0} fps, wall {:.1} ms (spike {this_second:.0} this second, \
         worst {:.0} windowed), cpu {:.1} ms, main {:.1} ms{gpu_part}",
        stats.fps(),
        ms(&stats.wall),
        stats.wall.worst().unwrap_or(0.0),
        ms(&stats.cpu),
        ms(&stats.main),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_windows_roll_and_the_means_are_windowed() {
        let mut s = FrameStats::default();
        let loud: Vec<_> = (0..100).map(|_| (33.2, 30.0)).collect();
        let calm: Vec<_> = (0..SAMPLE_WINDOW).map(|_| (16.6, 8.0)).collect();
        let mut t = s.feed_frames(&loud, 0.0, 1.0 / 30.0);
        t = s.feed_frames(&calm, t, 1.0 / 60.0);
        let _ = t;

        assert_eq!(s.wall.len(), SAMPLE_WINDOW, "the window is capped");
        let cpu = s.cpu.mean().expect("cpu has samples");
        assert!(
            (cpu - 8.0).abs() < 0.01,
            "the loud prefix must have rolled out, got {cpu}"
        );
        assert!(
            (s.fps() - 1000.0 / 16.6).abs() < 0.5,
            "fps is the windowed wall mean's reciprocal, got {}",
            s.fps()
        );
    }

    #[test]
    fn no_data_is_not_zero_cost() {
        let s = FrameStats::default();
        assert!(s.cpu.mean().is_none());
        assert_eq!(s.fps(), 0.0);
    }
}
