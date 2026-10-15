//! `C_DateAndTime`: the server's wall clock as a Unix epoch. 1.12 exposes only `GetGameTime()`'s
//! hour and minute, with no date at all — so a date-aware timestamp needs the packed date from
//! `SMSG_LOGIN_SETTIMESPEED`, fed as [`ServerClock`](crate::script::ServerClock) by
//! `benilla-app`'s `minimap::feed_server_clock`.
//!
//! Only `GetServerTimeLocal` is built: it is the one function any installed addon asks for
//! (pfUI assigns it straight to `pfUI.api.GetServerEpoch`, `api/api.lua:358`). The rest of the
//! namespace (`GetCurrentCalendarTime`, `GetCalendarTimeFromEpoch`, the `AdjustTimeBy*` pair,
//! `CompareCalendarTime`, `GetSecondsUntilDailyReset`) is unbuilt — `docs/ADDON_COMPAT.md` says so.
//!
//! **On "Local":** upstream returns an epoch packed so that `date(fmt, epoch)` prints server-time
//! strings in the player's own timezone. This tree has no timezone source — `crate::civil` and
//! `date()` are both UTC by a standing, documented deviation — so the two compose exactly: the
//! epoch is built from the server's broken-down clock as UTC, and `date()` reads it back as UTC,
//! printing the server's own wall time. The result is right for the purpose even though neither
//! half is "local" in the strict sense, and it is wrong only if a caller compares this epoch
//! against one from a *real* local-time source, which nothing here produces.

use mlua::{Lua, Table};

use crate::script::Model;

pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;

    // nil before login, which pfUI's own comment documents as expected ("Returns nil before
    // login; date(fmt, nil) silently falls back to local time").
    t.set(
        "GetServerTimeLocal",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            // Built so that `date(fmt, this)` prints the SERVER's wall clock: `date` adds the
            // player's zone offset, so this takes it back off. Upstream's contract is exactly
            // that — "packed in the player's local timezone so that date(fmt, epoch) prints
            // server-time strings regardless of where the player sits" (pfUI `api/api.lua:355`).
            // The two halves only compose as a pair; changing either alone misprints one clock.
            Ok(model.server_clock.map(|c| {
                crate::civil::to_unix(c.year, c.month, c.day, c.hour, c.min, 0)
                    - i64::from(model.local_utc_offset_secs)
            }))
        })?,
    )?;

    Ok(t)
}

#[cfg(test)]
mod tests {
    use crate::script::{ServerClock, UiScript};

    /// The two clocks pfUI's panel prints side by side (`modules/panel.lua:16-17`): `date(fmt)`
    /// for the player's own, `date(fmt, GetServerEpoch())` for the server's. They must disagree
    /// by the zone offset — before this, `date()` rendered UTC and both read the same.
    ///
    /// This is the test that keeps the halves honest: the epoch subtracts the offset precisely
    /// because `date` adds it, so changing either one alone misprints a clock.
    #[test]
    fn the_local_and_server_clocks_differ_by_the_players_offset() {
        let mut s = UiScript::new().unwrap();
        // Server wall clock 22:58 on a known day.
        s.set_server_clock(Some(ServerClock {
            year: 2026,
            month: 10,
            day: 12,
            hour: 22,
            min: 58,
        }));
        // A player three hours east of UTC.
        s.set_local_utc_offset(3 * 3600);

        assert_eq!(
            s.eval::<String>(r#"return date("%H:%M", C_DateAndTime.GetServerTimeLocal())"#)
                .unwrap(),
            "22:58",
            "the server clock still prints the SERVER's wall time, whatever zone the player is in"
        );

        // And the player's own clock is their zone, not UTC: same instant, +3h.
        let utc = s
            .eval::<String>(r#"return date("!%H:%M", 1760000000)"#)
            .unwrap();
        let local = s
            .eval::<String>(r#"return date("%H:%M", 1760000000)"#)
            .unwrap();
        assert_ne!(utc, local, "a non-zero offset must move the local clock");
        let hh = |t: &str| t[..2].parse::<i32>().unwrap();
        assert_eq!(
            (hh(&local) - hh(&utc) + 24) % 24,
            3,
            "and by exactly the offset: {utc} -> {local}"
        );

        // A zone-less host (offset 0) keeps the old behaviour exactly.
        s.set_local_utc_offset(0);
        assert_eq!(
            s.eval::<String>(r#"return date("%H:%M", 1760000000)"#)
                .unwrap(),
            utc
        );
        assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    }

    #[test]
    fn it_is_nil_before_login_and_an_epoch_after() {
        let mut s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<Option<i64>>("return C_DateAndTime.GetServerTimeLocal()")
                .unwrap(),
            None,
            "pfUI documents and relies on nil pre-login"
        );

        s.set_server_clock(Some(ServerClock {
            year: 2026,
            month: 10,
            day: 5,
            hour: 18,
            min: 30,
        }));
        let epoch = s
            .eval::<i64>("return C_DateAndTime.GetServerTimeLocal()")
            .unwrap();
        assert_eq!(epoch, crate::civil::to_unix(2026, 10, 5, 18, 30, 0));
    }

    /// The point of the whole function: `date(fmt, epoch)` must print the server's own wall time.
    #[test]
    fn date_reads_the_epoch_back_as_the_servers_own_clock() {
        let mut s = UiScript::new().unwrap();
        s.set_server_clock(Some(ServerClock {
            year: 2026,
            month: 10,
            day: 5,
            hour: 18,
            min: 30,
        }));
        assert_eq!(
            s.eval::<String>(
                r#"return date("%Y-%m-%d %H:%M", C_DateAndTime.GetServerTimeLocal())"#
            )
            .unwrap(),
            "2026-10-05 18:30",
            "the epoch and date() compose: both UTC, so the server's wall time round-trips"
        );
    }
}
