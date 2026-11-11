//! The structured combat log: `COMBAT_LOG_EVENT_UNFILTERED`, `COMBAT_LOG_EVENT`,
//! `CombatLogGetCurrentEventInfo`, the filter list (`CombatLogAddFilter`, `CombatLogResetFilter`,
//! `CombatLog_Object_IsA`), the kept entries (`CombatLogGetNumEntries`, `CombatLogSetCurrentEntry`,
//! `CombatLogAdvanceEntry`, `CombatLogGetCurrentEntry`, `CombatLogClearEntries`, the retention
//! pair) and the `COMBATLOG_OBJECT_*` / `COMBATLOG_FILTER_*` constants.
//!
//! The host hands one [`CombatLogEntry`] per combat outcome it decoded; this module lays it out
//! as the event's argument list (eleven base values, then the prefix and the suffix the subevent
//! name implies), keeps it, and fires the two events. The layout is built here so its shape is
//! one tested thing, whoever produces the entry.
//!
//! What the host cannot know is added here from the model: the `TARGET` and `FOCUS` bits of a
//! unit's flags, and its raid-target icon as the raid flags.
//!
//! The entries and the filters live with the VM, so a UI reload empties both. The entry list is
//! also bounded by [`MAX_ENTRIES`], whatever the retention time says.

use std::collections::VecDeque;

use mlua::{Lua, MultiValue, Value};

use super::item::{guid_string, parse_guid};
use crate::script::binding_abi::flag;
use crate::script::tick::fire_event_into;
use crate::script::{Model, ScriptValue, UiScript};

/// The flags of "no unit": an absent source or destination.
const OBJECT_NONE: u32 = 0x8000_0000;
const OBJECT_TARGET: u32 = 0x1_0000;
const OBJECT_FOCUS: u32 = 0x2_0000;
/// The bits of a mask that match on their own: `TARGET`, `FOCUS`, `MAINTANK`, `MAINASSIST` and
/// `NONE`. Below them a mask needs one bit of each of [`GROUPS`].
const SPECIAL: u32 = 0xFFFF_0000;
/// Affiliation, reaction, control and type.
const GROUPS: [u32; 4] = [0x000F, 0x00F0, 0x0300, 0xFC00];

/// The retention time when neither the CVar nor a call has set one, in seconds.
const DEFAULT_RETENTION: f64 = 300.0;
const RETENTION_CVAR: &str = "combatLogRetentionTime";
/// The most entries kept. A raid fight produces a few hundred a second at its worst, so this is
/// minutes of one; it exists so a retention time of a day cannot grow the list without end.
const MAX_ENTRIES: usize = 20_000;

/// One endpoint of an entry.
#[derive(Clone, Debug, PartialEq)]
pub struct CombatLogUnit {
    pub guid: u64,
    /// `None` reads as the stock `UNKNOWNOBJECT` word ("Unknown").
    pub name: Option<String>,
    /// The `COMBATLOG_OBJECT_*` affiliation, reaction, control and type bits. `TARGET` and
    /// `FOCUS` are added when the entry is pushed.
    pub flags: u32,
}

/// What follows the eleven base values, by the subevent's prefix.
#[derive(Clone, Debug, PartialEq)]
pub enum CombatLogPrefix {
    /// `SWING_`, `UNIT_`, `PARTY_KILL`: nothing.
    None,
    /// `ENVIRONMENTAL_`: the type word, `"FALLING"` and its five siblings.
    Environmental(&'static str),
    /// `SPELL_`, `SPELL_PERIODIC_`, `RANGE_`, `DAMAGE_SHIELD`, `DAMAGE_SPLIT`: `spellId`,
    /// `spellName`, `spellSchool` (a school bit mask).
    Spell {
        id: u32,
        name: Option<String>,
        school: u32,
    },
}

/// The ten values of a damage suffix. `overkill` is not among them: it is always 0, since the
/// host does not know the health the hit met.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CombatLogDamage {
    pub amount: i64,
    /// A school bit mask.
    pub school: u32,
    pub resisted: i64,
    pub blocked: i64,
    pub absorbed: i64,
    pub critical: bool,
    pub glancing: bool,
    pub crushing: bool,
    pub off_hand: bool,
}

/// What follows the prefix, by the subevent's suffix.
#[derive(Clone, Debug, PartialEq)]
pub enum CombatLogSuffix {
    /// `_INSTAKILL`, `PARTY_KILL`, `UNIT_DIED`: nothing.
    None,
    /// `_DAMAGE`, `DAMAGE_SHIELD`, `DAMAGE_SPLIT`.
    Damage(CombatLogDamage),
    /// `_MISSED`: `missType`, `isOffHand`, and `amountMissed` for the three kinds that have one
    /// (`ABSORB`, `BLOCK`, `RESIST`).
    Missed {
        miss_type: &'static str,
        off_hand: bool,
        amount: Option<i64>,
    },
    /// `_HEAL`: `amount`, `overhealing` (0), `absorbed` (0), `critical`.
    Heal { amount: i64, critical: bool },
    /// `_ENERGIZE`: `amount`, `powerType`, `alternatePowerType` (nil).
    Energize { amount: i64, power: u32 },
    /// `_DRAIN`, `_LEECH`: `amount`, `powerType`, `extraAmount`, `alternatePowerType` (nil).
    Leech { amount: i64, power: u32, extra: i64 },
}

/// One combat outcome, as the host decoded it.
#[derive(Clone, Debug, PartialEq)]
pub struct CombatLogEntry {
    /// Unix time in seconds, with its fraction.
    pub timestamp: f64,
    pub subevent: &'static str,
    /// `None` for an outcome with no source, which also sets `hideCaster`.
    pub source: Option<CombatLogUnit>,
    pub dest: Option<CombatLogUnit>,
    pub prefix: CombatLogPrefix,
    pub suffix: CombatLogSuffix,
}

/// One side of a filter.
#[derive(Clone, Debug, PartialEq)]
enum Side {
    Any,
    Mask(u32),
    Guid(u64),
}

#[derive(Clone, Debug, PartialEq)]
enum SpellKey {
    Any,
    Id(u32),
    Name(String),
}

#[derive(Clone, Debug, PartialEq)]
struct Filter {
    /// Upper-case subevent names; `None` passes each.
    events: Option<Vec<String>>,
    source: Side,
    dest: Side,
    spell: SpellKey,
}

/// A kept entry: its argument list and what a filter reads of it.
struct Kept {
    values: Vec<ScriptValue>,
    time: f64,
    subevent: &'static str,
    source: (u64, u32),
    dest: (u64, u32),
    spell: Option<(u32, Option<String>)>,
}

#[derive(Default)]
struct CombatLogState {
    entries: VecDeque<Kept>,
    filters: Vec<Filter>,
    /// The selected entry, an index into `entries`.
    cursor: Option<usize>,
    /// The argument lists of the events being dispatched, innermost last.
    current: Vec<Vec<ScriptValue>>,
    /// The retention a call set, for a VM whose host registered no CVar.
    retention: Option<f64>,
}

/// Whether `flags` match `mask`: a shared special bit, else a shared bit in each of the four
/// groups.
fn object_is_a(flags: u32, mask: u32) -> bool {
    let both = flags & mask;
    both & SPECIAL != 0 || GROUPS.iter().all(|g| both & g != 0)
}

/// Whether a mask can match anything: it names a special bit or all four groups.
fn mask_is_complete(mask: u32) -> bool {
    mask & SPECIAL != 0 || GROUPS.iter().all(|g| mask & g != 0)
}

impl Side {
    fn passes(&self, (guid, flags): (u64, u32)) -> bool {
        match self {
            Side::Any => true,
            Side::Mask(mask) => object_is_a(flags, *mask),
            Side::Guid(g) => *g == guid,
        }
    }
}

impl Filter {
    fn passes(&self, e: &Kept) -> bool {
        if let Some(events) = &self.events {
            if !events.iter().any(|n| n == e.subevent) {
                return false;
            }
        }
        if !self.source.passes(e.source) || !self.dest.passes(e.dest) {
            return false;
        }
        match (&self.spell, &e.spell) {
            (SpellKey::Any, _) => true,
            (_, None) => false,
            (SpellKey::Id(id), Some((have, _))) => id == have,
            (SpellKey::Name(name), Some((_, have))) => have
                .as_deref()
                .is_some_and(|h| h.eq_ignore_ascii_case(name)),
        }
    }
}

impl CombatLogState {
    /// An entry passes when one filter does, or when there is none.
    fn passes(&self, e: &Kept) -> bool {
        self.filters.is_empty() || self.filters.iter().any(|f| f.passes(e))
    }

    /// The indices the entry functions walk: each entry, or those the filters pass.
    fn walk(&self, ignore_filter: bool) -> Vec<usize> {
        (0..self.entries.len())
            .filter(|&i| ignore_filter || self.passes(&self.entries[i]))
            .collect()
    }

    /// Drop the oldest `n` entries. A selection inside them moves to the oldest survivor.
    fn drop_oldest(&mut self, n: usize) {
        let n = n.min(self.entries.len());
        self.entries.drain(..n);
        self.cursor = if self.entries.is_empty() {
            None
        } else {
            self.cursor.map(|c| c.saturating_sub(n))
        };
    }
}

fn opt_str(s: Option<String>) -> ScriptValue {
    s.map_or(ScriptValue::Nil, ScriptValue::Str)
}

/// `1` or nil, the form the four booleans of a suffix take.
fn one(b: bool) -> ScriptValue {
    if b {
        ScriptValue::Int(1)
    } else {
        ScriptValue::Nil
    }
}

/// An amount that is nil when it is 0, as `resisted`, `blocked` and `absorbed` are.
fn nonzero(n: i64) -> ScriptValue {
    if n == 0 {
        ScriptValue::Nil
    } else {
        ScriptValue::Int(n)
    }
}

/// One endpoint's four values and its filter key. The model adds what the host cannot know.
fn unit_values(
    unit: Option<CombatLogUnit>,
    model: &Model,
    out: &mut Vec<ScriptValue>,
) -> (u64, u32) {
    let Some(unit) = unit else {
        out.extend([
            ScriptValue::Str(guid_string(0)),
            ScriptValue::Nil,
            ScriptValue::Int(i64::from(OBJECT_NONE)),
            ScriptValue::Int(0),
        ]);
        return (0, OBJECT_NONE);
    };
    let mut flags = unit.flags;
    if model.unit("target").is_some_and(|t| t.guid == unit.guid) {
        flags |= OBJECT_TARGET;
    }
    if model.focus_guid == Some(unit.guid) {
        flags |= OBJECT_FOCUS;
    }
    let raid = model
        .party
        .raid_targets
        .iter()
        .position(|g| *g == unit.guid && unit.guid != 0)
        .map_or(0, |i| 1i64 << i);
    out.extend([
        ScriptValue::Str(guid_string(unit.guid)),
        ScriptValue::Str(unit.name.unwrap_or_else(|| "Unknown".to_owned())),
        ScriptValue::Int(i64::from(flags)),
        ScriptValue::Int(raid),
    ]);
    (unit.guid, flags)
}

/// Lay an entry out as its argument list.
fn keep(entry: CombatLogEntry, model: &Model) -> Kept {
    let mut v = Vec::with_capacity(24);
    v.push(ScriptValue::Number(entry.timestamp));
    v.push(ScriptValue::Str(entry.subevent.to_owned()));
    v.push(ScriptValue::Bool(entry.source.is_none()));
    let source = unit_values(entry.source, model, &mut v);
    let dest = unit_values(entry.dest, model, &mut v);
    let spell = match entry.prefix {
        CombatLogPrefix::None => None,
        CombatLogPrefix::Environmental(kind) => {
            v.push(ScriptValue::Str(kind.to_owned()));
            None
        }
        CombatLogPrefix::Spell { id, name, school } => {
            v.push(ScriptValue::Int(i64::from(id)));
            v.push(opt_str(name.clone()));
            v.push(ScriptValue::Int(i64::from(school)));
            Some((id, name))
        }
    };
    match entry.suffix {
        CombatLogSuffix::None => {}
        CombatLogSuffix::Damage(d) => v.extend([
            ScriptValue::Int(d.amount),
            ScriptValue::Int(0),
            ScriptValue::Int(i64::from(d.school)),
            nonzero(d.resisted),
            nonzero(d.blocked),
            nonzero(d.absorbed),
            one(d.critical),
            one(d.glancing),
            one(d.crushing),
            one(d.off_hand),
        ]),
        CombatLogSuffix::Missed {
            miss_type,
            off_hand,
            amount,
        } => {
            v.push(ScriptValue::Str(miss_type.to_owned()));
            v.push(one(off_hand));
            if let Some(amount) = amount {
                v.push(ScriptValue::Int(amount));
            }
        }
        CombatLogSuffix::Heal { amount, critical } => v.extend([
            ScriptValue::Int(amount),
            ScriptValue::Int(0),
            ScriptValue::Int(0),
            one(critical),
        ]),
        CombatLogSuffix::Energize { amount, power } => v.extend([
            ScriptValue::Int(amount),
            ScriptValue::Int(i64::from(power)),
            ScriptValue::Nil,
        ]),
        CombatLogSuffix::Leech {
            amount,
            power,
            extra,
        } => v.extend([
            ScriptValue::Int(amount),
            ScriptValue::Int(i64::from(power)),
            ScriptValue::Int(extra),
            ScriptValue::Nil,
        ]),
    }
    Kept {
        values: v,
        time: entry.timestamp,
        subevent: entry.subevent,
        source,
        dest,
        spell,
    }
}

fn state(lua: &Lua) -> mlua::AppDataRefMut<'_, CombatLogState> {
    lua.app_data_mut::<CombatLogState>()
        .expect("combat log app_data set")
}

/// The retention time: the CVar when the host registered it, else what a call set, else 300.
fn retention(lua: &Lua) -> f64 {
    let from_cvar = lua
        .app_data_ref::<Model>()
        .expect("model app_data")
        .cvars
        .get(&RETENTION_CVAR.to_ascii_lowercase())
        .and_then(|slot| slot.value.trim().parse::<f64>().ok());
    from_cvar
        .or_else(|| state(lua).retention)
        .filter(|s| s.is_finite() && *s >= 0.0)
        .unwrap_or(DEFAULT_RETENTION)
}

/// Keep one entry and fire its events: `COMBAT_LOG_EVENT_UNFILTERED` always, then
/// `COMBAT_LOG_EVENT` when the filters pass it. Entries older than the retention time leave as
/// this one arrives.
pub(in crate::script) fn push(lua: &Lua, entry: CombatLogEntry) {
    let kept = {
        let model = lua.app_data_ref::<Model>().expect("model app_data");
        keep(entry, &model)
    };
    let horizon = kept.time - retention(lua);
    let (values, filtered) = {
        let mut st = state(lua);
        let stale = st.entries.iter().take_while(|e| e.time < horizon).count();
        let over = (st.entries.len() + 1).saturating_sub(MAX_ENTRIES);
        st.drop_oldest(stale.max(over));
        let filtered = st.passes(&kept);
        let values = kept.values.clone();
        st.entries.push_back(kept);
        st.current.push(values.clone());
        (values, filtered)
    };
    fire_event_into(lua, "COMBAT_LOG_EVENT_UNFILTERED", values.clone());
    if filtered {
        fire_event_into(lua, "COMBAT_LOG_EVENT", values);
    }
    state(lua).current.pop();
}

impl UiScript {
    /// Hand the VM one decoded combat outcome: it is kept as a combat-log entry and fired as
    /// `COMBAT_LOG_EVENT_UNFILTERED` and, the filters permitting, `COMBAT_LOG_EVENT`.
    pub fn push_combat_log_entry(&mut self, entry: CombatLogEntry) {
        push(&self.lua, entry);
    }
}

fn truthy(v: &Value) -> bool {
    !matches!(v, Value::Nil | Value::Boolean(false))
}

fn multi(lua: &Lua, values: Vec<ScriptValue>) -> mlua::Result<MultiValue> {
    values
        .into_iter()
        .map(|v| v.into_lua(lua))
        .collect::<mlua::Result<Vec<_>>>()
        .map(MultiValue::from_iter)
}

/// A filter's `source` or `dest` argument. `which` is the name the incomplete-mask error carries.
fn side(v: &Value, which: &str) -> mlua::Result<Side> {
    let mask = match v {
        Value::Nil => return Ok(Side::Any),
        Value::String(s) => {
            // A string that is no GUID names no unit, so the filter passes nothing.
            return Ok(Side::Guid(
                parse_guid(&s.to_string_lossy()).unwrap_or(u64::MAX),
            ));
        }
        Value::Integer(i) => *i as f64,
        Value::Number(n) => *n,
        _ => {
            return Err(mlua::Error::runtime(
                "Usage: CombatLogAddFilter([events [, source [, dest [, spell]]]])",
            ))
        }
    };
    // A negative number is the two's-complement spelling `bit.bor` gives a mask with bit 31 set.
    let mask = if mask < 0.0 {
        (mask as i64) as u32
    } else {
        mask.min(f64::from(u32::MAX)) as u32
    };
    if !mask_is_complete(mask) {
        return Err(mlua::Error::runtime(format!(
            "CombatLogAddFilter(): incomplete filter for {which}"
        )));
    }
    Ok(Side::Mask(mask))
}

/// A Lua number as flags; the top bit survives either spelling of it.
fn flags_of(v: &Value) -> u32 {
    match v {
        Value::Integer(i) => *i as u32,
        Value::Number(n) if *n < 0.0 => (*n as i64) as u32,
        Value::Number(n) => n.min(f64::from(u32::MAX)) as u32,
        _ => 0,
    }
}

const CONSTANTS: &[(&str, u32)] = &[
    ("COMBATLOG_OBJECT_AFFILIATION_MINE", 0x1),
    ("COMBATLOG_OBJECT_AFFILIATION_PARTY", 0x2),
    ("COMBATLOG_OBJECT_AFFILIATION_RAID", 0x4),
    ("COMBATLOG_OBJECT_AFFILIATION_OUTSIDER", 0x8),
    ("COMBATLOG_OBJECT_AFFILIATION_MASK", 0xF),
    ("COMBATLOG_OBJECT_REACTION_FRIENDLY", 0x10),
    ("COMBATLOG_OBJECT_REACTION_NEUTRAL", 0x20),
    ("COMBATLOG_OBJECT_REACTION_HOSTILE", 0x40),
    ("COMBATLOG_OBJECT_REACTION_MASK", 0xF0),
    ("COMBATLOG_OBJECT_CONTROL_PLAYER", 0x100),
    ("COMBATLOG_OBJECT_CONTROL_NPC", 0x200),
    ("COMBATLOG_OBJECT_CONTROL_MASK", 0x300),
    ("COMBATLOG_OBJECT_TYPE_PLAYER", 0x400),
    ("COMBATLOG_OBJECT_TYPE_NPC", 0x800),
    ("COMBATLOG_OBJECT_TYPE_PET", 0x1000),
    ("COMBATLOG_OBJECT_TYPE_GUARDIAN", 0x2000),
    ("COMBATLOG_OBJECT_TYPE_OBJECT", 0x4000),
    ("COMBATLOG_OBJECT_TYPE_MASK", 0xFC00),
    ("COMBATLOG_OBJECT_TARGET", OBJECT_TARGET),
    ("COMBATLOG_OBJECT_FOCUS", OBJECT_FOCUS),
    ("COMBATLOG_OBJECT_MAINTANK", 0x4_0000),
    ("COMBATLOG_OBJECT_MAINASSIST", 0x8_0000),
    ("COMBATLOG_OBJECT_NONE", OBJECT_NONE),
    ("COMBATLOG_OBJECT_SPECIAL_MASK", SPECIAL),
    ("COMBATLOG_OBJECT_RAIDTARGET1", 0x1),
    ("COMBATLOG_OBJECT_RAIDTARGET2", 0x2),
    ("COMBATLOG_OBJECT_RAIDTARGET3", 0x4),
    ("COMBATLOG_OBJECT_RAIDTARGET4", 0x8),
    ("COMBATLOG_OBJECT_RAIDTARGET5", 0x10),
    ("COMBATLOG_OBJECT_RAIDTARGET6", 0x20),
    ("COMBATLOG_OBJECT_RAIDTARGET7", 0x40),
    ("COMBATLOG_OBJECT_RAIDTARGET8", 0x80),
    ("COMBATLOG_OBJECT_RAIDTARGET_MASK", 0xFF),
    ("COMBATLOG_FILTER_ME", 0x511),
    ("COMBATLOG_FILTER_MINE", 0x4511),
    ("COMBATLOG_FILTER_MY_PET", 0x3111),
    ("COMBATLOG_FILTER_FRIENDLY_UNITS", 0x7F1E),
    ("COMBATLOG_FILTER_HOSTILE_PLAYERS", 0x7D4E),
    ("COMBATLOG_FILTER_HOSTILE_UNITS", 0x7E4E),
    ("COMBATLOG_FILTER_NEUTRAL_UNITS", 0x7F2E),
    ("COMBATLOG_FILTER_UNKNOWN_UNITS", OBJECT_NONE),
    ("COMBATLOG_FILTER_EVERYTHING", 0xFFFF_FFFF),
];

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(CombatLogState::default());
    let g = lua.globals();
    for (name, value) in CONSTANTS {
        g.set(*name, i64::from(*value))?;
    }

    // `CombatLogGetCurrentEventInfo()`: the argument list of the combat-log event whose handlers
    // are running; nothing at any other time.
    g.set(
        "CombatLogGetCurrentEventInfo",
        lua.create_function(|lua, ()| {
            let values = state(lua).current.last().cloned();
            match values {
                Some(values) => multi(lua, values),
                None => Ok(MultiValue::new()),
            }
        })?,
    )?;

    // `CombatLog_Object_IsA(flags, mask)` → 1 or nil.
    g.set(
        "CombatLog_Object_IsA",
        lua.create_function(|_, (flags, mask): (Value, Value)| {
            Ok(flag(object_is_a(flags_of(&flags), flags_of(&mask))))
        })?,
    )?;

    // `CombatLogAddFilter([events [, source [, dest [, spell]]]])`.
    g.set(
        "CombatLogAddFilter",
        lua.create_function(
            |lua, (events, source, dest, spell): (Option<String>, Value, Value, Value)| {
                let events = events.map(|s| {
                    s.split(|c: char| c == ',' || c.is_whitespace())
                        .filter(|n| !n.is_empty())
                        .map(str::to_ascii_uppercase)
                        .collect::<Vec<_>>()
                });
                let filter = Filter {
                    events,
                    source: side(&source, "srcMask")?,
                    dest: side(&dest, "dstMask")?,
                    spell: match &spell {
                        Value::Integer(i) => SpellKey::Id(u32::try_from(*i).unwrap_or(u32::MAX)),
                        Value::Number(n) => SpellKey::Id(*n as u32),
                        Value::String(s) => SpellKey::Name(s.to_string_lossy()),
                        _ => SpellKey::Any,
                    },
                };
                state(lua).filters.push(filter);
                Ok(())
            },
        )?,
    )?;

    g.set(
        "CombatLogResetFilter",
        lua.create_function(|lua, ()| {
            state(lua).filters.clear();
            Ok(())
        })?,
    )?;

    g.set(
        "CombatLogGetRetentionTime",
        lua.create_function(|lua, ()| Ok(retention(lua)))?,
    )?;

    // `CombatLogSetRetentionTime(seconds)`: kept in the CVar when the host registered one.
    g.set(
        "CombatLogSetRetentionTime",
        lua.create_function(|lua, seconds: f64| {
            if !seconds.is_finite() || seconds < 0.0 {
                return Err(mlua::Error::runtime(
                    "Usage: CombatLogSetRetentionTime(seconds)",
                ));
            }
            state(lua).retention = Some(seconds);
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            crate::script::cvars::set_from_engine(&mut model, RETENTION_CVAR, seconds.to_string());
            Ok(())
        })?,
    )?;

    g.set(
        "CombatLogGetNumEntries",
        lua.create_function(|lua, ignore_filter: Value| {
            Ok(state(lua).walk(truthy(&ignore_filter)).len())
        })?,
    )?;

    // `CombatLogSetCurrentEntry(index [, ignoreFilter])` → 1 or nil. 1 is the oldest entry, 0 the
    // newest and -1 the one before it. An index that names no entry leaves nothing selected.
    g.set(
        "CombatLogSetCurrentEntry",
        lua.create_function(|lua, (index, ignore_filter): (f64, Value)| {
            let mut st = state(lua);
            let walk = st.walk(truthy(&ignore_filter));
            let index = index as i64;
            let at = if index >= 1 {
                index - 1
            } else {
                walk.len() as i64 - 1 + index
            };
            st.cursor = usize::try_from(at).ok().and_then(|i| walk.get(i).copied());
            Ok(flag(st.cursor.is_some()))
        })?,
    )?;

    // `CombatLogAdvanceEntry(count [, ignoreFilter])` → 1 or nil. Steps over the walked entries
    // from the selected one; a selection the walk does not hold stands just before the next one
    // it does. Running off either end leaves nothing selected.
    g.set(
        "CombatLogAdvanceEntry",
        lua.create_function(|lua, (count, ignore_filter): (f64, Value)| {
            let mut st = state(lua);
            let Some(cursor) = st.cursor else {
                return Ok(Value::Nil);
            };
            let count = count as i64;
            if count == 0 {
                return Ok(flag(true));
            }
            let walk = st.walk(truthy(&ignore_filter));
            let before = walk.partition_point(|&i| i < cursor) as i64;
            let at = if walk.get(before as usize) == Some(&cursor) || count < 0 {
                before + count
            } else {
                before + count - 1
            };
            st.cursor = usize::try_from(at).ok().and_then(|i| walk.get(i).copied());
            Ok(flag(st.cursor.is_some()))
        })?,
    )?;

    g.set(
        "CombatLogGetCurrentEntry",
        lua.create_function(|lua, ()| {
            let values = {
                let st = state(lua);
                st.cursor
                    .and_then(|c| st.entries.get(c))
                    .map(|e| e.values.clone())
            };
            match values {
                Some(values) => multi(lua, values),
                None => Ok(MultiValue::new()),
            }
        })?,
    )?;

    g.set(
        "CombatLogClearEntries",
        lua.create_function(|lua, ()| {
            let mut st = state(lua);
            st.entries.clear();
            st.cursor = None;
            Ok(())
        })?,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: u64 = 0x10;
    const BOAR: u64 = 0xF130_0000_0000_0042;

    fn me() -> CombatLogUnit {
        CombatLogUnit {
            guid: ME,
            name: Some("Grom".to_owned()),
            flags: 0x511,
        }
    }

    fn boar() -> CombatLogUnit {
        CombatLogUnit {
            guid: BOAR,
            name: Some("Boar".to_owned()),
            flags: 0xA48,
        }
    }

    fn swing(t: f64, amount: i64) -> CombatLogEntry {
        CombatLogEntry {
            timestamp: t,
            subevent: "SWING_DAMAGE",
            source: Some(me()),
            dest: Some(boar()),
            prefix: CombatLogPrefix::None,
            suffix: CombatLogSuffix::Damage(CombatLogDamage {
                amount,
                school: 1,
                critical: true,
                ..Default::default()
            }),
        }
    }

    fn fireball(t: f64) -> CombatLogEntry {
        CombatLogEntry {
            timestamp: t,
            subevent: "SPELL_DAMAGE",
            source: Some(boar()),
            dest: Some(me()),
            prefix: CombatLogPrefix::Spell {
                id: 133,
                name: Some("Fireball".to_owned()),
                school: 4,
            },
            suffix: CombatLogSuffix::Damage(CombatLogDamage {
                amount: 40,
                school: 4,
                resisted: 10,
                ..Default::default()
            }),
        }
    }

    /// A VM with a frame recording each combat-log event's argument count and a few values.
    fn listening() -> UiScript {
        let s = UiScript::new().unwrap();
        s.run(
            r##"
            LOG = {}
            local f = CreateFrame("Frame")
            f:RegisterEvent("COMBAT_LOG_EVENT_UNFILTERED")
            f:RegisterEvent("COMBAT_LOG_EVENT")
            f:SetScript("OnEvent", function()
                local n = select("#", CombatLogGetCurrentEventInfo())
                local _, sub = CombatLogGetCurrentEventInfo()
                table.insert(LOG, event .. ":" .. arg2 .. ":" .. n .. ":" .. tostring(sub == arg2))
            end)
            "##,
        )
        .unwrap();
        s
    }

    #[test]
    fn a_swing_fires_both_events_with_twenty_one_values() {
        let mut s = listening();
        s.push_combat_log_entry(swing(100.5, 12));
        assert_eq!(s.take_errors(), Vec::<String>::new());
        assert_eq!(
            s.eval::<String>(r#"return table.concat(LOG, " ")"#).unwrap(),
            "COMBAT_LOG_EVENT_UNFILTERED:SWING_DAMAGE:21:true COMBAT_LOG_EVENT:SWING_DAMAGE:21:true"
        );
        // Outside a handler the event info is nothing at all.
        assert_eq!(
            s.eval::<i64>(r##"return select("#", CombatLogGetCurrentEventInfo())"##)
                .unwrap(),
            0
        );
        s.run(
            r##"
            assert(CombatLogSetCurrentEntry(0) == 1)
            local t, sub, hide, sg, sn, sf, srf, dg, dn, df, drf,
                amount, overkill, school, resisted, blocked, absorbed, crit, glance, crush, off =
                CombatLogGetCurrentEntry()
            assert(t == 100.5 and sub == "SWING_DAMAGE" and hide == false)
            assert(sg == "0x0000000000000010" and sn == "Grom" and sf == 0x511 and srf == 0)
            assert(dg == "0xF130000000000042" and dn == "Boar" and df == 0xA48 and drf == 0)
            assert(amount == 12 and overkill == 0 and school == 1)
            assert(resisted == nil and blocked == nil and absorbed == nil)
            assert(crit == 1 and glance == nil and crush == nil and off == nil)
            "##,
        )
        .unwrap();
    }

    #[test]
    fn each_prefix_and_suffix_has_its_documented_width() {
        let mut s = UiScript::new().unwrap();
        let spell = || CombatLogPrefix::Spell {
            id: 5,
            name: None,
            school: 8,
        };
        let cases: Vec<(&'static str, CombatLogPrefix, CombatLogSuffix, i64)> = vec![
            (
                "PARTY_KILL",
                CombatLogPrefix::None,
                CombatLogSuffix::None,
                11,
            ),
            (
                "SWING_MISSED",
                CombatLogPrefix::None,
                CombatLogSuffix::Missed {
                    miss_type: "DODGE",
                    off_hand: false,
                    amount: None,
                },
                13,
            ),
            (
                "SPELL_MISSED",
                spell(),
                CombatLogSuffix::Missed {
                    miss_type: "ABSORB",
                    off_hand: false,
                    amount: Some(30),
                },
                17,
            ),
            (
                "SPELL_HEAL",
                spell(),
                CombatLogSuffix::Heal {
                    amount: 9,
                    critical: true,
                },
                18,
            ),
            (
                "SPELL_ENERGIZE",
                spell(),
                CombatLogSuffix::Energize {
                    amount: 9,
                    power: 1,
                },
                17,
            ),
            (
                "SPELL_PERIODIC_LEECH",
                spell(),
                CombatLogSuffix::Leech {
                    amount: 9,
                    power: 0,
                    extra: 4,
                },
                18,
            ),
            ("SPELL_INSTAKILL", spell(), CombatLogSuffix::None, 14),
            (
                "ENVIRONMENTAL_DAMAGE",
                CombatLogPrefix::Environmental("FALLING"),
                CombatLogSuffix::Damage(CombatLogDamage {
                    amount: 50,
                    school: 1,
                    ..Default::default()
                }),
                22,
            ),
        ];
        for (subevent, prefix, suffix, width) in cases {
            s.run("CombatLogClearEntries()").unwrap();
            s.push_combat_log_entry(CombatLogEntry {
                timestamp: 1.0,
                subevent,
                source: None,
                dest: Some(me()),
                prefix,
                suffix,
            });
            // A trailing nil is still a value of the list, so the width is the pushed count.
            let got = s
                .eval::<i64>(
                    r##"CombatLogSetCurrentEntry(0); return select("#", CombatLogGetCurrentEntry())"##,
                )
                .unwrap();
            assert_eq!(got, width, "{subevent}");
        }
        // No source: the zero GUID, no name, the NONE flags, and `hideCaster`.
        s.run(
            r##"
            local _, sub, hide, sg, sn, sf, _, _, _, _, _, env, amount = CombatLogGetCurrentEntry()
            assert(sub == "ENVIRONMENTAL_DAMAGE" and hide == true)
            assert(sg == "0x0000000000000000" and sn == nil and sf == COMBATLOG_OBJECT_NONE)
            assert(env == "FALLING" and amount == 50)
            "##,
        )
        .unwrap();
    }

    #[test]
    fn the_filter_gates_the_filtered_event_and_the_entry_walk() {
        let mut s = listening();
        s.run(r#"CombatLogAddFilter("spell_damage, SPELL_HEAL", nil, COMBATLOG_FILTER_ME, "fireBALL")"#)
            .unwrap();
        s.push_combat_log_entry(swing(1.0, 5));
        s.push_combat_log_entry(fireball(2.0));
        s.push_combat_log_entry(swing(3.0, 6));
        assert_eq!(
            s.eval::<String>(r#"return table.concat(LOG, " ")"#)
                .unwrap(),
            "COMBAT_LOG_EVENT_UNFILTERED:SWING_DAMAGE:21:true \
             COMBAT_LOG_EVENT_UNFILTERED:SPELL_DAMAGE:24:true \
             COMBAT_LOG_EVENT:SPELL_DAMAGE:24:true \
             COMBAT_LOG_EVENT_UNFILTERED:SWING_DAMAGE:21:true"
        );
        s.run(
            r##"
            assert(CombatLogGetNumEntries() == 1 and CombatLogGetNumEntries(true) == 3)
            assert(CombatLogSetCurrentEntry(1) == 1)
            local _, sub, _, _, _, _, _, _, _, _, _, id, name, school, amount, _, _, resisted =
                CombatLogGetCurrentEntry()
            assert(sub == "SPELL_DAMAGE" and id == 133 and name == "Fireball" and school == 4)
            assert(amount == 40 and resisted == 10)
            assert(CombatLogSetCurrentEntry(2) == nil and CombatLogGetCurrentEntry() == nil)

            -- A second filter widens the set: filters are alternatives.
            CombatLogAddFilter("SWING_DAMAGE", "0x0000000000000010")
            assert(CombatLogGetNumEntries() == 3)
            CombatLogResetFilter()
            CombatLogAddFilter(nil, nil, nil, 133)
            assert(CombatLogGetNumEntries() == 1)
            CombatLogResetFilter()
            assert(CombatLogGetNumEntries() == 3)

            local ok, err = pcall(CombatLogAddFilter, nil, COMBATLOG_OBJECT_TYPE_PLAYER)
            assert(not ok and string.find(tostring(err), "incomplete filter for srcMask", 1, true))
            ok, err = pcall(CombatLogAddFilter, nil, nil, 0x11)
            assert(not ok and string.find(tostring(err), "incomplete filter for dstMask", 1, true))
            assert(CombatLogGetNumEntries() == 3)
            "##,
        )
        .unwrap();
    }

    #[test]
    fn the_selection_walks_both_ways_and_falls_off_the_ends() {
        let mut s = UiScript::new().unwrap();
        for (i, t) in [1.0, 2.0, 3.0, 4.0, 5.0].into_iter().enumerate() {
            if i % 2 == 0 {
                s.push_combat_log_entry(swing(t, i as i64));
            } else {
                s.push_combat_log_entry(fireball(t));
            }
        }
        s.run(
            r##"
            local function at() local t = CombatLogGetCurrentEntry() return t end
            assert(CombatLogAdvanceEntry(1) == nil)
            assert(CombatLogSetCurrentEntry(-1) == 1 and at() == 4)
            assert(CombatLogAdvanceEntry(1) == 1 and at() == 5)
            assert(CombatLogAdvanceEntry(1) == nil and at() == nil)
            assert(CombatLogSetCurrentEntry(1) == 1 and at() == 1)
            assert(CombatLogAdvanceEntry(0) == 1 and at() == 1)
            assert(CombatLogAdvanceEntry(3) == 1 and at() == 4)
            assert(CombatLogAdvanceEntry(-2) == 1 and at() == 2)
            assert(CombatLogSetCurrentEntry(-5) == nil)

            -- Under a filter the steps count matching entries only, from wherever the selection
            -- stands: entry 2 is no swing, so one step forward is entry 3 and one back entry 1.
            CombatLogAddFilter("SWING_DAMAGE")
            assert(CombatLogSetCurrentEntry(2, true) == 1 and at() == 2)
            assert(CombatLogAdvanceEntry(1) == 1 and at() == 3)
            assert(CombatLogAdvanceEntry(1) == 1 and at() == 5)
            assert(CombatLogSetCurrentEntry(2, true) == 1)
            assert(CombatLogAdvanceEntry(-1) == 1 and at() == 1)
            assert(CombatLogSetCurrentEntry(0) == 1 and at() == 5)
            assert(CombatLogSetCurrentEntry(-1) == 1 and at() == 3)

            CombatLogClearEntries()
            assert(CombatLogGetNumEntries(true) == 0 and at() == nil)
            "##,
        )
        .unwrap();
    }

    #[test]
    fn an_arriving_entry_retires_the_ones_past_the_retention_time() {
        let mut s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<f64>("return CombatLogGetRetentionTime()").unwrap(),
            300.0
        );
        s.run("CombatLogSetRetentionTime(10)").unwrap();
        assert_eq!(
            s.eval::<f64>("return CombatLogGetRetentionTime()").unwrap(),
            10.0
        );
        s.push_combat_log_entry(swing(100.0, 1));
        s.push_combat_log_entry(swing(105.0, 2));
        s.run("assert(CombatLogSetCurrentEntry(1) == 1)").unwrap();
        s.push_combat_log_entry(swing(112.0, 3));
        // The first is past the horizon; the selection that stood on it is on the next one.
        s.run(
            r##"
            assert(CombatLogGetNumEntries() == 2)
            local t = CombatLogGetCurrentEntry()
            assert(t == 105)
            assert(not pcall(CombatLogSetRetentionTime, -1))
            "##,
        )
        .unwrap();
    }

    #[test]
    fn the_object_test_needs_all_four_groups_or_a_special_bit() {
        let s = UiScript::new().unwrap();
        s.run(
            r##"
            local ME, HOSTILE_NPC = 0x511, 0xA48
            assert(CombatLog_Object_IsA(ME, COMBATLOG_FILTER_ME) == 1)
            assert(CombatLog_Object_IsA(ME, COMBATLOG_FILTER_MINE) == 1)
            assert(CombatLog_Object_IsA(HOSTILE_NPC, COMBATLOG_FILTER_ME) == nil)
            assert(CombatLog_Object_IsA(HOSTILE_NPC, COMBATLOG_FILTER_HOSTILE_UNITS) == 1)
            assert(CombatLog_Object_IsA(ME, COMBATLOG_OBJECT_TYPE_PLAYER) == nil)
            assert(CombatLog_Object_IsA(0x10000 + HOSTILE_NPC, COMBATLOG_OBJECT_TARGET) == 1)
            assert(CombatLog_Object_IsA(COMBATLOG_OBJECT_NONE, COMBATLOG_FILTER_UNKNOWN_UNITS) == 1)
            assert(CombatLog_Object_IsA(ME, COMBATLOG_FILTER_UNKNOWN_UNITS) == nil)
            assert(CombatLog_Object_IsA(ME, COMBATLOG_FILTER_EVERYTHING) == 1)
            assert(CombatLog_Object_IsA(0, 0) == nil)
            assert(select("#", CombatLog_Object_IsA(0, 0)) == 1)
            assert(COMBATLOG_OBJECT_AFFILIATION_MASK == 15 and COMBATLOG_OBJECT_RAIDTARGET8 == 128)
            assert(COMBATLOG_FILTER_EVERYTHING == 4294967295)
            "##,
        )
        .unwrap();
    }
}
