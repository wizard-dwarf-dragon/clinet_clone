//! The layout change gate: a resolve whose inputs match the last converged one is skipped
//! (`script::layout::InputFingerprint`). The tests count solves (`Model::layout_solves`), since
//! equal rects cannot tell a skip from a re-solve.

use super::common::script;
use crate::script::{Model, UiScript};

/// The mutation epoch (tier 1's input): bumped by every write into the layout read set.
fn epoch(s: &UiScript) -> u64 {
    s.lua()
        .app_data_ref::<Model>()
        .expect("model app_data")
        .layout_epoch
}

/// How many times the fixpoint has run.
fn solves(s: &UiScript) -> u64 {
    s.lua()
        .app_data_ref::<Model>()
        .expect("model app_data")
        .layout_solves
}

/// A screen-anchored frame and a child off it, so a move has to propagate.
fn setup(s: &UiScript) {
    s.run(
        r#"
        parent = CreateFrame("Frame", "Parent", nil)
        parent:SetWidth(100); parent:SetHeight(40)
        parent:SetPoint("TOPLEFT", nil, "TOPLEFT", 10, -10)
        child = CreateFrame("Frame", "Child", parent)
        child:SetWidth(20); child:SetHeight(20)
        child:SetPoint("TOPLEFT", parent, "BOTTOMRIGHT", 0, 0)
        "#,
    )
    .expect("setup");
}

#[test]
fn an_unchanged_resolve_does_not_run_the_fixpoint() {
    let mut s = script();
    s.set_screen_size(800.0, 600.0);
    setup(&s);

    s.resolve();
    let after_first = solves(&s);
    assert_eq!(after_first, 1, "the first resolve must run");

    for _ in 0..5 {
        s.resolve();
    }
    assert_eq!(
        solves(&s),
        after_first,
        "resolves with identical inputs must be skipped, not re-run"
    );
}

#[test]
fn moving_a_frame_reopens_the_gate_and_propagates() {
    let mut s = script();
    s.set_screen_size(800.0, 600.0);
    setup(&s);
    s.resolve();
    s.resolve(); // settle: the gate is now closed
    let before = solves(&s);

    let child_left = |s: &UiScript| -> f32 { s.eval::<f32>("return Child:GetLeft()").unwrap() };
    let first = child_left(&s);

    s.run("parent:SetPoint(\"TOPLEFT\", nil, \"TOPLEFT\", 60, -10)")
        .expect("move");
    s.resolve();
    assert_eq!(solves(&s), before + 1, "a SetPoint must reopen the gate");
    assert!(
        (child_left(&s) - (first + 50.0)).abs() < 0.001,
        "the move must propagate to the child: {} -> {}",
        first,
        child_left(&s)
    );

    let after = solves(&s);
    s.resolve();
    assert_eq!(
        solves(&s),
        after,
        "the gate must close again after the move"
    );
}

#[test]
fn a_screen_resize_reopens_the_gate() {
    let mut s = script();
    s.set_screen_size(800.0, 600.0);
    setup(&s);
    s.resolve();
    s.resolve();
    let before = solves(&s);

    s.set_screen_size(1024.0, 768.0);
    s.resolve();
    assert_eq!(
        solves(&s),
        before + 1,
        "a screen-size change must reopen the gate"
    );
}

/// A region's `SetPoint` writes `region_data`, not `layout_inputs`; the region sweep reads it.
#[test]
fn moving_a_region_reopens_the_gate() {
    let mut s = script();
    s.set_screen_size(800.0, 600.0);
    setup(&s);
    s.run(
        r#"
        tex = parent:CreateTexture(nil, "ARTWORK")
        tex:SetWidth(10); tex:SetHeight(10)
        tex:SetPoint("TOPLEFT", parent, "TOPLEFT", 0, 0)
        "#,
    )
    .expect("region");
    s.resolve();
    s.resolve();
    let before = solves(&s);

    s.run("tex:SetPoint(\"TOPLEFT\", parent, \"TOPLEFT\", 25, 0)")
        .expect("move region");
    s.resolve();
    assert_eq!(
        solves(&s),
        before + 1,
        "a region SetPoint must reopen the gate"
    );
}

/// Hidden frames still resolve (visibility is an extract-time filter), so a hide moves no rect and
/// the gate stays closed.
#[test]
fn hiding_a_frame_does_not_reopen_the_gate() {
    let mut s = script();
    s.set_screen_size(800.0, 600.0);
    setup(&s);
    s.resolve();
    s.resolve();
    let before = solves(&s);

    s.run("parent:Hide()").expect("hide");
    s.resolve();
    assert_eq!(
        solves(&s),
        before,
        "visibility does not move rects, so the gate stays closed"
    );
}

/// `ContainerFrameItemButton_OnUpdate` re-runs `OnEnter` every frame while the tooltip is the
/// button's, its throttle commented out (`ContainerFrame.lua:645`), so rebuilding identical
/// tooltip content must neither re-measure nor re-solve.
#[test]
fn the_hover_re_enter_loop_neither_re_measures_nor_re_solves() {
    let mut s = script();
    s.set_screen_size(800.0, 600.0);
    s.run(
        r#"
        local owner = CreateFrame("Button", "Slot")
        owner:SetPoint("TOPLEFT", 100, -100); owner:SetWidth(40); owner:SetHeight(40)
        tt = CreateFrame("GameTooltip", "TT")
        -- One bag-slot OnEnter: the clear (SetOwner) + the content rebuild, verbatim in shape.
        function reenter()
            TT:SetOwner(Slot, "ANCHOR_RIGHT")
            TT:AddLine("Small Shield", 0, 1, 0)
            TT:AddDoubleLine("Shield", "Off Hand", 1, 1, 1, 1, 1, 1)
            TT:AddLine("85 Armor")
            -- A WRAP-flagged line: `clear_content` still drops the wrap-pinned width, which feeds
            -- the measure key, so the re-pin at append time has to restore it byte-identically or
            -- this line alone re-shapes forever (the real item tooltip's long green "Use:" line).
            TT:AddLine("Restores 243 health over 21 sec.", 0, 1, 0, 1)
            TT:AddLine("Durability 45 / 45")
            TT:Show()
        end
        "#,
    )
    .expect("setup");

    // The host's font engine: one fixed size per string.
    let sizes: &[(&str, f32, f32)] = &[
        ("Small Shield", 80.0, 14.0),
        ("Shield", 50.0, 12.0),
        ("Off Hand", 45.0, 12.0),
        ("85 Armor", 60.0, 12.0),
        ("Restores 243 health over 21 sec.", 118.0, 24.0),
        ("Durability 45 / 45", 96.0, 12.0),
    ];
    // One frame in the app's order (`ui_script::extract::tick_script`): tick, resolve, measure
    // round-trip, resolve. Returns how many strings were shaped.
    let frame = |s: &mut UiScript| -> usize {
        s.run("reenter()").expect("re-enter");
        s.resolve();
        let reqs = s.fontstrings_needing_measure();
        let shaped = reqs.len();
        if !reqs.is_empty() {
            let answers: Vec<(u32, f32, f32, u64)> = reqs
                .iter()
                .map(|r| {
                    let (w, h) = sizes
                        .iter()
                        .find(|(t, _, _)| *t == r.text)
                        .map(|&(_, w, h)| (w, h))
                        .unwrap_or_else(|| panic!("unexpected string measured: {:?}", r.text));
                    (r.id, w, h, r.key)
                })
                .collect();
            s.set_measured_text_unwrapped(&answers);
            s.resolve();
        }
        shaped
    };

    // The first frames shape the strings and re-solve while the auto-size pre-pass converges.
    for _ in 0..4 {
        frame(&mut s);
    }

    // Steady state: the hover is parked on an item whose tooltip has not changed.
    let solves_before = solves(&s);
    let mut shaped = 0;
    for _ in 0..10 {
        shaped += frame(&mut s);
    }

    assert_eq!(
        shaped, 0,
        "a re-enter with identical content must re-shape NO text: the measure cache keys on \
         content, so rebuilding the same lines re-validates it"
    );
    assert_eq!(
        solves(&s),
        solves_before,
        "a re-enter with identical content must not reopen the layout gate"
    );
    // Nor may it reach tier 2, which hashes the whole UI: identical content leaves the epoch alone.
    let epoch_before = epoch(&s);
    for _ in 0..10 {
        frame(&mut s);
    }
    assert_eq!(
        epoch(&s),
        epoch_before,
        "a re-enter with identical content must not touch the layout epoch at all — tier 1 has to \
         hold, or every hover frame pays the whole-UI fingerprint"
    );

    // Changed content re-measures only its own line, and a measure that widens the auto-sized
    // plate reopens the gate.
    s.run(
        r#"function reenter()
            TT:SetOwner(Slot, "ANCHOR_RIGHT")
            TT:AddLine("Small Shield", 0, 1, 0)
            TT:AddDoubleLine("Shield", "Off Hand", 1, 1, 1, 1, 1, 1)
            TT:AddLine("85 Armor")
            TT:AddLine("Restores 243 health over 21 sec.", 0, 1, 0, 1)
            TT:AddLine("Durability 44 / 45")
            TT:Show()
        end"#,
    )
    .expect("damage the shield");
    // Wider than the 120 the double line contributes, so the plate itself has to grow.
    let sizes: &[(&str, f32, f32)] = &[("Durability 44 / 45", 150.0, 12.0)];
    s.run("reenter()").expect("re-enter");
    s.resolve();
    let reqs = s.fontstrings_needing_measure();
    assert_eq!(
        reqs.len(),
        1,
        "only the line whose text changed re-measures, got {:?}",
        reqs.iter().map(|r| &r.text).collect::<Vec<_>>()
    );
    assert_eq!(reqs[0].text, "Durability 44 / 45");
    let answers: Vec<(u32, f32, f32, u64)> = reqs
        .iter()
        .map(|r| {
            let (w, h) = sizes
                .iter()
                .find(|(t, _, _)| *t == r.text)
                .map(|&(_, w, h)| (w, h))
                .expect("known string");
            (r.id, w, h, r.key)
        })
        .collect();
    s.set_measured_text_unwrapped(&answers);
    s.resolve();
    assert!(
        solves(&s) > solves_before,
        "changed content must reopen the gate"
    );
    assert!(s.errors().is_empty(), "{:?}", s.errors());
}

/// Whether tier 1, the mutation epoch, is closed: any converged resolve closes it, and a quiet
/// frame then skips at a `u64` compare without hashing the fingerprint.
fn tier_one_closed(s: &UiScript) -> bool {
    let m = s.lua().app_data_ref::<Model>().expect("model app_data");
    m.layout_epoch_resolved == Some(m.layout_epoch)
}

/// A region moved every frame, as `CastingBarSpark:SetPoint` does (`CastingBarFrame.lua:114`),
/// costs exactly one solve per frame: the fingerprint hashes inputs alone, so that solve closes
/// tier 1.
#[test]
fn a_region_moving_every_frame_costs_exactly_one_solve_per_frame() {
    let mut s = script();
    s.set_screen_size(800.0, 600.0);
    setup(&s);
    s.run(
        r#"
        spark = parent:CreateTexture(nil, "OVERLAY")
        spark:SetWidth(32); spark:SetHeight(32)
        spark:SetPoint("CENTER", parent, "LEFT", 0, 2)
        "#,
    )
    .expect("spark");
    s.resolve();
    assert!(tier_one_closed(&s), "the setup must settle in one resolve");

    // Ten castbar frames: the spark re-pointed to a new offset, then the per-frame resolve. The
    // offsets start at 1.7, not 0, since the setters' compare absorbs a write of the seed value.
    for frame in 0..10 {
        let before = solves(&s);
        s.run(&format!(
            r#"spark:SetPoint("CENTER", parent, "LEFT", {}, 2)"#,
            f64::from(frame + 1) * 1.7
        ))
        .expect("spark move");
        s.resolve();
        assert_eq!(
            solves(&s) - before,
            1,
            "frame {frame}: a single moving region must cost ONE solve, not the \
             solve+settle+skip trio the seeds-in-the-fingerprint law used to force"
        );
        assert!(
            tier_one_closed(&s),
            "frame {frame}: the converged solve must close tier 1, so a second getter in the \
             same tick skips at the u64 compare instead of re-walking the whole roster"
        );
    }
    assert!(s.errors().is_empty(), "{:?}", s.errors());
}

/// A settled, untouched frame costs no solve, and tier 1 spares it the fingerprint walk too.
#[test]
fn a_quiet_frame_after_a_move_costs_no_solve_at_all() {
    let mut s = script();
    s.set_screen_size(800.0, 600.0);
    setup(&s);
    s.resolve();
    s.run(r#"parent:SetPoint("TOPLEFT", nil, "TOPLEFT", 33, -44)"#)
        .expect("move");
    s.resolve();
    let settled = solves(&s);
    for _ in 0..5 {
        s.resolve();
        assert_eq!(solves(&s), settled, "a quiet frame must not solve");
        assert!(tier_one_closed(&s), "and must not reopen tier 1");
    }
}

#[test]
fn a_settled_resolve_closes_tier_one_and_a_real_write_reopens_it() {
    let mut s = script();
    s.set_screen_size(800.0, 600.0);
    setup(&s);

    // One resolve closes the epoch: the fingerprint hashes inputs alone, now at their fixpoint.
    s.resolve();
    assert!(
        tier_one_closed(&s),
        "a converged resolve must close the epoch by itself"
    );

    s.run("parent:SetWidth(150)").expect("resize");
    assert!(
        !tier_one_closed(&s),
        "a real layout write must reopen tier 1"
    );
    s.resolve();
    assert!(tier_one_closed(&s), "and one resolve closes it again");
}

#[test]
fn an_idempotent_setter_call_leaves_tier_one_closed() {
    let mut s = script();
    s.set_screen_size(800.0, 600.0);
    setup(&s);
    s.resolve();
    s.resolve();
    assert!(tier_one_closed(&s));

    // The OnUpdate idiom of re-setting the same geometry: the setters compare before writing.
    s.run(
        r#"
        parent:SetWidth(100); parent:SetHeight(40)
        parent:SetPoint("TOPLEFT", nil, "TOPLEFT", 10, -10)
        child:SetPoint("TOPLEFT", parent, "BOTTOMRIGHT", 0, 0)
        "#,
    )
    .expect("idempotent re-set");
    assert!(
        tier_one_closed(&s),
        "value-identical setter calls must not dirty the epoch"
    );
    let before = solves(&s);
    s.resolve();
    assert_eq!(solves(&s), before, "and the resolve stays skipped");
}

#[test]
fn a_paint_only_write_leaves_tier_one_closed() {
    let mut s = script();
    s.set_screen_size(800.0, 600.0);
    setup(&s);
    // A region with no anchors: a paint setter creates its `region_data` entry, which the resolve
    // sweep skips, so the gate must ignore it.
    s.run(r#"tex = parent:CreateTexture(nil, "ARTWORK")"#)
        .expect("region");
    s.resolve();
    s.resolve();
    assert!(tier_one_closed(&s));

    s.run(r#"tex:SetTexture(1, 0, 0)"#).expect("paint");
    assert!(
        tier_one_closed(&s),
        "creating/painting an anchor-less region is not a layout change"
    );
    let before = solves(&s);
    s.resolve();
    assert_eq!(solves(&s), before);
}

/// A retarget patches one node's edges in the cached graph instead of re-deriving it, so the new
/// edge must land: moving the new target moves the node, and moving the old one does not.
#[test]
fn a_retargeted_anchor_follows_its_new_target() {
    let mut s = script();
    s.set_screen_size(800.0, 600.0);
    s.run(
        r#"
        a = CreateFrame("Frame", "A", nil); a:SetWidth(10); a:SetHeight(10)
        a:SetPoint("TOPLEFT", nil, "TOPLEFT", 0, 0)
        b = CreateFrame("Frame", "B", nil); b:SetWidth(10); b:SetHeight(10)
        b:SetPoint("TOPLEFT", nil, "TOPLEFT", 100, 0)
        plate = CreateFrame("Frame", "Plate", nil)
        plate:SetWidth(10); plate:SetHeight(10)
        plate:SetPoint("TOPLEFT", a, "TOPRIGHT", 0, 0)
        "#,
    )
    .expect("setup");
    s.resolve();
    s.resolve();

    // The plate now hangs off B, as `GameTooltip:SetOwner` re-points it at the next button.
    s.run(r#"plate:SetPoint("TOPLEFT", b, "TOPRIGHT", 0, 0)"#)
        .expect("retarget");
    s.resolve();
    let after_retarget = s.eval::<f64>("return Plate:GetLeft()").expect("plate left");
    assert!(
        (after_retarget - 110.0).abs() < 0.01,
        "the retargeted plate must sit at B's right edge (110), not {after_retarget}"
    );

    s.run(r#"b:SetPoint("TOPLEFT", nil, "TOPLEFT", 300, 0)"#)
        .expect("move B");
    s.resolve();
    let after_move = s.eval::<f64>("return Plate:GetLeft()").expect("plate left");
    assert!(
        (after_move - 310.0).abs() < 0.01,
        "moving the NEW target must move the plate (310), not leave it at {after_move} — the \
         retarget's edge patch dropped the new edge and the node is under-dirtied"
    );

    s.run(r#"a:SetPoint("TOPLEFT", nil, "TOPLEFT", 0, -50)"#)
        .expect("move A");
    s.resolve();
    let plate_now = s.eval::<f64>("return Plate:GetLeft()").expect("plate left");
    assert!(
        (plate_now - 310.0).abs() < 0.01,
        "the plate must not follow its OLD target any more (310), got {plate_now}"
    );
}

/// A derivation count says a frame paid for a whole-graph derive; it never said which of the
/// forty-odd `touch_layout` sites asked, and that is the half a fix has to be aimed at.
///
/// So the site tally, carried by `#[track_caller]` down the naming chain rather than by a
/// backtrace. Asserted here as a relation, not a line number: the recorded site must be a real
/// source position in this crate's own layout code, and must **not** be `model.rs`'s
/// `give_up_naming` itself — which is what a missing `#[track_caller]` anywhere in the chain
/// collapses every row to, making the whole tally useless while still looking populated.
#[test]
fn a_derivation_names_the_write_site_and_not_the_bookkeeper() {
    let mut s = script();
    // A ledger has to exist before a write can give up naming it, and a resolve is what opens one.
    // `give_up_naming` tallies only the transition out of a live ledger, which is also why the
    // counts sum to the derivation count rather than to the number of writes.
    s.run(r#"seed = CreateFrame("Frame", "Seed", nil)"#)
        .expect("seed");
    s.resolve();
    s.resolve();
    // The first take arms it; nothing before this is counted.
    assert!(
        s.take_layout_derive_sites().is_empty(),
        "unarmed, the tally has nothing to say"
    );
    // A slider's thumb, which still gives up naming, and on purpose: the layout pass places it
    // from the slider's value rather than from anchors, so it is not a leaf any edge describes.
    // Creating a frame or a region no longer gives up — both are appended to the cached graph as
    // leaves (`LayoutScope::append_frame_leaf`, `append_region_leaf`) — and neither does a clamp
    // or a button's state texture, so none of those can exercise this tally any more.
    s.run(
        r#"
        f = CreateFrame("Slider", "Named", nil); f:SetWidth(100); f:SetHeight(10)
        f:SetPoint("TOPLEFT", nil, "TOPLEFT", 0, 0)
        f:SetThumbTexture("Interface\\Buttons\\UI-SliderBar-Button-Horizontal")
        "#,
    )
    .expect("setup");
    s.resolve();
    let rows = s.take_layout_derive_sites();
    assert!(
        !rows.is_empty(),
        "a slider thumb gives up naming — if this is empty the tally is not being written, and \
         every reading taken from it is a false negative"
    );
    for (site, n) in &rows {
        assert!(*n > 0, "a row with no count should not exist: {site}");
        let (file, line) = site.rsplit_once(':').expect("site is file:line");
        assert!(
            file.ends_with(".rs"),
            "a site should be a source position, got {site}"
        );
        assert!(
            line.parse::<u32>().is_ok(),
            "a site's line should be a number, got {site}"
        );
    }
    // Take-and-rearm: the rows just read must not be counted again.
    assert!(
        s.take_layout_derive_sites().is_empty(),
        "a take leaves the tally empty, or every window reports the session's running total"
    );

    // And the assertion that catches the failure the doc above describes. A missing
    // `#[track_caller]` anywhere in the chain does not empty the tally — it collapses every row
    // onto `give_up_naming`'s own line, so the tally looks healthy and says nothing. Two triggers
    // that give up naming from two different lines must therefore read as two rows: a slider
    // thumb entering the graph and a state texture leaving it (the slot hands its old region back
    // to be freed, and removing a node is not something a leaf append can express) are different
    // writes and the report has to tell them apart. The first two steps are scaffolding: they
    // append leaves and name them.
    for step in [
        r#"g = CreateFrame("Button", "Another", nil)
           g:SetNormalTexture("Interface\\Buttons\\UI-Panel-Button-Up")
           g:SetPushedTexture("Interface\\Buttons\\UI-Panel-Button-Down")"#,
        r#"sl = CreateFrame("Slider", "AnotherSlider", nil)"#,
        r#"sl:SetThumbTexture("Interface\\Buttons\\UI-SliderBar-Button-Horizontal")"#,
        r#"g:SetNormalTexture(g:GetPushedTexture())"#,
    ] {
        s.run(step).expect("trigger");
        s.resolve();
        s.resolve();
    }
    let mixed = s.take_layout_derive_sites();
    let distinct: std::collections::BTreeSet<&str> =
        mixed.iter().map(|(site, _)| site.as_str()).collect();
    assert!(
        distinct.len() >= 2,
        "two different writes should name two different sites, got {distinct:?} — every row on \
         one line means a `#[track_caller]` is missing from the naming chain and the tally \
         is reporting its own bookkeeper"
    );
}

/// How many times the graph has been derived from scratch.
fn derives(s: &UiScript) -> u64 {
    s.lua()
        .app_data_ref::<Model>()
        .expect("model app_data")
        .layout_derives
}

/// **Minting a frame appends a leaf instead of deriving the whole graph**, and the rects it leaves
/// behind are the ones a full derivation would have produced.
///
/// This was the tooltip-raise cost, nearly whole. An addon that wants a one-shot delay in 1.12
/// writes `CreateFrame("Frame")` and hangs an `OnUpdate` on it — there is no `C_Timer.After` — and
/// OctoPawn does exactly that twice on every `GameTooltip` `OnShow`
/// (`Scoring/ScoringCore.lua:540`, `UI/Paperdoll/Pdmo.lua:101`). Each mint gave up naming, so
/// `UIParent:OnUpdate`'s three `GetLeft` calls each paid a derivation of all ~19,000 frames and
/// ~44,000 regions: **2.19 ms a call, 6.56 ms of a 6.6 ms frame** on grom's interface
/// (`benilla-app`'s `tick_bench`, `[ui-verbs]` `frame:GetLeft`). After this it is 0.14 ms, and the
/// rebuilt window reports no derivations at all.
///
/// Why a leaf is sound: the id was minted this instant, so **no anchor anywhere can name it** —
/// nothing in the cached graph reads the new node and no cached edge has to move. What it reads is
/// its own anchors' targets, which the append is handed, because a mint is not always a creation:
/// `frame_id` mints on the first *fetch* too, and a frame built in Rust (a nameplate, a chat
/// bubble) is first fetched when Lua asks for its wrapper, with its anchors long written. That
/// case is the second half of this test.
#[test]
fn minting_a_frame_appends_a_leaf_rather_than_deriving_the_graph() {
    let mut s = script();
    s.run(
        r#"root = CreateFrame("Frame", "Root", nil)
           root:SetWidth(100) root:SetHeight(50)
           root:SetPoint("TOPLEFT", nil, "TOPLEFT", 10, -10)"#,
    )
    .expect("a graph to append to");
    s.resolve();
    s.resolve();
    let before = derives(&s);

    // A bare mint, the `C_Timer.After` shape: no anchors, no art, just a frame to hang an
    // `OnUpdate` on.
    s.run(r#"timer = CreateFrame("Frame")"#).expect("mint");
    s.resolve();
    assert_eq!(
        derives(&s),
        before,
        "minting a frame must not derive the graph from scratch"
    );
    // And the graph it was appended to still answers, which is what the append must not break.
    assert_eq!(
        s.eval::<f64>("return Root:GetLeft()").expect("root left"),
        10.0
    );

    // A mint that is a *fetch*: a frame whose anchors were written before Lua ever asked for its
    // id. The anchor is to `Root`, so the new node reads a node already in the graph and the
    // append has to carry that edge — without it, moving `Root` would leave this one behind.
    let anchored = {
        let mut model = s.lua().app_data_mut::<Model>().expect("model app_data");
        let h = model
            .arena
            .create(crate::widget::FrameKind::Frame, Some("Late".into()), None);
        let root = model.arena.lookup("Root").expect("Root");
        let root_id = model.frame_id(root);
        let input = model.layout_inputs.entry(h).or_default();
        input.width = 20.0;
        input.height = 20.0;
        input.anchors = vec![crate::layout::Anchor::new(
            crate::layout::Point::TopLeft,
            root_id,
            crate::layout::Point::TopRight,
            0.0,
            0.0,
        )];
        h
    };
    s.resolve();
    s.resolve();
    let before = derives(&s);
    // The first fetch of its id, which is the mint: an append with one edge.
    let late_id = {
        let mut model = s.lua().app_data_mut::<Model>().expect("model app_data");
        model.frame_id(anchored)
    };
    assert!(late_id > 0);
    s.resolve();
    assert_eq!(
        derives(&s),
        before,
        "a first fetch of an already-anchored frame's id must append, not derive"
    );
    // Read off the model, not `_G`: a frame built in the arena is never published under a name,
    // which is exactly the kind this half of the test is about.
    let left_of = |s: &UiScript, h| {
        s.lua()
            .app_data_ref::<Model>()
            .expect("model app_data")
            .resolved
            .get(&h)
            .map(|r| r.left)
    };
    assert_eq!(
        left_of(&s, anchored),
        Some(110.0),
        "the appended node resolved against its anchor target: Root's left 10 + width 100"
    );
    // The edge is live: moving the target must move the appended node too.
    s.run(r#"Root:SetPoint("TOPLEFT", nil, "TOPLEFT", 30, -10)"#)
        .expect("move Root");
    s.resolve();
    assert_eq!(
        left_of(&s, anchored),
        Some(130.0),
        "without the appended edge this would still read 110"
    );
}

/// **A new texture or font string joins the cached graph as a leaf**, from its mint to its first
/// anchors, instead of deriving the graph twice over.
///
/// `[ui-phases]`' site tally for grom's 2026-11-10 session put 64 of 132 whole-graph derivations
/// on the region mint and 29 more on `SetAllPoints` — an addon growing a list by one row, a
/// tooltip gaining a line — and each was a fixed ~15 ms frame on his interface, the recurring
/// worst frame of nearly every five-second window. Three writes used to give up naming in turn:
/// the mint (`CreateTexture`), the size write on a region the graph did not hold (`SetWidth`),
/// and the first anchor (`SetPoint`/`SetAllPoints`).
///
/// The rects are checked by `WOW_LAYOUT_VERIFY`, forced on in this crate's tests: every
/// `resolve()` below is re-derived from scratch and compared. The assertions here own the other
/// half — that no derivation was asked for — and the one thing verify cannot see in a single
/// frame: that an edge onto the region, recorded while it had no rect, is live once it has one.
/// A button built at runtime (every buff, bag and action button an addon makes is a `CreateFrame`
/// and a state texture or three) and a frame clamped to the screen as it is built. Each of those
/// writes used to give up naming, so a bag addon opening its window derived the graph per slot.
#[test]
fn a_runtime_button_and_a_clamp_name_their_nodes_and_do_not_derive_the_graph() {
    let mut s = script();
    s.set_screen_size(800.0, 600.0);
    setup(&s);
    s.resolve();
    s.resolve(); // settle: a ledger is live, and the gate is closed
    let _ = s.take_layout_derive_sites(); // the first take is what arms the tally
    let was_derives = derives(&s);

    for step in [
        r#"btn = CreateFrame("Button", "Btn", Parent)
           btn:SetWidth(20); btn:SetHeight(20)
           btn:SetPoint("TOPLEFT", Parent, "TOPLEFT", 2, -2)"#,
        r#"btn:SetNormalTexture("Interface\\Buttons\\UI-Quickslot2")"#,
        r#"btn:SetHighlightTexture("Interface\\Buttons\\ButtonHilight-Square")
           btn:SetPushedTexture("Interface\\Buttons\\UI-Quickslot-Depress")"#,
        r#"Child:ClearAllPoints(); Child:SetPoint("TOPLEFT", UIParent, "TOPLEFT", -50, 0)"#,
        r#"Child:SetClampedToScreen(true)"#,
    ] {
        s.run(step).expect("step");
        s.resolve();
    }
    assert_eq!(
        s.take_layout_derive_sites(),
        Vec::<(String, u64)>::new(),
        "a row here names the line that gave up"
    );
    assert_eq!(derives(&s), was_derives);
    // Not vacuous: the state texture fills the button, and the clamp moved the frame on screen.
    // (`GetWidth` on a texture is its authored size, so the span is read off the rect.)
    assert_eq!(
        s.eval::<f64>("local t = Btn:GetHighlightTexture(); return t:GetRight() - t:GetLeft()")
            .expect("highlight"),
        20.0
    );
    assert_eq!(s.eval::<f64>("return Child:GetLeft()").expect("child"), 0.0);
    s.run("Child:SetClampedToScreen(false)").expect("unclamp");
    assert_eq!(
        s.eval::<f64>("return Child:GetLeft()").expect("child"),
        -50.0
    );
    assert_eq!(derives(&s), was_derives);
}

#[test]
fn a_new_region_joins_the_graph_as_a_leaf_and_does_not_derive_it() {
    let mut s = script();
    s.set_screen_size(800.0, 600.0);
    setup(&s);
    s.resolve();
    s.resolve(); // settle: a ledger is live, and the gate is closed
    let _ = s.take_layout_derive_sites(); // the first take is what arms the tally
    let was_derives = derives(&s);

    // The addon shape: mint, size, anchor — one texture by `SetPoint`, one by `SetAllPoints`, and
    // a font string, each resolved in between as a `GetLeft` in the same handler would.
    for step in [
        r#"art = Parent:CreateTexture("Art", "ARTWORK")"#,
        r#"art:SetWidth(8); art:SetHeight(8)"#,
        r#"art:SetPoint("TOPLEFT", Parent, "TOPLEFT", 4, -4)"#,
        r#"fill = Child:CreateTexture("Fill", "BACKGROUND"); fill:SetAllPoints(Child)"#,
        r#"label = Child:CreateFontString("Label", "ARTWORK")
           label:SetPoint("LEFT", art, "RIGHT", 2, 0)"#,
    ] {
        s.run(step).expect("step");
        s.resolve();
    }
    assert_eq!(
        derives(&s),
        was_derives,
        "creating and anchoring a region should append a leaf, not derive the graph"
    );
    assert!(
        s.take_layout_derive_sites().is_empty(),
        "and the site tally should have nothing to report — a row here names the line that gave up"
    );
    // Not vacuous: the leaves have rects, so they were swept.
    assert_eq!(s.eval::<f64>("return Art:GetLeft()").expect("art"), 14.0);
    assert_eq!(
        s.eval::<f64>("return Fill:GetRight()").expect("fill"),
        130.0
    );
    assert_eq!(
        s.eval::<f64>("return Label:GetLeft()").expect("label"),
        24.0
    );

    // An anchor onto a region with no rect yet, then the anchors that give it one: the frame was
    // waiting on an id that was no node, and has to move when the node arrives.
    s.run(
        r#"
        late = Parent:CreateTexture("Late", "ARTWORK"); late:SetWidth(6); late:SetHeight(6)
        follower = CreateFrame("Frame", "Follower", Parent)
        follower:SetWidth(5); follower:SetHeight(5)
        follower:SetPoint("TOPLEFT", late, "TOPRIGHT", 0, 0)
        "#,
    )
    .expect("a frame anchored to an unanchored region");
    s.resolve();
    s.run(r#"late:SetPoint("TOPLEFT", Parent, "TOPLEFT", 50, 0)"#)
        .expect("the region's first anchor");
    s.resolve();
    assert_eq!(
        s.eval::<f64>("return Follower:GetLeft()")
            .expect("follower"),
        66.0,
        "Parent's left 10 + 50 + the region's width 6: the edge recorded onto a rect-less region \
         has to carry its first rect"
    );
    // And the leaf is an ordinary node afterwards: moving it moves its reader.
    s.run(r#"late:SetPoint("TOPLEFT", Parent, "TOPLEFT", 70, 0)"#)
        .expect("move the region");
    s.resolve();
    assert_eq!(
        s.eval::<f64>("return Follower:GetLeft()")
            .expect("follower"),
        86.0
    );
    assert_eq!(
        derives(&s),
        was_derives,
        "none of which should have derived the graph"
    );
}

/// A `SetScale` names its subtree instead of giving up on the whole graph.
///
/// It used to give up. `[ui-phases]`'s per-write-site tally put **232 of the 463** whole-graph
/// derivations in grom's 2026-10-20 session on `SetScale`'s own `touch_layout()`, and the four
/// costliest five-second windows of that run were 36 to 64 of them and almost nothing else. The
/// caller is pfUI's action-button press animation, which walks a button overlay's scale one step
/// per frame for the ~60 frames its fade lasts (`pfUI/modules/actionbar.lua:182`) — so pressing an
/// ability bought a derivation of all ~44,000 regions every frame until it faded out.
///
/// A scale write is the same invalidation a `SetParent` makes: the subtree's `effective_scale`
/// moves, no anchor edge moves and the roster is unchanged, so `touch_layout_subtree_scale` names
/// it. The graph here is three frames deep with a FontString on the deepest, because the derive
/// syncs *every* live frame's scale into `layout_inputs` and a region reads its owner frame's — a
/// narrowing that stopped at the first child would resolve this correctly and prove nothing.
///
/// That the rects are still **right** is not asserted here: `WOW_LAYOUT_VERIFY` is forced on in
/// this crate's tests and re-derives the whole graph after every `resolve()` below, panicking on
/// any rect the incremental pass got wrong. This test owns the other half — that the cheap path
/// was taken at all.
#[test]
fn scaling_a_frame_names_its_subtree_and_does_not_derive_the_graph() {
    let mut s = script();
    s.set_screen_size(800.0, 600.0);
    setup(&s);
    s.run(
        r#"
        grand = CreateFrame("Frame", "Grand", child)
        grand:SetWidth(10); grand:SetHeight(10)
        grand:SetPoint("TOPLEFT", child, "BOTTOMLEFT", 0, 0)
        label = grand:CreateFontString("Label", "ARTWORK")
        label:SetPoint("TOPLEFT", grand, "TOPLEFT", 2, -2)
        "#,
    )
    .expect("deep setup");
    s.resolve();
    s.resolve(); // settle: a ledger is live, and the gate is closed
    let _ = s.take_layout_derive_sites(); // the first take is what arms the tally
    let (was_epoch, was_solves, was_derives) = (epoch(&s), solves(&s), derives(&s));

    s.run("Parent:SetScale(1.5)").expect("scale the parent");
    s.resolve();

    assert_eq!(
        derives(&s),
        was_derives,
        "a scale write should name its subtree, not derive the graph"
    );
    assert!(
        s.take_layout_derive_sites().is_empty(),
        "and the site tally should have nothing to report — a row here names the line that gave up"
    );
    // Not vacuous: the write has to have registered and a resolve has to have run, or a change
    // gate that simply dropped the write would pass the two assertions above.
    assert!(
        epoch(&s) > was_epoch,
        "the scale write must still open the gate"
    );
    assert!(
        solves(&s) > was_solves,
        "and the fixpoint must still run: nothing was skipped, only named"
    );
    assert!(
        (s.eval::<f64>("return Grand:GetEffectiveScale()")
            .expect("effective scale")
            - 1.5)
            .abs()
            < 1e-6,
        "the scale must have reached the subtree's leaves"
    );

    // A second step, the shape the animation actually has: one write per frame, each one changing
    // the value, every one of them staying off the derive path.
    for step in 1..=5 {
        let was = derives(&s);
        s.run(&format!(
            "Parent:SetScale({})",
            1.5 + f64::from(step) * 0.01
        ))
        .expect("step the scale");
        s.resolve();
        assert_eq!(
            derives(&s),
            was,
            "step {step} of a scale animation derived the graph"
        );
    }
}

/// Writing the scale a frame already has is not a layout write at all.
///
/// `set_scale`'s `changed` guard is what makes the hot path cheap for the many addons that
/// re-apply a configured scale on every `OnUpdate` without reading it first. The `[scale] same`
/// row in `benilla-app`'s `tick_bench` is the same claim measured on the player's own interface.
#[test]
fn rewriting_the_same_scale_touches_nothing() {
    let mut s = script();
    s.set_screen_size(800.0, 600.0);
    setup(&s);
    s.run("Parent:SetScale(1.25)").expect("scale once");
    s.resolve();
    s.resolve(); // settle
    let (was_epoch, was_solves, was_derives) = (epoch(&s), solves(&s), derives(&s));

    for _ in 0..10 {
        s.run("Parent:SetScale(1.25)").expect("rewrite the scale");
        s.resolve();
    }

    assert_eq!(epoch(&s), was_epoch, "an unchanged scale is not a write");
    assert_eq!(solves(&s), was_solves, "so no resolve should have run");
    assert_eq!(derives(&s), was_derives, "and nothing should have derived");
}

/// **A node dying solves its readers, not the whole graph.** pfUI's WIM skin clears a close
/// button's state textures while a first whisper window opens; those regions leave the roster,
/// and the derivation that followed used to solve every frame and sweep every region (20 ms on
/// grom's interface) because a dead node's readers have unchanged hashes. Seeding the dead id
/// walks the edges the derivation recorded against it. `WOW_LAYOUT_VERIFY`, forced on here,
/// re-derives each resolve from scratch and requires the same rects.
#[test]
fn a_dead_node_solves_its_readers_and_not_the_whole_graph() {
    let mut s = script();
    s.set_screen_size(800.0, 600.0);
    s.run(
        r#"for i = 1, 60 do
             local f = CreateFrame("Frame", "Filler" .. i, nil)
             f:SetWidth(10) f:SetHeight(10) f:SetPoint("TOPLEFT", i, -i)
             f:CreateTexture(nil, "ARTWORK"):SetAllPoints(f)
           end
           owner = CreateFrame("Frame", "Owner", nil)
           owner:SetWidth(100) owner:SetHeight(50) owner:SetPoint("CENTER", 0, 0)
           tex = owner:CreateTexture(nil, "ARTWORK")
           tex:SetWidth(20) tex:SetHeight(20) tex:SetPoint("TOPLEFT", owner, "TOPLEFT", 5, -5)
           reader = CreateFrame("Frame", "Reader", nil)
           reader:SetWidth(30) reader:SetHeight(30)
           reader:SetPoint("TOPLEFT", tex, "BOTTOMRIGHT", 0, 0)"#,
    )
    .unwrap();
    s.resolve();
    let left_before: f32 = s.eval("return Reader:GetLeft()").unwrap();

    // The texture dies off the roster, and a re-link gives up naming, so the next resolve derives.
    s.run(
        r#"tex:ClearAllPoints()
           local spare = owner:CreateTexture(nil, "ARTWORK")
           spare:SetAllPoints(owner)
           spare:SetParent(Filler1)"#,
    )
    .unwrap();
    let d0 = derives(&s);
    s.resolve();
    assert_eq!(derives(&s), d0 + 1, "the re-link derives the graph");
    let (frames, regions) = s.layout_last_scope();
    assert!(
        frames < 10 && regions < 10,
        "the death solves its readers, not all 62 frames and 62 regions: ({frames}, {regions})"
    );
    // The rects are verify's to check; this only shows the reader did hear of the death.
    let left_after: f32 = s.eval("return Reader:GetLeft() or -1").unwrap();
    assert_ne!(left_before, left_after, "the reader re-solved");
}
