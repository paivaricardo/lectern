// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The date at the end of a row, told by the day of the calendar of the
//! person, not by the day in UTC and not by the last 24 hours: an article
//! saved at 22:00 in Brasília is "Today" for the rest of that evening, though
//! UTC already says tomorrow, and one saved at 23:00 is "Yesterday" from
//! midnight, though not 24 hours old.
//!
//! The old date is written by GLib, which knows the language of the person
//! (`%b` is the abbreviated month in their locale); the order of the pieces is
//! the translators' (`%b %-d` in English, `%-d de %b` in Portuguese).

use gettextrs::{gettext, pgettext};
use relm4::gtk::glib;

/// What the formats of the old dates are: this year's, and another year's.
pub struct Formats {
    pub this_year: String,
    pub other_year: String,
}

impl Formats {
    /// The translated ones.
    pub fn translated() -> Self {
        Self {
            this_year: pgettext("a date in a row of the list, this year", "%b %-d"),
            other_year: pgettext("a date in a row of the list, another year", "%b %-d, %Y"),
        }
    }
}

/// The text for an article saved at `saved` (seconds since the Unix epoch), as
/// of `now`, in the calendar of `zone`.
pub fn label(saved: i64, now: i64, zone: &glib::TimeZone, formats: &Formats) -> String {
    let (Some(saved), Some(now)) = (local(saved, zone), local(now, zone)) else {
        return String::new();
    };
    let day = saved.ymd();
    if day == now.ymd() {
        return gettext("Today");
    }
    if now
        .add_days(-1)
        .is_ok_and(|yesterday| day == yesterday.ymd())
    {
        return gettext("Yesterday");
    }
    let format = if day.0 == now.year() {
        &formats.this_year
    } else {
        &formats.other_year
    };
    saved.format(format).map_or_default(Into::into)
}

fn local(seconds: i64, zone: &glib::TimeZone) -> Option<glib::DateTime> {
    glib::DateTime::from_unix_utc(seconds)
        .and_then(|time| time.to_timezone(zone))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zone(name: &str) -> glib::TimeZone {
        glib::TimeZone::from_identifier(Some(name)).expect("a zone")
    }

    fn formats() -> Formats {
        Formats {
            this_year: "%b %-d".to_owned(),
            other_year: "%b %-d, %Y".to_owned(),
        }
    }

    /// 2026-12-19 `hour`:00 in UTC.
    fn utc(day: i64, hour: i64) -> i64 {
        // 2026-12-01 00:00 UTC
        1_796_083_200 + (day - 1) * 86_400 + hour * 3600
    }

    #[test]
    fn today_is_the_day_of_the_calendar_of_the_person_and_not_the_day_in_utc() {
        let brasilia = zone("America/Sao_Paulo");
        // 22:00 on the 19th in Brasília is 01:00 UTC on the 20th.
        let saved = utc(20, 1);
        let now = utc(20, 2); // 23:00 on the 19th there
        assert_eq!(label(saved, now, &brasilia, &formats()), "Today");
        // In UTC the same two instants are of the 20th: also today, but the
        // person in Brasília asks the next morning:
        let next_morning = utc(20, 12); // 09:00 on the 20th there
        assert_eq!(
            label(saved, next_morning, &brasilia, &formats()),
            "Yesterday"
        );
    }

    #[test]
    fn an_article_less_than_a_day_old_is_yesterday_when_the_calendar_turned_between() {
        let brasilia = zone("America/Sao_Paulo");
        let saved = utc(19, 1); // 22:00 on the 18th there
        let now = utc(19, 4); // 01:00 on the 19th there: three hours later
        assert_eq!(label(saved, now, &brasilia, &formats()), "Yesterday");
    }

    #[test]
    fn an_article_more_than_a_day_old_is_still_today_when_it_is_the_same_calendar_day() {
        let tokyo = zone("Asia/Tokyo");
        let saved = utc(18, 16); // 01:00 on the 19th there
        let now = utc(19, 14); // 23:00 on the 19th there: 22 hours, same day
        assert_eq!(label(saved, now, &tokyo, &formats()), "Today");
    }

    #[test]
    fn an_older_date_has_the_month_and_the_day_and_the_year_only_when_it_is_not_this_one() {
        let utc_zone = zone("UTC");
        let now = utc(19, 12);
        assert_eq!(label(utc(8, 12), now, &utc_zone, &formats()), "Dec 8");
        let last_year = utc(8, 12) - 365 * 86_400;
        assert_eq!(label(last_year, now, &utc_zone, &formats()), "Dec 8, 2025");
    }

    #[test]
    fn the_order_of_the_pieces_is_the_one_of_the_format_so_that_a_translation_can_change_it() {
        let utc_zone = zone("UTC");
        let portuguese = Formats {
            this_year: "%-d de %b".to_owned(),
            other_year: "%-d de %b de %Y".to_owned(),
        };
        assert_eq!(
            label(utc(8, 12), utc(19, 12), &utc_zone, &portuguese),
            "8 de Dec"
        );
    }
}
