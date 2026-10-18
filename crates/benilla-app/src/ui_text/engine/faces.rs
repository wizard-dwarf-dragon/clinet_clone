//! Reading the client's own TTFs, and the one metric that has to come off the raw bytes.

use cosmic_text::FontSystem;

/// The four client TTFs, plain TTF in `fonts.MPQ`, read through the patch chain. Index 0, Friz
/// Quadrata, is the fallback face and is required.
pub(super) const CLIENT_FONTS: &[&str] = &[
    "Fonts\\FRIZQT__.TTF",
    "Fonts\\ARIALN.TTF",
    "Fonts\\MORPHEUS.TTF",
    "Fonts\\SKURRI.TTF",
];

/// The face's ascender as a fraction of the em, `hhea.asc / (hhea.asc + |hhea.desc|)`, off the raw
/// sfnt bytes. The reference puts the baseline at `cellTop + round(em · ratio)` (`[CGxFont+0x17c]`,
/// set at `0x5ca030`, reaching the placement kernel `0x5d1360` through `0x5ca160` and `0x5d1120`);
/// FreeType's scaled ascender (`asc/upem`: 0.965 for Friz, where this ratio is 0.794) is not on
/// that path.
pub(super) fn hhea_ascent_ratio(bytes: &[u8]) -> Option<f32> {
    let num = u16::from_be_bytes(bytes.get(4..6)?.try_into().ok()?) as usize;
    let (mut asc, mut desc) = (None, None);
    for i in 0..num {
        let rec = bytes.get(12 + 16 * i..12 + 16 * i + 16)?;
        let toff = u32::from_be_bytes(rec[8..12].try_into().ok()?) as usize;
        if &rec[0..4] == b"hhea" {
            asc = Some(i16::from_be_bytes(bytes.get(toff + 4..toff + 6)?.try_into().ok()?) as f32);
            desc = Some(i16::from_be_bytes(bytes.get(toff + 6..toff + 8)?.try_into().ok()?) as f32);
        }
    }
    let (asc, desc) = (asc?, desc?);
    // The denominator is narrowed to f32 as the reference does (`fstp m32` at `0x5ca0be`); the
    // callers floor `em · ratio + 0.5`.
    let denom = asc + desc.abs();
    (denom > 0.0 && asc > 0.0).then_some(asc / denom)
}

/// What names a registered face to the shaper: its id, family and three CSS axes, read off the
/// face. `cosmic-text` 0.16 matches on all three, so attrs naming only the family ask for a
/// normal-weight, normal-style face and silently get another one when this face is bold or italic.
pub(super) struct Registered {
    pub(super) id: fontdb::ID,
    /// The family this face answers to: synthetic and unique to its path, see [`register_font`].
    pub(super) family: String,
    /// The family the file's own name table declares, for the load log; nothing queries it.
    pub(super) declared: String,
    pub(super) weight: fontdb::Weight,
    pub(super) style: fontdb::Style,
    pub(super) stretch: fontdb::Stretch,
}

/// The family prefix a registered face answers to: a prefix no name table declares, with the font
/// path after it to make the rest unique. Matching is exact string equality, so even a file that
/// did declare this family would have to declare the whole path too.
const SYNTHETIC: &str = "benilla:";

/// Register a raw TTF into `font_system`'s database, under a family of its own.
///
/// Naming a face to `cosmic-text` is a **family query** — `fontdb`'s own matching is exact string
/// equality against the name tables' family strings (`Database::query`) — so two files that declare
/// the same family are one family to the shaper, and whichever it matches first stands in for both.
/// That is not hypothetical in an addon folder: four of this player's addons ship the same
/// `Myriad-Pro.ttf` and three the same `Hooge.ttf`, which is what our substitution warning was
/// reporting three times a session; worse, `pfUI-CustomMedia\fonts\NiceDamage.ttf` and
/// `MikScrollingBattleText\Fonts\pepsi.ttf` are two *different* designs that both declare
/// `! PEPSI !`, where the stand-in draws the wrong letters at the wrong widths.
///
/// So the face is re-registered under `benilla:<lowercased path>`, which is unique for the same
/// reason `TextEngine::path_to_face` is keyed that way: one face per path. Its own axes are kept,
/// since the attrs that name this family carry them and `cosmic-text` matches on all three. The
/// shaper's per-character fallback is untouched — it walks the whole database and needs no family
/// match — so a character this face lacks is still drawn by one that has it.
///
/// A font *collection* yields more faces than the one we take; those keep their declared family,
/// which now names no face we ever ask for, and stay reachable only as that fallback.
pub(super) fn register_font(
    font_system: &mut FontSystem,
    path: &str,
    bytes: Vec<u8>,
) -> anyhow::Result<Registered> {
    let source = fontdb::Source::Binary(
        std::sync::Arc::new(bytes) as std::sync::Arc<dyn AsRef<[u8]> + Sync + Send>
    );
    let ids = font_system.db_mut().load_font_source(source);
    let id = *ids
        .first()
        .ok_or_else(|| anyhow::anyhow!("font source produced no faces (not a valid TTF?)"))?;
    let mut info = font_system
        .db()
        .face(id)
        .ok_or_else(|| anyhow::anyhow!("face {id:?} vanished right after loading"))?
        .clone();
    let declared = info
        .families
        .first()
        .map(|(name, _)| name.clone())
        .ok_or_else(|| anyhow::anyhow!("face {id:?} carries no family name"))?;
    let family = format!("{SYNTHETIC}{}", path.to_ascii_lowercase());
    info.families = vec![(family.clone(), fontdb::Language::English_UnitedStates)];
    info.id = fontdb::ID::dummy();
    let (weight, style, stretch) = (info.weight, info.style, info.stretch);
    // The swap is a removal and a push because `fontdb` hands out no mutable face: the id changes,
    // which is safe only here, before anything has shaped with it.
    let db = font_system.db_mut();
    db.remove_face(id);
    let id = db.push_face_info(info);
    Ok(Registered {
        id,
        family,
        declared,
        weight,
        style,
        stretch,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// MORPHEUS off the patch chain, standing in for an addon's own TTF: the fixture only has to
    /// be one real file registered twice.
    fn a_client_ttf() -> Option<Vec<u8>> {
        let data = benilla_formats::wow_data()?;
        let chain = benilla_formats::open_chain(&data).ok()?;
        chain.read(CLIENT_FONTS[2]).ok()
    }

    /// Two registrations of one file are two families, and each answers for itself — where the
    /// name table's own family answers for whichever face `fontdb` reaches first, which is the
    /// second half of this test and the whole reason for the rename.
    #[test]
    fn the_same_file_at_two_paths_is_two_families_and_each_answers_for_itself() {
        let Some(bytes) = a_client_ttf() else {
            eprintln!("skipping: no client install / patch chain");
            return;
        };
        let pick = |fs: &FontSystem, family: &str, r: &Registered| {
            fs.db().query(&fontdb::Query {
                families: &[fontdb::Family::Name(family)],
                weight: r.weight,
                stretch: r.stretch,
                style: r.style,
            })
        };

        let mut fs = super::super::client_font_system();
        let a = register_font(
            &mut fs,
            "Interface\\AddOns\\pfUI\\fonts\\Myriad-Pro.ttf",
            bytes.clone(),
        )
        .expect("the first registration");
        let b = register_font(
            &mut fs,
            "Interface\\AddOns\\TWThreat\\fonts\\Myriad-Pro.ttf",
            bytes.clone(),
        )
        .expect("the second registration");
        assert_eq!(
            a.declared, b.declared,
            "the fixture is the collision: one file's name table, at two paths"
        );
        assert_ne!(a.family, b.family, "each path is its own family");
        assert_eq!(pick(&fs, &a.family, &a), Some(a.id));
        assert_eq!(pick(&fs, &b.family, &b), Some(b.id));
        assert_eq!(
            fs.db().len(),
            2,
            "and the renamed face replaces its own entry, it does not add one"
        );

        // Named by what the file declares, as before this rename: `fontdb` matches a family by
        // name alone, so one of the two answers for both and the other is unreachable by name.
        let mut plain = super::super::client_font_system();
        let ids: Vec<fontdb::ID> = [&bytes, &bytes]
            .iter()
            .map(|b| {
                *plain
                    .db_mut()
                    .load_font_source(fontdb::Source::Binary(std::sync::Arc::new((*b).clone())))
                    .first()
                    .expect("a face per load")
            })
            .collect();
        assert_ne!(ids[0], ids[1], "two entries, as ours are");
        assert_eq!(
            pick(&plain, &a.declared, &a),
            Some(ids[0]),
            "the declared family answers with the first face, for both files"
        );
    }
}
