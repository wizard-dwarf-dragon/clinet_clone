//! A MOCV one record short is still a bake: in 1.12's own `Undercity_144.wmo` (`patch.MPQ`) the
//! chunk that clamps to EOF is MOCV, 1159 of its declared 1160 bytes, and the reader pads its 289
//! colours to the 290 vertices. The chain's winning copy is the realm's whole file in
//! `patch-3.mpq`, so the tolerance is tested on `patch.MPQ` alone and the corpus test asks only
//! that every shipped MOCV comes back as a bake.

use benilla_formats::{parse_wmo_root, wmo_group_raw_colors, Chain};

/// (declared, present) byte lengths of the MOGP sub-chunk `tag`, the payload clamped to EOF.
fn subchunk(group: &[u8], tag: &[u8; 4]) -> Option<(usize, usize)> {
    let mogp_size =
        u32::from_le_bytes([group[0x10], group[0x11], group[0x12], group[0x13]]) as usize;
    let payload = group.get(0x14..(0x14 + mogp_size).min(group.len()))?;
    let mut off = 0x44usize;
    while off + 8 <= payload.len() {
        let size = u32::from_le_bytes([
            payload[off + 4],
            payload[off + 5],
            payload[off + 6],
            payload[off + 7],
        ]) as usize;
        let start = off + 8;
        let end = start.saturating_add(size);
        if &payload[off..off + 4] == tag {
            return Some((size, end.min(payload.len()).saturating_sub(start)));
        }
        off = end.min(payload.len());
        if off == payload.len() {
            break;
        }
    }
    None
}

/// The bake is the warm orange the reference renders, not the white of an absent bake.
#[test]
fn undercity_144_keeps_its_bake_despite_a_short_mocv() {
    let data = benilla_formats::wow_data_or_skip!();
    let reader = Chain::open(&data.join("patch.MPQ")).expect("open patch.MPQ alone");
    let g = reader
        .read("World\\wmo\\Lorderon\\Undercity\\Undercity_144.wmo")
        .expect("read 1.12's Undercity_144");

    let (movt_declared, _) = subchunk(&g, b"TVOM").expect("MOVT");
    let (mocv_declared, mocv_present) = subchunk(&g, b"VCOM").expect("MOCV");
    assert_eq!(movt_declared / 12, 290, "MOVT vertex count");
    assert_eq!(
        mocv_declared / 4,
        290,
        "MOCV declares one colour per vertex"
    );
    assert_eq!(
        mocv_present,
        mocv_declared - 1,
        "MOCV is exactly one byte short"
    );

    let raw = wmo_group_raw_colors(&g).expect("a one-record-short MOCV is still a bake");
    assert_eq!(
        raw.len(),
        290,
        "the buffer must come back parallel to the vertices"
    );
    // BGRA on disk.
    let [b, gr, r, _a] = raw[0];
    assert!(
        r > 200 && gr > 100 && gr < 200 && b < 120,
        "g144's bake should be warm orange, got rgb({r},{gr},{b})"
    );
}

/// Every group the chain wins that carries a MOCV yields a bake parallel to its vertices: a whole
/// MOCV, a one-record-short one padded, or the first of two (the Elunarian ruins in `patch-4.mpq`
/// and `patch-5.mpq` carry a second MOTV and MOCV, flags `0x1000000` and `0x2000000`, which 1.12
/// does not know).
#[test]
fn every_group_mocv_in_the_corpus_is_a_bake_parallel_to_its_vertices() {
    let data = benilla_formats::wow_data_or_skip!();
    let mut reader = Chain::open(&data).expect("open vanilla patch chain");
    let mut roots: Vec<String> = reader
        .list()
        .expect("list the patch chain")
        .into_iter()
        .map(|e| e.name)
        .filter(|n| {
            let l = n.to_ascii_lowercase();
            l.ends_with(".wmo")
                && !l
                    .trim_end_matches(".wmo")
                    .ends_with(|c: char| c.is_ascii_digit())
        })
        .collect();
    roots.sort();
    roots.dedup();

    let mut checked = 0u32;
    let mut unbaked: Vec<String> = Vec::new();
    for rp in &roots {
        let Ok(rb) = reader.read_file(rp) else {
            continue;
        };
        let Ok(root) = parse_wmo_root(&rb) else {
            continue;
        };
        let stem = rp.strip_suffix(".wmo").unwrap_or(rp).to_string();
        for gi in 0..root.group_count() {
            let path = format!("{stem}_{gi:03}.wmo");
            let Ok(g) = reader.read_file(&path) else {
                continue;
            };
            if g.len() < 0x14 {
                continue;
            }
            let (Some((movt, _)), Some(_)) = (subchunk(&g, b"TVOM"), subchunk(&g, b"VCOM")) else {
                continue; // no MOCV at all is normal (every exterior group)
            };
            checked += 1;
            if wmo_group_raw_colors(&g).map(|c| c.len()) != Some(movt / 12) {
                unbaked.push(path);
            }
        }
    }
    assert!(checked > 5000, "only {checked} groups carry a MOCV");
    assert!(
        unbaked.is_empty(),
        "{} of {checked} groups with a MOCV lost their bake: {:?}",
        unbaked.len(),
        &unbaked[..unbaked.len().min(10)]
    );
}
