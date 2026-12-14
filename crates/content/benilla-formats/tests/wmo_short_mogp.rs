//! A group WMO's MOGP runs to EOF, whatever size it declares.
//!
//! MOGP is a group file's last top-level chunk. Seven files in this realm's chain declare less
//! than they hold, which left their geometry sub-chunks as top-level siblings *after* the declared
//! payload: the parse answered a group with no vertices, no indices and no batches — a building
//! that draws nothing, with no error anywhere to say why.
//!
//! `wmo_chunk_overrun.rs` covers the other direction (Undercity_144 declares one byte *past* EOF)
//! and only asks for the MOGP header, which survives either way. This asks for the geometry.

use benilla_formats::Chain;
use benilla_wmo::{parse_wmo, ParsedWmo};

/// The seven: six Shadowmoon Slagpit groups declaring 0x40 against a 0x44 header, and a Westfall
/// house group declaring 0. All seven are the winning copy in this chain (`patch-3.mpq`).
#[test]
fn the_short_mogp_groups_in_the_chain_yield_their_geometry() {
    let data = benilla_formats::wow_data_or_skip!();
    let chain = Chain::open(&data).expect("open vanilla patch chain");

    let mut checked = 0u32;
    for name in [
        "World\\wmo\\Outland\\Shadowmoon\\Slagpit\\Shadowmoon_Slagpit01_000.wmo",
        "World\\wmo\\Outland\\Shadowmoon\\Slagpit\\Shadowmoon_Slagpit01_001.wmo",
        "World\\wmo\\Outland\\Shadowmoon\\Slagpit\\Shadowmoon_Slagpit01_002.wmo",
        "World\\wmo\\Outland\\Shadowmoon\\Slagpit\\Shadowmoon_Slagpit01_003.wmo",
        "World\\wmo\\Outland\\Shadowmoon\\Slagpit\\Shadowmoon_Slagpit01_004.wmo",
        "World\\wmo\\Outland\\Shadowmoon\\Slagpit\\Shadowmoon_Slagpit01_005.wmo",
        "HumanHouse\\WestfallHouse_MediumStraw_000.wmo",
    ] {
        let Ok(bytes) = chain.read(name) else {
            continue; // a realm that stops shipping one of these is not a failure here
        };
        // The premise: the declared MOGP size really is short of the payload.
        let declared = u32::from_le_bytes([bytes[0x10], bytes[0x11], bytes[0x12], bytes[0x13]]);
        assert!(
            &bytes[0x0c..0x10] == b"PGOM" && 0x14 + (declared as usize) < bytes.len(),
            "{name}: expected a MOGP declaring less than it holds"
        );
        let Ok(ParsedWmo::Group(g)) = parse_wmo(&mut std::io::Cursor::new(bytes.as_slice())) else {
            panic!("{name}: expected a group");
        };
        assert!(
            !g.vertex_positions.is_empty() && !g.vertex_indices.is_empty(),
            "{name}: parsed to an empty group ({} verts, {} indices)",
            g.vertex_positions.len(),
            g.vertex_indices.len()
        );
        checked += 1;
    }
    assert!(
        checked >= 6,
        "only {checked} of the seven were in the chain"
    );
}

/// The invariant the seven broke, over the whole corpus: a group file with real bytes in it parses
/// to real geometry. 0-byte and stub files ship in the corpus and are not groups with lost
/// geometry, so the floor is 1 KiB — every one of the seven is 32 KiB or more.
#[test]
fn no_substantial_group_wmo_parses_to_an_empty_group() {
    let data = benilla_formats::wow_data_or_skip!();
    let mut chain = Chain::open(&data).expect("open vanilla patch chain");
    let mut paths: Vec<String> = chain
        .list()
        .expect("list the patch chain")
        .into_iter()
        .map(|e| e.name)
        .filter(|n| n.to_ascii_lowercase().ends_with(".wmo"))
        .collect();
    paths.sort();
    paths.dedup();
    assert!(
        paths.len() > 5000,
        "expected the full WMO corpus, found {} files",
        paths.len()
    );

    let mut checked = 0u32;
    let mut empty: Vec<String> = Vec::new();
    for p in &paths {
        let Ok(b) = chain.read_file(p) else { continue };
        if b.len() < 1024 || b.len() < 16 || &b[12..16] != b"PGOM" {
            continue;
        }
        checked += 1;
        match parse_wmo(&mut std::io::Cursor::new(b.as_slice())) {
            Ok(ParsedWmo::Group(g)) if g.vertex_positions.is_empty() => empty.push(p.clone()),
            _ => {}
        }
    }
    assert!(checked > 3000, "only checked {checked} group files");
    assert!(
        empty.is_empty(),
        "{} of {checked} group files parsed to an empty group: {:?}",
        empty.len(),
        &empty[..empty.len().min(10)]
    );
}
