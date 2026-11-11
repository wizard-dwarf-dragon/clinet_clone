//! ClassicAPI's `C_SpellBook`: the modern-shaped view of the stock spellbook
//! (`script/spellbook.rs`'s `SpellBookState`/`PetBookState`, fed by the app), and the skill-line
//! questions an addon starts from a `SkillLine.dbc` id.
//!
//! **Book and bank.** A slot is `(slotIndex, spellBank)`: the index is 1-based across the whole
//! book, the bank is `Enum.SpellBookSpellBank` (0 player, 1 pet) or 1.12's `"spell"`/`"pet"`
//! string. The pet book has no tabs, so every tab question about it answers nil.
//!
//! **Skill lines.** A line's rank comes from the player's live skill list, its name from the
//! same list or, for a line the player has not learned, the host's `SkillLine.dbc` reader
//! ([`SkillLineNameProbe`](crate::script::SkillLineNameProbe)); the line a spell belongs to comes
//! from the host's `SkillLineAbility.dbc` join. A VM with no host answers nil for the last two.
//!
//! **Known spells.** `GetPlayerSpellsByAura` and `ContainsAnyDisenchantSpell` read the set of
//! every spell the server has taught the player (`PlayerReqState::known_spells`) joined with the
//! book, since the book alone omits talent passives and recipes.
//!
//! Not here: `GetCurrentLevelSpells` — it filters `SkillLineAbility.dbc` by class and race
//! masks, which the host's catalog does not keep.

use mlua::{Lua, MultiValue, Table, Value};

use super::spell_data as data;
use super::spell_ext;
use crate::script::spellbook::{spell_display, SpellBookState};
use crate::script::Model;

/// Disenchant, and `SPELL_EFFECT_DISENCHANT`.
const DISENCHANT: u32 = 13262;
const EFFECT_DISENCHANT: i64 = 99;

/// `FindSpellBookSlotByID`'s own direction (id → slot): the reference's own bindings only ever go
/// slot → id (`book_slot`), so this scans both books once. `pub(super)` for `spell.rs`, which
/// needs the same lookup for every `C_Spell.*(spellID)` wrapper.
pub(super) fn find_slot(model: &Model, spell_id: u32) -> Option<(u32, &'static str)> {
    model
        .spellbook
        .slots
        .iter()
        .position(|s| s.spell_id == spell_id)
        .map(|i| (i as u32 + 1, "spell"))
        .or_else(|| {
            model
                .pet_book
                .slots
                .iter()
                .position(|s| s.spell_id == spell_id)
                .map(|i| (i as u32 + 1, "pet"))
        })
}

fn tab_index_of(book: &SpellBookState, slot_0: usize) -> Option<usize> {
    book.tabs
        .iter()
        .position(|t| slot_0 >= t.offset as usize && slot_0 < (t.offset + t.num_spells) as usize)
}

/// `FindSpellBookSlotByID`'s returns: `slot, "spell" | "pet"`, or nothing.
fn slot_values(lua: &Lua, found: Option<(u32, &'static str)>) -> mlua::Result<MultiValue> {
    Ok(match found {
        Some((slot, bank)) => MultiValue::from_vec(vec![
            Value::Integer(i64::from(slot)),
            Value::String(lua.create_string(bank)?),
        ]),
        None => MultiValue::new(),
    })
}

/// Every spell id the player knows: the server's taught set and the book's buttons.
fn known_spells(model: &Model) -> std::collections::BTreeSet<u32> {
    model
        .player_req
        .known_spells
        .iter()
        .copied()
        .chain(model.spellbook.slots.iter().map(|s| s.spell_id))
        .collect()
}

/// A `SkillLine.dbc` id's name: the player's own skill row where there is one, the host's reader
/// for a line the player has not learned.
fn skill_line_name(model: &Model, id: u32) -> Option<String> {
    model
        .skills
        .entries
        .iter()
        .find(|e| e.skill_id == id)
        .map(|e| e.name.clone())
        .or_else(|| model.skill_line_name_probe.as_ref()?(id))
        .filter(|name| !name.is_empty())
}

/// A positive whole Lua number as an id; `None` for anything else.
fn positive_id(v: &Value) -> Option<u32> {
    match v {
        Value::Integer(_) | Value::Number(_) => data::number(v)
            .filter(|n| *n >= 1.0 && *n < 4_294_967_296.0)
            .map(|n| n as u32),
        _ => None,
    }
}

pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;

    // `C_SpellBook.GetSkillLineRank(skillLineID)` -> `rank, maxRank, modifier`, or one nil for a
    // line the player has not learned. 1.12 reaches a skill only by its **index into the skills
    // window** (`GetSkillLineInfo`), which moves as lines are learnt and as categories collapse;
    // a `SkillLine.dbc` id is stable, which is why pfQuest asks by one.
    //
    // The first two are the numbers `GetSkillLineInfo` reports for that line
    // (`script/skills.rs` carries that arithmetic), so the stable-id getter and the index getter
    // cannot disagree; the third is the temporary bonus that getter reports separately.
    t.set(
        "GetSkillLineRank",
        lua.create_function(|lua, skill_id: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(entry) = positive_id(&skill_id)
                .and_then(|id| model.skills.entries.iter().find(|e| e.skill_id == id))
            else {
                return Ok(MultiValue::from_vec(vec![Value::Nil]));
            };
            let (rank, max) = crate::script::skills::displayed_ranks(entry);
            Ok(MultiValue::from_vec(vec![
                Value::Integer(rank),
                Value::Integer(max),
                Value::Integer(i64::from(entry.temp_bonus)),
            ]))
        })?,
    )?;

    // `C_SpellBook.GetSkillLineName(skillLineID)` -> the line's name, learned or not; nil for an
    // id no line owns.
    t.set(
        "GetSkillLineName",
        lua.create_function(|lua, skill_id: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(positive_id(&skill_id).and_then(|id| skill_line_name(&model, id)))
        })?,
    )?;

    // `C_SpellBook.GetSpellSkillLine(spellID)` -> `name, skillID` of the line that teaches the
    // spell, or `nil, nil`.
    t.set(
        "GetSpellSkillLine",
        lua.create_function(|lua, spell_id: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let line = positive_id(&spell_id)
                .and_then(|id| data::detail(&model, id))
                .and_then(|d| d.skill_line);
            Ok(match line {
                Some((id, name)) => (Some(name), Some(id)),
                None => (None, None),
            })
        })?,
    )?;

    // `C_SpellBook.GetSkillLineIndexByID(skillLineID)` -> the player's spellbook tab for that
    // line, or nil. A tab carries its line's name and no id, so the id is matched through the
    // name; General belongs to no line and so never matches.
    t.set(
        "GetSkillLineIndexByID",
        lua.create_function(|lua, skill_id: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(positive_id(&skill_id)
                .and_then(|id| skill_line_name(&model, id))
                .and_then(|name| model.spellbook.tabs.iter().position(|t| t.name == name))
                .map(|i| i as i64 + 1))
        })?,
    )?;

    // `FindSpellBookSlotByID(spellID)` -> `slotIndex, "spell" | "pet"`, or nothing. The id→slot
    // direction every other function in this namespace needs. The bare global is the same
    // lookup and raises its usage on a non-number.
    t.set(
        "FindSpellBookSlotByID",
        lua.create_function(|lua, spell_id: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            slot_values(
                lua,
                positive_id(&spell_id).and_then(|id| find_slot(&model, id)),
            )
        })?,
    )?;
    lua.globals().set(
        "FindSpellBookSlotByID",
        lua.create_function(|lua, spell_id: Value| {
            if !matches!(spell_id, Value::Integer(_) | Value::Number(_)) {
                return Err(mlua::Error::runtime(
                    "Usage: FindSpellBookSlotByID(spellID)",
                ));
            }
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            slot_values(
                lua,
                positive_id(&spell_id).and_then(|id| find_slot(&model, id)),
            )
        })?,
    )?;

    // `GetSpellBookItemInfo(slotIndex, spellBank)` -> a table, or nil for an empty slot.
    // `iconID` is the icon *path*, 1.12 having no file ids; `actionID` is the spell id, there
    // being no spell-override system; `isOffSpec` is always false.
    t.set(
        "GetSpellBookItemInfo",
        lua.create_function(|lua, (slot, bank): (Value, Value)| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(s) = data::slot(&model, &slot, &bank) else {
                return Ok(Value::Nil);
            };
            let out = lua.create_table()?;
            // `Enum.SpellBookItemType`: Spell for the player's book, PetAction for the pet's.
            out.set("itemType", if data::is_pet_bank(&bank) { 3 } else { 1 })?;
            out.set("actionID", s.spell_id)?;
            out.set("spellID", s.spell_id)?;
            out.set("name", s.name.clone())?;
            out.set("subName", s.rank.clone().unwrap_or_default())?;
            out.set("iconID", s.texture.clone())?;
            out.set("isPassive", s.passive)?;
            out.set("isOffSpec", false)?;
            Ok(Value::Table(out))
        })?,
    )?;

    // GetNumSpellBookSkillLines(): the player book's tab count; the reference's own
    // `GetNumSpellTabs` under the modern name (pet book has none, as `GetNumSpellTabs` already
    // documents).
    t.set(
        "GetNumSpellBookSkillLines",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(model.spellbook.tabs.len() as i64)
        })?,
    )?;

    // GetSpellBookSkillLineInfo(skillLineIndex) -> a table of `GetSpellTabInfo`'s four values
    // under their modern names, plus the two flags that are always false here.
    t.set(
        "GetSpellBookSkillLineInfo",
        lua.create_function(|lua, index: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(tab) =
                positive_id(&index).and_then(|i| model.spellbook.tabs.get(i as usize - 1))
            else {
                return Ok(Value::Nil);
            };
            let out = lua.create_table()?;
            out.set("name", tab.name.clone())?;
            out.set("iconID", tab.texture.clone())?;
            out.set("itemIndexOffset", tab.offset)?;
            out.set("numSpellBookItems", tab.num_spells)?;
            out.set("isGuild", false)?;
            out.set("shouldHide", false)?;
            Ok(Value::Table(out))
        })?,
    )?;

    // GetSpellBookItemSkillLineIndex(slotIndex, spellBank) -> the 1-based tab index the slot falls
    // in, from the tab's own offset/count (pet book has no tabs, so always nil there).
    t.set(
        "GetSpellBookItemSkillLineIndex",
        lua.create_function(|lua, (slot, bank): (Value, Value)| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            if data::is_pet_bank(&bank) {
                return Ok(None);
            }
            Ok(positive_id(&slot)
                .and_then(|slot| tab_index_of(&model.spellbook, slot as usize - 1))
                .map(|i| i as i64 + 1))
        })?,
    )?;

    // `GetSpellBookItemCastCount(slotIndex, spellBank)`: `C_Spell.GetSpellCastCount` for the
    // slot's spell; 0 for an empty slot.
    t.set(
        "GetSpellBookItemCastCount",
        lua.create_function(|lua, (slot, bank): (Value, Value)| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(data::slot(&model, &slot, &bank)
                .map_or(0, |s| spell_ext::cast_count(&model, s.spell_id)))
        })?,
    )?;

    // The loss-of-control cooldown of a slot's spell. This client tracks no control effect, so a
    // filled slot answers the documented "nothing blocks it" record and an empty one nil.
    t.set(
        "GetSpellBookItemLossOfControlCooldownInfo",
        lua.create_function(|lua, (slot, bank): (Value, Value)| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            if data::slot(&model, &slot, &bank).is_none() {
                return Ok(Value::Nil);
            }
            let out = lua.create_table()?;
            out.set("startTime", 0)?;
            out.set("duration", 0)?;
            out.set("modRate", 1)?;
            out.set("isActive", false)?;
            out.set("shouldReplaceNormalCooldown", false)?;
            Ok(Value::Table(out))
        })?,
    )?;
    t.set(
        "GetSpellBookItemLossOfControlCooldownDuration",
        lua.create_function(|lua, (slot, bank): (Value, Value)| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(data::slot(&model, &slot, &bank).map(|_| 0))
        })?,
    )?;

    // `IsClassTalentSpellBookItem(slotIndex, spellBank)`: the slot's spell is one a talent
    // teaches, or a rank of it. A trained higher rank is recognised by sharing the talent
    // spell's name, which is the one link that holds for every chain. False for the pet's book
    // and an empty slot.
    t.set(
        "IsClassTalentSpellBookItem",
        lua.create_function(|lua, (slot, bank): (Value, Value)| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            if data::is_pet_bank(&bank) {
                return Ok(false);
            }
            let Some(s) = data::slot(&model, &slot, &bank) else {
                return Ok(false);
            };
            Ok(model.talents.talents.iter().flatten().any(|talent| {
                talent.rank_spells.contains(&s.spell_id)
                    || (!talent.name.is_empty() && talent.name == s.name)
            }))
        })?,
    )?;

    // `ContainsAnyDisenchantSpell()`: the player knows a spell that disenchants items.
    t.set(
        "ContainsAnyDisenchantSpell",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let known = known_spells(&model);
            Ok(known.contains(&DISENCHANT)
                || known
                    .iter()
                    .any(|&id| data::ints(&model, id, "effect").contains(&EFFECT_DISENCHANT)))
        })?,
    )?;

    // `GetSpellLevelLearned(spellID)` -> `Spell.dbc`'s `baseLevel`; 0 for no spell and for a
    // spell with no level.
    t.set(
        "GetSpellLevelLearned",
        lua.create_function(|lua, spell_id: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(positive_id(&spell_id)
                .and_then(|id| data::int(&model, id, "baseLevel"))
                .unwrap_or(0))
        })?,
    )?;

    // `GetPlayerSpellsByAura(auraName)` -> the known spells with an effect applying that aura
    // code, ascending. Empty for 0 ("applies no aura") and for anything that is not a code.
    t.set(
        "GetPlayerSpellsByAura",
        lua.create_function(|lua, aura: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let out = lua.create_table()?;
            let Some(aura) = positive_id(&aura).map(i64::from) else {
                return Ok(out);
            };
            for id in known_spells(&model) {
                if data::ints(&model, id, "effectApplyAuraName").contains(&aura) {
                    out.raw_push(id)?;
                }
            }
            Ok(out)
        })?,
    )?;

    // `IsAutoAttackSpellBookItem(slot, bookType)`: whether a book slot holds the melee
    // auto-attack. 1.12's own `IsAttackAction` asks it of an **action bar slot**, so a book slot
    // has no stock test at all. By **id**, the one `C_Spell.IsAutoAttackSpell` tests, so the two
    // cannot disagree about what auto-attack is; the slot's *name* is not enough, since two
    // spells can share one.
    t.set(
        "IsAutoAttackSpellBookItem",
        lua.create_function(|lua, (slot, bank): (Value, Value)| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(data::slot(&model, &slot, &bank).is_some_and(|s| s.spell_id == data::ATTACK))
        })?,
    )?;

    // `IsRangedAutoAttackSpellBookItem(slot, bookType)`: the slot holds a spell that repeats on
    // the ranged timer — Auto Shot, or a wand's Shoot.
    t.set(
        "IsRangedAutoAttackSpellBookItem",
        lua.create_function(|lua, (slot, bank): (Value, Value)| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(data::slot(&model, &slot, &bank)
                .and_then(|s| spell_display(&model, s.spell_id))
                .is_some_and(|d| d.auto_repeat))
        })?,
    )?;

    Ok(t)
}

#[cfg(test)]
mod tests {
    use crate::script::{SpellBookState, SpellSlotView, SpellTabView, UiScript};

    /// `C_SpellBook.GetSkillLineRank(skillLineID)`: the stable-id way into a skill, where 1.12
    /// has only an index into the skills window that moves as lines are learnt and categories
    /// collapse — which is why pfQuest asks by id. Must agree with `GetSkillLineInfo` for the
    /// same line, bonuses and the mono override included.
    #[test]
    fn get_skill_line_rank_agrees_with_the_index_getter() {
        // `SkillEntry` has no `Default` on purpose — every column is server data — so the test
        // names all of them once here.
        let skill =
            |skill_id: u32, name: &str, value: u32, max: u32, perm_bonus: i32, mono: bool| {
                crate::script::SkillEntry {
                    skill_id,
                    name: name.to_string(),
                    value,
                    max,
                    mono,
                    temp_bonus: 0,
                    perm_bonus,
                    min_level: 0,
                    cost_index: 0,
                    category_id: 6,
                    category_name: String::new(),
                    category_order: 0,
                    description: String::new(),
                    abandonable: false,
                }
            };
        let mut s = UiScript::new().unwrap();
        assert!(
            s.eval::<bool>("return C_SpellBook.GetSkillLineRank(164) == nil")
                .unwrap(),
            "no skills fed yet"
        );

        let mut fishing = skill(356, "Fishing", 100, 150, 0, false);
        fishing.temp_bonus = 25;
        s.set_skills(crate::script::SkillsState {
            entries: vec![
                skill(164, "Blacksmithing", 210, 300, 5, false),
                skill(5, "Beast Mastery", 300, 300, 0, true),
                fishing,
            ],
        });

        // Three values. The permanent bonus folds into both ranks, as the index getter folds it;
        // the temporary one (a lure) is the third.
        assert_eq!(
            s.eval::<(i64, i64, i64, i64)>(
                "return select('#', C_SpellBook.GetSkillLineRank(164)), \
                        C_SpellBook.GetSkillLineRank(164)"
            )
            .unwrap(),
            (3, 215, 305, 0)
        );
        assert_eq!(
            s.eval::<(i64, i64, i64)>("return C_SpellBook.GetSkillLineRank(356)")
                .unwrap(),
            (100, 150, 25)
        );
        // A mono line reports max 1 whatever the server said — the same override.
        assert_eq!(
            s.eval::<(i64, i64, i64)>("return C_SpellBook.GetSkillLineRank(5)")
                .unwrap(),
            (1, 1, 0)
        );
        // A line the character has no row for is one nil, not 0: untrained and unknown differ.
        for call in [
            "C_SpellBook.GetSkillLineRank(999)",
            "C_SpellBook.GetSkillLineRank(0)",
            "C_SpellBook.GetSkillLineRank()",
            "C_SpellBook.GetSkillLineRank('164')",
        ] {
            assert_eq!(s.arity(call).unwrap(), 1, "{call}");
            assert!(s.eval::<bool>(&format!("return {call} == nil")).unwrap());
        }

        // The name is by line id too: the player's own row first, the host's table for a line
        // not learned, nil for an id no line owns.
        s.set_skill_line_name_probe(Box::new(|id| (id == 171).then(|| "Alchemy".to_string())));
        assert_eq!(
            s.eval::<(String, String, bool)>(
                "return C_SpellBook.GetSkillLineName(164), C_SpellBook.GetSkillLineName(171), \
                        C_SpellBook.GetSkillLineName(9999) == nil"
            )
            .unwrap(),
            ("Blacksmithing".to_string(), "Alchemy".to_string(), true)
        );
    }

    fn book() -> SpellBookState {
        SpellBookState {
            tabs: vec![
                SpellTabView {
                    name: "Fire".into(),
                    texture: None,
                    offset: 0,
                    num_spells: 1,
                },
                SpellTabView {
                    name: "Frost".into(),
                    texture: None,
                    offset: 1,
                    num_spells: 1,
                },
            ],
            slots: vec![
                SpellSlotView {
                    spell_id: 133,
                    name: "Fireball".into(),
                    texture: Some("Interface\\Icons\\Spell_Fire_FlameBolt".into()),
                    passive: false,
                    ..Default::default()
                },
                SpellSlotView {
                    spell_id: 168,
                    name: "Frost Armor".into(),
                    passive: false,
                    ..Default::default()
                },
            ],
        }
    }

    #[test]
    fn find_slot_by_id_then_item_info_and_skill_line_round_trip() {
        let mut s = UiScript::new().unwrap();
        s.set_spellbook(book());
        s.set_pet_book(crate::script::PetBookState {
            token: Some("PET".into()),
            slots: vec![SpellSlotView {
                spell_id: 17253,
                name: "Bite".into(),
                rank: Some("Rank 1".into()),
                ..Default::default()
            }],
        });

        assert_eq!(
            s.eval::<(i64, String)>("return C_SpellBook.FindSpellBookSlotByID(133)")
                .unwrap(),
            (1, "spell".to_string())
        );
        assert_eq!(
            s.eval::<(i64, String)>("return FindSpellBookSlotByID(17253)")
                .unwrap(),
            (1, "pet".to_string())
        );
        // Not in a book: nothing at all. The bare form alone raises on a non-number.
        assert_eq!(
            s.arity("C_SpellBook.FindSpellBookSlotByID(9999)").unwrap(),
            0
        );
        assert_eq!(
            s.arity("C_SpellBook.FindSpellBookSlotByID('x')").unwrap(),
            0
        );
        assert_eq!(s.arity("FindSpellBookSlotByID(9999)").unwrap(), 0);
        let error = s.run("FindSpellBookSlotByID('x')").unwrap_err().to_string();
        assert!(
            error.contains("Usage: FindSpellBookSlotByID(spellID)"),
            "{error}"
        );

        // The record's eight keys, the icon as a path.
        assert_eq!(
            s.eval::<(i64, i64, i64, String, String, String, bool, bool)>(
                r#"local i = C_SpellBook.GetSpellBookItemInfo(1, "spell")
                   return i.itemType, i.actionID, i.spellID, i.name, i.subName, i.iconID,
                          i.isPassive, i.isOffSpec"#
            )
            .unwrap(),
            (
                1,
                133,
                133,
                "Fireball".to_string(),
                String::new(),
                "Interface\\Icons\\Spell_Fire_FlameBolt".to_string(),
                false,
                false
            )
        );
        // The bank is the enum's number or the stock string; the pet's book is its own type.
        assert_eq!(
            s.eval::<(String, String, i64, String, i64)>(
                r#"local a = C_SpellBook.GetSpellBookItemInfo(1, Enum.SpellBookSpellBank.Player)
                   local b = C_SpellBook.GetSpellBookItemInfo(1, Enum.SpellBookSpellBank.Pet)
                   local c = C_SpellBook.GetSpellBookItemInfo(1, "pet")
                   return a.name, b.name, b.itemType, c.subName, Enum.SpellBookItemType.PetAction"#
            )
            .unwrap(),
            (
                "Fireball".to_string(),
                "Bite".to_string(),
                3,
                "Rank 1".to_string(),
                3
            )
        );
        assert!(s
            .eval::<bool>(
                r#"return C_SpellBook.GetSpellBookItemInfo(9, "spell") == nil
                      and C_SpellBook.GetSpellBookItemInfo(2, "pet") == nil
                      and C_SpellBook.GetSpellBookItemInfo() == nil"#
            )
            .unwrap());

        assert_eq!(
            s.eval::<i64>("return C_SpellBook.GetNumSpellBookSkillLines()")
                .unwrap(),
            2
        );
        assert_eq!(
            s.eval::<(String, i64, i64, bool, bool)>(
                "local t = C_SpellBook.GetSpellBookSkillLineInfo(2) \
                 return t.name, t.itemIndexOffset, t.numSpellBookItems, t.isGuild, t.shouldHide"
            )
            .unwrap(),
            ("Frost".to_string(), 1, 1, false, false)
        );
        assert!(s
            .eval::<bool>(
                "return C_SpellBook.GetSpellBookSkillLineInfo(3) == nil \
                    and C_SpellBook.GetSpellBookSkillLineInfo(0) == nil"
            )
            .unwrap());
        assert_eq!(
            s.eval::<i64>(r#"return C_SpellBook.GetSpellBookItemSkillLineIndex(2, "spell")"#)
                .unwrap(),
            2,
            "slot 2 (0-based 1) falls in Frost's offset=1..2 range"
        );
        // The pet's book has no tabs.
        assert!(s
            .eval::<bool>(
                r#"return C_SpellBook.GetSpellBookItemSkillLineIndex(1, "pet") == nil
                      and C_SpellBook.GetSpellBookItemSkillLineIndex(1, 1) == nil
                      and C_SpellBook.GetSpellBookItemSkillLineIndex(7, "spell") == nil"#
            )
            .unwrap());
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }

    #[test]
    fn the_line_of_a_spell_and_the_tab_of_a_line_join_through_the_hosts_tables() {
        let mut s = UiScript::new().unwrap();
        s.set_spellbook(book());
        s.set_spell_detail_probe(Box::new(|id, _| {
            (id == 133).then(|| crate::script::SpellDetail {
                cast_time_ms: 0,
                radius: 0.0,
                skill_line: Some((8, "Fire".into())),
            })
        }));
        s.set_skill_line_name_probe(Box::new(|id| match id {
            8 => Some("Fire".to_string()),
            6 => Some("Frost".to_string()),
            237 => Some("Arcane".to_string()),
            _ => None,
        }));
        assert_eq!(
            s.eval::<(String, i64)>("return C_SpellBook.GetSpellSkillLine(133)")
                .unwrap(),
            ("Fire".to_string(), 8)
        );
        assert_eq!(s.arity("C_SpellBook.GetSpellSkillLine(168)").unwrap(), 2);
        assert!(s
            .eval::<bool>(
                "local a, b = C_SpellBook.GetSpellSkillLine(168) return a == nil and b == nil"
            )
            .unwrap());
        assert_eq!(
            s.eval::<(i64, i64, bool)>(
                "return C_SpellBook.GetSkillLineIndexByID(8), \
                        C_SpellBook.GetSkillLineIndexByID(6), \
                        C_SpellBook.GetSkillLineIndexByID(237) == nil"
            )
            .unwrap(),
            (1, 2, true)
        );
    }

    #[test]
    fn the_data_predicates_read_the_row_the_book_and_the_talents() {
        use crate::script::RecValue;
        let mut s = UiScript::new().unwrap();
        let mut state = book();
        state.slots.push(SpellSlotView {
            spell_id: 6603,
            name: "Attack".into(),
            ..Default::default()
        });
        state.slots.push(SpellSlotView {
            spell_id: 11366,
            name: "Pyroblast".into(),
            rank: Some("Rank 2".into()),
            ..Default::default()
        });
        state.tabs[1].num_spells = 3;
        s.set_spellbook(state);
        s.set_spell_rec_probes(
            Box::new(|id, field| match (id, field) {
                (133, "baseLevel") => Some(RecValue::Int(1)),
                (168, "effectApplyAuraName") => Some(RecValue::Ints(vec![22, 0, 0])),
                (13262, "effect") => Some(RecValue::Ints(vec![99, 0, 0])),
                _ => None,
            }),
            Box::new(|_| None),
        );
        s.set_talents(crate::script::TalentUiState {
            talents: vec![vec![crate::script::TalentView {
                name: "Pyroblast".into(),
                rank_spells: vec![11366],
                max_rank: 1,
                ..Default::default()
            }]],
            ..Default::default()
        });

        assert_eq!(
            s.eval::<(i64, i64, i64)>(
                "return C_SpellBook.GetSpellLevelLearned(133), \
                        C_SpellBook.GetSpellLevelLearned(168), \
                        C_SpellBook.GetSpellLevelLearned('x')"
            )
            .unwrap(),
            (1, 0, 0)
        );
        assert_eq!(
            s.eval::<(i64, i64, i64, i64)>(
                "local a, none = C_SpellBook.GetPlayerSpellsByAura(22), \
                                 C_SpellBook.GetPlayerSpellsByAura(0) \
                 return table.getn(a), a[1], table.getn(none), \
                        table.getn(C_SpellBook.GetPlayerSpellsByAura())"
            )
            .unwrap(),
            (1, 168, 0, 0)
        );
        assert!(s
            .eval::<bool>(
                r#"return C_SpellBook.IsAutoAttackSpellBookItem(3, "spell") == true
                      and C_SpellBook.IsAutoAttackSpellBookItem(1, "spell") == false
                      and C_SpellBook.IsRangedAutoAttackSpellBookItem(3, "spell") == false
                      and C_SpellBook.IsClassTalentSpellBookItem(4, "spell") == true
                      and C_SpellBook.IsClassTalentSpellBookItem(1, "spell") == false
                      and C_SpellBook.IsClassTalentSpellBookItem(4, "pet") == false
                      and C_SpellBook.ContainsAnyDisenchantSpell() == false
                      and C_SpellBook.GetSpellBookItemCastCount(1, "spell") == 0
                      and C_SpellBook.GetSpellBookItemLossOfControlCooldownDuration(1, "spell") == 0
                      and C_SpellBook.GetSpellBookItemLossOfControlCooldownDuration(9, "spell") == nil
                      and C_SpellBook.GetSpellBookItemLossOfControlCooldownInfo(1, "spell").isActive == false
                      and C_SpellBook.GetSpellBookItemLossOfControlCooldownInfo(9, "spell") == nil"#
            )
            .unwrap());
        // Disenchant is known through the server's taught set even with no book button.
        s.set_player_req_state(crate::script::PlayerReqState {
            known_spells: [13262].into_iter().collect(),
            ..Default::default()
        });
        assert!(s
            .eval::<bool>("return C_SpellBook.ContainsAnyDisenchantSpell() == true")
            .unwrap());
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }
}
