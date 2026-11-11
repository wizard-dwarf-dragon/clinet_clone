//! ClassicAPI's `Tracking` group: `GetNumTrackingTypes`, `GetTrackingInfo` and `SetTracking`.
//!
//! 1.12 knows only the tracking spell that is active (`GetTrackingTexture`,
//! `CancelTrackingBuff`); it keeps no list of the ones the player could switch to. These three
//! add that list, so a minimap addon can build a tracking menu without a table of spell ids.
//!
//! **What a tracking spell is.** A spell in the player's book with an effect that applies one of
//! the three tracking auras — the same three the active-tracker cache keys on
//! ([`crate::script::TrackingState`]). Read off `Spell.dbc`, so a realm's own trackers are in
//! the list too; in book order, which is the order the spec gives the indices.

use mlua::{Lua, MultiValue, Value};

use super::spell_data as data;
use crate::script::{Model, SpellSlotView};

/// `SPELL_AURA_TRACK_CREATURES`, `_TRACK_RESOURCES` and `_TRACK_STEALTHED`.
const TRACK_AURAS: [i64; 3] = [44, 45, 151];

/// The book's tracking spells, in slot order.
fn trackers(model: &Model) -> impl Iterator<Item = &SpellSlotView> {
    model.spellbook.slots.iter().filter(|s| {
        data::ints(model, s.spell_id, "effectApplyAuraName")
            .iter()
            .any(|aura| TRACK_AURAS.contains(aura))
    })
}

/// The tracker a 1-based list index names.
fn tracker<'a>(model: &'a Model, index: &Value) -> Option<&'a SpellSlotView> {
    let n = data::number(index).filter(|n| *n >= 1.0)? as usize;
    trackers(model).nth(n - 1)
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();

    g.set(
        "GetNumTrackingTypes",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(trackers(&model).count() as i64)
        })?,
    )?;

    // `GetTrackingInfo(index)` -> `name, texture, active, "spell", spellID`, or nothing past the
    // end of the list. `active` is 1 or nil. The active tracker shows the icon the minimap
    // button shows, which is the spell's "active" icon where it has one.
    g.set(
        "GetTrackingInfo",
        lua.create_function(|lua, index: Value| {
            if !matches!(index, Value::Integer(_) | Value::Number(_)) {
                return Err(mlua::Error::runtime("Usage: GetTrackingInfo(index)"));
            }
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(spell) = tracker(&model, &index) else {
                return Ok(MultiValue::new());
            };
            let live = model
                .tracking
                .as_ref()
                .filter(|t| t.spell_id == spell.spell_id);
            let icon = live
                .and_then(|t| t.icon.clone())
                .or_else(|| spell.texture.clone());
            Ok(MultiValue::from_vec(vec![
                Value::String(lua.create_string(&spell.name)?),
                match icon {
                    Some(path) => Value::String(lua.create_string(&path)?),
                    None => Value::Nil,
                },
                if live.is_some() {
                    Value::Integer(1)
                } else {
                    Value::Nil
                },
                Value::String(lua.create_string("spell")?),
                Value::Integer(i64::from(spell.spell_id)),
            ]))
        })?,
    )?;

    // `SetTracking([index])`: a tracker is selected by casting it, so this queues the cast
    // `CastSpell(slot, "spell")` queues for that book slot. Anything but a number turns the
    // active tracker off, which is `CancelTrackingBuff()` with its gate.
    g.set(
        "SetTracking",
        lua.create_function(|lua, index: Value| {
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            if matches!(index, Value::Integer(_) | Value::Number(_)) {
                if let Some(id) = tracker(&model, &index).map(|s| s.spell_id) {
                    model.spell_casts.push(id);
                }
            } else if let Some(id) = model
                .tracking
                .as_ref()
                .filter(|t| t.cancelable)
                .map(|t| t.spell_id)
            {
                model.cancel_aura_requests.push(id);
            }
            Ok(())
        })?,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::script::{
        RecValue, SpellBookState, SpellSlotView, SpellTabView, TrackingState, UiScript,
    };

    /// Find Herbs (2383), Heroic Strike (78), Find Minerals (2580).
    fn herbalist() -> UiScript {
        let mut s = UiScript::new().unwrap();
        let slot = |spell_id, name: &str, icon: &str| SpellSlotView {
            spell_id,
            name: name.into(),
            texture: Some(format!("Interface\\Icons\\{icon}")),
            ..Default::default()
        };
        s.set_spellbook(SpellBookState {
            tabs: vec![SpellTabView {
                name: "General".into(),
                texture: None,
                offset: 0,
                num_spells: 3,
            }],
            slots: vec![
                slot(2383, "Find Herbs", "INV_Misc_Flower_02"),
                slot(78, "Heroic Strike", "Ability_Rogue_Ambush"),
                slot(2580, "Find Minerals", "Spell_Nature_Earthquake"),
            ],
        });
        s.set_spell_rec_probes(
            Box::new(|id, field| match (id, field) {
                (2383 | 2580, "effectApplyAuraName") => Some(RecValue::Ints(vec![45, 0, 0])),
                (78, "effectApplyAuraName") => Some(RecValue::Ints(vec![0, 0, 0])),
                _ => None,
            }),
            Box::new(|_| None),
        );
        s
    }

    #[test]
    fn the_list_is_the_books_tracking_spells_in_book_order() {
        let mut s = herbalist();
        assert_eq!(s.eval::<i64>("return GetNumTrackingTypes()").unwrap(), 2);
        assert_eq!(
            s.eval::<(i64, String, String, bool, String, i64)>(
                "local name, texture, active, category, id = GetTrackingInfo(1) \
                 return select('#', GetTrackingInfo(1)), name, texture, active == nil, \
                        category, id"
            )
            .unwrap(),
            (
                5,
                "Find Herbs".to_string(),
                "Interface\\Icons\\INV_Misc_Flower_02".to_string(),
                true,
                "spell".to_string(),
                2383
            )
        );
        // The live tracker is flagged and wears the minimap button's icon.
        s.set_tracking(Some(TrackingState {
            spell_id: 2580,
            name: Some("Find Minerals".into()),
            icon: Some("Interface\\Icons\\Spell_Nature_Earthquake_Active".into()),
            cancelable: true,
        }));
        assert_eq!(
            s.eval::<(String, String, i64, i64, bool)>(
                "local name, texture, active, _, id = GetTrackingInfo(2) \
                 local _, _, other = GetTrackingInfo(1) \
                 return name, texture, active, id, other == nil"
            )
            .unwrap(),
            (
                "Find Minerals".to_string(),
                "Interface\\Icons\\Spell_Nature_Earthquake_Active".to_string(),
                1,
                2580,
                true
            )
        );
        assert_eq!(s.arity("GetTrackingInfo(3)").unwrap(), 0);
        assert_eq!(s.arity("GetTrackingInfo(0)").unwrap(), 0);
        let error = s.run("GetTrackingInfo('x')").unwrap_err().to_string();
        assert!(error.contains("Usage: GetTrackingInfo(index)"), "{error}");
    }

    #[test]
    fn set_tracking_casts_the_listed_spell_and_no_index_cancels_the_live_one() {
        let mut s = herbalist();
        s.run("SetTracking(2)").unwrap();
        assert_eq!(s.take_spell_casts(), vec![2580]);
        s.run("SetTracking(9)").unwrap();
        assert!(s.take_spell_casts().is_empty());

        // Nothing tracked: nothing to cancel.
        s.run("SetTracking()").unwrap();
        assert!(s.take_cancel_aura_requests().is_empty());
        s.set_tracking(Some(TrackingState {
            spell_id: 2383,
            name: None,
            icon: None,
            cancelable: true,
        }));
        s.run("SetTracking()").unwrap();
        assert_eq!(s.take_cancel_aura_requests(), vec![2383]);
        assert!(s.take_spell_casts().is_empty());
    }

    #[test]
    fn a_character_with_no_tracker_has_an_empty_list() {
        let s = UiScript::new().unwrap();
        assert_eq!(s.eval::<i64>("return GetNumTrackingTypes()").unwrap(), 0);
        assert_eq!(s.arity("GetTrackingInfo(1)").unwrap(), 0);
    }
}
