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
//! **The rest of the namespace** is the same two files and the open window. `GetTaxiPaths` and
//! `GetTaxiPathWaypoints` are `TaxiPath.dbc` and `TaxiPathNode.dbc` as the app pushes them beside
//! the node catalog; `GetAllTaxiNodes` and `GetTaxiRoute` answer for the open flight master's
//! window (`model.taxi`, the list `NumTaxiNodes` counts) and are empty without one.
//!
//! Each catalog row carries `reachable`, which is a *file* fact — some hop ends at the node — and
//! not whether this character knows it: the known mask reaches the client only while a window is
//! open, so no row says `isUndiscovered`.
//!
//! **The argument's id space.** A number names a continent by its `Map.dbc` id (`0` Eastern
//! Kingdoms, `1` Kalimdor), which is the published contract. A number no node's continent
//! answers to is read as an `AreaTable` zone id instead, the id space `C_Map` here also accepts:
//! the two cannot collide on shipped data, since no zone numbered like a flight continent has a
//! flight master.

use mlua::{Lua, MultiValue, Table, Value};

use crate::script::taxi::{TaxiMapNode, TaxiNodeType};
use crate::script::{uimap, Model};

/// `Enum.FlightPathState`: the flight master's own node, a node a flight leads to, any other.
const STATE_CURRENT: i64 = 0;
const STATE_REACHABLE: i64 = 1;
const STATE_UNREACHABLE: i64 = 2;

/// A whole number out of a Lua argument; anything else names nothing.
fn whole(v: &Value) -> Option<u32> {
    match v {
        Value::Integer(i) => u32::try_from(*i).ok(),
        Value::Number(n) if n.fract() == 0.0 && *n >= 0.0 && *n <= f64::from(u32::MAX) => {
            Some(*n as u32)
        }
        _ => None,
    }
}

/// One catalog row as its Lua table.
fn node_row(lua: &Lua, model: &Model, node: &TaxiMapNode) -> mlua::Result<Table> {
    let row = lua.create_table()?;
    row.set("nodeID", node.node_id)?;
    row.set("name", node.name.as_str())?;
    row.set("faction", i64::from(node.faction))?;
    row.set("reachable", node.reachable)?;
    row.set("mapID", node.map_id)?;
    row.set("x", f64::from(node.world[0]))?;
    row.set("y", f64::from(node.world[1]))?;
    row.set("z", f64::from(node.world[2]))?;
    // The continent sheet's own 0..1; `(0, 0)` on a map with no continent sheet (a battleground),
    // where the zone fields below are the usable place.
    let (u, v) = model
        .worldmap
        .uimap
        .iter()
        .find(|n| {
            n.map_type == uimap::map_type::CONTINENT && n.continent_map_id == Some(node.map_id)
        })
        .and_then(|cont| uimap::position_on(cont, node.world[0], node.world[1]))
        .unwrap_or((0.0, 0.0));
    row.set(
        "position",
        super::uimap::vector2d(lua, f64::from(u), f64::from(v))?,
    )?;
    // Written only when resolved, so the caller's `and node.areaID and node.mapX and node.mapY`
    // reads a plain nil for a node on no zone map rather than a sentinel it would have to know
    // about.
    if let Some(area) = node.area_id {
        row.set("areaID", area)?;
    }
    if let Some((x, y)) = node.map_percent {
        row.set("mapX", f64::from(x))?;
        row.set("mapY", f64::from(y))?;
    }
    Ok(row)
}

pub(in crate::script) fn install(lua: &Lua) -> mlua::Result<()> {
    let t = lua.create_table()?;

    // GetTaxiNodesForMap([mapID]) → an array of node tables, 1-based, `ipairs`-walkable.
    //
    // No argument, or one that is not a number, is "every node on every continent", which is how
    // pfQuest uses it (`pfQuest/database.lua:896`: its comment spells the no-arg case out). A
    // number filters to one continent, or to one zone (see the module doc).
    //
    // The order is `TaxiNodes.dbc` row order, as the app pushed it: a stable order the caller can
    // key against, and the file's own.
    t.set(
        "GetTaxiNodesForMap",
        lua.create_function(|lua, map_id: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let want = whole(&map_id);
            let by_continent =
                want.is_some_and(|id| model.taxi_catalog.iter().any(|n| n.map_id == id));
            let out = lua.create_table()?;
            let mut i = 0_i64;
            for node in &model.taxi_catalog {
                let keep = match want {
                    None => !matches!(map_id, Value::Integer(_) | Value::Number(_)),
                    Some(id) if by_continent => node.map_id == id,
                    Some(id) => node.area_id == Some(id),
                };
                if !keep {
                    continue;
                }
                i += 1;
                out.set(i, node_row(lua, &model, node)?)?;
            }
            Ok(out)
        })?,
    )?;

    // GetAllTaxiNodes([uiMapID]) → the open flight master's list, one row per `NumTaxiNodes`
    // slot; an empty array with no window open. The argument is accepted and unused: there is one
    // taxi map at a time.
    //
    // `position` is `TaxiNodePosition`'s pair, on the flight-map art from its bottom-left. An
    // unroutable node is not in the window's list at all, so `Unreachable` is only ever the
    // answer for a node typed `DISTANT`.
    t.set(
        "GetAllTaxiNodes",
        lua.create_function(|lua, _map: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let out = lua.create_table()?;
            let Some(open) = model.taxi.as_ref() else {
                return Ok(out);
            };
            for (i, node) in open.nodes.iter().enumerate() {
                let row = lua.create_table()?;
                row.set("slotIndex", i + 1)?;
                row.set("name", node.name.as_str())?;
                row.set("nodeID", node.chain.last().copied().unwrap_or(0))?;
                row.set(
                    "state",
                    match node.node_type {
                        TaxiNodeType::Current => STATE_CURRENT,
                        TaxiNodeType::Reachable => STATE_REACHABLE,
                        TaxiNodeType::Distant => STATE_UNREACHABLE,
                    },
                )?;
                row.set(
                    "position",
                    super::uimap::vector2d(lua, f64::from(node.pos.0), f64::from(node.pos.1))?,
                )?;
                out.set(i + 1, row)?;
            }
            Ok(out)
        })?,
    )?;

    // GetTaxiPaths() → every directed hop in `TaxiPath.dbc`, lowest path id first.
    t.set(
        "GetTaxiPaths",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let out = lua.create_table_with_capacity(model.taxi_paths.len(), 0)?;
            for (i, path) in model.taxi_paths.iter().enumerate() {
                let row = lua.create_table()?;
                row.set("pathID", path.path_id)?;
                row.set("fromNodeID", path.from)?;
                row.set("toNodeID", path.to)?;
                row.set("cost", path.cost)?;
                out.set(i + 1, row)?;
            }
            Ok(out)
        })?,
    )?;

    // GetTaxiPathWaypoints(pathID) → the hop's points in flight order, each `{x, y, z, mapID}`;
    // no values for an id that names no hop or a hop with no points.
    t.set(
        "GetTaxiPathWaypoints",
        lua.create_function(|lua, path_id: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let path = whole(&path_id).and_then(|id| {
                model
                    .taxi_paths
                    .binary_search_by_key(&id, |p| p.path_id)
                    .ok()
                    .map(|i| &model.taxi_paths[i])
            });
            let Some(path) = path.filter(|p| !p.points.is_empty()) else {
                return Ok(MultiValue::new());
            };
            let out = lua.create_table_with_capacity(path.points.len(), 0)?;
            for (i, (map_id, pos)) in path.points.iter().enumerate() {
                let row = lua.create_table()?;
                row.set("x", f64::from(pos[0]))?;
                row.set("y", f64::from(pos[1]))?;
                row.set("z", f64::from(pos[2]))?;
                row.set("mapID", *map_id)?;
                out.set(i + 1, row)?;
            }
            Ok(MultiValue::from_vec(vec![Value::Table(out)]))
        })?,
    )?;

    // GetTaxiRoute(slotIndex) → the `TaxiNodes.dbc` ids `TakeTaxiNode(slotIndex)` would fly, the
    // flight master's node first; no values with no window, for a slot that is not listed, and
    // for the current node, which is no flight.
    t.set(
        "GetTaxiRoute",
        lua.create_function(|lua, slot: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let chain = whole(&slot)
                .and_then(|i| usize::try_from(i).ok()?.checked_sub(1))
                .and_then(|i| model.taxi.as_ref()?.nodes.get(i))
                .map(|n| &n.chain)
                .filter(|c| c.len() >= 2);
            let Some(chain) = chain else {
                return Ok(MultiValue::new());
            };
            let out = lua.create_sequence_from(chain.iter().copied())?;
            Ok(MultiValue::from_vec(vec![Value::Table(out)]))
        })?,
    )?;

    lua.globals().set("C_TaxiMap", t)
}

#[cfg(test)]
mod tests {
    use crate::script::{
        TaxiMapNode, TaxiMapPath, TaxiNodeType, TaxiUiNode, TaxiUiState, UiScript,
    };

    fn node(node_id: u32, name: &str, faction: u8, area: Option<u32>) -> TaxiMapNode {
        TaxiMapNode {
            node_id,
            name: name.to_owned(),
            faction,
            area_id: area,
            map_percent: area.map(|_| (33.5, 66.5)),
            map_id: if node_id == 99 { 1 } else { 0 },
            world: [-8840.0, 490.0, 110.0],
            reachable: node_id != 6,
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

    /// A number is a `Map.dbc` continent first, and every row carries the file facts the contract
    /// lists beside the zone placement.
    #[test]
    fn a_map_id_narrows_to_one_continent_and_rows_carry_the_file_facts() {
        let s = seeded();
        assert_eq!(
            s.eval::<String>(
                r#"local n = C_TaxiMap.GetTaxiNodesForMap(0)
                   local k = C_TaxiMap.GetTaxiNodesForMap(1)
                   local a = n[1]
                   return table.getn(n) .. "/" .. table.getn(k) .. "/" .. k[1].name .. "/"
                      .. a.mapID .. "/" .. a.x .. "/" .. a.y .. "/" .. a.z .. "/"
                      .. tostring(a.reachable) .. tostring(n[2].reachable) .. "/"
                      .. type(a.position.x) .. type(a.position.GetXY)"#
            )
            .unwrap(),
            "2/1/Nowhere/0/-8840/490/110/truefalse/numberfunction"
        );
        // A number that is neither a continent nor a zone with a flight master is an empty array;
        // a non-number is the whole table.
        assert_eq!(
            s.eval::<String>(
                r#"return table.getn(C_TaxiMap.GetTaxiNodesForMap(530)) .. "/"
                      .. table.getn(C_TaxiMap.GetTaxiNodesForMap(-1)) .. "/"
                      .. table.getn(C_TaxiMap.GetTaxiNodesForMap("x"))"#
            )
            .unwrap(),
            "0/0/3"
        );
    }

    /// The path table and one hop's polyline, and the no-values answer for an unknown hop.
    #[test]
    fn paths_and_waypoints_answer_from_the_pushed_files() {
        let mut s = seeded();
        s.set_taxi_map_paths(vec![
            TaxiMapPath {
                path_id: 94,
                from: 6,
                to: 2,
                cost: 110,
                points: vec![(0, [1.0, 2.0, 3.0]), (0, [4.0, 5.0, 6.0])],
            },
            TaxiMapPath {
                path_id: 7,
                from: 2,
                to: 6,
                cost: 50,
                points: vec![],
            },
        ]);
        assert_eq!(
            s.eval::<String>(
                r#"local p = C_TaxiMap.GetTaxiPaths()
                   local w = C_TaxiMap.GetTaxiPathWaypoints(94)
                   return table.getn(p) .. ":" .. p[1].pathID .. ">" .. p[2].pathID .. ":"
                      .. p[2].fromNodeID .. "-" .. p[2].toNodeID .. "@" .. p[2].cost .. ":"
                      .. table.getn(w) .. ":" .. w[2].x .. "," .. w[2].y .. "," .. w[2].z
                      .. "," .. w[2].mapID .. ":"
                      .. select('#', C_TaxiMap.GetTaxiPathWaypoints(7))
                      .. select('#', C_TaxiMap.GetTaxiPathWaypoints(8))
                      .. select('#', C_TaxiMap.GetTaxiPathWaypoints("x"))"#
            )
            .unwrap(),
            "2:7>94:6-2@110:2:4,5,6,0:000"
        );
    }

    /// The open window's list and the chain a slot flies; both are empty with no window.
    #[test]
    fn the_open_window_answers_its_nodes_and_routes() {
        let mut s = seeded();
        assert_eq!(
            s.eval::<String>(
                "return table.getn(C_TaxiMap.GetAllTaxiNodes()) .. '/'                  .. select('#', C_TaxiMap.GetTaxiRoute(1))"
            )
            .unwrap(),
            "0/0"
        );
        s.set_taxi(Some(TaxiUiState {
            art: "Interface\\TaxiFrame\\TAXIMAP0".into(),
            nodes: vec![
                TaxiUiNode {
                    name: "Stormwind, Elwynn".into(),
                    node_type: TaxiNodeType::Current,
                    pos: (0.5, 0.25),
                    cost: 0,
                    routes: vec![],
                    chain: vec![2],
                },
                TaxiUiNode {
                    name: "Ironforge, Dun Morogh".into(),
                    node_type: TaxiNodeType::Reachable,
                    pos: (0.75, 0.5),
                    cost: 50,
                    routes: vec![],
                    chain: vec![2, 4, 6],
                },
            ],
        }));
        assert_eq!(
            s.eval::<String>(
                r#"local n = C_TaxiMap.GetAllTaxiNodes(1415)
                   local r = C_TaxiMap.GetTaxiRoute(2)
                   return table.getn(n) .. ":" .. n[1].slotIndex .. n[1].state .. n[1].nodeID
                      .. ":" .. n[2].slotIndex .. n[2].state .. n[2].nodeID .. n[2].name
                      .. ":" .. n[2].position.x .. "," .. n[2].position.y
                      .. ":" .. table.concat(r, ">") .. ":"
                      .. select('#', C_TaxiMap.GetTaxiRoute(1))
                      .. select('#', C_TaxiMap.GetTaxiRoute(3))
                      .. select('#', C_TaxiMap.GetTaxiRoute(0))
                      .. select('#', C_TaxiMap.GetTaxiRoute())"#
            )
            .unwrap(),
            "2:102:216Ironforge, Dun Morogh:0.75,0.5:2>4>6:0000"
        );
    }

    /// A number no node's continent answers to is an `AreaTable` zone id, the id space the rest
    /// of this compat layer's map calls also accept.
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
