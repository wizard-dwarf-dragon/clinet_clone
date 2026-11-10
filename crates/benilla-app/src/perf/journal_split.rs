//! The journal's own frame split: where one frame's wall time went, by main schedule, and how
//! much of it was the interface. A live session is the only place the addon interface, the
//! network and a real crowd all run at once, and no offline capture reproduces that mix; so the
//! journal carries the split itself and a played hour names its own cost.
//!
//! - The `w_*` cells are wall ms per frame between marker schedules spliced into
//!   [`MainScheduleOrder`]: a schedule boundary is already a hard sync point, so a mark there
//!   moves nothing (unlike `WOW_FRAME_PHASES`' exclusive stamps inside `Update`). `w_out` is
//!   everything outside `Main`: the render extract, the event loop and any wait on the render
//!   thread. `w_pre` is `PreUpdate` and `StateTransition`; `w_post` is `SpawnScene` and
//!   `PostUpdate`.
//! - The `ui_*` cells are the interface's own share, also ms per frame: `ui_tick` is the VM's
//!   tick (queued events and every `OnUpdate`), `ui_paint` the layout resolve, text measure,
//!   extract, convert, diff and mesh rebuild, and `ui_events` the handlers of events the client
//!   fired at the VM outside its tick. The first two fall inside `w_update`; `ui_events` falls
//!   wherever the firing system ran.
//!
//! Armed at boot for a run that journals ([`super::journal::journal_wanted_at_boot`]); a journal
//! switched on mid-session leaves the cells empty, not zero.

use std::time::Instant;

use bevy::app::{First, Last, MainScheduleOrder, PostUpdate, RunFixedMainLoop, Update};
use bevy::ecs::schedule::{ExecutorKind, ScheduleLabel};
use bevy::prelude::*;

/// The header's cells, in row order.
pub(super) const HEADER: &str =
    "w_out,w_first,w_pre,w_fixed,w_update,w_post,w_last,ui_tick,ui_paint,ui_events";

/// The wall spans, in header order; the index is the mark that closes each.
const SPANS: usize = 7;
/// The interface cells after them.
const UI_CELLS: usize = 3;

/// The marker schedules; the index is the span the mark closes.
#[derive(ScheduleLabel, Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct SplitMark(u8);

/// One journal second's sums.
#[derive(Resource, Default)]
pub(super) struct FrameSplit {
    /// The previous mark, whichever it was.
    last: Option<Instant>,
    /// Seconds per span, and how many times each closed: the journal flushes from inside
    /// `Update`, so the spans before and after it have closed a different number of times.
    sum: [f64; SPANS],
    closed: [u32; SPANS],
    /// Microseconds per interface cell, and the frames they were summed over.
    ui: [u64; UI_CELLS],
    ui_frames: u32,
}

impl FrameSplit {
    /// Drop what has accumulated: the journal just opened and the sums predate it.
    pub(super) fn restart(&mut self) {
        *self = Self {
            last: self.last,
            ..Self::default()
        };
    }

    /// The row's cells, `,<one per header cell>`, and the reset.
    pub(super) fn columns(&mut self) -> String {
        let mut s = String::new();
        for (sum, n) in self.sum.iter().zip(self.closed) {
            if n == 0 {
                s.push(',');
            } else {
                s.push_str(&format!(",{:.3}", sum * 1000.0 / f64::from(n)));
            }
        }
        for us in self.ui {
            if self.ui_frames == 0 {
                s.push(',');
            } else {
                s.push_str(&format!(
                    ",{:.3}",
                    us as f64 / 1000.0 / f64::from(self.ui_frames)
                ));
            }
        }
        self.restart();
        s
    }
}

/// The cells of a run that did not arm the split.
pub(super) fn empty_columns() -> String {
    ",".repeat(SPANS + UI_CELLS)
}

/// Splice the marks in and start the interface's meter.
pub(super) fn arm(app: &mut App) {
    {
        // A harness app with no `Main` schedule has nothing to split.
        let Some(mut order) = app.world_mut().get_resource_mut::<MainScheduleOrder>() else {
            return;
        };
        // `RunFixedMainLoop` rather than `StateTransition` closes the pre span: `StatesPlugin`
        // splices its schedule in after `PreUpdate` whenever it happens to build, and a mark
        // placed against it would land on either side by plugin order.
        order.insert_before(First, SplitMark(0));
        order.insert_after(First, SplitMark(1));
        order.insert_before(RunFixedMainLoop, SplitMark(2));
        order.insert_after(RunFixedMainLoop, SplitMark(3));
        order.insert_after(Update, SplitMark(4));
        order.insert_after(PostUpdate, SplitMark(5));
        order.insert_after(Last, SplitMark(6));
    }
    app.init_resource::<FrameSplit>();
    for i in 0..SPANS {
        let label = SplitMark(i as u8);
        app.add_systems(label, move |mut split: ResMut<FrameSplit>| {
            let now = Instant::now();
            if let Some(prev) = split.last.replace(now) {
                split.sum[i] += (now - prev).as_secs_f64();
                split.closed[i] += 1;
            }
        });
        // One system: the parallel executor's task scope would be the mark's whole cost.
        app.edit_schedule(label, |schedule| {
            schedule.set_executor_kind(ExecutorKind::SingleThreaded);
        });
    }
    app.init_resource::<crate::ui_script::UiCostWanted>();
    app.world_mut()
        .resource_mut::<crate::ui_script::UiCostWanted>()
        .0 = true;
    app.add_systems(Last, meter_ui);
}

/// Fold this frame's interface cost in. Both producers are optional: the split must not be the
/// reason a build without the interface fails to start.
fn meter_ui(
    mut split: ResMut<FrameSplit>,
    cost: Option<Res<crate::ui_script::UiFrameCost>>,
    mesh: Option<Res<crate::ui_pass::UiMeshCost>>,
    script: Option<NonSendMut<benilla_ui::script::UiScript>>,
) {
    split.ui_frames += 1;
    // `stamped`, or the previous frame's phases count twice (`UiFrameCost::stamped`).
    if let Some(cost) = cost.filter(|c| c.stamped) {
        split.ui[0] += cost.tick as u64;
        split.ui[1] +=
            (cost.resolve + cost.measure + cost.extract + cost.convert + cost.diff) as u64;
    }
    if let Some(mesh) = mesh.filter(|m| m.rebuilt) {
        split.ui[1] += mesh.total as u64;
    }
    if let Some(mut script) = script {
        split.ui[2] += script.take_fired_nanos() / 1000;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_header_names_one_cell_per_column() {
        assert_eq!(HEADER.split(',').count(), SPANS + UI_CELLS);
        assert_eq!(empty_columns().matches(',').count(), SPANS + UI_CELLS);
    }

    #[test]
    fn a_span_divides_by_its_own_closes_and_an_unclosed_one_stays_empty() {
        let mut split = FrameSplit {
            ui_frames: 2,
            ..FrameSplit::default()
        };
        split.sum[0] = 0.004;
        split.closed[0] = 2;
        split.sum[4] = 0.009;
        split.closed[4] = 3;
        split.ui = [3000, 500, 0];
        let cells = split.columns();
        assert_eq!(cells, ",2.000,,,,3.000,,,1.500,0.250,0.000");
        // The flush restarts the second.
        assert_eq!(split.columns(), empty_columns());
    }

    #[test]
    fn the_marks_run_in_order_and_each_closes_its_own_span() {
        let mut app = App::new();
        arm(&mut app);
        app.update();
        app.update();
        let split = app.world().resource::<FrameSplit>();
        // The first frame's opening mark has no predecessor; every other mark closed twice.
        assert_eq!(split.closed, [1, 2, 2, 2, 2, 2, 2]);
        assert_eq!(split.ui_frames, 2);
    }
}
