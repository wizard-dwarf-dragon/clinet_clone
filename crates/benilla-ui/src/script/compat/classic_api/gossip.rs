//! ClassicAPI's `Gossip` namespace (`C_GossipInfo`): table-per-row reads over the same open
//! gossip menu the stock verbs return as flat positional runs
//! (`crates/benilla-ui/src/script/gossip.rs`'s `Model.gossip`). Signatures from the upstream
//! repo's own `docs/API.md`.
//!
//! The one real shape change: 1.12's `GetGossipOptions` returns `(label, icon, label, icon, …)`
//! and `GetGossipAvailableQuests` returns `(title, level, title, level, …)`, which a caller
//! strides over by 2; these return an array of tables instead. Selection stays index-keyed
//! because that is what the wire carries — `gossipOptionID` on a modern client is a server id
//! 1.12 never sends, so `SelectOption` here takes the same 1-based position
//! `SelectOptionByIndex` does, and both queue onto the stock `gossip_selects`.

use mlua::{Lua, Table};

use crate::script::Model;

/// The quest rows of one side of the menu (available or active), as upstream's table array.
fn quest_rows(lua: &Lua, active: bool) -> mlua::Result<Table> {
    let out = lua.create_table()?;
    let model = lua.app_data_ref::<Model>().expect("model app_data");
    let Some(menu) = model.gossip.as_ref() else {
        return Ok(out);
    };
    for (i, q) in menu
        .quests
        .iter()
        .filter(|q| q.active == active)
        .enumerate()
    {
        let row = lua.create_table()?;
        row.set("title", q.title.as_str())?;
        row.set("questLevel", q.level)?;
        // 1.12's gossip quest row carries title, level and the active/available split and nothing
        // else — no questID on the wire, so none to surface.
        row.set("isComplete", active)?;
        row.set("isTrivial", false)?;
        out.set(i as i64 + 1, row)?;
    }
    Ok(out)
}

/// The 1-based position among rows on one side, mapped to the whole-list position the stock
/// `gossip_quest_selects` queue expects — the same mapping `script/gossip.rs`'s own
/// `select_quest` does, so a modern select and a stock one are indistinguishable downstream.
fn select_quest(lua: &Lua, active: bool, index: usize) {
    let whole = {
        let model = lua.app_data_ref::<Model>().expect("model app_data");
        model.gossip.as_ref().and_then(|m| {
            m.quests
                .iter()
                .enumerate()
                .filter(|(_, q)| q.active == active)
                .nth(index.wrapping_sub(1))
                .map(|(n, _)| n as u32 + 1)
        })
    };
    if let Some(n) = whole {
        lua.app_data_mut::<Model>()
            .expect("model app_data")
            .gossip_quest_selects
            .push(n);
    }
}

pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;

    t.set(
        "GetText",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(model.gossip.as_ref().map(|m| m.greeting.clone()))
        })?,
    )?;

    t.set(
        "GetOptions",
        lua.create_function(|lua, ()| {
            let out = lua.create_table()?;
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(menu) = model.gossip.as_ref() else {
                return Ok(out);
            };
            for (i, o) in menu.options.iter().enumerate() {
                let row = lua.create_table()?;
                row.set("name", o.label.as_str())?;
                row.set("type", o.icon_type.as_str())?;
                // `gossipOptionID`: 1.12 sends no server id for an option, so the 1-based position
                // IS the identity here, and it is what `SelectOption` takes back.
                row.set("gossipOptionID", i as i64 + 1)?;
                row.set("orderIndex", i as i64 + 1)?;
                row.set("isCoded", o.coded)?;
                out.set(i as i64 + 1, row)?;
            }
            Ok(out)
        })?,
    )?;

    t.set(
        "GetAvailableQuests",
        lua.create_function(|lua, ()| quest_rows(lua, false))?,
    )?;
    t.set(
        "GetActiveQuests",
        lua.create_function(|lua, ()| quest_rows(lua, true))?,
    )?;

    t.set(
        "GetNumOptions",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(model.gossip.as_ref().map_or(0, |m| m.options.len() as i64))
        })?,
    )?;

    for (name, active) in [
        ("GetNumAvailableQuests", false),
        ("GetNumActiveQuests", true),
    ] {
        t.set(
            name,
            lua.create_function(move |lua, ()| {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                Ok(model.gossip.as_ref().map_or(0, |m| {
                    m.quests.iter().filter(|q| q.active == active).count() as i64
                }))
            })?,
        )?;
    }

    // SelectOption / SelectOptionByIndex: both take the 1-based position (see this file's header
    // on why there is no separate server id) and queue onto the stock `gossip_selects`. A coded
    // option is skipped, as the stock binding skips it: the password prompt is not built.
    for name in ["SelectOption", "SelectOptionByIndex"] {
        t.set(
            name,
            lua.create_function(|lua, index: usize| {
                let ok = {
                    let model = lua.app_data_ref::<Model>().expect("model app_data");
                    model.gossip.as_ref().is_some_and(|m| {
                        m.options
                            .get(index.wrapping_sub(1))
                            .is_some_and(|o| !o.coded)
                    })
                };
                if ok {
                    lua.app_data_mut::<Model>()
                        .expect("model app_data")
                        .gossip_selects
                        .push(index as u32);
                }
                Ok(())
            })?,
        )?;
    }

    // SelectAvailableQuest / SelectActiveQuest: upstream keys these by questID on a modern
    // client; 1.12's gossip rows have no id (see `GetAvailableQuests`), so these take the same
    // 1-based per-side position the stock `SelectGossipAvailableQuest`/`SelectGossipActiveQuest`
    // take. Documented here because the argument meaning differs from upstream's name.
    t.set(
        "SelectAvailableQuest",
        lua.create_function(|lua, index: usize| {
            select_quest(lua, false, index);
            Ok(())
        })?,
    )?;
    t.set(
        "SelectActiveQuest",
        lua.create_function(|lua, index: usize| {
            select_quest(lua, true, index);
            Ok(())
        })?,
    )?;

    t.set(
        "CloseGossip",
        lua.create_function(|lua, ()| {
            lua.app_data_mut::<Model>()
                .expect("model app_data")
                .gossip_close = true;
            Ok(())
        })?,
    )?;

    Ok(t)
}

#[cfg(test)]
mod tests {
    use crate::script::{GossipMenu, GossipOptionView, GossipQuestRow, UiScript};

    fn seeded() -> UiScript {
        let mut s = UiScript::new().unwrap();
        s.set_gossip(Some(GossipMenu {
            greeting: "What can I do for you?".into(),
            quests: vec![
                GossipQuestRow {
                    title: "Available One".into(),
                    level: 10,
                    active: false,
                },
                GossipQuestRow {
                    title: "Active One".into(),
                    level: 20,
                    active: true,
                },
                GossipQuestRow {
                    title: "Available Two".into(),
                    level: 30,
                    active: false,
                },
            ],
            options: vec![
                GossipOptionView {
                    label: "Train me".into(),
                    icon_type: "trainer".into(),
                    coded: false,
                },
                GossipOptionView {
                    label: "Secret".into(),
                    icon_type: "gossip".into(),
                    coded: true,
                },
            ],
        }));
        s
    }

    #[test]
    fn text_and_counts_read_the_open_menu_and_nil_with_none() {
        let mut s = seeded();
        assert_eq!(
            s.eval::<String>("return C_GossipInfo.GetText()").unwrap(),
            "What can I do for you?"
        );
        assert_eq!(
            s.eval::<i64>("return C_GossipInfo.GetNumOptions()")
                .unwrap(),
            2
        );
        assert_eq!(
            s.eval::<i64>("return C_GossipInfo.GetNumAvailableQuests()")
                .unwrap(),
            2
        );
        assert_eq!(
            s.eval::<i64>("return C_GossipInfo.GetNumActiveQuests()")
                .unwrap(),
            1
        );

        s.set_gossip(None);
        assert_eq!(
            s.eval::<Option<String>>("return C_GossipInfo.GetText()")
                .unwrap(),
            None
        );
        assert_eq!(
            s.eval::<i64>("return C_GossipInfo.GetNumOptions()")
                .unwrap(),
            0
        );
        assert_eq!(
            s.eval::<i64>("return table.getn(C_GossipInfo.GetOptions())")
                .unwrap(),
            0,
            "an empty table, never nil, so getn is always safe"
        );
    }

    #[test]
    fn options_come_back_as_tables_not_a_flat_positional_run() {
        let s = seeded();
        assert_eq!(
            s.eval::<String>("return C_GossipInfo.GetOptions()[1].name")
                .unwrap(),
            "Train me"
        );
        assert_eq!(
            s.eval::<String>("return C_GossipInfo.GetOptions()[1].type")
                .unwrap(),
            "trainer"
        );
        assert_eq!(
            s.eval::<i64>("return C_GossipInfo.GetOptions()[2].gossipOptionID")
                .unwrap(),
            2,
            "the 1-based position IS the identity — 1.12 sends no option id"
        );
        assert!(s
            .eval::<bool>("return C_GossipInfo.GetOptions()[2].isCoded")
            .unwrap());
    }

    #[test]
    fn quest_rows_split_by_side_and_keep_per_side_positions() {
        let s = seeded();
        assert_eq!(
            s.eval::<String>("return C_GossipInfo.GetAvailableQuests()[2].title")
                .unwrap(),
            "Available Two",
            "second available row, not the second row of the whole list"
        );
        assert_eq!(
            s.eval::<i64>("return C_GossipInfo.GetAvailableQuests()[2].questLevel")
                .unwrap(),
            30
        );
        assert_eq!(
            s.eval::<String>("return C_GossipInfo.GetActiveQuests()[1].title")
                .unwrap(),
            "Active One"
        );
    }

    #[test]
    fn selecting_an_option_queues_its_index_and_a_coded_one_queues_nothing() {
        let mut s = seeded();
        s.run("C_GossipInfo.SelectOption(1)").unwrap();
        s.run("C_GossipInfo.SelectOption(2)").unwrap(); // coded: skipped
        s.run("C_GossipInfo.SelectOptionByIndex(1)").unwrap();
        s.run("C_GossipInfo.SelectOption(99)").unwrap(); // out of range
        assert_eq!(
            s.take_gossip_selects(),
            vec![1, 1],
            "only the two selectable calls queued, in call order"
        );
    }

    #[test]
    fn selecting_a_quest_maps_the_per_side_index_to_its_whole_list_position() {
        let mut s = seeded();
        // Available row 2 is whole-list row 3 in the seeded menu.
        s.run("C_GossipInfo.SelectAvailableQuest(2)").unwrap();
        // Active row 1 is whole-list row 2.
        s.run("C_GossipInfo.SelectActiveQuest(1)").unwrap();
        s.run("C_GossipInfo.SelectAvailableQuest(9)").unwrap(); // out of range
        assert_eq!(
            s.take_gossip_quest_selects(),
            vec![3, 2],
            "whole-list positions, the same mapping the stock verbs make"
        );
    }

    #[test]
    fn close_sets_the_same_flag_the_stock_close_does() {
        let mut s = seeded();
        assert!(!s.take_gossip_close());
        s.run("C_GossipInfo.CloseGossip()").unwrap();
        assert!(s.take_gossip_close());
        assert!(!s.take_gossip_close(), "the drain clears it");
    }
}
