//! ClassicAPI's `C_CreatureInfo`. 1.12 exposes none of this to Lua: a race's name reaches the UI
//! only through `UnitRace` on a live unit, and a creature's entry id not at all.
//!
//! Scope is the four functions the installed addons call, verified by grep rather than guessed:
//! `GetRaceInfo` and `GetFactionInfo` (pfUI builds its localized race table from them at
//! `GetEnvironment` time, `pfUI.lua:228-241`), `GetClassInfo` (pfQuest builds its class bitmask
//! table from it, `database.lua:408`) and `GetCreatureID` (pfUI's tooltip module,
//! `modules/tooltip.lua:355`). The namespace's other five — `GetCreatureInfoByID`,
//! `RequestLoadCreatureByID`, `GetCreatureFamilyInfo`/`IDs`, `GetCreatureTypeInfo`/`IDs` — are
//! unbuilt and nothing installed asks for them; they need creature/family/type tables this VM is
//! not fed (`docs/ADDON_COMPAT.md`).
//!
//! **`GetRaceInfo` returning nil past the last race is load-bearing.** pfUI walks `i = 1, 2, 3…`
//! and stops when it goes nil; an always-non-nil answer is an infinite loop that hangs the client
//! at load. A test pins it.
//!
//! **`GetClassInfo` was the single costliest absence in the ClassicAPI surface, by blast radius
//! rather than by count.** pfQuest calls it at *file scope* inside `for id = 1, 32`
//! (`database.lua:403-412`, building `pfDB.bitclasses`), so the nil call aborted `database.lua`
//! at line 408 — and every `pfDatabase` function defined below that line was therefore never
//! defined at all. The in-game log's `GetBitByRace` (`database.lua:609`), `AddCustomIcon` (`:1897`)
//! and `GetQuestIDs` (`:1928`) failures were all that one abort, not three separate gaps; the
//! addon harness ranked `GetClassInfo` as one of only two first-load errors in the whole corpus.
//! Its answer reads a **new app→VM feed of the player's own `ChrClasses.dbc`** for exactly the
//! reason the race feed reads `ChrRaces`: a patched realm's copy is the authority.

use mlua::{Lua, Table, Value};

use crate::script::unit::token_guid;
use crate::script::Model;

/// The template entry a creature GUID carries in bits 24-47.
///
/// Inlined rather than calling `benilla_protocol::guid::entry`, which is the same decode: this
/// crate deliberately depends on no protocol or engine crate (`script/mod.rs`'s header), and one
/// shift is not worth breaking that for. Only the creature high-word is accepted — a player, item
/// or pet GUID encodes no entry (a pet's slot holds its pet number instead), so those answer
/// `None` rather than a plausible-looking wrong number.
fn creature_entry(guid: u64) -> Option<u32> {
    /// `HIGH_UNIT` (`benilla_protocol::guid`), the high word of a creature GUID.
    const HIGH_UNIT: u16 = 0xF130;
    ((guid >> 48) as u16 == HIGH_UNIT).then_some(((guid >> 24) & 0xFF_FFFF) as u32)
}

/// A DBC row id out of a script argument: a non-negative number. Anything else names no row, and
/// the three table readers answer nil for it rather than raising.
fn row_id(v: &Value) -> Option<u32> {
    match v {
        Value::Integer(i) => u32::try_from(*i).ok(),
        Value::Number(n) if *n >= 0.0 && n.fract() == 0.0 => Some(*n as u32),
        _ => None,
    }
}

pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;

    // GetRaceInfo(raceID) → { raceID, raceName, clientFileString }, nil for an id with no row.
    // The two strings come from the player's own `ChrRaces.dbc` (see `benilla-formats`'
    // `chr_races.rs`), so a realm that renames a race — OctoWoW's row 10 is "High Elf" where
    // Blizzard's is "Blood Elf" — reads correctly here without this client knowing about it.
    t.set(
        "GetRaceInfo",
        lua.create_function(|lua, race_id: Value| {
            let race_id = row_id(&race_id);
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(race) = race_id.and_then(|id| model.race_info.get(&id).map(|r| (id, r)))
            else {
                return Ok(None);
            };
            let (id, info) = race;
            let out = lua.create_table()?;
            out.set("raceID", id)?;
            out.set("raceName", info.name.clone())?;
            out.set("clientFileString", info.client_file_string.clone())?;
            Ok(Some(out))
        })?,
    )?;

    // GetClassInfo(classID) → { classID, className, classFile }, nil for an id with no row.
    //
    // Both strings come from the player's own `ChrClasses.dbc` (`benilla-formats`'
    // `chr_classes.rs`, fields 5 and 14), not from a table frozen in here: the display name is
    // localized and a modified realm may rename a class. The two are independent columns in the
    // format, though every one of 1.12's nine shipped enUS rows happens to agree up to case — so a
    // `string.upper(className)` derivation passes on this data and is wrong only where it matters,
    // on a renamed or localized realm, the same trap `ChrRaces` row 10 walked into on this install.
    // `chr_classes.rs`'s test records that coincidence so it is not mistaken for a licence to
    // derive.
    //
    // **Nil for an id with no row is load-bearing, for a different reason than `GetRaceInfo`'s.**
    // 1.12's table has *gaps*: ids 6 and 10 carry no class (the rows later clients fill with Death
    // Knight and Monk). pfQuest's loop runs the full `1, 32` and guards each answer, so a gap must
    // read nil rather than borrow a neighbour — `bitclasses[2^5]` must stay empty, not claim to be
    // a class. A test walks the gap.
    t.set(
        "GetClassInfo",
        lua.create_function(|lua, class_id: Value| {
            let class_id = row_id(&class_id);
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some((id, info)) =
                class_id.and_then(|id| model.class_info.get(&id).map(|c| (id, c)))
            else {
                return Ok(None);
            };
            let out = lua.create_table()?;
            out.set("classID", id)?;
            out.set("className", info.name.clone())?;
            out.set("classFile", info.class_file.clone())?;
            Ok(Some(out))
        })?,
    )?;

    // GetFactionInfo(raceID) → { groupTag, name }, nil for an id with no row or no side. pfUI
    // indexes `.groupTag` directly inside its race walk, so the walk's own nil guard is what keeps
    // this from being indexed on a bad id.
    t.set(
        "GetFactionInfo",
        lua.create_function(|lua, race_id: Value| {
            let race_id = row_id(&race_id);
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(group) = race_id
                .and_then(|id| model.race_info.get(&id))
                .and_then(|r| r.faction_group.as_deref())
            else {
                return Ok(None);
            };
            let out = lua.create_table()?;
            out.set("groupTag", group)?;
            // Upstream carries a localized `name` beside the tag; 1.12's own faction strings are
            // FrameXML globals (`FACTION_ALLIANCE`), so the tag doubles as the name here rather
            // than inventing a second spelling.
            out.set("name", group)?;
            Ok(Some(out))
        })?,
    )?;

    // GetCreatureID(guid) → the template entry a creature GUID encodes, nil for anything else.
    // The argument is the 16-hex-digit string every `compat/` surface hands out
    // (`UnitGUID`, `UnitExists`' second return), so it is parsed back with that spelling's own
    // inverse before the protocol layer decodes the entry. A player, item or pet GUID carries no
    // entry — `guid::entry` says so, and nil is the honest answer rather than a zero.
    t.set(
        "GetCreatureID",
        lua.create_function(|_, guid: Option<String>| {
            Ok(guid
                .as_deref()
                .and_then(token_guid)
                .and_then(creature_entry))
        })?,
    )?;

    Ok(t)
}

#[cfg(test)]
mod tests {
    use crate::script::{ClassInfo, RaceInfo, UiScript};
    use std::collections::BTreeMap;

    fn seeded() -> UiScript {
        let mut s = UiScript::new().unwrap();
        let mut races = BTreeMap::new();
        races.insert(
            1,
            RaceInfo {
                name: "Human".into(),
                client_file_string: "Human".into(),
                faction_group: Some("Alliance".into()),
            },
        );
        races.insert(
            2,
            RaceInfo {
                name: "Orc".into(),
                client_file_string: "Orc".into(),
                faction_group: Some("Horde".into()),
            },
        );
        // The row that matters on this realm: the display name and the file token differ.
        races.insert(
            10,
            RaceInfo {
                name: "High Elf".into(),
                client_file_string: "BloodElf".into(),
                faction_group: Some("Alliance".into()),
            },
        );
        s.set_race_info(races);
        // The 1.12 class table's shape, gaps included: 6 and 10 carry no row.
        let mut classes = BTreeMap::new();
        for (id, name, file) in [
            (1u32, "Warrior", "WARRIOR"),
            (2, "Paladin", "PALADIN"),
            (11, "Druid", "DRUID"),
        ] {
            classes.insert(
                id,
                ClassInfo {
                    name: name.into(),
                    class_file: file.into(),
                },
            );
        }
        s.set_class_info(classes);
        s
    }

    /// The class table also publishes `LOCALIZED_CLASS_NAMES_MALE`/`_FEMALE`, keyed by the
    /// `classFile` token and valued by the display name — the later client's tables, which
    /// ClassicAPI backports and pfUI inverts to key its class colours (`pfUI.lua:227`, through
    /// this tree's own `tInvert`). Without them that flip inverts nil, `pfUI.env.L["class"]` is
    /// empty, and the guild and friends lists silently lose every class colour and icon.
    #[test]
    fn the_class_table_publishes_the_localized_class_name_globals_pfui_inverts() {
        let s = seeded();
        assert_eq!(
            s.eval::<String>(r#"return LOCALIZED_CLASS_NAMES_MALE["WARRIOR"]"#)
                .unwrap(),
            "Warrior",
            "keyed by the token, valued by the display name"
        );
        assert_eq!(
            s.eval::<String>(r#"return LOCALIZED_CLASS_NAMES_FEMALE["DRUID"]"#)
                .unwrap(),
            "Druid",
            "1.12 has one name column, so both tables carry it"
        );
        // The round trip pfUI actually performs: invert, then look up by display name.
        assert_eq!(
            s.eval::<String>(
                r#"local t = tInvert(LOCALIZED_CLASS_NAMES_MALE) return t["Paladin"]"#
            )
            .unwrap(),
            "PALADIN",
            "the inverted table is what keys PFUI_CLASS_COLORS"
        );
        // A run with no install feeds no classes, and the tables are then **empty rather than
        // absent** (`class_info::install` seeds both): ClassicAPI publishes them at load, so a
        // consumer may invert one in its own file scope — pfUI does — and `tInvert(nil)` raises
        // where `tInvert({})` answers an empty map. An empty class lookup is what the consumer
        // already copes with; a load error is not.
        let bare = UiScript::new().unwrap();
        assert_eq!(
            bare.eval::<i64>(
                r#"local n = 0 for _ in pairs(tInvert(LOCALIZED_CLASS_NAMES_MALE)) do n = n + 1 end
                   return n"#
            )
            .unwrap(),
            0,
            "present and empty, so the consumer's own invert cannot raise"
        );
    }

    #[test]
    fn get_race_info_returns_the_three_fields_pfui_reads() {
        let s = seeded();
        assert_eq!(
            s.eval::<String>("return C_CreatureInfo.GetRaceInfo(1).raceName")
                .unwrap(),
            "Human"
        );
        assert_eq!(
            s.eval::<String>("return C_CreatureInfo.GetRaceInfo(1).clientFileString")
                .unwrap(),
            "Human"
        );
        assert_eq!(
            s.eval::<i64>("return C_CreatureInfo.GetRaceInfo(1).raceID")
                .unwrap(),
            1
        );
    }

    /// The display name and the file token are separate columns, and a modified realm makes them
    /// disagree. Deriving one from the other would print "Blood Elf" on a realm that says
    /// "High Elf", or break the `UI_BloodElf` texture paths.
    #[test]
    fn the_display_name_and_the_file_token_are_independent() {
        let s = seeded();
        assert_eq!(
            s.eval::<String>("return C_CreatureInfo.GetRaceInfo(10).raceName")
                .unwrap(),
            "High Elf"
        );
        assert_eq!(
            s.eval::<String>("return C_CreatureInfo.GetRaceInfo(10).clientFileString")
                .unwrap(),
            "BloodElf",
            "the art token keeps the Blizzard spelling even where the display name does not"
        );
    }

    /// pfUI's loop is `while raceInfo ~= nil do … i = i + 1 end`. If this ever stops returning nil
    /// the client hangs at load, so this is pinned as behaviour, not as an implementation detail.
    #[test]
    fn the_walk_terminates_because_an_absent_race_is_nil() {
        let s = seeded();
        let walked: i64 = s
            .eval(
                "local i = 1 \
                 local info = C_CreatureInfo.GetRaceInfo(i) \
                 local seen = 0 \
                 while info ~= nil and seen < 200 do \
                     seen = seen + 1 \
                     i = i + 1 \
                     info = C_CreatureInfo.GetRaceInfo(i) \
                 end \
                 return seen",
            )
            .unwrap();
        assert_eq!(
            walked, 2,
            "ids 1 and 2 are contiguous, so the walk stops at the gap before 10 — and stops at all"
        );
        assert_eq!(
            s.eval::<Option<String>>("return C_CreatureInfo.GetRaceInfo(99)")
                .unwrap(),
            None
        );
        assert_eq!(
            s.eval::<Option<String>>("return C_CreatureInfo.GetRaceInfo()")
                .unwrap(),
            None,
            "no argument is nil too, never a raise"
        );
    }

    #[test]
    fn get_faction_info_answers_the_group_tag_pfui_indexes() {
        let s = seeded();
        assert_eq!(
            s.eval::<String>("return C_CreatureInfo.GetFactionInfo(1).groupTag")
                .unwrap(),
            "Alliance"
        );
        assert_eq!(
            s.eval::<String>("return C_CreatureInfo.GetFactionInfo(2).groupTag")
                .unwrap(),
            "Horde"
        );
        assert_eq!(
            s.eval::<Option<String>>("return C_CreatureInfo.GetFactionInfo(99)")
                .unwrap(),
            None
        );
    }

    #[test]
    fn get_class_info_returns_the_three_fields_pfquest_reads() {
        let s = seeded();
        assert_eq!(
            s.eval::<String>("return C_CreatureInfo.GetClassInfo(1).classFile")
                .unwrap(),
            "WARRIOR"
        );
        assert_eq!(
            s.eval::<String>("return C_CreatureInfo.GetClassInfo(1).className")
                .unwrap(),
            "Warrior"
        );
        assert_eq!(
            s.eval::<i64>("return C_CreatureInfo.GetClassInfo(11).classID")
                .unwrap(),
            11
        );
    }

    /// The display token and the display name are separate columns, as they are for a race. A
    /// `string.upper(className)` derivation would be wrong the moment a realm localizes or renames
    /// one, and it is `classFile` that FrameXML keys `RAID_CLASS_COLORS` on.
    #[test]
    fn the_class_file_token_is_its_own_column() {
        let s = seeded();
        assert_eq!(
            s.eval::<(String, String)>(
                "local c = C_CreatureInfo.GetClassInfo(2) return c.className, c.classFile"
            )
            .unwrap(),
            ("Paladin".to_owned(), "PALADIN".to_owned())
        );
    }

    /// 1.12's table has holes at 6 and 10, and pfQuest walks `1, 32` straight through them
    /// (`database.lua:403`). A gap must answer nil so its `bitclasses` entry stays empty; an id
    /// past the end likewise, and a nil argument must not raise inside that loop.
    #[test]
    fn a_gap_in_the_class_table_is_nil_and_never_a_neighbour() {
        let s = seeded();
        for id in ["6", "10", "32", "99", ""] {
            assert_eq!(
                s.eval::<Option<String>>(&format!("return C_CreatureInfo.GetClassInfo({id})"))
                    .unwrap(),
                None,
                "class id `{id}` has no row"
            );
        }
        // pfQuest's exact loop, which is what aborted `database.lua` when this was absent.
        let built: i64 = s
            .eval(
                "local bitclasses = {} \
                 for id = 1, 32 do \
                     local c = C_CreatureInfo.GetClassInfo(id) \
                     if c and c.classFile and c.classFile ~= \"\" then \
                         bitclasses[2 ^ (id - 1)] = c.classFile \
                     end \
                 end \
                 return table.count(bitclasses)",
            )
            .unwrap();
        assert_eq!(built, 3, "the three seeded rows, and nothing for the gaps");
    }

    /// The argument is the same 16-hex-digit string `UnitGUID` hands out; a creature GUID carries
    /// its template entry in bits 24-47, and a player GUID carries none.
    #[test]
    fn get_creature_id_decodes_a_creature_guid_and_refuses_a_player_one() {
        let s = seeded();
        // HIGH_UNIT (0xF130) in the top 16 bits, entry 1234 at bits 24-47.
        let creature: u64 = (0xF130u64 << 48) | (1234u64 << 24) | 7;
        let token = crate::script::guid_token(creature);
        assert_eq!(
            s.eval::<i64>(&format!(
                r#"return C_CreatureInfo.GetCreatureID("{token}")"#
            ))
            .unwrap(),
            1234
        );
        // A player GUID has no entry at all.
        assert_eq!(
            s.eval::<Option<i64>>(r#"return C_CreatureInfo.GetCreatureID("000000000000002a")"#)
                .unwrap(),
            None
        );
        assert_eq!(
            s.eval::<Option<i64>>(r#"return C_CreatureInfo.GetCreatureID("not a guid")"#)
                .unwrap(),
            None,
            "a malformed id is nil, not a raise — pfUI passes UnitGUID's result straight through"
        );
    }

    /// An id that is no number, or no possible row, is a miss and never a raise.
    #[test]
    fn an_argument_that_names_no_row_answers_nil() {
        let s = seeded();
        for call in [
            r#"C_CreatureInfo.GetRaceInfo("x")"#,
            "C_CreatureInfo.GetRaceInfo(-1)",
            "C_CreatureInfo.GetRaceInfo(1.5)",
            "C_CreatureInfo.GetRaceInfo({})",
            "C_CreatureInfo.GetRaceInfo()",
            r#"C_CreatureInfo.GetFactionInfo("x")"#,
            "C_CreatureInfo.GetFactionInfo(-1)",
            r#"C_CreatureInfo.GetClassInfo("x")"#,
            "C_CreatureInfo.GetClassInfo(-1)",
        ] {
            assert!(
                s.eval::<bool>(&format!("return {call} == nil")).unwrap(),
                "{call}"
            );
        }
    }
}
