use std::collections::HashMap;

use super::MacroShown;
use crate::script::{
    ContainerSlot, ContainerState, InvSlotView, ItemTemplateView, MerchantState, SpellBookState,
    SpellSlotView, UiScript, UnitState,
};

const POTION: u32 = 118;
const SWORD: u32 = 25;
const TRINKET: u32 = 5079;

fn link(item_id: u32, name: &str) -> Option<String> {
    Some(format!("|cffffffff|Hitem:{item_id}:0:0:0|h[{name}]|h|r"))
}

/// A VM with a two-spell book, a trinket worn in slot 13, a potion and a sword in the backpack,
/// and the stock `SlashCmdList` plumbing in miniature: a frame that runs `EXECUTE_CHAT_LINE`
/// through the table as `ChatEdit_ParseText` does, with the stock `/cast` and `/target` in it.
fn seated() -> UiScript {
    let mut s = UiScript::new().unwrap();
    s.set_spellbook(SpellBookState {
        tabs: Vec::new(),
        slots: vec![
            SpellSlotView {
                spell_id: 133,
                name: "Fireball".into(),
                rank: Some("Rank 1".into()),
                ..Default::default()
            },
            SpellSlotView {
                spell_id: 116,
                name: "Frostbolt".into(),
                rank: Some("Rank 1".into()),
                ..Default::default()
            },
        ],
    });
    s.set_item_template(
        POTION,
        ItemTemplateView {
            name: "Minor Healing Potion".into(),
            quality: 1,
            ..Default::default()
        },
    );
    s.set_item_template(
        SWORD,
        ItemTemplateView {
            name: "Worn Shortsword".into(),
            quality: 1,
            class: 2,
            inventory_type: 13,
            ..Default::default()
        },
    );
    s.set_item_template(
        TRINKET,
        ItemTemplateView {
            name: "Cold Basilisk Eye".into(),
            quality: 2,
            class: 4,
            inventory_type: 12,
            ..Default::default()
        },
    );
    let mut slots: crate::script::InventorySlots = Default::default();
    slots[13] = Some(InvSlotView {
        item_id: TRINKET,
        count: 1,
        quality: 2,
        name: Some("Cold Basilisk Eye".into()),
        link: link(TRINKET, "Cold Basilisk Eye"),
        ..Default::default()
    });
    s.set_inventory_slots(slots);
    let slot = |item_id, name| ContainerSlot {
        item_id,
        count: 1,
        link: link(item_id, name),
        ..Default::default()
    };
    s.set_container(
        0,
        Some(ContainerState {
            name: Some("Backpack".into()),
            num_slots: 16,
            slots: HashMap::from([
                (2, slot(POTION, "Minor Healing Potion")),
                (4, slot(SWORD, "Worn Shortsword")),
            ]),
        }),
    );
    s.run(
        r#"
        said = {}
        SlashCmdList = {}
        SLASH_CAST1, SLASH_CAST2, SLASH_TARGET1 = "/cast", "/spell", "/target"
        SLASH_SAY1 = "/say"
        SlashCmdList["CAST"] = function(msg) if msg ~= "" then CastSpellByName(msg) end end
        SlashCmdList["TARGET"] = function(msg) stock_target = msg end
        SlashCmdList["SAY"] = function(msg) table.insert(said, msg) end
        local f = CreateFrame("Frame")
        f:RegisterEvent("EXECUTE_CHAT_LINE")
        f:SetScript("OnEvent", function()
            local _, _, cmd, rest = string.find(arg1, "^(/%S+)%s*(.*)$")
            if not cmd then return end
            cmd = string.upper(cmd)
            for name, fn in pairs(SlashCmdList) do
                local i = 1
                while getglobal("SLASH_" .. name .. i) do
                    if string.upper(getglobal("SLASH_" .. name .. i)) == cmd then
                        fn(rest)
                        return
                    end
                    i = i + 1
                end
            end
        end)
        "#,
    )
    .unwrap();
    s.install_macro_commands().unwrap();
    assert_eq!(s.take_errors(), Vec::<String>::new());
    s
}

fn unit(name: &str) -> UnitState {
    UnitState {
        exists: true,
        has_object: true,
        name: Some(name.into()),
        guid: 0x55,
        ..Default::default()
    }
}

#[test]
fn a_clause_with_no_group_always_matches_and_groups_are_alternatives() {
    let mut s = seated();
    assert_eq!(
        s.eval::<String>(r#"return SecureCmdOptionParse("Fireball")"#)
            .unwrap(),
        "Fireball"
    );
    // No target: `[exists]` fails, so the second clause answers.
    assert_eq!(
        s.eval::<String>(r#"return SecureCmdOptionParse("[exists] Fireball; Frostbolt")"#)
            .unwrap(),
        "Frostbolt"
    );
    assert_eq!(
        s.arity(r#"SecureCmdOptionParse("[exists] Fireball")"#)
            .unwrap(),
        3,
        "value, target and unknown, all nil"
    );
    assert!(s
        .eval::<bool>(r#"return SecureCmdOptionParse("[exists] Fireball") == nil"#)
        .unwrap());
    // Two groups on one clause: either is enough. `[]` always holds.
    assert_eq!(
        s.eval::<String>(r#"return SecureCmdOptionParse("[exists][noexists] A; B")"#)
            .unwrap(),
        "A"
    );
    assert_eq!(
        s.eval::<String>(r#"return SecureCmdOptionParse("[exists][] A; B")"#)
            .unwrap(),
        "A"
    );
    // Conditions in one group must all hold.
    assert_eq!(
        s.eval::<String>(r#"return SecureCmdOptionParse("[noexists,combat] A; B")"#)
            .unwrap(),
        "B"
    );

    s.set_unit("target", Some(unit("Bob")));
    assert_eq!(
        s.eval::<String>(r#"return SecureCmdOptionParse("[exists] Fireball; Frostbolt")"#)
            .unwrap(),
        "Fireball"
    );
}

#[test]
fn a_group_names_its_unit_and_modifiers_and_buttons_are_read() {
    let mut s = seated();
    s.set_unit("player", Some(unit("Me")));
    let (value, target) = s
        .eval::<(String, String)>(r#"return SecureCmdOptionParse("[@player] Heal")"#)
        .unwrap();
    assert_eq!((value.as_str(), target.as_str()), ("Heal", "player"));
    let (value, target) = s
        .eval::<(String, String)>(r#"return SecureCmdOptionParse("[target=player,exists] Heal")"#)
        .unwrap();
    assert_eq!((value.as_str(), target.as_str()), ("Heal", "player"));
    // A unit that is not there fails a unit-only group; `@none` and `@cursor` always hold.
    assert!(s
        .eval::<bool>(r#"return SecureCmdOptionParse("[@mouseover] Heal") == nil"#)
        .unwrap());
    assert_eq!(
        s.eval::<(String, String)>(r#"return SecureCmdOptionParse("[@cursor] Blizzard")"#)
            .unwrap(),
        ("Blizzard".to_string(), "cursor".to_string())
    );
    // A word that is no unit token and no unit's name fails the group.
    assert!(s
        .eval::<bool>(r#"return SecureCmdOptionParse("[@Nobody] Heal") == nil"#)
        .unwrap());

    assert_eq!(
        s.eval::<String>(r#"return SecureCmdOptionParse("[mod:shift] A; [nomod] B; C")"#)
            .unwrap(),
        "B"
    );
    s.set_modifiers(true, false, false);
    assert_eq!(
        s.eval::<String>(r#"return SecureCmdOptionParse("[mod:ctrl/shift] A; [nomod] B; C")"#)
            .unwrap(),
        "A"
    );
    assert_eq!(
        s.eval::<String>(r#"return SecureCmdOptionParse("[mod:alt] A; [nomod] B; C")"#)
            .unwrap(),
        "C"
    );

    // No click running: the left button.
    assert_eq!(
        s.eval::<String>(r#"return SecureCmdOptionParse("[button:2] R; [btn:LeftButton] L")"#)
            .unwrap(),
        "L"
    );
    // RunMacroText's button is what a `[button]` condition reads.
    s.run(
        r#"
        SLASH_PROBE1 = "/probe"
        SlashCmdList["PROBE"] = function(msg) probed = SecureCmdOptionParse(msg) end
        RunMacroText("/probe [button:2] R; L", "RightButton")
        "#,
    )
    .unwrap();
    assert_eq!(s.eval::<String>("return probed").unwrap(), "R");
}

#[test]
fn an_unknown_condition_is_named_third_and_fails_its_group() {
    let s = seated();
    let (value, unknown) = s
        .eval::<(String, String)>(
            r#"local v, _, u = SecureCmdOptionParse("[wibble] A; B", true) return v, u"#,
        )
        .unwrap();
    assert_eq!((value.as_str(), unknown.as_str()), ("B", "wibble"));
    assert!(s
        .eval::<bool>(
            r#"local v, t, u = SecureCmdOptionParse("[flying] A; [known:Fireball] B")
               return v == "B" and t == nil and u == nil"#
        )
        .unwrap());
    assert!(s
        .eval::<bool>(
            r#"return SecureCmdOptionParse("[known:133] A; B") == "A"
                and SecureCmdOptionParse("[known:Pyroblast] A; B") == "B"
                and SecureCmdOptionParse("[spec:1] A; B") == "A"
                and SecureCmdOptionParse("[spec:2] A; B") == "B""#
        )
        .unwrap());
}

#[test]
fn a_cast_line_reads_its_conditions_and_ends_in_the_stock_cast() {
    let mut s = seated();
    s.run(r#"RunMacroText("/cast [exists] Fireball; Frostbolt")"#)
        .unwrap();
    assert_eq!(s.take_spell_casts(), vec![116]);
    s.set_unit("target", Some(unit("Bob")));
    s.run(r#"RunMacroText("/cast [exists] Fireball; Frostbolt")"#)
        .unwrap();
    assert_eq!(s.take_spell_casts(), vec![133]);
    // A number is a spell id; one the book does not hold casts nothing.
    s.run(r#"RunMacroText("/cast 116\n/cast 99999")"#).unwrap();
    assert_eq!(s.take_spell_casts(), vec![116]);
    // No clause matching casts nothing, and `#` lines never run.
    s.run(r##"RunMacroText("#showtooltip Fireball\n/cast [combat] Fireball\n/say done")"##)
        .unwrap();
    assert_eq!(s.take_spell_casts(), Vec::<u32>::new());
    assert_eq!(s.eval::<String>("return said[1]").unwrap(), "done");
    assert_eq!(s.eval::<i64>("return table.getn(said)").unwrap(), 1);
    assert_eq!(s.take_errors(), Vec::<String>::new());
}

#[test]
fn a_use_line_uses_a_bag_or_worn_slot_and_never_at_a_merchant() {
    let mut s = seated();
    s.run(r#"RunMacroText("/use Minor Healing Potion")"#)
        .unwrap();
    assert_eq!(s.take_container_uses(), vec![(0, 2)]);
    s.run(r#"RunMacroText("/use 13\n/use 0 2\n/cast item:118\n/use Cold Basilisk Eye")"#)
        .unwrap();
    assert_eq!(s.take_inventory_uses(), vec![13, 13]);
    assert_eq!(s.take_container_uses(), vec![(0, 2), (0, 2)]);

    // `/equip` wears what can be worn and leaves a potion alone.
    s.run(r#"RunMacroText("/equip Minor Healing Potion\n/equip Worn Shortsword")"#)
        .unwrap();
    assert_eq!(s.take_container_uses(), vec![(0, 4)]);

    // With a merchant window open a bag-slot use is a sale: the line does nothing.
    s.set_merchant(Some(MerchantState::default()));
    s.run(r#"RunMacroText("/use Minor Healing Potion\n/use 13\n/equip Worn Shortsword")"#)
        .unwrap();
    assert_eq!(s.take_container_uses(), Vec::<(i64, u32)>::new());
    assert_eq!(s.take_inventory_uses(), Vec::<u32>::new());
    assert_eq!(s.take_errors(), Vec::<String>::new());
}

#[test]
fn stop_macro_ends_the_running_body_and_the_runner_reports_itself() {
    let mut s = seated();
    s.run(
        r#"
        SLASH_WHO1 = "/who2"
        SlashCmdList["WHO"] = function()
            who = tostring(GetRunningMacro()) .. ":" .. tostring(GetRunningMacroButton())
        end
        C_Macro.CreateMacro("Stopper", "INV_Sword_25", "/who2\n/say one\n/stopmacro\n/say two")
        "#,
    )
    .unwrap();
    assert!(s.run_macro(1, None, Some("RightButton")));
    assert_eq!(s.eval::<String>("return who").unwrap(), "1:nil");
    assert_eq!(s.eval::<i64>("return table.getn(said)").unwrap(), 1);
    assert!(s
        .eval::<bool>("return GetRunningMacro() == nil and GetRunningMacroButton() == nil")
        .unwrap());

    // A condition that fails leaves the body running.
    s.run(r#"said = {} RunMacroText("/say one\n/stopmacro [combat]\n/say two", "Button4")"#)
        .unwrap();
    assert_eq!(s.eval::<i64>("return table.getn(said)").unwrap(), 2);
    s.run(r#"RunMacroText("/who2", "Button4")"#).unwrap();
    assert_eq!(s.eval::<String>("return who").unwrap(), "nil:Button4");

    assert!(!s.run_macro(9, None, None), "an empty slot runs nothing");
    let err = s
        .eval::<String>("local ok, e = pcall(RunMacroText, {}) return e")
        .unwrap();
    assert!(
        err.contains(r#"Usage: RunMacroText("text" [, "button"])"#),
        "{err}"
    );
    assert_eq!(s.take_errors(), Vec::<String>::new());
}

#[test]
fn a_cast_sequence_moves_on_a_reported_success_and_resets() {
    let mut s = seated();
    let press = r#"RunMacroText("/castsequence reset=target Fireball, Pyroblast, Frostbolt")"#;
    s.run(press).unwrap();
    s.run(press).unwrap();
    assert_eq!(s.take_spell_casts(), vec![133, 133], "no success, no step");
    s.fire_event(
        "UNIT_SPELLCAST_SUCCEEDED",
        vec![
            crate::script::ScriptValue::Str("player".into()),
            crate::script::ScriptValue::Nil,
            crate::script::ScriptValue::Int(133),
        ],
    );
    // The step the book does not hold is passed over.
    s.run(press).unwrap();
    assert_eq!(s.take_spell_casts(), vec![116]);
    s.fire_event("PLAYER_TARGET_CHANGED", vec![]);
    s.run(press).unwrap();
    assert_eq!(s.take_spell_casts(), vec![133]);
    assert_eq!(s.take_errors(), Vec::<String>::new());
}

#[test]
fn bracketed_target_lines_end_in_the_unit_verb_and_plain_ones_in_the_stock_handler() {
    let mut s = seated();
    s.set_unit("player", Some(unit("Me")));
    s.run(r#"RunMacroText("/target Bob")"#).unwrap();
    assert_eq!(s.eval::<String>("return stock_target").unwrap(), "Bob");
    s.run(r#"RunMacroText("/target [@player]")"#).unwrap();
    assert_eq!(s.take_selection_requests().len(), 1);
    s.run(r#"stock_target = nil RunMacroText("/target [noexists] Sue")"#)
        .unwrap();
    assert_eq!(s.eval::<String>("return stock_target").unwrap(), "Sue");
    s.set_unit("target", Some(unit("Foe")));
    s.run(r#"RunMacroText("/targetenemy 1\n/cleartarget")"#)
        .unwrap();
    assert_eq!(s.take_target_cycle_requests().len(), 1);
    assert!(s.take_target_clear());
    assert_eq!(s.take_errors(), Vec::<String>::new());
}

#[test]
fn click_presses_a_named_button_and_get_click_frame_wants_the_frame_by_that_name() {
    let mut s = seated();
    s.run(
        r#"
        local b = CreateFrame("Button", "ProbeButton", UIParent)
        b:SetScript("OnClick", function() clicked_with = arg1 end)
        NotAFrame = { GetName = function() return "Other" end }
        RunMacroText("/click ProbeButton RightButton")
        "#,
    )
    .unwrap();
    assert_eq!(
        s.eval::<String>("return clicked_with").unwrap(),
        "RightButton"
    );
    assert!(s
        .eval::<bool>(
            r#"return GetClickFrame("ProbeButton") == ProbeButton
                and GetClickFrame("NotAFrame") == nil
                and GetClickFrame("Missing") == nil
                and GetClickFrame(5) == nil"#
        )
        .unwrap());
    assert_eq!(s.take_errors(), Vec::<String>::new());
}

#[test]
fn what_a_macro_shows_follows_its_directive_then_its_action_lines() {
    let mut s = seated();
    let mut shown = |body: &str| {
        s.run(&format!(
            "if GetMacroInfo(1) then DeleteMacro(1) end C_Macro.CreateMacro('M', 'x', {body:?})"
        ))
        .unwrap();
        s.macro_shown(1)
    };
    // No directive and no action line: the engine's own reading stands.
    assert_eq!(shown("/say hi"), MacroShown::Defer);
    assert_eq!(
        shown("/script CastSpellByName(\"Fireball\")"),
        MacroShown::Defer
    );
    // A plain cast line, and one the book does not hold.
    assert_eq!(shown("/cast Fireball"), MacroShown::Spell(133));
    assert_eq!(shown("/cast Pyroblast"), MacroShown::Unresolved);
    // Conditions choose the line; none matching shows the macro itself.
    assert_eq!(
        shown("/cast [combat] Fireball\n/cast Frostbolt"),
        MacroShown::Spell(116)
    );
    assert_eq!(shown("/cast [combat] Fireball"), MacroShown::Own);
    // Reading stops at the first line with no condition.
    assert_eq!(shown("/cast\n/cast Frostbolt"), MacroShown::Own);
    // Items, worn and carried; a sequence shows its step and a random list its first entry.
    assert_eq!(shown("/use Minor Healing Potion"), MacroShown::Item(POTION));
    assert_eq!(shown("/use 13"), MacroShown::Item(TRINKET));
    assert_eq!(shown("/equip Worn Shortsword"), MacroShown::Item(SWORD));
    assert_eq!(
        shown("/castsequence reset=5 Frostbolt, Fireball"),
        MacroShown::Spell(116)
    );
    assert_eq!(
        shown("/castrandom Fireball, Frostbolt"),
        MacroShown::Spell(133)
    );
    // A directive with a value wins over the lines; without one it reads them.
    assert_eq!(
        shown("#showtooltip Frostbolt\n/cast Fireball"),
        MacroShown::Spell(116)
    );
    assert_eq!(
        shown("#showtooltip\n/cast Fireball"),
        MacroShown::Spell(133)
    );
    assert_eq!(
        shown("#show item:999\n/cast Fireball"),
        MacroShown::Item(999)
    );
    assert_eq!(shown("#show spell:12345\n/say x"), MacroShown::Spell(12345));
    assert_eq!(shown("#showtooltip none\n/cast Fireball"), MacroShown::Own);
    assert_eq!(
        shown("#showtooltip Pyroblast\n/cast Fireball"),
        MacroShown::Own
    );
    assert_eq!(
        shown("#showtooltip [combat] Fireball\n/cast Frostbolt"),
        MacroShown::Own
    );
    // A condition this client does not know leaves the button to the engine.
    assert_eq!(shown("#showtooltip [wibble] Fireball"), MacroShown::Defer);
    assert_eq!(s.macro_shown(30), MacroShown::Defer);
    assert_eq!(s.take_errors(), Vec::<String>::new());
}

#[test]
fn set_macro_spell_holds_until_the_body_changes_and_set_macro_display_until_released() {
    let mut s = seated();
    s.run(r#"C_Macro.CreateMacro("M", "x", "/say hi")"#)
        .unwrap();
    assert!(!s.take_macro_display_dirty());
    assert_eq!(
        s.eval::<Option<i64>>(r#"return SetMacroSpell(1, "Frostbolt")"#)
            .unwrap(),
        Some(1)
    );
    assert!(s.take_macro_display_dirty());
    assert!(!s.take_macro_display_dirty());
    assert_eq!(s.macro_shown(1), MacroShown::Spell(116));
    // An item that is carried answers 1, one that is not answers nil and still shows.
    assert_eq!(
        s.eval::<Option<i64>>(r#"return SetMacroItem("M", "Minor Healing Potion")"#)
            .unwrap(),
        Some(1)
    );
    assert_eq!(s.macro_shown(1), MacroShown::Item(POTION));
    assert_eq!(s.arity("SetMacroSpell(7, 'Frostbolt')").unwrap(), 0);
    assert_eq!(s.arity("SetMacroSpell(1, 'Pyroblast')").unwrap(), 1);
    assert_eq!(s.macro_shown(1), MacroShown::Unresolved);
    let err = s
        .eval::<String>("local ok, e = pcall(SetMacroSpell, 1) return e")
        .unwrap();
    assert!(
        err.contains("Usage: SetMacroSpell(macro, spell [,target])"),
        "{err}"
    );
    let err = s
        .eval::<String>("local ok, e = pcall(SetMacroItem, 1, {}) return e")
        .unwrap();
    assert!(
        err.contains("Usage: SetMacroItem(macro, item [,target])"),
        "{err}"
    );

    // An edit to the body drops the choice.
    s.run(r#"EditMacro(1, nil, nil, "/cast Fireball")"#)
        .unwrap();
    assert_eq!(s.macro_shown(1), MacroShown::Spell(133));

    // SetMacroDisplay outlives the edit, `false` shows the macro itself, nil releases.
    assert!(s
        .eval::<bool>(r#"return C_Macro.SetMacroDisplay(1, "Frostbolt")"#)
        .unwrap());
    s.run(r#"EditMacro(1, nil, nil, "/cast Fireball\n/say x")"#)
        .unwrap();
    assert_eq!(s.macro_shown(1), MacroShown::Spell(116));
    assert!(!s
        .eval::<bool>("return C_Macro.SetMacroDisplay(1, false)")
        .unwrap());
    assert_eq!(s.macro_shown(1), MacroShown::Own);
    s.run("C_Macro.SetMacroDisplay(1, nil)").unwrap();
    assert_eq!(s.macro_shown(1), MacroShown::Spell(133));
    let err = s
        .eval::<String>(
            r#"local ok, e = pcall(C_Macro.SetMacroDisplay, 1, "Fireball", "wibble") return e"#,
        )
        .unwrap();
    assert!(err.contains("Unknown unit name: wibble"), "{err}");
    assert_eq!(s.take_errors(), Vec::<String>::new());
}
