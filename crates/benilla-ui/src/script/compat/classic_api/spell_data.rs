//! The two things every ClassicAPI spell function shares: the identifier grammar and the
//! `Spell.dbc` column readers.
//!
//! **Identifiers.** Upstream's `C_Spell` members take a *spell identifier* — a spell id, a spell
//! name or a spell link — and answer nil or false for one that resolves to nothing; none of them
//! raises on a string. [`ident`] is that grammar. The bare globals keep 1.12's
//! `(slot, bookType)` overload beside it, which [`legacy`] adds.
//!
//! **Columns.** The DBC row is read through the one by-name mapping nampower's `GetSpellRecField`
//! already uses ([`crate::script::SpellRecFieldProbe`]), so a ClassicAPI predicate and a
//! `GetSpellRec` reader cannot disagree about a column. A VM with no host has no probe; every
//! reader here then answers `None` and the caller gives its documented "unknown spell" answer.

use mlua::Value;

use crate::script::spellbook::{book_slot, rank_number, split_subtext};
use crate::script::{Model, RecValue, SpellSlotView};

/// `Spell.dbc` `Attributes` bit 6: a passive.
pub(super) const ATTR_PASSIVE: i64 = 0x40;
/// The melee auto-attack, "Attack": one spell id rather than an attribute.
pub(super) const ATTACK: u32 = 6603;

/// A scalar integer column of the spell's row.
pub(super) fn int(model: &Model, spell_id: u32, field: &str) -> Option<i64> {
    match model.spell_rec_field_probe.as_ref()?(spell_id, field)? {
        RecValue::Int(v) => Some(v),
        _ => None,
    }
}

/// An integer array column (the per-effect `[3]`s, the reagent `[8]`s); empty when unreadable.
pub(super) fn ints(model: &Model, spell_id: u32, field: &str) -> Vec<i64> {
    match model
        .spell_rec_field_probe
        .as_ref()
        .and_then(|p| p(spell_id, field))
    {
        Some(RecValue::Ints(v)) => v,
        _ => Vec::new(),
    }
}

/// Whether any source can name the spell: the book, or the host's `Spell.dbc`.
pub(super) fn exists(model: &Model, spell_id: u32) -> bool {
    spell_id != 0 && crate::script::spellbook::spell_display(model, spell_id).is_some()
}

/// A Lua number, or a numeric string, as a number.
pub(super) fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Integer(i) => Some(*i as f64),
        Value::Number(n) => Some(*n),
        Value::String(s) => s.to_str().ok().and_then(|s| s.trim().parse::<f64>().ok()),
        _ => None,
    }
}

/// A number as a spell id: positive and whole enough to index a row.
fn as_id(n: f64) -> Option<u32> {
    (1.0..4_294_967_296.0).contains(&n).then_some(n as u32)
}

/// The id inside a spell link, `…|Hspell:<id>…`: the digits after the first `spell:`.
pub(super) fn link_id(text: &str) -> Option<u32> {
    let at = text.find("spell:")? + "spell:".len();
    let digits: String = text[at..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok().filter(|&id| id != 0)
}

/// A book spell by name: whole and case-insensitive, an optional `(Rank N)` suffix pinning that
/// subtext, else the highest rank held. The player's book first, the pet's second; the flag says
/// which answered.
///
/// Passives match, which is where this parts from `CastSpellByName`'s resolver: that one picks
/// something to *cast*, this one names a spell to be asked about.
pub(super) fn by_name(model: &Model, query: &str) -> Option<(u32, bool)> {
    let (name, subtext) = split_subtext(query);
    if name.is_empty() {
        return None;
    }
    let pick = |slots: &[SpellSlotView]| {
        slots
            .iter()
            .filter(|s| s.name.eq_ignore_ascii_case(name))
            .filter(|s| match subtext {
                Some(want) => s
                    .rank
                    .as_deref()
                    .is_some_and(|r| r.eq_ignore_ascii_case(want)),
                None => true,
            })
            .enumerate()
            .max_by_key(|(i, s)| (rank_number(s.rank.as_deref()), *i))
            .map(|(_, s)| s.spell_id)
    };
    pick(&model.spellbook.slots)
        .map(|id| (id, false))
        .or_else(|| pick(&model.pet_book.slots).map(|id| (id, true)))
}

/// A string identifier: a link, a numeric string, or a book name.
fn text_ident(model: &Model, text: &str) -> Option<u32> {
    if let Some(id) = link_id(text) {
        return Some(id);
    }
    if let Ok(n) = text.trim().parse::<f64>() {
        return as_id(n);
    }
    by_name(model, text).map(|(id, _)| id)
}

/// A `C_Spell` spell identifier to a spell id: a number, a `spell:` link, a numeric string or a
/// name out of the player's or the pet's book. `None` for anything else, nil and tables included —
/// the caller answers nil or false, never an error.
pub(super) fn ident(model: &Model, v: &Value) -> Option<u32> {
    match v {
        Value::Integer(_) | Value::Number(_) => as_id(number(v)?),
        Value::String(s) => text_ident(model, &s.to_str().ok()?),
        _ => None,
    }
}

/// Whether a book-type argument names the pet's book: the string `"pet"` in any case, or the
/// numeric `Enum.SpellBookSpellBank.Pet` (1).
pub(super) fn is_pet_bank(v: &Value) -> bool {
    match v {
        Value::String(s) => s.to_str().is_ok_and(|s| s.eq_ignore_ascii_case("pet")),
        Value::Integer(1) => true,
        Value::Number(n) => *n == 1.0,
        _ => false,
    }
}

/// The book slot a `(slot, bookType)` pair names; `None` for an empty or out-of-range slot.
pub(super) fn slot<'a>(model: &'a Model, index: &Value, bank: &Value) -> Option<&'a SpellSlotView> {
    let index = number(index).filter(|n| (1.0..=1024.0).contains(n))? as u32;
    book_slot(
        model,
        index,
        if is_pet_bank(bank) { "pet" } else { "spell" },
    )
}

/// A bare global's spell argument pair, which keeps 1.12's `(slot, bookType)` overload beside
/// the identifier forms: a number with a **string** second argument is a book slot, anything else
/// is an [`ident`].
pub(super) fn legacy(model: &Model, a: &Value, b: &Value) -> Option<u32> {
    match (a, b) {
        (Value::Integer(_) | Value::Number(_), Value::String(_)) => {
            slot(model, a, b).map(|s| s.spell_id)
        }
        _ => ident(model, a),
    }
}

/// `value` after the player's spell modifier for `op` (nampower's `SpellModOp` numbering): the
/// flat term added, then the percentage applied. Unchanged where no modifier touches the spell.
pub(super) fn modified(model: &Model, spell_id: u32, op: u8, value: f64) -> f64 {
    match model
        .spell_modifier_probe
        .as_ref()
        .and_then(|p| p(spell_id, op))
    {
        Some((flat, pct)) => (value + f64::from(flat)) * f64::from(pct) / 100.0,
        None => value,
    }
}

/// The cast-time, radius and skill-line joins for a spell, at the player's level.
pub(super) fn detail(model: &Model, spell_id: u32) -> Option<crate::script::SpellDetail> {
    model.spell_detail_probe.as_ref()?(spell_id, model.player_req.level)
}
