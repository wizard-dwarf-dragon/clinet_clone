//! The uiMapID half of `C_Map`, plus `C_MapExplorationInfo`, `CreateVector2D` and `UiMapPoint`.
//!
//! [`super::map`] holds the five members that answer about the **1.12 selection** — the zone being
//! viewed, addressed by a `(continent, zone)` dropdown pair. These are the other fourteen, which
//! address a map by a single stable `uiMapID` and publish the *tree*: which maps a map contains,
//! and where each child's rectangle falls on its parent and on the world sheet
//! ([`crate::script::uimap`] builds that graph from the realm's own `WorldMapArea.dbc`).
//!
//! **Why the tree is the whole point.** 1.12's map window draws one zone at a time into a fixed
//! 1002×668 frame; there is no API for "where is Westfall relative to Elwynn", because the window
//! never needs to know. A seamless map does: it places every zone's art in one coordinate space
//! and pans across the borders. That is one rectangle per map, composed up to a common root, and
//! it is exactly what `GetMapRectOnMap` publishes. Everything else here — the art layer list, the
//! exploration overlays, the position conversions — hangs off those rectangles.
//!
//! **The art is the realm's, at whatever resolution the realm ships.** `GetMapArtLayerTextures`
//! answers `Interface\WorldMap\<folder>\<folder>N` **paths**, not the fileIDs Era answers, and the
//! folder is the one on the realm's own `WorldMapArea` row. The asset chain then serves whichever
//! copy wins, which on this install is the upscaled pack (`patch-M.mpq`, three copies deep). A
//! path is the right currency here for two reasons: our texture setters take one, and `file_ids.rs`
//! translates a numeric id to a path anyway, so handing back ids would be a round trip through a
//! table that cannot name the realm's own art. The 1002×668 / 256×256 layer geometry is reported
//! as the **logical** size, not the shipped pixel size, because the drawn fractions are normalized
//! and an upscale that scales a tile and its padding together leaves them unchanged — the same
//! invariance [`super::map`]'s `art_scale` has to correct for only because `GetMapOverlays`
//! publishes absolute pixels.
//!
//! **What is not built**, and would be a guess rather than a port: `GetMapPosFromWorldPos` (the
//! inverse search over every map's rect, which nothing in the corpus calls), the `C_Map` members
//! about maps this client has no concept of (`GetMapGroupID`, `GetMapLinksForMap`,
//! `GetBountySetIDForMap`), and `C_MapExplorationInfo.GetExploredAreaIDsAtPosition`. Listed in
//! `docs/ADDON_COMPAT.md` rather than stubbed: a member answering a plausible-looking nothing is
//! worse than an absent one, which a caller's `if C_Map.X then` can see.

use mlua::{Lua, MultiValue, Table, Value};

use crate::script::uimap::{self, UiMapNode, WORLD_UI_MAP_ID};
use crate::script::{Model, WorldMapState};

/// A map's art layer geometry. 1.12's detail frame is 1002×668 filled by 12 tiles of 256×256, four
/// across and three down, row-major (`WorldMapFrame.xml:444`, `WorldMapFrame.lua:66`). Era keeps
/// those numbers for the vanilla maps, so a layer here is that one layer.
const LAYER_WIDTH: u32 = 1002;
const LAYER_HEIGHT: u32 = 668;
const TILE: u32 = 256;

/// How far the canvas may scale a layer, and how many steps between. Nothing in the catalog says
/// — 1.12 has no zoom at all — so these are the canvas framework's own bounds, and they live here
/// because `CreateZoomLevels` reads them off the layer rather than off the frame.
///
/// `MIN_SCALE` is **1, not less**: the canvas is sized to the layer and its container is the rect
/// that layer used to fill, so scale 1 is already the whole map in the window. A smaller minimum
/// opens the map zoomed out of its own frame, which is how this was first wrong — measurable as a
/// 300x200 canvas floating in a 1002x668 container.
const MIN_SCALE: f64 = 1.0;
const MAX_SCALE: f64 = 4.0;
/// Steps between the two bounds, so the wheel has somewhere to go. Four levels over 1..4 is a
/// factor of about 1.6 a step, which is the step the reference's own zoom buttons take.
const ADDITIONAL_ZOOM_STEPS: u32 = 3;

/// The tile count on each axis for a layer, the `ceil` the reference's own loop takes.
fn tile_grid() -> (u32, u32) {
    (LAYER_WIDTH.div_ceil(TILE), LAYER_HEIGHT.div_ceil(TILE))
}

/// `Interface\WorldMap\<folder>\<folder><n>`, the path law `WorldMapFrame.lua:66` writes.
fn tile_path(folder: &str, n: u32) -> String {
    format!("Interface\\WorldMap\\{folder}\\{folder}{n}")
}

/// A `Vector2D`: the two-field table the modern client's `CreateVector2D` makes, as plain data.
/// Its methods (`GetXY`, `ScaleBy`…) are not built — every caller in the corpus reads `.x`/`.y`,
/// and a half-built class is worse than a table, because the half that is missing is found at
/// whatever call site reaches for it.
fn vector2d(lua: &Lua, x: f64, y: f64) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    t.set("x", x)?;
    t.set("y", y)?;
    Ok(t)
}

/// One map's info table, `C_Map.GetMapInfo`'s return and the row every walk of the tree yields.
fn map_info(lua: &Lua, node: &UiMapNode) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    t.set("mapID", node.ui_map_id)?;
    t.set("name", node.name.as_str())?;
    t.set("mapType", node.map_type)?;
    t.set("parentMapID", node.parent_ui_map_id)?;
    // `flags` is a modern bitfield about map behaviour (no-zoom, hidden-by-default…); none of its
    // bits has a 1.12 meaning, so it is 0 and a caller testing one gets the "no" that is true.
    t.set("flags", 0)?;
    Ok(t)
}

/// The rect of `child` expressed on `top`, composed up the tree. `None` when they are not related
/// or when some map on the path has no placement.
fn rect_on_map(state: &WorldMapState, child: u32, top: u32) -> Option<(f32, f32, f32, f32)> {
    // A map on itself is the whole unit square, which is what a caller normalizing by it expects
    // and what Era answers.
    if child == top {
        return Some((0.0, 1.0, 0.0, 1.0));
    }
    // Walk up from the child, composing each hop into what is already accumulated. The
    // accumulator always holds "the child's rect on the map climbed to so far".
    let mut node = uimap::node(state, child)?;
    let (mut l, mut r, mut t, mut b) = node.parent_rect;
    if r <= l || b <= t {
        return None;
    }
    loop {
        let parent = node.parent_ui_map_id;
        if parent == top {
            return Some((l, r, t, b));
        }
        if parent == 0 {
            return None;
        }
        let up = uimap::node(state, parent)?;
        let (pl, pr, pt, pb) = up.parent_rect;
        if pr <= pl || pb <= pt {
            return None;
        }
        let (w, h) = (pr - pl, pb - pt);
        (l, r, t, b) = (pl + l * w, pl + r * w, pt + t * h, pt + b * h);
        node = up;
    }
}

/// The player's world position and the continent node it is measured against, which together are
/// the only way to place the player on a map: world coordinates are per-continent, so a position
/// without its continent names a different point on each one.
fn player_on_continent<'a>(
    model: &'a Model,
    state: &'a WorldMapState,
) -> Option<((f32, f32), &'a UiMapNode)> {
    let position = model.unit("player").and_then(|u| u.position)?;
    let (ci, _) = state.player_zone?;
    let cont = uimap::node_for_selection(state, (ci, 0))?;
    Some(((position.0, position.1), cont))
}

/// The player's normalized position on one map, or `None` when the player is not on it.
///
/// Three cases, and they are the same arithmetic read at different depths: a map with its own yard
/// rect (every continent and zone) un-lerps the player's world coordinates directly; the world
/// sheet has no yard rect, so the player's place on its own continent is lerped into that
/// continent's rect on the sheet; and a map on a *different* continent is not the player's map at
/// all, which is the `None` an arrow should read as "do not draw me".
fn player_position_on(
    model: &Model,
    state: &WorldMapState,
    want: &UiMapNode,
) -> Option<(f32, f32)> {
    let ((x, y), cont) = player_on_continent(model, state)?;
    if want.ui_map_id == WORLD_UI_MAP_ID {
        let (u, v) = uimap::position_on(cont, x, y)?;
        let (cl, cr, ct, cb) = cont.world_rect;
        return Some((cl + u * (cr - cl), ct + v * (cb - ct)));
    }
    // An orphan (an instance map) has a yard rect in the instance's own space, which the player's
    // continent coordinates are not in; it resolves only while the player is inside it, which the
    // caller settles with `GetBestMapForUnit`.
    if want.continent_map_id != cont.continent_map_id {
        return None;
    }
    let (u, v) = uimap::position_on(want, x, y)?;
    ((0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v)).then_some((u, v))
}

/// The two catalog views behind a node, for the members that reuse the 1.12 hover law.
fn views<'a>(
    state: &'a WorldMapState,
    node: &UiMapNode,
) -> Option<(
    &'a crate::script::WorldMapContinentView,
    &'a crate::script::WorldMapZoneView,
)> {
    let (ci, zi) = node.selection?;
    let cont = state.continents.get(ci.checked_sub(1)? as usize)?;
    let zone = cont.zones.get(zi.checked_sub(1)? as usize)?;
    Some((cont, zone))
}

/// Add the uiMapID members to the `C_Map` table [`super::map`] built.
pub(super) fn extend_c_map(lua: &Lua, t: &Table) -> mlua::Result<()> {
    // GetFallbackWorldMapID() → the root. A caller asks this when it has no map to show and wants
    // the widest one there is; here that is the world sheet, always.
    t.set(
        "GetFallbackWorldMapID",
        lua.create_function(|_, ()| Ok(WORLD_UI_MAP_ID))?,
    )?;

    // GetMapInfo(uiMapID) → { mapID, name, mapType, parentMapID, flags }, or nil.
    //
    // nil for an unknown id, which is also the answer on a run with no catalog: a caller's
    // `local info = C_Map.GetMapInfo(id); if info then` is the guard every consumer in the corpus
    // writes, and an empty table would defeat it.
    t.set(
        "GetMapInfo",
        lua.create_function(|lua, ui_map_id: Option<u32>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            match ui_map_id.and_then(|id| uimap::node(&model.worldmap, id)) {
                Some(node) => Ok(Value::Table(map_info(lua, node)?)),
                None => Ok(Value::Nil),
            }
        })?,
    )?;

    // GetMapChildrenInfo(uiMapID [, mapType [, allDescendants]]) → an array of info tables.
    //
    // An array always, empty when there are no children: the caller's shape is `ipairs`, and nil
    // there raises. That differs from `GetMapInfo` above on purpose — "this map has no children"
    // is a fact about a map that exists, while "there is no such map" is not.
    t.set(
        "GetMapChildrenInfo",
        lua.create_function(
            |lua, (ui_map_id, want_type, all): (Option<u32>, Option<u8>, Option<bool>)| {
                let out = lua.create_table()?;
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                let Some(id) = ui_map_id else {
                    return Ok(out);
                };
                for node in uimap::children(&model.worldmap, id, want_type, all.unwrap_or(false)) {
                    out.set(out.raw_len() + 1, map_info(lua, node)?)?;
                }
                Ok(out)
            },
        )?,
    )?;

    // GetMapRectOnMap(uiMapID, topUiMapID) → left, right, top, bottom, normalized on `top`.
    //
    // **No values** rather than a zero rect when the two are unrelated or either has no
    // placement, because every caller divides by the span: a truthful `0, 0, 0, 0` becomes a
    // division by zero and places the whole map on one pixel. OpenMapClassic's own cache tests
    // exactly that (`Map/Stitch.lua:232`, `rr > l and b > t`), which is the shape to answer.
    t.set(
        "GetMapRectOnMap",
        lua.create_function(|lua, (ui_map_id, top): (Option<u32>, Option<u32>)| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let rect = ui_map_id
                .zip(top)
                .and_then(|(id, top)| rect_on_map(&model.worldmap, id, top));
            Ok(match rect {
                Some((l, r, t, b)) => MultiValue::from_vec(vec![
                    Value::Number(f64::from(l)),
                    Value::Number(f64::from(r)),
                    Value::Number(f64::from(t)),
                    Value::Number(f64::from(b)),
                ]),
                None => MultiValue::new(),
            })
        })?,
    )?;

    // GetMapArtLayers(uiMapID) → one layer, the 1.12 detail frame's geometry (see LAYER_WIDTH).
    //
    // An array of one, not a bare table: Era's maps have several layers at different zooms and
    // callers index `layers[1]`.
    t.set(
        "GetMapArtLayers",
        lua.create_function(|lua, ui_map_id: Option<u32>| {
            let out = lua.create_table()?;
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(node) = ui_map_id.and_then(|id| uimap::node(&model.worldmap, id)) else {
                return Ok(out);
            };
            if node.map_file.is_empty() {
                return Ok(out);
            }
            let layer = lua.create_table()?;
            layer.set("layerWidth", LAYER_WIDTH)?;
            layer.set("layerHeight", LAYER_HEIGHT)?;
            layer.set("tileWidth", TILE)?;
            layer.set("tileHeight", TILE)?;
            layer.set("minScale", MIN_SCALE)?;
            layer.set("maxScale", MAX_SCALE)?;
            layer.set("additionalZoomSteps", ADDITIONAL_ZOOM_STEPS)?;
            out.set(1, layer)?;
            Ok(out)
        })?,
    )?;

    // GetMapArtLayerTextures(uiMapID, layerIndex) → the layer's tiles as paths, row-major.
    //
    // Paths rather than fileIDs — see the module doc. Row-major and 1-based is the reference's own
    // numbering (`WorldMapFrame.lua:66` walks 1..12 against the twelve tiles the XML anchors four
    // across and three down), and it is the order the caller's `files[(j-1)*cols + k]` reads.
    t.set(
        "GetMapArtLayerTextures",
        lua.create_function(|lua, (ui_map_id, layer): (Option<u32>, Option<u32>)| {
            let out = lua.create_table()?;
            if layer.unwrap_or(1) != 1 {
                return Ok(out);
            }
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(node) = ui_map_id.and_then(|id| uimap::node(&model.worldmap, id)) else {
                return Ok(out);
            };
            if node.map_file.is_empty() {
                return Ok(out);
            }
            let (cols, rows) = tile_grid();
            for n in 1..=(cols * rows) {
                out.set(n, tile_path(&node.map_file, n))?;
            }
            Ok(out)
        })?,
    )?;

    // GetMapArtID(uiMapID) → the id of the art set this map draws.
    //
    // Era's own art ids are a table this client does not have, and the one thing a caller can do
    // with the number is tell two maps' art apart, so the map's own `AreaTable` id is it — unique
    // per row, and 0 for the two continents and the sheet, whose art no other map shares either.
    t.set(
        "GetMapArtID",
        lua.create_function(|lua, ui_map_id: Option<u32>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(ui_map_id
                .and_then(|id| uimap::node(&model.worldmap, id))
                .map(|n| n.area_id))
        })?,
    )?;

    // GetMapInfoAtPosition(uiMapID, x, y) → the child map under a normalized point, one level
    // down.
    //
    // **One level, not the deepest.** The caller walks down with this and re-normalizes through
    // `GetMapRectOnMap` at each step, building the chain from the world down
    // (`Map/Stitch.lua:249`, whose own comment says `{ 947, continent, zone }`); a deepest-first
    // answer would skip the continent and hand back a two-link chain. Both terminate that loop —
    // it stops when the answer is the map it asked about — so this is the shape that keeps the
    // chain it is documented to build.
    t.set(
        "GetMapInfoAtPosition",
        lua.create_function(
            |lua, (ui_map_id, x, y): (Option<u32>, Option<f32>, Option<f32>)| {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                let hit = ui_map_id
                    .zip(x)
                    .zip(y)
                    .and_then(|((id, x), y)| uimap::child_at(&model.worldmap, id, x, y));
                match hit {
                    Some(node) => Ok(Value::Table(map_info(lua, node)?)),
                    None => Ok(Value::Nil),
                }
            },
        )?,
    )?;

    // GetMapHighlightInfoAtPosition(uiMapID, x, y) → texture, atlasID, texPctX, texPctY,
    // textureX, textureY, scrollChildX, scrollChildY.
    //
    // The same numbers 1.12's own `UpdateMapHighlight` answers at continent level, out of the same
    // `continent_hover` (`worldmap.rs`) — so the zone outline this lights up is the one the stock
    // window lights up, and the two cannot drift. A **path** stands where Era returns a fileDataID,
    // for the reason the module doc gives; `atlasID` is nil, since 1.12 has no atlases and a
    // caller picks whichever of the two is non-nil.
    t.set(
        "GetMapHighlightInfoAtPosition",
        lua.create_function(
            |lua, (ui_map_id, x, y): (Option<u32>, Option<f32>, Option<f32>)| {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                let wm = &model.worldmap;
                let found = ui_map_id
                    .zip(x)
                    .zip(y)
                    .and_then(|((id, x), y)| uimap::child_at(wm, id, x, y))
                    .and_then(|node| views(wm, node))
                    .and_then(|(cont, zone)| {
                        crate::script::worldmap::continent_highlight(cont, zone)
                    });
                let Some(h) = found else {
                    return Ok(MultiValue::new());
                };
                Ok(MultiValue::from_vec(vec![
                    Value::String(lua.create_string(format!(
                        "Interface\\WorldMap\\{f}\\{f}Highlight",
                        f = h.file
                    ))?),
                    Value::Nil,
                    // texPctX is 1.0 at continent level in the reference too (`0x4a822a`): the
                    // highlight art's x axis is used whole, only its y is padded.
                    Value::Number(1.0),
                    Value::Number(h.tex_pct_y),
                    Value::Number(h.texture.0),
                    Value::Number(h.texture.1),
                    Value::Number(h.scroll.0),
                    Value::Number(h.scroll.1),
                ]))
            },
        )?,
    )?;

    // GetBestMapForUnit(unit) → the uiMapID of the map that unit is on.
    //
    // Only the player: the per-frame feed resolves the player's zone (`ui_world_map.rs`) and
    // nothing resolves anyone else's, so another token is an honest nil rather than the player's
    // answer wearing someone else's name. An instance map answers first, because the resolver
    // reaches its orphan leg only when the continent walk misses (`0x4a66c3`), so at most one is
    // set and that one is where the player is.
    t.set(
        "GetBestMapForUnit",
        lua.create_function(|lua, token: Option<String>| {
            if token.as_deref() != Some("player") {
                return Ok(None);
            }
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let wm = &model.worldmap;
            if let Some(row) = wm.player_direct_area {
                return Ok(uimap::node_for_direct_area(wm, row).map(|n| n.ui_map_id));
            }
            Ok(wm
                .player_zone
                .and_then(|sel| uimap::node_for_selection(wm, sel))
                .map(|n| n.ui_map_id))
        })?,
    )?;

    // GetPlayerMapPosition(uiMapID, unit) → a Vector2D, or nil off that map.
    t.set(
        "GetPlayerMapPosition",
        lua.create_function(|lua, (ui_map_id, token): (Option<u32>, Option<String>)| {
            if token.as_deref() != Some("player") {
                return Ok(Value::Nil);
            }
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let found = ui_map_id
                .and_then(|id| uimap::node(&model.worldmap, id))
                .and_then(|node| player_position_on(&model, &model.worldmap, node));
            match found {
                Some((u, v)) => Ok(Value::Table(vector2d(lua, f64::from(u), f64::from(v))?)),
                None => Ok(Value::Nil),
            }
        })?,
    )?;

    // GetWorldPosFromMapPos(uiMapID, mapPos) → continentID, worldPos.
    //
    // `continentID` is the `Map.dbc` id, which is what the modern client's own continent ids are
    // and what the caller's per-continent tables are keyed by (OpenMapClassic's
    // `MapMinimapFolder = { [0] = "Azeroth", [1] = "Kalimdor" }`). `worldPos` is a Vector2D of
    // `(x, y)` in world yards — north and west — which is the pairing `WorldMapArea`'s own rect
    // uses: its left/right bound the y axis and its top/bottom the x axis.
    t.set(
        "GetWorldPosFromMapPos",
        lua.create_function(|lua, (ui_map_id, pos): (Option<u32>, Option<Table>)| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let wm = &model.worldmap;
            let Some(node) = ui_map_id.and_then(|id| uimap::node(wm, id)) else {
                return Ok(MultiValue::new());
            };
            let (u, v) = match &pos {
                Some(p) => (
                    p.get::<Option<f32>>("x")?.unwrap_or(0.0),
                    p.get::<Option<f32>>("y")?.unwrap_or(0.0),
                ),
                None => return Ok(MultiValue::new()),
            };
            // The sheet has no yard rect of its own: the point falls on whichever continent's rect
            // holds it, and that continent's coordinates are the answer.
            let (node, u, v) = if node.ui_map_id == WORLD_UI_MAP_ID {
                match uimap::child_at(wm, WORLD_UI_MAP_ID, u, v) {
                    Some(cont) => {
                        let (cl, cr, ct, cb) = cont.parent_rect;
                        (cont, (u - cl) / (cr - cl), (v - ct) / (cb - ct))
                    }
                    None => return Ok(MultiValue::new()),
                }
            } else {
                (node, u, v)
            };
            let Some((x, y)) = uimap::world_position_of(node, u, v) else {
                return Ok(MultiValue::new());
            };
            Ok(MultiValue::from_vec(vec![
                node.continent_map_id
                    .map_or(Value::Nil, |id| Value::Integer(i64::from(id))),
                Value::Table(vector2d(lua, f64::from(x), f64::from(y))?),
            ]))
        })?,
    )?;

    // GetAreaInfo(areaID) → the area's name.
    //
    // The whole `AreaTable.dbc` name column, the same table `GetAreas` answers from — so a subzone
    // this client never puts on a map still has a name, which is what a caller labelling a pin
    // wants.
    t.set(
        "GetAreaInfo",
        lua.create_function(|lua, area_id: Option<u32>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(area_id
                .and_then(|id| model.worldmap.areas.get(&id))
                .cloned())
        })?,
    )?;

    install_user_waypoint(lua, t)?;
    Ok(())
}

/// The user waypoint: the modern client's single map pin, which a caller sets, reads back and
/// clears.
///
/// State, not a query — so it lives on [`WorldMapState`] beside the selection rather than being
/// invented per call. It is one pin because the modern client's is one pin; an addon wanting more
/// keeps its own list, which is what OpenMapClassic does when this refuses
/// (`Map/Nav.lua:221`: `mod.char.pin = not blizzard and { … }`).
fn install_user_waypoint(lua: &Lua, t: &Table) -> mlua::Result<()> {
    // CanSetUserWaypointOnMap(uiMapID) → whether a pin may be dropped there.
    //
    // Any map in the graph with a placement. A map with no rectangle cannot carry a pin anything
    // could draw, and saying yes there would make the caller believe a pin it never sees.
    t.set(
        "CanSetUserWaypointOnMap",
        lua.create_function(|lua, ui_map_id: Option<u32>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(ui_map_id
                .and_then(|id| uimap::node(&model.worldmap, id))
                .is_some_and(|n| n.ui_map_id == WORLD_UI_MAP_ID || n.placed_on_world()))
        })?,
    )?;

    // SetUserWaypoint(uiMapPoint) — the table `UiMapPoint.CreateFromCoordinates` makes.
    t.set(
        "SetUserWaypoint",
        lua.create_function(|lua, point: Option<Table>| {
            let Some(p) = point else {
                return Ok(false);
            };
            let id: Option<u32> = p.get("uiMapID")?;
            let pos: Option<Table> = p.get("position")?;
            let (Some(id), Some(pos)) = (id, pos) else {
                return Ok(false);
            };
            let (x, y) = (
                pos.get::<Option<f32>>("x")?.unwrap_or(0.0),
                pos.get::<Option<f32>>("y")?.unwrap_or(0.0),
            );
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            if uimap::node(&model.worldmap, id).is_none() {
                return Ok(false);
            }
            model.worldmap.user_waypoint = Some((id, x, y));
            Ok(true)
        })?,
    )?;

    t.set(
        "HasUserWaypoint",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(model.worldmap.user_waypoint.is_some())
        })?,
    )?;

    t.set(
        "GetUserWaypoint",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some((id, x, y)) = model.worldmap.user_waypoint else {
                return Ok(Value::Nil);
            };
            let out = lua.create_table()?;
            out.set("uiMapID", id)?;
            out.set("position", vector2d(lua, f64::from(x), f64::from(y))?)?;
            Ok(Value::Table(out))
        })?,
    )?;

    t.set(
        "ClearUserWaypoint",
        lua.create_function(|lua, ()| {
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            model.worldmap.user_waypoint = None;
            Ok(())
        })?,
    )?;

    // GetUserWaypointHyperlink() → the `|Hworldmap:…|h` link the modern client pastes into chat.
    //
    // The modern format is `worldmap:<uiMapID>:<x*10000>:<y*10000>`, and the integer scaling is
    // the part that matters: a reader parses three integers. This client's chat has no handler for
    // the link type, so the string is text — which is exactly what it is for a player pasting
    // coordinates to a friend, and nothing here claims the click works.
    t.set(
        "GetUserWaypointHyperlink",
        lua.create_function(|lua: &Lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(model.worldmap.user_waypoint.map(|(id, x, y)| {
                let (xi, yi) = ((x * 10_000.0) as i64, (y * 10_000.0) as i64);
                format!("|cffffff00|Hworldmap:{id}:{xi}:{yi}|h[Map Pin Location]|h|r")
            }))
        })?,
    )?;
    Ok(())
}

/// `C_MapExplorationInfo`: the exploration overlays for one map, as the canvas draws them.
///
/// One member. It is the same `WorldMapOverlay.dbc` rows the stock window draws
/// (`WorldMapFrame.lua:107-160`) and the same reveal gate — an overlay appears once any of its
/// area's explore bits is set — published in the shape the canvas framework reads: one entry per
/// overlay with its pixel offset and size and its tiles as a list. The tiles are **paths**, for
/// the reason [`extend_c_map`]'s module doc gives, under the `fileDataIDs` key Era uses, because
/// the key is what callers index and renaming it would help no one.
pub(super) fn install_exploration(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;

    // GetExploredMapTextures(uiMapID) → an array of overlay entries, or nil.
    //
    // nil rather than an empty array when the map is unknown, matching every other member's split
    // between "no such map" and "that map has none": the caller's own idiom is
    // `GetExploredMapTextures(mapID) or {}` (`Map/Stitch.lua:509`), which reads both the same way,
    // and the distinction is for the callers that do look.
    t.set(
        "GetExploredMapTextures",
        lua.create_function(|lua, ui_map_id: Option<u32>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let wm = &model.worldmap;
            let Some(node) = ui_map_id.and_then(|id| uimap::node(wm, id)) else {
                return Ok(Value::Nil);
            };
            let out = lua.create_table()?;
            let Some((_, zone)) = views(wm, node) else {
                // A continent, the sheet or an orphan: no overlay rows, which is an empty list.
                return Ok(Value::Table(out));
            };
            for o in &zone.overlays {
                if !o
                    .explore_bits
                    .iter()
                    .any(|&b| explored_bit(&wm.explored, b))
                {
                    continue;
                }
                let row = lua.create_table()?;
                row.set("textureWidth", o.width)?;
                row.set("textureHeight", o.height)?;
                row.set("offsetX", o.offset_x)?;
                row.set("offsetY", o.offset_y)?;
                // The reference's own tile count for a row: `ceil(w/256) * ceil(h/256)`, numbered
                // row-major from 1 (`WorldMapFrame.lua:115-158`).
                let (cols, rows) = (o.width.div_ceil(TILE), o.height.div_ceil(TILE));
                let files = lua.create_table()?;
                for n in 1..=(cols * rows) {
                    files.set(n, format!("{}{n}", o.texture))?;
                }
                row.set("fileDataIDs", files)?;
                // The modern field for an overlay that appears only under the cursor (a highlight,
                // not a reveal). 1.12 has no such row — every `WorldMapOverlay` row is a reveal —
                // so it is false, and the caller's `if not info.isShownByMouseOver` takes them all.
                row.set("isShownByMouseOver", false)?;
                out.set(out.raw_len() + 1, row)?;
            }
            Ok(Value::Table(out))
        })?,
    )?;
    Ok(t)
}

/// `BenillaMapTextures(uiMapID)` — every overlay a map has, explored or not, in
/// `GetExploredMapTextures`' own shape with an `explored` flag added.
///
/// Era's API has no such call because Era's client has no use for one: a modern map addon that
/// wants to show unexplored ground ships a **table of FileDataIDs** scraped from the retail
/// client (OpenMapClassic's `ns.MapReveal`, 41 maps of them) and hands those straight to
/// `SetTexture`. Those ids name retail files; this client has none of them, so reveal mode drew
/// exactly nothing and "show unexplored areas" was a switch with no effect — measured, the same
/// view with the fog `default` and `reveal` is pixel-identical.
///
/// The overlays themselves are not missing: `WorldMapOverlay.dbc` has every one of them with its
/// texture and its rect, and the explored half already draws from exactly this function. All
/// that was missing was a way to ask for the other half. Named for this client rather than
/// dressed as a `C_` member, as `BenillaMapIDForSelection` is, so no addon mistakes it for an
/// API it can expect elsewhere; the port that uses it feature-tests the name.
pub(super) fn install_all_textures(lua: &Lua) -> mlua::Result<()> {
    lua.globals().set(
        "BenillaMapTextures",
        lua.create_function(|lua, ui_map_id: Option<u32>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let wm = &model.worldmap;
            let Some(node) = ui_map_id.and_then(|id| uimap::node(wm, id)) else {
                return Ok(Value::Nil);
            };
            let out = lua.create_table()?;
            let Some((_, zone)) = views(wm, node) else {
                return Ok(Value::Table(out));
            };
            for o in &zone.overlays {
                let row = lua.create_table()?;
                row.set("textureWidth", o.width)?;
                row.set("textureHeight", o.height)?;
                row.set("offsetX", o.offset_x)?;
                row.set("offsetY", o.offset_y)?;
                let (cols, rows) = (o.width.div_ceil(TILE), o.height.div_ceil(TILE));
                let files = lua.create_table()?;
                for n in 1..=(cols * rows) {
                    files.set(n, format!("{}{n}", o.texture))?;
                }
                row.set("fileDataIDs", files)?;
                row.set("isShownByMouseOver", false)?;
                row.set(
                    "explored",
                    o.explore_bits
                        .iter()
                        .any(|&b| explored_bit(&wm.explored, b)),
                )?;
                out.set(out.raw_len() + 1, row)?;
            }
            Ok(Value::Table(out))
        })?,
    )
}

/// Bit `n` of the `PLAYER_EXPLORED_ZONES_1` bitset, the same read the window's own overlay gate
/// makes.
fn explored_bit(explored: &[u32], n: u32) -> bool {
    explored
        .get((n / 32) as usize)
        .is_some_and(|w| w & (1 << (n % 32)) != 0)
}

/// `CreateVector2D` and `UiMapPoint`, the two globals a `C_Map` caller needs to *build* an
/// argument rather than read a return.
pub(super) fn install_globals(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    g.set(
        "CreateVector2D",
        lua.create_function(|lua, (x, y): (Option<f64>, Option<f64>)| {
            vector2d(lua, x.unwrap_or(0.0), y.unwrap_or(0.0))
        })?,
    )?;

    // `UiMapPoint`, the argument shape `C_Map.SetUserWaypoint` takes. Two constructors, both of
    // which every caller in the corpus feature-tests before using
    // (`Map/Nav.lua:216`: `UiMapPoint and UiMapPoint.CreateFromCoordinates`).
    let point = lua.create_table()?;
    point.set(
        "CreateFromCoordinates",
        lua.create_function(
            |lua, (id, x, y, _z): (Option<u32>, Option<f64>, Option<f64>, Option<f64>)| {
                let t = lua.create_table()?;
                t.set("uiMapID", id)?;
                t.set(
                    "position",
                    vector2d(lua, x.unwrap_or(0.0), y.unwrap_or(0.0))?,
                )?;
                Ok(t)
            },
        )?,
    )?;
    point.set(
        "CreateFromVector2D",
        lua.create_function(
            |lua, (id, vec, _z): (Option<u32>, Option<Table>, Option<f64>)| {
                let t = lua.create_table()?;
                t.set("uiMapID", id)?;
                let (x, y) = match &vec {
                    Some(v) => (
                        v.get::<Option<f64>>("x")?.unwrap_or(0.0),
                        v.get::<Option<f64>>("y")?.unwrap_or(0.0),
                    ),
                    None => (0.0, 0.0),
                };
                t.set("position", vector2d(lua, x, y)?)?;
                Ok(t)
            },
        )?,
    )?;
    g.set("UiMapPoint", point)?;
    Ok(())
}
