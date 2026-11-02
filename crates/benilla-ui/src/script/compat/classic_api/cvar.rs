//! ClassicAPI's `CVar` namespace (`C_CVar`): typed and metadata-bearing reads over the same
//! registry the stock `GetCVar`/`SetCVar`/`GetCVarDefault`/`RegisterCVar` already use
//! (`script/cvars.rs`'s `Model::cvars`). Signatures are from the upstream repo's own `docs/API.md`
//! (fetched 2026-10-05), not from memory.
//!
//! Three of `GetCVarInfo`'s seven returns the upstream itself documents as *always* false
//! (`isStoredServerAccount`, `isStoredServerCharacter`, `isLockedFromUser`, `isSecure`) — CVars
//! live on the player's own machine and none is locked or secure. `isReadOnly` is the one the
//! upstream calls useful, and `false` here is the honest answer rather than a stub: benilla's
//! `write_cvar` (`script/cvars.rs`) refuses only a name it has *no row for*, never a registered
//! row, so `SetCVar` really does work on every CVar this answers about. A fork that later makes
//! some row refuse writes should flip this to read that, not keep a constant.

use mlua::{Lua, MultiValue, Table, Value};

use crate::script::Model;

/// `GetCVarBitfield`/`SetCVarBitfield`'s documented index range, 1-based.
const BITFIELD_RANGE: std::ops::RangeInclusive<u32> = 1..=64;

/// The lowercase key `Model::cvars` is keyed by; every CVar lookup the client makes folds case.
fn key_of(name: &str) -> String {
    name.to_ascii_lowercase()
}

/// A registered row's current value, `None` for a name with no row — the distinction every
/// function here keeps, so "no such CVar" stays apart from "set to an empty string".
fn value_of(model: &Model, name: &str) -> Option<String> {
    model.cvars.get(&key_of(name)).map(|s| s.value.clone())
}

/// The upstream's documented coercion for `GetCVarBool`: `"1"` and any non-zero numeric are true,
/// `"true"` in any case is true, and `"0"`, empty, or any other non-numeric word is false.
fn coerce_bool(value: &str) -> bool {
    let v = value.trim();
    if v.eq_ignore_ascii_case("true") {
        return true;
    }
    v.parse::<f64>().is_ok_and(|n| n != 0.0)
}

/// The bitfield value as a `u64`: a CVar holding a non-numeric string reads as 0, so a fresh
/// `RegisterCVar("flags", "0")` and a garbage one behave the same rather than raising.
fn bits_of(value: &str) -> u64 {
    value.trim().parse::<u64>().unwrap_or(0)
}

pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;

    // GetCVarInfo(name) → seven values, nil for a name with no row.
    t.set(
        "GetCVarInfo",
        lua.create_function(|lua, name: Option<String>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(slot) = name.as_deref().and_then(|n| model.cvars.get(&key_of(n))) else {
                return Ok(MultiValue::new());
            };
            Ok(MultiValue::from_vec(vec![
                Value::String(lua.create_string(&slot.value)?),
                Value::String(lua.create_string(&slot.default)?),
                Value::Boolean(false), // isStoredServerAccount: settings are local
                Value::Boolean(false), // isStoredServerCharacter
                Value::Boolean(false), // isLockedFromUser
                Value::Boolean(false), // isSecure
                // isReadOnly: see this file's header — `write_cvar` refuses no registered row.
                Value::Boolean(false),
            ]))
        })?,
    )?;

    // DoesCVarExist(name) → true exactly when GetCVar/SetCVar work on it, which is "has a row".
    // A non-string argument is false rather than a raise, as the upstream documents.
    t.set(
        "DoesCVarExist",
        lua.create_function(|lua, name: Value| {
            let Value::String(name) = name else {
                return Ok(false);
            };
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(model.cvars.contains_key(&key_of(name.to_str()?.as_ref())))
        })?,
    )?;

    // AreCVarsLoaded() → always true. The upstream says the same and why: settings are read while
    // the client starts, before any Lua exists to ask, and none are fetched over the network.
    t.set("AreCVarsLoaded", lua.create_function(|_, ()| Ok(true))?)?;

    // GetCVarBool(cvar) → the value coerced, nil for no row, so false and absent stay apart.
    t.set(
        "GetCVarBool",
        lua.create_function(|lua, name: Option<String>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(name
                .as_deref()
                .and_then(|n| value_of(&model, n))
                .map(|v| coerce_bool(&v)))
        })?,
    )?;

    // GetCVarBitfield(name, index) → one bit, nil outside 1..=64 or for no row.
    t.set(
        "GetCVarBitfield",
        lua.create_function(|lua, (name, index): (Option<String>, Option<u32>)| {
            let Some(index) = index.filter(|i| BITFIELD_RANGE.contains(i)) else {
                return Ok(None);
            };
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(name
                .as_deref()
                .and_then(|n| value_of(&model, n))
                .map(|v| bits_of(&v) & (1u64 << (index - 1)) != 0))
        })?,
    )?;

    // SetCVarBitfield(name, index, value) → whether it worked. Routed through the stock
    // `write_cvar`, so the change queues to the host and the config dirties exactly as a
    // `SetCVar` would; every other bit is left alone.
    t.set(
        "SetCVarBitfield",
        lua.create_function(
            |lua, (name, index, on): (Option<String>, Option<u32>, bool)| {
                let (Some(name), Some(index)) =
                    (name, index.filter(|i| BITFIELD_RANGE.contains(i)))
                else {
                    return Ok(false);
                };
                let mut model = lua.app_data_mut::<Model>().expect("model app_data");
                let Some(current) = value_of(&model, &name) else {
                    return Ok(false);
                };
                let bit = 1u64 << (index - 1);
                let next = if on {
                    bits_of(&current) | bit
                } else {
                    bits_of(&current) & !bit
                };
                Ok(crate::script::cvars::write_cvar(
                    &mut model,
                    &name,
                    next.to_string(),
                    None,
                ))
            },
        )?,
    )?;

    // SetTempCVar(name, value) → change for this session only. The first call remembers the
    // pre-temp value in `CvarSlot::temp_original`, which `UiScript::cvars_snapshot` reports to the
    // saver in place of the override, so the file keeps the saved value. A second call on an
    // already-overridden row does not move that memory. Returns nothing.
    t.set(
        "SetTempCVar",
        lua.create_function(|lua, (name, value): (Option<String>, Option<String>)| {
            let (Some(name), Some(value)) = (name, value) else {
                return Ok(());
            };
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            let Some(before) = value_of(&model, &name) else {
                return Ok(());
            };
            crate::script::cvars::write_cvar(&mut model, &name, value, None);
            if let Some(slot) = model.cvars.get_mut(&key_of(&name)) {
                slot.temp_original.get_or_insert(before);
            }
            Ok(())
        })?,
    )?;

    // RemoveTempCVar(name) → put back the value from before the first SetTempCVar. A row with no
    // override standing is left alone. Returns nothing.
    t.set(
        "RemoveTempCVar",
        lua.create_function(|lua, name: Option<String>| {
            let Some(name) = name else { return Ok(()) };
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            let Some(before) = model
                .cvars
                .get_mut(&key_of(&name))
                .and_then(|s| s.temp_original.take())
            else {
                return Ok(());
            };
            crate::script::cvars::write_cvar(&mut model, &name, before, None);
            Ok(())
        })?,
    )?;

    Ok(t)
}

/// `GetCVarBool(name)`: the bare global, which 1.12 has not got — the reference capture of the
/// client's own `_G` (`reference/1.12-globals.tsv`) lists `GetCVar` and `GetCVarDefault` and
/// nothing else of the family, while `ClassicAPI.dll` carries the name in its own string pool, so
/// it is part of the client this build announces itself as.
///
/// A real boolean, as the name says and as upstream documents, and **nil for a name with no row**
/// — so a caller can tell "there is no such CVar" from "it is off", which a blanket `false` would
/// hide. `Cinematic/Camera.lua:493` reads `ActionButtonUseKeyDown` through it to decide whether
/// its cast button fires on key down or up.
pub(super) fn install_globals(lua: &Lua) -> mlua::Result<()> {
    // `GetFileIDFromPath(path)`: the id a later client would give a path, for an addon that
    // round-trips one — OpenMapClassic asks for it. Answers only what `script/file_ids.rs` knows
    // (the ids the installed addons themselves annotate) and nil otherwise, because minting a
    // synthetic number would hand back an id no other client agrees with.
    lua.globals().set(
        "GetFileIDFromPath",
        lua.create_function(|_, path: Option<String>| {
            Ok(path
                .as_deref()
                .and_then(crate::script::file_ids::file_id_for_path))
        })?,
    )?;
    lua.globals().set(
        "GetCVarBool",
        lua.create_function(|lua, name: Option<String>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(slot) = name.as_deref().and_then(|n| model.cvars.get(&key_of(n))) else {
                return Ok(mlua::Value::Nil);
            };
            // The same reading `GetCVar`'s consumers use: "0" and an empty value are off, anything
            // else is on, so "1", "0.4" and "true" all behave as the sound rows expect.
            let on = !matches!(slot.value.as_str(), "" | "0" | "0.0" | "false");
            Ok(mlua::Value::Boolean(on))
        })?,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    /// A VM with two rows registered the way the host does, one off its default.
    fn script() -> UiScript {
        let s = UiScript::new().unwrap();
        s.register_cvars([("MasterVolume", "1"), ("myFlags", "0")]);
        s
    }

    #[test]
    fn get_cvar_info_reports_value_default_and_five_falses() {
        let s = script();
        let (value, default, acct, chr, locked, secure, read_only) = s
            .eval::<(String, String, bool, bool, bool, bool, bool)>(
                r#"return C_CVar.GetCVarInfo("MasterVolume")"#,
            )
            .unwrap();
        assert_eq!((value.as_str(), default.as_str()), ("1", "1"));
        assert!(!acct && !chr && !locked && !secure);
        assert!(
            !read_only,
            "benilla's write_cvar refuses no registered row, so nothing is read-only"
        );

        // Seven values on the hit, and nothing at all on the miss — not a row of nils.
        assert_eq!(s.arity(r#"C_CVar.GetCVarInfo("MasterVolume")"#).unwrap(), 7);
        assert_eq!(s.arity(r#"C_CVar.GetCVarInfo("nope")"#).unwrap(), 0);
    }

    #[test]
    fn does_cvar_exist_matches_get_cvar_info_and_folds_case() {
        let s = script();
        assert!(s
            .eval::<bool>(r#"return C_CVar.DoesCVarExist("mastervolume")"#)
            .unwrap());
        assert!(!s
            .eval::<bool>(r#"return C_CVar.DoesCVarExist("doesNotExist")"#)
            .unwrap());
        assert!(
            !s.eval::<bool>("return C_CVar.DoesCVarExist(42)").unwrap(),
            "a non-string is false, not a raise"
        );
        // The upstream's own stated invariant.
        assert!(s
            .eval::<bool>(
                r#"local n = "MasterVolume"
                   return C_CVar.DoesCVarExist(n) == (C_CVar.GetCVarInfo(n) ~= nil)"#
            )
            .unwrap());
        assert!(s.eval::<bool>("return C_CVar.AreCVarsLoaded()").unwrap());
    }

    #[test]
    fn get_cvar_bool_follows_the_documented_coercion_table() {
        let s = script();
        let probe = |s: &UiScript, stored: &str| {
            s.run(&format!(r#"SetCVar("myFlags", "{stored}")"#))
                .unwrap();
            s.eval::<Option<bool>>(r#"return C_CVar.GetCVarBool("myFlags")"#)
                .unwrap()
        };
        assert_eq!(probe(&s, "1"), Some(true));
        assert_eq!(probe(&s, "42"), Some(true));
        assert_eq!(probe(&s, "-3"), Some(true));
        assert_eq!(probe(&s, "TRUE"), Some(true), "case-insensitive");
        assert_eq!(probe(&s, "0"), Some(false));
        assert_eq!(probe(&s, ""), Some(false));
        assert_eq!(probe(&s, "on"), Some(false), "a non-numeric word is false");
        assert_eq!(
            s.eval::<Option<bool>>(r#"return C_CVar.GetCVarBool("nope")"#)
                .unwrap(),
            None,
            "nil for no row, distinguishable from false"
        );
    }

    #[test]
    fn bitfields_are_independent_and_round_trip_through_the_stock_value() {
        let s = script();
        s.run(
            r#"C_CVar.SetCVarBitfield("myFlags", 1, true)
               C_CVar.SetCVarBitfield("myFlags", 5, true)"#,
        )
        .unwrap();
        // The upstream's own worked example: bits 1 and 5 are 1 + 16.
        assert_eq!(
            s.eval::<String>(r#"return GetCVar("myFlags")"#).unwrap(),
            "17"
        );
        assert_eq!(
            s.eval::<Option<bool>>(r#"return C_CVar.GetCVarBitfield("myFlags", 5)"#)
                .unwrap(),
            Some(true)
        );
        assert_eq!(
            s.eval::<Option<bool>>(r#"return C_CVar.GetCVarBitfield("myFlags", 2)"#)
                .unwrap(),
            Some(false)
        );

        // Clearing one leaves the other.
        s.run(r#"C_CVar.SetCVarBitfield("myFlags", 1, false)"#)
            .unwrap();
        assert_eq!(
            s.eval::<String>(r#"return GetCVar("myFlags")"#).unwrap(),
            "16"
        );

        // Out of range and unknown rows: nil from the getter, false from the setter.
        for index in ["0", "65"] {
            assert_eq!(
                s.eval::<Option<bool>>(&format!(
                    r#"return C_CVar.GetCVarBitfield("myFlags", {index})"#
                ))
                .unwrap(),
                None,
                "index {index} is outside 1..=64"
            );
            assert!(!s
                .eval::<bool>(&format!(
                    r#"return C_CVar.SetCVarBitfield("myFlags", {index}, true)"#
                ))
                .unwrap());
        }
        assert!(!s
            .eval::<bool>(r#"return C_CVar.SetCVarBitfield("nope", 1, true)"#)
            .unwrap());
    }

    /// The whole point of a temp CVar: live for Lua, absent from what the saver writes.
    #[test]
    fn a_temp_cvar_is_live_for_lua_but_the_snapshot_still_reports_the_saved_value() {
        let s = script();
        s.run(r#"SetCVar("MasterVolume", "0.3")"#).unwrap();

        s.run(r#"C_CVar.SetTempCVar("MasterVolume", "0.9")"#)
            .unwrap();
        assert_eq!(
            s.eval::<String>(r#"return GetCVar("MasterVolume")"#)
                .unwrap(),
            "0.9",
            "the game uses the new value at once"
        );
        let saved = |s: &UiScript| {
            s.cvars_snapshot()
                .into_iter()
                .find(|(n, _, _)| n == "MasterVolume")
                .map(|(_, v, _)| v)
                .unwrap()
        };
        assert_eq!(
            saved(&s),
            "0.3",
            "…but the saver still sees the pre-temp value, so Config.wtf keeps it"
        );

        // A second override does not overwrite the remembered pre-temp value.
        s.run(r#"C_CVar.SetTempCVar("MasterVolume", "0.5")"#)
            .unwrap();
        assert_eq!(saved(&s), "0.3");

        s.run(r#"C_CVar.RemoveTempCVar("MasterVolume")"#).unwrap();
        assert_eq!(
            s.eval::<String>(r#"return GetCVar("MasterVolume")"#)
                .unwrap(),
            "0.3",
            "Remove puts back the value from before the first SetTempCVar"
        );
        assert_eq!(saved(&s), "0.3");

        // A row with no override standing is left alone.
        s.run(r#"C_CVar.RemoveTempCVar("MasterVolume")"#).unwrap();
        assert_eq!(
            s.eval::<String>(r#"return GetCVar("MasterVolume")"#)
                .unwrap(),
            "0.3"
        );
    }
}
