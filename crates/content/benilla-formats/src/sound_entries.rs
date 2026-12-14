//! `SoundEntries.dbc`, the sound-kit table every audio trigger resolves through: up to 10
//! weighted variation files with volume, flags and distances. Kits play by id or by name:
//! `PlaySoundByName` (`0x458030`), behind Lua's `PlaySound`, hashes the name into this table.
//!
//! 29 fields and 116-byte records in 5875. The wowdev wiki's 30-column layout, with separate
//! `maxDistance` and `soundEntriesAdvancedID` columns, does not fit this build.

use std::collections::HashMap;

use crate::Chain;
use anyhow::{Context, Result};
use benilla_dbc::{FieldType, Schema, SchemaField};

use crate::dbc::{f32_at, parse, str_at, u32_at};

const SOUND_ENTRIES: &str = "DBFilesClient\\SoundEntries.dbc";

/// `Flags` bits, copied raw into the runtime kit (`0x45c139`): `0x400` varies pitch (`0x458da0`),
/// `0x800` volume (`0x458c60`), though no 5875 kit sets it. `0x20` no-duplicates and `0x200`
/// looping are the wiki's 0.5.3 meanings, consistent with behaviour.
pub mod sound_kit_flags {
    pub const NO_DUPLICATES: u32 = 0x20;
    pub const LOOPING: u32 = 0x200;
    pub const VARY_PITCH: u32 = 0x400;
    pub const VARY_VOLUME: u32 = 0x800;
}

/// One sound kit: its resolved variations and playback parameters.
pub struct SoundKit {
    pub id: u32,
    /// The kit's category (1 spells, 2 UI, 3 footsteps, 28 zone music, 50 zone ambience), which
    /// picks the volume category.
    pub sound_type: u32,
    /// The `PlaySoundByName` key (`"igMainMenuOpen"`, `"LevelUp"`).
    pub name: String,
    /// Non-empty variations as `(MPQ path, Freq[i] weight)`, `DirectoryBase` and `File[i]` joined
    /// as the reference joins them.
    pub files: Vec<(String, u32)>,
    /// Base volume in `[0, 1]`, scaled by the per-shot variation (`0x458c60`).
    pub volume: f32,
    pub flags: u32,
    /// Full-volume radius fed to the backend's min/max rolloff (FMOD `Sample_SetMinMaxDistance`).
    pub min_distance: f32,
    /// The audibility radius, `d² < cutoff²`, also the per-frame virtualization cull (`0x45cdf0`,
    /// `0x7a5000`); 0 is non-positional.
    pub distance_cutoff: f32,
    /// The `SoundSamplePreferences.dbc` row for the channel's EAX send. 0 is dry, not a default:
    /// that table holds only 1 and 2, so the slot lookup (`0x45cdc0`) returns null and
    /// `FSOUND_Reverb_SetChannelProperties` (`0x7a5bf0`) skips. Every NPC voice kit is 0.
    pub eax_def: u32,
}

/// All kits, resolvable by id or, ignoring case, by name.
pub struct SoundKitCatalog {
    kits: HashMap<u32, SoundKit>,
    /// Lowercased `Name` to id: the reference's name hash ignores case.
    by_name: HashMap<String, u32>,
}

impl SoundKitCatalog {
    pub fn get(&self, id: u32) -> Option<&SoundKit> {
        self.kits.get(&id)
    }

    /// A kit by its `Name`, ignoring case, as `PlaySoundByName` finds it.
    pub fn by_name(&self, name: &str) -> Option<&SoundKit> {
        self.by_name
            .get(&name.to_ascii_lowercase())
            .and_then(|id| self.kits.get(id))
    }

    /// Every kit, in no order.
    pub fn kits(&self) -> impl Iterator<Item = &SoundKit> {
        self.kits.values()
    }

    pub fn len(&self) -> usize {
        self.kits.len()
    }

    pub fn is_empty(&self) -> bool {
        self.kits.is_empty()
    }

    /// An empty catalog for consumers' unit tests.
    pub fn empty_for_tests() -> Self {
        Self {
            kits: HashMap::new(),
            by_name: HashMap::new(),
        }
    }
}

fn sound_entries_schema() -> Schema {
    let mut s = Schema::new("SoundEntries");
    s.add_field(SchemaField::new("ID", FieldType::UInt32));
    s.add_field(SchemaField::new("SoundType", FieldType::UInt32));
    s.add_field(SchemaField::new("Name", FieldType::String));
    for i in 0..10 {
        s.add_field(SchemaField::new(format!("File{i}"), FieldType::String));
    }
    for i in 0..10 {
        s.add_field(SchemaField::new(format!("Freq{i}"), FieldType::UInt32));
    }
    s.add_field(SchemaField::new("DirectoryBase", FieldType::String));
    s.add_field(SchemaField::new("Volume", FieldType::Float32));
    s.add_field(SchemaField::new("Flags", FieldType::UInt32));
    s.add_field(SchemaField::new("MinDistance", FieldType::Float32));
    s.add_field(SchemaField::new("DistanceCutoff", FieldType::Float32));
    s.add_field(SchemaField::new("EAXDef", FieldType::UInt32));
    s
}

/// `DirectoryBase` and `File[i]` joined as the reference does (`0x45be10`, called only from
/// `0x45c167` in the `SOUNDDEFINITION` loader): `"%s%s%s"` over dir, separator and file, with no
/// separator when the dir is empty or already ends in `\`. Nothing below normalizes further: the
/// archive hash (`0x6549a0`) folds case and maps `/` to `\` but keeps leading and doubled
/// separators, and there is no loose-file fallback for a single leading `\`.
///
/// So the reference cannot play 27 of the 8961 shipped variations, and neither does this: 17 are
/// absent from the archives, and 10 are kit 8940 `Ashbringer`, whose `DirectoryBase` starts with
/// `\`. Stripping that separator would be a deviation, not a fix.
fn join_variation(dir: &str, file: &str) -> String {
    if dir.is_empty() || dir.ends_with('\\') {
        format!("{dir}{file}")
    } else {
        format!("{dir}\\{file}")
    }
}

/// Read `SoundEntries.dbc` off the patch chain.
pub fn load_sound_kit_catalog(chain: &mut Chain) -> Result<SoundKitCatalog> {
    let bytes = chain
        .read_file(SOUND_ENTRIES)
        .with_context(|| format!("reading {SOUND_ENTRIES}"))?;
    let rs = parse(&bytes, sound_entries_schema(), "SoundEntries")?;
    let mut kits = HashMap::with_capacity(rs.records().len());
    let mut by_name = HashMap::with_capacity(rs.records().len());
    for r in rs.records() {
        let Some(id) = u32_at(r, 0) else { continue };
        let name = str_at(&rs, r, 2).unwrap_or_default();
        let dir = str_at(&rs, r, 23).unwrap_or_default();
        let mut files = Vec::new();
        for i in 0..10 {
            let Some(file) = str_at(&rs, r, 3 + i).filter(|f| !f.is_empty()) else {
                continue;
            };
            let weight = u32_at(r, 13 + i).unwrap_or(0);
            let path = join_variation(&dir, &file);
            files.push((path, weight));
        }
        if !name.is_empty() {
            by_name.insert(name.to_ascii_lowercase(), id);
        }
        kits.insert(
            id,
            SoundKit {
                id,
                sound_type: u32_at(r, 1).unwrap_or(0),
                name,
                files,
                volume: f32_at(r, 24).unwrap_or(1.0),
                flags: u32_at(r, 25).unwrap_or(0),
                min_distance: f32_at(r, 26).unwrap_or(0.0),
                distance_cutoff: f32_at(r, 27).unwrap_or(0.0),
                eax_def: u32_at(r, 28).unwrap_or(0),
            },
        );
    }
    Ok(SoundKitCatalog { kits, by_name })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_sound_entries_parse_and_resolve() {
        let data = crate::wow_data_or_skip!();
        let mut chain = crate::open_chain(&data).expect("open chain");
        let cat = load_sound_kit_catalog(&mut chain).expect("load sound kits");
        // 8805 where 5875 shipped 4623: the realm nearly doubles the sound table. 29 fields
        // either way, and a moved field count fails the load outright, so the decode is sound.
        assert_eq!(cat.len(), 8805, "all 8805 SoundEntries rows load");

        // Kit 3, decoded by hand from the file's bytes.
        let kit = cat.get(3).expect("kit 3 exists");
        assert_eq!(kit.name, "Invisibility Impact");
        assert_eq!(kit.sound_type, 1);
        assert_eq!(kit.files.len(), 1);
        assert_eq!(
            kit.files[0],
            ("Sound\\Spells\\Dispel_Low_Base.wav".into(), 1)
        );
        assert_eq!(kit.volume, 1.0);
        assert_eq!(kit.flags, 0);
        assert_eq!(kit.min_distance, 8.0);
        assert_eq!(kit.distance_cutoff, 45.0);
        assert_eq!(kit.eax_def, 2);

        // The name lookup ignores case.
        let ui = cat.by_name("IGMINIMAPZOOMIN").expect("UI kit by name");
        assert_eq!(ui.id, 823);
        assert_eq!(ui.sound_type, 2, "type 2 = UI");

        let repair = cat.by_name("ITEM_REPAIR").expect("repair UI kit by name");
        assert_eq!(repair.id, 7994);
        assert_eq!(repair.flags & sound_kit_flags::NO_DUPLICATES, 0x20);

        // The joined path of a UI kit resolves to real bytes on the chain.
        let (path, _) = &ui.files[0];
        let bytes = chain.read(path).expect("kit file readable off the chain");
        assert!(
            bytes.len() > 1000,
            "{path} is a real WAV ({} B)",
            bytes.len()
        );
    }

    /// The `EAXDef` census the reverb send is gated on: 0 is the reference's null slot, a channel
    /// that never gets reverb.
    #[test]
    fn real_sound_entries_eaxdef_census() {
        let data = crate::wow_data_or_skip!();
        let mut chain = crate::open_chain(&data).expect("open chain");
        let cat = load_sound_kit_catalog(&mut chain).expect("load sound kits");

        let mut n = [0usize; 3];
        for k in cat.kits.values() {
            assert!(k.eax_def <= 2, "kit {} has EAXDef {}", k.id, k.eax_def);
            n[k.eax_def as usize] += 1;
        }
        assert_eq!(
            (n[0], n[1], n[2]),
            (6241, 4, 2560),
            "the EAXDef census; 5875 read (2072, 2, 2549)"
        );

        // NPC voice lines (`SoundType` 17, which `NPCSounds.dbc` names) are all dry, so NPCs in a
        // reverberant interior carry no echo.
        let voices: Vec<_> = cat.kits.values().filter(|k| k.sound_type == 17).collect();
        assert_eq!(
            voices.len(),
            529,
            "the type-17 NPC voice rows; 5875 had 275"
        );
        assert!(
            voices.iter().all(|k| k.eax_def == 0),
            "every NPC voice kit is authored dry"
        );

        // The control: creature barks mix wet and dry.
        let barks: Vec<_> = cat.kits.values().filter(|k| k.sound_type == 10).collect();
        assert!(
            barks.iter().any(|k| k.eax_def != 0) && barks.iter().any(|k| k.eax_def == 0),
            "creature barks split wet/dry"
        );
    }

    /// An empty directory emits the file alone (26 shipped rows, 1103 `WyvernWingFlap` among them,
    /// whose variations are full paths); a leading separator is kept, as the reference keeps it.
    #[test]
    fn the_variation_join_is_the_reference_s_separator_rule() {
        assert_eq!(
            join_variation("Sound\\Spells", "Dispel_Low_Base.wav"),
            "Sound\\Spells\\Dispel_Low_Base.wav"
        );
        assert_eq!(
            join_variation("Sound\\interface\\", "igNewTaxiNodeDiscovered.wav"),
            "Sound\\interface\\igNewTaxiNodeDiscovered.wav"
        );
        assert_eq!(
            join_variation("", "Sound\\Creature\\Wyvern\\WyvernWingFlap1.wav"),
            "Sound\\Creature\\Wyvern\\WyvernWingFlap1.wav"
        );
        assert_eq!(
            join_variation("\\Sound\\Creature\\Ashbringer\\", "ASH_SPEAK_01.wav"),
            "\\Sound\\Creature\\Ashbringer\\ASH_SPEAK_01.wav",
            "the leading separator survives — the reference emits it and misses too"
        );
    }

    /// Every kit path asked of the real chain. The realm ships a `SoundEntries.dbc` whose rows run
    /// far past the audio it ships with them: 4764 of 16537 variation cells name a file the chain
    /// has not got, spread over 286 directories of which 236 hold no file at all
    /// (`Sound\Creature\LesserManaFiend`, `…\ChineseDragon`, `Sound\Music\ZoneMusic\BloodElf`),
    /// and the dirs that do exist are missing TBC boss voices — Illidan, Akama, Lady Vashj,
    /// Kael'thas, Maiev, Tyrande — plus 552 of `Sound\Doodad`. Playing a kit with no file behind it
    /// is a no-op, here and on the real client.
    ///
    /// What makes that an observation about the data rather than about our join is *where* the
    /// misses fall: of the 2834 kits carrying a dead variation, 2832 have an id past 4623, the last
    /// row 5875 shipped. A faulty separator would miss evenly across old rows and new.
    /// An unconditional separator would also silence kits 1519, 2988 and 3412, each one variation
    /// under a `DirectoryBase` that ends in `\`.
    #[test]
    fn real_sound_entries_paths_resolve_exactly_as_the_reference_s_do() {
        let data = crate::wow_data_or_skip!();
        let mut chain = crate::open_chain(&data).expect("open chain");
        let cat = load_sound_kit_catalog(&mut chain).expect("load sound kits");

        let mut total = 0usize;
        let mut dead: Vec<(u32, &str, &str)> = Vec::new();
        for kit in cat.kits.values() {
            for (path, _) in &kit.files {
                total += 1;
                if !chain.contains(path) {
                    dead.push((kit.id, &kit.name, path));
                }
            }
        }
        dead.sort_unstable();
        assert_eq!(total, 16537, "non-empty variation cells; 5875 had 8961");
        assert_eq!(
            total - dead.len(),
            11773,
            "variations that resolve; 5875 resolved 8934 of its 8961"
        );

        // The distribution is the decode's proof. 4623 was the last row 5875 shipped, so a kit
        // above it is one the realm added; only two kits at or below it miss anything, and both
        // missed in 5875 too — 395 `OgreFidget` wants an `mOgreFidget3.wav` that its directory
        // (37 files present) has not got, and 3792 `WaterFallLarge` a `WaterFall2.wav`.
        let affected: std::collections::BTreeSet<u32> = dead.iter().map(|(id, ..)| *id).collect();
        assert_eq!(affected.len(), 2834, "kits with a dead variation");
        assert_eq!(
            affected
                .iter()
                .copied()
                .filter(|&id| id <= 4623)
                .collect::<Vec<_>>(),
            vec![395, 3792],
            "OgreFidget and WaterFallLarge are the only pre-realm kits that miss"
        );

        // Ten belong to kit 8940, and the quirk is ours to keep: the asset ships, and it is the
        // authored leading `\` the reference emits that cannot reach it.
        let ashbringer: Vec<_> = dead.iter().filter(|(id, ..)| *id == 8940).collect();
        assert_eq!(ashbringer.len(), 10, "every ASH_SPEAK line misses");
        assert!(
            chain.contains("Sound\\Creature\\Ashbringer\\ASH_SPEAK_01.wav"),
            "the asset ships — it is the authored path that cannot reach it"
        );
        assert!(
            ashbringer
                .iter()
                .all(|(.., p)| p.starts_with("\\Sound\\Creature\\Ashbringer\\")),
            "…and the leading separator is why: {ashbringer:?}"
        );

        // 2801 kits have no playable variation at all. Exactly one of them, 3792, predates the
        // realm's additions, so nothing that used to make a sound has gone quiet.
        let mut silent: Vec<u32> = cat
            .kits
            .values()
            .filter(|k| !k.files.is_empty() && !k.files.iter().any(|(p, _)| chain.contains(p)))
            .map(|k| k.id)
            .collect();
        silent.sort_unstable();
        assert_eq!(silent.len(), 2801, "kits with nothing playable");
        assert_eq!(
            silent
                .iter()
                .copied()
                .filter(|&id| id <= 4623)
                .collect::<Vec<_>>(),
            vec![3792],
            "WaterFallLarge is the only pre-realm kit that is wholly silent"
        );
    }
}
