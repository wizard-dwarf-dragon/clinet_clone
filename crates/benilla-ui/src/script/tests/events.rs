//! Event registration and dispatch (`0x704d50`, `0x704f10`). Handlers read varargs through Lua
//! 5.0's implicit `arg` table: `...` is not a value in the 1.12 client's grammar.

use super::common::script;
use crate::script::*;

#[test]
fn fire_event_both_conventions_in_one_handler() {
    let mut s = script();
    s.run(
        r#"
        local f = CreateFrame("Frame", "EF")
        f:RegisterEvent("UNIT_HEALTH")
        f:SetScript("OnEvent", function(self, event, ...)
            r_this_eq_self = (this == self)         -- legacy `this` global == modern `self`
            r_event_global = event                  -- modern `event` arg
            r_event_eq     = (event == _G.event)    -- == legacy `event` global
            r_arg1_eq      = (arg1 == arg[1])        -- legacy `arg1` global == the vararg table
            r_arg1         = arg1
            r_arg2         = arg[2]
        end)
    "#,
    )
    .unwrap();

    s.fire_event(
        "UNIT_HEALTH",
        vec![ScriptValue::Str("player".into()), ScriptValue::Int(42)],
    );
    assert!(s.errors().is_empty(), "{:?}", s.errors());

    assert!(s.eval::<bool>("return r_this_eq_self").unwrap());
    assert_eq!(
        s.eval::<String>("return r_event_global").unwrap(),
        "UNIT_HEALTH"
    );
    assert!(s.eval::<bool>("return r_event_eq").unwrap());
    assert!(s.eval::<bool>("return r_arg1_eq").unwrap());
    assert_eq!(s.eval::<String>("return r_arg1").unwrap(), "player");
    assert_eq!(s.eval::<i64>("return r_arg2").unwrap(), 42);
}

#[test]
fn globals_are_restored_after_firing_nesting_safe() {
    let mut s = script();
    s.run(
        r#"
        this, event, arg1 = "outer_this", "outer_event", "outer_arg1"
        local f = CreateFrame("Frame", "NF")
        f:RegisterEvent("E")
        f:SetScript("OnEvent", function() end)
    "#,
    )
    .unwrap();
    s.fire_event("E", vec![ScriptValue::Str("x".into())]);
    // `0x704f10` sets the globals for the handler and restores the prior values after.
    let (t, e, a): (String, String, String) = s.eval("return this, event, arg1").unwrap();
    assert_eq!(
        (t.as_str(), e.as_str(), a.as_str()),
        ("outer_this", "outer_event", "outer_arg1")
    );
}

#[test]
fn handler_errors_are_collected_not_panicked() {
    let mut s = script();
    s.run(
        r#"
        local f = CreateFrame("Frame", "BoomF")
        f:RegisterEvent("E")
        f:SetScript("OnEvent", function() error("boom") end)
    "#,
    )
    .unwrap();
    s.fire_event("E", vec![]);
    let errs = s.errors();
    assert_eq!(errs.len(), 1, "{errs:?}");
    assert!(errs[0].contains("boom"), "{errs:?}");
}

/// Each event's listener list is tail-appended (`0x7052d0`) and walked head-first (`0x703e50`);
/// a duplicate registration returns early (`0x702264`).
#[test]
fn events_fire_in_registration_order_fifo() {
    let mut s = script();
    s.run(
        r#"
        order = ""
        local a = CreateFrame("Frame", "FA")
        local b = CreateFrame("Frame", "FB")
        local c = CreateFrame("Frame", "FC")
        a:RegisterEvent("E"); b:RegisterEvent("E"); c:RegisterEvent("E")
        a:SetScript("OnEvent", function() order = order .. "A" end)
        b:SetScript("OnEvent", function() order = order .. "B" end)
        c:SetScript("OnEvent", function() order = order .. "C" end)
    "#,
    )
    .unwrap();
    s.fire_event("E", vec![]);
    assert_eq!(s.eval::<String>("return order").unwrap(), "ABC");

    // A duplicate registration keeps A's position.
    s.run("FA:RegisterEvent('E'); order = ''").unwrap();
    s.fire_event("E", vec![]);
    assert_eq!(s.eval::<String>("return order").unwrap(), "ABC");

    // Unregistering frees B's node, so re-registering appends it at the tail.
    s.run("FB:UnregisterEvent('E'); FB:RegisterEvent('E'); order = ''")
        .unwrap();
    s.fire_event("E", vec![]);
    assert_eq!(s.eval::<String>("return order").unwrap(), "ACB");
}

/// Callers ask before hooking, when nothing is set yet (`Tablet-2.0.lua:2409`). Our kind table is
/// flat where the reference's is per widget type, so a Frame also answers true for `OnClick`.
#[test]
fn has_script_reports_the_kind_is_supported_not_that_one_is_set() {
    let s = script();
    s.run(r#"f = CreateFrame("Frame", "HasScriptProbe")"#)
        .unwrap();

    assert!(
        s.eval::<bool>(r#"return f:HasScript("OnMouseDown")"#)
            .unwrap(),
        "a frame must report it can carry OnMouseDown before one is set"
    );
    assert!(
        !s.eval::<bool>(r#"return f:HasScript("OnNotARealScript")"#)
            .unwrap(),
        "an unknown kind is false, not true"
    );

    // Tablet's idiom, end to end.
    let fired: bool = s
        .eval(
            r#"
            RAN = false
            if f:HasScript("OnMouseDown") then
                local prev = f:GetScript("OnMouseDown")
                f:SetScript("OnMouseDown", function() RAN = true end)
            end
            f:GetScript("OnMouseDown")()
            return RAN
        "#,
        )
        .unwrap();
    assert!(fired, "the guarded hook must install and run");

    // The flat table: a Frame says true for a Button-only kind, where the reference says false.
    assert!(
        s.eval::<bool>(r#"return f:HasScript("OnClick")"#).unwrap(),
        "over-permissive by design today — see the comment at the binding"
    );
}

/// The walk saves the next node before the handler runs (`0x703ee8`); AceEvent-2.0's fire-once
/// idiom unregisters inside its own handler.
#[test]
fn a_self_unregistering_handler_does_not_rob_its_successor() {
    let mut s = script();
    s.run(
        r#"
        log = {}
        for _, n in ipairs({"WalkA", "WalkB", "WalkC"}) do
            local f = CreateFrame("Frame", n)
            f:RegisterEvent("E")
            f:SetScript("OnEvent", function()
                table.insert(log, n)
                if n == "WalkB" then WalkB:UnregisterEvent("E") end
            end)
        end
    "#,
    )
    .unwrap();
    s.fire_event("E", vec![]);
    assert!(s.errors().is_empty(), "{:?}", s.errors());
    let log: Vec<String> = s.eval("return log").unwrap();
    assert_eq!(
        log,
        vec!["WalkA", "WalkB", "WalkC"],
        "the once-idiom's self-removal must not skip the next listener"
    );
    s.fire_event("E", vec![]);
    let log: Vec<String> = s.eval("return log").unwrap();
    assert_eq!(log, vec!["WalkA", "WalkB", "WalkC", "WalkA", "WalkC"]);
}

/// Unregistering the walk's saved next ends the dispatch, as the reference frees that node and
/// walks into its zeroed links; a frame registered mid-dispatch tail-appends and is still visited.
#[test]
fn mid_dispatch_removal_of_the_next_stops_and_append_is_visited() {
    let mut s = script();
    s.run(
        r#"
        log = {}
        local function reg(n, body)
            local f = CreateFrame("Frame", n)
            f:RegisterEvent("E2")
            f:SetScript("OnEvent", function() table.insert(log, n); if body then body() end end)
            return f
        end
        reg("NxA", function()
            NxB:UnregisterEvent("E2")   -- kill the walk's saved next
        end)
        reg("NxB")
        reg("NxC")
    "#,
    )
    .unwrap();
    s.fire_event("E2", vec![]);
    let log: Vec<String> = s.eval("return log").unwrap();
    assert_eq!(
        log,
        vec!["NxA"],
        "removing the saved next ends the dispatch"
    );

    s.run(
        r#"
        log = {}
        local function reg(n, body)
            local f = CreateFrame("Frame", n)
            f:RegisterEvent("E3")
            f:SetScript("OnEvent", function() table.insert(log, n); if body then body() end end)
        end
        reg("ApA", function()
            local f = CreateFrame("Frame", "ApLate")
            f:RegisterEvent("E3")
            f:SetScript("OnEvent", function() table.insert(log, "ApLate") end)
        end)
        reg("ApB")
    "#,
    )
    .unwrap();
    s.fire_event("E3", vec![]);
    let log: Vec<String> = s.eval("return log").unwrap();
    assert_eq!(
        log,
        vec!["ApA", "ApB", "ApLate"],
        "a tail-append during dispatch is still visited this dispatch"
    );
}

/// `RegisterAllEvents` (`0x774c20`, table `0x878ec0`, argc 1, arity 0) sends every event to the
/// frame's `OnEvent`; `UnregisterAllEvents` clears it too, which is how AceEvent-2.0 gets back to
/// per-event registration.
#[test]
fn register_all_events_takes_every_event_and_unregister_all_clears_it() {
    let mut s = script();
    s.run(
        r#"
        seen = {}
        All = CreateFrame("Frame", "AllEv")
        All:SetScript("OnEvent", function() table.insert(seen, event) end)
        "#,
    )
    .unwrap();

    assert_eq!(s.arity("All:RegisterAllEvents()").unwrap(), 0);

    for ev in [
        "PLAYER_LOGIN",
        "UNIT_HEALTH",
        "SOME_SERVER_EVENT_NOBODY_LISTED",
    ] {
        s.fire_event(ev, vec![]);
    }
    assert_eq!(
        s.eval::<i64>("return table.getn(seen)").unwrap(),
        3,
        "every event dispatched, whatever its name"
    );
    assert_eq!(
        s.eval::<String>("return seen[3]").unwrap(),
        "SOME_SERVER_EVENT_NOBODY_LISTED"
    );

    // All-events plus an explicit registration of the same event is still one listener.
    s.run(r#"seen = {}; All:RegisterAllEvents(); All:RegisterEvent("UNIT_HEALTH")"#)
        .unwrap();
    s.fire_event("UNIT_HEALTH", vec![]);
    assert_eq!(
        s.eval::<i64>("return table.getn(seen)").unwrap(),
        1,
        "fired once, not twice"
    );

    // UnregisterAllEvents clears both registrations.
    s.run("seen = {}; All:UnregisterAllEvents()").unwrap();
    for ev in ["UNIT_HEALTH", "PLAYER_LOGIN"] {
        s.fire_event(ev, vec![]);
    }
    assert_eq!(
        s.eval::<i64>("return table.getn(seen)").unwrap(),
        0,
        "the all-events registration does not outlive UnregisterAllEvents"
    );

    // AceEvent's way back: re-register the events it still wants.
    s.run(r#"All:RegisterEvent("UNIT_HEALTH")"#).unwrap();
    for ev in ["UNIT_HEALTH", "PLAYER_LOGIN"] {
        s.fire_event(ev, vec![]);
    }
    assert_eq!(
        s.eval::<i64>("return table.getn(seen)").unwrap(),
        1,
        "back to exactly one event"
    );
    assert!(s.take_errors().is_empty());
}

#[test]
fn an_all_events_listener_runs_after_the_events_own() {
    let mut s = script();
    s.run(
        r#"
        order = {}
        Named = CreateFrame("Frame", "NamedEv")
        Named:SetScript("OnEvent", function() table.insert(order, "named") end)
        Named:RegisterEvent("PLAYER_LOGIN")

        Everything = CreateFrame("Frame", "EveryEv")
        Everything:SetScript("OnEvent", function() table.insert(order, "all") end)
        Everything:RegisterAllEvents()
        "#,
    )
    .unwrap();
    s.fire_event("PLAYER_LOGIN", vec![]);
    assert_eq!(s.eval::<String>("return order[1]").unwrap(), "named");
    assert_eq!(s.eval::<String>("return order[2]").unwrap(), "all");
    assert_eq!(s.eval::<i64>("return table.getn(order)").unwrap(), 2);
}

/// A handler that raises must not cost a walk of the global table.
///
/// mlua's protected call installs a message handler whose traceback asks
/// `compat53_pushfuncname` for a name for every stack level, and that searches the global table
/// and then one level into every table in it (`mlua-sys` `lua51/compat.rs:73-119`). On the shipped
/// addon set — 27,109 globals and 83,337 keys one level in — one raising `OnUpdate` cost **5.99 ms
/// of every frame it fired on**, measured by `benilla-app`'s `addon_harness::tick_bench`; through
/// Lua's own `xpcall` the same frame is inside the noise floor.
///
/// So the property is *per-raise cost that does not scale with the global table*, and the test
/// states it the only way it can be stated: 20,000 globals, each a table of 4 keys, and a ceiling
/// three orders of magnitude under what the walk costs at that size. With the walk back, 500 fires
/// take minutes rather than milliseconds; the margin is wide enough that a loaded machine cannot
/// fail it.
#[test]
fn a_handler_that_raises_does_not_pay_for_a_walk_of_the_global_table() {
    let mut s = script();
    s.run(
        r#"
        for i = 1, 20000 do
          _G["probe_global_" .. i] = { a = 1, b = 2, c = 3, d = 4 }
        end
        local f = CreateFrame("Frame", "RaiseProbe", UIParent)
        f:SetWidth(10) f:SetHeight(10) f:SetPoint("CENTER", 0, 0)
        f:SetScript("OnUpdate", function() local x = nil; x() end)
        f:Show()
        "#,
    )
    .expect("fixture");

    const FIRES: u32 = 500;
    // One warm tick: the first fire interns the message and traceback strings.
    s.tick(1.0 / 60.0);
    let t = std::time::Instant::now();
    for _ in 0..FIRES {
        s.tick(1.0 / 60.0);
    }
    let per_fire_us = t.elapsed().as_secs_f64() * 1e6 / f64::from(FIRES);

    // The positive control: the raises really happened, so the number above is a raising path.
    let errors = s.take_errors();
    assert!(
        errors.len() as u32 >= FIRES,
        "the probe must have raised on every tick, else this test times a quiet handler: {} \
         error(s) for {FIRES} ticks",
        errors.len()
    );
    assert!(
        per_fire_us < 1000.0,
        "a raising OnUpdate cost {per_fire_us:.0} us a fire against 20,000 globals. That is the \
         shape of mlua's traceback searching the global table for a name per stack level — \
         handler dispatch has to go through `event::protected_call`, Lua's own `xpcall`."
    );
}

/// And the message that raise produces keeps its two parts: the Lua error, naming the chunk and
/// the line, then a `stack traceback:` block of frames — what `run.sh`'s error log is for, and
/// what `benilla-app`'s `addon_harness::normalise_error` splits on.
#[test]
fn a_raising_handlers_message_carries_its_line_and_a_stack_traceback() {
    let mut s = script();
    s.run(
        r#"
        local f = CreateFrame("Frame", "TracebackProbe", UIParent)
        f:SetWidth(10) f:SetHeight(10) f:SetPoint("CENTER", 0, 0)
        f:SetScript("OnUpdate", function() local x = nil; x() end)
        f:Show()
        "#,
    )
    .expect("fixture");
    s.tick(1.0 / 60.0);
    let errors = s.take_errors();
    let msg = errors.first().expect("the handler raised").clone();
    assert!(
        msg.contains("attempt to call local"),
        "the Lua message itself must survive: {msg}"
    );
    assert!(
        msg.contains("stack traceback:"),
        "and the frames behind it, so a report names the call chain: {msg}"
    );
    // `debugstack`'s own frames: `<short_src>:<line>:` per line, one tab in under the header.
    assert!(
        msg.split_once("stack traceback:")
            .is_some_and(|(_, tail)| tail.contains("\n\t")),
        "each frame is a tab-indented line under the header: {msg}"
    );

    // A host-side raise is handed back as the error object, not stringified and re-wrapped, so a
    // binding's `Usage:` message reads exactly as it did and is not prefixed twice. mlua attaches
    // its own traceback to a Rust callback's error inside the callback boundary
    // (`util/error.rs:76-86`), which this path cannot and does not change.
    s.run(
        r#"
        TracebackProbe:SetScript("OnUpdate", function() UnitName(CreateFrame("Frame")) end)
        "#,
    )
    .expect("fixture");
    s.tick(1.0 / 60.0);
    let host = s.take_errors().first().expect("the binding raised").clone();
    assert!(
        host.starts_with("runtime error: Usage: UnitName"),
        "a binding's own `Usage:` raise reads as itself, named once: {host}"
    );
    assert_eq!(
        host.matches("runtime error:").count(),
        1,
        "the trampoline must hand the error object back, not `tostring` it and wrap it again:          {host}"
    );
}

/// The reach the fire answers with ([`EventReach`]), which is how the engine tells an event
/// nothing is registered for from one whose handlers all ran and did nothing.
#[test]
fn the_reach_counts_the_registered_frames_and_the_handlers_that_ran() {
    let mut s = script();
    s.run(
        r#"
        for _, n in ipairs({"RchA", "RchB", "RchC"}) do
            local f = CreateFrame("Frame", n)
            f:RegisterEvent("E_REACH")
            f:SetScript("OnEvent", function() end)
        end
    "#,
    )
    .unwrap();
    assert_eq!(
        s.fire_event_reach("E_REACH", vec![]),
        EventReach {
            registered: 3,
            reached: 3,
            cut_at: None
        }
    );
    // Nothing registered reads as 0/0, not as a dispatch that reached nobody for another reason.
    assert_eq!(
        s.fire_event_reach("E_NOBODY_WANTS", vec![]),
        EventReach {
            registered: 0,
            reached: 0,
            cut_at: None
        }
    );
}

/// A walk cut short by a handler unregistering the saved next, which
/// `mid_dispatch_removal_of_the_next_stops_and_append_is_visited` above pins as the behaviour,
/// reads as `reached` below `registered` — the symptom being a frame late in the list that never
/// hears an event it is registered for, with nothing raised anywhere.
#[test]
fn a_walk_cut_short_reaches_fewer_handlers_than_are_registered() {
    let mut s = script();
    s.run(
        r#"
        local function reg(n, body)
            local f = CreateFrame("Frame", n)
            f:RegisterEvent("E_CUT")
            f:SetScript("OnEvent", function() if body then body() end end)
        end
        reg("CutA", function() CutB:UnregisterEvent("E_CUT") end)
        reg("CutB")
        reg("CutC")
    "#,
    )
    .unwrap();
    // `cut_at` names the registration that was taken out from under the walk, which is the whole
    // point: the two counts say a dispatch was cut short, the name says by whom.
    assert_eq!(
        s.fire_event_reach("E_CUT", vec![]),
        EventReach {
            registered: 3,
            reached: 1,
            cut_at: Some("CutB".to_string())
        }
    );
    assert!(s.errors().is_empty(), "{:?}", s.errors());
}

/// [`UiScript::frame_shown`] is the shown bit addons branch on, by name, including for a frame
/// whose parent is hidden — `IsShown` and `IsVisible` are different questions and this is the
/// first. An unknown name is `None`, which is not the same answer as a hidden frame.
#[test]
fn frame_shown_reads_the_named_frames_own_shown_bit() {
    let s = script();
    s.run(
        r#"
        local parent = CreateFrame("Frame", "ShownParent")
        local child = CreateFrame("Frame", "ShownChild", parent)
        CreateFrame("Frame", "ShownHidden"):Hide()
        parent:Hide()
    "#,
    )
    .unwrap();
    assert_eq!(s.frame_shown("ShownParent"), Some(false));
    // Shown under a hidden parent: not visible, still shown.
    assert_eq!(s.frame_shown("ShownChild"), Some(true));
    assert!(!s
        .eval::<bool>("return ShownChild:IsVisible() and true or false")
        .unwrap());
    assert_eq!(s.frame_shown("ShownHidden"), Some(false));
    assert_eq!(s.frame_shown("NoSuchFrameAnywhere"), None);
}
