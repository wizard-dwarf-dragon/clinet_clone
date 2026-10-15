//! What a Rust binding's raise costs when **Lua** catches it, and what that cost is a function of.
//!
//! Every benilla binding raises by returning `Err`, and mlua turns each one into
//! `Error::CallbackError { traceback, cause }` — building the traceback eagerly, inside the
//! `lua_CFunction` it wraps the binding in (`mlua` `state/util.rs`, `callback_error_ext`). A
//! `pcall` around the call catches the result and no log ever sees it, so the only symptom of an
//! expensive traceback is a frame that took too long.
//!
//! `mlua-sys`' Lua 5.1 shim used to name each traceback frame by searching the globals table, and
//! one level into every table in it, for the frame's function by value (`compat53_findfield`) —
//! once per stack level, per raise. That made a caught raise cost the *size of `_G`*: 6.95 ms on
//! the player's loaded interface (27,114 globals) against 83 us in a bare VM, measured by
//! `benilla-app`'s `addon_harness::tick_bench`. `third_party/mlua-sys` deletes that search and
//! takes the name from the call site, as Lua 5.1's own `debug.traceback` does.
//!
//! This is the test that fails if the search comes back: it raises the same way in two VMs whose
//! only difference is how big `_G` is.

use std::time::Instant;

use crate::script::UiScript;

/// Caught raises per timed loop. Large enough that the loop body is the measurement and small
/// enough that the pre-fix cost (milliseconds each) does not make the test slow to fail.
const RAISES: u32 = 200;

/// Timed repeats; each row keeps the fastest, because a mean would measure whatever else the
/// machine was doing.
const ROUNDS: usize = 5;

/// Extra globals, each a four-key table, added to the loaded VM. 20,000 × 4 puts `_G` within
/// sight of the 27,114 globals / 83,372 keys a real interface carries, so the ratio this test
/// reads is the ratio a player would pay.
const JUNK_GLOBALS: u32 = 20_000;

/// A VM with `UnitName` armed to raise and a loop that catches the raise `RAISES` times.
fn vm_with_a_raising_binding() -> UiScript {
    let s = UiScript::new().expect("VM");
    // `UnitName`'s argument goes through `binding_abi::string_arg`, which raises
    // `Usage: UnitName("unit")` on a table. The frame is hoisted out of the probe so the loop
    // measures the raise and not `CreateFrame`.
    s.run(
        r#"
        __probe_frame = CreateFrame("Frame")
        function __probe_raises() UnitName(__probe_frame) end
        function __probe_quiet() UnitName("player") end
        "#,
    )
    .expect("fixtures");
    s
}

/// Microseconds one caught binding raise costs in `s`: the raising loop less the same loop with a
/// call that returns, so the figure is the raise alone and not the `pcall` or the dispatch.
fn us_per_caught_raise(s: &UiScript) -> f64 {
    let loop_us = |body: &str| {
        let chunk = format!("for _ = 1, {RAISES} do pcall({body}) end");
        let mut best = f64::INFINITY;
        for _ in 0..ROUNDS {
            let t = Instant::now();
            s.run(&chunk).expect("probe loop");
            best = best.min(t.elapsed().as_secs_f64() * 1e6 / f64::from(RAISES));
        }
        best
    };
    (loop_us("__probe_raises") - loop_us("__probe_quiet")).max(0.0)
}

/// How many globals, and how many keys one level in, a VM's `_G` offers the search — the walk's
/// own size, reported so a failure says which VM it was measuring.
fn global_table_size(s: &UiScript) -> (i64, i64) {
    let probe = r#"
        local n, deep = 0, 0
        for k, v in pairs(getfenv(0)) do
          n = n + 1
          if type(v) == "table" then for _ in pairs(v) do deep = deep + 1 end end
        end
        return n, deep
    "#;
    s.eval::<(i64, i64)>(probe).expect("global-walk probe")
}

/// The property: the cost of a caught binding raise is a property of the raise, not of how many
/// globals the interface happens to have loaded. A 20,000-global VM may not pay many times a bare
/// VM's price for the identical mistake.
///
/// The threshold is a ratio, not an absolute, so the test does not read the machine's speed. With
/// the `_G` search in place the ratio is ~30×; without it, ~1×.
#[test]
fn a_caught_binding_raise_does_not_cost_the_size_of_the_global_table() {
    let bare = vm_with_a_raising_binding();
    let loaded = vm_with_a_raising_binding();
    loaded
        .run(&format!(
            "for i = 1, {JUNK_GLOBALS} do _G[\"__junk\" .. i] = {{ 1, 2, 3, 4 }} end"
        ))
        .expect("junk globals");

    let (bare_n, bare_deep) = global_table_size(&bare);
    let (loaded_n, loaded_deep) = global_table_size(&loaded);
    assert!(
        loaded_n > bare_n * 10,
        "the loaded VM must dwarf the bare one for this to measure anything: \
         {loaded_n} globals against {bare_n}"
    );

    let bare_us = us_per_caught_raise(&bare);
    let loaded_us = us_per_caught_raise(&loaded);
    // A floor on the divisor: with the search gone a caught raise is a few microseconds, and a
    // near-zero denominator would turn measurement noise into a ratio.
    let ratio = loaded_us / bare_us.max(1.0);
    assert!(
        ratio < 4.0,
        "a caught binding raise costs {loaded_us:.1} us with {loaded_n} globals \
         ({loaded_deep} keys one level in) against {bare_us:.1} us with {bare_n} globals \
         ({bare_deep} keys one level in) — {ratio:.1}× for the identical raise. mlua builds a \
         traceback for every `Err` a binding returns; something is walking `_G` to name its \
         frames again (`third_party/mlua-sys/BENILLA.md`)"
    );
}
