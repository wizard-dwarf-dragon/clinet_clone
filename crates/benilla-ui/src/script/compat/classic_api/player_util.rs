//! `PlayerUtil`: the local player's class facts and speed. `GetClassFile` is here, in Rust; the
//! rest of the namespace (`GetClassName`, `GetClassID`, `GetClassInfo`, `GetClassColor`,
//! `GetCurrentSpeed`) is `lua/player_util.lua`, over `UnitClass`, `UnitClassBase` and
//! `GetUnitSpeed`.
//!
//! This install's pfQuest calls it at **file scope**:
//!
//! ```lua
//! -- pfQuest/database.lua:886, gating the druid-only Moonglade flight points
//! local isdruid = PlayerUtil.GetClassFile() == "DRUID"
//! ```
//!
//! "Class file" is the engine's own name for the locale-independent token (`"DRUID"`, not
//! `"Druid"`), and this client already answers exactly that fact as `UnitClass("player")`'s
//! **second** return. So this reads the same `PlayerRecord::class` pair that binding reads, rather
//! than a parallel source that could disagree with the class colour drawn next to it.
//!
//! The specialization getters of the later clients (`GetCurrentSpecID`, `GetSpecName`, …) and
//! `CanUseClassTalents` describe a system 1.12 does not have and are not built.

use mlua::{Lua, Table};

use crate::script::Model;

pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;

    // nil before the player record lands, which is the same answer `UnitClass("player")` gives
    // then — and the right one here: the call site is `== "DRUID"`, so nil reads as "not a druid"
    // rather than raising inside a module-scope `local`.
    t.set(
        "GetClassFile",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(model
                .player_record
                .class
                .as_ref()
                .map(|(_localized, file)| file.clone()))
        })?,
    )?;

    Ok(t)
}

#[cfg(test)]
mod tests {
    use crate::script::unit::PlayerRecord;
    use crate::script::UiScript;

    /// The record the app seeds at Enter World; only the class pair matters here.
    fn druid() -> PlayerRecord {
        PlayerRecord {
            name: "Thornwood".into(),
            race: Some(("Tauren".into(), "Tauren".into())),
            class: Some(("Druid".into(), "DRUID".into())),
            sex: 2,
        }
    }

    /// It is the *second* return of `UnitClass("player")` — the token, not the display name. A
    /// getter that answered the first would compare `"Druid" == "DRUID"` and silently hide the
    /// druid-only flight points from druids.
    #[test]
    fn it_is_unit_class_players_token_and_not_its_display_name() {
        let s = UiScript::new().unwrap();
        s.set_player_record(druid());
        assert_eq!(
            s.eval::<String>("return PlayerUtil.GetClassFile()")
                .unwrap(),
            "DRUID"
        );
        assert_eq!(
            s.eval::<String>("local _, f = UnitClass(\"player\") return f")
                .unwrap(),
            "DRUID",
            "the two must read the same pair, so they cannot drift"
        );
        // pfQuest's exact line (`database.lua:886`).
        assert!(s
            .eval::<bool>(r#"return PlayerUtil.GetClassFile() == "DRUID""#)
            .unwrap());
    }

    /// Before the record lands there is no class, and the call site is a module-scope `local` —
    /// so nil, never a raise.
    #[test]
    fn an_unresolved_player_is_nil_and_the_call_site_still_loads() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<Option<String>>("return PlayerUtil.GetClassFile()")
                .unwrap(),
            None
        );
        s.run(r#"isdruid = PlayerUtil.GetClassFile() == "DRUID""#)
            .expect("the module-scope local must not raise");
        assert!(!s.eval::<bool>("return isdruid").unwrap());
    }
}
