//! SuperWoW (<https://github.com/balakethelock/SuperWoW>) compatibility. Its own public wiki is
//! the spec, not its (closed-source) binary. Most of its Lua surface lives beside the stock
//! function it extends (`script/unit/bindings.rs`'s `UnitExists`, `Model::unit`'s unit-id
//! grammar); this file is what has no other home: the detection globals, and the standalone
//! functions SuperWoW adds rather than extends.

use mlua::{Lua, Value};

use super::super::Model;

/// `(x, y, z)` as three Lua values, nil three times for an unresolved position — never a table,
/// as the wiki's `UnitPosition`/`CursorPosition` are read as `local x, y, z = UnitPosition(...)`.
fn position_values(position: Option<(f32, f32, f32)>) -> (Value, Value, Value) {
    match position {
        Some((x, y, z)) => (
            Value::Number(f64::from(x)),
            Value::Number(f64::from(y)),
            Value::Number(f64::from(z)),
        ),
        None => (Value::Nil, Value::Nil, Value::Nil),
    }
}

/// The wiki's documented detection convention (`Changelog.md`, 1.2): two globals, version info
/// for an addon to feature-detect. Neither's exact value format is published; a released SuperWoW
/// version number and a matching free-text string, in the spirit other version pairs use, is
/// this client's best-effort stand-in — an addon is only ever shown to compare or display these,
/// never to parse a specific layout.
const SUPERWOW_VERSION: f64 = 2.2;
const SUPERWOW_STRING: &str = "SuperWoW 2.2";

pub(in crate::script) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    g.set("SUPERWOW_VERSION", SUPERWOW_VERSION)?;
    g.set("SUPERWOW_STRING", SUPERWOW_STRING)?;

    // `GetQuestIDForLogIndex(index)` and `GetQuestLinkForLogIndex(index)`: the quest log's row
    // `index` as its quest id and as a chat link. 1.12's own `GetQuestLogTitle` answers the title
    // and never the id, so neither can be derived from the stock API — which is why SuperWoW adds
    // both and why `SuperAPI` reaches for the link one.
    //
    // ClassicAPI publishes the id getter too, as `C_QuestLog.GetQuestIDForLogIndex`
    // (`compat/classic_api/quest_log.rs`); both read `model.quest_log.entries`, so the namespaced
    // and the bare name cannot disagree. A header row's id is `0`, as that one documents, and an
    // index past the end is nil.
    //
    // The link is `|Hquest:<id>:<level>|h[<title>]|h`, the shape the stock quest-log shift-click
    // builds and `item_mixin`'s own fixture pins. A header row has no link — nil, not a link to
    // quest 0 — and the level is the row's, which is what a receiver's tooltip shows.
    g.set(
        "GetQuestIDForLogIndex",
        lua.create_function(|lua, index: Option<usize>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(index
                .and_then(|i| i.checked_sub(1))
                .and_then(|i| model.quest_log.entries.get(i))
                .map(|e| e.quest_id))
        })?,
    )?;
    g.set(
        "GetQuestLinkForLogIndex",
        lua.create_function(|lua, index: Option<usize>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(index
                .and_then(|i| i.checked_sub(1))
                .and_then(|i| model.quest_log.entries.get(i))
                .filter(|e| !e.is_header && e.quest_id != 0)
                .map(|e| format!("|Hquest:{}:{}|h[{}]|h", e.quest_id, e.level, e.title)))
        })?,
    )?;

    // UnitPosition(unitid): world XYZ, fed only for tokens a `ui_unit.rs`/`ui_tooltip.rs` feed
    // site has a `Transform` beside (player/target/targettarget/npc/mouseover so far, per
    // `docs/ADDON_COMPAT.md` — party/raid/pet aren't wired yet, so read as absent, not an error).
    g.set(
        "UnitPosition",
        lua.create_function(|lua, token: Option<String>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let position = token
                .as_deref()
                .and_then(|t| model.unit(t))
                .and_then(|u| u.position);
            Ok(position_values(position))
        })?,
    )?;

    // CursorPosition(): the wiki's "world XYZ of mouseover" — the same position `UnitPosition`
    // would answer for that token, under its own name since this one takes no argument.
    g.set(
        "CursorPosition",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let position = model.unit("mouseover").and_then(|u| u.position);
            Ok(position_values(position))
        })?,
    )?;

    // SetAutoloot([0|1]): SuperWoW's replacement for 1.12's hardcoded shift-to-loot. Routed
    // through the existing `autoLootDefault` CVar — the one benilla's loot path already reads
    // (`ui_loot`'s `LootConfig::auto_loot`, inverted by a held Shift in `target/cursor_mode.rs`) —
    // so the toggle is real, persists to `config.toml`, and agrees with the options UI. No
    // argument queries, as the wiki's `[0|1]` shape implies.
    g.set(
        "SetAutoloot",
        lua.create_function(|lua, on: Option<i64>| {
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            match on {
                Some(v) => {
                    let value = if v != 0 { "1" } else { "0" };
                    crate::script::cvars::write_cvar(
                        &mut model,
                        "autoLootDefault",
                        value.to_string(),
                        None,
                    );
                    Ok(Value::Integer(i64::from(v != 0)))
                }
                None => Ok(Value::Integer(i64::from(
                    model
                        .cvars
                        .get("autolootdefault")
                        .is_some_and(|c| c.value.trim() != "0" && !c.value.trim().is_empty()),
                ))),
            }
        })?,
    )?;

    // Clickthrough([0|1]): click-through on lootless corpses. Stored and reported faithfully so an
    // options panel round-trips, but NOTHING READS IT YET — the world-click corpse path is not
    // wired to it (`Model::clickthrough_corpses`, `docs/ADDON_COMPAT.md`). Answering honestly
    // beats raising: an addon that sets it keeps working, and the gap is one place, written down.
    g.set(
        "Clickthrough",
        lua.create_function(|lua, on: Option<i64>| {
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            if let Some(v) = on {
                model.clickthrough_corpses = v != 0;
            }
            Ok(Value::Integer(i64::from(model.clickthrough_corpses)))
        })?,
    )?;

    // SetMouseoverUnit(unitid|nil): point the `"mouseover"` token at a named unit, or clear the
    // override with no argument. Stored as the resolved GUID, so the token keeps answering live
    // state (`Model::unit`'s own override arm) rather than a frozen snapshot. A token naming
    // nothing live clears, rather than pinning `"mouseover"` to something unresolvable.
    g.set(
        "SetMouseoverUnit",
        lua.create_function(|lua, token: Option<String>| {
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            model.mouseover_override = token
                .as_deref()
                // `Model::unit` would consult the override itself; read the token map directly so
                // `SetMouseoverUnit("mouseover")` cannot alias onto its own stale value.
                .and_then(|t| model.units_by_lower.get(&t.to_ascii_lowercase()))
                .map(|u| u.guid)
                .filter(|g| *g != 0);
            Ok(())
        })?,
    )?;

    // SpellInfo(spellid) → name, rank, texture, minRange, maxRange. The first three come from
    // `spellbook::spell_display`, the same two-source lookup ClassicAPI's `C_Spell` getters read:
    // the player's own book, then the host's `Spell.dbc` probe — so this reaches every shipped
    // spell, as the real mod does, and not just the ~200 one character has learned. The range pair
    // is still unbuilt (`SpellRange.dbc` is not on the probe), and the no-host case narrows to the
    // book alone (`docs/ADDON_COMPAT.md`).
    g.set(
        "SpellInfo",
        lua.create_function(|lua, spell_id: Option<u32>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(d) =
                spell_id.and_then(|id| crate::script::spellbook::spell_display(&model, id))
            else {
                return Ok(mlua::MultiValue::new());
            };
            let s = |v: Option<&str>| -> Value {
                v.map_or(Value::Nil, |t| {
                    lua.create_string(t).map_or(Value::Nil, Value::String)
                })
            };
            Ok(mlua::MultiValue::from_vec(vec![
                s(Some(d.name.as_str())),
                // A rankless spell's rank is the EMPTY STRING, not nil — 1.12's own
                // `GetSpellName` answers `""` there (`spellbook.rs`, `unwrap_or("")`) and this
                // verb is read the same way. BigWigs is explicit about it:
                // `rank == "" and name or format("%s(%s)", name, rank)`
                // (`Plugins/CommonAuras.lua:506`), so a nil takes the format branch and raises
                // `bad argument #3 to 'format' (string expected, got nil)` on every rankless
                // cast — which is what it did, once per `UNIT_CASTEVENT`.
                s(Some(d.rank.as_deref().unwrap_or(""))),
                s(d.icon.as_deref()),
                // Range is on no source this probe carries; the wiki's last two returns are nil
                // rather than a fabricated 0, which an addon would read as "melee".
                Value::Nil,
                Value::Nil,
            ]))
        })?,
    )?;

    Ok(())
}

#[cfg(test)]
mod option_verbs {
    use crate::script::{SpellSlotView, UiScript, UnitState};

    /// SuperAPI's four calls (`SuperAPIOptions.lua`), in the shapes it actually uses them: a
    /// `SetAutoloot(1|0)` setter, a `Clickthrough() == 1` round-trip, `SetMouseoverUnit(unit)` and
    /// `SetMouseoverUnit()` from a unit frame's OnEnter/OnLeave, and `SpellInfo(id)`'s first return.
    #[test]
    fn set_autoloot_round_trips_through_the_real_cvar() {
        let s = UiScript::new().unwrap();
        s.seed_cvars(vec![crate::script::SeededCvar {
            name: "autoLootDefault".into(),
            value: "0".into(),
            default: "0".into(),
            latched: false,
        }]);

        assert_eq!(s.eval::<i64>("return SetAutoloot()").unwrap(), 0, "query");
        s.run("SetAutoloot(1)").unwrap();
        assert_eq!(s.eval::<i64>("return SetAutoloot()").unwrap(), 1);
        assert_eq!(
            s.eval::<String>(r#"return GetCVar("autoLootDefault")"#)
                .unwrap(),
            "1",
            "the same CVar the loot path reads, not a private flag"
        );
        s.run("SetAutoloot(0)").unwrap();
        assert_eq!(
            s.eval::<String>(r#"return GetCVar("autoLootDefault")"#)
                .unwrap(),
            "0"
        );
    }

    #[test]
    fn clickthrough_round_trips_as_the_options_panel_reads_it() {
        let s = UiScript::new().unwrap();
        assert!(!s.eval::<bool>("return Clickthrough() == 1").unwrap());
        s.run("Clickthrough(1)").unwrap();
        assert!(
            s.eval::<bool>("return Clickthrough() == 1").unwrap(),
            "SuperAPIOptions reads it exactly this way"
        );
        s.run("Clickthrough(0)").unwrap();
        assert_eq!(s.eval::<i64>("return Clickthrough()").unwrap(), 0);
    }

    #[test]
    fn set_mouseover_unit_overrides_the_token_and_clears() {
        let mut s = UiScript::new().unwrap();
        s.set_unit(
            "target",
            Some(UnitState {
                exists: true,
                guid: 42,
                name: Some("Framed".into()),
                ..Default::default()
            }),
        );
        s.set_unit(
            "mouseover",
            Some(UnitState {
                exists: true,
                guid: 99,
                name: Some("UnderCursor".into()),
                ..Default::default()
            }),
        );

        assert_eq!(
            s.eval::<String>(r#"return UnitName("mouseover")"#).unwrap(),
            "UnderCursor"
        );
        s.run(r#"SetMouseoverUnit("target")"#).unwrap();
        assert_eq!(
            s.eval::<String>(r#"return UnitName("mouseover")"#).unwrap(),
            "Framed",
            "the override wins over what the cursor is actually over"
        );
        s.run("SetMouseoverUnit()").unwrap();
        assert_eq!(
            s.eval::<String>(r#"return UnitName("mouseover")"#).unwrap(),
            "UnderCursor",
            "OnLeave clears back to the real mouseover"
        );
    }

    #[test]
    fn spell_info_answers_from_the_players_own_book() {
        let mut s = UiScript::new().unwrap();
        s.set_spellbook(crate::script::SpellBookState {
            tabs: Vec::new(),
            slots: vec![SpellSlotView {
                spell_id: 133,
                name: "Fireball".into(),
                rank: Some("Rank 1".into()),
                texture: Some("Interface\\Icons\\Spell_Fire_FlameBolt".into()),
                ..Default::default()
            }],
        });

        let (name, rank, tex) = s
            .eval::<(String, String, String)>("return SpellInfo(133)")
            .unwrap();
        assert_eq!((name.as_str(), rank.as_str()), ("Fireball", "Rank 1"));
        assert!(tex.contains("FlameBolt"));
        assert_eq!(
            s.eval::<Option<String>>("return SpellInfo(99999)").unwrap(),
            None,
            "with no host probe, a spell not in the book is nil, not a fabricated row"
        );
    }

    /// The real mod reads `Spell.dbc`, so it answers for any shipped spell. With a host attached
    /// so does this, through the same probe ClassicAPI's `C_Spell` getters use.
    #[test]
    fn spell_info_reaches_past_the_book_through_the_host_probe() {
        let mut s = UiScript::new().unwrap();
        s.set_spell_probe(Box::new(|id| {
            (id == 774).then(|| crate::script::SpellLookup {
                name: "Rejuvenation".into(),
                rank: Some("Rank 1".into()),
                icon: Some("Interface\\Icons\\Spell_Nature_Rejuvenation".into()),
                reagents: Vec::new(),
                dispel: 0,
                hidden_aura: false,
            })
        }));

        let (name, rank, tex) = s
            .eval::<(String, String, String)>("return SpellInfo(774)")
            .unwrap();
        assert_eq!((name.as_str(), rank.as_str()), ("Rejuvenation", "Rank 1"));
        assert!(tex.contains("Rejuvenation"));
        // Still the mod's five-value shape, with the range pair nil rather than a fabricated 0.
        assert_eq!(
            s.eval::<String>(
                "local a, b, c, d, e = SpellInfo(774) return type(d) .. \",\" .. type(e)"
            )
            .unwrap(),
            "nil,nil"
        );
        assert_eq!(
            s.eval::<Option<String>>("return SpellInfo(99999)").unwrap(),
            None,
            "an id that never shipped is still nil"
        );
    }
}

impl crate::script::UiScript {
    /// Drop any `SetMouseoverUnit` override, because the **engine** just published a mouseover of
    /// its own.
    ///
    /// The reference keeps ONE variable (`[0xb4e2c8]`): the world hover writes it, and SuperWoW's
    /// `SetMouseoverUnit` writes the same one, so the last writer wins and an override lives only
    /// until the cursor finds something else. benilla modelled the override as a separate field
    /// that `Model::unit` consults *first*, which gave it unconditional priority **forever** —
    /// nothing ever took it back. An addon that sets it from a unit frame's `OnEnter` and clears
    /// it on the tooltip's `Hide`/`FadeOut` (SuperCleveRoidMacros' mouseover extension does
    /// exactly that) then wedged `"mouseover"` on the first unit of the session, because this
    /// client hides and fades the world tooltip from Rust and never calls those Lua methods.
    ///
    /// Called only where the engine's own mouseover **changes** — a new hover, or a lost one —
    /// never per frame. That is the reference's own cadence (`0x482090` returns early on an
    /// unchanged mouseover), and it is what keeps the addon's feature working: an override set
    /// from a frame's `OnEnter` survives for as long as the cursor stays on that frame.
    pub fn clear_mouseover_override(&mut self) {
        self.model_mut().mouseover_override = None;
    }
}

#[cfg(test)]
mod tests {
    use crate::script::{SpellBookState, SpellSlotView, UiScript, UnitState};

    /// SuperWoW's two quest-log getters: the id and the chat link for a log row. 1.12 answers the
    /// title and never the id, so neither is derivable from the stock API.
    ///
    /// The id must agree with `C_QuestLog.GetQuestIDForLogIndex`, which ClassicAPI publishes over
    /// the same rows — an addon that feature-detects one and falls back to the other has to get
    /// the same answer.
    #[test]
    fn the_quest_log_getters_answer_the_id_and_the_link_for_a_row() {
        let mut s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<Option<u32>>("return GetQuestIDForLogIndex(1)")
                .unwrap(),
            None,
            "an empty log"
        );
        s.set_quest_log(crate::script::QuestLogState {
            entries: vec![
                crate::script::QuestLogEntryView {
                    title: "Elwynn Forest".into(),
                    is_header: true,
                    ..Default::default()
                },
                crate::script::QuestLogEntryView {
                    quest_id: 1234,
                    title: "Kobold Camp Cleanup".into(),
                    level: 5,
                    ..Default::default()
                },
            ],
            ..Default::default()
        });

        // A header row: id 0 and no link — not a link to quest 0.
        assert_eq!(
            s.eval::<Option<u32>>("return GetQuestIDForLogIndex(1)")
                .unwrap(),
            Some(0)
        );
        assert_eq!(
            s.eval::<Option<String>>("return GetQuestLinkForLogIndex(1)")
                .unwrap(),
            None
        );

        assert_eq!(
            s.eval::<Option<u32>>("return GetQuestIDForLogIndex(2)")
                .unwrap(),
            Some(1234)
        );
        assert_eq!(
            s.eval::<Option<String>>("return GetQuestLinkForLogIndex(2)")
                .unwrap(),
            Some("|Hquest:1234:5|h[Kobold Camp Cleanup]|h".to_string())
        );
        assert_eq!(
            s.eval::<Option<u32>>("return C_QuestLog.GetQuestIDForLogIndex(2)")
                .unwrap(),
            Some(1234),
            "the namespaced getter reads the same rows"
        );

        // Out of range, and index 0, are nil rather than a wrapped read.
        for call in [
            "GetQuestIDForLogIndex(3)",
            "GetQuestIDForLogIndex(0)",
            "GetQuestIDForLogIndex()",
        ] {
            assert_eq!(
                s.eval::<Option<u32>>(&format!("return {call}")).unwrap(),
                None,
                "{call}"
            );
        }
    }

    /// The override is a WRITE to the mouseover, not a permanent shadow over it. It must win while
    /// it stands — that is the feature, a `mouseover` macro driven off a unit frame — and it must
    /// be takeable back by the engine's own hover, which is what `clear_mouseover_override` is.
    /// Without that second half, `"mouseover"` wedges on the first unit of the session: an addon
    /// that clears its override on the tooltip's `Hide`/`FadeOut` never gets to, because this
    /// client fades the world tooltip from Rust and calls neither Lua method.
    #[test]
    fn a_mouseover_override_wins_until_the_engine_publishes_its_own() {
        let mut s = UiScript::new().unwrap();
        let unit = |name: &str, guid: u64| {
            UnitState {
                exists: true,
                name: Some(name.into()),
                guid,
                ..Default::default()
            }
            .into()
        };
        s.set_unit("mouseover", unit("Small Crag Boar", 0x11));
        s.set_unit("target", unit("Rockjaw Trogg", 0x22));
        assert_eq!(
            s.eval::<String>(r#"return UnitName("mouseover")"#).unwrap(),
            "Small Crag Boar"
        );

        // An addon points `mouseover` at its frame's unit: the override wins.
        s.run(r#"SetMouseoverUnit("target")"#).unwrap();
        assert_eq!(
            s.eval::<String>(r#"return UnitName("mouseover")"#).unwrap(),
            "Rockjaw Trogg",
            "the override wins while it stands — this is the feature"
        );

        // A fresh engine push ALONE must not take it back; the override outranks the per-frame
        // snapshot, which is why it survives for as long as the cursor stays on that frame.
        s.set_unit("mouseover", unit("Small Crag Boar", 0x11));
        assert_eq!(
            s.eval::<String>(r#"return UnitName("mouseover")"#).unwrap(),
            "Rockjaw Trogg"
        );

        // The engine's hover CHANGING is what spends it.
        s.clear_mouseover_override();
        assert_eq!(
            s.eval::<String>(r#"return UnitName("mouseover")"#).unwrap(),
            "Small Crag Boar",
            "the engine takes its own variable back, as the reference's single one does"
        );
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }

    /// A rankless spell's rank is `""`, not nil — the same answer 1.12's own `GetSpellName` gives.
    /// BigWigs is the consumer that pins it: `rank == "" and name or format("%s(%s)", name, rank)`
    /// (`Plugins/CommonAuras.lua:506`). A nil fails that equality, takes the `format` branch and
    /// raises "bad argument #3 to 'format' (string expected, got nil)" — once per `UNIT_CASTEVENT`
    /// for every rankless cast, which is how it showed up.
    #[test]
    fn spell_info_answers_an_empty_rank_for_a_rankless_spell_not_nil() {
        let mut s = UiScript::new().unwrap();
        s.set_spellbook(SpellBookState {
            slots: vec![
                SpellSlotView {
                    spell_id: 116,
                    name: "Frostbolt".into(),
                    rank: Some("Rank 1".into()),
                    ..Default::default()
                },
                SpellSlotView {
                    spell_id: 6603,
                    name: "Attack".into(),
                    rank: None,
                    ..Default::default()
                },
            ],
            ..Default::default()
        });

        assert_eq!(
            s.eval::<(String, String)>("local n, r = SpellInfo(116) return n, r")
                .unwrap(),
            ("Frostbolt".to_string(), "Rank 1".to_string())
        );
        assert_eq!(
            s.eval::<(String, String)>("local n, r = SpellInfo(6603) return n, r")
                .unwrap(),
            ("Attack".to_string(), String::new()),
            "rankless is the empty string"
        );
        // BigWigs' own line, run against the real verb.
        assert_eq!(
            s.eval::<String>(
                "local name, rank = SpellInfo(6603)                  return rank == \"\" and name or format(\"%s(%s)\", name, rank)"
            )
            .unwrap(),
            "Attack",
            "the consumer's branch picks the bare name and never reaches format"
        );
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }

    #[test]
    fn unit_position_and_cursor_position_read_the_fed_position() {
        let mut s = UiScript::new().unwrap();
        s.set_unit(
            "target",
            Some(UnitState {
                exists: true,
                position: Some((1.0, 2.0, 3.0)),
                ..Default::default()
            }),
        );
        s.set_unit(
            "mouseover",
            Some(UnitState {
                exists: true,
                position: Some((4.0, 5.0, 6.0)),
                ..Default::default()
            }),
        );

        assert_eq!(
            s.eval::<(f64, f64, f64)>(r#"return UnitPosition("target")"#)
                .unwrap(),
            (1.0, 2.0, 3.0)
        );
        assert_eq!(
            s.eval::<(f64, f64, f64)>("return CursorPosition()")
                .unwrap(),
            (4.0, 5.0, 6.0)
        );
        assert_eq!(
            s.eval::<Option<f64>>(r#"return UnitPosition("pet")"#)
                .unwrap(),
            None,
            "no pet snapshot pushed at all"
        );
    }
}
