//! ClassicAPI's `Totem` group: the four slot constants, `GetTotemInfo`, `GetTotemTimeLeft`,
//! `GetTotemDuration` and the `PLAYER_TOTEM_UPDATE` event.
//!
//! **Where the state comes from.** 1.12 has no totem bar and no totem packet; a totem is a
//! creature the server spawns when a summon spell lands. The slot is therefore read off the
//! spell: `Spell.dbc` effects 87–90 are "summon totem, slot 1–4", which are fire, earth, water
//! and air in that order — the order the slot constants name. The host reports each of the
//! player's completed casts ([`UiScript::note_player_cast`]); a cast carrying one of those
//! effects fills its slot with the spell, its icon and its `SpellDuration` lifetime, and the slot
//! empties when that lifetime runs out. Reading the slot off spell data rather than a list of
//! ids is what makes a realm's custom totems work.
//!
//! **What that cannot see.** A totem that dies or is recalled early keeps its slot until its
//! timer ends, since nothing ties the slot to the creature; for the same reason `totemName` is
//! the summon spell's name rather than the creature's, and `TargetTotem` is not provided.
//!
//! **Why the constants matter even to a non-shaman.** pfUI's `modules/totems.lua` keys a table
//! by the four slot constants at module scope, and its module loop runs with no `pcall`: a nil
//! among them stops every module registered after it.
//!
//! `GetTotemDuration` hands back a duration object built by `C_DurationUtil.CreateDuration`,
//! looked up when called so a script that replaces the constructor is honoured. An empty slot
//! answers a zero span.

use mlua::{Lua, MultiValue, ObjectLike, Table, Value};

use super::spell_data as data;
use crate::script::spellbook::spell_display;
use crate::script::{Model, ScriptValue, TotemState, UiScript};

/// `SPELL_EFFECT_SUMMON_TOTEM_SLOT1`; slots 2–4 are the three effect ids after it.
const EFFECT_TOTEM_SLOT1: i64 = 87;
/// The totem tool each slot's spells require, fire first: Fire, Earth, Water, Air Totem.
const TOOLS: [u32; 4] = [5176, 5175, 5177, 5178];

/// The VM's `GetTime()` clock.
fn now(lua: &Lua) -> f64 {
    lua.globals().raw_get("__benilla_now").unwrap_or(0.0)
}

/// A slot argument as a 0-based index, with the two errors every totem getter shares.
fn slot_index(slot: &Value, name: &str) -> mlua::Result<usize> {
    let Some(n) = (match slot {
        Value::Integer(_) | Value::Number(_) => data::number(slot),
        _ => None,
    }) else {
        return Err(mlua::Error::runtime(format!("Usage: {name}(slot)")));
    };
    if !(1.0..5.0).contains(&n) {
        return Err(mlua::Error::runtime(
            "Totem slot must be in range of 1 to 4",
        ));
    }
    Ok(n as usize - 1)
}

/// The live totem in a slot: one whose lifetime has not run out.
fn live(model: &Model, index: usize, now: f64) -> Option<&TotemState> {
    model.totems[index]
        .as_ref()
        .filter(|t| now < t.start + t.duration)
}

impl UiScript {
    /// Tell the totem tracker the player finished casting `spell_id`. A spell with a
    /// summon-totem effect fills that effect's slot and fires `PLAYER_TOTEM_UPDATE`; any other
    /// spell is ignored.
    pub fn note_player_cast(&mut self, spell_id: u32) {
        let lua = self.lua();
        let filled = {
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            let slot = data::ints(&model, spell_id, "effect")
                .into_iter()
                .find_map(|e| {
                    usize::try_from(e - EFFECT_TOTEM_SLOT1)
                        .ok()
                        .filter(|s| *s < 4)
                });
            let Some(slot) = slot else {
                return;
            };
            let duration_ms = model
                .spell_mechanic_probe
                .as_ref()
                .and_then(|p| p(spell_id))
                .map_or(0, |x| x.duration_ms);
            let shown = spell_display(&model, spell_id);
            model.totems[slot] = (duration_ms > 0).then(|| TotemState {
                spell_id,
                name: shown.as_ref().map(|d| d.name.clone()).unwrap_or_default(),
                icon: shown.and_then(|d| d.icon),
                start: now(lua),
                duration: f64::from(duration_ms) / 1000.0,
            });
            slot
        };
        crate::script::tick::fire_event_into(
            lua,
            "PLAYER_TOTEM_UPDATE",
            vec![ScriptValue::Int(filled as i64 + 1)],
        );
    }
}

/// Empties each slot whose totem's lifetime has run out, firing `PLAYER_TOTEM_UPDATE` for it.
/// Called once a tick.
pub(super) fn expire(lua: &Lua) {
    let expired: Vec<usize> = {
        let mut model = lua.app_data_mut::<Model>().expect("model app_data");
        if model.totems.iter().all(Option::is_none) {
            return;
        }
        let now = now(lua);
        let gone: Vec<usize> = (0..4)
            .filter(|&i| model.totems[i].is_some() && live(&model, i, now).is_none())
            .collect();
        for &i in &gone {
            model.totems[i] = None;
        }
        gone
    };
    for slot in expired {
        crate::script::tick::fire_event_into(
            lua,
            "PLAYER_TOTEM_UPDATE",
            vec![ScriptValue::Int(slot as i64 + 1)],
        );
    }
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();

    g.set("FIRE_TOTEM_SLOT", 1)?;
    g.set("EARTH_TOTEM_SLOT", 2)?;
    g.set("WATER_TOTEM_SLOT", 3)?;
    g.set("AIR_TOTEM_SLOT", 4)?;
    g.set("MAX_TOTEMS", 4)?;
    // The two display orders a totem bar picks between: slot order, and the shaman's own
    // earth-first order.
    g.set(
        "STANDARD_TOTEM_PRIORITIES",
        lua.create_sequence_from([1, 2, 3, 4])?,
    )?;
    g.set(
        "SHAMAN_TOTEM_PRIORITIES",
        lua.create_sequence_from([2, 1, 3, 4])?,
    )?;

    // `GetTotemInfo(slot)` -> `haveTotem, totemName, startTime, duration, icon, modRate,
    // spellID`, always seven. An empty slot is `haveTool, "", 0, 0, "", 1, 0`, so the test for a
    // live totem is `startTime > 0`; the two times are whole seconds.
    g.set(
        "GetTotemInfo",
        lua.create_function(|lua, slot: Value| {
            let index = slot_index(&slot, "GetTotemInfo")?;
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let text = |s: &str| lua.create_string(s).map(Value::String);
            Ok(MultiValue::from_vec(match live(&model, index, now(lua)) {
                Some(t) => vec![
                    Value::Boolean(true),
                    text(&t.name)?,
                    Value::Integer(t.start.floor() as i64),
                    Value::Integer(t.duration.floor() as i64),
                    text(t.icon.as_deref().unwrap_or(""))?,
                    Value::Integer(1),
                    Value::Integer(i64::from(t.spell_id)),
                ],
                None => vec![
                    Value::Boolean(super::item::carried_count(&model, TOOLS[index]) > 0),
                    text("")?,
                    Value::Integer(0),
                    Value::Integer(0),
                    text("")?,
                    Value::Integer(1),
                    Value::Integer(0),
                ],
            }))
        })?,
    )?;

    // `GetTotemTimeLeft(slot)` -> whole seconds until the slot's totem expires; 0 for none.
    g.set(
        "GetTotemTimeLeft",
        lua.create_function(|lua, slot: Value| {
            let index = slot_index(&slot, "GetTotemTimeLeft")?;
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let now = now(lua);
            Ok(live(&model, index, now)
                .map_or(0, |t| (t.start + t.duration - now).max(0.0).floor() as i64))
        })?,
    )?;

    // `GetTotemDuration(slot)` -> a fresh duration object spanning the totem's exact lifetime,
    // a zero span for an empty slot.
    g.set(
        "GetTotemDuration",
        lua.create_function(|lua, slot: Value| {
            let index = slot_index(&slot, "GetTotemDuration")?;
            let (start, duration) = {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                live(&model, index, now(lua)).map_or((0.0, 0.0), |t| (t.start, t.duration))
            };
            let create = lua
                .globals()
                .get::<Option<Table>>("C_DurationUtil")?
                .and_then(|t| t.get::<Option<mlua::Function>>("CreateDuration").ok()?);
            let Some(create) = create else {
                return Ok(Value::Nil);
            };
            let object: Table = create.call(())?;
            object.call_method::<()>("SetTimeFromStart", (start, duration))?;
            Ok(Value::Table(object))
        })?,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::script::{RecValue, SpellDbcExtras, SpellLookup, UiScript};

    /// pfUI's line 3, the one that aborts its whole module loop on a nil: a table constructor
    /// keyed by the four slot constants.
    #[test]
    fn the_slot_constants_are_upstreams_and_can_key_a_table() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<(i64, i64, i64, i64, i64)>(
                "return FIRE_TOTEM_SLOT, EARTH_TOTEM_SLOT, WATER_TOTEM_SLOT, AIR_TOTEM_SLOT, \
                        MAX_TOTEMS"
            )
            .unwrap(),
            (1, 2, 3, 4, 4)
        );
        assert_eq!(
            s.eval::<String>(
                "return table.concat(STANDARD_TOTEM_PRIORITIES, ',') .. ' ' .. \
                        table.concat(SHAMAN_TOTEM_PRIORITIES, ',')"
            )
            .unwrap(),
            "1,2,3,4 2,1,3,4"
        );
        assert!(s
            .eval::<bool>(
                "return SHAMAN_TOTEM_PRIORITIES[1] == EARTH_TOTEM_SLOT \
                    and SHAMAN_TOTEM_PRIORITIES[2] == FIRE_TOTEM_SLOT"
            )
            .unwrap());
    }

    #[test]
    fn an_empty_slot_is_seven_values_and_pfuis_guard_loop_finds_nothing() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<(i64, bool, String, i64, i64, String, i64, i64)>(
                "local a, b, c, d, e, f, g = GetTotemInfo(1) \
                 return select('#', GetTotemInfo(1)), a, b, c, d, e, f, g"
            )
            .unwrap(),
            (7, false, String::new(), 0, 0, String::new(), 1, 0)
        );
        // `RefreshList`'s loop in shape: it must complete and show nothing.
        assert_eq!(
            s.eval::<i64>(
                "local count = 0 \
                 for i = 1, MAX_TOTEMS do \
                   local _, _, start, duration, icon = GetTotemInfo(i) \
                   if start and start > 0 and icon and icon ~= \"\" then count = count + 1 end \
                 end \
                 return count"
            )
            .unwrap(),
            0
        );
        assert_eq!(s.eval::<i64>("return GetTotemTimeLeft(4)").unwrap(), 0);
        for (call, want) in [
            ("GetTotemInfo()", "Usage: GetTotemInfo(slot)"),
            ("GetTotemInfo('1')", "Usage: GetTotemInfo(slot)"),
            ("GetTotemInfo(5)", "Totem slot must be in range of 1 to 4"),
            (
                "GetTotemTimeLeft(0)",
                "Totem slot must be in range of 1 to 4",
            ),
            ("GetTotemTimeLeft({})", "Usage: GetTotemTimeLeft(slot)"),
        ] {
            let error = s.run(call).unwrap_err().to_string();
            assert!(error.contains(want), "{call}: {error}");
        }
    }

    /// Searing Totem (3599): effect 87 is the fire slot, 30 s.
    fn shaman() -> UiScript {
        let mut s = UiScript::new().unwrap();
        s.set_spell_rec_probes(
            Box::new(|id, field| match (id, field) {
                (3599, "effect") => Some(RecValue::Ints(vec![87, 0, 0])),
                (8071, "effect") => Some(RecValue::Ints(vec![88, 0, 0])),
                (133, "effect") => Some(RecValue::Ints(vec![2, 0, 0])),
                _ => None,
            }),
            Box::new(|_| None),
        );
        s.set_spell_mechanic_probe(Box::new(|id| {
            matches!(id, 3599 | 8071).then(|| SpellDbcExtras {
                duration_ms: 30_000,
                ..Default::default()
            })
        }));
        s.set_spell_probe(Box::new(|id| {
            (id == 3599).then(|| SpellLookup {
                name: "Searing Totem".into(),
                icon: Some("Interface\\Icons\\Spell_Fire_SearingTotem".into()),
                ..Default::default()
            })
        }));
        s.run(
            "TOTEM = {} local f = CreateFrame('Frame') \
             f:RegisterEvent('PLAYER_TOTEM_UPDATE') \
             f:SetScript('OnEvent', function() table.insert(TOTEM, arg1) end)",
        )
        .unwrap();
        s
    }

    #[test]
    fn a_summon_cast_fills_its_slot_and_the_slot_empties_when_the_totem_expires() {
        let mut s = shaman();
        s.tick(5.5);
        // Not a totem: nothing happens.
        s.note_player_cast(133);
        assert_eq!(s.eval::<i64>("return table.getn(TOTEM)").unwrap(), 0);

        s.note_player_cast(3599);
        assert_eq!(
            s.eval::<(bool, String, i64, i64, String, i64, i64)>("return GetTotemInfo(1)")
                .unwrap(),
            (
                true,
                "Searing Totem".to_string(),
                5,
                30,
                "Interface\\Icons\\Spell_Fire_SearingTotem".to_string(),
                1,
                3599
            )
        );
        // Earth is still empty.
        assert_eq!(
            s.eval::<i64>("local _, _, start = GetTotemInfo(EARTH_TOTEM_SLOT) return start")
                .unwrap(),
            0
        );
        s.tick(10.0);
        assert_eq!(s.eval::<i64>("return GetTotemTimeLeft(1)").unwrap(), 20);
        s.tick(21.0);
        assert_eq!(s.eval::<i64>("return GetTotemTimeLeft(1)").unwrap(), 0);
        assert_eq!(
            s.eval::<i64>("local _, _, start = GetTotemInfo(1) return start")
                .unwrap(),
            0
        );
        // One update when it dropped, one when it expired, both naming the fire slot.
        assert_eq!(
            s.eval::<String>("return table.concat(TOTEM, ',')").unwrap(),
            "1,1"
        );
        assert!(s.take_errors().is_empty());
    }

    #[test]
    fn the_duration_getter_answers_a_span_from_whichever_constructor_is_installed() {
        let mut s = shaman();
        assert!(s
            .eval::<bool>("local d = GetTotemDuration(1) return d:IsZero() and d:HasExpired()")
            .unwrap());
        s.run("Kept = C_DurationUtil C_DurationUtil = nil").unwrap();
        assert!(s.eval::<bool>("return GetTotemDuration(1) == nil").unwrap());
        s.run(
            "C_DurationUtil = C_DurationUtil or {} \
             C_DurationUtil.CreateDuration = function() \
               return { SetTimeFromStart = function(self, a, b) self.a = a self.b = b end } end",
        )
        .unwrap();
        s.tick(2.0);
        s.note_player_cast(8071);
        assert_eq!(
            s.eval::<(f64, f64, f64)>(
                "local d, e = GetTotemDuration(2), GetTotemDuration(3) return d.a, d.b, e.b"
            )
            .unwrap(),
            (2.0, 30.0, 0.0)
        );
        // The layer's own constructor: the totem dropped at 2 s runs 30 s.
        s.run("C_DurationUtil = Kept").unwrap();
        s.tick(10.0);
        assert_eq!(
            s.eval::<(f64, f64, bool)>(
                "local d = GetTotemDuration(2) \
                 return d:GetStartTime(), d:GetRemainingDuration(), d:IsActive()"
            )
            .unwrap(),
            (2.0, 20.0, true)
        );
        assert!(s.take_errors().is_empty());
    }
}
