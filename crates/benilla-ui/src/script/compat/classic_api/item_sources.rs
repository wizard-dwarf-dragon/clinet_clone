//! ClassicAPI's item readers over the vendor and auction windows, and the read-only half of
//! `C_Loot`.
//!
//! - `GetBuybackItemLink(slot)`: the link of a buyback row, which 1.12 never exposes.
//! - `GetAuctionSellItemID()`: the id of the item in the auction sell slot.
//! - `CanCancelAuction(index)`: whether an `"owner"` row is there to cancel.
//! - `C_Loot.IsScanInProgress()` / `C_Loot.GetLastScanResults()`: the state of a corpse scan.
//!
//! # `C_Loot` is two readers
//!
//! The namespace's verbs (`LootUnit`, `LootUnitItem`, `ScanNearbyLoot`, `LootAllCorpses`) open
//! loot sessions on corpses the player never clicked, and `GetNearbyLootableUnits` exists to feed
//! them. None of them is here: nothing in this client loots without a click. With no scan to run,
//! the two readers' answers are constants, and they are the documented ones for a client that
//! has not scanned: not in progress, and an empty result list.

use mlua::{Lua, MultiValue, Table, Value};

use crate::script::auction::OWNER;
use crate::script::Model;

pub(super) fn install_loot(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    t.set("IsScanInProgress", lua.create_function(|_, ()| Ok(false))?)?;
    // A fresh table per call: the caller may keep or edit what it is handed.
    t.set(
        "GetLastScanResults",
        lua.create_function(|lua, ()| lua.create_table())?,
    )?;
    Ok(t)
}

pub(super) fn install_globals(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();

    // `GetBuybackItemLink(slot)` → the sold item's own link (enchant and random suffix included),
    // nil for an empty slot, a slot past the twelve, and with no vendor open.
    g.set(
        "GetBuybackItemLink",
        lua.create_function(|lua, slot: Value| {
            let slot = match slot {
                Value::Integer(i) => i,
                Value::Number(n) => n as i64,
                _ => return Err(mlua::Error::runtime("Usage: GetBuybackItemLink(slot)")),
            };
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(usize::try_from(slot)
                .ok()
                .and_then(|n| n.checked_sub(1))
                .and_then(|n| model.merchant.as_ref()?.buyback.get(n)?.link.clone()))
        })?,
    )?;

    // `GetAuctionSellItemID()` → the id of the item placed in the sell slot, nil for an empty one.
    g.set(
        "GetAuctionSellItemID",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(model
                .auction_sell_item
                .as_ref()
                .map(|it| it.item_id)
                .filter(|id| *id != 0))
        })?,
    )?;

    // `CanCancelAuction(index)` → 1 for a row of the `"owner"` list, nil for an index with no
    // row, and no value at all while the auction house is closed. Every owner row is a running
    // auction, so being listed is the whole test; the cancel fee is not looked at.
    g.set(
        "CanCancelAuction",
        lua.create_function(|lua, index: Value| {
            let index = match index {
                Value::Integer(i) => i,
                Value::Number(n) => n as i64,
                _ => return Err(mlua::Error::runtime("Usage: CanCancelAuction(index)")),
            };
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(auction) = model.auction.as_ref() else {
                return Ok(MultiValue::new());
            };
            let listed = usize::try_from(index)
                .ok()
                .and_then(|n| n.checked_sub(1))
                .is_some_and(|n| n < auction.lists[OWNER].rows.len());
            Ok(MultiValue::from_vec(vec![if listed {
                Value::Integer(1)
            } else {
                Value::Nil
            }]))
        })?,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::script::{
        AuctionItemRow, AuctionListState, AuctionState, MerchantItem, MerchantState, UiScript,
    };

    #[test]
    fn a_buyback_row_answers_its_link() {
        let mut s = UiScript::new().unwrap();
        assert!(s
            .eval::<bool>("return GetBuybackItemLink(1) == nil")
            .unwrap());
        let link = "|cff1eff00|Hitem:15210:0:1547:0|h[Raider's Broadsword of the Boar]|h|r";
        s.set_merchant(Some(MerchantState {
            buyback: vec![MerchantItem {
                item_id: 15210,
                link: Some(link.into()),
                ..Default::default()
            }],
            ..Default::default()
        }));
        assert_eq!(
            s.eval::<String>("return GetBuybackItemLink(1)").unwrap(),
            link
        );
        assert!(s
            .eval::<bool>(
                "return GetBuybackItemLink(2) == nil and GetBuybackItemLink(0) == nil
                        and GetBuybackItemLink(13) == nil"
            )
            .unwrap());
        assert!(s
            .eval::<String>("local ok, err = pcall(GetBuybackItemLink) return tostring(err)")
            .unwrap()
            .contains("Usage: GetBuybackItemLink(slot)"));
    }

    #[test]
    fn can_cancel_auction_tells_closed_from_no_row() {
        let mut s = UiScript::new().unwrap();
        assert_eq!(s.arity("CanCancelAuction(1)").unwrap(), 0);
        let mut state = AuctionState::default();
        state.lists[2] = AuctionListState {
            rows: vec![AuctionItemRow {
                auction_id: 7,
                item_id: 2589,
                ..Default::default()
            }],
            total: 1,
            ..Default::default()
        };
        s.set_auction(Some(state));
        assert_eq!(s.eval::<i64>("return CanCancelAuction(1)").unwrap(), 1);
        assert_eq!(s.arity("CanCancelAuction(2)").unwrap(), 1);
        assert!(s
            .eval::<bool>("return CanCancelAuction(2) == nil and CanCancelAuction(0) == nil")
            .unwrap());
        assert!(s
            .eval::<String>("local ok, err = pcall(CanCancelAuction, 'x') return tostring(err)")
            .unwrap()
            .contains("Usage: CanCancelAuction(index)"));
    }

    #[test]
    fn the_loot_namespace_reports_no_scan() {
        let s = UiScript::new().unwrap();
        assert!(s
            .eval::<bool>(
                "return C_Loot.IsScanInProgress() == false
                        and next(C_Loot.GetLastScanResults()) == nil
                        and C_Loot.LootUnit == nil and C_Loot.ScanNearbyLoot == nil"
            )
            .unwrap());
        assert!(s
            .eval::<bool>("return GetAuctionSellItemID() == nil")
            .unwrap());
    }
}
