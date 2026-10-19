//! The runaway-frame bound: a call that never returns fails itself instead of freezing the client,
//! and every frame gets the whole bound.

use std::time::Duration;

use crate::script::UiScript;

/// Short enough to keep the test instant, and far longer than the hook's 1M-instruction step.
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
