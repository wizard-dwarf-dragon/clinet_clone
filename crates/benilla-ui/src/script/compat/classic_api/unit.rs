//! ClassicAPI's `Unit` namespace (bare globals, not a `C_*` table): later-client additions 1.12
//! has neither of.

use mlua::Lua;

use crate::script::unit::{guid_token, token_guid};
use crate::script::Model;

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();

    // `GetPlayerInfoByGUID(guid)` -> `localizedClass, englishClass, localizedRace, englishRace,
    // sex, name, realm`, the modern client's seven; 1.12 has no verb that takes a GUID at all, so
    // nothing here is derivable from the stock API. pfUI calls it bare.
    //
    // Answered for a unit this client holds a snapshot of, through the same `Model::unit` the
    // whole unit surface uses — so a raw GUID string, a `0x`-prefixed one, or any other token
    // spelling resolves identically, and an unknown GUID is seven nils rather than a raise.
    //
    // `realm` is **nil**, not the player's own realm name: the field means the realm the *named*
    // character is from, which only a cross-realm client can know and which 1.12 has no concept
    // of. The modern API returns an empty string for same-realm, and the consumers treat nil and
    // "" alike; claiming our realm for an arbitrary GUID would be a guess that reads as data.
    g.set(
        "GetPlayerInfoByGUID",
        lua.create_function(|lua, guid: Option<String>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let found = guid.as_deref().and_then(|g| model.unit(g));
            let Some(u) = found.filter(|u| u.exists) else {
                return Ok((None, None, None, None, None, None, None::<String>));
            };
            Ok((
                u.class.clone(),
                u.class_file.clone(),
                u.race.clone(),
                u.race_file.clone(),
                Some(i64::from(u.sex)),
                u.name.clone(),
                None,
            ))
        })?,
    )?;

    // `GetCraftReagentItemID(craftIndex, reagentIndex)` -> the reagent's item id. 1.12's
    // `GetCraftReagentInfo` answers its name, icon, needed and held counts and no id at all, so
    // nothing that keys a table on an item — pfUI's reagent counter does — can use the stock verb.
    //
    // The same `(index, reagentIndex)` pair and the same rows that verb walks
    // (`script/craft.rs`), so the two cannot disagree about which reagent is meant. Out of range
    // on either index is nil, as the stock verb's own nil-first return is.
    g.set(
        "GetCraftReagentItemID",
        lua.create_function(
            |lua, (index, reagent_index): (Option<usize>, Option<usize>)| {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                Ok(index
                    .zip(reagent_index)
                    .and_then(|(i, r)| {
                        crate::script::craft::recipe(&model, i)
                            .zip(r.checked_sub(1))
                            .and_then(|(recipe, r)| recipe.reagents.get(r))
                    })
                    .map(|reagent| reagent.item)
                    .filter(|&id| id != 0))
            },
        )?,
    )?;

    // `CastSpellNoToggle(spellId)`: cast without the stock toggle-off, for a spell whose aura is
    // already up. The toggle lives in the client's cast path (`0x6e5100`'s autorepeat and aura
    // tests), and benilla's cast queue does not toggle anything — a press is a send — so this is
    // the plain cast by id, which is exactly what the caller asked for. Same reasoning as
    // nampower's `CastSpellNoQueue` pair (`compat/nampower.rs`), and the same queue, so a cast
    // from here and one from a bar are one send.
    g.set(
        "CastSpellNoToggle",
        lua.create_function(|lua, spell_id: Option<u32>| {
            if let Some(spell_id) = spell_id.filter(|&id| id != 0) {
                let mut model = lua.app_data_mut::<Model>().expect("model app_data");
                model.spell_casts.push(spell_id);
            }
            Ok(())
        })?,
    )?;

    // UnitGUID(unit): reuses SuperWoW's own `guid_token`/`Model::unit` plumbing, so a GUID from
    // either round-trips through both.
    g.set(
        "UnitGUID",
        lua.create_function(|lua, token: Option<String>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(token
                .as_deref()
                .and_then(|t| model.unit(t))
                .filter(|u| u.guid != 0)
                .map(|u| guid_token(u.guid)))
        })?,
    )?;

    // UnitTokenFromGUID(guid): the other half of UnitGUID — the token key currently naming that
    // GUID, nil if nothing reachable right now carries it (the same reach limit as SuperWoW's
    // raw-GUID-as-unit-id arm in `Model::unit`: whatever's reachable by name this tick, not every
    // loaded object).
    g.set(
        "UnitTokenFromGUID",
        lua.create_function(|lua, guid: Option<String>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(guid
                .as_deref()
                .and_then(token_guid)
                .and_then(|g| model.token_for_guid(g))
                .map(str::to_owned))
        })?,
    )?;

    // `GetPlayerGuid()` / `IsPlayerGuid(guid)`. **Not DLL exports**: ClassicAPI ships them as two
    // lines of its own embedded Lua, which `strings ClassicAPI.dll` quotes verbatim —
    // `function GetPlayerGuid() return UnitGUID("player") end` and
    // `function IsPlayerGuid(guid) return guid == GetPlayerGuid() end`. They are built here, in
    // Rust, off the same `Model::unit` read `UnitGUID` above uses, so the three answers cannot
    // disagree and nothing holds a Lua `Function` across ticks (`LUAI_MAXCSTACK`).
    //
    // They are load-bearing for the nampower aura events (`benilla-app`'s `ui_cast_events.rs`,
    // `ui_aura.rs`): every handler of `AURA_CAST_ON_*` and `DEBUFF_*_OTHER` in this install calls
    // one of them **unguarded** on the first line it needs a caster —
    // `pfUI/libs/libdebuff.lua:1143` (`local myGuid = GetPlayerGuid()`), `:1256`
    // (`IsPlayerGuid(targetGuid)`), `:1407`, and `pfUI/modules/innervatecall.lua:66`
    // (`if not IsPlayerGuid(casterGuid) then return end`). Firing those events while these were
    // nil would turn a dead feature into a per-event Lua error, which is the same mistake in the
    // other direction.
    g.set(
        "GetPlayerGuid",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(model
                .unit("player")
                .filter(|u| u.guid != 0)
                .map(|u| guid_token(u.guid)))
        })?,
    )?;
    // Upstream compares the raw argument against `GetPlayerGuid()` with `==`, so a unit *token*
    // ("player") answers false there and does here too: this is a GUID predicate, and the one
    // caller that passes a token would be asking the wrong question of it.
    g.set(
        "IsPlayerGuid",
        lua.create_function(|lua, guid: Option<String>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let mine = model.unit("player").filter(|u| u.guid != 0).map(|u| u.guid);
            Ok(match (guid.as_deref().and_then(token_guid), mine) {
                (Some(g), Some(m)) => g == m,
                _ => false,
            })
        })?,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::script::{UiScript, UnitState};

    /// `GetCraftReagentItemID`: the one column 1.12's `GetCraftReagentInfo` does not answer. It
    /// reads the same rows that verb walks, so the two agree about which reagent is meant — and
    /// anything keying a table on an item (pfUI's reagent counter) needs the id, not the name.
    #[test]
    fn get_craft_reagent_item_id_matches_the_stock_reagent_row() {
        let mut s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<Option<u32>>("return GetCraftReagentItemID(1, 1)")
                .unwrap(),
            None,
            "no craft window open"
        );
        s.set_craft(Some(crate::script::CraftState {
            name: "Enchanting".into(),
            rank: 57,
            max_rank: 75,
            craft_type: 2,
            recipes: vec![crate::script::CraftRecipe {
                spell_id: 683,
                tooltip: crate::script::CraftTooltip::Spell(683),
                name: "Enchant Weapon - Minor Health".into(),
                sub_name: String::new(),
                difficulty: crate::script::TradeSkillDifficulty::Optimal,
                num_available: 1,
                icon: None,
                description: None,
                needs_item_target: true,
                reagents: vec![crate::script::CraftReagent {
                    item: 10940,
                    name: Some("Illusion Dust".into()),
                    icon: None,
                    need: 1,
                    have: 3,
                }],
                tools: Vec::new(),
                spell_level: 0,
            }],
        }));

        assert_eq!(
            s.eval::<Option<u32>>("return GetCraftReagentItemID(1, 1)")
                .unwrap(),
            Some(10940)
        );
        // The stock verb names the same reagent at the same pair.
        assert_eq!(
            s.eval::<String>("return (GetCraftReagentInfo(1, 1))")
                .unwrap(),
            "Illusion Dust"
        );
        // Out of range on either index, and a missing argument, are nil.
        for call in [
            "GetCraftReagentItemID(1, 2)",
            "GetCraftReagentItemID(2, 1)",
            "GetCraftReagentItemID(1, 0)",
            "GetCraftReagentItemID(1)",
            "GetCraftReagentItemID()",
        ] {
            assert_eq!(
                s.eval::<Option<u32>>(&format!("return {call}")).unwrap(),
                None,
                "{call}"
            );
        }
    }

    /// `GetPlayerInfoByGUID`'s seven, for a unit this client holds. 1.12 has no verb that takes a
    /// GUID at all, so every column here comes from the snapshot the unit surface already carries
    /// — and the GUID resolves through the same `Model::unit` as every other token spelling, so a
    /// raw GUID and a `0x`-prefixed one answer alike.
    #[test]
    fn get_player_info_by_guid_answers_from_the_unit_snapshot() {
        let mut s = UiScript::new().unwrap();
        s.set_unit(
            "target",
            Some(UnitState {
                exists: true,
                guid: 0x4242,
                name: Some("Gromgosh".into()),
                class: Some("Warrior".into()),
                class_file: Some("WARRIOR".into()),
                race: Some("Orc".into()),
                race_file: Some("Orc".into()),
                sex: 2,
                is_player: true,
                ..Default::default()
            }),
        );

        type Info = (
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<i64>,
            Option<String>,
            Option<String>,
        );
        let token = crate::script::guid_token(0x4242);
        let got = s
            .eval::<Info>(&format!(r#"return GetPlayerInfoByGUID("{token}")"#))
            .unwrap();
        assert_eq!(
            got,
            (
                Some("Warrior".into()),
                Some("WARRIOR".into()),
                Some("Orc".into()),
                Some("Orc".into()),
                Some(2),
                Some("Gromgosh".into()),
                // `realm` is the *named* character's realm, which 1.12 has no concept of; our own
                // realm name here would be a guess that reads as data.
                None,
            )
        );
        // The same answer without the `0x`, since the token resolver takes both spellings.
        assert_eq!(
            s.eval::<Info>(r#"return GetPlayerInfoByGUID("0000000000004242")"#)
                .unwrap(),
            got
        );
        // A GUID nothing holds: seven nils, not a raise.
        assert_eq!(
            s.eval::<Info>(r#"return GetPlayerInfoByGUID("0x00000000DEADBEEF")"#)
                .unwrap(),
            (None, None, None, None, None, None, None)
        );
        assert_eq!(
            s.eval::<Info>("return GetPlayerInfoByGUID()").unwrap(),
            (None, None, None, None, None, None, None)
        );
    }

    #[test]
    fn unit_guid_and_unit_token_from_guid_round_trip() {
        let mut s = UiScript::new().unwrap();
        s.set_unit(
            "target",
            Some(UnitState {
                exists: true,
                guid: 99,
                ..Default::default()
            }),
        );

        let guid = s.eval::<String>(r#"return UnitGUID("target")"#).unwrap();
        // "0x" + 16 digits: the realm writes `0x` + 16 uppercase digits (`unit::guid_token`).
        assert_eq!(guid.len(), 18);
        assert!(guid.starts_with("0x"));
        assert_eq!(
            s.eval::<String>(&format!(r#"return UnitTokenFromGUID("{guid}")"#))
                .unwrap(),
            "target"
        );
        assert_eq!(
            s.eval::<Option<String>>(r#"return UnitGUID("pet")"#)
                .unwrap(),
            None
        );
    }

    /// ClassicAPI's own two lines, reproduced: `GetPlayerGuid()` is `UnitGUID("player")` and
    /// `IsPlayerGuid` is an `==` against it. The nampower aura-event handlers call both unguarded.
    #[test]
    fn get_player_guid_is_unit_guid_of_player_and_is_player_guid_compares_against_it() {
        let mut s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<Option<String>>("return GetPlayerGuid()").unwrap(),
            None,
            "no avatar yet: nil, exactly as UnitGUID(\"player\") answers then"
        );
        assert!(
            !s.eval::<bool>(r#"return IsPlayerGuid("0000000000000001")"#)
                .unwrap(),
            "with no player GUID known nothing is the player"
        );
        s.set_unit(
            "player",
            Some(UnitState {
                exists: true,
                guid: 0x4321,
                ..Default::default()
            }),
        );
        let mine = s.eval::<String>("return GetPlayerGuid()").unwrap();
        assert_eq!(
            mine,
            s.eval::<String>(r#"return UnitGUID("player")"#).unwrap(),
            "one source of truth: both read Model::unit(\"player\")"
        );
        assert!(s
            .eval::<bool>(&format!(r#"return IsPlayerGuid("{mine}")"#))
            .unwrap());
        assert!(!s
            .eval::<bool>(r#"return IsPlayerGuid("0000000000004322")"#)
            .unwrap());
        assert!(
            !s.eval::<bool>(r#"return IsPlayerGuid("player")"#).unwrap(),
            "a token is not a GUID: upstream's `guid == GetPlayerGuid()` says false too"
        );
        assert!(!s.eval::<bool>("return IsPlayerGuid()").unwrap());
    }
}
