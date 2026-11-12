//! `C_DateAndTime`: the server's wall clock as a Unix epoch. 1.12 exposes only `GetGameTime()`'s
//! hour and minute, with no date at all — so a date-aware timestamp needs the packed date from
//! `SMSG_LOGIN_SETTIMESPEED`, fed as [`ServerClock`](crate::script::ServerClock) by
//! `benilla-app`'s `minimap::feed_server_clock`.
//!
//! Two clocks reach the VM. The **instant** is [`Model::server_unix_time`], the realm's answer to
//! a time query: `GetServerTime` and `GetSecondsUntilDailyReset` read it. The **wall clock** is
//! the login packet's broken-down date: `GetCurrentCalendarTime` and `GetServerTimeLocal` read
//! it, and it is what the instant readers fall back to until the query is answered. The calendar
//! arithmetic (`GetCalendarTimeFromEpoch`, the `AdjustTimeBy*` pair, `CompareCalendarTime`) is
//! pure UTC and reads neither.
//!
//! The global `GetServerTime` is installed here and then replaced by any realm FrameXML that
//! declares its own (this realm's `GameTime.lua` answers hour and minute under that name);
//! `ClassicAPI.GetServerTime` keeps the epoch one.
//!
//! **On "Local":** upstream returns an epoch packed so that `date(fmt, epoch)` prints server-time
//! strings in the player's own timezone. This tree has no timezone source — `crate::civil` and
//! `date()` are both UTC by a standing, documented deviation — so the two compose exactly: the
//! epoch is built from the server's broken-down clock as UTC, and `date()` reads it back as UTC,
//! printing the server's own wall time. The result is right for the purpose even though neither
//! half is "local" in the strict sense, and it is wrong only if a caller compares this epoch
//! against one from a *real* local-time source, which nothing here produces.

use mlua::{Lua, Table, Value};

use crate::script::Model;

/// A number field of a CalendarTime table, absent or non-numeric as 0.
fn field(t: &Table, key: &str) -> i64 {
    match t.get::<Value>(key) {
        Ok(Value::Integer(i)) => i,
        Ok(Value::Number(n)) if n.is_finite() => n.floor() as i64,
        _ => 0,
    }
}

/// A CalendarTime table as a UTC epoch. Out-of-range fields carry (`month = 13` is January of
/// the next year, `monthDay = 32` the day after the 31st), so a denormalised table still names
/// one instant. Years are clamped to four digits, which keeps the arithmetic far from overflow.
fn epoch_of(t: &Table) -> i64 {
    let month0 = field(t, "month").clamp(-120_000, 120_000) - 1;
    let year = (field(t, "year").clamp(-9999, 9999) + month0.div_euclid(12)).clamp(-19_999, 19_999);
    let month = month0.rem_euclid(12) as u32 + 1;
    let day = field(t, "monthDay").clamp(-4_000_000, 4_000_000);
    let hour = field(t, "hour").clamp(-100_000_000, 100_000_000);
    let minute = field(t, "minute").clamp(-1_000_000_000, 1_000_000_000);
    crate::civil::to_unix(year, month, 1, 0, 0, 0) + (day - 1) * 86_400 + hour * 3600 + minute * 60
}

/// A UTC epoch as a CalendarTime table.
fn calendar_time(lua: &Lua, epoch: i64) -> mlua::Result<Table> {
    let c = crate::civil::from_unix(epoch);
    let t = lua.create_table()?;
    t.set("year", c.year)?;
    t.set("month", c.month)?;
    t.set("monthDay", c.day)?;
    t.set("weekday", c.weekday + 1)?;
    t.set("hour", c.hour)?;
    t.set("minute", c.min)?;
    Ok(t)
}

/// The realm's wall clock as an epoch read in UTC, `None` before login.
fn wall_epoch(model: &Model) -> Option<i64> {
    model
        .server_clock
        .map(|c| crate::civil::to_unix(c.year, c.month, c.day, c.hour, c.min, 0))
}

/// The instant, whole seconds: the realm's own answer, or its wall clock until that arrives.
fn instant(model: &Model) -> Option<i64> {
    model
        .server_unix_time
        .map(|t| t.floor() as i64)
        .or_else(|| wall_epoch(model))
}

/// Register `GetServerTime` and `GetTimeCached`.
pub(super) fn install_globals(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();

    // GetServerTime() → Unix epoch seconds, nil before login.
    g.set(
        "GetServerTime",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(instant(&model))
        })?,
    )?;

    // GetTimeCached() → `GetTime()`'s clock, one value per frame. This client's `GetTime` is
    // already advanced once per frame, so the two read the same number.
    g.set(
        "GetTimeCached",
        lua.create_function(|lua, ()| {
            Ok(lua.globals().get::<f64>("__benilla_now").unwrap_or(0.0))
        })?,
    )?;

    Ok(())
}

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

    // GetCurrentCalendarTime() → the realm's wall clock as a CalendarTime, nothing before login.
    t.set(
        "GetCurrentCalendarTime",
        lua.create_function(|lua, ()| {
            let epoch = {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                wall_epoch(&model)
            };
            match epoch {
                Some(e) => Ok(mlua::MultiValue::from_vec(vec![Value::Table(
                    calendar_time(lua, e)?,
                )])),
                None => Ok(mlua::MultiValue::new()),
            }
        })?,
    )?;

    // GetCalendarTimeFromEpoch(epoch) → CalendarTime, UTC.
    t.set(
        "GetCalendarTimeFromEpoch",
        lua.create_function(|lua, epoch: Value| {
            let epoch = match epoch {
                Value::Integer(i) => i,
                Value::Number(n) if n.is_finite() => n.floor() as i64,
                _ => {
                    return Err(mlua::Error::runtime(
                        "Usage: C_DateAndTime.GetCalendarTimeFromEpoch(epoch)",
                    ))
                }
            };
            // Four-digit years either side of 1970, as `epoch_of` bounds its own.
            calendar_time(lua, epoch.clamp(-377_000_000_000, 253_000_000_000))
        })?,
    )?;

    // AdjustTimeByDays(date, days) / AdjustTimeByMinutes(date, minutes) → a new CalendarTime.
    for (name, unit) in [("AdjustTimeByDays", 86_400i64), ("AdjustTimeByMinutes", 60)] {
        t.set(
            name,
            lua.create_function(move |lua, (date, delta): (Value, Value)| {
                let (Value::Table(date), Some(delta)) = (
                    date,
                    match delta {
                        Value::Integer(i) => Some(i),
                        Value::Number(n) if n.is_finite() => Some(n.floor() as i64),
                        _ => None,
                    },
                ) else {
                    return Err(mlua::Error::runtime(format!(
                        "Usage: C_DateAndTime.{name}(date, offset)"
                    )));
                };
                let delta = delta.clamp(-4_000_000_000, 4_000_000_000);
                calendar_time(lua, epoch_of(&date) + delta * unit)
            })?,
        )?;
    }

    // CompareCalendarTime(lhs, rhs) → -1, 0 or 1, by the instants the two tables name.
    t.set(
        "CompareCalendarTime",
        lua.create_function(|_, (lhs, rhs): (Value, Value)| {
            let (Value::Table(lhs), Value::Table(rhs)) = (lhs, rhs) else {
                return Err(mlua::Error::runtime(
                    "Usage: C_DateAndTime.CompareCalendarTime(lhs, rhs)",
                ));
            };
            Ok(match epoch_of(&lhs).cmp(&epoch_of(&rhs)) {
                std::cmp::Ordering::Less => -1,
                std::cmp::Ordering::Equal => 0,
                std::cmp::Ordering::Greater => 1,
            })
        })?,
    )?;

    // GetSecondsUntilDailyReset() → seconds to the next UTC midnight of the instant, 0 before
    // login.
    t.set(
        "GetSecondsUntilDailyReset",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(instant(&model).map_or(0, |now| 86_400 - now.rem_euclid(86_400)))
        })?,
    )?;

    Ok(t)
}

#[cfg(test)]
mod tests {
    use crate::script::{ServerClock, UiScript};

    #[test]
    fn the_instant_reads_the_realms_answer_and_falls_back_to_the_wall_clock() {
        let mut s = UiScript::new().unwrap();
        assert!(s
            .eval::<bool>(
                "return GetServerTime() == nil and ClassicAPI.GetServerTime == GetServerTime
                    and C_DateAndTime.GetSecondsUntilDailyReset() == 0
                    and select('#', C_DateAndTime.GetCurrentCalendarTime()) == 0"
            )
            .unwrap());
        s.set_server_clock(Some(ServerClock {
            year: 2026,
            month: 5,
            day: 11,
            hour: 14,
            min: 30,
        }));
        let wall = crate::civil::to_unix(2026, 5, 11, 14, 30, 0);
        assert_eq!(s.eval::<i64>("return GetServerTime()").unwrap(), wall);
        s.set_server_unix_time(1_778_260_148.75);
        assert_eq!(
            s.eval::<i64>("return GetServerTime()").unwrap(),
            1_778_260_148
        );
        // 17:09:08 UTC: 6 h 50 min 52 s to midnight.
        assert_eq!(
            s.eval::<i64>("return C_DateAndTime.GetSecondsUntilDailyReset()")
                .unwrap(),
            6 * 3600 + 50 * 60 + 52
        );
        // A realm FrameXML that takes the global leaves the mirror answering the epoch.
        s.run("GetServerTime = function() return 14, 30 end")
            .unwrap();
        assert_eq!(
            s.eval::<i64>("return ClassicAPI.GetServerTime()").unwrap(),
            1_778_260_148
        );
        // The calendar reads the wall clock, whatever the instant says. 2026-05-11 is a Monday.
        assert!(s
            .eval::<bool>(
                "local t = C_DateAndTime.GetCurrentCalendarTime()
                 return t.year == 2026 and t.month == 5 and t.monthDay == 11 and t.weekday == 2
                    and t.hour == 14 and t.minute == 30"
            )
            .unwrap());
    }

    #[test]
    fn calendar_arithmetic_carries_and_compares_by_instant() {
        let mut s = UiScript::new().unwrap();
        assert!(s
            .eval::<bool>(
                "local t = C_DateAndTime.GetCalendarTimeFromEpoch(1778260148)
                 if not (t.year == 2026 and t.month == 5 and t.monthDay == 8 and t.weekday == 6
                    and t.hour == 17 and t.minute == 9) then return false end
                 local n = C_DateAndTime.AdjustTimeByDays(
                    { year = 2026, month = 12, monthDay = 31, hour = 23, minute = 59 }, 1)
                 if not (n.year == 2027 and n.month == 1 and n.monthDay == 1 and n.hour == 23
                    and n.weekday == 6) then return false end
                 local b = C_DateAndTime.AdjustTimeByMinutes(
                    { year = 2024, month = 3, monthDay = 1, hour = 0, minute = 0 }, -1)
                 if not (b.month == 2 and b.monthDay == 29 and b.hour == 23 and b.minute == 59)
                 then return false end
                 local odd = { year = 2026, month = 13, monthDay = 32, hour = 0, minute = 0 }
                 local same = { year = 2027, month = 2, monthDay = 1, hour = 0, minute = 0 }
                 return C_DateAndTime.CompareCalendarTime(odd, same) == 0
                    and C_DateAndTime.CompareCalendarTime(b, n) == -1
                    and C_DateAndTime.CompareCalendarTime(n, b) == 1
                    and not pcall(C_DateAndTime.CompareCalendarTime, 1, 2)
                    and not pcall(C_DateAndTime.AdjustTimeByDays, {}, 'x')"
            )
            .unwrap());
        s.tick(2.5);
        assert!(s
            .eval::<bool>("return GetTimeCached() == GetTime()")
            .unwrap());
    }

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
