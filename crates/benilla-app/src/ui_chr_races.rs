//! `ChrRaces.dbc`, loaded once and handed to the VM as ClassicAPI's `C_CreatureInfo` race table
//! (`benilla-ui`'s `compat/classic_api/creature_info.rs`).
//!
//! **Why the `ui_` name**: `feed_race_info` pushes a model value into the VM, which is feed work,
//! and `tests/ui_script_wall.rs` only lets the `ui_*` family hold `UiScript`. It was briefly
//! `chr_races.rs` (note `benilla-formats`'s own `chr_races.rs` is a different thing — the DBC
//! reader this consumes).
//!
//! Read rather than carried because a modified realm's copy is the authority on what a race is
//! called: OctoWoW's row 10 displays **"High Elf"** where Blizzard's says "Blood Elf", while both
//! keep `clientFileString "BloodElf"` for the art paths. A table frozen into this client answers
//! the wrong name there; this one follows whatever the player's own chain says.
//!
//! Absent when the load fails — no install, or an unreadable DBC — and the VM's race table then
//! stays empty, which `C_CreatureInfo` answers as "no such race" (nil) rather than as an error.
//! That is also what an addon walking the table sees on a chainless run, so its load does not
//! raise; it just finds no races.
//!
//! The same rows feed the client's own race captions through [`chain_race_names`]: the glue
//! screens' race buttons and info-panel title, and `UnitRace` in the world. Those readers answer
//! `&'static str` from a dozen call sites that have no Bevy parameters to thread a resource
//! through, so the rows are also kept in [`CHAIN_NAMES`], written once by [`load_chr_races`] and
//! read for the rest of the process. The table cannot change while the client runs — a patch
//! chain is mounted at boot — so once is the whole feed and a read costs one map lookup.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use bevy::ecs::system::NonSendMut;
use bevy::prelude::*;

use benilla_assets::{AssetSet, LockRecover, WorldAssets};
use benilla_formats::ChrRaces;
use benilla_ui::script::{RaceInfo, UiScript};

/// A race id to its `ChrRaces.dbc` `name_lang` and `clientFileString`, as [`chain_race_names`]
/// hands them out.
pub(crate) type RaceNameRows = BTreeMap<u8, (String, String)>;

/// The chain's race names, written once by [`load_chr_races`]. Seeded before any screen or world
/// reader can run: the load is a `Startup` system, the glue screens build on a `ClientState`
/// transition and `UnitRace` answers only in the world, both far later.
static CHAIN_NAMES: OnceLock<RaceNameRows> = OnceLock::new();

/// The realm's own spelling for a race, or `None` where the chain has no row for it (and on a run
/// with no install at all). [`crate::ui_unit::race_names`] falls back to its frozen table there.
pub(crate) fn chain_race_names(race: u8) -> Option<(&'static str, &'static str)> {
    pick_race_names(CHAIN_NAMES.get(), race)
}

/// [`chain_race_names`] without the global, so a test can hand it rows. A row missing either
/// string is no row: `UnitRace` returns the pair, and half of it is worth less than the frozen
/// spelling the caller falls back to.
fn pick_race_names(rows: Option<&RaceNameRows>, race: u8) -> Option<(&str, &str)> {
    let (name, file) = rows?.get(&race)?;
    (!name.is_empty() && !file.is_empty()).then_some((name.as_str(), file.as_str()))
}

/// The parsed table; [`benilla_formats::ChrRaces`] documents the two columns read.
#[derive(Resource)]
pub(crate) struct ChrRaceTable(pub(crate) ChrRaces);

pub(crate) struct ChrRacesPlugin;

impl Plugin for ChrRacesPlugin {
    fn build(&self, app: &mut App) {
        // `Startup` after the chain opens, as every other DBC load: a bare `Startup` races the
        // open and can leave the table empty for the whole session. The VM push is `PostStartup`
        // because the VM itself is built in `Startup`.
        app.add_systems(Startup, load_chr_races.after(AssetSet::Open))
            .add_systems(PostStartup, feed_race_info);
    }
}

fn load_chr_races(mut commands: Commands, assets: Option<Res<WorldAssets>>) {
    let Some(assets) = assets else { return };
    let loaded = {
        let mut chain = assets.chain.lock_recover();
        benilla_formats::load_chr_races(&mut chain)
    };
    match loaded {
        Ok(table) => {
            info!("chr_races: {} races in ChrRaces.dbc", table.ids().len());
            remember_chain_names(&table);
            commands.insert_resource(ChrRaceTable(table));
        }
        Err(e) => warn!(
            "chr_races: ChrRaces.dbc failed to load — ClassicAPI's `C_CreatureInfo.GetRaceInfo` \
             answers nil for every race, so an addon that builds its own localized race table \
             from it (pfUI does, at load) finds none and falls back to its shipped spellings: {e:#}"
        ),
    }
}

/// The rows [`chain_race_names`] serves. Only ids that fit a `u8` are kept: every reader keys on
/// the race byte the wire and the glue carry, and `ChrRaces` also holds rows past it that no
/// caller can ask about.
fn chain_name_rows(table: &ChrRaces) -> RaceNameRows {
    table
        .ids()
        .into_iter()
        .filter_map(|id| {
            let row = table.get(id)?;
            Some((
                u8::try_from(id).ok()?,
                (row.name.clone(), row.client_file_string.clone()),
            ))
        })
        .collect()
}

/// Publish the chain's rows for [`chain_race_names`]. A second call is ignored rather than an
/// error: the one writer is a `Startup` system, and a test binary that builds two apps in one
/// process would otherwise panic on the second.
pub(crate) fn remember_chain_names(table: &ChrRaces) {
    let _ = CHAIN_NAMES.set(chain_name_rows(table));
}

/// Resolve the table into the VM's plain-data form, once.
///
/// The side comes from [`crate::ui_unit::race_faction_group`], the same answer
/// `UnitFactionGroup("player")` gives, so the two cannot disagree about a race. A row past the
/// playable ten has no side there and carries `None`, which reads back as nil — honest for a
/// non-playable row rather than a guessed side.
fn feed_race_info(script: Option<NonSendMut<UiScript>>, table: Option<Res<ChrRaceTable>>) {
    let (Some(mut script), Some(table)) = (script, table) else {
        return;
    };
    seed_race_info(&mut script, &table);
}

/// The table build itself, callable without Bevy's parameters — see
/// [`crate::ui_chr_classes::seed_class_info`] for why a `PostStartup` system alone is not enough
/// (world entry and `/reload` each build a fresh VM that nothing re-pushed into).
pub(crate) fn seed_race_info(script: &mut UiScript, table: &ChrRaceTable) {
    let races: BTreeMap<u32, RaceInfo> = table
        .0
        .ids()
        .into_iter()
        .filter_map(|id| {
            let row = table.0.get(id)?;
            Some((
                id,
                RaceInfo {
                    name: row.name.clone(),
                    client_file_string: row.client_file_string.clone(),
                    faction_group: u8::try_from(id)
                        .ok()
                        .and_then(crate::ui_unit::race_faction_group)
                        .map(str::to_owned),
                },
            ))
        })
        .collect();
    script.set_race_info(races);
}

#[cfg(test)]
mod tests {
    use super::*;
    use benilla_formats::ChrRace;

    fn rows(pairs: &[(u8, &str, &str)]) -> RaceNameRows {
        pairs
            .iter()
            .map(|(id, name, file)| (*id, ((*name).to_string(), (*file).to_string())))
            .collect()
    }

    /// The realm's `name_lang` is the display name and `clientFileString` stays the art token,
    /// which is exactly the pair OctoWoW's row 10 disagrees on.
    #[test]
    fn the_chain_row_names_the_race_and_keeps_its_own_art_token() {
        let table = rows(&[(1, "Human", "Human"), (10, "High Elf", "BloodElf")]);
        assert_eq!(
            pick_race_names(Some(&table), 10),
            Some(("High Elf", "BloodElf"))
        );
        assert_eq!(pick_race_names(Some(&table), 1), Some(("Human", "Human")));
    }

    /// No chain, no row and a half-filled row all read as "no answer", so the caller's frozen
    /// spelling stands rather than a blank caption.
    #[test]
    fn a_missing_or_half_filled_row_is_no_answer() {
        let table = rows(&[(10, "High Elf", "BloodElf"), (9, "", "Goblin"), (8, "", "")]);
        assert_eq!(pick_race_names(None, 10), None, "no chain");
        assert_eq!(pick_race_names(Some(&table), 7), None, "no row");
        assert_eq!(pick_race_names(Some(&table), 9), None, "no display name");
        assert_eq!(pick_race_names(Some(&table), 8), None, "neither string");
    }

    /// The rows the global is seeded from come straight off the DBC, race bytes only.
    #[test]
    fn the_seeded_rows_drop_the_ids_no_caller_can_name() {
        let seeded = chain_name_rows(&ChrRaces::from_rows(vec![
            (1, row("Human", "Human")),
            (10, row("High Elf", "BloodElf")),
            (300, row("Racial Leader", "Leader")),
        ]));
        assert_eq!(seeded.len(), 2, "race 300 has no u8 any reader could ask");
        assert_eq!(
            pick_race_names(Some(&seeded), 10),
            Some(("High Elf", "BloodElf"))
        );
    }

    fn row(name: &str, file: &str) -> ChrRace {
        ChrRace {
            name: name.into(),
            client_file_string: file.into(),
        }
    }

    fn fed(rows: Vec<(u32, ChrRace)>) -> UiScript {
        let mut app = App::new();
        app.insert_non_send_resource(UiScript::new().expect("VM"));
        app.insert_resource(ChrRaceTable(ChrRaces::from_rows(rows)));
        app.add_systems(Update, feed_race_info);
        app.update();
        app.world_mut()
            .remove_non_send_resource::<UiScript>()
            .expect("VM")
    }

    /// The realm's own spelling reaches Lua, and the art token keeps its own.
    #[test]
    fn the_dbc_name_is_what_lua_reads() {
        let script = fed(vec![
            (1, row("Human", "Human")),
            (10, row("High Elf", "BloodElf")),
        ]);
        assert_eq!(
            script
                .eval::<String>("return C_CreatureInfo.GetRaceInfo(10).raceName")
                .unwrap(),
            "High Elf",
            "a frozen table would say Blood Elf here"
        );
        assert_eq!(
            script
                .eval::<String>("return C_CreatureInfo.GetRaceInfo(10).clientFileString")
                .unwrap(),
            "BloodElf"
        );
    }

    /// The side matches `UnitFactionGroup`'s, and a row with no playable side is nil rather than a
    /// guess.
    #[test]
    fn the_side_agrees_with_unit_faction_group() {
        let script = fed(vec![
            (1, row("Human", "Human")),
            (2, row("Orc", "Orc")),
            (31, row("Racial Leader", "Leader")),
        ]);
        assert_eq!(
            script
                .eval::<String>("return C_CreatureInfo.GetFactionInfo(1).groupTag")
                .unwrap(),
            "Alliance"
        );
        assert_eq!(
            script
                .eval::<String>("return C_CreatureInfo.GetFactionInfo(2).groupTag")
                .unwrap(),
            "Horde"
        );
        assert_eq!(
            script
                .eval::<Option<String>>("return C_CreatureInfo.GetFactionInfo(31)")
                .unwrap(),
            None,
            "a non-playable row has no side to report"
        );
    }

    /// No install: the load inserts nothing, the push is skipped, and the namespace still answers
    /// nil instead of raising — so an addon's race walk finds none and loads anyway.
    #[test]
    fn a_missing_table_leaves_the_namespace_answering_nil() {
        let mut app = App::new();
        app.insert_non_send_resource(UiScript::new().expect("VM"));
        app.add_systems(Update, feed_race_info);
        app.update();
        let script = app
            .world_mut()
            .remove_non_send_resource::<UiScript>()
            .expect("VM");
        assert_eq!(
            script
                .eval::<Option<String>>("return C_CreatureInfo.GetRaceInfo(1)")
                .unwrap(),
            None
        );
    }
}
