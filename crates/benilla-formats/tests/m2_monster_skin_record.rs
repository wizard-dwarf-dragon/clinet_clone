//! What a creature-skin record (`Monster1/2/3`) carries in its own filename, and what the loader
//! may do with it.
//!
//! The slot exists so `CreatureDisplayInfo`'s skin variation can be dropped in at spawn. Where the
//! display has no variation for that index the record's own name is the only thing left — and this
//! realm's custom creatures and mounts rely on that. But the stock models leave whatever the
//! exporter left there, and a *junk* fallback is worse than none: a filled `texture` wins over the
//! slot downstream (`benilla_app::entities::display::skin_for`), so the display's real variation
//! would never go on.
//!
//! This measures both populations over the chain's winning copies, so the guard in
//! `m2_batches::monster_skin_name` is held to what the corpus actually holds rather than to a
//! guess.

use benilla_formats::{load_m2_mesh, Chain};
use benilla_m2::M2TextureType;

#[test]
fn a_monster_skin_record_is_kept_when_it_is_a_path_and_dropped_when_it_is_not() {
    let data = benilla_formats::wow_data_or_skip!();
    let mut chain = Chain::open(&data).expect("open vanilla patch chain");
    let mut paths: Vec<String> = chain
        .list()
        .expect("list the patch chain")
        .into_iter()
        .map(|e| e.name)
        .filter(|n| n.to_ascii_lowercase().ends_with(".m2"))
        .collect();
    paths.sort();
    paths.dedup();
    assert!(
        paths.len() > 5000,
        "expected the full M2 corpus, found {} files",
        paths.len()
    );

    // Phase one: who carries a name there at all. Parsing the header is far cheaper than building
    // every mesh in the corpus, and this is the only set the question is about.
    let mut paths_named: Vec<String> = Vec::new();
    let mut junk: Vec<(String, Vec<u8>)> = Vec::new();
    for p in &paths {
        let Ok(bytes) = chain.read_file(p) else {
            continue;
        };
        let Ok(fmt) = benilla_m2::parse_m2(&mut std::io::Cursor::new(bytes.as_slice())) else {
            continue;
        };
        for tex in &fmt.model().textures {
            if !matches!(
                tex.texture_type,
                M2TextureType::Monster1 | M2TextureType::Monster2 | M2TextureType::Monster3
            ) {
                continue;
            }
            let raw = tex.filename.string.to_bytes();
            if raw.is_empty() {
                continue;
            }
            let looks_like_a_path = raw.iter().all(|&c| (32..127).contains(&c))
                && raw.len() > 4
                && raw[raw.len() - 4..].eq_ignore_ascii_case(b".blp");
            if looks_like_a_path {
                paths_named.push(p.clone());
            } else {
                junk.push((p.clone(), raw.to_vec()));
            }
        }
    }

    // 26 on this chain's winning copies: the Crab, Scorpion, Crocodile, Thunder Lizard and
    // RavenLord mounts, the WC2 Death Knight, the Wizard Frog, the Worgen Demon Mage reaching for
    // the Felhound's skin, and the rest. A regression that dropped the fallback would leave every
    // one of them untextured wherever the display has no variation.
    assert!(
        paths_named.len() > 20,
        "expected this chain's custom models to bake a skin path in the record, found {}",
        paths_named.len()
    );

    // Phase two: a name that reads as a path reaches `texture` on a skin-less load.
    paths_named.sort();
    paths_named.dedup();
    let mut filled = 0u32;
    for p in &paths_named {
        let Ok(subs) = load_m2_mesh(&mut chain, p) else {
            continue;
        };
        if subs
            .iter()
            .any(|s| s.skin_slot.is_some() && s.texture.is_some())
        {
            filled += 1;
        }
    }
    assert_eq!(
        filled,
        paths_named.len() as u32,
        "{} of {} models with a baked skin path did not get it",
        paths_named.len() as u32 - filled,
        paths_named.len()
    );

    // And a name that does not read as a path never reaches `texture`. The stock leftovers all sit
    // in shadowed copies on this install, so this half may have no witness here — the synthetic
    // pair in `m2_batches::tests` covers it either way. Where there is a witness, it must hold.
    for (p, raw) in &junk {
        let Ok(subs) = load_m2_mesh(&mut chain, p) else {
            continue;
        };
        for sub in &subs {
            if sub.skin_slot.is_some() {
                assert!(
                    sub.texture.is_none(),
                    "{p}: a leftover record ({raw:?}) filled the skin slot with {:?}",
                    sub.texture
                );
            }
        }
    }
}
