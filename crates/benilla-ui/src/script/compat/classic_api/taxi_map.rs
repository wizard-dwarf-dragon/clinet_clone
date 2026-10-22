//! ClassicAPI's `C_TaxiMap`, the one member an addon can answer from file data.
//!
//! 1.12 tells Lua about flight masters only while you are *standing at one*: `NumTaxiNodes` and
//! friends (`script/taxi.rs`) read the open window's session, which the server fills from your
//! known mask, and there is no verb at all for "where are the flight masters". So an addon that
//! wants to draw them has to ship its own hand-built table — which is exactly what pfQuest did,
//! and what pfQuest-octo has now **deleted** in favour of this call: `pfDB.meta.flight` is an
//! empty stub whose own comment says the data "always comes live from the client (ClassicAPI)"
//! (`db/meta.lua:181`), and `pfDatabase:SearchFlightNodes` opens with
//!
//! ```lua
//! if not (C_TaxiMap and C_TaxiMap.GetTaxiNodesForMap) then return maps end
//! ```
//!
//! so without this namespace the layer is not broken, it is *silently empty*: the option stays
//! ticked and nothing is ever drawn. That is grom's "can't see flight master location marks, even
//! tho I have them on".
//!
//! **The contract, and how much of it is known.** `C_TaxiMap` and `GetTaxiNodesForMap` are in the
//! bundled `ClassicAPI.dll`'s string pool beside `nodeID`, `faction`, `reachable`, `state` and the
//! `FlightPathFaction`/`FlightPathState` enum names, so those five field names are this build's
//! own. The `areaID`/`mapX`/`mapY` triple is **not** separately visible there — the pool holds one
//! copy of each string and `C_Map.GetAreaTriggerInfo` already uses all three — so for those the
//! authority is the consumer: `SearchFlightNodes` reads `node.areaID`, `node.mapX`, `node.mapY`,
//! `node.nodeID`, `node.faction` and `node.name`, gates on
//! `if show and node.areaID and node.mapX and node.mapY`, and feeds the pair straight into
//! `pfMap:AddNode` as `meta.x`/`meta.y`, which `UpdateNodes` later divides by 100 — so they are
//! **percentages of the zone rect**, the same units that function's every other node carries.
//!
//! Three members of the namespace are **not** built, and the reason is the same for all three:
//! `GetTaxiRoute`, `GetTaxiPaths` and `GetTaxiPathWaypoints` are route data (`TaxiPath.dbc`,
//! `TaxiPathNode.dbc`), which the app loads for the taxi *window*'s own route search
//! (`ui_taxi/routing.rs`) and has never had reason to push into the VM. Nothing in this install's
//! corpus calls them. `GetAllTaxiNodes` is in the pool too and is presumably the same answer
//! keyed differently; with no caller to read against, guessing its shape would be inventing a
//! contract rather than matching one.
//!
//! Also deliberately absent from each node: `reachable` and `state`. Both are *session* facts —
//! whether this node is known and routable from where you stand — and the window that owns them
//! (`model.taxi`) exists only while a flight master has one open, whereas this catalog answers for
//! every node in the file at any time. A node table that carried `reachable = false` for all 60
//! nodes because no window is open would be a confident wrong answer; absent fields are a
//! truthful "this build does not say". `docs/ADDON_COMPAT.md` carries the row.

use mlua::Lua;

use crate::script::Model;

pub(in crate::script) fn install(lua: &Lua) -> mlua::Result<()> {
    let t = lua.create_table()?;

    // GetTaxiNodesForMap([areaID]) → an array of node tables, 1-based, `ipairs`-walkable.
    //
    // No argument is "every node on every continent", which is how the one caller uses it
    // (`pfQuest/database.lua:896`: its comment spells the no-arg case out). An argument filters to
    // one zone by its `AreaTable` id — the id space the rest of `C_Map` here already speaks
    // (`GetMapWorldSize(areaID)`, `GetMapOverlays(areaID)`), not a modern `uiMapID`, which 1.12
    // has no table for.
    //
    // The order is `TaxiNodes.dbc` row order, as the app pushed it: a stable order the caller can
    // key against, and the file's own.
    t.set(
        "GetTaxiNodesForMap",
        lua.create_function(|lua, area_id: Option<u32>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let out = lua.create_table()?;
            let mut i = 0_i64;
            for node in &model.taxi_catalog {
                if let Some(want) = area_id {
                    if node.area_id != Some(want) {
                        continue;
                    }
                }
                let row = lua.create_table()?;
                row.set("nodeID", node.node_id)?;
                row.set("name", node.name.as_str())?;
                row.set("faction", i64::from(node.faction))?;
                // Written only when resolved, so the caller's `and node.areaID and node.mapX and
                // node.mapY` reads a plain nil for a node on no zone map rather than a sentinel it
                // would have to know about.
                if let Some(area) = node.area_id {
                    row.set("areaID", area)?;
                }
                if let Some((x, y)) = node.map_percent {
                    row.set("mapX", f64::from(x))?;
                    row.set("mapY", f64::from(y))?;
                }
                i += 1;
                out.set(i, row)?;
            }
            Ok(out)
        })?,
    )?;

    lua.globals().set("C_TaxiMap", t)
}

#[cfg(test)]
mod tests {
    use crate::script::{TaxiMapNode, UiScript};

    fn node(node_id: u32, name: &str, faction: u8, area: Option<u32>) -> TaxiMapNode {
        TaxiMapNode {
            node_id,
            name: name.to_owned(),
            faction,
            area_id: area,
            map_percent: area.map(|_| (33.5, 66.5)),
        }
    }

    fn seeded() -> UiScript {
        let mut s = UiScript::new().unwrap();
        s.set_taxi_map_catalog(vec![
            node(2, "Stormwind, Elwynn", 2, Some(12)),
            node(6, "Ironforge, Dun Morogh", 2, Some(1537)),
            // A node on no zone map: resolved to nothing by the app, kept in the list.
            node(99, "Nowhere", 0, None),
        ]);
        s
    }

    /// pfQuest's own loop, run verbatim against the table this hands back: the fields it reads,
    /// the gate it applies, and the `ipairs` walk it applies them in.
    #[test]
    fn the_no_argument_call_answers_every_node_in_pfquests_own_loop() {
        let s = seeded();
        let drawn = s
            .eval::<String>(
                r#"
                local out = ""
                for _, node in ipairs(C_TaxiMap.GetTaxiNodesForMap()) do
                    if node.areaID and node.mapX and node.mapY then
                        out = out .. node.nodeID .. ":" .. node.name .. ":" .. node.faction
                            .. ":" .. node.areaID .. ":" .. node.mapX .. "," .. node.mapY .. " "
                    end
                end
                return out
                "#,
            )
            .unwrap();
        assert_eq!(
            drawn, "2:Stormwind, Elwynn:2:12:33.5,66.5 6:Ironforge, Dun Morogh:2:1537:33.5,66.5 ",
            "file order, every field the caller reads, and the unresolved node gated out by its \
             own test rather than missing from the list"
        );
        assert_eq!(
            s.eval::<i64>("return table.getn(C_TaxiMap.GetTaxiNodesForMap())")
                .unwrap(),
            3,
            "the unresolved node is still in the array — the caller's gate drops it, not us"
        );
    }

    /// An argument narrows to one zone by `AreaTable` id, the id space the rest of this compat
    /// layer's map calls speak.
    #[test]
    fn an_area_id_narrows_the_answer_to_that_zone() {
        let s = seeded();
        assert_eq!(
            s.eval::<String>(
                "local n = C_TaxiMap.GetTaxiNodesForMap(1537) \
                 return table.getn(n) .. \"/\" .. n[1].name"
            )
            .unwrap(),
            "1/Ironforge, Dun Morogh"
        );
        assert_eq!(
            s.eval::<i64>("return table.getn(C_TaxiMap.GetTaxiNodesForMap(4))")
                .unwrap(),
            0,
            "a zone with no flight master answers an empty array, not nil"
        );
    }

    /// The feature test the caller actually writes, which is the whole reason this file exists.
    #[test]
    fn pfquests_own_feature_test_passes() {
        let s = UiScript::new().unwrap();
        assert!(
            s.eval::<bool>(
                "if not (C_TaxiMap and C_TaxiMap.GetTaxiNodesForMap) then return false end \
                 return true"
            )
            .unwrap(),
            "`SearchFlightNodes` returns an empty table before this test passes"
        );
        // Empty catalog, not seeded: still a table, so the loop runs zero times instead of raising.
        assert_eq!(
            s.eval::<i64>("return table.getn(C_TaxiMap.GetTaxiNodesForMap())")
                .unwrap(),
            0
        );
    }
}
