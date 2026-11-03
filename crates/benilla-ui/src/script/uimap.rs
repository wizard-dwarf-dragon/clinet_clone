//! The uiMapID graph: one id per map in the realm's own `WorldMapArea.dbc`, with each map's
//! rectangle on its parent and on the world sheet.
//!
//! 1.12 has no such thing. Its map is addressed by a `(continent, zone)` pair of **dropdown
//! indices** ([`super::worldmap`]), which is a position in two lists and not a name: insert a zone
//! and every index after it moves. Every modern map API — `C_Map`, `C_MapExplorationInfo`, the
//! canvas framework addons written after 4.0 expect — is addressed by a single stable `uiMapID`
//! instead, and carries a *tree*: the world holds continents, a continent holds zones, and each
//! child knows its rectangle on its parent. That tree is what lets a map be drawn seamlessly, at
//! any zoom, across zone borders — which is the whole point of an addon like OpenMapClassic.
//!
//! **This is built from the realm's catalog, not from Era's tables**, and that is the deliberate
//! part. OctoWoW's `WorldMapArea.dbc` carries 175 rows against stock 1.12's 51: it has re-tuned 49
//! of the shipped rows' world rectangles and added 124 maps of its own (`Alah'Thalas`, `Balor`,
//! `Blackstone Isle`, `Gilneas`, `Grim Reaches`, `Icepoint`, `Lapidis`, `Moonwhisper`, `Northwind`,
//! `Tel'Abim`, `Thalassian Highlands`, the Timbermaw tunnels, Hyjal…). A graph transcribed from
//! Classic Era would describe a different world: the right shape and the wrong continent.
//!
//! **Where Era's own ids are reused, and why.** An addon written for Era ships data keyed by
//! uiMapID — level ranges, colour grading, flight paths, place names. Those tables are about
//! *vanilla zones*, which this realm still has, so a zone that is the same zone should carry the
//! same id or that data cannot find it. [`ERA_UI_MAP_IDS`] is that join, keyed on the
//! `WorldMapArea` **art folder** rather than the zone's name, because the folder is the one column
//! a realm has no reason to touch — this realm spells Azshara's folder `Aszhara` and Hillsbrad's
//! `Hilsbrad`, exactly as 1.12 did, while its localized names are the ordinary ones. A row with no
//! Era counterpart is **minted** ([`minted_zone_id`]), deterministically from its `AreaTable` id,
//! so a saved per-map setting survives a session and an Era table simply does not have a row for
//! it.
//!
//! The ids themselves are evidenced, not guessed: they are read off the data files of the addon
//! that consumes them, which carry the zone name in a comment beside each one
//! (`Data/Levels.lua`, `Data/Grade.lua`, `Data/Tones.lua`), plus that addon's own source constants
//! for the world sheet (`Map/Stitch.lua:56`, `WORLD = 947`), the two continents
//! (`Map/Close.lua:85`, `CONT_OF = { [1415] = 0, [1414] = 1 }`) and three of the cities
//! (`Map/Stitch.lua:52`). The remaining three cities are the gap that block leaves.

use super::worldmap::{WorldMapContinentView, WorldMapState, WorldMapZoneView};

/// The world sheet's uiMapID — Era's `Azeroth`, the root every continent hangs off.
pub const WORLD_UI_MAP_ID: u32 = 947;

/// The world sheet's art folder. 1.12 draws it from `Interface\WorldMap\World\World1..12` and
/// `GetMapInfo()` answers nil there, so there is no catalog row to read it off; the folder is the
/// name the shipped art has.
pub const WORLD_ART_DIR: &str = "World";

/// The `Enum.UIMapType` values this graph files a map under. The modern enum has three more
/// (`Cosmic` 0, `Micro` 5, `Orphan` 6) and all seven names are published to Lua
/// ([`crate::script::compat`]'s `enums.rs`), because a filter compares against the name; nothing
/// here *is* one of those three, so they would be dead constants on this side.
pub mod map_type {
    pub const WORLD: u8 = 1;
    pub const CONTINENT: u8 = 2;
    pub const ZONE: u8 = 3;
    pub const DUNGEON: u8 = 4;
}

/// Era's uiMapID for each map 1.12 also has, keyed by the `WorldMapArea` art folder.
///
/// Read off OpenMapClassic's own generated data (see the module doc). The 40 outdoor zones carry
/// their name in a comment beside the id in `Data/Levels.lua`/`Grade.lua`/`Tones.lua`; the folder
/// each name maps to is this install's own catalog, dumped through `C_Map.GetMapAreaIDs`. The
/// cities have no row in those files — no level range, no colour band — and come from the three
/// the addon's source names outright (`1454` Orgrimmar, `1456` Thunder Bluff, `1458` Undercity,
/// `Map/Stitch.lua:52`) plus the three ids left in that contiguous block, which is the one reading
/// consistent with 1411..1452 being the zones and 1414/1415 the continents.
const ERA_UI_MAP_IDS: &[(&str, u32)] = &[
    // The two continents (`Map/Close.lua:85`).
    ("Kalimdor", 1414),
    ("Azeroth", 1415),
    // Kalimdor's outdoor zones.
    ("Durotar", 1411),
    ("Mulgore", 1412),
    ("Barrens", 1413),
    ("Teldrassil", 1438),
    ("Darkshore", 1439),
    ("Ashenvale", 1440),
    ("ThousandNeedles", 1441),
    ("StonetalonMountains", 1442),
    ("Desolace", 1443),
    ("Feralas", 1444),
    ("Dustwallow", 1445),
    ("Tanaris", 1446),
    // This realm keeps 1.12's spelling of the folder, which is not the zone's spelling.
    ("Aszhara", 1447),
    ("Felwood", 1448),
    ("UngoroCrater", 1449),
    ("Moonglade", 1450),
    ("Silithus", 1451),
    ("Winterspring", 1452),
    // Eastern Kingdoms' outdoor zones.
    ("Alterac", 1416),
    ("Arathi", 1417),
    ("Badlands", 1418),
    ("BlastedLands", 1419),
    ("Tirisfal", 1420),
    ("Silverpine", 1421),
    ("WesternPlaguelands", 1422),
    ("EasternPlaguelands", 1423),
    // 1.12's folder drops an `l`, as above.
    ("Hilsbrad", 1424),
    ("Hinterlands", 1425),
    ("DunMorogh", 1426),
    ("SearingGorge", 1427),
    ("BurningSteppes", 1428),
    ("Elwynn", 1429),
    ("DeadwindPass", 1430),
    ("Duskwood", 1431),
    ("LochModan", 1432),
    ("Redridge", 1433),
    ("Stranglethorn", 1434),
    ("SwampOfSorrows", 1435),
    ("Westfall", 1436),
    ("Wetlands", 1437),
    // The cities.
    ("Stormwind", 1453),
    ("Orgrimmar", 1454),
    ("Ironforge", 1455),
    ("ThunderBluff", 1456),
    ("Darnassus", 1457),
    ("Undercity", 1458),
    // The battlegrounds, which are `direct_areas` here rather than zones of a continent.
    ("AlteracValley", 1459),
    ("WarsongGulch", 1460),
    ("ArathiBasin", 1461),
    // Era's own two additions that this realm also has. Hyjal is a walkable zone on both;
    // Riverglades is Era's and is listed so a realm that adds it lands on the same id.
    ("Hyjal", 2482),
    ("Riverglades", 2548),
];

/// Where minted ids start, chosen to clear Era's whole range (its highest classic-era uiMapID is
/// in the 2000s) by enough that a future Era addition cannot collide with one of ours.
const MINTED_BASE: u32 = 100_000;

/// A map with no Era counterpart takes `MINTED_BASE + areaID`: unique because `AreaTable` ids are,
/// stable because the id is the realm's own, and far above anything Era mints.
fn minted_zone_id(area_id: u32) -> u32 {
    MINTED_BASE + area_id
}

/// A continent with no Era counterpart, keyed on its 1-based dropdown index rather than an area id,
/// because a continent row's `areaID` is 0 by definition (`0x4a5d00` selects continents by it).
fn minted_continent_id(index: u32) -> u32 {
    MINTED_BASE - 1_000 + index
}

/// Era's id for an art folder, or `None` when this map is the realm's own.
fn era_id(map_file: &str) -> Option<u32> {
    ERA_UI_MAP_IDS
        .iter()
        .find(|(folder, _)| folder.eq_ignore_ascii_case(map_file))
        .map(|(_, id)| *id)
}

/// One node of the graph: a map, its place in the tree, and its rectangle on both its parent and
/// the world sheet.
///
/// `rect` tuples are `(left, right, top, bottom)` normalized on the named map, the order
/// `C_Map.GetMapRectOnMap` returns them in. `loc_rect` is the raw `WorldMapArea` rect in world
/// yards, in that DBC's own `(left, right, top, bottom)` order, where left/right are the **y**
/// (west) axis and top/bottom the **x** (north) axis.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UiMapNode {
    pub ui_map_id: u32,
    /// The localized map name: `AreaTable.dbc`'s for a zone, `Map.dbc`'s for a continent.
    pub name: String,
    /// One of [`map_type`].
    pub map_type: u8,
    /// The parent's uiMapID; 0 for the world sheet and for an orphan with no placeable parent.
    pub parent_ui_map_id: u32,
    /// The `AreaTable.dbc` id, 0 for a continent and the world sheet.
    pub area_id: u32,
    /// The `Interface\WorldMap\<folder>\` art directory.
    pub map_file: String,
    /// Normalized on [`WORLD_UI_MAP_ID`]; a degenerate rect means "not placeable on the world".
    pub world_rect: (f32, f32, f32, f32),
    /// Normalized on [`Self::parent_ui_map_id`].
    pub parent_rect: (f32, f32, f32, f32),
    /// `WorldMapArea`'s own rect, world yards.
    pub loc_rect: (f32, f32, f32, f32),
    /// The 1.12 `(continent, zone)` dropdown selection this node is, both 1-based, `(0, 0)` for
    /// the world sheet. `None` for a `direct_areas` row, which the reference selects by id.
    pub selection: Option<(u32, u32)>,
    /// The `WorldMapArea` row id when this node is a `direct_areas` row — the reference's third
    /// selection cell, and the only handle an instance map has.
    pub direct_area: Option<u32>,
    /// The `Map.dbc` id of the continent this node sits on, which is what
    /// `C_Map.GetWorldPosFromMapPos` answers as its `continentID`. `None` for the world sheet and
    /// for an unplaceable orphan.
    pub continent_map_id: Option<u32>,
}

impl UiMapNode {
    /// Whether this node has a usable rectangle on the world sheet.
    pub fn placed_on_world(&self) -> bool {
        let (l, r, t, b) = self.world_rect;
        r > l && b > t
    }
}

/// A degenerate rect: the answer for a map with no place on the sheet, which `GetMapRectOnMap`
/// reports as nothing rather than as a zero-area rectangle at the origin.
const NO_RECT: (f32, f32, f32, f32) = (0.0, 0.0, 0.0, 0.0);

/// Un-lerp a child's yard rect through its parent's, giving the child's normalized rect on the
/// parent. `None` when either rect is degenerate, which is the DBC's way of saying a row has no
/// map placement (every instance-map row has a zero `loc` rect).
fn rect_on(
    parent: (f32, f32, f32, f32),
    child: (f32, f32, f32, f32),
) -> Option<(f32, f32, f32, f32)> {
    let (pl, pr, pt, pb) = parent;
    let (cl, cr, ct, cb) = child;
    let span_u = pl - pr;
    let span_v = pt - pb;
    if span_u == 0.0 || span_v == 0.0 || cl - cr == 0.0 || ct - cb == 0.0 {
        return None;
    }
    Some((
        (pl - cl) / span_u,
        (pl - cr) / span_u,
        (pt - ct) / span_v,
        (pt - cb) / span_v,
    ))
}

/// Lerp a normalized rect on a parent into the parent's own normalized rect on the world sheet.
fn rect_within(outer: (f32, f32, f32, f32), inner: (f32, f32, f32, f32)) -> (f32, f32, f32, f32) {
    let (ol, or_, ot, ob) = outer;
    let (il, ir, it, ib) = inner;
    let (w, h) = (or_ - ol, ob - ot);
    (ol + il * w, ol + ir * w, ot + it * h, ot + ib * h)
}

/// Build the whole graph from the pushed catalog. Pure: the same catalog always gives the same
/// graph, which is why [`super::worldmap`]'s setters can call it and keep the two in step by
/// construction rather than by a second code path that could disagree.
pub fn build_graph(
    continents: &[WorldMapContinentView],
    direct_areas: &[(u32, WorldMapZoneView)],
) -> Vec<UiMapNode> {
    let mut out = Vec::with_capacity(1 + continents.len() + continents.len() * 16);

    // The root. No `AreaTable` row and no `WorldMapArea` row: 1.12's world level is a selection
    // state, not a map row, so its rect is the unit square by definition.
    out.push(UiMapNode {
        ui_map_id: WORLD_UI_MAP_ID,
        name: "Azeroth".to_string(),
        map_type: map_type::WORLD,
        parent_ui_map_id: 0,
        area_id: 0,
        map_file: WORLD_ART_DIR.to_string(),
        world_rect: (0.0, 1.0, 0.0, 1.0),
        parent_rect: (0.0, 1.0, 0.0, 1.0),
        loc_rect: NO_RECT,
        selection: Some((0, 0)),
        direct_area: None,
        continent_map_id: None,
    });

    for (ci, cont) in continents.iter().enumerate() {
        let index = ci as u32 + 1;
        // The world sheet's own row is in this list and is not a continent. This realm's
        // `WorldMapArea.dbc` carries a third `areaID == 0` row whose art folder is `World` — the
        // sheet itself — and the reference's catalog walk (`0x4a5d00`, which selects continents by
        // exactly that column) files it beside Kalimdor and Azeroth, so the catalog pushed here
        // has three. Measured: `SetMapZoom(3, 0)` then `GetMapInfo()` answers `World`, and because
        // the row carries `Map.dbc` id 0 its zone list is Eastern Kingdoms' own, re-collected.
        //
        // **The realm's own interface drops it too**, which is the authority for doing so here:
        // its `Interface\FrameXML\Overrides.lua` sets `CONTINENTS_LENGTH = 2` and replaces
        // `GetMapContinents` with a wrapper returning exactly Kalimdor and Azeroth, discarding any
        // further row the chain's own tables carry. So the window the player sees has two
        // continents; a graph with three would be the one thing on this client that disagreed.
        //
        // Left in, it is a phantom continent on the sheet holding a second copy of all 39 Eastern
        // Kingdoms zones: `GetMapInfoAtPosition` could walk into it, and a caller caching per-map
        // art would build every one of those zones twice. The row is kept out rather than merged,
        // because its `loc` rect is in map 0's coordinate space and the sheet spans both
        // continents — using it as the sheet's own rect would place every Kalimdor position wrong.
        if cont.map_file.eq_ignore_ascii_case(WORLD_ART_DIR) {
            continue;
        }
        let cont_id = era_id(&cont.map_file).unwrap_or_else(|| minted_continent_id(index));
        // The **art** rect, not the click box: this graph is what `C_Map.GetMapRectOnMap`
        // publishes, and every caller of that verb is placing one map's art inside another's.
        // `world_art_rect` is `(u0, v0, u1, v1)`; the graph's order is `(left, right, top,
        // bottom)`.
        let (u0, v0, u1, v1) = cont.world_art_rect;
        let cont_world = (u0, u1, v0, v1);
        out.push(UiMapNode {
            ui_map_id: cont_id,
            name: cont.name.clone(),
            map_type: map_type::CONTINENT,
            parent_ui_map_id: WORLD_UI_MAP_ID,
            area_id: 0,
            map_file: cont.map_file.clone(),
            world_rect: cont_world,
            parent_rect: cont_world,
            loc_rect: cont.loc_rect,
            selection: Some((index, 0)),
            direct_area: None,
            continent_map_id: Some(cont.map_id),
        });

        for (zi, zone) in cont.zones.iter().enumerate() {
            let zone_id = era_id(&zone.map_file).unwrap_or_else(|| minted_zone_id(zone.area_id));
            let on_parent = rect_on(cont.loc_rect, zone.loc_rect);
            out.push(UiMapNode {
                ui_map_id: zone_id,
                name: zone.name.clone(),
                map_type: map_type::ZONE,
                parent_ui_map_id: cont_id,
                area_id: zone.area_id,
                map_file: zone.map_file.clone(),
                world_rect: on_parent.map_or(NO_RECT, |r| rect_within(cont_world, r)),
                parent_rect: on_parent.unwrap_or(NO_RECT),
                loc_rect: zone.loc_rect,
                selection: Some((index, zi as u32 + 1)),
                direct_area: None,
                continent_map_id: Some(cont.map_id),
            });
        }
    }

    // The orphans: `WorldMapArea` rows on no continent's map — every instance map, and the
    // battlegrounds. They have no placement on the world sheet (their `loc` rect is in the
    // instance's own coordinate space, not a continent's), so they are reachable by id and by
    // `GetBestMapForUnit` while the player is inside one, and nothing else.
    for (row_id, zone) in direct_areas {
        let id = era_id(&zone.map_file).unwrap_or_else(|| minted_zone_id(zone.area_id));
        out.push(UiMapNode {
            ui_map_id: id,
            name: zone.name.clone(),
            map_type: map_type::DUNGEON,
            parent_ui_map_id: 0,
            area_id: zone.area_id,
            map_file: zone.map_file.clone(),
            world_rect: NO_RECT,
            parent_rect: NO_RECT,
            loc_rect: zone.loc_rect,
            selection: None,
            direct_area: Some(*row_id),
            continent_map_id: None,
        });
    }

    // A duplicate id would make `GetMapInfo` ambiguous and `SetMapID` land on whichever came
    // first. It can happen two ways: two rows sharing an art folder (the realm does ship such
    // pairs — several instance entrances reuse one folder), or a minted id colliding with a row
    // whose `areaID` is 0. Keep the first and renumber the rest off their position, which is
    // stable for a given catalog.
    let mut seen = std::collections::HashSet::with_capacity(out.len());
    for (i, n) in out.iter_mut().enumerate() {
        if seen.insert(n.ui_map_id) {
            continue;
        }
        let mut alt = MINTED_BASE + 10_000 + i as u32;
        while !seen.insert(alt) {
            alt += 1;
        }
        n.ui_map_id = alt;
    }
    // Rewrite the parent links the renumber above may have broken: a continent that was renumbered
    // leaves its zones pointing at an id that is now someone else's.
    let parents: Vec<(usize, u32)> = out
        .iter()
        .enumerate()
        .filter_map(|(i, n)| (n.map_type == map_type::CONTINENT).then_some((i, n.ui_map_id)))
        .collect();
    let mut cursor = 0usize;
    for (ci, (idx, cont_id)) in parents.iter().enumerate() {
        let end = parents.get(ci + 1).map_or(out.len(), |(j, _)| *j);
        debug_assert!(*idx >= cursor);
        for n in &mut out[idx + 1..end] {
            if n.map_type == map_type::ZONE {
                n.parent_ui_map_id = *cont_id;
            }
        }
        cursor = end;
    }

    out
}

/// The node with this uiMapID.
pub fn node(state: &WorldMapState, ui_map_id: u32) -> Option<&UiMapNode> {
    state.uimap.iter().find(|n| n.ui_map_id == ui_map_id)
}

/// The node the 1.12 `(continent, zone)` selection names, for turning the engine's own selection
/// into a uiMapID.
pub fn node_for_selection(state: &WorldMapState, selection: (u32, u32)) -> Option<&UiMapNode> {
    state.uimap.iter().find(|n| n.selection == Some(selection))
}

/// The node for a `direct_areas` row id.
pub fn node_for_direct_area(state: &WorldMapState, row_id: u32) -> Option<&UiMapNode> {
    state.uimap.iter().find(|n| n.direct_area == Some(row_id))
}

/// Every child of a map, in catalog order. `map_type` filters to one kind when given;
/// `all_descendants` walks the whole subtree rather than one level, which is
/// `C_Map.GetMapChildrenInfo`'s third argument.
pub fn children(
    state: &WorldMapState,
    ui_map_id: u32,
    want_type: Option<u8>,
    all_descendants: bool,
) -> Vec<&UiMapNode> {
    let mut out: Vec<&UiMapNode> = Vec::new();
    let mut frontier = vec![ui_map_id];
    while let Some(parent) = frontier.pop() {
        for n in state.uimap.iter().filter(|n| n.parent_ui_map_id == parent) {
            // The world sheet's own parent is 0 and so is an orphan's: without this an orphan
            // would read as a child of the world.
            if n.ui_map_id == ui_map_id {
                continue;
            }
            if want_type.is_none_or(|t| n.map_type == t) {
                out.push(n);
            }
            if all_descendants {
                frontier.push(n.ui_map_id);
            }
        }
    }
    out
}

/// A world-yard position's normalized place on a map, or `None` when the map has no yard rect.
///
/// The yard rect's left/right are the **y** axis and top/bottom the **x** axis, so `u` comes from
/// `y` and `v` from `x` — the same pairing [`super::worldmap`]'s `area_grid_cell` un-lerps a hover
/// through, and the reason `GetMapWorldSize` calls the `u` span the width.
pub fn position_on(node: &UiMapNode, world_x: f32, world_y: f32) -> Option<(f32, f32)> {
    let (left, right, top, bottom) = node.loc_rect;
    let (span_u, span_v) = (left - right, top - bottom);
    if span_u == 0.0 || span_v == 0.0 {
        return None;
    }
    Some(((left - world_y) / span_u, (top - world_x) / span_v))
}

/// The inverse of [`position_on`]: a normalized place on a map back to world yards `(x, y)`.
pub fn world_position_of(node: &UiMapNode, u: f32, v: f32) -> Option<(f32, f32)> {
    let (left, right, top, bottom) = node.loc_rect;
    let (span_u, span_v) = (left - right, top - bottom);
    if span_u == 0.0 || span_v == 0.0 {
        return None;
    }
    Some((top - v * span_v, left - u * span_u))
}

/// The deepest child of `ui_map_id` holding a normalized point, one level down: the rectangles are
/// the only test there is, and they are the ones `GetMapRectOnMap` publishes, so a caller walking
/// down with `GetMapInfoAtPosition` and then re-normalizing lands exactly where this did.
///
/// First match wins. Zone rects on a continent do not overlap in the shipped data, and where a
/// realm's added rows do overlap, catalog order is the only order there is a reason for.
pub fn child_at(state: &WorldMapState, ui_map_id: u32, x: f32, y: f32) -> Option<&UiMapNode> {
    state
        .uimap
        .iter()
        .filter(|n| n.parent_ui_map_id == ui_map_id && n.ui_map_id != ui_map_id)
        .find(|n| {
            let (l, r, t, b) = n.parent_rect;
            r > l && b > t && (l..=r).contains(&x) && (t..=b).contains(&y)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Elwynn's and Stormwind's rows as this install ships them, and Eastern Kingdoms', so the
    /// arithmetic below is the realm's rather than a fixture's.
    fn eastern_kingdoms() -> WorldMapContinentView {
        WorldMapContinentView {
            name: "Eastern Kingdoms".to_string(),
            map_file: "Azeroth".to_string(),
            map_id: 0,
            // `continent_sheet_rect`'s answer for the shipped EK row: `(u0, v0, u1, v1)`.
            world_rect: (0.62375, 0.02695, 0.92315, 0.87126),
            // The fixture draws no stitched world, so its art rect is its click box.
            world_art_rect: (0.62375, 0.02695, 0.92315, 0.87126),
            loc_rect: (17066.666, -17066.666, 12800.0, -12800.0),
            zone_grid: Vec::new(),
            zones: vec![
                WorldMapZoneView {
                    name: "Elwynn Forest".to_string(),
                    area_id: 12,
                    map_file: "Elwynn".to_string(),
                    loc_rect: (1535.4166, -1689.5834, -8449.0, -10598.0),
                    overlays: Vec::new(),
                },
                WorldMapZoneView {
                    name: "Stormwind City".to_string(),
                    area_id: 1519,
                    map_file: "Stormwind".to_string(),
                    loc_rect: (1008.0, -195.0, -8313.0, -9115.0),
                    overlays: Vec::new(),
                },
            ],
        }
    }

    #[test]
    fn the_graph_reuses_eras_ids_for_the_maps_era_also_has() {
        let g = build_graph(&[eastern_kingdoms()], &[]);
        let id = |folder: &str| {
            g.iter()
                .find(|n| n.map_file == folder)
                .map(|n| n.ui_map_id)
                .unwrap_or_else(|| panic!("no node for {folder}"))
        };
        assert_eq!(id("World"), 947, "the root is Era's Azeroth");
        assert_eq!(id("Azeroth"), 1415, "the art folder, not the zone name");
        assert_eq!(id("Elwynn"), 1429);
        assert_eq!(id("Stormwind"), 1453);
    }

    #[test]
    fn a_map_the_realm_added_is_minted_from_its_own_area_id() {
        let mut ek = eastern_kingdoms();
        ek.zones.push(WorldMapZoneView {
            name: "Alah'Thalas".to_string(),
            area_id: 2040,
            map_file: "AlahThalas".to_string(),
            loc_rect: (4000.0, 1000.0, -1000.0, -4000.0),
            overlays: Vec::new(),
        });
        let g = build_graph(&[ek], &[]);
        let node = g
            .iter()
            .find(|n| n.map_file == "AlahThalas")
            .expect("the realm's own zone is in the graph");
        assert_eq!(
            node.ui_map_id, 102_040,
            "a map Era does not have is minted from its AreaTable id, clear of Era's range"
        );
        assert_eq!(node.parent_ui_map_id, 1415);
        assert_eq!(node.map_type, map_type::ZONE);
    }

    #[test]
    fn a_zone_sits_inside_its_continents_rect_on_the_world_sheet() {
        let g = build_graph(&[eastern_kingdoms()], &[]);
        let cont = node_by_id(&g, 1415);
        let elwynn = node_by_id(&g, 1429);
        let (cl, cr, ct, cb) = cont.world_rect;
        let (zl, zr, zt, zb) = elwynn.world_rect;
        assert!(
            zl >= cl && zr <= cr && zt >= ct && zb <= cb,
            "Elwynn {:?} must lie inside Eastern Kingdoms {:?}",
            elwynn.world_rect,
            cont.world_rect
        );
        // Elwynn is in the southern half of Eastern Kingdoms, which the shipped rects do say.
        // Nothing is asserted about the other axis: its span straddles the continent's midpoint
        // (0.760..0.788 against a midpoint of 0.7735), so "east of the middle" would be a claim
        // about a tenth of a percent, not about the map.
        assert!(zt > (ct + cb) / 2.0, "{:?}", elwynn.world_rect);
        // And the world rect is exactly the parent rect composed into the continent's, which is
        // the law `C_Map.GetMapRectOnMap` composes a deeper chain with.
        let (pl, pr, pt, pb) = elwynn.parent_rect;
        let (w, h) = (cr - cl, cb - ct);
        let near = |a: f32, b: f32| (a - b).abs() < 1e-6;
        assert!(
            near(zl, cl + pl * w)
                && near(zr, cl + pr * w)
                && near(zt, ct + pt * h)
                && near(zb, ct + pb * h),
            "{:?} is not {:?} composed into {:?}",
            elwynn.world_rect,
            elwynn.parent_rect,
            cont.world_rect
        );
    }

    #[test]
    fn a_world_position_round_trips_through_a_zones_rect() {
        let g = build_graph(&[eastern_kingdoms()], &[]);
        let elwynn = node_by_id(&g, 1429);
        // Northshire, roughly: inside Elwynn's rect.
        let (x, y) = (-9000.0f32, 100.0f32);
        let (u, v) = position_on(elwynn, x, y).expect("Elwynn has a yard rect");
        assert!(
            (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v),
            "{u} {v}"
        );
        let (bx, by) = world_position_of(elwynn, u, v).expect("and inverts");
        assert!(
            (bx - x).abs() < 0.01 && (by - y).abs() < 0.01,
            "round trip gave ({bx}, {by}) for ({x}, {y})"
        );
    }

    #[test]
    fn the_child_at_a_point_is_the_zone_whose_rect_holds_it() {
        let g = build_graph(&[eastern_kingdoms()], &[]);
        let state = WorldMapState {
            uimap: g,
            ..Default::default()
        };
        let elwynn = node(&state, 1429).expect("Elwynn").parent_rect;
        let (x, y) = ((elwynn.0 + elwynn.1) / 2.0, (elwynn.2 + elwynn.3) / 2.0);
        let hit = child_at(&state, 1415, x, y).expect("a zone under Elwynn's own centre");
        assert_eq!(hit.ui_map_id, 1429);
        // Stormwind's rect is inside Elwynn's on the continent, so walking down one more level
        // from Elwynn's own frame finds nothing: the graph is a tree, and Stormwind is Elwynn's
        // sibling here, not its child.
        assert!(child_at(&state, 1429, 0.5, 0.5).is_none());
    }

    #[test]
    fn an_orphan_is_reachable_by_id_and_is_not_a_child_of_the_world() {
        let g = build_graph(
            &[eastern_kingdoms()],
            &[(
                42,
                WorldMapZoneView {
                    name: "Alterac Valley".to_string(),
                    area_id: 2597,
                    map_file: "AlteracValley".to_string(),
                    loc_rect: (0.0, 0.0, 0.0, 0.0),
                    overlays: Vec::new(),
                },
            )],
        );
        let state = WorldMapState {
            uimap: g,
            ..Default::default()
        };
        let av = node(&state, 1459).expect("Alterac Valley keeps Era's id");
        assert_eq!(av.direct_area, Some(42));
        assert!(!av.placed_on_world());
        assert!(
            !children(&state, WORLD_UI_MAP_ID, None, true)
                .iter()
                .any(|n| n.ui_map_id == 1459),
            "an orphan's parent is 0, and so is the world's — it must not read as the world's child"
        );
        assert_eq!(
            children(&state, WORLD_UI_MAP_ID, Some(map_type::CONTINENT), false).len(),
            1
        );
        assert_eq!(
            children(&state, WORLD_UI_MAP_ID, None, true).len(),
            3,
            "one continent and its two zones"
        );
    }

    #[test]
    fn the_world_sheets_own_catalog_row_is_not_a_continent() {
        // This realm's third `areaID == 0` row: art folder `World`, `Map.dbc` 0, and so the same
        // zone list Eastern Kingdoms has. Left in it would be a phantom continent carrying a
        // duplicate of every Eastern Kingdoms zone.
        let mut phantom = eastern_kingdoms();
        phantom.name = "Eastern Kingdoms".to_string();
        phantom.map_file = "World".to_string();
        let g = build_graph(&[eastern_kingdoms(), phantom], &[]);
        assert_eq!(
            g.iter()
                .filter(|n| n.map_type == map_type::CONTINENT)
                .count(),
            1,
            "only Eastern Kingdoms is a continent: {:?}",
            g.iter()
                .filter(|n| n.map_type == map_type::CONTINENT)
                .map(|n| (n.ui_map_id, n.map_file.as_str()))
                .collect::<Vec<_>>()
        );
        assert_eq!(
            g.iter().filter(|n| n.map_file == "Elwynn").count(),
            1,
            "and Elwynn is in the graph once"
        );
        // The sheet is still there, with its own id, and still the root.
        let world = node_by_id(&g, WORLD_UI_MAP_ID);
        assert_eq!(world.map_type, map_type::WORLD);
        assert_eq!(world.map_file, WORLD_ART_DIR);
    }

    #[test]
    fn two_rows_sharing_an_art_folder_do_not_share_an_id() {
        let mut ek = eastern_kingdoms();
        // The realm does ship pairs like this; without the renumber both would answer to 1429.
        ek.zones.push(WorldMapZoneView {
            name: "Elwynn Forest Annex".to_string(),
            area_id: 9001,
            map_file: "Elwynn".to_string(),
            loc_rect: (10.0, -10.0, -10.0, -20.0),
            overlays: Vec::new(),
        });
        let g = build_graph(&[ek], &[]);
        let mut ids: Vec<u32> = g.iter().map(|n| n.ui_map_id).collect();
        let before = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), before, "every node has its own id");
        assert_eq!(
            g.iter().filter(|n| n.map_file == "Elwynn").count(),
            2,
            "and both rows are still there"
        );
    }

    fn node_by_id(g: &[UiMapNode], id: u32) -> &UiMapNode {
        g.iter()
            .find(|n| n.ui_map_id == id)
            .unwrap_or_else(|| panic!("no node {id}"))
    }
}
