//! nampower's `Spell.dbc` row readers: the name-to-column mapping behind `GetSpellRec(spellId)`
//! and `GetSpellRecField(spellId, fieldName)`.
//!
//! **The names are the DLL's own**, read off its string pool in `Spell.dbc` column order
//! (`0x91d68`–`0x92460`, bracketed on one side by the item-row names and on the other by format
//! strings — `docs/ADDON_COMPAT.md` has the technique). [`FIELDS`] answers every one of them off
//! `benilla_formats::SpellDisplay`, and `nameSubtext` beside them.
//!
//! **Why this lives here and not in `benilla-ui`.** It is a mapping from upstream's spelling to
//! `SpellDisplay`'s fields, so it belongs beside that struct's reader; a copy on the VM side would
//! be free to drift from it. Both verbs go through one [`field`] call, so they cannot answer
//! differently for one name — `GetSpellRec` is [`FIELDS`] walked through [`field`], nothing more.

use benilla_formats::SpellDisplay;
use benilla_ui::script::RecValue;

/// A three-element array as the 1-based Lua table every consumer walks:
/// `for i = 1, 3 do local em = effectMechanics[i]` (`SuperCleveRoidMacros/Utility.lua:7778`).
fn ints<T: Copy + Into<i64>>(a: &[T; 3]) -> RecValue {
    RecValue::Ints(a.iter().map(|&v| v.into()).collect())
}

fn nums(a: &[f32; 3]) -> RecValue {
    RecValue::Nums(a.iter().map(|&v| f64::from(v)).collect())
}

fn int(v: impl Into<i64>) -> Option<RecValue> {
    Some(RecValue::Int(v.into()))
}

/// Every name this mapping answers, in `Spell.dbc` column order — which is also the key order
/// `GetSpellRec`'s table is built in. The DLL's whole list: 61 scalars, 22 arrays and its four
/// localized strings, plus `nameSubtext`, the column's own name for `rank`.
pub(crate) const FIELDS: &[&str] = &[
    "id",
    "name",
    "nameSubtext",
    "rank",
    "description",
    "tooltip",
    "school",
    "category",
    "castUI",
    "dispel",
    "mechanic",
    "attributes",
    "attributesEx",
    "attributesEx2",
    "attributesEx3",
    "attributesEx4",
    "stances",
    "stancesNot",
    "targets",
    "targetCreatureType",
    "requiresSpellFocus",
    "casterAuraState",
    "targetAuraState",
    "castingTimeIndex",
    "recoveryTime",
    "categoryRecoveryTime",
    "interruptFlags",
    "auraInterruptFlags",
    "channelInterruptFlags",
    "procFlags",
    "procChance",
    "procCharges",
    "maxLevel",
    "baseLevel",
    "spellLevel",
    "durationIndex",
    "powerType",
    "manaCost",
    "manaCostPerlevel",
    "manaPerSecond",
    "manaPerSecondPerLevel",
    "rangeIndex",
    "speed",
    "modalNextSpell",
    "stackAmount",
    "totem",
    "reagent",
    "reagentCount",
    "equippedItemClass",
    "equippedItemSubClassMask",
    "equippedItemInventoryTypeMask",
    "spellVisual",
    "spellVisual2",
    "spellIconID",
    "activeIconID",
    "spellPriority",
    "manaCostPercentage",
    "startRecoveryCategory",
    "startRecoveryTime",
    "maxTargetLevel",
    "spellFamilyName",
    "spellFamilyFlags",
    "maxAffectedTargets",
    "dmgClass",
    "preventionType",
    "stanceBarOrder",
    "minFactionId",
    "minReputation",
    "requiredAuraVision",
    "effect",
    "effectDieSides",
    "effectBaseDice",
    "effectDicePerLevel",
    "effectRealPointsPerLevel",
    "effectBasePoints",
    "effectMechanic",
    "effectImplicitTargetA",
    "effectImplicitTargetB",
    "effectRadiusIndex",
    "effectApplyAuraName",
    "effectAmplitude",
    "effectMultipleValue",
    "effectChainTarget",
    "effectItemType",
    "effectMiscValue",
    "effectTriggerSpell",
    "effectPointsPerComboPoint",
    "dmgMultiplier",
];

/// One field of spell `id`'s row `d` by nampower's name for it.
///
/// `rank` is upstream's `nameSubtext` under the name this client's own earlier binding used, kept
/// because `SuperCleveRoidMacros` asks by it (`GetSpellRecField(spellId, "rank")`); both answer
/// the same string. A spell with no rank line answers the empty string rather than nothing, as
/// the reference's own `GetSpellName` second return does; `description` and `tooltip`, the aura's
/// line, answer the empty string the same way, their `$` tokens as the file has them.
pub(crate) fn field(id: u32, d: &SpellDisplay, name: &str) -> Option<RecValue> {
    let tail = &d.rec_tail;
    Some(match name {
        "id" => return int(id),
        "name" => RecValue::Str(d.name.clone()),
        "nameSubtext" | "rank" => RecValue::Str(d.rank.clone().unwrap_or_default()),
        "description" => RecValue::Str(d.description.clone().unwrap_or_default()),
        "tooltip" => RecValue::Str(d.aura_description.clone().unwrap_or_default()),
        "targetCreatureType" => return int(tail.target_creature_type),
        "procFlags" => return int(tail.proc_flags),
        "procCharges" => return int(tail.proc_charges),
        "manaPerSecondPerLevel" => return int(tail.mana_per_second_per_level),
        "spellVisual2" => return int(tail.visual2),
        "spellPriority" => return int(tail.spell_priority),
        "maxTargetLevel" => return int(tail.max_target_level),
        "maxAffectedTargets" => return int(tail.max_affected_targets),
        "dmgClass" => return int(tail.dmg_class),
        "minFactionId" => return int(tail.min_faction_id),
        "minReputation" => return int(tail.min_reputation),
        "requiredAuraVision" => return int(tail.required_aura_vision),
        "effectPointsPerComboPoint" => nums(&tail.effect_points_per_combo_point),
        "dmgMultiplier" => nums(&tail.dmg_multiplier),
        "school" => return int(d.school),
        "category" => return int(d.category),
        "castUI" => return int(d.cast_ui),
        "dispel" => return int(d.dispel),
        "mechanic" => return int(d.mechanic),
        "attributes" => return int(d.attributes),
        "attributesEx" => return int(d.attributes_ex),
        "attributesEx2" => return int(d.attributes_ex2),
        "attributesEx3" => return int(d.attributes_ex3),
        "attributesEx4" => return int(d.attributes_ex4),
        "stances" => return int(d.stances),
        "stancesNot" => return int(d.stances_not),
        "targets" => return int(d.targets),
        "requiresSpellFocus" => return int(d.requires_spell_focus),
        "casterAuraState" => return int(d.caster_aura_state),
        "targetAuraState" => return int(d.target_aura_state),
        "castingTimeIndex" => return int(d.casting_time_index),
        "recoveryTime" => return int(d.recovery_ms),
        "categoryRecoveryTime" => return int(d.category_recovery_ms),
        "interruptFlags" => return int(d.interrupt_flags),
        "auraInterruptFlags" => return int(d.aura_interrupt_flags),
        "channelInterruptFlags" => return int(d.channel_interrupt_flags),
        "procChance" => return int(d.proc_chance),
        "maxLevel" => return int(d.max_level),
        "baseLevel" => return int(d.base_level),
        "spellLevel" => return int(d.spell_level),
        "durationIndex" => return int(d.duration_index),
        "powerType" => return int(d.power_type),
        "manaCost" => return int(d.mana_cost),
        "manaCostPerlevel" => return int(d.mana_cost_per_level),
        "manaPerSecond" => return int(d.mana_per_second),
        "rangeIndex" => return int(d.range_index),
        "speed" => RecValue::Num(f64::from(d.speed)),
        "modalNextSpell" => return int(d.modal_next_spell),
        "stackAmount" => return int(d.stack_amount),
        // The two totem slots and the eight reagent pairs, as their own 1-based tables — the
        // same shape the effect arrays take, since upstream's record holds all of them as C
        // arrays and Lua has one way to spell an array.
        "totem" => RecValue::Ints(d.totems.iter().map(|&v| i64::from(v)).collect()),
        "reagent" => RecValue::Ints(d.reagents.iter().map(|&(id, _)| i64::from(id)).collect()),
        "reagentCount" => RecValue::Ints(d.reagents.iter().map(|&(_, n)| i64::from(n)).collect()),
        "equippedItemClass" => return int(d.equipped_item_class),
        "equippedItemSubClassMask" => return int(d.equipped_item_subclass_mask),
        "equippedItemInventoryTypeMask" => return int(d.equipped_item_inventory_type_mask),
        "spellVisual" => return int(d.visual),
        "spellIconID" => return int(d.icon_id),
        "activeIconID" => return int(d.active_icon_id),
        "manaCostPercentage" => return int(d.mana_cost_pct),
        "startRecoveryCategory" => return int(d.start_recovery_category),
        "startRecoveryTime" => return int(d.start_recovery_ms),
        "spellFamilyName" => return int(d.spell_family),
        // The 64-bit mask, which Lua 5.1 numbers hold exactly only to 2^53. Every real 1.12 row
        // fits: the highest bit any `Spell.dbc` family mask sets is 42. Cast rather than
        // truncated so a hypothetical high bit would be visible as a wrong number rather than
        // silently dropped.
        #[allow(clippy::cast_possible_wrap)]
        "spellFamilyFlags" => RecValue::Int(d.spell_family_flags as i64),
        "preventionType" => return int(d.prevention_type),
        "stanceBarOrder" => return int(d.stance_bar_order),
        "effect" => ints(&d.effects.map(|v| v as i64)),
        "effectDieSides" => ints(&d.effect_die_sides),
        "effectBaseDice" => ints(&d.effect_base_dice),
        "effectDicePerLevel" => ints(&d.effect_dice_per_level),
        "effectRealPointsPerLevel" => nums(&d.effect_real_points_per_level),
        "effectBasePoints" => ints(&d.effect_base_points),
        "effectMechanic" => ints(&d.effect_mechanic),
        "effectImplicitTargetA" => ints(&d.effect_implicit_target_a),
        "effectImplicitTargetB" => ints(&d.effect_implicit_target_b),
        "effectRadiusIndex" => ints(&d.effect_radius_index),
        "effectApplyAuraName" => ints(&d.effect_apply_aura),
        "effectAmplitude" => ints(&d.effect_amplitude),
        "effectMultipleValue" => nums(&d.effect_multiple_value),
        "effectChainTarget" => ints(&d.effect_chain_targets),
        "effectItemType" => ints(&d.effect_item_type),
        "effectMiscValue" => ints(&d.effect_misc_value),
        "effectTriggerSpell" => ints(&d.effect_trigger_spell),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every name [`FIELDS`] lists is one [`field`] answers, and vice versa for the sample row —
    /// the gate that keeps `GetSpellRec`'s key list and the per-field reader in step. A name in
    /// the list the reader does not know would be a nil-valued key, which in Lua is an absent one.
    #[test]
    fn every_listed_field_is_one_the_reader_answers() {
        let d = SpellDisplay {
            name: "Fireball".into(),
            ..Default::default()
        };
        let missing: Vec<&str> = FIELDS
            .iter()
            .copied()
            .filter(|n| field(1, &d, n).is_none())
            .collect();
        assert_eq!(
            FIELDS.len(),
            61 + 22 + 4 + 1,
            "the DLL's list and `nameSubtext`"
        );
        assert_eq!(field(133, &d, "id"), Some(RecValue::Int(133)));
        assert!(
            missing.is_empty(),
            "FIELDS names the reader does not answer: {missing:?}"
        );
        assert!(
            field(1, &d, "notAColumn").is_none(),
            "and an unknown name is still None"
        );
        // No duplicates: a repeated key would be written twice into one table.
        let mut sorted = FIELDS.to_vec();
        sorted.sort_unstable();
        let before = sorted.len();
        sorted.dedup();
        assert_eq!(sorted.len(), before, "FIELDS has a duplicate");
    }

    /// The array fields are three long and in effect order, which is the shape every consumer
    /// walks (`for i = 1, 3`). Asserted on real values so a transposed or truncated array shows.
    #[test]
    fn the_array_fields_are_three_long_in_effect_order() {
        let d = SpellDisplay {
            effect_mechanic: [0, 12, 0],
            effect_apply_aura: [3, 0, 0],
            effect_misc_value: [-1, 7, 0],
            effect_real_points_per_level: [0.0, 1.5, 0.0],
            ..Default::default()
        };
        assert_eq!(
            field(1, &d, "effectMechanic"),
            Some(RecValue::Ints(vec![0, 12, 0]))
        );
        assert_eq!(
            field(1, &d, "effectApplyAuraName"),
            Some(RecValue::Ints(vec![3, 0, 0]))
        );
        assert_eq!(
            field(1, &d, "effectMiscValue"),
            Some(RecValue::Ints(vec![-1, 7, 0])),
            "signed, and the sign survives"
        );
        assert_eq!(
            field(1, &d, "effectRealPointsPerLevel"),
            Some(RecValue::Nums(vec![0.0, 1.5, 0.0]))
        );
        // The reagent pair splits into two arrays of eight, ids and counts in slot order.
        let d = SpellDisplay {
            reagents: [
                (17_030, 1),
                (0, 0),
                (0, 0),
                (0, 0),
                (0, 0),
                (0, 0),
                (0, 0),
                (0, 0),
            ],
            ..Default::default()
        };
        assert_eq!(
            field(1, &d, "reagent"),
            Some(RecValue::Ints(vec![17_030, 0, 0, 0, 0, 0, 0, 0]))
        );
        assert_eq!(
            field(1, &d, "reagentCount"),
            Some(RecValue::Ints(vec![1, 0, 0, 0, 0, 0, 0, 0]))
        );
    }

    /// A rank-less spell answers the empty string, not nothing: the caller concatenates it.
    #[test]
    fn a_rankless_spell_answers_an_empty_rank() {
        let d = SpellDisplay::default();
        assert_eq!(field(1, &d, "rank"), Some(RecValue::Str(String::new())));
        assert_eq!(
            field(1, &d, "nameSubtext"),
            field(1, &d, "rank"),
            "upstream's name and this client's own earlier one answer the same string"
        );
    }
}
