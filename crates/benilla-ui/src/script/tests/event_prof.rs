//! Per-event cost attribution. The tests assert names, fan-out widths and which frame a fan-out's
//! time was charged to, never a duration — except where one handler is made deliberately slower
//! than another and only their *order* is asserted.

use super::common::script;
use crate::script::{EventRow, ScriptValue, UiScript};

fn row(rows: &[EventRow], event: &str) -> Option<EventRow> {
    rows.iter().find(|r| r.event == event).cloned()
}

/// Recording, with no periodic report: the tests read the window directly.
fn armed() -> UiScript {
    let s = script();
    s.profile_events(true, 0.0);
    s
}

/// Enough Lua to be reliably slower than an empty handler, without a clock read: `GetTime()` only
/// advances once a tick, so a handler cannot wait, it can only work.
const BUSY: &str = "local t = {} for i = 1, 40000 do t[i] = i * 2 end";

#[test]
fn an_events_cost_is_charged_to_the_event_and_not_to_the_library_frame() {
    let mut s = armed();
    // The shape that made this profiler necessary: *one* frame registered for several events, as
    // every addon library does, so `(frame, script)` cannot tell the events apart.
    s.run(&format!(
        r#"
        local lib = CreateFrame("Frame", "LibraryFrame")
        lib:RegisterEvent("QUEST_LOG_UPDATE")
        lib:RegisterEvent("BAG_UPDATE")
        lib:SetScript("OnEvent", function()
            if event == "QUEST_LOG_UPDATE" then {BUSY} end
        end)
        "#
    ))
    .unwrap();

    s.fire_event("BAG_UPDATE", vec![]);
    s.fire_event("QUEST_LOG_UPDATE", vec![]);
    assert!(s.errors().is_empty(), "{:?}", s.errors());

    let rows = s.event_profile();
    let heavy = row(&rows, "QUEST_LOG_UPDATE").expect("the busy event has a row");
    let light = row(&rows, "BAG_UPDATE").expect("the quiet event has a row");
    assert_eq!((heavy.fires, heavy.calls), (1, 1));
    assert_eq!((light.fires, light.calls), (1, 1));
    assert!(
        heavy.self_us > light.self_us,
        "the cost must follow the event, not the frame both share — the whole point of the \
         instrument: {rows:#?}"
    );
    assert_eq!(
        heavy.worst_frame.as_deref(),
        Some("LibraryFrame"),
        "and the fan-out's costliest handler is named: {rows:#?}"
    );
    // Costliest first, so the report's top row is the one to read.
    assert_eq!(
        rows.first().map(|r| r.event.as_str()),
        Some("QUEST_LOG_UPDATE")
    );
}

#[test]
fn one_fire_is_one_fire_however_wide_it_fans_out() {
    let mut s = armed();
    s.run(&format!(
        r#"
        for i = 1, 4 do
            local f = CreateFrame("Frame", "Listener"..i)
            f:RegisterEvent("UNIT_HEALTH")
            f:SetScript("OnEvent", function() if i == 3 then {BUSY} end end)
        end
        "#
    ))
    .unwrap();

    for _ in 0..3 {
        s.fire_event("UNIT_HEALTH", vec![ScriptValue::Str("player".into())]);
    }
    assert!(s.errors().is_empty(), "{:?}", s.errors());

    let r = row(&s.event_profile(), "UNIT_HEALTH").expect("row");
    assert_eq!(r.fires, 3, "three dispatches are three fires");
    assert_eq!(r.calls, 12, "each one called all four listeners");
    assert_eq!(
        r.worst_frame.as_deref(),
        Some("Listener3"),
        "the slow listener is named, not the first or the last"
    );
    assert!(
        r.worst_us >= r.worst_frame_us,
        "a fan-out cannot cost less than the handler inside it"
    );
    assert!(
        r.self_us >= r.worst_us,
        "three fires cannot total less than the worst one"
    );
}

#[test]
fn a_nested_event_is_charged_to_itself_and_not_twice() {
    let mut s = armed();
    // An outer handler that fires another event: the pattern behind the `feed_quest` reading,
    // where one engine event provokes a cascade and `[sys-timing]` can only see the total.
    s.run(&format!(
        r#"
        local outer = CreateFrame("Frame", "Outer")
        outer:RegisterEvent("OUTER_EVENT")
        outer:SetScript("OnEvent", function()
            BenillaFireInner()
        end)
        local inner = CreateFrame("Frame", "Inner")
        inner:RegisterEvent("INNER_EVENT")
        inner:SetScript("OnEvent", function() {BUSY} end)
        "#
    ))
    .unwrap();
    // The nested fire has to come from the engine's own path, which is what a Lua binding firing an
    // event does; `fire_event` from Rust is not reentrant into a running handler.
    let lua = s.lua();
    let f = lua
        .create_function(|lua, ()| {
            crate::script::tick::fire_event_into(lua, "INNER_EVENT", Vec::new());
            Ok(())
        })
        .unwrap();
    lua.globals().set("BenillaFireInner", f).unwrap();

    s.fire_event("OUTER_EVENT", vec![]);
    assert!(s.errors().is_empty(), "{:?}", s.errors());

    let rows = s.event_profile();
    let outer = row(&rows, "OUTER_EVENT").expect("outer row");
    let inner = row(&rows, "INNER_EVENT").expect("inner row");
    assert_eq!((outer.fires, inner.fires), (1, 1));
    assert!(
        inner.self_us > outer.self_us,
        "the work was the inner event's, so the inner row owns it: {rows:#?}"
    );
    assert!(
        outer.total_us >= inner.total_us,
        "the outer event's total includes what it provoked, which is how a cascade reads"
    );
    assert!(
        outer.worst_us < outer.total_us,
        "but its worst fan-out excludes it, or every event in a cascade reports the cascade"
    );
}

#[test]
fn an_event_nobody_listens_to_still_reports_that_it_fired() {
    let mut s = armed();
    s.fire_event("NOBODY_HOME", vec![]);
    let r =
        row(&s.event_profile(), "NOBODY_HOME").expect("a fire with no listener is still a fire");
    assert_eq!((r.fires, r.calls), (1, 0));
    assert_eq!(
        r.worst_frame, None,
        "and names no frame rather than inventing one"
    );
}

#[test]
fn unarmed_the_profiler_records_nothing() {
    let mut s = script();
    s.run(
        r#"
        local f = CreateFrame("Frame", "Listener")
        f:RegisterEvent("UNIT_HEALTH")
        f:SetScript("OnEvent", function() end)
        "#,
    )
    .unwrap();
    s.fire_event("UNIT_HEALTH", vec![]);
    assert!(
        s.event_profile().is_empty(),
        "an unarmed VM must not pay for a window it will never print"
    );
}
