//! ClassicAPI's `C_UnitAuras`: named and positional readers over the same per-token `AuraState`
//! lists the 1.12 verbs (`script/aura/mod.rs`) read — a wrapping job, not new aura logic.
//!
//! **What an `AuraData` carries here.** The fields the wire answers — `name`, `icon`,
//! `applications`, `spellId`, `dispelName`, `isHelpful`, `isHarmful`, `duration`,
//! `expirationTime` — and an `auraInstanceID` minted in this file. Every boolean the table
//! documents is present and `false` where this client has nothing to decide it from
//! (`isStealable`, `canApplyAura`, `isRaid`, `isFromPlayerOrPlayerPet` and the nameplate family):
//! a caller's `if d.isStealable == false` must not meet a nil. `sourceUnit` and `sourceGUID` stay
//! absent, which is the documented answer for a cast nobody observed, and no caster is recorded
//! per aura here.
//!
//! **Order.** Upstream puts the player's own auras first; with no caster per aura the order here
//! is slot order, helpful before harmful when a call asks for both.
//!
//! **Slot ids** are the aura's 1-based position in the unit's list. The documentation calls them
//! opaque and valid for the frame that returned them, which a list position satisfies.
//!
//! **Filters** follow the AuraFilters grammar: tokens split on `|` or spaces, any case, each
//! optionally negated with a leading `!`. `HELPFUL`, `HARMFUL`, `CANCELABLE`/`NOT_CANCELABLE`,
//! `DISPELLABLE` and `PLAYER` are decided; `PLAYER` matches nothing and `!PLAYER` everything,
//! upstream's own rule for an aura whose cast was not seen. `RAID` and `CROWD_CONTROL` need spell
//! knowledge this layer does not hold and are accepted and ignored with every other token.

use std::collections::HashMap;

use mlua::{Lua, MultiValue, Table, Value, Variadic};

use crate::script::{AuraState, Model};

/// Which signs a call walks when its filter names neither `HELPFUL` nor `HARMFUL`.
#[derive(Clone, Copy, PartialEq)]
enum Range {
    Helpful,
    Harmful,
    Both,
}

/// A parsed filter string. Each condition is `None` when the filter does not mention it.
#[derive(Clone, Copy)]
struct Filter {
    helpful: bool,
    harmful: bool,
    cancelable: Option<bool>,
    dispellable: Option<bool>,
    player: Option<bool>,
}

impl Filter {
    /// `default` is the range of a filter that names no sign, which differs per function: the
    /// indexed getters and `GetAuraSlots` walk buffs, the searches and `GetUnitAuras` walk both.
    fn parse(spec: Option<&str>, default: Range) -> Self {
        let (mut helpful, mut harmful) = (false, false);
        let (mut cancelable, mut dispellable, mut player) = (None, None, None);
        for raw in spec.unwrap_or("").split([' ', '|']) {
            let raw = raw.trim();
            let (wanted, token) = match raw.strip_prefix('!') {
                Some(rest) => (false, rest),
                None => (true, raw),
            };
            match token.to_ascii_uppercase().as_str() {
                "HELPFUL" => helpful |= wanted,
                "HARMFUL" => harmful |= wanted,
                "CANCELABLE" => cancelable = Some(wanted),
                "NOT_CANCELABLE" => cancelable = Some(!wanted),
                "DISPELLABLE" => dispellable = Some(wanted),
                "PLAYER" => player = Some(wanted),
                // Whole-token matching: `RAID_PLAYER_DISPELLABLE` is none of the above.
                _ => {}
            }
        }
        if !helpful && !harmful {
            helpful = default != Range::Harmful;
            harmful = default != Range::Helpful;
        }
        Self {
            helpful,
            harmful,
            cancelable,
            dispellable,
            player,
        }
    }

    /// The same conditions with the sign forced, for `UnitBuff`/`UnitDebuff` and the two
    /// `Get…DataByIndex` wrappers.
    fn locked(mut self, range: Range) -> Self {
        self.helpful = range != Range::Harmful;
        self.harmful = range != Range::Helpful;
        self
    }

    fn matches(self, a: &AuraState) -> bool {
        (if a.helpful {
            self.helpful
        } else {
            self.harmful
        }) && self.cancelable.is_none_or(|c| a.cancelable == c)
            && self
                .dispellable
                .is_none_or(|d| a.debuff_type.is_some() == d)
            // No aura here has a known caster, so none is the player's.
            && self.player.is_none_or(|p| !p)
    }
}

/// The well-known Blizzard dispel-border palette (`DebuffTypeColor`, stock FrameXML), with the
/// orange later clients give `Enrage`.
fn dispel_color(name: &str) -> (f64, f64, f64) {
    match name {
        "Magic" => (0.2, 0.6, 1.0),
        "Curse" => (0.6, 0.0, 1.0),
        "Disease" => (0.6, 0.4, 0.0),
        "Poison" => (0.0, 0.6, 0.0),
        "Enrage" => (1.0, 0.55, 0.0),
        _ => (0.8, 0.0, 0.0), // "none" and anything unrecognised: the stock red border
    }
}

/// One aura with its slot id, the 1-based position in the unit's own list.
type Slotted = (i64, AuraState);

/// `token`'s auras passing `filter`, in the order every reader here walks them: slot order,
/// helpful before harmful.
fn matching(lua: &Lua, token: &str, filter: Filter) -> Vec<Slotted> {
    let model = lua.app_data_ref::<Model>().expect("model app_data");
    let mut out: Vec<Slotted> = model
        .auras
        .get(token)
        .map(|list| {
            (1..)
                .zip(list.iter())
                .filter(|(_, a)| filter.matches(a))
                .map(|(slot, a)| (slot, a.clone()))
                .collect()
        })
        .unwrap_or_default();
    // Stable, so each sign keeps its slot order.
    out.sort_by_key(|(_, a)| !a.helpful);
    out
}

/// The `index`-th (1-based) aura passing `filter`.
fn by_index(lua: &Lua, token: &str, index: i64, filter: Filter) -> Option<Slotted> {
    let index = usize::try_from(index - 1).ok()?;
    matching(lua, token, filter).into_iter().nth(index)
}

fn by_slot(lua: &Lua, token: &str, slot: i64) -> Option<Slotted> {
    matching(lua, token, Filter::parse(None, Range::Both))
        .into_iter()
        .find(|(s, _)| *s == slot)
}

/// The instance ids handed out so far, per unit and wire slot: the spell that held the slot when
/// the id was minted, and the id.
///
/// An id lives while the same spell sits in the same slot of the same unit. It is checked when an
/// aura is read, not when the list changes, so an aura that drops and returns to its slot between
/// two reads keeps its number — the one way this differs from upstream, which mints at the
/// engine's own add callback.
#[derive(Default)]
struct AuraInstances {
    next: i64,
    held: HashMap<(u64, u8), (u32, i64)>,
}

/// The instance id of `a` on `token`'s unit, minting one on first sight. `None` for a unit with
/// no GUID to key it on.
fn instance_id(lua: &Lua, token: &str, a: &AuraState) -> Option<i64> {
    let guid = {
        let model = lua.app_data_ref::<Model>().expect("model app_data");
        model.unit(token).map(|u| u.guid).filter(|g| *g != 0)?
    };
    let mut ids = lua.app_data_mut::<AuraInstances>()?;
    if let Some((spell, id)) = ids.held.get(&(guid, a.slot)) {
        if *spell == a.spell_id {
            return Some(*id);
        }
    }
    ids.next += 1;
    let id = ids.next;
    ids.held.insert((guid, a.slot), (a.spell_id, id));
    Some(id)
}

/// Write one aura's `AuraData` fields into `t`: a fresh table, or a caller's buffer.
fn fill_aura_table(lua: &Lua, t: &Table, token: &str, a: &AuraState) -> mlua::Result<()> {
    t.set("name", a.name.clone())?;
    t.set("icon", a.icon.clone())?;
    t.set("applications", a.count)?;
    t.set("spellId", a.spell_id)?;
    // `""` for an aura nothing dispels, so `d.dispelName == "Magic"` never compares against nil.
    t.set("dispelName", a.debuff_type.clone().unwrap_or_default())?;
    t.set("isHelpful", a.helpful)?;
    t.set("isHarmful", !a.helpful)?;
    t.set("duration", a.duration)?;
    t.set("expirationTime", a.expiration_time)?;
    // No caster is recorded per aura: both stay absent, and a reused buffer loses a stale one.
    t.set("sourceUnit", Value::Nil)?;
    t.set("sourceGUID", Value::Nil)?;
    t.set("charges", 0)?;
    t.set("maxCharges", 0)?;
    t.set("timeMod", 1.0)?;
    for never in [
        "isFromPlayerOrPlayerPet",
        "canApplyAura",
        "isRaid",
        "isStealable",
        "isBossAura",
        "isNameplateOnly",
        "nameplateShowAll",
        "nameplateShowPersonal",
        "shouldConsolidate",
    ] {
        t.set(never, false)?;
    }
    t.set("auraInstanceID", instance_id(lua, token, a))?;
    Ok(())
}

/// The row every table-returning reader answers.
fn aura_table(lua: &Lua, token: &str, a: &AuraState) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    fill_aura_table(lua, &t, token, a)?;
    Ok(t)
}

/// `UnitAura`/`UnitBuff`/`UnitDebuff`/`UnitAuraBySlot`'s 15 positional values: `name, icon, count,
/// dispelType, duration, expirationTime, source, isStealable, nameplateShowPersonal, spellId,
/// canApplyAura, isBossDebuff, castByPlayer, nameplateShowAll, timeMod`. `dispelType` is nil for
/// an aura nothing dispels and `source` nil for an unobserved cast; the six booleans are `false`.
fn aura_positional(lua: &Lua, a: &AuraState) -> mlua::Result<MultiValue> {
    use mlua::Value as V;
    let text = |s: &Option<String>| match s {
        Some(s) => lua.create_string(s).map(V::String),
        None => Ok(V::Nil),
    };
    Ok(MultiValue::from_vec(vec![
        text(&a.name)?,
        text(&a.icon)?,
        V::Integer(i64::from(a.count)),
        text(&a.debuff_type)?,
        V::Number(a.duration),
        V::Number(a.expiration_time),
        V::Nil,            // source
        V::Boolean(false), // isStealable
        V::Boolean(false), // nameplateShowPersonal
        V::Integer(i64::from(a.spell_id)),
        V::Boolean(false), // canApplyAura
        V::Boolean(false), // isBossDebuff
        V::Boolean(false), // castByPlayer
        V::Boolean(false), // nameplateShowAll
        V::Number(1.0),    // timeMod
    ]))
}

/// The positional readers' miss: one nil.
fn one_nil() -> MultiValue {
    MultiValue::from_vec(vec![Value::Nil])
}

pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    lua.set_app_data(AuraInstances::default());

    // The table-returning readers: each names its unit and finds one aura, nil on a miss or on
    // an argument of the wrong type.
    macro_rules! table_fn {
        ($name:expr, $lookup:expr) => {
            t.set(
                $name,
                lua.create_function(move |lua, args: mlua::Variadic<Value>| {
                    let found: Option<(String, AuraState)> = $lookup(lua, &args);
                    found
                        .map(|(token, a)| aura_table(lua, &token, &a))
                        .transpose()
                })?,
            )?;
        };
    }

    // GetAuraDataByIndex(unit, index [, filter]): buffs unless the filter says otherwise.
    table_fn!("GetAuraDataByIndex", |lua: &Lua, args: &[Value]| {
        let token = as_str(args.first())?;
        let filter = Filter::parse(as_str(args.get(2)).as_deref(), Range::Helpful);
        let (_, a) = by_index(lua, &token, as_int(args.get(1))?, filter)?;
        Some((token, a))
    });
    // GetBuffDataByIndex / GetDebuffDataByIndex(unit, index): the sign locked, no filter.
    for (name, range) in [
        ("GetBuffDataByIndex", Range::Helpful),
        ("GetDebuffDataByIndex", Range::Harmful),
    ] {
        table_fn!(name, |lua: &Lua, args: &[Value]| {
            let token = as_str(args.first())?;
            let (_, a) = by_index(
                lua,
                &token,
                as_int(args.get(1))?,
                Filter::parse(None, range),
            )?;
            Some((token, a))
        });
    }
    table_fn!("GetAuraDataBySlot", |lua: &Lua, args: &[Value]| {
        let token = as_str(args.first())?;
        let (_, a) = by_slot(lua, &token, as_int(args.get(1))?)?;
        Some((token, a))
    });
    // GetUnitAuraBySpellID(unit, spellID [, filter]) and GetAuraDataBySpellName(unit, name
    // [, filter]): both signs without a filter, helpful first. The name folds case.
    table_fn!("GetUnitAuraBySpellID", |lua: &Lua, args: &[Value]| {
        let token = as_str(args.first())?;
        let spell_id = as_int(args.get(1))?;
        let filter = Filter::parse(as_str(args.get(2)).as_deref(), Range::Both);
        let (_, a) = matching(lua, &token, filter)
            .into_iter()
            .find(|(_, a)| i64::from(a.spell_id) == spell_id)?;
        Some((token, a))
    });
    table_fn!("GetPlayerAuraBySpellID", |lua: &Lua, args: &[Value]| {
        let spell_id = as_int(args.first())?;
        let (_, a) = matching(lua, "player", Filter::parse(None, Range::Both))
            .into_iter()
            .find(|(_, a)| i64::from(a.spell_id) == spell_id)?;
        Some(("player".to_string(), a))
    });
    table_fn!("GetAuraDataBySpellName", |lua: &Lua, args: &[Value]| {
        let token = as_str(args.first())?;
        let name = as_str(args.get(1))?.to_lowercase();
        let filter = Filter::parse(as_str(args.get(2)).as_deref(), Range::Both);
        let (_, a) = matching(lua, &token, filter)
            .into_iter()
            .find(|(_, a)| a.name.as_deref().is_some_and(|n| n.to_lowercase() == name))?;
        Some((token, a))
    });

    // GetAuraDataByAuraInstanceID(unit, auraInstanceID [, buf]) → the aura carrying that id, nil
    // once it has left the unit. With `buf` the fields are written into the caller's table and
    // that table is returned, so a handler reading many ids allocates nothing.
    t.set(
        "GetAuraDataByAuraInstanceID",
        lua.create_function(|lua, args: mlua::Variadic<Value>| {
            let (Some(token), Some(wanted)) = (as_str(args.first()), as_int(args.get(1))) else {
                return Ok(None);
            };
            let found = matching(lua, &token, Filter::parse(None, Range::Both))
                .into_iter()
                .find(|(_, a)| instance_id(lua, &token, a) == Some(wanted));
            let Some((_, a)) = found else {
                return Ok(None);
            };
            match args.get(2) {
                Some(Value::Table(buf)) => {
                    fill_aura_table(lua, buf, &token, &a)?;
                    Ok(Some(buf.clone()))
                }
                _ => aura_table(lua, &token, &a).map(Some),
            }
        })?,
    )?;

    // UnitAuraBySlot(unit, slot) → the **15 positional values**, not a table. Its table-returning
    // sibling is `GetAuraDataBySlot`, and both exist on purpose: pfUI's own comment names the
    // split — "Read each aura with C_UnitAuras.UnitAuraBySlot(unit, buf[i]) (positional, no
    // table) or GetAuraDataBySlot" (`api/api.lua:210-212`). A table here would be truthy, pass
    // pfUI's `if name then` guard and leave every value after it nil.
    //
    // The slot is **optional**, and that is the documented call shape: `ScanAuraSlots` fills a
    // buffer with `n` slots, but pfUI then loops to its *configured* `bufflimit` rather than to
    // `n` (`api/unitframes.lua:1657`), so every index past the unit's real aura count hands this
    // a nil. A miss answers no values at all, which the caller's `if name then` reads as it would
    // a nil.
    t.set(
        "UnitAuraBySlot",
        lua.create_function(|lua, (token, slot): (String, Option<i64>)| {
            match slot.and_then(|slot| by_slot(lua, &token, slot)) {
                Some((_, a)) => aura_positional(lua, &a),
                None => Ok(MultiValue::new()),
            }
        })?,
    )?;

    // UnitAura/UnitBuff/UnitDebuff(unit, index [, filter]): the positional sibling of the indexed
    // table readers, one nil on a miss. The two signed forms lock the sign and keep the filter's
    // other conditions.
    for (name, lock) in [
        ("UnitAura", None),
        ("UnitBuff", Some(Range::Helpful)),
        ("UnitDebuff", Some(Range::Harmful)),
    ] {
        t.set(
            name,
            lua.create_function(move |lua, args: mlua::Variadic<Value>| {
                let (Some(token), Some(index)) = (as_str(args.first()), as_int(args.get(1))) else {
                    return Ok(one_nil());
                };
                let filter = Filter::parse(as_str(args.get(2)).as_deref(), Range::Helpful);
                let filter = lock.map_or(filter, |range| filter.locked(range));
                match by_index(lua, &token, index, filter) {
                    Some((_, a)) => aura_positional(lua, &a),
                    None => Ok(one_nil()),
                }
            })?,
        )?;
    }

    // GetAuraSlots(unit [, filter [, maxSlots [, continuationToken [, slots]]]]): the slot ids of
    // the matching auras, in the order the indexed readers visit them. `maxSlots` of nil or 0
    // returns them all; a smaller batch answers a token — the count already handed out — to pass
    // back for the next.
    //
    // **Two return shapes, as upstream has.**
    //
    //   * **fill-a-table form** — a table as the 5th argument is filled in place, `t.n` set, and
    //     the return is `continuationToken, count`. This is the form real addons use, and pfUI
    //     explains why in its own comment (`api/api.lua:214`): Lua 5.0 builds an `arg` table for
    //     every vararg call, so collecting a vararg return in a Lua helper allocates once per
    //     scan. Its call is `local _, n = C_UnitAuras.GetAuraSlots(unit, filter, max, nil, buf)`.
    //   * **vararg form** — no table, so the slots come back after the token:
    //     `continuationToken, slot1, slot2, …`.
    //
    // Entries past `count` in a reused buffer are cleared: a shorter scan must not leave a longer
    // one's tail visible.
    t.set(
        "GetAuraSlots",
        lua.create_function(
            |lua,
             (token, filter, max_slots, cont, buf): (
                String,
                Option<String>,
                Option<i64>,
                Option<i64>,
                Option<Table>,
            )| {
                let filter = Filter::parse(filter.as_deref(), Range::Helpful);
                let all = matching(lua, &token, filter);
                let start = usize::try_from(cont.unwrap_or(0))
                    .unwrap_or(0)
                    .min(all.len());
                let batch = match max_slots.and_then(|m| usize::try_from(m).ok()) {
                    Some(m) if m > 0 => m,
                    _ => usize::MAX,
                };
                let slots: Vec<i64> = all[start..].iter().take(batch).map(|(s, _)| *s).collect();
                let n = slots.len();
                let next = match start + n {
                    done if done < all.len() => Value::Integer(done as i64),
                    _ => Value::Nil,
                };
                match buf {
                    Some(buf) => {
                        for (i, slot) in slots.into_iter().enumerate() {
                            buf.raw_set(i + 1, slot)?;
                        }
                        // Clear the previous scan's tail. The buffer is a plain array, so
                        // walking from n+1 until the first nil is enough.
                        let mut i = n + 1;
                        while !matches!(buf.raw_get::<Value>(i)?, Value::Nil) {
                            buf.raw_set(i, Value::Nil)?;
                            i += 1;
                        }
                        buf.raw_set("n", n as i64)?;
                        Ok(Variadic::from_iter([next, Value::Integer(n as i64)]))
                    }
                    None => {
                        let mut out = vec![next];
                        out.extend(slots.into_iter().map(Value::Integer));
                        Ok(Variadic::from_iter(out))
                    }
                }
            },
        )?,
    )?;

    // GetUnitAuras(unit [, filter]): every matching aura as an array of the same row shape —
    // both signs without a filter, helpful first. An empty table for a unit with none.
    t.set(
        "GetUnitAuras",
        lua.create_function(|lua, (token, filter): (Option<String>, Option<String>)| {
            let out = lua.create_table()?;
            let Some(token) = token else {
                return Ok(out);
            };
            let filter = Filter::parse(filter.as_deref(), Range::Both);
            // 1-based, as every Lua array the stock bindings build is.
            for (i, (_, a)) in (1..).zip(matching(lua, &token, filter)) {
                out.set(i, aura_table(lua, &token, &a)?)?;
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

    // RegisterComboDuration(spellID, baseSeconds, maxSeconds) and
    // RegisterAuraDurationModifierByTrigger(…) → true. Both tune upstream's own client-side
    // duration estimate for debuffs on other units. Durations here come from the app's aura
    // feed, which has no such table to override, so a registration is accepted and changes
    // nothing.
    for name in [
        "RegisterComboDuration",
        "RegisterAuraDurationModifierByTrigger",
    ] {
        t.set(
            name,
            lua.create_function(|_, _args: mlua::Variadic<Value>| Ok(true))?,
        )?;
    }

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
    fn the_two_duration_registrations_answer_true() {
        let s = UiScript::new().unwrap();
        assert!(s
            .eval::<bool>("return C_UnitAuras.RegisterComboDuration(1943, 6, 24) == true")
            .unwrap());
        assert!(s
            .eval::<bool>(
                r#"return C_UnitAuras.RegisterAuraDurationModifierByTrigger(
                       6, 5, 6, 67108864, 9, "refresh") == true"#
            )
            .unwrap());
    }

    /// The fields a caller written against the documented `AuraData` reads, on a buff and on a
    /// debuff: the stack count under `applications`, `""` rather than nil for no dispel type, and
    /// real booleans throughout.
    #[test]
    fn aura_data_carries_the_documented_fields_with_booleans_not_nils() {
        let s = with_target_auras();
        assert!(s
            .eval::<bool>(
                r#"local b = C_UnitAuras.GetAuraDataByIndex("target", 1, "HELPFUL")
                   local d = C_UnitAuras.GetAuraDataByIndex("target", 1, "HARMFUL")
                   return b.applications == 1 and b.count == nil
                      and b.dispelName == "" and d.dispelName == "Magic"
                      and b.isHelpful == true and b.isHarmful == false
                      and d.isHelpful == false and d.isHarmful == true
                      and b.isStealable == false and b.canApplyAura == false
                      and b.isRaid == false and b.isBossAura == false
                      and b.isFromPlayerOrPlayerPet == false and b.nameplateShowAll == false
                      and b.charges == 0 and b.maxCharges == 0 and b.timeMod == 1
                      and b.sourceUnit == nil and b.points == nil"#
            )
            .unwrap());
    }

    /// Positions 8, 9 and 11 to 14 are `false`, not nil, and a miss is exactly one nil.
    #[test]
    fn the_positional_form_pushes_false_in_its_boolean_slots_and_one_nil_on_a_miss() {
        let s = with_target_auras();
        assert!(s
            .eval::<bool>(
                r#"local name, _, count, dispel, _, _, source, steal, personal, id,
                         apply, boss, byPlayer, showAll, timeMod =
                       C_UnitAuras.UnitAura("target", 1, "HARMFUL")
                   return name == "Shadow Word: Pain" and count == 1 and dispel == "Magic"
                      and source == nil and steal == false and personal == false and id == 589
                      and apply == false and boss == false and byPlayer == false
                      and showAll == false and timeMod == 1"#
            )
            .unwrap());
        for call in [
            r#"C_UnitAuras.UnitAura("target", 9)"#,
            r#"C_UnitAuras.UnitBuff("target", 2)"#,
            r#"C_UnitAuras.UnitDebuff("nobody", 1)"#,
        ] {
            assert_eq!(s.arity(call).unwrap(), 1, "{call}");
            assert!(s.eval::<bool>(&format!("return {call} == nil")).unwrap());
        }
        // The signed forms keep the filter's other conditions.
        assert!(s
            .eval::<bool>(
                r#"return C_UnitAuras.UnitDebuff("target", 1, "DISPELLABLE") == "Shadow Word: Pain"
                      and C_UnitAuras.UnitDebuff("target", 1, "!DISPELLABLE") == nil
                      and C_UnitAuras.UnitBuff("target", 1, "HARMFUL") == "Mark of the Wild""#
            )
            .unwrap());
    }

    /// A leading `!` negates a token, and `NOT_CANCELABLE` is the older spelling of `!CANCELABLE`.
    #[test]
    fn a_filter_token_can_be_negated() {
        let s = with_target_auras();
        let name = |filter: &str| -> Option<String> {
            s.eval(&format!(
                r#"local d = C_UnitAuras.GetAuraDataByIndex("target", 1, "{filter}")
                   return d and d.name"#
            ))
            .unwrap()
        };
        assert_eq!(name("HELPFUL").as_deref(), Some("Mark of the Wild"));
        // Mark of the Wild has no dispel type in this fixture; Shadow Word: Pain is Magic.
        assert_eq!(name("HELPFUL|DISPELLABLE"), None);
        assert_eq!(
            name("HELPFUL|!DISPELLABLE").as_deref(),
            Some("Mark of the Wild")
        );
        assert_eq!(
            name("harmful dispellable").as_deref(),
            Some("Shadow Word: Pain")
        );
        assert_eq!(name("HARMFUL|!DISPELLABLE"), None);
        // Both fixtures are cancelable.
        assert_eq!(name("HELPFUL|!CANCELABLE"), None);
        assert_eq!(name("HELPFUL|NOT_CANCELABLE"), None);
        assert_eq!(
            name("HELPFUL|!NOT_CANCELABLE").as_deref(),
            Some("Mark of the Wild")
        );
        // No aura has a known caster, so none is the player's.
        assert_eq!(name("HELPFUL|PLAYER"), None);
        assert_eq!(name("HELPFUL|!PLAYER").as_deref(), Some("Mark of the Wild"));
        // Whole tokens only, and an unknown one is ignored.
        assert_eq!(
            name("HELPFUL|RAID_PLAYER_DISPELLABLE|MAW").as_deref(),
            Some("Mark of the Wild")
        );
    }

    /// The searches walk both signs without a filter and one with it; the name folds case.
    #[test]
    fn the_searches_take_a_filter_and_fold_the_names_case() {
        let s = with_target_auras();
        assert!(s
            .eval::<bool>(
                r#"return C_UnitAuras.GetAuraDataBySpellName("target", "shadow word: pain").spellId == 589
                      and C_UnitAuras.GetAuraDataBySpellName("target", "Shadow Word: Pain", "HELPFUL") == nil
                      and C_UnitAuras.GetUnitAuraBySpellID("target", 589, "HARMFUL").isHarmful == true
                      and C_UnitAuras.GetUnitAuraBySpellID("target", 589, "HELPFUL") == nil
                      and C_UnitAuras.GetUnitAuraBySpellID("target", "x") == nil
                      and table.getn(C_UnitAuras.GetUnitAuras("target")) == 2
                      and table.getn(C_UnitAuras.GetUnitAuras("target", "HARMFUL")) == 1
                      and table.getn(C_UnitAuras.GetUnitAuras("nobody")) == 0"#
            )
            .unwrap());
    }

    /// An instance id names one aura while it stays, reads back through the id getter — into the
    /// caller's buffer when one is given — and is replaced when another spell takes the slot.
    #[test]
    fn an_aura_instance_id_is_stable_while_the_aura_stays_and_new_when_the_slot_changes() {
        use crate::script::UnitState;
        let mut s = with_target_auras();
        assert!(
            s.eval::<bool>(
                r#"return C_UnitAuras.GetAuraDataByIndex("target", 1).auraInstanceID == nil"#
            )
            .unwrap(),
            "no unit behind the token, so nothing to key an id on"
        );
        s.set_unit(
            "target",
            Some(UnitState {
                exists: true,
                guid: 0xF130_0000_0000_0042,
                ..Default::default()
            }),
        );
        let (buff, debuff, again) = s
            .eval::<(i64, i64, i64)>(
                r#"return C_UnitAuras.GetAuraDataByIndex("target", 1).auraInstanceID,
                          C_UnitAuras.GetDebuffDataByIndex("target", 1).auraInstanceID,
                          C_UnitAuras.GetUnitAuraBySpellID("target", 1126).auraInstanceID"#,
            )
            .unwrap();
        assert_ne!(buff, debuff);
        assert_eq!(buff, again);
        assert!(s
            .eval::<bool>(&format!(
                r#"local buf = {{ sourceUnit = "stale", mine = 1 }}
                   local d = C_UnitAuras.GetAuraDataByAuraInstanceID("target", {debuff}, buf)
                   return d == buf and buf.name == "Shadow Word: Pain" and buf.sourceUnit == nil
                      and buf.mine == 1
                      and C_UnitAuras.GetAuraDataByAuraInstanceID("target", {buff}).spellId == 1126
                      and C_UnitAuras.GetAuraDataByAuraInstanceID("target", 99999) == nil"#
            ))
            .unwrap());
        // Another spell in the buff's slot: the old id is gone and the newcomer has its own.
        s.set_auras("target", Some(vec![aura(467, "Thorns", true)]));
        let thorns = s
            .eval::<i64>(r#"return C_UnitAuras.GetAuraDataByIndex("target", 1).auraInstanceID"#)
            .unwrap();
        assert_ne!(thorns, buff);
        assert!(s
            .eval::<bool>(&format!(
                r#"return C_UnitAuras.GetAuraDataByAuraInstanceID("target", {buff}) == nil"#
            ))
            .unwrap());
    }

    /// `maxSlots` pages the walk: a token while more remain, nil on the last batch, and `t.n` in
    /// the fill form.
    #[test]
    fn get_aura_slots_pages_with_a_continuation_token() {
        let s = with_target_auras();
        assert_eq!(
            s.eval::<(Option<i64>, i64, Option<i64>)>(
                r#"return C_UnitAuras.GetAuraSlots("target", "HELPFUL|HARMFUL", 1)"#
            )
            .unwrap(),
            (Some(1), 1, None)
        );
        assert_eq!(
            s.eval::<(Option<i64>, i64, Option<i64>)>(
                r#"return C_UnitAuras.GetAuraSlots("target", "HELPFUL|HARMFUL", 1, 1)"#
            )
            .unwrap(),
            (None, 2, None)
        );
        assert_eq!(
            s.eval::<(i64, i64)>(
                r#"local buf = {}
                   local _, n = C_UnitAuras.GetAuraSlots("target", "HELPFUL|HARMFUL", 0, nil, buf)
                   return n, buf.n"#
            )
            .unwrap(),
            (2, 2)
        );
        // No sign named: buffs only.
        assert_eq!(
            s.eval::<i64>(r##"return select("#", C_UnitAuras.GetAuraSlots("target"))"##)
                .unwrap(),
            2
        );
    }

    #[test]
    fn get_aura_dispel_type_color_answers_the_stock_palette() {
        let s = UiScript::new().unwrap();
        let (r, g, b): (f64, f64, f64) = s
            .eval(r#"return C_UnitAuras.GetAuraDispelTypeColor("Poison"):GetRGBA()"#)
            .unwrap();
        assert_eq!((r, g, b), (0.0, 0.6, 0.0));
        let (r, g, b): (f64, f64, f64) = s
            .eval(r#"return C_UnitAuras.GetAuraDispelTypeColor("Enrage"):GetRGBA()"#)
            .unwrap();
        assert_eq!((r, g, b), (1.0, 0.55, 0.0));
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
