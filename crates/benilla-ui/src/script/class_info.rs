//! The class table ([`ClassInfo`]), fed once per session for ClassicAPI's `C_CreatureInfo`
//! (`compat/classic_api/creature_info.rs`).
//!
//! Static for a session, like the race table beside it (`race_info.rs`): `ChrClasses.dbc` cannot
//! change while the client runs. The app reads it (`benilla-app`'s `ui_chr_classes.rs`) and hands
//! over the resolved strings, because this crate holds no DBC — the same boundary that keeps every
//! other table out.

use std::collections::BTreeMap;

use mlua::Lua;

use super::ClassInfo;

/// Seed `LOCALIZED_CLASS_NAMES_MALE`/`_FEMALE` as empty tables, before any class data is fed.
///
/// ClassicAPI publishes both at load, so a consumer may read them in an addon's own file scope —
/// and pfUI does, inverting the male one (`pfUI.lua:227`). `tInvert(nil)` raises, where
/// `tInvert({})` answers an empty map, so the table existing from the start is the difference
/// between a load error and a class lookup that finds nothing until
/// [`UiScript::set_class_info`] fills it. A run with no patch chain never gets further than this.
pub(in crate::script) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    g.set("LOCALIZED_CLASS_NAMES_MALE", lua.create_table()?)?;
    g.set("LOCALIZED_CLASS_NAMES_FEMALE", lua.create_table()?)?;
    Ok(())
}

impl super::UiScript {
    /// Replace the class table. Called once, at startup, when the patch chain is readable; a run
    /// with no install never calls it and the table stays empty, which `GetClassInfo` answers as
    /// "no such class" rather than as an error.
    pub fn set_class_info(&mut self, classes: BTreeMap<u32, ClassInfo>) {
        self.publish_localized_class_names(&classes);
        self.model_mut().class_info = classes;
    }

    /// Publish `LOCALIZED_CLASS_NAMES_MALE`/`_FEMALE`, the later client's token → display-name
    /// tables, from the same two `ChrClasses` columns. Not 1.12 globals; ClassicAPI backports
    /// them, and this tree already half-built the pair — [`ClassInfo::class_file`]'s own doc says
    /// the token is what FrameXML keys them on, and `compat/classic_api/lua_ext.rs`'s `tInvert`
    /// exists precisely because pfUI flips this table (`pfUI.lua:227`).
    ///
    /// Without it that flip inverts `nil`, so `pfUI.env.L["class"]` is **empty** and every lookup
    /// through it quietly finds no class: the guild roster's colours and class icons
    /// (`modules/socialmod.lua:18`), the friends list's, and `modules/panel.lua:359`. Nothing
    /// raises — the module tests `if class then` and skips — which is why this read as "pfUI just
    /// doesn't colour those lists here".
    ///
    /// Both tables carry the same string. 1.12's `ChrClasses.dbc` has one name column, so the
    /// gendered pair later clients ship cannot be derived from this data; publishing `_FEMALE` as
    /// a copy is what the backport can honestly say, and leaving it out would hand a caller nil
    /// where the other table answers.
    fn publish_localized_class_names(&mut self, classes: &BTreeMap<u32, ClassInfo>) {
        let lua = self.lua();
        let Ok(male) = lua.create_table() else { return };
        let Ok(female) = lua.create_table() else {
            return;
        };
        for info in classes.values() {
            if info.class_file.is_empty() {
                continue;
            }
            if male
                .set(info.class_file.as_str(), info.name.as_str())
                .is_err()
                || female
                    .set(info.class_file.as_str(), info.name.as_str())
                    .is_err()
            {
                return;
            }
        }
        let g = lua.globals();
        let _ = g.set("LOCALIZED_CLASS_NAMES_MALE", male);
        let _ = g.set("LOCALIZED_CLASS_NAMES_FEMALE", female);
    }
}
