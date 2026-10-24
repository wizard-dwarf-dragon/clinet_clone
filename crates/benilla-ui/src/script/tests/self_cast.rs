//! nampower's own cast state: `GetCurrentCastingInfo` and `GetCastInfo`
//! (`compat/nampower.rs`, fed by `benilla-app`'s `ui_self_cast.rs`).
//!
//! Same approach as `cast_info.rs` next door, and for the same reason: a positional return shape
//! and a table of ten keys are only correct relative to the code that reads them, so the test is
//! that code — **`SuperCleveRoidMacros`' own bodies, transcribed**. Where the app-side arithmetic
//! is pinned (which commit sets which `castType`, when the snapshot is pushed) is
//! `benilla-app`'s `ui_self_cast.rs`; what this file pins is the half that lives here.
//!
//! The bodies, by line (`benilla-config/AddOns/SuperCleveRoidMacros/`):
//! - `NampowerAPI.lua:1862-1885` `API.GetCastInfo`, including the `GetCurrentCastingInfo`
//!   fallback it keeps for older nampower — which is itself a second reader of the seven returns.
//! - `NampowerAPI.lua:1888-1892` `API.IsCasting`, which is `GetCastInfo() ~= nil` and nothing
//!   else, and so is the one test that says what nil has to mean.
//! - `NampowerAPI.lua:1898-1921` `API.GetGCDRemainingMs` and `:1926-1932`
//!   `API.GetCastRemainingMs`, the two that divide these columns.
//! - `Init.lua:79-118` `CleveRoids.UpdateCastingState`, which reads both verbs and is where every
//!   `[casting]`/`[channeling]`/`[onswing]` macro conditional gets its answer.

use crate::script::{SelfCast, UiScript, UnitCastState, UnitState};

/// Frostbolt's real id, as `cast_info.rs` uses it.
const FROSTBOLT: u32 = 116;

/// A VM with `GetTime()` parked at 100 s and `"player"` naming one GUID — the key every window is
/// found by.
fn harness() -> UiScript {
    let mut s = UiScript::new().unwrap();
    s.set_now(100.0);
    s.set_unit(
        "player",
        Some(UnitState {
            exists: true,
            has_object: true,
            guid: 0x2a,
            name: Some("Tester".into()),
            ..Default::default()
        }),
    );
    s
}

fn window(spell_id: u32, start: f64, end: f64, channel: bool) -> UnitCastState {
    UnitCastState {
        guid: 0x2a,
        spell_id,
        start,
        end,
        channel,
        delay_ms: 0,
    }
}

/// `NampowerAPI.lua:1862-1932`, the four wrappers transcribed. `API.features.*` is replaced by the
/// plain `_G` test `HasFeature` reduces to once the version requirement is met, which it is: we
/// report 4.1.3 and these need 2.18 and 2.0.
const NAMPOWER_API: &str = r#"
API = {}
function API.GetCastInfo()
  if GetCastInfo then
    local ok, result = pcall(GetCastInfo)
    if ok then return result end
  end
  if GetCurrentCastingInfo then
    local castId, visId, autoId, casting, channeling, onswing, autoattack = GetCurrentCastingInfo()
    if castId and castId > 0 then
      return { spellId = castId, castType = channeling == 1 and 3 or 0 }
    end
  end
  return nil
end
function API.IsCasting()
  local info = API.GetCastInfo()
  return info ~= nil
end
function API.GetGCDRemainingMs()
  local info = API.GetCastInfo()
  if info and info.gcdRemainingMs and info.gcdRemainingMs > 0 then
    return info.gcdRemainingMs
  end
  return 0
end
function API.GetCastRemainingMs()
  local info = API.GetCastInfo()
  if info and info.castRemainingMs then return info.castRemainingMs end
  return 0
end
"#;

/// `Init.lua:79-118`, the state machine every macro conditional reads, with its own comments kept
/// where they state a rule this has to honour.
const UPDATE_CASTING_STATE: &str = r#"
CurrentSpell = { type = "", castingSpellId = nil }
function UpdateCastingState()
  if not GetCurrentCastingInfo then return false end
  local castId, visId, autoId, casting, channeling, onswing, autoattack = GetCurrentCastingInfo()
  if casting == 1 then
    CurrentSpell.type = "cast"
    CurrentSpell.castingSpellId = castId
  elseif CurrentSpell.type == "cast" then
    CurrentSpell.type = ""
    CurrentSpell.castingSpellId = nil
  end
  CurrentSpell.autoAttack = (autoattack == 1)
  CurrentSpell.onSwingPending = (onswing == 1)
  CurrentSpell.visualSpellId = visId
  CurrentSpell.autoRepeatSpellId = autoId
  if GetCastInfo then
    local ok, info = pcall(GetCastInfo)
    if ok and info then
      CurrentSpell.castRemainingMs = info.castRemainingMs
      CurrentSpell.castEndTime = info.castEndS
      CurrentSpell.gcdRemainingMs = info.gcdRemainingMs
      CurrentSpell.gcdEndTime = info.gcdEndS
    else
      CurrentSpell.castRemainingMs = nil
      CurrentSpell.castEndTime = nil
      CurrentSpell.gcdRemainingMs = nil
      CurrentSpell.gcdEndTime = nil
    end
  end
  return true
end
"#;

/// The seven returns, in the shape `Init.lua:82` destructures: every one a number, the three ids
/// `0` when their slot is empty and the four flags `1`/`0`.
///
/// `casting` and `channeling` are **independent** columns, which `Core.lua:304-311` relies on
/// (`if (casting == 1 or channeling == 1) and ...`): a channel must light the second alone, or a
/// consumer that branches on `casting` first would treat a channel as an ordinary cast.
#[test]
fn get_current_casting_info_answers_seven_numbers() {
    let mut s = harness();
    assert_eq!(
        s.eval::<(i64, i64, i64, i64, i64, i64, i64)>("return GetCurrentCastingInfo()")
            .unwrap(),
        (0, 0, 0, 0, 0, 0, 0),
        "nothing in flight: zeros, not nils — a trailing nil is indistinguishable from an \
         absent return, which would make the last columns unreadable"
    );

    s.set_self_cast(SelfCast {
        inflight_spell: FROSTBOLT,
        visual_spell: FROSTBOLT,
        auto_repeat_spell: 0,
        casting: true,
        channeling: false,
        on_swing: false,
        auto_attack: true,
        ..Default::default()
    });
    assert_eq!(
        s.eval::<(i64, i64, i64, i64, i64, i64, i64)>("return GetCurrentCastingInfo()")
            .unwrap(),
        (116, 116, 0, 1, 0, 0, 1)
    );

    // `Init.lua`'s own reading of it: `castId` is a **spell id**, and the two metadata flags are
    // stored as Lua booleans off an `== 1` test.
    s.run(UPDATE_CASTING_STATE).unwrap();
    assert!(s.eval::<bool>("return UpdateCastingState()").unwrap());
    assert_eq!(
        s.eval::<(String, i64, bool, bool)>(
            "return CurrentSpell.type, CurrentSpell.castingSpellId, \
             CurrentSpell.autoAttack, CurrentSpell.onSwingPending"
        )
        .unwrap(),
        ("cast".to_string(), 116, true, false)
    );

    // A channel lights `channeling` alone, and the consumer's `casting == 1` branch therefore
    // clears the cast state it had — which is exactly what `Init.lua`'s `elseif` is for.
    s.set_self_cast(SelfCast {
        channeling: true,
        on_swing: true,
        ..Default::default()
    });
    assert_eq!(
        s.eval::<(i64, i64)>(
            "local _, _, _, casting, channeling = GetCurrentCastingInfo() \
             return casting, channeling"
        )
        .unwrap(),
        (0, 1)
    );
    assert!(s.eval::<bool>("return UpdateCastingState()").unwrap());
    assert_eq!(
        s.eval::<(String, bool)>("return CurrentSpell.type, CurrentSpell.onSwingPending")
            .unwrap(),
        (String::new(), true)
    );
}

/// `GetCastInfo`'s ten keys, their units, and the one rule the whole family rests on: **nil when
/// nothing is casting**. `API.IsCasting()` is that nil and nothing else.
#[test]
fn get_cast_info_is_nil_until_a_window_opens_then_carries_ten_keys() {
    let mut s = harness();
    s.run(NAMPOWER_API).unwrap();

    // No window: nil from the native verb, and the fallback finds nothing either, so `IsCasting`
    // is false and both divisors are 0 rather than an error.
    assert!(s
        .eval::<Option<mlua::Value>>("return GetCastInfo()")
        .unwrap()
        .is_none_or(|v| v.is_nil()));
    assert!(!s.eval::<bool>("return API.IsCasting()").unwrap());
    assert_eq!(
        s.eval::<f64>("return API.GetGCDRemainingMs()").unwrap(),
        0.0
    );
    assert_eq!(
        s.eval::<f64>("return API.GetCastRemainingMs()").unwrap(),
        0.0
    );

    // A 3 s Frostbolt a third of the way through, with the 1.5 s GCD armed at its send, and the
    // commit's own columns beside it.
    s.set_unit_casts(vec![window(FROSTBOLT, 99.0, 102.0, false)]);
    s.set_self_cast(SelfCast {
        inflight_spell: FROSTBOLT,
        visual_spell: FROSTBOLT,
        casting: true,
        cast_id: 7,
        cast_type: 0,
        target_guid: 0x63,
        gcd_start: 99.0,
        gcd_end: 100.5,
        ..Default::default()
    });

    assert!(s.eval::<bool>("return API.IsCasting()").unwrap());
    assert_eq!(
        s.eval::<(i64, i64, String, i64)>(
            "local i = GetCastInfo() return i.castId, i.spellId, i.guid, i.castType"
        )
        .unwrap(),
        (7, 116, "0x0000000000000063".to_string(), 0),
        "castId is a counter and spellId a spell — the same upstream name for two numbers, so \
         both are asserted; guid is the cast's target in the one GUID spelling every compat verb \
         writes"
    );
    assert_eq!(
        s.eval::<(f64, f64, f64, f64)>(
            "local i = GetCastInfo() \
             return i.castStartS, i.castEndS, i.castRemainingMs, i.castDurationMs"
        )
        .unwrap(),
        (99.0, 102.0, 2000.0, 3000.0),
        "the two S columns are GetTime() seconds and the two Ms columns milliseconds, which is \
         the mixed-unit table upstream really hands back"
    );
    assert_eq!(
        s.eval::<(f64, f64)>("local i = GetCastInfo() return i.gcdEndS, i.gcdRemainingMs")
            .unwrap(),
        (100.5, 500.0)
    );
    assert_eq!(
        s.eval::<f64>("return API.GetGCDRemainingMs()").unwrap(),
        500.0,
        "the wrapper's fast path, which is what the [gcd] macro conditional divides by 1000"
    );
    assert_eq!(
        s.eval::<f64>("return API.GetCastRemainingMs()").unwrap(),
        2000.0
    );

    // A lapsed window still answers — the drain prunes it, not this verb — and the remainders
    // floor at zero rather than going negative, which a consumer comparing `> 0` depends on.
    s.set_now(103.0);
    assert_eq!(
        s.eval::<(f64, f64)>("local i = GetCastInfo() return i.castRemainingMs, i.gcdRemainingMs")
            .unwrap(),
        (0.0, 0.0)
    );
    assert_eq!(
        s.eval::<f64>("return API.GetGCDRemainingMs()").unwrap(),
        0.0
    );
}

/// A channel answers `GetCastInfo` too — `castType` 3 — where it answers
/// `C_Spell.UnitCastingInfo` not at all. The two families differ on purpose: ClassicAPI's pair is
/// disjoint by design (a channel is `UnitChannelInfo`'s), and nampower has one getter for both.
#[test]
fn a_channel_answers_get_cast_info_as_type_three() {
    let mut s = harness();
    s.set_unit_casts(vec![window(15_407, 100.0, 103.0, true)]);
    s.set_self_cast(SelfCast {
        channeling: true,
        cast_id: 2,
        cast_type: 3,
        ..Default::default()
    });
    assert_eq!(
        s.eval::<(i64, i64, f64)>(
            "local i = GetCastInfo() return i.spellId, i.castType, i.castDurationMs"
        )
        .unwrap(),
        (15_407, 3, 3000.0)
    );
    // And the ClassicAPI pair still splits them the way its own consumers assume.
    assert!(s
        .eval::<Option<String>>(r#"local n = C_Spell.UnitCastingInfo("player") return n"#)
        .unwrap()
        .is_none());
}

/// The GCD when **no** cast is running is deliberately not reported: there is no window, so
/// `GetCastInfo` is nil, so `API.IsCasting()` is false and `API.GetGCDRemainingMs` falls through
/// to its `GetSpellIdCooldown` path — whose own comment says it is the one that "works after
/// instant casts".
///
/// Pinning this because the tempting shortcut is the opposite: answer a table whenever the GCD is
/// up, so the fast path always hits. That would make `IsCasting()` true for a second and a half
/// after every instant cast, and `[casting]` is a macro conditional players gate abilities on.
#[test]
fn an_instants_gcd_alone_does_not_make_a_cast() {
    let mut s = harness();
    s.run(NAMPOWER_API).unwrap();
    s.set_self_cast(SelfCast {
        cast_id: 9,
        gcd_start: 100.0,
        gcd_end: 101.5,
        ..Default::default()
    });
    assert!(s
        .eval::<Option<mlua::Value>>("return GetCastInfo()")
        .unwrap()
        .is_none_or(|v| v.is_nil()));
    assert!(!s.eval::<bool>("return API.IsCasting()").unwrap());
    assert_eq!(
        s.eval::<f64>("return API.GetGCDRemainingMs()").unwrap(),
        0.0,
        "0 from the wrapper's own `return 0` tail, which is its signal to try the other path"
    );
}

/// The fallback arm of `API.GetCastInfo` is a second reader of `GetCurrentCastingInfo`'s returns,
/// and it reads the first one as a **spell id** (`spellId = castId`). It only runs when the native
/// verb is absent, so the test removes it — which is also the one case where `castId > 0` has to
/// mean "something is casting".
#[test]
fn the_wrappers_fallback_arm_reads_the_first_return_as_a_spell_id() {
    let mut s = harness();
    s.run(NAMPOWER_API).unwrap();
    s.run("GetCastInfo = nil").unwrap();
    s.set_self_cast(SelfCast {
        inflight_spell: FROSTBOLT,
        casting: true,
        ..Default::default()
    });
    assert_eq!(
        s.eval::<(i64, i64)>("local i = API.GetCastInfo() return i.spellId, i.castType")
            .unwrap(),
        (116, 0)
    );
    s.set_self_cast(SelfCast {
        inflight_spell: 15_407,
        channeling: true,
        ..Default::default()
    });
    assert_eq!(
        s.eval::<i64>("return API.GetCastInfo().castType").unwrap(),
        3,
        "the fallback derives type 3 from the channeling flag, which is why that column has to \
         be a 1 and not a Lua true"
    );
}
