//! ClassicAPI's `CVar` namespace (`C_CVar`): typed and metadata-bearing reads over the same
//! registry the stock `GetCVar`/`SetCVar`/`GetCVarDefault`/`RegisterCVar` already use
//! (`script/cvars.rs`'s `Model::cvars`). Signatures are from the upstream repo's own `docs/API.md`
//! (fetched 2026-10-05), not from memory.
//!
//! Four of `GetCVarInfo`'s seven returns are documented as *always* false
//! (`isStoredServerAccount`, `isStoredServerCharacter`, `isLockedFromUser`, `isSecure`) — CVars
//! live on the player's own machine and none is locked or secure. `isReadOnly` is the real one:
//! it answers `script/cvars.rs`'s `is_read_only`, the same predicate every writer here and the
//! stock `SetCVar` refuse on, so it says in advance whether a write will land.
//!
//! The namespace carries no `GetCVar`, `GetCVarDefault` or `RegisterCVar`: ClassicAPI defines
//! those as the bare globals only.

use mlua::{Lua, MultiValue, Table, Value};

use crate::script::cvars::{is_read_only, write_cvar};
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

/// `C_CVar.GetCVarBool`'s coercion: the value's leading integer, read as C's `atoi` reads one
/// (an optional sign, then digits, stopping at the first other character), is non-zero; or the
/// value is `"true"` in any case. So `"42"` and `"-3"` are true, and `"0"`, `"0.5"`, an empty
/// value and any other word are false.
fn coerce_bool(value: &str) -> bool {
    if value.eq_ignore_ascii_case("true") {
        return true;
    }
    let digits = value.strip_prefix(['-', '+']).unwrap_or(value);
    digits
        .bytes()
        .take_while(u8::is_ascii_digit)
        .any(|d| d != b'0')
}

/// The bitfield value as a `u64`: a CVar holding a non-numeric string reads as 0, so a fresh
/// `RegisterCVar("flags", "0")` and a garbage one behave the same rather than raising.
fn bits_of(value: &str) -> u64 {
    value.trim().parse::<u64>().unwrap_or(0)
}

/// A CVar name as the writers take it: a string, or a number read as its text.
fn text_arg(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.to_string_lossy()),
        Value::Integer(i) => Some(i.to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// A value as `C_CVar.SetCVar` takes it: a string or a number as its text, nil as `"0"`, and
/// `None` for anything else, which is a usage error there.
fn value_arg(v: &Value) -> Option<String> {
    match v {
        Value::Nil => Some("0".to_string()),
        other => text_arg(other),
    }
}

/// The two refusals the temp pair shares with `SetCVar`: no such row, and a read-only one.
fn temp_target(model: &Model, name: &str) -> mlua::Result<()> {
    if !model.cvars.contains_key(&key_of(name)) {
        return Err(mlua::Error::runtime(format!(
            "Couldn't find CVar named '{name}'"
        )));
    }
    if is_read_only(name) {
        return Err(mlua::Error::runtime(format!("\"{name}\" is read-only")));
    }
    Ok(())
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
                Value::Boolean(is_read_only(&slot.name)),
            ]))
        })?,
    )?;

    // SetCVar(name [, value]) → true when written, false for a read-only row, nothing for a name
    // with no row. A missing value writes "0". The write is the stock `SetCVar`'s own.
    t.set(
        "SetCVar",
        lua.create_function(|lua, (name, value): (Value, Value)| {
            const USAGE: &str = "Usage: local success = C_CVar.SetCVar(name [, value])";
            let (Some(name), Some(value)) = (text_arg(&name), value_arg(&value)) else {
                return Err(mlua::Error::runtime(USAGE));
            };
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            if !model.cvars.contains_key(&key_of(&name)) {
                return Ok(MultiValue::new());
            }
            let written = write_cvar(&mut model, &name, value, None);
            Ok(MultiValue::from_vec(vec![Value::Boolean(written)]))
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
                Ok(write_cvar(&mut model, &name, next.to_string(), None))
            },
        )?,
    )?;

    // SetTempCVar(name, value) → change for this session only. The first call remembers the
    // pre-temp value in `CvarSlot::temp_original`, which `UiScript::cvars_snapshot` reports to the
    // saver in place of the override, so the file keeps the saved value. A second call on an
    // already-overridden row does not move that memory. A value that is neither a string nor a
    // number writes "0". Returns nothing.
    t.set(
        "SetTempCVar",
        lua.create_function(|lua, (name, value): (Value, Value)| {
            let Some(name) = text_arg(&name) else {
                return Err(mlua::Error::runtime(
                    "Usage: C_CVar.SetTempCVar(\"cvar\", value)",
                ));
            };
            let value = text_arg(&value).unwrap_or_else(|| "0".to_string());
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            temp_target(&model, &name)?;
            // Taken before the write, which drops an override's memory as any plain write does.
            let saved = model.cvars.get_mut(&key_of(&name)).map(|slot| {
                slot.temp_original
                    .take()
                    .unwrap_or_else(|| slot.value.clone())
            });
            write_cvar(&mut model, &name, value, None);
            if let Some(slot) = model.cvars.get_mut(&key_of(&name)) {
                slot.temp_original = saved;
            }
            Ok(())
        })?,
    )?;

    // RemoveTempCVar(name) → put back the value from before the first SetTempCVar. A row with no
    // override standing is left alone. Returns nothing.
    t.set(
        "RemoveTempCVar",
        lua.create_function(|lua, name: Value| {
            let Some(name) = text_arg(&name) else {
                return Err(mlua::Error::runtime(
                    "Usage: C_CVar.RemoveTempCVar(\"cvar\")",
                ));
            };
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            temp_target(&model, &name)?;
            let Some(before) = model
                .cvars
                .get_mut(&key_of(&name))
                .and_then(|s| s.temp_original.take())
            else {
                return Ok(());
            };
            write_cvar(&mut model, &name, before, None);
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
    use super::super::raised;
    use crate::script::UiScript;

    /// A VM with two rows registered the way the host does, one off its default.
    fn script() -> UiScript {
        let s = UiScript::new().unwrap();
        s.register_cvars([("MasterVolume", "1"), ("myFlags", "0")]);
        s
    }

    #[test]
    fn get_cvar_info_reports_value_default_and_whether_a_write_lands() {
        let s = script();
        let (value, default, acct, chr, locked, secure, read_only) = s
            .eval::<(String, String, bool, bool, bool, bool, bool)>(
                r#"return C_CVar.GetCVarInfo("MasterVolume")"#,
            )
            .unwrap();
        assert_eq!((value.as_str(), default.as_str()), ("1", "1"));
        assert!(!acct && !chr && !locked && !secure);
        assert!(!read_only, "an ordinary row takes a write");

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
        assert_eq!(probe(&s, "0.5"), Some(false), "the leading integer is 0");
        assert_eq!(probe(&s, "007"), Some(true));
        assert_eq!(probe(&s, " 1"), Some(false), "no leading space is skipped");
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

    #[test]
    fn set_cvar_answers_true_false_or_nothing() {
        let s = script();
        s.register_cvars([("realmList", "logon.example.org")]);
        assert!(s
            .eval::<bool>(r#"return C_CVar.SetCVar("myFlags", 2) == true"#)
            .unwrap());
        assert_eq!(
            s.eval::<String>(r#"return GetCVar("myFlags")"#).unwrap(),
            "2"
        );
        assert!(s
            .eval::<bool>(r#"return C_CVar.SetCVar("myFlags", 1.5)"#)
            .unwrap());
        assert_eq!(
            s.eval::<String>(r#"return GetCVar("myFlags")"#).unwrap(),
            "1.5"
        );
        assert!(s
            .eval::<bool>(r#"return C_CVar.SetCVar("myFlags")"#)
            .unwrap());
        assert_eq!(
            s.eval::<String>(r#"return GetCVar("myFlags")"#).unwrap(),
            "0"
        );
        assert!(s
            .eval::<bool>(r#"return C_CVar.SetCVar("realmList", "x") == false"#)
            .unwrap());
        assert_eq!(
            s.eval::<String>(r#"return GetCVar("realmList")"#).unwrap(),
            "logon.example.org"
        );
        assert_eq!(s.arity(r#"C_CVar.SetCVar("doesNotExist", 1)"#).unwrap(), 0);
        let usage = "Usage: local success = C_CVar.SetCVar(name [, value])";
        for call in [
            r#"C_CVar.SetCVar({}, 1)"#,
            r#"C_CVar.SetCVar(nil, 1)"#,
            r#"C_CVar.SetCVar("myFlags", true)"#,
            r#"C_CVar.SetCVar("myFlags", {})"#,
        ] {
            assert_eq!(raised(&s, call), usage, "{call}");
        }
    }

    #[test]
    fn a_read_only_row_says_so_and_refuses_the_bitfield_and_temp_writers() {
        let s = script();
        s.register_cvars([("realmList", "7")]);
        assert!(s
            .eval::<bool>(r#"return select(7, C_CVar.GetCVarInfo("realmList"))"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return C_CVar.SetCVarBitfield("realmList", 4, true) == false"#)
            .unwrap());
        assert_eq!(
            raised(&s, r#"C_CVar.SetTempCVar("realmList", "x")"#),
            r#""realmList" is read-only"#
        );
        assert_eq!(
            raised(&s, r#"C_CVar.RemoveTempCVar("realmList")"#),
            r#""realmList" is read-only"#
        );
        assert_eq!(
            s.eval::<String>(r#"return GetCVar("realmList")"#).unwrap(),
            "7"
        );
    }

    #[test]
    fn the_temp_pair_raises_on_a_miss_and_a_plain_write_replaces_the_override() {
        let s = script();
        assert_eq!(
            raised(&s, r#"C_CVar.SetTempCVar("nope", "1")"#),
            "Couldn't find CVar named 'nope'"
        );
        assert_eq!(
            raised(&s, r#"C_CVar.RemoveTempCVar("nope")"#),
            "Couldn't find CVar named 'nope'"
        );
        assert_eq!(
            raised(&s, "C_CVar.SetTempCVar({}, 1)"),
            r#"Usage: C_CVar.SetTempCVar("cvar", value)"#
        );
        assert_eq!(
            raised(&s, "C_CVar.RemoveTempCVar()"),
            r#"Usage: C_CVar.RemoveTempCVar("cvar")"#
        );
        // A value that is neither a string nor a number writes "0".
        s.run(r#"SetCVar("myFlags", "9") C_CVar.SetTempCVar("myFlags", {})"#)
            .unwrap();
        assert_eq!(
            s.eval::<String>(r#"return GetCVar("myFlags")"#).unwrap(),
            "0"
        );
        // A plain write over the override wins, is what the saver sees, and leaves nothing for
        // `RemoveTempCVar` to put back.
        s.run(r#"SetCVar("myFlags", "4") C_CVar.RemoveTempCVar("myFlags")"#)
            .unwrap();
        assert_eq!(
            s.eval::<String>(r#"return GetCVar("myFlags")"#).unwrap(),
            "4"
        );
        let saved = s
            .cvars_snapshot()
            .into_iter()
            .find(|(n, _, _)| n == "myFlags")
            .map(|(_, v, _)| v);
        assert_eq!(saved.as_deref(), Some("4"));
    }
}
