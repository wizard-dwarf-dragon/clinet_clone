//! The retained pass's bake: the flush turns each dirty, quiet cell or region into one recentred
//! mesh and a per-item draw list ([`bake_cell`]).

use std::time::{Duration, Instant};

use benilla_assets::coords::wow_to_bevy;
use bevy::asset::RenderAssetUsages;
use bevy::mesh::Indices;
use bevy::mesh::Mesh;
use bevy::mesh::PrimitiveTopology;
use bevy::prelude::*;

use super::{
    render, GxItem, StaticGx, ATTRIBUTE_GX_ANCHOR, ATTRIBUTE_GX_WORD, IDLE_FRAMES,
    MAX_DIRTY_FRAMES, REBAKE_FRAMES,
};
use benilla_assets::surface_bits;

/// Print the declined-batch census, beside the accepted count, once the counts have sat still for
/// [`CENSUS_SETTLE_FRAMES`], or after [`CENSUS_MAX_HOLD_FRAMES`] if they never do.
fn census_declines(gx: &mut StaticGx, frame: u32) {
    if gx.declined == gx.declined_logged {
        return;
    }
    if gx.declined != gx.declined_seen {
        gx.declined_seen = gx.declined;
        gx.declined_changed = frame;
    }
    let settled = frame.wrapping_sub(gx.declined_changed) >= CENSUS_SETTLE_FRAMES;
    let overdue = frame.wrapping_sub(gx.declined_printed) >= CENSUS_MAX_HOLD_FRAMES;
    if !settled && !overdue {
        return;
    }
    gx.declined_printed = frame;
    let d = gx.declined;
    info!(
        "static-gx: {} batch(es) accepted; declined — env-map {}, depth-flag {}, prop-fader {} \
         (batches), prop-no-instance {} (props)",
        gx.accepted, d[0], d[1], d[2], d[3]
    );
    gx.declined_logged = d;
}

/// Frames the counts sit still before the census prints (~1 s), longer than a burst's gaps.
const CENSUS_SETTLE_FRAMES: u32 = 60;

/// The ceiling on that hold (~10 s), so counts that never settle, as on a flight path, still print.
const CENSUS_MAX_HOLD_FRAMES: u32 = 600;

/// The flush's own share of one frame, spent before it starts handing regions to the next flush.
///
/// Regions fall due on the frame their quiet window expires, and a world load dirties hundreds of
/// cells within a few frames of each other, so their windows expire together and the whole burst
/// used to bake in **one** flush. Measured on a cold Elwynn vista (`WOW_SYSTEM_TIMING=1`): a
/// single `flush_static_gx` run of **43.2 ms** against 2.6 ms for the other nineteen runs in that
/// same second. That is not a slow frame, it is a visible stall, and it is a scheduling artefact
/// rather than work: the same bakes spread over the following frames cost the same total.
///
/// 4 ms is a quarter of a 60 Hz frame, which drains a 43 ms burst in about nine frames (150 ms)
/// while leaving three quarters of every one of them for the rest of the game. It is also exactly
/// `terrain_stream::SPAWN_BUDGET`, the same figure the streamer already paces placement spawns by
/// — the two passes share a frame, so there is no case for them to disagree about what a frame's
/// share of streaming work is worth.
const BAKE_BUDGET: Duration = Duration::from_millis(4);

/// `WOW_GX_BAKE_MS=<ms>`: override [`BAKE_BUDGET`]. An explicit `0` (or any non-positive number)
/// retires the budget, baking every due region in one flush as this pass did before it existed —
/// the A/B for "is the budget what I am seeing?", in either direction.
fn bake_budget() -> Option<Duration> {
    static BUDGET: std::sync::OnceLock<Option<Duration>> = std::sync::OnceLock::new();
    *BUDGET.get_or_init(|| match std::env::var("WOW_GX_BAKE_MS") {
        Ok(v) => match v.parse::<f32>() {
            Ok(ms) if ms.is_finite() && ms > 0.0 => Some(Duration::from_secs_f32(ms / 1000.0)),
            // Only a number asks for no budget at all; junk is not a request for that.
            Ok(_) => None,
            Err(_) => Some(BAKE_BUDGET),
        },
        Err(_) => Some(BAKE_BUDGET),
    })
}

/// Whether a due region hands the rest of this flush to the next one, `elapsed` into the flush.
///
/// The budget changes **when** a region bakes and never **whether** it does, which is what the
/// three exemptions are for: `baked == 0`, so a region whose own bake exceeds the whole budget
/// still bakes and can never stall behind itself; `now`, so a [`StaticGx::flush_now`] caller gets
/// the full flush it asked for; and the [`MAX_DIRTY_FRAMES`] age cap, so the backstop that already
/// bounded how long a dirty region may wait stays absolute rather than becoming advisory.
///
/// A region that yields stays `dirty` with its `last_change` untouched, so [`bake_due`] says yes
/// again next flush — yielding is not a decision, it is the absence of one.
///
/// The flush walks cells, then WMO regions, then prop regions, so sustained pressure is paid in
/// that order and a prop region can wait behind cells. Measured, the deepest backlog a cold Elwynn
/// load reached was 398 regions draining at ~30 a flush, so the wait is frames; the age cap is the
/// bound if a world ever dirties cells faster than a flush can take them.
fn yields(elapsed: Duration, baked: u32, now: bool, state: &super::GxCell, frame: u32) -> bool {
    let Some(budget) = bake_budget() else {
        return false;
    };
    baked > 0
        && !now
        && frame.wrapping_sub(state.dirty_since) < MAX_DIRTY_FRAMES
        && elapsed >= budget
}

/// Bake dirty-and-quiet cells into retained draw data; publish into [`render::GxWorld`].
pub(super) fn flush_static_gx(mut gx: ResMut<StaticGx>, mut meshes: ResMut<Assets<Mesh>>) {
    let _t = super::gx_perf_guard(0);
    gx.frame = gx.frame.wrapping_add(1);
    let frame = gx.frame;
    census_declines(&mut gx, frame);
    // A `StaticGx::flush_now` request bakes one flush's worth; the windows resume next frame.
    let now = std::mem::take(&mut gx.flush_now);
    // The budget's clock and its spend, in regions baked ([`yields`]).
    let t0 = Instant::now();
    let mut baked_regions = 0u32;
    let mut yielded = 0u32;
    let StaticGx {
        cells,
        wmos,
        props,
        world,
        ..
    } = &mut *gx;
    for (&cell, state) in cells.iter_mut() {
        if !bake_due(state, world.cells.contains_key(&cell), frame, now) {
            continue;
        }
        // An empty region is an unload: it costs nothing to publish and deferring one would leave
        // dead geometry on screen, so removals are never budgeted.
        if state.items.is_empty() {
            state.dirty = false;
            world.cells.remove(&cell);
            continue;
        }
        if yields(t0.elapsed(), baked_regions, now, state, frame) {
            yielded += 1;
            continue;
        }
        state.dirty = false;
        // Sorted by (bucket, texture) so the node draws one range per run, not one per item.
        state.items.sort_by_key(|i| {
            (
                (u8::from(i.cutout) << 1) | u8::from(i.material.two_sided),
                i.texture,
            )
        });
        remap_fader_items(state);
        let baked = bake_cell(&state.items, &mut meshes);
        debug!(
            "static-gx: cell ({},{}) baked — {} item(s), {} vert(s)",
            cell.0,
            cell.1,
            state.items.len(),
            baked.draws.last().map_or(0, |d| d.vertex_range.end),
        );
        world.cells.insert(cell, std::sync::Arc::new(baked));
        baked_regions += 1;
    }
    for (&instance, state) in wmos.iter_mut() {
        if !bake_due(state, world.wmos.contains_key(&instance), frame, now) {
            continue;
        }
        // An empty region is an unload: it costs nothing to publish and deferring one would leave
        // dead geometry on screen, so removals are never budgeted.
        if state.items.is_empty() {
            state.dirty = false;
            world.wmos.remove(&instance);
            continue;
        }
        if yields(t0.elapsed(), baked_regions, now, state, frame) {
            yielded += 1;
            continue;
        }
        state.dirty = false;
        // The group joins the key: the PVS selects per group, so a run must not cross one.
        state.items.sort_by_key(|i| {
            (
                (u8::from(i.cutout) << 1) | u8::from(i.material.two_sided),
                i.texture,
                i.wmo.as_ref().map_or(0, |w| w.group),
            )
        });
        let baked = bake_cell(&state.items, &mut meshes);
        debug!(
            "static-gx: wmo {instance} baked — {} item(s), {} group(s), {} vert(s)",
            state.items.len(),
            baked.groups.len(),
            baked.draws.last().map_or(0, |d| d.vertex_range.end),
        );
        world.wmos.insert(instance, std::sync::Arc::new(baked));
        baked_regions += 1;
    }
    // Prop regions: the referrer set is the selection key, and the draw carries the set list.
    for (&instance, state) in props.iter_mut() {
        if !bake_due(state, world.props.contains_key(&instance), frame, now) {
            continue;
        }
        // An empty region is an unload: it costs nothing to publish and deferring one would leave
        // dead geometry on screen, so removals are never budgeted.
        if state.items.is_empty() {
            state.dirty = false;
            world.props.remove(&instance);
            continue;
        }
        if yields(t0.elapsed(), baked_regions, now, state, frame) {
            yielded += 1;
            continue;
        }
        state.dirty = false;
        state.items.sort_by_key(|i| {
            (
                (u8::from(i.cutout) << 1) | u8::from(i.material.two_sided),
                i.texture,
                i.prop.as_ref().map_or(0, |p| p.set),
            )
        });
        let mut baked = bake_cell(&state.items, &mut meshes);
        baked.sets = state.sets.clone();
        debug!(
            "static-gx: props {instance} baked — {} item(s), {} set(s), {} vert(s)",
            state.items.len(),
            baked.sets.len(),
            baked.draws.last().map_or(0, |d| d.vertex_range.end),
        );
        world.props.insert(instance, std::sync::Arc::new(baked));
        baked_regions += 1;
    }
    if yielded > 0 {
        debug!(
            "static-gx: {baked_regions} region(s) baked in {:.1} ms, {yielded} held for the next \
             flush (WOW_GX_BAKE_MS)",
            t0.elapsed().as_secs_f32() * 1000.0,
        );
    }
}

/// Whether a dirty region bakes now: after the short quiet window first, the long one once
/// published, at the age cap, or on `now` ([`StaticGx::flush_now`]).
fn bake_due(state: &super::GxCell, published: bool, frame: u32, now: bool) -> bool {
    if !state.dirty {
        return false;
    }
    if now {
        return true;
    }
    let window = if published {
        REBAKE_FRAMES
    } else {
        IDLE_FRAMES
    };
    frame.wrapping_sub(state.last_change) >= window
        || frame.wrapping_sub(state.dirty_since) >= MAX_DIRTY_FRAMES
}

/// Remap each fader's kill targets to the post-sort item order and mark the bitmap stale. The
/// scan runs next in the same chain, so no frame draws with a previous bake's indices.
fn remap_fader_items(state: &mut super::GxCell) {
    if state.faders.is_empty() {
        return;
    }
    for f in state.faders.values_mut() {
        f.items.clear();
    }
    for (idx, item) in state.items.iter().enumerate() {
        if let Some(uid) = item.fader {
            if let Some(f) = state.faders.get_mut(&uid) {
                f.items
                    .push(u16::try_from(idx).expect("gx cell under u16 items"));
            }
        }
    }
    state.bits_stale = true;
}

/// Bake one cell's or region's recentred mesh, per-item draws and per-selection-key bounds.
fn bake_cell(items: &[GxItem], meshes: &mut Assets<Mesh>) -> render::GxCellDraw {
    use bevy::math::DVec3;
    // World positions stay f64 until recentred: an f32 coordinate near 9,000 yd rounds by up to
    // ~0.0005 yd, half an indoor pixel, which would shift every interpolant.
    let mut positions64: Vec<DVec3> = Vec::new();
    let mut normals: Vec<[f32; 3]> = Vec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    let mut colors: Vec<[f32; 4]> = Vec::new();
    let mut words: Vec<u32> = Vec::new();
    let mut anchors: Vec<[f32; 3]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    let mut draws: Vec<render::GxItemDraw> = Vec::new();
    let (mut mn, mut mx) = (DVec3::splat(f64::MAX), DVec3::splat(f64::MIN));
    let mut group_bounds: Vec<(u16, DVec3, DVec3)> = Vec::new();
    let mut item_bounds: Vec<(DVec3, DVec3)> = Vec::with_capacity(items.len());
    for (item_idx, item) in items.iter().enumerate() {
        let sub = &item.geometry;
        let base = u32::try_from(positions64.len()).expect("gx cell under u32 vertices");
        // Low 16 bits: the item index, which the render side's record table maps to a layer.
        let has_vc = sub.vertex_colors.len() == sub.positions.len();
        // High 16 bits: the material's shared surface bits, plus what the mesh and texture say.
        let word_flags = u32::try_from(item_idx).expect("gx cell under u16 items")
            | surface_bits::shared_bits(&item.material)
            | (u32::from(item.wrap_x) * surface_bits::WRAP_U)
            | (u32::from(item.wrap_y) * surface_bits::WRAP_V)
            | (u32::from(item.texture.is_some()) * surface_bits::TEXTURED)
            | (u32::from(has_vc) * surface_bits::HAS_VERTEX_COLOR);
        let anchor = item.transform.translation;
        let rot = item.transform.rotation;
        // Scale, rotate, translate, as the placement transform does. Normals take the rotation
        // alone (placement scale is uniform); a zero normal stays zero for `wow_normalize`.
        let rot64 = rot.as_dquat();
        let scale64 = item.transform.scale.as_dvec3();
        let t64 = item.transform.translation.as_dvec3();
        let has_normals = sub.normals.len() == sub.positions.len();
        let (mut gmn, mut gmx) = (DVec3::splat(f64::MAX), DVec3::splat(f64::MIN));
        for (vi, p) in sub.positions.iter().enumerate() {
            let w = rot64 * (wow_to_bevy(*p).as_dvec3() * scale64) + t64;
            mn = mn.min(w);
            mx = mx.max(w);
            gmn = gmn.min(w);
            gmx = gmx.max(w);
            positions64.push(w);
            let n = if has_normals {
                (rot * wow_to_bevy(sub.normals[vi])).normalize_or_zero()
            } else {
                Vec3::Y
            };
            normals.push(n.to_array());
            uvs.push(*sub.uvs.get(vi).unwrap_or(&[0.0, 0.0]));
            // MOCV or the baked constant tint, raw as on the entity mesh; white where none.
            colors.push(if has_vc {
                sub.vertex_colors[vi]
            } else {
                [1.0, 1.0, 1.0, 1.0]
            });
            words.push(word_flags);
            anchors.push(anchor.to_array());
        }
        item_bounds.push((gmn, gmx));
        // The selection key: a WMO item's group or a prop item's referrer set, selected alike.
        let sel_group = item
            .wmo
            .as_ref()
            .map(|w| w.group)
            .or(item.prop.as_ref().map(|p| p.set));
        if let Some(g) = sel_group {
            match group_bounds.iter_mut().find(|(gb, _, _)| *gb == g) {
                Some((_, bmn, bmx)) => {
                    *bmn = bmn.min(gmn);
                    *bmx = bmx.max(gmx);
                }
                None => group_bounds.push((g, gmn, gmx)),
            }
        }
        let start = u32::try_from(indices.len()).expect("gx cell under u32 indices");
        indices.extend(sub.indices.iter().map(|i| base + i));
        draws.push(render::GxItemDraw {
            index_range: start..u32::try_from(indices.len()).unwrap(),
            texture: item.texture,
            normal: item.normal,
            cutout: item.cutout,
            two_sided: item.material.two_sided,
            vertex_range: base..u32::try_from(positions64.len()).unwrap(),
            group: sel_group,
            order: item.material.coplanar_layer,
            // The glow's authored bytes (the record holds them over 255).
            sidn: item
                .material
                .emission
                .map(|c| (c * 255.0).round().clamp(0.0, 255.0) as u8),
        });
    }
    // The shader rebuilds world = v + origin. The origin is the f32-rounded centre and the
    // subtraction runs in f64 against it, so only the small recentred value is quantized.
    let center = (mn + mx) * 0.5;
    let origin = center.as_vec3();
    let origin64 = origin.as_dvec3();
    let positions: Vec<[f32; 3]> = positions64
        .iter()
        .map(|w| (*w - origin64).as_vec3().to_array())
        .collect();
    let mut mesh = renderer_feeder::RendererFeeder::mesh_new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    );
    renderer_feeder::RendererFeeder::mesh_insert_attribute(
        &mut mesh,
        Mesh::ATTRIBUTE_POSITION,
        positions,
    );
    renderer_feeder::RendererFeeder::mesh_insert_attribute(
        &mut mesh,
        Mesh::ATTRIBUTE_NORMAL,
        normals,
    );
    renderer_feeder::RendererFeeder::mesh_insert_attribute(&mut mesh, Mesh::ATTRIBUTE_UV_0, uvs);
    renderer_feeder::RendererFeeder::mesh_insert_attribute(
        &mut mesh,
        Mesh::ATTRIBUTE_COLOR,
        colors,
    );
    renderer_feeder::RendererFeeder::mesh_insert_attribute(&mut mesh, ATTRIBUTE_GX_WORD, words);
    renderer_feeder::RendererFeeder::mesh_insert_attribute(&mut mesh, ATTRIBUTE_GX_ANCHOR, anchors);
    renderer_feeder::RendererFeeder::mesh_insert_indices(&mut mesh, Indices::U32(indices));
    // All-zero; the flush marks a fader cell `bits_stale`, so the scan fills it before publish.
    let killed = vec![0u64; draws.len().div_ceil(64)];
    render::GxCellDraw {
        mesh: meshes.add(mesh),
        origin,
        aabb: renderer_feeder::RendererFeeder::aabb_from_min_max(
            (mn - origin64).as_vec3(),
            (mx - origin64).as_vec3(),
        ),
        draws,
        groups: group_bounds
            .into_iter()
            .map(|(g, bmn, bmx)| {
                (
                    g,
                    renderer_feeder::RendererFeeder::aabb_from_min_max(
                        (bmn - origin64).as_vec3(),
                        (bmx - origin64).as_vec3(),
                    ),
                )
            })
            .collect(),
        sets: Vec::new(), // filled by the flush for a prop region
        casters: items
            .iter()
            .zip(item_bounds)
            .map(|(item, (low, high))| render::GxCasterItem {
                object: item.object.clone(),
                transform: item.transform,
                local_aabb: item.local_aabb,
                cutout: item.cutout,
                leaf: item.texture_handle.clone().filter(|_| item.cutout),
                texture: item.texture,
                material: item.material,
                bounds: ((low - origin64).as_vec3(), (high - origin64).as_vec3()),
            })
            .collect(),
        killed,
        killed_rev: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::super::testkit::{batch, batch_of, object, tri};
    use super::super::GxWmoBatch;
    use super::*;
    use formats::{ModelBlend, RenderSubmesh, WmoBatchClass};
    use std::sync::Arc;

    #[test]
    fn the_decline_census_prints_once_a_burst_settles() {
        let mut gx = StaticGx::default();
        let mut frame = 0u32;
        let tick = |gx: &mut StaticGx, frame: &mut u32| {
            *frame += 1;
            census_declines(gx, *frame);
        };
        for _ in 0..10 {
            gx.declined[3] += 1;
            tick(&mut gx, &mut frame);
        }
        assert_eq!(gx.declined_logged, [0; 4], "a moving count stays quiet");
        for _ in 0..CENSUS_SETTLE_FRAMES {
            tick(&mut gx, &mut frame);
        }
        assert_eq!(gx.declined_logged[3], 10, "the settled total reports");
        let logged = gx.declined_logged;
        for _ in 0..CENSUS_SETTLE_FRAMES * 2 {
            tick(&mut gx, &mut frame);
        }
        assert_eq!(gx.declined_logged, logged, "…once, not every frame after");
        for _ in 0..CENSUS_MAX_HOLD_FRAMES + 1 {
            gx.declined[3] += 1;
            tick(&mut gx, &mut frame);
        }
        assert!(
            gx.declined_logged[3] > 10,
            "a count that never settles still reports"
        );
    }

    #[test]
    fn a_map_change_resets_the_census() {
        let mut gx = StaticGx::default();
        let g = tri([0.0; 3]);
        assert!(gx.divert(batch(&g, Vec3::ZERO, None, ModelBlend::Opaque)));
        gx.tally_prop_declined(false);
        assert_eq!((gx.accepted, gx.declined[2]), (1, 1));
        gx.clear();
        assert_eq!((gx.accepted, gx.declined[2]), (0, 0), "a fresh world");
    }

    #[test]
    fn the_bake_waits_short_first_and_long_after() {
        let mut state = super::super::GxCell::default();
        assert!(
            !bake_due(&state, false, 100, false),
            "clean cells are never due"
        );
        state.dirty = true;
        state.dirty_since = 0;
        state.last_change = 0;
        assert!(!bake_due(&state, false, IDLE_FRAMES - 1, false));
        assert!(
            bake_due(&state, false, IDLE_FRAMES, false),
            "first bake: short window"
        );
        assert!(
            !bake_due(&state, true, IDLE_FRAMES, false),
            "published: short is not enough"
        );
        assert!(!bake_due(&state, true, REBAKE_FRAMES - 1, false));
        assert!(
            bake_due(&state, true, REBAKE_FRAMES, false),
            "published: long window"
        );
        state.last_change = IDLE_FRAMES;
        assert!(
            !bake_due(&state, false, IDLE_FRAMES, false),
            "still quiet-timing"
        );
        assert!(
            bake_due(&state, false, IDLE_FRAMES, true),
            "flush_now: due now"
        );
        assert!(bake_due(&state, true, IDLE_FRAMES, true), "…published too");
        state.dirty = false;
        assert!(
            !bake_due(&state, false, IDLE_FRAMES, true),
            "flush_now still bakes nothing that is not dirty"
        );
        state.dirty = true;
        state.last_change = 0;
        // Changed this very frame, never quiet: the age cap still bakes it.
        state.last_change = MAX_DIRTY_FRAMES;
        assert!(bake_due(&state, true, MAX_DIRTY_FRAMES, false));
    }

    #[test]
    fn the_budget_defers_a_bake_and_never_a_rule() {
        // `yields` reads `dirty_since` alone, and a default cell's is 0: dirty since the epoch.
        let state = super::super::GxCell::default();
        let spent = BAKE_BUDGET + Duration::from_millis(1);
        assert!(
            !yields(Duration::ZERO, 1, false, &state, 1),
            "inside the budget nothing is held back"
        );
        assert!(
            yields(spent, 1, false, &state, 1),
            "past it, with a region already baked this flush, the next one waits"
        );
        assert!(
            !yields(spent, 0, false, &state, 1),
            "a flush always bakes its first region, however far past the budget it lands"
        );
        assert!(
            !yields(spent, 1, true, &state, 1),
            "flush_now asked for the whole flush and gets it"
        );
        assert!(
            !yields(spent, 1, false, &state, MAX_DIRTY_FRAMES),
            "the age cap outranks the budget: the backstop stays absolute"
        );
    }

    #[test]
    fn a_quiet_cell_bakes_sorted_contiguous_draws() {
        let mut gx = StaticGx::default();
        let g = tri([10.0, 0.0, 10.0]);
        // A cutout item pushed first must sort after the two opaque items.
        let mut cut = batch(&g, Vec3::new(5.0, 0.0, 5.0), None, ModelBlend::AlphaTest);
        cut.material.unlit = true;
        assert!(gx.divert(cut));
        assert!(gx.divert(batch(
            &g,
            Vec3::new(6.0, 0.0, 6.0),
            None,
            ModelBlend::Opaque
        )));
        assert!(gx.divert(batch(
            &g,
            Vec3::new(7.0, 0.0, 7.0),
            None,
            ModelBlend::Opaque
        )));
        let mut meshes = Assets::<Mesh>::default();
        let state = gx.cells.get_mut(&(0, 0)).unwrap();
        state.items.sort_by_key(|i| {
            (
                (u8::from(i.cutout) << 1) | u8::from(i.material.two_sided),
                i.texture,
            )
        });
        let baked = bake_cell(&state.items, &mut meshes);
        assert_eq!(baked.draws.len(), 3);
        assert!(!baked.draws[0].cutout && !baked.draws[1].cutout);
        assert!(baked.draws[2].cutout, "the cutout item sorted last");
        assert_eq!(baked.draws[0].index_range, 0..3);
        assert_eq!(baked.draws[1].index_range, 3..6);
        assert_eq!(baked.draws[2].index_range, 6..9);
        let mesh = meshes.get(&baked.mesh).unwrap();
        let Some(bevy::mesh::VertexAttributeValues::Uint32(words)) =
            renderer_feeder::RendererFeeder::mesh_attribute(mesh, ATTRIBUTE_GX_WORD)
        else {
            panic!("gx word attribute missing")
        };
        // The low bits carry the bake-order index; the cutout item (index 2) carries UNLIT.
        assert_eq!(words[0] & 0xffff, 0);
        assert_eq!(words[3] & 0xffff, 1);
        assert_eq!(words[6] & 0xffff, 2);
        assert_ne!(words[6] & surface_bits::UNLIT, 0);
        assert_eq!(words[0] & surface_bits::UNLIT, 0);
        assert!(Vec3::from(baked.aabb.center).length() < 1e-4);
        assert!(baked.origin.length() > 1.0);
    }

    #[test]
    fn the_remap_names_each_faders_post_sort_items() {
        let mut gx = StaticGx::default();
        let g = tri([0.0; 3]);
        let seed = || super::super::GxFadeSeed {
            radius: 0.4,
            local_center: Vec3::ZERO,
            stat_mesh: Handle::default(),
            aabb: None,
            cutout: Handle::default(),
            blend: Handle::default(),
        };
        let (p1, p2) = (object(1), object(2));
        // Placement 1: a cutout batch (sorts last) and an opaque batch (sorts first)…
        let mut b = batch_of(
            &p1,
            &g,
            Vec3::new(1.0, 0.0, 1.0),
            None,
            ModelBlend::AlphaTest,
        );
        b.fade = Some(seed());
        assert!(gx.divert(b));
        let mut b = batch_of(&p1, &g, Vec3::new(1.0, 0.0, 1.0), None, ModelBlend::Opaque);
        b.fade = Some(seed());
        assert!(gx.divert(b));
        // …a never-fade opaque batch between them, and placement 2's opaque batch.
        assert!(gx.divert(batch(
            &g,
            Vec3::new(2.0, 0.0, 2.0),
            None,
            ModelBlend::Opaque
        )));
        let mut b = batch_of(&p2, &g, Vec3::new(3.0, 0.0, 3.0), None, ModelBlend::Opaque);
        b.fade = Some(seed());
        assert!(gx.divert(b));
        let state = gx.cells.get_mut(&(0, 0)).unwrap();
        state.items.sort_by_key(|i| {
            (
                (u8::from(i.cutout) << 1) | u8::from(i.material.two_sided),
                i.texture,
            )
        });
        remap_fader_items(state);
        assert!(state.bits_stale, "the same-frame scan rebuilds the bitmap");
        let f1 = &state.faders[&1].items;
        let f2 = &state.faders[&2].items;
        assert_eq!(f1.len(), 2);
        assert!(f1.contains(&3), "the cutout batch sorted to the tail");
        assert_eq!(f2.len(), 1);
        assert!(!f2.iter().any(|i| f1.contains(i)), "no shared kill targets");
        let claimed: usize = f1.len() + f2.len();
        assert_eq!(state.items.len() - claimed, 1);
    }

    #[test]
    fn a_wmo_batch_diverts_by_instance_and_bakes_group_ranges() {
        let mut gx = StaticGx::default();
        let g = tri([0.0; 3]);
        let instance = Entity::PLACEHOLDER;
        // A WMO batch as the feeder hands it over: the group, and its material described.
        let wmo = |at: Vec3, group: u16, class: Option<WmoBatchClass>, interior: bool| {
            let mut b = batch(&g, at, None, ModelBlend::Opaque);
            b.wmo = Some(GxWmoBatch { instance, group });
            b.material = crate::wow_material::describe(&crate::wow_material::WowBatch {
                wmo: true,
                interior,
                wmo_class: class,
                sidn: Some([10, 20, 30]),
                window: true,
                batch_order: group + 1,
                ..Default::default()
            });
            b
        };
        // An INT batch of group 2, pushed first…
        assert!(gx.divert(wmo(
            Vec3::new(1.0, 0.0, 1.0),
            2,
            Some(WmoBatchClass::Int),
            true
        )));
        // …a TRANS batch of group 1, same bucket and texture, which the sort must bring first…
        assert!(gx.divert(wmo(
            Vec3::new(2.0, 0.0, 2.0),
            1,
            Some(WmoBatchClass::Trans),
            true
        )));
        // …and an exterior-law batch of group 2, which sorts beside the first.
        assert!(gx.divert(wmo(Vec3::new(3.0, 0.0, 3.0), 2, None, false)));
        assert!(gx.cells.is_empty(), "WMO items never land in cells");
        let state = gx.wmos.get_mut(&instance).expect("the instance's region");
        state.items.sort_by_key(|i| {
            (
                (u8::from(i.cutout) << 1) | u8::from(i.material.two_sided),
                i.texture,
                i.wmo.as_ref().map_or(0, |w| w.group),
            )
        });
        let mut meshes = Assets::<Mesh>::default();
        let baked = bake_cell(&state.items, &mut meshes);
        assert_eq!(
            baked.draws.iter().map(|d| d.group).collect::<Vec<_>>(),
            vec![Some(1), Some(2), Some(2)]
        );
        assert_eq!(baked.draws[0].index_range, 0..3);
        assert_eq!(baked.draws[2].index_range, 6..9);
        let mut groups: Vec<u16> = baked.groups.iter().map(|(g, _)| *g).collect();
        groups.sort_unstable();
        assert_eq!(groups, vec![1, 2]);
        assert_eq!(baked.draws[0].order, 2); // group 1's batch_order = group + 1
        assert_eq!(baked.draws[0].sidn, [10, 20, 30]);
        let mesh = meshes.get(&baked.mesh).unwrap();
        let Some(bevy::mesh::VertexAttributeValues::Uint32(words)) =
            renderer_feeder::RendererFeeder::mesh_attribute(mesh, ATTRIBUTE_GX_WORD)
        else {
            panic!("gx word attribute missing")
        };
        let w_trans = words[baked.draws[0].vertex_range.start as usize];
        let w_int = words[baked.draws[1].vertex_range.start as usize];
        let w_ext = words[baked.draws[2].vertex_range.start as usize];
        for w in [w_trans, w_int, w_ext] {
            assert_ne!(w & surface_bits::BAKED_LIGHT, 0);
            assert_ne!(w & surface_bits::BLOOM_WINDOW, 0);
            assert_eq!(
                w & surface_bits::HAS_VERTEX_COLOR,
                0,
                "the fixture authors no colours"
            );
        }
        assert_ne!(w_trans & surface_bits::EMIT_VERTEX_ALPHA, 0);
        assert_ne!(w_int & surface_bits::EMIT_NONE, 0);
        assert_eq!(
            w_ext & (surface_bits::EMIT_NONE | surface_bits::EMIT_VERTEX_ALPHA),
            0
        );
        assert_ne!(w_trans & surface_bits::INDOORS, 0);
        assert_eq!(w_ext & surface_bits::INDOORS, 0);
        let Some(bevy::mesh::VertexAttributeValues::Float32x4(colors)) =
            renderer_feeder::RendererFeeder::mesh_attribute(mesh, Mesh::ATTRIBUTE_COLOR)
        else {
            panic!("gx colour attribute missing")
        };
        assert_eq!(colors[0], [1.0, 1.0, 1.0, 1.0]);
        gx.clear();
        assert!(gx.wmos.is_empty());
    }

    #[test]
    fn a_prop_region_bakes_set_ranges_and_the_interior_word() {
        let mut gx = StaticGx::default();
        let g = tri([0.0; 3]);
        let instance = Entity::PLACEHOLDER;
        let rooms_a: Arc<[u16]> = Arc::from([3u16].as_slice());
        let rooms_b: Arc<[u16]> = Arc::from([5u16, 8].as_slice());
        let mk = |at: Vec3, groups: &Arc<[u16]>, interior: bool| {
            let mut b = batch(&g, at, None, ModelBlend::Opaque);
            b.prop = Some(super::super::GxPropBatch {
                instance,
                groups: Arc::clone(groups),
            });
            b.material.indoors = interior;
            b
        };
        // Set B arrives first, so the dedup gives B index 0 and A index 1.
        assert!(gx.divert(mk(Vec3::new(1.0, 0.0, 1.0), &rooms_b, true)));
        assert!(gx.divert(mk(Vec3::new(2.0, 0.0, 2.0), &rooms_a, false)));
        assert!(gx.divert(mk(Vec3::new(3.0, 0.0, 3.0), &rooms_b, true)));
        let state = gx.props.get_mut(&instance).expect("the instance's region");
        state.items.sort_by_key(|i| {
            (
                (u8::from(i.cutout) << 1) | u8::from(i.material.two_sided),
                i.texture,
                i.prop.as_ref().map_or(0, |p| p.set),
            )
        });
        let mut meshes = Assets::<Mesh>::default();
        let baked = bake_cell(&state.items, &mut meshes);
        assert_eq!(
            baked.draws.iter().map(|d| d.group).collect::<Vec<_>>(),
            vec![Some(0), Some(0), Some(1)]
        );
        let mut sets: Vec<u16> = baked.groups.iter().map(|(s, _)| *s).collect();
        sets.sort_unstable();
        assert_eq!(sets, vec![0, 1]);
        // Interior: INTERIOR without WMO. Exterior: no INTERIOR bit.
        let mesh = meshes.get(&baked.mesh).unwrap();
        let Some(bevy::mesh::VertexAttributeValues::Uint32(words)) =
            renderer_feeder::RendererFeeder::mesh_attribute(mesh, ATTRIBUTE_GX_WORD)
        else {
            panic!("gx word attribute missing")
        };
        let w_int = words[baked.draws[0].vertex_range.start as usize];
        let w_ext = words[baked.draws[2].vertex_range.start as usize];
        assert_ne!(w_int & surface_bits::INDOORS, 0);
        assert_eq!(
            w_int & surface_bits::BAKED_LIGHT,
            0,
            "a prop item never takes the WMO lane"
        );
        assert_eq!(w_ext & surface_bits::INDOORS, 0);
    }

    /// Raw, as `model.rs` inserts `vertex_colors` on the entity mesh.
    #[test]
    fn authored_vertex_colours_bake_raw_and_set_the_bit() {
        let mut gx = StaticGx::default();
        let g = Arc::new(RenderSubmesh {
            positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            normals: vec![[0.0, 0.0, 1.0]; 3],
            uvs: vec![[0.0, 0.0]; 3],
            indices: vec![0, 1, 2],
            vertex_colors: vec![[0.25, 0.5, 0.75, 0.5]; 3],
            ..Default::default()
        });
        assert!(gx.divert(batch(&g, Vec3::ZERO, None, ModelBlend::Opaque)));
        let mut meshes = Assets::<Mesh>::default();
        let baked = bake_cell(&gx.cells[&(0, 0)].items, &mut meshes);
        let mesh = meshes.get(&baked.mesh).unwrap();
        let Some(bevy::mesh::VertexAttributeValues::Uint32(words)) =
            renderer_feeder::RendererFeeder::mesh_attribute(mesh, ATTRIBUTE_GX_WORD)
        else {
            panic!("gx word attribute missing")
        };
        assert_ne!(words[0] & surface_bits::HAS_VERTEX_COLOR, 0);
        assert_eq!(
            words[0] & surface_bits::BAKED_LIGHT,
            0,
            "a cell item takes no WMO lane"
        );
        let Some(bevy::mesh::VertexAttributeValues::Float32x4(colors)) =
            renderer_feeder::RendererFeeder::mesh_attribute(mesh, Mesh::ATTRIBUTE_COLOR)
        else {
            panic!("gx colour attribute missing")
        };
        assert_eq!(colors[1], [0.25, 0.5, 0.75, 0.5]);
    }
}
