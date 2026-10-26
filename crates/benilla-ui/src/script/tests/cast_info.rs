//! ClassicAPI's per-unit cast feed: `C_Spell.UnitCastingInfo`, `UnitChannelInfo`, `CastingInfo`
//! and `ChannelInfo` (`compat/classic_api/spell.rs`, `docs/ADDON_COMPAT.md`).
//!
//! The app-side arithmetic — where a window comes from, how pushback moves it, when it is pruned —
//! is pinned in `benilla-app`'s `ui_cast_events.rs`. What *this* file pins is the half that lives
//! here: the two return shapes, the millisecond unit, and the token -> GUID fold. It does it by
//! running **pfUI's own bodies, transcribed**, rather than by asserting on a tuple of our own
//! choosing — the same approach `nameplate_tokens.rs` takes, and for the same reason: a positional
//! return shape is only correct relative to the code that destructures it, so the test has to be
//! that code.
//!
//! The bodies, by line:
//! - `modules/nameplates.lua:81-99` `PollCastInfo`, which picks cast vs channel itself and builds
//!   the struct every plate's bar is drawn from.
//! - `modules/castbar.lua:148-172` `RefreshBar` + `:89-144` `StampBar`'s numeric core, the
//!   player/target/focus bars' one-shot poll and the fill it primes.
//! - `modules/castbar.lua:283-290` the per-frame `OnUpdate` fill, which is what the player
//!   actually watches move.
//! - `modules/castbar.lua:403-419` the pushback re-poll, which diffs `endMs` against what it
//!   stamped and accumulates the `+0.5` indicator.
//! - `libs/libpredict.lua:515` the heal-prediction window, `libs/libdebuff.lua:887`
//!   `C_Spell.ChannelInfo()`, and `modules/afkcam.lua:152`'s `A or B` idle test.
//!
//! The harness pushes windows directly ([`UiScript::set_unit_casts`]) because that is exactly what
//! the app's drain does; nothing here re-implements the fold.

use crate::script::{SpellBookState, SpellSlotView, UiScript, UnitCastState, UnitState};

/// Frostbolt's real `Spell.dbc` id and icon, and Mind Flay's, so a reader can check the strings
/// against the client rather than against this file.
const FROSTBOLT: u32 = 116;
const MIND_FLAY: u32 = 15_407;

/// A VM with `GetTime()` parked at 100 s, two spells reachable (one in the book, one only through
/// the host's `Spell.dbc` probe — the player never learns another class's spell, and a nameplate's
/// cast is almost always one of those), and three unit tokens naming three GUIDs.
fn harness() -> UiScript {
    let mut s = UiScript::new().unwrap();
    s.set_now(100.0);
    s.set_spellbook(SpellBookState {
        slots: vec![SpellSlotView {
            spell_id: FROSTBOLT,
            name: "Frostbolt".into(),
            rank: Some("Rank 1".into()),
            texture: Some("Interface\\Icons\\Spell_Frost_FrostBolt02".into()),
            ..Default::default()
        }],
        ..Default::default()
    });
    s.set_spell_probe(Box::new(|id| {
        (id == MIND_FLAY).then(|| crate::script::SpellLookup {
            on_next_swing: false,
            auto_repeat: false,
            resets_melee_swing: false,
            name: "Mind Flay".into(),
            rank: Some("Rank 1".into()),
            icon: Some("Interface\\Icons\\Spell_Shadow_SiphonMana".into()),
            reagents: Vec::new(),
            dispel: 0,
            hidden_aura: false,
        })
    }));
    for (token, guid, name) in [
        ("player", 0x2a_u64, "Tester"),
        ("target", 0x63, "Kobold Geomancer"),
        ("nameplate1", 0x91, "Defias Magician"),
    ] {
        s.set_unit(
            token,
            Some(UnitState {
                exists: true,
                has_object: true,
                guid,
                name: Some(name.into()),
                ..Default::default()
            }),
        );
    }
    s
}

/// A cast window, in the shape the app's drain pushes.
fn cast(guid: u64, spell_id: u32, start: f64, end: f64) -> UnitCastState {
    UnitCastState {
        guid,
        spell_id,
        start,
        end,
        channel: false,
        delay_ms: 0,
    }
}

fn channel(guid: u64, spell_id: u32, start: f64, end: f64) -> UnitCastState {
    UnitCastState {
        channel: true,
        ..cast(guid, spell_id, start, end)
    }
}

/// `modules/nameplates.lua:81-99`, verbatim but for the `local function` wrapper. Installed as a
/// global so each test can call it over whatever token it likes.
const POLL_CAST_INFO: &str = r#"
function PollCastInfo(unit)
  if not unit then return nil end
  local name, _, texture, startMs, endMs, _, _, _, spellID = C_Spell.UnitCastingInfo(unit)
  local isChannel
  if not name then
    name, _, texture, startMs, endMs, _, _, spellID = C_Spell.UnitChannelInfo(unit)
    isChannel = true
  end
  if not name or not startMs or not endMs then return nil end
  return {
    spellName = name,
    spellID   = spellID,
    icon      = texture,
    startTime = startMs / 1000,
    endTime   = endMs / 1000,
    duration  = (endMs - startMs) / 1000,
    isChannel = isChannel,
  }
end
"#;

/// `modules/castbar.lua:148-172` (`RefreshBar`) folded into `:89-144` (`StampBar`)'s numeric core
/// and `:283-290` (`OnUpdate`)'s fill, with the drawing dropped: the bar's whole state is
/// `startTime`/`endTime`/`isChannel`/`delay` in ms, and `Fill(cb)` is what the player watches.
const CASTBAR: &str = r#"
function RefreshBar(cb, query)
  local name, _, tex, startMs, endMs, isTradeskill, _, _, spellID, _, delayMs = C_Spell.UnitCastingInfo(query)
  local isChan
  if not name then
    name, _, tex, startMs, endMs, _, _, spellID = C_Spell.UnitChannelInfo(query)
    isChan = true
  end
  if name and startMs and endMs then
    -- StampBar's state, `:90-96`.
    cb.startTime, cb.endTime, cb.isChannel = startMs, endMs, isChan
    cb.spellID, cb.activeName, cb.tex = spellID, name, tex
    cb.isTradeskill = isTradeskill
    cb.delay = (delayMs or 0) / 1000
    -- `:138-143`: prime the fill so the bar does not flash full for one frame.
    local duration = (endMs - startMs) / 1000
    local nowSec = GetTime()
    local cur = isChan and (endMs / 1000 - nowSec) or (nowSec - startMs / 1000)
    if cur < 0 then cur = 0 elseif cur > duration then cur = duration end
    cb.value, cb.max = cur, duration
    cb.cleared = nil
  else
    -- ClearBar, `:24-39`.
    cb.startTime, cb.endTime, cb.isChannel = nil, nil, nil
    cb.activeName, cb.spellID, cb.delay = nil, nil, 0
    cb.cleared = 1
  end
  return cb
end

-- `:283-290`, the per-frame fill.
function Fill(cb)
  local now = GetTime()
  local endSec, startSec = cb.endTime / 1000, cb.startTime / 1000
  local max = endSec - startSec
  local cur = cb.isChannel and (endSec - now) or (now - startSec)
  if cur > max then cur = max end
  if cur < 0 then cur = 0 end
  return cur, max, cur / max
end

-- `:403-419`, the UNIT_SPELLCAST_DELAYED / CHANNEL_UPDATE re-poll: diff `endMs`, accumulate the
-- indicator, re-time the bar. Never a full restamp, so the running total survives.
function Repoll(cb, query)
  local startMs, endMs
  if cb.isChannel then
    local _, _, _, s, e = C_Spell.UnitChannelInfo(query)
    startMs, endMs = s, e
  else
    local _, _, _, s, e = C_Spell.UnitCastingInfo(query)
    startMs, endMs = s, e
  end
  if startMs and endMs then
    local shift = cb.isChannel and (cb.endTime - endMs) or (endMs - cb.endTime)
    cb.delay = (cb.delay or 0) + shift / 1000
    cb.startTime, cb.endTime = startMs, endMs
    cb.max = (endMs - startMs) / 1000
  end
  return cb
end
"#;

/// The brief's worked case, read through pfUI's own fill: a 3 s cast begun 1.2 s ago reports 40%,
/// and the numbers it reports are milliseconds on `GetTime()`'s clock, which is what every
/// consumer in the corpus divides by 1000.
#[test]
fn a_cast_started_1_2s_into_a_3s_window_fills_pfuis_bar_to_exactly_40_percent() {
    let mut s = harness();
    s.run(CASTBAR).unwrap();
    s.set_unit_casts(vec![cast(0x63, MIND_FLAY, 100.0, 103.0)]);

    // The stamp happens at the cast's start...
    s.run(r#"bar = RefreshBar({}, "target")"#).unwrap();
    assert_eq!(
        s.eval::<(f64, f64)>("return bar.startTime, bar.endTime")
            .unwrap(),
        (100_000.0, 103_000.0),
        "milliseconds, not seconds: pfUI divides both by 1000 and compares endMs against \
         GetTime() * 1000 (modules/castbar.lua:165, :124)"
    );
    assert_eq!(
        s.eval::<(f64, f64, f64)>("return Fill(bar)").unwrap(),
        (0.0, 3.0, 0.0),
        "at the start the fill is 0 of 3 s"
    );

    // ...and 1.2 s of frames later the bar is 40% along. 1.2 is not representable in binary, so
    // the clock is advanced the way the real tick does (12 frames of 0.1) and compared with slack.
    for _ in 0..12 {
        s.tick(0.1);
    }
    let (cur, max, frac) = s.eval::<(f64, f64, f64)>("return Fill(bar)").unwrap();
    assert!(
        (cur - 1.2).abs() < 1e-6 && (max - 3.0).abs() < 1e-9 && (frac - 0.4).abs() < 1e-6,
        "1.2 s into a 3 s cast is 1.2/3.0 = 40%, got {cur}/{max} = {frac}"
    );

    // Past the end the fill clamps rather than overrunning — and the app has pruned the window by
    // then, so the next poll clears the bar instead of stamping a cast that is over.
    s.tick(2.0);
    let (cur, _, frac) = s.eval::<(f64, f64, f64)>("return Fill(bar)").unwrap();
    assert!((cur - 3.0).abs() < 1e-6 && (frac - 1.0).abs() < 1e-6);
    s.set_unit_casts(Vec::new());
    s.run(r#"bar = RefreshBar(bar, "target")"#).unwrap();
    assert_eq!(s.eval::<Option<f64>>("return bar.endTime").unwrap(), None);
    assert_eq!(
        s.eval::<Option<i64>>("return bar.cleared").unwrap(),
        Some(1)
    );
}

/// Pushback has to **move the bar the player is watching**, and move it the right way: a cast's
/// window grows (the fill slides backwards), a channel's shrinks. pfUI signs its own indicator off
/// that distinction (`:308-309`: `+` for a cast, `-` for a channel), so the two diffs have to come
/// out with the sign it expects.
#[test]
fn pushback_moves_the_bar_the_player_is_watching_and_pfui_reads_its_sign() {
    let mut s = harness();
    s.run(CASTBAR).unwrap();

    // A cast: 3 s from t=100, stamped, then 500 ms of pushback at t=101.2.
    s.set_unit_casts(vec![cast(0x63, MIND_FLAY, 100.0, 103.0)]);
    s.run(r#"bar = RefreshBar({}, "target")"#).unwrap();
    for _ in 0..12 {
        s.tick(0.1);
    }
    let before = s.eval::<f64>("local _, _, f = Fill(bar) return f").unwrap();
    s.set_unit_casts(vec![UnitCastState {
        end: 103.5,
        delay_ms: 500,
        ..cast(0x63, MIND_FLAY, 100.0, 103.0)
    }]);
    s.run(r#"bar = Repoll(bar, "target")"#).unwrap();
    let after = s.eval::<f64>("local _, _, f = Fill(bar) return f").unwrap();
    assert!(
        after < before,
        "the same instant is a smaller fraction of a longer bar — the fill has to slide \
         BACKWARDS, which is the whole point of showing pushback ({before} -> {after})"
    );
    assert_eq!(
        s.eval::<(f64, f64, f64)>("return bar.startTime, bar.endTime, bar.delay")
            .unwrap(),
        (100_000.0, 103_500.0, 0.5),
        "end moves, start stays, and `+0.5` is what the indicator reads \
         (modules/castbar.lua:395-402 names this behaviour of the real ClassicAPI exactly)"
    );
    // A second hit accumulates into the same running total rather than replacing it.
    s.set_unit_casts(vec![UnitCastState {
        end: 103.8,
        delay_ms: 800,
        ..cast(0x63, MIND_FLAY, 100.0, 103.0)
    }]);
    s.run(r#"bar = Repoll(bar, "target")"#).unwrap();
    assert_eq!(s.eval::<f64>("return bar.delay").unwrap(), 0.8);

    // A channel shortened by pushback: pfUI diffs the other way round and gets a positive
    // magnitude, which it renders with a `-`.
    let mut s = harness();
    s.run(CASTBAR).unwrap();
    s.set_unit_casts(vec![channel(0x63, MIND_FLAY, 100.0, 105.0)]);
    s.run(r#"bar = RefreshBar({}, "target")"#).unwrap();
    assert_eq!(s.eval::<i64>("return bar.isChannel and 1 or 0").unwrap(), 1);
    s.set_unit_casts(vec![channel(0x63, MIND_FLAY, 100.0, 104.5)]);
    s.run(r#"bar = Repoll(bar, "target")"#).unwrap();
    assert_eq!(
        s.eval::<(f64, f64)>("return bar.endTime, bar.delay")
            .unwrap(),
        (104_500.0, 0.5),
        "a channel loses 0.5 s, and pfUI's `this.endTime - endMs` diff reads it as +0.5 to render \
         with a minus sign"
    );
}

/// A channel counts **down**, and pfUI's fill is the one that knows it: `cur = endSec - now`. So a
/// channel's bar has to be reported through `UnitChannelInfo`, not `UnitCastingInfo` — if a
/// channel answered the cast verb, every channel in the game would draw backwards.
#[test]
fn a_channel_answers_only_the_channel_verb_and_drains_instead_of_filling() {
    let mut s = harness();
    s.run(CASTBAR).unwrap();
    s.run(POLL_CAST_INFO).unwrap();
    s.set_unit_casts(vec![channel(0x63, MIND_FLAY, 100.0, 105.0)]);

    assert_eq!(
        s.eval::<String>(r#"return type(C_Spell.UnitCastingInfo("target"))"#)
            .unwrap(),
        "nil",
        "the two verbs are disjoint: a channelling unit is not casting, which is what every \
         consumer's `if not name then ... UnitChannelInfo` fallback assumes"
    );
    assert_eq!(
        s.eval::<i64>(r#"return PollCastInfo("target").isChannel and 1 or 0"#)
            .unwrap(),
        1,
        "pfUI's poll picks the channel leg by itself"
    );

    s.run(r#"bar = RefreshBar({}, "target")"#).unwrap();
    let (full, _, _) = s.eval::<(f64, f64, f64)>("return Fill(bar)").unwrap();
    s.tick(2.0);
    let (left, max, _) = s.eval::<(f64, f64, f64)>("return Fill(bar)").unwrap();
    assert!((full - 5.0).abs() < 1e-9, "a channel starts full: 5 s left");
    assert!(
        (left - 3.0).abs() < 1e-6 && (max - 5.0).abs() < 1e-9,
        "2 s later 3 of 5 s remain — it drains, got {left}/{max}"
    );
}

/// The two return shapes, checked where it actually matters: the position `spellID` lands on. The
/// channel form has no `castID`, so it is 8 there and 9 for a cast, and pfUI destructures both
/// (`modules/nameplates.lua:83` and `:86`). Getting this wrong hands the addon `nil` or a
/// neighbouring field as the spell id, which is how a bar ends up labelled from a different spell.
#[test]
fn spell_id_lands_at_nine_for_a_cast_and_eight_for_a_channel() {
    let mut s = harness();
    s.run(POLL_CAST_INFO).unwrap();

    s.set_unit_casts(vec![cast(0x63, MIND_FLAY, 100.0, 103.0)]);
    let info = s
        .eval::<(String, u32, String, f64, f64)>(
            r#"local i = PollCastInfo("target")
               return i.spellName, i.spellID, i.icon, i.startTime, i.duration"#,
        )
        .unwrap();
    assert_eq!(
        info,
        (
            "Mind Flay".to_string(),
            MIND_FLAY,
            "Interface\\Icons\\Spell_Shadow_SiphonMana".to_string(),
            100.0,
            3.0
        ),
        "the 9-value cast shape, read through pfUI's own destructuring"
    );

    s.set_unit_casts(vec![channel(0x63, MIND_FLAY, 100.0, 105.0)]);
    assert_eq!(
        s.eval::<(u32, f64)>(r#"local i = PollCastInfo("target") return i.spellID, i.duration"#)
            .unwrap(),
        (MIND_FLAY, 5.0),
        "the 8-value channel shape: one field fewer before spellID"
    );

    // The raw tuple, position by position, with every unbacked slot proved absent rather than
    // filled — `cast_info`'s doc comment is the reason for each.
    s.set_unit_casts(vec![UnitCastState {
        delay_ms: 500,
        ..cast(0x63, MIND_FLAY, 100.0, 103.5)
    }]);
    assert_eq!(
        s.eval::<Vec<String>>(
            r#"local out = {}
               local a,b,c,d,e,f,g,h,i,j,k = C_Spell.UnitCastingInfo("target")
               local v = { a,b,c,d,e,f,g,h,i,j,k }
               for n = 1, 11 do table.insert(out, tostring(v[n])) end
               return out"#
        )
        .unwrap(),
        vec![
            "Mind Flay",                                 // 1 name
            "Mind Flay",                                 // 2 text
            "Interface\\Icons\\Spell_Shadow_SiphonMana", // 3 texture
            "100000",                                    // 4 startTimeMS
            "103500",                                    // 5 endTimeMS
            "nil",                                       // 6 isTradeskill: no 1.12 column
            "nil",                                       // 7 castID: no 1.12 cast id
            "nil",                                       // 8 notInterruptible: no 1.12 bit
            "15407",                                     // 9 spellID
            "nil",                                       // 10 upstream's unidentified slot
            "500",                                       // 11 delayMs
        ],
        "11 positions for a cast"
    );
    s.set_unit_casts(vec![channel(0x63, MIND_FLAY, 100.0, 105.0)]);
    assert_eq!(
        s.eval::<Vec<String>>(
            r#"local out = {}
               local a,b,c,d,e,f,g,h = C_Spell.UnitChannelInfo("target")
               local v = { a,b,c,d,e,f,g,h }
               for n = 1, 8 do table.insert(out, tostring(v[n])) end
               return out"#
        )
        .unwrap(),
        vec![
            "Mind Flay",
            "Mind Flay",
            "Interface\\Icons\\Spell_Shadow_SiphonMana",
            "100000",
            "105000",
            "nil",   // 6 isTradeskill
            "nil",   // 7 notInterruptible — castID is the field that is NOT here
            "15407", // 8 spellID
        ],
        "8 positions for a channel"
    );
}

/// The reason the window is keyed by GUID and not carried on the per-token snapshot: retargeting
/// renames the token, and the cast must not come with it. This is the failure a cast bar cannot
/// have — the new target would inherit the old one's half-finished bar and the player would read
/// it as truth.
#[test]
fn a_window_belongs_to_the_unit_and_never_travels_with_a_retargeted_token() {
    let mut s = harness();
    s.run(POLL_CAST_INFO).unwrap();
    s.set_unit_casts(vec![cast(0x63, MIND_FLAY, 100.0, 103.0)]);
    assert_eq!(
        s.eval::<u32>(r#"return PollCastInfo("target").spellID"#)
            .unwrap(),
        MIND_FLAY
    );

    // The player retargets: `"target"` now names 0x91, who is casting nothing. Same token, same
    // frame, and the window set has not changed at all.
    s.set_unit(
        "target",
        Some(UnitState {
            exists: true,
            has_object: true,
            guid: 0x91,
            name: Some("Defias Magician".into()),
            ..Default::default()
        }),
    );
    assert_eq!(
        s.eval::<String>(r#"return type(PollCastInfo("target"))"#)
            .unwrap(),
        "nil",
        "the cast stayed with 0x63; the token moved and took nothing with it"
    );

    // And the caster is still findable by any other token that names it — including SuperWoW's
    // raw-GUID token spelling, which resolves through the same `Model::unit` fold.
    s.set_unit(
        "mouseover",
        Some(UnitState {
            exists: true,
            has_object: true,
            guid: 0x63,
            name: Some("Kobold Geomancer".into()),
            ..Default::default()
        }),
    );
    assert_eq!(
        s.eval::<u32>(r#"return PollCastInfo("mouseover").spellID"#)
            .unwrap(),
        MIND_FLAY
    );
    assert_eq!(
        s.eval::<u32>(r#"return PollCastInfo("0000000000000063").spellID"#)
            .unwrap(),
        MIND_FLAY,
        "a raw SuperWoW GUID token resolves to the same unit, so it reads the same window"
    );

    // A unit nothing names at all answers nothing: the GUID is the key, but a token is the only
    // way in, and nothing is invented for a unit the client is not holding.
    assert_eq!(
        s.eval::<String>(r#"return type(PollCastInfo("party3"))"#)
            .unwrap(),
        "nil"
    );

    // And the headline case, the one the compat doc's nameplate rows are about: a plate's own
    // slot-bound token reads the plated unit's window, because it resolves to a GUID like every
    // other token. 0x91 is the unit `"target"` was just moved to, so this also shows two tokens
    // naming one unit agreeing — a nameplate and the target frame draw the same bar.
    s.set_unit_casts(vec![cast(0x91, FROSTBOLT, 100.0, 102.0)]);
    assert_eq!(
        s.eval::<(u32, f64)>(
            r#"local i = PollCastInfo("nameplate1") return i.spellID, i.duration"#
        )
        .unwrap(),
        (FROSTBOLT, 2.0)
    );
    assert_eq!(
        s.eval::<u32>(r#"return PollCastInfo("target").spellID"#)
            .unwrap(),
        FROSTBOLT,
        "the same unit under a second token is the same window, not a second one"
    );
}

/// `CastingInfo()` / `ChannelInfo()`, the no-argument pair upstream lists beside the two token
/// forms (`docs/classic-api-functions.md`): the same answers asked about `"player"`. pfUI's
/// `libs/libdebuff.lua:887` calls `C_Spell.ChannelInfo()` for the spell name alone, on
/// `SPELLCAST_CHANNEL_STOP`, to pre-clear a debuff the server will confirm 0.5-1 s later.
#[test]
fn the_argument_less_pair_answers_for_the_player_exactly_as_the_token_forms_do() {
    let mut s = harness();
    s.set_unit_casts(vec![cast(0x2a, FROSTBOLT, 100.0, 101.5)]);
    assert_eq!(
        s.eval::<(String, f64, f64, u32)>(
            r#"local n, _, _, a, b, _, _, _, id = C_Spell.CastingInfo() return n, a, b, id"#
        )
        .unwrap(),
        ("Frostbolt".to_string(), 100_000.0, 101_500.0, FROSTBOLT),
        "the player's own cast, named off the book — the same string GetSpellName(116) answers"
    );
    assert_eq!(
        s.eval::<String>("return type(C_Spell.ChannelInfo())")
            .unwrap(),
        "nil",
        "casting is not channelling"
    );
    assert!(
        s.eval::<bool>(r#"return C_Spell.CastingInfo() == C_Spell.UnitCastingInfo("player")"#)
            .unwrap(),
        "the no-argument form is the token form asked about \"player\""
    );

    // libdebuff's exact read.
    s.set_unit_casts(vec![channel(0x2a, MIND_FLAY, 100.0, 103.0)]);
    assert_eq!(
        s.eval::<String>("local spellName = C_Spell.ChannelInfo() return spellName")
            .unwrap(),
        "Mind Flay",
        "libs/libdebuff.lua:887 takes the first return and nothing else"
    );

    // afkcam's idle test (`modules/afkcam.lua:152`), which only needs one of the two to be truthy.
    assert_eq!(
        s.eval::<String>(
            r#"local cast = C_Spell.UnitCastingInfo("player") or C_Spell.UnitChannelInfo("player")
               return tostring(cast ~= nil)"#
        )
        .unwrap(),
        "true",
        "a channelling player is 'busy' to afkcam, through the `or`"
    );
    s.set_unit_casts(Vec::new());
    assert_eq!(
        s.eval::<String>(
            r#"local cast = C_Spell.UnitCastingInfo("player") or C_Spell.UnitChannelInfo("player")
               return tostring(cast ~= nil)"#
        )
        .unwrap(),
        "false"
    );
}

/// `libs/libpredict.lua:515`: HealComm's window length, which is the whole of what the heal
/// prediction overlay draws. It reads positions 4 and 5 off a *group* token and nothing else, so
/// the guard it relies on is that those two are either both numbers or both absent.
#[test]
fn the_heal_prediction_window_is_a_duration_in_seconds_or_nothing_at_all() {
    let mut s = harness();
    s.set_unit(
        "party1",
        Some(UnitState {
            exists: true,
            has_object: true,
            guid: 0x77,
            name: Some("Healer".into()),
            ..Default::default()
        }),
    );
    let body = r#"
      local _, _, _, startMs, endMs = C_Spell.UnitCastingInfo(unit)
      if not startMs or not endMs then return -1 end
      return (endMs - startMs) / 1000
    "#;
    s.set_unit_casts(vec![cast(0x77, FROSTBOLT, 100.0, 102.5)]);
    assert_eq!(
        s.eval::<f64>(&format!(r#"unit = "party1" {body}"#))
            .unwrap(),
        2.5,
        "a 2.5 s heal: the overlay times out exactly when the cast lands"
    );
    s.set_unit_casts(Vec::new());
    assert_eq!(
        s.eval::<f64>(&format!(r#"unit = "party1" {body}"#))
            .unwrap(),
        -1.0,
        "no cast means the message is dropped, not drawn with a zero-length window"
    );
}

/// A spell id nothing can name answers nothing rather than an unlabelled window. Every consumer's
/// existence test is `if not name`, so a nil name has to mean "no cast": a window with a nil name
/// would otherwise draw a real, correctly-timed, completely anonymous bar.
#[test]
fn a_window_whose_spell_cannot_be_named_answers_nothing() {
    let mut s = harness();
    s.run(POLL_CAST_INFO).unwrap();
    s.set_unit_casts(vec![cast(0x63, 999_999, 100.0, 103.0)]);
    assert_eq!(
        s.eval::<String>(r#"return type(PollCastInfo("target"))"#)
            .unwrap(),
        "nil"
    );
    assert_eq!(
        s.eval::<String>(r#"return type(C_Spell.UnitCastingInfo("target"))"#)
            .unwrap(),
        "nil"
    );
}

// ── The `UNIT_SPELLCAST_*` token events ────────────────────────────────────────────────────────
//
// `script/cast_events.rs`'s half: which tokens one cast reaches, and the five arguments each fire
// carries. The *sequence* of events a wire edge raises is the app's (`benilla-app`'s
// `ui_cast_events.rs`, where pfUI's whole `OnEvent` body is transcribed against the real fold);
// what is pinned here is the fan-out and the shape, which is all this crate decides.

/// A recorder for every `UNIT_SPELLCAST_*` fire, built as a real frame so the assertions read the
/// dispatch path rather than the call. It records the five arguments by *type* as well as value,
/// because an absent argument and a stale one are the same string once concatenated.
const SPELLCAST_SPY: &str = r#"
seen = {}
spy = CreateFrame("Frame")
for _, e in ipairs({ "UNIT_SPELLCAST_START", "UNIT_SPELLCAST_STOP", "UNIT_SPELLCAST_FAILED",
                     "UNIT_SPELLCAST_INTERRUPTED", "UNIT_SPELLCAST_DELAYED",
                     "UNIT_SPELLCAST_SUCCEEDED", "UNIT_SPELLCAST_CHANNEL_START",
                     "UNIT_SPELLCAST_CHANNEL_STOP", "UNIT_SPELLCAST_CHANNEL_UPDATE" }) do
  spy:RegisterEvent(e)
end
spy:SetScript("OnEvent", function()
  local function show(v)
    if v == nil then return "nil" end
    return tostring(v)
  end
  table.insert(seen, event .. " " .. show(arg1) .. " " .. show(arg2) .. " " ..
    show(arg3) .. " " .. show(arg4) .. " " .. show(arg5))
end)
"#;

/// One cast, several names. A mob that is the player's target *and* has a nameplate up answers two
/// tokens at once, and pfUI needs both fires: `modules/castbar.lua:355` takes only `arg1 ==
/// "target"`, while `modules/nameplates.lua:651` takes only an `arg1` matching `^nameplate`. Firing
/// under the one token `Model::token_for_guid` happens to return would leave whichever of the two
/// bars lost that coin flip permanently blank.
#[test]
fn one_cast_fires_once_per_live_token_that_names_its_caster() {
    let mut s = harness();
    // The nameplate token now names the same mob as `"target"` — the ordinary case for a mob you
    // are fighting with nameplates on.
    s.set_unit(
        "nameplate1",
        Some(UnitState {
            exists: true,
            has_object: true,
            guid: 0x63,
            name: Some("Kobold Geomancer".into()),
            ..Default::default()
        }),
    );
    s.run(SPELLCAST_SPY).unwrap();
    let tokens = s.fire_unit_spellcast("UNIT_SPELLCAST_START", 0x63, FROSTBOLT);
    assert_eq!(
        tokens,
        vec!["nameplate1".to_string(), "target".to_string()],
        "both live tokens, and only those — `\"player\"` names a different GUID"
    );
    assert_eq!(
        s.eval::<Vec<String>>("return seen").unwrap(),
        vec![
            "UNIT_SPELLCAST_START nameplate1 nil 116 Frostbolt Rank 1".to_string(),
            "UNIT_SPELLCAST_START target nil 116 Frostbolt Rank 1".to_string(),
        ],
        "one dispatch per token, each carrying its own arg1"
    );
}

/// The argument shape, taken from the consumer's own comment rather than from memory:
/// `modules/castbar.lua:354` says "Args: arg1=unit, arg2=castGUID, arg3=spellID, arg4=name,
/// arg5=rank", and the body reads `arg5` as the rank it prints (`:357` → `:102-107`) and `arg3` as
/// the spell id it counts crafts by (`:370`). `arg2` is **nil**: 1.12 has no per-cast identifier
/// anywhere, which is the same reason `UnitCastingInfo`'s `castID` is nil — the two must agree.
#[test]
fn the_five_arguments_are_the_shape_pfuis_castbar_says_it_destructures() {
    let mut s = harness();
    s.run(SPELLCAST_SPY).unwrap();
    s.run(
        r#"
        shape = {}
        spy:SetScript("OnEvent", function()
          -- `:354`, destructured exactly as the comment names them.
          local unit, castGUID, spellID, name, rank = arg1, arg2, arg3, arg4, arg5
          shape = { type(unit), type(castGUID), type(spellID), type(name), type(rank),
                    unit, spellID, name, rank }
        end)
    "#,
    )
    .unwrap();
    s.fire_unit_spellcast("UNIT_SPELLCAST_START", 0x63, FROSTBOLT);
    let got: Vec<String> = s
        .eval(r#"local out = {} for i = 1, 9 do out[i] = tostring(shape[i]) end return out"#)
        .unwrap();
    assert_eq!(
        got,
        vec![
            "string",
            "nil",
            "number",
            "string",
            "string",
            "target",
            "116",
            "Frostbolt",
            "Rank 1"
        ]
        .into_iter()
        .map(String::from)
        .collect::<Vec<_>>(),
        "arg2 is nil, not an invented cast GUID; arg3 is a number, not the name"
    );
}

/// **A rankless spell still fires five arguments, the fifth nil.** The temptation is to push only
/// what you have; the reason not to is that the handler is also called positionally,
/// `(self, event, arg1..argN)` (`script/event.rs:260-266`), so a short push is a *shorter event*
/// to anything reading `...` — and arity is the one part of a positional contract a caller cannot
/// work around. (The `argN` globals are saved and restored per fire, so between two sibling fires
/// there is no leak; a fire nested inside another event's handler is where a missing slot would
/// show the enclosing event's value instead, and pfUI passes `arg5` straight into the bar's label
/// at `:357`.)
#[test]
fn a_rankless_spell_still_fires_five_arguments_with_the_fifth_nil() {
    let mut s = harness();
    // A second book slot with no rank at all — the ordinary case for a mob ability or an unranked
    // spell, and the one that would inherit.
    s.set_spellbook(crate::script::SpellBookState {
        slots: vec![
            SpellSlotView {
                spell_id: FROSTBOLT,
                name: "Frostbolt".into(),
                rank: Some("Rank 1".into()),
                ..Default::default()
            },
            SpellSlotView {
                spell_id: 2_098,
                name: "Eviscerate".into(),
                rank: None,
                ..Default::default()
            },
        ],
        ..Default::default()
    });
    s.run(SPELLCAST_SPY).unwrap();
    // The positional arity, read off the implicit `arg` table this VM gives `...` (1.12 is Lua
    // 5.0, so `table.getn(arg)`, never `#`). `self` and `event` come first, then the five.
    s.run(
        r#"
        arity = {}
        spy:SetScript("OnEvent", function(self, ev, ...)
          table.insert(arity, table.getn(arg))
        end)
        "#,
    )
    .unwrap();
    s.fire_unit_spellcast("UNIT_SPELLCAST_START", 0x63, FROSTBOLT);
    s.fire_unit_spellcast("UNIT_SPELLCAST_START", 0x63, 2_098);
    assert_eq!(
        s.eval::<Vec<u32>>("return arity").unwrap(),
        vec![5, 5],
        "the rankless spell fires five arguments too — the fifth nil, not absent"
    );
    // And the globals, which is how pfUI reads them.
    s.run(SPELLCAST_SPY).unwrap();
    s.fire_unit_spellcast("UNIT_SPELLCAST_START", 0x63, FROSTBOLT);
    s.fire_unit_spellcast("UNIT_SPELLCAST_START", 0x63, 2_098);
    assert_eq!(
        s.eval::<Vec<String>>("return seen").unwrap(),
        vec![
            "UNIT_SPELLCAST_START target nil 116 Frostbolt Rank 1".to_string(),
            "UNIT_SPELLCAST_START target nil 2098 Eviscerate nil".to_string(),
        ],
        "the rankless fire says nil, not \"Rank 1\""
    );
}

/// A caster nothing names fires nothing — and that is the right answer, not a gap. With no token
/// there is no `arg1` for a handler to resolve, and every consumer's first move is to turn `arg1`
/// back into a unit. The window is still there, so the moment a token does name the caster the
/// consumer's own re-poll finds it (`modules/castbar.lua:340` on `PLAYER_TARGET_CHANGED`,
/// `modules/nameplates.lua:602` on `NAME_PLATE_UNIT_ADDED`) — which is also why firing a synthetic
/// start when a token is *acquired* would be a duplicate, not a fix.
#[test]
fn a_caster_no_token_names_fires_nothing_and_a_zero_guid_never_matches() {
    let mut s = harness();
    s.run(SPELLCAST_SPY).unwrap();
    assert!(s
        .fire_unit_spellcast("UNIT_SPELLCAST_START", 0xdead_beef, FROSTBOLT)
        .is_empty());
    // A 0 GUID must not match a snapshot whose GUID has not resolved: push one and check.
    s.set_unit(
        "mouseover",
        Some(UnitState {
            exists: true,
            name: Some("Unresolved".into()),
            ..Default::default()
        }),
    );
    assert!(s
        .fire_unit_spellcast("UNIT_SPELLCAST_START", 0, FROSTBOLT)
        .is_empty());
    assert_eq!(
        s.eval::<Vec<String>>("return seen").unwrap(),
        Vec::<String>::new()
    );
}

/// `pfPlayerCastbar`'s only way in is `arg1 == "player"` (`modules/castbar.lua:355-356` — the
/// handler returns unless `arg1` is its own token or the bar's unit *is* the player), so the
/// player's own cast has to reach that spelling. When the player is self-targeted the same cast
/// also reaches `"target"`, and pfUI's target bar handles both: it is `arg1 == unit` for the second
/// and the `UnitIsUnit(unit, "player")` leg for the first. Both fires are correct; neither is a
/// substitute for the other.
#[test]
fn the_players_own_cast_reaches_arg1_player_and_every_other_token_naming_the_player() {
    let mut s = harness();
    s.set_unit(
        "target",
        Some(UnitState {
            exists: true,
            has_object: true,
            guid: 0x2a,
            name: Some("Tester".into()),
            ..Default::default()
        }),
    );
    s.run(SPELLCAST_SPY).unwrap();
    assert_eq!(
        s.fire_unit_spellcast("UNIT_SPELLCAST_START", 0x2a, FROSTBOLT),
        vec!["player".to_string(), "target".to_string()],
    );
}

/// The derived spellings `Model::unit` also resolves — a raw 16-hex GUID, `"mark<n>"`,
/// `"<base>owner"` — are ways a *caller* spells a unit it already holds, not names the client
/// publishes. Nothing in the corpus registers a handler keyed on one, and fanning every cast edge
/// across `mark1..8` plus an `owner` form per base would multiply the dispatch for no reader. They
/// still *read* a window through `UnitCastingInfo`, which is what makes them useful.
#[test]
fn the_derived_token_spellings_read_a_cast_but_are_not_fired_under() {
    let mut s = harness();
    s.set_unit(
        "target",
        Some(UnitState {
            exists: true,
            has_object: true,
            guid: 0x63,
            name: Some("Kobold Geomancer".into()),
            raid_target: 3,
            ..Default::default()
        }),
    );
    s.set_unit_casts(vec![cast(0x63, FROSTBOLT, 100.0, 103.0)]);
    for token in ["mark3", "0000000000000063"] {
        assert_eq!(
            s.eval::<String>(&format!(r#"return (C_Spell.UnitCastingInfo("{token}"))"#))
                .unwrap(),
            "Frostbolt",
            "{token} still reads the window"
        );
    }
    assert_eq!(
        s.fire_unit_spellcast("UNIT_SPELLCAST_START", 0x63, FROSTBOLT),
        vec!["target".to_string()],
        "only the published token, not its three aliases"
    );
}
