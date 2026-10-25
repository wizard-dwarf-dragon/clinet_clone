//! The spellbook feed: builds the book from the known spells and the `SpellCatalog` ×
//! `SkillLineCatalog` join, behind the stock `SpellBookFrame.xml`. A known spell is booked when
//! [`SpellDisplay::in_spellbook`](benilla_formats::SpellDisplay::in_spellbook) passes (`0x4b25b0`).
//!
//! A spell's tab (`0x4b24f0`) is its skill line, or General (key 0) when the
//! `SkillRaceClassInfo.dbc` lookup (`0x6ddf90`) finds no row for the player's race and class, or
//! one with `SKILL_FLAG_DISPLAY_SORTED` (`0x80`). General comes first, then tabs by
//! `SkillLine.dbc` name (`0x4b3040`, byte order standing in for the enUS collator `0x64a480`);
//! within a tab, name then parsed rank (`0x4b30c0`).
//!
//! Not modelled: which of several admitting `SkillRaceClassInfo` rows `0x6ddf90` picks (the first
//! wins here), and the `SpellLevel` fallback for a digit-less rank (the rank string breaks ties).

use std::collections::{BTreeMap, BTreeSet};

use bevy::prelude::*;

use benilla_formats::{SkillLineCatalog, SpellCatalog};
use benilla_ui::script::{ScriptValue, SpellBookState, SpellSlotView, SpellTabView, UiScript};

use crate::entities::ItemDisplays;
use crate::items::Items;
use crate::net::NetCommands;
use crate::spell::{cast_target, CastCommit, CastLadder, TargetedBind};
use crate::ui_action::{melee_auto_attack_icon, ranged_weapon_icon, PlayerActions, Spells};
use crate::ui_script::{gate, UiInput};
use crate::ui_unit::UnitFeed;
use benilla_assets::{AssetSet, LockRecover, WorldAssets};

/// `SkillLine.dbc` × `SkillLineAbility.dbc`; absent when the data failed to load.
#[derive(Resource)]
pub(crate) struct SkillLines {
    pub(crate) catalog: SkillLineCatalog,
}

/// The General tab, key 0: pinned first, named from the `GENERAL` GlobalString (`0x846910`) with a
/// fixed icon (`GetSpellTabInfo` `0x4b3ce0`); vmangos's `SKILL_NONE` is 0, so no line collides.
const NO_LINE: u32 = 0;

/// Hardcoded in the reference (`0x8468f0`), extensionless for the loader; key 0 has no DBC row.
const GENERAL_TAB_ICON: &str = "Interface\\Icons\\Ability_Kick";

/// Spells learned mid-session, queued for `LEARNED_SPELL_IN_TAB` (event 510). Filled by the learn
/// and rank-up arms (`crate::spell::net`), never the `SMSG_INITIAL_SPELLS` load, which the
/// reference passes with `0x4b25b0`'s live-mutation flag clear. A queue because the event follows
/// the tab re-sort and `SPELLS_CHANGED` (`0x4b2b5a` before `0x4b2b92`).
#[derive(Resource, Default)]
pub(crate) struct LearnedInTab(pub(crate) Vec<u32>);

pub(crate) struct UiSpellbookPlugin;

impl Plugin for UiSpellbookPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<LearnedInTab>()
            .add_systems(Startup, load_skill_lines.after(AssetSet::Open))
            .add_systems(
                Update,
                (
                    // The feed precedes `CooldownEvents`, whose `SPELL_UPDATE_COOLDOWN` makes the
                    // book re-read its cooldowns; the drain follows the input pass, so a click
                    // casts the same frame.
                    feed_spellbook
                        .in_set(UnitFeed)
                        .before(crate::ui_action::CooldownEvents),
                    drain_spell_casts.after(UiInput),
                ),
            );
    }
}

fn load_skill_lines(mut commands: Commands, assets: Option<Res<WorldAssets>>) {
    let Some(assets) = assets else { return };
    let loaded = {
        let mut chain = assets.chain.lock_recover();
        benilla_formats::load_skill_line_catalog(&mut chain)
    };
    match loaded {
        Ok(catalog) => {
            info!(
                "ui_spellbook: {} skill line(s) in the tab catalog",
                catalog.len()
            );
            commands.insert_resource(SkillLines { catalog });
        }
        Err(e) => warn!(
            "ui_spellbook: SkillLine.dbc failed to load — every spell falls into one \
             fallback tab: {e:#}"
        ),
    }
}

/// The feed's memory of what it last pushed, for the `SPELLS_CHANGED` diff.
#[derive(Default)]
struct FeedMemory {
    pushed: SpellBookState,
    /// Counter watches for stores whose lazy resolves defeat `is_changed` (template asks, the
    /// cooldown prune), and for the self store's presence: a despawn flips the weapon icons unseen.
    items_templates: gate::Watch,
    cooldown_epoch: gate::Watch,
    self_present: gate::Watch,
}

fn feed_spellbook(
    script: Option<NonSendMut<UiScript>>,
    actions: Res<PlayerActions>,
    spells: Option<Res<Spells>>,
    skill_lines: Option<Res<SkillLines>>,
    mut inv: crate::items::Inventory,
    items: Res<Items>,
    icons: Option<Res<ItemDisplays>>,
    commands: Res<NetCommands>,
    cooldowns: Res<crate::spell::Cooldowns>,
    clock: Res<crate::ui_script::UiClock>,
    mut memory: Local<crate::ui_script::VmMemo<FeedMemory>>,
    mut learned: ResMut<LearnedInTab>,
) {
    let Some(mut script) = script else {
        return;
    };
    let (memory, vm_reset) = memory.get_reset(&script);
    // The book depends on these inputs alone. `UiClock` is not one: `ui_triple` is frame-stable
    // per arm, and expiry moves the store's `feed_epoch`.
    let objects_moved = inv.changes.moved();
    let templates_moved = memory.items_templates.moved(items.template_epoch());
    let cooldowns_moved = memory.cooldown_epoch.moved(cooldowns.feed_epoch());
    let presence_moved = memory
        .self_present
        .moved(u64::from(!inv.self_store.is_empty()));
    // The frame a timer crosses zero, before the prune moves the epoch.
    let sweep = cooldowns.sweep_pending(clock.anchor);
    let self_changed = !inv.self_changed.is_empty();
    let actions_changed = actions.is_changed();
    let spells_changed = spells.as_ref().is_some_and(|r| r.is_changed());
    let lines_changed = skill_lines.as_ref().is_some_and(|r| r.is_changed());
    // `is_added`: only the load-once icon column is read; the model cache churns every frame.
    let icons_added = icons.as_ref().is_some_and(|r| r.is_added());
    gate::trace(
        "feed_spellbook",
        &[
            ("vm_reset", vm_reset),
            ("objects", objects_moved),
            ("templates", templates_moved),
            ("cooldowns", cooldowns_moved),
            ("sweep", sweep),
            ("presence", presence_moved),
            ("self", self_changed),
            ("actions", actions_changed),
            ("spells", spells_changed),
            ("skill_lines", lines_changed),
            ("icons", icons_added),
            // A queued learn never waits behind a skipped frame.
            ("learned", !learned.0.is_empty()),
        ],
    );
    let gate = gate::Gate::new(
        vm_reset
            || objects_moved
            || templates_moved
            || cooldowns_moved
            || sweep
            || presence_moved
            || self_changed
            || actions_changed
            || spells_changed
            || lines_changed
            || icons_added
            || !learned.0.is_empty(),
    );
    if gate.skip() {
        return;
    }
    // Drained before a later return can strand it; an unresolved id fires nothing, as in 1.12.
    let learned = std::mem::take(&mut learned.0);
    let Some(spells) = spells.as_deref() else {
        return;
    };
    // Race and class drive the General collapse; 0/0 before the descriptor skips it.
    let store = inv.self_store.single().ok();
    let (race, class) = store
        .map(|s| (s.0.unit_race().unwrap_or(0), s.0.unit_class().unwrap_or(0)))
        .unwrap_or((0, 0));
    // The melee auto-attack shows the main-hand weapon, or Spell-Reset unarmed, not its `Temp`.
    let attack_icon = store.map(|s| {
        melee_auto_attack_icon(
            s,
            &spells.forms,
            &inv.objects,
            &items,
            icons.as_deref(),
            &commands,
        )
    });
    // Auto Shot and wand Shoot show the ranged weapon; without one, their own icon.
    let ranged_icon = store
        .and_then(|s| ranged_weapon_icon(s, &inv.objects, &items, icons.as_deref(), &commands));
    let (mut fresh, tab_lines) = build_book(
        &actions.spells,
        &spells.catalog,
        skill_lines.as_deref().map(|s| &s.catalog),
        race,
        class,
        attack_icon,
        ranged_icon,
    );
    // The book's `IsCurrentCast` is `0x4b3600`, not the action bar's `0x4e53a0`, with two arms: a
    // form spell is current while the form byte is its form, and the open trade-skill window, not
    // built. It has no casting-now arm, so a book slot never lights during a cast.
    let form_byte = store.map(|s| s.0.unit_shapeshift_form()).unwrap_or(0);
    if form_byte != 0 {
        for slot in &mut fresh.slots {
            slot.current = spells
                .catalog
                .get(slot.spell_id)
                .is_some_and(|d| d.shapeshift_form == Some(u32::from(form_byte)));
        }
    }
    // Each slot's cooldown (`GetCooldownInfo` `0x6e13e0`: id, category and GCD alike) on the
    // `GetTime` clock, frame-stable per arm, so a running cooldown never churns the diff.
    let (anchor, ui_now) = (clock.anchor, clock.ui_now);
    for slot in &mut fresh.slots {
        let d = spells.catalog.get(slot.spell_id);
        slot.cooldown = cooldowns
            .info(slot.spell_id, 0, d, anchor)
            .ui_triple(anchor, ui_now);
        // The same query's three legs, for nampower's `GetSpellIdCooldown`. Off the same `anchor`
        // as the folded triple above, so the two cannot describe different timers.
        slot.cooldown_legs = crate::ui_script::cooldown_legs_view(
            &cooldowns.legs(slot.spell_id, 0, d, anchor),
            anchor,
            ui_now,
        );
    }
    if fresh != memory.pushed {
        gate.audit("feed_spellbook", "the spellbook snapshot");
        // A checked-ring move fires `CURRENT_SPELL_CAST_CHANGED`, a book change `SPELLS_CHANGED`.
        let ring_moved = fresh.slots.len() != memory.pushed.slots.len()
            || fresh
                .slots
                .iter()
                .zip(&memory.pushed.slots)
                .any(|(a, b)| a.current != b.current);
        let book_changed = fresh.tabs != memory.pushed.tabs
            || fresh.slots.len() != memory.pushed.slots.len()
            || fresh.slots.iter().zip(&memory.pushed.slots).any(|(a, b)| {
                (a.spell_id, &a.name, &a.rank, &a.texture, a.passive)
                    != (b.spell_id, &b.name, &b.rank, &b.texture, b.passive)
            });
        debug!(
            "ui_spellbook: fed {} tab(s), {} spell(s) (book {book_changed}, ring {ring_moved})",
            fresh.tabs.len(),
            fresh.slots.len()
        );
        script.set_spellbook(fresh.clone());
        memory.pushed = fresh;
        if book_changed {
            script.fire_event("SPELLS_CHANGED", vec![]);
        }
        if ring_moved {
            script.fire_event("CURRENT_SPELL_CAST_CHANGED", vec![]);
        }
    }
    // The tab flash after `SPELLS_CHANGED` (`0x4b2b5a` before `0x4b2b92`), outside the diff: the
    // reference fires on the packet, so a re-learn that changes nothing still flashes.
    fire_tab_flashes(
        &mut script,
        &learned,
        &tab_lines,
        spells,
        skill_lines.as_deref().map(|s| &s.catalog),
        race,
        class,
    );
}

/// Fire `LEARNED_SPELL_IN_TAB` with the 1-based index of each learned spell's tab in the strip
/// `build_book` just published (`0x4b2b86 inc edi`), which `SpellBookFrame.lua:81` flashes. The
/// reference's three early returns (`0x4b2911`, `0x4b2944`, `0x4b29c4`) are `in_spellbook`.
fn fire_tab_flashes(
    script: &mut UiScript,
    learned: &[u32],
    tab_lines: &[u32],
    spells: &Spells,
    skill_lines: Option<&SkillLineCatalog>,
    race: u8,
    class: u8,
) {
    for &spell_id in learned {
        let Some(index) = tab_flash_index(spell_id, tab_lines, spells, skill_lines, race, class)
        else {
            continue;
        };
        debug!("ui_spellbook: spell {spell_id} landed in tab {index} — flash");
        script.fire_event("LEARNED_SPELL_IN_TAB", vec![ScriptValue::Int(index)]);
    }
}

/// The 1-based index of `spell_id`'s tab in `tab_lines`; `None` for an unbooked spell.
fn tab_flash_index(
    spell_id: u32,
    tab_lines: &[u32],
    spells: &Spells,
    skill_lines: Option<&SkillLineCatalog>,
    race: u8,
    class: u8,
) -> Option<i64> {
    if !spells
        .catalog
        .get(spell_id)
        .is_some_and(|d| d.in_spellbook())
    {
        return None;
    }
    let tab = skill_lines.map_or(NO_LINE, |c| c.spell_tab(spell_id, race, class));
    let index = tab_lines.iter().position(|&l| l == tab)?;
    Some(index as i64 + 1)
}

/// Build the book, and the skill-line id behind each published tab in order, for
/// [`LearnedInTab`]'s index: one tab ordering, never recomputed.
fn build_book(
    known: &BTreeSet<u32>,
    catalog: &SpellCatalog,
    skill_lines: Option<&SkillLineCatalog>,
    race: u8,
    class: u8,
    attack_icon: Option<String>,
    ranged_icon: Option<String>,
) -> (SpellBookState, Vec<u32>) {
    let mut by_line: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for &spell_id in known {
        // The add-gate (module doc); a spell missing from `Spell.dbc` is dropped too.
        if !catalog.get(spell_id).is_some_and(|d| d.in_spellbook()) {
            continue;
        }
        // The tab after the General collapse; with no skill-line catalog, General.
        let tab = skill_lines
            .map(|c| c.spell_tab(spell_id, race, class))
            .unwrap_or(NO_LINE);
        by_line.entry(tab).or_default().push(spell_id);
    }

    // General first with its fixed name and icon, then by `SkillLine.dbc` name; an unresolved
    // line reads "General" with no icon.
    let mut lines: Vec<(u32, String, Option<String>, Vec<u32>)> = by_line
        .into_iter()
        .map(|(line_id, spell_ids)| {
            let (name, texture) = if line_id == NO_LINE {
                ("General".to_string(), Some(GENERAL_TAB_ICON.to_string()))
            } else {
                match skill_lines.and_then(|c| c.line(line_id)) {
                    Some(info) => (info.name.clone(), info.icon.clone()),
                    None => ("General".to_string(), None),
                }
            };
            (line_id, name, texture, spell_ids)
        })
        .collect();
    lines.sort_by(|a, b| (a.0 != NO_LINE).cmp(&(b.0 != NO_LINE)).then(a.1.cmp(&b.1)));

    let mut tabs = Vec::with_capacity(lines.len());
    let mut tab_lines = Vec::with_capacity(lines.len());
    let mut slots = Vec::new();
    for (line_id, name, texture, mut spell_ids) in lines {
        tab_lines.push(line_id);
        spell_ids.sort_by_key(|&a| spell_sort_key(catalog, a));
        let offset = slots.len() as u32;
        let num_spells = spell_ids.len() as u32;
        for spell_id in spell_ids {
            let d = catalog.get(spell_id);
            // Keyed on the effect type, as the action bar's substitution is.
            let texture = if d.is_some_and(|d| d.is_melee_auto_attack()) {
                attack_icon
                    .clone()
                    .or_else(|| d.and_then(|d| d.icon.clone()))
            } else if d.is_some_and(|d| d.ranged_icon_substitution()) {
                // Without a ranged weapon, or with a thrown one, the spell's own (`0x4e6990`).
                ranged_icon
                    .clone()
                    .or_else(|| d.and_then(|d| d.icon.clone()))
            } else {
                d.and_then(|d| d.icon.clone())
            };
            slots.push(SpellSlotView {
                spell_id,
                // Both cooldown fields are filled by the one walk below, which is where the
                // `anchor` lives; this is the slot's identity only.
                cooldown_legs: benilla_ui::script::CooldownLegsView::default(),
                name: d.map(|d| d.name.clone()).unwrap_or_default(),
                rank: d.and_then(|d| d.rank.clone()),
                texture,
                passive: d.is_some_and(|d| d.passive),
                // Stamped by the feed after the build, from live state.
                current: false,
                cooldown: None,
                // `GetSpellAutocast` answers (nil, nil) for the player book, and a known spell has
                // no packed word.
                autocast: None,
                packed: 0,
            });
        }
        tabs.push(SpellTabView {
            name,
            texture,
            offset,
            num_spells,
        });
    }
    (SpellBookState { tabs, slots }, tab_lines)
}

/// `0x4b30c0`'s tail: name, then the parsed rank number, then the rank string. The rank is the
/// first digit run of `NameSubtext` (`0x4b3c30`), so any localized prefix parses.
fn spell_sort_key(catalog: &SpellCatalog, spell_id: u32) -> (String, u32, String) {
    let d = catalog.get(spell_id);
    spell_sort_key_of(
        d.map(|d| d.name.as_str()).unwrap_or_default(),
        d.and_then(|d| d.rank.as_deref()),
    )
}

/// [`spell_sort_key`] over a resolved `(name, rank)`, shared with the pet book: `0x4b2fd0` sorts
/// both books with `0x4b30c0`.
pub(crate) fn spell_sort_key_of(name: &str, rank: Option<&str>) -> (String, u32, String) {
    let rank_str = rank.unwrap_or_default().to_string();
    (name.to_string(), leading_number(&rank_str), rank_str)
}

/// The first ASCII digit run as a number, else 0: the reference's rank parse (`0x4b3c30`).
fn leading_number(s: &str) -> u32 {
    s.chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit())
        .fold(None::<u32>, |acc, c| {
            Some(acc.unwrap_or(0) * 10 + c.to_digit(10).unwrap())
        })
        .unwrap_or(0)
}

/// Drain `take_spell_casts` through the cast tail the action bar uses, and SuperWoW's two
/// targeted forms — `take_mouseover_spell_casts` (`CastSpellByName(name, "CLICK")`) at the
/// `"mouseover"` unit, and `take_unit_spell_casts` (`CastSpellByName(name, "<unit>")`) at a guid
/// the VM resolved — bypassing `targeting.selection` entirely so the player's own target is
/// untouched: the same commit a world click on a unit takes. Folded into this one system, not a sibling: a
/// second system over `CastLadder` would share its resources with every other cast-send system
/// in an order the ambiguity gate has no way to know is safe.
fn drain_spell_casts(
    script: Option<NonSendMut<UiScript>>,
    targeting: cast_target::CastTargeting,
    hovered: Option<Res<crate::target::Hovered>>,
    // nampower's queue slots and the running channel ride `CastLadder` now that **every** press
    // can land in a slot (`np_press.rs`): a system holding either beside the ladder would reach
    // the same resource twice, which Bevy answers with a run-time panic.
    mut ladder: CastLadder,
    // nampower's `DisenchantAll` run, driven from here for the same reason: it sends casts.
    mut disenchant: ResMut<crate::spell::disenchant::DisenchantRun>,
    items: Res<crate::items::Items>,
) {
    let Some(mut script) = script else {
        return;
    };
    for spell_id in script.take_mouseover_spell_casts() {
        let Some(guid) = hovered.as_ref().and_then(|h| h.guid) else {
            debug!("ui_spellbook: CLICK cast {spell_id} — no mouseover unit");
            continue;
        };
        ladder.commit_targeted(spell_id, CastCommit::Spell, TargetedBind::Unit(guid));
    }
    // SuperWoW's `CastSpellByName(name, "<unit>")`: the same commit, at a guid the VM already
    // resolved — pfUI's `/castfocus` and `/castmouseover`, Decursive's cure-at-guid, BigWigs'
    // spell requests. The player's own selection is untouched, as with `"CLICK"` above.
    for (spell_id, guid) in script.take_unit_spell_casts() {
        ladder.commit_targeted(spell_id, CastCommit::Spell, TargetedBind::Unit(guid));
    }
    for spell_id in script.take_spell_casts() {
        // `CastSpell`'s two cancel forks (`0x4b3300`), in order: the active-action toggle
        // (`0x4b36f0`), then the form match (`0x4b348b`), which `UseAction` lacks, with its silent
        // no-op (`0x4b35cf`).
        if let (Some(sp), Some(store)) =
            (ladder.spells.as_ref(), targeting.self_store.iter().next())
        {
            if let Some(d) = sp.catalog.get(spell_id) {
                if crate::ui_action::toggle::active_action_toggle(spell_id, d, store) {
                    debug!("ui_spellbook: cast {spell_id} re-pressed — aura cancels");
                    let _ = ladder
                        .commands
                        .0
                        .send(crate::net::ClientCommand::CancelAura { spell_id });
                    continue;
                }
                let form = store.0.unit_shapeshift_form();
                let row = sp.forms.get(&u32::from(form));
                match crate::ui_action::toggle::form_recast_disposition(d, form, row) {
                    Some(true) => {
                        debug!("ui_spellbook: cast {spell_id} — the active form cancels");
                        let _ = ladder
                            .commands
                            .0
                            .send(crate::net::ClientCommand::CancelAura { spell_id });
                        continue;
                    }
                    Some(false) => {
                        debug!("ui_spellbook: cast {spell_id} — non-cancelable form, silent no-op");
                        continue;
                    }
                    None => {}
                }
            }
        }
        debug!(
            "ui_spellbook: cast {spell_id} (target {:?})",
            targeting.selection.guid
        );
        ladder.send(spell_id, &targeting.context(), CastCommit::Spell);
    }
    // nampower's `CastSpellNoQueue` / `CastSpellByNameNoQueue`: the same tail as the ordinary
    // cast above, through the ladder entry that skips the press queue. The toggle forks are not
    // repeated — those read the press as a *toggle*, and a macro saying "cast this, do not queue
    // it" has asked for a cast.
    for spell_id in script.take_no_queue_spell_casts() {
        debug!("ui_spellbook: no-queue cast {spell_id}");
        ladder.send_now(spell_id, &targeting.context(), CastCommit::Spell);
    }
    drain_spell_queue(&mut script, &targeting, &mut ladder);
    drive_disenchant(
        &mut script,
        &targeting,
        &mut ladder,
        &mut disenchant,
        &items,
    );
}

/// Take nampower's queue requests, pop whatever is sendable, and run the scripts behind it.
///
/// **The pop's gate is the same question the send path would ask**, checked here rather than let
/// the ladder refuse: a refusal pushes a red error line, and a queued spell that is merely *not
/// yet* sendable has nothing to report. So this tests the two conditions the ladder would refuse
/// on — a guarding cast in flight, and the spell's own cooldown — and leaves the entry alone
/// otherwise. Everything else (reagents, range, power, form) is left to the ladder, because those
/// are real refusals a player should see.
///
/// The three slots pop in the order upstream's own event codes list them, and each on its own
/// condition:
///
/// - **non-GCD** as soon as no cast guards. It costs no global cooldown, so waiting for one would
///   be waiting for something it does not use.
/// - **normal** when no cast guards *and* the global cooldown has run out. This is the slot the
///   queue exists for.
/// - **on-swing** when no cast guards. Such a spell never occupies the cast slot itself (the
///   server holds it on `CURRENT_MELEE_SPELL`), so the GCD is not its gate either.
///
/// Scripts run **after** the slots, and only once every slot is empty — "after queued spells",
/// which is `SuperCleveRoidMacros`' own words for what it uses `QueueScript` for.
fn drain_spell_queue(
    script: &mut UiScript,
    targeting: &cast_target::CastTargeting,
    ladder: &mut CastLadder,
) {
    use crate::spell::queue::Kind;

    let now = std::time::Instant::now();

    // `ChannelStopCastingNextTick`: armed on the frame it was called, sent on the next. The delay
    // is the point — see the binding.
    if script.take_channel_stops() > 0 {
        ladder.queue.request_channel_stop();
    } else if ladder.queue.take_channel_stop() {
        if let Some(spell_id) = ladder.channel.current(now) {
            debug!("spell-queue: stopping the channel of {spell_id} (next tick)");
            let _ = ladder
                .commands
                .0
                .send(crate::net::ClientCommand::CancelChannelling { spell_id });
        }
    }

    // The requests, resolved once here: a name becomes a spell id through the player's own book,
    // which is the same walk `CastSpellByName` makes, so one rank cannot be queued and another
    // cast.
    let in_flight_until = ladder.pending.guard_ends();
    for request in script.take_queue_requests() {
        match request {
            benilla_ui::script::QueueRequest::Spell { name, priority } => {
                let book = script.spellbook();
                let Some(spell_id) =
                    benilla_ui::script::resolve_spell_by_name(&book, &name).map(|s| s.spell_id)
                else {
                    debug!("spell-queue: {name:?} is not a spell in the book — not queued");
                    continue;
                };
                let kind = Kind::of(ladder.spells.as_ref().and_then(|s| s.catalog.get(spell_id)));
                debug!(
                    "spell-queue: queueing {spell_id} ({name:?}) as {kind:?}, priority {priority}"
                );
                ladder.queue.queue(spell_id, kind, now, in_flight_until);
            }
            benilla_ui::script::QueueRequest::Script { chunk, priority } => {
                ladder.queue.queue_script(chunk, priority, now);
            }
        }
    }

    // The pop. `in_flight` is the ladder's own guard test, so a queued spell waits exactly as
    // long as a press would have been refused for.
    //
    // A running **channel** holds every slot back too. That gate is new with the
    // press-interception half: an explicit `QueueSpellByName` could only ever be popped into a
    // channel by a macro that asked for it, where a held *press* made mid-channel is the ordinary
    // case, and sending it before the channel ends would cancel the channel server-side — the
    // player's own press interrupting their own cast, which is not what holding it meant.
    //
    // The channel's trimmed end, not `current(now)`: that one carries two seconds of slack for a
    // lost `MSG_CHANNEL_UPDATE(0)`, so popping on it would fire a held press a round trip — and
    // then some — after the channel really finished. `NP_ChannelLatencyReductionPercentage` is
    // read here for the same reason the admission reads it, and from the same place.
    let channel_until = ladder.np.channel_guard_until(
        &ladder.channel,
        crate::net::measured_latency_ms(&ladder.ping),
        now,
    );
    let gcd_until = ladder.cooldowns.gcd(now).map(|(start, dur)| start + dur);
    let guarded = ladder.pending.in_flight(now) || channel_until.is_some();
    let gcd_running = gcd_until.is_some();

    // The expiry, with the guard end the entries' windows are measured from. Every guard, not
    // just the cast: a press held through a cast whose global cooldown then outlasts the window
    // must not be dropped a moment before the cooldown lets it fire.
    let guard_until = [
        ladder.pending.guard_ends().filter(|_| guarded),
        channel_until,
        gcd_until,
    ]
    .into_iter()
    .flatten()
    .max();
    ladder.queue.expire(now, guard_until);
    // Decided first and sent after, because a send borrows the whole ladder where a slot read
    // borrows one field of it.
    let mut popped: Vec<u32> = Vec::new();
    for (kind, ready) in [
        (Kind::NonGcd, !guarded),
        (Kind::Normal, !guarded && !gcd_running),
        (Kind::OnSwing, !guarded),
    ] {
        if !ready {
            continue;
        }
        // `ready` and not `peek`: a retry's hold (`NP_RetryServerRejectedSpells`) must keep the
        // cooldown test below from reading it as "cold now, drop it" a millisecond after the
        // server refused it.
        if !ladder.queue.ready(kind, now) {
            continue;
        }
        let Some(spell_id) = ladder.queue.peek(kind) else {
            continue;
        };
        // The spell's own cooldown, which `NP_QueueSpellsOnCooldown` governs: off, an entry whose
        // spell is cold is dropped rather than held, because holding it means firing the moment
        // the cooldown ends — which is a cast the player asked for a long time ago.
        let def = ladder.spells.as_ref().and_then(|s| s.catalog.get(spell_id));
        if ladder.cooldowns.not_ready(spell_id, 0, def, now) {
            if ladder.queue.allows_on_cooldown() {
                continue;
            }
            debug!("spell-queue: dropping {spell_id} — on cooldown, and NP_QueueSpellsOnCooldown is off");
            ladder.queue.discard(kind, now);
            continue;
        }
        let Some(spell_id) = ladder.queue.pop(kind, now) else {
            continue;
        };
        debug!("spell-queue: popping {kind:?} spell {spell_id}");
        popped.push(spell_id);
    }
    for spell_id in popped {
        // `send_now`, not `send`: a pop that could be held again is a loop that never casts
        // anything. Nothing guards at this point, so the press rules would answer "send" anyway —
        // this says so at the call rather than relying on that staying true.
        ladder.send_now(spell_id, &targeting.context(), CastCommit::Spell);
    }

    // The period line, at `info` — the only one this half of the client writes above `debug`, and
    // the reason is [`crate::spell::queue::Tally`]: without it a whole session cannot say whether
    // a press was ever held. The knobs ride along because a line of zeroes is its own diagnosis:
    // that is what a resource whose `Default` was derived looks like in play, which is exactly how
    // the queue came to do nothing on the day it was committed.
    if let Some(t) = ladder.queue.take_report(now) {
        info!(
            "np-press: {} held, {} sent, {} dropped, {} retried, {} fell through, {} channels cut \
             — windows {}/{}/{}/{} ms, buffers {}/{} ms",
            t.held,
            t.sent,
            t.dropped,
            t.retried,
            t.fell_through,
            t.interrupted,
            ladder.np.window_spell_ms(),
            ladder.np.window_channel_ms(),
            ladder.np.window_cooldown_ms(),
            ladder.np.window_targeting_ms(),
            ladder.np.buffer_ms(),
            ladder.np.buffer_non_gcd_ms(),
        );
    }

    // The scripts, once every **spell** slot is empty — "after queued spells", which is
    // `SuperCleveRoidMacros`' own words for what it uses `QueueScript` for.
    if ladder.queue.no_spells_waiting() {
        for chunk in ladder.queue.take_ready_scripts() {
            debug!(
                "spell-queue: running a queued script ({} bytes)",
                chunk.len()
            );
            crate::ui_script::run_or_warn(script, &chunk);
        }
    }

    for (code, spell_id) in ladder.queue.take_events() {
        script.fire_event(
            "SPELL_QUEUE_EVENT",
            vec![
                benilla_ui::script::ScriptValue::Int(code),
                benilla_ui::script::ScriptValue::Int(i64::from(spell_id)),
            ],
        );
    }
}

/// Drive nampower's `DisenchantAll` run: start what Lua asked for, then take one step.
///
/// The step machine is `spell/disenchant.rs`; this supplies the two things it cannot have — the
/// bag walk and the cast send — and prints upstream's own chat lines.
///
/// **The precondition is checked once, at the start**: Disenchant has to be in the player's book,
/// which is upstream's `You do not have the Disenchant spell`. Checked here rather than left to
/// the ladder because the ladder's refusal is a red error line per attempt, and the honest answer
/// to "disenchant everything" from someone who cannot disenchant is one line, now.
fn drive_disenchant(
    script: &mut UiScript,
    targeting: &cast_target::CastTargeting,
    ladder: &mut CastLadder,
    run: &mut crate::spell::disenchant::DisenchantRun,
    items: &crate::items::Items,
) {
    use crate::spell::disenchant::{Filter, Step, DISENCHANT};

    for ask in script.take_disenchant_asks() {
        if !script
            .spellbook()
            .slots
            .iter()
            .any(|s| s.spell_id == DISENCHANT)
        {
            // Upstream's own line, through the chat frame rather than the error line: it is an
            // answer to a command, not a failed cast.
            crate::ui_script::run_or_warn(
                script,
                r#"DEFAULT_CHAT_FRAME:AddMessage("You do not have the Disenchant spell")"#,
            );
            continue;
        }
        match Filter::parse(&ask.filter) {
            Some(filter) => run.start(filter, ask.include_soulbound),
            None => debug!("disenchant: {:?} names nothing — not started", ask.filter),
        }
    }
    if !run.running() {
        return;
    }

    let now = std::time::Instant::now();
    let Some(store) = targeting.self_store.iter().next() else {
        // Upstream's `No player unit, stopping disenchant`.
        run.stop("no player unit, stopping disenchant");
        return;
    };
    // Is this guid still in a bag? The run's success test — a disenchanted item leaves.
    let still_there = |guid: u64| {
        (0i64..=4).any(|bag| {
            (0u8..=35).any(|slot| {
                crate::ui_items::slot_guid(&store.0, bag, slot, &ladder.objects) == Some(guid)
            })
        })
    };
    // The next matching item, ascending bag then ascending slot — the order the reference's own
    // inventory walk takes, and so the order a player reads their bags in.
    let next = |filter: &Filter, include_soulbound: bool| {
        (0i64..=4).find_map(|bag| {
            (0u8..=35).find_map(|slot| {
                let guid = crate::ui_items::slot_guid(&store.0, bag, slot, &ladder.objects)?;
                let fields = ladder.objects.object(guid)?;
                let entry = fields.object_entry()?;
                // `ITEM_FIELD_FLAGS & 1` is bound-at-runtime, the same bit the tooltip's
                // Soulbound line reads.
                if !include_soulbound && fields.item_flags().unwrap_or(0) & 1 != 0 {
                    return None;
                }
                // An unresolved template is skipped rather than cast at: upstream's `Invalid
                // item, stopping disenchant` is about a bad slot, and a template still in flight
                // is not bad — it is not here yet, and the next frame will have it.
                let t = items.template_cached(entry)?;
                filter
                    .takes(entry, t.quality, &t.name)
                    .then_some((guid, bag, u32::from(slot) + 1))
            })
        })
    };

    match run.advance(now, ladder.pending.in_flight(now), still_there, next) {
        Step::Idle | Step::Waiting => {}
        Step::Stop(chat) => crate::ui_script::run_or_warn(script, chat),
        Step::Cast { guid, bag, slot } => {
            crate::ui_script::run_or_warn(
                script,
                &crate::spell::disenchant::chat_disenchanting(bag, slot),
            );
            debug!("disenchant: casting at item {guid:#x} (bag {bag}, slot {slot})");
            ladder.commit_targeted(DISENCHANT, CastCommit::Spell, TargetedBind::Item(guid));
            run.armed(guid, now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use benilla_formats::SpellDisplay;
    use std::collections::HashMap;

    /// The whole press-queue cycle through the real drain: a press held by nampower's queue is
    /// **sent** once the guard clears, and sent exactly once.
    ///
    /// Worth the setup, because the failure this guards against is the one a player would hit and
    /// not be able to describe — a keypress that produced no packet, no error line and no cast.
    /// Every other test of the queue proves a decision; this proves the press comes back out.
    #[test]
    fn a_press_the_queue_held_is_sent_when_the_guard_clears_and_sent_once() {
        use crate::spell::queue::{Kind, SpellQueue};
        use benilla_protocol::messages::ObjectType;
        use benilla_protocol::ObjectFields;
        use bevy::ecs::system::RunSystemOnce;
        use std::time::Instant;

        const FROSTBOLT: u32 = 116;
        const FIREBALL: u32 = 133;

        let (tx, rx) = crossbeam_channel::unbounded();
        let mut app = App::new();
        app.insert_resource(crate::net::NetCommands(tx))
            .init_resource::<crate::target::Selection>()
            .init_resource::<crate::net::GuidIndex>()
            .init_resource::<crate::net::SelfGuid>()
            .init_resource::<crate::spell::AutoSelfCast>()
            .init_resource::<crate::net::Reputations>()
            .init_resource::<crate::spell::PendingCast>()
            .init_resource::<crate::spell::QueuedMeleeSpell>()
            .init_resource::<crate::spell::Cooldowns>()
            .init_resource::<crate::spell::SpellModifiers>()
            .init_resource::<crate::ui_action::CastErrors>()
            .init_resource::<crate::spell::AutoRepeatActive>()
            .init_resource::<crate::ui_tradeskill::TradeSkillOpens>()
            .init_resource::<crate::spell::SpellTargeting>()
            .init_resource::<crate::ui_self_cast::SelfCastSends>()
            .init_resource::<crate::spell::disenchant::DisenchantRun>()
            .init_resource::<crate::items::Items>()
            .init_resource::<crate::spell::ActiveChannel>()
            .init_resource::<crate::net::PingShared>()
            .insert_resource(crate::spell::np_press::PressRules::default())
            .insert_resource(SpellQueue::default())
            .add_message::<crate::creature_anim::SheathRequest>();
        // Two ordinary cast-time spells, so the press lands in the Normal slot.
        let mut spells = crate::ui_action::Spells::empty_for_tests();
        spells.catalog = benilla_formats::SpellCatalog::from_displays(HashMap::from([
            (
                FROSTBOLT,
                SpellDisplay {
                    start_recovery_ms: 1_500,
                    start_recovery_category: 133,
                    ..Default::default()
                },
            ),
            (
                FIREBALL,
                SpellDisplay {
                    start_recovery_ms: 1_500,
                    start_recovery_category: 133,
                    ..Default::default()
                },
            ),
        ]));
        app.insert_resource(spells);
        app.world_mut().spawn((
            crate::net::SelfPlayer,
            crate::net::ObjectStore(
                ObjectFields::from_pairs(&[(22, 100), (28, 100)]).into_created(ObjectType::Player),
            ),
            Transform::default(),
        ));

        // A Fireball in flight, and a Frostbolt pressed into it: `send` is the ladder a bar press
        // takes, so this is the player's own keypress and not a back door into the slot.
        let t0 = Instant::now();
        app.world_mut()
            .resource_mut::<crate::spell::PendingCast>()
            .arm(FIREBALL, t0, 3_000, true, 55);
        app.world_mut()
            .run_system_once(
                move |mut ladder: crate::spell::CastLadder, t: cast_target::CastTargeting| {
                    ladder.send(FROSTBOLT, &t.context(), CastCommit::Spell);
                },
            )
            .expect("the ladder runs as a one-shot system");
        assert!(rx.try_recv().is_err(), "nothing on the wire: it was held");
        assert_eq!(
            app.world().resource::<SpellQueue>().peek(Kind::Normal),
            Some(FROSTBOLT)
        );
        assert!(app
            .world()
            .resource::<crate::ui_action::CastErrors>()
            .0
            .is_empty());

        // The drain with the guard still up sends nothing — a held press must not leak out early.
        let script = benilla_ui::script::UiScript::new().expect("a VM");
        app.insert_non_send_resource(script);
        app.world_mut()
            .run_system_once(drain_spell_casts)
            .expect("the drain runs as a one-shot system");
        assert!(
            rx.try_recv().is_err(),
            "the Fireball still guards, so the slot stays full"
        );
        assert_eq!(
            app.world().resource::<SpellQueue>().peek(Kind::Normal),
            Some(FROSTBOLT)
        );

        // The server answers the Fireball; now the drain pops.
        app.world_mut()
            .resource_mut::<crate::spell::PendingCast>()
            .clear_if(FIREBALL);
        app.world_mut()
            .run_system_once(drain_spell_casts)
            .expect("the drain runs as a one-shot system");
        assert!(
            matches!(
                rx.try_recv(),
                Ok(crate::net::ClientCommand::CastSpell { spell_id, .. }) if spell_id == FROSTBOLT
            ),
            "the held press reached the wire by itself — no second keypress needed"
        );
        assert_eq!(
            app.world().resource::<SpellQueue>().peek(Kind::Normal),
            None,
            "and the slot is empty"
        );

        // Once. The pop re-armed the guard for the Frostbolt, and a second drain must not find
        // anything to send — a pop that could be re-queued is a loop that casts forever.
        app.world_mut()
            .run_system_once(drain_spell_casts)
            .expect("the drain runs as a one-shot system");
        assert!(rx.try_recv().is_err(), "exactly one packet for one press");
    }

    /// The same cycle with the **global cooldown** as the only guard, which is what a class with
    /// no cast bar presses into all day — and the half the test above cannot see, because it arms
    /// `PendingCast` by hand and so never starts a GCD at all.
    ///
    /// Two presses of one instant, 1.5 s apart in play: the second is held while the global
    /// cooldown runs and sent when it ends. A `send` that fell through here would reach the
    /// server during its own global cooldown and come back "Not yet recovered" — an error line
    /// for a press the queue exists to absorb.
    #[test]
    fn a_press_made_during_the_global_cooldown_is_held_and_sent_when_it_ends() {
        use crate::spell::queue::{Kind, SpellQueue};
        use benilla_protocol::messages::ObjectType;
        use benilla_protocol::ObjectFields;
        use bevy::ecs::system::RunSystemOnce;
        use std::time::{Duration, Instant};

        /// Sunder Armor rank 1, whose row on this realm is a global cooldown and nothing else
        /// (`rec=0 cat=0 catrec=0 gcdcat=133 gcd=1500`, measured off its own `Spell.dbc`). The
        /// GCD here is 120 ms so the test can wait it out.
        const SUNDER: u32 = 7386;
        const GCD_MS: u32 = 120;

        let (tx, rx) = crossbeam_channel::unbounded();
        let mut app = App::new();
        app.insert_resource(crate::net::NetCommands(tx))
            .init_resource::<crate::target::Selection>()
            .init_resource::<crate::net::GuidIndex>()
            .init_resource::<crate::net::SelfGuid>()
            .init_resource::<crate::spell::AutoSelfCast>()
            .init_resource::<crate::net::Reputations>()
            .init_resource::<crate::spell::PendingCast>()
            .init_resource::<crate::spell::QueuedMeleeSpell>()
            .init_resource::<crate::spell::Cooldowns>()
            .init_resource::<crate::spell::SpellModifiers>()
            .init_resource::<crate::ui_action::CastErrors>()
            .init_resource::<crate::spell::AutoRepeatActive>()
            .init_resource::<crate::ui_tradeskill::TradeSkillOpens>()
            .init_resource::<crate::spell::SpellTargeting>()
            .init_resource::<crate::ui_self_cast::SelfCastSends>()
            .init_resource::<crate::spell::disenchant::DisenchantRun>()
            .init_resource::<crate::items::Items>()
            .init_resource::<crate::spell::ActiveChannel>()
            .init_resource::<crate::net::PingShared>()
            .insert_resource(crate::spell::np_press::PressRules::default())
            .insert_resource(SpellQueue::default())
            .add_message::<crate::creature_anim::SheathRequest>();
        let mut spells = crate::ui_action::Spells::empty_for_tests();
        spells.catalog = benilla_formats::SpellCatalog::from_displays(HashMap::from([(
            SUNDER,
            SpellDisplay {
                start_recovery_ms: GCD_MS,
                start_recovery_category: 133,
                ..Default::default()
            },
        )]));
        app.insert_resource(spells);
        app.world_mut().spawn((
            crate::net::SelfPlayer,
            crate::net::ObjectStore(
                ObjectFields::from_pairs(&[(22, 100), (28, 100)]).into_created(ObjectType::Player),
            ),
            Transform::default(),
        ));
        let script = benilla_ui::script::UiScript::new().expect("a VM");
        app.insert_non_send_resource(script);

        let press = |app: &mut App| {
            app.world_mut()
                .run_system_once(
                    move |mut ladder: crate::spell::CastLadder, t: cast_target::CastTargeting| {
                        ladder.send(SUNDER, &t.context(), CastCommit::Spell);
                    },
                )
                .expect("the ladder runs as a one-shot system");
        };

        // The first press: nothing guards, so it goes out — and the commit starts the GCD, the
        // way a real cast does (`start_gcd` at the foot of the send).
        let t0 = Instant::now();
        press(&mut app);
        assert!(
            matches!(
                rx.try_recv(),
                Ok(crate::net::ClientCommand::CastSpell { spell_id, .. }) if spell_id == SUNDER
            ),
            "the first press is an ordinary cast"
        );
        assert!(
            app.world()
                .resource::<crate::spell::Cooldowns>()
                .gcd(t0)
                .is_some(),
            "the commit armed the global cooldown — without this the test proves nothing"
        );

        // The second press, with the GCD running and the cast's own 55 ms guard long gone. The
        // reference refuses this with 0x3c; nampower holds it.
        std::thread::sleep(Duration::from_millis(60));
        press(&mut app);
        assert!(rx.try_recv().is_err(), "nothing on the wire: it was held");
        assert_eq!(
            app.world().resource::<SpellQueue>().peek(Kind::Normal),
            Some(SUNDER),
            "a press made during the global cooldown belongs in the slot, not on the wire"
        );
        assert!(
            app.world()
                .resource::<crate::ui_action::CastErrors>()
                .0
                .is_empty(),
            "and it raises no error line"
        );

        // A drain while the GCD still runs leaves it there.
        app.world_mut()
            .run_system_once(drain_spell_casts)
            .expect("the drain runs as a one-shot system");
        assert!(rx.try_recv().is_err(), "the GCD still guards");
        assert_eq!(
            app.world().resource::<SpellQueue>().peek(Kind::Normal),
            Some(SUNDER),
            "and the entry is neither sent nor dropped while it waits"
        );

        // The GCD ends; the next drain sends it, once.
        std::thread::sleep(Duration::from_millis(GCD_MS as u64));
        app.world_mut()
            .run_system_once(drain_spell_casts)
            .expect("the drain runs as a one-shot system");
        assert!(
            matches!(
                rx.try_recv(),
                Ok(crate::net::ClientCommand::CastSpell { spell_id, .. }) if spell_id == SUNDER
            ),
            "the held press reached the wire when the global cooldown ended"
        );
        assert_eq!(
            app.world().resource::<SpellQueue>().peek(Kind::Normal),
            None
        );
        app.world_mut()
            .run_system_once(drain_spell_casts)
            .expect("the drain runs as a one-shot system");
        assert!(rx.try_recv().is_err(), "exactly one packet for one press");
    }

    #[test]
    fn leading_number_scans_the_first_digit_run() {
        assert_eq!(leading_number("Rank 1"), 1);
        assert_eq!(leading_number("Rank 10"), 10);
        assert_eq!(leading_number("Rank 2"), 2);
        assert_eq!(leading_number(""), 0);
        assert_eq!(leading_number("Racial"), 0); // digit-less: the reference uses SpellLevel
        assert_eq!(leading_number("Apprentice"), 0);
    }

    /// A minimal `SpellDisplay`: `attributes` drives the gate, `rank` the sort.
    fn spell(name: &str, rank: Option<&str>, attributes: u32) -> SpellDisplay {
        SpellDisplay {
            name: name.into(),
            rank: rank.map(Into::into),
            attributes,
            passive: attributes & 0x40 != 0,
            ..Default::default()
        }
    }

    /// With no skill-line catalog every booked spell is in General, index 1 (`0x4b2b86 inc edi`).
    #[test]
    fn the_flash_index_is_one_based_into_the_published_tab_strip() {
        let mut map = HashMap::new();
        map.insert(133, spell("Fireball", Some("Rank 2"), 0x10000));
        map.insert(668, spell("Language: Common", None, 0x80)); // DO_NOT_DISPLAY
        map.insert(818, spell("Cooking", None, 0x20)); // IS_TRADESKILL
        let mut castbar = spell("Some Castbar Spell", None, 0);
        castbar.cast_ui = 2;
        map.insert(1234, castbar);
        let catalog = SpellCatalog::from_displays(map);
        let known: BTreeSet<u32> = [133, 668, 818, 1234].into_iter().collect();
        let (book, tab_lines) = build_book(&known, &catalog, None, 1, 1, None, None);

        assert_eq!(
            tab_lines.len(),
            book.tabs.len(),
            "one line id per published tab"
        );
        assert_eq!(tab_lines, vec![NO_LINE], "General is the only tab here");

        let spells = Spells {
            catalog,
            ..Spells::empty_for_tests()
        };
        assert_eq!(
            tab_flash_index(133, &tab_lines, &spells, None, 1, 1),
            Some(1),
            "a booked spell flashes its tab, 1-based"
        );

        // The reference's three returns before `0x4b2b92`, the book add-gate.
        for (id, why) in [
            (668u32, "DO_NOT_DISPLAY returns at 0x4b2911"),
            (818, "IS_TRADESKILL returns at 0x4b2944"),
            (1234, "castUI > 0 returns at 0x4b29c4"),
        ] {
            assert_eq!(
                tab_flash_index(id, &tab_lines, &spells, None, 1, 1),
                None,
                "{why}"
            );
        }

        assert_eq!(
            tab_flash_index(99999, &tab_lines, &spells, None, 1, 1),
            None,
            "an id with no Spell.dbc record flashes nothing"
        );
    }

    /// Shown spells sort name then rank, and General takes the fixed name and icon.
    #[test]
    fn build_book_gates_hidden_spells_and_pins_general() {
        let mut map = HashMap::new();
        map.insert(133, spell("Fireball", Some("Rank 2"), 0x10000));
        map.insert(145, spell("Fireball", Some("Rank 1"), 0x10000)); // out-of-order rank
        map.insert(2136, spell("Fire Blast", Some("Rank 1"), 0x0));
        map.insert(668, spell("Language: Common", None, 0x80)); // DO_NOT_DISPLAY
        map.insert(818, spell("Cooking", None, 0x20)); // IS_TRADESKILL
        let catalog = SpellCatalog::from_displays(map);
        let known: BTreeSet<u32> = [133, 145, 2136, 668, 818].into_iter().collect();

        // No skill-line catalog: every shown spell lands in General.
        let book = build_book(&known, &catalog, None, 1, 1, None, None).0;

        assert_eq!(book.tabs.len(), 1);
        assert_eq!(book.tabs[0].name, "General");
        assert_eq!(book.tabs[0].texture.as_deref(), Some(GENERAL_TAB_ICON));
        assert_eq!(book.tabs[0].num_spells, 3);
        let order: Vec<(&str, Option<&str>)> = book
            .slots
            .iter()
            .map(|s| (s.name.as_str(), s.rank.as_deref()))
            .collect();
        assert_eq!(
            order,
            vec![
                ("Fire Blast", Some("Rank 1")),
                ("Fireball", Some("Rank 1")),
                ("Fireball", Some("Rank 2")),
            ]
        );
    }

    /// Keyed on `Effect[0] == SPELL_EFFECT_ATTACK`, not the id; `None` keeps the spell's icon.
    #[test]
    fn build_book_attack_shows_the_resolved_icon_by_effect() {
        const ATTACK: u32 = 6603;
        let mut attack = spell("Attack", None, 0x10);
        attack.icon = Some("Interface\\Icons\\Temp".into()); // the real DBC placeholder
        attack.effects[0] = 78; // SPELL_EFFECT_ATTACK
        let catalog = SpellCatalog::from_displays(HashMap::from([(ATTACK, attack)]));
        let known: BTreeSet<u32> = [ATTACK].into_iter().collect();

        // The feed's resolved icon, the weapon or Spell-Reset, wins over Temp.
        for resolved in [
            "Interface\\Icons\\INV_Sword_04",
            "Interface\\Buttons\\Spell-Reset",
        ] {
            let book = build_book(&known, &catalog, None, 1, 1, Some(resolved.into()), None).0;
            assert_eq!(book.slots.len(), 1);
            assert_eq!(book.slots[0].spell_id, ATTACK);
            assert_eq!(book.slots[0].texture.as_deref(), Some(resolved));
        }

        // No character: the spell's own icon.
        let bare = build_book(&known, &catalog, None, 1, 1, None, None).0;
        assert_eq!(
            bare.slots[0].texture.as_deref(),
            Some("Interface\\Icons\\Temp")
        );
    }

    /// Both bits (`Attributes & 0x2`, `AttributesEx2 & 0x20`) substitute; Throw's `0x2` alone
    /// does not, and without a weapon the spell keeps its own icon, never Spell-Reset (`0x4e6990`).
    #[test]
    fn build_book_ranged_shots_borrow_the_ranged_weapon_icon() {
        const AUTO_SHOT: u32 = 75;
        const THROW: u32 = 2764;
        let mut auto_shot = spell("Auto Shot", None, 0x2);
        auto_shot.icon = Some("Interface\\Icons\\Ability_AutoShot".into());
        auto_shot.attributes_ex2 = 0x20;
        let mut throw = spell("Throw", None, 0x2);
        throw.icon = Some("Interface\\Icons\\Ability_Throw".into());
        let catalog =
            SpellCatalog::from_displays(HashMap::from([(AUTO_SHOT, auto_shot), (THROW, throw)]));
        let known: BTreeSet<u32> = [AUTO_SHOT, THROW].into_iter().collect();

        let bow = "Interface\\Icons\\INV_Weapon_Bow_02";
        let book = build_book(&known, &catalog, None, 1, 1, None, Some(bow.into())).0;
        let icon_of = |b: &SpellBookState, id: u32| {
            b.slots
                .iter()
                .find(|s| s.spell_id == id)
                .and_then(|s| s.texture.clone())
        };
        assert_eq!(icon_of(&book, AUTO_SHOT).as_deref(), Some(bow));
        assert_eq!(
            icon_of(&book, THROW).as_deref(),
            Some("Interface\\Icons\\Ability_Throw"),
            "ranged-slot alone (no auto-repeat bit) keeps the spell icon"
        );

        // No ranged weapon: Auto Shot keeps its own icon.
        let bare = build_book(&known, &catalog, None, 1, 1, None, None).0;
        assert_eq!(
            icon_of(&bare, AUTO_SHOT).as_deref(),
            Some("Interface\\Icons\\Ability_AutoShot")
        );
    }
}
