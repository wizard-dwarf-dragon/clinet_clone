//! The whole `TaxiNodes.dbc` table, resolved to zones and map percentages, for ClassicAPI's
//! `C_TaxiMap.GetTaxiNodesForMap` (`benilla-ui`'s `compat/classic_api/taxi_map.rs`, which carries
//! the contract and why each field is the shape it is).
//!
//! Separate from [`super::routing`], which answers for the *open* taxi window: that list is the
//! player's known mask, typed and priced against where they stand, and it exists only while a
//! flight master has the frame up. This one is file data — every node, known or not — and it is
//! what an addon drawing flight masters on a map needs.
//!
//! **Seeded at world entry, before the interface loads**, and that timing is not incidental: the
//! one consumer replays its saved tracking selections once on `PLAYER_ENTERING_WORLD` and then
//! calls `this:UnregisterAllEvents()` (`pfQuest/database.lua:131-151`). A catalog pushed a frame
//! later is a catalog pushed after the only read, and the flight-master layer then stays empty for
//! the whole session with the option still ticked — which is exactly the shape of the bug this
//! answers.

use std::collections::HashSet;

use benilla_formats::{
    load_taxi_nodes, load_taxi_path_nodes, load_taxi_paths, TaxiNode, TaxiNodes, TaxiPathNodes,
    TaxiPaths,
};
use benilla_ui::script::{TaxiMapNode, TaxiMapPath, UiScript};
use bevy::prelude::*;

use crate::ui_world_map::WorldMapUiData;

/// ClassicAPI's `Enum.FlightPathFaction`, whose three names are in the bundled `ClassicAPI.dll`'s
/// string pool (`Neutral`, `Horde`, `Alliance`) in this order.
const FLIGHT_NEUTRAL: u8 = 0;
const FLIGHT_HORDE: u8 = 1;
const FLIGHT_ALLIANCE: u8 = 2;

/// Whom a node serves, from its two `MountCreatureID` columns; `None` is "not a flight master".
///
/// That pair *is* the faction gate in the reference: the taxi window asks for the mount of the
/// player's own half (`0x4a2650`), so a node with only the Horde column filled is a Horde node and
/// a node with both serves either side, which is neutral.
///
/// A row with **neither** filled is not reported at all, because in the reference's own terms it
/// is not a flight master: nobody can be given a mount there, and the real table uses those rows
/// for boat and zeppelin endpoints — on this install they are exactly the eight `Transport, …`,
/// `… Ferry` and `Generic, World target for Zeppelin Paths` rows. The consumer labels every row it
/// receives "Flight Master" (`SearchFlightNodes` sets `meta.spawntype` unconditionally), so
/// passing them on would put flight-master pins on the Menethil docks. The risk runs the other
/// way too and was weighed: a *custom* OctoWoW flight point with unfilled mount columns would be
/// dropped here — but such a row cannot work on the reference client either, since the flight
/// itself needs the mount, so a server shipping one has a broken node, not a hidden one. The seed
/// logs the count either way.
fn faction_of(node: &TaxiNode) -> Option<u8> {
    match (node.mount_horde != 0, node.mount_alliance != 0) {
        (true, false) => Some(FLIGHT_HORDE),
        (false, true) => Some(FLIGHT_ALLIANCE),
        (true, true) => Some(FLIGHT_NEUTRAL),
        (false, false) => None,
    }
}

/// Whether a zone called `name` is the zone a `TaxiNodes.dbc` name part claims.
///
/// A prefix at a word boundary, because the file abbreviates: "Stranglethorn" for "Stranglethorn
/// Vale", "Hillsbrad" for "Hillsbrad Foothills", "Stormwind" for "Stormwind City". The boundary
/// is what keeps it from being a loose `starts_with` — one part must not claim a zone whose name
/// merely begins with the same letters.
fn zone_name_claimed_by(name: &str, part: &str) -> bool {
    name.len() >= part.len()
        && name[..part.len()].eq_ignore_ascii_case(part)
        && name[part.len()..]
            .chars()
            .next()
            .is_none_or(char::is_whitespace)
}

/// The zone a node belongs to, and where it sits on that zone's map.
///
/// Geometry proposes and the **name decides**, in that order, and the order is the point. These
/// rects are axis-aligned boxes around irregular zones, so a node near a border is often inside
/// two or three of them and no purely geometric rule gets every row right: "smallest box wins"
/// misfiled a dozen of this install's ~70 rows (Crossroads under Mulgore, Aerie Peak under
/// Alterac Mountains), and "most central box wins" — much better, and what
/// [`WorldMapUiData::zones_at`] sorts by — still puts Talonbranch Glade in Darkshore and Nijel's
/// Point in Stonetalon, each losing to a neighbour by about one percent of inset.
///
/// But the file names its own answer: `TaxiNodes.dbc` calls these rows "`<place>, <zone>`"
/// ("Crossroads, The Barrens") and a city's row leads with the city, which is itself a zone
/// ("Ironforge, Dun Morogh"). So each comma-separated part is tried in order against the
/// candidates' `AreaTable` names, and the first that matches one wins — which picks Ironforge over
/// Dun Morogh for the city rows *and* Felwood over Darkshore for the border ones, from the same
/// rule. The match allows the file's abbreviations (the zone name may continue past the part:
/// "Stranglethorn" names "Stranglethorn Vale", "Stormwind" names "Stormwind City") but only on a
/// word boundary.
///
/// A name that matches no candidate falls back to the most central box: that is every `Transport,
/// …` and `Generic, …` row, and any custom node whose name does not follow the convention.
/// Geometry stays the final authority on *placement* either way — a zone is only ever considered
/// if the node is inside its rect, because `mapX`/`mapY` are percentages of that rect and a point
/// outside it has no meaningful ones.
fn resolve(
    node: &TaxiNode,
    data: &WorldMapUiData,
    areas: &benilla_formats::AreaTableCatalog,
    arrivals: &HashSet<u32>,
) -> Option<TaxiMapNode> {
    let faction = faction_of(node)?;
    let candidates = data.zones_at(node.map_id, node.pos[0], node.pos[1]);
    let named = node.name.split(", ").find_map(|part| {
        candidates.iter().find(|(area, _)| {
            areas
                .name(*area)
                .is_some_and(|name| zone_name_claimed_by(name, part))
        })
    });
    let placed = named.or(candidates.first());
    Some(TaxiMapNode {
        node_id: node.id,
        name: node.name.clone(),
        faction,
        area_id: placed.map(|(area, _)| *area),
        // Percent, not UV, because that is the unit the consumer stores and divides by 100 again
        // when it places a pin (`pfMap:AddNode` → `UpdateNodes`).
        map_percent: placed.map(|(_, (u, v))| (u * 100.0, v * 100.0)),
        map_id: node.map_id,
        world: node.pos,
        reachable: arrivals.contains(&node.id),
    })
}

/// Build the catalog in `TaxiNodes.dbc` row order, lowest id first.
///
/// File order rather than the resolver's walk order, so the array index a caller keys by is stable
/// across sessions: [`TaxiNodes::rows`] iterates a `HashMap`.
///
/// Every faction-serving row is kept, whether or not a `TaxiPath.dbc` hop touches it: a realm's
/// own flight point can stand in the node table with its routes known only to the server. What
/// the path table does say is carried per row, as `reachable` — some hop ends there.
pub(crate) fn taxi_map_catalog(
    nodes: &TaxiNodes,
    paths: &TaxiPaths,
    data: &WorldMapUiData,
    areas: &benilla_formats::AreaTableCatalog,
) -> Vec<TaxiMapNode> {
    let arrivals: HashSet<u32> = paths.rows().map(|p| p.to).collect();
    let mut rows: Vec<&TaxiNode> = nodes.rows().collect();
    rows.sort_by_key(|n| n.id);
    rows.into_iter()
        .filter_map(|n| resolve(n, data, areas, &arrivals))
        .collect()
}

/// `TaxiPath.dbc` joined to `TaxiPathNode.dbc`, for `C_TaxiMap.GetTaxiPaths` and
/// `GetTaxiPathWaypoints`. A hop with no points keeps its row and an empty polyline.
pub(crate) fn taxi_map_paths(paths: &TaxiPaths, points: &TaxiPathNodes) -> Vec<TaxiMapPath> {
    paths
        .rows()
        .map(|p| TaxiMapPath {
            path_id: p.id,
            from: p.from,
            to: p.to,
            cost: p.cost,
            points: points
                .path(p.id)
                .unwrap_or_default()
                .iter()
                .map(|n| (n.map_id, n.pos))
                .collect(),
        })
        .collect()
}

/// Push the catalog into a freshly loaded VM, from
/// [`crate::ui_script::load_ingame_ui_on_world_entry`].
pub(crate) fn seed_taxi_map_catalog(world: &mut World, script: &mut UiScript) {
    let (Some(data), Some(areas)) = (
        world.get_resource::<WorldMapUiData>(),
        world.get_resource::<crate::area::AreaTableRes>(),
    ) else {
        // No map catalog means no rects to resolve against, and a node list with no zone is a
        // list the caller's own gate drops row by row — nothing to push.
        return;
    };
    // One read of the three files: this edge runs before `load_taxi_catalogs` has necessarily had
    // a frame, and the waypoint table is not part of the window's catalogs at all.
    let Some(assets) = world.get_resource::<benilla_assets::WorldAssets>() else {
        return;
    };
    let (nodes, paths, points) = {
        use benilla_assets::LockRecover;
        let mut chain = assets.chain.lock_recover();
        let nodes = match load_taxi_nodes(&mut chain) {
            Ok(n) => n,
            Err(e) => {
                warn!("taxi map: TaxiNodes.dbc unavailable ({e:#}) — no flight-master catalog");
                return;
            }
        };
        let paths = match load_taxi_paths(&mut chain) {
            Ok(p) => p,
            Err(e) => {
                warn!("taxi map: TaxiPath.dbc unavailable ({e:#}) — no flight-master catalog");
                return;
            }
        };
        (nodes, paths, load_taxi_path_nodes(&mut chain).ok())
    };
    let nodes = &nodes;
    if let Some(points) = &points {
        script.set_taxi_map_paths(taxi_map_paths(&paths, points));
    }
    let catalog = taxi_map_catalog(nodes, &paths, data, &areas.0);
    let placed = catalog.iter().filter(|n| n.area_id.is_some()).count();
    info!(
        "taxi map: catalog — {} of {} row(s) serve a faction, {placed} placed on a zone map, \
         {} on no map",
        catalog.len(),
        nodes.len(),
        catalog.len() - placed,
    );
    script.set_taxi_map_catalog(catalog);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: u32, map_id: u32, pos: [f32; 3], horde: u32, alliance: u32) -> TaxiNode {
        TaxiNode {
            id,
            map_id,
            pos,
            name: format!("node {id}"),
            mount_horde: horde,
            mount_alliance: alliance,
        }
    }

    /// The two mount columns are the faction gate, and a row with neither is not a flight master
    /// at all — see [`faction_of`].
    #[test]
    fn the_mount_columns_decide_which_faction_a_node_serves() {
        for (horde, alliance, want) in [
            (295u32, 0u32, Some(FLIGHT_HORDE)),
            (0, 479, Some(FLIGHT_ALLIANCE)),
            (295, 479, Some(FLIGHT_NEUTRAL)),
            (0, 0, None),
        ] {
            assert_eq!(
                faction_of(&row(1, 0, [0.0; 3], horde, alliance)),
                want,
                "mounts ({horde}, {alliance})"
            );
        }
    }

    /// The real table, held to the oracle the file itself carries: `TaxiNodes.dbc` names its rows
    /// "`<place>, <zone>`", so for every row whose name ends in a zone this catalog maps, the
    /// resolved zone must be that zone — or the zone the row *leads* with, which is how a city row
    /// reads ("Ironforge, Dun Morogh" belongs on the Ironforge map).
    ///
    /// This is the test that rejected two earlier purely geometric rules; the per-row message
    /// names the node, so a failure says which one moved.
    #[test]
    fn every_named_row_lands_on_the_zone_its_own_name_claims() {
        let data = benilla_formats::wow_data_or_skip!();
        let mut chain = benilla_formats::open_chain(&data).expect("open chain");
        let areas = benilla_formats::load_area_table_catalog(&mut chain).expect("AreaTable");
        let maps = benilla_assets::MapCatalogRes(
            benilla_formats::load_map_catalog(&mut chain).expect("Map"),
        );
        let (_views, ui_data) = crate::ui_world_map::build_catalog(&mut chain, &areas, &maps)
            .expect("the real catalog");
        let nodes = benilla_formats::load_taxi_nodes(&mut chain).expect("load TaxiNodes");
        let paths = benilla_formats::load_taxi_paths(&mut chain).expect("load TaxiPath");
        let catalog = taxi_map_catalog(&nodes, &paths, &ui_data, &areas);

        assert!(
            catalog.len() > 50,
            "1.12 ships ~70 taxi nodes that serve a faction, got {}",
            catalog.len()
        );
        // Every row the name rule could place, and the ones it could not, named exactly.
        let mut checked = 0;
        let mut by_geometry: Vec<&str> = Vec::new();
        let mut unplaced: Vec<&str> = Vec::new();
        for n in &catalog {
            let Some(got) = n.area_id else {
                unplaced.push(n.name.as_str());
                continue;
            };
            let got_name = areas.name(got).unwrap_or("?");
            if n.name
                .split(", ")
                .any(|part| zone_name_claimed_by(got_name, part))
            {
                checked += 1;
            } else {
                by_geometry.push(n.name.as_str());
            }
        }
        // Exactly four rows name no zone, and naming them is the point: three are **this realm's
        // own** additions (OctoWoW's Northshire Abbey flight point and the two Darkshore canoe
        // routes), which is the shape a custom node takes — a place name with no ", <zone>" tail —
        // and the fourth is 1.12's dummy world-target row. A new entry here is a new custom node
        // that the name rule cannot speak for, placed by geometry alone; worth knowing, not a
        // failure in itself.
        assert_eq!(
            by_geometry,
            [
                "Northshire Abbey",
                "Generic, World target",
                "Canoe: Darkshore - Icepoint Rock",
                "Canoe: Icepoint Rock - Darkshore",
            ],
            "only rows whose name names no zone may fall back to geometry"
        );
        assert!(
            unplaced.is_empty(),
            "every row on a map this catalog knows must place: {unplaced:?}"
        );
        assert!(
            checked > 60,
            "the name rule must place nearly the whole table, placed {checked}"
        );
        // Both halves of a placement, together: the consumer's gate reads all three fields at once.
        for n in &catalog {
            assert_eq!(
                n.area_id.is_some(),
                n.map_percent.is_some(),
                "{} has half an answer",
                n.name
            );
            if let Some((x, y)) = n.map_percent {
                assert!(
                    (0.0..=100.0).contains(&x) && (0.0..=100.0).contains(&y),
                    "{} is at ({x}, {y}), outside its own zone map",
                    n.name
                );
            }
        }
    }

    /// The four capital cities and two border nodes by hand, because they are the rows the
    /// resolution rule exists for: a city row must land on the *city* map, and a node a
    /// neighbouring zone's box also contains must land where its name says.
    #[test]
    fn the_rows_the_rule_exists_for() {
        let data = benilla_formats::wow_data_or_skip!();
        let mut chain = benilla_formats::open_chain(&data).expect("open chain");
        let areas = benilla_formats::load_area_table_catalog(&mut chain).expect("AreaTable");
        let maps = benilla_assets::MapCatalogRes(
            benilla_formats::load_map_catalog(&mut chain).expect("Map"),
        );
        let (_views, ui_data) = crate::ui_world_map::build_catalog(&mut chain, &areas, &maps)
            .expect("the real catalog");
        let nodes = benilla_formats::load_taxi_nodes(&mut chain).expect("load TaxiNodes");
        let paths = benilla_formats::load_taxi_paths(&mut chain).expect("load TaxiPath");
        let catalog = taxi_map_catalog(&nodes, &paths, &ui_data, &areas);
        let find = |needle: &str| {
            catalog
                .iter()
                .find(|n| n.name.starts_with(needle))
                .unwrap_or_else(|| panic!("no node named {needle}"))
                .clone()
        };
        for (name, zone) in [
            // Cities: the row leads with a zone of its own, inside its parent zone's box.
            ("Stormwind", 1519u32),
            ("Ironforge", 1537),
            ("Orgrimmar", 1637),
            ("Thunder Bluff", 1638),
            ("Undercity", 1497),
            // Borders: a neighbour's box contains these more centrally than their own zone's.
            ("Talonbranch Glade", 361),
            ("Nijel's Point", 405),
            ("Crossroads", 17),
            ("Aerie Peak", 47),
            // A battleground: its own map, on no continent, which the candidate walk reaches
            // through the instance-map list rather than a continent's zones.
            ("Dun Baldar", 2597),
            // This realm's own nodes, which name no zone and so are placed by geometry alone.
            ("Northshire Abbey", 12),
            ("Canoe: Darkshore - Icepoint Rock", 148),
        ] {
            let node = find(name);
            assert_eq!(
                node.area_id,
                Some(zone),
                "{} landed in {:?}",
                node.name,
                node.area_id.and_then(|a| areas.name(a)),
            );
        }
        // The boat and zeppelin endpoints are not flight masters and must not be in the list.
        for dropped in [
            "Transport,",
            "Southshore Ferry",
            "Generic, World target for",
        ] {
            assert!(
                !catalog.iter().any(|n| n.name.starts_with(dropped)),
                "{dropped} has no mount for either faction and is not a flight master"
            );
        }
    }
}
