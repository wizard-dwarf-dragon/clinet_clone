//! The runaway-frame bound: a call that never returns fails itself instead of freezing the client,
//! and every frame gets the whole bound.

use std::time::Duration;

use crate::script::UiScript;

/// Short enough to keep the test instant, and far longer than the hook's 1M-instruction step.
/// Below [`crate::script::RUNAWAY_REPEAT_SECS`], so the tests that trip once are not also
/// measuring the tightening — [`the_bound_tightens_once_it_has_tripped`] is what reads that.
const LIMIT: Duration = Duration::from_millis(80);

#[test]
fn a_loop_that_never_ends_fails_its_own_call_and_names_where_it_was() {
    let s = UiScript::new().expect("a VM");
    s.set_runaway_limit(LIMIT);

    let err = s
        .lua()
        .load("while true do end")
        .set_name("Interface\\AddOns\\Stuck\\Stuck.lua")
        .exec()
        .expect_err("a loop with no exit is stopped");
    let text = err.to_string();
    assert!(
        text.contains("non-terminating loop"),
        "the raise says what it decided: {text}"
    );
    // The player's log has to name the file, or the next freeze is another bisect.
    assert!(
        text.contains("Stuck.lua"),
        "the raise names the chunk it stopped in: {text}"
    );

    // The VM is still usable: the bound failed one call, it did not poison the state.
    s.lua()
        .load("benilla_runaway_test = 1 + 1")
        .exec()
        .expect("the VM survives its own refusal");
}

#[test]
fn a_frame_is_not_charged_the_one_before_it() {
    let s = UiScript::new().expect("a VM");
    s.set_runaway_limit(LIMIT);
    // Spend the whole bound without ever being inside Lua for it: wall time passes between
    // frames, which is exactly what the mark exists to forgive.
    std::thread::sleep(LIMIT * 2);
    s.mark_vm_entry();
    s.lua()
        .load("local n = 0 for i = 1, 100 do n = n + i end")
        .exec()
        .expect("a short call in a fresh frame runs");

    // Without the mark the same sleep would have spent it, and the next long-enough call raises.
    std::thread::sleep(LIMIT * 2);
    let err = s.lua().load("while true do end").exec();
    assert!(err.is_err(), "an unmarked frame still runs out");
}

#[test]
fn a_swallowed_runaway_still_reaches_the_host() {
    let s = UiScript::new().expect("a VM");
    s.set_runaway_limit(LIMIT);

    // The shape that froze two live sessions and logged nothing: the loop runs under the addon's
    // own `pcall`, so the bound's raise never becomes a script error and the host sees a 15 s
    // frame with no line naming it.
    s.lua()
        .load("benilla_swallowed = pcall(function() while true do end end)")
        .set_name("Interface\\AddOns\\Stuck\\Stuck.lua")
        .exec()
        .expect("the pcall catches the bound's raise, so the chunk itself succeeds");
    assert_eq!(
        s.lua().globals().get::<bool>("benilla_swallowed").ok(),
        Some(false),
        "the pcall caught it — nothing raised out of the chunk"
    );
    assert!(
        s.errors().is_empty(),
        "and it is nobody's script error: {:?}",
        s.errors()
    );

    let reports = s.take_runaway_reports();
    assert_eq!(reports.len(), 1, "one trip, one line: {reports:?}");
    assert!(
        reports[0].contains("Stuck.lua") && reports[0].contains("non-terminating loop"),
        "the host's line names the chunk and what was decided: {}",
        reports[0]
    );
    assert!(
        s.take_runaway_reports().is_empty(),
        "a drain empties it, so the log says it once per trip"
    );
}

#[test]
fn the_bound_tightens_once_it_has_tripped() {
    let s = UiScript::new().expect("a VM");
    s.set_runaway_limit(LIMIT);

    let first = std::time::Instant::now();
    assert!(
        s.lua().load("while true do end").exec().is_err(),
        "the first trip takes the whole bound"
    );
    let first = first.elapsed();

    s.mark_vm_entry();
    let second = std::time::Instant::now();
    assert!(
        s.lua().load("while true do end").exec().is_err(),
        "and so does the second"
    );
    let second = second.elapsed();

    // A quarter of the bound armed, so the client keeps drawing instead of reading as frozen.
    assert!(
        second < first / 2,
        "the second trip is cut short: {first:?} then {second:?}"
    );
}
