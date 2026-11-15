//! ClassicAPI's additions to the trade-skill, craft and trainer windows.
//!
//! 1.12's windows answer a recipe's product (`GetTradeSkillItemLink`) and its reagents, never
//! the recipe itself. These add the recipe: its spell as a link, its tooltip description, a
//! craft row's spell id, and the item a profession trainer's row ends up making. Every index is
//! the window's own visible row index, resolved through the same row tables the stock getters
//! use, so a header row or a collapsed group answers as it does there.
//!
//! - `GetTradeSkillRecipeLink(index)`: an `enchant:` link, the hyperlink kind a recipe spell
//!   has in every client that links one.
//! - `GetTradeSkillDescription(index)`: the spell description with its values filled in, nil
//!   for the many recipes that have none.
//! - `GetCraftSpellID(index)`.
//! - `GetTrainerServiceItemLink(index)`: at a profession trainer, the item the taught recipe
//!   creates, from the item cache alone.
//! - `IsTradeSkillLinked()`, `IsCraftLinked()`: nil, nil. A window here is always the player's
//!   own; nothing opens one from another player's link.
//!
//! Left out: `GetTradeSkillListLink` and `GetCraftListLink`. A profession link carries the
//! owner's guid and a bitfield of known recipes that the realm must be able to answer for, and
//! no opcode here asks for or serves one.

use mlua::{Lua, MultiValue, Value};

use super::spell_data as data;
use crate::script::Model;

/// `Spell.dbc` effect ids: "create item" and "learn spell".
const EFFECT_CREATE_ITEM: i64 = 24;
const EFFECT_LEARN_SPELL: i64 = 36;
/// `SMSG_TRAINER_LIST`'s trainer type for a profession trainer.
const TRAINER_TRADESKILL: u32 = 2;

/// A row index argument, or the function's usage error for anything that is not a number.
fn row(v: &Value, usage: &str) -> mlua::Result<usize> {
    match v {
        Value::Integer(_) | Value::Number(_) => Ok(data::number(v)
            .filter(|n| *n >= 1.0 && *n < 65_536.0)
            .map_or(0, |n| n as usize)),
        _ => Err(mlua::Error::runtime(format!("Usage: {usage}"))),
    }
}

/// The first item a spell's "create item" effects make, 0 for a spell that makes none.
fn created_item(model: &Model, spell_id: u32) -> u32 {
    let effects = data::ints(model, spell_id, "effect");
    let items = data::ints(model, spell_id, "effectItemType");
    effects
        .iter()
        .zip(&items)
        .find(|&(&effect, &item)| effect == EFFECT_CREATE_ITEM && item > 0)
        .map_or(0, |(_, &item)| item as u32)
}

/// The item a trainer service's recipe makes: the service spell teaches a spell, and that spell
/// creates the item. A service spell that creates an item itself answers its own.
fn service_item(model: &Model, service_spell: u32) -> u32 {
    let effects = data::ints(model, service_spell, "effect");
    let taught = data::ints(model, service_spell, "effectTriggerSpell");
    effects
        .iter()
        .zip(&taught)
        .filter(|&(&effect, &spell)| effect == EFFECT_LEARN_SPELL && spell > 0)
        .map(|(_, &spell)| created_item(model, spell as u32))
        .find(|&item| item != 0)
        .unwrap_or_else(|| created_item(model, service_spell))
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();

    // `GetTradeSkillRecipeLink(index)` -> the recipe's spell link, nothing for a header or an
    // index outside the list. The text is `<profession>: <recipe>`, the recipe alone when the
    // window has no profession name.
    g.set(
        "GetTradeSkillRecipeLink",
        lua.create_function(|lua, index: Value| {
            let index = row(&index, "GetTradeSkillRecipeLink(index)")?;
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(recipe) = crate::script::tradeskill::recipe_at(&model, index) else {
                return Ok(MultiValue::new());
            };
            let line = model
                .trade_skill
                .as_ref()
                .map_or("", |t| t.line_name.as_str());
            let text = if line.is_empty() {
                recipe.name.clone()
            } else {
                format!("{line}: {}", recipe.name)
            };
            let link = format!("|cffffd000|Henchant:{}|h[{text}]|h|r", recipe.spell_id);
            Ok(MultiValue::from_iter([Value::String(
                lua.create_string(link)?,
            )]))
        })?,
    )?;

    // `GetTradeSkillDescription(index)` -> the recipe spell's description, or nil.
    g.set(
        "GetTradeSkillDescription",
        lua.create_function(|lua, index: Value| {
            let index = row(&index, "GetTradeSkillDescription(index)")?;
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(crate::script::tradeskill::recipe_at(&model, index)
                .and_then(|r| super::spell_ext::description(lua, &model, r.spell_id)))
        })?,
    )?;

    // `GetCraftSpellID(craftIndex)` -> the row's spell id, nothing outside the list.
    g.set(
        "GetCraftSpellID",
        lua.create_function(|lua, index: Value| {
            let index = row(&index, "GetCraftSpellID(craftIndex)")?;
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(match crate::script::craft::recipe(&model, index) {
                Some(r) => MultiValue::from_iter([Value::Integer(i64::from(r.spell_id))]),
                None => MultiValue::new(),
            })
        })?,
    )?;

    // `GetTrainerServiceItemLink(index)` -> the link of the item the row's recipe makes, or nil:
    // for any trainer but a profession one, a header, a recipe that makes no item, and an item
    // the cache does not hold. Reads the cache only.
    g.set(
        "GetTrainerServiceItemLink",
        lua.create_function(|lua, index: Value| {
            let Some(index) = data::number(&index)
                .filter(|n| *n >= 1.0 && *n < 65_536.0)
                .map(|n| n as usize)
            else {
                return Ok(None);
            };
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            if model
                .trainer
                .as_ref()
                .is_none_or(|t| t.trainer_type != TRAINER_TRADESKILL)
            {
                return Ok(None);
            }
            let Some(service) = crate::script::trainer::service(&model, index) else {
                return Ok(None);
            };
            let item = service_item(&model, service.spell_id);
            Ok(model
                .item_templates
                .get(&item)
                .map(|t| crate::script::item_stats::item_link(item, &t.name, t.quality)))
        })?,
    )?;

    for name in ["IsTradeSkillLinked", "IsCraftLinked"] {
        g.set(
            name,
            lua.create_function(|_, ()| Ok((Value::Nil, Value::Nil)))?,
        )?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::script::{
        CraftRecipe, CraftState, CraftTooltip, ItemTemplateView, RecValue, TradeSkillDifficulty,
        TradeSkillRecipe, TradeSkillState, TrainerService, TrainerState, UiScript,
    };

    fn recipe(spell_id: u32, name: &str) -> TradeSkillRecipe {
        TradeSkillRecipe {
            group: Some((4, 1, "Cloth".into())),
            spell_id,
            name: name.into(),
            difficulty: TradeSkillDifficulty::Optimal,
            num_available: 0,
            icon: None,
            min_made: 1,
            max_made: 1,
            cooldown_secs: None,
            product_item: 0,
            product_inv_type: 0,
            product_item_level: 0,
            reagents: vec![],
            tools: vec![],
        }
    }

    /// Tailoring with one group: row 1 its header, row 2 the recipe.
    fn tailoring(line_name: &str) -> UiScript {
        let mut s = UiScript::new().unwrap();
        s.set_trade_skill(Some(TradeSkillState {
            line: 197,
            line_name: line_name.into(),
            rank: 57,
            max_rank: 75,
            recipes: vec![recipe(2963, "Bolt of Linen Cloth")],
            repeat_count: 0,
        }));
        s
    }

    #[test]
    fn a_recipe_links_as_its_spell_under_the_professions_name() {
        let s = tailoring("Tailoring");
        assert_eq!(
            s.eval::<String>("return GetTradeSkillRecipeLink(2)")
                .unwrap(),
            "|cffffd000|Henchant:2963|h[Tailoring: Bolt of Linen Cloth]|h|r"
        );
        assert_eq!(
            tailoring("")
                .eval::<String>("return GetTradeSkillRecipeLink(2)")
                .unwrap(),
            "|cffffd000|Henchant:2963|h[Bolt of Linen Cloth]|h|r"
        );
        // A header and a row past the end answer nothing at all.
        assert_eq!(
            s.eval::<(i64, i64, i64)>(
                "return select('#', GetTradeSkillRecipeLink(1)), \
                        select('#', GetTradeSkillRecipeLink(3)), \
                        select('#', GetTradeSkillRecipeLink(0))"
            )
            .unwrap(),
            (0, 0, 0)
        );
    }

    #[test]
    fn the_index_getters_raise_their_usage_on_a_non_number() {
        let s = tailoring("Tailoring");
        for (call, usage) in [
            (
                "GetTradeSkillRecipeLink('x')",
                "Usage: GetTradeSkillRecipeLink(index)",
            ),
            (
                "GetTradeSkillDescription()",
                "Usage: GetTradeSkillDescription(index)",
            ),
            ("GetCraftSpellID({})", "Usage: GetCraftSpellID(craftIndex)"),
        ] {
            let err = s.run(call).unwrap_err().to_string();
            assert!(err.contains(usage), "{call}: {err}");
        }
    }

    #[test]
    fn the_description_is_the_spells_own_and_nil_where_it_has_none() {
        let mut s = tailoring("Tailoring");
        // No host: nothing can describe the spell.
        assert_eq!(
            s.eval::<(i64, bool)>(
                "return select('#', GetTradeSkillDescription(2)), \
                        GetTradeSkillDescription(2) == nil"
            )
            .unwrap(),
            (1, true)
        );
        s.set_spell_description_probe(Box::new(|id, _| {
            (id == 2963).then(|| "Weaves a bolt.".to_string())
        }));
        assert_eq!(
            s.eval::<(String, bool, bool)>(
                "return GetTradeSkillDescription(2), GetTradeSkillDescription(1) == nil, \
                        GetTradeSkillDescription(9) == nil"
            )
            .unwrap(),
            ("Weaves a bolt.".to_string(), true, true)
        );
    }

    #[test]
    fn a_craft_row_answers_its_spell_and_nothing_past_the_list() {
        let mut s = UiScript::new().unwrap();
        s.set_craft(Some(CraftState {
            name: "Enchanting".into(),
            rank: 1,
            max_rank: 75,
            craft_type: 3,
            recipes: vec![CraftRecipe {
                spell_id: 7418,
                tooltip: CraftTooltip::Spell(7418),
                name: "Enchant Bracer - Minor Health".into(),
                sub_name: String::new(),
                difficulty: TradeSkillDifficulty::Optimal.into(),
                num_available: 0,
                icon: None,
                description: None,
                needs_item_target: true,
                reagents: vec![],
                tools: vec![],
                spell_level: 0,
                ..Default::default()
            }],
        }));
        assert_eq!(
            s.eval::<(i64, i64, i64)>(
                "return GetCraftSpellID(1), select('#', GetCraftSpellID(2)), \
                        select('#', GetCraftSpellID(0))"
            )
            .unwrap(),
            (7418, 0, 0)
        );
    }

    #[test]
    fn nothing_is_ever_a_linked_window() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<(i64, bool, i64, bool)>(
                "local a, b = IsTradeSkillLinked() local c, d = IsCraftLinked() \
                 return select('#', IsTradeSkillLinked()), a == nil and b == nil, \
                        select('#', IsCraftLinked()), c == nil and d == nil"
            )
            .unwrap(),
            (2, true, 2, true)
        );
    }

    /// A trainer of `trainer_type` selling one service: spell 3916 teaches 3915, which makes
    /// item 4344.
    fn trainer(trainer_type: u32) -> UiScript {
        let mut s = UiScript::new().unwrap();
        s.set_spell_rec_probes(
            Box::new(|id, field| {
                let ints = |v: [i64; 3]| Some(RecValue::Ints(v.to_vec()));
                match (id, field) {
                    (3916, "effect") => ints([36, 0, 0]),
                    (3916, "effectTriggerSpell") => ints([3915, 0, 0]),
                    (3915, "effect") => ints([24, 0, 0]),
                    (3915, "effectItemType") => ints([4344, 0, 0]),
                    _ => None,
                }
            }),
            Box::new(|_| None),
        );
        s.set_trainer(Some(TrainerState {
            services: vec![TrainerService {
                spell_id: 3916,
                name: Some("Brown Linen Shirt".into()),
                is_trade_skill: true,
                group_key: 1,
                ..Default::default()
            }],
            trainer_type,
            ..Default::default()
        }));
        s
    }

    #[test]
    fn a_profession_trainers_row_links_the_item_its_recipe_makes() {
        let mut s = trainer(2);
        let row: i64 = s
            .eval(
                "for i = 1, GetNumTrainerServices() do \
                   local _, _, kind = GetTrainerServiceInfo(i) \
                   if kind ~= 'header' then return i end \
                 end return 0",
            )
            .unwrap();
        assert!(row > 0);
        // Not in the item cache: nil, and no load is asked for.
        assert!(s
            .eval::<bool>(&format!("return GetTrainerServiceItemLink({row}) == nil"))
            .unwrap());
        s.set_item_template(
            4344,
            ItemTemplateView {
                name: "Brown Linen Shirt".into(),
                quality: 1,
                ..Default::default()
            },
        );
        assert_eq!(
            s.eval::<String>(&format!("return GetTrainerServiceItemLink({row})"))
                .unwrap(),
            "|cffffffff|Hitem:4344:0:0:0|h[Brown Linen Shirt]|h|r"
        );
        assert_eq!(
            s.eval::<(bool, bool, bool)>(
                "return GetTrainerServiceItemLink(99) == nil, \
                        GetTrainerServiceItemLink('x') == nil, GetTrainerServiceItemLink() == nil"
            )
            .unwrap(),
            (true, true, true)
        );
    }

    #[test]
    fn a_class_trainer_gives_no_item_link() {
        let mut s = trainer(0);
        s.set_item_template(
            4344,
            ItemTemplateView {
                name: "Brown Linen Shirt".into(),
                quality: 1,
                ..Default::default()
            },
        );
        assert!(s
            .eval::<bool>(
                "for i = 1, GetNumTrainerServices() do \
                   if GetTrainerServiceItemLink(i) ~= nil then return false end \
                 end return true"
            )
            .unwrap());
    }
}
