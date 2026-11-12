//! The world-map data feed behind the stock `WorldMapFrame.xml` and benilla-ui's map verbs:
//!
//! - [`seed_world_map_catalog`], at world entry: the static catalog from `WorldMapArea`,
//!   `AreaTable`, `WorldMapContinent`, `Map` and the `.zmp` bitmaps, built as the reference's
//!   `0x4a5d00` builds it, with the instance maps no continent owns beside it.
//! - [`feed_world_map`], every frame: the player's selection (`0x4a6650`), the blips projected
//!   onto the displayed map, and the landmark list (`0x4a67a0`), rebuilt when its inputs change.
//! - [`dev_map_jump`]: Alt+click the map to go there.

use bevy::ecs::system::NonSendMut;
use bevy::prelude::*;

use benilla_assets::coords::bevy_to_wow;
use benilla_formats::{
    load_world_map_area_catalog, load_world_map_continent_catalog, load_world_map_overlay_catalog,
    load_zone_map, WorldMapArea,
};
use benilla_ui::script::{
    UiScript, WorldMapContinentView, WorldMapLandmarkView, WorldMapOverlayView, WorldMapZoneView,
};

use crate::net::{ObjectStore, SelfPlayer};
use crate::player::Player;
use crate::ui_script::UiInput;
use benilla_assets::MapCatalogRes;
use benilla_assets::{LockRecover, WorldAssets};
use benilla_world::map_proj::{self, WorldProj, ZoneRect};
use benilla_world::world_map::CurrentMap;

/// The app's copy of the pushed catalog's projection data (rects, world-sheet constants), in the
/// engine's order: the indices must agree.
#[derive(Resource)]
pub struct WorldMapUiData {
    continents: Vec<ContinentEntry>,
    /// The instance maps no continent owns, `0x4a5d00`'s third array in `WorldMapArea.dbc` file
    /// order, unsorted: what the `-2` direct-area selection resolves against.
    direct: Vec<DirectAreaEntry>,
}

pub(crate) struct ContinentEntry {
    map_id: u32,
    proj: Option<WorldProj>,
    rect: ZoneRect,
    zones: Vec<ZoneEntry>,
}

struct ZoneEntry {
    area_id: u32,
    rect: ZoneRect,
}

/// One instance map, selected directly rather than through a continent and zone; 1.12 ships
/// three, the battlegrounds.
struct DirectAreaEntry {
    /// The `WorldMapArea` row id, which the third selection cell `[0x845074]` holds (`0x4a6717`);
    /// never a list index.
    id: u32,
    /// Matched against the player's map by the resolver (`0x4a66f6`); the projection admits only a
    /// body on this map (`0x4a7437`).
    map_id: u32,
    /// The row's loc rect, which `0x4a7360`'s direct-area leg projects through as a zone's.
    rect: ZoneRect,
    /// What the engine is handed for this row (`GetMapInfo`'s art folder, the overlays).
    view: WorldMapZoneView,
}

/// The chunk the art trace runs, once per map change. Pure reads; `GetTexture` answers the path
/// the stock repaint set, and a texture created with no size of its own answers its own extent
/// through the host's size probe, which is why a scratch region measures the file rather than the
/// tile (the tile declares 256x256 in `WorldMapFrame.xml` and would answer that whatever the file
/// holds).
/// What `UiScript::world_map_selection` answers: `(continent, zone, direct map id)`. Named so the
/// memo fields below can carry it without clippy counting the parentheses.
type MapSelection = (u32, u32, Option<u32>);

/// Frames the art line waits after the selection changes before reading the tiles. The repaint
/// that fills them is Lua's, off a `WORLD_MAP_UPDATE` that is queued rather than called, so the
/// tiles are a frame or more behind the selection and a line printed on the change itself names
/// the map that just left.
const ART_TRACE_DELAY: u8 = 3;

const MAP_ART_TRACE: &str = r#"
local d = WorldMapDetailFrame
if not d then return "no WorldMapDetailFrame" end
local function num(v) return v and string.format("%.0f", v) or "?" end
local out = { string.format("detail %sx%s @(%s,%s) scale %.2f shown=%s",
    num(d:GetWidth()), num(d:GetHeight()), num(d:GetLeft()), num(d:GetTop()),
    d:GetEffectiveScale() or 1, tostring(d:IsShown())) }
-- What it is drawn into: a canvas zoom and a tile size both change the picture, and only the
-- two together say which one did.
local p = d:GetParent()
if p then
    out[#out + 1] = string.format("in %s %sx%s @(%s,%s) scale %.2f", p:GetName() or "<unnamed>",
        num(p:GetWidth()), num(p:GetHeight()), num(p:GetLeft()), num(p:GetTop()),
        p:GetEffectiveScale() or 1)
end
if WorldMapFrame then
    out[#out + 1] = string.format("frame %sx%s scale %.2f", num(WorldMapFrame:GetWidth()),
        num(WorldMapFrame:GetHeight()), WorldMapFrame:GetEffectiveScale() or 1)
end
-- One scratch texture, re-pointed per tile: with no size of its own it answers the file's extent.
if not BenillaMapTraceProbe then
    BenillaMapTraceProbe = UIParent:CreateTexture(nil, "BACKGROUND")
    BenillaMapTraceProbe:Hide()
end
local probe = BenillaMapTraceProbe
for i = 1, 12 do
    local t = _G["WorldMapDetailTile" .. i]
    if t then
        local path = t:GetTexture()
        local fw, fh = "?", "?"
        if path then
            probe:SetWidth(0) probe:SetHeight(0)
            probe:SetTexture(path)
            fw, fh = num(probe:GetWidth()), num(probe:GetHeight())
        end
        out[#out + 1] = string.format("%d %sx%s @(%s,%s) file %sx%s %s", i,
            num(t:GetWidth()), num(t:GetHeight()), num(t:GetLeft()), num(t:GetTop()),
            fw, fh, tostring(path))
    end
end
out[#out + 1] = "overlays " .. tostring(GetNumMapOverlays and GetNumMapOverlays() or "?")
return table.concat(out, " | ")
"#;

fn zone_rect(a: &WorldMapArea) -> ZoneRect {
    ZoneRect {
        left: a.loc_left,
        right: a.loc_right,
        top: a.loc_top,
        bottom: a.loc_bottom,
    }
}

/// One `WorldMapArea` row as the engine sees it. Zones, cities and instance maps are alike: one
/// `0x4a6cf0` lookup answers `GetMapInfo` for all three.
fn map_row_view(
    wma_id: u32,
    a: &WorldMapArea,
    name: String,
    areas: &benilla_formats::AreaTableCatalog,
    wmo: &benilla_formats::WorldMapOverlayCatalog,
) -> WorldMapZoneView {
    WorldMapZoneView {
        name,
        area_id: a.area_id,
        map_file: a.name.clone(),
        loc_rect: (a.loc_left, a.loc_right, a.loc_top, a.loc_bottom),
        // WorldMapOverlay rows by WMA id, each revealed by its covered areas' `exploreFlag` bits.
        overlays: wmo
            .for_area(wma_id)
            .iter()
            .map(|o| WorldMapOverlayView {
                texture: format!("Interface\\WorldMap\\{}\\{}", a.name, o.texture_name),
                texture_name: o.texture_name.clone(),
                // Slot 0 only, the same slot `area_name` below reads: this is "which sub-area is
                // this overlay", not "which areas reveal it" (that is `explore_bits`, all four).
                area_id: o.area_id[0],
                width: o.texture_width,
                height: o.texture_height,
                offset_x: o.offset_x,
                offset_y: o.offset_y,
                explore_bits: o
                    .area_id
                    .iter()
                    .filter(|&&aid| aid != 0)
                    .filter_map(|&aid| areas.get(aid).map(|r| r.explore_flag))
                    .collect(),
                hit_rect: (
                    o.hit_rect_top,
                    o.hit_rect_left,
                    o.hit_rect_bottom,
                    o.hit_rect_right,
                ),
                // The hover label is the first area slot's name (`0x4a7fa0` reads `+0x8` only);
                // with no row the overlay is hidden from the hover, not from the draw.
                area_name: areas.name(o.area_id[0]).map(str::to_string),
            })
            .collect(),
    }
}

/// The catalog off the patch chain, the pure half of [`seed_world_map_catalog`]; `None` when a
/// DBC fails to load, which disables the map window.
pub fn build_catalog(
    chain: &mut benilla_formats::Chain,
    areas: &benilla_formats::AreaTableCatalog,
    maps: &MapCatalogRes,
) -> Option<(Vec<WorldMapContinentView>, WorldMapUiData)> {
    let loaded = load_world_map_area_catalog(&mut *chain).and_then(|wma| {
        let wmc = load_world_map_continent_catalog(&mut *chain)?;
        let wmo = load_world_map_overlay_catalog(&mut *chain)?;
        Ok((wma, wmc, wmo))
    });
    let (wma, wmc, wmo) = match loaded {
        Ok(t) => t,
        Err(e) => {
            error!("world map: DBC load failed, map window disabled: {e:#}");
            return None;
        }
    };

    // Continents: the areaId 0 rows in WorldMapArea file order, the Lua continent index
    // (`0x4a5d00`'s walk).
    let cont_rows: Vec<(u32, &WorldMapArea)> = wma.iter().filter(|(_, a)| a.area_id == 0).collect();

    let mut entries = Vec::with_capacity(cont_rows.len());
    let mut views = Vec::with_capacity(cont_rows.len());
    for (_, cont) in cont_rows {
        // Zones: this continent's other rows, sorted case-insensitively by AreaTable name, the
        // Lua zone index (`0x4a6390`'s `SStrCmpI`).
        let mut zones: Vec<(u32, &WorldMapArea, String)> = wma
            .iter()
            .filter(|(_, a)| a.map_id == cont.map_id && a.area_id != 0)
            .map(|(id, a)| {
                let name = areas.name(a.area_id).unwrap_or(a.name.as_str()).to_string();
                (id, a, name)
            })
            .collect();
        zones.sort_by_key(|(_, _, name)| name.to_lowercase());

        let proj = wmc.get(cont.map_id).map(|c| WorldProj {
            offset_u: c.offset_x,
            offset_v: c.offset_y,
            scale: c.scale,
        });
        // The world-sheet rect, `0x4a5d00` over the WorldMapContinent tile bounds: the world-level
        // click box, disjoint per continent unlike the art rects.
        let world_rect = wmc
            .get(cont.map_id)
            .zip(proj)
            .map(|(c, p)| {
                map_proj::continent_sheet_rect(
                    (
                        c.left_boundary,
                        c.right_boundary,
                        c.top_boundary,
                        c.bottom_boundary,
                    ),
                    p,
                )
            })
            .unwrap_or((0.0, 0.0, 0.0, 0.0));
        let rect = zone_rect(cont);

        // The area bitmap as 1-based zone indices: the load-time remap `0x4a6070`, a one-hop
        // parent rollup, then the (mapId, areaId) match.
        let zone_grid: Vec<u16> = match load_zone_map(&mut *chain, &cont.name) {
            Ok(grid) => grid
                .iter()
                .map(|&raw| {
                    let mut area_id = raw;
                    if let Some(row) = areas.get(area_id) {
                        if row.zone_id != 0 {
                            area_id = row.zone_id; // one hop, not a full walk
                        }
                    }
                    zones
                        .iter()
                        .position(|(_, a, _)| a.area_id == area_id)
                        .map(|i| i as u16 + 1)
                        .unwrap_or(0)
                })
                .collect(),
            Err(e) => {
                // The client tolerates a missing bitmap: hover and click are inert.
                //
                // A row with no placement of its own is not a continent anyone can look at, and
                // the reference ships no bitmap for it either — `WorldMapArea` row 694 `World`
                // is the one on this realm, an all-zero `loc` rect, and `Interface\WorldMap\`
                // holds exactly `Azeroth.zmp`, `Kalimdor.zmp` and `Expansion01.zmp` across the
                // whole 112,523-file chain. So that miss is the data agreeing with itself, not a
                // gap, and warning about it every boot buries the misses that are real.
                let placed = cont.loc_left != cont.loc_right && cont.loc_top != cont.loc_bottom;
                if placed {
                    warn!("world map: no zone bitmap for {}: {e:#}", cont.name);
                } else {
                    debug!(
                        "world map: {} has no rectangle of its own and no zone bitmap, as the \
                         reference has none for it: hover and click there are inert",
                        cont.name
                    );
                }
                Vec::new()
            }
        };

        // Its art's own rect on the sheet, beside the click box above: see
        // `map_proj::continent_art_rect`.
        let world_art_rect = proj
            .map(|p| {
                map_proj::continent_art_rect(
                    benilla_world::map_proj::ZoneRect {
                        left: cont.loc_left,
                        right: cont.loc_right,
                        top: cont.loc_top,
                        bottom: cont.loc_bottom,
                    },
                    p,
                )
            })
            .unwrap_or(world_rect);
        views.push(WorldMapContinentView {
            // Map.dbc's localized name, never the art folder (`0x4a65a0`).
            name: maps
                .0
                .name(cont.map_id)
                .unwrap_or(cont.name.as_str())
                .to_string(),
            map_file: cont.name.clone(),
            map_id: cont.map_id,
            world_rect,
            world_art_rect,
            loc_rect: (cont.loc_left, cont.loc_right, cont.loc_top, cont.loc_bottom),
            zone_grid,
            zones: zones
                .iter()
                .map(|(wma_id, a, name)| map_row_view(*wma_id, a, name.clone(), areas, &wmo))
                .collect(),
        });
        entries.push(ContinentEntry {
            map_id: cont.map_id,
            proj,
            rect,
            zones: zones
                .iter()
                .map(|(_, a, _)| ZoneEntry {
                    area_id: a.area_id,
                    rect: zone_rect(a),
                })
                .collect(),
        });
    }

    // The instance maps: rows with `areaID != 0` on no continent's map, in file order, unsorted
    // (`0x4a5d00`'s passes `0x4a6130` and `0x4a61c9`); the `areaID` test is the reference's,
    // though inert on the shipped data (`0x4a6170`).
    let continent_maps: Vec<u32> = entries.iter().map(|c| c.map_id).collect();
    let direct: Vec<DirectAreaEntry> = wma
        .iter()
        .filter(|(_, a)| a.area_id != 0 && !continent_maps.contains(&a.map_id))
        .map(|(id, a)| DirectAreaEntry {
            id,
            map_id: a.map_id,
            rect: zone_rect(a),
            view: map_row_view(
                id,
                a,
                areas.name(a.area_id).unwrap_or(a.name.as_str()).to_string(),
                areas,
                &wmo,
            ),
        })
        .collect();

    Some((
        views,
        WorldMapUiData {
            continents: entries,
            direct,
        },
    ))
}

/// The built continent catalog, kept for the process: the walk cannot change, so a later login
/// re-seeds its VM from here. The instance maps ride [`WorldMapUiData`].
#[derive(Resource)]
pub(crate) struct WorldMapCatalog(pub(crate) Vec<WorldMapContinentView>);

/// Push the map catalog into the VM before any interface file runs, from
/// [`crate::ui_script::load_ingame_ui_on_world_entry`]: addons read `GetMapContinents` and
/// `GetMapZones` at file scope (Astrolabe builds its zone table there), and the reference holds
/// this DBC data from load.
impl WorldMapUiData {
    /// The orphan rows as the VM is handed them: `(WorldMapArea row id, view)` pairs, the shape
    /// [`benilla_ui::script::uimap::build_graph`] takes as its `direct_areas` argument.
    ///
    /// A method rather than a public field because the entry carries the projection data beside
    /// the view and only the view crosses into the VM; `seed_world_map_catalog` below is the
    /// in-crate caller, so the push and any outside caller cannot build a different list.
    pub fn direct_area_views(&self) -> Vec<(u32, WorldMapZoneView)> {
        self.direct.iter().map(|d| (d.id, d.view.clone())).collect()
    }

    /// The zone a world point falls in on `map_id`, as `(AreaTable id, mapX, mapY)` with the two
    /// fractions in **percent** — the shape ClassicAPI's `C_Map.GetAreaTriggerInfo` answers and
    /// pfQuest feeds straight into `pfMap:AddNode` (`database.lua:805-806`), whose coordinates are
    /// 0-100.
    ///
    /// Containment is [`map_proj::zone_uv`]'s own verdict rather than a fresh rect compare, so a
    /// point lands in the same zone the map window's hover would name it in — including its one
    /// quirk, that a point exactly on the east or south edge reads as outside (the law's `1 − …`
    /// hits 0 there, and the function reports `(0, 0)` for anything off the rect). The first
    /// matching zone wins; 1.12's zone rects do not overlap within a continent.
    pub(crate) fn zone_at(&self, map_id: u32, wx: f32, wy: f32) -> Option<(u32, f32, f32)> {
        let cont = self.continents.iter().find(|c| c.map_id == map_id)?;
        cont.zones.iter().find_map(|z| {
            let (u, v) = map_proj::zone_uv(z.rect, wx, wy);
            // `(0, 0)` is this law's "not on this map", which is why it cannot be a hit.
            ((u, v) != (0.0, 0.0)).then_some((z.area_id, u * 100.0, v * 100.0))
        })
    }
}

pub(crate) fn seed_world_map_catalog(world: &mut World, script: &mut UiScript) {
    if !world.contains_resource::<WorldMapCatalog>() {
        let Some((views, data)) = build_catalog_from_world(world) else {
            return;
        };
        info!(
            "world map: catalog — {} continents, {} zones, {} instance maps",
            views.len(),
            views.iter().map(|c| c.zones.len()).sum::<usize>(),
            data.direct.len()
        );
        world.insert_resource(data);
        world.insert_resource(WorldMapCatalog(views));
    }
    let Some(catalog) = world.get_resource::<WorldMapCatalog>() else {
        return;
    };
    script.set_world_map_catalog(catalog.0.clone());
    // The instance maps, at the same edge: the reference fills both containers in one walk.
    if let Some(data) = world.get_resource::<WorldMapUiData>() {
        script.set_world_map_direct_areas(data.direct_area_views());
    }
}

/// The whole `AreaTable.dbc` name column into the VM, for ClassicAPI's `C_Map.GetAreas`
/// (`benilla-ui`'s `compat/classic_api/map.rs`).
///
/// **Separate from [`seed_world_map_catalog`] above, though both read `AreaTableRes`**, because
/// they fail apart: that one returns early when `WorldMapArea`/`WorldMapOverlay`/`Map` will not
/// read (the map window is disabled), and a readable `AreaTable` is still a complete answer for
/// the names. Nothing in the map window reads this, so a push costs no repaint.
///
/// Every row, including the ~1,400 with no `WorldMapArea` map: pfQuest's quest-node labels index
/// it by *sub*zone id (`database.lua:1147`) and its subzone index walks the keys as the ids to ask
/// for overlays (`database.lua:1104`). Its own extractor built the shipped table this replaces the
/// same way, `SELECT * FROM AreaTable ORDER BY id ASC` (`toolbox/extractor.lua:2084-2104`).
///
/// Seeded at VM build, not from a system, for the reason `seed_class_info` gives: pfQuest reads it
/// at **file scope** (`pfDatabase.Reload`, `database.lua:265-290`) and caches the answer in an
/// upvalue for the session, so a push one frame later is a push too late.
pub(crate) fn seed_area_names(world: &World, script: &mut UiScript) {
    let Some(areas) = world.get_resource::<crate::area::AreaTableRes>() else {
        return;
    };
    script.set_area_names(
        areas
            .0
            .names()
            .map(|(id, name)| (id, name.to_owned()))
            .collect(),
    );
}

/// [`build_catalog`] over the app's `Startup` resources; only a bare test world gets `None`.
fn build_catalog_from_world(world: &World) -> Option<(Vec<WorldMapContinentView>, WorldMapUiData)> {
    let assets = world.get_resource::<WorldAssets>()?;
    let maps = world.get_resource::<MapCatalogRes>()?;
    let areas = world.get_resource::<crate::area::AreaTableRes>()?;
    let mut chain = assets.chain.lock_recover();
    build_catalog(&mut chain, &areas.0, maps)
}

/// The displayed level the landmark gates branch on, from the selection cells `[0x84506c]`,
/// `[0x845070]` and `[0x845074]`. An instance map is `Zone`: both gates treat it as zone level
/// (`0x4a79de`; `0x4a8856`/`0x4a885f` fall through to `0x4a8868`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum MapLevel {
    /// Both continents on one sheet (the reference's `continent == -1`).
    World,
    /// One continent, no zone selected (`continent >= 0, zone == -1`).
    Continent,
    /// One zone (`continent >= 0, zone >= 0`), or an instance map (`continent == -2`).
    Zone,
}

impl MapLevel {
    /// From the engine's selection, the 1-based `(continent, zone)` with 0 for whole plus the
    /// direct area, which is read first because it shares the world sheet's `(0, 0)`.
    fn of((continent, zone, direct): (u32, u32, Option<u32>)) -> Self {
        match (continent, zone, direct) {
            (_, _, Some(_)) => Self::Zone,
            (0, _, None) => Self::World,
            (_, 0, None) => Self::Continent,
            _ => Self::Zone,
        }
    }
}

/// The inputs the landmark list is a pure function of. `0x4a67a0` rebuilds only on these: a
/// selection change, a world-state push (`0x48fa0d`), a `PLAYER_EXPLORED_ZONES` change
/// (`0x4a6477`, an UpdateFields callback on byte `0xe6c`) and the gossip marker's set and clear.
#[derive(PartialEq, Eq)]
struct LandmarkKey {
    /// All three selection cells, the direct area's included.
    selection: (u32, u32, Option<u32>),
    map: u32,
    states: u64,
    explored: Vec<u32>,
    /// The guard-directions marker `(continent, pos, icon)`, the position as raw `f32` bits: it is
    /// copied from the packet, so a bit compare is exact.
    marker: Option<(u32, [u32; 3], u32)>,
}

impl LandmarkKey {
    fn matches(
        &self,
        selection: (u32, u32, Option<u32>),
        map: u32,
        states: u64,
        explored: &[u32],
        marker: Option<(u32, [u32; 3], u32)>,
    ) -> bool {
        self.selection == selection
            && self.map == map
            && self.states == states
            && self.marker == marker
            && self.explored == explored
    }
}

/// The builder's near-zero skip (`0x4a6868`/`0x4a687a`, epsilon `2.384e-7`): a UV of 0 on both
/// axes is off the displayed map, which is how POIs are filtered by continent; a POI on a rect's
/// edge has one non-zero axis and stays.
fn is_degenerate(uv: (f32, f32)) -> bool {
    const EPS: f32 = 2.384e-7;
    uv.0.abs() < EPS && uv.1.abs() < EPS
}

/// `0x4a67a0`'s AreaPOI gates, in the reference's order:
///
/// 1. Level flag (`0x4a79b0`): `0x04` at zone level, `0x08` at continent, and both `0x10` and
///    `0x08` at world level, since the chain falls through rather than switching.
/// 2. Exploration (`0x4a6890`-`0x4a68f3`): a signed `AreaID > 0` (`-1` is continent-wide) whose
///    `AreaTable` row has `ExplorationLevel >= 0` must be discovered.
/// 3. World state (`0x4a6903`): a row with a `WorldStateID` shows only while that state is
///    non-zero; the Eastern Plaguelands towers are one row per tower, owner and state.
///
/// The loop reads no `ContinentID`, `Importance`, `FactionID` or `Icon`.
fn landmark_gates_pass(
    poi: &benilla_formats::AreaPoi,
    level: MapLevel,
    areas: &benilla_formats::AreaTableCatalog,
    explored: &[u32],
    world_states: &crate::world_state::WorldStates,
) -> bool {
    let level_ok = match level {
        MapLevel::Zone => poi.flags & 0x04 != 0,
        MapLevel::Continent => poi.flags & 0x08 != 0,
        MapLevel::World => poi.flags & 0x10 != 0 && poi.flags & 0x08 != 0,
    };
    if !level_ok {
        return false;
    }
    // A row the table does not carry passes: the bounds check on `[0xc0e048]`/`[0xc0e04c]`
    // guards the read, not the landmark.
    if poi.area_id as i32 > 0 {
        if let Some(area) = areas.get(poi.area_id) {
            if area.exploration_level >= 0 && !explored_bit(explored, area.explore_flag) {
                return false;
            }
        }
    }
    poi.world_state_id == 0 || world_states.get(poi.world_state_id) != 0
}

/// `PLAYER_EXPLORED_ZONES` bit `bit`, which `0x4a9a40` reads bytewise; the little-endian dword
/// slots hold the same bits.
fn explored_bit(explored: &[u32], bit: u32) -> bool {
    let (slot, within) = (bit as usize / 32, bit % 32);
    explored.get(slot).is_some_and(|w| w & (1 << within) != 0)
}

/// `GetMapLandmarkInfo`'s `textureIndex` (`0x4a8848`-`0x4a8877`): the row's `Icon`, but cell 15
/// at zone level for a row without `Flags & 0x80`, which the shipped data sets on exactly the
/// world-state rows.
fn landmark_texture_index(poi: &benilla_formats::AreaPoi, level: MapLevel) -> u32 {
    /// The generic zone-level POI cell of `Interface\Minimap\POIIcons`.
    const ZONE_SUBSTITUTE: u32 = 15;
    match poi.flags & 0x80 != 0 || level != MapLevel::Zone {
        true => poi.icon,
        false => ZONE_SUBSTITUTE,
    }
}

/// Which map the player's position selects (`0x4a6650`), in the Lua-visible encoding; at most one
/// leg is set, since the instance-map loop runs only on a continent miss (`0x4a66c3`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
struct PlayerSelection {
    /// The 1-based `(continent, zone)`, zone 0 for the continent map: `SetMap(continent, -1)`,
    /// which `GetCurrentMapZone` (`0x4a7f00`) reads back as 0.
    zone: Option<(u32, u32)>,
    /// The `WorldMapArea` row id of the instance map the player is on.
    direct: Option<u32>,
}

/// `SetMapToCurrentZone`'s resolver `0x4a6650` (`0x4a7e20`), which the engine's world-enter sync
/// `0x4947ac` also calls: the continent carrying the player's map, then its zone, where a zone
/// miss leaves the continent map; only on a continent miss, the first instance map on the
/// player's map (`SetMap(-2, id)`, `0x4a6717`); else the world view.
fn resolve_player_selection(
    data: &WorldMapUiData,
    map_id: u32,
    top_zone: Option<u32>,
) -> PlayerSelection {
    if let Some(ci) = data.continents.iter().position(|c| c.map_id == map_id) {
        let zone = top_zone
            .and_then(|top| {
                data.continents[ci]
                    .zones
                    .iter()
                    .position(|z| z.area_id == top)
            })
            .map_or(0, |zi| zi as u32 + 1);
        return PlayerSelection {
            zone: Some((ci as u32 + 1, zone)),
            direct: None,
        };
    }
    PlayerSelection {
        zone: None,
        direct: data
            .direct
            .iter()
            .find(|d| d.map_id == map_id)
            .map(|d| d.id),
    }
}

/// The engine's world-enter sync, `0x494780`'s `old == 0` leg into `0x4a6650`, which fires once
/// per session: it waits for a known zone (`0x67e510` bails on 0), then applies whatever the
/// resolver answers, its failure legs' world view (`0x4a667e`/`0x4a670b`) and an instance map
/// included.
fn world_enter_selection(
    synced: bool,
    top_zone: Option<u32>,
    player: PlayerSelection,
) -> Option<PlayerSelection> {
    (!synced && top_zone.is_some()).then_some(player)
}

impl WorldMapUiData {
    /// Every zone whose `WorldMapArea` rect contains a world point on `map_id`, and the point's
    /// UV inside each — the candidates for "which zone map would draw this, and where on it",
    /// most central first.
    ///
    /// Containment is [`map_proj::zone_uv`]'s own verdict rather than a fresh rect compare, so a
    /// point this says is in a zone is a point the map window would place inside that zone's art:
    /// that function zeroes both axes for anything off the rect, which is the same `(0, 0)` the
    /// reference's `GetPlayerMapPosition` reports as "not on this map". Its edge cases come along
    /// too — a point exactly on the rect's east or south edge projects to 0 and so reads as
    /// off-map — and those are the right ones to inherit, because the alternative is calling a
    /// point part of a zone the map itself would not draw it in.
    ///
    /// **Ordered by how far inside its rect the point sits**, `min(u, 1-u, v, 1-v)` descending,
    /// because these are axis-aligned boxes around irregular zones and neighbours overlap heavily
    /// at their corners: the *smallest* containing box is routinely the wrong answer (measured on
    /// `TaxiNodes.dbc`, it filed Crossroads under Mulgore, at 90%/5% of Mulgore's box). Centrality
    /// also gets the nesting case right, where a city sits wholly inside its parent zone's box but
    /// is central in its own.
    ///
    /// It is a *list* because centrality is good and not perfect — two of this install's ~70 taxi
    /// nodes lose to a neighbour by about one percent of inset — so a caller holding another
    /// source for the same question can take the candidate that source names instead of the head.
    /// `ui_taxi::map_nodes` does exactly that with the zone name `TaxiNodes.dbc` carries. 1.12 has
    /// no verb that asks this question, so none of this is reference behaviour; it is ours.
    pub(crate) fn zones_at(&self, map_id: u32, wx: f32, wy: f32) -> Vec<(u32, (f32, f32))> {
        // How far inside the rect the point is, 0 at an edge and 0.5 dead centre.
        let inset = |(u, v): (f32, f32)| (u.min(1.0 - u)).min(v.min(1.0 - v));
        // The instance maps as well as the continents' zone lists, because a point can be on one
        // and on no continent at all: the three battlegrounds are their own maps, and a caller
        // asking "which zone map draws this" wants Alterac Valley for a point inside it — the
        // reference's own projector takes the same two legs (`0x4a73e0` beside `0x4a7360`).
        let mut hits: Vec<(u32, (f32, f32))> = self
            .continents
            .iter()
            .filter(|cont| cont.map_id == map_id)
            .flat_map(|cont| cont.zones.iter())
            .map(|zone| (zone.area_id, zone.rect))
            .chain(
                self.direct
                    .iter()
                    .filter(|d| d.map_id == map_id)
                    .map(|d| (d.view.area_id, d.rect)),
            )
            .filter_map(|(area_id, rect)| {
                let uv = map_proj::zone_uv(rect, wx, wy);
                (uv != (0.0, 0.0)).then_some((area_id, uv))
            })
            .collect();
        hits.sort_by(|a, b| inset(b.1).total_cmp(&inset(a.1)));
        hits
    }
}

/// A position's UV on the displayed map (`0x4a7360`), `None` off it, which Lua sees as the
/// `(0, 0)` hide: the world sheet projects through the position's own continent constants, a
/// continent or zone through its rect, an instance map through its row's rect (`0x4a73e0`). The
/// last two require the position's own map (`0x4a7437`; `0x4a7870` passes the unit's).
pub(crate) fn project_on_displayed(
    data: &WorldMapUiData,
    selection: (u32, u32, Option<u32>),
    pos_map: u32,
    px: f32,
    py: f32,
) -> Option<(f32, f32)> {
    match selection {
        // The direct cell first: it shares the `(0, 0)` pair with the world sheet.
        (_, _, Some(id)) => data
            .direct
            .iter()
            .find(|d| d.id == id && d.map_id == pos_map)
            .map(|d| map_proj::zone_uv(d.rect, px, py)),
        (0, _, None) => data
            .continents
            .iter()
            .find(|cont| cont.map_id == pos_map)
            .and_then(|cont| cont.proj)
            .map(|p| map_proj::world_uv(p, px, py)),
        (c, z, None) => data
            .continents
            .get(c as usize - 1)
            .filter(|cont| cont.map_id == pos_map)
            .and_then(|cont| match z {
                0 => Some(cont.rect),
                z => cont.zones.get(z as usize - 1).map(|zone| zone.rect),
            })
            .map(|rect| map_proj::zone_uv(rect, px, py)),
    }
}

/// [`feed_world_map`]'s memos under one [`crate::ui_script::VmMemo`], so a new VM resets them all.
#[derive(Default)]
struct FeedMemos {
    explored: Option<Vec<u32>>,
    landmarks: Option<LandmarkKey>,
    /// The world-enter sync has run: the reference's `old == 0` gate.
    map_synced: bool,
    /// The last `(map, leaf area, top zone, resolved pair, selected pair)` logged, so the zone
    /// line prints on change rather than every frame — the selection is in the key because a
    /// selection that stops following the player is the thing the line exists to show.
    zone_logged: Option<(u32, u32, u32, u32, u32, u32, u32)>,
    /// The map selection the art line last reported, so it prints once per map
    /// rather than once per frame.
    art_logged: Option<MapSelection>,
    /// A selection whose art line is waiting out [`ART_TRACE_DELAY`] frames, and how many are
    /// left: the repaint that puts the new map's tiles up is Lua's own, off a queued
    /// `WORLD_MAP_UPDATE`, so a line printed in the frame the selection changed reads the
    /// *previous* map's tiles. That is how a reading of "the map shows Dun Morogh and the tiles
    /// are Azeroth's" got into a log with nothing wrong behind it.
    art_pending: Option<(MapSelection, u8)>,
    /// The resolved pair last seen, so the watchdog in [`feed_world_map`] can tell the player
    /// moving to a new zone from the map being browsed away from the player's.
    last_resolved: Option<MapSelection>,
    /// An episode of the selection not following the player, and when it started. `None` whenever
    /// the map is on the player's zone, and whenever it is merely being browsed off it.
    selection_lag: Option<SelectionLag>,
}

/// One episode of the world-map selection failing to follow the player into a new zone.
#[derive(Clone, Debug, PartialEq, Copy)]
struct SelectionLag {
    since: f32,
    warned: bool,
    /// `SetMapToCurrentZone` calls counted when the episode began, so the report can say whether
    /// the UI even asked to follow. See [`benilla_ui::script::UiScript::world_map_resolver_calls`].
    asked: u32,
}

/// What one frame of the watchdog has to say. `None` from [`SelectionLag::step`] is the quiet
/// case, which is nearly every frame.
#[derive(Debug, PartialEq, Clone, Copy)]
enum LagReport {
    /// The map is still not on the player's zone this long after the player entered it, and the
    /// grace has passed. Printed once per episode. `asks` is how many times Lua called
    /// `SetMapToCurrentZone` in that window, which forks the cause: none means the event the
    /// addon answers never reached it, and some means the verb is landing on a zone the feed had
    /// not published yet.
    Stuck { age: f32, asks: u32 },
    /// The map caught up this long after the change, having already been reported stuck.
    Followed(f32),
}

impl SelectionLag {
    /// One frame of the watchdog: `moved` is "the player's resolved zone changed this frame",
    /// `follows` is "the map is on that zone", `asks` is the running count of Lua's
    /// `SetMapToCurrentZone` calls. Returns the episode to carry into the next frame and the line
    /// to print, so the rule can be read and tested without the feed's two dozen arguments
    /// around it.
    ///
    /// The rule is narrower than "the pairs disagree", which is a thing that happens constantly
    /// and mostly correctly:
    /// - For a frame or two after every border crossing, because this feed publishes the new zone
    ///   and the `ZONE_CHANGED*` an addon answers by reselecting fires after it (`crate::area`).
    ///   The grace covers that.
    /// - For as long as the world map is open on another zone, which is what browsing *is*. An
    ///   episode therefore only ever starts on a frame where the player moved; a selection that
    ///   wanders under a standing player is never one.
    fn step(
        prev: Option<Self>,
        moved: bool,
        follows: bool,
        now: f32,
        asks: u32,
    ) -> (Option<Self>, Option<LagReport>) {
        if follows {
            let report = prev
                .filter(|lag| lag.warned)
                .map(|lag| LagReport::Followed(now - lag.since));
            return (None, report);
        }
        if moved {
            return (
                Some(Self {
                    since: now,
                    warned: false,
                    asked: asks,
                }),
                None,
            );
        }
        match prev {
            Some(lag) if !lag.warned && now - lag.since > SELECTION_LAG_GRACE => (
                Some(Self {
                    warned: true,
                    ..lag
                }),
                Some(LagReport::Stuck {
                    age: now - lag.since,
                    asks: asks.saturating_sub(lag.asked),
                }),
            ),
            // Either no episode is running (the map is simply being browsed) or this one has had
            // its one line.
            other => (other, None),
        }
    }
}

#[cfg(test)]
mod selection_lag_tests {
    use super::{LagReport, SelectionLag};

    /// Walk the watchdog over a `(moved, follows, now, asks)` frame sequence, collecting what it
    /// said.
    fn run(frames: &[(bool, bool, f32, u32)]) -> Vec<LagReport> {
        let mut state = None;
        let mut said = Vec::new();
        for &(moved, follows, now, asks) in frames {
            let (next, report) = SelectionLag::step(state, moved, follows, now, asks);
            state = next;
            said.extend(report);
        }
        said
    }

    /// The ordinary crossing: the feed publishes the new zone, the addon reselects a frame later.
    /// Nobody needs to hear about it.
    #[test]
    fn a_reselect_inside_the_grace_says_nothing() {
        assert_eq!(
            run(&[
                (true, false, 10.0, 7),
                (false, false, 10.02, 7),
                (false, true, 10.04, 8),
            ]),
            Vec::new()
        );
    }

    /// The defect, in the shape where the event never reached the addon: the player is in a new
    /// zone, nothing ever calls the verb. One line, not one per frame, and then the catch-up when
    /// something finally does reselect (opening the map).
    #[test]
    fn a_selection_that_is_never_asked_to_follow_reports_no_asks() {
        let said = run(&[
            (true, false, 10.0, 7),
            (false, false, 10.5, 7),
            (false, false, 11.5, 7),
            (false, false, 12.5, 7),
            (false, false, 30.0, 7),
            (false, true, 40.0, 8),
        ]);
        assert_eq!(
            said,
            vec![
                LagReport::Stuck { age: 1.5, asks: 0 },
                LagReport::Followed(30.0)
            ],
            "one stuck line at the first frame past the grace, then the catch-up"
        );
    }

    /// The same defect in the other shape, which has a different fix: the verb *was* called and
    /// the map still is not on the player's zone, so what it read was stale.
    #[test]
    fn a_verb_that_was_called_and_landed_wrong_reports_its_asks() {
        assert_eq!(
            run(&[
                (true, false, 10.0, 7),
                (false, false, 10.1, 8),
                (false, false, 11.5, 9),
            ]),
            vec![LagReport::Stuck { age: 1.5, asks: 2 }],
            "two asks since the crossing, and the map still is not on the zone"
        );
    }

    /// Browsing the open world map holds the selection off the player's zone for minutes at a
    /// time, by design. It must never produce a line, or the one line that matters is unreadable.
    #[test]
    fn browsing_the_map_under_a_standing_player_is_never_an_episode() {
        let frames: Vec<_> = (0..600)
            .map(|i| (false, false, 10.0 + i as f32 * 0.5, 7))
            .collect();
        assert_eq!(run(&frames), Vec::new());
    }

    /// Crossing a second border while the first episode is still open restarts the clock: the age
    /// in the line has to be the age of *this* zone's wait, not of a stale one.
    #[test]
    fn a_second_crossing_restarts_the_clock() {
        assert_eq!(
            run(&[
                (true, false, 10.0, 7),
                (false, false, 10.9, 7),
                (true, false, 11.0, 7),
                (false, false, 11.5, 7),
                (false, false, 12.5, 7),
            ]),
            vec![LagReport::Stuck { age: 1.5, asks: 0 }],
            "measured from the second crossing, not the first"
        );
    }
}

const SELECTION_LAG_GRACE: f32 = 1.0;

/// What a world-map `(continent, zone)` pair names, for a log line: the continent sheet itself at
/// zone 0, the selected zone's area name below that, an instance-map row when the pair is empty
/// but a direct area is selected (the battlegrounds), else the world view.
fn map_label(
    data: &WorldMapUiData,
    areas: &benilla_formats::AreaTableCatalog,
    c: u32,
    z: u32,
    direct: Option<u32>,
) -> String {
    data.continents
        .get(c.wrapping_sub(1) as usize)
        .and_then(|cont| {
            if z == 0 {
                Some(format!("the continent map of map {}", cont.map_id))
            } else {
                cont.zones
                    .get(z.wrapping_sub(1) as usize)
                    .map(|zone| areas.name(zone.area_id).unwrap_or("?").to_string())
            }
        })
        .or_else(|| direct.map(|id| format!("instance map row {id}")))
        .unwrap_or_else(|| "the world view".to_string())
}

/// The `AreaPOI.dbc` half of the landmark list (`0x4a6819`'s walk), in file order: every row the
/// gates admit, projected onto the displayed map, the degenerate projection dropped. The
/// guard-directions marker is appended by the caller, after this.
fn build_landmarks(
    pois: Option<&benilla_formats::AreaPoiCatalog>,
    level: MapLevel,
    areas: &benilla_formats::AreaTableCatalog,
    explored: &[u32],
    world_states: &crate::world_state::WorldStates,
    project: impl Fn(u32, f32, f32) -> Option<(f32, f32)>,
) -> Vec<WorldMapLandmarkView> {
    let Some(pois) = pois else {
        return Vec::new();
    };
    let mut landmarks = Vec::new();
    for (_, poi) in pois.rows() {
        if !landmark_gates_pass(poi, level, areas, explored, world_states) {
            continue;
        }
        let Some(uv) = project(poi.continent_id, poi.pos[0], poi.pos[1]) else {
            continue;
        };
        if is_degenerate(uv) {
            continue;
        }
        landmarks.push(WorldMapLandmarkView {
            name: poi.name.clone(),
            description: poi.description.clone(),
            texture_index: landmark_texture_index(poi, level),
            uv,
        });
    }
    landmarks
}

fn feed_world_map(
    script: Option<NonSendMut<UiScript>>,
    data: Option<Res<WorldMapUiData>>,
    player: Res<Player>,
    map: Option<Res<CurrentMap>>,
    world: benilla_world::world_point::WorldPoint,
    self_q: Query<&ObjectStore, With<SelfPlayer>>,
    areas: Option<Res<crate::area::AreaTableRes>>,
    death_net: Res<crate::death::DeathNet>,
    poi_marker: Res<crate::poi_marker::PoiMarker>,
    group: Res<crate::ui_party::GroupState>,
    guids: Res<crate::net::GuidIndex>,
    unit_pos: Query<&GlobalTransform, With<crate::net::NetEntity>>,
    pois: Option<Res<crate::area_poi::AreaPoiRes>>,
    world_states: Res<crate::world_state::WorldStates>,
    time: Res<Time>,
    mut memo: Local<crate::ui_script::VmMemo<FeedMemos>>,
) {
    let (Some(mut script), Some(data), Some(map), Some(areas)) = (script, data, map, areas) else {
        return;
    };
    // PLAYER_EXPLORED_ZONES, pushed on change; the setter queues WORLD_MAP_UPDATE for newly
    // explored art.
    let explored: Vec<u32> = self_q
        .iter()
        .next()
        .map(|store| {
            (0..benilla_protocol::messages::PLAYER_EXPLORED_ZONES_SLOTS)
                .map(|i| store.0.player_explored_zone_slot(i))
                .collect()
        })
        .unwrap_or_default();
    {
        let memo = memo.get(&script);
        if !explored.is_empty() && memo.explored.as_ref() != Some(&explored) {
            // The first push is the login sync, not a discovery.
            let discovered = memo.explored.is_some();
            memo.explored = Some(explored.clone());
            script.set_world_map_explored(explored.clone());
            if discovered {
                script.fire_event("MAP_EXPLORATION_UPDATED", Vec::new());
            }
        }
    }
    let wow = bevy_to_wow(player.pos);
    let (wx, wy) = (wow[0], wow[1]);

    // CurrentArea is the MCNK leaf; its top zone is the zone-level area the reference matches.
    let top_zone = world.area().and_then(|aid| areas.0.top_zone(aid));
    let player_sel = resolve_player_selection(&data, map.0, top_zone);

    // One line per change, because the whole chain is otherwise invisible: the leaf id comes off
    // the terrain chunk under the player, the zone is its one-hop rollup, the *resolved* pair is
    // where `SetMapToCurrentZone` would land, and the *selected* pair is where the map actually
    // is. A player reporting "the map said I was somewhere else" can only be answered from those
    // numbers at that moment — on a server with custom zones, any of them can be the wrong one.
    //
    // The last two are printed separately because they are not the same fact, and conflating them
    // cost a whole diagnosis: this line used to read "world map shows" while printing the
    // *resolved* pair, so a selection sitting a zone behind — which is what leaves every
    // map-derived overlay stale, `GetPlayerMapPosition` included, since that projects onto the
    // **displayed** map — looked from the log exactly like a selection that had followed.
    let leaf = world.area().unwrap_or(0);
    let (ci, zi) = player_sel.zone.unwrap_or((0, 0));
    {
        let (sc, sz, sdirect) = script.world_map_selection();
        let key = (map.0, leaf, top_zone.unwrap_or(0), ci, zi, sc, sz);
        let memo = memo.get(&script);
        if memo.zone_logged != Some(key) {
            memo.zone_logged = Some(key);
            let name = |id: u32| areas.0.name(id).unwrap_or("?").to_string();
            let resolved = map_label(&data, &areas.0, ci, zi, player_sel.direct);
            let selected = map_label(&data, &areas.0, sc, sz, sdirect);
            // Not a verdict. The two pairs disagree for a frame or two every time the player
            // crosses a border, because this feed publishes the new zone and the `ZONE_CHANGED*`
            // an addon answers by reselecting fires after it (`crate::area`). Whether a
            // disagreement lasted long enough to be the defect is the watchdog's line, below.
            let follows = if (ci, zi, player_sel.direct) == (sc, sz, sdirect) {
                ""
            } else {
                " \u{2190} the map is not on the player's zone"
            };
            info!(
                "zone: map {} \u{b7} chunk area {leaf} \"{}\" \u{b7} zone {} \"{}\" \u{b7} resolves to \"{resolved}\" (continent {ci}, zone {zi}) \u{b7} map shows \"{selected}\" (continent {sc}, zone {sz}){follows}",
                map.0,
                name(leaf),
                top_zone.unwrap_or(0),
                name(top_zone.unwrap_or(0)),
            );
        }
    }

    // What the map's base art actually is, once per map change. A player's report about how the
    // map *looks* cannot be answered from this side — the offline harness seats no renderer and
    // the capture harness seats no UI — and every number that decides the picture is readable
    // from the VM, so this prints them rather than guessing from a screenshot: the detail frame's
    // rect and effective scale, the frame it is drawn into, then per tile its rect, the texture
    // path it holds and the decoded size of that file. A tile whose rect is not 256x256 at a 256
    // pitch, or whose file is not the size the layout assumes, names the fault outright. It was
    // behind `WOW_MAP_TRACE` and that cost a round trip: a play report about the map arrives
    // without it, and the next one cannot be asked for until the player plays again.
    //
    // (The claim above that "the capture harness seats no UI" is no longer true of either half:
    // `WOW_CAPTURE=ui-worldmap` seats the map, and `WOW_CAPTURE_ADDONS=1` beside it puts the
    // player's own map addon in front of the real renderer — see `capture::fixtures`. This line
    // still earns its place, because neither harness is what a player is running.)
    {
        let key = script.world_map_selection();
        let memo = memo.get(&script);
        if memo.art_logged != Some(key) && memo.art_pending.is_none_or(|(k, _)| k != key) {
            memo.art_pending = Some((key, ART_TRACE_DELAY));
        }
        let due = match memo.art_pending {
            Some((k, 0)) if k == key => true,
            Some((k, n)) if k == key => {
                memo.art_pending = Some((k, n - 1));
                false
            }
            // The selection moved again while the wait ran: start it over for the new one.
            _ => false,
        };
        if due {
            memo.art_pending = None;
            memo.art_logged = Some(key);
            match script.eval::<String>(MAP_ART_TRACE) {
                Ok(line) => info!("world map art: {line}"),
                Err(e) => warn!("world map art: trace failed: {e}"),
            }
        }
    }

    // First world enter: the zone updater `0x494780` (`crate::area`), finding the cached zone id
    // 0, selects the player's zone itself through `0x4a6650` and the setter `0x4a67a0` before any
    // Lua asks. Once per VM, each login being a first enter.
    {
        let memo = memo.get(&script);
        if let Some(sel) = world_enter_selection(memo.map_synced, top_zone, player_sel) {
            memo.map_synced = true;
            let (c, z) = sel.zone.unwrap_or((0, 0));
            script.sync_world_map_to_player_zone(c, z, sel.direct);
        }
    }

    let selection = script.world_map_selection();
    // Does the selection *follow* the player? Every map-derived overlay rests on that one fact:
    // `GetPlayerMapPosition` projects onto the **displayed** map, so a selection left on the zone
    // behind seats pfQuest's minimap pins against the wrong rect — and plausibly rather than
    // obviously wrong wherever the two rects overlap, as Ironforge's does inside Dun Morogh's.
    //
    // The zone line above cannot answer it, which is why this is separate: a disagreement is
    // normal between this feed publishing the new zone and the addon answering `ZONE_CHANGED*`
    // by reselecting. Only one that outlives the grace is the defect — and then it does not clear
    // by itself, because nothing reselects until something calls the verb again (the world map's
    // own `OnShow`, say). One WARN per episode, so an ordinary session answers it with no flag.
    {
        let now = time.elapsed_secs();
        let resolved = (ci, zi, player_sel.direct);
        let asks = script.world_map_resolver_calls();
        let memo = memo.get(&script);
        // An episode starts only where the *player* moved to a zone the map is not on. A
        // selection that wanders while the player stands still is the map being browsed, which is
        // what the map is for: pfQuest reselects on close (`pfQuest/map.lua:1589`), and warning
        // about it would bury the one case worth reading.
        let moved = memo.last_resolved != Some(resolved);
        memo.last_resolved = Some(resolved);
        let (next, report) =
            SelectionLag::step(memo.selection_lag, moved, resolved == selection, now, asks);
        memo.selection_lag = next;
        let here = || map_label(&data, &areas.0, ci, zi, player_sel.direct);
        match report {
            Some(LagReport::Stuck { age, asks }) => {
                // The two halves have the same symptom and different fixes, so the line names
                // which one this is rather than leaving it to be guessed from a later session.
                // The count is taken from the frame this feed first published the new zone, not
                // from the crossing, and saying "since the player crossed" cost a diagnosis: the
                // feed used to run before the area authority, so an addon's reselection landed a
                // frame *earlier* than the baseline and read as never having happened. The feed
                // now orders after it (`WorldMapFeedSet`), which is what makes the two windows
                // the same one; the wording stays exact anyway.
                let why = if asks == 0 {
                    "nothing has called `SetMapToCurrentZone()` since this feed published the new \
                     zone, so the `ZONE_CHANGED*` an addon answers with it never reached one \
                     (pfQuest answers all three while the map is closed, `pfQuest/map.lua:1466`)"
                        .to_string()
                } else {
                    format!(
                        "`SetMapToCurrentZone()` has been called {asks}\u{d7} since and the map \
                         still is not on the player's zone, so the verb read a zone this feed had \
                         not published yet"
                    )
                };
                warn!(
                    "zone: the world map is still on \"{}\" {age:.1} s after the player entered \"{}\" \u{2014} {why}. Every map-derived overlay is a zone behind until something reselects, `GetPlayerMapPosition` included, which is what seats pfQuest's minimap pins.",
                    map_label(&data, &areas.0, selection.0, selection.1, selection.2),
                    here(),
                );
            }
            Some(LagReport::Followed(age)) => info!(
                "zone: the world map followed the player to \"{}\" after {age:.1} s",
                here()
            ),
            None => {}
        }
    }

    let project =
        |pos_map: u32, px: f32, py: f32| project_on_displayed(&data, selection, pos_map, px, py);
    let uv = project(map.0, wx, wy);
    // The corpse at the query answer's display position, a dungeon corpse at its entrance.
    let corpse_uv = death_net.corpse.and_then(|cp| {
        project(
            u32::try_from(cp.display_map).unwrap_or(u32::MAX),
            cp.position[0],
            cp.position[1],
        )
    });

    // The landmarks (`GetNumMapLandmarks`), rebuilt only when a `LandmarkKey` input moves.
    let marker = poi_marker
        .on_map(map.0)
        .map(|m| (m.continent_id, m.pos.map(f32::to_bits), m.icon));
    let states_gen = world_states.generation();
    let unchanged = memo
        .get(&script)
        .landmarks
        .as_ref()
        .is_some_and(|k| k.matches(selection, map.0, states_gen, &explored, marker));
    if !unchanged {
        let level = MapLevel::of(selection);
        // The DBC rows first, in file order, the Lua landmark index (`0x4a6819`'s walk of
        // `[0xc0e054]`).
        let mut landmarks = build_landmarks(
            pois.as_deref().map(|p| &p.0),
            level,
            &areas.0,
            &explored,
            &world_states,
            project,
        );
        // Then the guard-directions marker, last (`0x4a69c7`): no gate and no icon substitution,
        // only the degenerate-projection test.
        if let Some(poi) = poi_marker.on_map(map.0) {
            if let Some(uv) = project(poi.continent_id, poi.pos[0], poi.pos[1]) {
                if !is_degenerate(uv) {
                    landmarks.push(WorldMapLandmarkView {
                        name: poi.name.clone(),
                        description: poi.description.clone(),
                        texture_index: poi.icon,
                        uv,
                    });
                }
            }
        }
        memo.get(&script).landmarks = Some(LandmarkKey {
            selection,
            map: map.0,
            states: states_gen,
            explored: explored.clone(),
            marker,
        });
        script.set_world_map_landmarks(landmarks);
    }

    // The `party1..4` blips: a streamed member's transform, else the `i16` position from
    // `SMSG_PARTY_MEMBER_STATS`. That packet carries a zone, not a map, so the map is the
    // continent owning that zone, else ours.
    let member_uv = |m: &benilla_protocol::messages::GroupMemberEntry| {
        let (px, py) = crate::minimap::party_member_pos(m, &group, &guids, &unit_pos)?;
        let member_map = group
            .stats
            .get(&m.guid)
            .and_then(|st| st.zone)
            .and_then(|zone| {
                data.continents
                    .iter()
                    .find(|cont| cont.zones.iter().any(|z| z.area_id == u32::from(zone)))
                    .map(|cont| cont.map_id)
            })
            .unwrap_or(map.0);
        project(member_map, px, py).filter(|uv| *uv != (0.0, 0.0))
    };
    let party_uv: Vec<Option<(f32, f32)>> = group.party_slots().map(member_uv).collect();

    // The `raid1..40` blips in the raid roster's order, ourselves first so `raidN` matches; the
    // stock map skips our own slot by `UnitIsUnit` (`WorldMapFrame.lua:381`).
    let raid_uv: Vec<Option<(f32, f32)>> = if group.group_type == crate::ui_party::GROUPTYPE_RAID {
        std::iter::once(uv)
            .chain(group.members.iter().map(member_uv))
            .collect()
    } else {
        Vec::new()
    };

    script.set_world_map_feed(
        player_sel.zone,
        uv,
        player.facing(),
        corpse_uv,
        party_uv,
        raid_uv,
    );
    // The instance-map leg for `SetMapToCurrentZone`, which the battlefield minimap calls on
    // `PLAYER_ENTERING_WORLD` (`Blizzard_BattlefieldMinimap.lua:58-62`).
    script.set_world_map_player_direct_area(player_sel.direct);
}

/// Alt+click the world map to go there, a dev jump: the click's UV back through the displayed
/// rect to a world `(x, y)`, sent as vmangos's `.go xy x y <mapid>` so the server finds the ground.
/// It declines on the world sheet, where the client's click law `0x4a7100` does not invert its
/// projection (`map_proj::world_click_world`). The click is not consumed: the stock
/// `WorldMapButton_OnClick` still zooms into the clicked zone.
fn dev_map_jump(
    buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    ui_scale: Res<crate::ui_script::UiScaleCvar>,
    script: Option<NonSendMut<UiScript>>,
    data: Option<Res<WorldMapUiData>>,
    net: Res<crate::net::NetCommands>,
) {
    // A dev affordance compiled into every build, so gated at run time.
    if !crate::run_mode::dev_affordances() {
        return;
    }
    let alt = keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight]);
    if !alt || !buttons.just_pressed(MouseButton::Left) {
        return;
    }
    let (Some(script), Some(data), Ok(window)) = (script, data, windows.single()) else {
        return;
    };
    let Some(cursor) = window.cursor_position() else {
        return;
    };
    // Window px (y-down) to the VM's y-up 768-unit space, as the pointer feed converts them.
    let s = crate::ui_script::seam_scale(window.height(), ui_scale.0);
    let Some((u, v)) = script.world_map_uv_at(cursor.x / s, (window.height() - cursor.y) / s)
    else {
        return;
    };
    let (c, z, direct) = script.world_map_selection();
    // An instance map inverts like a zone, through `0x4a7100`'s zone mode.
    let (rect, map_id) = match direct {
        Some(id) => match data.direct.iter().find(|d| d.id == id) {
            Some(d) => (d.rect, d.map_id),
            None => return,
        },
        None => {
            let Some(cont) = c
                .checked_sub(1)
                .and_then(|i| data.continents.get(i as usize))
            else {
                info!(
                    "map-jump: no exact click→world law at the world level — zoom into a \
                     continent first"
                );
                return;
            };
            let rect = match z.checked_sub(1) {
                None => cont.rect,
                Some(i) => match cont.zones.get(i as usize) {
                    Some(zone) => zone.rect,
                    None => return,
                },
            };
            (rect, cont.map_id)
        }
    };
    // `zone_world` lerps both axes by one `t`, the reference's shape, so it runs once per axis.
    let (_, wy) = map_proj::zone_world(rect, u);
    let (wx, _) = map_proj::zone_world(rect, v);
    let text = format!(".go xy {wx:.2} {wy:.2} {map_id}");
    info!("map-jump: {text}");
    let _ = net.0.send(crate::net::ClientCommand::Chat {
        kind: crate::net::ChatKind::Say,
        target: None,
        text,
    });
}

/// The set of [`feed_world_map`], which publishes the player's `(continent, zone)` into the VM.
///
/// Anything that fires a Lua event an addon answers by calling `SetMapToCurrentZone()` must order
/// **after** this set, because that verb reads the zone this feed publishes
/// (`benilla_ui::script::worldmap`'s `player_zone`) and a stale read reselects the zone the player
/// just left. In the reference there is nothing to order: `SetMapToCurrentZone` calls the resolver
/// `0x4a6650`, which reads the player's current area live, where ours reads a per-frame feed.
///
/// The same reason gives the set its own upstream edge, on
/// [`benilla_world::terrain_stream::AreaAuthoritySet`], which is where the area under the player
/// is written. Ordering only the downstream half is worth nothing: this feed read the *previous*
/// frame's leaf, `crate::area` fired `ZONE_CHANGED_NEW_AREA` on the new one, and the addons
/// answered against a `player_zone` still naming the zone behind them — the verb called, the
/// selection reselected where it already was, and nothing in any log said a thing but the
/// watchdog below. That is what grom's three stale-minimap reports were.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct WorldMapFeedSet;

/// The world-map data feed.
pub(crate) struct WorldMapUiPlugin;

impl Plugin for WorldMapUiPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (
                // After the script tick: a selection changed this tick projects on the next.
                // After the area authority: the verb this feed backs must answer for the frame
                // it is called in, not the one before (see `WorldMapFeedSet`).
                feed_world_map
                    .after(UiInput)
                    .after(benilla_world::terrain_stream::AreaAuthoritySet)
                    .in_set(WorldMapFeedSet),
                // After the script tick, so the jump hit-tests this tick's frame rects.
                dev_map_jump.after(UiInput),
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world_state::WorldStates;
    use benilla_formats::AreaPoi;

    /// A bare row; each test sets only the columns its gate reads.
    fn poi(flags: u32, area_id: u32, world_state_id: u32) -> AreaPoi {
        AreaPoi {
            importance: 0,
            icon: 4,
            faction_id: 0,
            pos: [0.0, 0.0, 0.0],
            continent_id: 0,
            flags,
            area_id,
            name: String::new(),
            description: String::new(),
            world_state_id,
        }
    }

    fn empty_areas() -> benilla_formats::AreaTableCatalog {
        benilla_formats::AreaTableCatalog::from_rows(Vec::new())
    }

    /// A bare `AreaTable` row under the given id and name; the name column is all this feed reads.
    fn area_row(zone_id: u32, name: &str) -> benilla_formats::AreaTableRow {
        benilla_formats::AreaTableRow {
            map_id: 0,
            zone_id,
            explore_flag: 0,
            flags: 0,
            faction_group_mask: 0,
            exploration_level: -1,
            name: name.to_owned(),
        }
    }

    /// Every row reaches the VM, mapped or not, and a row with **no** `WorldMapArea` map is the
    /// point: pfQuest keyed the whole minimap pass on this table and its labels index it by
    /// subzone id (`database.lua:1147`). The catalog itself holds only the ~80 mapped rows.
    #[test]
    fn the_whole_area_name_column_reaches_the_vm_including_the_unmapped_rows() {
        let mut world = World::new();
        world.insert_resource(crate::area::AreaTableRes(
            benilla_formats::AreaTableCatalog::from_rows(vec![
                // A top-level zone with a map…
                (12, area_row(0, "Elwynn Forest")),
                // …and two of its sub-areas, which have none.
                (87, area_row(12, "Goldshire")),
                (9, area_row(12, "Northshire Valley")),
            ]),
        ));
        let mut script = UiScript::new().expect("VM");
        seed_area_names(&world, &mut script);

        assert_eq!(
            script
                .eval::<(String, String, String)>(
                    "local a = C_Map.GetAreas() return a[12], a[87], a[9]"
                )
                .unwrap(),
            (
                "Elwynn Forest".to_owned(),
                "Goldshire".to_owned(),
                "Northshire Valley".to_owned()
            )
        );
    }

    /// No install, so no catalog: the push is skipped and `GetAreas` still answers a table, which
    /// is what pfQuest's `if zonenames then` reads as "nothing to index" rather than an error.
    #[test]
    fn a_missing_area_table_leaves_get_areas_answering_an_empty_table() {
        let world = World::new();
        let mut script = UiScript::new().expect("VM");
        seed_area_names(&world, &mut script);
        assert_eq!(
            script
                .eval::<i64>(
                    "local n = 0 for _ in pairs(C_Map.GetAreas()) do n = n + 1 end return n"
                )
                .unwrap(),
            0
        );
    }

    #[test]
    fn the_level_flag_chain_falls_through_at_world_level() {
        let (areas, states, explored) = (empty_areas(), WorldStates::default(), Vec::new());
        let pass = |flags, level| {
            landmark_gates_pass(&poi(flags, 0, 0), level, &areas, &explored, &states)
        };

        // A town (0x0d = 0x01|0x04|0x08): zone and continent, not the world sheet.
        assert!(pass(0x0d, MapLevel::Zone));
        assert!(pass(0x0d, MapLevel::Continent));
        assert!(!pass(0x0d, MapLevel::World));

        // A capital (0x1d = 0x0d|0x10): all three.
        assert!(pass(0x1d, MapLevel::Zone));
        assert!(pass(0x1d, MapLevel::Continent));
        assert!(pass(0x1d, MapLevel::World));

        // An Eastern Plaguelands tower (0x87 = 0x01|0x02|0x04|0x80): zone only.
        assert!(pass(0x87, MapLevel::Zone));
        assert!(!pass(0x87, MapLevel::Continent));
        assert!(!pass(0x87, MapLevel::World));

        // `0x10` alone, which 1.12 does not ship: world level still wants `0x08`.
        assert!(!pass(0x10, MapLevel::World));
        assert!(!pass(0x10, MapLevel::Continent));
        assert!(!pass(0x10, MapLevel::Zone));
    }

    #[test]
    fn a_world_state_row_appears_only_while_its_key_is_set() {
        let (areas, explored) = (empty_areas(), Vec::new());
        let mut states = WorldStates::default();
        // 2372 / 2373 are the real pair for Northpass Tower: Alliance-held / Horde-held.
        let alliance = poi(0x87, 0, 2372);
        let horde = poi(0x87, 0, 2373);
        let plain = poi(0x87, 0, 0);
        let pass = |p: &AreaPoi, st: &WorldStates| {
            landmark_gates_pass(p, MapLevel::Zone, &areas, &explored, st)
        };

        assert!(
            pass(&plain, &states),
            "an ungated row is always a candidate"
        );
        assert!(!pass(&alliance, &states), "nothing received yet");
        assert!(!pass(&horde, &states));

        states.write(&[(2372, 1)]);
        assert!(pass(&alliance, &states));
        assert!(!pass(&horde, &states));

        states.write(&[(2372, 0), (2373, 1)]);
        assert!(!pass(&alliance, &states));
        assert!(pass(&horde, &states));
    }

    #[test]
    fn the_exploration_gate_reads_the_right_bit_and_exempts_the_right_rows() {
        use benilla_formats::AreaTableRow;
        let row = |explore_flag, exploration_level| AreaTableRow {
            map_id: 0,
            zone_id: 0,
            explore_flag,
            flags: 0,
            faction_group_mask: 0,
            exploration_level,
            name: String::new(),
        };
        let areas = benilla_formats::AreaTableCatalog::from_rows(vec![
            (139, row(40, 0)),  // gated
            (200, row(41, -1)), // exempt by ExplorationLevel
        ]);
        let states = WorldStates::default();
        // Bit 40 → slot 1, bit 8 within it.
        let unexplored = vec![0u32; 4];
        let explored = {
            let mut v = vec![0u32; 4];
            v[1] = 1 << 8;
            v
        };
        let pass =
            |p: &AreaPoi, ex: &[u32]| landmark_gates_pass(p, MapLevel::Zone, &areas, ex, &states);

        assert!(!pass(&poi(0x04, 139, 0), &unexplored), "not discovered yet");
        assert!(pass(&poi(0x04, 139, 0), &explored));
        assert!(
            pass(&poi(0x04, 200, 0), &unexplored),
            "ExplorationLevel -1 exempts the row"
        );
        assert!(
            pass(&poi(0x04, u32::MAX, 0), &unexplored),
            "AreaID -1 (continent-wide) is not > 0, so no gate"
        );
        assert!(pass(&poi(0x04, 0, 0), &unexplored), "AreaID 0 likewise");
        assert!(
            pass(&poi(0x04, 999, 0), &unexplored),
            "an AreaID the table does not carry cannot be tested"
        );
    }

    #[test]
    fn the_zone_level_icon_substitution_spares_the_world_state_rows() {
        let town = poi(0x0d, 0, 0);
        let tower = poi(0x87, 0, 2372);
        assert_eq!(landmark_texture_index(&town, MapLevel::Zone), 15);
        assert_eq!(
            landmark_texture_index(&town, MapLevel::Continent),
            town.icon
        );
        assert_eq!(landmark_texture_index(&town, MapLevel::World), town.icon);
        for level in [MapLevel::Zone, MapLevel::Continent, MapLevel::World] {
            assert_eq!(
                landmark_texture_index(&tower, level),
                tower.icon,
                "Flags & 0x80 escapes the substitution at every level"
            );
        }
    }

    #[test]
    fn only_a_both_axes_zero_projection_is_dropped() {
        assert!(is_degenerate((0.0, 0.0)));
        assert!(is_degenerate((1e-8, -1e-8)));
        assert!(!is_degenerate((0.0, 0.5)));
        assert!(!is_degenerate((0.5, 0.0)));
        assert!(!is_degenerate((1e-6, 0.0)));
    }

    #[test]
    fn the_selection_pair_maps_onto_the_reference_levels() {
        assert_eq!(MapLevel::of((0, 0, None)), MapLevel::World);
        assert_eq!(
            MapLevel::of((0, 3, None)),
            MapLevel::World,
            "continent 0 wins"
        );
        assert_eq!(MapLevel::of((2, 0, None)), MapLevel::Continent);
        assert_eq!(MapLevel::of((2, 7, None)), MapLevel::Zone);
        assert_eq!(MapLevel::of((0, 0, Some(443))), MapLevel::Zone);
    }

    #[test]
    fn the_real_table_gates_the_epl_towers_and_the_city_icons() {
        let data = benilla_formats::wow_data_or_skip!();
        let mut chain = benilla_formats::open_chain(&data).expect("chain");
        let pois = benilla_formats::load_area_poi_catalog(&mut chain).expect("AreaPOI");
        let areas = benilla_formats::load_area_table_catalog(&mut chain).expect("AreaTable");
        let nothing_explored = vec![0u32; 64];

        // The towers: Northpass Tower's Alliance-held row.
        let (_, tower) = pois
            .rows()
            .find(|(id, _)| *id == 1768)
            .expect("AreaPOI 1768");
        assert_eq!(tower.name, "Northpass Tower");
        assert_eq!(tower.world_state_id, 2372);
        assert_eq!(
            tower.flags & 0x80,
            0x80,
            "escapes the level-15 substitution"
        );
        assert_eq!(tower.area_id, 139, "Eastern Plaguelands");

        let mut states = WorldStates::default();
        let explored_epl = {
            let bit = areas.get(139).expect("EPL area row").explore_flag;
            let mut v = vec![0u32; 64];
            v[bit as usize / 32] |= 1 << (bit % 32);
            v
        };
        let tower_shows = |st: &WorldStates, ex: &[u32]| {
            landmark_gates_pass(tower, MapLevel::Zone, &areas, ex, st)
        };
        assert!(
            !tower_shows(&states, &explored_epl),
            "no world states received — no tower icon (this IS the reported bug)"
        );
        states.write(&[(2372, 1)]);
        assert!(tower_shows(&states, &explored_epl), "Alliance holds it");
        assert!(
            !tower_shows(&states, &nothing_explored),
            "and it still needs the zone discovered"
        );
        assert!(
            !landmark_gates_pass(tower, MapLevel::Continent, &areas, &explored_epl, &states),
            "a tower is a zone-level row (Flags 0x87 carries no 0x08)"
        );

        // The capitals: continent level and exploration-exempt.
        let states = WorldStates::default();
        for (id, name) in [
            (16u32, "Stormwind"),
            (8, "Ironforge"),
            (18, "The Undercity"),
        ] {
            let (_, city) = pois.rows().find(|(r, _)| *r == id).expect("city row");
            assert_eq!(city.name, name);
            assert_eq!(
                city.area_id,
                u32::MAX,
                "continent-wide, so no exploration gate"
            );
            for level in [MapLevel::World, MapLevel::Continent, MapLevel::Zone] {
                assert!(
                    landmark_gates_pass(city, level, &areas, &nothing_explored, &states),
                    "{name} shows at every level on a fresh character"
                );
            }
            assert_eq!(
                landmark_texture_index(city, MapLevel::Continent),
                city.icon,
                "the city icon is its own at continent level"
            );
            assert_eq!(
                landmark_texture_index(city, MapLevel::Zone),
                15,
                "and the generic cell inside a zone map"
            );
        }
    }

    #[test]
    fn the_catalog_preserves_dbc_file_order() {
        let data = benilla_formats::wow_data_or_skip!();
        let mut chain = benilla_formats::open_chain(&data).expect("chain");
        let a: Vec<u32> = benilla_formats::load_area_poi_catalog(&mut chain)
            .expect("AreaPOI")
            .rows()
            .map(|(id, _)| id)
            .collect();
        let b: Vec<u32> = benilla_formats::load_area_poi_catalog(&mut chain)
            .expect("AreaPOI")
            .rows()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(
            a, b,
            "two loads agree — the order is the file's, not a hash's"
        );
        assert!(a.len() > 300);
        assert_ne!(
            a,
            {
                let mut sorted = a.clone();
                sorted.sort_unstable();
                sorted
            },
            "and it is genuinely file order, not id order"
        );
    }
}

#[cfg(test)]
mod player_zone_tests {
    use super::*;

    fn rect() -> ZoneRect {
        ZoneRect {
            left: 1.0,
            right: -1.0,
            top: 1.0,
            bottom: -1.0,
        }
    }

    /// Kalimdor (map 1), Azeroth (map 0) with Elwynn at index 9 (Lua zone 10), and Warsong
    /// Gulch's real row (`WorldMapArea` 443, map 489) as the one instance map.
    fn data() -> WorldMapUiData {
        WorldMapUiData {
            continents: vec![
                ContinentEntry {
                    map_id: 1,
                    proj: None,
                    rect: rect(),
                    zones: Vec::new(),
                },
                ContinentEntry {
                    map_id: 0,
                    proj: None,
                    rect: rect(),
                    zones: (0..10)
                        .map(|i| ZoneEntry {
                            // index 9 is Elwynn's areaId 12; the rest are filler ids.
                            area_id: if i == 9 { 12 } else { 900 + i },
                            rect: rect(),
                        })
                        .collect(),
                },
            ],
            direct: vec![DirectAreaEntry {
                id: 443,
                map_id: 489,
                rect: rect(),
                view: WorldMapZoneView {
                    name: "Warsong Gulch".into(),
                    area_id: 3277,
                    map_file: "WarsongGulch".into(),
                    loc_rect: (1.0, -1.0, 1.0, -1.0),
                    overlays: Vec::new(),
                },
            }],
        }
    }

    #[test]
    fn an_unresolved_zone_falls_back_to_the_continent_not_the_world() {
        let d = data();
        let on_continent = |c, z| PlayerSelection {
            zone: Some((c, z)),
            direct: None,
        };

        // Elwynn is continent 2, zone 10.
        assert_eq!(
            resolve_player_selection(&d, 0, Some(12)),
            on_continent(2, 10)
        );

        // An area the catalog has no row for.
        assert_eq!(
            resolve_player_selection(&d, 0, Some(4242)),
            on_continent(2, 0),
            "SetMap(continent, -1); GetCurrentMapZone reads that back as 0"
        );

        // The area feed has not answered yet.
        assert_eq!(
            resolve_player_selection(&d, 0, None),
            on_continent(2, 0),
            "a zone we do not know YET is still this continent"
        );

        // Map 389, Ragefire Chasm, has no `WorldMapArea` row: the world view, `SetMap(-1, -1)`.
        assert_eq!(
            resolve_player_selection(&d, 389, Some(12)),
            PlayerSelection::default()
        );
    }

    #[test]
    fn a_battleground_takes_the_orphan_leg_and_projects_on_its_own_rect() {
        let d = data();

        assert_eq!(
            resolve_player_selection(&d, 489, Some(3277)),
            PlayerSelection {
                zone: None,
                direct: Some(443),
            },
            "the orphan leg selects the WorldMapArea row id"
        );
        assert_eq!(
            resolve_player_selection(&d, 0, Some(12)).direct,
            None,
            "a continent match short-circuits before the orphan loop"
        );

        // The fixture rect is [-1, 1] on both axes, so the origin is its centre.
        let sel = (0, 0, Some(443));
        assert_eq!(
            project_on_displayed(&d, sel, 489, 0.0, 0.0),
            Some((0.5, 0.5)),
            "a body in the battleground lands on the battleground map"
        );
        assert_eq!(
            project_on_displayed(&d, sel, 0, 0.0, 0.0),
            None,
            "`0x4a7437`: a body on another map is refused, which is the (0,0) hide sentinel"
        );
        assert_eq!(
            project_on_displayed(&d, (0, 0, Some(9999)), 489, 0.0, 0.0),
            None,
            "an id no row carries resolves to nothing rather than indexing anything"
        );
        assert_eq!(
            project_on_displayed(&d, (0, 0, None), 489, 0.0, 0.0),
            None,
            "the world sheet has no continent for map 489 at all"
        );
        assert_eq!(MapLevel::of(sel), MapLevel::Zone);
        assert_eq!(MapLevel::of((0, 0, None)), MapLevel::World);
    }

    /// `0x494780` calls `0x4a6650` at `0x4947ac` when the cached zone id `[0xb4e314]` was 0.
    #[test]
    fn the_engine_selects_the_players_zone_on_first_world_enter() {
        let on_continent = |c, z| PlayerSelection {
            zone: Some((c, z)),
            direct: None,
        };
        // No area yet: `0x67e510` bails before `0x494780` on a zero zone id.
        assert_eq!(world_enter_selection(false, None, on_continent(2, 0)), None);

        assert_eq!(
            world_enter_selection(false, Some(12), on_continent(2, 10)),
            Some(on_continent(2, 10))
        );

        // Never again: only the world-session teardown `0x491180` re-zeroes `[0xb4e314]`.
        assert_eq!(
            world_enter_selection(true, Some(40), on_continent(2, 22)),
            None
        );

        // An unresolvable player still syncs, to the world view: every exit of `0x4a6650` writes.
        assert_eq!(
            world_enter_selection(false, Some(12), PlayerSelection::default()),
            Some(PlayerSelection::default())
        );

        // Logging straight into a battleground: the one sync carries the instance map.
        let bg = PlayerSelection {
            zone: None,
            direct: Some(443),
        };
        assert_eq!(world_enter_selection(false, Some(3277), bg), Some(bg));
    }
}

#[cfg(test)]
mod direct_area_tests {
    use super::*;

    /// The real catalog off the player's own chain, or a skip.
    fn real_catalog() -> Option<(Vec<WorldMapContinentView>, WorldMapUiData)> {
        let data = benilla_formats::wow_data_or_skip!(None);
        let mut chain = benilla_formats::open_chain(&data).expect("chain");
        let areas = benilla_formats::load_area_table_catalog(&mut chain).expect("AreaTable");
        let maps = benilla_assets::MapCatalogRes(
            benilla_formats::load_map_catalog(&mut chain).expect("Map"),
        );
        Some(build_catalog(&mut chain, &areas, &maps).expect("the real catalog"))
    }

    /// The `World` row is a continent by the one test the reference uses (`areaId == 0`), but it
    /// has no rectangle and no `.zmp`, and the reference ships none for it either. So the zone
    /// grid being empty there is the data agreeing with itself, and `build_catalog` says so at
    /// `debug` rather than warning about it on every boot — see the `Err` arm above.
    #[test]
    fn the_unplaced_world_row_is_a_continent_with_no_rectangle_to_hover() {
        let Some((views, _)) = real_catalog() else {
            return;
        };
        // By art folder, not `name`: `name` is `Map.dbc`'s label, and this row names map 0, so
        // it is labelled "Eastern Kingdoms" exactly like the real one beside it.
        let unplaced: Vec<(&str, &str)> = views
            .iter()
            .filter(|c| c.zone_grid.is_empty())
            .map(|c| (c.map_file.as_str(), c.name.as_str()))
            .collect();
        assert_eq!(
            unplaced,
            vec![("World", "Eastern Kingdoms")],
            "exactly one continent row has no zone bitmap, and it is the one with no rectangle"
        );
        let degenerate: Vec<&str> = views
            .iter()
            .filter(|c| {
                let (l, r, t, b) = c.loc_rect;
                l == r || t == b
            })
            .map(|c| c.map_file.as_str())
            .collect();
        assert_eq!(
            degenerate,
            vec!["World"],
            "and it is the same row: no rectangle is why there is no bitmap"
        );
        // Measured off this install: the `areaID == 0` rows are `13 Kalimdor` (map 1),
        // `14 Azeroth` (map 0) and `694 World` (map 0, all-zero rect). Nothing the player sees
        // carries the third — `uimap::build_graph` drops it by art folder, and the realm's own
        // `Overrides.lua` pins `CONTINENTS_LENGTH = 2` — so this row reaching the catalog and
        // getting an empty grid is the end of it, not a dropdown with Eastern Kingdoms twice.
        assert_eq!(
            views.len(),
            3,
            "the catalog keeps all three; the graph above it does not"
        );
    }

    #[test]
    fn the_real_dbc_carries_exactly_the_three_battleground_orphans() {
        let Some((views, data)) = real_catalog() else {
            return;
        };

        assert_eq!(
            data.direct
                .iter()
                .map(|d| (d.id, d.map_id, d.view.map_file.as_str()))
                .collect::<Vec<_>>(),
            vec![
                (401, 30, "AlteracValley"),
                (443, 489, "WarsongGulch"),
                (461, 529, "ArathiBasin"),
            ],
            "file order, no sort — the reference's fill pass appends as it walks"
        );

        for d in &data.direct {
            assert!(
                !views
                    .iter()
                    .any(|c| c.zones.iter().any(|z| z.map_file == d.view.map_file)),
                "{} is no continent's child",
                d.view.map_file
            );
        }
        assert!(
            data.continents
                .iter()
                .all(|c| c.map_id == 0 || c.map_id == 1),
            "and the continents are still only Azeroth and Kalimdor"
        );

        // Only Alterac Valley has overlay art, 3 rows on WMA 401.
        let overlays = |folder: &str| {
            data.direct
                .iter()
                .find(|d| d.view.map_file == folder)
                .map(|d| d.view.overlays.len())
        };
        assert_eq!(overlays("AlteracValley"), Some(3));
        assert_eq!(overlays("WarsongGulch"), Some(0));
        assert_eq!(overlays("ArathiBasin"), Some(0));
    }

    /// `GetMapInfo()` must answer `"WarsongGulch"` for `Blizzard_BattlefieldMinimap.lua:83-86` to
    /// draw; the continent reads back -1 (`-2 + 1`) and the zone 0.
    #[test]
    fn a_body_in_warsong_gulch_lands_on_the_warsong_gulch_map() {
        let Some((views, data)) = real_catalog() else {
            return;
        };

        let player = resolve_player_selection(&data, 489, Some(3277));
        assert_eq!(
            player,
            PlayerSelection {
                zone: None,
                direct: Some(443),
            }
        );

        let mut script = UiScript::new().expect("a bare engine");
        script.set_world_map_catalog(views);
        script.set_world_map_direct_areas(data.direct_area_views());
        // The engine's world-enter sync (`0x4947ac`).
        let (c, z) = player.zone.unwrap_or((0, 0));
        script.sync_world_map_to_player_zone(c, z, player.direct);

        assert_eq!(
            script
                .eval::<(String, i64, i64)>(
                    "return GetMapInfo(), GetCurrentMapContinent(), GetCurrentMapZone()"
                )
                .expect("the getters answer"),
            ("WarsongGulch".into(), -1, 0)
        );

        // The blip: the rect centre is the middle of the map, and a body on Azeroth hides.
        let wsg = data
            .direct
            .iter()
            .find(|d| d.id == 443)
            .expect("the Warsong Gulch row");
        let (wx, wy) = (
            (wsg.rect.top + wsg.rect.bottom) / 2.0,
            (wsg.rect.left + wsg.rect.right) / 2.0,
        );
        let selection = script.world_map_selection();
        assert_eq!(selection, (0, 0, Some(443)));
        let uv = project_on_displayed(&data, selection, 489, wx, wy).expect("inside the rect");
        assert!(
            (uv.0 - 0.5).abs() < 1e-5 && (uv.1 - 0.5).abs() < 1e-5,
            "the rect centre is the middle of the battle map, got {uv:?}"
        );
        assert_eq!(project_on_displayed(&data, selection, 0, wx, wy), None);

        // A world-state push or an exploration update re-selects, keeping the instance map: the
        // reference re-passes `direct != -1 ? direct : zone` at all five in-place refresh sites.
        script.set_world_map_explored(vec![u32::MAX; 64]);
        script.set_world_map_player_direct_area(player.direct);
        script
            .run("SetMapToCurrentZone()")
            .expect("the OnShow verb");
        assert_eq!(
            script
                .eval::<(String, i64)>("return GetMapInfo(), GetCurrentMapContinent()")
                .expect("the getters answer"),
            ("WarsongGulch".into(), -1),
            "the instance selection survives every refresh path"
        );

        // A continent selection clears it: `0x4a67a0`'s other legs store -1 there.
        script.run("SetMapZoom(1)").expect("SetMapZoom");
        assert_eq!(
            script.world_map_selection(),
            (1, 0, None),
            "selecting a continent clears the direct cell"
        );
    }

    /// Alterac Valley's towers and graveyards are `AreaPOI` rows on map 30, each owner a separate
    /// `WorldStateID` row at one position: the live one is the row whose state the server set.
    /// The whole data path — resolve the instance map, project through its rect, gate by flag,
    /// exploration and world state — must yield exactly the owned variant.
    #[test]
    fn the_alterac_valley_objectives_land_on_its_map_by_world_state() {
        use crate::world_state::WorldStates;

        let Some((_views, data)) = real_catalog() else {
            return;
        };
        let chain_data = benilla_formats::wow_data_or_skip!();
        let mut chain = benilla_formats::open_chain(&chain_data).expect("chain");
        let pois = benilla_formats::load_area_poi_catalog(&mut chain).expect("AreaPOI");
        let areas = benilla_formats::load_area_table_catalog(&mut chain).expect("AreaTable");

        // The engine's selection for a body on Alterac Valley (map 30, its WMA row 401).
        let player = resolve_player_selection(&data, 30, Some(2597));
        assert_eq!(
            player,
            PlayerSelection {
                zone: None,
                direct: Some(401),
            }
        );
        let selection = (0, 0, player.direct);
        let project = |pos_map: u32, px: f32, py: f32| {
            project_on_displayed(&data, selection, pos_map, px, py)
        };

        // Before any world state arrives: only the six ungated rows (the tunnel mouths and the
        // three keep/outpost names) show; every tower and graveyard is held back.
        let none = WorldStates::default();
        let gated = build_landmarks(
            Some(&pois),
            MapLevel::Zone,
            &areas,
            &[u32::MAX; 64],
            &none,
            project,
        );
        assert!(
            gated.iter().all(|l| !l.name.contains("Graveyard")
                && !l.name.contains("Tower")
                && !l.name.contains("Bunker")
                && !l.name.contains("Aid Station")),
            "no objective without its state: {:?}",
            gated.iter().map(|l| l.name.as_str()).collect::<Vec<_>>()
        );

        // The server's opening states: the four graveyards near a base are Alliance- or
        // Horde-held, one row each; the midpoint (Snowfall) starts uncontrolled.
        let mut states = WorldStates::default();
        states.init_scope(30, 0);
        states.write(&[
            (1333, 1), // Stormpike Graveyard, "Alliance Controlled"
            (1340, 1), // Frostwolf Graveyard, "In Conflict"
            (1302, 1), // Stonehearth Graveyard, "Alliance Controlled"
            (1966, 1), // Snowfall Graveyard, "Uncontrolled"
            (1364, 1), // Stonehearth Bunker, "Alliance Controlled"
        ]);
        let live = build_landmarks(
            Some(&pois),
            MapLevel::Zone,
            &areas,
            &[u32::MAX; 64],
            &states,
            project,
        );

        let names: Vec<&str> = live.iter().map(|l| l.name.as_str()).collect();
        assert!(
            names.contains(&"Stormpike Graveyard"),
            "the Alliance-held graveyard shows: {names:?}"
        );
        assert!(
            names.contains(&"Snowfall Graveyard"),
            "the uncontrolled one"
        );
        assert!(names.contains(&"Stonehearth Bunker"), "an owned tower");
        // One icon per objective: the sibling owner rows stay hidden.
        assert_eq!(
            names
                .iter()
                .filter(|n| **n == "Stormpike Graveyard")
                .count(),
            1,
            "one row per objective, not every owner variant: {names:?}"
        );
        // Every landmark landed inside the Alterac Valley rect, not off-map at (0, 0).
        assert!(
            live.iter().all(|l| l.uv != (0.0, 0.0)),
            "all project through the instance rect"
        );
        // And the rows carry the AV POIIcons cells, not the zone substitute.
        let stormpike = live
            .iter()
            .find(|l| l.name == "Stormpike Graveyard")
            .expect("Stormpike Graveyard");
        assert_eq!(
            stormpike.texture_index, 14,
            "the Alliance-controlled GY icon"
        );
    }
}
