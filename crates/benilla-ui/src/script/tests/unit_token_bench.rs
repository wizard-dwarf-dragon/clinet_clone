//! What one unit-token verb costs, in nanoseconds and in Lua bytes, against a token set the size
//! a crowded session actually has.
//!
//! The reason this file exists: pfUI walks `pfValidUnits` — 268 tokens once `nameplate1..40` and
//! each one's `target` are in it (`env/tables.lua:48-49`) — calling `UnitExists` on every row and
//! two more verbs on every row that answers (`api/unitframes.lua:186`, `pfUI.api.UnitHasAggro`).
//! That scan runs several times a second per unit frame, so a verb's per-call floor is multiplied
//! by four digits before it reaches a frame budget. The Lua column is here because pfDebug's
//! profiler can only see Lua bytes (`gcinfo`), and its time column is always 0 — it times with
//! `GetTime()`, which advances once a frame.
//!
//! Run: `cargo test --release -p benilla-ui --lib -- --ignored --nocapture unit_token_bench`.

use std::time::Instant;

use super::common::script;
use crate::script::{UiScript, UnitState};

/// Calls per timed loop, enough that the loop's own overhead is noise at nanosecond scale.
const N: usize = 200_000;

/// Timed repeats per row; each row reports the fastest, so another process cannot inflate it.
const ROUNDS: usize = 5;

fn ns_per(t: Instant, n: usize) -> f64 {
    t.elapsed().as_secs_f64() * 1e9 / n as f64
}

/// A unit that exists and carries a GUID, so `UnitExists`' SuperWoW second value is built too —
/// the arm a real session always takes.
fn live(guid: u64, name: &str) -> UnitState {
    UnitState {
        exists: true,
        has_object: true,
        name: Some(name.to_string()),
        health: 2400,
        max_health: 3000,
        level: 60,
        guid,
        ..Default::default()
    }
}

/// The token set a crowded outdoor pull has: the stock singles, a full party, and `plates`
/// nameplates with each one's target. Raid tokens are left unpushed on purpose — solo and in a
/// party they name nothing, and pfUI's scan asks for them anyway, so they are the miss case.
fn seat(s: &mut UiScript, plates: u32) {
    for (i, token) in ["player", "target", "targettarget", "pet", "mouseover"]
        .into_iter()
        .enumerate()
    {
        s.set_unit(token, Some(live(0x1000 + i as u64, "Probefour")));
    }
    for i in 1..=4u32 {
        s.set_unit(
            &format!("party{i}"),
            Some(live(0x2000 + u64::from(i), "Mate")),
        );
        s.set_unit(
            &format!("party{i}target"),
            Some(live(0x2100 + u64::from(i), "Mob")),
        );
    }
    for i in 1..=plates {
        s.set_unit(
            &format!("nameplate{i}"),
            Some(live(0x3000 + u64::from(i), "Defias Thug")),
        );
        s.set_unit(
            &format!("nameplate{i}target"),
            Some(live(0x3100 + u64::from(i), "Mate")),
        );
    }
}

/// `pfValidUnits`, transcribed from `pfUI/env/tables.lua:18-50`, plus the `aggroScan` triples
/// `pfUI.api.UnitHasAggro` precomputes off it. 268 rows, 804 tokens.
const PF_VALID_UNITS: &str = r#"
    pfValidUnits = {}
    for _, u in pairs({ "pet", "player", "target", "mouseover", "focus", "focustarget",
                        "focustargettarget", "pettarget", "playertarget", "targettarget",
                        "mouseovertarget", "targettargettarget" }) do
      pfValidUnits[u] = true
    end
    for i = 1, 4 do
      pfValidUnits["party" .. i] = true
      pfValidUnits["party" .. i .. "target"] = true
      pfValidUnits["partypet" .. i] = true
      pfValidUnits["partypet" .. i .. "target"] = true
    end
    for i = 1, 40 do
      pfValidUnits["raid" .. i] = true
      pfValidUnits["raid" .. i .. "target"] = true
      pfValidUnits["raidpet" .. i] = true
      pfValidUnits["raidpet" .. i .. "target"] = true
      pfValidUnits["nameplate" .. i] = true
      pfValidUnits["nameplate" .. i .. "target"] = true
    end
    aggroScan = {}
    for u in pairs(pfValidUnits) do
      local t = u .. "target"
      table.insert(aggroScan, { u = u, t = t, tt = t .. "target" })
    end
    pfScanRows = table.getn(aggroScan)
"#;

#[test]
#[ignore = "bench — run explicitly with --release --nocapture"]
fn unit_token_bench() {
    let mut s = script();
    seat(&mut s, 40);
    s.run(PF_VALID_UNITS).expect("pfValidUnits fixture");
    let rows: usize = s.eval("pfScanRows").expect("row count");
    println!("[units] pfValidUnits rows: {rows}");

    // The minimum of `ROUNDS` runs, and the Lua bytes the first run allocated with the collector
    // stopped: a verb that hands back a fresh table or string shows up in the second column even
    // where the first says it is cheap.
    let floor = |what: &str, body: &str, n: usize| {
        let chunk = format!("for __i = 1, {n} do {body} end");
        // Warm: the first call interns every string it will ever push.
        s.run(&chunk).expect("bench chunk");
        let lua = s.lua();
        lua.gc_collect().expect("settle before measuring");
        lua.gc_collect().expect("settle before measuring");
        lua.gc_stop();
        let before = lua.used_memory();
        s.run(&chunk).expect("bench chunk");
        let bytes = lua.used_memory().saturating_sub(before);
        lua.gc_restart();
        let mut best = f64::INFINITY;
        for _ in 0..ROUNDS {
            let t = Instant::now();
            s.run(&chunk).expect("bench chunk");
            best = best.min(ns_per(t, n));
        }
        println!(
            "[units] {what:>34}  {best:8.1} ns  {:7.1} lua-bytes/call",
            bytes as f64 / n as f64
        );
    };

    floor("lua-only baseline (loop)", "local _ = 1", N);
    // The Rust/Lua boundary's own floor: `gcinfo` is a two-number Rust binding that takes no
    // argument and resolves nothing, so a verb's cost above this line is the verb's own.
    floor("boundary floor (gcinfo)", "gcinfo()", N);
    floor("boundary floor (GetFramerate)", "GetFramerate()", N);
    floor("UnitExists hit (player)", r#"UnitExists("player")"#, N);
    floor(
        "UnitExists hit (nameplate37)",
        r#"UnitExists("nameplate37")"#,
        N,
    );
    floor(
        "UnitExists hit (nameplate37target)",
        r#"UnitExists("nameplate37target")"#,
        N,
    );
    floor("UnitExists miss (raid37)", r#"UnitExists("raid37")"#, N);
    floor(
        "UnitExists miss (raid37targettarget)",
        r#"UnitExists("raid37targettarget")"#,
        N,
    );
    floor("UnitName hit", r#"UnitName("nameplate37")"#, N);
    floor("UnitHealth hit", r#"UnitHealth("nameplate37")"#, N);
    floor(
        "UnitIsUnit hit",
        r#"UnitIsUnit("nameplate37", "target")"#,
        N,
    );
    floor(
        "UnitCanAttack hit",
        r#"UnitCanAttack("nameplate37", "player")"#,
        N,
    );
    floor("UnitGUID hit", r#"UnitGUID("nameplate37")"#, N);
    // The SuperWoW fallbacks, which `Model::unit` answers by walking every snapshot.
    floor(
        "UnitExists via raw GUID",
        r#"UnitExists("000000000000303a")"#,
        N,
    );
    floor(
        "UnitExists via mark8 (no holder)",
        r#"UnitExists("mark8")"#,
        N,
    );

    // One whole `pfUI.api.UnitHasAggro` scan, the shape that walks the table: `UnitExists` on
    // every row, and two more verbs on every row that answers.
    let scan = r#"
        local n = 0
        for i = 1, table.getn(aggroScan) do
          local a = aggroScan[i]
          if UnitExists(a.t) and UnitIsUnit(a.t, "player") and UnitCanAttack(a.u, "player") then
            n = n + 1
          end
          if UnitExists(a.tt) and UnitIsUnit(a.tt, "player") and UnitCanAttack(a.t, "player") then
            n = n + 1
          end
        end
    "#;
    floor("pfUI UnitHasAggro scan (268 rows)", scan, 200);

    // A raise that leaves Lua for Rust, against one Lua catches itself: `drain_timers` calls a
    // `C_Timer` callback through mlua, so a raising callback pays whatever this costs, every fire.
    {
        s.run("function __raise() local x = nil; x() end function __ok() end")
            .expect("raise fixtures");
        const R: usize = 200;
        let t = Instant::now();
        for _ in 0..R {
            let _ = s.run("__ok()");
        }
        let ok_us = t.elapsed().as_secs_f64() * 1e6 / R as f64;
        let t = Instant::now();
        for _ in 0..R {
            let _ = s.run("__raise()");
        }
        let raise_us = t.elapsed().as_secs_f64() * 1e6 / R as f64;
        let t = Instant::now();
        let _ = s.run(&format!("for _ = 1, {R} do pcall(__raise) end"));
        let pcall_us = t.elapsed().as_secs_f64() * 1e6 / R as f64;
        let _ = s.take_errors();
        println!(
            "[units] raise: rust-run ok {ok_us:.1} us · rust-run raising {raise_us:.1} us · \
             lua pcall raising {pcall_us:.1} us · heap {} kB",
            s.lua().used_memory() / 1024
        );
    }

    // The dispatch path on a bare VM, for the same frame with and without a raise in its handler:
    // the comparison `addon_harness::tick_bench` runs against the shipped addons' 27,109 globals.
    {
        s.run(
            r#"
            RaiseProbe = CreateFrame("Frame", "RaiseProbe", UIParent)
            RaiseProbe:SetWidth(10) RaiseProbe:SetHeight(10)
            RaiseProbe:SetPoint("CENTER", 0, 0)
            RaiseProbe:SetScript("OnUpdate", function() local x = nil end)
            RaiseProbe:Show()
            "#,
        )
        .expect("handler fixture");
        const R: usize = 500;
        for _ in 0..4 {
            s.tick(1.0 / 60.0);
        }
        let t = Instant::now();
        for _ in 0..R {
            s.tick(1.0 / 60.0);
        }
        let quiet = t.elapsed().as_secs_f64() * 1e6 / R as f64;
        s.run("RaiseProbe:SetScript(\"OnUpdate\", function() local x = nil; x() end)")
            .expect("arm the raise");
        let t = Instant::now();
        for _ in 0..R {
            s.tick(1.0 / 60.0);
        }
        let raising = t.elapsed().as_secs_f64() * 1e6 / R as f64;
        let _ = s.take_errors();
        println!(
            "[units] raising OnUpdate: {:.1} us/fire ({raising:.1} raising, {quiet:.1} quiet)",
            raising - quiet
        );
    }

    // ── The resolver alone, with no Lua in the picture ──────────────────────────────────────
    //
    // Same tokens, called straight on the model: the gap between these and the rows above is the
    // Rust/Lua boundary, and the gap between these and a bare `HashMap::get` is the resolver's.
    let rust = |what: &str, token: &str| {
        let lua = s.lua();
        let mut best = f64::INFINITY;
        for _ in 0..ROUNDS {
            let model = lua.app_data_ref::<crate::script::model::Model>().unwrap();
            let t = Instant::now();
            let mut hits = 0usize;
            for _ in 0..N {
                hits += usize::from(model.unit(token).is_some());
            }
            best = best.min(ns_per(t, N));
            assert!(hits == 0 || hits == N, "the loop must not be folded away");
        }
        println!("[units] {what:>34}  {best:8.1} ns  (Model::unit, no Lua)");
    };
    rust("Model::unit(\"player\")", "player");
    rust("Model::unit(\"nameplate37\")", "nameplate37");
    rust("Model::unit(\"raid37\") miss", "raid37");
    rust("Model::unit(raw GUID)", "000000000000303a");
    rust("Model::unit(\"mark8\") miss", "mark8");
}
