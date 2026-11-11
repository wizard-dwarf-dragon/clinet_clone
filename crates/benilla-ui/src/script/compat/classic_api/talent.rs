//! ClassicAPI's two talent id getters: `GetTalentSpellID` and `GetTalentIDByIndex`.
//!
//! 1.12's `GetTalentInfo` names a talent by `(tab, index)` and gives its name, icon and rank,
//! never an id. These two answer the ids behind that pair — the spell a rank teaches and the
//! `Talent.dbc` row — out of the same snapshot `GetTalentInfo` reads
//! ([`crate::script::TalentUiState`]), so the three cannot disagree about an index.
//!
//! **The class argument.** Upstream takes an optional class id and answers for any class's
//! tree. The snapshot holds the player's own trees only, so the player's class (or no class at
//! all) answers and any other class answers nil.

use mlua::{Lua, Value};

use super::spell_data as data;
use crate::script::{Model, TalentView};

/// A 1-based index argument: a positive whole number, or a string that reads as one.
fn index(v: &Value) -> Option<usize> {
    data::number(v)
        .filter(|n| *n >= 1.0 && *n < 65_536.0)
        .map(|n| n as usize)
}

/// Whether the optional class argument names the trees the snapshot holds.
fn own_class(model: &Model, class: &Value) -> bool {
    match class {
        Value::Nil => true,
        other => data::number(other).is_some_and(|c| c == f64::from(model.player_req.class_id)),
    }
}

/// The talent a `(tab, index, classID)` triple names.
fn talent<'a>(model: &'a Model, tab: &Value, idx: &Value, class: &Value) -> Option<&'a TalentView> {
    if !own_class(model, class) {
        return None;
    }
    model
        .talents
        .talents
        .get(index(tab)? - 1)?
        .get(index(idx)? - 1)
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();

    // `GetTalentSpellID(tab, index [, rank [, classID]])` -> the spell that rank teaches, or
    // nil. With no rank it is the rank the player holds, and rank 1 for a talent with no points
    // in it — the spell the talent button's tooltip shows.
    g.set(
        "GetTalentSpellID",
        lua.create_function(
            |lua, (tab, idx, rank, class): (Value, Value, Value, Value)| {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                let Some(t) = talent(&model, &tab, &idx, &class) else {
                    return Ok(None);
                };
                let rank = match rank {
                    Value::Nil => Some(t.rank.max(1) as usize),
                    other => index(&other),
                };
                Ok(rank
                    .and_then(|r| t.rank_spells.get(r - 1))
                    .filter(|&&spell| spell != 0)
                    .map(|&spell| i64::from(spell)))
            },
        )?,
    )?;

    // `GetTalentIDByIndex(tab, index [, classID])` -> the `Talent.dbc` row id, or nil.
    g.set(
        "GetTalentIDByIndex",
        lua.create_function(|lua, (tab, idx, class): (Value, Value, Value)| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(talent(&model, &tab, &idx, &class)
                .filter(|t| t.id != 0)
                .map(|t| i64::from(t.id)))
        })?,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::script::{PlayerReqState, TalentUiState, TalentView, UiScript};

    /// A priest with one tab: an untouched five-rank talent and a three-rank one at rank 2.
    fn seeded() -> UiScript {
        let mut s = UiScript::new().unwrap();
        s.set_player_req_state(PlayerReqState {
            class_id: 5,
            ..Default::default()
        });
        s.set_talents(TalentUiState {
            talents: vec![vec![
                TalentView {
                    id: 342,
                    rank_spells: vec![14522, 14788, 14789, 14790, 14791],
                    max_rank: 5,
                    ..Default::default()
                },
                TalentView {
                    id: 174,
                    rank_spells: vec![14520, 14780, 14781],
                    rank: 2,
                    max_rank: 3,
                    ..Default::default()
                },
            ]],
            ..Default::default()
        });
        s
    }

    #[test]
    fn the_rank_spell_defaults_to_the_held_rank_and_to_rank_one_with_no_points() {
        let s = seeded();
        assert_eq!(
            s.eval::<(i64, i64, i64, i64)>(
                "return GetTalentSpellID(1, 1), GetTalentSpellID(1, 2), \
                        GetTalentSpellID(1, 2, 3), GetTalentSpellID(1, 1, 5, 5)"
            )
            .unwrap(),
            (14522, 14780, 14781, 14791)
        );
    }

    #[test]
    fn a_rank_an_index_or_a_class_out_of_reach_is_nil() {
        let s = seeded();
        for call in [
            "GetTalentSpellID(1, 2, 4)",
            "GetTalentSpellID(1, 2, 0)",
            "GetTalentSpellID(1, 3)",
            "GetTalentSpellID(2, 1)",
            "GetTalentSpellID(0, 1)",
            "GetTalentSpellID('x', 1)",
            "GetTalentSpellID()",
            "GetTalentSpellID(1, 1, nil, 8)",
            "GetTalentIDByIndex(1, 3)",
            "GetTalentIDByIndex(-1, 1)",
            "GetTalentIDByIndex(1, 1, 8)",
            "GetTalentIDByIndex()",
        ] {
            assert_eq!(
                s.eval::<(i64, bool)>(&format!("return select('#', {call}), ({call}) == nil"))
                    .unwrap(),
                (1, true),
                "{call}"
            );
        }
    }

    #[test]
    fn the_row_id_is_the_talents_own() {
        let s = seeded();
        assert_eq!(
            s.eval::<(i64, i64, i64)>(
                "return GetTalentIDByIndex(1, 1), GetTalentIDByIndex(1, 2), \
                        GetTalentIDByIndex(1, 2, 5)"
            )
            .unwrap(),
            (342, 174, 174)
        );
    }
}
