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
//! Return order is `GetPlayerInfoByGUID`'s seven with the GUID appended: `localizedClass,
//! englishClass, localizedRace, englishRace, sex, name, realm, guid`. The one live call site reads
//! it as `local _, class, _, raceKey, sex = C_PlayerCache.GetPlayerInfoByName(real)`
//! (`chat.lua:830`). A slot the store has nothing for answers nil rather than a guess: the
//! localized class name comes from the fed `ChrClasses` rows by the remembered token, and the race
//! pair from the fed `ChrRaces` rows by whichever spelling the caller gave — the file token
//! upstream documents, or the localized name pfUI passes (`UnitRace`'s first return). A race that
//! matches no row keeps the caller's own spelling in the localized slot and leaves the token nil.
//! `realm` is always `""`: this realm sends none with a name.
//!
//! A lookup reads the units this client holds before the store, by name as by GUID, so a party
//! member or a player in view answers without anybody having remembered them.
//!
//! **The store is on at boot**, where upstream's persistent layer is opt-in: upstream's switch
//! guards a file on disk, and this store is session memory with nothing to opt into. An addon that
//! switches it off gets upstream's off behaviour — `RememberPlayer` stores nothing and answers
//! `false`. `IsScanEnabled`/`SetScanEnabled` gate upstream's own background scan, which this
//! client does not run; they remember what they are told.

use mlua::{Lua, MultiValue, Table, Value};

use crate::script::unit::{guid_token, token_guid};
use crate::script::{Model, PlayerCacheEntry, UnitState};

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

/// One player's identity as both lookups answer it.
pub(super) struct PlayerInfo {
    pub class: Option<String>,
    pub class_file: Option<String>,
    pub race: Option<String>,
    pub race_file: Option<String>,
    /// `UnitSex`'s convention: 2 male, 3 female.
    pub sex: Option<i64>,
    pub name: Option<String>,
    pub guid: Option<u64>,
}

impl PlayerInfo {
    fn of_unit(u: &UnitState) -> Self {
        Self {
            class: u.class.clone(),
            class_file: u.class_file.clone(),
            race: u.race.clone(),
            race_file: u.race_file.clone(),
            sex: Some(i64::from(u.sex)),
            name: u.name.clone(),
            guid: Some(u.guid).filter(|g| *g != 0),
        }
    }

    fn of_entry(model: &Model, e: &PlayerCacheEntry) -> Self {
        let class_row = e.class.as_deref().and_then(|token| {
            model
                .class_info
                .values()
                .find(|c| c.class_file.eq_ignore_ascii_case(token))
        });
        // Either spelling of the race finds its row: the file token, or the localized name.
        let race_row = e.race.as_deref().and_then(|given| {
            model.race_info.values().find(|r| {
                r.client_file_string.eq_ignore_ascii_case(given)
                    || r.name.to_lowercase() == given.to_lowercase()
            })
        });
        Self {
            class: class_row.map(|c| c.name.clone()),
            class_file: class_row
                .map(|c| c.class_file.clone())
                .or_else(|| e.class.clone()),
            race: race_row.map(|r| r.name.clone()).or_else(|| e.race.clone()),
            race_file: race_row.map(|r| r.client_file_string.clone()),
            // The wire's 0 male / 1 female, or `UnitSex`'s 2 / 3 as pfUI forwards it. A stored 0
            // is "the caller did not know", so only a 1 can be told apart on the wire scale.
            sex: match e.sex {
                Some(1 | 3) => Some(3),
                Some(2) => Some(2),
                _ => None,
            },
            name: Some(e.name.clone()),
            guid: token_guid(&e.guid).filter(|g| *g != 0),
        }
    }

    /// A player by GUID: a live unit first, then the store.
    pub(super) fn by_guid(model: &Model, guid: u64) -> Option<Self> {
        if guid == 0 {
            return None;
        }
        if let Some(u) = model
            .units_by_lower
            .values()
            .find(|u| u.exists && u.is_player && u.guid == guid)
        {
            return Some(Self::of_unit(u));
        }
        model
            .player_cache
            .values()
            .find(|e| token_guid(&e.guid) == Some(guid))
            .map(|e| Self::of_entry(model, e))
    }

    /// A player by full name, case folded: a live unit first, then the store.
    pub(super) fn by_name(model: &Model, name: &str) -> Option<Self> {
        let wanted = key(name);
        if let Some(u) = model.units_by_lower.values().find(|u| {
            u.exists && u.is_player && u.name.as_deref().is_some_and(|n| key(n) == wanted)
        }) {
            return Some(Self::of_unit(u));
        }
        model
            .player_cache
            .get(&wanted)
            .map(|e| Self::of_entry(model, e))
    }

    /// `GetPlayerInfoByGUID`'s seven values; `with_guid` appends `GetPlayerInfoByName`'s eighth.
    pub(super) fn push(&self, lua: &Lua, with_guid: bool) -> mlua::Result<MultiValue> {
        let opt = |s: &Option<String>| match s {
            Some(s) => lua.create_string(s).map(Value::String),
            None => Ok(Value::Nil),
        };
        let mut out = vec![
            opt(&self.class)?,
            opt(&self.class_file)?,
            opt(&self.race)?,
            opt(&self.race_file)?,
            self.sex.map_or(Value::Nil, Value::Integer),
            opt(&self.name)?,
            // The realm the server sends with the name: none on this realm.
            Value::String(lua.create_string("")?),
        ];
        if with_guid {
            out.push(opt(&self.guid.map(guid_token))?);
        }
        Ok(MultiValue::from_vec(out))
    }
}

pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;

    // RememberPlayer(guid, name, classToken [, race, sex]) -> stored.
    //
    // `false` for a call with no name — the map is keyed by name, so there is nothing to store it
    // under — and while the store is switched off. An argument the caller left out or passed
    // empty keeps what an earlier call stored, so a name-only sighting does not erase a class.
    t.set(
        "RememberPlayer",
        lua.create_function(|lua, (guid, name, class, race, sex): RememberArgs| {
            let Some(name) = name.filter(|n| !n.is_empty()) else {
                return Ok(false);
            };
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            if !model.player_cache_enabled[0] {
                return Ok(false);
            }
            let entry = model.player_cache.entry(key(&name)).or_default();
            if let Some(guid) = guid.filter(|g| !g.is_empty()) {
                entry.guid = guid;
            }
            entry.name = name;
            if let Some(class) = class.filter(|c| !c.is_empty()) {
                entry.class = Some(class);
            }
            if let Some(race) = race.filter(|r| !r.is_empty()) {
                entry.race = Some(race);
            }
            if let Some(sex) = sex.filter(|s| *s != 0) {
                entry.sex = Some(sex);
            }
            Ok(true)
        })?,
    )?;

    // GetPlayerInfoByName(name) -> localizedClass, englishClass, localizedRace, englishRace, sex,
    // name, realm, guid; a single nil for a name nobody knows, which is what the caller's
    // `if not class then` fallback tests.
    t.set(
        "GetPlayerInfoByName",
        lua.create_function(|lua, name: Option<String>| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            match name.as_deref().and_then(|n| PlayerInfo::by_name(&model, n)) {
                Some(info) => info.push(lua, true),
                None => Ok(MultiValue::from_vec(vec![Value::Nil])),
            }
        })?,
    )?;

    // The four toggles. Both default **on**, because the store is on (this file's header).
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
            "slot 4 is the English race key: nil while no fed race row matches what was stored"
        );
        assert_eq!(
            s.eval::<(String, String, String)>(
                r#"local _, _, _, _, _, name, realm, guid =
                       C_PlayerCache.GetPlayerInfoByName("benilla")
                   return name, realm, guid"#
            )
            .unwrap(),
            (
                "Benilla".to_string(),
                String::new(),
                "0x0000000000001234".to_string()
            ),
            "the stored spelling of the name, an empty realm, and the GUID in UnitGUID's form"
        );
        assert_eq!(
            s.eval::<Option<String>>(
                r#"local a = C_PlayerCache.GetPlayerInfoByName("benilla") return a"#
            )
            .unwrap(),
            None,
            "slot 1 is the localized class name: nil while no class rows are fed"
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

    /// A miss is one nil, which is what pfUI's `if not class then` tests before falling through
    /// to its own scan.
    #[test]
    fn an_unremembered_name_answers_one_nil_and_a_nameless_write_stores_nothing() {
        let s = UiScript::new().unwrap();
        assert!(s
            .eval::<bool>(
                r##"return select("#", C_PlayerCache.GetPlayerInfoByName("Nobody")) == 1
                      and C_PlayerCache.GetPlayerInfoByName("Nobody") == nil"##
            )
            .unwrap());
        assert!(s
            .eval::<bool>("return C_PlayerCache.RememberPlayer(nil, nil, nil) == false")
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return C_PlayerCache.GetPlayerInfoByName("Nobody") == nil"#)
            .unwrap());
    }

    /// With the class and race rows fed, a remembered token answers both spellings of each, and
    /// the wire's 1 reads back as `UnitSex`'s 3.
    #[test]
    fn a_remembered_token_resolves_through_the_fed_class_and_race_rows() {
        use crate::script::{ClassInfo, RaceInfo};
        let mut s = UiScript::new().unwrap();
        s.set_class_info(
            [(
                8,
                ClassInfo {
                    name: "Magier".into(),
                    class_file: "MAGE".into(),
                },
            )]
            .into(),
        );
        s.set_race_info(
            [(
                4,
                RaceInfo {
                    name: "Nachtelf".into(),
                    client_file_string: "NightElf".into(),
                    faction_group: None,
                },
            )]
            .into(),
        );
        assert!(s
            .eval::<bool>(
                r#"return C_PlayerCache.RememberPlayer("0x00000777", "Bob", "mage", "NIGHTELF", 1)"#
            )
            .unwrap());
        assert_eq!(
            s.eval::<(String, String, String, String, i64, String)>(
                r#"local a, b, c, d, e, _, _, g = C_PlayerCache.GetPlayerInfoByName("BOB")
                   return a, b, c, d, e, g"#
            )
            .unwrap(),
            (
                "Magier".to_string(),
                "MAGE".to_string(),
                "Nachtelf".to_string(),
                "NightElf".to_string(),
                3,
                "0x0000000000000777".to_string()
            )
        );
        // The GUID reader finds the same entry, by either width of the literal.
        for guid in ["0x0000000000000777", "0x00000777"] {
            assert_eq!(
                s.eval::<(String, String, String)>(&format!(
                    r#"local _, class, _, _, _, name, realm = GetPlayerInfoByGUID("{guid}")
                       return class, name, realm"#
                ))
                .unwrap(),
                ("MAGE".to_string(), "Bob".to_string(), String::new()),
                "{guid}"
            );
        }
        // A later name-only sighting keeps the class.
        assert!(s
            .eval::<bool>(r#"return C_PlayerCache.RememberPlayer(nil, "Bob", "")"#)
            .unwrap());
        assert_eq!(
            s.eval::<String>(
                r#"local _, class = C_PlayerCache.GetPlayerInfoByName("Bob") return class"#
            )
            .unwrap(),
            "MAGE"
        );
    }

    /// A player the client holds a snapshot of answers by name without having been remembered.
    #[test]
    fn a_live_player_answers_by_name_before_the_store() {
        use crate::script::UnitState;
        let mut s = UiScript::new().unwrap();
        s.set_unit(
            "party1",
            Some(UnitState {
                exists: true,
                is_player: true,
                guid: 0x99,
                name: Some("Gedwyr".into()),
                class_file: Some("PRIEST".into()),
                sex: 2,
                ..Default::default()
            }),
        );
        assert_eq!(
            s.eval::<(String, i64, String)>(
                r#"local _, class, _, _, sex, _, _, guid =
                       C_PlayerCache.GetPlayerInfoByName("gedwyr")
                   return class, sex, guid"#
            )
            .unwrap(),
            ("PRIEST".to_string(), 2, "0x0000000000000099".to_string())
        );
    }

    /// Switched off, the store refuses a write and says so.
    #[test]
    fn a_disabled_store_refuses_the_write() {
        let s = UiScript::new().unwrap();
        s.run("C_PlayerCache.SetEnabled(false)").unwrap();
        assert!(s
            .eval::<bool>(
                r#"return C_PlayerCache.RememberPlayer("0x1", "Bob", "MAGE") == false
                      and C_PlayerCache.GetPlayerInfoByName("Bob") == nil"#
            )
            .unwrap());
    }

    /// The toggles remember, and default on.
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
