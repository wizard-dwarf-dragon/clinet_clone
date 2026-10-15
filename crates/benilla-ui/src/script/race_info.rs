//! The playable-race table ([`RaceInfo`]), fed once per session for ClassicAPI's `C_CreatureInfo`
//! (`compat/classic_api/creature_info.rs`).
//!
//! Static for a session, unlike the per-tick feeds beside it: `ChrRaces.dbc` cannot change while
//! the client runs. The app reads it (`benilla-app`'s `ui_chr_races.rs`) and hands over the resolved
//! strings, because this crate holds no DBC — the same boundary that keeps every other table out.

use std::collections::BTreeMap;

use super::RaceInfo;

impl super::UiScript {
    /// Replace the race table. Called once, at startup, when the patch chain is readable; a run
    /// with no install never calls it and the table stays empty, which every reader treats as
    /// "no such race" rather than an error.
    pub fn set_race_info(&mut self, races: BTreeMap<u32, RaceInfo>) {
        self.model_mut().race_info = races;
    }
}
