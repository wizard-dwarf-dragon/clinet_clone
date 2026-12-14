//! `WorldMapArea.dbc`, the world map's projection basis: for each continent or zone map, the art
//! folder under `Interface\WorldMap\<name>\` and the world rect its texture covers (vmangos's
//! `WorldMapAreaEntry`, `DBCStructure.h:737`).

use std::collections::HashMap;

use anyhow::{Context, Result};
use dbc::{FieldType, Schema, SchemaField};

use crate::dbc_read::{f32_at, parse, str_at, u32_at};
use crate::Chain;

const WORLD_MAP_AREA: &str = "DBFilesClient\\WorldMapArea.dbc";

/// One `WorldMapArea.dbc` row: a continent or zone map and the world rect its art covers.
#[derive(Clone, Debug)]
pub struct WorldMapArea {
    /// The `Map.dbc` id.
    pub map_id: u32,
    /// `AreaTable.dbc` id of a zone row, `0` for the continent-wide one.
    pub area_id: u32,
    /// The `Interface\WorldMap\<name>\` art folder (also the client-visible internal name).
    pub name: String,
    /// The world rect the art covers: left and right are world Y, top and bottom world X (vmangos's
    /// `y1/y2/x1/x2`).
    pub loc_left: f32,
    pub loc_right: f32,
    pub loc_top: f32,
    pub loc_bottom: f32,
}

/// `WorldMapArea.dbc` rows keyed by `ID`, the id `WorldMapOverlay.worldMapAreaId` joins. File order
/// is kept: the reference's continent index is the file order of the `AreaID` 0 rows (Kalimdor
/// first in 5875), as its builder `0x4a5d00` walks them.
pub struct WorldMapAreaCatalog {
    by_id: HashMap<u32, WorldMapArea>,
    /// Row ids in on-disk record order.
    file_order: Vec<u32>,
}

impl WorldMapAreaCatalog {
    /// The row for `id`.
    pub fn get(&self, id: u32) -> Option<&WorldMapArea> {
        self.by_id.get(&id)
    }

    /// The continent-wide row (`area_id == 0`) for `map_id`: the **first** in file order, as the
    /// reference's own walk takes it.
    ///
    /// 5875 had one such row per map, so the order never mattered. The realm ships two for map 0 —
    /// 14 "Azeroth" and its own 694 "World" — and this used to `find` over the `by_id` `HashMap`,
    /// which made the answer a coin flip between them from run to run. File order settles it on
    /// Azeroth, the row 1.12 shipped.
    pub fn continent(&self, map_id: u32) -> Option<(u32, &WorldMapArea)> {
        self.iter()
            .find(|(_, a)| a.map_id == map_id && a.area_id == 0)
    }

    /// Every row as `(id, row)`, in file order.
    pub fn iter(&self) -> impl Iterator<Item = (u32, &WorldMapArea)> {
        self.file_order
            .iter()
            .filter_map(|id| self.by_id.get(id).map(|a| (*id, a)))
    }

    pub fn len(&self) -> usize {
        self.by_id.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }
}

fn schema() -> Schema {
    let mut s = Schema::new("WorldMapArea");
    for name in ["ID", "MapID", "AreaID"] {
        s.add_field(SchemaField::new(name, FieldType::UInt32));
    }
    s.add_field(SchemaField::new("AreaName", FieldType::String));
    for name in ["LocLeft", "LocRight", "LocTop", "LocBottom"] {
        s.add_field(SchemaField::new(name, FieldType::Float32));
    }
    s
}

/// Read `WorldMapArea.dbc` off the patch chain into a [`WorldMapAreaCatalog`].
pub fn load_world_map_area_catalog(chain: &mut Chain) -> Result<WorldMapAreaCatalog> {
    let bytes = chain
        .read_file(WORLD_MAP_AREA)
        .context("reading WorldMapArea.dbc")?;
    let rs = parse(&bytes, schema(), "WorldMapArea")?;
    let mut by_id = HashMap::with_capacity(rs.records().len());
    let mut file_order = Vec::with_capacity(rs.records().len());
    for r in rs.records() {
        let Some(id) = u32_at(r, 0) else { continue };
        let (
            Some(map_id),
            Some(area_id),
            Some(name),
            Some(loc_left),
            Some(loc_right),
            Some(loc_top),
            Some(loc_bottom),
        ) = (
            u32_at(r, 1),
            u32_at(r, 2),
            str_at(&rs, r, 3),
            f32_at(r, 4),
            f32_at(r, 5),
            f32_at(r, 6),
            f32_at(r, 7),
        )
        else {
            continue;
        };
        file_order.push(id);
        by_id.insert(
            id,
            WorldMapArea {
                map_id,
                area_id,
                name,
                loc_left,
                loc_right,
                loc_top,
                loc_bottom,
            },
        );
    }
    Ok(WorldMapAreaCatalog { by_id, file_order })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The continents, Durotar's rect, and `AreaName` naming a real art folder.
    ///
    /// The realm's table is 175 rows where 5875 had 51, and 43 of them are dropped on purpose:
    /// `AreaName` empty, `AreaID` 0 and the whole rect zero, one per instance map (33 Shadowfang
    /// through 533 Naxxramas, then the realm's own 800s). An instance has no continent art, so
    /// there is nothing for the row to name — but `AreaID == 0` is exactly what
    /// `ui_world_map.rs:146` reads as "this row is a continent", so keeping them would put 43
    /// unnamed continents in `GetMapContinents()`. [`crate::dbc_read::str_at`] folds an empty string to
    /// `None` and the loader's `else { continue }` drops the row, which is the behaviour this test
    /// pins; it is deliberate, not incidental.
    #[test]
    fn real_world_map_area_has_continents_and_durotar_and_art_folder() {
        let data = crate::wow_data_or_skip!();
        let mut chain = crate::open_chain(&data).expect("open chain");
        let cat = load_world_map_area_catalog(&mut chain).expect("load WorldMapArea");
        assert_eq!(
            cat.len(),
            132,
            "the named rows load; 5875 had all 51 of its"
        );

        // The three continent rows, and the third is the realm's: a second sheet over map 0 called
        // "World". 5875 had only Kalimdor and Azeroth, so `GetMapContinents()` grew an entry.
        let mut continents: Vec<(u32, u32, &str)> = cat
            .iter()
            .filter(|(_, a)| a.area_id == 0)
            .map(|(id, a)| (id, a.map_id, a.name.as_str()))
            .collect();
        continents.sort_unstable();
        assert_eq!(
            continents,
            vec![(13, 1, "Kalimdor"), (14, 0, "Azeroth"), (694, 0, "World")]
        );

        // Nothing nameless survived, and no surviving row carries a degenerate rect — the two
        // properties the drop exists to keep.
        assert!(
            cat.iter().all(|(_, a)| !a.name.is_empty()),
            "a nameless row reached the catalog"
        );
        // "World" is named and has art — `Interface\WorldMap\World\World1.blp` ships in
        // patch-M — but all four of its rect columns are zero, and it is the only named row like
        // that. `map_proj::zone_uv`'s `axis` already refuses a zero span and answers 0.0 rather
        // than dividing, so selecting that continent puts a blip in the corner; it does not NaN.
        let degenerate: Vec<(u32, &str)> = cat
            .iter()
            .filter(|(_, a)| a.loc_left == a.loc_right || a.loc_top == a.loc_bottom)
            .map(|(id, a)| (id, a.name.as_str()))
            .collect();
        assert_eq!(
            degenerate,
            vec![(694, "World")],
            "only the realm's World sheet ships a zero rect"
        );
        let world = cat.get(694).expect("row 694");
        assert_eq!(
            (
                world.loc_left,
                world.loc_right,
                world.loc_top,
                world.loc_bottom
            ),
            (0.0, 0.0, 0.0, 0.0)
        );

        let azeroth = cat.get(14).expect("Azeroth continent row (id 14)");
        assert_eq!((azeroth.map_id, azeroth.area_id), (0, 0));
        assert_eq!(azeroth.name, "Azeroth");

        let kalimdor = cat.get(13).expect("Kalimdor continent row (id 13)");
        assert_eq!((kalimdor.map_id, kalimdor.area_id), (1, 0));
        assert_eq!(kalimdor.name, "Kalimdor");

        // Two rows answer map 0 now, and file order must keep picking 1.12's.
        let (azeroth_id, _) = cat.continent(0).expect("Azeroth via continent(0)");
        assert_eq!(
            azeroth_id, 14,
            "not the realm's World row, which is also map 0"
        );
        let (kalimdor_id, _) = cat.continent(1).expect("Kalimdor via continent(1)");
        assert_eq!(kalimdor_id, 13);

        let durotar = cat.get(4).expect("Durotar row (id 4)");
        assert_eq!((durotar.map_id, durotar.area_id), (1, 14));
        assert_eq!(durotar.name, "Durotar");
        assert!((durotar.loc_left - (-1962.5)).abs() < 0.1);
        assert!((durotar.loc_right - (-7250.0)).abs() < 0.1);
        assert!((durotar.loc_top - 1808.3).abs() < 0.1);
        assert!((durotar.loc_bottom - (-1716.7)).abs() < 0.1);

        let art = format!("Interface\\WorldMap\\{0}\\{0}1.blp", durotar.name);
        assert!(
            chain.contains(&art),
            "Durotar's WorldMapArea name resolves to its own art folder: {art}"
        );
    }
}
