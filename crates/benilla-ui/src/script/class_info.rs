//! The class table ([`ClassInfo`]), fed once per session for ClassicAPI's `C_CreatureInfo`
//! (`compat/classic_api/creature_info.rs`).
//!
//! Static for a session, like the race table beside it (`race_info.rs`): `ChrClasses.dbc` cannot
//! change while the client runs. The app reads it (`benilla-app`'s `ui_chr_classes.rs`) and hands
//! over the resolved strings, because this crate holds no DBC — the same boundary that keeps every
//! other table out.

use std::collections::BTreeMap;

use super::ClassInfo;

impl super::UiScript {
    /// Replace the class table. Called once, at startup, when the patch chain is readable; a run
    /// with no install never calls it and the table stays empty, which `GetClassInfo` answers as
    /// "no such class" rather than as an error.
    pub fn set_class_info(&mut self, classes: BTreeMap<u32, ClassInfo>) {
        self.model_mut().class_info = classes;
    }
}
