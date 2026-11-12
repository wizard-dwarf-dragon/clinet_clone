//! nampower's unit-descriptor readers: the name-to-field mapping behind `GetUnitData(unitToken)`
//! and `GetUnitField(unitToken, fieldName)`.
//!
//! **The names are the DLL's own**, read off its string pool (`0x92620`–`0x92a60`) in `UnitFields`
//! order, the same technique and the same kind of evidence as the spell record's
//! (`docs/ADDON_COMPAT.md`).
//!
//! **The indices are derived, and the derivation is checked.** Only thirteen `FIELD_UNIT_*`
//! constants existed in this tree; the rest come from 1.12's own `UnitFields` layout, where every
//! block's size is known. Those thirteen are spread across the whole block (22, 28, 34, 35, 46,
//! 47, 95, 113, 133, 138, 143, 144, 147) and every one of them lands exactly where the layout
//! puts it — thirteen independent confirmations, which is why this is a derivation and not a
//! guess. [`tests::the_derived_indices_agree_with_every_constant_the_tree_already_had`] is that
//! check, run rather than asserted in a comment.
//!
//! **Two of the four aura blocks are *not* here.** `GetUnitField` answers `aura` and
//! `auraApplications` from the filtered per-unit aura list, and `GetUnitData` answers them the
//! same way, so the two cannot disagree about which auras a unit has. Reading those raw slots
//! here as well would be a second, differently-filtered answer to one question. `auraFlags` and
//! `auraLevels` have no such second source and are the raw blocks.

use benilla_protocol::ObjectFields;
use benilla_ui::script::RecValue;

/// The descriptor index [`FIELDS`] gives for one name, for a reader that needs the index and
/// not the kind — `ui_np_events.rs`'s own index table checks itself against this, which is the
/// point of exposing it: two hand-written tables of the same numbers, each able to catch the
/// other, rather than one table nothing disagrees with.
#[cfg(test)]
pub(crate) fn index_of(name: &str) -> Option<u16> {
    FIELDS
        .iter()
        .find(|(n, _, _)| *n == name)
        .map(|(_, i, _)| *i)
}

/// `OBJECT_END`: every `UnitFields` index is relative to this.
const OBJECT_END: u16 = 6;

/// The 1.12 `UnitFields` block, as `(name, index, kind)` in field order — the key order
/// `GetUnitData`'s table is built in.
///
/// **What is deliberately absent**, beyond the aura blocks the module note explains: nampower's
/// own list ends with seven computed columns that are not descriptor fields at all — `status`,
/// `zoneId`, `posX`, `posY`, `guid`, `power`, `maxPower`. Five of those are added by
/// [`unit_fields`]'s caller because this client knows them (`ui_unit::raw_unit_fields`: the
/// object guid, the position pair, and the **active** power type's own slot). `status` and
/// `zoneId` are left out: nothing in the string pool or the corpus says what `status` is a status
/// *of*, and a zone is only knowable for the player — `GetZoneText` is that answer, and
/// inventing a per-unit one would be a number a caller could not tell was wrong.
///
/// Sizes are the layout's own: the seven leading GUID pairs are two dwords each, `power1..5` and
/// `maxPower1..5` five, the virtual-item slots three and six, `resistances` and the two power-cost
/// bands seven. The aura ids (47..=94) and applications (113..=124) are deliberately absent (see
/// the module note); the flags are six dwords and the levels twelve, one byte a slot.
const FIELDS: &[(&str, u16, Kind)] = &[
    ("charm", OBJECT_END, Kind::Guid),
    ("summon", OBJECT_END + 2, Kind::Guid),
    ("charmedBy", OBJECT_END + 4, Kind::Guid),
    ("summonedBy", OBJECT_END + 6, Kind::Guid),
    ("createdBy", OBJECT_END + 8, Kind::Guid),
    // `UNIT_FIELD_TARGET`, which nampower's own name list does not carry — included because it is
    // the one GUID column in this block an addon is most likely to want, and naming it costs
    // nothing a caller asking for a name that upstream lacks would not already get as nil.
    ("target", OBJECT_END + 10, Kind::Guid),
    ("persuaded", OBJECT_END + 12, Kind::Guid),
    ("channelObject", OBJECT_END + 14, Kind::Guid),
    ("health", 22, Kind::Int),
    ("power1", 23, Kind::Int),
    ("power2", 24, Kind::Int),
    ("power3", 25, Kind::Int),
    ("power4", 26, Kind::Int),
    ("power5", 27, Kind::Int),
    ("maxHealth", 28, Kind::Int),
    ("maxPower1", 29, Kind::Int),
    ("maxPower2", 30, Kind::Int),
    ("maxPower3", 31, Kind::Int),
    ("maxPower4", 32, Kind::Int),
    ("maxPower5", 33, Kind::Int),
    ("level", 34, Kind::Int),
    ("factionTemplate", 35, Kind::Int),
    ("bytes0", 36, Kind::Int),
    ("virtualItemDisplay", 37, Kind::Ints(3)),
    ("virtualItemInfo", 40, Kind::Ints(6)),
    ("flags", 46, Kind::Int),
    ("auraFlags", 95, Kind::Ints(6)),
    ("auraLevels", 101, Kind::Bytes(12)),
    ("auraState", 125, Kind::Int),
    // `UNIT_FIELD_BASEATTACKTIME` is two dwords; upstream names them separately.
    ("baseAttackTime", 126, Kind::Int),
    ("offhandAttackTime", 127, Kind::Int),
    ("rangedAttackTime", 128, Kind::Int),
    ("boundingRadius", 129, Kind::Num),
    ("combatReach", 130, Kind::Num),
    ("displayId", 131, Kind::Int),
    ("nativeDisplayId", 132, Kind::Int),
    ("mountDisplayId", 133, Kind::Int),
    ("minDamage", 134, Kind::Num),
    ("maxDamage", 135, Kind::Num),
    ("minOffhandDamage", 136, Kind::Num),
    ("maxOffhandDamage", 137, Kind::Num),
    ("bytes1", 138, Kind::Int),
    ("petNumber", 139, Kind::Int),
    ("petNameTimestamp", 140, Kind::Int),
    ("petExperience", 141, Kind::Int),
    ("petNextLevelExp", 142, Kind::Int),
    ("dynamicFlags", 143, Kind::Int),
    ("channelSpell", 144, Kind::Int),
    ("modCastSpeed", 145, Kind::Num),
    ("createdBySpell", 146, Kind::Int),
    ("npcFlags", 147, Kind::Int),
    ("npcEmoteState", 148, Kind::Int),
    ("trainingPoints", 149, Kind::Int),
    ("stat0", 150, Kind::Int),
    ("stat1", 151, Kind::Int),
    ("stat2", 152, Kind::Int),
    ("stat3", 153, Kind::Int),
    ("stat4", 154, Kind::Int),
    ("resistances", 155, Kind::Ints(7)),
    ("baseMana", 162, Kind::Int),
    ("baseHealth", 163, Kind::Int),
    ("bytes2", 164, Kind::Int),
    ("attackPower", 165, Kind::Int),
    ("attackPowerMods", 166, Kind::Int),
    ("attackPowerMultiplier", 167, Kind::Num),
    ("rangedAttackPower", 168, Kind::Int),
    ("rangedAttackPowerMods", 169, Kind::Int),
    ("rangedAttackPowerMultiplier", 170, Kind::Num),
    ("minRangedDamage", 171, Kind::Num),
    ("maxRangedDamage", 172, Kind::Num),
    ("powerCostModifier", 173, Kind::Ints(7)),
    ("powerCostMultiplier", 180, Kind::Nums(7)),
];

/// How one column's dwords are read.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// One dword, as an integer.
    Int,
    /// One dword, as a float.
    Num,
    /// Two dwords, low then high, written as a GUID token.
    Guid,
    /// `n` dwords as a 1-based table of integers.
    Ints(usize),
    /// `n` dwords as a 1-based table of floats.
    Nums(usize),
    /// `n` dwords as a 1-based table of their `4n` bytes, low byte first.
    Bytes(usize),
}

/// The key the caller fills with `OBJECT_FIELD_GUID`, which is not in the unit block.
pub(crate) const GUID_KEY: &str = "guid";

/// Read every column this mapping names off `fields`, as `(name, value)` pairs in field order.
///
/// A dword the descriptor has not sent reads **zero**, which is what it holds in the reference:
/// the block starts zeroed and the server's updates leave a zero field out, so "never sent" and
/// "zero" are one fact there, and `GetUnitField(unit, "mountDisplayId")` is the number 0 for a
/// unit on foot. A caller comparing that against a number must not meet a nil.
pub(crate) fn unit_fields(fields: &ObjectFields) -> Vec<(&'static str, RecValue)> {
    let word = |at: u16| fields.at(at).unwrap_or(0);
    let mut out = Vec::with_capacity(FIELDS.len() + 5);
    for &(name, at, kind) in FIELDS {
        let value = match kind {
            Kind::Int => RecValue::Int(i64::from(word(at))),
            Kind::Num => RecValue::Num(f64::from(f32::from_bits(word(at)))),
            Kind::Guid => RecValue::Str(benilla_ui::script::guid_token(
                u64::from(word(at)) | u64::from(word(at + 1)) << 32,
            )),
            Kind::Ints(n) => {
                RecValue::Ints((0..n).map(|i| i64::from(word(at + i as u16))).collect())
            }
            Kind::Nums(n) => RecValue::Nums(
                (0..n)
                    .map(|i| f64::from(f32::from_bits(word(at + i as u16))))
                    .collect(),
            ),
            Kind::Bytes(n) => RecValue::Ints(
                (0..n)
                    .flat_map(|i| word(at + i as u16).to_le_bytes())
                    .map(i64::from)
                    .collect(),
            ),
        };
        out.push((name, value));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The thirteen `FIELD_UNIT_*` constants this tree already had, against the derived layout.
    ///
    /// This is the test that makes the rest of the table trustworthy. The indices in [`FIELDS`]
    /// are derived from 1.12's `UnitFields` block sizes, not read off anything — and these
    /// thirteen are spread from 22 to 147, so a derivation that got any block's size wrong would
    /// put at least one of them in the wrong place.
    #[test]
    fn the_derived_indices_agree_with_every_constant_the_tree_already_had() {
        use benilla_protocol::field as f;

        let at = |name: &str| {
            FIELDS
                .iter()
                .find(|(n, _, _)| *n == name)
                .map(|(_, i, _)| *i)
                .unwrap_or_else(|| panic!("{name} is not in FIELDS"))
        };
        for (name, known) in [
            ("health", f::FIELD_UNIT_HEALTH),
            ("maxHealth", f::FIELD_UNIT_MAXHEALTH),
            ("level", f::FIELD_UNIT_LEVEL),
            ("factionTemplate", f::FIELD_UNIT_FACTIONTEMPLATE),
            ("flags", f::FIELD_UNIT_FLAGS),
            ("mountDisplayId", f::FIELD_UNIT_MOUNTDISPLAYID),
            ("bytes1", f::FIELD_UNIT_BYTES_1),
            ("dynamicFlags", f::FIELD_UNIT_DYNAMIC_FLAGS),
            ("channelSpell", f::FIELD_UNIT_CHANNEL_SPELL),
            ("npcFlags", f::FIELD_UNIT_NPC_FLAGS),
        ] {
            assert_eq!(at(name), known, "{name}");
        }
        // The aura ids and applications are the two blocks this table leaves to the aura list:
        // nothing in FIELDS may fall inside 47..=94 or 113..=124, which is where they live.
        assert_eq!(f::FIELD_UNIT_AURA, 47);
        assert_eq!(f::FIELD_UNIT_AURAFLAGS, 95);
        assert_eq!(f::FIELD_UNIT_AURAAPPLICATIONS, 113);
        for &(name, at, kind) in FIELDS {
            let span = match kind {
                Kind::Int | Kind::Num => 1u16,
                Kind::Guid => 2,
                Kind::Ints(n) | Kind::Nums(n) | Kind::Bytes(n) => n as u16,
            };
            for i in at..at + span {
                assert!(
                    !(47..=94).contains(&i) && !(113..=124).contains(&i),
                    "{name} overlaps the aura blocks at index {i}"
                );
            }
        }
        // And no two columns overlap, which a hand-written offset table is exactly the thing to
        // get wrong.
        let mut claimed: Vec<(u16, &str)> = Vec::new();
        for &(name, at, kind) in FIELDS {
            let span = match kind {
                Kind::Int | Kind::Num => 1u16,
                Kind::Guid => 2,
                Kind::Ints(n) | Kind::Nums(n) | Kind::Bytes(n) => n as u16,
            };
            for i in at..at + span {
                if let Some((_, other)) = claimed.iter().find(|(j, _)| *j == i) {
                    panic!("{name} and {other} both claim index {i}");
                }
                claimed.push((i, name));
            }
        }
        // The block ends where 1.12's `UNIT_END` does, bar the last modifier field nothing names.
        let last = claimed.iter().map(|(i, _)| *i).max().expect("fields");
        assert_eq!(last, 186, "the last named column is powerCostMultiplier[6]");
    }

    /// An unstreamed dword reads zero, as the reference's zeroed block does, in every kind.
    #[test]
    fn an_unstreamed_column_reads_zero_in_every_kind() {
        use benilla_protocol::field as f;

        let fields = ObjectFields::from_pairs(&[
            (f::FIELD_UNIT_HEALTH, 4321),
            (f::FIELD_UNIT_LEVEL, 60),
            (129, 1.5f32.to_bits()),   // boundingRadius, a real float
            (OBJECT_END + 10, 0xdead), // target's low half only
            (156, 40),                 // resistances[2], holy
            (101, 0x3c00_1e0a),        // auraLevels 1..4: 10, 30, 0, 60
        ]);
        let got = unit_fields(&fields);
        let find = |name: &str| got.iter().find(|(n, _)| *n == name).map(|(_, v)| v.clone());

        assert_eq!(got.len(), FIELDS.len(), "every named column answers");
        assert_eq!(find("health"), Some(RecValue::Int(4321)));
        assert_eq!(find("level"), Some(RecValue::Int(60)));
        assert_eq!(
            find("boundingRadius"),
            Some(RecValue::Num(1.5)),
            "a float column is read as a float, not as its bit pattern"
        );
        assert_eq!(find("maxHealth"), Some(RecValue::Int(0)));
        assert_eq!(find("mountDisplayId"), Some(RecValue::Int(0)));
        assert_eq!(find("combatReach"), Some(RecValue::Num(0.0)));
        assert_eq!(
            find("target"),
            Some(RecValue::Str(benilla_ui::script::guid_token(0xdead))),
            "the unsent high half is the zero it holds in the reference"
        );
        assert_eq!(
            find("charm"),
            Some(RecValue::Str(benilla_ui::script::guid_token(0)))
        );
        assert_eq!(
            find("resistances"),
            Some(RecValue::Ints(vec![0, 40, 0, 0, 0, 0, 0])),
            "an array is always its full width, the unsent dwords zero"
        );
        assert_eq!(find("auraFlags"), Some(RecValue::Ints(vec![0; 6])));
        let Some(RecValue::Ints(levels)) = find("auraLevels") else {
            panic!("auraLevels is an integer array");
        };
        assert_eq!(levels.len(), 48, "one byte a slot");
        assert_eq!(levels[..5], [10, 30, 0, 60, 0], "low byte first");

        // A fully streamed GUID pair joins at 32 bits.
        let fields =
            ObjectFields::from_pairs(&[(OBJECT_END + 10, 0xdead), (OBJECT_END + 11, 0xf130)]);
        let got = unit_fields(&fields);
        let find = |name: &str| got.iter().find(|(n, _)| *n == name).map(|(_, v)| v.clone());
        assert_eq!(
            find("target"),
            Some(RecValue::Str(benilla_ui::script::guid_token(
                0x0000_f130_0000_dead
            )))
        );
    }
}
