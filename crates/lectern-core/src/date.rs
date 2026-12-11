// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! How long ago an article was saved, as a typed value.
//!
//! The core only decides which case applies; the interface chooses the words
//! and translates them.

use chrono::{DateTime, NaiveDate, Utc};

/// The age of a timestamp, as shown next to an article.
///
/// Days and weeks are whole periods of 24 hours and 7 days counted back from
/// "now", not calendar days.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelativeDate {
    /// No timestamp (zero), or one that is out of range.
    Unknown,
    /// Less than 24 hours ago, or less than 24 hours ahead.
    Today,
    /// From 24 to 48 hours ago.
    Yesterday,
    /// From 2 to 6 whole days ago.
    DaysAgo(u32),
    /// From 1 to 3 whole weeks ago (7 to 27 days).
    WeeksAgo(u32),
    /// The calendar date (UTC), for 4 weeks ago or more, and for a timestamp
    /// 24 hours or more ahead of "now".
    On(NaiveDate),
}

/// Classifies `timestamp` relative to `now`.
///
/// `timestamp` is in seconds since the Unix epoch, as Instapaper sends it;
/// the fraction of a second is dropped, and zero means "no date".
pub fn relative_date(timestamp: f64, now: DateTime<Utc>) -> RelativeDate {
    if timestamp == 0.0 {
        return RelativeDate::Unknown;
    }

    // `as` saturates at the ends of i64, which `from_timestamp` rejects.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "dropping the fraction of a second is the point"
    )]
    let seconds = timestamp as i64;
    let Some(datetime) = DateTime::from_timestamp(seconds, 0) else {
        return RelativeDate::Unknown;
    };

    // A timestamp a day or more ahead of `now` has negative days, which do
    // not fit a u32: it shows its date.
    match u32::try_from(now.signed_duration_since(datetime).num_days()) {
        Ok(0) => RelativeDate::Today,
        Ok(1) => RelativeDate::Yesterday,
        Ok(days @ 2..=6) => RelativeDate::DaysAgo(days),
        Ok(days @ 7..=27) => RelativeDate::WeeksAgo(days / 7),
        _ => RelativeDate::On(datetime.date_naive()),
    }
}

#[cfg(test)]
mod tests {
    use chrono::{Duration, TimeZone};

    use super::*;

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 10, 12, 0, 0).unwrap()
    }

    /// `datetime` as Instapaper would send it: seconds since the Unix epoch.
    /// Every date in these tests fits a u32, which converts to f64 exactly.
    fn instapaper_time(datetime: DateTime<Utc>) -> f64 {
        f64::from(u32::try_from(datetime.timestamp()).unwrap())
    }

    /// The timestamp `ago` before `now()`, as Instapaper would send it.
    fn before_now(ago: Duration) -> f64 {
        instapaper_time(now() - ago)
    }

    fn date(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).unwrap()
    }

    const SECOND: Duration = Duration::seconds(1);

    #[test]
    fn zero_is_unknown() {
        assert_eq!(relative_date(0.0, now()), RelativeDate::Unknown);
    }

    #[test]
    fn out_of_range_is_unknown() {
        assert_eq!(relative_date(f64::MAX, now()), RelativeDate::Unknown);
        assert_eq!(relative_date(f64::INFINITY, now()), RelativeDate::Unknown);
    }

    #[test]
    fn under_a_day_is_today() {
        assert_eq!(
            relative_date(before_now(Duration::zero()), now()),
            RelativeDate::Today
        );
        assert_eq!(
            relative_date(before_now(Duration::days(1) - SECOND), now()),
            RelativeDate::Today
        );
    }

    #[test]
    fn one_to_two_days_is_yesterday() {
        assert_eq!(
            relative_date(before_now(Duration::days(1)), now()),
            RelativeDate::Yesterday
        );
        assert_eq!(
            relative_date(before_now(Duration::days(2) - SECOND), now()),
            RelativeDate::Yesterday
        );
    }

    #[test]
    fn two_to_six_days_counts_days() {
        assert_eq!(
            relative_date(before_now(Duration::days(2)), now()),
            RelativeDate::DaysAgo(2)
        );
        assert_eq!(
            relative_date(before_now(Duration::days(7) - SECOND), now()),
            RelativeDate::DaysAgo(6)
        );
    }

    #[test]
    fn one_to_three_weeks_counts_weeks() {
        assert_eq!(
            relative_date(before_now(Duration::weeks(1)), now()),
            RelativeDate::WeeksAgo(1)
        );
        assert_eq!(
            relative_date(before_now(Duration::weeks(2) - SECOND), now()),
            RelativeDate::WeeksAgo(1)
        );
        assert_eq!(
            relative_date(before_now(Duration::weeks(2)), now()),
            RelativeDate::WeeksAgo(2)
        );
        assert_eq!(
            relative_date(before_now(Duration::weeks(4) - SECOND), now()),
            RelativeDate::WeeksAgo(3)
        );
    }

    #[test]
    fn four_weeks_or_more_is_the_date() {
        assert_eq!(
            relative_date(before_now(Duration::weeks(4)), now()),
            RelativeDate::On(date(2026, 11, 12))
        );
        // 2020-01-01 00:00:00 UTC
        assert_eq!(
            relative_date(1_577_836_800.0, now()),
            RelativeDate::On(date(2020, 1, 1))
        );
    }

    #[test]
    fn the_date_is_the_utc_calendar_day() {
        // 2026-11-01 23:59:59 UTC
        let late_evening = Utc.with_ymd_and_hms(2026, 11, 1, 23, 59, 59).unwrap();
        assert_eq!(
            relative_date(instapaper_time(late_evening), now()),
            RelativeDate::On(date(2026, 11, 1))
        );
    }

    #[test]
    fn the_fraction_of_a_second_is_dropped() {
        // Truncating 0.9 s keeps the timestamp exactly one day back.
        assert_eq!(
            relative_date(before_now(Duration::days(1)) + 0.9, now()),
            RelativeDate::Yesterday
        );
    }

    #[test]
    fn under_a_day_ahead_is_today() {
        assert_eq!(
            relative_date(before_now(-(Duration::days(1) - SECOND)), now()),
            RelativeDate::Today
        );
    }

    #[test]
    fn a_day_or_more_ahead_is_the_date() {
        assert_eq!(
            relative_date(before_now(-Duration::days(1)), now()),
            RelativeDate::On(date(2026, 12, 11))
        );
        assert_eq!(
            relative_date(before_now(-Duration::weeks(3)), now()),
            RelativeDate::On(date(2026, 12, 31))
        );
    }
}
