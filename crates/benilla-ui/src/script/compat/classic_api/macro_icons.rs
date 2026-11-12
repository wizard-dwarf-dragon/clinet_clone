//! The macro icon picker's data layer: the four `Get*MacroIcons(table)` mutators, and
//! `IconDataProviderMixin` over them.
//!
//! **What this is for.** pfUI replaces Blizzard's `MacroPopupFrame` with its own picker
//! (`modules/macroicons.lua`), and TurtleWoW's own rebuild of `UpdateMacroIconFilenames` reaches
//! for the same provider (`modules/turtle-wow.lua:361`). Both go through one call —
//! `CreateAndInitFromMixin(IconDataProviderMixin, extraType)` inside `CreateIconPicker`
//! (`api/ui-widgets.lua:1288`) — and then use exactly five members of what comes back:
//! `:SetIconTypes({ IconDataProviderIconType.Spell })`, `:GetNumIcons()`, `:GetIconByIndex(i)`,
//! `:Release()`, and the `IconDataProviderExtraType.*` seed they passed in. The mixin carries the
//! rest of the later-client surface too (`GetIconForSaving`, `GetIndexOfIcon`,
//! `IconDataProvider_GetAllIconTypes`); its Lua is `lua/icons.lua`.
//!
//! **The enumeration is this client's own, and it is cheap.** Nothing new is read off the install:
//! `benilla_formats::load_macro_icon_catalog` already walks the chain's `(listfile)` union once per
//! session for 1.12's `GetNumMacroIcons` chooser, and the same walk now also classifies the two
//! modern buckets. On the measured install that walk is 102,144 names in 471 ms (release) and the
//! classification of all three lists out of it is 1.4 ms — so the item bucket, the half 1.12's own
//! filter throws away, costs about a millisecond of already-paid I/O and ~100 KB resident.
//! Measured counts there: **670** spell icons (`ABILITY_*`/`SPELL_*`) and **2,384** item icons
//! (`INV_*`), so a picker shows 3,055 entries including its leading question mark.
//!
//! **The bucket shape.** Each entry is an **upper-case basename** with the `Interface\Icons\`
//! prefix and the `.blp`/`.tga` extension stripped — `"INV_SWORD_25"`, `"ABILITY_KICK"` — and the
//! caller puts the prefix back, as `IconDataProviderMixin` does. This is deliberately *not* 1.12's
//! `GetMacroIconInfo` shape, which hands Lua the full path (`0x4f1a8d` splices the prefix back on);
//! the two getters serve different callers and the shapes must not be crossed, or every icon in
//! the grid draws prefixed twice.
//!
//! **Loose files and archives.** The four functions are the cross of `loose` (icons a user dropped
//! into `Interface\Icons\` on disk) against the archives, with spell-vs-item. benilla reads **only**
//! the archive chain: `Chain::list` unions each archive's `(listfile)` and there is no loose-file
//! scan anywhere in this client, which is why `load_macro_icons`'s own header says "only the
//! archive half is built". So `loose` is empty *by construction*, and the two `GetLoose*` mutators
//! append nothing. A loose-icon scan would fill these two functions and nothing else; the one
//! consumer, `IconDataProviderMixin`, calls all four and concatenates them into two lists.
//!
//! **No question-mark seed in the engine list.** 1.12's own `BuildMacroIconList` does not put
//! `INV_Misc_QuestionMark` first, so neither does `load_macro_icons`. The picker is not short of
//! it: the mixin answers the question mark at index 1 itself, and `INV_Misc_QuestionMark` is in
//! the item bucket anyway because it starts `INV_`.

use mlua::{Lua, Table, Value};

use crate::script::Model;

/// Append a bucket's names to `list` from its first nil index, which is what makes four mutators
/// compose into two lists: the index is found by walking `list[1..]` rather than trusting `getn`,
/// so a caller's partly-filled table is extended and not overwritten.
///
/// Then **`table.setn`**, which is not an optimisation bolted on but the 1.12 table library used
/// as intended, and it is load-bearing here. 1.12's `luaL_getn` (`0x6f5050`, `lua50/table_size.rs`)
/// reads `t.n`, then 5.0's weak side store, and otherwise **counts `rawgeti` from 1 to the first
/// nil** — so `table.getn` on a list this long is O(n), measured at **95 µs** on the 2,384-entry
/// item bucket. A picker that counts both buckets with `table.getn` in `GetNumIcons` pays that on
/// every call, and pfUI's search box calls `GetNumIcons` *and* `GetIconByIndex` once per icon per keystroke
/// (`RefreshIconTextures`'s caller at `api/ui-widgets.lua:1416`), which turns one keystroke into
/// O(n²): **315 ms** measured over the real 3,054-icon catalog, about eight frames of stall.
///
/// Recording the size is exactly what 5.0's own `table.insert` does on every append — `luaL_setn`
/// exists for it — so `getn` takes its first branch and the whole scan is linear again. Nothing
/// about the table an addon can see changes:
/// `set_n` writes the weak registry store unless the table already carries a numeric `n`.
fn append_bucket(lua: &Lua, list: &Table, item_bucket: bool) -> mlua::Result<()> {
    let names = {
        let model = lua.app_data_ref::<Model>().expect("model app_data");
        let b = &model.macro_icon_buckets;
        if item_bucket {
            b.1.clone()
        } else {
            b.0.clone()
        }
    };
    let mut i = 1;
    while list.raw_get::<Value>(i)? != Value::Nil {
        i += 1;
    }
    for name in names {
        list.raw_set(i, name)?;
        i += 1;
    }
    // Fetched per call and dropped here: benilla-ui holds no persistent Lua `Function` handles.
    lua.globals()
        .get::<Table>("table")?
        .get::<mlua::Function>("setn")?
        .call::<()>((list, i - 1))
}

/// `GetMacroIcons(t)` / `GetMacroItemIcons(t)` / `GetLooseMacroIcons(t)` /
/// `GetLooseMacroItemIcons(t)`: each takes one table and appends to it; the mutation *is* the
/// return, and all four answer nothing.
///
/// A non-table raises a usage error rather than silently doing nothing — these are mutators, so a caller that passed the wrong thing has no other way to find
/// out.
fn install_mutators(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    for (name, item_bucket, loose) in [
        ("GetMacroIcons", false, false),
        ("GetMacroItemIcons", true, false),
        // The two loose halves append nothing here: this client has no loose-file icon scan at all
        // (the module header has the reasoning). They are installed rather than left nil because
        // the one consumer calls all four unguarded, and a nil global there raises.
        ("GetLooseMacroIcons", false, true),
        ("GetLooseMacroItemIcons", true, true),
    ] {
        let usage = format!("Usage: {name}(table)");
        g.set(
            name,
            lua.create_function(move |lua, list: Value| {
                let Value::Table(list) = list else {
                    return Err(mlua::Error::runtime(usage.clone()));
                };
                if !loose {
                    append_bucket(lua, &list, item_bucket)?;
                }
                Ok(())
            })?,
        )?;
    }
    Ok(())
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    install_mutators(lua)?;
    lua.load(include_str!("lua/icons.lua"))
        .set_name("benilla:classic_api/icons.lua")
        .exec()
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    /// A VM holding two spell icons and three item icons, in the shape the app feeds: uppercase
    /// basenames, no prefix, no extension.
    fn seeded() -> UiScript {
        let mut s = UiScript::new().unwrap();
        s.set_macro_icon_buckets(
            vec!["ABILITY_KICK".into(), "SPELL_FIRE_FIREBOLT".into()],
            vec![
                "INV_MISC_QUESTIONMARK".into(),
                "INV_SHIELD_05".into(),
                "INV_SWORD_25".into(),
            ],
        );
        s
    }

    /// The four mutators *append* to the table they are handed and return nothing: the
    /// contract is the mutation, and the mixin relies on two of them landing in one list.
    #[test]
    fn the_four_enumerations_append_to_the_callers_table_and_return_nothing() {
        let s = seeded();
        assert_eq!(
            s.arity("GetMacroIcons({})").unwrap(),
            0,
            "the mutation is the return"
        );
        assert_eq!(
            s.eval::<Vec<String>>("local t = {} GetMacroIcons(t) return t")
                .unwrap(),
            vec!["ABILITY_KICK", "SPELL_FIRE_FIREBOLT"]
        );
        assert_eq!(
            s.eval::<Vec<String>>("local t = {} GetMacroItemIcons(t) return t")
                .unwrap(),
            vec!["INV_MISC_QUESTIONMARK", "INV_SHIELD_05", "INV_SWORD_25"]
        );
        // The loose halves add nothing — this client has no loose-file icon scan — but they exist,
        // because the mixin calls all four unguarded and a nil global there raises.
        assert_eq!(
            s.eval::<usize>(
                "local t = {} GetLooseMacroIcons(t) GetLooseMacroItemIcons(t) \
                 return table.getn(t)",
            )
            .unwrap(),
            0
        );
        // Appending, not overwriting: the mixin fills one list from two calls.
        assert_eq!(
            s.eval::<Vec<String>>("local t = {} GetLooseMacroIcons(t) GetMacroIcons(t) return t",)
                .unwrap(),
            vec!["ABILITY_KICK", "SPELL_FIRE_FIREBOLT"],
            "the second call starts at the first nil index"
        );
        assert_eq!(
            s.eval::<Vec<String>>(r#"local t = { "KEEP" } GetMacroIcons(t) return t"#)
                .unwrap(),
            vec!["KEEP", "ABILITY_KICK", "SPELL_FIRE_FIREBOLT"],
            "a partly filled table is extended, never truncated"
        );
        assert!(s.eval::<()>("return GetMacroIcons(7)").is_err());
    }

    /// Each mutator records 5.0's remembered size for the list it filled, which is what keeps the
    /// picker usable. 1.12's `table.getn` counts `rawgeti` from 1 to the first nil when no size is
    /// stored (`luaL_getn`, `0x6f5050`) — 95 µs on the real 2,384-entry item bucket — and the
    /// mixin calls it inside both `GetNumIcons` and `GetIconByIndex`, which pfUI's search box runs
    /// once per icon per keystroke. Measured over the real catalog: **315 ms** per keystroke
    /// without the stored size, **3.0 ms** with it.
    ///
    /// Asserted as the mechanism rather than as a duration: a stored size *wins over* the walk, so
    /// blanking the last slot must not change what `getn` answers. Without the `setn` the walk
    /// would stop one short, which is the same signal and needs no clock.
    #[test]
    fn each_enumeration_records_the_remembered_size_so_getn_is_not_a_walk() {
        let s = seeded();
        assert_eq!(
            s.eval::<(i64, i64)>(
                "local t = {} GetMacroItemIcons(t) \
                 local n = table.getn(t) \
                 t[n] = nil \
                 return n, table.getn(t)",
            )
            .unwrap(),
            (3, 3),
            "the remembered size answers both times; a walk to the first nil would say 2 the \
             second time, and that walk is what makes a keystroke cost 315 ms over the real \
             catalog instead of 3"
        );
        // And it is the *total* after two appends, not the last call's own count.
        assert_eq!(
            s.eval::<i64>(
                "local t = {} GetMacroIcons(t) GetMacroItemIcons(t) return table.getn(t)",
            )
            .unwrap(),
            5
        );
    }

    /// The whole surface `pfUI/api/ui-widgets.lua`'s `CreateIconPicker` uses, in its order: the
    /// mixin is constructed through `CreateAndInitFromMixin` with an `IconDataProviderExtraType`
    /// seed, counted, indexed, filtered by `SetIconTypes`, and released.
    #[test]
    fn the_icon_picker_can_count_index_and_filter_the_whole_catalog() {
        let s = seeded();
        // Index 1 is the question mark, which belongs to no bucket.
        assert_eq!(
            s.eval::<(i64, String)>(
                r#"
                P = CreateAndInitFromMixin(IconDataProviderMixin,
                                           IconDataProviderExtraType.Spellbook)
                return P:GetNumIcons(), P:GetIconByIndex(1)
                "#,
            )
            .unwrap(),
            (6, "INTERFACE\\ICONS\\INV_MISC_QUESTIONMARK".to_string()),
            "1 question mark + 2 spell + 3 item, with an empty spellbook contributing no extras"
        );
        // Base icons come back as full paths: the bucket holds bare stems and the mixin prefixes.
        assert_eq!(
            s.eval::<Vec<String>>(
                "local out = {} \
                 for i = 2, P:GetNumIcons() do table.insert(out, P:GetIconByIndex(i)) end \
                 return out",
            )
            .unwrap(),
            vec![
                "INTERFACE\\ICONS\\ABILITY_KICK",
                "INTERFACE\\ICONS\\SPELL_FIRE_FIREBOLT",
                "INTERFACE\\ICONS\\INV_MISC_QUESTIONMARK",
                "INTERFACE\\ICONS\\INV_SHIELD_05",
                "INTERFACE\\ICONS\\INV_SWORD_25",
            ],
            "spells then items, each prefixed exactly once"
        );
        // One past the end is nil, not an error: `RebuildFilter` walks to `GetNumIcons()` and the
        // grid walks past it on a short last row.
        assert!(s
            .eval::<bool>("return P:GetIconByIndex(P:GetNumIcons() + 1) == nil")
            .unwrap());

        // The picker's filter dropdown, both ways and back.
        assert_eq!(
            s.eval::<(i64, String)>(
                "P:SetIconTypes({ IconDataProviderIconType.Spell }) \
                 return P:GetNumIcons(), P:GetIconByIndex(2)",
            )
            .unwrap(),
            (3, "INTERFACE\\ICONS\\ABILITY_KICK".to_string())
        );
        assert_eq!(
            s.eval::<(i64, String)>(
                "P:SetIconTypes({ IconDataProviderIconType.Item }) \
                 return P:GetNumIcons(), P:GetIconByIndex(2)",
            )
            .unwrap(),
            (4, "INTERFACE\\ICONS\\INV_MISC_QUESTIONMARK".to_string()),
            "the item bucket is indexed from 1 once it is the only requested type"
        );
        assert_eq!(
            s.eval::<i64>("P:SetIconTypes(nil) return P:GetNumIcons()")
                .unwrap(),
            6,
            "nil restores every type, which is the dropdown's All"
        );

        // `Release` is the popup's OnHide, and a second picker after it must still work.
        s.run("P:Release()").unwrap();
        assert_eq!(
            s.eval::<i64>(
                "local q = CreateAndInitFromMixin(IconDataProviderMixin, \
                              IconDataProviderExtraType.None) \
                 return q:GetNumIcons()",
            )
            .unwrap(),
            6,
            "the base lists rebuild after the cache was dropped"
        );
    }

    /// `turtle-wow.lua:361`'s own loop, verbatim in shape: it walks every index, uppercases and
    /// strips the prefix off each, and would raise on a nil or a non-string. The whole catalog has
    /// to survive that, which is what `GetIconForSaving` answers.
    #[test]
    fn the_turtle_macro_icon_filename_rebuild_walks_the_catalog_without_raising() {
        let s = seeded();
        assert_eq!(
            s.eval::<Vec<String>>(
                r#"
                local provider = CreateAndInitFromMixin(IconDataProviderMixin,
                                                        IconDataProviderExtraType.Spellbook)
                local out, seen = {}, {}
                for i = 1, provider:GetNumIcons() do
                    local icon = string.gsub(string.upper(provider:GetIconByIndex(i)),
                                             "INTERFACE\\ICONS\\", "")
                    if not seen[icon] then
                        seen[icon] = true
                        table.insert(out, icon)
                    end
                end
                provider:Release()
                return out
                "#,
            )
            .unwrap(),
            vec![
                "INV_MISC_QUESTIONMARK",
                "ABILITY_KICK",
                "SPELL_FIRE_FIREBOLT",
                "INV_SHIELD_05",
                "INV_SWORD_25",
            ],
            "the question mark leads and its bucket copy dedupes away, as Blizzard's list has it"
        );
        // The same strip, as the mixin's own member.
        assert_eq!(
            s.eval::<String>(
                "local p = CreateAndInitFromMixin(IconDataProviderMixin, nil) \
                 return p:GetIconForSaving(2)",
            )
            .unwrap(),
            "ABILITY_KICK",
            "what a macro stores is the bare basename, as `C_Macro.EditMacro` takes it"
        );
    }

    /// The `Spellbook` seed leads the grid with the player's own spells and talents, deduped
    /// against each other, and `SetIconTypes({ Item })` drops them — the extras belong to the
    /// spell half, so an item-only filter must not show them (`ShouldShowExtraIcons`).
    #[test]
    fn the_spellbook_seed_leads_with_class_icons_and_only_while_spells_are_shown() {
        let mut s = seeded();
        s.set_spellbook(crate::script::SpellBookState {
            tabs: vec![crate::script::SpellTabView {
                name: "General".into(),
                texture: None,
                offset: 0,
                num_spells: 2,
            }],
            slots: vec![
                crate::script::SpellSlotView {
                    name: "Kick".into(),
                    texture: Some("Interface\\Icons\\Ability_Kick".into()),
                    ..Default::default()
                },
                crate::script::SpellSlotView {
                    name: "Fireball".into(),
                    texture: Some("Interface\\Icons\\Spell_Fire_FlameBolt".into()),
                    ..Default::default()
                },
            ],
        });
        assert_eq!(
            s.eval::<i64>(
                "Q = CreateAndInitFromMixin(IconDataProviderMixin, \
                     IconDataProviderExtraType.Spellbook) \
                 return Q:GetNumIcons()",
            )
            .unwrap(),
            8,
            "1 + 2 spellbook extras + 2 spell + 3 item"
        );
        // Index 2 and 3 are the extras, ahead of the base lists — that is what the seed is for.
        let leading = s
            .eval::<Vec<String>>("return { Q:GetIconByIndex(2), Q:GetIconByIndex(3) }")
            .unwrap();
        assert!(
            leading.contains(&"Interface\\Icons\\Ability_Kick".to_string())
                && leading.contains(&"Interface\\Icons\\Spell_Fire_FlameBolt".to_string()),
            "the spellbook's own texture paths, passed through untouched: {leading:?}"
        );
        assert_eq!(
            s.eval::<i64>(
                "Q:SetIconTypes({ IconDataProviderIconType.Item }) return Q:GetNumIcons()",
            )
            .unwrap(),
            4,
            "an item-only filter hides a Spellbook seed's extras entirely"
        );
    }
}
