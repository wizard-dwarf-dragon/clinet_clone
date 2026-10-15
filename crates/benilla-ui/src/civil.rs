//! Broken-down UTC time from an epoch second, the calendar behind `date()` and screenshot names.
//! Deviation: UTC where the reference's callers use local time, because the workspace has no
//! timezone source.

/// Broken-down UTC time.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Civil {
    pub year: i64,
    /// 1–12.
    pub month: u32,
    /// 1–31.
    pub day: u32,
    pub hour: u32,
    pub min: u32,
    pub sec: u32,
    /// 0 = Sunday.
    pub weekday: u32,
    /// 1–366.
    pub yearday: u32,
}

/// Break an epoch second down into UTC fields, by Howard Hinnant's civil-from-days: years count
/// from month 3, so the leap day falls last and no month-length table is needed.
pub fn from_unix(secs: i64) -> Civil {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (hour, min, sec) = (
        (rem / 3600) as u32,
        ((rem % 3600) / 60) as u32,
        (rem % 60) as u32,
    );
    // 1970-01-01 was a Thursday (4).
    let weekday = (days + 4).rem_euclid(7) as u32;

    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = if month <= 2 { y + 1 } else { y };

    let yearday = (days - days_from_civil(year, 1, 1) + 1) as u32;
    Civil {
        year,
        month,
        day,
        hour,
        min,
        sec,
        weekday,
        yearday,
    }
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = if m > 2 { m - 3 } else { m + 9 } as i64;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Wall-clock seconds since the Unix epoch; a clock set before 1970 reads 0 rather than raising.
pub fn unix_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The epoch, an ordinary afternoon, a leap day and the eve of 2000.
    #[test]
    fn known_instants_break_down() {
        let cases = [
            (0_i64, 1970, 1, 1, 0, 0, 0, 4, 1),
            (1_787_319_907, 2026, 8, 21, 13, 45, 7, 5, 233),
            (1_709_251_199, 2024, 2, 29, 23, 59, 59, 4, 60),
            (946_598_400, 1999, 12, 31, 0, 0, 0, 5, 365),
        ];
        for (secs, year, month, day, hour, min, sec, weekday, yearday) in cases {
            assert_eq!(
                from_unix(secs),
                Civil {
                    year,
                    month,
                    day,
                    hour,
                    min,
                    sec,
                    weekday,
                    yearday
                },
                "epoch second {secs}"
            );
        }
    }

    /// `div_euclid`/`rem_euclid` keep a second before 1970 from wrapping into nonsense.
    #[test]
    fn negative_seconds_stay_civil() {
        assert_eq!(
            from_unix(-1),
            Civil {
                year: 1969,
                month: 12,
                day: 31,
                hour: 23,
                min: 59,
                sec: 59,
                weekday: 3,
                yearday: 365
            }
        );
    }
}

/// The inverse of [`from_unix`] for a date and time of day: Howard Hinnant's `days_from_civil`,
/// the companion to the algorithm above, so the two round-trip exactly.
///
/// Used by `C_DateAndTime.GetServerTimeLocal` (`script/compat/classic_api/date_and_time.rs`),
/// which has the server's broken-down clock and needs the epoch an addon can hand to `date()`.
/// UTC, matching this module's standing deviation — and because `date()` here formats UTC too,
/// the pair composes: `date(fmt, to_unix(server_clock))` prints the server's own wall time.
pub fn to_unix(year: i64, month: u32, day: u32, hour: u32, min: u32, sec: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400; // [0, 399]
    let m = month as i64;
    let d = day as i64;
    // Day of year counting from March 1, which puts the leap day last.
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    days * 86_400 + i64::from(hour) * 3600 + i64::from(min) * 60 + i64::from(sec)
}

#[cfg(test)]
mod to_unix_tests {
    use super::*;

    #[test]
    fn it_is_the_exact_inverse_of_from_unix() {
        // A spread including a leap day, a year boundary and the epoch itself.
        for secs in [
            0,
            951_782_400,   // 2000-02-29, a leap day in a century-leap year
            1_234_567_890, // 2009-02-13 23:31:30
            1_767_225_599, // 2025-12-31 23:59:59
            2_000_000_000,
        ] {
            let c = from_unix(secs);
            assert_eq!(
                to_unix(c.year, c.month, c.day, c.hour, c.min, c.sec),
                secs,
                "round-trip failed for {secs} ({c:?})"
            );
        }
    }
}
