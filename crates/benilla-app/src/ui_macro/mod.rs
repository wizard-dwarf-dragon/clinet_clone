//! The app half of `benilla_ui::script::macros`: the icon chooser's catalog, the files under
//! `benilla-config/macros/`, the runner, and the bound spell the action bar reads. 1.12 macros are
//! client state only: no opcode carries them, and the reference saves them to `macros-cache.txt`.

use bevy::prelude::*;

use benilla_ui::script::{MacroShown, MacroState, UiScript};

use crate::char_select::InWorldGated;
use benilla_assets::{LockRecover, WorldAssets};

pub(crate) mod run;
mod store;
#[cfg(test)]
mod tests;

/// The files this session's macros live in, the per-character one keyed by realm and name as the
/// reference's folders are. `None` is session-only (a capture, or no install): nothing is written.
#[derive(Resource, Default)]
pub(crate) struct MacroFiles {
    account: Option<std::path::PathBuf>,
    character: Option<std::path::PathBuf>,
    /// The `(realm, character)` the files were loaded for, per VM: a relog meets a fresh VM with an
    /// empty macro table, even as the same character.
    identity: crate::ui_script::VmMemo<Option<(String, String)>>,
}

/// Macro index to what its button follows, the reference's `[rec+0x564]` (read by `0x4e5ba0`)
/// widened by the item a macro-language line names, which an action-bar macro slot's state reads
/// through. A missing entry names no macro, which `0x4e5030`
/// greys, unlike a macro that casts nothing.
#[derive(Resource, Default)]
pub(crate) struct MacroBoundSpells(pub(crate) std::collections::HashMap<u32, BoundSpell>);

pub(crate) use run::BoundSpell;

pub(crate) struct UiMacroPlugin;

impl Plugin for UiMacroPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MacroFiles>()
            .init_resource::<MacroBoundSpells>()
            .add_systems(
                Update,
                (
                    // Once per VM, in `Update`: it needs both the patch chain and the VM, and each
                    // login builds a fresh VM.
                    load_icon_catalog.in_set(crate::ui_script::UiFeed),
                    // Before the action feeds read it (they run in `UnitFeed`), so a macro edited
                    // this frame reports its new spell's cooldown the same frame.
                    rebind_macro_spells
                        .in_set(crate::ui_script::UiFeed)
                        .before(crate::ui_unit::UnitFeed),
                    // In-world only: the per-character file needs the character.
                    load_macros
                        .in_set(crate::ui_script::UiFeed)
                        .in_set(InWorldGated),
                    // Every frame, in or out of world, so a `/logout` never strands an edit; after
                    // the script tick that dirtied the table.
                    save_dirty_macros.after(crate::ui_script::UiInput),
                ),
            );
    }
}

/// Build the icon catalogs once per VM, in **one** walk of the chain's `Interface\Icons\` names
/// ([`benilla_formats::load_macro_icon_catalog`]): 1.12's own `Spell_`/`Ability_` chooser list, and
/// the two buckets the modern enumeration serves behind `IconDataProviderMixin` (the same spell
/// names as uppercase basenames, plus the `INV_*` item icons 1.12's filter drops).
///
/// One walk because the walk is the cost: the `(listfile)` union is 102,144 names and 471 ms
/// (release, measured install) where classifying all three lists out of it is 1.4 ms. Two calls
/// would double the only expensive half for a list that is already in hand.
///
/// A failed load leaves all three empty: `MacroPopupOkayButton_Update` then keeps OKAY disabled,
/// and an icon picker shows its question mark and nothing else.
fn load_icon_catalog(
    script: Option<NonSendMut<UiScript>>,
    assets: Option<Res<WorldAssets>>,
    mut seeded: Local<crate::ui_script::VmMemo<bool>>,
) {
    let (Some(mut script), Some(assets)) = (script, assets) else {
        return;
    };
    if !seeded.claim(&script) {
        return;
    }
    let loaded = {
        let mut chain = assets.chain.lock_recover();
        benilla_formats::load_macro_icon_catalog(&mut chain)
    };
    match loaded {
        Ok(cat) => {
            info!(
                "ui_macro: {} macro icons in the chooser, {} spell + {} item in the picker's \
                 buckets",
                cat.chooser.len(),
                cat.spell.len(),
                cat.item.len()
            );
            script.set_macro_icons(cat.chooser);
            script.set_macro_icon_buckets(cat.spell, cat.item);
        }
        Err(e) => error!("ui_macro: no Interface\\Icons\\ listing — the chooser is empty: {e:#}"),
    }
}

/// `(realm, character)` off the roster's login pick, keying the per-character files.
pub(crate) fn identity(roster: &crate::char_select::Roster) -> Option<(String, String)> {
    let guid = roster.pending_pick?;
    let name = roster.chars.iter().find(|c| c.guid == guid)?.name.clone();
    let realm = roster
        .realm
        .as_ref()
        .map(|r| r.name.clone())
        .unwrap_or_else(|| "Realm".into());
    Some((realm, name))
}

/// Seed the engine's macro table from disk, once per character per VM.
fn load_macros(
    script: Option<NonSendMut<UiScript>>,
    roster: Res<crate::char_select::Roster>,
    mut files: ResMut<MacroFiles>,
) {
    let Some(mut script) = script else { return };
    let Some(id) = identity(&roster) else { return };
    if files.identity.get(&script).as_ref() == Some(&id) {
        return; // already loaded into this VM
    }
    let (realm, character) = (&id.0, &id.1);
    files.account = crate::local_state::macros_account_path();
    files.character = crate::local_state::macros_character_path(realm, character);
    *files.identity.get(&script) = Some(id.clone());

    let read = |path: &Option<std::path::PathBuf>| -> Vec<benilla_ui::script::MacroView> {
        let Some(path) = path else { return Vec::new() };
        match std::fs::read_to_string(path) {
            Ok(text) => store::parse(&text),
            // Absent is the first run, not a failure.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => {
                warn!("ui_macro: reading {}: {e}", path.display());
                Vec::new()
            }
        }
    };
    let state = MacroState {
        account: read(&files.account),
        character: read(&files.character),
    };
    info!(
        "ui_macro: {} account + {} character macros for {character} on {realm}",
        state.account.len(),
        state.character.len()
    );
    script.set_macros(state);
    // `UPDATE_MACROS` (string at `0x852460`): the macro frame redraws on it, as after an edit.
    script.fire_event("UPDATE_MACROS", vec![]);
}

/// Persist on the engine's dirty edge, and fire `UPDATE_MACROS`.
fn save_dirty_macros(script: Option<NonSendMut<UiScript>>, files: Res<MacroFiles>) {
    let Some(mut script) = script else { return };
    if !script.take_macros_dirty() {
        return;
    }
    let state = script.macros();
    // Fire first: the redraw must not depend on the write landing.
    script.fire_event("UPDATE_MACROS", vec![]);
    for (path, macros) in [
        (&files.account, &state.account),
        (&files.character, &state.character),
    ] {
        let Some(path) = path else { continue };
        if let Err(e) = crate::local_state::write_atomic(path, &store::write(macros)) {
            warn!("ui_macro: saving {}: {e}", path.display());
        }
    }
}

/// How often a macro whose body carries a condition is read again: what `[mod:shift]` or
/// `[harm]` picks moves with state no event of ours names, and a fifth of a second is under what
/// a player reads as lag on an icon's cooldown swirl.
const CONDITION_REBIND: std::time::Duration = std::time::Duration::from_millis(200);

/// What [`rebind_macro_spells`] remembers of its last read of one VM's macros.
#[derive(Default)]
struct RebindMemo {
    /// The macro generation that read saw.
    generation: Option<u64>,
    /// Whether some body carried a condition, which arms the timed re-read.
    conditional: bool,
    last_read: Option<std::time::Instant>,
}

/// Recompute what every macro's button follows. The macro language answers first
/// (`UiScript::macro_shown`: conditions, `#showtooltip`, `SetMacroSpell` and its kin); a body it
/// has nothing to say about falls to the reference's own derivation ([`run::bound_spell`]).
///
/// Gated on the engine's macro generation, on change detection over the action store, on a script
/// having changed a macro's display, and, while some body carries a condition, on
/// [`CONDITION_REBIND`].
///
/// The same map is pushed into the VM, where ClassicAPI's `GetMacroSpell` and `GetMacroItem` read
/// it. One derivation feeds both readers, so an addon asking what a macro casts and the bar
/// drawing that spell's cooldown can never disagree — and both share this system's staleness.
fn rebind_macro_spells(
    script: Option<NonSendMut<UiScript>>,
    actions: Res<crate::ui_action::PlayerActions>,
    table: Option<Res<crate::ui_chat::commands::SlashCommands>>,
    mut bound: ResMut<MacroBoundSpells>,
    mut memo: Local<crate::ui_script::VmMemo<RebindMemo>>,
) {
    let (Some(mut script), Some(table)) = (script, table) else {
        return;
    };
    // Per VM: a fresh VM restarts its generation at 0, which a bare memo would gate off for good.
    let RebindMemo {
        generation: last_generation,
        conditional,
        last_read,
    } = memo.get(&script);
    let generation = script.macros_generation();
    let edited = *last_generation != Some(generation) || actions.is_changed();
    let scripted = script.take_macro_display_dirty();
    let due = *conditional && last_read.is_none_or(|at| at.elapsed() >= CONDITION_REBIND);
    if !(edited || scripted || due) {
        return;
    }
    *last_generation = Some(generation);
    *last_read = Some(std::time::Instant::now());

    let (macros, book) = (script.macros(), script.spellbook().clone());
    let mut fresh = std::collections::HashMap::new();
    *conditional = false;
    for index in 1..=(benilla_ui::script::MAX_MACROS as u32 * 2) {
        let Some(m) = macros.get(index as usize) else {
            continue;
        };
        *conditional |= m.body.contains('[');
        let shown = match script.macro_shown(index) {
            MacroShown::Defer => run::bound_spell(&table, &m.body, &book),
            MacroShown::Own => BoundSpell::None,
            MacroShown::Unresolved => BoundSpell::Unresolved,
            MacroShown::Spell(id) => BoundSpell::Spell(id),
            MacroShown::Item(id) => BoundSpell::Item(id),
        };
        fresh.insert(index, shown);
    }
    // The timed read of a conditional body mostly finds nothing moved, and a push the VM cannot
    // tell from the last one is skipped. Every other trigger pushes regardless: a relog meets a
    // fresh VM whose map starts empty while this resource still holds the previous one, and a
    // diff alone would then skip the push for good.
    if !(edited || scripted) && fresh == bound.0 {
        return;
    }
    // Only resolved rows cross: `GetMacroSpell` has one way to say "no spell", and both
    // `BoundSpell::None` (no cast line) and `BoundSpell::Unresolved` (a `/cast` naming something
    // unknown) are that. The bar needs the two apart — it greys one and not the other — Lua does
    // not, and inventing a Lua-visible difference would be inventing API.
    script.set_macro_bound_spells(
        fresh
            .iter()
            .filter_map(|(&i, b)| match b {
                BoundSpell::Spell(id) => Some((i, *id)),
                _ => None,
            })
            .collect(),
    );
    script.set_macro_bound_items(
        fresh
            .iter()
            .filter_map(|(&i, b)| match b {
                BoundSpell::Item(id) => Some((i, *id)),
                _ => None,
            })
            .collect(),
    );
    if fresh != bound.0 {
        let spells = fresh
            .values()
            .filter(|b| matches!(b, BoundSpell::Spell(_)))
            .count();
        debug!(
            "ui_macro: {} macro(s), {spells} bound to a spell",
            fresh.len()
        );
        bound.0 = fresh;
    }
}

/// Run a macro by its 1-based index; returns whether anything ran. Like the reference's runner
/// (`0x4f14e0`, reached only from `UseAction` at `0x4e6098`), each runnable line is fired as
/// `EXECUTE_CHAT_LINE` (id `0x188`, string at `0x852470`) and nothing else: the stock `ChatFrame1`
/// sends each through its edit box (`ChatFrame.lua:1343`), and an addon registered for the event
/// sees every macro line. The line walk is the macro language's
/// (`benilla_ui::script::UiScript::run_macro`), which skips `#` directives and stops at
/// `/stopmacro`; `mouse` is the mouse button behind the press, for a `[button:…]` condition.
pub(crate) fn run_macro(script: &mut UiScript, index: u32, mouse: Option<&str>) -> bool {
    let ran = script.run_macro(index, None, mouse);
    if ran {
        debug!("ui_macro: ran macro {index}");
    }
    ran
}
