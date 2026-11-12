//! SuperWoW (<https://github.com/balakethelock/SuperWoW>) compatibility. Its own public wiki is
//! the spec, not its (closed-source) binary. Most of its Lua surface lives beside the stock
//! function it extends (`script/unit/bindings.rs`'s `UnitExists`, `Model::unit`'s unit-id
//! grammar); this file is what has no other home: the detection globals, and the standalone
//! functions SuperWoW adds rather than extends.

use mlua::{Lua, Value};

use super::super::Model;
use crate::script::binding_abi::string_arg;

/// A quest chat link, the DLL's own `|cffffff00|Hquest:%d:%d|h[%s]|h|r` (its format string, read
/// off `SuperWoWhook.dll`). Shared by `GetQuestLinkForLogIndex` and `GetQuestLinkForID`, which
/// upstream builds with the one formatter.
fn quest_link(quest_id: u32, level: u32, title: &str) -> String {
    format!("|cffffff00|Hquest:{quest_id}:{level}|h[{title}]|h|r")
}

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

/// The detection pair, **measured off the shipped `SuperWoWhook.dll` rather than guessed**: it
/// carries `superwowInfo.lua` and the two assignments that file makes, verbatim —
/// `SUPERWOW_STRING="SuperWoW 2.2 by Balake"` and `SUPERWOW_VERSION="2.2"`.
///
/// Two things that correction fixed. The string had been `"SuperWoW 2.2"`, missing the author
/// clause. And the version had been the Lua **number** `2.2` where upstream assigns a quoted
/// **string**: every reader in grom's corpus goes through `tonumber(SUPERWOW_VERSION)` or plain
/// truthiness (pfUI `api/api.lua:13`, `modules/superwow.lua:80`, SuperAPI `:2`, Atlas-CFM
/// `Interactions.lua:342`), and one of them defaults with `tonumber(SUPERWOW_VERSION or "0.0")`
/// (`Gromissingcrafts/src/Compatibility.lua:10`) — a string default, which is the author telling
/// us what they expect. A number works for all of those; it differs under `type()`, and the point
/// of a detection value is that it is indistinguishable from the real one.
const SUPERWOW_VERSION: &str = "2.2";
const SUPERWOW_STRING: &str = "SuperWoW 2.2 by Balake";

/// A row or id argument under the DLL's `lua_isnumber` test: a number or a numeric string is
/// the value, anything else raises the function's own `Usage:` line. A negative or fractional
/// number passes the test and names no row, which is `None` rather than a raise.
fn index_arg(lua: &Lua, v: Value, usage: &'static str) -> mlua::Result<Option<usize>> {
    match lua.coerce_number(v)? {
        Some(n) => Ok((n >= 0.0 && n.is_finite()).then_some(n as usize)),
        None => Err(mlua::Error::RuntimeError(usage.into())),
    }
}

/// [`index_arg`] narrowed to the world map's continent and zone indices.
fn map_index(lua: &Lua, v: Value, usage: &'static str) -> mlua::Result<Option<u32>> {
    Ok(index_arg(lua, v, usage)?.and_then(|i| u32::try_from(i).ok()))
}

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
    // The link is `|cffffff00|Hquest:%d:%d|h[%s]|h|r`, **the DLL's own format string**, read off
    // its string pool beside these two names. It had been built here without the colour wrapper,
    // on the reasoning that it matched the stock quest-log shift-click — but 1.12 has no quest
    // links at all, so there was no stock shape to match and the measured one is the only
    // authority. A header row has no link — nil, not a link to quest 0 — and the level is the
    // row's, which is what a receiver's tooltip shows.
    g.set(
        "GetQuestIDForLogIndex",
        lua.create_function(|lua, index: Value| {
            let index = index_arg(lua, index, "Usage: GetQuestIDForLogIndex(questIndex)")?;
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(index
                .and_then(|i| i.checked_sub(1))
                .and_then(|i| model.quest_log.entries.get(i))
                .map(|e| e.quest_id))
        })?,
    )?;
    g.set(
        "GetQuestLinkForLogIndex",
        lua.create_function(|lua, index: Value| {
            let index = index_arg(lua, index, "Usage: GetQuestLinkForLogIndex(questIndex)")?;
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(index
                .and_then(|i| i.checked_sub(1))
                .and_then(|i| model.quest_log.entries.get(i))
                .filter(|e| !e.is_header && e.quest_id != 0)
                .map(|e| quest_link(e.quest_id, e.level, &e.title)))
        })?,
    )?;

    // GetQuestLinkForID(questID): the same link for a quest named by **id** rather than by log
    // row — `GetQuestLinkForLogIndex`'s sibling, and the one of the pair that does not need the
    // quest to be in the log at all.
    //
    // **Partial, and the gap is one feed.** This answers from the quest log, which is the only
    // id-to-title source the VM holds. Upstream reaches further: its next string after this one's
    // usage line is `Requesting quest ID %d from server`, so a quest the log does not hold is a
    // `CMSG_QUEST_QUERY` and a nil until the answer lands. This client already has that exact
    // machinery app-side — `ui_quest_log.rs`'s ask-once `QuestLog::template` cache, over the same
    // opcode — so finishing the row means a request queue out of here and a (id → title, level)
    // feed back, not new protocol work. Until then a quest outside the log is nil, which is also
    // what upstream answers on the first call for one.
    g.set(
        "GetQuestLinkForID",
        lua.create_function(|lua, quest_id: Value| {
            let quest_id = index_arg(lua, quest_id, "Usage: GetQuestLinkForID(questID)")?
                .and_then(|id| u32::try_from(id).ok());
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(quest_id.filter(|id| *id != 0).and_then(|id| {
                model
                    .quest_log
                    .entries
                    .iter()
                    .find(|e| !e.is_header && e.quest_id == id)
                    .map(|e| quest_link(e.quest_id, e.level, &e.title))
            }))
        })?,
    )?;

    // UnitPosition(unitid): world XYZ, fed only for tokens a `ui_unit.rs`/`ui_tooltip.rs` feed
    // site has a `Transform` beside (player/target/targettarget/npc/mouseover so far, per
    // `docs/ADDON_COMPAT.md` — party/raid/pet aren't wired yet, so read as absent, not an error).
    g.set(
        "UnitPosition",
        lua.create_function(|lua, token: Value| {
            let token = string_arg(lua, token, "Usage: UnitPosition(\"unit\")")?;
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let position = model.unit(&token).and_then(|u| u.position);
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

    // Clickthrough([0|1]): click-through on lootless corpses — the pile after an AoE pull, where
    // the one body you want is behind four empty ones. **Live**: the world pick skips a dead unit
    // with no loot for us while this is set (`benilla-app`'s `target::ClickthroughCorpses`, read
    // once a frame beside the other VM drains). The test it applies is `CanLootUnit`'s own, so
    // "lootless" means the same thing to both verbs and to the loot sparkle.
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
    // Answers nampower's return for the same name: `1` while `"mouseover"` names a unit after
    // the call, nil when it names none.
    g.set(
        "SetMouseoverUnit",
        lua.create_function(|lua, token: Option<String>| {
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            // Through the one resolver every unit verb shares, so a GUID, a `markN` or an `owner`
            // suffix pins as a plain token does. `"mouseover"` itself is the exception: the
            // resolver would consult the override, so that one token reads the engine's own
            // hover and `SetMouseoverUnit("mouseover")` cannot alias onto its own stale value.
            let guid = token
                .as_deref()
                .and_then(|t| {
                    if t.eq_ignore_ascii_case("mouseover") {
                        model.units_by_lower.get("mouseover")
                    } else {
                        model.unit(t)
                    }
                })
                .map(|u| u.guid)
                .filter(|g| *g != 0);
            model.mouseover_override = guid;
            Ok(model
                .unit("mouseover")
                .is_some_and(|u| u.guid != 0)
                .then_some(1))
        })?,
    )?;

    // SpellInfo(spellid) → name, rank, texture, minRange, maxRange. The first three come from
    // `spellbook::spell_display`, the same two-source lookup ClassicAPI's `C_Spell` getters read:
    // the player's own book, then the host's `Spell.dbc` probe — so this reaches every shipped
    // spell, as the real mod does, and not just the ~200 one character has learned. The range pair
    // is the spell's `SpellRange.dbc` row through the host's range probe, unmodified; the no-host
    // case narrows to the book alone and a nil pair (`docs/ADDON_COMPAT.md`).
    g.set(
        "SpellInfo",
        lua.create_function(|lua, spell_id: Option<u32>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(d) =
                spell_id.and_then(|id| crate::script::spellbook::spell_display(&model, id))
            else {
                return Ok(mlua::MultiValue::new());
            };
            let range = spell_id.and_then(|id| super::classic_api::spell::table_range(&model, id));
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
                // With no range table behind the VM the pair is nil rather than a fabricated 0,
                // which an addon would read as "melee".
                range.map_or(Value::Nil, |(min, _)| Value::Number(min)),
                range.map_or(Value::Nil, |(_, max)| Value::Number(max)),
            ]))
        })?,
    )?;

    // CombatLogAdd(text): append one line to `WoWCombatLog.txt`, the file `/combatlog` opens —
    // not a chat window, and not an event. BigWigs is both of its readers in grom's corpus and
    // they use it for the two things it is for: `MageTools.lua:761` writes its own debug trace
    // into the combat log under a `fileDebug` profile flag, and `SpellRequests.lua:6` tests the
    // name's mere existence as its SuperWoW detection (`if CombatLogAdd then hasSuperWow = true`),
    // which is the whole module's gate.
    //
    // Queued rather than written here: the file lives on the app's `ChatWindows`
    // (`ui_chat/logging.rs`), where every routed line already goes, so one writer owns it and a
    // `CombatLogAdd` line is stamped exactly as a combat line is. A line while the log is closed
    // is dropped by the same rule every routed line follows, which is upstream's behaviour too —
    // the function appends to an open file.
    //
    // GetWeaponEnchantID(): the two temporary weapon enchantments' own ids, main hand then off
    // hand, nil for a weapon with none — the one thing `GetWeaponEnchantInfo` cannot say. The
    // reference reads that very dword as its gate (`0x4c97f8`, nonzero, no DBC lookup) and then
    // reports only that there *was* one, so on the stock surface no addon can tell Windfury from
    // Rockbiter, or a shaman's imbue from a rogue's poison.
    //
    // **The shape is a reading, not a measurement**: upstream publishes no usage string (the
    // function takes no argument) and nothing in grom's corpus calls it. Two returns in main-then-
    // off-hand order is the shape its sibling already answers in — `GetWeaponEnchantInfo` is six
    // values as two triples in that order — and a caller reading only the first gets the hand that
    // matters either way.
    g.set(
        "GetWeaponEnchantID",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let id = |hand: usize| -> Value {
                match model.weapon_enchants[hand] {
                    Some(e) => Value::Integer(i64::from(e.enchant_id)),
                    None => Value::Nil,
                }
            };
            Ok(mlua::MultiValue::from_vec(vec![id(0), id(1)]))
        })?,
    )?;

    // GetMapBoundaries(continentIndex, zoneIndex) and
    // GetMapPositionWorldLoc(continentIndex, zoneIndex, mapX, mapY): the world rect a map covers,
    // and the inverse of `GetPlayerMapPosition` — a point on the map back to world coordinates.
    // Both indices are the pair `SetMapZoom` takes, 1-based, with zone `0` meaning the whole
    // continent; they resolve through `worldmap::loc_rect_at`, the same windowing the hover grid
    // does, so no two readers of a selection can disagree about which rect it means.
    //
    // **The position maths is this client's own forward projection, inverted.**
    // `benilla-world`'s `map_proj::zone_world` is the reference's `0x4a7100`, whose own note is
    // that used one axis per call it inverts `zone_uv` — the function `GetPlayerMapPosition`
    // answers from. Transcribed here rather than called because `benilla-ui` does not depend on
    // `benilla-world`; the round trip is asserted in a test, which is the thing that actually
    // keeps the two in step.
    //
    // `mapX` is the horizontal fraction and so the world **Y** axis, `mapY` the vertical and so
    // world **X** — `WorldMapArea`'s own convention (its left/right are world Y, its top/bottom
    // world X), and the reason the returns are named world *loc* rather than x and y.
    //
    // **What could not be settled**: upstream publishes the argument list and not the returns, and
    // nothing in grom's corpus calls either. `GetMapBoundaries` answers the four in
    // `WorldMapArea.dbc`'s own field order — LocLeft, LocRight, LocTop, LocBottom — which is the
    // order the row is laid out in and the only order with any evidence behind it.
    g.set(
        "GetMapBoundaries",
        lua.create_function(|lua, (c, z): (Value, Value)| {
            const USAGE: &str = "Usage: GetMapBoundaries(continentIndex, zoneIndex)";
            let (c, z) = (map_index(lua, c, USAGE)?, map_index(lua, z, USAGE)?);
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some((l, r, t, b)) = c.and_then(|c| {
                crate::script::worldmap::loc_rect_at(&model.worldmap, c, z.unwrap_or(0))
            }) else {
                return Ok(mlua::MultiValue::new());
            };
            Ok(mlua::MultiValue::from_vec(vec![
                Value::Number(f64::from(l)),
                Value::Number(f64::from(r)),
                Value::Number(f64::from(t)),
                Value::Number(f64::from(b)),
            ]))
        })?,
    )?;
    g.set(
        "GetMapPositionWorldLoc",
        lua.create_function(|lua, (c, z, map_x, map_y): (Value, Value, Value, Value)| {
            const USAGE: &str =
                "Usage: GetMapPositionWorldLoc(continentIndex, zoneIndex, mapX, mapY)";
            let (c, z) = (map_index(lua, c, USAGE)?, map_index(lua, z, USAGE)?);
            let (map_x, map_y) = (lua.coerce_number(map_x)?, lua.coerce_number(map_y)?);
            if map_x.is_none() || map_y.is_none() {
                return Err(mlua::Error::RuntimeError(USAGE.into()));
            }
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let rect = c.and_then(|c| {
                crate::script::worldmap::loc_rect_at(&model.worldmap, c, z.unwrap_or(0))
            });
            let (Some((l, r, t, b)), Some(u), Some(v)) = (rect, map_x, map_y) else {
                return Ok(mlua::MultiValue::new());
            };
            let wy = f64::from(l) - (f64::from(l) - f64::from(r)) * u;
            let wx = f64::from(t) - (f64::from(t) - f64::from(b)) * v;
            Ok(mlua::MultiValue::from_vec(vec![
                Value::Number(wx),
                Value::Number(wy),
            ]))
        })?,
    )?;

    // TrackUnit("unit") / UntrackUnit("unit"): put a minimap tracking dot on a named unit, and
    // take it off. The set is by **guid**, not by token, so a tracked raid member keeps its dot
    // while the roster shuffles its token out from under it.
    //
    // Why this is a real feature rather than a cosmetic one: 1.12 draws party members on the
    // minimap and **raid members nowhere** (`minimap::blips::emit_party_dots` walks
    // `party_slots()`, which is what the reference's own placement does). pfUI calls `TrackUnit`
    // for all four party and all forty raid tokens on every `PARTY_MEMBERS_CHANGED`,
    // `RAID_ROSTER_UPDATE` and `PLAYER_ENTERING_WORLD` under `C.unitframes.track_group`
    // (`modules/superwow.lua:96-127`), each inside a `pcall` — so on a client without the
    // function the whole feature is simply absent, which is what it has been here.
    //
    // The dot is drawn by the same always-show clause the reference's own creature tracking uses
    // (`UNIT_DYNFLAG_TRACK_UNIT`, `0x5ed210`), so a tracked unit gets the ordinary tracked-unit
    // cell, hover name and distance cull, and nothing new had to be drawn. A token naming
    // nothing live is ignored rather than raising: pfUI calls these on units that may have just
    // left the group, which is exactly the case its `pcall` is defending against.
    for (name, usage, track) in [
        ("TrackUnit", "Usage: TrackUnit(\"unit\")", true),
        ("UntrackUnit", "Usage: UntrackUnit(\"unit\")", false),
    ] {
        g.set(
            name,
            lua.create_function(move |lua, token: Value| {
                let token = string_arg(lua, token, usage)?;
                let mut model = lua.app_data_mut::<Model>().expect("model app_data");
                let guid = model.unit(&token).map(|u| u.guid).filter(|g| *g != 0);
                if let Some(guid) = guid {
                    if track {
                        model.tracked_units.insert(guid);
                    } else {
                        model.tracked_units.remove(&guid);
                    }
                }
                Ok(())
            })?,
        )?;
    }

    // CanLootUnit("unit"): whether that unit's corpse holds loot for us. Needs no new feed —
    // [`UnitState`] already carries `dynamic_flags` raw and `dead`, so this is the same two-part
    // test the loot sparkle makes on the engine side (`creature_anim/spell_visual.rs`'s
    // `shows_loot_sparkle`: `unit_is_dead() && unit_lootable()`), read through the token map
    // instead of the ECS. One source of truth: a corpse that sparkles answers 1 here.
    //
    // `UNIT_DYNFLAG_LOOTABLE` (bit `0x1` of `UNIT_DYNAMIC_FLAGS`) is **per viewer** on the server
    // — vmangos raises it only for players who may actually loot — so permission is already in
    // the bit, and "can" means can, not merely "has loot". A unit with no descriptor (an
    // out-of-range party member, a token naming nothing) answers nil rather than 0.
    //
    // 1 or nil, the shape every 1.12 predicate answers in, which an addon tests with `== 1`.
    g.set(
        "CanLootUnit",
        lua.create_function(|lua, token: Value| {
            // The usage line spells the name as the DLL's own string does, lower-case `l`.
            let token = string_arg(lua, token, "Usage: CanlootUnit(\"unit\")")?;
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let u = model.unit(&token);
            Ok(crate::script::binding_abi::flag(
                u.is_some_and(|u| u.dead && u.dynamic_flags & 0x1 != 0),
            ))
        })?,
    )?;

    // UnitNameplate("unit"): that unit's nameplate frame, nil when it has none up. The same
    // lookup ClassicAPI's `C_NamePlate.GetNamePlateForUnit` makes, through the same
    // `plate_frame` wrapper, so the two names cannot hand back different objects for one plate —
    // which matters here, since an addon may well feature-detect one and fall back to the other.
    //
    // benilla's plates are engine frames with no FrameXML container, so this is the plate itself
    // (see `compat/classic_api/nameplate.rs`'s header for the same note about modern's wrapper).
    g.set(
        "UnitNameplate",
        lua.create_function(|lua, token: Value| {
            let token = string_arg(lua, token, "Usage: UnitNameplate(\"unit\")")?;
            let frame = {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                model
                    .unit(&token)
                    .map(|u| u.guid)
                    .filter(|g| *g != 0)
                    .and_then(|g| model.nameplates.frame_for_guid(g))
            };
            match frame {
                Some(frame) => Ok(Some(super::classic_api::nameplate::plate_frame(
                    lua, frame,
                )?)),
                None => Ok(None),
            }
        })?,
    )?;

    // GetSpeed() → runSpeed, swimSpeed: the player's two speed rates in yards a second, where 7
    // is an unbuffed run. They are the speed block's own `run` and `swim` fields, the rates the
    // server sets with a mount, a snare or a swim-speed buff, so the pair holds its value while
    // the player stands still; the speed the player is moving at this tick is a different
    // number, which ClassicAPI's `GetUnitSpeed` answers.
    g.set(
        "GetSpeed",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok((
                f64::from(model.self_movement.run_speed),
                f64::from(model.self_movement.swim_speed),
            ))
        })?,
    )?;

    // The second argument is the DLL's own: its usage string reads `CombatLogAdd("text" [,
    // addToRawLog])`, printed beside the `Logs\WoWCombatLog.txt` literal it writes to. Truthy,
    // the line also goes to `Logs\WoWRawCombatLog.txt` — **SuperWoW's second log file**, which
    // is its own literal a few strings further on in the same pool, and which `ui_chat/logging.rs`
    // now keeps: the same combat lines with each unit named by its GUID, the `arg2` form
    // `RAW_COMBATLOG` carries. That is what "the raw log" names, and it is a correction: this
    // argument was first read as "fire the event", an inference from the name alone that the
    // second literal settles.
    //
    // Deviation, deliberate: upstream also accepts no argument (and writes nothing). Anything
    // that is not a string or a number is ignored rather than raising, because the one real
    // caller builds its argument by concatenation and a raise inside a debug-trace helper would
    // take the addon down for a reason the player cannot act on.
    g.set(
        "CombatLogAdd",
        lua.create_function(|lua, (line, raw): (Option<Value>, Option<Value>)| {
            let text = match line {
                Some(Value::String(s)) => s.to_str().map(|s| s.to_string()).ok(),
                Some(Value::Integer(n)) => Some(n.to_string()),
                Some(Value::Number(n)) => Some(n.to_string()),
                _ => None,
            };
            let Some(text) = text.filter(|t| !t.is_empty()) else {
                return Ok(());
            };
            let also_raw = !matches!(raw, None | Some(Value::Nil) | Some(Value::Boolean(false)))
                && !matches!(&raw, Some(Value::Integer(0)))
                && !matches!(&raw, Some(Value::Number(n)) if *n == 0.0);
            lua.app_data_mut::<Model>()
                .expect("model app_data")
                .combat_log_adds
                .push((text, also_raw));
            Ok(())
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
        assert_eq!(
            s.eval::<Option<i64>>(r#"return SetMouseoverUnit("target")"#)
                .unwrap(),
            Some(1),
            "1 when the token ends up naming a unit"
        );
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
                on_next_swing: false,
                auto_repeat: false,
                resets_melee_swing: false,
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

    /// `Clickthrough()`'s flag, for the world pick (`benilla-app`'s `target::ClickthroughCorpses`).
    #[must_use]
    pub fn clickthrough_corpses(&self) -> bool {
        self.model_mut().clickthrough_corpses
    }

    /// `CombatLogAdd` lines since the last drain, each with its `addToRawLog` flag: the combat
    /// log takes every line, SuperWoW's raw log the flagged ones.
    pub fn take_combat_log_adds(&mut self) -> Vec<(String, bool)> {
        std::mem::take(&mut self.model_mut().combat_log_adds)
    }

    /// The `TrackUnit` set as a sorted slice of guids, for the minimap's blip pass; empty when
    /// nothing is tracked, which is the usual case and allocates nothing.
    ///
    /// A copy rather than a borrow because the caller holds the VM through a `NonSendMut` it then
    /// spends elsewhere, and because the set is at most the player's own raid — forty-odd `u64`s.
    /// Sorted, so the blip pass binary-searches it instead of keeping an index of its own.
    pub fn tracked_units(&self) -> Vec<u64> {
        self.model_mut().tracked_units.iter().copied().collect()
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
            Some("|cffffff00|Hquest:1234:5|h[Kobold Camp Cleanup]|h|r".to_string())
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
            "GetQuestIDForLogIndex(-1)",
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

    /// The detection pair, exactly as the shipped `SuperWoWhook.dll`'s own `superwowInfo.lua`
    /// assigns it — read off the binary, not inferred from the wiki.
    ///
    /// Both are **strings**. The version had been a Lua number here, which every reader in grom's
    /// corpus survives (they all `tonumber` it or test truthiness) and `type()` does not — and a
    /// detection value whose type differs from the real one is a detection value that can be
    /// caught out. pfUI's own gate is the numeric one, so it is asserted here too.
    #[test]
    fn the_detection_pair_is_the_dlls_own_two_assignments() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<(String, String)>("return SUPERWOW_VERSION, SUPERWOW_STRING")
                .unwrap(),
            ("2.2".into(), "SuperWoW 2.2 by Balake".into())
        );
        assert_eq!(
            s.eval::<(String, String)>("return type(SUPERWOW_VERSION), type(SUPERWOW_STRING)")
                .unwrap(),
            ("string".into(), "string".into()),
            "quoted in `superwowInfo.lua`, so quoted here"
        );
        assert!(
            s.eval::<bool>("return tonumber(SUPERWOW_VERSION) >= 1.5")
                .unwrap(),
            "pfUI's own gate (`modules/superwow.lua:80`), which enables its GUID-to-name hook \
             over the combat text"
        );
    }

    /// `GetQuestLinkForID` answers the same link as the log-index form for a quest the log holds,
    /// and nil for one it does not — see its own comment for the feed that would close that.
    #[test]
    fn the_link_by_id_agrees_with_the_link_by_row() {
        let mut s = UiScript::new().unwrap();
        s.set_quest_log(crate::script::QuestLogState {
            entries: vec![
                crate::script::QuestLogEntryView {
                    title: "Durotar".into(),
                    is_header: true,
                    ..Default::default()
                },
                crate::script::QuestLogEntryView {
                    title: "Kobold Camp Cleanup".into(),
                    quest_id: 1234,
                    level: 5,
                    ..Default::default()
                },
            ],
            ..Default::default()
        });
        assert!(s
            .eval::<bool>(
                "return GetQuestLinkForID(1234) == GetQuestLinkForLogIndex(2)
                    and GetQuestLinkForID(1234) ~= nil"
            )
            .unwrap());
        assert_eq!(
            s.eval::<Option<String>>("return GetQuestLinkForID(9999)")
                .unwrap(),
            None,
            "a quest the log does not hold: the server round trip is not built"
        );
        assert_eq!(
            s.eval::<Option<String>>("return GetQuestLinkForID(0)")
                .unwrap(),
            None,
            "quest 0 is a header's id, never a quest"
        );
    }

    /// The map pair: `GetMapBoundaries` hands back the `WorldMapArea` rect, and
    /// `GetMapPositionWorldLoc` is the **inverse of `GetPlayerMapPosition`** — which is the
    /// assertion that matters, because the maths is transcribed from `benilla-world`'s own
    /// forward projection rather than shared with it.
    #[test]
    fn the_map_pair_round_trips_against_the_forward_projection() {
        use crate::script::{WorldMapContinentView, WorldMapZoneView};

        // Durotar-shaped numbers: left/right are world Y, top/bottom world X, and both axes run
        // DOWNWARD with the map (the reference's `1 − t` law), which is why left > right.
        const ZONE: (f32, f32, f32, f32) = (-500.0, -5000.0, 1000.0, -2000.0);
        let mut s = UiScript::new().unwrap();
        s.set_world_map_catalog(vec![WorldMapContinentView {
            name: "Kalimdor".into(),
            map_file: "Kalimdor".into(),
            map_id: 1,
            world_rect: (0.0, 0.0, 1.0, 1.0),
            // The fixture draws no stitched world, so its art rect is its click box.
            world_art_rect: (0.0, 0.0, 1.0, 1.0),
            loc_rect: (0.0, -10000.0, 5000.0, -5000.0),
            zone_grid: Vec::new(),
            zones: vec![WorldMapZoneView {
                name: "Durotar".into(),
                loc_rect: ZONE,
                ..Default::default()
            }],
        }]);

        assert_eq!(
            s.eval::<(f64, f64, f64, f64)>("return GetMapBoundaries(1, 1)")
                .unwrap(),
            (-500.0, -5000.0, 1000.0, -2000.0),
            "WorldMapArea.dbc's own field order: LocLeft, LocRight, LocTop, LocBottom"
        );
        assert_eq!(
            s.eval::<(f64, f64, f64, f64)>("return GetMapBoundaries(1, 0)")
                .unwrap(),
            (0.0, -10000.0, 5000.0, -5000.0),
            "zone 0 is the whole continent, as SetMapZoom means it"
        );

        // The three fixed points of the lerp, each a corner a caller can check by hand.
        assert_eq!(
            s.eval::<(f64, f64)>("return GetMapPositionWorldLoc(1, 1, 0, 0)")
                .unwrap(),
            (1000.0, -500.0),
            "(0,0) is the map's top-left, which is (LocTop, LocLeft) in world terms"
        );
        assert_eq!(
            s.eval::<(f64, f64)>("return GetMapPositionWorldLoc(1, 1, 1, 1)")
                .unwrap(),
            (-2000.0, -5000.0),
            "and (1,1) the bottom-right"
        );
        assert_eq!(
            s.eval::<(f64, f64)>("return GetMapPositionWorldLoc(1, 1, 0.5, 0.5)")
                .unwrap(),
            (-500.0, -2750.0),
            "the centre"
        );

        // The round trip, against `map_proj::zone_uv`'s own law transcribed as the forward
        // direction: a world point projected to a map fraction comes back as itself.
        for (wx, wy) in [(0.0f32, -1000.0f32), (-1500.0, -4000.0), (900.0, -600.0)] {
            let (l, r, t, b) = ZONE;
            let u = 1.0 - (wy - r) / (l - r);
            let v = 1.0 - (wx - b) / (t - b);
            let (bx, by) = s
                .eval::<(f64, f64)>(&format!("return GetMapPositionWorldLoc(1, 1, {u}, {v})"))
                .unwrap();
            assert!(
                (bx - f64::from(wx)).abs() < 0.5 && (by - f64::from(wy)).abs() < 0.5,
                "round trip from ({wx}, {wy}) through ({u}, {v}) came back ({bx}, {by})"
            );
        }

        // A continent or zone index nothing holds answers nothing, not a zero.
        assert_eq!(
            s.eval::<Option<f64>>("return GetMapBoundaries(9, 1)")
                .unwrap(),
            None
        );
        assert_eq!(
            s.eval::<Option<f64>>("return GetMapBoundaries(1, 9)")
                .unwrap(),
            None
        );
        let err = s
            .eval::<Option<f64>>("return GetMapPositionWorldLoc(1, 1, 0.5)")
            .unwrap_err();
        assert!(
            format!("{err}").contains("Usage: GetMapPositionWorldLoc("),
            "a missing coordinate is not a zero: {err}"
        );
    }

    /// `TrackUnit`/`UntrackUnit` keep a set of **guids**, so a tracked raid member keeps its dot
    /// while the roster shuffles its token; and a token naming nothing is ignored, not raised,
    /// because pfUI calls these on units that may have just left the group.
    #[test]
    fn track_unit_keeps_a_sorted_guid_set_and_untrack_removes_from_it() {
        let mut s = UiScript::new().unwrap();
        let unit = |guid: u64| {
            Some(UnitState {
                exists: true,
                has_object: true,
                guid,
                ..Default::default()
            })
        };
        s.set_unit("raid1", unit(0x30));
        s.set_unit("raid2", unit(0x10));
        s.set_unit("raid3", unit(0x20));
        assert!(s.tracked_units().is_empty());

        s.run(
            r#"TrackUnit("raid1") TrackUnit("raid2") TrackUnit("raid3")
               TrackUnit("raid2")
               TrackUnit("raid9")"#,
        )
        .unwrap();
        assert_eq!(
            s.tracked_units(),
            vec![0x10, 0x20, 0x30],
            "sorted, deduplicated, and a token naming nothing added nothing"
        );
        assert!(s.errors().is_empty(), "handler errors: {:?}", s.errors());

        s.run(r#"UntrackUnit("raid3") UntrackUnit("raid9")"#)
            .unwrap();
        assert_eq!(s.tracked_units(), vec![0x10, 0x30]);
        assert!(
            s.tracked_units().windows(2).all(|w| w[0] < w[1]),
            "the blip pass binary-searches this, so the order is load-bearing"
        );
        assert!(s.errors().is_empty(), "handler errors: {:?}", s.errors());
    }

    /// `CanLootUnit("unit")` is the loot sparkle's own two-part test read through the token map:
    /// dead, and `UNIT_DYNAMIC_FLAGS` bit `0x1`. A unit with no descriptor answers nil, not 0.
    #[test]
    fn can_loot_unit_is_dead_plus_the_lootable_bit() {
        let mut s = UiScript::new().unwrap();
        let unit = |dead: bool, flags: u32| {
            Some(UnitState {
                exists: true,
                has_object: true,
                dead,
                dynamic_flags: flags,
                ..Default::default()
            })
        };
        s.set_unit("target", unit(true, 0x1));
        s.set_unit("mouseover", unit(true, 0x4)); // tapped by someone else, no loot for us
        s.set_unit("focus", unit(false, 0x1)); // alive and flagged: not a corpse yet

        assert_eq!(s.eval::<i64>(r#"return CanLootUnit("target")"#).unwrap(), 1);
        assert_eq!(
            s.eval::<Option<i64>>(r#"return CanLootUnit("mouseover")"#)
                .unwrap(),
            None,
            "nil, not 0 — the 1.12 predicate shape"
        );
        assert_eq!(
            s.eval::<Option<i64>>(r#"return CanLootUnit("focus")"#)
                .unwrap(),
            None,
            "the bit alone is not enough: the sparkle tests dead as well"
        );
        assert_eq!(
            s.eval::<Option<i64>>(r#"return CanLootUnit("party1")"#)
                .unwrap(),
            None,
            "no snapshot at all"
        );
    }

    /// `GetSpeed()` is the run and swim rates, not the speed moved at: a moving player's current
    /// speed does not show in it, and both are 0 before the speed block arrives.
    #[test]
    fn get_speed_is_the_run_and_swim_rates() {
        let mut s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<(f64, f64)>("return GetSpeed()").unwrap(),
            (0.0, 0.0)
        );
        s.set_self_movement(crate::script::SelfMovement {
            speed: 2.5,      // walking
            run_speed: 14.0, // epic mount
            swim_speed: 4.722_222,
            ..Default::default()
        });
        let (run, swim) = s.eval::<(f64, f64)>("return GetSpeed()").unwrap();
        assert_eq!(run, 14.0);
        assert!((swim - 4.722_222).abs() < 1e-5);
        assert_eq!(s.arity("GetSpeed()").unwrap(), 2);
    }

    /// `CombatLogAdd(text)` queues one line per call, in order, for the app to append to
    /// `WoWCombatLog.txt`; the drain empties it.
    ///
    /// The shapes are its two real callers': BigWigs builds its argument by concatenation
    /// (`MageTools.lua:762`, `"MageTools: " .. msg`), and `SpellRequests.lua:6` only ever tests
    /// that the name exists.
    #[test]
    fn combat_log_add_queues_each_line_and_the_drain_empties_it() {
        let mut s = UiScript::new().unwrap();
        assert!(
            s.eval::<bool>("return CombatLogAdd ~= nil").unwrap(),
            "the name's mere existence is BigWigs' SuperWoW detection"
        );
        assert!(s.take_combat_log_adds().is_empty());

        s.run(
            r#"RawN, RawA1, RawA2 = 0, "", ""
               Spy = CreateFrame("Frame", "BenillaRawSpy")
               Spy:SetScript("OnEvent", function()
                   RawN, RawA1, RawA2 = RawN + 1, arg1, arg2
               end)
               Spy:RegisterEvent("RAW_COMBATLOG")
               CombatLogAdd("MageTools: " .. "Scorch 3 on Boss")
               CombatLogAdd(42)
               CombatLogAdd("")
               CombatLogAdd()
               CombatLogAdd({})"#,
        )
        .unwrap();
        assert_eq!(
            s.eval::<i64>("return RawN").unwrap(),
            0,
            "no second argument fires nothing: addon text does not reach a combat-log parser \
             unless its caller asks for that by name"
        );
        assert_eq!(
            s.take_combat_log_adds(),
            vec![
                ("MageTools: Scorch 3 on Boss".to_string(), false),
                ("42".to_string(), false)
            ],
            "a number stringifies; an empty line, no argument and a table each add nothing — and \
             none of them raises, because the one real caller is a debug-trace helper"
        );
        assert!(
            s.take_combat_log_adds().is_empty(),
            "the drain takes the queue rather than copying it"
        );

        // `addToRawLog`, the DLL's own second argument: the line goes to the combat log either
        // way, and to `WoWRawCombatLog.txt` as well when it is set. A `0` is false, as every 1.12
        // flag argument is. It fires no event — that was a first reading of the name, and the
        // DLL's own second log-file literal settles it.
        s.run(r#"CombatLogAdd("BigWigs: pull in 5", 1) CombatLogAdd("quiet", 0)"#)
            .unwrap();
        assert_eq!(
            s.eval::<i64>("return RawN").unwrap(),
            0,
            "the flag names a FILE, not the event"
        );
        assert_eq!(
            s.take_combat_log_adds(),
            vec![
                ("BigWigs: pull in 5".to_string(), true),
                ("quiet".to_string(), false)
            ],
            "the combat log gets both lines; only the flagged one also goes to the raw log"
        );
        assert!(s.errors().is_empty(), "handler errors: {:?}", s.errors());
    }

    /// Every function the DLL publishes a `Usage:` line for raises that line on a missing or
    /// mistyped argument. A number passes a `"unit"` argument (`lua_isstring` coerces it) and a
    /// numeric string passes an index, so neither raises; both simply name nothing.
    #[test]
    fn a_missing_or_mistyped_argument_raises_the_dlls_own_usage_line() {
        let s = UiScript::new().unwrap();
        for (call, usage) in [
            ("UnitPosition()", r#"Usage: UnitPosition("unit")"#),
            ("UnitPosition({})", r#"Usage: UnitPosition("unit")"#),
            ("TrackUnit()", r#"Usage: TrackUnit("unit")"#),
            ("UntrackUnit(true)", r#"Usage: UntrackUnit("unit")"#),
            ("CanLootUnit()", r#"Usage: CanlootUnit("unit")"#),
            ("UnitNameplate()", r#"Usage: UnitNameplate("unit")"#),
            (
                "GetMapBoundaries()",
                "Usage: GetMapBoundaries(continentIndex, zoneIndex)",
            ),
            (
                "GetMapBoundaries(1)",
                "Usage: GetMapBoundaries(continentIndex, zoneIndex)",
            ),
            (
                "GetMapPositionWorldLoc(1, 1, 'x', 0.5)",
                "Usage: GetMapPositionWorldLoc(continentIndex, zoneIndex, mapX, mapY)",
            ),
            (
                "GetQuestIDForLogIndex()",
                "Usage: GetQuestIDForLogIndex(questIndex)",
            ),
            (
                "GetQuestLinkForLogIndex('one')",
                "Usage: GetQuestLinkForLogIndex(questIndex)",
            ),
            ("GetQuestLinkForID()", "Usage: GetQuestLinkForID(questID)"),
        ] {
            let err = s
                .eval::<mlua::MultiValue>(&format!("return {call}"))
                .unwrap_err();
            assert!(format!("{err}").contains(usage), "{call}: {err}");
        }
        for call in [
            "UnitPosition(5)",
            "TrackUnit(5)",
            "CanLootUnit(5)",
            "UnitNameplate(5)",
            "GetQuestIDForLogIndex('1')",
            "GetQuestLinkForID('7')",
            "GetMapBoundaries('1', '0')",
        ] {
            assert!(
                s.eval::<mlua::MultiValue>(&format!("return {call}"))
                    .is_ok(),
                "{call} passes the type test"
            );
        }
    }

    /// `SetMouseoverUnit` takes the whole unit grammar: a GUID pins the unit it names, and a
    /// GUID naming nothing clears.
    #[test]
    fn set_mouseover_unit_takes_a_guid() {
        let mut s = UiScript::new().unwrap();
        s.set_unit(
            "target",
            Some(UnitState {
                exists: true,
                guid: 0xAB,
                name: Some("Framed".into()),
                ..Default::default()
            }),
        );
        assert_eq!(
            s.eval::<Option<i64>>(r#"return SetMouseoverUnit("0x00000000000000AB")"#)
                .unwrap(),
            Some(1)
        );
        assert_eq!(
            s.eval::<String>(r#"return UnitName("mouseover")"#).unwrap(),
            "Framed"
        );
        assert_eq!(
            s.eval::<Option<i64>>(r#"return SetMouseoverUnit("0x00000000000000CD")"#)
                .unwrap(),
            None,
            "a GUID naming nothing live clears the pin"
        );
        assert!(!s.eval::<bool>(r#"return UnitExists("mouseover")"#).unwrap());
    }

    /// `SpellInfo`'s fourth and fifth values are the spell's `SpellRange.dbc` row, bare: the
    /// player's range modifier does not move them, and with no range table they are nil, not 0.
    #[test]
    fn spell_info_carries_the_range_rows_own_pair() {
        use crate::script::RecValue;

        let mut s = UiScript::new().unwrap();
        s.set_spellbook(SpellBookState {
            slots: vec![SpellSlotView {
                spell_id: 116,
                name: "Frostbolt".into(),
                rank: Some("Rank 1".into()),
                ..Default::default()
            }],
            ..Default::default()
        });
        assert_eq!(
            s.eval::<(Option<f64>, Option<f64>)>(
                "local _, _, _, lo, hi = SpellInfo(116) return lo, hi"
            )
            .unwrap(),
            (None, None),
            "no range table behind the VM"
        );
        assert_eq!(s.arity("SpellInfo(116)").unwrap(), 5);

        s.set_spell_rec_probes(
            Box::new(|id, field| match (id, field) {
                (116, "rangeIndex") => Some(RecValue::Int(4)),
                _ => None,
            }),
            Box::new(|_| None),
        );
        s.set_spell_range_probe(Box::new(|index| (index == 4).then_some((5.0, 30.0, 0))));
        s.set_spell_modifier_probe(Box::new(|_, _| Some((0, 110))));
        assert_eq!(
            s.eval::<(f64, f64)>("local _, _, _, lo, hi = SpellInfo(116) return lo, hi")
                .unwrap(),
            (5.0, 30.0)
        );
    }
}
