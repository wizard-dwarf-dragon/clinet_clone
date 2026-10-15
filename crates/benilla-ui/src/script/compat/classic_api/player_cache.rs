//! ClassicAPI's `C_PlayerCache`: a name-keyed store of the class, race and sex of players the
//! session has seen, which 1.12 keeps internally (the `WDB` name cache the engine fills from
//! `SMSG_NAME_QUERY_RESPONSE`) and exposes to Lua **not at all** — `UnitClass` needs a unit token,
//! and a chat line only has a name.
//!
//! **Why this is buildable without any new feed, and why that is not a loophole.** The store's
//! writer and its reader are the same addon: pfUI's `libs/libunitscan.lua:42-47` calls
//! `RememberPlayer(guid, name, class, race, sex)` from every roster, inspect and whisper scan it
//! already runs, and `modules/chat.lua:830` reads it back by name to colour a player link. So the
//! values here are the caller's own, round-tripped — nothing is derived, inferred or invented, and
//! the one thing that could be wrong (which return slot carries the class token) cannot be,
//! because the slot carries exactly the argument the caller named `classToken`.
//!
//! That round-trip is also the honest limit. benilla's own `names::NameCache` is guid→name only,
//! so a player this session never scanned is **not** in here even if they are standing in front of
//! you, and nothing is persisted across sessions — upstream's is hooked into the client's own
//! cache and survives a logout. Both call sites handle the miss (`if not class then class =
//! GetUnitInfo(real) end`), which is why answering nothing is a real answer rather than a hole.
//!
//! Return order is `GetPlayerInfoByGUID`'s, which is the only specification available and is
//! pinned by the one live call site's destructuring rather than by memory: `chat.lua:830` is
//! `local _, class, _, raceKey, sex = C_PlayerCache.GetPlayerInfoByName(real)`, so five values
//! with the class token second and the race key and sex fourth and fifth. The two slots the store
//! has nothing for — slot 1, the *localized* class name, and slot 4, the *English* race key —
//! answer nil rather than a guess: `RememberPlayer` is handed a class token and whatever
//! `UnitRace`'s first return is (localized), and faking the other spelling of either would mean a
//! reverse lookup through a localized string, which is wrong on any non-enUS realm.
//!
//! The four enable toggles are pure preference state with nothing downstream, exactly as
//! `container.rs`'s bag-sort pair is: upstream's gate the DLL's own background name scan, and this
//! client runs none, so they remember what they are told and change nothing. They are installed so
//! an addon that reads one back finds what it wrote.

use mlua::{Lua, MultiValue, Table, Value};

use crate::script::{Model, PlayerCacheEntry};

/// `RememberPlayer`'s argument list: `(guid, name, classToken, race, sex)`, every one optional
/// because the caller's own guard is the only thing that keeps them filled.
type RememberArgs = (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<u32>,
);

/// Names fold case the way every other name lookup in this VM does, so `"Benilla"` and
/// `"benilla"` are one player; a chat link's name and a roster's can differ in case.
fn key(name: &str) -> String {
    name.to_lowercase()
}

pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;

    // RememberPlayer(guid, name, classToken [, race, sex]) -> nothing.
    //
    // Upstream's published signature names the first three; pfUI passes five
    // (`libs/libunitscan.lua:46`), and the last two are stored rather than dropped because a
    // caller that bothered to look them up has said something true about the player, and
    // `GetPlayerInfoByName` has slots for both.
    //
    // A nameless call is a no-op, not a raise: the map is keyed by name, so there is nothing to
    // store it under. pfUI guards it anyway (`if not (name and class) then return end`).
    t.set(
        "RememberPlayer",
        lua.create_function(|lua, (guid, name, class, race, sex): RememberArgs| {
            let Some(name) = name.filter(|n| !n.is_empty()) else {
                return Ok(());
            };
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            model.player_cache.insert(
                key(&name),
                PlayerCacheEntry {
                    guid: guid.unwrap_or_default(),
                    name,
                    class: class.filter(|c| !c.is_empty()),
                    race: race.filter(|r| !r.is_empty()),
                    sex,
                },
            );
            Ok(())
        })?,
    )?;

    // GetPlayerInfoByName(name) -> localizedClass, classToken, localizedRace, raceKey, sex.
    //
    // **No values at all** for a name nobody remembered, as `GetItem`/`GetSpell`/`GetUnit` answer
    // for a tooltip showing nothing: the caller's `if not class then` takes its fallback, and an
    // empty string in the class slot would not.
    t.set(
        "GetPlayerInfoByName",
        lua.create_function(|lua, name: Option<String>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(e) = name
                .as_deref()
                .and_then(|n| model.player_cache.get(&key(n)))
            else {
                return Ok(MultiValue::new());
            };
            let opt = |s: &Option<String>| match s {
                Some(s) => lua.create_string(s).map(Value::String),
                None => Ok(Value::Nil),
            };
            Ok(MultiValue::from_vec(vec![
                // Slot 1, the localized class name: nothing stored it. See this file's header.
                Value::Nil,
                opt(&e.class)?,
                opt(&e.race)?,
                // Slot 4, the English race key: likewise.
                Value::Nil,
                e.sex.map_or(Value::Nil, |s| Value::Integer(i64::from(s))),
            ]))
        })?,
    )?;

    // The four toggles. Both default **on**, because the cache is on: an addon that reads
    // `IsEnabled()` before using the namespace must not be told the store it can write to is off.
    for (getter, setter, slot) in [
        (
            "IsEnabled",
            "SetEnabled",
            0usize, // index into `Model::player_cache_enabled`
        ),
        ("IsScanEnabled", "SetScanEnabled", 1),
    ] {
        t.set(
            getter,
            lua.create_function(move |lua, ()| {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                Ok(model.player_cache_enabled[slot])
            })?,
        )?;
        t.set(
            setter,
            lua.create_function(move |lua, on: Value| {
                let mut model = lua.app_data_mut::<Model>().expect("model app_data");
                // Lua truthiness, not a Boolean coercion: 1.12 addons pass `1` as often as `true`.
                model.player_cache_enabled[slot] =
                    !matches!(on, Value::Nil | Value::Boolean(false));
                Ok(())
            })?,
        )?;
    }

    Ok(t)
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    /// **pfUI's own write and read, transcribed** — `libs/libunitscan.lua:42-47` feeding
    /// `modules/chat.lua:824-836`. The two are the same addon, which is what makes the return
    /// order safe: whatever slot the class token goes out in is the slot it came in on.
    #[test]
    fn pfuis_scan_and_chat_colour_round_trip_a_class_token_through_the_cache() {
        let s = UiScript::new().unwrap();
        s.run(
            r#"
            PFUI_CLASS_COLORS = { WARRIOR = { colorStr = "ffc79c6e" } }
            UNKNOWN = "Unknown"
            -- libunitscan's RememberByUnit, with the unit reads already resolved.
            C_PlayerCache.RememberPlayer("0000000000001234", "Benilla", "WARRIOR", "Night Elf", 3)
            -- chat.lua's reader, on the same name in a link's own case.
            local _, class, _, raceKey, sex = C_PlayerCache.GetPlayerInfoByName("benilla")
            readback = { class = class, raceKey = raceKey, sex = sex }
            colour = class and class ~= UNKNOWN and PFUI_CLASS_COLORS[class]
                     and PFUI_CLASS_COLORS[class].colorStr or nil
        "#,
        )
        .expect("pfUI's write-then-read must not raise");
        assert_eq!(
            s.eval::<String>("return readback.class").unwrap(),
            "WARRIOR",
            "the class token comes back in the slot chat.lua reads it from"
        );
        assert_eq!(
            s.eval::<String>("return colour").unwrap(),
            "ffc79c6e",
            "and keys pfUI's colour table, which is the whole point of the call"
        );
        assert_eq!(
            s.eval::<i64>("return readback.sex").unwrap(),
            3,
            "sex rides slot 5"
        );
        assert_eq!(
            s.eval::<Option<String>>("return readback.raceKey").unwrap(),
            None,
            "slot 4 is the English race key, which nothing stored — nil, not the localized one"
        );
        assert_eq!(
            s.eval::<Option<String>>(
                r#"local a = C_PlayerCache.GetPlayerInfoByName("benilla") return a"#
            )
            .unwrap(),
            None,
            "slot 1 is the localized class name, which nothing stored"
        );
        assert_eq!(
            s.eval::<Option<String>>(
                r#"local _, _, r = C_PlayerCache.GetPlayerInfoByName("benilla") return r"#
            )
            .unwrap(),
            Some("Night Elf".into()),
            "slot 3 carries the race as RememberPlayer was given it, which is the localized one"
        );
    }

    /// A miss answers nothing at all, which is what lets pfUI's `if not class then` fall through
    /// to its own scan instead of colouring with an empty string.
    #[test]
    fn an_unremembered_name_answers_no_values_and_a_nameless_write_is_a_no_op() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.arity(r#"C_PlayerCache.GetPlayerInfoByName("Nobody")"#)
                .unwrap(),
            0,
            "no values, not five nils"
        );
        s.run("C_PlayerCache.RememberPlayer(nil, nil, nil)")
            .expect("a nameless write must not raise");
        assert_eq!(s.arity("C_PlayerCache.GetPlayerInfoByName()").unwrap(), 0);
        assert_eq!(
            s.arity(r#"C_PlayerCache.GetPlayerInfoByName("Nobody")"#)
                .unwrap(),
            0,
            "and the nameless write stored nothing to find"
        );
    }

    /// The toggles remember, and default on: an addon that gates on `IsEnabled()` must not be told
    /// the store it can write to is closed.
    #[test]
    fn the_cache_toggles_default_on_and_remember_a_one_as_well_as_a_true() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<(bool, bool)>(
                "return C_PlayerCache.IsEnabled(), C_PlayerCache.IsScanEnabled()"
            )
            .unwrap(),
            (true, true)
        );
        s.run("C_PlayerCache.SetEnabled(nil) C_PlayerCache.SetScanEnabled(false)")
            .unwrap();
        assert_eq!(
            s.eval::<(bool, bool)>(
                "return C_PlayerCache.IsEnabled(), C_PlayerCache.IsScanEnabled()"
            )
            .unwrap(),
            (false, false)
        );
        s.run("C_PlayerCache.SetEnabled(1)").unwrap();
        assert!(
            s.eval::<bool>("return C_PlayerCache.IsEnabled()").unwrap(),
            "a 1 is true: 1.12 addons pass numbers where later ones pass booleans"
        );
    }
}
