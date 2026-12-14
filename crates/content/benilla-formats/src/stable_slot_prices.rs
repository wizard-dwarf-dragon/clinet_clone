//! `StableSlotPrices.dbc`: the copper price of each hunter stable slot, with no sentinel tail, so
//! a row id is a slot number. `CMSG_BUY_STABLE_SLOT` carries no index: the server buys
//! `m_stableSlots + 1` itself (`NPCHandler.cpp:704-729`).
//!
//! The realm sells **four** slots where 1.12 sold two (5 silver, 5 gold): it adds 250 gold and a
//! fourth at one copper, its own `PetStable.lua` declares `NUM_PET_STABLE_SLOTS = 4`, and its
//! `WoW.exe` caps the purchase at four (`0x4cb0c4`, `cmp $0x4` on the bought count). That is three
//! independent sources agreeing, against vmangos's `MAX_PET_STABLES` 2 (`Objects/Pet.h:37`) and
//! the stock `NUM_PET_STABLE_SLOTS` 2, which are 1.12's. [`crate::StableSlotPrices`]'s consumer
//! `benilla_ui::script::stable` carries the window's matching `NUM_STABLE_SLOTS`.

use anyhow::{Context, Result};
use benilla_dbc::{FieldType, Schema, SchemaField};
use std::collections::HashMap;

use crate::dbc::{parse, u32_at};
use crate::Chain;

const STABLE_SLOT_PRICES: &str = "DBFilesClient\\StableSlotPrices.dbc";

/// Row id (1-based slot number) → price in copper.
pub struct StableSlotPrices(HashMap<u32, u32>);

impl StableSlotPrices {
    /// The price of slot `purchased_count + 1`; `None` once both are owned, where the stock UI
    /// hides the purchase button (`PetStable.lua:196-199`).
    pub fn next_slot_price(&self, purchased_count: u8) -> Option<u32> {
        self.0.get(&(u32::from(purchased_count) + 1)).copied()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

fn schema() -> Schema {
    let mut s = Schema::new("StableSlotPrices");
    s.add_field(SchemaField::new("ID", FieldType::UInt32));
    s.add_field(SchemaField::new("Price", FieldType::UInt32));
    s.set_key_field("ID");
    s
}

/// Load `StableSlotPrices.dbc` from the patch chain.
pub fn load_stable_slot_prices(chain: &mut Chain) -> Result<StableSlotPrices> {
    let bytes = chain
        .read_file(STABLE_SLOT_PRICES)
        .with_context(|| format!("reading {STABLE_SLOT_PRICES}"))?;
    table_from(&bytes)
}

fn table_from(bytes: &[u8]) -> Result<StableSlotPrices> {
    let rs = parse(bytes, schema(), "StableSlotPrices")?;
    let mut prices = HashMap::with_capacity(rs.records().len());
    for r in rs.records() {
        if let (Some(id), Some(price)) = (u32_at(r, 0), u32_at(r, 1)) {
            prices.insert(id, price);
        }
    }
    Ok(StableSlotPrices(prices))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shipped 53-byte file: a 20-byte header, four 8-byte records, a 1-byte string block.
    /// 1.12's was 37 bytes and stopped after `[2, 50_000]`.
    fn synthesize() -> Vec<u8> {
        let rows: &[[u32; 2]] = &[[1, 500], [2, 50_000], [3, 2_500_000], [4, 1]];
        let mut dbc = Vec::new();
        dbc.extend_from_slice(b"WDBC");
        dbc.extend_from_slice(&(rows.len() as u32).to_le_bytes());
        dbc.extend_from_slice(&2u32.to_le_bytes()); // field count
        dbc.extend_from_slice(&8u32.to_le_bytes()); // record size
        dbc.extend_from_slice(&1u32.to_le_bytes()); // string block size
        for r in rows {
            for v in r {
                dbc.extend_from_slice(&v.to_le_bytes());
            }
        }
        dbc.push(0); // the string block's lone terminator
        dbc
    }

    #[test]
    fn the_shipped_ladder_prices_each_next_slot() {
        let t = table_from(&synthesize()).expect("parse");
        assert_eq!(t.len(), 4, "the realm ships four; 5875 shipped two");
        assert_eq!(t.next_slot_price(0), Some(500), "5 silver");
        assert_eq!(t.next_slot_price(1), Some(50_000), "5 gold");
        assert_eq!(t.next_slot_price(2), Some(2_500_000), "250 gold");
        assert_eq!(t.next_slot_price(3), Some(1), "and a copper for the fourth");
        assert_eq!(t.next_slot_price(4), None, "no fifth to sell");
    }

    #[test]
    fn the_golden_matches_the_installed_table() {
        let data = crate::wow_data_or_skip!();
        let mut chain = Chain::open(&data).expect("open patch chain");
        let real = load_stable_slot_prices(&mut chain).expect("load real StableSlotPrices.dbc");
        let golden = table_from(&synthesize()).expect("parse golden");
        assert_eq!(real.len(), golden.len());
        for purchased in 0..5u8 {
            assert_eq!(
                real.next_slot_price(purchased),
                golden.next_slot_price(purchased),
                "slot {} price drifted from the golden",
                purchased + 1
            );
        }
    }
}
