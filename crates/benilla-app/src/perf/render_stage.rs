//! `WOW_RENDER_MS=1`: where the render app's own thread spends its frame, stage by stage.
//!
//! Every other meter in [`super`] watches the main thread. Bevy pipelines the render app onto a
//! thread of its own, so a frame's wall time is `max(main app, render app)` — and when the render
//! app is the longer of the two, `wall` climbs while `cpu`, `main` and even `gpu` all read
//! healthy. [`super::phases`] can say *that* this happened (its remainder prints as
//! `render+present`) but not where inside the render app the time went, because no stamp inside
//! `Main` can see that schedule.
//!
//! This stamps the boundaries of the stages bevy chains in [`Render`] — extract, meshes, views,
//! queue, sort, prepare, render, cleanup — and reports the mean of each over a second:
//!
//! ```text
//! flash: render thread — 9.4 ms/frame (worst 31.2), by stage: extract 1.1, meshes 0.2,
//!   views 0.4, queue 5.8, sort 0.1, prepare 1.5, render 0.2, cleanup 0.1
//! ```
//!
//! Reading it: `extract` scales with how many entities the main world hands over, `queue` and
//! `sort` with how many views × items those entities are binned into, `prepare` with the buffers
//! and bind groups written for them. A window full of model previews adds a camera *and* a
//! character scene per preview, and those two columns tell apart "too many things" from "too many
//! views of them" — which have different fixes.
//!
//! The stamps are ordinary systems holding one resource, so they serialize against each other but
//! not against the stages they bracket; a stage's parallelism is unperturbed. It is still opt-in,
//! since nine extra sync points on the render thread are not free.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use bevy::camera::Camera;
use bevy::prelude::*;
use bevy::render::Render;
use bevy::render::RenderApp;
use bevy::render::RenderSystems;

/// The stages, in the order [`bevy::render::RenderPlugin`] chains them, named for the report.
const STAGES: [&str; 9] = [
    "extract", "meshes", "views", "queue", "sort", "prepare", "render", "cleanup", "post",
];

/// Whether the meter is armed, read once.
pub(crate) fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("WOW_RENDER_MS").as_deref() == Ok("1"))
}

/// Nanoseconds the render thread spent per stage, summed over the frames since the last report.
/// Shared because the writer is the render world and the reader is the main one.
#[derive(Resource, Clone)]
pub(crate) struct RenderStagesShared(pub Arc<RenderStages>);

#[derive(Default)]
pub(crate) struct RenderStages {
    /// Per-stage sums, parallel to [`STAGES`].
    stage_ns: [AtomicU64; 9],
    /// Sum and high-water mark of the whole schedule, first stamp to last.
    total_ns: AtomicU64,
    worst_ns: AtomicU64,
    /// Frames the sums cover, so the reader can mean them.
    frames: AtomicU64,
}

/// The render world's stamps for the frame in flight: one per stage boundary, plus the close.
#[derive(Resource, Default)]
struct Marks([Option<Instant>; 10]);

/// One stamp system per boundary. Written out rather than generated so the ordering attributes
/// below can name each one.
macro_rules! stamp {
    ($name:ident, $slot:expr) => {
        fn $name(mut marks: ResMut<Marks>) {
            marks.0[$slot] = Some(Instant::now());
        }
    };
}

stamp!(mark0, 0);
stamp!(mark1, 1);
stamp!(mark2, 2);
stamp!(mark3, 3);
stamp!(mark4, 4);
stamp!(mark5, 5);
stamp!(mark6, 6);
stamp!(mark7, 7);
stamp!(mark8, 8);
stamp!(mark9, 9);

/// Fold the frame's stamps into the shared sums. A stage whose stamps did not both land is
/// skipped rather than counted as zero, so a missing boundary reads as a missing column and not
/// as a fast one.
fn accumulate(marks: Res<Marks>, shared: Res<RenderStagesShared>) {
    for slot in 0..9 {
        if let (Some(opened), Some(closed)) = (marks.0[slot], marks.0[slot + 1]) {
            shared.0.stage_ns[slot].fetch_add(span_ns(opened, closed), Ordering::Relaxed);
        }
    }
    if let (Some(first), Some(last)) = (marks.0[0], marks.0[9]) {
        let total = span_ns(first, last);
        shared.0.total_ns.fetch_add(total, Ordering::Relaxed);
        shared.0.worst_ns.fetch_max(total, Ordering::Relaxed);
    }
    shared.0.frames.fetch_add(1, Ordering::Relaxed);
}

/// `closed - opened` in nanoseconds, saturating: the stamps are ordered by the schedule, but a
/// clock that stepped backwards should cost a reading, not panic the render thread.
fn span_ns(opened: Instant, closed: Instant) -> u64 {
    closed.saturating_duration_since(opened).as_nanos() as u64
}

/// Main world, `Last`: report the second's means and reset the sums.
///
/// The view and draw counts ride along because they are what the stage columns are *per*: a
/// `render` column that doubled is a different problem depending on whether the number of active
/// views doubled with it. Draw counts come from [`super::gpu`]'s census, so they appear only when
/// `WOW_GPU_MS=1` armed that too; the view count is counted here and always shows.
fn report(
    time: Res<Time<Real>>,
    shared: Res<RenderStagesShared>,
    cameras: Query<&Camera>,
    census: Option<Res<super::WgpuCensusShared>>,
    mut window_start: Local<Option<f32>>,
) {
    let now = time.elapsed_secs();
    let start = *window_start.get_or_insert(now);
    if now - start < 1.0 {
        return;
    }
    *window_start = Some(now);
    // Read the frame count first: a frame that lands between this and the sums below contributes
    // its nanoseconds to the next window, which is a rounding error, where dividing by a count
    // that grew past the sums would read as a fast stage.
    let frames = shared.0.frames.swap(0, Ordering::Relaxed);
    if frames == 0 {
        return;
    }
    let mean_ms =
        |total: &AtomicU64| total.swap(0, Ordering::Relaxed) as f64 / frames as f64 / 1.0e6;
    let by_stage = STAGES
        .iter()
        .zip(&shared.0.stage_ns)
        .map(|(name, total)| format!("{name} {:.1}", mean_ms(total)))
        .collect::<Vec<_>>()
        .join(", ");
    let views = cameras.iter().filter(|cam| cam.is_active).count();
    let draws = census
        .map(|c| {
            let n = |counter: &AtomicU64| counter.load(Ordering::Relaxed);
            format!(
                ", draws {}+{} (shadow {}, ui {})",
                n(&c.0.draws_opaque),
                n(&c.0.draws_transparent),
                n(&c.0.draws_shadow),
                n(&c.0.draws_ui),
            )
        })
        .unwrap_or_default();
    info!(
        "flash: render thread — {:.1} ms/frame (worst {:.1}) across {views} active view(s){draws},          by stage: {by_stage}",
        mean_ms(&shared.0.total_ns),
        shared.0.worst_ns.swap(0, Ordering::Relaxed) as f64 / 1.0e6,
    );
}

pub(crate) fn plugin(app: &mut App) {
    if !enabled() {
        return;
    }
    let shared = Arc::new(RenderStages::default());
    app.insert_resource(RenderStagesShared(shared.clone()));
    // `Last`, not `Update`: the report holds nothing the frame's work wants and reads a clock, so
    // ordering it against `Update`'s systems would be nine hundred declarations for no effect.
    app.add_systems(Last, report);
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
        return;
    };
    render_app.insert_resource(RenderStagesShared(shared));
    render_app.init_resource::<Marks>();
    // Each stamp sits in the gap between two chained stages. The sets bevy chains are
    // `ExtractCommands → PrepareMeshes → ManageViews → Queue → PhaseSort → Prepare → Render →
    // Cleanup → PostCleanup`, so anchoring a stamp after one and before the next pins it to that
    // boundary exactly; `accumulate` closes the frame after the last of them.
    render_app.add_systems(
        Render,
        (
            mark0.before(RenderSystems::ExtractCommands),
            mark1
                .after(RenderSystems::ExtractCommands)
                .before(RenderSystems::PrepareMeshes),
            mark2
                .after(RenderSystems::PrepareMeshes)
                .before(RenderSystems::ManageViews),
            mark3
                .after(RenderSystems::ManageViews)
                .before(RenderSystems::Queue),
            mark4
                .after(RenderSystems::Queue)
                .before(RenderSystems::PhaseSort),
            mark5
                .after(RenderSystems::PhaseSort)
                .before(RenderSystems::Prepare),
            mark6
                .after(RenderSystems::Prepare)
                .before(RenderSystems::Render),
            mark7
                .after(RenderSystems::Render)
                .before(RenderSystems::Cleanup),
            mark8
                .after(RenderSystems::Cleanup)
                .before(RenderSystems::PostCleanup),
            (mark9, accumulate)
                .chain()
                .after(RenderSystems::PostCleanup),
        )
            .chain(),
    );
    info!(
        "perf: WOW_RENDER_MS armed — the render thread's own cost, by stage, once a second \
         (look for \"flash: render thread\")"
    );
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;

    use super::*;

    /// The fold attributes each gap to its own stage and the whole span to the total.
    #[test]
    fn the_stamps_fold_into_per_stage_sums() {
        let mut marks = Marks::default();
        let base = Instant::now();
        for slot in 0..10 {
            marks.0[slot] = Some(base + std::time::Duration::from_millis(slot as u64));
        }
        let shared = RenderStagesShared(Arc::new(RenderStages::default()));
        let mut world = World::new();
        world.insert_resource(marks);
        world.insert_resource(shared.clone());
        world.run_system_once(accumulate).expect("fold runs");

        for slot in 0..9 {
            assert_eq!(
                shared.0.stage_ns[slot].load(Ordering::Relaxed),
                1_000_000,
                "every gap is one millisecond"
            );
        }
        assert_eq!(shared.0.total_ns.load(Ordering::Relaxed), 9_000_000);
        assert_eq!(shared.0.worst_ns.load(Ordering::Relaxed), 9_000_000);
        assert_eq!(shared.0.frames.load(Ordering::Relaxed), 1);
    }

    /// A boundary that never stamped leaves its column empty instead of reading as instant.
    #[test]
    fn a_missing_boundary_is_not_counted_as_a_fast_stage() {
        let mut marks = Marks::default();
        let base = Instant::now();
        marks.0[0] = Some(base);
        marks.0[1] = Some(base + std::time::Duration::from_millis(2));
        let shared = RenderStagesShared(Arc::new(RenderStages::default()));
        let mut world = World::new();
        world.insert_resource(marks);
        world.insert_resource(shared.clone());
        world.run_system_once(accumulate).expect("fold runs");

        assert_eq!(shared.0.stage_ns[0].load(Ordering::Relaxed), 2_000_000);
        for slot in 1..9 {
            assert_eq!(shared.0.stage_ns[slot].load(Ordering::Relaxed), 0);
        }
        // No closing stamp, so the frame contributes no total to divide.
        assert_eq!(shared.0.total_ns.load(Ordering::Relaxed), 0);
    }
}
