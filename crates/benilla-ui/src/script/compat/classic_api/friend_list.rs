//! ClassicAPI's `FriendList` namespace (`C_FriendList`): named-table reads over the same friends,
//! ignore and `/who` lists the stock verbs expose positionally
//! (`crates/benilla-ui/src/script/social.rs`'s `Model.social`). Signatures from the upstream
//! repo's own `docs/API.md`.
//!
//! Not built, and why:
//! - `SetFriendNotes` / `SetFriendNotesByIndex` — friend notes are a 2.x feature. 1.12's friends
//!   list is names only (`SMSG_FRIEND_LIST` carries no note field and `FriendInfo` has nowhere to
//!   put one), so there is no note to set or read back. Registered nowhere rather than accepting a
//!   note and silently dropping it, which would make a notes UI look like it worked.
//! - `IsFriend(guid)` / `IsIgnoredByGuid(guid)` — both key on a GUID, and the social lists hold
//!   **names** only: the app resolves a guid to a name before pushing, and keeps no reverse map.
//!   `IsIgnored(token)`, the name/token-keyed sibling, IS built.

use mlua::{Lua, Table, Value};

use crate::script::Model;

pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;

    t.set(
        "GetNumFriends",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(model.social.friends.len() as i64)
        })?,
    )?;

    t.set(
        "GetNumOnlineFriends",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(model.social.friends.iter().filter(|f| f.connected).count() as i64)
        })?,
    )?;

    // GetFriendInfoByIndex(index) / GetFriendInfo(name): the same `FriendInfo` table, found two
    // ways. The modern shape is a table where the stock `GetFriendInfo(index)` returns a
    // positional run; `notes` is absent rather than empty-string, since 1.12 has no notes at all
    // (this file's header).
    let friend_table = |lua: &Lua, f: &crate::script::FriendInfo| -> mlua::Result<Table> {
        let t = lua.create_table()?;
        t.set("name", f.name.as_str())?;
        t.set("level", f.level)?;
        t.set("className", f.class.as_str())?;
        t.set("area", f.area.as_str())?;
        t.set("connected", f.connected)?;
        // The stock away tag is `""`, `"<AFK>"` or `"<DND>"`; expose both the raw tag and the two
        // booleans a modern caller branches on.
        t.set("afk", f.status == "<AFK>")?;
        t.set("dnd", f.status == "<DND>")?;
        t.set("status", f.status.as_str())?;
        Ok(t)
    };

    t.set(
        "GetFriendInfoByIndex",
        lua.create_function(move |lua, index: usize| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            match model.social.friends.get(index.wrapping_sub(1)) {
                Some(f) => friend_table(lua, f).map(Value::Table),
                None => Ok(Value::Nil),
            }
        })?,
    )?;

    t.set(
        "GetFriendInfo",
        lua.create_function(move |lua, name: Option<String>| {
            let Some(name) = name else {
                return Ok(Value::Nil);
            };
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            match model
                .social
                .friends
                .iter()
                .find(|f| f.name.eq_ignore_ascii_case(&name))
            {
                Some(f) => friend_table(lua, f).map(Value::Table),
                None => Ok(Value::Nil),
            }
        })?,
    )?;

    // IsIgnored(token): name-keyed, matched case-insensitively as every name compare here is.
    t.set(
        "IsIgnored",
        lua.create_function(|lua, name: Option<String>| {
            let Some(name) = name else {
                return Ok(false);
            };
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(model
                .social
                .ignores
                .iter()
                .any(|i| i.eq_ignore_ascii_case(&name)))
        })?,
    )?;

    // SendWhoQueryByName(name): queues the same `/who` the stock `SendWho` does, so a modern call
    // and a stock one share one request path and one reply.
    t.set(
        "SendWhoQueryByName",
        lua.create_function(|lua, name: Option<String>| {
            if let Some(name) = name {
                lua.app_data_mut::<Model>()
                    .expect("model app_data")
                    .social_requests
                    .push(crate::script::SocialRequest::Who(name));
            }
            Ok(())
        })?,
    )?;

    // IsWhoQueryPending(): false always, and that is the honest answer rather than a stub — the
    // app drains `/who` requests and pushes the reply as a whole new `SocialState`, keeping no
    // in-flight marker between the two. A caller polling this gets "not pending", which is what
    // it reads before any query too.
    t.set("IsWhoQueryPending", lua.create_function(|_, ()| Ok(false))?)?;

    t.set(
        "GetNumWhoResults",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            // Two values, as the stock verb has: the rows held, then the server's total, which
            // can exceed them.
            Ok((
                model.social.who.len() as i64,
                i64::from(model.social.who_total),
            ))
        })?,
    )?;

    t.set(
        "GetWhoInfo",
        lua.create_function(|lua, index: usize| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(w) = model.social.who.get(index.wrapping_sub(1)) else {
                return Ok(Value::Nil);
            };
            let t = lua.create_table()?;
            t.set("fullName", w.name.as_str())?;
            t.set("fullGuildName", w.guild.as_str())?;
            t.set("level", w.level)?;
            t.set("raceStr", w.race.as_str())?;
            t.set("classStr", w.class.as_str())?;
            t.set("area", w.zone.as_str())?;
            // 1.12's `/who` reply carries no file tokens, only the localized strings above.
            t.set("filename", Value::Nil)?;
            Ok(Value::Table(t))
        })?,
    )?;

    Ok(t)
}

#[cfg(test)]
mod tests {
    use crate::script::{FriendInfo, SocialState, UiScript, WhoInfo};

    fn seeded() -> UiScript {
        let mut s = UiScript::new().unwrap();
        s.set_social(SocialState {
            friends: vec![
                FriendInfo {
                    name: "Galas".into(),
                    level: 60,
                    class: "Warrior".into(),
                    area: "Ironforge".into(),
                    connected: true,
                    status: "<AFK>".into(),
                },
                FriendInfo {
                    name: "Erdrin".into(),
                    level: 42,
                    class: "Mage".into(),
                    area: String::new(),
                    connected: false,
                    status: String::new(),
                },
            ],
            ignores: vec!["Spammer".into()],
            who: vec![WhoInfo {
                name: "Onewarrior".into(),
                guild: "Guild".into(),
                level: 11,
                race: "Human".into(),
                class: "Warrior".into(),
                zone: "Elwynn Forest".into(),
            }],
            who_total: 7,
            ..Default::default()
        });
        s
    }

    #[test]
    fn friend_counts_split_online_from_total() {
        let s = seeded();
        assert_eq!(
            s.eval::<i64>("return C_FriendList.GetNumFriends()")
                .unwrap(),
            2
        );
        assert_eq!(
            s.eval::<i64>("return C_FriendList.GetNumOnlineFriends()")
                .unwrap(),
            1
        );
    }

    #[test]
    fn friend_info_reads_by_index_and_by_name_case_insensitively() {
        let s = seeded();
        assert_eq!(
            s.eval::<String>("return C_FriendList.GetFriendInfoByIndex(1).name")
                .unwrap(),
            "Galas"
        );
        assert_eq!(
            s.eval::<i64>("return C_FriendList.GetFriendInfoByIndex(1).level")
                .unwrap(),
            60
        );
        assert!(s
            .eval::<bool>("return C_FriendList.GetFriendInfoByIndex(1).afk")
            .unwrap());
        assert!(!s
            .eval::<bool>("return C_FriendList.GetFriendInfoByIndex(2).connected")
            .unwrap());
        assert_eq!(
            s.eval::<String>(r#"return C_FriendList.GetFriendInfo("erdrin").className"#)
                .unwrap(),
            "Mage",
            "matched case-insensitively, as every name compare here is"
        );
        assert_eq!(
            s.eval::<Option<String>>(r#"return C_FriendList.GetFriendInfo("Nobody")"#)
                .unwrap(),
            None
        );
        assert_eq!(
            s.eval::<Option<String>>("return C_FriendList.GetFriendInfoByIndex(99)")
                .unwrap(),
            None
        );
    }

    #[test]
    fn is_ignored_reads_the_ignore_list() {
        let s = seeded();
        assert!(s
            .eval::<bool>(r#"return C_FriendList.IsIgnored("spammer")"#)
            .unwrap());
        assert!(!s
            .eval::<bool>(r#"return C_FriendList.IsIgnored("Galas")"#)
            .unwrap());
    }

    #[test]
    fn who_results_carry_both_counts_and_the_row_table() {
        let s = seeded();
        assert_eq!(
            s.eval::<i64>("return C_FriendList.GetNumWhoResults()")
                .unwrap(),
            1,
            "first value is the rows held"
        );
        assert_eq!(
            s.eval::<i64>("local _,t = C_FriendList.GetNumWhoResults() return t")
                .unwrap(),
            7,
            "second is the server total, which can exceed them"
        );
        assert_eq!(
            s.eval::<String>("return C_FriendList.GetWhoInfo(1).fullName")
                .unwrap(),
            "Onewarrior"
        );
        assert_eq!(
            s.eval::<String>("return C_FriendList.GetWhoInfo(1).area")
                .unwrap(),
            "Elwynn Forest"
        );
        assert_eq!(
            s.eval::<Option<String>>("return C_FriendList.GetWhoInfo(9)")
                .unwrap(),
            None
        );
    }

    #[test]
    fn send_who_query_uses_the_stock_social_request_queue() {
        let mut s = seeded();
        s.run(r#"C_FriendList.SendWhoQueryByName("Thrall")"#)
            .unwrap();
        let queued = s.take_social_requests();
        assert_eq!(queued.len(), 1, "one request on the one shared queue");
        assert!(
            format!("{queued:?}").contains("Thrall"),
            "carrying the asked name: {queued:?}"
        );
    }
}
