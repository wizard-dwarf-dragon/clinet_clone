//! The macro icon chooser's catalog, the list `GetNumMacroIcons`/`GetMacroIconInfo` serve. The
//! reference's `BuildMacroIconList` (`0x4f0090`) enumerates the files under `Interface\Icons\`; it
//! does not read `SpellIcon.dbc`.
//!
//! [`load_macro_icon_catalog`] does that one walk and splits it three ways: 1.12's own chooser
//! list, plus the spell and item buckets the modern four-function enumeration surface
//! (`GetMacroIcons`/`GetMacroItemIcons`/`GetLooseMacroIcons`/`GetLooseMacroItemIcons`, behind
//! `IconDataProviderMixin`) serves. One walk because the walk is the whole cost: classifying all
//! three buckets out of the names is 1.4 ms, where reaching the names is tens of milliseconds.
//!
//! And it is one walk of the **directory**, not of the chain: [`Chain::list_under`] tests the
//! prefix before the per-name resolve and size lookup a full list pays for all 102,144 of this
//! install's listfile entries. That is 471 ms listed whole against 51 ms for the 3,205 under
//! `Interface\Icons\` — 420 ms off every login and every `/reload`, which rebuilds the catalog
//! for the new VM.

use anyhow::Result;

use crate::Chain;

/// The directory the chooser enumerates and the prefix `GetMacroIconInfo` splices back on
/// (`0x84c988`, at `0x4f1a8d`); the reference strips its 16 characters from each stored entry.
const ICON_DIR: &str = "Interface\\Icons\\";

/// The three icon lists one walk of `Interface\Icons\` yields.
pub struct MacroIconCatalog {
    /// 1.12's own chooser list, what `GetNumMacroIcons`/`GetMacroIconInfo` serve: full
    /// `Interface\Icons\<name>` paths in the stems' own case. See [`load_macro_icons`].
    pub chooser: Vec<String>,
    /// `GetMacroIcons`'s bucket: `ABILITY_*`/`SPELL_*` as **uppercase basenames**, no prefix and
    /// no extension, sorted and deduplicated — upstream's entry shape (ClassicAPI
    /// `src/macro/Icons.cpp`: "uppercase basename stripped of the `Interface\Icons\` prefix and
    /// any `.blp`/`.tga` extension — e.g. `"INV_SWORD_25"`, `"ABILITY_KICK"`. Callers concat the
    /// prefix themselves"). A different shape from `chooser` on purpose: its consumer,
    /// `IconDataProviderMixin`, re-adds `INTERFACE\ICONS\` itself.
    pub spell: Vec<String>,
    /// `GetMacroItemIcons`'s bucket, the same shape for `INV_*`. 1.12's own chooser never lists
    /// these — `BuildMacroIconList`'s archive pass keeps `Spell_`/`Ability_` only — which is
    /// exactly why a stock macro picker cannot show an item icon and the modern one can.
    pub item: Vec<String>,
}

/// The chooser's list: every `Interface\Icons\` file whose name begins `Spell_` or `Ability_`,
/// sorted and deduplicated without case, each as the full path `GetMacroIconInfo` returns.
///
/// The reference unions the `(listfile)` of every open `patch*.MPQ` and `interface.MPQ` (name table
/// index 6, `0x82e12c`, read via `0x648fb0`) with two loose-file scans of `Interface\Icons\`; only
/// the archive half is built, as a stock install has no loose icons. Per entry it keeps the name
/// after the prefix without a last-dot `.blp` or `.tga`, skipping directories, then `qsort`s with
/// `SStrCmpI` (`0x4f0128`, comparator `0x4f05e0`) and drops adjacent duplicates
/// (`0x4f0140`-`0x4f01a4`): the order is alphabetical, and a stock 5875 install yields 517 icons.
pub fn load_macro_icons(chain: &mut Chain) -> Result<Vec<String>> {
    Ok(load_macro_icon_catalog(chain)?.chooser)
}

/// One walk of the chain's `Interface\Icons\` names, classified into all three lists.
///
/// The classification is upstream's, read off its own source rather than guessed
/// (`src/macro/Icons.cpp`): `INV_` is an item icon, `Ability_` or `Spell_` a spell icon, anything
/// else is in neither bucket. 1.12's chooser keeps the same `Spell_`/`Ability_` pair, so `chooser`
/// and `spell` cover the same files and differ only in spelling.
pub fn load_macro_icon_catalog(chain: &mut Chain) -> Result<MacroIconCatalog> {
    let mut chooser: Vec<String> = Vec::new();
    let mut spell: Vec<String> = Vec::new();
    let mut item: Vec<String> = Vec::new();
    // `list_under`, not `list`: the chain's whole `(listfile)` union is the cost of this walk,
    // and the prefix test runs before the per-name resolve that makes it expensive. Everything
    // below is unchanged — the filter is the same case-insensitive, separator-blind compare the
    // loop did for itself.
    for entry in chain.list_under(ICON_DIR)? {
        let path = entry.name.replace('/', "\\");
        if path.len() <= ICON_DIR.len() {
            continue;
        }
        let file = &path[ICON_DIR.len()..];
        // The reference skips directories (`flags & 0x10`): here, a name in a subdirectory.
        if file.contains('\\') {
            continue;
        }
        // The last dot starts the extension, so `Foo.tga.blp` stores as `Foo.tga`: the reference's
        // picker shows `Ability_Druid_Mangle.tga` beside `Ability_Druid_Mangle`.
        let Some((stem, ext)) = file.rsplit_once('.') else {
            continue;
        };
        if !ext.eq_ignore_ascii_case("blp") && !ext.eq_ignore_ascii_case("tga") {
            continue;
        }
        let starts = |p: &str| {
            stem.len() >= p.len() && stem.as_bytes()[..p.len()].eq_ignore_ascii_case(p.as_bytes())
        };
        // The buckets key off the **first** dot where the chooser keys off the last, which is
        // upstream's `NormalizeIconKey` ("strip extension at first `.`") against the reference's
        // own last-dot split. They disagree on exactly one shape, `Foo.tga.blp`: 1.12's picker
        // lists `Ability_Druid_Mangle.tga` as its own entry beside `Ability_Druid_Mangle`, where
        // the bucket key is `ABILITY_DRUID_MANGLE` for both and the dedup below collapses them.
        // Upstream's is the right answer for a bucket, because the mixin hands its entry straight
        // to `SetTexture` with no extension of its own and shows the bare name in a tooltip.
        let key = || {
            stem.split_once('.')
                .map_or(stem, |(head, _)| head)
                .to_ascii_uppercase()
        };
        if starts("Spell_") || starts("Ability_") {
            chooser.push(stem.to_string());
            spell.push(key());
        } else if starts("INV_") {
            item.push(key());
        }
    }
    // Sort without case, then drop adjacent duplicates: the reference's two steps, in its order.
    chooser.sort_by_key(|n| n.to_ascii_lowercase());
    chooser.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    // The buckets are already uppercase, so a plain ASCII sort *is* the case-insensitive one and
    // `dedup` after it is upstream's dedup-on-insert by uppercase key.
    for bucket in [&mut spell, &mut item] {
        bucket.sort();
        bucket.dedup();
    }
    Ok(MacroIconCatalog {
        chooser: chooser
            .into_iter()
            .map(|n| format!("{ICON_DIR}{n}"))
            .collect(),
        spell,
        item,
    })
}
