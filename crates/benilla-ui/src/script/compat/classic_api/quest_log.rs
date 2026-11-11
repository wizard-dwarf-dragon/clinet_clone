//! ClassicAPI's `Quest` namespace (`C_QuestLog`, plus the bare `GetQuestLogLeaderBoardID`):
//! questID-keyed wrappers over the same log rows the stock 1.12 verbs index by position
//! (`crates/benilla-ui/src/script/quest_log.rs`'s `Model.quest_log`). The whole point of the
//! namespace is that 1.12's own API never hands Lua a questID at all — the engine has it, the
//! verbs don't return it — so an addon can only key by a log index that shifts whenever the log
//! changes. Signatures from the upstream repo's own `docs/API.md`.
//!
//! The three questID probes (`GetTitleForQuestID`, `IsQuestDataCachedByID`,
//! `RequestLoadQuestByID`) answer for **a quest in the log only**. Upstream reads a standalone
//! static-info cache that `CMSG_QUEST_QUERY` fills for any quest id; benilla keeps quest text on
//! the log row (`QuestLogEntryView::detail`) and sends that query for nothing an addon names, so a
//! quest outside the log is "not cached" and a request for it does nothing: no packet goes out
//! because a script asked. A quest in the log is cached by definition, and its request answers
//! with `QUEST_DATA_LOAD_RESULT` at once, which is what upstream does for a cached quest.
//!
//! `GetNumQuestObjectives`, `GetQuestDetails` and the bare `GetQuestLogLeaderBoardID` are the
//! same subset for the same reason; each carries its reasoning at its registration below.

use mlua::{Lua, Table, Value};

use crate::script::{Model, ScriptValue};

/// The 1-based log index of `quest_id` among the pushed rows, headers included (so it can be
/// handed straight to the stock index-keyed verbs), or `None` when the quest is not in the log.
/// A header row's own `quest_id` is 0 and never matches, which is what excludes it.
fn log_index_of(model: &Model, quest_id: u32) -> Option<usize> {
    if quest_id == 0 {
        return None;
    }
    model
        .quest_log
        .entries
        .iter()
        .position(|e| !e.is_header && e.quest_id == quest_id)
        .map(|i| i + 1)
}

/// `QuestInfo`'s table shape, shared by `GetInfo` and the positional `GetQuestLogTitle`. Every
/// field upstream documents as a constant is written as that constant rather than omitted, so a
/// caller indexing it finds what the spec promises.
fn quest_info(lua: &Lua, model: &Model, index: usize) -> mlua::Result<Option<Table>> {
    let Some(e) = model.quest_log.entries.get(index.wrapping_sub(1)) else {
        return Ok(None);
    };
    let t = lua.create_table()?;
    t.set("title", e.title.as_str())?;
    t.set("questLogIndex", index as i64)?;
    t.set("questID", e.quest_id)?;
    t.set("level", e.level)?;
    t.set("difficultyLevel", e.level)?;
    // Upstream: always 0 / Default / Normal / true — the server does not send them.
    t.set("suggestedGroup", 0)?;
    t.set("frequency", 0)?; // Enum.QuestFrequency.Default
    t.set("questClassification", 7)?; // Enum.QuestClassification.Normal
    t.set("readyForTranslation", true)?;
    t.set("isHeader", e.is_header)?;
    t.set("isCollapsed", e.collapsed)?;
    // Upstream: "all other boolean fields — always false".
    for k in [
        "isOnMap",
        "hasLocalPOI",
        "isTask",
        "isBounty",
        "isStory",
        "isHidden",
        "isScaling",
        "isAutoComplete",
        "startEvent",
        "isInternalOnly",
        "useMinimalHeader",
        "sortAsNormalQuest",
        "overridesSortOrder",
        "isAbandonOnDisable",
    ] {
        t.set(k, false)?;
    }
    Ok(Some(t))
}

/// A questID argument: a positive whole number, or a string that reads as one. Anything else is
/// "no such quest" rather than a raise, so a probe handed a nil stays a probe.
fn quest_id_arg(v: &Value) -> Option<u32> {
    let n = match v {
        Value::Integer(i) => *i,
        Value::Number(n) if n.fract() == 0.0 => *n as i64,
        Value::String(s) => s.to_str().ok()?.trim().parse().ok()?,
        _ => return None,
    };
    u32::try_from(n).ok().filter(|id| *id != 0)
}

pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;

    t.set(
        "GetInfo",
        lua.create_function(|lua, index: usize| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            quest_info(lua, &model, index)
        })?,
    )?;

    // GetQuestLogTitle(questLogIndex): the same row as `GetInfo`, as the documented positional
    // list. Note the third value is `suggestedGroup` (always 0), NOT the quest tag — the stock
    // global `GetQuestLogTitle` keeps the tag in that slot, and both now coexist.
    t.set(
        "GetQuestLogTitle",
        lua.create_function(|lua, index: usize| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(e) = model.quest_log.entries.get(index.wrapping_sub(1)) else {
                return Ok(mlua::MultiValue::new());
            };
            // `isComplete`: 1 done, -1 failed, nil otherwise — the stock tri-state, not a bool.
            let complete = match e.complete {
                1 => Value::Integer(1),
                -1 => Value::Integer(-1),
                _ => Value::Nil,
            };
            let mut out = vec![
                Value::String(lua.create_string(&e.title)?),
                Value::Integer(i64::from(e.level)),
                Value::Integer(0), // suggestedGroup
                Value::Boolean(e.is_header),
                Value::Boolean(e.collapsed),
                complete,
                Value::Integer(0), // frequency: Default
                Value::Integer(i64::from(e.quest_id)),
            ];
            // `startEvent` and everything after `questID`: always false, per upstream.
            out.extend(std::iter::repeat_n(Value::Boolean(false), 9));
            Ok(mlua::MultiValue::from_vec(out))
        })?,
    )?;

    // GetQuestIDForLogIndex(index): 0 for a header row, nil out of range — the distinction the
    // stock API cannot express at all, since it never returns an id.
    t.set(
        "GetQuestIDForLogIndex",
        lua.create_function(|lua, index: usize| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(model
                .quest_log
                .entries
                .get(index.wrapping_sub(1))
                .map(|e| e.quest_id))
        })?,
    )?;

    t.set(
        "GetLogIndexForQuestID",
        lua.create_function(|lua, quest_id: u32| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(log_index_of(&model, quest_id).map(|i| i as i64))
        })?,
    )?;

    // GetHeaderIndexForQuest(questID): the nearest preceding header row, since the log is laid
    // out header-then-its-quests. nil when the quest is not in the log, and also when it sits
    // above any header (a log whose first rows carry no zone header).
    t.set(
        "GetHeaderIndexForQuest",
        lua.create_function(|lua, quest_id: u32| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(at) = log_index_of(&model, quest_id) else {
                return Ok(None);
            };
            Ok(model.quest_log.entries[..at - 1]
                .iter()
                .rposition(|e| e.is_header)
                .map(|i| i as i64 + 1))
        })?,
    )?;

    // IsOnQuest(questID): in the log at all, folded rows included — `hidden_quest_ids` holds the
    // quests under a collapsed header, which are in the log but out of `entries`, so a collapsed
    // zone must not read as "not on that quest".
    t.set(
        "IsOnQuest",
        lua.create_function(|lua, quest_id: u32| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(log_index_of(&model, quest_id).is_some()
                || model.quest_log.hidden_quest_ids.contains(&quest_id))
        })?,
    )?;

    // IsUnitOnQuest(unit, questID): questID-keyed and unit-first, the reverse of the stock
    // `IsUnitOnQuest(logIndex, unit)`. `"player"` is answerable from our own log; every other
    // token needs that unit's quest list, which 1.12 only learns from quest-detail broadcasts and
    // benilla does not track at all (the stock verb in `script/quest_log.rs` answers nil for the
    // same reason). False, not nil: upstream returns false for an unanswerable unit.
    t.set(
        "IsUnitOnQuest",
        lua.create_function(|lua, (unit, quest_id): (Option<String>, u32)| {
            if unit.as_deref() != Some("player") {
                return Ok(false);
            }
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(log_index_of(&model, quest_id).is_some()
                || model.quest_log.hidden_quest_ids.contains(&quest_id))
        })?,
    )?;

    // GetNumQuestObjectives(questID): off the log row's own objective lines. Only answerable for
    // a quest in the log (see this file's header on the absent standalone cache); 0 otherwise.
    t.set(
        "GetNumQuestObjectives",
        lua.create_function(|lua, quest_id: u32| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(log_index_of(&model, quest_id).map_or(0, |at| {
                model.quest_log.entries[at - 1].objectives.len() as i64
            }))
        })?,
    )?;

    // GetTitleForQuestID(questID): the row's title, nil for a quest that is not in the log (see
    // the header on why the log is the whole cache). A quest folded under a collapsed header has
    // no row and so no title to give.
    t.set(
        "GetTitleForQuestID",
        lua.create_function(|lua, quest_id: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(at) = quest_id_arg(&quest_id).and_then(|id| log_index_of(&model, id)) else {
                return Ok(None);
            };
            Ok(Some(
                lua.create_string(&model.quest_log.entries[at - 1].title)?,
            ))
        })?,
    )?;

    // IsQuestDataCachedByID(questID): false for anything that is not a quest id, as upstream
    // answers a bad argument rather than raising.
    t.set(
        "IsQuestDataCachedByID",
        lua.create_function(|lua, quest_id: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(quest_id_arg(&quest_id).is_some_and(|id| log_index_of(&model, id).is_some()))
        })?,
    )?;

    // RequestLoadQuestByID(questID): `QUEST_DATA_LOAD_RESULT(questID, 1)` for a quest in the log,
    // queued for the next dispatch. Nothing for any other id: the event's failure half belongs to
    // a server answer this client never asks for.
    t.set(
        "RequestLoadQuestByID",
        lua.create_function(|lua, quest_id: Value| {
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            let Some(id) = quest_id_arg(&quest_id).filter(|id| log_index_of(&model, *id).is_some())
            else {
                return Ok(());
            };
            model.pending_events.push((
                "QUEST_DATA_LOAD_RESULT".into(),
                vec![ScriptValue::Int(i64::from(id)), ScriptValue::Int(1)],
            ));
            Ok(())
        })?,
    )?;

    // GetQuestDetails(questID) -> one table of a quest's static info.
    //
    // **This reverses the "no standalone quest cache" refusal above for this one member**, and the
    // refusal was right about the *scope* it claimed and wrong to put this member inside it. Its
    // three siblings (`RequestLoadQuestByID`, `IsQuestDataCachedByID`, `GetTitleForQuestID`) are
    // probes of a `CMSG_QUEST_QUERY` cache and are still unbuilt for exactly that reason. This one
    // is not a probe: both of its live call sites ask only about quests the caller already walked
    // out of the log, by an id they got from `GetQuestIDForLogIndex` — pfUI's
    // `modules/questitem.lua:5` seeds from that very walk, and pfQuest's
    // `database.lua:732` falls through to its own shipped locale table when this answers nothing.
    // So the honest subset — a quest in the log — is the whole of what is asked.
    //
    // Shape from the call sites, which is the only specification available (upstream's published
    // `docs/API.md` no longer resolves): `title` and `level` (`questitem.lua:12-13`), `objectives`
    // and `description` (`database.lua:735-737`), and `requirements`, an **array** walked with
    // `ipairs` whose entries carry `kind` compared against the literal `"item"`, `id` and `count`
    // (`questitem.lua:7-14`). `objectives` is the quest's objective *paragraph*, not its
    // leaderboard lines: `GetQuestText(id, "O")`'s other branch is the shipped locale table's one
    // string, so a list there would be the wrong type for the caller.
    //
    // nil for a quest that is not in the log — both callers branch on it (`if not details then`,
    // `if d then`), so the distinction costs them nothing and says something true.
    t.set(
        "GetQuestDetails",
        lua.create_function(|lua, quest_id: u32| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(e) = log_index_of(&model, quest_id).map(|at| &model.quest_log.entries[at - 1])
            else {
                return Ok(None);
            };
            let t = lua.create_table()?;
            t.set("questID", e.quest_id)?;
            t.set("title", e.title.as_str())?;
            t.set("level", e.level)?;
            // The detail pane's two paragraphs, which arrive with the row; empty strings rather
            // than absent fields when the detail has not landed, as the field exists either way.
            let detail = e.detail.as_ref();
            t.set(
                "objectives",
                detail.map_or("", |d| d.objectives_text.as_str()),
            )?;
            t.set("description", detail.map_or("", |d| d.description.as_str()))?;
            let reqs = lua.create_table()?;
            for (i, o) in e.objectives.iter().enumerate() {
                let r = lua.create_table()?;
                r.set("kind", o.kind.as_str())?;
                r.set("id", o.id)?;
                // `count` is what the objective *needs*; `have` and `finished` beside it, because
                // the row knows them and a caller counting required items wants both halves.
                r.set("count", o.req)?;
                r.set("have", o.cur)?;
                r.set("finished", o.finished)?;
                r.set("text", o.text.as_str())?;
                reqs.set(i + 1, r)?;
            }
            t.set("requirements", reqs)?;
            Ok(Some(t))
        })?,
    )?;

    // The bare `GetQuestLogLeaderBoardID(objectiveIndex [, questIndex])`, the id half of the stock
    // `GetQuestLogLeaderBoard`'s `(text, kind, finished)` — **also a reversal**, and here the old
    // reason was simply a wrong reading of the feed: it said `QuestLogObjectiveView` carries no
    // creature/object/item id, which was true of the view but not of what fed it.
    // `ui_quest_log.rs`'s two line builders already had `ReqCreatureOrGOId` and `ReqItemId` in
    // hand when they formatted the sentence and were dropping them; the view now carries
    // [`QuestLogObjectiveView::id`].
    //
    // Argument order and defaulting are the stock verb's, deliberately: pfQuest calls the two
    // side by side on the same pair of arguments (`database.lua:1469-1470`,
    // `map.lua:366-367`), so a different order here would be a trap.
    //
    // This one is **load-bearing for pfQuest drawing anything at all**: `database.lua:1470` is
    // inside `pfDatabase:SearchQuestID`, the function that turns each quest in the log into map
    // and minimap nodes, and the call is unguarded. `GetNumQuestLeaderBoards` answers the row's
    // real objective count here, so the loop around it runs for every quest with objectives and
    // the nil global raised, aborting the node build before it returned its map table.
    lua.globals().set(
        "GetQuestLogLeaderBoardID",
        lua.create_function(|lua, (i, quest): (usize, Option<u32>)| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let index = quest.unwrap_or(model.quest_log_selection) as usize;
            // nil, not 0, for a line that does not exist: 0 is a real answer ("the feed had no
            // id"), and pfQuest indexes its unit/object/item tables with whatever comes back.
            Ok(index
                .checked_sub(1)
                .and_then(|n| model.quest_log.entries.get(n))
                .and_then(|e| i.checked_sub(1).and_then(|n| e.objectives.get(n)))
                .map(|o| o.id))
        })?,
    )?;

    // The abandon pair, delegated to the stock two-step. 1.12's own flow is mark-then-confirm
    // (`SetAbandonQuest` → `GetAbandonQuestName` → `AbandonQuest`), and the modern namespace keeps
    // the same two halves under different names: `GetAbandonQuest` reads what is marked and
    // `AbandonQuest` confirms it. Delegating means the mark, the "is it still in the log" search
    // and the send keep one owner, so a namespaced abandon cannot drop a quest the stock path
    // would have refused.
    t.set(
        "GetAbandonQuest",
        lua.create_function(|lua, ()| {
            let f: mlua::Function = lua.globals().get("GetAbandonQuestName")?;
            f.call::<mlua::MultiValue>(())
        })?,
    )?;
    t.set(
        "AbandonQuest",
        lua.create_function(|lua, ()| {
            let f: mlua::Function = lua.globals().get("AbandonQuest")?;
            f.call::<mlua::MultiValue>(())
        })?,
    )?;

    Ok(t)
}

#[cfg(test)]
mod tests {
    use crate::script::{QuestLogEntryView, QuestLogObjectiveView, QuestLogState, UiScript};

    fn seeded() -> UiScript {
        let mut s = UiScript::new().unwrap();
        s.set_quest_log(QuestLogState {
            entries: vec![
                QuestLogEntryView {
                    title: "Westfall".into(),
                    is_header: true,
                    ..Default::default()
                },
                QuestLogEntryView {
                    quest_id: 215,
                    title: "Jungle Secrets".into(),
                    level: 30,
                    complete: 1,
                    objectives: vec![
                        QuestLogObjectiveView::default(),
                        QuestLogObjectiveView::default(),
                    ],
                    ..Default::default()
                },
                QuestLogEntryView {
                    quest_id: 7,
                    title: "Failed One".into(),
                    level: 12,
                    complete: -1,
                    ..Default::default()
                },
            ],
            num_quests: 2,
            hidden_quest_ids: vec![999],
        });
        s
    }

    /// A log with real objective identities: Kobold Vermin (`creature_template` 6) and Large
    /// Candle (`item_template` 1740), the two kinds pfQuest's node builder sorts into its unit and
    /// item tables.
    fn with_objectives() -> UiScript {
        let mut s = UiScript::new().unwrap();
        s.set_quest_log(QuestLogState {
            entries: vec![QuestLogEntryView {
                quest_id: 7,
                title: "Kobold Candles".into(),
                level: 6,
                objectives: vec![
                    QuestLogObjectiveView {
                        text: "Kobold Vermin slain: 3/10".into(),
                        kind: "monster".into(),
                        cur: 3,
                        req: 10,
                        id: 6,
                        ..Default::default()
                    },
                    QuestLogObjectiveView {
                        text: "Large Candle: 0/8".into(),
                        kind: "item".into(),
                        cur: 0,
                        req: 8,
                        id: 1740,
                        ..Default::default()
                    },
                ],
                detail: Some(crate::script::QuestLogDetail {
                    description: "Vermin have overrun the mine.".into(),
                    objectives_text: "Bring 8 Large Candles to Sten Stoutarm.".into(),
                    ..Default::default()
                }),
                ..Default::default()
            }],
            num_quests: 1,
            hidden_quest_ids: Vec::new(),
        });
        s
    }

    /// **pfQuest's own objective scan, transcribed** (`database.lua:1459-1498`), the block inside
    /// `pfDatabase:SearchQuestID` that every map and minimap node for a quest in the log passes
    /// through. The call to `GetQuestLogLeaderBoardID` there is unguarded and sits inside a
    /// `for i = 1, GetNumQuestLeaderBoards(qlogid)` loop that this client's own objective count
    /// makes non-empty, so a nil global raises and `SearchQuestID` never returns its map table —
    /// which is the addon drawing nothing, not one missing tooltip line.
    ///
    /// The scan sorts by identity, so this fails against a 0 or a nil id as well as against the
    /// absent global: `units[objid]` and `items[objid]` must find the right table.
    #[test]
    fn pfquests_node_builder_scan_sorts_real_objective_ids_into_its_unit_and_item_tables() {
        let s = with_objectives();
        s.run(
            r#"
            -- the addon's own shipped tables, reduced to the two ids this quest names
            units, objects, items = { [6] = true }, {}, { [1740] = true }
            parse_obj = { U = {}, O = {}, I = {} }
            QUEST_MONSTERS_KILLED = "%s slain: %d/%d"
            QUEST_OBJECTS_FOUND = "%s: %d/%d"

            local qlogid = 1
            local objectives = GetNumQuestLeaderBoards(qlogid)
            assert(objectives == 2, "the loop must not be empty: got " .. tostring(objectives))
            for i = 1, objectives, 1 do
              local text, type, done = GetQuestLogLeaderBoard(i, qlogid)
              local objid = GetQuestLogLeaderBoardID(i, qlogid)
              if type == "monster" then
                local _, _, _, objNum, objNeeded = strfind(text, "(.+) slain: (%d+)/(%d+)")
                if objNum and objNeeded then
                  local state = (objNum + 0 >= objNeeded + 0 or done) and "DONE" or "PROG"
                  if units[objid] then parse_obj["U"][objid] = state
                  elseif objects[objid] then parse_obj["O"][objid] = state end
                end
              end
              if type == "item" then
                local _, _, _, objNum, objNeeded = strfind(text, "(.+): (%d+)/(%d+)")
                if objNum and objNeeded then
                  local state = (objNum + 0 >= objNeeded + 0 or done) and "DONE" or "PROG"
                  if items[objid] then parse_obj["I"][objid] = state end
                end
              end
            end
        "#,
        )
        .expect("pfQuest's node-builder scan must not raise");
        assert_eq!(
            s.eval::<Option<String>>("return parse_obj.U[6]").unwrap(),
            Some("PROG".into()),
            "the kill objective landed in the unit table under creature 6"
        );
        assert_eq!(
            s.eval::<Option<String>>("return parse_obj.I[1740]")
                .unwrap(),
            Some("PROG".into()),
            "and the collect objective in the item table under item 1740"
        );
    }

    /// The GameObject marker bit belongs to `kind`, not to the id: the wire sets
    /// `0x80000000` on `ReqCreatureOrGOId` to say "this is an object", and a caller indexing its
    /// object table with the raw word finds nothing.
    #[test]
    fn a_gameobject_objectives_id_is_the_entry_with_the_wire_marker_stripped() {
        let mut s = UiScript::new().unwrap();
        s.set_quest_log(QuestLogState {
            entries: vec![QuestLogEntryView {
                quest_id: 9,
                title: "The Chest".into(),
                objectives: vec![QuestLogObjectiveView {
                    text: "Battered Chest: 0/1".into(),
                    kind: "object".into(),
                    req: 1,
                    id: 2843,
                    ..Default::default()
                }],
                ..Default::default()
            }],
            num_quests: 1,
            hidden_quest_ids: Vec::new(),
        });
        assert_eq!(
            s.eval::<i64>("return GetQuestLogLeaderBoardID(1, 1)")
                .unwrap(),
            2843,
            "the entry, never the 0x80000000-marked word"
        );
    }

    /// Both call sites in the corpus read `GetQuestDetails` as one table and branch on nil, and
    /// the members they read are the whole contract: `title`/`level` plus the `requirements` array
    /// (pfUI `modules/questitem.lua:5-14`) and `objectives`/`description`
    /// (pfQuest `database.lua:732-740`).
    #[test]
    fn get_quest_details_answers_the_members_both_call_sites_read_and_nil_off_the_log() {
        let s = with_objectives();
        assert_eq!(
            s.eval::<(String, i64, String, String)>(
                "local d = C_QuestLog.GetQuestDetails(7) \
                 return d.title, d.level, d.objectives, d.description"
            )
            .unwrap(),
            (
                "Kobold Candles".to_owned(),
                6,
                "Bring 8 Large Candles to Sten Stoutarm.".to_owned(),
                "Vermin have overrun the mine.".to_owned()
            ),
            "`objectives` is the paragraph, which is what GetQuestText(id, \"O\") answers"
        );
        // pfUI's own loop (`modules/questitem.lua:5-16`): it keeps only item requirements with a
        // real id, so the id is what decides whether the module does anything at all.
        s.run(
            r#"
            requiredItems = {}
            local details = C_QuestLog.GetQuestDetails(7)
            assert(details, "a quest in the log has details")
            if details.requirements then
              for _, req in ipairs(details.requirements) do
                if req.kind == "item" and req.id and req.id > 0 then
                  requiredItems[req.id] = { questID = 7, title = details.title,
                                            level = details.level, count = req.count }
                end
              end
            end
        "#,
        )
        .expect("pfUI's questitem seed must not raise");
        assert_eq!(
            s.eval::<(i64, String)>("return requiredItems[1740].count, requiredItems[1740].title")
                .unwrap(),
            (8, "Kobold Candles".to_owned()),
            "the item objective seeded the module's index"
        );
        assert_eq!(
            s.eval::<Option<i64>>("return requiredItems[6]").unwrap(),
            None,
            "a kill objective is not an item requirement"
        );
        // Off the log: nil, which both callers branch on.
        assert_eq!(
            s.eval::<Option<i64>>("return C_QuestLog.GetQuestDetails(4242)")
                .unwrap(),
            None
        );
    }

    #[test]
    fn quest_id_and_log_index_round_trip_and_headers_read_zero() {
        let s = seeded();
        assert_eq!(
            s.eval::<i64>("return C_QuestLog.GetQuestIDForLogIndex(2)")
                .unwrap(),
            215
        );
        assert_eq!(
            s.eval::<i64>("return C_QuestLog.GetQuestIDForLogIndex(1)")
                .unwrap(),
            0,
            "a header row is 0, not nil — nil means out of range"
        );
        assert_eq!(
            s.eval::<Option<i64>>("return C_QuestLog.GetQuestIDForLogIndex(99)")
                .unwrap(),
            None
        );
        assert_eq!(
            s.eval::<i64>("return C_QuestLog.GetLogIndexForQuestID(215)")
                .unwrap(),
            2
        );
        assert_eq!(
            s.eval::<Option<i64>>("return C_QuestLog.GetLogIndexForQuestID(4242)")
                .unwrap(),
            None
        );
    }

    #[test]
    fn header_index_walks_back_to_the_preceding_header() {
        let s = seeded();
        assert_eq!(
            s.eval::<i64>("return C_QuestLog.GetHeaderIndexForQuest(215)")
                .unwrap(),
            1
        );
        assert_eq!(
            s.eval::<Option<i64>>("return C_QuestLog.GetHeaderIndexForQuest(4242)")
                .unwrap(),
            None
        );
    }

    #[test]
    fn is_on_quest_counts_rows_folded_under_a_collapsed_header() {
        let s = seeded();
        assert!(s.eval::<bool>("return C_QuestLog.IsOnQuest(215)").unwrap());
        assert!(
            s.eval::<bool>("return C_QuestLog.IsOnQuest(999)").unwrap(),
            "a quest under a collapsed header is still in the log"
        );
        assert!(!s.eval::<bool>("return C_QuestLog.IsOnQuest(4242)").unwrap());
        assert!(
            !s.eval::<bool>("return C_QuestLog.IsOnQuest(0)").unwrap(),
            "0 is a header's id, never a quest"
        );
    }

    #[test]
    fn is_unit_on_quest_answers_for_the_player_and_false_elsewhere() {
        let s = seeded();
        assert!(s
            .eval::<bool>(r#"return C_QuestLog.IsUnitOnQuest("player", 215)"#)
            .unwrap());
        assert!(
            !s.eval::<bool>(r#"return C_QuestLog.IsUnitOnQuest("party1", 215)"#)
                .unwrap(),
            "another unit's quest list is not tracked — false, not a guess"
        );
    }

    #[test]
    fn get_info_carries_the_documented_fields_and_constants() {
        let s = seeded();
        assert_eq!(
            s.eval::<String>("return C_QuestLog.GetInfo(2).title")
                .unwrap(),
            "Jungle Secrets"
        );
        assert_eq!(
            s.eval::<i64>("return C_QuestLog.GetInfo(2).questID")
                .unwrap(),
            215
        );
        assert_eq!(
            s.eval::<i64>("return C_QuestLog.GetInfo(2).questLogIndex")
                .unwrap(),
            2
        );
        assert_eq!(
            s.eval::<i64>("return C_QuestLog.GetInfo(2).suggestedGroup")
                .unwrap(),
            0,
            "always 0 — the server does not send it"
        );
        assert!(s
            .eval::<bool>("return C_QuestLog.GetInfo(1).isHeader")
            .unwrap());
        assert!(!s
            .eval::<bool>("return C_QuestLog.GetInfo(2).isHeader")
            .unwrap());
        assert!(!s
            .eval::<bool>("return C_QuestLog.GetInfo(2).isStory")
            .unwrap());
    }

    #[test]
    fn get_quest_log_title_is_complete_tri_state_not_a_bool() {
        let s = seeded();
        assert_eq!(
            s.eval::<i64>("local _,_,_,_,_,c = C_QuestLog.GetQuestLogTitle(2) return c")
                .unwrap(),
            1,
            "objectives done reads 1"
        );
        assert_eq!(
            s.eval::<i64>("local _,_,_,_,_,c = C_QuestLog.GetQuestLogTitle(3) return c")
                .unwrap(),
            -1,
            "a failed quest reads -1"
        );
        assert_eq!(
            s.eval::<i64>("local _,g = C_QuestLog.GetQuestLogTitle(2) return g")
                .unwrap(),
            30,
            "second value is the level"
        );
        assert_eq!(
            s.eval::<i64>("local _,_,g = C_QuestLog.GetQuestLogTitle(2) return g")
                .unwrap(),
            0,
            "third value is suggestedGroup, NOT the tag the stock global puts there"
        );
        assert_eq!(
            s.eval::<i64>("return select('#', C_QuestLog.GetQuestLogTitle(99))")
                .unwrap_or(0),
            0,
            "an out-of-range index returns nothing"
        );
    }

    #[test]
    fn num_quest_objectives_reads_the_rows_own_lines() {
        let s = seeded();
        assert_eq!(
            s.eval::<i64>("return C_QuestLog.GetNumQuestObjectives(215)")
                .unwrap(),
            2
        );
        assert_eq!(
            s.eval::<i64>("return C_QuestLog.GetNumQuestObjectives(4242)")
                .unwrap(),
            0,
            "a quest not in the log has no readable objectives here"
        );
    }

    #[test]
    fn the_quest_data_probes_answer_for_quests_in_the_log_only() {
        let mut s = seeded();
        assert_eq!(
            s.eval::<String>("return C_QuestLog.GetTitleForQuestID(215)")
                .unwrap(),
            "Jungle Secrets"
        );
        assert!(s
            .eval::<bool>(
                r#"return C_QuestLog.GetTitleForQuestID(4040) == nil
                    and C_QuestLog.GetTitleForQuestID("x") == nil
                    and C_QuestLog.IsQuestDataCachedByID(215) == true
                    and C_QuestLog.IsQuestDataCachedByID(4040) == false"#
            )
            .unwrap());
        s.run(
            r#"SEEN = {}
               local f = CreateFrame("Frame")
               f:RegisterEvent("QUEST_DATA_LOAD_RESULT")
               f:SetScript("OnEvent", function()
                   table.insert(SEEN, arg1 .. "=" .. tostring(arg2))
               end)
               C_QuestLog.RequestLoadQuestByID(215)
               C_QuestLog.RequestLoadQuestByID(4040)"#,
        )
        .unwrap();
        s.tick(0.0);
        // The quest in the log answers at once; one that is not is never asked for, so it
        // never answers.
        assert_eq!(
            s.eval::<String>("return table.concat(SEEN, ' ')").unwrap(),
            "215=1"
        );
        assert!(s.take_errors().is_empty());
    }
}
