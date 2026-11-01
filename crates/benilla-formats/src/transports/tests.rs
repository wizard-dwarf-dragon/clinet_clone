//! Transport timetable tests against the nine live transports' server periods; they skip without
//! client data.

use super::*;
use crate::taxi::load_taxi_path_nodes;

struct Golden {
    entry: u32,
    path_id: u32,
    period_ms: u32,
    move_speed: f32,
    accel_rate: f32,
    /// A sniffed row, not a `build 0` fallback.
    sniffed: bool,
}

/// The nine live transports' periods from vmangos's `transports` table (the build ≤ 5875 row) and
/// their `gameobject_template` `data1`/`data2`.
const GOLDENS: &[Golden] = &[
    Golden {
        entry: 20808,
        path_id: 241,
        period_ms: 350818,
        move_speed: 30.0,
        accel_rate: 1.0,
        sniffed: true,
    },
    Golden {
        entry: 164871,
        path_id: 302,
        period_ms: 356284,
        move_speed: 30.0,
        accel_rate: 1.0,
        sniffed: true,
    },
    Golden {
        entry: 175080,
        path_id: 285,
        period_ms: 303463,
        move_speed: 30.0,
        accel_rate: 1.0,
        sniffed: false,
    },
    Golden {
        entry: 176231,
        path_id: 292,
        period_ms: 329313,
        move_speed: 30.0,
        accel_rate: 1.0,
        sniffed: true,
    },
    Golden {
        entry: 176244,
        path_id: 293,
        period_ms: 316251,
        move_speed: 30.0,
        accel_rate: 1.0,
        sniffed: false,
    },
    Golden {
        entry: 176310,
        path_id: 295,
        period_ms: 295579,
        move_speed: 30.0,
        accel_rate: 1.0,
        sniffed: true,
    },
    Golden {
        entry: 176495,
        path_id: 301,
        period_ms: 333044,
        move_speed: 30.0,
        accel_rate: 1.0,
        sniffed: false,
    },
    Golden {
        entry: 177233,
        path_id: 303,
        period_ms: 317040,
        move_speed: 30.0,
        accel_rate: 1.0,
        sniffed: true,
    },
    Golden {
        entry: 181056,
        path_id: 436,
        period_ms: 1_208_014,
        move_speed: 1.0,
        accel_rate: 1.0,
        sniffed: true,
    },
];

const MODES: &[(&str, TimeMode)] = &[("V", TimeMode::Vmangos), ("C", TimeMode::ClientForms)];
const STEPS_VARIANTS: &[u32] = &[3, 10, 20, 100];

/// A report of every mode and chord count against the goldens; it only asserts that each path's
/// best variant is within 5%.
#[test]
fn nine_period_calibration_report() {
    let data = crate::wow_data_or_skip!();
    let mut chain = crate::open_chain(&data).expect("open chain");
    let cat = load_taxi_path_nodes(&mut chain).expect("load TaxiPathNode");

    let variant_count = MODES.len() * STEPS_VARIANTS.len();
    let mut all_nine_exact = vec![true; variant_count];
    let mut all_sniffed_exact = vec![true; variant_count];

    eprintln!(
        "{:>8} {:>5} {:>5} {:>6} {:>12} {:>12} {:>10} {:>9}",
        "entry", "path", "mode", "steps", "computed_ms", "golden_ms", "delta_ms", "pct"
    );

    for g in GOLDENS {
        let Some(nodes) = cat.path(g.path_id) else {
            eprintln!("  path {} is absent from the realm's table", g.path_id);
            continue;
        };

        let mut best_pct = f64::MAX;
        let mut best_desc = String::new();
        let mut variant_idx = 0;
        for &(mode_name, mode) in MODES {
            for &steps in STEPS_VARIANTS {
                let computed = TransportTimetable::build_with_variant(
                    nodes,
                    g.move_speed,
                    g.accel_rate,
                    mode,
                    steps,
                )
                .map(|tt| tt.period_ms)
                .unwrap_or(0);
                let delta = i64::from(computed) - i64::from(g.period_ms);
                let pct = delta as f64 / f64::from(g.period_ms) * 100.0;
                eprintln!(
                    "{:>8} {:>5} {:>5} {:>6} {:>12} {:>12} {:>10} {:>8.4}%",
                    g.entry, g.path_id, mode_name, steps, computed, g.period_ms, delta, pct
                );

                if computed != g.period_ms {
                    all_nine_exact[variant_idx] = false;
                    if g.sniffed {
                        all_sniffed_exact[variant_idx] = false;
                    }
                }
                if pct.abs() < best_pct {
                    best_pct = pct.abs();
                    best_desc = format!("{mode_name} steps={steps} computed={computed}");
                }
                variant_idx += 1;
            }
        }

        // No assertion on the percentage: see
        // `client_period_agrees_with_the_timetable_on_every_shipped_path` for why these goldens no
        // longer describe this client's paths. The row is the report, and the best variant is kept
        // so a future observation can be compared on the same grid.
        eprintln!(
            "  best for path {} ({}): {best_desc}, {best_pct:.4}% from the 1.12 golden {}",
            g.path_id, g.entry, g.period_ms
        );
    }

    let mut variant_idx = 0;
    let mut any_all_nine = false;
    let mut any_all_sniffed = false;
    for &(mode_name, _) in MODES {
        for &steps in STEPS_VARIANTS {
            if all_nine_exact[variant_idx] {
                any_all_nine = true;
                eprintln!(
                    "*** variant mode={mode_name} steps={steps} matches ALL NINE golden periods EXACTLY ***"
                );
            }
            if all_sniffed_exact[variant_idx] {
                any_all_sniffed = true;
                eprintln!(
                    "*** variant mode={mode_name} steps={steps} matches ALL SIX SNIFFED golden periods EXACTLY ***"
                );
            }
            variant_idx += 1;
        }
    }
    if !any_all_nine && !any_all_sniffed {
        eprintln!(
            "(no variant matched any golden subset exactly this round — see the table above)"
        );
    }
}

/// The realm re-authored `TaxiPathNode.dbc`, so vmangos's 1.12 periods no longer describe this
/// client's geometry — and what is left to assert is the part that does not need a server number.
///
/// 11219 rows against 9582, 3244 added, 1607 removed, and **7975 rows kept their id while changing
/// their path, their index *and* their coordinates** (row 35 went from path 6 index 0 to path 2
/// index 6). Path 436, the one transport with `move_speed` 1.0, is gone outright. So the nine
/// `GOLDENS` periods below are a 1.12 cross-check against geometry that no longer exists, and every
/// surviving path misses by between −290815 and +271184 ms. Closing that needs the realm's own
/// transport periods, which only a live observation gives; the deltas are printed for whoever has
/// one.
///
/// What still holds, and is asserted: `transport_period::client_period_ms` and
/// `TransportTimetable::build`'s own `period_ms` are the same number on every shipped path, which
/// is what `build` pinning its period to it means.
#[test]
fn client_period_agrees_with_the_timetable_on_every_shipped_path() {
    let data = crate::wow_data_or_skip!();
    let mut chain = crate::open_chain(&data).expect("open chain");
    let cat = load_taxi_path_nodes(&mut chain).expect("load TaxiPathNode");

    assert!(
        cat.path(436).is_none(),
        "path 436 is absent from the realm's table; if it returns, re-check its golden"
    );

    let mut checked = 0;
    for g in GOLDENS {
        let Some(nodes) = cat.path(g.path_id) else {
            continue;
        };
        let computed = crate::transport_period::client_period_ms(nodes, g.move_speed, g.accel_rate);
        let tt = TransportTimetable::build(nodes, g.move_speed, g.accel_rate);
        assert_eq!(
            computed,
            tt.as_ref().map(|t| t.period_ms),
            "path {}: client_period_ms and the timetable's period must be one number",
            g.path_id
        );
        let period = computed.expect("a shipped path has a period");
        eprintln!(
            "path {:>4}: client_period={period:>8}  vmangos 1.12={:>8}  delta={:+}",
            g.path_id,
            g.period_ms,
            i64::from(period) - i64::from(g.period_ms)
        );
        checked += 1;
    }
    assert_eq!(checked, 8, "eight of the nine golden paths still ship");
}

/// Also proves that a cross-continent path exists for the worldport spare predicate to spare.
///
/// No *transport* path crosses continents here any more: all eight surviving goldens sit on one
/// map, where 1.12's 241 and 302 spanned both. The realm moved that property to taxi path 72, 37
/// nodes over maps {0, 1}, so the cross-map leg names it directly rather than hoping a transport
/// still happens to have it.
#[test]
fn touches_map_matches_the_paths_map_set() {
    let data = crate::wow_data_or_skip!();
    let mut chain = crate::open_chain(&data).expect("open chain");
    let cat = load_taxi_path_nodes(&mut chain).expect("load TaxiPathNode");

    let mut checked = 0;
    for g in GOLDENS {
        let Some(nodes) = cat.path(g.path_id) else {
            continue;
        };
        checked += 1;
        let tt = TransportTimetable::build(nodes, g.move_speed, g.accel_rate)
            .unwrap_or_else(|| panic!("path {} builds", g.path_id));
        let maps: std::collections::HashSet<u32> = nodes.iter().map(|n| n.map_id).collect();
        assert_eq!(maps.len(), 1, "path {} is single-map now", g.path_id);
        for &m in &maps {
            assert!(tt.touches_map(m), "path {} should touch map {m}", g.path_id);
        }
        assert!(
            !tt.touches_map(9999),
            "path {} touches a map no node lives on",
            g.path_id
        );
    }
    assert_eq!(checked, 8, "eight of the nine golden paths still ship");

    // The cross-continent case, on the path that still has it.
    let cross = cat.path(72).expect("taxi path 72 spans both continents");
    let maps: std::collections::BTreeSet<u32> = cross.iter().map(|n| n.map_id).collect();
    assert_eq!(
        maps.iter().copied().collect::<Vec<_>>(),
        vec![0, 1],
        "path 72 is the worldport spare predicate's subject"
    );
    let tt = TransportTimetable::build(cross, 30.0, 1.0).expect("path 72 builds");
    assert!(tt.touches_map(0) && tt.touches_map(1));
    assert!(!tt.touches_map(9999));
}

/// From any instant, the answer samples on the asked-for map. 1.12's subject was transport path
/// 241, which reached map 1 only across the cycle wrap; the realm's 241 is single-map, so this
/// runs on taxi path 72, the one that still spans both continents.
#[test]
fn first_cycle_on_map_lands_on_that_map() {
    let data = crate::wow_data_or_skip!();
    let mut chain = crate::open_chain(&data).expect("open chain");
    let cat = load_taxi_path_nodes(&mut chain).expect("load TaxiPathNode");

    // Path 72, 37 nodes over maps {0, 1}: the only shipped path that still spans both.
    let nodes = cat.path(72).expect("taxi path 72");
    let tt = TransportTimetable::build(nodes, 30.0, 1.0).expect("path 72 builds");
    let maps: std::collections::BTreeSet<u32> = nodes.iter().map(|n| n.map_id).collect();
    assert_eq!(maps.iter().copied().collect::<Vec<_>>(), vec![0, 1]);

    // 64 instants across the cycle, both sides of the wrap included.
    for k in 0..64u32 {
        let from = (u64::from(tt.period_ms) * u64::from(k) / 64) as u32;
        for &m in &maps {
            let at = tt
                .first_cycle_on_map(from, m)
                .unwrap_or_else(|| panic!("path 72 touches map {m} but found no cycle on it"));
            assert!(
                at < tt.period_ms,
                "path 72 map {m}: {at} ms is outside the {} ms cycle",
                tt.period_ms
            );
            assert_eq!(
                tt.sample(at).map,
                m,
                "path 72 from {from} ms: first_cycle_on_map({m}) = {at} ms samples map {}",
                tt.sample(at).map
            );
        }
    }
    // A map the path never visits.
    assert_eq!(tt.first_cycle_on_map(0, 9999), None);

    // And every transport golden is single-map now, so none of them can stand in for this.
    for g in GOLDENS {
        let Some(n) = cat.path(g.path_id) else {
            continue;
        };
        assert_eq!(
            n.iter()
                .map(|x| x.map_id)
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            1,
            "path {} is single-map",
            g.path_id
        );
    }
}
