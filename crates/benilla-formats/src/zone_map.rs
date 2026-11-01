//! `Interface\WorldMap\<AreaName>.zmp` (`0x845374`), named by the continent's `WorldMapArea` row:
//! a 128×128 row-major grid of `AreaTable.dbc` ids over the 64×64-tile world, two cells per tile
//! edge. The world map resolves the cell under the cursor to a zone through it (`0x4a6ec0`); the
//! loader (`0x4a5d00`) remaps cells to `WorldMapArea` ids.

use anyhow::{bail, Context, Result};

use crate::chain::Chain;

/// Cells per grid edge (half-ADT: 128 cells over 64 tiles).
pub const ZONE_MAP_EDGE: usize = 128;

/// Load `Interface\WorldMap\<area_name>.zmp` as raw `AreaTable.dbc` ids. A missing file is an
/// error here, where the client leaves its grid zeroed.
pub fn load_zone_map(chain: &mut Chain, area_name: &str) -> Result<Vec<u32>> {
    let path = format!("Interface\\WorldMap\\{area_name}.zmp");
    let bytes = chain
        .read_file(&path)
        .with_context(|| format!("reading {path}"))?;
    if bytes.len() != ZONE_MAP_EDGE * ZONE_MAP_EDGE * 4 {
        bail!(
            "{path}: expected {} bytes (128×128 u32), got {}",
            ZONE_MAP_EDGE * ZONE_MAP_EDGE * 4,
            bytes.len()
        );
    }
    Ok(bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cell 12735 is Goldshire: row from wx = -9450, column from wy = 60.
    ///
    /// The realm repainted both bitmaps (its own copies in patch-3 and patch-4) at a coarser
    /// granularity: every id it writes is a **zone**, where 1.12 wrote sub-areas and left the
    /// client to roll them up. Azeroth carries 1874 labelled cells over 34 distinct ids, all
    /// zone-level, where `patch.MPQ` had 2630 over 334 of which 310 were sub-areas — Northshire
    /// Valley, Crystal Lake, Fargodeep Mine. Comparing the two after the one-hop parent rollup
    /// `ui_world_map.rs:193` applies: 1280 cells agree, 534 name a *different* zone, 816 lost a
    /// zone and 60 gained one, so this is a redrawn map and not a mechanical flattening.
    ///
    /// Nothing of ours needed changing — the rollup is simply a no-op on an already-flat grid —
    /// and the cost is that the ~800 cells the realm left blank name no zone on hover.
    #[test]
    fn real_azeroth_zone_map_goldshire_cell() {
        let data = crate::wow_data_or_skip!();
        let mut chain = crate::open_chain(&data).expect("open chain");
        let grid = load_zone_map(&mut chain, "Azeroth").expect("load Azeroth.zmp");
        assert_eq!(grid.len(), 16384);
        assert_eq!(grid[12735], 12, "the Goldshire cell is Elwynn Forest");
        let nonzero = grid.iter().filter(|&&v| v != 0).count();
        assert_eq!(nonzero, 1874, "labelled cells; 1.12's file had 2630");

        // The structural claim behind that number, and the one a decode slip would break: every
        // labelled cell names a real `AreaTable` row that is itself a zone. 1.12's file fails this.
        let areas = crate::load_area_table_catalog(&mut chain).expect("load AreaTable");
        let not_a_zone: Vec<u32> = {
            let mut v: Vec<u32> = grid
                .iter()
                .copied()
                .filter(|&id| id != 0)
                .filter(|&id| areas.get(id).is_none_or(|r| r.zone_id != 0))
                .collect();
            v.sort_unstable();
            v.dedup();
            v
        };
        assert!(
            not_a_zone.is_empty(),
            "every labelled cell is a top-level zone: {not_a_zone:?}"
        );
        let distinct: std::collections::BTreeSet<u32> =
            grid.iter().copied().filter(|&v| v != 0).collect();
        assert_eq!(
            distinct.len(),
            34,
            "distinct zones painted; 1.12 had 334 ids"
        );
    }
}
