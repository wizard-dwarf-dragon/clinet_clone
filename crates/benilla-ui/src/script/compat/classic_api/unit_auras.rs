//! ClassicAPI's `C_UnitAuras`: modern, named/positional wrappers over the same per-token
//! `AuraState` lists the 1.12 verbs (`script/aura/mod.rs`) already read — this is a wrapping job,
//! not new aura logic. Field order and names are Retail's own `UnitAuraInfo`/`UnitAura` shape,
//! `brues-code/ClassicAPI`'s own stated model; five of those fields (`source`,
//! `isStealable`, `nameplateShowPersonal`, `isFromPlayerOrPlayerPet`, `canApplyAura`,
//! `isBossAura`, `castByPlayer`, `nameplateShowAll`) have no 1.12 wire data to answer from — same
//! honest `nil` the stock `UnitAura` already pushes for its own three untrackable fields (see
//! `aura::returns`'s comment), not a guess dressed up as data. `classID`/`timeMod` likewise: 1.12
//! has no DBC category for the first, and no time-dilation effects at all, so `timeMod` is always
//! `1`.
//!
//! "Slot" here is the aura's 1-based list position, same as `index`: 1.12's wire has no separate
//! slot numbering, and every slot-addressed verb below is index-addressed in a slot's clothing.

use mlua::{Lua, Table, Value, Variadic};

use crate::script::{AuraState, Model};

/// `HELPFUL`/`HARMFUL`/`CANCELABLE`/`NOT_CANCELABLE`, pipe- or space-delimited, case-insensitive —
/// the same mask `aura::Filter`/`player_buff::PlayerBuffFilter` already parse, kept local rather
/// than widening either's visibility. Modern `C_UnitAuras` defaults to `HELPFUL` alone where 1.12's
/// own `UnitAura` defaults to both signs; ClassicAPI backports the modern default.
#[derive(Clone, Copy)]
struct Filter {
    helpful: bool,
    harmful: bool,
    cancelable: Option<bool>,
}

impl Filter {
    fn parse(spec: Option<&str>) -> Self {
        let Some(spec) = spec else {
            return Self {
                helpful: true,
                harmful: false,
                cancelable: None,
            };
        };
        let has = |t: &str| {
            spec.split([' ', '|'])
                .any(|s| s.trim().eq_ignore_ascii_case(t))
        };
        let (helpful, harmful) = (has("HELPFUL"), has("HARMFUL"));
        Self {
            // Neither named: Retail's own default is HELPFUL alone.
            helpful: helpful || !harmful,
            harmful,
            cancelable: match (has("CANCELABLE"), has("NOT_CANCELABLE")) {
                (true, false) => Some(true),
                (false, true) => Some(false),
                _ => None,
            },
        }
    }

    fn matches(self, a: &AuraState) -> bool {
        (if a.helpful {
            self.helpful
        } else {
            self.harmful
        }) && self.cancelable.is_none_or(|c| a.cancelable == c)
    }
}

/// The well-known Blizzard dispel-border palette (`DebuffTypeColor`, stock FrameXML); stable,
/// long-published client data, not an addon-compat guess.
fn dispel_color(name: &str) -> (f64, f64, f64) {
    match name {
        "Magic" => (0.2, 0.6, 1.0),
        "Curse" => (0.6, 0.0, 1.0),
        "Disease" => (0.6, 0.4, 0.0),
        "Poison" => (0.0, 0.6, 0.0),
        _ => (0.8, 0.0, 0.0), // "none" and anything unrecognised: the stock red border
    }
}

fn unit_auras(lua: &Lua, token: &str) -> Vec<AuraState> {
    let model = lua.app_data_ref::<Model>().expect("model app_data");
    model.auras.get(token).cloned().unwrap_or_default()
}

/// The `index`-th (1-based) entry of `token`'s auras passing `filter`, Retail's own indexing.
fn by_index(lua: &Lua, token: &str, index: i64, filter: Filter) -> Option<AuraState> {
    let index = usize::try_from(index - 1).ok()?;
    unit_auras(lua, token)
        .into_iter()
        .filter(|a| filter.matches(a))
        .nth(index)
}

fn by_slot(lua: &Lua, token: &str, slot: i64) -> Option<AuraState> {
    by_index(lua, token, slot, Filter::all())
}

impl Filter {
    /// Every aura, either sign: `GetAuraDataBySlot`/`GetUnitAuraBySpellID`/by-name lookups have no
    /// filter argument in ClassicAPI's own signature, so they must not silently drop a debuff.
    fn all() -> Self {
        Self {
            helpful: true,
            harmful: true,
            cancelable: None,
        }
    }
}

fn by_spell_id(lua: &Lua, token: &str, spell_id: u32) -> Option<AuraState> {
    unit_auras(lua, token)
        .into_iter()
        .find(|a| a.spell_id == spell_id)
}

fn by_spell_name(lua: &Lua, token: &str, name: &str) -> Option<AuraState> {
    unit_auras(lua, token).into_iter().find(|a| {
        a.name
            .as_deref()
            .is_some_and(|n| n.eq_ignore_ascii_case(name))
    })
}

/// `GetAuraDataByIndex`/`GetBuffDataByIndex`/`GetDebuffDataByIndex`/`GetAuraDataBySlot`/
/// `UnitAuraBySlot`/`GetUnitAuraBySpellID`/`GetPlayerAuraBySpellID`/`GetAuraDataBySpellName`/
/// `GetUnitAuras`'s one shared row shape.
fn aura_table(lua: &Lua, a: &AuraState) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    t.set("name", a.name.clone())?;
    t.set("icon", a.icon.clone())?;
    t.set("count", a.count)?;
    t.set("dispelType", a.debuff_type.clone())?;
    t.set("dispelName", a.debuff_type.clone())?; // Retail alias for the same field
    t.set("duration", a.duration)?;
    t.set("expirationTime", a.expiration_time)?;
    t.set("source", Value::Nil)?; // 1.12's wire carries no aura caster
    t.set("isStealable", Value::Nil)?; // Spellsteal is TBC
    t.set("nameplateShowPersonal", Value::Nil)?;
    t.set("spellId", a.spell_id)?;
    t.set("classID", Value::Nil)?; // no DBC aura-category field in 1.12's data
    t.set("isFromPlayerOrPlayerPet", Value::Nil)?; // depends on the unknown source
    t.set("timeMod", 1.0)?; // 1.12 has no aura time-dilation effect
    Ok(t)
}

/// `UnitAura`/`UnitBuff`/`UnitDebuff`'s 15 positional values: `aura_table`'s fields in Retail's own
/// order, plus four more Retail fields 1.12 has nothing to answer from (`canApplyAura`,
/// `isBossAura`, `castByPlayer`, `nameplateShowAll`) — nil throughout, same honesty as the rest.
fn aura_positional(lua: &Lua, a: &AuraState) -> mlua::Result<mlua::MultiValue> {
    use mlua::Value as V;
    let icon = a
        .icon
        .clone()
        .map_or(V::Nil, |s| V::String(lua.create_string(&s).unwrap()));
    let name = a
        .name
        .clone()
        .map_or(V::Nil, |s| V::String(lua.create_string(&s).unwrap()));
    let dispel = a
        .debuff_type
        .clone()
        .map_or(V::Nil, |s| V::String(lua.create_string(&s).unwrap()));
    Ok(mlua::MultiValue::from_vec(vec![
        name,
        icon,
        V::Integer(i64::from(a.count)),
        dispel.clone(),
        V::Number(a.duration),
        V::Number(a.expiration_time),
        V::Nil, // source
        V::Nil, // isStealable
        V::Nil, // nameplateShowPersonal
        V::Integer(i64::from(a.spell_id)),
        V::Nil,         // canApplyAura
        V::Nil,         // isBossAura
        V::Nil,         // castByPlayer
        V::Nil,         // nameplateShowAll
        V::Number(1.0), // timeMod
    ]))
}

/// A registered `C_UnitAuras.RegisterComboDuration`/`RegisterAuraDurationModifierByTrigger` call:
/// stored so the registration call itself doesn't error, never read back — nothing in a 1.12
/// client's own aura-duration computation would consume either (there is no corresponding system
/// here, same as the reference's own FrameXML has none to extend). Honest no-op, not a guess.
#[derive(Default)]
struct AuraRegistrations {
    combo_durations: Vec<(u32, f64, f64)>,
    duration_modifiers: usize,
}

pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    let registrations = std::rc::Rc::new(std::cell::RefCell::new(AuraRegistrations::default()));

    macro_rules! table_fn {
        ($name:expr, $lookup:expr) => {
            t.set(
                $name,
                lua.create_function(move |lua, args: mlua::Variadic<Value>| {
                    let aura = $lookup(lua, &args);
                    aura.map(|a| aura_table(lua, &a)).transpose()
                })?,
            )?;
        };
    }

    // GetAuraDataByIndex(unit, index [, filter]).
    table_fn!("GetAuraDataByIndex", |lua: &Lua, args: &[Value]| {
        let token = as_str(args.first())?;
        let index = as_int(args.get(1))?;
        let filter = Filter::parse(as_str(args.get(2)).as_deref());
        by_index(lua, &token, index, filter)
    });
    // GetBuffDataByIndex(unit, index): helpful only, no filter argument.
    table_fn!("GetBuffDataByIndex", |lua: &Lua, args: &[Value]| {
        let token = as_str(args.first())?;
        let index = as_int(args.get(1))?;
        by_index(
            lua,
            &token,
            index,
            Filter {
                helpful: true,
                harmful: false,
                cancelable: None,
            },
        )
    });
    // GetDebuffDataByIndex(unit, index): harmful only.
    table_fn!("GetDebuffDataByIndex", |lua: &Lua, args: &[Value]| {
        let token = as_str(args.first())?;
        let index = as_int(args.get(1))?;
        by_index(
            lua,
            &token,
            index,
            Filter {
                helpful: false,
                harmful: true,
                cancelable: None,
            },
        )
    });
    table_fn!("GetAuraDataBySlot", |lua: &Lua, args: &[Value]| {
        by_slot(lua, &as_str(args.first())?, as_int(args.get(1))?)
    });
    // UnitAuraBySlot(unit, slot) → the **15 positional values**, not a table. Its table-returning
    // sibling is `GetAuraDataBySlot` right below, and both exist on purpose: pfUI's own comment
    // names the split — "Read each aura with C_UnitAuras.UnitAuraBySlot(unit, buf[i]) (positional,
    // no table) or GetAuraDataBySlot" (`api/api.lua:210-212`).
    //
    // This answered a table once, which is worse than it sounds: a table is **truthy**, so pfUI's
    // `if name then` guard passed and every value after it was nil. That is 144 raises in one
    // session on `unitframes.lua:1666`'s `if count > 1`, plus 72 more from `buff.lua` reading
    // `expirationTime` — and in between, every buff and debuff icon on the unit frames drew wrong
    // or not at all. Returning nothing for a miss, as the positional verbs do, would have been
    // caught by the same guard immediately.
    //
    // The slot is **optional**, and that is not defensiveness — it is the documented call shape.
    // `ScanAuraSlots` fills a buffer with `n` slots, but pfUI then loops to its *configured*
    // `bufflimit` rather than to `n` (`api/unitframes.lua:1657`), so every index past the unit's
    // real aura count hands this a nil. A strict signature raises there, once per empty icon slot
    // per frame; answering nothing is both correct (no slot names no aura) and what the caller's
    // `if name then` already expects.
    t.set(
        "UnitAuraBySlot",
        lua.create_function(|lua, (token, slot): (String, Option<i64>)| {
            match slot.and_then(|slot| by_slot(lua, &token, slot)) {
                Some(a) => aura_positional(lua, &a),
                None => Ok(mlua::MultiValue::new()),
            }
        })?,
    )?;
    table_fn!("GetUnitAuraBySpellID", |lua: &Lua, args: &[Value]| {
        let spell_id = as_int(args.get(1))? as u32;
        by_spell_id(lua, &as_str(args.first())?, spell_id)
    });
    table_fn!("GetPlayerAuraBySpellID", |lua: &Lua, args: &[Value]| {
        by_spell_id(lua, "player", as_int(args.first())? as u32)
    });
    table_fn!("GetAuraDataBySpellName", |lua: &Lua, args: &[Value]| {
        let name = as_str(args.get(1))?;
        by_spell_name(lua, &as_str(args.first())?, &name)
    });

    // UnitAura/UnitBuff/UnitDebuff(unit, index [, filter]): the 15-value positional sibling of the
    // table-returning verbs above, same lookups.
    t.set(
        "UnitAura",
        lua.create_function(
            |lua, (token, index, filter): (String, i64, Option<String>)| match by_index(
                lua,
                &token,
                index,
                Filter::parse(filter.as_deref()),
            ) {
                Some(a) => aura_positional(lua, &a),
                None => Ok(mlua::MultiValue::new()),
            },
        )?,
    )?;
    t.set(
        "UnitBuff",
        lua.create_function(
            |lua, (token, index, _filter): (String, i64, Option<Value>)| {
                let f = Filter {
                    helpful: true,
                    harmful: false,
                    cancelable: None,
                };
                match by_index(lua, &token, index, f) {
                    Some(a) => aura_positional(lua, &a),
                    None => Ok(mlua::MultiValue::new()),
                }
            },
        )?,
    )?;
    t.set(
        "UnitDebuff",
        lua.create_function(
            |lua, (token, index, _filter): (String, i64, Option<Value>)| {
                let f = Filter {
                    helpful: false,
                    harmful: true,
                    cancelable: None,
                };
                match by_index(lua, &token, index, f) {
                    Some(a) => aura_positional(lua, &a),
                    None => Ok(mlua::MultiValue::new()),
                }
            },
        )?,
    )?;

    // GetAuraSlots(unit [, filter [, maxSlots [, continuationToken [, slots]]]]): slots are 1-based
    // list positions; pagination is honest-but-simple — everything fits in one page, so
    // `continuationToken` is always nil (never partial, never wrong, just never paginated).
    //
    // **Two return shapes, as upstream has.** An earlier version here had neither, and answered a
    // table first with nil second — which made pfUI's aura scanner raise 1,232 times in one
    // session, every frame, out of the `OnUpdate` its own profiler flagged as the client's single
    // biggest memory churner.
    //
    //   * **fill-a-table form** — a table as the 5th argument is filled in place and the return is
    //     `continuationToken, count`. This is the form real addons use, and pfUI explains why in
    //     its own comment (`api/api.lua:214`): Lua 5.0 builds an `arg` table for every vararg call,
    //     so collecting a vararg return in a Lua helper allocates once per scan. Its call is
    //     `local _, n = C_UnitAuras.GetAuraSlots(unit, filter, max, nil, buf)` — the count is the
    //     *second* value, and `n` being nil is what the `for i=1,n` loop raised on.
    //   * **vararg form** — no table, so the slots come back after the token:
    //     `continuationToken, slot1, slot2, …`.
    //
    // Entries past `count` in a reused buffer are cleared, which pfUI's own doc promises
    // ("entries past n are cleared") and a caller holding one buffer across scans depends on:
    // a shorter scan must not leave a longer one's tail visible.
    t.set(
        "GetAuraSlots",
        lua.create_function(
            |lua,
             (token, filter, max_slots, _cont, buf): (
                String,
                Option<String>,
                Option<i64>,
                Option<Value>,
                Option<Table>,
            )| {
                let filter = Filter::parse(filter.as_deref());
                let slots: Vec<i64> = unit_auras(lua, &token)
                    .iter()
                    .enumerate()
                    .filter(|(_, a)| filter.matches(a))
                    .map(|(i, _)| i as i64 + 1)
                    .take(max_slots.unwrap_or(i64::MAX).max(0) as usize)
                    .collect();
                let n = slots.len();
                match buf {
                    Some(buf) => {
                        for (i, slot) in slots.into_iter().enumerate() {
                            buf.set(i + 1, slot)?;
                        }
                        // Clear the previous scan's tail. `table.getn` is 5.0's length, and the
                        // buffer is a plain array, so walking from n+1 until the first nil is
                        // enough — nothing writes holes into it.
                        let mut i = n + 1;
                        while !matches!(buf.get::<Value>(i)?, Value::Nil) {
                            buf.set(i, Value::Nil)?;
                            i += 1;
                        }
                        Ok(Variadic::from_iter([Value::Nil, Value::Integer(n as i64)]))
                    }
                    None => {
                        let mut out = vec![Value::Nil];
                        out.extend(slots.into_iter().map(Value::Integer));
                        Ok(Variadic::from_iter(out))
                    }
                }
            },
        )?,
    )?;

    // GetUnitAuras(unit [, filter]): every matching aura as an array of the same row shape.
    t.set(
        "GetUnitAuras",
        lua.create_function(|lua, (token, filter): (String, Option<String>)| {
            let filter = Filter::parse(filter.as_deref());
            let out = lua.create_table()?;
            // 1-based, as every Lua array the stock bindings build is.
            for (i, a) in (1..).zip(unit_auras(lua, &token).iter().filter(|a| filter.matches(a))) {
                out.set(i, aura_table(lua, a)?)?;
            }
            Ok(out)
        })?,
    )?;

    t.set(
        "GetAuraDispelTypeColor",
        // A `ColorMixin`, not three numbers: pfUI's own call is
        // `GetAuraDispelTypeColor(dtype or ""):GetRGBA()` (`api/unitframes.lua:1778`), so a tuple
        // return raises rather than merely reading awkwardly. An unknown or empty type still gets
        // an object — that `or ""` is the caller saying "give me something to call a method on".
        lua.create_function(|lua, name: Option<String>| {
            let (r, g, b) = dispel_color(name.as_deref().unwrap_or(""));
            super::color_mixin::color_object(lua, r, g, b, 1.0)
        })?,
    )?;

    {
        let registrations = registrations.clone();
        t.set(
            "RegisterComboDuration",
            lua.create_function(move |_, (spell_id, base, max): (u32, f64, f64)| {
                registrations
                    .borrow_mut()
                    .combo_durations
                    .push((spell_id, base, max));
                Ok(())
            })?,
        )?;
    }
    t.set(
        "RegisterAuraDurationModifierByTrigger",
        lua.create_function(move |_, _args: mlua::Variadic<Value>| {
            registrations.borrow_mut().duration_modifiers += 1;
            Ok(())
        })?,
    )?;

    Ok(t)
}

fn as_str(v: Option<&Value>) -> Option<String> {
    match v {
        Some(Value::String(s)) => s.to_str().ok().map(|s| s.to_string()),
        _ => None,
    }
}

fn as_int(v: Option<&Value>) -> Option<i64> {
    match v {
        Some(Value::Integer(n)) => Some(*n),
        Some(Value::Number(n)) => Some(*n as i64),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use crate::script::{AuraState, UiScript};

    fn aura(spell_id: u32, name: &str, helpful: bool) -> AuraState {
        AuraState {
            spell_id,
            name: Some(name.into()),
            icon: Some(format!("Interface\\Icons\\Spell_{spell_id}")),
            count: 1,
            debuff_type: if helpful { None } else { Some("Magic".into()) },
            duration: 10.0,
            expiration_time: 50.0,
            helpful,
            // The wire splits the block at 32, so a fixture's slot has to agree
            // with its own `helpful` or `GetUnitField` would disagree with
            // `UnitBuff`/`UnitDebuff` about the same aura.
            slot: if helpful { 0 } else { 32 },
            cancelable: true,
            until_cancelled: false,
            channeled: false,
            mount: false,
            shapeshift: false,
        }
    }

    fn with_target_auras() -> UiScript {
        let mut s = UiScript::new().unwrap();
        s.set_auras(
            "target",
            Some(vec![
                aura(1126, "Mark of the Wild", true),
                aura(589, "Shadow Word: Pain", false),
            ]),
        );
        s
    }

    #[test]
    fn get_aura_data_by_index_returns_the_named_table_shape() {
        let s = with_target_auras();
        let (name, spell_id, duration): (String, i64, f64) = s
            .eval(
                r#"local a = C_UnitAuras.GetAuraDataByIndex("target", 1, "HELPFUL")
                   return a.name, a.spellId, a.duration"#,
            )
            .unwrap();
        assert_eq!(name, "Mark of the Wild");
        assert_eq!(spell_id, 1126);
        assert_eq!(duration, 10.0);
        assert!(s
            .eval::<bool>(r#"return C_UnitAuras.GetAuraDataByIndex("target", 99) == nil"#)
            .unwrap());
    }

    #[test]
    fn get_buff_and_debuff_data_by_index_split_by_sign() {
        let s = with_target_auras();
        assert_eq!(
            s.eval::<String>(r#"return C_UnitAuras.GetBuffDataByIndex("target", 1).name"#)
                .unwrap(),
            "Mark of the Wild"
        );
        assert_eq!(
            s.eval::<String>(r#"return C_UnitAuras.GetDebuffDataByIndex("target", 1).name"#)
                .unwrap(),
            "Shadow Word: Pain"
        );
    }

    #[test]
    fn unit_aura_returns_15_positional_values() {
        let s = with_target_auras();
        assert_eq!(
            s.arity(r#"C_UnitAuras.UnitAura("target", 1, "HELPFUL")"#)
                .unwrap(),
            15
        );
        let name: String = s
            .eval(r#"return (C_UnitAuras.UnitAura("target", 1, "HELPFUL"))"#)
            .unwrap();
        assert_eq!(name, "Mark of the Wild");
    }

    #[test]
    fn get_unit_aura_by_spell_id_and_by_name_find_the_right_row() {
        let s = with_target_auras();
        assert_eq!(
            s.eval::<String>(r#"return C_UnitAuras.GetUnitAuraBySpellID("target", 589).name"#)
                .unwrap(),
            "Shadow Word: Pain"
        );
        assert_eq!(
            s.eval::<i64>(
                r#"return C_UnitAuras.GetAuraDataBySpellName("target", "Mark of the Wild").spellId"#
            )
            .unwrap(),
            1126
        );
    }

    /// pfUI's unit-frame buff read verbatim (`api/unitframes.lua:1660`), the positional
    /// destructure that broke. `UnitAuraBySlot` must answer **values**, not a table — a table is
    /// truthy, so the `if name then` guard passed and every later name was nil, which is what
    /// `if count > 1` raised on 144 times in one session.
    #[test]
    fn unit_aura_by_slot_is_positional_so_pfuis_destructure_binds_real_values() {
        let s = with_target_auras();
        let (name, count, is_table) = s
            .eval::<(String, i64, bool)>(
                r#"local buf = {}
                   C_UnitAuras.GetAuraSlots("target", "HELPFUL", nil, nil, buf)
                   local name, icon, count, _, duration, expirationTime, _, _, _, spellId =
                     C_UnitAuras.UnitAuraBySlot("target", buf[1])
                   return name, count, type(name) == "table""#,
            )
            .unwrap();
        assert!(
            !is_table,
            "a table here is the bug: truthy, so `if name then` passes and the rest is nil"
        );
        assert_eq!(name, "Mark of the Wild");
        assert!(
            count >= 1,
            "the stack count `if count > 1` compares — a nil here is the raise"
        );
    }

    /// pfUI loops to its configured `bufflimit`, not to the scan's count
    /// (`api/unitframes.lua:1657`), so every icon slot past the unit's real aura count calls this
    /// with a **nil** slot. That must answer nothing, not raise — it is one raise per empty icon
    /// per frame otherwise, and it was pfUI's first session error after the positional fix.
    #[test]
    fn a_nil_slot_answers_nothing_because_pfui_loops_past_the_scan_count() {
        let s = with_target_auras();
        assert_eq!(
            s.eval::<String>(
                r#"local buf = {}
                   local _, n = C_UnitAuras.GetAuraSlots("target", "HELPFUL", nil, nil, buf)
                   -- the loop pfUI actually writes: to the config limit, not to n
                   local raised, past = nil, nil
                   for i = 1, n + 4 do
                     local name = C_UnitAuras.UnitAuraBySlot("target", buf[i])
                     if i > n then past = type(name) end
                   end
                   return past"#
            )
            .unwrap(),
            "nil",
            "past the real aura count the slot is nil and the answer must be nothing"
        );
    }

    /// Its table-returning sibling keeps the table — both exist on purpose, and pfUI calls each in
    /// a different place (`api/api.lua:210-212` names the split).
    #[test]
    fn get_aura_data_by_slot_still_answers_a_table() {
        let s = with_target_auras();
        assert_eq!(
            s.eval::<String>(
                r#"local buf = {}
                   C_UnitAuras.GetAuraSlots("target", "HELPFUL", nil, nil, buf)
                   return type(C_UnitAuras.GetAuraDataBySlot("target", buf[1]))"#
            )
            .unwrap(),
            "table"
        );
    }

    /// pfUI's `ScanAuraSlots` verbatim (`api/api.lua:223`), which is the only shape any installed
    /// addon calls this in — and the one that raised 1,232 times in a single session, every frame,
    /// from the `OnUpdate` pfUI's own profiler reported as the client's biggest memory churner.
    /// The count must be the **second** return, or the caller's `for i=1,n` gets nil.
    #[test]
    fn the_fill_a_table_form_answers_the_count_second_as_pfuis_scanner_reads_it() {
        let s = with_target_auras();
        assert_eq!(
            s.eval::<i64>(
                r#"local buf = {}
                   local function ScanAuraSlots(unit, filter, b, max)
                     local _, n = C_UnitAuras.GetAuraSlots(unit, filter, max, nil, b)
                     return n
                   end
                   return ScanAuraSlots("target", "HELPFUL|HARMFUL", buf)"#
            )
            .unwrap(),
            2,
            "nil here is what `for i=1,n` raised on, every frame"
        );
        // The buffer really is filled in place, which is the whole point of the form: pfUI keeps
        // one buffer and refills it rather than letting Lua 5.0 build an `arg` table per scan.
        assert_eq!(
            s.eval::<(i64, i64)>(
                r#"local buf = {}
                   C_UnitAuras.GetAuraSlots("target", "HELPFUL|HARMFUL", nil, nil, buf)
                   return buf[1], buf[2]"#
            )
            .unwrap(),
            (1, 2)
        );
    }

    /// A reused buffer must not show the previous scan's tail — pfUI's own doc promises "entries
    /// past n are cleared", and a caller that keeps one buffer across a long scan then a short one
    /// would otherwise read stale slots as live auras.
    #[test]
    fn a_reused_buffer_has_the_previous_scans_tail_cleared() {
        let s = with_target_auras();
        assert_eq!(
            s.eval::<(i64, Option<i64>, Option<i64>)>(
                r#"local buf = {}
                   -- a long scan first: two slots
                   C_UnitAuras.GetAuraSlots("target", "HELPFUL|HARMFUL", nil, nil, buf)
                   -- then a narrower one that matches fewer
                   local _, n = C_UnitAuras.GetAuraSlots("target", "HELPFUL", nil, nil, buf)
                   return n, buf[n + 1], buf[n + 2]"#
            )
            .unwrap(),
            (1, None, None),
            "the second scan's tail must be nil, not the first scan's leftovers"
        );
    }

    #[test]
    fn get_aura_slots_and_get_unit_auras_enumerate_everything_matching() {
        let s = with_target_auras();
        // The vararg form: the continuation token comes first, then the slots.
        assert_eq!(
            s.eval::<(Option<i64>, i64, i64)>(
                r#"return C_UnitAuras.GetAuraSlots("target", "HELPFUL|HARMFUL")"#
            )
            .unwrap(),
            (None, 1, 2)
        );
        assert_eq!(
            s.eval::<i64>(
                r#"return table.getn(C_UnitAuras.GetUnitAuras("target", "HELPFUL|HARMFUL"))"#
            )
            .unwrap(),
            2
        );
    }

    #[test]
    fn register_combo_duration_does_not_error_and_changes_nothing_observable() {
        let s = UiScript::new().unwrap();
        s.eval::<()>("C_UnitAuras.RegisterComboDuration(1943, 6, 24)")
            .unwrap();
        s.eval::<()>("C_UnitAuras.RegisterAuraDurationModifierByTrigger(1, 2, 3, 4, 5, 6, 7)")
            .unwrap();
    }

    #[test]
    fn get_aura_dispel_type_color_answers_the_stock_palette() {
        let s = UiScript::new().unwrap();
        let (r, g, b): (f64, f64, f64) = s
            .eval(r#"return C_UnitAuras.GetAuraDispelTypeColor("Poison"):GetRGBA()"#)
            .unwrap();
        assert_eq!((r, g, b), (0.0, 0.6, 0.0));
    }

    /// pfUI's own line, the one that caught the tuple return: `GetAuraDispelTypeColor(dtype or "")`
    /// followed immediately by `:GetRGBA()` (`api/unitframes.lua:1778`). The `or ""` is the caller
    /// saying "give me something to call a method on", so an empty or unknown type must still be an
    /// object — a nil there raises just as loudly as a number did.
    #[test]
    fn an_unknown_dispel_type_is_still_an_object_to_call_a_method_on() {
        let s = UiScript::new().unwrap();
        for dtype in [r#""""#, r#""Nonsense""#] {
            assert_eq!(
                s.eval::<usize>(&format!(
                    r#"local r, g, b, a = C_UnitAuras.GetAuraDispelTypeColor({dtype}):GetRGBA()
                       local n = 0
                       for _, v in ipairs({{r, g, b, a}}) do n = n + (type(v) == "number" and 1 or 0) end
                       return n"#
                ))
                .unwrap(),
                4,
                "GetAuraDispelTypeColor({dtype}) must answer four numbers through GetRGBA"
            );
        }
    }
}
