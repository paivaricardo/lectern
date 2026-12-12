// SPDX-FileCopyrightText: 2025-2026 Alessio Biancalana <alessio@dottorblaster.it>
// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: Apache-2.0 AND GPL-3.0-or-later

//! The translated words for the core's relative dates, shared by the sidebar
//! cards and the article header.

use gettextrs::{gettext, ngettext};
use jiff::Timestamp;
use lectern_core::date::{relative_date, RelativeDate};

/// The translated text for `date`.
pub fn format_relative_date(date: RelativeDate) -> String {
    match date {
        RelativeDate::Unknown => gettext("Unknown date"),
        RelativeDate::Today => gettext("Today"),
        RelativeDate::Yesterday => gettext("Yesterday"),
        RelativeDate::DaysAgo(days) => {
            ngettext("{} day ago", "{} days ago", days).replace("{}", &days.to_string())
        }
        RelativeDate::WeeksAgo(weeks) => {
            ngettext("{} week ago", "{} weeks ago", weeks).replace("{}", &weeks.to_string())
        }
        RelativeDate::On(date) => date.strftime("%B %d, %Y").to_string(),
    }
}

/// The translated relative date of an Instapaper timestamp (seconds since the
/// Unix epoch, zero when unknown), as of now.
pub fn format_timestamp(timestamp: f64) -> String {
    format_relative_date(relative_date(timestamp, Timestamp::now()))
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;
    use jiff::SignedDuration;

    use super::*;

    /// `instant` as Instapaper would send it: seconds since the Unix epoch.
    /// Today's dates fit a u32, which converts to f64 exactly.
    fn instapaper_time(instant: Timestamp) -> f64 {
        f64::from(u32::try_from(instant.as_second()).unwrap())
    }

    /// The timestamp `days` whole days before now, as Instapaper would send it.
    fn days_ago(days: i64) -> f64 {
        instapaper_time(Timestamp::now() - SignedDuration::from_hours(24 * days))
    }

    #[test]
    fn test_format_relative_date() {
        assert_eq!(format_relative_date(RelativeDate::Unknown), "Unknown date");
        assert_eq!(format_relative_date(RelativeDate::Today), "Today");
        assert_eq!(format_relative_date(RelativeDate::Yesterday), "Yesterday");
        assert_eq!(format_relative_date(RelativeDate::DaysAgo(3)), "3 days ago");
        assert_eq!(
            format_relative_date(RelativeDate::WeeksAgo(1)),
            "1 week ago"
        );
        assert_eq!(
            format_relative_date(RelativeDate::WeeksAgo(3)),
            "3 weeks ago"
        );
        assert_eq!(
            format_relative_date(RelativeDate::On(date(2025, 9, 7))),
            "September 07, 2025"
        );
    }

    #[test]
    fn test_format_date_months_in_english() {
        let months = [
            "January",
            "February",
            "March",
            "April",
            "May",
            "June",
            "July",
            "August",
            "September",
            "October",
            "November",
            "December",
        ];
        for (number, name) in (1..).zip(months) {
            assert_eq!(
                format_relative_date(RelativeDate::On(date(2026, number, 28))),
                format!("{name} 28, 2026")
            );
        }
    }

    #[test]
    fn test_format_date_pads_day_and_year() {
        assert_eq!(
            format_relative_date(RelativeDate::On(date(33, 4, 3))),
            "April 03, 0033"
        );
    }

    #[test]
    fn test_format_timestamp_zero() {
        assert_eq!(format_timestamp(0.0), "Unknown date");
    }

    #[test]
    fn test_format_timestamp_today() {
        let now = instapaper_time(Timestamp::now());
        assert_eq!(format_timestamp(now), "Today");
    }

    #[test]
    fn test_format_timestamp_recent() {
        let two_days_ago = days_ago(2);
        assert_eq!(format_timestamp(two_days_ago), "2 days ago");
    }

    #[test]
    fn test_format_timestamp_weeks() {
        let two_weeks_ago = days_ago(14);
        assert_eq!(format_timestamp(two_weeks_ago), "2 weeks ago");
    }

    #[test]
    fn test_format_timestamp_old() {
        // 2020-01-01 00:00:00 UTC, in "Month Day, Year" form
        assert_eq!(format_timestamp(1_577_836_800.0), "January 01, 2020");
    }
}
