//! ClassicAPI's `Faction` namespace: the three bare `GetFaction*` id-keyed globals plus
//! `C_Reputation`, over the same reputation list the stock index-keyed verbs read
//! (`crates/benilla-ui/src/script/reputation.rs`'s `Model.reputation`). As with `C_QuestLog`, the
//! point is the key: 1.12's `GetFactionInfo(index)` never returns a factionID, so an addon can
//! only address a row by a display index that moves when a header collapses. Signatures from the
//! upstream repo's own `docs/API.md`.
//!
//! **One scope limit throughout, stated once:** upstream answers for *any* `Faction.dbc` row,
//! including factions the character has never encountered (name and description from the DBC,
//! Neutral defaults for the rep fields). `benilla-ui` deliberately holds no DBC — the app pushes
//! the player's own list and nothing else — so every function here answers for a **listed**
//! faction and nil otherwise. That is a narrower reach than upstream's, not a different shape:
//! a caller walking `GetNumFactions()` sees identical data, and only a lookup of an unencountered
//! faction differs. Widening it needs a `Faction.dbc` feed (the same blocker as
//! `FillLocalizedClassList`, `docs/ADDON_COMPAT.md`), not a change here.
//!
//! Not built: `GetLastStandingChange` — the reputation pane keeps no "last change" record at all
//! (`ReputationState` is a whole-list snapshot the app re-pushes, with no delta or history), so
//! there is nothing to answer from.

use mlua::{Lua, MultiValue, Table, Value};

use crate::script::{FactionEntry, Model, ReputationSend};

/// The pushed row for `faction_id`, or `None`. A header row has a real `faction_id` too (it is a
/// `Faction.dbc` team row), so this finds headers as well as factions.
fn entry_by_id(model: &Model, faction_id: u32) -> Option<&FactionEntry> {
    if faction_id == 0 {
        return None;
    }
    model
        .reputation
        .entries
        .iter()
        .find(|e| e.faction_id == faction_id)
}

/// `FactionData`'s table shape, shared by the three `C_Reputation` getters. `reaction` is the
/// 1..=8 standing rank, the same scale `GetFactionInfo`'s `standingID` uses.
fn faction_data(lua: &Lua, model: &Model, e: &FactionEntry) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    t.set("factionID", e.faction_id)?;
    t.set("name", e.name.as_str())?;
    t.set("description", e.description.as_str())?;
    t.set("reaction", e.standing_id)?;
    t.set("currentReactionThreshold", e.bar_min)?;
    t.set("nextReactionThreshold", e.bar_max)?;
    t.set("currentStanding", e.standing)?;
    t.set("atWarWith", e.at_war)?;
    t.set("canToggleAtWar", e.can_toggle_at_war)?;
    t.set("isHeader", e.is_header)?;
    t.set(
        "isCollapsed",
        model
            .reputation_collapsed
            .contains(&i64::from(e.faction_id)),
    )?;
    t.set("isWatched", model.reputation.watched == Some(e.rep_list_id))?;
    // `canSetInactive`: upstream's `!isHeader && repListIndex >= 0` — a real rep slot the
    // active/inactive sends can address.
    t.set("canSetInactive", !e.is_header && e.rep_list_id > 0)?;
    // Upstream documents these four as always false on this client.
    for k in [
        "isHeaderWithRep",
        "isChild",
        "hasBonusRepGain",
        "isAccountWide",
    ] {
        t.set(k, false)?;
    }
    Ok(t)
}

/// `GetFactionInfo`'s own eleven values, keyed by id here instead of display index. Kept in this
/// order and shape deliberately: upstream documents `GetFactionInfoByID` as returning *the same
/// eleven*, so a caller can swap one for the other.
fn faction_info_values(lua: &Lua, model: &Model, e: &FactionEntry) -> mlua::Result<MultiValue> {
    Ok(MultiValue::from_vec(vec![
        Value::String(lua.create_string(&e.name)?),
        Value::String(lua.create_string(&e.description)?),
        Value::Integer(i64::from(e.standing_id)),
        Value::Integer(i64::from(e.bar_min)),
        Value::Integer(i64::from(e.bar_max)),
        Value::Integer(i64::from(e.standing)),
        Value::Boolean(e.at_war),
        Value::Boolean(e.can_toggle_at_war),
        Value::Boolean(e.is_header),
        Value::Boolean(
            model
                .reputation_collapsed
                .contains(&i64::from(e.faction_id)),
        ),
        // `hasRep`: a header that itself carries a rep bar. Always false here, as upstream
        // documents `isHeaderWithRep` — 1.12 parents do not aggregate rep.
        Value::Boolean(false),
    ]))
}

/// Queue an `at_war`/`inactive`/`watch` send through the *same* `reputation_sends` queue the stock
/// pane's own toggles use (`script/reputation.rs`), so an id-keyed call and an index-keyed one are
/// indistinguishable downstream and cannot race each other.
fn queue(lua: &Lua, send: ReputationSend) {
    lua.app_data_mut::<Model>()
        .expect("model app_data")
        .reputation_sends
        .push(send);
}

pub(super) fn install_globals(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();

    // GetFactionIDByIndex(index): 0 for a header/pseudo row, nil out of range. Upstream collapses
    // the engine's own 0-vs-(-1) header split to a single 0; our header rows carry a real DBC id,
    // so a *header* answers its id and only the two synthetic buckets ("Other"/"Inactive", which
    // are not `entries` rows at all) have no id to give.
    g.set(
        "GetFactionIDByIndex",
        lua.create_function(|lua, index: usize| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(model
                .reputation
                .entries
                .get(index.wrapping_sub(1))
                .map(|e| e.faction_id))
        })?,
    )?;

    g.set(
        "GetFactionInfoByID",
        lua.create_function(|lua, faction_id: u32| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            match entry_by_id(&model, faction_id) {
                Some(e) => faction_info_values(lua, &model, e),
                None => Ok(MultiValue::new()),
            }
        })?,
    )?;

    // GetFactionParentID(factionID): `Faction.dbc`'s ParentFactionID, which `FactionEntry` already
    // carries as the header key it files under. 0 for a top-level faction, nil for one not listed.
    g.set(
        "GetFactionParentID",
        lua.create_function(|lua, faction_id: u32| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(entry_by_id(&model, faction_id).map(|e| e.parent_id))
        })?,
    )?;

    Ok(())
}

pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;

    // GetFactionStandings(): `{ [factionID] = currentStanding }` over the whole list, always a
    // table and never nil. Headers are excluded: they carry no standing of their own.
    t.set(
        "GetFactionStandings",
        lua.create_function(|lua, ()| {
            let out = lua.create_table()?;
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            for e in model.reputation.entries.iter().filter(|e| !e.is_header) {
                out.set(e.faction_id, e.standing)?;
            }
            Ok(out)
        })?,
    )?;

    t.set(
        "GetFactionDataByID",
        lua.create_function(|lua, faction_id: u32| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            match entry_by_id(&model, faction_id) {
                Some(e) => faction_data(lua, &model, e).map(Value::Table),
                None => Ok(Value::Nil),
            }
        })?,
    )?;

    t.set(
        "GetFactionDataByIndex",
        lua.create_function(|lua, index: usize| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(e) = model.reputation.entries.get(index.wrapping_sub(1)) else {
                return Ok(Value::Nil);
            };
            faction_data(lua, &model, e).map(Value::Table)
        })?,
    )?;

    // GetWatchedFactionData(): the row the XP bar watches, nil with none. `isWatched` is true by
    // construction here, which `faction_data` already derives from the same `watched` slot.
    t.set(
        "GetWatchedFactionData",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(slot) = model.reputation.watched else {
                return Ok(Value::Nil);
            };
            let Some(e) = model
                .reputation
                .entries
                .iter()
                .find(|e| !e.is_header && e.rep_list_id == slot)
            else {
                return Ok(Value::Nil);
            };
            faction_data(lua, &model, e).map(Value::Table)
        })?,
    )?;

    // SetSelectedFactionByID(factionID): 0 clears, a negative is ignored, and the selection is
    // held as the stock pane holds it — a rep slot, which `GetSelectedFaction` maps back to a
    // display index. A faction not listed cannot be selected here (no slot to hold).
    t.set(
        "SetSelectedFactionByID",
        lua.create_function(|lua, faction_id: i64| {
            if faction_id < 0 {
                return Ok(());
            }
            let slot = {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                (faction_id > 0)
                    .then(|| entry_by_id(&model, faction_id as u32).map(|e| e.rep_list_id))
                    .flatten()
            };
            if faction_id == 0 {
                lua.app_data_mut::<Model>()
                    .expect("model app_data")
                    .reputation_selected = None;
            } else if let Some(slot) = slot {
                lua.app_data_mut::<Model>()
                    .expect("model app_data")
                    .reputation_selected = Some(slot);
            }
            Ok(())
        })?,
    )?;

    // SetWatchedFactionByID(factionID): 0 unwatches (the wire's -1, which `ReputationSend::Watch`
    // models as `None`).
    t.set(
        "SetWatchedFactionByID",
        lua.create_function(|lua, faction_id: u32| {
            let slot = {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                entry_by_id(&model, faction_id).map(|e| e.rep_list_id)
            };
            match (faction_id, slot) {
                (0, _) => queue(lua, ReputationSend::Watch(None)),
                (_, Some(slot)) => queue(lua, ReputationSend::Watch(Some(slot))),
                // Not listed: nothing to watch, and no send rather than a wrong slot.
                (_, None) => {}
            }
            Ok(())
        })?,
    )?;

    // ToggleFactionAtWarByID: flips the row's own current `at_war`, refused for a faction the
    // stock gate would refuse (`can_toggle_at_war`) — the same guard the index-keyed toggle keeps.
    t.set(
        "ToggleFactionAtWarByID",
        lua.create_function(|lua, faction_id: u32| {
            let send = {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                entry_by_id(&model, faction_id)
                    .filter(|e| !e.is_header && e.can_toggle_at_war)
                    .map(|e| ReputationSend::AtWar {
                        rep_list_id: e.rep_list_id,
                        at_war: !e.at_war,
                    })
            };
            if let Some(send) = send {
                queue(lua, send);
            }
            Ok(())
        })?,
    )?;

    t.set(
        "IsFactionActive",
        lua.create_function(|lua, index: usize| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(model
                .reputation
                .entries
                .get(index.wrapping_sub(1))
                .is_some_and(|e| !e.inactive))
        })?,
    )?;

    t.set(
        "IsFactionActiveByID",
        lua.create_function(|lua, faction_id: u32| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(entry_by_id(&model, faction_id).is_some_and(|e| !e.inactive))
        })?,
    )?;

    for (name, inactive) in [
        ("SetFactionInactiveByID", true),
        ("SetFactionActiveByID", false),
    ] {
        t.set(
            name,
            lua.create_function(move |lua, faction_id: u32| {
                let send = {
                    let model = lua.app_data_ref::<Model>().expect("model app_data");
                    entry_by_id(&model, faction_id)
                        .filter(|e| !e.is_header && e.rep_list_id > 0)
                        .map(|e| ReputationSend::Inactive {
                            rep_list_id: e.rep_list_id,
                            inactive,
                        })
                };
                if let Some(send) = send {
                    queue(lua, send);
                }
                Ok(())
            })?,
        )?;
    }

    Ok(t)
}

#[cfg(test)]
mod tests {
    use crate::script::{FactionEntry, ReputationSend, ReputationState, UiScript};

    /// `FactionEntry` has no `Default`, so every field is written out: a test fixture that
    /// drifts from the struct should fail to compile, not silently default a field under test.
    fn entry(
        faction_id: u32,
        rep_list_id: u32,
        parent_id: u32,
        name: &str,
        standing: i32,
        standing_id: u8,
        bar: (i32, i32),
        is_header: bool,
        at_war: bool,
        inactive: bool,
    ) -> FactionEntry {
        FactionEntry {
            faction_id,
            rep_list_id,
            parent_id,
            name: name.into(),
            description: String::new(),
            standing,
            standing_id,
            bar_min: bar.0,
            bar_max: bar.1,
            visible: true,
            is_header,
            at_war,
            can_toggle_at_war: !is_header,
            inactive,
        }
    }

    fn seeded() -> UiScript {
        let mut s = UiScript::new().unwrap();
        s.set_reputation(ReputationState {
            entries: vec![
                entry(469, 0, 0, "Alliance", 0, 4, (0, 0), true, false, false),
                entry(
                    72,
                    4,
                    469,
                    "Stormwind",
                    2100,
                    5,
                    (0, 3000),
                    false,
                    false,
                    false,
                ),
                entry(
                    47,
                    5,
                    469,
                    "Ironforge",
                    -1000,
                    3,
                    (-3000, 0),
                    false,
                    true,
                    true,
                ),
            ],
            watched: Some(4),
        });
        s
    }

    #[test]
    fn id_keyed_lookups_answer_the_listed_rows() {
        let s = seeded();
        assert_eq!(s.eval::<i64>("return GetFactionIDByIndex(2)").unwrap(), 72);
        assert_eq!(
            s.eval::<Option<i64>>("return GetFactionIDByIndex(99)")
                .unwrap(),
            None
        );
        assert_eq!(
            s.eval::<String>("return GetFactionInfoByID(72)").unwrap(),
            "Stormwind"
        );
        assert_eq!(
            s.eval::<i64>("local _,_,st = GetFactionInfoByID(72) return st")
                .unwrap(),
            5,
            "third value is standingID, 1..8"
        );
        assert_eq!(
            s.eval::<i64>("return select('#', GetFactionInfoByID(9999))")
                .unwrap_or(0),
            0,
            "a faction not in the pushed list answers nothing"
        );
        assert_eq!(s.eval::<i64>("return GetFactionParentID(72)").unwrap(), 469);
        assert_eq!(
            s.eval::<i64>("return GetFactionParentID(469)").unwrap(),
            0,
            "a top-level faction's parent is 0"
        );
    }

    #[test]
    fn faction_data_tables_carry_the_documented_fields() {
        let s = seeded();
        assert_eq!(
            s.eval::<String>("return C_Reputation.GetFactionDataByID(72).name")
                .unwrap(),
            "Stormwind"
        );
        assert_eq!(
            s.eval::<i64>("return C_Reputation.GetFactionDataByID(72).currentStanding")
                .unwrap(),
            2100
        );
        assert_eq!(
            s.eval::<i64>("return C_Reputation.GetFactionDataByID(72).nextReactionThreshold")
                .unwrap(),
            3000
        );
        assert!(s
            .eval::<bool>("return C_Reputation.GetFactionDataByID(72).isWatched")
            .unwrap());
        assert!(!s
            .eval::<bool>("return C_Reputation.GetFactionDataByID(47).isWatched")
            .unwrap());
        assert!(s
            .eval::<bool>("return C_Reputation.GetFactionDataByIndex(1).isHeader")
            .unwrap());
        assert!(
            !s.eval::<bool>("return C_Reputation.GetFactionDataByIndex(1).canSetInactive")
                .unwrap(),
            "a header has no rep slot to set inactive"
        );
        assert_eq!(
            s.eval::<Option<i64>>("return C_Reputation.GetFactionDataByIndex(99)")
                .unwrap(),
            None
        );
    }

    #[test]
    fn watched_faction_data_follows_the_watched_slot() {
        let mut s = seeded();
        assert_eq!(
            s.eval::<i64>("return C_Reputation.GetWatchedFactionData().factionID")
                .unwrap(),
            72
        );
        s.set_reputation(ReputationState {
            entries: Vec::new(),
            watched: None,
        });
        assert_eq!(
            s.eval::<Option<i64>>("return C_Reputation.GetWatchedFactionData()")
                .unwrap(),
            None
        );
    }

    #[test]
    fn standings_table_covers_every_non_header_row() {
        let s = seeded();
        assert_eq!(
            s.eval::<i64>("return C_Reputation.GetFactionStandings()[72]")
                .unwrap(),
            2100
        );
        assert_eq!(
            s.eval::<i64>("return C_Reputation.GetFactionStandings()[47]")
                .unwrap(),
            -1000
        );
        assert_eq!(
            s.eval::<Option<i64>>("return C_Reputation.GetFactionStandings()[469]")
                .unwrap(),
            None,
            "a header carries no standing of its own"
        );
    }

    #[test]
    fn the_setters_queue_through_the_stock_reputation_send_path() {
        let mut s = seeded();
        s.run("C_Reputation.SetWatchedFactionByID(47)").unwrap();
        s.run("C_Reputation.ToggleFactionAtWarByID(72)").unwrap();
        s.run("C_Reputation.SetFactionInactiveByID(72)").unwrap();
        s.run("C_Reputation.SetWatchedFactionByID(0)").unwrap();
        // Not listed: no send at all rather than a send naming a wrong slot.
        s.run("C_Reputation.SetWatchedFactionByID(9999)").unwrap();

        assert_eq!(
            s.take_reputation_sends(),
            vec![
                ReputationSend::Watch(Some(5)),
                ReputationSend::AtWar {
                    rep_list_id: 4,
                    at_war: true,
                },
                ReputationSend::Inactive {
                    rep_list_id: 4,
                    inactive: true,
                },
                ReputationSend::Watch(None),
            ],
            "queued in call order on the one shared queue"
        );
    }

    #[test]
    fn active_predicates_read_the_rows_inactive_flag() {
        let s = seeded();
        assert!(s
            .eval::<bool>("return C_Reputation.IsFactionActiveByID(72)")
            .unwrap());
        assert!(
            !s.eval::<bool>("return C_Reputation.IsFactionActiveByID(47)")
                .unwrap(),
            "the seeded Ironforge row is inactive"
        );
        assert!(s
            .eval::<bool>("return C_Reputation.IsFactionActive(2)")
            .unwrap());
        assert!(!s
            .eval::<bool>("return C_Reputation.IsFactionActive(3)")
            .unwrap());
    }

    #[test]
    fn selecting_by_id_holds_the_rows_rep_slot_and_zero_clears() {
        let s = seeded();
        s.run("C_Reputation.SetSelectedFactionByID(72)").unwrap();
        assert_eq!(
            s.eval::<i64>("return GetSelectedFaction()").unwrap(),
            2,
            "the stock getter maps the held slot back to a display index"
        );
        s.run("C_Reputation.SetSelectedFactionByID(0)").unwrap();
        assert_eq!(s.eval::<i64>("return GetSelectedFaction()").unwrap(), 0);
    }
}
