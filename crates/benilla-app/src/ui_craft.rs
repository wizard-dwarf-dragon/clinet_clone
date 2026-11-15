//! The Craft window feed: the client-built book of a craft type (Enchanting, Beast Training),
//! opened by its opener spell with no packet. Reagents and tools come off `Spell.dbc`, and the
//! description's `$` tokens resolve as a tooltip's do. An enchant is an item-targeted cast
//! (`Targets = 0x10`) whose pick is the ordinary targeting cursor ([`crate::spell::targeting`]).

use bevy::prelude::*;

use benilla_formats::{
    SPELL_ATTR_IS_TRADESKILL, SPELL_EFFECT_CREATE_ITEM, SPELL_EFFECT_ENCHANT_ITEM,
    SPELL_EFFECT_ENCHANT_ITEM_TEMPORARY, SPELL_EFFECT_LEARN_PET_SPELL, SPELL_EFFECT_LEARN_SPELL,
};
use benilla_protocol::messages::PLAYER_SKILL_SLOTS;
use benilla_protocol::{SessionEvent, SessionEventKind};
use benilla_ui::script::{
    CraftDifficulty, CraftReagent, CraftRecipe, CraftState, CraftTooltip, UiScript,
};

use crate::entities::ItemDisplays;
use crate::items::Items;
use crate::net::{NetCommands, NetHandlerApp, ObjectStore, Objects, SelfPlayer};
use crate::spell::{cast_target, CastCommit, CastLadder};
use crate::ui_action::{PlayerActions, Spells};
use crate::ui_items::{count_of, item_icon, InventoryScope};
use crate::ui_script::UiInput;
use crate::ui_spellbook::SkillLines;
use crate::ui_tradeskill::SpellFocus;
use crate::ui_unit::UnitFeed;

/// The open Craft window, client-local. A nonzero opener `EffectMiscValue[0]` routes here
/// (`Spell_C::TryCast` `0x6e4b60`) and is the craft type (1 Beast Training, 3 Enchanting) the
/// client keeps at `0xbdcfb8` for admission and row order. The session end clears it too: a
/// logout's fresh VM never runs the old one's `OnHide`.
#[derive(Resource, Default)]
pub(crate) struct CraftOpen {
    pub(crate) line: Option<u32>,
    pub(crate) craft_type: u32,
}

pub(crate) struct UiCraftPlugin;

impl Plugin for UiCraftPlugin {
    fn build(&self, app: &mut App) {
        app.net_handler(SessionEventKind::Disconnected, on_session_end);
        app.init_resource::<CraftOpen>().add_systems(
            Update,
            (feed_craft.in_set(UnitFeed), drain_craft.after(UiInput)),
        );
    }
}

/// The Craft window dies with the session.
fn on_session_end(In(_): In<SessionEvent>, mut open: ResMut<CraftOpen>) {
    *open = CraftOpen::default();
}

/// The line's `(rank, max, bonus)`: the Craft window bands difficulty on rank plus bonuses
/// (`0x5ea520` in the Craft build `0x4f60c0`), where the TradeSkill window uses the raw rank.
fn skill_rank(store: &ObjectStore, skill_id: u32) -> (u32, u32, i32) {
    for i in 0..PLAYER_SKILL_SLOTS {
        if let Some(s) = store.0.player_skill(i) {
            if u32::from(s.skill_id) == skill_id {
                return (
                    u32::from(s.value),
                    u32::from(s.max),
                    i32::from(s.temp_bonus) + i32::from(s.perm_bonus),
                );
            }
        }
    }
    (0, 0, 0)
}

/// Law D, the row icon: always the recipe's own `SpellIconID`, never the product. `GetCraftIcon`
/// (`0x4f7160`-`0x4f7204`) never reads `EffectItemType[0]` (`+0x19c`), so a rod recipe fronts the
/// spell's icon here and the rod's in the TradeSkill window.
fn craft_icon(d: &benilla_formats::SpellDisplay) -> Option<String> {
    d.icon.clone()
}

/// The tooltip (`SetCraftSpell` `0x533e90`), off the recipe's own effects: the first slot that
/// is `LEARN_SPELL` names its trigger spell, unchecked, or `CREATE_ITEM` its item; otherwise the
/// recipe itself, as for every enchant. Unlike the trainer's law it never tests
/// `LEARN_PET_SPELL` and never falls through on an unresolvable trigger.
fn craft_tooltip(spell_id: u32, d: &benilla_formats::SpellDisplay) -> CraftTooltip {
    for i in 0..3 {
        if d.effects[i] == SPELL_EFFECT_LEARN_SPELL {
            return CraftTooltip::Spell(d.effect_trigger_spell[i]);
        }
        if d.effects[i] == SPELL_EFFECT_CREATE_ITEM {
            return CraftTooltip::Item(d.effect_item_type[i]);
        }
    }
    CraftTooltip::Spell(spell_id)
}

/// Builds the craft snapshot, `None` while the window is closed or the catalogs are not loaded.
/// `TARGET_PET`, the implicit target a pet-learn effect aims at.
const TARGET_PET: u32 = 5;

/// The pet the craft rows read: the pet bar's unit (`0xb714a0`), its family's two ability lines
/// (`CreatureFamily.dbc` `skillLine[2]`, `0x60c7f3`) and its book, the bar packet's spells that
/// pass the book's gate (`0x4b2f90`).
struct CraftPet<'a> {
    guid: u64,
    lines: [u32; 2],
    race: u8,
    class: u8,
    book: Vec<u32>,
    skill_lines: &'a benilla_formats::SkillLineCatalog,
    spells: &'a benilla_formats::SpellCatalog,
}

impl<'a> CraftPet<'a> {
    /// The pet bar's unit, `None` without a bar, a streamed unit or a cached creature record.
    fn of(
        bar: &crate::ui_pet::PetBar,
        objects: &Objects,
        names: &crate::names::NameCache,
        families: Option<&crate::ui_pet_stats::PetFamilyTables>,
        skill_lines: &'a benilla_formats::SkillLineCatalog,
        spells: &'a benilla_formats::SpellCatalog,
    ) -> Option<Self> {
        let guid = bar.spells.pet_guid;
        let fields = objects.object(guid).filter(|_| guid != 0)?;
        let family = names.creature_record(fields.object_entry()?)?.pet_family;
        let lines = families?.families.get(family)?.skill_lines;
        Some(Self {
            guid,
            lines,
            race: fields.unit_race().unwrap_or(0),
            class: fields.unit_class().unwrap_or(0),
            book: bar
                .spells
                .spells
                .iter()
                .map(|e| e.action())
                .filter(|&s| spells.get(s).is_some_and(|d| d.in_pet_book()))
                .collect(),
            skill_lines,
            spells,
        })
    }

    /// `FindSkillLineAbility` (`0x60c7c0`) for a creature: the first row on its family's lines,
    /// in their order.
    fn ability(&self, spell: u32) -> Option<(u32, benilla_formats::LineAbility)> {
        self.lines.into_iter().find_map(|line| {
            self.skill_lines
                .line_ability(line, spell)
                .map(|row| (line, *row))
        })
    }

    /// `KnowsSpell` (`0x60c740`) for the pet: the spells of its book.
    fn knows(&self, spell: u32) -> bool {
        self.book.contains(&spell)
    }

    /// `KnowsHigherRank` (`0x60c8d0`): a later rank down the ability rows' supersede chain that
    /// the pet knows.
    fn knows_higher_rank(&self, spell: u32) -> bool {
        let mut row = self.ability(spell);
        for _ in 0..16 {
            let Some((_, r)) = row.filter(|(_, r)| r.superseded_by > 0) else {
                return false;
            };
            if self.knows(r.superseded_by) {
                return true;
            }
            row = self.ability(r.superseded_by);
        }
        false
    }

    /// `GetSpellRequiredLevel` (`0x60c840`): `None` without a spell record or an ability row,
    /// else the spell's `spellLevel` raised to the `SkillRaceClassInfo` level of the row's line
    /// for the pet's race and class, when one admits them.
    fn required_level(&self, spell: u32) -> Option<i32> {
        let d = self.spells.get(spell)?;
        let (line, _) = self.ability(spell)?;
        let level = d.spell_level as i32;
        Some(
            match self.skill_lines.race_class(line, self.race, self.class) {
                Some(rc) => level.max(rc.min_level as i32),
                None => level,
            },
        )
    }

    /// `GetCraftInfo`'s training-point cost and required level (`0x4f6fe6`-`0x4f7093`): each
    /// effect slot that is `LEARN_SPELL` aimed at the pet or `LEARN_PET_SPELL` names a learned
    /// spell; its ability row's `reqtrainpoints`, written only when found, and its required
    /// level, written only when known. The last such slot wins.
    fn cost_and_level(&self, d: &benilla_formats::SpellDisplay) -> (u32, i32) {
        let (mut cost, mut level) = (0, 0);
        for i in 0..3 {
            let effect = d.effects[i];
            let pet_learn = (effect == SPELL_EFFECT_LEARN_SPELL
                && d.effect_implicit_target_a[i] == TARGET_PET)
                || effect == SPELL_EFFECT_LEARN_PET_SPELL;
            if !pet_learn {
                continue;
            }
            let taught = d.effect_trigger_spell[i];
            if let Some((_, row)) = self.ability(taught) {
                cost = row.train_points;
            }
            if let Some(l) = self.required_level(taught) {
                level = l;
            }
        }
        (cost, level)
    }
}

/// A craft row's bucket (`0x4f61a8`-`0x4f63cc`). A missing ability row or a trivial high of 0
/// leaves 0, `none` (`0x4f61dd`, `0x4f61ea`); otherwise the trade skill's ladder on the line's
/// rank. A row still at 0 is `used` (`0x4f62f7`) when its first `LEARN_SPELL` (`0x4f6310`)
/// teaches a spell the player knows, or, aimed at the pet (either target 5), one the unit
/// `UNIT_FIELD_SUMMON` names knows or has a higher rank of (`0x4f6369`-`0x4f63cc`); only the pet
/// bar's unit knows anything (`0x60c77a`).
fn craft_bucket(
    d: &benilla_formats::SpellDisplay,
    sla: Option<&benilla_formats::SlaInfo>,
    effective: u32,
    known: &std::collections::BTreeSet<u32>,
    summon: Option<u64>,
    pet: Option<&CraftPet>,
) -> CraftDifficulty {
    if let Some(sla) = sla.filter(|a| a.trivial_high != 0) {
        return crate::ui_tradeskill::difficulty(effective, sla.trivial_low, sla.trivial_high)
            .into();
    }
    let Some(i) = (0..3).find(|&i| d.effects[i] == SPELL_EFFECT_LEARN_SPELL) else {
        return CraftDifficulty::None;
    };
    let taught = d.effect_trigger_spell[i];
    let at_pet =
        d.effect_implicit_target_a[i] == TARGET_PET || d.effect_implicit_target_b[i] == TARGET_PET;
    let used = if at_pet {
        pet.filter(|p| summon == Some(p.guid))
            .is_some_and(|p| p.knows(taught) || p.knows_higher_rank(taught))
    } else {
        known.contains(&taught)
    };
    if used {
        CraftDifficulty::Used
    } else {
        CraftDifficulty::None
    }
}

fn feed_craft(
    script: Option<NonSendMut<UiScript>>,
    open: Res<CraftOpen>,
    actions: Res<PlayerActions>,
    spells: Option<Res<Spells>>,
    skill_lines: Option<Res<SkillLines>>,
    focus: Option<Res<SpellFocus>>,
    icons: Option<Res<ItemDisplays>>,
    self_store: Query<&ObjectStore, With<SelfPlayer>>,
    objects: Objects,
    items: Res<Items>,
    commands: Res<NetCommands>,
    // The pet a Beast Training row reads: its bar, its creature record and its family's lines.
    pet: (
        Res<crate::ui_pet::PetBar>,
        Res<crate::names::NameCache>,
        Option<Res<crate::ui_pet_stats::PetFamilyTables>>,
    ),
    mut last: Local<crate::ui_script::VmMemo<Option<CraftState>>>,
) {
    let Some(mut script) = script else {
        return;
    };
    let last = last.get(&script);
    let fresh = (|| -> Option<CraftState> {
        let line = open.line?;
        let craft_type = open.craft_type;
        let spells = spells.as_deref()?;
        let skill_lines = skill_lines.as_deref()?;
        let store = self_store.single().ok()?;
        let (rank, max_rank, bonus) = skill_rank(store, line);
        let effective = rank.saturating_add_signed(bonus);
        let name = skill_lines
            .catalog
            .line(line)
            .map(|l| l.name.clone())
            .unwrap_or_else(|| format!("Skill {line}"));
        let text = crate::ui_script::token_text(&script);
        let ctx = benilla_formats::TokenContext {
            durations: &spells.durations,
            radii: &spells.radii,
            lookup: &|id| spells.catalog.get(id),
            home_area: None,
            text: &text,
        };
        let (bar, names, families) = &pet;
        let pet = CraftPet::of(
            bar,
            &objects,
            names,
            families.as_deref(),
            &skill_lines.catalog,
            &spells.catalog,
        );
        let summon = store.0.unit_summon();
        // Admission (`0x5e9c20`): known, not hidden (`Attributes & 0x20`), and `castUI` equal to
        // the craft type. The client walks its per-type list (`CGPlayer_C + 0x1cd0 + 0x10*type`)
        // and never consults `SkillLineAbility` for membership: a spell with no ability row is a
        // row of group 0, as the realm's fishing lures are.
        let recipes: Vec<CraftRecipe> = actions
            .spells
            .iter()
            .filter(|&&s| {
                spells.catalog.get(s).is_some_and(|d| {
                    d.cast_ui == craft_type && d.attributes & SPELL_ATTR_IS_TRADESKILL == 0
                })
            })
            .filter_map(|&s| {
                let d = spells.catalog.get(s)?;
                let sla = skill_lines.catalog.ability(s);
                let mut reagents = Vec::new();
                let mut num_available = u32::MAX;
                for &(entry, need) in d.reagents.iter().filter(|&&(e, n)| e != 0 && n != 0) {
                    let have = count_of(&store.0, &objects, entry, InventoryScope::CARRIED);
                    // A reagent's icon is the shared item chain (`0x5d88b0`) through its display.
                    let (name, icon) = match items.template(entry, 0, &commands) {
                        Some(t) => (
                            Some(t.name.clone()),
                            item_icon(icons.as_deref(), t.display_info_id),
                        ),
                        None => (None, None),
                    };
                    reagents.push(CraftReagent {
                        item: entry,
                        name,
                        icon,
                        need,
                        have,
                    });
                    num_available = num_available.min(have / need);
                }
                if reagents.is_empty() {
                    num_available = 0;
                }
                // Focus first, then the totems (`0x4ff980`), the list `GetCraftSpellFocus`
                // (`0x4f78b0`) returns. The focus's flag is a literal `1.0`, never reddened.
                let mut tools = Vec::new();
                if d.requires_spell_focus != 0 {
                    if let Some(n) = focus
                        .as_deref()
                        .and_then(|f| f.catalog.name(d.requires_spell_focus))
                    {
                        tools.push((n.to_string(), true));
                    }
                }
                for &t in d.totems.iter().filter(|&&t| t != 0) {
                    let have = count_of(&store.0, &objects, t, InventoryScope::CARRIED) > 0;
                    if let Some(info) = items.template(t, 0, &commands) {
                        tools.push((info.name.clone(), have));
                    }
                }
                let needs_item_target = matches!(
                    d.effects[0],
                    SPELL_EFFECT_ENCHANT_ITEM | SPELL_EFFECT_ENCHANT_ITEM_TEMPORARY
                );
                let icon = craft_icon(d);
                let (training_point_cost, required_level) =
                    pet.as_ref().map_or((0, 0), |p| p.cost_and_level(d));
                Some(CraftRecipe {
                    spell_id: s,
                    name: d.name.clone(),
                    sub_name: d.rank.clone().unwrap_or_default(),
                    difficulty: craft_bucket(
                        d,
                        sla,
                        effective,
                        &actions.spells,
                        summon,
                        pet.as_ref(),
                    ),
                    num_available,
                    icon,
                    description: d
                        .description
                        .as_deref()
                        .map(|t| benilla_formats::substitute(t, d, &ctx)),
                    needs_item_target,
                    reagents,
                    tools,
                    tooltip: craft_tooltip(s, d),
                    // `spellLevel` at `+0x74` (column 29), not `baseLevel` (column 28).
                    spell_level: d.spell_level,
                    // The group key is the ability row's line (`0x4f61b1`), 0 with none.
                    group: sla.map_or(0, |a| a.skill_id),
                    skill_line: sla
                        .and_then(|a| skill_lines.catalog.line(a.skill_id))
                        .map(|l| l.name.clone()),
                    training_point_cost,
                    required_level,
                })
            })
            .collect();
        // No sort here: the engine groups and orders the rows by the craft type's own comparator
        // (`benilla_ui::script::craft`'s row array).
        Some(CraftState {
            name,
            rank,
            max_rank,
            craft_type,
            recipes,
        })
    })();

    if fresh == *last {
        return;
    }
    script.set_craft(fresh.clone());
    // Pre-ask the reagent templates `GetCraftReagentItemLink` reads.
    if let Some(f) = &fresh {
        script.ask_item_templates(
            f.recipes
                .iter()
                .flat_map(|r| r.reagents.iter().map(|re| re.item)),
        );
    }
    // As on the trade-skill side (`ui_tradeskill::feed_trade_skill`): the open fires one event
    // per *open* (`0x4f6040`), so a different craft type while a window is up is a fresh
    // `CRAFT_SHOW`, not an update. `CRAFT_UPDATE` is a change within one open window. The craft
    // open has no empty-list guard — `0x4f601c` signals unconditionally, where the skill line's
    // tests its count first.
    let type_changed = last.as_ref().map(|f| f.craft_type) != fresh.as_ref().map(|f| f.craft_type);
    match (&*last, &fresh) {
        (None, Some(f)) => {
            debug!("ui_craft: window opens — {} recipe(s)", f.recipes.len());
            script.fire_event("CRAFT_SHOW", vec![]);
        }
        (Some(_), Some(f)) if type_changed => {
            debug!(
                "ui_craft: window opens on craft type {} — {} recipe(s)",
                f.craft_type,
                f.recipes.len()
            );
            script.fire_event("CRAFT_SHOW", vec![]);
        }
        (Some(_), Some(_)) => script.fire_event("CRAFT_UPDATE", vec![]),
        (Some(_), None) => {
            debug!("ui_craft: window closes");
            script.fire_event("CRAFT_CLOSE", vec![]);
        }
        (None, None) => {}
    }
    *last = fresh;
}

/// Drains the Lua intents. `DoCraft` goes down the cast ladder: an enchant's `Targets = 0x10` arms
/// the cursor's item half, a rod craft commits at once. `CloseCraft` closes the window, sends no
/// packet and leaves an armed pick to the ordinary cancels (Escape, right-click, a new cast).
fn drain_craft(
    script: Option<NonSendMut<UiScript>>,
    mut open: ResMut<CraftOpen>,
    skill_lines: Option<Res<SkillLines>>,
    targeting: cast_target::CastTargeting,
    mut ladder: CastLadder,
) {
    let Some(mut script) = script else {
        return;
    };
    let _ = skill_lines; // the feed resolves lines; the drain just casts what it is handed
    for spell_id in script.take_craft_dos() {
        if open.line.is_none() {
            debug!("ui_craft: DoCraft({spell_id}) with no open window — ignored");
            continue;
        }
        debug!("ui_craft: DoCraft({spell_id})");
        ladder.send(spell_id, &targeting.context(), CastCommit::Spell);
    }
    if script.take_craft_close() {
        debug!("ui_craft: client-side close (no packet)");
        open.line = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use benilla_formats::SpellDisplay;

    #[test]
    fn law_d_is_always_the_spells_own_icon_even_for_a_rod_recipe() {
        let rod = SpellDisplay {
            name: "Runed Copper Rod".into(),
            icon: Some("SPELL".into()),
            effects: [SPELL_EFFECT_CREATE_ITEM, 0, 0],
            effect_item_type: [6218, 0, 0],
            ..Default::default()
        };
        assert_eq!(craft_icon(&rod), Some("SPELL".into()));
    }

    /// The binding pushes nil; there is no item arm to fall through to.
    #[test]
    fn law_d_is_nil_when_the_spell_carries_no_icon() {
        let d = SpellDisplay {
            effect_item_type: [6218, 0, 0],
            ..Default::default()
        };
        assert_eq!(craft_icon(&d), None);
    }
    #[test]
    fn craft_tooltip_reads_the_recipes_own_effects() {
        // An enchant has no matching slot: the recipe spell itself.
        let enchant = SpellDisplay {
            effects: [SPELL_EFFECT_ENCHANT_ITEM, 0, 0],
            ..Default::default()
        };
        assert_eq!(craft_tooltip(7420, &enchant), CraftTooltip::Spell(7420));

        // A rod craft: the item of the same slot.
        let rod = SpellDisplay {
            effects: [SPELL_EFFECT_CREATE_ITEM, 0, 0],
            effect_item_type: [6218, 0, 0],
            ..Default::default()
        };
        assert_eq!(craft_tooltip(7421, &rod), CraftTooltip::Item(6218));

        // A `LEARN_SPELL` slot hops to its trigger without checking that it resolves.
        let mut teacher = SpellDisplay::default();
        teacher.effects[1] = SPELL_EFFECT_LEARN_SPELL;
        teacher.effect_trigger_spell[1] = 999_999;
        assert_eq!(craft_tooltip(5149, &teacher), CraftTooltip::Spell(999_999));
    }

    #[test]
    fn the_session_end_closes_the_craft_window() {
        let mut app = App::new();
        app.add_plugins(UiCraftPlugin);
        {
            let mut open = app.world_mut().resource_mut::<CraftOpen>();
            open.line = Some(333);
            open.craft_type = 3;
        }

        crate::net::handlers::dispatch(
            app.world_mut(),
            vec![benilla_protocol::SessionEvent::Disconnected {
                reason: "socket".into(),
                end: benilla_protocol::SessionEnd::Lost,
            }],
        );

        let open = app.world().resource::<CraftOpen>();
        assert_eq!((open.line, open.craft_type), (None, 0));
    }
}
