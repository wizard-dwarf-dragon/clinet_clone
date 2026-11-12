//! The uiMapID half of `C_Map`, plus `C_MapExplorationInfo`. (`CreateVector2D`, `Vector2DMixin`
//! and `UiMapPoint` are `lua/vector2d.lua`.)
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
//! **Which number names a map.** The ids here are Era's uiMapIDs (world 947, the continents
//! 1414/1415, the zones 1411..1458), because the canvas addons this was built for carry tables
//! keyed by them. ClassicAPI's own DLL keys the same members by `AreaTable.dbc` id, so a zone's
//! area id is accepted wherever a uiMapID is ([`arg_node`]) and names the same node; what comes
//! back (`mapID`, `parentMapID`, `GetBestMapForUnit`) is always the Era id. The DLL's negative
//! continent ids name nothing here. No id argument raises: a number that names no map, or a
//! value that is not a number at all, reads as "no such map".
//!
//! **What is not built**, and would be a guess rather than a port: the `C_Map` members about
//! maps this client has no concept of (`GetMapGroupID`, `GetMapLinksForMap`,
//! `GetBountySetIDForMap`), and `C_MapExplorationInfo.GetExploredAreaIDsAtPosition`, which tests
//! the overlay art's own alpha at a texel and so needs decoded pixels the VM does not hold.
//! Listed in `docs/ADDON_COMPAT.md` rather than stubbed: a member answering a plausible-looking
//! nothing is worse than an absent one, which a caller's `if C_Map.X then` can see.

use mlua::{Lua, MultiValue, Table, Value};

use crate::script::uimap::{self, UiMapNode, WORLD_UI_MAP_ID};
use crate::script::worldmap::UserWaypoint;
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

/// A `Vector2D`: `x`, `y` and the methods of the global `Vector2DMixin` (`lua/vector2d.lua`),
/// which is what `CreateVector2D` makes.
///
/// The methods are copied off the mixin table rather than got by calling `CreateVector2D`: every
/// caller here holds the model borrowed, and a script-replaceable global run under that borrow
/// could re-enter a binding that wants it mutably. A copy runs no script. With the mixin absent
/// (a script cleared it) the answer is the bare two-field table, which every `.x`/`.y` reader
/// still takes.
pub(super) fn vector2d(lua: &Lua, x: f64, y: f64) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    if let Value::Table(mixin) = lua.globals().raw_get::<Value>("Vector2DMixin")? {
        for pair in mixin.pairs::<Value, Value>() {
            let (k, v) = pair?;
            t.raw_set(k, v)?;
        }
    }
    t.raw_set("x", x)?;
    t.raw_set("y", y)?;
    Ok(t)
}

/// A map id as a script gave it: a whole, non-negative number, or `None`. Anything else — nil, a
/// string that is not a number, a fraction, one of the DLL's negative continent ids — names no
/// map, and the member answers its "no such map" rather than raising.
fn arg_id(v: &Value) -> Option<u32> {
    let n = match v {
        Value::Integer(i) => *i as f64,
        Value::Number(n) => *n,
        Value::String(s) => s.to_str().ok()?.trim().parse::<f64>().ok()?,
        _ => return None,
    };
    (n >= 0.0 && n <= f64::from(u32::MAX) && n.fract() == 0.0).then_some(n as u32)
}

/// The node an id argument names: by uiMapID first, then as the `AreaTable.dbc` id of a zone
/// (see the module doc). The two ranges do not meet in the shipped data — the Era block is
/// 1411..1461 and no mapped zone's area id falls in it — and where a realm's added row does
/// collide, the uiMapID reading wins, since that is the id this client hands out.
fn arg_node<'a>(state: &'a WorldMapState, v: &Value) -> Option<&'a UiMapNode> {
    let id = arg_id(v)?;
    uimap::node(state, id).or_else(|| {
        (id != 0)
            .then(|| state.uimap.iter().find(|n| n.area_id == id))
            .flatten()
    })
}

/// A `{ x, y }` argument's two numbers; a missing field is 0, a non-table is `None`.
fn arg_xy(v: &Value) -> mlua::Result<Option<(f64, f64)>> {
    let Value::Table(t) = v else {
        return Ok(None);
    };
    let field = |k: &str| -> mlua::Result<f64> {
        Ok(match t.get::<Value>(k)? {
            Value::Integer(i) => i as f64,
            Value::Number(n) => n,
            _ => 0.0,
        })
    };
    Ok(Some((field("x")?, field("y")?)))
}

/// The continent a node sits on: itself when it is one, else the nearest ancestor that is.
fn continent_of<'a>(state: &'a WorldMapState, node: &'a UiMapNode) -> Option<&'a UiMapNode> {
    let mut at = node;
    // The tree is three deep; the bound is against a malformed catalog whose parents loop.
    for _ in 0..8 {
        if at.map_type == uimap::map_type::CONTINENT {
            return Some(at);
        }
        at = uimap::node(state, at.parent_ui_map_id)?;
    }
    None
}

/// A node's rect on the world sheet, with the sheet itself as the unit square. `None` for a map
/// with no place on it.
fn sheet_rect(node: &UiMapNode) -> Option<(f64, f64, f64, f64)> {
    if node.ui_map_id == WORLD_UI_MAP_ID {
        return Some((0.0, 1.0, 0.0, 1.0));
    }
    let (l, r, t, b) = node.world_rect;
    node.placed_on_world()
        .then_some((f64::from(l), f64::from(r), f64::from(t), f64::from(b)))
}

/// Whether a map has the yard rect a pin needs: every zone, continent and placed instance map
/// does, the world sheet does not.
fn holds_a_pin(node: &UiMapNode) -> bool {
    let (l, r, t, b) = node.loc_rect;
    l != r && t != b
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

/// Whether a map has art to draw: an art folder on its row, and a first tile the asset chain can
/// serve. A realm row whose folder ships no tiles (a planned zone) is a map with a rect and no
/// picture, and a canvas told it has a layer would draw twelve missing-texture squares. With no
/// host probe (a headless run) the folder alone decides.
fn has_art(model: &Model, node: &UiMapNode) -> bool {
    if node.map_file.is_empty() {
        return false;
    }
    match model.texture_probe.as_ref() {
        Some(probe) => probe(&tile_path(&node.map_file, 1)),
        None => true,
    }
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
        lua.create_function(|lua, ui_map_id: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            match arg_node(&model.worldmap, &ui_map_id) {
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
            |lua, (ui_map_id, want_type, all): (Value, Value, Option<bool>)| {
                let out = lua.create_table()?;
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                let Some(id) = arg_node(&model.worldmap, &ui_map_id).map(|n| n.ui_map_id) else {
                    return Ok(out);
                };
                // A type no map has (a number past the four kinds) filters everything out, which
                // is the true answer; nil is "any kind".
                let want_type = match &want_type {
                    Value::Nil => None,
                    v => Some(
                        arg_id(v)
                            .and_then(|n| u8::try_from(n).ok())
                            .unwrap_or(u8::MAX),
                    ),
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
    //
    // A `top` that names no map at all measures against the zone's own continent, which is the
    // map a caller passing nothing there means. A `top` that names a real but unrelated map is
    // still nothing: the rect of Durotar on Eastern Kingdoms is not a rect.
    t.set(
        "GetMapRectOnMap",
        lua.create_function(|lua, (ui_map_id, top): (Value, Value)| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let wm = &model.worldmap;
            let rect = arg_node(wm, &ui_map_id).and_then(|node| {
                let top = match arg_node(wm, &top) {
                    Some(top) => top,
                    None => continent_of(wm, node)?,
                };
                rect_on_map(wm, node.ui_map_id, top.ui_map_id)
            });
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
        lua.create_function(|lua, ui_map_id: Value| {
            let out = lua.create_table()?;
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(node) = arg_node(&model.worldmap, &ui_map_id) else {
                return Ok(out);
            };
            if !has_art(&model, node) {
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
        lua.create_function(|lua, (ui_map_id, layer): (Value, Value)| {
            let out = lua.create_table()?;
            if !matches!(layer, Value::Nil) && arg_id(&layer) != Some(1) {
                return Ok(out);
            }
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(node) = arg_node(&model.worldmap, &ui_map_id) else {
                return Ok(out);
            };
            if !has_art(&model, node) {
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
        lua.create_function(|lua, ui_map_id: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(arg_node(&model.worldmap, &ui_map_id).map(|n| n.area_id))
        })?,
    )?;

    // MapHasArt(uiMapID) → whether the map's first tile is a file the asset chain can serve.
    //
    // Always a boolean: an unknown id is false, not nil, so `if not C_Map.MapHasArt(id) then`
    // reads the same for a map that does not exist and one that has no picture.
    t.set(
        "MapHasArt",
        lua.create_function(|lua, ui_map_id: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(arg_node(&model.worldmap, &ui_map_id).is_some_and(|n| has_art(&model, n)))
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
            |lua, (ui_map_id, x, y): (Value, Option<f32>, Option<f32>)| {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                let wm = &model.worldmap;
                let hit = arg_node(wm, &ui_map_id)
                    .zip(x)
                    .zip(y)
                    .and_then(|((n, x), y)| uimap::child_at(wm, n.ui_map_id, x, y));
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
            |lua, (ui_map_id, x, y): (Value, Option<f32>, Option<f32>)| {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                let wm = &model.worldmap;
                let found = arg_node(wm, &ui_map_id)
                    .zip(x)
                    .zip(y)
                    .and_then(|((n, x), y)| uimap::child_at(wm, n.ui_map_id, x, y))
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
        lua.create_function(|lua, (ui_map_id, token): (Value, Option<String>)| {
            if token.as_deref() != Some("player") {
                return Ok(Value::Nil);
            }
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let found = arg_node(&model.worldmap, &ui_map_id)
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
        lua.create_function(|lua, (ui_map_id, pos): (Value, Value)| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let wm = &model.worldmap;
            let Some(node) = arg_node(wm, &ui_map_id) else {
                return Ok(MultiValue::new());
            };
            let Some((u, v)) = arg_xy(&pos)? else {
                return Ok(MultiValue::new());
            };
            let (u, v) = (u as f32, v as f32);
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

    // GetMapPosFromWorldPos(continentID, worldPos [, overrideUiMapID]) → uiMapID, mapPosition.
    //
    // The inverse of the member above, with the same pairing: `continentID` is a `Map.dbc` id and
    // `worldPos` is `(x, y)` in world yards. Without an override the answer is the zone whose
    // rect holds the point, or the continent itself for a point between zones (open sea); with
    // one, the point is expressed on that map, and a point outside it is no values — an arrow
    // off the map is not drawn at the edge.
    t.set(
        "GetMapPosFromWorldPos",
        lua.create_function(|lua, (continent, pos, over): (Value, Value, Value)| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let wm = &model.worldmap;
            let cont = arg_id(&continent).and_then(|id| {
                wm.uimap.iter().find(|n| {
                    n.map_type == uimap::map_type::CONTINENT && n.continent_map_id == Some(id)
                })
            });
            let (Some(cont), Some((x, y))) = (cont, arg_xy(&pos)?) else {
                return Ok(MultiValue::new());
            };
            let (x, y) = (x as f32, y as f32);
            let inside = |(u, v): (f32, f32)| (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v);
            let found = if matches!(over, Value::Nil) {
                uimap::position_on(cont, x, y)
                    .filter(|p| inside(*p))
                    .map(|(u, v)| match uimap::child_at(wm, cont.ui_map_id, u, v) {
                        Some(zone) => (zone, uimap::position_on(zone, x, y).unwrap_or((u, v))),
                        None => (cont, (u, v)),
                    })
            } else {
                arg_node(wm, &over).and_then(|want| {
                    if want.ui_map_id == WORLD_UI_MAP_ID {
                        let (u, v) = uimap::position_on(cont, x, y)?;
                        let (cl, cr, ct, cb) = cont.world_rect;
                        return Some((want, (cl + u * (cr - cl), ct + v * (cb - ct))));
                    }
                    if want.continent_map_id != cont.continent_map_id {
                        return None;
                    }
                    Some((want, uimap::position_on(want, x, y)?))
                })
            };
            match found.filter(|(_, p)| inside(*p)) {
                Some((node, (u, v))) => Ok(MultiValue::from_vec(vec![
                    Value::Integer(i64::from(node.ui_map_id)),
                    Value::Table(vector2d(lua, f64::from(u), f64::from(v))?),
                ])),
                None => Ok(MultiValue::new()),
            }
        })?,
    )?;

    // GetAreaInfo(areaID) → the area's name.
    //
    // The whole `AreaTable.dbc` name column, the same table `GetAreas` answers from — so a subzone
    // this client never puts on a map still has a name, which is what a caller labelling a pin
    // wants.
    t.set(
        "GetAreaInfo",
        lua.create_function(|lua, area_id: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(arg_id(&area_id)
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
///
/// `USER_WAYPOINT_UPDATED` (no arguments) is queued by each change a reader could see: every
/// successful set, and a clear that removed a pin. A clear with nothing to remove changes
/// nothing and says nothing.
fn install_user_waypoint(lua: &Lua, t: &Table) -> mlua::Result<()> {
    // CanSetUserWaypointOnMap(uiMapID) → whether a pin may be dropped there.
    //
    // A pin is a point in the world, so the map needs the yard rect that turns its fractions
    // into one: zones, continents and placed instance maps have it, the world sheet does not.
    // Saying yes there would make the caller believe a pin no other map could then show.
    t.set(
        "CanSetUserWaypointOnMap",
        lua.create_function(|lua, ui_map_id: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(arg_node(&model.worldmap, &ui_map_id).is_some_and(holds_a_pin))
        })?,
    )?;

    // SetUserWaypoint(uiMapPoint) → whether it was set. The argument is the table
    // `UiMapPoint.CreateFromCoordinates` makes: `{ uiMapID, position = { x, y } [, z] }`.
    //
    // The id is kept as the caller wrote it (a zone's area id stays the area id) and the
    // fractions as doubles, so `GetUserWaypoint` hands back the numbers that went in.
    t.set(
        "SetUserWaypoint",
        lua.create_function(|lua, point: Value| {
            let Value::Table(p) = point else {
                return Ok(false);
            };
            let id = arg_id(&p.get::<Value>("uiMapID")?);
            let pos = arg_xy(&p.get::<Value>("position")?)?;
            let z = match p.get::<Value>("z")? {
                Value::Integer(i) => Some(i as f64),
                Value::Number(n) => Some(n),
                _ => None,
            };
            let (Some(id), Some((x, y))) = (id, pos) else {
                return Ok(false);
            };
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            if !arg_node(&model.worldmap, &Value::Integer(i64::from(id))).is_some_and(holds_a_pin) {
                return Ok(false);
            }
            model.worldmap.user_waypoint = Some(UserWaypoint { id, x, y, z });
            model
                .pending_events
                .push(("USER_WAYPOINT_UPDATED".to_string(), Vec::new()));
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
            match model.worldmap.user_waypoint {
                Some(pin) => Ok(Value::Table(ui_map_point(lua, pin)?)),
                None => Ok(Value::Nil),
            }
        })?,
    )?;

    t.set(
        "ClearUserWaypoint",
        lua.create_function(|lua, ()| {
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            if model.worldmap.user_waypoint.take().is_some() {
                model
                    .pending_events
                    .push(("USER_WAYPOINT_UPDATED".to_string(), Vec::new()));
            }
            Ok(())
        })?,
    )?;

    // GetUserWaypointPositionForMap(uiMapID) → the pin as a Vector2D on that map, or nil.
    //
    // The pin is kept against the one map it was dropped on; a canvas showing another map asks
    // where it falls there. Both maps' rects on the world sheet are the common space: the pin is
    // lifted onto the sheet through its own map's rect and lowered through the asked map's. nil
    // when the result is off the asked map, and for an instance map, which has no place on the
    // sheet and so shows only a pin dropped on itself.
    t.set(
        "GetUserWaypointPositionForMap",
        lua.create_function(|lua, ui_map_id: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let wm = &model.worldmap;
            let found = model.worldmap.user_waypoint.and_then(|pin| {
                let want = arg_node(wm, &ui_map_id)?;
                let from = arg_node(wm, &Value::Integer(i64::from(pin.id)))?;
                if want.ui_map_id == from.ui_map_id {
                    return Some((pin.x, pin.y));
                }
                let (fl, fr, ft, fb) = sheet_rect(from)?;
                let (wl, wr, wt, wb) = sheet_rect(want)?;
                let (sx, sy) = (fl + pin.x * (fr - fl), ft + pin.y * (fb - ft));
                let (u, v) = ((sx - wl) / (wr - wl), (sy - wt) / (wb - wt));
                ((0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v)).then_some((u, v))
            });
            match found {
                Some((u, v)) => Ok(Value::Table(vector2d(lua, u, v)?)),
                None => Ok(Value::Nil),
            }
        })?,
    )?;

    // GetUserWaypointHyperlink() → the `|Hworldmap:…|h` link the modern client pastes into chat.
    //
    // The modern format is `worldmap:<uiMapID>:<x*10000>:<y*10000>`, and the integer scaling is
    // the part that matters: a reader parses three integers. Rounded, not truncated — 0.6 is not
    // a binary fraction and `0.6 * 10000` truncates to 5999. This client's chat has no handler
    // for the link type, so the string is text — which is exactly what it is for a player
    // pasting coordinates to a friend, and nothing here claims the click works.
    t.set(
        "GetUserWaypointHyperlink",
        lua.create_function(|lua: &Lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(model.worldmap.user_waypoint.map(|pin| {
                let (xi, yi) = (
                    (pin.x * 10_000.0).round() as i64,
                    (pin.y * 10_000.0).round() as i64,
                );
                format!(
                    "|cffffff00|Hworldmap:{}:{xi}:{yi}|h[Map Pin Location]|h|r",
                    pin.id
                )
            }))
        })?,
    )?;

    // GetUserWaypointFromHyperlink(link) → a UiMapPoint, or nil when the text holds no such link.
    //
    // Takes the whole `|H…|h` link, the bare `worldmap:id:x:y` payload, or a chat line with one
    // somewhere in it. The id is read back as written and not tested against the catalog: the
    // link may come from a player on a map this one has not loaded, and `SetUserWaypoint` is
    // where a pin on an unknown map is refused.
    t.set(
        "GetUserWaypointFromHyperlink",
        lua.create_function(|lua, link: Value| {
            let Value::String(link) = link else {
                return Ok(Value::Nil);
            };
            let Ok(text) = link.to_str() else {
                return Ok(Value::Nil);
            };
            let Some((id, x, y)) = parse_worldmap_link(&text) else {
                return Ok(Value::Nil);
            };
            let out = lua.create_table()?;
            out.set("uiMapID", id)?;
            out.set("position", vector2d(lua, x, y)?)?;
            Ok(Value::Table(out))
        })?,
    )?;
    Ok(())
}

/// A pin as the `UiMapPoint` table a caller built it from.
fn ui_map_point(lua: &Lua, pin: UserWaypoint) -> mlua::Result<Table> {
    let out = lua.create_table()?;
    out.set("uiMapID", pin.id)?;
    out.set("position", vector2d(lua, pin.x, pin.y)?)?;
    if let Some(z) = pin.z {
        out.set("z", z)?;
    }
    Ok(out)
}

/// The `(id, x, y)` of the first `worldmap:<id>:<x>:<y>` payload in a string, the two fractions
/// scaled back down from the link's ten-thousandths. The id keeps its sign: a link written by a
/// client whose continents are negative ids reads back as it was written.
fn parse_worldmap_link(text: &str) -> Option<(i64, f64, f64)> {
    let rest = &text[text.find("worldmap:")? + "worldmap:".len()..];
    let mut fields = rest.splitn(3, ':');
    // A field is its leading integer; the last one runs into the link's `|h[...]` tail.
    let int = |field: Option<&str>| -> Option<i64> {
        let field = field?;
        let end = field
            .char_indices()
            .find(|(i, c)| !(c.is_ascii_digit() || (*i == 0 && *c == '-')))
            .map_or(field.len(), |(i, _)| i);
        field[..end].parse::<i64>().ok()
    };
    let (id, x, y) = (
        int(fields.next())?,
        int(fields.next())?,
        int(fields.next())?,
    );
    Some((id, x as f64 / 10_000.0, y as f64 / 10_000.0))
}

/// `C_MapExplorationInfo`: one zone's exploration overlays, split by whether the player has
/// found them.
///
/// The same `WorldMapOverlay.dbc` rows the stock window draws (`WorldMapFrame.lua:107-160`) and
/// the same reveal gate — an overlay is explored once any of its area's explore bits is set.
/// Each row is `C_Map.GetMapOverlays`' row ([`super::map::overlay_row`]) with the tile list a
/// canvas draws added under `fileDataIDs`: the key Era uses and callers index, holding **paths**
/// for the reason this file's module doc gives.
pub(super) fn install_exploration(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    // GetExploredMapTextures([map]) / GetUnexploredMapTextures([map]) → an array of overlay rows.
    //
    // `map` is a uiMapID or a zone's area id; omitted, it is the zone the map window shows. An
    // array always — empty for a map with no overlay rows (a continent, an instance) and for an
    // id that names nothing — because the caller's shape is `ipairs` over the call itself.
    for (name, want_explored) in [
        ("GetExploredMapTextures", true),
        ("GetUnexploredMapTextures", false),
    ] {
        t.set(
            name,
            lua.create_function(move |lua, map: Value| {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                let wm = &model.worldmap;
                let out = lua.create_table()?;
                let zone = match &map {
                    Value::Nil => super::map::queried_zone(wm, None),
                    v => match arg_node(wm, v) {
                        Some(node) => views(wm, node).map(|(_, zone)| zone),
                        None => super::map::queried_zone(wm, arg_id(v).or(Some(0))),
                    },
                };
                let Some(zone) = zone else {
                    return Ok(out);
                };
                for o in &zone.overlays {
                    let explored = o
                        .explore_bits
                        .iter()
                        .any(|&b| explored_bit(&wm.explored, b));
                    if explored != want_explored {
                        continue;
                    }
                    let row = super::map::overlay_row(lua, o)?;
                    row.raw_set("fileDataIDs", overlay_files(lua, o)?)?;
                    // The modern field for an overlay that appears only under the cursor (a
                    // highlight, not a reveal). 1.12 has no such row — every `WorldMapOverlay`
                    // row is a reveal — so it is false, and the caller's
                    // `if not info.isShownByMouseOver` takes them all.
                    row.raw_set("isShownByMouseOver", false)?;
                    out.raw_set(out.raw_len() + 1, row)?;
                }
                Ok(out)
            })?,
        )?;
    }
    Ok(t)
}

/// An overlay's tiles as paths: the reference's own count for a row, `ceil(w/256) * ceil(h/256)`,
/// numbered row-major from 1 (`WorldMapFrame.lua:115-158`).
fn overlay_files(lua: &Lua, o: &crate::script::WorldMapOverlayView) -> mlua::Result<Table> {
    let (cols, rows) = (o.width.div_ceil(TILE), o.height.div_ceil(TILE));
    let files = lua.create_table()?;
    for n in 1..=(cols * rows) {
        files.raw_set(n, format!("{}{n}", o.texture))?;
    }
    Ok(files)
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
                row.set("fileDataIDs", overlay_files(lua, o)?)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::script::worldmap::{WorldMapContinentView, WorldMapOverlayView, WorldMapZoneView};
    use crate::script::UiScript;

    fn overlay(name: &str, bit: u32) -> WorldMapOverlayView {
        WorldMapOverlayView {
            texture: format!("Interface\\WorldMap\\Elwynn\\{name}"),
            texture_name: name.to_owned(),
            area_id: 87,
            width: 300,
            height: 128,
            offset_x: 10,
            offset_y: 20,
            explore_bits: vec![bit],
            hit_rect: (1, 2, 3, 4),
            area_name: None,
        }
    }

    /// Eastern Kingdoms with Elwynn (area 12, uiMapID 1429) and Stormwind (1519, 1453), on the
    /// rects this install ships.
    fn seeded() -> UiScript {
        let mut s = UiScript::new().unwrap();
        s.set_world_map_catalog(vec![WorldMapContinentView {
            name: "Eastern Kingdoms".to_string(),
            map_file: "Azeroth".to_string(),
            map_id: 0,
            world_rect: (0.62375, 0.02695, 0.92315, 0.87126),
            world_art_rect: (0.62375, 0.02695, 0.92315, 0.87126),
            loc_rect: (17066.666, -17066.666, 12800.0, -12800.0),
            zone_grid: Vec::new(),
            zones: vec![
                WorldMapZoneView {
                    name: "Elwynn Forest".to_string(),
                    area_id: 12,
                    map_file: "Elwynn".to_string(),
                    loc_rect: (1535.4166, -1689.5834, -8449.0, -10598.0),
                    overlays: vec![overlay("GOLDSHIRE", 7), overlay("NORTHSHIRE", 40)],
                },
                WorldMapZoneView {
                    name: "Stormwind City".to_string(),
                    area_id: 1519,
                    map_file: "Stormwind".to_string(),
                    loc_rect: (1008.0, -195.0, -8313.0, -9115.0),
                    overlays: Vec::new(),
                },
            ],
        }]);
        s
    }

    #[test]
    fn a_zones_area_id_names_the_same_map_as_its_ui_map_id() {
        let s = seeded();
        assert_eq!(
            s.eval::<String>(
                r#"local a, b = C_Map.GetMapInfo(12), C_Map.GetMapInfo(1429)
                   return a.mapID .. ":" .. a.name .. ":" .. b.mapID .. ":" .. a.parentMapID"#
            )
            .unwrap(),
            "1429:Elwynn Forest:1429:1415"
        );
        assert_eq!(s.eval::<i64>("return C_Map.GetMapArtID(1429)").unwrap(), 12);
    }

    #[test]
    fn an_id_that_names_no_map_is_no_such_map_and_never_a_raise() {
        let mut s = seeded();
        for id in ["-13", "-694", "0.5", "'x'", "nil", "{}", "99999"] {
            assert!(
                s.eval::<bool>(&format!("return C_Map.GetMapInfo({id}) == nil"))
                    .unwrap(),
                "GetMapInfo({id})"
            );
            assert_eq!(
                s.eval::<i64>(&format!(
                    "return #C_Map.GetMapChildrenInfo({id}) + #C_Map.GetMapArtLayers({id}) \
                     + #C_Map.GetMapArtLayerTextures({id}, 1) \
                     + select('#', C_Map.GetMapRectOnMap({id}, 1415)) \
                     + select('#', C_Map.GetWorldPosFromMapPos({id}, {{x=0.5,y=0.5}}))"
                ))
                .unwrap(),
                0,
                "{id}"
            );
            assert!(
                s.eval::<bool>(&format!(
                    "return C_Map.MapHasArt({id}) == false \
                     and C_Map.CanSetUserWaypointOnMap({id}) == false \
                     and C_Map.GetPlayerMapPosition({id}, 'player') == nil \
                     and C_Map.GetMapArtID({id}) == nil and C_Map.GetAreaInfo({id}) == nil"
                ))
                .unwrap(),
                "{id}"
            );
        }
        assert!(s.take_errors().is_empty());
    }

    #[test]
    fn a_top_that_names_no_map_measures_against_the_zones_own_continent() {
        let s = seeded();
        let on = |top: &str| {
            s.eval::<String>(&format!(
                "local l, r, t, b = C_Map.GetMapRectOnMap(12, {top}) \
                 if not l then return 'none' end \
                 return string.format('%.4f %.4f %.4f %.4f', l, r, t, b)"
            ))
            .unwrap()
        };
        let named = on("1415");
        assert_ne!(named, "none");
        assert_eq!(on("nil"), named);
        assert_eq!(on("-14"), named);
        // A real map that is not an ancestor is still nothing.
        assert_eq!(on("1453"), "none");
    }

    #[test]
    fn map_has_art_asks_the_asset_chain_for_the_first_tile() {
        let mut s = seeded();
        // With no host probe the folder on the row decides.
        assert!(s.eval::<bool>("return C_Map.MapHasArt(1429)").unwrap());
        s.set_texture_probe(Box::new(|path| {
            path == "Interface\\WorldMap\\Elwynn\\Elwynn1"
        }));
        assert!(s.eval::<bool>("return C_Map.MapHasArt(12)").unwrap());
        assert!(!s.eval::<bool>("return C_Map.MapHasArt(1453)").unwrap());
        // A map with no picture has no layer to draw either.
        assert_eq!(
            s.eval::<i64>(
                "return #C_Map.GetMapArtLayers(1453) + #C_Map.GetMapArtLayerTextures(1453, 1)"
            )
            .unwrap(),
            0
        );
        assert_eq!(
            s.eval::<i64>("return #C_Map.GetMapArtLayerTextures(1429, 1)")
                .unwrap(),
            12
        );
    }

    #[test]
    fn positions_are_vectors_with_the_mixins_methods() {
        let s = seeded();
        assert_eq!(
            s.eval::<String>(
                r#"local c, w = C_Map.GetWorldPosFromMapPos(1429, CreateVector2D(0.5, 0.25))
                   local x, y = w:GetXY()
                   return c .. ":" .. type(w.Clone) .. ":" .. tostring(x == w.x and y == w.y)"#
            )
            .unwrap(),
            "0:function:true"
        );
        assert_eq!(
            s.eval::<String>(
                r#"local v = CreateVector2D(3, 4)
                   local c = v:Clone()
                   c:ScaleBy(2)
                   c:Subtract(CreateVector2D(1, 1))
                   local n = CreateVector2D(0, 5)
                   n:Normalize()
                   local rx, ry = Vector2D_RotateDirection(math.pi / 2, 1, 0)
                   return table.concat({
                       v:GetLength(), v:GetLengthSquared(), c.x, c.y, v:Dot(c), v:Cross(c),
                       n.x, n.y, tostring(v:IsEqualTo(CreateVector2D(3, 4))),
                       tostring(AreVector2DEqual(v, c)), tostring(AreVector2DEqual(nil, nil)),
                       tostring(CreateVector2D(0, 0):IsZero() and CreateVector2D().x == nil),
                       tostring(math.abs(rx) < 1e-9 and math.abs(ry - 1) < 1e-9),
                   }, " ")"#
            )
            .unwrap(),
            "5 25 5 7 43 1 0 1 true false true true true"
        );
        assert_eq!(
            s.eval::<String>(
                r#"local a = UiMapPoint.CreateFromCoordinates(12, 0.5, 0.6, 9)
                   local v = CreateVector2D(0.1, 0.2)
                   local b = UiMapPoint.CreateFromVector2D(12, v)
                   local c = UiMapPoint.CreateFromVector3D(12, { x = 1, y = 2, z = 3 })
                   return a.uiMapID .. " " .. a.position.x .. " " .. a.z .. " "
                       .. tostring(b.position == v) .. " " .. tostring(b.z) .. " "
                       .. c.position.y .. " " .. c.z"#
            )
            .unwrap(),
            "12 0.5 9 true nil 2 3"
        );
    }

    #[test]
    fn a_world_position_reads_back_onto_the_zone_it_falls_in() {
        let s = seeded();
        // The middle of Elwynn, out to yards and back.
        assert_eq!(
            s.eval::<String>(
                r#"local c, w = C_Map.GetWorldPosFromMapPos(1429, { x = 0.5, y = 0.25 })
                   local id, p = C_Map.GetMapPosFromWorldPos(c, w)
                   return id .. string.format(" %.3f %.3f", p:GetXY())"#
            )
            .unwrap(),
            "1429 0.500 0.250"
        );
        // Forced onto the continent it is a different fraction of a bigger map; forced onto a map
        // it is outside of, or asked on a continent that does not exist, it is nothing.
        assert!(s
            .eval::<bool>(
                r#"local c, w = C_Map.GetWorldPosFromMapPos(1429, { x = 0.5, y = 0.25 })
                   local id, p = C_Map.GetMapPosFromWorldPos(c, w, 1415)
                   local l, r, t, b = C_Map.GetMapRectOnMap(1429, 1415)
                   return id == 1415 and math.abs(p.x - (l + 0.5 * (r - l))) < 1e-4
                      and math.abs(p.y - (t + 0.25 * (b - t))) < 1e-4
                      and select('#', C_Map.GetMapPosFromWorldPos(c, { x = 90000, y = 0 })) == 0
                      and select('#', C_Map.GetMapPosFromWorldPos(c, { x = 0, y = 0 }, 1453)) == 0
                      and select('#', C_Map.GetMapPosFromWorldPos(7, w)) == 0
                      and select('#', C_Map.GetMapPosFromWorldPos(c, nil)) == 0"#
            )
            .unwrap());
    }

    #[test]
    fn the_waypoint_reads_back_what_was_set_and_says_when_it_changes() {
        let mut s = seeded();
        s.run(
            r#"WP_FIRES = 0
               local f = CreateFrame("Frame")
               f:RegisterEvent("USER_WAYPOINT_UPDATED")
               f:SetScript("OnEvent", function() WP_FIRES = WP_FIRES + 1 end)"#,
        )
        .unwrap();
        let fires = |s: &mut UiScript| {
            s.tick(0.01);
            s.eval::<i64>("return WP_FIRES").unwrap()
        };
        // Nothing to clear: no event.
        s.run("C_Map.ClearUserWaypoint()").unwrap();
        assert_eq!(fires(&mut s), 0);
        assert!(s
            .eval::<bool>(
                "return C_Map.SetUserWaypoint(UiMapPoint.CreateFromCoordinates(12, 0.5, 0.6, 31))"
            )
            .unwrap());
        assert_eq!(fires(&mut s), 1);
        assert_eq!(
            s.eval::<String>(
                r#"local p = C_Map.GetUserWaypoint()
                   local x, y = p.position:GetXY()
                   return p.uiMapID .. " " .. x .. " " .. y .. " " .. p.z .. " "
                       .. tostring(C_Map.HasUserWaypoint())"#
            )
            .unwrap(),
            "12 0.5 0.6 31 true"
        );
        assert_eq!(
            s.eval::<String>("return C_Map.GetUserWaypointHyperlink()")
                .unwrap(),
            "|cffffff00|Hworldmap:12:5000:6000|h[Map Pin Location]|h|r"
        );
        // A malformed point, the world sheet and an unknown map are all refused, and a refusal
        // neither moves the pin nor fires.
        assert!(s
            .eval::<bool>(
                r#"return C_Map.SetUserWaypoint() == false
                      and C_Map.SetUserWaypoint({ uiMapID = 12 }) == false
                      and C_Map.SetUserWaypoint({ uiMapID = 947, position = { x = 0, y = 0 } }) == false
                      and C_Map.SetUserWaypoint({ uiMapID = -13, position = { x = 0, y = 0 } }) == false
                      and C_Map.CanSetUserWaypointOnMap(947) == false
                      and C_Map.CanSetUserWaypointOnMap(1415) == true
                      and C_Map.GetUserWaypoint().uiMapID == 12"#
            )
            .unwrap());
        assert_eq!(fires(&mut s), 1);
        s.run("C_Map.ClearUserWaypoint()").unwrap();
        assert_eq!(fires(&mut s), 2);
        assert!(s
            .eval::<bool>(
                "return C_Map.GetUserWaypoint() == nil and C_Map.GetUserWaypointHyperlink() == nil \
                 and C_Map.HasUserWaypoint() == false \
                 and C_Map.GetUserWaypointPositionForMap(12) == nil"
            )
            .unwrap());
        assert!(s.take_errors().is_empty());
    }

    #[test]
    fn a_pin_on_a_zone_resolves_on_its_continent_and_not_on_a_neighbour() {
        let s = seeded();
        s.run("C_Map.SetUserWaypoint(UiMapPoint.CreateFromCoordinates(1429, 0.5, 0.75))")
            .unwrap();
        assert!(s
            .eval::<bool>(
                r#"local own = C_Map.GetUserWaypointPositionForMap(12)
                   local cont = C_Map.GetUserWaypointPositionForMap(1415)
                   local l, r, t, b = C_Map.GetMapRectOnMap(1429, 1415)
                   return own.x == 0.5 and own.y == 0.75
                      and math.abs(cont.x - (l + 0.5 * (r - l))) < 1e-4
                      and math.abs(cont.y - (t + 0.75 * (b - t))) < 1e-4
                      and type(cont.GetXY) == "function"
                      and C_Map.GetUserWaypointPositionForMap(947) ~= nil
                      and C_Map.GetUserWaypointPositionForMap(1453) == nil
                      and C_Map.GetUserWaypointPositionForMap(-13) == nil"#
            )
            .unwrap());
    }

    #[test]
    fn a_link_reads_back_from_a_whole_link_a_bare_payload_or_a_chat_line() {
        let s = seeded();
        for text in [
            "|cffffff00|Hworldmap:14:5000:6000|h[Map Pin Location]|h|r",
            "worldmap:14:5000:6000",
            "meet at |Hworldmap:14:5000:6000|h[here]|h ok",
        ] {
            assert_eq!(
                s.eval::<String>(&format!(
                    "local p = C_Map.GetUserWaypointFromHyperlink('{text}') \
                     return p.uiMapID .. ' ' .. p.position.x .. ' ' .. p.position.y"
                ))
                .unwrap(),
                "14 0.5 0.6",
                "{text}"
            );
        }
        assert_eq!(
            parse_worldmap_link("worldmap:-13:1:10000"),
            Some((-13, 0.0001, 1.0))
        );
        for text in [
            "'item:14:5000:6000'",
            "'worldmap:14:5000'",
            "'worldmap:a:1:2'",
            "nil",
            "5",
        ] {
            assert!(
                s.eval::<bool>(&format!(
                    "return C_Map.GetUserWaypointFromHyperlink({text}) == nil"
                ))
                .unwrap(),
                "{text}"
            );
        }
    }

    #[test]
    fn the_two_exploration_getters_split_one_zones_overlays_and_always_answer_an_array() {
        let mut s = seeded();
        // Bit 7 set: GOLDSHIRE is found, NORTHSHIRE (bit 40) is not.
        s.set_world_map_explored(vec![1 << 7, 0]);
        let names = |s: &UiScript, call: &str| {
            s.eval::<String>(&format!(
                "local out = {{}} for i, o in ipairs(C_MapExplorationInfo.{call}) do \
                 out[i] = o.textureName .. '/' .. #o.fileDataIDs .. '/' .. o.areaID end \
                 return table.concat(out, ',')"
            ))
            .unwrap()
        };
        // 300 px wide is two tiles.
        assert_eq!(names(&s, "GetExploredMapTextures(12)"), "GOLDSHIRE/2/87");
        assert_eq!(names(&s, "GetExploredMapTextures(1429)"), "GOLDSHIRE/2/87");
        assert_eq!(names(&s, "GetUnexploredMapTextures(12)"), "NORTHSHIRE/2/87");
        assert_eq!(
            s.eval::<String>(
                r#"local o = C_MapExplorationInfo.GetExploredMapTextures(12)[1]
                   return o.fileDataIDs[2] .. " " .. o.offsetX .. " " .. o.textureWidth .. " "
                       .. tostring(o.isShownByMouseOver) .. " " .. o.hitRectTop"#
            )
            .unwrap(),
            "Interface\\WorldMap\\Elwynn\\GOLDSHIRE2 10 300 false 1"
        );
        for arg in ["1453", "1415", "-13", "99999", "'x'", ""] {
            assert_eq!(
                s.eval::<i64>(&format!(
                    "return #C_MapExplorationInfo.GetExploredMapTextures({arg}) \
                     + #C_MapExplorationInfo.GetUnexploredMapTextures({arg})"
                ))
                .unwrap(),
                0,
                "{arg}"
            );
        }
    }
}
