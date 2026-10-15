//! ClassicAPI's `Macro` namespace (`C_Macro`): over the same macro table the stock
//! `GetMacroInfo`/`CreateMacro`/`EditMacro` already drive (`script/macros.rs`'s `Model::macros`).
//! Signatures are from the upstream repo's own `docs/API.md` (fetched 2026-10-05).
//!
//! The upstream's stated reason for this namespace is that stock's icon argument is an *index*
//! into `GetMacroIconInfo`'s list, which holds no `INV_*` item icons, so the stock API cannot set
//! an item icon. That reason only half-applies here: benilla's own `icon_path` (`script/macros.rs`)
//! already takes a string *or* an index, so a string icon was never refused. What these two add
//! that stock here genuinely does not is the signature: `CreateMacro`'s fourth argument is
//! `isCharacterMacro` where stock's fourth is `localOnly` and its *fifth* is per-character, and
//! `EditMacro` accepts a macro **name** in place of an index.
//!
//! `GetMacroSpell` is a **bare global**, not a `C_Macro` member: upstream's own names-only list
//! spells the namespaced ones out in full (`C_Macro.CreateMacro`, `C_Macro.GetMacroIcon`) and
//! leaves this one unqualified, and both installed call sites call it bare. It lives in this file
//! because it is macro state, not because it is in that table.
//!
//! **It reverses this file's earlier "not built" note, and the note was wrong about the client,
//! not about the standard.** That note said resolving a body's first `/cast` line needed a
//! rank-aware spellbook lookup that did not exist. Both halves do exist and are already load-
//! bearing: `benilla-app`'s `ui_macro::run` is a traced reimplementation of the reference's own
//! macro→spell derivation (`0x4efe00` writing `[rec+0x564]`, reading the `SLASH_CAST%d` aliases
//! as Lua globals exactly as `0x703bf0` does, with a `CastSpellByName(` arm), and it resolves
//! through `script/spellbook.rs`'s `resolve_spell_by_name`, the same resolver `CastSpellByName`
//! and so `/cast` use. The action bar has been reading that result for a macro slot's cooldown,
//! usability and range all along. So this getter is not new derivation — it is the existing
//! derivation, fed in as `Model::macro_bound_spells` and read back by id. Nothing about
//! `#showtooltip` changed: 1.12 has no such directive, and none is parsed.
//!
//! Not built, each for a stated reason rather than a guess (`docs/ADDON_COMPAT.md` carries the
//! same list):
//! - `GetMacroItem`: answers for a `/use <item>` line, which `ui_macro::run` does not derive —
//!   the reference's macro record binds a *spell* (`[rec+0x564]`) and has no item counterpart, so
//!   there is no traced derivation to feed and no item-name index to resolve against.
//! - `StopMacro`: stops the macro body *running right now*, and benilla executes no macro bodies
//!   at all (there is no `RunMacro`, no depth counter, nothing to stop).
//! - `C_Macro.SetMacroDisplay`: hands the action button an override for what a macro is about.
//!   Nothing here tracks a per-macro display override, and the action-button texture path reads
//!   the macro's own icon, so there is no slot for one.
//!
//! `GetMacroIcons`/`GetMacroItemIcons`/`GetLooseMacroIcons`/`GetLooseMacroItemIcons` **are** built,
//! in `macro_icons.rs` beside the `IconDataProviderMixin` that is their only consumer — they are
//! that file's business, not this one's. The reason recorded here before, that the loose/mpq axis
//! could not be answered because `Model::macro_icons` carries no provenance, was answered rather
//! than worked around: benilla reads only the archive chain and has no loose-file scan at all, so
//! `loose` is empty by construction, and `benilla_formats::load_macro_icon_catalog` classifies the
//! spell and item buckets out of the same single walk the chooser list already pays for.

use mlua::{Lua, MultiValue, Table, Value};

use crate::script::macros::{create_macro, edit_macro};
use crate::script::Model;

/// `Interface\Icons\`, the prefix the upstream strips on write and re-adds on read.
const ICON_PREFIX: &str = "Interface\\Icons\\";

/// An `iconTexture` argument as the basename the table stores: a full path loses its prefix, a
/// bare basename is kept, and a number is *not* an icon here (the upstream is explicit that these
/// two read a number as no-icon/no-change, pointing numeric callers at the legacy globals).
fn icon_basename(v: Option<&Value>) -> Option<String> {
    let Some(Value::String(s)) = v else {
        return None;
    };
    let path = s.to_string_lossy();
    let cut = path.rfind('\\').map(|i| i + 1).unwrap_or(0);
    Some(path[cut..].to_string())
}

/// A `macroSlot`-or-name argument as a 1-based index; a name goes through the same lookup the
/// stock `GetMacroIndexByName` uses, and 0 from it means no such macro.
fn slot_of(model: &Model, v: Option<&Value>) -> Option<usize> {
    match v {
        Some(Value::String(name)) => {
            let i = model.macros.index_by_name(&name.to_string_lossy());
            (i > 0).then_some(i)
        }
        Some(v) => usize::try_from(v.as_integer()?).ok().filter(|&i| i > 0),
        None => None,
    }
}

pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;

    // GetMacroIcon(macroSlot) → the icon as a full `Interface\Icons\<name>` path, nothing for an
    // empty slot or a macro with no icon set.
    //
    // Deviation, stated because it is the one thing this cannot do: upstream answers the icon the
    // macro *shows* — the resolved spell's or item's when a `#showtooltip` resolved and the
    // macro's own icon is the question mark. benilla resolves no directive (see this file's
    // header), so this is always the macro's own stored icon, which is upstream's documented
    // fallback and exactly what `GetMacroInfo` reports.
    t.set(
        "GetMacroIcon",
        lua.create_function(|lua, slot: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(texture) = slot_of(&model, Some(&slot))
                .and_then(|i| model.macros.get(i))
                .and_then(|m| m.texture.clone())
            else {
                return Ok(None);
            };
            // Stored bare or as a path, depending on who wrote it; answer one shape either way.
            let bare = texture
                .rfind('\\')
                .map(|i| texture[i + 1..].to_string())
                .unwrap_or(texture);
            Ok(Some(format!("{ICON_PREFIX}{bare}")))
        })?,
    )?;

    // CreateMacro(name, iconTexture, body, isCharacterMacro) → the new 1-based index, nil when
    // that tab is full. Note the fourth argument: per-character here, where the stock global's
    // fourth is `localOnly` and per-character is its fifth.
    t.set(
        "CreateMacro",
        lua.create_function(|lua, args: mlua::MultiValue| {
            let a: Vec<Value> = args.into_iter().collect();
            let Some(Value::String(name)) = a.first() else {
                return Ok(None); // the name is required
            };
            let name = name.to_string_lossy();
            let texture = icon_basename(a.get(1));
            let body = match a.get(2) {
                Some(Value::String(s)) => s.to_string_lossy(),
                _ => String::new(), // a nil body sets an empty one
            };
            let per_character = matches!(a.get(3), Some(v) if v.as_boolean().unwrap_or(false));
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            // `local_only` false: that is the stock popup's own value, and this signature has no
            // argument for it.
            Ok(create_macro(
                &mut model,
                &name,
                texture,
                &body,
                false,
                per_character,
            ))
        })?,
    )?;

    // EditMacro(index|name, name, iconTexture, body) → the macro's 1-based index, nil when the
    // first argument names no macro. A nil name/icon/body keeps that field.
    t.set(
        "EditMacro",
        lua.create_function(|lua, args: mlua::MultiValue| {
            let a: Vec<Value> = args.into_iter().collect();
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            let Some(index) = slot_of(&model, a.first()) else {
                return Ok(None);
            };
            let name = match a.get(1) {
                Some(Value::String(s)) => Some(s.to_string_lossy()),
                _ => None,
            };
            // `Some(None)` would clear the icon; a nil argument here means "keep", so only a
            // string reaches the table at all.
            let texture = icon_basename(a.get(2)).map(Some);
            let body = match a.get(3) {
                Some(Value::String(s)) => Some(s.to_string_lossy()),
                _ => None,
            };
            Ok(edit_macro(&mut model, index, name, texture, body, None))
        })?,
    )?;

    Ok(t)
}

/// The bare globals upstream's `Macros` section lists unqualified; see this file's header.
pub(super) fn install_globals(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();

    // `GetMacroSpell(macroSlot)` → `(name, rank)` for the spell the macro casts, nothing at all
    // for a macro that casts nothing, casts something this character does not know, or does not
    // exist. Not a 1.12 name: 1.12 keeps the bound spell on the macro record but hands Lua only
    // `GetMacroInfo`'s name/texture/body.
    //
    // Two values, and only two. The shape is pinned by the installed call sites rather than by
    // memory of which client generation returns what: pfUI reads `effect, rank = GetMacroSpell(id)`
    // (`libs/libpredict.lua:1027`) and `name = GetMacroSpell(id)` then compares `name` to a spell
    // name (`modules/swingtimer.lua:430`). A bare spell id — what the *newest* clients return
    // instead — would fail both. The id is deliberately **not** appended as a third value:
    // nothing available here says whether upstream has one or where, and a value in the wrong
    // position is the failure this layer exists to avoid.
    //
    // The rank is a string, `""` for a rankless spell, never nil — the rule the stock
    // `GetSpellName` already keeps (`script/spellbook.rs`'s rankless test: a nil rank breaks a
    // caller's table key and its `string.find` argument, and pfUI concatenates this one).
    //
    // Latency, stated: the bound map is recomputed by the app's `rebind_macro_spells` on the
    // macro table's generation, so a macro edited by `EditMacro` *this* frame answers its old
    // spell until the next. The action bar reads the identical map with the identical delay —
    // one source, one staleness, rather than a second resolver that could disagree with the bar.
    g.set(
        "GetMacroSpell",
        lua.create_function(|lua, slot: Value| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(id) = slot_of(&model, Some(&slot))
                .and_then(|i| u32::try_from(i).ok())
                .and_then(|i| model.macro_bound_spells.get(&i))
            else {
                return Ok(MultiValue::new());
            };
            // The same book-then-probe display read `C_Spell.GetSpellName` uses, so the two can
            // never name one spell differently.
            let Some(d) = crate::script::spellbook::spell_display(&model, *id) else {
                return Ok(MultiValue::new());
            };
            Ok(MultiValue::from_vec(vec![
                Value::String(lua.create_string(&d.name)?),
                Value::String(lua.create_string(d.rank.as_deref().unwrap_or(""))?),
            ]))
        })?,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    #[test]
    fn create_macro_takes_a_string_icon_and_a_per_character_fourth_argument() {
        let s = UiScript::new().unwrap();

        // The general tab: 1-based index 1.
        let i = s
            .eval::<i64>(r#"return C_Macro.CreateMacro("Bag", "INV_Misc_Bag_08", "/say hi")"#)
            .unwrap();
        assert_eq!(i, 1);
        let (name, tex, body) = s
            .eval::<(String, String, String)>("return GetMacroInfo(1)")
            .unwrap();
        assert_eq!((name.as_str(), body.as_str()), ("Bag", "/say hi"));
        assert!(
            tex.ends_with("INV_Misc_Bag_08"),
            "an item icon the index-only legacy call cannot name: {tex}"
        );

        // A true fourth argument is per-character, which is the 19.. range.
        let c = s
            .eval::<i64>(r#"return C_Macro.CreateMacro("Mine", "INV_Sword_25", "/wave", true)"#)
            .unwrap();
        assert_eq!(c, 19, "the per-character tab starts at 19");

        // A full path is accepted and stored as the basename.
        s.run(r#"C_Macro.CreateMacro("Path", "Interface\\Icons\\INV_Potion_51", "/x")"#)
            .unwrap();
        assert_eq!(
            s.eval::<String>("return C_Macro.GetMacroIcon(2)").unwrap(),
            "Interface\\Icons\\INV_Potion_51",
            "read back under the one documented shape, prefix re-added"
        );

        // A missing name creates nothing.
        assert_eq!(
            s.eval::<Option<i64>>("return C_Macro.CreateMacro()")
                .unwrap(),
            None
        );
    }

    /// `GetMacroSpell` reads the *app's* derivation of the reference's `[rec+0x564]`, by index or
    /// by macro name, and answers `(name, rank)` through the same display read `C_Spell` uses — so
    /// it can never name a spell differently from the bar drawing that spell's cooldown.
    #[test]
    fn get_macro_spell_answers_the_name_and_rank_of_the_fed_bound_spell() {
        let mut s = UiScript::new().unwrap();
        s.set_spellbook(crate::script::SpellBookState {
            tabs: Vec::new(),
            slots: vec![
                crate::script::SpellSlotView {
                    spell_id: 1464,
                    name: "Slam".into(),
                    rank: Some("Rank 4".into()),
                    ..Default::default()
                },
                crate::script::SpellSlotView {
                    spell_id: 6603,
                    name: "Attack".into(),
                    rank: None,
                    ..Default::default()
                },
            ],
        });
        s.run(r#"C_Macro.CreateMacro("Slammer", "INV_Sword_25", "/cast Slam")"#)
            .unwrap();
        s.run(r#"C_Macro.CreateMacro("Swing", "INV_Sword_25", "/cast Attack")"#)
            .unwrap();
        s.run(r#"C_Macro.CreateMacro("Chatty", "INV_Sword_25", "/say hi")"#)
            .unwrap();

        // Nothing fed yet: every macro answers nothing, which is also what a macro that casts
        // nothing answers. One absence, as the getter has one way to say it.
        assert_eq!(s.arity("GetMacroSpell(1)").unwrap(), 0);

        s.set_macro_bound_spells([(1u32, 1464u32), (2, 6603)].into_iter().collect());

        assert_eq!(
            s.eval::<(String, String)>("return GetMacroSpell(1)")
                .unwrap(),
            ("Slam".to_string(), "Rank 4".to_string())
        );
        assert_eq!(
            s.eval::<(String, String)>(r#"return GetMacroSpell("Slammer")"#)
                .unwrap(),
            ("Slam".to_string(), "Rank 4".to_string()),
            "a name goes through the same lookup the rest of this file's slot argument does"
        );
        // A rankless spell's rank is the empty STRING, never nil: a caller concatenates it
        // (pfUI's `effect .. (rank or "")`) and keys tables with it.
        let (name, rank) = s
            .eval::<(String, String)>("return GetMacroSpell(2)")
            .unwrap();
        assert_eq!(name, "Attack");
        assert_eq!(rank, "");
        assert_eq!(
            s.arity("GetMacroSpell(2)").unwrap(),
            2,
            "two values, and only two: a third in the wrong place is the failure to avoid"
        );

        // A macro with no cast line, and an index with no macro, both answer nothing.
        assert_eq!(s.arity("GetMacroSpell(3)").unwrap(), 0);
        assert_eq!(s.arity("GetMacroSpell(36)").unwrap(), 0);
        assert_eq!(s.arity("GetMacroSpell()").unwrap(), 0);
    }

    #[test]
    fn edit_macro_accepts_a_name_and_keeps_every_nil_field() {
        let s = UiScript::new().unwrap();
        s.run(r#"C_Macro.CreateMacro("Bag", "INV_Misc_Bag_08", "/say hi")"#)
            .unwrap();

        // Edit by name, changing only the body.
        let i = s
            .eval::<i64>(r#"return C_Macro.EditMacro("Bag", nil, nil, "/wave")"#)
            .unwrap();
        assert_eq!(i, 1);
        let (name, tex, body) = s
            .eval::<(String, String, String)>("return GetMacroInfo(1)")
            .unwrap();
        assert_eq!(
            (name.as_str(), body.as_str()),
            ("Bag", "/wave"),
            "the name stayed, the body moved"
        );
        assert!(tex.ends_with("INV_Misc_Bag_08"), "the icon stayed: {tex}");

        // Edit by index, changing only the icon.
        s.run(r#"C_Macro.EditMacro(1, nil, "INV_Potion_51", nil)"#)
            .unwrap();
        assert_eq!(
            s.eval::<String>("return C_Macro.GetMacroIcon(1)").unwrap(),
            "Interface\\Icons\\INV_Potion_51"
        );
        assert_eq!(
            s.eval::<String>("return GetMacroInfo(1)").unwrap(),
            "Bag",
            "…and the name is still untouched"
        );

        // A first argument naming no macro edits nothing.
        assert_eq!(
            s.eval::<Option<i64>>(r#"return C_Macro.EditMacro("NoSuchMacro", "x")"#)
                .unwrap(),
            None
        );
        assert_eq!(
            s.eval::<Option<i64>>(r#"return C_Macro.EditMacro(7, "x")"#)
                .unwrap(),
            None,
            "an empty slot is nil too"
        );
    }

    #[test]
    fn get_macro_icon_is_nothing_for_an_empty_slot_or_an_iconless_macro() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<Option<String>>("return C_Macro.GetMacroIcon(1)")
                .unwrap(),
            None,
            "nothing is in slot 1 yet"
        );
        s.run(r#"C_Macro.CreateMacro("NoIcon", nil, "/x")"#)
            .unwrap();
        assert_eq!(
            s.eval::<Option<String>>("return C_Macro.GetMacroIcon(1)")
                .unwrap(),
            None,
            "a nil icon sets none, so there is none to report"
        );
    }
}
