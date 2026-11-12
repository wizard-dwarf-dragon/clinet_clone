//! The `Unit*` binding tests.

use crate::script::{PartyState, PlayerRecord, UiScript, UnitState};

fn player() -> UnitState {
    UnitState {
        exists: true,
        name: Some("Benilla".into()),
        health: 72,
        max_health: 100,
        level: 12,
        power_type: 1, // rage
        power: 35,
        max_power: 100,
        dead: false,
        reaction: 0,
        race: Some("Night Elf".into()),
        race_file: Some("NightElf".into()),
        class: Some("Warrior".into()),
        class_file: Some("WARRIOR".into()),
        sex: 3, // female
        ..Default::default()
    }
}

/// `0x6e6d90`'s order: the `Usage:` check, the not-targeting no-op, the token check, the queue.
#[test]
fn spell_target_unit_checks_in_the_references_order() {
    let mut s = UiScript::new().unwrap();
    let usage = |s: &mut UiScript, call: &str| {
        let err = s.run(call).expect_err(call).to_string();
        assert!(
            err.contains(r#"Usage: SpellTargetUnit("unit")"#),
            "{call}: {err}"
        );
    };

    // Not targeting: the argument is still type-checked, then nothing, not even the token check.
    usage(&mut s, "SpellTargetUnit({})");
    usage(&mut s, "SpellTargetUnit()");
    s.run(r#"SpellTargetUnit("not-a-unit") SpellTargetUnit("player")"#)
        .expect("a bad token is no error while not targeting");
    assert!(s.take_spell_target_unit().is_empty(), "and nothing queues");

    // Targeting: an unknown token raises, a known one queues, resolved or not.
    s.set_spell_targeting(true);
    usage(&mut s, "SpellTargetUnit(nil)");
    let err = s
        .run(r#"SpellTargetUnit("not-a-unit")"#)
        .expect_err("an unknown token while targeting")
        .to_string();
    assert!(err.contains("Unknown unit name: not-a-unit"), "{err}");
    s.run(r#"SpellTargetUnit("player") SpellTargetUnit("party1")"#)
        .unwrap();
    assert_eq!(
        s.take_spell_target_unit(),
        vec!["player".to_string(), "party1".to_string()]
    );
}

#[test]
fn spell_can_target_unit_answers_per_validated_token() {
    let mut s = UiScript::new().unwrap();
    s.set_spell_targetable_units(["player", "party1"]);
    assert!(s
        .eval::<bool>(r#"return SpellCanTargetUnit("player") == true"#)
        .unwrap());
    assert!(s
        .eval::<bool>(r#"return SpellCanTargetUnit("PARTY1") == true"#)
        .unwrap());
    assert!(s
        .eval::<bool>(r#"return SpellCanTargetUnit("target") == nil"#)
        .unwrap());
}

#[test]
fn unit_reaction_reports_the_scale_value_or_nil() {
    let mut s = UiScript::new().unwrap();
    // 4 is neutral.
    s.set_unit(
        "target",
        Some(UnitState {
            exists: true,
            reaction: 4,
            ..Default::default()
        }),
    );
    assert_eq!(
        s.eval::<i64>(r#"return UnitReaction("target", "player")"#)
            .unwrap(),
        4
    );
    // 0 is unresolved, which answers nil.
    s.set_unit(
        "player",
        Some(UnitState {
            exists: true,
            reaction: 0,
            ..Default::default()
        }),
    );
    assert!(s
        .eval::<bool>(r#"return UnitReaction("player", "target") == nil"#)
        .unwrap());
}

/// A player target branches on `UnitIsEnemy` and an NPC on `UnitReaction` (2 hostile, 5
/// friendly), so a friendly player is blue, never the reaction colour.
#[test]
fn the_name_plate_faction_branch_picks_player_red_blue_over_the_reaction_swatch() {
    let mut s = UiScript::new().unwrap();
    let plate = r#"
            local u = "target"
            if UnitIsPlayer(u) then
                if UnitIsEnemy(u, "player") then return "red" else return "blue" end
            else
                return UnitReaction(u, "player") and "reaction" or "reaction-blue"
            end
        "#;
    let decide = |s: &mut UiScript| s.eval::<String>(plate).unwrap();

    s.set_unit(
        "target",
        Some(UnitState {
            exists: true,
            is_player: true,
            reaction: 5,
            ..Default::default()
        }),
    );
    assert_eq!(decide(&mut s), "blue");
    s.set_unit(
        "target",
        Some(UnitState {
            exists: true,
            is_player: true,
            reaction: 2,
            ..Default::default()
        }),
    );
    assert_eq!(decide(&mut s), "red");
    s.set_unit(
        "target",
        Some(UnitState {
            exists: true,
            is_player: false,
            reaction: 5,
            ..Default::default()
        }),
    );
    assert_eq!(decide(&mut s), "reaction");
    assert!(s
        .eval::<bool>(r#"return UnitIsPlayer("target") == nil"#)
        .unwrap());
    s.set_unit(
        "target",
        Some(UnitState {
            exists: true,
            is_player: true,
            ..Default::default()
        }),
    );
    assert_eq!(
        s.eval::<i64>(r#"return UnitIsPlayer("target")"#).unwrap(),
        1
    );
}

#[test]
fn unit_level_reads_minus_one_when_the_level_cant_be_told() {
    use crate::script::PlayerReqState;
    let mut s = UiScript::new().unwrap();
    s.set_player_req_state(PlayerReqState {
        level: 3,
        ..Default::default()
    });
    // Hostile (2) and 10 levels above the player: -1, the target frame's skull.
    s.set_unit(
        "target",
        Some(UnitState {
            exists: true,
            level: 13,
            reaction: 2,
            ..Default::default()
        }),
    );
    assert_eq!(s.eval::<i64>(r#"return UnitLevel("target")"#).unwrap(), -1);
    // 9 above: the level.
    s.set_unit(
        "target",
        Some(UnitState {
            exists: true,
            level: 12,
            reaction: 2,
            ..Default::default()
        }),
    );
    assert_eq!(s.eval::<i64>(r#"return UnitLevel("target")"#).unwrap(), 12);
    // Neutral (4) at 10 above: the level, as the gate is hostile-only.
    s.set_unit(
        "target",
        Some(UnitState {
            exists: true,
            level: 13,
            reaction: 4,
            ..Default::default()
        }),
    );
    assert_eq!(s.eval::<i64>(r#"return UnitLevel("target")"#).unwrap(), 13);
    // A world boss (rank 3) at any gap: -1.
    s.set_unit(
        "target",
        Some(UnitState {
            exists: true,
            level: 5,
            reaction: 4,
            rank: 3,
            ..Default::default()
        }),
    );
    assert_eq!(s.eval::<i64>(r#"return UnitLevel("target")"#).unwrap(), -1);
    s.set_unit(
        "target",
        Some(UnitState {
            exists: true,
            level: 60,
            reaction: 2,
            is_player: true,
            ..Default::default()
        }),
    );
    assert_eq!(s.eval::<i64>(r#"return UnitLevel("target")"#).unwrap(), 60);
    // An unstreamed level 0 answers 0, not -1: `0x517fc0` pushes the raw field.
    s.set_unit(
        "target",
        Some(UnitState {
            exists: true,
            level: 0,
            reaction: 2,
            ..Default::default()
        }),
    );
    assert_eq!(s.eval::<i64>(r#"return UnitLevel("target")"#).unwrap(), 0);
}

#[test]
fn corpse_can_attack_and_green_range_bindings() {
    use crate::script::PlayerReqState;
    let mut s = UiScript::new().unwrap();
    // `UnitIsCorpse` is an object-type check (`0x5161c0`): a dead unit is not a corpse.
    s.set_unit(
        "target",
        Some(UnitState {
            exists: true,
            dead: true,
            ..Default::default()
        }),
    );
    assert!(s
        .eval::<bool>(r#"return UnitIsCorpse("target") == nil"#)
        .unwrap());
    s.set_unit(
        "target",
        Some(UnitState {
            exists: true,
            corpse_object: true,
            ..Default::default()
        }),
    );
    assert_eq!(
        s.eval::<i64>(r#"return UnitIsCorpse("target")"#).unwrap(),
        1
    );
    // `UnitCanAttack` reads the non-player token's verdict in either argument order.
    assert!(s
        .eval::<bool>(r#"return UnitCanAttack("player", "target") == nil"#)
        .unwrap());
    s.set_unit(
        "target",
        Some(UnitState {
            exists: true,
            can_attack: true,
            ..Default::default()
        }),
    );
    assert_eq!(
        s.eval::<i64>(r#"return UnitCanAttack("player", "target")"#)
            .unwrap(),
        1
    );
    assert_eq!(
        s.eval::<i64>(r#"return UnitCanAttack("target", "player")"#)
            .unwrap(),
        1
    );
    assert!(s
        .eval::<bool>(r#"return UnitIsCorpse("target") == nil"#)
        .unwrap());
    // `GetQuestGreenRange`: the grey band for the player's level, 12 past the table.
    for (pl, want) in [(3u32, 4i64), (46, 9), (120, 12)] {
        s.set_player_req_state(PlayerReqState {
            level: pl,
            ..Default::default()
        });
        assert_eq!(
            s.eval::<i64>("return GetQuestGreenRange()").unwrap(),
            want,
            "green range at level {pl}"
        );
    }
}

#[test]
fn target_unit_queues_the_token_for_the_app_to_resolve() {
    use crate::script::SelectionRequest;
    let mut s = UiScript::new().unwrap();
    assert!(s.take_selection_requests().is_empty());
    // A nil token is not queued.
    s.eval::<()>(r#"TargetUnit("player")"#).unwrap();
    s.eval::<()>(r#"TargetUnit("target")"#).unwrap();
    s.eval::<()>(r#"TargetUnit(nil)"#).unwrap();
    assert_eq!(
        s.take_selection_requests(),
        vec![
            SelectionRequest::Unit("player".into()),
            SelectionRequest::Unit("target".into()),
        ]
    );
    assert!(s.take_selection_requests().is_empty());
}

/// `AttackTarget()` is a stock 1.12 engine global that was simply never built here. pfUI's
/// nameplate click calls it unguarded (`modules/nameplates.lua:1930`), so a nil global raised on
/// every click that targeted something hostile — 48 in one logged session.
#[test]
fn attack_target_queues_a_swing_at_whatever_is_selected() {
    use crate::script::SelectionRequest;
    let mut s = UiScript::new().unwrap();
    assert!(s.take_selection_requests().is_empty());

    // The call site's own shape: no argument, no return, and it must not raise.
    s.eval::<()>("AttackTarget()").unwrap();
    assert_eq!(
        s.take_selection_requests(),
        vec![SelectionRequest::AttackTarget],
        "it carries no token: the app swings at the selection it already has"
    );
    assert!(s.take_selection_requests().is_empty());

    // pfUI's line, transcribed, on a VM with no units: the guard answers false and nothing is
    // queued, but the *global* has to exist for the `and` to be evaluated at all.
    s.eval::<()>(r#"if UnitCanAttack("player", "target") then AttackTarget() end"#)
        .unwrap();
}

/// A nil `AssistUnit` argument is dropped like `TargetUnit`'s.
#[test]
fn the_selection_queue_carries_all_three_verbs_in_call_order() {
    use crate::script::SelectionRequest;
    let mut s = UiScript::new().unwrap();
    s.eval::<()>(r#"TargetUnit("party1")"#).unwrap();
    s.eval::<()>(r#"AssistUnit("target")"#).unwrap();
    s.eval::<()>(r#"AssistUnit(nil)"#).unwrap();
    s.eval::<()>("TargetLastEnemy()").unwrap();
    assert_eq!(
        s.take_selection_requests(),
        vec![
            SelectionRequest::Unit("party1".into()),
            SelectionRequest::Assist("target".into()),
            SelectionRequest::LastEnemy,
        ]
    );
    assert!(s.take_selection_requests().is_empty());
}

/// The reverse flag as `0x6f1c10` reads it: absent, nil and 0 are forward, 1 and `true` reverse
/// (`Bindings.xml:458`).
#[test]
fn target_nearest_friend_queues_its_reverse_flag() {
    use crate::script::{TargetCycle, TargetCycleSide};
    let mut s = UiScript::new().unwrap();
    assert!(s.take_target_cycle_requests().is_empty());
    s.eval::<()>("TargetNearestFriend()").unwrap();
    s.eval::<()>("TargetNearestFriend(1)").unwrap();
    s.eval::<()>("TargetNearestFriend(true)").unwrap();
    s.eval::<()>("TargetNearestFriend(0)").unwrap();
    s.eval::<()>("TargetNearestFriend(nil)").unwrap();
    let reverse: Vec<bool> = s
        .take_target_cycle_requests()
        .into_iter()
        .map(|c: TargetCycle| {
            assert_eq!(c.side, TargetCycleSide::Friend);
            c.reverse
        })
        .collect();
    assert_eq!(reverse, vec![false, true, true, false, false]);
    assert!(s.take_target_cycle_requests().is_empty());
}

/// Every `TargetNearest*` shim is a global that queues its own filter on the one cycle queue, in
/// call order, and queues nothing on the selection queue (which is where an attack would ride).
#[test]
fn every_target_nearest_verb_queues_its_own_side_in_call_order() {
    use crate::script::TargetCycleSide as S;
    let mut s = UiScript::new().unwrap();
    s.run(
        "TargetNearestEnemy() TargetNearestEnemy(1) TargetNearestPartyMember() \
         TargetNearestRaidMember(true) TargetNearest() TargetNearestEnemyPlayer() \
         TargetNearestFriendPlayer(1)",
    )
    .unwrap();
    let got: Vec<(S, bool)> = s
        .take_target_cycle_requests()
        .into_iter()
        .map(|c| (c.side, c.reverse))
        .collect();
    assert_eq!(
        got,
        vec![
            (S::Enemy, false),
            (S::Enemy, true),
            (S::PartyMember, false),
            (S::RaidMember, true),
            (S::Any, false),
            (S::EnemyPlayer, false),
            (S::FriendPlayer, true),
        ]
    );
    assert!(s.take_selection_requests().is_empty());
    assert_eq!(
        s.eval::<i64>("return select('#', TargetNearestEnemy())")
            .unwrap(),
        0
    );
}

#[test]
fn set_unit_is_read_by_the_bindings() {
    let mut s = UiScript::new().unwrap();
    s.set_unit("player", Some(player()));

    assert_eq!(s.eval::<i64>(r#"return UnitExists("player")"#).unwrap(), 1);
    assert_eq!(
        s.eval::<String>(r#"return UnitName("player")"#).unwrap(),
        "Benilla"
    );
    assert_eq!(s.eval::<i64>(r#"return UnitHealth("player")"#).unwrap(), 72);
    assert_eq!(
        s.eval::<i64>(r#"return UnitHealthMax("player")"#).unwrap(),
        100
    );
    assert_eq!(s.eval::<i64>(r#"return UnitLevel("player")"#).unwrap(), 12);
    assert!(s
        .eval::<bool>(r#"return UnitIsDead("player") == nil"#)
        .unwrap());
}

#[test]
fn absent_token_reports_not_existing_with_zero_numbers() {
    let s = UiScript::new().unwrap();
    assert!(s
        .eval::<bool>(r#"return UnitExists("target") == nil"#)
        .unwrap());
    assert_eq!(s.eval::<i64>(r#"return UnitHealth("target")"#).unwrap(), 0);
    assert_eq!(
        s.eval::<i64>(r#"return UnitHealthMax("target")"#).unwrap(),
        0
    );
    assert_eq!(s.eval::<i64>(r#"return UnitLevel("target")"#).unwrap(), 0);
    assert!(s
        .eval::<bool>(r#"return UnitName("target") == nil"#)
        .unwrap());
    assert!(s
        .eval::<bool>(r#"return UnitIsDead("target") == nil"#)
        .unwrap());
}

#[test]
fn a_dead_unit_reports_dead_and_zero_health() {
    let mut s = UiScript::new().unwrap();
    s.set_unit(
        "target",
        Some(UnitState {
            exists: true,
            name: None,
            health: 0,
            max_health: 3200,
            level: 30,
            dead: true,
            ..Default::default()
        }),
    );
    assert_eq!(s.eval::<i64>(r#"return UnitExists("target")"#).unwrap(), 1);
    assert_eq!(s.eval::<i64>(r#"return UnitIsDead("target")"#).unwrap(), 1);
    assert_eq!(s.eval::<i64>(r#"return UnitHealth("target")"#).unwrap(), 0);
    // A resolved unit with no name yet reads `UNKNOWNOBJECT`, never nil; a bare VM has no
    // GlobalStrings, so this is the literal fallback.
    assert_eq!(
        s.eval::<String>(r#"return UnitName("target")"#).unwrap(),
        "Unknown Being"
    );
}

/// `UnitName` (`0x517020`) is nil only for a zero guid or an empty `"player"` record, else a
/// string: the name, or `UNKNOWNOBJECT` while it is in flight (`0x609324`). `PetStable.lua:129`
/// concatenates it on `UNIT_PET`, before a called pet's name arrives.
#[test]
fn unitname_reads_unknownobject_for_a_resolved_unit_whose_name_is_in_flight() {
    let mut s = UiScript::new().unwrap();
    let pending = UnitState {
        exists: true,
        has_object: true,
        name: None,
        level: 58,
        guid: 0xF140_0000_0000_0001,
        ..Default::default()
    };
    s.set_unit("pet", Some(pending.clone()));

    // No GlobalStrings: the literal fallback (`0x860fa4`).
    assert_eq!(
        s.eval::<String>(r#"return UnitName("pet")"#).unwrap(),
        "Unknown Being"
    );
    s.run(r#"UNKNOWNOBJECT = "Unknown""#).unwrap();
    assert_eq!(
        s.eval::<String>(r#"return UnitName("pet")"#).unwrap(),
        "Unknown"
    );
    // An empty global is the same miss as an absent one.
    s.run(r#"UNKNOWNOBJECT = """#).unwrap();
    assert_eq!(
        s.eval::<String>(r#"return UnitName("pet")"#).unwrap(),
        "Unknown Being"
    );
    // Two returns, the realm nil.
    assert_eq!(
        s.eval::<i64>(r#"local t = {UnitName("pet")}; return table.getn(t)"#)
            .unwrap(),
        1,
        "a trailing nil is not counted by getn"
    );
    assert!(s
        .eval::<bool>(r#"local _, realm = UnitName("pet"); return realm == nil"#)
        .unwrap());

    let mut named = pending.clone();
    named.name = Some("Snarl".into());
    s.set_unit("pet", Some(named));
    assert_eq!(
        s.eval::<String>(r#"return UnitName("pet")"#).unwrap(),
        "Snarl"
    );

    // `"player"` reads the record, never the snapshot: an empty record is nil.
    s.set_unit("player", Some(pending));
    assert!(s
        .eval::<bool>(r#"return UnitName("player") == nil"#)
        .unwrap());
    assert!(s
        .eval::<bool>(r#"return UnitName("PLAYER") == nil"#)
        .unwrap());

    // A token that resolves nothing is guid 0: nil.
    assert!(s
        .eval::<bool>(r#"return UnitName("target") == nil"#)
        .unwrap());
}

#[test]
fn power_bindings_read_the_active_type() {
    let mut s = UiScript::new().unwrap();
    s.set_unit("player", Some(player())); // rage 35/100
                                          // One value: `0x517940` pushes a number, never a string.
    assert_eq!(
        s.eval::<i64>(r#"return UnitPowerType("player")"#).unwrap(),
        1
    );
    assert_eq!(s.eval::<i64>(r#"return UnitMana("player")"#).unwrap(), 35);
    assert_eq!(
        s.eval::<i64>(r#"return UnitManaMax("player")"#).unwrap(),
        100
    );
    // `UnitMana` reports the active power, here rage, as `UnitFrame.lua:218` reads it for every
    // type.
    //
    // `UnitPower`/`UnitPowerMax` are **not** 1.12 verbs, and this used to assert they were nil.
    // They now exist, deliberately: ClassicAPI defines them, this build sets `CLASSIC_API_VERSION`,
    // and an addon on this server sees them on a real install — see
    // `compat/classic_api/unit_extra.rs` and `docs/ADDON_COMPAT.md`. Unlike `string.gmatch` (a
    // Lua-version probe `lua50.rs` keeps nil on purpose), these are unambiguously part of
    // ClassicAPI's documented surface, so claiming ClassicAPI while withholding them would be the
    // inconsistent position.
    //
    // What is pinned instead is the property that actually matters here: the new verb must agree
    // with the stock one it shadows, so `UnitMana` stays the source of truth rather than drifting
    // from a parallel implementation of the same read.
    assert_eq!(
        s.eval::<(i64, i64)>(
            r#"return UnitPower("player") - UnitMana("player"),
                      UnitPowerMax("player") - UnitManaMax("player")"#
        )
        .unwrap(),
        (0, 0),
        "the ClassicAPI pair must answer exactly what the stock pair does for the active slot"
    );
    // An absent unit is the number 0, never nil: `UnitFrame.lua:122` indexes `ManaBarColor` by it.
    assert_eq!(
        s.eval::<i64>(r#"return UnitPowerType("target")"#).unwrap(),
        0
    );
}

#[test]
fn get_money_reads_the_pushed_purse() {
    let mut s = UiScript::new().unwrap();
    assert_eq!(s.eval::<i64>("return GetMoney()").unwrap(), 0);
    s.set_money(123_456);
    assert_eq!(s.eval::<i64>("return GetMoney()").unwrap(), 123_456);
}

#[test]
fn unit_xp_reads_the_player_globals_only_for_the_player_token() {
    let mut s = UiScript::new().unwrap();
    assert_eq!(s.eval::<i64>(r#"return UnitXP("player")"#).unwrap(), 0);
    assert_eq!(s.eval::<i64>(r#"return UnitXPMax("player")"#).unwrap(), 0);
    s.set_player_xp(4200, 6000);
    assert_eq!(s.eval::<i64>(r#"return UnitXP("player")"#).unwrap(), 4200);
    assert_eq!(
        s.eval::<i64>(r#"return UnitXPMax("player")"#).unwrap(),
        6000
    );
    assert_eq!(s.eval::<i64>(r#"return UnitXP("target")"#).unwrap(), 0);
    assert_eq!(s.eval::<i64>(r#"return UnitXPMax("target")"#).unwrap(), 0);
}

#[test]
fn set_unit_none_removes_the_token() {
    let mut s = UiScript::new().unwrap();
    s.set_unit("player", Some(player()));
    assert_eq!(s.eval::<i64>(r#"return UnitExists("player")"#).unwrap(), 1);
    s.set_unit("player", None);
    assert!(s
        .eval::<bool>(r#"return UnitExists("player") == nil"#)
        .unwrap());
    assert_eq!(s.eval::<i64>(r#"return UnitHealth("player")"#).unwrap(), 0);
}

#[test]
fn party_frame_predicates_report_1_or_nil() {
    let mut s = UiScript::new().unwrap();
    s.set_unit(
        "party1",
        Some(UnitState {
            exists: true,
            is_connected: true,
            is_afk: true,
            is_dnd: false,
            pvp: true,
            is_pvp_ffa: false,
            ..Default::default()
        }),
    );
    assert_eq!(
        s.eval::<i64>(r#"return UnitIsConnected("party1")"#)
            .unwrap(),
        1
    );
    assert!(s
        .eval::<bool>(r#"return UnitIsAFK("party1") == true"#)
        .unwrap());
    assert!(s
        .eval::<bool>(r#"return UnitIsDND("party1") == false"#)
        .unwrap());
    assert_eq!(s.eval::<i64>(r#"return UnitIsPVP("party1")"#).unwrap(), 1);
    assert!(s
        .eval::<bool>(r#"return UnitIsPVPFreeForAll("party1") == nil"#)
        .unwrap());

    s.set_unit(
        "party1",
        Some(UnitState {
            exists: true,
            is_connected: false,
            is_afk: false,
            is_dnd: true,
            pvp: false,
            is_pvp_ffa: true,
            ..Default::default()
        }),
    );
    assert!(s
        .eval::<bool>(r#"return UnitIsConnected("party1") == nil"#)
        .unwrap());
    assert!(s
        .eval::<bool>(r#"return UnitIsAFK("party1") == false"#)
        .unwrap());
    assert!(s
        .eval::<bool>(r#"return UnitIsDND("party1") == true and UnitIsDND("raid39") == false"#)
        .unwrap());
    assert_eq!(
        s.eval::<(i64, String)>(r#"return UnitPowerType("party1")"#)
            .unwrap(),
        (0, "MANA".to_string())
    );
    assert!(s
        .eval::<bool>(r#"return UnitIsPVP("party1") == nil"#)
        .unwrap());
    assert_eq!(
        s.eval::<i64>(r#"return UnitIsPVPFreeForAll("party1")"#)
            .unwrap(),
        1
    );

    assert!(s
        .eval::<bool>(r#"return UnitIsConnected("party2") == nil"#)
        .unwrap());
}

#[test]
fn unit_race_class_sex_report_the_snapshot_or_the_absent_shape() {
    let mut s = UiScript::new().unwrap();
    s.set_unit("player", Some(player()));
    assert_eq!(
        s.eval::<(String, String)>(r#"return UnitRace("player")"#)
            .unwrap(),
        ("Night Elf".into(), "NightElf".into())
    );
    assert_eq!(
        s.eval::<(String, String)>(r#"return UnitClass("player")"#)
            .unwrap(),
        ("Warrior".into(), "WARRIOR".into())
    );
    assert_eq!(s.eval::<i64>(r#"return UnitSex("player")"#).unwrap(), 3);
    // An absent token: `nil, nil` for the pairs, but `UnitSex` answers the number 2 (`0x517f9f`).
    assert!(s
        .eval::<bool>(r#"local a, b = UnitRace("target") return a == nil and b == nil"#)
        .unwrap());
    assert!(s
        .eval::<bool>(r#"local a, b = UnitClass("target") return a == nil and b == nil"#)
        .unwrap());
    assert_eq!(s.eval::<i64>(r#"return UnitSex("target")"#).unwrap(), 2);
    s.set_unit(
        "target",
        Some(UnitState {
            exists: true,
            ..Default::default()
        }),
    );
    assert!(s
        .eval::<bool>(r#"local a, b = UnitRace("target") return a == nil and b == nil"#)
        .unwrap());
    // An unstreamed sex byte reads 2 too.
    assert_eq!(s.eval::<i64>(r#"return UnitSex("target")"#).unwrap(), 2);
}

/// `UnitFactionGroup` answers (English, localized), or `nil, nil` for a unit with no side.
#[test]
fn faction_group_pair_and_the_pvp_toggle() {
    let mut s = UiScript::new().unwrap();
    s.set_unit(
        "target",
        Some(UnitState {
            exists: true,
            faction_group: Some("Horde".into()),
            ..Default::default()
        }),
    );
    let (english, localized) = s
        .eval::<(String, String)>(r#"return UnitFactionGroup("target")"#)
        .unwrap();
    // With no localized name fed, the second return falls back to the English one, not nil.
    assert_eq!((english.as_str(), localized.as_str()), ("Horde", "Horde"));

    // A deDE-shaped client: the halves are `InternalName` and `Name0`, and stock builds texture
    // paths from the English first (`TargetFrame.lua:198`, `BattlefieldFrame.lua:195`).
    s.set_unit(
        "target",
        Some(UnitState {
            exists: true,
            faction_group: Some("Horde".into()),
            faction_group_localized: Some("Horde-Allianz".into()),
            ..Default::default()
        }),
    );
    let (english, localized) = s
        .eval::<(String, String)>(r#"return UnitFactionGroup("target")"#)
        .unwrap();
    assert_eq!(
        (english.as_str(), localized.as_str()),
        ("Horde", "Horde-Allianz"),
        "the FIRST return is the English InternalName — a texture path is built from it"
    );

    s.set_unit(
        "target",
        Some(UnitState {
            exists: true,
            faction_group: None,
            ..Default::default()
        }),
    );
    assert!(s
        .eval::<bool>(r#"local a, b = UnitFactionGroup("target") return a == nil and b == nil"#)
        .unwrap());
    // An absent unit, a recognised token naming nothing, answers the same.
    assert!(s
        .eval::<bool>(r#"local a = UnitFactionGroup("party4") return a == nil"#)
        .unwrap());

    assert_eq!(s.take_pvp_toggles(), 0, "nothing queued yet");
    s.run("TogglePVP() TogglePVP()").unwrap();
    assert_eq!(
        s.take_pvp_toggles(),
        2,
        "one send per call, never collapsed"
    );
    assert_eq!(s.take_pvp_toggles(), 0, "the drain empties the queue");
}

/// The word table at `0x850424` by gated rank answers a string for every input: an absent token
/// reads index 0, "normal", never nil.
#[test]
fn unit_classification_reads_the_five_word_table() {
    let mut s = UiScript::new().unwrap();

    for (rank, word) in [
        (0, "normal"),
        (1, "elite"),
        (2, "rareelite"),
        (3, "worldboss"),
        (4, "rare"),
    ] {
        s.set_unit(
            "target",
            Some(UnitState {
                exists: true,
                rank,
                ..UnitState::default()
            }),
        );
        assert_eq!(
            s.eval::<String>(r#"return UnitClassification("target")"#)
                .unwrap(),
            word,
            "rank {rank}"
        );
    }

    s.set_unit("target", None);
    assert_eq!(
        s.eval::<String>(r#"return UnitClassification("target")"#)
            .unwrap(),
        "normal",
        "an absent unit is normal, not nil"
    );
    assert_eq!(
        s.eval::<String>(r#"return UnitClassification()"#).unwrap(),
        "normal",
        "a missing token is normal, not nil"
    );
}

// ── `UnitAffectingCombat` and `TargetByName` ────────────────────────────────────────────────────

/// Not in combat and no such unit share one nil arm: `0x517e48` and `0x517e5c` both jump to
/// `0x517e73`.
#[test]
fn unit_affecting_combat_is_one_or_nil_and_hides_the_missing_unit() {
    let mut s = UiScript::new().unwrap();
    let mut hot = player();
    hot.in_combat = true;
    s.set_unit("player", Some(hot));
    s.set_unit("target", Some(player())); // exists, peaceful

    assert_eq!(
        s.eval::<i64>(r#"return UnitAffectingCombat("player")"#)
            .unwrap(),
        1,
        "the number 1, never a boolean"
    );
    assert!(s
        .eval::<bool>(r#"return UnitAffectingCombat("target") == nil"#)
        .unwrap());
    assert!(
        s.eval::<bool>(r#"return UnitAffectingCombat("party3") == nil"#)
            .unwrap(),
        "an unresolvable token is the SAME nil a peaceful unit gives"
    );
    // A number passes the gate (`0x6f3510`) as the token "5", which matches no prefix and raises.
    assert!(
        s.run("UnitAffectingCombat(5)").is_err(),
        "a number is coerced to a token that matches nothing, so it raises"
    );
}

/// The usage raise is `luaL_error` (`0x6f4940`), which does not return.
#[test]
fn unit_affecting_combat_raises_on_a_bad_argument() {
    let s = UiScript::new().unwrap();
    for call in ["UnitAffectingCombat()", "UnitAffectingCombat({})"] {
        let err = s
            .eval::<mlua::Value>(&format!("return {call}"))
            .unwrap_err();
        assert!(
            format!("{err}").contains(r#"Usage: UnitAffectingCombat("unit")"#),
            "{call} must raise the usage line, got {err}"
        );
    }
}

/// `exactMatch`, which the slash command cannot pass, turns off the resolver's
/// longest-common-prefix tier.
#[test]
fn target_by_name_queues_the_name_and_the_exact_flag() {
    let mut s = UiScript::new().unwrap();
    assert!(s.take_target_by_name_requests().is_empty());

    s.run(r#"TargetByName("Rag")"#).unwrap();
    s.run(r#"TargetByName("Ragnaros", 1)"#).unwrap();
    s.run(r#"TargetByName("Ragnaros", 0)"#).unwrap();
    s.run(r#"TargetByName("Ragnaros", true)"#).unwrap();
    s.run("TargetByName(5)").unwrap(); // a number stringifies, as `0x6f3690` does
    assert_eq!(
        s.take_target_by_name_requests(),
        vec![
            ("Rag".to_string(), false),
            ("Ragnaros".to_string(), true),
            ("Ragnaros".to_string(), false),
            ("Ragnaros".to_string(), true),
            ("5".to_string(), false),
        ]
    );
    assert!(s.take_target_by_name_requests().is_empty());

    // A missing name raises: the gate call at `0x489d69` fails to `0x489de1`.
    let err = s.eval::<mlua::Value>("return TargetByName()").unwrap_err();
    assert!(
        format!("{err}").contains(r#"Usage: TargetByName("name")"#),
        "got {err}"
    );
}

/// `0x516cf0` tests `UNIT_FIELD_CHARMEDBY` (fields 10-11) non-zero, not a `UNIT_FIELD_FLAGS` bit.
#[test]
fn unit_is_charmed_answers_one_or_nil_and_only_for_the_charmed_side() {
    let mut s = UiScript::new().unwrap();
    s.set_unit("player", Some(player()));
    let mut mc = player();
    mc.charmed = true;
    s.set_unit("target", Some(mc));

    assert_eq!(
        s.eval::<i64>(r#"return UnitIsCharmed("target")"#).unwrap(),
        1
    );
    assert_eq!(
        s.eval::<String>(r#"return type(UnitIsCharmed("target"))"#)
            .unwrap(),
        "number",
        "the reference pushes a number, not a boolean"
    );
    assert_eq!(
        s.arity(r#"UnitIsCharmed("target")"#).unwrap(),
        1,
        "exactly one value on the hit path"
    );

    for token in ["player", "party1"] {
        assert!(
            s.eval::<Option<i64>>(&format!(r#"return UnitIsCharmed("{token}")"#))
                .unwrap()
                .is_none(),
            "{token} is not charmed, so the answer is nil"
        );
        assert_eq!(
            s.eval::<String>(&format!(r#"return type(UnitIsCharmed("{token}"))"#))
                .unwrap(),
            "nil",
            "…nil rather than false or 0"
        );
    }

    assert!(
        s.eval::<Option<i64>>(r#"return UnitIsCharmed("player")"#)
            .unwrap()
            .is_none(),
        "a charmER is not charmed; UNIT_FIELD_CHARM is never read by this binding"
    );
}

/// `0x516d40` tests `UNIT_FLAG_PLUS_MOB` (`0x40`) and never the rank getter (`0x605620`). The
/// server sets the bit from the rank, so the two part only while the creature record is missing.
#[test]
fn unit_is_plus_mob_reads_the_flag_bit_and_not_the_rank() {
    let with = |flags: u32, rank: u32| UnitState {
        exists: true,
        has_object: true,
        flags,
        rank,
        ..Default::default()
    };
    let mut s = UiScript::new().unwrap();
    s.set_unit("player", Some(player()));

    // The server sets the bit on `!IsPet() && rank > 0` (`Creature.h:186`), so rare carries it.
    for (rank, word) in [
        (1u32, "elite"),
        (2, "rareelite"),
        (3, "worldboss"),
        (4, "rare"),
    ] {
        s.set_unit("target", Some(with(0x40, rank)));
        assert_eq!(
            s.eval::<i64>(r#"return UnitIsPlusMob("target")"#).unwrap(),
            1,
            "a {word} carries UNIT_FLAG_PLUS_MOB, so the answer is the number 1"
        );
    }
    s.set_unit("target", Some(with(0, 0)));
    assert!(
        s.eval::<Option<i64>>(r#"return UnitIsPlusMob("target")"#)
            .unwrap()
            .is_none(),
        "a normal mob answers nil"
    );

    // The flag without a rank: a creature whose cache record has not arrived.
    s.set_unit("target", Some(with(0x40, 0)));
    assert_eq!(
        s.eval::<i64>(r#"return UnitIsPlusMob("target")"#).unwrap(),
        1,
        "the bit alone decides — no creature-cache rank is consulted"
    );
    // A rank without the flag: a pet, which the server excludes.
    s.set_unit("target", Some(with(0x8, 2)));
    assert!(
        s.eval::<Option<i64>>(r#"return UnitIsPlusMob("target")"#)
            .unwrap()
            .is_none(),
        "no bit, no plus mob — a neighbouring flag (player-controlled) must not read as one"
    );

    // One of the 13 with no `lua_isstring` gate: nil is quiet, and an unrecognised token raises
    // through the resolver (`0x515940`).
    assert!(s.run("UnitIsPlusMob()").is_ok(), "nil token stays quiet");
    assert!(
        s.run("UnitIsPlusMob(nil)").is_ok(),
        "…and so does an explicit nil"
    );
    assert!(
        s.eval::<Option<i64>>(r#"return UnitIsPlusMob("party5")"#)
            .unwrap()
            .is_none(),
        "recognised but naming nothing — nil, not a raise"
    );
    let err = s.run(r#"UnitIsPlusMob("bogus")"#).unwrap_err().to_string();
    assert!(
        err.contains("Unknown unit name: bogus"),
        "an unrecognised token raises the resolver's own text: {err}"
    );
}

/// The resolver (`0x515970`) compares every literal with `_strnicmp`, folding ASCII case.
#[test]
fn a_unit_token_resolves_whatever_its_case() {
    let mut s = UiScript::new().unwrap();
    s.set_unit("player", Some(player()));
    let mut tgt = player();
    tgt.name = Some("Hogger".into());
    s.set_unit("target", Some(tgt));

    for spelling in ["player", "Player", "PLAYER", "PlAyEr"] {
        assert_eq!(
            s.eval::<String>(&format!(r#"return UnitName("{spelling}")"#))
                .unwrap(),
            "Benilla",
            "UnitName(\"{spelling}\") must resolve"
        );
        assert_eq!(
            s.eval::<i64>(&format!(r#"return UnitLevel("{spelling}")"#))
                .unwrap(),
            12
        );
        assert_eq!(
            s.eval::<i64>(&format!(r#"return UnitExists("{spelling}")"#))
                .unwrap(),
            1
        );
    }
    for spelling in ["target", "Target", "TARGET"] {
        assert_eq!(
            s.eval::<String>(&format!(r#"return UnitName("{spelling}")"#))
                .unwrap(),
            "Hogger"
        );
    }

    // `pick_unit_token`'s own `"player"` test folds too, or `"Player"` would read as the other
    // unit.
    assert!(
        s.eval::<bool>(
            r#"return UnitIsEnemy("Player", "target") == UnitIsEnemy("player", "target")"#
        )
        .unwrap(),
        "the directional pick folds case too"
    );

    for spelling in ["Party1", "PARTY1", "raid9", "MouseOver"] {
        assert!(
            !s.eval::<bool>(&format!(r#"return UnitExists("{spelling}")"#))
                .unwrap(),
            "{spelling} was never seated"
        );
    }
}

/// A `"Target"` push must not create an entry shadowing `"target"`.
#[test]
fn seating_a_token_folds_its_key_too() {
    let mut s = UiScript::new().unwrap();
    let mut a = player();
    a.name = Some("First".into());
    s.set_unit("Target", Some(a));
    assert_eq!(
        s.eval::<String>(r#"return UnitName("target")"#).unwrap(),
        "First",
        "a token seated as \"Target\" is readable as \"target\""
    );

    s.set_unit("TARGET", None);
    assert!(
        s.eval::<bool>(r#"return UnitExists("target") == nil"#)
            .unwrap(),
        "removal folds too — no shadowed entry survives"
    );
}

/// `0x515970` ends its nine compares in `luaL_error(L, "Unknown unit name: %s")`.
#[test]
fn an_unrecognised_unit_token_raises_and_a_recognised_empty_one_does_not() {
    let mut s = UiScript::new().unwrap();
    s.set_unit("player", Some(player()));

    for bogus in ["bogus", "boss1", "arena1"] {
        let err = s
            .run(&format!(r#"UnitName("{bogus}")"#))
            .expect_err(&format!("{bogus} must raise"))
            .to_string();
        assert!(
            err.contains(&format!("Unknown unit name: {bogus}")),
            "the raise carries the client's own text and the offending token: {err}"
        );
    }
    // `npc` is the one full-string compare, so a suffix on it matches nothing.
    assert!(s.run(r#"UnitName("npctarget")"#).is_err());
    assert!(s.run(r#"UnitName("NPC")"#).is_ok());

    // `focus`/`focustarget` are NOT in the reference's compare table — 1.12 raises on both, and
    // this test used to pin that. They are recognised here because ClassicAPI's `Focus` namespace
    // is reimplemented natively and always on (`compat/classic_api/focus.rs`,
    // `docs/ADDON_COMPAT.md`), which is what `classic_api_token_recognised` widens the check by;
    // with no focus set they answer nil, like every other recognised-and-unseated token.
    for absent in [
        "party5",
        "raid17",
        "pet",
        "mouseover",
        "partypet2",
        "raidpet3",
        "focus",
        "focustarget",
        // Same widening, same file: the modern `nameplateN` family and the `target` that composes
        // off it. Recognised so pfUI's aggro scan can walk past them; naming a unit would need a
        // per-plate feed that does not exist (`docs/ADDON_COMPAT.md`).
        "nameplate1",
        "nameplate1target",
        "nameplate40target",
    ] {
        assert!(
            s.eval::<Option<String>>(&format!(r#"return UnitName("{absent}")"#))
                .unwrap()
                .is_none(),
            "{absent} is recognised and absent — nil, not a raise"
        );
    }
    // A recognised prefix with a suffix is quiet too: the compares stop at either NUL.
    for junk in ["playerfoo", "raidx", "petx", "targetish"] {
        assert!(
            s.eval::<Option<String>>(&format!(r#"return UnitName("{junk}")"#))
                .unwrap()
                .is_none(),
            "{junk} matches a PREFIX, so it is a quiet nil — not a raise. This is the leg an \
             implementation that raises on \"did not resolve\" gets wrong."
        );
    }
    // Quiet nil: the empty string passes the `lua_isstring` gate and stops at the resolver's
    // empty guard.
    assert!(s.run(r#"UnitName("")"#).is_ok());

    // An absent or nil argument raises `Usage: UnitName("unit")` (`0x850ee0`) from `UnitName`'s
    // own gate (`0x517048`).
    assert!(s.run("UnitName()").is_err(), "absent argument raises");
    assert!(s.run("UnitName(nil)").is_err(), "nil argument raises");
    // A number passes the gate as "5" and raises the resolver's message instead.
    assert!(
        s.run("UnitName(5)").is_err(),
        "a number reaches the resolver"
    );

    // Three of the 13 with no gate, where nil is quiet.
    for quiet in ["UnitExists", "UnitIsVisible", "UnitClassification"] {
        assert!(
            s.run(&format!("{quiet}()")).is_ok(),
            "{quiet} is one of the 13 with no gate — nil must stay quiet"
        );
    }

    // A two-unit call checks both tokens.
    assert!(s.run(r#"UnitIsUnit("player", "bogus")"#).is_err());
    assert!(s.run(r#"UnitIsUnit("bogus", "player")"#).is_err());
    assert!(s.run(r#"UnitIsUnit("player", "party3")"#).is_ok());
}

/// The resolver compares bytes with an ASCII fold, so a non-ASCII token matches no prefix and
/// raises, where slicing it as a `str` would panic mid-character.
#[test]
fn a_multibyte_unit_token_raises_rather_than_panicking() {
    let mut s = UiScript::new().unwrap();
    s.set_unit("player", Some(player()));

    // Each puts a multibyte character across a prefix length: 3, 4, 5 or 6 bytes.
    for token in ["pé", "раid", "playér", "targét", "мышь", "日本語のトークン"] {
        let err = s
            .run(&format!(r#"UnitName("{token}")"#))
            .expect_err("a non-ASCII token matches no prefix, so it raises")
            .to_string();
        assert!(
            err.contains("Unknown unit name"),
            "it must RAISE, not panic and not answer: {err}"
        );
    }
    assert!(s
        .eval::<Option<String>>(r#"return UnitName("playerfoo")"#)
        .unwrap()
        .is_none());
    assert_eq!(
        s.eval::<String>(r#"return UnitName("player")"#).unwrap(),
        "Benilla"
    );
}

/// `0x516030` tests only that the client holds the object, so an out-of-range party member exists
/// but is not visible.
#[test]
fn unit_is_visible_is_object_presence_not_existence() {
    let mut s = UiScript::new().unwrap();

    s.set_unit(
        "party1",
        Some(UnitState {
            exists: true,
            has_object: true,
            ..Default::default()
        }),
    );
    assert_eq!(
        s.eval::<i64>(r#"return UnitIsVisible("party1")"#).unwrap(),
        1,
        "a held object is visible — and the return is the NUMBER 1, never a boolean"
    );

    // Out of range: the roster has the member, the object manager does not.
    s.set_unit(
        "party1",
        Some(UnitState {
            exists: true,
            has_object: false,
            ..Default::default()
        }),
    );
    assert_eq!(
        s.eval::<Option<i64>>(r#"return UnitIsVisible("party1")"#)
            .unwrap(),
        None,
        "no object -> nil, even though the token still exists"
    );
    assert_eq!(
        s.eval::<i64>(r#"return UnitExists("party1")"#).unwrap(),
        1,
        "...and UnitExists must NOT have moved with it — the roster fallback is the difference"
    );

    // pfUI's portrait test (`api/unitframes.lua:1873`).
    assert!(
        s.eval::<bool>(
            r#"return (not UnitIsVisible("party1") or not UnitIsConnected("party1")) and true or false"#
        )
        .unwrap(),
        "the portrait branch fires for an out-of-range member"
    );

    assert_eq!(
        s.eval::<Option<i64>>(r#"return UnitIsVisible("party4")"#)
            .unwrap(),
        None
    );
}

/// `0x519c90` and `0x519d00` test `UNIT_DYNAMIC_FLAGS` bits `0x4` and `0x8` behind object
/// presence, and unlike `UnitIsVisible` both raise `Usage:` on a bad argument.
#[test]
fn the_tapped_pair_is_two_masks_of_one_field_and_raises_on_a_bad_argument() {
    let mut s = UiScript::new().unwrap();
    let set = |s: &mut UiScript, tapped, by_player| {
        s.set_unit(
            "target",
            Some(UnitState {
                exists: true,
                has_object: true,
                tapped,
                tapped_by_player: by_player,
                ..Default::default()
            }),
        );
    };

    set(&mut s, false, false);
    assert_eq!(
        s.eval::<Option<i64>>(r#"return UnitIsTapped("target")"#)
            .unwrap(),
        None
    );

    // Tapped by someone else: the grey bar (pfUI `api/unitframes.lua:2012`).
    set(&mut s, true, false);
    assert_eq!(
        s.eval::<i64>(r#"return UnitIsTapped("target")"#).unwrap(),
        1,
        "the return is the NUMBER 1, never a boolean"
    );
    assert_eq!(
        s.eval::<Option<i64>>(r#"return UnitIsTappedByPlayer("target")"#)
            .unwrap(),
        None
    );
    assert!(
        s.eval::<bool>(
            r#"return (UnitIsTapped("target") and not UnitIsTappedByPlayer("target")) and true or false"#
        )
        .unwrap(),
        "someone else's kill — the conjunction addons actually draw"
    );

    set(&mut s, true, true);
    assert!(
        !s.eval::<bool>(
            r#"return (UnitIsTapped("target") and not UnitIsTappedByPlayer("target")) and true or false"#
        )
        .unwrap(),
        "my own tap is not greyed"
    );

    // No object with the bit set, which the feed never builds: it sets `tapped` only from a live
    // descriptor, so the binding reads the field as given.
    s.set_unit(
        "target",
        Some(UnitState {
            exists: true,
            has_object: false,
            tapped: true,
            tapped_by_player: false,
            ..Default::default()
        }),
    );
    assert_eq!(
        s.eval::<i64>(r#"return UnitIsTapped("target")"#).unwrap(),
        1,
        "the binding reads the field it is given; the conjunct is enforced at the FEED, and this \
         assertion records which of the two owns it"
    );

    // Shape A, nil included: `check_unit_token` lets nil through, so the gate is the binding's.
    for bad in ["{}", "true", "nil", "", "function() end"] {
        assert!(
            s.run(&format!("UnitIsTapped({bad})")).is_err(),
            "UnitIsTapped({bad}) must raise — shape A, not the neighbour's shape C"
        );
        assert!(
            s.run(&format!("UnitIsTappedByPlayer({bad})")).is_err(),
            "UnitIsTappedByPlayer({bad}) must raise too — the pair shares its gate"
        );
    }
}

/// `0x516210`: the player object's `PLAYER_FLAGS & 0x1`, or the resolved guid is the group
/// leader's; each leg is asserted with the other dead.
#[test]
fn unit_is_party_leader_ors_two_legs_and_answers_one_when_solo() {
    let mut s = UiScript::new().unwrap();
    const ME: u64 = 0x1111;
    const THEM: u64 = 0x2222;

    // Leg 1 alone: the flag, as on a stranger who leads their own party.
    s.set_party(PartyState {
        leader_guid: 0x9999,
        own_guid: 0,
        ..Default::default()
    });
    s.set_unit(
        "target",
        Some(UnitState {
            exists: true,
            has_object: true,
            guid: THEM,
            group_leader: true,
            ..Default::default()
        }),
    );
    assert_eq!(
        s.eval::<i64>(r#"return UnitIsPartyLeader("target")"#)
            .unwrap(),
        1,
        "the server's PLAYER_FLAGS bit answers on its own"
    );

    // Leg 2 alone: an out-of-range member, with no object to read, whose guid is our leader.
    s.set_party(PartyState {
        leader_guid: THEM,
        own_guid: 0,
        ..Default::default()
    });
    s.set_unit(
        "party1",
        Some(UnitState {
            exists: true,
            has_object: false,
            guid: THEM,
            group_leader: false,
            ..Default::default()
        }),
    );
    assert_eq!(
        s.eval::<i64>(r#"return UnitIsPartyLeader("party1")"#)
            .unwrap(),
        1,
        "the GUID compare answers where there is no descriptor to read a flag from"
    );

    s.set_unit(
        "party2",
        Some(UnitState {
            exists: true,
            has_object: true,
            guid: ME,
            group_leader: false,
            ..Default::default()
        }),
    );
    assert_eq!(
        s.eval::<Option<i64>>(r#"return UnitIsPartyLeader("party2")"#)
            .unwrap(),
        None
    );

    // No zero guard: solo, the cached leader is 0 and an unresolved token is 0, so the answer is
    // 1; `IsPartyLeader` (`0x4e9130`) guards a zero leader, `0x516210` does not.
    s.set_party(PartyState::default());
    assert_eq!(
        s.eval::<i64>("return UnitIsPartyLeader(nil)").unwrap(),
        1,
        "solo + unresolvable token: 0 == 0, and the reference answers 1"
    );
    assert_eq!(
        s.eval::<i64>(r#"return UnitIsPartyLeader("target")"#)
            .unwrap(),
        1,
        "...and so does a token with no snapshot, by the same route"
    );

    assert!(s.run(r#"UnitIsPartyLeader("notatoken")"#).is_err());
}

/// Stock calls it unconditionally (`PaperDollFrame.lua:429`, `PaperDollFrame.lua:580`), so the
/// global must exist for every class.
#[test]
fn unit_has_relic_slot_answers_one_or_nil() {
    let mut s = UiScript::new().unwrap();

    let mut druid = player();
    druid.class = Some("Druid".into());
    druid.class_file = Some("DRUID".into());
    druid.has_relic_slot = true;
    s.set_unit("player", Some(druid));

    let mut warrior = player();
    warrior.has_relic_slot = false;
    s.set_unit("target", Some(warrior));

    // The true leg is the number 1 (`0x519ec8`).
    assert_eq!(
        s.eval::<String>(r#"return tostring(UnitHasRelicSlot("player"))"#)
            .unwrap(),
        "1"
    );
    assert_eq!(
        s.eval::<String>(r#"return type(UnitHasRelicSlot("player"))"#)
            .unwrap(),
        "number"
    );
    // The false leg is nil, never false (`0x519edb`).
    assert_eq!(
        s.eval::<String>(r#"return type(UnitHasRelicSlot("target"))"#)
            .unwrap(),
        "nil"
    );
    // No `"player"` fast path: `InspectPaperDollFrame.lua:123` passes the inspected unit.
    assert_eq!(
        s.eval::<String>(r#"return type(UnitHasRelicSlot("party1"))"#)
            .unwrap(),
        "nil"
    );
    assert_eq!(
        s.eval::<String>("return type(UnitHasRelicSlot)").unwrap(),
        "function"
    );
}

/// `CanAssist` (`0x6066f0`) is three terms, not one, and the two that are not the reaction are the
/// ones a reaction-only stand-in would get wrong: an unselectable unit and a friendly creature that
/// carries neither the player-controlled nor the PvP bit are both refused, which is why a priest
/// cannot heal a quest giver. pfUI's nameplate module reads this as "skip the combat tint", so a
/// wrong 1 silently blanks the tint on every hostile plate.
#[test]
fn unit_can_assist_needs_a_friendly_reaction_and_a_player_controlled_or_pvp_flagged_unit() {
    let friendly = |extra: fn(&mut UnitState)| {
        let mut u = UnitState {
            exists: true,
            reaction: 5,
            player_controlled: true,
            ..Default::default()
        };
        extra(&mut u);
        u
    };
    let cases: [(&str, UnitState, bool); 6] = [
        ("a friendly player-controlled unit", friendly(|_| {}), true),
        (
            "a friendly unit that is PvP-flagged but not player-controlled",
            friendly(|u| {
                u.player_controlled = false;
                u.pvp = true;
            }),
            true,
        ),
        (
            "a friendly creature with neither bit",
            friendly(|u| u.player_controlled = false),
            false,
        ),
        ("a hostile player", friendly(|u| u.reaction = 2), false),
        (
            "a neutral unit, which is reaction 4 and so below the cut",
            friendly(|u| u.reaction = 4),
            false,
        ),
        (
            "a friendly unit carrying UNIT_FLAG_NOT_SELECTABLE",
            friendly(|u| u.flags = 1 << 25),
            false,
        ),
    ];

    for (what, state, assistable) in cases {
        let mut s = UiScript::new().unwrap();
        s.set_unit("player", Some(player()));
        s.set_unit("target", Some(state));
        assert_eq!(
            s.eval::<Option<i64>>(r#"return UnitCanAssist("player", "target")"#)
                .unwrap(),
            assistable.then_some(1),
            "{what}"
        );
    }
}

/// `0x6061e0` answers 5 for a unit toward itself, so `CanAssist(P, P)` is true — but every feed
/// site holds the reaction *toward* the player, leaving the player's own snapshot at 0. The guid
/// compare is what keeps that one call shape from answering nil.
#[test]
fn unit_can_assist_answers_one_for_the_player_themselves_despite_an_unfed_reaction() {
    let mut s = UiScript::new().unwrap();
    s.set_unit(
        "player",
        Some(UnitState {
            guid: 0x1234,
            reaction: 0,
            player_controlled: true,
            ..player()
        }),
    );
    assert_eq!(
        s.eval::<Option<i64>>(r#"return UnitCanAssist("player", "player")"#)
            .unwrap(),
        Some(1),
        "the player can assist themselves"
    );
}

/// Each of these carries two `lua_isstring` gates in the table at `0x850438`, so either argument
/// nil raises.
#[test]
fn a_two_token_predicate_raises_on_either_nil_argument() {
    let mut s = UiScript::new().unwrap();
    s.set_unit("player", Some(player()));
    s.set_unit("target", Some(player()));

    for verb in [
        "UnitIsUnit",
        "UnitIsEnemy",
        "UnitIsFriend",
        "UnitCanCooperate",
        "UnitCanAssist",
        "UnitCanAttack",
        "UnitReaction",
    ] {
        assert!(
            s.run(&format!(r#"{verb}("player", "target")"#)).is_ok(),
            "{verb} with both tokens is fine"
        );
        assert!(
            s.run(&format!(r#"{verb}("player")"#)).is_err(),
            "{verb} with the SECOND argument absent must raise"
        );
        assert!(
            s.run(&format!(r#"{verb}(nil, "target")"#)).is_err(),
            "{verb} with the FIRST argument nil must raise"
        );
        assert!(s.run(&format!("{verb}()")).is_err(), "{verb} with neither");
    }

    // `GetRaidTargetIndex` takes a token and is gated.
    assert!(s.run(r#"GetRaidTargetIndex("player")"#).is_ok());
    assert!(s.run("GetRaidTargetIndex()").is_err());

    // These take no argument and have no gate; `GetTimeToWellRested` is a stub in the reference
    // that always pushes nil.
    for none in [
        "GetQuestGreenRange",
        "GetRestState",
        "GetXPExhaustion",
        "GetTimeToWellRested",
        "GetBillingTimeRested",
    ] {
        assert!(s.run(&format!("{none}()")).is_ok(), "{none} takes no token");
    }
}

// ── The predicates' return shape ────────────────────────────────────────────────────────────────

/// The reference pushes the number 1 (`lua_pushnumber`, `0x6f3810`) or nil (`0x6f37f0`), and no
/// unit binding calls `lua_pushboolean` (`0x6f39f0`). mlua reads 1 as `true`, so only `type`,
/// `== 1` and `== nil` tell the shapes apart.
#[test]
fn every_unit_predicate_is_one_or_nil_and_never_a_boolean() {
    // (binding, the call, a UnitState that makes it true)
    let table: Vec<(&str, &str, UnitState)> = vec![
        (
            "UnitExists",
            r#"UnitExists("target")"#,
            UnitState {
                exists: true,
                ..Default::default()
            },
        ),
        (
            "UnitIsVisible",
            r#"UnitIsVisible("target")"#,
            UnitState {
                exists: true,
                has_object: true,
                ..Default::default()
            },
        ),
        (
            "UnitIsDead",
            r#"UnitIsDead("target")"#,
            UnitState {
                exists: true,
                dead: true,
                ..Default::default()
            },
        ),
        (
            "UnitIsGhost",
            r#"UnitIsGhost("target")"#,
            UnitState {
                exists: true,
                ghost: true,
                ..Default::default()
            },
        ),
        (
            "UnitIsDeadOrGhost",
            r#"UnitIsDeadOrGhost("target")"#,
            UnitState {
                exists: true,
                dead: true,
                ..Default::default()
            },
        ),
        (
            "UnitIsCorpse",
            r#"UnitIsCorpse("target")"#,
            UnitState {
                exists: true,
                corpse_object: true,
                ..Default::default()
            },
        ),
        (
            "UnitIsPlayer",
            r#"UnitIsPlayer("target")"#,
            UnitState {
                exists: true,
                is_player: true,
                ..Default::default()
            },
        ),
        (
            "UnitPlayerControlled",
            r#"UnitPlayerControlled("target")"#,
            UnitState {
                exists: true,
                player_controlled: true,
                ..Default::default()
            },
        ),
        (
            "UnitIsPlusMob",
            r#"UnitIsPlusMob("target")"#,
            UnitState {
                exists: true,
                flags: 0x40,
                ..Default::default()
            },
        ),
        (
            "UnitIsCharmed",
            r#"UnitIsCharmed("target")"#,
            UnitState {
                exists: true,
                charmed: true,
                ..Default::default()
            },
        ),
        (
            "UnitIsTapped",
            r#"UnitIsTapped("target")"#,
            UnitState {
                exists: true,
                tapped: true,
                ..Default::default()
            },
        ),
        (
            "UnitIsTappedByPlayer",
            r#"UnitIsTappedByPlayer("target")"#,
            UnitState {
                exists: true,
                tapped_by_player: true,
                ..Default::default()
            },
        ),
        (
            "UnitAffectingCombat",
            r#"UnitAffectingCombat("target")"#,
            UnitState {
                exists: true,
                in_combat: true,
                ..Default::default()
            },
        ),
        (
            "UnitIsConnected",
            r#"UnitIsConnected("target")"#,
            UnitState {
                exists: true,
                is_connected: true,
                ..Default::default()
            },
        ),
        (
            "UnitIsPVP",
            r#"UnitIsPVP("target")"#,
            UnitState {
                exists: true,
                pvp: true,
                ..Default::default()
            },
        ),
        (
            "UnitIsPVPFreeForAll",
            r#"UnitIsPVPFreeForAll("target")"#,
            UnitState {
                exists: true,
                is_pvp_ffa: true,
                ..Default::default()
            },
        ),
        (
            "UnitHasRelicSlot",
            r#"UnitHasRelicSlot("target")"#,
            UnitState {
                exists: true,
                has_relic_slot: true,
                ..Default::default()
            },
        ),
        (
            "UnitCanAttack",
            r#"UnitCanAttack("player", "target")"#,
            UnitState {
                exists: true,
                can_attack: true,
                ..Default::default()
            },
        ),
        (
            "UnitIsEnemy",
            r#"UnitIsEnemy("player", "target")"#,
            UnitState {
                exists: true,
                reaction: 1,
                ..Default::default()
            },
        ),
        (
            "UnitIsFriend",
            r#"UnitIsFriend("player", "target")"#,
            UnitState {
                exists: true,
                reaction: 5,
                ..Default::default()
            },
        ),
        (
            "UnitCanCooperate",
            r#"UnitCanCooperate("player", "target")"#,
            UnitState {
                exists: true,
                is_player: true,
                reaction: 5,
                ..Default::default()
            },
        ),
        (
            "UnitCanAssist",
            r#"UnitCanAssist("player", "target")"#,
            UnitState {
                exists: true,
                reaction: 5,
                player_controlled: true,
                ..Default::default()
            },
        ),
        (
            "UnitIsUnit",
            r#"UnitIsUnit("target", "target")"#,
            UnitState {
                exists: true,
                guid: 42,
                ..Default::default()
            },
        ),
    ];

    for (name, call, live) in table {
        let mut s = UiScript::new().unwrap();
        s.set_unit("player", Some(player()));
        s.set_unit("target", Some(live));

        assert_eq!(
            s.eval::<String>(&format!("return type({call})")).unwrap(),
            "number",
            "{name} pushes a boolean where the reference pushes tag 3 (lua_pushnumber)"
        );
        assert_eq!(
            s.eval::<i64>(&format!("return {call}")).unwrap(),
            1,
            "{name}'s true leg is the number 1"
        );
        assert!(
            s.eval::<bool>(&format!("return {call} == 1")).unwrap(),
            "{name}: the corpus idiom `== 1` must match on the true leg"
        );
        assert!(
            !s.eval::<bool>(&format!("return {call} == true")).unwrap(),
            "{name}: `== true` must NEVER match — the reference cannot push tag 1"
        );
        assert_eq!(
            s.arity(call).unwrap(),
            1,
            "{name} returns exactly one value on the true leg"
        );

        // The false leg: nil, one value. Clearing the token also covers the absent-unit arm.
        let mut s = UiScript::new().unwrap();
        s.set_unit("player", Some(player()));
        s.set_unit("target", None);

        assert!(
            s.eval::<bool>(&format!("return {call} == nil")).unwrap(),
            "{name}'s false leg is nil — a boolean `false` is not nil, and a caller comparing \
             against nil would read the opposite of the truth"
        );
        assert!(
            !s.eval::<bool>(&format!("return {call} == false")).unwrap(),
            "{name}: `== false` must never match"
        );
        assert_eq!(
            s.arity(call).unwrap(),
            1,
            "{name} returns exactly one value on the false leg too — nil, never zero values"
        );
    }
}

/// SuperWoW: `UnitExists`'s second return round-trips as a unit id, `"<token>owner"` resolves
/// the owner, and `"markN"` the unit holding that raid-target icon (`Model::unit`).
#[test]
fn superwow_guid_owner_and_mark_tokens_resolve() {
    let mut s = UiScript::new().unwrap();
    s.set_unit("player", Some(player()));
    s.set_unit(
        "target",
        Some(UnitState {
            exists: true,
            guid: 42,
            name: Some("Totem".into()),
            owner: 7,
            raid_target: 3,
            ..Default::default()
        }),
    );
    s.set_unit(
        "party1",
        Some(UnitState {
            exists: true,
            guid: 7,
            name: Some("Shaman".into()),
            ..Default::default()
        }),
    );

    let guid = s
        .eval::<String>(r#"local _, guid = UnitExists("target") return guid"#)
        .unwrap();
    assert_eq!(
        guid,
        super::guid_token(42),
        "`0x` + 16 uppercase digits, guid_token's shape — the form the realm's own client writes \
         and addons test for with `sub(guid, 1, 2) == \"0x\"`"
    );
    assert_eq!(
        s.eval::<String>(&format!(r#"return UnitName("{guid}")"#))
            .unwrap(),
        "Totem",
        "the returned guid resolves back to the same unit by UnitName"
    );
    assert_eq!(
        s.eval::<i64>(&format!(r#"return UnitExists("{guid}")"#))
            .unwrap(),
        1,
        "and by UnitExists"
    );

    assert_eq!(
        s.eval::<String>(r#"return UnitName("targetowner")"#)
            .unwrap(),
        "Shaman",
        "targetowner is the totem's owner, found by guid among the other live tokens"
    );

    assert_eq!(
        s.eval::<String>(r#"return UnitName("mark3")"#).unwrap(),
        "Totem",
        "mark3 is whichever live token carries that raid-target icon"
    );
    assert_eq!(
        s.eval::<Option<String>>(r#"return UnitName("mark4")"#)
            .unwrap(),
        None,
        "no live token carries mark4"
    );
}

/// The addon idiom: under a boolean, neither `== 1` nor `== nil` would ever be true.
#[test]
fn the_equals_one_idiom_branches_correctly_on_a_live_and_a_dead_token() {
    let mut s = UiScript::new().unwrap();
    s.set_unit("player", Some(player()));
    s.set_unit("target", Some(player()));

    assert_eq!(
        s.eval::<String>(
            r#"if UnitExists("target") == 1 then return "live" else return "dead" end"#
        )
        .unwrap(),
        "live"
    );

    s.set_unit("target", None);
    assert_eq!(
        s.eval::<String>(
            r#"if UnitExists("target") == 1 then return "live" else return "dead" end"#
        )
        .unwrap(),
        "dead"
    );
    assert_eq!(
        s.eval::<String>(
            r#"if UnitExists("target") == nil then return "gone" else return "here" end"#
        )
        .unwrap(),
        "gone",
        "the `== nil` half — the comparison a boolean INVERTS"
    );
}

/// `UnitOnTaxi` (`0x517a40`), registered with the taxi module's ride flag, has the family's shape
/// and raises `Usage:` from its gate (`0x517a48`).
#[test]
fn unit_on_taxi_is_one_or_nil_and_raises_the_reference_usage() {
    let mut s = UiScript::new().unwrap();
    s.set_unit("player", Some(player()));

    assert!(s
        .eval::<bool>(r#"return UnitOnTaxi("player") == nil"#)
        .unwrap());
    s.set_on_taxi(true);
    assert_eq!(
        s.eval::<String>(r#"return type(UnitOnTaxi("player"))"#)
            .unwrap(),
        "number"
    );
    assert_eq!(s.eval::<i64>(r#"return UnitOnTaxi("player")"#).unwrap(), 1);
    assert!(!s
        .eval::<bool>(r#"return UnitOnTaxi("player") == true"#)
        .unwrap());
    // Only the player's ride is tracked: any other token is nil.
    assert!(s
        .eval::<bool>(r#"return UnitOnTaxi("target") == nil"#)
        .unwrap());

    let err = s.eval::<mlua::Value>("return UnitOnTaxi()").unwrap_err();
    assert!(
        err.to_string().contains(r#"Usage: UnitOnTaxi("unit")"#),
        "the gate's own message, not mlua's type error: {err}"
    );
}

/// The reference's `"player"` arm reads the record (`0x51708c` reads `0xc27d88`), never the
/// snapshot, so a nameless player push cannot blank the name.
#[test]
fn the_player_record_outlives_every_snapshot() {
    let mut s = UiScript::new().unwrap();

    // Before Enter World the record is empty: nil.
    assert!(s
        .eval::<bool>(r#"return UnitName("player") == nil"#)
        .unwrap());

    // Enter World seeds it from the character row, before any addon file runs.
    s.set_player_record(PlayerRecord {
        name: "Nelprifour".into(),
        race: Some(("Night Elf".into(), "NightElf".into())),
        class: Some(("Priest".into(), "PRIEST".into())),
        sex: 2,
    });
    assert_eq!(
        s.eval::<String>(r#"return UnitName("player")"#).unwrap(),
        "Nelprifour",
        "the buffer answers with no player snapshot at all — the reference runs addon OnUpdate \
         for many frames with no local player object and this verb still answers"
    );

    // The descriptor has landed, but the name cache missed our own guid.
    let nameless = UnitState {
        exists: true,
        has_object: true,
        name: None,
        level: 5,
        ..Default::default()
    };
    s.set_unit("player", Some(nameless));
    assert_eq!(
        s.eval::<String>(r#"return UnitName("player")"#).unwrap(),
        "Nelprifour",
        "a nameless snapshot must not reach this verb — that push is the reported bug"
    );
    assert_eq!(
        s.eval::<String>(r#"return UnitRace("player")"#).unwrap(),
        "Night Elf",
        "the same holds for the other three fields of the record"
    );
    assert_eq!(
        s.eval::<String>(r#"local _, t = UnitClass("player"); return t"#)
            .unwrap(),
        "PRIEST",
        "UnitClass's second return is the UPPERCASE token"
    );
    assert_eq!(s.eval::<i64>(r#"return UnitSex("player")"#).unwrap(), 2);
    // `UnitLevel` reads the snapshot: the record's level accessor (`0x5abe00`) has no caller.
    assert_eq!(s.eval::<i64>(r#"return UnitLevel("player")"#).unwrap(), 5);

    // Removing the token, as at logout, keeps the record.
    s.set_unit("player", None);
    assert_eq!(
        s.eval::<String>(r#"return UnitName("player")"#).unwrap(),
        "Nelprifour"
    );
    assert!(
        s.eval::<bool>(r#"return UnitExists("player") == nil"#)
            .unwrap(),
        "the name and the unit are different questions — which is exactly what the buffer buys"
    );

    // An empty seed is refused: nothing empties the reference's record.
    s.set_player_record(PlayerRecord::default());
    assert_eq!(
        s.eval::<String>(r#"return UnitName("player")"#).unwrap(),
        "Nelprifour"
    );
    assert_eq!(
        s.eval::<String>(r#"return UnitRace("player")"#).unwrap(),
        "Night Elf"
    );

    // A named push updates the record, so a push never leaves the two disagreeing.
    let mut other = player();
    other.name = Some("Onewarrior".into());
    s.set_unit("player", Some(other));
    assert_eq!(
        s.eval::<String>(r#"return UnitName("player")"#).unwrap(),
        "Onewarrior"
    );
    assert_eq!(
        s.eval::<String>(r#"local _, t = UnitClass("player"); return t"#)
            .unwrap(),
        "WARRIOR",
        "a push that carries the field updates it; one that does not leaves it standing"
    );
    assert_eq!(
        s.eval::<i64>(r#"return UnitSex("player")"#).unwrap(),
        3,
        "player() is female — the record follows the push"
    );

    // Two returns, the realm nil.
    assert_eq!(
        s.eval::<i64>(r#"local t = {UnitName("player")}; return table.getn(t)"#)
            .unwrap(),
        1
    );
    // The record path folds case too.
    assert_eq!(
        s.eval::<String>(r#"return UnitName("PLAYER")"#).unwrap(),
        "Onewarrior"
    );
}

/// An all-zero record, which a bare VM here can reach: `UnitName` nil (`0x517095`), `UnitRace` and
/// `UnitClass` `nil, nil` as race and class 0 have no row, and `UnitSex` 2, as `0x517ef9` indexes
/// its table (`0x808be4`) unchecked.
#[test]
fn an_unseeded_player_record_answers_the_references_four_ways() {
    let s = UiScript::new().unwrap();
    assert!(s
        .eval::<bool>(r#"return UnitName("player") == nil"#)
        .unwrap());
    assert!(s
        .eval::<bool>(r#"return UnitRace("player") == nil"#)
        .unwrap());
    assert!(s
        .eval::<bool>(r#"local _, t = UnitRace("player"); return t == nil"#)
        .unwrap());
    assert!(s
        .eval::<bool>(r#"return UnitClass("player") == nil"#)
        .unwrap());
    assert!(s
        .eval::<bool>(r#"local _, t = UnitClass("player"); return t == nil"#)
        .unwrap());
    assert_eq!(
        s.eval::<i64>(r#"return UnitSex("player")"#).unwrap(),
        2,
        "the one of the four with no bounds check — an all-zero record reads male, not nil"
    );
    // The record arm needs the whole token: `"playerfoo"` goes to the resolver.
    assert!(s
        .eval::<bool>(r#"return UnitName("playerfoo") == nil"#)
        .unwrap());
    assert_eq!(
        s.eval::<i64>(r#"return UnitSex("playerfoo")"#).unwrap(),
        2,
        "…which for UnitSex is the same 2, by the binding's own unresolved-token default"
    );
}

/// pfUI's aggro scanner (`api/unitframes.lua:178-194`) walks its whole `pfValidUnits` table, which
/// `env/tables.lua:48-49` fills with `nameplate1..40` and each one's `target`, calling `UnitExists`
/// on every entry. A raise does not merely skip the plate tokens — it longjmps out of the whole
/// scan, so the party and raid tokens *after* the first plate token in `pairs` order never get
/// looked at either. That is what the 206 `Unknown unit name: nameplate1target` lines in a real
/// session cost, and it is the property this pins: the loop completes.
#[test]
fn pfuis_aggro_scan_walks_past_the_nameplate_tokens_to_reach_the_raid_ones() {
    let mut s = UiScript::new().unwrap();
    s.set_unit("player", Some(player()));
    let seen: i64 = s
        .eval(
            r#"
            local valid = { "player", "target", "party1" }
            for i = 1, 40 do
                table.insert(valid, "nameplate" .. i)
                table.insert(valid, "nameplate" .. i .. "target")
            end
            table.insert(valid, "raid1")
            local exists = 0
            for i = 1, table.getn(valid) do
                local u = valid[i]
                if UnitExists(u) then exists = exists + 1 end
                if UnitExists(u .. "target") then exists = exists + 1 end
            end
            return exists
            "#,
        )
        .expect("the scan must complete rather than raise");
    assert_eq!(
        seen, 1,
        "only the seated `player` exists; the point is that the walk reached `raid1` at all"
    );
}

/// The GUID token's exact spelling, against the three independent sources that fix it — the
/// realm's own formatter, and two of grom's addons reading the other end.
///
/// Literal rather than round-tripped through [`super::guid_token`], which would assert nothing: a
/// round trip held while this client wrote sixteen lowercase digits and no prefix, and every addon
/// that tests `sub(guid, 1, 2) == "0x"` read those as unit *names*.
#[test]
fn a_guid_token_is_0x_and_sixteen_upper_case_digits() {
    assert_eq!(
        super::guid_token(0xF130_0000_04D2_0007),
        "0xF130000004D20007"
    );
    assert_eq!(super::guid_token(42), "0x000000000000002A");
    assert_eq!(super::guid_token(0).len(), 18);

    // Accepted back with the prefix, without it, and in either case: nothing is gained by
    // refusing a spelling, and the realm's own parser (`0xd06650`) takes upper case only.
    for token in [
        "0xF130000004D20007",
        "0XF130000004D20007",
        "F130000004D20007",
        "f130000004d20007",
    ] {
        assert_eq!(
            super::token_guid(token),
            Some(0xF130_0000_04D2_0007),
            "{token}"
        );
    }
    // And a real token name is still never a GUID.
    for name in ["player", "target", "party1", "nameplate1", "", "0x", "0xZZ"] {
        assert_eq!(super::token_guid(name), None, "{name}");
    }
}

/// A short GUID: `0x` and fewer than sixteen digits, the leading zeros left off — ClassicAPI's
/// eight-digit low dword and SuperWoW's `0x0ABC` alike. The prefix is what makes it a GUID: hex
/// letters alone are a word.
#[test]
fn a_short_guid_needs_its_prefix_and_no_stock_token_reads_as_one() {
    assert_eq!(super::token_guid("0x00000777"), Some(0x777));
    assert_eq!(super::token_guid("0X3B9ADAA7"), Some(0x3B9A_DAA7));
    assert_eq!(super::token_guid("0x0ABC"), Some(0xABC));
    assert_eq!(super::token_guid("0x0000077"), Some(0x77));
    assert_eq!(super::token_guid("0x000007777"), Some(0x7777));
    for word in [
        "deadbeef",
        "00000777",
        "0ABC",
        "0x00000000000000001",
        "player",
        "target",
        "pet",
        "party1",
        "raid1",
        "mouseover",
        "targettarget",
        "mark1",
        "playerowner",
    ] {
        assert_eq!(super::token_guid(word), None, "{word}");
    }

    // Through the resolver: the stock tokens and SuperWoW's still name their own slots, a GUID of
    // either width finds the unit that carries it, and a short GUID nobody carries is an empty
    // unit rather than an unknown name.
    let mut s = UiScript::new().unwrap();
    let tokens = [
        "player",
        "target",
        "pet",
        "party1",
        "raid1",
        "mouseover",
        "targettarget",
    ];
    for (i, token) in tokens.iter().enumerate() {
        s.set_unit(
            token,
            Some(UnitState {
                exists: true,
                guid: 0x100 + i as u64,
                name: Some(format!("unit-{token}")),
                raid_target: if *token == "raid1" { 1 } else { 0 },
                ..Default::default()
            }),
        );
    }
    for token in tokens {
        assert_eq!(
            s.eval::<String>(&format!(r#"return UnitName("{token}")"#))
                .unwrap(),
            format!("unit-{token}"),
            "{token}"
        );
    }
    assert_eq!(
        s.eval::<String>(r#"return UnitName("mark1")"#).unwrap(),
        "unit-raid1"
    );
    for guid in ["0x0000000000000103", "0x00000103", "0000000000000103"] {
        assert_eq!(
            s.eval::<String>(&format!(r#"return UnitName("{guid}")"#))
                .unwrap(),
            "unit-party1",
            "{guid}"
        );
    }
    assert!(s
        .eval::<bool>(r#"return UnitExists("0x00000005") == nil"#)
        .unwrap());
    assert!(s.run(r#"UnitExists("00000103")"#).is_err());
}

/// `UnitGUID` raises on a string that is no unit token, as every other unit verb does, and
/// answers nil for a token naming nobody.
#[test]
fn unit_guid_raises_on_a_word_that_is_no_token() {
    let s = UiScript::new().unwrap();
    let err = s.run(r#"UnitGUID("garbage")"#).unwrap_err().to_string();
    assert!(err.contains("Unknown unit name: garbage"), "{err}");
    assert!(s
        .eval::<bool>(r#"return UnitGUID("party4") == nil and UnitGUID() == nil"#)
        .unwrap());
}

/// SuperWoW's druid pair: the player's own unit, when a druid, answers its mana pool behind the
/// active power. Any other class, and any other unit, keeps the single stock value.
#[test]
fn unit_mana_appends_a_druids_own_mana_pool() {
    let mut s = UiScript::new().unwrap();
    let cat = UnitState {
        exists: true,
        guid: 7,
        class_file: Some("DRUID".into()),
        power_type: 3,
        power: 60,
        max_power: 100,
        powers: [1200, 0, 0, 60, 0],
        max_powers: [2000, 0, 0, 100, 0],
        ..Default::default()
    };
    s.set_unit("player", Some(cat.clone()));
    assert_eq!(
        s.eval::<(i64, i64, i64, i64)>(
            r#"local a, b = UnitMana("player") local c, d = UnitManaMax("player")
               return a, b, c, d"#
        )
        .unwrap(),
        (60, 1200, 100, 2000)
    );
    // Another druid is not the player's own unit.
    s.set_unit(
        "target",
        Some(UnitState {
            guid: 8,
            ..cat.clone()
        }),
    );
    assert_eq!(s.arity(r#"UnitMana("target")"#).unwrap(), 1);
    assert_eq!(s.arity(r#"UnitManaMax("target")"#).unwrap(), 1);
    // The player targeting itself is.
    s.set_unit("target", Some(cat.clone()));
    assert_eq!(s.arity(r#"UnitMana("target")"#).unwrap(), 2);
    s.set_unit(
        "player",
        Some(UnitState {
            class_file: Some("ROGUE".into()),
            ..cat
        }),
    );
    assert_eq!(s.arity(r#"UnitMana("player")"#).unwrap(), 1);
    assert_eq!(s.arity(r#"UnitManaMax("player")"#).unwrap(), 1);
}
