// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! How long ago an article was saved, as a typed value.
//!
//! The core only decides which case applies; the interface chooses the words
//! and translates them.

use jiff::civil::Date;
use jiff::tz::Offset;
use jiff::Timestamp;

/// The age of a timestamp, as shown next to an article.
///
/// Days and weeks are whole periods of 24 hours and 7 days counted back from
/// "now", not calendar days.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelativeDate {
    /// No timestamp (zero), or one that is out of range: dates go up to the
    /// end of the year 9999.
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
    On(Date),
}

/// Classifies `timestamp` relative to `now`.
///
/// `timestamp` is in seconds since the Unix epoch, as Instapaper sends it;
/// the fraction of a second is dropped, and zero means "no date".
pub fn relative_date(timestamp: f64, now: Timestamp) -> RelativeDate {
    if timestamp == 0.0 {
        return RelativeDate::Unknown;
    }

    // `as` saturates at the ends of i64, which `from_second` rejects.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "dropping the fraction of a second is the point"
    )]
    let seconds = timestamp as i64;
    let Ok(saved) = Timestamp::from_second(seconds) else {
        return RelativeDate::Unknown;
    };

    // A timestamp a day or more ahead of `now` has negative days, which do
    // not fit a u32: it shows its date.
    match u32::try_from(now.duration_since(saved).as_hours() / 24) {
        Ok(0) => RelativeDate::Today,
        Ok(1) => RelativeDate::Yesterday,
        Ok(days @ 2..=6) => RelativeDate::DaysAgo(days),
        Ok(days @ 7..=27) => RelativeDate::WeeksAgo(days / 7),
        _ => RelativeDate::On(Offset::UTC.to_datetime(saved).date()),
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;
    use jiff::SignedDuration;

    use super::*;

    /// The instant of a date and time in UTC.
    fn utc(date: Date, hour: i8, minute: i8, second: i8) -> Timestamp {
        Offset::UTC
            .to_timestamp(date.at(hour, minute, second, 0))
            .unwrap()
    }

    fn now() -> Timestamp {
        utc(date(2026, 12, 10), 12, 0, 0)
    }

    /// `instant` as Instapaper would send it: seconds since the Unix epoch.
    /// Every date in these tests fits a u32, which converts to f64 exactly.
    fn instapaper_time(instant: Timestamp) -> f64 {
        f64::from(u32::try_from(instant.as_second()).unwrap())
    }

    /// The timestamp `ago` before `now()`, as Instapaper would send it.
    fn before_now(ago: SignedDuration) -> f64 {
        instapaper_time(now() - ago)
    }

    const SECOND: SignedDuration = SignedDuration::from_secs(1);

    const fn days(count: i64) -> SignedDuration {
        SignedDuration::from_hours(24 * count)
    }

    const fn weeks(count: i64) -> SignedDuration {
        days(7 * count)
    }

    #[test]
    fn zero_is_unknown() {
        assert_eq!(relative_date(0.0, now()), RelativeDate::Unknown);
    }

    #[test]
    fn out_of_range_is_unknown() {
        assert_eq!(relative_date(f64::MAX, now()), RelativeDate::Unknown);
        assert_eq!(relative_date(f64::INFINITY, now()), RelativeDate::Unknown);
        assert_eq!(relative_date(f64::MIN, now()), RelativeDate::Unknown);
        assert_eq!(
            relative_date(f64::NEG_INFINITY, now()),
            RelativeDate::Unknown
        );
    }

    #[test]
    fn the_year_9999_is_in_range() {
        // 9999-01-01 00:00:00 UTC
        assert_eq!(
            relative_date(253_370_764_800.0, now()),
            RelativeDate::On(date(9999, 1, 1))
        );
    }

    #[test]
    fn the_year_10000_is_unknown() {
        // 10000-01-01 00:00:00 UTC
        assert_eq!(
            relative_date(253_402_300_800.0, now()),
            RelativeDate::Unknown
        );
        // 2020-01-01 00:00:00 UTC, in milliseconds by mistake
        assert_eq!(
            relative_date(1_577_836_800_000.0, now()),
            RelativeDate::Unknown
        );
    }

    #[test]
    fn under_a_day_is_today() {
        assert_eq!(
            relative_date(before_now(SignedDuration::ZERO), now()),
            RelativeDate::Today
        );
        assert_eq!(
            relative_date(before_now(days(1) - SECOND), now()),
            RelativeDate::Today
        );
    }

    #[test]
    fn one_to_two_days_is_yesterday() {
        assert_eq!(
            relative_date(before_now(days(1)), now()),
            RelativeDate::Yesterday
        );
        assert_eq!(
            relative_date(before_now(days(2) - SECOND), now()),
            RelativeDate::Yesterday
        );
    }

    #[test]
    fn two_to_six_days_counts_days() {
        assert_eq!(
            relative_date(before_now(days(2)), now()),
            RelativeDate::DaysAgo(2)
        );
        assert_eq!(
            relative_date(before_now(days(7) - SECOND), now()),
            RelativeDate::DaysAgo(6)
        );
    }

    #[test]
    fn one_to_three_weeks_counts_weeks() {
        assert_eq!(
            relative_date(before_now(weeks(1)), now()),
            RelativeDate::WeeksAgo(1)
        );
        assert_eq!(
            relative_date(before_now(weeks(2) - SECOND), now()),
            RelativeDate::WeeksAgo(1)
        );
        assert_eq!(
            relative_date(before_now(weeks(2)), now()),
            RelativeDate::WeeksAgo(2)
        );
        assert_eq!(
            relative_date(before_now(weeks(4) - SECOND), now()),
            RelativeDate::WeeksAgo(3)
        );
    }

    #[test]
    fn four_weeks_or_more_is_the_date() {
        assert_eq!(
            relative_date(before_now(weeks(4)), now()),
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
        let late_evening = utc(date(2026, 11, 1), 23, 59, 59);
        assert_eq!(
            relative_date(instapaper_time(late_evening), now()),
            RelativeDate::On(date(2026, 11, 1))
        );
    }

    #[test]
    fn before_1970_is_the_date() {
        // 1969-12-31 23:59:59 UTC
        assert_eq!(
            relative_date(-1.0, now()),
            RelativeDate::On(date(1969, 12, 31))
        );
        // 1969-12-30 23:59:59 UTC
        assert_eq!(
            relative_date(-86_401.0, now()),
            RelativeDate::On(date(1969, 12, 30))
        );
    }

    #[test]
    fn the_fraction_of_a_second_is_dropped() {
        // Truncating 0.9 s keeps the timestamp exactly one day back.
        assert_eq!(
            relative_date(before_now(days(1)) + 0.9, now()),
            RelativeDate::Yesterday
        );
    }

    #[test]
    fn the_fraction_of_a_second_of_now_counts() {
        let now = now() + SignedDuration::from_millis(500);
        // 23:59:59.5 and 24:00:00.5 ago.
        assert_eq!(
            relative_date(before_now(days(1) - SECOND), now),
            RelativeDate::Today
        );
        assert_eq!(
            relative_date(before_now(days(1)), now),
            RelativeDate::Yesterday
        );
        // 23:59:59.5 and 24:00:00.5 ahead.
        assert_eq!(
            relative_date(before_now(-days(1)), now),
            RelativeDate::Today
        );
        assert_eq!(
            relative_date(before_now(-(days(1) + SECOND)), now),
            RelativeDate::On(date(2026, 12, 11))
        );
    }

    #[test]
    fn under_a_day_ahead_is_today() {
        assert_eq!(
            relative_date(before_now(-(days(1) - SECOND)), now()),
            RelativeDate::Today
        );
    }

    #[test]
    fn a_day_or_more_ahead_is_the_date() {
        assert_eq!(
            relative_date(before_now(-days(1)), now()),
            RelativeDate::On(date(2026, 12, 11))
        );
        assert_eq!(
            relative_date(before_now(-weeks(3)), now()),
            RelativeDate::On(date(2026, 12, 31))
        );
    }
}
