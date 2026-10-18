//! `ChrClasses.dbc`'s two string columns, handed to the VM as ClassicAPI's `C_CreatureInfo` class
//! table (`benilla-ui`'s `compat/classic_api/creature_info.rs`).
//!
//! **Why this is a second file and not a system in `chr_classes.rs`**: that file loads the table
//! for three unrelated engine readers (the pet book's name token, `UnitHasRelicSlot`, the spell
//! family) and must not learn that a Lua VM exists — `tests/ui_script_wall.rs` only lets the
//! `ui_*` family name `UiScript`. So the load stays there and the push lives here, over the same
//! [`ChrClassTable`] resource. Same split, same reason, as `chr_races.rs`/`ui_chr_races.rs`.
//!
//! Read rather than carried, for the reason `ui_chr_races.rs` gives at length: the player's own
//! copy is the authority on what a class is called, and a frozen table answers a modified realm
//! wrong. Here the display name is the column at risk; `classFile` is the token FrameXML keys its
//! class colours on. The two are independent columns in the format, and that independence is the
//! point even though **all nine shipped enUS rows happen to agree up to case** — a feed that
//! derived the token from the name would be indistinguishable on this data and wrong the moment a
//! realm renames or localizes a class, which is the same trap `ChrRaces` row 10 already walked
//! into on this install.
//!
//! Absent when the load fails — no install, or an unreadable DBC — and the VM's class table then
//! stays empty, which `GetClassInfo` answers as nil. That is indistinguishable from the gaps the
//! real 1.12 table already has at ids 6 and 10, so a caller walking ids cannot tell a chainless
//! run from a normal one and its load does not raise; it just finds no classes.

use std::collections::BTreeMap;

use bevy::ecs::system::NonSendMut;
use bevy::prelude::*;

use benilla_ui::script::{ClassInfo, UiScript};

use crate::chr_classes::ChrClassTable;

pub(crate) struct ChrClassInfoPlugin;

impl Plugin for ChrClassInfoPlugin {
    fn build(&self, app: &mut App) {
        // `PostStartup`, not `Update`: the table cannot change while the client runs, so one push
        // is the whole feed and it costs no per-tick system. The VM itself is built in `Startup`,
        // and `chr_classes.rs`'s own load is a `Startup` system after `AssetSet::Open`, so both
        // this system's inputs exist by `PostStartup`.
        app.add_systems(PostStartup, feed_class_info);
    }
}

/// Resolve the table into the VM's plain-data form, once. A row missing either string is skipped
/// rather than filled with the other: `GetClassInfo` hands both to its caller as separate fields,
/// and pfQuest tests `classFile ~= ""` before keying its bitmask on it, so a half-row is worth
/// less than no row.
fn feed_class_info(script: Option<NonSendMut<UiScript>>, table: Option<Res<ChrClassTable>>) {
    let (Some(mut script), Some(table)) = (script, table) else {
        return;
    };
    seed_class_info(&mut script, &table);
}

/// The table build itself, callable without Bevy's parameters.
///
/// Split out because a `PostStartup` system alone is **not enough**: world entry and `/reload`
/// each build a *fresh* VM, and this resource is populated once at boot, so nothing re-pushed it
/// and every post-boot VM saw an empty `C_CreatureInfo`. pfQuest builds its race/class bitmasks at
/// **file scope** from `GetClassInfo` (`database.lua:402-413`), so an empty table left
/// `GetBitByClass` answering nil and `bit.band(…, nil)` raising in `QuestFilter`
/// (`database.lua:1707`) — every frame, aborting `SearchQuests` before its queue drain, which is
/// no map icons and no tracker. `ui_script/lifecycle.rs`'s VM construction calls this directly.
pub(crate) fn seed_class_info(script: &mut UiScript, table: &ChrClassTable) {
    let classes: BTreeMap<u32, ClassInfo> = table
        .0
        .ids()
        .into_iter()
        .filter_map(|id| {
            Some((
                id,
                ClassInfo {
                    name: table.0.name(id)?.to_owned(),
                    class_file: table.0.class_file(id)?.to_owned(),
                },
            ))
        })
        .collect();
    script.set_class_info(classes);
}

#[cfg(test)]
mod tests {
    use super::*;
    use benilla_formats::ChrClasses;

    fn fed(rows: Vec<(u32, &str, &str)>) -> UiScript {
        let mut app = App::new();
        app.insert_non_send_resource(UiScript::new().expect("VM"));
        app.insert_resource(ChrClassTable(ChrClasses::from_name_rows(
            rows.into_iter()
                .map(|(id, name, file)| (id, name.to_owned(), file.to_owned())),
        )));
        app.add_systems(Update, feed_class_info);
        app.update();
        app.world_mut()
            .remove_non_send_resource::<UiScript>()
            .expect("VM")
    }

    /// The realm's own two columns reach Lua as the two separate fields `GetClassInfo` documents,
    /// **and neither is derived from the other**.
    ///
    /// The second row is the shape a realm that renames a class produces — the class-side
    /// equivalent of `ChrRaces` row 10 on this install, whose `name_lang` is "High Elf" while its
    /// `clientFileString` stays "BloodElf". It has to be written that way on purpose: every one of
    /// 1.12's nine shipped enUS rows satisfies `name:upper() == classFile`, so a fixture using
    /// only real rows would pass just as well against a feed that uppercased the name, and the
    /// property would go untested. `chr_classes.rs`'s own test asserts that coincidence
    /// explicitly, so this one is free to break it.
    #[test]
    fn the_dbc_columns_are_what_lua_reads() {
        let script = fed(vec![(1, "Warrior", "WARRIOR"), (2, "Crusader", "PALADIN")]);
        assert_eq!(
            script
                .eval::<String>("return C_CreatureInfo.GetClassInfo(1).className")
                .unwrap(),
            "Warrior"
        );
        assert_eq!(
            script
                .eval::<String>("return C_CreatureInfo.GetClassInfo(2).className")
                .unwrap(),
            "Crusader",
            "the realm's display name, whatever it says"
        );
        assert_eq!(
            script
                .eval::<String>("return C_CreatureInfo.GetClassInfo(2).classFile")
                .unwrap(),
            "PALADIN",
            "the art/colour token keeps its own spelling — not the display name uppercased, which \
             is what FrameXML keys RAID_CLASS_COLORS on and what pfQuest stores in bitclasses"
        );
    }

    /// 1.12 leaves ids 6 and 10 empty, and the feed must carry that gap through rather than
    /// compact the table: pfQuest keys `bitclasses[2^(id-1)]` off the id, so a shifted table names
    /// the wrong class for every row past the hole.
    #[test]
    fn the_tables_gaps_survive_the_feed_by_id_not_by_position() {
        let script = fed(vec![
            (5, "Priest", "PRIEST"),
            (7, "Shaman", "SHAMAN"),
            (11, "Druid", "DRUID"),
        ]);
        assert_eq!(
            script
                .eval::<String>("return C_CreatureInfo.GetClassInfo(7).classFile")
                .unwrap(),
            "SHAMAN",
            "id 7 is the Shaman even though it is the second row"
        );
        assert_eq!(
            script
                .eval::<Option<String>>("return C_CreatureInfo.GetClassInfo(6)")
                .unwrap(),
            None
        );
    }

    /// No install: the load inserts nothing, the push is skipped, and the namespace still answers
    /// nil instead of raising — so pfQuest's `for id = 1, 32` loop runs to completion and
    /// `database.lua` loads, with an empty `bitclasses`.
    #[test]
    fn a_missing_table_leaves_the_namespace_answering_nil() {
        let mut app = App::new();
        app.insert_non_send_resource(UiScript::new().expect("VM"));
        app.add_systems(Update, feed_class_info);
        app.update();
        let script = app
            .world_mut()
            .remove_non_send_resource::<UiScript>()
            .expect("VM");
        assert_eq!(
            script
                .eval::<Option<String>>("return C_CreatureInfo.GetClassInfo(1)")
                .unwrap(),
            None
        );
        script
            .run("for id = 1, 32 do local c = C_CreatureInfo.GetClassInfo(id) end")
            .expect("the walk must not raise on a chainless run");
    }

    /// The regression this seeding exists for: a VM built **after** `PostStartup` — which is every
    /// world entry and every `/reload` — must still see `C_CreatureInfo`.
    ///
    /// The systems fire once at boot, so for months every post-boot VM had an empty table. That is
    /// not cosmetic: pfQuest builds its class bitmask at **file scope** (`database.lua:402-413`)
    /// and `GetBitByClass` has no fallback, so an empty table made it answer nil and
    /// `bit.band(…, nil)` raise in `QuestFilter` every frame — 380 raises in one real session,
    /// `SearchQuests` aborting before its queue drain, no map icons.
    ///
    /// Transcribes pfQuest's own loop rather than asserting on our own shape, because what has to
    /// hold is *that addon's* table coming out non-empty.
    #[test]
    fn a_vm_built_after_boot_still_fills_pfquests_file_scope_class_bitmask() {
        let mut app = App::new();
        app.insert_resource(ChrClassTable(ChrClasses::from_name_rows([(
            1u32,
            "Warrior".to_owned(),
            "WARRIOR".to_owned(),
        )])));
        // No VM yet — exactly the ordering a world-entry VM meets: the resource is long since
        // loaded, and `PostStartup` has already come and gone.
        app.add_systems(PostStartup, feed_class_info);
        app.update();

        // Now build the VM the way `lifecycle.rs` does, and seed it the same way.
        let mut script = UiScript::new().expect("VM");
        let table = app.world().resource::<ChrClassTable>();
        seed_class_info(&mut script, table);

        assert_eq!(
            script
                .eval::<i64>(
                    "local bitclasses = {} \
                     for id = 1, 32 do \
                       local c = C_CreatureInfo.GetClassInfo(id) \
                       if c and c.classFile and c.classFile ~= \"\" then \
                         bitclasses[2 ^ (id - 1)] = c.classFile \
                       end \
                     end \
                     local n = 0 for _ in pairs(bitclasses) do n = n + 1 end \
                     return n"
                )
                .unwrap(),
            1,
            "an empty bitmask is what made GetBitByClass answer nil and bit.band raise every frame"
        );
    }
}
