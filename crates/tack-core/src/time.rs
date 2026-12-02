//! Dates and times, in UTC, from the system clock.
//!
//! This module exists so tack can put today's date in the system prompt and
//! timestamps in session files without a date crate.
// ponytail: UTC only. A local time needs time zone data, which means a date
// crate (`jiff` or `time`). Add one if times being shown in UTC ever matters.

use std::time::{SystemTime, UNIX_EPOCH};

/// Seconds since 1970-01-01 00:00 UTC.
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// The date of a time, as `YYYY-MM-DD`.
pub fn date(seconds: u64) -> String {
    let (year, month, day) = civil_from_days(seconds / 86_400);
    format!("{year:04}-{month:02}-{day:02}")
}

/// A time as `YYYY-MM-DD HH:MM:SS`.
pub fn date_time(seconds: u64) -> String {
    let (hour, minute, second) = clock(seconds);
    format!("{} {hour:02}:{minute:02}:{second:02}", date(seconds))
}

/// A time as `YYYYMMDD-HHMMSS`, for names that sort by time.
pub fn compact(seconds: u64) -> String {
    let (year, month, day) = civil_from_days(seconds / 86_400);
    let (hour, minute, second) = clock(seconds);
    format!("{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}")
}

fn clock(seconds: u64) -> (u64, u64, u64) {
    let in_day = seconds % 86_400;
    (in_day / 3600, in_day % 3600 / 60, in_day % 60)
}

/// Converts days since 1970-01-01 to a calendar date (year, month, day).
///
/// This is Howard Hinnant's `civil_from_days` algorithm, restricted to dates
/// on or after 1970. It counts in 400-year eras from 0000-03-01, so leap days
/// fall at the end of each counted year.
fn civil_from_days(days_since_epoch: u64) -> (u64, u64, u64) {
    let days = days_since_epoch + 719_468;
    let era = days / 146_097;
    let day_of_era = days % 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_days_to_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(59), (1970, 3, 1));
        // Leap day 2000 (a century year that is a leap year), and its neighbours.
        assert_eq!(civil_from_days(11_016), (2000, 2, 29));
        assert_eq!(civil_from_days(11_017), (2000, 3, 1));
        // 2026-12-03 and the year's end.
        assert_eq!(civil_from_days(20_790), (2026, 12, 3));
        assert_eq!(civil_from_days(20_818), (2026, 12, 31));
        assert_eq!(civil_from_days(20_819), (2027, 1, 1));
    }

    #[test]
    fn formats_times() {
        // 2026-12-03 01:48:52 UTC.
        let seconds = 20_790 * 86_400 + 3600 + 48 * 60 + 52;
        assert_eq!(date(seconds), "2026-12-03");
        assert_eq!(date_time(seconds), "2026-12-03 01:48:52");
        assert_eq!(compact(seconds), "20261203-014852");
    }
}
