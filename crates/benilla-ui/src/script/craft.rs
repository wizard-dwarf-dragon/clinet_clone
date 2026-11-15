//! The craft bindings the stock `Blizzard_CraftUI` window calls, over the recipe snapshot the app
//! pushes ([`UiScript::set_craft`]); `DoCraft` and `CloseCraft` queue intents the app drains. The
//! window has one action button, `DoCraft(GetCraftSelectionIndex())` (`Blizzard_CraftUI.xml:667`),
//! and no Create All, so a craft intent is a bare spell id.
//!
//! The engine owns the row array (`0x4f60c0`): the recipes in the list's order, then a header row
//! per group once there are two, sorted by the craft type's comparator; every Lua index is 1-based
//! into that whole array, the displayed rows first ([`recipe`]). A group is the skill line of the
//! recipe's `SkillLineAbility` row, 0 with none. Stock Enchanting is one group and draws flat; the
//! realm's own type-3 spells (Dreamsteel on Mining, Dreamthread on Tailoring, Dreamhide on
//! Leatherworking, and the fishing lures with no row) make more. Ported from the benilla-twow
//! fork's transcription, checked against `0x4f67a0`.

use mlua::{Lua, MultiValue, Value};

use super::binding_abi::{self, number_arg};
use super::item_stats::item_link;
use super::Model;

/// One reagent a recipe consumes (`GetCraftReagentInfo`); name and icon are `None` until the item
/// template answer lands.
#[derive(Clone, Debug, PartialEq)]
pub struct CraftReagent {
    /// The item entry `GameTooltip:SetCraftItem` resolves through.
    pub item: u32,
    pub name: Option<String>,
    pub icon: Option<String>,
    pub need: u32,
    pub have: u32,
}

/// What `GameTooltip:SetCraftSpell` (`0x533e90`) describes for a row, resolved by the app from the
/// recipe's own `Effect[i]`: 24 `CREATE_ITEM` picks the item, 36 `LEARN_SPELL` the taught spell.
/// Unlike the trainer's, it never tests 57 (`LEARN_PET_SPELL`), sets no altCaster and never checks
/// that the target resolves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CraftTooltip {
    /// The item builder (`0x52b650`) on the matched `CREATE_ITEM` slot's `EffectItemType`.
    Item(u32),
    /// The spell builder (`0x52e610`) on the matched `LEARN_SPELL` slot's `EffectTriggerSpell`, or
    /// on the recipe itself when no slot matches, as for every enchant.
    Spell(u32),
}

impl Default for CraftTooltip {
    fn default() -> Self {
        CraftTooltip::Spell(0)
    }
}

/// A craft row's difficulty bucket (`[+0xc]`), the word `GetCraftInfo` pushes from the table at
/// `0x807e00`: 0 none, 1 optimal, 2 medium, 3 easy, 4 trivial, 5 used. The stock window colours
/// `none` green and `used` grey (`Blizzard_CraftUI.lua:11-13`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CraftDifficulty {
    /// No ability row, or one with a trivial high of 0 (`0x4f61ea`): every Beast Training row
    /// the pet has yet to learn.
    #[default]
    None,
    Optimal,
    Medium,
    Easy,
    Trivial,
    /// A bucket-0 row whose learn effect names a spell already known (`0x4f6360`, `0x4f63cc`).
    Used,
}

impl CraftDifficulty {
    /// The word at `0x807e00 + 32 * bucket` (`0x4f6fbc`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Optimal => "optimal",
            Self::Medium => "medium",
            Self::Easy => "easy",
            Self::Trivial => "trivial",
            Self::Used => "used",
        }
    }

    /// The bucket the comparators order by, ascending (`0x4f68ac`).
    fn bucket(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Optimal => 1,
            Self::Medium => 2,
            Self::Easy => 3,
            Self::Trivial => 4,
            Self::Used => 5,
        }
    }
}

impl From<super::TradeSkillDifficulty> for CraftDifficulty {
    fn from(d: super::TradeSkillDifficulty) -> Self {
        match d {
            super::TradeSkillDifficulty::Optimal => Self::Optimal,
            super::TradeSkillDifficulty::Medium => Self::Medium,
            super::TradeSkillDifficulty::Easy => Self::Easy,
            super::TradeSkillDifficulty::Trivial => Self::Trivial,
        }
    }
}

/// One recipe row: a known `SPELL_ATTR_IS_TRADESKILL` spell, resolved by the app.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CraftRecipe {
    /// What `DoCraft` queues for `CMSG_CAST_SPELL`.
    pub spell_id: u32,
    pub name: String,
    /// The rank subtext (`craftSubSpellName`), usually empty for an enchant; the stock window
    /// paints it in parentheses when set (`Blizzard_CraftUI.lua:217-221`).
    pub sub_name: String,
    /// `GetCraftInfo`'s `craftType`, the row's bucket.
    pub difficulty: CraftDifficulty,
    /// `numAvailable`: the least `floor(have / need)` over the reagents.
    pub num_available: u32,
    pub icon: Option<String>,
    /// `GetCraftDescription`, `$`-tokens substituted by the app; `None` paints a blank line
    /// (`Blizzard_CraftUI.lua:316`).
    pub description: Option<String>,
    /// An `ENCHANT_ITEM` effect (`TARGET_FLAG_ITEM`, `TARGET_FLAG_TRADE_ITEM`): `DoCraft` then arms
    /// an app-side item pick. No Lua getter reads it.
    pub needs_item_target: bool,
    pub reagents: Vec<CraftReagent>,
    /// The Requirements line's `(tool name, have)` pairs (`GetCraftSpellFocus`).
    pub tools: Vec<(String, bool)>,
    pub tooltip: CraftTooltip,
    /// `Spell.dbc` `spellLevel` (`+0x74`), the Beast Training comparator's rank key.
    pub spell_level: u32,
    /// The recipe's group key (row `+0x04`): the skill line of the spell's ability (`0x4f61b1`),
    /// 0 with none (`0x4f61b6`).
    pub group: u32,
    /// The name of [`Self::group`], for `GetCraftSkillLine` and the header row; `None` when
    /// `SkillLine.dbc` has no such row.
    pub skill_line: Option<String>,
    /// `GetCraftInfo`'s sixth value, the training-point cost (`0x4f7078`): the pet's ability row's
    /// `reqtrainpoints` for the spell a pet-learn effect teaches.
    pub training_point_cost: u32,
    /// `GetCraftInfo`'s seventh value, the pet level the learned spell needs (`0x4f7088`).
    pub required_level: i32,
}

/// The open craft window, pushed whole by the app.
#[derive(Clone, Debug, PartialEq)]
pub struct CraftState {
    /// The title `GetCraftName` answers, also `GetCraftDisplaySkillLine`'s name.
    pub name: String,
    pub rank: u32,
    pub max_rank: u32,
    /// The opener spell's `EffectMiscValue[0]`, stored at `ds:0xbdcfb8`: 1 Beast Training, 3
    /// Enchanting. It picks the row comparator (`0x4f6765`).
    pub craft_type: u32,
    /// In any order; [`UiScript::set_craft`] sorts them.
    pub recipes: Vec<CraftRecipe>,
}

/// Beast Training's craft type, the `EffectMiscValue[0]` of spell 5149.
const CRAFT_TYPE_BEAST_TRAINING: u32 = 1;

/// One row of the array (`0xbdcf78`): a header (spell id -1, `0x4f65c5`) keyed by its group, or
/// a recipe's position in [`CraftState::recipes`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Row {
    Header { group: u32 },
    Recipe(usize),
}

/// One header of the array (`0xbdcf88`): its group key, the group's name, its member count
/// (`+4`) and whether it is collapsed (`+8`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Header {
    group: u32,
    name: Option<String>,
    members: u32,
    collapsed: bool,
}

/// `0x4f6ac0`: the same key ties; a key with no `SkillLine.dbc` row ties (`0x4f6b03`); else the
/// names, case-blind (`0x64a4c0`).
fn header_order(a: &Header, b: &Header) -> i32 {
    if a.group == b.group {
        return 0;
    }
    match (&a.name, &b.name) {
        (Some(x), Some(y)) => crate::crt::str_cmp_i(x, y),
        _ => 0,
    }
}

/// The row comparators, `0x4f6920` at Beast Training and `0x4f67a0` at every other type
/// (`0x4f6765`). With headers, each recipe takes its group's position in the header array and is
/// shown unless the group is collapsed; a header always shows. Shown rows come first, then by
/// position; then a header ahead of a recipe, and two headers answer 1 (`0x4f68e9`); then the
/// difficulty bucket ascending (`0x4f68ac`), the names case-blind (`0x64a4c0`) and, at Beast
/// Training, `spellLevel` ascending.
///
/// Deviation: a header row takes its group's position here. The reference's scan skips header
/// rows (`0x4f67fd`, `0x4f6818`: spell id -1 fails the `jl`), so every header keeps position 0 and
/// sorts above all recipes but the first group's. Its own stock window cannot draw that: with row 1
/// a header, `CraftFrame_OnEvent` selects row 2 (`Blizzard_CraftUI.lua:153-158`), another header,
/// whose toggle fires `CRAFT_UPDATE` inline, which selects row 2 again until the C stack
/// overflows. No two-group list ever drew in 1.12; the realm's Dreamsteel and fishing lures make
/// one, so each header sits with its own group instead, as the trade skill list's do.
///
/// Deviation: a last `spell_id` key breaks the remaining ties (Charge's six ranks all have
/// `spellLevel` 0), where the reference leaves them to its qsort over the learn order, which the
/// app does not keep; ascending id is ascending rank in every 1.12 pet-ability family.
fn row_order(a: &Row, b: &Row, headers: &[Header], c: &CraftState) -> i32 {
    let place = |r: &Row| {
        let (group, header) = match *r {
            Row::Header { group } => (group, true),
            Row::Recipe(i) => (c.recipes[i].group, false),
        };
        headers
            .iter()
            .position(|h| h.group == group)
            .map_or((0, true), |p| (p, header || !headers[p].collapsed))
    };
    if !headers.is_empty() {
        let ((pa, va), (pb, vb)) = (place(a), place(b));
        match (va, vb) {
            (false, false) => return 0,
            (false, true) => return 1,
            (true, false) => return -1,
            _ if pa != pb => return if pb < pa { 1 } else { -1 },
            _ => {}
        }
    }
    let (ra, rb) = match (*a, *b) {
        (Row::Header { .. }, Row::Header { .. }) => return 1,
        (Row::Header { .. }, _) => return -1,
        (_, Row::Header { .. }) => return 1,
        (Row::Recipe(x), Row::Recipe(y)) => (&c.recipes[x], &c.recipes[y]),
    };
    let (ba, bb) = (ra.difficulty.bucket(), rb.difficulty.bucket());
    if ba != bb {
        return if ba > bb { 1 } else { -1 };
    }
    let by_name = crate::crt::str_cmp_i(&ra.name, &rb.name);
    if by_name != 0 {
        return by_name;
    }
    let by_level = if c.craft_type == CRAFT_TYPE_BEAST_TRAINING {
        ra.spell_level.cmp(&rb.spell_level)
    } else {
        std::cmp::Ordering::Equal
    };
    match by_level.then_with(|| ra.spell_id.cmp(&rb.spell_id)) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}

/// The build `0x4f60c0` past its open check: the rows refilled with the recipes in the list's
/// order, one header per group in the order the recipes first name it (`0x4f6404`-`0x4f64cb`),
/// a header row each (`0x4f65ba`-`0x4f65f9`), a single header dropped (`0x4f65fb`), then the
/// recount and sorts.
fn build(model: &mut Model) {
    let Some(c) = model.craft.as_ref() else {
        clear(model);
        return;
    };
    let mut headers: Vec<Header> = Vec::new();
    for r in &c.recipes {
        if headers.iter().all(|h| h.group != r.group) {
            headers.push(Header {
                group: r.group,
                name: r.skill_line.clone(),
                members: 0,
                collapsed: false,
            });
        }
    }
    if headers.len() == 1 {
        headers.clear();
    }
    let mut rows: Vec<Row> = (0..c.recipes.len()).map(Row::Recipe).collect();
    rows.extend(headers.iter().map(|h| Row::Header { group: h.group }));
    model.craft_rows = rows;
    model.craft_headers = headers;
    recount(model);
}

/// The counts a build zeroes ahead of its open and player checks (`0x4f60d1`-`0x4f60e3`).
fn clear(model: &mut Model) {
    model.craft_rows.clear();
    model.craft_headers.clear();
    model.craft_visible = 0;
}

/// `0x4f6630`: each header's collapse word from its bit by its position as the array stands
/// (`0x4f6650`-`0x4f666d`) and its member count; the displayed count less each row whose group
/// is empty and each recipe of a collapsed group (`0x4f66e1`-`0x4f673a`, a group not found
/// reading header 0); then the CRT `qsort` of the headers (`0x4f6756`) and of the rows
/// (`0x4f6785`) as the last sort left them.
fn recount(model: &mut Model) {
    let Some(c) = model.craft.as_ref() else {
        clear(model);
        return;
    };
    let mask = model.craft_fold_mask;
    let mut headers = std::mem::take(&mut model.craft_headers);
    for (j, h) in headers.iter_mut().enumerate() {
        h.collapsed = mask & (1u32 << (j & 31)) == 0;
        h.members = 0;
    }
    let group = |r: &Row| match *r {
        Row::Header { group } => group,
        Row::Recipe(i) => c.recipes[i].group,
    };
    for r in &model.craft_rows {
        if let Row::Recipe(_) = r {
            for h in headers.iter_mut().filter(|h| h.group == group(r)) {
                h.members += 1;
            }
        }
    }
    let mut visible = model.craft_rows.len();
    if !headers.is_empty() {
        for r in &model.craft_rows {
            let h = headers
                .iter()
                .find(|h| h.group == group(r))
                .unwrap_or(&headers[0]);
            if h.members == 0 || (matches!(r, Row::Recipe(_)) && h.collapsed) {
                visible -= 1;
            }
        }
    }
    crate::crt::qsort(&mut headers, header_order);
    let mut rows = std::mem::take(&mut model.craft_rows);
    crate::crt::qsort(&mut rows, |a, b| row_order(a, b, &headers, c));
    model.craft_rows = rows;
    model.craft_headers = headers;
    model.craft_visible = visible;
}

/// `0x4f6b30`: a header row's position in the header array, `None` for a recipe row or an index
/// past the rows.
fn header_position(model: &Model, row: usize) -> Option<usize> {
    match model.craft_rows.get(row)? {
        Row::Header { group } => model.craft_headers.iter().position(|h| h.group == *group),
        Row::Recipe(_) => None,
    }
}

impl super::UiScript {
    /// Push the open craft window's snapshot, or clear it with `None`. A push builds the rows
    /// (`0x4f60c0`) from the recipes in the pushed order; an open (from none, or of another
    /// type) clears the selection and expands every group, as `ToggleCraftWindow` does
    /// (`0x4f601c`-`0x4f6036`). The selection is a spell id, so it rides a re-push.
    pub fn set_craft(&mut self, state: Option<CraftState>) {
        let mut model = self.model_mut();
        match state {
            None => {
                model.craft_selection = 0;
                model.craft = None;
                clear(&mut model);
            }
            Some(s) => {
                let opening = model
                    .craft
                    .as_ref()
                    .is_none_or(|c| c.craft_type != s.craft_type);
                if opening {
                    model.craft_selection = 0;
                    model.craft_fold_mask = u32::MAX;
                }
                model.craft = Some(s);
                build(&mut model);
            }
        }
    }

    /// Drain the spell ids `DoCraft` queued, one per call, with no count.
    pub fn take_craft_dos(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.model_mut().craft_dos)
    }

    /// Whether `CloseCraft` was called since the last drain; the close sends no packet.
    pub fn take_craft_close(&mut self) -> bool {
        std::mem::take(&mut self.model_mut().craft_close)
    }
}

/// The recipe at a 1-based index into the whole row array; `None` on a header, whose spell id -1
/// finds no record, or past the rows.
pub(in crate::script) fn recipe(model: &Model, index: usize) -> Option<&CraftRecipe> {
    match model.craft_rows.get(index.checked_sub(1)?)? {
        Row::Recipe(i) => model.craft.as_ref()?.recipes.get(*i),
        Row::Header { .. } => None,
    }
}

/// The row's group name (`+4`): a recipe's line, or its header's.
fn row_line(model: &Model, row: usize) -> Option<&String> {
    match model.craft_rows.get(row)? {
        Row::Recipe(i) => model.craft.as_ref()?.recipes.get(*i)?.skill_line.as_ref(),
        Row::Header { group } => model
            .craft_headers
            .iter()
            .find(|h| h.group == *group)?
            .name
            .as_ref(),
    }
}

fn opt_str(lua: &Lua, s: Option<&String>) -> mlua::Result<Value> {
    Ok(match s {
        Some(s) => Value::String(lua.create_string(s)?),
        None => Value::Nil,
    })
}

/// Register the craft globals.
pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();

    // GetCraftName() → the title, or "UNKNOWN" when closed (the reference's closed answer is
    // untraced); the stock window sets its title unconditionally (`Blizzard_CraftUI.lua:101`).
    g.set(
        "GetCraftName",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let name = model
                .craft
                .as_ref()
                .map_or_else(|| "UNKNOWN".to_string(), |c| c.name.clone());
            Ok(Value::String(lua.create_string(&name)?))
        })?,
    )?;

    // GetCraftDisplaySkillLine() → name, rank, maxRank; the name is nil when closed, which hides
    // the rank bar (`Blizzard_CraftUI.lua:108-109`).
    g.set(
        "GetCraftDisplaySkillLine",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let (name, rank, max_rank) = match &model.craft {
                Some(c) => (Some(c.name.clone()), c.rank, c.max_rank),
                None => (None, 0, 0),
            };
            Ok(MultiValue::from_vec(vec![
                opt_str(lua, name.as_ref())?,
                Value::Integer(i64::from(rank)),
                Value::Integer(i64::from(max_rank)),
            ]))
        })?,
    )?;

    // GetNumCrafts() (`0x4f6e70`): the displayed count (`0xbdcfc8`), headers included.
    g.set(
        "GetNumCrafts",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(model.craft_visible as i64)
        })?,
    )?;

    // GetCraftSkillLine(index) (`0x4f7210`): the name of the skill line in the row's group field
    // (`+0x04`), a header row's included, nil for a row outside the list or a line
    // `SkillLine.dbc` lacks.
    g.set(
        "GetCraftSkillLine",
        lua.create_function(|lua, index: Value| {
            let row = number_arg(lua, index, "Usage: GetCraftSkillLine(index)")?.wrapping_sub(1);
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let line = usize::try_from(row).ok().and_then(|r| row_line(&model, r));
            opt_str(lua, line)
        })?,
    )?;

    // GetCraftItemLink(index) (`0x4f72a0`): a non-number raises its usage. The reference keys on
    // the spell's `castUI`: 3, Enchanting's craft type, for which the type stands in here, answers
    // `|cffffffff|Henchant:<spell id>|h[<spell name>]|h|r` and cannot miss, even for the twenty
    // recipes that create an item; any other type scans for a `CREATE_ITEM` effect no shipped row
    // has, so Beast Training answers zero values.
    g.set(
        "GetCraftItemLink",
        lua.create_function(|lua, index: Value| {
            let index = number_arg(lua, index, "Usage: GetCraftItemLink(index)")?;
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let link = usize::try_from(index)
                .ok()
                .and_then(|i| recipe(&model, i))
                .filter(|_| model.craft.as_ref().is_some_and(|c| c.craft_type == 3))
                .map(|r| format!("|cffffffff|Henchant:{}|h[{}]|h|r", r.spell_id, r.name));
            Ok(match link {
                Some(l) => MultiValue::from_vec(vec![Value::String(lua.create_string(&l)?)]),
                None => MultiValue::new(),
            })
        })?,
    )?;

    // GetCraftReagentItemLink(index, reagentIndex) (`0x4f7730`): both arguments number-gated,
    // `reagentIndex` counting the non-empty slots from 1; always one value, the item link or nil.
    g.set(
        "GetCraftReagentItemLink",
        lua.create_function(|lua, (index, reagent): (Value, Value)| {
            let usage = "Usage: GetCraftReagentItemLink(index, reagentIndex)";
            let index = number_arg(lua, index, usage)?;
            let reagent = number_arg(lua, reagent, usage)?;
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let link = usize::try_from(index)
                .ok()
                .and_then(|i| recipe(&model, i))
                .zip(usize::try_from(reagent).ok().and_then(|r| r.checked_sub(1)))
                .and_then(|(r, ri)| r.reagents.get(ri))
                .and_then(|re| {
                    model
                        .item_templates
                        .get(&re.item)
                        .map(|t| item_link(re.item, &t.name, t.quality))
                });
            Ok(match link {
                Some(l) => Value::String(lua.create_string(&l)?),
                None => Value::Nil,
            })
        })?,
    )?;

    // GetCraftInfo(index) → craftName, craftSubSpellName, craftType, numAvailable, isExpanded,
    // trainingPointCost, requiredLevel (`Blizzard_CraftUI.lua:168`). A header row answers its
    // line's name, nil, `header`, 0, 1 while its mask bit by its place in the sorted header array
    // is set or nil while clear (`0x4f6f4f` → `0x4f6b80`), then 0, 0; a recipe's `isExpanded` is
    // nil. A miss, a header with no `SkillLine.dbc` row included, is nil, nil, nil, 0, nil, 0, 0
    // (`0x4f70a4`).
    g.set(
        "GetCraftInfo",
        lua.create_function(|lua, index: usize| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let header = index.checked_sub(1).and_then(|row| {
                header_position(&model, row).and_then(|p| {
                    let collapsed = model.craft_fold_mask & (1u32 << (p & 31)) == 0;
                    model.craft_headers[p].name.clone().map(|n| (n, collapsed))
                })
            });
            if let Some((name, collapsed)) = header {
                return Ok(MultiValue::from_vec(vec![
                    Value::String(lua.create_string(&name)?),
                    Value::Nil,
                    Value::String(lua.create_string("header")?),
                    Value::Integer(0),
                    if collapsed {
                        Value::Nil
                    } else {
                        Value::Integer(1)
                    },
                    Value::Integer(0),
                    Value::Integer(0),
                ]));
            }
            let Some(r) = recipe(&model, index) else {
                return Ok(MultiValue::from_vec(vec![
                    Value::Nil,
                    Value::Nil,
                    Value::Nil,
                    Value::Integer(0),
                    Value::Nil,
                    Value::Integer(0),
                    Value::Integer(0),
                ]));
            };
            Ok(MultiValue::from_vec(vec![
                Value::String(lua.create_string(&r.name)?),
                Value::String(lua.create_string(&r.sub_name)?),
                Value::String(lua.create_string(r.difficulty.as_str())?),
                Value::Integer(i64::from(r.num_available)),
                Value::Nil,
                Value::Integer(i64::from(r.training_point_cost)),
                Value::Integer(i64::from(r.required_level)),
            ]))
        })?,
    )?;

    // GetCraftIcon(index) → the icon path, nil while in flight or past the end.
    g.set(
        "GetCraftIcon",
        lua.create_function(|lua, index: usize| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            opt_str(lua, recipe(&model, index).and_then(|r| r.icon.as_ref()))
        })?,
    )?;

    // GetCraftDescription(index) → the description or nil, which the stock window tests before
    // painting (`Blizzard_CraftUI.lua:312`).
    g.set(
        "GetCraftDescription",
        lua.create_function(|lua, index: usize| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            opt_str(
                lua,
                recipe(&model, index).and_then(|r| r.description.as_ref()),
            )
        })?,
    )?;

    // GetCraftNumReagents(index) → the reagent count, 0 past the end or when closed.
    g.set(
        "GetCraftNumReagents",
        lua.create_function(|lua, index: usize| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(recipe(&model, index).map_or(0, |r| r.reagents.len()) as i64)
        })?,
    )?;

    // GetCraftReagentInfo(index, reagentIndex) → name, icon, need, have; one nil past the end.
    g.set(
        "GetCraftReagentInfo",
        lua.create_function(|lua, (index, reagent_index): (usize, usize)| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(reagent) = recipe(&model, index)
                .and_then(|r| reagent_index.checked_sub(1).and_then(|n| r.reagents.get(n)))
            else {
                return Ok(MultiValue::from_vec(vec![Value::Nil]));
            };
            Ok(MultiValue::from_vec(vec![
                opt_str(lua, reagent.name.as_ref())?,
                opt_str(lua, reagent.icon.as_ref())?,
                Value::Integer(i64::from(reagent.need)),
                Value::Integer(i64::from(reagent.have)),
            ]))
        })?,
    )?;

    // GetCraftSpellFocus(index) → name, has for each required tool, alternating, the shape
    // `BuildColoredListString` takes (`Blizzard_CraftUI.lua:361`); nothing when there are none.
    g.set(
        "GetCraftSpellFocus",
        lua.create_function(|lua, index: usize| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let mut out = Vec::new();
            if let Some(r) = recipe(&model, index) {
                for (name, have) in &r.tools {
                    out.push(Value::String(lua.create_string(name)?));
                    out.push(binding_abi::flag(*have));
                }
            }
            Ok(MultiValue::from_vec(out))
        })?,
    )?;

    // GetCraftButtonToken() (`0x4f6c90`): the global naming the button's label, from the open
    // craft type's entry of the table at `0x84d0f4`: 0 `USE`, 1 `TRAIN`, 2 `DISGUISE`, 3
    // `ENSCRIBE` ("Enchant"). Type 4 reads the table's zero terminator, nil; past it the reference
    // reads on unbounded, which no shipped opener reaches, so nil here too.
    g.set(
        "GetCraftButtonToken",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let token = match model.craft.as_ref().map_or(0, |c| c.craft_type) {
                0 => "USE",
                1 => "TRAIN",
                2 => "DISGUISE",
                3 => "ENSCRIBE",
                _ => return Ok(Value::Nil),
            };
            Ok(Value::String(lua.create_string(token)?))
        })?,
    )?;

    // SelectCraft(index) (`0x4f70f0` → `0x4f6050`) stores the row's spell id, 0 for a header or an
    // index past the rows; GetCraftSelectionIndex() (`0x4f7130` → `0x4f6080`) answers the
    // position of that spell's row plus 1, 0 for none or a spell no row holds.
    g.set(
        "SelectCraft",
        lua.create_function(|lua, index: i64| {
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            model.craft_selection = usize::try_from(index)
                .ok()
                .and_then(|i| recipe(&model, i))
                .map_or(0, |r| r.spell_id);
            Ok(())
        })?,
    )?;
    g.set(
        "GetCraftSelectionIndex",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let sel = model.craft_selection;
            let at = (sel != 0)
                .then(|| {
                    (1..=model.craft_rows.len())
                        .find(|&i| recipe(&model, i).is_some_and(|r| r.spell_id == sel))
                })
                .flatten();
            Ok(at.unwrap_or(0) as i64)
        })?,
    )?;

    // DoCraft(index): queue the row's spell id; out of range is ignored.
    g.set(
        "DoCraft",
        lua.create_function(|lua, index: usize| {
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            if let Some(spell_id) = recipe(&model, index).map(|r| r.spell_id) {
                model.craft_dos.push(spell_id);
            }
            Ok(())
        })?,
    )?;

    // CloseCraft(): no packet; the flag tells the app to clear its state.
    g.set(
        "CloseCraft",
        lua.create_function(|lua, ()| {
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            model.craft_close = true;
            Ok(())
        })?,
    )?;

    // Expand/CollapseCraftSkillLine(index) (`0x4f7c90`, `0x4f7c10`): an index of 0 or below
    // expands or collapses every group (`0x4f7cc7`, `0x4f7c47`); else the row must be a header
    // (`0x4f6b30`), whose bit by its array position is set or cleared (`0x4f7cf2`, `0x4f7c71`),
    // and any other row raises. Each write re-sorts and signals `CRAFT_UPDATE` (`0x4f6be0`).
    g.set(
        "ExpandCraftSkillLine",
        lua.create_function(|lua, index: Value| {
            let index = number_arg(lua, index, "Usage: ExpandCraftSkillLine(index)")?;
            fold(lua, index, false, "Bad skill line in ExpandCraftSkillLine")
        })?,
    )?;
    g.set(
        "CollapseCraftSkillLine",
        lua.create_function(|lua, index: Value| {
            let index = number_arg(lua, index, "Usage: CollapseCraftSkillLine(index)")?;
            fold(lua, index, true, "Bad skill line in CollapseCraftSkillLine")
        })?,
    )?;

    Ok(())
}

/// A fold verb past its usage check: every group for an index of 0 or below, else the header
/// row's bit, or the verb's `bad` line with nothing touched (`0x4f7c5b`, `0x4f7cdc`). The write
/// is the collapse writer `0x4f6be0`: the mask stored, the recount and sorts (`0x4f6630`), then
/// `CRAFT_UPDATE` inline (`0x4f6bf0`).
fn fold(lua: &Lua, index: i32, collapse: bool, bad: &'static str) -> mlua::Result<()> {
    {
        let mut model = lua.app_data_mut::<Model>().expect("model app_data");
        let mask = match index.checked_sub(1).filter(|&row| row >= 0) {
            None if collapse => 0,
            None => u32::MAX,
            Some(row) => {
                let Some(p) = usize::try_from(row)
                    .ok()
                    .and_then(|r| header_position(&model, r))
                else {
                    return Err(mlua::Error::RuntimeError(bad.into()));
                };
                let bit = 1u32 << (p & 31);
                if collapse {
                    model.craft_fold_mask & !bit
                } else {
                    model.craft_fold_mask | bit
                }
            }
        };
        model.craft_fold_mask = mask;
        recount(&mut model);
    }
    super::tick::fire_event_into(lua, "CRAFT_UPDATE", Vec::new());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::script::UiScript;

    /// Enchanting's craft type, whose comparator has no `spellLevel` key.
    const CRAFT_TYPE_ENCHANTING: u32 = 3;

    fn recipe(
        spell_id: u32,
        name: &str,
        difficulty: CraftDifficulty,
        num_available: u32,
    ) -> CraftRecipe {
        CraftRecipe {
            spell_id,
            tooltip: CraftTooltip::Spell(spell_id),
            name: name.into(),
            sub_name: String::new(),
            difficulty,
            num_available,
            icon: Some(format!("Interface\\Icons\\Spell_{spell_id}")),
            description: Some(format!("{name} description.")),
            needs_item_target: true,
            reagents: vec![CraftReagent {
                item: 10940,
                name: Some("Illusion Dust".into()),
                icon: Some("Interface\\Icons\\INV_Enchant_EssenceMagicSmall".into()),
                need: 1,
                have: 3,
            }],
            tools: vec![("Runed Copper Rod".into(), true)],
            group: 333,
            skill_line: Some("Enchanting".into()),
            ..Default::default()
        }
    }

    /// Two Enchanting recipes, pushed trivial first; the sort puts Minor Health at index 1.
    fn state() -> CraftState {
        CraftState {
            name: "Enchanting".into(),
            rank: 57,
            max_rank: 75,
            craft_type: CRAFT_TYPE_ENCHANTING,
            recipes: vec![
                recipe(
                    7418,
                    "Enchant Weapon - Minor Beastslaying",
                    CraftDifficulty::Trivial,
                    5,
                ),
                recipe(
                    683,
                    "Enchant Weapon - Minor Health",
                    CraftDifficulty::Optimal,
                    0,
                ),
            ],
        }
    }

    #[test]
    fn snapshot_feeds_the_api_tuples() {
        let mut s = UiScript::new().unwrap();
        s.set_craft(Some(state()));

        assert_eq!(
            s.eval::<String>("return GetCraftName()").unwrap(),
            "Enchanting"
        );
        let (name, rank, max_rank) = s
            .eval::<(String, i64, i64)>("return GetCraftDisplaySkillLine()")
            .unwrap();
        assert_eq!((name.as_str(), rank, max_rank), ("Enchanting", 57, 75));
        assert_eq!(s.eval::<i64>("return GetNumCrafts()").unwrap(), 2);

        let (n, sub, kind, avail, expanded, tp, lvl) = s
            .eval::<(String, String, String, i64, Option<i64>, i64, i64)>(
                "local n,s,t,a,e,tp,l = GetCraftInfo(1) return n,s,t,a,e,tp,l",
            )
            .unwrap();
        assert_eq!(
            (
                n.as_str(),
                sub.as_str(),
                kind.as_str(),
                avail,
                expanded,
                tp,
                lvl
            ),
            (
                "Enchant Weapon - Minor Health",
                "",
                "optimal",
                0,
                None,
                0,
                0
            )
        );
        let (_, _, kind2, avail2, _, _, _) = s
            .eval::<(String, String, String, i64, Option<i64>, i64, i64)>(
                "local n,s,t,a,e,tp,l = GetCraftInfo(2) return n,s,t,a,e,tp,l",
            )
            .unwrap();
        assert_eq!((kind2.as_str(), avail2), ("trivial", 5));

        assert_eq!(
            s.eval::<String>("return GetCraftIcon(1)").unwrap(),
            "Interface\\Icons\\Spell_683"
        );
        assert_eq!(
            s.eval::<String>("return GetCraftDescription(1)").unwrap(),
            "Enchant Weapon - Minor Health description."
        );
        assert_eq!(s.eval::<i64>("return GetCraftNumReagents(1)").unwrap(), 1);
        let (rname, ricon, need, have) = s
            .eval::<(String, String, i64, i64)>("return GetCraftReagentInfo(1, 1)")
            .unwrap();
        assert_eq!(
            (rname.as_str(), ricon.as_str(), need, have),
            (
                "Illusion Dust",
                "Interface\\Icons\\INV_Enchant_EssenceMagicSmall",
                1,
                3
            )
        );
        assert_eq!(
            s.eval::<String>("return GetCraftButtonToken()").unwrap(),
            "ENSCRIBE",
            "the stock button reads `Enchant`"
        );

        assert!(s
            .eval::<bool>("local _,_,t = GetCraftInfo(1) return t ~= 'header'")
            .unwrap());
        // One group has no headers: a collapse of everything hides nothing, and a row that is not
        // a header raises.
        s.run("CollapseCraftSkillLine(0)").unwrap();
        assert_eq!(s.eval::<i64>("return GetNumCrafts()").unwrap(), 2);
        let err = s.run("CollapseCraftSkillLine(1)").unwrap_err().to_string();
        assert!(
            err.contains("Bad skill line in CollapseCraftSkillLine"),
            "{err}"
        );
    }

    #[test]
    fn selection_persists_across_a_repush_by_spell_id() {
        let mut s = UiScript::new().unwrap();
        // Minor Beastslaying (spell 7418) sorts to index 2 (trivial, behind the optimal row).
        s.set_craft(Some(state()));
        s.run("SelectCraft(2)").unwrap();
        assert_eq!(s.eval::<i64>("return GetCraftSelectionIndex()").unwrap(), 2);

        // Turning 7418 optimal moves it to index 1, and the selection follows the spell id.
        let mut promoted = state();
        promoted.recipes[0].difficulty = CraftDifficulty::Optimal;
        promoted.recipes[0].name = "Aaa Beastslaying".into();
        s.set_craft(Some(promoted));
        assert_eq!(s.eval::<i64>("return GetCraftSelectionIndex()").unwrap(), 1);

        let mut without_7418 = state();
        without_7418.recipes.remove(0);
        s.set_craft(Some(without_7418));
        assert_eq!(s.eval::<i64>("return GetCraftSelectionIndex()").unwrap(), 0);
    }

    #[test]
    fn do_craft_drains_bare_spell_ids_no_count() {
        let mut s = UiScript::new().unwrap();
        s.set_craft(Some(state()));

        s.run("DoCraft(1) DoCraft(2)").unwrap();
        assert_eq!(
            s.take_craft_dos(),
            vec![683, 7418],
            "display order, not push order"
        );
        assert!(s.take_craft_dos().is_empty(), "drained");

        s.run("DoCraft(9)").unwrap();
        assert!(s.take_craft_dos().is_empty());
    }

    #[test]
    fn no_snapshot_shapes_unknown_name_and_nil_info() {
        let mut s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<String>("return GetCraftName()").unwrap(),
            "UNKNOWN"
        );
        assert!(s
            .eval::<bool>("return GetCraftDisplaySkillLine() == nil")
            .unwrap());
        assert_eq!(s.eval::<i64>("return GetNumCrafts()").unwrap(), 0);
        assert!(s.eval::<bool>("return GetCraftInfo(1) == nil").unwrap());
        assert!(s.eval::<bool>("return GetCraftIcon(1) == nil").unwrap());
        assert!(s
            .eval::<bool>("return GetCraftDescription(1) == nil")
            .unwrap());
        assert_eq!(s.eval::<i64>("return GetCraftNumReagents(1)").unwrap(), 0);
        assert!(s
            .eval::<bool>("return GetCraftReagentInfo(1, 1) == nil")
            .unwrap());
        assert_eq!(s.eval::<i64>("return GetCraftSelectionIndex()").unwrap(), 0);

        s.run("DoCraft(1)").unwrap();
        assert!(s.take_craft_dos().is_empty(), "no window, no intent");
    }

    #[test]
    fn get_craft_spell_focus_multivalue_shape() {
        let mut s = UiScript::new().unwrap();
        let mut c = state();
        // recipes[1] (Minor Health, optimal) is the row the sort puts at index 1.
        c.recipes[1].tools = vec![
            ("Runed Copper Rod".into(), true),
            ("Arcanite Rod".into(), false),
        ];
        s.set_craft(Some(c));

        let (a, b, cc, d) = s
            .eval::<(String, Option<i64>, String, Option<i64>)>(
                "local a,b,c,d = GetCraftSpellFocus(1) return a,b,c,d",
            )
            .unwrap();
        assert_eq!(
            (a.as_str(), b, cc.as_str(), d),
            ("Runed Copper Rod", Some(1), "Arcanite Rod", None)
        );

        // No tools: zero values, not one nil.
        let mut c2 = state();
        c2.recipes[1].tools.clear();
        s.set_craft(Some(c2));
        assert_eq!(s.arity("GetCraftSpellFocus(1)").unwrap(), 0);
    }

    #[test]
    fn close_and_clear_reset_the_window() {
        let mut s = UiScript::new().unwrap();
        s.set_craft(Some(state()));
        s.run("SelectCraft(1)").unwrap();

        assert!(!s.take_craft_close());
        s.run("CloseCraft()").unwrap();
        assert!(s.take_craft_close());
        assert!(!s.take_craft_close(), "drained");

        s.set_craft(None);
        assert_eq!(s.eval::<i64>("return GetNumCrafts()").unwrap(), 0);
        assert_eq!(s.eval::<i64>("return GetCraftSelectionIndex()").unwrap(), 0);
    }

    /// The expected order is an emulated run of `0x4f6920` over the shipped `Spell.dbc` values.
    #[test]
    fn beast_training_orders_ranks_by_spell_level() {
        let rank = |spell_id: u32, name: &str, level: u32| CraftRecipe {
            spell_id,
            tooltip: CraftTooltip::Spell(spell_id),
            name: name.into(),
            sub_name: format!("Rank {}", level / 10 - 1),
            difficulty: CraftDifficulty::Trivial,
            num_available: 0,
            icon: None,
            description: None,
            needs_item_target: false,
            reagents: vec![],
            tools: vec![],
            spell_level: level,
            ..Default::default()
        };
        // Shuffled on purpose.
        let recipes = vec![
            rank(24508, "Arcane Resistance", 30),
            rank(24441, "Fire Resistance", 30),
            rank(24495, "Arcane Resistance", 20),
            rank(24464, "Fire Resistance", 50),
            rank(24510, "Arcane Resistance", 50),
            rank(24440, "Fire Resistance", 20),
            rank(24509, "Arcane Resistance", 40),
            rank(24463, "Fire Resistance", 40),
        ];
        let mut s = UiScript::new().unwrap();
        s.set_craft(Some(CraftState {
            name: "Beast Training".into(),
            rank: 0,
            max_rank: 0,
            craft_type: CRAFT_TYPE_BEAST_TRAINING,
            recipes: recipes.clone(),
        }));
        let seen: Vec<(String, String)> = (1..=8)
            .map(|i| {
                s.eval::<(String, String)>(&format!("local n,sub = GetCraftInfo({i}) return n,sub"))
                    .unwrap()
            })
            .collect();
        let got: Vec<String> = seen.iter().map(|(n, sub)| format!("{n} ({sub})")).collect();
        assert_eq!(
            got,
            [
                "Arcane Resistance (Rank 1)",
                "Arcane Resistance (Rank 2)",
                "Arcane Resistance (Rank 3)",
                "Arcane Resistance (Rank 4)",
                "Fire Resistance (Rank 1)",
                "Fire Resistance (Rank 2)",
                "Fire Resistance (Rank 3)",
                "Fire Resistance (Rank 4)",
            ]
        );

        // The same rows at the Enchanting type take `0x4f67a0`, with no `spellLevel` key: the ranks
        // fall to the spell-id tie-break, benilla's order rather than the reference's.
        s.set_craft(Some(CraftState {
            name: "Beast Training".into(),
            rank: 0,
            max_rank: 0,
            craft_type: CRAFT_TYPE_ENCHANTING,
            recipes,
        }));
        let ids: Vec<i64> = (1..=8)
            .map(|i| {
                s.eval::<i64>(&format!("DoCraft({i}) return 0")).unwrap();
                0
            })
            .collect();
        assert_eq!(ids.len(), 8);
        assert_eq!(
            s.take_craft_dos(),
            vec![24495, 24508, 24509, 24510, 24440, 24441, 24463, 24464],
            "no spellLevel key at type 3 — the order is name then the deterministic id tie-break"
        );
    }

    #[test]
    fn the_craft_link_verbs_answer_the_clients_shapes() {
        let mut s = UiScript::new().unwrap();
        s.set_craft(Some(state()));
        // Row 1 is whichever recipe sorts first.
        let first = s.eval::<String>("return (GetCraftInfo(1))").unwrap();
        let spell = state()
            .recipes
            .iter()
            .find(|r| r.name == first)
            .map(|r| r.spell_id)
            .expect("row 1 is a pushed recipe");
        assert_eq!(
            s.eval::<String>("return (GetCraftItemLink(1))").unwrap(),
            format!("|cffffffff|Henchant:{spell}|h[{first}]|h|r")
        );
        assert!(s
            .eval::<bool>("return GetCraftReagentItemLink(1, 1) == nil")
            .unwrap());
        s.set_item_template(
            10940,
            crate::script::ItemTemplateView {
                name: "Illusion Dust".into(),
                quality: 2,
                ..Default::default()
            },
        );
        assert_eq!(
            s.eval::<String>("return GetCraftReagentItemLink(1, 1)")
                .unwrap(),
            "|cff1eff00|Hitem:10940:0:0:0|h[Illusion Dust]|h|r"
        );
        assert_eq!(s.arity("GetCraftReagentItemLink(1, 5)").unwrap(), 1);
        assert!(s
            .eval::<bool>("return GetCraftReagentItemLink(1, 5) == nil")
            .unwrap());
        for bad in ["GetCraftItemLink(nil)", "GetCraftReagentItemLink(1)"] {
            let err = s.run(bad).expect_err(bad).to_string();
            assert!(err.contains("Usage: GetCraft"), "{bad}: {err}");
        }
        let mut beasts = state();
        beasts.craft_type = 1;
        s.set_craft(Some(beasts));
        assert_eq!(
            s.arity("GetCraftItemLink(1)").unwrap(),
            0,
            "a non-Enchanting craft answers zero values"
        );
    }

    /// Two groups make a header row each, the headers by name and each above its own recipes (a
    /// deviation, [`row_order`]): the realm's Dreamsteel (Mining) beside Enchanting. A recipe with
    /// no ability row (a fishing lure) is group 0, whose header has no name.
    #[test]
    fn two_groups_make_headers_that_fold() {
        let mut s = UiScript::new().unwrap();
        let mut c = state();
        let mut dream = recipe(57121, "Dreamsteel", CraftDifficulty::Optimal, 1);
        dream.group = 186;
        dream.skill_line = Some("Mining".into());
        c.recipes.push(dream);
        s.set_craft(Some(c));
        s.run(
            "seen = 0 \
             f = CreateFrame('Frame') f:RegisterEvent('CRAFT_UPDATE') \
             f:SetScript('OnEvent', function() seen = seen + 1 end)",
        )
        .unwrap();
        let rows = |s: &UiScript| -> Vec<String> {
            let n = s.eval::<i64>("return GetNumCrafts()").unwrap();
            (1..=n)
                .map(|i| {
                    let (name, kind, expanded) = s
                        .eval::<(String, String, Option<i64>)>(&format!(
                            "local n,_,t,_,e = GetCraftInfo({i}) return n,t,e"
                        ))
                        .unwrap();
                    match (kind.as_str(), expanded) {
                        ("header", Some(_)) => format!("[-] {name}"),
                        ("header", None) => format!("[+] {name}"),
                        _ => name,
                    }
                })
                .collect()
        };
        // Headers by name, Enchanting first, each above its own recipes.
        assert_eq!(
            rows(&s),
            [
                "[-] Enchanting",
                "Enchant Weapon - Minor Health",
                "Enchant Weapon - Minor Beastslaying",
                "[-] Mining",
                "Dreamsteel",
            ]
        );
        assert_eq!(
            s.eval::<String>("return GetCraftSkillLine(4)").unwrap(),
            "Mining"
        );
        assert_eq!(
            s.eval::<String>("return GetCraftSkillLine(5)").unwrap(),
            "Mining"
        );
        assert!(s
            .eval::<bool>("return GetCraftSkillLine(9) == nil")
            .unwrap());
        // A header is no recipe: nothing to select or cast.
        s.run("SelectCraft(1) DoCraft(1)").unwrap();
        assert_eq!(s.eval::<i64>("return GetCraftSelectionIndex()").unwrap(), 0);
        assert!(s.take_craft_dos().is_empty());

        // Collapsing Enchanting hides its recipes and signals inline; the selection follows its
        // spell.
        s.run("SelectCraft(5)").unwrap();
        s.run("CollapseCraftSkillLine(1)").unwrap();
        assert_eq!(s.eval::<i64>("return seen").unwrap(), 1);
        assert_eq!(rows(&s), ["[+] Enchanting", "[-] Mining", "Dreamsteel"]);
        assert_eq!(s.eval::<i64>("return GetCraftSelectionIndex()").unwrap(), 3);
        // Everything collapsed leaves the two headers; everything expanded brings it all back.
        s.run("CollapseCraftSkillLine(0)").unwrap();
        assert_eq!(rows(&s), ["[+] Enchanting", "[+] Mining"]);
        s.run("ExpandCraftSkillLine(0)").unwrap();
        assert_eq!(rows(&s).len(), 5);
        assert_eq!(s.eval::<i64>("return seen").unwrap(), 3);
        // A re-push of the same type keeps the folds; an open of another type expands them.
        s.run("CollapseCraftSkillLine(4)").unwrap();
        let mut again = state();
        let mut dream = recipe(57121, "Dreamsteel", CraftDifficulty::Optimal, 1);
        dream.group = 186;
        dream.skill_line = Some("Mining".into());
        again.recipes.push(dream);
        s.set_craft(Some(again.clone()));
        assert_eq!(rows(&s).len(), 4);
        s.set_craft(None);
        s.set_craft(Some(again));
        assert_eq!(rows(&s).len(), 5);

        // A group with no `SkillLine` name: its header answers the miss tuple.
        let mut c = state();
        let mut lure = recipe(51389, "Simple Fishing Lure", CraftDifficulty::None, 0);
        lure.group = 0;
        lure.skill_line = None;
        c.recipes.push(lure);
        s.set_craft(Some(c));
        assert_eq!(s.eval::<i64>("return GetNumCrafts()").unwrap(), 5);
        let kinds: Vec<Option<String>> = (1..=5)
            .map(|i| {
                s.eval::<Option<String>>(&format!("local _,_,t = GetCraftInfo({i}) return t"))
                    .unwrap()
            })
            .collect();
        assert_eq!(kinds.iter().filter(|k| k.is_none()).count(), 1, "{kinds:?}");
        assert_eq!(s.arity("GetCraftInfo(1)").unwrap(), 7);
    }

    /// A Beast Training row answers its training-point cost and required level, `TRAIN` names the
    /// button, and `none`/`used` reach Lua as the words the stock window colours.
    #[test]
    fn beast_training_answers_cost_level_and_its_button() {
        let mut s = UiScript::new().unwrap();
        let mut bite = recipe(17255, "Bite", CraftDifficulty::None, 0);
        bite.training_point_cost = 4;
        bite.required_level = 8;
        let mut known = recipe(17253, "Bite", CraftDifficulty::Used, 0);
        known.training_point_cost = 1;
        known.required_level = 1;
        s.set_craft(Some(CraftState {
            name: "Beast Training".into(),
            rank: 0,
            max_rank: 0,
            craft_type: CRAFT_TYPE_BEAST_TRAINING,
            recipes: vec![known, bite],
        }));
        let row = |i: i64| {
            s.eval::<(String, i64, i64)>(&format!(
                "local _,_,t,_,_,tp,l = GetCraftInfo({i}) return t,tp,l"
            ))
            .unwrap()
        };
        assert_eq!(row(1), ("none".to_string(), 4, 8), "bucket 0 sorts first");
        assert_eq!(row(2), ("used".to_string(), 1, 1));
        assert_eq!(
            s.eval::<String>("return GetCraftButtonToken()").unwrap(),
            "TRAIN"
        );
        s.set_craft(None);
        assert_eq!(
            s.eval::<String>("return GetCraftButtonToken()").unwrap(),
            "USE",
            "type 0 with no window open"
        );
    }
}
