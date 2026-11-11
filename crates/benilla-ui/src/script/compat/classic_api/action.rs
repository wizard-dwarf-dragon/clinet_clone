//! ClassicAPI's `Action` namespace: the bare `GetActionInfo`, and the two `C_ActionBar` entries
//! that need the model (`GetItemActionOnEquipSpellID`, `EnableActionRangeCheck` with its
//! `ACTION_RANGE_CHECK_UPDATE` event). The rest of `C_ActionBar` is written over the stock action
//! verbs in `lua/action_bar.lua`, which fills the table this file creates. Over the same action table
//! the stock `GetActionTexture`/`GetActionCount`/`IsConsumableAction` already read
//! (`script/action.rs`'s `Model::actions`). Signature is from the upstream repo's own `docs/API.md`
//! (fetched 2026-10-05).
//!
//! Upstream reaches this by unpacking a `uint32` whose top nibble is a type tag, then
//! disambiguating its one ambiguous tag (`0x4`, macro-or-bag-item) by walking the macro-slot map.
//! benilla needs none of that: the host pushes `ActionSlot::kind` already separated into the three
//! `ACTION_KIND_*` bytes, so the tag is read rather than inferred, and the macro/bag-item
//! ambiguity upstream has to resolve does not exist here.
//!
//! The one thing upstream cannot do and this can: upstream returns `"item", nil` for a
//! bag-instance item reference, because extracting the item id from the bag-action hash "needs
//! more reversing than we've done". benilla's slot carries the resolved id for every kind, so the
//! id is always real here.

use std::collections::{HashMap, HashSet};

use mlua::{Lua, MultiValue, Value};

use crate::script::action::{ACTION_KIND_ITEM, ACTION_KIND_MACRO, ACTION_KIND_SPELL};
use crate::script::{Model, ScriptValue};

/// The action table's extent: twelve buttons on ten pages.
const ACTION_SLOTS: u32 = 120;

/// A template spell block the item grants while worn.
const TRIGGER_EQUIP: u32 = 1;

/// `C_ActionBar.EnableActionRangeCheck`'s book: how many callers want each slot watched, what
/// each watched slot last reported, and which slots owe a report regardless of change. It lives
/// with the VM, so a reload starts it empty.
#[derive(Default)]
struct RangeChecks {
    counts: HashMap<u32, u32>,
    /// `(isInRange, checksRange)` as last fired.
    reported: HashMap<u32, (bool, bool)>,
    owed: HashSet<u32>,
}

/// Fires `ACTION_RANGE_CHECK_UPDATE(slot, isInRange, checksRange)` for every watched slot whose
/// answer moved, and for every slot enabled since its last report. Runs once a tick and only
/// while a frame listens for the event, so an owed report waits for its listener.
pub(super) fn poll_range_checks(lua: &Lua) {
    let fire: Vec<(u32, bool, bool)> = {
        let model = lua.app_data_ref::<Model>().expect("model app_data");
        if !model
            .event_to_frames
            .get("ACTION_RANGE_CHECK_UPDATE")
            .is_some_and(|f| !f.is_empty())
        {
            return;
        }
        let Some(mut checks) = lua.app_data_mut::<RangeChecks>() else {
            return;
        };
        if checks.counts.is_empty() {
            return;
        }
        let mut slots: Vec<u32> = checks.counts.keys().copied().collect();
        slots.sort_unstable();
        let mut fire = Vec::new();
        for slot in slots {
            // What `IsActionInRange` answers: nil is "no check was made".
            let now = match model
                .action_states
                .get(&slot)
                .and_then(|s| s.state.in_range)
            {
                Some(in_range) => (in_range, true),
                None => (false, false),
            };
            let owed = checks.owed.remove(&slot);
            if owed || checks.reported.get(&slot) != Some(&now) {
                checks.reported.insert(slot, now);
                fire.push((slot, now.0, now.1));
            }
        }
        fire
    };
    for (slot, in_range, checked) in fire {
        crate::script::tick::fire_event_into(
            lua,
            "ACTION_RANGE_CHECK_UPDATE",
            vec![
                ScriptValue::Int(i64::from(slot)),
                ScriptValue::Bool(in_range),
                ScriptValue::Bool(checked),
            ],
        );
    }
}

/// The item a slot stands for: the slot's own, or the one its macro's button shows.
fn slot_item(model: &Model, slot: u32) -> Option<u32> {
    let action = model.actions.get(&slot)?;
    match action.kind & 0xf0 {
        ACTION_KIND_ITEM => Some(action.action),
        ACTION_KIND_MACRO => model.macro_bound_items.get(&action.action).copied(),
        _ => None,
    }
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(RangeChecks::default());
    let bar = lua.create_table()?;

    // C_ActionBar.EnableActionRangeCheck(slot, enable): one more or one fewer caller watching
    // the slot. Each enable owes the slot one report at its next check, changed or not.
    bar.set(
        "EnableActionRangeCheck",
        lua.create_function(|lua, (slot, enable): (Value, Value)| {
            let slot = match slot {
                Value::Integer(i) => u32::try_from(i).ok(),
                Value::Number(n) if n.fract() == 0.0 && (1.0..=120.0).contains(&n) => {
                    Some(n as u32)
                }
                _ => None,
            };
            let Some(slot) = slot.filter(|s| (1..=ACTION_SLOTS).contains(s)) else {
                return Ok(());
            };
            let Some(mut checks) = lua.app_data_mut::<RangeChecks>() else {
                return Ok(());
            };
            if !matches!(enable, Value::Nil | Value::Boolean(false)) {
                *checks.counts.entry(slot).or_insert(0) += 1;
                checks.owed.insert(slot);
            } else if let Some(n) = checks.counts.get_mut(&slot) {
                *n -= 1;
                if *n == 0 {
                    checks.counts.remove(&slot);
                    checks.reported.remove(&slot);
                    checks.owed.remove(&slot);
                }
            }
            Ok(())
        })?,
    )?;

    // C_ActionBar.GetItemActionOnEquipSpellID(actionID) → the spell the slot's item grants while
    // worn; nil for no item, no such spell, or a template not yet cached.
    bar.set(
        "GetItemActionOnEquipSpellID",
        lua.create_function(|lua, slot: Option<u32>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(slot
                .and_then(|s| slot_item(&model, s))
                .and_then(|id| model.item_templates.get(&id))
                .and_then(|t| {
                    t.item_spells
                        .iter()
                        .find(|s| s.trigger == TRIGGER_EQUIP && s.spell_id != 0)
                        .map(|s| s.spell_id)
                        .or_else(|| {
                            t.spell_triggers
                                .iter()
                                .find(|&&(trigger, spell, _)| {
                                    trigger == TRIGGER_EQUIP && spell != 0
                                })
                                .map(|&(_, spell, _)| spell)
                        })
                }))
        })?,
    )?;
    lua.globals().set("C_ActionBar", bar)?;

    // GetActionInfo(slot) → `actionType, id, subType`, nothing for an empty slot. `subType` is
    // only ever `"spell"`, and only for a spell action, as upstream documents (its engine helper
    // hardcodes the pet flag to 0 on this table; pet-bar actions live in their own table, which
    // the stock pet-action verbs read).
    lua.globals().set(
        "GetActionInfo",
        lua.create_function(|lua, slot: Option<u32>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(action) = slot.and_then(|s| model.actions.get(&s)) else {
                return Ok(MultiValue::new());
            };
            // The kind byte's top nibble, the same mask `script/action.rs` tests the macro kind
            // with: a slot carries its kind in the high bits and flags in the low ones.
            let kind = match action.kind & 0xf0 {
                ACTION_KIND_SPELL => "spell",
                ACTION_KIND_MACRO => "macro",
                ACTION_KIND_ITEM => "item",
                // A kind byte this crate does not know is not an action it can describe; nothing
                // is the loop terminator every caller already handles.
                _ => return Ok(MultiValue::new()),
            };
            let mut out = vec![
                Value::String(lua.create_string(kind)?),
                Value::Integer(i64::from(action.action)),
            ];
            if kind == "spell" {
                out.push(Value::String(lua.create_string("spell")?));
            }
            Ok(MultiValue::from_vec(out))
        })?,
    )
}

#[cfg(test)]
mod tests {
    use crate::script::{ActionSlot, ActionState, UiScript};

    fn range(in_range: Option<bool>) -> ActionState {
        ActionState {
            in_range,
            has_range: true,
            ..Default::default()
        }
    }

    #[test]
    fn range_check_reports_once_per_enable_and_then_only_on_change() {
        let mut s = UiScript::new().unwrap();
        s.run(
            r#"LOG = {}
               local f = CreateFrame("Frame")
               f:RegisterEvent("ACTION_RANGE_CHECK_UPDATE")
               f:SetScript("OnEvent", function()
                   table.insert(LOG, arg1 .. ":" .. tostring(arg2) .. ":" .. tostring(arg3))
               end)
               C_ActionBar.EnableActionRangeCheck(3, true)
               C_ActionBar.EnableActionRangeCheck(0, true)
               C_ActionBar.EnableActionRangeCheck(121, true)"#,
        )
        .unwrap();
        s.tick(0.0);
        s.tick(0.0);
        assert_eq!(
            s.eval::<String>("return table.concat(LOG, ' ')").unwrap(),
            "3:false:false"
        );
        s.set_action_state(3, Some(range(Some(true))));
        s.tick(0.0);
        s.set_action_state(3, Some(range(Some(false))));
        s.tick(0.0);
        s.tick(0.0);
        assert_eq!(
            s.eval::<String>("return table.concat(LOG, ' ')").unwrap(),
            "3:false:false 3:true:true 3:false:true"
        );
        // A second button enabling the same slot is told the state as it stands.
        s.run("C_ActionBar.EnableActionRangeCheck(3, true)")
            .unwrap();
        s.tick(0.0);
        assert_eq!(s.eval::<i64>("return table.getn(LOG)").unwrap(), 4);
        // One disable leaves the other watcher; the second stops the slot.
        s.run("C_ActionBar.EnableActionRangeCheck(3, false)")
            .unwrap();
        s.set_action_state(3, Some(range(Some(true))));
        s.tick(0.0);
        assert_eq!(s.eval::<i64>("return table.getn(LOG)").unwrap(), 5);
        s.run("C_ActionBar.EnableActionRangeCheck(3, false) C_ActionBar.EnableActionRangeCheck(3, false)")
            .unwrap();
        s.set_action_state(3, Some(range(None)));
        s.tick(0.0);
        assert_eq!(s.eval::<i64>("return table.getn(LOG)").unwrap(), 5);
        assert!(s.take_errors().is_empty());
    }

    #[test]
    fn on_equip_spell_is_nil_without_an_item_or_its_template() {
        use crate::script::action::{ACTION_KIND_ITEM, ACTION_KIND_SPELL};

        let mut s = UiScript::new().unwrap();
        s.set_action(1, Some(slot(ACTION_KIND_SPELL, 133)));
        s.set_action(2, Some(slot(ACTION_KIND_ITEM, 6948)));
        for probe in [1, 2, 3, 500] {
            assert!(s
                .eval::<Option<i64>>(&format!(
                    "return C_ActionBar.GetItemActionOnEquipSpellID({probe})"
                ))
                .unwrap()
                .is_none());
        }
        s.set_item_template(
            6948,
            crate::script::item_stats::ItemTemplateView {
                spell_triggers: vec![(0, 11, String::new()), (1, 9396, String::new())],
                ..Default::default()
            },
        );
        assert_eq!(
            s.eval::<i64>("return C_ActionBar.GetItemActionOnEquipSpellID(2)")
                .unwrap(),
            9396
        );
    }

    fn slot(kind: u8, action: u32) -> ActionSlot {
        ActionSlot {
            kind,
            action,
            ..Default::default()
        }
    }

    #[test]
    fn get_action_info_reads_the_kind_byte_and_only_a_spell_carries_a_subtype() {
        use crate::script::action::{ACTION_KIND_ITEM, ACTION_KIND_MACRO, ACTION_KIND_SPELL};

        let mut s = UiScript::new().unwrap();
        s.set_action(1, Some(slot(ACTION_KIND_SPELL, 133)));
        s.set_action(2, Some(slot(ACTION_KIND_MACRO, 7)));
        s.set_action(3, Some(slot(ACTION_KIND_ITEM, 6948)));

        assert_eq!(
            s.eval::<(String, i64, String)>("return GetActionInfo(1)")
                .unwrap(),
            ("spell".to_string(), 133, "spell".to_string())
        );
        assert_eq!(
            s.arity("GetActionInfo(1)").unwrap(),
            3,
            "a spell carries the subType"
        );

        assert_eq!(
            s.eval::<(String, i64)>("return GetActionInfo(2)").unwrap(),
            ("macro".to_string(), 7)
        );
        assert_eq!(
            s.arity("GetActionInfo(2)").unwrap(),
            2,
            "a macro has no subType"
        );

        // Upstream returns `"item", nil` for a bag-instance reference; benilla's slot carries the
        // resolved id, so the id is real here.
        assert_eq!(
            s.eval::<(String, i64)>("return GetActionInfo(3)").unwrap(),
            ("item".to_string(), 6948)
        );

        // An empty slot and a missing argument are both nothing, not a row of nils.
        assert_eq!(s.arity("GetActionInfo(9)").unwrap(), 0);
        assert_eq!(s.arity("GetActionInfo()").unwrap(), 0);
    }
}
