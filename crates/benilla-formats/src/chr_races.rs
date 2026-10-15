//! `ChrRaces.dbc`, the per-race table, narrowed to the two string columns a client reads back as
//! a race's identity: its file token and its localized display name.
//!
//! The reference resolves a race id through this table at call time (`UnitRace`, `$R`/`$r`), which
//! is why a server's patched copy can add rows or rename them and the client follows. Reading it
//! rather than carrying a table matters on a modified realm: OctoWoW's row 10 is
//! `clientFileString "BloodElf"` with `name_lang` **"High Elf"** — the texture token keeps the
//! Blizzard spelling (the art paths are keyed on it) while the display name differs. A hardcoded
//! pair cannot express that, and gets the name wrong.
//!
//! Field 15, `clientFileString`: the token texture paths are built from (`UI_BloodElf`), and
//! `UnitRace`'s second return.
//!
//! Field 17, `name_lang[0]`: the enUS entry of the 1.12 localized string block (eight locales at
//! 17..=24 then the mask at 25), and `UnitRace`'s first return. benilla reads the enUS column
//! because the rest of this crate does; a localized build would pick its own column here.
//!
//! `race_sound.rs` parses the same file for column 3 with its own narrow schema. Kept separate
//! rather than merged: its reader is on the exploration-sound path and shares nothing with this
//! one but the filename. Both declare the shipped 29 columns, which is what fixes the record
//! layout — a column's `FieldType` only decides how that column is read, so the two schemas
//! disagreeing about fields they do not read is not a conflict.

use std::collections::HashMap;

use anyhow::{Context, Result};
use benilla_dbc::{FieldType, Schema, SchemaField};

use crate::chain::Chain;
use crate::dbc::{parse, str_at, u32_at};

const CHR_RACES: &str = "DBFilesClient\\ChrRaces.dbc";

/// The shipped column count (1.12.1 build 5875, and the patched copies that add rows rather than
/// columns), enforced as `benilla-dbc` enforces every other table's.
const CHR_RACES_FIELDS: usize = 29;

/// Field 15, the `ClientFileString` token.
const CLIENT_FILE_STRING_FIELD: usize = 15;

/// Field 17, `name_lang`'s enUS entry.
const NAME_FIELD: usize = 17;

/// One race's two read columns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChrRace {
    /// `UnitRace`'s first return: the localized display name (`"Night Elf"`, `"High Elf"`).
    pub name: String,
    /// `UnitRace`'s second return: the file token texture paths key on (`"NightElf"`,
    /// `"BloodElf"`). Not the display name with spaces removed — the two differ by more than
    /// punctuation on a modified realm.
    pub client_file_string: String,
}

/// `ChrRaces.dbc`'s read columns by race id.
#[derive(Debug, Default, Clone)]
pub struct ChrRaces(HashMap<u32, ChrRace>);

impl ChrRaces {
    pub fn get(&self, race: u32) -> Option<&ChrRace> {
        self.0.get(&race)
    }

    /// Every race id present, ascending. The caller decides what a gap means; this reports the
    /// table as it is.
    pub fn ids(&self) -> Vec<u32> {
        let mut ids: Vec<u32> = self.0.keys().copied().collect();
        ids.sort_unstable();
        ids
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Build from explicit rows, for tests and for the app's own fallback seeding.
    pub fn from_rows(rows: impl IntoIterator<Item = (u32, ChrRace)>) -> Self {
        Self(rows.into_iter().collect())
    }
}

fn schema() -> Schema {
    let mut s = Schema::new("ChrRaces");
    for i in 0..CHR_RACES_FIELDS {
        let ty = if i == CLIENT_FILE_STRING_FIELD || i == NAME_FIELD {
            FieldType::String
        } else {
            FieldType::UInt32
        };
        s.add_field(SchemaField::new(format!("F{i}"), ty));
    }
    s
}

/// Load `ChrRaces.dbc`'s read columns from the patch chain.
pub fn load_chr_races(chain: &mut Chain) -> Result<ChrRaces> {
    let bytes = chain
        .read_file(CHR_RACES)
        .with_context(|| format!("reading {CHR_RACES}"))?;
    let rs = parse(&bytes, schema(), "ChrRaces.dbc")?;
    let mut by_id = HashMap::new();
    for r in rs.records() {
        let Some(id) = u32_at(r, 0) else { continue };
        // A row with neither string is not a usable race; skipping keeps `ids()` honest for the
        // callers that walk it until it runs out.
        let (Some(name), Some(client_file_string)) = (
            str_at(&rs, r, NAME_FIELD),
            str_at(&rs, r, CLIENT_FILE_STRING_FIELD),
        ) else {
            continue;
        };
        if name.is_empty() || client_file_string.is_empty() {
            continue;
        }
        by_id.insert(
            id,
            ChrRace {
                name,
                client_file_string,
            },
        );
    }
    Ok(ChrRaces(by_id))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The player's own table is the authority, and on a modified realm the display name and the
    /// file token genuinely disagree — which is the whole reason this is read rather than carried.
    #[test]
    fn the_shipped_table_reads_both_columns() {
        let data = crate::wow_data_or_skip!();
        let mut chain = crate::open_chain(&data).expect("open chain");
        let races = load_chr_races(&mut chain).unwrap();
        assert!(!races.is_empty(), "ChrRaces.dbc read no rows");

        let human = races.get(1).expect("race 1");
        assert_eq!(human.name, "Human");
        assert_eq!(human.client_file_string, "Human");

        // The split pair: stock 1.12's row 4 is "Night Elf" displayed, "NightElf" in paths.
        let night_elf = races.get(4).expect("race 4");
        assert_eq!(night_elf.name, "Night Elf");
        assert_eq!(night_elf.client_file_string, "NightElf");

        // Ids are ascending and gap-free from 1 on this chain, which the walk-until-nil callers
        // rely on; a gap would be reported as-is rather than papered over.
        let ids = races.ids();
        assert_eq!(ids.first(), Some(&1));
    }
}
