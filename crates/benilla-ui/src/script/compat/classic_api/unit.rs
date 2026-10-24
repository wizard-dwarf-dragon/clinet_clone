//! ClassicAPI's `Unit` namespace (bare globals, not a `C_*` table): later-client additions 1.12
//! has neither of.

use mlua::Lua;

use crate::script::unit::{guid_token, token_guid};
use crate::script::Model;

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();

    // UnitGUID(unit): reuses SuperWoW's own `guid_token`/`Model::unit` plumbing, so a GUID from
    // either round-trips through both.
    g.set(
        "UnitGUID",
        lua.create_function(|lua, token: Option<String>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(token
                .as_deref()
                .and_then(|t| model.unit(t))
                .filter(|u| u.guid != 0)
                .map(|u| guid_token(u.guid)))
        })?,
    )?;

    // UnitTokenFromGUID(guid): the other half of UnitGUID — the token key currently naming that
    // GUID, nil if nothing reachable right now carries it (the same reach limit as SuperWoW's
    // raw-GUID-as-unit-id arm in `Model::unit`: whatever's reachable by name this tick, not every
    // loaded object).
    g.set(
        "UnitTokenFromGUID",
        lua.create_function(|lua, guid: Option<String>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(guid
                .as_deref()
                .and_then(token_guid)
                .and_then(|g| model.token_for_guid(g))
                .map(str::to_owned))
        })?,
    )?;

    // `GetPlayerGuid()` / `IsPlayerGuid(guid)`. **Not DLL exports**: ClassicAPI ships them as two
    // lines of its own embedded Lua, which `strings ClassicAPI.dll` quotes verbatim —
    // `function GetPlayerGuid() return UnitGUID("player") end` and
    // `function IsPlayerGuid(guid) return guid == GetPlayerGuid() end`. They are built here, in
    // Rust, off the same `Model::unit` read `UnitGUID` above uses, so the three answers cannot
    // disagree and nothing holds a Lua `Function` across ticks (`LUAI_MAXCSTACK`).
    //
    // They are load-bearing for the nampower aura events (`benilla-app`'s `ui_cast_events.rs`,
    // `ui_aura.rs`): every handler of `AURA_CAST_ON_*` and `DEBUFF_*_OTHER` in this install calls
    // one of them **unguarded** on the first line it needs a caster —
    // `pfUI/libs/libdebuff.lua:1143` (`local myGuid = GetPlayerGuid()`), `:1256`
    // (`IsPlayerGuid(targetGuid)`), `:1407`, and `pfUI/modules/innervatecall.lua:66`
    // (`if not IsPlayerGuid(casterGuid) then return end`). Firing those events while these were
    // nil would turn a dead feature into a per-event Lua error, which is the same mistake in the
    // other direction.
    g.set(
        "GetPlayerGuid",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(model
                .unit("player")
                .filter(|u| u.guid != 0)
                .map(|u| guid_token(u.guid)))
        })?,
    )?;
    // Upstream compares the raw argument against `GetPlayerGuid()` with `==`, so a unit *token*
    // ("player") answers false there and does here too: this is a GUID predicate, and the one
    // caller that passes a token would be asking the wrong question of it.
    g.set(
        "IsPlayerGuid",
        lua.create_function(|lua, guid: Option<String>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let mine = model.unit("player").filter(|u| u.guid != 0).map(|u| u.guid);
            Ok(match (guid.as_deref().and_then(token_guid), mine) {
                (Some(g), Some(m)) => g == m,
                _ => false,
            })
        })?,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::script::{UiScript, UnitState};

    #[test]
    fn unit_guid_and_unit_token_from_guid_round_trip() {
        let mut s = UiScript::new().unwrap();
        s.set_unit(
            "target",
            Some(UnitState {
                exists: true,
                guid: 99,
                ..Default::default()
            }),
        );

        let guid = s.eval::<String>(r#"return UnitGUID("target")"#).unwrap();
        // "0x" + 16 digits: the realm writes `0x` + 16 uppercase digits (`unit::guid_token`).
        assert_eq!(guid.len(), 18);
        assert!(guid.starts_with("0x"));
        assert_eq!(
            s.eval::<String>(&format!(r#"return UnitTokenFromGUID("{guid}")"#))
                .unwrap(),
            "target"
        );
        assert_eq!(
            s.eval::<Option<String>>(r#"return UnitGUID("pet")"#)
                .unwrap(),
            None
        );
    }

    /// ClassicAPI's own two lines, reproduced: `GetPlayerGuid()` is `UnitGUID("player")` and
    /// `IsPlayerGuid` is an `==` against it. The nampower aura-event handlers call both unguarded.
    #[test]
    fn get_player_guid_is_unit_guid_of_player_and_is_player_guid_compares_against_it() {
        let mut s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<Option<String>>("return GetPlayerGuid()").unwrap(),
            None,
            "no avatar yet: nil, exactly as UnitGUID(\"player\") answers then"
        );
        assert!(
            !s.eval::<bool>(r#"return IsPlayerGuid("0000000000000001")"#)
                .unwrap(),
            "with no player GUID known nothing is the player"
        );
        s.set_unit(
            "player",
            Some(UnitState {
                exists: true,
                guid: 0x4321,
                ..Default::default()
            }),
        );
        let mine = s.eval::<String>("return GetPlayerGuid()").unwrap();
        assert_eq!(
            mine,
            s.eval::<String>(r#"return UnitGUID("player")"#).unwrap(),
            "one source of truth: both read Model::unit(\"player\")"
        );
        assert!(s
            .eval::<bool>(&format!(r#"return IsPlayerGuid("{mine}")"#))
            .unwrap());
        assert!(!s
            .eval::<bool>(r#"return IsPlayerGuid("0000000000004322")"#)
            .unwrap());
        assert!(
            !s.eval::<bool>(r#"return IsPlayerGuid("player")"#).unwrap(),
            "a token is not a GUID: upstream's `guid == GetPlayerGuid()` says false too"
        );
        assert!(!s.eval::<bool>("return IsPlayerGuid()").unwrap());
    }
}
